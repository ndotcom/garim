// SPDX-License-Identifier: GPL-3.0-or-later
//! The window's side of a pressed and an unattended install (ADR-0029):
//! the press's and the idle count's phases before a begin, the records the
//! install's machine does not keep, the seams it runs through, and the
//! product's `InstallParts` over the app. The machine, its conditions and
//! the file work are the updater's; here they are only wired: a job runs
//! on one named worker through `updater::run_job`, its answer comes back
//! over a channel with a wake, and the window is sealed, hidden, shown
//! again or replaced by the last window as the machine asks.
//!
//! Invariants: no job is recorded as out unless its worker started; a
//! worker gone without an answer is answered `Panicked`; the launch's
//! first answer is the one kept; while the process exits no window is
//! shown and nothing is started.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use eframe::egui::{self, ViewportCommand};
use garim_vcam::{ReaderCount, RefreshTicket};

use garim_vcam::LastRead;

use super::{App, Download, LAUNCH_DEADLINE, PlaceRead, Screen, Spawn, WakeOnDrop};
use crate::keeper::Keeper;
use crate::platform::{self, Address, AtPath, Launch, SweepHandle, SweepState, UpdateStart};
use crate::settings::AutoUpdate;
use crate::updater::schedule::IdleMinutes;
use crate::updater::setup::{
    Ended as SetupEnded, Events, Held, Phase as SetupPhase, Rows, SetupParts, TriedThis,
};
use crate::updater::{
    AfterEnd, Blocked, Ended, Extension, Host, Inputs, Install, InstallAsked, InstallParts,
    InstallRetry, InstallShown, Job, NotBegun, Outcome, OverFacts, Place, SelfVerdict, Snapshot,
    Stop, UpdateFile, Version, Zip, ended_shown, install_over, standing,
};
use crate::view_model;
use crate::window::info_view;

/// The longest a pending press waits for a block that ends by itself (the
/// launch's own set-up request; a loop whose reader left): the keeper's
/// own wait for a loop whose last reader left, plus [`LOOP_STOP_MARGIN`].
/// Counted for each wait from the answer that entered it.
pub(super) fn ask_again_bound(system: platform::System) -> Duration {
    platform::reader_unknown_after(system).saturating_add(LOOP_STOP_MARGIN)
}

/// A STARTING VALUE with no source but the design: the time a loop takes
/// to stop after its last reader left. A rehearsal row measures it.
const LOOP_STOP_MARGIN: Duration = Duration::from_secs(2);

/// The fixed word of a refused `begin`, for its one log line.
fn not_begun_word(not_begun: &NotBegun) -> &'static str {
    match not_begun {
        NotBegun::Busy => "busy",
        NotBegun::Spent => "spent",
        NotBegun::Tried => "tried",
        NotBegun::NoBound => "no-bound",
        NotBegun::Blocked(blocked) => match blocked {
            Blocked::NotOffered => "not-offered",
            Blocked::NotPassed => "not-passed",
            Blocked::NotInApplications => "not-in-applications",
            Blocked::OtherVolume => "other-volume",
            Blocked::NotWritable => "not-writable",
            Blocked::SettingOff => "setting-off",
            Blocked::NoExtension => "no-extension",
            Blocked::Setup => "setup",
            Blocked::Loop => "loop",
            Blocked::Readers => "readers",
            Blocked::WindowShown => "window-shown",
            Blocked::NoZip => "no-zip",
        },
    }
}

/// The one line of a dropped unattended read, with its fixed `why`: at
/// debug, since a drop is the ordinary end of a moment that did not come.
fn drop_unattended_read(why: &'static str) {
    tracing::debug!(why, "update install: an unattended read was dropped");
}

/// The one line of an attempt dropped before `begin` was asked, or refused
/// by it, by `asked`: a press's at info, where a person waits at the
/// screen; an unattended one's at debug, since nobody waits for it and the
/// next full count tries again.
fn not_begun_line(asked: InstallAsked, why: &'static str) {
    match asked {
        InstallAsked::Pressed => tracing::info!(why, "update install: a pending press was dropped"),
        InstallAsked::Unattended => {
            tracing::debug!(why, "update install: an unattended install did not begin");
        }
    }
}

/// What a press's try at `begin` leaves for its pending state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Next {
    /// Begun, or refused for good: nothing stays pending.
    Ended,
    /// A request of the camera's set-up is alive.
    WaitForSetup,
    /// A loop is ending with no reader counted.
    WaitForLoop,
}

/// The pending press after a try that answered `next` at `now`: each wait
/// is entered at most once per press, and a loop's wait that is asked
/// again stays as it was.
pub(super) fn after_try(pending: Pending, next: Next, now: Instant) -> Option<Pending> {
    match next {
        Next::Ended => None,
        Next::WaitForSetup if pending.waited_for_setup => None,
        Next::WaitForSetup => Some(Pending {
            phase: Phase::SetupWait { since: now },
            waited_for_setup: true,
            ..pending
        }),
        Next::WaitForLoop => match pending.phase {
            Phase::LoopWait { .. } => Some(pending),
            _ if pending.waited_for_loop => None,
            _ => Some(Pending {
                phase: Phase::LoopWait { since: now },
                waited_for_loop: true,
                ..pending
            }),
        },
    }
}

/// Whether `phase` is past its own bound at `now`: a read's `fresh`, a
/// wait's `ask_again`, each from its own `since`.
pub(super) fn expired(phase: &Phase, now: Instant, fresh: Duration, ask_again: Duration) -> bool {
    let (since, bound) = match *phase {
        Phase::Reading { since, .. } => (since, fresh),
        Phase::SetupWait { since } | Phase::LoopWait { since } => (since, ask_again),
    };
    now.saturating_duration_since(since) > bound
}

