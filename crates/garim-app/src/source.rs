// SPDX-License-Identifier: GPL-3.0-or-later
//! The real loop source: composes the system's camera, the YuNet detector,
//! the bundled cover pictures and the system's virtual camera
//! (`garim_vcam::SystemCamera`) into the loop the keeper starts while the
//! window is shown (ADR-0023 decision 5).
//!
//! Its items are public for the crate's integration tests only
//! (ADR-0023): `main` uses [`RealSource`], the tests build a [`Source`]
//! from fakes with [`Source::from_parts`].
//!
//! Invariants:
//! - a detector that cannot be built fails [`LoopSource::start`] before
//!   any camera is asked for: no detector source, a runtime library or
//!   model path that is not a file, and then, by the source's detector
//!   check ([`detector_builds`] unless the source says otherwise), a
//!   library that will not load, a wrong digest or a model that does not
//!   build. A detector that fails during a run is still the pipeline's:
//!   the camera stays open and the loop sends neutral frames with the
//!   detector reported `Failed` (issue #133);
//! - every start asks the camera system for access after the detector
//!   check and before any device is listed; only `Granted` goes on, so a
//!   pending or refused answer lists no device and opens no camera;
//! - a start opens the camera the keeper chose ([`LoopSource::set_camera`]):
//!   with `CameraChoice::Automatic` the system's default, which a reopen
//!   may replace with the default of the moment; with a chosen camera only
//!   that camera, and only when the listing made at that start holds an
//!   entry with both its id and its name (the name exactly as listed,
//!   never a label shortened or numbered for the window). Otherwise the
//!   start fails `NotFound` and opens nothing: no camera listed under
//!   another id or name is opened in its place, at the start or by a
//!   reopen (where a system reuses ids, as V4L2 does its node paths,
//!   another device of the same name can come to stand under them);
//! - the cameras are listed for the window ([`LoopSource::cameras`]) only
//!   while camera access is granted, read and never asked, so no camera is
//!   named that the user has not let Garim see;
//! - the answer to a question a start left pending wakes the keeper with
//!   one `retry(Permission)` ([`LoopSource::attach`]), so allowing access
//!   starts the camera with no other event;
//! - a camera the camera system reports as arrived wakes the keeper with
//!   one `retry(Device)` ([`LoopSource::attach`]), so plugging in a camera
//!   re-arms a start that found none, or asks a loop standing on "not
//!   found" to reopen, with no other event;
//! - on every `Err` of `start` the camera, if it was opened, is closed
//!   before `start` returns: it is a local until it moves into
//!   [`Started::camera`];
//! - a started loop's [`Started::reopen`] is the camera system's own
//!   reopen handle (`Capture::reopener`), taken right after the open, with
//!   the keeper's cause passed as the capture crate's; it only queues, and
//!   after the camera is closed it reaches nothing. Its
//!   [`Started::reopening`] is the same handle's other half, whether a
//!   reopen is under way. Both `None` where the backend cannot reopen;
//! - no frame is touched here; every frame goes through the loop's cover
//!   policy, so no path of this module reaches the raw frame;
//! - a loop's reader count comes from the process's reader watch where
//!   this system has one (ADR-0012, amendment of 2026-12-02), and from the
//!   virtual camera's own signals elsewhere, and is `Unknown` while the
//!   virtual camera feeds nothing, so no reader keeps such a loop; the
//!   session is always the virtual camera's;
//! - the keeper is given the watch's count with no loop
//!   ([`LoopSource::readers`]) only when the source was made with reader
//!   demand on ([`Source::with_reader_demand`], off by default), a value
//!   its maker passes in (`platform::reader_demand`); without it `readers`
//!   answers `None`;
//! - that count is `Unknown` while it is above zero and camera access is
//!   not known to be granted (read once, without asking, at each reader's
//!   arrival, or granted since), so a reader never starts a loop whose
//!   request would raise the system's camera prompt with no Garim window
//!   on screen: ADR-0012's amendment on a reader's demand leaves that to
//!   the maintainer, and this guard holds until they answer;
//! - [`RealSource`] is a [`Gate`]: no part of the camera system (capture,
//!   reader watch, virtual camera) is made or called until this process's
//!   driver setup says it may be (`SetupSnapshot::may_open`: the launch
//!   step has ended and the camera extension is in place, or the driver
//!   cannot say, its own clock exits included); the gate then opens at the
//!   first gate call that finds it so (`start`, `readers`, `cameras`) and
//!   never closes (ADR-0012, amendment of 2026-12-09). A start while it is
//!   held fails and makes nothing; the gate asks for a new start when it
//!   opens. The rule rests on what the amendment of 2026-12-08 measured
//!   ("No device call before the answer": a process that had listed the
//!   devices before its request did not see the replaced camera within
//!   10 s). The one call before the gate opens is the access status read,
//!   which that amendment of 2026-12-08 names as the measured exception.

use std::cell::{Cell, OnceCell};
use std::num::{NonZeroU8, NonZeroU32};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use garim_capture::{
    Access, Capture, CaptureRequest, DeviceId, Ending, ReopenCause, SystemCapture, WhenGone,
};
use garim_core::{CaptureErrorKind, FrameSize, PolicyConfig, Recovery, Stage, StageError};
use garim_vcam::{
    DriverSetupHandle, ReaderCount, ReaderWatch, SessionState, Signals, SystemCamera, VirtualCamera,
};
use garim_vision::SegmenterKind;

use crate::artwork::{BundledArtwork, cover_factory};
use crate::install::{self, DETECT_FATAL, Paths};
use crate::keeper::{
    CameraChoice, Listing, LoopSignals, LoopSource, RetryCause, RetryHandle, Started,
};
use crate::pipeline::{
    self, DetectorSource, LandmarkSource, Limits, MulticlassSource, Pipeline, Preview,
    SegmenterChoice, SegmenterSource, landmark_factory_or_none, landscape_factory,
    multiclass_preparation, yunet_factory,
};

/// The size every frame is captured, composed and sent at: Garim Camera's
/// one stream size (ADR-0011). Provisional with [`FPS`]: a camera's own
/// choice of size is a later task.
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;

/// The frame rate asked of the camera (ADR-0011). Provisional.
const FPS: NonZeroU32 = match NonZeroU32::new(30) {
    Some(fps) => fps,
    None => NonZeroU32::MIN,
};

/// The loop's time limits. PROVISIONAL: the final values come from the
/// start-up and latency measurements on real cameras.
///
/// `capture_timeout` is five frame periods at 30 fps, as OBS's V4L2 input
/// waits five periods of the negotiated rate
/// (`plugins/linux-v4l2/v4l2-input.c:305` at 6b658101); Blink's frame
/// monitor would mute a track after 25 frame intervals, 100 for a first
/// frame, and is disabled by default
/// (`third_party/blink/renderer/modules/mediastream/video_track_adapter.cc`
/// at chromium be84007); Chromium's capture delegates poll at one
/// second, so the precedents disagree. Garim takes the short end
/// because `Pipeline::start` requires `capture_timeout < output_limit`, a
/// constraint none of them has. `output_limit` is the driver's freshness
/// limit (ADR-0011). The precedents on how long to wait for a first frame
/// are at `WARM_UP` in `crates/garim-capture/src/macos/reopen.rs`.
///
/// Known limit: OBS counts periods of the negotiated rate and only logs;
/// here the value is fixed and each timeout sends a neutral frame, so a
/// camera that falls to 6 fps or lower in dim light mixes neutral frames
/// into the picture. Every start also meets the timeout while the camera
/// warms up (cameras measured on 2026-12-02 took 0.13 to 0.82 s to their
/// first frame); the frames then are neutral, as they should be. Some
/// starts go without frames for two to five seconds more (one USB camera
/// on one Mac, measured on 2026-12-09; a bare AVFoundation session once
/// got one frame and then none for 2.2 s): the loop then times out again
/// and again and sends the neutral frame for that long.
const LIMITS: Limits = Limits {
    capture_timeout: Duration::from_millis(167),
    output_limit: Duration::from_millis(333),
};

/// The error for a camera system that opened the camera but handed back no
/// receiver: a backend bug, which retrying does not fix.
const NO_RECEIVER: StageError = StageError {
    stage: Stage::Capture(CaptureErrorKind::Other),
    recovery: Recovery::Fatal,
};

/// The error of a start given up because its caller's question said no
/// ([`LoopSource::start_while`]): an ordinary capture `Other`, since the
/// caller that asked knows it said no.
const GIVEN_UP: StageError = StageError::capture(CaptureErrorKind::Other);

/// `Ok` while the start is still wanted; [`GIVEN_UP`] when `wanted` says no.
fn still_wanted(wanted: &dyn Fn() -> bool) -> Result<(), StageError> {
    if wanted() { Ok(()) } else { Err(GIVEN_UP) }
}

/// The error for a frame size the loop cannot use; [`WIDTH`] and
/// [`HEIGHT`] are fixed, so this is never returned in practice.
const SIZE_REFUSED: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

