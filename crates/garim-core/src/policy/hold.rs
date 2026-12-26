// SPDX-License-Identifier: GPL-3.0-or-later
//! The health-mask style's hold (ADR-0004, amendment of 2026-12-05): which
//! faces wear the two masks, which are blurred, and when the policy asks for
//! the standing picture instead of the live frame.
//!
//! A frame under the style is planned in two phases joined by a token that
//! borrows the policy: [`CoverPolicy::observe`] brings the records up to the
//! frame and names the tracks to run landmarks on (one per mask slot);
//! [`Observed::plan`] takes the landmark side's answer and plans the frame.
//! The targets depend on this frame's record step, and the plan on the
//! answer, so neither can be done in one call; the token makes the second
//! phase plan from exactly the input the first recorded.
//!
//! Invariants:
//! - Under the style every region of a `Covered` or `Holding` plan is drawn
//!   `Mask(slot)` or `Blur`; blur regions come first, masks last, so a mask
//!   is never blurred over by a held region beside it.
//! - A plan that asks to stand is still the complete live plan for its
//!   frame: a cover that sends no kept frame draws it.
//! - No stand is asked more than its bound after the last live plan (11 s
//!   with one face shown masked or trusted, 1 s with more), nor before the
//!   first live plan after a Neutral cause.
//! - Every Neutral cause (an error from either model, a frame phase one
//!   finds neutral, a plan left with no region, a token dropped without a
//!   plan) and every `update`, `reset`, `capture_silence` and new generation
//!   forgets the hold's state: the frame-level `Hold` and every record's
//!   `MaskState`. With the style off nothing here runs and `update` plans as
//!   before.
//! - Every frame observed with covering off that is not neutral sets the
//!   hold to its fresh state: no face shown masked, no slot, no stand, no
//!   landmark target.
//! - The state is per-record slots, times and one bit; no landmark, no
//!   geometry beyond the boxes the policy already keeps, and nothing logs.

use std::cmp::Reverse;
use std::time::Duration;

use crate::cover::{CoverPlan, CoverRegion, RegionDraw, Slot, StandRequest};
use crate::error::StageError;
use crate::frame::{CaptureTime, FrameStamp};
use crate::policy::light::LightSample;
use crate::pose::FacePose;
use crate::signal::{
    Covering, MASK_OFF_DWELL, MINIMUM_STAND, PolicyConfig, PolicyOutput, STAND_ALONE,
    STAND_WITH_OTHERS,
};
use crate::track::{FaceTrack, Observation, TrackId};

use super::{
    Class, CoverPolicy, Face, PolicyInput, RECORDS, cover_region_for, neutral, not_covering, push,
};

/// The landmark side's results for one frame: `targets[i]` is the track run
/// for slot `i` (as [`Observed::targets`] listed it) and what a mask placed
/// from its landmarks came to. An entry at another index than the one its
/// track was listed at, for a track not listed, or for a track given at both
/// indices does not count; a listed track with no entry is a mask that did
/// not fit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MaskReadiness {
    /// The result per slot, index 0 for [`Slot::First`].
    pub targets: [Option<LandmarkTarget>; 2],
}

/// One landmark run's result.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LandmarkTarget {
    /// The track the run was made on.
    pub track: TrackId,
    /// A mask placed from this frame's landmarks passed its checks: enough
    /// to keep a mask on a face shown masked and never refused since.
    pub ready: bool,
    /// The stricter fact a mask needs to start: on a face first seen, or
    /// refused once. Read only together with `ready` (`ready_to_start`
    /// alone is not a start). A check with no stricter form sets it equal
    /// to `ready`.
    pub ready_to_start: bool,
}

/// A record's state under the style, kept in `CoverPolicy::masks` at the
/// record's index. It is cleared whenever a record is created or freed, so
/// it dies with its record and is never inherited by another.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct MaskState {
    /// The mask slot the record holds.
    pub(super) slot: Option<Slot>,
    pub(super) shown: Shown,
    /// When the record was last a landmark target, for the rotation of the
    /// candidates for a free slot.
    pub(super) last_tried: Option<CaptureTime>,
    /// The record held a slot, was a landmark target, and was not trusted:
    /// it needs `ready_to_start` to be trusted again.
    pub(super) refused: bool,
}

/// Whether a record was shown masked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Shown {
    No,
    /// Masked in every live plan since this capture time.
    Since(CaptureTime),
    /// Shown masked, then planned without its mask in a live plan: no slot
    /// and no landmark run before this time.
    DwellUntil(CaptureTime),
}

impl Shown {
    /// Whether the record is in its mask-off dwell at `now`; a dwell that has
    /// ended reads as `No`.
    fn dwelling(self, now: CaptureTime) -> bool {
        matches!(self, Shown::DwellUntil(end) if now < end)
    }

