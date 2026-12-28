// SPDX-License-Identifier: GPL-3.0-or-later
//! The health-mask style's hold through the real policy (`observe`, then
//! `Observed::plan`), `compose` and a `FrameCover` with the switch: the two
//! mandatory failure-mode tests (`testing.md`), where "the model" is the
//! landmark model whose answer `Observed::plan` takes, and the pairs the
//! output side drops (planned, never composed). The hold marks its plans
//! as made with the model's answers only after its first mask was placed
//! (ADR-0004's amendment of 2026-12-21), so a face is blurred until then
//! and left as the frame after it.
//!
//! `Rig::new`'s cover has no mask drawing (the cover-level fault: every
//! region is blurred, marked plan or not), so there "masked" means "planned
//! `Mask`"; `Rig::drawing`'s cover has the dental shape and its plans carry
//! a pose for every masked slot, as the product's do.

use garim_core::{
    CoverMargin, CoverPlan, CoverPolicy, FaceLandmarks, FaceLostSetting, FacePose, FaceTrack,
    FrameBuffer, LandmarkPoint, LandmarkTarget, MaskReadiness, Observation, OutputFrame,
    OutputLoan, PersonSignal, PixelRect, PolicyConfig, PolicyInput, PolicyOutput, Recovery,
    RegionDraw, Stage, StageError, TrackId, compose,
};
use garim_render::{FrameCover, MaskShape};

use crate::common::*;
use crate::hold::{mask_hold, other_camera};

const NEUTRAL: [u8; 4] = [0x80, 0x80, 0x80, 0xFF];

/// The landmark side's answer for the listed targets.
type Answer = fn([Option<TrackId>; 2]) -> Result<MaskReadiness, StageError>;

/// Every listed target's mask fits.
fn ready(targets: [Option<TrackId>; 2]) -> Result<MaskReadiness, StageError> {
    let entry = |t: Option<TrackId>| {
        t.map(|track| LandmarkTarget {
            track,
            ready: true,
            ready_to_start: true,
        })
    };
    Ok(MaskReadiness {
        targets: [entry(targets[0]), entry(targets[1])],
    })
}

/// The model returns nothing: no entry for any target.
fn nothing(_: [Option<TrackId>; 2]) -> Result<MaskReadiness, StageError> {
    Ok(MaskReadiness {
        targets: [None, None],
    })
}

fn landmark_error(_: [Option<TrackId>; 2]) -> Result<MaskReadiness, StageError> {
    Err(StageError {
        stage: Stage::Pose,
        recovery: Recovery::Retry,
    })
}

/// The real policy and a cover with the switch.
struct Rig {
    policy: CoverPolicy,
    plan: CoverPlan,
    cover: FrameCover,
    sequence: u64,
    /// The pose given for each slot with the answer.
    pose: Option<FacePose>,
    /// Plan through `Observed::plan_without_model` (the landmark model not
    /// available), whatever the answer.
    without_model: bool,
}

impl Rig {
    fn new(camera: &FrameBuffer) -> Rig {
        Rig {
            policy: CoverPolicy::new(),
            plan: CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS),
            cover: cover(camera.size(), mask_hold()),
            sequence: 0,
            pose: None,
            without_model: false,
        }
    }

    /// As `new`, with the dental mask drawing and a frontal pose at 40 cm
    /// for every masked slot.
    fn drawing(camera: &FrameBuffer) -> Rig {
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        Rig {
            cover: cover(camera.size(), mask_hold())
                .with_mask(MaskShape::dental())
                .unwrap(),
            pose: Some(FacePose::new(identity, [0.0, 0.0, -40.0], 1.0).unwrap()),
            ..Rig::new(camera)
        }
    }

    /// Plans the frame of `camera` at `millis`; composes it into `slot`
    /// when `slot` is given, else drops the pair.
    fn step<'s>(
        &mut self,
        camera: &FrameBuffer,
        millis: u64,
        inference: Result<&[FaceTrack], StageError>,
        answer: Answer,
        slot: Option<&'s mut FrameBuffer>,
    ) -> Option<OutputFrame<'s>> {
        self.sequence += 1;
        let generation = garim_core::test_support::fixed_generation(1);
        let input = camera.frame(generation, self.sequence, at(millis));
        let policy_input = PolicyInput {
            stamp: input.stamp(),
            inference,
            person: PersonSignal::Present,
            face_lost: FaceLostSetting::StrongBlur,
            margin: CoverMargin::Generous,
            covering: garim_core::Covering::On,
            unreported_low: false,
        };
        let config = PolicyConfig::default();
        let token = self.policy.observe(&policy_input, &config, &mut self.plan);
        let targets = token.targets();
        if self.without_model {
            token.plan_without_model();
        } else {
            token.plan_with_poses(answer(targets), [self.pose; 2]);
        }
        let slot = slot?;
        Some(compose(
            input,
            &self.plan,
            &config,
            &mut self.cover,
            OutputLoan::new(slot.frame_mut()),
        ))
    }
}

