// SPDX-License-Identifier: GPL-3.0-or-later
//! The loop keeper: the one thread that starts and stops the frame loop
//! for the window, so the user interface thread never waits for a camera.
//!
//! The camera runs while the window is shown, for its preview, and stops
//! when the window is closed, hidden or minimised, unless a reader of Garim
//! Camera keeps the loop (ADR-0012 rule 3, "release at once"). The window
//! only reports: [`Keeper::shown`] on every full pass of its user interface,
//! [`Keeper::not_shown`] when it knows it is not visible. The keeper thread
//! owns the [`Pipeline`]; the window reads a copy of what it needs with
//! [`Keeper::view`] and takes the preview's reader with
//! [`Keeper::take_preview`]. Starting the host or the camera for a reader
//! while the window is hidden is ADR-0012 rule 2 (the lifecycle, a later
//! phase), not this module.
//!
//! Why a lease: the toolkit cannot always say that the window was
//! minimised. egui-winit 0.37 refreshes its `minimized` field on every
//! system but macOS (`src/lib.rs`, the `viewport_info.minimized` refresh
//! skipped there because asking deadlocks), and winit 0.30 never knows it
//! on Wayland (`platform_impl/linux/wayland/window/mod.rs`, `is_minimized`
//! returns `None`: "clients don't know whether they are minimized or not").
//! What every system does is stop running full passes of a window that is
//! not visible. So a pass counts as the window being shown for
//! [`PASS_LEASE`], and the demand lapses when no pass renews it. The lapse
//! is detection latency of at most `PASS_LEASE + TICK`; no release debounce
//! is added on top (ADR-0012 rule 3). A user interface that runs no pass for
//! a second for its own reasons (a modal move or resize loop, a menu, a file
//! dialog) also ends the demand; the loop starts again on the next pass. A
//! hung user interface thread releases the camera as a side effect. The
//! lease works only if the window runs a full pass at least once per
//! `PASS_LEASE` while it is shown; the window asks for a repaint about every
//! 33 ms while shown. A visible window that went idle without passes would
//! stop the camera, and each pass after that would re-arm a failed start.
//!
//! Who closes the camera: the loop's owner holds the camera handle by value
//! ([`Started::camera`]) and closing it is its drop. That is
//! `garim-capture`'s contract for `Capture::Camera` (`Send`; "when the drop
//! returns, capture has stopped", ADR-0008). LinuxBroadcast
//! (<https://github.com/Pedrojok01/linux-broadcast>,
//! `crates/pipeline/src/lazy.rs`) does the same: its feeder thread owns its
//! source, starts it itself when it engages (`start_source`) and takes it
//! down itself (`stop_source`, `self.source.take()`). The keeper drops the
//! camera before it joins the loop, so the camera goes off at once
//! (ADR-0012 rule 3) while the loop's threads may take longer. Frames
//! already inside the loop are still composed and sent under their own
//! policy (never the raw picture); after them the loop sends the neutral
//! frame. Settings set while a loop is being stopped, or in the turn that
//! decides the stop, go to the next loop; the frames still inside the
//! stopping loop (at most the one in inference and the one in the mailbox)
//! are composed under the settings they were planned with.
//!
//! Invariants:
//! - the window's calls ([`Keeper::shown`], [`Keeper::not_shown`],
//!   [`Keeper::set_settings`], [`Keeper::view`], [`Keeper::take_preview`]
//!   and dropping the keeper) never wait behind a start, a stop or a join:
//!   the state's one lock is held only to copy or move small values, never
//!   across [`LoopSource::start`], [`Pipeline::stop`],
//!   [`Pipeline::set_settings`], a status read, a [`LoopSignals`] call,
//!   [`PreviewStop::stop`], or the drop of a reader or of the signals;
//! - a start that failed is not tried again until the window's demand ended
//!   and returned ([`may_start`]);
//! - the policy of the last frame the transport accepted (handed to the
//!   driver, which a reader may still hold) stays known after its loop is
//!   gone, until a newer loop sends a frame ([`LoopView::published`]), so
//!   the window can keep saying that a bare "show as is" frame may be shown
//!   (ADR-0004); it is not proof that a reader exists;
//! - nothing here logs a pixel, a rect, a device id or a path.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use garim_core::{PolicyOutput, Recovery, Stage, StageError};
use garim_vcam::{ReaderCount, SessionState};

