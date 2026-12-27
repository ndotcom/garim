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
    /// Feeds one pass with its `gaps`; `busy`: the run had something to do
    /// in it; `woke`: the system slept before it (the monotonic clock
    /// stood meanwhile). True when the run is to end now. Every gap counts
    /// whole: nothing keeps such a run awake, so the system may stretch its
    /// passes, and a rule that dropped long gaps would never end it.
    pub(super) fn pass(&mut self, busy: bool, gaps: Gaps, woke: bool) -> bool {
        if busy || woke {
            self.counted = Duration::ZERO;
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
            assert!(!idle.pass(false, gap(500), false), "{pass}");
        }
        // 29.5 s counted; the next half second reaches 30 s.
        assert!(idle.pass(false, gap(500), false));
        assert_eq!(CAMERA_IDLE, Duration::from_secs(30));
    }

    #[test]
    fn a_busy_pass_or_a_wake_starts_the_count_again() {
        let mut idle = CameraIdle::default();
        assert!(!idle.pass(false, gap(29_000), false));
        assert!(!idle.pass(true, gap(500), false), "busy");
        assert!(
            !idle.pass(false, gap(29_000), false),
            "counted again from zero"
        );
        assert!(!idle.pass(false, wake(), true), "a wake");
        assert!(
            !idle.pass(false, gap(29_000), false),
            "counted again from zero"
        );
        assert!(idle.pass(false, gap(1_000), false));
    }

    /// Every gap counts whole, however long: the system may stretch the
    /// passes of a run nobody keeps awake, and a rule that dropped long
    /// gaps would never end such a run.
    #[test]
    fn long_gaps_count_whole() {
        let mut idle = CameraIdle::default();
        for pass in 1..=4 {
            assert!(!idle.pass(false, gap(7_000), false), "{pass}");
        }
        // 28 s counted; the fifth pass, 7 s later, is the first at or past 30 s.
        assert!(idle.pass(false, gap(7_000), false));
        let mut once = CameraIdle::default();
        assert!(once.pass(false, gap(45_000), false));
    }
}
