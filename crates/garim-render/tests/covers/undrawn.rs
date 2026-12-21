// SPDX-License-Identifier: GPL-3.0-or-later
//! Under the health-mask style with the hold, a plan the hold made with the
//! landmark model's answers after its first mask (`CoverInput::masks_from_model`;
//! here the marked fixture `fake_plan_from_model`, the hold's own marking
//! being tested in `garim-core` and in `mask_hold.rs`) has its `Blur`
//! regions, and each `Mask` region whose mask the cover cannot draw, left
//! as the frame is (ADR-0004's amendment of 2026-12-21), reported as
//! `left_undrawn`; a frame kept with such a region stands reported as
//! `stood_with_undrawn`. Without the mark, for a plan of another frame,
//! under another style, with the hold off and for a cover without its mask
//! drawing, the regions are drawn as before. At 160x90 with the dental
//! shape unless a test names one of `hooks`' synthetic shapes, through the
//! real `compose`.

use garim_core::test_support::{
    fake_plan, fake_plan_from_model, fake_plan_from_model_standing, fixed_generation, region_drawn,
    set_mask_pose,
};
use garim_core::{
    CoverPlan, CoverRegion, CoverStyle, FaceLostSetting, FacePose, Fallback, Frame, FrameBuffer,
    FrameSize, Matte, OutputLoan, PixelRect, PolicyConfig, PolicyOutput, Recovery, RegionDraw,
    Slot, Stage, StageError, compose_with_matte,
};
use garim_render::hooks::{sliver_shape, soft_edge_matte, too_much_work_shape};
use garim_render::{BackgroundEffect, FrameCover, MaskKind, MaskShape, RenderSettings};

use crate::common::*;
use crate::hold::{detected_as, mask_hold, other_camera};

const FIRST: RegionDraw = RegionDraw::Mask(Slot::First);
const SECOND: RegionDraw = RegionDraw::Mask(Slot::Second);
const BLUR: RegionDraw = RegionDraw::Blur;
const COVERED: PolicyOutput = PolicyOutput::Covered;

/// The face a mask is drawn for, and a second face elsewhere.
const FACE: PixelRect = PixelRect {
    x: 50,
    y: 15,
    width: 60,
    height: 60,
};
const OTHER: PixelRect = PixelRect {
    x: 5,
    y: 5,
    width: 30,
    height: 30,
};

fn frame_size() -> FrameSize {
    size(160, 90)
}

fn camera() -> FrameBuffer {
    pattern(frame_size())
}

/// A cover of `settings` given `shape` to draw masks with.
fn shaped(settings: RenderSettings, shape: Option<MaskShape>) -> FrameCover {
    cover(frame_size(), settings).with_mask(shape).unwrap()
}

fn dental() -> FrameCover {
    shaped(mask_hold(), MaskShape::dental())
}

/// A turn about the vertical axis by `degrees`, at `translation` (cm).
fn yawed(degrees: f32, translation: [f32; 3]) -> FacePose {
    let (s, c) = degrees.to_radians().sin_cos();
    let rotation = [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]];
    FacePose::new(rotation, translation, 1.0).unwrap()
}

/// A frontal face ahead at 40 cm: its mask draws at 160x90.
fn front() -> (Slot, FacePose) {
    (Slot::First, yawed(0.0, [0.0, 0.0, -40.0]))
}

fn drawn_as(rect: PixelRect, draw: RegionDraw) -> CoverRegion {
    region_drawn(rect, None, None, draw).unwrap()
}

/// The frame of `camera` at `millis`: generation 1, sequence `millis`.
fn at_ms(camera: &FrameBuffer, millis: u64) -> Frame<'_> {
    camera.frame(fixed_generation(1), millis, at(millis))
}

/// How a plan is made.
#[derive(Clone, Copy)]
struct Made {
    /// The hold made it with the landmark model's answers.
    marked: bool,
    /// A stand request with this `not_before`.
    stand: Option<u64>,
}

const MARKED: Made = Made {
    marked: true,
    stand: None,
};
const UNMARKED: Made = Made {
    marked: false,
    stand: None,
};

fn standing(not_before: u64) -> Made {
    Made {
        marked: true,
        stand: Some(not_before),
    }
}

