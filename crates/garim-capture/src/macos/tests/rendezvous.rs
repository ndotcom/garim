// SPDX-License-Identifier: GPL-3.0-or-later
//! The Mach layer and the meeting of host and child, inside this one test
//! process: a process can send to its own ports, and such a message carries
//! its own audit token, so message shapes, rights, the spawn value and the
//! patience need no second process. Nothing here proves anything about
//! code identity (the sender is always this process): that is
//! `tests/macos_helper.rs`'s. No test reads a clock or sleeps; a wait that
//! succeeds is long, a wait that ends a refusal ends on a kernel notice, a
//! spent count or a zero-wait poll of an empty queue.

use std::ffi::CStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::macos::mach::{
    self, KERN_INVALID_NAME, MAKE_SEND, MAKE_SEND_ONCE, MOVE_RECEIVE, MemoryEntry,
    NOTIFY_DEAD_NAME, NOTIFY_NO_SENDERS, Outcome, RawMessage,
};
use crate::macos::peer::OwnIdentity;
use crate::macos::rendezvous::{
    ANSWER_ID, ENTRY_CEILING, Endpoint, NAME_PREFIX, Patience, REQUEST_ID, RendezvousError,
    SpawnValue, join,
};

/// A wait that only a broken implementation reaches the end of.
const LONG: Duration = Duration::from_secs(30);

/// A page-sized entry is the smallest the kernel makes.
const SMALL: usize = 1;

fn port() -> mach::ReceiveRight {
    mach::reply_port().unwrap()
}

#[test]
fn the_memory_is_zero_before_anyone_writes() {
    let entry = MemoryEntry::new(SMALL).unwrap();
    assert!(entry.len() >= SMALL);
    assert_eq!(entry.len() % 8, 0);
    let mapping = entry.map().unwrap();
    assert_eq!(mapping.words().len() * 8, entry.len());
    assert!(
        mapping
            .words()
            .iter()
            .all(|w| w.load(Ordering::Relaxed) == 0)
    );
}

#[test]
fn two_mappings_of_one_entry_see_the_same_words() {
    let entry = MemoryEntry::new(SMALL).unwrap();
    let first = entry.map().unwrap();
    let second = entry.map().unwrap();
    let last = first.words().len() - 1;
    first.words()[last].store(0x5EED, Ordering::Relaxed);
    assert_eq!(second.words()[last].load(Ordering::Relaxed), 0x5EED);
}

#[test]
fn a_message_to_an_own_port_arrives_with_its_body_reply_and_entry() {
    let on = port();
    let to = mach::make_send(&on).unwrap();
    let reply_on = port();
    mach::send(&to, 7, &[1, 2, 3, 4], Some(&reply_on), LONG).unwrap();
    let got = mach::receive(&on, LONG).unwrap();
    assert_eq!(got.id, 7);
    assert_eq!(got.body.as_slice(), &[1, 2, 3, 4]);
    assert!(got.entry.is_none());
    let reply = got.reply.expect("a send-once reply right");

    let entry = MemoryEntry::new(SMALL).unwrap();
    mach::answer(reply, 8, &[9; 8], &entry).unwrap();
    let answer = mach::receive(&reply_on, LONG).unwrap();
    assert_eq!(answer.id, 8);
    assert_eq!(answer.body.as_slice(), &[9; 8]);
    assert!(answer.reply.is_none());
    let port = answer.entry.expect("the entry's send right");
    let received = MemoryEntry::from_received(port, entry.len());
    let theirs = received.map().unwrap();
    entry.map().unwrap().words()[0].store(42, Ordering::Relaxed);
    assert_eq!(theirs.words()[0].load(Ordering::Relaxed), 42);
}

#[test]
fn an_empty_queue_polled_with_no_wait_times_out() {
    let on = port();
    assert_eq!(
        mach::receive(&on, Duration::ZERO).err(),
        Some(mach::MachError::TimedOut)
    );
}

