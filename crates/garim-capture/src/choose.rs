// SPDX-License-Identifier: GPL-3.0-or-later
//! Which device format to open, shared by the backends: the size, code and
//! rate rules, with each backend passing the ranking of its own pixel
//! format codes. Pure and safe; it runs at open, never per frame.

use std::cmp::Ordering;
use std::num::NonZeroU32;

use garim_core::{CaptureErrorKind, FrameSize, StageError};

use crate::capture::{DeviceFormat, RateRange};
use crate::convert::centred_crop;

#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "only the Windows backend calls it")
)]
pub(crate) mod media_foundation;

/// Two rates closer than this are the same rate (Chromium's
/// `kFrameRateEpsilon`, `video_capture_device_avfoundation_mac.mm`): a
/// device lists 30 as 30.000030518.
pub(crate) const RATE_EPSILON: f64 = 0.001;

/// The device format to open and, within it, the rate range to set, as
/// [`choose_format`] or [`plan_format`] gives it (indices into the formats
/// given to either).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Choice {
    /// Index into the formats given to [`choose_format`] or [`plan_format`].
    pub(crate) format: usize,
    /// Index into that format's `rates`.
    pub(crate) rate: usize,
}

fn contains(min_fps: f64, max_fps: f64, fps: f64) -> bool {
    min_fps <= fps + RATE_EPSILON && fps - RATE_EPSILON <= max_fps
}

/// Picks size, code and rate range from one device format, as Chromium's
/// `FindBestCaptureFormat` does with a crop fallback. A format is usable
/// when its size crops to `output` and `rank` ranks its code (lower is
/// better, `None` is never chosen).
///
/// The requested rate comes first: if any usable format has a range
/// containing `fps`, the choice is among those ranges only, by exact size
/// before cropped, then the lower maximum rate, then the code's rank, then
/// device order, then range order. So an exact size or a better code at a
/// rate that misses `fps` loses to a cropped size or Motion-JPEG that has
/// it. Only when no range contains `fps`: exact size before cropped, then
/// rank, then device order, and that format's highest rate, not the
/// nearest (the `cameras` crate's fallback).
///
/// Fails with `capture(FormatNotOffered)` (`Restart`) when no format is
/// usable.
pub(crate) fn choose_format(
    formats: &[DeviceFormat],
    output: FrameSize,
    fps: NonZeroU32,
    rank: impl Fn([u8; 4]) -> Option<u8>,
) -> Result<Choice, StageError> {
    let fps = f64::from(fps.get());
    // (cropped, rank, device order) of every format the backend can open.
    let usable = || {
        formats.iter().enumerate().filter_map(|(index, format)| {
            let rank = rank(format.code)?;
            centred_crop(format.size, output)?;
            Some((format.size != output, rank, index, format))
        })
    };
    let containing = usable()
        .flat_map(|(cropped, rank, index, format)| {
            let ranges = format.rates.iter().enumerate();
            ranges
                .filter(|(_, range)| contains(range.min_fps, range.max_fps, fps))
                .map(move |(rate, range)| (cropped, range.max_fps, rank, index, rate))
        })
        .min_by(|a, b| {
            (a.0.cmp(&b.0))
                .then(a.1.total_cmp(&b.1))
                .then((a.2, a.3, a.4).cmp(&(b.2, b.3, b.4)))
        });
    if let Some((_, _, _, format, rate)) = containing {
        return Ok(Choice { format, rate });
    }
    usable()
        .filter_map(|(cropped, rank, index, format)| {
            let fastest = format
                .rates
                .iter()
                .enumerate()
                .min_by(|a, b| b.1.max_fps.total_cmp(&a.1.max_fps))?;
            Some(((cropped, rank, index), fastest.0))
        })
        .min_by_key(|&(key, _)| key)
        .map(|((_, _, format), rate)| Choice { format, rate })
        .ok_or(StageError::capture(CaptureErrorKind::FormatNotOffered))
}

/// Whether the caller must make its system deliver, from the chosen mode, a
/// picture that crops to the output.
#[cfg_attr(
    not(any(test, target_os = "macos")),
    expect(
        dead_code,
        reason = "the Windows backend calls it from its part of #433"
    )
)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Scaling {
    /// The mode crops to the output as the conversion crops it.
    None,
    /// No listed mode crops to the output: the caller makes its system
    /// scale the chosen mode to a picture that crops to the output.
    BySystem,
}

