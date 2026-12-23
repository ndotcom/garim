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
//! Under 흐림 with a matte the backdrop is the strong blur made without the
//! person (centre-fill): in each box pass a small texel's tap counts by how
//! much of its tile is background, by the mean of the very alpha this blend
//! uses over the tile, and the weight the taps lack goes to the centre
//! texel, so the person's colour is not smeared outward. Background
//! enclosed by the person is blurred only by its tile mean and the
//! up-scaling. A blurred person (`FaceNotFound(StrongBlur)`) takes the
//! whole strong blur.
//!
//! Without a matte only the background is drawn (ADR-0028, item 4):
//! the whole frame strongly blurred, or the picture alone.
//!
//! Every buffer is made by [`Composite::new`]; drawing allocates nothing.
//! The matte's weights are read here and never logged or kept.

use garim_core::{Frame, FrameBuffer, FrameMut, FrameSize, Matte, PixelFormat, StageError};

use crate::blur::{StrongBlur, tile_grid};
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

/// How many small texels the person is grown by (a 3 x 3 minimum of the
/// tile weights, this many times) before the blur backdrop is drawn: 0, 1
/// or 2, the value the measurement of ADR-0028's proposed centre-fill
/// amendment chooses. Each step keeps one more tile round the person out
/// of the backdrop's blur (16 px at 720p).
pub(crate) const GROW: usize = 0;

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

/// For each tile of the blur's small plane along one axis: which matte
/// indices its frame positions read and how much, by the blend's own taps.
/// Geometry of the frame and a matte size only; no matte content.
struct Spans {
    tiles: Box<[Span]>,
    /// Every tile's sums, one after another (unit 1/256).
    sums: Box<[u32]>,
}

/// One tile of [`Spans`]: the first matte index it reads, where its sums
/// begin in [`Spans::sums`], how many there are, and how many frame
/// positions the tile has. Its sums add up to `256 * positions`.
#[derive(Clone, Copy, Debug)]
struct Span {
    first: u16,
    at: u32,
    len: u16,
    positions: u16,
}

impl Spans {
    /// The spans of `frame_len` positions in tiles of `factor`, read from
    /// a matte `matte_len` long through [`taps`]: each position gives
    /// `256 - weight` to its low index and `weight` to the next, folded
    /// onto the last index as [`weights_of_row`] folds it. `None` when a
    /// count does not fit its field.
    fn new(frame_len: usize, matte_len: usize, factor: usize) -> Option<Spans> {
        let taps = taps(frame_len, matte_len);
        let mut tiles = Vec::new();
        let mut sums = Vec::new();
        for tile in taps.chunks(factor.max(1)) {
            let low = |tap: &Tap| usize::from(tap.low);
            let high = |tap: &Tap| (low(tap) + 1).min(matte_len.saturating_sub(1));
            let first = tile.iter().map(low).min()?;
            let last = tile.iter().map(high).max()?;
            let at = sums.len();
            sums.resize(at + last + 1 - first, 0u32);
            for tap in tile {
                let weight = u32::from(tap.weight);
                sums[at + low(tap) - first] += 256 - weight;
                sums[at + high(tap) - first] += weight;
            }
            debug_assert_eq!(sums[at..].iter().sum::<u32>() as usize, 256 * tile.len());
            tiles.push(Span {
                first: u16::try_from(first).ok()?,
                at: u32::try_from(at).ok()?,
                len: u16::try_from(last + 1 - first).ok()?,
                positions: u16::try_from(tile.len()).ok()?,
            });
        }
        Some(Spans {
            tiles: tiles.into_boxed_slice(),
            sums: sums.into_boxed_slice(),
        })
    }

    /// The sums of `span`, empty if it is not one of these spans'.
    fn sums_of(&self, span: &Span) -> &[u32] {
        let at = span.at as usize;
        self.sums
            .get(at..at + usize::from(span.len))
            .unwrap_or_default()
    }
}

/// The weight of every tile of the blur's small plane: how much of the
/// tile is background by the frame's matte, 0..=255. Filled for one draw
/// and zeroed after it (`Mixer::draw`), so no outline of a matte outlives
/// the draw that read it.
pub(crate) struct TileWeights {
    /// `small_width * small_height` weights, row-major.
    weights: Box<[u8]>,
    /// The second buffer of the 3 x 3 minimum; same length.
    other: Box<[u8]>,
    small_width: usize,
    /// Per tile column: the matte columns it reads and their tap sums.
    columns: Spans,
    /// Per tile row, one table per size of [`MATTE_SIZES`], in its order.
    rows: [Spans; 2],
}

