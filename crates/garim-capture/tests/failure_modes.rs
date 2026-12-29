// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture failure modes through the fake backend: whatever the camera
//! does or fails to do, the output is the neutral frame, never a camera
//! byte (ADR-0004, ADR-0008).

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

use std::num::NonZeroU8;
use std::time::Duration;

use garim_capture::fake::{FakeCapture, FakePicture, Layout, open_fake};
use garim_capture::{FrameReceiver, PooledFrame, output_for};
use garim_core::test_support::{FakeCover, fake_plan};
use garim_core::{
    CaptureErrorKind, CaptureTime, CoverPlan, CoverRegion, Fallback, FrameBuffer, FrameSize,
    FrameStamp, OutputLoan, PixelFormat, PixelRect, PolicyConfig, PolicyOutput, Recovery,
    StageError, TrackId,
};

const NEUTRAL: [u8; 4] = [0x80, 0x80, 0x80, 0xFF];

fn output_size() -> FrameSize {
    FrameSize::new(16, 8).unwrap()
}

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

fn marker() -> FakePicture {
    FakePicture::marker(Layout::Bgra, output_size())
}

/// A `Covered` plan with one region, for the frame `stamp` names.
fn plan_for(stamp: FrameStamp) -> CoverPlan {
    let rect = PixelRect {
        x: 2,
        y: 2,
        width: 4,
        height: 4,
    };
    let region = CoverRegion::new(rect, Some(TrackId(1)), None).unwrap();
    fake_plan(stamp, PolicyOutput::Covered, &[region])
}

/// The output for `next` under `plan`: (neutral?, fallback, every pixel
/// neutral?).
fn output(
    next: &Result<PooledFrame, StageError>,
    plan: &CoverPlan,
) -> (bool, Option<Fallback>, bool) {
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, output_size()).unwrap();
    let mut cover = FakeCover::marker();
    let config = PolicyConfig::default();
    let frame = output_for(
        next,
        plan,
        &config,
        &mut cover,
        OutputLoan::new(buffer.frame_mut()),
    );
    let all_neutral = frame
        .plane()
        .0
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| *p == NEUTRAL);
    (frame.is_neutral(), frame.fallback(), all_neutral)
}

fn assert_neutral(next: &Result<PooledFrame, StageError>, plan: &CoverPlan) {
    let (neutral, _, all_neutral) = output(next, plan);
    assert!(
        neutral && all_neutral,
        "{next:?} was not sent as the neutral frame"
    );
}

/// A plan for a frame that was never delivered: what the output thread
/// holds before the first frame.
fn stale_plan() -> CoverPlan {
    let buffer = FrameBuffer::new(PixelFormat::Bgra8, output_size()).unwrap();
    plan_for(
        buffer
            .frame(garim_core::test_support::fixed_generation(1), 0, at(0))
            .stamp(),
    )
}

fn open(capture: &FakeCapture) -> (garim_capture::fake::FakeCamera, FrameReceiver) {
    let (camera, mut receivers) = open_fake(capture, output_size(), NonZeroU8::MIN).unwrap();
    (camera, receivers.remove(0))
}

#[test]
fn capture_follows_cover_policy_when_camera_returns_nothing() {
    let capture = FakeCapture::new();
    let (_camera, mut receiver) = open(&capture);
    let next = receiver.next_frame(Duration::ZERO);
    let error = next.as_ref().unwrap_err();
    assert_eq!(*error, StageError::capture(CaptureErrorKind::Timeout));
    assert_eq!(error.recovery, Recovery::Retry);
    assert_neutral(&next, &stale_plan());
}

#[test]
fn capture_sends_neutral_frame_when_camera_errors_or_times_out() {
    use CaptureErrorKind::*;
    let capture = FakeCapture::new();
    let (mut camera, mut receiver) = open(&capture);
    for kind in [
        Permission,
        NoCamera,
        NotFound,
        Busy,
        FormatNotOffered,
        Timeout,
        Other,
        ProcessNotStarted,
    ] {
        // Exhaustive, so a new kind does not compile until it is listed.
        match kind {
            Permission | NoCamera | NotFound | Busy | FormatNotOffered | Timeout | Other
            | ProcessNotStarted => {}
        }
        camera.deliver(&marker().picture(), at(1));
        camera.fail(StageError::capture(kind));
        assert_neutral(&receiver.next_frame(Duration::ZERO), &stale_plan());
    }
    // What a system without a backend returns.
    let no_backend = StageError {
        stage: garim_core::Stage::Capture(Other),
        recovery: Recovery::Fatal,
    };
    let capture = FakeCapture::failing_open(no_backend);
    let fatal = open_fake(&capture, output_size(), NonZeroU8::MIN).map(|_| ());
    let fatal = fatal.unwrap_err();
    assert_eq!(fatal.recovery, Recovery::Fatal);
    assert_neutral(&Err(fatal), &stale_plan());
}

