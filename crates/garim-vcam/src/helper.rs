// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's Linux camera helper (ADR-0022, "The helper"): holds Garim
//! Camera's v4l2loopback device with the placeholder while no host feeds
//! it, starts the host when a reader arrives, and lets the device go to it.
//! The types are the same on every system, so the helper's binary builds
//! everywhere with no `cfg` of its own; only [`run`]'s body differs, and
//! outside Linux it answers [`HelperError::Unsupported`].

use std::convert::Infallible;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

/// What the helper is started with.
#[derive(Clone, Debug)]
pub struct Config {
    /// The command that starts the host: program and arguments (the unit
    /// file gives them after `--`). Run on a reader's arrival when no host
    /// is running.
    pub host: Vec<OsString>,
    /// The host's one-instance lock file (ADR-0010). Locked means a host
    /// is running. Its directory must exist.
    pub host_lock: PathBuf,
    /// How long the helper stays out of a starting host's way after a
    /// reader's arrival: 10 s in the product; the binary's
    /// `--start-allowance-ms` shortens it for the device tests.
    pub start_allowance: Duration,
}

/// Why [`run`] returned.
#[derive(Debug, thiserror::Error)]
pub enum HelperError {
    /// The helper exists on Linux only.
    #[error("the camera helper runs on Linux only")]
    Unsupported,
    /// Linux: the watches on `/dev` could not be made: the `errno`.
    #[error("the watches could not be made: errno {errno}")]
    Watches {
        /// The `errno` of the failed call.
        errno: i32,
    },
    /// Linux: the placeholder's buffers could not be allocated or drawn.
    #[error("the placeholder could not be prepared")]
    Placeholder,
}

/// Runs the helper until the process is ended (`SIGTERM`, whose default
/// action ends it; every descriptor then closes and the module releases
/// what the helper held). On Linux it returns only on an error that cannot
/// be waited out: [`HelperError::Watches`] or [`HelperError::Placeholder`];
/// elsewhere always [`HelperError::Unsupported`].
pub fn run(config: Config) -> Result<Infallible, HelperError> {
    run_here(config)
}

#[cfg(target_os = "linux")]
use crate::linux::helper::run as run_here;

#[cfg(not(target_os = "linux"))]
fn run_here(config: Config) -> Result<Infallible, HelperError> {
    let _ = config;
    Err(HelperError::Unsupported)
}
