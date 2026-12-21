// SPDX-License-Identifier: GPL-3.0-or-later
//! The handle: the gate, the state, the one thread per check and the wake.
//! Tests wait on channels fed by the scripted `Get` and the wake, never on a
//! sleep.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use minisign_verify::PublicKey;
use ureq::http::Uri;

use super::fixtures::{GOOD, OTHER_KEY, OTHER_TEST_KEY, TEST_KEY};
use crate::updater::manifest::{Payload, PayloadError, Payloads, ReadError, Target, Verdict, read};

/// The target these tests' handles read: a Mac's, so that the macOS table
/// is the one kept on every system the tests run on.
const MAC: Option<Target> = Some(Target::MacosArm64);
use crate::updater::{
    Asked, Automatic, FailureKind, Found, Get, KEYS, QUIET_LOG_TARGETS, Reply, SelfOff,
    SelfVerdict, Team, Trigger, Unasked, UpdateHandle, UpdateState, Version, may_check, outcome,
    product_keys,
};

/// Replies with `body` as a 200, after `gate` lets it go when there is one.
struct Answer {
    body: &'static [u8],
    gate: Option<Arc<Mutex<Receiver<()>>>>,
}

impl Get for Answer {
    fn get(&mut self, _uri: &Uri, _remaining: Duration) -> Result<Reply, FailureKind> {
        if let Some(gate) = &self.gate {
            gate.lock().unwrap().recv().unwrap();
        }
        Ok(Reply {
            status: 200,
            location: None,
            body: self.body.to_vec(),
        })
    }
}

struct Panics;

impl Get for Panics {
    fn get(&mut self, _uri: &Uri, _remaining: Duration) -> Result<Reply, FailureKind> {
        panic!("a check that panics");
    }
}

fn keys() -> Vec<PublicKey> {
    vec![PublicKey::from_base64(TEST_KEY).unwrap()]
}

fn spawn_thread(job: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
    std::thread::Builder::new().spawn(job).map(drop)
}

fn cannot_spawn(_job: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
    Err(std::io::Error::other("no thread"))
}

/// A handle whose every check makes one `get()` from `make`, and the count
/// of those calls.
fn handle_with(
    keys: Vec<PublicKey>,
    make: impl Fn() -> Box<dyn Get> + Send + Sync + 'static,
    spawn: fn(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
) -> (UpdateHandle, Arc<AtomicUsize>) {
    let made = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&made);
    let handle = UpdateHandle::with(
        true,
        MAC,
        Unasked::BySelfCheck,
        keys,
        "0.1.0",
        Box::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            make()
        }),
        spawn,
    );
    (handle, made)
}

/// Sends the state the wake reads on every wake.
fn states_on_wake(handle: &UpdateHandle) -> Receiver<UpdateState> {
    let (send, receive): (Sender<UpdateState>, _) = channel();
    let reader = handle.clone();
    handle.set_wake(Arc::new(move || {
        let _ = send.send(reader.state());
    }));
    receive
}

/// Sends the snapshot the wake reads on every wake.
fn snapshots_on_wake(handle: &UpdateHandle) -> Receiver<(UpdateState, u64)> {
    let (send, receive) = channel();
    let reader = handle.clone();
    handle.set_wake(Arc::new(move || {
        let _ = send.send(reader.snapshot());
    }));
    receive
}

/// A handle whose checks answer `body` at once, on a thread of their own.
fn answering(body: &'static [u8], running: &str) -> UpdateHandle {
    UpdateHandle::with(
        true,
        MAC,
        Unasked::BySelfCheck,
        keys(),
        running,
        Box::new(move || Box::new(Answer { body, gate: None })),
        spawn_thread,
    )
}

#[test]
fn the_finished_count_starts_at_zero() {
    assert_eq!(answering(GOOD, "0.1.0").snapshot(), (UpdateState::Idle, 0));
    let none = UpdateHandle::with(
        true,
        MAC,
        Unasked::BySelfCheck,
        Vec::new(),
        "0.1.0",
        Box::new(|| Box::new(Panics)),
        spawn_thread,
    );
    assert_eq!(none.snapshot(), (UpdateState::Unavailable, 0));
}

#[test]
fn a_check_that_ends_counts_once() {
    for (body, running, ended) in [
        (GOOD, "9.0.0", UpdateState::UpToDate),
        (
            GOOD,
            "0.1.0",
            UpdateState::Newer {
                version: Version::parse("0.1.1").unwrap(),
                released: "2026-12-08".to_owned(),
            },
        ),
        (
            &b""[..],
            "0.1.0",
            UpdateState::Failed(FailureKind::Malformed),
        ),
    ] {
        let handle = answering(body, running);
        let woken = snapshots_on_wake(&handle);
        handle.check(Trigger::Press, true);
        assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, 0));
        assert_eq!(woken.recv().unwrap(), (ended.clone(), 1));
        assert_eq!(handle.snapshot(), (ended, 1));
    }
}

#[test]
fn a_spawn_that_fails_counts() {
    let (handle, _) = handle_with(keys(), || Box::new(Panics), cannot_spawn);
    let woken = snapshots_on_wake(&handle);
    handle.check(Trigger::Press, true);
    assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, 0));
    let failed = UpdateState::Failed(FailureKind::Spawn);
    assert_eq!(woken.recv().unwrap(), (failed.clone(), 1));
    handle.check(Trigger::Press, true);
    assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, 1));
    assert_eq!(woken.recv().unwrap(), (failed, 2));
}

