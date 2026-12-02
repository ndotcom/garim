// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's Linux camera helper (ADR-0022, "The helper"): one per user,
//! started by the user's service manager. It holds Garim Camera's
//! v4l2loopback device with the placeholder while no host feeds it, starts
//! the host when a reader arrives, and lets the device go to it
//! (`garim_vcam::helper`).
//!
//! ```text
//! garim-camera-helper [--start-allowance-ms <1..=10000>] -- <host command...>
//! ```
//!
//! It maps each outcome to an exit code itself, as the app's binary does:
//! 0 when another helper of this user already runs; 1 when its own lock
//! cannot be tried (no configuration directory, which is always so on a
//! system other than Linux, the directory or file cannot be made, or the
//! lock is not supported there) or the helper stops on an error; 2 for
//! arguments it refuses. It does not return otherwise; `SIGTERM` ends it.
//! Its locks are where `garim_vcam::helper::locks` puts them.
//!
//! The log goes to standard error and carries call names, error kinds and
//! `errno` values, never a path or the host command.

use std::ffi::OsString;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::process::ExitCode;
use std::time::Duration;

use garim_vcam::helper::{self, Config, HelperError, LockPaths};

/// The start allowance, and the longest one accepted: the Windows
/// driver's figure (`platform/windows/src/frame_source.h`,
/// `kStartAllowanceMs`), set with the drivers' once the host's start-up
/// time is measured (ADR-0012 rule 1). The argument can only shorten it.
const START_ALLOWANCE_MS: u64 = 10_000;

/// Arguments the helper refuses.
#[derive(Debug, PartialEq, Eq)]
struct Usage;

/// The host command and the start allowance from the arguments after the
/// program's name.
fn arguments(args: impl IntoIterator<Item = OsString>) -> Result<(Vec<OsString>, Duration), Usage> {
    let mut args = args.into_iter();
    let mut allowance = START_ALLOWANCE_MS;
    loop {
        let arg = args.next().ok_or(Usage)?;
        if arg == "--" {
            break;
        }
        if arg != "--start-allowance-ms" {
            return Err(Usage);
        }
        allowance = args
            .next()
            .and_then(|value| value.to_str()?.parse().ok())
            .filter(|ms| (1..=START_ALLOWANCE_MS).contains(ms))
            .ok_or(Usage)?;
    }
    let host: Vec<OsString> = args.collect();
    if host.is_empty() {
        return Err(Usage);
    }
    Ok((host, Duration::from_millis(allowance)))
}