/// The whole rates' NTSC counterparts are these times the rate (30000/1001
/// for 30). A device that offers 29.97 when 30 is asked reaches the rate for
/// the scaled choice; it still runs at 29.97, never relabelled.
const NTSC_FACTOR: f64 = 1000.0 / 1001.0;

/// [`choose_format`]'s choice with [`Scaling::None`]; when it refuses the
/// list as `FormatNotOffered`, the choice among modes that need scaling
/// with [`Scaling::BySystem`] (ADR-0017). Indices as in [`Choice`]: into
/// `formats` and into that format's own `rates`. Runs at open, never per
/// frame. Under `BySystem` the caller makes its system deliver, from the
/// chosen mode, a picture that crops to `output` (one system scales to the
/// output's size, another to the mode's proportions at a covering size),
/// and checks what is delivered: a buffer that does not crop to `output` is
/// refused by the hand-off (`Publisher::publish` fails every receiver with
/// `FormatNotOffered`), never passed on as it is.
///
/// A mode that crops but lists no rate range counts as not offered, so
/// another mode may be scaled; one that crops with only NaN ranges is still
/// chosen by `choose_format`.
///
/// Fails with `capture(FormatNotOffered)` (`Restart`) when `output` has an
/// odd side (the conversion refuses it, and no system is asked to scale to
/// it), or when no ranked format has a rate range with no NaN end. Any other
/// error of `choose_format` is returned as it is.
#[cfg_attr(
    not(any(test, target_os = "macos")),
    expect(
        dead_code,
        reason = "the Windows backend calls it from its part of #433"
    )
)]
pub(crate) fn plan_format(
    formats: &[DeviceFormat],
    output: FrameSize,
    fps: NonZeroU32,
    rank: impl Fn([u8; 4]) -> Option<u8>,
) -> Result<(Choice, Scaling), StageError> {
    let not_offered = StageError::capture(CaptureErrorKind::FormatNotOffered);
    if output.width() % 2 == 1 || output.height() % 2 == 1 {
        return Err(not_offered);
    }
    match choose_format(formats, output, fps, &rank) {
        Ok(choice) => Ok((choice, Scaling::None)),
        // `choose_format`'s only error; matched by stage so that another
        // error, should one appear, is never answered by scaling.
        Err(error) if error.stage == not_offered.stage => {
            choose_scaled_format(formats, output, fps, rank).map(|c| (c, Scaling::BySystem))
        }
        Err(error) => Err(error),
    }
}

/// What ranks one mode against another in [`choose_scaled_format`]; the
/// device order breaks what is left. Sizes: each side is at most
/// `i32::MAX` (`FrameSize`), so every product of two sides is below 2^62.
#[derive(Clone, Copy, PartialEq, Debug)]
struct ScaledKey {
    /// The asked rate when the mode reaches it, else its best rate.
    counted: f64,
    /// Both sides at least the output's.
    covering: bool,
    /// min and max of (width * output height, height * output width): the
    /// fill crop keeps lo/hi of the mode, and its area is lo^2 / output area.
    lo: u64,
    hi: u64,
    /// Width times height.
    area: u64,
    /// 0: a range contains the rate; 1: one offers it by counterpart; 2: neither.
    tier: u8,
    /// The highest maximum over the ranges with no NaN end.
    best: f64,
    rank: u8,
}

fn usable_range(range: &RateRange) -> bool {
    !range.min_fps.is_nan() && !range.max_fps.is_nan()
}

fn ntsc_floor(asked: f64) -> f64 {
    asked * NTSC_FACTOR - RATE_EPSILON
}

/// The range does not contain `asked` but runs at its NTSC counterpart.
fn by_counterpart(range: &RateRange, asked: f64) -> bool {
    !contains(range.min_fps, range.max_fps, asked)
        && range.min_fps <= asked + RATE_EPSILON
        && range.max_fps >= ntsc_floor(asked)
}

/// `None` when the format has no range with no NaN end.
fn scaled_key(format: &DeviceFormat, output: FrameSize, asked: f64, rank: u8) -> Option<ScaledKey> {
    let ranges = || format.rates.iter().filter(|range| usable_range(range));
    let best = ranges().map(|range| range.max_fps).max_by(f64::total_cmp)?;
    let tier = if ranges().any(|r| contains(r.min_fps, r.max_fps, asked)) {
        0
    } else if ranges().any(|r| by_counterpart(r, asked)) {
        1
    } else {
        2
    };
    let (w, h) = (
        u64::from(format.size.width()),
        u64::from(format.size.height()),
    );
    let (ow, oh) = (u64::from(output.width()), u64::from(output.height()));
    let (a, b) = (w * oh, h * ow);
    let lo = a.min(b);
    Some(ScaledKey {
        counted: if best >= ntsc_floor(asked) {
            asked
        } else {
            best
        },
        covering: lo >= ow * oh,
        lo,
        hi: a.max(b),
        area: w * h,
        tier,
        best,
        rank,
    })
}