#[test]
fn a_press_during_a_check_does_not_count_twice() {
    let (release, gate) = channel();
    let gate = Arc::new(Mutex::new(gate));
    let (handle, _) = handle_with(
        keys(),
        move || {
            Box::new(Answer {
                body: GOOD,
                gate: Some(Arc::clone(&gate)),
            })
        },
        spawn_thread,
    );
    let woken = snapshots_on_wake(&handle);
    handle.check(Trigger::Press, true);
    assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, 0));
    handle.check(Trigger::Press, true);
    assert_eq!(handle.snapshot(), (UpdateState::Checking, 0));
    release.send(()).unwrap();
    let (state, finished) = woken.recv().unwrap();
    assert!(matches!(state, UpdateState::Newer { .. }));
    assert_eq!(finished, 1);
    assert!(woken.try_recv().is_err());
}

#[test]
fn checking_does_not_count() {
    let (release, gate) = channel();
    let gate = Arc::new(Mutex::new(gate));
    let (handle, _) = handle_with(
        keys(),
        move || {
            Box::new(Answer {
                body: GOOD,
                gate: Some(Arc::clone(&gate)),
            })
        },
        spawn_thread,
    );
    let woken = snapshots_on_wake(&handle);
    handle.check(Trigger::Press, true);
    assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, 0));
    assert_eq!(handle.snapshot(), (UpdateState::Checking, 0));
    release.send(()).unwrap();
    assert_eq!(woken.recv().unwrap().1, 1);
}

/// Checks that alternate: an odd-numbered check ends newer, an even one
/// fails, so a final state names the count it must come with.
fn alternating() -> UpdateHandle {
    let made = AtomicUsize::new(0);
    let (handle, _) = handle_with(
        keys(),
        move || {
            let body = if made.fetch_add(1, Ordering::SeqCst).is_multiple_of(2) {
                GOOD
            } else {
                b""
            };
            Box::new(Answer { body, gate: None })
        },
        spawn_thread,
    );
    handle
}

/// The final state check number `finished` ends with.
fn ended_by(finished: u64) -> UpdateState {
    if finished % 2 == 1 {
        UpdateState::Newer {
            version: Version::parse("0.1.1").unwrap(),
            released: "2026-12-08".to_owned(),
        }
    } else {
        UpdateState::Failed(FailureKind::Malformed)
    }
}

/// Reads snapshots until one shows `checks` ended; every final state's
/// count is above every "checking" count seen before it, and every
/// "checking" count is at least every final count seen before it.
fn spin_on(handle: UpdateHandle, checks: u64) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let (mut last_checking, mut last_final) = (None::<u64>, 0);
        loop {
            let (state, finished) = handle.snapshot();
            match state {
                UpdateState::Idle => assert_eq!(finished, 0),
                UpdateState::Checking => {
                    assert!(finished >= last_final, "checking at {finished}");
                    last_checking = Some(finished);
                }
                ended => {
                    assert!(
                        last_checking.is_none_or(|n| finished > n),
                        "{ended:?} at {finished}"
                    );
                    assert_eq!(ended, ended_by(finished));
                    last_final = finished;
                    if finished == checks {
                        return;
                    }
                }
            }
        }
    })
}

#[test]
fn the_state_and_the_count_change_together() {
    const CHECKS: u64 = 200;
    let handle = alternating();
    let woken = snapshots_on_wake(&handle);
    let reader = spin_on(handle.clone(), CHECKS);
    for check in 0..CHECKS {
        handle.check(Trigger::Press, true);
        assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, check));
        assert_eq!(woken.recv().unwrap(), (ended_by(check + 1), check + 1));
    }
    reader.join().unwrap();
}

/// Every combination of the three conditions, with the gate's answer for
/// the schedule: all three must hold.
fn every_automatic() -> Vec<(Automatic, bool)> {
    let mut all = Vec::new();
    for offered in [false, true] {
        for setting_on in [false, true] {
            for passed in [false, true] {
                let automatic = Automatic {
                    offered,
                    setting_on,
                    passed,
                };
                all.push((automatic, offered && setting_on && passed));
            }
        }
    }
    all
}

#[test]
fn a_press_may_always_check() {
    let all = every_automatic();
    assert_eq!(all.len(), 8);
    for (automatic, _) in all {
        assert!(may_check(Trigger::Press, automatic), "{automatic:?}");
    }
    assert!(Trigger::Press.is_press());
    assert!(!Trigger::Schedule.is_press());
}

#[test]
fn the_schedule_may_check_only_when_offered_on_and_passed() {
    let all = every_automatic();
    assert_eq!(all.iter().filter(|(_, may)| *may).count(), 1);
    for (automatic, may) in all {
        assert_eq!(
            may_check(Trigger::Schedule, automatic),
            may,
            "{automatic:?}"
        );
    }
}

/// Records the address of every request and answers `GOOD` at once.
struct Recorder {
    asked: Arc<Mutex<Vec<String>>>,
}

impl Get for Recorder {
    fn get(&mut self, uri: &Uri, _remaining: Duration) -> Result<Reply, FailureKind> {
        self.asked.lock().unwrap().push(uri.to_string());
        Ok(Reply {
            status: 200,
            location: None,
            body: GOOD.to_vec(),
        })
    }
}

/// A handle that is `offered` the automatic check, whose requests are
/// recorded, the record and the count of checks made.
fn recorded(offered: bool) -> (UpdateHandle, Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>) {
    recorded_with(offered, Unasked::BySelfCheck)
}

