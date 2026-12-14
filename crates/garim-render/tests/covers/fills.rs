// SPDX-License-Identifier: GPL-3.0-or-later
//! The privacy obligation of `garim_core::Cover` for every state, the fills,
//! and the byte-level contract (every byte written, alpha opaque).

use garim_core::test_support::{assert_cover_writes_every_byte, run_cover};
use garim_core::{
    CoverRegion, CoverStyle, FaceLandmarks, FaceLostSetting, FrameMut, LandmarkPoint, PixelFormat,
    PixelRect, PolicyOutput, Recovery, Stage, StageError, TrackId, WholeFrameFill,
};
use garim_render::{Bgr, FrameCover};
use proptest::prelude::*;

use crate::common::*;

/// A camera picture of one value that no cover writes.
const MARKER: [u8; 4] = [0x11, 0x22, 0x33, 0x44];

/// Region sets on a 96x64 frame: inside, at each edge, 64 regions, and two
/// that overlap.
fn region_sets() -> Vec<Vec<PixelRect>> {
    let grid = (0..64)
        .map(|i| rect(12 * (i % 8), 8 * (i / 8), 12, 8))
        .collect();
    vec![
        vec![rect(10, 10, 20, 20)],
        vec![rect(0, 20, 10, 10)],
        vec![rect(86, 20, 10, 10)],
        vec![rect(30, 0, 10, 10)],
        vec![rect(30, 54, 10, 10)],
        grid,
        vec![rect(10, 10, 30, 30), rect(25, 25, 30, 30)],
    ]
}

/// `draw_with` under 마스크 with transparent artwork and the hold off: the
/// renderer's plain `fill` alone. No product setting produces this input;
/// the product reaches `fill` through 마스크's fill, the mosaic's corner
/// fallback and the solid covers. The artwork over the fill is tested in
/// `artwork.rs`.
fn draw_fill(
    style: CoverStyle,
    input: &garim_core::FrameBuffer,
    policy: PolicyOutput,
    regions: &[PixelRect],
) -> garim_core::FrameBuffer {
    let mut cover = cover_with(input.size(), settings(style), clear_artwork());
    draw(&mut cover, input, policy, regions)
}

#[test]
fn fills_hold_no_camera_pixel() {
    let camera = uniform(size(96, 64), MARKER);
    for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
        for rects in region_sets() {
            let out = draw_fill(CoverStyle::Mask, &camera, policy, &rects);
            for area in rects {
                assert_all(&out, area, COLOUR_PIXEL);
            }
        }
    }
}

proptest! {
    #[test]
    fn the_fill_contains_the_region_for_any_region(
        x in -10_i32..60, y in -10_i32..40, width in 1_u32..70, height in 1_u32..50,
    ) {
        let camera = uniform(size(48, 32), MARKER);
        let wanted = rect(x, y, width, height);
        let Some(inside) = wanted.clamped_to(camera.size()) else {
            return Ok(());
        };
        let out = draw_fill(CoverStyle::Mask, &camera, PolicyOutput::Covered, &[wanted]);
        for (px, py) in positions(inside) {
            prop_assert_eq!(pixel(&out, px, py), COLOUR_PIXEL, "pixel ({}, {})", px, py);
        }
    }
}

#[test]
fn pixels_outside_the_regions_are_the_camera_picture() {
    let camera = pattern(size(96, 64));
    let rects = [rect(10, 10, 20, 20), rect(50, 30, 30, 34)];
    for style in EVERY_STYLE {
        for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
            let out = draw_fill(style, &camera, policy, &rects);
            for (x, y) in positions(whole(&camera)) {
                let point = garim_core::PixelPoint {
                    x: x as i32,
                    y: y as i32,
                };
                if rects.iter().any(|r| r.contains(point)) {
                    continue;
                }
                assert_eq!(pixel(&out, x, y), opaque(pixel(&camera, x, y)));
            }
        }
    }
}

