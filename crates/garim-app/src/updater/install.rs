// SPDX-License-Identifier: GPL-3.0-or-later
//! The install of a downloaded, verified update (ADR-0029, steps 2 to 10
//! and 9b; "Amendment, 2026-12-14 (third): the install's sequence"): one
//! state machine, [`Install`], that seals Garim, waits for a reader count
//! read after the seal, has the zip unpacked and checked, looks at the
//! count once more, hands the swap over, and then launches the new bundle
//! or shows the last window. Every effect goes through one seam,
//! [`Parts`]; the blocking work runs elsewhere as a [`Job`] named by data,
//! with the product's tools behind [`run_job`]. How each end and each
//! state is shown on 버전 is the library's account too ([`ended_shown`],
//! [`install_over`]); the window only applies it.
//!
//! Invariants: time is only ever the pass's `now`; an input that ends the
//! install always wins over an answer or a count that would carry it on;
//! after the swap is handed over nothing unseals except a swap that moved
//! nothing (or did not start) and a put-back, each without a quit; the
//! one-instance lock is never taken again; every report is logged once, by
//! a fixed word, with no path and no value's text.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use garim_vcam::ReaderCount;

use super::conditions::{Asked, Blocked};
use super::download::file_matches;
use super::{InstallRetry, InstallShown, SelfVerdict, Version};
use crate::platform::{
    self, AtPath, BundleRefusal, InPlaceRefusal, Launch, PutBackFor, Swapped, Unmoved, UnpackError,
    UpdateExpected, UpdateStart,
};

/// How long after the seal's bound a fresh count may still arrive before
/// the wait is given up: twenty keeper turns of 100 ms, so a keeper that
/// copies at all has copied, and short against the seal's 10 s.
const WAIT_SLACK: Duration = Duration::from_secs(2);

/// How old, at most, the count the swap is handed over on may be beyond
/// the published bound, and how long the last look waits for it: ten
/// keeper turns.
const LAST_LOOK_SLACK: Duration = Duration::from_secs(1);

/// One install of one verified zip, from the seal to the exit. Lives on the
/// window's thread with its [`Parts`]; only the jobs run elsewhere.
pub(crate) struct Install {
    state: State,
    /// The attempt in hand: kept through the drain, cleared on entering
    /// `Idle` or `Exiting`.
    current: Option<(Asked, Zip)>,
    /// A quit came after the swap was handed over; carried out at its outcome.
    quit_asked: bool,
    /// Nothing more is installed in this run.
    spent: bool,
    /// The highest version that failed: none at or below it is begun again
    /// in this run.
    tried: Option<Version>,
    launch_wait: Duration,
}

/// Where the install stands.
enum State {
    Idle,
    /// Sealed, waiting for a count read after the seal; `sealed_at` is set
    /// by the first pass, since the seal flushes writers and a count read
    /// while it ran must not pass for one read after it. The bound is read
    /// once, at `begin`.
    Sealed {
        begun_at: Instant,
        sealed_at: Option<Instant>,
        stale_after: Duration,
    },
    /// The prepare job runs.
    Preparing,
    /// Unpacked and checked; the count is looked at once more.
    LastLook {
        since: Instant,
    },
    /// The swap job was handed over: nothing ends the install now.
    Swapping,
    /// Installed and launched; waiting for the system's answer.
    Launching {
        until: Instant,
    },
    /// No app in place: the last window is shown.
    NoApp,
    /// Unsealed; the worker still owes an answer.
    Draining,
    Exiting,
}

/// What one pass is told by its caller.
pub(crate) struct Inputs {
    /// The pass's time; the machine reads no clock of its own.
    pub(crate) now: Instant,
    /// The schedule's rule says the machine slept since the last pass.
    pub(crate) woke: bool,
    /// Since the last pass a reader's start was asked, the tray's Open or
    /// Settings was chosen, the system said "opened again", or the main
    /// screen asked for a loop.
    pub(crate) demand: bool,
    /// Garim was asked to quit.
    pub(crate) quit: bool,
}

/// The verified zip an install is begun with. Never logged or formatted
/// into a log line: it holds a path under the user's folders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Zip {
    /// The finished download's path in the update directory.
    pub(crate) path: PathBuf,
    /// The release it belongs to.
    pub(crate) version: Version,
    /// Its signed SHA-256, 64 lower-case hexadecimal digits.
    pub(crate) sha256: String,
}

/// How an attempt ended. Every attempt is reported once, except one that
/// passes through the drain: it may be reported a second time when its
/// abandoned job then failed by itself or its tree could not be discarded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// Ended before the swap and unsealed; this version may be begun again.
    Postponed(Why),
    /// Failed; this version is not begun again in this run.
    Failed(Failure),
    /// The unpacked bundle was refused; its zip is removed.
    Refused(BundleRefusal),
    /// The swap put the old bundle back; nothing more is installed in this run.
    PutBack(PutBackFor),
    /// The undo failed: the last window is shown and the process exits when
    /// it is closed.
    NoAppInPlace(AtPath),
    /// The new bundle is in place and was launched; the system's answer, or
    /// `None` when none came within the wait.
    HandedOver(Option<Launch>),
    /// The new bundle is in place and nothing was launched.
    InstalledNotLaunched(NotLaunched),
}

