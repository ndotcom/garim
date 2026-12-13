// SPDX-License-Identifier: GPL-3.0-or-later
//! The background effect's composite (ADR-0028): the person over a
//! background by the frame's person matte, drawn before any face cover.
//!
//! The matte, three f32 planes of 256 x 144 (the guided filter's `slope`
//! and `offset`, and the `plain` weights; `guided.rs`), is scaled to the
//! frame bilinearly as the inverse of the segmenter's input mapping
//! (`garim_vision::segmenter_input` samples model pixel `i` at frame
//! `x = i W / 256`, so frame pixel `x` reads the matte at `u = x 256 / W`),
//! with tap weights in 256ths, rows first and then columns. One mapping
//! from the model's input to the output keeps the planes registered with
//! the picture they were solved against. Under [`Person::Camera`] a
//! pixel's weight is `q = slope * Y + offset` with `Y` the grey of that
//! camera pixel (He and Sun's fast guided filter, its full-resolution
//! half), so the matte's edge follows the picture's edges nearby; under
//! [`Person::Blurred`] it is the `plain` weight and no picture is read,
//! so a blurred person's outline does not follow the sharp picture. `q`
//! goes through one table, `smoothstep(0.25, 0.75)` rounded to 0..=255
//! (centred on 0.5, so a flat picture keeps the edge; it shortens the
//! filter's spread past the edge). Each channel is then blended with the
//! exact rounded division by 255 (`t = f a + b (255 - a) + 128;
//! (t + (t >> 8)) >> 8`, Skia's `SkDiv255Round`), which is exact at both
//! ends: a pixel whose weight is 0 takes the background's value and no
//! camera value, one whose weight is 255 the person's. A NaN weight is
//! background. Alpha is written 0xFF.
//!
//! Without a matte only the background is drawn (ADR-0028, item 4):
//! the whole frame strongly blurred, or the picture alone.
//!
//! Every buffer is made by [`Composite::new`]; drawing allocates nothing.
//! The matte's planes are read here and never logged or kept; the rows of
//! them scaled for one frame row are overwritten by the next.

use garim_core::{Frame, FrameBuffer, FrameMut, FrameSize, Matte, PixelFormat, StageError};