fn face() -> FaceTrack {
    let point = LandmarkPoint { x: 20, y: 15 };
    let landmarks = FaceLandmarks {
        right_eye: point,
        left_eye: point,
        nose_tip: point,
        mouth_right: point,
        mouth_left: point,
    };
    FaceTrack::new(
        TrackId(1),
        rect(16, 10, 10, 12),
        0.9,
        Observation::Detected(landmarks),
    )
    .unwrap()
}

fn pixels(output: &OutputFrame<'_>) -> Vec<[u8; 4]> {
    let (bytes, stride) = output.plane();
    let (width, height) = (output.size().width(), output.size().height());
    (0..height as usize)
        .flat_map(|y| (0..width as usize).map(move |x| (x, y)))
        .map(|(x, y)| bytes[y * stride + 4 * x..][..4].try_into().unwrap())
        .collect()
}

/// `camera`'s pixels as a copy writes them, alpha opaque.
fn camera_pixels(camera: &FrameBuffer) -> Vec<[u8; 4]> {
    positions(whole(camera))
        .map(|(x, y)| opaque(pixel(camera, x, y)))
        .collect()
}

fn output_pixel(output: &OutputFrame<'_>, x: u32, y: u32) -> [u8; 4] {
    let (bytes, stride) = output.plane();
    bytes[y as usize * stride + 4 * x as usize..][..4]
        .try_into()
        .unwrap()
}

/// Every pixel of `region` in `output` differs from `camera`'s: blurred.
fn assert_no_camera_pixel(output: &OutputFrame<'_>, camera: &FrameBuffer, region: PixelRect) {
    for (x, y) in positions(region) {
        let camera_pixel = opaque(pixel(camera, x, y));
        assert_ne!(output_pixel(output, x, y), camera_pixel, "({x}, {y})");
    }
}

/// The model answers for track 1 only: its mask fits.
fn first_only(targets: [Option<TrackId>; 2]) -> Result<MaskReadiness, StageError> {
    let entry = |t: Option<TrackId>| {
        t.filter(|track| *track == TrackId(1))
            .map(|track| LandmarkTarget {
                track,
                ready: true,
                ready_to_start: true,
            })
    };
    Ok(MaskReadiness {
        targets: [entry(targets[0]), entry(targets[1])],
    })
}