/// Why an attempt was postponed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// Garim was asked to quit.
    Quit,
    /// A demand came (a reader, the window).
    Demand,
    /// The machine slept.
    Woke,
    /// A condition stopped holding.
    Blocked(Blocked),
    /// A reader was counted, or the count was unknown.
    Readers,
    /// No count read late enough came within the wait.
    NoFreshCount,
}

/// Why an attempt failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The zip's bytes are not the signed ones; it is removed.
    WrongFile,
    /// The zip could not be read to hash it.
    Unreadable,
    /// The unpack refused.
    Unpack(UnpackError),
    /// The swap moved nothing.
    NothingMoved(Unmoved),
    /// A job could not be started or panicked.
    Worker,
    /// An answer of a kind the state does not expect.
    Unexpected,
    /// An unpacked tree could not be discarded.
    Discard,
}

/// Why a bundle that is in place was not launched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NotLaunched {
    /// A quit was asked during the swap.
    Quit,
    /// The one-instance lock could not be released, whether or not a quit
    /// was asked.
    LockHeld,
}

/// Why [`Install::begin`] refused. Nothing is reported or logged for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NotBegun {
    /// An attempt is in hand.
    Busy,
    /// Nothing more is installed in this run.
    Spent,
    /// This version, or a higher one, failed in this run.
    Tried,
    /// A condition does not hold.
    Blocked(Blocked),
    /// No staleness bound of the reader count is published.
    NoBound,
}

/// A piece of blocking work, run by the one worker off the window's thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Job {
    /// [`prepare`] on this zip.
    Prepare(Zip),
    /// The swap, checked against this version.
    Swap(Version),
    /// The removal of `new/` in the update directory.
    Discard,
}

/// A job's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// What [`prepare`] answered.
    Prepared(Prepared),
    /// What the swap answered.
    Swapped(Swapped),
    /// Whether the discard removed `new/`.
    Discarded(bool),
    /// The job could not be started; nothing ran.
    NotStarted,
    /// The job panicked; the panic was caught on the worker.
    Panicked,
}

/// What [`prepare`] answered. `discarded` is true when nothing was unpacked
/// or the tree was removed; false when a tree may be left in `new/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Prepared {
    /// Unpacked and checked: `new/Garim.app` may be swapped in.
    Ready,
    /// The install was abandoned at one of the looks.
    Abandoned {
        /// Whether no tree is left.
        discarded: bool,
    },
    /// The zip's bytes are not the signed ones; it was removed.
    WrongFile,
    /// The zip could not be read; it was kept.
    Unreadable,
    /// The unpack refused (it removed what its own contract says).
    Unpack(UnpackError),
    /// The unpacked bundle was refused; the zip was removed, and whether
    /// the tree was discarded.
    Refused(BundleRefusal, bool),
}

/// The seams of the install: everything it reads and does beyond its own
/// state. Calls come from the window's thread.
pub(crate) trait Parts {
    /// `conditions::standing` over a snapshot taken at `now`, whose reader
    /// age is `now` less the count's stamp (a stamp after `now` is age
    /// zero) and whose `readers_fresh_for` is [`Parts::stale_after`].
    fn standing(&self, asked: Asked, now: Instant) -> Result<(), Blocked>;
    /// The reader count's published staleness bound;
    /// `None` where none is published.
    fn stale_after(&self) -> Option<Duration>;
    /// The keeper's copy of the reader count and the keeper's time at the
    /// turn that copied it; `None` for that time when there is no copy.
    fn readers(&self) -> (ReaderCount, Option<Instant>);
    /// `true`: the writers flushed then sealed, reader starts blocked, no
    /// loop started, the window not opened. `false`: all of that undone and
    /// the window as it was; while the process exits, no window is shown
    /// and no loop started.
    fn seal(&mut self, sealed: bool);
    /// From here no input of the window exists; undone by `seal(false)` and
    /// replaced by [`Parts::last_window`].
    fn hide_window(&mut self);
    /// Hands `job` to the one worker; never blocks. Every job is answered,
    /// [`Outcome::NotStarted`] when it could not be started (the bundle's
    /// expectation could not be built included), [`Outcome::Panicked`]
    /// when it panicked.
    fn start(&mut self, job: Job);
    /// The running [`Job::Prepare`] stops at its next look.
    fn abandon(&mut self);
    /// A job's answer, once; `None` while none is in.
    fn finished(&mut self) -> Option<Outcome>;
    /// Removes the zip; a file already gone is not an error.
    fn remove_zip(&mut self, zip: &Path);
    /// Releases the one-instance lock; whether it was released.
    fn release_lock(&mut self) -> bool;
    /// Launches the installed bundle once with the start's word; whether it
    /// takes the front is `wants_front` under ADR-0012's rule.
    fn launch(&mut self, start: UpdateStart, wants_front: bool);
    /// The system's answer to the launch, once it came.
    fn launched(&self) -> Option<Launch>;
    /// Drops the tray glyph and shows the one last window for what stands
    /// at the installed path; under [`AtPath::Unknown`] its words do not
    /// state that no Garim is installed. While the process exits it draws
    /// nothing.
    fn last_window(&mut self, at_path: AtPath);
    /// Whether the last window was closed.
    fn last_window_closed(&self) -> bool;
    /// A real quit of the process, never a hide to the tray; nothing more
    /// while the process already exits.
    fn exit(&mut self);
}

