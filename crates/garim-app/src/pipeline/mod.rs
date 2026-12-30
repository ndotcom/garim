// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame loop: an inference thread, an output thread and a matte thread
//! between one camera receiver and one virtual camera.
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
//! While the background effect is on (ADR-0028), the inference thread also
//! posts a downscaled copy of each frame to the matte thread, which runs the
//! segmentation model and keeps the last mattes in a store; the output
//! thread composes each frame with the matte of that frame or the one
//! before it, if one is there.
//!
//! Invariants:
//! - every error and panic on the inference or output thread ends in the
//!   neutral frame,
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
//! - a fault of the background model is not such an error: a segmenter
//!   error, a build or run unanswered for [`HOLD_BOUND`] of capture time,
//!   or a panic on the matte thread draws the frame as having no matte
//!   (ADR-0028, item 5), never the neutral frame and never the raw one;
//! - after start the loop allocates nothing per frame in Garim's code: the
//!   three plans, the mailbox's three input boxes, the store's four
//!   mattes, the matte thread's buffers and the output's matte copy are
//!   made once and only move between the threads or are written over;
//! - no lock is held across `detect`, a segmenter build or run, a cover or
//!   a send; no frame, rect, landmark or matte is logged;
//! - the matte thread reaches only the mailbox, the store and the halt
//!   flags ([`matte::MatteLink`]);
//! - with the effect off, nothing of the background stage takes a lock or
//!   does work after the switch-off edge.

mod handoff;
mod inference;
mod landmarks;
mod matte;
mod matte_plane;
mod output;
mod preview;
mod segment;
mod status;
mod switch;
mod yunet;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use garim_capture::FrameReceiver;
use garim_core::{
    CaptureTime, Cover, CoverMargin, CoverPlan, CoverPolicy, Covering, FaceLandmarks,
    FaceLostSetting, FaceTrack, Frame, FrameSize, LandmarkPoint, MESH_POINTS, MeshPoint,
    Observation, PolicyConfig, Recovery, Stage, StageError,
};
use garim_render::{MaskKind, MaskShape, MaskTestPoints, RenderSettings};
use garim_vcam::VirtualCamera;
use garim_vision::{Detection, LandmarkCrop, SEGMENT_MAX_INPUT_LEN, SegmenterKind};

use crate::platform::{self, LoopThread};
use handoff::Slot;
pub use landmarks::{LandmarkSource, landmark_factory, landmark_factory_or_none};
use preview::PreviewTap;
pub use preview::{MaskHint, Preview, PreviewImage, PreviewReader, PreviewStop};
pub use segment::{
    AnySegmenter, MulticlassSource, SegmenterChoice, SegmenterSource, landscape_factory,
    multiclass_preparation, segmenter_factory, segmenter_factory_or_none,
};
pub(crate) use segment::{multiclass_shape_check, segmenter_file_ok};
pub use status::{
    BackgroundState, InferenceState, NeutralCause, NeutralCounts, SILENT_RUN, Status, Timing,
};
pub use switch::{Preparing, SegmenterSide};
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

/// The background model behind the loop (ADR-0028), as [`Detect`] is the
/// detector's seam. Implemented by `garim_vision::Segmenter` (`segment.rs`).
/// Owned by the matte thread, which builds a landscape one lazily from the
/// factory given to [`Pipeline::start`] at a landscape input it is handed
/// while it holds none; a multiclass one is built on the loop's preparation
/// thread (`garim-matte-prepare`) and handed to the matte thread through
/// the loop's slot, hence `Send`.
pub trait Segment {
    /// One run on `input`: writes the probabilities that each model pixel
    /// is the person into `probabilities`. Both are boxes of the largest
    /// kind's length (`garim_vision::SEGMENT_MAX_INPUT_LEN` and
    /// `garim_vision::SEGMENT_MAX_LEN`); a segmenter reads and writes its
    /// own kind's leading part ([`Segment::kind`]; `input` as
    /// `garim_vision::segmenter_input_for` writes it for that kind) and
    /// nothing past it. On `Ok`, every value of that leading part of
    /// `probabilities` has been written by this run: the matte is made from
    /// it alone, so a value left from an earlier run would be drawn as this
    /// frame's.
    ///
    /// # Errors
    ///
    /// `stage: Segment`. Never the neutral frame: the frame is drawn as
    /// having no matte (ADR-0028, item 5). `Retry`, `WaitForUser` and
    /// `WaitForDevice` keep the segmenter; `Restart` drops it, and it is
    /// built again after one capture timeout of capture time; `Fatal`
    /// closes the stage until the effect is switched off and on.
    /// `probabilities` is not read after an `Err`.
    fn segment(&mut self, input: &[f32], probabilities: &mut [f32]) -> Result<(), StageError>;

    /// Which model this is, and so the size of its input and its matte.
    /// Required, with no default: a wrapper or a fake that forgot it would
    /// otherwise be read as the landscape model whatever it holds.
    fn kind(&self) -> SegmenterKind;
}

pub use garim_vision::Readiness;

/// Decides, for one face that has landmarks in this frame, whether its mask
/// may be shown. The inference thread calls it once per such face per
/// frame, after the landmark run and before the policy's plan, with that
/// frame's points; a face the model did not find is not put to it. A gate
/// keeps nothing across frames and logs nothing of what it is given (the
/// points are landmarks: `privacy-invariants.md`). A panic inside it is one
/// of the landmark stage's counted failures.
///
/// An implementation that answers `ready` vouches that the mask placed by
/// `garim_vision::face_pose(points, size)`, which the inference thread
/// fits to the same points and size and hands the cover in the frame's
/// plan, covers the face as ADR-0025 section 4 requires. The product's one
/// gate, [`MaskReady`], tests exactly that; the property is that gate's,
/// not this trait's.
pub trait MaskGate {
    /// The answer for `track`, whose landmarks in this frame are `points`,
    /// in a frame of `size`, under the mask shape `kind`: the kind of the
    /// settings this frame is planned under, which the output then draws
    /// the frame's masks with.
    fn readiness(
        &self,
        kind: MaskKind,
        track: &FaceTrack,
        points: &[MeshPoint; MESH_POINTS],
        size: FrameSize,
    ) -> Readiness;
}

/// The product's gate: [`garim_vision::mask_ready`] for the face AND the
/// mask's trust test ([`MaskShape::covers`], ADR-0025 section 4) on the
/// detector's nose point and two mouth-corner points of this frame, the
/// mask placed by the pose fitted to the face's landmarks. A face the trust
/// test refuses is answered not ready on both counts, so its mask neither
/// starts nor stays: the face is blurred, or the picture stands; never bare.
///
/// Without the shape of the kind asked for (see [`MaskReady::new`]) every
/// face is answered not ready. Never an error and never a panic of its own:
/// a pose that cannot be fitted, a predicted track and a mask that cannot
/// be placed are each "not ready". Keeps nothing across frames, allocates
/// nothing (the trust test's buffers, about 57 kB, live on the calling
/// thread's stack) and logs nothing of what it is given.
///
/// Public so that the crate's integration tests and the `replay_measure`
/// example run the gate the product runs, not a copy of it (ADR-0025).
pub struct MaskReady {
    dental: Option<MaskShape>,
    three_panel: Option<MaskShape>,
}