/// [`recorded`] with the unasked check decided by `unasked`.
fn recorded_with(
    offered: bool,
    unasked: Unasked,
) -> (UpdateHandle, Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&asked);
    let made = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&made);
    let handle = UpdateHandle::with(
        offered,
        MAC,
        unasked,
        keys(),
        "0.1.0",
        Box::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Box::new(Recorder {
                asked: Arc::clone(&record),
            })
        }),
        spawn_thread,
    );
    (handle, asked, made)
}

/// The verdict that permits the automatic check. The holder is set here,
/// in the updater's tests, where the guard on its setter does not look.
fn passed() -> SelfVerdict {
    SelfVerdict::Passed {
        team: Team::parse("ABCDE12345").unwrap(),
    }
}

/// Asks, waits for the check to end, and gives the record.
fn record_of(trigger: Trigger) -> Vec<String> {
    let (handle, asked, _) = recorded(true);
    handle.self_check().set(passed());
    let woken = snapshots_on_wake(&handle);
    assert_eq!(handle.check(trigger, true), Asked::Started);
    assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, 0));
    assert_eq!(woken.recv().unwrap().1, 1);
    asked.lock().unwrap().clone()
}

#[test]
fn a_scheduled_check_sends_the_same_request_as_a_press() {
    let pressed = record_of(Trigger::Press);
    assert_eq!(pressed.len(), 1, "{pressed:?}");
    assert_eq!(record_of(Trigger::Schedule), pressed);
}

/// A scheduled ask on `handle` with `setting_on` is refused: nothing is
/// asked, the state and the count stay, and no wake comes.
fn refused_and_silent(handle: &UpdateHandle, made: &AtomicUsize, setting_on: bool) {
    let woken = snapshots_on_wake(handle);
    assert_eq!(handle.check(Trigger::Schedule, setting_on), Asked::Refused);
    assert_eq!(made.load(Ordering::SeqCst), 0);
    assert_eq!(handle.snapshot(), (UpdateState::Idle, 0));
    assert!(woken.try_recv().is_err());
}

#[test]
fn a_scheduled_ask_with_the_setting_off_is_refused_and_sends_nothing() {
    let (handle, asked, made) = recorded(true);
    handle.self_check().set(passed());
    refused_and_silent(&handle, &made, false);
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn a_scheduled_ask_where_not_offered_is_refused_and_sends_nothing() {
    let (handle, asked, made) = recorded(false);
    handle.self_check().set(passed());
    refused_and_silent(&handle, &made, true);
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn a_scheduled_ask_while_the_verdict_is_pending_is_refused_and_sends_nothing() {
    let (handle, asked, made) = recorded(true);
    assert_eq!(handle.self_check().verdict(), SelfVerdict::Pending);
    refused_and_silent(&handle, &made, true);
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn a_scheduled_ask_with_each_off_verdict_is_refused_and_sends_nothing() {
    for off in [
        SelfOff::NoTeamEntry,
        SelfOff::BadTeamEntry,
        SelfOff::RequirementText,
        SelfOff::RunningCode(-67050),
        SelfOff::NotABundle,
        SelfOff::Bundle(-67062),
        SelfOff::Panicked,
        SelfOff::Spawn,
    ] {
        let (handle, asked, made) = recorded(true);
        handle.self_check().set(SelfVerdict::Off(off));
        refused_and_silent(&handle, &made, true);
        assert!(asked.lock().unwrap().is_empty(), "{off:?}");
    }
}

/// A started ask on `handle` ends: the state goes to `Checking`, then one
/// check ends.
fn started_and_ended(handle: &UpdateHandle, trigger: Trigger) {
    let woken = snapshots_on_wake(handle);
    assert_eq!(handle.check(trigger, true), Asked::Started);
    assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, 0));
    assert_eq!(woken.recv().unwrap().1, 1);
}

/// A copy that may not check unasked (on Windows: one not in place, or a
/// development build) refuses the schedule whatever the self-check says,
/// and still takes a press.
#[test]
fn a_fixed_false_handle_refuses_a_scheduled_check_and_takes_a_pressed_one() {
    let (handle, asked, made) = recorded_with(true, Unasked::Fixed(false));
    handle.self_check().set(passed());
    assert!(!handle.unasked_allowed());
    refused_and_silent(&handle, &made, true);
    assert!(asked.lock().unwrap().is_empty());
    started_and_ended(&handle, Trigger::Press);
    assert_eq!(made.load(Ordering::SeqCst), 1);
}

/// A copy fixed to check unasked takes the schedule with no self-check
/// verdict at all (Windows has no self-check).
#[test]
fn a_fixed_true_handle_takes_a_scheduled_check() {
    let (handle, _, made) = recorded_with(true, Unasked::Fixed(true));
    assert_eq!(handle.self_check().verdict(), SelfVerdict::Pending);
    assert!(handle.unasked_allowed());
    started_and_ended(&handle, Trigger::Schedule);
    assert_eq!(made.load(Ordering::SeqCst), 1);
}

/// By the self-check, the schedule is refused while the verdict is not
/// `Passed` and taken once it is.
#[test]
fn by_self_check_the_handle_asks_the_verdict() {
    let (handle, _, made) = recorded_with(true, Unasked::BySelfCheck);
    assert!(!handle.unasked_allowed());
    refused_and_silent(&handle, &made, true);
    handle
        .self_check()
        .set(SelfVerdict::Off(SelfOff::NoTeamEntry));
    assert!(!handle.unasked_allowed());
    let (handle, _, made) = recorded_with(true, Unasked::BySelfCheck);
    handle.self_check().set(passed());
    assert!(handle.unasked_allowed());
    started_and_ended(&handle, Trigger::Schedule);
    assert_eq!(made.load(Ordering::SeqCst), 1);
}

#[test]
fn an_ask_during_a_check_is_in_flight() {
    let (release, gate) = channel();
    let gate = Arc::new(Mutex::new(gate));
    let (handle, made) = handle_with(
        keys(),
        move || {
            Box::new(Answer {
                body: GOOD,
                gate: Some(Arc::clone(&gate)),
            })
        },
        spawn_thread,
    );
    handle.self_check().set(passed());
    let woken = snapshots_on_wake(&handle);
    assert_eq!(handle.check(Trigger::Press, true), Asked::Started);
    assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, 0));
    assert_eq!(handle.check(Trigger::Press, false), Asked::InFlight);
    assert_eq!(handle.check(Trigger::Schedule, true), Asked::InFlight);
    release.send(()).unwrap();
    assert_eq!(woken.recv().unwrap().1, 1);
    assert_eq!(made.load(Ordering::SeqCst), 1);
}

