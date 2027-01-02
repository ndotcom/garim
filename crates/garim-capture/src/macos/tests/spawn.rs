// SPDX-License-Identifier: GPL-3.0-or-later
//! The child's start and its life seen from the host: real children are
//! `/bin/sh -c …`, and only what a test set up is asserted of them; the
//! state machine of the reap is driven through its seam, so that a reap
//! that never returns can be had on purpose. No test reads a clock or
//! sleeps: a child ends because the test closes its pipe or kills it, and
//! every wait that must end does so on that event.

use std::ffi::{CStr, c_int};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::macos::pipe::{self, PipeReceiver, PipeSender, PipeWake};
use crate::macos::spawn::{
    self, ChildProcess, Event, Probe, ProcessOps, Registered, SpawnPlan, spawn, wait_status_of,
};
use crate::process::seams::{Exited, PeerGone, Put, Receiver, Sender, Wake};

use super::log_count::count_warnings;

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
    /// The reap returns at once, so that a wait for it ends as soon as
    /// the reap thread can take the lock.
    reap_at_once: bool,
    reapers: AtomicU64,
    kills: AtomicU64,
    released: Mutex<bool>,
    release: Condvar,
    threads: Mutex<Vec<JoinHandle<()>>>,
    event: Arc<EventScript>,
}

/// The exit event's part of the seam, shared with its waiting closures.
#[derive(Default)]
struct EventScript {
    /// The wait waits for [`Scripted::allow_the_event`].
    gated: bool,
    /// The wait says the timeout passed, not the exit.
    times_out: bool,
    registrations: AtomicU64,
    /// Each wait's timeout, and when it was entered (read inside the seam,
    /// after the wait under test began).
    waits: Mutex<Vec<(Duration, Instant)>>,
    entered: Condvar,
    allowed_flag: Mutex<bool>,
    allowed: Condvar,
    /// The child under test, so that the seam can see its lock.
    child: OnceLock<Weak<ChildProcess>>,
    /// Each step in order, with whether the state lock was held at it.
    steps: Mutex<Vec<(&'static str, bool)>>,
}

impl EventScript {
    fn locked(&self) -> bool {
        self.child
            .get()
            .and_then(Weak::upgrade)
            .is_some_and(|child| child.life_is_locked())
    }

    fn wait(&self, timeout: Duration) -> Event {
        self.steps.lock().unwrap().push(("wait", self.locked()));
        self.waits.lock().unwrap().push((timeout, Instant::now()));
        self.entered.notify_all();
        if self.gated {
            let allowed = self.allowed_flag.lock().unwrap();
            drop(self.allowed.wait_while(allowed, |a| !*a).unwrap());
        }
        if self.times_out {
            Event::TimedOut
        } else {
            Event::Exited
        }
    }
}

impl Scripted {
    fn with_event(event: EventScript) -> Scripted {
        Scripted {
            event: Arc::new(event),
            ..Scripted::default()
        }
    }

    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.release.notify_all();
    }

    /// Waits until the event's wait was entered.
    fn wait_entered(&self) {
        let waits = self.event.waits.lock().unwrap();
        drop(
            self.event
                .entered
                .wait_while(waits, |w| w.is_empty())
                .unwrap(),
        );
    }