impl MaskReady {
    /// The gate for both mask shapes, each built once here through
    /// [`MaskShape::of`] (two values over tables compiled into
    /// `garim-render`; nothing is built per frame). A shape that cannot be
    /// built logs one warning with a fixed message, and faces asked about
    /// under that kind are refused. Never fails, never panics, reads no
    /// file.
    #[expect(
        clippy::new_without_default,
        reason = "one constructor, so the one place that builds the product's gate is found by name"
    )]
    pub fn new() -> MaskReady {
        let built = |kind| {
            let shape = MaskShape::of(kind);
            if shape.is_none() {
                tracing::warn!("a mask's shape could not be built; faces under it are blurred");
            }
            shape
        };
        MaskReady {
            dental: built(MaskKind::Dental),
            three_panel: built(MaskKind::ThreePanel),
        }
    }

    /// Whether the mask of `kind` placed by the pose fitted to `points`
    /// covers the detector's three points of this frame. False without
    /// that shape, on a track with no detection this frame, and when no
    /// pose can be fitted.
    fn covers(
        &self,
        kind: MaskKind,
        track: &FaceTrack,
        points: &[MeshPoint; MESH_POINTS],
        size: FrameSize,
    ) -> bool {
        let shape = match kind {
            MaskKind::Dental => &self.dental,
            MaskKind::ThreePanel => &self.three_panel,
        };
        let (Some(shape), Observation::Detected(five)) = (shape, track.observation()) else {
            return false;
        };
        garim_vision::face_pose(points, size)
            .is_ok_and(|pose| shape.covers(&pose, size, &test_points(&five)))
    }
}

impl MaskGate for MaskReady {
    fn readiness(
        &self,
        kind: MaskKind,
        track: &FaceTrack,
        points: &[MeshPoint; MESH_POINTS],
        size: FrameSize,
    ) -> Readiness {
        let base = garim_vision::mask_ready(track, points, size);
        // `&&` first: a face `mask_ready` refuses, the common case at a
        // distance, is not posed a second time.
        let covered = base.ready && self.covers(kind, track, points, size);
        Readiness {
            ready: covered,
            ready_to_start: base.ready_to_start && covered,
        }
    }
}

