// SPDX-License-Identifier: GPL-3.0-or-later
//! The pictures of 마스크 and 이모지 and how one is drawn: the 2D mask over
//! a cover's fill, the emoji alone (ADR-0015, amended 2026-12-11).
//!
//! Pictures are held premultiplied, converted once when they are made, and
//! sampled bilinearly and blended source-over on premultiplied values, as
//! tiny-skia does (`pixmap.rs`): interpolating straight values across a
//! transparent edge would draw a dark fringe. Drawing maps every output
//! pixel back into the picture (inverse mapping, as MediaPipe's
//! `affine_transformation_runner_opencv.cc` with `WARP_INVERSE_MAP`), with
//! no minification filter, as MediaPipe and OpenCV's `warpAffine`: a large
//! picture on a small face aliases (under the 2D mask the opaque fill
//! under it is what covers). The arithmetic is integer, or `f32` with
//! `+ − × ÷` and square root only, which IEEE 754 defines exactly, so the
//! output is the same on every platform.

use std::fmt;
use std::sync::Arc;

use garim_core::FrameMut;

use crate::placement::Placement;
use crate::settings::Bgr;
use crate::whole_frame::FittedPicture;

/// The longest side [`Artwork::new`] accepts, in pixels.
const MAX_SIDE: u32 = 1024;

/// A decoded square picture, premultiplied in the output's BGRA order,
/// which is what is drawn. A grey picture (every pixel's red, green and
/// blue equal, as the mask is) also keeps its straight grey, one byte a
/// pixel, from which the mask's tint is computed; a coloured picture keeps
/// nothing more. So a mask with even one pixel that is not grey loses its
/// shading and is drawn as its silhouette in the cover colour; the bundled
/// mask is checked to be grey by a test in the crate that embeds it.
pub struct Artwork {
    side: u32,
    premultiplied: Box<[u8]>,
    grey: Option<Box<[u8]>>,
}

impl Artwork {
    /// Takes `rgba`, straight-alpha RGBA, row-major, no padding (what a
    /// PNG decoder gives), `side` pixels a side. Returns `None` unless
    /// `side` is between 1 and 1024 and `rgba.len() == side * side * 4`.
    /// Allocates the premultiplied copy, and the grey copy when the picture
    /// is grey.
    pub fn new(side: u32, rgba: Vec<u8>) -> Option<Artwork> {
        if !(1..=MAX_SIDE).contains(&side) {
            return None;
        }
        let pixels = usize::try_from(side).ok()?.pow(2);
        if rgba.len() != pixels.checked_mul(4)? {
            return None;
        }
        let pixels = rgba.as_chunks::<4>().0;
        let premultiplied = pixels
            .iter()
            .flat_map(|&[r, g, b, a]| [premultiply(b, a), premultiply(g, a), premultiply(r, a), a])
            .collect();
        let is_grey = pixels.iter().all(|&[r, g, b, _]| r == g && g == b);
        let grey = is_grey.then(|| pixels.iter().map(|&[_, g, _, _]| g).collect());
        Some(Artwork {
            side,
            premultiplied,
            grey,
        })
    }

    pub(crate) fn picture(&self) -> Picture<'_> {
        Picture {
            side: self.side as usize,
            pixels: &self.premultiplied,
        }
    }

    pub(crate) fn side(&self) -> u32 {
        self.side
    }

    /// The largest disc centred on the picture in which every pixel is
    /// fully opaque (alpha 255), its diameter as a share of the side: 0.0
    /// when the centre itself is not opaque. Measured from the centre pixel
    /// `((side - 1) / 2, (side - 1) / 2)`: twice the distance to the
    /// nearest pixel centre that is not opaque, the pixels just outside the
    /// picture counting as not opaque, over the side. So a wholly opaque
    /// picture measures 1 (or `1 + 1 / side` for an odd side). Visits every
    /// pixel; made for a picture when it is chosen, not per frame.
    #[must_use]
    pub fn centred_opaque_disc(&self) -> f32 {
        let side = i64::from(self.side);
        let centre = (side - 1) / 2;
        let outside = (centre + 1).min(side - centre);
        let mut nearest = outside * outside;
        let pixels = self.premultiplied.as_chunks::<4>().0;
        for (y, row) in (0..).zip(pixels.chunks(self.side as usize)) {
            for (x, px) in (0..).zip(row) {
                if px[3] != 0xFF {
                    nearest = nearest.min((x - centre).pow(2) + (y - centre).pow(2));
                }
            }
        }
        // At most 2 · 1024² as a squared distance: exact in an `f32`.
        2.0 * (nearest as f32).sqrt() / self.side as f32
    }

    /// Whether any pixel has alpha above 0.
    #[must_use]
    pub fn draws_anything(&self) -> bool {
        self.premultiplied
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[3] > 0)
    }
}

