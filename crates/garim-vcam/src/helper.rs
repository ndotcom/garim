// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's Linux camera helper (ADR-0022, "The helper"): holds Garim
//! Camera's v4l2loopback device with the placeholder while no host feeds
//! it, starts the host when a reader arrives, and lets the device go to it.
//! The types are the same on every system, so the helper's binary builds
//! everywhere with no `cfg` of its own; only [`run`]'s body differs, and
//! outside Linux it answers [`HelperError::Unsupported`].
//!
//! The helper is started by a per-user autostart entry
//! (`<configuration home>/autostart/garim-camera-helper.desktop`) that the
//! host writes when the user turns the start by a reader on
//! ([`Autostart::enable`]) and removes when it is turned off
//! ([`Autostart::disable`]). The entry's existence is the setting: there is
//! no second record of it, as KeePassXC (`src/gui/osutils/nixutils/
//! NixUtils.cpp` at 2.7.10, L128-131) and Nextcloud
//! (`src/common/utility_unix.cpp` at v3.16.0, L75-78) read theirs. The
//! helper ends itself when the entry is gone. No path is ever logged or
//! carried by an error; the entry's text is the only place one is
//! written.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// What the helper is started with. No `Debug`: it holds paths, which are
/// never logged.
#[derive(Clone)]
pub struct Config {
    /// The command that starts the host: program and arguments (the
    /// autostart entry gives them after `--`). Run on a reader's arrival
    /// when no host is running.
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
    /// The helper's own autostart entry ([`entry_path`] of this user's
    /// configuration home), when the helper was started by it: [`run`]
    /// returns [`Ended::EntryRemoved`] once it is gone, and starts no host
    /// while it is gone. `None` (a developer's run): the helper never ends
    /// on its own.
    pub entry: Option<PathBuf>,
}

/// Why [`run`] returned without an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// [`Config::entry`] is gone: the user turned the start by a reader
    /// off. The device has been let go and the holding lock released.
    EntryRemoved,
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
/// The autostart entry's file name in `<configuration home>/autostart`.
pub const ENTRY_NAME: &str = "garim-camera-helper.desktop";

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

/// The autostart entry of the configuration home `config_home` (the
/// parent of [`LockPaths::dir`]). Makes and opens nothing.
pub fn entry_path(config_home: &Path) -> PathBuf {
    config_home.join("autostart").join(ENTRY_NAME)
}

/// Whether the autostart entry at `entry` exists. A check that fails (the
/// directory unreadable, a path through a file) counts as present: an
/// error must not end a helper the user did not turn off. Warned when the
/// error's kind differs from `said`, which keeps the last one warned.
/// The one rule of existence, used by the helper's run and its program.
pub fn entry_present(entry: &Path, said: &mut Option<ErrorKind>) -> bool {
    match entry.try_exists() {
        Ok(exists) => {
            *said = None;
            exists
        }
        Err(error) => {
            let kind = error.kind();
            if *said != Some(kind) {
                tracing::warn!(
                    ?kind,
                    "whether the autostart entry exists cannot be told; counted as present"
                );
                *said = Some(kind);
            }
            true
        }
    }
}

/// [`entry_present`] of the helper's entry when it was given one; a helper
/// given none (a developer's run) has nothing to lose: always `true`.
#[cfg_attr(
    all(not(target_os = "linux"), not(all(test, unix))),
    expect(
        dead_code,
        reason = "the helper's run exists on Linux only; its test runs on Unix"
    )
)]
pub(crate) fn entry_present_of(entry: Option<&Path>, said: &mut Option<ErrorKind>) -> bool {
    entry.is_none_or(|entry| entry_present(entry, said))
}

/// Whether `a` and `b` are the same directory, by identity (device and
/// inode, symbolic links followed), not by their text: a trailing slash or
/// a link to it is the same directory, as gnulib's `SAME_INODE`
/// (`lib/same-inode.h` at v1.0, L38-46) and the `same-file` crate
/// (`src/unix.rs` at 1.0.6, L30-33) compare files. A file that is not a
/// directory is not the same. The error's kind when either cannot be read,
/// and `Unsupported` outside Unix.
pub fn same_directory(a: &Path, b: &Path) -> Result<bool, ErrorKind> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let a = std::fs::metadata(a).map_err(|error| error.kind())?;
        let b = std::fs::metadata(b).map_err(|error| error.kind())?;
        Ok(a.is_dir() && b.is_dir() && a.dev() == b.dev() && a.ino() == b.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        Err(ErrorKind::Unsupported)
    }
}

/// Runs the helper. On Linux it returns `Ok` only when [`Config::entry`]
/// is gone ([`Ended::EntryRemoved`], after letting the device go), and an
/// error that cannot be waited out: [`HelperError::Watches`] or
/// [`HelperError::Placeholder`]; `SIGTERM` (whose default action ends the
/// process; every descriptor then closes and the module releases what the
/// helper held) ends it otherwise. Elsewhere always
/// [`HelperError::Unsupported`].
pub fn run(config: Config) -> Result<Ended, HelperError> {
    run_here(config)
}

#[cfg(target_os = "linux")]
use crate::linux::helper::run as run_here;

#[cfg(not(target_os = "linux"))]
fn run_here(config: Config) -> Result<Ended, HelperError> {
    let _ = config;
    Err(HelperError::Unsupported)
}

// --- the start by a reader: the autostart entry ---------------------------

/// The start by a reader, as the user's setting sees it: the autostart
/// entry that starts the camera helper at log-in. Its existence is the
/// setting ([`Autostart::state`]). No `Debug`: it holds paths, which are
/// never logged.
#[derive(Clone)]
pub struct Autostart {
    helper: PathBuf,
    host: Vec<OsString>,
}

/// What [`Autostart::state`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryState {
    /// No entry: the start by a reader is off.
    Absent,
    /// An entry byte for byte as [`Autostart::enable`] would write it.
    Current,
    /// An entry with other bytes: edited by the user or a desktop's tool
    /// (`Hidden=true`, for one), written by another installation of Garim,
    /// or naming a helper that moved. It may not be in effect.
    Differs,
}

/// What [`Autostart::enable`] and [`Autostart::start_helper`] did about
/// the helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelperStart {
    /// The helper was spawned. Not "it runs": whether it runs is
    /// [`helper_runs`]'s to say, later; a spawned helper may end at once
    /// (another took its lock, or its configuration home differs).
    Started,
    /// A helper's lock reads held: none was spawned.
    AlreadyRunning,
    /// [`Autostart::start_helper`] only: the entry is not this
    /// installation's ([`EntryState::Absent`] or [`EntryState::Differs`]),
    /// so the start by a reader is not in effect as Garim set it: none was
    /// spawned. Not an error: it is the setting's state, which the window
    /// shows from [`Autostart::state`].
    NotEnabled,
}

