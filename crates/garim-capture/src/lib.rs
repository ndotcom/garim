// SPDX-License-Identifier: GPL-3.0-or-later
//! Camera capture behind a trait, and pixel-format conversion.
//!
//! A backend implements [`Capture`]. On its capture thread it converts each
//! camera picture once, cropped to fill and centred, into a BGRA slot of a
//! fixed pool, and hands consumers a [`PooledFrame`] through their
//! [`FrameReceiver`]; [`output_for`] turns what a receiver returned into the
//! output frame.
//!
//! Invariants: `cfg(target_os)` and `unsafe` appear only in the per-system
//! backend modules (the capture backends and the capture process's own
//! system calls; ADR-0013, ADR-0032), and `cfg(target_os)` also in the
//! crate root's choice among them; a capture failure or
//! timeout becomes the neutral frame; no frame is ever written to disk
//! (ADR-0008); after open the frame path allocates nothing.
//!
//! The fake backend is behind the test-only feature `fake`; the crate's own
//! integration tests enable it through a dev-dependency on itself.

#![deny(unsafe_code)]

mod capture;
pub mod capture_process;
#[cfg_attr(
    not(any(test, target_os = "macos", target_os = "linux", windows)),
    expect(dead_code, reason = "only the system backends call it")
)]
mod choose;
mod convert;
#[cfg_attr(
    not(any(test, target_os = "macos")),
    expect(
        dead_code,
        reason = "only the macOS camera ends by dropping on a thread"
    )
)]
mod ends;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
#[cfg(fuzzing)]
pub mod fuzzing;
mod handoff;
#[cfg(target_os = "linux")]
#[expect(unsafe_code, reason = "the V4L2 system calls, ADR-0013, ADR-0016")]
mod linux;
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "FFI glue to AVFoundation, CoreVideo, Mach, Security and the capture process's own process calls, ADR-0013, ADR-0032"
)]
mod macos;
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod no_backend;
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux", windows)),
    expect(dead_code, reason = "only the system backends open a camera")
)]
mod open_guard;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "no product path uses some parts of the capture process yet (the child's logger, on Windows its state sink too, the host's unstarted open, the ring's counter, and under a feature the fakes; on Linux the host as well) (ADR-0032)"
    )
)]
mod process;
#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "FFI glue to Media Foundation and the library loader, ADR-0013, ADR-0016"
)]
mod windows;
/// Roles of the test helper binary; not an API.
#[cfg(all(target_os = "macos", feature = "helper"))]
#[doc(hidden)]
pub use macos::helper_roles;
/// For `garim-app`'s test that the child's check accepts what its `harden`
/// installs; not an API.
#[cfg(target_os = "macos")]
#[doc(hidden)]
pub use macos::process_is_hardened as macos_process_is_hardened;
/// What a capture process checks of its own hardening (ADR-0032).
pub use process::hardening;
/// Roles of the test helper binary; not an API.
#[cfg(all(windows, feature = "helper"))]
#[doc(hidden)]
pub use windows::process::roles as windows_helper_roles;
/// The Windows child is told only whether every step was done.
#[cfg(windows)]
fn system_enter(token: &str, hardening: capture_process::Hardening) -> ! {
    windows::process::enter_capture_process(token, hardening.all_done)
}
#[cfg(target_os = "macos")]
use macos::enter_capture_process as system_enter;
/// No capture process exists on this system: a capture start is refused.
#[cfg(not(any(windows, target_os = "macos")))]
#[expect(
    clippy::disallowed_methods,
    reason = "a capture start exits before anything of the application exists; nothing to clean up"
)]
fn system_enter(_token: &str, _hardening: capture_process::Hardening) -> ! {
    std::process::exit(2)
}
// Test hooks for `tests/delay_load.rs` (test-only feature `fake`).
#[cfg(all(windows, feature = "fake"))]
pub use windows::media_foundation_libraries_loaded;

pub use capture::{
    Access, ActiveFormat, Capture, CaptureRequest, Device, DeviceFormat, DeviceId, Diagnostics,
    END_ASK_BOUND, END_FINAL_BOUND, EndState, Ending, Ends, Haste, How, OnArrival, RateRange,
    ReopenCause, Reopener, WhenGone,
};
pub use convert::{ColourRange, Matrix, Plane, SourcePicture, SourcePlanes};
pub use handoff::{FrameReceiver, PooledFrame, output_for};
// Each system exports the same names: `SystemCapture`, `camera_diagnostics`,
// `serve_main_thread_until` and `capture_now` (the one clock reading its
// backend stamps frames with, ADR-0017), so the product needs no
// `cfg(target_os)`. On Windows and macOS `SystemCapture` opens its cameras
// in a capture process (ADR-0032) while `camera_diagnostics` takes the
// in-process backend's camera (`MediaFoundationCamera`,
// `AvFoundationCamera`): a caller that needs both, such as the spike, names
// `MediaFoundation` under `cfg(windows)` and `AvFoundation` under
// `cfg(target_os = "macos")`.
#[cfg(target_os = "linux")]
pub use linux::{
    V4l2, V4l2 as SystemCapture, V4l2Camera, camera_diagnostics, capture_now,
    serve_main_thread_until,
};
#[cfg(target_os = "macos")]
pub use macos::MacCapture as SystemCapture;
#[cfg(target_os = "macos")]
pub use macos::{
    AvFoundation, AvFoundationCamera, camera_diagnostics, capture_now, serve_main_thread_until,
};
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub use no_backend::{
    NoBackend, NoBackend as SystemCapture, camera_diagnostics, capture_now, serve_main_thread_until,
};
#[cfg(windows)]
pub use windows::process::WindowsCapture as SystemCapture;
#[cfg(windows)]
pub use windows::{
    MediaFoundation, MediaFoundationCamera, camera_diagnostics, capture_now,
    serve_main_thread_until,
};

// Linked now so every CI system builds the dependency tree ADR-0007 approved; the line goes when the crate first uses the dependency.
use thiserror as _;

#[cfg(test)]
mod tests {
    /// The backends catch panics in callbacks from the system and
    /// `objc2::exception::catch` turns exceptions into errors; under
    /// `panic = "abort"` both would end the process instead.
    #[test]
    fn workspace_does_not_abort_on_panic() {
        let manifest = include_str!("../../../Cargo.toml").replace(' ', "");
        assert!(!manifest.contains("panic=\"abort\""));
    }
}
