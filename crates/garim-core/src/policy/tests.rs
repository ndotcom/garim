// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the cover policy: one per row and rule of the A1a design, and
//! property tests over random frame sequences. All inputs are synthetic and
//! every time is a stamp; nothing sleeps.

use super::*;
use crate::error::{CaptureErrorKind, Recovery, Stage};
use crate::frame::{Frame, FrameBuffer, FrameSize, PixelFormat};
use crate::output::{OutputLoan, compose};
use crate::test_support::{FakeCover, fixed_generation};
use crate::track::{FaceLandmarks, LandmarkPoint};
use proptest::prelude::*;
use std::collections::{HashMap, HashSet};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 480;
const GRACE: u64 = 500;

const SETTINGS: [FaceLostSetting; 4] = [
    FaceLostSetting::StrongBlur,
    FaceLostSetting::WholeFrameCover,
    FaceLostSetting::ShowAsIs,
    FaceLostSetting::Freeze,
];

const MARGINS: [CoverMargin; 3] = [
    CoverMargin::Snug,
    CoverMargin::Generous,
    CoverMargin::VeryGenerous,
];

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

fn rect(x: i32, y: i32, width: u32, height: u32) -> PixelRect {
    PixelRect {
        x,
        y,
        width,
        height,
    }
}

/// A 40x40 face box with its top-left corner at (`x`, 100).
fn face_at(x: i32) -> PixelRect {
    rect(x, 100, 40, 40)
}

fn landmarks() -> FaceLandmarks {
    let point = LandmarkPoint { x: 1, y: 1 };
    FaceLandmarks {
        right_eye: point,
        left_eye: point,
        nose_tip: point,
        mouth_right: point,
        mouth_left: point,
    }
}

fn seen(id: u32, rect: PixelRect) -> FaceTrack {
    FaceTrack::new(TrackId(id), rect, 0.9, Observation::Detected(landmarks())).unwrap()
}

fn predicted(id: u32, rect: PixelRect, lost_ms: u64) -> FaceTrack {
    let lost_for = Duration::from_millis(lost_ms);
    FaceTrack::new(TrackId(id), rect, 0.5, Observation::Predicted { lost_for }).unwrap()
}

/// Whether `outer` holds every pixel of `inner`.
fn contains(outer: PixelRect, inner: PixelRect) -> bool {
    let (ox, oy, ix, iy) = (
        i64::from(outer.x),
        i64::from(outer.y),
        i64::from(inner.x),
        i64::from(inner.y),
    );
    ox <= ix
        && oy <= iy
        && ox + i64::from(outer.width) >= ix + i64::from(inner.width)
        && oy + i64::from(outer.height) >= iy + i64::from(inner.height)
}

/// A policy, its plan and a frame to stamp, with the settings of the next
/// frame.
struct Rig {
    buffer: FrameBuffer,
    policy: CoverPolicy,
    plan: CoverPlan,
    generation: u64,
    sequence: u64,
    person: PersonSignal,
    face_lost: FaceLostSetting,
    margin: CoverMargin,
    covering: Covering,
}

impl Rig {
    fn new() -> Rig {
        Rig::sized(WIDTH, HEIGHT)
    }

    fn sized(width: u32, height: u32) -> Rig {
        let size = FrameSize::new(width, height).unwrap();
        Rig {
            buffer: FrameBuffer::new(PixelFormat::Bgra8, size).unwrap(),
            policy: CoverPolicy::new(),
            plan: CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS),
            generation: 1,
            sequence: 0,
            person: PersonSignal::Unknown,
            face_lost: FaceLostSetting::default(),
            margin: CoverMargin::default(),
            covering: Covering::On,
        }
    }

    fn stamp(&mut self, millis: u64) -> FrameStamp {
        self.sequence += 1;
        let generation = fixed_generation(self.generation);
        self.buffer
            .frame(generation, self.sequence, at(millis))
            .stamp()
    }

    fn new_generation(&mut self) {
        self.generation += 1;
        self.sequence = 0;
    }

    fn feed(&mut self, millis: u64, inference: Result<&[FaceTrack], StageError>) -> PolicyOutput {
        let input = PolicyInput {
            stamp: self.stamp(millis),
            inference,
            person: self.person,
            face_lost: self.face_lost,
            margin: self.margin,
            covering: self.covering,
        };
        let output = self
            .policy
            .update(&input, &PolicyConfig::default(), &mut self.plan);
        assert_eq!(output, self.plan.policy());
        assert_eq!(self.plan.stamp(), Some(input.stamp));
        output
    }

    fn step(&mut self, millis: u64, tracks: &[FaceTrack]) -> PolicyOutput {
        self.feed(millis, Ok(tracks))
    }

    fn rects(&self) -> Vec<PixelRect> {
        self.plan.regions().iter().map(CoverRegion::rect).collect()
    }

    /// The plan has a region of track `id` holding the clipped `inner`.
    fn covers(&self, inner: PixelRect) -> bool {
        let Some(inner) = inner.clamped_to(self.buffer.size()) else {
            return true;
        };
        self.rects().iter().any(|r| contains(*r, inner))
    }

    /// The records as (track, last box, last detection), the per-frame
    /// report left out.
    fn records(&self) -> Vec<(Option<TrackId>, PixelRect, CaptureTime)> {
        let faces = self.policy.faces.iter().flatten();
        faces
            .map(|f| (f.track, f.last_box, f.last_detected))
            .collect()
    }
}

/// The region of `face` under `margin`, clipped to the 640x480 frame.
fn clipped(region: PixelRect) -> PixelRect {
    region
        .clamped_to(FrameSize::new(WIDTH, HEIGHT).unwrap())
        .unwrap()
}

#[test]
fn starts_neutral_before_the_first_processed_frame() {
    let mut rig = Rig::new();
    assert_eq!(rig.plan.policy(), PolicyOutput::Neutral);
    assert_eq!(rig.step(0, &[]), PolicyOutput::Neutral);
    assert!(rig.rects().is_empty());
}

#[test]
fn start_up_without_a_face_waits_one_grace_period() {
    let mut rig = Rig::new();
    assert_eq!(rig.step(0, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.step(GRACE, &[]), PolicyOutput::Neutral);
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(GRACE + 1, &[]), lost);
}

#[test]
fn start_up_with_a_detected_face_is_covered_at_once() {
    let mut rig = Rig::new();
    assert_eq!(rig.step(0, &[seen(1, face_at(100))]), PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 1);
}

#[test]
fn a_detected_face_is_covered_with_its_margin_region() {
    let face = rect(100, 100, 50, 50);
    let expected = [
        (CoverMargin::Snug, rect(95, 95, 60, 60)),
        (CoverMargin::Generous, rect(85, 85, 80, 80)),
        (CoverMargin::VeryGenerous, rect(75, 75, 100, 100)),
    ];
    for (margin, region) in expected {
        let mut rig = Rig::new();
        rig.margin = margin;
        assert_eq!(rig.step(0, &[seen(1, face)]), PolicyOutput::Covered);
        assert_eq!(rig.rects(), [region], "{margin:?}");
    }
}

#[test]
fn a_detected_face_is_covered_whatever_the_person_signal() {
    for person in [
        PersonSignal::Present,
        PersonSignal::Absent,
        PersonSignal::Unknown,
    ] {
        let mut rig = Rig::new();
        rig.person = person;
        assert_eq!(rig.step(0, &[]), PolicyOutput::Neutral);
        let output = rig.step(GRACE * 3, &[seen(1, face_at(100))]);
        assert_eq!(output, PolicyOutput::Covered, "{person:?}");
        assert!(rig.covers(face_at(100)));
    }
}

#[test]
fn brief_loss_holds_the_cover_until_the_grace_period_ends() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    assert_eq!(rig.step(100, &[]), PolicyOutput::Holding);
    assert!(rig.covers(face_at(100)));
    assert_eq!(rig.step(400, &[]), PolicyOutput::Holding);
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(GRACE + 1, &[]), lost);
    assert!(rig.rects().is_empty());
}

#[test]
fn a_face_lost_for_exactly_the_grace_period_is_still_held() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    assert_eq!(rig.step(GRACE, &[]), PolicyOutput::Holding);
    assert_ne!(rig.step(GRACE + 1, &[]), PolicyOutput::Holding);
}

#[test]
fn holding_ends_at_the_grace_period_whatever_the_frame_rate() {
    // 5, 7.7, 15, 30 and 60 frames per second.
    for interval in [200, 130, 66, 33, 16] {
        let mut rig = Rig::new();
        rig.step(0, &[seen(1, face_at(100))]);
        let mut time = interval;
        while time <= GRACE {
            assert_eq!(rig.step(time, &[]), PolicyOutput::Holding, "{interval}");
            time += interval;
        }
        let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        assert_eq!(rig.step(time, &[]), lost, "{interval} ms at {time} ms");
    }
}

#[test]
fn held_region_reaches_the_planned_distance_for_each_margin() {
    // 1.1, 1.1 and 1.5 of the 40 px box on each side.
    let expected = [
        (CoverMargin::Snug, rect(156, 156, 128, 128)),
        (CoverMargin::Generous, rect(156, 156, 128, 128)),
        (CoverMargin::VeryGenerous, rect(140, 140, 160, 160)),
    ];
    for (margin, region) in expected {
        let mut rig = Rig::new();
        rig.margin = margin;
        rig.step(0, &[seen(1, rect(200, 200, 40, 40))]);
        assert_eq!(rig.step(100, &[]), PolicyOutput::Holding);
        assert_eq!(rig.rects(), [region], "{margin:?}");
    }
}

#[test]
fn held_regions_carry_no_landmarks_and_detected_regions_carry_their_track() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100)), seen(2, face_at(400))]);
    assert_eq!(
        rig.step(100, &[seen(2, face_at(400))]),
        PolicyOutput::Holding
    );
    let regions: Vec<_> = rig
        .plan
        .regions()
        .iter()
        .map(|r| (r.track(), r.landmarks().is_some()))
        .collect();
    assert_eq!(regions.len(), 2);
    assert!(regions.contains(&(Some(TrackId(1)), false)));
    assert!(regions.contains(&(Some(TrackId(2)), true)));
}

#[test]
fn loss_past_the_grace_period_follows_each_face_lost_setting() {
    for setting in SETTINGS {
        let mut rig = Rig::new();
        rig.face_lost = setting;
        rig.step(0, &[seen(1, face_at(100))]);
        let output = rig.step(GRACE + 100, &[]);
        assert_eq!(output, PolicyOutput::FaceNotFound(setting));
        assert!(rig.rects().is_empty(), "{setting:?}");
    }
}

/// The freeze needs no logic of the policy's: it passes through as any
/// other setting, and the cover judges the kept frame's age.
#[test]
fn a_lost_face_is_decided_as_the_freeze_when_the_setting_says_so() {
    let mut rig = Rig::new();
    rig.face_lost = FaceLostSetting::Freeze;
    rig.step(0, &[seen(1, face_at(100))]);
    assert_eq!(rig.step(GRACE, &[]), PolicyOutput::Holding);
    let output = rig.step(GRACE + 100, &[]);
    assert_eq!(output, PolicyOutput::FaceNotFound(FaceLostSetting::Freeze));
    assert!(rig.rects().is_empty());
}

#[test]
fn absent_person_with_no_face_and_nothing_held_passes_through_as_no_person() {
    let mut rig = Rig::new();
    rig.person = PersonSignal::Absent;
    assert_eq!(rig.step(0, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.step(GRACE + 1, &[]), PolicyOutput::NoPerson);
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    rig.person = PersonSignal::Absent;
    assert_eq!(rig.step(GRACE + 1, &[]), PolicyOutput::NoPerson);
}

#[test]
fn absent_while_holding_waits_for_the_grace_period() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    rig.person = PersonSignal::Absent;
    assert_eq!(rig.step(300, &[]), PolicyOutput::Holding);
    assert!(rig.covers(face_at(100)));
    assert_eq!(rig.step(GRACE + 1, &[]), PolicyOutput::NoPerson);
}

#[test]
fn policy_follows_cover_policy_when_model_returns_nothing() {
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    // R2, then R3, then R4.
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    assert_eq!(rig.step(200, &[]), PolicyOutput::Holding);
    assert_eq!(rig.step(700, &[]), lost);
    rig.person = PersonSignal::Absent;
    assert_eq!(rig.step(800, &[]), PolicyOutput::NoPerson);
    // R6: one face remembered, the other held.
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(50)), seen(2, face_at(400))]);
    rig.step(400, &[seen(2, face_at(400))]);
    assert_eq!(rig.step(600, &[]), PolicyOutput::Holding);
    assert_eq!(rig.rects().len(), 2);
    // R9 once the start-up window has passed.
    let mut rig = Rig::new();
    rig.step(0, &[]);
    assert_eq!(rig.step(GRACE + 1, &[]), lost);
}

fn all_stages() -> Vec<Stage> {
    let kinds = [
        CaptureErrorKind::Permission,
        CaptureErrorKind::NoCamera,
        CaptureErrorKind::NotFound,
        CaptureErrorKind::Busy,
        CaptureErrorKind::FormatNotOffered,
        CaptureErrorKind::Timeout,
        CaptureErrorKind::Other,
    ];
    let mut stages: Vec<_> = kinds.into_iter().map(Stage::Capture).collect();
    stages.extend([
        Stage::Detect,
        Stage::Track,
        Stage::Segment,
        Stage::Pose,
        Stage::Render,
        Stage::Output,
    ]);
    stages
}

/// `all_stages()` is a list written by hand; the tests that walk it would
/// still pass if it lost a kind.
#[test]
fn all_stages_names_every_capture_kind() {
    // Exhaustive, so a new kind does not compile until it has an index.
    let index = |kind| match kind {
        CaptureErrorKind::Permission => 0,
        CaptureErrorKind::NoCamera => 1,
        CaptureErrorKind::NotFound => 2,
        CaptureErrorKind::Busy => 3,
        CaptureErrorKind::FormatNotOffered => 4,
        CaptureErrorKind::Timeout => 5,
        CaptureErrorKind::Other => 6,
    };
    let mut seen = [false; 7];
    for stage in all_stages() {
        if let Stage::Capture(kind) = stage {
            seen[index(kind)] = true;
        }
    }
    assert_eq!(seen, [true; 7]);
}

const RECOVERIES: [Recovery; 5] = [
    Recovery::Retry,
    Recovery::Restart,
    Recovery::WaitForUser,
    Recovery::WaitForDevice,
    Recovery::Fatal,
];

