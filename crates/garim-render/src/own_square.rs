// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's own picture made into the square [`crate::Artwork::new`]
//! takes (ADR-0015, amendment of 2026-12-15). Run when a picture is chosen
//! or loaded, never per frame.
//!
//! The crop is about the centre, as the background picture's fit
//! (`whole_frame.rs`, CSS `object-fit: cover`). The reduction takes that
//! fit's area-averaging taps (FFmpeg's `SWS_AREA`, "downscale only"), whose
//! weights sum exactly to one, and sums `colour · alpha` and `alpha` with
//! them: each output colour is the alpha-weighted mean of the colours under
//! it, so a transparent pixel's colour does not bleed, a uniform picture
//! comes back exactly, and no colour can exceed 255. The sums are exact
//! integers (rows in `u32` [`ONE`]ths, columns in `u64`), so the output is
//! the same on every platform.

use crate::whole_frame::{ONE, Tap, taps};

/// The side [`square_rgba`] reduces a larger square to, in pixels.
pub const OWN_SIDE: u32 = 512;

/// A picture of any shape as the square `Artwork::new` takes: the centre
/// crop to a square (the larger side's overflow cut evenly, the odd pixel
/// cut on the far side), then, when that square is larger than
/// [`OWN_SIDE`], reduced to it by area averaging in premultiplied colour;
/// never enlarged. Straight RGBA in and out, row-major, no padding.
/// `None` when `width` or `height` is 0 or `rgba.len() != width * height *
/// 4`. Allocates the output.
pub fn square_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<(u32, Vec<u8>)> {
    let (w, h) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
    if w == 0 || h == 0 || rgba.len() != w.checked_mul(h)?.checked_mul(4)? {
        return None;
    }
    let side = w.min(h);
    let (left, top) = ((w - side) / 2, (h - side) / 2);
    // Row `y` of the centred square.
    let row = |y: usize| {
        let start = 4 * ((top + y) * w + left);
        rgba.get(start..start + 4 * side)
    };
    let side_u32 = width.min(height);
    if side_u32 <= OWN_SIDE {
        let mut out = Vec::with_capacity(4 * side * side);
        for y in 0..side {
            out.extend_from_slice(row(y)?);
        }
        return Some((side_u32, out));
    }
    let lines = taps(side_u32, OWN_SIDE, (OWN_SIDE, side_u32));
    let mut line = vec![0_u32; 4 * side];
    let mut out = Vec::with_capacity(4 * lines.len() * lines.len());
    for tap in &lines {
        sum_rows(tap, &row, &mut line)?;
        for column in &lines {
            out.extend_from_slice(&sum_columns(&line, column));
        }
    }
    Some((OWN_SIDE, out))
}

/// Adds the rows under `tap`, weighted, into `line`: per pixel
/// `colour · alpha` for red, green and blue, then `alpha`, in [`ONE`]ths.
/// At most `255 · 255 · ONE`, which fits a `u32`, since the weights sum to
/// `ONE`. `None` when a row is missing, which the taps never ask for.
fn sum_rows<'a>(
    tap: &Tap,
    row: &impl Fn(usize) -> Option<&'a [u8]>,
    line: &mut [u32],
) -> Option<()> {
    line.fill(0);
    for (weight, y) in tap.weights.iter().zip(tap.first..) {
        let pixels = row(y)?.as_chunks::<4>().0;
        for (sums, &[r, g, b, a]) in line.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
            let alpha = weight * u32::from(a);
            for (sum, colour) in sums.iter_mut().zip([r, g, b]) {
                *sum += alpha * u32::from(colour);
            }
            sums[3] += alpha;
        }
    }
    Some(())
}