impl TileWeights {
    /// The weights and spans for frames of `width` x `height`, on the
    /// blur's own grid ([`tile_grid`]). `None` when a size overflows.
    pub(crate) fn new(width: usize, height: usize) -> Option<TileWeights> {
        let (factor, small_width, small_height) = tile_grid(width, height)?;
        let [(_, landscape), (_, square)] = MATTE_SIZES;
        let len = small_width.checked_mul(small_height)?;
        Some(TileWeights {
            weights: vec![0; len].into_boxed_slice(),
            other: vec![0; len].into_boxed_slice(),
            small_width,
            columns: Spans::new(width, SIZES_WIDTH, factor)?,
            rows: [
                Spans::new(height, landscape, factor)?,
                Spans::new(height, square, factor)?,
            ],
        })
    }

    /// Fills the weights from `matte`, whose size is `MATTE_SIZES[size_index]`
    /// (the caller has `checked` it): each tile's weight is 255 minus the
    /// exact mean, over the tile's frame pixels, of the matte scaled as the
    /// blend scales it, rounded half up. A byte the matte lacks counts as
    /// background (the whole blur's behaviour for that tile), never a panic.
    pub(crate) fn fill(&mut self, matte: &Matte, size_index: usize, grow: usize) {
        self.fill_means(matte, size_index);
        for _ in 0..grow {
            self.grow_person();
        }
    }

    /// The person grown by one small texel: each weight the least of its
    /// 3 x 3 neighbourhood (edges clamped), through the other buffer, never
    /// in place.
    fn grow_person(&mut self) {
        let (width, height) = (self.small_width, self.weights().2);
        for (t, out) in self.other.iter_mut().enumerate() {
            let (x, y) = (t % width, t / width);
            let near = |c: usize, len: usize| c.saturating_sub(1)..=(c + 1).min(len - 1);
            *out = near(y, height)
                .flat_map(|r| near(x, width).map(move |c| r * width + c))
                .map(|i| self.weights[i])
                .min()
                .unwrap_or(255);
        }
        std::mem::swap(&mut self.weights, &mut self.other);
    }

    /// The weights before growing; see [`TileWeights::fill`].
    fn fill_means(&mut self, matte: &Matte, size_index: usize) {
        let Some(rows) = self.rows.get(size_index) else {
            self.weights.fill(255);
            return;
        };
        let alpha = matte.alpha();
        let width = matte.width();
        let at = |r: usize, c: usize| u64::from(alpha.get(r * width + c).copied().unwrap_or(0));
        let lines = self.weights.chunks_exact_mut(self.small_width.max(1));
        for (row, line) in rows.tiles.iter().zip(lines) {
            for (column, weight) in self.columns.tiles.iter().zip(line.iter_mut()) {
                let mut num = 0u64;
                for (j, &r) in rows.sums_of(row).iter().enumerate() {
                    let matte_row = usize::from(row.first) + j;
                    let across: u64 = (self.columns.sums_of(column).iter().enumerate())
                        .map(|(i, &c)| u64::from(c) * at(matte_row, usize::from(column.first) + i))
                        .sum();
                    num += u64::from(r) * across;
                }
                let den = 256 * u64::from(row.positions) * 256 * u64::from(column.positions);
                let mean = (num + den / 2) / den.max(1);
                *weight = 255 - mean.min(255) as u8;
            }
        }
    }

    /// The weights, with the plane's width and height.
    fn weights(&self) -> (&[u8], usize, usize) {
        let height = self.weights.len() / self.small_width.max(1);
        (&self.weights, self.small_width, height)
    }

    /// Both buffers zeroed.
    fn clear(&mut self) {
        self.weights.fill(0);
        self.other.fill(0);
    }
}

