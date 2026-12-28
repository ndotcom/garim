// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the health-mask style's hold (`policy/hold.rs`): the two phases,
//! the slots, the standing picture's request and bounds, the blur dwell and
//! the refused bit, each on exact state. Times are stamps; nothing sleeps.

use super::*;
use crate::cover::{RegionDraw, Slot, StandRequest};
use crate::policy::hold::{Shown, StandRun};
use crate::policy::light::{LightSample, SceneLight};
use crate::pose::FacePose;
use crate::test_support::{mask_poses, policy_config, set_mask_pose};

const FIRST: RegionDraw = RegionDraw::Mask(Slot::First);
const SECOND: RegionDraw = RegionDraw::Mask(Slot::Second);
const BLUR: RegionDraw = RegionDraw::Blur;

/// What the landmark side says of one track: (`ready`, `ready_to_start`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fit {
    /// Neither fact.
    No,
    /// `ready` only: the mask may be kept, not started.
    Keep,
    /// Both facts.
    Yes,
    /// `ready_to_start` without `ready`.
    StartOnly,
}

impl Fit {
    fn facts(self) -> (bool, bool) {
        match self {
            Fit::No => (false, false),
            Fit::Keep => (true, false),
            Fit::Yes => (true, true),
            Fit::StartOnly => (false, true),
        }
    }
}

fn target(track: TrackId, fit: Fit) -> LandmarkTarget {
    let (ready, ready_to_start) = fit.facts();
    LandmarkTarget {
        track,
        ready,
        ready_to_start,
    }
}

/// The answer a landmark side gives that runs each listed target and
/// reports it as `fits` says (`Fit::No` for a track `fits` does not name).
fn answer(targets: [Option<TrackId>; 2], fits: &[(u32, Fit)]) -> MaskReadiness {
    let entry = |listed: Option<TrackId>| {
        listed.map(|track| {
            let fit = fits.iter().find(|(id, _)| TrackId(*id) == track);
            target(track, fit.map_or(Fit::No, |(_, fit)| *fit))
        })
    };
    MaskReadiness {
        targets: [entry(targets[0]), entry(targets[1])],
    }
}

/// A 40x40 confirmed face of track `id` at (`x`, 100).
fn face(id: u32, x: i32) -> FaceTrack {
    seen(id, face_at(x))
}

/// A confirmed face of track `id`, `side` px square, at (`x`, 100).
fn square(id: u32, x: i32, side: u32) -> FaceTrack {
    seen(id, rect(x, 100, side, side))
}

fn pose_error() -> StageError {
    StageError {
        stage: Stage::Pose,
        recovery: Recovery::Retry,
    }
}

/// The policy rig driven through the two phases, with its configuration
/// and the targets the last observed frame listed.
pub(super) struct MaskRig {
    pub(super) rig: Rig,
    config: PolicyConfig,
    targets: [Option<TrackId>; 2],
    /// The poses `run_at` gives phase two, by slot.
    poses: [Option<FacePose>; 2],
    /// The scene-light samples `run_at` feeds the token, by slot.
    light: [Option<LightSample>; 2],
}

impl MaskRig {
    pub(super) fn new() -> MaskRig {
        MaskRig::with_config(PolicyConfig::default())
    }

    fn with_grace(millis: u64) -> MaskRig {
        let grace = Duration::from_millis(millis);
        MaskRig::with_config(policy_config(Duration::from_millis(500), grace))
    }

    fn with_config(config: PolicyConfig) -> MaskRig {
        MaskRig {
            rig: Rig::new(),
            config,
            targets: [None; 2],
            poses: [None; 2],
            light: [None; 2],
        }
    }

    fn stamp_at(&mut self, time: CaptureTime) -> FrameStamp {
        self.rig.sequence += 1;
        let generation = fixed_generation(self.rig.generation);
        self.rig
            .buffer
            .frame(generation, self.rig.sequence, time)
            .stamp()
    }

    fn input<'t>(
        &self,
        stamp: FrameStamp,
        inference: Result<&'t [FaceTrack], StageError>,
    ) -> PolicyInput<'t> {
        PolicyInput {
            stamp,
            inference,
            person: self.rig.person,
            face_lost: self.rig.face_lost,
            margin: self.rig.margin,
            covering: self.rig.covering,
            unreported_low: self.rig.unreported_low,
        }
    }

    /// Observes the frame at `time`, answers its targets with `answer`, and
    /// plans it.
    pub(super) fn run_at(
        &mut self,
        time: CaptureTime,
        inference: Result<&[FaceTrack], StageError>,
        answer: impl FnOnce([Option<TrackId>; 2]) -> Result<MaskReadiness, StageError>,
    ) -> PolicyOutput {
        let stamp = self.stamp_at(time);
        let input = self.input(stamp, inference);
        let mut token = self
            .rig
            .policy
            .observe(&input, &self.config, &mut self.rig.plan);
        let targets = token.targets();
        token.feed_light(self.light);
        let output = token.plan_with_poses(answer(targets), self.poses);
        self.targets = targets;
        assert_eq!(output, self.rig.plan.policy());
        assert_eq!(self.rig.plan.stamp(), Some(stamp));
        output
    }

    fn step(&mut self, millis: u64, tracks: &[FaceTrack], fits: &[(u32, Fit)]) -> PolicyOutput {
        self.run_at(at(millis), Ok(tracks), |t| Ok(answer(t, fits)))
    }

    /// As `step`, with the landmark side's answer given whole.
    fn step_answering(
        &mut self,
        millis: u64,
        tracks: &[FaceTrack],
        readiness: impl FnOnce([Option<TrackId>; 2]) -> MaskReadiness,
    ) -> PolicyOutput {
        self.run_at(at(millis), Ok(tracks), |t| Ok(readiness(t)))
    }

    fn update(&mut self, millis: u64, tracks: &[FaceTrack]) -> PolicyOutput {
        let stamp = self.stamp_at(at(millis));
        let input = self.input(stamp, Ok(tracks));
        self.rig
            .policy
            .update(&input, &self.config, &mut self.rig.plan)
    }

    /// Each region's track and draw, in plan order.
    fn draws(&self) -> Vec<(Option<u32>, RegionDraw)> {
        let regions = self.rig.plan.regions().iter();
        regions
            .map(|r| (r.track().map(|t| t.0), r.draw()))
            .collect()
    }

    /// The draw of the first region of track `id`.
    fn draw_of(&self, id: u32) -> Option<RegionDraw> {
        let mut regions = self.rig.plan.regions().iter();
        regions
            .find(|r| r.track() == Some(TrackId(id)))
            .map(CoverRegion::draw)
    }

    fn stand(&self) -> Option<StandRequest> {
        self.rig.plan.stand()
    }

    /// The mask state of the record that holds track `id`.
    fn mask(&self, id: u32) -> MaskState {
        let policy = &self.rig.policy;
        let mut records = policy.faces.iter().zip(&policy.masks);
        let found = records.find(|(f, _)| f.is_some_and(|f| f.track == Some(TrackId(id))));
        found
            .map(|(_, mask)| *mask)
            .unwrap_or_else(|| panic!("no record holds track {id}"))
    }

    /// The index of the record that holds track `id`.
    fn record_of(&self, id: u32) -> usize {
        let mut faces = self.rig.policy.faces.iter();
        faces
            .position(|f| f.is_some_and(|f| f.track == Some(TrackId(id))))
            .unwrap_or_else(|| panic!("no record holds track {id}"))
    }

    fn masks(&self) -> Vec<MaskState> {
        self.rig.policy.masks.to_vec()
    }

    fn hold(&self) -> Option<Hold> {
        self.rig.policy.hold
    }

    /// Whether every record's mask state is `NONE` and the hold is gone.
    fn is_reset(&self) -> bool {
        self.hold().is_none() && self.masks().iter().all(|m| *m == MaskState::NONE)
    }

    fn targets(&self) -> [Option<u32>; 2] {
        self.targets.map(|t| t.map(|t| t.0))
    }
}

fn stand_at(millis: u64) -> Option<StandRequest> {
    Some(StandRequest {
        not_before: at(millis),
    })
}

// ---------------------------------------------------------------------------
// The stand's bounds and `not_before`.

#[test]
fn not_before_is_the_later_of_latest_shown_since_and_now_minus_bound() {
    let (a, b) = (face(1, 40), face(2, 200));
    let both = [(1, Fit::Yes), (2, Fit::Yes)];
    // Two masked from 0 and live to 2000; A lapses at 2500: the bound (1 s
    // with two masked) is the later.
    let mut m = MaskRig::new();
    for millis in (0..=2000).step_by(400) {
        m.step(millis, &[a, b], &both);
    }
    m.step(2500, &[a, b], &[(2, Fit::Yes)]);
    assert_eq!(m.stand(), stand_at(1500));
    // B first masked at 1800, both live at 2000; both lapse at 2100: the
    // latest `shown_since` among them (1800) is the later.
    let mut m = MaskRig::new();
    for millis in (0..=1600).step_by(400) {
        m.step(millis, &[a], &both);
    }
    m.step(1800, &[a, b], &both);
    m.step(2000, &[a, b], &both);
    m.step(2100, &[a, b], &[]);
    assert_eq!(m.stand(), stand_at(1800));
}

#[test]
fn bound_is_closed_stand_at_exactly_last_live_plus_bound_live_on_the_next_frame() {
    let (a, b) = (face(1, 40), face(2, 200));
    let mut m = MaskRig::new();
    m.step(0, &[a, b], &[(1, Fit::Yes), (2, Fit::Yes)]);
    for millis in [500, 1000] {
        m.step(millis, &[a, b], &[(2, Fit::Yes)]);
        assert!(m.stand().is_some(), "at {millis}");
    }
    m.step(1033, &[a, b], &[(2, Fit::Yes)]);
    assert_eq!(m.stand(), None);
    assert_eq!(m.draws(), [(Some(1), BLUR), (Some(2), SECOND)]);
    // Alone: 11 s, the face detected every 500 ms and never ready.
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    for millis in (500..=11_000).step_by(500) {
        m.step(millis, &[a], &[]);
        assert_eq!(m.stand(), stand_at(0), "at {millis}");
    }
    m.step(11_033, &[a], &[]);
    assert_eq!(m.stand(), None);
    assert_eq!(m.draws(), [(Some(1), BLUR)]);
}

// ---------------------------------------------------------------------------
// Slots.

#[test]
fn two_free_slots_go_to_the_two_largest_ready_records_when_none_was_tried_before() {
    let tracks = [square(1, 20, 40), square(2, 200, 80), square(3, 440, 60)];
    let mut m = MaskRig::new();
    let all = [(1, Fit::Yes), (2, Fit::Yes), (3, Fit::Yes)];
    assert_eq!(m.step(0, &tracks, &all), PolicyOutput::Covered);
    assert_eq!(m.targets(), [Some(2), Some(3)]);
    assert_eq!(m.draw_of(1), Some(BLUR));
    assert_eq!(m.draw_of(2), Some(FIRST));
    assert_eq!(m.draw_of(3), Some(SECOND));
}

#[test]
fn neutral_cause_frees_slots_and_reassigns_by_size() {
    let (small, big) = (square(1, 20, 40), square(2, 200, 80));
    let both = [(1, Fit::Yes), (2, Fit::Yes)];
    let mut m = MaskRig::new();
    m.step(0, &[small], &both);
    m.step(33, &[small, big], &both);
    assert_eq!((m.draw_of(1), m.draw_of(2)), (Some(FIRST), Some(SECOND)));
    let error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    let output = m.run_at(at(66), Err(error), |t| Ok(answer(t, &both)));
    assert_eq!(output, PolicyOutput::Neutral);
    assert!(m.is_reset());
    m.step(100, &[small, big], &both);
    assert_eq!(m.targets(), [Some(2), Some(1)]);
    assert_eq!((m.draw_of(2), m.draw_of(1)), (Some(FIRST), Some(SECOND)));
}

#[test]
fn slot_freed_by_a_blur_goes_to_a_ready_record_and_the_first_stays_blurred_after_its_dwell() {
    let (a, b, c) = (face(1, 40), face(2, 200), face(3, 360));
    let tracks = [a, b, c];
    let mut m = MaskRig::new();
    m.step(0, &tracks, &[(1, Fit::Yes), (2, Fit::Yes), (3, Fit::Yes)]);
    assert_eq!(
        m.draws(),
        [(Some(3), BLUR), (Some(1), FIRST), (Some(2), SECOND)]
    );
    // A lapses: the picture stands until the 1 s bound, then A is blurred.
    for millis in [33, 500, 1000] {
        m.step(millis, &tracks, &[(2, Fit::Yes), (3, Fit::Yes)]);
        assert!(m.stand().is_some(), "at {millis}");
    }
    m.step(1033, &tracks, &[(2, Fit::Yes), (3, Fit::Yes)]);
    assert_eq!(m.stand(), None);
    assert_eq!(m.draw_of(1), Some(BLUR));
    // The freed slot goes to C on the next frame.
    m.step(
        1066,
        &tracks,
        &[(1, Fit::Yes), (2, Fit::Yes), (3, Fit::Yes)],
    );
    assert_eq!(m.draw_of(3), Some(FIRST));
    // After A's dwell both slots are held by faces shown masked.
    m.step(
        1400,
        &tracks,
        &[(1, Fit::Yes), (2, Fit::Yes), (3, Fit::Yes)],
    );
    assert_eq!(m.targets(), [Some(3), Some(2)]);
    assert_eq!(m.draw_of(1), Some(BLUR));
}

