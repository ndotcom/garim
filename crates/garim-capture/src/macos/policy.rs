// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS reopen policy of the capture process (ADR-0032): the
//! in-process backend's rules (`reopen.rs`: `reopen_acts`, `reopening`,
//! `rank`, `WARM_UP`), used as they are, as data under the host's lock.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the host's side, unused until the product's capture starts children (ADR-0032)"
    )
)]

use std::sync::atomic::Ordering::{Relaxed, SeqCst};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, OnceLock};

use garim_core::{CaptureErrorKind, CaptureTime, StageError};

use super::reopen::{Acted, rank, reopen_acts, reopening};
use super::session::QUERY_INTERVAL_MS;
use crate::capture::{Device, DeviceId, ReopenCause, WhenGone};
use crate::handoff::{Counts, TimeoutHook};
use crate::process::policy::{Answer, Asked, DeviceRule, LookUp, ReopenPolicy};
use crate::process::records::ChildState;
use crate::process::seams::Clock;

/// One camera's reopen policy on macOS.
pub(crate) struct MacPolicy {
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
    /// The published count when an interruption began; `None`: not
    /// interrupted.
    interrupted_at: Option<u64>,
    /// The device is known to be gone; shared with the hook.
    gone: Arc<AtomicBool>,
    check_wanted: Arc<AtomicBool>,
    last_ask_ms: Arc<AtomicU64>,
}

impl MacPolicy {
    /// The policy of an open of `device` under `when_gone`.
    pub(crate) fn new(device: &DeviceId, when_gone: WhenGone) -> MacPolicy {
        MacPolicy {
            counts: Arc::default(),
            id: device.clone(),
            when_gone,
            asked: 0,
            under_way: false,
            acted: None,
            ended: false,
            hold: false,
            interrupted_at: None,
            gone: Arc::default(),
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

    /// An interruption began and no frame was published since.
    fn interrupted(&self) -> bool {
        let (published, _) = self.counts_now();
        self.interrupted_at.is_some_and(|at| published <= at)
    }
}

impl ReopenPolicy for MacPolicy {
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
        // `interrupted` before `delivering`, as the in-process pass reads
        // them: a frame landing between the two reads shows as delivering.
        let interrupted = self.interrupted();
        let delivering = self.counts.get().is_some_and(Counts::delivering);
        let gone = self.gone.load(SeqCst);
        let warming = self.under_way_at(false, now);
        if !reopen_acts(cause, delivering, interrupted, gone, warming) {
            self.asked = 0;
            return Asked::Nothing;
        }
        self.under_way = true;
        Asked::Act
    }

    fn state(&mut self, what: ChildState, _now: CaptureTime) -> Asked {
        match what {
            // The reader took the ring's frames before this call, so the
            // count includes every frame older than the interruption.
            ChildState::InterruptedBegan => self.interrupted_at = Some(self.counts_now().0),
            ChildState::InterruptedEnded => self.interrupted_at = None,
            ChildState::DeliveringStalled | ChildState::Disconnected | ChildState::RuntimeError => {
            }
        }
        Asked::Nothing
    }

    fn wants_reopen(&self) -> bool {
        self.under_way && !self.ended
    }

    fn device_rule(&mut self) -> DeviceRule {
        let user = self.asked == rank(ReopenCause::User);
        let look_up = if self.when_gone == WhenGone::OpenDefault && user {
            LookUp::TheDeviceOrDefault
        } else {
            LookUp::TheDevice
        };
        DeviceRule {
            device: self.id.clone(),
            look_up,
        }
    }

    /// Leaves the interruption alone: a new child reports one of its start
    /// before its `Opened`, and `acted` cleared the old child's already.
    fn reopened(&mut self, device: &DeviceId, now: CaptureTime) {
        let (published, failed) = self.counts_now();
        self.id = device.clone();
        self.gone.store(false, SeqCst);
        self.acted = Some(Acted {
            published,
            failed,
            began: now,
        });
    }

    /// Every answer but `Opened` leaves no child, so no frame can end a
    /// remembered interruption; left set, it would decline every later
    /// device or permission request.
    fn answered(&mut self, answer: Answer, _now: CaptureTime) {
        self.under_way = false;
        self.asked = 0;
        if answer != Answer::Opened {
            self.interrupted_at = None;
        }
        match answer {
            Answer::OldChildNotEnded => self.hold = true,
            Answer::NoDevice => self.gone.store(true, SeqCst),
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
        self.interrupted_at = None;
    }

    /// No kind is stored: after a loss other than `NotFound` a silent
    /// receiver gets plain timeouts, as in process.
    fn lost(&mut self, kind: CaptureErrorKind, _now: CaptureTime) {
        self.interrupted_at = None;
        if kind == CaptureErrorKind::NotFound {
            self.gone.store(true, SeqCst);
        }
    }

    fn timeout_hook(&mut self, clock: Clock) -> TimeoutHook {
        let (counts, gone) = (Arc::clone(&self.counts), Arc::clone(&self.gone));
        let (check_wanted, last_ask) = (
            Arc::clone(&self.check_wanted),
            Arc::clone(&self.last_ask_ms),
        );
        Arc::new(move || {
            if let Some(counts) = counts.get() {
                counts.mark_not_delivering();
            }
            if gone.load(SeqCst) {
                return Some(StageError::capture(CaptureErrorKind::NotFound));
            }
            let now = u64::try_from(clock().as_duration().as_millis())
                .unwrap_or(u64::MAX)
                .max(1);
            let last = last_ask.load(Relaxed);
            let due = last == 0 || now.saturating_sub(last) >= QUERY_INTERVAL_MS;
            if due
                && last_ask
                    .compare_exchange(last, now, Relaxed, Relaxed)
                    .is_ok()
            {
                check_wanted.store(true, SeqCst);
            }
            None
        })
    }

    fn wants_listing_check(&self, _now: CaptureTime) -> bool {
        self.check_wanted.swap(false, SeqCst)
    }

    fn listing_checked(&mut self, listed: &Result<Vec<Device>, StageError>, _now: CaptureTime) {
        if let Ok(listed) = listed {
            let found = listed.iter().any(|device| device.id == self.id);
            self.gone.store(!found, SeqCst);
        }
    }

    fn known_gone(&self) -> bool {
        self.gone.load(SeqCst)
    }

    fn reopening(&self, now: CaptureTime) -> bool {
        !self.ended && !self.hold && self.under_way_at(self.under_way || self.asked != 0, now)
    }

    fn closing(&mut self) {
        self.ended = true;
    }
}
