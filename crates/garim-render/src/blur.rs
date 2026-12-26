// SPDX-License-Identifier: GPL-3.0-or-later
//! The strong blur of `FaceNotFound(StrongBlur)`: the whole frame reduced to
//! about 80 px on its long side by area averaging, four box blurs of radius
//! 2 there, then bilinear back up.
//!
//! Strength: four box passes of width 5 make σ = sqrt(4 × (5² − 1) / 12) ≈
//! 2.83 small pixels, about 3.5 % of the long side at every frame size
//! (45 px at 1280). It follows Signal's image editor, whose face blur scales
//! with the picture: radius 25 on an image reduced to at most 300 px, and
//! RenderScript's σ = 0.4 × radius + 0.6 = 10.6, which is 3.5 % of 300 (the
//! 25/300, about 8 %, in `research_notes/가림 캠 필터 공개코드 조사/
//! cover_artwork_and_2d_mask.md` is that radius, not σ). Telegram's media
//! spoiler, also relative to the picture, is stronger by estimate; Jitsi's
//! background blur is a fixed σ of 25 px. Decided by the coordinator under
//! the maintainer's delegation, 2026-12-26 (`docs/roadmap.md`).
//! At 8 cycles per face that leaves about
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
//! near edges; the limit stands as stated (decided by the coordinator under
//! the maintainer's delegation, 2026-12-26).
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