use crate::blur::StrongBlur;
use crate::frame_cover::RETRY;
use crate::guided::{EDGE_HIGH, EDGE_LOW};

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
    /// Two rows of the matte's `slope` blended for one frame row.
    slope_row: Box<[f32; MATTE_WIDTH]>,
    /// The same of `offset`.
    offset_row: Box<[f32; MATTE_WIDTH]>,
    /// The same of `plain`.
    plain_row: Box<[f32; MATTE_WIDTH]>,
    /// The edge curve: weight `q` in 255ths to the blend's weight.
    curve: [u8; 256],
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
            slope_row: Box::new([0.0; MATTE_WIDTH]),
            offset_row: Box::new([0.0; MATTE_WIDTH]),
            plain_row: Box::new([0.0; MATTE_WIDTH]),
            curve: edge_curve(),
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
        let drawn = (0..out.size().height())
            .try_for_each(|y| self.blend_row(y, (person, backdrop), frame, matte, out));
        self.clear_rows();
        drawn
    }

    /// Zeroes the rows of the matte's planes scaled for the last frame row,
    /// so the compositor keeps nothing derived from a picture between
    /// frames.
    fn clear_rows(&mut self) {
        self.slope_row.fill(0.0);
        self.offset_row.fill(0.0);
        self.plain_row.fill(0.0);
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
        let camera = frame.row(y).ok_or(RETRY)?;
        self.fill_weights(y, person, camera, matte)?;
        let blurred = self
            .blurred
            .frame(frame.generation(), frame.sequence(), frame.time());
        let fg = match person {
            Person::Camera => camera,
            Person::Blurred => blurred.row(y).ok_or(RETRY)?,
        };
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

    /// The weights of row `y` into `alpha_row`: the matte's planes scaled
    /// to the row, then per pixel `slope * Y + offset` with the grey of the
    /// `camera` row's pixel under [`Person::Camera`], or `plain` (no
    /// picture read) under [`Person::Blurred`], through the edge curve.
    /// `Retry` when the row or the matte lacks what the taps read.
    fn fill_weights(
        &mut self,
        y: u32,
        person: Person,
        camera: &[u8],
        matte: &Matte,
    ) -> Result<(), StageError> {
        let row = *self.rows.get(y as usize).ok_or(RETRY)?;
        if camera.len() != 4 * self.alpha_row.len() {
            return Err(RETRY);
        }
        let pixels = camera.as_chunks::<4>().0;
        let columns = self.columns.iter().zip(pixels);
        let weights = self.alpha_row.iter_mut().zip(columns);
        match person {
            Person::Camera => {
                scale_rows(matte.slope(), row, &mut self.slope_row)?;
                scale_rows(matte.offset(), row, &mut self.offset_row)?;
                for (o, (column, px)) in weights {
                    let a = column.read(&self.slope_row);
                    let b = column.read(&self.offset_row);
                    let grey = f32::from(grey_of_pixel(px)) / 255.0;
                    *o = self.curve[index(a * grey + b)];
                }
            }
            Person::Blurred => {
                scale_rows(matte.plain(), row, &mut self.plain_row)?;
                for (o, (column, _)) in weights {
                    *o = self.curve[index(column.read(&self.plain_row))];
                }
            }
        }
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

impl Tap {
    /// The tap's fraction of the way to the next position.
    fn fraction(self) -> f32 {
        f32::from(self.weight) / 256.0
    }

    /// `row` (one matte row) read at this column: the value at the tap's
    /// position towards the next; the last position stands for the one
    /// past it.
    #[inline]
    fn read(self, row: &[f32; MATTE_WIDTH]) -> f32 {
        let low = usize::from(self.low).min(MATTE_WIDTH - 1);
        let high = (low + 1).min(MATTE_WIDTH - 1);
        let (x0, x1) = (row[low], row[high]);
        x0 + (x1 - x0) * self.fraction()
    }
}

/// The two rows of `plane` around the frame row of `row` blended into
/// `out`. `Retry` when `plane` lacks a row the tap reads.
fn scale_rows(plane: &[f32], row: Tap, out: &mut [f32; MATTE_WIDTH]) -> Result<(), StageError> {
    let low = usize::from(row.low);
    let high = (low + 1).min(MATTE_HEIGHT - 1);
    let rows = plane.as_chunks::<MATTE_WIDTH>().0;
    let upper = rows.get(low).ok_or(RETRY)?;
    let lower = rows.get(high).ok_or(RETRY)?;
    let t = row.fraction();
    for ((o, x0), x1) in out.iter_mut().zip(upper).zip(lower) {
        *o = x0 + (x1 - x0) * t;
    }
    Ok(())
}

/// The grey of a BGRA pixel in 0..=255: BT.601's weights in 256ths
/// (77 R + 150 G + 29 B, rounded), the weights the matte thread's guide
/// uses in f32 (`guided::grey`).
#[inline]
pub(crate) fn grey_of_pixel(px: &[u8; 4]) -> u8 {
    let sum = 77 * u32::from(px[2]) + 150 * u32::from(px[1]) + 29 * u32::from(px[0]) + 128;
    (sum >> 8) as u8
}

/// The edge curve's entry for weight `q`: `q` clamped to 0..=1 in 255ths,
/// rounded; a NaN compares false and is background (0). At most 255.
#[inline]
fn index(q: f32) -> usize {
    if q > 0.0 {
        (q.min(1.0) * 255.0 + 0.5) as usize
    } else {
        0
    }
}

/// `round(255 * smoothstep(EDGE_LOW, EDGE_HIGH, i / 255))` for every `i`:
/// 0 up to a weight of 0.25, 255 from 0.75, 128 at the edge's 0.5.
fn edge_curve() -> [u8; 256] {
    let mut table = [0; 256];
    for (i, entry) in table.iter_mut().enumerate() {
        let t = ((i as f32 / 255.0 - EDGE_LOW) / (EDGE_HIGH - EDGE_LOW)).clamp(0.0, 1.0);
        *entry = (255.0 * t * t * (3.0 - 2.0 * t)).round() as u8;
    }
    table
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
    use crate::guided::{GuideScratch, coefficients};

    /// The weights `curve(q)` a step through the whole chain gives at 720p
    /// (and other sizes): the edge's figures are He and Sun's filter at
    /// r = 3 measured in step 0c of the matte trial (a Python chain whose
    /// grey is OpenCV's, which differs from this code's integer grey by
    /// rounding; the guide levels 0.8 and 0.2 are exact in both).
    mod chain {
        use super::*;

        /// The grey byte of a frame column: `level(x)` in 0..=1, as 8 bits.
        pub(super) fn byte(level: f32) -> u8 {
            (level * 255.0).round() as u8
        }

        /// A matte solved from weights `p(i)` per matte column and the model
        /// input sampled from a frame of `width` columns whose grey is
        /// `guide(x)`: model pixel `i` reads frame column `i width / 256`,
        /// as `garim_vision::segmenter_input` does, every row alike.
        pub(super) fn matte(
            width: usize,
            guide: &dyn Fn(usize) -> f32,
            p: &dyn Fn(usize) -> f32,
        ) -> Matte {
            let len = MATTE_WIDTH * MATTE_HEIGHT;
            let mut rgb = vec![0.0; 3 * len];
            let mut weights = vec![0.0; len];
            for (k, (px, w)) in rgb.chunks_mut(3).zip(&mut weights).enumerate() {
                let i = k % MATTE_WIDTH;
                let grey = f32::from(byte(guide(i * width / MATTE_WIDTH))) / 255.0;
                px.fill(grey);
                *w = p(i);
            }
            let mut scratch = GuideScratch::new(MATTE_WIDTH, MATTE_HEIGHT).unwrap();
            let mut matte = Matte::new(MATTE_WIDTH, MATTE_HEIGHT).unwrap();
            let (slope, offset, plain) = matte.planes_mut();
            let (w, h) = (MATTE_WIDTH, MATTE_HEIGHT);
            assert!(coefficients(
                &mut scratch,
                w,
                h,
                &rgb,
                &weights,
                slope,
                offset,
                plain
            ));
            matte
        }

        /// One camera row of grey `guide(x)`, BGRA.
        pub(super) fn row(width: usize, guide: &dyn Fn(usize) -> f32) -> Vec<u8> {
            (0..width)
                .flat_map(|x| {
                    let v = byte(guide(x));
                    [v, v, v, 0xFF]
                })
                .collect()
        }

        /// The blend's weights of row `y` of a `width` x `height` frame.
        pub(super) fn weights(
            (width, height): (usize, usize),
            y: u32,
            person: Person,
            camera: &[u8],
            matte: &Matte,
        ) -> Vec<u8> {
            let size = FrameSize::new(width as u32, height as u32).unwrap();
            let mut composite = Composite::new(size).unwrap();
            composite
                .mixer
                .fill_weights(y, person, camera, matte)
                .unwrap();
            composite.mixer.alpha_row.to_vec()
        }

        /// Where the weights (person on the left) cross 127.5, located by
        /// linear interpolation between the two pixels on either side of
        /// the first fall through it.
        pub(super) fn crossing(weights: &[u8]) -> f64 {
            let half = 127.5;
            let at = weights
                .windows(2)
                .position(|w| f64::from(w[0]) >= half && f64::from(w[1]) < half)
                .unwrap();
            let (a, b) = (f64::from(weights[at]), f64::from(weights[at + 1]));
            at as f64 + (a - half) / (a - b)
        }
    }

    /// The raw matte's 0.5 crossing at 1280 columns, for a step 1 / 0 at
    /// matte column 128: column 637 reads `u = 127.4` (1 - 102/256 =
    /// 0.6016), column 638 `u = 127.6` (0.4023), so 637 + 0.1016 / 0.1992.
    const RAW_CROSSING_720P: f64 = 637.51;

    /// The weights step of the trial: 1 left of matte column 128, then
    /// `background`.
    fn step_at_128(background: f32) -> impl Fn(usize) -> f32 {
        move |i| if i < 128 { 1.0 } else { background }
    }

    /// A grey step 0.8 / 0.2 between frame columns `637 + d` and `638 + d`
    /// (at 637.5 + d, the trial's), or a flat 0.5.
    fn guide_step(d: Option<i32>) -> impl Fn(usize) -> f32 {
        move |x| match d {
            None => 0.5,
            Some(d) if (x as i32) <= 637 + d => 0.8,
            Some(_) => 0.2,
        }
    }

    /// The composite's weights on row 360 of 1280 x 720 through the whole
    /// chain for a guide step at `d` and the weights' background.
    fn chain_row_720p(d: Option<i32>, background: f32) -> Vec<u8> {
        let guide = guide_step(d);
        let matte = chain::matte(1280, &guide, &step_at_128(background));
        let camera = chain::row(1280, &guide);
        chain::weights((1280, 720), 360, Person::Camera, &camera, &matte)
    }

    /// A grey step 2, 6 or 12 px beside the weights' step pulls the
    /// composite's 0.5 crossing towards it by step 0c's figures for r = 3
    /// (+1.99 / -2.01, +5.74 / -5.76, +3.49 / -3.49), each within 0.3 px.
    /// The +-12 case separates r = 3 from r = 4 (6.61) and r = 2 (1.17); a
    /// flat guide (what an unguided filter sees) moves nothing.
    #[test]
    fn a_guide_edge_pulls_the_matte_edge() {
        let cases = [
            (2, 1.99),
            (-2, -2.01),
            (6, 5.74),
            (-6, -5.76),
            (12, 3.49),
            (-12, -3.49),
        ];
        for (d, expected) in cases {
            let shift = chain::crossing(&chain_row_720p(Some(d), 0.0)) - RAW_CROSSING_720P;
            eprintln!("guide edge {d:+}: shift {shift:+.3} (step 0c {expected:+.2})");
            assert!((shift - expected).abs() <= 0.3, "d {d}: {shift}");
        }
        let flat = chain::crossing(&chain_row_720p(None, 0.0)) - RAW_CROSSING_720P;
        assert!(flat.abs() <= 0.3, "flat {flat}");
    }

    /// The 0.5 crossing of a u8 fixed-point bilinear reference (the mapping
    /// `u = x * 256 / W`) on the step matte (255 / 0 at matte column 128):
    /// fixed-point taps and `(a (256 - w) + b w + 128) >> 8`.
    fn upsampler_crossing(width: usize) -> f64 {
        let weights: Vec<u8> = taps(width, MATTE_WIDTH)
            .iter()
            .map(|t| {
                let value = |i: usize| if i < 128 { 255_u32 } else { 0 };
                let low = usize::from(t.low);
                let high = (low + 1).min(MATTE_WIDTH - 1);
                let w = u32::from(t.weight);
                ((value(low) * (256 - w) + value(high) * w + 128) >> 8) as u8
            })
            .collect();
        chain::crossing(&weights)
    }

    /// The pixel convention: with a FLAT guide nothing but the planes'
    /// registration places the edge, so the composite's 0.5 crossing on a
    /// step matte equals that of a u8 fixed-point bilinear reference (the
    /// mapping `u = x * 256 / W`) within 0.5 px, at 720p and
    /// at 1080p (a 2-px misregistration fails). The step (about 637 and 956
    /// px in) is farther than 40 px from every border.
    #[test]
    fn a_flat_guide_keeps_the_upsamplers_edge() {
        for (width, height) in [(1280, 720), (1920, 1080)] {
            let flat = guide_step(None);
            let matte = chain::matte(width, &flat, &step_at_128(0.0));
            let camera = chain::row(width, &flat);
            let y = (height / 2) as u32;
            let weights = chain::weights((width, height), y, Person::Camera, &camera, &matte);
            let (ours, theirs) = (chain::crossing(&weights), upsampler_crossing(width));
            eprintln!("{width}: crossing {ours:.3}, upsampler {theirs:.3}");
            assert!(
                (ours - theirs).abs() <= 0.5,
                "{width}: {ours} against {theirs}"
            );
        }
    }

    /// How far past the raw matte's 0.5 crossing (on its background side,
    /// from column 640 where the raw matte is 0) a weight above 0.02 * 255
    /// reaches: the largest `x - 637.51`. It falls on half pixels.
    fn reach(weights: &[u8]) -> f64 {
        weights
            .iter()
            .enumerate()
            .skip(640)
            .filter(|&(_, &w)| f64::from(w) > 0.02 * 255.0)
            .map(|(x, _)| x as f64 - RAW_CROSSING_720P)
            .fold(0.0, f64::max)
    }

    /// The filter's reach is bounded at 1280 x 720 (at 1080p the figures
    /// scale by 1.5), over the guide rows step 0c measured (flat, +-2, +-6,
    /// +-12): with the weights' background exactly 0 no weight above 0.02
    /// lies farther than 12.5 px past the raw edge (measured 11.5); with
    /// the model unsure of the background (0.2, curved by the matte
    /// thread's `smoothstep(0.10, 0.50)` to 0.15625) none farther than
    /// 15.5 px (measured 14.5). The trial's figures come from a Python
    /// chain whose grey differs from this code's by rounding.
    #[test]
    fn the_reach_is_bounded() {
        for (background, bound) in [(0.0, 12.5), (0.15625, 15.5)] {
            let rows = [
                None,
                Some(-12),
                Some(-6),
                Some(-2),
                Some(2),
                Some(6),
                Some(12),
            ];
            let worst = rows
                .iter()
                .map(|&d| {
                    let r = reach(&chain_row_720p(d, background));
                    eprintln!("background {background}, guide {d:?}: reach {r:.2}");
                    r
                })
                .fold(0.0, f64::max);
            assert!(worst <= bound, "background {background}: reach {worst}");
        }
    }

    /// The `plain` plane scaled to frame row `y` and column `x` by the
    /// present taps, independently of the composite's own code.
    fn plain_at(matte: &Matte, (width, height): (usize, usize), x: usize, y: usize) -> f32 {
        let (column, row) = (taps(width, MATTE_WIDTH)[x], taps(height, MATTE_HEIGHT)[y]);
        let at = |i: usize, j: usize| matte.plain()[j * MATTE_WIDTH + i];
        let lerp = |a: f32, b: f32, t: Tap| a + (b - a) * (f32::from(t.weight) / 256.0);
        let (i0, j0) = (usize::from(column.low), usize::from(row.low));
        let (i1, j1) = (
            (i0 + 1).min(MATTE_WIDTH - 1),
            (j0 + 1).min(MATTE_HEIGHT - 1),
        );
        // Rows first, then columns, as the composite scales the planes.
        let left = lerp(at(i0, j0), at(i0, j1), row);
        let right = lerp(at(i1, j0), at(i1, j1), row);
        lerp(left, right, column)
    }

    /// Under `Person::Blurred` no picture is read: two camera rows that
    /// differ in a high-contrast fine texture across the outline give
    /// byte-identical weights, the table of the upsampled `plain`; under
    /// `Person::Camera` the same rows give different weights.
    #[test]
    fn a_blurred_person_takes_the_plain_weights() {
        let size = (1280, 720);
        let matte = chain::matte(1280, &guide_step(Some(6)), &step_at_128(0.0));
        assert!(
            matte.slope().iter().any(|s| s.abs() > 0.5),
            "a matte with a slope"
        );
        let plain = chain::row(1280, &guide_step(Some(6)));
        let texture: Vec<u8> = (0..1280_usize)
            .flat_map(|x| {
                let v = if x % 2 == 0 { 0 } else { 255 };
                [v, 255 - v, v, 0xFF]
            })
            .collect();
        let blurred = |camera: &[u8]| chain::weights(size, 361, Person::Blurred, camera, &matte);
        let (first, second) = (blurred(&plain), blurred(&texture));
        assert_eq!(first, second);
        let curve = edge_curve();
        for (x, &w) in first.iter().enumerate() {
            assert_eq!(
                w,
                curve[index(plain_at(&matte, size, x, 361))],
                "column {x}"
            );
        }
        let camera = |c: &[u8]| chain::weights(size, 361, Person::Camera, c, &matte);
        assert!(
            camera(&plain) != camera(&texture),
            "the camera person reads the picture"
        );
    }

    /// A NaN in a plane is background (weight 0) under both persons.
    #[test]
    fn a_nan_plane_is_background() {
        let size = (320, 180);
        let camera = chain::row(320, &|_| 0.5);
        let mut matte = Matte::new(MATTE_WIDTH, MATTE_HEIGHT).unwrap();
        let (slope, offset, plain) = matte.planes_mut();
        slope.fill(f32::NAN);
        offset.fill(1.0);
        plain.fill(f32::NAN);
        for person in [Person::Camera, Person::Blurred] {
            let weights = chain::weights(size, 90, person, &camera, &matte);
            assert!(weights.iter().all(|&w| w == 0), "{person:?}");
        }
        let (slope, offset, _) = matte.planes_mut();
        slope.fill(0.0);
        offset.fill(f32::NAN);
        let weights = chain::weights(size, 90, Person::Camera, &camera, &matte);
        assert!(weights.iter().all(|&w| w == 0));
    }

    /// The edge table: 0 to 0.25, 255 from 0.75, 128 at 0.5, rising.
    #[test]
    fn the_edge_curve_is_smoothstep_from_a_quarter_to_three_quarters() {
        let curve = edge_curve();
        assert!(curve[..=63].iter().all(|&v| v == 0));
        assert!(curve[192..].iter().all(|&v| v == 255));
        assert!(
            curve[127] < 128 && curve[128] >= 128,
            "the edge sits at 0.5"
        );
        assert!(curve.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(index(f32::NAN), 0);
        assert_eq!(index(-1.0), 0);
        assert_eq!(index(7.0), 255);
    }

    /// After a draw the rows of the matte's planes are zero, for the
    /// camera person and the blurred one: the compositor keeps nothing
    /// derived from a picture between frames.
    #[test]
    fn a_draw_leaves_no_scaled_row_of_the_matte() {
        use garim_core::test_support::fixed_generation;
        use garim_core::{CaptureTime, FrameBuffer};
        let (width, height) = (1280_u32, 720_u32);
        let size = FrameSize::new(width, height).unwrap();
        let guide = guide_step(Some(6));
        let mut matte = chain::matte(width as usize, &guide, &step_at_128(0.0));
        assert!(
            matte.slope().iter().any(|s| s.abs() > 0.5),
            "a matte with a slope"
        );
        let mut camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let row = chain::row(width as usize, &guide);
        for y in 0..height {
            camera.frame_mut().row_mut(y).unwrap().copy_from_slice(&row);
        }
        let frame = camera.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(Default::default()),
        );
        matte.commit(frame.stamp());
        let mut composite = Composite::new(size).unwrap();
        let mut blur = StrongBlur::new(width as usize, height as usize).unwrap();
        let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        for person in [Person::Camera, Person::Blurred] {
            let layers = (person, Backdrop::Solid([0, 0, 0, 0xFF]));
            composite
                .draw(
                    layers,
                    &frame,
                    Some(&matte),
                    &mut blur,
                    &mut out.frame_mut(),
                )
                .unwrap();
            let mixer = &composite.mixer;
            for plane in [&mixer.slope_row, &mixer.offset_row, &mixer.plain_row] {
                assert!(plane.iter().all(|&v| v == 0.0), "{person:?}");
            }
        }
    }
}
