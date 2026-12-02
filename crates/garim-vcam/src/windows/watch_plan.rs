// SPDX-License-Identifier: GPL-3.0-or-later
//! The pure rules of the Windows reader watch (ADR-0021, amendment of
//! 2026-12-02): when its worker beats and scans, how long it waits next,
//! when the count is too old to stand, what a scan that found records may
//! publish while the filter's registration is in doubt, and who may have a
//! watch at all.
//!
//! The schedule in one sentence: the worker waits on its stop event and
//! `Wake`, `HOST_BEAT_PERIOD_MS` while the last scan found a claimed record
//! and `WAKE_TIMEOUT_MS` otherwise; every wake-up beats; it scans on
//! `Start` (also when stop is already set), on `Wake`, on every timeout
//! while no record is claimed, and while one is claimed once at least
//! `WAKE_TIMEOUT_MS - HOST_BEAT_PERIOD_MS / 2` have passed since the last
//! scan, so a wait that the system's tick ends a little early still scans
//! about once a second and the late-scan rule (`SCAN_GAP_MS`) keeps its
//! premise. Pure: times are `Duration`s on the watch's own monotonic
//! clock, passed in.

use std::time::Duration;

use super::layout::HOST_BEAT_PERIOD_MS;
use super::registered::Registered;
use crate::camera::ReaderCount;

/// How long the worker waits for `Wake` while no record is claimed, and
/// so the interval of its scans (ADR-0021: "the host waits on `Wake` with
/// a one-second timeout").
pub(crate) const WAKE_TIMEOUT_MS: u32 = 1000;

/// A count whose last scan is older than this reads `Unknown`: two scans
/// missed, as the macOS watch's two missed looks (`STALE_AFTER`).
const STALE_AFTER: Duration = Duration::from_millis(2 * WAKE_TIMEOUT_MS as u64);

/// While a record is claimed, a timeout scans once this much has passed
/// since the last scan: a second, less half a beat period of slack.
const CLAIMED_SCAN_AFTER: Duration =
    Duration::from_millis((WAKE_TIMEOUT_MS - HOST_BEAT_PERIOD_MS / 2) as u64);

/// The medium integrity level's relative identifier (Microsoft,
/// "Well-known SIDs": `SECURITY_MANDATORY_MEDIUM_RID`, `0x00002000`,
/// "Medium integrity").
pub(crate) const MEDIUM_RID: u32 = 0x2000;

/// What ended the worker's wait, or that it has not waited yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Woke {
    /// The first turn after the table was created: no wait before it.
    Start,
    /// `Wake` was set: a reader claimed a record or reopened the objects.
    Wake,
    /// The wait's time ran out (or a failed step's back-off ended).
    Timeout,
}

/// What one turn of the worker does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Turn {
    /// Count the host's beat up.
    pub(crate) beat: bool,
    /// Scan the table.
    pub(crate) scan: bool,
}

/// What the worker remembers between turns.
#[derive(Default, Debug)]
pub(crate) struct WatchPlan {
    /// When the last successful scan ran; `None` before the first and
    /// after a failed one, which makes the next turn scan.
    last_scan: Option<Duration>,
    /// Whether the last successful scan left any record claimed.
    claimed: bool,
}

impl WatchPlan {
    /// The turn for a wake-up at `now`: always a beat; a scan as the
    /// module's schedule says. A clock that went back counts as no time.
    pub(crate) fn turn(&self, woke: Woke, now: Duration) -> Turn {
        let scan = match woke {
            Woke::Start | Woke::Wake => true,
            Woke::Timeout => {
                !self.claimed
                    || self
                        .last_scan
                        .is_none_or(|last| now.saturating_sub(last) >= CLAIMED_SCAN_AFTER)
            }
        };
        Turn { beat: true, scan }
    }

    /// Notes a successful scan at `now` and whether any record still holds
    /// a token after its frees ("claimed", not "counted": a record just
    /// claimed must keep the fast beat).
    pub(crate) fn scanned(&mut self, now: Duration, any_claimed: bool) {
        self.last_scan = Some(now);
        self.claimed = any_claimed;
    }