/// The install of this run, beside the download's.
pub(super) struct Installing {
    /// The machine, with the restart's own launch wait; `None` only while
    /// a call is in it.
    pub(super) machine: Option<Install>,
    /// A press, or a hand-on, that has not begun.
    pub(super) pending: Option<Pending>,
    /// The file the machine was begun with.
    pub(super) zip: Option<Zip>,
    /// `seal(true)` was called and `seal(false)` not since.
    pub(super) sealed: bool,
    /// `hide_window` was called and `seal(false)` not since.
    pub(super) handed_over: bool,
    /// The hand-over hid a window that was visible: whether it then had
    /// the focus.
    pub(super) hid_for_hand_over: Option<bool>,
    /// A job is out: its answer comes here.
    pub(super) job: Option<mpsc::Receiver<Outcome>>,
    /// An answer taken before the machine asked for it, kept for
    /// `finished`.
    pub(super) held_answer: Option<Outcome>,
    /// The running prepare stops at its next look once this is set.
    pub(super) abandoned: Arc<AtomicBool>,
    /// The launch's first answer.
    pub(super) launched: Arc<Mutex<Option<Launch>>>,
    /// The last press, or a sealed unattended install, ended on a reader.
    pub(super) held: bool,
    /// The failure shown, with the version it was about; how long it
    /// stands is read from the machine.
    pub(super) failed: Option<(InstallRetry, Version)>,
    /// The running download was started by a press of 지금 설치: when it
    /// ends ready in a pass where the window is the one in use, Garim goes
    /// on to install it (ADR-0029, ten points). Taken by that pass's
    /// decision, a wake, a failed verdict and the stop path.
    pub(super) pressed_download: bool,
    /// A demand came since the last step.
    pub(super) demand: bool,
    /// A quit came since the last step.
    pub(super) quit: bool,
    /// What stands at the installed path, once the last window is shown.
    pub(super) last_window: Option<AtPath>,
    /// The last window was closed.
    pub(super) last_window_closed: bool,
    /// The process exits: nothing is shown or started.
    pub(super) exiting: bool,
    /// Told the screen shown at each `seal(false)`: only the window's tests
    /// set it, to see that an unseal comes before a change of screen;
    /// `None` otherwise.
    pub(super) told_unseal: Option<Box<dyn Fn(Screen)>>,
    /// The unattended install's five idle minutes, ticked every pass in
    /// which no unattended read is outstanding.
    pub(super) idle: IdleMinutes,
    /// The last pass that ticked the count held: the gap of a pass in
    /// which the rows first hold passed before they held, so it is not
    /// counted. False while a read is outstanding.
    pub(super) held_before: bool,
    /// The one fresh read the unattended path asked when its minutes were
    /// full; never shown, never a press.
    pub(super) unattended_read: Option<UnattendedRead>,
}

/// A read asked for the unattended install. Not a [`Pending`]: a pending
/// press is shown, stops when 버전 is left and is logged as a press.
#[derive(Clone, Copy, Debug)]
pub(super) struct UnattendedRead {
    pub(super) ticket: RefreshTicket,
    pub(super) since: Instant,
}

impl Installing {
    pub(super) fn new() -> Installing {
        Installing {
            machine: Some(Install::new(LAUNCH_DEADLINE)),
            pending: None,
            zip: None,
            sealed: false,
            handed_over: false,
            hid_for_hand_over: None,
            job: None,
            held_answer: None,
            abandoned: Arc::new(AtomicBool::new(false)),
            launched: Arc::new(Mutex::new(None)),
            held: false,
            failed: None,
            pressed_download: false,
            demand: false,
            quit: false,
            last_window: None,
            last_window_closed: false,
            exiting: false,
            told_unseal: None,
            idle: IdleMinutes::new(),
            held_before: false,
            unattended_read: None,
        }
    }
}

impl Installing {
    /// The machine has an install in hand or owes a report: sealed, past
    /// the hand-over, a job out or an answer waiting, or the last window.
    /// Stepped in every pass while this holds, hidden or not.
    pub(super) fn running(&self) -> bool {
        self.sealed
            || self.handed_over
            || self.job.is_some()
            || self.held_answer.is_some()
            || self.last_window.is_some()
    }

    /// An install is current: a press pending, an unattended read
    /// outstanding, or the machine running.
    pub(super) fn current(&self) -> bool {
        self.pending.is_some() || self.unattended_read.is_some() || self.running()
    }

    /// Unsealed while a job is still out or its answer waits.
    fn draining(&self) -> bool {
        (self.job.is_some() || self.held_answer.is_some()) && !self.sealed && !self.handed_over
    }

    /// Whether `Installing` is shown: a press pending, the install sealed
    /// or past its hand-over, or a drain with no failure shown.
    fn shows_installing(&self) -> bool {
        self.pending.is_some()
            || self.sealed
            || self.handed_over
            || (self.draining() && self.failed.is_none())
    }

    /// Whether leaving 버전 stops the install now: a press pending, or
    /// sealed before the hand-over. Never while it only drains.
    pub(super) fn leaving_stops(&self) -> bool {
        self.pending.is_some() || (self.sealed && !self.handed_over)
    }
}

/// A press that has not begun, and the waits it has entered: each at most
/// once per press.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pending {
    /// Garim went on from a download a press started, without a press of
    /// its own.
    pub(super) hand_on: bool,
    pub(super) phase: Phase,
    pub(super) waited_for_setup: bool,
    pub(super) waited_for_loop: bool,
}

/// Where a press that has not begun stands; each phase is bounded from its
/// own `since`. `begin` is asked from a served read and from the loop's
/// wait, never from the set-up's.
#[derive(Clone, Copy, Debug)]
pub(super) enum Phase {
    /// A fresh read of the extension is awaited.
    Reading {
        ticket: RefreshTicket,
        since: Instant,
    },
    /// A request of the camera's set-up of this run is alive.
    SetupWait { since: Instant },
    /// A capture loop is ending.
    LoopWait { since: Instant },
}

/// One job on the worker: the job, the update directory, the check at
/// start's verdict and the abandon flag.
pub(super) type RunJob =
    Arc<dyn Fn(Job, &Path, &SelfVerdict, &AtomicBool) -> Outcome + Send + Sync>;

/// The launch's answer callback: may run at once, more than once, or on
/// another thread.
pub(super) type LaunchDone = Box<dyn Fn(Launch) + Send + Sync>;

/// What the install needs from outside the window, as parameters: tests
/// replace each. The update directory is the download's
/// (`DownloadSeam::dir`), read where a job starts.
pub(super) struct InstallSeam {
    /// Starts the one worker thread.
    pub(super) spawn: Spawn,
    /// Runs one job on the worker (`updater::run_job`).
    pub(super) run: RunJob,
    /// The reader count's published staleness bound.
    pub(super) stale_after: fn() -> Option<Duration>,
    /// The longest a press waits for its read of the extension to be
    /// served (`garim_vcam::FRESH_READ_WITHIN`): zero where there is no
    /// camera extension, so tests give their own and do not depend on the
    /// system they run on.
    pub(super) fresh_read_within: Duration,
    /// The keeper's copy of the reader count and when it was copied
    /// (`Keeper::readers_taken`).
    pub(super) readers: fn(&Keeper) -> (ReaderCount, Option<Instant>),
    /// No capture loop exists: the keeper's phase is idle.
    pub(super) no_loop: fn(&Keeper) -> bool,
    /// Launches the installed bundle (`platform::launch_installed_bundle`).
    pub(super) launch: Box<dyn FnMut(UpdateStart, bool, LaunchDone)>,
    /// Removes the zip (`updater::remove_update_zip`).
    pub(super) remove_zip: fn(&Path),
}

impl InstallSeam {
    pub(super) fn product() -> InstallSeam {
        InstallSeam {
            spawn: spawn_install_thread,
            run: Arc::new(crate::updater::run_job),
            stale_after: garim_vcam::reader_count_stale_after,
            fresh_read_within: garim_vcam::FRESH_READ_WITHIN,
            readers: Keeper::readers_taken,
            no_loop: |keeper| !view_model::loop_alive(keeper.view().phase),
            launch: Box::new(platform::launch_installed_bundle),
            remove_zip: crate::updater::remove_update_zip,
        }
    }
}

/// The worker of the install's jobs.
fn spawn_install_thread(job: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("garim-update-install".to_owned())
        .spawn(job)
        .map(drop)
}

