// SPDX-License-Identifier: GPL-3.0-or-later
//! The named synthetic scenarios of `garim-core`'s sequence suite, run
//! through the whole frame loop (capture, the real tracker and policy, the
//! hand-off, compose and the virtual camera) and judged by the same ledger,
//! frame by frame and pixel by pixel (roadmap, phase 2).
//!
//! The detector is the scenario: it reads the step number from the tagged
//! pixel and reports that step's detected boxes; the tracker between it and
//! the policy is the real one. The cover is the suite's stand-in, which
//! leaves the camera picture outside the plan's regions, and the camera
//! picture is uniform, so the ledger's "bare" test means what it means at
//! policy level. Each scenario's expectations are those of
//! `garim-core/tests/policy_sequences.rs`, unchanged.
//!
//! Scenarios run at 240x135 at policy level run here at 240x136 (the
//! capture crops to an even height); every face lies inside both.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "../../garim-core/tests/sequences/mod.rs"]
#[expect(
    dead_code,
    unused_imports,
    reason = "the policy-level suite's wrong policies, refusals and markers are not used here"
)]
mod sequences;

#[path = "pipeline/support.rs"]
#[expect(
    dead_code,
    reason = "the other pipeline test binaries read what this one does not"
)]
mod support;

use std::sync::Arc;

use garim_app::pipeline::{Detect, Settings};
use garim_capture::{ColourRange, Plane, SourcePicture, SourcePlanes};
use garim_core::{
    CaptureErrorKind, CoverMargin, Covering, FaceLostSetting, Frame, FrameSize, PersonSignal,
    PixelRect, PolicyOutput, Recovery, Stage, StageError,
};
use garim_vcam::fake::Sent;
use garim_vision::Detection;
use sequences::scenarios::{self, Arrival, MARGINS, SETTINGS};
use sequences::{CAMERA, Ledger, Observed, Outcome, RegionsOnlyCover, Sequence, Step};
use support::{
    COLOUR, Harness, PACED, Setup, at, camera_pixel, detection, frame_number, is_neutral, render,
};

/// The loop's frame size: the scenarios' 240x135, at an even height.
fn loop_size() -> FrameSize {
    FrameSize::new(240, 136).unwrap()
}

/// The camera after a device change: another size, so the capture starts a
/// new generation and crops it back to the loop's size.
fn other_device() -> FrameSize {
    FrameSize::new(240, 180).unwrap()
}

/// What the scenario detector answers on each step, by step index: the
/// boxes the detector found, or the step's inference error.
type Answers = Vec<Result<Vec<PixelRect>, StageError>>;

/// Each step's answer, taken from the step `lag` steps earlier (the first
/// step's for the first `lag`). An inference error keeps its stage and is
/// returned as `Retry`: a `Restart` or `Fatal` would make the loop rebuild
/// or give up the detector, which the scenario does not script.
fn answers(sequence: &Sequence, lag: usize) -> Answers {
    let own: Answers = sequence
        .steps
        .iter()
        .map(|step| match step {
            Step::Frame(frame) => match frame.error {
                Some(error) => Err(StageError {
                    stage: error.stage,
                    recovery: Recovery::Retry,
                }),
                None => Ok(frame
                    .faces
                    .iter()
                    .filter_map(|face| face.detected)
                    .collect()),
            },
            Step::NewGeneration(_) | Step::CaptureError | Step::CaptureSilence => Ok(Vec::new()),
        })
        .collect();
    (0..own.len())
        .map(|k| own[k.saturating_sub(lag)].clone())
        .collect()
}

/// The scenario as a detector: it reads the step number from the tagged
/// pixel and answers that step's boxes or error. The `Restart` and `Fatal`
/// recoveries of `inference_errors` are not exercised here (see
/// [`answers`]); `tests/pipeline.rs` covers them.
struct ScenarioDetector {
    answers: Arc<Answers>,
    out: Vec<Detection>,
}

