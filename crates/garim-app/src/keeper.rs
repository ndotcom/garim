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
//! policy (never the raw picture outside the cover policy's two allowed
//! cases). Between the camera closing and the loop's stop being requested
//! ([`Pipeline::stop`]) the loop may send neutral frames (a capture
//! error's pair, or the output's watchdog); nothing is sent after the stop
//! returns, since it joins the output thread. The driver then replaces the
//! last frame within its freshness limit; on Windows a host that stops in
//! order says "stopping" first (ADR-0011, ADR-0021, ADR-0022). Settings set
//! while a loop is being stopped, or in the turn that decides the stop, go
//! to the next loop; the frames still inside the stopping loop (at most the
//! one in inference and the one in the mailbox) are composed under the
//! settings they were planned with.
//!
//! Retries: [`Keeper::retry`] and the source's [`RetryHandle`] count a
//! [`RetryCause`] and wake the keeper; they open nothing and make no
//! demand. A failed start is tried again when the window's demand ended
//! and returned, or when a cause that fits its error counted up since the
//! counts copied before that start (`may_start`, `rearms`); a loop that
//! ended by itself only for the user. A running loop that is wanted and
//! whose status shows a capture error standing (`Status::capture_standing`)
//! gets a retry that fits that error as one call of [`Started::reopen`]
//! (the user's fits any error, a permission answer a permission error, a
//! camera that arrived a "not found" only): the turn compares the counts copied in its look with those the loop last
//! saw a reopen at (or was started at), calls once with the cause it picks,
//! and remembers those counts. A device or permission event that meets a
//! healthy loop is kept, so an event that arrives before its error reaches
//! the status still reopens once when the error stands; a user's press that
//! meets a healthy loop is used up, so a press made as the camera recovers
//! cannot reopen it at some later error. A loop the turn stops gets no
//! reopen, and the keeper never stops a loop for a capture error.
//!
//! Invariants:
//! - the window's calls ([`Keeper::shown`], [`Keeper::not_shown`],
//!   [`Keeper::set_settings`], [`Keeper::retry`], [`Keeper::view`],
//!   [`Keeper::take_preview`] and dropping the keeper) never wait behind a
//!   start, a stop or a join: the state's one lock is held only to copy or
//!   move small values, never across [`LoopSource::start`],
//!   [`LoopSource::attach`], [`LoopSource::access`], [`Pipeline::stop`], [`Pipeline::set_settings`],
//!   a status read, a [`LoopSignals`] call, the call of [`Started::reopen`],
//!   the call of [`Started::reopening`], [`PreviewStop::stop`], or the drop
//!   of a reader or of the signals;
//! - a start that failed is not tried again until the window's demand ended
//!   and returned, or a retry that fits it was made (`may_start`); the
//!   keeper never retries by itself;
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

