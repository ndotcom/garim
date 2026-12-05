// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame loop: an inference thread and an output thread between one
//! camera receiver and one virtual camera.
//!
//! The inference thread takes each frame, detects, tracks and decides its
//! [`CoverPlan`](garim_core::CoverPlan), and hands the frame **together
//! with its own plan** to the output thread through a one-slot mailbox in
//! which the newest pair replaces a waiting one. The output thread composes
//! that frame with that plan and nothing else, so a cover is drawn where
//! the face was in the very frame that is sent. MediaPipe does the same
//! (`face_detection_mobile_gpu.pbtxt` draws on the throttled input stream;
//! `synchronization.md`: packets with one timestamp are processed
//! together), as does deface (`deface.py`, detect then cover the same
//! frame); `docs/roadmap.md`, section 9, P2.1. The output rate is the
//! inference rate.
//!
//! Invariants:
//! - every error and panic on either thread ends in the neutral frame,
//!   never the camera picture (ADR-0004): a capture error travels with its
//!   pair and is sent neutral at once, before any age is judged; a pair
//!   older than its limit in capture time ([`Limits::hold_bound`], or
//!   [`Limits::output_limit`] for a pair of the freeze setting or one
//!   planned under other settings) is not sent;
//! - while no pair comes, the output thread sends the last frame it sent
//!   again, unchanged, every [`Limits::refresh`], until that frame is older
//!   than [`Limits::hold_bound`] by its capture; then the neutral frame.
//!   It does not hold the kept frame of the freeze setting, a frame drawn
//!   under other settings than those current, or anything across an error,
//!   a panic, a restart, a start of the transport or a change of settings:
//!   then the neutral frame comes at the latest [`Limits::output_limit`]
//!   after the last attempt to send. What may be sent again is the
//!   transport's to say (`VirtualCamera::resend`): only a frame whose own
//!   send ended `Sent`;
//! - no `Instant` is read: ages are measured with the injected [`Clock`],
//!   the sleep-counting capture clock in production (ADR-0017);
//! - after start the loop allocates nothing per frame in Garim's code: the
//!   three plans are made once and only move between the threads;
//! - no lock is held across `detect`, a cover or a send; no frame, rect or
//!   landmark is logged.

mod handoff;
mod inference;
mod landmarks;
mod output;
mod preview;
mod status;
mod yunet;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use garim_capture::FrameReceiver;
use garim_core::{
    CaptureTime, Cover, CoverMargin, CoverPlan, CoverPolicy, FaceLostSetting, FaceTrack, Frame,
    FrameSize, MESH_POINTS, MeshPoint, PolicyConfig, Recovery, Stage, StageError,
};
use garim_render::RenderSettings;
use garim_vcam::VirtualCamera;
use garim_vision::{Detection, LandmarkCrop};

use crate::platform::{self, LoopThread};
use handoff::Slot;
pub use landmarks::{LandmarkSource, landmark_factory, landmark_factory_or_none};
use preview::PreviewTap;
pub use preview::{Preview, PreviewImage, PreviewReader, PreviewStop};
pub use status::{InferenceState, Status, Timing};
pub use yunet::{DetectorSource, yunet_factory};

/// What the inference thread runs on each frame. Implemented by
/// `YunetDetector` (`yunet.rs`).
pub trait Detect {
    /// The faces found in `frame`. An `Err` is never read as "no face": the
    /// frame goes neutral and the tracker is not updated. A `Restart` or
    /// `Fatal` recovery drops the detector; after `Fatal` none is built
    /// again.
    fn detect(&mut self, frame: &Frame<'_>) -> Result<&[Detection], StageError>;
}

/// The face-landmark model behind the loop, as [`Detect`] is the
/// detector's seam. Implemented by `Landmarker` (`landmarks.rs`). Called
/// only on frames under the health-mask style's hold
/// (`RenderSettings::mask_hold` with `CoverStyle::Mask`).
pub trait Landmarks {
    /// One run on `crop` of `frame`: returns the presence logit and writes
    /// the 478 points into `out`.
    ///
    /// # Errors
    ///
    /// `stage: Pose`, as `garim_vision::Landmarker::landmarks`: `Retry`
    /// sends the neutral frame; `Restart` also drops the landmarker, which
    /// is built again after a capture timeout of capture time; `Fatal`
    /// drops it while the style stays on.
    fn landmarks(
        &mut self,
        frame: &Frame<'_>,
        crop: LandmarkCrop,
        out: &mut [MeshPoint; MESH_POINTS],
    ) -> Result<f32, StageError>;

