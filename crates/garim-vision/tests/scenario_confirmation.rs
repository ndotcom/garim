// SPDX-License-Identifier: GPL-3.0-or-later
//! The confirmation markers of `garim-core`'s sequence scenarios ("the
//! tracker reports this track confirmed from step k") are what the product
//! tracker reports for the same detections.
//!
//! The policy-level suite feeds the policy scripted tracks; `garim-app`'s
//! loop suite feeds the same scenarios through the real [`FaceTracker`] and
//! judges them by the same ledger, which requires a face lost past the grace
//! period covered only if its track was confirmed. That ledger is right in
//! the loop only if each marker states what the real tracker does, which
//! this test checks: every scenario's detected boxes go through a
//! `FaceTracker` as the inference thread feeds it, and each detected track's
//! flag is compared with the scripted one.
//!
//! The comparison follows one scripted track while the tracker follows it
//! under one id. Where the tracker splits or restarts a track the script
//! continues (a refused crowd, a time step back, a tracker error, a box that
//! jumps below the tracker's overlap threshold), the scripted track has
//! diverged and is not compared again: its later flags would compare two
//! different runs.

#![expect(
    clippy::unwrap_used,
    reason = "test helpers; a failed setup fails the test"
)]

#[path = "../../garim-core/tests/sequences/mod.rs"]
#[expect(
    dead_code,
    unused_imports,
    reason = "the policy-level suite's runner, ledger and wrong policies are not used here"
)]
mod sequences;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use garim_core::{
    CaptureGeneration, CaptureTime, CoverMargin, CoverPolicy, FaceLandmarks, FaceLostSetting,
    FaceTrack, FrameBuffer, LandmarkPoint, Observation, PixelFormat, PixelRect, Stage,
};
use garim_vision::{Detection, FaceTracker};
use sequences::scenarios;
use sequences::{FrameStep, Sequence, Step};

/// A detection at `rect` with every landmark at its centre, as the loop
/// suite's scenario detector reports it.
fn detection(rect: PixelRect) -> Detection {
    let centre = LandmarkPoint {
        x: rect.x + rect.width as i32 / 2,
        y: rect.y + rect.height as i32 / 2,
    };
    let landmarks = FaceLandmarks {
        right_eye: centre,
        left_eye: centre,
        nose_tip: centre,
        mouth_right: centre,
        mouth_left: centre,
    };
    Detection::new(rect, 0.9, landmarks).unwrap()
}

/// More detections than the tracker takes, so it answers with its own
/// error and drops every track, as it does on a real tracker error.
fn too_many() -> Vec<Detection> {
    let one = PixelRect {
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    };
    vec![detection(one); CoverPolicy::MAX_FACES + 1]
}

/// The one detected track among `tracks` at `rect`.
fn detected_at(tracks: &[FaceTrack], rect: PixelRect, whose: &str, at: &str) -> FaceTrack {
    let mut found = tracks
        .iter()
        .filter(|t| t.rect() == rect && matches!(t.observation(), Observation::Detected(_)));
    let track = *found
        .next()
        .unwrap_or_else(|| panic!("{at}: no {whose} detected track at {rect:?}"));
    assert!(
        found.next().is_none(),
        "{at}: two {whose} tracks at {rect:?}"
    );
    track
}

/// What one sequence's comparison found.
#[derive(Default)]
struct Comparison {
    /// Detected tracks' flags compared, by value.
    compared: BTreeMap<bool, usize>,
    /// Predicted tracks' flags compared.
    predicted: usize,
    /// Scripted tracks no longer compared, with the step where they diverged.
    diverged: BTreeMap<u32, usize>,
    /// Scripted track id to the tracker's id for the same face.
    mapped: BTreeMap<u32, u32>,
}

/// The scripted tracks the tracker splits or restarts, by scenario name and
/// scripted track id, as the run that wrote this list found them. Two
/// scenarios share the name `a_neighbour_over_a_lost_face`; the one here is
/// its `WithinTheGrace` variant (diverging at step 33, where A walks over
/// B's held region); the `PastTheGrace` variant does not diverge. The two
/// are told apart only by their count: one entry under that name.
const EXPECTED_DIVERGENCES: [(&str, u32); 6] = [
    ("drifting_while_held", 1),
    ("crowd_above_the_limit", 1),
    ("crowd_as_track_error", 1),
    ("time_stalls", 1),
    ("track_error_stepping_back", 1),
    ("a_neighbour_over_a_lost_face", 1),
];

/// The detections the inference thread would hand the tracker for `frame`,
/// or `None` when it would not call the tracker (another stage's error).
fn tracker_input(frame: &FrameStep) -> Option<Vec<Detection>> {
    match frame.error {
        None => Some(
            frame
                .faces
                .iter()
                .filter_map(|f| f.detected)
                .map(detection)
                .collect(),
        ),
        Some(error) if error.stage == Stage::Track => Some(too_many()),
        Some(_) => None,
    }
}