impl Detect for ScenarioDetector {
    fn detect(&mut self, frame: &Frame<'_>) -> Result<&[Detection], StageError> {
        let step = frame.row(0).and_then(frame_number).expect("a tagged frame");
        let boxes = self.answers[step as usize]
            .as_ref()
            .map_err(|error| *error)?;
        self.out.clear();
        self.out.extend(boxes.iter().copied().map(detection));
        Ok(&self.out)
    }
}

/// The uniform camera picture of one source size, built once: each frame
/// only rewrites the tag pixel, at the top left of the window the capture
/// crops to the loop's size.
struct Camera {
    size: FrameSize,
    bytes: Vec<u8>,
    tag: usize,
}

impl Camera {
    fn new(size: FrameSize) -> Camera {
        let (width, height) = (size.width() as usize, size.height() as usize);
        // The capture crops a centred window starting on an even row.
        let top = (size.height().saturating_sub(loop_size().height()) / 2) & !1;
        Camera {
            size,
            bytes: [CAMERA, CAMERA, CAMERA, 0xFF].repeat(width * height),
            tag: top as usize * width * 4,
        }
    }

    /// Delivers the picture tagged `n`, captured at `millis`.
    fn deliver(&mut self, harness: &mut Harness, n: u32, millis: u64) {
        self.bytes[self.tag..self.tag + 4].copy_from_slice(&camera_pixel(n, 0, 0));
        let picture = SourcePicture {
            size: self.size,
            planes: SourcePlanes::Bgra(Plane {
                bytes: &self.bytes,
                stride: self.size.width() as usize * 4,
            }),
            range: ColourRange::Full,
            matrix: None,
        };
        harness.set_clock(millis);
        harness
            .capture
            .as_mut()
            .unwrap()
            .deliver(&picture, at(millis));
    }
}

/// Whether the sent frame's top-left pixel still shows the camera's tag:
/// not under `Neutral` or a whole-frame cover, and not where a region's
/// marker covers it (a face in the top-left corner).
fn keeps_the_tag(sent: &Sent) -> bool {
    let whole_frame = matches!(
        sent.policy,
        PolicyOutput::Neutral
            | PolicyOutput::FaceNotFound(
                FaceLostSetting::StrongBlur | FaceLostSetting::WholeFrameCover
            )
    );
    !whole_frame && sent.bytes[..3] != [sequences::MARKER; 3]
}

/// Whether the bottom-right pixel, away from every face the scenarios
/// place, shows the camera picture.
fn corner_shows_the_camera(sent: &Sent) -> bool {
    sent.bytes[sent.bytes.len() - 4..sent.bytes.len() - 1] == [CAMERA; 3]
}

fn settings(face_lost: FaceLostSetting, margin: CoverMargin) -> Settings {
    Settings {
        face_lost,
        margin,
        render: render(COLOUR),
        covering: Covering::On,
    }
}