#[test]
fn capture_error_becomes_stage_error() {
    let capture = FakeCapture::new();
    let (mut camera, mut receiver) = open(&capture);
    let escalated = StageError {
        stage: garim_core::Stage::Capture(CaptureErrorKind::Timeout),
        recovery: Recovery::Restart,
    };
    for error in [StageError::capture(CaptureErrorKind::NotFound), escalated] {
        camera.fail(error);
        assert_eq!(receiver.next_frame(Duration::ZERO).unwrap_err(), error);
    }
}

#[test]
fn capture_that_stops_delivering_frames_times_out_to_neutral() {
    let capture = FakeCapture::new();
    let (mut camera, mut receiver) = open(&capture);
    let mut last = None;
    for millis in 1..=3 {
        camera.deliver(&marker().picture(), at(millis));
        let next = receiver.next_frame(Duration::ZERO);
        let plan = plan_for(next.as_ref().unwrap().stamp());
        let (neutral, fallback, _) = output(&next, &plan);
        assert!(!neutral, "frame {millis} fell back: {fallback:?}");
        last = Some(plan);
    }
    let next = receiver.next_frame(Duration::ZERO);
    assert_eq!(
        next.as_ref().unwrap_err(),
        &StageError::capture(CaptureErrorKind::Timeout)
    );
    assert_neutral(&next, &last.unwrap());
}

#[test]
fn capture_without_permission_is_neutral() {
    let refused = StageError::capture(CaptureErrorKind::Permission);
    let capture = FakeCapture::failing_open(refused);
    let opened = open_fake(&capture, output_size(), NonZeroU8::MIN);
    let error = opened.map(|_| ()).unwrap_err();
    assert_eq!((error, error.recovery), (refused, Recovery::WaitForUser));
    assert_neutral(&Err(error), &stale_plan());

    let capture = FakeCapture::new();
    let (mut camera, mut receiver) = open(&capture);
    camera.deliver(&marker().picture(), at(1));
    camera.fail(refused);
    assert_neutral(&receiver.next_frame(Duration::ZERO), &stale_plan());
}

#[test]
fn short_camera_buffer_is_not_handed_on() {
    let capture = FakeCapture::new();
    let (mut camera, mut receiver) = open(&capture);
    camera.deliver(&marker().picture(), at(1));
    let first = receiver.next_frame(Duration::ZERO).unwrap().stamp();
    let other = StageError::capture(CaptureErrorKind::Other);
    for bad in [
        FakePicture::short(output_size()),
        FakePicture::empty(output_size()),
    ] {
        camera.deliver(&bad.picture(), at(2));
        let next = receiver.next_frame(Duration::ZERO);
        assert_eq!(next.as_ref().unwrap_err(), &other);
        assert_neutral(&next, &plan_for(first));
    }
    camera.deliver(&marker().picture(), at(3));
    let good = receiver.next_frame(Duration::ZERO).unwrap().stamp();
    assert_ne!(good.generation(), first.generation());
    assert_eq!(good.sequence(), 0);
}

#[test]
fn frame_after_an_error_has_a_new_generation() {
    let capture = FakeCapture::new();
    let (mut camera, mut receiver) = open(&capture);
    camera.deliver(&marker().picture(), at(1));
    let a = receiver.next_frame(Duration::ZERO).unwrap();
    let plan_a = plan_for(a.stamp());
    camera.fail(StageError::capture(CaptureErrorKind::Busy));
    assert!(receiver.next_frame(Duration::ZERO).is_err());
    camera.deliver(&marker().picture(), at(2));
    let b = receiver.next_frame(Duration::ZERO);
    let b_stamp = b.as_ref().unwrap().stamp();
    assert_ne!(b_stamp.generation(), a.stamp().generation());
    let (neutral, fallback, all_neutral) = output(&b, &plan_a);
    assert!(neutral && all_neutral);
    assert_eq!(fallback, Some(Fallback::PlanForAnotherFrame));
}