/// Compares each detected face's scripted flag with the tracker's for the
/// same box, and records which tracker id follows which scripted id.
fn compare_detected(
    frame: &FrameStep,
    reported: &[FaceTrack],
    index: usize,
    at: &str,
    out: &mut Comparison,
) {
    for rect in frame.faces.iter().filter_map(|f| f.detected) {
        let scripted = detected_at(&frame.tracks, rect, "scripted", at);
        let real = detected_at(reported, rect, "tracker's", at);
        let (scripted_id, real_id) = (scripted.id().0, real.id().0);
        if out.diverged.contains_key(&scripted_id) {
            continue;
        }
        if *out.mapped.entry(scripted_id).or_insert(real_id) != real_id {
            out.diverged.insert(scripted_id, index);
            continue;
        }
        assert_eq!(
            scripted.confirmed(),
            real.confirmed(),
            "{at}: scripted track {scripted_id} and the tracker's track {real_id} disagree"
        );
        *out.compared.entry(scripted.confirmed()).or_default() += 1;
    }
}

/// Compares each scripted prediction's flag with the tracker's track under
/// the mapped id, while the tracker still reports that id. Matched by id,
/// not by box: a prediction's box is the tracker's own estimate.
fn compare_predicted(frame: &FrameStep, reported: &[FaceTrack], at: &str, out: &mut Comparison) {
    let predictions = frame
        .tracks
        .iter()
        .filter(|t| matches!(t.observation(), Observation::Predicted { .. }));
    for scripted in predictions {
        let scripted_id = scripted.id().0;
        if out.diverged.contains_key(&scripted_id) {
            continue;
        }
        let Some(&real_id) = out.mapped.get(&scripted_id) else {
            continue;
        };
        let Some(real) = reported.iter().find(|t| t.id().0 == real_id) else {
            continue;
        };
        assert_eq!(
            scripted.confirmed(),
            real.confirmed(),
            "{at}: scripted prediction {scripted_id} and the tracker's track {real_id} disagree"
        );
        out.predicted += 1;
    }
}

/// Feeds `sequence`'s detected boxes through a fresh tracker and compares
/// each scripted track's flag with the tracker's. Steps the inference thread
/// would not hand the tracker (another stage's error, a capture error or
/// silence) skip it.
fn compare(sequence: &Sequence) -> Comparison {
    let mut tracker = FaceTracker::new();
    let mut picture = FrameBuffer::new(PixelFormat::Bgra8, sequence.size).unwrap();
    let mut generation = CaptureGeneration::next();
    let mut number = 0;
    let mut out = Comparison::default();
    for (index, step) in sequence.steps.iter().enumerate() {
        let frame = match step {
            Step::NewGeneration(size) => {
                picture = FrameBuffer::new(PixelFormat::Bgra8, *size).unwrap();
                generation = CaptureGeneration::next();
                out.mapped.clear();
                continue;
            }
            Step::CaptureError | Step::CaptureSilence => continue,
            Step::Frame(frame) => frame,
        };
        let Some(detections) = tracker_input(frame) else {
            continue;
        };
        number += 1;
        let time = CaptureTime::from_duration(Duration::from_millis(frame.at_ms));
        let stamp = picture.frame(generation, number, time).stamp();
        let Ok(reported) = tracker.update(stamp, &detections) else {
            continue;
        };
        let at = format!("{}, step {index}", sequence.name);
        compare_detected(frame, reported, index, &at, &mut out);
        compare_predicted(frame, reported, &at, &mut out);
    }
    out
}

#[test]
fn the_scenarios_confirmation_matches_the_tracker() {
    let mut values = BTreeSet::new();
    let mut predicted = 0;
    let mut diverged: Vec<(&str, u32)> = Vec::new();
    for sequence in scenarios::all(FaceLostSetting::StrongBlur, CoverMargin::Generous) {
        let comparison = compare(&sequence);
        assert!(
            comparison.compared.values().sum::<usize>() > 0,
            "{}: no flag was compared (diverged: {:?})",
            sequence.name,
            comparison.diverged
        );
        values.extend(comparison.compared.into_keys());
        predicted += comparison.predicted;
        diverged.extend(
            comparison
                .diverged
                .into_keys()
                .map(|id| (sequence.name, id)),
        );
    }
    assert_eq!(
        values,
        BTreeSet::from([false, true]),
        "the scenarios compared only these flags"
    );
    assert!(predicted > 0, "no prediction's flag was compared");
    for found in &diverged {
        assert!(
            EXPECTED_DIVERGENCES.contains(found),
            "{found:?} diverges from the tracker and is not on the expected list"
        );
    }
    for expected in &EXPECTED_DIVERGENCES {
        assert!(
            diverged.contains(expected),
            "{expected:?} is on the expected list and no longer diverges"
        );
    }
    assert_eq!(
        diverged.len(),
        EXPECTED_DIVERGENCES.len(),
        "a scripted track diverges in more scenarios than listed: {diverged:?}"
    );
}