/// `Less` when `a` is the better mode.
fn compare_scaled(a: &ScaledKey, b: &ScaledKey) -> Ordering {
    let size = || {
        let by_crop = if a.covering {
            // Larger share lo/hi first; each product is below 2^124.
            (u128::from(b.lo) * u128::from(a.hi)).cmp(&(u128::from(a.lo) * u128::from(b.hi)))
        } else {
            b.lo.cmp(&a.lo)
        };
        by_crop.then(a.area.cmp(&b.area))
    };
    (b.counted.total_cmp(&a.counted))
        .then(b.covering.cmp(&a.covering))
        .then_with(size)
        .then(a.tier.cmp(&b.tier))
        .then(a.best.total_cmp(&b.best))
        .then(a.rank.cmp(&b.rank))
}

/// The range to set within the chosen mode, as an index into its own
/// `rates` (ranges with a NaN end skipped, not removed). Ties go to range
/// order.
fn scaled_rate(rates: &[RateRange], asked: f64) -> Option<usize> {
    let ranges = || rates.iter().enumerate().filter(|(_, r)| usable_range(r));
    let lowest = |key: fn(&RateRange) -> f64| {
        move |a: &(usize, &RateRange), b: &(usize, &RateRange)| key(a.1).total_cmp(&key(b.1))
    };
    let containing = ranges().filter(|(_, r)| contains(r.min_fps, r.max_fps, asked));
    containing
        .min_by(lowest(|r| r.max_fps))
        .or_else(|| ranges().find(|(_, r)| by_counterpart(r, asked)))
        .or_else(|| {
            let above = ranges().filter(|(_, r)| r.min_fps > asked + RATE_EPSILON);
            above.min_by(lowest(|r| r.min_fps))
        })
        .or_else(|| ranges().min_by(lowest(|r| -r.max_fps)))
        .map(|(index, _)| index)
}

/// The choice for a list [`choose_format`] refused; alone it could choose to
/// scale where a crop would do. Among formats with a ranked code and a
/// range with no NaN end, best first: the higher counted rate (the asked
/// rate for a mode whose best rate reaches it or its NTSC counterpart);
/// covering before enlarging; among covering the larger share kept by the
/// fill crop, among enlarging the larger crop area, then the smaller mode;
/// a range containing the rate, then one offering it by counterpart, then
/// neither; the lower best rate; the code's rank; device order. Ranges are
/// taken as the device lists them (an inverted or infinite range is
/// ordered, not validated).
fn choose_scaled_format(
    formats: &[DeviceFormat],
    output: FrameSize,
    fps: NonZeroU32,
    rank: impl Fn([u8; 4]) -> Option<u8>,
) -> Result<Choice, StageError> {
    let asked = f64::from(fps.get());
    formats
        .iter()
        .enumerate()
        .filter_map(|(index, format)| {
            let key = scaled_key(format, output, asked, rank(format.code)?)?;
            Some((index, format, key))
        })
        .min_by(|a, b| compare_scaled(&a.2, &b.2))
        .and_then(|(format, chosen, _)| {
            let rate = scaled_rate(&chosen.rates, asked)?;
            Some(Choice { format, rate })
        })
        .ok_or(StageError::capture(CaptureErrorKind::FormatNotOffered))
}

#[cfg(test)]
mod tests {
    use garim_core::Recovery;

    use super::*;
    use crate::capture::RateRange;

    /// The macOS backend's order for the codes these tests use
    /// (`macos/choose.rs`), so the cases read as the devices that taught
    /// them; any other code is never chosen.
    fn rank(code: [u8; 4]) -> Option<u8> {
        match &code {
            b"420v" => Some(0),
            b"yuvs" => Some(2),
            b"dmb1" => Some(4),
            _ => None,
        }
    }

    fn size(width: u32, height: u32) -> FrameSize {
        FrameSize::new(width, height).unwrap()
    }

    fn format(width: u32, height: u32, code: &[u8; 4], rates: &[(f64, f64)]) -> DeviceFormat {
        DeviceFormat {
            size: size(width, height),
            code: *code,
            rates: rates
                .iter()
                .map(|&(min_fps, max_fps)| RateRange { min_fps, max_fps })
                .collect(),
        }
    }