#[test]
fn policy_sends_neutral_frame_when_model_errors_or_times_out() {
    for stage in all_stages() {
        for recovery in RECOVERIES {
            let error = StageError { stage, recovery };
            // Right after a `NoPerson` frame with a face remembered.
            let mut rig = Rig::new();
            rig.step(0, &[seen(1, face_at(100))]);
            rig.person = PersonSignal::Absent;
            assert_eq!(rig.step(GRACE + 100, &[]), PolicyOutput::NoPerson);
            let before = rig.records();
            assert_eq!(rig.feed(GRACE + 110, Err(error)), PolicyOutput::Neutral);
            assert!(rig.rects().is_empty());
            assert_eq!(rig.records(), before, "{error:?}");
            // Mid-`Covered`: the face is still held afterwards, except that a
            // tracker error keeps the frames neutral for one grace period
            // (ADR-0004).
            let mut rig = Rig::new();
            rig.step(0, &[seen(1, face_at(100))]);
            let before = rig.records();
            assert_eq!(rig.feed(10, Err(error)), PolicyOutput::Neutral);
            assert_eq!(rig.records(), before, "{error:?}");
            let after = if stage == Stage::Track {
                PolicyOutput::Neutral
            } else {
                PolicyOutput::Holding
            };
            assert_eq!(rig.step(20, &[]), after, "{error:?}");
        }
    }
}

#[test]
fn a_new_capture_generation_forgets_everything_held_and_starts_neutral() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    rig.new_generation();
    assert_eq!(rig.step(100, &[]), PolicyOutput::Neutral);
    assert!(rig.records().is_empty());
    assert_eq!(rig.step(100 + GRACE, &[]), PolicyOutput::Neutral);
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(101 + GRACE, &[]), lost);
}

#[test]
fn reset_returns_to_start_up() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    rig.policy.reset(&mut rig.plan);
    assert!(rig.records().is_empty());
    assert_eq!(rig.step(100, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.step(100 + GRACE, &[]), PolicyOutput::Neutral);
}

#[test]
fn reset_neutralises_the_callers_plan() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    let stamp = rig.plan.stamp();
    rig.policy.reset(&mut rig.plan);
    assert_eq!(rig.plan.policy(), PolicyOutput::Neutral);
    assert_eq!(rig.plan.stamp(), stamp);
    assert!(rig.rects().is_empty());
    // A later frame of the same generation composed against that plan.
    let size = FrameSize::new(WIDTH, HEIGHT).unwrap();
    let mut slot = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let input = rig.buffer.frame(fixed_generation(1), 2, at(10));
    let loan = OutputLoan::new(slot.frame_mut());
    let config = PolicyConfig::default();
    let output = compose(input, &rig.plan, &config, &mut FakeCover::marker(), loan);
    assert!(output.is_neutral());
    // A plan never begun stays never begun.
    let mut plan = CoverPlan::new();
    CoverPolicy::new().reset(&mut plan);
    assert_eq!((plan.stamp(), plan.policy()), (None, PolicyOutput::Neutral));
}

#[test]
fn capture_time_going_backwards_sends_neutral_and_changes_no_record() {
    let mut rig = Rig::new();
    rig.step(1000, &[seen(1, face_at(100))]);
    let before = rig.records();
    let backwards = rig.step(900, &[seen(1, face_at(100))]);
    assert_eq!(backwards, PolicyOutput::Neutral);
    assert!(rig.rects().is_empty());
    assert_eq!(rig.records(), before);
}

#[test]
fn a_face_seen_before_time_went_backwards_is_still_held() {
    let mut rig = Rig::new();
    rig.face_lost = FaceLostSetting::ShowAsIs;
    rig.step(1000, &[seen(1, face_at(100))]);
    rig.step(900, &[seen(1, face_at(100))]);
    assert_eq!(rig.step(1000, &[]), PolicyOutput::Holding);
    assert!(rig.covers(face_at(100)));
}

#[test]
fn time_going_backwards_stays_neutral_until_time_catches_up() {
    let mut rig = Rig::new();
    let face = [seen(1, face_at(100))];
    assert_eq!(rig.step(1000, &face), PolicyOutput::Covered);
    assert_eq!(rig.step(900, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(950, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(1000, &face), PolicyOutput::Covered);
}

#[test]
fn capture_time_equal_to_the_last_frame_is_accepted() {
    let mut rig = Rig::new();
    rig.step(100, &[seen(1, face_at(100))]);
    assert_eq!(
        rig.step(100, &[seen(1, face_at(100))]),
        PolicyOutput::Covered
    );
}

/// `count` detected 4x4 faces on a grid 40 px apart, ids from `first`.
fn grid(first: u32, count: u32) -> Vec<FaceTrack> {
    (first..first + count)
        .map(|id| {
            let (column, row) = (id % 16, id / 16);
            let x = i32::try_from(column * 40).unwrap();
            let y = i32::try_from(row * 40).unwrap();
            seen(id, rect(x, y, 4, 4))
        })
        .collect()
}

#[test]
fn more_tracks_than_capacity_send_neutral_and_keep_the_records() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(100, face_at(500))]);
    let before = rig.records();
    let crowd = grid(0, 33);
    assert_eq!(rig.step(10, &crowd), PolicyOutput::Neutral);
    assert_eq!(rig.records(), before);
    // Neutral for one grace period, the face still recorded meanwhile.
    assert_eq!(
        rig.step(20, &[seen(100, face_at(500))]),
        PolicyOutput::Neutral
    );
    assert_eq!(rig.step(10 + GRACE + 1, &[]), PolicyOutput::Holding);
    assert!(rig.covers(face_at(500)));
    assert_eq!(
        rig.step(10 + GRACE + 2, &crowd[..32]),
        PolicyOutput::Holding
    );
    assert_eq!(rig.rects().len(), 33);
}

#[test]
fn repeated_track_ids_send_neutral_and_keep_the_records() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    let before = rig.records();
    let twins = [seen(1, face_at(100)), seen(1, face_at(400))];
    assert_eq!(rig.step(10, &twins), PolicyOutput::Neutral);
    assert_eq!(rig.records(), before);
}

#[test]
fn a_predicted_track_never_detected_is_held_from_its_lost_for() {
    let mut rig = Rig::new();
    let face = face_at(100);
    assert_eq!(
        rig.step(1000, &[predicted(1, face, 300)]),
        PolicyOutput::Holding
    );
    assert!(rig.covers(face));
    assert_eq!(
        rig.step(1200, &[predicted(1, face, 500)]),
        PolicyOutput::Holding
    );
    // Past the grace, but inside the start-up window that began at 1000 ms.
    let stale = [predicted(1, face, 501)];
    assert_eq!(rig.step(1201, &stale), PolicyOutput::Neutral);
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(1001 + GRACE, &stale), lost);
}

#[test]
fn a_track_dropped_by_the_tracker_within_the_grace_is_still_held() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    assert_eq!(
        rig.step(100, &[predicted(1, face_at(110), 100)]),
        PolicyOutput::Holding
    );
    assert_eq!(rig.step(200, &[]), PolicyOutput::Holding);
    assert!(rig.covers(face_at(100)));
    assert_ne!(rig.step(GRACE + 1, &[]), PolicyOutput::Holding);
}

#[test]
fn a_setting_change_takes_effect_on_the_next_frame() {
    let mut rig = Rig::new();
    rig.margin = CoverMargin::Snug;
    rig.step(0, &[seen(1, rect(200, 200, 40, 40))]);
    rig.step(100, &[]);
    assert_eq!(rig.rects(), [rect(156, 156, 128, 128)]);
    rig.margin = CoverMargin::VeryGenerous;
    assert_eq!(rig.step(200, &[]), PolicyOutput::Holding);
    assert_eq!(rig.rects(), [rect(140, 140, 160, 160)]);
    let blur = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(GRACE + 1, &[]), blur);
    rig.face_lost = FaceLostSetting::ShowAsIs;
    let bare = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
    assert_eq!(rig.step(GRACE + 2, &[]), bare);
}

#[test]
fn one_face_lost_among_several_is_held_while_the_others_stay_covered() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(50)), seen(2, face_at(400))]);
    assert_eq!(
        rig.step(100, &[seen(2, face_at(400))]),
        PolicyOutput::Holding
    );
    assert!(rig.covers(face_at(50)));
    assert!(rig.covers(face_at(400)));
}

#[test]
fn a_held_region_contains_the_last_detected_region() {
    for margin in MARGINS {
        let mut rig = Rig::new();
        rig.margin = margin;
        rig.step(0, &[seen(1, face_at(300))]);
        let detected = rig.rects()[0];
        rig.step(100, &[]);
        assert!(contains(rig.rects()[0], detected), "{margin:?}");
    }
}

#[test]
fn a_covered_plan_whose_regions_all_fall_outside_the_frame_sends_neutral() {
    let mut rig = Rig::new();
    let outside = rect(-1000, -1000, 40, 40);
    assert_eq!(rig.step(0, &[seen(1, outside)]), PolicyOutput::Neutral);
}

#[test]
fn a_holding_plan_whose_regions_all_fall_outside_the_frame_sends_neutral() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, rect(-1000, -1000, 40, 40))]);
    assert_eq!(rig.step(100, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.records().len(), 1);
}

#[test]
fn each_adr_0004_row_for_each_setting() {
    for setting in SETTINGS {
        let mut rig = Rig::new();
        rig.face_lost = setting;
        // Start-up: neutral.
        assert_eq!(rig.step(0, &[]), PolicyOutput::Neutral);
        // Face found: covered.
        assert_eq!(
            rig.step(10, &[seen(1, face_at(100))]),
            PolicyOutput::Covered
        );
        // Briefly lost: held.
        assert_eq!(rig.step(200, &[]), PolicyOutput::Holding);
        // Person present, face not found after the grace period: the setting.
        rig.person = PersonSignal::Present;
        assert_eq!(rig.step(600, &[]), PolicyOutput::FaceNotFound(setting));
        // Nobody in the picture: pass-through.
        rig.person = PersonSignal::Absent;
        assert_eq!(rig.step(700, &[]), PolicyOutput::NoPerson);
        // Pipeline error: neutral.
        let error = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Retry,
        };
        assert_eq!(rig.feed(800, Err(error)), PolicyOutput::Neutral);
    }
}

#[test]
fn a_held_face_survives_an_inference_error_after_its_track_is_dropped() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    assert_eq!(rig.step(100, &[]), PolicyOutput::Holding);
    // Not the tracker's error, after which the next frames stay neutral.
    let error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    assert_eq!(rig.feed(200, Err(error)), PolicyOutput::Neutral);
    assert_eq!(rig.step(300, &[]), PolicyOutput::Holding);
    assert!(rig.covers(face_at(100)));
}

/// A rig with face 1 at x = 50 remembered (lost past the grace period).
fn rig_with_a_remembered_face() -> Rig {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(50))]);
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(GRACE + 100, &[]), lost);
    rig
}

/// After face 2 is detected far from face 1, both are covered (R6).
fn assert_still_remembered(rig: &mut Rig, millis: u64) {
    assert_eq!(
        rig.step(millis, &[seen(2, face_at(450))]),
        PolicyOutput::Covered
    );
    assert_eq!(rig.rects().len(), 2);
    assert!(rig.covers(face_at(50)));
}

#[test]
fn a_remembered_loss_survives_an_inference_error() {
    let mut rig = rig_with_a_remembered_face();
    let error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Restart,
    };
    assert_eq!(rig.feed(700, Err(error)), PolicyOutput::Neutral);
    assert_still_remembered(&mut rig, 800);
}

#[test]
fn a_remembered_loss_survives_an_absent_frame() {
    let mut rig = rig_with_a_remembered_face();
    rig.person = PersonSignal::Absent;
    assert_eq!(rig.step(700, &[]), PolicyOutput::NoPerson);
    rig.person = PersonSignal::Unknown;
    assert_still_remembered(&mut rig, 800);
}

#[test]
fn a_remembered_loss_survives_time_going_backwards() {
    let mut rig = rig_with_a_remembered_face();
    assert_eq!(rig.step(GRACE, &[]), PolicyOutput::Neutral);
    assert_still_remembered(&mut rig, 800);
}

#[test]
fn a_remembered_loss_ends_when_a_face_is_detected_at_its_position() {
    let mut rig = rig_with_a_remembered_face();
    assert_eq!(
        rig.step(700, &[seen(5, face_at(60))]),
        PolicyOutput::Covered
    );
    assert_eq!(rig.rects().len(), 1);
    assert_eq!(rig.records().len(), 1);
}

#[test]
fn a_face_detected_elsewhere_does_not_end_a_remembered_loss() {
    let mut rig = rig_with_a_remembered_face();
    assert_still_remembered(&mut rig, 700);
    assert_still_remembered(&mut rig, 800);
}

#[test]
fn a_remembered_loss_ends_on_a_new_capture_generation() {
    let mut rig = rig_with_a_remembered_face();
    rig.new_generation();
    assert_eq!(
        rig.step(700, &[seen(2, face_at(450))]),
        PolicyOutput::Covered
    );
    assert_eq!(rig.rects().len(), 1);
}

#[test]
fn a_reused_track_id_does_not_end_a_remembered_loss() {
    let mut rig = rig_with_a_remembered_face();
    assert_eq!(
        rig.step(700, &[seen(1, face_at(450))]),
        PolicyOutput::Covered
    );
    assert_eq!(rig.rects().len(), 2);
    assert!(rig.covers(face_at(50)));
    assert_eq!(
        rig.step(800, &[seen(1, face_at(450))]),
        PolicyOutput::Covered
    );
    assert_eq!(rig.rects().len(), 2);
    assert!(rig.covers(face_at(50)));
}

#[test]
fn a_lost_face_among_several_keeps_its_region_covered_under_every_setting() {
    for setting in SETTINGS {
        let mut rig = Rig::new();
        rig.face_lost = setting;
        rig.step(0, &[seen(1, face_at(50)), seen(2, face_at(450))]);
        let output = rig.step(GRACE + 100, &[seen(2, face_at(450))]);
        assert_eq!(output, PolicyOutput::Covered, "{setting:?}");
        assert_eq!(rig.rects().len(), 2);
        let remembered = held_region_for(face_at(50), None, rig.margin);
        assert!(rig.rects().contains(&clipped(remembered)), "{setting:?}");
    }
}

#[test]
fn held_and_remembered_faces_without_a_detection_stay_covered_under_every_setting() {
    for setting in SETTINGS {
        let mut rig = Rig::new();
        rig.face_lost = setting;
        rig.step(0, &[seen(1, face_at(50)), seen(2, face_at(450))]);
        rig.step(400, &[seen(2, face_at(450))]);
        assert_eq!(rig.step(600, &[]), PolicyOutput::Holding, "{setting:?}");
        assert_eq!(rig.rects().len(), 2);
        assert!(rig.covers(face_at(50)) && rig.covers(face_at(450)));
    }
}