/// Prints the size only.
impl fmt::Debug for Artwork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Artwork")
            .field("side", &self.side)
            .finish_non_exhaustive()
    }
}

/// What [`crate::FrameCover`] draws for 마스크 (over its fill) and 이모지
/// (alone).
/// Shared, so the app decodes the pictures once and every cover it builds
/// uses the same pixels.
#[derive(Clone, Debug)]
pub struct CoverArtwork {
    /// The mask: a grey picture with alpha. Grey 128 is drawn in the cover
    /// colour, lighter greys toward white and darker toward black
    /// (W3C Compositing, `hard-light`, the picture as source). A picture
    /// that is not grey is drawn as its silhouette in the cover colour.
    pub mask: Arc<Artwork>,
    /// The six emoji, in the order of [`crate::EmojiChoice`].
    pub emoji: [Arc<Artwork>; 6],
    /// The user's own picture, when the application holds one: drawn for
    /// [`crate::EmojiChoice::Own`] as an emoji is. `None` blurs the region
    /// of every face instead, so a face is never left bare for want of it.
    pub own: Option<Arc<Artwork>>,
    /// The background effect's picture (배경 이미지, ADR-0028), fitted to
    /// the frame size of the covers it is handed to. `None`, or a picture
    /// fitted to another size than the cover's, draws the backdrop in the
    /// mask colour instead. The whole-frame cover does not use it.
    pub whole_frame: Option<FittedPicture>,
}

/// A premultiplied BGRA picture, `side` pixels a side.
#[derive(Clone, Copy)]
pub(crate) struct Picture<'a> {
    side: usize,
    pixels: &'a [u8],
}