/// Feeds `sequence` through the whole loop, its detector answering `lag`
/// steps late, and judges every sent frame with a fresh [`Ledger`], as
/// `sequences::run` does at policy level. Runs to the end; the first
/// rejection is kept. Also returns, for each `Covered` frame, whether its
/// bottom-right corner shows the camera picture.
fn through_the_loop(sequence: &Sequence, lag: usize) -> (Outcome, Vec<bool>) {
    let mut in_force = sequence
        .steps
        .iter()
        .find_map(|step| match step {
            Step::Frame(frame) => Some((frame.face_lost, frame.margin)),
            Step::NewGeneration(_) | Step::CaptureError | Step::CaptureSilence => None,
        })
        .unwrap();
    let answers = Arc::new(answers(sequence, lag));
    let mut harness = Setup {
        size: loop_size(),
        capture_size: loop_size(),
        settings: settings(in_force.0, in_force.1),
        limits: PACED,
        ..Setup::default()
    }
    .start_with(
        move || {
            Ok(ScenarioDetector {
                answers: Arc::clone(&answers),
                out: Vec::new(),
            })
        },
        |_| Ok(RegionsOnlyCover::new()),
    );
    assert!(is_neutral(&harness.next()), "start-up is neutral");
    let size = loop_size();
    let (width, height) = (size.width() as usize, size.height() as usize);
    let mut camera = Camera::new(size);
    let mut corners = Vec::new();
    let mut ledger = Ledger::new();
    let mut outputs = Vec::new();
    let mut rejection = None;
    for (index, step) in sequence.steps.iter().enumerate() {
        let verdict = match step {
            Step::NewGeneration(_) => {
                camera = Camera::new(other_device());
                ledger.forget();
                Ok(())
            }
            Step::CaptureError => {
                harness.fail(StageError {
                    stage: Stage::Capture(CaptureErrorKind::Other),
                    recovery: Recovery::Retry,
                });
                let sent = harness.next();
                let observed = Observed::from_parts(sent.policy, &sent.bytes, width * 4, size);
                ledger.judge_capture_error(&observed)
            }
            Step::CaptureSilence => panic!(
                "no shared scenario holds a capture silence; the pipeline's silence is tested in tests/pipeline.rs"
            ),
            Step::Frame(frame) => {
                if (frame.face_lost, frame.margin) != in_force {
                    in_force = (frame.face_lost, frame.margin);
                    harness
                        .pipeline()
                        .set_settings(settings(in_force.0, in_force.1));
                }
                let n = u32::try_from(index).unwrap();
                camera.deliver(&mut harness, n, frame.at_ms);
                let sent = harness.next();
                assert_eq!(sent.bytes.len(), width * height * 4);
                if keeps_the_tag(&sent) {
                    let got = frame_number(&sent.bytes);
                    let name = sequence.name;
                    assert_eq!(got, Some(n), "{name}: step {index} sent another frame");
                }
                if sent.policy == PolicyOutput::Covered {
                    corners.push(corner_shows_the_camera(&sent));
                }
                outputs.push((frame.at_ms, sent.policy));
                let observed = Observed::from_parts(sent.policy, &sent.bytes, width * 4, size);
                ledger.judge(frame, &observed).map_err(|reason| {
                    format!(
                        "at {} ms under {:?} and {:?}: {reason}",
                        frame.at_ms, frame.face_lost, frame.margin
                    )
                })
            }
        };
        if let (Err(reason), None) = (verdict, &rejection) {
            rejection = Some(format!("{}, step {index}: {reason}", sequence.name));
        }
    }
    let outcome = Outcome {
        outputs,
        rejection,
        excuses_used: ledger.excuses_used().clone(),
        residuals: ledger.residuals().to_vec(),
        uncounted: ledger.uncounted().to_vec(),
    };
    (outcome, corners)
}

// ---------------------------------------------------------------------------
// The checks of `policy_sequences.rs`, unchanged, on the loop's outcome.

fn run_passing(
    scenario: &dyn Fn(FaceLostSetting, CoverMargin) -> Sequence,
    s: FaceLostSetting,
    m: CoverMargin,
) -> Outcome {
    let (outcome, _) = through_the_loop(&scenario(s, m), 0);
    assert_eq!(outcome.rejection, None);
    assert!(outcome.covered_within_the_grace(), "{s:?}, {m:?}");
    outcome
}

/// For a scenario in which every face that is bare under `Covered` or
/// `Holding` counts: no residual, and no face left bare for not counting.
fn passes(
    scenario: &dyn Fn(FaceLostSetting, CoverMargin) -> Sequence,
    s: FaceLostSetting,
    m: CoverMargin,
) -> Outcome {
    let outcome = run_passing(scenario, s, m);
    assert_eq!(outcome.residuals, [], "{s:?}, {m:?}");
    assert_eq!(outcome.uncounted, [], "{s:?}, {m:?}");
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

fn only_covered_or_holding(outcome: &Outcome) -> bool {
    outcome
        .outputs
        .iter()
        .all(|(_, s)| matches!(s, PolicyOutput::Covered | PolicyOutput::Holding))
}

/// Runs `check` under every face-lost setting and margin.
fn under_each_setting_and_margin(check: impl Fn(FaceLostSetting, CoverMargin)) {
    for s in SETTINGS {
        for m in MARGINS {
            check(s, m);
        }
    }
}

#[test]
fn sitting_still_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        // `passes`, inline, to keep the corners.
        let (outcome, corners) = through_the_loop(&scenarios::sitting_still(s, m), 0);
        assert_eq!(outcome.rejection, None);
        assert!(outcome.covered_within_the_grace(), "{s:?}, {m:?}");
        assert_eq!(outcome.residuals, [], "{s:?}, {m:?}");
        assert_eq!(outcome.uncounted, [], "{s:?}, {m:?}");
        let mut states = outcome.outputs.iter().map(|(_, state)| *state);
        assert!(
            states.all(|state| state == PolicyOutput::Covered),
            "{s:?}, {m:?}"
        );
        // A loop that covered the whole frame would pass the ledger; the
        // corner, far from the face, must show the camera on every frame.
        assert_eq!(corners.len(), outcome.outputs.len());
        assert!(corners.iter().all(|shows| *shows), "{s:?}, {m:?}");
    });
}

