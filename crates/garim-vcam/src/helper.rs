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
    /// The helper's "holding" lock file (ADR-0010), held while the helper
    /// holds the device, so a host tells the helper from another writer
    /// ([`LockPaths::holding`]). Made when missing; its directory must
    /// exist.
    pub holding_lock: PathBuf,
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

/// Garim's directory under the local configuration directory, where the
/// app keeps its settings and its one-instance lock (`garim-app`'s
/// `settings::default_path` and `main`).
pub const APP_DIR: &str = "garim";
/// The host's one-instance lock file (`garim-app`'s `instance`).
pub const HOST_LOCK: &str = "garim.lock";
/// The helper's own one-instance lock file.
pub const HELPER_LOCK: &str = "garim-camera-helper.lock";
/// The helper's "holding" lock file: locked exactly while the helper holds
/// Garim Camera's device.
pub const HOLDING_LOCK: &str = "garim-camera-holding.lock";

/// The three lock files of ADR-0010 that the host, the camera helper and
/// the Linux transport share, all in one directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockPaths {
    /// The directory: [`APP_DIR`] under the local configuration directory.
    pub dir: PathBuf,
    /// [`HOST_LOCK`] in it.
    pub host: PathBuf,
    /// [`HELPER_LOCK`] in it.
    pub helper: PathBuf,
    /// [`HOLDING_LOCK`] in it.
    pub holding: PathBuf,
}

/// Where the locks are: on Linux under `dirs::config_local_dir()`
/// (`$XDG_CONFIG_HOME` when it is set and absolute, else `$HOME/.config`),
/// the directory the app's settings and lock use. `None` when there is no
/// such directory (no home), and always outside Linux, where neither the
/// helper nor the holding lock exists. Reads the environment; makes and
/// opens nothing.
pub fn locks() -> Option<LockPaths> {
    let dir = config_local_dir()?.join(APP_DIR);
    Some(LockPaths {
        host: dir.join(HOST_LOCK),
        helper: dir.join(HELPER_LOCK),
        holding: dir.join(HOLDING_LOCK),
        dir,
    })
}

#[cfg(target_os = "linux")]
use dirs::config_local_dir;

#[cfg(not(target_os = "linux"))]
fn config_local_dir() -> Option<PathBuf> {
    None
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The three locks sit side by side in Garim's directory under the
    /// local configuration directory, the one the app's settings use.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_locks_are_in_garims_configuration_directory() {
        let locks = locks().expect("a home in the test environment");
        let dir = dirs::config_local_dir().unwrap().join("garim");
        assert_eq!(locks.dir, dir);
        assert_eq!(locks.host, dir.join("garim.lock"));
        assert_eq!(locks.helper, dir.join("garim-camera-helper.lock"));
        assert_eq!(locks.holding, dir.join("garim-camera-holding.lock"));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn there_are_no_locks_outside_linux() {
        assert_eq!(locks(), None);
    }
}