#[test]
fn a_received_entry_smaller_than_its_stated_length_does_not_map() {
    let entry = MemoryEntry::new(SMALL).unwrap();
    let on = port();
    let to = mach::make_send(&on).unwrap();
    let reply_on = port();
    mach::send(&to, 1, &[], Some(&reply_on), LONG).unwrap();
    let reply = mach::receive(&on, LONG).unwrap().reply.unwrap();
    mach::answer(reply, 2, &[], &entry).unwrap();
    let port = mach::receive(&reply_on, LONG).unwrap().entry.unwrap();
    let claimed = MemoryEntry::from_received(port, entry.len() * 4);
    assert!(claimed.map().is_err());
}

#[test]
fn an_oversized_message_is_too_large_and_leaves_the_queue() {
    let on = port();
    let to = mach::make_send(&on).unwrap();
    let big = [0u8; 256];
    let sent = mach::send_raw(&RawMessage {
        body: &big,
        ..RawMessage::simple(to.name(), 3)
    });
    assert_eq!(sent, 0);
    assert_eq!(
        mach::receive(&on, LONG).err(),
        Some(mach::MachError::TooLarge)
    );
    assert_eq!(
        mach::receive(&on, Duration::ZERO).err(),
        Some(mach::MachError::TimedOut)
    );
}

#[test]
fn a_message_carrying_a_receive_right_or_a_plain_send_reply_is_destroyed() {
    let on = port();
    let to = mach::make_send(&on).unwrap();
    let watch = port();

    // A receive right in a descriptor. This process keeps a send right to
    // the carried port with a dead-name request on it: the request fires
    // only when the port dies, which is what destroying the receive right
    // does. A receive right wrapped and released as a send right would
    // leave the port alive and the watch empty.
    let carried = port();
    let keep = mach::make_send(&carried).unwrap();
    assert_eq!(
        mach::request_notification(keep.name(), NOTIFY_DEAD_NAME, &watch),
        0
    );
    let name = carried.into_raw();
    let sent = mach::send_raw(&RawMessage {
        ports: &[(name, MOVE_RECEIVE)],
        ..RawMessage::simple(to.name(), 5)
    });
    assert_eq!(sent, 0);
    let got = mach::receive(&on, LONG).unwrap();
    assert_eq!(got.id, 0);
    assert!(got.entry.is_none() && got.reply.is_none());
    assert_eq!(mach::receive(&watch, LONG).unwrap().id, NOTIFY_DEAD_NAME);

    // A plain send right where the reply belongs: the message is refused
    // and the right released, so the port's no-senders notice comes.
    let reply_port = port();
    assert_eq!(
        mach::request_notification(reply_port.name(), NOTIFY_NO_SENDERS, &watch),
        0
    );
    let sent = mach::send_raw(&RawMessage {
        reply: reply_port.name(),
        reply_kind: MAKE_SEND,
        ..RawMessage::simple(to.name(), 6)
    });
    assert_eq!(sent, 0);
    let got = mach::receive(&on, LONG).unwrap();
    assert_eq!(got.id, 0);
    assert!(got.reply.is_none());
    assert_eq!(mach::receive(&watch, LONG).unwrap().id, NOTIFY_NO_SENDERS);

    // Two descriptors, each a send right: refused, both released.
    let first = port();
    let second = port();
    for carried in [&first, &second] {
        assert_eq!(
            mach::request_notification(carried.name(), NOTIFY_NO_SENDERS, &watch),
            0
        );
    }
    let sent = mach::send_raw(&RawMessage {
        ports: &[(first.name(), MAKE_SEND), (second.name(), MAKE_SEND)],
        ..RawMessage::simple(to.name(), 7)
    });
    assert_eq!(sent, 0);
    assert_eq!(mach::receive(&on, LONG).unwrap().id, 0);
    assert_eq!(mach::receive(&watch, LONG).unwrap().id, NOTIFY_NO_SENDERS);
    assert_eq!(mach::receive(&watch, LONG).unwrap().id, NOTIFY_NO_SENDERS);
}

