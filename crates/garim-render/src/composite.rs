// SPDX-License-Identifier: GPL-3.0-or-later
//! The background effect's composite (ADR-0028): the person over a
//! background by the frame's person matte, drawn before any face cover.
//!
//! The matte, 256 x 144 or 256 x 256 weights ([`MATTE_SIZES`], one per
//! segmentation model) from 0 (background) to 255 (person), is scaled to
//! the frame bilinearly as the inverse of the segmenter's input mapping
//! (`garim_vision::segmenter_input_for` samples model pixel `i` at frame
//! `x = i W / w`, so frame pixel `x` reads the matte at `u = x w / W`, and
//! rows likewise with the matte's height), in fixed point with weights in
//! 256ths, rows first and
//! then columns. Each channel is then blended with the exact rounded
//! division by 255 (`t = f a + b (255 - a) + 128; (t + (t >> 8)) >> 8`,
//! Skia's `SkDiv255Round`), which is exact at both ends: a pixel whose
//! weight is 0 takes the background's value and no camera value, one whose
//! weight is 255 the person's. Alpha is written 0xFF.
//!
//! Without a matte only the background is drawn (ADR-0028, item 4):
//! the whole frame strongly blurred, or the picture alone.
//!
//! Every buffer is made by [`Composite::new`]; drawing allocates nothing.
//! The matte's weights are read here and never logged or kept.

use garim_core::{Frame, FrameBuffer, FrameMut, FrameSize, Matte, PixelFormat, StageError};

use crate::blur::StrongBlur;
use crate::frame_cover::RETRY;

/// The width, in weights, of the landscape segmentation model's matte
/// (ADR-0028). `garim-app` asserts at compile time that it equals
/// `garim_vision::SEGMENT_WIDTH`, which this crate cannot depend on.
pub const MATTE_WIDTH: usize = 256;
/// The height, in weights, of the landscape segmentation model's matte
/// (ADR-0028). `garim-app` asserts at compile time that it equals
/// `garim_vision::SEGMENT_HEIGHT`, which this crate cannot depend on.
pub const MATTE_HEIGHT: usize = 144;
/// Every matte size the compositor takes, as (width, height): the landscape
/// model's and the multiclass model's (ADR-0028, amendment of 2026-12-14).
/// Both are 256 wide, so one column table serves both. A matte of any other
/// size is refused (`Err`, the neutral frame; see `checked`).
pub const MATTE_SIZES: [(usize, usize); 2] = [(MATTE_WIDTH, MATTE_HEIGHT), (256, 256)];

/// The one width of [`MATTE_SIZES`].
const SIZES_WIDTH: usize = MATTE_SIZES[0].0;
const _: () = assert!(
    MATTE_SIZES[1].0 == SIZES_WIDTH,
    "one column table serves every matte size"
);

/// Where one frame position reads the matte along one axis: the matte
/// position at or before it and the weight of the next, in 256ths.
#[derive(Clone, Copy, Debug)]
struct Tap {
    low: u16,
    weight: u8,
}

/// What is drawn behind the person. No `Debug`: it would print the
/// picture's bytes.
#[derive(Clone, Copy)]
pub(crate) enum Backdrop<'a> {
    /// The camera picture strongly blurred.
    Blur,
    /// A picture of the frame's size, tightly packed BGRA, alpha 0xFF.
    Picture(&'a [u8]),
    /// One colour, as an opaque BGRA pixel.
    Solid([u8; 4]),
}

/// What is drawn over the backdrop where the matte says person.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Person {
    /// The camera picture.
    Camera,
    /// The camera picture strongly blurred (`FaceNotFound(StrongBlur)`).
    Blurred,
}

/// The composite's buffers, for one frame size.
pub(crate) struct Composite {
    /// The composite of a frame whose face covers are drawn over it.
    scratch: FrameBuffer,
    mixer: Mixer,
}

/// Everything but the scratch picture, so a draw can write into it.
struct Mixer {
    /// The camera picture strongly blurred.
    blurred: FrameBuffer,
    /// The matte column of every frame column (every size is one width).
    columns: Box<[Tap]>,
    /// The matte row of every frame row, one table per size of
    /// [`MATTE_SIZES`], in its order.
    rows: [Box<[Tap]>; 2],
    /// Two matte rows blended for one frame row.
    matte_row: Box<[u8]>,
    /// The weight of every pixel of one frame row.
    alpha_row: Box<[u8]>,
    /// One frame row of the solid backdrop.
    solid_row: Box<[u8]>,
}

