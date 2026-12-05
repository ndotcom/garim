// SPDX-License-Identifier: GPL-3.0-or-later
//! The landmark factory with the real ONNX Runtime: it builds the bundled
//! model, and each way the model file can be wrong is `Pose`/`Fatal`. Only
//! the returned errors are asserted here; the log lines are asserted
//! through the program's standard error in `first_actions.rs`.
//!
//! Needs the ONNX Runtime library at `GARIM_ONNXRUNTIME_TEST_LIBRARY`; the
//! failure that never loads it lives in `pipeline_yunet_failures.rs`,
//! since the runtime, once loaded, is kept for the process.

#![expect(
    clippy::unwrap_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

use std::path::{Path, PathBuf};

use garim_app::install::{LANDMARKS_SHA256, YUNET_SHA256};
use garim_app::pipeline::{LandmarkSource, landmark_factory};
use garim_core::{Recovery, Stage, StageError};
use sha2::{Digest, Sha256};

const POSE_FATAL: StageError = StageError {
    stage: Stage::Pose,
    recovery: Recovery::Fatal,
};

/// The absolute path of the ONNX Runtime library. Panics when the variable
/// is unset, so a test that needs the model never passes on nothing.
fn library_path() -> PathBuf {
    match std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY") {
        Some(path) => PathBuf::from(path),
        None => panic!(
            "GARIM_ONNXRUNTIME_TEST_LIBRARY is not set: run `python3 scripts/fetch_onnxruntime.py` \
             and set the variable to the absolute library path it prints"
        ),
    }
}

fn repository_file(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn bundled_model() -> PathBuf {
    repository_file("models/face_landmarks_detector/face_landmarks_detector.onnx")
}

fn source(model: PathBuf, model_sha256: [u8; 32]) -> LandmarkSource {
    LandmarkSource {
        runtime_library: library_path(),
        model,
        model_sha256,
    }
}

/// One build through the factory; the landmarker itself is dropped.
fn built(source: LandmarkSource) -> Result<(), StageError> {
    landmark_factory(source)().map(drop)
}

/// A file of the test's own name in the system's temp directory, deleted
/// on drop.
struct TempFile(PathBuf);

impl TempFile {
    fn new(test: &str, bytes: &[u8]) -> TempFile {
        let name = format!("garim-{}-{test}.onnx", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, bytes).unwrap();
        TempFile(path)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn the_landmark_factory_builds_the_bundled_model() {
    assert_eq!(built(source(bundled_model(), LANDMARKS_SHA256)), Ok(()));
}

/// The bytes are the real model, which ONNX Runtime would accept; only the
/// hash check can refuse them.
#[test]
fn the_unchanged_model_with_another_expected_digest_is_refused() {
    let mut other = LANDMARKS_SHA256;
    other[0] ^= 1;
    assert_eq!(built(source(bundled_model(), other)), Err(POSE_FATAL));
}

#[test]
fn a_missing_landmark_model_is_fatal_for_pose() {
    let missing = bundled_model().with_file_name("no_such_landmark_model.onnx");
    assert_eq!(built(source(missing, LANDMARKS_SHA256)), Err(POSE_FATAL));
}

/// The hash step passes (the expected digest is the bytes' own), so the
/// loader is what refuses: arbitrary bytes fail as a session, and YuNet's
/// model, which is a model of another shape, as an unexpected model.
#[test]
fn a_file_that_is_not_the_model_but_has_the_expected_digest_is_refused_by_the_loader() {
    let bytes = b"not an onnx model".repeat(16);
    let junk = TempFile::new(
        "a_file_that_is_not_the_model_but_has_the_expected_digest_is_refused_by_the_loader",
        &bytes,
    );
    let digest = <[u8; 32]>::from(Sha256::digest(&bytes));
    assert_eq!(built(source(junk.0.clone(), digest)), Err(POSE_FATAL));
    let yunet = repository_file("models/yunet/face_detection_yunet_2023mar.onnx");
    assert_eq!(built(source(yunet, YUNET_SHA256)), Err(POSE_FATAL));
}
