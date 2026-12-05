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
    CaptureErrorKind, CaptureTime, CoverPlan, CoverPolicy, CoverStyle, FaceTrack, Frame,
    FrameStamp, LandmarkTarget, MESH_POINTS, MaskReadiness, MeshPoint, PersonSignal, PolicyConfig,
    PolicyInput, Recovery, Stage, StageError, TrackId,
};
use garim_vision::{FaceTracker, Followed, LandmarkFollower};

use super::handoff::Pair;
use super::status::InferenceState;
use super::{Context, Detect, Landmarks, Settings, catch};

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

/// `garim-core` exports no zero point; the points are zeroed with this.
const ZERO_POINT: MeshPoint = MeshPoint {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

type Points = [MeshPoint; MESH_POINTS];

/// The stages one inference thread owns.
struct Stages<D, F, L, G> {
    make_detector: F,
    detector: Option<D>,
    /// Set by a `Fatal` error; no detector is built again.
    fatal: Option<StageError>,
    /// Capture time and error of the last failed build that was not
    /// `Fatal`, or of the last `Restart` from `detect`: no detector is
    /// built until a capture timeout of capture time has passed since.
    backoff: Option<(CaptureTime, StageError)>,
    tracker: FaceTracker,
    policy: CoverPolicy,
    landmarks: LandmarkStage<L, G>,
}

/// The landmark stage's state: the model with its build state, the
/// follower, and the points of the frame being planned.
struct LandmarkStage<L, G> {
    make: G,
    landmarker: Option<L>,
    /// A `Fatal` build or run: no landmarker is built again in this loop;
    /// kept across `restart`, as the detector's is.
    fatal: Option<StageError>,
    /// As the detector's: no build until a capture timeout of capture time
    /// after it began.
    backoff: Option<(CaptureTime, StageError)>,
    follower: LandmarkFollower,
    /// Two faces' points; made once; all zero whenever `landmark_frame` is
    /// not running.
    points: Box<[Points; 2]>,
    /// Capture time of the last frame that called `follow` (the gap rule).
    /// Written only by such a frame.
    last_followed: Option<CaptureTime>,
    /// The frame being planned called `follow`; taken at the clear site.
    followed: bool,
    /// The follower may hold a face (a `follow` since the last clear), so
    /// a loop not under the style writes nothing per frame: one `clear`
    /// overwrites about 34 kB of filters.
    holds: bool,
}

/// Whether the landmarker can run on this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ready {
    Yes,
    /// Its build failed on this frame.
    FailedNow(StageError),
    /// Its build failed for good, or its back-off is running.
    Unavailable(StageError),
}

pub(super) fn run<D, F, L, G>(
    context: &Context,
    receiver: FrameReceiver,
    make_detector: F,
    make_landmarker: G,
    plan: CoverPlan,
) where
    D: Detect,
    F: FnMut() -> Result<D, StageError>,
    L: Landmarks,
    G: FnMut() -> Result<L, StageError>,
{
    let mut stages = Stages::new(make_detector, make_landmarker);
    run_stages(context, receiver, &mut stages, plan);
}

/// The loop of [`run`] over `stages`, which forgets the followed faces
/// when it ends, however it ends short of a panic.
fn run_stages<D, F, L, G>(
    context: &Context,
    mut receiver: FrameReceiver,
    stages: &mut Stages<D, F, L, G>,
    plan: CoverPlan,
) where
    D: Detect,
    F: FnMut() -> Result<D, StageError>,
    L: Landmarks,
    G: FnMut() -> Result<L, StageError>,
{
    let shared = &*context.shared;
    let mut plan = plan;
    while !shared.stopping() {
        let next = receiver.next_frame(context.limits.capture_timeout);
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
            // The frame's pool slot is free before the status says so.
            drop(next);
            stages.restart(&mut plan);
            shared.update_status(|status| status.inference = InferenceState::Unavailable);
            continue;
        };
        let pause = next
            .as_ref()
            .is_err_and(|error| error.recovery != Recovery::Retry);
        plan = hand_over(context, next, plan, inference, settings);
        if pause {
            // No busy loop on a closed or failing camera; `stop` ends it.
            shared.pause(context.limits.capture_timeout);
        }
    }
    stages.landmarks.forget();
}

