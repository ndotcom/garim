// SPDX-License-Identifier: GPL-3.0-or-later
//! The inference thread: frame → detect → track → policy → hand-over.
//!
//! The plan it holds lives outside the panic boundary and is lent into it,
//! so a panic cannot lose one of the three plans. After a panic the
//! detector, tracker and policy are dropped and made again (MediaPipe
//! destroys a calculator whose `Process()` failed; ONNX Runtime does not
//! document a session as usable after a failed run; `docs/roadmap.md`,
//! section 9, P2.1), and nothing
//! is handed over for that frame. The panic raises `Shared::epoch`, so the
//! output sends no frame made before it again, and sends the neutral frame
//! at its limit unless a pair comes first.
//!
//! Under the health-mask style's hold (`RenderSettings::mask_hold` with
//! `CoverStyle::Mask`, read per frame) the policy observes the frame, the
//! landmark follower runs the landmark model on the targets it lists, and
//! the policy plans with the answers (ADR-0004's amendment of 2026-12-05,
//! ADR-0024). Every other frame is planned with `CoverPolicy::update` and
//! never builds the landmarker. The follower's state is the per-face state
//! `privacy-invariants.md` names; it is forgotten on every frame that is not
//! followed, after a panic and when the loop ends, and the points live only
//! inside the frame that computed them.

use std::mem;
use std::sync::atomic::Ordering;
use std::time::Duration;

use garim_capture::{FrameReceiver, PooledFrame};
use garim_core::{
    CaptureErrorKind, CaptureTime, CoverPlan, CoverPolicy, CoverStyle, FacePose, FaceTrack, Frame,
    FrameSize, FrameStamp, LandmarkTarget, MESH_POINTS, MaskReadiness, MeshPoint, Observed,
    PersonSignal, PolicyConfig, PolicyInput, Recovery, Stage, StageError, TrackId,
};
use garim_vision::{FaceTracker, Followed, LandmarkFollower};

use super::handoff::Pair;
use super::status::InferenceState;
use super::{Context, Detect, Landmarks, MaskGate, Settings, catch};

/// A frame of another size than the pipeline was started for: the capture
/// was opened for another size, which only a restart of it fixes.
const OTHER_SIZE: StageError = StageError::capture(CaptureErrorKind::FormatNotOffered);

/// A landmark target the policy listed that is not among the frame's
/// tracks: a bug's path, answered as an error on the hot path (the neutral
/// frame), never as "no landmarks".
const POSE_RETRY: StageError = StageError {
    stage: Stage::Pose,
    recovery: Recovery::Retry,
};

/// The detector is given up after this many frames in a row on which it
/// was asked to detect and did not: Jitsi Meet's bound for an inference
/// that keeps failing.
///
/// Two stated limits. The bound is a number of frames, so the time it takes
/// depends on the camera's rate: about one second at 30 frames a second,
/// longer on a slower camera. And a run that fails `Fatal` (a frame size
/// the model refuses, which the start's check catches before a camera
/// opens) stays failed, with every frame neutral, without being given up,
/// so the keeper does not stop that loop.
const GIVE_UP_AFTER_FRAMES: u8 = 30;

/// What a panic inside the detector's run counts as; the panic itself
/// carries no error.
const DETECT_PANICKED: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Fatal,
};

/// `garim-core` exports no zero point; the points are zeroed with this.
const ZERO_POINT: MeshPoint = MeshPoint {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

type Points = [MeshPoint; MESH_POINTS];

/// The landmark stage is closed on this many counted failures (ADR-0004's
/// amendment of 2026-12-05; Chromium falls back to software rendering after
/// three GPU-process crashes on desktop).
const GIVE_UP_AFTER: u8 = 3;

/// A failure is forgiven when the stretch before it lasted at least this
/// long by capture time ...
const STABLE_AFTER: Duration = Duration::from_secs(30);

/// ... and had at least this many frames in which the model gave landmarks
/// (Firefox's rule for its GPU process: stable after 30 s of life and ten
/// frames; the loss of a stable process is not counted).
const STABLE_FRAMES: u8 = 10;

/// The failures of the landmark stage's run that count towards closing it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Failures {
    /// Counted failures, saturating at `GIVE_UP_AFTER`.
    count: u8,
    /// When the current stretch began: the last build or the last failure.
    since: Option<CaptureTime>,
    /// Frames of the stretch in which the model gave landmarks, saturating
    /// at `STABLE_FRAMES`.
    good: u8,
}

impl Failures {
    /// A landmarker was built at `now`: a new stretch. The count is kept.
    fn built(&mut self, now: CaptureTime) {
        (self.since, self.good) = (Some(now), 0);
    }

    /// A frame in which the model gave landmarks for at least one face.
    fn good_frame(&mut self) {
        self.good = self.good.saturating_add(1).min(STABLE_FRAMES);
    }

    /// A failure at `now`. After a stable stretch (`since` at least
    /// `STABLE_AFTER` before `now` and `good` at `STABLE_FRAMES`; no `since`,
    /// or a time that went back, is not stable) the count becomes 0 and this
    /// failure is not counted; otherwise the count grows by one. A new
    /// stretch begins at `now`. Returns whether the count has reached
    /// `GIVE_UP_AFTER`.
    fn failed(&mut self, now: CaptureTime) -> bool {
        let lasted = self
            .since
            .and_then(|since| now.checked_duration_since(since))
            .is_some_and(|stretch| stretch >= STABLE_AFTER);
        self.count = if lasted && self.good >= STABLE_FRAMES {
            0
        } else {
            self.count.saturating_add(1).min(GIVE_UP_AFTER)
        };
        self.built(now);
        self.count >= GIVE_UP_AFTER
    }
}

/// What a frame under the style changes in the landmark stage besides the
/// model and the points, lent to `landmark_frame` as one borrow.
#[derive(Debug, Default)]
struct Following {
    /// Capture time of the last frame that called `follow` (the gap rule).
    /// Written only by such a frame.
    last_followed: Option<CaptureTime>,
    /// The frame being planned called `follow`; taken at the clear site.
    followed: bool,
    /// The follower may hold a face (a `follow` since the last clear), so
    /// a loop not under the style writes nothing per frame: one `clear`
    /// overwrites about 34 kB of filters.
    holds: bool,
    /// The landmarker's factory, a landmark run or the gate's call is in
    /// progress: a panic that finds it set was the stage's own. Set and
    /// cleared only by [`at_work`]; taken by `Stages::restart`.
    at_work: bool,
}

/// Runs `work` with `at_work` set, and clears it after: a panic inside
/// leaves it set, which is how `Stages::restart` tells the landmark stage's
/// own panic from any other on the thread.
fn at_work<T>(at_work: &mut bool, work: impl FnOnce() -> T) -> T {
    *at_work = true;
    let done = work();
    *at_work = false;
    done
}

/// The stages one inference thread owns.
struct Stages<D, F, L, G, M> {
    make_detector: F,
    detector: Option<D>,
    /// Set by a `Fatal` error; no detector is built again.
    fatal: Option<StageError>,
    /// Capture time and error of the last failed build that was not
    /// `Fatal`, or of the last `Restart` from `detect`: no detector is
    /// built until a capture timeout of capture time has passed since.
    backoff: Option<(CaptureTime, StageError)>,
    /// Frames in a row on which the detector was asked to detect and did
    /// not (a failed or backed-off build, a failed run, a panic in its
    /// run), saturating at `GIVE_UP_AFTER_FRAMES`; a run that succeeds
    /// clears it.
    detect_failures: u8,
    /// The detector's run is in progress: a panic that finds it set was the
    /// detector's. Taken by `restart`, as `Following::at_work` is.
    detecting: bool,
    /// The detector was given up for this loop, with the error in `fatal`:
    /// its build failed `Fatal`, or it failed on `GIVE_UP_AFTER_FRAMES`
    /// frames in a row. Never cleared.
    for_good: bool,
    tracker: FaceTracker,
    policy: CoverPolicy,
    landmarks: LandmarkStage<L, G>,
    /// Beside the landmark stage, not in it, so it can be lent while the
    /// stage is borrowed mutably; kept across `restart` (it holds nothing).
    gate: M,
}

/// The landmark stage's state: the model with its build state, the
/// follower, and the points of the frame being planned.
struct LandmarkStage<L, G> {
    make: G,
    landmarker: Option<L>,
    /// The stage is closed for as long as the style stays on, by a failed
    /// build of any recovery, a `Fatal` run, or too many failures: no
    /// landmarker is built again; kept across `restart`, as the detector's
    /// fatal error is, and cleared by `forgive`.
    closed: bool,
    /// Set only by a run's `Restart` (`after_error`), never by a build: no
    /// build until a capture timeout of capture time after it began.
    backoff: Option<(CaptureTime, StageError)>,
    follower: LandmarkFollower,
    /// Two faces' points; made once; all zero whenever `landmark_frame` is
    /// not running.
    points: Box<[Points; 2]>,
    following: Following,
    /// Kept across `restart`; its count is cleared by `forgive`.
    failures: Failures,
}

/// Whether the landmarker can run on this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ready {
    Yes,
    /// Its build failed on this frame.
    FailedNow(StageError),
    /// Its build failed (any error ends the stage), a run's back-off is
    /// running, or the stage was closed.
    Unavailable,
}

pub(super) fn run<D, F, L, G, M>(
    context: &Context,
    receiver: FrameReceiver,
    make_detector: F,
    make_landmarker: G,
    gate: M,
    plan: CoverPlan,
) where
    D: Detect,
    F: FnMut() -> Result<D, StageError>,
    L: Landmarks,
    G: FnMut() -> Result<L, StageError>,
    M: MaskGate,
{
    let mut stages = Stages::new(make_detector, make_landmarker, gate);
    run_stages(context, receiver, &mut stages, plan);
}

/// The loop of [`run`] over `stages`, which forgets the followed faces
/// when it ends, however it ends short of a panic.
fn run_stages<D, F, L, G, M>(
    context: &Context,
    mut receiver: FrameReceiver,
    stages: &mut Stages<D, F, L, G, M>,
    plan: CoverPlan,
) where
    D: Detect,
    F: FnMut() -> Result<D, StageError>,
    L: Landmarks,
    G: FnMut() -> Result<L, StageError>,
    M: MaskGate,
{
    let shared = &*context.shared;
    let mut plan = plan;
    while !shared.stopping() {
        let next = receiver.next_frame(context.frame_wait);
        // The one read of the settings for this frame: the plan is made
        // under it and the pair carries it.
        let settings = shared.settings();
        let planned = catch(|| stages.plan(context, settings, &next, &mut plan));
        // A run that returns after `stop` hands nothing over: the output
        // thread may be gone.
        if shared.stopping() {
            break;
        }
        let Some(inference) = planned else {
            shared.epoch.fetch_add(1, Ordering::Release);
            // The landmark stage can only have been at work on a frame, so
            // its time is the failure's and no clock is read.
            let at = next.as_ref().ok().map(|frame| frame.stamp().time());
            // The frame's pool slot is free before the status says so.
            drop(next);
            stages.restart(&mut plan, at);
            shared.update_status(|status| status.inference = InferenceState::Unavailable);
            continue;
        };
        let pause = next
            .as_ref()
            .is_err_and(|error| error.recovery != Recovery::Retry);
        // Read after the frame's plan: a frame off the style was forgiven
        // in it and says false.
        let masks_unavailable = stages.landmarks.closed;
        let detector_gone = stages.fatal.filter(|_| stages.for_good);
        plan = hand_over(
            context,
            next,
            plan,
            inference,
            settings,
            masks_unavailable,
            detector_gone,
        );
        if pause {
            // No busy loop on a closed or failing camera; `stop` ends it.
            shared.pause(context.limits.capture_timeout);
        }
    }
    stages.landmarks.forget();
}

