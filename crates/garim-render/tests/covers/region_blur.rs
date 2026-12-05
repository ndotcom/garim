// SPDX-License-Identifier: GPL-3.0-or-later
//! The blur of one face region (the health-mask style with its hold
//! switched on): what it writes, what it reads, and how strong it is.
//! Until the mask drawing exists a `Mask` region is blurred too.

use garim_core::test_support::{assert_cover_writes_every_byte, fake_plan, run_cover};
use garim_core::{CoverRegion, FrameBuffer, PixelFormat, PixelRect, PolicyOutput, RegionDraw};

use crate::common::*;
use crate::hold::*;

fn blur(rect: PixelRect) -> CoverRegion {
    held_blur(rect, 1)
}

fn masked(rect: PixelRect) -> CoverRegion {
    detected_as(rect, 2, MASK)
}

/// What a cover with the switch draws for `regions` under `Covered`, into
/// an output first filled with `fill`.
fn drawn_over(camera: &FrameBuffer, regions: &[CoverRegion], fill: [u8; 4]) -> FrameBuffer {
    let mut cover = cover(camera.size(), mask_hold());
    let plan = fake_plan(frame(camera).stamp(), PolicyOutput::Covered, regions);
    let mut out = uniform(camera.size(), fill);
    run_cover(&mut cover, frame(camera), &plan, out.frame_mut()).unwrap();
    out
}

fn drawn(camera: &FrameBuffer, regions: &[CoverRegion]) -> FrameBuffer {
    drawn_over(camera, regions, [0xEE; 4])
}

fn inside(rect: PixelRect, x: u32, y: u32) -> bool {
    let (x, y) = (x as i32, y as i32);
    x >= rect.x && y >= rect.y && x < rect.x + rect.width as i32 && y < rect.y + rect.height as i32
}

#[test]
fn region_blur_writes_every_byte_of_the_region_and_nothing_outside() {
    let camera = pattern(size(96, 64));
    let (a, b) = (rect(20, 10, 30, 30), rect(60, 30, 36, 34));
    let regions = [blur(a), masked(b)];
    let out = drawn(&camera, &regions);
    for (x, y) in positions(whole(&out)) {
        let got = pixel(&out, x, y);
        assert_eq!(got[3], 0xFF, "({x}, {y})");
        if !inside(a, x, y) && !inside(b, x, y) {
            assert_eq!(got, opaque(pixel(&camera, x, y)), "({x}, {y}) outside");
        }
    }
    let mut cover = cover(camera.size(), mask_hold());
    let plan = fake_plan(frame(&camera).stamp(), PolicyOutput::Covered, &regions);
    assert_cover_writes_every_byte(&mut cover, frame(&camera), &plan, PixelFormat::Bgra8);
}

/// The output's earlier contents change nothing, and of two overlapping
/// blur regions the later one is its own blur of the camera, not a blur
/// of the first one's output.
#[test]
fn region_blur_reads_the_camera_not_the_output() {
    let camera = pattern(size(96, 64));
    let (a, b) = (rect(10, 10, 40, 40), rect(30, 20, 40, 40));
    let regions = [blur(a), blur(b)];
    let one = drawn_over(&camera, &regions, [0xEE; 4]);
    let two = drawn_over(&camera, &regions, [0x11, 0x22, 0x33, 0x44]);
    assert!(frame(&one).plane().0 == frame(&two).plane().0);
    let b_alone = drawn(&camera, &[blur(b)]);
    assert_camera_free_equal(&one, &b_alone, b);
}

/// Every pixel of `area` is the same in `got` and `expected`.
fn assert_camera_free_equal(got: &FrameBuffer, expected: &FrameBuffer, area: PixelRect) {
    for (x, y) in positions(area) {
        assert_eq!(pixel(got, x, y), pixel(expected, x, y), "({x}, {y})");
    }
}