/// Why an [`Autostart`] call failed. No variant carries a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AutostartError {
    /// Not Linux: there is no camera helper.
    #[error("the start by a reader exists on Linux only")]
    Unsupported,
    /// There is no configuration directory (no home).
    #[error("there is no configuration directory")]
    NoConfigurationHome,
    /// A development build: it writes no entry and starts no helper, so a
    /// development host never arms an installed helper nor the reverse.
    #[error("a development build does not set up the start by a reader")]
    DevelopmentBuild,
    /// The entry could not be read: the error's kind.
    #[error("the autostart entry could not be read: {kind}")]
    Read {
        /// The kind of the failed read.
        kind: ErrorKind,
    },
    /// The entry or its directory could not be written or removed: the
    /// error's kind; `InvalidInput` for a path the entry cannot carry
    /// unchanged (not UTF-8, a control character, a backslash).
    #[error("the autostart entry could not be written: {kind}")]
    Write {
        /// The kind of the failed call.
        kind: ErrorKind,
    },
    /// The helper could not be spawned: the error's kind.
    #[error("the camera helper could not be started: {kind}")]
    Start {
        /// The kind of the failed spawn.
        kind: ErrorKind,
    },
}

/// Whether this build may write the entry and start the helper.
const RELEASE: bool = !cfg!(debug_assertions);

/// What the calls reach outside the process; the tests give their own.
struct Reach<'a> {
    release: bool,
    home: Result<PathBuf, AutostartError>,
    write: &'a mut dyn FnMut(&mut File, &[u8]) -> io::Result<()>,
    /// Whether a lock file reads held ([`lock_held`]).
    probe: &'a mut dyn FnMut(&Path) -> Option<bool>,
    spawn: &'a mut dyn FnMut(&mut Command) -> io::Result<()>,
}

/// This user's configuration home: the parent of [`LockPaths::dir`].
fn system_home() -> Result<PathBuf, AutostartError> {
    if !cfg!(target_os = "linux") {
        return Err(AutostartError::Unsupported);
    }
    locks()
        .and_then(|locks| locks.dir.parent().map(Path::to_path_buf))
        .ok_or(AutostartError::NoConfigurationHome)
}

fn write_all(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    io::Write::write_all(file, bytes)
}

/// Spawns and drops the `Child`: it is not waited for (a helper that ends
/// before the host is a zombie until the host exits).
fn spawn_detached(command: &mut Command) -> io::Result<()> {
    command.spawn().map(drop)
}

impl Autostart {
    /// `helper`: the helper's program, absolute. `host`: the command the
    /// helper runs for a reader, its program absolute. Neither is checked
    /// to exist here (`TryExec` does that at log-in).
    pub fn new(helper: PathBuf, host: Vec<OsString>) -> Autostart {
        Autostart { helper, host }
    }

    /// Whether the entry is there and what this installation would write.
    /// Reads only. `Unsupported`, `NoConfigurationHome`, or `Read` with
    /// the kind of a read that failed other than for a missing file.
    pub fn state(&self) -> Result<EntryState, AutostartError> {
        self.state_in(&system_home()?)
    }

    /// The user's act of turning the start by a reader on: always writes
    /// the entry (atomically: a temporary file in the same directory,
    /// synced, renamed over it), taking over an entry another installation
    /// wrote, then starts the helper unless a helper's lock reads held.
    /// The entry is written before the lock is probed, so a helper that is
    /// ending sees it again and runs on. Fails, in this order, with
    /// `DevelopmentBuild` (writing and starting nothing), `Unsupported`,
    /// `NoConfigurationHome`, `Write` (nothing started; `InvalidInput` for a
    /// helper or host program that is not absolute, or a path the entry
    /// cannot carry), `Start` (the entry is written).
    pub fn enable(&self) -> Result<HelperStart, AutostartError> {
        self.enable_with(&mut Reach {
            release: RELEASE,
            home: system_home(),
            write: &mut write_all,
            probe: &mut lock_held,
            spawn: &mut spawn_detached,
        })
    }

    /// A host's start: writes nothing. Unless the entry is
    /// [`EntryState::Current`] it answers [`HelperStart::NotEnabled`] and
    /// starts nothing; else it starts the helper unless a helper's lock
    /// reads held, and starts it when that cannot be told (the helper's own
    /// lock then decides). Fails with `DevelopmentBuild` first, then
    /// `Unsupported`, `NoConfigurationHome`, `Write { InvalidInput }` (as
    /// [`Autostart::enable`]), `Read` or `Start`.
    pub fn start_helper(&self) -> Result<HelperStart, AutostartError> {
        self.start_helper_with(&mut Reach {
            release: RELEASE,
            home: system_home(),
            write: &mut write_all,
            probe: &mut lock_held,
            spawn: &mut spawn_detached,
        })
    }

    /// The user's act of turning the start by a reader off: removes
    /// whatever entry is there (also one another installation wrote, whose
    /// running helper then ends too). A missing entry is `Ok`. The running
    /// helper ends itself on seeing it gone. `DevelopmentBuild` first
    /// (a development host must not remove an installed build's entry),
    /// then `Unsupported`, `NoConfigurationHome`, or `Write` with the
    /// removal's kind.
    pub fn disable(&self) -> Result<(), AutostartError> {
        disable_with(RELEASE, system_home())
    }

    /// Anything at the entry's path that is not a regular file (symbolic
    /// links followed, as a desktop follows them) is `Differs` and is not
    /// read: a FIFO there must not block. At most the expected text's
    /// length and one byte are read.
    fn state_in(&self, home: &Path) -> Result<EntryState, AutostartError> {
        let entry = entry_path(home);
        let read_failed = |error: io::Error| AutostartError::Read { kind: error.kind() };
        match std::fs::metadata(&entry) {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => return Ok(EntryState::Differs),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(EntryState::Absent),
            Err(error) => return Err(read_failed(error)),
        }
        // An entry this installation cannot write is not its own.
        let Ok(text) = self.text(home) else {
            return Ok(EntryState::Differs);
        };
        let Some(found) = read_regular(&entry, text.len() + 1).map_err(read_failed)? else {
            return Ok(EntryState::Differs);
        };
        Ok(if found == text.as_bytes() {
            EntryState::Current
        } else {
            EntryState::Differs
        })
    }

    fn enable_with(&self, reach: &mut Reach<'_>) -> Result<HelperStart, AutostartError> {
        if !reach.release {
            return Err(AutostartError::DevelopmentBuild);
        }
        let home = reach.home.clone()?;
        let text = self.text(&home)?;
        write_entry(&entry_path(&home), text.as_bytes(), reach.write)?;
        self.start_in(&home, reach)
    }

    fn start_helper_with(&self, reach: &mut Reach<'_>) -> Result<HelperStart, AutostartError> {
        if !reach.release {
            return Err(AutostartError::DevelopmentBuild);
        }
        let home = reach.home.clone()?;
        self.text(&home)?;
        if self.state_in(&home)? != EntryState::Current {
            return Ok(HelperStart::NotEnabled);
        }
        self.start_in(&home, reach)
    }

