// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows backend's choice of a Media Foundation native media type,
//! through the shared [`plan_format`]. Pure and free of `cfg`, so every
//! system builds and tests it; only the Windows backend calls it.
//!
//! A rate is numerator / denominator converted to `f64`, because the shared
//! function compares rates as floats; a type with a zero numerator or
//! denominator carries no rate and is never picked.

use garim_core::{CaptureErrorKind, FrameSize, StageError};

use super::{Scaling, plan_format};
use crate::capture::{CaptureRequest, DeviceFormat, RateRange};

/// The subtypes the backend reads, best first. Motion-JPEG ranks last
/// because the Source Reader must decode it (ADR-0016).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Subtype {
    /// `MFVideoFormat_NV12`: a Y plane, then interleaved UV at half size.
    Nv12,
    /// `MFVideoFormat_YUY2`: packed 4:2:2, Y0 U Y1 V.
    Yuy2,
    /// `MFVideoFormat_MJPG`: Motion-JPEG, decoded by the Source Reader.
    Mjpg,
}

/// One native media type as the Source Reader lists it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct NativeType {
    /// The pixel format (`MF_MT_SUBTYPE`).
    pub(crate) subtype: Subtype,
    /// The picture size (`MF_MT_FRAME_SIZE`).
    pub(crate) size: FrameSize,
    /// `MF_MT_FRAME_RATE`: numerator, denominator (30000/1001 is 29.97).
    pub(crate) rate: (u32, u32),
}

impl Subtype {
    pub(crate) fn code(self) -> [u8; 4] {
        match self {
            Subtype::Nv12 => *b"NV12",
            Subtype::Yuy2 => *b"YUY2",
            Subtype::Mjpg => *b"MJPG",
        }
    }
}

fn rank(code: [u8; 4]) -> Option<u8> {
    match &code {
        b"NV12" => Some(0),
        b"YUY2" => Some(1),
        b"MJPG" => Some(2),
        _ => None,
    }
}

/// What the backend opens for a request.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Plan {
    /// The native type at this index of `types`, delivered as it is (the
    /// camera has a mode that crops to the output).
    Native(usize),
    /// The native type at `native`, which the Source Reader's video
    /// processor is asked to deliver at `ask` (ADR-0017).
    Scaled { native: usize, ask: FrameSize },
}

/// What to open for `request`. When some type crops to the output,
/// [`Plan::Native`] with the index of the type the shared
/// [`choose_format`](super::choose_format) rules choose over one format per
/// subtype and size carrying all of that pair's rates. When some type's
/// rate contains the request (within 0.001 fps): exact size before cropped,
/// then the lower rate, then NV12, YUY2, MJPG. When none does: exact size
/// before cropped, then the subtype, and within that format the *highest*
/// rate, not the nearest (60 is opened for 30 over 15).
///
/// When no type crops to the output, [`Plan::Scaled`] with the type the
/// shared [`plan_format`] chooses to scale and the size [`covering_size`]
/// gives for it.
///
/// A type with an odd side is dropped before anything is chosen: the
/// conversion cannot read it, so it is never opened, scaled or not.
///
/// The result does not depend on the order `types` is listed in: formats
/// are put in (subtype, width, height) order and rates in ascending order
/// before the shared function's device-order tie-break sees them, so a
/// tie between two cropped sizes goes to the narrower, then the shorter.
///
/// Fails with `capture(FormatNotOffered)` (`Restart`) when no type
/// qualifies, when the output has an odd side, or when the type to scale
/// has no covering size. Allocates; runs at open, never per frame.
pub(crate) fn plan(types: &[NativeType], request: &CaptureRequest) -> Result<Plan, StageError> {
    let not_offered = || StageError::capture(CaptureErrorKind::FormatNotOffered);
    let (formats, origin) = formats_of(types);
    let (choice, scaling) = plan_format(&formats, request.output_size, request.fps, rank)?;
    let native = (origin.get(choice.format))
        .and_then(|indices| indices.get(choice.rate))
        .copied()
        .ok_or_else(not_offered)?;
    match scaling {
        Scaling::None => Ok(Plan::Native(native)),
        Scaling::BySystem => {
            let ask = (types.get(native))
                .and_then(|chosen| covering_size(chosen.size, request.output_size))
                .ok_or_else(not_offered)?;
            Ok(Plan::Scaled { native, ask })
        }
    }
}