use garim_capture::Access;
use garim_core::{CaptureErrorKind, PolicyOutput, Recovery, Stage, StageError};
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
    /// reported as stage `Output`, `Fatal`. An error of stage `Detect` is
    /// returned only before any camera is opened: the window says "the
    /// camera was not turned on" from it.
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

    /// Hands the source the handle its callbacks (the system's answer to a
    /// camera-access question, a camera that arrived) wake the keeper with.
    /// Called once, on the keeper's thread, before the first start; a panic
    /// is caught and logged. The default does nothing.
    ///
    /// Contract, so that a failed start cannot by itself cause the event
    /// that re-arms it:
    /// - `retry(Permission)` only when the system's answer changed (a
    ///   question that was pending got its answer); never for the answer to
    ///   a request made while the answer was already decided, and never
    ///   from inside [`LoopSource::start`] for a state `start` itself
    ///   reports;
    /// - `retry(Device)` for a camera the source's camera system reports as
    ///   arrived; a system may also report one that was already present, at
    ///   most once per camera for as long as the source listens (from
    ///   `attach`), and never because of a call of `start`.
    ///
    /// The worst case of a source that keeps it: its device events re-arm
    /// a failed "not found" or "no camera" start at most once per camera
    /// present when it began listening, besides once per arrival (a camera
    /// that leaves and returns is two); the same reported camera also
    /// becomes one reopen of a running loop standing on "not found" or "no
    /// camera". A device event re-arms only a start that failed "not found"
    /// or "no camera", never one that failed for another reason. Repeating
    /// `retry(Device)` for the same camera breaks the contract.
    ///
    /// The worst case of a source that breaks it: no camera opens (a device
    /// event re-arms only a start that failed "not found" or "no camera", a
    /// permission answer only one that failed for permission, "not found"
    /// or "no camera": starts that opened none), but the starts run
    /// back to back, as fast as one start runs, not at the keeper's tick;
    /// each costs a detector build, an access question, a device listing
    /// and one warning line in the log. And while a capture error stands on
    /// a wanted loop, each retry that fits it becomes one call of
    /// [`Started::reopen`]: a source that repeats `retry(Device)` while a
    /// loop stands on "not found" (or `retry(Permission)` while one stands
    /// on a permission error) gets a reopen per turn, so the reopen side
    /// must take repeated calls as one request in flight.
    fn attach(&mut self, _retry: RetryHandle) {}

    /// What the source knows of camera access as its last start left it;
    /// `None` before any start asked, and from a source that cannot tell
    /// (the default). The keeper calls it on its own thread each time
    /// [`LoopSource::start`] returns, `Ok`, `Err` or by a panic, with no
    /// lock held, and copies the answer into [`LoopView::access`]; a panic
    /// is caught and logged, and the view then gets `None`, as from a
    /// source that cannot tell, so a permission error reads as refused.
    ///
    /// Contract: it never asks the user, never blocks, and is cheap: it
    /// reads what the last start learned.
    fn access(&self) -> Option<Access> {
        None
    }
}

/// Why a failed start, or a running camera standing on a capture error, may
/// now work.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RetryCause {
    /// The system's answer to the camera-access question changed.
    Permission,
    /// A camera arrived.
    Device,
    /// The user asked to try again.
    User,
}

/// Wakes the keeper for a retry from a callback of the source's (see
/// [`LoopSource::attach`] for when each cause may be used). It holds the
/// keeper's shared state, not the keeper: a retry after the keeper was
/// dropped counts and wakes nobody, and does nothing else.
#[derive(Clone)]
pub struct RetryHandle {
    shared: Arc<Shared>,
}

impl RetryHandle {
    /// As [`Keeper::retry`].
    pub fn retry(&self, cause: RetryCause) {
        self.shared.retry(cause);
    }
}

impl std::fmt::Debug for RetryHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetryHandle").finish_non_exhaustive()
    }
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
    /// Asks the capture side to reopen the camera inside the running loop,
    /// for a retry that reaches the loop while its status shows a capture
    /// error standing (`Status::capture_standing`). Called on the keeper's
    /// thread, with the keeper's lock released, while the camera is open;
    /// dropped after the camera is closed.
    ///
    /// Contract: it only queues the request with something that cannot
    /// wait (an atomic, a `try_send`, a send on an unbounded channel) and
    /// returns; it looks nothing up and opens nothing. It may be called
    /// again, once per turn, while an earlier request is still in flight
    /// (see [`LoopSource::attach`]'s worst case): the reopen side takes
    /// repeated calls as that one request. The keeper's turns
    /// wait for it, so a call that blocks stalls every start and stop. A
    /// panic is caught and logged once per loop. `None` from a source that
    /// cannot reopen: a retry then does not reach the running loop.
    pub reopen: Option<Box<dyn FnMut(RetryCause) + Send>>,
    /// Whether a reopen asked through [`Started::reopen`] is still
    /// unanswered: true from the request until the stream answers (a frame
    /// handed over, an error), and withdrawn at once when the request was
    /// unneeded; true without a bound while a reopen is queued or running
    /// (a start on a camera another program holds takes as long as the
    /// system takes); false within the source's warm-up bound once a
    /// session has begun; false once the camera is closed.
    ///
    /// Contract: it never blocks (it reads values the source keeps), and it
    /// may be called from the window's thread as well as the keeper's, with
    /// the keeper's lock released. It is cheap to drop: the window's thread
    /// may drop the last reference. A panic reads as false and is logged
    /// once per loop. `None` exactly when `reopen` is `None`; a source that
    /// gives a reopen and no `reopening` reads as false, and one given
    /// without a reopen is ignored. Read by [`Keeper::view`] into
    /// [`LoopView::reopening`].
    pub reopening: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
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
    pub start_error: Option<StartError>,
    /// The running loop can be asked to reopen its camera (its source gave
    /// [`Started::reopen`]); false with no loop and from the moment a loop
    /// is stopping. A retry button on a standing capture error relies on
    /// the source's side of it: a source that gives a reopen must not leave
    /// a capture error standing while it delivers frames, or a retry on that
    /// state would do nothing.
    pub can_reopen: bool,
    /// A reopen the keeper asked for is still unanswered
    /// ([`Started::reopening`], read now); false with no loop and from the
    /// moment a loop is stopping.
    pub reopening: bool,
    /// What the source said about camera access when its last start
    /// returned ([`LoopSource::access`]), written in the same critical
    /// section as that start's outcome, so no view pairs a start's outcome
    /// with another start's access. `None` before any start, from a source
    /// that cannot tell, and after a start whose read panicked (the safe
    /// side: a permission error then reads as refused, never as asking).
    /// It is not read between starts (the system's answer raises a retry,
    /// whose start reads it again), and a stop or a loop that ended by
    /// itself keeps it.
    pub access: Option<Access>,
}

