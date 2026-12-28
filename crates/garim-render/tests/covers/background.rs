// SPDX-License-Identifier: GPL-3.0-or-later
//! The background effect (ADR-0028): the composite under the matte, what
//! is drawn with no usable matte, the covers over the composite, and what
//! is kept. Synthetic frames, pictures and mattes only.

use garim_core::test_support::{
    fake_plan, fake_plan_standing, fixed_generation, run_cover_reporting, run_cover_with_matte,
};
use garim_core::{
    CaptureTime, CoverRegion, CoverStyle, FaceLostSetting, Frame, FrameBuffer, Matte, OutputLoan,
    PolicyConfig, PolicyOutput, RegionDraw, StageError, compose_with_matte,
};
use garim_render::hooks::{flat_matte, soft_edge_matte};
use garim_render::{BackgroundEffect, FrameCover, RenderSettings};

use crate::common::*;
use crate::hold::{detected_as, held_blur, mask_hold, time};

const BLUR: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
const SHOW: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
const FREEZE: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
const EFFECTS: [BackgroundEffect; 2] = [BackgroundEffect::Blur, BackgroundEffect::Picture];

fn with_effect(settings: RenderSettings, background: BackgroundEffect) -> RenderSettings {
    RenderSettings {
        background,
        ..settings
    }
}

fn camera() -> FrameBuffer {
    pattern(size(160, 90))
}

/// The whole-frame picture of these tests: a gradient no camera pixel of
/// `pattern` matches everywhere.
fn backdrop_picture() -> garim_render::CoverPicture {
    cover_picture(64, 36, |x, y| {
        [(4 * x) as u8, (7 * y) as u8, 0xA0 ^ (x + y) as u8, 0xFF]
    })
}

/// A cover of the test size with `settings`, and the picture whenever it
/// draws 이미지.
fn bg_cover(settings: RenderSettings) -> FrameCover {
    let size = camera().size();
    cover_with(
        size,
        settings,
        artwork_with_picture(&backdrop_picture(), size),
    )
}

/// `matte` stamped as run on `frame`.
fn run_on(mut matte: Matte, frame: Frame<'_>) -> Matte {
    matte.commit(frame.stamp());
    matte
}

/// What `cover` draws for `camera` (generation 1, frame 0) under `policy`
/// and `regions`, with `matte` run on that frame, or none.
fn draw_m(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    policy: PolicyOutput,
    regions: &[CoverRegion],
    matte: Option<Matte>,
) -> FrameBuffer {
    try_draw_m(cover, camera, policy, regions, matte).unwrap()
}

fn try_draw_m(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    policy: PolicyOutput,
    regions: &[CoverRegion],
    matte: Option<Matte>,
) -> Result<FrameBuffer, StageError> {
    let input = frame(camera);
    let matte = matte.map(|m| run_on(m, input));
    let plan = fake_plan(input.stamp(), policy, regions);
    let mut out = filled(camera.size(), |_, _| [0xEE; 4]);
    run_cover_with_matte(cover, input, &plan, matte.as_ref(), out.frame_mut())?;
    Ok(out)
}

/// Every pixel, row by row.
fn pixels(buffer: &FrameBuffer) -> Vec<[u8; 4]> {
    positions(whole(buffer))
        .map(|(x, y)| pixel(buffer, x, y))
        .collect()
}

/// The strong blur of `camera`, as the cover draws it with no effect.
fn strong_blur_of(camera: &FrameBuffer) -> FrameBuffer {
    draw_with(settings(CoverStyle::Mosaic), camera, BLUR, &[])
}

/// The fitted picture, as a separate cover of another style than the
/// tests' draws it alone (마스크 with the hold off; the tests draw
/// 모자이크, or 마스크 with the hold on): 이미지 under `NoPerson` with no
/// matte. This is a cross-check between two paths of the renderer (the
/// picture-alone copy against the backdrop of the matte composite), not an
/// independent expectation: the picture's fitted bytes are not public. The
/// independent proof of the picture-alone bytes is the golden
/// `whole_frame_image`.
fn the_picture() -> FrameBuffer {
    let mut cover = bg_cover(with_effect(
        settings(CoverStyle::Mask),
        BackgroundEffect::Picture,
    ));
    draw_m(&mut cover, &camera(), PolicyOutput::NoPerson, &[], None)
}

/// The backdrop of `effect` alone: the strong blur or the picture.
fn backdrop_of(effect: BackgroundEffect) -> FrameBuffer {
    match effect {
        BackgroundEffect::Picture => the_picture(),
        _ => strong_blur_of(&camera()),
    }
}

fn faces() -> [CoverRegion; 2] {
    [region(rect(20, 15, 40, 48)), region(rect(100, 30, 40, 50))]
}

/// Covering switched off draws exactly what `NoPerson` draws with the same
/// settings: no effect (the camera), 흐림 or 이미지, with and without a
/// matte (ADR-0028, section 4).
#[test]
fn a_not_covering_plan_is_drawn_as_no_person_is() {
    let camera = camera();
    let effects = [
        BackgroundEffect::None,
        BackgroundEffect::Blur,
        BackgroundEffect::Picture,
    ];
    for effect in effects {
        for with_matte in [false, true] {
            let draw = |policy| {
                let mut cover = bg_cover(with_effect(settings(CoverStyle::Mask), effect));
                let matte = with_matte.then(soft_edge_matte);
                draw_m(&mut cover, &camera, policy, &[], matte)
            };
            let expected = pixels(&draw(PolicyOutput::NoPerson));
            let drawn = draw(PolicyOutput::NotCovering);
            assert!(pixels(&drawn) == expected, "{effect:?}, matte {with_matte}");
            if effect == BackgroundEffect::None {
                assert_camera(&drawn, &camera, whole(&camera));
            }
        }
    }
}

