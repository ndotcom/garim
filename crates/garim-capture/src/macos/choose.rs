// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS backend's decisions that need no framework call: which device
//! format to open, which pixel format to ask the system for, how a
//! buffer's code reads, and how AVFoundation's errors and permission
//! states map to capture errors. Safe code only.

use std::num::NonZeroU32;

use garim_core::{CaptureErrorKind, FrameSize, StageError};
use objc2_av_foundation::AVAuthorizationStatus;

use crate::capture::{Access, Device, DeviceFormat, DeviceId, RateRange};
use crate::choose::{Choice, RATE_EPSILON, Scaling};
use crate::convert::{ColourRange, Layout, centred_crop};

/// Garim Camera's device id (`platform/macos/CameraExtension/CameraIdentity.swift`,
/// `scripts/run_spike_s3.sh`). Garim never captures from its own output.
const GARIM_CAMERA: &str = "E07B98A7-01D7-4DD2-9B3D-FA5FB5F04A76";

/// Whether `id` is Garim Camera, which is never listed or opened.
pub(crate) fn is_garim_camera(id: &str) -> bool {
    id.eq_ignore_ascii_case(GARIM_CAMERA)
}

/// The cameras the system found, as `(uniqueID, localizedName)` in its
/// order, without Garim Camera.
pub(crate) fn listed(found: impl IntoIterator<Item = (String, String)>) -> Vec<Device> {
    found
        .into_iter()
        .filter(|(id, _)| !is_garim_camera(id))
        .map(|(id, name)| Device {
            id: DeviceId(id),
            name,
        })
        .collect()
}

/// The camera a start opens when the user chose none: the system's
/// preferred camera when `listed` holds it, else the first listed; `None`
/// for an empty listing. `listed` is the backend's listing (Garim Camera
/// already left out), so a preferred camera outside it (Garim Camera, or a
/// kind the listing does not ask for) is never returned. Ids are compared
/// exactly: both come from `uniqueID`.
pub(crate) fn default_of(listed: Vec<Device>, preferred: Option<&str>) -> Option<DeviceId> {
    let chosen = preferred.and_then(|id| listed.iter().position(|device| device.id.0 == id));
    listed
        .into_iter()
        .nth(chosen.unwrap_or(0))
        .map(|device| device.id)
}

/// Codes the backend can read, best first; `None` for any other code,
/// which is reported by `formats` but never chosen. Motion-JPEG ranks last
/// because the system decodes it into `420v` at a cost.
fn rank(code: [u8; 4]) -> Option<u8> {
    match &code {
        b"420v" | b"420f" => Some(0),
        b"2vuy" => Some(1),
        b"yuvs" => Some(2),
        b"BGRA" => Some(3),
        b"dmb1" | b"jpeg" => Some(4),
        _ => None,
    }
}

/// The shared [`crate::choose::plan_format`] with this backend's ranking
/// of AVFoundation codes: a mode that crops to `output` when one is
/// listed, else a mode for the system to scale. Fails as that function
/// does, with `capture(FormatNotOffered)`.
pub(crate) fn plan_format(
    formats: &[DeviceFormat],
    output: FrameSize,
    fps: NonZeroU32,
) -> Result<(Choice, Scaling), StageError> {
    crate::choose::plan_format(formats, output, fps, rank)
}

/// The sizes a development run asks to hide, from what reading the
/// variable gave: a comma-separated list of `<width>x<height>` (lower-case
/// `x`; each side ASCII digits only; spaces round an item are trimmed,
/// none inside it). A variable that is not present, an empty value and
/// one of spaces only name nothing. Anything else (a value that is not
/// Unicode, an empty item, a side with a sign, a space or a letter, a
/// size `FrameSize` refuses) is `capture(Other)`: a switch that was set
/// and not understood must not be read as "nothing hidden".
#[cfg(any(test, feature = "dev-hide-modes"))]
pub(crate) fn parse_hidden_sizes(
    value: Result<String, std::env::VarError>,
) -> Result<Vec<FrameSize>, StageError> {
    let bad = || StageError::capture(CaptureErrorKind::Other);
    let value = match value {
        Err(std::env::VarError::NotPresent) => return Ok(Vec::new()),
        Err(std::env::VarError::NotUnicode(_)) => return Err(bad()),
        Ok(value) => value,
    };
    if value.trim_matches(' ').is_empty() {
        return Ok(Vec::new());
    }
    let side = |text: &str| -> Option<u32> {
        let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        digits.then(|| text.parse().ok()).flatten()
    };
    value
        .split(',')
        .map(|item| {
            let (width, height) = item.trim_matches(' ').split_once('x').ok_or_else(bad)?;
            let width = side(width).ok_or_else(bad)?;
            let height = side(height).ok_or_else(bad)?;
            FrameSize::new(width, height).map_err(|_| bad())
        })
        .collect()
}