#[test]
fn an_ask_on_an_unavailable_handle_says_so() {
    let (handle, made) = handle_with(Vec::new(), || Box::new(Panics), spawn_thread);
    handle.self_check().set(passed());
    assert_eq!(handle.check(Trigger::Press, true), Asked::Unavailable);
    assert_eq!(handle.check(Trigger::Schedule, true), Asked::Unavailable);
    assert_eq!(handle.snapshot(), (UpdateState::Unavailable, 0));
    assert_eq!(made.load(Ordering::SeqCst), 0);
}

#[test]
fn a_spawn_that_fails_is_started_and_ends_failed() {
    let (handle, made) = handle_with(keys(), || Box::new(Panics), cannot_spawn);
    handle.self_check().set(passed());
    let woken = snapshots_on_wake(&handle);
    for (trigger, finished) in [(Trigger::Press, 1), (Trigger::Schedule, 2)] {
        assert_eq!(handle.check(trigger, true), Asked::Started);
        assert_eq!(woken.recv().unwrap().0, UpdateState::Checking);
        assert_eq!(
            woken.recv().unwrap(),
            (UpdateState::Failed(FailureKind::Spawn), finished)
        );
    }
    assert_eq!(made.load(Ordering::SeqCst), 0);
}

#[test]
fn with_no_keys_the_state_is_unavailable_and_nothing_is_asked() {
    let (handle, made) = handle_with(
        Vec::new(),
        || {
            Box::new(Answer {
                body: GOOD,
                gate: None,
            })
        },
        spawn_thread,
    );
    let woken = states_on_wake(&handle);
    assert_eq!(handle.state(), UpdateState::Unavailable);
    handle.check(Trigger::Press, true);
    assert_eq!(handle.state(), UpdateState::Unavailable);
    assert_eq!(made.load(Ordering::SeqCst), 0);
    assert!(woken.try_recv().is_err());
}

#[test]
fn the_wake_is_called_once_per_change_with_no_lock_held() {
    let (handle, made) = handle_with(
        keys(),
        || {
            Box::new(Answer {
                body: GOOD,
                gate: None,
            })
        },
        spawn_thread,
    );
    let woken = states_on_wake(&handle);
    assert_eq!(handle.state(), UpdateState::Idle);
    handle.check(Trigger::Press, true);
    assert_eq!(woken.recv().unwrap(), UpdateState::Checking);
    let newer = UpdateState::Newer {
        version: Version::parse("0.1.1").unwrap(),
        released: "2026-12-08".to_owned(),
    };
    assert_eq!(woken.recv().unwrap(), newer);
    // The check's thread has dropped its sender's last use: no third wake.
    assert!(woken.try_recv().is_err());
    assert_eq!(handle.state(), newer);
    assert_eq!(made.load(Ordering::SeqCst), 1);
}

#[test]
fn a_second_check_while_one_is_in_flight_does_nothing() {
    let (release, gate) = channel();
    let gate = Arc::new(Mutex::new(gate));
    let (handle, made) = handle_with(
        keys(),
        move || {
            Box::new(Answer {
                body: GOOD,
                gate: Some(Arc::clone(&gate)),
            })
        },
        spawn_thread,
    );
    let woken = states_on_wake(&handle);
    handle.check(Trigger::Press, true);
    assert_eq!(woken.recv().unwrap(), UpdateState::Checking);
    handle.check(Trigger::Press, true);
    release.send(()).unwrap();
    assert!(matches!(woken.recv().unwrap(), UpdateState::Newer { .. }));
    assert_eq!(made.load(Ordering::SeqCst), 1);
    assert!(woken.try_recv().is_err());
}

#[test]
fn a_panic_in_the_check_becomes_failed_panicked() {
    let (handle, _) = handle_with(keys(), || Box::new(Panics), spawn_thread);
    let woken = states_on_wake(&handle);
    handle.check(Trigger::Press, true);
    assert_eq!(woken.recv().unwrap(), UpdateState::Checking);
    assert_eq!(
        woken.recv().unwrap(),
        UpdateState::Failed(FailureKind::Panicked)
    );
}

