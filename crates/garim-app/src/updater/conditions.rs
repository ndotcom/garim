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
use super::{Found, InstallNotHere, InstallShown, SelfVerdict};

/// Who asked for the install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "read by the update's install, which is not built")
)]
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
    /// the test. `false` also when it was not asked
    /// (`platform::place_of_this_copy` does not ask).
    pub(crate) writable: bool,
}

/// What one pass knows. Every field is a value somebody else read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "read by the update's install, which is not built")
)]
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
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the rows after the lasting five are read by the update's install, which is not built"
    )
)]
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
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "read by the update's install, which is not built")
)]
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

/// Which machine this is for the update. One value, so that "macOS" and
/// "offered" cannot be swapped or disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Host {
    /// Not macOS: no install state is shown.
    Other,
    /// macOS where updates are not offered (an Intel Mac, or under Rosetta).
    MacNotOffered,
    /// macOS on Apple silicon.
    MacOffered,
}

/// What 버전 shows about installing `found` (what the last verified check
/// found) on this copy, from the check at start (`verdict`) and the place
/// (`None` until it is read, and when it could not be read). Only the
/// reasons that promise nothing are named: this Mac, this copy, and
/// another volume; every other answer shows nothing.
pub(crate) fn shown(
    found: Option<&Found>,
    host: Host,
    verdict: &SelfVerdict,
    place: Option<&Place>,
) -> InstallShown {
    let Some(found) = found else {
        return InstallShown::Nothing;
    };
    if host == Host::Other || !matches!(found.file, Ok(Payload::File { .. })) {
        return InstallShown::Nothing;
    }
    let version = found.version;
    // Known at once, so it is named while the check at start is pending.
    if host == Host::MacNotOffered {
        return InstallShown::NotHere(InstallNotHere::NotThisMac, version);
    }
    if *verdict == SelfVerdict::Pending {
        return InstallShown::Nothing;
    }
    let passed = matches!(verdict, SelfVerdict::Passed { .. });
    match lasting(true, passed, place) {
        Err(Blocked::NotPassed) => InstallShown::NotHere(InstallNotHere::NotThisCopy, version),
        Err(Blocked::OtherVolume) if place.is_some_and(|p| p.same_volume == Some(false)) => {
            InstallShown::NotHere(InstallNotHere::CannotChange, version)
        }
        // Withheld until the slices that can honour them: an offer or
        // "camera off" where every lasting condition holds, "not in
        // Applications", and "not writable", whose answer in the signed
        // host is not yet measured. An unread volume names no reason.
        _ => InstallShown::Nothing,
    }
}