/// Puts the frame (or its error) with its plan, the settings it was made
/// under, the current epoch and whether the landmark stage is closed for
/// it in the mailbox, reports it, and returns the plan the inference
/// thread holds next. `detector_gone` is written to the status when it is
/// `Some`, in the same update as the inference state.
fn hand_over(
    context: &Context,
    next: Result<PooledFrame, StageError>,
    plan: CoverPlan,
    inference: Option<InferenceState>,
    settings: Settings,
    masks_unavailable: bool,
    detector_gone: Option<StageError>,
) -> CoverPlan {
    let captured = match &next {
        Ok(frame) => frame.stamp().time(),
        Err(_) => (context.clock)(),
    };
    let capture = next.as_ref().err().copied();
    let standing = standing_after(context, &next);
    let returned = context.shared.slot.put(Pair {
        frame: next,
        plan,
        captured,
        settings,
        epoch: context.shared.epoch.load(Ordering::Acquire),
        masks_unavailable,
    });
    context.shared.update_status(|status| {
        if capture.is_some_and(|error| error.stage == Stage::Capture(CaptureErrorKind::Timeout)) {
            status.capture_timeouts += 1;
        }
        status.capture = capture;
        if let Some(standing) = standing {
            status.capture_standing = standing;
        }
        if let Some(state) = inference {
            status.inference = state;
        }
        if detector_gone.is_some() {
            status.detector_gone = detector_gone;
        }
        status.dropped_pairs += u64::from(returned.displaced);
    });
    returned.plan
}

/// What `next` makes of `Status::capture_standing`, or `None` to leave it:
/// a capture error other than a timeout stands, a frame at the loop's size
/// clears it, and anything else (a timeout, another stage's error, a frame
/// of another size) changes nothing.
fn standing_after(
    context: &Context,
    next: &Result<PooledFrame, StageError>,
) -> Option<Option<CaptureErrorKind>> {
    match next {
        Err(StageError {
            stage: Stage::Capture(CaptureErrorKind::Timeout),
            ..
        }) => None,
        Err(StageError {
            stage: Stage::Capture(kind),
            ..
        }) => Some(Some(*kind)),
        Err(_) => None,
        Ok(frame) if frame.stamp().size() == context.size => Some(None),
        Ok(_) => None,
    }
}

