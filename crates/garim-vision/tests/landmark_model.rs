// SPDX-License-Identifier: GPL-3.0-or-later
//! The landmark model against the bundled file and the ONNX Runtime library
//! CI fetches (`GARIM_ONNXRUNTIME_TEST_LIBRARY`), on synthetic frames only.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

#[expect(
    dead_code,
    reason = "this binary uses only the library path, the frame helpers and YuNet's bytes"
)]
mod common;

use std::path::Path;

use common::{frame_at, library_path, model_bytes, uniform};
use garim_core::{MESH_POINTS, MeshPoint, Recovery, Stage, StageError};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{LandmarkCrop, Landmarker, LandmarkerLoadError};
use ort::value::TensorElementType;

const HD: (u32, u32) = (1280, 720);

fn landmark_model_bytes() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../models/face_landmarks_detector/face_landmarks_detector.onnx");
    std::fs::read(path).unwrap()
}

fn load(model: &[u8]) -> Result<Landmarker, LandmarkerLoadError> {
    Landmarker::new(onnx_runtime(&library_path()).unwrap(), model)
}

fn landmarker() -> Landmarker {
    load(&landmark_model_bytes()).unwrap()
}

fn centre_crop() -> LandmarkCrop {
    LandmarkCrop::new([640.0, 360.0], [400.0, 400.0], 0.0).unwrap()
}

fn points() -> [MeshPoint; MESH_POINTS] {
    [MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    }; MESH_POINTS]
}

fn pose_error(recovery: Recovery) -> StageError {
    StageError {
        stage: Stage::Pose,
        recovery,
    }
}

/// Name, whether `f32`, and shape of each declared input or output.
fn declared(outlets: &[ort::value::Outlet]) -> Vec<(String, bool, Vec<i64>)> {
    outlets
        .iter()
        .map(|o| {
            let dtype = o.dtype();
            let shape = dtype.tensor_shape().map(|s| s.to_vec()).unwrap_or_default();
            let is_f32 = dtype.tensor_type() == Some(TensorElementType::Float32);
            (o.name().to_owned(), is_f32, shape)
        })
        .collect()
}

#[test]
fn bundled_landmark_model_loads_with_the_expected_io_and_output() {
    let runtime = onnx_runtime(&library_path()).unwrap();
    let session = ort::session::Session::builder(runtime.environment())
        .unwrap()
        .commit_from_memory(&landmark_model_bytes())
        .unwrap();
    let batch = |shape: &[i64]| matches!(shape.first(), Some(-1 | 1));
    let inputs = declared(session.inputs());
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].0 == "input_12" && inputs[0].1 && batch(&inputs[0].2));
    assert_eq!(inputs[0].2[1..], [256, 256, 3]);
    let outputs = declared(session.outputs());
    let names: Vec<_> = outputs.iter().map(|o| o.0.as_str()).collect();
    assert_eq!(names, ["Identity", "Identity_1", "Identity_2"]);
    assert!(outputs.iter().all(|o| o.1 && batch(&o.2)));
    assert_eq!(outputs[0].2[1..], [1, 1, 1434]);
    assert_eq!(outputs[1].2[1..], [1, 1, 1]);

    // A black frame makes an all-zeros input; the model card gives the
    // logit ONNX Runtime 1.31.0 computes for it.
    let black = uniform(0, HD);
    let logit = landmarker()
        .landmarks(&frame_at(&black, 0), centre_crop(), &mut points())
        .unwrap();
    assert!((logit - -14.113).abs() <= 1e-3, "{logit}");
}

/// S1b's half of the pair: a frame with no face is an outcome, not an
/// error. The presence logit says nothing was found and the caller's gate
/// decides (the cover policy is not changed by the landmarks).
#[test]
fn landmarks_follow_cover_policy_when_model_returns_nothing() {
    let mut landmarker = landmarker();
    for value in [128, 0, 255] {
        let grey = uniform(value, HD);
        let logit = landmarker
            .landmarks(&frame_at(&grey, 0), centre_crop(), &mut points())
            .unwrap();
        // Below a presence of 0.01.
        assert!(logit < -4.6, "grey {value}: {logit}");
    }
}

/// The run-error half: a terminated run is a `Retry` pose error, never a
/// value, and the next call works. The neutral frame itself is the
/// inference loop's (S1d).
#[test]
fn landmarks_send_neutral_frame_when_model_errors_or_times_out() {
    let mut landmarker = landmarker();
    let grey = uniform(128, HD);
    landmarker.terminate_next_run().unwrap();
    assert_eq!(
        landmarker.landmarks(&frame_at(&grey, 0), centre_crop(), &mut points()),
        Err(pose_error(Recovery::Retry))
    );
    landmarker.frame_done();
    assert!(
        landmarker
            .landmarks(&frame_at(&grey, 33), centre_crop(), &mut points())
            .is_ok()
    );
}

#[test]
fn landmarks_stay_broken_with_restart_after_failed_reset() {
    let mut landmarker = landmarker();
    let grey = uniform(128, HD);
    // The reset alone, without a failed run, is never attempted.
    landmarker.fail_next_reset();
    assert!(
        landmarker
            .landmarks(&frame_at(&grey, 0), centre_crop(), &mut points())
            .is_ok()
    );
    landmarker.terminate_next_run().unwrap();
    for millis in [33, 66, 99] {
        assert_eq!(
            landmarker.landmarks(&frame_at(&grey, millis), centre_crop(), &mut points()),
            Err(pose_error(Recovery::Restart)),
            "at {millis} ms"
        );
    }
}

#[test]
fn model_with_other_io_is_refused_at_load() {
    assert!(matches!(
        load(&model_bytes()),
        Err(LandmarkerLoadError::UnexpectedModel)
    ));
}

#[test]
fn corrupt_model_is_refused_at_load() {
    let bytes = b"this is text, not an ONNX model\n";
    assert!(matches!(load(bytes), Err(LandmarkerLoadError::Session(_))));
}

#[test]
fn truncated_model_is_refused_at_load() {
    let bytes = landmark_model_bytes();
    assert!(matches!(
        load(&bytes[..bytes.len() / 2]),
        Err(LandmarkerLoadError::Session(_))
    ));
}

#[test]
fn empty_model_is_refused_at_load() {
    assert!(matches!(load(&[]), Err(LandmarkerLoadError::Session(_))));
}
