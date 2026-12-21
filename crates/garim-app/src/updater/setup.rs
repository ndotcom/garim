// SPDX-License-Identifier: GPL-3.0-or-later
//! The install on Windows, as a pure machine: a press of Install starts the
//! downloaded Setup and waits; Setup's signal (set only after Windows'
//! prompt and its own checks) closes Garim unless a program is known to be
//! reading Garim Camera; Setup's end, while Garim is still open, is
//! remembered for the Version screen.
//!
//! Garim starts Setup by itself only after its notice: once per showing of
//! the window, on the main screen with nothing in the way
//! ([`may_start_unattended`]), a row over the preview says so for
//! [`NOTICE`] of drawn time; the version is stored and read back before
//! Setup starts, so a version is tried by itself at most once. The machine
//! reads no clock (the drawn time comes in as gaps) and touches nothing;
//! what it asks for goes through [`SetupParts`], which the window
//! implements.
//!
//! Setup refuses with exit code 7 when it would end in a state it cannot
//! keep, among them a Garim started "as administrator" or a machine with
//! account control switched off; the host sees only the code
//! ([`Exit::Refused`]) and has nothing of its own to test there.
//!
//! The event's name travels on the installer's command line, so a program
//! of the same user can read it, set the event and make a waiting Garim
//! close before anything is installed. Nothing is installed by that: the
//! install is Setup's, behind Windows' prompt.
//!
//! [`shown`] says what 버전 shows for it, from the machine's phase and the
//! run's download.

use std::io;
use std::time::Duration;

use garim_vcam::ReaderCount;

use super::manifest::Payload;
use super::{
    Fetched, Found, InstallNotHere, InstallRetry, InstallShown, RunFacts, UpdateFile, Version,
};
use crate::settings::Tried;

/// What a press is checked against, read by the window for each pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rows {
    /// This copy runs from where the installer puts it (under Program Files).
    pub in_place: bool,
    /// A release build; a development build is never installed over.
    pub release: bool,
    /// Setup was started and has not ended. [`Setup::step`] fills this from
    /// its own phase; the caller's value is not read there.
    pub setup_running: bool,
    /// The found version's file is downloaded and verified.
    pub file_ready: bool,
    /// The count a PRESS reads: known only when copied within the watch's
    /// bound. A stale known reader must not hold a press for good; Setup's
    /// own check before it installs is the authority.
    pub readers_now: ReaderCount,
    /// The count SETUP'S SIGNAL reads: the last one copied, whatever its
    /// age. Staying open wrongly costs a refused install; closing wrongly
    /// takes a reader's picture away (the copy ages while the keeper's turn
    /// is held up, as in a camera switch).
    pub readers_last: ReaderCount,
    // The rows below are read only for Garim's own start (the notice and
    // the start after it). `setting_on`, `tried`, `not_locked` and
    // `no_dialog` are facts of this pass; `main_drawn`,
    // `picture_place_free` and `notice_room` are what the previous `ui`
    // drew (with this pass's screen for `main_drawn`); `focused` is the
    // toolkit's report read at this pass.
    /// The setting 자동 업데이트 is on.
    pub setting_on: bool,
    /// Whether the ready file's version was tried ([`tried_this`]).
    pub tried: TriedThis,
    /// The last `ui` drew the main screen, the window was not minimised,
    /// and this pass's screen is the main one.
    pub main_drawn: bool,
    /// Whether the window has the focus; `None` when the system cannot
    /// tell.
    pub focused: Option<bool>,
    /// The session is not locked.
    pub not_locked: bool,
    /// No dialog of the window is open.
    pub no_dialog: bool,
    /// The preview shows no panel of its own.
    pub picture_place_free: bool,
    /// The notice row has room between the badge and the strip.
    pub notice_room: bool,
}