    /// Called once per frame in which landmarks were followed, after its
    /// runs. Never fails.
    fn frame_done(&mut self);
}

/// Whether a face's mask may be shown: a [`MaskGate`]'s answer for one face
/// in one frame.
// The app's own type; slice S5 (issue #406) replaces it by `garim-vision`'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Readiness {
    /// The mask may stay on this face.
    pub ready: bool,
    /// The mask may be put on this face (stricter than `ready`).
    pub ready_to_start: bool,
}

/// Decides, for one face that has landmarks in this frame, whether its mask
/// may be shown. The inference thread calls it once per such face per
/// frame, after the landmark run and before the policy's plan, with that
/// frame's points; a face the model did not find is not put to it. A gate
/// keeps nothing across frames and logs nothing of what it is given (the
/// points are landmarks: `privacy-invariants.md`). A panic inside it is one
/// of the landmark stage's counted failures.
pub trait MaskGate {
    /// The answer for `track`, whose landmarks in this frame are `points`,
    /// in a frame of `size`.
    fn readiness(
        &self,
        track: &FaceTrack,
        points: &[MeshPoint; MESH_POINTS],
        size: FrameSize,
    ) -> Readiness;
}

/// The gate that masks nothing: every face is answered not ready, and so
/// drawn blurred.
// What the product passes; slice S5 (issue #406) builds the gate that
// replaces it.
pub(crate) struct NotReady;

impl MaskGate for NotReady {
    fn readiness(&self, _: &FaceTrack, _: &[MeshPoint; MESH_POINTS], _: FrameSize) -> Readiness {
        Readiness {
            ready: false,
            ready_to_start: false,
        }
    }
}

/// The sleep-counting capture clock: what "now" is for the late-pair rule.
/// Must read the same clock the capture backend stamps frames with.
pub type Clock = Arc<dyn Fn() -> CaptureTime + Send + Sync>;

/// The user's choices the loop reads once per frame; replaced whole with
/// [`Pipeline::set_settings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// What to send once no face is detected or held.
    pub face_lost: FaceLostSetting,
    /// How far the cover reaches beyond each face box.
    pub margin: CoverMargin,
    /// How the cover draws; a change rebuilds the cover through the
    /// factory given to [`Pipeline::start`].
    pub render: RenderSettings,
}

/// The loop's two time limits, both in real waiting time except where said.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// How long the inference thread waits for each camera frame before it
    /// hands a capture timeout to the output. Also how long it pauses after
    /// a capture error that retrying cannot fix, and the capture time
    /// between two attempts to build a detector that failed with `Restart`.
    pub capture_timeout: Duration,
    /// How long the output thread waits, after its last attempt to send,
    /// for a frame-and-plan before it sends the neutral frame itself, when
    /// it holds no frame it may send again. In capture time, the oldest a
    /// pair that may show a kept frame (one of the freeze setting, or one
    /// whose plan asks to stand), or one planned under other settings than
    /// those current, may be when taken; other pairs may be as old as
    /// [`Limits::hold_bound`].
    ///
    /// The ceiling is the driver's freshness limit of 333 ms (ADR-0011),
    /// so the host's neutral frame arrives before the driver's placeholder.
    /// The floor is a latency: one camera frame period plus conversion, two
    /// detections (a frame may wait one detection in the mailbox, then be
    /// detected) and one compose and send. Below the floor frames go
    /// neutral between camera frames; that is correct, not a fault.
    pub output_limit: Duration,
}

