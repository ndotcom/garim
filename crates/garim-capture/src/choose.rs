// SPDX-License-Identifier: GPL-3.0-or-later
//! Which device format to open, shared by the backends: the size, code and
//! rate rules, with each backend passing the ranking of its own pixel
//! format codes. Pure and safe; it runs at open, never per frame.

use std::num::NonZeroU32;

use garim_core::{CaptureErrorKind, FrameSize, StageError};

use crate::capture::DeviceFormat;
use crate::convert::centred_crop;

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the Windows backend calls it from step D of A6 task 3"
    )
)]
mod media_foundation;

/// Two rates closer than this are the same rate (Chromium's
/// `kFrameRateEpsilon`, `video_capture_device_avfoundation_mac.mm`): a
/// device lists 30 as 30.000030518.
const RATE_EPSILON: f64 = 0.001;

/// The device format to open and, within it, the rate range to set.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Choice {
    /// Index into the formats given to [`choose_format`].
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
}