#[test]
fn when_no_face_is_left_the_frame_follows_the_setting() {
    for setting in SETTINGS {
        let mut rig = Rig::new();
        rig.face_lost = setting;
        rig.step(0, &[seen(1, face_at(50)), seen(2, face_at(450))]);
        rig.step(600, &[seen(2, face_at(450))]);
        assert_eq!(rig.step(1200, &[]), PolicyOutput::FaceNotFound(setting));
        assert!(rig.rects().is_empty());
        rig.person = PersonSignal::Absent;
        assert_eq!(rig.step(1300, &[]), PolicyOutput::NoPerson);
    }
}

/// A rig whose 64 records are full: ids 0..32 remembered, ids 32..63
/// detected at 700 ms and id 63 held since 600 ms.
fn rig_with_a_full_table() -> (Rig, Vec<FaceTrack>) {
    let mut rig = Rig::new();
    assert_eq!(rig.step(0, &grid(0, 32)), PolicyOutput::Covered);
    let second = grid(32, 32);
    assert_eq!(rig.step(600, &second), PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 64);
    let staying = second[..31].to_vec();
    assert_eq!(rig.step(700, &staying), PolicyOutput::Holding);
    assert_eq!(rig.records().len(), 64);
    (rig, staying)
}

#[test]
fn remembered_losses_beyond_capacity_send_neutral() {
    let (mut rig, staying) = rig_with_a_full_table();
    let before = rig.records();
    let mut with_newcomer = staying.clone();
    with_newcomer.push(seen(100, rect(600, 440, 4, 4)));
    assert_eq!(rig.step(800, &with_newcomer), PolicyOutput::Neutral);
    assert_eq!(rig.records(), before);
    assert_eq!(rig.step(900, &with_newcomer), PolicyOutput::Neutral);
    // Without the newcomer, after the neutral window, every region is still
    // covered.
    assert_eq!(rig.step(900 + GRACE, &staying), PolicyOutput::Neutral);
    assert_eq!(rig.step(901 + GRACE, &staying), PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 64);
}

#[test]
fn a_new_generation_frees_a_full_table() {
    let (mut rig, _) = rig_with_a_full_table();
    rig.new_generation();
    let newcomer = [seen(100, rect(600, 440, 4, 4))];
    assert_eq!(rig.step(800, &newcomer), PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 1);
}

#[test]
fn a_full_table_frees_a_remembered_region_hit_by_the_new_track_before_refusing_it() {
    let (mut rig, staying) = rig_with_a_full_table();
    let mut with_returner = staying;
    // Face 0 comes back at its own position under a new id.
    with_returner.push(seen(100, rect(0, 0, 4, 4)));
    assert_eq!(rig.step(800, &with_returner), PolicyOutput::Holding);
    assert_eq!(rig.rects().len(), 64);
    assert_eq!(rig.records().len(), 64);
}

// Geometry properties.

fn any_rect() -> impl Strategy<Value = PixelRect> {
    (any::<i32>(), any::<i32>(), any::<u32>(), any::<u32>())
        .prop_map(|(x, y, width, height)| rect(x, y, width, height))
}

/// Rectangles inside any real frame: positions and sizes far from the
/// integer limits.
fn frame_rect() -> impl Strategy<Value = PixelRect> {
    (
        -100_000..100_000_i32,
        -100_000..100_000_i32,
        0..20_000_u32,
        0..20_000_u32,
    )
        .prop_map(|(x, y, width, height)| rect(x, y, width, height))
}

fn any_margin() -> impl Strategy<Value = CoverMargin> {
    prop::sample::select(MARGINS.to_vec())
}

proptest! {
    #[test]
    fn cover_region_contains_the_face_box_for_every_margin(
        face in any_rect(), margin in any_margin(),
    ) {
        prop_assert!(contains(cover_region_for(face, margin), face));
    }

    #[test]
    fn held_region_contains_the_detected_region_for_every_margin_and_predicted_box(
        face in frame_rect(), predicted in prop::option::of(frame_rect()), margin in any_margin(),
    ) {
        let held = held_region_for(face, predicted, margin);
        // An empty face box has no pixel to leave uncovered, while `contains`
        // compares edges and so rejects an empty box placed elsewhere (CI run
        // 46533490530).
        prop_assert!(face.is_empty() || contains(held, cover_region_for(face, margin)));
        if let Some(p) = predicted.filter(|p| !p.is_empty()) {
            prop_assert!(contains(held, cover_region_for(p, margin)));
        }
    }

    #[test]
    fn holding_region_contains_the_detected_region_for_the_whole_grace(
        face in (-20..70_i32, -20..50_i32, 2..40_u32, 2..40_u32),
        later in prop::collection::vec(
            (1..=GRACE, any_margin(), prop::option::of(frame_rect())), 1..6),
        first_margin in any_margin(),
    ) {
        let face = rect(face.0, face.1, face.2, face.3);
        let mut rig = Rig::sized(SMALL_WIDTH, SMALL_HEIGHT);
        rig.margin = first_margin;
        rig.step(0, &[seen(1, face)]);
        let mut times: Vec<_> = later;
        times.sort_by_key(|(time, _, _)| *time);
        for (time, margin, prediction) in times {
            rig.margin = margin;
            let tracks: Vec<_> = prediction.map(|p| predicted(1, p, time)).into_iter().collect();
            let output = rig.step(time, &tracks);
            let wanted = cover_region_for(face, margin);
            if wanted.clamped_to(rig.buffer.size()).is_some() {
                prop_assert_eq!(output, PolicyOutput::Holding);
                prop_assert!(rig.covers(wanted));
            }
        }
    }
}

// Sequence properties. Random boxes are drawn in the top-left 64x48, so
// they often overlap and often leave a small frame. Table frames put tiny
// faces with ids of their own on a grid across a 256x96 frame, 16 px apart
// so no detection there ends another cell's remembered record: remembered
// records accumulate and the table fills (C2).

const SMALL_WIDTH: u32 = 64;
const SMALL_HEIGHT: u32 = 48;
const TABLE_WIDTH: u32 = 256;
const TABLE_HEIGHT: u32 = 96;
/// Cells of the table grid: three batches of 32, more than the 64 records.
const TABLE_CELLS: u32 = 96;

#[derive(Clone, Debug)]
struct Draw {
    id: u32,
    rect: PixelRect,
    lost_for: Option<u64>,
    /// The tracker's confirmation of the track.
    confirmed: bool,
}

#[derive(Clone, Debug)]
enum Event {
    Frame {
        step: i64,
        draws: Vec<Draw>,
        person: PersonSignal,
        face_lost: FaceLostSetting,
        margin: CoverMargin,
    },
    /// 30 to 40 tracks with repeated ids, so that C1, C2 and the neutral
    /// window are reached.
    Crowd(i64, Vec<Draw>),
    /// The first `count` cells of batch `batch` (0 to 2) of the table grid,
    /// detected, with unique ids.
    Table {
        step: i64,
        batch: u32,
        count: u32,
    },
    Error(i64),
    NewGeneration,
}

fn draw() -> impl Strategy<Value = Draw> {
    draw_with_ids(6)
}

fn draw_with_ids(ids: u32) -> impl Strategy<Value = Draw> {
    let lost = prop_oneof![Just(None), (0..2000_u64).prop_map(Some)];
    let place = (-10..70_i32, -10..55_i32, 0..30_u32, 0..30_u32);
    (0..ids, place, lost, any::<bool>()).prop_map(
        |(id, (x, y, width, height), lost_for, confirmed)| Draw {
            id,
            rect: rect(x, y, width, height),
            lost_for,
            confirmed,
        },
    )
}

/// The events of every sequence property, table frames included.
fn event() -> impl Strategy<Value = Event> {
    let table = (-50..700_i64, 0..3_u32, 20..=32_u32)
        .prop_map(|(step, batch, count)| Event::Table { step, batch, count });
    prop_oneof![3 => small_event(), 1 => table]
}

fn small_event() -> impl Strategy<Value = Event> {
    let person = prop::sample::select(vec![
        PersonSignal::Present,
        PersonSignal::Absent,
        PersonSignal::Unknown,
    ]);
    let frame = (
        -50..300_i64,
        prop::collection::vec(draw(), 0..5),
        person,
        prop::sample::select(SETTINGS.to_vec()),
        any_margin(),
    )
        .prop_map(|(step, draws, person, face_lost, margin)| Event::Frame {
            step,
            draws,
            person,
            face_lost,
            margin,
        });
    prop_oneof![
        8 => frame,
        1 => (-50..300_i64, prop::collection::vec(draw_with_ids(45), 30..41))
            .prop_map(|(step, draws)| Event::Crowd(step, draws)),
        1 => (-50..300_i64).prop_map(Event::Error),
        1 => Just(Event::NewGeneration),
    ]
}

/// The detected faces of a table frame: 4x4 boxes on a 16 px grid.
fn table_tracks(batch: u32, count: u32) -> Vec<FaceTrack> {
    (batch * 32..batch * 32 + count)
        .filter(|cell| *cell < TABLE_CELLS)
        .map(|cell| {
            let x = i32::try_from(cell % 16 * 16 + 2).unwrap();
            let y = i32::try_from(cell / 16 * 16 + 2).unwrap();
            seen(1000 + cell, rect(x, y, 4, 4))
        })
        .collect()
}

fn track_of(draw: &Draw) -> FaceTrack {
    let track = match draw.lost_for {
        None => seen(draw.id, draw.rect),
        Some(lost) => predicted(draw.id, draw.rect, lost),
    };
    track.with_confirmed(draw.confirmed)
}

/// The tracks of `draws`, repeated ids included.
fn all_tracks_of(draws: &[Draw]) -> Vec<FaceTrack> {
    draws.iter().map(track_of).collect()
}

/// The tracks of `draws`, the first of each id kept.
fn tracks_of(draws: &[Draw]) -> Vec<FaceTrack> {
    let mut tracks: Vec<FaceTrack> = Vec::new();
    for d in draws {
        if tracks.iter().any(|t| t.id() == TrackId(d.id)) {
            continue;
        }
        tracks.push(track_of(d));
    }
    tracks
}

/// What a frame needs to be judged, with the oracle's own view of which
/// faces were detected or are within their grace period.
struct Judged<'a> {
    output: PolicyOutput,
    plan: &'a CoverPlan,
    tracks: &'a [FaceTrack],
    person: PersonSignal,
    face_seen_or_held: bool,
    /// The oracle's last detected box of every face detected within the
    /// grace period, with whether the candidate rule may release it (see
    /// `Table`).
    held_boxes: &'a [Held],
    /// Per detected track of an accepted frame: whether, by the event
    /// history, it may be first of its track (see `Table`).
    may_be_first: &'a HashMap<u32, bool>,
    /// Whether, by the event history, a qualifying face may be detected in
    /// the frame beside each detected track (see `Table`).
    beside_qualifier: &'a HashMap<u32, bool>,
    /// The plan of the reference policy without the candidate rule.
    reference: &'a CoverPlan,
    generation: u64,
    now: u64,
    margin: CoverMargin,
    /// Whether the frame's time is not earlier than the last accepted one
    /// (row T1 refuses it otherwise).
    in_order: bool,
}

/// The oracle's bookkeeping, from the input sequence alone: per id, the
/// last detection time (or the one a first prediction implies), and the last
/// detected box of at least 2x2 with its own detection time. A frame earlier
/// than the last accepted one changes nothing (T1). Smaller boxes are not
/// checked as held: no real detection is that small, and a region grown from
/// one would cover next to nothing anyway.
#[derive(Default)]
struct Oracle {
    last: Option<u64>,
    seen: HashMap<u32, u64>,
    boxes: HashMap<u32, (u64, PixelRect)>,
    table: Table,
}

/// A held face of the oracle: its id, its last detected box, and whether
/// the candidate rule may have released its record.
#[derive(Clone, Copy, Debug)]
struct Held {
    id: u32,
    last: PixelRect,
    may_be_released: bool,
}

/// The candidate rule's table as the event history shows it, never read
/// from the policy (ADR-0004's amendment of 2026-12-20). An id goes into
/// the policy's table when a frame that passed rows T1 and C1 is taken in
/// with the id detected, and leaves it when such a frame does not report
/// it, or at a run's first frame. The harness cannot see a frame refused
/// for a full table (C2) apart from a neutral one, so it keeps two sets:
/// `known`, ids surely in the policy's table (taken in on a frame whose
/// plan was not `Neutral`), and `maybe`, ids that may be. It follows the
/// neutral window that refused frames (C1) open, in which no record is
/// first of its track; a window a C2 frame opens it cannot see. Every
/// derivation below is never stricter than the policy: it may excuse more,
/// never less.
#[derive(Default)]
struct Table {
    known: HashSet<u32>,
    maybe: HashSet<u32>,
    /// Ids whose record may be first of its track and unconfirmed now,
    /// with the earliest last detection that record may have.
    candidates: HashMap<u32, u64>,
    /// As `candidates`, for a record a detection of its id under 2x2 may
    /// have left behind (an empty box meets no record's region, so it makes
    /// a record of its own and the earlier one loses the id). Later reports
    /// of the id may go to the new record, so nothing here is removed
    /// before the run ends.
    orphans: HashMap<u32, u64>,
    /// The latest time each id was detected, or lost since by a prediction
    /// (`now - lost_for`), over every frame that passed T1 and C1: never
    /// earlier than the last detection of a record the policy holds for it.
    reported_at: HashMap<u32, u64>,
    /// The end of the neutral window a C1 frame opened, if one did.
    window_until: Option<u64>,
}

/// What the harness derives for one accepted frame.
#[derive(Default)]
struct Derived {
    may_be_first: HashMap<u32, bool>,
    beside_qualifier: HashMap<u32, bool>,
}

impl Table {
    /// Rows G1 and C1 for a frame at `now` that passed T1: a run's first
    /// frame forgets everything; a frame that does not `fit` (C1) opens the
    /// neutral window for one grace period.
    fn guard(&mut self, first_frame: bool, fits: bool, now: u64) {
        if first_frame {
            *self = Table::default();
        }
        if !fits {
            self.window_until = Some(now + GRACE);
        }
    }