impl<'a> Picture<'a> {
    pub(crate) fn new(side: usize, pixels: &'a [u8]) -> Picture<'a> {
        Picture { side, pixels }
    }
}

/// `channel · alpha / 255`, rounded to nearest.
fn premultiply(channel: u8, alpha: u8) -> u8 {
    ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8
}

/// One channel of `colour` shaded by `grey`: grey 128 gives the colour,
/// 0 black and 255 white, in between mixed linearly toward black or white.
/// W3C Compositing's `hard-light` (`#blendinghardlight`) with the grey as
/// source and the colour as backdrop, midpoint 128.
pub(crate) fn tint(grey: u8, colour: u8) -> u8 {
    let (grey, colour) = (u32::from(grey), u32::from(colour));
    if grey <= 128 {
        ((colour * grey + 64) / 128) as u8
    } else {
        (colour + ((255 - colour) * (grey - 128) + 63) / 127) as u8
    }
}

/// Writes `mask` tinted with `colour` into `out`, premultiplied BGRA, the
/// size of the mask's pixels. A mask that is not grey is tinted as grey
/// 128 throughout: its silhouette in the colour.
pub(crate) fn tint_into(mask: &Artwork, colour: Bgr, out: &mut [u8]) {
    let pixels = mask.premultiplied.as_chunks::<4>().0;
    let greys = mask.grey.as_deref().unwrap_or(&[]);
    let outputs = out.as_chunks_mut::<4>().0;
    for (i, (&[_, _, _, a], px)) in pixels.iter().zip(outputs).enumerate() {
        let grey = greys.get(i).copied().unwrap_or(128);
        let shade = |c| premultiply(tint(grey, c), a);
        *px = [
            shade(colour.blue),
            shade(colour.green),
            shade(colour.red),
            a,
        ];
    }
}

/// Draws `picture` into `out` as a square placed by `at`, clipped to the
/// frame. Every failure inside draws nothing more: there is no error, so
/// what was drawn before this (the 2D mask's fill) stays whatever happens
/// here. A square under two pixels a side draws nothing.
///
/// Returns whether the square met the frame: true when at least one frame
/// pixel was visited, whatever the picture's alpha there (wholly
/// transparent artwork still "drew"); false for a picture of side 0, a
/// square under two pixels a side, or a square that misses the frame
/// (a turned one can miss it while its bounding box meets it).
#[must_use]
pub(crate) fn draw(out: &mut FrameMut<'_>, picture: Picture<'_>, at: Placement) -> bool {
    let drawable = at.side >= 2.0 && picture.side > 0;
    if !drawable {
        return false;
    }
    let (ux, uy) = at.direction();
    let n = picture.side as f32;
    // Picture pixels per frame pixel, and how far the turned square
    // reaches from its centre along x and y.
    let scale = n / at.side;
    let reach = at.side * 0.5 * (ux.abs() + uy.abs());
    let size = out.size();
    let Some((x0, x1)) = covered(at.centre_x, reach, size.width()) else {
        return false;
    };
    let Some((y0, y1)) = covered(at.centre_y, reach, size.height()) else {
        return false;
    };
    let mut drew = false;
    let texels = picture.pixels.as_chunks::<4>().0;
    // One pixel to the right moves the sample by a constant step. Each
    // pixel's sample is the row's first, from the exact inverse mapping,
    // plus its offset times the step: a multiply, not a running sum, so
    // nothing drifts along a row.
    let (step_x, step_y) = (ux * scale, -uy * scale);
    let first_dx = x0 as f32 + 0.5 - at.centre_x;
    let count = x1 - x0;
    for y in y0..y1 {
        let Some(row) = out.row_mut(y) else {
            return drew;
        };
        let dy = y as f32 + 0.5 - at.centre_y;
        let row_ax = (first_dx * ux + dy * uy) * scale + n * 0.5;
        let row_ay = (dy * ux - first_dx * uy) * scale + n * 0.5;
        let span = within(row_ax, step_x, n, count).zip(within(row_ay, step_y, n, count));
        let Some(((ax_from, ax_to), (ay_from, ay_to))) = span else {
            continue;
        };
        let pixels = row.as_chunks_mut::<4>().0;
        for t in ax_from.max(ay_from)..ax_to.min(ay_to) {
            let ax = row_ax + t as f32 * step_x;
            let ay = row_ay + t as f32 * step_y;
            let inside = ax >= 0.0 && ax < n && ay >= 0.0 && ay < n;
            if let (true, Some(px)) = (inside, pixels.get_mut((x0 + t) as usize)) {
                blend(px, sample(texels, picture.side, ax, ay));
                drew = true;
            }
        }
    }
    drew
}

/// The offsets `t` in `0..count` at which `start + t · step` can lie in
/// `[0, n)`, one wider on each side than the exact bounds (the caller
/// checks each sample); `None` when there are none. Pixels outside the
/// turned square are then not visited at all.
fn within(start: f32, step: f32, n: f32, count: u32) -> Option<(u32, u32)> {
    if step == 0.0 {
        return (start >= 0.0 && start < n).then_some((0, count));
    }
    let (at_zero, at_n) = (-start / step, (n - start) / step);
    let (low, high) = if at_zero < at_n {
        (at_zero, at_n)
    } else {
        (at_n, at_zero)
    };
    if !(low.is_finite() && high.is_finite()) {
        return Some((0, count));
    }
    let (low, high) = ((low - 1.0).floor(), (high + 1.0).floor());
    if high < 0.0 || low >= count as f32 {
        return None;
    }
    // Non-negative and below `count` after the checks, so the casts are
    // exact.
    let first = if low > 0.0 { low as u32 } else { 0 };
    let end = if high < count as f32 {
        high as u32 + 1
    } else {
        count
    };
    (first < end).then_some((first, end))
}

/// The frame pixels `first..end` whose centres the span `centre ± reach`
/// can touch, within `0..limit`; `None` when there are none or the span is
/// not finite.
fn covered(centre: f32, reach: f32, limit: u32) -> Option<(u32, u32)> {
    let (low, high) = (centre - reach, centre + reach);
    if !(low.is_finite() && high.is_finite()) || high < 0.0 || low >= limit as f32 {
        return None;
    }
    // Both are cast from non-negative values below `limit`, so the casts
    // truncate toward zero, which is the floor.
    let first = if low > 0.0 { low as u32 } else { 0 };
    let last = if high < limit as f32 {
        high as u32
    } else {
        limit - 1
    };
    (first <= last).then_some((first, last + 1))
}

/// The picture at (`ax`, `ay`), in picture pixels with pixel `i`'s centre
/// at `i + 0.5`: bilinear between the four nearest of `texels`, `side` a
/// row, each index clamped to the picture, premultiplied BGRA.
fn sample(texels: &[[u8; 4]], side: usize, ax: f32, ay: f32) -> [u8; 4] {
    let (left, right, wx) = neighbours(ax, side);
    let (top, bottom, wy) = neighbours(ay, side);
    let at = |x: usize, y: usize| texels.get(y * side + x).copied().unwrap_or([0; 4]);
    let (p00, p10, p01, p11) = (
        at(left, top),
        at(right, top),
        at(left, bottom),
        at(right, bottom),
    );
    std::array::from_fn(|c| {
        let mix = |a: u8, b: u8| u32::from(a) * (256 - wx) + u32::from(b) * wx;
        let upper = mix(p00[c], p10[c]);
        let lower = mix(p01[c], p11[c]);
        ((upper * (256 - wy) + lower * wy + (1 << 15)) >> 16) as u8
    })
}

/// For a coordinate `a` in `[0, side)`: the indices of the pixels on each
/// side of it, clamped to `0..side`, and the weight of the second in
/// 256ths.
fn neighbours(a: f32, side: usize) -> (usize, usize, u32) {
    // `a - 0.5` lies in [-0.5, side - 0.5); one more is positive, so the
    // cast truncates to the floor plus one.
    let shifted = a + 0.5;
    let after = shifted as usize;
    let weight = ((shifted - after as f32) * 256.0) as u32;
    let last = side - 1;
    (
        after.saturating_sub(1).min(last),
        after.min(last),
        weight.min(256),
    )
}

/// Source-over of the premultiplied `source` onto the opaque pixel `px`.
fn blend(px: &mut [u8; 4], source: [u8; 4]) {
    let alpha = source[3];
    if alpha == 0 {
        return;
    }
    if alpha == 0xFF {
        *px = source;
        return;
    }
    let keep = u32::from(255 - alpha);
    for (channel, from) in px.iter_mut().zip(source).take(3) {
        let mixed = u32::from(from) + (u32::from(*channel) * keep + 127) / 255;
        *channel = mixed.min(255) as u8;
    }
    if let Some(a) = px.get_mut(3) {
        *a = 0xFF;
    }
}

#[cfg(test)]
mod tests {
    use garim_core::{FrameBuffer, FrameSize, PixelFormat};
    use proptest::prelude::*;