/// Why the helper's own lock was not taken.
#[derive(Debug)]
enum LockRefusal {
    /// Another helper holds it.
    Held,
    /// It could not be tried: the call that failed and the error's kind.
    Unavailable(&'static str, ErrorKind),
}

/// Makes Garim's configuration directory (as the app's `instance` does)
/// and takes the helper's lock in it, held for the process's life.
fn own_lock(locks: &LockPaths) -> Result<File, LockRefusal> {
    let unavailable =
        |call| move |error: std::io::Error| LockRefusal::Unavailable(call, error.kind());
    std::fs::create_dir_all(&locks.dir).map_err(unavailable("create_dir_all"))?;
    // Never truncated: the file is empty and stays so.
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&locks.helper)
        .map_err(unavailable("open"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(LockRefusal::Held),
        Err(TryLockError::Error(error)) => Err(unavailable("try_lock")(error)),
    }
}

fn logging() {
    // An error means a logger is already installed; that one stays.
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .try_init();
}

fn main() -> ExitCode {
    logging();
    let Ok((host, start_allowance)) = arguments(std::env::args_os().skip(1)) else {
        tracing::error!(
            "usage: garim-camera-helper [--start-allowance-ms <1..=10000>] -- <host command...>"
        );
        return ExitCode::from(2);
    };
    let Some(locks) = helper::locks() else {
        tracing::error!(call = "config_local_dir", kind = ?ErrorKind::NotFound, "no configuration directory");
        return ExitCode::from(1);
    };
    let _lock = match own_lock(&locks) {
        Ok(lock) => lock,
        Err(LockRefusal::Held) => {
            tracing::info!("another camera helper of this user runs");
            return ExitCode::SUCCESS;
        }
        Err(LockRefusal::Unavailable(call, kind)) => {
            tracing::error!(call, ?kind, "the helper's lock cannot be tried");
            return ExitCode::from(1);
        }
    };
    let config = Config {
        host,
        host_lock: locks.host,
        holding_lock: locks.holding,
        start_allowance,
    };
    match helper::run(config) {
        Ok(never) => match never {},
        // Not reached by this program outside Linux: there it exits 1
        // above, before `run`, since `helper::locks` gives no directory.
        Err(HelperError::Unsupported) => {
            tracing::error!("the camera helper runs on Linux only");
            ExitCode::from(2)
        }
        Err(error) => {
            tracing::error!(%error, "the camera helper stopped");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<(Vec<OsString>, Duration), Usage> {
        arguments(args.iter().map(OsString::from))
    }

    #[test]
    fn the_host_command_follows_the_separator() {
        let (host, allowance) = parsed(&["--", "/usr/bin/garim", "--tray"]).unwrap();
        assert_eq!(
            host,
            [OsString::from("/usr/bin/garim"), OsString::from("--tray")]
        );
        assert_eq!(allowance, Duration::from_secs(10));
    }

    #[test]
    fn an_empty_host_command_is_refused() {
        assert_eq!(parsed(&["--"]), Err(Usage));
        assert_eq!(parsed(&[]), Err(Usage));
        assert_eq!(parsed(&["--start-allowance-ms", "500", "--"]), Err(Usage));
    }

    #[test]
    fn a_host_command_without_the_separator_is_refused() {
        assert_eq!(parsed(&["/usr/bin/garim"]), Err(Usage));
    }

    #[test]
    fn the_start_allowance_can_only_shorten() {
        let allowance = |value: &str| parsed(&["--start-allowance-ms", value, "--", "host"]);
        assert_eq!(allowance("1500").unwrap().1, Duration::from_millis(1500));
        assert_eq!(allowance("10000").unwrap().1, Duration::from_secs(10));
        for refused in ["0", "10001", "-1", "", "ten"] {
            assert_eq!(allowance(refused), Err(Usage), "{refused:?}");
        }
        assert_eq!(parsed(&["--start-allowance-ms"]), Err(Usage));
    }

    /// The unit ends only the helper, never the host it started, and runs
    /// it with a host command after `--`; where it starts is the
    /// installer's.
    #[test]
    fn the_unit_keeps_the_host_and_passes_its_command_after_the_separator() {
        let unit = include_str!("../garim-camera-helper.service");
        let lines: Vec<&str> = unit.lines().filter(|line| !line.starts_with('#')).collect();
        assert!(lines.contains(&"KillMode=process"), "{unit}");
        assert!(lines.contains(&"Restart=on-failure"), "{unit}");
        // Arguments it refuses do not get better by restarting.
        assert!(lines.contains(&"RestartPreventExitStatus=2"), "{unit}");
        let exec: Vec<&&str> = lines
            .iter()
            .filter(|line| line.starts_with("ExecStart="))
            .collect();
        assert_eq!(exec.len(), 1, "{unit}");
        let (_, host) = exec[0].split_once(" -- ").expect("`--` in ExecStart");
        assert!(!host.trim().is_empty(), "{unit}");
        assert!(!lines.contains(&"[Install]"), "{unit}");
    }

    /// The helper probes the lock the app's window start takes: the one
    /// definition of the locks (`garim_vcam::helper::locks`) names the same
    /// directory and file name as `garim-app`, which computes its own (its
    /// settings' directory, where `main` puts the lock, and `instance`'s
    /// file name).
    #[test]
    fn the_host_lock_is_where_the_app_takes_it() {
        use garim_vcam::helper::{APP_DIR, HOST_LOCK};
        let settings = include_str!("../../../../crates/garim-app/src/settings.rs");
        let directory = format!("dirs::config_local_dir().map(|dir| dir.join({APP_DIR:?})");
        assert!(
            settings.contains(&directory),
            "garim-app's settings are not under {directory}"
        );
        let instance = include_str!("../../../../crates/garim-app/src/instance.rs");
        let file = format!("const FILE_NAME: &str = {HOST_LOCK:?};");
        assert!(instance.contains(&file), "garim-app's lock is not {file}");
        // The app's `main` takes the lock in the settings file's directory.
        let main = include_str!("../../../../crates/garim-app/src/main.rs");
        for made in [
            "let settings = garim_app::settings::default_path();",
            "let dir = settings.as_deref().and_then(std::path::Path::parent);",
            "instance::acquire(dir,",
        ] {
            assert!(main.contains(made), "garim-app's main no longer has {made}");
        }
    }
}