    fn choose(formats: &[DeviceFormat], fps: u32) -> Result<Choice, StageError> {
        choose_format(
            formats,
            size(1280, 720),
            NonZeroU32::new(fps).unwrap(),
            rank,
        )
    }

    fn chosen(format: usize, rate: usize) -> Result<Choice, StageError> {
        Ok(Choice { format, rate })
    }

    #[test]
    fn format_choice_takes_size_code_and_rate_from_one_format() {
        let formats = [
            format(1280, 720, b"420v", &[(1.0, 15.0)]),
            format(1280, 720, b"dmb1", &[(1.0, 5.0), (25.0, 30.0)]),
        ];
        assert_eq!(choose(&formats, 30), chosen(1, 1));
    }

    #[test]
    fn webcam_twin_formats_choose_the_one_that_reaches_30_fps() {
        // Spike S3's USB webcam: every size twice, the native format first
        // and slower (roadmap section 9).
        let formats = [
            format(640, 480, b"420v", &[(5.0, 30.0)]),
            format(640, 480, b"dmb1", &[(5.0, 30.0)]),
            format(1280, 720, b"420v", &[(5.0, 10.0)]),
            format(1280, 720, b"dmb1", &[(5.0, 60.0)]),
            format(1920, 1080, b"420v", &[(5.0, 5.0)]),
            format(1920, 1080, b"dmb1", &[(5.0, 30.0)]),
        ];
        assert_eq!(choose(&formats, 30), chosen(3, 0));
    }

    #[test]
    fn exact_size_wins_over_a_cropped_one() {
        let formats = [
            format(1280, 960, b"420v", &[(30.0, 30.0)]),
            format(1280, 720, b"dmb1", &[(30.0, 30.0)]),
        ];
        assert_eq!(choose(&formats, 30), chosen(1, 0));
    }

    #[test]
    fn four_by_three_only_is_chosen_and_cropped() {
        let formats = [
            format(640, 480, b"420v", &[(30.0, 30.0)]),
            format(1280, 960, b"420v", &[(30.0, 30.0)]),
        ];
        assert_eq!(choose(&formats, 30), chosen(1, 0));
    }

    #[test]
    fn no_usable_size_is_format_not_offered_with_restart() {
        let formats = [
            format(640, 480, b"420v", &[(30.0, 30.0)]),
            format(1281, 720, b"420v", &[(30.0, 30.0)]),
        ];
        let error = choose(&formats, 30).unwrap_err();
        assert_eq!(
            error,
            StageError::capture(CaptureErrorKind::FormatNotOffered)
        );
        assert_eq!(error.recovery, Recovery::Restart);
        assert_eq!(choose(&[], 30).unwrap_err(), error);
    }

    #[test]
    fn no_range_contains_fps_takes_the_highest_rate_of_the_first_usable() {
        let formats = [
            format(1280, 960, b"420v", &[(5.0, 20.0)]),
            format(1280, 720, b"yuvs", &[(1.0, 5.0), (5.0, 15.0), (2.0, 10.0)]),
            format(1280, 720, b"420v", &[(5.0, 24.0)]),
        ];
        // Exact size, then rank: the `420v` at 1280x720, its one range.
        assert_eq!(choose(&formats, 30), chosen(2, 0));
        assert_eq!(choose(&formats[..2], 30), chosen(1, 1));
    }

    #[test]
    fn rate_within_the_tolerance_counts_as_contained() {
        let formats = [
            format(1280, 720, b"420v", &[(1.0, 29.999_1)]),
            format(1280, 720, b"dmb1", &[(1.0, 29.99)]),
        ];
        assert_eq!(choose(&formats, 30), chosen(0, 0));
    }

    #[test]
    fn requested_rate_comes_before_exact_size_and_rank() {
        let exact_slow = format(1280, 720, b"420v", &[(15.0, 15.0)]);
        let cropped = format(1280, 960, b"420v", &[(30.0, 30.0)]);
        let mjpeg = format(1280, 720, b"dmb1", &[(30.0, 30.0)]);
        assert_eq!(choose(&[exact_slow.clone(), cropped], 30), chosen(1, 0));
        assert_eq!(choose(&[exact_slow, mjpeg], 30), chosen(1, 0));
    }

    #[test]
    fn lower_maximum_rate_wins_among_ranges_that_contain_fps() {
        let formats = [
            format(1280, 720, b"420v", &[(1.0, 60.0)]),
            format(1280, 720, b"dmb1", &[(1.0, 30.0)]),
        ];
        assert_eq!(choose(&formats, 30), chosen(1, 0));
    }