#[test]
fn a_thread_that_cannot_start_is_a_failure_not_a_stuck_check() {
    let (handle, made) = handle_with(
        keys(),
        || {
            Box::new(Answer {
                body: GOOD,
                gate: None,
            })
        },
        cannot_spawn,
    );
    let woken = states_on_wake(&handle);
    handle.check(Trigger::Press, true);
    assert_eq!(woken.recv().unwrap(), UpdateState::Checking);
    assert_eq!(
        woken.recv().unwrap(),
        UpdateState::Failed(FailureKind::Spawn)
    );
    assert_eq!(made.load(Ordering::SeqCst), 0);
    // Not stuck: the next press starts a check again.
    handle.check(Trigger::Press, true);
    assert_eq!(woken.recv().unwrap(), UpdateState::Checking);
}

#[test]
fn a_failed_check_may_be_asked_again() {
    let (handle, made) = handle_with(
        keys(),
        || {
            Box::new(Answer {
                body: b"",
                gate: None,
            })
        },
        spawn_thread,
    );
    let woken = states_on_wake(&handle);
    for _ in 0..2 {
        handle.check(Trigger::Press, true);
        assert_eq!(woken.recv().unwrap(), UpdateState::Checking);
        assert_eq!(
            woken.recv().unwrap(),
            UpdateState::Failed(FailureKind::Malformed)
        );
    }
    assert_eq!(made.load(Ordering::SeqCst), 2);
}

/// The key line (the second) of a minisign public key file's text.
fn key_line(file: &str) -> &str {
    file.lines().nth(1).expect("a key line")
}

#[test]
fn the_key_files_are_minisign_public_key_files() {
    assert_eq!(KEYS.len(), 2);
    for (index, file) in KEYS.iter().enumerate() {
        // The compiled bytes, not a normalised copy: a CRLF checkout fails here.
        assert!(!file.contains('\r'), "key {index}");
        assert!(
            file.ends_with('\n') && !file.ends_with("\n\n"),
            "key {index}"
        );
        let lines: Vec<&str> = file.lines().collect();
        assert_eq!(lines.len(), 2, "key {index}");
        assert!(lines[0].starts_with("untrusted comment: "), "key {index}");
        assert_eq!(lines[1], lines[1].trim(), "key {index}");
        assert!(PublicKey::from_base64(lines[1]).is_ok(), "key {index}");
        assert!(PublicKey::decode(file).is_ok(), "key {index}");
    }
}

#[test]
fn the_key_list_holds_exactly_two_different_keys() {
    assert_eq!(KEYS.len(), 2, "ADR-0026: two keys");
    let (first, second) = (key_line(KEYS[0]), key_line(KEYS[1]));
    assert_ne!(first, second);
    assert_ne!(
        PublicKey::from_base64(first).unwrap(),
        PublicKey::from_base64(second).unwrap()
    );
}

#[test]
fn the_products_keys_are_not_test_keys() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/updater/test.pub");
    let file = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let test_keys = [TEST_KEY, OTHER_TEST_KEY, key_line(&file)];
    assert_eq!(KEYS.len(), 2);
    for file in KEYS {
        assert!(!test_keys.contains(&key_line(file)), "{}", key_line(file));
    }
}

#[test]
fn the_products_keys_refuse_what_the_test_key_signed() {
    let keys = product_keys();
    assert_eq!(keys.len(), 2);
    for signed in [GOOD, OTHER_KEY] {
        assert_eq!(read(signed, &keys, "0.1.0"), Err(ReadError::Signature));
    }
}

/// Reading the state builds no client. In a test build the product's
/// handle cannot connect at all: its client and its thread start panic.
#[test]
fn the_products_handle_starts_idle() {
    for offered in [false, true] {
        let handle = UpdateHandle::new(offered, MAC, Unasked::BySelfCheck);
        assert_eq!(handle.state(), UpdateState::Idle);
    }
}

#[test]
fn a_press_on_the_products_handle_in_a_test_panics() {
    let pressed = std::panic::catch_unwind(|| {
        UpdateHandle::new(false, MAC, Unasked::BySelfCheck).check(Trigger::Press, true)
    });
    let payload = pressed.expect_err("a press on the product's handle went on");
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"a test reached the network")
    );
}

/// Whether `text` names `UpdateHandle` anywhere, comments and strings
/// included, and whether it names `UpdateSeam::of`, which puts a handle in
/// a window: read by lines, CRLF as LF.
fn names_update_handle(text: &str) -> bool {
    text.replace("\r\n", "\n")
        .lines()
        .any(|line| line.contains("UpdateHandle") || line.contains("UpdateSeam::of"))
}

/// `main.rs` split at its first `#[cfg(test)]` line: the product part
/// above it and the test part from it on (empty when there is none).
/// Read by lines, CRLF as LF.
fn product_and_test_parts(text: &str) -> (String, String) {
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.lines().collect();
    let split = lines
        .iter()
        .position(|line| line.trim() == "#[cfg(test)]")
        .unwrap_or(lines.len());
    (lines[..split].join("\n"), lines[split..].join("\n"))
}

/// Every `.rs` file under `dir`, at any depth.
fn rust_files(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// Integration tests, examples, benches and the binary's own tests build
/// the library without its test guard, so the product's handle there
/// would hold the real client: none of them may build it.
#[test]
fn nothing_outside_the_crates_unit_tests_builds_the_products_handle() {
    assert!(names_update_handle("a\r\nlet h = UpdateHandle::new();\r\n"));
    assert!(names_update_handle("// UpdateHandle\n"));
    assert!(names_update_handle("UpdateSeam::of(handle)\n"));
    assert!(!names_update_handle(
        "UpdateSeam::unavailable()\nUpdateSeam::answering(Idle)\n"
    ));
    let (product, tests) = product_and_test_parts("a\r\n#[cfg(test)]\r\nb\r\n");
    assert_eq!((product.as_str(), tests.as_str()), ("a", "#[cfg(test)]\nb"));

    let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for dir in ["tests", "examples", "benches"] {
        let mut files = Vec::new();
        rust_files(&crate_dir.join(dir), &mut files);
        assert!(!files.is_empty(), "no .rs file under {dir}");
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(!names_update_handle(&text), "{}", file.display());
        }
    }

    let main = std::fs::read_to_string(crate_dir.join("src/main.rs")).unwrap();
    let (product, tests) = product_and_test_parts(&main);
    assert!(
        !tests.is_empty(),
        "main.rs's test module was not found: the split looks for a line that is exactly #[cfg(test)]"
    );
    assert_eq!(product.matches("UpdateHandle::new(").count(), 1);
    assert!(!names_update_handle(&tests), "main.rs's tests");
}

