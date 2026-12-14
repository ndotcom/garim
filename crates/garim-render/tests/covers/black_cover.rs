// SPDX-License-Identifier: GPL-3.0-or-later
//! The whole-frame solid cover and the freeze's fall-back are pure black
//! whatever the style, the background effect and the mask colour
//! (ADR-0004, amendment of 2026-12-14); the background effect's backdrop
//! without a picture keeps the mask colour.

use std::time::Duration;

use garim_core::test_support::{
    fake_plan, fixed_generation, run_cover_reporting, run_cover_with_matte,
};
use garim_core::{
    CaptureTime, CoverRegion, CoverStyle, FREEZE_BOUND, FaceLandmarks, FaceLostSetting,
    FrameBuffer, LandmarkPoint, Matte, PixelRect, PolicyOutput, TrackId, WholeFrameFill,
};
use garim_render::hooks::soft_edge_matte;
use garim_render::{BackgroundEffect, Bgr, FrameCover, RenderSettings};

use crate::common::*;

const SOLID: PolicyOutput =
    PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(WholeFrameFill::Solid));
const IMAGE: PolicyOutput =
    PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(WholeFrameFill::Image));
const FREEZE: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
const EVERY_EFFECT: [BackgroundEffect; 3] = [
    BackgroundEffect::None,
    BackgroundEffect::Blur,
    BackgroundEffect::Picture,
];
const WHITE: Bgr = Bgr {
    blue: 0xFF,
    green: 0xFF,
    red: 0xFF,
};
const FACE: PixelRect = PixelRect {
    x: 10,
    y: 8,
    width: 16,
    height: 18,
};

/// A region of a face detected in its frame (landmarks and a track), so a
/// `Covered` frame of it may be kept for the freeze.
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

/// What `cover` draws for `camera` (generation 1) at `time` under `policy`
/// and `regions`, and whether it said it drew the solid cover instead.
/// With `matte` (stamped as run on this frame) the flag is not reported
/// (`None`): no entry point takes a matte and reports it.
fn drawn(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    time: Duration,
    (policy, regions): (PolicyOutput, &[CoverRegion]),
    matte: Option<Matte>,
) -> (FrameBuffer, Option<bool>) {
    let frame = camera.frame(fixed_generation(1), 0, CaptureTime::from_duration(time));
    let plan = fake_plan(frame.stamp(), policy, regions);
    let mut out = uniform(camera.size(), [0xEE; 4]);
    let solid = match matte {
        Some(mut matte) => {
            matte.commit(frame.stamp());
            run_cover_with_matte(cover, frame, &plan, Some(&matte), out.frame_mut()).unwrap();
            None
        }
        None => {
            let (result, solid) = run_cover_reporting(cover, frame, &plan, out.frame_mut());
            result.unwrap();
            Some(solid)
        }
    };
    (out, solid)
}

fn assert_black(out: &FrameBuffer, case: &str) {
    for (x, y) in positions(whole(out)) {
        assert_eq!(pixel(out, x, y), WHOLE_FRAME_BLACK, "{case}: ({x}, {y})");
    }
}

/// Every byte of the plane, padding included.
fn bytes(buffer: &FrameBuffer) -> Vec<u8> {
    frame(buffer).plane().0.to_vec()
}

/// Cases (a) to (d) of the black cover for one cover's settings; the cover
/// holds no whole-frame picture (`artwork()`).
fn assert_black_fills(settings: RenderSettings, case: &str) {
    let camera = pattern(size(40, 30));
    let fresh = || cover(camera.size(), settings);
    let start = Duration::from_secs(5);
    // (a) the solid whole-frame cover; (b) the picture cover with no picture.
    for policy in [SOLID, IMAGE] {
        let (out, _) = drawn(&mut fresh(), &camera, start, (policy, &[]), None);
        assert_black(&out, &format!("{case}, {policy:?}"));
    }
    // (c) the freeze with no kept frame.
    let (out, solid) = drawn(&mut fresh(), &camera, start, (FREEZE, &[]), None);
    assert_eq!(solid, Some(true), "{case}, freeze: not reported");
    assert_black(&out, &format!("{case}, freeze with nothing kept"));
    // (d) a kept frame, sent inside the bound and black past it. Under an
    // effect only a frame drawn with a matte is kept.
    let mut cover = fresh();
    let matte = (settings.background != BackgroundEffect::None).then(soft_edge_matte);
    let face = [detected(FACE)];
    let (kept, _) = drawn(
        &mut cover,
        &camera,
        start,
        (PolicyOutput::Covered, &face),
        matte,
    );
    let limit = start + FREEZE_BOUND;
    let (inside, solid) = drawn(&mut cover, &camera, limit, (FREEZE, &[]), None);
    assert_eq!(solid, Some(false), "{case}: the kept frame was not sent");
    assert!(bytes(&inside) == bytes(&kept), "{case}: not the kept frame");
    let past = limit + Duration::from_nanos(1);
    let (out, solid) = drawn(&mut cover, &camera, past, (FREEZE, &[]), None);
    assert_eq!(solid, Some(true), "{case}, past the bound: not reported");
    assert_black(&out, &format!("{case}, freeze past the bound"));
}

/// Every style, every background effect and two mask colours: the
/// whole-frame solid cover, the picture cover with no picture, and the
/// freeze's fall-back (nothing kept, or the kept frame past its bound) are
/// black at every pixel. 마스크 is also run with its hold on, the default
/// style's real settings.
#[test]
fn the_whole_frame_and_freeze_fills_are_black_under_every_style_and_background_effect() {
    let held_mask = RenderSettings {
        mask_hold: true,
        ..keeping(CoverStyle::Mask)
    };
    let every_style = EVERY_STYLE.map(keeping).into_iter().chain([held_mask]);
    for style in every_style {
        for background in EVERY_EFFECT {
            for colour in [WHITE, COLOUR] {
                let settings = RenderSettings {
                    colour,
                    background,
                    ..style
                };
                let case = format!(
                    "{:?} hold {} {background:?} {colour:?}",
                    style.style, style.mask_hold
                );
                assert_black_fills(settings, &case);
            }
        }
    }
}

/// 배경 이미지 with no picture and no matte: the backdrop, which here is the
/// whole frame, is the mask colour, not the whole-frame cover's black.
#[test]
fn the_background_backdrop_without_a_picture_keeps_the_mask_colour() {
    let camera = pattern(size(40, 30));
    for (colour, expected) in [(WHITE, [0xFF; 4]), (COLOUR, COLOUR_PIXEL)] {
        let settings = RenderSettings {
            colour,
            background: BackgroundEffect::Picture,
            ..settings(CoverStyle::Mosaic)
        };
        let mut cover = cover(camera.size(), settings);
        let face = [region(FACE)];
        let (out, _) = drawn(
            &mut cover,
            &camera,
            Duration::ZERO,
            (PolicyOutput::Covered, &face),
            None,
        );
        assert_all(&out, whole(&out), expected);
    }
}