    // The choice among modes that need scaling. Output 1280x720 and 30 asked
    // unless a test says otherwise; each two-mode case runs in both orders.

    fn scaled(formats: &[DeviceFormat], fps: u32) -> Result<Choice, StageError> {
        choose_scaled_format(
            formats,
            size(1280, 720),
            NonZeroU32::new(fps).unwrap(),
            rank,
        )
    }

    fn refused() -> Result<Choice, StageError> {
        Err(StageError::capture(CaptureErrorKind::FormatNotOffered))
    }

    /// `winner` is chosen, with range `rate`, whichever of the two is listed first.
    fn assert_beats(winner: &DeviceFormat, loser: &DeviceFormat, fps: u32, rate: usize) {
        let (w, l) = (winner.clone(), loser.clone());
        assert_eq!(scaled(&[w.clone(), l.clone()], fps), chosen(0, rate));
        assert_eq!(scaled(&[l, w], fps), chosen(1, rate));
    }

    fn at30(width: u32, height: u32) -> DeviceFormat {
        format(width, height, b"420v", &[(30.0, 30.0)])
    }

    fn fixed(width: u32, height: u32, fps: f64) -> DeviceFormat {
        format(width, height, b"420v", &[(fps, fps)])
    }

    #[test]
    fn a_covering_mode_beats_an_enlarging_one() {
        assert_beats(&at30(1920, 1080), &at30(640, 480), 30, 0);
    }

    #[test]
    fn a_mode_of_the_outputs_aspect_beats_a_narrower_covering_mode() {
        assert_beats(&at30(1920, 1080), &at30(1440, 1080), 30, 0);
    }

    #[test]
    fn a_near_aspect_mode_ranks_below_an_exact_one() {
        assert_beats(&at30(1920, 1080), &at30(1600, 896), 30, 0);
    }

    #[test]
    fn share_beats_smaller_area_among_covering() {
        assert_beats(&at30(2560, 1440), &at30(1920, 1200), 30, 0);
    }

    #[test]
    fn the_smallest_covering_mode_of_equal_share_wins() {
        assert_beats(&at30(1920, 1080), &at30(3840, 2160), 30, 0);
    }

    #[test]
    fn crop_area_not_mode_area_ranks_enlarging_modes() {
        assert_beats(&at30(1024, 576), &at30(960, 720), 30, 0);
    }

    #[test]
    fn among_enlarging_modes_the_one_that_keeps_more_pixels_wins() {
        assert_beats(&at30(800, 600), &at30(640, 360), 30, 0);
    }

    #[test]
    fn equal_crop_area_takes_the_smaller_mode() {
        // A test of direction only: among enlarging modes of equal crop area
        // the larger share is the smaller area, so no pair separates them.
        assert_beats(&at30(640, 360), &at30(640, 480), 30, 0);
    }

    #[test]
    fn a_mode_at_the_rate_beats_a_covering_mode_far_below_it() {
        assert_beats(&at30(640, 480), &fixed(1920, 1080, 5.0), 30, 0);
    }

    #[test]
    fn a_faster_only_mode_reaches_the_rate() {
        assert_beats(&fixed(1920, 1080, 60.0), &at30(640, 480), 30, 0);
    }

    #[test]
    fn the_ntsc_counterpart_reaches_the_rate() {
        assert_beats(&fixed(1920, 1080, 29.97), &at30(640, 480), 30, 0);
        assert_beats(&at30(640, 480), &fixed(1920, 1080, 29.9), 30, 0);
    }

    #[test]
    fn below_the_rate_the_faster_mode_wins() {
        assert_beats(&fixed(640, 480, 29.0), &fixed(1920, 1080, 5.0), 30, 0);
        assert_beats(&fixed(640, 480, 60.0), &fixed(1920, 1080, 24.0), 30, 0);
    }

    #[test]
    fn at_equal_counted_rates_covering_decides() {
        assert_beats(&fixed(1920, 1080, 15.0), &fixed(640, 480, 15.0), 30, 0);
    }

    #[test]
    fn a_range_containing_the_rate_beats_a_faster_only_one_of_the_same_size() {
        let containing = format(1920, 1080, b"420v", &[(1.0, 60.0)]);
        assert_beats(&containing, &fixed(1920, 1080, 60.0), 30, 0);
    }