/// Why no loop runs after the last try: a start that failed, or a loop
/// that ended by itself. Copied from the keeper's one record of it in the
/// same critical section that writes that record, so the error and the
/// flag never disagree.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StartError {
    /// The error the start returned, or the one the loop ended with.
    pub error: StageError,
    /// A loop that ended by itself, so its camera had been opened; `false`
    /// for a start that failed, which may have opened no camera at all.
    pub ended_by_itself: bool,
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
    /// The same for the current loop's `reopen`.
    reopen_panic_logged: AtomicBool,
    /// The same for the current loop's `reopening`.
    reopening_panic_logged: AtomicBool,
}

/// A loop's [`Started::reopening`].
type Reopening = Arc<dyn Fn() -> bool + Send + Sync>;

struct State {
    phase: Phase,
    generation: u64,
    /// Of the current or the stopping loop.
    status: Option<StatusHandle>,
    /// Until the window takes it.
    reader: Option<PreviewReader>,
    stopper: Option<PreviewStop>,
    signals: Option<Arc<dyn LoopSignals>>,
    /// Of the running loop; both taken when it begins to stop.
    reopening: Option<Reopening>,
    can_reopen: bool,
    /// Set by `shown`; cleared by `not_shown`.
    last_pass: Option<Instant>,
    /// One more whenever the window stops counting as shown.
    demand_epoch: u64,
    failed: Option<Failed>,
    retries: Retries,
    settings: pipeline::Settings,
    settings_dirty: bool,
    last_published: Option<PolicyOutput>,
    start_error: Option<StartError>,
    /// Written only inside `failed` and `publish`, in the critical section
    /// that publishes a start's outcome, so a view never pairs one start's
    /// outcome with another's access. Kept that way by this rule rather than
    /// by a test: no test can observe a split between two adjacent critical
    /// sections.
    access: Option<Access>,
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

/// How many retries of each cause were made since the keeper began. The
/// counts only grow.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Retries {
    pub(crate) permission: u64,
    pub(crate) device: u64,
    pub(crate) user: u64,
}

impl Retries {
    pub(crate) fn count(self, cause: RetryCause) -> u64 {
        match cause {
            RetryCause::Permission => self.permission,
            RetryCause::Device => self.device,
            RetryCause::User => self.user,
        }
    }

    fn add(&mut self, cause: RetryCause) {
        let count = match cause {
            RetryCause::Permission => &mut self.permission,
            RetryCause::Device => &mut self.device,
            RetryCause::User => &mut self.user,
        };
        *count = count.saturating_add(1);
    }

    /// Whether `cause` counted up since `earlier`.
    fn grew_since(self, earlier: Retries, cause: RetryCause) -> bool {
        self.count(cause) > earlier.count(cause)
    }
}

