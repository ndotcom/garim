// SPDX-License-Identifier: GPL-3.0-or-later
//! The background effect's picture (배경 이미지, ADR-0028): the picture
//! handed in, fitted to the frame (crop about the centre to fill, area
//! average down, bilinear up) and drawn with no camera pixel. Each test
//! draws it alone: the effect 이미지 under `NoPerson` with no matte
//! (ADR-0028, item 4), which copies the fitted picture with alpha 0xFF.

use garim_core::{
    FaceLostSetting, FrameBuffer, FrameMut, FrameSize, PixelFormat, PolicyOutput, WholeFrameFill,
};
use garim_render::{BackgroundEffect, CoverPicture, FittedPicture, RenderSettings};
use proptest::prelude::*;

use crate::common::*;

const IMAGE: PolicyOutput =
    PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(WholeFrameFill::Image));
const SOLID: PolicyOutput =
    PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(WholeFrameFill::Solid));

/// `style` under the background effect 이미지.
fn picture_effect(style: garim_core::CoverStyle) -> RenderSettings {
    RenderSettings {
        background: BackgroundEffect::Picture,
        ..settings(style)
    }
}

/// What the background effect 이미지 draws for `picture` on a frame of
/// `size` under `NoPerson` with no matte, the camera a marker the pictures
/// do not hold.
fn drawn(picture: &CoverPicture, size: FrameSize) -> FrameBuffer {
    let camera = uniform(size, [0x11, 0x22, 0x33, 0x44]);
    let artwork = artwork_with_picture(picture, size);
    let mut cover = cover_with(
        size,
        picture_effect(garim_core::CoverStyle::Mosaic),
        artwork,
    );
    draw(&mut cover, &camera, PolicyOutput::NoPerson, &[])
}

/// Every pixel of `out`, row by row, as BGRA.
fn rows(out: &FrameBuffer) -> Vec<Vec<[u8; 4]>> {
    let size = out.size();
    (0..size.height())
        .map(|y| (0..size.width()).map(|x| pixel(out, x, y)).collect())
        .collect()
}

#[test]
fn the_background_picture_writes_every_pixel_byte() {
    let size = size(40, 24);
    // No byte of the picture is 0xA5; its alpha is not opaque.
    let picture = cover_picture(40, 24, |x, y| {
        [x as u8, y as u8, 0x60 + (x ^ y) as u8, 0x80]
    });
    let camera = uniform(size, [0xA5; 4]);
    let artwork = artwork_with_picture(&picture, size);
    let mut cover = cover_with(size, picture_effect(garim_core::CoverStyle::Mask), artwork);
    let (row, stride) = (40 * 4, 40 * 4 + 12);
    let mut bytes = vec![0xA5; stride * 24];
    let out = FrameMut::new(PixelFormat::Bgra8, size, (&mut bytes, stride)).unwrap();
    let plan = plan(&camera, PolicyOutput::NoPerson, &[]);
    garim_core::test_support::run_cover(&mut cover, frame(&camera), &plan, out).unwrap();
    for (y, line) in bytes.chunks(stride).enumerate() {
        let expected: Vec<u8> = (0..40)
            .flat_map(|x| [x as u8, y as u8, 0x60 + (x ^ y as u32) as u8, 0xFF])
            .collect();
        assert_eq!(&line[..row], &expected[..], "row {y}");
        assert!(line[row..].iter().all(|&b| b == 0), "padding of row {y}");
    }
}

#[test]
fn the_solid_fill_ignores_a_picture() {
    let camera = pattern(size(32, 18));
    let picture = cover_picture(32, 18, |_, _| [1, 2, 3, 0xFF]);
    let artwork = artwork_with_picture(&picture, camera.size());
    let mut cover = cover_with(
        camera.size(),
        settings(garim_core::CoverStyle::Emoji),
        artwork,
    );
    let out = draw(&mut cover, &camera, SOLID, &[]);
    assert_all(&out, whole(&out), WHOLE_FRAME_BLACK);
}

#[test]
fn no_picture_draws_the_solid_fill() {
    let camera = pattern(size(32, 18));
    let out = draw_with(
        settings(garim_core::CoverStyle::Mosaic),
        &camera,
        IMAGE,
        &[],
    );
    assert_all(&out, whole(&out), WHOLE_FRAME_BLACK);
}

/// A picture fitted to another size than the cover's is dropped when the
/// cover is built: the background is then the mask colour (ADR-0028, item
/// 5), never a picture of the wrong size.
#[test]
fn a_fitted_picture_of_another_size_is_not_drawn() {
    let camera = pattern(size(32, 18));
    let picture = cover_picture(32, 18, |_, _| [1, 2, 3, 0xFF]);
    let artwork = artwork_with_picture(&picture, size(16, 9));
    let mut cover = cover_with(
        camera.size(),
        picture_effect(garim_core::CoverStyle::Mosaic),
        artwork,
    );
    let out = draw(&mut cover, &camera, PolicyOutput::NoPerson, &[]);
    assert_all(&out, whole(&out), COLOUR_PIXEL);
}

