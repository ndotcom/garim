// SPDX-License-Identifier: GPL-3.0-or-later
//! The idle clock of a run started for a camera reader whose window the
//! user has not opened (ADR-0012 item 2): such a run ends itself once it
//! has had nothing to do for [`CAMERA_IDLE`] of counted time.

use std::time::Duration;

use crate::updater::schedule::Gaps;

/// How long a run started for a camera reader may have nothing to do
/// before it ends: 30 s, as systemd's bus services idle out
/// (`bus_event_loop_with_idle`).
pub(super) const CAMERA_IDLE: Duration = Duration::from_secs(30);

/// Counted time in which a run started for a camera reader had nothing to
/// do: the monotonic gaps between logic passes, whatever their length.
/// A busy pass or a wake starts the count again.
#[derive(Default)]
pub(super) struct CameraIdle {
    counted: Duration,
}

impl CameraIdle {
    /// Feeds one pass with its `gaps`. `busy`: the run had something to do
    /// in it; `woke`: the system slept before it (the monotonic clock
    /// stood meanwhile); `fresh`: the keeper has finished a turn since the
    /// pass before, so "nothing to do" was read from a view the keeper has
    /// renewed. True when the run is to end now.
    ///
    /// A busy pass or a wake starts the count again, fresh or not: what
    /// the window knows for itself is never stale, and a busy reading from
    /// a stale view errs on the side of keeping the run. Idle time is
    /// counted only on a fresh pass: while the keeper has not finished its
    /// first turn, or a turn is blocked, its view still says what it said,
    /// and a run must not end on that. A stale idle pass leaves the count
    /// as it is. Every counted gap counts whole: nothing keeps such a run
    /// awake, so the system may stretch its passes, and a rule that dropped
    /// long gaps would never end it.
    pub(super) fn pass(&mut self, busy: bool, gaps: Gaps, woke: bool, fresh: bool) -> bool {
        if busy || woke {
            self.counted = Duration::ZERO;
            return false;
        }
        if !fresh {
            return false;
        }
        self.counted = self.counted.saturating_add(gaps.monotonic);
        self.counted >= CAMERA_IDLE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gap(ms: u64) -> Gaps {
        Gaps {
            monotonic: Duration::from_millis(ms),
            wall: Duration::from_millis(ms),
        }
    }

    /// A gap whose wall part ran on while the monotonic one stood: a wake.
    fn wake() -> Gaps {
        Gaps {
            monotonic: Duration::from_millis(500),
            wall: Duration::from_secs(600),
        }
    }

    #[test]
    fn the_count_ends_at_thirty_seconds_and_not_before() {
        let mut idle = CameraIdle::default();
        for pass in 1..=59 {
            assert!(!idle.pass(false, gap(500), false, true), "{pass}");
        }
        // 29.5 s counted; the next half second reaches 30 s.
        assert!(idle.pass(false, gap(500), false, true));
        assert_eq!(CAMERA_IDLE, Duration::from_secs(30));
    }

    #[test]
    fn a_busy_pass_or_a_wake_starts_the_count_again() {
        let mut idle = CameraIdle::default();
        assert!(!idle.pass(false, gap(29_000), false, true));
        assert!(!idle.pass(true, gap(500), false, true), "busy");
        assert!(
            !idle.pass(false, gap(29_000), false, true),
            "counted again from zero"
        );
        assert!(!idle.pass(false, wake(), true, true), "a wake");
        assert!(
            !idle.pass(false, gap(29_000), false, true),
            "counted again from zero"
        );
        assert!(idle.pass(false, gap(1_000), false, true));
    }

    /// Every gap counts whole, however long: the system may stretch the
    /// passes of a run nobody keeps awake, and a rule that dropped long
    /// gaps would never end such a run.
    #[test]
    fn long_gaps_count_whole() {
        let mut idle = CameraIdle::default();
        for pass in 1..=4 {
            assert!(!idle.pass(false, gap(7_000), false, true), "{pass}");
        }
        // 28 s counted; the fifth pass, 7 s later, is the first at or past 30 s.
        assert!(idle.pass(false, gap(7_000), false, true));
        let mut once = CameraIdle::default();
        assert!(once.pass(false, gap(45_000), false, true));
    }

    /// An idle pass on a view the keeper has not renewed adds nothing and
    /// takes nothing away: ten such passes of 7 s leave 29 s counted, and
    /// the next fresh second ends the run.
    #[test]
    fn a_stale_idle_pass_neither_counts_nor_resets() {
        let mut idle = CameraIdle::default();
        assert!(!idle.pass(false, gap(29_000), false, true));
        for pass in 1..=10 {
            assert!(!idle.pass(false, gap(7_000), false, false), "{pass}");
        }
        assert!(idle.pass(false, gap(1_000), false, true));
    }

    /// A wake is the window's own knowledge: it starts the count again
    /// also on a pass whose view is stale.
    #[test]
    fn a_wake_on_a_stale_pass_starts_the_count_again() {
        let mut idle = CameraIdle::default();
        assert!(!idle.pass(false, gap(28_000), false, true));
        assert!(!idle.pass(false, wake(), true, false), "a stale wake");
        assert!(
            !idle.pass(false, gap(29_000), false, true),
            "counted again from zero"
        );
        assert!(idle.pass(false, gap(1_000), false, true));
    }

    /// A busy reading keeps the run also from a stale view: it starts the
    /// count again.
    #[test]
    fn a_busy_stale_pass_starts_the_count_again() {
        let mut idle = CameraIdle::default();
        assert!(!idle.pass(false, gap(29_000), false, true));
        assert!(!idle.pass(true, gap(500), false, false), "busy and stale");
        assert!(
            !idle.pass(false, gap(29_000), false, true),
            "counted again from zero"
        );
        assert!(idle.pass(false, gap(1_000), false, true));
    }
}
