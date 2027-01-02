// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS reopen policy of the capture process (ADR-0032): each rule of
//! the in-process reopen (`reopen.rs`, `session.rs`'s silence check, the
//! interruption of `delegate.rs`) against what the policy does with a
//! child. Each test drives the policy the way the host does, with a real
//! publisher's counts and a clock the test moves.

use std::num::NonZeroU8;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use garim_core::{CaptureErrorKind, CaptureTime, FrameSize, StageError};

use crate::capture::{Device, DeviceId, ReopenCause, WhenGone};
use crate::convert::Layout;
use crate::fake::FakePicture;
use crate::handoff::{Counts, FrameReceiver, Publisher, TimeoutHook, hand_off};
use crate::macos::policy::MacPolicy;
use crate::macos::reopen::WARM_UP;
use crate::macos::session::QUERY_INTERVAL_MS;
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

fn warm_up_ms() -> u64 {
    u64::try_from(WARM_UP.as_millis()).unwrap()
}

/// A policy attached to a real publisher, its hook on a hand-moved clock.
struct Rig {
    policy: MacPolicy,
    publisher: Publisher,
    _receivers: Vec<FrameReceiver>,
    clock: Arc<AtomicU64>,
    hook: TimeoutHook,
}

fn rig(when_gone: WhenGone) -> Rig {
    let mut policy = MacPolicy::new(&id(), when_gone);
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

    fn state(&mut self, what: ChildState) -> Asked {
        let now = self.now();
        self.policy.state(what, now)
    }

    fn answer(&mut self, answer: Answer) {
        let now = self.now();
        self.policy.answered(answer, now);
    }

    fn lost(&mut self, kind: CaptureErrorKind) {
        let now = self.now();
        self.policy.lost(kind, now);
    }

    fn listing(&mut self, listed: &[&str]) {
        let now = self.now();
        let listed = Ok(listed.iter().map(|name| device(name)).collect());
        self.policy.listing_checked(&listed, now);
    }

    /// A request for `cause` that acts, with the reader's act after it:
    /// the timeout to the receivers, then `acted`.
    fn act_for(&mut self, cause: ReopenCause) {
        assert_eq!(self.request(cause), Asked::Act);
        let now = self.now();
        self.publisher
            .fail(StageError::capture(CaptureErrorKind::Timeout));
        self.policy.acted(now);
    }

    fn act(&mut self) {
        self.act_for(ReopenCause::User);
    }

    /// The new child said `Opened` on `device`: `reopened`, then the answer.
    fn opened_on(&mut self, device: &DeviceId) {
        let now = self.now();
        self.policy.reopened(device, now);
        self.answer(Answer::Opened);
    }

    fn reopening(&self) -> bool {
        self.policy.reopening(self.now())
    }
}

// --- requests ----------------------------------------------------------------

#[test]
fn a_request_while_frames_arrive_does_nothing() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.deliver();
    for cause in [
        ReopenCause::User,
        ReopenCause::Device,
        ReopenCause::Permission,
    ] {
        assert_eq!(rig.request(cause), Asked::Nothing, "{cause:?}");
    }
    assert!(!rig.policy.wants_reopen());
    assert!(!rig.reopening());
}

#[test]
fn a_request_after_silence_acts() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.deliver();
    let _ = rig.silent();
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
    assert!(rig.policy.wants_reopen());
    assert!(rig.reopening());
    // Under way until answered.
    rig.answer(Answer::Failed);
    assert!(!rig.policy.wants_reopen());
}

#[test]
fn a_second_request_while_one_is_under_way_joins() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert_eq!(rig.request(ReopenCause::Permission), Asked::Act);
    assert_eq!(rig.request(ReopenCause::Device), Asked::Join);
    assert_eq!(rig.request(ReopenCause::Permission), Asked::Join);
    // The merged cause is the strongest asked: a device's.
    assert_eq!(rig.policy.device_rule().look_up, LookUp::TheDevice);
    assert!(rig.policy.wants_reopen());
}

#[test]
fn a_request_after_closing_does_nothing() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.policy.closing();
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
    assert!(!rig.policy.wants_reopen());
    // The close also ends a reopen under way.
    let mut under_way = self::rig(WhenGone::OpenDefault);
    assert_eq!(under_way.request(ReopenCause::User), Asked::Act);
    under_way.policy.closing();
    assert!(!under_way.policy.wants_reopen());
    assert!(!under_way.reopening());
}