    /// Notes a scan that failed (a damaged header): the next turn scans
    /// again, and `claimed` stays as it was.
    pub(crate) fn scan_failed(&mut self) {
        self.last_scan = None;
    }

    /// How long the next wait may last, in milliseconds.
    pub(crate) fn wait_ms(&self) -> u32 {
        if self.claimed {
            HOST_BEAT_PERIOD_MS
        } else {
            WAKE_TIMEOUT_MS
        }
    }
}

/// Whether a count whose last scan ran at `last_scan` is too old to stand
/// at `now`: no scan yet, or more than two scan intervals ago. A clock that
/// went back counts as no time.
pub(crate) fn stale(last_scan: Option<Duration>, now: Duration) -> bool {
    last_scan.is_none_or(|last| now.saturating_sub(last) > STALE_AFTER)
}

/// What a scan that found `found` records may publish (ADR-0012): no
/// record is a known zero whatever the registry says; otherwise the count
/// when the filter is registered or this scan did not ask (`None`), and
/// `Unknown` when it is not registered or the registration could not be
/// read, since a filter that was unregistered can still be loaded in a
/// process that streams and keep its record beating.
pub(crate) fn publishable(found: u32, registered: Option<Registered>) -> ReaderCount {
    match (found, registered) {
        (0, _) => ReaderCount::Known(0),
        (_, None | Some(Registered::Yes)) => ReaderCount::Known(found),
        (_, Some(Registered::No | Registered::Undecided(_))) => ReaderCount::Unknown,
    }
}

/// Whether a registration answer read at `at` may stand at `now`: younger
/// than a claimed scan interval, so a storm of `Wake` (which any process of
/// the user can set) reads the registry about once a second at most. A
/// clock that went back counts as no time.
pub(crate) fn answer_fresh(at: Duration, now: Duration) -> bool {
    now.saturating_sub(at) < CLAIMED_SCAN_AFTER
}

/// Whether this process may have a watch: its token at medium integrity or
/// higher, and the calling thread not impersonating, so that the objects'
/// owner and every later retry, made under the process's token, come from
/// one token (ADR-0021, amendment of 2026-12-02).
pub(crate) fn admit(process_rid: u32, impersonating: bool) -> bool {
    process_rid >= MEDIUM_RID && !impersonating
}

