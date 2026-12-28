// SPDX-License-Identifier: GPL-3.0-or-later
//! The two mandatory failure-mode tests (`testing.md`) and the model's
//! other empty answers (after a face; with nobody there), through the real
//! policy, `compose` and `FrameCover`; and `compose` with a cover that
//! fails, at once or after drawing.

use garim_core::{
    CoverMargin, CoverPlan, CoverPolicy, CoverStyle, FaceLandmarks, FaceLostSetting, FaceTrack,
    Fallback, FrameBuffer, LandmarkPoint, Observation, OutputFrame, OutputLoan, PersonSignal,
    PolicyConfig, PolicyInput, PolicyOutput, Recovery, Stage, StageError, TrackId, compose,
};

use crate::common::*;

const NEUTRAL: [u8; 4] = [0x80, 0x80, 0x80, 0xFF];

/// The real `CoverPolicy`, `compose` and a `FrameCover` of one style: `run`
/// feeds one frame of `camera` to the policy and composes it into a slot.
struct Pipeline {
    policy: CoverPolicy,
    plan: CoverPlan,
    cover: garim_render::FrameCover,
    /// What segmentation reports for every frame; `Present` unless a test
    /// sets it.
    person: PersonSignal,
}

impl Pipeline {
    fn new(camera: &FrameBuffer) -> Pipeline {
        Pipeline::with_style(camera, CoverStyle::Mosaic)
    }

    fn with_style(camera: &FrameBuffer, style: CoverStyle) -> Pipeline {
        Pipeline::with_cover(cover(camera.size(), settings(style)))
    }

    fn with_cover(cover: garim_render::FrameCover) -> Pipeline {
        Pipeline {
            policy: CoverPolicy::new(),
            plan: CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS),
            cover,
            person: PersonSignal::Present,
        }
    }

    fn run<'a>(
        &mut self,
        camera: &FrameBuffer,
        (sequence, millis): (u64, u64),
        inference: Result<&[FaceTrack], StageError>,
        face_lost: FaceLostSetting,
        slot: &'a mut FrameBuffer,
    ) -> OutputFrame<'a> {
        let input = camera.frame(
            garim_core::test_support::fixed_generation(1),
            sequence,
            at(millis),
        );
        let policy_input = PolicyInput {
            stamp: input.stamp(),
            inference,
            person: self.person,
            face_lost,
            margin: CoverMargin::Generous,
            covering: garim_core::Covering::On,
            unreported_low: false,
        };
        let config = PolicyConfig::default();
        self.policy.update(&policy_input, &config, &mut self.plan);
        compose(
            input,
            &self.plan,
            &config,
            &mut self.cover,
            OutputLoan::new(slot.frame_mut()),
        )
    }
}

/// The pixel at (x, y) of a composed output.
fn output_pixel(output: &OutputFrame<'_>, x: usize, y: usize) -> [u8; 4] {
    let (bytes, stride) = output.plane();
    let start = y * stride + 4 * x;
    bytes[start..start + 4].try_into().unwrap()
}

fn output_positions(output: &OutputFrame<'_>) -> impl Iterator<Item = (usize, usize)> {
    let (width, height) = (output.size().width(), output.size().height());
    (0..height as usize).flat_map(move |y| (0..width as usize).map(move |x| (x, y)))
}

#[test]
fn mosaic_follows_cover_policy_when_model_returns_nothing() {
    follows_cover_policy_when_model_returns_nothing(CoverStyle::Mosaic);
}

/// ADR-0015's "model returns nothing" for 마스크: no artwork is drawn and
/// the face-lost setting decides the whole frame.
#[test]
fn mask_follows_cover_policy_when_model_returns_nothing() {
    follows_cover_policy_when_model_returns_nothing(CoverStyle::Mask);
}

#[test]
fn emoji_follows_cover_policy_when_model_returns_nothing() {
    follows_cover_policy_when_model_returns_nothing(CoverStyle::Emoji);
}

/// The user's own picture under 이모지, held by the cover (ADR-0015,
/// amendment of 2026-12-15).
#[test]
fn own_follows_cover_policy_when_model_returns_nothing() {
    follows_cover_policy_with(own_cover);
}

fn own_cover(size: garim_core::FrameSize) -> garim_render::FrameCover {
    cover_with(size, own_choice(), artwork_with_own(Some(own_picture())))
}

fn follows_cover_policy_when_model_returns_nothing(style: CoverStyle) {
    follows_cover_policy_with(|size| cover(size, settings(style)));
}