    fn since(self) -> Option<CaptureTime> {
        match self {
            Shown::Since(since) => Some(since),
            Shown::No | Shown::DwellUntil(_) => None,
        }
    }
}

impl MaskState {
    pub(super) const NONE: MaskState = MaskState {
        slot: None,
        shown: Shown::No,
        last_tried: None,
        refused: false,
    };
}

/// The style's frame-level state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Hold {
    /// The capture time of the last live plan (`Covered` or `Holding`
    /// without a stand request) since the hold began.
    pub(super) last_live: Option<CaptureTime>,
    /// The stand running, if the last plan asked to stand.
    pub(super) stand: Option<StandRun>,
    /// A live plan of this hold has had a trusted face: the hold's first
    /// mask was placed. From the next plan on, a plan made with the
    /// landmark model's answers is marked so (ADR-0004's amendment of
    /// 2026-12-21: no blur box after the hold's first mask). Goes with the
    /// hold, so every Neutral cause, `update`, `reset`, `capture_silence`,
    /// covering off and a new generation clear it.
    pub(super) first_mask_shown: bool,
}

impl Hold {
    const FRESH: Hold = Hold {
        last_live: None,
        stand: None,
        first_mask_shown: false,
    };
}

/// A run of plans that ask to stand.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct StandRun {
    /// The run asks to stand at least until this time (within its bound).
    pub(super) minimum_until: CaptureTime,
    /// The last request's `not_before`.
    pub(super) not_before: CaptureTime,
}

/// `now` plus `by`, the largest time when that overflows.
fn later(now: CaptureTime, by: Duration) -> CaptureTime {
    let sum = now.as_duration().checked_add(by);
    CaptureTime::from_duration(sum.unwrap_or(Duration::MAX))
}

/// The element of a per-slot pair that belongs to `slot`.
fn at_slot<T: Copy>([first, second]: [T; 2], slot: Slot) -> T {
    match slot {
        Slot::First => first,
        Slot::Second => second,
    }
}

/// Whether a record keeps its mask on `ready` alone: shown masked and not
/// refused since.
fn keeps_on_ready(mask: &MaskState) -> bool {
    mask.shown.since().is_some() && !mask.refused
}

/// Both facts: what a mask needs to start.
fn starts(entry: LandmarkTarget) -> bool {
    entry.ready && entry.ready_to_start
}

/// The entries of `readiness` that count: each at the index of the slot
/// its track was listed for, and none for a track given at both indices.
fn matched(listed: [Option<TrackId>; 2], readiness: MaskReadiness) -> [Option<LandmarkTarget>; 2] {
    let [first, second] = readiness.targets;
    let twice = matches!((first, second), (Some(a), Some(b)) if a.track == b.track);
    let keep = |entry: Option<LandmarkTarget>, listed: Option<TrackId>| {
        entry.filter(|entry| !twice && Some(entry.track) == listed)
    };
    let [first_listed, second_listed] = listed;
    [keep(first, first_listed), keep(second, second_listed)]
}

/// Begins `plan` as `Neutral` unless it is a covering plan whose every
/// region has a draw choice of the style: an empty plan (every region
/// outside the frame, R10) or a region left `AsStyle` cannot be drawn under
/// the style, so the frame is neutral. Returns the policy the plan carries.
pub(super) fn checked_live(
    plan: &mut CoverPlan,
    stamp: FrameStamp,
    output: PolicyOutput,
) -> PolicyOutput {
    let drawn = |r: &CoverRegion| r.draw() != RegionDraw::AsStyle;
    if plan.regions().is_empty() || !plan.regions().iter().all(drawn) {
        return neutral(stamp, plan);
    }
    output
}

