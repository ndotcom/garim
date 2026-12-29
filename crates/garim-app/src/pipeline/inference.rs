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
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use garim_capture::{FrameReceiver, PooledFrame};
use garim_core::{
    CaptureErrorKind, CaptureGeneration, CaptureTime, CoverPlan, CoverPolicy, CoverStyle, FacePose,
    FaceTrack, Frame, FrameStamp, LandmarkTarget, LightSample, MESH_POINTS, MaskReadiness,
    MeshPoint, Observed, PersonSignal, PolicyConfig, PolicyInput, Recovery, Stage, StageError,
    TrackId,
};
use garim_render::{BackgroundEffect, MaskKind};
use garim_vision::{FaceTracker, Followed, LandmarkFollower, SegmenterKind};

use super::handoff::Pair;
use super::matte::{Desk, Failure, FailureKind, InFlight, MatteLink, Report, kind_index};
use super::status::{BackgroundState, InferenceState};
use super::switch::Flags;
use super::{
    Context, Detect, HOLD_BOUND, Landmarks, MaskGate, PREPARATION_BOUND, SegmenterChoice, Settings,
    catch,
};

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
    /// The background stage's rule; kept across `restart`.
    segment: SegmentStage,
}

/// The background stage's fault rule (ADR-0028 item 5): the landmark
/// stage's rule (`Failures`, `GIVE_UP_AFTER`, `STABLE_AFTER`,
/// `STABLE_FRAMES`, a wait of one capture timeout after `Restart`), kept on
/// this thread while the segmenter lives on the matte thread, which reports
/// through the mailbox. A build or run that has not answered for
/// [`HOLD_BOUND`] of capture time counts as one failure. No fault of the
/// model is an error of the frame: the frame is drawn as having no matte.
struct SegmentStage {
    /// `SEGMENT_MAX_INPUT_LEN` values: the input being filled, in its
    /// kind's leading part; all zero at a
    /// close, at the start of a wait, at the switch-off edge, on a new
    /// capture generation, after a panic on this thread and when the frame
    /// gives no input. Between frames it may hold an older input that a
    /// newer post replaced before the matte thread took it, until the next
    /// fill.
    own: Box<[f32]>,
    /// The run's model; this stage alone writes it, and reads it at each
    /// fill.
    choice: Arc<SegmenterChoice>,
    /// The model this loop's stage is on: landscape until a switch.
    on: SegmenterKind,
    /// Each model's own count ([`kind_index`]): a failure counts toward the
    /// model that failed, so the two never add up.
    failures: [Failures; 2],
    /// A multiclass `Restart`'s wait, which holds back only the next ask
    /// for a preparation (`wait_from` stays the landscape one's).
    ask_from: Option<CaptureTime>,
    /// This frame's section moved `on` back to landscape: it posts nothing
    /// (its box was filled for the kind that ended). Cleared at each
    /// frame's start.
    moved: bool,
    closed: Closed,
    /// A `Restart`'s wait: the failed input's capture time.
    wait_from: Option<CaptureTime>,
    /// A success was read since the stretch began (the later of: the
    /// switch-on, a failure that lost the segmenter, a reopen, a new
    /// generation).
    ran: bool,
    /// The effect was on at the last frame that ran this stage; false at
    /// every loop start.
    was_on: bool,
    switched_on: Option<CaptureTime>,
    /// Set only by [`SegmentStage::generation_seen`].
    generation: Option<CaptureGeneration>,
    /// The capture time of the last frame with the effect on: a longer gap
    /// than [`HOLD_BOUND`] (a sleep) moves the anchor.
    last_seen: Option<CaptureTime>,
    /// The unanswered bound counts from the later of this and the step's
    /// own capture time.
    anchor: Option<CaptureTime>,
    /// The value `hand_over` writes.
    reported: BackgroundState,
    /// This frame fell back to the landscape model: it posts nothing (its
    /// box was filled for the model left). Cleared at each frame's start.
    fell_back: bool,
    /// This frame stored the fall-back, by any of its three ways: its one
    /// line is logged after the mailbox's section. Taken by `frame_on`.
    announce: bool,
}

/// What the caller of a rule does after it: nothing more, or fall back to
/// the landscape model ([`SegmentStage::fall_back`]), which only
/// `in_section` can do, since it holds the mailbox's section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum After {
    Nothing,
    FallBack,
}

/// Whether the background stage posts inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Closed {
    Open,
    /// By the rule: `Fatal`, a build's error or panic, `GIVE_UP_AFTER`, a
    /// dead matte thread or a poisoned mailbox. Until the switch-off edge.
    ByRule,
    /// The step taken for the input of `step` did not answer within the
    /// bound; counted once. Reopens when it returns.
    Hung {
        step: FrameStamp,
    },
    /// A step taken before the last switch-off edge is still in flight;
    /// not counted. Reopens when it returns. `preparing`: that step is a
    /// multiclass build, so [`PREPARATION_BOUND`] is its bound.
    Older {
        preparing: bool,
    },
}

/// Whether `step` builds the multiclass model, which prepares it.
// TODO(ADR-0028, amendment of 2026-12-14, slice 2): never true: the matte
// thread builds only at a landscape input, so no step in flight is a
// multiclass build; removed with `PREPARATION_BOUND`.
fn preparing(step: InFlight) -> bool {
    step.build && step.kind == SegmenterKind::Multiclass
}

/// The bound of capture time within which `step` must answer:
/// [`PREPARATION_BOUND`] for a multiclass build, else [`HOLD_BOUND`].
fn bound_of(step: InFlight) -> Duration {
    if preparing(step) {
        PREPARATION_BOUND
    } else {
        HOLD_BOUND
    }
}

impl SegmentStage {
    /// An open stage with the effect off, around `own`
    /// (`SEGMENT_MAX_INPUT_LEN` zeros), using the run's `choice`.
    fn new(own: Box<[f32]>, choice: Arc<SegmenterChoice>) -> SegmentStage {
        SegmentStage {
            own,
            choice,
            on: SegmenterKind::Landscape,
            failures: [Failures::default(); 2],
            ask_from: None,
            moved: false,
            closed: Closed::Open,
            wait_from: None,
            ran: false,
            was_on: false,
            switched_on: None,
            generation: None,
            last_seen: None,
            anchor: None,
            reported: BackgroundState::Off,
            fell_back: false,
            announce: false,
        }
    }

    /// The only place a new capture generation is seen, for every frame
    /// while the effect is on or was on at the last frame, before the size
    /// check. On a new generation the waiting input is discarded, the store
    /// cleared and the matte thread told to forget what it holds, so no
    /// picture or matte of the old device is used, and an old step in
    /// flight is measured from here, not from the old device's times.
    fn generation_seen(&mut self, link: &MatteLink, stamp: FrameStamp, timeout: Duration) {
        let new_generation = self
            .generation
            .is_some_and(|seen| seen != stamp.generation());
        self.generation = Some(stamp.generation());
        if !new_generation {
            return;
        }
        let now = stamp.time();
        (self.anchor, self.last_seen, self.ran) = (Some(now), Some(now), false);
        self.own.fill(0.0);
        link.mailbox.section(|desk| {
            desk.discard();
            // The only place two locks are held: the mailbox's, then the
            // store's (the store takes no other lock while it holds its own).
            link.store.clear();
            desk.forget();
        });
        self.reported = self.state(now, timeout);
    }

    /// A frame with the effect on, after its size was checked: fills and
    /// posts its input, reads what the matte thread reported, and applies
    /// the rule, in one critical section of the mailbox.
    fn frame_on(
        &mut self,
        (link, flags): (&MatteLink, &Flags),
        view: &Frame<'_>,
        timeout: Duration,
    ) {
        let stamp = view.stamp();
        let now = stamp.time();
        (self.fell_back, self.moved) = (false, false);
        if !self.was_on {
            (self.was_on, self.switched_on, self.ran) = (true, Some(now), false);
            self.anchor = Some(now);
            flags.set_wanted(true);
        }
        // A gap that cannot be computed (time went back) or is longer than
        // the bound moves the anchor: never a count the clock does not prove.
        let gap = self.last_seen.is_some_and(|seen| {
            now.checked_duration_since(seen)
                .is_none_or(|gap| gap > HOLD_BOUND)
        });
        if gap {
            self.anchor = Some(now);
        }
        self.last_seen = Some(now);
        self.switch_rule(flags, now, timeout);
        let was_waiting = self.waiting(now, timeout);
        let fill = self.closed == Closed::Open && !was_waiting;
        // The kind is the stage's own, taken here at the fill and posted
        // with the box.
        let kind = self.on;
        let filled = fill && garim_vision::segmenter_input_for(kind, view, &mut self.own);
        if fill && !filled {
            self.own.fill(0.0);
        }
        let (closed_now, posted) = link
            .mailbox
            .section(|desk| self.in_section(desk, link, stamp, filled.then_some(kind), timeout));
        let wait_began = !was_waiting && self.waiting(now, timeout);
        if (filled && !posted) || closed_now || wait_began {
            self.own.fill(0.0);
        }
        if std::mem::take(&mut self.announce) {
            // After the section: no line is written under the mailbox's lock.
            tracing::warn!(
                kind = "landscape",
                "the background effect fell back to the landscape model for this process"
            );
        }
        self.reported = self.state(now, timeout);
    }

    /// Before the fill, with the effect on: a failed preparation of this
    /// loop stores the fall-back (the store only: the healthy landscape
    /// segmenter is kept); the stage moves to multiclass when a prepared
    /// one waits; else, on landscape, open and past a multiclass
    /// `Restart`'s wait, it asks for a preparation when the loop may.
    /// Atomic reads; no lock, no allocation.
    fn switch_rule(&mut self, flags: &Flags, now: CaptureTime, timeout: Duration) {
        if flags.failed() {
            self.store_fall_back();
        }
        if self.choice.kind() != SegmenterKind::Multiclass {
            self.on = SegmenterKind::Landscape;
        } else if self.on == SegmenterKind::Landscape && flags.waits() {
            self.on = SegmenterKind::Multiclass;
            self.failures[1].built(now);
        } else if self.on == SegmenterKind::Landscape
            && self.closed == Closed::Open
            && !self.asking_wait(now, timeout)
            && flags.may_ask()
        {
            flags.ask();
        }
    }

    /// A multiclass `Restart`'s wait: `timeout` of capture time from its
    /// failed input, before the next ask.
    fn asking_wait(&self, now: CaptureTime, timeout: Duration) -> bool {
        self.ask_from.is_some_and(|from| {
            now.checked_duration_since(from)
                .is_some_and(|since| since < timeout)
        })
    }

    /// The frame's one critical section: reads the report, checks the step
    /// in flight, applies a close or the fall-back, and posts the box when
    /// `filled` names the kind it was filled for (never in the frame that
    /// fell back). Returns whether the stage closed in it and whether the
    /// input was posted. Nothing here can panic.
    fn in_section(
        &mut self,
        desk: &mut Desk<'_>,
        link: &MatteLink,
        stamp: FrameStamp,
        filled: Option<SegmenterKind>,
        timeout: Duration,
    ) -> (bool, bool) {
        let now = stamp.time();
        let before = self.closed;
        if desk.poisoned() || desk.ended() {
            self.closed = Closed::ByRule;
        } else if self.read_and_check(desk, now) == After::FallBack {
            self.fall_back(desk, link);
        }
        let closed_now = self.closed != Closed::Open && self.closed != before;
        if closed_now {
            desk.discard();
            if self.closed == Closed::ByRule {
                desk.drop_all();
                self.ran = false;
            }
        }
        // A section that fell back or moved the stage back to landscape
        // posts nothing: its box was filled for the kind that ended.
        let posted = filled.is_some_and(|kind| {
            self.closed == Closed::Open
                && !self.fell_back
                && !self.moved
                && !self.waiting(now, timeout)
                && desk.post(&mut self.own, stamp, kind)
        });
        (closed_now, posted)
    }

    /// Reads the report and checks the step in flight; says whether the
    /// stage must fall back.
    fn read_and_check(&mut self, desk: &mut Desk<'_>, now: CaptureTime) -> After {
        let report = desk.take_report();
        let after = self.read(report, desk.in_flight().is_none(), now);
        if after == After::FallBack {
            return after;
        }
        match desk.in_flight() {
            Some(step) if self.closed == Closed::Open => {
                self.check_unanswered(step, desk.switches(), now)
            }
            // A preparation stuck across an off and on is not attempted
            // again in this run; nothing else changes until it returns.
            Some(step)
                if self.closed == (Closed::Older { preparing: true })
                    && self.past_bound(step, now) =>
            {
                debug_assert!(!preparing(step), "no multiclass build exists");
                self.store_fall_back();
                After::Nothing
            }
            _ => After::Nothing,
        }
    }

    /// The stage goes to the landscape model for the rest of this run, in
    /// the caller's one mailbox section and in this order: the choice
    /// falls back (first, so a matte thread woken by this section can only
    /// read the landscape model; the matte thread reads the choice when it
    /// takes the drop, and frees what the slot holds); the waiting input is
    /// discarded (zeroed), the report cleared, the matte thread told to
    /// drop its segmenter and
    /// state, and the switch count moved, so a step in flight is not
    /// reported; the store is cleared, so its matte cannot be put. Then the
    /// own box is zeroed, the failure count restarts, the stage is open and
    /// this frame posts nothing.
    fn fall_back(&mut self, desk: &mut Desk<'_>, link: &MatteLink) {
        self.store_fall_back();
        desk.switch_off();
        // The mailbox's lock, then the store's, as `generation_seen` holds
        // them.
        link.store.clear();
        self.own.fill(0.0);
        (self.closed, self.wait_from) = (Closed::Open, None);
        (self.ran, self.fell_back) = (false, true);
    }

    /// Stores the fall-back in the run's choice, the one thing all three
    /// ways of falling back share. Only from the multiclass model: then the
    /// failure count, which was that model's, restarts, and the frame's one
    /// line is asked for; a choice already at the landscape model is left,
    /// with its count.
    fn store_fall_back(&mut self) {
        if self.choice.kind() == SegmenterKind::Multiclass {
            self.choice.fall_back();
            self.failures[1] = Failures::default();
            self.announce = true;
        }
        (self.on, self.ask_from) = (SegmenterKind::Landscape, None);
    }

    /// Applies a report by the state it finds; `settled` is whether no step
    /// is in flight now; `now` is the frame's capture time.
    fn read(&mut self, report: Report, settled: bool, now: CaptureTime) -> After {
        match self.closed {
            // A late return on a stage closed by the rule counts nothing.
            Closed::ByRule => After::Nothing,
            // The hung step returned: counted once already, so its success
            // is no good run, its build is not applied, and its own failure
            // is applied without counting.
            Closed::Hung { step } if settled => {
                (self.closed, self.ran) = (Closed::Open, false);
                report
                    .failure
                    .filter(|f| f.stamp == step)
                    .map_or(After::Nothing, |failure| self.apply_failure(failure, false))
            }
            Closed::Older { .. } if settled => {
                (self.closed, self.ran) = (Closed::Open, false);
                self.apply(report, now)
            }
            _ => self.apply(report, now),
        }
    }

    /// A build is landscape's; successes go to the count of the kind that
    /// ran; a "not ready" on multiclass returns the stage to landscape and
    /// counts one multiclass failure.
    fn apply(&mut self, report: Report, now: CaptureTime) -> After {
        if let Some(built) = report.built {
            self.failures[0].built(built.time());
        }
        for (failures, successes) in self.failures.iter_mut().zip(report.successes) {
            for _ in 0..successes.min(u32::from(STABLE_FRAMES)) {
                failures.good_frame();
            }
        }
        if report.successes.iter().any(|&ran| ran > 0) {
            self.ran = true;
        }
        // At the limit the fall-back is stored only: the matte thread still
        // holds a healthy landscape segmenter, which a "drop everything"
        // would lose. No failure shares a report with a "not ready": a
        // failure discards the waiting input (`Mailbox::finish`), and no
        // landscape step follows an unread "not ready" (until it is read,
        // the stage posts multiclass).
        if report.not_ready && self.on == SegmenterKind::Multiclass {
            (self.on, self.moved) = (SegmenterKind::Landscape, true);
            if self.failures[1].failed(now) {
                self.store_fall_back();
            }
        }
        report
            .failure
            .map_or(After::Nothing, |failure| self.apply_failure(failure, true))
    }

