// SPDX-License-Identifier: GPL-3.0-or-later
//! Named synthetic sequences fed through the cover policy and `compose`,
//! judged frame by frame and pixel by pixel by a ledger keyed by
//! ground-truth identity (`sequences/`).
//!
//! The tests come in four groups: the ledger's own tests (each feeds it a
//! hand-made or deliberately broken output and expects a rejection, beside
//! the correct output it accepts); the builder's refusals, one per rule; the
//! scenarios, each under every face-lost setting and margin; and, to show
//! the suite is not vacuous, one test per deliberately wrong policy that a
//! named scenario must reject.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

mod sequences;

use garim_core::{
    CaptureGeneration, CaptureTime, CoverMargin, CoverPlan, CoverPolicy, CoverRegion, Covering,
    FaceLostSetting, Fallback, FrameBuffer, FrameSize, OutputLoan, PersonSignal, PixelFormat,
    PixelPoint, PixelRect, PolicyConfig, PolicyInput, PolicyOutput, Recovery, RegionDraw, Slot,
    Stage, StageError, StandRequest, TrackId, compose,
};
use sequences::mask_scenarios::{self as mask, Dropping};
use sequences::scenarios::{self, Arrival, MARGINS, SETTINGS, face, ms, still};
use sequences::wrong;
use sequences::{
    CAMERA, CLOCK_START_MS, Face, FrameStep, GRACE_MS, Ledger, MARKER, MaskLedger, MaskOutcome,
    NEUTRAL, Observed, Outcome, PlanSeen, RegionSeen, RegionsOnlyCover, STAND_IN, Script, Sequence,
    Step, jitter, jittered,
};
use std::time::Duration;

const DEFAULT: (FaceLostSetting, CoverMargin) =
    (FaceLostSetting::StrongBlur, CoverMargin::Generous);

// ---------------------------------------------------------------------------
// The ledger's own tests.

/// What a hand-made output frame looks like.
#[derive(Clone)]
enum Paint {
    /// The neutral fill everywhere.
    Neutral,
    /// The camera picture everywhere.
    Camera,
    /// The whole-frame stand-in everywhere.
    StandIn,
    /// The camera picture with the marker inside these rectangles.
    MarkerOver(Vec<PixelRect>),
}

fn picture(size: FrameSize, paint: &Paint) -> FrameBuffer {
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let fill = match paint {
        Paint::Neutral => NEUTRAL,
        Paint::Camera | Paint::MarkerOver(_) => CAMERA,
        Paint::StandIn => STAND_IN,
    };
    let width = size.width() as usize;
    let mut view = buffer.frame_mut();
    for (at, pixel) in view
        .plane_mut()
        .0
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
    {
        let point = PixelPoint {
            x: (at % width) as i32,
            y: (at / width) as i32,
        };
        let marked = match paint {
            Paint::MarkerOver(rects) => rects.iter().any(|r| r.contains(point)),
            _ => false,
        };
        let value = if marked { MARKER } else { fill };
        *pixel = [value, value, value, 0xFF];
    }
    buffer
}

/// Judges the frames of `sequence` against hand-made outputs, one per frame
/// step in order; returns the first rejection.
fn judge_by_hand(sequence: &Sequence, outputs: &[(PolicyOutput, Paint)]) -> Result<(), String> {
    let mut ledger = Ledger::new();
    let frames = sequence.steps.iter().filter_map(|step| match step {
        Step::Frame(frame) => Some(frame),
        Step::NewGeneration(_) | Step::CaptureError | Step::CaptureSilence => None,
    });
    assert_eq!(
        frames.clone().count(),
        outputs.len(),
        "one output per frame"
    );
    for (frame, (policy, paint)) in frames.zip(outputs) {
        let buffer = picture(sequence.size, paint);
        let time = CaptureTime::from_duration(Duration::ZERO);
        let plane = buffer.frame(CaptureGeneration::next(), 0, time).plane();
        let observed = Observed {
            policy: *policy,
            plane,
            size: sequence.size,
        };
        ledger.judge(frame, &observed)?;
    }
    Ok(())
}

/// The still face's box grown by 2 px: what a cover drawn over it looks
/// like, jitter included.
fn over_still() -> Paint {
    let r = still();
    Paint::MarkerOver(vec![PixelRect {
        x: r.x - 2,
        y: r.y - 2,
        width: r.width + 4,
        height: r.height + 4,
    }])
}

fn one_detected_frame() -> Sequence {
    let mut script = Script::new("one_detected_frame", DEFAULT.0, DEFAULT.1);
    script.frame(0, &[Face::detected(1, 1, still())]);
    script.build().unwrap()
}

#[test]
fn ledger_rejects_a_bare_pixel_inside_a_detected_face() {
    let sequence = one_detected_frame();
    let bare = judge_by_hand(&sequence, &[(PolicyOutput::Covered, Paint::Camera)]);
    assert!(bare.is_err_and(|why| why.contains("bare")));
    assert_eq!(
        judge_by_hand(&sequence, &[(PolicyOutput::Covered, over_still())]),
        Ok(())
    );
}

#[test]
fn ledger_rejects_face_not_found_while_a_face_is_detected() {
    let sequence = one_detected_frame();
    let blurred = (
        PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur),
        Paint::StandIn,
    );
    assert!(judge_by_hand(&sequence, &[blurred]).is_err_and(|why| why.contains("state")));
}

/// Detected on the first frame, lost (no report) on the second, 33 ms on.
fn detected_then_missed() -> Sequence {
    let mut script = Script::new("detected_then_missed", DEFAULT.0, DEFAULT.1);
    script.frame(0, &[Face::detected(1, 1, still())]);
    script.frame(33, &[Face::unreported(1, still())]);
    script.build().unwrap()
}

#[test]
fn ledger_rejects_face_not_found_while_a_face_is_held() {
    let sequence = detected_then_missed();
    let first = (PolicyOutput::Covered, over_still());
    let blurred = (
        PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur),
        Paint::StandIn,
    );
    let verdict = judge_by_hand(&sequence, &[first.clone(), blurred]);
    assert!(verdict.is_err_and(|why| why.contains("state")));
    let held = (PolicyOutput::Holding, over_still());
    assert_eq!(judge_by_hand(&sequence, &[first, held]), Ok(()));
}

#[test]
fn ledger_rejects_no_person_under_an_unknown_signal() {
    let mut script = Script::new("nobody", DEFAULT.0, DEFAULT.1);
    script.frame(0, &[]);
    script.frame(600, &[]);
    let sequence = script.build().unwrap();
    let start_up = (PolicyOutput::Neutral, Paint::Neutral);
    let no_person = (PolicyOutput::NoPerson, Paint::Camera);
    let verdict = judge_by_hand(&sequence, &[start_up.clone(), no_person]);
    assert!(verdict.is_err_and(|why| why.contains("NoPerson")));
    let blurred = (
        PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur),
        Paint::StandIn,
    );
    assert_eq!(judge_by_hand(&sequence, &[start_up, blurred]), Ok(()));
}

#[test]
fn ledger_rejects_a_frame_that_is_not_neutral_after_an_inference_error() {
    let mut script = Script::new("error", DEFAULT.0, DEFAULT.1);
    script.frame(0, &[Face::detected(1, 1, still())]);
    let error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    script.error(33, error, &[Face::detected(1, 1, still())]);
    let sequence = script.build().unwrap();
    let first = (PolicyOutput::Covered, over_still());
    let covered = (PolicyOutput::Covered, over_still());
    let verdict = judge_by_hand(&sequence, &[first.clone(), covered]);
    assert!(
        verdict.is_err_and(|why| why.contains("an inference error requires Neutral, got Covered"))
    );
    // Labelled neutral is not enough: the pixels must be the neutral fill.
    let mislabelled = (PolicyOutput::Neutral, Paint::StandIn);
    assert!(
        judge_by_hand(&sequence, &[first.clone(), mislabelled])
            .is_err_and(|why| why.contains("pixel"))
    );
    let neutral = (PolicyOutput::Neutral, Paint::Neutral);
    assert_eq!(judge_by_hand(&sequence, &[first, neutral]), Ok(()));
}

/// Detected on the first frame, then hidden for 600 ms, past the grace.
fn lost_past_the_grace(setting: FaceLostSetting) -> Sequence {
    let mut script = Script::new("lost_past_the_grace", setting, CoverMargin::Generous);
    script.frame(0, &[Face::detected(1, 1, still())]);
    script.frame(600, &[Face::unreported(1, still())]);
    script.build().unwrap()
}

#[test]
fn ledger_requires_the_warning_state_when_a_lost_face_is_shown() {
    let first = (PolicyOutput::Covered, over_still());
    let shown = |state| (state, Paint::Camera);
    let show_as_is = lost_past_the_grace(FaceLostSetting::ShowAsIs);
    let warned = shown(PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs));
    assert_eq!(judge_by_hand(&show_as_is, &[first.clone(), warned]), Ok(()));
    let unwarned = shown(PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur));
    assert!(judge_by_hand(&show_as_is, &[first.clone(), unwarned.clone()]).is_err());
    let no_person = shown(PolicyOutput::NoPerson);
    assert!(judge_by_hand(&show_as_is, &[first.clone(), no_person]).is_err());
    // Under strong blur the right state with camera pixels is still wrong.
    let blur = lost_past_the_grace(FaceLostSetting::StrongBlur);
    let verdict = judge_by_hand(&blur, &[first, unwarned]);
    assert!(verdict.is_err_and(|why| why.contains("bare")));
}

#[test]
fn ledger_counts_a_bare_never_detected_face_as_a_residual_not_a_failure() {
    let mut script = Script::new("residual", DEFAULT.0, DEFAULT.1);
    script.frame(
        0,
        &[
            Face::detected(1, 1, still()),
            Face::unreported(2, face(20, 57)),
        ],
    );
    let sequence = script.build().unwrap();
    let Step::Frame(step) = &sequence.steps[0] else {
        panic!("the sequence is one frame");
    };
    let buffer = picture(sequence.size, &over_still());
    let time = CaptureTime::from_duration(Duration::ZERO);
    let observed = Observed {
        policy: PolicyOutput::Covered,
        plane: buffer.frame(CaptureGeneration::next(), 0, time).plane(),
        size: sequence.size,
    };
    let mut ledger = Ledger::new();
    assert_eq!(ledger.judge(step, &observed), Ok(()));
    assert_eq!(ledger.residuals(), [(2, sequences::CLOCK_START_MS)]);
}

#[test]
fn ledger_rejects_a_cover_that_skips_the_remembered_region() {
    let sequence = scenarios::two_people_one_leaves(DEFAULT.0, DEFAULT.1);
    let mut cover = RegionsOnlyCover::skipping_regions_without_a_track();
    let outcome = sequences::run(&sequence, &mut CoverPolicy::new(), &mut cover);
    let why = outcome.rejection.unwrap();
    assert!(why.contains("face 2 (Remembered) is bare"), "{why}");
}

#[test]
fn ledger_rejects_a_refused_plan() {
    let sequence = one_detected_frame();
    let Step::Frame(step) = &sequence.steps[0] else {
        panic!("the sequence starts with a frame");
    };
    let camera = picture(sequence.size, &Paint::Camera);
    let time = CaptureTime::from_duration(Duration::from_millis(step.at_ms));
    let planned = camera.frame(CaptureGeneration::next(), 1, time);
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let input = PolicyInput {
        stamp: planned.stamp(),
        inference: Ok(&step.tracks),
        person: step.person,
        face_lost: step.face_lost,
        margin: step.margin,
        covering: Covering::On,
        unreported_low: false,
    };
    let config = PolicyConfig::default();
    assert_eq!(
        CoverPolicy::new().update(&input, &config, &mut plan),
        PolicyOutput::Covered
    );
    // The same picture under another generation: `compose` refuses the plan.
    let other = camera.frame(CaptureGeneration::next(), 1, time);
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, sequence.size).unwrap();
    let mut cover = RegionsOnlyCover::new();
    let output = compose(
        other,
        &plan,
        &config,
        &mut cover,
        OutputLoan::new(out.frame_mut()),
    );
    assert_eq!(output.fallback(), Some(Fallback::PlanForAnotherFrame));
    let verdict = Ledger::new().judge(step, &Observed::of(&output));
    assert!(verdict.is_err_and(|why| why.contains("Neutral")));
}