/// Nothing ready, before the hold's first mask (ADR-0004's amendment of
/// 2026-12-21): with the landmark model and a cover with its mask drawing,
/// every face region is blurred and holds no camera pixel, as it is without
/// the model (`Observed::plan_without_model`) and with a cover without its
/// mask drawing. With a second face whose mask is placed from frame 0, the
/// first face is blurred on that frame and left as the frame from the next.
/// With no face at all past the start-up wait: the face-lost setting, never
/// a stand.
#[test]
fn mask_hold_blurs_until_the_first_mask_when_model_returns_nothing() {
    let camera = pattern(size(64, 36));
    let faces = [face()];
    let mut slot = uniform(camera.size(), [0; 4]);

    let mut rig = Rig::drawing(&camera);
    for millis in (0..=600).step_by(33) {
        let output = rig
            .step(&camera, millis, Ok(&faces), nothing, Some(&mut slot))
            .unwrap();
        assert!(
            matches!(
                output.policy(),
                PolicyOutput::Covered | PolicyOutput::Holding
            ),
            "at {millis}"
        );
        assert!(!output.left_undrawn(), "left undrawn at {millis}");
        assert_no_camera_pixel(&output, &camera, face().rect());
    }

    // Face 1 gets its mask at 0 (the hold's first); face 2 (a confirmed
    // copy of `other_face`, from frame 0), never answered, is blurred at 0
    // and left as the frame from 33.
    let mut rig = Rig::drawing(&camera);
    let both = [face(), other_face().with_confirmed(true)];
    let output = rig
        .step(&camera, 0, Ok(&both), first_only, Some(&mut slot))
        .unwrap();
    assert!(!output.left_undrawn(), "the first mask's frame");
    assert_eq!(output.fallback(), None);
    let draw_of = |rig: &Rig, id| {
        rig.plan
            .regions()
            .iter()
            .find(|r| r.track() == Some(TrackId(id)))
            .map(|r| r.draw())
    };
    assert_eq!(draw_of(&rig, 2), Some(RegionDraw::Blur), "premise");
    assert!(
        matches!(draw_of(&rig, 1), Some(RegionDraw::Mask(_))),
        "premise"
    );
    assert_no_camera_pixel(&output, &camera, other_face().rect());
    let output = rig
        .step(&camera, 33, Ok(&both), first_only, Some(&mut slot))
        .unwrap();
    assert!(output.left_undrawn(), "the frame after the first mask");

    for mut rig in [
        Rig {
            without_model: true,
            ..Rig::drawing(&camera)
        },
        Rig::new(&camera),
    ] {
        for millis in [0, 33] {
            let output = rig
                .step(&camera, millis, Ok(&faces), nothing, Some(&mut slot))
                .unwrap();
            assert_eq!(
                (output.policy(), output.stood(), output.left_undrawn()),
                (PolicyOutput::Covered, false, false)
            );
            let regions = rig.plan.regions();
            assert!(regions.iter().all(|r| r.draw() == RegionDraw::Blur));
            for region in regions {
                for (x, y) in positions(region.rect()) {
                    let camera_pixel = opaque(pixel(&camera, x, y));
                    assert_ne!(output_pixel(&output, x, y), camera_pixel, "({x}, {y})");
                }
            }
        }
    }

    let mut rig = Rig::new(&camera);
    rig.step(&camera, 0, Ok(&[]), nothing, Some(&mut slot));
    let output = rig
        .step(&camera, 600, Ok(&[]), nothing, Some(&mut slot))
        .unwrap();
    let blur = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!((output.policy(), output.stood()), (blur, false));

    // A face that does not count (ADR-0004's second amendment of
    // 2026-12-20): first seen after the confirmed face closed the
    // exemption, unconfirmed. It gets no region and its pixels are the
    // camera's; the confirmed face beside it is blurred as above.
    let mut rig = Rig::new(&camera);
    rig.step(&camera, 0, Ok(&faces), nothing, Some(&mut slot));
    let both = [face(), other_face()];
    for millis in [33, 66, 99] {
        let output = rig
            .step(&camera, millis, Ok(&both), nothing, Some(&mut slot))
            .unwrap();
        assert_eq!(
            (output.policy(), output.stood()),
            (PolicyOutput::Covered, false),
            "at {millis}"
        );
        let regions = rig.plan.regions();
        let tracks: Vec<_> = regions.iter().map(|r| r.track()).collect();
        assert_eq!(tracks, [Some(TrackId(1))], "at {millis}");
        for (x, y) in positions(other_face().rect()) {
            let camera_pixel = opaque(pixel(&camera, x, y));
            let got = output_pixel(&output, x, y);
            assert_eq!(got, camera_pixel, "({x}, {y}) at {millis}");
        }
    }
}

