// SPDX-License-Identifier: GPL-3.0-or-later
//! The channel over pipes inside this one test process: both ends of every
//! pipe are here, so a record, a full pipe, the reader's or the writer's
//! end and the local ask need no second process. No test reads a clock or
//! sleeps; a wait that must end by an event is long, one that must find
//! nothing is a zero wait.

use std::os::fd::AsRawFd;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::macos::pipe::{
    self, FrameNotify, PipeReceiver, PipeSender, PipeWake, channel, flags_of,
};
use crate::process::child::{Ender, Exit};
use crate::process::records::{Decoded, Decoder, RECORD_BYTES, Record};
use crate::process::seams::{Notify, PeerGone, Put, Receiver, Sender, Wake, Waker, Woke};

/// A wait that only a broken implementation reaches the end of.
const LONG: Duration = Duration::from_secs(30);

fn record(n: u8) -> [u8; RECORD_BYTES] {
    [n; RECORD_BYTES]
}

/// Takes everything there now.
fn drain(receiver: &mut PipeReceiver) -> Vec<u8> {
    let mut taken = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        match receiver.take(&mut buffer) {
            Ok(0) | Err(PeerGone) => return taken,
            Ok(n) => taken.extend_from_slice(&buffer[..n]),
        }
    }
}

#[test]
fn a_record_put_is_taken_whole() {
    let (mut sender, mut receiver, _wake) = channel().unwrap();
    assert_eq!(sender.put(&record(7)), Put::Done);
    let mut into = [0; RECORD_BYTES];
    assert_eq!(receiver.take(&mut into), Ok(RECORD_BYTES));
    assert_eq!(into, record(7));
}

#[test]
fn a_full_pipe_says_full_and_writes_nothing() {
    let (mut sender, mut receiver, _wake) = channel().unwrap();
    let mut put = 0usize;
    while sender.put(&record(1)) == Put::Done {
        put += 1;
    }
    // The figure `FrameNotify::frame`'s comment states (macOS 26.6.2).
    assert_eq!(put, 1024);
    assert_eq!(drain(&mut receiver).len(), put * RECORD_BYTES);
    // A record longer than the pipe's atomic write is never written in part.
    assert_eq!(sender.put(&[2; libc::PIPE_BUF + 1]), Put::Full);
    assert!(drain(&mut receiver).is_empty());
}

#[test]
fn a_sender_whose_reader_is_gone_says_peer_gone_and_the_process_lives() {
    let (mut sender, receiver, wake) = channel().unwrap();
    drop((receiver, wake));
    assert_eq!(sender.put(&record(3)), Put::PeerGone);
    assert_eq!(sender.put(&record(3)), Put::PeerGone);
}

#[test]
fn take_says_nothing_then_bytes_then_the_end() {
    let (mut sender, mut receiver, _wake) = channel().unwrap();
    let mut into = [0; RECORD_BYTES];
    assert_eq!(receiver.take(&mut into), Ok(0));
    assert_eq!(sender.put(&record(4)), Put::Done);
    drop(sender);
    assert_eq!(receiver.take(&mut into), Ok(RECORD_BYTES));
    assert_eq!(into, record(4));
    assert_eq!(receiver.take(&mut into), Err(PeerGone));
}

#[test]
fn a_wake_reports_a_record() {
    let (mut sender, _receiver, mut wake) = channel().unwrap();
    assert_eq!(sender.put(&record(5)), Put::Done);
    assert_eq!(wake.wait(LONG), Woke::Record);
}

/// Darwin documents neither `POLLHUP` nor `POLLIN` for a pipe whose writer
/// is gone: either is right, as long as the end follows.
#[test]
fn a_wake_at_the_peers_end_leads_to_the_end() {
    let (sender, mut receiver, mut wake) = channel().unwrap();
    drop(sender);
    let woke = wake.wait(LONG);
    let mut into = [0; RECORD_BYTES];
    match woke {
        Woke::PeerGone => {}
        Woke::Record => assert_eq!(receiver.take(&mut into), Err(PeerGone)),
        other => panic!("the wake said {other:?} at the peer's end"),
    }
}

#[test]
fn a_wake_reports_nothing_within_a_zero_wait() {
    let (_sender, _receiver, mut wake) = channel().unwrap();
    assert_eq!(wake.wait(Duration::ZERO), Woke::TimedOut);
}

#[test]
fn an_ask_made_before_the_wait_is_returned_once() {
    let (_sender, _receiver, mut wake) = channel().unwrap();
    let waker = wake.waker();
    waker.ask();
    waker.ask();
    assert_eq!(wake.wait(LONG), Woke::Asked);
    assert_eq!(wake.wait(Duration::ZERO), Woke::TimedOut);
}

#[test]
fn an_ask_during_the_wait_ends_it() {
    let (_sender, _receiver, mut wake) = channel().unwrap();
    let waker = wake.waker();
    let asking = thread::spawn(move || waker.ask());
    assert_eq!(wake.wait(LONG), Woke::Asked);
    asking.join().unwrap();
}

#[test]
fn an_ask_after_the_wake_is_dropped_does_nothing() {
    let (_sender, _receiver, wake) = channel().unwrap();
    let waker = pipe::concrete_waker(&wake);
    assert!(waker.holds_its_end());
    drop(wake);
    waker.ask();
    assert!(!waker.holds_its_end());
}