#[test]
fn the_rights_after_a_timed_out_send_are_released() {
    let on = port();
    let to = mach::make_send(&on).unwrap();
    // Fill the queue by zero-wait sends until one times out: no limit is
    // assumed and nothing can block.
    let mut filled = false;
    for _ in 0..10_000 {
        let sent = mach::send_raw(&RawMessage::simple(to.name(), 1));
        if sent == mach::SEND_TIMED_OUT {
            filled = true;
            break;
        }
        assert_eq!(sent, 0);
    }
    assert!(filled, "the queue never filled");
    let send_refs = mach::send_refs(to.name());

    let reply_on = port();
    assert_eq!(
        mach::send(&to, 2, &[0; 16], Some(&reply_on), Duration::ZERO).err(),
        Some(mach::MachError::TimedOut)
    );
    // The send-once right the kernel made was destroyed: its notice is
    // queued (a queued notice still counts as a send-once right until it
    // is taken), and once taken no send-once right to the port remains.
    let notice = mach::receive(&reply_on, Duration::ZERO).unwrap();
    assert_eq!(notice.id, mach::NOTIFY_SEND_ONCE);
    assert_eq!(mach::send_once_rights(&reply_on), 0);
    assert_eq!(mach::send_refs(to.name()), send_refs);
}

/// The body's copy-in fails after the header's succeeded, so the kernel
/// itself destroys the moved reply right (its notice comes); this process
/// must release nothing more, since the freed name could already denote
/// another right. "Released by this process" is counted on this thread by
/// every release this module makes (deallocations and message destroys).
#[test]
fn an_answer_whose_entry_is_not_a_send_right_leaves_the_kernel_to_end_the_reply_right() {
    let reply_on = port();
    let reply = mach::make_send_once(&reply_on).unwrap();
    let name = reply.name();
    let receive_only = port();
    let bad = MemoryEntry::from_received(mach::SendRight::from_name(receive_only.name()), SMALL);
    let releases = mach::releases_on_this_thread();
    assert!(mach::answer(reply, 2, &[], &bad).is_err());
    assert_eq!(mach::releases_on_this_thread(), releases);
    assert_eq!(mach::port_type(name), Err(KERN_INVALID_NAME));
    assert_eq!(
        mach::receive(&reply_on, LONG).unwrap().id,
        mach::NOTIFY_SEND_ONCE
    );
    assert_eq!(
        mach::receive(&reply_on, Duration::ZERO).err(),
        Some(mach::MachError::TimedOut)
    );
    drop(bad);
    assert!(mach::port_type(receive_only.name()).is_ok());
}

/// What no header states, settled by running it: an answer to a reply
/// port that died meanwhile is accepted by the kernel (and discarded with
/// the port), and the right's name is gone after it.
#[test]
fn an_answer_to_a_dead_reply_port_is_consumed_by_the_kernel() {
    let reply_on = port();
    let reply = mach::make_send_once(&reply_on).unwrap();
    let name = reply.name();
    drop(reply_on);
    let entry = MemoryEntry::new(SMALL).unwrap();
    assert_eq!(mach::answer(reply, 2, &[], &entry).err(), None);
    assert_eq!(mach::port_type(name), Err(KERN_INVALID_NAME));
    // The entry's own right is copied, never moved: it still maps.
    assert!(entry.map().is_ok());
}

#[test]
fn a_send_once_right_dropped_unanswered_notifies_its_port() {
    let reply_on = port();
    let reply = mach::make_send_once(&reply_on).unwrap();
    drop(reply);
    let got = mach::receive(&reply_on, LONG).unwrap();
    assert_eq!(got.id, mach::NOTIFY_SEND_ONCE);
}

// The meeting. Where host and child both run they run on two threads; the
// endpoint is opened before the child's thread starts, the host's wait is
// always long and only its count ends it, and malformed messages are
// queued before the child's thread starts, so no result depends on which
// thread runs first.

fn patience(messages: u32) -> Patience {
    Patience {
        each: LONG,
        messages,
    }
}

