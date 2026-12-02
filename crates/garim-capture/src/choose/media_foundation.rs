// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows backend's choice of a Media Foundation native media type,
//! through the shared [`choose_format`]. Pure and free of `cfg`, so every
//! system builds and tests it; only the Windows backend calls it.
//!
//! A rate is numerator / denominator converted to `f64`, because the shared
//! function compares rates as floats; a type with a zero numerator or
//! denominator carries no rate and is never picked.

use garim_core::{CaptureErrorKind, FrameSize, StageError};

use super::choose_format;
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

/// The index in `types` of the type to open for `request`, by the shared
/// [`choose_format`] rules over one format per subtype and size carrying
/// all of that pair's rates. When some type's rate contains the request
/// (within 0.001 fps): exact size before cropped, then the lower rate,
/// then NV12, YUY2, MJPG. When none does: exact size before cropped, then
/// the subtype, and within that format the *highest* rate, not the
/// nearest (60 is opened for 30 over 15).
///
/// The result does not depend on the order `types` is listed in: formats
/// are put in (subtype, width, height) order and rates in ascending order
/// before the shared function's device-order tie-break sees them, so a
/// tie between two cropped sizes goes to the narrower, then the shorter.
///
/// Fails with `capture(FormatNotOffered)` (`Restart`) when no type
/// qualifies. Allocates; runs at open, never per frame.
pub(crate) fn pick(types: &[NativeType], request: &CaptureRequest) -> Result<usize, StageError> {
    let mut order: Vec<(usize, f64)> = (types.iter().enumerate())
        .filter_map(|(index, native)| Some((index, fps_of(native.rate)?)))
        .collect();
    order.sort_by(|&(a, a_fps), &(b, b_fps)| {
        let key = |native: &NativeType| (native.subtype, native.size.width(), native.size.height());
        (key(&types[a]).cmp(&key(&types[b])))
            .then(a_fps.total_cmp(&b_fps))
            .then(types[a].rate.cmp(&types[b].rate))
    });
    // One format per (subtype, size); `origin` maps (format, rate) back to
    // the index in `types`.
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
    let choice = choose_format(&formats, request.output_size, request.fps, rank)?;
    (origin.get(choice.format))
        .and_then(|indices| indices.get(choice.rate))
        .copied()
        .ok_or(StageError::capture(CaptureErrorKind::FormatNotOffered))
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

    fn native(subtype: Subtype, width: u32, height: u32, rate: (u32, u32)) -> NativeType {
        NativeType {
            subtype,
            size: FrameSize::new(width, height).unwrap(),
            rate,
        }
    }

    fn request(fps: u32) -> CaptureRequest {
        CaptureRequest {
            output_size: FrameSize::new(1280, 720).unwrap(),
            fps: NonZeroU32::new(fps).unwrap(),
            consumers: NonZeroU8::new(2).unwrap(),
            when_gone: WhenGone::OpenDefault,
        }
    }

    #[test]
    fn table_of_native_types_picks_as_the_shared_rules_say() {
        let cases: &[(&str, &[NativeType], u32, Option<usize>)] = &[
            (
                "4:3 camera for a 16:9 output is a crop, not refused",
                &[native(Nv12, 1280, 960, (30, 1))],
                30,
                Some(0),
            ),
            (
                "exact uncompressed at the rate beats a crop and Motion-JPEG",
                &[
                    native(Nv12, 1280, 960, (30, 1)),
                    native(Mjpg, 1280, 720, (30, 1)),
                    native(Yuy2, 1280, 720, (30, 1)),
                ],
                30,
                Some(2),
            ),
            (
                "NV12 before YUY2 before MJPG at equal size and rate",
                &[
                    native(Mjpg, 1280, 720, (30, 1)),
                    native(Yuy2, 1280, 720, (30, 1)),
                    native(Nv12, 1280, 720, (30, 1)),
                ],
                30,
                Some(2),
            ),
            (
                "YUY2 before MJPG",
                &[
                    native(Mjpg, 1280, 720, (30, 1)),
                    native(Yuy2, 1280, 720, (30, 1)),
                ],
                30,
                Some(1),
            ),
            (
                "a size offered as Motion-JPEG alone",
                &[
                    native(Nv12, 640, 480, (30, 1)),
                    native(Mjpg, 1280, 720, (30, 1)),
                ],
                30,
                Some(1),
            ),
            (
                "rate is numerator over denominator: 30030/1001 contains 30",
                &[
                    native(Nv12, 1280, 720, (60, 1)),
                    native(Yuy2, 1280, 720, (30030, 1001)),
                ],
                30,
                Some(1),
            ),
            (
                "zero denominator or numerator is never picked",
                &[
                    native(Nv12, 1280, 720, (30, 0)),
                    native(Nv12, 1280, 720, (0, 1)),
                    native(Mjpg, 1280, 720, (15, 1)),
                ],
                30,
                Some(2),
            ),
            (
                "odd sizes are never picked",
                &[
                    native(Nv12, 1281, 720, (30, 1)),
                    native(Nv12, 1280, 721, (30, 1)),
                ],
                30,
                None,
            ),
            ("no types", &[], 30, None),
            (
                "no size crops to the output",
                &[
                    native(Nv12, 640, 480, (30, 1)),
                    native(Yuy2, 1920, 800, (30, 1)),
                ],
                30,
                None,
            ),
        ];
        for (name, types, fps, expected) in cases {
            assert_eq!(pick(types, &request(*fps)).ok(), *expected, "{name}");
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

    /// What `pick` chose, as a type, so two listing orders compare.
    fn picked(types: &[NativeType], fps: u32) -> Option<NativeType> {
        pick(types, &request(fps)).ok().map(|index| types[index])
    }

    #[test]
    fn ntsc_only_camera_picks_29_97_over_15() {
        let ntsc = native(Nv12, 1280, 720, (30000, 1001));
        let fifteen = native(Nv12, 1280, 720, (15, 1));
        assert_eq!(picked(&[ntsc, fifteen], 30), Some(ntsc));
        assert_eq!(picked(&[fifteen, ntsc], 30), Some(ntsc));
    }

    #[test]
    fn sixty_and_fifteen_for_thirty() {
        // No rate contains 30: the highest rate of the format, not the nearest.
        let sixty = native(Nv12, 1280, 720, (60, 1));
        let fifteen = native(Nv12, 1280, 720, (15, 1));
        assert_eq!(picked(&[sixty, fifteen], 30), Some(sixty));
        assert_eq!(picked(&[fifteen, sixty], 30), Some(sixty));
    }

    #[test]
    fn requested_rate_comes_before_exact_size_and_subtype() {
        let exact_slow = native(Nv12, 1280, 720, (15, 1));
        let cropped = native(Nv12, 1280, 960, (30, 1));
        let mjpg = native(Mjpg, 1280, 720, (30, 1));
        assert_eq!(picked(&[exact_slow, cropped], 30), Some(cropped));
        assert_eq!(picked(&[exact_slow, mjpg], 30), Some(mjpg));
    }

    #[test]
    fn no_qualifying_type_is_format_not_offered_with_restart() {
        let error = pick(&[native(Nv12, 640, 480, (30, 1))], &request(30)).unwrap_err();
        assert_eq!(
            error,
            StageError::capture(garim_core::CaptureErrorKind::FormatNotOffered)
        );
        assert_eq!(error.recovery, garim_core::Recovery::Restart);
    }

    /// Whether `native` may be picked at all for a 1280x720 output.
    fn qualifies(native: &NativeType) -> bool {
        let (numerator, denominator) = native.rate;
        numerator != 0
            && denominator != 0
            && crate::convert::centred_crop(native.size, request(30).output_size).is_some()
    }

    fn any_native(rate: impl Strategy<Value = (u32, u32)>) -> impl Strategy<Value = NativeType> {
        let subtype = prop_oneof![Just(Nv12), Just(Yuy2), Just(Mjpg)];
        let side = prop_oneof![Just(720u32), Just(1280), Just(960), Just(1920), 1u32..2000];
        (subtype, side.clone(), side, rate)
            .prop_map(|(subtype, width, height, rate)| native(subtype, width, height, rate))
    }

    proptest! {
        #[test]
        fn pick_never_panics_and_returns_a_qualifying_index(
            types in prop::collection::vec(any_native((0u32..120_001, 0u32..1002)), 0..8),
            fps in 1u32..121,
        ) {
            match pick(&types, &request(fps)) {
                Ok(index) => {
                    prop_assert!(index < types.len());
                    prop_assert!(qualifies(&types[index]));
                }
                Err(_) => prop_assert!(!types.iter().any(qualifies)),
            }
        }

        #[test]
        fn pick_does_not_depend_on_listing_order(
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
            let index = pick(&types, &request(fps)).unwrap();            let picked = types[index];
            prop_assert_eq!(picked.size, request(fps).output_size);
            prop_assert_ne!(picked.subtype, Mjpg);
            prop_assert!(picked.subtype == Nv12 || subtype == Yuy2);
        }
    }
}