/// `matte` as given, after checking its size against the column and row
/// tables. A matte of a size not in [`MATTE_SIZES`] is a fault of the code
/// that handed it over, not of the model: `Err` (stage `Render`, `Retry`:
/// the neutral frame). `None` (no matte for this frame) stays `None`.
pub(crate) fn checked(matte: Option<&Matte>) -> Result<Option<&Matte>, StageError> {
    match matte {
        Some(m) if size_index(m).is_none() => Err(RETRY),
        _ => Ok(matte),
    }
}

/// Which of [`MATTE_SIZES`] `matte` has, if any.
fn size_index(matte: &Matte) -> Option<usize> {
    let size = (matte.width(), matte.height());
    MATTE_SIZES.iter().position(|&s| s == size)
}

impl Composite {
    /// The buffers for frames of `size`: two frame-sized pictures and a
    /// few rows. `None` when a size overflows.
    pub(crate) fn new(size: FrameSize) -> Option<Composite> {
        let width = usize::try_from(size.width()).ok()?;
        let height = usize::try_from(size.height()).ok()?;
        let mixer = Mixer {
            blurred: FrameBuffer::new(PixelFormat::Bgra8, size).ok()?,
            columns: taps(width, SIZES_WIDTH),
            rows: MATTE_SIZES.map(|(_, rows)| taps(height, rows)),
            matte_row: vec![0; SIZES_WIDTH].into_boxed_slice(),
            alpha_row: vec![0; width].into_boxed_slice(),
            solid_row: vec![0; width.checked_mul(4)?].into_boxed_slice(),
        };
        Some(Composite {
            scratch: FrameBuffer::new(PixelFormat::Bgra8, size).ok()?,
            mixer,
        })
    }

    /// Draws the composite of `frame` into the scratch picture and returns
    /// it, carrying `frame`'s stamp over composited pixels, as the source
    /// the face covers sample (ADR-0028, item 6). `Err` as
    /// [`Composite::draw`].
    pub(crate) fn source(
        &mut self,
        (person, backdrop): (Person, Backdrop<'_>),
        frame: &Frame<'_>,
        matte: Option<&Matte>,
        blur: &mut StrongBlur,
    ) -> Result<Frame<'_>, StageError> {
        let mut scratch = self.scratch.frame_mut();
        self.mixer
            .draw((person, backdrop), frame, matte, blur, &mut scratch)?;
        Ok(self
            .scratch
            .frame(frame.generation(), frame.sequence(), frame.time()))
    }