/// The detector's nose point and mouth corners as the trust test's three
/// points (whole pixels, as `f32`).
fn test_points(five: &FaceLandmarks) -> MaskTestPoints {
    let at = |p: LandmarkPoint| [p.x as f32, p.y as f32];
    MaskTestPoints {
        nose_tip: at(five.nose_tip),
        mouth_right: at(five.mouth_right),
        mouth_left: at(five.mouth_left),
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
    /// The user's switch for covering (비활성 is `Off`), handed to the cover
    /// policy with each frame. Not stored in the settings file:
    /// `UserSettings::pipeline_with` always gives `On`, and only the window
    /// sets it for a run. A pair planned with it `Off` is never sent once
    /// the output has read it `On` again (`output.rs`, `send_pair`).
    pub covering: Covering,
}

/// The loop's two time limits, both in real waiting time except where said.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// How long the inference thread waits for each camera frame before it
    /// hands a capture timeout to the output: for every loop the product
    /// starts, through [`Pipeline::start`], the real wait is this value.
    /// Also how long it pauses after a capture error that retrying cannot
    /// fix; and, in capture time, the gap between two frames after which
    /// the followed faces are cleared, and the time between two attempts to
    /// build a detector, a landmarker or a cover that failed with `Restart`.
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

/// The bound, in capture time, of the multiclass model's build, which
/// prepares it (verifies the file, builds the session and runs it once:
/// the first run of a CoreML session is far slower than the rest,
/// ADR-0028). It covers the whole factory call: reading and hashing the
/// model, the sweep of stale CoreML cache entries (after several version
/// changes a first run removes those first), and up to two builds (a
/// failed one, its entry removed, and the one retry). Every other build
/// and every run has [`HOLD_BOUND`]. Rule for its value: long enough to
/// cover the worst preparation measured, as Kubernetes sets a startup
/// probe's allowance ("long enough to cover the worst case startup
/// time"); the margin on top (the worst seen, doubled, rounded up to a
/// whole second) is Garim's own, and it is never above ten seconds without
/// the maintainer. Five seconds: two builds without a cache entry, about
/// 2.3 s measured, doubled and rounded up; to be confirmed on the test
/// build, with the case of a first run after several version changes.
pub const PREPARATION_BOUND: Duration = Duration::from_secs(5);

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
    matte: Option<JoinHandle<()>>,
    /// The preparation thread, `garim-matte-prepare`, when the loop was
    /// given a preparation of the multiclass model; `stop` never waits for
    /// it.
    prepare: Option<JoinHandle<()>>,
    /// The inference thread's real wait for a frame; `stop` waits twice
    /// this for that thread and the matte thread, since nothing but the
    /// feed's close wakes the first and nothing but a run's return the
    /// second.
    frame_wait: Duration,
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
    /// The matte thread calls `make_segmenter` (landscape-only) only when
    /// it is handed a landscape input while it holds no landscape segmenter.
    /// `segmenter_side` carries the run's choice, made once per run and
    /// shared by its loops (the inference thread alone moves it to the
    /// landscape model), and, when the source has a multiclass model, its
    /// preparation under the source's one-at-a-time mark: a thread of the
    /// loop prepares it when asked, and the inference thread fills for the
    /// multiclass kind once a prepared one waits. A bare
    /// `Arc<SegmenterChoice>` is a side with no preparation. Inputs are posted only while
    /// `RenderSettings::background` is not `None`, the background stage is
    /// open and no back-off runs: the first input after a switch-on, after
    /// a `Restart`'s back-off, after a panic and after a reopen. A build
    /// that fails, or panics, closes the stage until the effect is switched
    /// off and on.
    ///
    /// Fails with stage `Output`, `Fatal`, unless `limits.capture_timeout <
    /// limits.output_limit` (so a silent camera becomes a capture error,
    /// which ends a hold, within the output limit of the inference thread's
    /// next read of the capture; while that thread is busy in a long run
    /// nothing reads the capture, and a hold lasts until the run returns or
    /// [`Limits::hold_bound`] passes), when [`Limits::refresh`] is zero,
    /// when the preview's pictures or the background's buffers cannot be
    /// allocated, and when a thread cannot be spawned.
    ///
    /// The inference thread waits `limits.capture_timeout` of real time for
    /// each camera frame.
    #[expect(
        clippy::too_many_arguments,
        reason = "each factory goes to its own thread; a struct would only rename them"
    )]
    pub fn start<D, L, S, P, M, C, V>(
        receiver: FrameReceiver,
        size: FrameSize,
        make_camera: impl FnOnce() -> Result<V, StageError> + Send + 'static,
        make_detector: impl FnMut() -> Result<D, StageError> + Send + 'static,
        make_landmarker: impl FnMut() -> Result<L, StageError> + Send + 'static,
        make_segmenter: impl FnMut() -> Result<S, StageError> + Send + 'static,
        segmenter_side: impl Into<SegmenterSide<S, P>>,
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
        S: Segment + Send + 'static,
        P: FnMut() -> Result<S, StageError> + Send + 'static,
        M: MaskGate + Send + 'static,
        C: Cover + 'static,
        V: VirtualCamera + 'static,
    {
        Self::start_with_frame_wait(
            receiver,
            size,
            make_camera,
            make_detector,
            make_landmarker,
            make_segmenter,
            segmenter_side,
            gate,
            make_cover,
            settings,
            limits,
            policy,
            clock,
            preview,
            limits.capture_timeout,
        )
    }

    /// [`Pipeline::start`], with the inference thread's real wait for each
    /// camera frame given apart from `limits.capture_timeout`, which stays
    /// the bound in capture time of the gap rule and the back-offs, the
    /// pause after a capture error, and the start check. For tests that
    /// must meet no capture timeout they did not publish themselves, and
    /// for the replay tool's lockstep mode, which hands frames over only
    /// as fast as the loop finishes them; the product starts its loops
    /// through [`Pipeline::start`]. Fails as `start` does; `frame_wait`
    /// itself is not checked.
    #[doc(hidden)]
    #[expect(
        clippy::too_many_arguments,
        reason = "`start`'s arguments and the wait; a struct would only rename them"
    )]
    pub fn start_with_frame_wait<D, L, S, P, M, C, V>(
        receiver: FrameReceiver,
        size: FrameSize,
        make_camera: impl FnOnce() -> Result<V, StageError> + Send + 'static,
        make_detector: impl FnMut() -> Result<D, StageError> + Send + 'static,
        make_landmarker: impl FnMut() -> Result<L, StageError> + Send + 'static,
        make_segmenter: impl FnMut() -> Result<S, StageError> + Send + 'static,
        segmenter_side: impl Into<SegmenterSide<S, P>>,
        gate: M,
        make_cover: impl FnMut(RenderSettings) -> Result<C, StageError> + Send + 'static,
        settings: Settings,
        limits: Limits,
        policy: PolicyConfig,
        clock: Clock,
        preview: Preview,
        frame_wait: Duration,
    ) -> Result<Pipeline, StageError>
    where
        D: Detect + 'static,
        L: Landmarks + 'static,
        S: Segment + Send + 'static,
        P: FnMut() -> Result<S, StageError> + Send + 'static,
        M: MaskGate + Send + 'static,
        C: Cover + 'static,
        V: VirtualCamera + 'static,
    {
        if limits.capture_timeout >= limits.output_limit || limits.refresh().is_zero() {
            return Err(START_FAILED);
        }
        let SegmenterSide {
            choice: segmenter_choice,
            preparation,
            ..
        } = segmenter_side.into();
        let preparing = preparation
            .as_ref()
            .map_or_else(Arc::default, |(preparing, _)| Arc::clone(preparing));
        let flags = Arc::new(switch::Flags::new(preparing, Arc::clone(&segmenter_choice)));
        let (tap, reader) = preview_ends(preview, size)?;
        let [first, second, third] =
            [(); 3].map(|()| CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS));
        // Every buffer of the background effect, made before any thread
        // starts (also while the effect is off), so none is made per frame.
        let segment_box = vec![0.0f32; SEGMENT_MAX_INPUT_LEN].into_boxed_slice();
        let matte_buffers = matte::MatteBuffers::new().ok_or(START_FAILED)?;
        let output_mattes = matte::mattes().ok_or(START_FAILED)?;
        let mut shared = Shared::new(settings, Slot::new([second, third])).ok_or(START_FAILED)?;
        shared.flags = Arc::clone(&flags);
        let shared = Arc::new(shared);
        // The slot only when there is a preparation: without one the loop
        // never asks and the matte thread never looks for one.
        let slot = preparation
            .is_some()
            .then(|| Arc::new(switch::PreparedSlot::new(Arc::clone(&flags))));
        let mut pipeline = Pipeline {
            shared: Arc::clone(&shared),
            output: None,
            inference: None,
            matte: None,
            prepare: None,
            frame_wait,
            preview: reader,
        };
        let link = Arc::clone(&shared.background);
        let matte_clock = Arc::clone(&clock);
        let context = Context {
            shared,
            size,
            limits,
            policy,
            clock,
            frame_wait,
        };
        let for_output = context.clone();
        pipeline.output = Some(spawn("garim-output", move || {
            let _done = OutputDone(&for_output.shared);
            let raised = platform::raise_loop_thread(LoopThread::Output);
            tracing::debug!(?raised, "output thread raised");
            output::run(&for_output, make_camera, make_cover, tap, output_mattes);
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
                (segment_box, segmenter_choice),
            );
        })?);
        pipeline.matte = Some(matte::spawn_matte(
            link,
            make_segmenter,
            matte_buffers,
            slot.clone(),
            matte_clock,
        )?);
        if let (Some(slot), Some((_, prepare))) = (slot, preparation) {
            pipeline.prepare = spawn_preparation(slot, prepare, &flags);
        }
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

    /// A handle that replaces this loop's settings from any thread, as
    /// [`Pipeline::set_settings`] does.
    pub fn settings_handle(&self) -> SettingsHandle {
        SettingsHandle {
            shared: Arc::clone(&self.shared),
        }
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
    /// handed to nobody. It also gives up a pair waiting in the slot: its
    /// frame is released and no later pair is held.
    pub fn request_stop(&self) {
        self.shared.request_stop();
    }

    /// Stops the loop. Joins the output thread, which owns the camera, so
    /// nothing is sent after this returns. Then waits up to twice the
    /// loop's wait for a frame (the capture timeout for a loop started
    /// through [`Pipeline::start`]) for the inference and matte threads,
    /// one wait to one deadline; one still inside a step that has not
    /// returned (a detection, a landmark run, a model's session being
    /// built; or the segmenter's build or run) is left detached (logged)
    /// and exits when the step returns, without handing anything over. The
    /// matte store is cleared last, so a matte thread left behind stores
    /// nothing.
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
        let (inference, matte) = (self.inference.take(), self.matte.take());
        if inference.is_some() || matte.is_some() {
            // One wait for both threads, to one deadline.
            let halt = lock(&shared.halt);
            let (halt, _) = shared
                .halt_changed
                .wait_timeout_while(halt, self.frame_wait.saturating_mul(2), |halt| {
                    !((inference.is_none() || halt.inference_done)
                        && (matte.is_none() || halt.matte_done))
                })
                .unwrap_or_else(PoisonError::into_inner);
            let (inference_done, matte_done) = (halt.inference_done, halt.matte_done);
            drop(halt);
            if let Some(inference) = inference {
                if !inference_done {
                    tracing::warn!(
                        "inference thread did not end within the stop's wait; left to end by itself"
                    );
                } else if inference.join().is_err() {
                    tracing::error!("inference thread ended by a panic");
                }
            }
            if let Some(matte) = matte {
                if !matte_done {
                    tracing::warn!(
                        "matte thread did not end within the stop's wait; left to end by itself"
                    );
                } else if matte.join().is_err() {
                    tracing::error!("matte thread ended by a panic");
                }
            }
        }
        // Never waited for: the stop unparked it long before, so it has
        // usually ended; one inside a preparation ends by itself, finds the
        // preparation's slot closed or not wanted, and drops its result. When the matte
        // thread hangs (so it never closed the slot) and the inference thread
        // has not ended by this stop's deadline, whether it hangs or is
        // merely late (so "wanted" is still set), its put is accepted and
        // held until the matte thread's run returns and its end closes and
        // empties the slot.
        if let Some(prepare) = self.prepare.take() {
            if !prepare.is_finished() {
                tracing::debug!("preparation thread left to end by itself");
            } else if prepare.join().is_err() {
                tracing::error!("preparation thread ended by a panic");
            }
        }
        // Always, and after the wait: a `put` from a matte thread left
        // behind is refused by the moved count.
        shared.background.store.clear();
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
/// It keeps the loop's shared part in memory while it lives; once the loop
/// has been asked to stop that part holds no waiting frame (until then it
/// can), so an owner drops it once the loop is stopped and its last status
/// read.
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

/// Replaces one loop's settings and does nothing else; made by
/// [`Pipeline::settings_handle`].
///
/// As [`StatusHandle`], it keeps the loop's shared part in memory while it
/// lives (the frame slot and the matte store, in memory only); once the
/// loop has been asked to stop that part holds no waiting frame (until then
/// it can), so an owner drops it once the loop is stopped. A store into a
/// loop that has stopped
/// has no effect: nothing reads it.
#[derive(Clone)]
pub struct SettingsHandle {
    shared: Arc<Shared>,
}

impl SettingsHandle {
    /// The same store as [`Pipeline::set_settings`], under the same short
    /// lock: each thread reads the settings on its next frame. Never waits
    /// behind a frame, a stop or a join.
    pub fn set(&self, settings: Settings) {
        *lock(&self.shared.settings) = settings;
    }
}

/// Prints no field.
impl std::fmt::Debug for SettingsHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsHandle").finish_non_exhaustive()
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

/// Starts the loop's preparation thread, `garim-matte-prepare`, and
/// publishes it as the loop's worker. A thread that cannot be started is
/// one warning and no worker: the loop runs on the landscape model without
/// a switch, not a start error.
fn spawn_preparation<S: Send + 'static>(
    slot: Arc<switch::PreparedSlot<S>>,
    prepare: impl FnMut() -> Result<S, StageError> + Send + 'static,
    flags: &switch::Flags,
) -> Option<JoinHandle<()>> {
    let started = std::thread::Builder::new()
        .name("garim-matte-prepare".to_owned())
        .spawn(move || switch::prepare_loop(slot, prepare));
    match started {
        Ok(handle) => {
            flags.set_worker(handle.thread().clone());
            Some(handle)
        }
        Err(_) => {
            tracing::warn!(
                "the preparation thread could not be started; this loop stays on the landscape model"
            );
            None
        }
    }
}

