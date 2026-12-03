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

use std::sync::atomic::Ordering;
use std::time::Duration;

use garim_capture::{FrameReceiver, PooledFrame};
use garim_core::{
    CaptureErrorKind, CaptureTime, CoverPlan, CoverPolicy, PersonSignal, PolicyInput, Recovery,
    Stage, StageError,
};
use garim_vision::FaceTracker;

use super::handoff::Pair;
use super::status::InferenceState;
use super::{Context, Detect, Settings, catch};

/// A frame of another size than the pipeline was started for: the capture
/// was opened for another size, which only a restart of it fixes.
const OTHER_SIZE: StageError = StageError::capture(CaptureErrorKind::FormatNotOffered);

/// The stages one inference thread owns.
struct Stages<D, F> {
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
}

pub(super) fn run<D, F>(
    context: &Context,
    mut receiver: FrameReceiver,
    make_detector: F,
    plan: CoverPlan,
) where
    D: Detect,
    F: FnMut() -> Result<D, StageError>,
{
    let shared = &*context.shared;
    let mut plan = plan;
    let mut stages = Stages {
        make_detector,
        detector: None,
        fatal: None,
        backoff: None,
        tracker: FaceTracker::new(),
        policy: CoverPolicy::new(),
    };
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

impl<D, F> Stages<D, F>
where
    D: Detect,
    F: FnMut() -> Result<D, StageError>,
{
    /// Writes the plan for `next` into `plan` and returns the inference
    /// state to report, if it changed meaning.
    fn plan(
        &mut self,
        context: &Context,
        settings: Settings,
        next: &Result<PooledFrame, StageError>,
        plan: &mut CoverPlan,
    ) -> Option<InferenceState> {
        match next {
            // No new tracker: the next frame is a new generation, and the
            // tracker and policy reset themselves on one.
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
        if stamp.size() != context.size {
            self.policy
                .update(&input(Err(OTHER_SIZE)), &context.policy, plan);
            return InferenceState::Failed(OTHER_SIZE);
        }
        if let Err(error) = self.ensure_detector(stamp.time(), context.limits.capture_timeout) {
            self.policy
                .update(&input(Err(error)), &context.policy, plan);
            return InferenceState::Failed(error);
        }
        let Some(detector) = self.detector.as_mut() else {
            // `ensure_detector` rules this out; the plan must still be
            // written, or a recycled plan would ride with this frame.
            self.policy.reset(plan);
            return InferenceState::Unavailable;
        };
        match detector.detect(&frame.frame()) {
            Ok(detections) => {
                // Skipped after a detect error (roadmap, section 9, A2): a missed frame
                // only lengthens a held track's time.
                let tracks = self.tracker.update(stamp, detections);
                self.policy.update(&input(tracks), &context.policy, plan);
                InferenceState::Running
            }
            Err(error) => {
                self.policy
                    .update(&input(Err(error)), &context.policy, plan);
                self.after_detect_error(error, stamp.time())
            }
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
        self.tracker = FaceTracker::new();
        self.policy = CoverPolicy::new();
        self.policy.reset(plan);
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU8;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use garim_capture::fake::{FakeCapture, FakePicture, Layout, open_fake};
    use garim_core::{
        CaptureErrorKind, CaptureTime, CoverPlan, FaceLostSetting, FrameSize, PolicyConfig,
        Recovery, Stage, StageError,
    };

    use super::hand_over;
    use crate::pipeline::handoff::Slot;
    use crate::pipeline::{Context, Limits, Settings, Shared};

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
}