    /// Takes in a frame that passed T1 and C1 at `now`, `first_frame` when
    /// it was the run's first (row G1), whose plan was `output`. Call
    /// `guard` first.
    fn frame(
        &mut self,
        first_frame: bool,
        tracks: &[FaceTrack],
        output: PolicyOutput,
        now: u64,
        region_inside: impl Fn(&FaceTrack) -> bool,
    ) -> Derived {
        // A record made inside the window is never first of its track; if a
        // full table refused the frame (C2) no record was made, and the
        // window then runs past every frame that could judge its box held.
        let in_window = self.window_until.is_some_and(|until| now <= until);
        let reported = |id: &u32| tracks.iter().any(|t| t.id().0 == *id);
        self.known.retain(reported);
        self.maybe.retain(reported);
        let known = self.known.clone();
        let in_table = |id: u32| known.contains(&id) || self.maybe.contains(&id);
        let qualifiers: Vec<u32> = tracks
            .iter()
            .filter(|t| is_detected(t) && (t.confirmed() || in_table(t.id().0)) && region_inside(t))
            .map(|t| t.id().0)
            .collect();
        let mut derived = Derived::default();
        let sure = output != PolicyOutput::Neutral;
        for track in tracks {
            let (id, flag) = (track.id().0, track.confirmed());
            let at = match track.observation() {
                Observation::Detected(_) => now,
                Observation::Predicted { lost_for } => {
                    now.saturating_sub(u64::try_from(lost_for.as_millis()).unwrap())
                }
            };
            let latest = self.reported_at.entry(id).or_insert(at);
            *latest = (*latest).max(at);
            if !is_detected(track) {
                if sure && flag {
                    self.candidates.remove(&id);
                }
                continue;
            }
            let first = !first_frame && !in_window && !known.contains(&id);
            derived.may_be_first.insert(id, first);
            let beside = qualifiers.iter().any(|q| *q != id);
            derived.beside_qualifier.insert(id, beside);
            // A detection under 2x2 does not move the oracle's held box, and
            // it may make a record of its own (an empty box meets no
            // region): the earlier record's candidate entry stays, as an
            // orphan.
            let r = track.rect();
            let tiny = r.width < 2 || r.height < 2;
            if let (true, Some(since)) = (tiny, self.candidates.get(&id).copied()) {
                let orphan = self.orphans.entry(id).or_insert(since);
                *orphan = (*orphan).min(since);
            }
            match (sure && !tiny, first && !flag) {
                (true, true) => _ = self.candidates.insert(id, now),
                (true, false) => _ = self.candidates.remove(&id),
                (false, true) => _ = self.candidates.entry(id).or_insert(now),
                (false, false) => {}
            }
        }
        for track in tracks.iter().filter(|t| is_detected(t)) {
            let id = track.id().0;
            if sure {
                self.known.insert(id);
                self.maybe.remove(&id);
            } else if !self.known.contains(&id) {
                self.maybe.insert(id);
            }
        }
        derived
    }

    /// Whether the record of `id` may be released at `now`: it may be first
    /// of its track and unconfirmed, and another id was reported no earlier
    /// than it and within the grace (a qualifying face detected now, or a
    /// confirmed one held).
    fn may_be_released(&self, id: u32, now: u64) -> bool {
        let since = match (self.candidates.get(&id), self.orphans.get(&id)) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => return false,
        };
        self.reported_at.iter().any(|(other, at)| {
            // An orphan's qualifier may be the record that took its id.
            let another = *other != id || self.orphans.contains_key(&id);
            another && at >= since && now.saturating_sub(*at) <= GRACE
        })
    }
}

impl Oracle {
    /// Records an accepted frame at `now`; returns whether a face is
    /// detected in it or within its grace period.
    fn frame(&mut self, now: u64, tracks: &[FaceTrack]) -> bool {
        if self.last.is_some_and(|last| now < last) {
            return false;
        }
        self.last = Some(now);
        for track in tracks {
            let id = track.id().0;
            match track.observation() {
                Observation::Detected(_) => {
                    self.seen.insert(id, now);
                    let r = track.rect();
                    if r.width >= 2 && r.height >= 2 {
                        self.boxes.insert(id, (now, r));
                    }
                }
                Observation::Predicted { lost_for } => {
                    let lost = u64::try_from(lost_for.as_millis()).unwrap();
                    self.seen.entry(id).or_insert(now.saturating_sub(lost));
                }
            }
        }
        tracks.iter().any(is_detected) || self.seen.values().any(|t| now - t <= GRACE)
    }

    /// The last detected box of every held face: not detected in `tracks`,
    /// this frame's, and with a box detected within the grace period before
    /// `now`. A face detected in the frame is covered by its current box.
    fn held_boxes(&self, now: u64, tracks: &[FaceTrack]) -> Vec<Held> {
        let within = |t: u64| now.checked_sub(t).is_some_and(|e| e <= GRACE);
        let detected_now = |id: u32| {
            let mut detected = tracks.iter().filter(|t| is_detected(t));
            detected.any(|t| t.id().0 == id)
        };
        let held = self
            .boxes
            .iter()
            .filter(|(id, (t, _))| within(*t) && !detected_now(**id));
        held.map(|(id, (_, r))| Held {
            id: *id,
            last: *r,
            may_be_released: self.table.may_be_released(*id, now),
        })
        .collect()
    }
}

/// One record as the sixth property's oracle sees it.
#[derive(Clone, Copy, Debug)]
struct Remembering {
    /// `None` once a detection of its id elsewhere took the id over.
    track: Option<u32>,
    last_box: PixelRect,
    last_detected: u64,
    /// A confirmed report of its track came on a frame that was not
    /// `Neutral`.
    confirmed: bool,
    /// The oracle can no longer tell what the policy holds for this record:
    /// a frame that may or may not have been taken in touched it, or it
    /// started from a box the policy does not move a record to.
    excused: bool,
}

/// The sixth property's oracle: the records the policy must hold, kept per
/// record as the policy keeps them (a released record keeps its
/// confirmation and does not follow its old id). It is never stricter than
/// the policy: it counts a report only on frames whose output is not
/// `Neutral` (those were surely taken in), excuses a record that a
/// `Neutral` frame may have changed, and never sees inherited
/// confirmation. A record is required covered only while it is confirmed,
/// not excused and lost past the grace period.
#[derive(Default)]
struct Memory {
    generation: u64,
    records: Vec<Remembering>,
}

impl Memory {
    fn frame(&mut self, j: &Judged<'_>) {
        if j.generation != self.generation {
            self.generation = j.generation;
            self.records.clear();
        }
        if !j.in_order {
            return;
        }
        let sure = j.output != PolicyOutput::Neutral;
        let now = j.now;
        // The policy frees an unconfirmed record lost past the grace on
        // every frame it takes in, refused for a full table or not.
        self.records
            .retain(|r| r.confirmed || !is_lost_record(r, now));
        if sure {
            // A remembered record a detection meets is ended.
            self.records
                .retain(|r| !(is_lost_record(r, now) && is_met(r, j)));
            for track in j.tracks {
                self.take(track, j);
            }
        } else {
            for record in &mut self.records {
                record.excused |= is_met(record, j) || is_detected_in(record.track, j.tracks);
            }
        }
    }

    /// A report on a frame the policy surely took in.
    fn take(&mut self, track: &FaceTrack, j: &Judged<'_>) {
        let id = track.id().0;
        let at = self.records.iter().position(|r| r.track == Some(id));
        if !is_detected(track) {
            if let Some(at) = at {
                self.records[at].confirmed |= track.confirmed();
            }
            return;
        }
        let rect = track.rect();
        let continues = at.filter(|at| {
            let region = held_region_for(self.records[*at].last_box, None, j.margin);
            region.intersection(rect).is_some()
        });
        if let Some(at) = continues {
            let record = &mut self.records[at];
            if rect.width >= 2 && rect.height >= 2 {
                record.last_box = rect;
            }
            record.last_detected = j.now;
            record.confirmed |= track.confirmed();
            return;
        }
        if let Some(at) = at {
            self.records[at].track = None;
        }
        self.records.push(Remembering {
            track: Some(id),
            last_box: rect,
            last_detected: j.now,
            confirmed: track.confirmed(),
            excused: rect.width < 2 || rect.height < 2,
        });
    }

    fn required(&self, now: u64) -> impl Iterator<Item = &Remembering> {
        self.records
            .iter()
            .filter(move |r| r.confirmed && !r.excused && is_lost_record(r, now))
    }
}

fn is_lost_record(record: &Remembering, now: u64) -> bool {
    now.saturating_sub(record.last_detected) > GRACE
}

/// Whether a detected box of the frame meets the record's region, with the
/// frame's margin and its track's predicted box.
fn is_met(record: &Remembering, j: &Judged<'_>) -> bool {
    let predicted = j
        .tracks
        .iter()
        .find(|t| Some(t.id().0) == record.track && !is_detected(t));
    let region = held_region_for(record.last_box, predicted.map(FaceTrack::rect), j.margin);
    let mut detected = j.tracks.iter().filter(|t| is_detected(t));
    detected.any(|t| region.intersection(t.rect()).is_some())
}

fn is_detected_in(id: Option<u32>, tracks: &[FaceTrack]) -> bool {
    let mut detected = tracks.iter().filter(|t| is_detected(t));
    id.is_some_and(|id| detected.any(|t| t.id().0 == id))
}

