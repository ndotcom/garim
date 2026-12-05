// SPDX-License-Identifier: GPL-3.0-or-later
//! The landmark crop without the model: which rectangles are accepted, and
//! how the sampler reads the frame (MediaPipe's CPU path: pixel centres at
//! integer coordinates, the border replicated, each sample rounded to 8 bits
//! before it is scaled to [0, 1]).

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

use std::f32::consts::FRAC_PI_2;
use std::time::Duration;

use garim_core::test_support::fixed_generation;
use garim_core::{CaptureTime, Frame, FrameBuffer, FrameSize, PixelFormat};
use garim_vision::LandmarkCrop;
use garim_vision::hooks::{LANDMARK_INPUT_LEN, landmark_crop};

const SIDE: usize = 256;

/// A BGRA frame whose pixel (x, y) is `pixel(x, y)` as [B, G, R], rows
/// `stride` bytes apart with the padding (and alpha) set to 0xFF.
fn frame_of(
    width: u32,
    height: u32,
    stride: usize,
    pixel: impl Fn(u32, u32) -> [u8; 3],
) -> FrameBuffer {
    let size = FrameSize::new(width, height).unwrap();
    let mut buffer = FrameBuffer::with_strides(PixelFormat::Bgra8, size, stride).unwrap();
    let mut view = buffer.frame_mut();
    let (bytes, _) = view.plane_mut();
    bytes.fill(0xFF);
    for y in 0..height {
        for x in 0..width {
            let at = y as usize * stride + 4 * x as usize;
            bytes[at..at + 3].copy_from_slice(&pixel(x, y));
        }
    }
    buffer
}

fn packed(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> FrameBuffer {
    frame_of(width, height, 4 * width as usize, pixel)
}

fn view(buffer: &FrameBuffer) -> Frame<'_> {
    buffer.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    )
}

/// The crop of `crop` from `buffer`, as 256 x 256 [R, G, B] in 0..255 (each
/// value times 255, checked to be within 1e-4 of an integer and returned as
/// that integer).
fn sample(buffer: &FrameBuffer, crop: LandmarkCrop) -> Vec<[u8; 3]> {
    let mut input = vec![f32::NAN; LANDMARK_INPUT_LEN];
    assert!(landmark_crop(&view(buffer), crop, &mut input));
    input
        .as_chunks::<3>()
        .0
        .iter()
        .map(|rgb| {
            rgb.map(|v| {
                let scaled = v * 255.0;
                assert!((scaled - scaled.round()).abs() < 1e-4, "{v} is not k / 255");
                scaled.round() as u8
            })
        })
        .collect()
}

fn at(samples: &[[u8; 3]], i: usize, j: usize) -> [u8; 3] {
    samples[j * SIDE + i]
}

fn crop(centre: [f32; 2], size: [f32; 2], rotation: f32) -> LandmarkCrop {
    LandmarkCrop::new(centre, size, rotation).unwrap()
}

/// A value per pixel that differs between neighbours.
fn hashed(x: u32, y: u32) -> [u8; 3] {
    let v = x.wrapping_mul(73) ^ y.wrapping_mul(151);
    [
        (v % 251) as u8,
        ((v / 7) % 241) as u8,
        ((v / 3) % 239) as u8,
    ]
}

#[test]
fn landmark_crop_new_rejects_non_finite_values() {
    let good = ([640.0, 360.0], [300.0, 300.0], 0.5);
    assert!(LandmarkCrop::new(good.0, good.1, good.2).is_some());
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(LandmarkCrop::new([bad, 360.0], good.1, good.2).is_none());
        assert!(LandmarkCrop::new([640.0, bad], good.1, good.2).is_none());
        assert!(LandmarkCrop::new(good.0, [bad, 300.0], good.2).is_none());
        assert!(LandmarkCrop::new(good.0, [300.0, bad], good.2).is_none());
        assert!(LandmarkCrop::new(good.0, good.1, bad).is_none());
    }
}

#[test]
fn landmark_crop_new_rejects_sizes_out_of_range() {
    for side in [1.0, 2.5, 65_536.0] {
        assert!(
            LandmarkCrop::new([0.0, 0.0], [side, side], 0.0).is_some(),
            "{side}"
        );
    }
    for side in [0.999, 0.0, -300.0, 65_536.01, 1e30] {
        assert!(
            LandmarkCrop::new([0.0, 0.0], [side, 300.0], 0.0).is_none(),
            "{side}"
        );
        assert!(
            LandmarkCrop::new([0.0, 0.0], [300.0, side], 0.0).is_none(),
            "{side}"
        );
    }
}

#[test]
fn landmark_crop_new_rejects_a_centre_out_of_range() {
    for c in [-65_536.0, 65_536.0] {
        assert!(
            LandmarkCrop::new([c, c], [300.0, 300.0], 0.0).is_some(),
            "{c}"
        );
    }
    for c in [-65_536.01, 65_536.01, 1e30] {
        assert!(
            LandmarkCrop::new([c, 0.0], [300.0, 300.0], 0.0).is_none(),
            "{c}"
        );
        assert!(
            LandmarkCrop::new([0.0, c], [300.0, 300.0], 0.0).is_none(),
            "{c}"
        );
    }
}

#[test]
fn crop_takes_rgb_in_that_order_from_bgra() {
    let buffer = packed(64, 48, |_, _| [10, 20, 30]);
    let samples = sample(&buffer, crop([32.0, 24.0], [40.0, 40.0], 0.3));
    assert!(samples.iter().all(|&rgb| rgb == [30, 20, 10]));
}