/// [`admit`] over what could be read of the token: refused when the
/// process's level or the thread's impersonation could not be read.
pub(crate) fn admit_read(process_rid: Option<u32>, impersonating: Option<bool>) -> bool {
    matches!(
        (process_rid, impersonating),
        (Some(rid), Some(impersonating)) if admit(rid, impersonating)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn scanned(claimed: bool) -> WatchPlan {
        let mut plan = WatchPlan::default();
        plan.scanned(at(0), claimed);
        plan
    }

    #[test]
    fn every_wake_up_beats() {
        for claimed in [false, true] {
            let plan = scanned(claimed);
            for woke in [Woke::Start, Woke::Wake, Woke::Timeout] {
                for ms in [0, 1, 250, 999, 5000] {
                    assert!(plan.turn(woke, at(ms)).beat, "{woke:?} {ms} {claimed}");
                }
            }
        }
    }

    #[test]
    fn the_first_turn_scans_at_once() {
        assert!(WatchPlan::default().turn(Woke::Start, at(0)).scan);
        assert!(scanned(true).turn(Woke::Start, at(1)).scan);
    }

    #[test]
    fn the_idle_wait_is_long_and_the_claimed_wait_short() {
        assert_eq!(WatchPlan::default().wait_ms(), 1000);
        assert_eq!(scanned(false).wait_ms(), 1000);
        assert_eq!(scanned(true).wait_ms(), 250);
    }

    #[test]
    fn the_wait_returns_to_long_when_the_last_record_is_freed() {
        let mut plan = scanned(true);
        plan.scanned(at(1000), false);
        assert_eq!(plan.wait_ms(), 1000);
    }

    #[test]
    fn a_wake_scans_at_once_and_a_claimed_timeout_scans_once_a_second() {
        let plan = scanned(true);
        assert!(plan.turn(Woke::Wake, at(1)).scan);
        for ms in [250, 500, 750] {
            assert!(!plan.turn(Woke::Timeout, at(ms)).scan, "{ms}");
        }
        assert!(plan.turn(Woke::Timeout, at(1000)).scan);
    }

    #[test]
    fn every_idle_timeout_scans() {
        let plan = scanned(false);
        for ms in [1, 990, 1000, 1010] {
            assert!(plan.turn(Woke::Timeout, at(ms)).scan, "{ms}");
        }
    }

    #[test]
    fn a_timeout_a_tick_early_still_scans() {
        // Four claimed waits of 250 ms, each ended about a 15.6 ms tick
        // early, add up to about 937 ms.
        assert!(scanned(true).turn(Woke::Timeout, at(937)).scan);
        assert!(scanned(true).turn(Woke::Timeout, at(875)).scan);
        assert!(!scanned(true).turn(Woke::Timeout, at(874)).scan);
    }

    #[test]
    fn a_failed_scan_makes_the_next_turn_scan_and_keeps_claimed() {
        let mut plan = scanned(true);
        plan.scan_failed();
        assert!(plan.turn(Woke::Timeout, at(250)).scan);
        assert_eq!(plan.wait_ms(), 250);
    }

    #[test]
    fn a_clock_that_went_back_scans_nothing_more_while_claimed() {
        let mut plan = WatchPlan::default();
        plan.scanned(at(5000), true);
        assert!(!plan.turn(Woke::Timeout, at(10)).scan);
    }

    #[test]
    fn the_count_is_stale_after_two_looks() {
        assert!(stale(None, at(0)));
        assert!(!stale(Some(at(1000)), at(1000)));
        assert!(!stale(Some(at(1000)), at(3000)));
        assert!(stale(Some(at(1000)), at(3001)));
        assert!(!stale(Some(at(5000)), at(10)));
    }

    #[test]
    fn a_count_is_published_only_with_a_registration_that_holds() {
        use Registered::{No, Undecided, Yes};
        for (found, registered, published) in [
            (0, None, ReaderCount::Known(0)),
            (0, Some(Yes), ReaderCount::Known(0)),
            (0, Some(No), ReaderCount::Known(0)),
            (0, Some(Undecided(5)), ReaderCount::Known(0)),
            (1, None, ReaderCount::Known(1)),
            (3, Some(Yes), ReaderCount::Known(3)),
            (1, Some(No), ReaderCount::Unknown),
            (2, Some(Undecided(5)), ReaderCount::Unknown),
        ] {
            assert_eq!(
                publishable(found, registered),
                published,
                "{found} {registered:?}"
            );
        }
    }

    #[test]
    fn an_answer_is_fresh_for_less_than_a_claimed_scan_interval() {
        for (answered, now, fresh) in [
            (0, 0, true),
            (0, 874, true),
            (0, 875, false),
            (1000, 1874, true),
            (1000, 1875, false),
            (5000, 10, true),
        ] {
            assert_eq!(
                answer_fresh(at(answered), at(now)),
                fresh,
                "{answered} {now}"
            );
        }
    }

    #[test]
    fn only_a_process_at_medium_or_above_not_impersonating_is_admitted() {
        for (rid, impersonating, admitted) in [
            (0x1000, false, false),
            (0x1FFF, false, false),
            (0x2000, false, true),
            (0x2100, false, true),
            (0x3000, false, true),
            (0x4000, false, true),
            (0x2000, true, false),
            (0x3000, true, false),
            (0x1000, true, false),
        ] {
            assert_eq!(
                admit(rid, impersonating),
                admitted,
                "{rid:#x} {impersonating}"
            );
        }
    }

    #[test]
    fn admit_read_refuses_below_medium_impersonating_or_unreadable() {
        for (rid, impersonating, admitted) in [
            (Some(MEDIUM_RID), Some(false), true),
            (Some(0x3000), Some(false), true),
            (Some(0x1000), Some(false), false),
            (Some(MEDIUM_RID), Some(true), false),
            (None, Some(false), false),
            (Some(MEDIUM_RID), None, false),
            (None, None, false),
        ] {
            assert_eq!(
                admit_read(rid, impersonating),
                admitted,
                "{rid:?} {impersonating:?}"
            );
        }
    }
}
