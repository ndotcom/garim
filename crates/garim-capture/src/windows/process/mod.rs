// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process's Windows backend (ADR-0032): one unnamed section
//! per start holding the ring and two byte queues, unnamed auto-reset
//! events for the wake, the child started with inheritance off inside a
//! kill-on-close job, and its side, which takes its handles from the
//! process its token names and checks their kinds before it maps or waits
//! on anything. The in-process backend (`MediaFoundation`) is what the
//! child opens. The child's side is entered from `main`
//! (`enter_capture_process`); the host's side is [`WindowsCapture`], the
//! product's capture, which starts a child for each camera it opens.
//!
//! Every `unsafe` of this backend is in `sys`.

mod backend;
mod channel;
mod enter;
mod memory;
mod policy;
mod queue;
/// Roles of the test helper binary; not an API.
#[cfg(feature = "helper")]
pub mod roles;
mod spawn;
mod sys;
#[cfg(test)]
mod tests;
mod token;

pub use backend::WindowsCapture;

/// Becomes the capture process with `token` (the text after the argument's
/// prefix) and never returns; every refusal ends the process with 2 (the
/// other codes: `process::child`).
pub(crate) fn enter_capture_process(token: &str, hardened: bool) -> ! {
    enter::enter(std::ffi::OsStr::new(token), hardened)
}