/// Whether `start.rs`'s code names `updater::QUIET_LOG_TARGETS`: the
/// marker that its filter drops those targets' events. Line and block
/// comments and string literals are dropped first; CRLF reads as LF. A name,
/// not a filter: see the constant's stated limit.
fn start_names_the_quiet_targets(start: &str) -> bool {
    code_only(&start.replace("\r\n", "\n")).contains("updater::QUIET_LOG_TARGETS")
}

/// `text` without `//` and `/* */` comments and without the contents of
/// `"…"` strings (escapes honoured). Raw strings and char literals holding
/// `"` are not handled: a net for the one name, not a lexer.
fn code_only(text: &str) -> String {
    let (mut code, mut chars) = (String::new(), text.chars().peekable());
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('/', Some('/')) => {
                chars.by_ref().find(|&c| c == '\n');
                code.push('\n');
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                chars
                    .by_ref()
                    .find(|&c| std::mem::replace(&mut last, c) == '*' && c == '/');
            }
            ('"', _) => {
                let mut escaped = false;
                chars.by_ref().find(|&c| {
                    let end = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    end
                });
                code.push_str("\"\"");
            }
            _ => code.push(c),
        }
    }
    code
}

#[test]
fn the_quiet_targets_check_reads_code_not_comments() {
    for line in [
        "filter(updater::QUIET_LOG_TARGETS);",
        "use crate::updater::QUIET_LOG_TARGETS;",
    ] {
        assert!(start_names_the_quiet_targets(&format!("a\n{line}\n")));
        assert!(start_names_the_quiet_targets(&format!("a\r\n{line}\r\n")));
    }
    for text in [
        "// updater::QUIET_LOG_TARGETS\n",
        "let a = 1; // updater::QUIET_LOG_TARGETS\r\n",
        "QUIET_LOG_TARGETS\n",
        "/* updater::QUIET_LOG_TARGETS */\n",
        "/*\nupdater::QUIET_LOG_TARGETS\n*/\r\n",
        "let s = \"updater::QUIET_LOG_TARGETS\";\n",
        "",
    ] {
        assert!(!start_names_the_quiet_targets(text), "{text:?}");
    }
}

#[test]
fn the_quiet_targets_are_the_clients_and_tls_crates() {
    assert_eq!(
        QUIET_LOG_TARGETS,
        ["ureq", "ureq_proto", "rustls", "rustls_platform_verifier"]
    );
}

#[test]
fn the_log_is_quiet_for_the_updaters_targets() {
    let start = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/start.rs"),
    )
    .unwrap();
    assert!(
        start_names_the_quiet_targets(&start),
        "start.rs must drop the events of updater::QUIET_LOG_TARGETS"
    );
}

#[test]
fn a_wake_that_panics_stops_neither_the_check_nor_the_next_press() {
    let (handle, made) = handle_with(
        keys(),
        || {
            Box::new(Answer {
                body: GOOD,
                gate: None,
            })
        },
        spawn_thread,
    );
    let (send, woken) = channel();
    let reader = handle.clone();
    handle.set_wake(Arc::new(move || {
        let _ = send.send(reader.state());
        panic!("a wake that panics");
    }));
    for _ in 0..2 {
        handle.check(Trigger::Press, true);
        assert_eq!(woken.recv().unwrap(), UpdateState::Checking);
        assert!(matches!(woken.recv().unwrap(), UpdateState::Newer { .. }));
    }
    assert_eq!(made.load(Ordering::SeqCst), 2);
}

/// A file as a verified table gives it.
fn a_file(name: &str) -> Result<Payload, PayloadError> {
    Ok(Payload::File {
        file: name.to_owned(),
        size: 7,
        sha256: "0".repeat(64),
    })
}

/// What a check that found `version` with `file` keeps.
fn found(version: &str, file: Result<Payload, PayloadError>) -> Found {
    Found {
        version: Version::parse(version).unwrap(),
        released: "2026-12-08".to_owned(),
        file,
        target: MAC,
    }
}

/// A verified "newer" that found `version` with `file` as its macOS table
/// and no Windows table.
fn newer(version: &str, file: Result<Payload, PayloadError>) -> Result<Verdict, FailureKind> {
    newer_with(
        version,
        Payloads {
            macos_arm64: file,
            windows_x64: Ok(Payload::None),
            windows_arm64: Ok(Payload::None),
        },
    )
}

/// A verified "newer" that found `version` with `files`.
fn newer_with(version: &str, files: Payloads) -> Result<Verdict, FailureKind> {
    Ok(Verdict::Newer {
        version: Version::parse(version).unwrap(),
        released: "2026-12-08".to_owned(),
        files,
    })
}