/// One output pixel, straight RGBA, from `line`'s pixels under `column`:
/// each colour the rounded alpha-weighted mean, alpha the rounded mean;
/// colour 0 where nothing is opaque at all.
fn sum_columns(line: &[u32], column: &Tap) -> [u8; 4] {
    let pixels = line.as_chunks::<4>().0.iter().skip(column.first);
    let mut sums = [0_u64; 4];
    for (weight, px) in column.weights.iter().zip(pixels) {
        for (sum, value) in sums.iter_mut().zip(px) {
            *sum += u64::from(*weight) * u64::from(*value);
        }
    }
    let [r, g, b, alpha] = sums;
    if alpha == 0 {
        return [0; 4];
    }
    // A weighted mean of bytes: at most 255, so the casts keep every bit.
    let mean = |sum: u64| ((sum + alpha / 2) / alpha) as u8;
    // Two passes of `ONE`ths: at most 255 << 32, so the shift leaves a byte.
    let ones = u64::from(ONE) * u64::from(ONE);
    [mean(r), mean(g), mean(b), ((alpha + ones / 2) / ones) as u8]
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// A picture `width` by `height`, each pixel straight RGBA from
    /// `pixel(x, y)`.
    fn picture(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| pixel(x, y))
            .collect()
    }

    /// A pixel that tells its position apart: x in red, y in green.
    fn marked(x: u32, y: u32) -> [u8; 4] {
        [x as u8, y as u8, 0x40, 0xFF]
    }

    #[test]
    fn a_wide_picture_is_cropped_evenly_and_keeps_its_centre() {
        // 7 wide, 4 high: 3 columns of overflow, 1 cut on the left and 2 on
        // the right.
        let (side, rgba) = square_rgba(7, 4, &picture(7, 4, marked)).unwrap();
        assert_eq!(side, 4);
        assert_eq!(rgba, picture(4, 4, |x, y| marked(x + 1, y)));
    }

    #[test]
    fn a_tall_picture_likewise() {
        let (side, rgba) = square_rgba(4, 7, &picture(4, 7, marked)).unwrap();
        assert_eq!(side, 4);
        assert_eq!(rgba, picture(4, 4, |x, y| marked(x, y + 1)));
    }

    #[test]
    fn a_small_picture_is_not_enlarged() {
        let (side, rgba) = square_rgba(100, 300, &picture(100, 300, marked)).unwrap();
        assert_eq!(side, 100);
        assert_eq!(rgba, picture(100, 100, |x, y| marked(x, y + 100)));
    }

    /// 1024 to 512 halves each side: every output pixel is the mean of a
    /// 2x2 block, here a block of one colour, so exactly that colour.
    #[test]
    fn a_large_square_is_reduced_to_512() {
        let block = |x: u32, y: u32| [(x / 2) as u8, (y / 2) as u8, (x / 4) as u8, 0xFF];
        let (side, rgba) = square_rgba(1024, 1024, &picture(1024, 1024, block)).unwrap();
        assert_eq!(side, OWN_SIDE);
        assert_eq!(rgba, picture(512, 512, |x, y| block(2 * x, 2 * y)));
    }

    /// Opaque red beside fully transparent green, reduced 2 to 1: the
    /// green, weighted by its alpha of 0, adds nothing to the colour.
    #[test]
    fn transparent_pixels_do_not_bleed_colour_when_reduced() {
        let checker = |x: u32, y: u32| {
            if (x + y).is_multiple_of(2) {
                [0xFF, 0, 0, 0xFF]
            } else {
                [0, 0xFF, 0, 0]
            }
        };
        let (side, rgba) = square_rgba(1024, 1024, &picture(1024, 1024, checker)).unwrap();
        assert_eq!(side, OWN_SIDE);
        for px in rgba.as_chunks::<4>().0 {
            // Alpha 127.5 rounds up.
            assert_eq!(*px, [0xFF, 0, 0, 128]);
        }
    }

    /// 1000 to 512 cuts source pixels at output pixel edges: the weights
    /// still sum to one, so an opaque picture stays opaque everywhere.
    #[test]
    fn an_opaque_picture_reduced_from_1000_to_512_keeps_alpha_255_everywhere() {
        let noisy = |x: u32, y: u32| [(x * 7 + y) as u8, (x ^ y) as u8, (y * 13) as u8, 0xFF];
        let (side, rgba) = square_rgba(1000, 1000, &picture(1000, 1000, noisy)).unwrap();
        assert_eq!(side, OWN_SIDE);
        assert!(rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 0xFF));
    }

    /// The case 8-bit premultiplied storage loses: at alpha 1 every
    /// colour premultiplies to 0 or 1.
    #[test]
    fn a_uniform_picture_at_alpha_one_is_reduced_exactly() {
        let colour = [0x37, 0xC1, 0x05, 1];
        let (side, rgba) = square_rgba(700, 600, &picture(700, 600, |_, _| colour)).unwrap();
        assert_eq!(side, OWN_SIDE);
        for px in rgba.as_chunks::<4>().0 {
            assert_eq!(*px, colour);
        }
    }

    #[test]
    fn a_wrong_length_or_empty_picture_is_none() {
        assert_eq!(square_rgba(0, 4, &[]), None);
        assert_eq!(square_rgba(4, 0, &[]), None);
        assert_eq!(square_rgba(2, 2, &[0; 15]), None);
        assert_eq!(square_rgba(2, 2, &[0; 17]), None);
        assert_eq!(square_rgba(u32::MAX, u32::MAX, &[0; 16]), None);
        assert!(square_rgba(2, 2, &[0; 16]).is_some());
    }

    proptest! {
        // Few cases of pictures just past 512 a side: each case reduces up
        // to a third of a million pixels in a debug build.
        #![proptest_config(ProptestConfig::with_cases(8))]

        /// A uniform picture of any colour and any alpha above 0 comes back
        /// exactly when reduced: 8-bit premultiplied steps would lose the
        /// colour at low alpha.
        #[test]
        fn a_uniform_picture_comes_back_exactly(
            width in 513_u32..600, height in 513_u32..600,
            r: u8, g: u8, b: u8, a in 1_u8..=255,
        ) {
            let (side, rgba) = square_rgba(width, height, &picture(width, height, |_, _| [r, g, b, a])).unwrap();
            prop_assert!(rgba.as_chunks::<4>().0.iter().all(|px| *px == [r, g, b, a]));
            prop_assert_eq!(rgba.len(), 4 * (side * side) as usize);
        }

        /// The output is a square of the shorter side, at most 512; an
        /// opaque uniform picture stays uniform. Most cases reduce (the
        /// shorter side above 512 in about three of four); the rest are
        /// cropped only.
        #[test]
        fn the_output_is_a_square_of_the_shorter_side_at_most_512(
            width in 513_u32..700, height in 450_u32..700,
        ) {
            let input = picture(width, height, |_, _| [0x12, 0x34, 0x56, 0xFF]);
            let (side, rgba) = square_rgba(width, height, &input).unwrap();
            prop_assert_eq!(side, width.min(height).min(OWN_SIDE));
            prop_assert_eq!(rgba.len(), 4 * (side * side) as usize);
            prop_assert!(rgba.as_chunks::<4>().0.iter().all(|px| *px == [0x12, 0x34, 0x56, 0xFF]));
        }
    }

    proptest! {
        // Every case is a picture past 512 a side with alpha per pixel.
        #![proptest_config(ProptestConfig::with_cases(3))]

        /// White under any alpha per pixel stays white wherever anything is
        /// left: colour is a weighted mean, never above 255 nor wrapped.
        #[test]
        fn white_stays_white_under_any_alpha(
            side in 513_u32..560,
            seed: u32,
        ) {
            let alpha = |x: u32, y: u32| (x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ seed).to_be_bytes()[0];
            let input = picture(side, side, |x, y| [0xFF, 0xFF, 0xFF, alpha(x, y)]);
            let (_, rgba) = square_rgba(side, side, &input).unwrap();
            for px in rgba.as_chunks::<4>().0 {
                if px[3] > 0 {
                    prop_assert_eq!(&px[..3], &[0xFF, 0xFF, 0xFF][..]);
                }
            }
        }
    }
}
