// SPDX-License-Identifier: GPL-3.0-or-later
//! The mosaic (모자이크): blocks of the region's camera pixels replaced by
//! their mean.
//!
//! Following `research_notes/가림 캠 필터 공개코드 조사/
//! cover_artwork_and_2d_mask.md` Q3: blocks are sized from the region (a
//! number of blocks across its longer side, not fixed pixels as deface,
//! blurcam and Webcamoid use), pixels are area-averaged (as blurcam), and
//! the grid is anchored to the frame origin so blocks do not swim as the
//! region moves. The longer side is used because a region arrives clipped
//! to the frame: a face half out of the frame keeps blocks at face scale.
//! A face clipped on one edge still gets blocks up to its aspect ratio
//! finer, and a face whose box the detector reports too small gets blocks
//! sized to that box; the renderer cannot know the unclipped box.

use std::ops::Range;

use garim_core::{Frame, FrameMut, StageError};

use crate::frame_cover::{RETRY, Span};

/// Blocks along one side, at most: `blocks_across` (12 for the finest
/// setting) plus one for a grid that straddles the region.
const MAX_BLOCKS: usize = 13;

/// The block side for `span` with `blocks` across its longer side, or
/// `None` when the caller must fill the region instead: when the side would
/// be below 2 (a block of one pixel is the bare face), and when the
/// region's shorter side is below 2 (a strip one pixel thin, as clipping
/// at a frame edge can leave, would get blocks one pixel thin, each the
/// mean of very few pixels).
pub(crate) fn block_side(span: Span, blocks: usize) -> Option<usize> {
    if span.width().min(span.height()) < 2 {
        return None;
    }
    let side = span.width().max(span.height()).div_ceil(blocks.max(1));
    (side >= 2).then_some(side)
}

/// The blocks of one axis of a region `[start, end)`: cut at multiples of
/// `side` from the frame origin, with a first or last block narrower than
/// `max(2, ceil(side / 2))` merged into its neighbour, so no block is a
/// sliver. A region narrower than that minimum is one block.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Blocks {
    at: usize,
    end: usize,
    side: usize,
    first_cut: usize,
    last_cut: usize,
}

impl Blocks {
    pub(crate) fn new(start: usize, end: usize, side: usize) -> Blocks {
        let side = side.max(1);
        let min = side.div_ceil(2).max(2);
        let mut first_cut = (start / side + 1) * side;
        if first_cut - start < min {
            first_cut += side;
        }
        // The last multiple of `side` inside the region, if any.
        let mut last_cut = end.saturating_sub(1) / side * side;
        if end - last_cut < min {
            last_cut = last_cut.saturating_sub(side);
        }
        Blocks {
            at: start,
            end,
            side,
            first_cut,
            last_cut,
        }
    }
}

impl Iterator for Blocks {
    type Item = Range<usize>;

    fn next(&mut self) -> Option<Range<usize>> {
        if self.at >= self.end {
            return None;
        }
        let next = ((self.at / self.side + 1) * self.side).max(self.first_cut);
        let stop = if next <= self.last_cut && next < self.end {
            next
        } else {
            self.end
        };
        let block = self.at..stop;
        self.at = stop;
        Some(block)
    }
}

/// Draws the mosaic of `span` with blocks of `side`, reading only the pixels
/// of `frame` (the camera picture, or its composite under the background
/// effect) inside `span` and writing only inside it.
pub(crate) fn draw(
    frame: &Frame<'_>,
    out: &mut FrameMut<'_>,
    span: Span,
    side: usize,
) -> Result<(), StageError> {
    let columns = Blocks::new(span.x0, span.x1, side);
    // `block_side` keeps this within bounds; a zip below would otherwise
    // leave the blocks past the array's end as the camera picture.
    if columns.count() > MAX_BLOCKS {
        return Err(RETRY);
    }
    for rows in Blocks::new(span.y0, span.y1, side) {
        let mut sums = [[0_u64; 3]; MAX_BLOCKS];
        for y in rows.clone() {
            let row = frame.row(row_index(y)?).ok_or(RETRY)?;
            for (block, sum) in columns.zip(sums.iter_mut()) {
                let pixels = row.get(4 * block.start..4 * block.end).ok_or(RETRY)?;
                for px in pixels.as_chunks::<4>().0 {
                    for c in 0..3 {
                        sum[c] += u64::from(px[c]);
                    }
                }
            }
        }
        write_means(out, rows, columns, &sums)?;
    }
    Ok(())
}