fn own() -> OwnIdentity {
    OwnIdentity::of_this_process().unwrap()
}

fn fresh_value() -> SpawnValue {
    SpawnValue::fresh().unwrap()
}

/// The child's half on a thread of its own: joins with `value` and, once
/// joined, writes `PATTERN` through a mapping of what it was given.
fn child(name: &CStr, value: &SpawnValue) -> JoinHandle<Result<MemoryEntry, RendezvousError>> {
    let name = name.to_owned();
    let value = *value.bytes();
    thread::spawn(move || {
        let entry = join(&name, &SpawnValue::from_bytes(value), &own(), patience(1))?;
        let mapping = entry.map().map_err(RendezvousError::Mach)?;
        for (i, word) in mapping.words().iter().enumerate() {
            word.store(PATTERN ^ i as u64, Ordering::Relaxed);
        }
        Ok(entry)
    })
}

const PATTERN: u64 = 0x9E37_79B9_7F4A_7C15;

fn send_right_to(endpoint: &Endpoint) -> mach::SendRight {
    mach::look_up(endpoint.name()).unwrap()
}

#[test]
fn host_and_child_threads_meet_and_share_memory() {
    let endpoint = Endpoint::open().unwrap();
    let value = fresh_value();
    let memory = MemoryEntry::new(SMALL).unwrap();
    let joining = child(endpoint.name(), &value);
    endpoint
        .admit(&own(), &value, &memory, patience(1), &|| true)
        .unwrap();
    let theirs = joining.join().unwrap().unwrap();
    assert_eq!(theirs.len(), memory.len());
    let mapping = memory.map().unwrap();
    for (i, word) in mapping.words().iter().enumerate() {
        assert_eq!(word.load(Ordering::Relaxed), PATTERN ^ i as u64);
    }
}

#[test]
fn a_request_without_the_spawn_value_is_never_answered() {
    let endpoint = Endpoint::open().unwrap();
    let memory = MemoryEntry::new(SMALL).unwrap();
    let joining = child(endpoint.name(), &fresh_value());
    let host = endpoint.admit(&own(), &fresh_value(), &memory, patience(1), &|| true);
    assert_eq!(host.err(), Some(RendezvousError::NobodyCame));
    // The kernel's send-once notice, not an answer, ended the child's wait.
    assert_eq!(
        joining.join().unwrap().err(),
        Some(RendezvousError::NotAdmitted)
    );
}

#[test]
fn an_oversized_message_is_dropped_and_the_wait_goes_on() {
    let endpoint = Endpoint::open().unwrap();
    let to = send_right_to(&endpoint);
    let big = [0u8; 256];
    let sent = mach::send_raw(&RawMessage {
        body: &big,
        ..RawMessage::simple(to.name(), REQUEST_ID)
    });
    assert_eq!(sent, 0);
    let value = fresh_value();
    let memory = MemoryEntry::new(SMALL).unwrap();
    let joining = child(endpoint.name(), &value);
    endpoint
        .admit(&own(), &value, &memory, patience(2), &|| true)
        .unwrap();
    assert!(joining.join().unwrap().is_ok());
}

#[test]
fn a_message_of_another_id_or_size_is_dropped_and_the_wait_goes_on() {
    let endpoint = Endpoint::open().unwrap();
    let to = send_right_to(&endpoint);
    let value = fresh_value();
    let strangers_reply = port();
    let short = &value.bytes()[..12];
    for (id, body) in [(REQUEST_ID + 1, &value.bytes()[..]), (REQUEST_ID, short)] {
        let sent = mach::send_raw(&RawMessage {
            reply: strangers_reply.name(),
            reply_kind: MAKE_SEND_ONCE,
            body,
            ..RawMessage::simple(to.name(), id)
        });
        assert_eq!(sent, 0);
    }
    let memory = MemoryEntry::new(SMALL).unwrap();
    let joining = child(endpoint.name(), &value);
    endpoint
        .admit(&own(), &value, &memory, patience(3), &|| true)
        .unwrap();
    assert!(joining.join().unwrap().is_ok());
    // Neither stranger was answered: each got only the kernel's notice.
    for _ in 0..2 {
        let got = mach::receive(&strangers_reply, LONG).unwrap();
        assert_eq!(got.id, mach::NOTIFY_SEND_ONCE);
    }
}

