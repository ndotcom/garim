// SPDX-License-Identifier: GPL-3.0-or-later
//! The scene's light level, for the mask's white: a factor in
//! [`FLOOR`, 1] that darkens the mask in a dark room and leaves it at the
//! base white in a bright one.
//!
//! The statistic is the 90th percentile of linear luminance over a grid of
//! every 4th pixel of every 4th row of the camera frame, outside an area
//! around each cover region, so a covered face stays out of it as far as
//! its region reaches. The factor follows
//! that statistic only once it has settled (the camera's own exposure has
//! stopped moving), and then smoothly, outside a dead band.
//!
//! Invariants:
//! - The measurement is integer arithmetic. The factor is `f32` with IEEE
//!   basic operations and square root only, the crate's determinism rule,
//!   so it is the same on every platform.
//! - State kept across frames is exactly: the factor, one 12-bit value with
//!   its time and count (the still run being watched), the times of the
//!   last measurement and of the first since a reset, one flag, and the
//!   capture generation. No pixel, no position, nothing of a face; the
//!   histogram lives on the stack for one call. Nothing is logged or
//!   written.
//! - Every failure holds the factor where it is; the factor only scales the
//!   mask's white and cannot change whether or where a cover is drawn.
//!
//! Stated limits:
//! - Below 10 frames per second the level follows more slowly (each step's
//!   time is clamped to 0.1 s so it never jumps).
//! - A large bright changing area (over a tenth of the measured cells, a
//!   television say) moves the mask.
//! - The dead band may leave the factor up to 1/32 off its target for good.
//! - Once following, the level keeps following: when the room's light
//!   changes sharply, the picture's brightness dips and the camera's own
//!   exposure then recovers over a second or two, and the mask follows both
//!   (darker, then lighter again).
//! - Around a box the detector clamped to the frame's edge, part of the head
//!   can stay in the statistic; with no region the whole frame is read.

#![cfg_attr(
    not(test),
    expect(dead_code, reason = "first caller: the mask drawing (ADR-0025)")
)]

use std::time::Duration;

use garim_core::{
    CaptureGeneration, CaptureTime, CoverPolicy, CoverRegion, Frame, FrameSize, PixelFormat,
};

#[cfg(test)]
mod tests;

/// Sample spacing in pixels, in both directions.
const STEP: u32 = 4;
/// Histogram bins: one per 12-bit linear level.
const BINS: usize = 4096;
/// The highest 12-bit linear level.
const MAX_LEVEL: u16 = 4095;

/// The statistic at which the factor is 1: the 90th percentile of linear
/// luminance of the reference scene in which the base white was chosen,
/// measured with the default margin. ADR-0025 will record the measurement.
const F_ANCHOR: f32 = 0.5878;
/// Whether the factor follows the square root of the scene's change (half
/// of it in stops) rather than all of it. Provisional: put to the
/// maintainer on 2026-12-05, not yet answered.
const HALF: bool = true;
/// The darkest factor. Provisional: put to the maintainer on 2026-12-05,
/// not yet answered.
const FLOOR: f32 = 0.5;
/// Time constant of the smoothing, in seconds: a step is 95 % taken in
/// 1.4 s at 30 fps.
const TAU: f32 = 0.45;
/// The longest time one update may count, so the factor never jumps after
/// a hold or a gap in calls.
const MAX_STEP: Duration = Duration::from_millis(100);
/// The dead band and the settle tolerance, as a divisor: a change of more
/// than 1/32 of the current value.
const BAND: u32 = 32;
/// How long a still run must last before the level follows it.
const SETTLE: Duration = Duration::from_millis(500);
/// How many measurements a still run must have before the level follows it.
const SETTLE_COUNT: u16 = 5;
/// After this long since the first measurement the level follows whether or
/// not the statistic has settled.
const SETTLE_LIMIT: Duration = Duration::from_secs(3);

