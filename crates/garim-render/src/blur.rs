// SPDX-License-Identifier: GPL-3.0-or-later
//! The strong blur of `FaceNotFound(StrongBlur)`: the whole frame reduced to
//! about 80 px on its long side by area averaging, four box blurs of radius
//! 2 there, then bilinear back up.
//!
//! Strength, provisional (<https://github.com/ndotcom/garim/issues/49>):
//! four box passes of width 5 make σ = sqrt(4 × (5² − 1) / 12) ≈ 2.83 small
//! pixels, about 3.5 % of the long side at every frame size (45 px at
//! 1280), as Signal's face blur is relative to the image (radius 25 on an
//! image of at most 300 px; `research_notes/가림 캠 필터 공개코드 조사/
//! cover_artwork_and_2d_mask.md`). At 8 cycles per face that leaves about
//! e⁻¹⁵ of the detail of a face half the frame tall, and about 0.7 % for a
//! face that fills the frame: a larger face is blurred less in proportion.
//! The blur reduces detail; it is not described as hiding a face beyond
//! that.
//!
//! Edges: the box passes clamp (repeat the edge pixel). Precedents disagree:
//! Pillow's `src/libImaging/BoxBlur.c`, the RenderScript Toolkit's
//! `Blur.cpp` (the blur Signal's precedent runs on) and
//! `obs-composite-blur`'s shaders (`AddressU = Clamp`) clamp; OpenCV's
//! default (`BORDER_REFLECT_101`) and Chromium's `backdrop-filter` since
//! 2024 mirror. Garim clamps, as the strength precedent does, so the stated
//! σ means the same thing; transparent outside (Skia's default, SVG's
//! `feGaussianBlur`) would darken the borders of an opaque video frame
//! (`docs/roadmap.md`, section 9, A3.1).
//! Limit: at a frame edge the kernel is folded (with clamp, mirror or
//! renormalising alike), so across the edge the effective σ is about
//! 0.6 σ while along it σ stays. A face filling the frame keeps about
//! 0.7 % of its eight-cycles-per-face detail in the interior and about
//! 17 % across an edge it touches; near an edge, and most at a corner, the
//! picture is pulled towards the edge's own values, a smooth gradient no
//! steeper than the interior's slope bound. No precedent widens the kernel
//! near edges (issue #49).
//!
//! Upscale: small pixel `i` is sampled at `(i + ½) × factor` in output
//! coordinates whether or not its tile is whole, positions beyond the first
//! and last centres clamped. So neighbouring samples are always `factor`
//! apart and adjacent output pixels differ by at most `ceil(40 / factor) +
//! 1` per channel; the price is that a partial last tile's content lands up
//! to half a tile away from where it was.
//!
//! Integer arithmetic throughout: the passes keep unnormalised sums (each
//! one-axis pass multiplies the scale by 5; 255 × 5⁸ fits `u32`) and divide
//! once, rounding to nearest, so no pass drifts dark.

use garim_core::{Frame, FrameMut, StageError};

use crate::frame_cover::RETRY;

/// The small image's long side, about.
pub(crate) const SMALL_LONG_SIDE: usize = 80;
/// Box blur radius, in small pixels.
const RADIUS: usize = 2;
/// Box blurs, each horizontal then vertical.
pub(crate) const PASSES: usize = 4;
/// The scale of the sums after every pass: (2 × RADIUS + 1)^(2 × PASSES).
pub(crate) const SCALE: u32 = 390_625;

/// A bilinear lookup: the two small pixels around a full-size position and
/// the weight of the second, out of `2 × factor`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lerp {
    pub(crate) low: usize,
    pub(crate) high: usize,
    pub(crate) weight: u32,
}

impl Lerp {
    /// Small pixel centres sit at `(i + 0.5) × factor − 0.5` (pixel centres
    /// at `x + 0.5`), on the regular grid even for a partial last tile;
    /// positions before the first or past the last centre take that pixel
    /// alone.
    pub(crate) fn at(position: usize, factor: usize, small: usize) -> Option<Lerp> {
        let twice = u64::try_from(position)
            .ok()?
            .checked_mul(2)?
            .checked_add(1)?;
        let factor = u64::try_from(factor).ok()?;
        let last = small.saturating_sub(1);
        let Some(offset) = twice.checked_sub(factor) else {
            return Some(Lerp {
                low: 0,
                high: 0,
                weight: 0,
            });
        };
        let low = usize::try_from(offset / (2 * factor)).ok()?;
        if low >= last {
            return Some(Lerp {
                low: last,
                high: last,
                weight: 0,
            });
        }
        let weight = u32::try_from(offset % (2 * factor)).ok()?;
        Some(Lerp {
            low,
            high: low + 1,
            weight,
        })
    }
}

/// The blur's scratch, sized for one frame size.
#[derive(Debug)]
pub(crate) struct StrongBlur {
    width: usize,
    height: usize,
    factor: usize,
    /// Small image width.
    small_width: usize,
    /// Small image, three channels per pixel; the passes' result ends here.
    plane: Vec<u32>,
    /// The other plane of each pass.
    spare: Vec<u32>,
    /// The bilinear lookup of every output column.
    columns: Vec<Lerp>,
    /// One small row blended between two small rows, for one output row.
    blend: Vec<u32>,
}

