// SPDX-License-Identifier: GPL-3.0-or-later
//! Media Foundation is delay-loaded in `garim-app`'s binaries too
//! (ADR-0016, amendment of 2026-12-01; this package's `build.rs`): a test
//! binary starts without `mf.dll`, `mfplat.dll` and `mfreadwrite.dll`. The
//! backend's calls below put an import of each into this binary, so the
//! test fails without this package's delay-load arguments. This binary
//! holds one test, so no other test in the process can have loaded the
//! libraries first.

#[cfg(windows)]
#[test]
fn media_foundation_is_not_loaded_at_process_start() {
    use std::num::{NonZeroU8, NonZeroU32};

    use garim_capture::{Capture, CaptureRequest, DeviceId, SystemCapture};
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
        when_gone: garim_capture::WhenGone::OpenDefault,
    };
    let not_found = StageError::capture(CaptureErrorKind::NotFound);
    assert!(SystemCapture.devices().is_ok());
    assert_eq!(SystemCapture.formats(&missing), Err(not_found));
    assert_eq!(SystemCapture.open(&missing, request).err(), Some(not_found));
    assert_eq!(
        garim_capture::media_foundation_libraries_loaded(),
        [true; 3],
        "Media Foundation is missing or did not start: on Windows Server install the \
         Server-Media-Foundation feature (CI's `install Media Foundation` step), on Windows N \
         the Media Feature Pack"
    );
}
