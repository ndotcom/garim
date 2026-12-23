// SPDX-License-Identifier: GPL-3.0-or-later
//! Stages of an interface pass whose time is logged when long, for a
//! measuring build: where the interface thread's seconds go when the
//! window stops answering. A line is a fixed word and a number of
//! milliseconds, nothing else.

use std::time::{Duration, Instant};

/// A stage that took longer than this is logged; shorter ones are the
/// ordinary cost of a pass and would bury the long ones.
pub(super) const HELD_OVER: Duration = Duration::from_millis(100);

/// Milliseconds to log for a stage that ran from `start` to `end`: `Some`
/// only when it took longer than [`HELD_OVER`]. An `end` before `start` is
/// no time.
pub(super) fn held(start: Instant, end: Instant) -> Option<u128> {
    let took = end.saturating_duration_since(start);
    (took > HELD_OVER).then_some(took.as_millis())
}

/// Logs `stage` (a fixed word) when [`held`] says it took long.
pub(super) fn note(stage: &'static str, start: Instant, end: Instant) {
    if let Some(ms) = held(start, end) {
        tracing::info!(stage, ms, "interface stage held");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_is_none_at_and_under_the_threshold_and_some_over_it() {
        let base = Instant::now();
        let at = |ms| base + Duration::from_millis(ms);
        // 99 and 100 ms are not over the 100 ms threshold; 101 and 2500 are.
        assert_eq!(held(base, at(99)), None);
        assert_eq!(held(base, at(100)), None);
        assert_eq!(held(base, at(101)), Some(101));
        assert_eq!(held(base, at(2500)), Some(2500));
        // An end before its start is no time at all.
        assert_eq!(held(at(2500), base), None);
    }
}