/// The sRGB transfer function, scaled to 0..=4095 and rounded half up; the
/// unit test `the_table_is_the_srgb_transfer_function` is its generator of
/// record.
#[rustfmt::skip]
const SRGB_TO_LINEAR: [u16; 256] = [
    0, 1, 2, 4, 5, 6, 7, 9, 10, 11, 12, 14, 15, 16, 18, 20,
    21, 23, 25, 27, 29, 31, 33, 35, 37, 40, 42, 45, 48, 50, 53, 56,
    59, 62, 66, 69, 72, 76, 79, 83, 87, 91, 95, 99, 103, 107, 112, 116,
    121, 126, 131, 136, 141, 146, 151, 156, 162, 168, 173, 179, 185, 191, 197, 204,
    210, 216, 223, 230, 237, 244, 251, 258, 265, 273, 280, 288, 296, 304, 312, 320,
    329, 337, 346, 354, 363, 372, 381, 390, 400, 409, 419, 428, 438, 448, 458, 469,
    479, 490, 500, 511, 522, 533, 544, 555, 567, 578, 590, 602, 614, 626, 639, 651,
    664, 676, 689, 702, 715, 728, 742, 755, 769, 783, 797, 811, 825, 840, 854, 869,
    884, 899, 914, 929, 945, 960, 976, 992, 1008, 1024, 1041, 1057, 1074, 1091, 1108, 1125,
    1142, 1159, 1177, 1195, 1213, 1231, 1249, 1267, 1286, 1304, 1323, 1342, 1361, 1381, 1400, 1420,
    1440, 1459, 1480, 1500, 1520, 1541, 1562, 1582, 1603, 1625, 1646, 1668, 1689, 1711, 1733, 1755,
    1778, 1800, 1823, 1846, 1869, 1892, 1916, 1939, 1963, 1987, 2011, 2035, 2059, 2084, 2109, 2133,
    2159, 2184, 2209, 2235, 2260, 2286, 2312, 2339, 2365, 2392, 2419, 2446, 2473, 2500, 2527, 2555,
    2583, 2611, 2639, 2668, 2696, 2725, 2754, 2783, 2812, 2841, 2871, 2901, 2931, 2961, 2991, 3022,
    3052, 3083, 3114, 3146, 3177, 3209, 3240, 3272, 3304, 3337, 3369, 3402, 3435, 3468, 3501, 3535,
    3568, 3602, 3636, 3670, 3705, 3739, 3774, 3809, 3844, 3879, 3915, 3950, 3986, 4022, 4059, 4095,
];

/// The light level of the scene around the faces, kept across frames of one
/// capture generation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SceneLevel {
    generation: Option<CaptureGeneration>,
    /// In [`FLOOR`, 1]; 1 is the base white.
    factor: f32,
    /// Time of the last call that measured, for the smoothing step.
    last_time: Option<CaptureTime>,
    /// The still run being watched while not following.
    run: Option<Run>,
    /// Time of the first measurement since a reset, for [`SETTLE_LIMIT`].
    first: Option<CaptureTime>,
    following: bool,
}

/// Measurements that have stayed within 1/[`BAND`] of the first of them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Run {
    start_value: u16,
    start_time: CaptureTime,
    count: u16,
}

/// Half-open pixel spans of the area a region keeps out of the statistic,
/// clipped to the frame and never empty.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    left: u32,
    right: u32,
    top: u32,
    bottom: u32,
}

impl SceneLevel {
    /// A level at the base white, following nothing yet.
    pub(crate) fn new() -> SceneLevel {
        SceneLevel {
            generation: None,
            factor: 1.0,
            last_time: None,
            run: None,
            first: None,
            following: false,
        }
    }

    /// Reads the camera `frame` outside the area around each of `regions`
    /// and moves the factor. Called once per composed frame while the mask
    /// style is chosen; a gap in calls is harmless. A frame of another
    /// capture generation starts the level again. Holds the factor when too
    /// little of the frame is left to measure, when there are more than
    /// [`CoverPolicy::MAX_REGIONS`] regions, when the frame is black or
    /// smaller than 4 x 4, and when the frame's time is not after the last
    /// measurement's.
    pub(crate) fn observe(&mut self, frame: &Frame<'_>, regions: &[CoverRegion]) {
        if self.generation != Some(frame.generation()) {
            self.reset();
            self.generation = Some(frame.generation());
        }
        let time = frame.time();
        // A frame no later than the last measurement cannot change anything,
        // so it is not measured.
        if self.last_time.is_some_and(|last| time <= last) {
            return;
        }
        let Some(value) = measure(frame, regions) else {
            return;
        };
        if !self.following {
            self.following = self.settle(value, time);
        }
        if self.following {
            self.follow(value, time);
        }
        self.last_time = Some(time);
        if !self.factor.is_finite() {
            self.factor = 1.0;
            self.following = false;
        }
    }

    /// The mask's white is multiplied by this: in [`FLOOR`, 1], 1 before any
    /// measurement has settled. It multiplies the white's colour channels
    /// only, never the mask's alpha, coverage or extent: a caller that scaled
    /// opacity with it would show the face through the mask.
    pub(crate) fn factor(&self) -> f32 {
        self.factor
    }