    /// Starts the helper unless its lock in `home` reads held. "A helper's
    /// lock reads held" comes first so two are not raced into being; if
    /// two start anyway, the helper's own lock ends the second.
    fn start_in(&self, home: &Path, reach: &mut Reach<'_>) -> Result<HelperStart, AutostartError> {
        if (reach.probe)(&home.join(APP_DIR).join(HELPER_LOCK)) == Some(true) {
            return Ok(HelperStart::AlreadyRunning);
        }
        (reach.spawn)(&mut self.command(home))
            .map_err(|error| AutostartError::Start { kind: error.kind() })?;
        Ok(HelperStart::Started)
    }

    /// The helper's command line, as the entry's `Exec` gives it. Its
    /// output goes nowhere (a helper started at log-in logs to the
    /// session's journal through the desktop; this one has none of its
    /// own), and it gets a process group of its own, so a terminal's
    /// interrupt to the host does not reach it.
    fn command(&self, home: &Path) -> Command {
        let mut command = Command::new(&self.helper);
        command
            .arg("--config-home")
            .arg(home)
            .arg("--")
            .args(&self.host)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        command
    }

    /// The entry's text for configuration home `home`. `Exec` follows the
    /// Desktop Entry Specification's "The Exec key" ([`exec_argument`]);
    /// `TryExec` holds the helper's bare path. No `X-systemd-skip` (Garim
    /// ships no unit) and no `OnlyShowIn`; `X-GNOME-Autostart-enabled` is
    /// for gnome-session, while systemd's generator reads only `Hidden`
    /// and `X-systemd-skip` (`src/xdg-autostart-generator/
    /// xdg-autostart-service.c` at v257, L323-331). `Name` is not
    /// translated: an autostart list is the only place it shows.
    ///
    /// A helper or host program that is not absolute (or no host program)
    /// is refused as `InvalidInput`: the entry runs at log-in from no known
    /// directory, and systemd's generator looks a bare name up in its own
    /// `$PATH` (`xdg-autostart-service.c` at v257, L383-390).
    fn text(&self, home: &Path) -> Result<String, AutostartError> {
        let absolute = self.helper.is_absolute()
            && self
                .host
                .first()
                .is_some_and(|program| Path::new(program).is_absolute());
        if !absolute {
            return Err(AutostartError::Write {
                kind: ErrorKind::InvalidInput,
            });
        }
        let helper = plain(self.helper.as_os_str())?;
        let fixed = [
            OsStr::new("--config-home"),
            home.as_os_str(),
            OsStr::new("--"),
        ];
        let mut exec = exec_argument(helper);
        for argument in fixed
            .into_iter()
            .chain(self.host.iter().map(OsString::as_os_str))
        {
            exec.push(' ');
            exec.push_str(&exec_argument(plain(argument)?));
        }
        Ok(format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Garim camera helper\n\
             Exec={exec}\n\
             TryExec={helper}\n\
             NoDisplay=true\n\
             X-GNOME-Autostart-enabled=true\n"
        ))
    }
}

/// `value` as text the entry carries unchanged, or `InvalidInput`: not
/// UTF-8, a control character (a newline among them) or a backslash is
/// refused, so no entry is written that a desktop could read differently
/// from what was meant. A backslash because systemd's generator unescapes
/// the value, splits it unquoting, and unescapes each argument again
/// (`src/xdg-autostart-generator/xdg-autostart-service.c` at v257,
/// L94-135, L389, L401-403), so one written by the specification's rules
/// does not come back.
fn plain(value: &OsStr) -> Result<&str, AutostartError> {
    value
        .to_str()
        .filter(|text| !text.chars().any(|c| c.is_control() || c == '\\'))
        .ok_or(AutostartError::Write {
            kind: ErrorKind::InvalidInput,
        })
}

/// The specification's reserved characters: an argument with one of them
/// (or empty) is quoted.
const RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`";

/// One argument of `Exec` by the Desktop Entry Specification ("The Exec
/// key"): `%` doubled; an argument with a reserved character (or empty)
/// enclosed in double quotes with `"`, `` ` ``, `$` and `\` escaped by a
/// backslash, and that backslash then escaped by the string rule (`\\`),
/// which the specification applies before the quoting. Nextcloud quotes
/// its program (`src/common/utility_unix.cpp` at v3.16.0, L105); Garim
/// quotes every argument that needs it, since a home may hold a space.
fn exec_argument(argument: &str) -> String {
    let argument = argument.replace('%', "%%");
    if !argument.is_empty() && !argument.contains(|c| RESERVED.contains(c)) {
        return argument;
    }
    let mut quoted = String::from("\"");
    for c in argument.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push_str("\\\\");
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

/// Writes `bytes` as the entry at `entry` through a temporary file in the
/// same directory (named `<entry>.<pid>`, which does not end in
/// `.desktop`, so no desktop takes it for an entry; GLib names its own
/// `<name>.XXXXXX`, `glib/gfileutils.c` at 2.82.0, L1366), written with
/// `write`, synced and renamed over the entry, as GLib's
/// `g_file_set_contents` does (L1041, L1210). The temporary file is
/// removed on any failure; whatever was at its name before is removed
/// first and the file is made new (never following what was there), with
/// mode 0644 at creation, as the precedents' files are. Left-over
/// siblings of processes that are gone are removed ([`left_over`]). An
/// entry that was a symbolic link is replaced by a plain file.
fn write_entry(
    entry: &Path,
    bytes: &[u8],
    write: &mut dyn FnMut(&mut File, &[u8]) -> io::Result<()>,
) -> Result<(), AutostartError> {
    let failed = |error: io::Error| AutostartError::Write { kind: error.kind() };
    let invalid = AutostartError::Write {
        kind: ErrorKind::InvalidInput,
    };
    let dir = entry.parent().ok_or(invalid)?;
    std::fs::create_dir_all(dir).map_err(failed)?;
    remove_left_overs(dir);
    let temporary = dir.join(format!("{ENTRY_NAME}.{}", std::process::id()));
    match std::fs::remove_file(&temporary) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(failed(error)),
        _ => {}
    }
    let written =
        write_temporary(&temporary, bytes, write).and_then(|()| std::fs::rename(&temporary, entry));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written.map_err(failed)
}

fn write_temporary(
    path: &Path,
    bytes: &[u8],
    write: &mut dyn FnMut(&mut File, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o644);
    let mut file = options.open(path)?;
    write(&mut file, bytes)?;
    file.sync_all()
}

/// The temporary files of earlier writes (a process killed between its
/// open and its rename) removed: each `<entry>.<digits>` whose process is
/// gone. One of a process that still runs (another host writing at this
/// moment) is left, and so is this process's own, which the write itself
/// replaces. Errors are ignored: a left-over file harms nothing.
fn remove_left_overs(dir: &Path) {
    let Ok(names) = std::fs::read_dir(dir) else {
        return;
    };
    for name in names.flatten().map(|found| found.file_name()) {
        if name.to_str().is_some_and(left_over) {
            let _ = std::fs::remove_file(dir.join(name));
        }
    }
}

