// SPDX-License-Identifier: GPL-3.0-or-later
//! 마지막 장면에서 멈추기 (`FaceLostSetting::Freeze`): the cover keeps the
//! last frame it drew `Covered` with every face detected, sends it again
//! while it is at most `FREEZE_BOUND` old by capture time, and otherwise
//! draws the solid cover and says so (`CoverInput::drew_solid_instead`).

use std::time::Duration;

use garim_core::test_support::{fake_plan, fixed_generation, run_cover_reporting};
use garim_core::{
    CaptureGeneration, CaptureTime, CoverMargin, CoverPlan, CoverPolicy, CoverRegion, CoverStyle,
    Covering, FREEZE_BOUND, FaceLandmarks, FaceLostSetting, FaceTrack, FrameBuffer, LandmarkPoint,
    Observation, PersonSignal, PixelRect, PolicyConfig, PolicyInput, PolicyOutput, StageError,
    TrackId,
};
use garim_render::FrameCover;

use crate::common::*;

const FREEZE: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
const NOT_COVERING: PolicyOutput = PolicyOutput::NotCovering;
const FACE: PixelRect = PixelRect {
    x: 10,
    y: 8,
    width: 16,
    height: 18,
};

/// A region of a face detected in its frame: it carries landmarks.
fn detected(rect: PixelRect) -> CoverRegion {
    let (cx, cy) = (
        rect.x + rect.width as i32 / 2,
        rect.y + rect.height as i32 / 2,
    );
    let point = |x, y| LandmarkPoint { x, y };
    let landmarks = FaceLandmarks {
        right_eye: point(cx - 4, cy - 3),
        left_eye: point(cx + 4, cy - 3),
        nose_tip: point(cx, cy),
        mouth_right: point(cx - 3, cy + 4),
        mouth_left: point(cx + 3, cy + 4),
    };
    CoverRegion::new(rect, Some(TrackId(1)), Some(landmarks)).unwrap()
}

/// Which frame is drawn: its capture generation and time.
#[derive(Clone, Copy)]
struct When {
    generation: CaptureGeneration,
    time: CaptureTime,
}

fn when(millis: u64) -> When {
    When {
        generation: fixed_generation(1),
        time: at(millis),
    }
}

/// What `cover` draws for `camera` at `when` under `policy` and `regions`,
/// whether it said it drew the solid cover instead, into a padded buffer
/// pre-filled with 0xEE.
fn drawn(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    at: When,
    policy: PolicyOutput,
    regions: &[CoverRegion],
) -> (Result<FrameBuffer, StageError>, bool) {
    let frame = camera.frame(at.generation, 0, at.time);
    let plan = fake_plan(frame.stamp(), policy, regions);
    let mut out = uniform(camera.size(), [0xEE; 4]);
    let (result, solid) = run_cover_reporting(cover, frame, &plan, out.frame_mut());
    (result.map(|()| out), solid)
}

/// Draws a `Covered` frame of one detected face and returns its output.
fn keep(cover: &mut FrameCover, camera: &FrameBuffer, at: When) -> FrameBuffer {
    let (out, solid) = drawn(cover, camera, at, PolicyOutput::Covered, &[detected(FACE)]);
    assert!(!solid);
    out.unwrap()
}

/// The freeze drawn on `camera` at `at`.
fn freeze(cover: &mut FrameCover, camera: &FrameBuffer, at: When) -> (FrameBuffer, bool) {
    let (out, solid) = drawn(cover, camera, at, FREEZE, &[]);
    (out.unwrap(), solid)
}

/// Every byte of both planes, padding included.
fn bytes(buffer: &FrameBuffer) -> Vec<u8> {
    frame(buffer).plane().0.to_vec()
}

/// The frozen frame is `kept` byte for byte and the flag is clear.
fn assert_frozen(got: (FrameBuffer, bool), kept: &FrameBuffer) {
    assert!(!got.1, "the solid cover was reported");
    assert_eq!(bytes(&got.0), bytes(kept));
}

/// Every pixel is the whole-frame cover's black and the flag is set.
fn assert_solid(got: (FrameBuffer, bool)) {
    assert!(got.1, "the solid cover was not reported");
    assert_all(&got.0, whole(&got.0), WHOLE_FRAME_BLACK);
}

/// A camera picture other than `pattern`, so a frame drawn from it differs.
fn other_camera() -> FrameBuffer {
    filled(size(40, 30), |x, y| {
        [(3 * x) as u8, (5 * y) as u8, 0x44, 0x80]
    })
}