#[test]
fn a_region_without_landmarks_or_track_is_still_covered() {
    let camera = uniform(size(96, 64), MARKER);
    let point = LandmarkPoint { x: 20, y: 20 };
    let landmarks = FaceLandmarks {
        right_eye: point,
        left_eye: point,
        nose_tip: point,
        mouth_right: point,
        mouth_left: point,
    };
    let detected = CoverRegion::new(rect(10, 10, 20, 20), Some(TrackId(1)), Some(landmarks));
    let held = CoverRegion::new(rect(40, 10, 20, 20), Some(TrackId(2)), None);
    let remembered = CoverRegion::new(rect(70, 10, 20, 20), None, None);
    let regions = [detected, held, remembered].map(Option::unwrap);
    let stamp = frame(&camera).stamp();
    let plan = garim_core::test_support::fake_plan(stamp, PolicyOutput::Holding, &regions);
    let mut out = uniform(camera.size(), [0; 4]);
    let mut cover = cover_with(camera.size(), settings(CoverStyle::Mask), clear_artwork());
    run_cover(&mut cover, frame(&camera), &plan, out.frame_mut()).unwrap();
    for region in regions {
        assert_all(&out, region.rect(), COLOUR_PIXEL);
    }
}

#[test]
fn whole_frame_cover_holds_no_camera_pixel() {
    let camera = pattern(size(96, 64));
    for fill in [WholeFrameFill::Solid, WholeFrameFill::Image] {
        for style in EVERY_STYLE {
            let policy = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(fill));
            let out = draw_with(settings(style), &camera, policy, &[]);
            assert_all(&out, whole(&camera), WHOLE_FRAME_BLACK);
        }
    }
}

#[test]
fn show_as_is_and_no_person_copy_the_camera_picture() {
    let camera = pattern(size(96, 64));
    let show_as_is = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
    for policy in [show_as_is, PolicyOutput::NoPerson] {
        let out = draw_with(settings(CoverStyle::Mosaic), &camera, policy, &[]);
        assert_camera(&out, &camera, whole(&camera));
    }
}

#[test]
fn a_neutral_plan_is_refused() {
    let camera = pattern(size(32, 18));
    let mut cover = cover(camera.size(), settings(CoverStyle::Mosaic));
    let result = try_draw_into(
        &mut cover,
        &camera,
        camera.size(),
        PolicyOutput::Neutral,
        &[rect(1, 1, 4, 4)],
    );
    let expected = StageError {
        stage: Stage::Render,
        recovery: Recovery::Retry,
    };
    assert_eq!(result.err(), Some(expected));
}

/// Copying the camera picture with nothing drawn over it is what the trait
/// forbids under a covering policy; `compose` refuses it too (`NoRegions`).
#[test]
fn a_covering_plan_without_regions_is_refused() {
    let camera = pattern(size(32, 18));
    let expected = StageError {
        stage: Stage::Render,
        recovery: Recovery::Retry,
    };
    for style in EVERY_STYLE {
        let mut cover = cover(camera.size(), settings(style));
        for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
            let result = try_draw_into(&mut cover, &camera, camera.size(), policy, &[]);
            assert_eq!(result.err(), Some(expected), "{style:?} {policy:?}");
        }
    }
}

#[test]
fn a_frame_of_another_size_is_refused_by_the_cover() {
    let expected = StageError {
        stage: Stage::Render,
        recovery: Recovery::Restart,
    };
    let small = pattern(size(32, 18));
    let large = pattern(size(64, 36));
    let regions = [rect(1, 1, 4, 4)];
    // The input is the cover's size, the output is not.
    let mut cover = cover(small.size(), settings(CoverStyle::Mosaic));
    let result = try_draw_into(
        &mut cover,
        &small,
        large.size(),
        PolicyOutput::Covered,
        &regions,
    );
    assert_eq!(result.err(), Some(expected));
    // Input and output agree, the cover was made for another size.
    let result = try_draw_into(
        &mut cover,
        &large,
        large.size(),
        PolicyOutput::Covered,
        &regions,
    );
    assert_eq!(result.err(), Some(expected));
}

/// Each policy with each style, on a padded frame through the core's check.
#[test]
fn every_byte_is_written_in_every_state() {
    let camera = pattern(size(40, 24));
    for style in EVERY_STYLE {
        let mut cover = cover(camera.size(), settings(style));
        for policy in every_policy() {
            let plan = plan(&camera, policy, &[rect(2, 2, 20, 12), rect(30, 0, 10, 24)]);
            assert_cover_writes_every_byte(&mut cover, frame(&camera), &plan, PixelFormat::Bgra8);
        }
    }
}