    #[test]
    fn sixty_asked_is_reached_by_59_94() {
        assert_beats(&fixed(1920, 1080, 59.94), &fixed(640, 480, 60.0), 60, 0);
        assert_beats(&fixed(640, 480, 60.0), &fixed(1920, 1080, 59.9), 60, 0);
    }

    #[test]
    fn no_fixed_tolerance_stands_in_for_the_factor() {
        // 29.95 is nearer 30 than 59.94 is to 60, yet only 59.94 reaches.
        assert_beats(&at30(640, 480), &fixed(1920, 1080, 29.95), 30, 0);
        assert_beats(&fixed(1920, 1080, 59.94), &fixed(640, 480, 60.0), 60, 0);
    }

    #[test]
    fn an_exact_rate_beats_its_ntsc_counterpart() {
        let both = format(1920, 1080, b"420v", &[(29.97, 29.97), (30.0, 30.0)]);
        assert_eq!(scaled(&[both], 30), chosen(0, 1));
        assert_beats(&at30(1920, 1080), &fixed(1920, 1080, 29.97), 30, 0);
        let wide = format(1920, 1080, b"420v", &[(29.97, 29.97), (1.0, 60.0)]);
        assert_eq!(scaled(&[wide], 30), chosen(0, 1));
    }

    #[test]
    fn an_ntsc_format_with_its_double_rate_runs_at_the_counterpart() {
        let one = format(1920, 1080, b"420v", &[(29.97, 29.97), (59.94, 59.94)]);
        assert_eq!(scaled(&[one], 30), chosen(0, 0));
        assert_beats(&fixed(1920, 1080, 29.97), &fixed(1920, 1080, 59.94), 30, 0);
        // The counterpart tier across modes: B has neither.
        let a = format(1920, 1080, b"420v", &[(29.97, 29.97), (60.0, 60.0)]);
        assert_beats(&a, &fixed(1920, 1080, 45.0), 30, 0);
    }

    #[test]
    fn just_under_the_counterpart_does_not_reach() {
        assert_beats(&at30(640, 480), &fixed(1920, 1080, 29.96), 30, 0);
    }

    #[test]
    fn the_range_index_counts_nan_ranges() {
        let formats = [format(
            1920,
            1080,
            b"420v",
            &[(f64::NAN, f64::NAN), (30.0, 30.0)],
        )];
        assert_eq!(scaled(&formats, 30), chosen(0, 1));
    }

    #[test]
    fn among_containing_ranges_the_lowest_maximum_wins() {
        let formats = [format(1920, 1080, b"420v", &[(15.0, 60.0), (1.0, 30.0)])];
        assert_eq!(scaled(&formats, 30), chosen(0, 1));
    }

    #[test]
    fn then_the_lower_best_rate_the_rank_and_device_order() {
        assert_beats(&fixed(1920, 1080, 45.0), &fixed(1920, 1080, 60.0), 30, 0);
        let up_to = |max| format(1920, 1080, b"420v", &[(1.0, max)]);
        assert_beats(&up_to(30.0), &up_to(60.0), 30, 0);
        let yuvs = format(1920, 1080, b"yuvs", &[(30.0, 30.0)]);
        assert_beats(&at30(1920, 1080), &yuvs, 30, 0);
        let twins = [at30(1920, 1080), at30(1920, 1080)];
        assert_eq!(scaled(&twins, 30), chosen(0, 0));
    }

    #[test]
    fn the_range_is_the_one_containing_the_rate_else_the_lowest_above_else_the_highest() {
        let ranges = |rates: &[(f64, f64)]| scaled(&[format(1920, 1080, b"420v", rates)], 30);
        let three = [(15.0, 15.0), (30.0, 30.0), (60.0, 60.0)];
        assert_eq!(ranges(&three), chosen(0, 1));
        assert_eq!(ranges(&[(45.0, 45.0), (60.0, 60.0)]), chosen(0, 0));
        assert_eq!(ranges(&[(50.0, 55.0), (45.0, 60.0)]), chosen(0, 1));
        assert_eq!(ranges(&[(5.0, 5.0), (15.0, 15.0)]), chosen(0, 1));
    }

    #[test]
    fn a_nan_range_is_no_range() {
        let nan = format(1920, 1080, b"420v", &[(f64::NAN, f64::NAN)]);
        assert_beats(&fixed(640, 480, 29.97), &nan, 30, 0);
        assert_eq!(scaled(&[nan], 30), refused());
    }