/// A plan for `frame` under `policy`, made as `made`, with `regions` and
/// the slots' poses.
fn plan_for(
    frame: Frame<'_>,
    policy: PolicyOutput,
    regions: &[CoverRegion],
    poses: &[(Slot, FacePose)],
    made: Made,
) -> CoverPlan {
    let stamp = frame.stamp();
    let mut plan = match (made.marked, made.stand) {
        (true, None) => fake_plan_from_model(stamp, policy, regions),
        (true, Some(t)) => fake_plan_from_model_standing(stamp, policy, regions, at(t)),
        (false, None) => fake_plan(stamp, policy, regions),
        (false, Some(t)) => {
            garim_core::test_support::fake_plan_standing(stamp, policy, regions, at(t))
        }
    };
    for (slot, pose) in poses {
        set_mask_pose(&mut plan, *slot, *pose);
    }
    plan
}

/// What `compose` sent and said.
#[derive(Debug)]
struct Got {
    pixels: Vec<[u8; 4]>,
    policy: PolicyOutput,
    fallback: Option<Fallback>,
    left_undrawn: bool,
    stood: bool,
    stood_with_undrawn: bool,
    blurred_instead_of_mask: bool,
}

fn got(cover: &mut FrameCover, input: Frame<'_>, plan: &CoverPlan, matte: Option<&Matte>) -> Got {
    let mut slot = uniform(input.size(), [0; 4]);
    let output = compose_with_matte(
        input,
        plan,
        matte,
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
    Got {
        pixels,
        policy: output.policy(),
        fallback: output.fallback(),
        left_undrawn: output.left_undrawn(),
        stood: output.stood(),
        stood_with_undrawn: output.stood_with_undrawn(),
        blurred_instead_of_mask: output.blurred_instead_of_mask(),
    }
}

/// `got` for a `Covered` plan of `camera`'s frame at `millis`.
fn drawn(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    millis: u64,
    regions: &[CoverRegion],
    poses: &[(Slot, FacePose)],
    made: Made,
) -> Got {
    let input = at_ms(camera, millis);
    let plan = plan_for(input, COVERED, regions, poses, made);
    got(cover, input, &plan, None)
}

/// `camera`'s pixels as a copy writes them, alpha opaque.
fn camera_pixels(camera: &FrameBuffer) -> Vec<[u8; 4]> {
    positions(whole(camera))
        .map(|(x, y)| opaque(pixel(camera, x, y)))
        .collect()
}

/// The pixels of `area` in `pixels`, a frame of the test size.
fn within(pixels: &[[u8; 4]], area: PixelRect) -> Vec<[u8; 4]> {
    let width = frame_size().width();
    positions(area)
        .map(|(x, y)| pixels[(y * width + x) as usize])
        .collect()
}

/// A drawn frame with no report and no fallback.
fn assert_plain(got: &Got) {
    assert_eq!(got.fallback, None, "{got:?}");
    assert!(!got.left_undrawn && !got.stood && !got.blurred_instead_of_mask);
}

// --- what is drawn ---

/// A `Blur` region of a marked plan is the camera picture; a mask beside it
/// is drawn as it is drawn alone.
#[test]
fn a_blur_region_is_left_as_the_frame_under_the_mask_hold() {
    let camera = camera();
    let regions = [drawn_as(OTHER, BLUR), drawn_as(FACE, FIRST)];
    let got = drawn(&mut dental(), &camera, 0, &regions, &[front()], MARKED);
    assert_eq!(got.fallback, None);
    assert!(got.left_undrawn, "not reported");
    assert!(!got.blurred_instead_of_mask);
    let bare = camera_pixels(&camera);
    assert!(
        within(&got.pixels, OTHER) == within(&bare, OTHER),
        "drawn over"
    );
    let mask_alone = drawn(
        &mut dental(),
        &camera,
        0,
        &[drawn_as(FACE, FIRST)],
        &[front()],
        MARKED,
    );
    assert_plain(&mask_alone);
    assert!(
        got.pixels == mask_alone.pixels,
        "the mask is not as drawn alone"
    );
}

/// A `Mask` region whose mask the cover refuses (the work cap, and a region
/// with no pose for this frame) is the camera picture, reported once.
#[test]
fn a_refused_mask_is_left_as_the_frame() {
    let camera = camera();
    let bare = camera_pixels(&camera);
    let close = (Slot::First, yawed(0.0, [0.0, 0.0, -20.0]));
    let capped = shaped(mask_hold(), too_much_work_shape());
    for (name, mut cover, poses) in [
        ("the work cap", capped, vec![close]),
        ("no pose", dental(), vec![]),
    ] {
        let got = drawn(
            &mut cover,
            &camera,
            0,
            &[drawn_as(FACE, FIRST)],
            &poses,
            MARKED,
        );
        assert_eq!(got.fallback, None, "{name}");
        assert!(got.left_undrawn, "{name}: not reported");
        assert!(!got.blurred_instead_of_mask, "{name}");
        assert!(got.pixels == bare, "{name}: drawn over");
    }
}

/// The two cases above without the mark: the model-unavailable path, as
/// before. A `Blur` region is blurred, a refused mask is its region's blur
/// and reported as such.
#[test]
fn without_the_mark_a_blur_region_and_a_refused_mask_are_blurred() {
    let camera = camera();
    let blurred = drawn(
        &mut dental(),
        &camera,
        0,
        &[drawn_as(FACE, BLUR)],
        &[],
        UNMARKED,
    );
    assert_plain(&blurred);
    assert!(within(&blurred.pixels, FACE) != within(&camera_pixels(&camera), FACE));
    let close = (Slot::First, yawed(0.0, [0.0, 0.0, -20.0]));
    let capped = shaped(mask_hold(), too_much_work_shape());
    for (name, mut cover, poses) in [
        ("the work cap", capped, vec![close]),
        ("no pose", dental(), vec![]),
    ] {
        let got = drawn(
            &mut cover,
            &camera,
            0,
            &[drawn_as(FACE, FIRST)],
            &poses,
            UNMARKED,
        );
        assert!(got.blurred_instead_of_mask, "{name}: not reported");
        assert!(!got.left_undrawn, "{name}");
        assert!(
            got.pixels == blurred.pixels,
            "{name}: not the region's blur"
        );
    }
}

#[test]
fn a_marked_plan_whose_masks_all_draw_reports_nothing() {
    let camera = camera();
    let regions = [drawn_as(FACE, FIRST)];
    let marked = drawn(&mut dental(), &camera, 0, &regions, &[front()], MARKED);
    assert_plain(&marked);
    let unmarked = drawn(&mut dental(), &camera, 0, &regions, &[front()], UNMARKED);
    assert!(marked.pixels == unmarked.pixels);
    assert!(marked.pixels != camera_pixels(&camera), "no mask drawn");
}

/// Under 모자이크 and 이모지 with the hold's setting on, and under 마스크
/// with it off, a marked plan's regions are covered in that style, exactly
/// as an unmarked plan's.
#[test]
fn under_another_style_or_with_the_hold_off_a_marked_plans_regions_are_covered() {
    let camera = camera();
    let regions = [drawn_as(OTHER, BLUR), drawn_as(FACE, FIRST)];
    let others = [
        RenderSettings {
            style: CoverStyle::Mosaic,
            ..mask_hold()
        },
        RenderSettings {
            style: CoverStyle::Emoji,
            ..mask_hold()
        },
        RenderSettings {
            mask_hold: false,
            ..mask_hold()
        },
    ];
    for settings in others {
        let make = || cover(frame_size(), settings).with_own_mask().unwrap();
        let marked = drawn(&mut make(), &camera, 0, &regions, &[front()], MARKED);
        let unmarked = drawn(&mut make(), &camera, 0, &regions, &[front()], UNMARKED);
        assert_plain(&marked);
        assert!(marked.pixels == unmarked.pixels, "{settings:?}");
        let bare = camera_pixels(&camera);
        assert!(
            within(&marked.pixels, OTHER) != within(&bare, OTHER),
            "{settings:?}"
        );
    }
}

/// Under the mask style with the hold's setting off, a cover that HAS its
/// mask drawing (given at build, or before the setting was turned off)
/// draws a marked plan as an unmarked one: the style's own cover over the
/// `Blur` region and the unposed `Mask` region, and no report.
#[test]
fn under_the_mask_style_with_the_hold_off_a_cover_with_its_drawing_leaves_nothing_undrawn() {
    let camera = camera();
    let regions = [drawn_as(OTHER, BLUR), drawn_as(FACE, FIRST)];
    let off = RenderSettings {
        mask_hold: false,
        ..mask_hold()
    };
    let built_off = || shaped(off, MaskShape::dental());
    let turned_off = || {
        let mut cover = dental();
        cover.set_settings(off);
        cover
    };
    let makers: [&dyn Fn() -> FrameCover; 2] = [&built_off, &turned_off];
    for make in makers {
        let marked = drawn(&mut make(), &camera, 0, &regions, &[], MARKED);
        let unmarked = drawn(&mut make(), &camera, 0, &regions, &[], UNMARKED);
        assert_plain(&marked);
        assert!(marked.pixels == unmarked.pixels);
        let bare = camera_pixels(&camera);
        for area in [OTHER, FACE] {
            assert!(
                within(&marked.pixels, area) != within(&bare, area),
                "{area:?}"
            );
        }
    }
}

/// A cover without its mask drawing (the cover-level fault) blurs every
/// region of a marked plan as before and reports the blur, not a bare face.
#[test]
fn a_cover_without_its_mask_drawing_under_a_marked_plan_reports_blurred_not_bare() {
    let camera = camera();
    let regions = [drawn_as(OTHER, BLUR), drawn_as(FACE, FIRST)];
    for make in [
        || shaped(mask_hold(), None),
        || cover(frame_size(), mask_hold()),
    ] {
        let marked = drawn(&mut make(), &camera, 0, &regions, &[front()], MARKED);
        let unmarked = drawn(&mut make(), &camera, 0, &regions, &[front()], UNMARKED);
        assert_eq!(marked.fallback, None);
        assert!(marked.blurred_instead_of_mask, "not reported");
        assert!(!marked.left_undrawn, "reported bare");
        assert!(marked.pixels == unmarked.pixels);
    }
}

/// A mask kind other than the one the mask was built for refuses the frame
/// (`Retry`), marked plan or not: the neutral frame.
#[test]
fn a_mask_kind_that_does_not_match_is_the_retry_error_under_a_marked_plan() {
    let camera = camera();
    let mut cover = dental();
    cover.set_settings(RenderSettings {
        mask_kind: MaskKind::ThreePanel,
        ..mask_hold()
    });
    let regions = [drawn_as(OTHER, BLUR), drawn_as(FACE, FIRST)];
    let got = drawn(&mut cover, &camera, 0, &regions, &[front()], MARKED);
    let retry = StageError {
        stage: Stage::Render,
        recovery: Recovery::Retry,
    };
    assert_eq!(got.fallback, Some(Fallback::CoverFailed(retry)));
    assert!(!got.left_undrawn);
}

/// A marked plan made for frame 0, drawn for frame 33 (which `compose`
/// accepts within its age): no pose and no mark for this frame, so every
/// region is blurred and the mask reported blurred.
#[test]
fn a_marked_plan_of_an_earlier_frame_blurs_its_mask_and_blur_regions() {
    let camera = camera();
    let regions = [drawn_as(OTHER, BLUR), drawn_as(FACE, FIRST)];
    let made_for = at_ms(&camera, 0);
    let later = at_ms(&camera, 33);
    let marked = plan_for(made_for, COVERED, &regions, &[front()], MARKED);
    let unmarked = plan_for(made_for, COVERED, &regions, &[front()], UNMARKED);
    let got = got(&mut dental(), later, &marked, None);
    assert_eq!(got.fallback, None, "compose must accept the earlier plan");
    assert!(got.blurred_instead_of_mask, "not reported");
    assert!(!got.left_undrawn);
    let reference = self::got(&mut dental(), later, &unmarked, None);
    assert!(got.pixels == reference.pixels);
}

/// A cover of `effect` with the hold, the dental shape and a backdrop
/// picture.
fn with_effect(effect: BackgroundEffect) -> FrameCover {
    let settings = RenderSettings {
        background: effect,
        ..mask_hold()
    };
    let picture = cover_picture(64, 36, |x, y| {
        [(4 * x) as u8, (7 * y) as u8, 0xA0 ^ (x + y) as u8, 0xFF]
    });
    cover_with(
        frame_size(),
        settings,
        artwork_with_picture(&picture, frame_size()),
    )
    .with_mask(MaskShape::dental())
    .unwrap()
}

/// What a cover of `effect` sends for `policy` with no region.
fn without_regions(
    effect: BackgroundEffect,
    policy: PolicyOutput,
    matte: Option<&Matte>,
) -> Vec<[u8; 4]> {
    let camera = camera();
    let input = at_ms(&camera, 0);
    let plan = fake_plan(input.stamp(), policy, &[]);
    let sent = got(&mut with_effect(effect), input, &plan, matte);
    assert_eq!(sent.fallback, None);
    sent.pixels
}

/// 흐림 with no matte: the whole frame is the strong blur, so an undrawn
/// region shows no camera pixel and is not reported.
#[test]
fn under_blur_with_no_matte_an_undrawn_region_is_not_reported_bare() {
    let camera = camera();
    let regions = [drawn_as(OTHER, BLUR), drawn_as(FACE, FIRST)];
    let mut cover = with_effect(BackgroundEffect::Blur);
    let got = drawn(&mut cover, &camera, 0, &regions, &[], MARKED);
    assert_eq!(got.fallback, None);
    assert!(!got.left_undrawn && !got.blurred_instead_of_mask, "{got:?}");
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    let strong_blur = without_regions(BackgroundEffect::Blur, lost, None);
    assert!(got.pixels == strong_blur, "not the whole strong blur");
}

/// 이미지 with no matte: the picture alone, no camera pixel, no report.
#[test]
fn under_the_picture_with_no_matte_an_undrawn_region_is_not_reported_bare() {
    let camera = camera();
    let regions = [drawn_as(OTHER, BLUR), drawn_as(FACE, FIRST)];
    let mut cover = with_effect(BackgroundEffect::Picture);
    let got = drawn(&mut cover, &camera, 0, &regions, &[], MARKED);
    assert_plain(&got);
    let alone = without_regions(BackgroundEffect::Picture, PolicyOutput::NoPerson, None);
    assert!(got.pixels == alone, "not the picture alone");
}

/// 흐림 with a matte: the undrawn region is the composite, reported.
#[test]
fn under_blur_with_a_matte_an_undrawn_region_is_reported() {
    let camera = camera();
    let input = at_ms(&camera, 0);
    let mut matte = soft_edge_matte();
    matte.commit(input.stamp());
    let plan = plan_for(input, COVERED, &[drawn_as(OTHER, BLUR)], &[], MARKED);
    let got = got(
        &mut with_effect(BackgroundEffect::Blur),
        input,
        &plan,
        Some(&matte),
    );
    assert_eq!(got.fallback, None);
    assert!(got.left_undrawn, "not reported");
    let composite = without_regions(BackgroundEffect::Blur, PolicyOutput::NoPerson, Some(&matte));
    assert!(got.pixels == composite, "not the composite");
}

// --- what is kept, and what stands ---

/// A live marked frame, then a plan at `millis` asking to stand from
/// `not_before`, drawn from the other camera.
fn stand_at(cover: &mut FrameCover, millis: u64, not_before: u64) -> Got {
    let other = other_camera(frame_size());
    let regions = [drawn_as(FACE, FIRST)];
    drawn(
        cover,
        &other,
        millis,
        &regions,
        &[front()],
        standing(not_before),
    )
}

#[test]
fn a_frame_whose_mask_the_cover_refused_is_not_kept_and_no_stand_follows() {
    let camera = camera();
    let mut cover = dental();
    let masked = [drawn_as(FACE, FIRST)];
    assert_plain(&drawn(&mut cover, &camera, 0, &masked, &[front()], MARKED));
    let refused = drawn(&mut cover, &camera, 33, &masked, &[], MARKED);
    assert!(refused.left_undrawn, "premise: refused");
    let next = stand_at(&mut cover, 66, 0);
    assert_eq!(next.fallback, None);
    assert!(!next.stood, "stood after a refused frame");
}

#[test]
fn a_refused_mask_for_several_frames_does_not_stand_on_the_frame_before() {
    let camera = camera();
    let mut cover = dental();
    let masked = [drawn_as(FACE, FIRST)];
    drawn(&mut cover, &camera, 0, &masked, &[front()], MARKED);
    for millis in [33, 66, 99] {
        let refused = drawn(&mut cover, &camera, millis, &masked, &[], MARKED);
        assert!(refused.left_undrawn, "premise: refused at {millis}");
    }
    assert!(!stand_at(&mut cover, 133, 0).stood, "stood on frame 0");
}

/// A face blurred-planned, then first trusted in a frame whose mask the
/// cover refused: the stand the policy then asks for is drawn live, the
/// face bare as the frame is.
#[test]
fn a_face_first_trusted_in_a_refused_frame_is_drawn_live_not_stood() {
    let camera = camera();
    let mut cover = dental();
    let blurred = drawn(&mut cover, &camera, 0, &[drawn_as(FACE, BLUR)], &[], MARKED);
    assert!(blurred.left_undrawn, "premise: undrawn and kept");
    let refused = drawn(
        &mut cover,
        &camera,
        33,
        &[drawn_as(FACE, FIRST)],
        &[],
        MARKED,
    );
    assert!(refused.left_undrawn, "premise: refused");
    let other = other_camera(frame_size());
    let next = drawn(
        &mut cover,
        &other,
        66,
        &[drawn_as(FACE, FIRST)],
        &[],
        standing(0),
    );
    assert!(!next.stood, "stood");
    assert!(next.left_undrawn, "not live with the face undrawn");
    assert!(next.pixels == camera_pixels(&other), "not the live frame");
}

#[test]
fn a_frame_with_an_undrawn_blur_region_is_kept_for_the_stand() {
    let camera = camera();
    let mut cover = dental();
    let regions = [drawn_as(OTHER, BLUR), drawn_as(FACE, FIRST)];
    let kept = drawn(&mut cover, &camera, 0, &regions, &[front()], MARKED);
    assert!(kept.left_undrawn, "premise");
    let stood = stand_at(&mut cover, 33, 0);
    assert!(stood.stood, "drawn, not stood");
    assert!(stood.pixels == kept.pixels, "not the kept frame");
}

#[test]
fn a_stood_frame_kept_with_an_undrawn_face_reports_it() {
    let camera = camera();
    let mut cover = dental();
    let regions = [drawn_as(OTHER, BLUR), drawn_as(FACE, FIRST)];
    drawn(&mut cover, &camera, 0, &regions, &[front()], MARKED);
    let stood = stand_at(&mut cover, 33, 0);
    assert_eq!((stood.policy, stood.fallback), (COVERED, None));
    assert!(stood.stood && stood.stood_with_undrawn, "{stood:?}");
    assert!(!stood.left_undrawn);
}

#[test]
fn a_stood_frame_kept_fully_drawn_does_not_report_an_undrawn_face() {
    let camera = camera();
    let mut cover = dental();
    drawn(
        &mut cover,
        &camera,
        0,
        &[drawn_as(FACE, FIRST)],
        &[front()],
        MARKED,
    );
    let stood = stand_at(&mut cover, 33, 0);
    assert!(stood.stood && !stood.stood_with_undrawn, "{stood:?}");
}

#[test]
fn a_fully_drawn_frame_kept_after_one_with_an_undrawn_face_clears_the_bit() {
    let camera = camera();
    let mut cover = dental();
    let regions = [drawn_as(OTHER, BLUR), drawn_as(FACE, FIRST)];
    drawn(&mut cover, &camera, 0, &regions, &[front()], MARKED);
    let full = drawn(&mut cover, &camera, 33, &regions[1..], &[front()], MARKED);
    assert_plain(&full);
    let stood = stand_at(&mut cover, 66, 0);
    assert!(stood.stood && !stood.stood_with_undrawn, "{stood:?}");
    assert!(stood.pixels == full.pixels, "not the later kept frame");
}

/// Two masks; the first, a sliver that covers no pixel fully, is dropped
/// by the redraw loop: its region is left as the frame, the other mask is
/// drawn, and the frame is not kept.
#[test]
fn a_mask_dropped_in_the_redraw_is_left_undrawn_and_the_frame_not_kept() {
    let camera = camera();
    let (sliver, wide) = (rect(55, 15, 50, 60), rect(70, 30, 20, 30));
    let poses = [
        (Slot::First, yawed(0.0, [0.0, 0.0, -20.0])),
        (Slot::Second, {
            let rotation = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            FacePose::new(rotation, [0.0, 0.0, -20.0], 400.0).unwrap()
        }),
    ];
    let make = || shaped(mask_hold(), sliver_shape());
    let mut cover = make();
    let both = [drawn_as(sliver, FIRST), drawn_as(wide, SECOND)];
    let got = drawn(&mut cover, &camera, 0, &both, &poses, MARKED);
    assert_eq!(got.fallback, None);
    assert!(got.left_undrawn, "not reported");
    let second_alone = drawn(
        &mut make(),
        &camera,
        0,
        &[drawn_as(wide, SECOND)],
        &poses[1..],
        MARKED,
    );
    assert_plain(&second_alone);
    assert!(got.pixels == second_alone.pixels, "the sliver left a trace");
    let next = drawn(
        &mut cover,
        &other_camera(frame_size()),
        33,
        &[drawn_as(wide, SECOND)],
        &poses[1..],
        standing(0),
    );
    assert!(!next.stood, "stood on a frame with a dropped mask");
}

#[test]
fn a_cover_fault_frame_is_kept_as_before() {
    let camera = camera();
    let mut cover = shaped(mask_hold(), None);
    let faulted = drawn(
        &mut cover,
        &camera,
        0,
        &[drawn_as(FACE, FIRST)],
        &[front()],
        MARKED,
    );
    assert!(faulted.blurred_instead_of_mask, "premise: blurred");
    let stood = stand_at(&mut cover, 33, 0);
    assert!(stood.stood && !stood.stood_with_undrawn, "{stood:?}");
    assert!(stood.pixels == faulted.pixels);
}

#[test]
fn a_mask_blurred_under_a_plan_of_an_earlier_frame_is_still_kept_for_the_stand() {
    let camera = camera();
    let mut cover = dental();
    let made_for = at_ms(&camera, 0);
    let plan = plan_for(
        made_for,
        COVERED,
        &[drawn_as(FACE, FIRST)],
        &[front()],
        MARKED,
    );
    let late = got(&mut cover, at_ms(&camera, 33), &plan, None);
    assert!(late.blurred_instead_of_mask, "premise: blurred");
    let stood = stand_at(&mut cover, 66, 0);
    assert!(stood.stood, "the blurred frame was not kept");
    assert!(stood.pixels == late.pixels);
}

/// The hold with the freeze's setting: what a freeze plan at `millis`
/// sends after `frames` were drawn live.
fn freeze_after(settings: RenderSettings, frames: &[(&[CoverRegion], bool)], millis: u64) -> Got {
    let camera = camera();
    let mut cover = shaped(settings, MaskShape::dental());
    for (n, (regions, marked)) in frames.iter().enumerate() {
        let made = if *marked { MARKED } else { UNMARKED };
        let live = drawn(
            &mut cover,
            &camera,
            33 * n as u64,
            regions,
            &[front()],
            made,
        );
        assert_eq!(live.fallback, None);
    }
    let input = at_ms(&camera, millis);
    let freeze = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    let plan = fake_plan(input.stamp(), freeze, &[]);
    got(&mut cover, input, &plan, None)
}

const SOLID: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);
const FROZEN: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);