/// Nothing ready after the hold's first mask. The face masked at 0 and 33
/// ms (the commit at 0 places the first mask; 33 is the first marked plan
/// and the last live one); then nothing every 33 ms with the face detected:
/// the picture stands on the last kept frame while the stand's bound runs
/// (with either cover), and the first live frame past it, and the one
/// after, leave the face as the frame is and report it.
#[test]
fn mask_hold_after_the_first_mask_leaves_the_face_as_the_frame_when_model_returns_nothing() {
    let camera = pattern(size(64, 36));
    let other = other_camera(camera.size());
    let faces = [face()];
    let mut slot = uniform(camera.size(), [0; 4]);

    for mut rig in [Rig::drawing(&camera), Rig::new(&camera)] {
        rig.step(&camera, 0, Ok(&faces), ready, Some(&mut slot));
        let live = rig
            .step(&camera, 33, Ok(&faces), ready, Some(&mut slot))
            .unwrap();
        assert!(!live.left_undrawn(), "premise: the face masked");
        let kept = pixels(&live);
        let output = rig
            .step(&other, 66, Ok(&faces), nothing, Some(&mut slot))
            .unwrap();
        assert!(rig.plan.stand().is_some(), "the policy asked no stand");
        assert!(output.stood(), "drawn, not stood");
        assert!(!output.stood_with_undrawn());
        assert_eq!(output.policy(), PolicyOutput::Covered);
        assert!(pixels(&output) == kept);
    }

    let mut rig = Rig::drawing(&camera);
    rig.step(&camera, 0, Ok(&faces), ready, Some(&mut slot));
    rig.step(&camera, 33, Ok(&faces), ready, Some(&mut slot));
    let mut stood_before = false;
    let mut past_the_bound = None;
    for millis in (66..=20_000).step_by(33) {
        let output = rig
            .step(&camera, millis, Ok(&faces), nothing, Some(&mut slot))
            .unwrap();
        let asks = rig.plan.stand().is_some();
        if stood_before && !asks {
            past_the_bound = Some(millis);
            assert_eq!(output.policy(), PolicyOutput::Covered, "at {millis}");
            assert!(!output.stood(), "at {millis}");
            assert!(output.left_undrawn(), "not reported at {millis}");
            assert!(pixels(&output) == camera_pixels(&camera), "drawn over");
            break;
        }
        stood_before = asks;
    }
    let Some(past) = past_the_bound else {
        panic!("no stand, or the stand never ended");
    };
    let output = rig
        .step(&camera, past + 33, Ok(&faces), nothing, Some(&mut slot))
        .unwrap();
    assert_eq!(rig.plan.stand(), None, "premise: live");
    assert!(output.left_undrawn(), "the next frame");
    assert!(pixels(&output) == camera_pixels(&camera), "the next frame");
}

/// An unconfirmed face clear of [`face`]'s held region: more than two and
/// a half box widths away.
fn other_face() -> FaceTrack {
    let point = LandmarkPoint { x: 49, y: 15 };
    let landmarks = FaceLandmarks {
        right_eye: point,
        left_eye: point,
        nose_tip: point,
        mouth_right: point,
        mouth_left: point,
    };
    FaceTrack::new(
        TrackId(2),
        rect(44, 10, 10, 12),
        0.9,
        Observation::Detected(landmarks),
    )
    .unwrap()
    .with_confirmed(false)
}

/// An error from the landmark model, or from the detector (a timeout),
/// after masked live frames: the neutral frame at once; the frames after it
/// never stand on the frame kept before the error.
#[test]
fn mask_hold_sends_neutral_frame_when_model_errors_or_times_out() {
    let camera = pattern(size(64, 36));
    let other = other_camera(camera.size());
    let faces = [face()];
    let timed_out = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Restart,
    };
    let mut slot = uniform(camera.size(), [0; 4]);
    let cases = [false, true]
        .into_iter()
        .flat_map(|fails| [(fails, false), (fails, true)]);
    for (detector_fails, drawing) in cases {
        let mut rig = if drawing {
            Rig::drawing(&camera)
        } else {
            Rig::new(&camera)
        };
        rig.step(&camera, 0, Ok(&faces), ready, Some(&mut slot));
        rig.step(&camera, 33, Ok(&faces), ready, Some(&mut slot));
        let (inference, answer): (Result<&[FaceTrack], _>, Answer) = if detector_fails {
            (Err(timed_out), ready)
        } else {
            (Ok(&faces), landmark_error)
        };
        let output = rig
            .step(&other, 66, inference, answer, Some(&mut slot))
            .unwrap();
        assert!(output.is_neutral());
        assert!(pixels(&output).iter().all(|px| *px == NEUTRAL));
        for millis in (99..700).step_by(33) {
            let output = rig
                .step(&other, millis, Ok(&faces), nothing, Some(&mut slot))
                .unwrap();
            assert!(!output.stood(), "stood at {millis} on a pre-error frame");
            assert_eq!(output.fallback(), None, "at {millis}");
            assert_eq!(output.policy(), PolicyOutput::Covered, "at {millis}");
            if drawing {
                // The error dropped the hold and its first mask: the blur is
                // back until a mask is placed again.
                assert!(!output.left_undrawn(), "left undrawn at {millis}");
                assert_no_camera_pixel(&output, &other, face().rect());
            }
        }
    }
    // With a face that does not count in view: the neutral frame at once,
    // as with the confirmed face alone.
    let both = [face(), other_face()];
    for detector_fails in [false, true] {
        let mut rig = Rig::new(&camera);
        rig.step(&camera, 0, Ok(&faces), ready, Some(&mut slot));
        rig.step(&camera, 33, Ok(&both), ready, Some(&mut slot));
        let (inference, answer): (Result<&[FaceTrack], _>, Answer) = if detector_fails {
            (Err(timed_out), ready)
        } else {
            (Ok(&both), landmark_error)
        };
        let output = rig
            .step(&other, 66, inference, answer, Some(&mut slot))
            .unwrap();
        assert!(output.is_neutral());
        assert!(pixels(&output).iter().all(|px| *px == NEUTRAL));
    }
}