/// Where a loop comes from: a camera system, the detector's files, the
/// cover pictures and a maker of the virtual camera.
pub struct Source<C: Capture, M> {
    capture: C,
    /// From the paths given, or the installation's (`install::installed`).
    detector: Result<DetectorSource, StageError>,
    /// The face-landmark model, from the same paths; `None` when they name
    /// none or could not be found, and then every landmarker build of the
    /// loop fails. Read only by `start`.
    landmarks: Option<LandmarkSource>,
    /// The background model, from the same paths; `None` when they name
    /// none or could not be found, and then every segmenter build of the
    /// loop fails. Read only by `start`.
    segmenter: Option<SegmenterSource>,
    /// The multiclass model, from the same paths; `None` where the layout
    /// does not offer it (every layout but macOS's) or no installation was
    /// found. Read only by `start`.
    multiclass: Option<MulticlassSource>,
    /// The background model of this run, made once with the source and
    /// shared by every loop it starts, so a fall-back holds for the run.
    /// It starts at the landscape model; the real source starts it where
    /// the installation says (`install::segmenter_start`).
    segmenter_choice: Arc<SegmenterChoice>,
    /// One preparation of the multiclass model at a time for this source,
    /// shared by every loop it starts. A loop prepares only with a
    /// multiclass source (`multiclass`), which `from_parts` leaves `None`.
    preparing: Arc<pipeline::Preparing>,
    /// Given by the caller (`RealSource::new`); its background slot is
    /// shared with the window, so each start's covers fit the picture last
    /// installed.
    artwork: Result<BundledArtwork, StageError>,
    make_camera: M,
    /// The process's reader watch, where this system has one.
    watch: Option<&'static ReaderWatch>,
    /// Whether a reader may start a loop while the window is not shown
    /// ([`Source::with_reader_demand`]).
    reader_demand: bool,
    /// Run on each start after the file check and before any camera is
    /// asked for.
    check_detector: fn(&DetectorSource) -> Result<(), StageError>,
    /// The last word on camera access, as [`access_code`] writes it; also
    /// written by the answer's callback on the system's queue.
    access: Arc<AtomicU8>,
    /// Called after each answer to a pending access question.
    answered: AnsweredHook,
    /// Counts the starts that asked; an answer's callback calls the hook
    /// only when it belongs to the latest, so one answer reaching several
    /// waiting starts calls the hook once.
    asked: Arc<AtomicU64>,
    /// Counts the grants: each `Granted` that a start's request returned or
    /// that an answer's callback wrote into `access`.
    grants: Arc<AtomicU64>,
    /// The reader count's guard ([`LoopSource::readers`]): `EDGE_NONE`
    /// while the last count read was not a known count above zero, else
    /// what the status read at that count's arrival said.
    edge: AtomicU8,
    /// `grants` as it stood just before the status read at the arrival.
    grants_at_edge: AtomicU64,
    /// Whether a start may ask for camera access, or only read it: true
    /// from [`Source::from_parts`], the handle's flag once the source
    /// shares its handle ([`Source::sharing_grants_with`]).
    asks_on_start: Arc<AtomicBool>,
    /// The camera the next start opens ([`LoopSource::set_camera`]).
    camera: CameraChoice,
    /// The limits of every loop it starts: [`LIMITS`] unless a test
    /// gives others ([`Source::with_limits`]).
    limits: Limits,
}

/// [`Source::edge`]: the last count read was zero, unknown, or none yet.
const EDGE_NONE: u8 = 0;
/// [`Source::edge`]: a reader arrived and the status read then said
/// `Granted`.
const EDGE_GRANTED: u8 = 1;
/// [`Source::edge`]: a reader arrived and the status read then said
/// anything else.
const EDGE_NOT_GRANTED: u8 = 2;

/// What [`Source::on_access_answered`] keeps.
type AnsweredHook = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

/// [`Source::access_state`] before the first start asked.
const ACCESS_UNKNOWN: u8 = 0;

fn access_code(access: Access) -> u8 {
    match access {
        Access::Granted => 1,
        Access::Pending => 2,
        Access::Refused => 3,
    }
}

fn access_of(code: u8) -> Option<Access> {
    [Access::Granted, Access::Pending, Access::Refused]
        .into_iter()
        .find(|&access| access_code(access) == code)
}

/// [`AccessHandle::held`]: requests are made at once.
const HELD_OPEN: u8 = 0;
/// [`AccessHandle::held`]: its gate has not opened; a request is
/// remembered, not made.
const HELD_CLOSED: u8 = 1;
/// [`AccessHandle::held`]: its gate has not opened, and a request waits
/// for it.
const HELD_ASKED: u8 = 2;

/// [`AccessHandle`]'s way to `Capture::request_access`.
type Asker = Arc<dyn Fn(Box<dyn FnOnce(bool) + Send>) -> Access + Send + Sync>;

/// Camera access as the system has it now, and the one way to ask for it
/// outside a start ([`Source::access_handle`]). Cheap to clone; holds no
/// source, and its clones share one wake and one request in flight.
///
/// At most one request is in flight: a request is marked in flight until
/// its answer's callback runs, which relies on the capture's contract that
/// the callback is called exactly once (`Capture::request_access`).
#[derive(Clone)]
pub struct AccessHandle {
    status: Arc<dyn Fn() -> Access + Send + Sync>,
    request: Asker,
    /// The grant count a source's reader guard reads: the source's own,
    /// or, for a [`Gate`]'s handle, the one its source adopts
    /// ([`Source::sharing_grants_with`]).
    grants: Arc<AtomicU64>,
    in_flight: Arc<AtomicBool>,
    wake: AnsweredHook,
    /// Whether a request is made now or when the handle's [`Gate`] opens:
    /// [`HELD_OPEN`], [`HELD_CLOSED`] or [`HELD_ASKED`]. Asking is not
    /// exempt from waiting for the driver setup (ADR-0012, amendment of
    /// 2026-12-08, "No device call before the answer"); only the status
    /// read is.
    held: Arc<AtomicU8>,
    /// Whether a source that shares this handle may ask for camera access
    /// at a loop start, or only read it ([`AccessHandle::allow_asking_at_start`]).
    asks_on_start: Arc<AtomicBool>,
}

impl AccessHandle {
    /// The system's answer now. Never prompts, opens and lists nothing,
    /// never fails; `Granted` where the system never asks.
    pub fn status(&self) -> Access {
        (self.status)()
    }

    /// Asks the system, at most once per pending question; returns at
    /// once. Does nothing when the status is already decided or where the
    /// system never asks. The answer is seen only through
    /// [`AccessHandle::status`]; the wake ([`AccessHandle::set_wake`]) is
    /// called once per answer, also when the request finds the question
    /// answered meanwhile. A grant counts for the source's reader guard
    /// ([`LoopSource::readers`]); the source's own access state and its
    /// answered hook ([`Source::on_access_answered`]) are left alone.
    /// The handle of a [`Gate`] that has not opened yet remembers the
    /// request and makes it, once, when the gate opens.
    pub fn request(&self) {
        if self.status() != Access::Pending {
            return;
        }
        let remembered =
            self.held
                .compare_exchange(HELD_CLOSED, HELD_ASKED, Ordering::SeqCst, Ordering::SeqCst);
        if matches!(remembered, Ok(_) | Err(HELD_ASKED))
            || self.in_flight.swap(true, Ordering::SeqCst)
        {
            return;
        }
        let grants = Arc::clone(&self.grants);
        let in_flight = Arc::clone(&self.in_flight);
        let wake = Arc::clone(&self.wake);
        let access = (self.request)(Box::new(move |granted| {
            answered(granted, &grants, &in_flight, &wake);
        }));
        // Answered meanwhile: the capture drops the callback unused.
        if access != Access::Pending {
            answered(
                access == Access::Granted,
                &self.grants,
                &self.in_flight,
                &self.wake,
            );
        }
    }

    /// Replaces the hook called after the system's answer to
    /// [`AccessHandle::request`], from any thread, with no lock of the
    /// handle held. It must only ask for a repaint. Until set, an answer
    /// wakes nobody.
    pub fn set_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
    }

    /// Lets a loop start of the source that shares this handle (and of
    /// every clone of it) ask the system for camera access again, as a
    /// start with a window does. For a start that a reader of Garim Camera
    /// caused ([`RealSource::for_camera_start`]): it is called once the
    /// window is first shown, so that the system's prompt, if any, comes
    /// from a Garim the user sees (ADR-0012 item 2). Starts nothing and
    /// asks nothing itself; never fails.
    pub fn allow_asking_at_start(&self) {
        self.asks_on_start.store(true, Ordering::SeqCst);
    }

    /// This handle with asking at a loop start off: such a start only
    /// reads the status until [`AccessHandle::allow_asking_at_start`].
    /// Stores into the flag every clone shares; never makes a new one.
    pub(crate) fn without_asking_on_start(self) -> Self {
        self.asks_on_start.store(false, Ordering::SeqCst);
        self
    }

    /// From now on a request is remembered until [`AccessHandle::open`].
    fn hold(&self) {
        // Only an open handle is closed: a remembered request is kept.
        let _ =
            self.held
                .compare_exchange(HELD_OPEN, HELD_CLOSED, Ordering::SeqCst, Ordering::SeqCst);
    }

    /// Requests are made at once again; a remembered one is made now.
    fn open(&self) {
        if self.held.swap(HELD_OPEN, Ordering::SeqCst) == HELD_ASKED {
            self.request();
        }
    }
}

/// A handle that reads and asks through `capture` (for the real source a
/// copy of the unit `SystemCapture`, which opens nothing), counts its grants in
/// `grants` and lets a sharing source's start ask while `asks_on_start` is
/// true; requests are made at once until a [`Gate`] holds it.
fn access_handle_for<C>(
    capture: C,
    grants: Arc<AtomicU64>,
    asks_on_start: Arc<AtomicBool>,
) -> AccessHandle
where
    C: Capture + Send + Sync + 'static,
{
    let capture = Arc::new(capture);
    let asker = Arc::clone(&capture);
    AccessHandle {
        status: Arc::new(move || capture.access_status()),
        request: Arc::new(move |on_answer| asker.request_access(on_answer)),
        grants,
        in_flight: Arc::default(),
        wake: Arc::default(),
        held: Arc::new(AtomicU8::new(HELD_OPEN)),
        asks_on_start,
    }
}