#[test]
fn every_end_made_in_the_host_is_close_on_exec() {
    let (host_sender, child_read) = pipe::to_child().unwrap();
    let (child_write, host_receiver, wake) = pipe::from_child().unwrap();
    let mut ends = vec![
        host_sender.as_raw_fd(),
        child_read.as_raw_fd(),
        child_write.as_raw_fd(),
        host_receiver.as_raw_fd(),
        pipe::asks_fd(&wake),
    ];
    ends.extend(pipe::waker_fd(&wake));
    assert_eq!(ends.len(), 6);
    for fd in ends {
        assert!(flags_of(fd).unwrap().close_on_exec, "{fd}");
    }
}

/// The child's ends stay blocking in the host: a child that reads them
/// as plain descriptors (a shell) waits; the capture child makes its own
/// non-blocking.
#[test]
fn the_hosts_ends_are_non_blocking() {
    let (host_sender, child_read) = pipe::to_child().unwrap();
    let (child_write, host_receiver, wake) = pipe::from_child().unwrap();
    let host = [
        host_sender.as_raw_fd(),
        host_receiver.as_raw_fd(),
        pipe::asks_fd(&wake),
    ];
    for fd in host {
        assert!(flags_of(fd).unwrap().non_blocking, "{fd}");
    }
    for fd in [child_read.as_raw_fd(), child_write.as_raw_fd()] {
        assert!(!flags_of(fd).unwrap().non_blocking, "{fd}");
    }
}

fn notice_on(sender: PipeSender, exit: Exit) -> FrameNotify<PipeSender> {
    FrameNotify::new(Arc::new(Mutex::new(sender)), Ender::new(exit))
}

/// An exit that records its code and unwinds, as a fake process's does.
fn recording_exit() -> (Exit, Arc<Mutex<Option<u8>>>) {
    let code = Arc::new(Mutex::new(None));
    let recorded = Arc::clone(&code);
    let exit: Exit = Arc::new(move |c| {
        *recorded.lock().unwrap() = Some(c);
        panic!("the child exits {c}");
    });
    (exit, code)
}

#[test]
fn a_frame_notice_is_the_frame_published_record() {
    let (sender, mut receiver, _wake) = channel().unwrap();
    let (exit, code) = recording_exit();
    let mut notice = notice_on(sender, exit);
    notice.frame();
    let mut decoder = Decoder::default();
    assert_eq!(
        decoder.next(|into| receiver.take(into).ok()),
        Decoded::Record(Record::FramePublished)
    );
    assert_eq!(*code.lock().unwrap(), None);
}

#[test]
fn a_frame_notice_on_a_full_pipe_ends_the_child() {
    let (mut sender, _receiver, _wake) = channel().unwrap();
    while sender.put(&record(1)) == Put::Done {}
    let (exit, code) = recording_exit();
    let mut notice = notice_on(sender, exit);
    assert!(catch_unwind(AssertUnwindSafe(|| notice.frame())).is_err());
    assert_eq!(*code.lock().unwrap(), Some(1));
    // And on a pipe whose reader is gone.
    let (sender, receiver, wake) = channel().unwrap();
    drop((receiver, wake));
    let (exit, code) = recording_exit();
    let mut notice = notice_on(sender, exit);
    assert!(catch_unwind(AssertUnwindSafe(|| notice.frame())).is_err());
    assert_eq!(*code.lock().unwrap(), Some(1));
}

#[test]
fn inherited_ends_of_the_wrong_direction_are_refused() {
    let (sender, receiver, _wake) = channel().unwrap();
    let (read, write) = (receiver.as_raw_fd(), sender.as_raw_fd());
    // Crossed: a write end where the read end belongs, and the other way.
    assert!(pipe::check_inherited(write, read).is_err());
    assert!(pipe::check_inherited(read, read).is_err());
    assert!(pipe::check_inherited(write, write).is_err());
    assert!(pipe::check_inherited(read, write).is_ok());
    // A descriptor that is not a pipe.
    let file = std::fs::File::open("/dev/null").unwrap();
    assert!(pipe::check_inherited(file.as_raw_fd(), write).is_err());
    // A number nothing is open on.
    assert!(pipe::check_inherited(-1, write).is_err());
}

#[test]
fn the_wake_is_a_wake_of_the_receivers_pipe() {
    // The wake shares the receiver's descriptor, so dropping one keeps the
    // other working.
    let (mut sender, receiver, mut wake): (PipeSender, PipeReceiver, PipeWake) = channel().unwrap();
    drop(receiver);
    assert_eq!(sender.put(&record(6)), Put::Done);
    assert_eq!(wake.wait(LONG), Woke::Record);
}

/// This test binary is not the helper started in a role: the helpers'
/// take refuses and leaves descriptors 3 and 4, which this test holds as
/// a pipe's ends (as a job server's could be), open and its own.
/// It assumes one test per process (nextest), as `place_at` does.
#[test]
fn the_helpers_take_refuses_outside_the_helper_binary() {
    let held: Vec<std::fs::File> = (0..2)
        .map(|_| std::fs::File::open("/dev/null").unwrap())
        .collect();
    let numbers: Vec<i32> = held.iter().map(AsRawFd::as_raw_fd).collect();
    assert_eq!(
        numbers,
        [3, 4],
        "3 and 4 were not free in this test process"
    );
    let (_sender, read) = pipe::to_child().unwrap();
    let (write, _receiver, _wake) = pipe::from_child().unwrap();
    drop(held);
    let read = crate::macos::spawn::place_at(read, 3).unwrap();
    let write = crate::macos::spawn::place_at(write, 4).unwrap();
    assert!(pipe::inherited_for_helper().is_err());
    assert!(pipe::check_inherited(3, 4).is_ok());
    drop((read, write));
}
