// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's Linux camera helper (ADR-0022, "The helper"): one per user,
//! started at log-in by the autostart entry the host writes when the user
//! turns the start by a reader on (`garim_vcam::helper::Autostart`). It
//! holds Garim Camera's v4l2loopback device with the placeholder while no
//! host feeds it, starts the host when a reader arrives, and lets the
//! device go to it (`garim_vcam::helper`).
//!
//! ```text
//! garim-camera-helper [--start-allowance-ms <1..=10000>] [--config-home <dir>] -- <host command...>
//! ```
//!
//! With `--config-home` (the entry gives it), the helper runs only when
//! that directory is this user's configuration home, the same directory by
//! device and inode, and ends when its entry there is gone. The argument is
//! only compared: the locks and the entry are found from the helper's own
//! environment, as the host finds them.
//!
//! It maps each outcome to an exit code itself, as the app's binary does:
//! 0 when its entry is gone, when another helper of this user already
//! runs, or when the configuration home given is not this user's or
//! cannot be read; 1 when its own lock cannot be tried (no configuration
//! directory, which is always so on a system other than Linux, the
//! directory or file cannot be made, or the lock is not supported there)
//! or the helper stops on an error; 2 for arguments it refuses. `SIGTERM`
//! ends it otherwise.
//!
//! The log goes to standard error and carries call names, error kinds and
//! `errno` values, never a path or the host command.

use std::ffi::OsString;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use garim_vcam::helper::{self, Config, Ended, HelperError, LockPaths};

/// The start allowance, and the longest one accepted: the Windows
/// driver's figure (`platform/windows/src/frame_source.h`,
/// `kStartAllowanceMs`), set with the drivers' once the host's start-up
/// time is measured (ADR-0012 rule 1). The argument can only shorten it.
const START_ALLOWANCE_MS: u64 = 10_000;

/// How many times the helper tries its own lock found held before it
/// leaves it to the other helper, and the pause between two tries: the
/// app's figures for its own one-instance lock (`garim-app`'s
/// `instance::ATTEMPTS` and `instance::PAUSE`, whose module comment gives
/// Firefox's and qBittorrent's handling). A host's `helper_runs` probe
/// holds the lock shared for an instant, which must not end a helper that
/// is starting.
const ATTEMPTS: u32 = 20;
/// See [`ATTEMPTS`].
const PAUSE: Duration = Duration::from_millis(50);

/// Arguments the helper refuses.
#[derive(Debug, PartialEq, Eq)]
struct Usage;

/// What the arguments after the program's name say. Its `Debug` names the
/// type only: it holds paths and the host command, which are never logged.
#[derive(PartialEq, Eq)]
struct Arguments {
    host: Vec<OsString>,
    allowance: Duration,
    /// The configuration home of the host that wrote the entry.
    config_home: Option<PathBuf>,
}

impl std::fmt::Debug for Arguments {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Arguments")
    }
}