/// An answer to [`AccessHandle::request`]: a grant is counted, the request
/// is no longer in flight, and the wake runs with its lock released.
fn answered(granted: bool, grants: &AtomicU64, in_flight: &AtomicBool, wake: &AnsweredHook) {
    if granted {
        grants.fetch_add(1, Ordering::SeqCst);
    }
    in_flight.store(false, Ordering::SeqCst);
    let wake = wake.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(wake) = wake {
        wake();
    }
}

impl<C: Capture, M> Source<C, M> {
    /// A source of these parts; opens nothing and loads nothing.
    /// `make_camera` is called with the loop's frame size on the loop's
    /// output thread, once per loop. An `Err` detector fails every start
    /// before a camera opens; an `Err` artwork does not fail a start, and
    /// the loop then sends neutral frames (`artwork::cover_factory`).
    /// Each start builds the detector once with [`detector_builds`] before
    /// it asks for a camera; [`Source::without_detector_check`] and
    /// [`Source::with_detector_check`] change that.
    pub fn from_parts(
        capture: C,
        detector: Result<DetectorSource, StageError>,
        artwork: Result<BundledArtwork, StageError>,
        make_camera: M,
    ) -> Self {
        Source {
            capture,
            detector,
            landmarks: None,
            segmenter: None,
            multiclass: None,
            segmenter_choice: Arc::new(SegmenterChoice::new(SegmenterKind::Landscape)),
            preparing: Arc::default(),
            artwork,
            make_camera,
            watch: None,
            reader_demand: false,
            check_detector: detector_builds,
            access: Arc::new(AtomicU8::new(ACCESS_UNKNOWN)),
            answered: Arc::default(),
            asked: Arc::default(),
            grants: Arc::default(),
            edge: AtomicU8::new(EDGE_NONE),
            grants_at_edge: AtomicU64::new(0),
            asks_on_start: Arc::new(AtomicBool::new(true)),
            camera: CameraChoice::Automatic,
            limits: LIMITS,
        }
    }

    /// Whether the covers this source's loops build can draw the
    /// background picture: its artwork loaded and holds one. The value to
    /// hand `UserSettings::pipeline`, so a stored 배경 이미지 is asked for
    /// only when the covers hold it and the background effect is 이미지.
    /// Never fails.
    pub fn has_whole_frame_picture(&self) -> bool {
        self.artwork
            .as_ref()
            .is_ok_and(BundledArtwork::has_background)
    }

    /// The last word on camera access: `None` before the first start
    /// asked, and after a start that only read an undetermined status;
    /// `Pending` from the moment a start asks until the system's
    /// answer arrives; then `Granted` or `Refused`, as the answer, or as a
    /// start read it, says. Never fails.
    pub fn access_state(&self) -> Option<Access> {
        access_of(self.access.load(Ordering::SeqCst))
    }

    /// Calls `hook` once per answer to an access question that a start
    /// left pending, however many starts waited on it, and also for a
    /// `false` answer (the answer changed); never for a state a start read
    /// itself. It runs on any thread, possibly inside `start` (the answer
    /// may arrive inside the request), with no lock of this source held.
    /// It must not block. Replaces an earlier hook. Never fails.
    pub fn on_access_answered(&self, hook: Arc<dyn Fn() + Send + Sync>) {
        *self.answered.lock().unwrap_or_else(PoisonError::into_inner) = Some(hook);
    }

    /// A handle on camera access that outlives the move of this source
    /// into the keeper: it reads and asks through its own copy of the
    /// camera system, and its grants count for this source's reader guard
    /// ([`LoopSource::readers`]). Opens and lists nothing; never fails.
    pub fn access_handle(&self) -> AccessHandle
    where
        C: Clone + Send + Sync + 'static,
    {
        access_handle_for(
            self.capture.clone(),
            Arc::clone(&self.grants),
            Arc::clone(&self.asks_on_start),
        )
    }

    /// This source counting its grants in `access`'s counter, so that a
    /// grant through that handle, made before this source existed or after,
    /// passes its reader guard ([`LoopSource::readers`]) as a grant of its
    /// own start does. It also takes the handle's word on whether a start
    /// may ask for access ([`AccessHandle::allow_asking_at_start`]). For a
    /// source made after its handle ([`Gate`]). Cannot fail.
    pub fn sharing_grants_with(self, access: &AccessHandle) -> Self {
        Source {
            grants: Arc::clone(&access.grants),
            asks_on_start: Arc::clone(&access.asks_on_start),
            ..self
        }
    }

    /// Asks the camera system for access, on every start, before any device
    /// is listed. `Ok` only when it is granted now; a pending question
    /// fails this start and its answer reaches [`Source::access_state`] and
    /// the hook. While asking at a start is off it only reads.
    fn ask_access(&self) -> Result<(), StageError> {
        if !self.asks_on_start.load(Ordering::SeqCst) {
            return self.read_access();
        }
        // Stored before the call, so an answer that arrives inside it is
        // the last write.
        self.access
            .store(access_code(Access::Pending), Ordering::SeqCst);
        let state = Arc::clone(&self.access);
        let answered = Arc::clone(&self.answered);
        let asked = Arc::clone(&self.asked);
        let grants = Arc::clone(&self.grants);
        let this_start = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        let access = self.capture.request_access(Box::new(move |granted| {
            let answer = if granted {
                Access::Granted
            } else {
                Access::Refused
            };
            state.store(access_code(answer), Ordering::SeqCst);
            if granted {
                grants.fetch_add(1, Ordering::SeqCst);
            }
            // An earlier start's waiter shares the answer of the latest.
            if asked.load(Ordering::SeqCst) != this_start {
                return;
            }
            // Cloned out, so the hook runs with the lock released.
            let hook = answered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(hook) = hook {
                hook();
            }
        }));
        match access {
            Access::Granted => self.granted_at_start(),
            Access::Refused => {
                self.access.store(access_code(access), Ordering::SeqCst);
                Err(StageError::capture(CaptureErrorKind::Permission))
            }
            Access::Pending => Err(StageError::capture(CaptureErrorKind::Permission)),
        }
    }

    /// [`Source::ask_access`] without asking: a start of a Garim with no
    /// window must not raise the system's prompt (ADR-0012 item 2). An
    /// undetermined status is not stored as `Pending`, which says that the
    /// system is asking the user now: no dialog exists; it clears an
    /// earlier start's answer, which no longer holds.
    fn read_access(&self) -> Result<(), StageError> {
        match self.capture.access_status() {
            Access::Granted => self.granted_at_start(),
            Access::Refused => {
                self.access
                    .store(access_code(Access::Refused), Ordering::SeqCst);
                Err(StageError::capture(CaptureErrorKind::Permission))
            }
            Access::Pending => {
                self.access.store(ACCESS_UNKNOWN, Ordering::SeqCst);
                Err(StageError::capture(CaptureErrorKind::Permission))
            }
        }
    }

    /// A start found access granted, asked or read: stored, and counted
    /// for the reader guard ([`Source::guarded`]). No answered hook: that
    /// is for answers to a question a start left pending.
    fn granted_at_start(&self) -> Result<(), StageError> {
        self.access
            .store(access_code(Access::Granted), Ordering::SeqCst);
        self.grants.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    /// This source with `check` run on each start after the file check and
    /// before any camera is asked for; an `Err` from it is the start's
    /// error. Cannot fail.
    pub fn with_detector_check(self, check: fn(&DetectorSource) -> Result<(), StageError>) -> Self {
        Source {
            check_detector: check,
            ..self
        }
    }

    /// This source with no detector check: files that pass the file check
    /// reach the camera, and what only loading shows is met by the
    /// pipeline's own build. For sources that must not load ONNX Runtime
    /// in their process (the tests on fakes). Cannot fail.
    pub fn without_detector_check(self) -> Self {
        self.with_detector_check(|_| Ok(()))
    }

    /// This source with `limits` for every loop it starts, in place of the
    /// product's. A seam for tests whose steps must not race the product's
    /// timeouts; the product passes nothing here. `Pipeline::start` refuses
    /// limits whose capture timeout is not below the output limit: the
    /// start then fails with stage `Output`, `Fatal`. Every wait the loop
    /// has scales with these limits: the pause after a capture error, the
    /// rebuild back-off of the detector and of the cover, and `stop`'s wait
    /// for a step that has not returned (twice the capture timeout). An output limit
    /// above the driver's freshness limit (333 ms, ADR-0011) lets a pair
    /// that old be sent as current, and the driver's own frame show before
    /// the host's neutral one: never for a source that feeds a real camera
    /// driver. Cannot fail.
    #[doc(hidden)]
    pub fn with_limits(self, limits: Limits) -> Self {
        Source { limits, ..self }
    }

    /// This source with `watch` as the reader count of every loop it
    /// starts. A loop's count is then, in this order: `Unknown` until the
    /// loop's virtual camera is made; `Known(0)` while that camera's
    /// session is `DriverAbsent` (no driver, so nobody reads); `Unknown`
    /// while that session is `NotFeeding` or `NotStarted` (a loop that
    /// feeds nothing is not kept by a reader); otherwise the watch's
    /// count, whatever the virtual camera's own signals say.
    /// A source without a watch reads the virtual camera's count in that
    /// last case. Cannot fail.
    pub fn with_reader_watch(self, watch: &'static ReaderWatch) -> Self {
        Source {
            watch: Some(watch),
            ..self
        }
    }

    /// This source with reader demand `on` or off. Off by default
    /// ([`Source::from_parts`], [`RealSource::new`]). With it on and a
    /// watch given ([`Source::with_reader_watch`]), [`LoopSource::readers`]
    /// answers the watch's count from the first turn, so the keeper starts
    /// and keeps a loop for a reader while the window is not shown;
    /// otherwise it answers `None` and the keeper asks a running loop's
    /// [`LoopSignals::keeps_loop`] instead. The value is meant to be the
    /// system's answer, `platform::reader_demand`, passed in by the caller;
    /// this module never asks `platform` itself. Whether it is on is the
    /// caller's choice (`main`, from `platform::reader_demand`). Cannot
    /// fail.
    #[must_use]
    pub fn with_reader_demand(self, on: bool) -> Self {
        Source {
            reader_demand: on,
            ..self
        }
    }
}

/// The error of a start when no source can be made: an earlier `make`
/// panicked, and its panic reached whichever call made the source: the
/// keeper's (a start, `readers` or `cameras`), which logged it, or, where
/// the gate was open from the start, `Gate::from_parts`'s own caller. No later
/// start can do better.
const NOT_MADE: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

/// The error of a start while the camera system is held back because the
/// camera extension is not in place (`SetupSnapshot::may_open` is false):
/// nothing was made. The gate asks for a new start when it opens.
pub(crate) const HELD: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::WaitForDevice,
};