// ---------------------------------------------------------------------------
// The builder's refusals, one per rule.

fn refusal(script: Script) -> sequences::Refusal {
    script.build().unwrap_err()
}

fn script() -> Script {
    Script::new("refused", DEFAULT.0, DEFAULT.1)
}

#[test]
fn builder_refuses_a_face_smaller_than_16_px() {
    let mut s = script();
    s.frame(
        0,
        &[Face::detected(
            1,
            1,
            PixelRect {
                x: 10,
                y: 10,
                width: 15,
                height: 20,
            },
        )],
    );
    assert!(matches!(
        refusal(s),
        sequences::Refusal::FaceTooSmall { who: 1, .. }
    ));
    let mut s = script();
    s.frame(
        0,
        &[Face::detected(
            1,
            1,
            PixelRect {
                x: 10,
                y: 10,
                width: 16,
                height: 16,
            },
        )],
    );
    assert!(s.build().is_ok());
}

#[test]
fn builder_refuses_a_detected_face_wholly_outside_the_frame() {
    let mut s = script();
    s.frame(0, &[Face::detected(1, 1, face(240, 57))]);
    assert!(matches!(
        refusal(s),
        sequences::Refusal::DetectedOutsideTheFrame { who: 1, .. }
    ));
}

#[test]
fn builder_refuses_a_prediction_before_the_identity_is_detected() {
    let mut s = script();
    s.frame(0, &[Face::lost(1, 1, Some(still()))]);
    assert!(matches!(
        refusal(s),
        sequences::Refusal::PredictedBeforeDetected { who: 1, .. }
    ));
    // A detection on a refused frame (an inference error) does not count.
    let mut s = script();
    let error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    s.error(0, error, &[Face::detected(1, 1, still())]);
    s.frame(33, &[Face::lost(1, 1, Some(still()))]);
    assert!(matches!(
        refusal(s),
        sequences::Refusal::PredictedBeforeDetected { who: 1, .. }
    ));
}

#[test]
fn builder_refuses_a_repeated_track_id_in_one_frame() {
    let mut s = script();
    s.frame(
        0,
        &[
            Face::detected(1, 7, face(20, 57)),
            Face::detected(2, 7, face(180, 57)),
        ],
    );
    assert!(matches!(
        refusal(s),
        sequences::Refusal::RepeatedTrackId { track: 7, .. }
    ));
}

/// The `i`th box of a grid of 16x16 boxes 20 px apart.
fn grid(i: u32) -> PixelRect {
    PixelRect {
        x: 20 * (i % 12) as i32,
        y: 20 * (i / 12) as i32,
        width: 16,
        height: 16,
    }
}

#[test]
fn builder_refuses_more_than_32_track_ids_in_a_run() {
    let crowd = |ids: &dyn Fn(u32) -> u32| -> Vec<Face> {
        (0..32)
            .map(|i| Face::detected(i, ids(i), grid(i)))
            .collect()
    };
    let mut s = script();
    s.frame(0, &crowd(&|i| i));
    s.frame(33, &crowd(&|i| i));
    assert!(s.build().is_ok());
    // The same 32 people, one of them under a new id: 33 ids in the run.
    let mut s = script();
    s.frame(0, &crowd(&|i| i));
    s.frame(33, &crowd(&|i| if i == 31 { 99 } else { i }));
    assert!(matches!(
        refusal(s),
        sequences::Refusal::TooManyTrackIds { .. }
    ));
}

/// B is lost at (110, 57); A, a 16 px face (no jitter), is then detected
/// with its left edge at `x`, on B's row.
fn neighbour_at(x: i32, excused: bool) -> Script {
    let mut s = script();
    if excused {
        s.excuse(2);
    }
    let a = |x| {
        Face::detected(
            1,
            1,
            PixelRect {
                x,
                y: 57,
                width: 16,
                height: 16,
            },
        )
    };
    s.frame(0, &[a(200), Face::detected(2, 2, still())]);
    s.frame(33, &[a(x), Face::unreported(2, still())]);
    s
}

#[test]
fn builder_refuses_a_neighbour_detected_inside_a_lost_face_footprint() {
    // B's box ends at x = 130 and its footprint reaches 39 px beyond it.
    assert!(neighbour_at(169, false).build().is_ok());
    let refused = refusal(neighbour_at(168, false));
    assert_eq!(
        refused,
        sequences::Refusal::NeighbourInFootprint {
            lost: 2,
            by: 1,
            at_ms: sequences::CLOCK_START_MS + 33
        }
    );
    // Declared, the same placement is built and the meeting is recorded.
    let built = neighbour_at(168, true).build().unwrap();
    let Step::Frame(FrameStep { neighbour_hits, .. }) = &built.steps[1] else {
        panic!("the second step is a frame");
    };
    assert_eq!(neighbour_hits, &[2]);
}

#[test]
fn jittered_boxes_stay_covered_under_snug_for_every_face_from_16_to_200_px() {
    let size = FrameSize::new(400, 400).unwrap();
    let camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let generation = CaptureGeneration::next();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    for h in 16..=200u32 {
        let truth = PixelRect {
            x: 100,
            y: 100,
            width: h,
            height: h,
        };
        assert_eq!(jitter(truth), h / 20);
        let mut s = Script::sized("jitter", size, DEFAULT.0, CoverMargin::Snug);
        for phase in 0..3 {
            s.frame(ms(phase), &[Face::detected(1, 1, truth)]);
        }
        let mut policy = CoverPolicy::new();
        for (phase, step) in s.build().unwrap().steps.iter().enumerate() {
            let Step::Frame(step) = step else {
                panic!("only frames")
            };
            assert_eq!(step.tracks[0].rect(), jittered(truth, phase));
            let time = CaptureTime::from_duration(Duration::from_millis(step.at_ms));
            let input = PolicyInput {
                stamp: camera.frame(generation, phase as u64, time).stamp(),
                inference: Ok(&step.tracks),
                person: step.person,
                face_lost: step.face_lost,
                margin: step.margin,
                covering: Covering::On,
                unreported_low: false,
            };
            policy.update(&input, &PolicyConfig::default(), &mut plan);
            let inside = plan
                .regions()
                .iter()
                .map(CoverRegion::rect)
                .any(|r| r.intersection(truth) == Some(truth));
            assert!(
                inside,
                "a {h} px face in phase {phase} is not inside a Snug region"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// The scenarios, with the real policy.

/// Runs `scenario` under `s` and `m` with the real policy and the stand-in
/// cover, and asserts that the ledger accepted every frame and that the run
/// reached `Covered` within the grace. The caller asserts the residuals and
/// the faces left bare because they did not count.
fn run_judged(
    scenario: &dyn Fn(FaceLostSetting, CoverMargin) -> Sequence,
    s: FaceLostSetting,
    m: CoverMargin,
) -> MaskOutcome {
    let sequence = scenario(s, m);
    let judged = sequences::run_masked(
        &sequence,
        &mut CoverPolicy::new(),
        &mut RegionsOnlyCover::new(),
    );
    assert_eq!(judged.outcome.rejection, None);
    assert!(judged.outcome.covered_within_the_grace());
    judged
}

/// As [`run_judged`], for a scenario in which every face that is bare
/// under `Covered` or `Holding` counts. The caller asserts the residuals.
fn run_passing(
    scenario: &dyn Fn(FaceLostSetting, CoverMargin) -> Sequence,
    s: FaceLostSetting,
    m: CoverMargin,
) -> Outcome {
    let judged = run_judged(scenario, s, m);
    assert_eq!(judged.outcome.uncounted, []);
    judged.outcome
}

/// As [`run_passing`], for a scenario with no residual: no face in it shows
/// camera pixels under `Covered` or `Holding` (none is undetected beside a
/// detected one, and none moves off the box the rules require covered).
fn passes(
    scenario: &dyn Fn(FaceLostSetting, CoverMargin) -> Sequence,
    s: FaceLostSetting,
    m: CoverMargin,
) -> Outcome {
    let outcome = run_passing(scenario, s, m);
    assert_eq!(outcome.residuals, []);
    outcome
}

/// The `FaceNotFound` states a run went through, in order, repeats merged.
fn face_not_found(outcome: &Outcome) -> Vec<PolicyOutput> {
    let mut states: Vec<PolicyOutput> = outcome
        .outputs
        .iter()
        .map(|(_, state)| *state)
        .filter(|state| matches!(state, PolicyOutput::FaceNotFound(_)))
        .collect();
    states.dedup();
    states
}

/// One test per face-lost setting and margin for each scenario check. All
/// twelve runs in one test take several seconds in a debug build, where
/// `compose`'s neutral fill alone costs about 2 ms per 240x135 frame;
/// splitting the runs keeps every check whole and each test under a second.
macro_rules! under_each_setting_and_margin {
    ($($name:ident => $check:path;)+) => {$(
        mod $name {
            use super::*;

            each_run! {
                $check;
                strong_blur_snug: 0, 0;
                strong_blur_generous: 0, 1;
                strong_blur_very_generous: 0, 2;
                whole_frame_cover_solid_snug: 1, 0;
                whole_frame_cover_solid_generous: 1, 1;
                whole_frame_cover_solid_very_generous: 1, 2;
                show_as_is_snug: 2, 0;
                show_as_is_generous: 2, 1;
                show_as_is_very_generous: 2, 2;
            }
        }
    )+};
}

/// The tests of one scenario check, each a setting and margin by index.
macro_rules! each_run {
    ($check:path; $($test:ident: $setting:expr, $margin:expr;)+) => {$(
        #[test]
        fn $test() {
            $check(SETTINGS[$setting], MARGINS[$margin]);
        }
    )+};
}

under_each_setting_and_margin! {
    a_person_sitting_still_is_covered_on_every_frame => sitting_still;
    turning_away_within_the_grace_is_held_and_never_shown => turning_away_within_the_grace;
    turning_away_past_the_grace_follows_each_face_lost_setting => turning_away_past_the_grace;
    a_face_drifting_while_held_stays_covered_within_the_held_reach => drifting_while_held;
    leaving_never_reaches_no_person_while_the_signal_is_unknown => leaving_while_unknown;
    leaving_with_an_absent_signal_reaches_no_person_only_after_the_grace => leaving_while_absent;
    when_one_of_two_people_leaves_the_other_stays_covered_and_the_leavers_region_stays => two_people_one_leaves;
    a_hand_over_the_face_is_held_then_follows_the_setting => hand_over_face;
    a_flickering_false_detection_beside_a_confirmed_face_does_not_count_and_never_uncovers_the_real_face => flickering_false_detection;
    a_crowd_above_max_faces_sends_neutral_until_one_grace_after_it_shrinks => crowd_above_the_limit;
    a_crowd_refused_by_the_tracker_sends_neutral_until_one_grace_after_it_shrinks => crowd_as_track_error;
    a_device_change_starts_neutral_and_forgets_old_faces => device_change;
    inference_errors_and_timeouts_send_neutral_and_keep_the_held_face => inference_errors;
    time_stalls_and_steps_back_never_uncover_a_face => time_stalls;
    a_track_error_stamped_earlier_opens_no_window => track_error_stepping_back;
    a_track_error_on_a_new_generation_does_not_start_the_start_up_window => track_error_on_a_new_generation;
    a_neighbour_detected_over_a_remembered_region_ends_it => neighbour_past_the_grace;
    a_neighbour_detected_over_a_held_region_within_the_grace_does_not_end_it => neighbour_within_the_grace;
    a_face_in_profile_is_held_then_follows_the_setting_then_is_covered_again => profile;
    a_face_missed_on_every_third_frame_in_low_light_is_never_shown => low_light;
    a_face_too_fast_for_its_boxes_to_overlap_stays_covered => fast_motion;
    a_remembered_face_beside_a_detected_one_stays_covered_across_a_silence => remembered_across_a_silence;
    a_person_who_arrives_during_a_silence_and_is_missed_at_first_is_not_sent => arrives_during_a_silence;
    an_unconfirmed_phantom_beside_a_steady_face_does_not_count_and_is_never_held => phantom_seen_once;
    a_second_face_seen_for_0_2_s_never_counts_and_is_never_covered => second_face_seen_briefly;
    a_confirmed_face_stays_remembered_across_a_tracker_error => confirmed_across_a_tracker_error;
}

fn sitting_still(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::sitting_still, s, m);
    let mut states = outcome.outputs.iter().map(|(_, state)| *state);
    assert!(states.all(|state| state == PolicyOutput::Covered));
}

fn turning_away_within_the_grace(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::turning_away_within_the_grace, s, m);
    assert!(outcome.reaches(PolicyOutput::Holding));
    assert!(face_not_found(&outcome).is_empty());
}

fn turning_away_past_the_grace(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::turning_away_past_the_grace, s, m);
    assert!(outcome.reaches(PolicyOutput::Holding));
    // The setting before the change, then the one after it; the ledger
    // checks that each frame carries the setting in force.
    let states = face_not_found(&outcome);
    assert_eq!(states.len(), 2);
    assert_eq!(states[0], PolicyOutput::FaceNotFound(s));
}

fn drifting_while_held(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::drifting_while_held, s, m);
    assert!(outcome.reaches(PolicyOutput::Holding));
    assert!(face_not_found(&outcome).is_empty());
}