#[test]
fn slot_never_held_by_a_record_that_is_not_mask_ready_while_another_is() {
    let poster = square(9, 20, 80);
    let (b, c) = (face(2, 300), face(3, 460));
    let tracks = [poster, b, c];
    let fits = [(2, Fit::Yes), (3, Fit::Yes)];
    let mut m = MaskRig::new();
    for k in 0..12 {
        m.step(k * 33, &tracks, &fits);
        assert_eq!(m.mask(9).slot, None, "frame {k}");
    }
    assert_eq!(m.draw_of(9), Some(BLUR));
    assert!(matches!(m.draw_of(2), Some(RegionDraw::Mask(_))));
    assert!(matches!(m.draw_of(3), Some(RegionDraw::Mask(_))));
}

#[test]
fn slots_are_the_policys_a_shown_masked_record_keeps_its_slot() {
    let (a, b, c) = (face(1, 40), square(2, 200, 60), square(3, 400, 80));
    let all = [(1, Fit::Yes), (2, Fit::Yes), (3, Fit::Yes)];
    let mut m = MaskRig::new();
    m.step(0, &[a], &all);
    m.step(33, &[a, b], &all);
    for k in 2..10 {
        m.step(k * 33, &[a, b, c], &all);
        assert_eq!(m.mask(1).slot, Some(Slot::First), "frame {k}");
        assert_eq!(m.mask(2).slot, Some(Slot::Second), "frame {k}");
        assert_eq!(m.draw_of(3), Some(BLUR), "frame {k}");
    }
}

#[test]
fn record_trusted_only_in_hidden_frames_is_not_shown_masked_and_does_not_stand() {
    let (a, b) = (face(1, 40), face(2, 200));
    let mut m = MaskRig::new();
    m.step(0, &[a, b], &[(1, Fit::Yes)]);
    assert_eq!((m.draw_of(1), m.draw_of(2)), (Some(FIRST), Some(BLUR)));
    // A lapses; B's mask fits in the stand frames only.
    for millis in [33, 66, 100] {
        m.step(millis, &[a, b], &[(2, Fit::Yes)]);
        assert!(m.stand().is_some(), "at {millis}");
        assert_eq!(m.mask(2).shown, Shown::No, "at {millis}");
        assert_eq!(m.mask(2).slot, None, "at {millis}");
    }
    // A trusted again after the minimum, B lapses: B was never shown masked,
    // so nothing stands for it.
    m.step(400, &[a, b], &[(1, Fit::Yes)]);
    assert_eq!(m.stand(), None);
    assert_eq!((m.draw_of(1), m.draw_of(2)), (Some(FIRST), Some(BLUR)));
}

// ---------------------------------------------------------------------------
// The minimum stand.

#[test]
fn minimum_stand_0_3_s_then_rows() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    for millis in [0, 33, 66, 100] {
        m.step(millis, &[a], &[(1, Fit::Yes)]);
    }
    m.step(133, &[a], &[]);
    assert_eq!(m.stand(), stand_at(0));
    for millis in [166, 400] {
        m.step(millis, &[a], &[(1, Fit::Yes)]);
        assert_eq!(m.stand(), stand_at(0), "at {millis}");
        assert_eq!(m.draw_of(1), Some(FIRST), "at {millis}");
    }
    m.step(433, &[a], &[(1, Fit::Yes)]);
    assert_eq!(m.stand(), None);
    assert_eq!(m.draw_of(1), Some(FIRST));
}

#[test]
fn minimum_stand_does_not_restart_within_a_stand() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    m.step(33, &[a], &[]);
    m.step(66, &[a], &[(1, Fit::Yes)]);
    m.step(300, &[a], &[]);
    let run = m.hold().and_then(|h| h.stand);
    assert_eq!(run.map(|r| r.minimum_until), Some(at(333)));
    m.step(340, &[a], &[(1, Fit::Yes)]);
    assert_eq!(m.stand(), None);
}

#[test]
fn minimum_stand_ends_when_the_last_shown_masked_record_leaves() {
    let (a, b) = (face(1, 40), face(2, 300));
    let mut m = MaskRig::with_grace(100);
    m.step(0, &[a, b], &[(1, Fit::Yes)]);
    m.step(33, &[a, b], &[]);
    m.step(66, &[a, b], &[(1, Fit::Yes)]);
    assert!(m.stand().is_some());
    m.step(100, &[b], &[]);
    assert!(m.stand().is_some());
    // A is remembered (lost 134 ms > 100 ms): no record is shown masked,
    // so the minimum (until 333) no longer holds the picture.
    assert_eq!(m.step(200, &[b], &[]), PolicyOutput::Covered);
    assert_eq!(m.stand(), None);
}

#[test]
fn minimum_stand_never_extends_a_stand_past_the_bound() {
    // A grace period of 1 s lets a gap of 0.9 s keep the records (the
    // sequence suite runs only the default 500 ms).
    let (a, b) = (face(1, 40), face(2, 200));
    let mut m = MaskRig::with_grace(1000);
    m.step(0, &[a, b], &[(1, Fit::Yes), (2, Fit::Yes)]);
    m.step(900, &[a, b], &[(2, Fit::Yes)]);
    assert!(m.stand().is_some());
    let run = m.hold().and_then(|h| h.stand);
    assert_eq!(run.map(|r| r.minimum_until), Some(at(1200)));
    m.step(1000, &[a, b], &[(2, Fit::Yes)]);
    assert!(m.stand().is_some());
    for millis in [1033, 1100, 1200, 1300] {
        m.step(millis, &[a, b], &[(1, Fit::Yes), (2, Fit::Yes)]);
        assert_eq!(m.stand(), None, "at {millis}");
    }
}

#[test]
fn any_row_0_match_ends_the_minimum_stand() {
    let mut m = MaskRig::with_grace(100);
    m.step(0, &[face(1, 40)], &[(1, Fit::Yes)]);
    m.step(33, &[face(1, 40)], &[]);
    m.step(66, &[], &[]);
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(m.step(200, &[], &[]), lost);
    // Found again under a new track inside what was the minimum (until
    // 333): a new record, no stand on the old still.
    m.step(233, &[face(5, 40)], &[]);
    assert_eq!(m.stand(), None);
    assert_eq!(m.hold().and_then(|h| h.stand), None);
    assert_eq!(m.draw_of(5), Some(BLUR));
}

#[test]
fn no_stand_before_the_first_live_plan_after_a_neutral_cause() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    let output = m.run_at(at(33), Ok(&[a]), |_| Err(pose_error()));
    assert_eq!(output, PolicyOutput::Neutral);
    m.step(66, &[a], &[]);
    assert_eq!(m.stand(), None);
    assert_eq!(m.draw_of(1), Some(BLUR));
    m.step(100, &[a], &[(1, Fit::Yes)]);
    assert_eq!(m.draw_of(1), Some(FIRST));
    m.step(133, &[a], &[]);
    assert_eq!(m.stand(), stand_at(100));
}

#[test]
fn plan_with_no_region_is_neutral_carries_no_request_and_clears_the_state() {
    let mut m = MaskRig::new();
    let edge = seen(1, rect(620, 100, 40, 40));
    m.step(0, &[edge], &[(1, Fit::Yes)]);
    assert_eq!(m.draw_of(1), Some(FIRST));
    // Still the same record, its region now wholly outside the frame.
    let outside = seen(1, rect(660, 100, 40, 40));
    assert_eq!(m.step(33, &[outside], &[]), PolicyOutput::Neutral);
    assert_eq!(m.stand(), None);
    assert!(m.rig.plan.regions().is_empty());
    assert!(m.is_reset());
}

#[test]
fn grace_period_shorter_than_the_minimum_stand_still_reaches_row_0_first() {
    let a = face(1, 40);
    let mut m = MaskRig::with_grace(100);
    m.step(0, &[a], &[(1, Fit::Yes)]);
    m.step(33, &[a], &[]);
    m.step(66, &[], &[]);
    assert!(m.stand().is_some());
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(m.step(200, &[], &[]), lost);
    assert_eq!(m.stand(), None);
    assert_eq!(m.hold().and_then(|h| h.stand), None);
}

// ---------------------------------------------------------------------------
// The blur dwell.

/// A and B masked at 0; A lapses from 33 and is blurred live at 1033, so
/// its dwell runs until 1333.
fn rig_with_a_dwelling_record() -> (MaskRig, [FaceTrack; 2]) {
    let tracks = [face(1, 40), face(2, 200)];
    let mut m = MaskRig::new();
    m.step(0, &tracks, &[(1, Fit::Yes), (2, Fit::Yes)]);
    for millis in [33, 500, 1000, 1033] {
        m.step(millis, &tracks, &[(2, Fit::Yes)]);
    }
    assert_eq!(m.draw_of(1), Some(BLUR));
    assert_eq!(m.mask(1).shown, Shown::DwellUntil(at(1333)));
    (m, tracks)
}

#[test]
fn blur_dwell_0_3_s() {
    let (mut m, tracks) = rig_with_a_dwelling_record();
    for millis in [1066, 1300] {
        m.step(millis, &tracks, &[(1, Fit::Yes), (2, Fit::Yes)]);
        assert_eq!(m.draw_of(1), Some(BLUR), "at {millis}");
    }
    m.step(1333, &tracks, &[(1, Fit::Yes), (2, Fit::Yes)]);
    assert_eq!(m.draw_of(1), Some(FIRST));
}

/// The dwell's value, which the test above walks through.
#[test]
fn the_mask_off_dwell_is_300_ms() {
    assert_eq!(crate::signal::MASK_OFF_DWELL, Duration::from_millis(300));
}

#[test]
fn a_record_in_its_dwell_gets_no_slot_and_is_no_landmark_target() {
    let (mut m, tracks) = rig_with_a_dwelling_record();
    // The landmark side names A for the free slot anyway: ignored.
    let ready_a = |_| MaskReadiness {
        targets: [Some(target(TrackId(1), Fit::Yes)), None],
    };
    m.step_answering(1100, &tracks, ready_a);
    assert_eq!(m.targets(), [None, Some(2)]);
    assert_eq!(m.mask(1).slot, None);
    assert_eq!(m.draw_of(1), Some(BLUR));
}

#[test]
fn dwelling_record_is_a_target_on_the_first_frame_at_or_after_its_dwell_end() {
    let (mut m, tracks) = rig_with_a_dwelling_record();
    m.step(1332, &tracks, &[(1, Fit::Yes), (2, Fit::Yes)]);
    assert_eq!(m.targets(), [None, Some(2)]);
    m.step(1333, &tracks, &[(1, Fit::Yes), (2, Fit::Yes)]);
    assert_eq!(m.targets(), [Some(1), Some(2)]);
}

// ---------------------------------------------------------------------------
// Targets and slots by index.

#[test]
fn candidate_listed_for_a_slot_is_masked_in_that_slot() {
    let (a, b, c) = (face(1, 40), face(2, 200), face(3, 360));
    let all = [(1, Fit::Yes), (2, Fit::Yes), (3, Fit::Yes)];
    let mut m = MaskRig::with_grace(100);
    m.step(0, &[a], &all);
    m.step(33, &[a, b], &all);
    assert_eq!(m.targets(), [Some(1), Some(2)]);
    assert_eq!(m.draw_of(2), Some(SECOND));
    // A leaves; once it is remembered, the first slot is listed for C.
    for millis in (66..=200).step_by(33) {
        m.step(millis, &[b], &all);
    }
    m.step(233, &[b, c], &all);
    assert_eq!(m.targets(), [Some(3), Some(2)]);
    assert_eq!(m.draw_of(3), Some(FIRST));
}

#[test]
fn slot_holder_never_changes_slot_while_shown_masked() {
    let (a, b, c) = (face(1, 40), face(2, 200), face(3, 360));
    let all = [(1, Fit::Yes), (2, Fit::Yes), (3, Fit::Yes)];
    let mut m = MaskRig::with_grace(100);
    m.step(0, &[a, b], &all);
    assert_eq!(m.mask(2).slot, Some(Slot::Second));
    for k in 1..10 {
        m.step(k * 100, &[b], &all);
        assert_eq!(m.mask(2).slot, Some(Slot::Second), "frame {k}");
    }
    m.step(1000, &[b, c], &all);
    assert_eq!(m.mask(2).slot, Some(Slot::Second));
    assert_eq!(m.draw_of(3), Some(FIRST));
}