/// Runs `events` through a policy on a frame of `size` and calls `check` on
/// every accepted frame.
fn run_events(size: FrameSize, events: &[Event], mut check: impl FnMut(&Judged<'_>, Frame<'_>)) {
    let buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut policy = CoverPolicy::new();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let mut reference = CoverPolicy::new();
    reference.without_candidate_rule = true;
    let mut reference_plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let (mut generation, mut sequence, mut now) = (1, 0, 10_000_i64);
    let mut oracle = Oracle::default();
    for event in events {
        sequence += 1;
        let (step, tracks, person, face_lost, margin) = match event {
            Event::NewGeneration => {
                generation += 1;
                oracle = Oracle::default();
                continue;
            }
            Event::Error(step) => (
                *step,
                None,
                PersonSignal::Unknown,
                FaceLostSetting::default(),
                CoverMargin::default(),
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
        let millis = u64::try_from(now).unwrap();
        let frame = buffer.frame(fixed_generation(generation), sequence, at(millis));
        let inference = tracks.as_deref().ok_or(StageError {
            stage: Stage::Detect,
            recovery: Recovery::Retry,
        });
        let input = PolicyInput {
            stamp: frame.stamp(),
            inference,
            person,
            face_lost,
            margin,
            covering: Covering::On,
        };
        let output = policy.update(&input, &PolicyConfig::default(), &mut plan);
        assert_eq!(output, plan.policy());
        reference.update(&input, &PolicyConfig::default(), &mut reference_plan);
        let Some(tracks) = tracks else {
            assert_eq!(output, PolicyOutput::Neutral);
            continue;
        };
        let in_order = oracle.last.is_none_or(|last| millis >= last);
        let first_frame = oracle.last.is_none();
        let fits = tracks.len() <= CoverPolicy::MAX_FACES && !has_repeated_id(&tracks);
        let inside = |t: &FaceTrack| {
            cover_region_for(t.rect(), margin)
                .clamped_to(size)
                .is_some()
        };
        if in_order {
            oracle.table.guard(first_frame, fits, millis);
        }
        let derived = if in_order && fits {
            oracle
                .table
                .frame(first_frame, &tracks, output, millis, inside)
        } else {
            Derived::default()
        };
        let face_seen_or_held = oracle.frame(millis, &tracks);
        let held_boxes = oracle.held_boxes(millis, &tracks);
        let judged = Judged {
            output,
            plan: &plan,
            tracks: &tracks,
            person,
            face_seen_or_held,
            held_boxes: &held_boxes,
            may_be_first: &derived.may_be_first,
            beside_qualifier: &derived.beside_qualifier,
            reference: &reference_plan,
            generation,
            now: millis,
            margin,
            in_order,
        };
        check(&judged, frame);
    }
}

fn events() -> impl Strategy<Value = Vec<Event>> {
    prop::collection::vec(event(), 1..40)
}

/// Events in which no track is confirmed: no table frame (its faces are
/// confirmed) and every drawn track unconfirmed.
fn unconfirmed_events() -> impl Strategy<Value = Vec<Event>> {
    let unconfirm = |draws: &mut Vec<Draw>| draws.iter_mut().for_each(|d| d.confirmed = false);
    prop::collection::vec(small_event(), 1..40).prop_map(move |mut events| {
        for event in &mut events {
            match event {
                Event::Frame { draws, .. } | Event::Crowd(_, draws) => unconfirm(draws),
                Event::Table { .. } | Event::Error(_) | Event::NewGeneration => {}
            }
        }
        events
    })
}

/// Whether the plan has a region of detected `track` holding its clamped
/// box; a box wholly outside the frame counts as covered.
fn has_its_region(j: &Judged<'_>, track: &FaceTrack, size: FrameSize) -> bool {
    let Some(face) = track.rect().clamped_to(size) else {
        return true;
    };
    j.plan
        .regions()
        .iter()
        .any(|r| r.track() == Some(track.id()) && contains(r.rect(), face))
}

type PlanView = (
    PolicyOutput,
    Option<FrameStamp>,
    Vec<(PixelRect, Option<TrackId>, bool)>,
    bool,
);

/// What a plan says, for comparing two policies' plans.
fn plan_view(plan: &CoverPlan) -> PlanView {
    let regions = plan.regions().iter();
    let regions = regions
        .map(|r| (r.rect(), r.track(), r.landmarks().is_some()))
        .collect();
    (plan.policy(), plan.stamp(), regions, plan.may_freeze())
}

fn table_frame() -> FrameSize {
    FrameSize::new(TABLE_WIDTH, TABLE_HEIGHT).unwrap()
}

fn passes_camera_pixels(output: PolicyOutput) -> bool {
    matches!(
        output,
        PolicyOutput::NoPerson | PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs)
    )
}

proptest! {
    #[test]
    fn unknown_person_signal_never_reaches_no_person(events in events()) {
        run_events(table_frame(), &events, |j, _| {
            if j.output == PolicyOutput::NoPerson {
                assert_eq!(j.person, PersonSignal::Absent);
            }
        });
    }

    #[test]
    fn the_plan_passes_camera_pixels_only_with_no_face_detected_or_held(events in events()) {
        run_events(table_frame(), &events, |j, _| {
            if passes_camera_pixels(j.output) {
                assert!(!j.face_seen_or_held, "{:?} with a face", j.output);
            }
        });
    }

    #[test]
    fn every_detected_face_not_first_of_its_track_or_confirmed_is_covered_in_every_plan(
        events in events(),
    ) {
        let size = table_frame();
        run_events(size, &events, |j, _| {
            if j.face_seen_or_held {
                assert!(
                    matches!(j.output, PolicyOutput::Covered | PolicyOutput::Holding | PolicyOutput::Neutral),
                    "{:?} with a face detected or held", j.output,
                );
            }
            if !matches!(j.output, PolicyOutput::Covered | PolicyOutput::Holding) {
                return;
            }
            for track in j.tracks.iter().filter(|t| is_detected(t)) {
                let first = j.may_be_first.get(&track.id().0).copied().unwrap_or(true);
                if first && !track.confirmed() {
                    continue;
                }
                assert!(has_its_region(j, track, size), "{track:?} not covered");
            }
        });
    }

    #[test]
    fn a_detected_face_has_no_region_only_as_an_unconfirmed_first_beside_a_qualifying_face(
        events in events(),
    ) {
        let size = table_frame();
        run_events(size, &events, |j, _| {
            if !matches!(j.output, PolicyOutput::Covered | PolicyOutput::Holding) {
                return;
            }
            for track in j.tracks.iter().filter(|t| is_detected(t)) {
                if has_its_region(j, track, size) {
                    continue;
                }
                let id = track.id().0;
                let first = j.may_be_first.get(&id).copied().unwrap_or(true);
                let beside = j.beside_qualifier.get(&id).copied().unwrap_or(true);
                assert!(first && !track.confirmed() && beside, "{track:?} withheld");
            }
        });
    }

    #[test]
    fn every_held_face_is_covered_in_every_plan_unless_the_candidate_rule_released_it(
        events in events(),
    ) {
        let size = table_frame();
        run_events(size, &events, |j, _| {
            if j.output == PolicyOutput::Neutral {
                return;
            }
            for held in j.held_boxes {
                let Some(last) = held.last.clamped_to(size) else { continue };
                let covered = j.plan.regions().iter().any(|r| contains(r.rect(), last));
                assert!(
                    covered || held.may_be_released,
                    "held face {} {held:?} not covered under {:?}", held.id, j.output,
                );
            }
        });
    }

    #[test]
    fn with_no_confirmed_face_every_plan_equals_the_reference_without_the_candidate_rule(
        events in unconfirmed_events(),
    ) {
        run_events(table_frame(), &events, |j, _| {
            assert_eq!(plan_view(j.plan), plan_view(j.reference));
        });
    }

    #[test]
    fn no_plan_uncovers_where_the_reference_without_the_candidate_rule_covers_or_holds(
        events in events(),
    ) {
        run_events(table_frame(), &events, |j, _| {
            let covering = |o| matches!(o, PolicyOutput::Covered | PolicyOutput::Holding);
            if covering(j.reference.policy()) {
                assert!(covering(j.output), "{:?} where the reference holds {:?}", j.output, j.reference.policy());
            }
        });
    }

    #[test]
    fn a_plan_that_withholds_a_region_or_holds_a_released_record_may_not_freeze(
        events in events(),
    ) {
        let size = table_frame();
        run_events(size, &events, |j, _| {
            if !matches!(j.output, PolicyOutput::Covered | PolicyOutput::Holding) {
                assert!(j.plan.may_freeze(), "{:?}", j.output);
                return;
            }
            let mut detected = j.tracks.iter().filter(|t| is_detected(t));
            let withheld = detected.any(|t| {
                t.rect().clamped_to(size).is_some() && !has_its_region(j, t, size)
            });
            // A held face left without a region: by the property above, only
            // one the candidate rule may have released.
            let released = j.held_boxes.iter().any(|held| {
                let last = held.last.clamped_to(size);
                let covered = |last| j.plan.regions().iter().any(|r| contains(r.rect(), last));
                held.may_be_released && last.is_some_and(|last| !covered(last))
            });
            if withheld || released {
                assert!(!j.plan.may_freeze(), "withheld {withheld}, released {released}");
            }
        });
    }

    #[test]
    fn a_confirmed_record_lost_past_the_grace_stays_covered_while_a_face_is_detected_or_held(
        events in events(),
    ) {
        let size = table_frame();
        let mut memory = Memory::default();
        run_events(size, &events, |j, _| {
            memory.frame(j);
            if !matches!(j.output, PolicyOutput::Covered | PolicyOutput::Holding) {
                return;
            }
            for record in memory.required(j.now) {
                let Some(last) = record.last_box.clamped_to(size) else { continue };
                let covered = j.plan.regions().iter().any(|r| contains(r.rect(), last));
                assert!(covered, "{record:?} not covered under {:?}", j.output);
            }
        });
    }

    #[test]
    fn a_covered_or_holding_plan_always_has_a_region_compose_accepts(events in events()) {
        run_events(table_frame(), &events, |j, _| {
            if matches!(j.output, PolicyOutput::Covered | PolicyOutput::Holding) {
                assert!(!j.plan.regions().is_empty());
            }
        });
    }

}

proptest! {
    // Fewer cases and the small frame without table events: each frame
    // composes a whole picture, which an unoptimised test build does byte by
    // byte; 64 sequences stay under a second.
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn a_policy_plan_is_never_refused_by_compose_for_its_own_frame(
        events in prop::collection::vec(small_event(), 1..40),
    ) {
        let size = FrameSize::new(SMALL_WIDTH, SMALL_HEIGHT).unwrap();
        let mut slot = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let config = PolicyConfig::default();
        run_events(size, &events, |j, frame| {
            if j.output == PolicyOutput::Neutral {
                return;
            }
            let loan = OutputLoan::new(slot.frame_mut());
            let output = compose(frame, j.plan, &config, &mut FakeCover::marker(), loan);
            assert_eq!(output.fallback(), None, "{:?}", j.output);
        });
    }
}
// The rules added after the implementation's red team.

const BARE: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);

/// 33 detected tracks: one more than `MAX_FACES`.
fn crowd() -> Vec<FaceTrack> {
    grid(0, 33)
}

#[test]
fn a_face_seen_only_on_a_refused_frame_is_not_sent_bare() {
    let mut rig = Rig::new();
    rig.face_lost = FaceLostSetting::ShowAsIs;
    rig.step(0, &[]);
    assert_eq!(rig.step(GRACE + 1, &[]), BARE);
    let mut refused = crowd();
    refused.push(seen(100, face_at(300)));
    assert_eq!(rig.step(GRACE + 30, &refused), PolicyOutput::Neutral);
    assert_eq!(rig.step(GRACE + 60, &[]), PolicyOutput::Neutral);
    // The same after a full table refused a newcomer (C2).
    let (mut rig, staying) = rig_with_a_full_table();
    let mut with_newcomer = staying.clone();
    with_newcomer.push(seen(100, rect(560, 400, 40, 40)));
    assert_eq!(rig.step(800, &with_newcomer), PolicyOutput::Neutral);
    assert_eq!(rig.step(833, &staying), PolicyOutput::Neutral);
}

#[test]
fn the_neutral_window_after_a_refused_frame_lasts_one_grace_period() {
    let mut rig = Rig::new();
    let face = [seen(100, face_at(500))];
    rig.step(0, &face);
    assert_eq!(rig.step(100, &crowd()), PolicyOutput::Neutral);
    let twins = [seen(1, face_at(100)), seen(1, face_at(300))];
    assert_eq!(rig.step(400, &twins), PolicyOutput::Neutral);
    assert_eq!(rig.step(600, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(400 + GRACE, &face), PolicyOutput::Neutral);
    // The detection made during the window is held after it.
    assert_eq!(rig.step(401 + GRACE, &[]), PolicyOutput::Holding);
    assert!(rig.covers(face_at(500)));
}

#[test]
fn a_new_generation_ends_the_neutral_window() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(100, face_at(500))]);
    assert_eq!(rig.step(100, &crowd()), PolicyOutput::Neutral);
    rig.new_generation();
    let face = [seen(1, face_at(100))];
    assert_eq!(rig.step(200, &face), PolicyOutput::Covered);
    // And so does a reset.
    assert_eq!(rig.step(300, &crowd()), PolicyOutput::Neutral);
    rig.policy.reset(&mut rig.plan);
    assert_eq!(rig.step(400, &face), PolicyOutput::Covered);
}

#[test]
fn a_neutral_window_that_would_overflow_the_time_stays_neutral() {
    let mut rig = Rig::new();
    let late = |extra: u64| {
        CaptureTime::from_duration(Duration::MAX.saturating_sub(Duration::from_millis(extra)))
    };
    let tracks = crowd();
    let face = [seen(1, face_at(100))];
    for (time, inference) in [(late(200), &tracks[..]), (late(0), &face[..])] {
        rig.sequence += 1;
        let stamp = rig
            .buffer
            .frame(fixed_generation(1), rig.sequence, time)
            .stamp();
        let input = PolicyInput {
            stamp,
            inference: Ok(inference),
            person: PersonSignal::Unknown,
            face_lost: FaceLostSetting::ShowAsIs,
            margin: CoverMargin::Generous,
            covering: Covering::On,
        };
        let config = PolicyConfig::default();
        let output = rig.policy.update(&input, &config, &mut rig.plan);
        assert_eq!(output, PolicyOutput::Neutral);
    }
}

#[test]
fn a_stale_prediction_overlapping_a_detection_adds_no_region() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100)), seen(2, face_at(400))]);
    for k in 1..8 {
        let t = 600 + 33 * k;
        let tracks = [
            seen(1, face_at(100)),
            predicted(2, face_at(400), t),
            seen(3, face_at(410)),
        ];
        assert_eq!(rig.step(t, &tracks), PolicyOutput::Covered, "{t}");
        assert_eq!(rig.rects().len(), 2, "{t}");
    }
}

#[test]
fn a_recent_prediction_overlapping_a_detection_is_still_held() {
    let mut rig = Rig::new();
    let tracks = [predicted(1, face_at(100), GRACE), seen(2, face_at(110))];
    assert_eq!(rig.step(1000, &tracks), PolicyOutput::Holding);
    assert_eq!(rig.rects().len(), 2);
    assert_eq!(rig.records().len(), 2);
}

#[test]
fn a_returning_face_is_accepted_while_its_old_id_is_still_predicted() {
    // 63 remembered faces and the user's own (id 999) at (300, 300).
    let mut rig = Rig::new();
    rig.step(0, &grid(0, 32));
    let mut second = grid(32, 31);
    second.push(seen(999, rect(300, 300, 40, 40)));
    rig.step(10, &second);
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(2000, &[]), lost);
    assert_eq!(rig.records().len(), 64);
    for k in 0..5 {
        let t = 2100 + 33 * k;
        let tracks = [
            predicted(999, rect(300, 300, 40, 40), t),
            seen(5000, rect(305, 300, 40, 40)),
        ];
        assert_eq!(rig.step(t, &tracks), PolicyOutput::Covered, "{t}");
    }
}

#[test]
fn a_stale_prediction_at_start_up_stays_neutral() {
    let mut rig = Rig::new();
    rig.face_lost = FaceLostSetting::ShowAsIs;
    let stale = [predicted(1, face_at(100), 2000)];
    assert_eq!(rig.step(5000, &stale), PolicyOutput::Neutral);
    assert_eq!(rig.step(5033, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.step(5000 + GRACE + 1, &[]), BARE);
}

#[test]
fn a_held_face_overlapped_by_a_new_detection_keeps_its_region() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    let other = [seen(2, face_at(170))];
    assert_eq!(rig.step(100, &other), PolicyOutput::Holding);
    assert!(rig.covers(face_at(100)));
    assert_eq!(rig.records().len(), 2);
}

#[test]
fn held_region_of_an_empty_face_box_has_no_pixel_to_miss() {
    let face = rect(0, 0, 0, 0);
    let predicted = rect(0, -9584, 0, 0);
    assert!(cover_region_for(face, CoverMargin::Snug).is_empty());
    // An empty face and an empty prediction leave nothing to cover, so an
    // empty held region misses no pixel.
    assert!(held_region_for(face, Some(predicted), CoverMargin::Snug).is_empty());
}

#[test]
fn a_detection_under_2x2_does_not_move_a_held_region() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, rect(200, 200, 40, 40))]);
    rig.step(33, &[seen(1, rect(210, 210, 1, 1))]);
    assert_eq!(rig.step(66, &[]), PolicyOutput::Holding);
    assert_eq!(rig.rects(), [rect(156, 156, 128, 128)]);
}

#[test]
fn a_reused_id_record_is_not_matched_by_its_old_id_again() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(50))]);
    rig.step(33, &[seen(1, face_at(500))]);
    let prediction = [predicted(1, face_at(500), 33)];
    assert_eq!(rig.step(66, &prediction), PolicyOutput::Holding);
    let old = clipped(held_region_for(face_at(50), None, rig.margin));
    let regions: Vec<_> = rig
        .plan
        .regions()
        .iter()
        .map(|r| (r.rect(), r.track()))
        .collect();
    assert!(regions.contains(&(old, None)), "{regions:?}");
}

#[test]
fn a_prediction_widens_the_held_region() {
    let mut rig = Rig::new();
    let (last, moved) = (rect(200, 200, 40, 40), rect(300, 200, 40, 40));
    rig.step(0, &[seen(1, last)]);
    let prediction = [predicted(1, moved, 100)];
    assert_eq!(rig.step(100, &prediction), PolicyOutput::Holding);
    let widened = clipped(held_region_for(last, Some(moved), rig.margin));
    assert_ne!(widened, clipped(held_region_for(last, None, rig.margin)));
    assert_eq!(rig.rects(), [widened]);
}

// A tracker error: the tracker has dropped every track (more faces than its
// limit, or more held and new tracks together), so neutral frames continue
// for one grace period, as after a refused frame (ADR-0004; issue #112).

const TRACK_ERROR: StageError = StageError {
    stage: Stage::Track,
    recovery: Recovery::Retry,
};