/// Puts the frame (or its error) with its plan, the settings it was made
/// under and the current epoch in the mailbox, reports it, and returns the
/// plan the inference thread holds next.
fn hand_over(
    context: &Context,
    next: Result<PooledFrame, StageError>,
    plan: CoverPlan,
    inference: Option<InferenceState>,
    settings: Settings,
) -> CoverPlan {
    let captured = match &next {
        Ok(frame) => frame.stamp().time(),
        Err(_) => (context.clock)(),
    };
    let capture = next.as_ref().err().copied();
    if capture.is_some_and(|error| error.stage == Stage::Capture(CaptureErrorKind::Timeout)) {
        context
            .shared
            .capture_timeouts
            .fetch_add(1, Ordering::Relaxed);
    }
    let standing = standing_after(context, &next);
    let returned = context.shared.slot.put(Pair {
        frame: next,
        plan,
        captured,
        settings,
        epoch: context.shared.epoch.load(Ordering::Acquire),
    });
    context.shared.update_status(|status| {
        status.capture = capture;
        if let Some(standing) = standing {
            status.capture_standing = standing;
        }
        if let Some(state) = inference {
            status.inference = state;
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

impl<D, F, L, G> Stages<D, F, L, G>
where
    D: Detect,
    F: FnMut() -> Result<D, StageError>,
    L: Landmarks,
    G: FnMut() -> Result<L, StageError>,
{
    /// Every stage before its first frame; builds nothing but the
    /// landmark follower's buffers and the points (once per loop).
    fn new(make_detector: F, make_landmarker: G) -> Self {
        Stages {
            make_detector,
            detector: None,
            fatal: None,
            backoff: None,
            tracker: FaceTracker::new(),
            policy: CoverPolicy::new(),
            landmarks: LandmarkStage::new(make_landmarker),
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
        if !mem::take(&mut self.landmarks.followed) && mem::take(&mut self.landmarks.holds) {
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
                return InferenceState::Failed(error);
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
        match detector.detect(&view) {
            Ok(detections) => {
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
    /// under the style the landmarker (likewise). `Ok(None)` off the style.
    /// `Err` is the frame's error: another size, the detector's, or the
    /// landmarker's build that failed on this frame (an error on the hot
    /// path, so the frame goes neutral).
    fn ready_to_detect(
        &mut self,
        context: &Context,
        settings: Settings,
        stamp: FrameStamp,
    ) -> Result<Option<Ready>, StageError> {
        if stamp.size() != context.size {
            return Err(OTHER_SIZE);
        }
        let (now, timeout) = (stamp.time(), context.limits.capture_timeout);
        self.ensure_detector(now, timeout)?;
        let styled = settings.render.mask_hold && settings.render.style == CoverStyle::Mask;
        match styled.then(|| self.landmarks.ensure(now, timeout)) {
            Some(Ready::FailedNow(error)) => Err(error),
            ready => Ok(ready),
        }
    }

    /// Builds the detector if there is none and building is allowed now.
    fn ensure_detector(&mut self, now: CaptureTime, wait: Duration) -> Result<(), StageError> {
        if let Some(error) = self.fatal {
            return Err(error);
        }
        if self.detector.is_none() {
            self.detector = Some(self.build(now, wait)?);
        }
        Ok(())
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
    /// run is not rebuilt on every frame.
    fn after_detect_error(&mut self, error: StageError, now: CaptureTime) -> InferenceState {
        match error.recovery {
            Recovery::Fatal => {
                self.detector = None;
                self.fatal = Some(error);
                InferenceState::Failed(error)
            }
            Recovery::Restart => {
                self.detector = None;
                // Not a new threshold: the capture timeout is the one retry
                // period the pipeline has, set with the limits by the caller.
                self.backoff = Some((now, error));
                InferenceState::Running
            }
            Recovery::Retry | Recovery::WaitForUser | Recovery::WaitForDevice => {
                InferenceState::Running
            }
        }
    }

    /// After a panic: every stage made again (the detector on the next
    /// frame) and the plan in hand reset to neutral.
    fn restart(&mut self, plan: &mut CoverPlan) {
        self.detector = None;
        // Its fatal error and back-off are kept, as the detector's are.
        self.landmarks.landmarker = None;
        self.landmarks.forget();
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
            fatal: None,
            backoff: None,
            follower: LandmarkFollower::new(),
            points: Box::new([[ZERO_POINT; MESH_POINTS]; 2]),
            last_followed: None,
            followed: false,
            holds: false,
        }
    }

    /// Whether a landmarker can run on a frame at `now`, building one when
    /// there is none and building is allowed: never after a `Fatal` error,
    /// and not until `wait` of capture time has passed since a back-off
    /// began. A build's error is `FailedNow` on its own frame only, and is
    /// kept: `Fatal` for the loop's life, any other as a back-off at `now`.
    fn ensure(&mut self, now: CaptureTime, wait: Duration) -> Ready {
        if let Some(error) = self.fatal {
            return Ready::Unavailable(error);
        }
        if self.landmarker.is_some() {
            return Ready::Yes;
        }
        if let Some((at, error)) = self.backoff
            && now
                .checked_duration_since(at)
                .is_some_and(|since| since < wait)
        {
            return Ready::Unavailable(error);
        }
        match (self.make)() {
            Ok(landmarker) => {
                self.landmarker = Some(landmarker);
                self.backoff = None;
                Ready::Yes
            }
            Err(error) => {
                if error.recovery == Recovery::Fatal {
                    self.fatal = Some(error);
                } else {
                    self.backoff = Some((now, error));
                }
                Ready::FailedNow(error)
            }
        }
    }

    /// After a run's error, as the detector's `after_detect_error`: `Fatal`
    /// drops the landmarker for the loop's life; `Restart` drops it and
    /// starts a back-off at `now`; any other keeps it.
    fn after_error(&mut self, error: StageError, now: CaptureTime) -> InferenceState {
        match error.recovery {
            Recovery::Fatal => {
                self.landmarker = None;
                self.fatal = Some(error);
                InferenceState::Failed(error)
            }
            Recovery::Restart => {
                self.landmarker = None;
                self.backoff = Some((now, error));
                InferenceState::Running
            }
            Recovery::Retry | Recovery::WaitForUser | Recovery::WaitForDevice => {
                InferenceState::Running
            }
        }
    }

    /// Forgets every followed face and zeroes the points. Never fails.
    fn forget(&mut self) {
        self.follower.clear();
        self.points
            .iter_mut()
            .for_each(|points| points.fill(ZERO_POINT));
        self.followed = false;
        self.holds = false;
    }
}

/// What a frame under the style is planned from besides its policy and the
/// landmark stage: the policy's input (with the tracks), its configuration,
/// the frame itself and the capture timeout (the gap rule's bound).
struct TrackedFrame<'f> {
    input: &'f PolicyInput<'f>,
    config: &'f PolicyConfig,
    view: &'f Frame<'f>,
    timeout: Duration,
}

/// Plans a frame under the style whose detector ran: with the landmark
/// stage when the landmarker is ready, else as [`unavailable`] decides.
fn plan_under_the_style<L, G>(
    policy: &mut CoverPolicy,
    stage: &mut LandmarkStage<L, G>,
    ready: Ready,
    frame: &TrackedFrame<'_>,
    plan: &mut CoverPlan,
) -> InferenceState
where
    L: Landmarks,
    G: FnMut() -> Result<L, StageError>,
{
    let error = match ready {
        Ready::Yes => None,
        // `FailedNow` returned before the detector ran.
        Ready::Unavailable(error) | Ready::FailedNow(error) => Some(error),
    };
    if let Some(error) = error {
        return unavailable(policy, frame.input, frame.config, plan, error);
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
        &mut stage.last_followed,
        &mut stage.followed,
        &mut stage.holds,
        frame,
        plan,
    );
    match outcome {
        Ok(()) => InferenceState::Running,
        Err(error) => stage.after_error(error, frame.input.stamp.time()),
    }
}

/// The one place that decides what the policy is given and what is
/// reported while the landmarker is not available (its build failed for
/// good, or its back-off is running). The landmark model's failure is an
/// error on the hot path, so ADR-0004's amendment of 2026-12-05 sends the
/// neutral frame: the policy is given `error`, on every frame under the
/// style, with a face in it or nobody.
fn unavailable(
    policy: &mut CoverPolicy,
    input: &PolicyInput<'_>,
    config: &PolicyConfig,
    plan: &mut CoverPlan,
    error: StageError,
) -> InferenceState {
    let failed = PolicyInput {
        inference: Err(error),
        ..*input
    };
    policy.update(&failed, config, plan);
    InferenceState::Failed(error)
}

/// The landmark stage of one frame under the style. `Err`: a run's error or
/// a listed target without a track, already given to the policy (the plan
/// is `Neutral`); the caller passes it to `LandmarkStage::after_error`. The
/// points are zero again on every way out; a panic inside leaves them to
/// `Stages::restart`, and the follower's own guard and the policy's token
/// leave the follower empty and the plan `Neutral`.
#[expect(
    clippy::too_many_arguments,
    reason = "the stage's fields are lent apart so its landmarker can be borrowed beside them"
)]
fn landmark_frame<L: Landmarks>(
    policy: &mut CoverPolicy,
    follower: &mut LandmarkFollower,
    landmarker: &mut L,
    points: &mut [Points; 2],
    last_followed: &mut Option<CaptureTime>,
    followed: &mut bool,
    holds: &mut bool,
    frame: &TrackedFrame<'_>,
    plan: &mut CoverPlan,
) -> Result<(), StageError> {
    let token = policy.observe(frame.input, frame.config, plan);
    let ids = token.targets();
    let (found, slot_of, count) = match tracks_for(ids, frame.input.inference.unwrap_or(&[])) {
        Ok(found) => found,
        Err(error) => {
            token.plan(Err(error));
            return Err(error);
        }
    };
    let now = frame.input.stamp.time();
    if must_clear(*last_followed, now, frame.timeout) {
        follower.clear();
    }
    (*followed, *holds, *last_followed) = (true, true, Some(now));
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
    let view = frame.view;
    let run = |crop, out: &mut Points| landmarker.landmarks(view, crop, out);
    let results = follower.follow(frame.input.stamp, targets, run, points);
    landmarker.frame_done();
    let outcome = match results {
        Ok(results) => {
            token.plan(Ok(answers(ids, slot_of, count, &results)));
            Ok(())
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

/// The policy's answer: result `i` of `follow` belongs to the `i`-th listed
/// track, whose slot is `slot_of[i]`. `Landmarks` gives an entry at that
/// slot with `ready` and `ready_to_start` false, as no mask is placed from
/// the points (nothing is masked); `NotPresent` or `None` gives no entry,
/// which the policy draws blurred.
fn answers(
    ids: [Option<TrackId>; 2],
    slot_of: [usize; 2],
    count: usize,
    results: &[Option<Followed>; 2],
) -> MaskReadiness {
    let mut targets = [None; 2];
    for (result, &slot) in results.iter().zip(&slot_of).take(count) {
        let landmarks = matches!(result, Some(Followed::Landmarks(_)));
        if let (true, Some(Some(track))) = (landmarks, ids.get(slot)) {
            targets[slot] = Some(LandmarkTarget {
                track: *track,
                ready: false,
                ready_to_start: false,
            });
        }
    }
    MaskReadiness { targets }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU8;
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
        Recovery, Stage, StageError, TrackId,
    };
    use garim_vision::{CropSource, Detection, Followed, LandmarkCrop};

    use super::{
        LandmarkStage, POSE_RETRY, Ready, Stages, ZERO_POINT, answers, hand_over, must_clear,
        run_stages, tracks_for,
    };
    use crate::pipeline::handoff::Slot;
    use crate::pipeline::{Context, Detect, Landmarks, Limits, Settings, Shared, catch, lock};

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
        }
    }

    fn counted(context: &Context) -> u64 {
        context.shared.capture_timeouts.load(Ordering::Relaxed)
    }

    fn settings() -> Settings {
        crate::settings::UserSettings::default().pipeline(false)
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
        let _plan = hand_over(&context, Err(timeout), CoverPlan::new(), None, planned);
        let stop = AtomicBool::new(false);
        let pair = context.shared.slot.take(Duration::ZERO, &stop).unwrap();
        assert_eq!((pair.settings, pair.epoch), (planned, 7));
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
        plan = hand_over(&context, Err(timeout), plan, None, settings());
        assert_eq!(counted(&context), 1);
        let escalated = StageError {
            stage: Stage::Capture(CaptureErrorKind::Timeout),
            recovery: Recovery::Restart,
        };
        plan = hand_over(&context, Err(escalated), plan, None, settings());
        assert_eq!(counted(&context), 2);
        let not_found = StageError::capture(CaptureErrorKind::NotFound);
        plan = hand_over(&context, Err(not_found), plan, None, settings());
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
        let _plan = hand_over(&context, frame, plan, None, settings());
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
        stages: Stages<Faces, MakeFaces, Marks, MakeMarks>,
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
                stages: Stages::new(make, make_marks),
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
        panic_in_frame_done: bool,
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
            Ok(5.0)
        }

        fn frame_done(&mut self) {
            assert!(!self.panic_in_frame_done, "scripted panic in frame_done");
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
        assert!(bench.stages.landmarks.holds);
        bench
    }

    #[test]
    fn ensure_is_unavailable_while_fatal_or_backing_off_and_failed_now_only_on_the_building_frame()
    {
        let mut build = 0;
        let mut stage = LandmarkStage::new(|| {
            build += 1;
            match build {
                1 => Err(POSE_RESTART),
                2 => Ok(Marks::default()),
                _ => Err(POSE_FATAL),
            }
        });
        let wait = Duration::from_millis(100);
        let at = |millis| CaptureTime::from_duration(Duration::from_millis(millis));
        assert_eq!(stage.ensure(at(0), wait), Ready::FailedNow(POSE_RESTART));
        assert_eq!(stage.ensure(at(99), wait), Ready::Unavailable(POSE_RESTART));
        assert_eq!(stage.ensure(at(100), wait), Ready::Yes);
        assert_eq!(stage.ensure(at(101), wait), Ready::Yes);
        stage.landmarker = None;
        assert_eq!(stage.ensure(at(102), wait), Ready::FailedNow(POSE_FATAL));
        assert_eq!(
            stage.ensure(at(60_000), wait),
            Ready::Unavailable(POSE_FATAL)
        );
        drop(stage);
        assert_eq!(build, 3);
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

    #[test]
    fn the_answer_maps_each_result_to_its_slot() {
        let (a, b) = (TrackId(1), TrackId(2));
        let present = Some(Followed::Landmarks(CropSource::Detection));
        let entry = |track| {
            Some(LandmarkTarget {
                track,
                ready: false,
                ready_to_start: false,
            })
        };
        // Only the second slot listed: its one result lands at index 1.
        let second = answers([None, Some(b)], [1, 0], 1, &[present, None]);
        assert_eq!(
            second,
            MaskReadiness {
                targets: [None, entry(b)]
            }
        );
        // `NotPresent` gives no entry.
        let results = [Some(Followed::NotPresent), present];
        let both = answers([Some(a), Some(b)], [0, 1], 2, &results);
        assert_eq!(
            both,
            MaskReadiness {
                targets: [None, entry(b)]
            }
        );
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
            !bench.stages.landmarks.followed,
            "not taken at the clear site"
        );
        // Off the style: the frame is not followed, so the site clears.
        bench.settings = settings();
        assert_eq!(bench.frame(500, &[FACE_1]), PolicyOutput::Covered);
        assert_eq!(bench.faces_held(), NONE_HELD);
        assert!(!bench.stages.landmarks.holds);
        // Nothing is held, so the next unfollowed frame writes nothing.
        bench.frame(600, &[FACE_1]);
        assert!(!bench.stages.landmarks.holds);
        assert!(!bench.stages.landmarks.followed);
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
        bench.stages.restart(&mut bench.plan);
        bench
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
        let landmarks = &bench.stages.landmarks;
        assert!(!landmarks.holds && !landmarks.followed);
        assert!(landmarks.landmarker.is_none());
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
        // The landmarker failed for good after face 1 was followed. Fails
        // without the clear: the unavailable frame does not follow.
        let mut bench = bench_following_a_face();
        bench.stages.landmarks.landmarker = None;
        bench.stages.landmarks.fatal = Some(POSE_FATAL);
        assert_eq!(bench.frame(500, &[FACE_1]), PolicyOutput::Neutral);
        assert_eq!(bench.faces_held(), NONE_HELD);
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
        context.limits.capture_timeout = Duration::from_secs(5);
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
        let mut stages = Stages::new(make_detector, make_landmarker);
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
        assert!(!landmarks.holds);
        let points = landmarks.points.iter().flatten();
        assert!(points.copied().all(|point| point == ZERO_POINT));
    }
}