fn follows_cover_policy_with(make: impl Fn(garim_core::FrameSize) -> garim_render::FrameCover) {
    let camera = pattern(size(64, 36));
    let settings_under_test = [
        FaceLostSetting::StrongBlur,
        FaceLostSetting::WholeFrameCover,
        FaceLostSetting::ShowAsIs,
    ];
    for setting in settings_under_test {
        let mut pipeline = Pipeline::with_cover(make(camera.size()));
        let mut slot = uniform(camera.size(), [0; 4]);
        // The start-up wait: nothing found within one grace period is neutral.
        let first = pipeline.run(&camera, (0, 0), Ok(&[]), setting, &mut slot);
        assert!(first.is_neutral());
        let output = pipeline.run(&camera, (1, 600), Ok(&[]), setting, &mut slot);
        assert_eq!(output.policy(), PolicyOutput::FaceNotFound(setting));
        assert_eq!(output.fallback(), None);
        let expected = draw(
            &mut make(camera.size()),
            &camera,
            PolicyOutput::FaceNotFound(setting),
            &[],
        );
        let mut equal_to_camera = 0;
        for (x, y) in output_positions(&output) {
            let got = output_pixel(&output, x, y);
            let camera_pixel = opaque(pixel(&camera, x as u32, y as u32));
            equal_to_camera += usize::from(got == camera_pixel);
            match setting {
                FaceLostSetting::WholeFrameCover => assert_eq!(got, WHOLE_FRAME_BLACK),
                FaceLostSetting::ShowAsIs => assert_eq!(got, camera_pixel),
                FaceLostSetting::StrongBlur => {
                    assert_eq!(got, pixel(&expected, x as u32, y as u32));
                }
                // Sealed as another state: `freeze_follows_cover_policy_when_model_returns_nothing`.
                FaceLostSetting::Freeze => unreachable!("not in `settings_under_test`"),
            }
        }
        if setting == FaceLostSetting::StrongBlur {
            assert!(
                equal_to_camera < 64 * 36 / 100,
                "{equal_to_camera} unblurred"
            );
        }
    }
}

/// A pipeline under the background effect 이미지 whose cover holds the
/// picture fitted to the camera's size: 8x6 blocks of two colours the
/// pattern does not make uniform. `compose` passes no matte, so a frame it
/// draws live is the picture alone (ADR-0028, item 4).
fn pipeline_with_picture(camera: &FrameBuffer) -> Pipeline {
    let picture = cover_picture(64, 36, |x, y| {
        if (x / 8 + y / 6) % 2 == 0 {
            [0x30, 0x90, 0x50, 0xFF]
        } else {
            [0x90, 0x30, 0x70, 0xFF]
        }
    });
    let mut pipeline = Pipeline::new(camera);
    let artwork = artwork_with_picture(&picture, camera.size());
    let effect = garim_render::RenderSettings {
        background: garim_render::BackgroundEffect::Picture,
        ..settings(CoverStyle::Mosaic)
    };
    pipeline.cover = cover_with(camera.size(), effect, artwork);
    pipeline
}

/// Under the background effect 이미지 with a picture, a face-model error
/// after a covered frame is the neutral frame, not the picture and not the
/// camera (ADR-0028, item 5: the face models' faults keep the neutral
/// frame).
#[test]
fn background_picture_sends_neutral_frame_when_model_errors_or_times_out() {
    let camera = pattern(size(64, 36));
    let setting = FaceLostSetting::StrongBlur;
    let face = [detected_face()];
    for recovery in [Recovery::Retry, Recovery::Restart] {
        let error = StageError {
            stage: Stage::Detect,
            recovery,
        };
        let mut pipeline = pipeline_with_picture(&camera);
        let mut slot = uniform(camera.size(), [0; 4]);
        let covered = pipeline.run(&camera, (0, 0), Ok(&face), setting, &mut slot);
        assert_eq!(covered.policy(), PolicyOutput::Covered);
        let output = pipeline.run(&camera, (1, 33), Err(error), setting, &mut slot);
        assert!(output.is_neutral(), "{recovery:?}");
        assert_eq!(output.fallback(), Some(Fallback::NeutralPolicy));
        for (x, y) in output_positions(&output) {
            assert_eq!(output_pixel(&output, x, y), NEUTRAL, "({x}, {y})");
        }
    }
}

