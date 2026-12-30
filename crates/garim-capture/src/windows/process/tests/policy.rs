// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows reopen policy, one test per branch of the in-process
//! backend's reopen (`reopen.rs`, `owner.rs`, `callback.rs`) against what
//! the policy does with a child (ADR-0032). Each test drives the policy
//! the way the host does, with a real publisher's counts and a clock the
//! test moves.

use std::num::NonZeroU8;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use garim_core::{CaptureErrorKind, CaptureTime, FrameSize, StageError};

use super::super::policy::WindowsPolicy;
use crate::capture::{Device, DeviceId, ReopenCause, WhenGone};
use crate::convert::Layout;
use crate::fake::FakePicture;
use crate::handoff::{Counts, FrameReceiver, Publisher, TimeoutHook, hand_off};
use crate::process::policy::{Answer, Asked, LookUp, ReopenPolicy};
use crate::process::records::ChildState;

fn size() -> FrameSize {
    FrameSize::new(64, 48).unwrap()
}

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

fn id() -> DeviceId {
    DeviceId(String::from("camera-a"))
}

fn device(name: &str) -> Device {
    Device {
        id: DeviceId(name.to_owned()),
        name: name.to_owned(),
    }
}

/// A policy attached to a real publisher, its hook on a hand-moved clock.
struct Rig {
    policy: WindowsPolicy,
    publisher: Publisher,
    _receivers: Vec<FrameReceiver>,
    clock: Arc<AtomicU64>,
    hook: TimeoutHook,
}

fn rig(when_gone: WhenGone) -> Rig {
    let mut policy = WindowsPolicy::new(&id(), when_gone);
    let clock = Arc::new(AtomicU64::new(1));
    let read = Arc::clone(&clock);
    let hook = policy.timeout_hook(Arc::new(move || at(read.load(Ordering::SeqCst))));
    let (publisher, receivers) = hand_off(size(), NonZeroU8::MIN, None).unwrap();
    policy.attach(Counts::of(&publisher));
    Rig {
        policy,
        publisher,
        _receivers: receivers,
        clock,
        hook,
    }
}

impl Rig {
    fn now(&self) -> CaptureTime {
        at(self.clock.load(Ordering::SeqCst))
    }

    fn advance(&self, millis: u64) {
        self.clock.fetch_add(millis, Ordering::SeqCst);
    }

    /// A frame reaches the receivers: the stream is delivering.
    fn deliver(&mut self) {
        let picture = FakePicture::marker(Layout::Bgra, size());
        let now = self.now();
        self.publisher.publish(&picture.picture(), now);
    }

    /// A receiver's wait went silent: the hook's answer.
    fn silent(&self) -> Option<CaptureErrorKind> {
        (self.hook)().map(|error| match error.stage {
            garim_core::Stage::Capture(kind) => kind,
            _ => CaptureErrorKind::Other,
        })
    }

    fn request(&mut self, cause: ReopenCause) -> Asked {
        let now = self.now();
        self.policy.request(cause, now)
    }

    fn answer(&mut self, answer: Answer) {
        let now = self.now();
        self.policy.answered(answer, now);
    }

    /// A request that acts, from a stream that is not delivering.
    fn act(&mut self) {
        assert_eq!(self.request(ReopenCause::User), Asked::Act);
        let now = self.now();
        self.publisher
            .fail(StageError::capture(CaptureErrorKind::Timeout));
        self.policy.acted(now);
    }

    fn reopening(&self) -> bool {
        self.policy.reopening(self.now())
    }
}

#[test]
fn row_01_a_request_while_held_does_nothing() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.answer(Answer::OldChildNotEnded);
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
    assert!(!rig.policy.wants_reopen());
}

#[test]
fn row_02_a_request_while_one_is_under_way_joins_it() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert_eq!(rig.request(ReopenCause::Permission), Asked::Act);
    assert_eq!(rig.request(ReopenCause::Device), Asked::Join);
    assert_eq!(rig.request(ReopenCause::Permission), Asked::Join);
    // The merged cause is the strongest asked: a device's.
    assert_eq!(rig.policy.device_rule().look_up, LookUp::TheDevice);
}

#[test]
fn row_03_a_declined_user_request_leaves_no_cause_for_a_later_device_request() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.deliver();
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
    // The receivers fall silent: no longer delivering.
    let _ = rig.silent();
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
    // The declined user's cause was not kept: a device's alone looks up.
    assert_eq!(rig.policy.device_rule().look_up, LookUp::TheDevice);
}

#[test]
fn row_04_a_request_after_the_close_is_asked_does_nothing() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.policy.closing();
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
    assert!(!rig.policy.wants_reopen());
}

#[test]
fn row_05_a_request_while_frames_arrive_does_nothing() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.deliver();
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
    assert!(!rig.policy.wants_reopen());
    assert!(!rig.reopening());
}