#[test]
fn under_the_hold_a_frame_with_an_undrawn_blur_region_leaves_the_freeze_solid() {
    let settings = RenderSettings {
        keep_covered: true,
        ..mask_hold()
    };
    let masked = [detected_as(FACE, 1, FIRST)];
    let with_blur = [detected_as(OTHER, 2, BLUR), detected_as(FACE, 1, FIRST)];
    let premise = freeze_after(settings, &[(&masked, true)], 99);
    assert_eq!(premise.policy, FROZEN, "premise: the masked frame freezes");
    let got = freeze_after(settings, &[(&masked, true), (&with_blur, true)], 99);
    assert_eq!(got.policy, SOLID, "froze a frame with an undrawn face");
}

#[test]
fn with_the_hold_off_a_marked_plan_is_kept_for_the_freeze_as_before() {
    let settings = RenderSettings {
        keep_covered: true,
        mask_hold: false,
        ..mask_hold()
    };
    let faces = [detected_as(OTHER, 2, BLUR), detected_as(FACE, 1, FIRST)];
    let marked = freeze_after(settings, &[(&faces, true)], 99);
    let unmarked = freeze_after(settings, &[(&faces, false)], 99);
    assert_eq!(marked.policy, FROZEN);
    assert!(marked.pixels == unmarked.pixels);
}