#[test]
fn a_message_carrying_a_port_where_none_belongs_is_destroyed() {
    let endpoint = Endpoint::open().unwrap();
    let to = send_right_to(&endpoint);
    let value = fresh_value();
    let reply_on = port();
    let carried = port();
    let watch = port();
    assert_eq!(
        mach::request_notification(carried.name(), NOTIFY_NO_SENDERS, &watch),
        0
    );
    // The request is right in every other way; the send right it carries
    // is made in the message, so this process holds none of its own.
    let sent = mach::send_raw(&RawMessage {
        reply: reply_on.name(),
        reply_kind: MAKE_SEND_ONCE,
        body: value.bytes(),
        ports: &[(carried.name(), MAKE_SEND)],
        ..RawMessage::simple(to.name(), REQUEST_ID)
    });
    assert_eq!(sent, 0);
    let memory = MemoryEntry::new(SMALL).unwrap();
    let host = endpoint.admit(&own(), &value, &memory, patience(1), &|| true);
    assert_eq!(host.err(), Some(RendezvousError::NobodyCame));
    assert_eq!(mach::receive(&watch, LONG).unwrap().id, NOTIFY_NO_SENDERS);
    assert_eq!(
        mach::receive(&reply_on, LONG).unwrap().id,
        mach::NOTIFY_SEND_ONCE
    );
}

#[test]
fn a_second_request_is_not_accepted() {
    let endpoint = Endpoint::open().unwrap();
    let name = endpoint.name().to_owned();
    let value = fresh_value();
    let memory = MemoryEntry::new(SMALL).unwrap();
    let joining = child(&name, &value);
    endpoint
        .admit(&own(), &value, &memory, patience(1), &|| true)
        .unwrap();
    assert!(joining.join().unwrap().is_ok());
    // Whichever the system does, no second request is taken: the name no
    // longer looks up, or a send to what it gives fails at once.
    if let Ok(to) = mach::look_up(&name) {
        let reply_on = port();
        let sent = mach::send(
            &to,
            REQUEST_ID,
            value.bytes(),
            Some(&reply_on),
            Duration::ZERO,
        );
        assert!(matches!(sent, Err(mach::MachError::Kernel(_))), "{sent:?}");
    }
}

/// One bad answer from a host thread to a joining child.
fn child_given(bad: impl FnOnce(mach::ReplyRight)) -> Result<MemoryEntry, RendezvousError> {
    let endpoint = Endpoint::open().unwrap();
    let joining = child(endpoint.name(), &fresh_value());
    let request = endpoint.receive_unchecked(LONG).unwrap();
    bad(request.reply.unwrap());
    joining.join().unwrap()
}

#[test]
fn the_child_refuses_an_answer_with_no_port_or_a_bad_length() {
    let page = MemoryEntry::new(SMALL).unwrap().len() as u64;
    let no_port = child_given(|reply| {
        let length = page.to_le_bytes();
        let sent = mach::send_raw(&RawMessage {
            to: reply.into_raw(),
            to_kind: mach::MOVE_SEND_ONCE,
            body: &length,
            ..RawMessage::simple(0, ANSWER_ID)
        });
        assert_eq!(sent, 0);
    });
    assert_eq!(no_port.err(), Some(RendezvousError::Unexpected));
    for length in [0, page + 8, ENTRY_CEILING as u64 + page] {
        let entry = MemoryEntry::new(SMALL).unwrap();
        let got = child_given(|reply| {
            mach::answer(reply, ANSWER_ID, &length.to_le_bytes(), &entry).unwrap();
        });
        assert_eq!(got.err(), Some(RendezvousError::Unexpected), "{length}");
    }
    let entry = MemoryEntry::new(SMALL).unwrap();
    let other_id = child_given(|reply| {
        mach::answer(reply, ANSWER_ID + 1, &page.to_le_bytes(), &entry).unwrap();
    });
    assert_eq!(other_id.err(), Some(RendezvousError::Unexpected));
}