#[test]
fn row_06_an_acting_request_is_under_way_until_answered() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
    assert!(rig.policy.wants_reopen());
    assert!(rig.reopening());
    rig.answer(Answer::Opened);
    assert!(!rig.policy.wants_reopen());
}

#[test]
fn row_07_the_act_clears_the_stored_loss() {
    let mut rig = rig(WhenGone::OpenDefault);
    let now = rig.now();
    rig.policy.lost(CaptureErrorKind::Busy, now);
    assert_eq!(rig.silent(), Some(CaptureErrorKind::Busy));
    rig.act();
    assert_eq!(rig.silent(), None);
}

#[test]
fn row_08_an_old_child_not_ended_holds_until_withdrawn() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.answer(Answer::OldChildNotEnded);
    assert!(!rig.policy.wants_reopen());
    assert!(!rig.reopening());
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
    let now = rig.now();
    rig.policy.withdrawn(now);
    // Not for good: the next request is judged again.
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
}

#[test]
fn row_09_the_close_ends_a_reopen_under_way() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
    rig.policy.closing();
    assert!(!rig.policy.wants_reopen());
    assert!(!rig.reopening());
}

#[test]
fn row_10_a_failed_listing_leaves_the_device_listed() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.answer(Answer::ListingFailed);
    assert!(!rig.policy.known_gone());
    assert!(!rig.policy.wants_reopen());
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
}

#[test]
fn row_11_a_merged_user_request_opens_the_first_listed() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
    assert_eq!(rig.request(ReopenCause::User), Asked::Join);
    let rule = rig.policy.device_rule();
    assert_eq!(rule.device, id());
    assert_eq!(rule.look_up, LookUp::TheDeviceOrFirstListed);
    // Under `NotFound` no other camera, whatever the cause.
    let mut strict = self::rig(WhenGone::NotFound);
    assert_eq!(strict.request(ReopenCause::User), Asked::Act);
    assert_eq!(strict.policy.device_rule().look_up, LookUp::TheDevice);
}

#[test]
fn row_12_no_device_found_makes_the_device_gone() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    let now = rig.now();
    rig.policy.lost(CaptureErrorKind::NotFound, now);
    rig.answer(Answer::NoDevice);
    assert!(rig.policy.known_gone());
    assert!(!rig.policy.wants_reopen());
    assert_eq!(rig.silent(), Some(CaptureErrorKind::NotFound));
}

#[test]
fn row_13_a_failed_start_leaves_the_warm_up_as_it_was() {
    for answer in [Answer::Failed, Answer::ChildEnded, Answer::StartFailed] {
        let mut rig = rig(WhenGone::OpenDefault);
        rig.act();
        rig.answer(answer);
        assert!(!rig.reopening(), "{answer:?}");
        assert_eq!(rig.request(ReopenCause::User), Asked::Act, "{answer:?}");
    }
}

#[test]
fn row_14_the_warm_up_counts_from_opened() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.advance(500);
    let opened = rig.now();
    rig.policy
        .reopened(&DeviceId(String::from("camera-b")), opened);
    rig.answer(Answer::Opened);
    assert_eq!(rig.policy.device_rule().device.0, "camera-b");
    rig.advance(3_999);
    assert!(rig.reopening());
    // Inside the warm-up a request does nothing while the device is listed.
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
    rig.advance(1);
    assert!(!rig.reopening());
    // A frame answers the warm-up before its end, too.
    let mut fresh = self::rig(WhenGone::OpenDefault);
    fresh.act();
    let opened = fresh.now();
    fresh.policy.reopened(&id(), opened);
    fresh.answer(Answer::Opened);
    fresh.deliver();
    assert!(!fresh.reopening());
}

#[test]
fn row_14_a_request_inside_the_warm_up_acts_once_the_device_is_gone() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    let opened = rig.now();
    rig.policy.reopened(&id(), opened);
    rig.answer(Answer::Opened);
    let now = rig.now();
    rig.policy
        .listing_checked(&Ok(vec![device("camera-z")]), now);
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
}

#[test]
fn row_15_a_first_open_has_no_warm_up() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert!(!rig.reopening());
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
}

#[test]
fn row_16_reopening_is_false_after_the_close_or_while_held() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
    rig.policy.closing();
    assert!(!rig.reopening());
    let mut held = self::rig(WhenGone::OpenDefault);
    held.act();
    held.answer(Answer::OldChildNotEnded);
    assert!(!held.reopening());
}

#[test]
fn row_17_every_silent_call_marks_the_stream_not_delivering() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.deliver();
    let _ = rig.silent();
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
}

#[test]
fn row_18_the_hook_says_not_found_while_the_device_is_not_listed() {
    let mut rig = rig(WhenGone::OpenDefault);
    let now = rig.now();
    rig.policy
        .listing_checked(&Ok(vec![device("camera-z")]), now);
    assert!(rig.policy.known_gone());
    assert_eq!(rig.silent(), Some(CaptureErrorKind::NotFound));
}

