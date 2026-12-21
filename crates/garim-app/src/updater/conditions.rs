// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether an install of a downloaded update may go on (ADR-0029, section
//! 7). Pure: every value is one somebody else read, and the answer is the
//! first of twelve conditions, in the order of [`Blocked`], that does not
//! hold, so an unknown, timeless or stale reader count, a volume nobody
//! could read, or a request of the camera's setup still in flight never
//! lets an install go on.

use std::time::Duration;

use garim_vcam::ReaderCount;

use super::manifest::Payload;
use super::{Found, InstallNotHere, InstallRetry, InstallShown, SelfVerdict, Version};
use crate::platform::SweepState;

/// Who asked for the install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nobody: Garim by itself.
    Unattended,
    /// The user pressed the button that installs.
    Pressed,
}

/// Where Garim runs and whether it could replace itself there; read once
/// at start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    /// The running executable's canonical path lies in
    /// `/Applications/Garim.app`.
    pub(crate) in_applications: bool,
    /// The update directory lies on that bundle's volume; `None` when it
    /// could not be read.
    pub(crate) same_volume: Option<bool>,
    /// The user may write `/Applications` and the bundle, as the system
    /// answers from permissions. Not a promise: the install's own rename is
    /// the test.
    pub(crate) writable: bool,
}

impl Place {
    /// A place nobody could read: every row about the place fails, and the
    /// rows before them are still asked first.
    pub(crate) const UNREAD: Place = Place {
        in_applications: false,
        same_volume: None,
        writable: false,
    };

    /// Whether this copy runs from the one place an update can be installed
    /// into: the window asks this and reads no part of the place.
    pub(crate) fn runs_from_applications(&self) -> bool {
        self.in_applications
    }
}

/// What one pass knows. Every field is a value somebody else read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Snapshot {
    /// macOS on Apple silicon.
    pub(crate) offered: bool,
    /// The automatic-update setting (`settings-auto-update`) is on.
    pub(crate) setting_on: bool,
    /// The check at start passed.
    pub(crate) passed: bool,
    /// Where Garim runs.
    pub(crate) place: Place,
    /// A switched-on camera extension of Garim's own is known.
    pub(crate) extension_on: bool,
    /// The camera's setup shows no request in flight: the launch's own
    /// step has ended, none awaits approval and none is replacing. The
    /// caller reads it from the driver's setup snapshot.
    pub(crate) setup_at_rest: bool,
    /// How many applications read Garim Camera, and how long ago that was
    /// read; `None` when no time is known for it.
    pub(crate) readers: (ReaderCount, Option<Duration>),
    /// A count older than this is not a known count.
    pub(crate) readers_fresh_for: Duration,
    /// No capture loop exists (the keeper's phase is idle).
    pub(crate) no_loop: bool,
    /// The window is visible to the user on ANY screen (main, Settings, the
    /// picker, Settings' information screens): NOT the keeper's demand for a preview, which ends
    /// when the main screen is left.
    pub(crate) window_shown: bool,
    /// A zip whose size and hash were verified in this run is present.
    pub(crate) zip_ready: bool,
}

/// Why an install may not go on; the first that applies, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Blocked {
    /// The system is not macOS on Apple silicon.
    NotOffered,
    /// The check at start did not pass.
    NotPassed,
    /// Garim does not run from `/Applications/Garim.app`.
    NotInApplications,
    /// The update directory is on another volume, or that was not read.
    OtherVolume,
    /// The system says the user may not write the place.
    NotWritable,
    /// The automatic-update setting is off (unattended only).
    SettingOff,
    /// No switched-on camera extension is known.
    NoExtension,
    /// A request of the camera's setup is in flight: the system would
    /// resolve it against whatever bundle lies in place when it acts.
    Setup,
    /// A capture loop exists.
    Loop,
    /// The reader count is not a known, fresh zero.
    Readers,
    /// The window is shown (unattended only).
    WindowShown,
    /// No verified zip is present.
    NoZip,
}

