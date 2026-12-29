// SPDX-License-Identifier: GPL-3.0-or-later
//! Ending a camera whose close is its `Drop` (ADR-0032 item 1): the drop
//! runs on a thread of its own, and the caller polls that thread. The
//! watcher of such a thread is shared with the Linux backend, whose close
//! is its capture thread's finish.

use std::io;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use crate::capture::{END_FINAL_BOUND, EndState, Ending, How};

/// Ends `camera` by dropping it on a thread of its own, named
/// `garim-capture-end`, and returns at once with an [`Ending`] that
/// watches that thread: `Ended` once the drop has returned, `NotEnded`
/// for good when the drop panicked (logged once, as an error, by the
/// `state` call that finds it; whether the device was released is then
/// unknown), and otherwise `Ending` until [`END_FINAL_BOUND`] from `now`,
/// then `NotEnded` while it keeps watching.
///
/// Only for a camera whose `Drop` returns when, and only when, its hold
/// on the device is gone, and that may be dropped on any thread (the
/// macOS camera). A camera whose drop returns at a bound with the device
/// still held (the Windows and Linux ones) has its own `end`.
///
/// A drop that never returns keeps its thread until the process ends: one
/// thread per such end. When no thread can be made, the camera is dropped
/// on the calling thread before this returns (the blocking close, once),
/// and the ending is `Ended`.
pub(crate) fn end_by_dropping_on_a_thread<C: Send + 'static>(
    camera: C,
    now: Instant,
) -> Box<dyn Ending> {
    let spawn = |work: Box<dyn FnOnce() + Send>| {
        thread::Builder::new()
            .name(String::from("garim-capture-end"))
            .spawn(work)
    };
    end_with(spawn, camera, now)
}

/// [`end_by_dropping_on_a_thread`] with the thread's maker passed in. The
/// maker must drop the work when it returns an error, as std's
/// `Builder::spawn` does.
fn end_with<C: Send + 'static>(
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> io::Result<JoinHandle<()>>,
    camera: C,
    now: Instant,
) -> Box<dyn Ending> {
    let (thread, known) = match spawn(Box::new(move || drop(camera))) {
        Ok(thread) => (Some(thread), None),
        Err(_) => (None, Some(EndState::Ended(How::ByItself))),
    };
    Box::new(WatchedThread {
        started: now,
        thread,
        known,
        if_it_panicked: IfItPanicked::Unknown,
    })
}

/// What a watched thread's panic says of the device.
#[cfg_attr(
    not(any(test, target_os = "linux")),
    expect(
        dead_code,
        reason = "only the Linux backend's thread releases on a panic"
    )
)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum IfItPanicked {
    /// Whether the hold was let go is unknown: `NotEnded` for good, and
    /// one error is logged.
    Unknown,
    /// The thread lets go of the device on a panic as on a return (its
    /// own hook logged the panic): `Ended`, and nothing more is logged.
    Released,
}

/// An [`Ending`] that watches the thread whose finish is the close:
/// `Ended` once it has returned, what [`IfItPanicked`] says once it has
/// panicked, and otherwise `Ending` until [`END_FINAL_BOUND`] from
/// `started`, then `NotEnded` while it keeps watching.
pub(crate) struct WatchedThread {
    started: Instant,
    /// The thread, until it is found finished.
    thread: Option<JoinHandle<()>>,
    /// The outcome once the thread is joined; it never changes after.
    known: Option<EndState>,
    if_it_panicked: IfItPanicked,
}

impl WatchedThread {
    /// Watches `thread` from `started`.
    #[cfg_attr(
        not(any(test, target_os = "linux")),
        expect(dead_code, reason = "the helper builds its own; Linux calls this")
    )]
    pub(crate) fn new(
        thread: JoinHandle<()>,
        started: Instant,
        if_it_panicked: IfItPanicked,
    ) -> WatchedThread {
        WatchedThread {
            started,
            thread: Some(thread),
            known: None,
            if_it_panicked,
        }
    }

    fn joined(&self, thread: JoinHandle<()>) -> EndState {
        if thread.join().is_ok() {
            return EndState::Ended(How::ByItself);
        }
        match self.if_it_panicked {
            IfItPanicked::Released => EndState::Ended(How::ByItself),
            IfItPanicked::Unknown => {
                tracing::error!("ending the camera panicked");
                EndState::NotEnded
            }
        }
    }
}