#[test]
fn turning_away_within_the_grace_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::turning_away_within_the_grace, s, m);
        assert!(outcome.reaches(PolicyOutput::Holding), "{s:?}, {m:?}");
        assert!(face_not_found(&outcome).is_empty(), "{s:?}, {m:?}");
    });
}

#[test]
fn turning_away_past_the_grace_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::turning_away_past_the_grace, s, m);
        assert!(outcome.reaches(PolicyOutput::Holding), "{s:?}, {m:?}");
        let states = face_not_found(&outcome);
        assert_eq!(states.len(), 2, "{s:?}, {m:?}");
        assert_eq!(states[0], PolicyOutput::FaceNotFound(s));
    });
}

#[test]
fn leaving_while_unknown_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let unknown = |s, m| scenarios::leaving_and_returning(s, m, PersonSignal::Unknown);
        let outcome = passes(&unknown, s, m);
        assert!(!outcome.reaches(PolicyOutput::NoPerson), "{s:?}, {m:?}");
        assert!(
            outcome.reaches(PolicyOutput::FaceNotFound(s)),
            "{s:?}, {m:?}"
        );
    });
}

// `leaving_and_returning` under an `Absent` person signal is left out: the
// loop sends `PersonSignal::Unknown` until segmentation gives it a real
// person signal (phase 4 of docs/roadmap.md, 4A Segmentation).

#[test]
fn two_people_one_leaves_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::two_people_one_leaves, s, m);
        assert!(face_not_found(&outcome).is_empty(), "{s:?}, {m:?}");
        assert!(outcome.reaches(PolicyOutput::Holding), "{s:?}, {m:?}");
    });
}

#[test]
fn drifting_while_held_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::drifting_while_held, s, m);
        assert!(outcome.reaches(PolicyOutput::Holding), "{s:?}, {m:?}");
        assert!(face_not_found(&outcome).is_empty(), "{s:?}, {m:?}");
    });
}

#[test]
fn hand_over_face_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::hand_over_face, s, m);
        assert!(outcome.reaches(PolicyOutput::Holding), "{s:?}, {m:?}");
        assert_eq!(face_not_found(&outcome), [PolicyOutput::FaceNotFound(s)]);
    });
}

/// The real tracker never confirms a phantom seen on one frame. The one of
/// frame 5, before the real face is confirmed (frame 10), is exempt: held
/// for the grace period and then forgotten. Each later one does not count
/// (ADR-0004's second amendment of 2026-12-20): bare on its one frame and
/// never held. Past the grace the shared ledger requires each phantom's box
/// to show camera pixels.
#[test]
fn flickering_false_detection_through_the_loop() {
    // Written out from the script: phantom 100 + corner on frame k, the
    // corner (k / 10) mod 4, at 33 ms a frame from the run's clock start.
    let at = |k: u64| sequences::CLOCK_START_MS + 33 * k;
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
    under_each_setting_and_margin(|s, m| {
        let outcome = run_passing(&scenarios::flickering_false_detection, s, m);
        assert_eq!(outcome.residuals, [], "{s:?}, {m:?}");
        assert_eq!(outcome.uncounted, expected, "{s:?}, {m:?}");
        assert!(only_covered_or_holding(&outcome), "{s:?}, {m:?}");
        assert!(outcome.reaches(PolicyOutput::Holding), "{s:?}, {m:?}");
    });
}