/// Whether an install asked for by `asked` may go on as far as this pass
/// can tell. For an unattended one this must ALSO have held for five
/// minutes without a break: the caller gives `standing(Unattended, ..).is_ok()`
/// to `IdleMinutes::tick` as `holds` and installs only when that returns true.
/// A pressed one can meet two short-lived blocks: a press made within
/// seconds of a start is told `Blocked::Setup` while the launch's own
/// request of the camera's setup is still alive, and a press made on 버전
/// is told `Blocked::Loop` while the main screen's preview is ending. For
/// either the caller asks again on later passes for a short bound before it
/// gives up.
pub(crate) fn standing(asked: Asked, now: &Snapshot) -> Result<(), Blocked> {
    lasting(now.offered, now.passed, Some(&now.place))?;
    let unattended = asked == Asked::Unattended;
    // Written out: `ReaderCount` has no conversion to a number, so an
    // unknown count can never read as zero.
    let nobody_reads = match now.readers {
        (ReaderCount::Known(0), Some(age)) => age <= now.readers_fresh_for,
        (ReaderCount::Known(_) | ReaderCount::Unknown, _) => false,
    };
    // After what never changes in this run, what one switch changes, then
    // the moment's state: the setup first, beside the extension it speaks
    // of; then the loop before the count, because while a loop exists the
    // keeper's copy of the count is the loop's. Only the setting and the
    // shown window are not asked of a press.
    first_failing([
        (now.setting_on || !unattended, Blocked::SettingOff),
        (now.extension_on, Blocked::NoExtension),
        (now.setup_at_rest, Blocked::Setup),
        (now.no_loop, Blocked::Loop),
        (nobody_reads, Blocked::Readers),
        (!now.window_shown || !unattended, Blocked::WindowShown),
        (now.zip_ready, Blocked::NoZip),
    ])
}

/// The first five conditions of [`standing`], which never change in a run
/// (`place: None`: the three rows about the place are not asked). `Ok`
/// with `None` says only that the first two held; it is not a permission.
pub(crate) fn lasting(offered: bool, passed: bool, place: Option<&Place>) -> Result<(), Blocked> {
    first_failing([(offered, Blocked::NotOffered), (passed, Blocked::NotPassed)])?;
    let Some(place) = place else {
        return Ok(());
    };
    first_failing([
        (place.in_applications, Blocked::NotInApplications),
        (place.same_volume == Some(true), Blocked::OtherVolume),
        (place.writable, Blocked::NotWritable),
    ])
}

/// The reason of the first row that does not hold.
fn first_failing<const N: usize>(rows: [(bool, Blocked); N]) -> Result<(), Blocked> {
    match rows.into_iter().find(|&(holds, _)| !holds) {
        Some((_, blocked)) => Err(blocked),
        None => Ok(()),
    }
}

/// Garim's camera extension, as the install rows need it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Extension {
    /// A switched-on copy is in place and approved, and nothing replaces it.
    On,
    /// No copy is in place, and the system says it is not switched on.
    Off,
    /// Anything else: not read yet, unreadable, or settling.
    Unknown,
}

/// Which machine this is for the update. One value, so that "macOS" and
/// "offered" cannot be swapped or disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Host {
    /// Neither macOS nor a Windows build with a table in the manifest: no
    /// install state is shown.
    Other,
    /// macOS where updates are not offered (an Intel Mac, or under Rosetta).
    MacNotOffered,
    /// macOS on Apple silicon.
    MacOffered,
    /// Windows, a build whose target has a table in the manifest: its
    /// install state is `setup::shown`'s, not this table's.
    WindowsOffered,
}

