// SPDX-License-Identifier: GPL-3.0-or-later
//! The strong blur of `FaceNotFound(StrongBlur)`. Its strength is stated as
//! a standard deviation of about 3.5 % of the frame's long side
//! (provisional: <https://github.com/ndotcom/garim/issues/49>); these
//! tests assert what that removes, not a second implementation of it.
//!
//! "No fine detail" is two properties (`docs/roadmap.md`, section 9, A3.1):
//! a slope bound everywhere, corners included, and a range bound on bars
//! away from the edges they cross. Not a bound on the whole frame's range:
//! with clamped edges a corner is pulled towards its own values, a smooth
//! gradient that the slope bound still limits.
//!
//! Frame sizes: every property is relative to the frame (bars of `long /
//! 20`, a margin of `9 × factor`, a slope of `ceil(40 / factor) + 1`, with
//! `factor = ceil(long / 80)`), so a frame of a quarter of 1280x720 gives
//! the same small image of about 80 px and the same test, at a sixteenth of
//! the cost of a debug build. The sizes keep a factor above 1, and where a
//! test is about tiling, a partial last tile.

use garim_core::{CoverStyle, FaceLostSetting, FrameBuffer, FrameSize, PixelRect, PolicyOutput};
use proptest::prelude::*;

use crate::common::*;

const BLUR: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);

/// A quarter of 1280x720: factor 4, small image 80x45 as at 1280x720.
fn quarter_720p() -> FrameSize {
    size(320, 180)
}

fn blurred(camera: &FrameBuffer) -> FrameBuffer {
    draw_with(settings(CoverStyle::Mosaic), camera, BLUR, &[])
}

fn grey(v: u8) -> [u8; 4] {
    [v, v, v, 0x80]
}

fn full_contrast(dark: bool) -> [u8; 4] {
    grey(if dark { 0 } else { 255 })
}

/// A 0/255 checkerboard of squares of `side` pixels.
fn checkerboard(size: FrameSize, side: u32) -> FrameBuffer {
    filled(size, |x, y| {
        full_contrast((x / side + y / side).is_multiple_of(2))
    })
}

/// 0/255 vertical bars of `width` pixels.
fn vertical_bars(size: FrameSize, width: u32) -> FrameBuffer {
    filled(size, |x, _| full_contrast((x / width).is_multiple_of(2)))
}

/// 0/255 horizontal bars of `height` pixels.
fn horizontal_bars(size: FrameSize, height: u32) -> FrameBuffer {
    filled(size, |_, y| full_contrast((y / height).is_multiple_of(2)))
}

/// The blur's downscale factor for a frame: the small image is about 80 px
/// on its long side at every frame size.
fn factor(size: FrameSize) -> u32 {
    size.width().max(size.height()).div_ceil(80).max(1)
}

/// The long side over 20: the bar width and checker side of the range
/// bounds, 64 px at 1280, 16 px at 320.
fn twentieth(size: FrameSize) -> u32 {
    size.width().max(size.height()) / 20
}

/// The frame without a band of `9 × factor` (about 3σ) along the left and
/// right edges (`across_columns`), the top and bottom edges
/// (`across_rows`), or both.
fn inside_margin(size: FrameSize, across_columns: bool, across_rows: bool) -> PixelRect {
    let margin = 9 * factor(size);
    let (mx, my) = (
        if across_columns { margin } else { 0 },
        if across_rows { margin } else { 0 },
    );
    rect(
        mx as i32,
        my as i32,
        size.width() - 2 * mx,
        size.height() - 2 * my,
    )
}

/// The largest per-channel difference between horizontally or vertically
/// adjacent pixels, over the whole frame, read row by row.
fn steepest_step(out: &FrameBuffer) -> u8 {
    let view = frame(out);
    let rows: Vec<&[u8]> = (0..out.size().height())
        .map(|y| view.row(y).unwrap())
        .collect();
    let mut steepest = 0;
    for (y, row) in rows.iter().enumerate() {
        for (i, byte) in row.iter().enumerate() {
            if i % 4 == 3 {
                continue;
            }
            if let Some(right) = row.get(i + 4) {
                steepest = steepest.max(byte.abs_diff(*right));
            }
            if let Some(below) = rows.get(y + 1) {
                steepest = steepest.max(byte.abs_diff(below[i]));
            }
        }
    }
    steepest
}

/// `ceil(40 / factor) + 1`: four box passes of width 5 have a peak weight of
/// at most 0.15, so neighbouring small pixels differ by at most about 39,
/// spread by the bilinear upscale over `factor` output pixels; `+ 1` for
/// rounding.
fn slope_bound(size: FrameSize) -> u8 {
    (40_u32.div_ceil(factor(size)) + 1) as u8
}

