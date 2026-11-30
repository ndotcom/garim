// SPDX-License-Identifier: GPL-3.0-or-later
//! Cropping and conversion through the fake backend: the centred window,
//! unscaled, and each source layout against known BGRA values.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

use std::num::NonZeroU8;
use std::time::Duration;

use garim_capture::fake::{FakeCapture, FakePicture, Layout, open_fake};
use garim_capture::{ColourRange, Matrix};
use garim_core::{CaptureErrorKind, CaptureTime, FrameSize, StageError};

const LAYOUTS: [Layout; 4] = [Layout::Nv12, Layout::Uyvy, Layout::Yuy2, Layout::Bgra];

fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

/// Delivers `picture` to a camera opened at `output` and returns every
/// output row's bytes, or the error the receiver got.
fn convert(picture: &FakePicture, output: FrameSize) -> Result<Vec<Vec<u8>>, StageError> {
    let capture = FakeCapture::new();
    let (mut camera, mut receivers) = open_fake(&capture, output, NonZeroU8::MIN)?;
    camera.deliver(
        &picture.picture(),
        CaptureTime::from_duration(Duration::ZERO),
    );
    let frame = receivers[0].next_frame(Duration::ZERO)?;
    let view = frame.frame();
    Ok((0..output.height())
        .map(|y| view.row(y).unwrap().to_vec())
        .collect())
}

/// A picture of `layout` where every pixel has luma `y` and chroma `u`, `v`
/// (B, G, R = `y`, `u`, `v` for BGRA).
fn flat(layout: Layout, at: FrameSize, [y, u, v]: [u8; 3]) -> FakePicture {
    FakePicture::from_fn(layout, at, move |plane, _, column| match layout {
        Layout::Nv12 if plane == 0 => y,
        Layout::Nv12 => [u, v][column % 2],
        Layout::Uyvy => [u, y, v, y][column % 4],
        Layout::Yuy2 => [y, u, y, v][column % 4],
        Layout::Bgra => [y, u, v, 0xFF][column % 4],
    })
}

/// The first pixel's B, G, R.
fn first_pixel(rows: &[Vec<u8>]) -> [u8; 3] {
    [rows[0][0], rows[0][1], rows[0][2]]
}

fn near(actual: [u8; 3], expected: [u8; 3], tolerance: u8) -> bool {
    actual
        .iter()
        .zip(expected)
        .all(|(a, e)| a.abs_diff(e) <= tolerance)
}

#[test]
fn four_by_three_1280x960_is_cropped_centred_to_1280x720() {
    // B and G carry the source row's index.
    let source = FakePicture::from_fn(Layout::Bgra, size(1280, 960), |_, row, column| {
        [row as u8, (row >> 8) as u8, 0x40, 0xFF][column % 4]
    });
    let rows = convert(&source, size(1280, 720)).unwrap();
    let source_row = |row: &[u8]| usize::from(row[0]) | usize::from(row[1]) << 8;
    assert_eq!(source_row(&rows[0]), 120);
    assert_eq!(source_row(&rows[719]), 839);
}

#[test]
fn a_marker_in_the_source_lands_shifted_by_the_crop() {
    // A 10x10 square at column 100, row 300 of a 1280x960 source.
    let inside =
        |row: usize, column: usize| (300..310).contains(&row) && (100..110).contains(&(column / 4));
    let source = FakePicture::from_fn(Layout::Bgra, size(1280, 960), move |_, row, column| {
        if inside(row, column) { 0xEE } else { 0x10 }
    });
    let rows = convert(&source, size(1280, 720)).unwrap();
    for (y, row) in rows.iter().enumerate() {
        for x in 0..1280 {
            let expected = (180..190).contains(&y) && (100..110).contains(&x);
            assert_eq!(row[4 * x] == 0xEE, expected, "pixel ({x}, {y})");
        }
    }
}

#[test]
fn crop_offsets_stay_chroma_aligned() {
    // 20 wide into 12: offset (8 / 2) & !1 = 4 columns, so output column 0
    // is chroma pair 2 of the source. Pairs alternate between strong blue
    // (U 240) and strong yellow (U 16).
    let source = FakePicture::from_fn(Layout::Nv12, size(20, 4), |plane, _, column| match plane {
        0 => 128,
        _ if column % 2 == 1 => 128,
        _ => [240, 16][(column / 2) % 2],
    });
    let rows = convert(&source, size(12, 4)).unwrap();
    let blue = |x: usize| rows[0][4 * x];
    // Pair 2 is blue: columns 0 and 1 match each other and outshine 2 and 3.
    assert_eq!(blue(0), blue(1));
    assert_eq!(blue(2), blue(3));
    assert!(blue(0) > blue(2) + 100, "{} vs {}", blue(0), blue(2));
}