#[test]
fn a_covered_plan_with_no_regions_is_still_refused() {
    let camera = camera();
    for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
        for effect in [BackgroundEffect::None, BackgroundEffect::Blur] {
            let mut cover = bg_cover(with_effect(settings(CoverStyle::Mosaic), effect));
            let drawn = try_draw_m(&mut cover, &camera, policy, &[], Some(flat_matte(255)));
            assert!(drawn.is_err(), "{policy:?} {effect:?}");
        }
    }
}

#[test]
fn composite_with_full_matte_is_byte_identical_to_the_camera() {
    let camera = camera();
    for effect in EFFECTS {
        for policy in [SHOW, PolicyOutput::NoPerson] {
            let mut cover = bg_cover(with_effect(settings(CoverStyle::Mosaic), effect));
            let out = draw_m(&mut cover, &camera, policy, &[], Some(flat_matte(255)));
            assert_camera(&out, &camera, whole(&camera));
        }
    }
}

#[test]
fn composite_with_empty_matte_is_the_background() {
    let camera = camera();
    for effect in EFFECTS {
        let expected = pixels(&backdrop_of(effect));
        for policy in [SHOW, PolicyOutput::NoPerson] {
            let mut cover = bg_cover(with_effect(settings(CoverStyle::Mosaic), effect));
            let out = draw_m(&mut cover, &camera, policy, &[], Some(flat_matte(0)));
            assert!(pixels(&out) == expected, "{effect:?} {policy:?}");
        }
    }
}

/// `f a + b (255 - a)` over 255, rounded to nearest.
fn mixed(f: [u8; 4], b: [u8; 4], a: u32) -> [u8; 4] {
    let channel =
        |c: usize| ((u32::from(f[c]) * a + u32::from(b[c]) * (255 - a) + 127) / 255) as u8;
    [channel(0), channel(1), channel(2), 0xFF]
}

/// A flat 128 blends every pixel half and half; a matte whose column `i`
/// holds `i` gives frame column `x` the weight read at `u = 256 x / W`
/// (the inverse of the segmenter's mapping), rounded to nearest.
#[test]
fn composite_half_and_gradient_mattes_blend_as_stated() {
    let camera = camera();
    let picture = the_picture();
    let mut cover = bg_cover(with_effect(
        settings(CoverStyle::Mosaic),
        BackgroundEffect::Picture,
    ));
    let out = draw_m(&mut cover, &camera, SHOW, &[], Some(flat_matte(128)));
    for (x, y) in positions(whole(&camera)) {
        let expected = mixed(pixel(&camera, x, y), pixel(&picture, x, y), 128);
        assert_eq!(pixel(&out, x, y), expected, "({x}, {y})");
    }
    let mut gradient = flat_matte(0);
    for row in gradient.alpha_mut().as_chunks_mut::<256>().0 {
        for (i, weight) in row.iter_mut().enumerate() {
            *weight = i as u8;
        }
    }
    let out = draw_m(&mut cover, &camera, SHOW, &[], Some(gradient));
    for (x, y) in positions(whole(&camera)) {
        let at = 256 * x;
        let fraction = (at % 160) * 256 / 160;
        let weight = (at / 160 + u32::from(fraction >= 128)).min(255);
        let expected = mixed(pixel(&camera, x, y), pixel(&picture, x, y), weight);
        assert_eq!(pixel(&out, x, y), expected, "({x}, {y})");
    }
}

/// 이미지 with no matte: the picture alone, under every live state, with
/// the mosaic, the hold's blur and masked regions, and the solid colour when
/// there is no picture (ADR-0028, item 4).
#[test]
fn no_camera_pixel_under_image_without_a_matte() {
    let camera = camera();
    let expected = pixels(&the_picture());
    let face = rect(60, 20, 40, 48);
    let held = [
        held_blur(face, 1),
        detected_as(rect(10, 10, 30, 30), 2, crate::hold::MASK),
    ];
    let picture = BackgroundEffect::Picture;
    for (settings, regions) in [
        (settings(CoverStyle::Mosaic), &faces()[..]),
        (mask_hold(), &held[..]),
    ] {
        for policy in [
            PolicyOutput::Covered,
            PolicyOutput::Holding,
            BLUR,
            SHOW,
            PolicyOutput::NoPerson,
        ] {
            let regions = if matches!(policy, PolicyOutput::Covered | PolicyOutput::Holding) {
                regions
            } else {
                &[]
            };
            let mut cover = bg_cover(with_effect(settings, picture));
            let out = draw_m(&mut cover, &camera, policy, regions, None);
            assert!(pixels(&out) == expected, "{policy:?}");
        }
    }
    let solid = cover_with(
        camera.size(),
        with_effect(settings(CoverStyle::Mosaic), picture),
        artwork(),
    );
    let mut solid = solid;
    let out = draw_m(&mut solid, &camera, PolicyOutput::Covered, &faces(), None);
    assert_all(&out, whole(&out), COLOUR_PIXEL);
}