fn kept_cover() -> (FrameCover, FrameBuffer) {
    let camera = pattern(size(40, 30));
    let mut cover = cover(camera.size(), keeping(CoverStyle::Mosaic));
    let kept = keep(&mut cover, &camera, when(0));
    (cover, kept)
}

#[test]
fn a_frozen_picture_is_the_last_covered_one_byte_for_byte() {
    let (mut cover, kept) = kept_cover();
    assert_frozen(freeze(&mut cover, &other_camera(), when(40)), &kept);
    // Sent again as often as asked, unchanged.
    assert_frozen(freeze(&mut cover, &other_camera(), when(80)), &kept);
}

/// With a kept frame the flag is clear and the output is that frame;
/// without one the flag is set and every pixel is the whole-frame black.
#[test]
fn with_no_kept_frame_the_solid_fill_is_drawn_and_reported() {
    let camera = pattern(size(40, 30));
    let mut cover = cover(camera.size(), keeping(CoverStyle::Mosaic));
    assert_solid(freeze(&mut cover, &camera, when(0)));
    let kept = keep(&mut cover, &camera, when(10));
    assert_frozen(freeze(&mut cover, &camera, when(20)), &kept);
}

#[test]
fn the_kept_frame_is_written_only_from_covered_output_with_every_face_detected() {
    use FaceLostSetting::{ShowAsIs, StrongBlur, WholeFrameCover};
    let (mut cover, kept) = kept_cover();
    let camera = other_camera();
    let held = region(FACE);
    let other = rect(28, 4, 8, 8);
    let not_kept: [(PolicyOutput, Vec<CoverRegion>); 7] = [
        (PolicyOutput::Holding, vec![detected(FACE)]),
        (PolicyOutput::Covered, vec![detected(other), held]),
        (PolicyOutput::FaceNotFound(ShowAsIs), vec![]),
        (PolicyOutput::NoPerson, vec![]),
        (PolicyOutput::FaceNotFound(StrongBlur), vec![]),
        (PolicyOutput::FaceNotFound(WholeFrameCover), vec![]),
        (PolicyOutput::Neutral, vec![detected(FACE)]),
    ];
    for (i, (policy, regions)) in not_kept.iter().enumerate() {
        let _ = drawn(&mut cover, &camera, when(10 + i as u64), *policy, regions);
        assert_frozen(freeze(&mut cover, &camera, when(100)), &kept);
    }
}

#[test]
fn a_frame_sent_as_is_is_never_kept() {
    for policy in [
        PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs),
        PolicyOutput::NoPerson,
    ] {
        let camera = pattern(size(40, 30));
        let mut cover = cover(camera.size(), keeping(CoverStyle::Mosaic));
        let (out, _) = drawn(&mut cover, &camera, when(0), policy, &[]);
        assert_camera(&out.unwrap(), &camera, whole(&camera));
        assert_solid(freeze(&mut cover, &camera, when(10)));
    }
}

#[test]
fn a_not_covering_frame_is_never_kept() {
    let camera = pattern(size(40, 30));
    let mut cover = cover(camera.size(), keeping(CoverStyle::Mosaic));
    let (out, _) = drawn(&mut cover, &camera, when(0), NOT_COVERING, &[]);
    assert_camera(&out.unwrap(), &camera, whole(&camera));
    assert_solid(freeze(&mut cover, &camera, when(10)));
    // Nor does it replace a frame kept before it.
    let (mut cover, kept) = kept_cover();
    let _ = drawn(&mut cover, &other_camera(), when(10), NOT_COVERING, &[]);
    assert_frozen(freeze(&mut cover, &other_camera(), when(20)), &kept);
}

#[test]
fn a_kept_frame_older_than_the_bound_is_not_drawn() {
    let camera = pattern(size(40, 30));
    let at_time = |time: Duration| When {
        generation: fixed_generation(1),
        time: CaptureTime::from_duration(time),
    };
    let start = Duration::from_secs(5);
    let mut cover = cover(camera.size(), keeping(CoverStyle::Mosaic));
    let kept = keep(&mut cover, &camera, at_time(start));
    let limit = start + FREEZE_BOUND;
    assert_frozen(freeze(&mut cover, &camera, at_time(limit)), &kept);
    let tick = Duration::from_nanos(1);
    assert_solid(freeze(&mut cover, &camera, at_time(limit + tick)));
    // A frame captured before the kept one: its age is not known.
    assert_solid(freeze(&mut cover, &camera, at_time(start - tick)));
    assert_frozen(freeze(&mut cover, &camera, at_time(start)), &kept);
}