/// A handle keeps the table of its own target, and none without one.
#[test]
fn a_newer_check_keeps_the_file_of_the_handles_target() {
    let files = Payloads {
        macos_arm64: a_file("a.zip"),
        windows_x64: a_file("x64.exe"),
        windows_arm64: a_file("arm64.exe"),
    };
    for (target, file) in [
        (MAC, a_file("a.zip")),
        (Some(Target::WindowsX64), a_file("x64.exe")),
        (Some(Target::WindowsArm64), a_file("arm64.exe")),
        (None, Ok(Payload::None)),
    ] {
        let handle = UpdateHandle::with(
            true,
            target,
            Unasked::BySelfCheck,
            keys(),
            "0.1.0",
            Box::new(|| Box::new(Panics)),
            spawn_thread,
        );
        handle.shared.finish(newer_with("0.2.0", files.clone()));
        let kept = handle.found().2.expect("a find");
        assert_eq!((kept.file, kept.target), (file, target), "{target:?}");
    }
}

fn newer_state(version: &str) -> UpdateState {
    UpdateState::Newer {
        version: Version::parse(version).unwrap(),
        released: "2026-12-08".to_owned(),
    }
}

const EVERY_FAILURE: [FailureKind; 12] = [
    FailureKind::Connect,
    FailureKind::Tls,
    FailureKind::Timeout,
    FailureKind::Status,
    FailureKind::Redirect,
    FailureKind::TooLong,
    FailureKind::Malformed,
    FailureKind::Signature,
    FailureKind::Format,
    FailureKind::TooOldToRead,
    FailureKind::Panicked,
    FailureKind::Spawn,
];

/// Each kind's place in [`EVERY_FAILURE`]. The match has no wildcard arm,
/// so a new kind does not compile until it is placed, and the test below
/// then fails until the list holds it.
fn place_in_every_failure(kind: FailureKind) -> usize {
    match kind {
        FailureKind::Connect => 0,
        FailureKind::Tls => 1,
        FailureKind::Timeout => 2,
        FailureKind::Status => 3,
        FailureKind::Redirect => 4,
        FailureKind::TooLong => 5,
        FailureKind::Malformed => 6,
        FailureKind::Signature => 7,
        FailureKind::Format => 8,
        FailureKind::TooOldToRead => 9,
        FailureKind::Panicked => 10,
        FailureKind::Spawn => 11,
    }
}

#[test]
fn every_failure_lists_each_kind_once() {
    for (at, kind) in EVERY_FAILURE.into_iter().enumerate() {
        assert_eq!(place_in_every_failure(kind), at, "{kind:?}");
    }
}

#[test]
fn a_finished_check_logs_a_fixed_word_for_each_outcome() {
    assert_eq!(outcome(&Ok(Verdict::UpToDate)), "up to date");
    assert_eq!(outcome(&newer("0.2.0", a_file("a.zip"))), "newer release");
    assert_eq!(outcome(&newer("0.2.0", Ok(Payload::None))), "newer release");
    let words: Vec<&str> = EVERY_FAILURE
        .into_iter()
        .map(|kind| outcome(&Err(kind)))
        .collect();
    assert_eq!(
        words,
        [
            "failed: connect",
            "failed: tls",
            "failed: timeout",
            "failed: status",
            "failed: redirect",
            "failed: too long",
            "failed: malformed",
            "failed: signature",
            "failed: format",
            "failed: too old to read",
            "failed: panicked",
            "failed: spawn",
        ]
    );
}

#[test]
fn a_newer_check_keeps_the_version_and_its_file() {
    let handle = answering(GOOD, "0.1.0");
    assert_eq!(handle.found(), (UpdateState::Idle, 0, None));
    handle.shared.finish(newer("0.2.0", a_file("a.zip")));
    assert_eq!(
        handle.found(),
        (
            newer_state("0.2.0"),
            1,
            Some(found("0.2.0", a_file("a.zip")))
        )
    );
}

#[test]
fn a_newer_check_with_a_bad_or_too_large_table_keeps_it() {
    for file in [
        Err(PayloadError::NotATable),
        Err(PayloadError::File),
        Err(PayloadError::Size),
        Err(PayloadError::Sha256),
        Ok(Payload::TooLarge),
    ] {
        let handle = answering(GOOD, "0.1.0");
        handle.shared.finish(newer("0.2.0", file.clone()));
        assert_eq!(
            handle.found().2,
            Some(found("0.2.0", file.clone())),
            "{file:?}"
        );
    }
}

#[test]
fn a_failed_check_leaves_what_was_kept() {
    for kind in EVERY_FAILURE {
        let handle = answering(GOOD, "0.1.0");
        handle.shared.finish(newer("0.2.0", a_file("a.zip")));
        handle.shared.finish(Err(kind));
        assert_eq!(
            handle.found(),
            (
                UpdateState::Failed(kind),
                2,
                Some(found("0.2.0", a_file("a.zip")))
            ),
            "{kind:?}"
        );
    }
}

#[test]
fn a_verified_up_to_date_clears_it() {
    let handle = answering(GOOD, "0.1.0");
    handle.shared.finish(newer("0.2.0", a_file("a.zip")));
    handle.shared.finish(Ok(Verdict::UpToDate));
    assert_eq!(handle.found(), (UpdateState::UpToDate, 2, None));
}

#[test]
fn a_lower_newer_version_replaces_it() {
    let handle = answering(GOOD, "0.1.0");
    handle.shared.finish(newer("0.3.0", a_file("b.zip")));
    handle.shared.finish(newer("0.2.0", a_file("a.zip")));
    assert_eq!(
        handle.found(),
        (
            newer_state("0.2.0"),
            2,
            Some(found("0.2.0", a_file("a.zip")))
        )
    );
}