/// 흐림 with no matte: the whole strong blur, the mosaic over it, drawn
/// from the blur, and the hold's region blur sampling the blur.
#[test]
fn blur_without_a_matte_is_the_whole_strong_blur_with_covers_over() {
    let camera = camera();
    let blurred = strong_blur_of(&camera);
    let blur = BackgroundEffect::Blur;
    let mut cover = bg_cover(with_effect(settings(CoverStyle::Mosaic), blur));
    let out = draw_m(&mut cover, &camera, PolicyOutput::Covered, &faces(), None);
    let mut mosaic = cover_with(camera.size(), settings(CoverStyle::Mosaic), artwork());
    let mosaic_of_blur = draw_m(&mut mosaic, &blurred, PolicyOutput::Covered, &faces(), None);
    assert!(pixels(&out) == pixels(&mosaic_of_blur));
    let mosaic_of_camera = draw_m(&mut mosaic, &camera, PolicyOutput::Covered, &faces(), None);
    for face in faces() {
        assert!(
            positions(face.rect())
                .any(|(x, y)| pixel(&out, x, y) != pixel(&mosaic_of_camera, x, y)),
            "sampled the camera"
        );
    }
    let held = [held_blur(rect(60, 20, 40, 48), 1)];
    let mut cover = bg_cover(with_effect(mask_hold(), blur));
    let out = draw_m(&mut cover, &camera, PolicyOutput::Covered, &held, None);
    let mut plain = cover_with(camera.size(), mask_hold(), artwork());
    let over_blur = draw_m(&mut plain, &blurred, PolicyOutput::Covered, &held, None);
    assert!(pixels(&out) == pixels(&over_blur));
}

/// A matte of another size than the model's is a fault of the code that
/// handed it over, not of the model: the cover returns `Err` (the neutral
/// frame), under the composited states and the live ones alike.
#[test]
fn a_matte_of_the_wrong_size_is_an_err() {
    let camera = camera();
    for effect in EFFECTS {
        for (policy, regions) in [
            (SHOW, &[][..]),
            (PolicyOutput::NoPerson, &[][..]),
            (BLUR, &[][..]),
            (PolicyOutput::Covered, &faces()[..]),
        ] {
            let mut small = Matte::new(128, 72).unwrap();
            small.alpha_mut().fill(255);
            let mut cover = bg_cover(with_effect(settings(CoverStyle::Mosaic), effect));
            let drawn = try_draw_m(&mut cover, &camera, policy, regions, Some(small));
            assert!(drawn.is_err(), "{effect:?} {policy:?}");
        }
    }
}

/// The refusal taken to its end: through `compose_with_matte`, a matte of
/// the wrong size under 이미지 and `Covered` sends the neutral frame.
#[test]
fn a_wrong_size_matte_sends_the_neutral_frame() {
    let camera = camera();
    let input = frame(&camera);
    let mut small = Matte::new(128, 72).unwrap();
    small.alpha_mut().fill(255);
    small.commit(input.stamp());
    let plan = fake_plan(input.stamp(), PolicyOutput::Covered, &faces());
    let image = with_effect(settings(CoverStyle::Mosaic), BackgroundEffect::Picture);
    let mut cover = bg_cover(image);
    let mut slot = uniform(camera.size(), [0; 4]);
    let output = compose_with_matte(
        input,
        &plan,
        Some(&small),
        &PolicyConfig::default(),
        &mut cover,
        OutputLoan::new(slot.frame_mut()),
    );
    assert!(output.is_neutral());
    let (bytes, stride) = output.plane();
    for y in 0..camera.size().height() as usize {
        let row = &bytes[y * stride..][..4 * camera.size().width() as usize];
        assert!(
            row.chunks(4).all(|px| px == [0x80, 0x80, 0x80, 0xFF]),
            "row {y}"
        );
    }
}

/// What `cover` draws for `camera` as frame `sequence` captured at
/// `millis` (generation 1) under `policy` and `regions`, offered `matte`
/// as it is stamped.
fn draw_offered(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    (sequence, millis): (u64, u64),
    policy: PolicyOutput,
    regions: &[CoverRegion],
    matte: &Matte,
) -> FrameBuffer {
    let input = camera.frame(fixed_generation(1), sequence, at(millis));
    let plan = fake_plan(input.stamp(), policy, regions);
    let mut out = filled(camera.size(), |_, _| [0xEE; 4]);
    run_cover_with_matte(cover, input, &plan, Some(matte), out.frame_mut()).unwrap();
    out
}

/// A matte run seven frames and 231 ms before this one, past
/// `Matte::usable_for`'s rule, is no matte: under 이미지 and `Covered` the
/// picture alone is drawn, though the matte says person everywhere.
#[test]
fn a_matte_past_the_rule_draws_the_picture_alone() {
    let camera = camera();
    let mut old = flat_matte(255);
    old.commit(camera.frame(fixed_generation(1), 0, at(0)).stamp());
    let image = with_effect(settings(CoverStyle::Mosaic), BackgroundEffect::Picture);
    let mut cover = bg_cover(image);
    let out = draw_offered(
        &mut cover,
        &camera,
        (7, 231),
        PolicyOutput::Covered,
        &faces(),
        &old,
    );
    assert!(pixels(&out) == pixels(&the_picture()));
}