    /// Every failure but `Retry` loses the segmenter. `Fatal` and a build's
    /// failure close the stage; a counted failure that reaches
    /// `GIVE_UP_AFTER` too; a `Restart` starts the wait. Decided by the
    /// failure's own kind of segmenter: where the multiclass model's
    /// failure would close the stage, the stage falls back instead; a late
    /// failure of the multiclass model after the run has left it closes
    /// nothing and counts nothing.
    fn apply_failure(&mut self, failure: Failure, count: bool) -> After {
        if failure.segmenter == SegmenterKind::Multiclass {
            return self.apply_multiclass_failure(failure, count);
        }
        if failure.kind != FailureKind::Retry {
            self.ran = false;
        }
        let at = failure.stamp.time();
        let close = match failure.kind {
            FailureKind::Fatal | FailureKind::Build => true,
            _ if count && self.failures[0].failed(at) => true,
            FailureKind::Restart => {
                self.wait_from = Some(at);
                false
            }
            FailureKind::Retry | FailureKind::Panic => false,
        };
        self.close_or_fall_back(close, false)
    }

    /// A multiclass run's failure, while the stage is on that model and the
    /// choice allows it (otherwise a late report: ignored): `Fatal` falls
    /// back; `Restart` and `Panic` count in the multiclass count (at the
    /// limit: fall back) and return the stage to landscape at once, the
    /// landscape model's inputs going on; a `Restart` holds back only the
    /// next ask for a capture timeout; a `Retry` counts too (at the limit:
    /// fall back) and otherwise keeps the stage on the multiclass model.
    fn apply_multiclass_failure(&mut self, failure: Failure, count: bool) -> After {
        if self.choice.kind() != SegmenterKind::Multiclass || self.on != SegmenterKind::Multiclass {
            return After::Nothing;
        }
        let at = failure.stamp.time();
        match failure.kind {
            FailureKind::Retry if count && self.failures[1].failed(at) => After::FallBack,
            FailureKind::Retry => After::Nothing,
            FailureKind::Fatal | FailureKind::Build => After::FallBack,
            FailureKind::Restart | FailureKind::Panic => {
                self.ran = false;
                if count && self.failures[1].failed(at) {
                    return After::FallBack;
                }
                (self.on, self.moved) = (SegmenterKind::Landscape, true);
                if failure.kind == FailureKind::Restart {
                    self.ask_from = Some(at);
                }
                tracing::debug!(
                    "a multiclass run failed; on the landscape model until the next preparation"
                );
                After::Nothing
            }
        }
    }

    /// Closes the stage by the rule when `close`; says to fall back when
    /// `fall_back`.
    fn close_or_fall_back(&mut self, close: bool, fall_back: bool) -> After {
        if close {
            self.closed = Closed::ByRule;
        }
        if fall_back {
            After::FallBack
        } else {
            After::Nothing
        }
    }

    /// The step in flight under the current switch count is unanswered once
    /// its bound ([`bound_of`]) has passed since the later of its capture
    /// time and the anchor; a step from before the last edge is `Older` and
    /// not counted. An unanswered preparation is not counted either: the
    /// choice falls back at once (the stored value only: the matte thread is
    /// inside the call) and the stage is hung until it returns. An
    /// unanswered multiclass run that reaches the count falls back instead
    /// of closing the stage.
    fn check_unanswered(&mut self, step: InFlight, switches: u64, now: CaptureTime) -> After {
        if step.switches != switches {
            self.closed = Closed::Older {
                preparing: preparing(step),
            };
            return After::Nothing;
        }
        if !self.past_bound(step, now) {
            return After::Nothing;
        }
        let hung = Closed::Hung { step: step.stamp };
        debug_assert!(!preparing(step), "no multiclass build exists");
        if preparing(step) {
            self.store_fall_back();
            self.closed = hung;
            return After::Nothing;
        }
        if !self.failures[kind_index(step.kind)].failed(step.stamp.time()) {
            self.closed = hung;
            return After::Nothing;
        }
        let multiclass = step.kind == SegmenterKind::Multiclass
            && self.choice.kind() == SegmenterKind::Multiclass;
        self.close_or_fall_back(!multiclass, multiclass)
    }

    /// Whether `step`'s bound has passed at `now`, counted from the later of
    /// its capture time and the anchor.
    fn past_bound(&self, step: InFlight, now: CaptureTime) -> bool {
        let taken = step.stamp.time();
        let from = self.anchor.map_or(taken, |anchor| anchor.max(taken));
        now.checked_duration_since(from)
            .is_some_and(|age| age >= bound_of(step))
    }

    /// The landmark rule's wait: `timeout` of capture time from a
    /// `Restart`'s failed input (a time that went back is not waiting).
    fn waiting(&self, now: CaptureTime, timeout: Duration) -> bool {
        self.wait_from.is_some_and(|from| {
            now.checked_duration_since(from)
                .is_some_and(|since| since < timeout)
        })
    }

    fn state(&self, now: CaptureTime, timeout: Duration) -> BackgroundState {
        match self.closed {
            Closed::ByRule => BackgroundState::CannotRun,
            Closed::Hung { .. } => BackgroundState::NotAnswering,
            Closed::Older { preparing } => {
                let bound = if preparing {
                    PREPARATION_BOUND
                } else {
                    HOLD_BOUND
                };
                let young = self
                    .switched_on
                    .and_then(|on| now.checked_duration_since(on))
                    .is_none_or(|since| since < bound);
                if young {
                    BackgroundState::Starting
                } else {
                    BackgroundState::NotAnswering
                }
            }
            Closed::Open if self.waiting(now, timeout) => BackgroundState::WaitingToRetry,
            Closed::Open if self.ran => BackgroundState::Running,
            Closed::Open => BackgroundState::Starting,
        }
    }

    /// A frame with the effect off. Only the switch-off edge does anything:
    /// it zeroes the own box, discards the waiting input, clears the report,
    /// asks the matte thread to drop everything, moves the switch count,
    /// clears the store and forgives the rule. After it nothing of this
    /// stage takes a lock or writes, frame after frame.
    fn frame_off(&mut self, (link, flags): (&MatteLink, &Flags)) {
        if !self.was_on {
            return;
        }
        // Before the mailbox section: the matte thread reads `wanted` when
        // it takes the drop, so the off must be written before the drop can
        // be taken.
        flags.set_wanted(false);
        (self.on, self.ask_from) = (SegmenterKind::Landscape, None);
        self.own.fill(0.0);
        link.mailbox.section(|desk| desk.switch_off());
        link.store.clear();
        (self.closed, self.wait_from) = (Closed::Open, None);
        for failures in &mut self.failures {
            failures.count = 0;
        }
        (self.ran, self.was_on) = (false, false);
        self.reported = BackgroundState::Off;
    }
}

/// Prints no buffer and no stamp.
impl std::fmt::Debug for SegmentStage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SegmentStage")
            .field("reported", &self.reported)
            .field("was_on", &self.was_on)
            .finish_non_exhaustive()
    }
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
    (segment_box, choice): (Box<[f32]>, Arc<SegmenterChoice>),
) where
    D: Detect,
    F: FnMut() -> Result<D, StageError>,
    L: Landmarks,
    G: FnMut() -> Result<L, StageError>,
    M: MaskGate,
{
    // However this thread's loop ends (a panic included), the effect is no
    // longer wanted in this loop: a preparation ending later is dropped.
    let _wanted = EffectWantGuard(&context.shared.flags);
    let mut stages = Stages::new(make_detector, make_landmarker, gate, segment_box, choice);
    run_stages(context, receiver, &mut stages, plan);
}

/// Clears the loop's "wanted" when the inference thread's loop ends.
struct EffectWantGuard<'a>(&'a Flags);