/// For a measuring tool only, on a measuring branch that is never merged:
/// the blur backdrop of `frame` drawn as `Mixer::draw` draws it under 흐림
/// with `matte` and the camera person, with the person grown by `grow`
/// small texels in place of [`GROW`], into every pixel of `out`. Builds its
/// buffers on every call (it allocates). `Err` (stage `Render`, `Retry`)
/// when `matte` is not of [`MATTE_SIZES`], a size overflows, or a row of
/// `frame` or `out` is missing.
#[doc(hidden)]
pub fn weighted_backdrop(
    frame: &Frame<'_>,
    matte: &Matte,
    grow: usize,
    out: &mut FrameMut<'_>,
) -> Result<(), StageError> {
    let width = usize::try_from(frame.size().width()).map_err(|_| RETRY)?;
    let height = usize::try_from(frame.size().height()).map_err(|_| RETRY)?;
    let (weights, small_width, small_height) =
        tile_weights(matte, width, height, grow).ok_or(RETRY)?;
    let mut blur = StrongBlur::new(width, height).ok_or(RETRY)?;
    blur.draw_weighted(frame, (&weights, small_width, small_height), out)
}

/// For a measuring tool only, on a measuring branch that is never merged:
/// the tile weights `Mixer::draw` fills from `matte` for a frame of
/// `width` x `height`, with the person grown by `grow` small texels in
/// place of [`GROW`], as (the weights, the small plane's width, its
/// height). It allocates. `None` when `matte` is not of [`MATTE_SIZES`]
/// or a size overflows.
#[doc(hidden)]
pub fn tile_weights(
    matte: &Matte,
    width: usize,
    height: usize,
    grow: usize,
) -> Option<(Vec<u8>, usize, usize)> {
    let index = size_index(matte)?;
    let mut tiles = TileWeights::new(width, height)?;
    tiles.fill(matte, index, grow);
    let (weights, small_width, small_height) = tiles.weights();
    Some((weights.to_vec(), small_width, small_height))
}