/// One format per (subtype, size) of the even types with a rate, in
/// (subtype, width, height) order with rates ascending, and for each
/// (format, rate) the index in `types` it came from.
fn formats_of(types: &[NativeType]) -> (Vec<DeviceFormat>, Vec<Vec<usize>>) {
    let even = |size: FrameSize| size.width().is_multiple_of(2) && size.height().is_multiple_of(2);
    let mut order: Vec<(usize, f64)> = (types.iter().enumerate())
        .filter(|(_, native)| even(native.size))
        .filter_map(|(index, native)| Some((index, fps_of(native.rate)?)))
        .collect();
    order.sort_by(|&(a, a_fps), &(b, b_fps)| {
        let key = |native: &NativeType| (native.subtype, native.size.width(), native.size.height());
        (key(&types[a]).cmp(&key(&types[b])))
            .then(a_fps.total_cmp(&b_fps))
            .then(types[a].rate.cmp(&types[b].rate))
    });
    let mut formats: Vec<DeviceFormat> = Vec::new();
    let mut origin: Vec<Vec<usize>> = Vec::new();
    for (index, fps) in order {
        let native = &types[index];
        let code = native.subtype.code();
        let same = |format: &DeviceFormat| format.code == code && format.size == native.size;
        if !formats.last().is_some_and(same) {
            formats.push(DeviceFormat {
                size: native.size,
                code,
                rates: Vec::new(),
            });
            origin.push(Vec::new());
        }
        if let (Some(format), Some(indices)) = (formats.last_mut(), origin.last_mut()) {
            format.rates.push(RateRange {
                min_fps: fps,
                max_fps: fps,
            });
            indices.push(index);
        }
    }
    (formats, origin)
}

/// The size to ask the Source Reader's video processor for, so that the
/// centred crop of `output`'s size from what it delivers out of a
/// `mode`-sized picture holds no padding.
///
/// The processor keeps the picture's proportions: it fills one side of the
/// asked size and pads the other. With `e` the exact length the picture
/// takes on the padded side and `L = asked - e`, it pads `2 * floor((L + 2)
/// / 4)` pixels before (left or top) and `2 * floor((L + 3) / 4)` after
/// (right or bottom); a side short of `e` by under one pixel is not padded.
/// Measured on Windows 11 build 26300, ARM64, with the software video
/// processor and files as sources.
///
/// The side on which the picture, scaled to cover `output`, meets the
/// output exactly is asked at the output's length; the other side at the
/// even length nearest `e` whose padding lies outside the crop (the
/// smaller on a tie). Such a length always exists: the even length at or
/// above `e` is one.
///
/// `None` when either size has an odd side, or the result does not fit a
/// [`FrameSize`]. Pure; runs at open.
pub(crate) fn covering_size(mode: FrameSize, output: FrameSize) -> Option<FrameSize> {
    // Every side is at most `i32::MAX` (`FrameSize`), so a product of two
    // sides is below 2^62 and a product of three below 2^93: u128 is exact.
    let (w, h) = (u128::from(mode.width()), u128::from(mode.height()));
    let (out_w, out_h) = (u128::from(output.width()), u128::from(output.height()));
    if [w, h, out_w, out_h].iter().any(|side| side % 2 == 1) {
        return None;
    }
    let width_decides = out_w * h >= out_h * w;
    let (decided, other, p, q) = if width_decides {
        (out_w, out_h, h * out_w, w)
    } else {
        (out_h, out_w, w * out_h, h)
    };
    let asked = u32::try_from(nearest_clean_length(decided, other, p, q)?).ok()?;
    let (width, height) = if width_decides {
        (output.width(), asked)
    } else {
        (asked, output.height())
    };
    FrameSize::new(width, height).ok()
}

/// The even length at least `other` nearest the exact fitted length
/// `p / q` that [`is_clean`] accepts, the smaller on a tie. Only lengths
/// from two even steps below `p / q` up to the even length at or above it
/// are tried: that even length is always accepted, and every larger one
/// is farther from `p / q`.
fn nearest_clean_length(decided: u128, other: u128, p: u128, q: u128) -> Option<u128> {
    let floor_even = (p / q) & !1;
    let ceil = p.div_ceil(q);
    let ceil_even = ceil + ceil % 2;
    let low = other.max(floor_even.saturating_sub(2));
    // `other` and `floor_even` are even, so every step stays even; on equal
    // distance `min_by_key` keeps the first, the smaller.
    (low..=ceil_even)
        .step_by(2)
        .filter(|&asked| is_clean(asked, decided, p, q))
        .min_by_key(|&asked| (asked * q).abs_diff(p))
}