/// The product's `InstallParts`: a view over the app for one call of the
/// machine. `ctx` is `None` on the exit path only, where nothing is shown.
/// It keeps no time: every method that needs one is given the pass's.
pub(super) struct AppParts<'a> {
    pub(super) app: &'a mut App,
    pub(super) ctx: Option<&'a egui::Context>,
}

impl AppParts<'_> {
    /// The window's context, unless the process exits.
    fn shown_ctx(&self) -> Option<&egui::Context> {
        self.ctx.filter(|_| !self.app.installing.exiting)
    }

    /// The conditions' snapshot of this pass at `now`
    /// ([`App::install_snapshot`]).
    fn snapshot(&self, now: Instant) -> Snapshot {
        self.app.install_snapshot(now)
    }

    /// The window as the hand-over found it: shown again only when the
    /// hand-over hid it, with the focus only when it had it.
    fn show_after_hand_over(&mut self) {
        let Some(had_focus) = self.app.installing.hid_for_hand_over.take() else {
            return;
        };
        let Some(ctx) = self.shown_ctx() else {
            return;
        };
        let ctx = ctx.clone();
        self.app.set_hidden(false);
        self.app.set_window_visible(&ctx, true);
        if had_focus {
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        ctx.request_repaint();
    }
}

impl App {
    /// The conditions' snapshot of this pass at `now`. A place that was
    /// never read is a place that fails, so the rows before it are still
    /// asked first. Logs nothing: it is built at every step; a press that
    /// ends on the unread place says so once ([`App::after_not_begun`]).
    pub(super) fn install_snapshot(&self, now: Instant) -> Snapshot {
        let app = self;
        let place = match app.place {
            PlaceRead::Read(place) => place,
            PlaceRead::NotAsked | PlaceRead::Reading(_) | PlaceRead::Unread => Place::UNREAD,
        };
        let (count, stamp) = (app.install_seam.readers)(&app.keeper);
        let zip_ready = match (&app.download, &app.installing.zip) {
            (Download::Ready { path, .. }, Some(zip)) => *path == zip.path,
            _ => false,
        };
        Snapshot {
            offered: app.host == Host::MacOffered,
            setting_on: app.saved.user.auto_update == AutoUpdate::On,
            passed: matches!(app.verdict_seen, SelfVerdict::Passed { .. }),
            place,
            extension_on: view_model::extension(app.driver_now) == Extension::On,
            setup_at_rest: app.driver_now.requests_at_rest,
            readers: (count, stamp.map(|at| now.saturating_duration_since(at))),
            // On a system that publishes no bound (Linux): no count is
            // fresh, and `begin` answers `NoBound` once the earlier rows
            // hold.
            readers_fresh_for: (app.install_seam.stale_after)().unwrap_or(Duration::ZERO),
            no_loop: (app.install_seam.no_loop)(&app.keeper),
            // Only the hide to the tray counts as not shown: the system
            // reports a minimised or covered window as not visible too,
            // and such a window is still open in front of its user.
            window_shown: !app.hidden,
            zip_ready,
        }
    }

    /// Whether this pass holds for the unattended install at `now`: every
    /// row of `standing(Unattended)` holds over a snapshot whose ready row
    /// is the resting file (the begin's own snapshot names the file only
    /// once a begin is under way), and the table shows that file `Ready`
    /// (not when the machine is spent or tried it, or an install is
    /// current). Never for a build that plants the screen's state, nor
    /// while a restart is launching. The camera's set-up wanting Garim
    /// restarted cannot hold here: the extension row is false then.
    fn unattended_holds(&self, now: Instant) -> bool {
        if !self.install_follows || self.launching() {
            return false;
        }
        let snapshot = Snapshot {
            zip_ready: matches!(self.download, Download::Ready { .. }),
            ..self.install_snapshot(now)
        };
        standing(InstallAsked::Unattended, &snapshot).is_ok()
            && matches!(self.install_state(), InstallShown::Ready(_))
    }
}

impl InstallParts for AppParts<'_> {
    fn standing(&self, asked: InstallAsked, now: Instant) -> Result<(), Blocked> {
        standing(asked, &self.snapshot(now))
    }

    fn stale_after(&self) -> Option<Duration> {
        (self.app.install_seam.stale_after)()
    }

    fn readers(&self) -> (ReaderCount, Option<Instant>) {
        (self.app.install_seam.readers)(&self.app.keeper)
    }

    fn seal(&mut self, sealed: bool) {
        let app = &mut *self.app;
        if sealed {
            app.flush_writers();
        } else if let Some(told) = &app.installing.told_unseal {
            told(app.screen);
        }
        app.seal_writers(sealed);
        app.installing.sealed = sealed;
        app.block_reader_starts();
        if sealed {
            app.preview.idle(&app.keeper, Some(false));
            return;
        }
        if app.installing.handed_over {
            app.installing.handed_over = false;
            self.show_after_hand_over();
        }
    }

    fn hide_window(&mut self) {
        let app = &mut *self.app;
        // Before the early return of a window already hidden: no question
        // outlives the hand-over.
        app.quit_question = None;
        app.installing.handed_over = true;
        app.installing.hid_for_hand_over = (!app.hidden).then_some(app.focused_now == Some(true));
        if app.hidden {
            return;
        }
        app.set_hidden(true);
        if let Some(ctx) = self.shown_ctx() {
            let ctx = ctx.clone();
            self.app.set_window_visible(&ctx, false);
        }
    }

    fn start(&mut self, job: Job) {
        let app = &mut *self.app;
        if matches!(job, Job::Prepare(_)) {
            app.installing.abandoned.store(false, Ordering::SeqCst);
        }
        let Some(dir) = (app.download_seam.dir)() else {
            tracing::warn!("update install: no update directory; the job did not start");
            app.installing.held_answer = Some(Outcome::NotStarted);
            return;
        };
        let (sender, answer) = mpsc::channel();
        let run = Arc::clone(&app.install_seam.run);
        let verdict = app.verdict_seen.clone();
        let abandoned = Arc::clone(&app.installing.abandoned);
        let wake = Arc::clone(&app.pick_wake);
        let worker = move || {
            // Declared before the sender, so the window is woken after the
            // answer is sent, or after a panic dropped the sender.
            let _woken = WakeOnDrop(wake);
            let sender = sender;
            let _ = sender.send(run(job, &dir, &verdict, &abandoned));
        };
        match (app.install_seam.spawn)(Box::new(worker)) {
            Ok(()) => app.installing.job = Some(answer),
            Err(_) => {
                tracing::warn!("update install: the job could not be started: no thread");
                app.installing.held_answer = Some(Outcome::NotStarted);
            }
        }
    }

    fn abandon(&mut self) {
        self.app.installing.abandoned.store(true, Ordering::SeqCst);
    }

    fn finished(&mut self) -> Option<Outcome> {
        let installing = &mut self.app.installing;
        if let Some(answer) = installing.held_answer.take() {
            return Some(answer);
        }
        let answer = match installing.job.as_ref()?.try_recv() {
            Ok(answer) => answer,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Outcome::Panicked,
        };
        installing.job = None;
        Some(answer)
    }

    fn remove_zip(&mut self, zip: &Path) {
        let app = &mut *self.app;
        (app.install_seam.remove_zip)(zip);
        if matches!(&app.download, Download::Ready { path, .. } if path == zip) {
            app.download = Download::None;
            app.installing.held = false;
        }
    }

    fn release_lock(&mut self) -> bool {
        self.app.stop_download();
        (self.app.restart_seam.release)()
    }

    fn launch(&mut self, start: UpdateStart, wants_front: bool) {
        let app = &mut *self.app;
        let (slot, wake) = (
            Arc::clone(&app.installing.launched),
            Arc::clone(&app.pick_wake),
        );
        let done = Box::new(move |answer: Launch| {
            {
                let mut first = slot.lock().unwrap_or_else(PoisonError::into_inner);
                first.get_or_insert(answer);
            }
            wake();
        });
        (app.install_seam.launch)(start, wants_front, done);
    }

    fn launched(&self) -> Option<Launch> {
        *self
            .app
            .installing
            .launched
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn last_window(&mut self, at_path: AtPath) {
        self.app.tray = None;
        self.app.installing.last_window = Some(at_path);
        if let Some(ctx) = self.shown_ctx() {
            let ctx = ctx.clone();
            self.app.show_window(&ctx);
        }
    }

    fn last_window_closed(&self) -> bool {
        self.app.installing.last_window_closed
    }

    fn exit(&mut self) {
        if self.app.installing.exiting {
            return;
        }
        self.app.installing.exiting = true;
        self.app.quitting = true;
        if let Some(ctx) = self.ctx {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            ctx.request_repaint();
        }
    }
}