    use super::*;

    /// A 64x64 premultiplied picture: two colours, partial alpha toward
    /// the bottom, opaque up to its edges so a pixel dropped or added at
    /// the square's edge changes the output.
    fn reference_picture() -> Vec<u8> {
        (0..64 * 64_u32)
            .flat_map(|i| {
                let (x, y) = (i % 64, i / 64);
                let a = if y < 32 { 0xFF } else { (255 - 2 * y) as u8 };
                let (r, g, b) = if x < y {
                    (0xD0, 0x20, 0x20)
                } else {
                    (0x20, 0x40, 0xD0)
                };
                [premultiply(b, a), premultiply(g, a), premultiply(r, a), a]
            })
            .collect()
    }

    /// The fast loop's arithmetic over every pixel of the bounding box,
    /// without the row spans.
    fn reference_draw(out: &mut FrameMut<'_>, picture: Picture<'_>, at: Placement) {
        let (ux, uy) = at.direction();
        let n = picture.side as f32;
        let scale = n / at.side;
        let reach = at.side * 0.5 * (ux.abs() + uy.abs());
        let size = out.size();
        let (Some((x0, x1)), Some((y0, y1))) = (
            covered(at.centre_x, reach, size.width()),
            covered(at.centre_y, reach, size.height()),
        ) else {
            return;
        };
        let texels = picture.pixels.as_chunks::<4>().0;
        let (step_x, step_y) = (ux * scale, -uy * scale);
        let first_dx = x0 as f32 + 0.5 - at.centre_x;
        for y in y0..y1 {
            let dy = y as f32 + 0.5 - at.centre_y;
            let row_ax = (first_dx * ux + dy * uy) * scale + n * 0.5;
            let row_ay = (dy * ux - first_dx * uy) * scale + n * 0.5;
            let row = out.row_mut(y).unwrap();
            let pixels = row.as_chunks_mut::<4>().0;
            for t in 0..x1 - x0 {
                let ax = row_ax + t as f32 * step_x;
                let ay = row_ay + t as f32 * step_y;
                if ax >= 0.0 && ax < n && ay >= 0.0 && ay < n {
                    let px = &mut pixels[(x0 + t) as usize];
                    blend(px, sample(texels, picture.side, ax, ay));
                }
            }
        }
    }