/// The source `main` gives the window. It holds the camera system back
/// until this process's driver setup says it may be made
/// (`SetupSnapshot::may_open`, ADR-0012, amendment of 2026-12-09), and
/// makes the real source then:
/// at once where that is already so (every system but macOS), otherwise
/// at the first gate call that finds it so. `start` first waits for the
/// launch step, up to [`garim_vcam::LAUNCH_STEP_LIMIT`], but never for the
/// extension to come into place.
pub struct Gate<S> {
    setup: DriverSetupHandle,
    whole_frame_picture: bool,
    access: AccessHandle,
    reader_demand: bool,
    set_demand: fn(&mut S, bool),
    /// Taken by the one make; `None` after it, also when it panicked.
    make: Cell<Option<Box<dyn FnOnce() -> S + Send>>>,
    /// The make has run (or begun and panicked): no start waits again.
    tried: Cell<bool>,
    /// A start failed [`HELD`] and no start has run since: the make asks
    /// the keeper for a new one.
    held_start: Cell<bool>,
    inner: OnceCell<S>,
    /// The keeper's, kept for a source made after `attach`.
    retry: Option<RetryHandle>,
    /// The keeper's, kept for a source made after `set_camera`.
    camera: CameraChoice,
}

impl<S: LoopSource> Gate<S> {
    /// A gate over the source `make` makes. `make` runs at most once, and
    /// only once `setup`'s snapshot says the camera system may be made:
    /// here, at once, when it says so already, otherwise at the first gate
    /// call that finds it so. `set_demand`
    /// writes the reader demand into a made source. `access` answers
    /// [`Gate::access_handle`]; a request through it before the gate opens
    /// is remembered and made when the gate opens, just before the source
    /// is made. A panic of `make` reaches the caller of the gate call that
    /// made it: the keeper, which catches it, or, where the gate is open
    /// from the start (Windows, Linux), the caller of `from_parts` itself on
    /// its own thread (for `RealSource::new`, `main`'s). Every later start
    /// then fails `Output`,
    /// `Fatal`.
    pub fn from_parts(
        setup: DriverSetupHandle,
        whole_frame_picture: bool,
        access: AccessHandle,
        make: impl FnOnce() -> S + Send + 'static,
        set_demand: fn(&mut S, bool),
    ) -> Gate<S> {
        access.hold();
        let gate = Gate {
            setup,
            whole_frame_picture,
            access,
            reader_demand: false,
            set_demand,
            make: Cell::new(Some(Box::new(make))),
            tried: Cell::new(false),
            held_start: Cell::new(false),
            inner: OnceCell::new(),
            retry: None,
            camera: CameraChoice::Automatic,
        };
        // Made here only where the gate is open from the start (Windows,
        // Linux): no gate waited, so nothing is announced.
        if gate.may_make() {
            gate.make_once(false);
        }
        gate
    }

    /// This gate with reader demand `on`, written into the source now if it
    /// is made, and into the source made later otherwise. Cannot fail.
    #[must_use]
    pub fn with_reader_demand(mut self, on: bool) -> Self {
        self.reader_demand = on;
        if let Some(inner) = self.inner.get_mut() {
            (self.set_demand)(inner, on);
        }
        self
    }

    /// Whether the covers could draw the background picture when this gate
    /// was made: the artwork it was given at start held one
    /// ([`Source::has_whole_frame_picture`] reads the present). Known before
    /// the gate opens; a picture installed later is not reflected. Never
    /// fails.
    pub fn has_whole_frame_picture(&self) -> bool {
        self.whole_frame_picture
    }

    /// The handle on camera access, the same before and after the gate
    /// opens: its status reads the system at once; a request made before
    /// the gate opens is made when it opens. Never fails.
    pub fn access_handle(&self) -> AccessHandle {
        self.access.clone()
    }

    /// The process's driver setup, which the window draws its setup guide
    /// from. Never fails.
    pub fn driver_setup(&self) -> DriverSetupHandle {
        self.setup.clone()
    }

    /// Whether the source may be made now: it is made already, or the
    /// driver setup says the camera system may be (every exit, the clock's
    /// included, is in `may_open`, which never goes back).
    fn may_make(&self) -> bool {
        self.inner.get().is_some() || self.setup.snapshot().may_open
    }

    /// The source, made now if the gate may open; `None` before.
    fn opened(&self) -> Option<&S> {
        if !self.may_make() {
            return None;
        }
        self.made()
    }

    /// The source, made now whatever the driver setup says; `None` only
    /// when an earlier `make` panicked.
    fn made(&self) -> Option<&S> {
        self.make_once(true)
    }

    /// [`Gate::made`]; a make after the gate waited is logged when
    /// `announce`.
    fn make_once(&self, announce: bool) -> Option<&S> {
        if let Some(inner) = self.inner.get() {
            return Some(inner);
        }
        self.tried.set(true);
        // Opened before the make, so that a request remembered until now
        // is made even when the make panics; and the make is taken only
        // after, so that a request that panics here leaves it for the next
        // call.
        self.access.open();
        let make = self.make.take()?;
        let mut inner = make();
        (self.set_demand)(&mut inner, self.reader_demand);
        if let Some(retry) = &self.retry {
            inner.attach(retry.clone());
        }
        inner.set_camera(&self.camera);
        let inner = self.inner.get_or_init(|| inner);
        if announce {
            if self.setup.snapshot().in_place {
                tracing::info!("the camera system starts: the camera extension is in place");
            } else {
                tracing::info!(
                    "the camera system starts: the camera extension's state is not known"
                );
            }
        }
        // A start was refused while the gate was held: the gate asks, on the
        // user's behalf, for the start it refused. `User` because the keeper
        // re-arms an `Output` error for that cause only (`keeper::rearms`).
        if self.held_start.take()
            && let Some(retry) = &self.retry
        {
            retry.retry(RetryCause::User);
        }
        Some(inner)
    }
}

impl<S: LoopSource> LoopSource for Gate<S> {
    /// [`LoopSource::start_while`] with a question that always says yes.
    ///
    /// # Errors
    ///
    /// As `start_while`, less the give-up.
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        self.start_while(settings, &|| true)
    }

    /// Before the launch step has ended: waits for it, on the keeper's
    /// thread, up to the driver's bound, so a step that never ends delays
    /// the first start by the bound and never hangs it; there is no wait
    /// for the extension to come into place. Then, while the gate is held,
    /// fails [`HELD`] and makes nothing; the gate asks for a new start when
    /// it opens. Otherwise makes the source and hands `wanted` on to its
    /// `start_while`. Once a make has run, panicked or not, no start waits
    /// or is held again. The gate asks `wanted` nothing itself: a no does
    /// not cut the wait for the launch step, and a start not wanted is
    /// given up only at the made source's own asks.
    ///
    /// # Errors
    ///
    /// [`HELD`] (`Output`, `WaitForDevice`) while the gate is held; the
    /// made source's error, its give-up on a no included; `Output`,
    /// `Fatal`, when no source can be made because an earlier `make`
    /// panicked.
    fn start_while(
        &mut self,
        settings: pipeline::Settings,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Started, StageError> {
        // The launch step's own wait comes before the gate's question: at an
        // ordinary launch `may_open` is false until that step ends, so
        // asking first would fail the first start `HELD` on every Mac whose
        // extension is already approved and bring it back only through the
        // retry. The wait is the launch step's own, bounded, as before. A
        // start under a held gate is rare: the window asks for none while
        // it shows a setup frame.
        if !self.tried.get() && !self.setup.launch_step_ended() && !self.setup.wait_launch_step() {
            // Not "the gate opens": the limit is a clock exit, but a step
            // that ends just after the wait, with the extension not in
            // place, leaves the gate held.
            tracing::warn!("the launch step ran out");
        }
        if !self.tried.get() && !self.may_make() {
            self.held_start.set(true);
            return Err(HELD);
        }
        // This start goes on: no retry is owed for an earlier held one.
        self.held_start.set(false);
        self.made();
        self.inner
            .get_mut()
            .ok_or(NOT_MADE)?
            .start_while(settings, wanted)
    }

    /// The made source's; `None` before. Never makes it: a gate that made
    /// no source started nothing that could be left behind.
    fn left_behind(&mut self, now: Instant) -> Option<Box<dyn Ending>> {
        self.inner.get_mut()?.left_behind(now)
    }

    /// Kept for a source made later, and handed on to a made one. Makes
    /// nothing and waits for nothing.
    fn attach(&mut self, retry: RetryHandle) {
        self.retry = Some(retry.clone());
        if let Some(inner) = self.inner.get_mut() {
            inner.attach(retry);
        }
    }

    /// The made source's; `None` before. Never makes it.
    fn access(&self) -> Option<Access> {
        self.inner.get().and_then(LoopSource::access)
    }

    /// The source's, made now if the gate may open; `None` before.
    fn readers(&self) -> Option<ReaderCount> {
        self.opened()?.readers()
    }

    /// Stored for a source made later, and handed on to a made one.
    fn set_camera(&mut self, camera: &CameraChoice) {
        self.camera = camera.clone();
        if let Some(inner) = self.inner.get_mut() {
            inner.set_camera(camera);
        }
    }

    /// The source's, made now if the gate may open; `None` before,
    /// and the keeper lists again only on a new request or a camera's
    /// arrival.
    fn cameras(&self) -> Option<Listing> {
        self.opened()?.cameras()
    }
}

