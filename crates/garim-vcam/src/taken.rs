// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether the driver takes this host's frames, judged from the count of
//! the queue the host feeds: only the driver removes elements, so a count
//! below what the host left after its last call is a removal.
//!
//! Invariant: pure functions of counts and times passed in; no clock is
//! read here, so the window is tested without sleeping.

use crate::camera::{ReaderCount, SessionState};

/// How long without a removal, while the driver has readers, before the
/// host is judged not to be the owner, in nanoseconds. Provisional: it
/// rests on one precedent, `CONSUMER_TIMEOUT` (2 s) in rosylilly/ugoe
/// (<https://github.com/rosylilly/ugoe>, `apps/studio/vcam/src/lib.rs`
/// L164-193 at `cb86efea`), which judges its consumer from the queue's
/// count. A wrong `NotOwner` is a status error only; it changes no pixel.
#[cfg_attr(
    not(any(test, target_os = "macos")),
    expect(dead_code, reason = "only the macOS transport judges ownership")
)]
pub(crate) const OWNER_WINDOW_NANOS: u64 = 2_000_000_000;

/// The removal tracker of one feeding session.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(
    not(any(test, target_os = "macos")),
    expect(dead_code, reason = "only the macOS transport judges ownership")
)]
pub(crate) struct Taken {
    /// The count after this host's last call: the count read at its start,
    /// plus one if it enqueued. Computed, never read back, so a removal
    /// right after the enqueue is not missed.
    left: usize,
    last_removal: Option<u64>,
    first_sent: Option<u64>,
}

#[cfg_attr(
    not(any(test, target_os = "macos")),
    expect(dead_code, reason = "only the macOS transport judges ownership")
)]
impl Taken {
    /// Records a removal at `now` when `count`, read at the start of a
    /// call, is below the count left after the previous one.
    pub(crate) fn observe(&mut self, count: usize, now: u64) {
        if count < self.left {
            self.last_removal = Some(now);
        }
    }

    /// Ends a call that read `count` at its start; `sent` when it enqueued.
    pub(crate) fn settle(&mut self, count: usize, sent: bool, now: u64) {
        self.left = count + usize::from(sent);
        if sent && self.first_sent.is_none() {
            self.first_sent = Some(now);
        }
    }

    /// [`judge`] over this session's record.
    pub(crate) fn judge(&self, present: bool, readers: ReaderCount, now: u64) -> SessionState {
        judge(present, readers, self.first_sent, self.last_removal, now)
    }
}

/// The session state at `now`: `DriverAbsent` when the device is not
/// listed and alive; `Owner` after a removal within the window; `Unknown`
/// before the window since the first sent frame has passed; `NotOwner`
/// when the driver has readers and took nothing for the window; `Unknown`
/// otherwise, since with no readers nothing shows whose frames it would
/// take.
#[cfg_attr(
    not(any(test, target_os = "macos")),
    expect(dead_code, reason = "only the macOS transport judges ownership")
)]
pub(crate) fn judge(
    present: bool,
    readers: ReaderCount,
    first_sent: Option<u64>,
    last_removal: Option<u64>,
    now: u64,
) -> SessionState {
    let within = |at: u64| now.saturating_sub(at) < OWNER_WINDOW_NANOS;
    if !present {
        return SessionState::DriverAbsent;
    }
    if last_removal.is_some_and(within) {
        return SessionState::Owner;
    }
    match (first_sent, readers) {
        (None, _) => SessionState::Unknown,
        (Some(first), _) if within(first) => SessionState::Unknown,
        (Some(_), ReaderCount::Known(n)) if n > 0 => SessionState::NotOwner,
        _ => SessionState::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u64 = OWNER_WINDOW_NANOS;
    const ONE: ReaderCount = ReaderCount::Known(1);

    #[test]
    fn a_removal_within_the_window_is_owner() {
        assert_eq!(judge(true, ONE, Some(0), Some(10), 10), SessionState::Owner);
        assert_eq!(
            judge(true, ONE, Some(0), Some(10), 10 + W - 1),
            SessionState::Owner
        );
    }

    #[test]
    fn nothing_taken_for_the_window_with_readers_is_not_owner() {
        assert_eq!(judge(true, ONE, Some(0), None, W), SessionState::NotOwner);
        assert_eq!(
            judge(true, ONE, Some(0), Some(5), W + 5),
            SessionState::NotOwner
        );
    }

    #[test]
    fn a_removal_makes_it_owner_again() {
        let mut taken = Taken::default();
        taken.observe(0, 0);
        taken.settle(0, true, 0);
        assert_eq!(taken.judge(true, ONE, 3 * W), SessionState::NotOwner);
        taken.observe(0, 3 * W);
        assert_eq!(taken.judge(true, ONE, 3 * W), SessionState::Owner);
    }

    #[test]
    fn no_readers_or_unknown_readers_is_never_not_owner() {
        for readers in [ReaderCount::Known(0), ReaderCount::Unknown] {
            for now in [0, W - 1, W, 10 * W] {
                assert_eq!(
                    judge(true, readers, Some(0), None, now),
                    SessionState::Unknown
                );
            }
        }
    }

    #[test]
    fn a_device_not_alive_or_not_listed_is_driver_absent() {
        assert_eq!(
            judge(false, ONE, Some(0), Some(1), 1),
            SessionState::DriverAbsent
        );
        assert_eq!(judge(false, ONE, None, None, 0), SessionState::DriverAbsent);
    }

    #[test]
    fn before_the_window_has_passed_it_is_unknown() {
        assert_eq!(judge(true, ONE, None, None, 10 * W), SessionState::Unknown);
        assert_eq!(
            judge(true, ONE, Some(W), None, 2 * W - 1),
            SessionState::Unknown
        );
    }

    #[test]
    fn a_lower_count_is_a_removal_and_an_equal_one_is_not() {
        let mut taken = Taken::default();
        taken.observe(0, 0);
        taken.settle(0, true, 0);
        taken.observe(1, 5);
        assert_eq!(taken.last_removal, None);
        taken.settle(1, false, 5);
        taken.observe(0, 7);
        assert_eq!(taken.last_removal, Some(7));
    }

    #[test]
    fn a_removal_right_after_an_enqueue_is_seen_on_the_next_call() {
        // The host read 2 and enqueued, leaving 3; the driver took one at
        // once, so the next call reads 2 again.
        let mut taken = Taken::default();
        taken.settle(2, true, 0);
        taken.observe(2, 1);
        assert_eq!(taken.last_removal, Some(1));
    }
}