/// The tools [`prepare`] works through.
pub(crate) struct Tools<'a> {
    /// Whether the file's SHA-256 is the given one (`download::file_matches`).
    pub(crate) same_file: &'a dyn Fn(&Path, &str) -> io::Result<bool>,
    /// The unpack into `new/` (`platform::unpack_update_at`).
    pub(crate) unpack: &'a mut dyn FnMut(&Path, &Path) -> Result<PathBuf, UnpackError>,
    /// The check of the unpacked bundle against the held expectation.
    pub(crate) check: &'a dyn Fn(&Path) -> Result<(), BundleRefusal>,
    /// The removal of `new/` (`platform::discard_unpacked`); whether it is gone.
    pub(crate) discard: &'a dyn Fn(&Path) -> bool,
    /// Removes the zip; a file already gone is not an error.
    pub(crate) remove_zip: &'a dyn Fn(&Path),
}

/// Re-hashes, unpacks and checks `zip` into `update_dir/new`: the job
/// behind [`Job::Prepare`], run on the worker. It looks at `abandoned`
/// before each step and at the end; a look that finds it set stops there,
/// discarding what was unpacked (a running tool is never ended early: an
/// abandoned unpack runs out first). The zip's hash is taken again
/// immediately before the unpack (ADR-0029): an error is
/// [`Prepared::Unreadable`] with the zip kept, a mismatch
/// [`Prepared::WrongFile`] with the zip removed. A refusal of the unpacked
/// bundle discards it and removes the zip ("A refusal deletes it").
/// Logs nothing.
pub(crate) fn prepare(
    zip: &Zip,
    update_dir: &Path,
    abandoned: &AtomicBool,
    with: &mut Tools<'_>,
) -> Prepared {
    let looked = || abandoned.load(Ordering::SeqCst);
    let untouched = Prepared::Abandoned { discarded: true };
    if looked() {
        return untouched;
    }
    match (with.same_file)(&zip.path, &zip.sha256) {
        Err(_) => return Prepared::Unreadable,
        Ok(false) => {
            (with.remove_zip)(&zip.path);
            return Prepared::WrongFile;
        }
        Ok(true) => {}
    }
    if looked() {
        return untouched;
    }
    let app = match (with.unpack)(&zip.path, update_dir) {
        Ok(app) => app,
        Err(error) => return Prepared::Unpack(error),
    };
    let discarded = || Prepared::Abandoned {
        discarded: (with.discard)(update_dir),
    };
    if looked() {
        return discarded();
    }
    if let Err(kind) = (with.check)(&app) {
        let discarded = (with.discard)(update_dir);
        (with.remove_zip)(&zip.path);
        return Prepared::Refused(kind, discarded);
    }
    if looked() {
        return discarded();
    }
    Prepared::Ready
}

/// One job of the machine with the product's tools, on the calling thread
/// (the worker's): the prepare with the product's hash, unpack, bundle
/// check, discard and zip removal; the swap of the installed bundle; the
/// discard of `new/`. `verdict` is the check at start's, held by the
/// caller; a prepare or a swap whose bundle expectation cannot be built
/// from it (the check did not pass) answers [`Outcome::NotStarted`] with
/// nothing done. Blocks while the tools run. Logs nothing.
pub(crate) fn run_job(
    job: Job,
    update_dir: &Path,
    verdict: &SelfVerdict,
    abandoned: &AtomicBool,
) -> Outcome {
    match job {
        Job::Prepare(zip) => {
            let Some(expected) = UpdateExpected::held(verdict, &zip.version) else {
                return Outcome::NotStarted;
            };
            let check = |app: &Path| platform::check_update_bundle_at(app, &expected);
            let mut unpack = platform::unpack_update_at;
            let mut tools = Tools {
                same_file: &file_matches,
                unpack: &mut unpack,
                check: &check,
                discard: &platform::discard_unpacked,
                remove_zip: &remove_update_zip,
            };
            Outcome::Prepared(prepare(&zip, update_dir, abandoned, &mut tools))
        }
        Job::Swap(version) => match UpdateExpected::held(verdict, &version) {
            Some(expected) => Outcome::Swapped(platform::swap_update_bundle(update_dir, &expected)),
            None => Outcome::NotStarted,
        },
        Job::Discard => Outcome::Discarded(platform::discard_unpacked(update_dir)),
    }
}

/// Removes the zip; a file already gone is no error, and no other error
/// is reported either: the next start's sweep clears what is left. Logs
/// nothing.
pub(crate) fn remove_update_zip(zip: &Path) {
    let _ = std::fs::remove_file(zip);
}

/// What the window keeps after an end ([`ended_shown`]); the version is
/// the attempt's, which the window holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterEnd {
    /// Nothing is remembered: the table, or the machine's exit or last
    /// window, decides what follows.
    Nothing,
    /// The press ended on a reader: `ReadyHeld` until a known zero.
    Held,
    /// The install failed: shown with this retry. `ByHand` also bars the
    /// file for the run and drops the ready download (a refusal, or a zip
    /// that is no longer the signed one).
    Failed(InstallRetry),
}