/// A frame whose records are updated and whose plan is not yet made.
///
/// While it lives the policy is borrowed: `update`, a second `observe`,
/// `reset` and `capture_silence` do not compile until it is planned or
/// dropped.
///
/// ```compile_fail,E0499
/// use garim_core::{CaptureGeneration, CaptureTime, CoverPlan, CoverPolicy, FrameBuffer};
/// use garim_core::{FrameSize, PersonSignal, PixelFormat, PolicyConfig, PolicyInput};
/// let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let time = CaptureTime::from_duration(std::time::Duration::ZERO);
/// let stamp = buffer.frame(CaptureGeneration::next(), 0, time).stamp();
/// let person = PersonSignal::Unknown;
/// let (face_lost, margin) = (Default::default(), Default::default());
/// let (covering, unreported_low) = (garim_core::Covering::On, false);
/// let input = PolicyInput { stamp, inference: Ok(&[]), person, face_lost, margin, covering, unreported_low };
/// let config = PolicyConfig::default();
/// let (mut policy, mut plan, mut other) = (CoverPolicy::new(), CoverPlan::new(), CoverPlan::new());
/// let token = policy.observe(&input, &config, &mut plan);
/// policy.update(&input, &config, &mut other);
/// drop(token);
/// ```
///
/// ```
/// use garim_core::{CaptureGeneration, CaptureTime, CoverPlan, CoverPolicy, FrameBuffer};
/// use garim_core::{FrameSize, PersonSignal, PixelFormat, PolicyConfig, PolicyInput};
/// let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let time = CaptureTime::from_duration(std::time::Duration::ZERO);
/// let stamp = buffer.frame(CaptureGeneration::next(), 0, time).stamp();
/// let person = PersonSignal::Unknown;
/// let (face_lost, margin) = (Default::default(), Default::default());
/// let (covering, unreported_low) = (garim_core::Covering::On, false);
/// let input = PolicyInput { stamp, inference: Ok(&[]), person, face_lost, margin, covering, unreported_low };
/// let config = PolicyConfig::default();
/// let (mut policy, mut plan, mut other) = (CoverPolicy::new(), CoverPlan::new(), CoverPlan::new());
/// let token = policy.observe(&input, &config, &mut plan);
/// drop(token);
/// policy.update(&input, &config, &mut other);
/// ```
///
/// ```compile_fail,E0499
/// use garim_core::{CaptureGeneration, CaptureTime, CoverPlan, CoverPolicy, FrameBuffer};
/// use garim_core::{FrameSize, PersonSignal, PixelFormat, PolicyConfig, PolicyInput};
/// let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let time = CaptureTime::from_duration(std::time::Duration::ZERO);
/// let stamp = buffer.frame(CaptureGeneration::next(), 0, time).stamp();
/// let person = PersonSignal::Unknown;
/// let (face_lost, margin) = (Default::default(), Default::default());
/// let (covering, unreported_low) = (garim_core::Covering::On, false);
/// let input = PolicyInput { stamp, inference: Ok(&[]), person, face_lost, margin, covering, unreported_low };
/// let config = PolicyConfig::default();
/// let (mut policy, mut plan, mut other) = (CoverPolicy::new(), CoverPlan::new(), CoverPlan::new());
/// let token = policy.observe(&input, &config, &mut plan);
/// let second = policy.observe(&input, &config, &mut other);
/// drop(token);
/// drop(second);
/// ```
///
/// ```
/// use garim_core::{CaptureGeneration, CaptureTime, CoverPlan, CoverPolicy, FrameBuffer};
/// use garim_core::{FrameSize, PersonSignal, PixelFormat, PolicyConfig, PolicyInput};
/// let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let time = CaptureTime::from_duration(std::time::Duration::ZERO);
/// let stamp = buffer.frame(CaptureGeneration::next(), 0, time).stamp();
/// let person = PersonSignal::Unknown;
/// let (face_lost, margin) = (Default::default(), Default::default());
/// let (covering, unreported_low) = (garim_core::Covering::On, false);
/// let input = PolicyInput { stamp, inference: Ok(&[]), person, face_lost, margin, covering, unreported_low };
/// let config = PolicyConfig::default();
/// let (mut policy, mut plan, mut other) = (CoverPolicy::new(), CoverPlan::new(), CoverPlan::new());
/// let token = policy.observe(&input, &config, &mut plan);
/// drop(token);
/// let second = policy.observe(&input, &config, &mut other);
/// drop(second);
/// ```
#[must_use = "a frame that is observed must be planned; dropping this plans the neutral frame and resets the hold"]
pub struct Observed<'p, 'a> {
    policy: &'p mut CoverPolicy,
    plan: &'p mut CoverPlan,
    input: &'a PolicyInput<'a>,
    config: &'a PolicyConfig,
    targets: [Option<TrackId>; 2],
    /// Phase one found the frame neutral.
    neutral: bool,
    /// Set as the last step of `plan`, so that a panic inside it still ends
    /// in `Drop`'s neutral plan and reset.
    planned: bool,
}

