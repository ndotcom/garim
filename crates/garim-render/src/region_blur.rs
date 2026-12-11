// SPDX-License-Identifier: GPL-3.0-or-later
//! The blur of one face region, scaled with the face (ADR-0004, amendment
//! of 2026-12-05; the maintainer, 2026-12-04: scaled with the face's size,
//! the whole-frame blur's strength as the floor).
//!
//! One method for every region. The target is `sigma_t = max(0.15 L,
//! 2.83 x ceil(frame long side / 80))` pixels, with `L` as the next
//! paragraph says and the floor what [`crate::blur`] gives the whole frame
//! (about 45 px at 720p). The source, the region grown by `3 sigma_t` on
//! every side and clamped to the frame, is area-averaged into cells of
//! `ceil(sigma_t / 2.87)` pixels anchored at the source's own origin; four
//! box passes of radius 2 run there (sqrt(8) = 2.83 cells, plus about 0.29
//! cell squared from the area average and the bilinear step: about 2.87
//! cells); the result is drawn bilinearly over the region only. The
//! achieved sigma is so at least `sigma_t` and less than `sigma_t + 2.87`
//! px, and grows with `L` in steps of 2.87 px, with no second method and
//! no switch point.
//!
//! `L` is the longer side of the region as the cover receives it. The
//! detector's box is clipped to the frame when it is decoded
//! (`map_to_frame`), and the plan clips the region again, so at a frame
//! edge the region follows the part of the face's box inside the picture;
//! the target sigma is never below the floor. Across a frame edge the
//! clamp leaves about 0.6 of the interior sigma (as [`crate::blur`]
//! documents), at a corner less in both directions.
//!
//! Precedents (`mask-hold-render-design.md`, section 5): deface blurs each
//! face with a box of half its box scaled by 1.3 (about 0.19 x the face
//! width as a sigma; `deface/deface.py:43-51, 297` @09b670d); EgoBlur uses
//! a kernel of half the image on the crop
//! (`gen1/script/demo_ego_blur_gen1.py:74-78, 342-344` @28133e5); both cut
//! hard. Garim follows the face, with the frame-relative strength as the
//! floor, and cuts hard at the region's rectangle: a feather inside it
//! would leave camera detail in the region.
//!
//! Invariants: every pixel of the region is written from blurred data of
//! the picture it is given (the camera frame, or its composite under the
//! background effect, ADR-0028), alpha 0xFF; nothing outside the region is
//! written; that picture is the only thing read, never `out`, so overlapping regions do
//! not compound and a mask drawn after never is read back. Limits, stated:
//! the edge limit stated with `L` above; a region whose source is nearly
//! the whole frame costs about one read of the frame. The blur reduces
//! detail; it is not described as hiding a face beyond that.
//!
//! Integer arithmetic: a cell's sum is kept in `u64`, normalised to a byte
//! before the passes (whose sums then fit `u32`, as in [`crate::blur`]).

use garim_core::{Frame, FrameMut, StageError};

use crate::blur::{Lerp, PASSES, SCALE, SMALL_LONG_SIDE, box_horizontal, box_vertical};
use crate::frame_cover::{RETRY, Span};

/// The working plane's side in cells. With the target above, a source
/// needs at most `2.87 x (1 / 0.15 + 6)` = 36.4 cells plus rounding: 37 by
/// the sweep over every L at six frame sizes (the tests).
pub(crate) const PLANE_CELLS: usize = 37;
/// The target's share of the region's longer side, in hundredths.
const SHARE: usize = 15;
/// The strong blur's sigma per small pixel, in hundredths of a pixel.
const FLOOR_PER_FACTOR: usize = 283;
/// The cascade's sigma per cell, in hundredths of a cell.
const CELL_SIGMA: usize = 287;

/// The geometry of one region's blur.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Sizing {
    /// The target sigma in hundredths of a pixel.
    pub(crate) sigma_target: usize,
    /// The side of one cell in pixels.
    pub(crate) cell: usize,
    /// Pixels added to the source on every side: `3 sigma_t`, rounded up.
    pub(crate) margin: usize,
}