/// A matte five frames and 165 ms older than its frame, whose person is
/// the frame's left half, with one face in each half: under 모자이크, 이모지
/// and 마스크 each face is drawn over the composite that older matte makes
/// (so a face where the old matte says background is covered as one where
/// it says person); outside the faces the camera stands in the left half
/// and the picture in the right.
#[test]
fn an_older_matte_still_covers_every_face() {
    let camera = camera();
    let mut old = flat_matte(0);
    for row in old.alpha_mut().as_chunks_mut::<256>().0 {
        row[..128].fill(255);
    }
    old.commit(camera.frame(fixed_generation(1), 0, at(0)).stamp());
    let now = (5, 165);
    let [left, right] = faces().map(|face| face.rect());
    let masked = [
        detected_as(left, 1, crate::hold::MASK),
        detected_as(right, 2, crate::hold::MASK),
    ];
    for (style, regions) in [
        (settings(CoverStyle::Mosaic), &faces()[..]),
        (settings(CoverStyle::Emoji), &faces()[..]),
        (mask_hold(), &masked[..]),
    ] {
        let effect = BackgroundEffect::Picture;
        let mut through = bg_cover(with_effect(style, effect));
        let composite = draw_offered(&mut through, &camera, now, SHOW, &[], &old);
        let mut cover = bg_cover(with_effect(style, effect));
        let out = draw_offered(
            &mut cover,
            &camera,
            now,
            PolicyOutput::Covered,
            regions,
            &old,
        );
        let mut plain = cover_with(camera.size(), style, artwork());
        let expected = draw_m(&mut plain, &composite, PolicyOutput::Covered, regions, None);
        assert!(pixels(&out) == pixels(&expected), "{:?}", style.style);
        if style.style != CoverStyle::Mask {
            let over_camera = draw_m(&mut plain, &camera, PolicyOutput::Covered, regions, None);
            assert!(pixels(&out) != pixels(&over_camera), "{:?}", style.style);
        }
        assert_camera(&out, &camera, rect(0, 70, 80, 20));
        let picture = the_picture();
        for (x, y) in positions(rect(80, 0, 80, 25)) {
            assert_eq!(pixel(&out, x, y), pixel(&picture, x, y), "({x}, {y})");
        }
    }
}

/// Per region: outside every region the composite, a mosaic's blocks the
/// means of the composite, and a held face's blur the region blur of the composite, not of
/// the camera (ADR-0028, item 6).
#[test]
fn covers_are_drawn_over_the_composite() {
    let camera = camera();
    for effect in EFFECTS {
        let mut through = bg_cover(with_effect(settings(CoverStyle::Mosaic), effect));
        let composite = draw_m(&mut through, &camera, SHOW, &[], Some(soft_edge_matte()));
        let mut cover = bg_cover(with_effect(settings(CoverStyle::Mosaic), effect));
        let out = draw_m(
            &mut cover,
            &camera,
            PolicyOutput::Covered,
            &faces()[..1],
            Some(soft_edge_matte()),
        );
        let mut mosaic = cover_with(camera.size(), settings(CoverStyle::Mosaic), artwork());
        let one_face = &faces()[..1];
        let mosaic_of_composite = draw_m(
            &mut mosaic,
            &composite,
            PolicyOutput::Covered,
            one_face,
            None,
        );
        assert!(pixels(&out) == pixels(&mosaic_of_composite), "{effect:?}");
        let mosaic_of_camera = draw_m(&mut mosaic, &camera, PolicyOutput::Covered, one_face, None);
        let face = faces()[0].rect();
        assert!(
            positions(face).any(|(x, y)| pixel(&out, x, y) != pixel(&mosaic_of_camera, x, y)),
            "{effect:?}: the mosaic sampled the camera"
        );
        assert_camera(&out, &composite, rect(0, 70, 160, 20));
        let held = [held_blur(rect(60, 20, 40, 48), 1)];
        let mut cover = bg_cover(with_effect(mask_hold(), effect));
        let out = draw_m(
            &mut cover,
            &camera,
            PolicyOutput::Covered,
            &held,
            Some(soft_edge_matte()),
        );
        let mut plain = cover_with(camera.size(), mask_hold(), artwork());
        let expected = draw_m(&mut plain, &composite, PolicyOutput::Covered, &held, None);
        assert!(pixels(&out) == pixels(&expected), "{effect:?}");
        let over_camera = draw_m(&mut plain, &camera, PolicyOutput::Covered, &held, None);
        assert!(
            pixels(&out) != pixels(&over_camera),
            "{effect:?}: sampled the camera"
        );
    }
}