impl CoverPolicy {
    /// The health-mask style, phase one: everything [`CoverPolicy::update`]
    /// does before it decides (the guards, the record step, the neutral
    /// window), then the landmark targets for this frame's records. It
    /// begins `plan` as `Neutral` for this frame at once, so that a token
    /// dropped without [`Observed::plan`] leaves the neutral frame in the
    /// buffer and never an earlier frame's plan. The token borrows the
    /// policy, the plan, the input and the configuration until the frame is
    /// planned or dropped.
    ///
    /// Never fails: a frame `update` would make `Neutral` before deciding
    /// (an inference error, time going back, a refused frame, the neutral
    /// window) gives a token with no target, whose plan is `Neutral`.
    ///
    /// With [`Covering::Off`] a frame that is not neutral by those rules
    /// lists no target and sets the hold to its fresh state (every face not
    /// shown masked, no slot, no stand); its plan is `NotCovering` unless
    /// phase two finds it `Neutral` (the start-up wait). Never panics and,
    /// with a plan of [`CoverPolicy::MAX_REGIONS`] capacity, never
    /// allocates.
    #[must_use = "a frame that is observed must be planned; dropping this plans the neutral frame and resets the hold"]
    pub fn observe<'p, 'a>(
        &'p mut self,
        input: &'a PolicyInput<'a>,
        config: &'a PolicyConfig,
        plan: &'p mut CoverPlan,
    ) -> Observed<'p, 'a> {
        plan.begin(input.stamp, PolicyOutput::Neutral);
        let (now, grace) = (input.stamp.time(), config.grace_period());
        let neutral = !self.take_in(input, grace);
        self.hold.get_or_insert(Hold::FRESH);
        let targets = if neutral {
            [None; 2]
        } else if input.covering == Covering::Off {
            // Every frame planned with covering off tells the hold that no
            // face is shown masked (never the dwell a refused face gets),
            // frees the slots, drops any stand and asks for no landmarks,
            // so nothing can later stand on a mask that was never shown.
            self.masks = [MaskState::NONE; RECORDS];
            self.hold = Some(Hold::FRESH);
            [None; 2]
        } else {
            self.forget_remembered_masks(now, grace);
            self.choose_targets(now, grace)
        };
        Observed {
            policy: self,
            plan,
            input,
            config,
            targets,
            neutral,
            planned: false,
        }
    }

    /// `update`'s rows before it decides: the guards, the record step and
    /// the neutral window. Returns `false` when the frame is `Neutral`.
    fn take_in(&mut self, input: &PolicyInput<'_>, grace: Duration) -> bool {
        let Some(tracks) = self.guard(input, grace) else {
            return false;
        };
        if !self.record(tracks, input, grace) {
            self.open_neutral_window(input.stamp.time(), grace);
            return false;
        }
        !self.in_neutral_window(input.stamp.time())
    }

    /// Forgets the hold: every record's mask state and the frame-level
    /// state. The next observed frame starts a fresh hold.
    pub(super) fn drop_hold(&mut self) {
        self.hold = None;
        self.masks = [MaskState::NONE; RECORDS];
    }

    /// Begins `plan` as `Neutral` for `stamp` and forgets the hold.
    fn neutral_masked(&mut self, stamp: FrameStamp, plan: &mut CoverPlan) -> PolicyOutput {
        self.drop_hold();
        neutral(stamp, plan)
    }

    /// A record lost past the grace period is no longer shown masked and
    /// frees its slot: "the same face" holds only across a brief loss.
    fn forget_remembered_masks(&mut self, now: CaptureTime, grace: Duration) {
        for (face, mask) in self.records_mut() {
            if face.class(now, grace) == Class::Remembered {
                mask.shown = Shown::No;
                mask.slot = None;
            }
        }
    }

    /// The records with their mask states and indices.
    fn records(&self) -> impl Iterator<Item = (usize, &Face, &MaskState)> {
        let records = self.faces.iter().zip(&self.masks).enumerate();
        records.filter_map(|(at, (face, mask))| face.as_ref().map(|face| (at, face, mask)))
    }

    /// The records with their mask states, the states writable.
    fn records_mut(&mut self) -> impl Iterator<Item = (&Face, &mut MaskState)> {
        let records = self.faces.iter().zip(&mut self.masks);
        records.filter_map(|(face, mask)| face.as_ref().map(|face| (face, mask)))
    }

    /// The track to run landmarks on for each slot, chosen from the records
    /// after this frame's record step, each chosen record stamped as tried.
    fn choose_targets(&mut self, now: CaptureTime, grace: Duration) -> [Option<TrackId>; 2] {
        let first = self.target_for(Slot::First, None, now, grace);
        let second = self.target_for(Slot::Second, first, now, grace);
        let mut listed = [None; 2];
        for (at, out) in [first, second].into_iter().zip(listed.iter_mut()) {
            let Some(at) = at else { continue };
            if let (Some(Some(face)), Some(mask)) = (self.faces.get(at), self.masks.get_mut(at)) {
                mask.last_tried = Some(now);
                *out = face.track;
            }
        }
        listed
    }

    /// The record to run for `slot`: its holder if detected (nobody if it
    /// is held: the slot is kept for it), else the candidate.
    fn target_for(
        &self,
        slot: Slot,
        taken: Option<usize>,
        now: CaptureTime,
        grace: Duration,
    ) -> Option<usize> {
        let mut records = self.records();
        let holder = records.find(|(_, _, mask)| mask.slot == Some(slot));
        match holder {
            Some((at, face, _)) => (face.class(now, grace) == Class::Detected).then_some(at),
            None => self.candidate(taken, now, grace),
        }
    }