/// What an end leaves for the window, with the reader count known at that
/// pass (`None` when it is not a known, fresh count): only a reader end
/// with a count known above zero is held (a block on the loop is not the
/// reader row); a refusal and a wrong file are by hand; a put-back and
/// every other failure say "again"; every other end leaves nothing.
pub(crate) fn ended_shown(ended: &Ended, readers: Option<u32>) -> AfterEnd {
    let counted = readers.is_some_and(|readers| readers > 0);
    match ended {
        Ended::Postponed(Why::Readers | Why::Blocked(Blocked::Readers)) if counted => {
            AfterEnd::Held
        }
        Ended::Refused(_) | Ended::Failed(Failure::WrongFile) => {
            AfterEnd::Failed(InstallRetry::ByHand)
        }
        Ended::PutBack(_) | Ended::Failed(_) => AfterEnd::Failed(InstallRetry::Again),
        Ended::Postponed(_)
        | Ended::NoAppInPlace(_)
        | Ended::HandedOver(_)
        | Ended::InstalledNotLaunched(_) => AfterEnd::Nothing,
    }
}

/// What the window knows of the install for one showing ([`install_over`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OverFacts {
    /// The failure shown, with the version it was about.
    pub(crate) failed: Option<(InstallRetry, Version)>,
    /// The machine's `spent()`.
    pub(crate) spent: bool,
    /// The machine still drains a job it had started: unsealed, and every
    /// `begin` answers `Busy` until the drain ends.
    pub(crate) draining: bool,
    /// The machine's `tried()`.
    pub(crate) tried: Option<Version>,
    /// A press is pending, or an install is current and no failure is
    /// shown: the version it is about.
    pub(crate) installing: Option<Version>,
    /// The last press ended on a reader.
    pub(crate) held: bool,
    /// The reader count is a known, fresh zero.
    pub(crate) count_known_zero: bool,
}

/// What 버전 shows: the install's own states over the table's answer
/// (`state_shown`), asked top to bottom: a failure in a spent run, or
/// while the machine still drains, stands over everything; then a press
/// pending or an install current; then a
/// failure over every state about a version at or below the tried one
/// (`begin` refuses those), the remembered one or else "again", but for
/// the table's own by-hand row of a refused file; then the held bit over
/// `Ready`, unless the
/// count is a known zero; then the table.
pub(crate) fn install_over(table: InstallShown, facts: &OverFacts) -> InstallShown {
    // While the machine drains, every `begin` answers `Busy`: the failure
    // stands over a newer version's button until the drain ends.
    if let (Some((retry, version)), true) = (facts.failed, facts.spent || facts.draining) {
        return InstallShown::Failed(retry, version);
    }
    if let Some(version) = facts.installing {
        return InstallShown::Installing(version);
    }
    if let (Some(tried), Some(of)) = (facts.tried, shown_version(table))
        && of <= tried
    {
        match facts.failed {
            Some((retry, version)) => return InstallShown::Failed(retry, version),
            // A refused file keeps the table's own by-hand row.
            None if matches!(table, InstallShown::FetchFailed(InstallRetry::ByHand, _)) => {}
            // With no failure remembered (a later `begin` cleared it) this
            // run still installs nothing at or below `tried`: "again after
            // a restart" is true of it.
            None => return InstallShown::Failed(InstallRetry::Again, of),
        }
    }
    match table {
        InstallShown::Ready(version) if facts.held && !facts.count_known_zero => {
            InstallShown::ReadyHeld(version)
        }
        other => other,
    }
}

/// The version a shown state is about; `None` for `Nothing`.
fn shown_version(shown: InstallShown) -> Option<Version> {
    match shown {
        InstallShown::Nothing => None,
        InstallShown::NotHere(_, version)
        | InstallShown::Offered(version)
        | InstallShown::Downloading(version)
        | InstallShown::Ready(version)
        | InstallShown::ReadyHeld(version)
        | InstallShown::Installing(version)
        | InstallShown::Failed(_, version)
        | InstallShown::FetchFailed(_, version) => Some(version),
    }
}

impl Install {
    /// No attempt in hand; `launch_wait` bounds the wait for the launch's
    /// answer.
    pub(crate) fn new(launch_wait: Duration) -> Self {
        Install {
            state: State::Idle,
            current: None,
            quit_asked: false,
            spent: false,
            tried: None,
            launch_wait,
        }
    }

    /// Seals and begins an attempt on `zip`, unless (in this order) an
    /// attempt is in hand, the run is spent, `zip`'s version is at or below
    /// one that failed, a condition does not hold at `now`, or no bound of
    /// the reader count is published. A refusal seals nothing, reports
    /// nothing and logs nothing.
    pub(crate) fn begin(
        &mut self,
        asked: Asked,
        zip: Zip,
        now: Instant,
        parts: &mut dyn Parts,
    ) -> Result<(), NotBegun> {
        if !matches!(self.state, State::Idle) {
            return Err(NotBegun::Busy);
        }
        if self.spent {
            return Err(NotBegun::Spent);
        }
        if self.tried.is_some_and(|tried| zip.version <= tried) {
            return Err(NotBegun::Tried);
        }
        parts.standing(asked, now).map_err(NotBegun::Blocked)?;
        let stale_after = parts.stale_after().ok_or(NotBegun::NoBound)?;
        parts.seal(true);
        self.current = Some((asked, zip));
        self.quit_asked = false;
        self.state = State::Sealed {
            begun_at: now,
            sealed_at: None,
            stale_after,
        };
        Ok(())
    }