/// Under the whole-frame cover, a face-model error after a covered frame
/// is the neutral frame, not the black frame and not the camera.
#[test]
fn whole_frame_cover_sends_neutral_frame_when_model_errors_or_times_out() {
    let camera = pattern(size(64, 36));
    let setting = FaceLostSetting::WholeFrameCover;
    let face = [detected_face()];
    for recovery in [Recovery::Retry, Recovery::Restart] {
        let error = StageError {
            stage: Stage::Detect,
            recovery,
        };
        let mut pipeline = Pipeline::new(&camera);
        let mut slot = uniform(camera.size(), [0; 4]);
        let covered = pipeline.run(&camera, (0, 0), Ok(&face), setting, &mut slot);
        assert_eq!(covered.policy(), PolicyOutput::Covered);
        let output = pipeline.run(&camera, (1, 33), Err(error), setting, &mut slot);
        assert!(output.is_neutral(), "{recovery:?}");
        assert_eq!(output.fallback(), Some(Fallback::NeutralPolicy));
        for (x, y) in output_positions(&output) {
            assert_eq!(output_pixel(&output, x, y), NEUTRAL, "({x}, {y})");
        }
    }
}

fn detected_face() -> FaceTrack {
    let point = LandmarkPoint { x: 20, y: 15 };
    let landmarks = FaceLandmarks {
        right_eye: point,
        left_eye: point,
        nose_tip: point,
        mouth_right: point,
        mouth_left: point,
    };
    let area = rect(16, 10, 10, 12);
    FaceTrack::new(TrackId(1), area, 0.9, Observation::Detected(landmarks)).unwrap()
}

#[test]
fn mosaic_sends_neutral_frame_when_model_errors_or_times_out() {
    sends_neutral_frame_when_model_errors_or_times_out(CoverStyle::Mosaic);
}

/// ADR-0015's "model errors or times out" for 마스크, after a frame that
/// drew the artwork.
#[test]
fn mask_sends_neutral_frame_when_model_errors_or_times_out() {
    sends_neutral_frame_when_model_errors_or_times_out(CoverStyle::Mask);
}

#[test]
fn emoji_sends_neutral_frame_when_model_errors_or_times_out() {
    sends_neutral_frame_when_model_errors_or_times_out(CoverStyle::Emoji);
}

#[test]
fn own_sends_neutral_frame_when_model_errors_or_times_out() {
    sends_neutral_frame_with(own_cover);
}

fn sends_neutral_frame_when_model_errors_or_times_out(style: CoverStyle) {
    sends_neutral_frame_with(|size| cover(size, settings(style)));
}

fn sends_neutral_frame_with(make: impl Fn(garim_core::FrameSize) -> garim_render::FrameCover) {
    let camera = pattern(size(64, 36));
    let face = [detected_face()];
    let errors = [
        StageError {
            stage: Stage::Detect,
            recovery: Recovery::Retry,
        },
        // What an inference that ran out of time reports.
        StageError {
            stage: Stage::Detect,
            recovery: Recovery::Restart,
        },
        StageError {
            stage: Stage::Segment,
            recovery: Recovery::Retry,
        },
    ];
    for error in errors {
        let mut pipeline = Pipeline::with_cover(make(camera.size()));
        let mut slot = uniform(camera.size(), [0; 4]);
        let setting = FaceLostSetting::ShowAsIs;
        let covered = pipeline.run(&camera, (0, 0), Ok(&face), setting, &mut slot);
        assert_eq!(covered.policy(), PolicyOutput::Covered);
        // The face was covered before the error: not the camera picture.
        let bare = output_positions(&covered).all(|(x, y)| {
            output_pixel(&covered, x, y) == opaque(pixel(&camera, x as u32, y as u32))
        });
        assert!(!bare, "the covered frame is the camera picture");
        let output = pipeline.run(&camera, (1, 33), Err(error), setting, &mut slot);
        assert!(output.is_neutral());
        assert_eq!(output.fallback(), Some(Fallback::NeutralPolicy));
        for (x, y) in output_positions(&output) {
            assert_eq!(output_pixel(&output, x, y), NEUTRAL, "({x}, {y})");
        }
    }
}

/// The region held for [`detected_face`]'s box (16, 10, 10, 12) under
/// `Generous`: the box's margin region (13, 6, 16, 20) doubled about its
/// centre, (5, -4, 32, 40), clipped to the 64x36 frame.
const HELD_REGION: garim_core::PixelRect = garim_core::PixelRect {
    x: 5,
    y: 0,
    width: 32,
    height: 36,
};