/// Frame 0 composed (blurred: nothing ready); frame 33 planned masked and
/// dropped; frame 66 lapses and asks to stand from 33: the frame kept at 0
/// is older than that, so the plan is drawn.
#[test]
fn dropped_clean_pair_never_stands_on_a_frame_before_not_before() {
    let camera = pattern(size(64, 36));
    let other = other_camera(camera.size());
    let faces = [face()];
    let mut slot = uniform(camera.size(), [0; 4]);
    let mut rig = Rig::new(&camera);
    rig.step(&camera, 0, Ok(&faces), nothing, Some(&mut slot));
    rig.step(&camera, 33, Ok(&faces), ready, None);
    let output = rig
        .step(&other, 66, Ok(&faces), nothing, Some(&mut slot))
        .unwrap();
    assert_eq!(
        rig.plan.stand().map(|r| r.not_before),
        Some(at(33)),
        "the scenario needs a request from 33"
    );
    assert!(!output.stood(), "stood on a frame from before not_before");
    assert_eq!(output.fallback(), None);
}

/// Frame 0 composed masked (kept); frame 33's landmark error and frame
/// 66's masked live plan both dropped; frame 99 lapses: the request's
/// `not_before` is 66, after the kept frame, so the plan is drawn.
#[test]
fn no_stand_on_a_pre_error_kept_frame_when_the_neutral_pair_was_dropped() {
    let camera = pattern(size(64, 36));
    let other = other_camera(camera.size());
    let faces = [face()];
    let mut slot = uniform(camera.size(), [0; 4]);
    let mut rig = Rig::new(&camera);
    rig.step(&camera, 0, Ok(&faces), ready, Some(&mut slot));
    rig.step(&camera, 33, Ok(&faces), landmark_error, None);
    assert_eq!(rig.plan.policy(), PolicyOutput::Neutral);
    rig.step(&camera, 66, Ok(&faces), ready, None);
    let output = rig
        .step(&other, 99, Ok(&faces), nothing, Some(&mut slot))
        .unwrap();
    assert!(rig.plan.stand().is_some(), "the scenario needs a request");
    assert!(!output.stood(), "stood on the frame kept before the error");
    assert_eq!(output.fallback(), None);
}

/// A stated cost of ADR-0004's amendment of 2026-12-21: the policy's bit
/// records a mask PLANNED, not one drawn or sent. Frame 0 blurred and sent;
/// frame 33 plans the hold's first mask and its pair is dropped; frame 66,
/// with nothing ready, cannot stand (no kept frame from 33 on) and is drawn
/// live with the face left as the frame, though no mask was ever sent.
#[test]
fn a_dropped_first_mask_pair_is_followed_by_a_bare_face_with_no_mask_ever_sent() {
    let camera = pattern(size(64, 36));
    let other = other_camera(camera.size());
    let faces = [face()];
    let mut slot = uniform(camera.size(), [0; 4]);
    let mut rig = Rig::drawing(&camera);
    let blurred = rig
        .step(&camera, 0, Ok(&faces), nothing, Some(&mut slot))
        .unwrap();
    assert!(!blurred.left_undrawn(), "premise: blurred");
    assert_no_camera_pixel(&blurred, &camera, face().rect());
    rig.step(&camera, 33, Ok(&faces), ready, None);
    let output = rig
        .step(&other, 66, Ok(&faces), nothing, Some(&mut slot))
        .unwrap();
    assert!(rig.plan.stand().is_some(), "premise: a stand request");
    assert!(!output.stood(), "stood");
    assert_eq!(output.policy(), PolicyOutput::Covered);
    assert!(output.left_undrawn(), "not left as the frame");
    assert!(pixels(&output) == camera_pixels(&other), "drawn over");
}