use crate::pipeline::{
    self, InferenceState, Pipeline, PreviewReader, PreviewStop, Status, StatusHandle,
};

/// How long one full user interface pass keeps the window counting as
/// shown. Equal to `view_model::STALE_AFTER` (one second), the same
/// "silence means gone" bound.
pub const PASS_LEASE: Duration = Duration::from_secs(1);

/// How often the keeper thread looks when nothing wakes it: eframe's own
/// interval for running a window that is not visible
/// (`INVISIBLE_WINDOW_REPAINT_INTERVAL`, eframe 0.37 `src/native/run.rs`).
pub const TICK: Duration = Duration::from_millis(100);

/// The error for a keeper thread that cannot be spawned, a loop that ended
/// without saying why, and a start that panicked.
const KEEPER_FATAL: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

/// Where a frame loop comes from.
///
/// A transport is made by `make_camera` on the loop's output thread
/// (`VirtualCamera` has no `Send` bound), so its `Signals` exist only after
/// [`Pipeline::start`] returned. An implementation hands them out of
/// `make_camera` through a shared slot (for example an
/// `Arc<OnceLock<Signals>>`) and, until the slot is set, its
/// [`LoopSignals`] answer `ReaderCount::Unknown`,
/// `SessionState::NotStarted` and `keeps_loop() == false`. With no loop there are no signals at all.
pub trait LoopSource: Send {
    /// Opens the camera and starts a loop with the preview on. May block (a
    /// permission prompt); the keeper calls it on its own thread only. An
    /// `Err` is reported in [`LoopView::start_error`]; a panic is caught and
    /// reported as stage `Output`, `Fatal`.
    ///
    /// On `Err`, and when it unwinds, it has closed anything it opened:
    /// holding the camera in a local until it is moved into
    /// [`Started::camera`] gives that for free. A start that may wait
    /// without bound must not hold the camera open while it waits (a
    /// permission prompt is the system's, before the device opens).
    ///
    /// It returns promptly once [`Pipeline::start`] has returned: the loop
    /// already sends frames under the settings read before the start, and
    /// newer settings reach it only when `start` returns.
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError>;
}

/// A loop a [`LoopSource`] started.
pub struct Started {
    /// Whatever keeps the physical camera open; dropping it closes the
    /// camera (the capture trait's contract for `Capture::Camera`). The
    /// source moves its `Capture::Camera` here and keeps no other handle on
    /// it; the keeper cannot check that, so a source's own tests assert the
    /// close. Declared first because fields drop in declaration order and
    /// `Pipeline`'s drop joins its threads: a plain drop of a `Started`
    /// closes the camera at once, as the keeper's own stop does.
    pub camera: Box<dyn Send>,
    /// The running loop, started with the preview on.
    pub pipeline: Pipeline,
    /// What the loop's transport reports.
    pub signals: Arc<dyn LoopSignals>,
}

/// What the running loop's transport reports. None of the three blocks, and
/// an implementation is cheap to drop: the window's thread may drop the last
/// reference.
pub trait LoopSignals: Send + Sync {
    /// How many programs read Garim Camera, for the window's warnings.
    fn readers(&self) -> ReaderCount;
    /// Whether this host's frames are the ones Garim Camera shows.
    fn session(&self) -> SessionState;
    /// Whether a reader needs this loop to keep running while the window is
    /// not shown. How an unknown reader count is read is the transport's to
    /// decide later (see `ReaderCount::Unknown`'s doc in `garim-vcam`); the
    /// real source answers false on an unknown count, provisionally.
    fn keeps_loop(&self) -> bool;
}

/// Where the keeper is with the loop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// No loop.
    Idle,
    /// [`LoopSource::start`] is running.
    Starting,
    /// A loop runs.
    Running,
    /// A loop is being stopped and joined.
    Stopping,
}