fn assert_no_sharp_edge(camera: &FrameBuffer, what: &str) {
    let steepest = steepest_step(&blurred(camera));
    let bound = slope_bound(camera.size());
    assert!(
        steepest <= bound,
        "{what} {:?}: step {steepest} > {bound}",
        camera.size()
    );
}

/// 320x180 (factor 4) and 333x199 (factor 5, partial last tiles of 3 and 4).
#[test]
fn strong_blur_of_a_uniform_frame_is_that_frame() {
    for frame_size in [quarter_720p(), size(333, 199)] {
        let camera = uniform(frame_size, [10, 128, 250, 0x80]);
        let out = blurred(&camera);
        assert_all(&out, whole(&camera), [10, 128, 250, 0xFF]);
    }
}

/// 320x180 (factor 4, whole tiles) and 318x178 (factor 4, last tiles of
/// 2 columns and 2 rows), over the whole frame, corners included.
#[test]
fn strong_blur_has_no_sharp_edge_anywhere() {
    for frame_size in [quarter_720p(), size(318, 178)] {
        let half = frame_size.width() / 2;
        assert_no_sharp_edge(&pattern(frame_size), "pattern");
        assert_no_sharp_edge(
            &checkerboard(frame_size, twentieth(frame_size)),
            "checkerboard",
        );
        assert_no_sharp_edge(&vertical_bars(frame_size, 1), "1 px stripes");
        assert_no_sharp_edge(&filled(frame_size, |x, _| full_contrast(x < half)), "step");
    }
}

/// 321x181: factor 5 and a last tile one pixel wide and one pixel tall
/// (321 = 64 × 5 + 1, 181 = 36 × 5 + 1), the case where a sample placed at
/// the partial tile's own centre would sit a fraction of a pixel from its
/// neighbour.
#[test]
fn strong_blur_has_no_sharp_edge_with_a_one_pixel_last_tile() {
    let frame_size = size(321, 181);
    assert_no_sharp_edge(&checkerboard(frame_size, 7), "checkerboard");
    assert_no_sharp_edge(
        &filled(frame_size, |x, y| full_contrast(x == 320 || y == 180)),
        "last row and column",
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]

    /// The slope bound at any size from 16 to 400 a side: factors 1 to 5,
    /// with whole and partial last tiles.
    #[test]
    fn strong_blur_has_no_sharp_edge_at_any_size(
        width in 16_u32..400, height in 16_u32..400,
    ) {
        let camera = checkerboard(size(width, height), 7);
        let steepest = steepest_step(&blurred(&camera));
        prop_assert!(steepest <= slope_bound(camera.size()), "step {}", steepest);
    }
}

/// Bars of width `long / 20` (16 px at 320, four small pixels a bar as 64
/// px are at 1280): the one-dimensional case, where a Gaussian estimate
/// gives a range of about 28 for four box passes and about 52 for three
/// (a checkerboard's main component is diagonal and attenuated twice over,
/// so it would not tell them apart). Measured with this blur on 2026-12-01:
/// four passes give 17
/// on both bar directions at 1280x720 and at 320x180; three passes
/// (`PASSES = 3`, `SCALE = 5⁶`, a temporary change) give 35 at both sizes,
/// so the bound of 32 separates them. Vertical bars are measured over every
/// row, the top and bottom bands included, for columns at least `9 ×
/// factor` from the left and right edges; horizontal bars symmetrically.
/// The checkerboard's main component is diagonal and attenuated twice over:
/// at most 4 inside the margin on every side (measured 1 with four passes
/// at both sizes, 5 with three at 1280x720).
#[test]
fn strong_blur_leaves_no_fine_detail() {
    let frame_size = quarter_720p();
    let side = twentieth(frame_size);
    let bars = [
        (
            vertical_bars(frame_size, side),
            inside_margin(frame_size, true, false),
        ),
        (
            horizontal_bars(frame_size, side),
            inside_margin(frame_size, false, true),
        ),
    ];
    for (camera, area) in bars {
        let range = channel_range(&blurred(&camera), area);
        assert!(range.iter().all(|r| *r <= 32), "bars: range {range:?}");
    }
    let board = checkerboard(frame_size, side);
    let range = channel_range(&blurred(&board), inside_margin(frame_size, true, true));
    assert!(
        range.iter().all(|r| *r <= 4),
        "checkerboard: range {range:?}"
    );
}