/// The oldest, by capture time, a frame may be when it is sent late or sent
/// again (ADR-0004). Unmeasured: step 0's counts, taken on 2026-12-03 on
/// macOS with the loop's threads raised, one reader on Garim Camera and a
/// load average up to 78, saw no late pair, so they gave no distribution
/// to choose it from; it stands at one second. Unity Capture shows its
/// last frame for 1000 ms, then its error pattern; OBS's Windows virtual
/// camera, akvirtualcamera and
/// v4l2loopback's `sustain_framerate` repeat a frame with no bound; OBS's
/// macOS DAL plugin for 5 s.
pub const HOLD_BOUND: Duration = Duration::from_secs(1);

impl Limits {
    /// The age limit, in capture time from a frame's capture, for sending a
    /// pair late and for sending a frame again: [`HOLD_BOUND`], or
    /// `output_limit` when that is longer, so that no pair the limit allows
    /// is refused.
    pub fn hold_bound(&self) -> Duration {
        HOLD_BOUND.max(self.output_limit)
    }

    /// How long, in real waiting time, after the last attempt to send the
    /// output thread sends the last frame again: 9/20 of `output_limit`
    /// (149.85 ms at 333 ms), about two sends inside the driver's
    /// freshness window. Divided first, so it cannot overflow and stays
    /// under `output_limit` for any value.
    pub fn refresh(&self) -> Duration {
        self.output_limit / 20 * 9
    }
}

/// The running loop. Dropping it stops it as [`Pipeline::stop`] does.
pub struct Pipeline {
    shared: Arc<Shared>,
    output: Option<JoinHandle<()>>,
    inference: Option<JoinHandle<()>>,
    capture_timeout: Duration,
    preview: Option<PreviewReader>,
}

/// The error `start` returns for limits it refuses or a thread it cannot
/// spawn: a host bug or an exhausted system, neither of which retrying fixes.
const START_FAILED: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

