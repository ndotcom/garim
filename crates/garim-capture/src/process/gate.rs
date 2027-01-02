// SPDX-License-Identifier: GPL-3.0-or-later
//! One child of a `ProcessCapture` at a time (ADR-0032):
//! the watch every holder of a child shares, the gate that is reserved
//! before any start, and the guard that ends a started child until it is
//! recorded.
//!
//! Every holder of one child (the gate, the camera's state, the reader
//! thread's `Live`, the guard, the ending) holds the SAME `Arc<Watch>`, and
//! nobody but the watch holds the backend's bare `Exited`: so a terminate
//! made by any holder is seen by every other, the gate's wait included.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::seams::{Clock, Exited};

/// One child's process, shared by all who hold it.
pub struct Watch {
    inner: Arc<dyn Exited>,
    terminated: AtomicBool,
}

impl Watch {
    /// The watch of a child a backend just started.
    pub(crate) fn new(inner: Arc<dyn Exited>) -> Arc<Watch> {
        Arc::new(Watch {
            inner,
            terminated: AtomicBool::new(false),
        })
    }

    /// Whether the child has exited; never blocks.
    pub(crate) fn has_exited(&self) -> bool {
        self.inner.has_exited()
    }

    /// Waits at most `timeout` for the exit; true when it has exited.
    pub(crate) fn wait(&self, timeout: Duration) -> bool {
        self.inner.wait(timeout)
    }

    /// Ends the child, and says so to every holder; idempotent, never
    /// blocks.
    pub(crate) fn terminate(&self) {
        self.terminated.store(true, Ordering::SeqCst);
        self.inner.terminate();
    }

    /// Whether anyone terminated it through this watch.
    pub(crate) fn was_terminated(&self) -> bool {
        self.terminated.load(Ordering::SeqCst)
    }
}

/// The gate's refusal: another child of this capture is alive or being
/// started (`ProcessNotStarted` to the caller).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Refused;

#[derive(Default)]
struct GateState {
    /// Every child not yet seen exited, with the id of the camera that
    /// started it.
    live: Vec<(u64, Arc<Watch>)>,
    /// A start holds a reservation.
    starting: bool,
}

/// Admits one start at a time, and none while a child of this capture is
/// alive.
#[derive(Default)]
pub(crate) struct Gate {
    state: Mutex<GateState>,
}

impl Gate {
    fn lock(&self) -> MutexGuard<'_, GateState> {
        // Flags and handles, each written in one statement: a panic
        // elsewhere leaves nothing half-done.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reserves the one start: refused while a start is in flight or any
    /// child is alive.
    pub(crate) fn reserve(self: &Arc<Gate>) -> Result<Reservation, Refused> {
        let mut state = self.lock();
        state.live.retain(|(_, watch)| !watch.has_exited());
        if state.starting || !state.live.is_empty() {
            return Err(Refused);
        }
        state.starting = true;
        Ok(Reservation {
            gate: Some(Arc::clone(self)),
        })
    }

    /// As [`Gate::reserve`], except that when only children that were
    /// already terminated stand in the way, it first waits for their exit,
    /// outside the lock, up to `bound` on `clock`, and then judges afresh.
    /// A child only asked, one still alive at the bound, or a start in
    /// flight, refuses without waiting.
    pub(crate) fn reserve_within(
        self: &Arc<Gate>,
        bound: Duration,
        clock: &Clock,
    ) -> Result<Reservation, Refused> {
        let waiting: Vec<Arc<Watch>> = {
            let mut state = self.lock();
            state.live.retain(|(_, watch)| !watch.has_exited());
            let only_terminated = state.live.iter().all(|(_, w)| w.was_terminated());
            if state.starting || !only_terminated {
                return Err(Refused);
            }
            state.live.iter().map(|(_, w)| Arc::clone(w)).collect()
        };
        let deadline = clock().as_duration().saturating_add(bound);
        for watch in waiting {
            let left = deadline.saturating_sub(clock().as_duration());
            if left.is_zero() {
                break;
            }
            watch.wait(left);
        }
        self.reserve()
    }