impl Sizing {
    /// The blur of a region whose longer side is `longer_side`, in a frame
    /// whose longer side is `frame_long_side`.
    pub(crate) fn for_region(longer_side: usize, frame_long_side: usize) -> Sizing {
        let factor = frame_long_side.div_ceil(SMALL_LONG_SIDE).max(1);
        let floor = FLOOR_PER_FACTOR.saturating_mul(factor);
        let sigma_target = SHARE.saturating_mul(longer_side).max(floor);
        Sizing {
            sigma_target,
            cell: sigma_target.div_ceil(CELL_SIGMA).max(1),
            margin: sigma_target.saturating_mul(3).div_ceil(100),
        }
    }

    /// The sigma the cascade achieves, in hundredths of a pixel.
    #[cfg(test)]
    pub(crate) fn achieved_sigma(self) -> usize {
        CELL_SIGMA.saturating_mul(self.cell)
    }
}

/// The region blur's scratch, sized for one frame size, allocated once.
pub(crate) struct RegionBlur {
    width: usize,
    height: usize,
    long_side: usize,
    /// The cells, three channels each; the passes' result ends here.
    plane: Box<[u32]>,
    /// The other plane of each pass.
    spare: Box<[u32]>,
    /// One row of cells' sums while they are averaged.
    sums: Box<[u64]>,
    /// The bilinear lookup of each output column; each region fills only
    /// its own columns.
    columns: Box<[Lerp]>,
    /// One row of cells blended between two rows, for one output row.
    blend: Box<[u32]>,
}

impl RegionBlur {
    /// The scratch for frames of `width` x `height`; `None` when a size
    /// overflows.
    pub(crate) fn new(width: usize, height: usize) -> Option<RegionBlur> {
        let plane = PLANE_CELLS.checked_mul(PLANE_CELLS)?.checked_mul(3)?;
        let none = Lerp {
            low: 0,
            high: 0,
            weight: 0,
        };
        Some(RegionBlur {
            width,
            height,
            long_side: width.max(height),
            plane: vec![0; plane].into_boxed_slice(),
            spare: vec![0; plane].into_boxed_slice(),
            sums: vec![0; 3 * PLANE_CELLS].into_boxed_slice(),
            columns: vec![none; width].into_boxed_slice(),
            blend: vec![0; 3 * PLANE_CELLS].into_boxed_slice(),
        })
    }

    /// Writes the blur of `frame` over every pixel of `span`, alpha 0xFF,
    /// for a region whose longer side is `longer_side`. `Retry` when a row
    /// cannot be read or written, or the source does not fit the plane
    /// (which the sweep test shows cannot happen).
    pub(crate) fn draw(
        &mut self,
        frame: &Frame<'_>,
        out: &mut FrameMut<'_>,
        span: Span,
        longer_side: usize,
    ) -> Result<(), StageError> {
        let sizing = Sizing::for_region(longer_side, self.long_side);
        let source = self.source(span, sizing.margin);
        let cells = Cells {
            side: sizing.cell,
            across: source.width().div_ceil(sizing.cell),
            down: source.height().div_ceil(sizing.cell),
            source,
        };
        let fits =
            (1..=PLANE_CELLS).contains(&cells.across) && (1..=PLANE_CELLS).contains(&cells.down);
        if !fits {
            return Err(RETRY);
        }
        let len = 3 * cells.across * cells.down;
        let (plane, spare) = (&mut self.plane[..len], &mut self.spare[..len]);
        downscale(frame, cells, plane, &mut self.sums)?;
        for _ in 0..PASSES {
            box_horizontal(plane, spare, 3 * cells.across);
            box_vertical(spare, plane, 3 * cells.across);
        }
        for value in plane.iter_mut() {
            *value = (*value + SCALE / 2) / SCALE;
        }
        self.upscale(out, span, cells)
    }