/// Under 이모지 the emoji alone covers (ADR-0015, amended 2026-12-11), over
/// the composite: under the transparent corner of `two_colour()` the
/// composite shows, not the camera and not the cover colour; and a 1x1
/// region, whose emoji cannot be drawn, is the region blur of the
/// composite, not of the camera (ADR-0028, item 6). Both regions lie in
/// the matte's background (the soft-edge ellipse, in frame pixels, is
/// about (80, 52.5) with radii 35 and 45), where composite and camera
/// differ.
#[test]
fn emoji_is_drawn_over_the_composite_with_nothing_under_it() {
    let camera = camera();
    let square = rect(8, 8, 32, 32);
    let regions = [region(square), region(rect(150, 10, 1, 1))];
    for effect in EFFECTS {
        let mut through = bg_cover(with_effect(settings(CoverStyle::Mosaic), effect));
        let composite = draw_m(&mut through, &camera, SHOW, &[], Some(soft_edge_matte()));
        let mut cover = bg_cover(with_effect(settings(CoverStyle::Emoji), effect));
        let out = draw_m(
            &mut cover,
            &camera,
            PolicyOutput::Covered,
            &regions,
            Some(soft_edge_matte()),
        );
        // Pixels 0..6 from the square's corner sample only the
        // transparent 4x4 texels (2 frame pixels a texel).
        let corner = rect(8, 8, 6, 6);
        assert_camera(&out, &composite, corner);
        for (x, y) in positions(corner) {
            assert_ne!(pixel(&out, x, y), COLOUR_PIXEL, "({x}, {y})");
            assert_ne!(
                pixel(&out, x, y),
                opaque(pixel(&camera, x, y)),
                "({x}, {y})"
            );
        }
        let mut plain = cover_with(camera.size(), settings(CoverStyle::Emoji), artwork());
        let expected = draw_m(
            &mut plain,
            &composite,
            PolicyOutput::Covered,
            &regions,
            None,
        );
        assert!(pixels(&out) == pixels(&expected), "{effect:?}");
        let over_camera = draw_m(&mut plain, &camera, PolicyOutput::Covered, &regions, None);
        assert_ne!(
            pixel(&out, 150, 10),
            pixel(&over_camera, 150, 10),
            "{effect:?}: the 1x1 blur sampled the camera"
        );
    }
}

/// A `Covered` frame of one detected face, drawn with no matte, is not
/// kept: the freeze after it draws the solid cover. The same frame with a
/// matte is kept and frozen.
#[test]
fn a_frame_drawn_without_a_matte_is_never_kept() {
    let camera = camera();
    let face = [detected_as(rect(60, 20, 40, 48), 1, RegionDraw::AsStyle)];
    for effect in EFFECTS {
        for matte in [None, Some(soft_edge_matte())] {
            let kept = matte.is_some();
            let mut cover = bg_cover(with_effect(keeping(CoverStyle::Mosaic), effect));
            let drawn = draw_m(&mut cover, &camera, PolicyOutput::Covered, &face, matte);
            let plan = fake_plan(frame(&camera).stamp(), FREEZE, &[]);
            let mut out = uniform(camera.size(), [0; 4]);
            let (result, solid) =
                run_cover_reporting(&mut cover, frame(&camera), &plan, out.frame_mut());
            result.unwrap();
            assert_eq!(solid, !kept, "{effect:?}, matte {kept}");
            if kept {
                assert!(pixels(&out) == pixels(&drawn));
            }
        }
    }
}

/// Composes one frame at `millis` through `compose_with_matte`, with a
/// stand request for 0 ms when `stand`; returns whether it stood.
fn stood_at(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    millis: u64,
    stand: bool,
    matte: Option<Matte>,
) -> bool {
    let input = camera.frame(
        fixed_generation(1),
        millis,
        CaptureTime::from_duration(time(millis)),
    );
    let face = [held_blur(rect(60, 20, 40, 48), 1)];
    let plan = if stand {
        fake_plan_standing(
            input.stamp(),
            PolicyOutput::Covered,
            &face,
            CaptureTime::from_duration(time(0)),
        )
    } else {
        fake_plan(input.stamp(), PolicyOutput::Covered, &face)
    };
    let matte = matte.map(|m| run_on(m, input));
    let mut slot = uniform(camera.size(), [0; 4]);
    let output = compose_with_matte(
        input,
        &plan,
        matte.as_ref(),
        &PolicyConfig::default(),
        cover,
        OutputLoan::new(slot.frame_mut()),
    );
    assert_eq!(output.fallback(), None);
    output.stood()
}

/// Kept at 0 ms with a matte; a live frame without one at 40 ms; a request
/// at 80 ms does not stand on the 0 ms frame. Without the 40 ms frame it
/// does.
#[test]
fn a_no_matte_live_frame_stops_a_stand_on_an_older_kept_frame() {
    let camera = camera();
    for effect in EFFECTS {
        for gap in [true, false] {
            let mut cover = bg_cover(with_effect(mask_hold(), effect));
            assert!(!stood_at(
                &mut cover,
                &camera,
                0,
                false,
                Some(soft_edge_matte())
            ));
            if gap {
                assert!(!stood_at(&mut cover, &camera, 40, false, None));
            }
            let stood = stood_at(&mut cover, &camera, 80, true, Some(soft_edge_matte()));
            assert_eq!(stood, !gap, "{effect:?}, no-matte frame {gap}");
        }
    }
}

/// A kept frame drawn under 흐림 is not frozen after 이미지 is set.
#[test]
fn a_kept_frame_from_another_background_setting_is_dropped() {
    let camera = camera();
    let face = [detected_as(rect(60, 20, 40, 48), 1, RegionDraw::AsStyle)];
    let keeping = keeping(CoverStyle::Mosaic);
    let mut cover = bg_cover(with_effect(keeping, BackgroundEffect::Blur));
    draw_m(
        &mut cover,
        &camera,
        PolicyOutput::Covered,
        &face,
        Some(soft_edge_matte()),
    );
    cover.set_settings(with_effect(keeping, BackgroundEffect::Picture));
    let plan = fake_plan(frame(&camera).stamp(), FREEZE, &[]);
    let mut out = uniform(camera.size(), [0; 4]);
    let (result, solid) = run_cover_reporting(&mut cover, frame(&camera), &plan, out.frame_mut());
    result.unwrap();
    assert!(solid, "froze a frame drawn under the other background");
}