#[test]
fn a_request_while_an_old_child_is_held_does_nothing_until_withdrawn() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.answer(Answer::OldChildNotEnded);
    assert!(!rig.policy.wants_reopen());
    assert!(!rig.reopening());
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
    let now = rig.now();
    rig.policy.withdrawn(now);
    // The request made while held was dropped, not kept.
    assert!(!rig.policy.wants_reopen());
    assert!(!rig.reopening());
    // Not for good: the next request is judged again.
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
}

#[test]
fn a_declined_request_leaves_nothing_asked() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.deliver();
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
    assert!(!rig.reopening());
    let _ = rig.silent();
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
    // The declined user's cause was not kept: a device's alone looks up.
    assert_eq!(rig.policy.device_rule().look_up, LookUp::TheDevice);
}

#[test]
fn a_request_is_judged_on_the_counts_at_the_call() {
    let mut rig = rig(WhenGone::OpenDefault);
    let _ = rig.silent();
    // A frame published just before the request decides it.
    rig.deliver();
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
}

// --- the interruption --------------------------------------------------------

#[test]
fn an_interruption_reported_before_opened_survives_the_reopen() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    // The new child reports an interruption of its start before `Opened`.
    assert_eq!(rig.state(ChildState::InterruptedBegan), Asked::Nothing);
    rig.opened_on(&id());
    // Past the warm-up, so that only the interruption declines.
    rig.advance(warm_up_ms());
    assert!(!rig.reopening());
    assert_eq!(rig.request(ReopenCause::Device), Asked::Nothing);
    assert_eq!(rig.request(ReopenCause::Permission), Asked::Nothing);
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
}

#[test]
fn a_loss_during_an_interruption_ends_it() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.state(ChildState::InterruptedBegan);
    assert_eq!(rig.request(ReopenCause::Permission), Asked::Nothing);
    rig.lost(CaptureErrorKind::Busy);
    assert_eq!(rig.request(ReopenCause::Permission), Asked::Act);
}

#[test]
fn an_interruption_reported_before_a_start_that_failed_does_not_stand() {
    for answer in [Answer::ChildEnded, Answer::StartFailed] {
        for cause in [ReopenCause::Permission, ReopenCause::Device] {
            let mut rig = rig(WhenGone::OpenDefault);
            rig.act_for(ReopenCause::Device);
            rig.state(ChildState::InterruptedBegan);
            rig.answer(answer);
            assert_eq!(rig.request(cause), Asked::Act, "{answer:?} {cause:?}");
        }
    }
}

#[test]
fn an_interruption_before_any_other_answer_but_opened_does_not_stand() {
    let answers = [
        Answer::Failed,
        Answer::ListingFailed,
        Answer::NoDevice,
        Answer::OldChildNotEnded,
    ];
    for answer in answers {
        for cause in [ReopenCause::Permission, ReopenCause::Device] {
            let mut rig = rig(WhenGone::OpenDefault);
            rig.act_for(ReopenCause::Device);
            rig.state(ChildState::InterruptedBegan);
            rig.answer(answer);
            if answer == Answer::OldChildNotEnded {
                let now = rig.now();
                rig.policy.withdrawn(now);
            }
            assert_eq!(rig.request(cause), Asked::Act, "{answer:?} {cause:?}");
        }
    }
}

#[test]
fn a_second_interruption_notes_the_new_count() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.state(ChildState::InterruptedBegan);
    // A frame ends the first; the second begins after it.
    rig.deliver();
    rig.state(ChildState::InterruptedBegan);
    let _ = rig.silent();
    assert_eq!(rig.request(ReopenCause::Device), Asked::Nothing);
}

#[test]
fn a_permission_request_after_silence_acts() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.deliver();
    let _ = rig.silent();
    assert_eq!(rig.request(ReopenCause::Permission), Asked::Act);
}

#[test]
fn a_device_request_during_an_interruption_does_nothing() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.state(ChildState::InterruptedBegan);
    assert_eq!(rig.request(ReopenCause::Device), Asked::Nothing);
    assert_eq!(rig.request(ReopenCause::Permission), Asked::Nothing);
    assert!(!rig.policy.wants_reopen());
    assert!(!rig.reopening());
}

#[test]
fn a_users_request_during_an_interruption_acts() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.state(ChildState::InterruptedBegan);
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
}