#[test]
fn row_19_the_hook_wants_a_listing_check_at_most_once_a_second() {
    let rig = rig(WhenGone::OpenDefault);
    let _ = rig.silent();
    assert!(rig.policy.wants_listing_check(rig.now()));
    assert!(!rig.policy.wants_listing_check(rig.now()));
    let _ = rig.silent();
    assert!(!rig.policy.wants_listing_check(rig.now()));
    rig.advance(999);
    let _ = rig.silent();
    assert!(!rig.policy.wants_listing_check(rig.now()));
    rig.advance(1);
    let _ = rig.silent();
    assert!(rig.policy.wants_listing_check(rig.now()));
}

#[test]
fn row_20_a_listing_check_sets_listed_and_a_failed_one_changes_nothing() {
    let mut rig = rig(WhenGone::OpenDefault);
    let now = rig.now();
    rig.policy.listing_checked(&Ok(vec![]), now);
    assert!(rig.policy.known_gone());
    let failed = Err(StageError::capture(CaptureErrorKind::Other));
    rig.policy.listing_checked(&failed, now);
    assert!(rig.policy.known_gone());
    rig.policy
        .listing_checked(&Ok(vec![device("camera-z"), device("camera-a")]), now);
    assert!(!rig.policy.known_gone());
}

#[test]
fn row_21_the_hook_keeps_the_first_loss_until_the_next_act() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert_eq!(rig.silent(), None);
    let now = rig.now();
    rig.policy.lost(CaptureErrorKind::Busy, now);
    rig.policy.lost(CaptureErrorKind::Other, now);
    assert_eq!(rig.silent(), Some(CaptureErrorKind::Busy));
    rig.act();
    assert_eq!(rig.silent(), None);
    let now = rig.now();
    rig.policy.lost(CaptureErrorKind::Other, now);
    assert_eq!(rig.silent(), Some(CaptureErrorKind::Other));
}

#[test]
fn row_22_a_childs_end_is_not_for_good() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.answer(Answer::ChildEnded);
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
}

#[test]
fn row_23_a_childs_not_found_does_not_make_the_device_gone() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    let now = rig.now();
    rig.policy.lost(CaptureErrorKind::NotFound, now);
    rig.answer(Answer::Failed);
    assert!(!rig.policy.known_gone());
}

#[test]
fn row_24_a_refused_first_request_is_told_as_other() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    let now = rig.now();
    rig.policy.lost(CaptureErrorKind::Other, now);
    rig.answer(Answer::Failed);
    assert_eq!(rig.silent(), Some(CaptureErrorKind::Other));
}

#[test]
fn row_25_a_declined_request_never_makes_reopening_true() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.deliver();
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
    assert!(!rig.reopening());
}

#[test]
fn row_26_a_request_is_judged_on_the_counts_at_the_call() {
    let mut rig = rig(WhenGone::OpenDefault);
    let _ = rig.silent();
    // A frame published just before the request decides it.
    rig.deliver();
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
}

#[test]
fn a_state_from_the_child_does_nothing() {
    let mut rig = rig(WhenGone::OpenDefault);
    let now = rig.now();
    assert_eq!(
        rig.policy.state(ChildState::Disconnected, now),
        Asked::Nothing
    );
    assert!(!rig.policy.wants_reopen());
}

/// The kinds a child can report: every kind the records' failure table
/// decodes to (`process/records.rs`, `FAILURE_CODES`; a code outside it
/// reads as `Other`).
const CHILD_KINDS: [CaptureErrorKind; 7] = [
    CaptureErrorKind::Permission,
    CaptureErrorKind::NoCamera,
    CaptureErrorKind::NotFound,
    CaptureErrorKind::Busy,
    CaptureErrorKind::FormatNotOffered,
    CaptureErrorKind::Timeout,
    CaptureErrorKind::Other,
];

#[test]
fn the_windows_policy_never_gives_process_not_started() {
    // `ProcessNotStarted` is the open's answer alone (ADR-0032): after the
    // open, a reopen whose child could not be started publishes a camera's
    // words. So the hook gives exactly what the policy stores, and none of
    // the values below is `ProcessNotStarted`. `when_gone` changes none of
    // them: it is read only by the device rule.
    for when_gone in [WhenGone::NotFound, WhenGone::OpenDefault] {
        for kind in CHILD_KINDS {
            let mut rig = rig(when_gone);
            let now = rig.now();
            rig.policy.lost(kind, now);
            assert_eq!(rig.silent(), Some(kind), "{kind:?}, {when_gone:?}");
        }
        for answer in [
            Answer::StartFailed,
            Answer::OldChildNotEnded,
            Answer::ChildEnded,
        ] {
            // The act begins a new session with nothing stored, and none of
            // these answers stores a kind or marks the device not listed.
            let mut rig = rig(when_gone);
            rig.act();
            rig.answer(answer);
            assert_eq!(rig.silent(), None, "{answer:?}, {when_gone:?}");
            rig.advance(10_000);
            assert_eq!(rig.silent(), None, "{answer:?}, {when_gone:?}, 10 s on");
        }
    }
}