/// A cover built under 그대로 has no buffers for an effect: given one by
/// `set_settings`, it refuses every frame rather than draw the camera.
#[test]
fn an_effect_set_on_a_cover_built_without_one_refuses_frames() {
    let camera = camera();
    for effect in EFFECTS {
        let mut cover = bg_cover(settings(CoverStyle::Mosaic));
        cover.set_settings(with_effect(settings(CoverStyle::Mosaic), effect));
        for policy in [PolicyOutput::Covered, SHOW, BLUR] {
            let regions = if policy == PolicyOutput::Covered {
                &faces()[..]
            } else {
                &[]
            };
            let drawn = try_draw_m(&mut cover, &camera, policy, regions, Some(flat_matte(255)));
            assert!(drawn.is_err(), "{effect:?} {policy:?}");
        }
    }
}

/// `FaceNotFound(StrongBlur)` under 이미지: the blurred camera over the
/// picture by the matte; the picture alone with none.
#[test]
fn strong_blur_face_lost_under_image_composites_the_blurred_camera() {
    let camera = camera();
    let blurred = pixels(&strong_blur_of(&camera));
    let picture = pixels(&the_picture());
    let image = with_effect(settings(CoverStyle::Mosaic), BackgroundEffect::Picture);
    for (matte, expected) in [
        (Some(flat_matte(255)), &blurred),
        (Some(flat_matte(0)), &picture),
        (None, &picture),
    ] {
        let mut cover = bg_cover(image);
        let out = draw_m(&mut cover, &camera, BLUR, &[], matte);
        assert!(pixels(&out) == *expected);
    }
    let mut cover = bg_cover(with_effect(
        settings(CoverStyle::Mosaic),
        BackgroundEffect::Blur,
    ));
    let out = draw_m(&mut cover, &camera, BLUR, &[], Some(flat_matte(0)));
    assert!(pixels(&out) == blurred, "흐림: the whole frame blurred");
}

/// "Show as is" under 이미지: the camera inside the matte's ellipse, the
/// picture outside it.
#[test]
fn show_as_is_under_image_is_the_person_over_the_picture() {
    let camera = camera();
    let picture = the_picture();
    let mut cover = bg_cover(with_effect(
        settings(CoverStyle::Mosaic),
        BackgroundEffect::Picture,
    ));
    let out = draw_m(&mut cover, &camera, SHOW, &[], Some(soft_edge_matte()));
    // The ellipse's centre (128, 84) of 256 x 144 is (80, 52.5) here.
    assert_camera(&out, &camera, rect(70, 45, 20, 20));
    let corner = rect(0, 0, 20, 20);
    for (x, y) in positions(corner) {
        assert_eq!(pixel(&out, x, y), pixel(&picture, x, y));
    }
}

/// The mandatory "model returns nothing" case (`testing.md`): with no
/// matte, every state follows ADR-0028's item 4 under both effects; the
/// whole-frame cover and the freeze are as without an effect. The "model
/// errors or times out" case is added with the pipeline's change
/// (ADR-0028, item 8): a fault of the background model reaches the cover
/// as no matte.
#[test]
fn background_follows_cover_policy_when_model_returns_nothing() {
    let camera = camera();
    let plain = settings(CoverStyle::Mosaic);
    for effect in EFFECTS {
        let backdrop = backdrop_of(effect);
        for policy in every_policy() {
            let regions = match policy {
                PolicyOutput::Covered | PolicyOutput::Holding => &faces()[..],
                _ => &[],
            };
            let mut cover = bg_cover(with_effect(plain, effect));
            let out = draw_m(&mut cover, &camera, policy, regions, None);
            let expected = match (policy, effect) {
                (
                    PolicyOutput::FaceNotFound(
                        FaceLostSetting::WholeFrameCover | FaceLostSetting::Freeze,
                    ),
                    _,
                ) => draw_m(&mut bg_cover(plain), &camera, policy, regions, None),
                (_, BackgroundEffect::Picture) | (BLUR, _) => backdrop_of(effect),
                _ => draw_m(
                    &mut cover_with(camera.size(), plain, artwork()),
                    &backdrop,
                    policy,
                    regions,
                    None,
                ),
            };
            assert!(pixels(&out) == pixels(&expected), "{effect:?} {policy:?}");
        }
    }
}

const BLUE: [u8; 4] = [0xFF, 0, 0, 0xFF];
const RED: [u8; 4] = [0, 0, 0xFF, 0xFF];

/// A 256 x 144 matte whose weight at (column, row) is `alpha`.
fn matte_of(alpha: impl Fn(usize, usize) -> u8) -> Matte {
    let mut matte = Matte::new(256, 144).unwrap();
    for (i, weight) in matte.alpha_mut().iter_mut().enumerate() {
        *weight = alpha(i % 256, i / 256);
    }
    matte
}

/// What 흐림 sends under "show as is" for `camera` with `matte`.
fn blur_composite(camera: &FrameBuffer, matte: Matte) -> FrameBuffer {
    let blur = with_effect(settings(CoverStyle::Mosaic), BackgroundEffect::Blur);
    let mut cover = cover_with(camera.size(), blur, artwork());
    draw_m(&mut cover, camera, SHOW, &[], Some(matte))
}