#[test]
fn a_gone_device_acts_during_an_interruption() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.state(ChildState::InterruptedBegan);
    rig.listing(&[]);
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
}

#[test]
fn the_end_record_ends_an_interruption() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.state(ChildState::InterruptedBegan);
    assert_eq!(rig.state(ChildState::InterruptedEnded), Asked::Nothing);
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
}

#[test]
fn a_frame_since_ends_an_interruption_without_the_end_record() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.state(ChildState::InterruptedBegan);
    rig.deliver();
    let _ = rig.silent();
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
}

#[test]
fn a_frame_counted_before_the_interruption_does_not_end_it() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.deliver();
    // The reader took the ring's frame before handing on the state.
    rig.state(ChildState::InterruptedBegan);
    let _ = rig.silent();
    assert_eq!(rig.request(ReopenCause::Device), Asked::Nothing);
}

#[test]
fn a_reopen_that_acts_clears_the_interruption() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.state(ChildState::InterruptedBegan);
    rig.act();
    rig.opened_on(&id());
    rig.advance(warm_up_ms());
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
}

#[test]
fn a_reopened_child_is_not_interrupted() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.deliver();
    rig.state(ChildState::InterruptedBegan);
    let _ = rig.silent();
    rig.act();
    // The new child reports no state; it opens and stays silent.
    rig.opened_on(&DeviceId(String::from("camera-b")));
    rig.advance(warm_up_ms());
    assert_eq!(rig.request(ReopenCause::Permission), Asked::Act);
}

#[test]
fn other_states_change_nothing() {
    let others = [
        ChildState::DeliveringStalled,
        ChildState::Disconnected,
        ChildState::RuntimeError,
    ];
    for what in others {
        // They ask for nothing and interrupt nothing.
        let mut rig = rig(WhenGone::OpenDefault);
        assert_eq!(rig.state(what), Asked::Nothing, "{what:?}");
        assert!(!rig.policy.wants_reopen(), "{what:?}");
        assert!(!rig.policy.known_gone(), "{what:?}");
        assert_eq!(rig.request(ReopenCause::Device), Asked::Act, "{what:?}");
        // Nor do they end an interruption.
        let mut interrupted = self::rig(WhenGone::OpenDefault);
        interrupted.state(ChildState::InterruptedBegan);
        interrupted.state(what);
        assert_eq!(
            interrupted.request(ReopenCause::Device),
            Asked::Nothing,
            "{what:?}"
        );
    }
}

// --- the look-up -------------------------------------------------------------

#[test]
fn a_users_request_under_open_default_may_take_the_default_camera() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
    let rule = rig.policy.device_rule();
    assert_eq!(rule.device, id());
    assert_eq!(rule.look_up, LookUp::TheDeviceOrDefault);
}

#[test]
fn a_users_request_under_not_found_keeps_the_device() {
    let mut rig = rig(WhenGone::NotFound);
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
    let rule = rig.policy.device_rule();
    assert_eq!(rule.device, id());
    assert_eq!(rule.look_up, LookUp::TheDevice);
}

#[test]
fn a_device_request_keeps_the_device() {
    for cause in [ReopenCause::Device, ReopenCause::Permission] {
        let mut rig = rig(WhenGone::OpenDefault);
        assert_eq!(rig.request(cause), Asked::Act, "{cause:?}");
        let rule = rig.policy.device_rule();
        assert_eq!(rule.device, id(), "{cause:?}");
        assert_eq!(rule.look_up, LookUp::TheDevice, "{cause:?}");
    }
}

#[test]
fn a_user_request_that_joined_decides_the_rule_at_the_look_up() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
    assert_eq!(rig.policy.device_rule().look_up, LookUp::TheDevice);
    assert_eq!(rig.request(ReopenCause::User), Asked::Join);
    assert_eq!(rig.policy.device_rule().look_up, LookUp::TheDeviceOrDefault);
}

// --- the warm-up and `reopening` ---------------------------------------------

#[test]
fn inside_the_warm_up_a_request_does_nothing_unless_the_device_is_gone() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.opened_on(&id());
    rig.advance(warm_up_ms() - 1);
    for cause in [
        ReopenCause::User,
        ReopenCause::Device,
        ReopenCause::Permission,
    ] {
        assert_eq!(rig.request(cause), Asked::Nothing, "{cause:?}");
    }
    rig.listing(&["camera-z"]);
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
}