/// What the window needs for one pass, read by [`Keeper::view`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LoopView {
    /// Where the keeper is.
    pub phase: Phase,
    /// One more for every loop started; 0 before the first.
    pub generation: u64,
    /// The status of the current or the stopping loop, read now; `None`
    /// with no loop.
    pub status: Option<Status>,
    /// The loop's reader count; `Unknown` without a loop.
    pub readers: ReaderCount,
    /// The loop's session state; `Unknown` without a loop.
    pub session: SessionState,
    /// The policy of the last frame the transport accepted
    /// (`SendOutcome::Sent`, handed to the driver), of this loop or an
    /// earlier one: what a reader may hold. Not proof that a reader exists.
    /// `None` before any frame was accepted.
    pub published: Option<PolicyOutput>,
    /// Why the last start failed or the last loop ended by itself; cleared
    /// when a start begins.
    pub start_error: Option<StageError>,
}

/// The window's handle on the keeper thread. Owned by the window on the
/// user interface thread; it holds no join handle, so dropping it never
/// waits.
pub struct Keeper {
    shared: Arc<Shared>,
}

struct Shared {
    state: Mutex<State>,
    /// Wakes the keeper thread, and whoever waits for its turns.
    changed: Condvar,
    /// Whether a panic of the current loop's signals was logged, so a
    /// signals object that panics on every call logs once per loop.
    signals_panic_logged: AtomicBool,
}

struct State {
    phase: Phase,
    generation: u64,
    /// Of the current or the stopping loop.
    status: Option<StatusHandle>,
    /// Until the window takes it.
    reader: Option<PreviewReader>,
    stopper: Option<PreviewStop>,
    signals: Option<Arc<dyn LoopSignals>>,
    /// Set by `shown`; cleared by `not_shown`.
    last_pass: Option<Instant>,
    /// One more whenever the window stops counting as shown.
    demand_epoch: u64,
    failed_in_epoch: Option<u64>,
    settings: pipeline::Settings,
    settings_dirty: bool,
    last_published: Option<PolicyOutput>,
    start_error: Option<StageError>,
    quit: bool,
    /// Something changed that the keeper thread should look at now.
    poked: bool,
    /// Turns the keeper thread finished.
    turns: u64,
    /// One more on every change a waiter may want to see.
    changes: u64,
}

/// Whether the window counts as shown at `now`: a pass happened at most
/// [`PASS_LEASE`] before. A `now` earlier than the pass counts as shown.
pub fn window_shown(last_pass: Option<Instant>, now: Instant) -> bool {
    last_pass.is_some_and(|pass| now.saturating_duration_since(pass) <= PASS_LEASE)
}

/// Whether a loop should run: the window is shown, or a reader keeps it.
pub fn loop_wanted(shown: bool, kept_by_a_reader: bool) -> bool {
    shown || kept_by_a_reader
}

/// Whether a start may be tried: none failed in the current demand epoch.
/// A failed start is tried again only after the demand ended and returned
/// (the window was not shown, then shown again); the keeper does not retry
/// by itself for any `Recovery` value. Recovering while the window stays
/// open is a later decision.
pub fn may_start(failed_in_epoch: Option<u64>, demand_epoch: u64) -> bool {
    failed_in_epoch != Some(demand_epoch)
}

/// What the keeper does on one turn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    /// Nothing changes.
    Nothing,
    /// Start a loop.
    Start,
    /// Stop the loop.
    Stop,
    /// A reader keeps the loop but nobody looks: end the preview's copies,
    /// so none is made and no picture from before can be taken later. The
    /// window asks for pictures again on its next pass.
    EndPreviewDemand,
}

/// The keeper's decision. `running` is "a loop exists and its status says it
/// runs". Not running, wanted and allowed to start: `Start`; running and
/// not wanted: `Stop`; running, wanted and not shown: `EndPreviewDemand`;
/// otherwise `Nothing`.
pub fn step(wanted: bool, shown: bool, running: bool, may_start: bool) -> Step {
    match (running, wanted) {
        (false, true) if may_start => Step::Start,
        (true, false) => Step::Stop,
        (true, true) if !shown => Step::EndPreviewDemand,
        _ => Step::Nothing,
    }
}