/// Why a press, or Garim's own start, does not start Setup: the first
/// failing row, in this order. The first five are a press's
/// ([`may_start`]); the rest only Garim's own start's
/// ([`may_start_unattended`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    NotInPlace,
    NotRelease,
    Waiting,
    NoFile,
    Reader,
    SettingOff,
    Tried,
    ReadersUnknown,
    NotDrawn,
    NoFocus,
    Locked,
    Dialog,
    Panel,
    NoRoom,
}

/// Whether a press may start Setup. An unknown reader count does not hold
/// it: Setup makes its own check before it installs, and the signal closes
/// Garim only when no reader is known ([`stays_on_signal`]).
pub(crate) fn may_start(rows: &Rows) -> Result<(), Held> {
    let rows_in_order = [
        (rows.in_place, Held::NotInPlace),
        (rows.release, Held::NotRelease),
        (!rows.setup_running, Held::Waiting),
        (rows.file_ready, Held::NoFile),
        (!known_reader(rows.readers_now), Held::Reader),
    ];
    first_held(&rows_in_order)
}

/// Whether Garim may raise its notice, and start Setup after it, by itself:
/// every row of [`may_start`], then the setting on, a version not tried, no
/// reader known to be reading (an unknown count holds here, unlike a
/// press: nobody pressed), the main screen drawn and focused, the session
/// not locked, no dialog, no panel of the preview's own, and room for the
/// row.
pub(crate) fn may_start_unattended(rows: &Rows) -> Result<(), Held> {
    may_start(rows)?;
    let rows_in_order = [
        (rows.setting_on, Held::SettingOff),
        (rows.tried == TriedThis::No, Held::Tried),
        (
            matches!(rows.readers_now, ReaderCount::Known(0)),
            Held::ReadersUnknown,
        ),
        (rows.main_drawn, Held::NotDrawn),
        (rows.focused == Some(true), Held::NoFocus),
        (rows.not_locked, Held::Locked),
        (rows.no_dialog, Held::Dialog),
        (rows.picture_place_free, Held::Panel),
        (rows.notice_room, Held::NoRoom),
    ];
    first_held(&rows_in_order)
}

/// The first row that does not pass, in the order given.
fn first_held(rows_in_order: &[(bool, Held)]) -> Result<(), Held> {
    match rows_in_order.iter().find(|(passes, _)| !passes) {
        Some((_, held)) => Err(*held),
        None => Ok(()),
    }
}

/// Whether Garim stays open on Setup's signal: only when a program is
/// known to be reading Garim Camera by the last count copied
/// ([`Rows::readers_last`]). An unknown count closes, as the signal comes
/// after Setup's own check.
pub(crate) fn stays_on_signal(readers: ReaderCount) -> bool {
    known_reader(readers)
}

fn known_reader(readers: ReaderCount) -> bool {
    matches!(readers, ReaderCount::Known(n) if n > 0)
}

/// What Setup's end means while Garim is still open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exit {
    /// Setup refused to install (its exit code 7).
    Refused,
    /// Any other end, 0 and a missing code included: Garim is still the
    /// running copy, so nothing was installed over it.
    NotInstalled,
}

/// Setup's exit code read as an [`Exit`].
pub(crate) fn exit_of(code: Option<i32>) -> Exit {
    match code {
        Some(7) => Exit::Refused,
        _ => Exit::NotInstalled,
    }
}

/// How the Setup thread ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// Setup could not be started.
    StartFailed,
    /// The file could not be read or its hash was not the signed one.
    Changed,
    /// Setup ran and exited, with its code if it had one.
    Exited(Option<i32>),
}

/// What happened since the last pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Events {
    pub install_pressed: bool,
    pub signal: bool,
    pub ended: Option<Ended>,
    /// The window went from hidden to shown (a showing began).
    pub showing_began: bool,
    /// The window went from shown to hidden.
    pub showing_ended: bool,
    /// The last `ui` ran, whatever screen it drew.
    pub ui_drawn: bool,
    /// The notice row's "Skip this version" was pressed.
    pub skip_pressed: bool,
    /// The last `ui` drew the notice row: the gap to count for it, already
    /// limited by the window's lease; `None` when it did not draw the row.
    pub drawn: Option<Duration>,
}