/// What is drawn behind the person. No `Debug`: it would print the
/// picture's bytes.
#[derive(Clone, Copy)]
pub(crate) enum Backdrop<'a> {
    /// The camera picture strongly blurred: without the person where a
    /// matte says person and the person is the camera (centre-fill), the
    /// whole strong blur otherwise.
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
    /// The blur backdrop's tile weights, zero between draws.
    tiles: TileWeights,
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
pub(crate) fn size_index(matte: &Matte) -> Option<usize> {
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
            tiles: TileWeights::new(width, height)?,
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
        // The camera person over the blur: the backdrop is blurred without
        // the person (each tap weighted by its tile's background), so no
        // glow of the person's colour reaches the background. A blurred
        // person shares the one `blurred` buffer with the backdrop, so it
        // takes the whole strong blur, never tile means.
        if person != Person::Blurred && matches!(backdrop, Backdrop::Blur) {
            let index = size_index(matte).ok_or(RETRY)?;
            self.tiles.fill(matte, index, GROW);
            let drawn =
                blur.draw_weighted(frame, self.tiles.weights(), &mut self.blurred.frame_mut());
            // Unconditional, so no error path inside the blur keeps the outline.
            self.tiles.clear();
            drawn?;
        } else if person == Person::Blurred || matches!(backdrop, Backdrop::Blur) {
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

    /// The frame sizes the tile tests run on: 16:9, 4:3, a factor of 13
    /// whose last tile is 10 wide and 1 high, an odd factor with a partial
    /// last column, and one pixel.
    const TILE_FRAMES: [(usize, usize); 5] =
        [(1280, 720), (640, 480), (1024, 768), (161, 90), (1, 1)];

    /// Every tile's tap sums, along either axis and for either matte size,
    /// add up to 256 per frame position it has: the blend's own taps, the
    /// fold at the last index included, each weigh 256ths.
    #[test]
    fn a_tiles_tap_sums_add_up_to_256_per_position() {
        for (width, height) in TILE_FRAMES {
            let (factor, small_width, small_height) = tile_grid(width, height).unwrap();
            let mut axes = vec![(width, SIZES_WIDTH, small_width)];
            axes.extend(MATTE_SIZES.map(|(_, rows)| (height, rows, small_height)));
            for (frame_len, matte_len, tiles) in axes {
                let spans = Spans::new(frame_len, matte_len, factor).unwrap();
                assert_eq!(spans.tiles.len(), tiles, "{width} x {height}");
                let mut positions = 0;
                for (t, span) in spans.tiles.iter().enumerate() {
                    let expected = (frame_len - t * factor).min(factor);
                    assert_eq!(usize::from(span.positions), expected, "tile {t}");
                    let sum: u32 = spans.sums_of(span).iter().sum();
                    assert_eq!(sum, 256 * u32::from(span.positions), "tile {t}");
                    assert!(usize::from(span.first) + usize::from(span.len) <= matte_len);
                    positions += expected;
                }
                assert_eq!(positions, frame_len, "{width} x {height}");
            }
        }
    }

    /// A tile's sums put each position's two taps where `taps` puts them:
    /// frame column 7 of 1280 reads matte column 1 with 102/256 of column
    /// 2, so with factor 16 tile 0 gives index 1 at least 256 - 102 and
    /// index 2 at least 102.
    #[test]
    fn a_tiles_sums_are_the_taps_of_its_positions() {
        let (factor, _, _) = tile_grid(1280, 720).unwrap();
        let spans = Spans::new(1280, SIZES_WIDTH, factor).unwrap();
        let tile = spans.tiles[0];
        assert_eq!(tile.first, 0);
        let mut expected = vec![0u32; usize::from(tile.len)];
        for tap in &taps(1280, SIZES_WIDTH)[..factor] {
            let low = usize::from(tap.low);
            expected[low] += 256 - u32::from(tap.weight);
            expected[(low + 1).min(SIZES_WIDTH - 1)] += u32::from(tap.weight);
        }
        assert_eq!(spans.sums_of(&tile), &expected[..]);
    }

    /// The tile weights of a frame of `width` x `height` for `matte`,
    /// grown `grow` times, as a plane `small_width` wide.
    fn tile_weights_of(
        (width, height): (usize, usize),
        matte: &Matte,
        grow: usize,
    ) -> (Vec<u8>, usize) {
        let mut tiles = TileWeights::new(width, height).unwrap();
        tiles.fill(matte, size_index(matte).unwrap(), grow);
        let (weights, small_width, small_height) = tiles.weights();
        assert_eq!(weights.len(), small_width * small_height);
        (weights.to_vec(), small_width)
    }

    /// A matte of `size` whose weights are `alpha(column, row)`.
    fn matte_of(size: (usize, usize), alpha: impl Fn(usize, usize) -> u8) -> Matte {
        let mut matte = Matte::new(size.0, size.1).unwrap();
        for (i, weight) in matte.alpha_mut().iter_mut().enumerate() {
            *weight = alpha(i % size.0, i / size.0);
        }
        matte
    }

    /// The step of the fixtures: matte indices up to 120 background, from
    /// 121 person. A frame 160 long reads index `1.6 p`, so its position
    /// 75 reads index 120 exactly and position 76 reads 121.6; with factor
    /// 2 tile 38 begins at position 76.
    fn step(index: usize) -> u8 {
        if index <= 120 { 0 } else { 255 }
    }

    #[test]
    fn an_all_255_matte_gives_weight_0_and_an_all_zero_matte_255() {
        for frame in TILE_FRAMES {
            for size in MATTE_SIZES {
                for (alpha, weight) in [(255, 0), (0, 255)] {
                    let (weights, _) = tile_weights_of(frame, &matte_of(size, |_, _| alpha), 0);
                    assert!(weights.iter().all(|&w| w == weight), "{frame:?} {size:?}");
                }
            }
        }
    }

    /// Frame 160 x 2, rows alike, columns stepping at index 121: tiles
    /// 0..=37 read only background (255), tiles 38..=79 only person (0).
    #[test]
    fn the_step_fixture_gives_whole_tiles() {
        for size in MATTE_SIZES {
            let (weights, small_width) =
                tile_weights_of((160, 2), &matte_of(size, |x, _| step(x)), 0);
            assert_eq!(small_width, 80);
            assert_eq!(weights[..38], [255; 38], "{size:?}");
            assert_eq!(weights[38..], [0; 42], "{size:?}");
        }
    }

    /// The same down a frame 2 x 160 with the 256 x 256 matte, columns
    /// alike: tile rows 0..=37 are 255, 38..=79 are 0.
    #[test]
    fn the_transposed_step_fixture_gives_whole_tiles() {
        let (weights, small_width) =
            tile_weights_of((2, 160), &matte_of((256, 256), |_, y| step(y)), 0);
        assert_eq!(small_width, 1);
        assert_eq!(weights[..38], [255; 38]);
        assert_eq!(weights[38..], [0; 42]);
    }

    /// Frame 161 x 90 (factor 3, 54 tiles across, the last 2 wide):
    /// matte columns 254 and 255 person, read only by frame column 160, so
    /// the last tile is half person: A = 127.5, rounded up, W = 127.
    /// Dividing by three columns would give 255 - 85 = 170.
    #[test]
    fn a_partial_tile_divides_by_the_pixels_it_has() {
        for size in MATTE_SIZES {
            let matte = matte_of(size, |x, _| if x >= 254 { 255 } else { 0 });
            let (weights, small_width) = tile_weights_of((161, 90), &matte, 0);
            assert_eq!(small_width, 54);
            for row in weights.chunks_exact(small_width) {
                assert_eq!(row[53], 127, "{size:?}");
                assert!(row[..53].iter().all(|&w| w == 255), "{size:?}");
            }
        }
    }

    /// Growing `k` times takes the 3 x 3 minimum `k` times: one person tile
    /// (weight 0) in background becomes a `2k + 1` square of 0, clamped at
    /// the plane's edges. Read through `weights()` at k = 1 and 2, so a
    /// result left in the other buffer fails at one of them.
    #[test]
    fn growing_takes_the_3x3_minimum_k_times() {
        // Frame 160 x 90 on the 256 x 144 matte, factor 2: frame position
        // p reads matte index 1.6 p (both axes), so tile 5 reads indices
        // 16..=18 alone and tile 0 reads 0..=2 alone; tiles 4 and 6 read
        // none of them. Person there and nowhere else: tiles (5, 5) and
        // (0, 0) are 0, every other 255.
        let person = |x: usize, y: usize| {
            (16..=18).contains(&x) && (16..=18).contains(&y) || x <= 2 && y <= 2
        };
        let matte = matte_of(MATTE_SIZES[0], |x, y| if person(x, y) { 255 } else { 0 });
        let (seed, small_width) = tile_weights_of((160, 90), &matte, 0);
        let zeros = |w: &[u8]| (0..w.len()).filter(|&t| w[t] == 0).collect::<Vec<_>>();
        assert_eq!(
            zeros(&seed),
            [0, 5 * small_width + 5],
            "the fixture's tiles"
        );
        for k in [1usize, 2] {
            let (grown, _) = tile_weights_of((160, 90), &matte, k);
            let expected: Vec<usize> = (0..grown.len())
                .filter(|&t| {
                    let (x, y) = (t % small_width, t / small_width);
                    x <= k && y <= k || x.abs_diff(5) <= k && y.abs_diff(5) <= k
                })
                .collect();
            assert_eq!(zeros(&grown), expected, "k = {k}");
            assert!(grown.iter().all(|&w| w == 0 || w == 255), "k = {k}");
        }
    }

    /// A 160 x 90 camera of distinct values, a composite and a blur of its
    /// size, and an output picture.
    fn mixer_parts() -> (FrameBuffer, Composite, StrongBlur, FrameBuffer) {
        let size = FrameSize::new(160, 90).unwrap();
        let mut camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        for y in 0..90 {
            let mut view = camera.frame_mut();
            for (x, px) in view
                .row_mut(y)
                .unwrap()
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                *px = [(3 * x) as u8, (5 * y) as u8, (x ^ y as usize) as u8, 0xFF];
            }
        }
        let out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let blur = StrongBlur::new(160, 90).unwrap();
        (camera, Composite::new(size).unwrap(), blur, out)
    }

    fn at_zero(camera: &FrameBuffer) -> Frame<'_> {
        use garim_core::test_support::fixed_generation;
        let time = garim_core::CaptureTime::from_duration(std::time::Duration::ZERO);
        camera.frame(fixed_generation(1), 0, time)
    }

    fn all_zero(tiles: &TileWeights) -> bool {
        tiles.weights.iter().chain(&*tiles.other).all(|&w| w == 0)
    }

    /// The tile weights hold a matte's outline only for the draw that read
    /// it: both buffers are zero after a draw, and after a draw that failed
    /// (a frame with fewer rows than the cover's, which the blur cannot
    /// read).
    #[test]
    fn the_weights_are_zero_after_a_draw_and_after_a_failed_draw() {
        let (camera, mut composite, mut blur, mut out) = mixer_parts();
        let matte = matte_of(MATTE_SIZES[0], |x, y| ((x + y) % 256) as u8);
        composite.mixer.tiles.fill(&matte, 0, 1);
        assert!(!all_zero(&composite.mixer.tiles), "the matte gives weights");
        let layers = (Person::Camera, Backdrop::Blur);
        let frame = at_zero(&camera);
        let drawn = composite.draw(
            layers,
            &frame,
            Some(&matte),
            &mut blur,
            &mut out.frame_mut(),
        );
        assert_eq!(drawn, Ok(()));
        assert!(all_zero(&composite.mixer.tiles), "after a draw");
        let short = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(160, 40).unwrap()).unwrap();
        let frame = at_zero(&short);
        let drawn = composite.draw(
            layers,
            &frame,
            Some(&matte),
            &mut blur,
            &mut out.frame_mut(),
        );
        assert_eq!(drawn, Err(RETRY));
        assert!(all_zero(&composite.mixer.tiles), "after a failed draw");
    }

    /// (`Person::Blurred`, `Backdrop::Blur`), which no caller makes today:
    /// with a half matte both layers are the whole strong blur, so the
    /// composite is `draw`'s bytes; a blurred person never gets tile means.
    #[test]
    fn a_blurred_person_over_a_blur_backdrop_is_the_whole_strong_blur() {
        let (camera, mut composite, mut blur, mut out) = mixer_parts();
        let (_, _, _, mut expected) = mixer_parts();
        let frame = at_zero(&camera);
        blur.draw(&frame, &mut expected.frame_mut()).unwrap();
        let matte = matte_of(MATTE_SIZES[0], |x, _| if x < 128 { 0 } else { 128 });
        let layers = (Person::Blurred, Backdrop::Blur);
        composite
            .draw(
                layers,
                &frame,
                Some(&matte),
                &mut blur,
                &mut out.frame_mut(),
            )
            .unwrap();
        for y in 0..90 {
            let row = out.frame_mut().row_mut(y).unwrap().to_vec();
            assert_eq!(row, expected.frame_mut().row_mut(y).unwrap(), "row {y}");
        }
    }

    /// The measuring tool's export: an all-zero matte gives the strong
    /// blur byte for byte; on the step fixture (frame 160 x 2) growing by
    /// `k` moves the step `k` tiles into the background, so the backdrop is
    /// `draw_weighted` with tiles `0..=37 - k` at 255 and the rest at 0.
    #[test]
    fn the_hidden_weighted_backdrop_is_the_product_path_with_grow() {
        let (camera, _, mut blur, mut expected) = mixer_parts();
        let (_, _, _, mut out) = mixer_parts();
        let frame = at_zero(&camera);
        blur.draw(&frame, &mut expected.frame_mut()).unwrap();
        let empty = matte_of(MATTE_SIZES[0], |_, _| 0);
        weighted_backdrop(&frame, &empty, 0, &mut out.frame_mut()).unwrap();
        for y in 0..90 {
            let row = out.frame_mut().row_mut(y).unwrap().to_vec();
            assert_eq!(row, expected.frame_mut().row_mut(y).unwrap(), "row {y}");
        }
        let size = FrameSize::new(160, 2).unwrap();
        let mut step_camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        for y in 0..2 {
            let mut view = step_camera.frame_mut();
            for (x, px) in view
                .row_mut(y)
                .unwrap()
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                *px = [(7 * x) as u8, (200 - x) as u8, (x * x) as u8, 0xFF];
            }
        }
        let frame = at_zero(&step_camera);
        let matte = matte_of(MATTE_SIZES[0], |x, _| step(x));
        let mut small = StrongBlur::new(160, 2).unwrap();
        for k in 0..=2 {
            let weights: Vec<u8> = (0..80).map(|t| if t + k <= 37 { 255 } else { 0 }).collect();
            let mut by_hand = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
            small
                .draw_weighted(&frame, (&weights, 80, 1), &mut by_hand.frame_mut())
                .unwrap();
            let mut drawn = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
            weighted_backdrop(&frame, &matte, k, &mut drawn.frame_mut()).unwrap();
            for y in 0..2 {
                let row = drawn.frame_mut().row_mut(y).unwrap().to_vec();
                assert_eq!(
                    row,
                    by_hand.frame_mut().row_mut(y).unwrap(),
                    "k = {k}, row {y}"
                );
            }
        }
    }

    /// The measuring tool's second export gives the very bytes, width and
    /// height `TileWeights::fill` then `weights()` make, for the step
    /// fixture at 160 x 90 (both matte sizes) and a non-flat matte at
    /// 1280 x 720 and 1024 x 768, at grow 0, 1, 2; `None` for a matte of
    /// another size.
    #[test]
    fn the_hidden_tile_weights_are_the_fills_bytes() {
        let mut cases: Vec<((usize, usize), Matte)> = MATTE_SIZES
            .iter()
            .map(|&size| ((160, 90), matte_of(size, |x, _| step(x))))
            .collect();
        for frame in [(1280, 720), (1024, 768)] {
            for size in MATTE_SIZES {
                cases.push((frame, blocky_matte(size, 0x5EED, (7, 11))));
            }
        }
        for ((width, height), matte) in &cases {
            for grow in 0..=2 {
                let mut tiles = TileWeights::new(*width, *height).unwrap();
                tiles.fill(matte, size_index(matte).unwrap(), grow);
                let (weights, small_width, small_height) = tiles.weights();
                let expected = (weights.to_vec(), small_width, small_height);
                let given = tile_weights(matte, *width, *height, grow);
                assert_eq!(given, Some(expected), "{width} x {height}, grow {grow}");
            }
        }
        let other = Matte::new(128, 72).unwrap();
        assert_eq!(tile_weights(&other, 160, 90, 0), None);
    }

    /// A blocky matte: blocks of `block` weights, each a value from `seed`.
    fn blocky_matte(size: (usize, usize), seed: u64, block: (usize, usize)) -> Matte {
        matte_of(size, |x, y| {
            let cell = ((x / block.0) as u64) << 32 | (y / block.1) as u64;
            let mixed = (cell ^ seed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            (mixed >> 56) as u8
        })
    }

    /// For every tile: `255 - weight` against the exact mean, over the
    /// tile's frame pixels, of the alpha `weights_of_row` gives them, within
    /// one level of its two roundings and half a level of rounding the mean.
    fn assert_tiles_are_alpha_means((width, height): (usize, usize), matte: &Matte) {
        let (factor, small_width, small_height) = tile_grid(width, height).unwrap();
        let (weights, _) = tile_weights_of((width, height), matte, 0);
        let rows = taps(height, matte.height());
        let columns = taps(width, SIZES_WIDTH);
        let mut sums = vec![0u64; small_width * small_height];
        let (mut matte_row, mut alpha) = (vec![0; SIZES_WIDTH], vec![0; width]);
        for (y, row) in rows.iter().enumerate() {
            let size = (matte.alpha(), matte.width(), matte.height());
            weights_of_row(size, *row, &columns, &mut matte_row, &mut alpha).unwrap();
            for (x, a) in alpha.iter().enumerate() {
                sums[(y / factor) * small_width + x / factor] += u64::from(*a);
            }
        }
        for (t, (&weight, &sum)) in weights.iter().zip(&sums).enumerate() {
            let (tx, ty) = (t % small_width, t / small_width);
            let count =
                ((width - tx * factor).min(factor) * (height - ty * factor).min(factor)) as u64;
            let mean_times_count = u64::from(255 - weight) * count;
            let off = mean_times_count.abs_diff(sum);
            assert!(
                2 * off <= 3 * count,
                "{width} x {height}: tile {t}: {weight}, {sum}/{count}"
            );
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(6))]
        /// The tile weight is `255 -` the tile's mean of the composite's
        /// own per-pixel alpha, for both matte sizes and a partial tile row
        /// and column (1024 x 768).
        #[test]
        fn a_tile_weight_is_the_mean_of_the_composites_own_alpha(
            seed in any::<u64>(),
            block in (1usize..40, 1usize..40),
            size in 0..MATTE_SIZES.len(),
        ) {
            for frame in [(1280, 720), (640, 480), (1024, 768)] {
                assert_tiles_are_alpha_means(frame, &blocky_matte(MATTE_SIZES[size], seed, block));
            }
        }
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