#[test]
fn crop_replicates_the_border_outside_the_frame() {
    // Column 0 differs from column 1: a zero border, or a floor that
    // truncates towards zero (a negative fraction), would give another value
    // in the crop's left half, which lies at x in [-32, 0].
    let buffer = packed(64, 64, |x, _| if x == 0 { [200; 3] } else { [100; 3] });
    let samples = sample(&buffer, crop([0.0, 32.0], [64.0, 64.0], 0.0));
    for j in 0..SIDE {
        for i in 0..=128 {
            assert_eq!(at(&samples, i, j), [200; 3], "({i}, {j})");
        }
    }
}

#[test]
fn crop_far_outside_the_frame_replicates_the_corner_pixel() {
    let corner = |x: u32, y: u32| match (x, y) {
        (0, 0) => [1, 2, 3],
        (15, 0) => [4, 5, 6],
        (0, 15) => [7, 8, 9],
        (15, 15) => [10, 11, 12],
        _ => [128; 3],
    };
    let buffer = packed(16, 16, corner);
    for (cx, cy, x, y) in [
        (-65_536.0, -65_536.0, 0, 0),
        (65_536.0, -65_536.0, 15, 0),
        (-65_536.0, 65_536.0, 0, 15),
        (65_536.0, 65_536.0, 15, 15),
    ] {
        let [b, g, r] = corner(x, y);
        let samples = sample(&buffer, crop([cx, cy], [64.0, 64.0], 0.7));
        assert!(samples.iter().all(|&rgb| rgb == [r, g, b]), "({cx}, {cy})");
    }
}

#[test]
fn crop_ignores_stride_padding() {
    // Every pixel is 50 and the padding 0xFF; a crop leaving through the
    // right edge must still read only 50.
    let buffer = frame_of(32, 32, 4 * 32 + 16, |_, _| [50; 3]);
    let samples = sample(&buffer, crop([31.0, 16.0], [40.0, 40.0], 0.2));
    assert!(samples.iter().all(|&rgb| rgb == [50; 3]));
}

#[test]
fn crop_of_a_non_square_rectangle_is_stretched() {
    // 256 x 64 onto 256 x 256: crop (i, j) reads frame (i, j / 4). Red is
    // the column and green four times the row, so green at crop row j is j
    // exactly, also between two rows; a sample shifted by a quarter of a
    // frame row (the half-pixel convention at this scale) is off by one.
    let buffer = packed(256, 64, |x, y| [0, (4 * y) as u8, x as u8]);
    let samples = sample(&buffer, crop([128.0, 32.0], [256.0, 64.0], 0.0));
    for j in 0..=252 {
        for i in 0..SIDE {
            assert_eq!(at(&samples, i, j), [i as u8, j as u8, 0], "({i}, {j})");
        }
    }
}

#[test]
fn crop_samples_pixel_centres_at_integer_coordinates() {
    let buffer = packed(256, 256, hashed);
    let samples = sample(&buffer, crop([128.0, 128.0], [256.0, 256.0], 0.0));
    for j in 0..SIDE {
        for i in 0..SIDE {
            let [b, g, r] = hashed(i as u32, j as u32);
            assert_eq!(at(&samples, i, j), [r, g, b], "({i}, {j})");
        }
    }
}

#[test]
fn crop_rounds_to_8_bit_before_scaling() {
    // Column x holds 10 + x; with the centre at x = 1.5 the crop's column
    // 128 lies half-way between 11 and 12, so 11.5 rounds up to 12 (and the
    // helper checks every value is k / 255).
    let buffer = packed(4, 4, |x, _| [0, 0, 10 + x as u8]);
    let samples = sample(&buffer, crop([1.5, 2.0], [256.0, 256.0], 0.0));
    assert_eq!(at(&samples, 128, 128), [12, 0, 0]);
    assert_eq!(at(&samples, 127, 128), [11, 0, 0]);
    // 10.5 rounds up to 11 too: half up, not half to even.
    let samples = sample(&buffer, crop([0.5, 2.0], [256.0, 256.0], 0.0));
    assert_eq!(at(&samples, 128, 128), [11, 0, 0]);
}

#[test]
fn crop_at_scale_two_takes_every_second_pixel_exactly() {
    // 512 x 512 onto 256 x 256 with pixel centres at integers: crop (i, j)
    // is frame (2i, 2j) exactly. The half-pixel convention samples at
    // (2i + 0.5, 2j + 0.5) and mixes neighbours.
    let buffer = packed(512, 512, hashed);
    let samples = sample(&buffer, crop([256.0, 256.0], [512.0, 512.0], 0.0));
    for j in 0..SIDE {
        for i in 0..SIDE {
            let [b, g, r] = hashed(2 * i as u32, 2 * j as u32);
            assert_eq!(at(&samples, i, j), [r, g, b], "({i}, {j})");
        }
    }
}

#[test]
fn crop_of_a_rotated_rectangle_matches_a_reference() {
    // A quarter turn clockwise with one frame pixel per crop pixel: crop
    // (i, j) reads frame (4 - (j - 128), 4 + (i - 128)), clamped to the frame.
    let buffer = packed(8, 8, hashed);
    let samples = sample(&buffer, crop([4.0, 4.0], [256.0, 256.0], FRAC_PI_2));
    for j in 0..SIDE {
        for i in 0..SIDE {
            let x = (4 - (j as i32 - 128)).clamp(0, 7) as u32;
            let y = (4 + (i as i32 - 128)).clamp(0, 7) as u32;
            let [b, g, r] = hashed(x, y);
            assert_eq!(at(&samples, i, j), [r, g, b], "({i}, {j})");
        }
    }
}