fn arguments(args: impl IntoIterator<Item = OsString>) -> Result<Arguments, Usage> {
    let mut args = args.into_iter();
    let mut allowance = START_ALLOWANCE_MS;
    let mut config_home = None;
    loop {
        let arg = args.next().ok_or(Usage)?;
        if arg == "--" {
            break;
        }
        if arg == "--config-home" && config_home.is_none() {
            config_home = Some(PathBuf::from(args.next().ok_or(Usage)?));
            continue;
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
    Ok(Arguments {
        host,
        allowance: Duration::from_millis(allowance),
        config_home,
    })
}

/// Why the helper's own lock was not taken.
#[derive(Debug, PartialEq, Eq)]
enum LockRefusal {
    /// Another helper holds it.
    Held,
    /// It could not be tried: the call that failed and the error's kind.
    Unavailable(&'static str, ErrorKind),
}

/// Makes Garim's configuration directory (as the app's `instance` does)
/// and takes the helper's lock in it, held until the file is dropped. A
/// lock found held is tried again [`ATTEMPTS`] times with `pause` between.
fn own_lock(locks: &LockPaths, pause: &mut dyn FnMut()) -> Result<File, LockRefusal> {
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
    let mut attempt = 1;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(TryLockError::WouldBlock) if attempt < ATTEMPTS => {
                pause();
                attempt += 1;
            }
            Err(TryLockError::WouldBlock) => return Err(LockRefusal::Held),
            Err(TryLockError::Error(error)) => return Err(unavailable("try_lock")(error)),
        }
    }
}

/// The helper's own lock, or the exit code when it is not taken.
fn take_lock(locks: &LockPaths, pause: &mut dyn FnMut()) -> Result<File, u8> {
    match own_lock(locks, pause) {
        Ok(lock) => Ok(lock),
        Err(LockRefusal::Held) => {
            tracing::info!("another camera helper of this user runs");
            Err(0)
        }
        Err(LockRefusal::Unavailable(call, kind)) => {
            tracing::error!(call, ?kind, "the helper's lock cannot be tried");
            Err(1)
        }
    }
}

/// The entry of this user's configuration home when `given` is that home,
/// by identity; the exit code (0) when it is not or cannot be told, before
/// anything is taken. Without `given` (a developer's run), no entry.
fn entry_of(given: Option<&PathBuf>, locks: &LockPaths) -> Result<Option<PathBuf>, u8> {
    let Some(given) = given else {
        return Ok(None);
    };
    let home = locks.dir.parent().ok_or(ErrorKind::NotFound);
    match home.and_then(|home| helper::same_directory(given, home).map(|same| (home, same))) {
        Ok((home, true)) => Ok(Some(helper::entry_path(home))),
        Ok((_, false)) => {
            tracing::warn!(
                kind = "differs",
                "the configuration home given is not this user's; the helper ends"
            );
            Err(0)
        }
        Err(kind) => {
            tracing::warn!(
                ?kind,
                "the configuration home given cannot be compared; the helper ends"
            );
            Err(0)
        }
    }
}

/// The helper's life after its arguments: the comparison, its lock, the
/// run; after its entry's removal the lock is let go and the entry checked
/// once more, and if it is back (the setting turned off and on at once)
/// the helper takes its lock again and runs again. The exit code.
fn serve(
    arguments: &Arguments,
    locks: &LockPaths,
    run: &mut dyn FnMut(Config) -> Result<Ended, HelperError>,
    pause: &mut dyn FnMut(),
) -> u8 {
    let entry = match entry_of(arguments.config_home.as_ref(), locks) {
        Ok(entry) => entry,
        Err(code) => return code,
    };
    let mut said = None;
    loop {
        let lock = match take_lock(locks, pause) {
            Ok(lock) => lock,
            Err(code) => return code,
        };
        let config = Config {
            host: arguments.host.clone(),
            host_lock: locks.host.clone(),
            holding_lock: locks.holding.clone(),
            start_allowance: arguments.allowance,
            entry: entry.clone(),
        };
        match run(config) {
            Ok(Ended::EntryRemoved) => {}
            // Not reached by this program outside Linux: there it exits 1
            // before `run`, since `helper::locks` gives no directory.
            Err(HelperError::Unsupported) => {
                tracing::error!("the camera helper runs on Linux only");
                return 2;
            }
            Err(error) => {
                tracing::error!(%error, "the camera helper stopped");
                return 1;
            }
        }
        // Let go before the check: a host that writes the entry again now
        // and finds no helper's lock starts its own, and then exactly one
        // of the two takes the lock.
        drop(lock);
        let back = entry
            .as_deref()
            .is_some_and(|entry| helper::entry_present(entry, &mut said));
        if !back {
            return 0;
        }
        tracing::info!("the camera helper's autostart entry is back; the helper runs again");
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
    let Ok(arguments) = arguments(std::env::args_os().skip(1)) else {
        tracing::error!(
            "usage: garim-camera-helper [--start-allowance-ms <1..=10000>] [--config-home <dir>] -- <host command...>"
        );
        return ExitCode::from(2);
    };
    let Some(locks) = helper::locks() else {
        tracing::error!(call = "config_local_dir", kind = ?ErrorKind::NotFound, "no configuration directory");
        return ExitCode::from(1);
    };
    ExitCode::from(serve(&arguments, &locks, &mut helper::run, &mut || {
        std::thread::sleep(PAUSE);
    }))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn parsed(args: &[&str]) -> Result<Arguments, Usage> {
        arguments(args.iter().map(OsString::from))
    }

    #[test]
    fn the_host_command_follows_the_separator() {
        let parsed = parsed(&["--", "/usr/bin/garim", "--tray"]).unwrap();
        assert_eq!(
            parsed.host,
            [OsString::from("/usr/bin/garim"), OsString::from("--tray")]
        );
        assert_eq!(parsed.allowance, Duration::from_secs(10));
        assert_eq!(parsed.config_home, None);
    }

    #[test]
    fn an_empty_host_command_is_refused() {
        assert_eq!(parsed(&["--"]), Err(Usage));
        assert_eq!(parsed(&[]), Err(Usage));
        assert_eq!(parsed(&["--start-allowance-ms", "500", "--"]), Err(Usage));
        assert_eq!(
            parsed(&["--config-home", "/home/u/.config", "--"]),
            Err(Usage)
        );
    }

    #[test]
    fn a_host_command_without_the_separator_is_refused() {
        assert_eq!(parsed(&["/usr/bin/garim"]), Err(Usage));
    }

    #[test]
    fn the_start_allowance_can_only_shorten() {
        let allowance = |value: &str| parsed(&["--start-allowance-ms", value, "--", "host"]);
        assert_eq!(
            allowance("1500").unwrap().allowance,
            Duration::from_millis(1500)
        );
        assert_eq!(
            allowance("10000").unwrap().allowance,
            Duration::from_secs(10)
        );
        for refused in ["0", "10001", "-1", "", "ten"] {
            assert_eq!(allowance(refused), Err(Usage), "{refused:?}");
        }
        assert_eq!(parsed(&["--start-allowance-ms"]), Err(Usage));
    }

    #[test]
    fn the_config_home_is_taken_once_before_the_separator() {
        let both = parsed(&[
            "--start-allowance-ms",
            "1500",
            "--config-home",
            "/home/a user/.config",
            "--",
            "/usr/bin/garim",
        ])
        .unwrap();
        assert_eq!(
            both.config_home,
            Some(PathBuf::from("/home/a user/.config"))
        );
        assert_eq!(both.allowance, Duration::from_millis(1500));
        // After the separator it belongs to the host.
        let host = parsed(&["--", "/usr/bin/garim", "--config-home", "/x"]).unwrap();
        assert_eq!(host.config_home, None);
        assert_eq!(host.host.len(), 3);
        assert_eq!(parsed(&["--config-home"]), Err(Usage));
        assert_eq!(
            parsed(&["--config-home", "/a", "--config-home", "/b", "--", "h"]),
            Err(Usage)
        );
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

    /// The figures of the lock's retries are the app's own.
    #[test]
    fn the_lock_is_retried_with_the_apps_figures() {
        let instance = include_str!("../../../../crates/garim-app/src/instance.rs");
        assert!(instance.contains(&format!("pub const ATTEMPTS: u32 = {ATTEMPTS};")));
        assert!(instance.contains(&format!(
            "pub const PAUSE: Duration = Duration::from_millis({});",
            PAUSE.as_millis()
        )));
    }

    // --- the configuration home, the lock and the entry ------------------

    /// A configuration home of a test, under the system's temporary
    /// directory, removed when dropped.
    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Home {
            let path = std::env::temp_dir().join(format!(
                "garim-helper-main-test-{}-{name}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(path.join("home")).unwrap();
            Home(path)
        }

        /// The configuration home itself.
        fn home(&self) -> PathBuf {
            self.0.join("home")
        }

        fn locks(&self) -> LockPaths {
            let dir = self.home().join(helper::APP_DIR);
            LockPaths {
                host: dir.join(helper::HOST_LOCK),
                helper: dir.join(helper::HELPER_LOCK),
                holding: dir.join(helper::HOLDING_LOCK),
                dir,
            }
        }

        #[cfg(unix)]
        fn entry(&self) -> PathBuf {
            helper::entry_path(&self.home())
        }

        #[cfg(unix)]
        fn write_entry(&self) {
            std::fs::create_dir_all(self.entry().parent().unwrap()).unwrap();
            std::fs::write(self.entry(), "[Desktop Entry]\n").unwrap();
        }

        fn arguments(&self, config_home: &Path) -> Arguments {
            Arguments {
                host: vec!["/usr/bin/garim".into()],
                allowance: Duration::from_secs(10),
                config_home: Some(config_home.to_path_buf()),
            }
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_config_home_that_differs_exits_zero_and_takes_nothing() {
        let home = Home::new("differs");
        let other = home.0.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let mut runs = 0;
        for given in [other.clone(), home.0.join("missing")] {
            let code = serve(
                &home.arguments(&given),
                &home.locks(),
                &mut |_| {
                    runs += 1;
                    Ok(Ended::EntryRemoved)
                },
                &mut || {},
            );
            assert_eq!(code, 0);
        }
        assert_eq!(runs, 0);
        assert!(!home.locks().dir.exists(), "the lock's directory was made");
    }

    #[cfg(unix)]
    #[test]
    fn a_config_home_that_is_a_symlink_to_the_same_directory_runs() {
        let home = Home::new("symlink");
        let link = home.0.join("link");
        std::os::unix::fs::symlink(home.home(), &link).unwrap();
        home.write_entry();
        let mut entries = Vec::new();
        let code = serve(
            &home.arguments(&link),
            &home.locks(),
            &mut |config| {
                entries.push(config.entry.clone());
                std::fs::remove_file(home.entry()).unwrap();
                Ok(Ended::EntryRemoved)
            },
            &mut || {},
        );
        assert_eq!(code, 0);
        // The entry is the one of the helper's own home, not of the link.
        assert_eq!(entries, [Some(home.entry())]);
    }

    #[test]
    fn a_helper_lock_held_shared_for_an_instant_does_not_end_the_starting_helper() {
        let home = Home::new("probe");
        std::fs::create_dir_all(home.locks().dir).unwrap();
        let mut probe = Some(File::create(home.locks().helper).unwrap());
        probe.as_ref().unwrap().try_lock_shared().unwrap();
        let mut pauses = 0;
        let lock = own_lock(&home.locks(), &mut || {
            pauses += 1;
            if pauses == 3 {
                probe = None;
            }
        });
        assert!(lock.is_ok(), "{lock:?}");
        assert_eq!(pauses, 3);
        // Held for good: given up after the attempts, no pause after the
        // last.
        let mut pauses = 0;
        assert_eq!(
            own_lock(&home.locks(), &mut || pauses += 1).err(),
            Some(LockRefusal::Held)
        );
        assert_eq!(pauses, ATTEMPTS - 1);
    }

    /// Unix only: the configuration home is compared by device and inode
    /// (`same_directory`), which answers `Unsupported` elsewhere.
    #[cfg(unix)]
    #[test]
    fn an_entry_rewritten_while_the_helper_ends_leaves_one_helper() {
        let home = Home::new("rewritten");
        home.write_entry();
        // The entry is written again before the helper looks: it runs on.
        let mut runs = 0;
        let code = serve(
            &home.arguments(&home.home()),
            &home.locks(),
            &mut |_| {
                runs += 1;
                if runs == 2 {
                    std::fs::remove_file(home.entry()).unwrap();
                }
                Ok(Ended::EntryRemoved)
            },
            &mut || {},
        );
        assert_eq!((code, runs), (0, 2));
        // A helper the host started meanwhile took the lock: this one
        // leaves it the device and exits 0.
        home.write_entry();
        let other = File::create(home.locks().helper).unwrap();
        other.try_lock().unwrap();
        let mut pauses = 0;
        assert_eq!(take_lock(&home.locks(), &mut || pauses += 1).err(), Some(0));
        assert_eq!(pauses, ATTEMPTS - 1);
    }

    /// Unix only: the configuration home is compared by device and inode
    /// (`same_directory`), which answers `Unsupported` elsewhere.
    #[cfg(unix)]
    #[test]
    fn a_check_that_fails_in_main_and_in_run_counts_as_present() {
        let home = Home::new("failing");
        // The `autostart` directory is a file: the check fails (`ENOTDIR`).
        let autostart = home.entry().parent().unwrap().to_path_buf();
        let mut runs = 0;
        let code = serve(
            &home.arguments(&home.home()),
            &home.locks(),
            &mut |_| {
                runs += 1;
                if runs == 1 {
                    std::fs::write(&autostart, "").unwrap();
                } else {
                    std::fs::remove_file(&autostart).unwrap();
                }
                Ok(Ended::EntryRemoved)
            },
            &mut || {},
        );
        assert_eq!((code, runs), (0, 2), "a failed check counted as gone");
    }

    #[test]
    fn the_arguments_debug_carries_no_path() {
        let parsed = parsed(&["--config-home", "/home/u/.config", "--", "/usr/bin/garim"]);
        assert_eq!(format!("{parsed:?}"), "Ok(Arguments)");
    }
}