/// How long the notice row is drawn before Garim starts Setup by itself.
/// Fixed: once Garim is signed, this follows the system's notification
/// duration, and is at least 8 seconds.
pub(crate) const NOTICE: Duration = Duration::from_secs(8);

/// Where the machine stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Phase {
    #[default]
    Idle,
    /// The notice over the preview says Garim is about to install `file`;
    /// `drawn` is the time it was drawn so far.
    Notice { file: UpdateFile, drawn: Duration },
    /// Setup was started for `file`; its signal has not come.
    Waiting { file: UpdateFile },
    /// The signal came while a program read Garim Camera: Garim stays open
    /// until Setup ends, and never closes for this start.
    Stayed { file: UpdateFile },
    /// Garim was asked to close on the signal for `file`; nothing changes
    /// after.
    Closing { file: UpdateFile },
}

/// What the machine asks of the window.
pub(crate) trait SetupParts {
    /// Stores the version a press, Garim's own start or a skip tried.
    fn store_tried(&mut self, v: &Version) -> io::Result<()>;
    /// Reads the stored version back (after a store).
    fn read_tried(&mut self) -> Tried;
    /// `v`'s store, or its read-back, failed at Garim's own start or a
    /// skip: the window does not download or start it by itself again in
    /// this run.
    fn refuse_unattended(&mut self, v: &Version);
    /// Makes the update event, then spawns the Setup thread for `file`;
    /// an `Err` means nothing was started.
    fn start_setup(&mut self, file: &UpdateFile) -> io::Result<()>;
    /// `file` changed on disk: the window refuses it for the run.
    fn changed(&mut self, file: &UpdateFile);
    /// Closes Garim (no quit question: the user pressed Install).
    fn exit(&mut self);
    /// A press that was not allowed, and why.
    fn refused(&mut self, held: Held);
}

/// The machine: its phase, how the last start ended, and whether this
/// showing of the window may still raise the notice.
#[derive(Debug, Default)]
pub(crate) struct Setup {
    phase: Phase,
    last: Option<Exit>,
    /// The showing's one chance of a notice: set when a showing begins,
    /// used at its first drawn, focused pass whatever holds then, and
    /// dropped when the showing ends.
    chance: bool,
}

impl Setup {
    /// One pass, in this order: `ended`, `signal`, the end and the start
    /// of a showing, `install_pressed`, `skip_pressed`, then the notice
    /// ([`Setup::notice`]). `ready` is the downloaded and verified file a
    /// press, or Garim's own start, would start.
    pub(crate) fn step(
        &mut self,
        rows: &Rows,
        ready: Option<&UpdateFile>,
        events: Events,
        parts: &mut dyn SetupParts,
    ) {
        let left = events.ended.is_some_and(|ended| self.end(ended, parts));
        if events.signal && !left {
            self.on_signal(rows.readers_last, parts);
        }
        if events.showing_ended {
            self.chance = false;
            self.end_notice();
        }
        if events.showing_began {
            self.chance = true;
        }
        if events.install_pressed {
            self.press(rows, ready, parts);
        }
        if events.skip_pressed {
            self.skip(parts);
        }
        self.notice(rows, ready, events, parts);
    }

    pub(crate) fn phase(&self) -> &Phase {
        &self.phase
    }

    pub(crate) fn last(&self) -> Option<Exit> {
        self.last
    }

    /// Whether this showing may still raise the notice. For the window's
    /// tests.
    #[cfg(test)]
    pub(crate) fn chance(&self) -> bool {
        self.chance
    }

