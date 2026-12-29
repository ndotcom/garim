// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's tray app as a library: the frame loop, generic over the camera,
//! detector, cover and virtual camera so tests drive it with fakes, the
//! keeper thread that starts and stops it for the window, the view model's
//! pure logic, the window's theme and fonts, the window itself (its frame,
//! its preview block and the per-pass logic that feeds it, and
//! `window::run`, which opens it), the start-up calls that switch off
//! core dumps, and the one-instance lock. Everything but `window::run` runs without a window.

#![deny(unsafe_code)]

pub mod artwork;
// Other systems get no calls, hence no `unsafe` to expect.
#[cfg_attr(
    any(target_os = "linux", target_os = "macos", windows),
    expect(unsafe_code, reason = "the system calls of ADR-0018")
)]
pub mod harden;
pub mod i18n;
pub mod install;
pub mod instance;
pub mod keeper;
pub mod linux_env;
pub mod log_file;
pub mod own_cover;
pub mod pipeline;
pub mod platform;
pub mod settings;
pub mod source;
pub mod start;
// The repository's scanner of Rust source text, for this crate's
// source-text tests (the binary's tests include it too). Not a doc comment:
// the file documents itself with inner docs.
#[cfg(test)]
#[path = "../../garim-core/tests/scan/mod.rs"]
mod scan;
#[cfg(test)]
pub(crate) mod test_log;
pub mod theme;
pub mod updater;
pub mod view_model;
pub mod window;
