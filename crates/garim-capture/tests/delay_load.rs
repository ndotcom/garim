// SPDX-License-Identifier: GPL-3.0-or-later
//! Media Foundation is delay-loaded (ADR-0016, amendment of 2026-12-01): a
//! test binary of this package starts without `mf.dll`, `mfplat.dll` and
//! `mfreadwrite.dll`, and loads them only when the backend asks. A
//! load-time import would have them loaded before `main`. The backend's
//! three calls below put an import of each library into this binary. This
//! binary holds one test, so under `cargo test` no other test in the
//! process can have loaded them first; nextest runs each test in its own
//! process anyway.
//!
//! Every package whose binaries link the backend needs the delay-load
//! lines of `build.rs` and a test like this one.

#[cfg(windows)]
#[test]
fn media_foundation_is_not_loaded_at_process_start() {
    use std::num::{NonZeroU8, NonZeroU32};

    use garim_capture::{Capture, CaptureRequest, DeviceId, SystemCapture, WhenGone};
    use garim_core::{CaptureErrorKind, FrameSize, StageError};

    assert_eq!(
        garim_capture::media_foundation_libraries_loaded(),
        [false; 3],
        "mf.dll, mfplat.dll or mfreadwrite.dll was loaded at start: the build script's \
         /DELAYLOAD arguments did not take"
    );
    // Lists; an id no device has is never activated.
    let missing = DeviceId(String::from("garim-test-no-such-device"));
    let request = CaptureRequest {
        output_size: FrameSize::new(64, 32).unwrap(),
        fps: NonZeroU32::new(30).unwrap(),
        consumers: NonZeroU8::MIN,
        when_gone: WhenGone::OpenDefault,
    };
    let not_found = StageError::capture(CaptureErrorKind::NotFound);
    assert!(SystemCapture.devices().is_ok());
    assert_eq!(SystemCapture.formats(&missing), Err(not_found));
    assert_eq!(SystemCapture.open(&missing, request).err(), Some(not_found));
    assert_eq!(
        garim_capture::media_foundation_libraries_loaded(),
        [true; 3],
        "Media Foundation is missing: on Windows Server install the Server-Media-Foundation \
         feature (CI's `install Media Foundation` step runs Install-WindowsFeature), on \
         Windows N the Media Feature Pack"
    );
}