    fn placement(centre: (f32, f32), side: f32, eye: (f32, f32)) -> Placement {
        Placement {
            centre_x: centre.0,
            centre_y: centre.1,
            side,
            eye_x: eye.0,
            eye_y: eye.1,
        }
    }

    #[test]
    fn the_fast_loop_matches_the_per_pixel_reference_at_720p() {
        let size = FrameSize::new(1280, 720).unwrap();
        let pixels = reference_picture();
        let picture = Picture::new(64, &pixels);
        let middle = (640.0, 360.0);
        let cases = [
            placement(middle, 600.0, (100.0, 0.0)),
            placement(middle, 600.0, (0.0, 100.0)),
            placement(middle, 600.0, (100.0, 100.0)),
            placement(middle, 600.0, (1000.0, 1.0)),
            placement(middle, 600.0, (1000.0, 0.001)),
            placement(middle, 600.0, (1.0, 1000.0)),
            placement(middle, 600.0, (0.001, 1000.0)),
            placement(middle, 600.0, (-1000.0, 0.001)),
            placement((90.0, 300.0), 500.0, (100.0, 30.0)),
            placement((1210.5, 420.25), 500.0, (100.0, -45.0)),
            placement(middle, 2000.0, (100.0, 40.0)),
            // A row's start lands within a few ulps of the picture's edge
            // (0 or 64) while the step along it is about 1e-7: where a
            // span computed by division and a stepped sum could disagree.
            placement((640.0, 360.5), 600.0, (1000.0, 0.001)),
            placement((640.0, 360.5), 600.0, (1000.0, -0.001)),
            placement((640.5, 360.0), 600.0, (0.001, 1000.0)),
            placement((640.5, 360.0), 600.0, (-0.001, 1000.0)),
            placement((640.0, 360.5), 600.0, (1000.0, 0.0001)),
        ];
        for (i, at) in cases.into_iter().enumerate() {
            let background = |buffer: &mut FrameBuffer| {
                for (j, byte) in buffer.frame_mut().plane_mut().0.iter_mut().enumerate() {
                    *byte = if j % 4 == 3 {
                        0xFF
                    } else {
                        (j * 7 % 251) as u8
                    };
                }
            };
            let mut fast = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
            let mut slow = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
            background(&mut fast);
            background(&mut slow);
            let _ = draw(&mut fast.frame_mut(), picture, at);
            reference_draw(&mut slow.frame_mut(), picture, at);
            let (a, b) = (
                fast.frame_mut().plane_mut().0.to_vec(),
                slow.frame_mut().plane_mut().0.to_vec(),
            );
            let differing = a.iter().zip(&b).filter(|(x, y)| x != y).count();
            assert_eq!(differing, 0, "case {i}");
        }
    }

    #[test]
    fn artwork_draw_reports_whether_it_drew() {
        let size = FrameSize::new(64, 48).unwrap();
        let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let clear = [0_u8; 4 * 2 * 2];
        let transparent = Picture::new(2, &clear);
        let upright = (1.0, 0.0);
        let mut drew = |picture, at| draw(&mut buffer.frame_mut(), picture, at);
        // Transparent artwork still visits frame pixels: it drew.
        assert!(drew(transparent, placement((10.0, 10.0), 4.0, upright)));
        assert!(!drew(transparent, placement((10.0, 10.0), 1.9, upright)));
        assert!(!drew(
            Picture::new(0, &[]),
            placement((10.0, 10.0), 4.0, upright)
        ));
        assert!(!drew(transparent, placement((-50.0, -50.0), 4.0, upright)));
        // Turned 45 degrees about (-19, -19): the bounding box reaches
        // 28.3 px and so meets the frame, the turned square does not (every
        // frame pixel centre is at least 19.5 + 19.5 = 39 > 28.3 away along
        // the diagonal).
        let diamond = placement((-19.0, -19.0), 40.0, (1.0, 1.0));
        assert!(!drew(transparent, diamond));
    }

    #[test]
    fn tint_of_128_is_the_colour_and_ends_are_black_and_white() {
        for colour in [0, 1, 0x26, 0x80, 0xFE, 0xFF] {
            assert_eq!(tint(128, colour), colour);
            assert_eq!(tint(0, colour), 0);
            assert_eq!(tint(255, colour), 255);
        }
        // Halfway to black is half the colour.
        assert_eq!(tint(64, 0x80), 0x40);
    }

