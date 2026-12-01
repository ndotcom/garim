// SPDX-License-Identifier: GPL-3.0-or-later
//! The process's one camera-access request and the callers waiting on it.
//! Safe code only; the system call that starts the request is the caller's.
//!
//! One request serves every waiter, as Firefox does on macOS
//! (`widget/cocoa/nsCocoaUtils.mm` `RequestCapturePermission`: "If we are
//! already waiting ... don't start a new request"). The status is read
//! before the lock is taken: the system's completion handler needs the
//! same lock, and a status read held under it could wait on the queue the
//! handler runs on. The waiter is then kept and the flag checked under one
//! hold, so a waiter is either served by the request in flight or starts
//! its own. The answer takes the waiters and clears the flag under one
//! hold, and calls them with the lock released, so a waiter may join again
//! from its callback. A `Pending` read that went stale before the lock
//! (the answer came between) joins the request in flight or, after the
//! take, starts a fresh one; if the system never answers that one, the
//! next join after the user's decision reads the status directly.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::capture::Access;

/// What a waiter is called with: `true` for a grant.
pub(crate) type OnAnswer = Box<dyn FnOnce(bool) + Send>;

/// The waiters of the one request in flight, if any.
pub(crate) struct Waiters(Mutex<State>);

struct State {
    waiting: Vec<OnAnswer>,
    in_flight: bool,
}

impl Waiters {
    pub(crate) const fn new() -> Waiters {
        Waiters(Mutex::new(State {
            waiting: Vec::new(),
            in_flight: false,
        }))
    }

    /// The access `status` reads, read before the lock. When it is `Pending`,
    /// `on_answer` waits for the next [`Waiters::answer`], and the `bool`
    /// is `true` when no request was in flight: the caller must then start
    /// one, after this returns. Otherwise `on_answer` is dropped unused.
    pub(crate) fn join(
        &self,
        status: impl FnOnce() -> Access,
        on_answer: OnAnswer,
    ) -> (Access, bool) {
        let access = status();
        if access != Access::Pending {
            return (access, false);
        }
        let mut state = self.lock();
        state.waiting.push(on_answer);
        let start = !state.in_flight;
        state.in_flight = true;
        (access, start)
    }

    /// Calls every waiter once with `granted`, with the lock released, and
    /// lets the next join start a new request. A waiter that panics loses
    /// only its own answer; the panic stops here, so none unwinds into the
    /// system's queue, and one warning is logged per answer.
    pub(crate) fn answer(&self, granted: bool) {
        let waiting = {
            let mut state = self.lock();
            state.in_flight = false;
            std::mem::take(&mut state.waiting)
        };
        let mut panicked = false;
        for on_answer in waiting {
            // The waiter is consumed by the call, so nothing it left half
            // done is seen again.
            panicked |= catch_unwind(AssertUnwindSafe(|| on_answer(granted))).is_err();
        }
        if panicked {
            tracing::warn!("a camera access waiter panicked");
        }
    }

    /// The state, whatever a panic elsewhere left: it is a list and a flag,
    /// both whole at every step.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;

    fn pending() -> Access {
        Access::Pending
    }

    /// A waiter that adds each answer it gets to `seen`.
    fn recorder(seen: &Arc<Mutex<Vec<bool>>>) -> OnAnswer {
        let seen = Arc::clone(seen);
        Box::new(move |granted| seen.lock().unwrap().push(granted))
    }

    #[test]
    fn the_first_waiter_starts_the_request() {
        let waiters = Waiters::new();
        assert_eq!(
            waiters.join(pending, Box::new(|_| {})),
            (Access::Pending, true)
        );
    }

    #[test]
    fn a_second_waiter_joins_it() {
        let waiters = Waiters::new();
        waiters.join(pending, Box::new(|_| {}));
        assert_eq!(
            waiters.join(pending, Box::new(|_| {})),
            (Access::Pending, false)
        );
    }