    /// One pass at `inputs.now`. A state acts on the first of these that
    /// applies to it, in this fixed order, and on nothing else: the inputs
    /// (quit, demand, wake), the conditions, a job's answer, the count, the
    /// deadlines; except that while swapping a quit is only recorded and
    /// the pass goes on. A state calls only the queries its rows name, and
    /// a state entered in a pass is first evaluated in the next. Every
    /// report is logged once, here.
    pub(crate) fn step(&mut self, inputs: &Inputs, parts: &mut dyn Parts) -> Option<Ended> {
        let ended = match self.state {
            State::Idle | State::Exiting => None,
            State::Sealed {
                begun_at,
                sealed_at,
                stale_after,
            } => {
                let sealed_at = sealed_at.unwrap_or(inputs.now);
                self.state = State::Sealed {
                    begun_at,
                    sealed_at: Some(sealed_at),
                    stale_after,
                };
                self.sealed(sealed_at, stale_after, inputs, parts)
            }
            State::Preparing => self.preparing(inputs, parts),
            State::LastLook { since } => self.last_look(since, inputs, parts),
            State::Draining => self.draining(parts),
            State::Swapping => self.swapping(inputs, parts),
            State::Launching { until } => self.launching(until, inputs.now, parts),
            State::NoApp => self.no_app(parts),
        };
        if let Some(ended) = &ended {
            tracing::info!(end = end_word(ended), "update install ended");
        }
        ended
    }

    /// Whether the exit path must wait for the next pass: only while the
    /// swap runs (ADR-0029, third amendment of 2026-12-14: the exit path
    /// waits for the swap's outcome and for nothing else).
    pub(crate) fn holds_exit(&self) -> bool {
        matches!(self.state, State::Swapping)
    }

    /// `Sealed`: the count must be a known zero stamped strictly later than
    /// the seal plus the bound (the bound's doc: a caller that needs a
    /// count read after some instant waits strictly longer); a count with
    /// no stamp is no count.
    fn sealed(
        &mut self,
        sealed_at: Instant,
        stale_after: Duration,
        inputs: &Inputs,
        parts: &mut dyn Parts,
    ) -> Option<Ended> {
        let Some((asked, zip)) = self.current.clone() else {
            return self.lost(parts);
        };
        if let Some(why) = ended_early(inputs, asked, parts) {
            return self.unsealed(parts, Ended::Postponed(why));
        }
        let bound = sealed_at.checked_add(stale_after);
        match parts.readers() {
            (ReaderCount::Known(readers), Some(_)) if readers > 0 => {
                return self.unsealed(parts, Ended::Postponed(Why::Readers));
            }
            (count, Some(stamp)) if bound.is_some_and(|bound| stamp > bound) => {
                if count != ReaderCount::Known(0) {
                    return self.unsealed(parts, Ended::Postponed(Why::Readers));
                }
                parts.start(Job::Prepare(zip));
                self.state = State::Preparing;
                return None;
            }
            _ => {}
        }
        let given_up = bound.and_then(|bound| bound.checked_add(WAIT_SLACK));
        if given_up.is_none_or(|deadline| inputs.now >= deadline) {
            return self.unsealed(parts, Ended::Postponed(Why::NoFreshCount));
        }
        None
    }

    /// `Preparing`: an input or a failed condition abandons the job and
    /// drains; `Ready` goes to the last look; any other answer ends it.
    fn preparing(&mut self, inputs: &Inputs, parts: &mut dyn Parts) -> Option<Ended> {
        let Some((asked, _)) = self.current.clone() else {
            return self.lost(parts);
        };
        if let Some(why) = ended_early(inputs, asked, parts) {
            parts.abandon();
            parts.seal(false);
            self.state = State::Draining;
            return Some(Ended::Postponed(why));
        }
        let outcome = parts.finished()?;
        if outcome == Outcome::Prepared(Prepared::Ready) {
            self.state = State::LastLook { since: inputs.now };
            return None;
        }
        parts.seal(false);
        let ended = match self.prepare_failure(&outcome) {
            Some(ended) => ended,
            None => self.worker_failure(&outcome),
        };
        self.go_idle();
        Some(ended)
    }

    /// `LastLook`: a known zero stamped at or after both the pass that got
    /// `Ready` and this pass's `now` less the slack hands the swap over, so
    /// the count is at most the bound plus the slack old at the hand-over
    /// whatever the spacing of the passes.
    fn last_look(
        &mut self,
        since: Instant,
        inputs: &Inputs,
        parts: &mut dyn Parts,
    ) -> Option<Ended> {
        let Some((asked, zip)) = self.current.clone() else {
            return self.lost(parts);
        };
        if let Some(why) = ended_early(inputs, asked, parts) {
            return self.discard_and_unseal(parts, Ended::Postponed(why));
        }
        if parts.finished().is_some() {
            self.raise_tried();
            return self.discard_and_unseal(parts, Ended::Failed(Failure::Unexpected));
        }
        let fresh = |stamp: Instant| {
            stamp >= since
                && stamp
                    .checked_add(LAST_LOOK_SLACK)
                    .is_some_and(|late| late >= inputs.now)
        };
        if let (count, Some(stamp)) = parts.readers()
            && fresh(stamp)
        {
            if count != ReaderCount::Known(0) {
                return self.discard_and_unseal(parts, Ended::Postponed(Why::Readers));
            }
            parts.hide_window();
            parts.start(Job::Swap(zip.version));
            self.state = State::Swapping;
            return None;
        }
        let given_up = since.checked_add(LAST_LOOK_SLACK);
        if given_up.is_none_or(|deadline| inputs.now >= deadline) {
            return self.discard_and_unseal(parts, Ended::Postponed(Why::NoFreshCount));
        }
        None
    }