    #[test]
    fn a_half_nan_range_is_no_range() {
        let half = format(1920, 1080, b"420v", &[(1.0, 15.0), (5.0, f64::NAN)]);
        assert_beats(&at30(640, 480), &half, 30, 0);
        assert_eq!(scaled(&[half], 30), chosen(0, 0));
        let other = format(1920, 1080, b"420v", &[(f64::NAN, 60.0), (1.0, 15.0)]);
        assert_eq!(scaled(std::slice::from_ref(&other), 30), chosen(0, 1));
        let key = scaled_key(&other, size(1280, 720), 30.0, 0).unwrap();
        assert_eq!(key.counted, 15.0);
    }

    #[test]
    fn a_counterpart_range_reaches_sixty() {
        let formats = [format(1920, 1080, b"420v", &[(30.0, 59.94)])];
        assert_eq!(scaled(&formats, 60), chosen(0, 0));
    }

    #[test]
    fn only_unranked_codes_is_refused() {
        let formats = [format(1920, 1080, b"xxxx", &[(30.0, 30.0)])];
        assert_eq!(scaled(&formats, 30), refused());
        assert_eq!(scaled(&[], 30), refused());
    }

    #[test]
    fn a_ranked_format_without_a_rate_range_is_never_chosen() {
        let empty = format(1920, 1080, b"420v", &[]);
        assert_beats(&fixed(640, 480, 5.0), &empty, 30, 0);
        assert_eq!(scaled(&[empty], 30), refused());
    }

    #[test]
    fn an_absurd_mode_size_does_not_wrap() {
        // Exactly 16:9 at the largest sides a frame may have: a 32-bit
        // product of either side with the output's would wrap.
        assert_beats(
            &at30(1920, 1080),
            &at30(2_147_483_520, 1_207_959_480),
            30,
            0,
        );
    }

    #[test]
    fn two_absurd_modes_compare_shares_in_128_bits() {
        // Both cover; a 64-bit cross product of their shares would overflow.
        assert_beats(
            &at30(2_147_483_520, 1_207_959_480),
            &at30(2_147_483_520, 1_207_959_482),
            30,
            0,
        );
    }

    // `plan_format`: the crop first, the system's scaling only for a list the
    // crop refuses.

    fn plan(formats: &[DeviceFormat]) -> Result<(Choice, Scaling), StageError> {
        plan_format(formats, size(1280, 720), NonZeroU32::new(30).unwrap(), rank)
    }

    #[test]
    fn a_slow_mode_that_crops_beats_a_fast_mode_that_needs_scaling() {
        let (slow, fast) = (fixed(1280, 720, 15.0), at30(1920, 1080));
        let none = |format| Ok((Choice { format, rate: 0 }, Scaling::None));
        assert_eq!(plan(&[slow.clone(), fast.clone()]), none(0));
        assert_eq!(plan(&[fast, slow]), none(1));
    }

    #[test]
    fn a_list_that_crops_never_scales() {
        let formats = [at30(1920, 1080), at30(1280, 960), at30(640, 480)];
        assert_eq!(
            plan(&formats),
            Ok((Choice { format: 1, rate: 0 }, Scaling::None))
        );
    }

    #[test]
    fn a_1080p_only_list_scales() {
        assert_eq!(
            plan(&[at30(1920, 1080)]),
            Ok((Choice { format: 0, rate: 0 }, Scaling::BySystem))
        );
    }

    #[test]
    fn a_640x480_only_list_enlarges() {
        assert_eq!(
            plan(&[at30(640, 480)]),
            Ok((Choice { format: 0, rate: 0 }, Scaling::BySystem))
        );
    }

    #[test]
    fn both_rules_refusing_is_format_not_offered() {
        let unranked = format(1920, 1080, b"xxxx", &[(30.0, 30.0)]);
        let error = StageError::capture(CaptureErrorKind::FormatNotOffered);
        assert_eq!(plan(&[unranked]), Err(error));
        assert_eq!(plan(&[]), Err(error));
    }

    #[test]
    fn an_odd_output_is_refused_not_scaled() {
        let formats = [at30(1920, 1080), at30(1281, 721)];
        let odd = size(1281, 721);
        let fps = NonZeroU32::new(30).unwrap();
        assert_eq!(
            plan_format(&formats, odd, fps, rank),
            Err(StageError::capture(CaptureErrorKind::FormatNotOffered))
        );
        for odd in [size(1280, 721), size(1281, 720)] {
            assert_eq!(
                plan_format(&formats, odd, fps, rank),
                Err(StageError::capture(CaptureErrorKind::FormatNotOffered))
            );
        }
    }