/// A question that answers `answers` in turn, then no, and counts its asks.
fn question(answers: &[bool]) -> (impl Fn() -> bool, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&asked);
    let answers = answers.to_vec();
    let ask = move || {
        let n = counted.fetch_add(1, Ordering::SeqCst);
        answers.get(n).copied().unwrap_or(false)
    };
    (ask, asked)
}

/// Zero-wait receives: each look is a poll of an empty queue.
fn polls(messages: u32) -> Patience {
    Patience {
        each: Duration::ZERO,
        messages,
    }
}

#[test]
fn a_meeting_nobody_comes_to_spends_its_whole_patience() {
    let endpoint = Endpoint::open().unwrap();
    let memory = MemoryEntry::new(SMALL).unwrap();
    let (ask, asked) = question(&[true; 3]);
    let host = endpoint.admit(&own(), &fresh_value(), &memory, polls(3), &ask);
    assert_eq!(host.err(), Some(RendezvousError::NobodyCame));
    assert_eq!(asked.load(Ordering::SeqCst), 3);
}

/// THE request is queued before the meeting begins, and the question says
/// no at its first ask: asked before the first receive, it ends the
/// meeting with the request never taken. The request dies queued with the
/// endpoint, so its reply port gets only the kernel's send-once notice. A
/// meeting that asked only after a receive would take and answer it.
#[test]
fn a_queued_request_is_not_admitted_after_a_no() {
    let endpoint = Endpoint::open().unwrap();
    let to = send_right_to(&endpoint);
    let value = fresh_value();
    let reply_on = mach::reply_port().unwrap();
    mach::send(&to, REQUEST_ID, value.bytes(), Some(&reply_on), LONG).unwrap();
    let memory = MemoryEntry::new(SMALL).unwrap();
    let (ask, asked) = question(&[]);
    let host = endpoint.admit(&own(), &value, &memory, polls(100), &ask);
    assert_eq!(host.err(), Some(RendezvousError::GivenUp));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(
        mach::receive(&reply_on, LONG).unwrap().id,
        mach::NOTIFY_SEND_ONCE
    );
}

/// Yes three times, then no: the fourth ask, before the fourth receive,
/// ends the meeting, with most of the patience left.
#[test]
fn a_meeting_asks_before_every_receive_and_ends_at_a_no() {
    let endpoint = Endpoint::open().unwrap();
    let memory = MemoryEntry::new(SMALL).unwrap();
    let (ask, asked) = question(&[true; 3]);
    let host = endpoint.admit(&own(), &fresh_value(), &memory, polls(100), &ask);
    assert_eq!(host.err(), Some(RendezvousError::GivenUp));
    assert_eq!(asked.load(Ordering::SeqCst), 4);
}

#[test]
fn the_name_fits_the_bootstrap_limit_and_carries_fresh_randomness() {
    let first = Endpoint::open().unwrap();
    let second = Endpoint::open().unwrap();
    assert_ne!(first.name(), second.name());
    for name in [first.name(), second.name()] {
        let text = name.to_str().unwrap();
        assert!(name.to_bytes_with_nul().len() <= 128, "{text}");
        let (prefix, random) = text.rsplit_once('.').unwrap();
        assert_eq!(prefix, NAME_PREFIX);
        assert_eq!(random.len(), 32);
        assert!(random.bytes().all(|b| b.is_ascii_hexdigit()));
    }
    assert_ne!(fresh_value().bytes(), fresh_value().bytes());
}

#[test]
fn a_name_already_checked_in_is_an_error() {
    let endpoint = Endpoint::open().unwrap();
    assert!(mach::check_in(endpoint.name()).is_err());
}

// How a `mach_msg` return code is read: its high bits (`MACH_MSG_MASK`)
// carry extra information and never change what the code means.

