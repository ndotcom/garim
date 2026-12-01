// SPDX-License-Identifier: GPL-3.0-or-later
//! Host side of the virtual camera: IPC to the drivers, wake and sleep.
//!
//! Invariants: the only crate that sees platform differences, behind the
//! [`VirtualCamera`] and [`CameraUsageMonitor`] traits; start-up and errors send
//! the neutral frame.
//!
//! A transport composes every frame into a private staging buffer and copies
//! only the bytes of a [`garim_core::Published`] proof into driver memory, so
//! memory a driver can read never holds a half-composed frame or camera
//! pixels a cover wrote on the way. What the types enforce: the proof cannot
//! outlive [`VirtualCamera::send_with`]'s closure, a proof made from other
//! memory is refused, and the staging bytes are reachable only through the
//! proof. What stays a convention, for the privacy review and each
//! transport's own tests: the hand-off copies exactly the proof's bytes, and
//! [`SendOutcome::Sent`] means they were handed to the driver.
//!
//! Both traits are sealed: every transport and monitor lives in this crate,
//! so none can skip the slot check.

#![deny(unsafe_code)]

mod camera;
mod copy;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
#[cfg(fuzzing)]
pub mod fuzzing;
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "FFI glue to Core Media I/O, Core Media and Core Video, ADR-0011"
)]
mod macos;
#[cfg(any(test, not(any(target_os = "macos", windows))))]
mod no_driver;
mod reader_count;
mod reader_watch;
mod taken;
mod usage;
mod windows;

pub use camera::{ReaderCount, SendOutcome, SessionState, Signals, VirtualCamera};
/// This system's transport, made by [`system_camera`] (ADR-0023): the sink
/// transport of ADR-0011, [`SinkCamera`].
#[cfg(target_os = "macos")]
pub use macos::SinkCamera as SystemCamera;
#[cfg(target_os = "macos")]
pub use macos::system_camera;
#[cfg(target_os = "macos")]
pub use macos::system_reader_watch;
#[cfg(target_os = "macos")]
pub use macos::{SinkCamera, SystemUsage};
/// This system's transport, made by [`system_camera`] (ADR-0023): one with
/// no driver, which composes and hands nothing on.
#[cfg(not(any(target_os = "macos", windows)))]
pub use no_driver::NoDriver as SystemCamera;
#[cfg(not(any(target_os = "macos", windows)))]
pub use no_driver::system_camera;
pub use reader_watch::ReaderWatch;
#[cfg(not(target_os = "macos"))]
pub use reader_watch::system_reader_watch;
pub use usage::{CameraUsageMonitor, CameraUse, DeviceUid, DeviceUse};
#[cfg(windows)]
pub use windows::SectionCamera;
/// This system's transport, made by [`system_camera`] (ADR-0023): the
/// section transport of ADR-0021, [`SectionCamera`].
#[cfg(windows)]
pub use windows::SectionCamera as SystemCamera;
#[cfg(windows)]
pub use windows::system_camera;

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use thiserror as _;
use tracing as _;

/// The private supertrait that seals [`VirtualCamera`] and
/// [`CameraUsageMonitor`]: public in name, so the traits may name it, but
/// unreachable from outside the crate, so no other crate can implement them.
mod sealed {
    /// Implemented only by this crate's transports, monitors and fakes.
    pub trait Sealed {}
}