impl Pipeline {
    /// Starts the inference and output threads for frames of `size`.
    ///
    /// `receiver` is the camera's one receiver. The output thread calls
    /// `make_camera` and starts the camera; the inference thread calls
    /// `make_detector` and the output thread `make_cover`, each at its
    /// start, after a panic and after a `Restart` error (`make_cover` also
    /// when the render settings change). The inference thread calls
    /// `make_landmarker` only on a frame under the health-mask style's hold
    /// when it has no landmarker: the first such frame, and the first after
    /// a panic or after a `Restart`'s back-off; never again after a `Fatal`
    /// error or the landmark stage's closing while the style stays on, and
    /// never while the hold is off. The inference thread asks `gate` whether
    /// each face with landmarks may be masked, on those frames only (see
    /// [`MaskGate`]). `clock` reads the capture clock.
    /// With [`Preview::On`] the output thread copies the frames it composes
    /// for the reader [`Pipeline::take_preview`] hands out, while that
    /// reader wants them; a frame sent again offers nothing.
    ///
    /// Fails with stage `Output`, `Fatal`, unless `limits.capture_timeout <
    /// limits.output_limit` (so a silent camera becomes a capture error,
    /// which ends a hold, within the output limit of the inference thread's
    /// next read of the capture; while that thread is busy in a long run
    /// nothing reads the capture, and a hold lasts until the run returns or
    /// [`Limits::hold_bound`] passes), when [`Limits::refresh`] is zero,
    /// when the preview's pictures cannot be allocated, and when a thread
    /// cannot be spawned.
    #[expect(
        clippy::too_many_arguments,
        reason = "each factory goes to its own thread; a struct would only rename them"
    )]
    pub fn start<D, L, M, C, V>(
        receiver: FrameReceiver,
        size: FrameSize,
        make_camera: impl FnOnce() -> Result<V, StageError> + Send + 'static,
        make_detector: impl FnMut() -> Result<D, StageError> + Send + 'static,
        make_landmarker: impl FnMut() -> Result<L, StageError> + Send + 'static,
        gate: M,
        make_cover: impl FnMut(RenderSettings) -> Result<C, StageError> + Send + 'static,
        settings: Settings,
        limits: Limits,
        policy: PolicyConfig,
        clock: Clock,
        preview: Preview,
    ) -> Result<Pipeline, StageError>
    where
        D: Detect + 'static,
        L: Landmarks + 'static,
        M: MaskGate + Send + 'static,
        C: Cover + 'static,
        V: VirtualCamera + 'static,
    {
        if limits.capture_timeout >= limits.output_limit || limits.refresh().is_zero() {
            return Err(START_FAILED);
        }
        let (tap, reader) = preview_ends(preview, size)?;
        let [first, second, third] =
            [(); 3].map(|()| CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS));
        let shared = Arc::new(Shared::new(settings, Slot::new([second, third])));
        let mut pipeline = Pipeline {
            shared: Arc::clone(&shared),
            output: None,
            inference: None,
            capture_timeout: limits.capture_timeout,
            preview: reader,
        };
        let context = Context {
            shared,
            size,
            limits,
            policy,
            clock,
        };
        let for_output = context.clone();
        pipeline.output = Some(spawn("garim-output", move || {
            let _done = OutputDone(&for_output.shared);
            let raised = platform::raise_loop_thread(LoopThread::Output);
            tracing::debug!(?raised, "output thread raised");
            output::run(&for_output, make_camera, make_cover, tap);
        })?);
        pipeline.inference = Some(spawn("garim-inference", move || {
            let _done = InferenceDone(&context.shared);
            let raised = platform::raise_loop_thread(LoopThread::Inference);
            tracing::debug!(?raised, "inference thread raised");
            inference::run(
                &context,
                receiver,
                make_detector,
                make_landmarker,
                gate,
                first,
            );
        })?);
        Ok(pipeline)
    }

    /// The preview's reader: `Some` once, for a loop started with
    /// [`Preview::On`]; `None` after that and for [`Preview::Off`].
    pub fn take_preview(&mut self) -> Option<PreviewReader> {
        self.preview.take()
    }

    /// Replaces the settings; each thread reads them on its next frame.
    pub fn set_settings(&self, settings: Settings) {
        *lock(&self.shared.settings) = settings;
    }

    /// A copy of the current status.
    pub fn status(&self) -> Status {
        lock(&self.shared.status).0
    }

    /// A handle that reads this loop's status from any thread, also after
    /// the loop was stopped or dropped and while a [`Pipeline::stop`] is
    /// still joining.
    pub fn status_handle(&self) -> StatusHandle {
        StatusHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    /// Blocks until `until` holds for the status, and returns the status
    /// it held for. Returns `None` when `guard` passes with no status
    /// change, or after `changes` status changes with `until` still
    /// false: a count rather than a total time, since this module reads no
    /// clock, so a predicate that never holds gives up in bounded time even
    /// while frames keep changing the status. For a caller that must react
    /// to a change rather than poll for it (the tests; a window waiting on
    /// a state). `until` runs on a copy, outside the lock, so the loop never
    /// waits behind it and it may call [`Pipeline::status`].
    pub fn wait_for_status(
        &self,
        mut until: impl FnMut(&Status) -> bool,
        guard: Duration,
        changes: u64,
    ) -> Option<Status> {
        let mut current = lock(&self.shared.status);
        for _ in 0..=changes {
            let (status, version) = *current;
            drop(current);
            if until(&status) {
                return Some(status);
            }
            let (next, wait) = self
                .shared
                .status_changed
                .wait_timeout_while(lock(&self.shared.status), guard, |(_, now)| *now == version)
                .unwrap_or_else(PoisonError::into_inner);
            if wait.timed_out() {
                return None;
            }
            current = next;
        }
        None
    }

    /// Asks the loop to stop without waiting for it: sets the stop flag
    /// and wakes the waits the loop's own code owns. It does not join, and
    /// it does not wake a read of the capture (`next_frame`), which ends
    /// when the feed closes or its timeout passes. Calling it again
    /// changes nothing. [`Pipeline::stop`] or the drop still joins.
    /// After it, at most one attempt to send completes: one whose check of
    /// the flag came before the flag was set (a pair's frame under its own
    /// plan, the neutral frame, or one resend of the last sent frame), or,
    /// if the output thread has not reached its loop yet, the start's
    /// neutral frame. What the loop reads from the capture afterwards is
    /// handed to nobody.
    pub fn request_stop(&self) {
        self.shared.request_stop();
    }

    /// Stops the loop. Joins the output thread, which owns the camera, so
    /// nothing is sent after this returns. Then waits up to twice the
    /// capture timeout for the inference thread; one still inside a hung
    /// `detect` is left detached (logged) and exits when the run returns,
    /// without handing anything over.
    pub fn stop(mut self) {
        self.shut_down();
    }

    fn shut_down(&mut self) {
        let shared = &self.shared;
        shared.request_stop();
        if let Some(output) = self.output.take()
            && output.join().is_err()
        {
            tracing::error!("output thread ended by a panic");
        }
        let Some(inference) = self.inference.take() else {
            return;
        };
        let halt = lock(&shared.halt);
        let (halt, _) = shared
            .halt_changed
            .wait_timeout_while(halt, self.capture_timeout.saturating_mul(2), |halt| {
                !halt.inference_done
            })
            .unwrap_or_else(PoisonError::into_inner);
        if halt.inference_done {
            drop(halt);
            if inference.join().is_err() {
                tracing::error!("inference thread ended by a panic");
            }
        } else {
            tracing::warn!("inference thread left running inside a hung detection");
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        self.shut_down();
    }
}

/// Reads one loop's status and nothing else; made by
/// [`Pipeline::status_handle`].
///
/// It keeps the loop's shared part in memory while it lives, a frame that
/// waited in the mailbox when the loop stopped included, so an owner drops
/// it once the loop is stopped and its last status read.
#[derive(Clone)]
pub struct StatusHandle {
    shared: Arc<Shared>,
}

impl StatusHandle {
    /// A copy of the loop's status, under the same short lock as
    /// [`Pipeline::status`]: never waits behind a frame, a stop or a join.
    /// After the loop ended it is the final status, with `running == false`.
    pub fn status(&self) -> Status {
        lock(&self.shared.status).0
    }
}

impl std::fmt::Debug for StatusHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusHandle").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Pipeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pipeline").finish_non_exhaustive()
    }
}

