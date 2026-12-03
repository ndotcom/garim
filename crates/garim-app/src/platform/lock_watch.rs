// SPDX-License-Identifier: GPL-3.0-or-later
//! The lock watch: a thread of its own that looks at the session's lock
//! state about once a second and tells the keeper when the answer changes
//! (ADR-0012, the amendment on a locked screen). Used on Windows, where
//! the look is one query of the session service (`windows.rs`); the
//! reading, the reducer and the thread are here, with no `unsafe` and
//! nothing per system, so they are tested on every system.
//!
//! Invariants:
//! - A report is made only when the answer changes. The keeper starts
//!   "not locked", so the first report can only be "locked".
//! - A lock is held only while looks keep saying so, or stay silent for
//!   fewer than [`SILENT_LOOKS`] in a row; at that count it is given up
//!   ("not locked": the camera follows the window again). One silent look
//!   must not give it up: the window goes on being drawn behind a lock, so
//!   that would light the camera there for a second.
//! - When the thread ends, it reports "not locked" once if a lock it
//!   reported was not cleared, and after a panic in a look or a report
//!   always (a "not locked" report that panicked may not have reached the
//!   keeper, and on a keeper that is not locked it changes nothing): no
//!   lock stays set with nobody reading it again, unless that last report
//!   panics too. A panic ends the watch for the process's life.
//! - Nothing waits for the thread. Dropping the watch sets the stop and
//!   wakes the wait; the thread ends after its current look returns, and
//!   a look that never returns leaves the thread until the process ends.
//!   A look that never returns while a lock is reported leaves the keeper
//!   locked until the process ends: the thread stays inside the call, and
//!   nothing clears the lock. A report it makes after the keeper's thread
//!   has stopped starts nothing.
//!
//! Why a thread of its own: the window's interface thread stalls while a
//! menu is open, and a call that can block belongs on neither it nor the
//! keeper's thread. .NET's `SystemEvents` gives its session window a
//! thread of its own too, though for another reason (so that something
//! pumps its messages; this thread pumps none).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// What one look at the session said.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Reading {
    /// The session is locked.
    Locked,
    /// The session is not locked.
    Unlocked,
    /// The look could not tell: the call failed, or its answer was short,
    /// of another level, or a state other than locked or unlocked.
    NoAnswer,
}

/// The reading for a session reply's `level` and lock `flags`
/// (`WTSINFOEXW::Level` and `WTSINFOEX_LEVEL1_W::SessionFlags`). Only
/// level 1 carries the flags; of those, `WTS_SESSIONSTATE_LOCK` (0) is
/// locked and `WTS_SESSIONSTATE_UNLOCK` (1) unlocked; anything else,
/// `WTS_SESSIONSTATE_UNKNOWN` (`0xFFFFFFFF`) among it, is no answer. The
/// literals are those of `windows_sys::Win32::System::RemoteDesktop`,
/// written out so the mapping is tested on every system. Windows 7
/// reversed the two flags; Garim's minimum is Windows 10 (ADR-0009).
pub(crate) fn reading_of(level: u32, flags: u32) -> Reading {
    match (level, flags) {
        (1, 0) => Reading::Locked,
        (1, 1) => Reading::Unlocked,
        _ => Reading::NoAnswer,
    }
}

/// Looks in a row with no answer after which a reported lock is given up
/// (fail open to the window's own demand). About three seconds at
/// [`PERIOD`]: one would light the camera behind a lock for a second.
pub(crate) const SILENT_LOOKS: u8 = 3;

/// How often the session is asked: about once a second, as the Windows
/// reader count is scanned.
pub(crate) const PERIOD: Duration = Duration::from_secs(1);

/// Turns readings into reports, as the module doc says.
#[derive(Default)]
pub(crate) struct Tracker {
    /// A lock was reported and not cleared.
    locked: bool,
    /// Looks in a row with no answer while `locked`.
    silent: u8,
}