    /// Writes every pixel of `out`: `person` over `backdrop` by `matte`,
    /// or `backdrop` alone when there is no matte. `Err` (stage `Render`,
    /// `Retry`) when the matte is not of the model's size, or a row of
    /// `frame`, `out` or the picture does not have the cover's width.
    pub(crate) fn draw(
        &mut self,
        layers: (Person, Backdrop<'_>),
        frame: &Frame<'_>,
        matte: Option<&Matte>,
        blur: &mut StrongBlur,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        self.mixer.draw(layers, frame, matte, blur, out)
    }
}

impl Mixer {
    /// As [`Composite::draw`].
    fn draw(
        &mut self,
        (person, backdrop): (Person, Backdrop<'_>),
        frame: &Frame<'_>,
        matte: Option<&Matte>,
        blur: &mut StrongBlur,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        let Some(matte) = checked(matte)? else {
            return self.draw_backdrop(backdrop, frame, blur, out);
        };
        if person == Person::Blurred || matches!(backdrop, Backdrop::Blur) {
            blur.draw(frame, &mut self.blurred.frame_mut())?;
        }
        if let Backdrop::Solid(pixel) = backdrop {
            for px in self.solid_row.as_chunks_mut::<4>().0 {
                *px = pixel;
            }
        }
        for y in 0..out.size().height() {
            self.blend_row(y, (person, backdrop), frame, matte, out)?;
        }
        Ok(())
    }

    /// The backdrop alone over every pixel of `out`.
    fn draw_backdrop(
        &mut self,
        backdrop: Backdrop<'_>,
        frame: &Frame<'_>,
        blur: &mut StrongBlur,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        match backdrop {
            Backdrop::Blur => blur.draw(frame, out),
            Backdrop::Picture(pixels) => {
                for y in 0..out.size().height() {
                    let to = out.row_mut(y).ok_or(RETRY)?;
                    let from = picture_row(pixels, y, to.len())?;
                    copy_opaque(from, to);
                }
                Ok(())
            }
            Backdrop::Solid(pixel) => {
                for y in 0..out.size().height() {
                    for px in out.row_mut(y).ok_or(RETRY)?.as_chunks_mut::<4>().0 {
                        *px = pixel;
                    }
                }
                Ok(())
            }
        }
    }

    /// Row `y` of `out`: the weights of the row, then the blend.
    fn blend_row(
        &mut self,
        y: u32,
        (person, backdrop): (Person, Backdrop<'_>),
        frame: &Frame<'_>,
        matte: &Matte,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        let rows = self
            .rows
            .get(size_index(matte).ok_or(RETRY)?)
            .ok_or(RETRY)?;
        let row = *rows.get(y as usize).ok_or(RETRY)?;
        weights_of_row(
            (matte.alpha(), matte.width(), matte.height()),
            row,
            &self.columns,
            &mut self.matte_row,
            &mut self.alpha_row,
        )?;
        let blurred = self
            .blurred
            .frame(frame.generation(), frame.sequence(), frame.time());
        let fg = match person {
            Person::Camera => frame.row(y),
            Person::Blurred => blurred.row(y),
        }
        .ok_or(RETRY)?;
        let to = out.row_mut(y).ok_or(RETRY)?;
        let alpha = &self.alpha_row[..];
        if fg.len() != to.len() || to.len() != 4 * alpha.len() {
            return Err(RETRY);
        }
        let bg = match backdrop {
            Backdrop::Blur => blurred.row(y).ok_or(RETRY)?,
            Backdrop::Picture(pixels) => picture_row(pixels, y, to.len())?,
            Backdrop::Solid(_) => &self.solid_row[..],
        };
        if bg.len() != to.len() {
            return Err(RETRY);
        }
        blend_pixels(fg, bg, alpha, to);
        Ok(())
    }
}

/// Row `y` of a tightly packed picture whose rows are `len` bytes.
fn picture_row(pixels: &[u8], y: u32, len: usize) -> Result<&[u8], StageError> {
    let start = (y as usize).checked_mul(len).ok_or(RETRY)?;
    let end = start.checked_add(len).ok_or(RETRY)?;
    pixels.get(start..end).ok_or(RETRY)
}

/// The tap of every one of `frame` positions into `matte` positions: the
/// position `p matte / frame`, its whole part and its fraction in 256ths.
/// The fixed-point weights round down (so below 256); the composite's two
/// ends (weight 0 and 255) are exact by the blend's formula, not by these
/// weights.
fn taps(frame: usize, matte: usize) -> Box<[Tap]> {
    (0..frame)
        .map(|p| {
            let at = p * matte;
            Tap {
                low: (at / frame) as u16,
                weight: ((at % frame) * 256 / frame) as u8,
            }
        })
        .collect()
}

/// `a` towards `b` by `weight` 256ths, rounded to nearest; exact when
/// `a == b`.
#[inline]
fn lerp(a: u8, b: u8, weight: u8) -> u8 {
    let w = u32::from(weight);
    ((u32::from(a) * (256 - w) + u32::from(b) * w + 128) >> 8) as u8
}

/// The weights of one frame row: the two matte rows around it blended
/// into `matte_row`, then each frame column read from that. `alpha` is a
/// matte's weights, `width` by `height`. `Retry` when `alpha` lacks a row
/// the tap reads.
fn weights_of_row(
    (alpha, width, height): (&[u8], usize, usize),
    row: Tap,
    columns: &[Tap],
    matte_row: &mut [u8],
    out: &mut [u8],
) -> Result<(), StageError> {
    let low = usize::from(row.low);
    let high = (low + 1).min(height.saturating_sub(1));
    // `max(1)`: `chunks_exact` panics on 0; no matte has a zero side.
    let row_at = |r: usize| alpha.chunks_exact(width.max(1)).nth(r).ok_or(RETRY);
    let (upper, lower) = (row_at(low)?, row_at(high)?);
    for ((m, a), b) in matte_row.iter_mut().zip(upper).zip(lower) {
        *m = lerp(*a, *b, row.weight);
    }
    for (o, column) in out.iter_mut().zip(columns) {
        let low = usize::from(column.low);
        let high = (low + 1).min(width.saturating_sub(1));
        *o = lerp(matte_row[low], matte_row[high], column.weight);
    }
    Ok(())
}

/// `f` over `b` by `a` 255ths, rounded to nearest: exactly `b` at 0 and
/// exactly `f` at 255.
#[inline]
fn blend(f: u8, b: u8, a: u8) -> u8 {
    let a = u32::from(a);
    let t = u32::from(f) * a + u32::from(b) * (255 - a) + 128;
    ((t + (t >> 8)) >> 8) as u8
}

#[inline]
fn blend_pixel(f: &[u8; 4], b: &[u8; 4], a: u8) -> [u8; 4] {
    [
        blend(f[0], b[0], a),
        blend(f[1], b[1], a),
        blend(f[2], b[2], a),
        0xFF,
    ]
}

/// Every pixel of `to` blended: one branch-free loop over the row, the
/// simplest of the ways measured and within the noise of the fastest
/// (ADR-0028, item 7; `BUDGETS.md`, `composite/*`).
fn blend_pixels(fg: &[u8], bg: &[u8], alpha: &[u8], to: &mut [u8]) {
    let pixels = to.as_chunks_mut::<4>().0.iter_mut();
    let sources = fg.as_chunks::<4>().0.iter().zip(bg.as_chunks::<4>().0);
    for ((o, (f, b)), a) in pixels.zip(sources).zip(alpha) {
        *o = blend_pixel(f, b, *a);
    }
}

/// `from` copied into `to`, alpha set to 0xFF.
fn copy_opaque(from: &[u8], to: &mut [u8]) {
    to.copy_from_slice(from);
    for px in to.as_chunks_mut::<4>().0 {
        px[3] = 0xFF;
    }
}

/// MEASUREMENT ONLY (branch `measure/matte-temporal`, never merged): the
/// weights `alpha` of a matte `width` by `height` scaled to `plane`, a
/// frame-size alpha plane `frame_width` by `frame_height`, row by row with
/// the compositor's own taps and row weights. It makes its tables and a
/// row, so it allocates: not for the per-frame path. `None` when a side is
/// zero or a length does not fit its sizes.
#[doc(hidden)]
pub fn scale_matte_to_plane(
    (alpha, width, height): (&[u8], usize, usize),
    (frame_width, frame_height): (usize, usize),
    plane: &mut [u8],
) -> Option<()> {
    if width == 0 || height == 0 || frame_width == 0 || frame_height == 0 {
        return None;
    }
    if alpha.len() != width.checked_mul(height)?
        || plane.len() != frame_width.checked_mul(frame_height)?
    {
        return None;
    }
    let columns = taps(frame_width, width);
    let rows = taps(frame_height, height);
    let mut matte_row = vec![0; width];
    for (row, out) in rows.iter().zip(plane.chunks_exact_mut(frame_width)) {
        weights_of_row((alpha, width, height), *row, &columns, &mut matte_row, out).ok()?;
    }
    Some(())
}

/// MEASUREMENT ONLY (branch `measure/matte-temporal`, never merged): every
/// pixel of `out` is `frame` over `background` by `alpha_plane`, with the
/// compositor's own blend. `frame`, `background` and `out` are BGRA of one
/// length, four bytes per weight of `alpha_plane`; `None` otherwise.
#[doc(hidden)]
pub fn blend_by_alpha(
    frame: &[u8],
    background: &[u8],
    alpha_plane: &[u8],
    out: &mut [u8],
) -> Option<()> {
    let length = alpha_plane.len().checked_mul(4)?;
    if frame.len() != length || background.len() != length || out.len() != length {
        return None;
    }
    blend_pixels(frame, background, alpha_plane, out);
    Some(())
}

// MEASURING BRANCH, never merged.
/// MEASUREMENT ONLY: writes over every pixel of `out` the strong blur of
/// `frame` that the compositor draws behind the person for `Backdrop::Blur`.
/// It makes the blur's scratch on every call, so it allocates: not for the
/// per-frame path. `None` when either frame is not BGRA, their sizes differ,
/// or the blur fails.
#[doc(hidden)]
pub fn strong_blur(frame: &Frame<'_>, out: &mut FrameMut<'_>) -> Option<()> {
    if frame.format() != PixelFormat::Bgra8
        || out.format() != PixelFormat::Bgra8
        || frame.size() != out.size()
    {
        return None;
    }
    let width = usize::try_from(frame.size().width()).ok()?;
    let height = usize::try_from(frame.size().height()).ok()?;
    StrongBlur::new(width, height)?.draw(frame, out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        /// Weight 0 gives the background's value, 255 the person's.
        #[test]
        fn composite_endpoints_are_exact(f in any::<u8>(), b in any::<u8>()) {
            prop_assert_eq!(blend(f, b, 0), b);
            prop_assert_eq!(blend(f, b, 255), f);
        }

        /// Every blend lies between its two sources, and equals the exact
        /// `(f a + b (255 - a)) / 255` rounded to nearest.
        #[test]
        fn composite_lies_between_its_sources(f in any::<u8>(), b in any::<u8>(), a in any::<u8>()) {
            let value = blend(f, b, a);
            prop_assert!(f.min(b) <= value && value <= f.max(b));
            let exact = f64::from(f) * f64::from(a) + f64::from(b) * f64::from(255 - a);
            prop_assert_eq!(f64::from(value), (exact / 255.0).round());
        }
    }

    /// The taps follow the segmenter's mapping: frame position `p` reads
    /// the matte at `p matte / frame`, the last within the matte.
    #[test]
    fn the_taps_invert_the_segmenter_mapping() {
        let columns = taps(1280, MATTE_WIDTH);
        assert_eq!((columns[0].low, columns[0].weight), (0, 0));
        assert_eq!((columns[5].low, columns[5].weight), (1, 0));
        assert_eq!((columns[7].low, columns[7].weight), (1, 102));
        assert_eq!(columns[1279].low, 255);
        let rows = taps(720, MATTE_HEIGHT);
        assert_eq!((rows[5].low, rows[5].weight), (1, 0));
        assert_eq!(rows[719].low, 143);
    }

    /// Both sizes' row taps follow the segmenter's mapping: frame row `y`
    /// reads matte row `y h / H`, the last within the matte.
    #[test]
    fn the_taps_invert_the_mapping_for_both_sizes() {
        let [(_, landscape), (_, square)] = MATTE_SIZES;
        let landscape = taps(720, landscape);
        assert_eq!((landscape[5].low, landscape[5].weight), (1, 0));
        assert_eq!(landscape[719].low, 143);
        // 720 rows onto 256: y = 45 reads row 16; y = 46 reads 16 and
        // 256/720 of a row more, 91 in 256ths rounded down.
        let square = taps(720, square);
        assert_eq!((square[45].low, square[45].weight), (16, 0));
        assert_eq!((square[46].low, square[46].weight), (16, 91));
        assert_eq!(square[719].low, 255);
    }

    /// Only the two models' sizes are taken; any other is the fault of the
    /// code that handed it over (`Err`, the neutral frame).
    #[test]
    fn a_matte_of_a_third_size_is_an_err() {
        for (width, height) in MATTE_SIZES {
            let matte = Matte::new(width, height).unwrap();
            assert!(checked(Some(&matte)).is_ok(), "{width} x {height}");
        }
        for (width, height) in [(128, 72), (144, 256), (256, 255), (256, 257), (255, 256)] {
            let matte = Matte::new(width, height).unwrap();
            assert!(checked(Some(&matte)).is_err(), "{width} x {height}");
        }
        assert!(matches!(checked(None), Ok(None)));
    }

    /// `f` and `b` of a camera pixel and a solid backdrop, blended by a
    /// matte of either size with every weight `a`: every output pixel.
    fn flat_composite(size: (usize, usize), (f, b, a): (u8, u8, u8)) -> Vec<[u8; 4]> {
        use garim_core::CaptureTime;
        use garim_core::test_support::fixed_generation;
        let frame_size = FrameSize::new(32, 18).unwrap();
        let mut camera = FrameBuffer::new(PixelFormat::Bgra8, frame_size).unwrap();
        let mut out = FrameBuffer::new(PixelFormat::Bgra8, frame_size).unwrap();
        for y in 0..18 {
            camera.frame_mut().row_mut(y).unwrap().fill(f);
        }
        let mut matte = Matte::new(size.0, size.1).unwrap();
        matte.alpha_mut().fill(a);
        let mut composite = Composite::new(frame_size).unwrap();
        let mut blur = StrongBlur::new(32, 18).unwrap();
        let time = CaptureTime::from_duration(std::time::Duration::ZERO);
        let frame = camera.frame(fixed_generation(1), 0, time);
        let layers = (Person::Camera, Backdrop::Solid([b, b, b, 0xFF]));
        let mut view = out.frame_mut();
        composite
            .draw(layers, &frame, Some(&matte), &mut blur, &mut view)
            .unwrap();
        (0..18)
            .flat_map(|y| {
                out.frame_mut()
                    .row_mut(y)
                    .unwrap()
                    .as_chunks::<4>()
                    .0
                    .to_vec()
            })
            .collect()
    }

    proptest! {
        /// A flat matte of either size gives every pixel the one blend:
        /// the row and column reads take the matte's own height and width.
        #[test]
        fn a_flat_matte_of_either_size_composites_every_pixel_alike(
            f in any::<u8>(), b in any::<u8>(), a in any::<u8>(), size in 0..MATTE_SIZES.len(),
        ) {
            let v = blend(f, b, a);
            let pixels = flat_composite(MATTE_SIZES[size], (f, b, a));
            prop_assert!(pixels.iter().all(|&p| p == [v, v, v, 0xFF]));
        }
    }
}