/// A start that failed, or a loop that ended by itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Failed {
    /// The demand epoch it happened in.
    pub(crate) epoch: u64,
    /// The counts a retry must exceed: for a start, those copied before
    /// [`LoopSource::start`] was called (a retry made during the start is
    /// not lost); for a loop that ended, those of the turn that saw it end
    /// (a retry made while it ran does not restart it).
    pub(crate) retries: Retries,
    pub(crate) error: StageError,
    /// A loop that ended by itself rather than a start that failed.
    pub(crate) ended_by_itself: bool,
}

/// Whether a start may be tried: nothing failed; or the demand's epoch
/// changed since it failed (the window was not shown, then shown again);
/// or a cause that re-arms that failure (`rearms`) counted up since the
/// counts kept in it. A loop that ended by itself is re-armed by the user
/// only, whatever its error: it opened the camera, so a device or
/// permission event says nothing about why it ended. The keeper never
/// retries by itself for any `Recovery` value, and is asked only while a
/// loop is wanted: a retry never makes a demand.
pub(crate) fn may_start(failed: Option<&Failed>, epoch: u64, retries: Retries) -> bool {
    let Some(failed) = failed else {
        return true;
    };
    if failed.epoch != epoch {
        return true;
    }
    let grew = |cause| retries.grew_since(failed.retries, cause);
    if failed.ended_by_itself {
        return grew(RetryCause::User);
    }
    [RetryCause::Permission, RetryCause::Device, RetryCause::User]
        .into_iter()
        .any(|cause| grew(cause) && rearms(&failed.error, cause))
}

/// Whether `cause` re-arms a start that failed with `error`. The user
/// re-arms every failure; a permission answer re-arms a permission error
/// and a "not found" or "no camera" (a system that hides cameras until
/// access is granted answers "no camera" first); a camera that arrived
/// re-arms a "not found" or "no camera" only. Nothing else re-arms: a busy
/// camera, a model that cannot be built and an output that failed are not
/// changed by either event.
pub(crate) fn rearms(error: &StageError, cause: RetryCause) -> bool {
    let by_event = match error.stage {
        Stage::Capture(kind) => match kind {
            CaptureErrorKind::Permission => cause == RetryCause::Permission,
            CaptureErrorKind::NoCamera | CaptureErrorKind::NotFound => true,
            CaptureErrorKind::Busy
            | CaptureErrorKind::FormatNotOffered
            | CaptureErrorKind::Timeout
            | CaptureErrorKind::Other => false,
        },
        Stage::Detect
        | Stage::Track
        | Stage::Segment
        | Stage::Pose
        | Stage::Render
        | Stage::Output => false,
    };
    cause == RetryCause::User || by_event
}