    /// Back to the base white, as at construction. The caller calls it when
    /// the style changes away from the mask.
    pub(crate) fn reset(&mut self) {
        *self = SceneLevel::new();
    }

    /// Watches the still run; true once the level should follow. A run
    /// restarts when `value` leaves 1/[`BAND`] of the run's first value (not
    /// the previous one, so a smooth ramp cannot pass), and settles after
    /// [`SETTLE`] and [`SETTLE_COUNT`] measurements; [`SETTLE_LIMIT`] after
    /// the first measurement the level follows regardless.
    fn settle(&mut self, value: u16, time: CaptureTime) -> bool {
        let first = *self.first.get_or_insert(time);
        let run = match self.run {
            Some(run) if !outside_band(value, run.start_value) => Run {
                count: run.count.saturating_add(1),
                ..run
            },
            _ => Run {
                start_value: value,
                start_time: time,
                count: 1,
            },
        };
        self.run = Some(run);
        let lasted = |since: CaptureTime, bound: Duration| {
            time.checked_duration_since(since)
                .is_some_and(|elapsed| elapsed >= bound)
        };
        (lasted(run.start_time, SETTLE) && run.count >= SETTLE_COUNT) || lasted(first, SETTLE_LIMIT)
    }

    /// One smoothing step toward the target for `value`, outside the dead
    /// band. The step's time is clamped to [`MAX_STEP`], so after a hold or a
    /// gap of any length the factor moves at its ordinary pace; with no
    /// earlier measurement there is no step and nothing moves.
    fn follow(&mut self, value: u16, time: CaptureTime) {
        let Some(dt) = self
            .last_time
            .and_then(|last| time.checked_duration_since(last))
        else {
            return;
        };
        let dt = dt.min(MAX_STEP).as_secs_f32();
        let gap = target_for(value) - self.factor;
        // The dead band (DICOM PS3.14's just-noticeable steps; applied as
        // Raspberry Pi's AGC does, against the current filtered value).
        if gap.abs() * BAND as f32 <= self.factor {
            return;
        }
        self.factor += dt / (TAU + dt) * gap;
    }
}

/// Whether `value` differs from `reference` by more than 1/[`BAND`] of
/// `reference`; in `u32`, where the product cannot overflow.
fn outside_band(value: u16, reference: u16) -> bool {
    u32::from(value.abs_diff(reference)) * BAND > u32::from(reference)
}

impl Span {
    /// Whether row `y` crosses the span. `measure` tests rows with this once
    /// per row and columns against the row's ranges, as [`Span::contains`]
    /// does for one pixel.
    fn contains_row(self, y: u32) -> bool {
        (self.top..self.bottom).contains(&y)
    }

    #[cfg(test)]
    fn contains(self, x: u32, y: u32) -> bool {
        self.contains_row(y) && (self.left..self.right).contains(&x)
    }
}

/// Writes into `ranges` the (left, right) of each span that contains row
/// `y`, in order, and returns how many it wrote.
fn row_ranges(
    spans: &[Option<Span>],
    y: u32,
    ranges: &mut [(u32, u32); CoverPolicy::MAX_REGIONS],
) -> usize {
    let mut count = 0;
    for span in spans.iter().flatten().filter(|span| span.contains_row(y)) {
        // At most `spans.len()` entries, and `measure` passes at most
        // MAX_REGIONS spans: `get_mut` only guards a misuse.
        let Some(slot) = ranges.get_mut(count) else {
            break;
        };
        *slot = (span.left, span.right);
        count += 1;
    }
    count
}

/// The 90th percentile of linear luminance outside `regions`, or `None`
/// when the level must hold.
///
/// More than [`CoverPolicy::MAX_REGIONS`] regions hold rather than leave a
/// face in the statistic. Too few cells left (under 3/10 of the samples) or
/// a p90 of 0 hold too.
fn measure(frame: &Frame<'_>, regions: &[CoverRegion]) -> Option<u16> {
    // A new pixel format fails to compile here rather than be read as BGRA.
    let PixelFormat::Bgra8 = frame.format();
    let size = frame.size();
    if size.width() < STEP || size.height() < STEP || regions.len() > CoverPolicy::MAX_REGIONS {
        return None;
    }
    let mut spans = [None; CoverPolicy::MAX_REGIONS];
    for (span, region) in spans.iter_mut().zip(regions) {
        *span = excluded(region, size);
    }
    let mut bins = [0_u32; BINS];
    let (total, count) = histogram(frame, &spans[..regions.len()], &mut bins)?;
    // At least 3/10 of the samples must remain: with fewer, the statistic is
    // a thin border around a large face and jitters, so holding is better.
    if count * 10 < total * 3 {
        return None;
    }
    Some(p90(&bins, count)).filter(|&value| value > 0)
}