impl StrongBlur {
    /// Allocates the scratch for frames of `width` x `height`, or `None`
    /// when a size or a sum would overflow.
    pub(crate) fn new(width: usize, height: usize) -> Option<StrongBlur> {
        let factor = width.max(height).div_ceil(SMALL_LONG_SIDE).max(1);
        // A tile's sum of one channel, and a blended value times a weight.
        let tile_max = factor.checked_mul(factor)?.checked_mul(255)?;
        u32::try_from(tile_max).ok()?;
        u32::try_from(factor.checked_mul(2 * 255)?).ok()?;
        let small_width = width.div_ceil(factor);
        let small_height = height.div_ceil(factor);
        let len = small_width.checked_mul(small_height)?.checked_mul(3)?;
        let columns = (0..width)
            .map(|x| Lerp::at(x, factor, small_width))
            .collect::<Option<Vec<_>>>()?;
        Lerp::at(height.saturating_sub(1), factor, small_height)?;
        Some(StrongBlur {
            width,
            height,
            factor,
            small_width,
            plane: vec![0; len],
            spare: vec![0; len],
            columns,
            blend: vec![0; small_width.checked_mul(3)?],
        })
    }

    /// Writes the blur of `frame` over every pixel of `out`, alpha 0xFF.
    pub(crate) fn draw(
        &mut self,
        frame: &Frame<'_>,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        self.downscale(frame)?;
        self.box_passes();
        self.upscale(out)
    }

    /// The box passes over the small image, then the one division by
    /// `SCALE` that brings their sums back to 0..=255.
    pub(crate) fn box_passes(&mut self) {
        let row = 3 * self.small_width;
        for _ in 0..PASSES {
            box_horizontal(&self.plane, &mut self.spare, row);
            box_vertical(&self.spare, &mut self.plane, row);
        }
        for value in &mut self.plane {
            *value = (*value + SCALE / 2) / SCALE;
        }
    }

    /// Each small pixel is the mean of its tile, rounded to nearest; the
    /// last column and row of tiles may be partial.
    pub(crate) fn downscale(&mut self, frame: &Frame<'_>) -> Result<(), StageError> {
        let (factor, width, height) = (self.factor, self.width, self.height);
        for (j, sums) in self
            .plane
            .chunks_exact_mut(3 * self.small_width)
            .enumerate()
        {
            sums.fill(0);
            let (top, bottom) = (j * factor, ((j + 1) * factor).min(height));
            for y in top..bottom {
                let row = frame
                    .row(u32::try_from(y).map_err(|_| RETRY)?)
                    .ok_or(RETRY)?;
                for (tile, sum) in row.chunks(4 * factor).zip(sums.as_chunks_mut::<3>().0) {
                    for px in tile.as_chunks::<4>().0 {
                        sum[0] += u32::from(px[0]);
                        sum[1] += u32::from(px[1]);
                        sum[2] += u32::from(px[2]);
                    }
                }
            }
            for (i, sum) in sums.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let tile_width = (width - i * factor).min(factor);
                let count = u32::try_from(tile_width * (bottom - top)).map_err(|_| RETRY)?;
                for value in sum {
                    *value = (*value + count / 2) / count.max(1);
                }
            }
        }
        Ok(())
    }

    /// Bilinear from the small image to every pixel of `out`.
    pub(crate) fn upscale(&mut self, out: &mut FrameMut<'_>) -> Result<(), StageError> {
        let row_len = 3 * self.small_width;
        let small_height = self.plane.len() / row_len.max(1);
        let span = 2 * u32::try_from(self.factor).map_err(|_| RETRY)?;
        let whole = u64::from(span) * u64::from(span);
        for y in 0..self.height {
            let rows = Lerp::at(y, self.factor, small_height).ok_or(RETRY)?;
            let low = self.plane.get(rows.low * row_len..(rows.low + 1) * row_len);
            let high = self
                .plane
                .get(rows.high * row_len..(rows.high + 1) * row_len);
            let (low, high) = low.zip(high).ok_or(RETRY)?;
            for ((blend, a), b) in self.blend.iter_mut().zip(low).zip(high) {
                *blend = a * (span - rows.weight) + b * rows.weight;
            }
            let line = out
                .row_mut(u32::try_from(y).map_err(|_| RETRY)?)
                .ok_or(RETRY)?;
            for (px, column) in line.as_chunks_mut::<4>().0.iter_mut().zip(&self.columns) {
                for c in 0..3 {
                    let a = u64::from(self.blend[3 * column.low + c]);
                    let b = u64::from(self.blend[3 * column.high + c]);
                    let value = a * u64::from(span - column.weight) + b * u64::from(column.weight);
                    px[c] = ((value + whole / 2) / whole).min(255) as u8;
                }
                px[3] = 0xFF;
            }
        }
        Ok(())
    }
}

/// The index `offset` small pixels from `index`, minus the radius, clamped
/// to `0..len` (edges replicate).
fn clamped(index: usize, offset: usize, len: usize) -> usize {
    (index + offset).saturating_sub(RADIUS).min(len - 1)
}

/// One horizontal box pass of width `2 × RADIUS + 1`, unnormalised.
pub(crate) fn box_horizontal(from: &[u32], to: &mut [u32], row_len: usize) {
    let pixels = row_len / 3;
    for (source, target) in from.chunks_exact(row_len).zip(to.chunks_exact_mut(row_len)) {
        for i in 0..pixels {
            for c in 0..3 {
                target[3 * i + c] = (0..=2 * RADIUS)
                    .map(|k| source[3 * clamped(i, k, pixels) + c])
                    .sum();
            }
        }
    }
}

/// One vertical box pass of height `2 × RADIUS + 1`, unnormalised.
pub(crate) fn box_vertical(from: &[u32], to: &mut [u32], row_len: usize) {
    let rows = from.len() / row_len;
    for (j, target) in to.chunks_exact_mut(row_len).enumerate() {
        target.fill(0);
        for k in 0..=2 * RADIUS {
            let source = &from[clamped(j, k, rows) * row_len..][..row_len];
            for (t, s) in target.iter_mut().zip(source) {
                *t += s;
            }
        }
    }
}