#[test]
fn a_track_error_opens_the_neutral_window() {
    let mut rig = Rig::new();
    let face = [seen(1, face_at(100))];
    assert_eq!(rig.step(0, &face), PolicyOutput::Covered);
    assert_eq!(rig.feed(100, Err(TRACK_ERROR)), PolicyOutput::Neutral);
    assert_eq!(rig.step(133, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(400, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(700, &face), PolicyOutput::Covered);
}

#[test]
fn the_frame_at_the_window_end_is_neutral_and_the_next_is_not() {
    let mut rig = Rig::new();
    let face = [seen(1, face_at(100))];
    rig.step(0, &face);
    rig.feed(100, Err(TRACK_ERROR));
    assert_eq!(rig.step(100 + GRACE, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(101 + GRACE, &face), PolicyOutput::Covered);
}

#[test]
fn a_track_error_at_the_same_time_as_the_last_frame_opens_the_window() {
    let mut rig = Rig::new();
    let face = [seen(1, face_at(100))];
    rig.step(100, &face);
    assert_eq!(rig.feed(100, Err(TRACK_ERROR)), PolicyOutput::Neutral);
    assert_eq!(rig.step(200, &face), PolicyOutput::Neutral);
}

#[test]
fn a_track_error_with_an_earlier_time_opens_no_window() {
    // Row T1 comes first: the frame is neutral and nothing else changes.
    let mut rig = Rig::new();
    let face = [seen(1, face_at(100))];
    rig.step(0, &face);
    rig.step(200, &face);
    assert_eq!(rig.feed(100, Err(TRACK_ERROR)), PolicyOutput::Neutral);
    assert_eq!(rig.step(233, &face), PolicyOutput::Covered);
}

#[test]
fn a_track_error_does_not_shorten_an_open_window() {
    let mut rig = Rig::new();
    let face = [seen(1, face_at(500))];
    rig.step(0, &face);
    // A crowd at 100 opens the window until 600; a tracker error stamped
    // earlier must not move its end to 550.
    assert_eq!(rig.step(100, &crowd()), PolicyOutput::Neutral);
    assert_eq!(rig.feed(50, Err(TRACK_ERROR)), PolicyOutput::Neutral);
    assert_eq!(rig.step(580, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(100 + GRACE, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(101 + GRACE, &face), PolicyOutput::Covered);
}

#[test]
fn a_track_error_on_the_first_frame_opens_the_window() {
    // Without the error, a face detected at start-up is covered at once.
    let mut rig = Rig::new();
    let face = [seen(1, face_at(100))];
    assert_eq!(rig.feed(0, Err(TRACK_ERROR)), PolicyOutput::Neutral);
    assert_eq!(rig.step(100, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(GRACE, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(GRACE + 1, &face), PolicyOutput::Covered);
}

#[test]
fn a_track_error_on_a_new_generation_opens_the_window() {
    let mut rig = Rig::new();
    let face = [seen(1, face_at(100))];
    rig.step(0, &face);
    rig.new_generation();
    assert_eq!(rig.feed(100, Err(TRACK_ERROR)), PolicyOutput::Neutral);
    assert!(rig.records().is_empty());
    assert_eq!(rig.step(200, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(101 + GRACE, &face), PolicyOutput::Covered);
}

#[test]
fn a_face_seen_only_in_the_crowd_is_not_bare_after_it() {
    // The crowd reaches the policy as the tracker's error, so a face seen
    // in it has no record; afterwards one face is detected and that one is
    // missed.
    let mut rig = Rig::new();
    rig.face_lost = FaceLostSetting::ShowAsIs;
    rig.step(0, &[]);
    assert_eq!(rig.step(GRACE + 1, &[]), BARE);
    let crowd_at = GRACE + 30;
    assert_eq!(rig.feed(crowd_at, Err(TRACK_ERROR)), PolicyOutput::Neutral);
    let other = [seen(2, face_at(450))];
    assert_eq!(rig.step(crowd_at + 33, &other), PolicyOutput::Neutral);
    assert_eq!(rig.step(crowd_at + GRACE, &other), PolicyOutput::Neutral);
}

#[test]
fn no_face_is_held_past_the_window_without_a_new_detection() {
    // Every record was last detected at or before the error, so once the
    // window has passed none is within its grace period.
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(100))]);
    rig.step(100, &[seen(1, face_at(100))]);
    rig.feed(100, Err(TRACK_ERROR));
    assert_eq!(rig.step(100 + GRACE, &[]), PolicyOutput::Neutral);
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(101 + GRACE, &[]), lost);
}

#[test]
fn a_track_error_keeps_remembered_faces() {
    let mut rig = rig_with_a_remembered_face();
    assert_eq!(rig.feed(700, Err(TRACK_ERROR)), PolicyOutput::Neutral);
    // After the window, which ends at 1200.
    assert_still_remembered(&mut rig, 1300);
}

#[test]
fn repeated_track_errors_stay_neutral() {
    // A crowd that stays above the limit: each error extends the window.
    let mut rig = Rig::new();
    let face = [seen(1, face_at(100))];
    rig.step(0, &face);
    for k in 0..10 {
        let t = 100 + 400 * k;
        assert_eq!(rig.feed(t, Err(TRACK_ERROR)), PolicyOutput::Neutral);
        assert_eq!(rig.step(t + 200, &face), PolicyOutput::Neutral, "{t}");
    }
    assert_eq!(rig.step(3700 + GRACE + 1, &face), PolicyOutput::Covered);
}

#[test]
fn the_start_up_window_begins_at_the_first_good_frame_after_a_track_error() {
    // A frame whose inference failed is not a processed frame, so it does
    // not start the generation's start-up window.
    let detect_error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    for setting in SETTINGS {
        let mut rig = Rig::new();
        rig.face_lost = setting;
        rig.person = PersonSignal::Present;
        rig.step(0, &[seen(1, face_at(100))]);
        rig.new_generation();
        assert_eq!(rig.feed(100, Err(TRACK_ERROR)), PolicyOutput::Neutral);
        for t in [200, 400, 650] {
            assert_eq!(rig.feed(t, Err(detect_error)), PolicyOutput::Neutral);
        }
        assert_eq!(rig.step(700, &[]), PolicyOutput::Neutral, "{setting:?}");
        // The window includes its last instant.
        let edge = rig.step(700 + GRACE, &[]);
        assert_eq!(edge, PolicyOutput::Neutral, "{setting:?}");
        let lost = PolicyOutput::FaceNotFound(setting);
        assert_eq!(rig.step(701 + GRACE, &[]), lost, "{setting:?}");
    }
}

#[test]
fn an_error_of_another_stage_opens_no_window() {
    for stage in all_stages().into_iter().filter(|s| *s != Stage::Track) {
        let mut rig = Rig::new();
        let face = [seen(1, face_at(100))];
        rig.step(0, &face);
        let error = StageError {
            stage,
            recovery: Recovery::Retry,
        };
        assert_eq!(rig.feed(100, Err(error)), PolicyOutput::Neutral);
        assert_eq!(rig.step(133, &face), PolicyOutput::Covered, "{stage:?}");
    }
}

// A capture silence: no frame came in time from the same camera. The policy
// keeps its run and records and opens the start-up window again at the
// next frame with tracks.

/// Face 1 at x = 50 remembered and no longer reported by the tracker (lost
/// for over its 1 s buffer), face 2 at x = 450 detected at 1200 ms.
fn rig_with_a_remembered_face_beside_a_detected_one() -> Rig {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(50)), seen(2, face_at(450))]);
    assert_eq!(
        rig.step(1200, &[seen(2, face_at(450))]),
        PolicyOutput::Covered
    );
    assert!(rig.covers(face_at(50)));
    rig
}

#[test]
fn a_silence_keeps_a_remembered_region_beside_a_detected_face() {
    // Catches a silence that resets: the remembered region would be gone.
    let mut rig = rig_with_a_remembered_face_beside_a_detected_one();
    rig.policy.capture_silence(&mut rig.plan);
    assert_still_remembered(&mut rig, 1233);
}

#[test]
fn a_long_silence_keeps_a_remembered_region_too() {
    // Catches a silence that resets, and pins that the silence has no bound.
    let mut rig = rig_with_a_remembered_face_beside_a_detected_one();
    rig.policy.capture_silence(&mut rig.plan);
    assert_still_remembered(&mut rig, 6200);
}

#[test]
fn a_silence_keeps_the_neutral_window() {
    // Catches a silence that resets: the window would end and the face be
    // covered at once.
    let mut rig = Rig::new();
    let face = [seen(100, face_at(500))];
    rig.step(0, &face);
    assert_eq!(rig.step(100, &crowd()), PolicyOutput::Neutral);
    rig.policy.capture_silence(&mut rig.plan);
    assert_eq!(rig.step(200, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(100 + GRACE, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(101 + GRACE, &face), PolicyOutput::Covered);
}

#[test]
fn a_silence_opens_the_start_up_window_again() {
    // Catches a silence that leaves the start-up window closed, and one that
    // opens it at another time than the next frame with tracks.
    let mut rig = Rig::new();
    rig.face_lost = FaceLostSetting::ShowAsIs;
    rig.step(0, &[]);
    assert_eq!(rig.step(GRACE + 1, &[]), BARE);
    rig.policy.capture_silence(&mut rig.plan);
    assert_eq!(rig.step(1000, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.step(1000 + GRACE, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.step(1001 + GRACE, &[]), BARE);
}

#[test]
fn a_silence_then_a_tracker_error_opens_the_window_at_the_next_frame_with_tracks() {
    // Catches a start-up window left closed, or opened at the tracker error
    // instead of the first frame with tracks after it.
    let mut rig = Rig::new();
    rig.face_lost = FaceLostSetting::ShowAsIs;
    rig.step(0, &[]);
    assert_eq!(rig.step(GRACE + 1, &[]), BARE);
    rig.policy.capture_silence(&mut rig.plan);
    assert_eq!(rig.feed(1000, Err(TRACK_ERROR)), PolicyOutput::Neutral);
    // Inside the tracker error's window, which ends at 1500.
    assert_eq!(rig.step(1100, &[]), PolicyOutput::Neutral);
    // Past it, inside the start-up window opened at 1100.
    assert_eq!(rig.step(1100 + GRACE, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.step(1101 + GRACE, &[]), BARE);
}

#[test]
fn a_silence_makes_a_begun_plan_neutral_and_leaves_an_unbegun_one() {
    // Catches a silence that leaves the plan as it was.
    let mut rig = Rig::new();
    assert_eq!(rig.step(0, &[seen(1, face_at(100))]), PolicyOutput::Covered);
    let stamp = rig.plan.stamp();
    rig.policy.capture_silence(&mut rig.plan);
    assert_eq!(
        (rig.plan.stamp(), rig.plan.policy()),
        (stamp, PolicyOutput::Neutral)
    );
    assert!(rig.rects().is_empty());
    // No run, and a plan begun `Covered` by another policy.
    assert_eq!(
        rig.step(33, &[seen(1, face_at(100))]),
        PolicyOutput::Covered
    );
    let stamp = rig.plan.stamp();
    CoverPolicy::new().capture_silence(&mut rig.plan);
    assert_eq!(
        (rig.plan.stamp(), rig.plan.policy()),
        (stamp, PolicyOutput::Neutral)
    );
    assert!(rig.rects().is_empty());
    // A plan never begun stays never begun, with a run and without.
    for mut policy in [rig.policy.clone(), CoverPolicy::new()] {
        let mut plan = CoverPlan::new();
        policy.capture_silence(&mut plan);
        assert_eq!((plan.stamp(), plan.policy()), (None, PolicyOutput::Neutral));
    }
}

#[test]
fn a_silence_keeps_the_time_floor() {
    // Catches a silence that resets: the earlier frame would be accepted.
    let mut rig = Rig::new();
    let face = [seen(1, face_at(100))];
    assert_eq!(rig.step(10_000, &face), PolicyOutput::Covered);
    rig.policy.capture_silence(&mut rig.plan);
    assert_eq!(rig.step(5000, &face), PolicyOutput::Neutral);
    assert_eq!(rig.step(10_000, &face), PolicyOutput::Covered);
}

#[test]
fn a_held_record_the_tracker_still_predicts_is_holding_after_a_silence_as_after_a_reset() {
    // Pins the condition in `capture_silence`'s doc: with the tracker still
    // reporting the lost face, a silence and a reset give the same frames.
    let mut silenced = Rig::new();
    let mut reset = Rig::new();
    for rig in [&mut silenced, &mut reset] {
        rig.step(0, &[seen(1, face_at(100))]);
        let prediction = [predicted(1, face_at(100), 100)];
        assert_eq!(rig.step(100, &prediction), PolicyOutput::Holding);
    }
    silenced.policy.capture_silence(&mut silenced.plan);
    reset.policy.reset(&mut reset.plan);
    for t in [200, 400, 600] {
        let prediction = [predicted(1, face_at(100), t)];
        let output = silenced.step(t, &prediction);
        assert_eq!(output, reset.step(t, &prediction), "{t}");
        assert_eq!(silenced.rects(), reset.rects(), "{t}");
        if t <= GRACE {
            assert_eq!(output, PolicyOutput::Holding, "{t}");
        }
    }
}

#[test]
fn a_new_generation_after_a_silence_forgets_everything() {
    // Catches records or a window that outlive their generation.
    let mut rig = rig_with_a_remembered_face_beside_a_detected_one();
    rig.policy.capture_silence(&mut rig.plan);
    rig.new_generation();
    assert_eq!(rig.step(1300, &[]), PolicyOutput::Neutral);
    assert!(rig.records().is_empty());
    let newcomer = [seen(3, face_at(300))];
    assert_eq!(rig.step(1333, &newcomer), PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 1);
    assert_eq!(rig.records().len(), 1);
}

#[test]
fn a_silence_twice_is_the_same_as_once() {
    // Catches a silence whose second call changes something more.
    let mut once = rig_with_a_remembered_face_beside_a_detected_one();
    let mut twice = rig_with_a_remembered_face_beside_a_detected_one();
    once.policy.capture_silence(&mut once.plan);
    twice.policy.capture_silence(&mut twice.plan);
    twice.policy.capture_silence(&mut twice.plan);
    let plan = |rig: &Rig| (rig.plan.stamp(), rig.plan.policy(), rig.rects());
    assert_eq!(plan(&once), plan(&twice));
    assert_eq!(once.records(), twice.records());
    for (t, tracks) in [
        (1233, vec![]),
        (1800, vec![]),
        (1833, vec![seen(2, face_at(450))]),
    ] {
        assert_eq!(once.step(t, &tracks), twice.step(t, &tracks), "{t}");
        assert_eq!(once.rects(), twice.rects(), "{t}");
    }
}

#[test]
fn a_silence_before_any_frame_changes_only_the_plan() {
    // Catches a silence that starts a run of its own.
    let mut rig = Rig::new();
    rig.policy.capture_silence(&mut rig.plan);
    assert!(rig.policy.run.is_none());
    assert!(rig.records().is_empty());
    assert_eq!(
        (rig.plan.stamp(), rig.plan.policy()),
        (None, PolicyOutput::Neutral)
    );
    assert_eq!(rig.step(0, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.step(GRACE, &[]), PolicyOutput::Neutral);
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(GRACE + 1, &[]), lost);
}

#[test]
fn a_silence_before_the_first_frame_with_tracks_keeps_the_run_in_start_up() {
    // Catches a silence that ends the run, or that closes the start-up
    // window of a run that has seen only a tracker error.
    let mut rig = Rig::new();
    assert_eq!(rig.feed(0, Err(TRACK_ERROR)), PolicyOutput::Neutral);
    rig.policy.capture_silence(&mut rig.plan);
    assert!(rig.policy.run.is_some_and(|run| run.started.is_none()));
    assert_eq!(rig.step(600, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.step(600 + GRACE, &[]), PolicyOutput::Neutral);
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(601 + GRACE, &[]), lost);
}

#[test]
fn after_a_silence_a_model_that_returns_nothing_is_neutral_and_the_remembered_region_is_kept() {
    // Catches a silence that leaves the start-up window closed (the empty
    // frame would follow the setting) or that resets (face 1's region would
    // be gone beside face 2).
    let mut rig = rig_with_a_remembered_face();
    rig.policy.capture_silence(&mut rig.plan);
    assert_eq!(rig.step(1000, &[]), PolicyOutput::Neutral);
    assert!(rig.rects().is_empty());
    assert_still_remembered(&mut rig, 1100);
}

#[test]
fn after_a_silence_a_model_error_is_neutral_and_changes_nothing() {
    // Catches an error that opens the start-up window or changes a record.
    let detect_error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    let mut rig = rig_with_a_remembered_face();
    rig.policy.capture_silence(&mut rig.plan);
    let before = rig.records();
    assert_eq!(rig.feed(1000, Err(detect_error)), PolicyOutput::Neutral);
    assert!(rig.rects().is_empty());
    assert_eq!(rig.records(), before);
    // The start-up window opens at the next frame with tracks, not at the
    // error: 1600 is in it, though more than a grace period after 1000.
    assert_eq!(rig.step(1100, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.step(1100 + GRACE, &[]), PolicyOutput::Neutral);
    assert_still_remembered(&mut rig, 1700);
}

#[test]
fn reset_still_forgets_everything() {
    // Catches a `reset` weakened into a silence: the records, the neutral
    // window and the time floor all go.
    let mut rig = Rig::new();
    rig.step(10_000, &[seen(1, face_at(50)), seen(2, face_at(450))]);
    rig.step(11_200, &[seen(2, face_at(450))]);
    assert_eq!(rig.step(11_233, &crowd()), PolicyOutput::Neutral);
    rig.policy.reset(&mut rig.plan);
    assert!(rig.policy.run.is_none());
    assert!(rig.records().is_empty());
    let face = [seen(2, face_at(450))];
    assert_eq!(rig.step(5000, &face), PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 1);
}

#[test]
fn a_silence_then_a_refused_frame_opens_both_windows_at_that_frame() {
    // Catches a refused frame after a silence that opens the start-up window
    // elsewhere than at itself, or a neutral window that ends too early.
    let mut rig = Rig::new();
    rig.face_lost = FaceLostSetting::ShowAsIs;
    rig.step(0, &[]);
    assert_eq!(rig.step(GRACE + 1, &[]), BARE);
    rig.policy.capture_silence(&mut rig.plan);
    assert_eq!(rig.step(1000, &crowd()), PolicyOutput::Neutral);
    assert_eq!(rig.step(1000 + GRACE, &[]), PolicyOutput::Neutral);
    assert_eq!(rig.step(1001 + GRACE, &[]), BARE);
}

#[test]
fn reset_after_a_silence_forgets_everything() {
    // Catches a silence that leaves something a later `reset` does not clear.
    let mut rig = rig_with_a_remembered_face_beside_a_detected_one();
    rig.policy.capture_silence(&mut rig.plan);
    rig.policy.reset(&mut rig.plan);
    assert!(rig.policy.run.is_none());
    assert!(rig.records().is_empty());
}

// Only a confirmed track is remembered (ADR-0004, its amendment on
// confirmed tracks). `seen` and `predicted` build confirmed tracks, as
// `FaceTrack::new` does; these build the tracker's unconfirmed ones.

fn unconfirmed(id: u32, rect: PixelRect) -> FaceTrack {
    seen(id, rect).with_confirmed(false)
}

fn predicted_unconfirmed(id: u32, rect: PixelRect, lost_ms: u64) -> FaceTrack {
    predicted(id, rect, lost_ms).with_confirmed(false)
}

/// A steady confirmed face far from every other place in these tests.
fn steady() -> FaceTrack {
    seen(2, face_at(450))
}

/// Whether the plan has a region equal to the remembered region of
/// `face_box` with no prediction.
fn has_remembered_region_of(rig: &Rig, face_box: PixelRect) -> bool {
    let region = clipped(held_region_for(face_box, None, rig.margin));
    rig.rects().contains(&region)
}

fn record_tracks(rig: &Rig) -> Vec<Option<TrackId>> {
    rig.records().iter().map(|(track, _, _)| *track).collect()
}

/// Face 1 at x = 50 remembered beside the steady face 2, which is detected
/// on every frame.
fn rig_with_face_1_remembered_beside_a_steady_face() -> Rig {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(50)), steady()]);
    assert_eq!(rig.step(600, &[steady()]), PolicyOutput::Covered);
    assert!(has_remembered_region_of(&rig, face_at(50)));
    rig
}

#[test]
fn an_unconfirmed_track_is_not_remembered_after_the_grace_period() {
    let mut rig = Rig::new();
    rig.step(0, &[unconfirmed(2, face_at(50)), seen(1, face_at(450))]);
    let output = rig.step(GRACE + 100, &[seen(1, face_at(450))]);
    assert_eq!(output, PolicyOutput::Covered);
    let regions: Vec<_> = rig.plan.regions().iter().map(CoverRegion::track).collect();
    assert_eq!(regions, [Some(TrackId(1))]);
    assert_eq!(rig.records().len(), 1);
}

#[test]
fn an_unconfirmed_track_is_still_held_for_the_grace_period() {
    let mut rig = Rig::new();
    rig.step(0, &[unconfirmed(1, face_at(100))]);
    for t in [100, GRACE] {
        assert_eq!(rig.step(t, &[]), PolicyOutput::Holding, "{t}");
        assert!(rig.covers(face_at(100)), "{t}");
    }
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(GRACE + 1, &[]), lost);
    assert!(rig.records().is_empty());
}

#[test]
fn a_confirmed_track_is_remembered() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(2, face_at(50)), seen(1, face_at(450))]);
    let output = rig.step(GRACE + 100, &[seen(1, face_at(450))]);
    assert_eq!(output, PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 2);
    assert!(has_remembered_region_of(&rig, face_at(50)));
}