    #[test]
    fn size_ranks_before_the_rate_tier() {
        assert_beats(&fixed(1920, 1080, 60.0), &at30(1600, 896), 30, 0);
        assert_beats(&fixed(800, 600, 60.0), &at30(640, 360), 30, 0);
    }

    #[test]
    fn ranges_are_ordered_not_validated() {
        let endless = format(1920, 1080, b"420v", &[(1.0, f64::INFINITY)]);
        let finite = format(1920, 1080, b"420v", &[(1.0, 60.0)]);
        assert_beats(&finite, &endless, 30, 0);
        let inverted = format(1920, 1080, b"420v", &[(60.0, 5.0)]);
        assert_eq!(scaled(&[inverted], 30), chosen(0, 0));
    }

    #[test]
    fn a_croppable_mode_without_rate_ranges_lets_another_mode_be_scaled() {
        let formats = [format(1280, 720, b"420v", &[]), at30(1920, 1080)];
        assert_eq!(
            plan(&formats),
            Ok((Choice { format: 1, rate: 0 }, Scaling::BySystem))
        );
    }

    mod properties {
        use proptest::prelude::*;

        use super::*;

        const RATES: [f64; 11] = [
            f64::NAN,
            1.0,
            5.0,
            15.0,
            24.0,
            29.9,
            29.97,
            30.0,
            45.0,
            59.94,
            60.0,
        ];
        const SIZES: [(u32, u32); 9] = [
            (1280, 720),
            (1280, 960),
            (1920, 1080),
            (1440, 1080),
            (640, 480),
            (640, 360),
            (1440, 1440),
            (2560, 810),
            (1281, 720),
        ];
        const CODES: [[u8; 4]; 4] = [*b"420v", *b"yuvs", *b"dmb1", *b"xxxx"];

        fn any_format() -> impl Strategy<Value = DeviceFormat> {
            let range = (
                prop::sample::select(&RATES[..]),
                prop::sample::select(&RATES[..]),
            );
            (
                prop::sample::select(&SIZES[..]),
                prop::sample::select(&CODES[..]),
                prop::collection::vec(range, 0..4),
            )
                .prop_map(|((w, h), code, rates)| format(w, h, &code, &rates))
        }

        fn any_list() -> impl Strategy<Value = Vec<DeviceFormat>> {
            prop::collection::vec(any_format(), 0..6)
        }

        fn no_nan(range: &RateRange) -> bool {
            !range.min_fps.is_nan() && !range.max_fps.is_nan()
        }

        proptest! {
            #[test]
            fn plan_format_agrees_with_choose_format_wherever_it_succeeds(list in any_list()) {
                // Pins the wiring only: no list the crop accepts is scaled.
                if let Ok(choice) = choose(&list, 30) {
                    prop_assert_eq!(plan(&list), Ok((choice, Scaling::None)));
                }
            }

            #[test]
            fn the_scaled_choice_has_the_same_keys_under_any_permutation(
                (list, shuffled) in any_list()
                    .prop_flat_map(|list| (Just(list.clone()), Just(list).prop_shuffle())),
                fps in prop::sample::select(&[30u32, 60][..]),
            ) {
                // Only the key: formats that tie on it may list other
                // ranges (1080p [(1, 60)] against 1080p [(1, 30), (60, 60)]),
                // so the range chosen can differ with the order.
                let asked = f64::from(fps);
                let output = size(1280, 720);
                let chosen = |formats: &[DeviceFormat]| {
                    scaled(formats, fps).ok().map(|choice| {
                        let format = &formats[choice.format];
                        let rank = rank(format.code).unwrap();
                        scaled_key(format, output, asked, rank).unwrap()
                    })
                };
                prop_assert_eq!(chosen(&list), chosen(&shuffled));
            }

            #[test]
            fn a_refused_list_with_a_usable_format_is_scaled_to_a_valid_choice(list in any_list()) {
                if choose(&list, 30).is_ok() {
                    return Ok(());
                }
                let usable = list
                    .iter()
                    .any(|f| rank(f.code).is_some() && f.rates.iter().any(no_nan));
                match plan(&list) {
                    Ok((choice, scaling)) => {
                        prop_assert!(usable);
                        prop_assert_eq!(scaling, Scaling::BySystem);
                        let format = &list[choice.format];
                        prop_assert!(rank(format.code).is_some());
                        prop_assert!(no_nan(&format.rates[choice.rate]));
                    }
                    Err(error) => {
                        prop_assert!(!usable);
                        prop_assert_eq!(error, StageError::capture(CaptureErrorKind::FormatNotOffered));
                    }
                }
            }
        }
    }
}