    /// Among detected, confirmed records with no slot and not in a dwell,
    /// other than `taken`: the one tried least recently (never tried
    /// first), then the larger box, then the lower record index. The
    /// rotation lets every such face be tried in turn, so larger faces
    /// whose masks never fit cannot keep a smaller one from its mask.
    fn candidate(&self, taken: Option<usize>, now: CaptureTime, grace: Duration) -> Option<usize> {
        self.records()
            .filter(|(at, face, mask)| {
                Some(*at) != taken
                    && face.track.is_some()
                    && face.confirmed
                    && mask.slot.is_none()
                    && !mask.shown.dwelling(now)
                    && face.class(now, grace) == Class::Detected
            })
            .min_by_key(|(at, face, mask)| {
                let area = u64::from(face.last_box.width) * u64::from(face.last_box.height);
                (mask.last_tried, Reverse(area), *at)
            })
            .map(|(at, _, _)| at)
    }
}

impl Observed<'_, '_> {
    /// The track to run landmarks on for each slot (index 0 for
    /// [`Slot::First`]): the slot's holder while it is detected, else the
    /// candidate the policy chose for the free slot; `None` for a slot with
    /// nobody to run, and for both when the frame is neutral or covering is
    /// off. Every listed
    /// target must be answered: a holder left unanswered counts as refused.
    pub fn targets(&self) -> [Option<TrackId>; 2] {
        self.targets
    }

    /// Feeds the scene light this frame's samples, by slot (index 0 for
    /// [`Slot::First`]): one per face given landmarks, `None` for a slot
    /// with no sample. Call it before [`Observed::plan_with_poses`] so the
    /// frame's plan carries the value it leads to. A sample that is not
    /// finite or whose face is turned past 35 degrees contributes nothing;
    /// a frame of a new capture generation clears the value first; a frame
    /// whose capture time is not after the last contributing one's changes
    /// nothing. Never fails, allocates nothing, logs nothing.
    pub fn feed_light(&mut self, samples: [Option<LightSample>; 2]) {
        self.policy.light.feed(self.input.stamp, samples);
    }

    /// Phase two with no pose: [`Observed::plan_with_poses`] with
    /// `[None; 2]`, so every `Mask` region is planned without a pose. The
    /// plan is made with the landmark model's answers, `Ok` with no entry
    /// included, and a `Covered` or `Holding` one is marked so
    /// ([`crate::CoverInput::masks_from_model`]) once the hold has placed
    /// its first mask in an earlier live plan (never the plan that places
    /// it): a cover of the style may then leave its `Blur` regions and its
    /// masks without a pose as the frame is; before that it blurs them.
    /// While the landmark model is not available the caller plans with
    /// [`Observed::plan_without_model`] instead.
    pub fn plan(self, landmarks: Result<MaskReadiness, StageError>) -> PolicyOutput {
        self.finish(landmarks, [None; 2], true)
    }

    /// Phase two while the landmark model is not available (its build
    /// failed, its back-off runs, or its stage was closed): the plan
    /// [`Observed::plan`] makes from an answer with no entry, the same
    /// policy, regions, stand request and hold state, but never marked as
    /// made with the model's answers, so a cover of the style blurs every
    /// face region as its region's blur. Consumes the token. Never panics;
    /// allocates nothing with a plan of [`CoverPolicy::MAX_REGIONS`]
    /// capacity.
    pub fn plan_without_model(self) -> PolicyOutput {
        let no_answer = MaskReadiness { targets: [None; 2] };
        self.finish(Ok(no_answer), [None; 2], false)
    }

    /// Phase two: plans this frame from the landmark results and returns
    /// its policy, which equals the plan's. `poses` holds, by slot (index 0
    /// for [`Slot::First`]), the pose fitted to that slot's landmarks; a
    /// pose is stored in the plan only beside that slot's `Mask` region
    /// when the region was pushed (a face trusted in the slot, its region
    /// not wholly outside the frame), and is read back only through
    /// [`crate::CoverInput::mask_pose`]. A pose for a slot whose face is
    /// not trusted, or with no `Mask` region, is dropped. With `Err` (a landmark run
    /// failed or timed out), or when phase one found the frame neutral, the
    /// plan is `Neutral` and the hold is forgotten, covering on or off.
    /// Otherwise the plan is the one `update` would decide (`NotCovering`
    /// with no region wherever `update` gives it), every region of a `Covered` or
    /// `Holding` plan drawn `Mask` or `Blur`, with a stand request when the
    /// rules call for one, marked as made with the landmark model's answers
    /// after the hold's first mask, as [`Observed::plan`] says. Consumes the
    /// token. Never panics; allocates
    /// nothing with a plan of [`CoverPolicy::MAX_REGIONS`] capacity.
    pub fn plan_with_poses(
        self,
        landmarks: Result<MaskReadiness, StageError>,
        poses: [Option<FacePose>; 2],
    ) -> PolicyOutput {
        self.finish(landmarks, poses, true)
    }