/// Whether the processor's padding for an asked length `asked` (at least
/// the output's length on that side) against the exact fitted length
/// `p / q` lies outside the centred crop; `decided` is the length of the
/// side asked at the output's.
///
/// A length at or above `p / q` is only ever the even length at or above
/// it, whose leftover is under 2: its padding is 0 before and at most 2
/// after the picture, and the centred crop removes at least 2 pixels from
/// that side whenever the asked length exceeds the output's, so it is
/// always clean.
fn is_clean(asked: u128, decided: u128, p: u128, q: u128) -> bool {
    // Below `p / q` the decided side comes up short by
    // `decided * (1 - asked * q / p)` and is padded unless that is under
    // one pixel; that padding is all in the crop.
    asked * q >= p || decided * (p - asked * q) < p
}

/// `MF_MT_FRAME_RATE` as frames per second, or `None` for a zero
/// numerator or denominator.
pub(crate) fn fps_of((numerator, denominator): (u32, u32)) -> Option<f64> {
    (numerator != 0 && denominator != 0).then(|| f64::from(numerator) / f64::from(denominator))
}

#[cfg(test)]
mod tests {
    use std::num::{NonZeroU8, NonZeroU32};

    use proptest::prelude::*;

    use super::Subtype::{Mjpg, Nv12, Yuy2};
    use super::*;
    use crate::capture::WhenGone;
    use crate::convert::centred_crop;

    /// (width, height).
    type Sides = (u32, u32);

    fn native(subtype: Subtype, width: u32, height: u32, rate: (u32, u32)) -> NativeType {
        NativeType {
            subtype,
            size: size(width, height),
            rate,
        }
    }

    fn size(width: u32, height: u32) -> FrameSize {
        FrameSize::new(width, height).unwrap()
    }

    fn request(fps: u32) -> CaptureRequest {
        CaptureRequest {
            output_size: size(1280, 720),
            fps: NonZeroU32::new(fps).unwrap(),
            consumers: NonZeroU8::new(2).unwrap(),
            when_gone: WhenGone::OpenDefault,
        }
    }

    #[test]
    fn table_of_native_types_plans_as_the_shared_rules_say() {
        let cases: &[(&str, &[NativeType], u32, Option<Plan>)] = &[
            (
                "4:3 camera for a 16:9 output is a crop, not refused",
                &[native(Nv12, 1280, 960, (30, 1))],
                30,
                Some(Plan::Native(0)),
            ),
            (
                "exact uncompressed at the rate beats a crop and Motion-JPEG",
                &[
                    native(Nv12, 1280, 960, (30, 1)),
                    native(Mjpg, 1280, 720, (30, 1)),
                    native(Yuy2, 1280, 720, (30, 1)),
                ],
                30,
                Some(Plan::Native(2)),
            ),
            (
                "NV12 before YUY2 before MJPG at equal size and rate",
                &[
                    native(Mjpg, 1280, 720, (30, 1)),
                    native(Yuy2, 1280, 720, (30, 1)),
                    native(Nv12, 1280, 720, (30, 1)),
                ],
                30,
                Some(Plan::Native(2)),
            ),
            (
                "YUY2 before MJPG",
                &[
                    native(Mjpg, 1280, 720, (30, 1)),
                    native(Yuy2, 1280, 720, (30, 1)),
                ],
                30,
                Some(Plan::Native(1)),
            ),
            (
                "a size offered as Motion-JPEG alone",
                &[
                    native(Nv12, 640, 480, (30, 1)),
                    native(Mjpg, 1280, 720, (30, 1)),
                ],
                30,
                Some(Plan::Native(1)),
            ),
            (
                "rate is numerator over denominator: 30030/1001 contains 30",
                &[
                    native(Nv12, 1280, 720, (60, 1)),
                    native(Yuy2, 1280, 720, (30030, 1001)),
                ],
                30,
                Some(Plan::Native(1)),
            ),
            (
                "zero denominator or numerator is never picked",
                &[
                    native(Nv12, 1280, 720, (30, 0)),
                    native(Nv12, 1280, 720, (0, 1)),
                    native(Mjpg, 1280, 720, (15, 1)),
                ],
                30,
                Some(Plan::Native(2)),
            ),
            (
                "odd sizes are never picked, not even to scale",
                &[
                    native(Nv12, 1281, 720, (30, 1)),
                    native(Nv12, 1280, 721, (30, 1)),
                ],
                30,
                None,
            ),
            ("no types", &[], 30, None),
            (
                "no size crops to the output: the covering mode is scaled",
                &[
                    native(Nv12, 640, 480, (30, 1)),
                    native(Yuy2, 1920, 800, (30, 1)),
                ],
                30,
                Some(Plan::Scaled {
                    native: 1,
                    ask: size(1728, 720),
                }),
            ),
        ];
        for (name, types, fps, expected) in cases {
            assert_eq!(plan(types, &request(*fps)).ok(), *expected, "{name}");
        }
    }

