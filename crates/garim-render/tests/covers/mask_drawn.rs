// SPDX-License-Identifier: GPL-3.0-or-later
//! The health mask drawn by `FrameCover` under the hold (ADR-0025 and the
//! hand-off design D5): with the dental shape unless a test names one of
//! `hooks`' synthetic shapes (none of them a drawing of a face), at
//! 160x90, through `compose`, so the report a cover makes
//! (`OutputFrame::blurred_instead_of_mask`) is checked with the pixels.
//!
//! A pixel the mask covers fully (all four sub-samples) is the mask's own
//! colour whatever lies beneath, so "opaque" below means: the same in a
//! frame drawn over an all-black camera and one over an all-white camera.

use garim_core::test_support::{
    fake_plan, fake_plan_standing, fixed_generation, region_drawn, set_mask_light, set_mask_pose,
};
use garim_core::{
    CoverMargin, CoverPlan, CoverPolicy, CoverRegion, FaceLandmarks, FaceLostSetting, FacePose,
    FaceTrack, Fallback, Frame, FrameBuffer, FrameSize, LandmarkPoint, Observation, OutputLoan,
    PersonSignal, PixelRect, PolicyConfig, PolicyInput, PolicyOutput, Recovery, RegionDraw, Slot,
    Stage, StageError, TrackId, compose,
};
use garim_render::hooks::{sliver_shape, too_much_work_shape};
use garim_render::{Bgr, FrameCover, MASK_WHITE, MaskShape, MaskTestPoints, RenderSettings};

use crate::common::*;
use crate::hold::mask_hold;

const FIRST: RegionDraw = RegionDraw::Mask(Slot::First);
const SECOND: RegionDraw = RegionDraw::Mask(Slot::Second);
const BLUR: RegionDraw = RegionDraw::Blur;

fn frame_size() -> FrameSize {
    size(160, 90)
}

/// A cover with the hold switched on and `shape` to draw masks with.
fn cover_drawing(shape: Option<MaskShape>) -> FrameCover {
    cover(frame_size(), mask_hold()).with_mask(shape).unwrap()
}

fn dental() -> FrameCover {
    cover_drawing(MaskShape::dental())
}

fn three_panel() -> FrameCover {
    cover_drawing(MaskShape::three_panel())
}

/// `dental()` with the mask drawn in `colour`, given to `new` before the
/// shape is given to `with_mask`.
fn dental_in(colour: Bgr) -> FrameCover {
    cover(
        frame_size(),
        RenderSettings {
            colour,
            ..mask_hold()
        },
    )
    .with_mask(MaskShape::dental())
    .unwrap()
}

/// `dental_in` with the three-panel shape.
fn three_panel_in(colour: Bgr) -> FrameCover {
    cover(
        frame_size(),
        RenderSettings {
            colour,
            ..mask_hold()
        },
    )
    .with_mask(MaskShape::three_panel())
    .unwrap()
}

fn white_dental() -> FrameCover {
    dental_in(MASK_WHITE)
}

fn blue_dental() -> FrameCover {
    dental_in(swatch(BLUE))
}

/// The app's swatches as R, G, B hex (`garim-app`'s `Swatch::bgr`); only
/// White is tied to the app, by its test `the_white_swatch_is_the_masks_white`.
const WHITE: u32 = 0xf7f8f9;
const BEIGE: u32 = 0xe2cfb5;
const PINK: u32 = 0xf3bfcb;
const BLUE: u32 = 0x4c7fd6;
const SKY: u32 = 0xa7d4f2;
const BLACK: u32 = 0x26282b;

fn swatch(hex: u32) -> Bgr {
    Bgr {
        red: (hex >> 16) as u8,
        green: (hex >> 8) as u8,
        blue: hex as u8,
    }
}

/// A turn about the vertical axis by `degrees`, then about the horizontal
/// one by `pitch`.
fn turned(degrees: f32, pitch: f32, translation: [f32; 3], scale: f32) -> FacePose {
    let (s, c) = degrees.to_radians().sin_cos();
    let (p, q) = pitch.to_radians().sin_cos();
    let yaw = [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]];
    let tilt = [[1.0, 0.0, 0.0], [0.0, q, -p], [0.0, p, q]];
    let rotation = std::array::from_fn(|i| {
        std::array::from_fn(|j| (0..3).map(|k| tilt[i][k] * yaw[k][j]).sum())
    });
    FacePose::new(rotation, translation, scale).unwrap()
}

fn yawed(degrees: f32, translation: [f32; 3]) -> FacePose {
    turned(degrees, 0.0, translation, 1.0)
}

fn drawn_as(rect: PixelRect, draw: RegionDraw) -> CoverRegion {
    region_drawn(rect, None, None, draw).unwrap()
}

/// A `Covered` plan for the frame of `camera` with `regions` and the
/// slots' poses.
fn plan_for(
    camera: &FrameBuffer,
    regions: &[CoverRegion],
    poses: &[(Slot, FacePose)],
) -> CoverPlan {
    let mut plan = fake_plan(frame(camera).stamp(), PolicyOutput::Covered, regions);
    for (slot, pose) in poses {
        set_mask_pose(&mut plan, *slot, *pose);
    }
    plan
}

/// What `compose` sent, read out of the output frame.
struct Sent {
    pixels: Vec<[u8; 4]>,
    blurred_instead_of_mask: bool,
    fallback: Option<Fallback>,
    stood: bool,
}

