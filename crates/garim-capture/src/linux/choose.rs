// SPDX-License-Identifier: GPL-3.0-or-later
//! Which listed mode to open, through the shared
//! [`crate::choose::choose_format`], with YUYV ranked above Motion-JPEG:
//! YUYV needs no decode, and the shared rule's rate filter already keeps a
//! slow YUYV mode from answering a request Motion-JPEG reaches (plan,
//! warning 4). Every other code is listed but never chosen. Pure and safe.

use std::num::NonZeroU32;

use garim_core::{CaptureErrorKind, FrameSize, StageError};

use super::nodes::Mode;
use super::sys::{Fract, PIX_FMT_MJPEG, PIX_FMT_YUYV};
use crate::capture::{DeviceFormat, RateRange};

/// The mode to open: its pixel format, size and frame interval.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Chosen {
    pub(crate) pixel_format: u32,
    pub(crate) size: FrameSize,
    pub(crate) interval: Fract,
}

/// `mode` as the capture trait lists formats: the code as the four bytes
/// of the V4L2 fourcc, one single-rate range per interval.
pub(crate) fn device_format(mode: &Mode) -> DeviceFormat {
    let rate = |interval: &Fract| {
        let fps = f64::from(interval.denominator) / f64::from(interval.numerator);
        RateRange {
            min_fps: fps,
            max_fps: fps,
        }
    };
    DeviceFormat {
        size: mode.size,
        code: mode.pixel_format.to_le_bytes(),
        rates: mode.intervals.iter().map(rate).collect(),
    }
}

/// YUYV before Motion-JPEG; any other code is never chosen.
fn rank(code: [u8; 4]) -> Option<u8> {
    match u32::from_le_bytes(code) {
        PIX_FMT_YUYV => Some(0),
        PIX_FMT_MJPEG => Some(1),
        _ => None,
    }
}

/// The mode for `output` at `fps`. Fails with `capture(FormatNotOffered)`
/// (`Restart`) when no YUYV or Motion-JPEG mode with an interval crops to
/// `output`. Allocates; runs at open, never per frame.
pub(crate) fn choose_mode(
    modes: &[Mode],
    output: FrameSize,
    fps: NonZeroU32,
) -> Result<Chosen, StageError> {
    let formats: Vec<DeviceFormat> = modes.iter().map(device_format).collect();
    let choice = crate::choose::choose_format(&formats, output, fps, rank)?;
    // The indices are into `formats`, built one to one from `modes`.
    let mode = modes.get(choice.format);
    let interval = mode.and_then(|mode| mode.intervals.get(choice.rate));
    match (mode, interval) {
        (Some(mode), Some(&interval)) => Ok(Chosen {
            pixel_format: mode.pixel_format,
            size: mode.size,
            interval,
        }),
        _ => Err(StageError::capture(CaptureErrorKind::FormatNotOffered)),
    }
}

#[cfg(test)]
mod tests {
    use garim_core::{CaptureErrorKind, Recovery};
    use proptest::prelude::*;

    use super::*;

    fn size(width: u32, height: u32) -> FrameSize {
        FrameSize::new(width, height).unwrap()
    }

    /// A mode at `width`x`height` whose intervals are `1/fps` each.
    fn mode(pixel_format: u32, width: u32, height: u32, fps: &[u32]) -> Mode {
        Mode {
            pixel_format,
            size: size(width, height),
            intervals: (fps.iter())
                .map(|&denominator| Fract {
                    numerator: 1,
                    denominator,
                })
                .collect(),
        }
    }

    fn choose(modes: &[Mode], fps: u32) -> Result<Chosen, StageError> {
        choose_mode(modes, size(1280, 720), NonZeroU32::new(fps).unwrap())
    }

    fn chosen(pixel_format: u32, width: u32, height: u32, fps: u32) -> Result<Chosen, StageError> {
        Ok(Chosen {
            pixel_format,
            size: size(width, height),
            interval: Fract {
                numerator: 1,
                denominator: fps,
            },
        })
    }