impl Ending for WatchedThread {
    fn state(&mut self, now: Instant) -> EndState {
        if let Some(known) = self.known {
            return known;
        }
        if let Some(thread) = self.thread.take_if(|thread| thread.is_finished()) {
            let outcome = self.joined(thread);
            self.known = Some(outcome);
            return outcome;
        }
        if now.saturating_duration_since(self.started) >= END_FINAL_BOUND {
            EndState::NotEnded
        } else {
            EndState::Ending
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use tracing::{Event, Level, Metadata, Subscriber, span};

    use super::*;

    /// A camera whose drop waits until the test sends or drops the gate.
    struct Blocks(mpsc::Receiver<()>);

    impl Drop for Blocks {
        fn drop(&mut self) {
            let _ = self.0.recv();
        }
    }

    /// A camera whose drop panics.
    struct Panics;

    impl Drop for Panics {
        fn drop(&mut self) {
            panic!("planted in the camera's drop");
        }
    }

    /// A camera whose drop counts itself.
    struct Counted(Arc<AtomicUsize>);

    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Polls `ending` at `now` until it is no longer `Ending`. Not bounded
    /// here: a wrong implementation hangs, and nextest's timeout fails it.
    fn settled(ending: &mut dyn Ending, now: Instant) -> EndState {
        loop {
            match ending.state(now) {
                EndState::Ending => std::thread::yield_now(),
                settled => return settled,
            }
        }
    }

    /// An arbitrary origin: every time the tests pass is this plus a
    /// duration they choose; no assertion rests on the clock.
    fn origin() -> Instant {
        Instant::now()
    }

    #[test]
    fn a_clean_drop_is_ended() {
        let drops = Arc::new(AtomicUsize::new(0));
        let start = origin();
        let mut ending = end_by_dropping_on_a_thread(Counted(Arc::clone(&drops)), start);
        assert_eq!(settled(&mut *ending, start), EndState::Ended(How::ByItself));
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        // Remembered, also past the bound.
        assert_eq!(
            ending.state(start + END_FINAL_BOUND),
            EndState::Ended(How::ByItself)
        );
    }

    #[test]
    fn a_drop_that_blocks_is_ending_then_not_ended_then_ended() {
        let (gate, held) = mpsc::channel();
        let start = origin();
        let mut ending = end_by_dropping_on_a_thread(Blocks(held), start);
        assert_eq!(ending.state(start), EndState::Ending);
        let just_before = start + END_FINAL_BOUND - Duration::from_nanos(1);
        assert_eq!(ending.state(just_before), EndState::Ending);
        assert_eq!(ending.state(start + END_FINAL_BOUND), EndState::NotEnded);
        // Still watching: a later drop that returns turns it into `Ended`.
        let late = start + 2 * END_FINAL_BOUND;
        assert_eq!(ending.state(late), EndState::NotEnded);
        gate.send(()).unwrap();
        loop {
            match ending.state(late) {
                EndState::NotEnded => std::thread::yield_now(),
                state => {
                    assert_eq!(state, EndState::Ended(How::ByItself));
                    break;
                }
            }
        }
    }

    /// Counts the ERROR events of the thread it is the default of.
    struct CountErrors(Arc<AtomicUsize>);

    impl Subscriber for CountErrors {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }

        fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

        fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

        fn event(&self, event: &Event<'_>) {
            if *event.metadata().level() == Level::ERROR {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }

        fn enter(&self, _: &span::Id) {}

        fn exit(&self, _: &span::Id) {}
    }

    #[test]
    fn a_drop_that_panics_is_not_ended_and_logged_once() {
        let errors = Arc::new(AtomicUsize::new(0));
        let subscriber = CountErrors(Arc::clone(&errors));
        tracing::subscriber::with_default(subscriber, || {
            let start = origin();
            let mut ending = end_by_dropping_on_a_thread(Panics, start);
            assert_eq!(settled(&mut *ending, start), EndState::NotEnded);
            for _ in 0..3 {
                assert_eq!(ending.state(start), EndState::NotEnded);
            }
        });
        assert_eq!(errors.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_thread_that_cannot_be_made_drops_here_and_is_ended() {
        let drops = Arc::new(AtomicUsize::new(0));
        // As std's `Builder::spawn` does when no thread can be made: the
        // work is dropped on the calling thread and an error returned.
        let refuse = |work: Box<dyn FnOnce() + Send>| -> io::Result<JoinHandle<()>> {
            drop(work);
            Err(io::Error::other("no thread"))
        };
        let start = origin();
        let mut ending = end_with(refuse, Counted(Arc::clone(&drops)), start);
        // Dropped before `end_with` returned, on this thread.
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert_eq!(ending.state(start), EndState::Ended(How::ByItself));
    }

    /// The Linux reading of a panic: its thread lets go of the device on
    /// the way out, so the panic reads as ended, and nothing is logged.
    #[test]
    fn a_thread_whose_panic_releases_reads_ended_and_logs_nothing() {
        let errors = Arc::new(AtomicUsize::new(0));
        let subscriber = CountErrors(Arc::clone(&errors));
        tracing::subscriber::with_default(subscriber, || {
            let thread = std::thread::spawn(|| panic!("planted in the watched thread"));
            let start = origin();
            let mut watched = WatchedThread::new(thread, start, IfItPanicked::Released);
            assert_eq!(settled(&mut watched, start), EndState::Ended(How::ByItself));
        });
        assert_eq!(errors.load(Ordering::SeqCst), 0);
    }

    /// A wrong implementation that waits for the drop HANGS here, so
    /// nextest's timeout is the oracle.
    #[test]
    fn state_does_not_wait_for_a_blocked_drop() {
        let (gate, held) = mpsc::channel::<()>();
        let start = origin();
        let mut ending = end_by_dropping_on_a_thread(Blocks(held), start);
        for _ in 0..1000 {
            assert_eq!(ending.state(start), EndState::Ending);
        }
        drop(gate);
        assert_eq!(settled(&mut *ending, start), EndState::Ended(How::ByItself));
    }
}