/// The camera picture is one poisoned pixel, its stride wider than its
/// row: no output pixel holds it, kept frame or not.
#[test]
fn the_freeze_reads_no_camera_pixel() {
    const POISON: [u8; 4] = [0x99, 0x98, 0x97, 0xFF];
    let poisoned = uniform(size(40, 30), POISON);
    let mut cover = cover(poisoned.size(), keeping(CoverStyle::Mosaic));
    let (fresh, _) = freeze(&mut cover, &poisoned, when(0));
    let kept = keep(&mut cover, &pattern(size(40, 30)), when(10));
    let (frozen, _) = freeze(&mut cover, &poisoned, when(20));
    assert_eq!(bytes(&frozen), bytes(&kept));
    for out in [&fresh, &frozen] {
        for (x, y) in positions(whole(out)) {
            assert_ne!(pixel(out, x, y), POISON, "({x}, {y})");
        }
    }
}

#[test]
fn a_cover_that_fails_keeps_nothing() {
    let (mut cover, kept) = kept_cover();
    let camera = other_camera();
    // A `Covered` plan without regions is refused inside the draw.
    let (refused, _) = drawn(&mut cover, &camera, when(10), PolicyOutput::Covered, &[]);
    assert!(refused.is_err());
    // An output of another size is refused before it.
    let frame = camera.frame(fixed_generation(1), 0, at(20));
    let plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[detected(FACE)]);
    let mut small = uniform(size(20, 15), [0xEE; 4]);
    let (result, _) = run_cover_reporting(&mut cover, frame, &plan, small.frame_mut());
    assert!(result.is_err());
    assert_frozen(freeze(&mut cover, &camera, when(30)), &kept);
}

#[test]
fn without_the_setting_nothing_is_kept() {
    let camera = pattern(size(40, 30));
    let mut cover = cover(camera.size(), settings(CoverStyle::Mosaic));
    keep(&mut cover, &camera, when(0));
    assert_solid(freeze(&mut cover, &camera, when(10)));
}

#[test]
fn turning_the_setting_off_forgets_the_kept_frame() {
    let (mut cover, _) = kept_cover();
    let camera = other_camera();
    cover.set_settings(settings(CoverStyle::Mosaic));
    assert_solid(freeze(&mut cover, &camera, when(10)));
    keep(&mut cover, &camera, when(20));
    assert_solid(freeze(&mut cover, &camera, when(30)));
}

/// The buffer is made with the cover; a cover built without the setting
/// has none, so turning the setting on in place keeps nothing until the
/// caller builds a new cover.
#[test]
fn turning_the_setting_on_in_place_keeps_nothing() {
    let camera = pattern(size(40, 30));
    let mut cover = cover(camera.size(), settings(CoverStyle::Mosaic));
    cover.set_settings(keeping(CoverStyle::Mosaic));
    keep(&mut cover, &camera, when(0));
    assert_solid(freeze(&mut cover, &camera, when(10)));
}

#[test]
fn a_new_generation_drops_the_kept_frame() {
    let (mut cover, kept) = kept_cover();
    let camera = other_camera();
    let next = When {
        generation: fixed_generation(2),
        time: at(10),
    };
    assert_solid(freeze(&mut cover, &camera, next));
    // Not kept for the old generation either: it was dropped, not hidden.
    assert_solid(freeze(&mut cover, &camera, when(20)));
    assert!(!bytes(&kept).is_empty());
}

#[test]
fn the_freeze_is_the_same_for_every_style() {
    for style in EVERY_STYLE {
        let camera = pattern(size(40, 30));
        let mut cover = cover_with(camera.size(), keeping(style), clear_artwork());
        let kept = keep(&mut cover, &camera, when(0));
        assert_frozen(freeze(&mut cover, &other_camera(), when(10)), &kept);
    }
}

/// `Cover`'s contract under the freeze from a kept frame: every byte,
/// padding included, written; every alpha 0xFF.
#[test]
fn the_freeze_writes_every_byte_from_a_kept_frame() {
    let (mut cover, _) = kept_cover();
    let camera = other_camera();
    let input = camera.frame(fixed_generation(1), 0, at(10));
    let plan = fake_plan(input.stamp(), FREEZE, &[]);
    garim_core::test_support::assert_cover_writes_every_byte(
        &mut cover,
        input,
        &plan,
        garim_core::PixelFormat::Bgra8,
    );
}

