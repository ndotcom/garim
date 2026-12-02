// SPDX-License-Identifier: GPL-3.0-or-later
//! The cadence of the Windows host's real tries at creating its objects
//! (the transport's `Frames`, the reader watch's `Readers` and `Wake`), and
//! what a run of refusals means: for the transport's session, and for the
//! watch's "held".
//!
//! The caller calls `start` on every pass while the transport is not
//! feeding (ADR-0023), about thirty times a second; a real try is made at
//! most once a `TRY_INTERVAL_MS`, which is ADR-0021's "goes on trying once a
//! second" whatever the caller's rate. A name held by another program reads
//! as waiting for `HOST_RETRY_MS` after the first refusal of a run (readers
//! of a host that died let go within the freshness limit), and as not owned
//! after that, when the user is told. Pure: times are `Duration`s on the
//! transport's own monotonic clock, passed in.

use std::time::Duration;

use super::layout::HOST_RETRY_MS;

/// The least time between two real tries, in milliseconds. Rust only: the
/// filter never retries a create, so the generated header does not carry it.
pub(crate) const TRY_INTERVAL_MS: u32 = 1000;

/// What a held name reads as.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Held {
    /// Within `HOST_RETRY_MS` of the first refusal: no notice yet.
    Waiting,
    /// Refused for `HOST_RETRY_MS` or longer: another program holds the
    /// names, and the user is told.
    NotOwner,
}

/// When the last real try was made, and when the open run of refusals
/// began.
#[derive(Default, Debug)]
pub(crate) struct Tries {
    last_real: Option<Duration>,
    first_refused: Option<Duration>,
}

impl Tries {
    /// A real try is due at once after construction, after a success and
    /// after `forget`; otherwise `TRY_INTERVAL_MS` after the last one. A
    /// clock that went back counts as no time passed.
    pub(crate) fn due(&self, now: Duration) -> bool {
        self.last_real
            .is_none_or(|last| now.saturating_sub(last) >= millis(TRY_INTERVAL_MS))
    }

    /// How long until a real try is due: zero when one is due now. The
    /// reader watch's worker waits this long, so a wait the system's tick
    /// ends early is followed by a short one, not by a second's delay.
    pub(crate) fn until_due(&self, now: Duration) -> Duration {
        self.last_real.map_or(Duration::ZERO, |last| {
            (last + millis(TRY_INTERVAL_MS)).saturating_sub(now.max(last))
        })
    }

    /// Notes a real try, whatever its result. A failed system call ends no
    /// run of refusals: the name may still be held.
    pub(crate) fn tried(&mut self, now: Duration) {
        self.last_real = Some(now);
    }

    /// Notes that a name was taken: opens a run of refusals unless one is
    /// open.
    pub(crate) fn refused(&mut self, now: Duration) {
        self.first_refused.get_or_insert(now);
    }

    /// Ends the run of refusals and makes the next try due at once.
    pub(crate) fn succeeded(&mut self) {
        *self = Tries::default();
    }

    /// Makes the next try due at once and ends any run of refusals, for
    /// the first `start` after a `stop`: a host started again gets its two
    /// seconds anew (ADR-0021: it "tries again for two seconds").
    pub(crate) fn forget(&mut self) {
        *self = Tries::default();
    }

    /// Ends the run of refusals and leaves the pacing as it is: a try that
    /// found the filter not registered is still a real try, and an earlier
    /// run of refusals says nothing about the names once it ended there.
    pub(crate) fn end_refusals(&mut self) {
        self.first_refused = None;
    }

    /// What a held name reads as at `now`; `None` while no run of refusals
    /// is open.
    pub(crate) fn held(&self, now: Duration) -> Option<Held> {
        let first = self.first_refused?;
        if now.saturating_sub(first) >= millis(HOST_RETRY_MS) {
            Some(Held::NotOwner)
        } else {
            Some(Held::Waiting)
        }
    }
}