fn compose_on(cover: &mut FrameCover, input: Frame<'_>, plan: &CoverPlan) -> Sent {
    let mut slot = uniform(input.size(), [0; 4]);
    let output = compose(
        input,
        plan,
        &PolicyConfig::default(),
        cover,
        OutputLoan::new(slot.frame_mut()),
    );
    let (bytes, stride) = output.plane();
    let (width, height) = (
        output.size().width() as usize,
        output.size().height() as usize,
    );
    let pixels = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| bytes[y * stride + 4 * x..][..4].try_into().unwrap())
        .collect();
    Sent {
        pixels,
        blurred_instead_of_mask: output.blurred_instead_of_mask(),
        fallback: output.fallback(),
        stood: output.stood(),
    }
}

fn sent(cover: &mut FrameCover, camera: &FrameBuffer, plan: &CoverPlan) -> Sent {
    compose_on(cover, frame(camera), plan)
}

/// Which pixels `plan` draws opaque with a fresh cover made by `make`.
fn opaque_set(make: fn() -> FrameCover, plan: &CoverPlan) -> Vec<bool> {
    let black = sent(&mut make(), &uniform(frame_size(), [0, 0, 0, 0xFF]), plan);
    let white = sent(&mut make(), &uniform(frame_size(), [0xFF; 4]), plan);
    black
        .pixels
        .iter()
        .zip(&white.pixels)
        .map(|(b, w)| b == w)
        .collect()
}

/// `drawn` is a frame drawn with masks, the one of `top` last (on top):
/// at every pixel `top` draws opaque alone, `drawn` equals `top` drawn
/// alone; and at some pixel `under` alone is opaque too and differs.
fn assert_on_top(
    drawn: &Sent,
    top: &[CoverRegion],
    top_pose: (Slot, FacePose),
    under: &[CoverRegion],
    under_pose: (Slot, FacePose),
) {
    let camera = pattern(frame_size());
    let top_plan = plan_for(&camera, top, &[top_pose]);
    let under_plan = plan_for(&camera, under, &[under_pose]);
    let top_alone = sent(&mut dental(), &camera, &top_plan);
    let under_alone = sent(&mut dental(), &camera, &under_plan);
    let top_opaque = opaque_set(dental, &top_plan);
    let under_opaque = opaque_set(dental, &under_plan);
    let mut contested = 0;
    for (i, &opaque) in top_opaque.iter().enumerate() {
        if !opaque {
            continue;
        }
        assert_eq!(
            drawn.pixels[i], top_alone.pixels[i],
            "pixel {i}: not the top mask's"
        );
        if under_opaque[i] && under_alone.pixels[i] != top_alone.pixels[i] {
            contested += 1;
        }
    }
    assert!(
        contested > 20,
        "the masks overlap at only {contested} told-apart pixels"
    );
}

/// The mandatory "model returns nothing": a `Mask` region for which the
/// plan holds no pose is drawn as the same plan drawn `Blur`, byte for
/// byte, and reported.
#[test]
fn mask_draw_follows_cover_policy_when_model_returns_nothing() {
    let camera = pattern(frame_size());
    let area = rect(50, 15, 60, 60);
    let masked = sent(
        &mut dental(),
        &camera,
        &plan_for(&camera, &[drawn_as(area, FIRST)], &[]),
    );
    let blurred = sent(
        &mut dental(),
        &camera,
        &plan_for(&camera, &[drawn_as(area, BLUR)], &[]),
    );
    assert!(masked.pixels == blurred.pixels, "not the region's blur");
    assert!(masked.blurred_instead_of_mask, "not reported");
    assert_eq!(masked.fallback, None);
}

fn face_track() -> FaceTrack {
    let point = LandmarkPoint { x: 80, y: 45 };
    let landmarks = FaceLandmarks {
        right_eye: point,
        left_eye: point,
        nose_tip: point,
        mouth_right: point,
        mouth_left: point,
    };
    FaceTrack::new(
        TrackId(1),
        rect(60, 25, 40, 40),
        0.9,
        Observation::Detected(landmarks),
    )
    .unwrap()
}

/// The mandatory "model errors or reports a timeout": the policy's plan
/// for a landmark `Err` is `Neutral` even with poses given, and `compose`
/// sends the neutral frame without calling the cover (`NeutralPolicy`).
/// The draw's own `Err` is the unit test of the same name in
/// `frame_cover.rs`.
#[test]
fn mask_draw_sends_neutral_frame_when_model_errors_or_times_out() {
    let camera = pattern(frame_size());
    let input = camera.frame(fixed_generation(1), 1, at(0));
    let mut policy = CoverPolicy::new();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let faces = [face_track()];
    let policy_input = PolicyInput {
        stamp: input.stamp(),
        inference: Ok(&faces),
        person: PersonSignal::Present,
        face_lost: FaceLostSetting::StrongBlur,
        margin: CoverMargin::Generous,
        covering: garim_core::Covering::On,
        unreported_low: false,
    };
    let config = PolicyConfig::default();
    let token = policy.observe(&policy_input, &config, &mut plan);
    let timed_out = StageError {
        stage: Stage::Pose,
        recovery: Recovery::Retry,
    };
    let pose = yawed(0.0, [0.0, 0.0, -40.0]);
    token.plan_with_poses(Err(timed_out), [Some(pose), Some(pose)]);
    assert_eq!(plan.policy(), PolicyOutput::Neutral);
    let output = compose_on(&mut dental(), input, &plan);
    assert_eq!(output.fallback, Some(Fallback::NeutralPolicy));
    assert!(
        output
            .pixels
            .iter()
            .all(|px| *px == [0x80, 0x80, 0x80, 0xFF])
    );
}