    /// Waits until the event's wait was entered; then lets it end.
    fn allow_the_event(&self) -> Instant {
        self.wait_entered();
        let allowed_at = Instant::now();
        *self.event.allowed_flag.lock().unwrap() = true;
        self.event.allowed.notify_all();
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

    fn register_exit(&self, _pid: i32) -> Registered {
        let event = Arc::clone(&self.event);
        event.registrations.fetch_add(1, Ordering::SeqCst);
        event
            .steps
            .lock()
            .unwrap()
            .push(("register", event.locked()));
        Registered::Watching(Box::new(move |timeout| event.wait(timeout)))
    }

    fn reap(&self, _pid: i32) -> Option<i32> {
        if self.reap_at_once {
            return None;
        }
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

/// The exit event's wait and then the reap's share one timeout. Ordered
/// clock reads only: `t0` before the wait begins, the event's entry
/// inside the seam, the allowing instant after it, `t1` after the wait
/// returned. The reap returns at once (its thread then waits only for the
/// state lock, which the condition wait lets go), so `t1 - t0` is about
/// what the event used: the reap's wait is handed no more than what was
/// left once the event had used its part, and no less than what was left
/// when everything was over.
#[test]
fn a_wait_is_given_no_more_than_its_timeout_in_all() {
    let ops = Arc::new(Scripted {
        reap_at_once: true,
        ..Scripted::with_event(EventScript {
            gated: true,
            ..EventScript::default()
        })
    });
    let child = Arc::new(ChildProcess::with_ops(SCRIPTED_PID, ops.clone()));
    let timeout = Duration::from_millis(200);
    let waiting = Arc::clone(&child);
    let t0 = Instant::now();
    let waiter = thread::spawn(move || waiting.wait(timeout));
    let allowed_at = ops.allow_the_event();
    assert!(waiter.join().unwrap());
    let t1 = Instant::now();
    let (first, entered_at) = ops.event.waits.lock().unwrap()[0];
    let second = child.reap_waits()[0];
    assert!(first <= timeout, "{first:?}");
    let used = allowed_at - entered_at;
    assert!(
        second <= timeout.saturating_sub(used),
        "{used:?} {second:?}"
    );
    assert!(second >= timeout.saturating_sub(t1 - t0), "{second:?}");
    ops.join();
}

/// A wait whose first non-blocking reap finds the child gone registers
/// for no exit event: the pid is free from that reap on.
#[test]
fn a_wait_whose_probe_reaps_registers_nothing() {
    let ops = Arc::new(Scripted::default());
    ops.probe_says_exited.store(true, Ordering::SeqCst);
    let child = ChildProcess::with_ops(SCRIPTED_PID, ops.clone());
    assert!(child.wait(LONG));
    assert_eq!(ops.event.registrations.load(Ordering::SeqCst), 0);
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
    assert_eq!(ops.event.registrations.load(Ordering::SeqCst), 1);
    ops.release();
    ops.join();
    assert!(child.has_exited());
}

/// The gate's wait and the host's look share one child: a look that reaps
/// while the wait waits makes the pid free (and reusable), and the wait
/// that then times out must still report the exit.
#[test]
fn a_child_reaped_by_another_caller_during_a_wait_is_reported_exited() {
    let ops = Arc::new(Scripted::with_event(EventScript {
        gated: true,
        times_out: true,
        ..EventScript::default()
    }));
    let child = Arc::new(ChildProcess::with_ops(SCRIPTED_PID, ops.clone()));
    let waiting = Arc::clone(&child);
    let waiter = thread::spawn(move || waiting.wait(LONG));
    ops.wait_entered();
    ops.probe_says_exited.store(true, Ordering::SeqCst);
    assert!(child.has_exited());
    ops.allow_the_event();
    assert!(waiter.join().unwrap());
}

/// The registration for the exit event is made while the state says the
/// child runs, under its lock (nobody can reap meanwhile, so the pid is
/// still this child's); the wait comes after the lock is let go.
#[test]
fn a_wait_registers_for_the_exit_before_it_lets_go_of_the_state() {
    let ops = Arc::new(Scripted::with_event(EventScript {
        times_out: true,
        ..EventScript::default()
    }));
    let child = Arc::new(ChildProcess::with_ops(SCRIPTED_PID, ops.clone()));
    ops.event.child.set(Arc::downgrade(&child)).unwrap();
    assert!(!child.wait(Duration::ZERO));
    assert_eq!(
        *ops.event.steps.lock().unwrap(),
        [("register", true), ("wait", false)]
    );
}

/// The stand-in's record: how often it was called and its last second
/// argument.
static DISCLAIM_CALLS: AtomicU64 = AtomicU64::new(0);
static DISCLAIM_SECOND: AtomicI32 = AtomicI32::new(-1);

/// A disclaim call that refuses, as a system that forbids it would.
extern "C" fn refusing(_attributes: *mut libc::posix_spawnattr_t, _disclaim: c_int) -> c_int {
    libc::EPERM
}

/// A disclaim call that records its second argument and succeeds.
extern "C" fn recording(_attributes: *mut libc::posix_spawnattr_t, disclaim: c_int) -> c_int {
    DISCLAIM_CALLS.fetch_add(1, Ordering::SeqCst);
    DISCLAIM_SECOND.store(disclaim, Ordering::SeqCst);
    0
}

/// `/bin/sh -c "exit 0"`, spawned with `disclaim` as the disclaim call.
fn spawn_exiting(disclaim: Option<spawn::Disclaim>) -> io::Result<ChildProcess> {
    spawn::spawn_disclaimed_by_for_tests(disclaim, c"/bin/sh", &[c"-c", c"exit 0"])
}

/// With no disclaim call the spawn fails before any process is made, and
/// says so once. The count of spawns is this process's: it rests on one
/// test per process (nextest); under `cargo test` another test's spawn
/// between the two reads fails it falsely, never passes it falsely.
#[test]
fn a_missing_disclaim_call_starts_no_process() {
    let before = spawn::spawned_count();
    let (spawned, warnings) = count_warnings(|| spawn_exiting(None));
    assert_eq!(spawn::spawned_count(), before, "a process was spawned");
    let error = spawned.err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    assert_eq!(warnings, 1);
}

/// A disclaim call that refuses fails the spawn with its error before any
/// process is made, and says so once. One test per process, as above.
#[test]
fn a_refused_disclaim_starts_no_process() {
    let before = spawn::spawned_count();
    let (spawned, warnings) = count_warnings(|| spawn_exiting(Some(refusing)));
    assert_eq!(spawn::spawned_count(), before, "a process was spawned");
    let error = spawned.err().unwrap();
    assert_eq!(error.raw_os_error(), Some(libc::EPERM));
    assert_eq!(warnings, 1);
}

/// The disclaim call is made once, with 1 as its second argument. It pins
/// that argument only; that the attributes handed to the spawn are the
/// disclaimed ones is shown by the helper's rows in `tests/macos_helper.rs`.
#[test]
fn the_disclaim_call_is_made_once_with_one() {
    let child = spawn_exiting(Some(recording)).unwrap();
    let pid = child.pid();
    assert!(child.wait(LONG));
    assert_eq!(wait_status_of(pid, LONG).and_then(|s| s.code()), Some(0));
    assert_eq!(DISCLAIM_CALLS.load(Ordering::SeqCst), 1);
    assert_eq!(DISCLAIM_SECOND.load(Ordering::SeqCst), 1);
}