#[test]
fn blurred_region_at_a_frame_corner_is_blurred_not_filled() {
    let camera = pattern(size(160, 90));
    for corner in [rect(0, 0, 40, 40), rect(120, 50, 40, 40)] {
        let out = drawn(&camera, &[blur(corner)]);
        let (blurred, raw) = (channel_range(&out, corner), channel_range(&camera, corner));
        for c in 0..3 {
            assert!(blurred[c] > 0, "{corner:?}: flat, a fill");
            assert!(blurred[c] < raw[c] / 2, "{corner:?}: not blurred");
        }
        assert!(positions(corner).all(|(x, y)| pixel(&out, x, y) != COLOUR_PIXEL));
    }
}

/// `128 + 120 sin(2 pi x / period)` in every channel, constant along y.
fn sinusoid(size: garim_core::FrameSize, period: f64) -> FrameBuffer {
    filled(size, |x, _| {
        let phase = 2.0 * std::f64::consts::PI * f64::from(x) / period;
        let value = (128.0 + 120.0 * phase.sin()).round() as u8;
        [value, value, value, 0xFF]
    })
}

/// The design's target sigma, in pixels: 0.15 of the region's longer
/// side, at least the strong blur's 2.83 x ceil(long side / 80).
fn sigma_target(side: u32, frame_long: u32) -> f64 {
    (0.15 * f64::from(side)).max(2.83 * f64::from(frame_long.div_ceil(80)))
}

/// The amplitude of the sinusoid of `period` left in `columns` of `out`
/// (each column averaged over `rows`): a least-squares fit of
/// `a + b sin + c cos`, amplitude `sqrt(b^2 + c^2)`.
fn amplitude(out: &FrameBuffer, columns: (u32, u32), rows: (u32, u32), period: f64) -> f64 {
    let mut normal = [[0.0_f64; 4]; 3];
    for x in columns.0..columns.1 {
        let sum: u32 = (rows.0..rows.1)
            .map(|y| u32::from(pixel(out, x, y)[0]))
            .sum();
        let value = f64::from(sum) / f64::from(rows.1 - rows.0);
        let phase = 2.0 * std::f64::consts::PI * f64::from(x) / period;
        let basis = [1.0, phase.sin(), phase.cos()];
        for i in 0..3 {
            for j in 0..3 {
                normal[i][j] += basis[i] * basis[j];
            }
            normal[i][3] += basis[i] * value;
        }
    }
    let [_, b, c] = solve(normal);
    b.hypot(c)
}

/// Gaussian elimination on a 3x3 system written as its augmented matrix.
fn solve(mut m: [[f64; 4]; 3]) -> [f64; 3] {
    for i in 0..3 {
        for k in i + 1..3 {
            let f = m[k][i] / m[i][i];
            for j in i..4 {
                m[k][j] -= f * m[i][j];
            }
        }
    }
    let mut x = [0.0; 3];
    for i in (0..3).rev() {
        let rest: f64 = (i + 1..3).map(|j| m[i][j] * x[j]).sum();
        x[i] = (m[i][3] - rest) / m[i][i];
    }
    x
}

/// One sinusoid of period 3 sigma_t across the region: what the blur
/// leaves of its amplitude lies between what a blur of 1.25 sigma_t and
/// one of 0.8 sigma_t leave. The bounds are fixed numbers from an
/// independent model of the cascade (correct: 0.065 to 0.09; at 0.8x
/// strength at least 0.17; at 1.25x at most 0.012; a Gaussian leaves 0.03,
/// 0.11 and 0.24), not measured from this code, so half strength and a flat
/// fill both fail. Run at 1280x720 and 1920x1080 only, where the achieved
/// sigma is within 1.06 of the target; the 720 px region at 720p is the
/// one whose source the frame clamps.
#[test]
fn region_blur_strength_matches_its_target() {
    for (width, height) in [(1280, 720), (1920, 1080)] {
        for side in [140, 300, 480, 720] {
            let sigma = sigma_target(side, width);
            let period = 3.0 * sigma;
            let camera = sinusoid(size(width, height), period);
            let area = rect(
                ((width - side) / 2) as i32,
                ((height - side) / 2) as i32,
                side,
                side,
            );
            let out = drawn(&camera, &[blur(area)]);
            let (x0, y0) = (area.x as u32, area.y as u32);
            let left = amplitude(&out, (x0, x0 + side), (y0, y0 + side), period) / 120.0;
            assert!(
                (0.035..=0.125).contains(&left),
                "{width}x{height}, L {side}: {left:.3} of the amplitude left"
            );
        }
    }
}

