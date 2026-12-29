// SPDX-License-Identifier: GPL-3.0-or-later
//! The child's start and its life seen from the host: real children are
//! `/bin/sh -c …`, and only what a test set up is asserted of them; the
//! state machine of the reap is driven through its seam, so that a reap
//! that never returns can be had on purpose. No test reads a clock or
//! sleeps: a child ends because the test closes its pipe or kills it, and
//! every wait that must end does so on that event.

use std::ffi::CStr;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::macos::pipe::{self, PipeReceiver, PipeSender, PipeWake};
use crate::macos::spawn::{
    self, ChildProcess, Event, Probe, ProcessOps, SpawnPlan, spawn, wait_status_of,
};
use crate::process::seams::{Exited, PeerGone, Put, Receiver, Sender, Wake};

/// A wait that only a broken implementation reaches the end of.
const LONG: Duration = Duration::from_secs(30);

/// A child of `/bin/sh -c script`, with the host's ends of its pipes;
/// killed and waited for when dropped.
struct Shell {
    child: Option<ChildProcess>,
    to_child: Option<PipeSender>,
    from_child: PipeReceiver,
    wake: PipeWake,
}

impl Shell {
    fn start(script: &CStr) -> Shell {
        let (to_child, child_read) = pipe::to_child().unwrap();
        let (child_write, from_child, wake) = pipe::from_child().unwrap();
        Shell::with_ends(
            script,
            to_child,
            &child_read,
            &child_write,
            from_child,
            wake,
        )
    }

    fn with_ends(
        script: &CStr,
        to_child: PipeSender,
        child_read: &OwnedFd,
        child_write: &OwnedFd,
        from_child: PipeReceiver,
        wake: PipeWake,
    ) -> Shell {
        let plan = SpawnPlan {
            exe: c"/bin/sh",
            args: &[c"-c", script],
            to_child: child_read.as_raw_fd(),
            from_child: child_write.as_raw_fd(),
        };
        Shell {
            child: Some(spawn(&plan).unwrap()),
            to_child: Some(to_child),
            from_child,
            wake,
        }
    }

    fn child(&self) -> &ChildProcess {
        self.child.as_ref().unwrap()
    }

    /// Closes the host's pipe to the child: a child reading it ends.
    fn close_input(&mut self) {
        self.to_child = None;
    }

    /// The child's output up to its end.
    fn output(&mut self) -> Vec<u8> {
        let mut taken = Vec::new();
        let mut buffer = [0; 256];
        loop {
            match self.from_child.take(&mut buffer) {
                Ok(0) => {
                    self.wake.wait(LONG);
                }
                Ok(n) => taken.extend_from_slice(&buffer[..n]),
                Err(PeerGone) => return taken,
            }
        }
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        if let Some(child) = &self.child {
            child.terminate();
            child.wait(LONG);
        }
    }
}

/// Waits on the input pipe: ends when the host closes it.
const READS_ITS_PIPE: &CStr = c"read line <&3; exit 5";

#[test]
fn a_child_that_exits_is_seen_and_reaped() {
    let shell = Shell::start(c"exit 7");
    let pid = shell.child().pid();
    assert!(shell.child().wait(LONG));
    assert!(shell.child().has_exited());
    assert_eq!(wait_status_of(pid, LONG).and_then(|s| s.code()), Some(7));
}

#[test]
fn wait_with_no_time_says_false_while_it_runs() {
    let mut shell = Shell::start(READS_ITS_PIPE);
    assert!(!shell.child().wait(Duration::ZERO));
    assert!(!shell.child().has_exited());
    shell.close_input();
    assert!(shell.child().wait(LONG));
}

#[test]
fn terminate_ends_a_child_that_would_not_end() {
    let shell = Shell::start(c"trap '' TERM INT HUP; read line <&3; exit 5");
    let pid = shell.child().pid();
    shell.child().terminate();
    assert!(shell.child().wait(LONG));
    let status = wait_status_of(pid, LONG).unwrap();
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}

#[test]
fn terminate_twice_and_after_the_reap_signals_nothing() {
    let shell = Shell::start(READS_ITS_PIPE);
    shell.child().terminate();
    assert_eq!(shell.child().kills(), 1);
    assert!(shell.child().wait(LONG));
    shell.child().terminate();
    shell.child().terminate();
    assert_eq!(shell.child().kills(), 1);
}

