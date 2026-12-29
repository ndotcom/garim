// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows reopen policy of the capture process (ADR-0032): the
//! in-process backend's rules (`reopen.rs`: `reopening`, `reopen_acts`,
//! `rank`, `WARM_UP`), used as they are, as data under the host's lock.
//!
//! Three things differ from the in-process reopen, each on purpose: the
//! warm-up counts from the new child's `Opened`, not from a first sample
//! request; an old child that does not exit holds requests only until it
//! does (`withdrawn`), not for good; and a request is judged as it
//! arrives, so one that is declined never makes `reopening` true, not even
//! for the moment the owner thread took to reach it.
//!
//! The timeout hook runs on a consumer's thread and touches only the
//! atomics shared with it: the listed flag, the stored loss (the first
//! kind since the last act: callback.rs's `Lost`, one session per act),
//! the wish for a listing check and the time of the last wish.

use std::sync::atomic::Ordering::{Relaxed, SeqCst};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, OnceLock};

use garim_core::{CaptureErrorKind, CaptureTime, StageError};

use super::super::callback::{ASK_INTERVAL_MS, Lost};
use super::super::reopen::{Acted, rank, reopen_acts, reopening};
use crate::capture::{Device, DeviceId, ReopenCause, WhenGone};
use crate::handoff::{Counts, TimeoutHook};
use crate::process::policy::{Answer, Asked, DeviceRule, LookUp, ReopenPolicy};
use crate::process::records::ChildState;
use crate::process::seams::Clock;

/// One camera's reopen policy on Windows.
pub(crate) struct WindowsPolicy {
    /// The publisher's counts, filled by `attach`; shared with the hook,
    /// which is made before them.
    counts: Arc<OnceLock<Counts>>,
    /// The device the next child opens.
    id: DeviceId,
    when_gone: WhenGone,
    /// The strongest cause asked and not yet answered ([`rank`]); 0: none.
    asked: u8,
    /// An `Act` not yet answered.
    under_way: bool,
    /// The last reopen that opened: its baseline counts and its `Opened`.
    acted: Option<Acted>,
    /// The camera is closing.
    ended: bool,
    /// An old child did not exit: requests wait for `withdrawn`.
    hold: bool,
    listed: Arc<AtomicBool>,
    lost: Arc<Lost>,
    check_wanted: Arc<AtomicBool>,
    last_ask_ms: Arc<AtomicU64>,
}

impl WindowsPolicy {
    /// The policy of an open of `device` under `when_gone`.
    pub(crate) fn new(device: &DeviceId, when_gone: WhenGone) -> WindowsPolicy {
        WindowsPolicy {
            counts: Arc::default(),
            id: device.clone(),
            when_gone,
            asked: 0,
            under_way: false,
            acted: None,
            ended: false,
            hold: false,
            listed: Arc::new(AtomicBool::new(true)),
            lost: Arc::default(),
            check_wanted: Arc::default(),
            last_ask_ms: Arc::default(),
        }
    }

    /// `(published, failed)`, zero before `attach`.
    fn counts_now(&self) -> (u64, u64) {
        self.counts.get().map_or((0, 0), Counts::now)
    }

    /// The in-process rule of whether a reopen is under way at `now`.
    fn under_way_at(&self, requested: bool, now: CaptureTime) -> bool {
        let (published, failed) = self.counts_now();
        reopening(requested, self.acted, published, failed, now)
    }
}

impl ReopenPolicy for WindowsPolicy {
    fn attach(&mut self, counts: Counts) {
        let _ = self.counts.set(counts);
    }

    fn request(&mut self, cause: ReopenCause, now: CaptureTime) -> Asked {
        if self.ended || self.hold {
            return Asked::Nothing;
        }
        self.asked = self.asked.max(rank(cause));
        if self.under_way {
            return Asked::Join;
        }
        let delivering = self.counts.get().is_some_and(Counts::delivering);
        let gone = !self.listed.load(SeqCst);
        let warming = self.under_way_at(false, now);
        if !reopen_acts(delivering, gone, warming) {
            self.asked = 0;
            return Asked::Nothing;
        }
        self.under_way = true;
        Asked::Act
    }

    fn state(&mut self, _what: ChildState, _now: CaptureTime) -> Asked {
        // The Windows camera reports no states.
        Asked::Nothing
    }

    fn wants_reopen(&self) -> bool {
        self.under_way && !self.ended
    }

    fn device_rule(&mut self) -> DeviceRule {
        let user = self.asked == rank(ReopenCause::User);
        let look_up = if self.when_gone == WhenGone::OpenDefault && user {
            LookUp::TheDeviceOrFirstListed
        } else {
            LookUp::TheDevice
        };
        DeviceRule {
            device: self.id.clone(),
            look_up,
        }
    }

    fn reopened(&mut self, device: &DeviceId, now: CaptureTime) {
        let (published, failed) = self.counts_now();
        self.id = device.clone();
        self.listed.store(true, SeqCst);
        self.acted = Some(Acted {
            published,
            failed,
            began: now,
        });
    }

    fn answered(&mut self, answer: Answer, _now: CaptureTime) {
        self.under_way = false;
        self.asked = 0;
        match answer {
            Answer::OldChildNotEnded => self.hold = true,
            Answer::NoDevice => self.listed.store(false, SeqCst),
            Answer::Opened
            | Answer::Failed
            | Answer::ChildEnded
            | Answer::ListingFailed
            | Answer::StartFailed => {}
        }
    }

    fn withdrawn(&mut self, _now: CaptureTime) {
        self.hold = false;
    }

    fn acted(&mut self, _now: CaptureTime) {
        self.lost.advance();
    }

    fn lost(&mut self, kind: CaptureErrorKind, _now: CaptureTime) {
        self.lost.set(self.lost.current(), kind);
    }

    fn timeout_hook(&mut self, clock: Clock) -> TimeoutHook {
        let (counts, listed, lost) = (
            Arc::clone(&self.counts),
            Arc::clone(&self.listed),
            Arc::clone(&self.lost),
        );
        let (check_wanted, last_ask) = (
            Arc::clone(&self.check_wanted),
            Arc::clone(&self.last_ask_ms),
        );
        Arc::new(move || {
            if let Some(counts) = counts.get() {
                counts.mark_not_delivering();
            }
            if !listed.load(SeqCst) {
                return Some(StageError::capture(CaptureErrorKind::NotFound));
            }
            let now = u64::try_from(clock().as_duration().as_millis())
                .unwrap_or(u64::MAX)
                .max(1);
            let last = last_ask.load(Relaxed);
            let due = last == 0 || now.saturating_sub(last) >= ASK_INTERVAL_MS;
            if due
                && last_ask
                    .compare_exchange(last, now, Relaxed, Relaxed)
                    .is_ok()
            {
                check_wanted.store(true, SeqCst);
            }
            lost.get().map(StageError::capture)
        })
    }

    fn wants_listing_check(&self, _now: CaptureTime) -> bool {
        self.check_wanted.swap(false, SeqCst)
    }

    fn listing_checked(&mut self, listed: &Result<Vec<Device>, StageError>, _now: CaptureTime) {
        if let Ok(listed) = listed {
            let found = listed.iter().any(|device| device.id == self.id);
            self.listed.store(found, SeqCst);
        }
    }

    fn known_gone(&self) -> bool {
        !self.listed.load(SeqCst)
    }

    fn reopening(&self, now: CaptureTime) -> bool {
        !self.ended && !self.hold && self.under_way_at(self.under_way || self.asked != 0, now)
    }

    fn closing(&mut self) {
        self.ended = true;
    }
}