/// Removes from a list paired with its device formats every entry whose
/// size is in `sizes`, keeping the order of the rest, and returns how
/// many it removed. It works on the paired list, before the described
/// list is taken from it, so the choice's index still names the same
/// device format in both.
#[cfg(any(test, feature = "dev-hide-modes"))]
pub(crate) fn hide_sizes<T>(formats: &mut Vec<(T, DeviceFormat)>, sizes: &[FrameSize]) -> usize {
    let before = formats.len();
    formats.retain(|(_, format)| !sizes.contains(&format.size));
    before - formats.len()
}

/// What a start asks of the system, and checks afterwards, when the chosen
/// mode needs scaling.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Scaled {
    /// The size the video data output is asked to deliver: the capture's
    /// output size.
    pub(crate) deliver: FrameSize,
    /// The chosen mode's size, which the device must then be running.
    pub(crate) from: FrameSize,
}

/// `None` for a mode that crops to `output`; for `Scaling::BySystem`, the
/// output's size to ask for and the `chosen` mode's size to check.
pub(crate) fn scaled(scaling: Scaling, chosen: FrameSize, output: FrameSize) -> Option<Scaled> {
    match scaling {
        Scaling::None => None,
        Scaling::BySystem => Some(Scaled {
            deliver: output,
            from: chosen,
        }),
    }
}

/// The frame duration to fix the chosen range at, set as both the minimum
/// and the maximum. AVFoundation checks a duration against the range's own
/// `CMTime`s exactly, while the chooser compares rates as `f64` within
/// [`RATE_EPSILON`]; so a request at or past an end of the range takes that
/// end's own duration, and a `CMTime` is only built from a whole rate that
/// lies strictly inside the range.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FrameDuration {
    /// The range's `minFrameDuration`: its highest rate.
    Fastest,
    /// The range's `maxFrameDuration`: its lowest rate.
    Slowest,
    /// One frame every `1 / fps` seconds.
    Whole(NonZeroU32),
}

/// Which duration runs `range` at the requested `fps`: `Fastest` for a
/// range of one rate, or for a request within the epsilon of the highest
/// rate or above it; `Slowest` for one within the epsilon of the lowest
/// rate or below it; otherwise `Whole(fps)`. A range whose ends are
/// reversed counts as one rate (`Fastest`); a range with a NaN end gets
/// `Whole(fps)`, which the device's setter then refuses, so the open fails
/// with `Other` and the tear-down unlocks the device.
pub(crate) fn frame_duration(range: RateRange, fps: NonZeroU32) -> FrameDuration {
    let requested = f64::from(fps.get());
    let one_rate = range.max_fps - range.min_fps <= RATE_EPSILON;
    if one_rate || requested >= range.max_fps - RATE_EPSILON {
        FrameDuration::Fastest
    } else if requested <= range.min_fps + RATE_EPSILON {
        FrameDuration::Slowest
    } else {
        FrameDuration::Whole(fps)
    }
}

/// The open's verdict on the format the device runs in once started.
/// Without `scaled` it must crop to the output as the hand-off does
/// (`convert::centred_crop`), or every buffer would be refused. With
/// `scaled` it must be the mode chosen to scale from: the system was asked
/// for the output's size from that mode, and the active format's own size
/// says nothing of the buffers' size, so no crop fit can be asked of it;
/// whether a buffer then fits the output is checked per buffer by the
/// hand-off, which refuses one that does not. `active` is `None` when the
/// active format cannot be described. Fails with
/// `capture(FormatNotOffered)` (`Restart`). The code is not compared:
/// buffers arrive in the code the output's settings ask for, whatever the
/// device format's own code.
pub(crate) fn check_active(
    active: Option<FrameSize>,
    output: FrameSize,
    scaled: Option<Scaled>,
) -> Result<(), StageError> {
    let fits = match scaled {
        None => active.is_some_and(|size| centred_crop(size, output).is_some()),
        Some(scaled) => active == Some(scaled.from),
    };
    if fits {
        Ok(())
    } else {
        Err(StageError::capture(CaptureErrorKind::FormatNotOffered))
    }
}