    /// The notice is up, or Setup was started and Garim has not gone back
    /// to idle: no download and no sweep runs meanwhile.
    pub(crate) fn busy(&self) -> bool {
        self.phase != Phase::Idle
    }

    /// Whether the phase was left.
    fn end(&mut self, ended: Ended, parts: &mut dyn SetupParts) -> bool {
        match (&self.phase, ended) {
            (Phase::Waiting { file }, Ended::Changed) => {
                parts.changed(file);
                self.last = None;
            }
            (Phase::Waiting { .. }, Ended::StartFailed) => self.last = Some(Exit::NotInstalled),
            (Phase::Waiting { .. }, Ended::Exited(code)) => self.last = Some(exit_of(code)),
            // Setup signalled and a reader kept Garim open: whatever its
            // code, Setup had nothing to install over.
            (Phase::Stayed { .. }, _) => self.last = Some(Exit::Refused),
            // No Setup runs under a notice: an end is not its.
            (Phase::Idle | Phase::Notice { .. } | Phase::Closing { .. }, _) => return false,
        }
        self.phase = Phase::Idle;
        true
    }

    fn on_signal(&mut self, readers: ReaderCount, parts: &mut dyn SetupParts) {
        let Phase::Waiting { file } = &self.phase else {
            return;
        };
        let file = file.clone();
        if stays_on_signal(readers) {
            self.phase = Phase::Stayed { file };
        } else {
            parts.exit();
            self.phase = Phase::Closing { file };
        }
    }

    /// A press of Install. Under the notice it is a press in idle for the
    /// notice's file: the notice ends and that file is the one started.
    fn press(&mut self, rows: &Rows, ready: Option<&UpdateFile>, parts: &mut dyn SetupParts) {
        let noticed = match &self.phase {
            Phase::Idle => None,
            Phase::Notice { file, .. } => Some(file.clone()),
            Phase::Waiting { .. } | Phase::Stayed { .. } => return parts.refused(Held::Waiting),
            Phase::Closing { .. } => return,
        };
        self.phase = Phase::Idle;
        let ready = noticed.as_ref().or(ready);
        let rows = Rows {
            setup_running: false,
            ..*rows
        };
        let file = match (may_start(&rows), ready) {
            (Ok(()), Some(file)) => file,
            (Ok(()), None) => return parts.refused(Held::NoFile),
            (Err(held), _) => return parts.refused(held),
        };
        self.last = None;
        if parts.store_tried(&file.version).is_err() {
            tracing::warn!("the version tried could not be stored");
        }
        self.start(file, parts);
    }

    /// Starts Setup for `file`: waiting on `Ok`; on `Err` nothing runs and
    /// the start counts as one that installed nothing.
    fn start(&mut self, file: &UpdateFile, parts: &mut dyn SetupParts) {
        match parts.start_setup(file) {
            Ok(()) => self.phase = Phase::Waiting { file: file.clone() },
            Err(_) => {
                tracing::warn!("the installer could not be started");
                self.last = Some(Exit::NotInstalled);
            }
        }
    }

    /// A notice up ends with nothing stored.
    fn end_notice(&mut self) {
        if matches!(self.phase, Phase::Notice { .. }) {
            self.phase = Phase::Idle;
        }
    }

    /// "Skip this version" under the notice: the version is stored and read
    /// back so that Garim leaves it to a press; nothing starts.
    fn skip(&mut self, parts: &mut dyn SetupParts) {
        let Phase::Notice { file, .. } = &self.phase else {
            return;
        };
        let version = file.version;
        self.phase = Phase::Idle;
        if !stored_and_read(&version, parts) {
            parts.refuse_unattended(&version);
        }
    }