/// The press and its pending phases.
impl App {
    /// A press of 지금 설치 on a ready file at `now`, or Garim going on from
    /// a pressed download (`hand_on`): the remembered reader end is
    /// cleared, and ONE fresh read of the extension is asked. With no
    /// driver nothing can be read: the library is asked once now and no
    /// press is kept.
    pub(super) fn begin_pending(&mut self, hand_on: bool, now: Instant) {
        self.installing.held = false;
        match (self.driver.refresh)() {
            Some(ticket) => {
                self.installing.pending = Some(Pending {
                    hand_on,
                    phase: Phase::Reading { ticket, since: now },
                    waited_for_setup: false,
                    waited_for_loop: false,
                });
            }
            None => {
                self.installing.pending = None;
                let _ = self.try_begin(None, now, InstallAsked::Pressed);
            }
        }
        self.show_install();
    }

    /// The reader count when it is known: a `Known` count copied no longer
    /// ago than the published bound. A stale count, one with no copy time,
    /// an unknown one, and any count where no bound is published are not
    /// known.
    pub(super) fn readers_known(&self, now: Instant) -> Option<u32> {
        let bound = (self.install_seam.stale_after)()?;
        match (self.install_seam.readers)(&self.keeper) {
            (ReaderCount::Known(count), Some(at)) if now.saturating_duration_since(at) <= bound => {
                Some(count)
            }
            _ => None,
        }
    }

    /// The install's part of a logic pass at `now`, between the download's
    /// verdict and the shown state: a known zero clears the remembered
    /// reader end; then the pending press moves on, then the unattended
    /// path's count and read, and a running install is stepped (a begin of
    /// this pass in the same pass).
    /// `settled`: the download's verdict was read in this pass, and whether
    /// it left a ready file.
    pub(super) fn pass_installing(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
        settled: Option<bool>,
    ) {
        if self.readers_known(now) == Some(0) {
            self.installing.held = false;
        }
        let woke = std::mem::take(&mut self.woke_now);
        // A wake is looked at first: one seen in the verdict's own pass
        // withholds the hand-on.
        if woke {
            self.installing.pressed_download = false;
        }
        if let Some(ready) = settled {
            let marked = std::mem::take(&mut self.installing.pressed_download);
            if ready && marked && self.window_in_use() && self.screen == Screen::Version {
                if self.host == Host::WindowsOffered {
                    // Windows' machine takes the press in this pass's
                    // `pass_setup`; macOS's install is never begun here.
                    self.setup_pressed = true;
                } else {
                    self.begin_pending(true, now);
                }
            }
        }
        if self.host == Host::WindowsOffered {
            return;
        }
        if let Some(pending) = self.installing.pending.take() {
            self.pass_pending(ctx, now, pending, woke);
        }
        self.pass_unattended(ctx, now, woke);
        if self.installing.running() {
            self.step_install(Some(ctx), now, woke);
        }
    }

    /// Garim's window is the one in use in this pass: visible by the
    /// toolkit's report and not hidden, with the keyboard focus, and no
    /// successor is being launched. An unknown report withholds.
    fn window_in_use(&self) -> bool {
        self.visible(self.reported_now) == Some(true)
            && self.focused_now == Some(true)
            && !self.launching()
    }

    /// A pending press in this pass: dropped by a wake, a hand-on's also
    /// when the window is no longer the one in use, and by its bound; else
    /// moved on by its phase.
    fn pass_pending(&mut self, ctx: &egui::Context, now: Instant, pending: Pending, woke: bool) {
        if woke {
            tracing::info!(why = "woke", "update install: a pending press was dropped");
            return;
        }
        let shown_and_focused =
            self.visible(self.reported_now) == Some(true) && self.focused_now == Some(true);
        if pending.hand_on && !shown_and_focused {
            tracing::info!(
                why = "turned-away",
                "update install: a pending press was dropped"
            );
            return;
        }
        let ask_again = ask_again_bound(self.system);
        let fresh = self.install_seam.fresh_read_within;
        // A wait past its bound asks nothing more: neither `begin` nor a
        // new read. A read is judged after it moves: one served late still
        // counts.
        let waiting = matches!(
            pending.phase,
            Phase::SetupWait { .. } | Phase::LoopWait { .. }
        );
        if waiting && expired(&pending.phase, now, fresh, ask_again) {
            tracing::info!(why = "bound", "update install: a pending press was dropped");
            return;
        }
        let kept = self.move_pending(ctx, now, pending);
        self.installing.pending = match kept {
            Some(kept) if expired(&kept.phase, now, fresh, ask_again) => {
                tracing::info!(why = "bound", "update install: a pending press was dropped");
                None
            }
            other => other,
        };
    }

    /// The unattended install's part of a pass at `now`: an outstanding
    /// read is moved or dropped; with none outstanding at the pass's start
    /// the idle count is ticked with this pass's gaps (taken, so a pass
    /// that measured nothing counts nothing), from zero in the first pass
    /// that holds; when it is full and nothing is current, one fresh read
    /// is asked and the count starts again. A read outstanding stops the
    /// count, so five full minutes of holding passes follow any drop.
    fn pass_unattended(&mut self, ctx: &egui::Context, now: Instant, woke: bool) {
        let gaps = std::mem::replace(&mut self.gaps_now, super::NO_GAPS);
        let outstanding = self.installing.unattended_read.is_some();
        let holds = self.unattended_holds(now);
        if let Some(read) = self.installing.unattended_read.take() {
            self.move_unattended_read(ctx, now, read, woke, holds);
        }
        if outstanding {
            self.installing.held_before = false;
            return;
        }
        let counted = std::mem::replace(&mut self.installing.held_before, holds) && holds;
        if !self.installing.idle.tick(gaps, counted) || self.installing.current() {
            return;
        }
        // `tick` keeps answering full and has no reset of its own.
        self.installing.idle = IdleMinutes::new();
        self.installing.held_before = false;
        match (self.driver.refresh)() {
            Some(ticket) => {
                self.installing.unattended_read = Some(UnattendedRead { ticket, since: now });
                tracing::info!("update install: an unattended read was asked");
            }
            None => tracing::debug!("update install: no driver to read; nothing begins"),
        }
    }