    /// The finishers' one body; `from_model` marks a `Covered` or `Holding`
    /// plan as made with the landmark model's answers.
    fn finish(
        mut self,
        landmarks: Result<MaskReadiness, StageError>,
        poses: [Option<FacePose>; 2],
        from_model: bool,
    ) -> PolicyOutput {
        let (stamp, targets) = (self.input.stamp, self.targets);
        let output = match (landmarks, self.neutral, self.input.inference) {
            (Ok(readiness), false, Ok(tracks)) => {
                let frame = Frame {
                    tracks,
                    input: self.input,
                    grace: self.config.grace_period(),
                    entries: matched(targets, readiness),
                    targets,
                    poses,
                    from_model,
                };
                self.policy.plan_masked(&frame, self.plan)
            }
            _ => self.policy.neutral_masked(stamp, self.plan),
        };
        self.planned = true;
        output
    }
}

/// Dropping a token that was not planned is a Neutral cause: the plan
/// buffer already holds the neutral frame (`observe` began it so, and this
/// begins it so again in case a panicking `plan` got further), and the hold
/// is forgotten, so no stand can follow it.
impl Drop for Observed<'_, '_> {
    fn drop(&mut self) {
        if !self.planned {
            self.policy.neutral_masked(self.input.stamp, self.plan);
        }
    }
}

/// What phase two plans from.
struct Frame<'f> {
    tracks: &'f [FaceTrack],
    input: &'f PolicyInput<'f>,
    grace: Duration,
    /// The landmark entries that count, per slot.
    entries: [Option<LandmarkTarget>; 2],
    /// The tracks phase one listed, per slot.
    targets: [Option<TrackId>; 2],
    /// The pose fitted to each slot's landmarks, per slot.
    poses: [Option<FacePose>; 2],
    /// The answers came from the landmark model.
    from_model: bool,
}

impl Frame<'_> {
    fn now(&self) -> CaptureTime {
        self.input.stamp.time()
    }

    /// This frame's entry for `face` in `slot`, if it counts.
    fn entry(&self, face: &Face, slot: Slot) -> Option<LandmarkTarget> {
        at_slot(self.entries, slot).filter(|entry| face.track == Some(entry.track))
    }
}

/// For each record (by index), the slot it is trusted in this frame.
type Trusted = [Option<Slot>; RECORDS];

impl CoverPolicy {
    /// Phase two after its guards: slots, trust, the decision, the stand
    /// condition, the regions and the commit.
    fn plan_masked(&mut self, frame: &Frame<'_>, plan: &mut CoverPlan) -> PolicyOutput {
        self.give_slots(frame);
        let trusted = self.trusted(frame);
        let base = self.decide(frame.tracks, frame.input, frame.grace);
        // After this phase's `decide`, as in `update`: the start-up wait is
        // decided here under the style, so its `Neutral` stays.
        if frame.input.covering == Covering::Off && base != PolicyOutput::Neutral {
            return not_covering(frame.input.stamp, plan);
        }
        if !matches!(base, PolicyOutput::Covered | PolicyOutput::Holding) {
            let output = self.fill(frame.tracks, frame.input, frame.grace, base, plan);
            return self.commit_row_0(frame.input.stamp, output, plan);
        }
        let stand = self.stand_condition(&trusted, frame.now());
        let output = self.fill_masked(frame, base, &trusted, plan);
        // Only here, after `checked_live` kept the plan covering: a plan of
        // the rows above, and a `Neutral` one, is never marked. The hold's
        // first mask is read before this frame's commit: the frame that
        // places it is not marked, the next is.
        let covering = matches!(output, PolicyOutput::Covered | PolicyOutput::Holding);
        let first_mask_shown = self.hold.is_some_and(|hold| hold.first_mask_shown);
        if covering && frame.from_model && first_mask_shown {
            plan.set_masks_from_model();
        }
        match (output, stand) {
            (PolicyOutput::Neutral, _) => self.neutral_masked(frame.input.stamp, plan),
            (_, Some(not_before)) => {
                plan.request_stand(StandRequest { not_before });
                self.commit_stand(frame, &trusted, not_before);
                output
            }
            (_, None) => {
                self.commit_live(frame, &trusted);
                output
            }
        }
    }

    /// Each slot no record holds goes to the record listed for it, if its
    /// entry says the mask may start and the record may still take one.
    fn give_slots(&mut self, frame: &Frame<'_>) {
        let (now, grace) = (frame.now(), frame.grace);
        for slot in [Slot::First, Slot::Second] {
            if self.masks.iter().any(|mask| mask.slot == Some(slot)) {
                continue;
            }
            let Some(entry) = at_slot(frame.entries, slot).filter(|e| starts(*e)) else {
                continue;
            };
            let mut records = self.records_mut();
            let found = records.find(|(face, mask)| {
                face.track == Some(entry.track)
                    && face.confirmed
                    && mask.slot.is_none()
                    && !mask.shown.dwelling(now)
                    && face.class(now, grace) == Class::Detected
            });
            if let Some((_, mask)) = found {
                mask.slot = Some(slot);
            }
        }
    }