#[test]
fn after_the_warm_up_a_silent_reopened_child_is_reopened_again() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.opened_on(&id());
    rig.advance(warm_up_ms());
    assert!(!rig.reopening());
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
}

#[test]
fn a_frame_ends_the_warm_up() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.opened_on(&id());
    assert!(rig.reopening());
    rig.deliver();
    assert!(!rig.reopening());
    let _ = rig.silent();
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
    // An error the receivers took ends it too.
    let mut failed = self::rig(WhenGone::OpenDefault);
    failed.act();
    failed.opened_on(&id());
    failed
        .publisher
        .fail(StageError::capture(CaptureErrorKind::Other));
    assert!(!failed.reopening());
}

#[test]
fn the_warm_up_counts_from_opened() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.advance(500);
    rig.opened_on(&DeviceId(String::from("camera-b")));
    assert_eq!(rig.policy.device_rule().device.0, "camera-b");
    rig.advance(warm_up_ms() - 1);
    assert!(rig.reopening());
    rig.advance(1);
    assert!(!rig.reopening());
}

#[test]
fn a_first_open_has_no_warm_up() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert!(!rig.reopening());
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
}

#[test]
fn a_failed_start_leaves_the_warm_up_as_it_was() {
    for answer in [Answer::Failed, Answer::ChildEnded, Answer::StartFailed] {
        let mut rig = rig(WhenGone::OpenDefault);
        rig.act();
        rig.answer(answer);
        assert!(!rig.reopening(), "{answer:?}");
        assert_eq!(rig.request(ReopenCause::User), Asked::Act, "{answer:?}");
    }
}

#[test]
fn reopening_is_true_while_asked_or_warming_and_false_when_held_or_closed() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert!(!rig.reopening());
    rig.act();
    // Asked: under way, with no bound.
    rig.advance(warm_up_ms() * 10);
    assert!(rig.reopening());
    // Warming: opened, no frame and no error yet.
    rig.opened_on(&id());
    assert!(rig.reopening());
    rig.policy.closing();
    assert!(!rig.reopening());
    let mut held = self::rig(WhenGone::OpenDefault);
    held.act();
    held.answer(Answer::OldChildNotEnded);
    assert!(!held.reopening());
}

// --- gone --------------------------------------------------------------------

#[test]
fn a_lost_not_found_makes_the_hook_say_not_found() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.lost(CaptureErrorKind::NotFound);
    assert!(rig.policy.known_gone());
    assert_eq!(rig.silent(), Some(CaptureErrorKind::NotFound));
    // A reopen's child that says `NotFound` makes it gone as well.
    let mut reopened = self::rig(WhenGone::OpenDefault);
    reopened.act();
    reopened.lost(CaptureErrorKind::NotFound);
    reopened.answer(Answer::Failed);
    assert!(reopened.policy.known_gone());
    assert_eq!(reopened.silent(), Some(CaptureErrorKind::NotFound));
}

#[test]
fn no_device_at_the_look_up_makes_it_gone() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.answer(Answer::NoDevice);
    assert!(rig.policy.known_gone());
    assert!(!rig.policy.wants_reopen());
    assert_eq!(rig.silent(), Some(CaptureErrorKind::NotFound));
    // A request acts for a gone device; a child that opens clears it.
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
    rig.opened_on(&id());
    assert!(!rig.policy.known_gone());
    assert_eq!(rig.silent(), None);
}

#[test]
fn a_failed_look_up_listing_leaves_the_device_listed() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.act();
    rig.answer(Answer::ListingFailed);
    assert!(!rig.policy.known_gone());
    assert!(!rig.policy.wants_reopen());
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
}

#[test]
fn once_a_listing_missed_the_device_no_further_listing_is_asked() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert_eq!(rig.silent(), None);
    assert!(rig.policy.wants_listing_check(rig.now()));
    rig.listing(&["camera-z"]);
    rig.advance(QUERY_INTERVAL_MS * 3);
    assert_eq!(rig.silent(), Some(CaptureErrorKind::NotFound));
    assert!(!rig.policy.wants_listing_check(rig.now()));
    // Gone clears only through a request that acts and a child that opens.
    assert_eq!(rig.request(ReopenCause::Device), Asked::Act);
    let now = rig.now();
    rig.publisher
        .fail(StageError::capture(CaptureErrorKind::Timeout));
    rig.policy.acted(now);
    rig.opened_on(&id());
    assert!(!rig.policy.known_gone());
    assert_eq!(rig.silent(), None);
}