/// Face 1 remembered, then detected once as unconfirmed track 5 on its
/// place at 700 ms, and that track no longer reported at 1300 ms.
fn rig_after_a_single_redetection() -> Rig {
    let mut rig = rig_with_face_1_remembered_beside_a_steady_face();
    let once = [unconfirmed(5, face_at(50)), steady()];
    assert_eq!(rig.step(700, &once), PolicyOutput::Covered);
    assert_eq!(rig.step(1300, &[steady()]), PolicyOutput::Covered);
    rig
}

#[test]
fn a_single_redetection_of_a_remembered_face_keeps_it_remembered() {
    let rig = rig_after_a_single_redetection();
    assert_eq!(rig.rects().len(), 2);
    assert!(has_remembered_region_of(&rig, face_at(50)));
}

#[test]
fn a_face_confirmed_by_inheritance_redetected_under_its_own_id_stays_confirmed() {
    let mut rig = rig_after_a_single_redetection();
    // Track 5's own record is remembered; its detection ends it and takes
    // its confirmation, the id having left the inherited table at 1300.
    let again = [unconfirmed(5, face_at(50)), steady()];
    assert_eq!(rig.step(1400, &again), PolicyOutput::Covered);
    assert_eq!(rig.step(2000, &[steady()]), PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 2);
    assert!(has_remembered_region_of(&rig, face_at(50)));
}

/// Face 1 remembered; unconfirmed track 3, recorded since 0 ms, walks from
/// x = 250 into face 1's remembered region at 666 ms and is then predicted
/// at 1000 ms, within its grace.
fn rig_with_a_walking_track_that_inherits() -> Rig {
    let mut rig = Rig::new();
    rig.step(
        0,
        &[seen(1, face_at(50)), steady(), unconfirmed(3, face_at(250))],
    );
    rig.step(300, &[steady(), unconfirmed(3, face_at(250))]);
    for (t, x) in [(600, 250), (633, 180), (666, 120)] {
        let tracks = [steady(), unconfirmed(3, face_at(x))];
        assert_eq!(rig.step(t, &tracks), PolicyOutput::Covered, "{t}");
    }
    // Track 3 kept its record all along: it walked, it was never new.
    assert!(record_tracks(&rig).contains(&Some(TrackId(3))));
    let held = [steady(), predicted_unconfirmed(3, face_at(120), 334)];
    assert_eq!(rig.step(1000, &held), PolicyOutput::Holding);
    rig
}

#[test]
fn a_tracked_unconfirmed_face_meeting_a_confirmed_remembered_region_inherits() {
    let mut rig = rig_with_a_walking_track_that_inherits();
    let lost = [steady(), predicted_unconfirmed(3, face_at(120), 534)];
    assert_eq!(rig.step(1200, &lost), PolicyOutput::Covered);
    assert!(rig.covers(face_at(120)));
    // Past the tracker's 1 s buffer: no longer reported.
    assert_eq!(rig.step(1700, &[steady()]), PolicyOutput::Covered);
    assert!(rig.covers(face_at(120)));
    // The id leaves the table on the first frame past the record's grace,
    // so only the record's own latch, set by the kept record's updates,
    // keeps it.
    let mut rig = rig_with_a_walking_track_that_inherits();
    assert_eq!(rig.step(1200, &[steady()]), PolicyOutput::Covered);
    assert!(rig.covers(face_at(120)));
}

#[test]
fn a_detection_on_a_held_record_does_not_inherit() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(50)), seen(3, face_at(450))]);
    let inside = [unconfirmed(2, face_at(60)), seen(3, face_at(450))];
    assert_eq!(rig.step(100, &inside), PolicyOutput::Holding);
    assert_eq!(
        rig.step(700, &[seen(3, face_at(450))]),
        PolicyOutput::Covered
    );
    let tracks = record_tracks(&rig);
    assert_eq!(tracks.len(), 2, "{tracks:?}");
    assert!(tracks.contains(&Some(TrackId(1))) && tracks.contains(&Some(TrackId(3))));
    assert!(!has_remembered_region_of(&rig, face_at(60)));
}

#[test]
fn a_false_detection_inside_a_confirmed_remembered_region_inherits_and_is_remembered() {
    let mut rig = rig_with_face_1_remembered_beside_a_steady_face();
    let false_one = [unconfirmed(9, face_at(80)), steady()];
    assert_eq!(rig.step(700, &false_one), PolicyOutput::Covered);
    assert_eq!(rig.step(1300, &[steady()]), PolicyOutput::Covered);
    assert!(has_remembered_region_of(&rig, face_at(80)));
    assert!(!has_remembered_region_of(&rig, face_at(50)));
}

#[test]
fn two_detections_meeting_one_confirmed_remembered_region_both_inherit() {
    let mut rig = rig_with_face_1_remembered_beside_a_steady_face();
    let two = [
        unconfirmed(7, face_at(50)),
        unconfirmed(8, face_at(70)),
        steady(),
    ];
    assert_eq!(rig.step(700, &two), PolicyOutput::Covered);
    assert_eq!(rig.step(1300, &[steady()]), PolicyOutput::Covered);
    assert!(has_remembered_region_of(&rig, face_at(50)));
    assert!(has_remembered_region_of(&rig, face_at(70)));
}

#[test]
fn an_unconfirmed_face_missed_past_the_grace_and_detected_again_under_its_id_is_covered() {
    let face = face_at(100);
    let mut rig = Rig::new();
    rig.step(0, &[unconfirmed(1, face)]);
    let held = [predicted_unconfirmed(1, face, 500)];
    assert_eq!(rig.step(500, &held), PolicyOutput::Holding);
    assert_eq!(
        rig.step(600, &[unconfirmed(1, face)]),
        PolicyOutput::Covered
    );
    assert!(rig.covers(face));
    assert_eq!(rig.records().len(), 1);
}

#[test]
fn a_track_confirmed_by_inheritance_whose_record_was_ended_is_remembered_when_predicted_again() {
    let mut rig = rig_with_face_1_remembered_beside_a_steady_face();
    let place = face_at(50);
    assert_eq!(
        rig.step(700, &[unconfirmed(3, place), steady()]),
        PolicyOutput::Covered
    );
    let lost = [predicted_unconfirmed(3, place, 600), steady()];
    assert_eq!(rig.step(1300, &lost), PolicyOutput::Covered);
    // One detection elsewhere inside track 3's remembered region ends that
    // record; its own held region does not reach face 1's place.
    let elsewhere = rect(110, 160, 20, 20);
    let ending = [
        predicted_unconfirmed(3, place, 633),
        unconfirmed(4, elsewhere),
        steady(),
    ];
    assert_eq!(rig.step(1333, &ending), PolicyOutput::Covered);
    assert!(!record_tracks(&rig).contains(&Some(TrackId(3))));
    let predicted_again = [predicted_unconfirmed(3, place, 666), steady()];
    assert_eq!(rig.step(1366, &predicted_again), PolicyOutput::Holding);
    assert!(record_tracks(&rig).contains(&Some(TrackId(3))));
    assert!(rig.covers(place));
    // Past the tracker's buffer, no track of these reported.
    assert_eq!(rig.step(2500, &[steady()]), PolicyOutput::Covered);
    assert!(rig.covers(place));
}

/// A 4x4 box in grid cell `cell`, as `grid` places them.
fn cell(cell: u32) -> PixelRect {
    let x = i32::try_from(cell % 16 * 40).unwrap();
    let y = i32::try_from(cell / 16 * 40).unwrap();
    rect(x, y, 4, 4)
}

fn inherited_slots_of(rig: &Rig, id: u32) -> usize {
    let slots = rig.policy.inherited.iter();
    slots.filter(|slot| **slot == Some(TrackId(id))).count()
}

/// Confirmed detections with ids `first..first + count` in cells 64 on.
fn others(first: u32, count: u32) -> Vec<FaceTrack> {
    (0..count).map(|k| seen(first + k, cell(64 + k))).collect()
}