/// The cause a retry reaches a loop standing on a capture error of `kind`
/// with, if one counted up since `seen`: `User` fits any kind, `Permission`
/// only a permission error, `Device` only a "not found" or "no camera" (as
/// for a failed start, `rearms`: a camera that arrived says nothing about a
/// busy one, and reopening on it at every event could make the camera's
/// light blink).
/// When several fit, `User` first (the capture side acts on the user's
/// request where it ignores an event).
fn reopen_cause(kind: CaptureErrorKind, seen: Retries, now: Retries) -> Option<RetryCause> {
    let fits = |cause| match cause {
        RetryCause::User => true,
        RetryCause::Permission => kind == CaptureErrorKind::Permission,
        // `NoCamera` is a failed start's kind (only `Source::start` makes
        // it); it stands here beside `NotFound` so that the two rules do not
        // part if a running loop ever gets it. With no loop there is nothing
        // to reopen: a device event then re-arms the start through `rearms`.
        RetryCause::Device => matches!(
            kind,
            CaptureErrorKind::NotFound | CaptureErrorKind::NoCamera
        ),
    };
    [RetryCause::User, RetryCause::Permission, RetryCause::Device]
        .into_iter()
        .find(|&cause| fits(cause) && now.grew_since(seen, cause))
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
            reopen_panic_logged: AtomicBool::new(false),
            reopening_panic_logged: AtomicBool::new(false),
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

    /// Something happened that may let a failed start, or a camera standing
    /// on a capture error, work now: counts one `cause` and wakes the
    /// keeper. Callable from any thread; never waits behind a start, a stop
    /// or a join (a short lock, as [`Keeper::not_shown`]). Opens nothing by
    /// itself and makes no demand: with the window hidden and no reader
    /// keeping a loop, nothing starts. Which cause re-arms which failure is
    /// `may_start`'s; how a running loop gets it, the module doc's.
    pub fn retry(&self, cause: RetryCause) {
        self.shared.retry(cause);
    }

    /// New settings for the running loop and for loops started later.
    pub fn set_settings(&self, settings: pipeline::Settings) {
        let mut state = self.shared.lock();
        state.settings = settings;
        state.settings_dirty = true;
        self.shared.poke(state);
    }

    /// What the window needs for one pass. Never waits behind a start, a
    /// stop or a join: the status, the signals and the loop's `reopening`
    /// are read after the lock is released.
    pub fn view(&self) -> LoopView {
        let state = self.shared.lock();
        let (phase, generation) = (state.phase, state.generation);
        let (handle, signals) = (state.status.clone(), state.signals.clone());
        let (last_published, start_error) = (state.last_published, state.start_error);
        let (can_reopen, reopening) = (state.can_reopen, state.reopening.clone());
        let access = state.access;
        drop(state);
        let reopening = reopening.is_some_and(|reopening| self.shared.ask_reopening(&reopening));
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
            can_reopen,
            reopening,
            access,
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
            reopening: None,
            can_reopen: false,
            last_pass: None,
            demand_epoch: 0,
            failed: None,
            retries: Retries::default(),
            settings,
            settings_dirty: false,
            last_published: None,
            start_error: None,
            access: None,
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

    /// Counts one `cause` and wakes the keeper thread.
    fn retry(&self, cause: RetryCause) {
        let mut state = self.lock();
        state.retries.add(cause);
        self.poke(state);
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

    /// Calls a loop's `reopening` with the lock released; a panic reads as
    /// false and the first one of each loop is logged, without its payload.
    fn ask_reopening(&self, reopening: &Reopening) -> bool {
        let answer = catch_unwind(AssertUnwindSafe(|| reopening())).ok();
        if answer.is_none() && !self.reopening_panic_logged.swap(true, Ordering::Relaxed) {
            tracing::error!("asking whether the camera is reopening panicked");
        }
        answer.unwrap_or(false)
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
    reopen: Option<Box<dyn FnMut(RetryCause) + Send>>,
    pipeline: Pipeline,
    handle: StatusHandle,
    stopper: Option<PreviewStop>,
    signals: Arc<dyn LoopSignals>,
    /// The counts a retry must exceed to reach this loop as a reopen: those
    /// copied for its start, then those of the turn that last called
    /// `reopen`; the user's count also that of each turn that found the
    /// loop wanted and healthy. So a device or permission event that meets
    /// a healthy loop is kept (an event that arrives before its error still
    /// reopens once), and a user's press that meets one is used up.
    reopen_seen: Retries,
}

/// What one turn read under the lock.
struct Look {
    shown: bool,
    demand_epoch: u64,
    failed: Option<Failed>,
    retries: Retries,
    quit: bool,
}

/// The keeper thread.
fn run(shared: &Arc<Shared>, mut source: Box<dyn LoopSource>) {
    let handle = RetryHandle {
        shared: Arc::clone(shared),
    };
    if catch_unwind(AssertUnwindSafe(|| source.attach(handle))).is_err() {
        tracing::error!("attaching the loop's source panicked");
    }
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
        failed: state.failed,
        retries: state.retries,
        quit: state.quit,
    }
}

fn turn(shared: &Shared, source: &mut dyn LoopSource, current: &mut Option<Current>, look: &Look) {
    let (kept, failed) = look_at_running(shared, current, look);
    let allowed = may_start(failed.as_ref(), look.demand_epoch, look.retries);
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

/// Reads the running loop's status: a loop that ended by itself is stopped
/// and recorded as failed with the counts of this turn's look; a loop that
/// runs is asked whether a reader keeps it, and gets a retry as a reopen
/// if it is wanted on this turn. Returns whether a reader keeps it, and
/// what failed as this turn knows it.
fn look_at_running(
    shared: &Shared,
    current: &mut Option<Current>,
    look: &Look,
) -> (bool, Option<Failed>) {
    let Some(mut running) = current.take() else {
        return (false, look.failed);
    };
    let status = running.handle.status();
    remember_published(shared, &status);
    if !status.running {
        tracing::warn!("the frame loop ended by itself");
        stop(shared, running);
        let error = died_because(&status);
        // No start returned, so the access the last one read stands.
        let failed = failed(shared, error, look.demand_epoch, true, look.retries, None);
        return (false, Some(failed));
    }
    let kept = keeps_loop(shared, running.signals.as_ref());
    // A loop that is not wanted is stopped by this same turn: no reopen.
    if loop_wanted(look.shown, kept) {
        match status.capture_standing {
            Some(kind) => forward_retry(shared, &mut running, kind, look.retries),
            // A healthy loop uses up the user's press; events are kept.
            None => running.reopen_seen.user = look.retries.user,
        }
    }
    *current = Some(running);
    (kept, look.failed)
}

/// Calls the loop's `reopen` once, with the lock released, when a retry
/// that fits a standing capture error of `kind` counted up since the loop
/// last saw one. A panic is logged once per loop (no payload); the keeper
/// goes on. The keeper never stops a loop for a capture error.
fn forward_retry(shared: &Shared, running: &mut Current, kind: CaptureErrorKind, retries: Retries) {
    let Some(reopen) = running.reopen.as_mut() else {
        return;
    };
    let Some(cause) = reopen_cause(kind, running.reopen_seen, retries) else {
        return;
    };
    running.reopen_seen = retries;
    let called = catch_unwind(AssertUnwindSafe(|| reopen(cause)));
    if called.is_err() && !shared.reopen_panic_logged.swap(true, Ordering::Relaxed) {
        tracing::error!("asking the camera to reopen panicked");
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
/// in one critical section; `None` after recording why it failed. The
/// retry counts are copied in the same critical section as the settings,
/// before the source is called, so a retry made during the start re-arms
/// it once it failed.
fn start(shared: &Shared, source: &mut dyn LoopSource, epoch: u64) -> Option<Current> {
    let (settings, retries) = {
        let mut state = shared.lock();
        state.phase = Phase::Starting;
        state.start_error = None;
        state.settings_dirty = false;
        let copied = (state.settings, state.retries);
        shared.announce(state);
        copied
    };
    let outcome = catch_unwind(AssertUnwindSafe(|| source.start(settings)));
    // Read once the start has returned, never before: a source stores
    // "pending" while it asks, so an earlier read would say the system is
    // asking on every start.
    let access = read_access(source);
    let started = match outcome {
        Ok(Ok(started)) => started,
        Ok(Err(error)) => {
            tracing::warn!(?error, "the frame loop could not be started");
            failed(shared, error, epoch, false, retries, Some(access));
            return None;
        }
        Err(_) => {
            tracing::error!("starting the frame loop panicked");
            failed(shared, KEEPER_FATAL, epoch, false, retries, Some(access));
            return None;
        }
    };
    Some(publish(shared, started, retries, access))
}

/// What the source says of camera access, with no lock held. A read that
/// panics (logged, without its payload) reads as `None`, "cannot tell",
/// never as the value from before: a stale `Pending` would say "it starts
/// as soon as you allow" over what may be a refusal.
fn read_access(source: &dyn LoopSource) -> Option<Access> {
    let read = catch_unwind(AssertUnwindSafe(|| source.access()));
    read.unwrap_or_else(|_| {
        tracing::error!("reading the camera access panicked");
        None
    })
}

/// Hands a started loop's reader, status and signals to the window in one
/// critical section, with the access its start read, and keeps the rest on
/// the keeper's thread.
fn publish(shared: &Shared, started: Started, retries: Retries, access: Option<Access>) -> Current {
    let Started {
        mut pipeline,
        signals,
        camera,
        reopen,
        reopening,
    } = started;
    shared.signals_panic_logged.store(false, Ordering::Relaxed);
    shared.reopen_panic_logged.store(false, Ordering::Relaxed);
    shared
        .reopening_panic_logged
        .store(false, Ordering::Relaxed);
    let reader = pipeline.take_preview();
    let stopper = reader.as_ref().map(PreviewReader::stopper);
    let handle = pipeline.status_handle();
    let mut state = shared.lock();
    state.generation = state.generation.wrapping_add(1);
    state.status = Some(handle.clone());
    state.signals = Some(Arc::clone(&signals));
    state.reader = reader;
    state.stopper = stopper.clone();
    state.can_reopen = reopen.is_some();
    // Nothing can be unanswered where nothing could have asked.
    state.reopening = reopening.filter(|_| reopen.is_some());
    state.access = access;
    state.phase = Phase::Running;
    shared.announce(state);
    Current {
        camera,
        reopen,
        pipeline,
        handle,
        stopper,
        signals,
        reopen_seen: retries,
    }
}

/// Stops `running` on this thread. The window sees `Stopping` first; then
/// the preview's copies end, the camera is closed, and only then is the loop
/// joined, so the camera goes off without waiting for the loop's threads.
/// The status stays readable while the join runs; then `Idle`.
fn stop(shared: &Shared, running: Current) {
    let Current {
        camera,
        reopen,
        pipeline,
        handle,
        stopper,
        signals,
        reopen_seen: _,
    } = running;
    let (reader, kept_stopper, kept_signals, reopening) = {
        let mut state = shared.lock();
        state.phase = Phase::Stopping;
        state.can_reopen = false;
        let taken = (
            state.reader.take(),
            state.stopper.take(),
            state.signals.take(),
            state.reopening.take(),
        );
        shared.announce(state);
        taken
    };
    if let Some(stopper) = &stopper {
        stopper.stop();
    }
    close_camera(camera);
    drop((reader, kept_stopper, kept_signals, stopper, signals));
    drop((reopening, reopen));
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

/// Records a failed start, or a loop that ended by itself, in `epoch` with
/// the retry counts a retry must exceed to re-arm it, and with `access` in
/// the same critical section (`Some`: the access the failed start read;
/// `None`: keep the state's); returns the record.
fn failed(
    shared: &Shared,
    error: StageError,
    epoch: u64,
    ended_by_itself: bool,
    retries: Retries,
    access: Option<Option<Access>>,
) -> Failed {
    let failed = Failed {
        epoch,
        retries,
        error,
        ended_by_itself,
    };
    let mut state = shared.lock();
    state.phase = Phase::Idle;
    state.start_error = Some(StartError {
        error,
        ended_by_itself,
    });
    state.failed = Some(failed);
    if let Some(access) = access {
        state.access = access;
    }
    shared.announce(state);
    failed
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

    fn failed_in(epoch: u64, error: StageError, ended_by_itself: bool) -> Failed {
        Failed {
            epoch,
            retries: Retries::default(),
            error,
            ended_by_itself,
        }
    }

    fn one_more(cause: RetryCause) -> Retries {
        let mut retries = Retries::default();
        retries.add(cause);
        retries
    }

    #[test]
    fn a_failed_start_is_not_tried_again_until_the_demand_returns() {
        let none = Retries::default();
        let failed = failed_in(3, KEEPER_FATAL, false);
        assert!(!may_start(Some(&failed), 3, none));
        assert!(may_start(Some(&failed), 4, none));
        assert!(may_start(None, 3, none));
        assert_eq!(
            step(true, true, false, may_start(Some(&failed), 3, none)),
            Step::Nothing
        );
        assert_eq!(
            step(true, true, false, may_start(Some(&failed), 4, none)),
            Step::Start
        );
    }

    const CAUSES: [RetryCause; 3] = [RetryCause::Permission, RetryCause::Device, RetryCause::User];

    const KINDS: [CaptureErrorKind; 7] = [
        CaptureErrorKind::Permission,
        CaptureErrorKind::NoCamera,
        CaptureErrorKind::NotFound,
        CaptureErrorKind::Busy,
        CaptureErrorKind::FormatNotOffered,
        CaptureErrorKind::Timeout,
        CaptureErrorKind::Other,
    ];

    const OTHER_STAGES: [Stage; 6] = [
        Stage::Detect,
        Stage::Track,
        Stage::Segment,
        Stage::Pose,
        Stage::Render,
        Stage::Output,
    ];

    const RECOVERIES: [Recovery; 5] = [
        Recovery::Retry,
        Recovery::Restart,
        Recovery::WaitForUser,
        Recovery::WaitForDevice,
        Recovery::Fatal,
    ];

    /// The table of the design, row by row: (permission, device, user).
    fn expected_row(stage: Stage) -> (bool, bool, bool) {
        match stage {
            Stage::Capture(CaptureErrorKind::Permission) => (true, false, true),
            Stage::Capture(CaptureErrorKind::NoCamera | CaptureErrorKind::NotFound) => {
                (true, true, true)
            }
            Stage::Capture(
                CaptureErrorKind::Busy
                | CaptureErrorKind::FormatNotOffered
                | CaptureErrorKind::Timeout
                | CaptureErrorKind::Other,
            ) => (false, false, true),
            Stage::Detect
            | Stage::Track
            | Stage::Segment
            | Stage::Pose
            | Stage::Render
            | Stage::Output => (false, false, true),
        }
    }

    fn every_error() -> impl Iterator<Item = StageError> {
        let stages = KINDS.map(Stage::Capture).into_iter().chain(OTHER_STAGES);
        stages.flat_map(|stage| RECOVERIES.map(|recovery| StageError { stage, recovery }))
    }

    #[test]
    fn rearms_table() {
        for error in every_error() {
            let row = (
                rearms(&error, RetryCause::Permission),
                rearms(&error, RetryCause::Device),
                rearms(&error, RetryCause::User),
            );
            assert_eq!(row, expected_row(error.stage), "{error:?}");
        }
        // A start that panicked is recorded as this error: the user only.
        assert_eq!(
            CAUSES.map(|cause| rearms(&KEEPER_FATAL, cause)),
            [false, false, true]
        );
    }

    #[test]
    fn a_failed_start_may_start_again_for_a_new_demand_or_a_cause_that_rearms_it() {
        let none = Retries::default();
        for error in every_error() {
            for ended_by_itself in [false, true] {
                let failed = failed_in(3, error, ended_by_itself);
                let case = format!("{error:?}, ended by itself {ended_by_itself}");
                assert!(!may_start(Some(&failed), 3, none), "{case}");
                assert!(may_start(Some(&failed), 4, none), "{case}");
                for cause in CAUSES {
                    let expected = if ended_by_itself {
                        cause == RetryCause::User
                    } else {
                        rearms(&error, cause)
                    };
                    let grown = one_more(cause);
                    assert_eq!(
                        may_start(Some(&failed), 3, grown),
                        expected,
                        "{case}, {cause:?}"
                    );
                    // Counts equal to those kept re-arm nothing.
                    let seen = Failed {
                        retries: grown,
                        ..failed
                    };
                    assert!(!may_start(Some(&seen), 3, grown), "{case}, {cause:?}");
                }
            }
        }
    }

    #[test]
    fn a_retry_reaches_a_standing_error_with_the_first_cause_that_fits() {
        let none = Retries::default();
        for kind in KINDS {
            assert_eq!(reopen_cause(kind, none, none), None, "{kind:?}");
            let all = Retries {
                permission: 1,
                device: 1,
                user: 1,
            };
            assert_eq!(reopen_cause(kind, none, all), Some(RetryCause::User));
            assert_eq!(reopen_cause(kind, all, all), None, "{kind:?}");
            let permission_fits = kind == CaptureErrorKind::Permission;
            let device_fits = matches!(
                kind,
                CaptureErrorKind::NotFound | CaptureErrorKind::NoCamera
            );
            let device = one_more(RetryCause::Device);
            assert_eq!(
                reopen_cause(kind, none, device),
                device_fits.then_some(RetryCause::Device),
                "{kind:?}"
            );
            let permission = one_more(RetryCause::Permission);
            assert_eq!(
                reopen_cause(kind, none, permission),
                permission_fits.then_some(RetryCause::Permission),
                "{kind:?}"
            );
            // Both events: the one that fits, if any (no kind fits both).
            let both = Retries {
                device: 1,
                permission: 1,
                user: 0,
            };
            let expected = match (permission_fits, device_fits) {
                (true, _) => Some(RetryCause::Permission),
                (false, true) => Some(RetryCause::Device),
                (false, false) => None,
            };
            assert_eq!(reopen_cause(kind, none, both), expected, "{kind:?}");
        }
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