    /// One step of the unattended `read` at `now`: dropped by a wake, by
    /// this pass not holding, by its bound while unserved, and by a failed
    /// read; kept while unserved within its bound; once served and
    /// answered, `begin` is asked as an unattended install in this pass. A
    /// read served late still counts: the served check comes before the
    /// bound.
    fn move_unattended_read(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
        read: UnattendedRead,
        woke: bool,
        holds: bool,
    ) {
        let driver = self.driver_now;
        let why = if woke {
            "woke"
        } else if !holds {
            "not-holding"
        } else if driver.refresh_served < Some(read.ticket) {
            let waited = now.saturating_duration_since(read.since);
            if waited <= self.install_seam.fresh_read_within {
                self.installing.unattended_read = Some(read);
                return;
            }
            "bound"
        } else if driver.last_read == LastRead::Failed {
            "read-failed"
        } else {
            let _ = self.try_begin(Some(ctx), now, InstallAsked::Unattended);
            return;
        };
        drop_unattended_read(why);
    }

    /// One step of the machine at `now` with the inputs gathered since the
    /// last; its end is applied, what is shown recomputed, and the next
    /// pass asked for by the machine's deadline.
    pub(super) fn step_install(&mut self, ctx: Option<&egui::Context>, now: Instant, woke: bool) {
        let inputs = Inputs {
            now,
            woke,
            demand: std::mem::take(&mut self.installing.demand),
            quit: std::mem::take(&mut self.installing.quit),
        };
        let stepped = self.with_machine(ctx, |machine, parts| {
            (machine.step(&inputs, parts), machine.next_deadline())
        });
        let Some((ended, deadline)) = stepped else {
            return;
        };
        if let Some(ended) = ended {
            self.after_end(&ended, now);
        }
        // The file the machine was begun with is kept while it may still
        // be named: sealed, past the hand-over, or a report still owed by
        // the drain (which names its version); then it is let go.
        if !self.installing.running() {
            self.installing.zip = None;
        }
        self.show_install();
        if let (Some(ctx), Some(deadline)) = (ctx, deadline) {
            ctx.request_repaint_after(deadline.saturating_duration_since(now));
        }
    }

    /// What an end leaves for 버전: the reader end remembered, or the
    /// failure shown (a by-hand one bars its file for the run and ends the
    /// ready download), or nothing.
    pub(super) fn after_end(&mut self, ended: &Ended, now: Instant) {
        let version = self.installing.zip.as_ref().map(|zip| zip.version);
        match ended_shown(ended, self.readers_known(now)) {
            AfterEnd::Nothing => {}
            AfterEnd::Held => self.installing.held = true,
            AfterEnd::Failed(retry) => {
                self.installing.held = false;
                // With no file record there is no version to name: the
                // failure already shown stays rather than being wiped.
                match version {
                    Some(version) => self.installing.failed = Some((retry, version)),
                    None => tracing::error!("update install: a failing end had no file record"),
                }
                if retry == InstallRetry::ByHand {
                    self.bar_ready_file();
                }
            }
        }
    }

    /// The ready file is refused for the run and the download ends.
    fn bar_ready_file(&mut self) {
        if let Download::Ready { file, .. } = std::mem::replace(&mut self.download, Download::None)
        {
            self.refused.push(file);
        }
    }

    /// The screen is about to change, the window is asked to show, or the
    /// system said "opened again": an unattended read and a pending press
    /// are dropped (they never stand together); a sealed install before its
    /// hand-over is ended AT ONCE (the machine unseals in this step) so the
    /// change is served on an unsealed window.
    pub(super) fn demand_now(&mut self, ctx: &egui::Context) {
        if self.installing.unattended_read.take().is_some() {
            drop_unattended_read("demand");
        }
        if self.installing.pending.take().is_some() {
            tracing::info!(
                why = "demand",
                "update install: a pending press was dropped"
            );
            self.show_install();
            return;
        }
        if self.installing.sealed && !self.installing.handed_over {
            self.installing.demand = true;
            if let Some(now) = self.now_of_pass {
                self.step_install(Some(ctx), now, false);
            }
        }
    }

    /// The tray's Quit at `now`. After the hand-over it is only given to
    /// the machine ([`App::tray_quit_answered`]), which finishes the swap
    /// first: no question. Before it, a quit that would cut an app's video
    /// asks first, and drops nothing: "Keep using Garim" keeps a pending
    /// press and an unattended read as they were. Otherwise the quit is
    /// answered at once.
    pub(super) fn tray_quit(&mut self, ctx: &egui::Context, now: Instant) {
        if !self.installing.handed_over {
            let facts = self.unseen(now);
            if super::quit_cuts_a_reader(facts.readers, facts.loop_exists_or_starting) {
                self.ask_quit(ctx, facts.garim_camera_app.as_ref(), super::QuitAsked::Tray);
                return;
            }
        }
        self.tray_quit_answered(ctx, now);
    }

    /// The tray's Quit, asked or answered: an unattended read and a pending
    /// press are dropped; before the hand-over the install is first ended by
    /// the quit (unsealed), then the quit goes ahead; after the hand-over
    /// the quit is only given to the machine (no viewport is closed).
    pub(super) fn tray_quit_answered(&mut self, ctx: &egui::Context, now: Instant) {
        if self.installing.unattended_read.take().is_some() {
            drop_unattended_read("quit");
        }
        if self.installing.pending.take().is_some() {
            tracing::info!(why = "quit", "update install: a pending press was dropped");
        }
        if self.installing.handed_over {
            self.installing.quit = true;
            return;
        }
        if self.installing.sealed {
            self.installing.quit = true;
            self.step_install(Some(ctx), now, false);
        }
        self.quit_now(ctx);
    }

    /// A close that quits while sealed before the hand-over is first given
    /// to the machine as the tray's Quit is: it ends unsealed.
    pub(super) fn close_quits_install(&mut self, ctx: &egui::Context) {
        if !self.installing.sealed || self.installing.handed_over {
            return;
        }
        self.installing.quit = true;
        if let Some(now) = self.now_of_pass {
            self.step_install(Some(ctx), now, false);
        }
    }