/// Counts the samples outside `spans` into `bins` by linear luminance and
/// returns (all samples, samples counted).
fn histogram(
    frame: &Frame<'_>,
    spans: &[Option<Span>],
    bins: &mut [u32; BINS],
) -> Option<(u64, u64)> {
    let mut ranges = [(0, 0); CoverPolicy::MAX_REGIONS];
    let (mut total, mut count) = (0_u64, 0_u64);
    for y in (0..frame.size().height()).step_by(STEP as usize) {
        let in_row = row_ranges(spans, y, &mut ranges);
        let in_row = &ranges[..in_row];
        // `row` is the row's own bytes: stride padding is never read.
        let (pixels, _) = frame.row(y)?.as_chunks::<4>();
        for (x, &[b, g, r, _]) in (0..)
            .step_by(STEP as usize)
            .zip(pixels.iter().step_by(STEP as usize))
        {
            total += 1;
            if in_row
                .iter()
                .any(|&(left, right)| (left..right).contains(&x))
            {
                continue;
            }
            bins[usize::from(luminance(b, g, r))] += 1;
            count += 1;
        }
    }
    Some((total, count))
}

/// Rec. 709 linear luminance of a BGRA pixel's sRGB bytes, 0..=4095; the
/// weights sum to 10000, so a grey keeps its table value.
fn luminance(b: u8, g: u8, r: u8) -> u16 {
    let linear = |byte: u8| u32::from(SRGB_TO_LINEAR[usize::from(byte)]);
    let y = (2126 * linear(r) + 7152 * linear(g) + 722 * linear(b) + 5000) / 10000;
    u16::try_from(y).unwrap_or(MAX_LEVEL)
}

/// The area `region` keeps out of the statistic, clipped to a frame of
/// `size`, or `None` when nothing of it is inside the frame.
///
/// With the region's width W, height H and centre (cx, cy): x in
/// [cx - 17/24 W, cx + 17/24 W], y in [cy - 3/4 H, cy + 13/12 H]. That is
/// the box rule around the detector box (x within 0.85 of its width of the
/// centre, y from 0.9 of its height above to 1.3 below) after undoing Snug's
/// 6/5 growth, so a larger margin gives a superset. Exact rationals with a
/// doubled centre, rounded outward.
fn excluded(region: &CoverRegion, size: FrameSize) -> Option<Span> {
    let rect = region.rect();
    let (w, h) = (i64::from(rect.width), i64::from(rect.height));
    let c2x = 2 * i64::from(rect.x) + w;
    let c2y = 2 * i64::from(rect.y) + h;
    let ceil = |numerator: i64, denominator: i64| -(-numerator).div_euclid(denominator);
    let clip = |v: i64, end: u32| u32::try_from(v.clamp(0, i64::from(end))).unwrap_or(end);
    let span = Span {
        left: clip((12 * c2x - 17 * w).div_euclid(24), size.width()),
        right: clip(ceil(12 * c2x + 17 * w, 24), size.width()),
        top: clip((2 * c2y - 3 * h).div_euclid(4), size.height()),
        bottom: clip(ceil(12 * c2y + 26 * h, 24), size.height()),
    };
    (span.left < span.right && span.top < span.bottom).then_some(span)
}

/// The smallest bin with at most a tenth of `count` samples above it.
fn p90(bins: &[u32; BINS], count: u64) -> u16 {
    let allowed = count / 10;
    let mut above = 0_u64;
    for bin in (0..=MAX_LEVEL).rev() {
        above += u64::from(bins[usize::from(bin)]);
        if above > allowed {
            return bin;
        }
    }
    0
}

/// The factor `value` calls for, before smoothing: the followed share of
/// the scene's ratio to the anchor, clamped to [`FLOOR`, 1].
fn target_for(value: u16) -> f32 {
    let ratio = f32::from(value) / f32::from(MAX_LEVEL) / F_ANCHOR;
    let followed = if HALF { ratio.sqrt() } else { ratio };
    followed.clamp(FLOOR, 1.0)
}