/// Writes each block's mean, rounded to nearest, over the block.
fn write_means(
    out: &mut FrameMut<'_>,
    rows: Range<usize>,
    columns: Blocks,
    sums: &[[u64; 3]; MAX_BLOCKS],
) -> Result<(), StageError> {
    let mut means = [[0_u8; 4]; MAX_BLOCKS];
    let height = rows.len() as u64;
    for ((block, sum), mean) in columns.zip(sums).zip(means.iter_mut()) {
        let count = height * block.len() as u64;
        for c in 0..3 {
            mean[c] = ((sum[c] + count / 2) / count.max(1)).min(255) as u8;
        }
        mean[3] = 0xFF;
    }
    for y in rows {
        let row = out.row_mut(row_index(y)?).ok_or(RETRY)?;
        for (block, mean) in columns.zip(means.iter()) {
            let pixels = row.get_mut(4 * block.start..4 * block.end).ok_or(RETRY)?;
            for px in pixels.as_chunks_mut::<4>().0 {
                px.copy_from_slice(mean);
            }
        }
    }
    Ok(())
}

fn row_index(y: usize) -> Result<u32, StageError> {
    u32::try_from(y).map_err(|_| RETRY)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn span(x0: usize, width: usize, height: usize) -> Span {
        Span {
            x0,
            x1: x0 + width,
            y0: 0,
            y1: height,
        }
    }

    proptest! {
        /// At most N + 1 blocks across the longer side (a frame-anchored
        /// grid can straddle), each at least ceil(longer / N).
        #[test]
        fn mosaic_block_count_follows_the_setting(
            start in 0_usize..3000, longer in 1_usize..2000, shorter in 1_usize..2000,
            blocks in prop::sample::select(vec![5_usize, 8, 12]),
        ) {
            let shorter = shorter.min(longer);
            let Some(side) = block_side(span(start, longer, shorter), blocks) else {
                prop_assert!(longer.div_ceil(blocks) < 2 || shorter < 2);
                return Ok(());
            };
            prop_assert!(side >= longer.div_ceil(blocks));
            let count = Blocks::new(start, start + longer, side).count();
            prop_assert!(count <= blocks + 1, "{} blocks", count);
            prop_assert!(count <= MAX_BLOCKS);
        }

        /// Blocks tile the region; each is at least `max(2, ceil(b / 2))`
        /// and less than `2b` (exactly `2b` only for `b = 2`, where both
        /// one-pixel slivers merge into one interior block), unless the
        /// region itself is narrower than that minimum, which is one block.
        /// Every cut lies on the frame's grid.
        #[test]
        fn no_mosaic_block_is_thinner_than_half_a_block(
            start in 0_usize..500, len in 1_usize..500, side in 2_usize..120,
        ) {
            let end = start + len;
            let min = side.div_ceil(2).max(2);
            let blocks: Vec<_> = Blocks::new(start, end, side).collect();
            prop_assert_eq!(blocks.first().map(|b| b.start), Some(start));
            prop_assert_eq!(blocks.last().map(|b| b.end), Some(end));
            for pair in blocks.windows(2) {
                prop_assert_eq!(pair[0].end, pair[1].start);
                prop_assert_eq!(pair[0].end % side, 0);
            }
            if len < min {
                prop_assert_eq!(blocks.len(), 1);
                return Ok(());
            }
            for block in &blocks {
                let ok_max = block.len() < 2 * side || (side == 2 && block.len() == 4);
                prop_assert!(block.len() >= min && ok_max, "{:?} of side {}", block, side);
            }
        }
    }
}