#[test]
fn two_threads_wait_for_one_child() {
    let mut shell = Shell::start(READS_ITS_PIPE);
    let child = Arc::new(shell.child.take().unwrap());
    let waiters: Vec<JoinHandle<bool>> = (0..2)
        .map(|_| {
            let child = Arc::clone(&child);
            thread::spawn(move || child.wait(LONG))
        })
        .collect();
    shell.close_input();
    for waiter in waiters {
        assert!(waiter.join().unwrap());
    }
    assert!(child.has_exited());
}

/// The reap is seen in the status slot, which only a reap fills (the
/// process event comes before it).
#[test]
fn a_dropped_unreaped_child_is_reaped() {
    let mut shell = Shell::start(READS_ITS_PIPE);
    let pid = shell.child().pid();
    drop(shell.child.take());
    shell.close_input();
    assert_eq!(wait_status_of(pid, LONG).and_then(|s| s.code()), Some(5));
}

/// The child's ends are put at 4 (its read end) and 3 (its write end)
/// first: a spawn that `dup2`ed them in place would overwrite one with
/// the other.
#[test]
fn sources_at_low_numbers_are_moved_before_the_spawn() {
    // Holds 3 and 4 while the pipes are made, so that they are free for
    // the child's ends afterwards (nothing else in this process opens).
    let held: Vec<std::fs::File> = (0..2)
        .map(|_| std::fs::File::open("/dev/null").unwrap())
        .collect();
    let numbers: Vec<i32> = held.iter().map(AsRawFd::as_raw_fd).collect();
    assert_eq!(
        numbers,
        [3, 4],
        "3 and 4 were not free in this test process"
    );
    let (to_child, read) = pipe::to_child().unwrap();
    let (write, from_child, wake) = pipe::from_child().unwrap();
    drop(held);
    let read = spawn::place_at(read, 4).unwrap();
    let write = spawn::place_at(write, 3).unwrap();
    assert_eq!((read.as_raw_fd(), write.as_raw_fd()), (4, 3));
    let echo = c"read line <&3; printf '%s' \"$line\" >&4";
    let mut shell = Shell::with_ends(echo, to_child, &read, &write, from_child, wake);
    drop((read, write));
    let sender = shell.to_child.as_mut().unwrap();
    assert_eq!(sender.put(b"crossed\n"), Put::Done);
    shell.close_input();
    assert_eq!(shell.output(), b"crossed");
}

/// What the seam's steps say, and what it counted.
#[derive(Default)]
struct Scripted {
    probe_says_exited: AtomicBool,
    reapers_fail: bool,
    reapers: AtomicU64,
    kills: AtomicU64,
    released: Mutex<bool>,
    release: Condvar,
    threads: Mutex<Vec<JoinHandle<()>>>,
    /// The exit event waits for [`Scripted::allow_the_event`].
    event_gated: bool,
    event_calls: AtomicU64,
    /// Each event's timeout, and when the event was entered (read inside
    /// the seam, after the wait under test began).
    events: Mutex<Vec<(Duration, Instant)>>,
    entered: Condvar,
    event_allowed: Mutex<bool>,
    allowed: Condvar,
}

impl Scripted {
    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.release.notify_all();
    }

    /// Waits until the exit event was entered; then lets it say `Exited`.
    fn allow_the_event(&self) -> Instant {
        let events = self.events.lock().unwrap();
        drop(self.entered.wait_while(events, |e| e.is_empty()).unwrap());
        let allowed_at = Instant::now();
        *self.event_allowed.lock().unwrap() = true;
        self.allowed.notify_all();
        allowed_at
    }

    fn join(&self) {
        for thread in std::mem::take(&mut *self.threads.lock().unwrap()) {
            thread.join().unwrap();
        }
    }
}

impl ProcessOps for Scripted {
    fn probe(&self, _pid: i32) -> Probe {
        if self.probe_says_exited.load(Ordering::SeqCst) {
            Probe::Reaped(None)
        } else {
            Probe::Running
        }
    }