impl Keeper {
    /// Spawns the keeper thread, which starts a loop from `source` with
    /// `settings` once the window counts as shown. Fails with stage
    /// `Output`, `Fatal`, when the thread cannot be spawned.
    pub fn spawn(
        source: Box<dyn LoopSource>,
        settings: pipeline::Settings,
    ) -> Result<Keeper, StageError> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::new(settings)),
            changed: Condvar::new(),
            signals_panic_logged: AtomicBool::new(false),
        });
        let thread = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("garim-keeper".to_owned())
            .spawn(move || run(&thread, source))
            .map_err(|_| KEEPER_FATAL)?;
        Ok(Keeper { shared })
    }

    /// A full pass of the window's user interface happened at `now`: the
    /// window is being painted, and counts as shown for [`PASS_LEASE`].
    pub fn shown(&self, now: Instant) {
        let mut state = self.shared.lock();
        let was_shown = window_shown(state.last_pass, now);
        state.last_pass = Some(now);
        if !was_shown {
            self.shared.poke(state);
        }
    }

    /// The window knows it is not visible: ends its demand at once, without
    /// waiting for the lease. A [`Keeper::shown`] before the keeper's next
    /// turn coalesces with it: a running loop keeps running and its camera
    /// stays open, while a failed start is still re-armed.
    pub fn not_shown(&self) {
        let mut state = self.shared.lock();
        state.last_pass = None;
        state.demand_epoch = state.demand_epoch.wrapping_add(1);
        self.shared.poke(state);
    }

    /// New settings for the running loop and for loops started later.
    pub fn set_settings(&self, settings: pipeline::Settings) {
        let mut state = self.shared.lock();
        state.settings = settings;
        state.settings_dirty = true;
        self.shared.poke(state);
    }

    /// What the window needs for one pass. Never waits behind a start, a
    /// stop or a join: the status and the signals are read after the lock
    /// is released.
    pub fn view(&self) -> LoopView {
        let state = self.shared.lock();
        let (phase, generation) = (state.phase, state.generation);
        let (handle, signals) = (state.status.clone(), state.signals.clone());
        let (last_published, start_error) = (state.last_published, state.start_error);
        drop(state);
        let status = handle.as_ref().map(StatusHandle::status);
        let readers = signals.as_ref().map_or(ReaderCount::Unknown, |signals| {
            self.shared
                .ask(|| signals.readers())
                .unwrap_or(ReaderCount::Unknown)
        });
        let session = signals.as_ref().map_or(SessionState::Unknown, |signals| {
            self.shared
                .ask(|| signals.session())
                .unwrap_or(SessionState::Unknown)
        });
        LoopView {
            phase,
            generation,
            status,
            readers,
            session,
            published: status
                .and_then(|status| status.published)
                .or(last_published),
            start_error,
        }
    }

    /// The preview reader of the current loop with that loop's generation;
    /// `Some` once per loop, `None` with no loop or once taken. The reader
    /// copies nothing until the window calls `want(true)`.
    pub fn take_preview(&self) -> Option<(u64, PreviewReader)> {
        let mut state = self.shared.lock();
        let generation = state.generation;
        state.reader.take().map(|reader| (generation, reader))
    }

    /// Blocks until `until` holds for a view, and returns that view; `None`
    /// after `looks` looks with `until` still false. Each look waits for a
    /// change of the keeper's state, or [`TICK`] at most, since a view's
    /// status is read from the loop and its changes wake nobody (also while
    /// the keeper thread is inside a stop and takes no turns). For tests.
    #[doc(hidden)]
    pub fn wait_for_view(
        &self,
        mut until: impl FnMut(&LoopView) -> bool,
        looks: u64,
    ) -> Option<LoopView> {
        for _ in 0..looks {
            let seen = self.shared.lock().changes;
            let view = self.view();
            if until(&view) {
                return Some(view);
            }
            let (state, _) = self
                .shared
                .changed
                .wait_timeout_while(self.shared.lock(), TICK, |state| state.changes == seen)
                .unwrap_or_else(PoisonError::into_inner);
            drop(state);
        }
        None
    }

    /// Waits until the keeper thread finished a turn that began after this
    /// call, at most `guard`; `false` when the guard ran out. For tests,
    /// which have no other way to know that the keeper has looked.
    #[doc(hidden)]
    pub fn wait_for_turn(&self, guard: Duration) -> bool {
        let mut state = self.shared.lock();
        let until = state.turns.wrapping_add(2);
        state.poked = true;
        self.shared.changed.notify_all();
        let (state, wait) = self
            .shared
            .changed
            .wait_timeout_while(state, guard, |state| state.turns < until)
            .unwrap_or_else(PoisonError::into_inner);
        drop(state);
        !wait.timed_out()
    }
}