/// A `Mask` region whose mask `prepare_mask` refuses with `pose` under
/// `cover` is drawn as its region's blur, and reported.
fn assert_refused_draws_blur(mut cover: FrameCover, mut reference: FrameCover, pose: FacePose) {
    let camera = pattern(frame_size());
    let area = rect(50, 15, 60, 60);
    let masked = sent(
        &mut cover,
        &camera,
        &plan_for(&camera, &[drawn_as(area, FIRST)], &[(Slot::First, pose)]),
    );
    let blurred = sent(
        &mut reference,
        &camera,
        &plan_for(&camera, &[drawn_as(area, BLUR)], &[]),
    );
    assert!(masked.pixels == blurred.pixels, "not the region's blur");
    assert!(masked.blurred_instead_of_mask, "not reported");
    assert_eq!(masked.fallback, None);
}

#[test]
fn a_mask_not_posed_draws_its_region_blur() {
    // Behind the camera: `pose_mask` places no vertex.
    assert_refused_draws_blur(dental(), dental(), yawed(0.0, [0.0, 0.0, 10.0]));
}

#[test]
fn a_mask_outside_the_frame_draws_its_region_blur() {
    assert_refused_draws_blur(dental(), dental(), yawed(0.0, [500.0, 0.0, -40.0]));
}

#[test]
fn too_much_work_draws_its_region_blur() {
    let cover = cover_drawing(too_much_work_shape());
    assert_refused_draws_blur(cover, dental(), yawed(0.0, [0.0, 0.0, -20.0]));
}

/// The sliver's narrow pose: no pixel fully covered, edge pixels and a
/// cord drawn.
fn sliver_at(x_cm: f32) -> FacePose {
    turned(0.0, 0.0, [x_cm, 0.0, -20.0], 1.0)
}

/// The sliver's wide pose: about 15 pixels wide, the frame's full height.
fn wide_sliver() -> FacePose {
    turned(0.0, 0.0, [0.0, 0.0, -20.0], 400.0)
}

fn sliver_cover() -> FrameCover {
    cover_drawing(sliver_shape())
}

/// The first slot's sliver draws no fully covered pixel; its region is
/// the larger, so it is drawn over the second slot's wide mask, and its
/// cord runs over a `Blur` region. The frame equals, byte for byte, the
/// same plan drawn with the first slot's region `Blur`: no edge pixel or
/// cord of it stays, and the other mask is drawn as it was.
#[test]
fn an_empty_mask_is_redrawn_as_its_region_blur() {
    let camera = pattern(frame_size());
    let (sliver, wide, blur) = (
        rect(55, 15, 50, 60),
        rect(70, 30, 20, 30),
        rect(85, 35, 20, 20),
    );
    let poses = [(Slot::First, sliver_at(0.0)), (Slot::Second, wide_sliver())];
    let masked = [
        drawn_as(sliver, FIRST),
        drawn_as(wide, SECOND),
        drawn_as(blur, BLUR),
    ];
    let expected = [
        drawn_as(sliver, BLUR),
        drawn_as(wide, SECOND),
        drawn_as(blur, BLUR),
    ];
    let drawn = sent(
        &mut sliver_cover(),
        &camera,
        &plan_for(&camera, &masked, &poses),
    );
    let reference = sent(
        &mut sliver_cover(),
        &camera,
        &plan_for(&camera, &expected, &poses[1..]),
    );
    assert!(
        drawn.pixels == reference.pixels,
        "a trace of the empty mask, or the other mask lost"
    );
    assert!(drawn.blurred_instead_of_mask, "not reported");
    assert!(
        !reference.blurred_instead_of_mask,
        "the wide mask must be drawn"
    );
}

/// Two masks that each draw no fully covered pixel end, after two
/// redraws, in the frame with both regions blurred.
#[test]
fn two_empty_masks_end_in_two_redraws_all_blur() {
    let camera = pattern(frame_size());
    let (left, right) = (rect(50, 15, 35, 60), rect(75, 15, 40, 60));
    let poses = [
        (Slot::First, sliver_at(-1.0)),
        (Slot::Second, sliver_at(1.0)),
    ];
    let drawn = sent(
        &mut sliver_cover(),
        &camera,
        &plan_for(
            &camera,
            &[drawn_as(left, FIRST), drawn_as(right, SECOND)],
            &poses,
        ),
    );
    let reference = sent(
        &mut sliver_cover(),
        &camera,
        &plan_for(&camera, &[drawn_as(left, BLUR), drawn_as(right, BLUR)], &[]),
    );
    assert!(drawn.pixels == reference.pixels, "a mask left drawn");
    assert!(drawn.blurred_instead_of_mask, "not reported");
}

/// `with_mask(None)`, and a cover never given a shape: every `Mask`
/// region is blurred, and reported.
#[test]
fn a_frame_cover_without_a_shape_blurs_every_mask_region() {
    let camera = pattern(frame_size());
    let (a, b) = (rect(20, 15, 50, 60), rect(90, 15, 50, 60));
    let poses = [
        (Slot::First, yawed(0.0, [-3.0, 0.0, -40.0])),
        (Slot::Second, yawed(0.0, [3.0, 0.0, -40.0])),
    ];
    let masked = plan_for(&camera, &[drawn_as(a, FIRST), drawn_as(b, SECOND)], &poses);
    let reference = sent(
        &mut dental(),
        &camera,
        &plan_for(&camera, &[drawn_as(a, BLUR), drawn_as(b, BLUR)], &[]),
    );
    for mut cover in [cover_drawing(None), cover(frame_size(), mask_hold())] {
        let drawn = sent(&mut cover, &camera, &masked);
        assert!(
            drawn.pixels == reference.pixels,
            "a mask drawn without a shape"
        );
        assert!(drawn.blurred_instead_of_mask, "not reported");
    }
}