fn leaving_while_unknown(s: FaceLostSetting, m: CoverMargin) {
    let unknown = |s, m| scenarios::leaving_and_returning(s, m, PersonSignal::Unknown);
    let outcome = passes(&unknown, s, m);
    assert!(!outcome.reaches(PolicyOutput::NoPerson));
    assert!(outcome.reaches(PolicyOutput::FaceNotFound(s)));
}

fn leaving_while_absent(s: FaceLostSetting, m: CoverMargin) {
    let absent = |s, m| scenarios::leaving_and_returning(s, m, PersonSignal::Absent);
    let outcome = passes(&absent, s, m);
    // The ledger requires `Holding` within the grace and `NoPerson` after
    // it; this shows both rows are reached.
    assert!(outcome.reaches(PolicyOutput::Holding));
    assert!(outcome.reaches(PolicyOutput::NoPerson));
}

fn two_people_one_leaves(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::two_people_one_leaves, s, m);
    assert!(face_not_found(&outcome).is_empty());
    assert!(outcome.reaches(PolicyOutput::Holding));
}

fn hand_over_face(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::hand_over_face, s, m);
    assert!(outcome.reaches(PolicyOutput::Holding));
    assert_eq!(face_not_found(&outcome), [PolicyOutput::FaceNotFound(s)]);
}

fn flickering_false_detection(s: FaceLostSetting, m: CoverMargin) {
    let judged = run_judged(&scenarios::flickering_false_detection, s, m);
    let outcome = &judged.outcome;
    assert_eq!(outcome.residuals, []);
    let mut states = outcome.outputs.iter().map(|(_, state)| *state);
    assert!(states.all(|s| matches!(s, PolicyOutput::Covered | PolicyOutput::Holding)));
    // The false detection of frame 5, before the real face is confirmed,
    // is exempt: covered and held. Each of the eight after it does not
    // count: bare at its one detection, never held.
    assert!(outcome.reaches(PolicyOutput::Holding));
    // Written out from the script: phantom 100 + corner on frame k, the
    // corner (k / 10) mod 4.
    let at = |k| sequences::CLOCK_START_MS + ms(k);
    let expected = [
        (101, at(15)),
        (102, at(25)),
        (103, at(35)),
        (100, at(45)),
        (101, at(55)),
        (102, at(65)),
        (103, at(75)),
        (100, at(85)),
    ];
    assert_eq!(judged.outcome.uncounted, expected);
}

fn crowd_above_the_limit(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::crowd_above_the_limit, s, m);
    assert!(outcome.reaches(PolicyOutput::Neutral));
    let last = outcome.outputs.last().map(|(_, state)| *state);
    assert_eq!(last, Some(PolicyOutput::Covered));
}

fn crowd_as_track_error(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::crowd_as_track_error, s, m);
    assert!(outcome.reaches(PolicyOutput::Neutral));
    let last = outcome.outputs.last().map(|(_, state)| *state);
    assert_eq!(last, Some(PolicyOutput::Covered));
}

fn device_change(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::device_change, s, m);
    assert!(outcome.reaches(PolicyOutput::Neutral));
    assert!(outcome.reaches(PolicyOutput::FaceNotFound(s)));
    assert!(!outcome.reaches(PolicyOutput::Holding));
}

fn inference_errors(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::inference_errors, s, m);
    assert!(outcome.reaches(PolicyOutput::Neutral));
    assert!(outcome.reaches(PolicyOutput::Holding));
    assert!(outcome.reaches(PolicyOutput::FaceNotFound(s)));
}

fn time_stalls(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::time_stalls, s, m);
    assert!(outcome.reaches(PolicyOutput::Neutral));
    assert_eq!(face_not_found(&outcome), [PolicyOutput::FaceNotFound(s)]);
}

fn track_error_stepping_back(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::track_error_stepping_back, s, m);
    // Frame 20 follows the earlier-stamped error and is covered: no window.
    let at_20 = sequences::CLOCK_START_MS + ms(20);
    assert!(outcome.outputs.contains(&(at_20, PolicyOutput::Covered)));
    let last = outcome.outputs.last().map(|(_, state)| *state);
    assert_eq!(last, Some(PolicyOutput::Covered));
}

fn track_error_on_a_new_generation(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::track_error_on_a_new_generation, s, m);
    // The first frame with tracks, the face missed, is in start-up.
    let at_47 = sequences::CLOCK_START_MS + ms(47);
    assert!(outcome.outputs.contains(&(at_47, PolicyOutput::Neutral)));
    let last = outcome.outputs.last().map(|(_, state)| *state);
    assert_eq!(last, Some(PolicyOutput::Covered));
}

fn neighbour_past_the_grace(s: FaceLostSetting, m: CoverMargin) {
    let past = |s, m| scenarios::a_neighbour_over_a_lost_face(s, m, Arrival::PastTheGrace);
    let outcome = run_passing(&past, s, m);
    let excused_from = outcome.excuses_used[&2];
    // The rule allows B to go bare only once its excuse began; when a policy
    // ends B's region after that is its own (this one does so a few frames
    // later, and sooner under `VeryGenerous`, whose region is wider), so the
    // bound is the frames from the excuse to the end, which the scenario
    // alone fixes. At least one residual shows the excuse was needed.
    let after_excuse = outcome.outputs.iter().filter(|(at, _)| *at >= excused_from);
    assert!(!outcome.residuals.is_empty());
    assert!(outcome.residuals.len() <= after_excuse.count());
    assert!(
        outcome
            .residuals
            .iter()
            .all(|&(who, at)| who == 2 && at >= excused_from)
    );
}

fn neighbour_within_the_grace(s: FaceLostSetting, m: CoverMargin) {
    let within = |s, m| scenarios::a_neighbour_over_a_lost_face(s, m, Arrival::WithinTheGrace);
    let outcome = passes(&within, s, m);
    assert!(outcome.excuses_used.is_empty());
    assert!(outcome.reaches(PolicyOutput::Holding));
}

fn profile(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::profile, s, m);
    assert!(outcome.reaches(PolicyOutput::Holding));
    assert_eq!(face_not_found(&outcome), [PolicyOutput::FaceNotFound(s)]);
    let last = outcome.outputs.last().map(|(_, state)| *state);
    assert_eq!(last, Some(PolicyOutput::Covered));
}

fn low_light(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::low_light, s, m);
    let mut states = outcome.outputs.iter().map(|(_, state)| *state);
    assert!(states.all(|s| matches!(s, PolicyOutput::Covered | PolicyOutput::Holding)));
    assert!(outcome.reaches(PolicyOutput::Holding));
}

fn fast_motion(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::fast_motion, s, m);
    let mut states = outcome.outputs.iter().map(|(_, state)| *state);
    assert!(states.all(|s| matches!(s, PolicyOutput::Covered | PolicyOutput::Holding)));
}

// Two sequences with a capture silence (a timeout from the same camera).
// They live here only: the pipeline cannot make a silence on demand, so no
// shared scenario holds one.

/// Faces 1 and 2 detected for 1 s; face 1 then missed for 1.3 s, so the
/// tracker has dropped it and it is remembered beside face 2; a silence;
/// face 2 detected for another 0.5 s with face 1 still in the picture.
fn a_remembered_face_beside_a_detected_one_across_a_silence(
    s: FaceLostSetting,
    m: CoverMargin,
) -> Sequence {
    let name = "a_remembered_face_beside_a_detected_one_across_a_silence";
    let mut script = Script::new(name, s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(10));
    let (one, two) = (face(20, 57), face(160, 57));
    for k in 0..30 {
        script.frame(
            ms(k),
            &[Face::detected(1, 1, one), Face::detected(2, 2, two)],
        );
    }
    for k in 30..70 {
        script.frame(
            ms(k),
            &[Face::lost(1, 1, Some(one)), Face::detected(2, 2, two)],
        );
    }
    script.silence();
    for k in 75..90 {
        script.frame(
            ms(k),
            &[Face::lost(1, 1, Some(one)), Face::detected(2, 2, two)],
        );
    }
    script.build().unwrap()
}

/// Face 1 detected for 1 s, then gone from the picture for 1.3 s; a
/// silence; face 2 comes in during it and is missed on the first frame
/// after it, then detected.
fn a_person_arrives_during_a_silence_and_is_missed_at_first(
    s: FaceLostSetting,
    m: CoverMargin,
) -> Sequence {
    let name = "a_person_arrives_during_a_silence_and_is_missed_at_first";
    let mut script = Script::new(name, s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(86));
    let (one, two) = (face(20, 57), face(160, 57));
    for k in 0..30 {
        script.frame(ms(k), &[Face::detected(1, 1, one)]);
    }
    for k in 30..70 {
        script.frame(ms(k), &[Face::lost(1, 1, None)]);
    }
    script.silence();
    script.frame(ms(75), &[Face::lost(1, 1, None), Face::unreported(2, two)]);
    for k in 76..90 {
        script.frame(ms(k), &[Face::lost(1, 1, None), Face::detected(2, 2, two)]);
    }
    script.build().unwrap()
}

fn remembered_across_a_silence(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(
        &a_remembered_face_beside_a_detected_one_across_a_silence,
        s,
        m,
    );
    let mut states = outcome.outputs.iter().map(|(_, state)| *state);
    assert!(states.all(|state| matches!(state, PolicyOutput::Covered | PolicyOutput::Holding)));
}

fn arrives_during_a_silence(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(
        &a_person_arrives_during_a_silence_and_is_missed_at_first,
        s,
        m,
    );
    let after = sequences::CLOCK_START_MS + ms(75);
    assert!(outcome.outputs.contains(&(after, PolicyOutput::Neutral)));
    assert!(outcome.reaches(PolicyOutput::FaceNotFound(s)));
    let last = outcome.outputs.last().map(|(_, state)| *state);
    assert_eq!(last, Some(PolicyOutput::Covered));
}

fn phantom_seen_once(s: FaceLostSetting, m: CoverMargin) {
    // The phantom's one detection, after the steady face closed the
    // exemption, does not count: bare, and never held.
    let judged = run_judged(&scenarios::a_phantom_seen_once_beside_a_steady_face, s, m);
    let outcome = &judged.outcome;
    assert_eq!(outcome.residuals, []);
    let at = sequences::CLOCK_START_MS + ms(20);
    assert_eq!(judged.outcome.uncounted, [(9, at)]);
    let mut states = outcome.outputs.iter().map(|(_, state)| *state);
    assert!(states.all(|s| s == PolicyOutput::Covered));
}

fn second_face_seen_briefly(s: FaceLostSetting, m: CoverMargin) {
    let judged = run_judged(&scenarios::a_second_face_seen_for_0_2_s, s, m);
    // Face 2, never confirmed and made after the steady face closed the
    // exemption, never counts: bare from its first detection through its
    // grace period, never held, so every frame is `Covered`. Written out:
    // detected on frames 20 to 26, then in view and missed while within its
    // grace (to frame 41: 495 ms after frame 26).
    let forgotten_from = sequences::CLOCK_START_MS + ms(26) + sequences::GRACE_MS;
    let expected: Vec<(u32, u64)> = (20..=41)
        .map(|k| (2, sequences::CLOCK_START_MS + ms(k)))
        .collect();
    assert_eq!(judged.outcome.uncounted, expected);
    let outcome = &judged.outcome;
    let mut states = outcome.outputs.iter().map(|(_, state)| *state);
    assert!(states.all(|s| s == PolicyOutput::Covered));
    // Face 2 stays in the picture after it is forgotten, so it is bare under
    // `Covered`, which the ledger counts; nothing else is, and nothing before
    // its grace period ends (last detected on frame 26).
    assert!(!outcome.residuals.is_empty());
    assert!(
        outcome
            .residuals
            .iter()
            .all(|&(who, at)| who == 2 && at > forgotten_from)
    );
}