#[test]
fn one_ready_record_and_two_free_slots_takes_one_slot() {
    let mut m = MaskRig::new();
    m.step(0, &[face(1, 40)], &[(1, Fit::Yes)]);
    assert_eq!(m.targets(), [Some(1), None]);
    assert_eq!(m.draws(), [(Some(1), FIRST)]);
    // A larger face that is not ready is listed first; only the second
    // slot is taken.
    let mut m = MaskRig::new();
    let tracks = [face(1, 40), square(2, 200, 80)];
    m.step(0, &tracks, &[(1, Fit::Yes)]);
    assert_eq!(m.targets(), [Some(2), Some(1)]);
    assert_eq!((m.mask(1).slot, m.mask(2).slot), (Some(Slot::Second), None));
    assert_eq!((m.draw_of(1), m.draw_of(2)), (Some(SECOND), Some(BLUR)));
}

#[test]
fn a_track_confirmed_this_frame_is_a_target_this_frame() {
    // Its own confirmation.
    let mut m = MaskRig::new();
    let unconfirmed = face(1, 40).with_confirmed(false);
    m.step(0, &[unconfirmed], &[(1, Fit::Yes)]);
    assert_eq!(m.targets(), [None, None]);
    assert_eq!(m.draw_of(1), Some(BLUR));
    m.step(33, &[face(1, 40)], &[(1, Fit::Yes)]);
    assert_eq!(m.targets(), [Some(1), None]);
    assert_eq!(m.draw_of(1), Some(FIRST));
    // Inheritance after the grace period: a new track on a remembered,
    // confirmed face.
    let mut m = MaskRig::new();
    m.step(0, &[face(1, 40)], &[(1, Fit::Yes)]);
    m.step(600, &[face(5, 40).with_confirmed(false)], &[(5, Fit::Yes)]);
    assert_eq!(m.targets(), [Some(5), None]);
    assert_eq!(m.draw_of(5), Some(FIRST));
    // An id switch: the new track takes the confirmation of the old record
    // it lies on while that record is held, and the second slot, the first
    // being kept for the held face.
    let mut m = MaskRig::new();
    m.step(0, &[face(1, 40)], &[(1, Fit::Yes)]);
    let switched = [face(6, 40).with_confirmed(false)];
    for millis in [33, 266, 500] {
        m.step(millis, &switched, &[(6, Fit::Yes)]);
        assert_eq!(m.targets(), [None, Some(6)], "at {millis}");
        assert_eq!(m.draw_of(6), Some(SECOND), "at {millis}");
    }
}

#[test]
fn region_without_a_draw_choice_makes_the_plan_neutral() {
    let mut rig = Rig::new();
    let stamp = rig.stamp(0);
    let region = |draw| {
        CoverRegion::new(face_at(40), Some(TrackId(1)), None)
            .map(|r| r.with_draw(draw))
            .unwrap()
    };
    for (draws, expected) in [
        (vec![BLUR, FIRST], PolicyOutput::Covered),
        (vec![BLUR, RegionDraw::AsStyle], PolicyOutput::Neutral),
        (vec![], PolicyOutput::Neutral),
    ] {
        rig.plan.begin(stamp, PolicyOutput::Covered);
        for draw in &draws {
            rig.plan.push(region(*draw));
        }
        let output = crate::policy::hold::checked_live(&mut rig.plan, stamp, PolicyOutput::Covered);
        assert_eq!(
            (output, rig.plan.policy()),
            (expected, expected),
            "{draws:?}"
        );
        if expected == PolicyOutput::Neutral {
            assert!(rig.plan.regions().is_empty());
        }
    }
}

#[test]
fn time_arithmetic_saturates_at_the_start_and_end_of_time() {
    let a = face(1, 40);
    // At the start: `now - bound` saturates at zero.
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    m.step(33, &[a], &[]);
    assert_eq!(m.stand(), stand_at(0));
    // At the end: the minimum stand's end and the dwell's end saturate at
    // the largest time.
    let end =
        |before: u64| CaptureTime::from_duration(Duration::MAX - Duration::from_millis(before));
    let only_a = |t| Ok(answer(t, &[(1, Fit::Yes)]));
    let mut m = MaskRig::new();
    m.run_at(end(200), Ok(&[a]), only_a);
    m.run_at(end(100), Ok(&[a]), |t| Ok(answer(t, &[])));
    let run = m.hold().and_then(|h| h.stand);
    assert_eq!(run.map(|r| r.minimum_until), Some(end(0)));
    let tracks = [a, face(2, 200)];
    let both = |t| Ok(answer(t, &[(1, Fit::Yes), (2, Fit::Yes)]));
    let only_b = |t| Ok(answer(t, &[(2, Fit::Yes)]));
    let mut m = MaskRig::new();
    m.run_at(end(1200), Ok(&tracks), both);
    for before in [1100, 700, 300] {
        m.run_at(end(before), Ok(&tracks), only_b);
        assert!(m.stand().is_some(), "{before} ms before the end");
    }
    m.run_at(end(100), Ok(&tracks), only_b);
    assert_eq!(m.stand(), None);
    assert_eq!(m.mask(1).shown, Shown::DwellUntil(end(0)));
}

#[test]
fn held_face_is_blurred_never_box_filled() {
    let (a, b) = (face(1, 40), face(2, 200));
    let mut m = MaskRig::new();
    m.step(0, &[a, b], &[(1, Fit::Yes), (2, Fit::Yes)]);
    // A held while shown masked (the picture stands), B held never masked.
    let mut m2 = MaskRig::new();
    m2.step(0, &[a, b], &[(1, Fit::Yes)]);
    for rig in [&mut m, &mut m2] {
        assert_eq!(rig.step(33, &[b], &[(2, Fit::Yes)]), PolicyOutput::Holding);
        assert_eq!(rig.draw_of(1), Some(BLUR));
        let held = rig
            .rig
            .plan
            .regions()
            .iter()
            .filter(|r| r.landmarks().is_none());
        assert!(held.clone().count() > 0);
        assert!(held.into_iter().all(|r| r.draw() == BLUR));
    }
    assert_eq!(m2.step(66, &[a], &[(1, Fit::Yes)]), PolicyOutput::Holding);
    assert_eq!(m2.draw_of(2), Some(BLUR));
}

#[test]
fn targets_are_slot_holders_then_the_least_recently_tried_candidate() {
    let a = face(1, 20);
    let (b, c, d) = (square(2, 140, 70), square(3, 300, 60), square(4, 460, 50));
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    let tracks = [a, b, c, d];
    let mut listed = Vec::new();
    for k in 1..=5 {
        m.step(k * 33, &tracks, &[(1, Fit::Yes)]);
        listed.push(m.targets());
    }
    let expected = [2, 3, 4, 2, 3].map(|id| [Some(1), Some(id)]);
    assert_eq!(listed, expected);
}

// ---------------------------------------------------------------------------
// The token.

/// A policy fed the same frames through `update` only, to compare records.
fn records_of(policy: &CoverPolicy) -> Vec<(Option<TrackId>, PixelRect, CaptureTime, bool)> {
    let faces = policy.faces.iter().flatten();
    faces
        .map(|f| (f.track, f.last_box, f.last_detected, f.confirmed))
        .collect()
}

/// The ways a token can be dropped between the phases.
#[derive(Clone, Copy, Debug)]
enum Dropped {
    AtOnce,
    ByAnEarlyReturn,
    AfterTargets,
}

fn landmark_run(token: &Observed<'_, '_>) -> Result<MaskReadiness, StageError> {
    let _ = token.targets();
    Err(pose_error())
}

/// Observes the frame and drops its token the way `how` says.
fn observe_and_drop(m: &mut MaskRig, millis: u64, tracks: &[FaceTrack], how: Dropped) {
    let stamp = m.stamp_at(at(millis));
    let input = m.input(stamp, Ok(tracks));
    let token = m.rig.policy.observe(&input, &m.config, &mut m.rig.plan);
    match how {
        Dropped::AtOnce => drop(token),
        Dropped::ByAnEarlyReturn => {
            let planned = || -> Result<PolicyOutput, StageError> {
                let readiness = landmark_run(&token)?;
                Ok(token.plan(Ok(readiness)))
            };
            assert!(planned().is_err());
        }
        Dropped::AfterTargets => {
            let _ = token.targets();
            drop(token);
        }
    }
    assert_eq!(m.rig.plan.policy(), PolicyOutput::Neutral, "{how:?}");
    assert_eq!(m.rig.plan.stamp(), Some(stamp), "{how:?}");
    assert!(m.rig.plan.regions().is_empty(), "{how:?}");
}

#[test]
fn a_dropped_token_leaves_a_neutral_plan_for_its_frame_and_the_records_updated_once() {
    let (a, moved) = (face(1, 40), face(1, 44));
    for how in [
        Dropped::AtOnce,
        Dropped::ByAnEarlyReturn,
        Dropped::AfterTargets,
    ] {
        for next_through_update in [true, false] {
            let mut m = MaskRig::new();
            let mut reference = MaskRig::new();
            m.step(0, &[a], &[(1, Fit::Yes)]);
            reference.update(0, &[a]);
            observe_and_drop(&mut m, 33, &[moved], how);
            reference.update(33, &[moved]);
            assert!(m.is_reset(), "{how:?}");
            assert_eq!(records_of(&m.rig.policy), records_of(&reference.rig.policy));
            let expected = reference.update(66, &[]);
            let output = if next_through_update {
                m.update(66, &[])
            } else {
                m.step(66, &[], &[])
            };
            assert_eq!(output, expected, "{how:?}");
            let rects = |m: &MaskRig| m.rig.rects();
            assert_eq!(rects(&m), rects(&reference), "{how:?}");
        }
    }
}

#[test]
fn a_token_dropped_during_a_stand_plans_no_request_on_the_next_observed_frame() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    m.step(33, &[a], &[]);
    assert!(m.stand().is_some());
    observe_and_drop(&mut m, 66, &[a], Dropped::AtOnce);
    m.step(100, &[a], &[]);
    assert_eq!(m.stand(), None);
    assert_eq!(m.draw_of(1), Some(BLUR));
    assert_eq!(m.hold().and_then(|h| h.last_live), Some(at(100)));
}

#[test]
fn observe_after_update_starts_a_fresh_hold() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.update(0, &[a]);
    assert_eq!(m.hold(), None);
    m.step(33, &[a], &[(1, Fit::Yes)]);
    assert_eq!(m.hold().and_then(|h| h.last_live), Some(at(33)));
    m.update(66, &[a]);
    assert!(m.is_reset());
    m.step(100, &[a], &[]);
    let fresh = Hold {
        last_live: Some(at(100)),
        stand: None,
        first_mask_shown: false,
    };
    assert_eq!(m.hold(), Some(fresh));
    assert_eq!(m.stand(), None);
}

#[test]
fn targets_are_computed_after_this_frames_record_step() {
    let (a, b) = (face(1, 40), face(2, 300));
    let mut m = MaskRig::new();
    m.step(0, &[a, b], &[(1, Fit::Yes)]);
    assert_eq!(m.mask(1).slot, Some(Slot::First));
    // The first frame after a gap: A is lost past the grace period in this
    // frame's record step, so the first slot is free for B at once.
    m.step(2000, &[b], &[(2, Fit::Yes)]);
    assert_eq!(m.targets(), [Some(2), None]);
    assert_eq!(m.draw_of(2), Some(FIRST));
}

#[test]
fn a_landmark_error_in_phase_two_is_neutral_and_keeps_the_records() {
    let (a, moved) = (face(1, 40), face(1, 44));
    let mut m = MaskRig::new();
    let mut reference = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    reference.update(0, &[a]);
    let output = m.run_at(at(33), Ok(&[moved]), |_| Err(pose_error()));
    reference.update(33, &[moved]);
    assert_eq!(output, PolicyOutput::Neutral);
    assert!(m.rig.plan.regions().is_empty());
    assert_eq!(records_of(&m.rig.policy), records_of(&reference.rig.policy));
    assert!(m.is_reset());
}

#[test]
fn landmark_model_error_is_neutral_at_once() {
    for recovery in RECOVERIES {
        let error = StageError {
            stage: Stage::Pose,
            recovery,
        };
        let mut m = MaskRig::new();
        let output = m.run_at(at(0), Ok(&[face(1, 40)]), |_| Err(error));
        assert_eq!(output, PolicyOutput::Neutral, "{recovery:?}");
        assert!(m.rig.plan.regions().is_empty());
        assert_eq!(m.stand(), None);
    }
}

#[test]
fn slot_given_in_a_stand_frame_is_not_kept_without_being_shown_masked() {
    let (a, b) = (face(1, 40), face(2, 200));
    let mut m = MaskRig::new();
    m.step(0, &[a, b], &[(1, Fit::Yes)]);
    m.step(33, &[a, b], &[(2, Fit::Yes)]);
    assert!(m.stand().is_some());
    // B was given the free slot in this frame's plan (drawn masked in the
    // live part) and loses it with the stand's commit.
    assert_eq!(m.draw_of(2), Some(SECOND));
    assert_eq!(m.mask(2).slot, None);
    assert_eq!(m.mask(2).shown, Shown::No);
}