/// Frame 0 has a detected face; frame 1, 33 ms later, the model finds
/// nothing. The policy holds the cover: no camera pixel of the face's box
/// reaches the output, and the whole held region is, byte for byte, what a
/// plain 모자이크 cover draws over that enlarged region of the same camera
/// picture (not the region of the box, not a blur, not a grey).
#[test]
fn mosaic_holds_the_cover_when_model_returns_nothing_after_a_face() {
    let camera = pattern(size(64, 36));
    let face = [detected_face()];
    let mut pipeline = Pipeline::new(&camera);
    let mut slot = uniform(camera.size(), [0; 4]);
    let setting = FaceLostSetting::ShowAsIs;
    let covered = pipeline.run(&camera, (0, 0), Ok(&face), setting, &mut slot);
    assert_eq!(covered.policy(), PolicyOutput::Covered);
    let output = pipeline.run(&camera, (1, 33), Ok(&[]), setting, &mut slot);
    assert_eq!(output.policy(), PolicyOutput::Holding);
    for (x, y) in positions(face[0].rect()) {
        let got = output_pixel(&output, x as usize, y as usize);
        assert_ne!(got, opaque(pixel(&camera, x, y)), "({x}, {y})");
    }
    let mut mosaic = cover(camera.size(), settings(CoverStyle::Mosaic));
    let expected = draw(&mut mosaic, &camera, PolicyOutput::Covered, &[HELD_REGION]);
    for (x, y) in positions(HELD_REGION) {
        let got = output_pixel(&output, x as usize, y as usize);
        assert_eq!(got, pixel(&expected, x, y), "({x}, {y})");
    }
}

/// As above under 이모지, whose emoji alone covers (ADR-0015, amended
/// 2026-12-11): the policy holds, and over the held region no pixel is the
/// cover colour (no fill), some are the camera's (no blur under the emoji)
/// and the emoji is drawn.
///
/// Frame 0's region is the 10x12 box at (16, 10) grown by 0.3 on each side:
/// (13, 6, 16, 20). Frame 1, 33 ms later (the policy is `Holding` then and
/// not later), holds it doubled about its centre and clipped: (5, 0, 32,
/// 36). The track's filter puts the square at about (21.0, 17.67), side
/// 35.6, upright (the coincident eyes give no roll), so the transparent
/// 4x4 corner of `two_colour()` lies at about x 3.2..12.1, y 0..8.8 (pixel
/// (6, 1), say) and the pixel (24, 13) samples blue, above the diagonal.
/// Row 35 lies 0.02 px outside the square and is not relied on.
#[test]
fn emoji_holds_the_cover_when_model_returns_nothing_after_a_face() {
    let camera = pattern(size(64, 36));
    let face = [detected_face()];
    let mut pipeline = Pipeline::with_style(&camera, CoverStyle::Emoji);
    let mut slot = uniform(camera.size(), [0; 4]);
    let setting = FaceLostSetting::ShowAsIs;
    let covered = pipeline.run(&camera, (0, 0), Ok(&face), setting, &mut slot);
    assert_eq!(covered.policy(), PolicyOutput::Covered);
    let output = pipeline.run(&camera, (1, 33), Ok(&[]), setting, &mut slot);
    assert_eq!(output.policy(), PolicyOutput::Holding);
    let held = pipeline.plan.regions()[0].rect();
    assert_eq!(held, rect(5, 0, 32, 36));
    let mut camera_pixels = 0;
    for (x, y) in positions(held) {
        let got = output_pixel(&output, x as usize, y as usize);
        assert_ne!(got, COLOUR_PIXEL, "({x}, {y})");
        camera_pixels += usize::from(got == opaque(pixel(&camera, x, y)));
    }
    assert!(camera_pixels > 0);
    assert_eq!(output_pixel(&output, 24, 13), [0xD0, 0x40, 0x20, 0xFF]);
}

/// As above, but frame 1 comes after the grace period and segmentation
/// reports nobody: the scene passes through.
#[test]
fn frame_cover_passes_the_scene_through_when_model_returns_nothing_and_nobody_is_there() {
    let camera = pattern(size(64, 36));
    let face = [detected_face()];
    let mut pipeline = Pipeline::new(&camera);
    let mut slot = uniform(camera.size(), [0; 4]);
    let setting = FaceLostSetting::StrongBlur;
    let covered = pipeline.run(&camera, (0, 0), Ok(&face), setting, &mut slot);
    assert_eq!(covered.policy(), PolicyOutput::Covered);
    pipeline.person = PersonSignal::Absent;
    let output = pipeline.run(&camera, (1, 600), Ok(&[]), setting, &mut slot);
    assert_eq!(output.policy(), PolicyOutput::NoPerson);
    for (x, y) in output_positions(&output) {
        let camera_pixel = opaque(pixel(&camera, x as u32, y as u32));
        assert_eq!(output_pixel(&output, x, y), camera_pixel, "({x}, {y})");
    }
}