/// 160 x 90, blue left of column 76 and red from it, the matte the red
/// half: frame column `x` reads matte column 1.6 x, so columns up to 75
/// read weights at or below 120 (0) and from 76 at or above 121 (255),
/// and with factor 2 small texel 38 begins at column 76. Where the
/// composite's alpha is 0 the backdrop shows: columns 0..=74 hold no red
/// at all (a background texel takes nothing from a person texel in any
/// pass, and a flat blue rounds nowhere). Column 75 is up-scaled a
/// quarter from texel 38 (red, its own tile mean): some red, at most a
/// quarter of it rounded (64). The strong blur
/// spreads red about eight texels into the blue.
#[test]
fn the_backdrop_beside_a_red_person_holds_no_red() {
    let camera = filled(size(160, 90), |x, _| if x < 76 { BLUE } else { RED });
    let out = blur_composite(&camera, matte_of(|x, _| if x <= 120 { 0 } else { 255 }));
    for y in 0..90 {
        for x in 0..=74 {
            assert_eq!(pixel(&out, x, y)[2], 0, "({x}, {y})");
        }
        let red = pixel(&out, 75, y)[2];
        assert!(0 < red && red <= 255_u8.div_ceil(4), "(75, {y}): {red}");
    }
}

/// `FaceNotFound(StrongBlur)` under 흐림 with a matte: the person is what
/// is blurred, so the whole frame is the strong blur, byte for byte, never
/// the backdrop made without the person; with either soft-edged matte and
/// a flat half matte.
#[test]
fn face_lost_blur_under_blur_with_a_matte_is_the_whole_strong_blur() {
    let camera = camera();
    let blurred = pixels(&strong_blur_of(&camera));
    let blur = with_effect(settings(CoverStyle::Mosaic), BackgroundEffect::Blur);
    let mattes = [
        soft_edge_matte(),
        garim_render::hooks::soft_edge_matte_square(),
        flat_matte(128),
    ];
    for (i, matte) in mattes.into_iter().enumerate() {
        let out = draw_m(&mut bg_cover(blur), &camera, BLUR, &[], Some(matte));
        assert!(pixels(&out) == blurred, "matte {i}");
    }
}

/// A frame with a partial last tile column and row draws the weighted
/// backdrop with both matte sizes. 161 x 91 (factor 3; 54 x 31 tiles, the
/// last column 2 wide and the last row 1 high) under `Covered` with one
/// region: `Ok`. An exact step cannot be had at 161 wide: column x reads
/// matte index 256 x / 161, whole only at x = 0 and 161, as 161 and 256
/// share no factor. So the step is checked at 200 x 113 (factor 3; 67 x
/// 38 tiles, the last column 2 wide and the last row 2 high): column x
/// reads index 1.28 x, whole at multiples of 25, and column 50 reads index
/// 64 exactly while tile 17 begins at column 51 (index 65.28). With
/// indices up to 64 background and from 65 person, tiles 0..=16 are all
/// background and 17.. all person. Blue up to column 50, red from 51:
/// columns 0..=49 up-scale from texels 16 and below only (column 49 sits
/// on texel 16's centre), so they hold no red at all. Column 50 is 2/6 of
/// texel 17, a person texel, which takes some blue from the background
/// texels beside it (the fill keeps the person out of the background, not
/// the reverse): some red, at most 2/6 of it, (255 * 6 * 2 + 18) / 36 = 85.
#[test]
fn a_partial_tile_frame_draws_the_weighted_backdrop_with_both_mattes() {
    let sizes = [(256, 144), (256, 256)];
    let blur = with_effect(settings(CoverStyle::Mosaic), BackgroundEffect::Blur);
    let odd = pattern(size(161, 91));
    for (width, height) in sizes {
        let mut matte = Matte::new(width, height).unwrap();
        matte.alpha_mut().fill(200);
        let mut cover = cover_with(odd.size(), blur, artwork());
        let face = [region(rect(40, 20, 50, 60))];
        let drawn = try_draw_m(&mut cover, &odd, PolicyOutput::Covered, &face, Some(matte));
        assert!(drawn.is_ok(), "{width} x {height}");
    }
    let camera = filled(size(200, 113), |x, _| if x <= 50 { BLUE } else { RED });
    for (width, height) in sizes {
        let mut matte = Matte::new(width, height).unwrap();
        for (i, weight) in matte.alpha_mut().iter_mut().enumerate() {
            *weight = if i % width <= 64 { 0 } else { 255 };
        }
        let mut cover = cover_with(camera.size(), blur, artwork());
        let out = draw_m(&mut cover, &camera, SHOW, &[], Some(matte));
        for y in 0..113 {
            for x in 0..=49 {
                assert_eq!(pixel(&out, x, y)[2], 0, "{width} x {height}: ({x}, {y})");
            }
            let red = pixel(&out, 50, y)[2];
            assert!(0 < red && red <= 85, "{width} x {height}: (50, {y}): {red}");
        }
    }
}