impl<D, F, L, G, M> Stages<D, F, L, G, M>
where
    D: Detect,
    F: FnMut() -> Result<D, StageError>,
    L: Landmarks,
    G: FnMut() -> Result<L, StageError>,
    M: MaskGate,
{
    /// Every stage before its first frame; builds nothing but the
    /// landmark follower's buffers and the points (once per loop).
    fn new(make_detector: F, make_landmarker: G, gate: M) -> Self {
        Stages {
            make_detector,
            detector: None,
            fatal: None,
            backoff: None,
            detect_failures: 0,
            detecting: false,
            for_good: false,
            tracker: FaceTracker::new(),
            policy: CoverPolicy::new(),
            landmarks: LandmarkStage::new(make_landmarker),
            gate,
        }
    }

    /// Writes the plan for `next` into `plan` and returns the inference
    /// state to report, if it changed meaning.
    fn plan(
        &mut self,
        context: &Context,
        settings: Settings,
        next: &Result<PooledFrame, StageError>,
        plan: &mut CoverPlan,
    ) -> Option<InferenceState> {
        let state = self.plan_next(context, settings, next, plan);
        // The one clear site, after every way out of `plan_next`: a frame
        // that did not follow forgets the followed faces (`LandmarkFollower`'s
        // contract: `follow`, `clear`, or both, on every processed frame),
        // and only when the follower may hold one.
        let following = &mut self.landmarks.following;
        if !mem::take(&mut following.followed) && mem::take(&mut following.holds) {
            self.landmarks.follower.clear();
        }
        state
    }

    fn plan_next(
        &mut self,
        context: &Context,
        settings: Settings,
        next: &Result<PooledFrame, StageError>,
        plan: &mut CoverPlan,
    ) -> Option<InferenceState> {
        match next {
            // No frame in time from the same camera: the policy keeps what it
            // remembers. The tracker is not touched either way.
            Err(StageError {
                stage: Stage::Capture(CaptureErrorKind::Timeout),
                ..
            }) => {
                self.policy.capture_silence(plan);
                None
            }
            // Any other error: the policy forgets now and starts up again. The
            // tracker is left as it is; it forgets by itself if the next frame
            // is a new generation.
            Err(_) => {
                self.policy.reset(plan);
                None
            }
            Ok(frame) => Some(self.plan_frame(context, settings, frame, plan)),
        }
    }

    fn plan_frame(
        &mut self,
        context: &Context,
        settings: Settings,
        frame: &PooledFrame,
        plan: &mut CoverPlan,
    ) -> InferenceState {
        let stamp = frame.stamp();
        let input = |inference| PolicyInput {
            stamp,
            inference,
            person: PersonSignal::Unknown,
            face_lost: settings.face_lost,
            margin: settings.margin,
        };
        let ready = match self.ready_to_detect(context, settings, stamp) {
            Ok(ready) => ready,
            Err(error) => {
                self.policy
                    .update(&input(Err(error)), &context.policy, plan);
                // Only the landmarker's build gives `Pose` here (the size
                // check gives `Capture`, the detector `Detect`); the landmark
                // stage reports no failed state.
                return if error.stage == Stage::Pose {
                    InferenceState::Running
                } else {
                    InferenceState::Failed(error)
                };
            }
        };
        let Some(detector) = self.detector.as_mut() else {
            // `ensure_detector` rules this out; the plan must still be
            // written, or a recycled plan would ride with this frame.
            self.policy.reset(plan);
            return InferenceState::Unavailable;
        };
        let timeout = context.limits.capture_timeout;
        let view = frame.frame();
        self.detecting = true;
        let detected = detector.detect(&view);
        self.detecting = false;
        match detected {
            Ok(detections) => {
                self.detect_failures = 0;
                // Skipped after a detect error (roadmap, section 9, A2): a missed frame
                // only lengthens a held track's time.
                let tracks = self.tracker.update(stamp, detections);
                let input = input(tracks);
                let Some(ready) = ready else {
                    self.policy.update(&input, &context.policy, plan);
                    return InferenceState::Running;
                };
                let frame = TrackedFrame {
                    input: &input,
                    config: &context.policy,
                    view: &view,
                    timeout,
                    gate: &self.gate,
                };
                plan_under_the_style(&mut self.policy, &mut self.landmarks, ready, &frame, plan)
            }
            Err(error) => {
                self.policy
                    .update(&input(Err(error)), &context.policy, plan);
                self.after_detect_error(error, stamp.time())
            }
        }
    }

    /// The checks before the detector runs, in order: the frame's size,
    /// the detector (built when there is none and building is allowed), and
    /// under the style the landmarker (likewise). Every frame off the style
    /// forgives the landmark stage, whatever its checks give, and is
    /// `Ok(None)` when they pass. `Err` is the frame's error: another size,
    /// the detector's, or the landmarker's build that failed on this frame
    /// (an error on the hot path, so the frame goes neutral).
    fn ready_to_detect(
        &mut self,
        context: &Context,
        settings: Settings,
        stamp: FrameStamp,
    ) -> Result<Option<Ready>, StageError> {
        let styled = settings.render.mask_hold && settings.render.style == CoverStyle::Mask;
        if !styled {
            self.landmarks.forgive();
        }
        if stamp.size() != context.size {
            return Err(OTHER_SIZE);
        }
        let (now, timeout) = (stamp.time(), context.limits.capture_timeout);
        self.ensure_detector(now, timeout)?;
        if !styled {
            return Ok(None);
        }
        match self.landmarks.ensure(now, timeout) {
            Ready::FailedNow(error) => Err(error),
            ready => Ok(Some(ready)),
        }
    }

    /// Builds the detector if there is none and building is allowed now. A
    /// build that fails `Fatal` gives the detector up at once; any other
    /// failed build, and a frame the back-off refuses a build, is one of
    /// its failed frames.
    fn ensure_detector(&mut self, now: CaptureTime, wait: Duration) -> Result<(), StageError> {
        if let Some(error) = self.fatal {
            return Err(error);
        }
        if self.detector.is_none() {
            match self.build(now, wait) {
                Ok(detector) => self.detector = Some(detector),
                Err(error) => {
                    if error.recovery == Recovery::Fatal {
                        self.for_good = true;
                    } else {
                        self.detect_failed(error);
                    }
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Counts a frame on which the detector did not detect, and gives it up
    /// with `error` when that frame is the `GIVE_UP_AFTER_FRAMES`-th in a
    /// row: it is dropped and never built again in this loop. Returns
    /// whether it gave up.
    fn detect_failed(&mut self, error: StageError) -> bool {
        self.detect_failures = self
            .detect_failures
            .saturating_add(1)
            .min(GIVE_UP_AFTER_FRAMES);
        if self.detect_failures < GIVE_UP_AFTER_FRAMES {
            return false;
        }
        self.detector = None;
        self.fatal = Some(error);
        self.for_good = true;
        true
    }

    /// Builds the detector, unless `wait` of capture time has not passed
    /// since the back-off began, so a detector that cannot be built or keeps
    /// failing is not rebuilt (and its allocations repeated) on every frame.
    fn build(&mut self, now: CaptureTime, wait: Duration) -> Result<D, StageError> {
        if let Some((at, error)) = self.backoff
            && now
                .checked_duration_since(at)
                .is_some_and(|since| since < wait)
        {
            return Err(error);
        }
        match (self.make_detector)() {
            Ok(detector) => {
                self.backoff = None;
                Ok(detector)
            }
            Err(error) => {
                if error.recovery == Recovery::Fatal {
                    self.fatal = Some(error);
                } else {
                    self.backoff = Some((now, error));
                }
                Err(error)
            }
        }
    }

    /// Drops the detector after a `Restart` or `Fatal` error. After a
    /// `Restart` the next one is built only a capture timeout of capture
    /// time later, as after a failed build, so a detector that fails every
    /// run is not rebuilt on every frame. Every error of stage `Detect` but
    /// `Fatal` is one of the detector's failed frames; the one that gives it up reports
    /// `Failed`, so the status never says `Running` beside a detector given
    /// up. A `Fatal` run is `Failed` and is not given up for good.
    fn after_detect_error(&mut self, error: StageError, now: CaptureTime) -> InferenceState {
        match error.recovery {
            Recovery::Fatal => {
                self.detector = None;
                self.fatal = Some(error);
                return InferenceState::Failed(error);
            }
            Recovery::Restart => {
                self.detector = None;
                // Not a new threshold: the capture timeout is the one retry
                // period the pipeline has, set with the limits by the caller.
                self.backoff = Some((now, error));
            }
            Recovery::Retry | Recovery::WaitForUser | Recovery::WaitForDevice => {}
        }
        // The count means "asked to detect and did not": a detector that
        // reports an error of another stage is not counted as failing (the
        // real detector reports only `Detect`).
        if error.stage == Stage::Detect && self.detect_failed(error) {
            InferenceState::Failed(error)
        } else {
            InferenceState::Running
        }
    }

    /// After a panic on a frame captured at `at` (`None` for a capture
    /// error): every stage made again (the detector on the next frame) and
    /// the plan in hand reset to neutral. A panic in the landmarker's
    /// factory, in a landmark run or in the gate's call is one of the
    /// stage's counted failures; a panic in the detector's run is one of
    /// the detector's failed frames.
    fn restart(&mut self, plan: &mut CoverPlan, at: Option<CaptureTime>) {
        if mem::take(&mut self.detecting) {
            self.detect_failed(DETECT_PANICKED);
        }
        self.detector = None;
        // Its closed flag, back-off and failures are kept, as the
        // detector's fatal error and back-off are.
        self.landmarks.landmarker = None;
        self.landmarks.forget();
        let landmarks = &mut self.landmarks;
        if mem::take(&mut landmarks.following.at_work)
            && at.is_some_and(|at| landmarks.failures.failed(at))
        {
            landmarks.close();
        }
        self.tracker = FaceTracker::new();
        self.policy = CoverPolicy::new();
        self.policy.reset(plan);
    }
}

impl<L, G> LandmarkStage<L, G>
where
    L: Landmarks,
    G: FnMut() -> Result<L, StageError>,
{
    /// A stage with no landmarker, holding no face; makes the follower's
    /// buffers and the points, once per loop.
    fn new(make: G) -> Self {
        LandmarkStage {
            make,
            landmarker: None,
            closed: false,
            backoff: None,
            follower: LandmarkFollower::new(),
            points: Box::new([[ZERO_POINT; MESH_POINTS]; 2]),
            following: Following::default(),
            failures: Failures::default(),
        }
    }

    /// Whether a landmarker can run on a frame at `now`, building one when
    /// there is none and building is allowed: never after a `Fatal` error,
    /// a failed build or the stage's closing, and not until `wait` of
    /// capture time has passed since a run's `Restart` began a back-off. A
    /// build's error of any recovery ends the stage while the style stays
    /// on and is `FailedNow` on its own frame only; it is not a counted
    /// failure and starts no back-off (ADR-0004's amendment of 2026-12-05:
    /// a build that returns an error ends the stage at once).
    fn ensure(&mut self, now: CaptureTime, wait: Duration) -> Ready {
        if self.closed {
            return Ready::Unavailable;
        }
        if self.landmarker.is_some() {
            return Ready::Yes;
        }
        if let Some((at, _)) = self.backoff
            && now
                .checked_duration_since(at)
                .is_some_and(|since| since < wait)
        {
            return Ready::Unavailable;
        }
        let make = &mut self.make;
        match at_work(&mut self.following.at_work, make) {
            Ok(landmarker) => {
                self.landmarker = Some(landmarker);
                self.backoff = None;
                self.failures.built(now);
                Ready::Yes
            }
            Err(error) => {
                // A back-off left by an earlier run's `Restart` ends with
                // the stage, so the field speaks only of a running back-off.
                self.closed = true;
                self.backoff = None;
                Ready::FailedNow(error)
            }
        }
    }

    /// After a run's error at `now`: the stage is closed when this failure
    /// is the one that reaches `GIVE_UP_AFTER`; otherwise, as the
    /// detector's `after_detect_error`, `Fatal` drops the landmarker while
    /// the style stays on, `Restart` drops it and starts a back-off at
    /// `now`, and any other keeps it.
    fn after_error(&mut self, error: StageError, now: CaptureTime) {
        if self.failures.failed(now) {
            self.close();
            return;
        }
        match error.recovery {
            Recovery::Fatal => {
                self.landmarker = None;
                self.closed = true;
            }
            Recovery::Restart => {
                self.landmarker = None;
                self.backoff = Some((now, error));
            }
            Recovery::Retry | Recovery::WaitForUser | Recovery::WaitForDevice => {}
        }
    }

    /// Closes the stage: no landmarker is built again while the style stays
    /// on, and every face is blurred (ADR-0004's amendment of 2026-12-05).
    fn close(&mut self) {
        self.landmarker = None;
        self.closed = true;
        self.backoff = None;
        // `warn`, not `error`: the loop keeps covering.
        tracing::warn!("the face landmark stage keeps failing; faces are blurred");
    }

    /// Called on every frame off the style: the closed flag, a back-off and
    /// the count are cleared, so the style switched off and on builds
    /// afresh. The stretch is kept: a landmarker that ran well keeps what
    /// it earned. Writes three small fields and reads no clock.
    fn forgive(&mut self) {
        self.closed = false;
        self.backoff = None;
        self.failures.count = 0;
    }

    /// Forgets every followed face and zeroes the points. Never fails.
    /// Leaves `at_work` to `Stages::restart`.
    fn forget(&mut self) {
        self.follower.clear();
        self.points
            .iter_mut()
            .for_each(|points| points.fill(ZERO_POINT));
        self.following.followed = false;
        self.following.holds = false;
    }
}

/// What a frame under the style is planned from besides its policy and the
/// landmark stage: the policy's input (with the tracks), its configuration,
/// the frame itself, the capture timeout (the gap rule's bound) and the
/// gate that answers for each face with landmarks.
struct TrackedFrame<'f, M> {
    input: &'f PolicyInput<'f>,
    config: &'f PolicyConfig,
    view: &'f Frame<'f>,
    timeout: Duration,
    gate: &'f M,
}

/// Plans a frame under the style whose detector ran: with the landmark
/// stage when the landmarker is ready, else as [`unavailable`] decides.
fn plan_under_the_style<L, G, M>(
    policy: &mut CoverPolicy,
    stage: &mut LandmarkStage<L, G>,
    ready: Ready,
    frame: &TrackedFrame<'_, M>,
    plan: &mut CoverPlan,
) -> InferenceState
where
    L: Landmarks,
    G: FnMut() -> Result<L, StageError>,
    M: MaskGate,
{
    match ready {
        Ready::Yes => {}
        Ready::Unavailable => {
            unavailable(policy, frame.input, frame.config, plan);
            return InferenceState::Running;
        }
        // `ready_to_detect` returns it as the frame's error before the
        // detector runs; were it to arrive, its frame is still neutral.
        Ready::FailedNow(_) => {
            policy.reset(plan);
            return InferenceState::Running;
        }
    }
    let Some(landmarker) = stage.landmarker.as_mut() else {
        // `ensure` rules this out; the plan must still be written.
        policy.reset(plan);
        return InferenceState::Unavailable;
    };
    let outcome = landmark_frame(
        policy,
        &mut stage.follower,
        landmarker,
        &mut stage.points,
        &mut stage.following,
        frame,
        plan,
    );
    match outcome {
        Ok(true) => stage.failures.good_frame(),
        Ok(false) => {}
        Err(error) => stage.after_error(error, frame.input.stamp.time()),
    }
    InferenceState::Running
}

/// The one place that decides what is planned while the landmarker is not
/// available (its build failed for good, its back-off is running, or the
/// stage was closed): no face can have a trusted mask, so every face the
/// policy finds is covered by a blur, with no mask and no stand (ADR-0004's
/// amendment of 2026-12-05). The follower is not called; the clear site
/// frees it.
fn unavailable(
    policy: &mut CoverPolicy,
    input: &PolicyInput<'_>,
    config: &PolicyConfig,
    plan: &mut CoverPlan,
) {
    let no_answers = MaskReadiness {
        targets: [None, None],
    };
    policy.observe(input, config, plan).plan(Ok(no_answers));
}

/// The landmark stage of one frame under the style. `Ok(gave)`: whether
/// the model gave landmarks for at least one face. `Err`: a run's error or
/// a listed target without a track, already given to the policy (the plan
/// is `Neutral`); the caller passes it to `LandmarkStage::after_error`. The
/// points are zero again on every way out; a panic inside leaves them to
/// `Stages::restart`, and the follower's own guard and the policy's token
/// leave the follower empty and the plan `Neutral`.
fn landmark_frame<L: Landmarks, M: MaskGate>(
    policy: &mut CoverPolicy,
    follower: &mut LandmarkFollower,
    landmarker: &mut L,
    points: &mut [Points; 2],
    following: &mut Following,
    frame: &TrackedFrame<'_, M>,
    plan: &mut CoverPlan,
) -> Result<bool, StageError> {
    let token = policy.observe(frame.input, frame.config, plan);
    let ids = token.targets();
    let listed = match tracks_for(ids, frame.input.inference.unwrap_or(&[])) {
        Ok(listed) => listed,
        Err(error) => {
            token.plan(Err(error));
            return Err(error);
        }
    };
    let (found, _, count) = listed;
    let now = frame.input.stamp.time();
    if must_clear(following.last_followed, now, frame.timeout) {
        follower.clear();
    }
    (following.followed, following.holds, following.last_followed) = (true, true, Some(now));
    let pair;
    let targets: &[&FaceTrack] = match found {
        [Some(a), Some(b)] => {
            pair = [a, b];
            &pair
        }
        [Some(a), None] => {
            pair = [a, a];
            &pair[..1]
        }
        _ => &[],
    };
    let (view, size) = (frame.view, frame.input.stamp.size());
    // The gate's calls are the last of the stage's work on the frame: a
    // gate that panics is one of the stage's counted failures too.
    let answered = at_work(&mut following.at_work, || {
        let run = |crop, out: &mut Points| landmarker.landmarks(view, crop, out);
        let results = follower.follow(frame.input.stamp, targets, run, &mut *points);
        landmarker.frame_done();
        results.map(|results| {
            let (answers, poses) = answers(frame.gate, &listed, ids, &results, points, size);
            (answers, poses, results)
        })
    });
    plan_and_clear(token, answered, count, points)
}

/// What the landmark stage of one frame answers the policy: the gate's
/// verdicts, the poses of the faces it found ready (by slot), and the
/// follower's results in listing order.
type Answered = (MaskReadiness, [Option<FacePose>; 2], [Option<Followed>; 2]);

/// The last step of [`landmark_frame`]: plans the frame with the answers
/// and poses (or the error), zeroes the points, and returns whether any of
/// the `count` listed results gave landmarks, or the error.
fn plan_and_clear(
    token: Observed<'_, '_>,
    answered: Result<Answered, StageError>,
    count: usize,
    points: &mut [Points; 2],
) -> Result<bool, StageError> {
    let outcome = match answered {
        Ok((answers, poses, results)) => {
            token.plan_with_poses(Ok(answers), poses);
            let mut listed = results.iter().take(count);
            Ok(listed.any(|result| matches!(result, Some(Followed::Landmarks(_)))))
        }
        Err(error) => {
            token.plan(Err(error));
            Err(error)
        }
    };
    points.iter_mut().for_each(|points| points.fill(ZERO_POINT));
    outcome
}

/// Whether the follower is cleared before a frame at `now` is followed:
/// time went back, or MORE than `timeout` passed since the last followed
/// frame (a face is not followed across a gap the loop calls a silence).
/// No last frame: no. Exactly `timeout`: no.
fn must_clear(last: Option<CaptureTime>, now: CaptureTime, timeout: Duration) -> bool {
    last.is_some_and(|last| {
        now.checked_duration_since(last)
            .is_none_or(|since| since > timeout)
    })
}

/// The listed targets' tracks in slot order, each one's slot index, and
/// their count.
type Listed<'t> = ([Option<&'t FaceTrack>; 2], [usize; 2], usize);

/// The tracks of the listed targets, in slot order, with each one's slot
/// index and their count.
///
/// # Errors
///
/// `POSE_RETRY` when a listed id is not among `tracks`. The policy lists
/// only tracks detected in this frame, so this is a bug's path, answered as
/// an error on the hot path, never as "no landmarks".
fn tracks_for(ids: [Option<TrackId>; 2], tracks: &[FaceTrack]) -> Result<Listed<'_>, StageError> {
    let (mut found, mut slot_of, mut count) = ([None; 2], [0; 2], 0);
    for (slot, id) in ids.into_iter().enumerate() {
        let Some(id) = id else { continue };
        let track = tracks.iter().find(|track| track.id() == id);
        found[count] = Some(track.ok_or(POSE_RETRY)?);
        slot_of[count] = slot;
        count += 1;
    }
    Ok((found, slot_of, count))
}