    #[test]
    fn ntsc_rate_30000_over_1001_reads_as_29_97() {
        // nokhwa keeps the denominator and records this rate as 0 (P4).
        let fps = fps_of((30000, 1001)).unwrap();
        assert!((fps - 29.97).abs() < 0.001, "{fps}");
        assert_eq!(fps_of((30, 0)), None);
        assert_eq!(fps_of((0, 1)), None);
    }

    /// What `plan` chose, as a type, scaled or not, so two listing orders
    /// compare.
    fn picked(types: &[NativeType], fps: u32) -> Option<(NativeType, Option<FrameSize>)> {
        match plan(types, &request(fps)).ok()? {
            Plan::Native(index) => Some((types[index], None)),
            Plan::Scaled { native, ask } => Some((types[native], Some(ask))),
        }
    }

    #[test]
    fn ntsc_only_camera_picks_29_97_over_15() {
        let ntsc = native(Nv12, 1280, 720, (30000, 1001));
        let fifteen = native(Nv12, 1280, 720, (15, 1));
        assert_eq!(picked(&[ntsc, fifteen], 30), Some((ntsc, None)));
        assert_eq!(picked(&[fifteen, ntsc], 30), Some((ntsc, None)));
    }

    #[test]
    fn sixty_and_fifteen_for_thirty() {
        // No rate contains 30: the highest rate of the format, not the nearest.
        let sixty = native(Nv12, 1280, 720, (60, 1));
        let fifteen = native(Nv12, 1280, 720, (15, 1));
        assert_eq!(picked(&[sixty, fifteen], 30), Some((sixty, None)));
        assert_eq!(picked(&[fifteen, sixty], 30), Some((sixty, None)));
    }

    #[test]
    fn requested_rate_comes_before_exact_size_and_subtype() {
        let exact_slow = native(Nv12, 1280, 720, (15, 1));
        let cropped = native(Nv12, 1280, 960, (30, 1));
        let mjpg = native(Mjpg, 1280, 720, (30, 1));
        assert_eq!(picked(&[exact_slow, cropped], 30), Some((cropped, None)));
        assert_eq!(picked(&[exact_slow, mjpg], 30), Some((mjpg, None)));
    }

    #[test]
    fn no_qualifying_type_is_format_not_offered_with_restart() {
        let types = [
            native(Nv12, 640, 480, (0, 1)),
            native(Yuy2, 1920, 1080, (30, 0)),
            native(Mjpg, 1281, 721, (30, 1)),
        ];
        let error = plan(&types, &request(30)).unwrap_err();
        assert_eq!(
            error,
            StageError::capture(garim_core::CaptureErrorKind::FormatNotOffered)
        );
        assert_eq!(error.recovery, garim_core::Recovery::Restart);
    }

    #[test]
    fn plan_scales_a_camera_with_only_1080p_modes() {
        // 1920x1080 is larger than 1280x720 on both sides, so it is no crop.
        let types = [
            native(Nv12, 1920, 1080, (30, 1)),
            native(Mjpg, 1920, 1080, (30, 1)),
        ];
        let ask = size(1280, 720);
        assert_eq!(
            plan(&types, &request(30)),
            Ok(Plan::Scaled { native: 0, ask })
        );
    }