#[test]
fn alpha_is_opaque_in_every_state() {
    let camera = pattern(size(40, 24));
    for style in EVERY_STYLE {
        for policy in every_policy() {
            let regions = [rect(2, 2, 20, 12), rect(30, 0, 10, 24)];
            let out = draw_with(settings(style), &camera, policy, &regions);
            for (x, y) in positions(whole(&camera)) {
                assert_eq!(
                    pixel(&out, x, y)[3],
                    0xFF,
                    "{style:?} {policy:?} ({x}, {y})"
                );
            }
        }
    }
}

/// The colour change is seen in the renderer's plain `fill` (마스크 with
/// transparent artwork, a renderer-level input no product setting produces).
#[test]
fn settings_changed_between_frames_take_effect_on_the_next_frame() {
    let camera = pattern(size(96, 64));
    let area = rect(20, 10, 40, 40);
    let mut cover = cover_with(camera.size(), settings(CoverStyle::Mask), clear_artwork());
    let first = draw(&mut cover, &camera, PolicyOutput::Covered, &[area]);
    assert_all(&first, area, COLOUR_PIXEL);

    let other = Bgr {
        blue: 1,
        green: 2,
        red: 3,
    };
    cover.set_settings(garim_render::RenderSettings {
        colour: other,
        ..settings(CoverStyle::Mask)
    });
    let second = draw(&mut cover, &camera, PolicyOutput::Covered, &[area]);
    assert_all(&second, area, [1, 2, 3, 0xFF]);

    cover.set_settings(settings(CoverStyle::Mosaic));
    let third = draw(&mut cover, &camera, PolicyOutput::Covered, &[area]);
    assert!(positions(area).all(|(x, y)| pixel(&third, x, y) != COLOUR_PIXEL));
}

/// Draws `policy` into a plane of `len` bytes with `stride`, first filled
/// with 0xAA, and returns the bytes.
fn draw_into_plane(cover: &mut FrameCover, policy: PolicyOutput, plane: (usize, usize)) -> Vec<u8> {
    let camera = uniform(size(40, 24), MARKER);
    let plan = plan(&camera, policy, &[rect(4, 16, 20, 8)]);
    let (len, stride) = plane;
    let mut bytes = vec![0xAA; len];
    let view = FrameMut::new(PixelFormat::Bgra8, camera.size(), (&mut bytes, stride)).unwrap();
    run_cover(cover, frame(&camera), &plan, view).unwrap();
    bytes
}

/// Every pixel's alpha is 0xFF, no byte is left at 0xAA, and every byte that
/// is not a pixel (row padding and the tail) is zero.
fn assert_plane_written(bytes: &[u8], stride: usize, (row, rows): (usize, usize)) {
    for (offset, byte) in bytes.iter().enumerate() {
        let (line, column) = (offset / stride, offset % stride);
        let is_pixel = line < rows && column < row;
        assert_ne!(*byte, 0xAA, "byte {offset} unwritten");
        if !is_pixel {
            assert_eq!(*byte, 0, "byte {offset} outside the pixels");
        } else if column % 4 == 3 {
            assert_eq!(*byte, 0xFF, "alpha at byte {offset}");
        }
    }
}

/// Drawn with the renderer's plain `fill` (마스크 with transparent artwork,
/// a renderer-level input no product setting produces): on the uniform
/// camera a mosaic block equals the camera, so only a fill shows that the
/// region at the plane's end was drawn.
#[test]
fn a_plane_without_last_row_padding_is_drawn() {
    let (row, rows, stride) = (160, 24, 172);
    let len = stride * (rows - 1) + row;
    let mut cover = cover_with(size(40, 24), settings(CoverStyle::Mask), clear_artwork());
    for policy in every_policy() {
        let bytes = draw_into_plane(&mut cover, policy, (len, stride));
        assert_plane_written(&bytes, stride, (row, rows));
    }
    // The region reaches the last row, whose pixels end the plane.
    let bytes = draw_into_plane(&mut cover, PolicyOutput::Covered, (len, stride));
    let last = stride * (rows - 1);
    assert_eq!(bytes[last + 4 * 4..last + 4 * 5], COLOUR_PIXEL);
}

#[test]
fn a_plane_with_a_long_tail_is_fully_written() {
    let (row, rows, stride) = (160, 24, 166);
    let len = stride * rows + 37;
    let mut cover = cover(size(40, 24), settings(CoverStyle::Mosaic));
    for policy in every_policy() {
        let bytes = draw_into_plane(&mut cover, policy, (len, stride));
        assert_plane_written(&bytes, stride, (row, rows));
    }
}