impl Tracker {
    /// The report to make after `reading`, if any.
    pub(crate) fn next(&mut self, reading: Reading) -> Option<bool> {
        match reading {
            Reading::Locked | Reading::Unlocked => {
                self.silent = 0;
                let locked = reading == Reading::Locked;
                (locked != self.locked).then(|| {
                    self.locked = locked;
                    locked
                })
            }
            Reading::NoAnswer if self.locked => {
                self.silent += 1;
                if self.silent < SILENT_LOOKS {
                    None
                } else {
                    self.end()
                }
            }
            Reading::NoAnswer => None,
        }
    }

    /// The report to make when the watch ends: `Some(false)` if a lock was
    /// reported and not cleared.
    pub(crate) fn end(&mut self) -> Option<bool> {
        let report = self.locked.then_some(false);
        *self = Tracker::default();
        report
    }
}

/// A running watch; dropping it stops the thread without waiting for it
/// (the module doc).
pub struct LockWatch {
    stop: Arc<Stop>,
}

/// The stop flag and the condvar the thread's wait sleeps on. The flag is
/// set under the mutex before the condvar is notified, and the wait checks
/// it under the same mutex, so a stop set while a look runs is not lost.
#[derive(Default)]
struct Stop {
    asked: Mutex<bool>,
    changed: Condvar,
}

impl Stop {
    /// Waits for `period` or until a stop is asked; whether one was.
    fn asked_within(&self, period: Duration) -> bool {
        self.wait_from(self.lock(), period)
    }

    /// [`Stop::asked_within`] from a guard the caller already holds, so a
    /// test can signal from inside the mutex that the wait is about to
    /// begin.
    fn wait_from(&self, asked: MutexGuard<'_, bool>, period: Duration) -> bool {
        let (asked, _) = self
            .changed
            .wait_timeout_while(asked, period, |asked| !*asked)
            .unwrap_or_else(PoisonError::into_inner);
        *asked
    }