/// The same stated cost when the cover refuses the hold's first mask (here
/// it has no pose to place it by): the policy's bit records a mask planned,
/// not one drawn or sent. Frame 0 plans the first mask and the cover blurs
/// it instead; frame 33's mask, refused again, is left as the frame.
#[test]
fn a_first_mask_the_cover_refuses_is_followed_by_a_bare_face() {
    let camera = pattern(size(64, 36));
    let faces = [face()];
    let mut slot = uniform(camera.size(), [0; 4]);
    let mut rig = Rig {
        pose: None,
        ..Rig::drawing(&camera)
    };
    let refused = rig
        .step(&camera, 0, Ok(&faces), ready, Some(&mut slot))
        .unwrap();
    assert!(
        matches!(rig.plan.regions()[0].draw(), RegionDraw::Mask(_)),
        "premise: the first mask planned"
    );
    assert!(
        refused.blurred_instead_of_mask(),
        "premise: refused, blurred"
    );
    assert_no_camera_pixel(&refused, &camera, face().rect());
    let output = rig
        .step(&camera, 33, Ok(&faces), ready, Some(&mut slot))
        .unwrap();
    assert_eq!(output.policy(), PolicyOutput::Covered);
    assert!(!output.stood());
    assert!(output.left_undrawn(), "not left as the frame");
    assert!(pixels(&output) == camera_pixels(&camera), "drawn over");
}

/// After the hold's first mask, a face that is held (not detected in this
/// frame, within the grace period) has its enlarged region left as the
/// frame (ADR-0004's amendment of 2026-12-21). Face 1 masked from frame 0;
/// face 2 (a confirmed copy of `other_face`) never masked; at 66 face 2 is
/// not detected while face 1 stays masked, so the plan is live.
#[test]
fn after_the_first_mask_a_held_face_s_enlarged_region_is_left_as_the_frame() {
    let camera = pattern(size(64, 36));
    let mut slot = uniform(camera.size(), [0; 4]);
    let both = [face(), other_face().with_confirmed(true)];
    let mut rig = Rig::drawing(&camera);
    rig.step(&camera, 0, Ok(&both), first_only, Some(&mut slot));
    rig.step(&camera, 33, Ok(&both), first_only, Some(&mut slot));
    let output = rig
        .step(&camera, 66, Ok(&[face()]), first_only, Some(&mut slot))
        .unwrap();
    assert_eq!(rig.plan.stand(), None, "premise: live");
    let held = rig
        .plan
        .regions()
        .iter()
        .find(|r| r.track() == Some(TrackId(2)))
        .copied();
    let Some(held) = held else {
        panic!("premise: face 2 held");
    };
    assert_eq!(held.draw(), RegionDraw::Blur, "premise");
    assert!(held.landmarks().is_none(), "premise: not detected");
    let detected = other_face().rect();
    assert!(
        held.rect().width > detected.width && held.rect().height > detected.height,
        "premise: enlarged"
    );
    assert!(output.left_undrawn(), "not reported");
    // Face 1's mask is placed by its pose and may reach into the held
    // region: the reference is the same run with face 2 never in view, so
    // every pixel of the held region is what face 1's frame alone gives
    // there (the camera's, or face 1's mask over it).
    let mut alone = Rig::drawing(&camera);
    let mut other_slot = uniform(camera.size(), [0; 4]);
    for millis in [0, 33] {
        alone.step(
            &camera,
            millis,
            Ok(&[face()]),
            first_only,
            Some(&mut other_slot),
        );
    }
    let reference = alone
        .step(
            &camera,
            66,
            Ok(&[face()]),
            first_only,
            Some(&mut other_slot),
        )
        .unwrap();
    let width = camera.size().width();
    let (got, want) = (pixels(&output), pixels(&reference));
    let mut camera_seen = 0;
    for (x, y) in positions(held.rect()) {
        let i = (y * width + x) as usize;
        assert_eq!(got[i], want[i], "({x}, {y})");
        camera_seen += usize::from(got[i] == opaque(pixel(&camera, x, y)));
    }
    assert!(
        camera_seen > 0,
        "no pixel of the held region is the camera's"
    );
}