/// The preview's two ends, made for `size` with [`Preview::On`].
fn preview_ends(
    preview: Preview,
    size: FrameSize,
) -> Result<(Option<PreviewTap>, Option<PreviewReader>), StageError> {
    match preview {
        Preview::Off => Ok((None, None)),
        Preview::On => {
            let (tap, reader) = preview::pair(size).ok_or(START_FAILED)?;
            Ok((Some(tap), Some(reader)))
        }
    }
}

fn spawn(name: &str, body: impl FnOnce() + Send + 'static) -> Result<JoinHandle<()>, StageError> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(body)
        .map_err(|_| START_FAILED)
}

/// What both threads read.
#[derive(Clone)]
struct Context {
    shared: Arc<Shared>,
    size: FrameSize,
    limits: Limits,
    policy: PolicyConfig,
    clock: Clock,
}

/// State shared by the handle and the two threads. Each lock is held only
/// to move or copy a small value, never across a detection, a cover or a
/// send, and nothing that can panic runs under it, so a poisoned lock is
/// recovered as it is.
struct Shared {
    stop: AtomicBool,
    halt: Mutex<Halt>,
    halt_changed: Condvar,
    settings: Mutex<Settings>,
    /// The status and a count of its changes, which lets a waiter that
    /// looked at a copy know whether it missed one.
    status: Mutex<(Status, u64)>,
    status_changed: Condvar,
    /// Capture answers of kind `Timeout` handed over since the loop
    /// started, whatever their recovery, for the log only (`Status` stays
    /// what the view needs). A silence the backend names otherwise, the
    /// macOS silence check's `NotFound` or a closed camera's `Other`, is not
    /// counted here: `Status::capture_standing` shows that. Nor is every
    /// `Timeout` a period of silence: on a reopen the Windows backend
    /// advances its session number and puts `capture(Timeout)` in every
    /// mailbox (`garim-capture`'s `windows/callback.rs`, `advance`), which
    /// starts a new capture generation, and that one is counted too.
    capture_timeouts: AtomicU64,
    /// Raised when the inference thread catches a panic and when it ends,
    /// however it ends. Each pair carries the value it was handed over
    /// under; a frame sent from a pair of an older epoch is not sent again,
    /// so no frame made before a panic is held after it.
    epoch: AtomicU64,
    slot: Slot,
}