#[test]
fn slot_of_a_holder_lost_past_grace_this_frame_is_free_for_a_target_this_frame() {
    let (a, b) = (face(1, 40), face(2, 300));
    let mut m = MaskRig::new();
    m.step(0, &[a, b], &[(1, Fit::Yes)]);
    for millis in (33..=500).step_by(33) {
        m.step(millis, &[b], &[]);
        assert_eq!(m.targets()[0], None, "at {millis}");
    }
    m.step(533, &[b], &[(2, Fit::Yes)]);
    assert_eq!(m.targets(), [Some(2), None]);
    assert_eq!(m.draw_of(2), Some(FIRST));
}

#[test]
fn targets_agree_with_the_records_after_a_gap_longer_than_the_grace_period() {
    let (a, b) = (face(1, 40), face(2, 300));
    let mut m = MaskRig::new();
    m.step(0, &[a, b], &[(1, Fit::Yes), (2, Fit::Yes)]);
    m.step(2000, &[b], &[(2, Fit::Yes)]);
    assert_eq!(m.targets(), [Some(2), None]);
    let detected = |id: u32| {
        let mut faces = m.rig.policy.faces.iter().flatten();
        faces.any(|f| f.track == Some(TrackId(id)) && matches!(f.this_frame, Report::Detected))
    };
    assert!(detected(2));
    assert_eq!(m.draw_of(2), Some(FIRST));
}

#[test]
fn reused_id_away_from_the_slot_holder_is_not_listed_for_its_slot() {
    let mut m = MaskRig::new();
    m.step(0, &[face(1, 40)], &[(1, Fit::Yes)]);
    // Track 1 detected far away: a new face under a reused id. The landmark
    // side answers for it at the first slot's index.
    let at_first = |_| MaskReadiness {
        targets: [Some(target(TrackId(1), Fit::Yes)), None],
    };
    m.step_answering(33, &[face(1, 500)], at_first);
    assert_eq!(m.targets(), [None, Some(1)]);
    let firsts = m.draws().into_iter().filter(|(_, d)| *d == FIRST).count();
    assert_eq!(firsts, 0);
}

#[test]
fn ready_entry_at_another_slot_than_the_records_does_not_trust_it() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    let at_second = |_| MaskReadiness {
        targets: [None, Some(target(TrackId(1), Fit::Yes))],
    };
    m.step_answering(33, &[a], at_second);
    assert_eq!(m.draw_of(1), Some(BLUR));
    assert!(m.stand().is_some());
    // A candidate answered at the other index gets no slot.
    let mut m = MaskRig::new();
    m.step_answering(0, &[a], at_second);
    assert_eq!(m.mask(1).slot, None);
    assert_eq!(m.draw_of(1), Some(BLUR));
}

#[test]
fn track_listed_for_both_slots_is_not_ready() {
    let a = face(1, 40);
    let twice = |_| MaskReadiness {
        targets: [Some(target(TrackId(1), Fit::Yes)); 2],
    };
    let mut m = MaskRig::new();
    m.step_answering(0, &[a], twice);
    assert_eq!(m.draw_of(1), Some(BLUR));
    assert_eq!(m.mask(1).slot, None);
    m.step(33, &[a], &[(1, Fit::Yes)]);
    m.step_answering(66, &[a], twice);
    assert_eq!(m.draw_of(1), Some(BLUR));
    assert!(m.stand().is_some());
}

#[test]
fn held_region_of_an_id_switch_is_listed_before_the_new_tracks_mask() {
    let mut m = MaskRig::new();
    m.step(0, &[face(1, 40)], &[(1, Fit::Yes)]);
    m.step(33, &[face(6, 44)], &[(6, Fit::Yes)]);
    assert_eq!(m.draws(), [(Some(1), BLUR), (Some(6), SECOND)]);
}

#[test]
fn three_larger_unready_candidates_do_not_starve_a_ready_face() {
    let a = face(1, 20);
    let (b, c, d) = (square(2, 140, 70), square(3, 300, 60), square(4, 460, 50));
    let tracks = [a, b, c, d];
    let mut m = MaskRig::new();
    m.step(0, &tracks, &[(1, Fit::Yes)]);
    m.step(33, &tracks, &[(1, Fit::Yes)]);
    assert!(matches!(m.draw_of(1), Some(RegionDraw::Mask(_))));
}

#[test]
fn held_records_are_not_targets() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[]);
    m.step(33, &[], &[(1, Fit::Yes)]);
    assert_eq!(m.targets(), [None, None]);
    m.step(66, &[a], &[(1, Fit::Yes)]);
    m.step(100, &[], &[(1, Fit::Yes)]);
    assert_eq!(m.targets(), [None, None]);
    assert_eq!(m.mask(1).slot, Some(Slot::First));
}

#[test]
fn update_after_masked_frames_clears_every_mask_state() {
    let tracks = [face(1, 40), face(2, 200)];
    let mut m = MaskRig::new();
    m.step(0, &tracks, &[(1, Fit::Yes), (2, Fit::Yes)]);
    m.step(33, &tracks, &[(2, Fit::Yes)]);
    assert!(!m.is_reset());
    m.update(66, &tracks);
    assert!(m.is_reset());
    assert!(m.draws().iter().all(|(_, d)| *d == RegionDraw::AsStyle));
}

// ---------------------------------------------------------------------------
// A face refused once must be ready to start (the amendment of 2026-12-05,
// option A: the picture stands to its bound).

/// A masked from 0 to 66, refused at 100.
fn rig_with_a_refused_record() -> MaskRig {
    let mut m = MaskRig::new();
    let a = face(1, 40);
    for millis in [0, 33, 66] {
        m.step(millis, &[a], &[(1, Fit::Yes)]);
    }
    m.step(100, &[a], &[]);
    assert!(m.mask(1).refused);
    m
}

#[test]
fn a_brief_detector_loss_of_a_masked_face_is_not_a_refusal() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    m.step(33, &[], &[]);
    m.step(66, &[], &[]);
    assert!(!m.mask(1).refused);
    m.step(100, &[a], &[(1, Fit::Keep)]);
    assert_eq!(m.draw_of(1), Some(FIRST));
    assert!(!m.mask(1).refused);
}

#[test]
fn a_refused_face_held_and_found_again_is_still_refused() {
    let mut m = rig_with_a_refused_record();
    m.step(133, &[], &[]);
    m.step(166, &[face(1, 40)], &[(1, Fit::Keep)]);
    assert!(m.mask(1).refused);
    assert_eq!(m.draw_of(1), Some(BLUR));
    assert!(m.stand().is_some());
}

#[test]
fn a_target_the_model_returned_nothing_for_is_refused() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    let nothing = |_| MaskReadiness {
        targets: [None, None],
    };
    m.step_answering(33, &[a], nothing);
    assert!(m.mask(1).refused);
    m.step(66, &[a], &[(1, Fit::Keep)]);
    assert_eq!(m.draw_of(1), Some(BLUR));
}

#[test]
fn a_face_first_seen_ready_but_not_ready_to_start_is_never_masked_and_takes_no_slot() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    for k in 0..20 {
        m.step(k * 33, &[a], &[(1, Fit::Keep)]);
        assert_eq!(m.draw_of(1), Some(BLUR), "frame {k}");
        assert_eq!(m.mask(1).slot, None, "frame {k}");
    }
}

#[test]
fn a_candidate_ready_but_not_ready_to_start_gets_no_slot_and_a_third_ready_face_is_masked() {
    let (h1, h2, c) = (square(1, 20, 70), square(2, 200, 60), face(3, 400));
    let fits = [(1, Fit::Keep), (2, Fit::Keep), (3, Fit::Yes)];
    // In live frames.
    let mut m = MaskRig::new();
    for k in 0..6 {
        m.step(k * 33, &[h1, h2, c], &fits);
        assert_eq!((m.mask(1).slot, m.mask(2).slot), (None, None), "frame {k}");
    }
    assert!(matches!(m.draw_of(3), Some(RegionDraw::Mask(_))));
    // In a stand frame: A lapses while the others are tried.
    let a = face(4, 560);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(4, Fit::Yes)]);
    m.step(33, &[a, h1, c], &fits);
    assert!(m.stand().is_some());
    m.step(66, &[a, h1, c], &fits);
    assert!(m.stand().is_some());
    assert_eq!(m.mask(1).slot, None);
    assert_eq!(m.draw_of(3), Some(SECOND));
}

#[test]
fn a_refused_record_is_trusted_again_only_when_ready_to_start_and_then_keeps_its_mask_on_ready_alone()
 {
    let a = face(1, 40);
    let mut m = rig_with_a_refused_record();
    m.step(133, &[a], &[(1, Fit::Keep)]);
    assert_eq!(m.draw_of(1), Some(BLUR));
    m.step(166, &[a], &[(1, Fit::Yes)]);
    assert_eq!(m.draw_of(1), Some(FIRST));
    assert!(!m.mask(1).refused);
    for millis in [500, 533] {
        m.step(millis, &[a], &[(1, Fit::Keep)]);
        assert_eq!(m.draw_of(1), Some(FIRST), "at {millis}");
        assert_eq!(m.stand(), None, "at {millis}");
    }
}

#[test]
fn a_shown_record_stays_trusted_on_ready_alone() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    for k in 1..10 {
        m.step(k * 33, &[a], &[(1, Fit::Keep)]);
        assert_eq!(m.draw_of(1), Some(FIRST), "frame {k}");
        assert_eq!(m.stand(), None, "frame {k}");
    }
}

/// A named way to forget the hold.
type Cause = (&'static str, fn(&mut MaskRig));

#[test]
fn refused_is_cleared_by_every_neutral_cause_and_by_update() {
    let a = face(1, 40);
    let causes: [Cause; 7] = [
        ("an inference error", |m| {
            let error = StageError {
                stage: Stage::Detect,
                recovery: Recovery::Retry,
            };
            m.run_at(at(133), Err(error), |_| Err(pose_error()));
        }),
        ("a landmark error", |m| {
            m.run_at(at(133), Ok(&[face(1, 40)]), |_| Err(pose_error()));
        }),
        ("a dropped token", |m| {
            observe_and_drop(m, 133, &[face(1, 40)], Dropped::AtOnce);
        }),
        ("update", |m| {
            m.update(133, &[face(1, 40)]);
        }),
        ("a capture silence", |m| {
            m.rig.policy.capture_silence(&mut m.rig.plan);
        }),
        ("a reset", |m| m.rig.policy.reset(&mut m.rig.plan)),
        ("time going back", |m| {
            m.step(50, &[face(1, 40)], &[(1, Fit::Keep)]);
        }),
    ];
    for (name, cause) in causes {
        let mut m = rig_with_a_refused_record();
        cause(&mut m);
        let refused = m.rig.policy.masks.iter().any(|mask| mask.refused);
        assert!(!refused, "{name}");
        assert!(m.is_reset(), "{name}");
    }
    // A new generation forgets the record itself.
    let mut m = rig_with_a_refused_record();
    m.rig.new_generation();
    m.step(133, &[a], &[(1, Fit::Keep)]);
    assert!(!m.mask(1).refused);
}

#[test]
fn ready_to_start_without_ready_is_not_a_start() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::StartOnly)]);
    assert_eq!(m.mask(1).slot, None);
    assert_eq!(m.draw_of(1), Some(BLUR));
}

// ---------------------------------------------------------------------------
// Properties over random frame sequences.

/// One frame of a property sequence, as `run_events` builds it.
struct Input {
    stamp: FrameStamp,
    tracks: Option<Vec<FaceTrack>>,
    person: PersonSignal,
    face_lost: FaceLostSetting,
    margin: CoverMargin,
}

/// The frames of `events` on a frame of `size`, as `run_events` makes them.
fn inputs_of(buffer: &FrameBuffer, events: &[Event]) -> Vec<Input> {
    let (mut generation, mut sequence, mut now) = (1, 0, 10_000_i64);
    let mut inputs = Vec::new();
    for event in events {
        sequence += 1;
        let (step, tracks, person, face_lost, margin) = match event {
            Event::NewGeneration => {
                generation += 1;
                continue;
            }
            Event::Error(step) => (
                *step,
                None,
                PersonSignal::Unknown,
                Default::default(),
                Default::default(),
            ),
            Event::Frame {
                step,
                draws,
                person,
                face_lost,
                margin,
            } => (*step, Some(tracks_of(draws)), *person, *face_lost, *margin),
            Event::Crowd(step, draws) => (
                *step,
                Some(all_tracks_of(draws)),
                PersonSignal::Unknown,
                FaceLostSetting::ShowAsIs,
                CoverMargin::default(),
            ),
            Event::Table { step, batch, count } => (
                *step,
                Some(table_tracks(*batch, *count)),
                PersonSignal::Unknown,
                FaceLostSetting::ShowAsIs,
                CoverMargin::VeryGenerous,
            ),
        };
        now = (now + step).max(0);
        let time = at(u64::try_from(now).unwrap());
        let stamp = buffer
            .frame(fixed_generation(generation), sequence, time)
            .stamp();
        inputs.push(Input {
            stamp,
            tracks,
            person,
            face_lost,
            margin,
        });
    }
    inputs
}