    proptest! {
        #[test]
        fn the_tint_is_monotonic_in_the_grey(grey in 0_u8..255, colour: u8) {
            prop_assert!(tint(grey, colour) <= tint(grey + 1, colour));
        }
    }

    #[test]
    fn artwork_refuses_a_wrong_size() {
        assert!(Artwork::new(0, Vec::new()).is_none());
        assert!(Artwork::new(2, vec![0; 15]).is_none());
        assert!(Artwork::new(1025, vec![0; 1025 * 1025 * 4]).is_none());
        assert!(Artwork::new(2, vec![0; 16]).is_some());
    }

    #[test]
    fn only_a_grey_picture_keeps_its_grey() {
        let grey = Artwork::new(1, vec![90, 90, 90, 128]).and_then(|a| a.grey);
        assert_eq!(grey.as_deref(), Some(&[90_u8][..]));
        let coloured = Artwork::new(1, vec![90, 91, 90, 128]).map(|a| a.grey);
        assert_eq!(coloured, Some(None));
    }

    #[test]
    fn a_mask_that_is_not_grey_is_tinted_as_its_silhouette() {
        let colour = Bgr {
            blue: 10,
            green: 20,
            red: 30,
        };
        let mut out = [0; 4];
        if let Some(mask) = Artwork::new(1, vec![200, 0, 0, 0xFF]) {
            tint_into(&mask, colour, &mut out);
        }
        assert_eq!(out, [10, 20, 30, 0xFF]);
    }

    /// An artwork `side` a side whose alpha at (x, y) is `alpha(dx, dy)`,
    /// with dx and dy the offsets from the centre pixel `(side - 1) / 2`.
    fn alpha_by_offset(side: u32, alpha: impl Fn(i64, i64) -> u8) -> Artwork {
        let centre = i64::from((side - 1) / 2);
        let rgba = (0..side)
            .flat_map(|y| (0..side).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let a = alpha(i64::from(x) - centre, i64::from(y) - centre);
                [0x40, 0x80, 0xC0, a]
            })
            .collect();
        Artwork::new(side, rgba).unwrap()
    }

    #[test]
    fn a_full_opaque_square_is_one() {
        for side in [1, 7, 8, 512] {
            let disc = alpha_by_offset(side, |_, _| 0xFF).centred_opaque_disc();
            // Within one pixel: an odd side measures `1 + 1 / side`, which
            // `f32` rounds a hair past the bound.
            let pixel = 1.0 / side as f32 + f32::EPSILON;
            assert!((disc - 1.0).abs() <= pixel, "{side}: {disc}");
        }
    }

    #[test]
    fn a_centred_disc_measures_its_diameter() {
        let disc = alpha_by_offset(101, |dx, dy| {
            if dx * dx + dy * dy <= 30 * 30 {
                0xFF
            } else {
                0x80
            }
        });
        let measured = disc.centred_opaque_disc();
        assert!((measured - 60.0 / 101.0).abs() <= 2.0 / 101.0, "{measured}");
    }

    #[test]
    fn a_transparent_centre_is_zero() {
        let hole = alpha_by_offset(64, |dx, dy| if (dx, dy) == (0, 0) { 0xFE } else { 0xFF });
        assert_eq!(hole.centred_opaque_disc(), 0.0);
    }

    /// The ring's hole is the centre.
    #[test]
    fn an_opaque_ring_measures_zero() {
        let ring = alpha_by_offset(101, |dx, dy| {
            let r2 = dx * dx + dy * dy;
            if (10 * 10..=40 * 40).contains(&r2) {
                0xFF
            } else {
                0
            }
        });
        assert_eq!(ring.centred_opaque_disc(), 0.0);
    }

    #[test]
    fn draws_anything() {
        assert!(!alpha_by_offset(16, |_, _| 0).draws_anything());
        let one = alpha_by_offset(16, |dx, dy| u8::from((dx, dy) == (7, 8)));
        assert!(one.draws_anything());
    }

    #[test]
    fn artwork_is_premultiplied_in_bgra_order() {
        let artwork = Artwork::new(1, vec![200, 100, 50, 128]);
        let pixels = artwork.map(|a| a.premultiplied.to_vec());
        assert_eq!(pixels, Some(vec![25, 50, 100, 128]));
    }
}