    /// The exit path: while the swap runs, waits for its answer on the
    /// worker (the one blocking receive) and steps the machine with the
    /// quit, never without it, so nothing is launched into a logout.
    /// Nothing is shown: there is no window context here.
    pub(super) fn finish_install_at_exit(&mut self) {
        self.installing.unattended_read = None;
        self.installing.exiting = true;
        while self
            .installing
            .machine
            .as_ref()
            .is_some_and(Install::holds_exit)
        {
            if self.installing.held_answer.is_none() {
                let Some(job) = self.installing.job.as_ref() else {
                    tracing::error!("update install: the swap holds the exit with no job out");
                    return;
                };
                // A closed channel is left for `finished`, which answers
                // `Panicked`.
                if let Ok(answer) = job.recv() {
                    self.installing.held_answer = Some(answer);
                    self.installing.job = None;
                }
            }
            self.installing.quit = true;
            self.step_install(None, Instant::now(), false);
        }
    }

    /// The one window shown when no app is left at the path, drawn in
    /// place of every screen, with no bar (the system's title bar stays).
    /// Escape and ⌘W close it as the close button does: the machine sees
    /// the mark and exits; the releases page opens through the window's
    /// own way of opening an address.
    pub(super) fn draw_last_window(&mut self, ui: &mut egui::Ui, at_path: AtPath) {
        if super::take_command_w(ui) || super::first_escape(ui) {
            self.installing.last_window_closed = true;
        }
        let unknown = at_path == AtPath::Unknown;
        if info_view::last_window(ui, &self.strings, self.system, unknown) {
            (self.open)(Address::Releases);
        }
    }

    /// The table's answer with the install's own states laid over it.
    pub(super) fn install_over_table(&self, table: InstallShown) -> InstallShown {
        let installing = &self.installing;
        let machine = installing.machine.as_ref();
        let ready = match &self.download {
            Download::Ready { file, .. } => Some(file.version),
            _ => None,
        };
        // A pending press is about the ready file; an install in hand, or
        // its drain, about the file it was begun with.
        let version = if installing.pending.is_some() {
            ready
        } else {
            installing.zip.as_ref().map(|zip| zip.version).or(ready)
        };
        let facts = OverFacts {
            failed: installing.failed,
            spent: machine.is_some_and(Install::spent),
            draining: installing.draining(),
            tried: machine.and_then(Install::tried).copied(),
            installing: version.filter(|_| installing.shows_installing()),
            held: installing.held,
            count_known_zero: self
                .now_of_pass
                .is_some_and(|now| self.readers_known(now) == Some(0)),
        };
        install_over(table, &facts)
    }

    /// One step of `pending` by its phase at `now`; what stays pending.
    fn move_pending(
        &mut self,
        ctx: &egui::Context,
        now: Instant,
        pending: Pending,
    ) -> Option<Pending> {
        let driver = self.driver_now;
        let next = match pending.phase {
            Phase::Reading { ticket, .. } => {
                if driver.refresh_served < Some(ticket) {
                    return Some(pending);
                }
                if driver.last_read == LastRead::Failed {
                    tracing::info!(
                        why = "read-failed",
                        "update install: a pending press was dropped"
                    );
                    return None;
                }
                self.try_begin(Some(ctx), now, InstallAsked::Pressed)
            }
            Phase::SetupWait { .. } => {
                if self.readers_known(now).is_some_and(|count| count > 0) {
                    self.installing.held = true;
                    return None;
                }
                if !driver.requests_at_rest {
                    return Some(pending);
                }
                let ticket = (self.driver.refresh)()?;
                return Some(Pending {
                    phase: Phase::Reading { ticket, since: now },
                    ..pending
                });
            }
            Phase::LoopWait { .. } => self.try_begin(Some(ctx), now, InstallAsked::Pressed),
        };
        after_try(pending, next, now)
    }

    /// `begin` on the ready file, asked by `asked`, when this pass's driver
    /// facts say the extension is freshly on; what the answer leaves for
    /// the press (an unattended attempt always ends: nothing waits for it).
    pub(super) fn try_begin(
        &mut self,
        ctx: Option<&egui::Context>,
        now: Instant,
        asked: InstallAsked,
    ) -> Next {
        let driver = self.driver_now;
        let on = view_model::extension(driver) == Extension::On;
        // An ON no read stands behind is not a fresh ON; a failed latest
        // read says the driver does not know.
        let unread_on = driver.last_read == LastRead::NothingRead && on;
        if unread_on || driver.last_read == LastRead::Failed || !on {
            not_begun_line(asked, "extension");
            return Next::Ended;
        }
        let Download::Ready { file, path } = &self.download else {
            not_begun_line(asked, "no-file");
            return Next::Ended;
        };
        let zip = Zip {
            path: path.clone(),
            version: file.version,
            sha256: file.sha256.clone(),
        };
        self.installing.zip = Some(zip.clone());
        let begun = self.with_machine(ctx, |machine, parts| machine.begin(asked, zip, now, parts));
        match begun {
            Some(Ok(())) => {
                self.installing.failed = None;
                Next::Ended
            }
            Some(Err(not_begun)) => {
                self.installing.zip = None;
                self.after_not_begun(&not_begun, now, asked)
            }
            None => {
                self.installing.zip = None;
                tracing::error!("update install: the machine was in use");
                Next::Ended
            }
        }
    }

    /// What a refused `begin` leaves: a reader counted ends the press held,
    /// whichever block the library named first; the set-up's and a loop's
    /// short blocks are waited for; every other refusal ends it. On the
    /// unattended path every refusal ends it with no wait and nothing
    /// remembered: nobody pressed and nothing was sealed, and the next
    /// full count tries again. `Busy`, `Spent` and `Tried` cannot reach it
    /// (the count does not run then), so they are logged as errors.
    fn after_not_begun(&mut self, not_begun: &NotBegun, now: Instant, asked: InstallAsked) -> Next {
        if asked == InstallAsked::Unattended {
            let why = not_begun_word(not_begun);
            match not_begun {
                NotBegun::Busy | NotBegun::Spent | NotBegun::Tried => tracing::error!(
                    why,
                    "update install: an unattended install met a refusal it cannot meet"
                ),
                _ => not_begun_line(asked, why),
            }
            return Next::Ended;
        }
        let counted = self.readers_known(now).is_some_and(|count| count > 0);
        let place_unread = !matches!(self.place, PlaceRead::Read(_));
        if *not_begun == NotBegun::Blocked(Blocked::NotInApplications) && place_unread {
            // Once per press: the press ends here.
            tracing::error!("update install: the install place was not read");
        }
        match not_begun {
            NotBegun::Blocked(Blocked::Setup) => Next::WaitForSetup,
            NotBegun::Blocked(Blocked::Loop | Blocked::Readers) if counted => {
                self.installing.held = true;
                Next::Ended
            }
            NotBegun::Blocked(Blocked::Loop) => Next::WaitForLoop,
            NotBegun::Blocked(Blocked::Readers | Blocked::NoExtension) | NotBegun::NoBound => {
                let why = not_begun_word(not_begun);
                tracing::info!(why, "update install: a press did not begin");
                Next::Ended
            }
            NotBegun::Busy | NotBegun::Spent | NotBegun::Tried | NotBegun::Blocked(_) => {
                let why = not_begun_word(not_begun);
                tracing::error!(why, "update install: a press met a refusal it cannot meet");
                Next::Ended
            }
        }
    }

