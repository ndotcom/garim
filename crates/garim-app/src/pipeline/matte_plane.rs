// SPDX-License-Identifier: GPL-3.0-or-later
//! The per-plane steps of the background matte (ADR-0028): the closing and
//! erosion of a run's probability plane, its blur, and the smoothstep that
//! makes the matte's bytes.
//! Each works in place on one plane and allocates nothing.
//!
//! The file names no `super::` or `crate::` path, so that a benchmark can
//! compile it on its own by `#[path]`.

use garim_vision::{SEGMENT_WIDTH, SegmenterKind};

/// `smoothstep(low, high)` of each probability, times 255 and rounded, into
/// `alpha`: exactly 0 at or below `low`, 255 at or above `high`; NaN gives
/// 0. `(low, high)` is the kind's pair from `smoothstep_bounds`. The caller
/// hands slices of one kind's length: a debug build asserts it; a release
/// build walks unequal slices to the shorter, never a panic.
pub(super) fn matte_alpha(probabilities: &[f32], alpha: &mut [u8], (low, high): (f32, f32)) {
    debug_assert_eq!(probabilities.len(), alpha.len());
    for (a, &s) in alpha.iter_mut().zip(probabilities) {
        *a = if s.is_nan() || s <= low {
            0
        } else if s >= high {
            255
        } else {
            let t = (s - low) / (high - low);
            (t * t * (3.0 - 2.0 * t) * 255.0).round() as u8
        };
    }
}

/// Blurs `probabilities`, a plane `width` wide and `height` high row by
/// row, in place with the 3 x 3 binomial kernel (1 2 1 across, then down;
/// past the plane's edges its edge values repeat), so the smoothstep that
/// follows draws a ramp rather than a step (ADR-0028, amendment of
/// 2026-12-18). First every value is cleaned (see `clean`): NaN and every
/// value at or below 0 become +0.0, and every value above 1, +inf among
/// them, becomes 1.0. [`matte_alpha`] would read them the same way, and the
/// passes then neither overflow nor make a value that is not finite. Two
/// rows of `SEGMENT_WIDTH` on the stack hold the row above's and the
/// current row's probabilities, only for the call; nothing is allocated or
/// kept. A plane that is empty, wider than `SEGMENT_WIDTH`, or whose slice
/// is not `width * height` long is the caller's error: a debug build
/// asserts it; a release build leaves the slice as it is (the smoothstep
/// then reads it unblurred), never a panic.
pub(super) fn blur_probabilities(probabilities: &mut [f32], width: usize, height: usize) {
    const {
        assert!(SegmenterKind::Landscape.width() <= SEGMENT_WIDTH);
        assert!(SegmenterKind::Multiclass.width() <= SEGMENT_WIDTH);
    }
    debug_assert!(width > 0 && height > 0 && width <= SEGMENT_WIDTH);
    debug_assert_eq!(probabilities.len(), width * height);
    if width == 0 || height == 0 || width > SEGMENT_WIDTH || probabilities.len() != width * height {
        return;
    }
    clean(probabilities);
    for row in probabilities.chunks_exact_mut(width) {
        let mut left = row[0];
        for x in 0..width {
            let centre = row[x];
            let right = row[(x + 1).min(width - 1)];
            row[x] = (left + 2.0 * centre + right) * 0.25;
            left = centre;
        }
    }
    let (mut above, mut centre) = ([0.0_f32; SEGMENT_WIDTH], [0.0_f32; SEGMENT_WIDTH]);
    above[..width].copy_from_slice(&probabilities[..width]);
    for y in 0..height {
        centre[..width].copy_from_slice(&probabilities[y * width..(y + 1) * width]);
        let below_y = (y + 1).min(height - 1);
        for x in 0..width {
            let below = if below_y == y {
                centre[x]
            } else {
                probabilities[below_y * width + x]
            };
            probabilities[y * width + x] = (above[x] + 2.0 * centre[x] + below) * 0.25;
        }
        above[..width].copy_from_slice(&centre[..width]);
    }
}

/// Closes, then erodes, a probability plane in place: a 3 x 3 maximum, a
/// 3 x 3 minimum, and a second 3 x 3 minimum, each over the texels that
/// exist (the plane's border repeated, so a person who reaches the frame's
/// edge is neither cut nor grown there). The first two fill dips and gaps
/// and put every other edge back where it was; the third moves the
/// person's outline one texel in, so that the camera's own mixed pixels
/// along it are not kept. What it costs, both ways: a part of the person
/// that the closing does not join to something is not drawn, and a
/// background gap between parts of the person is, each when it is up to
/// two texels wide along a row or a column, or, at 45 degrees, up to four
/// texels along a row (about 2.8 texels across), because the window is a
/// square. Cleans first (see `clean`): a maximum or minimum would pass a
/// NaN by. One row of `SEGMENT_WIDTH` on the stack, only for the call;
/// nothing is allocated or kept. A plane that is empty, wider than
/// `SEGMENT_WIDTH`, or whose slice is not `width * height` long is the
/// caller's error: a debug build asserts it; a release build leaves the
/// slice as it is, never a panic.
pub(super) fn close_then_erode(probabilities: &mut [f32], width: usize, height: usize) {
    debug_assert!(width > 0 && height > 0 && width <= SEGMENT_WIDTH);
    debug_assert_eq!(probabilities.len(), width * height);
    if width == 0 || height == 0 || width > SEGMENT_WIDTH || probabilities.len() != width * height {
        return;
    }
    clean(probabilities);
    let mut above = [0.0_f32; SEGMENT_WIDTH];
    extreme_of_three_by_three(probabilities, width, height, &mut above, f32::max);
    extreme_of_three_by_three(probabilities, width, height, &mut above, f32::min);
    extreme_of_three_by_three(probabilities, width, height, &mut above, f32::min);
}

/// One 3 x 3 pass in place: each texel becomes `pick` over itself and its
/// neighbours that exist. A clipped 3 x 3 window is a row interval times a
/// column interval, so the pass is exact as two: across each row with the
/// left neighbour's own value carried, then down with the row above's own
/// values kept in `above` (the row below is not yet written; the first
/// row's "above" and the last row's "below" are the row itself).
fn extreme_of_three_by_three(
    plane: &mut [f32],
    width: usize,
    height: usize,
    above: &mut [f32; SEGMENT_WIDTH],
    pick: fn(f32, f32) -> f32,
) {
    for row in plane.chunks_exact_mut(width) {
        let mut left = row[0];
        for x in 0..width {
            let centre = row[x];
            row[x] = pick(pick(left, centre), row[(x + 1).min(width - 1)]);
            left = centre;
        }
    }
    above[..width].copy_from_slice(&plane[..width]);
    for y in 0..height {
        let below_y = (y + 1).min(height - 1);
        for x in 0..width {
            let centre = plane[y * width + x];
            let below = plane[below_y * width + x];
            plane[y * width + x] = pick(pick(above[x], centre), below);
            above[x] = centre;
        }
    }
}

/// Puts every value into [0, 1] in one canonical form: NaN, every value
/// at or below zero and -0.0 become +0.0, above one becomes 1.0. A maximum
/// or minimum passes a NaN by, and may return either zero of +0.0 and
/// -0.0; with this first neither happens, so equal planes are equal bit
/// for bit.
fn clean(probabilities: &mut [f32]) {
    for p in probabilities.iter_mut() {
        *p = if *p > 0.0 { p.min(1.0) } else { 0.0 };
    }
}