    /// Asks the stop: the flag is set under the mutex, then every wait is
    /// woken.
    fn stop(&self) {
        *self.lock() = true;
        self.changed.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, bool> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl LockWatch {
    /// Starts a thread that calls `look` at once and then every
    /// [`PERIOD`], and calls `report` with each change. `None` if the
    /// thread cannot be started (logged, a kind only).
    pub(crate) fn start(
        look: Box<dyn FnMut() -> Reading + Send>,
        report: Box<dyn Fn(bool) + Send>,
    ) -> Option<LockWatch> {
        LockWatch::start_every(PERIOD, look, report)
    }

    /// [`LockWatch::start`] with `period` in place of [`PERIOD`]; tests
    /// set it long where they must not see a second look.
    fn start_every(
        period: Duration,
        mut look: Box<dyn FnMut() -> Reading + Send>,
        report: Box<dyn Fn(bool) + Send>,
    ) -> Option<LockWatch> {
        let stop = Arc::new(Stop::default());
        let thread = Arc::clone(&stop);
        let spawned = std::thread::Builder::new()
            .name("garim-lock-watch".to_owned())
            .spawn(move || watch(&thread, period, &mut *look, &*report));
        match spawned {
            Ok(_) => Some(LockWatch { stop }),
            Err(_) => {
                tracing::warn!("the lock watch could not be started");
                None
            }
        }
    }
}

impl Drop for LockWatch {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

/// The thread's body: looks until a stop is asked or a look or a report
/// panics, then reports "not locked" as the module doc says. Panics are
/// caught here and logged once each, without their payload.
fn watch(stop: &Stop, period: Duration, look: &mut dyn FnMut() -> Reading, report: &dyn Fn(bool)) {
    let mut tracker = Tracker::default();
    let watched = catch_unwind(AssertUnwindSafe(|| {
        loop {
            if let Some(locked) = tracker.next(look()) {
                report(locked);
            }
            if stop.asked_within(period) {
                break;
            }
        }
    }));
    // After a panic the tracker may already say "not locked" for a report
    // that never reached the keeper (it panicked), so the end reports "not
    // locked" whatever the tracker says; on a keeper that is not locked
    // that changes nothing.
    let last = if watched.is_err() {
        tracing::error!("the lock watch panicked");
        Some(false)
    } else {
        tracker.end()
    };
    if let Some(locked) = last
        && catch_unwind(AssertUnwindSafe(|| report(locked))).is_err()
    {
        tracing::error!("the lock watch's last report panicked");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::mpsc;

    /// The reports a tracker makes for `readings`, in order.
    fn reports(readings: &[Reading]) -> Vec<bool> {
        let mut tracker = Tracker::default();
        readings
            .iter()
            .filter_map(|reading| tracker.next(*reading))
            .collect()
    }

    use Reading::{Locked, NoAnswer, Unlocked};

    #[test]
    fn a_lock_is_reported_once_and_an_unlock_once() {
        assert_eq!(
            reports(&[Unlocked, Locked, Locked, Unlocked, Unlocked]),
            [true, false]
        );
    }

    #[test]
    fn the_first_look_reports_only_a_lock() {
        assert_eq!(reports(&[Unlocked]), Vec::<bool>::new());
        assert_eq!(reports(&[Locked]), [true]);
    }

    #[test]
    fn one_unknown_while_locked_and_then_locked_again() {
        assert_eq!(
            reports(&[Locked, NoAnswer, Locked, NoAnswer, NoAnswer, Locked]),
            [true]
        );
    }

    #[test]
    fn three_unknowns_while_locked_report_not_locked() {
        let silent = [NoAnswer; SILENT_LOOKS as usize];
        assert_eq!(
            reports(&[[Locked].as_slice(), &silent].concat()),
            [true, false]
        );
        // A good look between silent ones starts the count again.
        let broken = [Locked, NoAnswer, NoAnswer, Locked, NoAnswer, NoAnswer];
        assert_eq!(reports(&broken), [true]);
        assert_eq!(reports(&[&broken[..], &[NoAnswer]].concat()), [true, false]);
        // After the lock is given up, more silence changes nothing, and a
        // lock read again is reported again.
        let given_up = [[Locked].as_slice(), &silent, &silent, &[Locked]].concat();
        assert_eq!(reports(&given_up), [true, false, true]);
    }

    #[test]
    fn unknown_while_not_locked_reports_nothing() {
        assert_eq!(reports(&[NoAnswer; 7]), Vec::<bool>::new());
        assert_eq!(
            reports(&[Unlocked, NoAnswer, NoAnswer, NoAnswer, Unlocked]),
            Vec::<bool>::new()
        );
    }

    #[test]
    fn a_missed_unlock_is_cleared_by_the_next_query() {
        assert_eq!(reports(&[Locked, Locked, Locked, Unlocked]), [true, false]);
        assert_eq!(reports(&[Locked, NoAnswer, Unlocked]), [true, false]);
    }

    /// The tracker's own end: only a lock still reported is cleared.
    #[test]
    fn a_tracker_ends_by_clearing_only_a_reported_lock() {
        let mut tracker = Tracker::default();
        assert_eq!(tracker.end(), None);
        tracker.next(Locked);
        assert_eq!(tracker.end(), Some(false));
        assert_eq!(tracker.end(), None);
    }

    #[test]
    fn reading_of_table() {
        for (level, flags, reading) in [
            (1, 0, Locked),
            (1, 1, Unlocked),
            (1, u32::MAX, NoAnswer),
            (1, 2, NoAnswer),
            (0, 0, NoAnswer),
            (0, 1, NoAnswer),
            (2, 0, NoAnswer),
            (2, 1, NoAnswer),
        ] {
            assert_eq!(
                reading_of(level, flags),
                reading,
                "level {level}, flags {flags}"
            );
        }
    }

    /// How long a test waits for something the watch's thread does. Far
    /// above what it takes; reached only when the watch is wrong.
    const BOUND: Duration = Duration::from_secs(10);

    /// A period no test waits out: a second look never comes.
    const LONG: Duration = Duration::from_secs(600);

    /// A watch's channels: each look is answered by the test, each report
    /// is sent to it, and `ended` disconnects when the thread has dropped
    /// both closures, which it does only after its end-of-watch report.
    struct Probe {
        asked: mpsc::Receiver<()>,
        answer: mpsc::Sender<Reading>,
        reported: mpsc::Receiver<bool>,
        ended: mpsc::Receiver<()>,
    }

    /// A watch on `period` whose looks wait for the test's answers.
    fn held(period: Duration) -> (Option<LockWatch>, Probe) {
        let (ask, asked) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        let (report, reported) = mpsc::channel();
        let (end, ended) = mpsc::channel::<()>();
        let look = move || {
            let _ = ask.send(());
            answers.recv().unwrap_or(NoAnswer)
        };
        let report = move |locked| {
            let _ = report.send(locked);
            // Dropped with the closure: the test sees the disconnect.
            let _ = &end;
        };
        let watch = LockWatch::start_every(period, Box::new(look), Box::new(report));
        let probe = Probe {
            asked,
            answer,
            reported,
            ended,
        };
        (watch, probe)
    }

    impl Probe {
        /// Waits for the next look and answers it with `reading`.
        fn give(&self, reading: Reading) {
            self.asked.recv_timeout(BOUND).expect("a look");
            self.answer.send(reading).expect("the look waits");
        }

        /// Waits until the thread has ended and returns every report it
        /// made that was not yet read. A look still waiting for an answer
        /// is answered `NoAnswer` (its channel closes) and then taken.
        fn ended(self) -> Vec<bool> {
            drop(self.answer);
            let ended = self.ended.recv_timeout(BOUND);
            assert_eq!(
                ended,
                Err(mpsc::RecvTimeoutError::Disconnected),
                "the thread did not end"
            );
            self.reported.try_iter().collect()
        }
    }

    #[test]
    fn a_watch_that_ends_reports_not_locked() {
        let (watch, probe) = held(LONG);
        probe.give(Locked);
        assert_eq!(probe.reported.recv_timeout(BOUND), Ok(true));
        drop(watch);
        assert_eq!(probe.ended(), [false]);

        let (watch, probe) = held(LONG);
        probe.give(Unlocked);
        drop(watch);
        assert_eq!(probe.ended(), Vec::<bool>::new());
    }

    #[test]
    fn a_look_that_panics_ends_the_watch_and_clears_the_lock() {
        let (report, reported) = mpsc::channel();
        let mut looks = 0;
        let look = move || {
            looks += 1;
            assert!(looks < 2, "the second look panics");
            Locked
        };
        let watch = LockWatch::start_every(
            Duration::ZERO,
            Box::new(look),
            Box::new(move |locked| {
                let _ = report.send(locked);
            }),
        );
        assert!(watch.is_some());
        let mut seen = Vec::new();
        while let Ok(locked) = reported.recv_timeout(BOUND) {
            seen.push(locked);
        }
        assert_eq!(
            seen,
            [true, false],
            "the thread ended with the lock cleared"
        );
    }

    #[test]
    fn a_report_that_panics_does_not_take_the_process_down() {
        let (end, ended) = mpsc::channel::<()>();
        let report = move |locked: bool| {
            let _ = &end;
            panic!("a report of {locked}");
        };
        // The product's start: one look is all this test needs.
        let running = LockWatch::start(Box::new(|| Locked), Box::new(report));
        assert!(running.is_some());
        // The first report panics, the end-of-watch report panics again;
        // both are caught and the thread ends by itself.
        assert_eq!(
            ended.recv_timeout(BOUND),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        // The thread's body on this thread: a panic it let through would
        // fail this test. Each panic is logged once, without its payload.
        let panicking = |locked: bool| panic!("a report of {locked}");
        let line = crate::test_log::captured(|| {
            watch(&Stop::default(), LONG, &mut || Locked, &panicking);
        });
        assert!(line.contains("the lock watch panicked"), "{line}");
        assert!(
            line.contains("the lock watch's last report panicked"),
            "{line}"
        );
        assert_eq!(line.lines().count(), 2, "{line}");
        assert!(!line.contains("a report of"), "{line}");
    }

    /// A stop wakes a wait that is already sleeping: the helper signals
    /// while it holds the mutex, so the test's `stop` can take the mutex
    /// only once the helper sleeps in the wait; only the notify can then
    /// end that wait before its period.
    #[test]
    fn a_stop_wakes_a_wait_already_asleep() {
        let stop = Arc::new(Stop::default());
        let (inside, entered) = mpsc::channel();
        let (woke, returned) = mpsc::channel();
        let waiter = Arc::clone(&stop);
        std::thread::spawn(move || {
            let asked = waiter.lock();
            let _ = inside.send(());
            let _ = woke.send(waiter.wait_from(asked, LONG));
        });
        entered
            .recv_timeout(BOUND)
            .expect("the helper holds the mutex");
        stop.stop();
        assert_eq!(returned.recv_timeout(BOUND), Ok(true));
    }

    /// The tracker marks itself unlocked before its "not locked" report
    /// runs, so a panic in that report must not leave the keeper locked:
    /// after any panic the end of the watch reports "not locked".
    #[test]
    fn a_report_of_false_that_panics_still_leaves_the_keeper_unlocked() {
        let (record, recorded) = mpsc::channel();
        let falses = AtomicU8::new(0);
        let report = move |locked: bool| {
            let _ = record.send(locked);
            let before = falses.fetch_add(u8::from(!locked), Ordering::SeqCst);
            assert!(locked || before > 0, "the first false panics");
        };
        let mut readings = [Locked, Unlocked].into_iter();
        let look = move || readings.next().unwrap_or(NoAnswer);
        let running = LockWatch::start_every(Duration::ZERO, Box::new(look), Box::new(report));
        assert!(running.is_some());
        let mut calls = Vec::new();
        while let Ok(locked) = recorded.recv_timeout(BOUND) {
            calls.push(locked);
        }
        assert_eq!(calls, [true, false, false]);
    }

    /// The thread's wait is the condvar's, over the stop flag: a stop set
    /// while a look is running must end the wait that follows at once,
    /// not after the period.
    #[test]
    fn stop_set_before_the_wait_is_not_lost() {
        let (watch, probe) = held(LONG);
        probe.asked.recv_timeout(BOUND).expect("a look");
        drop(watch);
        probe.answer.send(Unlocked).expect("the look waits");
        assert_eq!(probe.ended(), Vec::<bool>::new());
    }

    /// A look that returns after the stop is still taken: its lock is
    /// reported and then cleared by the end.
    #[test]
    fn a_drop_during_the_first_look_lets_the_thread_end() {
        let (watch, probe) = held(LONG);
        probe.asked.recv_timeout(BOUND).expect("a look");
        drop(watch);
        probe.answer.send(Locked).expect("the look waits");
        assert_eq!(probe.ended(), [true, false]);
    }

    #[test]
    fn two_watches_run_side_by_side() {
        let (first, one) = held(Duration::ZERO);
        let (second, two) = held(Duration::ZERO);
        one.give(Locked);
        two.give(Unlocked);
        two.give(Locked);
        one.give(Unlocked);
        assert_eq!(one.reported.recv_timeout(BOUND), Ok(true));
        assert_eq!(one.reported.recv_timeout(BOUND), Ok(false));
        assert_eq!(two.reported.recv_timeout(BOUND), Ok(true));
        // Stopping one leaves the other running and locked.
        drop(first);
        assert_eq!(one.ended(), Vec::<bool>::new());
        two.give(Locked);
        drop(second);
        assert_eq!(two.ended(), [false]);
    }
}