struct Halt {
    inference_done: bool,
}

impl Shared {
    fn new(settings: Settings, slot: Slot) -> Shared {
        let shared = Shared {
            stop: AtomicBool::new(false),
            halt: Mutex::new(Halt {
                inference_done: false,
            }),
            halt_changed: Condvar::new(),
            settings: Mutex::new(settings),
            status: Mutex::new((Status::STARTING, 0)),
            status_changed: Condvar::new(),
            capture_timeouts: AtomicU64::new(0),
            epoch: AtomicU64::new(0),
            slot,
        };
        // On Apple systems std's `Mutex` and `Condvar` box their pthread
        // primitive on first use; using each once here keeps that
        // allocation out of the frame path (as `garim-capture` does).
        drop(lock(&shared.settings));
        drop(lock(&shared.halt));
        shared.halt_changed.notify_all();
        drop(lock(&shared.status));
        shared.status_changed.notify_all();
        shared
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Sets the stop flag and wakes every wait the loop's own code owns.
    fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
        drop(lock(&self.halt));
        self.halt_changed.notify_all();
        self.slot.wake();
    }

    /// Waits up to `timeout` or until stop is requested.
    fn pause(&self, timeout: Duration) {
        let halt = lock(&self.halt);
        let _ = self
            .halt_changed
            .wait_timeout_while(halt, timeout, |_| !self.stopping());
    }

    fn settings(&self) -> Settings {
        *lock(&self.settings)
    }

    /// Applies `change` to the status, logs what changed
    /// ([`status::log_change`]), and wakes [`Pipeline::wait_for_status`].
    fn update_status(&self, change: impl FnOnce(&mut Status)) {
        let mut status = lock(&self.status);
        let before = status.0;
        change(&mut status.0);
        status.1 = status.1.wrapping_add(1);
        let after = status.0;
        // Read under the lock, so the count belongs to the same moment as
        // `after` and grows in the order of the writes.
        let capture_timeouts = self.capture_timeouts.load(Ordering::Relaxed);
        drop(status);
        status::log_change(&before, &after, capture_timeouts);
        self.status_changed.notify_all();
    }
}

/// Marks the output thread ended when it drops, however it ends (a panic
/// outside the frame's `catch` included): the status says the loop no
/// longer runs, and the inference thread is told to stop.
struct OutputDone<'a>(&'a Shared);

impl Drop for OutputDone<'_> {
    fn drop(&mut self) {
        // Stop first: whoever sees `running == false` must find the stop
        // flag set, or the inference thread can take one more frame, find
        // no stop, and wait a whole capture timeout in `next_frame`.
        self.0.request_stop();
        self.0.update_status(|status| status.running = false);
    }
}