    /// `span` grown by `margin` on every side, clamped to the frame.
    fn source(&self, span: Span, margin: usize) -> Span {
        Span {
            x0: span.x0.saturating_sub(margin),
            x1: span.x1.saturating_add(margin).min(self.width),
            y0: span.y0.saturating_sub(margin),
            y1: span.y1.saturating_add(margin).min(self.height),
        }
    }

    /// Bilinear from the cells to every pixel of `span`.
    fn upscale(
        &mut self,
        out: &mut FrameMut<'_>,
        span: Span,
        cells: Cells,
    ) -> Result<(), StageError> {
        let columns = self.columns.get_mut(span.x0..span.x1).ok_or(RETRY)?;
        for (x, column) in (span.x0..).zip(columns.iter_mut()) {
            *column = Lerp::at(x - cells.source.x0, cells.side, cells.across).ok_or(RETRY)?;
        }
        let twice = 2 * u32::try_from(cells.side).map_err(|_| RETRY)?;
        let row_len = 3 * cells.across;
        let blend = self.blend.get_mut(..row_len).ok_or(RETRY)?;
        for y in span.y0..span.y1 {
            let rows = Lerp::at(y - cells.source.y0, cells.side, cells.down).ok_or(RETRY)?;
            let row = |i: usize| self.plane.get(i * row_len..(i + 1) * row_len);
            let (low, high) = row(rows.low).zip(row(rows.high)).ok_or(RETRY)?;
            for ((b, a), h) in blend.iter_mut().zip(low).zip(high) {
                *b = a * (twice - rows.weight) + h * rows.weight;
            }
            let line = out
                .row_mut(u32::try_from(y).map_err(|_| RETRY)?)
                .ok_or(RETRY)?;
            let pixels = line.get_mut(4 * span.x0..4 * span.x1).ok_or(RETRY)?;
            for (px, column) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(columns.iter()) {
                write_pixel(px, blend, *column, twice)?;
            }
        }
        Ok(())
    }
}

/// The source rectangle and its cell grid, anchored at the source's
/// origin; the last column and row of cells may be partial.
#[derive(Clone, Copy)]
struct Cells {
    source: Span,
    side: usize,
    across: usize,
    down: usize,
}

/// Each cell is the mean of the source pixels it covers, rounded to
/// nearest. A cell's sum is a `u64`, so no frame size overflows it.
fn downscale(
    frame: &Frame<'_>,
    cells: Cells,
    plane: &mut [u32],
    sums: &mut [u64],
) -> Result<(), StageError> {
    let (source, side) = (cells.source, cells.side);
    let sums = sums.get_mut(..3 * cells.across).ok_or(RETRY)?;
    for (j, target) in plane.chunks_exact_mut(3 * cells.across).enumerate() {
        sums.fill(0);
        let top = source.y0 + j * side;
        let bottom = (top + side).min(source.y1);
        for y in top..bottom {
            let row = frame
                .row(u32::try_from(y).map_err(|_| RETRY)?)
                .ok_or(RETRY)?;
            let pixels = row.get(4 * source.x0..4 * source.x1).ok_or(RETRY)?;
            for (tile, sum) in pixels.chunks(4 * side).zip(sums.as_chunks_mut::<3>().0) {
                for px in tile.as_chunks::<4>().0 {
                    sum[0] += u64::from(px[0]);
                    sum[1] += u64::from(px[1]);
                    sum[2] += u64::from(px[2]);
                }
            }
        }
        let cells_of_row = target.as_chunks_mut::<3>().0.iter_mut();
        for (i, (cell, sum)) in cells_of_row.zip(sums.as_chunks::<3>().0).enumerate() {
            let tile_width = (source.width() - i * side).min(side);
            let count = u64::try_from(tile_width * (bottom - top)).map_err(|_| RETRY)?;
            for (value, total) in cell.iter_mut().zip(sum) {
                let mean = (total + count / 2) / count.max(1);
                *value = u32::try_from(mean).map_err(|_| RETRY)?;
            }
        }
    }
    Ok(())
}