    #[test]
    fn plan_scales_a_camera_with_only_4_3_modes() {
        let types = [native(Yuy2, 640, 480, (30, 1))];
        let ask = size(1280, 960);
        assert_eq!(
            plan(&types, &request(30)),
            Ok(Plan::Scaled { native: 0, ask })
        );
    }

    #[test]
    fn plan_prefers_a_mode_that_crops() {
        let types = [
            native(Nv12, 1920, 1080, (30, 1)),
            native(Nv12, 1280, 720, (30, 1)),
        ];
        assert_eq!(plan(&types, &request(30)), Ok(Plan::Native(1)));
    }

    #[test]
    fn plan_refuses_an_odd_output() {
        let types = [native(Nv12, 1920, 1080, (30, 1))];
        let odd = CaptureRequest {
            output_size: size(1280, 721),
            ..request(30)
        };
        assert!(plan(&types, &odd).is_err());
    }

    #[test]
    fn covering_size_for_common_modes() {
        let to_720p: &[(Sides, Sides)] = &[
            ((640, 480), (1280, 960)),
            ((800, 600), (1280, 960)),
            ((960, 720), (1280, 960)),
            ((1024, 768), (1280, 960)),
            ((1440, 1080), (1280, 960)),
            ((320, 240), (1280, 960)),
            ((160, 120), (1280, 960)),
            ((1920, 1200), (1280, 800)),
            ((2560, 1080), (1706, 720)),
            ((1366, 768), (1280, 720)),
            ((1360, 768), (1280, 724)),
            ((1362, 768), (1280, 722)),
            ((1364, 768), (1280, 722)),
            ((1368, 768), (1282, 720)),
            ((848, 480), (1280, 724)),
            ((854, 480), (1280, 720)),
            ((864, 480), (1296, 720)),
            ((960, 544), (1280, 726)),
            ((1920, 1088), (1280, 726)),
            ((1024, 580), (1280, 726)),
            ((1600, 896), (1286, 720)),
            ((1602, 900), (1282, 720)),
            ((352, 288), (1280, 1048)),
            ((176, 144), (1280, 1048)),
            ((3840, 1080), (2560, 720)),
            ((3842, 960), (2882, 720)),
            ((1920, 600), (2304, 720)),
            ((720, 1280), (1280, 2276)),
            ((1080, 1920), (1280, 2276)),
        ];
        for &((w, h), (aw, ah)) in to_720p {
            let asked = covering_size(size(w, h), size(1280, 720));
            assert_eq!(asked, Some(size(aw, ah)), "{w}x{h}");
        }
    }

    #[test]
    fn short_by_exactly_one_pixel_counts_as_padded() {
        // Asked at 1280x720, the width would come up short by exactly one
        // pixel: 1280 * (1440 * 1280 - 720 * 2558) / (1440 * 1280) = 1.
        // Short by exactly one pixel counts as padded, so the next even
        // height is asked. The boundary itself was not measured: 0.96 of a
        // pixel short is not padded (1600x896 asked at 1284x720) and 1.25
        // is (1364x768 asked at 1280x720).
        assert_eq!(
            covering_size(size(2558, 1440), size(1280, 720)),
            Some(size(1280, 722))
        );
    }

    #[test]
    fn covering_size_refuses_odd_sides() {
        let output = size(1280, 720);
        assert_eq!(covering_size(size(641, 480), output), None);
        assert_eq!(covering_size(size(640, 481), output), None);
        assert_eq!(covering_size(size(640, 480), size(1281, 720)), None);
        assert_eq!(covering_size(size(640, 480), size(1280, 721)), None);
    }

    #[test]
    fn covering_size_refuses_a_result_too_large() {
        // The fitted height is 2^30 * 4096 / 2 = 2^41, past `i32::MAX`.
        assert_eq!(covering_size(size(2, 1 << 30), size(4096, 2)), None);
    }