#[test]
fn an_id_that_inherits_twice_takes_one_slot() {
    const T: u32 = 500;
    let mut rig = Rig::new();
    rig.step(0, &grid(0, 32));
    rig.step(600, &[]);
    // Track T inherits from the records in cells 0 and 1.
    rig.step(700, &[unconfirmed(T, cell(0))]);
    rig.step(733, &[unconfirmed(T, cell(1))]);
    assert_eq!(inherited_slots_of(&rig, T), 1);
    // 31 more faces fill the table to 63 records.
    let mut tracks = vec![unconfirmed(T, cell(1))];
    tracks.extend(others(200, 31));
    // T's released record in cell 0 is still held.
    assert_eq!(rig.step(766, &tracks), PolicyOutput::Holding);
    assert_eq!(rig.records().len(), 63);
    // On a frame refused for a full table, T's detection does not end the
    // record in cell 2.
    let mut refused = vec![unconfirmed(T, cell(2))];
    refused.extend(others(200, 29));
    refused.extend([seen(900, cell(120)), seen(901, cell(121))]);
    assert_eq!(rig.step(800, &refused), PolicyOutput::Neutral);
    assert!(
        rig.records()
            .iter()
            .any(|(_, last_box, _)| *last_box == cell(2))
    );
    // The next accepted frame ends it and takes it, in the same slot.
    let mut accepted = vec![unconfirmed(T, cell(2))];
    accepted.extend(others(200, 31));
    assert_eq!(rig.step(833, &accepted), PolicyOutput::Neutral);
    assert!(
        !rig.records()
            .iter()
            .any(|(t, b, _)| *b == cell(2) && *t != Some(TrackId(T)))
    );
    assert_eq!(inherited_slots_of(&rig, T), 1);
    // 31 more tracks inherit, one remembered record each, beside T.
    let newcomers: Vec<u32> = (0..32).filter(|k| *k != 2).collect();
    let mut many = vec![predicted_unconfirmed(T, cell(2), 567)];
    many.extend(newcomers.iter().map(|k| unconfirmed(600 + k, cell(*k))));
    assert_eq!(rig.step(1400, &many), PolicyOutput::Covered);
    let ids = newcomers.iter().map(|k| 600 + k).chain([T]);
    for id in ids {
        let stale = predicted_unconfirmed(id, cell(0), 600);
        assert!(rig.policy.confirmed_for_policy(&stale), "{id}");
    }
    // None of them reported: every record stays remembered.
    assert_eq!(
        rig.step(2000, &[seen(999, cell(150))]),
        PolicyOutput::Covered
    );
    for k in 0..32 {
        assert!(rig.covers(cell(k)), "cell {k}");
    }
}

#[test]
fn a_frame_refused_for_a_full_table_passes_no_confirmation_on() {
    let (mut rig, staying) = rig_with_a_full_table();
    let before = rig.records();
    // Track 100 inside face 0's remembered region, and one more newcomer:
    // two new tracks, one slot that face 0's ending would free.
    let mut refused = staying[..30].to_vec();
    refused.extend([
        unconfirmed(100, rect(0, 0, 4, 4)),
        seen(101, rect(600, 440, 4, 4)),
    ]);
    assert_eq!(rig.step(800, &refused), PolicyOutput::Neutral);
    assert_eq!(rig.records(), before);
    // Past its grace and the window, track 100 makes no record: a record
    // would find the table full and refuse the frame.
    let mut lost = staying.clone();
    lost.push(predicted_unconfirmed(100, rect(0, 0, 4, 4), 600));
    assert_eq!(rig.step(1400, &lost), PolicyOutput::Covered);
    assert!(!record_tracks(&rig).contains(&Some(TrackId(100))));
    assert!(rig.covers(rect(0, 0, 4, 4)));
}

#[test]
fn a_reset_forgets_inherited_confirmation_but_not_the_trackers() {
    let mut rig = rig_with_face_1_remembered_beside_a_steady_face();
    let tracks = [unconfirmed(3, face_at(50)), seen(4, face_at(250)), steady()];
    assert_eq!(rig.step(700, &tracks), PolicyOutput::Covered);
    rig.policy.reset(&mut rig.plan);
    assert_eq!(rig.step(800, &tracks), PolicyOutput::Covered);
    let lost = [
        predicted_unconfirmed(3, face_at(50), 600),
        predicted(4, face_at(250), 600),
        steady(),
    ];
    assert_eq!(rig.step(1400, &lost), PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 2);
    assert!(rig.covers(face_at(250)));
    assert!(!rig.covers(face_at(50)));
}

#[test]
fn inherited_ids_of_tracks_no_longer_reported_are_dropped() {
    let place = face_at(50);
    let mut rig = rig_with_face_1_remembered_beside_a_steady_face();
    for i in 0..33 {
        let t = 600 + 600 * (u64::from(i) + 1);
        let once = [unconfirmed(10 + i, place), steady()];
        assert_eq!(rig.step(t, &once), PolicyOutput::Covered, "{i}");
    }
    assert_eq!(rig.step(21_000, &[steady()]), PolicyOutput::Covered);
    assert!(has_remembered_region_of(&rig, place));
}

#[test]
fn a_new_generation_forgets_inherited_confirmation() {
    let mut rig = rig_with_face_1_remembered_beside_a_steady_face();
    let tracks = [unconfirmed(3, face_at(50)), steady()];
    assert_eq!(rig.step(700, &tracks), PolicyOutput::Covered);
    rig.new_generation();
    assert_eq!(rig.step(800, &tracks), PolicyOutput::Covered);
    let lost = [predicted_unconfirmed(3, face_at(50), 600), steady()];
    assert_eq!(rig.step(1400, &lost), PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 1);
    assert!(!record_tracks(&rig).contains(&Some(TrackId(3))));
}

#[test]
fn a_confirmed_face_held_through_a_tracker_error_stays_remembered() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(50)), seen(2, face_at(450))]);
    assert_eq!(rig.feed(100, Err(TRACK_ERROR)), PolicyOutput::Neutral);
    let renamed = [unconfirmed(3, face_at(450))];
    for t in [133, 400] {
        assert_eq!(rig.step(t, &renamed), PolicyOutput::Neutral, "{t}");
    }
    for t in [700, 1300] {
        assert_eq!(rig.step(t, &renamed), PolicyOutput::Covered, "{t}");
        assert!(has_remembered_region_of(&rig, face_at(50)), "{t}");
    }
}

#[test]
fn a_stale_prediction_in_the_frame_its_record_is_freed_makes_no_record() {
    let mut rig = Rig::new();
    rig.step(0, &[unconfirmed(1, face_at(50)), steady()]);
    let tracks = [predicted_unconfirmed(1, face_at(50), 600), steady()];
    assert_eq!(rig.step(600, &tracks), PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 1);
    assert_eq!(rig.records().len(), 1);
}

#[test]
fn an_unconfirmed_record_freed_while_its_track_is_within_the_trackers_grace_is_held_again() {
    // The error frames stand in for any frame the tracker took in and the
    // policy did not; in the product that is a frame refused for a full
    // table. The policy's last detection stays at 0 while the tracker's
    // moves to 400.
    let segment_error = StageError {
        stage: Stage::Segment,
        recovery: Recovery::Retry,
    };
    let face = face_at(100);
    let mut rig = Rig::new();
    rig.step(0, &[unconfirmed(1, face)]);
    for t in [100, 200, 300, 400] {
        assert_eq!(rig.feed(t, Err(segment_error)), PolicyOutput::Neutral);
    }
    for (t, lost) in [(600, 200), (900, 500)] {
        let held = [predicted_unconfirmed(1, face, lost)];
        assert_eq!(rig.step(t, &held), PolicyOutput::Holding, "{t}");
        assert!(rig.covers(face), "{t}");
    }
    let gone = [predicted_unconfirmed(1, face, 501)];
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(rig.step(901, &gone), lost);
    assert!(rig.records().is_empty());
}

#[test]
fn an_unconfirmed_face_detected_again_after_detect_errors_past_the_grace_is_covered() {
    let detect_error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    let face = face_at(100);
    let mut rig = Rig::new();
    rig.step(0, &[unconfirmed(1, face)]);
    for t in [100, 300, 500, 700] {
        assert_eq!(rig.feed(t, Err(detect_error)), PolicyOutput::Neutral);
    }
    assert_eq!(
        rig.step(800, &[unconfirmed(1, face)]),
        PolicyOutput::Covered
    );
    assert!(rig.covers(face));
    assert_eq!(rig.records().len(), 1);
}

#[test]
fn a_forgotten_record_frees_its_slot() {
    let mut rig = Rig::new();
    let first: Vec<_> = grid(0, 32)
        .into_iter()
        .map(|t| t.with_confirmed(false))
        .collect();
    assert_eq!(rig.step(0, &first), PolicyOutput::Covered);
    assert_eq!(rig.step(400, &grid(32, 32)), PolicyOutput::Holding);
    assert_eq!(rig.records().len(), 64);
    let mut with_newcomer = grid(32, 31);
    let newcomer = rect(600, 440, 4, 4);
    with_newcomer.push(seen(100, newcomer));
    let output = rig.step(700, &with_newcomer);
    assert_ne!(output, PolicyOutput::Neutral);
    assert!(rig.covers(newcomer));
}

#[test]
fn a_new_generation_forgets_confirmation() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(50))]);
    rig.new_generation();
    let tracks = [unconfirmed(1, face_at(50)), steady()];
    assert_eq!(rig.step(100, &tracks), PolicyOutput::Covered);
    assert_eq!(rig.step(700, &[steady()]), PolicyOutput::Covered);
    assert_eq!(rig.rects().len(), 1);
}

#[test]
fn capture_silence_keeps_confirmation() {
    let mut rig = Rig::new();
    rig.step(0, &[seen(1, face_at(50))]);
    rig.policy.capture_silence(&mut rig.plan);
    let tracks = [unconfirmed(1, face_at(50)), steady()];
    assert_eq!(rig.step(100, &tracks), PolicyOutput::Covered);
    assert_eq!(rig.step(700, &[steady()]), PolicyOutput::Covered);
    assert!(has_remembered_region_of(&rig, face_at(50)));
}

// ---------------------------------------------------------------------------
// Covering switched off (ADR-0004, amendment of 2026-12-13).

/// Runs `script` on two fresh rigs, its last frame under `On` and under
/// `Off` (`script` sets `rig.covering` from its argument before that frame),
/// and returns both outputs; a `NotCovering` plan is checked to carry no
/// region and no stand.
fn on_and_off(script: impl Fn(&mut Rig, Covering) -> PolicyOutput) -> (PolicyOutput, PolicyOutput) {
    let on = script(&mut Rig::new(), Covering::On);
    let mut rig = Rig::new();
    let off = script(&mut rig, Covering::Off);
    if off == PolicyOutput::NotCovering {
        assert!(
            rig.plan.regions().is_empty(),
            "a not-covering plan with regions"
        );
        assert_eq!(rig.plan.stand(), None);
    }
    (on, off)
}

#[test]
fn covering_off_replaces_every_output_but_neutral() {
    let face = seen(1, face_at(100));
    let covered = |rig: &mut Rig, covering| {
        rig.covering = covering;
        rig.step(0, &[face])
    };
    let holding = |rig: &mut Rig, covering| {
        rig.step(0, &[face]);
        rig.covering = covering;
        rig.step(100, &[])
    };
    let no_person = |rig: &mut Rig, covering| {
        rig.step(0, &[]);
        rig.person = PersonSignal::Absent;
        rig.covering = covering;
        rig.step(GRACE + 1, &[])
    };
    let mut replaced = vec![
        (on_and_off(covered), PolicyOutput::Covered),
        (on_and_off(holding), PolicyOutput::Holding),
        (on_and_off(no_person), PolicyOutput::NoPerson),
    ];
    for setting in SETTINGS {
        let lost = move |rig: &mut Rig, covering| {
            rig.face_lost = setting;
            rig.step(0, &[]);
            rig.covering = covering;
            rig.step(GRACE + 1, &[])
        };
        replaced.push((on_and_off(lost), PolicyOutput::FaceNotFound(setting)));
    }
    for ((on, off), expected) in replaced {
        assert_eq!(on, expected, "the premise");
        assert_eq!(off, PolicyOutput::NotCovering, "{expected:?}");
    }

    let detect_error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    let crowd: Vec<_> = (0..=CoverPolicy::MAX_FACES)
        .map(|i| {
            seen(
                u32::try_from(i).unwrap(),
                face_at(10 * i32::try_from(i).unwrap()),
            )
        })
        .collect();
    let inference_error = |rig: &mut Rig, covering| {
        rig.step(0, &[face]);
        rig.covering = covering;
        rig.feed(33, Err(detect_error))
    };
    let too_many = |rig: &mut Rig, covering| {
        rig.step(0, &[face]);
        rig.covering = covering;
        rig.step(33, &crowd)
    };
    let earlier_time = |rig: &mut Rig, covering| {
        rig.step(100, &[face]);
        rig.covering = covering;
        rig.step(50, &[face])
    };
    let neutral_window = |rig: &mut Rig, covering| {
        rig.step(0, &[face]);
        rig.step(33, &crowd);
        rig.covering = covering;
        rig.step(66, &[face])
    };
    let start_up = |rig: &mut Rig, covering| {
        rig.covering = covering;
        rig.step(0, &[])
    };
    for (name, kept) in [
        ("inference error", on_and_off(inference_error)),
        ("too many tracks", on_and_off(too_many)),
        ("an earlier capture time", on_and_off(earlier_time)),
        ("the neutral window", on_and_off(neutral_window)),
        ("start-up with no face", on_and_off(start_up)),
    ] {
        assert_eq!(
            kept,
            (PolicyOutput::Neutral, PolicyOutput::Neutral),
            "{name}"
        );
    }
}

#[test]
fn a_not_covering_plan_carries_no_region_and_no_stand() {
    let mut rig = Rig::new();
    rig.covering = Covering::Off;
    let faces = [seen(1, face_at(100)), seen(2, face_at(300))];
    assert_eq!(rig.step(0, &faces), PolicyOutput::NotCovering);
    assert!(rig.rects().is_empty());
    assert_eq!(rig.plan.stand(), None);
    assert_eq!(rig.step(100, &faces[..1]), PolicyOutput::NotCovering);
    assert!(rig.rects().is_empty());
    // R10 under `Off`: a face wholly outside the frame. Under `On` its plan
    // has no region left and is `Neutral`; under `Off` no region is made, so
    // the frame is `NotCovering`: the one case in which `Off` gives
    // `NotCovering` where `On` gives `Neutral`.
    let outside = [seen(3, rect(-400, 100, 40, 40))];
    let (on, off) = on_and_off(|rig, covering| {
        rig.covering = covering;
        rig.step(0, &outside)
    });
    assert_eq!(
        (on, off),
        (PolicyOutput::Neutral, PolicyOutput::NotCovering)
    );
}

mod candidate;
mod hold;