/// Whether `name` is a temporary entry file of a process that is gone:
/// `<entry>.<digits>`, the digits a process id other than this one's, with
/// no `/proc/<pid>`. Without `/proc` (not Linux) whether a process runs
/// cannot be told, and every such file is kept.
fn left_over(name: &str) -> bool {
    let Some(pid) = name
        .strip_prefix(ENTRY_NAME)
        .and_then(|rest| rest.strip_prefix('.'))
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
    else {
        return false;
    };
    let proc = Path::new("/proc");
    pid != std::process::id().to_string() && proc.join("self").exists() && !proc.join(pid).exists()
}

/// Up to `limit` bytes of the file at `path`, if it is a regular file once
/// opened (`None` otherwise). On Linux the open does not block, so a FIFO
/// put there after the caller's check is not waited on.
fn read_regular(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    let mut found = Vec::new();
    io::Read::read_to_end(
        &mut io::Read::take(file, u64::try_from(limit).unwrap_or(u64::MAX)),
        &mut found,
    )?;
    Ok(Some(found))
}

fn disable_with(
    release: bool,
    home: Result<PathBuf, AutostartError>,
) -> Result<(), AutostartError> {
    if !release {
        return Err(AutostartError::DevelopmentBuild);
    }
    disable_in(&home?)
}

fn disable_in(home: &Path) -> Result<(), AutostartError> {
    match std::fs::remove_file(entry_path(home)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AutostartError::Write { kind: error.kind() }),
    }
}

/// Whether a helper of this user runs: its lock reads held to a shared,
/// non-blocking try, let go at once. `None` when it cannot be told (no
/// configuration home, not Linux, an error). A [`HelperStart::Started`]
/// says only that a helper was spawned; this says whether one runs.
pub fn helper_runs() -> Option<bool> {
    locks().and_then(|locks| lock_held(&locks.helper))
}