    /// The notice. In idle, the showing's chance is used at its first drawn,
    /// focused pass whatever else holds, and raises the notice only when a
    /// file is ready and [`may_start_unattended`] holds; the pass that raises
    /// it counts nothing for it. Under the notice, a pass that changed the
    /// ready file, failed a row, or did not draw the row ends it with
    /// nothing stored; a drawn one adds its gap, and once [`NOTICE`] is
    /// reached Setup is started ([`Setup::begin_unattended`]).
    fn notice(
        &mut self,
        rows: &Rows,
        ready: Option<&UpdateFile>,
        events: Events,
        parts: &mut dyn SetupParts,
    ) {
        let rows = Rows {
            setup_running: false,
            ..*rows
        };
        match &mut self.phase {
            Phase::Idle => {
                if !(self.chance && events.ui_drawn && rows.focused == Some(true)) {
                    return;
                }
                self.chance = false;
                if let Some(file) = ready.filter(|_| may_start_unattended(&rows).is_ok()) {
                    self.phase = Phase::Notice {
                        file: file.clone(),
                        drawn: Duration::ZERO,
                    };
                }
            }
            Phase::Notice { file, drawn } => {
                let holds = ready == Some(&*file) && may_start_unattended(&rows).is_ok();
                let Some(gap) = events.drawn.filter(|_| holds) else {
                    self.phase = Phase::Idle;
                    return;
                };
                *drawn = drawn.saturating_add(gap);
                if *drawn >= NOTICE {
                    let file = file.clone();
                    self.begin_unattended(&file, parts);
                }
            }
            Phase::Waiting { .. } | Phase::Stayed { .. } | Phase::Closing { .. } => {}
        }
    }

    /// Garim's own start after the notice: the version is stored and read
    /// back first, so a start that cannot be recorded is never made (it
    /// would be made again at every showing); then Setup is started as a
    /// press starts it. A start that fails keeps the version stored.
    fn begin_unattended(&mut self, file: &UpdateFile, parts: &mut dyn SetupParts) {
        self.phase = Phase::Idle;
        if !stored_and_read(&file.version, parts) {
            tracing::warn!("update setup: the version could not be stored; nothing was started");
            parts.refuse_unattended(&file.version);
            return;
        }
        self.last = None;
        self.start(file, parts);
    }
}

/// Stores `version` and reads it back: whether the store succeeded and the
/// value read is that version. A failed store is not read back.
fn stored_and_read(version: &Version, parts: &mut dyn SetupParts) -> bool {
    parts.store_tried(version).is_ok() && parts.read_tried() == Tried::Version(*version)
}

/// Whether a found version was already tried, as Garim's own (unpressed)
/// download and start read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TriedThis {
    /// Not this version: Garim may download and start it by itself.
    No,
    /// This very version was stored as tried: Garim leaves it to a press.
    Yes,
    /// Nothing can be said (the stored value is unreadable, or storing this
    /// version failed in this run): Garim leaves it to a press.
    Unreadable,
}

/// Whether `version` counts as tried, from the `stored` value and the
/// version whose store failed in this run (`refused`). Only the same
/// version holds: a stored older or newer one is never compared for order,
/// so a newer find is tried once again by itself.
pub(crate) fn tried_this(
    stored: &Tried,
    version: &Version,
    refused: Option<&Version>,
) -> TriedThis {
    if refused == Some(version) {
        return TriedThis::Unreadable;
    }
    match stored {
        Tried::Unreadable => TriedThis::Unreadable,
        Tried::Version(stored) if stored == version => TriedThis::Yes,
        Tried::Version(_) | Tried::No => TriedThis::No,
    }
}

/// The sentence 버전 shows in place of the install state's own line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SetupLine {
    /// This copy does not run from where the installer puts it, or is not
    /// a release build.
    NotThisCopy,
    /// A program reads Garim Camera: close it, then install.
    ReaderHolds,
    /// Setup was started; Windows will ask for approval.
    Waiting,
    /// A program reads Garim Camera, so Garim stayed open and Setup will
    /// end without installing.
    Stayed,
    /// Setup refused to install.
    Refused,
    /// Setup ended and nothing was installed.
    NotInstalled,
}

