// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether an install of a downloaded update may go on (ADR-0029, section
//! 7). Pure: every value is one somebody else read, and the answer is the
//! first of twelve conditions, in the order of [`Blocked`], that does not
//! hold, so an unknown, timeless or stale reader count, a volume nobody
//! could read, or a request of the camera's setup still in flight never
//! lets an install go on.

use std::time::Duration;

use garim_vcam::ReaderCount;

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
    /// No switched-on camera extension is known (unattended only).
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
    let unattended = asked == Asked::Unattended;
    // Written out: `ReaderCount` has no conversion to a number, so an
    // unknown count can never read as zero.
    let nobody_reads = match now.readers {
        (ReaderCount::Known(0), Some(age)) => age <= now.readers_fresh_for,
        (ReaderCount::Known(_) | ReaderCount::Unknown, _) => false,
    };
    // What never changes in this run, then what one switch changes, then
    // the moment's state: the setup first, beside the extension it speaks
    // of; then the loop before the count, because while a loop exists the
    // keeper's copy of the count is the loop's. Only the setting, the
    // extension and the shown window are not asked of a press.
    let rows = [
        (now.offered, Blocked::NotOffered),
        (now.passed, Blocked::NotPassed),
        (now.place.in_applications, Blocked::NotInApplications),
        (now.place.same_volume == Some(true), Blocked::OtherVolume),
        (now.place.writable, Blocked::NotWritable),
        (now.setting_on || !unattended, Blocked::SettingOff),
        (now.extension_on || !unattended, Blocked::NoExtension),
        (now.setup_at_rest, Blocked::Setup),
        (now.no_loop, Blocked::Loop),
        (nobody_reads, Blocked::Readers),
        (!now.window_shown || !unattended, Blocked::WindowShown),
        (now.zip_ready, Blocked::NoZip),
    ];
    match rows.into_iter().find(|&(holds, _)| !holds) {
        Some((_, blocked)) => Err(blocked),
        None => Ok(()),
    }
}