/// The real tracker refuses the 33 detections with its error, and the
/// policy keeps the frames neutral for one grace period after the last
/// refused frame (ADR-0004; issue #112).
#[test]
fn crowd_above_the_limit_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::crowd_above_the_limit, s, m);
        assert!(outcome.reaches(PolicyOutput::Neutral), "{s:?}, {m:?}");
        let last = outcome.outputs.last().map(|(_, state)| *state);
        assert_eq!(last, Some(PolicyOutput::Covered), "{s:?}, {m:?}");
    });
}

/// The policy-level scenario of the crowd as a tracker error. Here the
/// scenario detector itself returns the `Track` error, so the real tracker
/// is skipped on those frames; its own refusal is
/// `a_crowd_of_held_and_new_tracks_opens_the_window` and
/// `crowd_above_the_limit_through_the_loop`.
#[test]
fn crowd_as_track_error_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::crowd_as_track_error, s, m);
        assert!(outcome.reaches(PolicyOutput::Neutral), "{s:?}, {m:?}");
        let last = outcome.outputs.last().map(|(_, state)| *state);
        assert_eq!(last, Some(PolicyOutput::Covered), "{s:?}, {m:?}");
    });
}

/// A 16x16 box in cell `i` of a 15-column grid 16 px apart.
fn grid_box(i: usize) -> PixelRect {
    PixelRect {
        x: 16 * (i % 15) as i32,
        y: 16 * (i / 15) as i32,
        width: 16,
        height: 16,
    }
}

/// 20 faces detected; then, while those are held by the tracker, 13 new
/// ones elsewhere: 33 tracks, so the real tracker fails with 32 or fewer
/// detections (`garim-vision` `track.rs`, `advance`). The frames after it
/// are neutral for one grace period, then the face left is covered
/// (ADR-0004; issue #112). The sequence is driven by
/// hand: the ledger judges by the tracks a scenario declares, and these
/// arise only inside the real tracker.
#[test]
fn a_crowd_of_held_and_new_tracks_opens_the_window() {
    const START: u64 = sequences::CLOCK_START_MS;
    let held: Vec<PixelRect> = (0..20).map(grid_box).collect();
    let new: Vec<PixelRect> = (20..33).map(grid_box).collect();
    let mut answers: Answers = vec![Ok(held); 5];
    answers.push(Ok(new));
    let refused = START + 5 * sequences::FRAME_MS;
    answers.extend((0..25).map(|_| Ok(vec![grid_box(40)])));
    let answers = Arc::new(answers);
    let steps = answers.len();
    let mut harness = Setup {
        size: loop_size(),
        capture_size: loop_size(),
        settings: settings(FaceLostSetting::StrongBlur, CoverMargin::Generous),
        limits: PACED,
        ..Setup::default()
    }
    .start_with(
        move || {
            Ok(ScenarioDetector {
                answers: Arc::clone(&answers),
                out: Vec::new(),
            })
        },
        |_| Ok(RegionsOnlyCover::new()),
    );
    assert!(is_neutral(&harness.next()), "start-up is neutral");
    let mut camera = Camera::new(loop_size());
    for n in 0..steps {
        let millis = START + n as u64 * sequences::FRAME_MS;
        camera.deliver(&mut harness, u32::try_from(n).unwrap(), millis);
        let policy = harness.next().policy;
        let expected = match millis {
            _ if millis < refused => PolicyOutput::Covered,
            _ if millis <= refused + sequences::GRACE_MS => PolicyOutput::Neutral,
            _ => PolicyOutput::Covered,
        };
        assert_eq!(policy, expected, "step {n} at {millis} ms");
    }
}

#[test]
fn device_change_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::device_change, s, m);
        assert!(outcome.reaches(PolicyOutput::Neutral), "{s:?}, {m:?}");
        assert!(
            outcome.reaches(PolicyOutput::FaceNotFound(s)),
            "{s:?}, {m:?}"
        );
        assert!(!outcome.reaches(PolicyOutput::Holding), "{s:?}, {m:?}");
    });
}