    /// The records trusted this frame: detected, confirmed, holding a slot
    /// whose entry is for them, not in a dwell, and ready by the fact that
    /// applies (`ready` for a record shown masked and never refused since,
    /// both facts otherwise).
    fn trusted(&self, frame: &Frame<'_>) -> Trusted {
        let mut trusted = [None; RECORDS];
        let (now, grace) = (frame.now(), frame.grace);
        for (at, face, mask) in self.records() {
            let Some(slot) = mask.slot else { continue };
            let Some(entry) = frame.entry(face, slot) else {
                continue;
            };
            let fits = if keeps_on_ready(mask) {
                entry.ready
            } else {
                starts(entry)
            };
            let detected = face.class(now, grace) == Class::Detected;
            // Redundant by `give_slots` and `commit_live` (a record in its
            // dwell holds no slot); kept on purpose as a defence.
            let dwelling = mask.shown.dwelling(now);
            if fits
                && detected
                && face.confirmed
                && !dwelling
                && let Some(out) = trusted.get_mut(at)
            {
                *out = Some(slot);
            }
        }
        trusted
    }

    /// The `not_before` of the stand this frame asks for, or `None` for a
    /// live plan: within the bound since the last live plan, while a face
    /// shown masked is not trusted now, or while the stand's minimum runs
    /// and a face is still shown masked.
    fn stand_condition(&self, trusted: &Trusted, now: CaptureTime) -> Option<CaptureTime> {
        let hold = self.hold?;
        let (masked, lapsing_since, any_shown) = self.masked_faces(trusted);
        let bound = match masked {
            0 => return None,
            1 => STAND_ALONE,
            _ => STAND_WITH_OTHERS,
        };
        let age = now.checked_duration_since(hold.last_live?)?;
        if age > bound {
            return None;
        }
        let floor = CaptureTime::from_duration(now.as_duration().saturating_sub(bound));
        match lapsing_since {
            Some(latest) => Some(latest.max(floor)),
            None => hold
                .stand
                .filter(|run| any_shown && now < run.minimum_until)
                .map(|run| run.not_before),
        }
    }

    /// The number of records shown masked or trusted, the latest
    /// `shown_since` of those shown masked and not trusted (lapsing), and
    /// whether any is shown masked.
    fn masked_faces(&self, trusted: &Trusted) -> (usize, Option<CaptureTime>, bool) {
        let (mut masked, mut lapsing, mut any_shown) = (0, None, false);
        for (at, _, mask) in self.records() {
            let trusted = trusted.get(at).copied().flatten();
            let since = mask.shown.since();
            if since.is_some() || trusted.is_some() {
                masked += 1;
            }
            if trusted.is_none() {
                lapsing = lapsing.max(since);
            }
            any_shown |= since.is_some();
        }
        (masked, lapsing, any_shown)
    }

    /// Begins `plan` under `base` and pushes the regions: first every
    /// `Blur` (each detected face not trusted, each held or remembered
    /// record), then every `Mask` (each trusted face, with its slot's pose
    /// when one was given and the region was kept), so a mask is drawn
    /// over any blurred region it overlaps; no region for a record that does
    /// not count (a trusted face is confirmed, so never one), and the plan
    /// is marked as never kept for the freeze while such a record is alive
    /// or within a grace period of an unreported low detection (#38).
    /// A plan left with no region, or with a region that has no draw
    /// choice, is `Neutral`.
    fn fill_masked(
        &self,
        frame: &Frame<'_>,
        base: PolicyOutput,
        trusted: &Trusted,
        plan: &mut CoverPlan,
    ) -> PolicyOutput {
        let (now, margin) = (frame.now(), frame.input.margin);
        plan.begin(frame.input.stamp, base);
        for (track, landmarks) in detected(frame.tracks) {
            if self.trusted_slot(track, trusted).is_some() || self.detected_does_not_count(track) {
                continue;
            }
            let rect = cover_region_for(track.rect(), margin);
            let region = CoverRegion::new(rect, Some(track.id()), Some(landmarks));
            push(plan, region.map(|r| r.with_draw(RegionDraw::Blur)));
        }
        for face in self.faces.iter().flatten().filter(|f| f.counts()) {
            let class = face.class(now, frame.grace);
            if class != Class::Detected {
                let region = CoverRegion::new(face.region(margin), face.region_track(class), None);
                push(plan, region.map(|r| r.with_draw(RegionDraw::Blur)));
            }
        }
        if self.not_for_freeze(now, frame.grace) {
            plan.set_not_for_freeze();
        }
        for (track, landmarks) in detected(frame.tracks) {
            if let Some(slot) = self.trusted_slot(track, trusted) {
                let rect = cover_region_for(track.rect(), margin);
                let region = CoverRegion::new(rect, Some(track.id()), Some(landmarks));
                // A pose only beside a region the plan kept: one clipped
                // wholly away stores none (ADR-0025, section 2).
                if let Some(region) = region
                    && plan.push(region.with_draw(RegionDraw::Mask(slot)))
                    && let Some(pose) = at_slot(frame.poses, slot)
                {
                    plan.set_mask_pose(slot, pose);
                    plan.set_mask_light(self.light.value_for(frame.input.stamp.generation()));
                }
            }
        }
        checked_live(plan, frame.input.stamp, base)
    }