/// Detail no larger than one tile is gone after the downscale alone; an edge
/// check of the tiling, not of the blur's strength. At 320x180 a tile is 4
/// px, so the checkerboard of one tile's side plays the part the 16 px one
/// plays at 1280x720.
#[test]
fn strong_blur_of_stripes_finer_than_a_tile_is_flat() {
    let frame_size = quarter_720p();
    let interior = inside_margin(frame_size, true, true);
    for (camera, what) in [
        (vertical_bars(frame_size, 1), "1 px stripes"),
        (
            checkerboard(frame_size, factor(frame_size)),
            "one-tile board",
        ),
    ] {
        let range = channel_range(&blurred(&camera), interior);
        assert!(range.iter().all(|r| *r <= 2), "{what}: range {range:?}");
    }
}

/// 478x268 has a factor of 6 and partial last tiles of 4 columns and 4
/// rows. Bright stripes lie only in the last 2 rows and the last 2 columns
/// of a dark frame, inside those partial tiles: the blur must reach them
/// (the bottom-right is brighter than the dark frame) and leave no stripe
/// (neighbours differ by at most 2).
#[test]
fn strong_blur_covers_rows_and_columns_past_the_last_whole_tile() {
    let (width, height) = (478, 268);
    let camera = filled(size(width, height), |x, y| {
        let in_stripes = x >= width - 2 || y >= height - 2;
        match (in_stripes, (x + y) % 2) {
            (false, _) => grey(40),
            (true, 0) => grey(255),
            (true, _) => grey(191),
        }
    });
    let out = blurred(&camera);
    for (x, y, above) in [
        (width - 1, height - 1, 60),
        (width / 2, height - 1, 50),
        (width - 1, height / 2, 50),
    ] {
        assert!(
            pixel(&out, x, y)[0] > above,
            "({x}, {y}) {:?}",
            pixel(&out, x, y)
        );
    }
    for (x, y) in positions(rect(448, 238, 29, 29)) {
        let (here, right, below) = (
            pixel(&out, x, y),
            pixel(&out, x + 1, y),
            pixel(&out, x, y + 1),
        );
        assert!(
            here[0].abs_diff(right[0]) <= 2 && here[0].abs_diff(below[0]) <= 2,
            "({x}, {y})"
        );
    }
}

#[test]
fn strong_blur_output_differs_from_the_camera_picture_everywhere_it_had_detail() {
    let camera = pattern(quarter_720p());
    let out = blurred(&camera);
    let equal = positions(whole(&camera))
        .filter(|(x, y)| pixel(&out, *x, *y) == opaque(pixel(&camera, *x, *y)))
        .count();
    assert!(equal < 320 * 180 / 100, "{equal} pixels unchanged");
}

/// The factor follows the long side, so bars of width `long / 20` keep the
/// same range at 320x180 (factor 4) and 480x270 (factor 6), as at 1280x720
/// and 1920x1080 (16 and 24).
#[test]
fn strong_blur_strength_is_relative_to_the_frame() {
    let range_of = |frame_size: FrameSize| {
        let camera = vertical_bars(frame_size, twentieth(frame_size));
        channel_range(&blurred(&camera), inside_margin(frame_size, true, false))
    };
    let (small, large) = (range_of(quarter_720p()), range_of(size(480, 270)));
    for c in 0..3 {
        assert!(small[c].abs_diff(large[c]) <= 1, "{small:?} {large:?}");
    }
}

/// Within ±1 per channel, on ramps and on the pattern, at 320x180. A box sum
/// over a linear ramp divides exactly, so a blur that floors after every
/// pass keeps a ramp's mean and drifts dark only on the pattern.
#[test]
fn strong_blur_keeps_the_mean_of_a_ramp() {
    let ramps = filled(quarter_720p(), |x, y| {
        [
            (20 + x * 200 / 320) as u8,
            (30 + y * 190 / 180) as u8,
            ((x + y) * 255 / 499) as u8,
            0x80,
        ]
    });
    for camera in [ramps, pattern(quarter_720p())] {
        let before = mean(&camera, whole(&camera));
        let after = mean(&blurred(&camera), whole(&camera));
        for c in 0..3 {
            assert!(before[c].abs_diff(after[c]) <= 1, "{before:?} {after:?}");
        }
    }
}

#[test]
fn strong_blur_of_1x1_and_15x9_frames() {
    let one = uniform(size(1, 1), [7, 8, 9, 0]);
    assert_eq!(pixel(&blurred(&one), 0, 0), [7, 8, 9, 0xFF]);
    let small = uniform(size(15, 9), [7, 8, 9, 0]);
    assert_all(&blurred(&small), whole(&small), [7, 8, 9, 0xFF]);
    let noisy = pattern(size(15, 9));
    let out = blurred(&noisy);
    assert!(positions(whole(&noisy)).all(|(x, y)| pixel(&out, x, y)[3] == 0xFF));
}