    /// `Draining`: waits for the worker's answer; a `Ready` is discarded, a
    /// clean end goes idle, a failure of the abandoned job is reported a
    /// second time, and anything that may leave a tree spends the run.
    fn draining(&mut self, parts: &mut dyn Parts) -> Option<Ended> {
        let outcome = parts.finished()?;
        match outcome {
            Outcome::Prepared(Prepared::Ready) => {
                parts.start(Job::Discard);
                None
            }
            Outcome::Prepared(Prepared::Abandoned { discarded: true })
            | Outcome::Discarded(true) => {
                self.go_idle();
                None
            }
            other => {
                let ended = self.prepare_failure(&other).unwrap_or_else(|| {
                    self.raise_tried();
                    self.spent = true;
                    Ended::Failed(Failure::Discard)
                });
                self.go_idle();
                Some(ended)
            }
        }
    }

    /// `Swapping`: a quit is recorded and the pass goes on to the answer;
    /// demands, wakes and the conditions are not looked at.
    fn swapping(&mut self, inputs: &Inputs, parts: &mut dyn Parts) -> Option<Ended> {
        if inputs.quit {
            self.quit_asked = true;
        }
        match parts.finished()? {
            Outcome::Swapped(Swapped::NothingMoved(unmoved)) => {
                self.undone(parts, Ended::Failed(Failure::NothingMoved(unmoved)))
            }
            Outcome::NotStarted => self.undone(parts, Ended::Failed(Failure::Worker)),
            Outcome::Swapped(Swapped::PutBack(reason)) => self.put_back(parts, reason),
            Outcome::Swapped(Swapped::NoAppInPlace { at_path }) => {
                self.no_app_in_place(parts, at_path)
            }
            Outcome::Swapped(Swapped::Done { .. }) => self.done(inputs.now, parts),
            // A panicked swap, or an answer of another job: what stands at
            // the path is not known, and is never called Garim.
            _ => self.no_app_in_place(parts, AtPath::Unknown),
        }
    }

    /// Nothing moved, or the swap did not start: not tried again; without a
    /// quit the tree is discarded and the window comes back, with one the
    /// process exits sealed.
    fn undone(&mut self, parts: &mut dyn Parts, ended: Ended) -> Option<Ended> {
        if self.current.is_none() {
            return self.no_app_in_place(parts, AtPath::Unknown);
        }
        self.raise_tried();
        if self.quit_asked {
            parts.exit();
            self.go_exiting();
        } else {
            parts.start(Job::Discard);
            parts.seal(false);
            self.state = State::Draining;
        }
        Some(ended)
    }

    /// The old bundle is back: the zip is removed and nothing more is
    /// installed in this run (ADR-0029, second amendment of 2026-12-14).
    fn put_back(&mut self, parts: &mut dyn Parts, reason: PutBackFor) -> Option<Ended> {
        let Some((_, zip)) = self.current.clone() else {
            return self.no_app_in_place(parts, AtPath::Unknown);
        };
        parts.remove_zip(&zip.path);
        self.spent = true;
        if self.quit_asked {
            parts.exit();
            self.go_exiting();
        } else {
            parts.seal(false);
            self.go_idle();
        }
        Some(Ended::PutBack(reason))
    }

    /// The undo failed: the lock is released (its answer is not acted on),
    /// the last window is shown, and the seal stays.
    fn no_app_in_place(&mut self, parts: &mut dyn Parts, at_path: AtPath) -> Option<Ended> {
        let _ = parts.release_lock();
        parts.last_window(at_path);
        self.state = State::NoApp;
        Some(Ended::NoAppInPlace(at_path))
    }

    /// The new bundle is in place: the lock is released and, unless that
    /// failed or a quit was asked, the bundle is launched once; the lock is
    /// never taken again. A launch wait that overflows the clock ends at
    /// the next pass.
    fn done(&mut self, now: Instant, parts: &mut dyn Parts) -> Option<Ended> {
        let Some((asked, _)) = self.current.clone() else {
            return self.no_app_in_place(parts, AtPath::Unknown);
        };
        let not_launched = if !parts.release_lock() {
            NotLaunched::LockHeld
        } else if self.quit_asked {
            NotLaunched::Quit
        } else {
            parts.launch(Self::start_of(asked), asked == Asked::Pressed);
            let until = now.checked_add(self.launch_wait).unwrap_or(now);
            self.state = State::Launching { until };
            return None;
        };
        parts.exit();
        self.go_exiting();
        Some(Ended::InstalledNotLaunched(not_launched))
    }

    /// `Launching`: the system's answer or the bound ends the process.
    fn launching(&mut self, until: Instant, now: Instant, parts: &mut dyn Parts) -> Option<Ended> {
        let answer = parts.launched();
        if answer.is_none() && now < until {
            return None;
        }
        parts.exit();
        self.go_exiting();
        Some(Ended::HandedOver(answer))
    }

    /// `NoApp`: the process exits when the last window is closed.
    fn no_app(&mut self, parts: &mut dyn Parts) -> Option<Ended> {
        if parts.last_window_closed() {
            parts.exit();
            self.go_exiting();
        }
        None
    }