/// The policy's answer, and for each slot the gate answered `ready`, the
/// pose fitted to that slot's points in this frame (`None` for every other
/// slot, and where the fit fails). Result `i` of `follow`, `listed.0[i]`
/// (its track) and `points[i]` belong to the `i`-th listed target, whose
/// slot is `slot_of[i]`. A face the model gave landmarks for is put to the
/// gate and gets an entry at its slot with the gate's verdict; `NotPresent`
/// or `None` gets no call and no entry, which the policy draws blurred.
fn answers<M: MaskGate>(
    gate: &M,
    listed: &Listed<'_>,
    ids: [Option<TrackId>; 2],
    results: &[Option<Followed>; 2],
    points: &[Points; 2],
    size: FrameSize,
) -> (MaskReadiness, [Option<FacePose>; 2]) {
    let (found, slot_of, count) = listed;
    let mut targets = [None; 2];
    let mut poses = [None; 2];
    // The points are read in the order `follow` wrote them, never at the
    // slot index.
    let each = results.iter().zip(found).zip(slot_of).zip(points);
    for (((result, track), &slot), points) in each.take(*count) {
        let (Some(Followed::Landmarks(_)), Some(track)) = (result, track) else {
            continue;
        };
        if let (Some(Some(id)), Some(out), Some(pose)) =
            (ids.get(slot), targets.get_mut(slot), poses.get_mut(slot))
        {
            let verdict = gate.readiness(track, points, size);
            *out = Some(LandmarkTarget {
                track: *id,
                ready: verdict.ready,
                ready_to_start: verdict.ready_to_start,
            });
            // The same points and size the gate was just asked with, so the
            // pose is bit for bit the one its trust test placed the mask by
            // (`face_pose` is pure). A fit that fails gives no pose: the
            // cover blurs that face and says so.
            if verdict.ready {
                *pose = garim_vision::face_pose(points, size).ok();
            }
        }
    }
    (MaskReadiness { targets }, poses)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::mem;
    use std::num::NonZeroU8;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use garim_capture::FrameReceiver;
    use garim_capture::fake::{FakeCamera, FakeCapture, FakePicture, Layout, open_fake};
    use garim_core::{
        CaptureErrorKind, CaptureTime, CoverPlan, CoverRegion, CoverStyle, FaceLandmarks,
        FaceLostSetting, FaceTrack, Frame, FrameSize, LandmarkPoint, LandmarkTarget, MESH_POINTS,
        MaskReadiness, MeshPoint, Observation, PixelPoint, PixelRect, PolicyConfig, PolicyOutput,
        Recovery, RegionDraw, Stage, StageError, TrackId,
    };
    use garim_vision::{CropSource, Detection, Followed, LandmarkCrop};

    use super::{
        DETECT_PANICKED, Failures, GIVE_UP_AFTER, GIVE_UP_AFTER_FRAMES, LandmarkStage, POSE_RETRY,
        Points, Ready, STABLE_FRAMES, Stages, ZERO_POINT, answers, hand_over, must_clear,
        run_stages, tracks_for,
    };
    use crate::pipeline::handoff::Slot;
    use crate::pipeline::{
        Context, Detect, Landmarks, Limits, MaskGate, Readiness, Settings, Shared, catch, lock,
    };

    fn context(size: FrameSize) -> Context {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let slot = Slot::new([CoverPlan::new(), CoverPlan::new()]);
        Context {
            shared: Arc::new(Shared::new(settings, slot)),
            size,
            limits: Limits {
                capture_timeout: Duration::from_millis(100),
                output_limit: Duration::from_millis(300),
            },
            policy: PolicyConfig::default(),
            clock: Arc::new(|| CaptureTime::from_duration(Duration::ZERO)),
            // The capture timeout, as `Pipeline::start` gives it.
            frame_wait: Duration::from_millis(100),
        }
    }

    fn counted(context: &Context) -> u64 {
        lock(&context.shared.status).0.capture_timeouts
    }

    /// The product's default settings with the health-mask hold off: the
    /// tests here turn the hold on where they are about it, and read these
    /// as the settings off the style.
    fn settings() -> Settings {
        let mut settings = crate::settings::UserSettings::default().pipeline(false);
        settings.render.mask_hold = false;
        settings
    }

    /// The pair carries the settings it is handed with, not those current
    /// when it is put, and the epoch current then.
    #[test]
    fn a_pair_carries_its_settings_and_epoch() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let planned = Settings {
            face_lost: FaceLostSetting::ShowAsIs,
            ..settings()
        };
        context.shared.epoch.store(7, Ordering::Release);
        let timeout = StageError::capture(CaptureErrorKind::Timeout);
        let _plan = hand_over(
            &context,
            Err(timeout),
            CoverPlan::new(),
            None,
            planned,
            false,
            None,
        );
        let stop = AtomicBool::new(false);
        let pair = context.shared.slot.take(Duration::ZERO, &stop).unwrap();
        assert_eq!((pair.settings, pair.epoch), (planned, 7));
    }

    /// The pair carries the flag it is handed with, either way.
    #[test]
    fn a_pair_carries_whether_the_landmark_stage_is_closed() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let timeout = StageError::capture(CaptureErrorKind::Timeout);
        let stop = AtomicBool::new(false);
        let mut plan = CoverPlan::new();
        for closed in [true, false] {
            plan = hand_over(&context, Err(timeout), plan, None, settings(), closed, None);
            let pair = context.shared.slot.take(Duration::ZERO, &stop).unwrap();
            assert_eq!(pair.masks_unavailable, closed);
            context.shared.slot.shelve(pair.plan);
        }
    }

    /// A timeout is counted whatever recovery it carries; a silence named
    /// otherwise, and a frame, are not.
    #[test]
    fn a_capture_timeout_is_counted_and_nothing_else_is() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let mut plan = CoverPlan::new();
        let timeout = StageError::capture(CaptureErrorKind::Timeout);
        assert_eq!(timeout.recovery, Recovery::Retry);
        plan = hand_over(&context, Err(timeout), plan, None, settings(), false, None);
        assert_eq!(counted(&context), 1);
        let escalated = StageError {
            stage: Stage::Capture(CaptureErrorKind::Timeout),
            recovery: Recovery::Restart,
        };
        plan = hand_over(
            &context,
            Err(escalated),
            plan,
            None,
            settings(),
            false,
            None,
        );
        assert_eq!(counted(&context), 2);
        let not_found = StageError::capture(CaptureErrorKind::NotFound);
        plan = hand_over(
            &context,
            Err(not_found),
            plan,
            None,
            settings(),
            false,
            None,
        );
        assert_eq!(counted(&context), 2);
        let other = StageError::capture(CaptureErrorKind::Other);
        plan = hand_over(&context, Err(other), plan, None, settings(), false, None);
        assert_eq!(counted(&context), 2);

        let capture = FakeCapture::new();
        let (mut camera, mut receivers) = open_fake(&capture, size, NonZeroU8::MIN).unwrap();
        let picture = FakePicture::marker(Layout::Bgra, size);
        camera.deliver(
            &picture.picture(),
            CaptureTime::from_duration(Duration::ZERO),
        );
        let frame = receivers[0].next_frame(Duration::from_secs(1));
        assert!(frame.is_ok());
        let _plan = hand_over(&context, frame, plan, None, settings(), false, None);
        assert_eq!(counted(&context), 2);
    }

    // `Stages::plan` handed a capture error: a timeout keeps what the
    // policy remembers (`CoverPolicy::capture_silence`), any other error
    // forgets it (`CoverPolicy::reset`). The stage decides, not the
    // recovery.

    /// A detector that returns whatever faces the test last set.
    struct Faces(Vec<Detection>);

    impl Detect for Faces {
        fn detect(&mut self, _frame: &Frame<'_>) -> Result<&[Detection], StageError> {
            Ok(&self.0)
        }
    }

    fn detection(face: PixelRect) -> Detection {
        let centre = LandmarkPoint {
            x: face.x + face.width as i32 / 2,
            y: face.y + face.height as i32 / 2,
        };
        let landmarks = FaceLandmarks {
            right_eye: centre,
            left_eye: centre,
            nose_tip: centre,
            mouth_right: centre,
            mouth_left: centre,
        };
        Detection::new(face, 0.9, landmarks).unwrap()
    }

    fn face(x: i32) -> PixelRect {
        PixelRect {
            x,
            y: 20,
            width: 12,
            height: 12,
        }
    }

    const FACE_1: i32 = 10;
    const FACE_2: i32 = 90;

    /// One inference thread's stages fed by hand: frames of one capture
    /// generation from a fake camera, errors built directly, one plan.
    struct Bench {
        context: Context,
        settings: Settings,
        stages: Stages<Faces, MakeFaces, Marks, MakeMarks, Verdicts>,
        camera: FakeCamera,
        receiver: FrameReceiver,
        picture: FakePicture,
        plan: CoverPlan,
        _capture: FakeCapture,
    }

    type MakeFaces = fn() -> Result<Faces, StageError>;
    type MakeMarks = fn() -> Result<Marks, StageError>;

    impl Bench {
        fn new() -> Bench {
            let size = FrameSize::new(128, 72).unwrap();
            let capture = FakeCapture::new();
            let (camera, mut receivers) = open_fake(&capture, size, NonZeroU8::MIN).unwrap();
            let make: MakeFaces = || Ok(Faces(Vec::new()));
            let make_marks: MakeMarks = || Ok(Marks::default());
            Bench {
                context: context(size),
                settings: settings(),
                stages: Stages::new(make, make_marks, Verdicts::default()),
                camera,
                receiver: receivers.remove(0),
                picture: FakePicture::marker(Layout::Bgra, size),
                plan: CoverPlan::new(),
                _capture: capture,
            }
        }

        /// Plans a frame captured at `millis` in which the faces at `xs`
        /// are detected, and returns the plan's policy.
        fn frame(&mut self, millis: u64, xs: &[i32]) -> PolicyOutput {
            let found = xs.iter().map(|&x| detection(face(x))).collect();
            self.stages.detector = Some(Faces(found));
            self.deliver(millis);
            self.plan.policy()
        }

        /// Plans a frame captured at `millis` with whatever detector the
        /// stages hold, or build; returns the state `plan` reports.
        fn deliver(&mut self, millis: u64) -> Option<super::InferenceState> {
            self.camera.deliver(
                &self.picture.picture(),
                CaptureTime::from_duration(Duration::from_millis(millis)),
            );
            let next = self.receiver.next_frame(Duration::from_secs(1));
            assert!(next.is_ok());
            let (context, settings) = (&self.context, self.settings);
            self.stages.plan(context, settings, &next, &mut self.plan)
        }

        fn error(&mut self, error: StageError) {
            self.plan_next(&Err(error));
        }

        fn plan_next(&mut self, next: &Result<garim_capture::PooledFrame, StageError>) {
            let (context, settings) = (&self.context, self.settings);
            self.stages.plan(context, settings, next, &mut self.plan);
        }

        fn covers(&self, x: i32) -> bool {
            self.region_at(x).is_some()
        }

        /// The plan's region over the centre of the face at `x`.
        fn region_at(&self, x: i32) -> Option<&CoverRegion> {
            let rect = face(x);
            let centre = PixelPoint {
                x: rect.x + rect.width as i32 / 2,
                y: rect.y + rect.height as i32 / 2,
            };
            self.plan
                .regions()
                .iter()
                .find(|region| region.rect().contains(centre))
        }
    }

    /// Face 1 seen beside face 2 over a run that confirms it (0 to 300 ms),
    /// then gone for 1.2 s, longer than the tracker's lost-track buffer: the
    /// tracker no longer reports it and the policy covers its remembered
    /// region beside face 2.
    fn bench_with_a_remembered_face() -> Bench {
        let mut bench = Bench::new();
        for millis in [0, 100, 200, 300] {
            bench.frame(millis, &[FACE_1, FACE_2]);
        }
        assert_eq!(bench.frame(1500, &[FACE_2]), PolicyOutput::Covered);
        assert!(bench.covers(FACE_1), "face 1 is not remembered");
        bench
    }

    /// After `error`, whether the next frame with face 2 still covers face
    /// 1's remembered region.
    fn remembered_after(error: StageError) -> bool {
        let mut bench = bench_with_a_remembered_face();
        bench.error(error);
        assert_eq!(bench.frame(1533, &[FACE_2]), PolicyOutput::Covered);
        bench.covers(FACE_1)
    }

    #[test]
    fn a_capture_timeout_keeps_the_remembered_region() {
        // Catches a timeout that resets the policy.
        let timeout = StageError::capture(CaptureErrorKind::Timeout);
        assert!(remembered_after(timeout));
    }

    #[test]
    fn a_capture_not_found_forgets_the_remembered_region() {
        let not_found = StageError::capture(CaptureErrorKind::NotFound);
        assert!(!remembered_after(not_found));
    }

    #[test]
    fn a_capture_timeout_with_recovery_restart_keeps_the_remembered_region() {
        // Catches a match on the recovery rather than the stage.
        let escalated = StageError {
            stage: Stage::Capture(CaptureErrorKind::Timeout),
            recovery: Recovery::Restart,
        };
        assert!(remembered_after(escalated));
    }

    /// Every capture error kind. The compiler checks only `forgets` below,
    /// whose match has no wildcard, so a new kind fails to compile there;
    /// that it is also added here, beside it, is left to whoever adds it.
    const ALL: [CaptureErrorKind; 7] = [
        CaptureErrorKind::Permission,
        CaptureErrorKind::NoCamera,
        CaptureErrorKind::NotFound,
        CaptureErrorKind::Busy,
        CaptureErrorKind::FormatNotOffered,
        CaptureErrorKind::Timeout,
        CaptureErrorKind::Other,
    ];

    fn forgets(kind: CaptureErrorKind) -> bool {
        match kind {
            CaptureErrorKind::Permission
            | CaptureErrorKind::NoCamera
            | CaptureErrorKind::NotFound
            | CaptureErrorKind::Busy
            | CaptureErrorKind::FormatNotOffered
            | CaptureErrorKind::Other => true,
            CaptureErrorKind::Timeout => false,
        }
    }

    #[test]
    fn every_capture_error_other_than_a_timeout_forgets_whatever_its_recovery() {
        // Catches a match on the recovery (`Retry`) rather than the stage.
        for kind in ALL.into_iter().filter(|kind| forgets(*kind)) {
            for recovery in [kind.recovery(), Recovery::Retry] {
                let error = StageError {
                    stage: Stage::Capture(kind),
                    recovery,
                };
                assert!(!remembered_after(error), "{kind:?} with {recovery:?}");
            }
        }
    }

    /// Pins the catch-all arm for a stage that is not capture, which cannot
    /// arrive this way today (`next_frame` returns capture errors only).
    #[test]
    fn a_detect_stage_error_handed_as_next_forgets() {
        let error = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Retry,
        };
        assert!(!remembered_after(error));
    }

    #[test]
    fn after_a_capture_timeout_a_faceless_frame_is_neutral_for_one_grace_period() {
        // Catches a timeout that makes no policy call: the start-up window
        // stays closed and a bare frame goes out under "show as is".
        let mut bench = Bench::new();
        bench.settings.face_lost = FaceLostSetting::ShowAsIs;
        assert_eq!(bench.frame(0, &[FACE_1]), PolicyOutput::Covered);
        // The same plan object the detection frame began `Covered`.
        bench.error(StageError::capture(CaptureErrorKind::Timeout));
        assert_eq!(bench.plan.policy(), PolicyOutput::Neutral);
        assert_eq!(bench.frame(1000, &[]), PolicyOutput::Neutral);
        let grace = bench.context.policy.grace_period().as_millis() as u64;
        assert_eq!(bench.frame(1000 + grace, &[]), PolicyOutput::Neutral);
        let bare = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
        assert_eq!(bench.frame(1001 + grace, &[]), bare);
    }

    /// Guards against a panic only: a policy that did nothing on a timeout
    /// before any frame passes it too.
    #[test]
    fn a_capture_timeout_as_the_very_first_event_changes_only_the_plan() {
        let mut bench = Bench::new();
        bench.error(StageError::capture(CaptureErrorKind::Timeout));
        assert_eq!(bench.plan.policy(), PolicyOutput::Neutral);
        assert_eq!(bench.plan.stamp(), None);
        assert_eq!(bench.frame(0, &[]), PolicyOutput::Neutral);
    }

    #[test]
    fn a_capture_timeout_leaves_the_trackers_tracks_as_they_were() {
        // Catches a tracker remade on a timeout: it would start ids at 1
        // again and give face 2 the id face 1 had.
        let mut bench = Bench::new();
        assert_eq!(bench.frame(0, &[FACE_1, FACE_2]), PolicyOutput::Covered);
        let face_2 = bench.region_at(FACE_2).and_then(CoverRegion::track);
        assert!(face_2.is_some());
        bench.error(StageError::capture(CaptureErrorKind::Timeout));
        // Face 1 lost for less than the grace period is held.
        assert_eq!(bench.frame(300, &[FACE_2]), PolicyOutput::Holding);
        let region = bench.region_at(FACE_2).unwrap();
        assert!(region.landmarks().is_some(), "face 2 is not detected");
        assert_eq!(region.track(), face_2);
    }

    // The landmark stage under the health-mask style's hold.

    const POSE_RESTART: StageError = StageError {
        stage: Stage::Pose,
        recovery: Recovery::Restart,
    };
    const POSE_FATAL: StageError = StageError {
        stage: Stage::Pose,
        recovery: Recovery::Fatal,
    };

    /// A landmark model that finds every face present: 478 points spread
    /// 4 px around the crop's centre, so the follower can crop from them.
    #[derive(Default)]
    struct Marks {
        fail: Option<StageError>,
        panic_in_run: bool,
        panic_in_frame_done: bool,
        /// A face whose crop is centred left of this x is not present.
        absent_left_of: f32,
    }

    impl Landmarks for Marks {
        fn landmarks(
            &mut self,
            _frame: &Frame<'_>,
            crop: LandmarkCrop,
            out: &mut [MeshPoint; MESH_POINTS],
        ) -> Result<f32, StageError> {
            if let Some(error) = self.fail {
                return Err(error);
            }
            assert!(!self.panic_in_run, "scripted panic in the run");
            let ([x, y], _, _) = crop.parts();
            for (i, point) in out.iter_mut().enumerate() {
                let dx = if i % 2 == 0 { -4.0 } else { 4.0 };
                let dy = if (i / 2) % 2 == 0 { -4.0 } else { 4.0 };
                *point = MeshPoint {
                    x: x + dx,
                    y: y + dy,
                    z: 0.0,
                };
            }
            Ok(if x < self.absent_left_of { -5.0 } else { 5.0 })
        }

        fn frame_done(&mut self) {
            assert!(!self.panic_in_frame_done, "scripted panic in frame_done");
        }
    }

    /// A gate that answers every face not ready, or panics when told to.
    #[derive(Default)]
    struct Verdicts {
        panic: bool,
    }

    impl MaskGate for Verdicts {
        fn readiness(&self, _: &FaceTrack, _: &Points, _: FrameSize) -> Readiness {
            assert!(!self.panic, "scripted panic in the gate");
            Readiness {
                ready: false,
                ready_to_start: false,
            }
        }
    }

    impl Bench {
        /// A bench under the style, its capture timeout (the gap rule's
        /// bound) one second, longer than any step the tests take.
        fn styled() -> Bench {
            let mut bench = Bench::new();
            bench.settings.render.mask_hold = true;
            bench.settings.render.style = CoverStyle::Mask;
            bench.context.limits.capture_timeout = Duration::from_secs(1);
            bench
        }

        /// How many faces the follower holds, read from its `Debug`, the
        /// one thing it says about its state.
        fn faces_held(&self) -> String {
            format!("{:?}", self.stages.landmarks.follower)
        }

        fn points_are_zero(&self) -> bool {
            let points = self.stages.landmarks.points.iter().flatten();
            points.copied().all(|point| point == ZERO_POINT)
        }
    }

    const NONE_HELD: &str = "LandmarkFollower { faces: 0, .. }";
    const ONE_HELD: &str = "LandmarkFollower { faces: 1, .. }";

    /// A styled bench whose follower holds face 1: frames 0 to 400 ms, the
    /// track confirmed at 300 ms, the first run then.
    fn bench_following_a_face() -> Bench {
        let mut bench = Bench::styled();
        for millis in [0, 100, 200, 300, 400] {
            assert_eq!(bench.frame(millis, &[FACE_1]), PolicyOutput::Covered);
        }
        assert_eq!(bench.faces_held(), ONE_HELD);
        assert!(bench.stages.landmarks.following.holds);
        bench
    }

    /// A run's `Restart` backs off; a build's error of any recovery ends the
    /// stage, and is `FailedNow` on its own frame only.
    #[test]
    fn ensure_backs_off_after_a_runs_restart_and_any_build_error_ends_the_stage() {
        let mut build = 0;
        let mut stage = LandmarkStage::new(|| {
            build += 1;
            match build {
                1 => Ok(Marks::default()),
                _ => Err(POSE_RESTART),
            }
        });
        let wait = Duration::from_millis(100);
        let at = |millis| CaptureTime::from_duration(Duration::from_millis(millis));
        assert_eq!(stage.ensure(at(0), wait), Ready::Yes);
        stage.after_error(POSE_RESTART, at(0));
        assert_eq!(stage.ensure(at(99), wait), Ready::Unavailable);
        assert_eq!(stage.ensure(at(100), wait), Ready::FailedNow(POSE_RESTART));
        assert!(stage.closed && stage.backoff.is_none());
        assert_eq!(stage.ensure(at(101), wait), Ready::Unavailable);
        assert_eq!(stage.ensure(at(60_000), wait), Ready::Unavailable);
        drop(stage);
        assert_eq!(build, 2);
        let mut fatal = LandmarkStage::new(|| Err::<Marks, _>(POSE_FATAL));
        assert_eq!(fatal.ensure(at(0), wait), Ready::FailedNow(POSE_FATAL));
        assert_eq!(fatal.ensure(at(60_000), wait), Ready::Unavailable);
    }

    #[test]
    fn must_clear_only_for_a_backward_time_or_more_than_the_timeout() {
        let at = |millis| CaptureTime::from_duration(Duration::from_millis(millis));
        let timeout = Duration::from_millis(100);
        assert!(!must_clear(None, at(500), timeout));
        assert!(!must_clear(Some(at(400)), at(400), timeout));
        assert!(!must_clear(Some(at(400)), at(500), timeout));
        assert!(must_clear(Some(at(400)), at(501), timeout));
        assert!(must_clear(Some(at(400)), at(399), timeout));
    }

    fn track(id: u32, x: i32) -> FaceTrack {
        let found = detection(face(x));
        let observation = Observation::Detected(found.landmarks());
        FaceTrack::new(TrackId(id), face(x), 0.9, observation).unwrap()
    }

    /// A gate that answers track 1 with both facts and any other with
    /// `ready` alone, and records each call's track and first point's x.
    #[derive(Default)]
    struct ByTrack {
        calls: RefCell<Vec<(TrackId, f32)>>,
    }

    impl MaskGate for ByTrack {
        fn readiness(&self, track: &FaceTrack, points: &Points, _: FrameSize) -> Readiness {
            self.calls.borrow_mut().push((track.id(), points[0].x));
            Readiness {
                ready: true,
                ready_to_start: track.id() == TrackId(1),
            }
        }
    }

    /// Points whose every x is `x`.
    fn points_at(x: f32) -> Points {
        [MeshPoint { x, y: 0.0, z: 0.0 }; MESH_POINTS]
    }

    #[test]
    fn the_answer_carries_each_verdict_to_its_slot() {
        let (one, two) = (track(1, FACE_1), track(2, FACE_2));
        let (a, b) = (TrackId(1), TrackId(2));
        let size = FrameSize::new(128, 72).unwrap();
        let present = Some(Followed::Landmarks(CropSource::Detection));
        let entry = |track, ready_to_start| {
            Some(LandmarkTarget {
                track,
                ready: true,
                ready_to_start,
            })
        };
        // Both listed: each face's own track and points, each verdict at
        // its slot.
        let gate = ByTrack::default();
        let points = [points_at(1.0), points_at(2.0)];
        let listed = ([Some(&one), Some(&two)], [0, 1], 2);
        let both = answers(
            &gate,
            &listed,
            [Some(a), Some(b)],
            &[present; 2],
            &points,
            size,
        )
        .0;
        let want = [entry(a, true), entry(b, false)];
        assert_eq!(both, MaskReadiness { targets: want });
        assert_eq!(*gate.calls.borrow(), [(a, 1.0), (b, 2.0)]);
        // Only the second slot listed: its points are the first `follow`
        // wrote; its verdict lands at index 1.
        let gate = ByTrack::default();
        let points = [points_at(2.0), points_at(9.0)];
        let listed = ([Some(&two), None], [1, 0], 1);
        let second = answers(
            &gate,
            &listed,
            [None, Some(b)],
            &[present, None],
            &points,
            size,
        )
        .0;
        assert_eq!(second.targets, [None, entry(b, false)]);
        assert_eq!(*gate.calls.borrow(), [(b, 2.0)]);
        // `NotPresent`: no call, no entry.
        let gate = ByTrack::default();
        let points = [points_at(1.0), points_at(2.0)];
        let listed = ([Some(&one), Some(&two)], [0, 1], 2);
        let results = [Some(Followed::NotPresent), present];
        let one_absent = answers(&gate, &listed, [Some(a), Some(b)], &results, &points, size).0;
        assert_eq!(one_absent.targets, [None, entry(b, false)]);
        assert_eq!(*gate.calls.borrow(), [(b, 2.0)]);
    }

    /// A gate that refuses every face.
    struct Refuses;

    impl MaskGate for Refuses {
        fn readiness(&self, _: &FaceTrack, _: &Points, _: FrameSize) -> Readiness {
            Readiness {
                ready: false,
                ready_to_start: false,
            }
        }
    }

    fn pose_size() -> FrameSize {
        FrameSize::new(128, 72).unwrap()
    }

    /// Generated mesh points of a frontal face centred at `x`, asserted
    /// poseable at [`pose_size`], so that "no pose" in a test below is the
    /// verdict's doing, not the fit's.
    fn poseable_at(x: f32) -> Points {
        let spec = garim_vision::hooks::FaceSpec {
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            centre: [x, 36.0],
            eye_distance: 20.0,
        };
        let (points, _) = garim_vision::hooks::plausible_face(spec, pose_size()).unwrap();
        assert!(
            garim_vision::face_pose(&points, pose_size()).is_ok(),
            "premise: the face at {x} is poseable"
        );
        points
    }

    /// Only the second slot listed (listing index 0, slot 1): its pose is
    /// at slot 1, none at slot 0.
    #[test]
    fn a_pose_lands_at_its_targets_slot() {
        let two = track(2, FACE_2);
        let points = [poseable_at(60.0), poseable_at(70.0)];
        let listed = ([Some(&two), None], [1, 0], 1);
        let present = Some(Followed::Landmarks(CropSource::Detection));
        let (readiness, poses) = answers(
            &ByTrack::default(),
            &listed,
            [None, Some(TrackId(2))],
            &[present, None],
            &points,
            pose_size(),
        );
        assert!(readiness.targets[1].is_some_and(|target| target.ready));
        assert!(poses[0].is_none(), "a pose at the listing index");
        assert!(poses[1].is_some(), "no pose at the target's slot");
    }

    /// Only the second slot listed, a different poseable face beside the
    /// one `follow` wrote first: the pose at slot 1 is, bit for bit,
    /// `face_pose` of the points `follow` wrote for it, not of the others.
    #[test]
    fn the_planned_pose_is_face_pose_of_that_slots_points() {
        let two = track(2, FACE_2);
        let points = [poseable_at(60.0), poseable_at(70.0)];
        let own = garim_vision::face_pose(&points[0], pose_size()).unwrap();
        let other = garim_vision::face_pose(&points[1], pose_size()).unwrap();
        assert!(own != other, "premise: the two faces' poses differ");
        let listed = ([Some(&two), None], [1, 0], 1);
        let present = Some(Followed::Landmarks(CropSource::Detection));
        let (_, poses) = answers(
            &ByTrack::default(),
            &listed,
            [None, Some(TrackId(2))],
            &[present, None],
            &points,
            pose_size(),
        );
        assert!(poses[1] == Some(own), "not face_pose of its own points");
    }

    #[test]
    fn no_pose_is_planned_for_a_face_the_gate_refuses() {
        let (one, two) = (track(1, FACE_1), track(2, FACE_2));
        let points = [poseable_at(60.0), poseable_at(70.0)];
        let listed = ([Some(&one), Some(&two)], [0, 1], 2);
        let present = Some(Followed::Landmarks(CropSource::Detection));
        let (readiness, poses) = answers(
            &Refuses,
            &listed,
            [Some(TrackId(1)), Some(TrackId(2))],
            &[present; 2],
            &points,
            pose_size(),
        );
        assert!(readiness.targets.iter().flatten().all(|t| !t.ready));
        assert!(poses.iter().all(Option::is_none));
    }

    /// Track 2 is `ready` alone under [`ByTrack`]: it gets its pose, so the
    /// pose follows `ready`, not `ready_to_start`.
    #[test]
    fn a_keep_only_face_gets_its_pose() {
        let two = track(2, FACE_2);
        let points = [poseable_at(64.0), poseable_at(70.0)];
        let listed = ([Some(&two), None], [0, 0], 1);
        let present = Some(Followed::Landmarks(CropSource::Detection));
        let (readiness, poses) = answers(
            &ByTrack::default(),
            &listed,
            [Some(TrackId(2)), None],
            &[present, None],
            &points,
            pose_size(),
        );
        let target = readiness.targets[0].unwrap();
        assert!(target.ready && !target.ready_to_start, "premise: keep only");
        assert!(poses[0].is_some());
    }

    #[test]
    fn a_listed_target_without_a_track_is_an_error() {
        let tracks = [track(1, FACE_1), track(2, FACE_2)];
        let (found, slot_of, count) = tracks_for([None, Some(TrackId(2))], &tracks).unwrap();
        assert_eq!(
            found.map(|t| t.map(FaceTrack::id)),
            [Some(TrackId(2)), None]
        );
        assert_eq!((slot_of[0], count), (1, 1));
        let made_up = tracks_for([Some(TrackId(1)), Some(TrackId(99))], &tracks);
        assert_eq!(made_up.err(), Some(POSE_RETRY));
    }

    #[test]
    fn the_clear_site_clears_once_after_a_followed_frame_and_not_again() {
        let mut bench = bench_following_a_face();
        assert!(
            !bench.stages.landmarks.following.followed,
            "not taken at the clear site"
        );
        // Off the style: the frame is not followed, so the site clears.
        bench.settings = settings();
        assert_eq!(bench.frame(500, &[FACE_1]), PolicyOutput::Covered);
        assert_eq!(bench.faces_held(), NONE_HELD);
        assert!(!bench.stages.landmarks.following.holds);
        // Nothing is held, so the next unfollowed frame writes nothing.
        bench.frame(600, &[FACE_1]);
        assert!(!bench.stages.landmarks.following.holds);
        assert!(!bench.stages.landmarks.following.followed);
    }

    #[test]
    fn the_points_are_zero_after_every_way_out_of_the_landmark_frame() {
        let mut bench = bench_following_a_face();
        assert!(bench.points_are_zero(), "after a followed frame");
        let marks = bench.stages.landmarks.landmarker.as_mut().unwrap();
        marks.fail = Some(POSE_RETRY);
        assert_eq!(bench.frame(500, &[FACE_1]), PolicyOutput::Neutral);
        assert!(bench.points_are_zero(), "after a run's error");
    }

    /// A bench following face 1 whose next frame panics in `frame_done`,
    /// after the run wrote the points; the loop's `catch` and `restart`.
    fn bench_after_a_panic_in_frame_done() -> Bench {
        let mut bench = bench_following_a_face();
        let marks = bench.stages.landmarks.landmarker.as_mut().unwrap();
        marks.panic_in_frame_done = true;
        bench.stages.detector = Some(Faces(vec![detection(face(FACE_1))]));
        assert_eq!(catch(|| bench.deliver(500)), None, "no panic");
        bench.stages.restart(&mut bench.plan, Some(at(500)));
        bench
    }

    #[test]
    fn the_points_are_zero_after_a_panic_in_the_gate() {
        let mut bench = bench_following_a_face();
        bench.stages.gate.panic = true;
        assert!(panicked_at(&mut bench, 500));
        assert!(bench.points_are_zero());
        assert_eq!(bench.stages.landmarks.failures.count, 1, "not counted");
    }

    #[test]
    fn the_points_are_zero_after_a_panic_in_frame_done() {
        let bench = bench_after_a_panic_in_frame_done();
        assert!(bench.points_are_zero());
    }

    #[test]
    fn a_panic_in_inference_under_the_mask_hold_leaves_no_followed_face() {
        // Fails without `restart`'s forget: `follow` returned before the
        // panic, so the follower still held face 1.
        let bench = bench_after_a_panic_in_frame_done();
        assert_eq!(bench.faces_held(), NONE_HELD);
        let following = &bench.stages.landmarks.following;
        assert!(!following.holds && !following.followed);
        assert!(bench.stages.landmarks.landmarker.is_none());
    }

    #[test]
    fn a_frame_of_another_size_forgets_the_followed_faces() {
        // A frame of another size in the same capture generation, which the
        // fake capture cannot deliver to a loop: the bench's frames keep
        // their size and the loop is told to expect another. Fails without
        // the clear: nothing else forgets face 1 on this frame.
        let mut bench = bench_following_a_face();
        let size = bench.context.size;
        bench.context.size = FrameSize::new(64, 36).unwrap();
        assert_eq!(bench.frame(500, &[FACE_1]), PolicyOutput::Neutral);
        assert_eq!(bench.faces_held(), NONE_HELD);
        bench.context.size = size;
    }

    #[test]
    fn a_detector_that_fails_to_rebuild_leaves_no_followed_face() {
        // After a `Restart` the detector is gone; its rebuild fails. Fails
        // without the clear: nothing else forgets face 1 on that frame.
        let mut bench = bench_following_a_face();
        bench.stages.detector = None;
        bench.stages.make_detector = || {
            Err(StageError {
                stage: Stage::Detect,
                recovery: Recovery::Restart,
            })
        };
        let state = bench.deliver(500);
        assert!(matches!(state, Some(super::InferenceState::Failed(_))));
        assert_eq!(bench.faces_held(), NONE_HELD);
    }

    #[test]
    fn a_capture_timeout_clears_the_follower() {
        // Fails without the clear: a timeout is not followed.
        let mut bench = bench_following_a_face();
        bench.error(StageError::capture(CaptureErrorKind::Timeout));
        assert_eq!(bench.faces_held(), NONE_HELD);
    }

    #[test]
    fn a_capture_error_clears_the_follower() {
        // Fails without the clear: a capture error is not followed.
        let mut bench = bench_following_a_face();
        bench.error(StageError::capture(CaptureErrorKind::NotFound));
        assert_eq!(bench.faces_held(), NONE_HELD);
    }

    #[test]
    fn an_unavailable_landmarker_leaves_no_followed_face() {
        // The landmarker failed for good after face 1 was followed: the
        // frame is planned with no landmark answers, so face 1 is blurred.
        // Fails without the clear: the unavailable frame does not follow.
        let mut bench = bench_following_a_face();
        bench.stages.landmarks.landmarker = None;
        bench.stages.landmarks.closed = true;
        assert_eq!(bench.frame(500, &[FACE_1]), PolicyOutput::Covered);
        let region = bench.region_at(FACE_1).map(CoverRegion::draw);
        assert_eq!(region, Some(RegionDraw::Blur));
        assert_eq!(bench.faces_held(), NONE_HELD);
    }

    fn at(millis: u64) -> CaptureTime {
        CaptureTime::from_duration(Duration::from_millis(millis))
    }

    /// `failures` after a failure at each of `times`, with whether the last
    /// one closed.
    fn failed_at(failures: &mut Failures, times: &[u64]) -> bool {
        times
            .iter()
            .fold(false, |_, &millis| failures.failed(at(millis)))
    }

    /// A stretch built at `start` with `good` good frames.
    fn stretch(start: u64, good: u8) -> Failures {
        let mut failures = Failures::default();
        failures.built(at(start));
        (0..good).for_each(|_| failures.good_frame());
        failures
    }

    #[test]
    fn the_third_failure_without_a_stable_stretch_closes() {
        let mut failures = stretch(0, 0);
        assert!(!failed_at(&mut failures, &[100, 200]));
        assert_eq!(failures.count, 2);
        assert!(failures.failed(at(300)));
        assert_eq!(failures.count, GIVE_UP_AFTER);
    }

    #[test]
    fn a_failure_after_a_stable_stretch_is_forgiven_and_counts_nothing() {
        let mut failures = stretch(0, 0);
        assert!(!failed_at(&mut failures, &[100, 200]));
        failures.built(at(300));
        (0..STABLE_FRAMES).for_each(|_| failures.good_frame());
        assert!(!failures.failed(at(30_300)));
        assert_eq!(failures.count, 0);
        // A new stretch began at the forgiven failure.
        assert_eq!((failures.since, failures.good), (Some(at(30_300)), 0));
        assert!(!failed_at(&mut failures, &[30_400, 30_500]));
        assert!(failures.failed(at(30_600)));
    }

    #[test]
    fn exactly_thirty_seconds_and_exactly_ten_good_frames_is_stable() {
        let mut stable = stretch(1_000, STABLE_FRAMES);
        stable.count = 2;
        assert!(!stable.failed(at(31_000)));
        assert_eq!(stable.count, 0);
        let mut short = stretch(1_000, STABLE_FRAMES);
        short.count = 2;
        let just_short = CaptureTime::from_duration(Duration::from_micros(30_999_999));
        assert!(short.failed(just_short), "29.999999 s is stable");
        let mut few = stretch(1_000, STABLE_FRAMES - 1);
        few.count = 2;
        assert!(few.failed(at(31_000)), "nine good frames is stable");
    }

    #[test]
    fn a_capture_time_that_went_back_is_not_stable() {
        let mut failures = stretch(40_000, STABLE_FRAMES);
        assert!(!failures.failed(at(1_000)));
        assert_eq!(failures.count, 1);
    }

    #[test]
    fn a_failure_with_no_stretch_start_counts() {
        let mut failures = Failures::default();
        (0..STABLE_FRAMES).for_each(|_| failures.good_frame());
        assert!(!failures.failed(at(60_000)));
        assert_eq!(failures.count, 1);
    }

    #[test]
    fn built_starts_a_new_stretch_and_keeps_the_count() {
        let mut failures = stretch(0, 4);
        assert!(!failures.failed(at(100)));
        failures.good_frame();
        failures.built(at(500));
        assert_eq!(
            failures,
            Failures {
                count: 1,
                since: Some(at(500)),
                good: 0,
            }
        );
    }

    #[test]
    fn the_counters_saturate() {
        let mut failures = stretch(0, u8::MAX);
        assert_eq!(failures.good, STABLE_FRAMES);
        failures.good_frame();
        assert_eq!(failures.good, STABLE_FRAMES);
        assert!(failed_at(&mut failures, &[1, 2, 3, 4, 5]));
        assert_eq!(failures.count, GIVE_UP_AFTER);
    }

    #[test]
    fn forgive_clears_the_fatal_flag_the_back_off_and_the_count_and_keeps_the_stretch() {
        let mut stage = LandmarkStage::new(|| Ok(Marks::default()));
        stage.closed = true;
        stage.backoff = Some((at(100), POSE_RESTART));
        stage.failures = Failures {
            count: 2,
            since: Some(at(100)),
            good: 7,
        };
        stage.forgive();
        assert!(!stage.closed);
        assert_eq!(stage.backoff, None);
        let kept = Failures {
            count: 0,
            since: Some(at(100)),
            good: 7,
        };
        assert_eq!(stage.failures, kept);
    }

    /// The good frames counted after styled frames at 0 to `last` ms, 100 ms
    /// apart, with the faces at `xs`, from a landmarker made by `make`.
    /// `landmark_frame`'s `Ok(gave)` is read through its one consumer,
    /// `Failures::good_frame`; the build on the first frame starts the
    /// stretch at 0.
    fn good_frames(make: MakeMarks, last: u64, xs: &[i32]) -> u8 {
        let mut bench = Bench::styled();
        bench.stages.landmarks.make = make;
        for millis in (0..=last).step_by(100) {
            assert_eq!(bench.frame(millis, xs), PolicyOutput::Covered);
        }
        bench.stages.landmarks.failures.good
    }

    #[test]
    fn landmark_frame_gives_true_only_when_a_listed_face_gave_landmarks() {
        let present: MakeMarks = || Ok(Marks::default());
        // Frames 0 to 200 ms: the track is not confirmed, no target.
        assert_eq!(good_frames(present, 200, &[FACE_1]), 0, "no target");
        // Runs at 300 and 400 ms whose only face is not present.
        let absent: MakeMarks = || {
            Ok(Marks {
                absent_left_of: f32::MAX,
                ..Marks::default()
            })
        };
        assert_eq!(good_frames(absent, 400, &[FACE_1]), 0, "not present");
        // Face 1 not present, face 2 present, on the runs at 300 and 400 ms.
        let one_of_two: MakeMarks = || {
            Ok(Marks {
                absent_left_of: 50.0,
                ..Marks::default()
            })
        };
        let good = good_frames(one_of_two, 400, &[FACE_1, FACE_2]);
        assert_eq!(good, 2, "one of two faces gave landmarks");
    }

    /// Marks `bench`'s landmark stage as closed with a back-off and a count.
    fn close_the_stage(bench: &mut Bench) {
        let landmarks = &mut bench.stages.landmarks;
        (landmarks.closed, landmarks.backoff) = (true, Some((at(0), POSE_RESTART)));
        landmarks.failures.count = GIVE_UP_AFTER;
    }

    fn forgiven(bench: &Bench) -> bool {
        let landmarks = &bench.stages.landmarks;
        !landmarks.closed && landmarks.backoff.is_none() && landmarks.failures.count == 0
    }

    #[test]
    fn a_frame_off_the_style_forgives_even_when_its_size_or_detector_fails() {
        // Another size: the frame fails the size check.
        let mut bench = Bench::new();
        close_the_stage(&mut bench);
        bench.context.size = FrameSize::new(64, 36).unwrap();
        assert_eq!(bench.frame(0, &[FACE_1]), PolicyOutput::Neutral);
        assert!(forgiven(&bench), "another size");
        // No detector, and its build fails.
        let mut bench = Bench::new();
        close_the_stage(&mut bench);
        bench.stages.make_detector = || {
            Err(StageError {
                stage: Stage::Detect,
                recovery: Recovery::Restart,
            })
        };
        let state = bench.deliver(0);
        assert!(matches!(state, Some(super::InferenceState::Failed(_))));
        assert!(forgiven(&bench), "no detector");
    }

    #[test]
    fn closing_logs_one_line() {
        let mut stage = LandmarkStage::new(|| Ok(Marks::default()));
        stage.landmarker = Some(Marks::default());
        stage.backoff = Some((at(100), POSE_RESTART));
        let text = crate::test_log::captured(|| stage.close());
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 1, "{text}");
        assert!(lines[0].contains("WARN"), "{text}");
        assert!(
            lines[0].ends_with("the face landmark stage keeps failing; faces are blurred"),
            "{text}"
        );
        assert!(stage.landmarker.is_none() && stage.closed && stage.backoff.is_none());
    }

    /// Plans a frame at `millis` with face 1 on `bench` inside the loop's
    /// `catch`, and on a panic runs the loop's `restart` with the frame's
    /// time; returns whether it panicked.
    fn panicked_at(bench: &mut Bench, millis: u64) -> bool {
        bench.stages.detector = Some(Faces(vec![detection(face(FACE_1))]));
        let panicked = catch(|| bench.deliver(millis)).is_none();
        if panicked {
            bench.stages.restart(&mut bench.plan, Some(at(millis)));
        }
        panicked
    }

    #[test]
    fn a_panic_in_the_factory_in_a_run_or_in_frame_done_is_counted() {
        let mut bench = bench_following_a_face();
        let marks = bench.stages.landmarks.landmarker.as_mut().unwrap();
        marks.panic_in_run = true;
        assert!(panicked_at(&mut bench, 500));
        assert_eq!(bench.stages.landmarks.failures.count, 1, "the run");
        // The factory: the landmarker was dropped by `restart`.
        bench.stages.landmarks.make = || panic!("scripted panic in the factory");
        assert!(panicked_at(&mut bench, 600));
        assert_eq!(bench.stages.landmarks.failures.count, 2, "the factory");
        // `frame_done`: a fresh bench, so the count starts from nothing.
        let mut bench = bench_following_a_face();
        let marks = bench.stages.landmarks.landmarker.as_mut().unwrap();
        marks.panic_in_frame_done = true;
        assert!(panicked_at(&mut bench, 500));
        let landmarks = &bench.stages.landmarks;
        assert_eq!(landmarks.failures.count, 1, "frame_done");
        assert!(!landmarks.following.at_work, "taken by restart");
    }

    /// A detector that panics on every frame.
    struct Panics;

    impl Detect for Panics {
        fn detect(&mut self, _frame: &Frame<'_>) -> Result<&[Detection], StageError> {
            panic!("scripted detector panic")
        }
    }

    #[test]
    fn a_detector_panic_is_not_counted() {
        // After frames that ran landmarks: the mark is clear when the
        // detector runs. A bench of its own type, as `Faces` cannot panic.
        let mut bench = bench_following_a_face();
        let mut stages = Stages::new(
            (|| Ok(Panics)) as fn() -> Result<Panics, StageError>,
            (|| Ok(Marks::default())) as MakeMarks,
            Verdicts::default(),
        );
        mem::swap(&mut stages.landmarks, &mut bench.stages.landmarks);
        stages.detector = Some(Panics);
        bench.camera.deliver(&bench.picture.picture(), at(500));
        let next = bench.receiver.next_frame(Duration::from_secs(1));
        let (context, settings) = (&bench.context, bench.settings);
        assert!(catch(|| stages.plan(context, settings, &next, &mut bench.plan)).is_none());
        stages.restart(&mut bench.plan, Some(at(500)));
        assert_eq!(stages.landmarks.failures.count, 0);
        assert!(!stages.landmarks.closed);
    }

    #[test]
    fn three_panicking_builds_close_the_stage() {
        let mut bench = Bench::styled();
        bench.stages.landmarks.make = || panic!("scripted panic in the factory");
        for millis in [0, 100] {
            assert!(panicked_at(&mut bench, millis));
            assert!(!bench.stages.landmarks.closed, "closed at {millis}");
        }
        assert!(panicked_at(&mut bench, 200));
        assert!(bench.stages.landmarks.closed, "not closed");
        // Closed: no build on the next frame, which plans face 1 blurred.
        assert!(!panicked_at(&mut bench, 300));
    }

    /// A detector that finds face 1 and says so on `seen`.
    struct SeenFace {
        found: Vec<Detection>,
        seen: mpsc::Sender<()>,
    }

    impl Detect for SeenFace {
        fn detect(&mut self, _frame: &Frame<'_>) -> Result<&[Detection], StageError> {
            let _ = self.seen.send(());
            Ok(&self.found)
        }
    }

    /// A landmark model whose first run says so on `entered` and waits on
    /// `release`.
    struct GatedMarks {
        gate: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
        inner: Marks,
    }

    impl Landmarks for GatedMarks {
        fn landmarks(
            &mut self,
            frame: &Frame<'_>,
            crop: LandmarkCrop,
            out: &mut [MeshPoint; MESH_POINTS],
        ) -> Result<f32, StageError> {
            if let Some((entered, release)) = self.gate.take() {
                entered.send(()).unwrap();
                release.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            self.inner.landmarks(frame, crop, out)
        }

        fn frame_done(&mut self) {}
    }

    #[test]
    fn the_loop_end_forgets_the_followed_faces() {
        // The stop comes while a followed frame is being planned, so the
        // loop ends right after it, before any frame that would clear.
        let size = FrameSize::new(128, 72).unwrap();
        let capture = FakeCapture::new();
        let (mut camera, mut receivers) = open_fake(&capture, size, NonZeroU8::MIN).unwrap();
        let mut context = context(size);
        // Long in both senses: no real timeout clears the follower while
        // the test paces, and no gap in capture time does either.
        context.limits.capture_timeout = Duration::from_secs(5);
        context.frame_wait = Duration::from_secs(5);
        let mut styled = settings();
        styled.render.mask_hold = true;
        styled.render.style = CoverStyle::Mask;
        *lock(&context.shared.settings) = styled;
        let (seen, detected) = mpsc::channel();
        let (entered, ran) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let mut gate = Some((entered, released));
        let make_detector = move || {
            Ok(SeenFace {
                found: vec![detection(face(FACE_1))],
                seen: seen.clone(),
            })
        };
        let make_landmarker = move || {
            Ok(GatedMarks {
                gate: gate.take(),
                inner: Marks::default(),
            })
        };
        let mut stages = Stages::new(make_detector, make_landmarker, Verdicts::default());
        let picture = FakePicture::marker(Layout::Bgra, size);
        let receiver = receivers.remove(0);
        std::thread::scope(|scope| {
            let (context, stages) = (&context, &mut stages);
            scope.spawn(move || run_stages(context, receiver, stages, CoverPlan::new()));
            for millis in [0, 100, 200, 300] {
                let time = CaptureTime::from_duration(Duration::from_millis(millis));
                camera.deliver(&picture.picture(), time);
                detected.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            ran.recv_timeout(Duration::from_secs(5)).unwrap();
            context.shared.request_stop();
            release.send(()).unwrap();
        });
        let landmarks = &stages.landmarks;
        assert_eq!(format!("{:?}", landmarks.follower), NONE_HELD);
        assert!(!landmarks.following.holds);
        let points = landmarks.points.iter().flatten();
        assert!(points.copied().all(|point| point == ZERO_POINT));
    }

    // The detector given up for good.

    const DETECT_RETRY: StageError = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    const DETECT_RESTART: StageError = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Restart,
    };
    const DETECT_FATAL: StageError = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Fatal,
    };

    /// What a scripted detector does on its runs.
    #[derive(Clone, Copy, Debug)]
    enum Run {
        /// Succeeds, finding no face.
        Find,
        /// Succeeds, finding face 1.
        Face,
        Fail(StageError),
        Panic,
    }

    /// A detector that does what the rig's script says on every run, with
    /// face 1's detection for `Run::Face`.
    struct Scripted(Rc<Cell<Run>>, Vec<Detection>);

    impl Detect for Scripted {
        fn detect(&mut self, _frame: &Frame<'_>) -> Result<&[Detection], StageError> {
            match self.0.get() {
                Run::Find => Ok(&[]),
                Run::Face => Ok(&self.1),
                Run::Fail(error) => Err(error),
                Run::Panic => panic!("scripted detector panic"),
            }
        }
    }

    type MakeScripted = Box<dyn FnMut() -> Result<Scripted, StageError>>;

    /// Stages with a scripted detector, fed frames 33 ms apart from a
    /// bench's camera inside the loop's `catch`, with its `restart` after a
    /// panic. The capture timeout (the back-off) is the bench's 100 ms.
    struct Rig {
        bench: Bench,
        stages: Stages<Scripted, MakeScripted, Marks, MakeMarks, Verdicts>,
        run: Rc<Cell<Run>>,
        /// Builds the factory was asked for.
        builds: Rc<Cell<u32>>,
        /// `Some`: every build fails with it.
        refuse: Rc<Cell<Option<StageError>>>,
        millis: u64,
    }

    impl Rig {
        /// A rig whose detector fails every run with `DETECT_RETRY`.
        fn new() -> Rig {
            let run = Rc::new(Cell::new(Run::Fail(DETECT_RETRY)));
            let builds = Rc::new(Cell::new(0));
            let refuse = Rc::new(Cell::new(None));
            let make: MakeScripted = {
                let (run, builds, refuse) = (run.clone(), builds.clone(), refuse.clone());
                Box::new(move || {
                    builds.set(builds.get() + 1);
                    match refuse.get() {
                        Some(error) => Err(error),
                        None => Ok(Scripted(run.clone(), vec![detection(face(FACE_1))])),
                    }
                })
            };
            let make_marks: MakeMarks = || Ok(Marks::default());
            Rig {
                bench: Bench::new(),
                stages: Stages::new(make, make_marks, Verdicts::default()),
                run,
                builds,
                refuse,
                millis: 0,
            }
        }

        /// Plans the next frame; `None` when it panicked (and was restarted).
        fn frame(&mut self) -> Option<super::InferenceState> {
            let millis = self.millis;
            self.millis += 33;
            let bench = &mut self.bench;
            bench.camera.deliver(&bench.picture.picture(), at(millis));
            let next = bench.receiver.next_frame(Duration::from_secs(1));
            assert!(next.is_ok());
            let stages = &mut self.stages;
            let (context, settings, plan) = (&bench.context, bench.settings, &mut bench.plan);
            let planned = catch(|| stages.plan(context, settings, &next, plan));
            if planned.is_none() {
                drop(next);
                stages.restart(plan, Some(at(millis)));
            }
            planned.flatten()
        }

        /// Plans `n` frames running `run`; returns the last one's state.
        fn frames(&mut self, n: usize, run: Run) -> Option<super::InferenceState> {
            self.run.set(run);
            (0..n).fold(None, |_, _| self.frame())
        }

        fn error(&mut self, error: StageError) {
            let bench = &mut self.bench;
            let (context, settings) = (&bench.context, bench.settings);
            self.stages
                .plan(context, settings, &Err(error), &mut bench.plan);
        }

        fn given_up(&self) -> bool {
            self.stages.for_good
        }
    }

    #[test]
    fn thirty_failed_frames_in_a_row_give_the_detector_up() {
        let mut rig = Rig::new();
        rig.frames(29, Run::Fail(DETECT_RETRY));
        assert!(!rig.given_up(), "given up after 29");
        rig.frames(1, Run::Fail(DETECT_RETRY));
        assert!(rig.given_up(), "not given up after 30");
        assert_eq!(rig.stages.fatal, Some(DETECT_RETRY));
        assert!(rig.stages.detector.is_none());
        assert_eq!(GIVE_UP_AFTER_FRAMES, 30);
    }

    #[test]
    fn the_thirtieth_failure_reports_failed_not_running() {
        let mut rig = Rig::new();
        let after_29 = rig.frames(29, Run::Fail(DETECT_RETRY));
        assert_eq!(after_29, Some(super::InferenceState::Running));
        let failed = Some(super::InferenceState::Failed(DETECT_RETRY));
        assert_eq!(rig.frames(1, Run::Fail(DETECT_RETRY)), failed);
        // Every later frame says so too, and is neutral.
        assert_eq!(rig.frames(5, Run::Find), failed);
        assert_eq!(rig.bench.plan.policy(), PolicyOutput::Neutral);
    }

    #[test]
    fn a_success_after_twenty_nine_failures_starts_the_count_again() {
        let mut rig = Rig::new();
        rig.frames(29, Run::Fail(DETECT_RETRY));
        rig.frames(1, Run::Find);
        rig.frames(29, Run::Fail(DETECT_RETRY));
        assert!(!rig.given_up());
        rig.frames(1, Run::Fail(DETECT_RETRY));
        assert!(rig.given_up());
    }

    #[test]
    fn a_failed_build_gives_the_detector_up_at_once() {
        let mut rig = Rig::new();
        rig.refuse.set(Some(DETECT_FATAL));
        let state = rig.frame();
        assert_eq!(state, Some(super::InferenceState::Failed(DETECT_FATAL)));
        assert!(rig.given_up());
        assert_eq!(rig.stages.fatal, Some(DETECT_FATAL));
    }

    #[test]
    fn a_fatal_run_is_failed_but_not_given_up() {
        let mut rig = Rig::new();
        let state = rig.frames(1, Run::Fail(DETECT_FATAL));
        assert_eq!(state, Some(super::InferenceState::Failed(DETECT_FATAL)));
        rig.frames(40, Run::Fail(DETECT_RETRY));
        assert!(!rig.given_up());
        assert_eq!(rig.builds.get(), 1, "built again after a fatal run");
    }

    #[test]
    fn backoff_frames_count_as_failed_frames() {
        // Frames 33 ms apart, a back-off of 100 ms: a build on frames 1, 5,
        // 9 ... 29, each run `Restart`, the frames between them backing off.
        let mut rig = Rig::new();
        rig.frames(29, Run::Fail(DETECT_RESTART));
        assert!(!rig.given_up());
        rig.frames(1, Run::Fail(DETECT_RESTART));
        assert!(rig.given_up());
        assert_eq!(rig.builds.get(), 8);
        rig.frames(10, Run::Fail(DETECT_RESTART));
        assert_eq!(rig.builds.get(), 8, "built after it was given up");
    }

    #[test]
    fn a_panic_in_the_detector_counts_and_one_elsewhere_does_not() {
        let mut rig = Rig::new();
        rig.frames(29, Run::Panic);
        assert_eq!(rig.stages.detect_failures, 29);
        assert!(!rig.given_up());
        // A panic in the landmarker's factory, before the detector runs.
        rig.bench.settings.render.mask_hold = true;
        rig.bench.settings.render.style = CoverStyle::Mask;
        rig.stages.landmarks.make = || panic!("scripted panic in the factory");
        assert_eq!(rig.frames(1, Run::Find), None, "no panic");
        assert!(!rig.given_up(), "a panic outside the detector counted");
        assert_eq!(rig.stages.detect_failures, 29);
        assert!(!rig.stages.detecting);
        rig.bench.settings = settings();
        rig.frames(1, Run::Find);
        assert_eq!(
            rig.stages.detect_failures, 0,
            "a success did not reset the count"
        );
        rig.frames(30, Run::Panic);
        assert!(rig.given_up());
        assert_eq!(rig.stages.fatal, Some(DETECT_PANICKED));
    }

    #[test]
    fn capture_errors_do_not_count_or_reset() {
        let mut rig = Rig::new();
        rig.frames(29, Run::Fail(DETECT_RETRY));
        for _ in 0..20 {
            rig.error(StageError::capture(CaptureErrorKind::Timeout));
            rig.error(StageError::capture(CaptureErrorKind::NotFound));
        }
        assert!(!rig.given_up());
        assert_eq!(rig.stages.detect_failures, 29);
        rig.frames(1, Run::Fail(DETECT_RETRY));
        assert!(rig.given_up());
    }

    #[test]
    fn frames_of_another_size_do_not_count_or_reset() {
        let mut rig = Rig::new();
        rig.frames(29, Run::Fail(DETECT_RETRY));
        let size = rig.bench.context.size;
        rig.bench.context.size = FrameSize::new(64, 36).unwrap();
        rig.frames(40, Run::Find);
        rig.bench.context.size = size;
        assert!(!rig.given_up());
        assert_eq!(rig.stages.detect_failures, 29);
        rig.frames(1, Run::Fail(DETECT_RETRY));
        assert!(rig.given_up());
    }

    #[test]
    fn landmark_failures_do_not_count() {
        let mut rig = Rig::new();
        rig.frames(29, Run::Fail(DETECT_RETRY));
        rig.bench.settings.render.mask_hold = true;
        rig.bench.settings.render.style = CoverStyle::Mask;
        rig.stages.landmarks.make = || Err(POSE_RESTART);
        let state = rig.frames(1, Run::Find);
        assert_eq!(state, Some(super::InferenceState::Running), "not FailedNow");
        assert!(rig.stages.landmarks.closed, "premise: the build failed");
        assert!(!rig.given_up());
        assert_eq!(rig.stages.detect_failures, 29);
    }

    /// A detector that reports an error of another stage than `Detect` is
    /// not counted as failing (the real detector reports only `Detect`): it
    /// neither counts nor resets, and a success after it plans as before.
    #[test]
    fn errors_of_another_stage_never_give_the_detector_up() {
        let track_retry = StageError {
            stage: Stage::Track,
            recovery: Recovery::Retry,
        };
        let mut rig = Rig::new();
        let state = rig.frames(40, Run::Fail(track_retry));
        assert_eq!(state, Some(super::InferenceState::Running));
        assert!(!rig.given_up());
        assert_eq!(rig.stages.fatal, None);
        assert_eq!(rig.stages.fatal.filter(|_| rig.stages.for_good), None);
        // A face then: covered once the start-up window every error opens
        // (one grace period) has passed, as after any error.
        let grace = rig.bench.context.policy.grace_period().as_millis() as usize;
        let state = rig.frames(grace / 33 + 2, Run::Face);
        assert_eq!(state, Some(super::InferenceState::Running));
        assert_eq!(rig.bench.plan.policy(), PolicyOutput::Covered);
        assert_eq!(rig.stages.detect_failures, 0);
        // Between two detector failures it neither resets nor counts.
        rig.frames(28, Run::Fail(DETECT_RETRY));
        rig.frames(5, Run::Fail(track_retry));
        rig.frames(1, Run::Fail(DETECT_RETRY));
        assert_eq!(rig.stages.detect_failures, 29);
        assert!(!rig.given_up());
    }

    #[test]
    fn a_given_up_detector_is_never_built_again() {
        let mut rig = Rig::new();
        rig.frames(30, Run::Fail(DETECT_RETRY));
        assert!(rig.given_up());
        let builds = rig.builds.get();
        rig.frames(40, Run::Find);
        assert_eq!(rig.builds.get(), builds);
        assert!(rig.stages.detector.is_none());
    }
}