/// What 버전 shows of the Windows install: the state, and the sentence that
/// replaces its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shown {
    pub install: InstallShown,
    pub line: Option<SetupLine>,
}

/// What [`shown`] reads. The camera extension, macOS's place and the sweep
/// are not inputs: Windows has no extension, its place is `in_place`, and a
/// sweep bars only downloads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Facts<'a> {
    /// What the last verified check found.
    pub found: Option<&'a Found>,
    pub in_place: bool,
    pub release: bool,
    /// The run's download (its `fetched`) and whether the found file was
    /// refused in this run.
    pub run: &'a RunFacts<'a>,
    pub phase: &'a Phase,
    pub last: Option<Exit>,
    /// The press's count ([`Rows::readers_now`]): the reader row shows
    /// what a press would meet.
    pub readers_now: ReaderCount,
}

/// What 버전 shows, by the first rule that holds: not this copy; a start
/// in its course; a download that runs; a ready download (refused, a known
/// reader, not installed, ready); nothing found or no file; a fetch that
/// failed; the offer. A download is named by its own version, whatever a
/// later check found.
pub(crate) fn shown(facts: &Facts<'_>) -> Shown {
    let with = |install, line| Shown { install, line };
    let own_version = match facts.run.fetched {
        Fetched::Running(&version) | Fetched::Ready(&version) => Some(version),
        Fetched::None | Fetched::FailedPassing(_) => None,
    };
    if !facts.in_place || !facts.release {
        return match own_version.or(facts.found.map(|found| found.version)) {
            Some(version) => with(
                InstallShown::NotHere(InstallNotHere::NotThisCopy, version),
                Some(SetupLine::NotThisCopy),
            ),
            None => with(InstallShown::Nothing, None),
        };
    }
    match facts.phase {
        Phase::Waiting { file } | Phase::Closing { file } => {
            return with(
                InstallShown::Installing(file.version),
                Some(SetupLine::Waiting),
            );
        }
        Phase::Stayed { file } => {
            return with(
                InstallShown::Installing(file.version),
                Some(SetupLine::Stayed),
            );
        }
        // The notice stands on the ready file: its row is that file's.
        Phase::Idle | Phase::Notice { .. } => {}
    }
    match facts.run.fetched {
        Fetched::Running(&version) => return with(InstallShown::Downloading(version), None),
        Fetched::Ready(&version) => return ready_shown(version, facts),
        Fetched::None | Fetched::FailedPassing(_) => {}
    }
    let Some(found) = facts.found else {
        return with(InstallShown::Nothing, None);
    };
    if !matches!(found.file, Ok(Payload::File { .. })) {
        return with(InstallShown::Nothing, None);
    }
    let version = found.version;
    match facts.run.fetched {
        Fetched::FailedPassing(&failed) if failed == version => with(
            InstallShown::FetchFailed(InstallRetry::Again, version),
            None,
        ),
        _ if facts.run.found_refused => with(
            InstallShown::FetchFailed(InstallRetry::ByHand, version),
            None,
        ),
        _ => with(InstallShown::Offered(version), None),
    }
}

/// A ready download of `version`, by how the last start ended and who reads.
fn ready_shown(version: Version, facts: &Facts<'_>) -> Shown {
    let (install, line) = if facts.last == Some(Exit::Refused) {
        (
            InstallShown::Failed(InstallRetry::Again, version),
            Some(SetupLine::Refused),
        )
    } else if known_reader(facts.readers_now) {
        (
            InstallShown::ReadyHeld(version),
            Some(SetupLine::ReaderHolds),
        )
    } else if facts.last == Some(Exit::NotInstalled) {
        (
            InstallShown::Failed(InstallRetry::Again, version),
            Some(SetupLine::NotInstalled),
        )
    } else {
        (InstallShown::Ready(version), None)
    };
    Shown { install, line }
}