/// The tiles of a frame of `width` x `height`: their side (`factor`) and
/// how many there are across and down, the last of each possibly partial.
/// The one source of the grid, so that the composite's tile weights
/// (`composite::TileWeights`) cannot disagree with the blur's small plane.
/// `None` when a tile's sum of one channel, or a blended value times a
/// weight, would overflow `u32`.
pub(crate) fn tile_grid(width: usize, height: usize) -> Option<(usize, usize, usize)> {
    let factor = width.max(height).div_ceil(SMALL_LONG_SIDE).max(1);
    let tile_max = factor.checked_mul(factor)?.checked_mul(255)?;
    u32::try_from(tile_max).ok()?;
    u32::try_from(factor.checked_mul(2 * 255)?).ok()?;
    Some((factor, width.div_ceil(factor), height.div_ceil(factor)))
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
        let (factor, small_width, small_height) = tile_grid(width, height)?;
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
        let row = 3 * self.small_width;
        for _ in 0..PASSES {
            box_horizontal(&self.plane, &mut self.spare, row);
            box_vertical(&self.spare, &mut self.plane, row);
        }
        self.finish(out)
    }

    /// As [`StrongBlur::draw`], but each box tap is weighted by `weights`
    /// (one per small texel, row-major, 255 = all background) and the weight
    /// the taps lack goes to the centre texel, so background is blurred
    /// without the person's colour (`composite::TileWeights`). `weights` is
    /// (plane, small width, small height). `Err(RETRY)` when that grid is
    /// not this blur's (the width and height are compared, so a transposed
    /// grid is refused) or the plane's length is not theirs, before
    /// anything is read; otherwise as `draw`.
    pub(crate) fn draw_weighted(
        &mut self,
        frame: &Frame<'_>,
        (weights, width, height): (&[u8], usize, usize),
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        let grid = (
            self.small_width,
            self.plane.len() / (3 * self.small_width).max(1),
        );
        if (width, height) != grid || Some(weights.len()) != width.checked_mul(height) {
            return Err(RETRY);
        }
        self.downscale(frame)?;
        let row = 3 * self.small_width;
        for _ in 0..PASSES {
            weighted_horizontal(&self.plane, &mut self.spare, weights, row);
            weighted_vertical(&self.spare, &mut self.plane, weights, row);
        }
        self.finish(out)
    }

    /// The passes' sums divided once, rounded to nearest, then bilinear up
    /// into `out`: the end of both draws.
    fn finish(&mut self, out: &mut FrameMut<'_>) -> Result<(), StageError> {
        for value in &mut self.plane {
            *value = (*value + SCALE / 2) / SCALE;
        }
        self.upscale(out)
    }

    /// Each small pixel is the mean of its tile, rounded to nearest; the
    /// last column and row of tiles may be partial.
    fn downscale(&mut self, frame: &Frame<'_>) -> Result<(), StageError> {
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
    fn upscale(&mut self, out: &mut FrameMut<'_>) -> Result<(), StageError> {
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

/// The sum of every tap's weight when all are background: five taps of 255.
const FULL: u64 = 255 * (2 * RADIUS as u64 + 1);

/// One texel of a weighted pass, channel by channel: each tap at
/// `taps[k]` (a texel index) counts by its own weight, and what the taps'
/// weights lack of [`FULL`] goes to `centre`, so a box made only of
/// background is the plain box and one made only of person is five times
/// the centre. Divided by 255 rounded to nearest, so the pass keeps the
/// box's scale of 5.
#[inline]
fn weighted_texel(
    from: &[u32],
    weights: &[u8],
    taps: [usize; 2 * RADIUS + 1],
    centre: usize,
    to: &mut [u32],
) {
    let weight = |t: usize| u64::from(weights.get(t).copied().unwrap_or(0));
    let given: u64 = taps.iter().map(|&t| weight(t)).sum();
    for (c, out) in to.iter_mut().enumerate() {
        let value = |t: usize| u64::from(from.get(3 * t + c).copied().unwrap_or(0));
        let n = taps.iter().map(|&t| weight(t) * value(t)).sum::<u64>()
            + (FULL - given) * value(centre);
        *out = ((n + 127) / 255) as u32;
    }
}

/// One horizontal box pass of width `2 × RADIUS + 1`, each tap weighted by
/// `weights` (one per texel, 255 = background), unnormalised as
/// [`box_horizontal`]. The taps clamp as the box's do, so an edge texel
/// counts its replicated neighbour's weight as the box counts its value.
fn weighted_horizontal(from: &[u32], to: &mut [u32], weights: &[u8], row_len: usize) {
    let pixels = row_len / 3;
    let rows = from.chunks_exact(row_len).zip(to.chunks_exact_mut(row_len));
    for ((source, target), line) in rows.zip(weights.chunks_exact(pixels.max(1))) {
        for (i, out) in target.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let taps = std::array::from_fn(|k| clamped(i, k, pixels));
            weighted_texel(source, line, taps, i, out);
        }
    }
}

/// One vertical box pass of height `2 × RADIUS + 1`, weighted as
/// [`weighted_horizontal`], computed per texel straight into `to`.
fn weighted_vertical(from: &[u32], to: &mut [u32], weights: &[u8], row_len: usize) {
    let pixels = row_len / 3;
    let rows = from.len() / row_len.max(1);
    for (j, target) in to.chunks_exact_mut(row_len).enumerate() {
        for (i, out) in target.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let taps = std::array::from_fn(|k| clamped(j, k, rows) * pixels + i);
            weighted_texel(from, weights, taps, j * pixels + i, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plane of `pixels` x `rows` texels, three channels, each value
    /// below `limit`.
    fn plane(pixels: usize, rows: usize, limit: u32) -> Vec<u32> {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        (0..3 * pixels * rows)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                ((state >> 33) % u64::from(limit)) as u32
            })
            .collect()
    }

    /// With every weight 255 each tap counts fully and the centre gets
    /// nothing more: the box passes, byte for byte.
    #[test]
    fn weighted_passes_with_full_weights_are_the_box_passes() {
        let (pixels, rows) = (9, 6);
        let row_len = 3 * pixels;
        let from = plane(pixels, rows, 255 * 5u32.pow(7));
        let weights = vec![255u8; pixels * rows];
        let (mut boxed, mut weighted) = (vec![0; from.len()], vec![0; from.len()]);
        box_horizontal(&from, &mut boxed, row_len);
        weighted_horizontal(&from, &mut weighted, &weights, row_len);
        assert_eq!(weighted, boxed);
        box_vertical(&from, &mut boxed, row_len);
        weighted_vertical(&from, &mut weighted, &weights, row_len);
        assert_eq!(weighted, boxed);
    }

    /// Channel `c` of texel `i` of the tap tests' planes.
    fn s(i: usize, c: usize) -> u32 {
        (100 * i + 7 * c + 1) as u32
    }

    /// Weights 255 for texels 0..=37 and 0 for 38..=79, one line of 80.
    fn step_weights() -> Vec<u8> {
        (0..80).map(|i| if i <= 37 { 255 } else { 0 }).collect()
    }

    /// Texel 37 (weight 255) has taps 35..=39 weighing 255, 255, 255, 0, 0:
    /// `s35 + s36 + s37 + 2 s37`. Texel 38 (weight 0) has taps 36..=40
    /// weighing 255, 255, 0, 0, 0: `s36 + s37 + 3 s38`. With the centre's
    /// weight for every tap they would be the plain box and `5 s38`.
    fn assert_step_taps(to: &[u32]) {
        for c in 0..3 {
            let box37 = (35..=39).map(|i| s(i, c)).sum::<u32>();
            let at37 = s(35, c) + s(36, c) + 3 * s(37, c);
            assert_eq!(to[3 * 37 + c], at37, "channel {c}");
            assert_ne!(at37, box37);
            let at38 = s(36, c) + s(37, c) + 3 * s(38, c);
            assert_eq!(to[3 * 38 + c], at38, "channel {c}");
            assert_ne!(at38, 5 * s(38, c));
        }
    }

    fn step_plane() -> Vec<u32> {
        (0..80).flat_map(|i| (0..3).map(move |c| s(i, c))).collect()
    }

    #[test]
    fn a_horizontal_tap_is_weighted_by_its_own_weight() {
        let from = step_plane();
        let mut to = vec![0; from.len()];
        weighted_horizontal(&from, &mut to, &step_weights(), 3 * 80);
        assert_step_taps(&to);
    }

    /// The same down a plane one texel wide and 80 high.
    #[test]
    fn a_vertical_tap_is_weighted_by_its_own_weight() {
        let from = step_plane();
        let mut to = vec![0; from.len()];
        weighted_vertical(&from, &mut to, &step_weights(), 3);
        assert_step_taps(&to);
    }

    /// Two texels, values 0 and 1: texel 0's taps are 0, 0, 0, 1, 1, so its
    /// numerator is `1275 * 0 + 2 W1 (1 - 0)`. W1 = 191 gives 382 = 255 +
    /// 127, rounded down to 1 (`(n + 128) / 255` gives 2); W1 = 64 gives
    /// 128, rounded up to 1 (truncation gives 0).
    #[test]
    fn a_pass_rounds_to_nearest() {
        let from = [0, 0, 0, 1, 1, 1];
        for w1 in [191, 64] {
            let weights = [0, w1];
            let mut to = [0; 6];
            weighted_horizontal(&from, &mut to, &weights, 6);
            assert_eq!(to[..3], [1; 3], "horizontal, W1 = {w1}");
            weighted_vertical(&from, &mut to, &weights, 3);
            assert_eq!(to[..3], [1; 3], "vertical, W1 = {w1}");
        }
    }

    type Grid<T> = [[T; 7]; 4];

    /// A direct reference, from the definition, on a 7 x 4 plane indexed
    /// (row, column): one pass along the row (`across`) or down the column.
    fn reference_pass(from: &Grid<[u32; 3]>, weights: &Grid<u8>, across: bool) -> Grid<[u32; 3]> {
        let mut to = [[[0u32; 3]; 7]; 4];
        for r in 0..4 {
            for col in 0..7 {
                let tap = |k: i64| -> (usize, usize) {
                    if across {
                        (r, (col as i64 + k).clamp(0, 6) as usize)
                    } else {
                        ((r as i64 + k).clamp(0, 3) as usize, col)
                    }
                };
                let taps: Vec<(usize, usize)> = (-2..=2).map(tap).collect();
                let given: u64 = taps.iter().map(|&(y, x)| u64::from(weights[y][x])).sum();
                for c in 0..3 {
                    let n: u64 = taps
                        .iter()
                        .map(|&(y, x)| u64::from(weights[y][x]) * u64::from(from[y][x][c]))
                        .sum::<u64>()
                        + (1275 - given) * u64::from(from[r][col][c]);
                    to[r][col][c] = ((n + 127) / 255) as u32;
                }
            }
        }
        to
    }

    /// Eight passes on a 7 x 4 plane, weights varying along both axes and
    /// not symmetric, channels differing: the implementation equals the
    /// reference after every pass. A weight read transposed or a vertical
    /// pass reading the wrong row fails.
    #[test]
    fn weighted_passes_match_a_direct_reference_on_a_non_square_plane() {
        let mut expected = [[[0u32; 3]; 7]; 4];
        let mut weights = [[0u8; 7]; 4];
        for r in 0..4 {
            for col in 0..7 {
                expected[r][col] = [
                    ((31 * r + 17 * col) % 251) as u32,
                    ((13 * r * col + 5) % 256) as u32,
                    (200 + 3 * col - 40 * r) as u32,
                ];
                weights[r][col] = ((col * col * 37 + r * 91 + col * r * 11) % 256) as u8;
            }
        }
        let flat = |g: &Grid<[u32; 3]>| g.iter().flatten().flatten().copied().collect::<Vec<_>>();
        let flat_weights: Vec<u8> = weights.iter().flatten().copied().collect();
        let mut plane = flat(&expected);
        let mut spare = vec![0; plane.len()];
        for pass in 0..PASSES {
            expected = reference_pass(&expected, &weights, true);
            weighted_horizontal(&plane, &mut spare, &flat_weights, 21);
            assert_eq!(spare, flat(&expected), "horizontal pass {pass}");
            expected = reference_pass(&expected, &weights, false);
            weighted_vertical(&spare, &mut plane, &flat_weights, 21);
            assert_eq!(plane, flat(&expected), "vertical pass {pass}");
        }
    }

    /// A 48 x 30 frame of distinct values, the blur of its size, and an
    /// output picture.
    fn frame_and_blur() -> (garim_core::FrameBuffer, StrongBlur, garim_core::FrameBuffer) {
        use garim_core::{FrameBuffer, FrameSize, PixelFormat};
        let size = FrameSize::new(48, 30).unwrap();
        let mut camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        for y in 0..30 {
            let mut view = camera.frame_mut();
            let row = view.row_mut(y).unwrap();
            for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *px = [(5 * x) as u8, (8 * y) as u8, (x * y as usize) as u8, 0xFF];
            }
        }
        let out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        (camera, StrongBlur::new(48, 30).unwrap(), out)
    }

    fn view(camera: &garim_core::FrameBuffer) -> garim_core::Frame<'_> {
        let time = garim_core::CaptureTime::from_duration(std::time::Duration::ZERO);
        camera.frame(garim_core::test_support::fixed_generation(1), 0, time)
    }

    /// Weights of another grid than the blur's are refused before anything
    /// is read or written: a wrong length, a transposed grid, a grid of the
    /// right length but another width.
    #[test]
    fn a_weights_slice_of_the_wrong_length_is_retry() {
        let (camera, mut blur, mut out) = frame_and_blur();
        let (_, small_width, small_height) = tile_grid(48, 30).unwrap();
        assert_eq!((small_width, small_height), (48, 30));
        let weights = vec![255u8; 48 * 30];
        for grid in [
            (&weights[1..], 48, 30),
            (&weights[..], 30, 48),
            (&weights[..], 24, 60),
            (&weights[..], 48, 31),
        ] {
            let drawn = blur.draw_weighted(&view(&camera), grid, &mut out.frame_mut());
            assert_eq!(drawn, Err(RETRY), "{} x {}", grid.1, grid.2);
        }
        assert!(
            out.frame_mut().row_mut(0).unwrap().iter().all(|&b| b == 0),
            "nothing written"
        );
        let drawn = blur.draw_weighted(&view(&camera), (&weights, 48, 30), &mut out.frame_mut());
        assert_eq!(drawn, Ok(()));
    }

    /// Weights all 255 draw `draw`'s bytes; all 0 draw each tile's own
    /// mean, which at this size (factor 1) is the camera itself.
    #[test]
    fn draw_weighted_at_full_weights_is_draw() {
        let (camera, mut blur, mut expected) = frame_and_blur();
        blur.draw(&view(&camera), &mut expected.frame_mut())
            .unwrap();
        let (_, _, mut out) = frame_and_blur();
        let weights = vec![255u8; 48 * 30];
        blur.draw_weighted(&view(&camera), (&weights, 48, 30), &mut out.frame_mut())
            .unwrap();
        for y in 0..30 {
            assert_eq!(
                out.frame_mut().row_mut(y).unwrap(),
                expected.frame_mut().row_mut(y).unwrap(),
                "row {y}"
            );
        }
        let person = vec![0u8; 48 * 30];
        blur.draw_weighted(&view(&camera), (&person, 48, 30), &mut out.frame_mut())
            .unwrap();
        for y in 0..30 {
            let camera_row = view(&camera).row(y).unwrap();
            assert_eq!(out.frame_mut().row_mut(y).unwrap(), camera_row, "row {y}");
        }
    }

    /// A texel of weight 255 whose every neighbour within two texels has
    /// weight 0 takes nothing from them: `5 s` after one pass, `5^8 s`
    /// after all eight, so its own tile mean once divided.
    #[test]
    fn a_texel_enclosed_by_zero_weights_keeps_its_value() {
        let (pixels, rows) = (5, 5);
        let mut weights = vec![0u8; pixels * rows];
        weights[2 * pixels + 2] = 255;
        let mut plane = plane(pixels, rows, 256);
        let centre = 3 * (2 * pixels + 2);
        let s: [u32; 3] = plane[centre..centre + 3].try_into().unwrap();
        let mut spare = vec![0; plane.len()];
        weighted_horizontal(&plane, &mut spare, &weights, 3 * pixels);
        assert_eq!(spare[centre..centre + 3], s.map(|v| 5 * v));
        weighted_vertical(&spare, &mut plane, &weights, 3 * pixels);
        for _ in 1..PASSES {
            weighted_horizontal(&plane, &mut spare, &weights, 3 * pixels);
            weighted_vertical(&spare, &mut plane, &weights, 3 * pixels);
        }
        assert_eq!(plane[centre..centre + 3], s.map(|v| SCALE * v));
    }
}