    /// Whether any child of this capture has not exited, or a start holds
    /// the reservation: what [`Capture::left_behind`] awaits.
    ///
    /// [`Capture::left_behind`]: crate::Capture::left_behind
    pub(crate) fn occupied(&self) -> bool {
        let mut state = self.lock();
        state.live.retain(|(_, watch)| !watch.has_exited());
        state.starting || !state.live.is_empty()
    }

    /// The children of camera `id` not yet seen exited.
    pub(crate) fn unexited_of(&self, id: u64) -> Vec<Arc<Watch>> {
        self.lock()
            .live
            .iter()
            .filter(|(of, watch)| *of == id && !watch.has_exited())
            .map(|(_, watch)| Arc::clone(watch))
            .collect()
    }
}

/// The one start a gate admitted; consumed by [`Reservation::fill`] or
/// given back when dropped.
pub(crate) struct Reservation {
    gate: Option<Arc<Gate>>,
}

impl Reservation {
    /// Records the child the start made, for camera `id`.
    pub(crate) fn fill(mut self, id: u64, watch: Arc<Watch>) {
        if let Some(gate) = self.gate.take() {
            let mut state = gate.lock();
            state.live.push((id, watch));
            state.starting = false;
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(gate) = self.gate.take() {
            gate.lock().starting = false;
        }
    }
}

/// Holds a started child until it is recorded where its owner keeps it:
/// dropped armed (an early return, a panic), it terminates the child.
pub(crate) struct StartedGuard(Option<Arc<Watch>>);

impl StartedGuard {
    /// Guards `watch`.
    pub(crate) fn new(watch: &Arc<Watch>) -> StartedGuard {
        StartedGuard(Some(Arc::clone(watch)))
    }