/// The download of this run, by the version of its file.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Fetched<'a> {
    /// None was started, or the last one was refused or stopped.
    None,
    /// One runs.
    Running(&'a Version),
    /// Its file is verified and in the update directory.
    Ready(&'a Version),
    /// It failed in passing: a press may fetch it again.
    FailedPassing(&'a Version),
}

/// What of this run decides the install rows.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RunFacts<'a> {
    /// Garim's camera extension, as this pass read it.
    pub(crate) extension: Extension,
    /// This start's sweep of the update directory.
    pub(crate) sweep: SweepState,
    /// The download of this run.
    pub(crate) fetched: Fetched<'a>,
    /// A download was stopped in this run and left no verdict.
    pub(crate) stopped: bool,
    /// The found file (version, name, size, SHA-256) was refused in this run.
    pub(crate) found_refused: bool,
}

/// What 버전 shows about installing `found` (what the last verified check
/// found) on this copy, from the check at start (`verdict`), the place
/// (`None` until it is read, and when it could not be read) and `run`. One
/// table, asked top to bottom: a download that runs or is ready (named by
/// its own version, whatever a later check found); the lasting reasons;
/// the bars that last the run (a refused file, a sweep that did not end
/// clean, a stop); then the extension, the sweep still running, a passing
/// failure of the found version, and the offer. Nothing is kept through an
/// unknown extension: no line or button stands on a fact being read.
pub(crate) fn shown(
    found: Option<&Found>,
    host: Host,
    verdict: &SelfVerdict,
    place: Option<&Place>,
    run: &RunFacts<'_>,
) -> InstallShown {
    if let Some(shown) = download_shown(run) {
        return shown;
    }
    let Some(found) = found else {
        return InstallShown::Nothing;
    };
    if let Some(shown) = lasting_shown(found, host, verdict, place) {
        return shown;
    }
    run_shown(found.version, run)
}

/// Rows A to D: a download that runs, or a file that is ready.
fn download_shown(run: &RunFacts<'_>) -> Option<InstallShown> {
    match run.fetched {
        Fetched::Running(&version) => Some(InstallShown::Downloading(version)),
        Fetched::Ready(&version) => Some(match run.extension {
            Extension::On => InstallShown::Ready(version),
            Extension::Off => InstallShown::NotHere(InstallNotHere::CameraOff, version),
            Extension::Unknown => InstallShown::Nothing,
        }),
        Fetched::None | Fetched::FailedPassing(_) => None,
    }
}

/// Rows 1 to 9: what never changes in the run; `None` when all hold.
fn lasting_shown(
    found: &Found,
    host: Host,
    verdict: &SelfVerdict,
    place: Option<&Place>,
) -> Option<InstallShown> {
    let not_here = |why| Some(InstallShown::NotHere(why, found.version));
    let mac = matches!(host, Host::MacOffered | Host::MacNotOffered);
    if !mac || !matches!(found.file, Ok(Payload::File { .. })) {
        return Some(InstallShown::Nothing);
    }
    // Known at once, so it is named while the check at start is pending.
    if host == Host::MacNotOffered {
        return not_here(InstallNotHere::NotThisMac);
    }
    if *verdict == SelfVerdict::Pending {
        return Some(InstallShown::Nothing);
    }
    let passed = matches!(verdict, SelfVerdict::Passed { .. });
    if lasting(true, passed, None) == Err(Blocked::NotPassed) {
        return not_here(InstallNotHere::NotThisCopy);
    }
    // `lasting` answers `Ok` without a place, so an unread place is
    // answered here, before the run's rows.
    let Some(place) = place else {
        return Some(InstallShown::Nothing);
    };
    match lasting(true, passed, Some(place)) {
        Err(Blocked::NotInApplications) => not_here(InstallNotHere::NotInApplications),
        Err(Blocked::OtherVolume) if place.same_volume == Some(false) => {
            not_here(InstallNotHere::CannotChange)
        }
        // Read by `shown` itself: `lasting` answers `OtherVolume` for an
        // unread volume before it asks the writability.
        _ if !place.writable => not_here(InstallNotHere::CannotChange),
        Err(_) => Some(InstallShown::Nothing),
        Ok(()) => None,
    }
}

/// Rows 10 to 16, once every lasting condition holds.
fn run_shown(version: Version, run: &RunFacts<'_>) -> InstallShown {
    if run.found_refused {
        return InstallShown::FetchFailed(InstallRetry::ByHand, version);
    }
    // `==`, not a pattern, so that both variants are built on every system.
    if run.sweep == SweepState::NotClean || run.stopped {
        return InstallShown::Nothing;
    }
    match run.extension {
        Extension::Off => return InstallShown::NotHere(InstallNotHere::CameraOff, version),
        Extension::Unknown => return InstallShown::Nothing,
        Extension::On => {}
    }
    if run.sweep == SweepState::Running {
        return InstallShown::Nothing;
    }
    match run.fetched {
        Fetched::FailedPassing(&failed) if failed == version => {
            InstallShown::FetchFailed(InstallRetry::Again, version)
        }
        _ => InstallShown::Offered(version),
    }
}

/// Whether the extension's value changes what [`shown`] answers for these
/// inputs: the window reads the extension again while it does.
pub(crate) fn extension_decides(
    found: Option<&Found>,
    host: Host,
    verdict: &SelfVerdict,
    place: Option<&Place>,
    run: &RunFacts<'_>,
) -> bool {
    let with = |extension| RunFacts { extension, ..*run };
    shown(found, host, verdict, place, &with(Extension::On))
        != shown(found, host, verdict, place, &with(Extension::Off))
}