/// What both threads read.
#[derive(Clone)]
struct Context {
    shared: Arc<Shared>,
    size: FrameSize,
    limits: Limits,
    policy: PolicyConfig,
    clock: Clock,
    /// How long, in real time, the inference thread waits for each camera
    /// frame before it hands a capture timeout over.
    frame_wait: Duration,
}

/// State shared by the handle and the two threads. Each lock is held only
/// to move or copy a small value, never across a detection, a cover or a
/// send, and nothing that can panic runs under it, so a poisoned lock is
/// recovered as it is.
struct Shared {
    stop: AtomicBool,
    /// Shared with the matte thread's [`matte::MatteLink`], so the stop has
    /// one wait for both threads.
    halt: Arc<Mutex<Halt>>,
    halt_changed: Arc<Condvar>,
    /// The background effect's mailbox and store, all the matte thread
    /// reaches (ADR-0028).
    background: Arc<matte::MatteLink>,
    settings: Mutex<Settings>,
    /// The status and a count of its changes, which lets a waiter that
    /// looked at a copy know whether it missed one.
    status: Mutex<(Status, u64)>,
    status_changed: Condvar,
    /// Raised when the inference thread catches a panic and when it ends,
    /// however it ends. Each pair carries the value it was handed over
    /// under; a frame sent from a pair of an older epoch is not sent again,
    /// so no frame made before a panic is held after it.
    epoch: AtomicU64,
    slot: Slot,
    /// The loop's switch flags (`switch.rs`): set by `start`; the value
    /// `new` gives has no worker, so its loop never asks.
    flags: Arc<switch::Flags>,
}

struct Halt {
    inference_done: bool,
    matte_done: bool,
}