/// Four quadrants A B / C D, with a border of E that a centred crop cuts
/// away: wider pictures lose columns, taller ones rows, a larger one is
/// also halved (whole 2x2 blocks of one colour, so the average is exact).
#[test]
fn a_picture_of_another_shape_is_cropped_about_its_centre() {
    const A: [u8; 4] = [10, 20, 30, 0xFF];
    const B: [u8; 4] = [40, 50, 60, 0xFF];
    const C: [u8; 4] = [70, 80, 90, 0xFF];
    const D: [u8; 4] = [100, 110, 120, 0xFF];
    const E: [u8; 4] = [200, 200, 200, 0xFF];
    // Quadrants of a picture whose middle `width` by `height` part is the
    // frame's, the rest E.
    let quadrants = |w: u32, h: u32, (x0, y0): (u32, u32), (vw, vh): (u32, u32)| {
        cover_picture(w, h, move |x, y| {
            let inside = (x0..x0 + vw).contains(&x) && (y0..y0 + vh).contains(&y);
            match (inside, x < w / 2, y < h / 2) {
                (false, _, _) => E,
                (true, true, true) => A,
                (true, false, true) => B,
                (true, true, false) => C,
                (true, false, false) => D,
            }
        })
    };
    let frame = size(4, 2);
    let expected = vec![vec![A, A, B, B], vec![C, C, D, D]];
    let wider = quadrants(8, 2, (2, 0), (4, 2));
    let taller = quadrants(4, 4, (0, 1), (4, 2));
    let wider_and_halved = quadrants(16, 4, (4, 0), (8, 4));
    let taller_and_halved = quadrants(8, 8, (0, 2), (8, 4));
    for (name, picture) in [
        ("wider", wider),
        ("taller", taller),
        ("wider, halved", wider_and_halved),
        ("taller, halved", taller_and_halved),
    ] {
        assert_eq!(rows(&drawn(&picture, frame)), expected, "{name}");
    }
}

/// 2x1 to 4x2: scale 2. Output pixel centres fall at 0.25, 0.75, 1.25 and
/// 1.75 source pixels; the first and last lie beyond the outer centres
/// and take the edge pixel, the middle two mix a quarter and three
/// quarters.
#[test]
fn a_smaller_picture_is_enlarged_to_fill() {
    let picture = cover_picture(2, 1, |x, _| {
        let v = if x == 0 { 0 } else { 200 };
        [v, v, v, 0xFF]
    });
    let grey = |v: u8| [v, v, v, 0xFF];
    let row = vec![grey(0), grey(50), grey(150), grey(200)];
    assert_eq!(rows(&drawn(&picture, size(4, 2))), vec![row.clone(), row]);
}

/// 3x3 to 2x2: each output pixel covers one and a half source pixels, so
/// the pixel cut by its edge counts half.
#[test]
fn a_reduced_picture_weighs_a_cut_pixel_by_the_part_covered() {
    let values = [0_u8, 150, 30];
    let picture = cover_picture(3, 3, |x, _| {
        let v = values[x as usize];
        [v, v, v, 0xFF]
    });
    let grey = |v: u8| [v, v, v, 0xFF];
    // (0 + 150 / 2) / 1.5 = 50; (150 / 2 + 30) / 1.5 = 70.
    let row = vec![grey(50), grey(70)];
    assert_eq!(rows(&drawn(&picture, size(2, 2))), vec![row.clone(), row]);
}

#[test]
fn a_cover_picture_of_the_wrong_length_is_refused() {
    assert!(CoverPicture::new(2, 2, vec![0; 15].into()).is_none());
    assert!(CoverPicture::new(2, 2, vec![0; 17].into()).is_none());
    assert!(CoverPicture::new(0, 2, Vec::new().into()).is_none());
    assert!(CoverPicture::new(2, 0, Vec::new().into()).is_none());
    assert!(CoverPicture::new(2, 2, vec![0; 16].into()).is_some());
}

/// Fitting a picture to its own size changes nothing but alpha.
#[test]
fn a_picture_of_the_frame_size_is_drawn_as_it_is() {
    let picture = cover_picture(7, 5, |x, y| [x as u8, y as u8, 9, 0]);
    let expected: Vec<Vec<[u8; 4]>> = (0..5)
        .map(|y| (0..7).map(|x| [x as u8, y as u8, 9, 0xFF]).collect())
        .collect();
    assert_eq!(rows(&drawn(&picture, size(7, 5))), expected);
    // `fit` accepts a picture of any shape for any frame size.
    assert!(FittedPicture::fit(&picture, size(1, 1)).is_ok());
}

const UNIFORM: [u8; 4] = [0x3C, 0x8A, 0xD2, 0x40];

/// Every pixel of a uniform picture fitted to `frame` is its colour, alpha
/// opaque: the weights of every reduction, enlargement and crop sum to one.
fn assert_uniform_fit(picture: (u32, u32), frame: (u32, u32)) {
    let picture = cover_picture(picture.0, picture.1, |_, _| UNIFORM);
    let out = drawn(&picture, size(frame.0, frame.1));
    assert_all(&out, whole(&out), opaque(UNIFORM));
}

proptest! {
    #[test]
    fn a_uniform_picture_fits_to_the_same_colour_at_every_size(
        pw in 1_u32..=64, ph in 1_u32..=64, fw in 1_u32..=64, fh in 1_u32..=64,
    ) {
        assert_uniform_fit((pw, ph), (fw, fh));
    }
}

#[test]
fn a_uniform_picture_fits_to_the_same_colour_at_the_edge_sizes() {
    for (picture, frame) in [
        ((1, 1), (1, 1)),
        ((1, 1), (1280, 720)),
        ((1, 37), (5, 3)),
        ((40, 1), (1, 40)),
        ((3, 2), (1280, 720)),
        ((4096, 4), (2, 2)),
        ((1280, 721), (1280, 720)),
    ] {
        assert_uniform_fit(picture, frame);
    }
}
