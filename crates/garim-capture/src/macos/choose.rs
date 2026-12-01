// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS backend's decisions that need no framework call: which device
//! format to open, which pixel format to ask the system for, how a
//! buffer's code reads, and how AVFoundation's errors and permission
//! states map to capture errors. Safe code only.

use std::num::NonZeroU32;

use garim_core::{CaptureErrorKind, FrameSize, StageError};
use objc2_av_foundation::AVAuthorizationStatus;

use crate::capture::{Device, DeviceFormat, DeviceId};
use crate::choose::Choice;
use crate::convert::{ColourRange, Layout};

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

/// The shared [`crate::choose::choose_format`] with this backend's ranking
/// of AVFoundation codes.
pub(crate) fn choose_format(
    formats: &[DeviceFormat],
    output: FrameSize,
    fps: NonZeroU32,
) -> Result<Choice, StageError> {
    crate::choose::choose_format(formats, output, fps, rank)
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

#[cfg(test)]
mod tests {
    use garim_core::Recovery;

    use super::*;
    use crate::capture::{Capture, RateRange};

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
        choose_format(formats, size(1280, 720), NonZeroU32::new(fps).unwrap())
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

    #[test]
    fn the_default_device_is_never_garim_camera() {
        // The system may list Garim Camera first; the listing leaves it out,
        // so the default is the next camera.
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
}