/// Sets the quit flag and wakes the keeper thread; does not join it. The
/// thread stops the loop if it can and ends. A loop stuck mid-frame keeps
/// the thread, never the caller: the process may end with it, and the
/// driver's own "not running" picture covers that (ADR-0012 rule 1).
impl Drop for Keeper {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.quit = true;
        self.shared.poke(state);
    }
}

impl std::fmt::Debug for Keeper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keeper").finish_non_exhaustive()
    }
}

impl State {
    fn new(settings: pipeline::Settings) -> State {
        State {
            phase: Phase::Idle,
            generation: 0,
            status: None,
            reader: None,
            stopper: None,
            signals: None,
            last_pass: None,
            demand_epoch: 0,
            failed_in_epoch: None,
            settings,
            settings_dirty: false,
            last_published: None,
            start_error: None,
            quit: false,
            poked: false,
            turns: 0,
            changes: 0,
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Marks the state for a look now, releases the lock, wakes the thread.
    fn poke(&self, mut state: MutexGuard<'_, State>) {
        state.poked = true;
        self.announce(state);
    }

    /// Runs a call of the loop's signals, turning a panic into `None` and
    /// logging the first one of each loop. The payload is not logged.
    fn ask<T>(&self, call: impl FnOnce() -> T) -> Option<T> {
        let answer = catch_unwind(AssertUnwindSafe(call)).ok();
        if answer.is_none() && !self.signals_panic_logged.swap(true, Ordering::Relaxed) {
            tracing::error!("the loop's signals panicked");
        }
        answer
    }

    /// Counts a change, releases the lock, and wakes whoever waits.
    fn announce(&self, mut state: MutexGuard<'_, State>) {
        state.changes = state.changes.wrapping_add(1);
        drop(state);
        self.changed.notify_all();
    }
}

/// The loop the keeper thread owns, with its thread's own handles.
struct Current {
    // Fields drop in declaration order and `Pipeline`'s drop joins: if this
    // thread ever unwinds, the camera must close before the join.
    camera: Box<dyn Send>,
    pipeline: Pipeline,
    handle: StatusHandle,
    stopper: Option<PreviewStop>,
    signals: Arc<dyn LoopSignals>,
}

/// What one turn read under the lock.
struct Look {
    shown: bool,
    demand_epoch: u64,
    failed_in_epoch: Option<u64>,
    quit: bool,
}

/// The keeper thread.
fn run(shared: &Shared, mut source: Box<dyn LoopSource>) {
    let mut current: Option<Current> = None;
    let mut was_shown = false;
    loop {
        let look = look(shared, &mut was_shown);
        if look.quit {
            if let Some(running) = current.take() {
                stop(shared, running);
            }
            return;
        }
        turn(shared, source.as_mut(), &mut current, &look);
        let mut state = shared.lock();
        state.turns = state.turns.wrapping_add(1);
        shared.announce(state);
        let (mut state, _) = shared
            .changed
            .wait_timeout_while(shared.lock(), TICK, |state| !state.poked && !state.quit)
            .unwrap_or_else(PoisonError::into_inner);
        state.poked = false;
    }
}

/// Copies what the turn needs, and counts the end of a demand.
fn look(shared: &Shared, was_shown: &mut bool) -> Look {
    let now = Instant::now();
    let mut state = shared.lock();
    state.poked = false;
    let shown = window_shown(state.last_pass, now);
    if *was_shown && !shown {
        state.demand_epoch = state.demand_epoch.wrapping_add(1);
    }
    *was_shown = shown;
    Look {
        shown,
        demand_epoch: state.demand_epoch,
        failed_in_epoch: state.failed_in_epoch,
        quit: state.quit,
    }
}

fn turn(shared: &Shared, source: &mut dyn LoopSource, current: &mut Option<Current>, look: &Look) {
    let mut failed_in_epoch = look.failed_in_epoch;
    let mut kept = false;
    if let Some(running) = current.take() {
        let status = running.handle.status();
        remember_published(shared, &status);
        if status.running {
            kept = keeps_loop(shared, running.signals.as_ref());
            *current = Some(running);
        } else {
            tracing::warn!("the frame loop ended by itself");
            stop(shared, running);
            failed(shared, died_because(&status), look.demand_epoch);
            failed_in_epoch = Some(look.demand_epoch);
        }
    }
    let allowed = may_start(failed_in_epoch, look.demand_epoch);
    let wanted = loop_wanted(look.shown, kept);
    let step = step(wanted, look.shown, current.is_some(), allowed);
    match step {
        Step::Start => *current = start(shared, source, look.demand_epoch),
        Step::Stop => {
            if let Some(running) = current.take() {
                stop(shared, running);
            }
        }
        Step::EndPreviewDemand => {
            if let Some(stopper) = current.as_ref().and_then(|c| c.stopper.as_ref()) {
                stopper.stop();
            }
        }
        Step::Nothing => {}
    }
    if let Some(running) = current.as_ref() {
        apply_pending_settings(shared, running);
    }
}

/// Hands `running` the newest settings if they changed since a loop last
/// got them: taken and marked clean in one critical section, applied after
/// it. Only the keeper thread applies settings, and always the newest, so
/// an older value can never follow a newer one; a change made during
/// `LoopSource::start` reaches the loop at the end of that same turn.
fn apply_pending_settings(shared: &Shared, running: &Current) {
    let pending = {
        let mut state = shared.lock();
        let pending = state.settings_dirty.then_some(state.settings);
        state.settings_dirty = false;
        pending
    };
    if let Some(settings) = pending {
        running.pipeline.set_settings(settings);
    }
}

/// Starts a loop with the current settings and publishes it to the window
/// in one critical section; `None` after recording why it failed.
fn start(shared: &Shared, source: &mut dyn LoopSource, epoch: u64) -> Option<Current> {
    let settings = {
        let mut state = shared.lock();
        state.phase = Phase::Starting;
        state.start_error = None;
        state.settings_dirty = false;
        let settings = state.settings;
        shared.announce(state);
        settings
    };
    let started = match catch_unwind(AssertUnwindSafe(|| source.start(settings))) {
        Ok(Ok(started)) => started,
        Ok(Err(error)) => {
            tracing::warn!(?error, "the frame loop could not be started");
            failed(shared, error, epoch);
            return None;
        }
        Err(_) => {
            tracing::error!("starting the frame loop panicked");
            failed(shared, KEEPER_FATAL, epoch);
            return None;
        }
    };
    let Started {
        mut pipeline,
        signals,
        camera,
    } = started;
    shared.signals_panic_logged.store(false, Ordering::Relaxed);
    let reader = pipeline.take_preview();
    let stopper = reader.as_ref().map(PreviewReader::stopper);
    let handle = pipeline.status_handle();
    let mut state = shared.lock();
    state.generation = state.generation.wrapping_add(1);
    state.status = Some(handle.clone());
    state.signals = Some(Arc::clone(&signals));
    state.reader = reader;
    state.stopper = stopper.clone();
    state.phase = Phase::Running;
    shared.announce(state);
    Some(Current {
        camera,
        pipeline,
        handle,
        stopper,
        signals,
    })
}

/// Stops `running` on this thread. The window sees `Stopping` first; then
/// the preview's copies end, the camera is closed, and only then is the loop
/// joined, so the camera goes off without waiting for the loop's threads.
/// The status stays readable while the join runs; then `Idle`.
fn stop(shared: &Shared, running: Current) {
    let Current {
        camera,
        pipeline,
        handle,
        stopper,
        signals,
    } = running;
    let (reader, kept_stopper, kept_signals) = {
        let mut state = shared.lock();
        state.phase = Phase::Stopping;
        let taken = (
            state.reader.take(),
            state.stopper.take(),
            state.signals.take(),
        );
        shared.announce(state);
        taken
    };
    if let Some(stopper) = &stopper {
        stopper.stop();
    }
    close_camera(camera);
    drop((reader, kept_stopper, kept_signals, stopper, signals));
    pipeline.stop();
    let last = handle.status();
    let kept_handle = {
        let mut state = shared.lock();
        if last.published.is_some() {
            state.last_published = last.published;
        }
        state.phase = Phase::Idle;
        let taken = state.status.take();
        shared.announce(state);
        taken
    };
    drop((kept_handle, handle));
}

/// Drops the camera, which closes it; a panic in that drop is logged (no
/// payload) and the stop goes on.
fn close_camera(camera: Box<dyn Send>) {
    if catch_unwind(AssertUnwindSafe(move || drop(camera))).is_err() {
        tracing::error!("closing the camera panicked");
    }
}

/// Records a failed start, or a loop that ended by itself, in `epoch`.
fn failed(shared: &Shared, error: StageError, epoch: u64) {
    let mut state = shared.lock();
    state.phase = Phase::Idle;
    state.start_error = Some(error);
    state.failed_in_epoch = Some(epoch);
    shared.announce(state);
}

/// Keeps what a reader last took, so a loop's `None` never erases it.
fn remember_published(shared: &Shared, status: &Status) {
    if status.published.is_some() {
        shared.lock().last_published = status.published;
    }
}

/// Asks the signals whether a reader keeps the loop; a panic counts as no
/// and is logged once. It is not a start error: the loop itself runs.
fn keeps_loop(shared: &Shared, signals: &dyn LoopSignals) -> bool {
    shared.ask(|| signals.keeps_loop()).unwrap_or(false)
}

/// Why a loop that ended by itself ended: its output error, else its
/// detector's, else a fatal output error.
fn died_because(status: &Status) -> StageError {
    match (status.output, status.inference) {
        (Some(error), _) | (None, InferenceState::Failed(error)) => error,
        _ => KEEPER_FATAL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Instant {
        Instant::now()
    }

    #[test]
    fn the_window_counts_as_shown_only_within_the_lease() {
        let pass = base();
        assert!(window_shown(Some(pass), pass));
        assert!(window_shown(Some(pass), pass + PASS_LEASE));
        assert!(!window_shown(
            Some(pass),
            pass + PASS_LEASE + Duration::from_nanos(1)
        ));
        assert!(!window_shown(None, pass));
        let later = pass + Duration::from_secs(5);
        assert!(window_shown(Some(later), pass), "a now before the pass");
    }

    #[test]
    fn the_camera_runs_only_while_shown_or_kept_by_a_reader() {
        for (shown, kept, wanted) in [
            (false, false, false),
            (false, true, true),
            (true, false, true),
            (true, true, true),
        ] {
            assert_eq!(loop_wanted(shown, kept), wanted, "{shown} {kept}");
        }
    }

    #[test]
    fn the_camera_stops_when_no_pass_renews_the_lease() {
        let pass = base();
        let shown = window_shown(Some(pass), pass + PASS_LEASE + TICK);
        assert!(!shown);
        let wanted = loop_wanted(shown, false);
        assert_eq!(step(wanted, shown, true, true), Step::Stop);
    }

    #[test]
    fn a_reader_keeps_the_loop_but_ends_the_preview_demand() {
        let wanted = loop_wanted(false, true);
        assert_eq!(step(wanted, false, true, true), Step::EndPreviewDemand);
    }

    #[test]
    fn a_failed_start_is_not_tried_again_until_the_demand_returns() {
        assert!(!may_start(Some(3), 3));
        assert!(may_start(Some(3), 4));
        assert!(may_start(None, 3));
        assert_eq!(
            step(true, true, false, may_start(Some(3), 3)),
            Step::Nothing
        );
        assert_eq!(step(true, true, false, may_start(Some(3), 4)), Step::Start);
    }

    #[test]
    fn step_is_total() {
        use Step::*;
        // wanted, shown, running, may_start -> step
        let table = [
            (false, false, false, false, Nothing),
            (false, false, false, true, Nothing),
            (false, false, true, false, Stop),
            (false, false, true, true, Stop),
            (false, true, false, false, Nothing),
            (false, true, false, true, Nothing),
            (false, true, true, false, Stop),
            (false, true, true, true, Stop),
            (true, false, false, false, Nothing),
            (true, false, false, true, Start),
            (true, false, true, false, EndPreviewDemand),
            (true, false, true, true, EndPreviewDemand),
            (true, true, false, false, Nothing),
            (true, true, false, true, Start),
            (true, true, true, false, Nothing),
            (true, true, true, true, Nothing),
        ];
        for (wanted, shown, running, may, expected) in table {
            assert_eq!(
                step(wanted, shown, running, may),
                expected,
                "wanted {wanted}, shown {shown}, running {running}, may start {may}"
            );
        }
    }

    #[test]
    fn the_keeper_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<Keeper>();
    }
}