impl Input {
    fn policy_input(&self) -> PolicyInput<'_> {
        let error = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Retry,
        };
        PolicyInput {
            stamp: self.stamp,
            inference: self.tracks.as_deref().ok_or(error),
            person: self.person,
            face_lost: self.face_lost,
            margin: self.margin,
            covering: Covering::On,
            unreported_low: false,
        }
    }
}

/// What a plan says, region by region.
type Snapshot = (
    PolicyOutput,
    Option<FrameStamp>,
    Vec<(PixelRect, Option<TrackId>, RegionDraw)>,
    Option<StandRequest>,
);

fn snapshot(plan: &CoverPlan) -> Snapshot {
    let regions = plan.regions().iter();
    let regions = regions.map(|r| (r.rect(), r.track(), r.draw())).collect();
    (plan.policy(), plan.stamp(), regions, plan.stand())
}

/// The readiness of track `id` under a frame's random bits: bit `id % 8` of
/// `ready` and of `start`.
fn fit_of(id: TrackId, (ready, start): (u8, u8)) -> LandmarkTarget {
    let bit = |byte: u8| (byte >> (id.0 % 8)) & 1 == 1;
    LandmarkTarget {
        track: id,
        ready: bit(ready),
        ready_to_start: bit(start),
    }
}

/// Plans `input` through the two phases, the landmark side answering each
/// target with `bits`.
fn plan_masked(
    policy: &mut CoverPolicy,
    plan: &mut CoverPlan,
    input: &PolicyInput<'_>,
    bits: (u8, u8),
) -> PolicyOutput {
    let config = PolicyConfig::default();
    let token = policy.observe(input, &config, plan);
    let targets = token.targets().map(|t| t.map(|id| fit_of(id, bits)));
    token.plan(Ok(MaskReadiness { targets }))
}

/// The record table apart from the mask state.
fn table_of(policy: &CoverPolicy) -> String {
    let faces: Vec<_> = policy
        .faces
        .iter()
        .map(|f| f.map(|f| (f.track, f.last_box, f.last_detected, f.confirmed)))
        .collect();
    format!("{:?} {faces:?} {:?}", policy.run, policy.inherited)
}

fn bits() -> impl Strategy<Value = Vec<(u8, u8)>> {
    prop::collection::vec(any::<(u8, u8)>(), 40)
}

proptest! {
    #[test]
    fn update_plans_the_same_whatever_mask_calls_came_before(
        events in events(), bits in bits(), prefix in 0_usize..40,
    ) {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, table_frame()).unwrap();
        let (mut plain, mut masked) = (CoverPolicy::new(), CoverPolicy::new());
        let mut plain_plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
        let mut masked_plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
        let config = PolicyConfig::default();
        for (at, input) in inputs_of(&buffer, &events).iter().enumerate() {
            let input = input.policy_input();
            plain.update(&input, &config, &mut plain_plan);
            if at < prefix {
                plan_masked(&mut masked, &mut masked_plan, &input, bits[at]);
            } else {
                masked.update(&input, &config, &mut masked_plan);
                prop_assert_eq!(snapshot(&masked_plan), snapshot(&plain_plan), "frame {}", at);
            }
            prop_assert_eq!(table_of(&masked), table_of(&plain), "frame {}", at);
        }
    }

    #[test]
    fn observe_then_plan_with_no_ready_face_covers_what_update_covers(events in events()) {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, table_frame()).unwrap();
        let (mut plain, mut masked) = (CoverPolicy::new(), CoverPolicy::new());
        let mut plain_plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
        let mut masked_plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
        let config = PolicyConfig::default();
        for (at, input) in inputs_of(&buffer, &events).iter().enumerate() {
            let input = input.policy_input();
            let expected = plain.update(&input, &config, &mut plain_plan);
            let output = plan_masked(&mut masked, &mut masked_plan, &input, (0, 0));
            prop_assert_eq!(output, expected, "frame {}", at);
            let (_, stamp, regions, stand) = snapshot(&masked_plan);
            let (_, plain_stamp, plain_regions, _) = snapshot(&plain_plan);
            prop_assert_eq!(stamp, plain_stamp);
            prop_assert_eq!(stand, None);
            let blurred: Vec<_> = plain_regions.iter().map(|(r, t, _)| (*r, *t, BLUR)).collect();
            prop_assert_eq!(regions, blurred, "frame {}", at);
        }
    }

    #[test]
    fn blur_regions_precede_mask_regions_in_every_plan(events in events(), bits in bits()) {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, table_frame()).unwrap();
        let mut policy = CoverPolicy::new();
        let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
        for (at, input) in inputs_of(&buffer, &events).iter().enumerate() {
            plan_masked(&mut policy, &mut plan, &input.policy_input(), bits[at]);
            let draws: Vec<_> = plan.regions().iter().map(CoverRegion::draw).collect();
            let first_mask = draws.iter().position(|d| matches!(d, RegionDraw::Mask(_)));
            let after = first_mask.map_or(&[][..], |at| &draws[at..]);
            prop_assert!(after.iter().all(|d| matches!(d, RegionDraw::Mask(_))), "{:?}", draws);
            if matches!(plan.policy(), PolicyOutput::Covered | PolicyOutput::Holding) {
                prop_assert!(draws.iter().all(|d| *d != RegionDraw::AsStyle));
            } else {
                prop_assert!(plan.stand().is_none());
            }
        }
    }

}

proptest! {
    // Each case runs up to a few hundred frames through two policies.
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn with_both_facts_equal_the_refused_bit_changes_no_plan(
        events in events(), bits in bits(), runs in runs(),
    ) {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, table_frame()).unwrap();
        let mut pair = RefusedPair::new();
        for (at, input) in inputs_of(&buffer, &events).iter().enumerate() {
            let equal = (bits[at].0, bits[at].0);
            prop_assert_eq!(pair.plan(&input.policy_input(), equal), Ok(()), "frame {}", at);
        }
        // Three faces kept in place, their readiness held over runs of
        // frames: a mask kept, refused, stood to the bound, blurred and
        // given back.
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(WIDTH, HEIGHT).unwrap()).unwrap();
        let mut pair = RefusedPair::new();
        let (mut now, mut sequence) = (0, 0);
        for (repeat, step, present, ready) in runs {
            for _ in 0..repeat {
                (now, sequence) = (now + step, sequence + 1);
                let stamp = buffer.frame(fixed_generation(1), sequence, at(now)).stamp();
                let tracks: Vec<_> = (0..3_u32)
                    .filter(|i| present >> i & 1 == 1)
                    .map(|i| face(i, 40 + 160 * i32::try_from(i).unwrap()))
                    .collect();
                let input = PolicyInput {
                    stamp,
                    inference: Ok(&tracks),
                    person: PersonSignal::Unknown,
                    face_lost: FaceLostSetting::StrongBlur,
                    margin: CoverMargin::Generous,
                    covering: Covering::On,
                    unreported_low: false,
                };
                prop_assert_eq!(pair.plan(&input, (ready, ready)), Ok(()), "at {}", now);
            }
        }
    }
}

/// Runs of frames: how many, the time between them, which of three faces
/// are present (mostly all) and which are ready.
fn runs() -> impl Strategy<Value = Vec<(u32, u64, u8, u8)>> {
    let present = prop_oneof![3 => Just(0b111_u8), 1 => 0..8_u8];
    let run = (1..45_u32, 20..150_u64, present, 0..8_u8);
    prop::collection::vec(run, 1..8)
}

/// The real policy beside one that never sets the refused bit, fed the same
/// frames.
struct RefusedPair {
    real: CoverPolicy,
    forced: CoverPolicy,
    real_plan: CoverPlan,
    forced_plan: CoverPlan,
}

impl RefusedPair {
    fn new() -> RefusedPair {
        let mut forced = CoverPolicy::new();
        forced.never_refused = true;
        RefusedPair {
            real: CoverPolicy::new(),
            forced,
            real_plan: CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS),
            forced_plan: CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS),
        }
    }

    /// Plans `input` through both; `Err` with both snapshots if they differ.
    fn plan(&mut self, input: &PolicyInput<'_>, bits: (u8, u8)) -> Result<(), String> {
        plan_masked(&mut self.real, &mut self.real_plan, input, bits);
        plan_masked(&mut self.forced, &mut self.forced_plan, input, bits);
        let (real, forced) = (snapshot(&self.real_plan), snapshot(&self.forced_plan));
        if real == forced {
            return Ok(());
        }
        Err(format!("{real:?} != {forced:?}"))
    }
}

/// The rule that only a face that counts is covered (ADR-0004's second
/// amendment of 2026-12-20) needs nothing of the hold: a slot goes only to
/// a confirmed record, so a face that does not count, detected or missed,
/// takes none and is never counted among the masked.
#[test]
fn a_face_that_does_not_count_takes_no_mask_slot_and_is_not_counted_among_the_masked() {
    let mut m = MaskRig::new();
    let fits = [(1, Fit::Yes), (5, Fit::Yes)];
    let missed = predicted_unconfirmed(5, face_at(300), 33);
    m.step(0, &[face(1, 40)], &fits);
    for (millis, five, why) in [
        (33, unconfirmed(5, face_at(300)), "detected"),
        (66, missed, "missed"),
        (99, unconfirmed(5, face_at(300)), "detected again"),
    ] {
        m.step(millis, &[face(1, 40), five], &fits);
        assert_eq!(m.draws(), [(Some(1), FIRST)], "{why}");
        assert!(!m.targets().contains(&Some(5)), "{why}");
        assert_eq!(m.mask(5), MaskState::NONE, "{why}");
        let masks = m.masks();
        let shown = masks
            .iter()
            .filter(|mask| matches!(mask.shown, Shown::Since(_)));
        assert_eq!(shown.count(), 1, "{why}");
    }
}

/// The record is copied by value in `update`'s scans; a larger record, or
/// one holding the hold's enum-bearing state, made `update` about twice as
/// slow (`policy_update/faces_8`, red team, 2026-12-05), so the hold's state
/// lives in a table beside the records and the record keeps its size.
#[test]
fn the_face_record_keeps_its_size() {
    assert_eq!(std::mem::size_of::<Option<Face>>(), 64);
}

#[test]
fn a_record_slot_reused_by_a_new_face_starts_with_no_mask_state() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    for millis in [0, 33] {
        m.step(millis, &[a], &[(1, Fit::Yes)]);
    }
    m.step(66, &[a], &[]);
    let slot = m.record_of(1);
    assert!(m.mask(1).refused);
    // A is lost past the grace period, then a new face is detected on its
    // place: A's record is ended and the new face takes the freed slot.
    m.step(100, &[], &[]);
    m.step(700, &[face(5, 40)], &[]);
    assert_eq!(m.record_of(5), slot);
    let expected = MaskState {
        last_tried: Some(at(700)),
        ..MaskState::NONE
    };
    assert_eq!(m.mask(5), expected);
}

#[test]
fn a_record_slot_reused_by_a_new_face_while_another_face_is_masked_starts_with_no_mask_state() {
    let (a, b) = (face(1, 40), face(2, 300));
    let mut m = MaskRig::new();
    for millis in [0, 33] {
        m.step(millis, &[a, b], &[(1, Fit::Yes), (2, Fit::Yes)]);
    }
    m.step(66, &[a, b], &[(2, Fit::Yes)]);
    let slot = m.record_of(1);
    assert!(m.mask(1).refused);
    // B stays masked throughout, so a hold exists on every frame; A is lost
    // past the grace period and a new face on its place takes its slot.
    for millis in (100..=600).step_by(100) {
        m.step(millis, &[b], &[(2, Fit::Yes)]);
        assert!(m.hold().is_some(), "at {millis}");
    }
    m.step(700, &[face(5, 40), b], &[(2, Fit::Yes)]);
    assert!(m.hold().is_some());
    assert_eq!(m.record_of(5), slot);
    let expected = MaskState {
        last_tried: Some(at(700)),
        ..MaskState::NONE
    };
    assert_eq!(m.mask(5), expected);
    // Catches a record moved to another index without its mask state.
    assert_eq!(m.mask(2).slot, Some(Slot::Second));
    assert!(matches!(m.mask(2).shown, Shown::Since(_)));
}

/// One call on the policy in a random interleaving.
#[derive(Clone, Debug)]
enum Call {
    Update,
    Masked((u8, u8)),
    Dropped,
    Silence,
    Reset,
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        3 => Just(Call::Update),
        6 => any::<(u8, u8)>().prop_map(Call::Masked),
        1 => Just(Call::Dropped),
        1 => Just(Call::Silence),
        1 => Just(Call::Reset),
    ]
}