/// The source `main` gives the window: this system's camera and virtual
/// camera behind the driver setup's gate.
pub type RealSource = Gate<SystemSource>;

/// The real source behind the gate: this system's camera system and
/// virtual camera.
type SystemSource = Source<SystemCapture, MakeSystemCamera>;

/// The maker of this system's virtual camera, as a plain function.
type MakeSystemCamera = fn(FrameSize) -> Result<SystemCamera, StageError>;

impl RealSource {
    /// The source for the runtime library and model at `paths`, or, with
    /// `None`, those of the installation (ADR-0019). Cannot fail: opens no
    /// device and loads no library. Takes the bundled cover pictures as
    /// `artwork`, decoded once by the caller (`artwork::load_with`); it
    /// decodes nothing itself. Gets this process's driver setup
    /// (`garim_vcam::system_driver_setup`), so it is for a start with a
    /// window only. Where that setup says at once that the camera system may
    /// be made (Windows, Linux) it makes the real source here; on macOS it
    /// makes it once the setup says so (ADR-0012, amendment of 2026-12-09).
    /// A failure to find the installation or to
    /// decode the pictures is kept and met by each start as
    /// [`LoopSource::start`] describes. Call it once per process: each
    /// source made keeps another reader watch. Reader demand is off
    /// ([`Gate::with_reader_demand`] turns it on).
    pub fn new(paths: Option<Paths>, artwork: Result<BundledArtwork, StageError>) -> RealSource {
        let access = access_handle_for(
            SystemCapture,
            Arc::default(),
            Arc::new(AtomicBool::new(true)),
        );
        gated(garim_vcam::system_driver_setup(), access, paths, artwork)
    }

    /// [`RealSource::new`] for a start WITHOUT a window that a reader of
    /// Garim Camera caused (ADR-0012 item 2). Its driver setup
    /// (`garim_vcam::camera_start_driver_setup`) reads the extension's
    /// state and never replaces the extension at launch, so a meeting app
    /// that reads the installed one keeps it. Camera access is read and
    /// never asked at a loop start (no system prompt from a Garim nobody
    /// sees): an undetermined or refused status fails the start with the
    /// permission error, until [`AccessHandle::allow_asking_at_start`] on
    /// its handle ([`Gate::access_handle`]). The handle's own
    /// [`AccessHandle::request`] asks as in any Garim. Everything else,
    /// failures included, as [`RealSource::new`]; call one of the two
    /// once per process.
    pub fn for_camera_start(
        paths: Option<Paths>,
        artwork: Result<BundledArtwork, StageError>,
    ) -> RealSource {
        let access = access_handle_for(
            SystemCapture,
            Arc::default(),
            Arc::new(AtomicBool::new(true)),
        )
        .without_asking_on_start();
        gated(
            garim_vcam::camera_start_driver_setup(),
            access,
            paths,
            artwork,
        )
    }
}

/// The real source behind its gate, with `setup` and `access`: the body of
/// [`RealSource::new`] and [`RealSource::for_camera_start`].
fn gated(
    setup: DriverSetupHandle,
    access: AccessHandle,
    paths: Option<Paths>,
    artwork: Result<BundledArtwork, StageError>,
) -> RealSource {
    let whole_frame_picture = artwork.as_ref().is_ok_and(BundledArtwork::has_background);
    let (follow, shared) = (setup.clone(), access.clone());
    Gate::from_parts(
        setup,
        whole_frame_picture,
        access,
        move || open_real(paths, artwork, &follow, &shared),
        |source, on| source.reader_demand = on,
    )
}

/// The real source: the detector's, landmarks' and background model's
/// files at `paths` (named only: nothing here opens them), the
/// decoded `artwork`, the grants of `access`, and the process's reader
/// watch where this system has one, which `setup` follows from now on.
fn open_real(
    paths: Option<Paths>,
    artwork: Result<BundledArtwork, StageError>,
    setup: &DriverSetupHandle,
    access: &AccessHandle,
) -> SystemSource {
    let paths = paths.map_or_else(install::installed, Ok);
    let landmarks = paths.as_ref().ok().and_then(install::landmark_source);
    let segmenter = paths.as_ref().ok().and_then(install::segmenter_source);
    let multiclass = paths.as_ref().ok().and_then(install::multiclass_source);
    // One look at the multiclass file's presence, here, once per source:
    // no read and no hash (the factory checks the bytes at the build).
    let start = paths
        .as_ref()
        .map_or(SegmenterKind::Landscape, install::segmenter_start);
    let detector = paths.map(install::detector_source);
    let make_camera: MakeSystemCamera = garim_vcam::system_camera;
    let mut source = Source::from_parts(SystemCapture, detector, artwork, make_camera)
        .sharing_grants_with(access);
    source.landmarks = landmarks;
    source.segmenter = segmenter;
    source.multiclass = multiclass;
    source.segmenter_choice = Arc::new(SegmenterChoice::new(start));
    match garim_vcam::system_reader_watch() {
        // One per process, and kept until exit by the watch's own
        // contract, so leaking loses nothing; it also means the watch's
        // drop, which can block behind a look, never runs on the window's
        // or the keeper's thread.
        Some(watch) => {
            let watch: &'static ReaderWatch = Box::leak(Box::new(watch));
            // Made once the setup's snapshot says the camera system may be,
            // as `follow_watch` asks. When that came from a clock exit the
            // step may not have ended here; accepted: the driver may then
            // never see the replaced camera listed, which is the truth of
            // this process.
            setup.follow_watch(watch);
            source.with_reader_watch(watch)
        }
        None => source,
    }
}