#[test]
fn inference_errors_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::inference_errors, s, m);
        assert!(outcome.reaches(PolicyOutput::Neutral), "{s:?}, {m:?}");
        assert!(outcome.reaches(PolicyOutput::Holding), "{s:?}, {m:?}");
        assert!(
            outcome.reaches(PolicyOutput::FaceNotFound(s)),
            "{s:?}, {m:?}"
        );
    });
}

#[test]
fn time_stalls_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::time_stalls, s, m);
        assert!(outcome.reaches(PolicyOutput::Neutral), "{s:?}, {m:?}");
        assert_eq!(face_not_found(&outcome), [PolicyOutput::FaceNotFound(s)]);
    });
}

#[test]
fn a_neighbour_over_a_lost_face_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let past = |s, m| scenarios::a_neighbour_over_a_lost_face(s, m, Arrival::PastTheGrace);
        let outcome = run_passing(&past, s, m);
        assert_eq!(outcome.uncounted, [], "{s:?}, {m:?}");
        let excused_from = outcome.excuses_used[&2];
        let after_excuse = outcome.outputs.iter().filter(|(at, _)| *at >= excused_from);
        assert!(!outcome.residuals.is_empty(), "{s:?}, {m:?}");
        assert!(outcome.residuals.len() <= after_excuse.count());
        assert!(
            outcome
                .residuals
                .iter()
                .all(|&(who, at)| who == 2 && at >= excused_from)
        );

        let within = |s, m| scenarios::a_neighbour_over_a_lost_face(s, m, Arrival::WithinTheGrace);
        let outcome = passes(&within, s, m);
        assert!(outcome.excuses_used.is_empty(), "{s:?}, {m:?}");
        assert!(outcome.reaches(PolicyOutput::Holding), "{s:?}, {m:?}");
    });
}

#[test]
fn profile_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::profile, s, m);
        assert!(outcome.reaches(PolicyOutput::Holding), "{s:?}, {m:?}");
        assert_eq!(face_not_found(&outcome), [PolicyOutput::FaceNotFound(s)]);
        let last = outcome.outputs.last().map(|(_, state)| *state);
        assert_eq!(last, Some(PolicyOutput::Covered), "{s:?}, {m:?}");
    });
}

#[test]
fn low_light_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::low_light, s, m);
        assert!(only_covered_or_holding(&outcome), "{s:?}, {m:?}");
        assert!(outcome.reaches(PolicyOutput::Holding), "{s:?}, {m:?}");
    });
}

#[test]
fn fast_motion_through_the_loop() {
    under_each_setting_and_margin(|s, m| {
        let outcome = passes(&scenarios::fast_motion, s, m);
        assert!(only_covered_or_holding(&outcome), "{s:?}, {m:?}");
    });
}

/// The suite is not vacuous through the loop: a cover one frame behind the
/// face is rejected.
///
/// With the detector answering one step late, frame k is covered where the
/// face was on frame k - 1, 24 px back. The lagged box is detected, so its
/// cover reaches 10 px beyond the box under the widest margin while the
/// true box lies 24 px further; the ledger rejects the first lagged frame:
/// "fast_motion, step 1: at 10033 ms under StrongBlur and VeryGenerous:
/// face 1 (Detected) is bare at PixelRect { x: 28, y: 57, width: 20,
/// height: 20 } under Covered". Older tracks are held at their last box,
/// with no motion model; were the tracker to extrapolate velocity, a held
/// track could land on the true box and this test would stop rejecting.
#[test]
fn the_ledger_rejects_a_loop_that_covers_with_last_frames_boxes() {
    for m in MARGINS {
        let sequence = scenarios::fast_motion(FaceLostSetting::StrongBlur, m);
        let (outcome, _) = through_the_loop(&sequence, 1);
        let why = outcome.rejection.expect("a lagged cover was accepted");
        assert!(why.contains("is bare"), "{why}");
        assert!(!why.contains("step 0:"), "{why}");
    }
}