fn millis(ms: u32) -> Duration {
    Duration::from_millis(u64::from(ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn the_first_try_is_due_at_once() {
        assert!(Tries::default().due(at(0)));
        assert!(Tries::default().due(at(123_456)));
    }

    #[test]
    fn a_refused_try_is_due_again_after_a_second_and_not_before() {
        let mut tries = Tries::default();
        tries.tried(at(500));
        tries.refused(at(500));
        assert!(!tries.due(at(500)));
        assert!(!tries.due(at(1499)));
        assert!(tries.due(at(1500)));
    }

    #[test]
    fn a_refused_create_is_retried_once_a_second() {
        let mut tries = Tries::default();
        assert_eq!(tries.until_due(at(0)), at(0));
        tries.tried(at(500));
        tries.refused(at(500));
        assert_eq!(tries.until_due(at(500)), at(1000));
        assert_eq!(tries.until_due(at(1485)), at(15));
        assert_eq!(tries.until_due(at(1500)), at(0));
        assert_eq!(tries.until_due(at(9000)), at(0));
        // A clock that went back: a whole interval from the last try.
        assert_eq!(tries.until_due(at(10)), at(1000));
    }

    #[test]
    fn a_held_name_waits_two_seconds_then_is_not_owner() {
        let mut tries = Tries::default();
        assert_eq!(tries.held(at(0)), None);
        for ms in [100, 1100] {
            tries.tried(at(ms));
            tries.refused(at(ms));
        }
        assert_eq!(tries.held(at(2099)), Some(Held::Waiting));
        tries.tried(at(2100));
        tries.refused(at(2100));
        assert_eq!(tries.held(at(2100)), Some(Held::NotOwner));
        assert_eq!(tries.held(at(9000)), Some(Held::NotOwner));
    }

    #[test]
    fn a_success_clears_the_run() {
        let mut tries = Tries::default();
        tries.tried(at(0));
        tries.refused(at(0));
        tries.tried(at(1000));
        tries.succeeded();
        assert_eq!(tries.held(at(5000)), None);
        assert!(tries.due(at(1000)));
        tries.tried(at(6000));
        tries.refused(at(6000));
        assert_eq!(tries.held(at(7999)), Some(Held::Waiting));
    }

    #[test]
    fn stop_makes_the_next_try_due_at_once() {
        let mut tries = Tries::default();
        tries.tried(at(0));
        tries.refused(at(0));
        tries.forget();
        assert!(tries.due(at(1)));
    }

    #[test]
    fn stop_ends_the_run_of_refusals() {
        let mut tries = Tries::default();
        tries.tried(at(0));
        tries.refused(at(0));
        tries.forget();
        assert_eq!(tries.held(at(5000)), None);
        tries.tried(at(5000));
        tries.refused(at(5000));
        assert_eq!(tries.held(at(6999)), Some(Held::Waiting));
        assert_eq!(tries.held(at(7000)), Some(Held::NotOwner));
    }

    #[test]
    fn ending_the_refusals_keeps_the_pacing() {
        let mut tries = Tries::default();
        for ms in [0, 1000, 2000] {
            tries.tried(at(ms));
            tries.refused(at(ms));
        }
        tries.tried(at(3000));
        tries.end_refusals();
        assert_eq!(tries.held(at(3000)), None);
        assert!(!tries.due(at(3999)));
        assert!(tries.due(at(4000)));
        tries.tried(at(4000));
        tries.refused(at(4000));
        assert_eq!(tries.held(at(5999)), Some(Held::Waiting));
    }

    #[test]
    fn a_failed_system_call_is_a_try_but_not_a_refusal() {
        let mut tries = Tries::default();
        tries.tried(at(0));
        assert!(!tries.due(at(999)));
        assert!(tries.due(at(1000)));
        assert_eq!(tries.held(at(5000)), None);
    }

    #[test]
    fn a_clock_that_went_back_makes_no_try_due() {
        let mut tries = Tries::default();
        tries.tried(at(5000));
        assert!(!tries.due(at(10)));
    }
}