/// One output pixel between the two blended cells `column` names.
fn write_pixel(
    px: &mut [u8; 4],
    blend: &[u32],
    column: Lerp,
    twice: u32,
) -> Result<(), StageError> {
    let low = blend.get(3 * column.low..3 * column.low + 3).ok_or(RETRY)?;
    let high = blend
        .get(3 * column.high..3 * column.high + 3)
        .ok_or(RETRY)?;
    let whole = u64::from(twice) * u64::from(twice);
    for ((channel, a), b) in px.iter_mut().zip(low).zip(high) {
        let value = u64::from(*a) * u64::from(twice - column.weight)
            + u64::from(*b) * u64::from(column.weight);
        *channel = ((value + whole / 2) / whole).min(255) as u8;
    }
    px[3] = 0xFF;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_SIZES: [(usize, usize); 6] = [
        (160, 90),
        (320, 180),
        (640, 480),
        (1280, 720),
        (1920, 1080),
        (3840, 2160),
    ];

    /// The cells the source needs along one axis of `frame` pixels for a
    /// region of `side` pixels along it, at its worst: the span (the region
    /// clipped to the frame) grown by the margin on both sides, clamped to
    /// the frame.
    fn cells_along(side: usize, frame: usize, sizing: Sizing) -> usize {
        let span = side.min(frame);
        let source = (span + 2 * sizing.margin).min(frame);
        source.div_ceil(sizing.cell)
    }

    /// Every L from 4 to three times the frame's long side, at six frame
    /// sizes: the source fits the 37x37 plane along both axes.
    #[test]
    fn the_source_never_needs_more_than_37_cells() {
        for (width, height) in FRAME_SIZES {
            let long = width.max(height);
            for side in 4..=3 * long {
                let sizing = Sizing::for_region(side, long);
                for frame in [width, height] {
                    let cells = cells_along(side, frame, sizing);
                    assert!(
                        (1..=PLANE_CELLS).contains(&cells),
                        "{width}x{height}, L {side}: {cells} cells ({sizing:?})"
                    );
                }
            }
        }
    }

    /// The achieved sigma (2.87 x cell) is at least the target and less
    /// than the target plus 2.87 px, for every L at every frame size.
    #[test]
    fn achieved_sigma_is_at_least_the_target_and_within_one_cell_of_it() {
        for (width, height) in FRAME_SIZES {
            let long = width.max(height);
            for side in 4..=3 * long {
                let sizing = Sizing::for_region(side, long);
                let (achieved, target) = (sizing.achieved_sigma(), sizing.sigma_target);
                assert!(
                    achieved >= target && achieved < target + 287,
                    "{width}x{height}, L {side}: {sizing:?}"
                );
            }
        }
    }

    /// The floor is the whole-frame strong blur's (45 px at 720p, 68 px at
    /// 1080p, in whole pixels), and above it the target is 0.15 L.
    #[test]
    fn target_is_fifteen_percent_of_the_side_with_the_strong_blurs_floor() {
        assert_eq!(Sizing::for_region(128, 1280).sigma_target, 283 * 16);
        assert_eq!(Sizing::for_region(300, 1280).sigma_target, 283 * 16);
        assert_eq!(Sizing::for_region(480, 1280).sigma_target, 15 * 480);
        assert_eq!(Sizing::for_region(720, 1280).sigma_target, 15 * 720);
        assert_eq!(Sizing::for_region(100, 1920).sigma_target, 283 * 24);
    }

    /// L = 280..=320 at 720p, where a two-method design jumped: the
    /// achieved sigma never falls and never rises by more than 2.87 px from
    /// one L to the next; checked over every L too.
    #[test]
    fn region_blur_strength_steps_by_under_3_px_with_the_regions_size() {
        let sigma = |side| Sizing::for_region(side, 1280).achieved_sigma();
        for side in (280..320).chain(4..3840) {
            let (here, next) = (sigma(side), sigma(side + 1));
            assert!(
                next >= here && next - here <= 287,
                "L {side}: {here} -> {next}"
            );
        }
    }
}