    /// A prepare job's own failure: the version is not tried again, and a
    /// tree that may be left (a refusal not discarded, `Place`) spends the
    /// run. `None` for an answer that is not one.
    fn prepare_failure(&mut self, outcome: &Outcome) -> Option<Ended> {
        let (ended, spends) = match outcome {
            Outcome::Prepared(Prepared::WrongFile) => (Ended::Failed(Failure::WrongFile), false),
            Outcome::Prepared(Prepared::Unreadable) => (Ended::Failed(Failure::Unreadable), false),
            Outcome::Prepared(Prepared::Unpack(error)) => (
                Ended::Failed(Failure::Unpack(*error)),
                *error == UnpackError::Place,
            ),
            Outcome::Prepared(Prepared::Refused(kind, discarded)) => {
                (Ended::Refused(*kind), !*discarded)
            }
            _ => return None,
        };
        self.raise_tried();
        self.spent |= spends;
        Some(ended)
    }

    /// A prepare that did not start, panicked, or answered as another job
    /// would: not tried again; all but "not started" may leave a tree.
    fn worker_failure(&mut self, outcome: &Outcome) -> Ended {
        self.raise_tried();
        if *outcome == Outcome::NotStarted {
            return Ended::Failed(Failure::Worker);
        }
        self.spent = true;
        if *outcome == Outcome::Panicked {
            Ended::Failed(Failure::Worker)
        } else {
            Ended::Failed(Failure::Unexpected)
        }
    }

    /// A sealed state with no attempt in hand, which no public function
    /// makes: unsealed, the run spent.
    fn lost(&mut self, parts: &mut dyn Parts) -> Option<Ended> {
        self.spent = true;
        self.unsealed(parts, Ended::Failed(Failure::Unexpected))
    }

    /// Unseals and goes idle with `ended`.
    fn unsealed(&mut self, parts: &mut dyn Parts, ended: Ended) -> Option<Ended> {
        parts.seal(false);
        self.go_idle();
        Some(ended)
    }

    /// Discards the unpacked tree, unseals, and drains with `ended`.
    fn discard_and_unseal(&mut self, parts: &mut dyn Parts, ended: Ended) -> Option<Ended> {
        parts.start(Job::Discard);
        parts.seal(false);
        self.state = State::Draining;
        Some(ended)
    }

    /// `tried` becomes at least the attempt's version. A plain assignment
    /// would give the same today: `begin` refuses every version at or below
    /// `tried`, so the attempt's version is always above it. The maximum is
    /// a guard, so that `tried` can never move down if that ever changes.
    fn raise_tried(&mut self) {
        if let Some((_, zip)) = &self.current {
            self.tried = self.tried.max(Some(zip.version));
        }
    }

    /// Enters `Idle`, clearing the attempt.
    fn go_idle(&mut self) {
        self.state = State::Idle;
        self.current = None;
    }

    /// Enters `Exiting`, clearing the attempt.
    fn go_exiting(&mut self) {
        self.state = State::Exiting;
        self.current = None;
    }

    /// The start word of an install asked by `asked`.
    fn start_of(asked: Asked) -> UpdateStart {
        match asked {
            Asked::Unattended => UpdateStart::Unattended,
            Asked::Pressed => UpdateStart::Pressed,
        }
    }

    /// The caller runs a pass no later than this: before the first pass the
    /// begin (due at once), then the wait's or the last look's end, or the
    /// launch's bound; `None` when only a job's answer or an input moves
    /// the machine on.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        match self.state {
            State::Sealed {
                begun_at,
                sealed_at: None,
                ..
            } => Some(begun_at),
            State::Sealed {
                sealed_at: Some(sealed_at),
                stale_after,
                ..
            } => sealed_at
                .checked_add(stale_after)
                .and_then(|bound| bound.checked_add(WAIT_SLACK))
                .or(Some(sealed_at)),
            State::LastLook { since } => since.checked_add(LAST_LOOK_SLACK).or(Some(since)),
            State::Launching { until } => Some(until),
            _ => None,
        }
    }

    /// The highest version that failed in this run.
    pub(crate) fn tried(&self) -> Option<&Version> {
        self.tried.as_ref()
    }

    /// Whether nothing more is installed in this run.
    pub(crate) fn spent(&self) -> bool {
        self.spent
    }

    /// Drops the attempt in hand, which no public function can do: for
    /// the test of a row that meets no attempt.
    #[cfg(test)]
    pub(super) fn forget_attempt(&mut self) {
        self.current = None;
    }
}

/// The reason an input or a failed condition ends the install before the
/// swap: the inputs first (quit, demand, wake), then the conditions.
fn ended_early(inputs: &Inputs, asked: Asked, parts: &dyn Parts) -> Option<Why> {
    if inputs.quit {
        Some(Why::Quit)
    } else if inputs.demand {
        Some(Why::Demand)
    } else if inputs.woke {
        Some(Why::Woke)
    } else {
        parts.standing(asked, inputs.now).err().map(Why::Blocked)
    }
}