    fn exit_event(&self, _pid: i32, timeout: Duration) -> Event {
        self.event_calls.fetch_add(1, Ordering::SeqCst);
        self.events.lock().unwrap().push((timeout, Instant::now()));
        self.entered.notify_all();
        if self.event_gated {
            let allowed = self.event_allowed.lock().unwrap();
            drop(self.allowed.wait_while(allowed, |a| !*a).unwrap());
        }
        Event::Exited
    }

    fn reap(&self, _pid: i32) -> Option<i32> {
        let released = self.released.lock().unwrap();
        drop(self.release.wait_while(released, |r| !*r).unwrap());
        None
    }

    fn kill(&self, _pid: i32) {
        self.kills.fetch_add(1, Ordering::SeqCst);
    }

    fn start_reaper(&self, work: Box<dyn FnOnce() + Send>) -> bool {
        if self.reapers_fail {
            return false;
        }
        self.reapers.fetch_add(1, Ordering::SeqCst);
        self.threads.lock().unwrap().push(thread::spawn(work));
        true
    }
}

/// A pid no test signals: the seam answers for it.
const SCRIPTED_PID: i32 = 0x7fff_fff0;

#[test]
fn a_reap_that_does_not_return_blocks_nobody() {
    let ops = Arc::new(Scripted::default());
    let child = Arc::new(ChildProcess::with_ops(SCRIPTED_PID, ops.clone()));
    assert!(!child.wait(Duration::ZERO));
    let asking = Arc::clone(&child);
    assert!(!thread::spawn(move || asking.has_exited()).join().unwrap());
    child.terminate();
    assert_eq!(ops.kills.load(Ordering::SeqCst), 0);
    assert!(!child.wait(Duration::ZERO));
    assert_eq!(ops.reapers.load(Ordering::SeqCst), 1);
    ops.release();
    assert!(child.wait(LONG));
    assert!(child.has_exited());
    ops.join();
}

#[test]
fn a_reap_thread_that_cannot_be_made_leaves_the_child_running() {
    let ops = Arc::new(Scripted {
        reapers_fail: true,
        ..Scripted::default()
    });
    let child = ChildProcess::with_ops(SCRIPTED_PID, ops.clone());
    assert!(!child.wait(Duration::ZERO));
    // Still running, not stuck reaping: a terminate signals, and a later
    // probe decides.
    child.terminate();
    assert_eq!(ops.kills.load(Ordering::SeqCst), 1);
    ops.probe_says_exited.store(true, Ordering::SeqCst);
    assert!(child.wait(Duration::ZERO));
    assert!(child.has_exited());
    assert_eq!(ops.reapers.load(Ordering::SeqCst), 0);
}

/// The exit event's wait and then the reap's (a reap that never returns)
/// share one timeout: what the second is given is at most what was left
/// once the first had used its part. Ordered clock reads only: the event's
/// entry is read inside the seam, the allowing instant after it.
#[test]
fn a_wait_is_given_no_more_than_its_timeout_in_all() {
    let ops = Arc::new(Scripted {
        event_gated: true,
        ..Scripted::default()
    });
    let child = Arc::new(ChildProcess::with_ops(SCRIPTED_PID, ops.clone()));
    let timeout = Duration::from_millis(200);
    let waiting = Arc::clone(&child);
    let waiter = thread::spawn(move || waiting.wait(timeout));
    let allowed_at = ops.allow_the_event();
    assert!(!waiter.join().unwrap());
    let (first, entered_at) = ops.events.lock().unwrap()[0];
    let second = child.reap_waits()[0];
    assert!(first <= timeout, "{first:?}");
    let used = allowed_at - entered_at;
    assert!(used + second <= timeout, "{used:?} + {second:?}");
    ops.release();
    ops.join();
}

/// After its reap the pid may name another process: a wait that finds
/// the reap under way waits for the reap, not for an exit event.
#[test]
fn a_wait_that_finds_reaping_asks_for_no_exit_event() {
    let ops = Arc::new(Scripted::default());
    let child = ChildProcess::with_ops(SCRIPTED_PID, ops.clone());
    assert!(!child.wait(Duration::ZERO));
    assert_eq!(ops.reapers.load(Ordering::SeqCst), 1);
    assert!(!child.wait(Duration::ZERO));
    assert_eq!(ops.event_calls.load(Ordering::SeqCst), 1);
    ops.release();
    ops.join();
    assert!(child.has_exited());
}