    /// Runs `call` with the machine and the product's parts; the machine is
    /// taken out for the call and put back after it. `None` when the
    /// machine is already in a call.
    pub(super) fn with_machine<R>(
        &mut self,
        ctx: Option<&egui::Context>,
        call: impl FnOnce(&mut Install, &mut AppParts<'_>) -> R,
    ) -> Option<R> {
        let mut machine = self.installing.machine.take()?;
        let answer = call(&mut machine, &mut AppParts { app: self, ctx });
        self.installing.machine = Some(machine);
        Some(answer)
    }
}

// The pressed install on Windows: the Setup machine (`updater::setup`)
// wired to the window. Nothing here starts by itself: every start is a
// press, and macOS's install machine is never begun for this host.

/// What keeps the update event alive: dropping it stops its thread and
/// frees its name (`platform::UpdateEvent` in the product).
pub(super) type EventGuard = Box<dyn std::any::Any>;

/// Makes the update event, with the callback its signal runs: its name and
/// its guard.
pub(super) type MakeEvent =
    Box<dyn FnMut(Box<dyn Fn() + Send>) -> std::io::Result<(String, EventGuard)>>;

/// The Setup thread's work for one job (`updater::setup_job` over
/// `platform`'s opener and start, in the product); `None` when it was
/// stopped.
pub(super) type RunSetup = Arc<dyn Fn(SetupJob) -> Option<SetupEnded> + Send + Sync>;

/// One start of Setup: the downloaded file, its record, the event's name
/// and the stop the window sets at exit.
pub(super) struct SetupJob {
    pub(super) path: PathBuf,
    pub(super) file: UpdateFile,
    pub(super) event: String,
    pub(super) stop: Stop,
}

/// What the Windows install needs from outside the window, as parameters:
/// tests replace each.
pub(super) struct SetupSeam {
    pub(super) make_event: MakeEvent,
    pub(super) run: RunSetup,
    /// Starts the Setup thread ("garim-update-setup").
    pub(super) spawn: Spawn,
    /// Stores the version a press tried (`settings::save_update_tried`).
    pub(super) save_tried: fn(&Path, &Version) -> std::io::Result<()>,
    /// Reads the version stored as tried (`settings::load_update_tried`).
    pub(super) load_tried: fn(&Path) -> crate::settings::Tried,
    /// Sweeps the update directory before a download
    /// (`platform::sweep_before_download`).
    pub(super) sweep_now: fn() -> SweepHandle,
}

impl SetupSeam {
    pub(super) fn product() -> SetupSeam {
        SetupSeam {
            make_event: Box::new(|on_signal| {
                let event = platform::make_update_event(on_signal)?;
                let name = event.name().to_owned();
                Ok((name, Box::new(event) as EventGuard))
            }),
            run: Arc::new(product_setup),
            spawn: spawn_setup_thread,
            save_tried: crate::settings::save_update_tried,
            load_tried: crate::settings::load_update_tried,
            sweep_now: platform::sweep_before_download,
        }
    }
}

/// The product's Setup thread: the held-file opener and Setup's start are
/// `platform`'s; the host's process id goes to Setup, which waits for it.
fn product_setup(job: SetupJob) -> Option<SetupEnded> {
    let pid = std::process::id();
    let event = job.event;
    let start = |held: &File, path: &Path| {
        let run = platform::start_setup(held, path, &event, pid)?;
        let wait: Box<dyn FnOnce() -> std::io::Result<Option<i32>> + Send> =
            Box::new(move || run.wait());
        Ok(wait)
    };
    crate::updater::setup_job(
        &job.path,
        &job.file,
        &platform::open_held,
        &start,
        &job.stop,
    )
}

/// The Setup thread.
fn spawn_setup_thread(job: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("garim-update-setup".to_owned())
        .spawn(job)
        .map(drop)
}

/// A started Setup's hold on the window: the event (its guard), its signal,
/// the thread's end and the stop. Dropped when the machine leaves waiting.
pub(super) struct SetupRun {
    _event: EventGuard,
    signal: mpsc::Receiver<()>,
    ended: mpsc::Receiver<SetupEnded>,
    pub(super) stop: Stop,
}

/// A Windows download that waits for a sweep of the update directory.
pub(super) enum DownloadSweep {
    None,
    /// The start's own sweep still runs.
    AwaitStart {
        pressed: bool,
    },
    /// This download's own sweep runs.
    Own {
        sweep: SweepHandle,
        pressed: bool,
    },
}

impl DownloadSweep {
    /// Drops a pending sweep of Garim's own download (the setting went
    /// off); a press's is left as it is.
    pub(super) fn drop_unpressed(&mut self) {
        if matches!(
            self,
            DownloadSweep::AwaitStart { pressed: false }
                | DownloadSweep::Own { pressed: false, .. }
        ) {
            *self = DownloadSweep::None;
        }
    }
}

/// `SetupParts` over the app, for one step of the Setup machine.
struct WindowsParts<'a> {
    app: &'a mut App,
    ctx: &'a egui::Context,
}

impl SetupParts for WindowsParts<'_> {
    fn store_tried(&mut self, v: &Version) -> std::io::Result<()> {
        let Some(path) = self.app.saved.path.clone() else {
            return Err(std::io::ErrorKind::NotFound.into());
        };
        let stored = (self.app.setup_seam.save_tried)(&path, v);
        // Read back after every store, a failed one too: Garim's own
        // download and start go by what the file holds.
        self.app.reload_tried();
        stored
    }

    fn read_tried(&mut self) -> crate::settings::Tried {
        self.app.tried
    }

    fn refuse_unattended(&mut self, v: &Version) {
        self.app.unattended_refused = Some(*v);
    }

    fn start_setup(&mut self, file: &UpdateFile) -> std::io::Result<()> {
        let path = match &self.app.download {
            Download::Ready { file: ready, path } if ready == file => path.clone(),
            _ => return Err(std::io::ErrorKind::NotFound.into()),
        };
        let wake = Arc::clone(&self.app.pick_wake);
        let (signal_sender, signal) = mpsc::channel();
        let signalled = Arc::clone(&wake);
        let on_signal = Box::new(move || {
            let _ = signal_sender.send(());
            signalled();
        });
        // The event first: Setup is started only with an event to set.
        let (event, guard) = (self.app.setup_seam.make_event)(on_signal)?;
        let (sender, ended) = mpsc::channel();
        let stop = Stop::new();
        let job = SetupJob {
            path,
            file: file.clone(),
            event,
            stop: stop.clone(),
        };
        let run = Arc::clone(&self.app.setup_seam.run);
        (self.app.setup_seam.spawn)(Box::new(move || {
            // The wake's guard before the sender is rebound, as in the
            // place's thread: the sender drops first, so a woken pass finds
            // the channel closed after an end or after a panic.
            let _ended = WakeOnDrop(wake);
            let sender = sender;
            if let Some(end) = run(job) {
                let _ = sender.send(end);
            }
        }))?;
        self.app.setup_run = Some(SetupRun {
            _event: guard,
            signal,
            ended,
            stop,
        });
        Ok(())
    }

    fn changed(&mut self, file: &UpdateFile) {
        self.app
            .fail_download(file.clone(), Some(crate::updater::DownloadError::Hash));
    }

    fn exit(&mut self) {
        self.app.quitting = true;
        self.ctx.send_viewport_cmd(ViewportCommand::Close);
        self.ctx.request_repaint();
    }

    fn refused(&mut self, held: Held) {
        let why = match held {
            Held::NotInPlace => "not-in-place",
            Held::NotRelease => "not-release",
            Held::Waiting => "waiting",
            Held::NoFile => "no-file",
            Held::Reader => "reader",
            // Rows of Garim's own start; a press is never held by them.
            Held::SettingOff => "setting-off",
            Held::Tried => "tried",
            Held::ReadersUnknown => "readers-unknown",
            Held::NotDrawn => "not-drawn",
            Held::NoFocus => "no-focus",
            Held::Locked => "locked",
            Held::Dialog => "dialog",
            Held::Panel => "panel",
            Held::NoRoom => "no-room",
        };
        tracing::info!(why, "update setup: a press was refused");
    }
}