proptest! {
    // Each case runs up to a few hundred frames.
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn without_a_hold_every_mask_state_is_none(
        events in events(), calls in prop::collection::vec(call(), 40), runs in runs(),
    ) {
        let config = PolicyConfig::default();
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, table_frame()).unwrap();
        let mut policy = CoverPolicy::new();
        let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
        let inputs = inputs_of(&buffer, &events);
        let steady = steady_inputs(&runs);
        let frames = inputs.iter().map(Input::policy_input);
        let frames = frames.chain(steady.iter().map(|(_, tracks, stamp)| steady_input(*stamp, tracks)));
        for (at, (input, call)) in frames.zip(calls.iter().cycle()).enumerate() {
            match call {
                Call::Update => {
                    policy.update(&input, &config, &mut plan);
                }
                Call::Masked(bits) => {
                    plan_masked(&mut policy, &mut plan, &input, *bits);
                }
                Call::Dropped => drop(policy.observe(&input, &config, &mut plan)),
                Call::Silence => policy.capture_silence(&mut plan),
                Call::Reset => policy.reset(&mut plan),
            }
            prop_assert!(policy.hold.is_some() || policy.masks_all_none(), "call {} {:?}", at, call);
        }
    }
}

/// The frames of `runs`: three faces kept in place, at 640x480.
fn steady_inputs(runs: &[(u32, u64, u8, u8)]) -> Vec<(u64, Vec<FaceTrack>, FrameStamp)> {
    let buffer =
        FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(WIDTH, HEIGHT).unwrap()).unwrap();
    let (mut now, mut sequence, mut frames) = (0, 0, Vec::new());
    for (repeat, step, present, _) in runs {
        for _ in 0..*repeat {
            (now, sequence) = (now + step, sequence + 1);
            let stamp = buffer.frame(fixed_generation(1), sequence, at(now)).stamp();
            let tracks = (0..3_u32)
                .filter(|i| present >> i & 1 == 1)
                .map(|i| face(i, 40 + 160 * i32::try_from(i).unwrap()))
                .collect();
            frames.push((now, tracks, stamp));
        }
    }
    frames
}

fn steady_input(stamp: FrameStamp, tracks: &[FaceTrack]) -> PolicyInput<'_> {
    PolicyInput {
        stamp,
        inference: Ok(tracks),
        person: PersonSignal::Unknown,
        face_lost: FaceLostSetting::StrongBlur,
        margin: CoverMargin::Generous,
        covering: Covering::On,
        unreported_low: false,
    }
}

/// `StandRun` is read through the hold; this keeps the import honest.
#[test]
fn a_stand_run_records_its_minimum_and_not_before() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    m.step(33, &[a], &[]);
    let expected = StandRun {
        minimum_until: at(333),
        not_before: at(0),
    };
    assert_eq!(m.hold().and_then(|h| h.stand), Some(expected));
}

// ---------------------------------------------------------------------------
// The mask poses (ADR-0025, section 2): stored only beside a pushed `Mask`
// region of their slot, cleared with every plan begun.

/// A pose told apart from others by its `scale`.
fn pose(scale: f32) -> FacePose {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    FacePose::new(identity, [0.0, 0.0, -50.0], scale).unwrap()
}

/// The `scale` of each slot's pose in the plan, by slot.
fn pose_scales(m: &MaskRig) -> [Option<f32>; 2] {
    mask_poses(&m.rig.plan).map(|pose| pose.map(|p| p.scale()))
}

const POSED: [Option<f32>; 2] = [Some(1.0), Some(2.0)];
const NO_POSE: [Option<f32>; 2] = [None, None];

/// A rig whose phase two is given a pose for each slot, scaled 1 and 2.
fn posed_rig() -> MaskRig {
    let mut m = MaskRig::new();
    m.poses = [Some(pose(1.0)), Some(pose(2.0))];
    m
}

/// A rig that has planned A and B masked, with both poses stored.
fn rig_with_two_poses() -> (MaskRig, [FaceTrack; 2]) {
    let (a, b) = (face(1, 40), face(2, 200));
    let mut m = posed_rig();
    m.step(0, &[a, b], &[(1, Fit::Yes), (2, Fit::Yes)]);
    assert_eq!(m.draws(), [(Some(1), FIRST), (Some(2), SECOND)]);
    assert_eq!(pose_scales(&m), POSED);
    (m, [a, b])
}

#[test]
fn a_pose_is_stored_only_beside_its_slots_mask_region() {
    let (mut m, [a, b]) = rig_with_two_poses();
    // A lapses (blurred, the picture stands); B stays masked: only the
    // second slot's pose is stored.
    m.step(33, &[a, b], &[(2, Fit::Yes)]);
    assert_eq!(m.draws(), [(Some(1), BLUR), (Some(2), SECOND)]);
    assert_eq!(pose_scales(&m), [None, Some(2.0)]);
}

#[test]
fn a_plan_without_a_masked_face_holds_no_pose() {
    let a = face(1, 40);
    let mut m = posed_rig();
    assert_eq!(m.step(0, &[a], &[]), PolicyOutput::Covered);
    assert_eq!(m.draws(), [(Some(1), BLUR)]);
    assert_eq!(pose_scales(&m), NO_POSE);
}

#[test]
fn a_pose_is_not_stored_for_a_mask_region_outside_the_frame() {
    // B is trusted in a slot, but its region lies wholly outside the frame,
    // so no `Mask` region is pushed for it; A, inside, is not ready.
    let (b, a) = (face(2, WIDTH as i32 + 100), face(1, 40));
    let mut m = posed_rig();
    let output = m.step(0, &[b, a], &[(2, Fit::Yes)]);
    assert!(m.mask(2).slot.is_some());
    assert_eq!(output, PolicyOutput::Covered);
    assert_eq!(m.draws(), [(Some(1), BLUR)]);
    assert_eq!(pose_scales(&m), NO_POSE);
}

#[test]
fn a_neutral_plan_holds_no_pose() {
    // A landmark error.
    let (mut m, [a, b]) = rig_with_two_poses();
    m.run_at(at(33), Ok(&[a, b]), |_| Err(pose_error()));
    assert_eq!(pose_scales(&m), NO_POSE);
    // A frame phase one finds neutral (capture time went back).
    let (mut m, tracks) = rig_with_two_poses();
    let both = [(1, Fit::Yes), (2, Fit::Yes)];
    m.step(33, &tracks, &both);
    assert_eq!(pose_scales(&m), POSED);
    assert_eq!(m.step(10, &tracks, &both), PolicyOutput::Neutral);
    assert_eq!(pose_scales(&m), NO_POSE);
    // A token dropped without a plan, each way.
    for how in [
        Dropped::AtOnce,
        Dropped::ByAnEarlyReturn,
        Dropped::AfterTargets,
    ] {
        let (mut m, tracks) = rig_with_two_poses();
        observe_and_drop(&mut m, 33, &tracks, how);
        assert_eq!(pose_scales(&m), NO_POSE, "{how:?}");
    }
}

#[test]
fn reset_and_capture_silence_clear_the_poses() {
    let (mut m, _) = rig_with_two_poses();
    m.rig.policy.reset(&mut m.rig.plan);
    assert_eq!(pose_scales(&m), NO_POSE);
    let (mut m, _) = rig_with_two_poses();
    m.rig.policy.capture_silence(&mut m.rig.plan);
    assert_eq!(pose_scales(&m), NO_POSE);
}

#[test]
fn reset_and_capture_silence_clear_the_poses_of_a_plan_never_begun() {
    let mut policy = CoverPolicy::new();
    let mut plan = CoverPlan::new();
    set_mask_pose(&mut plan, Slot::First, pose(1.0));
    policy.reset(&mut plan);
    assert_eq!(mask_poses(&plan).map(|p| p.is_some()), [false, false]);
    set_mask_pose(&mut plan, Slot::Second, pose(2.0));
    policy.capture_silence(&mut plan);
    assert_eq!(mask_poses(&plan).map(|p| p.is_some()), [false, false]);
    assert_eq!(plan.stamp(), None);
}

#[test]
fn a_new_generation_plan_holds_no_pose_of_the_last() {
    let (mut m, tracks) = rig_with_two_poses();
    m.rig.new_generation();
    m.poses = [None; 2];
    let output = m.step(33, &tracks, &[(1, Fit::Yes), (2, Fit::Yes)]);
    assert_eq!(output, PolicyOutput::Covered);
    assert_eq!(m.draws(), [(Some(1), FIRST), (Some(2), SECOND)]);
    assert_eq!(pose_scales(&m), NO_POSE);
}

#[test]
fn plan_with_poses_swaps_nothing() {
    // The same frames planned with and without poses give the same plans,
    // and each pose lands at the slot it was given for, whichever face
    // holds it.
    let (a, b) = (square(1, 40, 40), square(2, 200, 80));
    let mut posed = posed_rig();
    let mut bare = MaskRig::new();
    let script: [(u64, &[(u32, Fit)]); 4] = [
        (0, &[(1, Fit::Yes), (2, Fit::Yes)]),
        (33, &[(1, Fit::Yes)]),
        (66, &[(1, Fit::Yes), (2, Fit::Yes)]),
        (1500, &[(1, Fit::Yes), (2, Fit::Yes)]),
    ];
    for (millis, fits) in script {
        let output = posed.step(millis, &[a, b], fits);
        assert_eq!(output, bare.step(millis, &[a, b], fits), "at {millis}");
        assert_eq!(posed.draws(), bare.draws(), "at {millis}");
        assert_eq!(posed.rig.rects(), bare.rig.rects(), "at {millis}");
        assert_eq!(posed.stand(), bare.stand(), "at {millis}");
        assert_eq!(pose_scales(&bare), NO_POSE, "at {millis}");
        let expected = [FIRST, SECOND].map(|slot| {
            let masked = posed.draws().iter().any(|(_, draw)| *draw == slot);
            let scale = if slot == FIRST { 1.0 } else { 2.0 };
            masked.then_some(scale)
        });
        assert_eq!(pose_scales(&posed), expected, "at {millis}");
        if millis == 0 {
            // B, the larger, takes the first slot and the first pose.
            assert_eq!(posed.draw_of(2), Some(FIRST));
        }
    }
}

// ---------------------------------------------------------------------------
// Covering switched off (ADR-0004, amendment of 2026-12-13): the records go
// on, the hold is told in every off frame that no face is shown masked, and
// every Neutral cause keeps its meaning.

/// The hold of a face never shown masked: no live plan, no stand.
const NOT_SHOWN: Hold = Hold {
    last_live: None,
    stand: None,
    first_mask_shown: false,
};

#[test]
fn covering_off_marks_no_face_as_shown_masked() {
    let a = face(1, 40);
    for (fit, expected) in [(Fit::Keep, BLUR), (Fit::Yes, FIRST)] {
        let (mut on, mut m) = (MaskRig::new(), MaskRig::new());
        for rig in [&mut on, &mut m] {
            rig.step(0, &[a], &[(1, Fit::Yes)]);
            assert_eq!(rig.draw_of(1), Some(FIRST));
        }
        m.rig.covering = Covering::Off;
        for frame in 1..=100 {
            let millis = 33 * frame;
            on.step(millis, &[a], &[(1, Fit::Yes)]);
            let output = m.step(millis, &[a], &[(1, Fit::Yes)]);
            assert_eq!(output, PolicyOutput::NotCovering);
            assert_eq!(m.mask(1), MaskState::NONE, "at {millis}");
        }
        m.rig.covering = Covering::On;
        let back = 33 * 101;
        on.step(back, &[a], &[(1, fit)]);
        assert_eq!(on.draw_of(1), Some(FIRST), "the premise: kept under `On`");
        assert_eq!(m.step(back, &[a], &[(1, fit)]), PolicyOutput::Covered);
        assert_eq!(m.targets(), [Some(1), None]);
        assert_eq!(m.draws(), [(Some(1), expected)], "{fit:?}");
        assert_eq!(m.stand(), None);
    }
}

#[test]
fn a_quick_off_and_on_does_not_dwell() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    m.step(33, &[a], &[(1, Fit::Yes)]);
    assert_eq!(m.draw_of(1), Some(FIRST));
    m.rig.covering = Covering::Off;
    let output = m.step(66, &[a], &[(1, Fit::Yes)]);
    assert_eq!(output, PolicyOutput::NotCovering);
    assert!(!matches!(m.mask(1).shown, Shown::DwellUntil(_)));
    m.rig.covering = Covering::On;
    assert_eq!(m.step(100, &[a], &[(1, Fit::Yes)]), PolicyOutput::Covered);
    assert_eq!(m.draws(), [(Some(1), FIRST)]);
}

#[test]
fn covering_off_releases_the_slots_and_drops_the_stand() {
    let (a, b) = (face(1, 40), face(2, 200));
    let both = [(1, Fit::Yes), (2, Fit::Yes)];
    let mut m = MaskRig::new();
    m.step(0, &[a, b], &both);
    m.step(33, &[a, b], &[(2, Fit::Yes)]);
    assert!(m.stand().is_some(), "the premise: a stand runs");
    assert!(m.hold().and_then(|h| h.stand).is_some());
    m.rig.covering = Covering::Off;
    assert_eq!(m.step(66, &[a, b], &both), PolicyOutput::NotCovering);
    assert_eq!(m.stand(), None);
    assert!(m.masks().iter().all(|mask| *mask == MaskState::NONE));
    assert_eq!(m.hold(), Some(NOT_SHOWN));
}