/// Whether another open holds the lock file at `path`: a shared,
/// non-blocking try, let go when the file closes here. No file (no helper
/// ever ran) is `Some(false)`; any other error `None`.
fn lock_held(path: &Path) -> Option<bool> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    match file.try_lock_shared() {
        Ok(()) => Some(false),
        Err(TryLockError::WouldBlock) => Some(true),
        Err(TryLockError::Error(_)) => None,
    }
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

    /// Off Linux every public call answers `Unsupported` (or `None`, or a
    /// development build's refusal first) and reaches nothing: no entry is
    /// written, no lock probed, no helper spawned. Runs on every system
    /// but Linux, Windows included; it touches no path.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn nothing_is_written_outside_linux() {
        let garim = Autostart::new(
            PathBuf::from("/opt/garim/garim-camera-helper"),
            vec!["/opt/garim/garim".into()],
        );
        let reached = std::cell::Cell::new(0);
        let mut write = |_: &mut File, _: &[u8]| {
            reached.set(reached.get() + 1);
            Ok(())
        };
        let mut probe = |_: &Path| {
            reached.set(reached.get() + 1);
            None
        };
        let mut spawn = |_: &mut Command| {
            reached.set(reached.get() + 1);
            Ok(())
        };
        let mut reach = Reach {
            release: true,
            home: system_home(),
            write: &mut write,
            probe: &mut probe,
            spawn: &mut spawn,
        };
        let unsupported = Err(AutostartError::Unsupported);
        assert_eq!(garim.enable_with(&mut reach), unsupported);
        assert_eq!(garim.start_helper_with(&mut reach), unsupported);
        assert_eq!(
            disable_with(true, system_home()),
            Err(AutostartError::Unsupported)
        );
        assert_eq!(reached.get(), 0);
        // The public calls themselves.
        assert_eq!(garim.state(), Err(AutostartError::Unsupported));
        let refused = if cfg!(debug_assertions) {
            AutostartError::DevelopmentBuild
        } else {
            AutostartError::Unsupported
        };
        assert_eq!(garim.enable(), Err(refused));
        assert_eq!(garim.start_helper(), Err(refused));
        assert_eq!(garim.disable(), Err(refused));
        assert_eq!(helper_runs(), None);
        assert_eq!(locks(), None);
        #[cfg(not(unix))]
        assert_eq!(
            same_directory(Path::new("a"), Path::new("a")),
            Err(ErrorKind::Unsupported)
        );
    }

    /// The tests that write and read entries in scratch directories: the
    /// entry's rules want absolute Unix paths without a backslash, which a
    /// temporary directory on Windows is not. The feature exists on Linux
    /// only; macOS runs these too, through the seam.
    #[cfg(unix)]
    mod on_unix {
        use super::super::*;

        /// A fresh directory under the system's temporary directory, removed
        /// when dropped: the configuration home of a test. Never the user's.
        struct Scratch(PathBuf);

        impl Scratch {
            /// Unique per call (a counter), so tests running at once, or one
            /// test calling twice, never share a directory.
            fn new(name: &str) -> Scratch {
                static MADE: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0);
                let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let path = std::env::temp_dir().join(format!(
                    "garim-autostart-test-{}-{name}-{made}",
                    std::process::id()
                ));
                let _ = std::fs::remove_dir_all(&path);
                std::fs::create_dir_all(&path).unwrap();
                Scratch(path)
            }

            fn entry(&self) -> PathBuf {
                entry_path(&self.0)
            }

            fn autostart(&self) -> PathBuf {
                self.0.join("autostart")
            }

            /// The names in the `autostart` directory, sorted; none when it
            /// does not exist.
            fn listed(&self) -> Vec<String> {
                let Ok(entries) = std::fs::read_dir(self.autostart()) else {
                    return Vec::new();
                };
                let mut names: Vec<String> = entries
                    .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                    .collect();
                names.sort();
                names
            }

            /// The helper's lock file made and held exclusively, as a running
            /// helper holds it.
            fn hold_helper_lock(&self) -> File {
                let dir = self.0.join(APP_DIR);
                std::fs::create_dir_all(&dir).unwrap();
                let file = File::create(dir.join(HELPER_LOCK)).unwrap();
                file.try_lock().unwrap();
                file
            }
        }

        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        /// The calls of a test: the scratch home, a release build, the real
        /// write unless replaced, and spawns recorded (program, then each
        /// argument), never run.
        struct Fake {
            release: bool,
            home: Result<PathBuf, AutostartError>,
            write_error: Option<ErrorKind>,
            /// The `autostart` directory's names seen while the write ran.
            seen_while_writing: Vec<String>,
            spawned: Vec<Vec<OsString>>,
            /// Whether the entry existed at each probe of the helper's lock,
            /// and at each spawn.
            entry_at_probe: Vec<bool>,
            entry_at_spawn: Vec<bool>,
        }

        impl Fake {
            fn new(scratch: &Scratch) -> Fake {
                Fake {
                    release: true,
                    home: Ok(scratch.0.clone()),
                    write_error: None,
                    seen_while_writing: Vec::new(),
                    spawned: Vec::new(),
                    entry_at_probe: Vec::new(),
                    entry_at_spawn: Vec::new(),
                }
            }

            fn call<T>(&mut self, scratch: &Scratch, body: impl FnOnce(&mut Reach<'_>) -> T) -> T {
                let write_error = self.write_error;
                let seen = &mut self.seen_while_writing;
                let mut write = |file: &mut File, bytes: &[u8]| {
                    *seen = scratch.listed();
                    match write_error {
                        Some(kind) => Err(io::Error::from(kind)),
                        None => write_all(file, bytes),
                    }
                };
                let at_probe = &mut self.entry_at_probe;
                let mut probe = |lock: &Path| {
                    at_probe.push(scratch.entry().exists());
                    lock_held(lock)
                };
                let spawned = &mut self.spawned;
                let at_spawn = &mut self.entry_at_spawn;
                let mut spawn = |command: &mut Command| {
                    at_spawn.push(scratch.entry().exists());
                    let mut line = vec![command.get_program().to_os_string()];
                    line.extend(command.get_args().map(OsStr::to_os_string));
                    spawned.push(line);
                    Ok(())
                };
                body(&mut Reach {
                    release: self.release,
                    home: self.home.clone(),
                    write: &mut write,
                    probe: &mut probe,
                    spawn: &mut spawn,
                })
            }

            fn enable(
                &mut self,
                scratch: &Scratch,
                autostart: &Autostart,
            ) -> Result<HelperStart, AutostartError> {
                self.call(scratch, |reach| autostart.enable_with(reach))
            }

            fn start_helper(
                &mut self,
                scratch: &Scratch,
                autostart: &Autostart,
            ) -> Result<HelperStart, AutostartError> {
                self.call(scratch, |reach| autostart.start_helper_with(reach))
            }
        }

        fn autostart(helper: &str, host: &[&str]) -> Autostart {
            Autostart::new(
                PathBuf::from(helper),
                host.iter().map(OsString::from).collect(),
            )
        }

        fn garim() -> Autostart {
            autostart(
                "/opt/garim/garim-camera-helper",
                &["/opt/garim/garim", "--tray"],
            )
        }

        /// The `Exec` value as the Desktop Entry Specification reads it ("The
        /// Exec key"): the string escapes undone, then split at unquoted
        /// spaces, a backslash inside quotes escaping the next character, and
        /// `%%` read as `%`. Written here, apart from the writer, so the two
        /// do not share a mistake.
        fn parse_exec(value: &str) -> Vec<String> {
            let mut unescaped = String::new();
            let mut chars = value.chars();
            while let Some(c) = chars.next() {
                if c != '\\' {
                    unescaped.push(c);
                    continue;
                }
                match chars.next() {
                    Some('s') => unescaped.push(' '),
                    Some('n') => unescaped.push('\n'),
                    Some('t') => unescaped.push('\t'),
                    Some('r') => unescaped.push('\r'),
                    Some(other) => unescaped.push(other),
                    None => panic!("a lone backslash at the end: {value:?}"),
                }
            }
            let mut arguments = Vec::new();
            let mut current: Option<String> = None;
            let mut quoted = false;
            let mut chars = unescaped.chars();
            while let Some(c) = chars.next() {
                match (quoted, c) {
                    (false, ' ') => arguments.extend(current.take()),
                    (false, '"') => {
                        quoted = true;
                        current.get_or_insert_with(String::new);
                    }
                    (true, '"') => quoted = false,
                    (true, '\\') => {
                        let next = chars.next().expect("an escaped character");
                        assert!(matches!(next, '"' | '`' | '$' | '\\'), "{next:?}");
                        current.get_or_insert_with(String::new).push(next);
                    }
                    (false, c) => {
                        assert!(!" \t\n\"'\\><~|&;$*?#()`".contains(c), "unquoted {c:?}");
                        current.get_or_insert_with(String::new).push(c);
                    }
                    (true, c) => current.get_or_insert_with(String::new).push(c),
                }
            }
            assert!(!quoted, "an open quote: {value:?}");
            arguments.extend(current);
            arguments
                .into_iter()
                .map(|argument| {
                    assert!(!argument.replace("%%", "").contains('%'), "{argument:?}");
                    argument.replace("%%", "%")
                })
                .collect()
        }

        fn line<'a>(text: &'a str, key: &str) -> &'a str {
            let prefix = format!("{key}=");
            let lines: Vec<&str> = text
                .lines()
                .filter(|line| line.starts_with(&prefix))
                .collect();
            assert_eq!(lines.len(), 1, "{text}");
            &lines[0][prefix.len()..]
        }

        #[test]
        fn the_entry_has_the_helper_the_home_and_the_host_command() {
            let text = garim().text(Path::new("/home/user/.config")).unwrap();
            assert_eq!(
                text,
                "[Desktop Entry]\n\
             Type=Application\n\
             Name=Garim camera helper\n\
             Exec=/opt/garim/garim-camera-helper --config-home /home/user/.config -- /opt/garim/garim --tray\n\
             TryExec=/opt/garim/garim-camera-helper\n\
             NoDisplay=true\n\
             X-GNOME-Autostart-enabled=true\n"
            );
        }

        #[test]
        fn an_argument_with_a_space_a_quote_a_dollar_or_a_percent_is_quoted_by_the_exec_rules() {
            let table: [(&str, &str); 8] = [
                ("/home/a user/.config", r#""/home/a user/.config""#),
                (r#"/x/"q""#, r#""/x/\\"q\\"""#),
                ("/x/$HOME", r#""/x/\\$HOME""#),
                ("/x/`id`", r#""/x/\\`id\\`""#),
                ("/x/100%", "/x/100%%"),
                ("/x/50% off", r#""/x/50%% off""#),
                ("/x/it's", r#""/x/it's""#),
                ("/x/a&b;(c)#d*e?f~g|h<i>j", r#""/x/a&b;(c)#d*e?f~g|h<i>j""#),
            ];
            for (home, written) in table {
                let text = garim().text(Path::new(home)).unwrap();
                let exec = line(&text, "Exec");
                assert!(
                    exec.contains(&format!(" --config-home {written} -- ")),
                    "{exec}"
                );
                assert_eq!(
                    parse_exec(exec),
                    [
                        "/opt/garim/garim-camera-helper",
                        "--config-home",
                        home,
                        "--",
                        "/opt/garim/garim",
                        "--tray"
                    ],
                    "{exec}"
                );
            }
            // The program and the host's arguments are quoted by the same rule,
            // and an empty argument survives.
            let odd = autostart("/opt/my garim/helper", &["/opt/my garim/garim", "", "a\"b"]);
            let text = odd.text(Path::new("/h")).unwrap();
            assert_eq!(
                parse_exec(line(&text, "Exec")),
                [
                    "/opt/my garim/helper",
                    "--config-home",
                    "/h",
                    "--",
                    "/opt/my garim/garim",
                    "",
                    "a\"b"
                ]
            );
            assert_eq!(line(&text, "TryExec"), "/opt/my garim/helper");
        }

        /// Asserts `autostart` is refused as `InvalidInput` by `enable` and
        /// nothing is written or started.
        fn assert_refused(autostart: &Autostart, home: &Path) {
            let scratch = Scratch::new("refused");
            let mut fake = Fake::new(&scratch);
            fake.home = Ok(home.to_path_buf());
            assert_eq!(
                fake.enable(&scratch, autostart),
                Err(AutostartError::Write {
                    kind: ErrorKind::InvalidInput
                })
            );
            assert!(fake.spawned.is_empty());
            assert!(!entry_path(home).exists());
            assert!(!home.join("autostart").exists());
        }

        #[test]
        fn a_path_with_a_newline_or_that_is_not_utf8_is_refused_and_nothing_is_written() {
            let scratch = Scratch::new("newline");
            assert_refused(
                &autostart("/opt/garim/he\nlper", &["/opt/garim/garim"]),
                &scratch.0,
            );
            assert_refused(
                &autostart("/opt/garim/helper", &["/opt/garim/garim", "a\nb"]),
                &scratch.0,
            );
            assert_refused(
                &autostart("/opt/garim/helper", &["/opt/garim/\u{7}"]),
                &scratch.0,
            );
            assert_refused(
                &autostart("/opt/garim/helper", &["/opt/garim/\t"]),
                &scratch.0,
            );
            let home_with_newline = scratch.0.join("a\nb");
            std::fs::create_dir_all(&home_with_newline).unwrap();
            assert_refused(&garim(), &home_with_newline);
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt;
                let not_utf8 = OsStr::from_bytes(b"/opt/garim/\xff");
                assert_refused(
                    &Autostart::new(PathBuf::from(not_utf8), vec!["/opt/garim/garim".into()]),
                    &scratch.0,
                );
                assert_refused(
                    &Autostart::new("/opt/garim/helper".into(), vec![not_utf8.to_os_string()]),
                    &scratch.0,
                );
            }
        }

        #[test]
        fn a_path_with_a_backslash_is_refused() {
            let scratch = Scratch::new("backslash");
            assert_refused(
                &autostart(r"/opt/gar\im/helper", &["/opt/garim/garim"]),
                &scratch.0,
            );
            assert_refused(
                &autostart("/opt/garim/helper", &[r"/opt/gar\im"]),
                &scratch.0,
            );
            let home = scratch.0.join(r"a\b");
            std::fs::create_dir_all(&home).unwrap();
            assert_refused(&garim(), &home);
        }

        #[cfg(unix)]
        fn inode(path: &Path) -> u64 {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata(path).unwrap().ino()
        }

        #[test]
        fn enable_always_writes_and_start_helper_writes_nothing() {
            let scratch = Scratch::new("always");
            let mut fake = Fake::new(&scratch);
            assert_eq!(fake.enable(&scratch, &garim()), Ok(HelperStart::Started));
            let text = garim().text(&scratch.0).unwrap();
            assert_eq!(std::fs::read_to_string(scratch.entry()).unwrap(), text);
            #[cfg(unix)]
            let first = inode(&scratch.entry());
            assert_eq!(fake.enable(&scratch, &garim()), Ok(HelperStart::Started));
            // Written again (renamed over), though the bytes were equal.
            #[cfg(unix)]
            assert_ne!(inode(&scratch.entry()), first);
            assert_eq!(scratch.listed(), [ENTRY_NAME]);
            #[cfg(unix)]
            let second = inode(&scratch.entry());
            assert_eq!(
                fake.start_helper(&scratch, &garim()),
                Ok(HelperStart::Started)
            );
            #[cfg(unix)]
            assert_eq!(inode(&scratch.entry()), second, "start_helper wrote");
            assert_eq!(scratch.listed(), [ENTRY_NAME]);
            assert_eq!(fake.spawned.len(), 3);
            let home = scratch.0.as_os_str().to_os_string();
            for spawned in &fake.spawned {
                assert_eq!(
                    spawned,
                    &[
                        "/opt/garim/garim-camera-helper".into(),
                        "--config-home".into(),
                        home.clone(),
                        "--".into(),
                        "/opt/garim/garim".into(),
                        "--tray".into(),
                    ]
                );
            }
        }

        #[test]
        fn enable_rewrites_an_entry_that_names_another_helper() {
            let scratch = Scratch::new("other");
            let mut fake = Fake::new(&scratch);
            let other = autostart("/usr/lib/garim/garim-camera-helper", &["/usr/bin/garim"]);
            fake.enable(&scratch, &other).unwrap();
            assert_eq!(garim().state_in(&scratch.0), Ok(EntryState::Differs));
            fake.enable(&scratch, &garim()).unwrap();
            assert_eq!(
                std::fs::read_to_string(scratch.entry()).unwrap(),
                garim().text(&scratch.0).unwrap()
            );
        }

        #[test]
        fn a_write_that_fails_reports_its_kind_and_no_path() {
            let scratch = Scratch::new("fails");
            let mut fake = Fake::new(&scratch);
            fake.write_error = Some(ErrorKind::StorageFull);
            let error = fake.enable(&scratch, &garim()).unwrap_err();
            assert_eq!(
                error,
                AutostartError::Write {
                    kind: ErrorKind::StorageFull
                }
            );
            let said = error.to_string();
            assert!(!said.contains('/'), "{said}");
            assert!(!said.contains("garim-autostart-test"), "{said}");
            assert!(fake.spawned.is_empty(), "a failed write starts nothing");
            assert!(!scratch.entry().exists());
        }

        #[test]
        fn the_temporary_name_does_not_end_in_desktop_and_is_removed_on_failure() {
            let scratch = Scratch::new("temporary");
            let mut fake = Fake::new(&scratch);
            fake.write_error = Some(ErrorKind::Interrupted);
            assert!(fake.enable(&scratch, &garim()).is_err());
            let temporary = format!("{ENTRY_NAME}.{}", std::process::id());
            assert_eq!(fake.seen_while_writing, std::slice::from_ref(&temporary));
            assert!(!temporary.ends_with(".desktop"));
            assert_eq!(scratch.listed(), Vec::<String>::new());
            // And on success nothing but the entry is left.
            fake.write_error = None;
            fake.enable(&scratch, &garim()).unwrap();
            assert_eq!(fake.seen_while_writing, [temporary]);
            assert_eq!(scratch.listed(), [ENTRY_NAME]);
        }

        #[test]
        fn enable_writes_the_entry_before_it_probes_or_spawns() {
            let scratch = Scratch::new("order");
            let mut fake = Fake::new(&scratch);
            assert_eq!(fake.enable(&scratch, &garim()), Ok(HelperStart::Started));
            assert_eq!(fake.entry_at_probe, [true]);
            assert_eq!(fake.entry_at_spawn, [true]);
        }

        #[test]
        fn start_helper_starts_nothing_unless_the_entry_is_garims() {
            let scratch = Scratch::new("not-garims");
            let mut fake = Fake::new(&scratch);
            assert_eq!(
                fake.start_helper(&scratch, &garim()),
                Ok(HelperStart::NotEnabled)
            );
            let other = autostart("/usr/lib/garim/garim-camera-helper", &["/usr/bin/garim"]);
            Fake::new(&scratch).enable(&scratch, &other).unwrap();
            assert_eq!(
                fake.start_helper(&scratch, &garim()),
                Ok(HelperStart::NotEnabled)
            );
            assert!(fake.spawned.is_empty());
            assert!(fake.entry_at_probe.is_empty(), "probed for nothing");
            // Its own entry: started.
            Fake::new(&scratch).enable(&scratch, &garim()).unwrap();
            assert_eq!(
                fake.start_helper(&scratch, &garim()),
                Ok(HelperStart::Started)
            );
        }

        #[test]
        fn a_helper_or_host_program_that_is_not_absolute_is_refused() {
            let scratch = Scratch::new("relative");
            for refused in [
                autostart("garim-camera-helper", &["/opt/garim/garim"]),
                autostart("/opt/garim/garim-camera-helper", &["garim", "--tray"]),
                autostart("/opt/garim/garim-camera-helper", &[]),
            ] {
                assert_refused(&refused, &scratch.0);
                let mut fake = Fake::new(&scratch);
                assert_eq!(
                    fake.start_helper(&scratch, &refused),
                    Err(AutostartError::Write {
                        kind: ErrorKind::InvalidInput
                    })
                );
                assert!(fake.spawned.is_empty());
            }
            // A relative argument of the host is its own business.
            assert!(
                autostart("/h", &["/g", "relative"])
                    .text(&scratch.0)
                    .is_ok()
            );
        }

        #[test]
        fn whatever_is_at_the_temporary_name_is_replaced_not_followed() {
            let scratch = Scratch::new("at-temporary");
            std::fs::create_dir_all(scratch.autostart()).unwrap();
            let temporary = scratch
                .autostart()
                .join(format!("{ENTRY_NAME}.{}", std::process::id()));
            std::fs::write(&temporary, "left").unwrap();
            Fake::new(&scratch).enable(&scratch, &garim()).unwrap();
            assert_eq!(garim().state_in(&scratch.0), Ok(EntryState::Current));
            assert_eq!(scratch.listed(), [ENTRY_NAME]);
            #[cfg(unix)]
            {
                let target = scratch.0.join("target");
                std::fs::write(&target, "another file").unwrap();
                std::os::unix::fs::symlink(&target, &temporary).unwrap();
                Fake::new(&scratch).enable(&scratch, &garim()).unwrap();
                assert_eq!(std::fs::read_to_string(&target).unwrap(), "another file");
                assert_eq!(garim().state_in(&scratch.0), Ok(EntryState::Current));
                assert_eq!(scratch.listed(), [ENTRY_NAME]);
            }
        }

        /// A file of another name is never removed; nor, without `/proc`, a
        /// sibling whose process cannot be told gone.
        #[test]
        fn a_file_with_another_name_is_left() {
            let scratch = Scratch::new("other-names");
            std::fs::create_dir_all(scratch.autostart()).unwrap();
            let others = [
                "other.desktop".to_string(),
                format!("{ENTRY_NAME}.tmp"),
                format!("{ENTRY_NAME}."),
                format!("{ENTRY_NAME}.12a"),
                format!("x{ENTRY_NAME}.4194303"),
            ];
            for other in &others {
                std::fs::write(scratch.autostart().join(other), "").unwrap();
            }
            Fake::new(&scratch).enable(&scratch, &garim()).unwrap();
            let mut expected: Vec<String> = others.to_vec();
            expected.push(ENTRY_NAME.to_string());
            expected.sort();
            assert_eq!(scratch.listed(), expected);
            assert!(!left_over(ENTRY_NAME));
            assert!(!left_over(&format!("{ENTRY_NAME}.{}", std::process::id())));
            #[cfg(not(target_os = "linux"))]
            assert!(!left_over(&format!("{ENTRY_NAME}.4194303")));
        }

        /// A process id with no `/proc` entry, scanning down from the largest
        /// a Linux kernel gives (`pid_max` at most 2^22).
        #[cfg(target_os = "linux")]
        fn dead_pid() -> u32 {
            (2..=4_194_304u32)
                .rev()
                .find(|pid| !Path::new("/proc").join(pid.to_string()).exists())
                .unwrap()
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_left_over_sibling_of_a_dead_process_is_removed() {
            let scratch = Scratch::new("dead-sibling");
            std::fs::create_dir_all(scratch.autostart()).unwrap();
            let sibling = format!("{ENTRY_NAME}.{}", dead_pid());
            std::fs::write(scratch.autostart().join(&sibling), "").unwrap();
            assert!(left_over(&sibling));
            Fake::new(&scratch).enable(&scratch, &garim()).unwrap();
            assert_eq!(scratch.listed(), [ENTRY_NAME]);
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_sibling_of_a_live_other_process_is_left() {
            let scratch = Scratch::new("live-sibling");
            std::fs::create_dir_all(scratch.autostart()).unwrap();
            let live = std::os::unix::process::parent_id();
            assert!(Path::new("/proc").join(live.to_string()).exists());
            let sibling = format!("{ENTRY_NAME}.{live}");
            std::fs::write(scratch.autostart().join(&sibling), "theirs").unwrap();
            Fake::new(&scratch).enable(&scratch, &garim()).unwrap();
            let mut expected = vec![ENTRY_NAME.to_string(), sibling.clone()];
            expected.sort();
            assert_eq!(scratch.listed(), expected);
            assert_eq!(
                std::fs::read_to_string(scratch.autostart().join(&sibling)).unwrap(),
                "theirs"
            );
        }

        #[test]
        fn entry_present_of_no_entry_is_present_and_a_failed_check_too() {
            let scratch = Scratch::new("present-of");
            let mut said = None;
            assert!(entry_present_of(None, &mut said));
            assert!(!entry_present_of(Some(&scratch.entry()), &mut said));
            std::fs::create_dir_all(scratch.autostart()).unwrap();
            std::fs::write(scratch.entry(), "").unwrap();
            assert!(entry_present_of(Some(&scratch.entry()), &mut said));
            let through_a_file = scratch.entry().join(ENTRY_NAME);
            assert!(entry_present_of(Some(&through_a_file), &mut said));
            assert!(said.is_some());
        }

        #[test]
        fn disable_removes_the_entry_and_a_missing_entry_is_ok() {
            let scratch = Scratch::new("disable");
            Fake::new(&scratch).enable(&scratch, &garim()).unwrap();
            assert_eq!(disable_in(&scratch.0), Ok(()));
            assert!(!scratch.entry().exists());
            assert_eq!(disable_in(&scratch.0), Ok(()));
            // An entry another installation wrote goes too.
            let other = autostart("/usr/lib/garim/garim-camera-helper", &["/usr/bin/garim"]);
            Fake::new(&scratch).enable(&scratch, &other).unwrap();
            assert_eq!(disable_in(&scratch.0), Ok(()));
            assert!(!scratch.entry().exists());
            // A removal that fails says its kind: the entry is a directory.
            std::fs::create_dir_all(scratch.entry()).unwrap();
            assert!(matches!(
                disable_in(&scratch.0),
                Err(AutostartError::Write { .. })
            ));
        }

        #[test]
        fn a_development_build_writes_nothing() {
            let scratch = Scratch::new("development");
            let mut fake = Fake::new(&scratch);
            fake.release = false;
            assert_eq!(
                fake.enable(&scratch, &garim()),
                Err(AutostartError::DevelopmentBuild)
            );
            assert_eq!(
                fake.start_helper(&scratch, &garim()),
                Err(AutostartError::DevelopmentBuild)
            );
            assert_eq!(fake.spawned.len(), 0);
            assert_eq!(scratch.listed(), Vec::<String>::new());
            // Nor does it remove an entry an installed build wrote.
            Fake::new(&scratch).enable(&scratch, &garim()).unwrap();
            assert_eq!(
                disable_with(false, Ok(scratch.0.clone())),
                Err(AutostartError::DevelopmentBuild)
            );
            assert!(scratch.entry().exists());
            // This very build: the public calls answer before reaching anything.
            #[cfg(debug_assertions)]
            {
                assert_eq!(garim().enable(), Err(AutostartError::DevelopmentBuild));
                assert_eq!(
                    garim().start_helper(),
                    Err(AutostartError::DevelopmentBuild)
                );
                assert_eq!(garim().disable(), Err(AutostartError::DevelopmentBuild));
            }
        }

        #[test]
        fn enable_starts_no_second_helper_while_one_holds_its_lock() {
            let scratch = Scratch::new("second");
            let mut fake = Fake::new(&scratch);
            let helper = scratch.hold_helper_lock();
            let lock = scratch.0.join(APP_DIR).join(HELPER_LOCK);
            assert_eq!(lock_held(&lock), Some(true));
            assert_eq!(
                fake.enable(&scratch, &garim()),
                Ok(HelperStart::AlreadyRunning)
            );
            assert_eq!(
                fake.start_helper(&scratch, &garim()),
                Ok(HelperStart::AlreadyRunning)
            );
            assert!(fake.spawned.is_empty());
            assert!(
                scratch.entry().exists(),
                "the entry is written all the same"
            );
            drop(helper);
            assert_eq!(lock_held(&lock), Some(false));
            // The probe let its own lock go at once.
            let other = File::open(&lock).unwrap();
            assert!(other.try_lock().is_ok());
            drop(other);
            assert_eq!(
                fake.start_helper(&scratch, &garim()),
                Ok(HelperStart::Started)
            );
            assert_eq!(fake.spawned.len(), 1);
            // No lock file (no helper ever ran) is "not running"; one that
            // cannot be opened (a path through a file) cannot be told and the
            // helper is started.
            std::fs::remove_file(&lock).unwrap();
            assert_eq!(lock_held(&lock), Some(false));
            assert_eq!(lock_held(&scratch.entry().join("lock")), None);
        }

        #[test]
        fn state_reads_absent_current_and_differs() {
            let scratch = Scratch::new("state");
            assert_eq!(garim().state_in(&scratch.0), Ok(EntryState::Absent));
            Fake::new(&scratch).enable(&scratch, &garim()).unwrap();
            assert_eq!(garim().state_in(&scratch.0), Ok(EntryState::Current));
            let edited = garim().text(&scratch.0).unwrap() + "Hidden=true\n";
            std::fs::write(scratch.entry(), edited).unwrap();
            assert_eq!(garim().state_in(&scratch.0), Ok(EntryState::Differs));
            // An entry this installation could not have written differs.
            let refused = autostart("/opt/garim/he\nlper", &["/opt/garim/garim"]);
            assert_eq!(refused.state_in(&scratch.0), Ok(EntryState::Differs));
            // A read that fails other than for a missing file says its kind:
            // a path through a file (`ENOTDIR`).
            std::fs::remove_dir_all(scratch.autostart()).unwrap();
            std::fs::write(scratch.autostart(), "").unwrap();
            assert!(matches!(
                garim().state_in(&scratch.0),
                Err(AutostartError::Read { .. })
            ));
        }

        #[test]
        fn state_reads_a_directory_or_a_fifo_as_differs_without_reading() {
            let scratch = Scratch::new("special");
            std::fs::create_dir_all(scratch.entry()).unwrap();
            assert_eq!(garim().state_in(&scratch.0), Ok(EntryState::Differs));
            #[cfg(unix)]
            {
                std::fs::remove_dir(scratch.entry()).unwrap();
                let made = Command::new("mkfifo")
                    .arg(scratch.entry())
                    .status()
                    .unwrap();
                assert!(made.success());
                // A read would block here for want of a writer.
                assert_eq!(garim().state_in(&scratch.0), Ok(EntryState::Differs));
            }
        }

        /// An entry longer than this installation's text is read only that far
        /// and one byte more, and differs.
        #[test]
        fn state_reads_a_long_entry_only_as_far_as_it_needs() {
            let scratch = Scratch::new("long");
            let text = garim().text(&scratch.0).unwrap();
            std::fs::create_dir_all(scratch.autostart()).unwrap();
            std::fs::write(scratch.entry(), format!("{text}{}", "x".repeat(1 << 20))).unwrap();
            assert_eq!(garim().state_in(&scratch.0), Ok(EntryState::Differs));
            let read = read_regular(&scratch.entry(), text.len() + 1)
                .unwrap()
                .unwrap();
            assert_eq!(read.len(), text.len() + 1);
        }

        #[test]
        fn entry_present_counts_a_failed_check_as_present() {
            let scratch = Scratch::new("present");
            let mut said = None;
            assert!(!entry_present(&scratch.entry(), &mut said));
            std::fs::create_dir_all(scratch.autostart()).unwrap();
            std::fs::write(scratch.entry(), "").unwrap();
            assert!(entry_present(&scratch.entry(), &mut said));
            assert_eq!(said, None);
            // A path through a file: the check fails, so it counts as present.
            let through_a_file = scratch.entry().join(ENTRY_NAME);
            assert!(entry_present(&through_a_file, &mut said));
            assert!(said.is_some());
        }

        #[cfg(unix)]
        #[test]
        fn same_directory_is_by_identity() {
            let scratch = Scratch::new("identity");
            let home = scratch.0.join("home");
            let other = scratch.0.join("other");
            std::fs::create_dir_all(&home).unwrap();
            std::fs::create_dir_all(&other).unwrap();
            let link = scratch.0.join("link");
            std::os::unix::fs::symlink(&home, &link).unwrap();
            let file = scratch.0.join("file");
            std::fs::write(&file, "").unwrap();
            assert_eq!(same_directory(&link, &home), Ok(true));
            let mut slashed = home.as_os_str().to_os_string();
            slashed.push("/");
            assert_eq!(same_directory(Path::new(&slashed), &home), Ok(true));
            assert_eq!(same_directory(&home.join("."), &home), Ok(true));
            assert_eq!(same_directory(&other, &home), Ok(false));
            assert_eq!(same_directory(&file, &file), Ok(false));
            assert_eq!(
                same_directory(&scratch.0.join("missing"), &home),
                Err(ErrorKind::NotFound)
            );
        }
    }
}
