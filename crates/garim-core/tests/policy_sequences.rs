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
    CaptureGeneration, CaptureTime, CoverMargin, CoverPlan, CoverPolicy, CoverRegion,
    FaceLostSetting, Fallback, FrameBuffer, FrameSize, OutputLoan, PersonSignal, PixelFormat,
    PixelPoint, PixelRect, PolicyConfig, PolicyInput, PolicyOutput, Recovery, Stage, StageError,
    compose,
};
use sequences::scenarios::{self, Arrival, MARGINS, SETTINGS, face, ms, still};
use sequences::wrong;
use sequences::{
    CAMERA, Face, FrameStep, Ledger, MARKER, NEUTRAL, Observed, Outcome, RegionsOnlyCover,
    STAND_IN, Script, Sequence, Step, jitter, jittered,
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
/// reached `Covered` within the grace. The caller asserts the residuals.
fn run_passing(
    scenario: &dyn Fn(FaceLostSetting, CoverMargin) -> Sequence,
    s: FaceLostSetting,
    m: CoverMargin,
) -> Outcome {
    let sequence = scenario(s, m);
    let outcome = sequences::run(
        &sequence,
        &mut CoverPolicy::new(),
        &mut RegionsOnlyCover::new(),
    );
    assert_eq!(outcome.rejection, None);
    assert!(outcome.covered_within_the_grace());
    outcome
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
                whole_frame_cover_image_snug: 2, 0;
                whole_frame_cover_image_generous: 2, 1;
                whole_frame_cover_image_very_generous: 2, 2;
                show_as_is_snug: 3, 0;
                show_as_is_generous: 3, 1;
                show_as_is_very_generous: 3, 2;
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
    a_flickering_false_detection_is_covered_and_never_uncovers_the_real_face => flickering_false_detection;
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
    an_unconfirmed_phantom_beside_a_steady_face_is_held_then_forgotten => phantom_seen_once;
    a_second_face_seen_for_0_2_s_is_held_then_forgotten => second_face_seen_briefly;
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
    let outcome = passes(&scenarios::flickering_false_detection, s, m);
    let mut states = outcome.outputs.iter().map(|(_, state)| *state);
    assert!(states.all(|s| matches!(s, PolicyOutput::Covered | PolicyOutput::Holding)));
    assert!(outcome.reaches(PolicyOutput::Holding));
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
    let outcome = passes(&scenarios::a_phantom_seen_once_beside_a_steady_face, s, m);
    assert!(outcome.reaches(PolicyOutput::Holding));
    let mut states = outcome.outputs.iter().map(|(_, state)| *state);
    assert!(states.all(|s| matches!(s, PolicyOutput::Covered | PolicyOutput::Holding)));
}

fn second_face_seen_briefly(s: FaceLostSetting, m: CoverMargin) {
    let outcome = run_passing(&scenarios::a_second_face_seen_for_0_2_s, s, m);
    assert!(outcome.reaches(PolicyOutput::Holding));
    let mut states = outcome.outputs.iter().map(|(_, state)| *state);
    assert!(states.all(|s| matches!(s, PolicyOutput::Covered | PolicyOutput::Holding)));
    // Face 2 stays in the picture after it is forgotten, so it is bare under
    // `Covered`, which the ledger counts; nothing else is, and nothing before
    // its grace period ends (last detected on frame 26).
    let forgotten_from = sequences::CLOCK_START_MS + ms(26) + sequences::GRACE_MS;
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