    #[test]
    fn a_decided_status_keeps_no_waiter_and_starts_nothing() {
        let waiters = Waiters::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        for access in [Access::Granted, Access::Refused] {
            assert_eq!(waiters.join(|| access, recorder(&seen)), (access, false));
        }
        waiters.answer(true);
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(Arc::strong_count(&seen), 1, "a waiter was kept");
    }

    #[test]
    fn the_answer_reaches_every_waiter_once() {
        let waiters = Waiters::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        waiters.join(pending, recorder(&seen));
        waiters.join(pending, recorder(&seen));
        waiters.answer(true);
        waiters.answer(false);
        assert_eq!(*seen.lock().unwrap(), [true, true]);
    }

    #[test]
    fn a_new_request_can_start_after_an_answer() {
        let waiters = Waiters::new();
        waiters.join(pending, Box::new(|_| {}));
        waiters.answer(false);
        assert_eq!(
            waiters.join(pending, Box::new(|_| {})),
            (Access::Pending, true)
        );
    }

    #[test]
    fn a_waiter_pushed_after_the_take_starts_a_new_request() {
        // The handler took the list and is calling the waiters while the
        // status still reads undecided: a waiter that joins now is not
        // served by this answer, so it must start its own request.
        let waiters = Arc::new(Waiters::new());
        let started = Arc::new(Mutex::new(None));
        let later = Arc::new(AtomicU32::new(0));
        let (inner, flag, count) = (
            Arc::clone(&waiters),
            Arc::clone(&started),
            Arc::clone(&later),
        );
        waiters.join(
            pending,
            Box::new(move |_| {
                let counted = Arc::clone(&count);
                let joined = inner.join(
                    pending,
                    Box::new(move |_| {
                        counted.fetch_add(1, Ordering::SeqCst);
                    }),
                );
                *flag.lock().unwrap() = Some(joined);
            }),
        );
        waiters.answer(true);
        assert_eq!(*started.lock().unwrap(), Some((Access::Pending, true)));
        assert_eq!(later.load(Ordering::SeqCst), 0, "served by the old answer");
        waiters.answer(true);
        assert_eq!(later.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_status_is_read_without_the_lock() {
        // The system's handler takes the same lock; a status read that
        // waits on the handler's queue must not hold it. Would deadlock if
        // `status` were called under the lock.
        let waiters = Arc::new(Waiters::new());
        let seen = Arc::new(Mutex::new(Vec::new()));
        waiters.join(pending, recorder(&seen));
        let inner = Arc::clone(&waiters);
        let joined = waiters.join(
            move || {
                inner.answer(true);
                Access::Pending
            },
            Box::new(|_| {}),
        );
        // The answer inside the read served the first waiter and cleared
        // the flag, so the stale `Pending` starts a fresh request.
        assert_eq!(joined, (Access::Pending, true));
        assert_eq!(*seen.lock().unwrap(), [true]);
    }

    #[test]
    fn a_panicking_waiter_does_not_lose_the_others_their_answer() {
        let waiters = Waiters::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        waiters.join(pending, recorder(&seen));
        waiters.join(pending, Box::new(|_| panic!("a waiter that panics")));
        waiters.join(pending, recorder(&seen));
        waiters.answer(false);
        assert_eq!(*seen.lock().unwrap(), [false, false]);
    }

    #[test]
    fn a_waiter_may_call_request_access_from_on_answer() {
        // Would deadlock if the waiters were called with the lock held.
        let waiters = Arc::new(Waiters::new());
        let seen = Arc::new(Mutex::new(None));
        let (inner, out) = (Arc::clone(&waiters), Arc::clone(&seen));
        waiters.join(
            pending,
            Box::new(move |_| {
                *out.lock().unwrap() = Some(inner.join(|| Access::Granted, Box::new(|_| {})));
            }),
        );
        waiters.answer(true);
        assert_eq!(*seen.lock().unwrap(), Some((Access::Granted, false)));
    }
}