#[test]
fn size_with_no_side_equal_to_the_output_is_format_not_offered() {
    let source = FakePicture::marker(Layout::Nv12, size(1920, 1080));
    let error = convert(&source, size(1280, 720)).unwrap_err();
    assert_eq!(
        error,
        StageError::capture(CaptureErrorKind::FormatNotOffered)
    );
}

#[test]
fn nv12_uyvy_yuy2_and_bgra_convert_to_known_colours() {
    let at = size(4, 2);
    for layout in [Layout::Nv12, Layout::Uyvy, Layout::Yuy2] {
        let colour = |yuv| {
            let mut picture = flat(layout, at, yuv);
            picture.matrix = Some(Matrix::Bt709);
            first_pixel(&convert(&picture, at).unwrap())
        };
        assert_eq!(colour([16, 128, 128]), [0, 0, 0], "{layout:?} black");
        assert_eq!(colour([235, 128, 128]), [255, 255, 255], "{layout:?} white");
        // BT.709 limited red; +-2 is `yuv`'s Balanced fixed point.
        let red = colour([63, 102, 240]);
        assert!(near(red, [0, 0, 255], 2), "{layout:?} red {red:?}");
    }
    let bgra = flat(Layout::Bgra, at, [0x12, 0x34, 0x56]);
    assert_eq!(
        first_pixel(&convert(&bgra, at).unwrap()),
        [0x12, 0x34, 0x56]
    );
}

#[test]
fn range_follows_the_argument() {
    let at = size(4, 2);
    for layout in [Layout::Nv12, Layout::Uyvy, Layout::Yuy2] {
        let grey = |range| {
            let mut picture = flat(layout, at, [16, 128, 128]);
            picture.range = range;
            first_pixel(&convert(&picture, at).unwrap())
        };
        assert_eq!(grey(ColourRange::Limited), [0, 0, 0], "{layout:?}");
        assert_eq!(grey(ColourRange::Full), [16, 16, 16], "{layout:?}");
    }
}

#[test]
fn matrix_follows_the_argument() {
    let at = size(4, 2);
    for layout in [Layout::Nv12, Layout::Uyvy, Layout::Yuy2] {
        let green = |matrix| {
            let mut picture = flat(layout, at, [100, 16, 240]);
            picture.matrix = Some(matrix);
            first_pixel(&convert(&picture, at).unwrap())[1]
        };
        let (bt601, bt709) = (green(Matrix::Bt601), green(Matrix::Bt709));
        assert!(bt601.abs_diff(bt709) > 10, "{layout:?}: {bt601} vs {bt709}");
    }
}

#[test]
fn missing_matrix_follows_the_height_rule() {
    for (height, expected) in [(576, Matrix::Bt601), (578, Matrix::Bt709)] {
        let at = size(4, height);
        let colour = |matrix| {
            let mut picture = flat(Layout::Nv12, at, [100, 16, 240]);
            picture.matrix = matrix;
            first_pixel(&convert(&picture, at).unwrap())
        };
        assert_eq!(colour(None), colour(Some(expected)), "{height} lines");
    }
}

#[test]
fn output_alpha_is_opaque_for_every_layout() {
    let at = size(4, 2);
    for layout in LAYOUTS {
        // For BGRA the fourth byte is the source's alpha: 0.
        let picture = FakePicture::from_fn(
            layout,
            at,
            |_, _, column| {
                if column % 4 == 3 { 0 } else { 0x60 }
            },
        );
        let rows = convert(&picture, at).unwrap();
        let opaque = rows.iter().flatten().skip(3).step_by(4).all(|a| *a == 0xFF);
        assert!(opaque, "{layout:?}");
    }
}

/// A picture of `layout` whose pixel (x, y) has luma, U and V
/// `yuv(x, y)`; chroma is sampled at the pair's (or block's) top-left
/// pixel. BGRA stores them as B = U, G = Y, R = V.
fn picture_of(layout: Layout, at: FrameSize, yuv: impl Fn(usize, usize) -> [u8; 3]) -> FakePicture {
    FakePicture::from_fn(layout, at, move |plane, row, column| {
        let pair = column / 4 * 2;
        match layout {
            Layout::Nv12 if plane == 0 => yuv(column, row)[0],
            Layout::Nv12 => yuv(column / 2 * 2, row * 2)[1 + column % 2],
            Layout::Uyvy => {
                let [y0, u, v] = yuv(pair, row);
                [u, y0, v, yuv(pair + 1, row)[0]][column % 4]
            }
            Layout::Yuy2 => {
                let [y0, u, v] = yuv(pair, row);
                [y0, u, yuv(pair + 1, row)[0], v][column % 4]
            }
            Layout::Bgra => {
                let [y, u, v] = yuv(column / 4, row);
                [u, y, v, 0xFF][column % 4]
            }
        }
    })
}