#[test]
fn a_newer_version_without_a_file_replaces_one_with_a_file() {
    let handle = answering(GOOD, "0.1.0");
    handle.shared.finish(newer("0.2.0", a_file("a.zip")));
    handle.shared.finish(newer("0.3.0", Ok(Payload::None)));
    assert_eq!(handle.found().2, Some(found("0.3.0", Ok(Payload::None))));
}

/// The kind of a missing file is a fixed word, never the table's text.
#[test]
fn no_file_gives_a_fixed_word_for_each_kind() {
    assert_eq!(found("0.2.0", a_file("a.zip")).no_file(), None);
    assert_eq!(found("0.2.0", Ok(Payload::None)).no_file(), Some("none"));
    assert_eq!(
        found("0.2.0", Ok(Payload::TooLarge)).no_file(),
        Some("too large")
    );
    for error in [
        PayloadError::NotToml,
        PayloadError::NotATable,
        PayloadError::File,
        PayloadError::Size,
        PayloadError::Sha256,
    ] {
        assert_eq!(found("0.2.0", Err(error)).no_file(), Some("malformed"));
    }
}

/// What a check of the signed fixture from 0.1.0 keeps: 0.1.1 with no file.
fn the_fixtures_find() -> Found {
    found("0.1.1", Ok(Payload::None))
}

#[test]
fn a_check_that_finds_the_fixture_keeps_it_with_no_file() {
    let (handle, made) = handle_with(
        keys(),
        || {
            Box::new(Answer {
                body: GOOD,
                gate: None,
            })
        },
        spawn_thread,
    );
    let woken = snapshots_on_wake(&handle);
    assert_eq!(handle.check(Trigger::Press, true), Asked::Started);
    assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, 0));
    assert_eq!(woken.recv().unwrap().1, 1);
    assert_eq!(
        handle.found(),
        (newer_state("0.1.1"), 1, Some(the_fixtures_find()))
    );
    assert_eq!(made.load(Ordering::SeqCst), 1);
}

/// Fails to connect once `gate` lets it go.
struct Refuses {
    gate: Arc<Mutex<Receiver<()>>>,
}

impl Get for Refuses {
    fn get(&mut self, _uri: &Uri, _remaining: Duration) -> Result<Reply, FailureKind> {
        self.gate.lock().unwrap().recv().unwrap();
        Err(FailureKind::Connect)
    }
}

#[test]
fn a_later_failed_check_leaves_what_the_handle_kept() {
    let (release, gate) = channel();
    let gate = Arc::new(Mutex::new(gate));
    let asked = AtomicUsize::new(0);
    let (handle, made) = handle_with(
        keys(),
        move || -> Box<dyn Get> {
            if asked.fetch_add(1, Ordering::SeqCst) == 0 {
                Box::new(Answer {
                    body: GOOD,
                    gate: None,
                })
            } else {
                Box::new(Refuses {
                    gate: Arc::clone(&gate),
                })
            }
        },
        spawn_thread,
    );
    let woken = snapshots_on_wake(&handle);
    handle.check(Trigger::Press, true);
    assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, 0));
    assert_eq!(woken.recv().unwrap().1, 1);

    assert_eq!(handle.check(Trigger::Press, true), Asked::Started);
    assert_eq!(
        handle.found(),
        (UpdateState::Checking, 1, Some(the_fixtures_find()))
    );
    release.send(()).unwrap();
    assert_eq!(woken.recv().unwrap(), (UpdateState::Checking, 1));
    assert_eq!(woken.recv().unwrap().1, 2);
    assert_eq!(
        handle.found(),
        (
            UpdateState::Failed(FailureKind::Connect),
            2,
            Some(the_fixtures_find())
        )
    );
    assert_eq!(made.load(Ordering::SeqCst), 2);
}

#[test]
fn a_spawn_failure_leaves_what_was_kept() {
    let (handle, made) = handle_with(keys(), || Box::new(Panics), cannot_spawn);
    handle.shared.finish(newer("0.2.0", a_file("a.zip")));
    assert_eq!(handle.check(Trigger::Press, true), Asked::Started);
    assert_eq!(
        handle.found(),
        (
            UpdateState::Failed(FailureKind::Spawn),
            2,
            Some(found("0.2.0", a_file("a.zip")))
        )
    );
    assert_eq!(made.load(Ordering::SeqCst), 0);
}

#[test]
fn a_wake_may_read_the_state_and_replace_itself() {
    let (handle, _) = handle_with(
        keys(),
        || {
            Box::new(Answer {
                body: GOOD,
                gate: None,
            })
        },
        spawn_thread,
    );
    let (first_send, first) = channel();
    let (second_send, second) = channel();
    let reader = handle.clone();
    let second_send = Mutex::new(Some(second_send));
    handle.set_wake(Arc::new(move || {
        // Both calls take the handle's locks: a lock held around the wake
        // would deadlock here.
        let _ = first_send.send(reader.state());
        if let Some(send) = second_send.lock().unwrap().take() {
            let later = reader.clone();
            reader.set_wake(Arc::new(move || {
                let _ = send.send(later.state());
            }));
        }
    }));
    handle.check(Trigger::Press, true);
    assert_eq!(first.recv().unwrap(), UpdateState::Checking);
    assert!(matches!(second.recv().unwrap(), UpdateState::Newer { .. }));
    assert!(first.try_recv().is_err());
}
