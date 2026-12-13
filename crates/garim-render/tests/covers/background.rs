// SPDX-License-Identifier: GPL-3.0-or-later
//! The background effect (ADR-0028): the composite under the matte, what
//! is drawn with no usable matte, the covers over the composite, and what
//! is kept. Synthetic frames, pictures and mattes only.

use garim_core::test_support::{
    fake_plan, fake_plan_standing, fixed_generation, run_cover_reporting, run_cover_with_matte,
};
use garim_core::{
    CaptureTime, CoverRegion, CoverStyle, FaceLostSetting, Frame, FrameBuffer, Matte, OutputLoan,
    PolicyConfig, PolicyOutput, RegionDraw, StageError, WholeFrameFill, compose_with_matte,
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

/// The fitted picture, as the whole-frame picture cover draws it.
fn the_picture() -> FrameBuffer {
    let image = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(WholeFrameFill::Image));
    let mut cover = bg_cover(settings(CoverStyle::Mosaic));
    draw_m(&mut cover, &camera(), image, &[], None)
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

/// The compositor's edge table: `round(255 * smoothstep(0.25, 0.75, i /
/// 255))`, the blend weight of a filtered weight of `i` 255ths.
fn edge_curve(i: u32) -> u32 {
    let t = ((i as f32 / 255.0 - 0.25) / 0.5).clamp(0.0, 1.0);
    (255.0 * t * t * (3.0 - 2.0 * t)).round() as u32
}

/// Zero-slope mattes (the picture moves nothing): a flat weight of 128
/// 255ths blends every pixel by the edge table's entry for 128 (129); a
/// matte whose column `i` holds `i` 255ths gives frame column `x` the
/// weight read at `u = 256 x / W` (the inverse of the segmenter's
/// mapping) in 255ths, rounded to nearest (no tap falls on a half), then
/// the table's entry for it.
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
        let expected = mixed(pixel(&camera, x, y), pixel(&picture, x, y), 129);
        assert_eq!(edge_curve(128), 129);
        assert_eq!(pixel(&out, x, y), expected, "({x}, {y})");
    }
    let mut gradient = flat_matte(0);
    let (slope, offset, plain) = gradient.planes_mut();
    assert!(slope.iter().all(|&s| s == 0.0));
    for (row, plain_row) in offset
        .as_chunks_mut::<256>()
        .0
        .iter_mut()
        .zip(plain.as_chunks_mut::<256>().0)
    {
        for (i, (weight, plain)) in row.iter_mut().zip(plain_row).enumerate() {
            *weight = i as f32 / 255.0;
            *plain = *weight;
        }
    }
    let out = draw_m(&mut cover, &camera, SHOW, &[], Some(gradient));
    for (x, y) in positions(whole(&camera)) {
        let at = 256 * x;
        let fraction = (at % 160) * 256 / 160;
        let weight = edge_curve((at / 160 + u32::from(fraction >= 128)).min(255));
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
            small.planes_mut().1.fill(1.0);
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
    small.planes_mut().1.fill(1.0);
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

/// A matte run two frames before this one, past `MATTE_AGE_BOUND`, is no
/// matte: under 이미지 and `Covered` the picture alone is drawn, though the
/// matte says person everywhere.
#[test]
fn a_matte_older_than_the_bound_draws_the_picture_alone() {
    let camera = camera();
    let mut old = flat_matte(255);
    old.commit(camera.frame(fixed_generation(1), 0, at(0)).stamp());
    let input = camera.frame(fixed_generation(1), 2, at(67));
    let plan = fake_plan(input.stamp(), PolicyOutput::Covered, &faces());
    let image = with_effect(settings(CoverStyle::Mosaic), BackgroundEffect::Picture);
    let mut cover = bg_cover(image);
    let mut out = filled(camera.size(), |_, _| [0xEE; 4]);
    run_cover_with_matte(&mut cover, input, &plan, Some(&old), out.frame_mut()).unwrap();
    assert!(pixels(&out) == pixels(&the_picture()));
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
                        FaceLostSetting::WholeFrameCover(_) | FaceLostSetting::Freeze,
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