impl<C, V, M> LoopSource for Source<C, M>
where
    C: Capture + Send,
    C::Camera: Send + 'static,
    V: VirtualCamera + 'static,
    M: Fn(FrameSize) -> Result<V, StageError> + Send + Clone + 'static,
{
    /// [`LoopSource::start_while`] with a question that always says yes.
    ///
    /// # Errors
    ///
    /// As `start_while`, less the give-up.
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        self.start_while(settings, &|| true)
    }

    /// Checks the detector's files, runs the source's detector check, asks
    /// for camera access, opens the camera of the stored choice with one
    /// consumer at 1280x720 and 30 fps, and starts the loop with the
    /// preview on. With `CameraChoice::Automatic` that is the default
    /// camera, opened with `WhenGone::OpenDefault`; with a chosen camera it
    /// is that camera, opened with `WhenGone::NotFound` and only when a
    /// listing made now holds both its id and its name. The
    /// loop's `reopen` is the camera system's reopen handle for that
    /// camera (`Capture::reopener`), and its `reopening` the same
    /// handle's "a reopen is under way"; both `None` where it has none.
    ///
    /// Asks `wanted` directly before it asks for camera access (a start
    /// nobody wants raises no system prompt), before it lists, and before
    /// the open, and hands it to `Capture::open_while`, which may ask while
    /// the open waits. Nothing is asked after the open returned: from there
    /// the start goes on to its end. A start that fails after its open
    /// returned drops its camera; a capture process that camera leaves is
    /// reported by [`LoopSource::left_behind`].
    ///
    /// # Errors
    ///
    /// [`GIVEN_UP`] (capture `Other`) when `wanted` says no at one of the
    /// source's own asks; the capture's error when it says no inside
    /// `open_while`. Before any camera opens: the detector source's error, or stage
    /// `Detect`, `Fatal`, when the runtime library or the model is not a
    /// file or the library's path is not absolute; the detector check's
    /// error; capture `Permission` (`WaitForUser`) when camera access is
    /// pending or refused, before any device is listed
    /// ([`Source::access_state`]); the device list's error; capture
    /// `NoCamera` when no camera is listed under `Automatic`; capture
    /// `NotFound` when a chosen camera's id and name are not both in the
    /// listing, an empty listing included. After: the camera's `open_while`
    /// error, capture `NotFound` when the listed camera is gone at `open`;
    /// capture `Other`, `Fatal`, when the backend hands back no receiver;
    /// `Pipeline::start`'s error.
    /// The camera opened is closed before an error is returned.
    fn start_while(
        &mut self,
        settings: pipeline::Settings,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Started, StageError> {
        let detector = self.detector.clone()?;
        check_files(&detector)?;
        (self.check_detector)(&detector)?;
        still_wanted(wanted)?;
        self.ask_access()?;
        let size = FrameSize::new(WIDTH, HEIGHT).map_err(|_| SIZE_REFUSED)?;
        still_wanted(wanted)?;
        let (device, when_gone) = self.camera_to_open()?;
        let request = CaptureRequest {
            output_size: size,
            fps: FPS,
            consumers: NonZeroU8::MIN,
            when_gone,
        };
        still_wanted(wanted)?;
        // A local until it moves into `Started`: every return below drops,
        // and so closes, it.
        let (camera, receivers) = self.capture.open_while(&device, request, wanted)?;
        let (reopen, reopening) = self
            .capture
            .reopener(&camera)
            .map(|reopener| (reopener.ask, reopener.reopening))
            .unzip();
        let receiver = receivers.into_iter().next().ok_or(NO_RECEIVER)?;
        let slot = Arc::new(OnceLock::new());
        let pipeline = Pipeline::start(
            receiver,
            size,
            camera_maker(self.make_camera.clone(), size, Arc::clone(&slot)),
            yunet_factory(detector),
            landmark_factory_or_none(self.landmarks.clone()),
            landscape_factory(self.segmenter.clone()),
            pipeline::SegmenterSide::with_preparation(
                Arc::clone(&self.segmenter_choice),
                Arc::clone(&self.preparing),
                multiclass_preparation(self.segmenter.as_ref(), self.multiclass.clone()),
            ),
            pipeline::MaskReady::new(),
            cover_factory(self.artwork.clone(), size),
            settings,
            self.limits,
            PolicyConfig::default(),
            Arc::new(garim_capture::capture_now),
            Preview::On,
        )?;
        Ok(Started {
            pipeline,
            signals: Arc::new(SlotSignals {
                slot,
                watch: self.watch,
            }),
            camera: Box::new(camera),
            reopen: reopen.map(|ask| {
                Box::new(move |cause| ask(reopen_cause(cause))) as Box<dyn FnMut(RetryCause) + Send>
            }),
            reopening,
        })
    }

    /// The camera system's `Capture::left_behind`: the end of every
    /// capture process its opens and dropped cameras left that has not
    /// exited; `None` for a system that opens in this process. Never
    /// blocks.
    fn left_behind(&mut self, now: Instant) -> Option<Box<dyn Ending>> {
        self.capture.left_behind(now)
    }

    /// Raises two retries. `Permission`, once per answer to an access
    /// question a start left pending, `true` or `false` alike
    /// ([`Source::on_access_answered`]); never for a state a start read
    /// itself. `Device`, once per camera the camera system reports as
    /// arrived (`Capture::on_arrival`), on the system's thread; a backend
    /// that cannot tell reports none. A second `attach` replaces both.
    fn attach(&mut self, retry: RetryHandle) {
        let arrived = retry.clone();
        self.capture
            .on_arrival(Box::new(move || arrived.retry(RetryCause::Device)));
        self.on_access_answered(Arc::new(move || retry.retry(RetryCause::Permission)));
    }

    /// [`Source::access_state`].
    fn access(&self) -> Option<Access> {
        self.access_state()
    }

    /// The watch's count, with reader demand on and a watch given; `None`
    /// otherwise, with no status read. A source that answers `Some` always
    /// does: the guard below answers `Some(Unknown)`, never `None`.
    ///
    /// Guard: a count `Known(n > 0)` reads `Unknown` unless camera access is
    /// known to be granted, because a start for a reader asks for access,
    /// and on a system that has not decided that question the request
    /// raises its camera prompt with no Garim window on screen. ADR-0012's
    /// amendment on a reader's demand leaves to the maintainer whether
    /// that may happen; until they answer, a reader starts nothing before
    /// access is granted, and the prompt appears only from the window's
    /// own start. Known to be granted: at the count's arrival (it enters
    /// `Known(n > 0)` from zero, unknown or the first look) the source
    /// notes its grant count and then reads `Capture::access_status`
    /// once, which never asks; while the count stands it passes if that
    /// read said `Granted` or a grant came after it (a start's request,
    /// or the answer to the window's prompt). A grant from before the
    /// arrival does not pass it, so a permission reset, or any change made
    /// in the system's settings, is seen at the next arrival. Until then a
    /// start for a count that stands may still ask, and so raise the
    /// prompt with no window: a reset of the permission while a reader is
    /// present is the one case this guard does not cover (ADR-0012 names
    /// it). `Known(0)` and `Unknown` pass untouched and read nothing.
    /// One status read per arrival, never a poll: the read may be costly
    /// on some systems (ADR-0012, the amendment on a reader's demand).
    ///
    /// Never blocks beyond `ReaderWatch::readers` and one
    /// `access_status` call; allocates nothing.
    fn readers(&self) -> Option<ReaderCount> {
        self.watch
            .filter(|_| self.reader_demand)
            .map(|watch| self.guarded(watch.readers()))
    }

    /// Stores the choice for the next start; opens and lists nothing.
    fn set_camera(&mut self, camera: &CameraChoice) {
        self.camera = camera.clone();
    }

    /// The cameras, only while `Capture::access_status` says `Granted` (read
    /// now, never asked; not the source's word from its last start), and
    /// with the system's default only when two or more are listed: with one
    /// or none there is nothing a default could differ from. Access granted
    /// and no camera: an empty list. A failing default leaves the entries
    /// with no default. A failing listing, a `Fatal` one included, is
    /// `None` on purpose: the next start meets the same error and reports
    /// it through the keeper's row.
    ///
    /// Runs on the keeper's thread, possibly while a loop runs. With two or
    /// more cameras it lists up to twice (the backend's default may list
    /// again); on Windows each listing is bounded at 10 s.
    fn cameras(&self) -> Option<Listing> {
        if self.capture.access_status() != Access::Granted {
            return None;
        }
        let entries = self.capture.devices().ok()?;
        let default = if entries.len() >= 2 {
            self.capture.default_device().ok().flatten()
        } else {
            None
        };
        Some(Listing { entries, default })
    }
}

impl<C: Capture, M> Source<C, M> {
    /// The camera a start opens for the stored choice, and what a reopen
    /// does when that camera is gone. A chosen camera is opened only when
    /// the listing made now holds an entry with BOTH its id and its name;
    /// otherwise this fails `NotFound` and nothing is opened: no default,
    /// no first entry. The name is matched exactly as the system lists it,
    /// so a choice must carry the listed name, never the window's label
    /// (cut, or numbered for a repeated name), or it would never open. A
    /// camera renamed, or named again in another system language, must be
    /// chosen again.
    fn camera_to_open(&self) -> Result<(DeviceId, WhenGone), StageError> {
        match &self.camera {
            CameraChoice::Automatic => {
                let device = self
                    .capture
                    .default_device()?
                    .ok_or(StageError::capture(CaptureErrorKind::NoCamera))?;
                Ok((device, WhenGone::OpenDefault))
            }
            CameraChoice::Chosen { id, name } => {
                let listed = self.capture.devices()?;
                if listed
                    .iter()
                    .any(|device| device.id == *id && device.name == *name)
                {
                    Ok((id.clone(), WhenGone::NotFound))
                } else {
                    Err(StageError::capture(CaptureErrorKind::NotFound))
                }
            }
        }
    }

    /// `count` through the guard [`LoopSource::readers`] describes.
    ///
    /// The edge state is touched only by this function, which runs on the
    /// keeper's thread; it is atomic so that `&self` can change it with no
    /// lock.
    /// `grants` is written by an answer's callback on any thread, so it is
    /// read `SeqCst`; a grant landing between the note and the status read
    /// counts as after the arrival, which is safe: it is a real grant.
    fn guarded(&self, count: ReaderCount) -> ReaderCount {
        if !matches!(count, ReaderCount::Known(n) if n > 0) {
            self.edge.store(EDGE_NONE, Ordering::Relaxed);
            return count;
        }
        let mut edge = self.edge.load(Ordering::Relaxed);
        if edge == EDGE_NONE {
            // Note first, then read (see above). No test can show this
            // order: the scripted access cannot answer during a status
            // read, so it is kept by review.
            self.grants_at_edge
                .store(self.grants.load(Ordering::SeqCst), Ordering::Relaxed);
            edge = if self.capture.access_status() == Access::Granted {
                EDGE_GRANTED
            } else {
                EDGE_NOT_GRANTED
            };
            self.edge.store(edge, Ordering::Relaxed);
        }
        let granted_since =
            self.grants.load(Ordering::SeqCst) != self.grants_at_edge.load(Ordering::Relaxed);
        if edge == EDGE_GRANTED || granted_since {
            count
        } else {
            ReaderCount::Unknown
        }
    }
}

/// The keeper's cause as the capture crate names it.
fn reopen_cause(cause: RetryCause) -> ReopenCause {
    match cause {
        RetryCause::Permission => ReopenCause::Permission,
        RetryCause::Device => ReopenCause::Device,
        RetryCause::User => ReopenCause::User,
    }
}

/// Both of the detector's paths are files, and the library's is absolute
/// (ADR-0019 loads it by absolute path only; the model's path may be
/// relative). A file check only: what the files hold is checked when the
/// loop loads them.
fn check_files(detector: &DetectorSource) -> Result<(), StageError> {
    let library = &detector.runtime_library;
    if library.is_absolute() && library.is_file() && detector.model.is_file() {
        Ok(())
    } else {
        // No path is logged: under a home directory it holds the user's name.
        tracing::error!("the ONNX Runtime library or the face model is not a file");
        Err(DETECT_FATAL)
    }
}