/// The fixed word of each report, down to its innermost kind, for the one
/// log line: by kind only, no path, no tool output, no team (ADR-0029,
/// section 8, and the files and tools section as replaced by the
/// amendment of 2026-12-12).
pub(super) fn end_word(ended: &Ended) -> &'static str {
    match ended {
        Ended::Postponed(why) => postponed_word(why),
        Ended::Failed(failure) => failure_word(failure),
        Ended::Refused(kind) => refused_word(*kind),
        Ended::PutBack(reason) => put_back_word(*reason),
        Ended::NoAppInPlace(at_path) => no_app_word(*at_path),
        Ended::HandedOver(None) => "handed-over-no-answer",
        Ended::HandedOver(Some(Launch::Launched)) => "handed-over-launched",
        Ended::HandedOver(Some(Launch::Refused)) => "handed-over-refused",
        Ended::InstalledNotLaunched(NotLaunched::Quit) => "installed-not-launched-quit",
        Ended::InstalledNotLaunched(NotLaunched::LockHeld) => "installed-not-launched-lock-held",
    }
}

fn postponed_word(why: &Why) -> &'static str {
    match why {
        Why::Quit => "postponed-quit",
        Why::Demand => "postponed-demand",
        Why::Woke => "postponed-woke",
        Why::Readers => "postponed-readers",
        Why::NoFreshCount => "postponed-no-fresh-count",
        Why::Blocked(blocked) => match blocked {
            Blocked::NotOffered => "postponed-blocked-not-offered",
            Blocked::NotPassed => "postponed-blocked-not-passed",
            Blocked::NotInApplications => "postponed-blocked-not-in-applications",
            Blocked::OtherVolume => "postponed-blocked-other-volume",
            Blocked::NotWritable => "postponed-blocked-not-writable",
            Blocked::SettingOff => "postponed-blocked-setting-off",
            Blocked::NoExtension => "postponed-blocked-no-extension",
            Blocked::Setup => "postponed-blocked-setup",
            Blocked::Loop => "postponed-blocked-loop",
            Blocked::Readers => "postponed-blocked-readers",
            Blocked::WindowShown => "postponed-blocked-window-shown",
            Blocked::NoZip => "postponed-blocked-no-zip",
        },
    }
}

fn failure_word(failure: &Failure) -> &'static str {
    match failure {
        Failure::WrongFile => "failed-wrong-file",
        Failure::Unreadable => "failed-unreadable",
        Failure::Worker => "failed-worker",
        Failure::Unexpected => "failed-unexpected",
        Failure::Discard => "failed-discard",
        Failure::Unpack(error) => match error {
            UnpackError::Place => "failed-unpack-place",
            UnpackError::Tool => "failed-unpack-tool",
            UnpackError::Entries => "failed-unpack-entries",
            UnpackError::Quarantine => "failed-unpack-quarantine",
        },
        Failure::NothingMoved(unmoved) => match unmoved {
            Unmoved::Place => "failed-nothing-moved-place",
            Unmoved::NotClear => "failed-nothing-moved-not-clear",
            Unmoved::NoNewBundle => "failed-nothing-moved-no-new-bundle",
            Unmoved::NoInstalledBundle => "failed-nothing-moved-no-installed-bundle",
            Unmoved::NoRoom => "failed-nothing-moved-no-room",
            Unmoved::FirstRename => "failed-nothing-moved-first-rename",
        },
    }
}

fn refused_word(kind: BundleRefusal) -> &'static str {
    match kind {
        BundleRefusal::Place => "refused-place",
        BundleRefusal::Signature => "refused-signature",
        BundleRefusal::Unreadable => "refused-unreadable",
        BundleRefusal::Team => "refused-team",
        BundleRefusal::Version => "refused-version",
        BundleRefusal::MinimumSystem => "refused-minimum-system",
        BundleRefusal::Architecture => "refused-architecture",
    }
}

fn put_back_word(reason: PutBackFor) -> &'static str {
    match reason {
        PutBackFor::SecondRename => "put-back-second-rename",
        PutBackFor::Check(InPlaceRefusal::Links) => "put-back-check-links",
        PutBackFor::Check(InPlaceRefusal::Panicked) => "put-back-check-panicked",
        PutBackFor::Check(InPlaceRefusal::Bundle(kind)) => match kind {
            BundleRefusal::Place => "put-back-check-place",
            BundleRefusal::Signature => "put-back-check-signature",
            BundleRefusal::Unreadable => "put-back-check-unreadable",
            BundleRefusal::Team => "put-back-check-team",
            BundleRefusal::Version => "put-back-check-version",
            BundleRefusal::MinimumSystem => "put-back-check-minimum-system",
            BundleRefusal::Architecture => "put-back-check-architecture",
        },
    }
}

fn no_app_word(at_path: AtPath) -> &'static str {
    match at_path {
        AtPath::Nothing => "no-app-nothing",
        AtPath::Unknown => "no-app-unknown",
        AtPath::RefusedBundle(InPlaceRefusal::Links) => "no-app-refused-links",
        AtPath::RefusedBundle(InPlaceRefusal::Panicked) => "no-app-refused-panicked",
        AtPath::RefusedBundle(InPlaceRefusal::Bundle(kind)) => match kind {
            BundleRefusal::Place => "no-app-refused-place",
            BundleRefusal::Signature => "no-app-refused-signature",
            BundleRefusal::Unreadable => "no-app-refused-unreadable",
            BundleRefusal::Team => "no-app-refused-team",
            BundleRefusal::Version => "no-app-refused-version",
            BundleRefusal::MinimumSystem => "no-app-refused-minimum-system",
            BundleRefusal::Architecture => "no-app-refused-architecture",
        },
    }
}
