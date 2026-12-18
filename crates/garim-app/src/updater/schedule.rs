// SPDX-License-Identifier: GPL-3.0-or-later
//! When the automatic update check is due, and when the app has been idle
//! long enough to install (ADR-0029, sections 6 and 7).
//!
//! Pure values: the caller measures the gaps between its logic passes and
//! hands them in; nothing here reads a clock, does I/O or logs. Counted and
//! idle time saturate at `Duration::MAX`; the next due moment is built with
//! checked arithmetic, and when it does not fit nothing is due again. So no
//! gap and no fraction can make it panic.
//!
//! The check: the first is due 30 seconds of counted time after start; each
//! later one at a drawn moment within the 24-hour window after the one that
//! holds the present. Counted time is the larger of the two gaps per pass,
//! so a sleep counts (the wall clock moves on) and a clock set back does not
//! stall it (the monotonic clock moves on); however long a pass was, it
//! makes one check due, never several.
//!
//! The idle count: five minutes of hidden passes that each vouch for the
//! time since the pass before. A pass the caller says does not hold, a pass
//! that came too late, or a wake (the wall clock ran on while the monotonic
//! one stood, as macOS's `Instant` does in sleep) starts it again.

use std::time::Duration;

/// The two gaps since the logic pass before, as the caller measured them:
/// by the monotonic clock and by the wall clock (a wall clock that went
/// backwards is given as zero).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Gaps {
    /// The gap by the monotonic clock.
    pub(crate) monotonic: Duration,
    /// The gap by the wall clock; zero when it went backwards.
    pub(crate) wall: Duration,
}

/// Counted time after start at which the first check is due.
pub(crate) const FIRST_CHECK: Duration = Duration::from_secs(30);

/// The length of one window: at most one check falls in each.
pub(crate) const DAY: Duration = Duration::from_secs(24 * 60 * 60);

const DAY_NANOS: u128 = DAY.as_nanos();

/// When the next update check is due. Windows of counted time are numbered
/// from 1: window `n` is `[FIRST_CHECK + (n - 1) * DAY, FIRST_CHECK + n * DAY)`.
pub(crate) struct CheckSchedule {
    counted: Duration,
    /// `None` once the next window's start, counted from [`FIRST_CHECK`],
    /// is more than `u64::MAX` nanoseconds (about 584 years of counted
    /// time), since it is built through a `u64` of nanoseconds: then
    /// nothing is due again.
    due_at: Option<Duration>,
    waiting: bool,
}

impl CheckSchedule {
    /// Nothing counted; the first check is due at [`FIRST_CHECK`].
    pub(crate) fn new() -> CheckSchedule {
        CheckSchedule {
            counted: Duration::ZERO,
            due_at: Some(FIRST_CHECK),
            waiting: false,
        }
    }

    /// Counts one pass: the larger of its two gaps. A check whose moment
    /// has been reached becomes due and stays due until [`Self::taken`].
    pub(crate) fn tick(&mut self, gaps: Gaps) {
        self.counted = self.counted.saturating_add(gaps.monotonic.max(gaps.wall));
        if self.due_at.is_some_and(|due_at| self.counted >= due_at) {
            self.waiting = true;
        }
    }

    /// Whether a check is due and not yet taken.
    pub(crate) fn due(&self) -> bool {
        self.waiting
    }

    /// The due check was made: the next is due at `fraction` of the window
    /// after the one that holds the present (see [`offset`] for how
    /// `fraction` is read). Does nothing unless a check is due.
    pub(crate) fn taken(&mut self, fraction: f64) {
        if !self.waiting {
            return;
        }
        let since = self.counted.saturating_sub(FIRST_CHECK).as_nanos();
        let next_window = since / DAY_NANOS + 1;
        self.due_at = next_window
            .checked_mul(DAY_NANOS)
            .and_then(|nanos| u64::try_from(nanos).ok())
            .map(Duration::from_nanos)
            .and_then(|start| start.checked_add(FIRST_CHECK))
            .and_then(|start| start.checked_add(offset(fraction)));
        self.waiting = false;
    }
}

/// Where in its window a check falls: `fraction * DAY` as a float product,
/// truncated to whole nanoseconds (so it may differ from the exact product
/// by a nanosecond), and capped at `DAY - 1 ns`, which keeps it inside its
/// window. A NaN or a value below 0 counts as 0; a value of 1 or more
/// counts as the largest allowed.
pub(crate) fn offset(fraction: f64) -> Duration {
    let largest = DAY_NANOS - 1;
    let nanos = if fraction.is_nan() || fraction <= 0.0 {
        0
    } else if fraction >= 1.0 {
        largest
    } else {
        // In (0, 1) the float product lies within [0, DAY_NANOS] (rounding
        // can reach the top), so the cast truncates and cannot saturate.
        ((fraction * DAY_NANOS as f64) as u128).min(largest)
    };
    // At most DAY's nanoseconds, which fit in a `u64`.
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

/// How long the hidden app must have been idle before an install.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "read by the unattended install, which is not built"
    )
)]
pub(crate) const IDLE_FOR: Duration = Duration::from_secs(5 * 60);

/// A wall gap that exceeds the monotonic gap by more than this is a wake:
/// two periods of the 500 ms hidden pass that the monotonic clock does not
/// account for. A clock correction or change of more than this counts as
/// one too, which only restarts the count.
pub(crate) const WAKE_BOUND: Duration = Duration::from_secs(1);

/// The schedule's rule for a wake: the wall gap exceeds the monotonic one
/// by more than [`WAKE_BOUND`]. The idle count and the install's machine
/// both read it, from the one measure of each pass.
pub(crate) fn woke(gaps: Gaps) -> bool {
    gaps.wall.saturating_sub(gaps.monotonic) > WAKE_BOUND
}

/// A monotonic gap longer than this means the process was held up (napped,
/// suspended, starved) and cannot vouch for the time in between: ten
/// periods of the hidden pass, eight times the largest gap seen on a hidden
/// host kept awake.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "read by the unattended install, which is not built"
    )
)]
pub(crate) const STRETCH_BOUND: Duration = Duration::from_secs(5);

/// Five vouched idle minutes, counted pass by pass.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "read by the unattended install, which is not built"
    )
)]
pub(crate) struct IdleMinutes {
    held: Duration,
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "read by the unattended install, which is not built"
    )
)]
impl IdleMinutes {
    /// Nothing counted.
    pub(crate) fn new() -> IdleMinutes {
        IdleMinutes {
            held: Duration::ZERO,
        }
    }

    /// Counts one pass and says whether [`IDLE_FOR`] has been reached.
    /// `holds` is false whenever the window is shown or anything else
    /// interrupts the idle wait, so the count only ever runs over hidden
    /// passes. The count starts again when `holds` is false, when the
    /// monotonic gap exceeds [`STRETCH_BOUND`], or when the wall gap
    /// exceeds the monotonic one by more than [`WAKE_BOUND`]; a pass exactly
    /// at a bound does not restart it. Otherwise it grows by the monotonic
    /// gap only, so a wall clock set back (a wall gap of zero) or a small
    /// jump forward neither stalls nor speeds it.
    pub(crate) fn tick(&mut self, gaps: Gaps, holds: bool) -> bool {
        if !holds || gaps.monotonic > STRETCH_BOUND || woke(gaps) {
            self.held = Duration::ZERO;
        } else {
            self.held = self.held.saturating_add(gaps.monotonic);
        }
        self.held >= IDLE_FOR
    }
}