const SPACE_BIT: i32 = 0x2000;
const VM_SPACE_BIT: i32 = 0x1000;

#[test]
fn timed_out_with_a_space_bit_is_still_timed_out() {
    for code in [0x1000_4003, 0x1000_0004] {
        assert_eq!(mach::classify(code), Outcome::TimedOut);
        assert_eq!(mach::classify(code | SPACE_BIT), Outcome::TimedOut);
        assert_eq!(mach::classify(code | VM_SPACE_BIT), Outcome::TimedOut);
    }
}

#[test]
fn a_body_error_is_a_dropped_message() {
    for code in [0x1000_400b, 0x1000_400c] {
        assert_eq!(mach::classify(code), Outcome::Dropped);
        assert_eq!(mach::classify(code | SPACE_BIT), Outcome::Dropped);
    }
}

#[test]
fn only_three_send_errors_hand_the_message_back() {
    assert_eq!(mach::classify(0), Outcome::Success);
    // An invalid destination and an interrupted send leave the message to
    // the sender, as a timed-out send does.
    for code in [0x1000_0003, 0x1000_0007] {
        assert_eq!(mach::classify(code | SPACE_BIT), Outcome::HandedBack);
    }
    assert_eq!(mach::classify(0x1000_4004 | SPACE_BIT), Outcome::TooLarge);
    // An invalid right in the body: the kernel may have destroyed rights.
    assert_eq!(mach::classify(0x1000_000a), Outcome::Failed(0x1000_000a));
    assert_eq!(
        mach::classify(0x1000_000a | SPACE_BIT),
        Outcome::Failed(0x1000_000a | SPACE_BIT)
    );
}

/// Two strangers, then THE request of this process: with a patience of
/// two messages the strangers spend it, so the request behind them is
/// never answered. A host that did not count strangers would take it and
/// answer. The request dies queued with the endpoint, and its reply port
/// gets only the kernel's send-once notice.
#[test]
fn strangers_spend_the_patience() {
    let endpoint = Endpoint::open().unwrap();
    let to = send_right_to(&endpoint);
    // A checked-in endpoint queues two messages (measured); three are
    // lined up here. In this one process the send right's name is the
    // endpoint's receive right's name too.
    assert_eq!(mach::set_queue_limit(to.name(), 5), 0);
    let value = fresh_value();
    for _ in 0..2 {
        assert_eq!(
            mach::send_raw(&RawMessage::simple(to.name(), REQUEST_ID)),
            0
        );
    }
    let reply_on = mach::reply_port().unwrap();
    mach::send(&to, REQUEST_ID, value.bytes(), Some(&reply_on), LONG).unwrap();
    let memory = MemoryEntry::new(SMALL).unwrap();
    let host = endpoint.admit(&own(), &value, &memory, patience(2), &|| true);
    assert_eq!(host.err(), Some(RendezvousError::NobodyCame));
    assert_eq!(
        mach::receive(&reply_on, LONG).unwrap().id,
        mach::NOTIFY_SEND_ONCE
    );
    assert_eq!(
        mach::receive(&reply_on, Duration::ZERO).err(),
        Some(mach::MachError::TimedOut)
    );
}

/// A descriptor of another type (out-of-line memory, type 1) where a port
/// descriptor belongs: refused as id zero, and `mach_msg_destroy` releases
/// it with the message. That its pages are unmapped is not observed here:
/// the received address is not kept, and finding the region again would
/// need a scan of this process's memory for a test of the destroy call
/// itself.
#[test]
fn a_message_with_out_of_line_memory_is_destroyed() {
    let on = port();
    let to = mach::make_send(&on).unwrap();
    let page = vec![7u8; mach::page_size()];
    let sent = mach::send_raw(&RawMessage {
        ool: &page,
        ..RawMessage::simple(to.name(), REQUEST_ID)
    });
    assert_eq!(sent, 0);
    let got = mach::receive(&on, LONG).unwrap();
    assert_eq!(got.id, 0);
    assert!(got.entry.is_none() && got.reply.is_none());
}