/// Of two `Mask` regions of one slot, the first gets the mask and the
/// second its blur.
#[test]
fn a_second_mask_region_of_one_slot_is_blurred() {
    let camera = pattern(frame_size());
    let (a, b) = (rect(50, 15, 60, 60), rect(5, 5, 30, 30));
    let poses = [(Slot::First, yawed(0.0, [0.0, 0.0, -40.0]))];
    let drawn = sent(
        &mut dental(),
        &camera,
        &plan_for(&camera, &[drawn_as(a, FIRST), drawn_as(b, FIRST)], &poses),
    );
    let reference = sent(
        &mut dental(),
        &camera,
        &plan_for(&camera, &[drawn_as(a, FIRST), drawn_as(b, BLUR)], &poses),
    );
    assert!(drawn.pixels == reference.pixels);
    assert!(drawn.blurred_instead_of_mask, "not reported");
    assert!(!reference.blurred_instead_of_mask);
}

/// Two overlapping faces' poses: `near` at 36 cm turned left, `far` at
/// 44 cm turned right.
fn near_and_far() -> (FacePose, FacePose) {
    (
        yawed(20.0, [-1.5, 0.0, -36.0]),
        yawed(-20.0, [1.5, 0.0, -44.0]),
    )
}

/// The mask of the larger region is on top, whichever slot holds it. The
/// larger region is given to the farther pose, so an order by the pose's
/// depth would put the other on top.
#[test]
fn the_smaller_mask_region_is_drawn_first() {
    let camera = pattern(frame_size());
    let (near, far) = near_and_far();
    let (small, large) = (rect(55, 20, 30, 30), rect(60, 15, 50, 50));
    for (near_slot, far_slot) in [(Slot::First, Slot::Second), (Slot::Second, Slot::First)] {
        let near_region = drawn_as(small, RegionDraw::Mask(near_slot));
        let far_region = drawn_as(large, RegionDraw::Mask(far_slot));
        let poses = [(near_slot, near), (far_slot, far)];
        let drawn = sent(
            &mut dental(),
            &camera,
            &plan_for(&camera, &[near_region, far_region], &poses),
        );
        assert!(!drawn.blurred_instead_of_mask);
        assert_on_top(
            &drawn,
            &[far_region],
            (far_slot, far),
            &[near_region],
            (near_slot, near),
        );
    }
}

/// On equal areas the first slot is drawn first: the second slot's mask
/// is on top, whichever pose it has.
#[test]
fn equal_region_areas_draw_the_first_slot_first() {
    let camera = pattern(frame_size());
    let (near, far) = near_and_far();
    let (a, b) = (rect(50, 15, 40, 40), rect(70, 25, 40, 40));
    for (first, second) in [(near, far), (far, near)] {
        let regions = [drawn_as(a, FIRST), drawn_as(b, SECOND)];
        let poses = [(Slot::First, first), (Slot::Second, second)];
        let drawn = sent(&mut dental(), &camera, &plan_for(&camera, &regions, &poses));
        assert_on_top(&drawn, &regions[1..], poses[1], &regions[..1], poses[0]);
    }
}

/// A region cut by the frame's edge is ordered by its clipped area: 60x60
/// unclipped (3,600) but 30x60 inside (1,800), it is drawn before a 45x45
/// region (2,025), which is on top. The stated cost of the area rule.
#[test]
fn a_face_cut_by_the_edge_is_ordered_by_its_clipped_region() {
    let camera = pattern(frame_size());
    let (near, far) = near_and_far();
    let (cut, inside) = (rect(130, 10, 60, 60), rect(55, 20, 45, 45));
    for (cut_slot, inside_slot) in [(Slot::First, Slot::Second), (Slot::Second, Slot::First)] {
        let cut_region = drawn_as(cut, RegionDraw::Mask(cut_slot));
        let inside_region = drawn_as(inside, RegionDraw::Mask(inside_slot));
        let poses = [(cut_slot, near), (inside_slot, far)];
        let drawn = sent(
            &mut dental(),
            &camera,
            &plan_for(&camera, &[cut_region, inside_region], &poses),
        );
        assert_on_top(
            &drawn,
            &[inside_region],
            (inside_slot, far),
            &[cut_region],
            (cut_slot, near),
        );
    }
}

/// A `Blur` region listed after a `Mask` region and over its mask is
/// drawn first: every opaque mask pixel is the mask's.
#[test]
fn region_blurs_are_drawn_before_any_mask() {
    let camera = pattern(frame_size());
    let pose = (Slot::First, yawed(0.0, [0.0, 0.0, -40.0]));
    let face = drawn_as(rect(50, 15, 60, 60), FIRST);
    let over = rect(60, 30, 50, 40);
    let drawn = sent(
        &mut dental(),
        &camera,
        &plan_for(&camera, &[face, drawn_as(over, BLUR)], &[pose]),
    );
    let alone_plan = plan_for(&camera, &[face], &[pose]);
    let alone = sent(&mut dental(), &camera, &alone_plan);
    let opaque = opaque_set(dental, &alone_plan);
    let width = frame_size().width() as usize;
    let mut under_blur = 0;
    for (i, _) in opaque.iter().enumerate().filter(|(_, o)| **o) {
        assert_eq!(drawn.pixels[i], alone.pixels[i], "pixel {i}");
        let (x, y) = ((i % width) as i32, (i / width) as i32);
        if (over.x..over.x + over.width as i32).contains(&x)
            && (over.y..over.y + over.height as i32).contains(&y)
        {
            under_blur += 1;
        }
    }
    assert!(
        under_blur > 50,
        "the blur region covers only {under_blur} mask pixels"
    );
}