impl Drop for EffectWantGuard<'_> {
    fn drop(&mut self) {
        self.0.set_wanted(false);
    }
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
            stages.segment.reported,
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
/// `Some`, in the same update as the inference state; `background` always.
#[expect(
    clippy::too_many_arguments,
    reason = "the facts of one hand-over; a struct would only rename them"
)]
fn hand_over(
    context: &Context,
    next: Result<PooledFrame, StageError>,
    plan: CoverPlan,
    inference: Option<InferenceState>,
    settings: Settings,
    masks_unavailable: bool,
    detector_gone: Option<StageError>,
    background: BackgroundState,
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
        match capture {
            Some(error) if error.stage == Stage::Capture(CaptureErrorKind::Timeout) => {
                status.capture_timeouts += 1;
                status.capture_silent_run += 1;
            }
            Some(_) => {}
            None => status.capture_silent_run = 0,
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
        status.background = background;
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
    /// `segment_box` is the background stage's input box, `choice` the
    /// run's model.
    fn new(
        make_detector: F,
        make_landmarker: G,
        gate: M,
        segment_box: Box<[f32]>,
        choice: Arc<SegmenterChoice>,
    ) -> Self {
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
            segment: SegmentStage::new(segment_box, choice),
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
        let link = &*context.shared.background;
        let on = settings.render.background != BackgroundEffect::None;
        // First, before the size check: a new capture generation is seen
        // on every frame while the effect is on or was on until now.
        if let Ok(frame) = next
            && (on || self.segment.was_on)
        {
            let timeout = context.limits.capture_timeout;
            self.segment.generation_seen(link, frame.stamp(), timeout);
        }
        // On every pass, capture errors included, so the edge waits for no
        // frame.
        if !on {
            self.segment.frame_off((link, &context.shared.flags));
        }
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
        let input = |inference, unreported_low| PolicyInput {
            stamp,
            inference,
            person: PersonSignal::Unknown,
            face_lost: settings.face_lost,
            margin: settings.margin,
            covering: settings.covering,
            unreported_low,
        };
        let view = frame.frame();
        let ready = match self.ready_to_detect(context, settings, &view) {
            Ok(ready) => ready,
            Err(error) => {
                self.policy
                    .update(&input(Err(error), false), &context.policy, plan);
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
        self.detecting = true;
        let detected = detector.detect(&view);
        self.detecting = false;
        match detected {
            Ok(detections) => {
                self.detect_failures = 0;
                // Skipped after a detect error (roadmap, section 9, A2): a missed frame
                // only lengthens a held track's time.
                let updated = self.tracker.update(stamp, detections).map(|_| ());
                let low = self.tracker.unreported_low();
                let input = input(updated.map(|()| self.tracker.tracks()), low);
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
                    kind: settings.render.mask_kind,
                };
                plan_under_the_style(&mut self.policy, &mut self.landmarks, ready, &frame, plan)
            }
            Err(error) => {
                self.policy
                    .update(&input(Err(error), false), &context.policy, plan);
                self.after_detect_error(error, stamp.time())
            }
        }
    }

    /// The checks before the detector runs, in order: the frame's size,
    /// with the background effect on its input posted to the matte thread
    /// (never an error: a fault of that model is no error of the frame),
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
        view: &Frame<'_>,
    ) -> Result<Option<Ready>, StageError> {
        let stamp = view.stamp();
        let styled = settings.render.mask_hold && settings.render.style == CoverStyle::Mask;
        if !styled {
            self.landmarks.forgive();
        }
        if stamp.size() != context.size {
            return Err(OTHER_SIZE);
        }
        let (now, timeout) = (stamp.time(), context.limits.capture_timeout);
        if settings.render.background != BackgroundEffect::None {
            let shared = &context.shared;
            self.segment
                .frame_on((&shared.background, &shared.flags), view, timeout);
        }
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
        // A panic may have come between a fill and its post.
        self.segment.own.fill(0.0);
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
    /// on, and every face that counts is blurred (ADR-0004's amendments of
    /// 2026-12-05 and, the second, of 2026-12-20).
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
/// the frame itself, the capture timeout (the gap rule's bound), the gate
/// that answers for each face with landmarks, and the mask kind of the
/// settings the frame is planned under (the gate tests that shape; the
/// pair carries the same settings, so the output draws that shape).
struct TrackedFrame<'f, M> {
    input: &'f PolicyInput<'f>,
    config: &'f PolicyConfig,
    view: &'f Frame<'f>,
    timeout: Duration,
    gate: &'f M,
    kind: MaskKind,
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
/// policy finds and counts is planned without one, with no stand, through
/// the finisher that never marks the plan as made with the landmark
/// model's answers (`Observed::plan_without_model`): the cover blurs every
/// such face (ADR-0004's amendments of 2026-12-05, of 2026-12-20 and of
/// 2026-12-21). The follower is not called; the clear site frees it.
fn unavailable(
    policy: &mut CoverPolicy,
    input: &PolicyInput<'_>,
    config: &PolicyConfig,
    plan: &mut CoverPlan,
) {
    policy.observe(input, config, plan).plan_without_model();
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
    let view = frame.view;
    // The gate's calls and the light's estimate are the last of the
    // stage's work on the frame: a panic in either is one of the stage's
    // counted failures too.
    let answered = at_work(&mut following.at_work, || {
        let run = |crop, out: &mut Points| landmarker.landmarks(view, crop, out);
        let results = follower.follow(frame.input.stamp, targets, run, &mut *points);
        landmarker.frame_done();
        results.map(|results| (answers(frame, &listed, ids, &results, points), results))
    });
    plan_and_clear(token, answered, count, points)
}

/// What the landmark stage of one frame answers the policy (see
/// [`answers`]), and the follower's results in listing order.
type Answered = (Answers, [Option<Followed>; 2]);

/// The last step of [`landmark_frame`]: feeds the scene light the samples
/// and plans the frame with the answers and poses (or, on an error, feeds
/// nothing and plans the error), zeroes the points, and returns whether any of
/// the `count` listed results gave landmarks, or the error.
fn plan_and_clear(
    mut token: Observed<'_, '_>,
    answered: Result<Answered, StageError>,
    count: usize,
    points: &mut [Points; 2],
) -> Result<bool, StageError> {
    let outcome = match answered {
        Ok(((answers, poses, samples), results)) => {
            // Before the plan, so the plan carries the value it leads to.
            token.feed_light(samples);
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

/// The policy's answer, and by slot the poses and the scene light's
/// samples: [`answers`].
type Answers = (
    MaskReadiness,
    [Option<FacePose>; 2],
    [Option<LightSample>; 2],
);

/// The policy's answer for the faces of `frame` the model gave landmarks
/// for, each at its slot: the gate's verdict, the pose when the gate
/// answered `ready`, and the scene light's sample ([`answer_one`]). Result
/// `i` of `follow`, `listed.0[i]` (its track) and `points[i]` belong to the
/// `i`-th listed target, whose slot is `slot_of[i]`. `NotPresent` or `None`
/// gets no call, no entry and no sample; that face has no mask in this
/// frame.
fn answers<M: MaskGate>(
    frame: &TrackedFrame<'_, M>,
    listed: &Listed<'_>,
    ids: [Option<TrackId>; 2],
    results: &[Option<Followed>; 2],
    points: &[Points; 2],
) -> Answers {
    let (found, slot_of, count) = listed;
    let (mut targets, mut poses, mut samples) = ([None; 2], [None; 2], [None; 2]);
    // The points are read in the order `follow` wrote them, never at the
    // slot index.
    let each = results.iter().zip(found).zip(slot_of).zip(points);
    for (((result, track), &slot), points) in each.take(*count) {
        let (Some(Followed::Landmarks(_)), Some(track)) = (result, track) else {
            continue;
        };
        if let (Some(Some(id)), Some(target), Some(pose), Some(sample)) = (
            ids.get(slot),
            targets.get_mut(slot),
            poses.get_mut(slot),
            samples.get_mut(slot),
        ) {
            (*target, *pose, *sample) = answer_one(frame, track, *id, points);
        }
    }
    (MaskReadiness { targets }, poses, samples)
}

/// One face's answer: the gate's verdict under the frame's mask kind, and
/// the pose fitted ONCE to the face's points, which gives both the plan's
/// pose (only when the verdict is `ready`) and the scene light's sample
/// (whatever the verdict, as measured). The gate is asked with the same
/// points and size, and the product's gate places the mask it tests by
/// `face_pose` of them (`MaskReady::covers`), so the plan's pose is bit for
/// bit the one its trust test placed the mask by (`face_pose` is pure). A
/// fit that fails gives no pose, so the cover blurs that face and says so,
/// and no sample; a sample either part of which is missing is no sample.
fn answer_one<M: MaskGate>(
    frame: &TrackedFrame<'_, M>,
    track: &FaceTrack,
    id: TrackId,
    points: &Points,
) -> (
    Option<LandmarkTarget>,
    Option<FacePose>,
    Option<LightSample>,
) {
    let size = frame.input.stamp.size();
    let verdict = frame.gate.readiness(frame.kind, track, points, size);
    let target = LandmarkTarget {
        track: id,
        ready: verdict.ready,
        ready_to_start: verdict.ready_to_start,
    };
    let Ok(pose) = garim_vision::face_pose(points, size) else {
        return (Some(target), None, None);
    };
    let sample = garim_vision::skin_slope(&pose, points, frame.view)
        .zip(garim_vision::yaw_against_ray(&pose))
        .map(|(slope, yaw_degrees)| LightSample { slope, yaw_degrees });
    (Some(target), verdict.ready.then_some(pose), sample)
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
    use garim_core::test_support::{fixed_generation, mask_poses, run_cover};
    use garim_core::{
        CaptureErrorKind, CaptureTime, Cover, CoverInput, CoverPlan, CoverRegion, CoverStyle,
        FaceLandmarks, FaceLostSetting, FaceTrack, Frame, FrameBuffer, FrameMut, FrameSize,
        LandmarkPoint, LandmarkTarget, LightSample, MASK_LIGHT_X_MAX, MESH_POINTS, MaskReadiness,
        MeshPoint, Observation, PersonSignal, PixelFormat, PixelPoint, PixelRect, PolicyConfig,
        PolicyInput, PolicyOutput, Recovery, RegionDraw, Stage, StageError, TrackId,
    };
    use garim_render::MaskKind;
    use garim_vision::{CropSource, Detection, Followed, LandmarkCrop};

    use super::super::switch::{Flags, PreparedSlot, Preparing};
    use super::{
        Answers, BackgroundState, DETECT_PANICKED, Failures, GIVE_UP_AFTER, GIVE_UP_AFTER_FRAMES,
        LandmarkStage, Listed, POSE_RETRY, Points, Ready, STABLE_AFTER, STABLE_FRAMES,
        SegmenterChoice, Stages, TrackedFrame, ZERO_POINT, answers, hand_over, must_clear,
        run_stages, tracks_for,
    };

    /// The background stage's input box, as `Pipeline::start` makes it.
    /// A run's choice at the landscape model.
    fn landscape() -> Arc<SegmenterChoice> {
        Arc::new(SegmenterChoice::new(garim_vision::SegmenterKind::Landscape))
    }

    fn segment_box() -> Box<[f32]> {
        vec![0.0; garim_vision::SEGMENT_MAX_INPUT_LEN].into_boxed_slice()
    }
    use crate::pipeline::handoff::Slot;
    use crate::pipeline::{
        Context, Detect, Landmarks, Limits, MaskGate, Readiness, Settings, Shared, catch, lock,
    };

    fn context(size: FrameSize) -> Context {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let slot = Slot::new([CoverPlan::new(), CoverPlan::new()]);
        Context {
            shared: Arc::new(Shared::new(settings, slot).unwrap()),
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
            BackgroundState::Off,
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
            plan = hand_over(
                &context,
                Err(timeout),
                plan,
                None,
                settings(),
                closed,
                None,
                BackgroundState::Off,
            );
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
        plan = hand_over(
            &context,
            Err(timeout),
            plan,
            None,
            settings(),
            false,
            None,
            BackgroundState::Off,
        );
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
            BackgroundState::Off,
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
            BackgroundState::Off,
        );
        assert_eq!(counted(&context), 2);
        let other = StageError::capture(CaptureErrorKind::Other);
        plan = hand_over(
            &context,
            Err(other),
            plan,
            None,
            settings(),
            false,
            None,
            BackgroundState::Off,
        );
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
        let _plan = hand_over(
            &context,
            frame,
            plan,
            None,
            settings(),
            false,
            None,
            BackgroundState::Off,
        );
        assert_eq!(counted(&context), 2);
    }

    /// Hands `next` over with nothing else to report; the plan back.
    fn hand(
        context: &Context,
        next: Result<garim_capture::PooledFrame, StageError>,
        plan: CoverPlan,
    ) -> CoverPlan {
        hand_over(
            context,
            next,
            plan,
            None,
            settings(),
            false,
            None,
            BackgroundState::Off,
        )
    }

    /// Hands over one camera frame of `size`; the plan back.
    fn hand_frame(context: &Context, size: FrameSize, plan: CoverPlan) -> CoverPlan {
        let capture = FakeCapture::new();
        let (mut camera, mut receivers) = open_fake(&capture, size, NonZeroU8::MIN).unwrap();
        let picture = FakePicture::marker(Layout::Bgra, size);
        camera.deliver(
            &picture.picture(),
            CaptureTime::from_duration(Duration::ZERO),
        );
        let frame = receivers[0].next_frame(Duration::from_secs(1));
        assert!(frame.is_ok());
        hand(context, frame, plan)
    }

    fn silent_run(context: &Context) -> u64 {
        lock(&context.shared.status).0.capture_silent_run
    }

    #[test]
    fn a_capture_timeout_grows_the_silent_run_and_a_frame_ends_it() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let timeout = StageError::capture(CaptureErrorKind::Timeout);
        let mut plan = CoverPlan::new();
        for _ in 0..3 {
            plan = hand(&context, Err(timeout), plan);
        }
        assert_eq!(silent_run(&context), 3);
        plan = hand_frame(&context, size, plan);
        assert_eq!(silent_run(&context), 0);
        for _ in 0..2 {
            plan = hand(&context, Err(timeout), plan);
        }
        assert_eq!(silent_run(&context), 2);
        // A frame of another size is a frame too, though it clears no
        // standing error.
        let _plan = hand_frame(&context, FrameSize::new(32, 24).unwrap(), plan);
        assert_eq!(silent_run(&context), 0);
    }

    #[test]
    fn a_capture_error_of_another_kind_leaves_the_silent_run() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let timeout = StageError::capture(CaptureErrorKind::Timeout);
        let mut plan = CoverPlan::new();
        plan = hand(&context, Err(timeout), plan);
        plan = hand(&context, Err(timeout), plan);
        plan = hand(
            &context,
            Err(StageError::capture(CaptureErrorKind::Busy)),
            plan,
        );
        let _plan = hand(&context, Err(timeout), plan);
        let status = lock(&context.shared.status).0;
        assert_eq!(status.capture_silent_run, 3);
        assert_eq!(status.capture_standing, Some(CaptureErrorKind::Busy));
    }

    /// The product's capture timeout cannot be named from here, so the
    /// bound's ten seconds are tied to its 167 ms by the constant's doc
    /// alone: a change of that timeout must move this count.
    #[test]
    fn the_silent_run_bound_is_ten_seconds_of_capture_timeouts() {
        assert_eq!(crate::pipeline::SILENT_RUN, 60);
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
                stages: Stages::new(
                    make,
                    make_marks,
                    Verdicts::default(),
                    segment_box(),
                    landscape(),
                ),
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
    const ALL: [CaptureErrorKind; 8] = [
        CaptureErrorKind::Permission,
        CaptureErrorKind::NoCamera,
        CaptureErrorKind::NotFound,
        CaptureErrorKind::Busy,
        CaptureErrorKind::FormatNotOffered,
        CaptureErrorKind::Timeout,
        CaptureErrorKind::Other,
        CaptureErrorKind::ProcessNotStarted,
    ];

    fn forgets(kind: CaptureErrorKind) -> bool {
        match kind {
            CaptureErrorKind::Permission
            | CaptureErrorKind::NoCamera
            | CaptureErrorKind::NotFound
            | CaptureErrorKind::Busy
            | CaptureErrorKind::FormatNotOffered
            | CaptureErrorKind::Other
            | CaptureErrorKind::ProcessNotStarted => true,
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

    // A detection under the tracker's start bar (0.45, #38) makes no
    // reported track: the policy sees only the tracker's bit for it, which
    // `plan_frame` must pass.

    /// [`detection`] of the face at `x`, scoring 0.35: under the start bar.
    fn low_detection(x: i32) -> Detection {
        let found = detection(face(x));
        Detection::new(found.rect(), 0.35, found.landmarks()).unwrap()
    }

    /// A cover that records [`CoverInput::may_freeze`], what the freeze
    /// reads before it keeps a frame, and draws nothing.
    struct FreezeSeen(Option<bool>);

    impl Cover for FreezeSeen {
        fn cover(&mut self, input: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            self.0 = Some(input.may_freeze());
            Ok(())
        }
    }

    impl Bench {
        /// Plans a frame captured at `millis` with `found` detected, and
        /// returns its policy and whether the freeze may keep it.
        fn frame_kept(&mut self, millis: u64, found: Vec<Detection>) -> (PolicyOutput, bool) {
            self.stages.detector = Some(Faces(found));
            self.camera.deliver(&self.picture.picture(), at(millis));
            let next = self.receiver.next_frame(Duration::from_secs(1));
            let (context, settings) = (&self.context, self.settings);
            self.stages.plan(context, settings, &next, &mut self.plan);
            let mut seen = FreezeSeen(None);
            let mut out = FrameBuffer::new(PixelFormat::Bgra8, self.context.size).unwrap();
            run_cover(
                &mut seen,
                next.unwrap().frame(),
                &self.plan,
                out.frame_mut(),
            )
            .unwrap();
            (self.plan.policy(), seen.0.unwrap())
        }
    }

    /// Whether the freeze may keep a frame planned `policy` with `may_freeze`:
    /// it keeps only `Covered` plans the policy did not mark
    /// (`frame_cover.rs`, its `all_detected`), so a `FaceNotFound` plan is
    /// never kept whatever its mark.
    fn keepable((policy, may_freeze): (PolicyOutput, bool)) -> bool {
        policy == PolicyOutput::Covered && may_freeze
    }

    /// A lone detection under the start bar from the first frame on has no
    /// track, so no record counts inside the start's exemption and no frame
    /// is `Covered`; the tracker's bit ends the start-up wait as a detected
    /// face that does not count does: the first frame is the face-lost
    /// setting's, not the neutral frame. Under "the last covered frame held
    /// still" no frame is one the freeze may keep.
    #[test]
    fn a_low_detection_alone_is_not_covered_and_is_not_kept_for_the_freeze() {
        let mut bench = Bench::new();
        bench.settings.face_lost = FaceLostSetting::Freeze;
        let lost = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
        for millis in [0, 100, 200, 300, 400] {
            let planned = bench.frame_kept(millis, vec![low_detection(FACE_1)]);
            assert_eq!(planned.0, lost, "at {millis}");
            assert!(bench.plan.regions().is_empty(), "at {millis}");
            assert!(!keepable(planned), "at {millis}");
        }
    }

    /// A face confirmed and covered, then a detection under the start bar
    /// elsewhere: that detection has no record; the tracker's bit keeps
    /// that frame, and one grace period (500 ms) after it, from the freeze:
    /// a face lost later is held still on a frame from before.
    #[test]
    fn a_low_detection_beside_a_face_keeps_that_frame_from_the_freeze() {
        let mut bench = Bench::new();
        let alone = || vec![detection(face(FACE_2))];
        for millis in [0, 100, 200, 300] {
            assert_eq!(bench.frame_kept(millis, alone()).0, PolicyOutput::Covered);
        }
        let covered = PolicyOutput::Covered;
        assert_eq!(bench.frame_kept(400, alone()), (covered, true), "premise");
        let mut beside = alone();
        beside.push(low_detection(FACE_1));
        assert_eq!(bench.frame_kept(433, beside), (covered, false));
        assert_eq!(bench.frame_kept(933, alone()), (covered, false), "grace");
        assert_eq!(bench.frame_kept(934, alone()), (covered, true), "past it");
    }

    /// A detection under the start bar is not covered until a detection of
    /// its track reaches the bar; then its track is reported, confirmed by
    /// the run it made while low, and covered in that frame.
    #[test]
    fn a_low_detection_becomes_covered_when_it_reaches_the_bar() {
        let mut bench = Bench::new();
        let lost = PolicyOutput::FaceNotFound(bench.settings.face_lost);
        for millis in [0, 100, 200] {
            bench.stages.detector = Some(Faces(vec![low_detection(FACE_1)]));
            bench.deliver(millis);
            assert_eq!(bench.plan.policy(), lost, "at {millis}");
            assert!(bench.plan.regions().is_empty(), "at {millis}");
        }
        assert_eq!(bench.frame(300, &[FACE_1]), PolicyOutput::Covered);
        assert_eq!(bench.plan.regions().len(), 1);
        assert!(bench.covers(FACE_1));
    }

    /// A detect error after a frame with a detection under the start bar
    /// gives the neutral frame at once: the bit is read only with tracks.
    #[test]
    fn a_detect_error_after_a_low_detection_is_neutral_at_once() {
        let mut bench = Bench::new();
        bench.stages.detector = Some(Faces(vec![low_detection(FACE_1)]));
        bench.deliver(0);
        let lost = PolicyOutput::FaceNotFound(bench.settings.face_lost);
        assert_eq!(bench.plan.policy(), lost, "premise");
        bench.stages.detector = None;
        bench.stages.make_detector = || {
            Err(StageError {
                stage: Stage::Detect,
                recovery: Recovery::Restart,
            })
        };
        let state = bench.deliver(33);
        assert!(matches!(state, Some(super::InferenceState::Failed(_))));
        assert_eq!(bench.plan.policy(), PolicyOutput::Neutral);
        assert!(bench.plan.regions().is_empty());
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
    /// 4 px around the crop's centre, so the follower can crop from them;
    /// or, when `faces` is not empty, the face of `faces` whose centroid is
    /// nearest the crop's centre.
    #[derive(Default)]
    struct Marks {
        fail: Option<StageError>,
        panic_in_run: bool,
        panic_in_frame_done: bool,
        /// A face whose crop is centred left of this x is not present.
        absent_left_of: f32,
        faces: Vec<Points>,
    }

    /// The centroid of `points`.
    fn centroid(points: &Points) -> [f32; 2] {
        let n = MESH_POINTS as f32;
        let sum = points
            .iter()
            .fold([0.0, 0.0], |s, p| [s[0] + p.x, s[1] + p.y]);
        [sum[0] / n, sum[1] / n]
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
            let distance = |points: &&Points| {
                let [cx, cy] = centroid(points);
                (cx - x).hypot(cy - y)
            };
            let nearest = self
                .faces
                .iter()
                .min_by(|a, b| distance(a).total_cmp(&distance(b)));
            if let Some(face) = nearest {
                *out = *face;
                return Ok(if x < self.absent_left_of { -5.0 } else { 5.0 });
            }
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

    /// A gate that answers every face not ready, or panics when told to;
    /// with `ready_right_of`, a face whose box is centred right of that x
    /// is answered ready to start.
    #[derive(Default)]
    struct Verdicts {
        panic: bool,
        ready_right_of: Option<i32>,
    }

    impl MaskGate for Verdicts {
        fn readiness(&self, _: MaskKind, track: &FaceTrack, _: &Points, _: FrameSize) -> Readiness {
            assert!(!self.panic, "scripted panic in the gate");
            let rect = track.rect();
            let centre = rect.x + rect.width as i32 / 2;
            let ready = self.ready_right_of.is_some_and(|edge| centre > edge);
            Readiness {
                ready,
                ready_to_start: ready,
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
        fn readiness(
            &self,
            _: MaskKind,
            track: &FaceTrack,
            points: &Points,
            _: FrameSize,
        ) -> Readiness {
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
        let both = answered(&gate, &listed, [Some(a), Some(b)], &[present; 2], &points).0;
        let want = [entry(a, true), entry(b, false)];
        assert_eq!(both, MaskReadiness { targets: want });
        assert_eq!(*gate.calls.borrow(), [(a, 1.0), (b, 2.0)]);
        // Only the second slot listed: its points are the first `follow`
        // wrote; its verdict lands at index 1.
        let gate = ByTrack::default();
        let points = [points_at(2.0), points_at(9.0)];
        let listed = ([Some(&two), None], [1, 0], 1);
        let second = answered(&gate, &listed, [None, Some(b)], &[present, None], &points).0;
        assert_eq!(second.targets, [None, entry(b, false)]);
        assert_eq!(*gate.calls.borrow(), [(b, 2.0)]);
        // `NotPresent`: no call, no entry.
        let gate = ByTrack::default();
        let points = [points_at(1.0), points_at(2.0)];
        let listed = ([Some(&one), Some(&two)], [0, 1], 2);
        let results = [Some(Followed::NotPresent), present];
        let one_absent = answered(&gate, &listed, [Some(a), Some(b)], &results, &points).0;
        assert_eq!(one_absent.targets, [None, entry(b, false)]);
        assert_eq!(*gate.calls.borrow(), [(b, 2.0)]);
    }

    /// A gate that refuses every face.
    struct Refuses;

    impl MaskGate for Refuses {
        fn readiness(&self, _: MaskKind, _: &FaceTrack, _: &Points, _: FrameSize) -> Readiness {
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
        let (readiness, poses, _) = answered(
            &ByTrack::default(),
            &listed,
            [None, Some(TrackId(2))],
            &[present, None],
            &points,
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
        let (_, poses, _) = answered(
            &ByTrack::default(),
            &listed,
            [None, Some(TrackId(2))],
            &[present, None],
            &points,
        );
        assert!(poses[1] == Some(own), "not face_pose of its own points");
    }

    #[test]
    fn no_pose_is_planned_for_a_face_the_gate_refuses() {
        let (one, two) = (track(1, FACE_1), track(2, FACE_2));
        let points = [poseable_at(60.0), poseable_at(70.0)];
        let listed = ([Some(&one), Some(&two)], [0, 1], 2);
        let present = Some(Followed::Landmarks(CropSource::Detection));
        let (readiness, poses, _) = answered(
            &Refuses,
            &listed,
            [Some(TrackId(1)), Some(TrackId(2))],
            &[present; 2],
            &points,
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
        let (readiness, poses, _) = answered(
            &ByTrack::default(),
            &listed,
            [Some(TrackId(2)), None],
            &[present, None],
            &points,
        );
        let target = readiness.targets[0].unwrap();
        assert!(target.ready && !target.ready_to_start, "premise: keep only");
        assert!(poses[0].is_some());
    }

    /// `answers` for a frame of `buffer` captured at 0 ms, with no tracks,
    /// under `gate` and the dental mask.
    fn answered_on<M: MaskGate>(
        gate: &M,
        buffer: &FrameBuffer,
        listed: &Listed<'_>,
        ids: [Option<TrackId>; 2],
        results: &[Option<Followed>; 2],
        points: &[Points; 2],
    ) -> Answers {
        let view = buffer.frame(fixed_generation(1), 0, at(0));
        let settings = settings();
        let input = PolicyInput {
            stamp: view.stamp(),
            inference: Ok(&[]),
            person: PersonSignal::Unknown,
            face_lost: settings.face_lost,
            margin: settings.margin,
            covering: settings.covering,
            unreported_low: false,
        };
        let config = PolicyConfig::default();
        let frame = TrackedFrame {
            input: &input,
            config: &config,
            view: &view,
            timeout: Duration::from_secs(1),
            gate,
            kind: MaskKind::Dental,
        };
        answers(&frame, listed, ids, results, points)
    }

    /// [`answered_on`] a black frame of [`pose_size`].
    fn answered<M: MaskGate>(
        gate: &M,
        listed: &Listed<'_>,
        ids: [Option<TrackId>; 2],
        results: &[Option<Followed>; 2],
        points: &[Points; 2],
    ) -> Answers {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, pose_size()).unwrap();
        answered_on(gate, &buffer, listed, ids, results, points)
    }

    /// The grey of column `x` in a picture lit by `slope` bytes a pixel
    /// toward the picture's right (negative: its left), 120 at x = 96.
    fn grey(x: usize, slope: f32) -> u8 {
        (120.0 + slope * (x as f32 - 96.0))
            .round()
            .clamp(0.0, 255.0) as u8
    }

    /// A frame of [`pose_size`] lit from the picture's right.
    fn lit_buffer() -> FrameBuffer {
        let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, pose_size()).unwrap();
        let mut out = buffer.frame_mut();
        let (bytes, stride) = out.plane_mut();
        for row in bytes.chunks_mut(stride) {
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let g = grey(x, 1.0);
                *pixel = [g, g, g, 0xFF];
            }
        }
        buffer
    }

    /// The sample's two numbers, for comparing.
    fn numbers(sample: Option<LightSample>) -> Option<(f32, f32)> {
        sample.map(|sample| (sample.slope, sample.yaw_degrees))
    }

    /// No seam counts `face_pose`'s calls (a free function), so the one fit
    /// is pinned by its outcome: the plan's pose and the sample both equal,
    /// bit for bit, what that one pose gives; and a face that is not ready
    /// still gives its sample, with no pose.
    #[test]
    fn one_fit_serves_the_sample_and_the_plans_pose() {
        let buffer = lit_buffer();
        let view = buffer.frame(fixed_generation(1), 0, at(0));
        let one = track(1, FACE_1);
        let points = [poseable_at(60.0), points_at(0.0)];
        let pose = garim_vision::face_pose(&points[0], pose_size()).unwrap();
        let slope = garim_vision::skin_slope(&pose, &points[0], &view);
        let want = slope.zip(garim_vision::yaw_against_ray(&pose));
        assert!(want.is_some(), "premise: the face gives a sample");
        let listed = ([Some(&one), None], [0, 0], 1);
        let present = Some(Followed::Landmarks(CropSource::Detection));
        let ids = [Some(TrackId(1)), None];
        let results = [present, None];
        let (_, poses, samples) = answered_on(
            &ByTrack::default(),
            &buffer,
            &listed,
            ids,
            &results,
            &points,
        );
        assert!(poses[0] == Some(pose), "not the one fit's pose");
        assert_eq!(numbers(samples[0]), want);
        assert!(samples[1].is_none());
        let (_, poses, samples) = answered_on(&Refuses, &buffer, &listed, ids, &results, &points);
        assert!(poses.iter().all(Option::is_none));
        assert_eq!(
            numbers(samples[0]),
            want,
            "a face not ready gives its sample"
        );
    }

    /// Face A, turned 50 degrees, at the picture's left, and face B,
    /// frontal, at its right: their landmarks and detector boxes. A's box
    /// is the larger, so the policy lists A for slot 1 and B for slot 2.
    fn faces_a_and_b() -> [(Points, PixelRect); 2] {
        let face = |yaw, x, eye_distance| {
            let spec = garim_vision::hooks::FaceSpec {
                yaw,
                pitch: 0.0,
                roll: 0.0,
                centre: [x, 36.0],
                eye_distance,
            };
            let (points, track) = garim_vision::hooks::plausible_face(spec, pose_size()).unwrap();
            (points, track.rect())
        };
        [face(-50.0, 30.0, 22.0), face(0.0, 96.0, 14.0)]
    }

    const B: usize = 1;

    /// A picture black left of x = 64 (face A's half) and, right of it,
    /// grey lit by `slope` ([`grey`]).
    fn lit_picture(slope: f32) -> FakePicture {
        FakePicture::from_fn(Layout::Bgra, pose_size(), move |_, _, column| {
            let x = column / 4;
            match (column % 4, x < 64) {
                (3, _) => 0xFF,
                (_, true) => 0,
                (_, false) => grey(x, slope),
            }
        })
    }

    fn black_picture() -> FakePicture {
        FakePicture::from_fn(Layout::Bgra, pose_size(), |_, _, column| {
            if column % 4 == 3 { 0xFF } else { 0 }
        })
    }

    /// A cover that records the light its input gives and draws nothing.
    struct LightSeen(Option<f32>);

    impl Cover for LightSeen {
        fn cover(&mut self, input: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            self.0 = Some(input.mask_light());
            Ok(())
        }
    }

    impl Bench {
        fn marks(&mut self) -> &mut Marks {
            self.stages.landmarks.landmarker.as_mut().unwrap()
        }

        /// Plans a frame captured at `millis` in which `faces` are
        /// detected, and returns the light [`CoverInput::mask_light`]
        /// gives a cover drawing that frame under the plan.
        fn light_at(&mut self, millis: u64, faces: &[(Points, PixelRect)]) -> f32 {
            let found = faces.iter().map(|(_, rect)| detection(*rect)).collect();
            self.stages.detector = Some(Faces(found));
            self.camera.deliver(&self.picture.picture(), at(millis));
            let next = self.receiver.next_frame(Duration::from_secs(1));
            let (context, settings) = (&self.context, self.settings);
            self.stages.plan(context, settings, &next, &mut self.plan);
            let frame = next.unwrap();
            let mut seen = LightSeen(None);
            let mut out = FrameBuffer::new(PixelFormat::Bgra8, self.context.size).unwrap();
            run_cover(&mut seen, frame.frame(), &self.plan, out.frame_mut()).unwrap();
            seen.0.unwrap()
        }

        /// The light of the first frame from `from` ms, 100 ms apart, whose
        /// plan has a mask pose, with `faces` detected.
        fn next_masked_light(&mut self, from: u64, faces: &[(Points, PixelRect)]) -> f32 {
            for millis in (from..from + 1000).step_by(100) {
                let light = self.light_at(millis, faces);
                if mask_poses(&self.plan).iter().any(Option::is_some) {
                    return light;
                }
            }
            panic!("no mask pose within a second");
        }
    }

    /// A styled bench whose policy masks B at slot 2 and refuses A: A and
    /// B detected and followed from 0 to 300 ms on a black picture, which
    /// gives no light sample, so the light is still 0.
    fn bench_masking_b(faces: &[(Points, PixelRect); 2]) -> Bench {
        let mut bench = Bench::styled();
        bench.stages.gate.ready_right_of = Some(64);
        bench.picture = black_picture();
        for millis in [0, 100, 200, 300] {
            assert_eq!(bench.light_at(millis, faces), 0.0);
            if let Some(marks) = bench.stages.landmarks.landmarker.as_mut() {
                marks.faces = faces.iter().map(|(points, _)| *points).collect();
            }
        }
        assert!(
            mask_poses(&bench.plan)[1].is_some(),
            "premise: B masked at slot 2"
        );
        bench
    }

    /// The light planned at 400 ms (A and B detected, the picture lit by
    /// `slope`) and at 500 ms (B alone, so listed alone at slot 2, the
    /// picture lit by twice `slope`).
    ///
    /// Each pairing the wiring could get wrong changes them: A, past 35
    /// degrees and on black, gives no sample of its own and makes B's
    /// excluded were B's sample to use A's pose; points read at the slot
    /// index at 500 ms are not B's; slope and yaw swapped give a value at
    /// the clamp whose sign follows B's yaw, not the light.
    fn lit_twice(slope: f32) -> (f32, f32) {
        let faces = faces_a_and_b();
        let a_pose = garim_vision::face_pose(&faces[0].0, pose_size()).ok();
        let a_yaw = a_pose.as_ref().and_then(garim_vision::yaw_against_ray);
        assert!(
            a_yaw.is_none_or(|yaw| yaw.abs() > 35.0),
            "premise: A gives no light: {a_yaw:?}"
        );
        let mut bench = bench_masking_b(&faces);
        bench.picture = lit_picture(slope);
        let both = bench.light_at(400, &faces);
        bench.picture = lit_picture(2.0 * slope);
        let alone = bench.light_at(500, &faces[B..]);
        (both, alone)
    }

    #[test]
    fn a_face_lit_from_the_pictures_right_gives_a_positive_mask_light_in_the_plan() {
        let (both, alone) = lit_twice(1.0);
        assert!(0.0 < both && both < MASK_LIGHT_X_MAX, "{both}");
        assert!(
            both < alone && alone < MASK_LIGHT_X_MAX,
            "{both} then {alone}"
        );
    }

    #[test]
    fn a_face_lit_from_the_pictures_left_gives_a_negative_mask_light_in_the_plan() {
        let (both, alone) = lit_twice(-1.0);
        assert!(-MASK_LIGHT_X_MAX < both && both < 0.0, "{both}");
        assert!(
            -MASK_LIGHT_X_MAX < alone && alone < both,
            "{both} then {alone}"
        );
    }

    /// B masked and lit at 400 ms, so the light has a value.
    fn bench_with_a_light(faces: &[(Points, PixelRect); 2]) -> (Bench, f32) {
        let mut bench = bench_masking_b(faces);
        bench.picture = lit_picture(1.0);
        let fed = bench.light_at(400, &faces[B..]);
        assert!(fed > 0.0, "premise: a light was fed");
        (bench, fed)
    }

    /// A ready face on a black picture: its points fit a pose, but the
    /// estimate finds no sample (every patch near black). The face keeps
    /// its pose in the answer and its mask in the plan, and the plan
    /// carries the value fed earlier, held.
    #[test]
    fn a_face_whose_picture_gives_no_sample_still_gets_its_pose_and_plan() {
        let faces = faces_a_and_b();
        let (points, _) = faces[B];
        let black = FrameBuffer::new(PixelFormat::Bgra8, pose_size()).unwrap();
        let two = track(2, FACE_2);
        let listed = ([Some(&two), None], [0, 0], 1);
        let present = Some(Followed::Landmarks(CropSource::Detection));
        let ids = [Some(TrackId(2)), None];
        let (_, poses, samples) = answered_on(
            &ByTrack::default(),
            &black,
            &listed,
            ids,
            &[present, None],
            &[points, points_at(0.0)],
        );
        assert!(poses[0].is_some(), "no pose for a face with no sample");
        assert!(numbers(samples[0]).is_none(), "a sample on black");
        let (mut bench, fed) = bench_with_a_light(&faces);
        bench.picture = black_picture();
        assert_eq!(bench.light_at(500, &faces[B..]), fed);
        assert!(mask_poses(&bench.plan)[1].is_some(), "B's mask not planned");
    }

    /// At 500 ms the model finds no face, on a picture that would pull the
    /// light the other way; at 600 ms it finds B again on a black picture
    /// (no sample), and B's mask is drawn under the value fed at 400 ms.
    #[test]
    fn a_landmark_model_that_returns_nothing_leaves_the_light_held_and_the_face_covered_as_before()
    {
        let faces = faces_a_and_b();
        let (mut bench, fed) = bench_with_a_light(&faces);
        bench.marks().absent_left_of = f32::INFINITY;
        bench.picture = lit_picture(-1.0);
        assert_eq!(bench.light_at(500, &faces[B..]), 0.0, "no mask is drawn");
        assert_eq!(mask_poses(&bench.plan), [None, None]);
        let (_, rect) = faces[B];
        let centre = PixelPoint {
            x: rect.x + rect.width as i32 / 2,
            y: rect.y + rect.height as i32 / 2,
        };
        let regions = bench.plan.regions();
        let region = regions.iter().find(|region| region.rect().contains(centre));
        assert_eq!(region.map(CoverRegion::draw), Some(RegionDraw::Blur));
        bench.marks().absent_left_of = 0.0;
        bench.picture = black_picture();
        assert_eq!(bench.next_masked_light(600, &faces[B..]), fed);
    }

    #[test]
    fn a_landmark_model_error_gives_the_neutral_frame_and_holds_the_light() {
        let faces = faces_a_and_b();
        let (mut bench, fed) = bench_with_a_light(&faces);
        bench.marks().fail = Some(POSE_RETRY);
        bench.picture = lit_picture(-1.0);
        assert_eq!(bench.light_at(500, &faces[B..]), 0.0);
        assert_eq!(bench.plan.policy(), PolicyOutput::Neutral);
        bench.marks().fail = None;
        bench.picture = black_picture();
        assert_eq!(bench.next_masked_light(600, &faces[B..]), fed);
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
            segment_box(),
            landscape(),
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
        let mut stages = Stages::new(
            make_detector,
            make_landmarker,
            Verdicts::default(),
            segment_box(),
            landscape(),
        );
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

    /// A detector that finds face 1 and, on each run, switches the SHARED
    /// settings' mask kind to the other one: right after the frame's one
    /// read of the settings (made before detection), so any later read of
    /// the kind on the way to the gate sees the other one.
    struct KindSwitcher {
        shared: Arc<Shared>,
        found: Vec<Detection>,
    }

    impl Detect for KindSwitcher {
        fn detect(&mut self, _frame: &Frame<'_>) -> Result<&[Detection], StageError> {
            let mut settings = lock(&self.shared.settings);
            settings.render.mask_kind = match settings.render.mask_kind {
                MaskKind::Dental => MaskKind::ThreePanel,
                MaskKind::ThreePanel => MaskKind::Dental,
            };
            drop(settings);
            Ok(&self.found)
        }
    }

    /// A gate that notes the kind of every call and answers not ready.
    #[derive(Default)]
    struct KindsSeen(Arc<std::sync::Mutex<Vec<MaskKind>>>);

    impl MaskGate for KindsSeen {
        fn readiness(&self, kind: MaskKind, _: &FaceTrack, _: &Points, _: FrameSize) -> Readiness {
            lock(&self.0).push(kind);
            Readiness {
                ready: false,
                ready_to_start: false,
            }
        }
    }

    /// Every gate call of a frame is made with the kind of the settings the
    /// frame's pair carries, though the detector switches the shared kind
    /// during the frame: a path that reads the shared settings again
    /// anywhere from detection to the gate fails.
    #[test]
    fn the_gate_is_asked_with_the_kind_of_the_frames_settings() {
        let size = FrameSize::new(128, 72).unwrap();
        let capture = FakeCapture::new();
        let (mut camera, mut receivers) = open_fake(&capture, size, NonZeroU8::MIN).unwrap();
        let mut context = context(size);
        context.limits.capture_timeout = Duration::from_secs(5);
        context.frame_wait = Duration::from_secs(5);
        let mut styled = settings();
        styled.render.mask_hold = true;
        styled.render.style = CoverStyle::Mask;
        *lock(&context.shared.settings) = styled;
        let shared = Arc::clone(&context.shared);
        let make_detector = move || {
            Ok(KindSwitcher {
                shared: Arc::clone(&shared),
                found: vec![detection(face(FACE_1))],
            })
        };
        let make_landmarker = || Ok(Marks::default());
        let seen = KindsSeen::default();
        let calls = Arc::clone(&seen.0);
        let mut stages = Stages::new(
            make_detector,
            make_landmarker,
            seen,
            segment_box(),
            landscape(),
        );
        let picture = FakePicture::marker(Layout::Bgra, size);
        let receiver = receivers.remove(0);
        let mut frames = Vec::new();
        std::thread::scope(|scope| {
            let (context, stages) = (&context, &mut stages);
            scope.spawn(move || run_stages(context, receiver, stages, CoverPlan::new()));
            let stop = AtomicBool::new(false);
            for millis in (0..10).map(|k| k * 100) {
                let time = CaptureTime::from_duration(Duration::from_millis(millis));
                camera.deliver(&picture.picture(), time);
                let pair = context.shared.slot.take(Duration::from_secs(5), &stop);
                let pair = pair.unwrap();
                let asked = mem::take(&mut *lock(&calls));
                frames.push((pair.settings.render.mask_kind, asked));
                context.shared.slot.shelve(pair.plan);
            }
            context.shared.request_stop();
            drop(camera);
        });
        let asked: Vec<_> = frames
            .iter()
            .filter(|(_, asked)| !asked.is_empty())
            .collect();
        assert!(
            asked.len() >= 4,
            "too few frames reached the gate: {frames:?}"
        );
        for (kind, calls) in &asked {
            assert!(calls.iter().all(|call| call == kind), "{frames:?}");
        }
        let kinds = asked.iter().map(|(kind, _)| *kind);
        assert!(kinds.clone().any(|kind| kind == MaskKind::Dental));
        assert!(kinds.into_iter().any(|kind| kind == MaskKind::ThreePanel));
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
                stages: Stages::new(
                    make,
                    make_marks,
                    Verdicts::default(),
                    segment_box(),
                    landscape(),
                ),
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

    /// The lines of `SegmentStage::{name}`'s body in this file, read with
    /// LF and with CRLF endings, trimmed: one list per ending.
    fn stage_fn_lines(name: &str) -> [Vec<String>; 2] {
        let lf = include_str!("inference.rs").replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");
        let head = format!("    fn {name}(");
        [lf, crlf].map(|text| {
            text.lines()
                .skip_while(|line| !line.starts_with(&head))
                .take_while(|line| *line != "    }")
                .map(|line| line.trim().to_owned())
                .collect()
        })
    }

    /// Where in `lines` the first line holding `needle` is.
    fn line_of(lines: &[String], needle: &str) -> usize {
        lines
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("no line holds {needle:?}"))
    }

    /// The matte thread reads `wanted` when it takes the drop; `frame_off`
    /// writes it outside the mailbox's lock, so the write must come before
    /// the section that asks for the drop.
    #[test]
    fn frame_off_writes_the_want_before_it_asks_for_the_drop() {
        for lines in stage_fn_lines("frame_off") {
            let wanted = line_of(&lines, "flags.set_wanted(false);");
            let asked = line_of(&lines, "link.mailbox.section(");
            assert!(wanted < asked, "{lines:?}");
        }
    }

    /// `fall_back`'s doc states this order; the matte thread reads the
    /// choice when it takes the drop.
    #[test]
    fn fall_back_stores_the_choice_before_it_asks_for_the_drop() {
        for lines in stage_fn_lines("fall_back") {
            let stored = line_of(&lines, "self.store_fall_back();");
            let asked = line_of(&lines, "desk.switch_off();");
            assert!(stored < asked, "{lines:?}");
        }
    }

    // --- The background stage's protocol, driven by hand ---
    //
    // A real mailbox and store; the matte thread's side is played by
    // calling `try_next` and `finish` directly. No thread, capture time
    // only.

    use garim_core::{FrameStamp, Matte};
    use garim_render::BackgroundEffect;

    use garim_vision::SegmenterKind;

    use super::{BackgroundState as Background, Closed, SegmentStage};
    use crate::pipeline::Halt;
    use crate::pipeline::matte::{FailureKind, MatteLink, Next, Outcome, failure_of};

    /// A capture timeout, the `Restart` wait.
    const WAIT: Duration = Duration::from_millis(100);

    fn picture_of(width: u32, height: u32) -> FrameBuffer {
        let size = FrameSize::new(width, height).unwrap();
        let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        {
            let mut frame = buffer.frame_mut();
            for y in 0..height {
                if let Some(row) = frame.row_mut(y) {
                    row.fill(0x80);
                }
            }
        }
        buffer
    }

    fn zero(values: &[f32]) -> bool {
        values.iter().all(|&v| v == 0.0)
    }

    struct Protocol {
        stage: SegmentStage,
        link: MatteLink,
        /// The matte thread's own box.
        matte_own: Box<[f32]>,
        picture: FrameBuffer,
        timeout: Duration,
        /// The run's choice, shared with the stage.
        choice: Arc<SegmenterChoice>,
        /// Whether the played matte thread holds a segmenter when it takes
        /// an input (a run), or not (a build).
        holds: bool,
        /// The loop's switch flags; its worker is the test's own thread, so
        /// an ask only unparks it.
        flags: Arc<Flags>,
        /// The loop's slot, played: [`Protocol::ready`] puts a result.
        slot: PreparedSlot<u8>,
    }

    impl Protocol {
        fn new() -> Protocol {
            Protocol::starting_at(SegmenterKind::Landscape)
        }

        /// A protocol whose run's choice starts at `kind`.
        fn starting_at(kind: SegmenterKind) -> Protocol {
            let halt = Arc::new(std::sync::Mutex::new(Halt {
                inference_done: false,
                matte_done: false,
            }));
            let link = MatteLink::new(halt, Arc::new(std::sync::Condvar::new())).unwrap();
            let choice = Arc::new(SegmenterChoice::new(kind));
            let flags = Arc::new(Flags::new(Arc::new(Preparing::new()), Arc::clone(&choice)));
            flags.set_worker(std::thread::current());
            Protocol {
                stage: SegmentStage::new(segment_box(), Arc::clone(&choice)),
                link,
                matte_own: segment_box(),
                picture: picture_of(64, 36),
                timeout: WAIT,
                choice,
                holds: false,
                slot: PreparedSlot::new(Arc::clone(&flags)),
                flags,
            }
        }

        /// A preparation answered: the played worker clears the ask and
        /// puts a result (kept while the effect is wanted).
        fn ready(&self) {
            self.flags.clear_asked();
            self.slot.put(1);
        }

        /// The asks made so far.
        fn asks(&self) -> u32 {
            self.flags.asks()
        }

        /// The two counts: landscape's and multiclass's.
        fn counts(&self) -> [u8; 2] {
            self.stage.failures.map(|failures| failures.count)
        }

        /// Landscape built at frame 1 (0 ms) and held, a preparation ready,
        /// then frame 2 (100 ms) moves the stage and posts a multiclass
        /// input, which the played matte thread takes from the slot and
        /// runs: the stage is on multiclass, holding it.
        fn switched() -> Protocol {
            let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
            p.on(1, 0);
            assert_eq!(p.take_kind(), (SegmenterKind::Landscape, true));
            p.finish(Outcome::Built);
            p.holds = true;
            p.ready();
            p.on(2, 100);
            assert_eq!(p.take_kind(), (SegmenterKind::Multiclass, false));
            assert!(p.slot.take().is_some(), "premise: taken from the slot");
            p.finish(Outcome::Ran);
            assert_eq!(p.stage.on, SegmenterKind::Multiclass, "premise");
            p
        }

        fn stamp(&self, generation: u64, n: u64, millis: u64) -> FrameStamp {
            self.picture
                .frame(fixed_generation(generation), n, at(millis))
                .stamp()
        }

        /// A frame of generation 1 with the effect on, as `Stages::plan`
        /// runs one of the loop's size; returns what the status reads.
        fn on(&mut self, n: u64, millis: u64) -> Background {
            self.on_in(1, n, millis)
        }

        fn on_in(&mut self, generation: u64, n: u64, millis: u64) -> Background {
            let frame = self
                .picture
                .frame(fixed_generation(generation), n, at(millis));
            let link = &self.link;
            self.stage
                .generation_seen(link, frame.stamp(), self.timeout);
            self.stage
                .frame_on((link, &self.flags), &frame, self.timeout);
            self.stage.reported
        }

        /// A frame with the effect off, of the generation seen last.
        fn off(&mut self) {
            self.stage.frame_off((&self.link, &self.flags));
        }

        fn next(&mut self) -> Option<Next> {
            self.link
                .mailbox
                .try_next(&mut self.matte_own, &self.link.store, self.holds)
        }

        /// The matte thread takes the waiting input (controls first);
        /// returns its stamp.
        fn take(&mut self) -> FrameStamp {
            loop {
                match self.next() {
                    Some(Next::Input { stamp, .. }) => return stamp,
                    Some(Next::Stop) | None => panic!("no input to take"),
                    Some(_) => {}
                }
            }
        }

        fn finish(&mut self, outcome: Outcome) {
            self.matte_own.fill(0.0);
            self.link.mailbox.finish(outcome);
        }

        /// The landscape model's count.
        fn count(&self) -> u8 {
            self.stage.failures[0].count
        }

        fn hung(&self) -> bool {
            matches!(self.stage.closed, Closed::Hung { .. })
        }

        /// The kind and build flag of the input the matte thread takes next
        /// (controls first).
        fn take_kind(&mut self) -> (SegmenterKind, bool) {
            self.take();
            let step = self.link.mailbox.section(|desk| desk.in_flight()).unwrap();
            (step.kind, step.build)
        }

        /// A multiclass segmenter built at frame 1 (0 ms), then frame 2
        /// (100 ms) posted; the played matte thread holds it from then on.
        fn multiclass_built() -> Protocol {
            let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
            p.on(1, 0);
            assert_eq!(p.take_kind(), (SegmenterKind::Landscape, true));
            p.finish(Outcome::Built);
            p.holds = true;
            p.ready();
            p.on(2, 100);
            assert_eq!(p.stage.on, SegmenterKind::Multiclass, "premise: switched");
            // The played matte thread takes the prepared one with this input.
            assert!(p.slot.take().is_some());
            p
        }

        /// A multiclass segmenter built, then its run of frame 2 fails
        /// `Fatal`, read at frame 3 (200 ms): the frame that falls back.
        fn fallen_back_by_a_fatal_run() -> Protocol {
            let mut p = Protocol::multiclass_built();
            p.take();
            p.finish(Outcome::Failed(FailureKind::Fatal));
            p.holds = false;
            p.on(3, 200);
            assert_eq!(p.choice.kind(), SegmenterKind::Landscape, "premise");
            p
        }

        /// Frames 100 ms apart from `from` up to and including `to`,
        /// numbered from `n`; returns the next number and the last status.
        fn frames(&mut self, n: u64, from: u64, to: u64) -> (u64, Background) {
            let (mut n, mut state) = (n, Background::Off);
            for millis in (from..to).step_by(100).chain([to]) {
                state = self.on(n, millis);
                n += 1;
            }
            (n, state)
        }

        /// Takes the waiting input, then frames until it is declared
        /// unanswered `HOLD_BOUND` later; then it returns as `outcome`, and
        /// the next frame reopens.
        fn hang(&mut self, from: u64, outcome: Outcome) -> u64 {
            self.take();
            assert_eq!(self.on(from, from), Background::NotAnswering);
            self.finish(outcome);
            from + 100
        }
    }

    /// The post carries the kind its box was filled for: the stage's at the
    /// fill (multiclass when a prepared one waits at the first fill). The
    /// multiclass kind's box holds `2 v - 1` of the picture's grey, the
    /// landscape kind's `v`.
    #[test]
    fn the_post_carries_the_kind_taken_at_the_fill() {
        for kind in [SegmenterKind::Landscape, SegmenterKind::Multiclass] {
            let mut p = Protocol::starting_at(kind);
            if kind == SegmenterKind::Multiclass {
                p.flags.set_wanted(true);
                p.ready();
            }
            p.on(1, 0);
            let next = p.next();
            assert!(
                matches!(next, Some(Next::Input { kind: posted, .. }) if posted == kind),
                "{next:?}"
            );
            let v = f32::from(0x80_u8) / 255.0;
            let expected = match kind {
                SegmenterKind::Landscape => v,
                SegmenterKind::Multiclass => 2.0 * v - 1.0,
            };
            assert!((p.matte_own[0] - expected).abs() < 1e-6, "{kind:?}");
            assert!(zero(&p.matte_own[kind.input_len()..]), "{kind:?}");
        }
    }

    /// Frames 100 ms apart from 100 ms on, numbered from `n`: the stage is
    /// still open just before `bound_millis` and no longer open at it.
    fn unanswered_by(p: &mut Protocol, n: u64, bound_millis: u64) {
        let mut n = n;
        for millis in (100..bound_millis - 1)
            .step_by(100)
            .chain([bound_millis - 1])
        {
            p.on(n, millis);
            assert_eq!(p.stage.closed, Closed::Open, "{millis}");
            n += 1;
        }
        p.on(n, bound_millis);
        assert_ne!(p.stage.closed, Closed::Open);
    }

    /// A landscape step taken at frame 0, a build when `build`, is
    /// unanswered at `bound_millis`.
    fn unanswered_at(build: bool, bound_millis: u64) {
        let mut p = Protocol::new();
        p.holds = !build;
        p.on(0, 0);
        p.take();
        unanswered_by(&mut p, 1, bound_millis);
    }

    /// A landscape build is unanswered at the hold bound.
    #[test]
    fn a_landscape_build_is_unanswered_at_the_hold_bound() {
        unanswered_at(true, 1000);
    }

    /// A run is unanswered at the hold bound, a multiclass one (after a
    /// switch) as a landscape one.
    #[test]
    fn a_run_in_flight_is_still_hung_at_one_second() {
        unanswered_at(false, 1000);
        let mut p = Protocol::new();
        p.holds = true;
        p.on(0, 0);
        p.take();
        assert_eq!(p.on(1, 1000), Background::NotAnswering, "landscape");
        let mut p = Protocol::switched();
        p.on(3, 200);
        p.take();
        assert_eq!(p.on(4, 1199), Background::Running, "multiclass, under");
        assert_eq!(p.on(5, 1200), Background::NotAnswering, "multiclass, at");
    }

    // --- The switch to the multiclass model ---

    /// The fill rule asks for a preparation when every condition holds,
    /// and not when any one fails (a row per condition: narrower than
    /// every combination, enough for a rule that is a plain AND).
    #[test]
    fn the_fill_rule_asks_only_when_every_condition_holds() {
        type Break = fn(&mut Protocol);
        let rows: [(&str, Break); 10] = [
            ("all hold", |_| {}),
            ("no worker", |p| {
                p.flags = Arc::new(Flags::new(
                    Arc::new(Preparing::new()),
                    Arc::clone(&p.choice),
                ))
            }),
            ("a result waits", |p| {
                p.flags.set_wanted(true);
                p.slot.put(1);
            }),
            ("the slot is closed", |p| p.slot.close()),
            ("an ask is out", |p| p.flags.ask()),
            ("the loop failed", |p| p.flags.set_failed()),
            ("in flight elsewhere", |p| {
                std::mem::forget(p.flags.preparing().try_begin());
            }),
            ("fell back", |p| p.choice.fall_back()),
            ("the stage is closed", |p| p.stage.closed = Closed::ByRule),
            ("a multiclass restart's wait", |p| {
                p.stage.ask_from = Some(at(0));
            }),
        ];
        for (row, broken) in rows {
            let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
            broken(&mut p);
            let before = p.asks();
            p.on(1, 10);
            let asked = p.asks() > before;
            assert_eq!(asked, row == "all hold", "{row}");
        }
        let mut p = Protocol::switched();
        let before = p.asks();
        p.on(3, 200);
        assert_eq!(p.asks(), before, "on multiclass already");
    }

    /// The fill that sees a result waiting moves the stage and posts its
    /// input as multiclass, not a build; the multiclass count's stretch
    /// starts there.
    #[test]
    fn the_stage_moves_to_multiclass_at_the_fill_that_sees_one_waiting() {
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        assert_eq!(p.take_kind(), (SegmenterKind::Landscape, true));
        p.finish(Outcome::Built);
        p.holds = true;
        p.on(2, 100);
        assert_eq!(p.take_kind(), (SegmenterKind::Landscape, false));
        p.finish(Outcome::Ran);
        p.ready();
        p.on(3, 200);
        assert_eq!(p.stage.on, SegmenterKind::Multiclass);
        assert_eq!(p.take_kind(), (SegmenterKind::Multiclass, false));
        assert_eq!(p.stage.failures[1].since, Some(at(200)));
    }

    /// A section that moved the stage (here "not ready") posts nothing:
    /// its box was filled for the kind that ended; the next frame fills and
    /// posts landscape.
    #[test]
    fn a_section_that_moved_the_stage_posts_nothing_and_the_next_frame_posts_landscape() {
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Built);
        p.holds = true;
        p.ready();
        p.on(2, 100);
        assert_eq!(p.take_kind(), (SegmenterKind::Multiclass, false));
        // The slot was emptied before the matte thread's take (a drop in
        // between): it answers "not ready".
        p.slot.empty();
        p.finish(Outcome::NotReady);
        p.on(3, 200);
        assert_eq!(p.stage.on, SegmenterKind::Landscape);
        assert_eq!(p.next(), None, "the moving section posted nothing");
        p.on(4, 300);
        assert_eq!(p.take_kind(), (SegmenterKind::Landscape, false));
    }

    /// "Not ready" returns the stage to landscape and counts one multiclass
    /// failure. What can still give it: a drop taken while the effect was
    /// off emptied the slot, and this thread's read of `waits` had not yet
    /// seen that, so the stage moved; or a take of the wrong kind. When the
    /// "not ready" comes after an on edge, the off edge's reset does not
    /// clear it: one count, accepted.
    #[test]
    fn not_ready_returns_the_stage_to_landscape_and_counts_one_multiclass_failure() {
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Built);
        p.holds = true;
        p.ready();
        p.on(2, 100);
        p.take();
        p.finish(Outcome::NotReady);
        p.on(3, 200);
        assert_eq!((p.stage.on, p.counts()), (SegmenterKind::Landscape, [0, 1]));
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Built);
        p.holds = true;
        p.ready();
        p.off();
        p.flags.set_wanted(true);
        assert!(p.flags.waits(), "premise: the mirror still says waits");
        p.on(2, 100);
        assert_eq!(p.stage.on, SegmenterKind::Multiclass);
        p.take();
        p.finish(Outcome::NotReady);
        p.on(3, 200);
        assert_eq!(p.counts(), [0, 1]);
    }

    /// A multiclass run left unanswered past the hold bound is counted in
    /// the multiclass count, not the landscape one.
    #[test]
    fn an_unanswered_multiclass_run_counts_as_multiclass() {
        let mut p = Protocol::switched();
        p.on(3, 200);
        assert_eq!(p.take_kind(), (SegmenterKind::Multiclass, false));
        p.frames(4, 300, 1300);
        assert_eq!(p.counts(), [0, 1]);
    }

    /// After a multiclass `Restart` holds back the next ask, an off and on
    /// edge forgets that wait: the next opening asks at once.
    #[test]
    fn an_off_and_on_after_a_multiclass_restart_asks_at_once() {
        let mut p = Protocol::switched();
        p.on(3, 200);
        p.take();
        p.finish(Outcome::Failed(FailureKind::Restart));
        // Both frames inside the wait (`WAIT` from the failed input's 200 ms).
        p.on(4, 220);
        assert_eq!(p.stage.on, SegmenterKind::Landscape, "premise");
        p.off();
        p.flags.clear_asked();
        let asks = p.asks();
        p.on(5, 250);
        assert_eq!(p.asks(), asks + 1, "asked at the switch-on");
    }

    /// Three switches, each answered "not ready": the third falls back for
    /// the process, and the healthy landscape segmenter the matte thread
    /// still holds is kept: no "drop everything", the switch count
    /// unchanged, the store kept, the next input a landscape run.
    #[test]
    fn three_not_readies_fall_back_and_keep_the_landscape_segmenter() {
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Built);
        p.holds = true;
        let (mut n, mut millis) = (2, 100);
        for round in 0..3 {
            p.ready();
            p.on(n, millis);
            let stamp = p.take();
            p.slot.empty();
            if round == 2 {
                assert!(p.link.store.put(&matte_for(stamp), p.link.store.count()));
            }
            let switches = p.link.mailbox.section(|desk| desk.switches());
            p.finish(Outcome::NotReady);
            p.on(n + 1, millis + 100);
            if round < 2 {
                assert_eq!(p.choice.kind(), SegmenterKind::Multiclass, "{round}");
                assert_eq!(p.next(), None, "{round}: the moving frame posts nothing");
            } else {
                assert_eq!(p.choice.kind(), SegmenterKind::Landscape);
                assert_eq!(p.next(), None, "no drop everything, no post");
                let now = p.link.mailbox.section(|desk| desk.switches());
                assert_eq!(now, switches, "the switch count unchanged");
                let mut out = empty_pair();
                assert!(p.link.store.copy_for(stamp, &mut out).is_some(), "kept");
            }
            (n, millis) = (n + 2, millis + 200);
        }
        p.on(n, millis);
        assert_eq!(p.take_kind(), (SegmenterKind::Landscape, false), "a run");
    }

    /// A multiclass `Restart`: back to landscape at once, counted for
    /// multiclass, landscape inputs filled and posted on; only the next ask
    /// waits a capture timeout.
    #[test]
    fn a_multiclass_restart_keeps_landscape_inputs_going_and_holds_back_only_the_ask() {
        let mut p = Protocol::switched();
        p.on(3, 200);
        p.take();
        p.finish(Outcome::Failed(FailureKind::Restart));
        p.holds = false;
        let asks = p.asks();
        // Frames inside the multiclass wait (`WAIT` from the failed input's
        // 200 ms).
        p.on(4, 250);
        assert_eq!((p.stage.on, p.counts()), (SegmenterKind::Landscape, [0, 1]));
        p.on(5, 280);
        assert_eq!(p.take_kind(), (SegmenterKind::Landscape, true));
        assert_eq!(p.stage.wait_from, None, "landscape does not wait");
        assert_eq!(p.asks(), asks, "no ask within the wait");
        p.finish(Outcome::Built);
        p.holds = true;
        let after = 200 + u64::try_from(WAIT.as_millis()).unwrap();
        p.on(6, after);
        assert_eq!(p.asks(), asks + 1, "asked once the wait is over");
    }

    #[test]
    fn a_multiclass_fatal_falls_back_at_once() {
        let mut p = Protocol::switched();
        p.on(3, 200);
        p.take();
        p.finish(Outcome::Failed(FailureKind::Fatal));
        p.on(4, 300);
        assert_eq!(p.choice.kind(), SegmenterKind::Landscape);
        assert_eq!(p.stage.on, SegmenterKind::Landscape);
    }

    /// Three counted multiclass failures (each after a switch) fall back,
    /// and no preparation is asked after it.
    #[test]
    fn three_counted_multiclass_failures_fall_back_and_ask_no_more() {
        let mut p = Protocol::switched();
        let mut millis = 200;
        for round in 0..3 {
            p.on(10 + round * 10, millis);
            p.take();
            p.finish(Outcome::Failed(FailureKind::Panic));
            p.holds = false;
            p.on(11 + round * 10, millis + 100);
            if round < 2 {
                assert_eq!(p.choice.kind(), SegmenterKind::Multiclass, "{round}");
                p.on(12 + round * 10, millis + 200);
                p.take();
                p.finish(Outcome::Built);
                p.holds = true;
                p.ready();
                p.on(13 + round * 10, millis + 300);
                p.take();
                assert!(p.slot.take().is_some());
                p.finish(Outcome::Ran);
            }
            millis += 1000;
        }
        assert_eq!(p.choice.kind(), SegmenterKind::Landscape);
        let asks = p.asks();
        p.frames(100, millis, millis + 2000);
        assert_eq!(p.asks(), asks, "no ask after the fall-back");
    }

    /// Two landscape failures and one multiclass failure (and the reverse)
    /// neither close the stage nor fall back: the counts are per kind.
    #[test]
    fn landscape_and_multiclass_failures_do_not_add_up() {
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Built);
        p.holds = true;
        for (n, millis) in [(2, 100), (4, 300)] {
            p.on(n, millis);
            p.take();
            p.finish(Outcome::Failed(FailureKind::Panic));
            p.holds = false;
            p.on(n + 1, millis + 100);
            p.take();
            p.finish(Outcome::Built);
            p.holds = true;
        }
        assert_eq!(p.counts(), [2, 0], "premise");
        p.ready();
        p.on(6, 500);
        p.take();
        assert!(p.slot.take().is_some());
        p.finish(Outcome::Failed(FailureKind::Panic));
        p.on(7, 600);
        assert_eq!(p.counts(), [2, 1]);
        assert_eq!(p.stage.closed, Closed::Open);
        assert_eq!(p.choice.kind(), SegmenterKind::Multiclass);
    }

    /// A landscape run in flight when the stage moves to multiclass, then
    /// unanswered: counted for landscape.
    #[test]
    fn an_unanswered_landscape_run_at_the_switch_counts_as_landscape() {
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Built);
        p.holds = true;
        p.on(2, 100);
        p.take();
        p.ready();
        p.frames(3, 200, 1100);
        assert_eq!(p.counts(), [1, 0]);
    }

    /// A stable multiclass stretch (from the switch, `STABLE_AFTER` and
    /// `STABLE_FRAMES` good runs) forgives one `Restart`, as a landscape one
    /// is forgiven today.
    #[test]
    fn a_stable_multiclass_stretch_forgives_one_restart() {
        let mut p = Protocol::switched();
        let stable = u64::try_from(STABLE_AFTER.as_millis()).unwrap();
        let mut n = 3;
        for millis in (200..200 + stable).step_by(1000) {
            p.on(n, millis);
            p.take();
            p.finish(Outcome::Ran);
            n += 1;
        }
        let at_end = 200 + stable;
        p.on(n, at_end);
        p.take();
        p.finish(Outcome::Failed(FailureKind::Restart));
        p.on(n + 1, at_end + 100);
        assert_eq!(p.counts(), [0, 0], "forgiven");
    }

    /// A failed preparation stores the fall-back at the next fill and keeps
    /// the landscape segmenter: no switch-off, the store kept, one line.
    #[test]
    fn a_failed_preparation_stores_the_fall_back_and_keeps_the_landscape_segmenter() {
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Built);
        p.holds = true;
        let switches = p.link.mailbox.section(|desk| desk.switches());
        p.flags.set_failed();
        let text = crate::test_log::captured(|| {
            p.on(2, 100);
        });
        assert_eq!(p.choice.kind(), SegmenterKind::Landscape);
        assert_eq!(p.link.mailbox.section(|desk| desk.switches()), switches);
        assert_eq!(
            p.take_kind(),
            (SegmenterKind::Landscape, false),
            "posted, held"
        );
        assert_eq!(text.matches("fell back").count(), 1, "{text}");
    }

    /// A fall-back restarts the multiclass count and leaves the landscape
    /// one: the landscape model did not fail.
    #[test]
    fn a_fall_back_keeps_the_landscape_count() {
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Built);
        p.holds = true;
        p.on(2, 100);
        p.take();
        p.finish(Outcome::Failed(FailureKind::Panic));
        p.holds = false;
        p.on(3, 200);
        p.take();
        p.finish(Outcome::Built);
        p.holds = true;
        assert_eq!(p.counts(), [1, 0], "premise");
        p.ready();
        p.on(4, 300);
        p.take();
        assert!(p.slot.take().is_some());
        p.finish(Outcome::Failed(FailureKind::Fatal));
        p.on(5, 400);
        assert_eq!(p.choice.kind(), SegmenterKind::Landscape);
        assert_eq!(p.counts(), [1, 0]);
    }

    /// The off edge clears "wanted" and both counts.
    #[test]
    fn an_off_edge_clears_wanted_and_both_counts() {
        let mut p = Protocol::switched();
        p.on(3, 200);
        p.take();
        p.finish(Outcome::Failed(FailureKind::Panic));
        p.on(4, 300);
        assert_eq!(p.counts(), [0, 1], "premise");
        p.off();
        assert!(!p.flags.wanted());
        assert_eq!(p.counts(), [0, 0]);
        assert_eq!(p.stage.on, SegmenterKind::Landscape);
    }

    /// The preparing state (a multiclass build in flight) cannot be
    /// entered: no step is a multiclass build, also across an off and on.
    #[test]
    fn the_preparing_state_cannot_be_entered() {
        let mut p = Protocol::switched();
        p.on(3, 200);
        let (kind, build) = p.take_kind();
        assert_eq!((kind, build), (SegmenterKind::Multiclass, false));
        p.off();
        p.on(4, 300);
        assert_eq!(p.stage.closed, Closed::Older { preparing: false });
    }

    /// A `Fatal` run of the multiclass model falls back: the choice is the
    /// landscape model, the count restarts, the stage is open (starting,
    /// never cannot run), the matte thread is told to drop everything.
    #[test]
    fn a_fatal_multiclass_failure_falls_back_and_restarts_the_count() {
        let mut p = Protocol::multiclass_built();
        p.stage.failures[1].count = 1;
        p.take();
        p.finish(Outcome::Failed(FailureKind::Fatal));
        assert_eq!(p.on(3, 200), Background::Starting);
        assert_eq!(p.choice.kind(), SegmenterKind::Landscape);
        assert_eq!((p.stage.closed, p.counts()), (Closed::Open, [0, 0]));
        assert_eq!(p.stage.failures[1], Failures::default());
        assert_eq!(p.next(), Some(Next::DropAll));
    }

    /// A `Retry` of the multiclass model keeps it: the next post is of
    /// that kind, run by the segmenter it has.
    #[test]
    fn a_retry_does_not_fall_back() {
        let mut p = Protocol::multiclass_built();
        p.take();
        p.finish(Outcome::Failed(FailureKind::Retry));
        assert_eq!(p.on(3, 200), Background::Starting);
        assert_eq!(p.choice.kind(), SegmenterKind::Multiclass);
        assert_eq!(p.take_kind(), (SegmenterKind::Multiclass, false));
    }

    /// From frame `n` at `millis`, 100 ms apart: the frames until one whose
    /// post is run by a segmenter already held (a post that builds, and a
    /// frame that posts nothing, each count one). The played matte thread
    /// builds and runs at once; the run's own frame is not counted.
    fn frames_without_a_run(p: &mut Protocol, n: u64, millis: u64) -> u32 {
        let mut cost = 0;
        for (n, millis) in (n..n + 20).zip((millis..).step_by(100)) {
            p.on(n, millis);
            let posted = loop {
                match p.next() {
                    Some(Next::Input { .. }) => break true,
                    Some(Next::DropAll) => p.holds = false,
                    Some(_) => {}
                    None => break false,
                }
            };
            if !posted {
                cost += 1;
                continue;
            }
            let step = p.link.mailbox.section(|desk| desk.in_flight()).unwrap();
            if step.build {
                p.finish(Outcome::Built);
                p.holds = true;
                cost += 1;
            } else {
                p.finish(Outcome::Ran);
                return cost;
            }
        }
        panic!("no run in twenty frames");
    }

    /// A failing multiclass model (its first run after the switch fails
    /// `Fatal`) costs what a failing landscape model (a run that panics)
    /// costs, plus the one frame on which the landscape model is built
    /// again: the multiclass segmenter took the landscape one's place.
    /// The harness gives 1 for the landscape failure and 2 for this; the
    /// counted failures (`Panic`, `Restart`: the stage moved back, the
    /// segmenter dropped) cost 2 as well.
    #[test]
    fn a_failing_multiclass_model_costs_a_landscape_failure_plus_one_frame() {
        let mut landscape = Protocol::starting_at(SegmenterKind::Landscape);
        landscape.on(1, 0);
        landscape.take();
        landscape.finish(Outcome::Built);
        landscape.holds = true;
        landscape.on(2, 100);
        landscape.take();
        landscape.finish(Outcome::Failed(FailureKind::Panic));
        landscape.holds = false;
        let today = frames_without_a_run(&mut landscape, 3, 200);
        let mut multiclass = Protocol::multiclass_built();
        multiclass.take();
        multiclass.finish(Outcome::Failed(FailureKind::Fatal));
        let cost = frames_without_a_run(&mut multiclass, 3, 200);
        assert_eq!(cost, today + 1, "landscape: {today}");
        assert_eq!((today, cost), (1, 2), "the figures in this test's doc");
        // The counted failures: the matte thread drops the segmenter and
        // the stage is moved back to landscape.
        for kind in [FailureKind::Panic, FailureKind::Restart] {
            let mut multiclass = Protocol::multiclass_built();
            multiclass.take();
            multiclass.finish(Outcome::Failed(kind));
            multiclass.holds = false;
            let cost = frames_without_a_run(&mut multiclass, 3, 200);
            assert_eq!(multiclass.counts(), [0, 1], "{kind:?}: counted");
            assert_eq!(cost, 2, "{kind:?}: the figure in this test's doc");
        }
    }

    /// "Not ready" (the slot emptied between the switch and the take)
    /// costs at most three frames without a run: the harness gives one
    /// (the frame that moves the stage back posts nothing; the next one is
    /// run by the landscape segmenter, still held, since nothing was taken).
    #[test]
    fn a_not_ready_costs_at_most_three_frames() {
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Built);
        p.holds = true;
        p.ready();
        p.on(2, 100);
        assert_eq!(p.take_kind(), (SegmenterKind::Multiclass, false));
        p.slot.empty();
        p.finish(Outcome::NotReady);
        let cost = frames_without_a_run(&mut p, 3, 200);
        assert!(cost <= 3, "{cost}");
        assert_eq!(cost, 1, "the figure in this test's doc");
    }

    /// A stage closed by a failed landscape build asks for no preparation
    /// from the frame after the one that read the failure, however many
    /// follow: each ask is cleared after its frame, as a worker that
    /// prepares nothing clears it, so the closed stage is what holds the
    /// asks back. (The reading frame itself may ask: the rule runs before
    /// the report is read, as at frame 1.)
    #[test]
    fn a_closed_stage_asks_for_no_preparation() {
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Failed(FailureKind::Build));
        p.on(2, 100);
        assert_eq!(p.stage.closed, Closed::ByRule, "premise");
        p.flags.clear_asked();
        let asks = p.asks();
        for (n, millis) in (3..13).zip((200..).step_by(100)) {
            p.on(n, millis);
            p.flags.clear_asked();
        }
        assert_eq!(p.asks(), asks);
    }

    /// Counted `Retry` failures of the multiclass model are counted in its
    /// count: below the limit the stage stays on that model (the matte
    /// thread keeps its segmenter); at the limit the choice falls back.
    #[test]
    fn multiclass_retry_failures_are_counted_and_fall_back_at_the_limit() {
        let mut p = Protocol::multiclass_built();
        for (round, n, millis) in [(1, 3, 200), (2, 4, 300), (3, 5, 400)] {
            p.take();
            p.finish(Outcome::Failed(FailureKind::Retry));
            p.on(n, millis);
            if round < 3 {
                assert_eq!(p.counts(), [0, round], "{round}");
                assert_eq!(p.choice.kind(), SegmenterKind::Multiclass, "{round}");
                assert_eq!(p.stage.on, SegmenterKind::Multiclass, "{round}");
            }
        }
        assert_eq!(p.choice.kind(), SegmenterKind::Landscape);
        assert_eq!(p.stage.on, SegmenterKind::Landscape);
    }

    /// After the fall-back the landscape model's failures close the stage
    /// as today: a failed build closes it for the run of the effect.
    #[test]
    fn a_landscape_failure_after_the_fall_back_closes_as_today() {
        let mut p = Protocol::fallen_back_by_a_fatal_run();
        p.on(4, 300);
        p.take();
        p.finish(Outcome::Failed(FailureKind::Build));
        assert_eq!(p.on(5, 400), Background::CannotRun);
        assert_eq!(p.stage.closed, Closed::ByRule);
        assert_eq!(p.choice.kind(), SegmenterKind::Landscape);
    }

    /// The fall-back clears the store and moves its count in its section:
    /// a matte run on an input taken before it is refused.
    #[test]
    fn a_put_after_the_fall_back_is_refused() {
        let mut p = Protocol::multiclass_built();
        let count = p.link.store.count();
        let stamp = p.stamp(1, 2, 100);
        assert!(
            matches!(p.next(), Some(Next::Input { .. })),
            "premise: taken"
        );
        let Protocol { stage, link, .. } = &mut p;
        link.mailbox.section(|desk| stage.fall_back(desk, link));
        let mut matte = Matte::new(256, 256).unwrap();
        matte.alpha_mut().fill(200);
        matte.commit(stamp);
        assert!(!p.link.store.put(&matte, count));
        assert_eq!(p.link.store.copy_for(stamp, &mut empty_pair()), None);
    }

    /// The frame that reads the failure falls back in its one section:
    /// the choice was multiclass before it and is landscape after it, and
    /// the drop was asked for in it.
    #[test]
    fn the_choice_falls_back_inside_the_section_that_drops_the_segmenter() {
        let mut p = Protocol::multiclass_built();
        p.take();
        p.finish(Outcome::Failed(FailureKind::Fatal));
        assert_eq!(p.choice.kind(), SegmenterKind::Multiclass);
        let before = p.link.mailbox.sections();
        p.on(3, 200);
        assert_eq!(p.link.mailbox.sections(), before + 1, "one section");
        assert_eq!(p.choice.kind(), SegmenterKind::Landscape);
        assert_eq!(p.next(), Some(Next::DropAll), "asked in that section");
    }

    /// The frame that falls back posts nothing and keeps no picture; the
    /// next frame posts an input filled for the landscape model.
    #[test]
    fn the_fall_back_frame_posts_nothing_and_the_next_post_is_landscape() {
        let mut p = Protocol::fallen_back_by_a_fatal_run();
        assert!(zero(&p.stage.own));
        assert!(p.link.mailbox.waiting_is_empty_and_zero());
        assert_eq!(p.next(), Some(Next::DropAll));
        assert_eq!(p.next(), None, "nothing posted");
        p.on(4, 300);
        assert_eq!(p.take_kind(), (SegmenterKind::Landscape, true));
        let v = f32::from(0x80_u8) / 255.0;
        assert!((p.matte_own[0] - v).abs() < 1e-6, "filled for landscape");
        let length = SegmenterKind::Landscape.input_len();
        assert!(zero(&p.matte_own[length..]));
    }

    /// The landscape build after a fall-back is posted with its own kind,
    /// so it has the one-second bound, not the preparation's.
    #[test]
    fn a_landscape_build_after_a_fall_back_is_under_the_one_second_bound() {
        let mut p = Protocol::fallen_back_by_a_fatal_run();
        p.on(4, 300);
        assert_eq!(p.take_kind(), (SegmenterKind::Landscape, true));
        let (_, state) = p.frames(5, 400, 1299);
        assert_eq!(state, Background::Starting);
        assert_eq!(p.on(20, 1300), Background::NotAnswering);
    }

    /// Three unanswered multiclass runs fall back instead of closing. The
    /// third is still in flight: the stage reads older and not answering
    /// until it returns, then opens, then posts a landscape input that is
    /// built.
    #[test]
    fn three_unanswered_multiclass_runs_fall_back_not_close() {
        let mut p = Protocol::multiclass_built();
        let mut next = 1100;
        for _ in 0..2 {
            let reopened = p.hang(next, Outcome::Ran);
            assert_eq!(p.on(reopened, reopened), Background::Starting);
            p.on(reopened + 100, reopened + 100);
            next = reopened + 1100;
        }
        p.take();
        assert_eq!(
            p.on(next, next),
            Background::Starting,
            "the fall-back frame"
        );
        assert_eq!(p.choice.kind(), SegmenterKind::Landscape);
        assert_ne!(p.stage.closed, Closed::ByRule);
        assert_eq!(p.on(next + 100, next + 100), Background::NotAnswering);
        assert_eq!(p.stage.closed, Closed::Older { preparing: false });
        p.finish(Outcome::Ran);
        p.on(next + 200, next + 200);
        assert_eq!(p.stage.closed, Closed::Open);
        p.on(next + 300, next + 300);
        p.holds = false;
        assert_eq!(p.take_kind(), (SegmenterKind::Landscape, true));
    }

    /// A multiclass failure that arrives after the run has fallen back (here
    /// by a failed preparation, read while a multiclass run was in flight)
    /// counts nothing and never closes the stage.
    #[test]
    fn a_late_multiclass_failure_after_the_fall_back_reopens_and_counts_nothing() {
        for kind in [FailureKind::Build, FailureKind::Fatal, FailureKind::Panic] {
            let mut p = Protocol::multiclass_built();
            p.take();
            p.flags.set_failed();
            p.on(3, 200);
            assert_eq!(p.choice.kind(), SegmenterKind::Landscape, "premise");
            let failures = p.stage.failures;
            p.finish(Outcome::Failed(kind));
            assert_ne!(p.on(4, 300), Background::CannotRun, "{kind:?}");
            assert_eq!(p.stage.failures, failures, "{kind:?}");
            assert_eq!(p.stage.closed, Closed::Open, "{kind:?}");
        }
    }

    /// Each fall-back logs one line, with the kind and nothing else, after
    /// the mailbox's section: by a failed preparation and by a failure; a
    /// later frame logs no second one.
    #[test]
    fn each_fall_back_logs_one_line_with_the_kind() {
        let line = "the background effect fell back to the landscape model for this process";
        let count = |text: &str| text.matches(line).count();
        // By a failed preparation.
        let mut p = Protocol::starting_at(SegmenterKind::Multiclass);
        p.on(1, 0);
        p.flags.set_failed();
        let text = crate::test_log::captured(|| {
            p.on(2, 100);
            p.on(3, 200);
        });
        assert_eq!(count(&text), 1, "{text}");
        assert!(text.contains("kind=\"landscape\""), "{text}");
        // By a failure.
        let mut p = Protocol::multiclass_built();
        p.take();
        p.finish(Outcome::Failed(FailureKind::Fatal));
        let text = crate::test_log::captured(|| {
            p.on(3, 200);
            p.on(4, 300);
        });
        assert_eq!(count(&text), 1, "{text}");
    }

    /// A built segmenter, a success and a `Fatal` written between the last
    /// frame with the effect on and the switch-off edge are not read after
    /// the next switch-on: the stage is open and starting.
    #[test]
    fn a_result_written_before_the_edge_is_not_read_after_it() {
        for outcome in [
            Outcome::Built,
            Outcome::Ran,
            Outcome::Failed(FailureKind::Fatal),
        ] {
            let mut p = Protocol::new();
            p.on(1, 0);
            p.take();
            p.finish(outcome);
            p.off();
            assert_eq!(p.on(2, 100), Background::Starting, "{outcome:?}");
            assert_eq!(p.stage.closed, Closed::Open, "{outcome:?}");
            assert!(!p.stage.ran, "{outcome:?}");
            assert_eq!(p.stage.failures, [Failures::default(); 2], "{outcome:?}");
        }
    }

    /// A build, then a run, each unanswered for the bound: counted once
    /// each, at the bound and not at the frames after it; the late return
    /// adds no count and no good run.
    #[test]
    fn an_unanswered_build_and_an_unanswered_run_each_count_once() {
        let mut p = Protocol::new();
        p.on(1, 0);
        p.take();
        assert_eq!(p.on(2, 999), Background::Starting);
        assert_eq!(p.count(), 0, "under the bound");
        assert_eq!(p.on(3, 1000), Background::NotAnswering);
        assert_eq!(p.count(), 1);
        assert_eq!(p.on(4, 1500), Background::NotAnswering);
        assert_eq!(p.count(), 1, "counted once");
        p.finish(Outcome::Built);
        assert_eq!(p.on(5, 1600), Background::Starting, "reopened");
        // The reopening frame was not filled (the stage was not open when
        // the frame began); the next one posts.
        p.on(6, 1700);
        p.take();
        p.on(7, 2699);
        assert_eq!(p.count(), 1);
        assert_eq!(p.on(8, 2700), Background::NotAnswering);
        assert_eq!(p.count(), 2);
        p.finish(Outcome::Ran);
        assert_eq!(p.on(9, 2800), Background::Starting, "no good run");
        assert_eq!(p.stage.failures[0].good, 0);
        assert_eq!(p.count(), 2);
    }

    #[test]
    fn the_third_unanswered_run_closes_the_stage_for_good_and_drops_the_segmenter() {
        let mut p = Protocol::new();
        let next = closed_by_three_hangs(&mut p);
        assert_eq!(p.stage.reported, Background::CannotRun);
        assert_eq!(p.stage.closed, Closed::ByRule);
        assert_eq!(p.next(), Some(Next::DropAll));
        assert_eq!(p.on(next, next), Background::CannotRun);
    }

    /// Three steps unanswered in turn: the stage is closed by the rule at
    /// the third, whose step is still in flight. Returns the next time.
    fn closed_by_three_hangs(p: &mut Protocol) -> u64 {
        p.on(0, 0);
        let mut next = 1000;
        for _ in 0..2 {
            let reopened = p.hang(next, Outcome::Ran);
            assert_eq!(p.on(reopened, reopened), Background::Starting);
            // The reopening frame was not filled; the next one posts.
            p.on(reopened + 100, reopened + 100);
            next = reopened + 1100;
        }
        p.take();
        assert_eq!(p.on(next, next), Background::CannotRun);
        assert_eq!(p.count(), GIVE_UP_AFTER);
        next + 100
    }

    /// A step taken before the switch-off edge is still in flight after the
    /// switch-on: `Older`, not counted, and the stage reopens when it
    /// returns.
    #[test]
    fn a_step_in_flight_across_a_switch_off_is_not_counted_against_the_new_stage() {
        let mut p = Protocol::new();
        p.on(1, 0);
        p.take();
        p.off();
        p.on(2, 100);
        assert_eq!(p.stage.closed, Closed::Older { preparing: false });
        p.on(3, 3000);
        assert_eq!(p.count(), 0);
        p.finish(Outcome::Ran);
        p.on(4, 3100);
        assert_eq!(p.stage.closed, Closed::Open);
        assert_eq!(p.count(), 0);
        assert!(matches!(p.next(), Some(Next::DropAll)), "the edge's drop");
        p.on(5, 3200);
        assert_eq!(p.take(), p.stamp(1, 5, 3200), "posting again");
    }

    /// While a step from before the edge is in flight the stage reads
    /// starting for the bound after the switch-on, then not answering.
    #[test]
    fn a_step_from_before_the_edge_reads_starting_not_not_answering() {
        let mut p = Protocol::new();
        p.on(1, 0);
        p.take();
        p.off();
        assert_eq!(p.on(2, 100), Background::Starting);
        assert_eq!(p.on(3, 1099), Background::Starting);
        assert_eq!(p.on(4, 1100), Background::NotAnswering);
    }

    /// A build that takes 2.5 s: one count at the bound, one reopen when it
    /// returns, then a fresh post.
    #[test]
    fn a_build_of_two_and_a_half_seconds_is_unanswered_once_and_reopens_once() {
        let mut p = Protocol::new();
        p.on(0, 0);
        p.take();
        let mut reopens = 0;
        let mut was_hung = false;
        for n in 1..=26 {
            if n == 25 {
                p.finish(Outcome::Built);
            }
            p.on(n, n * 100);
            reopens += usize::from(was_hung && !p.hung());
            was_hung = p.hung();
        }
        assert_eq!(p.count(), 1);
        assert_eq!(reopens, 1);
        assert_eq!(p.take(), p.stamp(1, 26, 2600));
    }

    /// No step in flight, no count: a run that finished before a 5 s stall.
    #[test]
    fn a_finished_run_is_not_unanswered_after_a_stall() {
        let mut p = Protocol::new();
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Built);
        p.on(2, 100);
        p.take();
        p.finish(Outcome::Ran);
        assert_eq!(p.on(3, 200), Background::Running);
        // A stall of the matte thread: frames 100 ms apart (no gap moves
        // the anchor), the last input never taken.
        for n in 4..=52 {
            assert_eq!(p.on(n, n * 100), Background::Running, "{n}");
        }
        assert_eq!(p.count(), 0);
    }

    /// The first frame after a sleep longer than the bound does not count
    /// a step taken before it; a frame the bound after the wake does.
    #[test]
    fn a_run_in_flight_across_a_wake_is_not_counted_at_the_first_frame() {
        let mut p = Protocol::new();
        p.on(1, 0);
        p.take();
        p.on(2, 100);
        p.on(3, 10_000);
        assert_eq!(p.count(), 0, "the wake's first frame");
        p.on(4, 10_999);
        assert_eq!(p.count(), 0);
        assert_eq!(p.on(5, 11_000), Background::NotAnswering);
        assert_eq!(p.count(), 1);
    }

    /// A `Restart`'s wait of 30 s has nothing in flight: no count beyond the
    /// failure's own.
    #[test]
    fn a_restart_wait_longer_than_the_bound_is_not_unanswered() {
        let mut p = Protocol::new();
        p.timeout = Duration::from_secs(30);
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Failed(FailureKind::Restart));
        assert_eq!(p.on(2, 100), Background::WaitingToRetry);
        assert_eq!(p.count(), 1);
        // Frames 100 ms apart, so no gap moves the anchor.
        for n in 3..300 {
            assert_eq!(p.on(n, n * 100), Background::WaitingToRetry, "{n}");
        }
        assert_eq!(p.count(), 1);
        assert_eq!(p.on(300, 30_000), Background::Starting);
        assert_eq!(p.take(), p.stamp(1, 300, 30_000));
    }

    /// A hung step that returns `Retry` reopens without a second count; one
    /// that returns `Fatal` closes the stage for good.
    #[test]
    fn a_retry_read_on_a_hung_stage_does_not_close_it_for_good_and_a_fatal_does() {
        let mut p = Protocol::new();
        p.on(0, 0);
        let reopened = p.hang(1000, Outcome::Failed(FailureKind::Retry));
        assert_eq!(p.on(reopened, reopened), Background::Starting);
        assert_eq!((p.stage.closed, p.count()), (Closed::Open, 1));

        let mut p = Protocol::new();
        p.on(0, 0);
        let reopened = p.hang(1000, Outcome::Failed(FailureKind::Fatal));
        assert_eq!(p.on(reopened, reopened), Background::CannotRun);
        assert_eq!(p.stage.closed, Closed::ByRule);
    }

    #[test]
    fn a_late_return_on_a_stage_closed_by_the_rule_counts_nothing_and_adds_no_good_run() {
        for outcome in [
            Outcome::Ran,
            Outcome::Built,
            Outcome::Failed(FailureKind::Retry),
        ] {
            let mut p = Protocol::new();
            let next = closed_by_three_hangs(&mut p);
            let before = p.stage.failures;
            p.finish(outcome);
            assert_eq!(p.on(next, next), Background::CannotRun, "{outcome:?}");
            assert_eq!(p.stage.failures, before, "{outcome:?}");
            assert!(!p.stage.ran, "{outcome:?}");
        }
    }

    /// A run's `WaitForDevice` is a `Retry`: counted, no wait, the
    /// segmenter kept, the next input posted.
    #[test]
    fn wait_for_device_from_a_run_is_treated_as_retry() {
        assert_eq!(failure_of(Recovery::WaitForDevice), FailureKind::Retry);
        assert_eq!(failure_of(Recovery::WaitForUser), FailureKind::Retry);
        let mut p = Protocol::new();
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Built);
        p.on(2, 100);
        p.take();
        p.finish(Outcome::Failed(failure_of(Recovery::WaitForDevice)));
        assert_ne!(p.on(3, 200), Background::WaitingToRetry);
        assert_eq!(p.count(), 1);
        // The segmenter is kept: no drop comes before the next input.
        let next = p.next();
        let expected = p.stamp(1, 3, 200);
        assert!(
            matches!(next, Some(Next::Input { stamp, .. }) if stamp == expected),
            "{next:?}"
        );
    }

    /// Closed by the rule, or waiting after a `Restart`, the stage fills no
    /// input: its own box and the waiting box stay zero.
    #[test]
    fn a_closed_stage_fills_no_input() {
        for kind in [FailureKind::Fatal, FailureKind::Restart] {
            let mut p = Protocol::new();
            p.on(1, 0);
            p.take();
            p.finish(Outcome::Failed(kind));
            for n in 2..6 {
                p.on(n, n * 10);
                assert!(zero(&p.stage.own), "{kind:?} {n}");
                assert!(p.link.mailbox.waiting_is_empty_and_zero(), "{kind:?} {n}");
            }
        }
    }

    /// With the effect on, a frame's one section; at the edge one more;
    /// with the effect off after it, none at all, and the store's lock is
    /// not asked for either.
    #[test]
    fn the_effect_off_takes_no_lock_after_the_edge() {
        let mut bench = Bench::new();
        bench.settings.render.background = BackgroundEffect::Blur;
        let mailbox = &bench.context.shared.background.mailbox;
        let before = mailbox.sections();
        bench.deliver(0);
        bench.deliver(33);
        let on = bench.context.shared.background.mailbox.sections();
        assert_eq!(on - before, 2, "one section a frame");
        bench.settings.render.background = BackgroundEffect::None;
        bench.deliver(66);
        let link = &bench.context.shared.background;
        let (edge, store_locks) = (link.mailbox.sections(), link.store.locks());
        assert_eq!(edge - on, 1, "the edge");
        for k in 0..10 {
            bench.deliver(100 + 33 * k);
        }
        bench.error(StageError::capture(CaptureErrorKind::Timeout));
        let link = &bench.context.shared.background;
        assert_eq!(link.mailbox.sections(), edge);
        assert_eq!(link.store.locks(), store_locks, "the store's lock");
    }

    /// The switch-off edge waits for no frame: a pass with a capture error
    /// takes it, in one section, leaving no picture in either box.
    #[test]
    fn the_switch_off_is_taken_on_a_capture_error_pass() {
        let mut bench = Bench::new();
        bench.settings.render.background = BackgroundEffect::Blur;
        bench.deliver(0);
        let link = &bench.context.shared.background;
        assert!(!link.mailbox.waiting_is_empty_and_zero(), "premise: posted");
        let before = link.mailbox.sections();
        bench.settings.render.background = BackgroundEffect::None;
        bench.error(StageError::capture(CaptureErrorKind::Timeout));
        let link = &bench.context.shared.background;
        assert_eq!(link.mailbox.sections() - before, 1, "the edge's section");
        assert!(zero(&bench.stages.segment.own));
        assert!(link.mailbox.waiting_is_empty_and_zero());
        assert_eq!(bench.stages.segment.reported, Background::Off);
    }

    /// A new capture generation with the effect off since the loop's start
    /// takes no lock either.
    #[test]
    fn a_new_generation_with_the_effect_off_since_the_start_takes_no_lock() {
        let mut bench = Bench::new();
        bench.deliver(0);
        // Another capture of the same size: its frames are of a new
        // generation.
        let capture = FakeCapture::new();
        let size = bench.context.size;
        let (mut camera, mut receivers) = open_fake(&capture, size, NonZeroU8::MIN).unwrap();
        camera.deliver(
            &bench.picture.picture(),
            CaptureTime::from_duration(Duration::from_millis(33)),
        );
        let next = receivers[0].next_frame(Duration::from_secs(1));
        assert!(next.is_ok(), "{:?}", next.as_ref().err());
        bench.plan_next(&next);
        drop(next);
        bench.deliver(66);
        assert_eq!(bench.context.shared.background.mailbox.sections(), 0);
    }

    /// A new generation discards the old device's waiting input and clears
    /// the store, whether the stage is open or closed; a closed stage stays
    /// closed.
    #[test]
    fn a_new_generation_does_not_run_the_old_devices_picture() {
        for close in [false, true] {
            let mut p = Protocol::new();
            p.on(1, 0);
            p.take();
            p.finish(Outcome::Built);
            p.on(2, 33);
            if close {
                p.link.mailbox.end();
            }
            p.on(3, 66);
            assert!(
                close || !p.link.mailbox.waiting_is_empty_and_zero(),
                "premise"
            );
            assert!(
                p.link
                    .store
                    .put(&matte_for(p.stamp(1, 3, 66)), p.link.store.count())
            );
            let new = p.stamp(2, 1, 100);
            p.stage.generation_seen(&p.link, new, WAIT);
            assert!(p.link.mailbox.waiting_is_empty_and_zero(), "{close}");
            let mut out = empty_pair();
            assert!(
                p.link.store.copy_for(p.stamp(1, 3, 66), &mut out).is_none(),
                "{close}"
            );
            let expected = if close {
                Background::CannotRun
            } else {
                Background::Starting
            };
            assert_eq!(p.stage.reported, expected);
        }
    }

    fn empty_matte() -> Matte {
        Matte::new(garim_vision::SEGMENT_WIDTH, garim_vision::SEGMENT_HEIGHT).unwrap()
    }

    /// The output's copy: one empty matte of each size.
    fn empty_pair() -> [Matte; 2] {
        crate::pipeline::matte::mattes().unwrap()
    }

    fn matte_for(stamp: FrameStamp) -> Matte {
        let mut matte = empty_matte();
        matte.alpha_mut().fill(200);
        matte.commit(stamp);
        matte
    }

    /// The new generation's first frame, refused for its size, still
    /// discards, clears the store and tells the matte thread to forget; the
    /// old device's step in flight is measured from it, not from its own
    /// capture time; the status reads starting.
    #[test]
    fn a_new_generation_of_another_size_clears_the_store_and_forgets() {
        let mut p = Protocol::new();
        p.on(1, 0);
        p.take();
        assert_eq!(p.on(2, 500), Background::Starting);
        p.on(3, 550);
        assert!(!zero(&p.stage.own), "premise: frame 2's untaken picture");
        assert!(
            p.link
                .store
                .put(&matte_for(p.stamp(1, 2, 500)), p.link.store.count())
        );
        let refused = picture_of(32, 18)
            .frame(fixed_generation(2), 1, at(600))
            .stamp();
        p.stage.generation_seen(&p.link, refused, WAIT);
        assert_eq!(p.stage.reported, Background::Starting);
        assert!(p.link.mailbox.waiting_is_empty_and_zero());
        assert!(zero(&p.stage.own));
        let mut out = empty_pair();
        assert_eq!(p.link.store.copy_for(p.stamp(1, 2, 500), &mut out), None);
        assert_eq!(p.on_in(2, 2, 1500), Background::Starting, "900 ms after");
        assert_eq!(p.count(), 0);
        assert_eq!(p.next(), Some(Next::Forget));
    }

    #[test]
    fn the_store_is_cleared_when_the_effect_is_switched_off() {
        let mut p = Protocol::new();
        p.on(1, 0);
        assert!(p.stage.was_on);
        let n = p.stamp(1, 1, 0);
        assert!(p.link.store.put(&matte_for(n), p.link.store.count()));
        let mut out = empty_pair();
        assert_eq!(
            p.link.store.copy_for(n, &mut out),
            Some(0),
            "premise: stored"
        );
        p.off();
        assert_eq!(p.link.store.copy_for(n, &mut out), None);
        assert_eq!(out[0].stamp(), None);
        assert!(out[0].alpha().iter().all(|&a| a == 0));
    }

    /// A frame that is both a new capture generation and the switch-off
    /// edge, taken as `Stages::plan` takes it (the generation first, then
    /// the edge): the matte thread is told to drop everything once, and the
    /// generation's `forget` goes with that drop; the store keeps nothing
    /// and no box holds a picture.
    #[test]
    fn a_new_generation_on_the_switch_off_frame_drops_all_and_forgets_nothing_more() {
        let mut p = Protocol::new();
        p.on(1, 0);
        p.on(2, 33);
        assert!(!zero(&p.stage.own), "premise: the older picture came back");
        assert!(!p.link.mailbox.waiting_is_empty_and_zero(), "premise");
        let old = p.stamp(1, 2, 33);
        assert!(p.link.store.put(&matte_for(old), p.link.store.count()));
        p.stage.generation_seen(&p.link, p.stamp(2, 1, 66), WAIT);
        p.off();
        assert_eq!(p.next(), Some(Next::DropAll));
        assert_eq!(p.next(), None, "no forget after the drop");
        let mut out = empty_pair();
        assert_eq!(p.link.store.copy_for(old, &mut out), None);
        assert!(zero(&p.stage.own) && zero(&p.matte_own));
        assert!(p.link.mailbox.waiting_is_empty_and_zero());
        assert_eq!(p.stage.reported, Background::Off);
    }

    /// The box a newer post handed back holds a picture the matte thread
    /// never took; the edge zeroes it.
    #[test]
    fn the_edge_zeroes_an_own_box_that_holds_an_untaken_older_picture() {
        let mut p = Protocol::new();
        p.on(1, 0);
        p.on(2, 33);
        assert!(!zero(&p.stage.own), "premise: the older picture came back");
        p.off();
        assert!(zero(&p.stage.own));
        assert!(p.link.mailbox.waiting_is_empty_and_zero());
    }

    #[test]
    fn a_stage_closed_for_an_hour_keeps_no_picture_in_any_box() {
        let mut p = Protocol::new();
        p.on(1, 0);
        p.take();
        p.finish(Outcome::Failed(FailureKind::Fatal));
        for minute in 1..=60 {
            assert_eq!(p.on(minute, minute * 60_000), Background::CannotRun);
            assert!(zero(&p.stage.own) && zero(&p.matte_own));
            assert!(p.link.mailbox.waiting_is_empty_and_zero());
        }
    }

    #[test]
    fn a_dead_matte_thread_closes_the_stage_and_keeps_no_picture() {
        let mut p = Protocol::new();
        p.on(1, 0);
        p.link.mailbox.end();
        assert_eq!(p.on(2, 33), Background::CannotRun);
        assert!(p.link.mailbox.waiting_is_empty_and_zero());
        assert!(zero(&p.stage.own));
        assert_eq!(p.next(), Some(Next::DropAll));
        assert_eq!(p.next(), None, "nothing posted");
    }

    #[test]
    fn a_poisoned_mailbox_closes_the_stage() {
        let mut p = Protocol::new();
        p.on(1, 0);
        p.link.mailbox.poison();
        assert_eq!(p.on(2, 33), Background::CannotRun);
        assert_eq!(p.stage.closed, Closed::ByRule);
        assert!(zero(&p.stage.own));
    }
}
