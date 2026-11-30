// SPDX-License-Identifier: GPL-3.0-or-later
//! Media Foundation is delay-loaded (ADR-0016, amendment of 2026-12-01): a
//! test binary of this package starts without `mfplat.dll`, and loads it
//! only when the backend asks. A load-time import would have it loaded
//! before `main`. This binary holds one test, so under `cargo test` no
//! other test in the process can have loaded the library first; nextest
//! runs each test in its own process anyway.
//!
//! Every package whose binaries link the backend needs the delay-load
//! lines of `build.rs` and a test like this one.

#[cfg(windows)]
#[test]
fn media_foundation_is_not_loaded_at_process_start() {
    assert!(
        !garim_capture::media_foundation_is_loaded(),
        "mfplat.dll was loaded at start: the build script's /DELAYLOAD arguments did not take"
    );
    let started = garim_capture::media_foundation_starts_if_available().expect(
        "Media Foundation is missing: on Windows Server install the Server-Media-Foundation \
         feature (CI's `install Media Foundation` step runs Install-WindowsFeature), on \
         Windows N the Media Feature Pack",
    );
    assert!(started, "MFStartup or MFShutdown failed");
    assert!(garim_capture::media_foundation_is_loaded());
}