    /// The slot the record of detected `track` is trusted in, if it is.
    fn trusted_slot(&self, track: &FaceTrack, trusted: &Trusted) -> Option<Slot> {
        let mut records = self.faces.iter().zip(trusted);
        records
            .find_map(|(face, trusted)| face.filter(|f| f.track == Some(track.id())).and(*trusted))
    }

    /// A plan the rows before the style decide (the face-lost setting,
    /// `NoPerson`, the start-up wait): no stand runs on past it; a
    /// `Neutral` one forgets the hold.
    fn commit_row_0(
        &mut self,
        stamp: FrameStamp,
        output: PolicyOutput,
        plan: &mut CoverPlan,
    ) -> PolicyOutput {
        if output == PolicyOutput::Neutral {
            return self.neutral_masked(stamp, plan);
        }
        if let Some(hold) = &mut self.hold {
            hold.stand = None;
        }
        output
    }

    /// A slot holder that was a landmark target and is not trusted is
    /// refused; a trusted record is not.
    fn commit_refusals(&mut self, frame: &Frame<'_>, trusted: &Trusted) {
        let refuse = self.refuses();
        for ((face, mask), trusted) in self.records_mut_with(trusted) {
            let listed = face.track.is_some() && frame.targets.contains(&face.track);
            if trusted.is_some() {
                mask.refused = false;
            } else if mask.slot.is_some() && listed {
                mask.refused = refuse;
            }
        }
    }

    /// The records with their writable mask states and this frame's trust.
    fn records_mut_with<'t>(
        &mut self,
        trusted: &'t Trusted,
    ) -> impl Iterator<Item = ((&Face, &mut MaskState), &'t Option<Slot>)> {
        let records = self.faces.iter().zip(&mut self.masks).zip(trusted);
        records.filter_map(|((face, mask), trusted)| Some(((face.as_ref()?, mask), trusted)))
    }

    /// Whether a refusal sets the bit: always, outside the one test that
    /// switches it off.
    #[cfg(not(test))]
    fn refuses(&self) -> bool {
        true
    }

    /// As in a normal build, unless the test switched the bit off.
    #[cfg(test)]
    fn refuses(&self) -> bool {
        !self.never_refused
    }

    /// A live plan: every trusted record is shown masked (since its run
    /// began); every other record that was shown masked is now drawn
    /// blurred, enters its dwell and frees its slot.
    fn commit_live(&mut self, frame: &Frame<'_>, trusted: &Trusted) {
        self.commit_refusals(frame, trusted);
        let now = frame.now();
        let first_mask_shown = self.hold.is_some_and(|hold| hold.first_mask_shown)
            || trusted.iter().any(Option::is_some);
        for ((_, mask), trusted) in self.records_mut_with(trusted) {
            if trusted.is_some() {
                mask.shown = Shown::Since(mask.shown.since().unwrap_or(now));
                continue;
            }
            if mask.shown.since().is_some() {
                mask.shown = Shown::DwellUntil(later(now, MASK_OFF_DWELL));
            }
            mask.slot = None;
        }
        self.hold = Some(Hold {
            last_live: Some(now),
            stand: None,
            first_mask_shown,
        });
    }

    /// A plan that asks to stand: the stand runs on (its minimum counted
    /// from its first frame), records shown masked keep their state, and a
    /// record not shown masked loses the slot it may have been given in
    /// this frame: a mask worn only in frames that were not sent live never
    /// counts as shown.
    fn commit_stand(&mut self, frame: &Frame<'_>, trusted: &Trusted, not_before: CaptureTime) {
        self.commit_refusals(frame, trusted);
        for mask in &mut self.masks {
            if mask.shown.since().is_none() {
                mask.slot = None;
            }
        }
        if let Some(hold) = &mut self.hold {
            let minimum_until = match hold.stand {
                Some(run) => run.minimum_until,
                None => later(frame.now(), MINIMUM_STAND),
            };
            hold.stand = Some(StandRun {
                minimum_until,
                not_before,
            });
        }
    }
}

/// The detected tracks of a frame with their landmarks.
fn detected(
    tracks: &[FaceTrack],
) -> impl Iterator<Item = (&FaceTrack, crate::track::FaceLandmarks)> {
    tracks.iter().filter_map(|track| match track.observation() {
        Observation::Detected(landmarks) => Some((track, landmarks)),
        Observation::Predicted { .. } => None,
    })
}