impl App {
    /// The Setup machine's part of a logic pass: this pass's press, Setup's
    /// signal and the thread's end are stepped with the rows read now; when
    /// the machine is no longer busy, the event, the channels and the stop
    /// are let go.
    pub(super) fn pass_setup(&mut self, ctx: &egui::Context) {
        let ready = match &self.download {
            Download::Ready { file, .. } => Some(file.clone()),
            _ => None,
        };
        let rows = self.setup_rows(ready.as_ref());
        let events = self.setup_events();
        let mut machine = std::mem::take(&mut self.windows_install);
        machine.step(
            &rows,
            ready.as_ref(),
            events,
            &mut WindowsParts { app: self, ctx },
        );
        self.windows_install = machine;
        if !self.windows_install.busy() {
            self.setup_run = None;
        }
        // A later notice's first drawing counts nothing.
        if !matches!(self.windows_install.phase(), SetupPhase::Notice { .. }) {
            self.notice_drawn_at = None;
        }
        self.show_install();
    }

    /// Whether Garim's own download may start when its sweep ends clean:
    /// the setting is on and the found version is not tried.
    fn own_download_may_start(&self) -> bool {
        let untried = self
            .seen
            .2
            .as_ref()
            .is_some_and(|found| self.tried_this(&found.version) == TriedThis::No);
        self.auto_on() && untried
    }

    /// The Setup machine's rows for this pass, `ready` the downloaded file:
    /// a press's from the copy and the reader counts, Garim's own start's
    /// from the setting, the stored version, what the last `ui` drew of
    /// the main screen and this pass's screen, focus, lock and dialogs.
    fn setup_rows(&self, ready: Option<&UpdateFile>) -> Rows {
        let tried = ready.map_or(TriedThis::Unreadable, |file| self.tried_this(&file.version));
        // What the last `ui` drew of the main screen, and whether this
        // pass's screen is still the main one in a window the viewport does
        // not report invisible (minimised, or covered where the system
        // reports occlusion; Windows reports only minimised, and an
        // unreported state counts as visible: there the focus row guards a
        // window nobody sees).
        let seen = self.main_seen;
        let main_now = self.screen == Screen::Main && self.reported_now != Some(false);
        Rows {
            in_place: self.in_place,
            release: self.release,
            setup_running: false,
            file_ready: ready.is_some(),
            readers_now: self.setup_readers_now(),
            readers_last: self.setup_readers_last(),
            setting_on: self.auto_on(),
            tried,
            main_drawn: seen.is_some() && main_now,
            focused: self.focused_now,
            not_locked: !self.keeper.locked(),
            no_dialog: !self.dialog_open(),
            picture_place_free: seen.is_some_and(|seen| seen.place_free),
            notice_room: seen.is_some_and(|seen| seen.room),
        }
    }

    /// What happened since the last pass, each taken once: the press,
    /// Setup's signal and end, the showing's changes, the last `ui`, the
    /// skip and the notice row's drawn gap.
    fn setup_events(&mut self) -> Events {
        let (signal, ended) = match &self.setup_run {
            Some(run) => (run.signal.try_recv().is_ok(), take_end(&run.ended)),
            None => (false, None),
        };
        let began = std::mem::take(&mut self.showing_began);
        Events {
            install_pressed: std::mem::take(&mut self.setup_pressed),
            signal,
            ended,
            showing_began: began,
            showing_ended: std::mem::take(&mut self.showing_ended),
            // The pass that takes a new showing does not count the last
            // `ui` for it, so that a `ui` drawn before a hide cannot spend
            // the new showing's chance; the chance is then used one pass
            // later, at the showing's own first drawn, focused pass.
            ui_drawn: self.ui_ran && !began,
            skip_pressed: std::mem::take(&mut self.setup_skip),
            drawn: std::mem::take(&mut self.notice_drawn),
        }
    }

    /// One step of a Windows download that waits for its sweep: the start's
    /// sweep first (no download while it runs), then a sweep of this
    /// download's own; one that ends clean starts the download, one that
    /// does not skips this download only. Nothing while Setup is busy.
    pub(super) fn pass_download_sweep(&mut self) {
        if self.windows_install.busy() {
            self.download_sweep = DownloadSweep::None;
            return;
        }
        match std::mem::replace(&mut self.download_sweep, DownloadSweep::None) {
            DownloadSweep::None => {}
            DownloadSweep::AwaitStart { pressed } => {
                if self.sweep.read() == SweepState::Running {
                    self.download_sweep = DownloadSweep::AwaitStart { pressed };
                    return;
                }
                let sweep = (self.setup_seam.sweep_now)();
                sweep.set_wake(Arc::clone(&self.pick_wake));
                self.download_sweep = DownloadSweep::Own { sweep, pressed };
                self.pass_download_sweep();
            }
            DownloadSweep::Own { sweep, pressed } => match sweep.read() {
                SweepState::Running => self.download_sweep = DownloadSweep::Own { sweep, pressed },
                // Garim's own download only while the setting is still on
                // and the found version is still not stored as tried (a
                // press or a skip may have stored it during the sweep).
                SweepState::Clean if !pressed && !self.own_download_may_start() => {}
                SweepState::Clean => {
                    if self.start_download() && pressed {
                        self.installing.pressed_download = true;
                    }
                    self.show_install();
                }
                SweepState::NotClean => {
                    tracing::warn!("the update directory was not left clean; no download now");
                }
            },
        }
    }
}

/// The thread's end, once: a channel closed with nothing in it (the thread
/// ended without a word, a panic among them) is an end with no code.
fn take_end(ended: &mpsc::Receiver<SetupEnded>) -> Option<SetupEnded> {
    match ended.try_recv() {
        Ok(end) => Some(end),
        Err(mpsc::TryRecvError::Empty) => None,
        Err(mpsc::TryRecvError::Disconnected) => Some(SetupEnded::Exited(None)),
    }
}