/// The real detector check: builds the detector from `source` once, as the
/// pipeline will, and drops it.
///
/// Costs one ONNX Runtime session build and one read and hash of the model
/// (about 230 kB) per start, on the caller's thread (the keeper's). The
/// runtime stays loaded for the process once it has loaded, so the
/// pipeline's own build, which still happens on its inference thread,
/// does not load it again. A runtime that failed to load is not
/// remembered, so a later start checks again.
///
/// # Errors
///
/// Stage `Detect`, `Fatal`, when the runtime library does not load, the
/// model cannot be read or does not match its digest, or the detector
/// cannot be built from it (`yunet_factory`).
pub fn detector_builds(source: &DetectorSource) -> Result<(), StageError> {
    yunet_factory(source.clone())().map(drop)
}

/// The loop's `make_camera`: runs on the output thread, makes the transport
/// and puts its signals in `slot` for [`SlotSignals`].
fn camera_maker<V, M>(
    make: M,
    size: FrameSize,
    slot: Arc<OnceLock<Signals>>,
) -> impl FnOnce() -> Result<V, StageError> + Send + 'static
where
    V: VirtualCamera,
    M: Fn(FrameSize) -> Result<V, StageError> + Send + 'static,
{
    move || {
        let camera = make(size)?;
        // One loop, one call: the slot is empty here.
        let _ = slot.set(camera.signals());
        Ok(camera)
    }
}

/// The loop's signals. Before the output thread made the transport (and
/// when it was never made): `Unknown` readers and the session
/// `NotStarted`. After: the transport's session; `Known(0)` readers while
/// the driver is absent, `Unknown` while the transport feeds nothing, and
/// otherwise the count from the process's reader watch where one was
/// given, the one source of the count for the host's decisions (ADR-0012,
/// amendment of 2026-12-02), else the transport's.
struct SlotSignals {
    slot: Arc<OnceLock<Signals>>,
    watch: Option<&'static ReaderWatch>,
}

impl LoopSignals for SlotSignals {
    fn readers(&self) -> ReaderCount {
        let Some(signals) = self.slot.get() else {
            // A loop still starting is not kept by a reader.
            return ReaderCount::Unknown;
        };
        if signals.session() == SessionState::DriverAbsent {
            // No driver, so nobody reads; this keeps the window's "Garim
            // Camera missing" row rather than reading the watch's `Unknown`.
            return ReaderCount::Known(0);
        }
        if matches!(
            signals.session(),
            SessionState::NotFeeding | SessionState::NotStarted
        ) {
            // A loop that feeds nothing is not kept by a reader, as the
            // transports report `Unknown` here themselves. With reader
            // demand on, the keeper gives such a loop its start allowance
            // instead (ADR-0012, amendment on a reader's demand).
            return ReaderCount::Unknown;
        }
        self.watch
            .map_or_else(|| signals.readers(), ReaderWatch::readers)
    }

    fn session(&self) -> SessionState {
        self.slot
            .get()
            .map_or(SessionState::NotStarted, Signals::session)
    }

    /// True only for a known count above zero. The keeper asks it only of a
    /// source with no reader demand ([`Source::with_reader_demand`] off):
    /// there, with the window hidden, one `Unknown` reading stops the loop,
    /// and nothing starts it again until the window is shown, since a
    /// stopped loop has no signals. With reader demand on the keeper reads
    /// the watch itself, stops a loop on an unknown count and starts it
    /// again when the count is known above zero (ADR-0012, amendment on a
    /// reader's demand).
    fn keeps_loop(&self) -> bool {
        matches!(self.readers(), ReaderCount::Known(count) if count > 0)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use garim_core::{Recovery, Stage, StageError};
    use garim_vision::DetectionRule;

    use std::time::Duration;

    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
    use std::sync::{Arc, OnceLock};

    use garim_capture::Access;

    use super::{AccessHandle, HELD_OPEN, LIMITS, Source, detector_builds};
    use crate::install::YUNET_SHA256;
    use crate::pipeline::{DetectorSource, Limits};

    /// An absolute path to a file that is not a library, as `garim-vision`'s
    /// runtime tests use.
    fn not_a_library() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")
    }