    /// The processor's padding on the side that does not fill, for an asked
    /// length `a` at least the exact fitted length `p / q`: (near, far).
    fn padding(a: u128, p: u128, q: u128) -> (u128, u128) {
        let leftover = a * q - p;
        let near = 2 * ((leftover + 2 * q) / (4 * q));
        let far = 2 * ((leftover + 3 * q) / (4 * q));
        (near, far)
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Side {
        Width,
        Height,
    }

    /// Which side of `asked` the processor pads when it fits `mode` into
    /// it, and by how much (near, far).
    fn padding_of(mode: FrameSize, asked: FrameSize) -> (Side, u128, u128) {
        let (w, h) = (u128::from(mode.width()), u128::from(mode.height()));
        let (aw, ah) = (u128::from(asked.width()), u128::from(asked.height()));
        if aw * h >= ah * w {
            let (near, far) = padding(aw, w * ah, h);
            (Side::Width, near, far)
        } else {
            let (near, far) = padding(ah, h * aw, w);
            (Side::Height, near, far)
        }
    }

    #[test]
    fn the_processor_s_padding_matches_the_measured_cells() {
        use Side::{Height, Width};
        let cells: &[(Sides, Sides, Option<Side>, u128, u128)] = &[
            ((1364, 768), (1280, 720), Some(Width), 0, 2),
            ((1360, 768), (1280, 720), Some(Width), 2, 4),
            ((1362, 768), (1280, 720), Some(Width), 2, 2),
            ((1920, 1200), (1280, 798), Some(Width), 2, 2),
            ((1920, 1200), (1280, 802), Some(Height), 2, 2),
            ((864, 480), (1294, 720), Some(Height), 0, 2),
            ((352, 288), (1280, 1046), Some(Width), 0, 2),
            ((352, 288), (1280, 1050), Some(Height), 2, 2),
            ((1364, 768), (1280, 722), Some(Height), 0, 2),
            ((1360, 768), (1280, 724), Some(Height), 0, 2),
            ((2560, 1080), (1708, 720), Some(Width), 0, 2),
            ((3840, 1080), (2562, 720), Some(Width), 2, 2),
            ((640, 480), (1280, 960), None, 0, 0),
            ((2560, 1080), (1706, 720), None, 0, 0),
            ((1366, 768), (1280, 720), None, 0, 0),
            ((1600, 896), (1286, 720), None, 0, 0),
            ((3842, 960), (2882, 720), None, 0, 0),
        ];
        for &((w, h), (aw, ah), side, near, far) in cells {
            let (padded, got_near, got_far) = padding_of(size(w, h), size(aw, ah));
            assert_eq!((got_near, got_far), (near, far), "{w}x{h} at {aw}x{ah}");
            if let Some(side) = side {
                assert_eq!(padded, side, "{w}x{h} at {aw}x{ah}");
            }
        }
    }

    /// Whether the padding the processor puts into `asked` from `mode` lies
    /// outside the centred crop of `output`, by that crop's own offset.
    fn crop_is_clean(mode: FrameSize, asked: FrameSize, output: FrameSize) -> bool {
        let Some(offset) = centred_crop(asked, output) else {
            return false;
        };
        let (side, near, far) = padding_of(mode, asked);
        let (start, extra) = match side {
            Side::Width => (offset.x, asked.width() - output.width()),
            Side::Height => (offset.y, asked.height() - output.height()),
        };
        let (start, extra) = (u128::from(start), u128::from(extra));
        near <= start && far <= extra - start
    }

    /// Every even asked length from the output's up to well past the fitted
    /// one, the clean ones kept, the nearest to the fitted length taken.
    fn covering_by_brute_force(mode: FrameSize, output: FrameSize) -> Option<FrameSize> {
        let (w, h) = (u64::from(mode.width()), u64::from(mode.height()));
        let (ow, oh) = (u64::from(output.width()), u64::from(output.height()));
        let width_fills = ow * h >= oh * w;
        let (from, p, q) = if width_fills {
            (oh, h * ow, w)
        } else {
            (ow, w * oh, h)
        };
        let to = p.div_ceil(q).next_multiple_of(2) + 40;
        let mut best: Option<(u64, u64)> = None;
        for length in (from..=to).step_by(2) {
            let (width, height) = if width_fills {
                (ow, length)
            } else {
                (length, oh)
            };
            let asked = size(u32::try_from(width).ok()?, u32::try_from(height).ok()?);
            let distance = (length * q).abs_diff(p);
            if crop_is_clean(mode, asked, output) && best.is_none_or(|(_, d)| distance < d) {
                best = Some((length, distance));
            }
        }
        let (length, _) = best?;
        let (width, height) = if width_fills {
            (ow, length)
        } else {
            (length, oh)
        };
        Some(size(
            u32::try_from(width).ok()?,
            u32::try_from(height).ok()?,
        ))
    }

    /// Whether `native` may be picked at all for a 1280x720 output.
    fn qualifies(native: &NativeType) -> bool {
        has_rate(native) && centred_crop(native.size, request(30).output_size).is_some()
    }

    fn has_rate(native: &NativeType) -> bool {
        let (numerator, denominator) = native.rate;
        numerator != 0 && denominator != 0
    }

    fn is_even(size: FrameSize) -> bool {
        size.width().is_multiple_of(2) && size.height().is_multiple_of(2)
    }

    fn any_native(rate: impl Strategy<Value = (u32, u32)>) -> impl Strategy<Value = NativeType> {
        let subtype = prop_oneof![Just(Nv12), Just(Yuy2), Just(Mjpg)];
        let side = prop_oneof![Just(720u32), Just(1280), Just(960), Just(1920), 1u32..2000];
        (subtype, side.clone(), side, rate)
            .prop_map(|(subtype, width, height, rate)| native(subtype, width, height, rate))
    }

    fn even_side(max: u32) -> impl Strategy<Value = u32> {
        (1..=max / 2).prop_map(|half| half * 2)
    }

    proptest! {
        #[test]
        fn covering_size_crops_to_the_output(
            (w, h) in (even_side(8192), even_side(8192)),
            (ow, oh) in (even_side(4096), even_side(4096)),
        ) {
            let (mode, output) = (size(w, h), size(ow, oh));
            let asked = covering_size(mode, output);
            prop_assert!(asked.is_some());
            let Some(asked) = asked else { return Ok(()) };
            prop_assert!(centred_crop(asked, output).is_some());
            prop_assert!(asked.width() == ow || asked.height() == oh);
            prop_assert!(crop_is_clean(mode, asked, output));
            prop_assert_eq!(Some(asked), covering_by_brute_force(mode, output));
        }

        #[test]
        fn plan_never_panics_and_answers_a_qualifying_type(
            types in prop::collection::vec(any_native((0u32..120_001, 0u32..1002)), 0..8),
            fps in 1u32..121,
        ) {
            let output = request(fps).output_size;
            match plan(&types, &request(fps)) {
                Ok(Plan::Native(index)) => {
                    prop_assert!(index < types.len());
                    prop_assert!(qualifies(&types[index]));
                }
                Ok(Plan::Scaled { native, ask }) => {
                    prop_assert!(native < types.len());
                    prop_assert!(has_rate(&types[native]) && is_even(types[native].size));
                    prop_assert!(!types.iter().any(qualifies));
                    prop_assert!(centred_crop(ask, output).is_some());
                }
                Err(_) => {
                    let even_with_rate = |native: &NativeType| has_rate(native) && is_even(native.size);
                    prop_assert!(!types.iter().any(even_with_rate));
                }
            }
        }

        #[test]
        fn plan_does_not_depend_on_listing_order(
            (types, shuffled) in prop::collection::vec(
                any_native((0u32..121, prop_oneof![Just(0u32), Just(1), Just(2), Just(1001)])),
                0..8,
            )
            .prop_flat_map(|types| (Just(types.clone()), Just(types).prop_shuffle())),
            fps in 1u32..121,
        ) {
            prop_assert_eq!(picked(&types, fps), picked(&shuffled, fps));
        }

        #[test]
        fn exact_uncompressed_type_at_the_requested_rate_always_wins(
            // Whole rates only: a rate within `RATE_EPSILON` below the request
            // (29999/1000 for 30) has the lower maximum and rightly wins.
            mut types in prop::collection::vec(any_native((0u32..121, 0u32..2)), 0..8),
            at in 0usize..8,
            yuy2 in any::<bool>(),
            fps in 1u32..121,
        ) {
            let subtype = if yuy2 { Yuy2 } else { Nv12 };
            let at = at.min(types.len());
            types.insert(at, native(subtype, 1280, 720, (fps, 1)));
            let chosen = plan(&types, &request(fps));
            let Ok(Plan::Native(index)) = chosen else {
                return Err(TestCaseError::fail(format!("{chosen:?}")));
            };
            let picked = types[index];
            prop_assert_eq!(picked.size, request(fps).output_size);
            prop_assert_ne!(picked.subtype, Mjpg);
            prop_assert!(picked.subtype == Nv12 || subtype == Yuy2);
        }
    }
}