/// The weighted draw cannot be made to fail through `FrameCover`: the
/// cover refuses a frame of another size than it was built for before the
/// composite runs, and with a frame of its own size every row the blur and
/// the blend read exists. So this pins the public path: under 흐림 with a
/// matte and a `Covered` plan (the weighted path), a frame of another size
/// sends the neutral frame. The weighted draw's own failure is reachable
/// only at the `Composite` level, where
/// `the_weights_are_zero_after_a_draw_and_after_a_failed_draw` provokes it
/// (a frame 160 x 40 against a 160 x 90 blur: the downscale reads a
/// missing row).
#[test]
fn a_failed_weighted_draw_is_the_neutral_frame() {
    let short = pattern(size(160, 40));
    let input = frame(&short);
    let mut matte = soft_edge_matte();
    matte.commit(input.stamp());
    let plan = fake_plan(input.stamp(), PolicyOutput::Covered, &faces());
    let blur = with_effect(settings(CoverStyle::Mosaic), BackgroundEffect::Blur);
    let mut cover = bg_cover(blur);
    let mut slot = uniform(short.size(), [0; 4]);
    let output = compose_with_matte(
        input,
        &plan,
        Some(&matte),
        &PolicyConfig::default(),
        &mut cover,
        OutputLoan::new(slot.frame_mut()),
    );
    assert!(output.is_neutral());
    let (bytes, stride) = output.plane();
    for y in 0..40 {
        let row = &bytes[y * stride..][..4 * 160];
        assert!(
            row.chunks(4).all(|px| px == [0x80, 0x80, 0x80, 0xFF]),
            "row {y}"
        );
    }
}

/// 240 x 135 (factor 3; frame position p reads matte index 16 p / 15 on
/// both axes): the matte's background is a hole at columns 128..=143 and
/// rows 64..=79, read only by small texels 40..=44 across and 20..=24 down
/// (tile 40 begins at frame column 120, matte column 128 exactly; tile 45
/// at 135, column 144), so those texels weigh 255 and all others 0. The
/// camera is green in that island, red around it. Every island texel takes
/// only island texels: the backdrop there is the island's own green, and
/// at the frame columns and rows that read one small texel alone (x = 1
/// mod 3) it is green exactly; the strong blur brings red in.
#[test]
fn a_background_island_inside_the_person_is_its_own_tile_mean() {
    const GREEN: [u8; 4] = [0, 0xFF, 0, 0xFF];
    let island = |x: u32, y: u32| (120..135).contains(&x) && (60..75).contains(&y);
    let camera = filled(
        size(240, 135),
        |x, y| if island(x, y) { GREEN } else { RED },
    );
    let hole = |x: usize, y: usize| (128..=143).contains(&x) && (64..=79).contains(&y);
    let out = blur_composite(&camera, matte_of(|x, y| if hole(x, y) { 0 } else { 255 }));
    let blurred = strong_blur_of(&camera);
    for y in (61..=73).step_by(3) {
        for x in (121..=133).step_by(3) {
            assert_eq!(pixel(&out, x, y), GREEN, "({x}, {y})");
            assert_ne!(pixel(&blurred, x, y), GREEN, "({x}, {y})");
        }
    }
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(16))]
    /// The weighted backdrop is a mix of tile means: every channel of the
    /// composite lies within that channel's range over the camera frame.
    #[test]
    fn the_weighted_backdrop_stays_within_the_frames_channel_range(
        seed in proptest::prelude::any::<u64>(),
        block in 1usize..48,
    ) {
        let noise = |a: u64, b: u64| ((a << 32 | b) ^ seed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let camera = filled(size(160, 90), |x, y| {
            let v = noise(u64::from(x / 7), u64::from(y / 5)).to_le_bytes();
            [v[3] / 2 + 40, v[4] / 3 + 90, v[5] / 4 + 10, 0xFF]
        });
        let matte = matte_of(|x, y| (noise(x as u64 / block as u64, y as u64 / block as u64) >> 56) as u8);
        let out = blur_composite(&camera, matte);
        let range = |b: &FrameBuffer, c: usize| {
            let all = pixels(b).into_iter().map(|p| p[c]);
            (all.clone().min().unwrap(), all.max().unwrap())
        };
        for c in 0..3 {
            let (low, high) = range(&camera, c);
            let (out_low, out_high) = range(&out, c);
            proptest::prop_assert!(low <= out_low && out_high <= high, "channel {}", c);
        }
    }
}

/// `picture` is the application's number for the picture it asks for; the
/// cover does not read it. Settings that differ only there are unequal (so
/// asking for another picture is a change of settings) and covers built
/// from them draw byte for byte the same, under every state and effect.
#[test]
fn settings_that_differ_only_in_the_picture_are_unequal_and_draw_identically() {
    let camera = camera();
    let named = |settings: RenderSettings, id: u8| RenderSettings {
        picture: std::num::NonZeroU8::new(id),
        ..settings
    };
    let plain = settings(CoverStyle::Mosaic);
    assert_ne!(plain, named(plain, 1));
    assert_ne!(named(plain, 1), named(plain, 2));
    for effect in [
        BackgroundEffect::None,
        BackgroundEffect::Blur,
        BackgroundEffect::Picture,
    ] {
        for policy in every_policy() {
            let regions = match policy {
                PolicyOutput::Covered | PolicyOutput::Holding => &faces()[..],
                _ => &[],
            };
            let base = with_effect(plain, effect);
            let expected = draw_m(&mut bg_cover(base), &camera, policy, regions, None);
            for id in [1, 9] {
                let mut cover = bg_cover(named(base, id));
                let out = draw_m(&mut cover, &camera, policy, regions, None);
                assert!(
                    pixels(&out) == pixels(&expected),
                    "{effect:?} {policy:?} {id}"
                );
            }
        }
    }
}