/// For each layout and both crop directions, a square in luma and, in a
/// second picture, a square in chroma come out at their source position
/// moved by the crop offset, unscaled. A wrong byte offset for a packed
/// layout or a wrong chroma row for NV12 moves a square.
#[test]
fn squares_in_luma_and_chroma_land_shifted_by_the_crop_for_every_layout() {
    let inside = |x: usize, y: usize| (30..40).contains(&x) && (8..14).contains(&y);
    let output = size(64, 16);
    // (source, crop offset): horizontal crop 96 -> 64, vertical 24 -> 16.
    for (source, (x0, y0)) in [(size(96, 16), (16, 0)), (size(64, 24), (0, 4))] {
        for layout in LAYOUTS {
            let luma = picture_of(layout, source, |x, y| {
                [if inside(x, y) { 235 } else { 40 }, 128, 128]
            });
            let chroma = picture_of(layout, source, |x, y| {
                [40, if inside(x, y) { 240 } else { 16 }, 128]
            });
            // Luma shows in G, the U square in B.
            for (picture, channel) in [(luma, 1), (chroma, 0)] {
                let rows = convert(&picture, output).unwrap();
                for (y, row) in rows.iter().enumerate() {
                    for x in 0..64 {
                        let lit = row[4 * x + channel] > 128;
                        let expected = inside(x + x0, y + y0);
                        assert_eq!(
                            lit, expected,
                            "{layout:?} {source:?} channel {channel} ({x}, {y})"
                        );
                    }
                }
            }
        }
    }
}

/// Y, U, V bytes for an RGB colour under `matrix` and `range`, rounded.
fn yuv_of([r, g, b]: [f64; 3], matrix: Matrix, range: ColourRange) -> [u8; 3] {
    let (kr, kb) = match matrix {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt709 => (0.2126, 0.0722),
    };
    let y = kr * r + (1.0 - kr - kb) * g + kb * b;
    let (u, v) = ((b - y) / (2.0 * (1.0 - kb)), (r - y) / (2.0 * (1.0 - kr)));
    let (y, u, v) = match range {
        ColourRange::Limited => (
            16.0 + y * 219.0 / 255.0,
            128.0 + u * 224.0 / 255.0,
            128.0 + v * 224.0 / 255.0,
        ),
        ColourRange::Full => (y, 128.0 + u, 128.0 + v),
    };
    [y, u, v].map(|c| c.round().clamp(0.0, 255.0) as u8)
}

/// Known colours at a width of 64, which reaches `yuv`'s SIMD paths (NEON,
/// AVX, SSE) and not only its scalar tail, checked in every pixel of every
/// row, under both ranges and both matrices. The tolerance of 3 covers the rounding of the YUV bytes above
/// (full-range blue's U of 255.5 is clamped) plus `yuv`'s Balanced fixed
/// point (+-2).
#[test]
fn known_colours_convert_at_simd_width_for_every_yuv_layout() {
    let colours = [
        [255.0, 0.0, 0.0],
        [0.0, 255.0, 0.0],
        [0.0, 0.0, 255.0],
        [0.0; 3],
        [255.0; 3],
        // Saturated colours clip to the same bytes under either range or
        // matrix; these do not, so a wrong range or matrix fails.
        [128.0; 3],
        [200.0, 100.0, 50.0],
        [60.0, 160.0, 220.0],
    ];
    let at = size(64, 4);
    for layout in [Layout::Nv12, Layout::Uyvy, Layout::Yuy2] {
        for matrix in [Matrix::Bt601, Matrix::Bt709] {
            for range in [ColourRange::Limited, ColourRange::Full] {
                for rgb in colours {
                    let yuv = yuv_of(rgb, matrix, range);
                    let mut picture = picture_of(layout, at, |_, _| yuv);
                    (picture.matrix, picture.range) = (Some(matrix), range);
                    let expected = [rgb[2], rgb[1], rgb[0]].map(|c| c as u8);
                    for row in convert(&picture, at).unwrap() {
                        for pixel in row.as_chunks::<4>().0 {
                            let bgr = [pixel[0], pixel[1], pixel[2]];
                            let case = format!("{layout:?} {matrix:?} {range:?} {rgb:?}");
                            assert!(near(bgr, expected, 3), "{case}: {bgr:?}");
                        }
                    }
                }
            }
        }
    }
}
