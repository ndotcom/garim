// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's own picture under 이모지 (ADR-0015, amendment of
//! 2026-12-15): drawn where an emoji would be; while the cover holds no
//! picture, every face is blurred over its region by the same blur a region
//! whose emoji cannot be drawn gets, never left bare.

use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
use garim_core::{CoverRegion, FrameBuffer, PixelRect, PolicyOutput, TrackId};
use garim_render::{CoverArtwork, FrameCover};

use crate::common::*;
use crate::hold::{held_blur, landmarks_in, mask_hold};

/// What `cover` draws for `regions` under `policy` on the frame captured
/// at `millis`.
fn drawn(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    millis: u64,
    policy: PolicyOutput,
    regions: &[CoverRegion],
) -> FrameBuffer {
    let input = camera.frame(fixed_generation(1), millis, at(millis));
    let plan = fake_plan(input.stamp(), policy, regions);
    let mut out = uniform(camera.size(), [0xEE; 4]);
    run_cover(cover, input, &plan, out.frame_mut()).unwrap();
    out
}

/// A tracked face in `area` with turned eyes, so placement, roll and
/// steadiness all take part.
fn turned_face(area: PixelRect) -> CoverRegion {
    let mut landmarks = landmarks_in(area);
    landmarks.left_eye.y += 4;
    CoverRegion::new(area, Some(TrackId(1)), Some(landmarks)).unwrap()
}

/// The own picture, and a bundled emoji of the same pixels, are drawn
/// identically over two frames of a moving face.
#[test]
fn the_own_picture_is_drawn_where_an_emoji_would_be() {
    let camera = pattern(size(120, 90));
    let frames = [
        turned_face(rect(30, 20, 40, 44)),
        turned_face(rect(36, 22, 40, 44)),
    ];
    let bundled = CoverArtwork {
        emoji: std::array::from_fn(|_| own_picture()),
        ..artwork()
    };
    let mut own = cover_with(
        camera.size(),
        own_choice(),
        artwork_with_own(Some(own_picture())),
    );
    let mut emoji = cover_with(
        camera.size(),
        settings(garim_core::CoverStyle::Emoji),
        bundled,
    );
    for (millis, face) in frames.into_iter().enumerate() {
        let millis = millis as u64;
        let got = drawn(&mut own, &camera, millis, PolicyOutput::Covered, &[face]);
        let expected = drawn(&mut emoji, &camera, millis, PolicyOutput::Covered, &[face]);
        assert!(
            frame(&got).plane().0 == frame(&expected).plane().0,
            "frame {millis}"
        );
        let (cx, cy) = (face.rect().x as u32 + 20, face.rect().y as u32 + 22);
        assert_ne!(pixel(&got, cx, cy), opaque(pixel(&camera, cx, cy)), "drawn");
    }
}

/// Every pixel of `area` in `got` equals the hold's region blur of the same
/// rectangle; every pixel outside it is the camera's.
fn assert_region_blurred(got: &FrameBuffer, camera: &FrameBuffer, area: PixelRect) {
    let mut blur = cover(camera.size(), mask_hold());
    let expected = drawn(
        &mut blur,
        camera,
        0,
        PolicyOutput::Covered,
        &[held_blur(area, 1)],
    );
    let mut differs_from_camera = 0;
    for (x, y) in positions(whole(camera)) {
        let inside = area.contains(garim_core::PixelPoint {
            x: x as i32,
            y: y as i32,
        });
        let camera_pixel = opaque(pixel(camera, x, y));
        if inside {
            assert_eq!(pixel(got, x, y), pixel(&expected, x, y), "({x}, {y})");
            differs_from_camera += usize::from(pixel(got, x, y) != camera_pixel);
        } else {
            assert_eq!(pixel(got, x, y), camera_pixel, "({x}, {y}) outside");
        }
    }
    assert!(differs_from_camera > 0, "the region is not the camera's");
}

fn without_picture(camera: &FrameBuffer) -> FrameCover {
    cover_with(camera.size(), own_choice(), artwork_with_own(None))
}

#[test]
fn own_with_no_picture_blurs_the_region() {
    let camera = pattern(size(96, 64));
    let area = rect(30, 12, 32, 36);
    let face = CoverRegion::new(area, Some(TrackId(1)), Some(landmarks_in(area))).unwrap();
    let got = drawn(
        &mut without_picture(&camera),
        &camera,
        0,
        PolicyOutput::Covered,
        &[face],
    );
    assert_region_blurred(&got, &camera, area);
}

#[test]
fn own_with_no_picture_blurs_the_region_also_while_holding() {
    let camera = pattern(size(96, 64));
    let area = rect(30, 12, 32, 36);
    let held = CoverRegion::new(area, Some(TrackId(1)), None).unwrap();
    let got = drawn(
        &mut without_picture(&camera),
        &camera,
        0,
        PolicyOutput::Holding,
        &[held],
    );
    assert_region_blurred(&got, &camera, area);
}
