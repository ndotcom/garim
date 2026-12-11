// SPDX-License-Identifier: GPL-3.0-or-later
//! The background effect's composite (ADR-0028): the person over a
//! background by the frame's person matte, drawn before any face cover.
//!
//! The matte, 256 x 144 weights from 0 (background) to 255 (person), is
//! scaled to the frame bilinearly as the inverse of the segmenter's input
//! mapping (`garim_vision::segmenter_input` samples model pixel `i` at
//! frame `x = i W / 256`, so frame pixel `x` reads the matte at
//! `u = x 256 / W`), in fixed point with weights in 256ths, rows first and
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

/// The width, in weights, of every matte the compositor takes (ADR-0028):
/// the segmentation model's output width. `garim-app` asserts at compile
/// time that it equals `garim_vision::SEGMENT_WIDTH`, which this crate
/// cannot depend on. A matte of another size is refused (`Err`, the neutral
/// frame; see `checked`).
pub const MATTE_WIDTH: usize = 256;
/// The height, in weights, of every matte the compositor takes (ADR-0028):
/// the segmentation model's output height. `garim-app` asserts at compile
/// time that it equals `garim_vision::SEGMENT_HEIGHT`, which this crate
/// cannot depend on. A matte of another size is refused (`Err`, the neutral
/// frame; see `checked`).
pub const MATTE_HEIGHT: usize = 144;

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
    /// The matte column of every frame column.
    columns: Box<[Tap]>,
    /// The matte row of every frame row.
    rows: Box<[Tap]>,
    /// Two matte rows blended for one frame row.
    matte_row: Box<[u8]>,
    /// The weight of every pixel of one frame row.
    alpha_row: Box<[u8]>,
    /// One frame row of the solid backdrop.
    solid_row: Box<[u8]>,
}

/// `matte` as given, after checking its size against the column and row
/// tables. A matte of another size than the model's is a fault of the code
/// that handed it over, not of the model: `Err` (stage `Render`, `Retry`:
/// the neutral frame). `None` (no matte for this frame) stays `None`.
pub(crate) fn checked(matte: Option<&Matte>) -> Result<Option<&Matte>, StageError> {
    match matte {
        Some(m) if (m.width(), m.height()) != (MATTE_WIDTH, MATTE_HEIGHT) => Err(RETRY),
        _ => Ok(matte),
    }
}

impl Composite {
    /// The buffers for frames of `size`: two frame-sized pictures and a
    /// few rows. `None` when a size overflows.
    pub(crate) fn new(size: FrameSize) -> Option<Composite> {
        let width = usize::try_from(size.width()).ok()?;
        let height = usize::try_from(size.height()).ok()?;
        let mixer = Mixer {
            blurred: FrameBuffer::new(PixelFormat::Bgra8, size).ok()?,
            columns: taps(width, MATTE_WIDTH),
            rows: taps(height, MATTE_HEIGHT),
            matte_row: vec![0; MATTE_WIDTH].into_boxed_slice(),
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
        let row = *self.rows.get(y as usize).ok_or(RETRY)?;
        weights_of_row(
            matte.alpha(),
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
/// into `matte_row`, then each frame column read from that. `Retry` when
/// `alpha` lacks a row the tap reads.
fn weights_of_row(
    alpha: &[u8],
    row: Tap,
    columns: &[Tap],
    matte_row: &mut [u8],
    out: &mut [u8],
) -> Result<(), StageError> {
    let low = usize::from(row.low);
    let high = (low + 1).min(MATTE_HEIGHT - 1);
    let rows = alpha.as_chunks::<MATTE_WIDTH>().0;
    let upper = rows.get(low).ok_or(RETRY)?;
    let lower = rows.get(high).ok_or(RETRY)?;
    for ((m, a), b) in matte_row.iter_mut().zip(upper).zip(lower) {
        *m = lerp(*a, *b, row.weight);
    }
    for (o, column) in out.iter_mut().zip(columns) {
        let low = usize::from(column.low);
        let high = (low + 1).min(MATTE_WIDTH - 1);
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
}