    #[test]
    fn the_real_check_reports_a_runtime_that_will_not_load() {
        let source = DetectorSource {
            runtime_library: not_a_library(),
            model: Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../models/yunet/face_detection_yunet_2023mar.onnx"),
            model_sha256: YUNET_SHA256,
            rule: DetectionRule::default(),
        };
        let expected = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Fatal,
        };
        assert_eq!(detector_builds(&source), Err(expected));
    }

    /// `Limits` has no `PartialEq`, so the two fields are compared.
    #[test]
    fn a_source_has_the_products_limits_unless_told() {
        let source = Source::from_parts(
            garim_capture::fake::FakeCapture::new(),
            Err(super::SIZE_REFUSED),
            Err(super::SIZE_REFUSED),
            (),
        );
        assert_eq!(source.limits.capture_timeout, LIMITS.capture_timeout);
        assert_eq!(source.limits.output_limit, LIMITS.output_limit);
        let given = Limits {
            capture_timeout: Duration::from_secs(3),
            output_limit: Duration::from_secs(7),
        };
        let source = source.with_limits(given);
        assert_eq!(source.limits.capture_timeout, given.capture_timeout);
        assert_eq!(source.limits.output_limit, given.output_limit);
    }

    /// The macOS camera extension's placeholder time-out, in nanoseconds,
    /// from the one line of `FramePolicy.swift` that declares it. `lines`
    /// takes LF and CRLF alike.
    fn extension_timeout(source: &str) -> u64 {
        let found: Vec<&str> = source
            .lines()
            .filter(|line| line.contains("static let timeout: UInt64 ="))
            .collect();
        assert_eq!(found.len(), 1, "timeout lines: {found:?}");
        let (_, value) = found[0].rsplit_once('=').unwrap();
        value.trim().replace('_', "").parse().unwrap()
    }

    #[test]
    fn contract_the_timeout_line_is_read_alike_from_lf_and_crlf_text() {
        let lf = "enum P {\n    public static let timeout: UInt64 = 1_000\n}\n";
        assert_eq!(extension_timeout(lf), 1000);
        assert_eq!(extension_timeout(&lf.replace('\n', "\r\n")), 1000);
    }

    /// Contract item 7 with the macOS camera extension, which an app update
    /// may leave installed at an older version (ADR-0019, amendment of
    /// 2026-12-16): the extension shows its placeholder when no frame came
    /// within its time-out. Proved here: the output limit does not exceed
    /// that time-out, and the re-send interval (`Limits::refresh`) is under
    /// half of it, the margin the pipeline's own tests pin against the
    /// output limit. Not covered: the time the system takes to wake the
    /// loop, which comes on top of the output limit.
    #[test]
    fn contract_the_output_limit_is_within_the_extensions_timeout() {
        let timeout = Duration::from_nanos(extension_timeout(include_str!(
            "../../../platform/macos/CameraExtension/FramePolicy.swift"
        )));
        assert!(LIMITS.output_limit <= timeout);
        assert!(LIMITS.refresh() < timeout / 2);
    }

    /// A held handle over a pending question whose asker counts its calls.
    /// On the first status read, if `open_inside_status`, the handle in
    /// the returned slot is opened: `open` then lands between `request`'s
    /// status read and its exchange on `held`.
    fn held_handle(open_inside_status: bool) -> (Arc<OnceLock<AccessHandle>>, Arc<AtomicUsize>) {
        let slot: Arc<OnceLock<AccessHandle>> = Arc::default();
        let asked = Arc::new(AtomicUsize::new(0));
        let (opener, first) = (Arc::clone(&slot), AtomicBool::new(true));
        let counter = Arc::clone(&asked);
        let handle = AccessHandle {
            status: Arc::new(move || {
                if open_inside_status
                    && first.swap(false, Ordering::SeqCst)
                    && let Some(handle) = opener.get()
                {
                    handle.open();
                }
                Access::Pending
            }),
            request: Arc::new(move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
                Access::Pending
            }),
            grants: Arc::default(),
            in_flight: Arc::default(),
            wake: Arc::default(),
            held: Arc::new(AtomicU8::new(HELD_OPEN)),
            asks_on_start: Arc::new(AtomicBool::new(true)),
        };
        handle.hold();
        let _ = slot.set(handle);
        (slot, asked)
    }

    /// The gate's retry after a held start is `User` because the keeper
    /// re-arms an `Output` error for that cause only.
    #[test]
    fn a_held_start_is_rearmed_by_the_user_only() {
        use crate::keeper::{RetryCause, rearms};
        assert!(rearms(&super::HELD, RetryCause::User));
        assert!(!rearms(&super::HELD, RetryCause::Device));
        assert!(!rearms(&super::HELD, RetryCause::Permission));
    }

    #[test]
    fn an_open_between_the_status_read_and_the_exchange_leaves_one_request() {
        let (slot, asked) = held_handle(true);
        let handle = slot.get().unwrap();
        // The open inside the status read is the gate's one open.
        handle.request();
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_request_remembered_and_then_opened_is_made_once() {
        let (slot, asked) = held_handle(false);
        let handle = slot.get().unwrap();
        handle.request();
        assert_eq!(asked.load(Ordering::SeqCst), 0, "remembered");
        handle.open();
        handle.open();
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    /// Camera access not asked yet, the gate held from its making, and the
    /// driver saying after it that the camera system may be made (its
    /// launch step ended and the extension in place): the keeper's next
    /// `readers()` makes the source, once, and asks the system for
    /// nothing. The setup guide's Garim Camera step relies on this: the
    /// source, and with it the reader watch, is made without waiting for
    /// camera access.
    #[test]
    fn readers_after_the_launch_step_makes_the_source_once_and_asks_no_access() {
        use crate::keeper::LoopSource;
        let refused = StageError {
            stage: Stage::Output,
            recovery: Recovery::Fatal,
        };
        let (handle, control) = garim_vcam::fake::driver_setup();
        control.set_may_open(false);
        control.set_in_place(false);
        let capture = garim_capture::fake::FakeCapture::new();
        let script = capture.access();
        script.set(Access::Pending);
        let made = Arc::new(AtomicUsize::new(0));
        let (counter, for_make) = (Arc::clone(&made), capture.clone());
        let make = move || {
            counter.fetch_add(1, Ordering::SeqCst);
            let no_camera = move |_| Err::<garim_vcam::fake::FakeCamera, _>(refused);
            Source::from_parts(for_make, Err(refused), Err(refused), no_camera)
        };
        let held = Source::from_parts(capture, Err(refused), Err(refused), ());
        let gate = super::Gate::from_parts(handle, false, held.access_handle(), make, |_, _| {});
        assert_eq!(made.load(Ordering::SeqCst), 0, "made while held");
        assert!(gate.readers().is_none());
        assert_eq!(made.load(Ordering::SeqCst), 0, "readers made it while held");
        control.end_step();
        control.set_in_place(true);
        control.set_may_open(true);
        let _ = gate.readers();
        assert_eq!(made.load(Ordering::SeqCst), 1);
        let _ = gate.readers();
        assert_eq!(made.load(Ordering::SeqCst), 1, "made again");
        assert_eq!(script.requests(), 0, "camera access was asked");
    }

    /// The body of `fn <name>(` in `source`: from its line to the first
    /// line that closes a method of an `impl` block. CRLF text is read as LF.
    fn method_body(source: &str, name: &str) -> String {
        let source = source.replace("\r\n", "\n");
        let head = format!("pub fn {name}(");
        let lines: Vec<&str> = source
            .lines()
            .skip_while(|line| !line.contains(&head))
            .collect();
        assert!(!lines.is_empty(), "no `{head}`");
        let end = lines.iter().position(|line| *line == "    }").unwrap();
        lines[..=end].join("\n")
    }

    #[test]
    fn contract_a_method_body_is_read_alike_from_lf_and_crlf_text() {
        let lf =
            "impl A {\n    pub fn one(x: u8) {\n        two();\n    }\n    pub fn three() {}\n}\n";
        for text in [lf.to_owned(), lf.replace('\n', "\r\n")] {
            let body = method_body(&text, "one");
            assert!(body.contains("two()") && !body.contains("three"), "{body}");
        }
    }

    /// ADR-0012 item 2: a start that a reader of Garim Camera caused never
    /// replaces the extension at launch and never asks for camera access
    /// at a loop start; a start with a window keeps the submitting setup.
    #[test]
    fn the_camera_start_source_asks_for_the_reading_only_setup() {
        let source = include_str!("source.rs");
        let camera = method_body(source, "for_camera_start");
        assert!(camera.contains("camera_start_driver_setup"), "{camera}");
        assert!(!camera.contains("system_driver_setup"), "{camera}");
        assert!(camera.contains("without_asking_on_start"), "{camera}");
        let window = method_body(source, "new");
        assert!(window.contains("system_driver_setup"), "{window}");
        assert!(!window.contains("camera_start_driver_setup"), "{window}");
        assert!(!window.contains("without_asking_on_start"), "{window}");
    }

    type NoCamera = fn(garim_core::FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError>;

    /// A source over `capture` whose start reaches the access question:
    /// its detector files pass the file check and no detector is built.
    fn asking_source(
        capture: garim_capture::fake::FakeCapture,
    ) -> Source<garim_capture::fake::FakeCapture, NoCamera> {
        const REFUSED: StageError = StageError {
            stage: Stage::Output,
            recovery: Recovery::Fatal,
        };
        let files = DetectorSource {
            runtime_library: not_a_library(),
            model: not_a_library(),
            model_sha256: YUNET_SHA256,
            rule: DetectionRule::default(),
        };
        let no_camera: NoCamera = |_| Err(REFUSED);
        Source::from_parts(capture, Ok(files), Err(REFUSED), no_camera).without_detector_check()
    }

    fn start_of(
        source: &mut Source<garim_capture::fake::FakeCapture, NoCamera>,
    ) -> Result<(), StageError> {
        use crate::keeper::LoopSource;
        source
            .start(crate::settings::UserSettings::default().pipeline(false))
            .map(drop)
    }

    const PERMISSION: StageError = StageError::capture(garim_core::CaptureErrorKind::Permission);

    /// A camera start's source: the handle made first, without asking at
    /// a loop start, and the source made after it and sharing it, as
    /// `RealSource::for_camera_start` makes them.
    fn camera_start(
        access: Access,
    ) -> (
        Source<garim_capture::fake::FakeCapture, NoCamera>,
        AccessHandle,
        garim_capture::fake::FakeAccess,
    ) {
        let capture = garim_capture::fake::FakeCapture::new();
        let script = capture.access();
        script.set(access);
        let handle = asking_source(capture.clone())
            .access_handle()
            .without_asking_on_start();
        let source = asking_source(capture).sharing_grants_with(&handle);
        (source, handle, script)
    }

    #[test]
    fn a_camera_start_reads_access_and_never_asks_at_a_loop_start() {
        let (mut source, _handle, script) = camera_start(Access::Pending);
        assert_eq!(start_of(&mut source), Err(PERMISSION));
        assert_eq!(script.requests(), 0, "camera access was asked");
        assert_ne!(source.access_state(), Some(Access::Pending));
    }

    #[test]
    fn a_refused_status_is_stored_as_refused_without_asking() {
        let (mut source, _handle, script) = camera_start(Access::Refused);
        assert_eq!(start_of(&mut source), Err(PERMISSION));
        assert_eq!(script.requests(), 0, "camera access was asked");
        assert_eq!(source.access_state(), Some(Access::Refused));
    }

    /// A read grant is a grant: stored, and counted for the reader guard,
    /// as the asked-and-granted start does.
    #[test]
    fn a_camera_start_that_reads_granted_stores_and_counts_the_grant() {
        let (mut source, handle, script) = camera_start(Access::Granted);
        let _ = start_of(&mut source);
        assert_eq!(script.requests(), 0, "camera access was asked");
        assert_eq!(source.access_state(), Some(Access::Granted));
        assert_eq!(handle.grants.load(Ordering::SeqCst), 1);
    }

    /// An undetermined status read leaves no earlier answer standing, and
    /// is not stored as `Pending` either: no dialog exists.
    #[test]
    fn a_camera_start_that_reads_undetermined_clears_an_earlier_answer() {
        let (mut source, _handle, script) = camera_start(Access::Refused);
        assert_eq!(start_of(&mut source), Err(PERMISSION));
        script.set(Access::Pending);
        assert_eq!(start_of(&mut source), Err(PERMISSION));
        assert_eq!(source.access_state(), None);
    }

    #[test]
    fn a_camera_start_asks_once_asking_is_allowed() {
        let (mut source, original, script) = camera_start(Access::Pending);
        // The window's copy, taken after the builder and used once the
        // source is made: a builder that put a new flag in place of the
        // shared one would leave this one unseen.
        original.clone().allow_asking_at_start();
        assert_eq!(start_of(&mut source), Err(PERMISSION));
        assert_eq!(script.requests(), 1);
    }

    #[test]
    fn a_window_start_asks_at_a_loop_start_as_before() {
        let capture = garim_capture::fake::FakeCapture::new();
        let script = capture.access();
        script.set(Access::Pending);
        let handle = asking_source(capture.clone()).access_handle();
        let mut source = asking_source(capture).sharing_grants_with(&handle);
        assert_eq!(start_of(&mut source), Err(PERMISSION));
        assert_eq!(script.requests(), 1);
        assert_eq!(source.access_state(), Some(Access::Pending));
    }

    /// The keeper's test of the same name, over this file: no log call here
    /// formats a device, a choice or a list. The marker is built with
    /// `concat!` so this test's own text is not read as a call.
    #[test]
    fn source_no_log_line_formats_a_device_or_a_choice() {
        let source = include_str!("source.rs");
        let marker = concat!("tracing", "::");
        assert!(
            !source.lines().any(|line| {
                let words = line.split(|c: char| !(c.is_alphanumeric() || c == '_'));
                words.into_iter().any(|word| word == "use") && line.contains(marker)
            }),
            "the tracing macros are imported: a call could lack the path"
        );
        for call in source.split(marker).skip(1) {
            let call = call.split(';').next().unwrap_or_default();
            assert!(!call.contains('{'), "a log call formats inline: {call}");
            let code = call
                .split('"')
                .step_by(2)
                .collect::<String>()
                .to_lowercase();
            for word in ["camera", "choice", "listing", "entries", "deviceid"] {
                assert!(!code.contains(word), "a log call names `{word}`: {call}");
            }
            let identifiers = code.split(|c: char| !(c.is_alphanumeric() || c == '_'));
            for identifier in identifiers {
                let short = [
                    "name",
                    "label",
                    "entry",
                    "device",
                    "devices",
                    "listed",
                    "default",
                    "started_on",
                    "id",
                ];
                assert!(
                    !short.contains(&identifier),
                    "a log call names `{identifier}`: {call}"
                );
            }
        }
    }
}