    /// The child is recorded: the guard lets go without ending it.
    pub(crate) fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for StartedGuard {
    fn drop(&mut self) {
        if let Some(watch) = self.0.take() {
            watch.terminate();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;
    use crate::process::fake::{FakeClock, FakeProcess};

    fn clock() -> FakeClock {
        FakeClock::new(Duration::from_secs(1))
    }

    fn child(clock: &FakeClock) -> (Arc<FakeProcess>, Arc<Watch>) {
        let process = FakeProcess::on(Some(clock));
        let watch = Watch::new(process.clone());
        (process, watch)
    }

    #[test]
    fn a_reservation_is_one_start_at_a_time() {
        let gate = Arc::new(Gate::default());
        let first = gate.reserve().unwrap();
        assert!(gate.reserve().is_err());
        drop(first);
        assert!(gate.reserve().is_ok());
    }

    #[test]
    fn a_live_child_shuts_the_gate_until_it_exits() {
        let clock = clock();
        let gate = Arc::new(Gate::default());
        let (process, watch) = child(&clock);
        gate.reserve().unwrap().fill(7, Arc::clone(&watch));
        assert!(gate.reserve().is_err());
        assert_eq!(gate.unexited_of(7).len(), 1);
        assert!(gate.unexited_of(8).is_empty());
        process.ignore();
        watch.terminate();
        assert!(gate.reserve().is_err());
        process.release();
        assert!(gate.reserve().is_ok());
        assert!(gate.unexited_of(7).is_empty());
    }

    #[test]
    fn an_only_asked_child_refuses_at_once() {
        let clock = clock();
        let gate = Arc::new(Gate::default());
        let (_process, watch) = child(&clock);
        gate.reserve().unwrap().fill(1, watch);
        // Would hang if it waited: nobody moves the clock.
        assert!(
            gate.reserve_within(Duration::from_secs(5), &clock.as_clock())
                .is_err()
        );
    }

    /// Would hang if `reserve_within` held the lock across its wait: the
    /// release below takes the gate's own lock through `unexited_of`.
    #[test]
    fn a_terminated_child_is_waited_for_and_the_start_admitted() {
        let clock = clock();
        let gate = Arc::new(Gate::default());
        let (process, watch) = child(&clock);
        process.ignore();
        gate.reserve().unwrap().fill(1, Arc::clone(&watch));
        watch.terminate();
        let waiting = {
            let (gate, clock) = (Arc::clone(&gate), clock.as_clock());
            thread::spawn(move || gate.reserve_within(Duration::from_secs(5), &clock).is_ok())
        };
        assert_eq!(gate.unexited_of(1).len(), 1);
        process.release();
        assert!(waiting.join().unwrap());
    }

    #[test]
    fn a_terminated_child_alive_at_the_bound_refuses() {
        let clock = clock();
        let gate = Arc::new(Gate::default());
        let (process, watch) = child(&clock);
        process.ignore();
        gate.reserve().unwrap().fill(1, Arc::clone(&watch));
        watch.terminate();
        let waiting = {
            let (gate, at) = (Arc::clone(&gate), clock.as_clock());
            thread::spawn(move || gate.reserve_within(Duration::from_secs(5), &at).is_ok())
        };
        // Moved once the wait is entered, so the bound is counted from
        // before the move.
        while !process.is_waited() {
            thread::yield_now();
        }
        clock.advance(Duration::from_secs(5));
        assert!(!waiting.join().unwrap());
        process.release();
    }

    #[test]
    fn two_waiters_admit_one_start() {
        let clock = clock();
        let gate = Arc::new(Gate::default());
        let (process, watch) = child(&clock);
        process.ignore();
        gate.reserve().unwrap().fill(1, Arc::clone(&watch));
        watch.terminate();
        let waiters: Vec<_> = (0..2)
            .map(|_| {
                let (gate, at) = (Arc::clone(&gate), clock.as_clock());
                thread::spawn(move || {
                    // Held until both have judged, so neither gives its
                    // reservation back before the other looks.
                    gate.reserve_within(Duration::from_secs(5), &at)
                })
            })
            .collect();
        process.release();
        let admitted: Vec<_> = waiters.into_iter().map(|w| w.join().unwrap()).collect();
        assert_eq!(admitted.iter().filter(|r| r.is_ok()).count(), 1);
    }

    #[test]
    fn a_terminate_by_any_holder_is_seen_by_the_gate() {
        let clock = clock();
        let gate = Arc::new(Gate::default());
        let (process, watch) = child(&clock);
        process.ignore();
        gate.reserve().unwrap().fill(1, Arc::clone(&watch));
        // Another holder's clone terminates: the gate's copy sees it.
        let other = Arc::clone(&watch);
        other.terminate();
        let waiting = {
            let (gate, at) = (Arc::clone(&gate), clock.as_clock());
            thread::spawn(move || gate.reserve_within(Duration::from_secs(5), &at).is_ok())
        };
        process.release();
        assert!(waiting.join().unwrap());
    }

    #[test]
    fn occupied_is_a_start_in_flight_or_a_child_not_exited() {
        let clock = clock();
        let gate = Arc::new(Gate::default());
        assert!(!gate.occupied());
        let reservation = gate.reserve().unwrap();
        assert!(gate.occupied());
        drop(reservation);
        assert!(!gate.occupied());
        let (process, watch) = child(&clock);
        gate.reserve().unwrap().fill(1, Arc::clone(&watch));
        assert!(gate.occupied());
        watch.terminate();
        assert!(process.has_exited());
        assert!(!gate.occupied());
    }

    #[test]
    fn an_armed_guard_terminates_and_a_disarmed_one_does_not() {
        let clock = clock();
        let (process, watch) = child(&clock);
        drop(StartedGuard::new(&watch));
        assert_eq!(process.terminated(), 1);
        let (process, watch) = child(&clock);
        StartedGuard::new(&watch).disarm();
        assert_eq!(process.terminated(), 0);
    }
}