/// The masked face's region keeps the camera picture wherever the mask
/// draws nothing (the eyes and forehead stay as they are).
#[test]
fn a_masked_faces_region_is_not_blurred_under_its_mask() {
    let camera = pattern(frame_size());
    let area = rect(40, 5, 80, 80);
    let pose = (Slot::First, yawed(0.0, [0.0, 0.0, -40.0]));
    let plan = plan_for(&camera, &[drawn_as(area, FIRST)], &[pose]);
    let drawn = sent(&mut dental(), &camera, &plan);
    let black = sent(
        &mut dental(),
        &uniform(frame_size(), [0, 0, 0, 0xFF]),
        &plan,
    );
    let white = sent(&mut dental(), &uniform(frame_size(), [0xFF; 4]), &plan);
    let width = frame_size().width();
    let mut bare = 0;
    for (x, y) in positions(area) {
        let i = (y * width + x) as usize;
        if black.pixels[i] == [0, 0, 0, 0xFF] && white.pixels[i] == [0xFF; 4] {
            assert_eq!(
                drawn.pixels[i],
                opaque(pixel(&camera, x, y)),
                "({x}, {y}) blurred"
            );
            bare += 1;
        }
    }
    assert!(
        bare > 1000,
        "only {bare} pixels of the region lie outside the mask"
    );
}

/// A plan of an earlier frame of the same generation, which `compose`
/// accepts within its age: no pose is given for this frame, so the
/// region is blurred and reported.
#[test]
fn a_plan_for_an_earlier_frame_draws_no_mask() {
    let camera = pattern(frame_size());
    let area = rect(50, 15, 60, 60);
    let later = camera.frame(fixed_generation(1), 1, at(33));
    let pose = (Slot::First, yawed(0.0, [0.0, 0.0, -40.0]));
    let masked = plan_for(&camera, &[drawn_as(area, FIRST)], &[pose]);
    let blurred = plan_for(&camera, &[drawn_as(area, BLUR)], &[]);
    let drawn = compose_on(&mut dental(), later, &masked);
    let reference = compose_on(&mut dental(), later, &blurred);
    assert_eq!(drawn.fallback, None, "compose must accept the earlier plan");
    assert!(
        drawn.pixels == reference.pixels,
        "a mask drawn from another frame's pose"
    );
    assert!(drawn.blurred_instead_of_mask, "not reported");
}