#[test]
fn a_disconnected_state_does_not_make_the_device_gone() {
    let mut rig = rig(WhenGone::OpenDefault);
    assert_eq!(rig.state(ChildState::Disconnected), Asked::Nothing);
    assert!(!rig.policy.known_gone());
    assert_eq!(rig.silent(), None);
}

#[test]
fn a_listing_of_other_ids_leaves_it_gone() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.listing(&["camera-z", "camera-a-2", "Camera-A", "camera-"]);
    assert!(rig.policy.known_gone());
    assert_eq!(rig.silent(), Some(CaptureErrorKind::NotFound));
    // The id that counts is the one the last reopen opened.
    let mut moved = self::rig(WhenGone::OpenDefault);
    moved.act();
    moved.opened_on(&DeviceId(String::from("camera-b")));
    moved.listing(&["camera-b"]);
    assert!(!moved.policy.known_gone());
    moved.listing(&["camera-a"]);
    assert!(moved.policy.known_gone());
}

#[test]
fn a_failed_listing_changes_nothing() {
    let failed = Err(StageError::capture(CaptureErrorKind::Other));
    let mut rig = rig(WhenGone::OpenDefault);
    let now = rig.now();
    rig.policy.listing_checked(&failed, now);
    assert!(!rig.policy.known_gone());
    assert_eq!(rig.silent(), None);
}

#[test]
fn another_loss_leaves_plain_timeouts() {
    for kind in [CaptureErrorKind::Busy, CaptureErrorKind::Other] {
        let mut rig = rig(WhenGone::OpenDefault);
        rig.lost(kind);
        assert!(!rig.policy.known_gone(), "{kind:?}");
        assert_eq!(rig.silent(), None, "{kind:?}");
        // Nor after the reopen that follows fails.
        rig.act();
        rig.lost(kind);
        rig.answer(Answer::Failed);
        assert_eq!(rig.silent(), None, "{kind:?}");
    }
}

// --- the hook ----------------------------------------------------------------

#[test]
fn the_hook_asks_for_a_listing_check_at_most_once_an_interval() {
    let rig = rig(WhenGone::OpenDefault);
    assert!(!rig.policy.wants_listing_check(rig.now()));
    let _ = rig.silent();
    assert!(rig.policy.wants_listing_check(rig.now()));
    assert!(!rig.policy.wants_listing_check(rig.now()));
    let _ = rig.silent();
    assert!(!rig.policy.wants_listing_check(rig.now()));
    rig.advance(QUERY_INTERVAL_MS - 1);
    let _ = rig.silent();
    assert!(!rig.policy.wants_listing_check(rig.now()));
    rig.advance(1);
    let _ = rig.silent();
    assert!(rig.policy.wants_listing_check(rig.now()));
}

#[test]
fn a_gone_device_makes_the_hook_say_not_found_without_a_listing_check() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.lost(CaptureErrorKind::NotFound);
    assert_eq!(rig.silent(), Some(CaptureErrorKind::NotFound));
    assert!(!rig.policy.wants_listing_check(rig.now()));
    rig.advance(QUERY_INTERVAL_MS);
    assert_eq!(rig.silent(), Some(CaptureErrorKind::NotFound));
    assert!(!rig.policy.wants_listing_check(rig.now()));
}

#[test]
fn the_hook_marks_the_stream_not_delivering() {
    let mut rig = rig(WhenGone::OpenDefault);
    rig.deliver();
    assert_eq!(rig.request(ReopenCause::User), Asked::Nothing);
    assert_eq!(rig.silent(), None);
    assert_eq!(rig.request(ReopenCause::User), Asked::Act);
}

#[test]
fn after_a_failed_start_nothing_stands() {
    for answer in [Answer::StartFailed, Answer::ChildEnded] {
        let mut rig = rig(WhenGone::OpenDefault);
        rig.act();
        rig.answer(answer);
        assert_eq!(rig.silent(), None, "{answer:?}");
        assert!(!rig.policy.known_gone(), "{answer:?}");
        assert_eq!(rig.request(ReopenCause::User), Asked::Act, "{answer:?}");
    }
}