// Through the real policy: a frame in which a face that does not count was
// in view, detected or within its grace, is never the one frozen
// (ADR-0004's second amendment of 2026-12-20).

/// The real policy under the freeze's setting, and a cover that keeps.
struct PolicyRig {
    policy: CoverPolicy,
    plan: CoverPlan,
    cover: FrameCover,
}

impl PolicyRig {
    fn new(size: garim_core::FrameSize) -> PolicyRig {
        PolicyRig {
            policy: CoverPolicy::new(),
            plan: CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS),
            cover: cover(size, keeping(CoverStyle::Mosaic)),
        }
    }

    /// Plans `camera`'s frame at `millis` from `tracks` and draws it.
    fn step(
        &mut self,
        camera: &FrameBuffer,
        millis: u64,
        tracks: &[FaceTrack],
    ) -> (PolicyOutput, FrameBuffer, bool) {
        let frame = camera.frame(fixed_generation(1), millis, at(millis));
        let input = PolicyInput {
            stamp: frame.stamp(),
            inference: Ok(tracks),
            person: PersonSignal::Present,
            face_lost: FaceLostSetting::Freeze,
            margin: CoverMargin::Generous,
            covering: Covering::On,
            unreported_low: false,
        };
        let config = PolicyConfig::default();
        let output = self.policy.update(&input, &config, &mut self.plan);
        let mut out = uniform(camera.size(), [0xEE; 4]);
        let (result, solid) =
            run_cover_reporting(&mut self.cover, frame, &self.plan, out.frame_mut());
        result.unwrap();
        (output, out, solid)
    }
}

/// A detected face of track `id` with its box at (`x`, 8), 8x8, confirmed
/// by the tracker or not.
fn track(id: u32, x: i32, confirmed: bool) -> FaceTrack {
    let landmarks = detected(rect(x, 8, 8, 8)).landmarks().unwrap();
    let observation = Observation::Detected(landmarks);
    let track = FaceTrack::new(TrackId(id), rect(x, 8, 8, 8), 0.9, observation).unwrap();
    track.with_confirmed(confirmed)
}

/// Face B, unconfirmed, at x 28: clear of face A's held region (A's box at
/// x 4, 8 wide; B over two and a half box widths away).
fn face_b_missed(lost_ms: u64) -> FaceTrack {
    let observation = Observation::Predicted {
        lost_for: Duration::from_millis(lost_ms),
    };
    let track = FaceTrack::new(TrackId(2), rect(28, 8, 8, 8), 0.5, observation).unwrap();
    track.with_confirmed(false)
}

/// A third camera picture, unlike `pattern` and `other_camera`.
fn third_camera() -> FrameBuffer {
    filled(size(40, 30), |x, y| {
        [(7 * y) as u8, 0x21, (x * 9) as u8, 0x80]
    })
}

#[test]
fn a_frame_with_a_detected_face_that_does_not_count_is_never_frozen() {
    let camera = pattern(size(40, 30));
    let mut rig = PolicyRig::new(camera.size());
    let (a, b) = (track(1, 4, true), track(2, 28, false));
    let (output, kept, _) = rig.step(&camera, 0, &[a]);
    assert_eq!(output, PolicyOutput::Covered);
    for (millis, camera) in [(33, other_camera()), (66, third_camera())] {
        let (output, _, _) = rig.step(&camera, millis, &[a, b]);
        assert_eq!(output, PolicyOutput::Covered, "at {millis}");
        assert_eq!(rig.plan.regions().len(), 1, "B has no region at {millis}");
    }
    let (output, frozen, solid) = rig.step(&third_camera(), 600, &[]);
    assert_eq!(output, FREEZE);
    assert_frozen((frozen, solid), &kept);
}

#[test]
fn a_frame_with_a_missed_face_that_does_not_count_is_never_frozen() {
    let camera = pattern(size(40, 30));
    let mut rig = PolicyRig::new(camera.size());
    let (a, b) = (track(1, 4, true), track(2, 28, false));
    let (_, kept, _) = rig.step(&camera, 0, &[a]);
    rig.step(&other_camera(), 33, &[a, b]);
    let (output, _, _) = rig.step(&third_camera(), 66, &[a, face_b_missed(33)]);
    assert_eq!(output, PolicyOutput::Covered);
    assert_eq!(rig.plan.regions().len(), 1, "A's region only");
    let (output, frozen, solid) = rig.step(&camera, 600, &[]);
    assert_eq!(output, FREEZE);
    assert_frozen((frozen, solid), &kept);
}