    #[test]
    fn device_format_carries_the_fourcc_and_one_rate_per_interval() {
        let ntsc = Fract {
            numerator: 1001,
            denominator: 30000,
        };
        let listed = Mode {
            pixel_format: PIX_FMT_MJPEG,
            size: size(1280, 720),
            intervals: vec![ntsc],
        };
        let format = device_format(&listed);
        assert_eq!(format.code, *b"MJPG");
        assert_eq!(format.size, size(1280, 720));
        let fps = 30000.0 / 1001.0;
        let rates = [RateRange {
            min_fps: fps,
            max_fps: fps,
        }];
        assert_eq!(format.rates, rates);
    }

    #[test]
    fn yuyv_wins_a_tie_with_motion_jpeg() {
        let modes = [
            mode(PIX_FMT_MJPEG, 1280, 720, &[30]),
            mode(PIX_FMT_YUYV, 1280, 720, &[30]),
        ];
        assert_eq!(choose(&modes, 30), chosen(PIX_FMT_YUYV, 1280, 720, 30));
    }

    #[test]
    fn motion_jpeg_wins_when_only_it_reaches_the_rate() {
        // A USB webcam: 1280x720 YUYV at 10 fps, Motion-JPEG at 30.
        let modes = [
            mode(PIX_FMT_YUYV, 1280, 720, &[10, 5]),
            mode(PIX_FMT_MJPEG, 1280, 720, &[30, 15]),
        ];
        assert_eq!(choose(&modes, 30), chosen(PIX_FMT_MJPEG, 1280, 720, 30));
    }

    #[test]
    fn the_interval_chosen_is_the_one_containing_the_rate() {
        let modes = [mode(PIX_FMT_YUYV, 1280, 720, &[60, 30, 15])];
        assert_eq!(choose(&modes, 30), chosen(PIX_FMT_YUYV, 1280, 720, 30));
    }

    #[test]
    fn other_codes_are_never_chosen() {
        let modes = [mode(u32::from_le_bytes(*b"NV12"), 1280, 720, &[30])];
        let error = choose(&modes, 30).unwrap_err();
        assert_eq!(
            error,
            StageError::capture(CaptureErrorKind::FormatNotOffered)
        );
        assert_eq!(error.recovery, Recovery::Restart);
    }

    #[test]
    fn nothing_listed_is_format_not_offered() {
        let error = StageError::capture(CaptureErrorKind::FormatNotOffered);
        assert_eq!(choose(&[], 30), Err(error));
        let no_interval = [mode(PIX_FMT_YUYV, 1280, 720, &[])];
        assert_eq!(choose(&no_interval, 30), Err(error));
    }

    fn any_mode() -> impl Strategy<Value = Mode> {
        let code = prop::sample::select(vec![PIX_FMT_YUYV, PIX_FMT_MJPEG, 0x3231_564e]);
        let sizes = vec![
            (640, 480),
            (1280, 720),
            (1280, 960),
            (1920, 1080),
            (320, 240),
        ];
        let fps = prop::collection::vec(1u32..=60, 0..4);
        (code, prop::sample::select(sizes), fps)
            .prop_map(|(code, (width, height), fps)| mode(code, width, height, &fps))
    }

    proptest! {
        #[test]
        fn the_choice_is_a_listed_yuyv_or_mjpeg_mode_or_none_qualifies(
            modes in prop::collection::vec(any_mode(), 0..6),
            fps in 1u32..=60,
        ) {
            let output = size(1280, 720);
            match choose_mode(&modes, output, NonZeroU32::new(fps).unwrap()) {
                Ok(chosen) => {
                    prop_assert!(modes.iter().any(|mode| mode.pixel_format == chosen.pixel_format
                        && mode.size == chosen.size
                        && mode.intervals.contains(&chosen.interval)));
                    prop_assert!([PIX_FMT_YUYV, PIX_FMT_MJPEG].contains(&chosen.pixel_format));
                }
                Err(error) => {
                    prop_assert_eq!(error, StageError::capture(CaptureErrorKind::FormatNotOffered));
                    let qualifies = |mode: &Mode| {
                        [PIX_FMT_YUYV, PIX_FMT_MJPEG].contains(&mode.pixel_format)
                            && !mode.intervals.is_empty()
                            && crate::convert::centred_crop(mode.size, output).is_some()
                    };
                    prop_assert!(!modes.iter().any(qualifies));
                }
            }
        }
    }
}