/// The box of the pixels a mask changed in frames drawn over the black
/// and the white camera, grown by 2 pixels and clipped to the frame: the
/// trust test is asked only there, since a pass far from every drawn pixel
/// cannot be a pixel's edge case (asking all 14,400 pixels of four poses
/// took 136 s in a debug build).
fn touched_box(on_black: &Sent, on_white: &Sent) -> PixelRect {
    let width = frame_size().width() as i32;
    let touched = on_black
        .pixels
        .iter()
        .zip(&on_white.pixels)
        .enumerate()
        .filter(|(_, (b, w))| **b != [0, 0, 0, 0xFF] || **w != [0xFF; 4])
        .map(|(i, _)| (i as i32 % width, i as i32 / width));
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for (x, y) in touched {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    assert!(x0 <= x1, "no mask drawn");
    let (x0, y0) = ((x0 - 2).max(0), (y0 - 2).max(0));
    let x1 = (x1 + 3).min(width);
    let y1 = (y1 + 3).min(frame_size().height() as i32);
    rect(x0, y0, (x1 - x0) as u32, (y1 - y0) as u32)
}

/// The product's agreement through the cover: every pixel for which the
/// trust test (`MaskShape::covers`, all three points on it) passes is
/// opaque in the frame `FrameCover` draws with the same shape, pose and
/// size, at turns up to 45 degrees.
#[test]
fn every_point_the_trust_test_passes_is_opaque_in_the_drawn_frame() {
    trust_test_passes_are_opaque(&MaskShape::dental().unwrap(), dental);
}

/// The same on the three-panel shape.
#[test]
fn every_point_the_trust_test_passes_is_opaque_in_the_three_panel_frame() {
    trust_test_passes_are_opaque(&MaskShape::three_panel().unwrap(), three_panel);
}

/// The checks of the tests above: `shape` is asked, a cover made by `make`
/// (with the same shape) draws.
fn trust_test_passes_are_opaque(shape: &MaskShape, make: fn() -> FrameCover) {
    let black = uniform(frame_size(), [0, 0, 0, 0xFF]);
    let white = uniform(frame_size(), [0xFF; 4]);
    let width = frame_size().width();
    for pose in [
        turned(0.0, 0.0, [0.0, 0.0, -40.0], 1.0),
        turned(25.0, 0.0, [-2.0, 1.0, -38.0], 1.0),
        turned(-45.0, 10.0, [2.0, -1.0, -42.0], 1.0),
        turned(30.0, -20.0, [0.0, 0.0, -35.0], 1.1),
    ] {
        let plan = plan_for(
            &black,
            &[drawn_as(rect(30, 0, 100, 90), FIRST)],
            &[(Slot::First, pose)],
        );
        let on_black = sent(&mut make(), &black, &plan);
        let on_white = sent(&mut make(), &white, &plan);
        assert!(!on_black.blurred_instead_of_mask);
        let mut passed = 0;
        for (x, y) in positions(touched_box(&on_black, &on_white)) {
            let p = [x as f32, y as f32];
            let points = MaskTestPoints {
                nose_tip: p,
                mouth_right: p,
                mouth_left: p,
            };
            if shape.covers(&pose, frame_size(), &points) {
                let i = (y * width + x) as usize;
                assert_eq!(
                    on_black.pixels[i], on_white.pixels[i],
                    "({x}, {y}) passes the test, not drawn opaque"
                );
                passed += 1;
            }
        }
        assert!(passed > 100, "only {passed} pixels pass");
    }
}

/// A frame stood on is the kept live frame, which holds the drawn mask.
#[test]
fn the_kept_frame_for_a_stand_holds_the_drawn_mask() {
    let camera = pattern(frame_size());
    let area = rect(50, 15, 60, 60);
    let pose = (Slot::First, yawed(0.0, [0.0, 0.0, -40.0]));
    let mut cover = dental();
    let live = sent(
        &mut cover,
        &camera,
        &plan_for(&camera, &[drawn_as(area, FIRST)], &[pose]),
    );
    let blurred = sent(
        &mut dental(),
        &camera,
        &plan_for(&camera, &[drawn_as(area, BLUR)], &[]),
    );
    assert!(live.pixels != blurred.pixels, "no mask drawn live");
    let other = uniform(frame_size(), [9, 99, 199, 0xFF]);
    let next = other.frame(fixed_generation(1), 1, at(33));
    let standing = fake_plan_standing(
        next.stamp(),
        PolicyOutput::Covered,
        &[drawn_as(area, FIRST)],
        at(0),
    );
    let stood = compose_on(&mut cover, next, &standing);
    assert!(stood.stood, "drawn, not stood");
    assert!(!stood.blurred_instead_of_mask);
    assert!(
        stood.pixels == live.pixels,
        "the stood frame is not the kept masked one"
    );
}

// --- the picked colour ---

/// One face, masked, ahead at 40 cm.
fn one_face_plan(camera: &FrameBuffer) -> CoverPlan {
    plan_for(
        camera,
        &[drawn_as(rect(50, 15, 60, 60), FIRST)],
        &[(Slot::First, yawed(0.0, [0.0, 0.0, -40.0]))],
    )
}

/// The mean 8-bit luma of the pixels `opaque` marks, left of column 78
/// and right of column 82 (the mask of `one_face_plan` is centred on
/// column 80).
fn halves(sent: &Sent, opaque: &[bool]) -> (f64, f64) {
    let width = frame_size().width() as usize;
    let (mut left, mut right) = ((0.0, 0.0), (0.0, 0.0));
    for (i, [b, g, r, _]) in sent.pixels.iter().enumerate() {
        let luma = 0.0722 * f64::from(*b) + 0.7152 * f64::from(*g) + 0.2126 * f64::from(*r);
        let side = match i % width {
            x if opaque[i] && x < 78 => &mut left,
            x if opaque[i] && x > 82 => &mut right,
            _ => continue,
        };
        *side = (side.0 + luma, side.1 + 1.0);
    }
    (left.0 / left.1, right.0 / right.1)
}

/// The scene light's sign from the plan to the pixels: the plan's light at
/// +0.25 (lit from the picture's right) makes the mask's right half
/// brighter than at 0 and than its own left half; at -0.25 the reverse.
#[test]
fn a_positive_value_brightens_the_masks_right_half() {
    let camera = pattern(frame_size());
    let drawn_at = |x: f32| {
        let mut plan = one_face_plan(&camera);
        set_mask_light(&mut plan, x);
        sent(&mut white_dental(), &camera, &plan)
    };
    let opaque = opaque_set(white_dental, &one_face_plan(&camera));
    let (left_0, right_0) = halves(&drawn_at(0.0), &opaque);
    let (left_plus, right_plus) = halves(&drawn_at(0.25), &opaque);
    let (left_minus, right_minus) = halves(&drawn_at(-0.25), &opaque);
    assert!(right_plus > right_0 + 1.0, "{right_plus} {right_0}");
    assert!(right_plus > left_plus + 1.0, "{right_plus} {left_plus}");
    assert!(left_minus > left_0 + 1.0, "{left_minus} {left_0}");
    assert!(left_minus > right_minus + 1.0, "{left_minus} {right_minus}");
}

/// Which pixels `plan` leaves alone with a fresh cover made by `make`:
/// the camera's own value over an all-black and an all-white camera.
fn untouched_set(make: fn() -> FrameCover, plan: &CoverPlan) -> Vec<bool> {
    let black = sent(&mut make(), &uniform(frame_size(), [0, 0, 0, 0xFF]), plan);
    let white = sent(&mut make(), &uniform(frame_size(), [0xFF; 4]), plan);
    black
        .pixels
        .iter()
        .zip(&white.pixels)
        .map(|(b, w)| *b == [0, 0, 0, 0xFF] && *w == [0xFF; 4])
        .collect()
}

/// The colour given to `new` is drawn, though the shape is given after it
/// by `with_mask`: the mask differs from White's wherever it is opaque,
/// and nothing it leaves alone moves.
#[test]
fn mask_takes_the_colour_given_to_new() {
    let camera = pattern(frame_size());
    let plan = one_face_plan(&camera);
    let white = sent(&mut white_dental(), &camera, &plan);
    let blue = sent(&mut blue_dental(), &camera, &plan);
    let opaque = opaque_set(white_dental, &plan);
    let untouched = untouched_set(white_dental, &plan);
    let mut inside = 0;
    for (i, (w, b)) in white.pixels.iter().zip(&blue.pixels).enumerate() {
        if opaque[i] {
            assert_ne!(w, b, "pixel {i} inside the mask");
            inside += 1;
        }
        if untouched[i] {
            assert_eq!(w, b, "pixel {i} outside the mask");
        }
    }
    assert!(inside > 300, "{inside}");
}

/// The sRGB decode, written out here apart from the product's table.
fn decode(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// 블루 through `FrameCover`: blue over red at every opaque pixel, and red
/// against White's red (both decoded from the bytes) under the midpoint
/// between the decoded ratio of 0x4c to 0xf7 (0.07) and the ratio an
/// undecoded `v / 255` gives (0.31). A swap of the byte order fails both.
#[test]
fn a_blue_mask_through_the_frame_cover_is_bluer_than_red() {
    let camera = pattern(frame_size());
    let plan = one_face_plan(&camera);
    let white = sent(&mut white_dental(), &camera, &plan);
    let blue = sent(&mut blue_dental(), &camera, &plan);
    let opaque = opaque_set(blue_dental, &plan);
    let (mut blue_red, mut white_red, mut count) = (0.0, 0.0, 0);
    for (i, (w, b)) in white.pixels.iter().zip(&blue.pixels).enumerate() {
        if opaque[i] {
            assert!(b[0] > b[2], "pixel {i}: {b:?}");
            blue_red += decode(b[2]);
            white_red += decode(w[2]);
            count += 1;
        }
    }
    assert!(count > 300, "{count}");
    let measured = blue_red / white_red;
    let decoded = decode(0x4c) / decode(0xf7);
    let undecoded = f64::from(0x4c_u8) / f64::from(0xf7_u8);
    let margin = (decoded + undecoded) / 2.0;
    assert!(
        measured < margin,
        "{measured} against {decoded} and {undecoded}"
    );
}

/// A colour picked under the hold shows on the next frame: the kept frame
/// of the old colour is not stood on, and the frame drawn is the new
/// colour's.
#[test]
fn a_colour_change_shows_on_the_next_frame_and_forgets_the_kept_one() {
    let camera = pattern(frame_size());
    let area = rect(50, 15, 60, 60);
    let pose = yawed(0.0, [0.0, 0.0, -40.0]);
    let mut cover = dental();
    let old = sent(&mut cover, &camera, &one_face_plan(&camera));
    cover.set_settings(RenderSettings {
        colour: swatch(PINK),
        ..mask_hold()
    });
    let next = camera.frame(fixed_generation(1), 1, at(33));
    let mut standing = fake_plan_standing(
        next.stamp(),
        PolicyOutput::Covered,
        &[drawn_as(area, FIRST)],
        at(0),
    );
    set_mask_pose(&mut standing, Slot::First, pose);
    let got = compose_on(&mut cover, next, &standing);
    assert!(!got.stood, "stood on the frame of the old colour");
    assert!(got.pixels != old.pixels, "the old colour's frame");
    let pink = sent(
        &mut dental_in(swatch(PINK)),
        &camera,
        &one_face_plan(&camera),
    );
    assert!(got.pixels == pink.pixels, "not the new colour's frame");
}
/// Goldens: `FrameCover` with the dental shape over the pattern, at
/// 160x90, no tolerance (the draw is bit-identical on every platform;
/// rotations are written out, so no trigonometry runs).
mod goldens {
    use super::*;

    fn pam(pixels: &[[u8; 4]]) -> Vec<u8> {
        let (width, height) = (frame_size().width(), frame_size().height());
        let header = format!(
            "P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
        );
        let mut bytes = header.into_bytes();
        for [b, g, r, a] in pixels {
            bytes.extend_from_slice(&[*r, *g, *b, *a]);
        }
        bytes
    }

    /// A turn about the vertical axis with its sine and cosine given.
    fn written((s, c): (f32, f32), translation: [f32; 3]) -> FacePose {
        FacePose::new(
            [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
            translation,
            1.0,
        )
        .unwrap()
    }

    fn golden(name: &str, regions: &[CoverRegion], poses: &[(Slot, FacePose)]) {
        golden_in(COLOUR, name, regions, poses);
    }

    /// `golden` with the dental mask drawn in `colour`.
    fn golden_in(colour: Bgr, name: &str, regions: &[CoverRegion], poses: &[(Slot, FacePose)]) {
        golden_with(dental_in(colour), name, regions, poses);
    }

    /// The golden of `cover`'s frame over the pattern.
    fn golden_with(
        mut cover: FrameCover,
        name: &str,
        regions: &[CoverRegion],
        poses: &[(Slot, FacePose)],
    ) {
        let camera = pattern(frame_size());
        let drawn = sent(&mut cover, &camera, &plan_for(&camera, regions, poses));
        assert_eq!(drawn.fallback, None, "{name}");
        insta::with_settings!({ snapshot_path => "../snapshots", prepend_module_to_snapshot => false }, {
            insta::assert_binary_snapshot!(&format!("{name}.pam"), pam(&drawn.pixels));
        });
    }

    fn one_face() -> ([CoverRegion; 1], [(Slot, FacePose); 1]) {
        let pose = written((0.0, 1.0), [0.0, 0.0, -40.0]);
        (
            [drawn_as(rect(50, 15, 60, 60), FIRST)],
            [(Slot::First, pose)],
        )
    }

    /// The far face (smaller region) under the near one.
    fn two_faces_overlapping() -> ([CoverRegion; 2], [(Slot, FacePose); 2]) {
        let far = written((-0.342_020_14, 0.939_692_6), [7.0, 1.0, -48.0]);
        let near = written((0.342_020_14, 0.939_692_6), [-3.0, 0.0, -36.0]);
        (
            [
                drawn_as(rect(75, 20, 40, 40), FIRST),
                drawn_as(rect(35, 10, 60, 65), SECOND),
            ],
            [(Slot::First, far), (Slot::Second, near)],
        )
    }

    /// A masked face beside a blurred one.
    fn masked_beside_blurred() -> ([CoverRegion; 2], [(Slot, FacePose); 1]) {
        let pose = written((0.0, 1.0), [-5.0, 0.0, -40.0]);
        (
            [
                drawn_as(rect(25, 15, 55, 60), FIRST),
                drawn_as(rect(100, 20, 45, 50), BLUR),
            ],
            [(Slot::First, pose)],
        )
    }

    #[test]
    fn frame_cover_dental_one_face() {
        let (regions, poses) = one_face();
        golden("frame_cover_dental_one_face", &regions, &poses);
    }

    #[test]
    fn frame_cover_dental_two_faces_overlapping() {
        let (regions, poses) = two_faces_overlapping();
        golden("frame_cover_dental_two_faces_overlapping", &regions, &poses);
    }

    #[test]
    fn frame_cover_dental_masked_beside_blurred() {
        let (regions, poses) = masked_beside_blurred();
        golden("frame_cover_dental_masked_beside_blurred", &regions, &poses);
    }

    // The White swatch draws today's dental mask: the `frame_cover_dental_
    // white_*` snapshots are byte copies of the three goldens above as they
    // were recorded while the dental mask ignored the settings' colour, so
    // they are pictures of the off-white the maintainer approved.

    #[test]
    fn white_settings_draw_todays_dental_mask_one_face() {
        let (regions, poses) = one_face();
        golden_in(
            MASK_WHITE,
            "frame_cover_dental_white_one_face",
            &regions,
            &poses,
        );
    }

    #[test]
    fn white_settings_draw_todays_dental_mask_two_faces_overlapping() {
        let (regions, poses) = two_faces_overlapping();
        golden_in(
            MASK_WHITE,
            "frame_cover_dental_white_two_faces_overlapping",
            &regions,
            &poses,
        );
    }

    #[test]
    fn white_settings_draw_todays_dental_mask_masked_beside_blurred() {
        let (regions, poses) = masked_beside_blurred();
        golden_in(
            MASK_WHITE,
            "frame_cover_dental_white_masked_beside_blurred",
            &regions,
            &poses,
        );
    }

    /// One golden per swatch at one pose: how each colour reads on the
    /// mask, looked at as a picture before it was accepted.
    fn swatch_golden(name: &str, hex: u32) {
        let (regions, poses) = one_face();
        golden_in(swatch(hex), name, &regions, &poses);
    }

    #[test]
    fn frame_cover_dental_swatch_white() {
        swatch_golden("frame_cover_dental_swatch_white", WHITE);
    }

    #[test]
    fn frame_cover_dental_swatch_beige() {
        swatch_golden("frame_cover_dental_swatch_beige", BEIGE);
    }

    #[test]
    fn frame_cover_dental_swatch_pink() {
        swatch_golden("frame_cover_dental_swatch_pink", PINK);
    }

    #[test]
    fn frame_cover_dental_swatch_blue() {
        swatch_golden("frame_cover_dental_swatch_blue", BLUE);
    }

    #[test]
    fn frame_cover_dental_swatch_sky() {
        swatch_golden("frame_cover_dental_swatch_sky", SKY);
    }

    #[test]
    fn frame_cover_dental_swatch_black() {
        swatch_golden("frame_cover_dental_swatch_black", BLACK);
    }

    // The three-panel shape (its ear cords, flat maps) at the dental goldens'
    // faces and poses, in the default colour and in each swatch.

    fn three_panel_golden(name: &str, regions: &[CoverRegion], poses: &[(Slot, FacePose)]) {
        golden_with(three_panel_in(COLOUR), name, regions, poses);
    }

    fn three_panel_swatch_golden(name: &str, hex: u32) {
        let (regions, poses) = one_face();
        golden_with(three_panel_in(swatch(hex)), name, &regions, &poses);
    }

    #[test]
    fn frame_cover_three_panel_one_face() {
        let (regions, poses) = one_face();
        three_panel_golden("frame_cover_three_panel_one_face", &regions, &poses);
    }

    #[test]
    fn frame_cover_three_panel_two_faces_overlapping() {
        let (regions, poses) = two_faces_overlapping();
        three_panel_golden(
            "frame_cover_three_panel_two_faces_overlapping",
            &regions,
            &poses,
        );
    }

    #[test]
    fn frame_cover_three_panel_masked_beside_blurred() {
        let (regions, poses) = masked_beside_blurred();
        three_panel_golden(
            "frame_cover_three_panel_masked_beside_blurred",
            &regions,
            &poses,
        );
    }

    #[test]
    fn frame_cover_three_panel_swatch_white() {
        three_panel_swatch_golden("frame_cover_three_panel_swatch_white", WHITE);
    }

    #[test]
    fn frame_cover_three_panel_swatch_beige() {
        three_panel_swatch_golden("frame_cover_three_panel_swatch_beige", BEIGE);
    }

    #[test]
    fn frame_cover_three_panel_swatch_pink() {
        three_panel_swatch_golden("frame_cover_three_panel_swatch_pink", PINK);
    }

    #[test]
    fn frame_cover_three_panel_swatch_blue() {
        three_panel_swatch_golden("frame_cover_three_panel_swatch_blue", BLUE);
    }

    #[test]
    fn frame_cover_three_panel_swatch_sky() {
        three_panel_swatch_golden("frame_cover_three_panel_swatch_sky", SKY);
    }

    #[test]
    fn frame_cover_three_panel_swatch_black() {
        three_panel_swatch_golden("frame_cover_three_panel_swatch_black", BLACK);
    }
}