/// The pixel format to ask the system for: the chosen format's own code
/// when the backend reads it and the output offers it, else `420v`, which
/// the system decodes Motion-JPEG into. BGRA is never asked of a YUV
/// device: the system's own matrix for that conversion is undocumented.
pub(crate) fn requested_code(native: [u8; 4], available: &[[u8; 4]]) -> [u8; 4] {
    let readable = layout_for_code(native).is_some();
    if readable && available.contains(&native) {
        native
    } else {
        *b"420v"
    }
}

/// The layout and range of a buffer whose code is `code`, or `None` for a
/// code the backend cannot read. The range of `BGRA` is unused.
pub(crate) fn layout_for_code(code: [u8; 4]) -> Option<(Layout, ColourRange)> {
    match &code {
        b"420v" => Some((Layout::Nv12, ColourRange::Limited)),
        b"420f" => Some((Layout::Nv12, ColourRange::Full)),
        b"2vuy" => Some((Layout::Uyvy, ColourRange::Limited)),
        b"yuvs" => Some((Layout::Yuy2, ColourRange::Limited)),
        b"BGRA" => Some((Layout::Bgra, ColourRange::Full)),
        _ => None,
    }
}

/// The capture error for an `AVFoundationErrorDomain` code (`AVError.h`):
/// device gone or never there, device in use, access refused; anything
/// else is `Other`.
pub(crate) fn kind_for_code(code: isize) -> CaptureErrorKind {
    match code {
        // AVErrorDeviceNotConnected, AVErrorDeviceWasDisconnected
        -11814 | -11808 => CaptureErrorKind::NotFound,
        // AVErrorDeviceAlreadyUsedByAnotherSession, AVErrorDeviceInUseByAnotherApplication
        -11804 | -11815 => CaptureErrorKind::Busy,
        // AVErrorApplicationIsNotAuthorizedToUseDevice, AVErrorApplicationIsNotAuthorized
        -11852 | -11836 => CaptureErrorKind::Permission,
        _ => CaptureErrorKind::Other,
    }
}

/// `Ok` only when access is granted; every other state is
/// `capture(Permission)`, whose recovery waits for the user.
pub(crate) fn permission_for_status(status: AVAuthorizationStatus) -> Result<(), StageError> {
    if status == AVAuthorizationStatus::Authorized {
        Ok(())
    } else {
        Err(StageError::capture(CaptureErrorKind::Permission))
    }
}

/// The trait's access for an authorisation status: the three states
/// `AVAuthorizationStatus` itself has, as Chromium treats them
/// (`chrome/browser/media/webrtc/permission_bubble_media_access_handler.cc`
/// `:479-494`: not determined starts the request, denied or restricted is
/// "denied by system"): authorized is `Granted`, not determined is
/// `Pending`, and denied, restricted or a status this code does not know
/// is `Refused`.
pub(crate) fn access_for_status(status: AVAuthorizationStatus) -> Access {
    match status {
        AVAuthorizationStatus::Authorized => Access::Granted,
        AVAuthorizationStatus::NotDetermined => Access::Pending,
        _ => Access::Refused,
    }
}

#[cfg(test)]
mod tests {
    use garim_core::Recovery;