/// A real `FrameCover` that draws all of a frame, then reports `Err` when
/// `fails`, as a cover that fails after writing part of its output would.
struct FailsAfterDrawing {
    inner: garim_render::FrameCover,
    fails: bool,
}

impl garim_core::Cover for FailsAfterDrawing {
    fn cover(
        &mut self,
        input: &garim_core::CoverInput<'_>,
        mut out: garim_core::FrameMut<'_>,
    ) -> Result<(), StageError> {
        self.inner.cover(input, out.reborrow())?;
        if self.fails {
            return Err(StageError {
                stage: Stage::Render,
                recovery: Recovery::Retry,
            });
        }
        Ok(())
    }
}

#[test]
fn compose_sends_neutral_when_the_cover_fails_midway() {
    let camera = pattern(size(32, 18));
    let plan = plan(&camera, PolicyOutput::Covered, &[rect(2, 2, 8, 8)]);
    let compose_with = |fails: bool, slot: &mut FrameBuffer| {
        let inner = cover(camera.size(), settings(CoverStyle::Mosaic));
        let mut failing = FailsAfterDrawing { inner, fails };
        let output = compose(
            frame(&camera),
            &plan,
            &PolicyConfig::default(),
            &mut failing,
            OutputLoan::new(slot.frame_mut()),
        );
        let pixels: Vec<[u8; 4]> = output_positions(&output)
            .map(|(x, y)| output_pixel(&output, x, y))
            .collect();
        (output.fallback(), pixels)
    };
    let mut slot = uniform(camera.size(), [0; 4]);
    // The wrapped cover writes the camera picture outside the region before
    // it fails, so a neutral output below is compose's doing.
    let (_, drawn) = compose_with(false, &mut slot);
    assert_eq!(drawn[0], opaque(pixel(&camera, 0, 0)));
    let (fallback, pixels) = compose_with(true, &mut slot);
    let error = StageError {
        stage: Stage::Render,
        recovery: Recovery::Retry,
    };
    assert_eq!(fallback, Some(Fallback::CoverFailed(error)));
    for (i, got) in pixels.iter().enumerate() {
        assert_eq!(*got, NEUTRAL, "pixel {i}");
    }
}

#[test]
fn compose_sends_neutral_for_a_frame_of_another_size() {
    let camera = pattern(size(32, 18));
    let mut slot = uniform(camera.size(), [0; 4]);
    let plan = plan(&camera, PolicyOutput::Covered, &[rect(2, 2, 8, 8)]);
    let mut other = cover(size(64, 36), settings(CoverStyle::Mosaic));
    let output = compose(
        frame(&camera),
        &plan,
        &PolicyConfig::default(),
        &mut other,
        OutputLoan::new(slot.frame_mut()),
    );
    let refused = StageError {
        stage: Stage::Render,
        recovery: Recovery::Restart,
    };
    assert_eq!(output.fallback(), Some(Fallback::CoverFailed(refused)));
    assert!(output.is_neutral());
    for (x, y) in output_positions(&output) {
        assert_eq!(output_pixel(&output, x, y), NEUTRAL);
    }
}

const FREEZE: FaceLostSetting = FaceLostSetting::Freeze;
const SOLID: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);

impl Pipeline {
    /// 모자이크 with the frame kept for 마지막 장면에서 멈추기.
    fn freezing(camera: &FrameBuffer) -> Pipeline {
        let mut pipeline = Pipeline::new(camera);
        pipeline.cover = cover(camera.size(), keeping(CoverStyle::Mosaic));
        pipeline
    }
}

fn pixels(output: &OutputFrame<'_>) -> Vec<[u8; 4]> {
    output_positions(output)
        .map(|(x, y)| output_pixel(output, x, y))
        .collect()
}

/// A camera picture other than `pattern`, so a frame drawn from it differs.
fn other_camera(size: garim_core::FrameSize) -> FrameBuffer {
    uniform(size, [0x10, 0x20, 0x30, 0x80])
}