#[test]
fn the_hold_asks_for_no_landmarks_while_covering_is_off() {
    let (a, b) = (face(1, 40), face(2, 200));
    let both = [(1, Fit::Yes), (2, Fit::Yes)];
    let mut m = MaskRig::new();
    m.step(0, &[a, b], &both);
    assert_eq!(m.targets(), [Some(1), Some(2)]);
    m.rig.covering = Covering::Off;
    for millis in [33, 66, 100, 133] {
        let output = m.run_at(at(millis), Ok(&[a, b]), |targets| {
            assert_eq!(targets, [None, None], "at {millis}");
            Ok(answer(targets, &both))
        });
        assert_eq!(output, PolicyOutput::NotCovering);
    }
}

#[test]
fn covering_off_keeps_the_start_up_neutral_under_both_paths() {
    let mut rig = Rig::new();
    rig.covering = Covering::Off;
    let mut m = MaskRig::new();
    m.rig.covering = Covering::Off;
    for start in [0, 3 * GRACE] {
        for millis in [start, start + GRACE] {
            assert_eq!(rig.step(millis, &[]), PolicyOutput::Neutral, "at {millis}");
            assert_eq!(
                m.step(millis, &[], &[]),
                PolicyOutput::Neutral,
                "at {millis}"
            );
        }
        let after = start + GRACE + 1;
        assert_eq!(rig.step(after, &[]), PolicyOutput::NotCovering);
        assert_eq!(m.step(after, &[], &[]), PolicyOutput::NotCovering);
        // A new generation opens a new start-up wait.
        rig.new_generation();
        m.rig.new_generation();
    }
}

#[test]
fn the_records_advance_under_covering_off_as_under_on() {
    let a = face(1, 40);
    // (i) A face detected during the stretch and lost three frames before
    // its end, still inside the grace: both hold it with the same region.
    let held = |rig: &mut Rig, stretch| {
        rig.step(0, &[]);
        rig.covering = stretch;
        for millis in (33..=600).step_by(33) {
            let tracks: &[FaceTrack] = if (100..=500).contains(&millis) {
                &[a]
            } else {
                &[]
            };
            rig.step(millis, tracks);
        }
        rig.covering = Covering::On;
        let first = (rig.step(633, &[]), rig.rects());
        (first, (rig.step(1200, &[]), rig.rects()))
    };
    let on = held(&mut Rig::new(), Covering::On);
    assert_eq!(on.0.0, PolicyOutput::Holding);
    assert_eq!(held(&mut Rig::new(), Covering::Off), on);
    // (ii) No detection in the first frame after the stretch, outside the
    // start-up wait: both give the face-lost output.
    let lost = |rig: &mut Rig, stretch| {
        rig.step(0, &[]);
        rig.covering = stretch;
        for millis in (33..=1000).step_by(33) {
            rig.step(millis, &[]);
        }
        rig.covering = Covering::On;
        rig.step(1033, &[])
    };
    let on = lost(&mut Rig::new(), Covering::On);
    assert_eq!(on, PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur));
    assert_eq!(lost(&mut Rig::new(), Covering::Off), on);
    // (iii) Under the mask style a face first seen, and confirmed, only
    // during the stretch is a target in the first frame after it and, ready
    // to start, is masked there.
    let (mut on, mut m) = (MaskRig::new(), MaskRig::new());
    for rig in [&mut on, &mut m] {
        rig.step(0, &[], &[]);
    }
    m.rig.covering = Covering::Off;
    for millis in (100..=330).step_by(33) {
        on.step(millis, &[a], &[(1, Fit::Yes)]);
        m.step(millis, &[a], &[(1, Fit::Yes)]);
    }
    assert_eq!(on.draw_of(1), Some(FIRST), "the premise");
    m.rig.covering = Covering::On;
    assert_eq!(m.step(363, &[a], &[(1, Fit::Yes)]), PolicyOutput::Covered);
    assert_eq!(m.targets(), [Some(1), None]);
    assert_eq!(m.draws(), [(Some(1), FIRST)]);
}

/// Whether every region `fill` would push for `input`'s frame lies wholly
/// outside the frame (R10), read from `policy` after it took the frame in.
fn every_region_outside(policy: &CoverPolicy, input: &PolicyInput<'_>, size: FrameSize) -> bool {
    let Ok(tracks) = input.inference else {
        return false;
    };
    let (now, margin) = (input.stamp.time(), input.margin);
    let grace = PolicyConfig::default().grace_period();
    let outside = |rect: PixelRect| rect.is_empty() || rect.clamped_to(size).is_none();
    // Only a face that counts has a region (ADR-0004's second amendment of
    // 2026-12-20).
    let detected = tracks
        .iter()
        .filter(|t| is_detected(t) && !policy.detected_does_not_count(t));
    let others = policy.faces.iter().flatten();
    let others = others.filter(|f| f.counts() && f.class(now, grace) != Class::Detected);
    detected
        .map(|t| cover_region_for(t.rect(), margin))
        .chain(others.map(|f| f.region(margin)))
        .all(outside)
}

fn switches() -> impl Strategy<Value = Vec<bool>> {
    prop::collection::vec(any::<bool>(), 40)
}

