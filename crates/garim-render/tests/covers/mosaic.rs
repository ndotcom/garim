// SPDX-License-Identifier: GPL-3.0-or-later
//! The mosaic, on the pattern frame. Block layout properties (count, sliver
//! merging) are unit tests in `src/mosaic.rs`.

use garim_core::{PixelRect, PolicyOutput};
use garim_render::MosaicSize;

use crate::common::*;

fn mosaic_of(
    camera: &garim_core::FrameBuffer,
    size: MosaicSize,
    rects: &[PixelRect],
) -> garim_core::FrameBuffer {
    draw_with(mosaic(size), camera, PolicyOutput::Covered, rects)
}

/// Every pixel of `block` equals the camera's mean over `block`.
fn assert_block_is_its_mean(
    out: &garim_core::FrameBuffer,
    camera: &garim_core::FrameBuffer,
    block: PixelRect,
) {
    assert_all(out, block, mean(camera, block));
}

#[test]
fn mosaic_blocks_equal_the_mean_of_their_input() {
    let camera = pattern(size(320, 240));
    // 160 px across at 보통: 20 px blocks, the rect on the grid, no sliver.
    let out = mosaic_of(&camera, MosaicSize::Medium, &[rect(40, 40, 160, 160)]);
    for j in 0..8 {
        for i in 0..8 {
            assert_block_is_its_mean(&out, &camera, rect(40 + 20 * i, 40 + 20 * j, 20, 20));
        }
    }
}

#[test]
fn mosaic_never_reads_outside_the_region() {
    let camera = pattern(size(320, 240));
    // Off the grid on every side, so edge blocks straddle the rect.
    let area = rect(37, 41, 150, 110);
    let inside = |x: u32, y: u32| {
        area.contains(garim_core::PixelPoint {
            x: x as i32,
            y: y as i32,
        })
    };
    let fenced = filled(camera.size(), |x, y| {
        if inside(x, y) {
            pixel(&camera, x, y)
        } else {
            [0, 0, 0, 0]
        }
    });
    let a = mosaic_of(&camera, MosaicSize::Medium, &[area]);
    let b = mosaic_of(&fenced, MosaicSize::Medium, &[area]);
    for (x, y) in positions(area) {
        assert_eq!(pixel(&a, x, y), pixel(&b, x, y), "({x}, {y})");
    }
}

#[test]
fn mosaic_grid_does_not_move_with_the_region() {
    let camera = pattern(size(320, 280));
    // 200 px at 보통: 25 px blocks on the frame's grid. Blocks from 75 to
    // 225 lie inside both rects and away from their edge blocks.
    let a = mosaic_of(&camera, MosaicSize::Medium, &[rect(40, 40, 200, 200)]);
    let b = mosaic_of(&camera, MosaicSize::Medium, &[rect(41, 40, 200, 200)]);
    for (x, y) in positions(rect(75, 75, 150, 150)) {
        assert_eq!(pixel(&a, x, y), pixel(&b, x, y), "({x}, {y})");
    }
}

#[test]
fn mosaic_of_an_edge_clipped_region_keeps_face_scale() {
    let camera = pattern(size(640, 480));
    // A face cut by the left edge: 20x360, 보통, so blocks of 360 / 8 = 45.
    // The strip is one block wide; one block runs over rows 90..135.
    let tall = mosaic_of(&camera, MosaicSize::Medium, &[rect(0, 60, 20, 360)]);
    assert_block_is_its_mean(&tall, &camera, rect(0, 90, 20, 45));
    let wide = mosaic_of(&camera, MosaicSize::Medium, &[rect(60, 0, 360, 20)]);
    assert_block_is_its_mean(&wide, &camera, rect(90, 0, 45, 20));
}

#[test]
fn a_region_in_a_frame_corner_is_filled_not_mosaicked() {
    let camera = pattern(size(320, 240));
    for area in [
        rect(0, 0, 150, 150),
        rect(220, 140, 100, 100),
        rect(0, 200, 40, 40),
        rect(300, 0, 20, 30),
        whole(&camera),
    ] {
        let out = mosaic_of(&camera, MosaicSize::Fine, &[area]);
        assert_all(&out, area, COLOUR_PIXEL);
    }
}

#[test]
fn overlapping_mosaic_regions_average_the_camera_not_each_other() {
    let camera = pattern(size(200, 200));
    let (first, second) = (rect(20, 20, 100, 100), rect(60, 60, 100, 100));
    let both = mosaic_of(&camera, MosaicSize::Medium, &[first, second]);
    let alone = mosaic_of(&camera, MosaicSize::Medium, &[second]);
    for (x, y) in positions(second) {
        assert_eq!(pixel(&both, x, y), pixel(&alone, x, y), "({x}, {y})");
    }
}

/// A strip one pixel thin, as clipping at a frame edge can leave, would get
/// blocks one pixel thin, each the mean of very few pixels: filled instead.
#[test]
fn a_one_pixel_strip_is_filled_not_mosaicked() {
    let camera = pattern(size(96, 64));
    for strip in [rect(0, 10, 1, 40), rect(20, 0, 50, 1), rect(95, 12, 1, 30)] {
        let out = mosaic_of(&camera, MosaicSize::Fine, &[strip]);
        assert_all(&out, strip, COLOUR_PIXEL);
    }
}

/// Two pixels thin is enough for a mosaic: the fill rule stops below 2.
/// 40 px long at 잘게 gives blocks of 4 on the frame's grid, from row 12.
#[test]
fn a_two_pixel_strip_is_mosaicked() {
    let camera = pattern(size(96, 64));
    let strip = rect(30, 10, 2, 40);
    let out = mosaic_of(&camera, MosaicSize::Fine, &[strip]);
    for top in (12..48).step_by(4) {
        assert_block_is_its_mean(&out, &camera, rect(30, top, 2, 4));
    }
    assert!(positions(strip).all(|(x, y)| pixel(&out, x, y) != COLOUR_PIXEL));
}

#[test]
fn a_region_too_small_for_n_blocks_is_filled() {
    let camera = pattern(size(96, 64));
    for (setting, n) in [
        (MosaicSize::Fine, 12),
        (MosaicSize::Medium, 8),
        (MosaicSize::Coarse, 5),
    ] {
        // N pixels across: blocks of one pixel, the bare face; filled.
        let small = rect(40, 20, n, n);
        let out = mosaic_of(&camera, setting, &[small]);
        assert_all(&out, small, COLOUR_PIXEL);
        // One pixel more: blocks of two, mosaicked.
        let larger = rect(40, 20, n + 1, n + 1);
        let out = mosaic_of(&camera, setting, &[larger]);
        assert_block_is_its_mean(&out, &camera, rect(40, 20, 2, 2));
        assert!(positions(larger).all(|(x, y)| pixel(&out, x, y) != COLOUR_PIXEL));
    }
}