/// The stated limit: across a frame edge the blur is about 0.6 of the
/// interior sigma. Over the one period next to the edge the amplitude left
/// is at most what a Gaussian of 0.6 sigma_t leaves at period 3 sigma_t
/// (exp(-2 pi^2 0.36 / 9) = 0.45), at an edge and at a corner, and the
/// region is still blurred there.
#[test]
fn region_blur_at_an_edge_and_a_corner_meets_the_stated_edge_limit() {
    let (width, height, side) = (1280, 720, 300);
    let period = 3.0 * sigma_target(side, width);
    let camera = sinusoid(size(width, height), period);
    let strip = period.floor() as u32;
    for area in [rect(0, 210, side, side), rect(0, 0, side, side)] {
        let out = drawn(&camera, &[blur(area)]);
        let rows = (area.y as u32, area.y as u32 + side);
        let left = amplitude(&out, (0, strip), rows, period) / 120.0;
        assert!(left <= 0.45, "{area:?}: {left:.3} of the amplitude left");
    }
}

/// Every pixel of the region is written from the blur. On a flat patch
/// the blurred value equals the camera's, so this is shown on a fixture
/// without flat areas (the pattern is a gradient xor noise): every pixel
/// of every region differs from the camera's.
#[test]
fn region_blur_changes_every_pixel_of_a_noise_fixture() {
    let camera = pattern(size(320, 180));
    let areas = [
        rect(10, 10, 8, 8),
        rect(40, 20, 60, 70),
        rect(150, 40, 160, 130),
        rect(0, 120, 30, 60),
    ];
    let regions: Vec<_> = areas.iter().map(|a| blur(*a)).collect();
    let out = drawn(&camera, &regions);
    for area in areas {
        for (x, y) in positions(area) {
            let camera_pixel = opaque(pixel(&camera, x, y));
            assert_ne!(pixel(&out, x, y), camera_pixel, "({x}, {y}) unchanged");
        }
    }
}

/// A plan [Blur A, Mask B] with A and B overlapping: where they overlap,
/// the output is what B alone draws.
#[test]
fn blur_regions_precede_mask_regions() {
    let camera = pattern(size(96, 64));
    let (a, b) = (rect(10, 10, 40, 40), rect(30, 20, 40, 40));
    let both = drawn(&camera, &[blur(a), masked(b)]);
    let b_alone = drawn(&camera, &[masked(b)]);
    assert_camera_free_equal(&both, &b_alone, b);
    let a_alone = drawn(&camera, &[blur(a)]);
    assert_camera_free_equal(&both, &a_alone, rect(10, 10, 20, 40));
}

/// Over a blurred region, the region drawn for a mask writes no camera
/// pixel back (the half "the mask stays sharp" joins it with the mask
/// drawing).
#[test]
fn mask_over_an_overlapping_blur_region_restores_no_camera_pixel() {
    let camera = pattern(size(96, 64));
    let (a, b) = (rect(10, 10, 40, 40), rect(30, 20, 40, 40));
    let out = drawn(&camera, &[blur(a), masked(b)]);
    for (x, y) in positions(whole(&out)) {
        if inside(a, x, y) || inside(b, x, y) {
            assert_ne!(
                pixel(&out, x, y),
                opaque(pixel(&camera, x, y)),
                "({x}, {y})"
            );
        }
    }
    assert!(matches!(masked(b).draw(), RegionDraw::Mask(_)));
}
