// SPDX-License-Identifier: GPL-3.0-or-later
//! Media Foundation is delay-loaded in `garim-app`'s binaries too
//! (ADR-0016, amendment of 2026-12-01; this package's `build.rs`): a test
//! binary starts without `mfplat.dll`. The call to Media Foundation below
//! puts the import into this binary, so the test fails without this
//! package's delay-load arguments even while nothing else in `garim-app`
//! calls Media Foundation. This binary holds one test, so no other test in
//! the process can have loaded the library first.

#[cfg(windows)]
#[test]
fn media_foundation_is_not_loaded_at_process_start() {
    assert!(
        !garim_capture::media_foundation_is_loaded(),
        "mfplat.dll was loaded at start: the build script's /DELAYLOAD arguments did not take"
    );
    assert_eq!(
        garim_capture::media_foundation_starts_if_available(),
        Some(true),
        "Media Foundation is missing or did not start: on Windows Server install the \
         Server-Media-Foundation feature (CI's `install Media Foundation` step), on Windows N \
         the Media Feature Pack"
    );
}