/// Nothing ever found: nothing was kept, so the solid cover, sealed as the
/// solid cover. After a covered face: that covered frame, sealed as the
/// freeze.
#[test]
fn freeze_follows_cover_policy_when_model_returns_nothing() {
    let camera = pattern(size(64, 36));
    let mut slot = uniform(camera.size(), [0; 4]);
    let mut pipeline = Pipeline::freezing(&camera);
    assert!(
        pipeline
            .run(&camera, (0, 0), Ok(&[]), FREEZE, &mut slot)
            .is_neutral()
    );
    let output = pipeline.run(&camera, (1, 600), Ok(&[]), FREEZE, &mut slot);
    assert_eq!((output.policy(), output.fallback()), (SOLID, None));
    assert!(pixels(&output).iter().all(|px| *px == WHOLE_FRAME_BLACK));

    let mut pipeline = Pipeline::freezing(&camera);
    let face = [detected_face()];
    let covered = pixels(&pipeline.run(&camera, (0, 0), Ok(&face), FREEZE, &mut slot));
    let other = other_camera(camera.size());
    let output = pipeline.run(&other, (1, 600), Ok(&[]), FREEZE, &mut slot);
    assert_eq!(output.policy(), PolicyOutput::FaceNotFound(FREEZE));
    assert_eq!(output.fallback(), None);
    assert_eq!(pixels(&output), covered);
}

/// An error after a covered frame is the neutral frame, not the kept one,
/// and leaves the kept frame as it was.
#[test]
fn freeze_sends_neutral_frame_when_model_errors_or_times_out() {
    let camera = pattern(size(64, 36));
    let mut slot = uniform(camera.size(), [0; 4]);
    let mut pipeline = Pipeline::freezing(&camera);
    let face = [detected_face()];
    let covered = pixels(&pipeline.run(&camera, (0, 0), Ok(&face), FREEZE, &mut slot));
    let timed_out = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Restart,
    };
    let other = other_camera(camera.size());
    let output = pipeline.run(&other, (1, 33), Err(timed_out), FREEZE, &mut slot);
    assert!(output.is_neutral());
    assert!(pixels(&output).iter().all(|px| *px == NEUTRAL));
    // The kept frame, drawn straight from the cover, is still frame 0's.
    let input = other.frame(garim_core::test_support::fixed_generation(1), 2, at(66));
    let plan =
        garim_core::test_support::fake_plan(input.stamp(), PolicyOutput::FaceNotFound(FREEZE), &[]);
    let mut out = uniform(camera.size(), [0; 4]);
    let (result, solid) = garim_core::test_support::run_cover_reporting(
        &mut pipeline.cover,
        input,
        &plan,
        out.frame_mut(),
    );
    assert_eq!((result, solid), (Ok(()), false));
    let frozen: Vec<[u8; 4]> = positions(whole(&out))
        .map(|(x, y)| pixel(&out, x, y))
        .collect();
    assert_eq!(frozen, covered);
}

/// A face covered at time zero, then lost: the covered frame is sent while
/// it is at most `FREEZE_BOUND` old, and then the solid cover, each sealed
/// as what it is.
#[test]
fn a_lost_face_is_frozen_for_the_bound_then_covered_solid() {
    let camera = pattern(size(64, 36));
    let other = other_camera(camera.size());
    let mut slot = uniform(camera.size(), [0; 4]);
    let mut pipeline = Pipeline::freezing(&camera);
    let face = [detected_face()];
    let covered = pixels(&pipeline.run(&camera, (0, 0), Ok(&face), FREEZE, &mut slot));
    let bound = garim_core::FREEZE_BOUND.as_millis() as u64;
    for (sequence, millis) in [(1, 600), (2, 30_000), (3, bound)] {
        let output = pipeline.run(&other, (sequence, millis), Ok(&[]), FREEZE, &mut slot);
        assert_eq!(
            output.policy(),
            PolicyOutput::FaceNotFound(FREEZE),
            "{millis}"
        );
        assert_eq!(pixels(&output), covered, "{millis}");
    }
    for (sequence, millis) in [(4, bound + 1), (5, 61_000)] {
        let output = pipeline.run(&other, (sequence, millis), Ok(&[]), FREEZE, &mut slot);
        assert_eq!(
            (output.policy(), output.fallback()),
            (SOLID, None),
            "{millis}"
        );
        assert!(
            pixels(&output).iter().all(|px| *px == WHOLE_FRAME_BLACK),
            "{millis}"
        );
    }
}