proptest! {
    // Each case runs up to 40 frames through four policies.
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn covering_off_is_not_covering_exactly_where_on_would_not_be_neutral(
        events in events(), bits in bits(), switches in switches(),
    ) {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, table_frame()).unwrap();
        let config = PolicyConfig::default();
        for masked in [false, true] {
            let (mut on, mut mixed) = (CoverPolicy::new(), CoverPolicy::new());
            let mut on_plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
            let mut mixed_plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
            for (at, input) in inputs_of(&buffer, &events).iter().enumerate() {
                let on_input = input.policy_input();
                let covering = if switches[at] { Covering::Off } else { Covering::On };
                let mixed_input = PolicyInput { covering, ..on_input };
                let (expected, output) = if masked {
                    (
                        plan_masked(&mut on, &mut on_plan, &on_input, bits[at]),
                        plan_masked(&mut mixed, &mut mixed_plan, &mixed_input, bits[at]),
                    )
                } else {
                    (
                        on.update(&on_input, &config, &mut on_plan),
                        mixed.update(&mixed_input, &config, &mut mixed_plan),
                    )
                };
                prop_assert_eq!(table_of(&mixed), table_of(&on), "frame {}", at);
                match (covering, expected) {
                    (Covering::On, _) => prop_assert_eq!(output, expected, "frame {}", at),
                    (Covering::Off, PolicyOutput::Neutral) if output != PolicyOutput::Neutral => {
                        // R10, the one stated exception.
                        prop_assert_eq!(output, PolicyOutput::NotCovering, "frame {}", at);
                        let r10 = every_region_outside(&on, &on_input, table_frame());
                        prop_assert!(r10, "frame {}", at);
                    }
                    (Covering::Off, PolicyOutput::Neutral) => {}
                    (Covering::Off, _) => {
                        prop_assert_eq!(output, PolicyOutput::NotCovering, "frame {}", at);
                    }
                }
                if output == PolicyOutput::NotCovering {
                    prop_assert!(mixed_plan.regions().is_empty());
                    prop_assert_eq!(mixed_plan.stand(), None);
                }
                if !masked && covering == Covering::On {
                    prop_assert_eq!(snapshot(&mixed_plan), snapshot(&on_plan), "frame {}", at);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The scene light (ADR-0025's amendment): fed through the token, kept in the
// policy, carried by the plan beside a mask pose.

/// The policy's scene-light value for the rig's generation.
fn light_of(m: &MaskRig) -> f32 {
    let generation = fixed_generation(m.rig.generation);
    m.rig.policy.light.value_for(generation)
}

/// A posed rig that has planned A masked at 0 ms with one contribution,
/// and feeds nothing after it.
fn lit_rig() -> (MaskRig, FaceTrack) {
    let a = face(1, 40);
    let mut m = posed_rig();
    m.light = [
        Some(LightSample {
            slope: 0.5,
            yaw_degrees: 0.0,
        }),
        None,
    ];
    m.step(0, &[a], &[(1, Fit::Yes)]);
    assert_eq!(m.draws(), [(Some(1), FIRST)]);
    assert!(light_of(&m) > 0.0);
    m.light = [None; 2];
    (m, a)
}

#[test]
fn a_new_generation_clears_the_scene_light_without_a_feed() {
    // The style off in the new generation: nothing feeds the light there.
    let (mut m, a) = lit_rig();
    m.rig.new_generation();
    m.update(0, &[a]);
    assert!(m.rig.policy.light == SceneLight::new());
}

#[test]
fn the_value_is_cleared_when_the_policy_is_made_anew() {
    let (mut m, _) = lit_rig();
    m.rig.policy.reset(&mut m.rig.plan);
    assert_eq!(light_of(&m), 0.0);
    assert!(m.rig.policy.light == SceneLight::new());
}

#[test]
fn the_value_is_held_through_an_error_a_capture_silence_and_the_style_off() {
    let (mut m, a) = lit_rig();
    let held = light_of(&m).to_bits();
    assert_eq!(m.rig.feed(33, Err(pose_error())), PolicyOutput::Neutral);
    assert_eq!(light_of(&m).to_bits(), held, "a tracker error");
    m.run_at(at(66), Ok(&[a]), |_| Err(pose_error()));
    assert_eq!(light_of(&m).to_bits(), held, "a landmark error");
    observe_and_drop(&mut m, 100, &[a], Dropped::AtOnce);
    assert_eq!(light_of(&m).to_bits(), held, "a dropped token");
    m.rig.policy.capture_silence(&mut m.rig.plan);
    assert_eq!(light_of(&m).to_bits(), held, "a capture silence");
    m.update(133, &[a]);
    assert_eq!(light_of(&m).to_bits(), held, "the style off");
}

#[test]
fn the_plan_carries_the_value_beside_a_mask_pose_and_zero_otherwise() {
    let (mut m, a) = lit_rig();
    assert_eq!(m.rig.plan.mask_light(), light_of(&m));
    // Masked without a pose: no light.
    m.poses = [None; 2];
    m.step(33, &[a], &[(1, Fit::Yes)]);
    assert_eq!(m.draws(), [(Some(1), FIRST)]);
    assert_eq!(m.rig.plan.mask_light(), 0.0);
    // Blurred beside a pose given for its slot: no light.
    let (mut m, a) = lit_rig();
    m.step(33, &[a], &[]);
    assert_eq!(m.draws(), [(Some(1), BLUR)]);
    assert_eq!(pose_scales(&m), NO_POSE);
    assert_eq!(m.rig.plan.mask_light(), 0.0);
    // A neutral plan: no light.
    let (mut m, a) = lit_rig();
    m.run_at(at(33), Ok(&[a]), |_| Err(pose_error()));
    assert_eq!(m.rig.plan.mask_light(), 0.0);
}

#[test]
fn a_value_of_an_earlier_generation_never_reaches_a_plan_of_a_new_one() {
    let (mut m, a) = lit_rig();
    m.rig.new_generation();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    assert_eq!(m.draws(), [(Some(1), FIRST)]);
    assert_eq!(pose_scales(&m), [Some(1.0), None]);
    assert_eq!(m.rig.plan.mask_light(), 0.0);
}

#[test]
fn the_debug_text_of_the_policy_and_the_plan_holds_no_light_value() {
    let (m, _) = lit_rig();
    let x = light_of(&m);
    let printed = format!(
        "{:?} {:#?} {:?} {:#?}",
        m.rig.policy, m.rig.policy, m.rig.plan, m.rig.plan
    );
    for number in [format!("{x}"), format!("{x:?}")] {
        assert!(!printed.contains(&number), "{number} in {printed}");
    }
}

// ---------------------------------------------------------------------------
// The mark of a plan made with the landmark model's answers.

#[test]
fn the_hold_marks_a_plan_made_with_answers() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    // The first mask of the hold is placed at 0; the plans after it are
    // marked.
    m.step(0, &[a], &[(1, Fit::Yes)]);
    assert_eq!(m.step(33, &[a], &[(1, Fit::Yes)]), PolicyOutput::Covered);
    assert_eq!(m.stand(), None, "premise: a live plan");
    assert!(m.rig.plan.masks_from_model(), "a live plan");
    m.step(66, &[a], &[]);
    assert!(m.stand().is_some(), "premise: a stand request");
    assert!(m.rig.plan.masks_from_model(), "a plan with a stand request");
    // A plan that does not cover, made with answers, is not marked.
    for (person, lost) in [(PersonSignal::Present, true), (PersonSignal::Absent, false)] {
        let mut m = MaskRig::new();
        m.rig.person = person;
        m.step(0, &[], &[]);
        let output = m.step(600, &[], &[]);
        let face_not_found = matches!(output, PolicyOutput::FaceNotFound(_));
        assert_eq!(face_not_found, lost, "premise: {output:?}");
        let covering = matches!(output, PolicyOutput::Covered | PolicyOutput::Holding);
        assert!(!covering, "premise: {output:?}");
        assert!(!m.rig.plan.masks_from_model(), "{output:?} marked");
    }
}

/// Observes the frame at `millis` and plans it with no answer, through
/// `Observed::plan_without_model` when `without_model`, else through
/// `Observed::plan` with an answer that has no entry.
fn plan_with_no_answer(
    m: &mut MaskRig,
    millis: u64,
    tracks: &[FaceTrack],
    without_model: bool,
) -> PolicyOutput {
    let stamp = m.stamp_at(at(millis));
    let input = m.input(stamp, Ok(tracks));
    let token = m.rig.policy.observe(&input, &m.config, &mut m.rig.plan);
    if without_model {
        token.plan_without_model()
    } else {
        token.plan(Ok(MaskReadiness {
            targets: [None, None],
        }))
    }
}

/// The two finishers plan the same regions, policy, request and state; only
/// the one that says the model answered marks the plan. The mark is never
/// read off the answers' shape.
#[test]
fn the_hold_does_not_mark_a_plan_made_without_the_model() {
    let (a, b) = (face(1, 40), face(2, 200));
    // A face shown masked lapses (a stand request), beside a face never
    // masked.
    let mut planned = Vec::new();
    for without_model in [false, true] {
        let mut m = MaskRig::new();
        m.step(0, &[a, b], &[(1, Fit::Yes)]);
        let output = plan_with_no_answer(&mut m, 33, &[a, b], without_model);
        let state = (output, m.draws(), m.stand(), m.masks(), m.hold());
        planned.push((state, m.rig.plan.masks_from_model()));
    }
    let ((with_answer, marked), (without, unmarked)) = (&planned[0], &planned[1]);
    assert_eq!(with_answer.0, PolicyOutput::Covered, "premise");
    assert!(with_answer.2.is_some(), "premise: a stand request");
    assert_eq!(with_answer, without);
    assert!(*marked, "plan(Ok(no entry)) is made with the model");
    assert!(!*unmarked, "plan_without_model marked its plan");
}

#[test]
fn begin_clears_masks_from_model() {
    let causes: [Cause; 3] = [
        ("update", |m| {
            m.update(66, &[face(1, 40)]);
        }),
        ("a landmark error", |m| {
            m.run_at(at(66), Ok(&[face(1, 40)]), |_| Err(pose_error()));
        }),
        ("a dropped token", |m| {
            observe_and_drop(m, 66, &[face(1, 40)], Dropped::AtOnce);
        }),
    ];
    for (name, cause) in causes {
        let mut m = rig_after_the_first_mask();
        cause(&mut m);
        assert!(!m.rig.plan.masks_from_model(), "{name} kept the mark");
    }
}

// ---------------------------------------------------------------------------
// The mark comes with the hold's first mask (ADR-0004's amendment of
// 2026-12-21, the maintainer's choice of 2026-12-21): a plan is marked only
// when the hold had placed a mask before this frame.

fn marked(m: &MaskRig) -> bool {
    m.rig.plan.masks_from_model()
}

fn covering(output: PolicyOutput) -> bool {
    matches!(output, PolicyOutput::Covered | PolicyOutput::Holding)
}

/// Face 1 masked at 0 and 33 ms: the first mask of the hold is placed at 0
/// (that plan unmarked), and the plan at 33 is the first marked one.
fn rig_after_the_first_mask() -> MaskRig {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    m.step(0, &[a], &[(1, Fit::Yes)]);
    assert_eq!(m.draw_of(1), Some(FIRST), "premise: masked at 0");
    assert!(!marked(&m), "premise: the first masked frame is unmarked");
    m.step(33, &[a], &[(1, Fit::Yes)]);
    assert!(marked(&m), "premise: the plan after it is marked");
    m
}

/// As `MaskRig::step`, through `Observed::plan` (no pose) instead of
/// `plan_with_poses`.
fn plan_answering(m: &mut MaskRig, millis: u64, tracks: &[FaceTrack], fits: &[(u32, Fit)]) {
    let stamp = m.stamp_at(at(millis));
    let input = m.input(stamp, Ok(tracks));
    let token = m.rig.policy.observe(&input, &m.config, &mut m.rig.plan);
    let targets = token.targets();
    token.plan(Ok(answer(targets, fits)));
}

#[test]
fn the_first_masked_frame_is_unmarked_and_the_next_is_marked() {
    let a = face(1, 40);
    for through_plan in [false, true] {
        let mut m = MaskRig::new();
        let run = |m: &mut MaskRig, millis, fits: &[(u32, Fit)]| {
            if through_plan {
                plan_answering(m, millis, &[a], fits);
            } else {
                m.step(millis, &[a], fits);
            }
        };
        run(&mut m, 0, &[]);
        assert!(!marked(&m), "before any mask ({through_plan})");
        run(&mut m, 33, &[(1, Fit::Yes)]);
        assert_eq!(m.draw_of(1), Some(FIRST), "premise ({through_plan})");
        assert!(!marked(&m), "the first masked frame ({through_plan})");
        run(&mut m, 66, &[(1, Fit::Yes)]);
        assert!(marked(&m), "the frame after it ({through_plan})");
    }
}

#[test]
fn a_confirmed_face_refused_for_ten_live_frames_leaves_every_plan_unmarked() {
    let a = face(1, 40);
    let mut m = MaskRig::new();
    for k in 0..10 {
        let output = m.step(33 * k, &[a], &[(1, Fit::No)]);
        assert!(covering(output), "frame {k}: {output:?}");
        assert_eq!(m.stand(), None, "frame {k}: premise: live");
        assert!(!marked(&m), "frame {k}");
    }
}

/// Face 1 shown masked, face 2 never; face 1 leaves. Returns the rig at
/// the first frame after it whose plan asks no stand (a live plan with no
/// trusted face), within a short grace so face 1 is forgotten quickly.
fn live_without_a_trusted_face() -> (MaskRig, u64) {
    let (a, b) = (face(1, 40), face(2, 300));
    let mut m = MaskRig::with_grace(100);
    m.step(0, &[a, b], &[(1, Fit::Yes)]);
    m.step(33, &[a, b], &[(1, Fit::Yes)]);
    for millis in (66..2000).step_by(33) {
        let output = m.step(millis, &[b], &[]);
        if m.stand().is_none() && covering(output) {
            return (m, millis);
        }
    }
    panic!("no live plan after face 1 left");
}

#[test]
fn the_bit_survives_a_later_live_plan_with_no_trusted_face() {
    let (mut m, at_live) = live_without_a_trusted_face();
    assert!(marked(&m), "the live plan with no trusted face");
    let output = m.step(at_live + 33, &[face(2, 300)], &[]);
    assert!(covering(output), "premise: {output:?}");
    assert!(marked(&m), "the plan after it");
}

#[test]
fn the_bit_survives_the_masked_face_leaving_while_another_stays() {
    let (a, b) = (face(1, 40), face(2, 300));
    let mut m = MaskRig::new();
    m.step(0, &[a, b], &[(1, Fit::Yes)]);
    m.step(33, &[a, b], &[(1, Fit::Yes)]);
    for millis in (66..=1500).step_by(33) {
        let output = m.step(millis, &[b], &[]);
        assert!(covering(output), "at {millis}: {output:?}");
        assert!(marked(&m), "at {millis}");
    }
}

#[test]
fn the_bit_survives_no_person_and_face_not_found_frames() {
    for person in [PersonSignal::Present, PersonSignal::Absent] {
        let mut m = rig_after_the_first_mask();
        m.rig.person = person;
        let mut uncovered = 0;
        for millis in (66..=1500).step_by(33) {
            let output = m.step(millis, &[], &[]);
            let rows = matches!(
                output,
                PolicyOutput::FaceNotFound(_) | PolicyOutput::NoPerson
            );
            uncovered += usize::from(rows);
        }
        assert!(uncovered > 0, "premise: {person:?} gave no such frame");
        let output = m.step(1533, &[face(1, 40)], &[(1, Fit::No)]);
        assert!(covering(output), "premise: {output:?}");
        assert!(marked(&m), "{person:?}");
    }
}

/// A stand needs a face shown masked, which the commit that places the
/// hold's first mask writes: every plan that asks to stand is marked.
#[test]
fn a_stand_implies_the_bit() {
    let (a, b) = (face(1, 40), face(2, 300));
    let mut m = MaskRig::new();
    m.step(0, &[a, b], &[(1, Fit::Yes), (2, Fit::Yes)]);
    let mut stands = 0;
    for millis in (33..=1500).step_by(33) {
        let fits: &[(u32, Fit)] = if millis % 99 == 0 {
            &[(2, Fit::Yes)]
        } else {
            &[]
        };
        m.step(millis, &[a, b], fits);
        if m.stand().is_some() {
            stands += 1;
            assert!(marked(&m), "a stand at {millis} unmarked");
        }
    }
    assert!(stands > 0, "premise: no stand");
}

#[test]
fn plan_without_model_after_the_first_mask_is_unmarked_and_the_next_answered_plan_is_marked() {
    // In the product every route into the unavailable model passes a
    // Neutral or a reset first: this pins the policy's own rule, not a
    // product sequence.
    let a = face(1, 40);
    let mut m = rig_after_the_first_mask();
    plan_with_no_answer(&mut m, 66, &[a], true);
    assert!(!marked(&m), "plan_without_model marked its plan");
    m.step(100, &[a], &[(1, Fit::Yes)]);
    assert!(marked(&m), "the hold's first mask was forgotten");
}

/// After `cause` (at 66 ms, on the rig of the first mask), the first
/// covering plan with face 1 trusted nowhere is unmarked: the hold was
/// dropped, and with it its first mask.
fn assert_the_bit_is_dropped(cause: fn(&mut MaskRig)) {
    let mut m = rig_after_the_first_mask();
    cause(&mut m);
    let a = face(1, 40);
    for millis in (1000..3000).step_by(33) {
        let output = m.step(millis, &[a], &[(1, Fit::No)]);
        if covering(output) {
            assert!(
                !marked(&m),
                "marked at {millis}: the bit outlived the cause"
            );
            return;
        }
    }
    panic!("no covering plan after the cause");
}

#[test]
fn a_model_error_drops_the_first_mask_bit() {
    assert_the_bit_is_dropped(|m| {
        m.run_at(at(66), Ok(&[face(1, 40)]), |_| Err(pose_error()));
    });
}

#[test]
fn a_dropped_token_drops_the_first_mask_bit() {
    assert_the_bit_is_dropped(|m| observe_and_drop(m, 66, &[face(1, 40)], Dropped::AtOnce));
}

#[test]
fn covering_off_then_on_drops_the_first_mask_bit() {
    assert_the_bit_is_dropped(|m| {
        m.rig.covering = Covering::Off;
        m.step(66, &[face(1, 40)], &[]);
        m.rig.covering = Covering::On;
    });
}

#[test]
fn the_other_planner_update_drops_the_first_mask_bit() {
    assert_the_bit_is_dropped(|m| {
        m.update(66, &[face(1, 40)]);
    });
}

#[test]
fn capture_silence_drops_the_first_mask_bit() {
    assert_the_bit_is_dropped(|m| m.rig.policy.capture_silence(&mut m.rig.plan));
}

#[test]
fn reset_drops_the_first_mask_bit() {
    assert_the_bit_is_dropped(|m| m.rig.policy.reset(&mut m.rig.plan));
}

#[test]
fn a_new_generation_drops_the_first_mask_bit() {
    assert_the_bit_is_dropped(|m| m.rig.new_generation());
}

/// The start-up wait follows a first mask only after a reset (or a new
/// generation, above): its neutral frames, then the face: unmarked.
#[test]
fn the_start_up_wait_s_neutral_drops_the_first_mask_bit() {
    assert_the_bit_is_dropped(|m| {
        m.rig.policy.reset(&mut m.rig.plan);
        assert_eq!(m.step(66, &[], &[]), PolicyOutput::Neutral, "premise");
    });
}

#[test]
fn a_neutral_window_drops_the_first_mask_bit() {
    assert_the_bit_is_dropped(|m| {
        assert_eq!(m.step(66, &crowd(), &[]), PolicyOutput::Neutral, "premise");
    });
}

/// The health-mask style's own plan (`fill_masked`) reads the tracker's
/// bit for a detection under its start bar as `fill` does (#38).
#[test]
fn the_hold_plan_is_not_for_freeze_within_the_grace_of_an_unreported_low() {
    let mut m = MaskRig::new();
    let faces = [face(1, 100)];
    m.rig.unreported_low = true;
    assert_eq!(m.step(0, &faces, &[]), PolicyOutput::Covered);
    assert!(!m.rig.plan.may_freeze(), "the frame with the bit");
    m.rig.unreported_low = false;
    assert_eq!(m.step(500, &faces, &[]), PolicyOutput::Covered);
    assert!(!m.rig.plan.may_freeze(), "at the end of the grace");
    assert_eq!(m.step(501, &faces, &[]), PolicyOutput::Covered);
    assert!(m.rig.plan.may_freeze(), "past the grace");
}