fn confirmed_across_a_tracker_error(s: FaceLostSetting, m: CoverMargin) {
    let outcome = passes(&scenarios::a_confirmed_face_across_a_tracker_error, s, m);
    assert!(outcome.reaches(PolicyOutput::Neutral));
    let last = outcome.outputs.last().map(|(_, state)| *state);
    assert_eq!(last, Some(PolicyOutput::Covered));
}

/// `sequence` cut after its first grace period: enough to see whether a run
/// reaches `Covered` within it.
fn first_grace(mut sequence: Sequence) -> Sequence {
    let frame_times = sequence.steps.iter().filter_map(|step| match step {
        Step::Frame(frame) => Some(frame.at_ms),
        Step::NewGeneration(_) | Step::CaptureError | Step::CaptureSilence => None,
    });
    let first = frame_times.min().unwrap_or(0);
    let end = sequence.steps.iter().position(
        |step| matches!(step, Step::Frame(frame) if frame.at_ms > first + sequences::GRACE_MS),
    );
    sequence.steps.truncate(end.unwrap_or(sequence.steps.len()));
    sequence
}

/// Whether `policy` reaches `Covered` within the grace on every scenario.
fn every_scenario_reaches_covered(
    policy: &dyn Fn() -> Box<dyn sequences::Policy>,
) -> Result<(), &'static str> {
    let mut seen = std::collections::BTreeSet::new();
    for sequence in scenarios::all(DEFAULT.0, DEFAULT.1) {
        // The two variants of a scenario share its name and differ only
        // after the first grace period, so one of each is run.
        if !seen.insert(sequence.name) {
            continue;
        }
        let sequence = first_grace(sequence);
        let outcome = sequences::run(&sequence, policy().as_mut(), &mut RegionsOnlyCover::new());
        if !outcome.covered_within_the_grace() {
            return Err(sequence.name);
        }
    }
    Ok(())
}

#[test]
fn every_scenario_reaches_covered_within_the_grace() {
    assert_eq!(
        every_scenario_reaches_covered(&|| Box::new(CoverPolicy::new())),
        Ok(())
    );
}

// ---------------------------------------------------------------------------
// The suite catches a wrong policy: each stand-in breaks one decided rule,
// and the named scenario rejects it.

/// The ledger's first rejection of `policy` on `sequence`.
fn rejection(sequence: &Sequence, policy: &mut dyn sequences::Policy) -> String {
    let outcome = sequences::run(sequence, policy, &mut RegionsOnlyCover::new());
    outcome
        .rejection
        .unwrap_or_else(|| panic!("{} accepted a wrong policy", sequence.name))
}

/// A face that does not count, which the tracker confirms while it is
/// missed, counts from then on and is held: its box covered (the ledger
/// requires it once confirmed).
#[test]
fn a_face_that_does_not_count_confirmed_by_a_prediction_while_missed_is_held() {
    let (s, m) = DEFAULT;
    let judged = run_judged(&scenarios::a_face_confirmed_while_missed, s, m);
    assert_eq!(
        judged.outcome.uncounted,
        [(2, sequences::CLOCK_START_MS + ms(20))]
    );
    assert_eq!(judged.outcome.residuals, []);
}

/// B's frames before the tracker confirms it, detected or missed (in view
/// either way), as (identity, capture time): frames 20 to 29.
fn b_before_it_counts() -> Vec<(u32, u64)> {
    (20..30)
        .map(|k| (2, sequences::CLOCK_START_MS + ms(k)))
        .collect()
}

/// Core's `update` takes no style, so the mosaic, emoji and 2D-mask routes
/// are this one run; the health-mask style's route is the next test.
#[test]
fn a_face_seen_on_and_off_after_a_confirmed_face_is_bare_until_confirmed() {
    for s in SETTINGS {
        for m in MARGINS {
            let judged = run_judged(&scenarios::a_face_seen_on_and_off_until_confirmed, s, m);
            assert_eq!(
                judged.outcome.uncounted,
                b_before_it_counts(),
                "{s:?}, {m:?}"
            );
            assert_eq!(judged.outcome.residuals, [], "{s:?}, {m:?}");
        }
    }
}

#[test]
fn a_face_seen_on_and_off_after_a_confirmed_face_is_bare_until_confirmed_under_the_mask_hold() {
    let sequence = scenarios::a_face_seen_on_and_off_until_confirmed_masked();
    let outcome = mask_passes_with_uncounted(&sequence, &b_before_it_counts());
    assert_eq!(outcome.outcome.residuals, []);
}

/// The held face a new track takes confirmation from is judged by its
/// track: X's old track goes on with Y's box, so X's record is not held and
/// X, on a new track, does not count until confirmed (frames 20 to 29).
#[test]
fn the_suite_passes_the_policy_on_an_id_swap_beside_the_old_place() {
    let expected: Vec<(u32, u64)> = (20..30)
        .map(|k| (1, sequences::CLOCK_START_MS + ms(k)))
        .collect();
    for s in SETTINGS {
        for m in MARGINS {
            let judged = run_judged(&scenarios::an_id_swap_beside_the_old_place, s, m);
            assert_eq!(judged.outcome.uncounted, expected, "{s:?}, {m:?}");
            assert_eq!(judged.outcome.residuals, [], "{s:?}, {m:?}");
        }
    }
}

/// The new track of a quick move inside the held region counts at once.
#[test]
fn a_quick_move_to_a_new_track_inside_the_held_region_is_covered_at_once() {
    for s in SETTINGS {
        for m in MARGINS {
            let scenario = scenarios::a_quick_move_to_a_new_track_inside_the_held_region;
            passes(&scenario, s, m);
        }
    }
}