/// Marks the inference thread ended when it drops, however the thread ends.
struct InferenceDone<'a>(&'a Shared);

impl Drop for InferenceDone<'_> {
    fn drop(&mut self) {
        // First, so a thread that ends by a panic outside its `catch` ends
        // the output's hold as a caught panic does; on a normal stop the
        // output thread is stopping too.
        self.0.epoch.fetch_add(1, Ordering::Release);
        self.0
            .update_status(|status| status.inference = InferenceState::Stopped);
        lock(&self.0.halt).inference_done = true;
        self.0.halt_changed.notify_all();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `body`, turning a panic into `None`. The panic's message is the
/// default hook's to print; nothing here logs the payload, which could
/// hold anything.
fn catch<T>(body: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(body)).ok()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use garim_core::CoverPlan;

    use std::time::Duration;

    use garim_core::{
        FaceLandmarks, FaceTrack, FrameSize, LandmarkPoint, MESH_POINTS, MeshPoint, Observation,
        PixelRect, TrackId,
    };

    use super::{HOLD_BOUND, InferenceState, Limits, MaskGate, NotReady, Readiness, Shared, Slot};

    #[test]
    fn not_ready_answers_false_twice() {
        let centre = LandmarkPoint { x: 16, y: 16 };
        let landmarks = FaceLandmarks {
            right_eye: centre,
            left_eye: centre,
            nose_tip: centre,
            mouth_right: centre,
            mouth_left: centre,
        };
        let rect = PixelRect {
            x: 10,
            y: 10,
            width: 12,
            height: 12,
        };
        let observation = Observation::Detected(landmarks);
        let track = FaceTrack::new(TrackId(1), rect, 0.9, observation).unwrap();
        let point = MeshPoint {
            x: 16.0,
            y: 16.0,
            z: 0.0,
        };
        let size = FrameSize::new(64, 48).unwrap();
        let answer = NotReady.readiness(&track, &[point; MESH_POINTS], size);
        let neither = Readiness {
            ready: false,
            ready_to_start: false,
        };
        assert_eq!(answer, neither);
    }

    fn limits(output_limit: Duration) -> Limits {
        Limits {
            capture_timeout: output_limit / 2,
            output_limit,
        }
    }

    /// About two sends again inside the driver's window of 333 ms.
    #[test]
    fn the_refresh_is_nine_twentieths_of_the_output_limit() {
        let limits = limits(Duration::from_millis(333));
        assert_eq!(limits.refresh(), Duration::from_micros(149_850));
        assert!(limits.refresh() < limits.output_limit / 2);
    }

    #[test]
    fn the_refresh_of_an_enormous_output_limit_stays_under_it() {
        let limits = limits(Duration::MAX);
        assert!(limits.refresh() <= limits.output_limit);
    }

    #[test]
    fn the_hold_bound_is_never_shorter_than_the_output_limit() {
        assert_eq!(limits(Duration::from_millis(333)).hold_bound(), HOLD_BOUND);
        assert_eq!(limits(HOLD_BOUND).hold_bound(), HOLD_BOUND);
        let long = Duration::from_secs(60);
        assert_eq!(limits(long).hold_bound(), long);
    }

    /// `update_status` hands the counter to the log, not a constant.
    #[test]
    fn a_status_write_logs_the_capture_timeouts_counted_so_far() {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let shared = Shared::new(settings, Slot::new([CoverPlan::new(), CoverPlan::new()]));
        shared.capture_timeouts.fetch_add(3, Ordering::Relaxed);
        let text = crate::test_log::captured(|| {
            shared.update_status(|status| status.inference = InferenceState::Running);
        });
        assert!(text.contains("inference state changed"), "{text}");
        assert!(text.contains("capture_timeouts=3"), "{text}");
    }
}