    use super::*;
    use crate::capture::Capture;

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
        plan_format(formats, size(1280, 720), NonZeroU32::new(fps).unwrap())
            .map(|(choice, _)| choice)
    }

    const ALL: &[f64] = &[30.0, 24.0, 20.0, 15.0, 10.0, 7.5, 5.0];
    const SIXTY: &[f64] = &[60.0, 30.0, 24.0, 20.0, 15.0, 10.0, 7.5, 5.0];
    const FROM_24: &[f64] = &[24.0, 20.0, 15.0, 10.0, 7.5, 5.0];
    const FROM_15: &[f64] = &[15.0, 10.0, 7.5, 5.0];
    const FROM_10: &[f64] = &[10.0, 7.5, 5.0];
    const FROM_7_5: &[f64] = &[7.5, 5.0];
    const ONLY_5: &[f64] = &[5.0];

    /// A measured USB camera's list, in its order: size, code, and its
    /// rate ranges, each of one rate.
    const MEASURED: [(u32, u32, &[u8; 4], &[f64]); 33] = [
        (160, 90, b"yuvs", ALL),
        (160, 90, b"420v", ALL),
        (160, 120, b"yuvs", ALL),
        (160, 120, b"420v", ALL),
        (176, 144, b"yuvs", ALL),
        (176, 144, b"420v", ALL),
        (320, 180, b"yuvs", ALL),
        (320, 180, b"420v", ALL),
        (320, 240, b"yuvs", ALL),
        (320, 240, b"420v", ALL),
        (352, 288, b"yuvs", ALL),
        (352, 288, b"420v", ALL),
        (432, 240, b"yuvs", ALL),
        (432, 240, b"420v", ALL),
        (640, 360, b"420v", ALL),
        (640, 480, b"yuvs", ALL),
        (640, 480, b"420v", ALL),
        (800, 448, b"yuvs", ALL),
        (800, 448, b"420v", ALL),
        (800, 600, b"420v", ALL),
        (800, 600, b"yuvs", FROM_24),
        (864, 480, b"420v", ALL),
        (864, 480, b"yuvs", FROM_24),
        (960, 720, b"420v", ALL),
        (960, 720, b"yuvs", FROM_15),
        (1024, 576, b"420v", ALL),
        (1024, 576, b"yuvs", FROM_15),
        (1280, 720, b"420v", SIXTY),
        (1280, 720, b"yuvs", FROM_10),
        (1600, 896, b"420v", ALL),
        (1600, 896, b"yuvs", FROM_7_5),
        (1920, 1080, b"420v", ALL),
        (1920, 1080, b"yuvs", ONLY_5),
    ];

    fn measured(keep: impl Fn(u32, u32) -> bool) -> Vec<DeviceFormat> {
        MEASURED
            .iter()
            .filter(|&&(width, height, _, _)| keep(width, height))
            .map(|&(width, height, code, rates)| {
                let ranges: Vec<(f64, f64)> = rates.iter().map(|&rate| (rate, rate)).collect();
                format(width, height, code, &ranges)
            })
            .collect()
    }

    fn fps30() -> NonZeroU32 {
        NonZeroU32::new(30).unwrap()
    }

    #[test]
    fn external_a_list_without_croppable_modes_picks_1080p_420v() {
        let formats = measured(|width, height| (width, height) != (1280, 720));
        assert_eq!(formats.len(), 31);
        assert_eq!(
            plan_format(&formats, size(1280, 720), fps30()),
            Ok((
                Choice {
                    format: 29,
                    rate: 0
                },
                Scaling::BySystem
            ))
        );
    }

    #[test]
    fn the_full_measured_list_asked_for_1024x768_scales_from_1080p() {
        let formats = measured(|_, _| true);
        assert_eq!(
            plan_format(&formats, size(1024, 768), fps30()),
            Ok((
                Choice {
                    format: 31,
                    rate: 0
                },
                Scaling::BySystem
            ))
        );
    }

    #[test]
    fn a_mode_that_crops_asks_nothing_of_the_system() {
        assert_eq!(
            scaled(Scaling::None, size(1280, 960), size(1280, 720)),
            None
        );
    }

    #[test]
    fn a_scaled_mode_asks_for_the_output_and_checks_the_mode() {
        assert_eq!(
            scaled(Scaling::BySystem, size(1920, 1080), size(1280, 720)),
            Some(Scaled {
                deliver: size(1280, 720),
                from: size(1920, 1080),
            })
        );
    }

    /// Asked for 1280x720 from 1920x1080: the two sizes differ, so a wrong
    /// field read inside `check_active` fails these tests.
    fn from_1080p() -> Option<Scaled> {
        Some(Scaled {
            deliver: size(1280, 720),
            from: size(1920, 1080),
        })
    }

    #[test]
    fn a_scaled_camera_running_its_chosen_mode_opens() {
        assert_eq!(
            check_active(Some(size(1920, 1080)), size(1280, 720), from_1080p()),
            Ok(())
        );
    }

    #[test]
    fn a_scaled_camera_running_another_mode_fails_the_open() {
        // 1280x720 would crop to the output, but the system was asked to
        // scale from 1920x1080: buffers would not be what was asked.
        for active in [size(1280, 720), size(640, 480)] {
            assert_eq!(
                check_active(Some(active), size(1280, 720), from_1080p()),
                Err(StageError::capture(CaptureErrorKind::FormatNotOffered)),
                "{active:?}"
            );
        }
    }

    #[test]
    fn a_scaled_camera_whose_active_format_cannot_be_read_fails_the_open() {
        assert_eq!(
            check_active(None, size(1280, 720), from_1080p()),
            Err(StageError::capture(CaptureErrorKind::FormatNotOffered))
        );
    }

    fn chosen(format: usize, rate: usize) -> Result<Choice, StageError> {
        Ok(Choice { format, rate })
    }

    #[test]
    fn mjpeg_format_asks_the_system_for_420v() {
        let available = [*b"420v", *b"yuvs", *b"BGRA"];
        assert_eq!(requested_code(*b"dmb1", &available), *b"420v");
        assert_eq!(requested_code(*b"jpeg", &available), *b"420v");
        assert_eq!(requested_code(*b"yuvs", &available), *b"yuvs");
    }

    #[test]
    fn native_code_missing_from_available_types_asks_420v() {
        assert_eq!(requested_code(*b"2vuy", &[*b"420v", *b"BGRA"]), *b"420v");
        assert_eq!(requested_code(*b"420f", &[*b"420f"]), *b"420f");
        assert_eq!(requested_code(*b"BGRA", &[*b"BGRA"]), *b"BGRA");
    }

    #[test]
    fn unknown_subtypes_are_reported_but_never_chosen() {
        let formats = [
            format(1280, 720, b"avc1", &[(30.0, 30.0)]),
            format(1280, 720, b"24RG", &[(30.0, 30.0)]),
        ];
        assert_eq!(
            choose(&formats, 30).unwrap_err(),
            StageError::capture(CaptureErrorKind::FormatNotOffered)
        );
        let formats = [
            formats[0].clone(),
            format(1280, 720, b"2vuy", &[(1.0, 5.0)]),
        ];
        assert_eq!(choose(&formats, 30), chosen(1, 0));
    }

    #[test]
    fn buffer_codes_map_to_layouts_and_ranges() {
        use ColourRange::{Full, Limited};
        assert_eq!(layout_for_code(*b"420v"), Some((Layout::Nv12, Limited)));
        assert_eq!(layout_for_code(*b"420f"), Some((Layout::Nv12, Full)));
        assert_eq!(layout_for_code(*b"2vuy"), Some((Layout::Uyvy, Limited)));
        assert_eq!(layout_for_code(*b"yuvs"), Some((Layout::Yuy2, Limited)));
        assert_eq!(
            layout_for_code(*b"BGRA").map(|(layout, _)| layout),
            Some(Layout::Bgra)
        );
        for code in [b"dmb1", b"jpeg", b"24RG", b"\0\0\0\0"] {
            assert_eq!(layout_for_code(*code), None);
        }
    }

    #[test]
    fn avfoundation_error_codes_map_to_kinds() {
        use CaptureErrorKind::*;
        for (code, kind) in [
            (-11808, NotFound),
            (-11814, NotFound),
            (-11804, Busy),
            (-11815, Busy),
            (-11836, Permission),
            (-11852, Permission),
            (-11800, Other),
            (0, Other),
        ] {
            assert_eq!(kind_for_code(code), kind, "code {code}");
        }
    }

    #[test]
    fn authorization_states_map_to_permission_with_wait_for_user() {
        assert_eq!(
            permission_for_status(AVAuthorizationStatus::Authorized),
            Ok(())
        );
        for status in [
            AVAuthorizationStatus::NotDetermined,
            AVAuthorizationStatus::Denied,
            AVAuthorizationStatus::Restricted,
            AVAuthorizationStatus(99),
        ] {
            let error = permission_for_status(status).unwrap_err();
            assert_eq!(error, StageError::capture(CaptureErrorKind::Permission));
            assert_eq!(error.recovery, Recovery::WaitForUser);
        }
    }

    #[test]
    fn authorized_is_granted() {
        assert_eq!(
            access_for_status(AVAuthorizationStatus::Authorized),
            Access::Granted
        );
    }

    #[test]
    fn undecided_is_pending() {
        assert_eq!(
            access_for_status(AVAuthorizationStatus::NotDetermined),
            Access::Pending
        );
    }

    #[test]
    fn denied_and_restricted_are_refused() {
        for status in [
            AVAuthorizationStatus::Denied,
            AVAuthorizationStatus::Restricted,
            AVAuthorizationStatus(99),
        ] {
            assert_eq!(access_for_status(status), Access::Refused, "{status:?}");
        }
    }

    fn duration(min_fps: f64, max_fps: f64, fps: u32) -> FrameDuration {
        frame_duration(
            RateRange { min_fps, max_fps },
            NonZeroU32::new(fps).unwrap(),
        )
    }

    #[test]
    fn a_single_rate_range_takes_its_own_duration() {
        assert_eq!(duration(29.97, 29.97, 30), FrameDuration::Fastest);
        // Below a single rate too: both ends are the same duration.
        assert_eq!(duration(10.0, 10.0, 5), FrameDuration::Fastest);
    }

    #[test]
    fn a_span_runs_at_the_requested_whole_rate() {
        assert_eq!(
            duration(5.0, 60.0, 30),
            FrameDuration::Whole(NonZeroU32::new(30).unwrap())
        );
    }

    #[test]
    fn a_request_within_epsilon_above_the_fastest_takes_the_range_own_duration() {
        assert_eq!(duration(5.0, 29.999_5, 30), FrameDuration::Fastest);
    }

    #[test]
    fn a_request_below_a_fractional_slowest_takes_the_range_own_duration() {
        assert_eq!(duration(7.5, 30.0, 5), FrameDuration::Slowest);
        assert_eq!(duration(7.500_001_875, 30.0, 7), FrameDuration::Slowest);
    }

    #[test]
    fn a_request_just_inside_an_end_within_epsilon_takes_that_end() {
        assert_eq!(duration(5.0, 30.000_5, 30), FrameDuration::Fastest);
        assert_eq!(duration(29.999_5, 60.0, 30), FrameDuration::Slowest);
    }

    #[test]
    fn a_range_that_is_not_a_number_asks_for_the_whole_rate() {
        let whole = FrameDuration::Whole(NonZeroU32::new(30).unwrap());
        assert_eq!(duration(f64::NAN, 60.0, 30), whole);
        assert_eq!(duration(5.0, f64::NAN, 30), whole);
    }

    #[test]
    fn a_request_past_the_fastest_takes_the_fastest() {
        assert_eq!(duration(5.0, 30.0, 60), FrameDuration::Fastest);
    }

    #[test]
    fn a_camera_running_in_a_size_that_cannot_be_cropped_fails_the_open() {
        // 1920x1080 is what the webcam ran in when asked for 1280x720
        // without the device lock: a crop keeps one side whole, so it fails.
        for active in [size(1920, 1080), size(640, 480), size(1282, 721)] {
            assert_eq!(
                check_active(Some(active), size(1280, 720), None),
                Err(StageError::capture(CaptureErrorKind::FormatNotOffered)),
                "{active:?}"
            );
        }
    }

    #[test]
    fn a_camera_running_in_a_croppable_size_opens() {
        assert_eq!(
            check_active(Some(size(1280, 960)), size(1280, 720), None),
            Ok(())
        );
    }

    #[test]
    fn the_chosen_size_opens() {
        assert_eq!(
            check_active(Some(size(640, 480)), size(640, 480), None),
            Ok(())
        );
    }

    #[test]
    fn an_active_format_that_cannot_be_read_fails_the_open() {
        let error = check_active(None, size(1280, 720), None).unwrap_err();
        assert_eq!(
            error,
            StageError::capture(CaptureErrorKind::FormatNotOffered)
        );
        assert_eq!(error.recovery, Recovery::Restart);
    }

    /// The id as `CameraIdentity.swift` spells it: sixteen `0x..` bytes.
    fn swift_device_id() -> String {
        let source =
            include_str!("../../../../platform/macos/CameraExtension/CameraIdentity.swift");
        let bytes: Vec<String> = source
            .split("0x")
            .skip(1)
            .map(|rest| rest[..2].to_owned())
            .collect();
        assert_eq!(bytes.len(), 16);
        [
            &bytes[..4],
            &bytes[4..6],
            &bytes[6..8],
            &bytes[8..10],
            &bytes[10..],
        ]
        .map(|group| group.concat())
        .join("-")
    }

    #[test]
    fn garim_camera_is_never_listed_or_opened() {
        assert!(swift_device_id().eq_ignore_ascii_case(GARIM_CAMERA));
        assert!(is_garim_camera(GARIM_CAMERA));
        assert!(is_garim_camera(&GARIM_CAMERA.to_ascii_lowercase()));
        assert!(!is_garim_camera("0x8020000005ac8514"));
    }

    /// Three cameras `a`, `b`, `c`, each named other than its id, so that a
    /// rule comparing names would fail.
    fn three() -> Vec<Device> {
        listed(
            [("a", "Camera A"), ("b", "Camera B"), ("c", "Camera C")]
                .map(|(id, name)| (id.to_owned(), name.to_owned())),
        )
    }

    fn id(id: &str) -> Option<DeviceId> {
        Some(DeviceId(id.to_owned()))
    }

    #[test]
    fn the_preferred_camera_is_the_default_when_listed() {
        assert_eq!(default_of(three(), Some("b")), id("b"));
    }

    #[test]
    fn the_last_listed_can_be_the_preferred_one() {
        assert_eq!(default_of(three(), Some("c")), id("c"));
    }

    #[test]
    fn a_preferred_camera_outside_the_listing_is_not_opened() {
        assert_eq!(default_of(three(), Some("z")), id("a"));
    }

    #[test]
    fn no_preferred_camera_gives_the_first_listed() {
        assert_eq!(default_of(three(), None), id("a"));
    }

    #[test]
    fn no_preferred_camera_gives_what_the_traits_default_gives() {
        let with_garim_camera = listed([
            (GARIM_CAMERA.to_owned(), "Garim Camera".to_owned()),
            ("a".to_owned(), "Camera A".to_owned()),
        ]);
        for listing in [three(), with_garim_camera, Vec::new()] {
            let traits = crate::capture::tests::Listing(Ok(listing.clone()));
            assert_eq!(default_of(listing, None), traits.default_device().unwrap());
        }
    }

    #[test]
    fn an_empty_listing_gives_none_whatever_is_preferred() {
        assert_eq!(default_of(Vec::new(), Some("a")), None);
    }

    #[test]
    fn garim_camera_preferred_is_never_the_default() {
        let found = [
            (GARIM_CAMERA.to_owned(), "Garim Camera".to_owned()),
            ("a".to_owned(), "Camera A".to_owned()),
            ("b".to_owned(), "Camera B".to_owned()),
        ];
        let preferred = GARIM_CAMERA.to_ascii_lowercase();
        assert_eq!(default_of(listed(found), Some(&preferred)), id("a"));
    }

    #[test]
    fn a_preferred_id_is_matched_exactly() {
        assert_eq!(default_of(three(), Some("B")), id("a"));
    }

    #[test]
    fn the_traits_default_over_this_listing_is_never_garim_camera() {
        // The trait's own default over this backend's listing: the system
        // may list Garim Camera first, and the listing leaves it out.
        let found = [
            (GARIM_CAMERA.to_owned(), "Garim Camera".to_owned()),
            (
                "0x8020000005ac8514".to_owned(),
                "FaceTime HD Camera".to_owned(),
            ),
        ];
        let listing = crate::capture::tests::Listing(Ok(listed(found)));
        assert_eq!(
            listing.default_device(),
            Ok(Some(DeviceId("0x8020000005ac8514".to_owned())))
        );
    }

    #[test]
    fn no_value_names_no_size_to_hide() {
        assert_eq!(
            parse_hidden_sizes(Err(std::env::VarError::NotPresent)),
            Ok(vec![])
        );
        for value in ["", "  "] {
            assert_eq!(
                parse_hidden_sizes(Ok(value.to_owned())),
                Ok(vec![]),
                "{value:?}"
            );
        }
    }

    #[test]
    fn a_value_that_is_not_unicode_is_an_error() {
        use std::os::unix::ffi::OsStringExt;
        let value = std::ffi::OsString::from_vec(vec![0xff]);
        assert_eq!(
            parse_hidden_sizes(Err(std::env::VarError::NotUnicode(value))),
            Err(StageError::capture(CaptureErrorKind::Other))
        );
    }

    #[test]
    fn sizes_to_hide_are_read_from_a_comma_list() {
        assert_eq!(
            parse_hidden_sizes(Ok("1280x720".to_owned())),
            Ok(vec![size(1280, 720)])
        );
        assert_eq!(
            parse_hidden_sizes(Ok(" 1280x720 , 1920x1080 ".to_owned())),
            Ok(vec![size(1280, 720), size(1920, 1080)])
        );
    }

    #[test]
    fn a_value_that_is_not_a_list_of_sizes_is_an_error() {
        for value in [
            "1280",
            "1280x",
            "x720",
            "1280X720",
            "1280x720,",
            ",1280x720",
            "0x720",
            "1280x720;640x480",
            "wide",
            "+1280x720",
            "1280 x720",
            "1280x 720",
            "\t",
            "1280x720\n",
            "1280x720\t",
            "\u{3000}1280x720",
            "1280x720x2",
            "1280xx720",
            "１２８０x720",
            "1280x720 ,",
            "4294967296x720",
            "2147483648x720",
        ] {
            assert_eq!(
                parse_hidden_sizes(Ok(value.to_owned())),
                Err(StageError::capture(CaptureErrorKind::Other)),
                "{value:?}"
            );
        }
    }

    /// The measured list, each format paired with its own index as a
    /// stand-in for the device format it was described from.
    fn paired_measured() -> Vec<(usize, DeviceFormat)> {
        measured(|_, _| true).into_iter().enumerate().collect()
    }

    fn described(paired: &[(usize, DeviceFormat)]) -> Vec<DeviceFormat> {
        paired.iter().map(|(_, format)| format.clone()).collect()
    }

    /// The size the plan for 1280x720 at 30 chooses, and its scaling.
    fn planned_size(paired: &[(usize, DeviceFormat)]) -> (FrameSize, Scaling) {
        let (choice, scaling) = plan_format(&described(paired), size(1280, 720), fps30()).unwrap();
        (paired[choice.format].1.size, scaling)
    }

    #[test]
    fn hiding_the_output_size_keeps_each_format_with_its_partner() {
        let mut paired = paired_measured();
        assert_eq!(hide_sizes(&mut paired, &[size(1280, 720)]), 2);
        assert_eq!(paired.len(), 31);
        assert!(paired.windows(2).all(|pair| pair[0].0 < pair[1].0));
        let (choice, scaling) = plan_format(&described(&paired), size(1280, 720), fps30()).unwrap();
        assert_eq!(scaling, Scaling::BySystem);
        let (stand_in, chosen) = &paired[choice.format];
        assert_eq!(chosen.size, size(1920, 1080));
        assert_eq!(&chosen.code, b"420v");
        assert_eq!(*stand_in, 31);
    }

    #[test]
    fn with_no_size_named_the_plan_is_the_one_without_the_switch() {
        let sizes = parse_hidden_sizes(Err(std::env::VarError::NotPresent)).unwrap();
        let mut paired = paired_measured();
        assert_eq!(hide_sizes(&mut paired, &sizes), 0);
        assert_eq!(paired, paired_measured());
        assert_eq!(planned_size(&paired), (size(1280, 720), Scaling::None));
    }

    #[test]
    fn the_measured_camera_s_next_picks_as_sizes_are_hidden() {
        let mut paired = paired_measured();
        let hidden = [size(1280, 720), size(1920, 1080), size(1600, 896)];
        assert_eq!(hide_sizes(&mut paired, &hidden), 6);
        assert_eq!(planned_size(&paired), (size(1024, 576), Scaling::BySystem));
        assert_eq!(hide_sizes(&mut paired, &[size(1024, 576)]), 2);
        assert_eq!(planned_size(&paired), (size(960, 720), Scaling::BySystem));
    }
}