#[test]
fn the_suite_rejects_a_policy_that_ignores_held_inheritance() {
    let (s, m) = DEFAULT;
    let sequence = scenarios::a_quick_move_to_a_new_track_inside_the_held_region(s, m);
    let why = rejection(&sequence, &mut wrong::IgnoresHeldInheritance::default());
    // The ledger holds the new track confirmed by the held face, so its box
    // must hold no camera pixel; the wrong policy leaves it bare.
    assert!(why.contains("face 1 (Detected) is bare"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_ignores_a_confirming_prediction() {
    let sequence = scenarios::a_face_confirmed_while_missed(DEFAULT.0, DEFAULT.1);
    let why = rejection(
        &sequence,
        &mut wrong::IgnoresAConfirmingPrediction::default(),
    );
    // The ledger holds the confirmed face, so the frame must be `Holding`;
    // the wrong policy, for which it still does not count, sends `Covered`.
    assert!(
        why.contains("state Covered") && why.contains("held: true"),
        "{why}"
    );
}

#[test]
fn the_suite_rejects_a_policy_that_drops_a_face_at_the_first_missed_frame() {
    let sequence = scenarios::turning_away_within_the_grace(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::Memoryless);
    assert!(why.contains("state FaceNotFound"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_holds_only_what_the_tracker_predicts() {
    // Predictions hold the face under this policy, so the scenario with
    // predictions passes it; the hand over the face, with none, does not.
    let predicted = scenarios::turning_away_within_the_grace(DEFAULT.0, DEFAULT.1);
    let outcome = sequences::run(
        &predicted,
        &mut wrong::HoldsOnlyWhatTheTrackerPredicts,
        &mut RegionsOnlyCover::new(),
    );
    assert_eq!(outcome.rejection, None);
    let sequence = scenarios::hand_over_face(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::HoldsOnlyWhatTheTrackerPredicts);
    assert!(why.contains("held: true"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_follows_the_setting_beside_a_detected_face() {
    let sequence = scenarios::two_people_one_leaves(FaceLostSetting::ShowAsIs, DEFAULT.1);
    let why = rejection(
        &sequence,
        &mut wrong::FollowsTheSettingBesideADetectedFace::default(),
    );
    assert!(why.contains("state FaceNotFound(ShowAsIs)"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_drops_a_remembered_region_beside_a_detected_face() {
    let sequence = scenarios::two_people_one_leaves(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::DropsRememberedRegions::default());
    assert!(why.contains("face 2 (Remembered) is bare"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_keeps_the_first_setting() {
    let sequence = scenarios::turning_away_past_the_grace(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::KeepsTheFirstSetting::default());
    assert!(why.contains("state FaceNotFound(StrongBlur)"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_takes_no_detection_for_nobody() {
    let sequence = scenarios::leaving_and_returning(DEFAULT.0, DEFAULT.1, PersonSignal::Unknown);
    let why = rejection(&sequence, &mut wrong::TakesNoDetectionForNobody::default());
    assert!(why.contains("state NoPerson"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_passes_through_on_absent_while_a_face_is_held() {
    let sequence = scenarios::leaving_and_returning(DEFAULT.0, DEFAULT.1, PersonSignal::Absent);
    let why = rejection(
        &sequence,
        &mut wrong::PassesThroughOnAbsentWhileHolding::default(),
    );
    assert!(why.contains("state NoPerson"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_debounces_detections() {
    let sequence = scenarios::flickering_false_detection(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::DebouncesDetections::default());
    assert!(why.contains("face 100 (Detected) is bare"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_truncates_a_crowd() {
    let sequence = scenarios::crowd_above_the_limit(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::TruncatesACrowd::default());
    assert!(
        why.contains("more tracks than MAX_FACES requires Neutral"),
        "{why}"
    );
}

#[test]
fn the_suite_rejects_a_policy_that_skips_the_start_up_wait() {
    let sequence = scenarios::device_change(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::SkipsTheStartUpWait::default());
    assert!(
        why.contains("start-up with no face detected or held requires Neutral"),
        "{why}"
    );
}

#[test]
fn the_suite_rejects_a_policy_that_keeps_faces_across_a_generation() {
    let sequence = scenarios::device_change(DEFAULT.0, DEFAULT.1);
    let why = rejection(
        &sequence,
        &mut wrong::KeepsFacesAcrossAGeneration::default(),
    );
    assert!(why.contains("requires Neutral, got Holding"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_forgets_faces_on_an_inference_error() {
    let sequence = scenarios::inference_errors(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::ForgetsFacesOnAnError::default());
    assert!(why.contains("held: true"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_opens_no_window_on_a_track_error() {
    let sequence = scenarios::crowd_as_track_error(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::OpensNoWindowOnATrackError::default());
    assert!(
        why.contains("one grace period after a frame with too many tracks or a tracker error requires Neutral"),
        "{why}"
    );
}

#[test]
fn the_suite_rejects_a_policy_that_starts_start_up_at_a_track_error() {
    let sequence = scenarios::track_error_on_a_new_generation(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::StartsStartUpOnATrackError::default());
    assert!(
        why.contains("start-up with no face detected or held requires Neutral"),
        "{why}"
    );
}

#[test]
fn the_suite_rejects_a_policy_that_refuses_equal_capture_times() {
    let sequence = scenarios::time_stalls(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::RefusesEqualCaptureTimes::default());
    assert!(why.contains("state Neutral"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_forgets_every_face_when_a_detection_meets_a_lost_region() {
    let sequence =
        scenarios::a_neighbour_over_a_lost_face(DEFAULT.0, DEFAULT.1, Arrival::WithinTheGrace);
    let mut policy = wrong::ForgetsEveryFaceWhenADetectionMeetsALostRegion::default();
    let why = rejection(&sequence, &mut policy);
    assert!(why.contains("held: true"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_forgets_remembered_faces_after_a_timeout() {
    let sequence = scenarios::two_people_one_leaves(DEFAULT.0, DEFAULT.1);
    let mut policy = wrong::ForgetsRememberedFacesAfterATimeout::default();
    let why = rejection(&sequence, &mut policy);
    assert!(why.contains("face 2 (Remembered) is bare"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_does_not_enlarge_held_regions() {
    let sequence = scenarios::drifting_while_held(DEFAULT.0, DEFAULT.1);
    let mut policy = wrong::DoesNotEnlargeHeldRegions::default();
    let why = rejection(&sequence, &mut policy);
    assert!(
        why.contains("face 1 (Held, moved within the held reach) is bare"),
        "{why}"
    );
}

#[test]
fn the_suite_rejects_a_policy_that_is_always_neutral() {
    assert_eq!(
        every_scenario_reaches_covered(&|| Box::new(wrong::AlwaysNeutral)),
        Err("sitting_still")
    );
    let sequence = scenarios::sitting_still(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::AlwaysNeutral);
    assert!(why.contains("state Neutral"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_hard_wired_to_strong_blur() {
    // Strong blur leaves no camera pixel, so only the state rules catch it.
    let sequence = scenarios::sitting_still(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::HardWiredToStrongBlur);
    assert!(why.contains("state FaceNotFound(StrongBlur)"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_resets_on_a_capture_silence() {
    let sequence = a_remembered_face_beside_a_detected_one_across_a_silence(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::ResetsOnACaptureSilence::default());
    assert!(why.contains("face 1 (Remembered) is bare"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_keeps_the_start_up_window_closed_after_a_silence() {
    let sequence = a_person_arrives_during_a_silence_and_is_missed_at_first(
        FaceLostSetting::ShowAsIs,
        DEFAULT.1,
    );
    let mut policy = wrong::KeepsTheStartUpWindowClosedAfterASilence::default();
    let why = rejection(&sequence, &mut policy);
    assert!(
        why.contains("start-up with no face detected or held requires Neutral"),
        "{why}"
    );
}

#[test]
fn the_suite_rejects_a_policy_that_remembers_an_unconfirmed_track() {
    let sequence = scenarios::a_phantom_seen_once_beside_a_steady_face(DEFAULT.0, DEFAULT.1);
    let mut policy = wrong::RemembersAnUnconfirmedTrack::default();
    let why = rejection(&sequence, &mut policy);
    assert!(
        why.contains("(Remembered, unconfirmed) is covered"),
        "{why}"
    );
}

#[test]
fn the_suite_rejects_a_policy_that_forgets_a_confirmed_track() {
    let sequence = scenarios::two_people_one_leaves(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::ForgetsAConfirmedTrack::default());
    assert!(why.contains("face 2 (Remembered) is bare"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_drops_confirmation_on_a_tracker_error() {
    let sequence = scenarios::a_confirmed_face_across_a_tracker_error(DEFAULT.0, DEFAULT.1);
    let mut policy = wrong::DropsConfirmationOnTrackerError::default();
    let why = rejection(&sequence, &mut policy);
    assert!(why.contains("face 1 (Remembered) is bare"), "{why}");
}

// ---------------------------------------------------------------------------
// Confirmation: the ledger's over-cover check and inheritance, and the
// builder's markers and refusal.

/// `rect` grown by 2 px: a cover drawn over it, jitter included.
fn over(rect: PixelRect) -> PixelRect {
    PixelRect {
        x: rect.x - 2,
        y: rect.y - 2,
        width: rect.width + 4,
        height: rect.height + 4,
    }
}

/// The steady face's place, where a second face stays apart from it.
fn apart() -> PixelRect {
    face(20, 57)
}

#[test]
fn ledger_rejects_a_cover_left_on_an_unconfirmed_lost_face() {
    let mut s = script();
    s.confirmed_from(1, 0);
    let phantom = face(4, 4);
    s.frame(
        0,
        &[Face::detected(1, 1, still()), Face::detected(9, 9, phantom)],
    );
    s.frame(600, &[Face::detected(1, 1, still())]);
    let sequence = s.build().unwrap();
    let first = (
        PolicyOutput::Covered,
        Paint::MarkerOver(vec![over(still()), over(phantom)]),
    );
    let left_on = (
        PolicyOutput::Covered,
        Paint::MarkerOver(vec![over(still()), over(phantom)]),
    );
    let verdict = judge_by_hand(&sequence, &[first.clone(), left_on]);
    assert!(verdict.is_err_and(|why| why.contains("face 9 (Remembered, unconfirmed) is covered")),);
    assert_eq!(
        judge_by_hand(&sequence, &[first, (PolicyOutput::Covered, over_still())]),
        Ok(())
    );
}

/// A steady face 1 and face 2 at [`apart`], detected at 0 and hidden at 600;
/// face 2's track is confirmed from 0 when `confirmed`.
fn second_face_lost(confirmed: bool) -> Sequence {
    let mut s = script();
    s.confirmed_from(1, 0);
    if confirmed {
        s.confirmed_from(2, 0);
    }
    s.frame(
        0,
        &[Face::detected(1, 1, still()), Face::detected(2, 2, apart())],
    );
    s.frame(
        600,
        &[Face::detected(1, 1, still()), Face::unreported(2, apart())],
    );
    s.build().unwrap()
}

#[test]
fn ledger_does_not_require_an_unconfirmed_remembered_face_covered() {
    let first = (
        PolicyOutput::Covered,
        Paint::MarkerOver(vec![over(still()), over(apart())]),
    );
    let bare = (PolicyOutput::Covered, over_still());
    let unconfirmed = second_face_lost(false);
    assert_eq!(
        judge_by_hand(&unconfirmed, &[first.clone(), bare.clone()]),
        Ok(())
    );
    let confirmed = second_face_lost(true);
    let verdict = judge_by_hand(&confirmed, &[first, bare]);
    assert!(verdict.is_err_and(|why| why.contains("face 2 (Remembered) is bare")));
}

/// Face 1, confirmed, is remembered at the still place beside face 2 at
/// [`apart`]; at 633 it is detected again at `again` under track 3, which is
/// not confirmed; then it is hidden there until 1266, past its grace again.
fn redetected_once(again: PixelRect) -> Sequence {
    let mut s = script();
    s.confirmed_from(1, 0);
    s.confirmed_from(2, 0);
    let two = Face::detected(2, 2, apart());
    s.frame(0, &[Face::detected(1, 1, still()), two]);
    s.frame(600, &[Face::unreported(1, still()), two]);
    s.frame(633, &[Face::detected(1, 3, again), two]);
    s.frame(1266, &[Face::unreported(1, again), two]);
    s.build().unwrap()
}

#[test]
fn ledger_inherits_where_a_detection_meets_a_confirmed_remembered_face() {
    let covered = |rects: Vec<PixelRect>| (PolicyOutput::Covered, Paint::MarkerOver(rects));
    let outputs = |again: PixelRect| {
        [
            covered(vec![over(still()), over(apart())]),
            covered(vec![over(still()), over(apart())]),
            covered(vec![over(again), over(apart())]),
            covered(vec![over(apart())]),
        ]
    };
    // On its own remembered place the detection takes the confirmation over,
    // so its box past the grace must stay covered.
    let on_its_place = redetected_once(still());
    let verdict = judge_by_hand(&on_its_place, &outputs(still()));
    assert!(verdict.is_err_and(|why| why.contains("face 1 (Remembered) is bare")));
    // Far from it, beyond every region of the remembered face, nothing is
    // taken over: the face is unconfirmed and may be left bare.
    let far = face(180, 57);
    assert_eq!(judge_by_hand(&redetected_once(far), &outputs(far)), Ok(()));
}

#[test]
fn builder_reports_a_track_confirmed_from_its_marker() {
    let mut s = script();
    s.confirmed_from(1, 66);
    for at in [0, 33, 66, 99] {
        s.frame(at, &[Face::detected(1, 1, still())]);
    }
    s.frame(132, &[Face::lost(1, 1, Some(still()))]);
    let reports: Vec<(bool, bool, Option<u32>)> = s
        .build()
        .unwrap()
        .steps
        .iter()
        .map(|step| {
            let Step::Frame(frame) = step else {
                panic!("only frames")
            };
            let at = frame.faces[0];
            (frame.tracks[0].confirmed(), at.confirmed, at.track)
        })
        .collect();
    let expected = [false, false, true, true, true].map(|c| (c, c, Some(1)));
    assert_eq!(reports, expected);
}

#[test]
fn builder_refuses_an_unconfirmed_lost_face_inside_another_faces_footprint() {
    // A 60 px face reaches 111 px beyond its box; the 16 px face 50 px to
    // its right reaches only 27 px, so only the larger one's footprint meets
    // the other's box.
    let large = PixelRect {
        x: 20,
        y: 40,
        width: 60,
        height: 60,
    };
    let small = PixelRect {
        x: 130,
        y: 57,
        width: 16,
        height: 16,
    };
    let lost_beside = |confirmed: bool| {
        let mut s = script();
        if confirmed {
            s.confirmed_from(2, 0);
        }
        s.frame(
            0,
            &[Face::detected(1, 1, large), Face::detected(2, 2, small)],
        );
        s.frame(
            33,
            &[Face::detected(1, 1, large), Face::unreported(2, small)],
        );
        s
    };
    assert_eq!(
        refusal(lost_beside(false)),
        sequences::Refusal::UnconfirmedNotApart {
            lost: 2,
            by: 1,
            at_ms: sequences::CLOCK_START_MS + 33
        }
    );
    assert!(lost_beside(true).build().is_ok());
}

#[test]
fn the_crowd_scenarios_still_build() {
    // The crowd's unconfirmed faces are reported only on refused frames, so
    // the ledger never takes them in and the refusal leaves them alone.
    for (s, m) in SETTINGS.iter().flat_map(|s| MARGINS.map(|m| (*s, m))) {
        scenarios::crowd_above_the_limit(s, m);
        scenarios::crowd_as_track_error(s, m);
    }
}

// ---------------------------------------------------------------------------
// The health-mask style (ADR-0004, amendment of 2026-12-05): its scenarios,
// judged by the pixel ledger and the mask ledger on every frame.

const FIRST: RegionDraw = RegionDraw::Mask(Slot::First);
const SECOND: RegionDraw = RegionDraw::Mask(Slot::Second);
const BLUR: RegionDraw = RegionDraw::Blur;

/// Runs `sequence` with the real policy and expects both ledgers to accept
/// every frame.
fn mask_passes(sequence: &Sequence) -> MaskOutcome {
    mask_passes_with_uncounted(sequence, &[])
}

/// As [`mask_passes`], for a scenario in which a face that does not count
/// is bare under `Covered` or `Holding`: exactly `expected`, as (identity,
/// capture time).
fn mask_passes_with_uncounted(sequence: &Sequence, expected: &[(u32, u64)]) -> MaskOutcome {
    let outcome = sequences::run_masked(
        sequence,
        &mut CoverPolicy::new(),
        &mut RegionsOnlyCover::new(),
    );
    assert_eq!(outcome.outcome.rejection, None);
    assert_eq!(outcome.outcome.uncounted, expected);
    outcome
}

/// The times of frames `ks`.
fn times(ks: std::ops::RangeInclusive<u64>) -> Vec<u64> {
    ks.map(ms).collect()
}

/// The plan of frame `k`, which must be live (no stand request).
fn live_at(outcome: &MaskOutcome, k: u64) -> &PlanSeen {
    let plan = outcome.plan_at(ms(k));
    assert_eq!(plan.stand, None, "frame {k} asks to stand");
    plan
}

#[test]
fn an_unconfirmed_face_is_blurred_while_exempt_and_one_that_does_not_count_is_sent_as_is() {
    let outcome = mask_passes(&mask::an_unconfirmed_face_is_blurred_while_exempt_and_one_that_does_not_count_is_sent_as_is());
    for k in 0..10 {
        assert_eq!(live_at(&outcome, k).draw_of(1), Some(BLUR), "frame {k}");
    }
    for k in 10..21 {
        assert_eq!(live_at(&outcome, k).draw_of(1), Some(FIRST), "frame {k}");
    }
    // Face 2 does not count (ADR-0004's second amendment of 2026-12-20):
    // the frame is the face-lost setting's, with no region.
    for k in 41..51 {
        let plan = live_at(&outcome, k);
        let as_is = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
        assert_eq!(plan.policy, as_is, "frame {k}");
        assert!(plan.regions.is_empty(), "frame {k}");
    }
    assert_eq!(outcome.outcome.residuals, []);
}

#[test]
fn no_record_detected_or_held_follows_the_face_lost_setting() {
    for setting in SETTINGS {
        let sequence = mask::no_record_detected_or_held_follows_the_face_lost_setting(setting);
        let outcome = mask_passes(&sequence);
        let past = outcome
            .plans
            .iter()
            .filter(|p| p.at_ms > CLOCK_START_MS + ms(10) + GRACE_MS);
        for plan in past {
            assert_eq!(plan.policy, PolicyOutput::FaceNotFound(setting));
            assert_eq!(plan.stand, None);
        }
    }
}

#[test]
fn trusted_faces_masked_others_blurred_live() {
    let outcome = mask_passes(&mask::trusted_faces_masked_others_blurred_live());
    assert_eq!(outcome.stands(), Vec::<u64>::new());
    for k in 0..31 {
        let plan = live_at(&outcome, k);
        let draws = [1, 2, 3, 4].map(|track| plan.draw_of(track));
        assert_eq!(
            draws,
            [Some(FIRST), Some(SECOND), Some(BLUR), Some(BLUR)],
            "frame {k}"
        );
    }
}

#[test]
fn stand_ends_when_the_face_is_trusted_again_and_the_next_frame_is_live() {
    let outcome =
        mask_passes(&mask::stand_ends_when_the_face_is_trusted_again_and_the_next_frame_is_live());
    assert_eq!(outcome.stands(), times(10..=70));
    assert_eq!(live_at(&outcome, 71).draw_of(1), Some(FIRST));
}

#[test]
fn single_shown_masked_face_stands_on_every_frame_for_11_s_then_live_blurred_on_the_first_frame_after_and_never_again_until_masked_live()
 {
    let sequence = mask::single_shown_masked_face_stands_on_every_frame_for_11_s_then_live_blurred_on_the_first_frame_after_and_never_again_until_masked_live();
    let outcome = mask_passes(&sequence);
    let mut expected: Vec<u64> = mask::eleven_seconds(11_297);
    expected.push(12_100);
    assert_eq!(outcome.stands(), expected);
    assert_eq!(outcome.plan_at(11_330).draw_of(1), Some(BLUR));
    assert_eq!(outcome.plan_at(11_990).draw_of(1), Some(BLUR));
    assert_eq!(outcome.plan_at(12_033).draw_of(1), Some(FIRST));
    let request = outcome.plan_at(12_100).stand.unwrap();
    assert_eq!(
        request.not_before,
        CaptureTime::from_duration(Duration::from_millis(CLOCK_START_MS + 12_033))
    );
}

#[test]
fn two_shown_masked_one_lapses_stands_at_most_1_s_then_live_blurred() {
    let outcome =
        mask_passes(&mask::two_shown_masked_one_lapses_stands_at_most_1_s_then_live_blurred());
    assert_eq!(outcome.stands(), times(10..=39));
    let plan = live_at(&outcome, 40);
    assert_eq!(
        (plan.draw_of(1), plan.draw_of(2)),
        (Some(BLUR), Some(SECOND))
    );
}

#[test]
fn chained_lapses_never_stand_longer_than_the_bound_since_the_last_live_plan() {
    let outcome = mask_passes(
        &mask::chained_lapses_never_stand_longer_than_the_bound_since_the_last_live_plan(),
    );
    assert_eq!(outcome.stands(), times(10..=39));
    for k in 40..51 {
        let plan = live_at(&outcome, k);
        assert_eq!(
            (plan.draw_of(1), plan.draw_of(2)),
            (Some(BLUR), Some(BLUR)),
            "frame {k}"
        );
    }
}

#[test]
fn relapse_inside_a_stand_does_not_restart_the_bound() {
    let outcome = mask_passes(&mask::relapse_inside_a_stand_does_not_restart_the_bound());
    assert_eq!(outcome.stands(), times(10..=39));
    assert_eq!(live_at(&outcome, 40).draw_of(1), Some(BLUR));
}

#[test]
fn newcomer_trusted_during_a_long_stand_ends_it_at_once_and_is_masked_with_the_first_blurred() {
    let sequence = mask::newcomer_trusted_during_a_long_stand_ends_it_at_once_and_is_masked_with_the_first_blurred();
    let outcome = mask_passes(&sequence);
    assert_eq!(outcome.stands(), times(10..=99));
    let plan = live_at(&outcome, 100);
    assert_eq!(
        (plan.draw_of(1), plan.draw_of(3)),
        (Some(BLUR), Some(SECOND))
    );
}

#[test]
fn newcomer_trusted_during_a_short_stand_ends_it_at_1_s() {
    let outcome = mask_passes(&mask::newcomer_trusted_during_a_short_stand_ends_it_at_1_s());
    assert_eq!(outcome.stands(), times(10..=39));
    let plan = live_at(&outcome, 40);
    assert_eq!(
        (plan.draw_of(1), plan.draw_of(3)),
        (Some(BLUR), Some(SECOND))
    );
}

#[test]
fn one_frame_trusted_poster_ends_a_long_stand_at_once() {
    let outcome = mask_passes(&mask::one_frame_trusted_poster_ends_a_long_stand_at_once());
    let mut expected = times(10..=99);
    expected.extend(times(101..=130));
    assert_eq!(outcome.stands(), expected);
    let plan = live_at(&outcome, 100);
    assert_eq!(
        (plan.draw_of(1), plan.draw_of(9)),
        (Some(BLUR), Some(SECOND))
    );
    let plan = live_at(&outcome, 131);
    assert!(matches!(plan.draw_of(1), Some(RegionDraw::Mask(_))));
    assert_eq!(plan.draw_of(9), Some(BLUR));
}

#[test]
fn slot_flips_during_a_stand_count_once_and_the_next_live_plan_masks_the_holder() {
    let outcome = mask_passes(
        &mask::slot_flips_during_a_stand_count_once_and_the_next_live_plan_masks_the_holder(),
    );
    assert_eq!(outcome.stands(), times(10..=39));
    let plan = live_at(&outcome, 40);
    assert_eq!(plan.draw_of(1), Some(BLUR));
    let mut newcomers = [plan.draw_of(2), plan.draw_of(3)];
    newcomers.sort_by_key(|d| *d == Some(BLUR));
    assert_eq!(newcomers, [Some(SECOND), Some(BLUR)]);
}

#[test]
fn two_shown_masked_one_ends_mid_stand_the_bound_becomes_the_lone_bound() {
    let outcome =
        mask_passes(&mask::two_shown_masked_one_ends_mid_stand_the_bound_becomes_the_lone_bound());
    assert_eq!(outcome.stands(), times(10..=60));
}

#[test]
fn never_masked_face_neither_starts_nor_ends_a_stand() {
    // Track 9's visits, in view and bare: it does not count.
    let at = |k| sequences::CLOCK_START_MS + ms(k);
    let bare_9 = [(9, at(5)), (9, at(6)), (9, at(45)), (9, at(46))];
    let sequence = mask::never_masked_face_neither_starts_nor_ends_a_stand();
    let outcome = mask_passes_with_uncounted(&sequence, &bare_9);
    assert_eq!(outcome.stands(), times(20..=50));
    // Track 9 is never confirmed and first seen after the confirmed faces
    // closed the exemption: it does not count, so it has no region.
    for k in [5, 6, 45, 46] {
        assert_eq!(outcome.plan_at(ms(k)).draw_of(9), None, "frame {k}");
    }
}

#[test]
fn colleague_remembered_does_not_stop_later_stands() {
    let outcome = mask_passes(&mask::colleague_remembered_does_not_stop_later_stands());
    let mut expected = times(10..=24);
    expected.extend(times(41..=120));
    assert_eq!(outcome.stands(), expected);
}

#[test]
fn user_lost_past_grace_from_a_stand_follows_the_setting() {
    let outcome = mask_passes(&mask::user_lost_past_grace_from_a_stand_follows_the_setting());
    assert_eq!(outcome.stands(), times(10..=34));
    for k in 35..51 {
        let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        assert_eq!(outcome.plan_at(ms(k)).policy, lost, "frame {k}");
    }
}

#[test]
fn user_found_again_after_grace_is_confirmed_by_inheritance_and_blurred_until_trusted() {
    let sequence =
        mask::user_found_again_after_grace_is_confirmed_by_inheritance_and_blurred_until_trusted();
    let outcome = mask_passes(&sequence);
    for k in 40..50 {
        assert_eq!(live_at(&outcome, k).draw_of(5), Some(BLUR), "frame {k}");
    }
    assert_eq!(live_at(&outcome, 50).draw_of(5), Some(FIRST));
}

#[test]
fn id_switch_within_grace_stands_then_live_with_the_new_record() {
    let outcome =
        mask_passes(&mask::id_switch_within_grace_stands_then_live_with_the_new_record(false));
    assert_eq!(outcome.stands(), times(10..=24));
    assert_eq!(live_at(&outcome, 25).draw_of(2), Some(FIRST));
    // With a second masked user: no live frame shows the user blurred
    // between the stand and the mask.
    let outcome =
        mask_passes(&mask::id_switch_within_grace_stands_then_live_with_the_new_record(true));
    assert_eq!(outcome.stands(), times(10..=24));
    let plan = live_at(&outcome, 25);
    assert_eq!(
        (plan.draw_of(2), plan.draw_of(3)),
        (Some(FIRST), Some(SECOND))
    );
    let blurred_live = outcome.plans.iter().filter(|p| p.stand.is_none());
    assert!(blurred_live.into_iter().all(|p| p.draw_of(2) != Some(BLUR)));
}

#[test]
fn id_switch_after_a_stand_older_than_1_s_masks_the_new_record_over_the_old_ones_blur() {
    let sequence =
        mask::id_switch_after_a_stand_older_than_1_s_masks_the_new_record_over_the_old_ones_blur();
    let outcome = mask_passes(&sequence);
    let plan = live_at(&outcome, 45);
    assert_eq!(plan.policy, PolicyOutput::Holding);
    let at = |track: u32, draw: RegionDraw| {
        let mut regions = plan.regions.iter();
        regions.position(|r| r.track == Some(TrackId(track)) && r.draw == draw)
    };
    let (old, new) = (at(1, BLUR).unwrap(), at(5, FIRST).unwrap());
    assert!(old < new, "{:?}", plan.regions);
    assert!(!plan.regions[old].detected);
}

#[test]
fn steady_trusted_poster_is_shown_masked_and_makes_the_bound_1_s() {
    let outcome =
        mask_passes(&mask::steady_trusted_poster_is_shown_masked_and_makes_the_bound_1_s());
    assert_eq!(outcome.stands(), times(10..=39));
    let plan = live_at(&outcome, 40);
    assert_eq!(
        (plan.draw_of(1), plan.draw_of(9)),
        (Some(BLUR), Some(SECOND))
    );
}

#[test]
fn poster_alone_is_blurred_and_the_room_is_shown() {
    let outcome = mask_passes(&mask::poster_alone_is_blurred_and_the_room_is_shown());
    for k in 0..31 {
        let plan = live_at(&outcome, k);
        assert_eq!(plan.policy, PolicyOutput::Covered);
        let draws: Vec<_> = plan.regions.iter().map(|r| (r.track, r.draw)).collect();
        assert_eq!(draws, [(Some(TrackId(9)), BLUR)], "frame {k}");
    }
}

#[test]
fn neutral_cause_inside_a_stand_is_neutral_at_once_ends_it_and_no_still_follows() {
    for landmark_error in [false, true] {
        let sequence =
            mask::neutral_cause_inside_a_stand_is_neutral_at_once_ends_it_and_no_still_follows(
                landmark_error,
            );
        let outcome = mask_passes(&sequence);
        assert_eq!(outcome.plan_at(ms(15)).policy, PolicyOutput::Neutral);
        assert_eq!(
            outcome.stands(),
            times(10..=14),
            "landmark error {landmark_error}"
        );
        for k in 16..31 {
            assert_eq!(live_at(&outcome, k).draw_of(1), Some(BLUR), "frame {k}");
        }
    }
}

#[test]
fn state_dropped_on_capture_silence_generation_reset_and_style_change() {
    for (dropping, track) in [
        (Dropping::Silence, 1),
        (Dropping::NewGeneration, 11),
        (Dropping::CaptureError, 12),
        (Dropping::StyleChange, 1),
    ] {
        let sequence =
            mask::state_dropped_on_capture_silence_generation_reset_and_style_change(dropping);
        let outcome = mask_passes(&sequence);
        assert_eq!(outcome.stands(), times(10..=12), "{dropping:?}");
        for k in 16..31 {
            assert_eq!(
                live_at(&outcome, k).draw_of(track),
                Some(BLUR),
                "{dropping:?}, frame {k}"
            );
        }
    }
}

#[test]
fn landmark_model_returns_nothing_face_is_untrusted_blurred_or_standing() {
    let outcome =
        mask_passes(&mask::landmark_model_returns_nothing_face_is_untrusted_blurred_or_standing());
    assert_eq!(outcome.stands(), times(10..=60));
    for k in 10..61 {
        let plan = outcome.plan_at(ms(k));
        assert!(plan.regions.iter().all(|r| r.draw == BLUR), "frame {k}");
    }
}

#[test]
fn a_masked_face_hovering_below_ready_to_start_stands_once_then_blurs_and_is_not_masked_again_stands_to_its_bound_then_blurs()
 {
    let sequence = mask::a_masked_face_hovering_below_ready_to_start_stands_once_then_blurs_and_is_not_masked_again_stands_to_its_bound_then_blurs();
    let outcome = mask_passes(&sequence);
    assert_eq!(outcome.stands(), mask::eleven_seconds(11_297));
    let after = outcome
        .plans
        .iter()
        .filter(|p| p.at_ms > CLOCK_START_MS + ms(9));
    assert!(after.into_iter().all(|p| p.draw_of(1) != Some(FIRST)));
    assert_eq!(outcome.plan_at(11_330).draw_of(1), Some(BLUR));
}

#[test]
fn builder_refuses_more_than_two_ready_faces_in_one_frame() {
    let mut script = mask::masked("three ready");
    let three = [0, 1, 2].map(|i| Face::detected(i as u32, i as u32, mask::place(i)).ready());
    script.frame(0, &three);
    assert!(matches!(
        script.build(),
        Err(sequences::Refusal::TooManyReady { .. })
    ));
    let mut script = mask::masked("two ready");
    script.frame(0, &three[..2]);
    assert!(script.build().is_ok());
}

// The suite rejects a wrong policy under the style: each breaks one rule,
// and a named scenario rejects it.

fn mask_rejection(sequence: &Sequence, policy: &mut dyn sequences::Policy) -> String {
    let why = rejection(sequence, policy);
    assert!(why.contains("mask ledger:"), "{why}");
    why
}

#[test]
fn the_suite_rejects_a_policy_that_plans_without_the_style() {
    let sequence = mask::trusted_faces_masked_others_blurred_live();
    let why = mask_rejection(&sequence, &mut wrong::PlansWithoutTheStyle::default());
    assert!(why.contains("AsStyle"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_leaves_an_untrusted_face_unblurred() {
    let sequence = mask::trusted_faces_masked_others_blurred_live();
    let mut policy = wrong::Rewritten::<wrong::LeavesAnUntrustedFaceUnblurred>::default();
    let why = mask_rejection(&sequence, &mut policy);
    assert!(why.contains("AsStyle"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_stands_past_the_bound() {
    let sequence = mask::two_shown_masked_one_lapses_stands_at_most_1_s_then_live_blurred();
    let mut policy = wrong::Rewritten::<wrong::StandsPastTheBound>::default();
    let why = mask_rejection(&sequence, &mut policy);
    assert!(why.contains("past its bound of 1000 ms"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_stands_a_lone_face_past_its_bound() {
    let sequence = mask::single_shown_masked_face_stands_on_every_frame_for_11_s_then_live_blurred_on_the_first_frame_after_and_never_again_until_masked_live();
    let mut policy = wrong::Rewritten::<wrong::StandsALoneFacePastItsBound>::default();
    let why = mask_rejection(&sequence, &mut policy);
    assert!(why.contains("past its bound of 11000 ms"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_stands_on_a_frame_before_shown_since() {
    let sequence = mask::stand_ends_when_the_face_is_trusted_again_and_the_next_frame_is_live();
    let mut policy = wrong::Rewritten::<wrong::StandsOnAFrameBeforeShownSince>::default();
    let why = mask_rejection(&sequence, &mut policy);
    assert!(why.contains("shown_since"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_stands_for_a_face_never_shown_masked() {
    let sequence = mask::poster_alone_is_blurred_and_the_room_is_shown();
    let mut policy = wrong::Rewritten::<wrong::StandsForAFaceNeverShownMasked>::default();
    let why = mask_rejection(&sequence, &mut policy);
    assert!(why.contains("no lapsing face shown masked"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_ignores_a_trusted_newcomer_in_the_bound() {
    let sequence = mask::newcomer_trusted_during_a_long_stand_ends_it_at_once_and_is_masked_with_the_first_blurred();
    let mut policy = wrong::Rewritten::<wrong::IgnoresATrustedNewcomerInTheBound>::default();
    let why = mask_rejection(&sequence, &mut policy);
    assert!(why.contains("past its bound of 1000 ms"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_stands_after_a_neutral_cause() {
    let sequence =
        mask::neutral_cause_inside_a_stand_is_neutral_at_once_ends_it_and_no_still_follows(false);
    let mut policy = wrong::Rewritten::<wrong::StandsAfterANeutralCause>::default();
    let why = mask_rejection(&sequence, &mut policy);
    assert!(why.contains("before any live plan"), "{why}");
}

#[test]
fn ledger_rejects_a_policy_that_re_trusts_a_refused_face_on_ready_alone() {
    let sequence = mask::a_masked_face_hovering_below_ready_to_start_stands_once_then_blurs_and_is_not_masked_again_stands_to_its_bound_then_blurs();
    let mut policy = wrong::Rewritten::<wrong::ReTrustsARefusedFaceOnReadyAlone>::default();
    let why = mask_rejection(&sequence, &mut policy);
    assert!(why.contains("without ready to start"), "{why}");
}

// The mask ledger's own tests: each check rejects a hand-made plan and
// accepts its corrected twin.

/// A region of track `track` at the still face, drawn `draw`.
fn region_seen(track: u32, detected: bool, draw: RegionDraw) -> RegionSeen {
    RegionSeen {
        rect: still(),
        track: Some(TrackId(track)),
        detected,
        draw,
    }
}

/// A plan for frame `k` under `policy`, asking to stand on `not_before`
/// (ms after the start) when given.
fn plan_seen(k: u64, policy: PolicyOutput, stand: Option<u64>, regions: &[RegionSeen]) -> PlanSeen {
    let request = |at: u64| StandRequest {
        not_before: CaptureTime::from_duration(Duration::from_millis(CLOCK_START_MS + at)),
    };
    PlanSeen {
        at_ms: CLOCK_START_MS + ms(k),
        policy,
        stand: stand.map(request),
        regions: regions.to_vec(),
    }
}

fn covered(k: u64, stand: Option<u64>, regions: &[RegionSeen]) -> PlanSeen {
    plan_seen(k, PolicyOutput::Covered, stand, regions)
}

/// Judges `plans` against `sequence`'s frames, one plan per frame in
/// order, every face confirmed when `confirmed`.
fn judge_plans(sequence: &Sequence, plans: &[PlanSeen], confirmed: bool) -> Result<(), String> {
    let mut ledger = MaskLedger::new();
    let frames = sequence.steps.iter().filter_map(|step| match step {
        Step::Frame(frame) => Some(frame),
        _ => None,
    });
    assert_eq!(frames.clone().count(), plans.len(), "one plan per frame");
    for (frame, plan) in frames.zip(plans) {
        ledger.judge(frame, plan, &|_| confirmed)?;
    }
    Ok(())
}

/// Face 1 at the still place on frames 0 to `last`, each made by `face`.
fn one_face(last: u64, face: impl Fn(u64) -> Face) -> Sequence {
    let mut script = mask::masked("one_face");
    for k in 0..=last {
        script.frame(ms(k), &[face(k)]);
    }
    script.build().unwrap()
}

fn ready_face(_: u64) -> Face {
    Face::detected(1, 1, still()).ready()
}

#[test]
fn mask_ledger_rejects_a_region_without_a_draw_choice_in_a_live_plan() {
    let sequence = one_face(0, ready_face);
    let bad = [covered(
        0,
        None,
        &[region_seen(1, true, RegionDraw::AsStyle)],
    )];
    assert!(judge_plans(&sequence, &bad, true).is_err_and(|why| why.contains("AsStyle")));
    let good = [covered(0, None, &[region_seen(1, true, BLUR)])];
    assert_eq!(judge_plans(&sequence, &good, true), Ok(()));
}

#[test]
fn mask_ledger_rejects_a_mask_on_a_face_the_script_did_not_make_ready() {
    let plans = [covered(0, None, &[region_seen(1, true, FIRST)])];
    let unready = one_face(0, |_| Face::detected(1, 1, still()));
    let why = judge_plans(&unready, &plans, true);
    assert!(why.is_err_and(|why| why.contains("did not make ready")));
    assert_eq!(judge_plans(&one_face(0, ready_face), &plans, true), Ok(()));
}

#[test]
fn mask_ledger_rejects_a_mask_on_a_face_that_cannot_be_confirmed() {
    let sequence = one_face(0, ready_face);
    let plans = [covered(0, None, &[region_seen(1, true, FIRST)])];
    let why = judge_plans(&sequence, &plans, false);
    assert!(why.is_err_and(|why| why.contains("cannot be confirmed")));
}

#[test]
fn mask_ledger_rejects_two_masks_on_one_slot() {
    let mut script = mask::masked("two_faces");
    let faces = [1, 2].map(|i| Face::detected(i, i, mask::place(i as usize)).ready());
    script.frame(0, &faces);
    let sequence = script.build().unwrap();
    let both = |second| {
        [covered(
            0,
            None,
            &[region_seen(1, true, FIRST), region_seen(2, true, second)],
        )]
    };
    let why = judge_plans(&sequence, &both(FIRST), true);
    assert!(why.is_err_and(|why| why.contains("two masks")));
    assert_eq!(judge_plans(&sequence, &both(SECOND), true), Ok(()));
}

#[test]
fn mask_ledger_rejects_a_slot_change_while_shown_masked() {
    let sequence = one_face(1, ready_face);
    let plans = |second| {
        [
            covered(0, None, &[region_seen(1, true, FIRST)]),
            covered(1, None, &[region_seen(1, true, second)]),
        ]
    };
    let why = judge_plans(&sequence, &plans(SECOND), true);
    assert!(why.is_err_and(|why| why.contains("shown masked in slot")));
    assert_eq!(judge_plans(&sequence, &plans(FIRST), true), Ok(()));
}

#[test]
fn mask_ledger_rejects_a_stand_past_its_bound() {
    // Two faces masked at 0; one blurred from 500 ms, standing.
    let mut script = mask::masked("two_faces_bound");
    let face = |who: u32| Face::detected(who, who, mask::place(who as usize)).ready();
    for t in [0, 500, 1000, 1001] {
        script.frame(t, &[face(1), face(2)]);
    }
    let sequence = script.build().unwrap();
    let request = |t: u64, blurred| PlanSeen {
        at_ms: CLOCK_START_MS + t,
        ..covered(
            0,
            Some(0),
            &[region_seen(1, true, blurred), region_seen(2, true, SECOND)],
        )
    };
    let first = PlanSeen {
        at_ms: CLOCK_START_MS,
        ..covered(
            0,
            None,
            &[region_seen(1, true, FIRST), region_seen(2, true, SECOND)],
        )
    };
    let past = [
        first.clone(),
        request(500, BLUR),
        request(1000, BLUR),
        request(1001, BLUR),
    ];
    let why = judge_plans(&sequence, &past, true);
    assert!(why.is_err_and(|why| why.contains("past its bound of 1000 ms")));
    let within = [
        first,
        request(500, BLUR),
        request(1000, BLUR),
        PlanSeen {
            stand: None,
            ..request(1001, BLUR)
        },
    ];
    assert_eq!(judge_plans(&sequence, &within, true), Ok(()));
}

#[test]
fn mask_ledger_rejects_a_lone_faces_stand_past_its_bound() {
    // One face masked at 0, then detected every 500 ms (within the grace
    // period) and blurred, standing, to 11 000 ms; then once at 11 001 ms.
    let standing: Vec<u64> = (500..=11_000).step_by(500).collect();
    let sequence = {
        let mut script = mask::masked("one_face_bound");
        for t in [0].iter().chain(&standing).chain(&[11_001]) {
            script.frame(*t, &[ready_face(0)]);
        }
        script.build().unwrap()
    };
    let request = |t: u64| PlanSeen {
        at_ms: CLOCK_START_MS + t,
        ..covered(0, Some(0), &[region_seen(1, true, BLUR)])
    };
    let plans = |last: PlanSeen| {
        let mut plans = vec![covered(0, None, &[region_seen(1, true, FIRST)])];
        plans.extend(standing.iter().map(|t| request(*t)));
        plans.push(last);
        plans
    };
    let why = judge_plans(&sequence, &plans(request(11_001)), true).unwrap_err();
    assert!(why.contains("past its bound of 11000 ms"), "{why}");
    let live = PlanSeen {
        stand: None,
        ..request(11_001)
    };
    assert_eq!(judge_plans(&sequence, &plans(live), true), Ok(()));
}

#[test]
fn mask_ledger_rejects_not_before_before_a_lapsing_faces_shown_since() {
    let sequence = one_face(2, ready_face);
    let plans = |not_before| {
        [
            covered(0, None, &[region_seen(1, true, BLUR)]),
            covered(1, None, &[region_seen(1, true, FIRST)]),
            covered(2, Some(not_before), &[region_seen(1, true, BLUR)]),
        ]
    };
    let why = judge_plans(&sequence, &plans(ms(1) - 1), true);
    assert!(why.is_err_and(|why| why.contains("shown_since")));
    assert_eq!(judge_plans(&sequence, &plans(ms(1)), true), Ok(()));
}

#[test]
fn mask_ledger_rejects_a_first_request_with_no_lapsing_face() {
    let sequence = one_face(1, ready_face);
    let plans = |second| {
        [
            covered(0, None, &[region_seen(1, true, FIRST)]),
            covered(1, Some(0), &[region_seen(1, true, second)]),
        ]
    };
    let why = judge_plans(&sequence, &plans(FIRST), true);
    assert!(why.is_err_and(|why| why.contains("no lapsing face shown masked")));
    assert_eq!(judge_plans(&sequence, &plans(BLUR), true), Ok(()));
}

#[test]
fn mask_ledger_rejects_a_request_before_the_first_live_plan_after_a_neutral_plan() {
    let sequence = one_face(2, ready_face);
    let plans = |stand| {
        [
            covered(0, None, &[region_seen(1, true, FIRST)]),
            plan_seen(1, PolicyOutput::Neutral, None, &[]),
            covered(2, stand, &[region_seen(1, true, BLUR)]),
        ]
    };
    let why = judge_plans(&sequence, &plans(Some(0)), true);
    assert!(why.is_err_and(|why| why.contains("before any live plan")));
    assert_eq!(judge_plans(&sequence, &plans(None), true), Ok(()));
}

#[test]
fn mask_ledger_rejects_a_request_on_a_plan_that_is_not_covered_or_holding() {
    let sequence = one_face(1, ready_face);
    let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    let plans = |stand| {
        [
            covered(0, None, &[region_seen(1, true, FIRST)]),
            plan_seen(1, lost, stand, &[]),
        ]
    };
    let why = judge_plans(&sequence, &plans(Some(0)), true);
    assert!(why.is_err_and(|why| why.contains("a stand request on a")));
    assert_eq!(judge_plans(&sequence, &plans(None), true), Ok(()));
}

#[test]
fn mask_ledger_rejects_a_mask_after_a_blur_without_ready_to_start() {
    let plans = [
        covered(0, None, &[region_seen(1, true, FIRST)]),
        covered(1, None, &[region_seen(1, true, BLUR)]),
        covered(2, None, &[region_seen(1, true, FIRST)]),
    ];
    let keep = one_face(2, |k| {
        let face = Face::detected(1, 1, still());
        if k == 2 {
            face.ready_not_to_start()
        } else {
            face.ready()
        }
    });
    let why = judge_plans(&keep, &plans, true);
    assert!(why.is_err_and(|why| why.contains("without ready to start")));
    assert_eq!(judge_plans(&one_face(2, ready_face), &plans, true), Ok(()));
    // A held region drawn blurred is no detection: it does not count.
    let held = [
        covered(0, None, &[region_seen(1, true, FIRST)]),
        covered(1, None, &[region_seen(1, false, BLUR)]),
        covered(2, None, &[region_seen(1, true, FIRST)]),
    ];
    assert_eq!(judge_plans(&keep, &held, true), Ok(()));
}

#[test]
fn a_face_the_landmark_stage_returned_nothing_for_is_masked_again_only_when_ready_to_start() {
    let sequence =
        mask::a_face_the_landmark_stage_returned_nothing_for_is_masked_again_only_when_ready_to_start();
    let outcome = mask_passes(&sequence);
    // Refused on frame 10: it stands to the 1 s bound, then is blurred,
    // though its mask is `ready` on every frame from 11.
    assert_eq!(outcome.stands(), times(10..=39));
    for k in 11..61 {
        let draw = outcome.plan_at(ms(k)).draw_of(1);
        assert_eq!(draw, Some(BLUR), "frame {k}");
    }
    assert_eq!(live_at(&outcome, 61).draw_of(1), Some(FIRST));
}

// ---------------------------------------------------------------------------
// Covering switched off (ADR-0004, amendment of 2026-12-13). The ledger
// allows `NotCovering`, and a bare face under it, only on a frame whose
// input says covering is off and that no rule makes neutral, and there it
// requires it; its faces go on across the switch, so the frame after the
// switch back must be covered at once.

/// Runs `scenario` under every setting and margin through the real policy;
/// each run must pass the ledger. Returns each run's states in frame order,
/// keyed by frame number.
fn covering_runs(
    scenario: &dyn Fn(FaceLostSetting, CoverMargin) -> Sequence,
) -> Vec<Vec<(u64, PolicyOutput)>> {
    let mut runs = Vec::new();
    for s in SETTINGS {
        for m in MARGINS {
            let sequence = scenario(s, m);
            let outcome = sequences::run(
                &sequence,
                &mut CoverPolicy::new(),
                &mut RegionsOnlyCover::new(),
            );
            assert_eq!(outcome.rejection, None, "{s:?} {m:?}");
            let by_frame = outcome.outputs.iter().map(|(at, output)| {
                let k = (at - CLOCK_START_MS) / sequences::FRAME_MS;
                (k, *output)
            });
            runs.push(by_frame.collect());
        }
    }
    runs
}

/// The state of frame `k` in `run`.
fn state_of(run: &[(u64, PolicyOutput)], k: u64) -> PolicyOutput {
    let found = run.iter().find(|(at, _)| *at == k);
    found.map(|(_, output)| *output).unwrap()
}

#[test]
fn covering_off_from_the_start_waits_out_the_start_up_then_covers_nothing() {
    for run in covering_runs(&scenarios::covering_off_from_the_start) {
        for &(k, output) in &run {
            let expected = if ms(k) <= GRACE_MS {
                PolicyOutput::Neutral
            } else {
                PolicyOutput::NotCovering
            };
            assert_eq!(output, expected, "frame {k}");
        }
    }
}

#[test]
fn covering_on_off_on_covers_the_first_frame_after_the_switch_back() {
    for run in covering_runs(&scenarios::covering_on_off_on) {
        assert!(
            run.iter()
                .all(|(_, output)| *output != PolicyOutput::Neutral)
        );
        for k in 30..60 {
            assert_eq!(state_of(&run, k), PolicyOutput::NotCovering, "frame {k}");
        }
        // Lost at frame 55 while covering was off: held, not searched for
        // again, in the first frame after the switch.
        assert_eq!(state_of(&run, 60), PolicyOutput::Holding);
    }
}

#[test]
fn a_face_appearing_while_covering_is_off_is_covered_at_the_switch_back() {
    for run in covering_runs(&scenarios::a_face_appears_while_covering_is_off) {
        assert_eq!(state_of(&run, 39), PolicyOutput::NotCovering);
        assert_eq!(state_of(&run, 59), PolicyOutput::NotCovering);
        assert_eq!(state_of(&run, 60), PolicyOutput::Covered);
    }
}

#[test]
fn covering_off_still_sends_the_neutral_frame_after_a_capture_error() {
    for run in covering_runs(&scenarios::covering_off_with_a_capture_error) {
        assert_eq!(state_of(&run, 29), PolicyOutput::NotCovering);
        assert_eq!(state_of(&run, 30), PolicyOutput::Neutral);
        assert_eq!(state_of(&run, 89), PolicyOutput::NotCovering);
    }
}

#[test]
fn covering_off_still_sends_the_neutral_frame_after_a_device_switch() {
    for run in covering_runs(&scenarios::covering_off_with_a_device_switch) {
        assert_eq!(state_of(&run, 29), PolicyOutput::NotCovering);
        assert_eq!(state_of(&run, 30), PolicyOutput::Neutral);
        assert_eq!(state_of(&run, 89), PolicyOutput::NotCovering);
    }
}

#[test]
fn the_suite_rejects_a_policy_that_goes_not_covering_while_the_input_says_on() {
    let sequence = scenarios::covering_on_off_on(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::GoesNotCoveringWhileOn::default());
    assert!(why.contains("step 0:"), "{why}");
    assert!(why.contains("state NotCovering"), "{why}");
}

#[test]
fn the_suite_rejects_a_policy_that_forgets_its_faces_while_off() {
    let sequence = scenarios::covering_on_off_on(DEFAULT.0, DEFAULT.1);
    let why = rejection(&sequence, &mut wrong::ForgetsItsFacesWhileOff::default());
    assert!(why.contains("step 60:"), "{why}");
    assert!(why.contains("state FaceNotFound"), "{why}");
}

/// Under the mask style: face 1 masked for 1 s, then covering off for
/// 1 s, in which the face is lost for five frames and found again, then
/// covering on with the face still there. It is masked again in the first
/// frame after the switch, and when its mask lapses two frames later the
/// picture may stand only on a frame from after the switch: nothing shown
/// masked before covering was off may stand after it. The pixel ledger
/// judges the off frames by its rule for covering off; the mask ledger
/// forgets what was shown at a `NotCovering` plan, as at a `Neutral` one.
#[test]
fn covering_on_off_on_under_the_mask_style_passes_the_mask_ledger() {
    let mut script = mask::masked("covering_on_off_on_under_the_mask_style");
    script.confirmed_from(1, 0);
    let seen = || Face::detected(1, 1, mask::place(1));
    for k in 0..90 {
        match k {
            30 => script.covering(Covering::Off),
            60 => script.covering(Covering::On),
            _ => {}
        }
        let face = match k {
            40..45 => Face::lost(1, 1, Some(mask::place(1))),
            62..66 => seen(),
            _ => seen().ready(),
        };
        script.frame(ms(k), &[face]);
    }
    let outcome = mask_passes(&script.build().unwrap());
    for k in 30..60 {
        let plan = outcome.plan_at(ms(k));
        assert_eq!(plan.policy, PolicyOutput::NotCovering, "frame {k}");
    }
    assert_eq!(live_at(&outcome, 60).draw_of(1), Some(FIRST));
    let switch_back = CaptureTime::from_duration(Duration::from_millis(CLOCK_START_MS + ms(60)));
    let requests: Vec<_> = outcome.plans.iter().filter_map(|p| p.stand).collect();
    assert!(
        !requests.is_empty(),
        "premise: the lapse at frame 62 stands"
    );
    for request in requests {
        assert!(request.not_before >= switch_back, "{request:?}");
    }
}

#[test]
fn ledger_rejects_not_covering_while_the_input_says_on_and_accepts_it_while_off() {
    let mut script = Script::new("ledger_not_covering", DEFAULT.0, DEFAULT.1);
    script.confirmed_from(1, ms(10));
    script.frame(ms(0), &[Face::detected(1, 1, still())]);
    script.covering(Covering::Off);
    script.frame(ms(1), &[Face::detected(1, 1, still())]);
    let sequence = script.build().unwrap();
    let off_bare = (PolicyOutput::NotCovering, Paint::Camera);
    let on_bare = [(PolicyOutput::NotCovering, Paint::Camera), off_bare.clone()];
    let why = judge_by_hand(&sequence, &on_bare).unwrap_err();
    assert!(why.contains("state NotCovering"), "{why}");
    let covered = (PolicyOutput::Covered, over_still());
    assert_eq!(
        judge_by_hand(&sequence, &[covered.clone(), off_bare]),
        Ok(())
    );
    // Under `Off` a frame no rule makes neutral must be `NotCovering`.
    let why = judge_by_hand(&sequence, &[covered.clone(), covered]).unwrap_err();
    assert!(why.contains("requires NotCovering"), "{why}");
}