impl Shared {
    /// `None` only when a matte of the model's size cannot be made.
    fn new(settings: Settings, slot: Slot) -> Option<Shared> {
        let halt = Arc::new(Mutex::new(Halt {
            inference_done: false,
            matte_done: false,
        }));
        let halt_changed = Arc::new(Condvar::new());
        let background = matte::MatteLink::new(Arc::clone(&halt), Arc::clone(&halt_changed))?;
        let shared = Shared {
            stop: AtomicBool::new(false),
            halt,
            halt_changed,
            background: Arc::new(background),
            settings: Mutex::new(settings),
            status: Mutex::new((Status::STARTING, 0)),
            status_changed: Condvar::new(),
            epoch: AtomicU64::new(0),
            slot,
            flags: Arc::new(switch::Flags::new(
                Arc::new(Preparing::new()),
                Arc::new(SegmenterChoice::new(garim_vision::SegmenterKind::Landscape)),
            )),
        };
        // On Apple systems std's `Mutex` and `Condvar` box their pthread
        // primitive on first use; using each once here keeps that
        // allocation out of the frame path (as `garim-capture` does).
        drop(lock(&shared.settings));
        drop(lock(&shared.halt));
        shared.halt_changed.notify_all();
        drop(lock(&shared.status));
        shared.status_changed.notify_all();
        Some(shared)
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Sets the stop flag and wakes every wait the loop's own code owns.
    fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
        drop(lock(&self.halt));
        self.halt_changed.notify_all();
        self.slot.close();
        self.background.mailbox.stop();
        self.flags.stop();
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
        drop(status);
        status::log_change(&before, &after);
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
        // In the same update: whoever sees the loop stopped finds its run
        // times.
        let runs = self.0.background.runs.snapshot();
        self.0.update_status(|status| {
            status.running = false;
            status.timing.matte_runs = runs;
        });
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
pub(crate) mod tests {
    //! The gate's tests run on the shipped dental shape, the mesh whose
    //! bytes `garim-render`'s `the_committed_asset_has_the_pinned_hashes`
    //! pins (as a detector's tests load the model that ships). Each asserts
    //! its own premises, and every point it tests lies at least 1 px inside
    //! or outside the mask's edge: the answer of `MaskShape::covers` holds
    //! for the point moved 1 px each way. No assertion prints a point.

    use garim_core::CoverPlan;

    use std::sync::Arc;
    use std::time::Duration;

    use garim_core::{
        FaceLandmarks, FacePose, FaceTrack, FrameSize, LandmarkPoint, MESH_POINTS, MeshPoint,
        Observation,
    };
    use garim_render::{MaskKind, MaskShape, MaskTestPoints};
    use garim_vision::SegmenterKind;
    use garim_vision::hooks::{FaceSpec, plausible_face};

    use super::{
        HOLD_BOUND, InferenceState, Limits, MaskGate, MaskReady, Readiness, SegmenterChoice,
        Shared, Slot,
    };

    const READY: Readiness = Readiness {
        ready: true,
        ready_to_start: true,
    };
    const KEEP: Readiness = Readiness {
        ready: true,
        ready_to_start: false,
    };
    const REFUSED: Readiness = Readiness {
        ready: false,
        ready_to_start: false,
    };

    /// Both mask kinds, for the tests of the gate's rules.
    const KINDS: [MaskKind; 2] = [MaskKind::Dental, MaskKind::ThreePanel];

    /// How far the detector's nose point is moved up, in pixels, to leave
    /// the mask on the 20 px face: measured on the shipped shapes, the
    /// point is uncovered from 14 px on under the dental mask and from 13
    /// px on under the three-panel one, and 16 keeps it clear of both. The
    /// five-point error stays far under the start bound (0.17 of 0.283).
    const NOSE_OUT: [i32; 2] = [0, -16];
    /// The right mouth corner moved left (uncovered from 11 px on).
    const MOUTH_RIGHT_OUT: [i32; 2] = [-12, 0];
    /// The left mouth corner moved right (uncovered from 12 px on).
    const MOUTH_LEFT_OUT: [i32; 2] = [13, 0];

    fn size() -> FrameSize {
        FrameSize::new(128, 72).unwrap()
    }

    /// A face of the generator at the frame's centre.
    fn face(pitch: f32, eye_distance: f32) -> ([MeshPoint; MESH_POINTS], FaceTrack) {
        let spec = FaceSpec {
            yaw: 0.0,
            pitch,
            roll: 0.0,
            centre: [64.0, 36.0],
            eye_distance,
        };
        plausible_face(spec, size()).unwrap()
    }

    fn five(track: &FaceTrack) -> FaceLandmarks {
        let Observation::Detected(five) = track.observation() else {
            panic!("a generated track is detected");
        };
        five
    }

    /// The detector's three tested points of `track`, in the order nose,
    /// right corner, left corner.
    fn detector_points(track: &FaceTrack) -> [[f32; 2]; 3] {
        let five = five(track);
        [five.nose_tip, five.mouth_right, five.mouth_left].map(pixel)
    }

    fn pixel(p: LandmarkPoint) -> [f32; 2] {
        [p.x as f32, p.y as f32]
    }

    /// `track` with one of its detector's points moved by `by`.
    fn moved(
        track: &FaceTrack,
        point: fn(&mut FaceLandmarks) -> &mut LandmarkPoint,
        by: [i32; 2],
    ) -> FaceTrack {
        let mut five = five(track);
        let p = point(&mut five);
        p.x += by[0];
        p.y += by[1];
        FaceTrack::new(
            track.id(),
            track.rect(),
            track.score(),
            Observation::Detected(five),
        )
        .unwrap()
    }

    fn pose(points: &[MeshPoint; MESH_POINTS]) -> FacePose {
        garim_vision::face_pose(points, size()).unwrap()
    }

    /// Whether `covers` answers `under` for `p` and for `p` moved 1 px
    /// each way, all three tested points set to it.
    fn clear_of_edge(shape: &MaskShape, pose: &FacePose, p: [f32; 2], under: bool) -> bool {
        [[0.0, 0.0], [-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]]
            .iter()
            .all(|[dx, dy]| {
                let at = [p[0] + dx, p[1] + dy];
                let points = MaskTestPoints {
                    nose_tip: at,
                    mouth_right: at,
                    mouth_left: at,
                };
                shape.covers(pose, size(), &points) == under
            })
    }

    fn landmark(points: &[MeshPoint; MESH_POINTS], id: usize) -> [f32; 2] {
        [points[id].x, points[id].y]
    }

    /// The gate is `mask_ready` AND the nose-and-mouth test: frontal faces
    /// with 20.0, 16.2 and 14.0 px between the eyes keep `mask_ready`'s
    /// answer (the first two covered), and the 20 px face with its
    /// detector's nose moved off the mask, which `mask_ready` still lets
    /// start a mask, is refused on both counts. Fails on an OR, on a test
    /// that clears only one fact, and on no test. Under each kind, each
    /// premise asserted on that kind's shape.
    #[test]
    fn the_product_gate_is_mask_ready_and_the_nose_test() {
        for kind in KINDS {
            the_product_gate_is_mask_ready_and_the_nose_test_under(kind);
        }
    }

    fn the_product_gate_is_mask_ready_and_the_nose_test_under(kind: MaskKind) {
        let shape = MaskShape::of(kind).unwrap();
        let gate = MaskReady::new();
        for (eye_distance, want) in [(20.0, READY), (16.2, KEEP), (14.0, REFUSED)] {
            let (points, track) = face(0.0, eye_distance);
            let base = garim_vision::mask_ready(&track, &points, size());
            assert_eq!(base, want, "{kind:?}, {eye_distance} px: premise");
            if want.ready {
                let pose = pose(&points);
                let covered = detector_points(&track)
                    .iter()
                    .all(|&p| clear_of_edge(&shape, &pose, p, true));
                assert!(covered, "{kind:?}, {eye_distance} px: premise, covered");
            }
            let answer = gate.readiness(kind, &track, &points, size());
            assert_eq!(answer, want, "{kind:?}, {eye_distance} px");
        }
        let (points, track) = face(0.0, 20.0);
        let track = moved(&track, |f| &mut f.nose_tip, NOSE_OUT);
        assert_eq!(garim_vision::mask_ready(&track, &points, size()), READY);
        let nose = detector_points(&track)[0];
        assert!(
            clear_of_edge(&shape, &pose(&points), nose, false),
            "{kind:?}: premise, the nose is off the mask"
        );
        assert_eq!(gate.readiness(kind, &track, &points, size()), REFUSED);
    }

    /// The gate tests the DETECTOR's points, not the landmarks': with one
    /// of the detector's three points moved off the mask while the
    /// landmarks' nose tip (1) and mouth corners (61, 291) stay under it,
    /// the face is refused. One case per point, so a point left out or
    /// read twice fails one of them. Under each kind, each premise asserted
    /// on that kind's shape.
    #[test]
    fn the_product_gate_reads_the_detectors_points() {
        for kind in KINDS {
            the_product_gate_reads_the_detectors_points_under(kind);
        }
    }

    fn the_product_gate_reads_the_detectors_points_under(kind: MaskKind) {
        type Pick = fn(&mut FaceLandmarks) -> &mut LandmarkPoint;
        let cases: [(&str, usize, Pick, [i32; 2]); 3] = [
            ("nose", 0, |f| &mut f.nose_tip, NOSE_OUT),
            ("right corner", 1, |f| &mut f.mouth_right, MOUTH_RIGHT_OUT),
            ("left corner", 2, |f| &mut f.mouth_left, MOUTH_LEFT_OUT),
        ];
        let shape = MaskShape::of(kind).unwrap();
        let gate = MaskReady::new();
        let (points, track) = face(0.0, 20.0);
        let pose = pose(&points);
        let landmarks_under = [1, 61, 291]
            .iter()
            .all(|&id| clear_of_edge(&shape, &pose, landmark(&points, id), true));
        assert!(
            landmarks_under,
            "{kind:?}: premise: the landmarks' points are covered"
        );
        for (name, index, point, by) in cases {
            let track = moved(&track, point, by);
            let base = garim_vision::mask_ready(&track, &points, size());
            assert_eq!(base, READY, "{kind:?}, {name}: premise");
            for (k, p) in detector_points(&track).into_iter().enumerate() {
                let under = k != index;
                assert!(
                    clear_of_edge(&shape, &pose, p, under),
                    "{kind:?}, {name}: premise {k}"
                );
            }
            assert_eq!(
                gate.readiness(kind, &track, &points, size()),
                REFUSED,
                "{kind:?}, {name}"
            );
        }
    }

    /// The gate does not check the eyes (ADR-0025 section 4): a face with
    /// its chin raised, whose landmarks' inner right eye corner (133) and
    /// detector's right eye point both lie under the mask, is answered as
    /// any covered face. Fails if a check on an eye point returns. Dental
    /// only: on this face the three-panel mask does not reach the
    /// detector's eye point, so it has no face to show the rule on.
    #[test]
    fn the_product_gate_answers_alike_when_an_eye_corner_is_under_the_mask() {
        let kind = MaskKind::Dental;
        let shape = MaskShape::of(kind).unwrap();
        let (points, track) = face(30.0, 28.0);
        let pose = pose(&points);
        assert_eq!(garim_vision::mask_ready(&track, &points, size()), READY);
        let corner = landmark(&points, 133);
        assert!(
            clear_of_edge(&shape, &pose, corner, true),
            "{kind:?}: premise: corner"
        );
        let eye = pixel(five(&track).right_eye);
        assert!(
            clear_of_edge(&shape, &pose, eye, true),
            "{kind:?}: premise: eye"
        );
        let covered = detector_points(&track)
            .iter()
            .all(|&p| clear_of_edge(&shape, &pose, p, true));
        assert!(covered, "{kind:?}: premise: nose and mouth covered");
        assert_eq!(
            MaskReady::new().readiness(kind, &track, &points, size()),
            READY,
            "{kind:?}"
        );
    }

    /// Without a shape every face is refused, the one `mask_ready` lets
    /// start a mask included.
    #[test]
    fn a_gate_without_a_shape_is_never_ready() {
        let (points, track) = face(0.0, 20.0);
        assert_eq!(garim_vision::mask_ready(&track, &points, size()), READY);
        let gate = MaskReady {
            dental: None,
            three_panel: None,
        };
        for kind in KINDS {
            assert_eq!(gate.readiness(kind, &track, &points, size()), REFUSED);
        }
    }

    /// The frame of the telling face, four times the gate tests' 128x72:
    /// big enough that a nose point exists with at least 5 px to both
    /// shapes' outlines. The one used lies beside the outer eye, where the
    /// dental mask's side reaches higher than the three-panel one's;
    /// measured margins at least 8 px (the search's cap) and 7 px.
    fn telling_size() -> FrameSize {
        FrameSize::new(512, 288).unwrap()
    }

    /// Whether `shape` answers `under` for `p`, all three tested points
    /// set to it, and for `p` moved by every offset of up to 5 px in x and
    /// y: the point is at least 5 px from that shape's outline.
    fn clear_by_5px(shape: &MaskShape, pose: &FacePose, p: [f32; 2], under: bool) -> bool {
        (-5..=5).all(|dx| {
            (-5..=5).all(|dy| {
                let at = [p[0] + dx as f32, p[1] + dy as f32];
                let points = MaskTestPoints {
                    nose_tip: at,
                    mouth_right: at,
                    mouth_left: at,
                };
                shape.covers(pose, telling_size(), &points) == under
            })
        })
    }

    /// The gate tests against the kind it is asked with. The telling face
    /// is frontal, 80 px between the eyes, centred at (256, 120) in a
    /// 512x288 frame; its detector's nose point (257, 128) moved by
    /// (58, -29) to (315, 99), beside the outer eye, lies under the dental
    /// mask and outside the three-panel one. No real face has its nose
    /// there: the test proves which shape the gate judged, not that such a
    /// face occurs. The move is the shortest of the ten best the search
    /// printed: the moves with the largest margins to both outlines, the
    /// nose searched up to 96 px each way and each mouth corner up to 48 px
    /// down and outward.
    /// Margins, measured as the largest r for which every offset of up to
    /// r px in x and y keeps the shape's answer: at least 8 px to the
    /// dental outline (the search's cap), 7 px to the three-panel one; 5
    /// px is asserted. `mask_ready` alone answers ready to start for that
    /// track (the five-point error 0.16 of 0.283), so only the shape
    /// differs. A gate that always reads either shape fails one of the two
    /// answers.
    #[test]
    fn the_gate_tests_against_the_frames_kind() {
        let spec = FaceSpec {
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            centre: [256.0, 120.0],
            eye_distance: 80.0,
        };
        let (points, track) = plausible_face(spec, telling_size()).unwrap();
        let pose = garim_vision::face_pose(&points, telling_size()).unwrap();
        let nose = detector_points(&track)[0];
        assert_eq!(nose, [257.0, 128.0], "premise: the detector's nose");
        let track = moved(&track, |f| &mut f.nose_tip, [58, -29]);
        let telling = detector_points(&track)[0];
        assert_eq!(
            garim_vision::mask_ready(&track, &points, telling_size()),
            READY,
            "premise: mask_ready alone"
        );
        let dental = MaskShape::dental().unwrap();
        let three_panel = MaskShape::three_panel().unwrap();
        assert!(
            clear_by_5px(&dental, &pose, telling, true),
            "premise: dental covers"
        );
        assert!(
            clear_by_5px(&three_panel, &pose, telling, false),
            "premise: three-panel does not"
        );
        let gate = MaskReady::new();
        let answer = |kind| gate.readiness(kind, &track, &points, telling_size());
        assert_eq!(answer(MaskKind::Dental), READY);
        assert_eq!(answer(MaskKind::ThreePanel), REFUSED);
    }

    /// One gate keeps nothing between the faces it is asked about: the
    /// covered face, then the one whose nose is off the mask, then the
    /// covered one again. Under each kind (the two faces' premises under
    /// each shape are asserted in `the_product_gate_is_mask_ready_and_the_nose_test`).
    #[test]
    fn one_gate_asked_about_two_faces_refuses_only_the_one_whose_nose_is_outside() {
        let gate = MaskReady::new();
        let (points, track) = face(0.0, 20.0);
        let outside = moved(&track, |f| &mut f.nose_tip, NOSE_OUT);
        assert_eq!(garim_vision::mask_ready(&outside, &points, size()), READY);
        for kind in KINDS {
            let answer = |track: &FaceTrack| gate.readiness(kind, track, &points, size());
            assert_eq!(answer(&track), READY, "{kind:?}");
            assert_eq!(answer(&outside), REFUSED, "{kind:?}");
            assert_eq!(answer(&track), READY, "{kind:?}");
        }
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

    /// `update_status` hands the status's count to the log, not a constant.
    #[test]
    fn a_status_write_logs_the_capture_timeouts_counted_so_far() {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let shared =
            Shared::new(settings, Slot::new([CoverPlan::new(), CoverPlan::new()])).unwrap();
        shared.update_status(|status| status.capture_timeouts = 3);
        let text = crate::test_log::captured(|| {
            shared.update_status(|status| status.inference = InferenceState::Running);
        });
        assert!(text.contains("inference state changed"), "{text}");
        assert!(text.contains("capture_timeouts=3"), "{text}");
    }

    /// The loop the product starts waits exactly its capture timeout for a
    /// frame. Every factory fails, so nothing is built or sent; the two
    /// limits differ from each other and from every other test's.
    #[test]
    fn start_gives_the_loop_the_capture_timeout_as_its_wait() {
        let size = FrameSize::new(64, 48).unwrap();
        let capture = garim_capture::fake::FakeCapture::new();
        let (camera, mut receivers) =
            garim_capture::fake::open_fake(&capture, size, std::num::NonZeroU8::MIN).unwrap();
        let limits = Limits {
            capture_timeout: Duration::from_millis(123),
            output_limit: Duration::from_millis(456),
        };
        let failed = super::START_FAILED;
        let pipeline = super::Pipeline::start(
            receivers.remove(0),
            size,
            move || Err::<garim_vcam::fake::FakeCamera, _>(failed),
            move || Err::<garim_vision::YunetDetector, _>(failed),
            move || Err::<garim_vision::Landmarker, _>(failed),
            move || Err::<garim_vision::Segmenter, _>(failed),
            Arc::new(SegmenterChoice::new(SegmenterKind::Landscape)),
            MaskReady::new(),
            move |_| Err::<garim_render::FrameCover, _>(failed),
            crate::settings::UserSettings::default().pipeline(false),
            limits,
            garim_core::PolicyConfig::default(),
            std::sync::Arc::new(|| garim_core::CaptureTime::from_duration(Duration::ZERO)),
            super::Preview::Off,
        )
        .unwrap();
        assert_eq!(pipeline.frame_wait, limits.capture_timeout);
        // The feed's close wakes the loop's wait, so the stop joins at once.
        drop(camera);
        pipeline.stop();
    }

    /// A loop whose every factory fails, and the fake camera that feeds it
    /// (dropping it wakes the loop's wait).
    fn failing_loop() -> (super::Pipeline, garim_capture::fake::FakeCamera) {
        let size = FrameSize::new(64, 48).unwrap();
        let capture = garim_capture::fake::FakeCapture::new();
        let (camera, mut receivers) =
            garim_capture::fake::open_fake(&capture, size, std::num::NonZeroU8::MIN).unwrap();
        let failed = super::START_FAILED;
        let pipeline = super::Pipeline::start(
            receivers.remove(0),
            size,
            move || Err::<garim_vcam::fake::FakeCamera, _>(failed),
            move || Err::<garim_vision::YunetDetector, _>(failed),
            move || Err::<garim_vision::Landmarker, _>(failed),
            move || Err::<garim_vision::Segmenter, _>(failed),
            Arc::new(SegmenterChoice::new(SegmenterKind::Landscape)),
            MaskReady::new(),
            move |_| Err::<garim_render::FrameCover, _>(failed),
            crate::settings::UserSettings::default().pipeline(false),
            limits(Duration::from_millis(200)),
            garim_core::PolicyConfig::default(),
            std::sync::Arc::new(|| garim_core::CaptureTime::from_duration(Duration::ZERO)),
            super::Preview::Off,
        )
        .unwrap();
        (pipeline, camera)
    }

    /// Settings other than the defaults the loops above start with.
    fn other_settings() -> super::Settings {
        let mut settings = crate::settings::UserSettings::default().pipeline(false);
        settings.face_lost = garim_core::FaceLostSetting::ShowAsIs;
        settings.margin = garim_core::CoverMargin::VeryGenerous;
        settings
    }

    /// A store through the handle is what the loop's threads read next, as
    /// `Pipeline::set_settings` is.
    #[test]
    fn a_settings_handle_reaches_the_running_loop() {
        let (pipeline, camera) = failing_loop();
        let handle = pipeline.settings_handle();
        assert_ne!(pipeline.shared.settings(), other_settings(), "premise");
        handle.set(other_settings());
        assert_eq!(pipeline.shared.settings(), other_settings());
        drop(camera);
        pipeline.stop();
    }

    /// A handle that outlives its loop stores into memory nobody reads:
    /// no panic, no wait, and the store is still a plain copy.
    #[test]
    fn a_settings_handle_of_a_stopped_loop_stores_harmlessly() {
        let (pipeline, camera) = failing_loop();
        let handle = pipeline.settings_handle();
        drop(camera);
        pipeline.stop();
        handle.set(other_settings());
        assert_eq!(handle.shared.settings(), other_settings());
        assert_eq!(format!("{handle:?}"), "SettingsHandle { .. }");
    }

    /// Finds no face.
    struct NoFaces;

    impl super::Detect for NoFaces {
        fn detect(
            &mut self,
            _: &garim_core::Frame<'_>,
        ) -> Result<&[garim_vision::Detection], garim_core::StageError> {
            Ok(&[])
        }
    }

    /// A loop that runs under `settings` until its feed closes: a working
    /// virtual camera, a detector that finds nothing, every other factory
    /// failing (so every frame it sends is neutral). Returns the capture's
    /// camera, whose drop closes the feed: for the keeper's unit tests,
    /// which hand it over as `Started::camera`.
    pub(crate) fn idle_loop(
        settings: super::Settings,
    ) -> (super::Pipeline, garim_capture::fake::FakeCamera) {
        let size = FrameSize::new(64, 48).unwrap();
        let capture = garim_capture::fake::FakeCapture::new();
        let (camera, mut receivers) =
            garim_capture::fake::open_fake(&capture, size, std::num::NonZeroU8::MIN).unwrap();
        let failed = super::START_FAILED;
        let pipeline = super::Pipeline::start(
            receivers.remove(0),
            size,
            move || garim_vcam::fake::FakeCamera::new(size).map_err(|_| failed),
            || Ok(NoFaces),
            move || Err::<garim_vision::Landmarker, _>(failed),
            move || Err::<garim_vision::Segmenter, _>(failed),
            Arc::new(SegmenterChoice::new(SegmenterKind::Landscape)),
            MaskReady::new(),
            move |_| Err::<garim_render::FrameCover, _>(failed),
            settings,
            limits(Duration::from_secs(60)),
            garim_core::PolicyConfig::default(),
            std::sync::Arc::new(|| garim_core::CaptureTime::from_duration(Duration::ZERO)),
            super::Preview::Off,
        )
        .unwrap();
        (pipeline, camera)
    }

    /// The settings `handle`'s loop holds now, as its threads would read
    /// them next.
    pub(crate) fn settings_of(handle: &super::SettingsHandle) -> super::Settings {
        handle.shared.settings()
    }

    /// A matte thread left inside a segmenter build that has not returned
    /// keeps nothing of the loop alive: after the stop, the test holds the
    /// only reference to the loop's shared state, while the build still
    /// blocks.
    #[test]
    fn a_left_matte_thread_keeps_nothing_of_the_loop_alive() {
        let size = FrameSize::new(64, 48).unwrap();
        let capture = garim_capture::fake::FakeCapture::new();
        let (mut camera, mut receivers) =
            garim_capture::fake::open_fake(&capture, size, std::num::NonZeroU8::MIN).unwrap();
        let limits = Limits {
            capture_timeout: Duration::from_millis(50),
            output_limit: Duration::from_secs(60),
        };
        let failed = super::START_FAILED;
        let (entered, building) = std::sync::mpsc::channel::<()>();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let released = std::sync::Mutex::new(released);
        let make_segmenter = move || {
            let _ = entered.send(());
            let _ = super::lock(&released).recv_timeout(Duration::from_secs(10));
            Err::<garim_vision::Segmenter, _>(failed)
        };
        let mut settings = crate::settings::UserSettings::default().pipeline(false);
        settings.render.background = garim_render::BackgroundEffect::Blur;
        let pipeline = super::Pipeline::start(
            receivers.remove(0),
            size,
            move || garim_vcam::fake::FakeCamera::new(size).map_err(|_| failed),
            || Ok(NoFaces),
            move || Err::<garim_vision::Landmarker, _>(failed),
            make_segmenter,
            Arc::new(SegmenterChoice::new(SegmenterKind::Landscape)),
            MaskReady::new(),
            move |_| Err::<garim_render::FrameCover, _>(failed),
            settings,
            limits,
            garim_core::PolicyConfig::default(),
            std::sync::Arc::new(|| garim_core::CaptureTime::from_duration(Duration::ZERO)),
            super::Preview::Off,
        )
        .unwrap();
        let shared = std::sync::Arc::clone(&pipeline.shared);
        let picture =
            garim_capture::fake::FakePicture::marker(garim_capture::fake::Layout::Bgra, size);
        camera.deliver(
            &picture.picture(),
            garim_core::CaptureTime::from_duration(Duration::ZERO),
        );
        building.recv_timeout(Duration::from_secs(10)).unwrap();
        drop(camera);
        pipeline.stop();
        assert_eq!(std::sync::Arc::strong_count(&shared), 1);
        release.send(()).unwrap();
    }

    /// The output thread's end writes the loop's run times into the status
    /// that says the loop no longer runs.
    #[test]
    fn the_output_threads_end_writes_the_run_times() {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let slot = Slot::new([CoverPlan::new(), CoverPlan::new()]);
        let shared = Shared::new(settings, slot).unwrap();
        let runs = &shared.background.runs;
        runs.note(SegmenterKind::Landscape, Duration::from_millis(25));
        runs.note(SegmenterKind::Multiclass, Duration::from_millis(95));
        drop(super::OutputDone(&shared));
        let status = super::lock(&shared.status).0;
        assert!(!status.running, "premise");
        let expected = [[0, 1, 0, 0, 0, 0], [0, 0, 0, 0, 0, 1]];
        assert_eq!(status.timing.matte_runs, expected);
    }

    /// A stop zeroes the waiting input at once and leaves the store empty.
    #[test]
    fn a_stop_zeroes_the_waiting_box_and_clears_the_store() {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let slot = Slot::new([CoverPlan::new(), CoverPlan::new()]);
        let shared = std::sync::Arc::new(Shared::new(settings, slot).unwrap());
        let link = &shared.background;
        let size = FrameSize::new(4, 4).unwrap();
        let buffer = garim_core::FrameBuffer::new(garim_core::PixelFormat::Bgra8, size).unwrap();
        let stamp = buffer
            .frame(
                garim_core::test_support::fixed_generation(1),
                1,
                garim_core::CaptureTime::from_duration(Duration::ZERO),
            )
            .stamp();
        let mut input = vec![0.5; garim_vision::SEGMENT_MAX_INPUT_LEN].into_boxed_slice();
        assert!(link.mailbox.section(|desk| desk.post(
            &mut input,
            stamp,
            SegmenterKind::Landscape
        )));
        let mut matte =
            garim_core::Matte::new(garim_vision::SEGMENT_WIDTH, garim_vision::SEGMENT_HEIGHT)
                .unwrap();
        matte.alpha_mut().fill(9);
        matte.commit(stamp);
        assert!(link.store.put(&matte, link.store.count()));
        shared.request_stop();
        assert!(link.mailbox.waiting_is_empty_and_zero());
        let pipeline = super::Pipeline {
            shared: std::sync::Arc::clone(&shared),
            output: None,
            inference: None,
            matte: None,
            prepare: None,
            frame_wait: Duration::ZERO,
            preview: None,
        };
        pipeline.stop();
        let mut out = super::matte::mattes().unwrap();
        assert_eq!(link.store.copy_for(stamp, &mut out), None);
    }

    /// A stop lets go of the frame that waited in the slot: its pool slot
    /// is free again for the capture, which a frame left there would hold
    /// for as long as anything keeps the loop's shared part.
    #[test]
    fn a_stop_gives_up_the_pair_that_waited_in_the_slot() {
        let size = FrameSize::new(64, 48).unwrap();
        let capture = garim_capture::fake::FakeCapture::new();
        let (mut camera, mut receivers) =
            garim_capture::fake::open_fake(&capture, size, std::num::NonZeroU8::MIN).unwrap();
        let mut receiver = receivers.remove(0);
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let slot = Slot::new([CoverPlan::new(), CoverPlan::new()]);
        let shared = Shared::new(settings, slot).unwrap();
        let picture =
            garim_capture::fake::FakePicture::marker(garim_capture::fake::Layout::Bgra, size);
        let time = garim_core::CaptureTime::from_duration(Duration::ZERO);
        camera.deliver(&picture.picture(), time);
        let a = receiver.next_frame(Duration::ZERO).unwrap();
        shared.slot.put(super::handoff::Pair {
            frame: Ok(a),
            plan: CoverPlan::new(),
            captured: time,
            settings,
            epoch: 0,
            masks_unavailable: false,
        });
        camera.deliver(&picture.picture(), time);
        let _b = receiver.next_frame(Duration::ZERO).unwrap();
        // C waits in the mailbox; D finds every pool slot held.
        camera.deliver(&picture.picture(), time);
        camera.deliver(&picture.picture(), time);
        assert_eq!(camera.dropped_frames(), 1, "premise: the pool is full");
        shared.request_stop();
        camera.deliver(&picture.picture(), time);
        assert_eq!(camera.dropped_frames(), 1);
        // Only now: a take before the count would itself free A.
        let stop = std::sync::atomic::AtomicBool::new(false);
        assert!(shared.slot.take(Duration::ZERO, &stop).is_none());
    }

    /// What a stop with a frame wait of zero logs when the inference
    /// thread (`inference`) or the matte thread has not ended: the thread
    /// waits on a channel the test releases after the stop, and then
    /// says it ended (no join: the stop dropped its handle).
    fn log_of_a_stop_that_leaves_a_thread(inference: bool) -> String {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let slot = Slot::new([CoverPlan::new(), CoverPlan::new()]);
        let shared = std::sync::Arc::new(Shared::new(settings, slot).unwrap());
        let (release, released) = std::sync::mpsc::channel::<()>();
        let (ended, end) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            let _ = released.recv_timeout(Duration::from_secs(10));
            let _ = ended.send(());
        });
        let (inference, matte) = if inference {
            (Some(thread), None)
        } else {
            (None, Some(thread))
        };
        let pipeline = super::Pipeline {
            shared,
            output: None,
            inference,
            matte,
            prepare: None,
            frame_wait: Duration::ZERO,
            preview: None,
        };
        let text = crate::test_log::captured(|| pipeline.stop());
        release.send(()).unwrap();
        assert!(end.recv_timeout(Duration::from_secs(10)).is_ok());
        text
    }

    #[test]
    fn a_stop_that_gives_up_on_the_inference_thread_says_it_was_left() {
        let text = log_of_a_stop_that_leaves_a_thread(true);
        assert!(
            text.contains(
                "inference thread did not end within the stop's wait; left to end by itself"
            ),
            "{text}"
        );
        assert!(!text.contains("hung"), "{text}");
    }

    #[test]
    fn a_stop_that_gives_up_on_the_matte_thread_says_it_was_left() {
        let text = log_of_a_stop_that_leaves_a_thread(false);
        assert!(
            text.contains("matte thread did not end within the stop's wait; left to end by itself"),
            "{text}"
        );
        assert!(!text.contains("hung"), "{text}");
    }

    /// The stop wakes the output thread out of its wait for a pair: no
    /// frame is delivered and the output limit is a minute, so between the
    /// neutral frames of capture-timeout pairs the output thread sits in
    /// `take`, and once the slot is closed no put wakes it. A neutral frame
    /// is never held, so after one that `take` waits up to the output
    /// limit, not the shorter refresh of a held frame. The stop comes
    /// after the start frame and one more send, so the thread has been
    /// through its loop. It can pass on a `close` that does not notify
    /// only when the stop lands between that send and the thread's next
    /// `take`.
    #[test]
    fn a_stop_wakes_the_output_thread_waiting_for_a_pair() {
        let size = FrameSize::new(64, 48).unwrap();
        let capture = garim_capture::fake::FakeCapture::new();
        let (camera, mut receivers) =
            garim_capture::fake::open_fake(&capture, size, std::num::NonZeroU8::MIN).unwrap();
        let limits = Limits {
            capture_timeout: Duration::from_millis(50),
            output_limit: Duration::from_secs(60),
        };
        let failed = super::START_FAILED;
        let pipeline = super::Pipeline::start(
            receivers.remove(0),
            size,
            move || garim_vcam::fake::FakeCamera::new(size).map_err(|_| failed),
            || Ok(NoFaces),
            move || Err::<garim_vision::Landmarker, _>(failed),
            move || Err::<garim_vision::Segmenter, _>(failed),
            Arc::new(SegmenterChoice::new(SegmenterKind::Landscape)),
            MaskReady::new(),
            move |_| Err::<garim_render::FrameCover, _>(failed),
            crate::settings::UserSettings::default().pipeline(false),
            limits,
            garim_core::PolicyConfig::default(),
            std::sync::Arc::new(|| garim_core::CaptureTime::from_duration(Duration::ZERO)),
            super::Preview::Off,
        )
        .unwrap();
        // The start frame, then the neutral frame of a capture-timeout pair.
        let through_the_loop =
            pipeline.wait_for_status(|status| status.sent >= 2, Duration::from_secs(10), 1000);
        assert!(through_the_loop.is_some(), "premise: the output loop ran");
        let (done, stopped) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            pipeline.stop();
            let _ = done.send(());
        });
        assert!(stopped.recv_timeout(Duration::from_secs(10)).is_ok());
        drop(camera);
    }
}
