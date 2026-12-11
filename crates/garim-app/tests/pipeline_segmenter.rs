// SPDX-License-Identifier: GPL-3.0-or-later
//! The segmenter factory with the real ONNX Runtime: it builds and runs the
//! bundled background model, and each way the model file can be wrong, or
//! absent, is `Segment`/`Fatal`. Only the returned errors are asserted
//! here; the log lines are asserted through the program's standard error in
//! `first_actions.rs`.
//!
//! Needs the ONNX Runtime library at `GARIM_ONNXRUNTIME_TEST_LIBRARY`.

#![expect(
    clippy::unwrap_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

use std::path::{Path, PathBuf};

use garim_app::install::{SEGMENTER_SHA256, YUNET_SHA256};
use garim_app::pipeline::{Segment, SegmenterSource, segmenter_factory_or_none};
use garim_core::{Recovery, Stage, StageError};
use garim_vision::{SEGMENT_INPUT_LEN, SEGMENT_LEN};
use sha2::{Digest, Sha256};

const SEGMENT_FATAL: StageError = StageError {
    stage: Stage::Segment,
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
    repository_file("models/selfie_segmenter_landscape/selfie_segmenter_landscape.onnx")
}

fn source(model: PathBuf, model_sha256: [u8; 32]) -> SegmenterSource {
    SegmenterSource {
        runtime_library: library_path(),
        model,
        model_sha256,
    }
}

/// One build through the factory; the segmenter itself is dropped.
fn built(source: SegmenterSource) -> Result<(), StageError> {
    segmenter_factory_or_none(Some(source))().map(drop)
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

/// The real model on a grey input: the run succeeds and every value is a
/// probability (what it says of the grey picture is not asserted).
#[test]
fn the_bundled_model_builds_and_runs() {
    let mut make = segmenter_factory_or_none(Some(source(bundled_model(), SEGMENTER_SHA256)));
    let mut segmenter = make().unwrap();
    let input = vec![0.5f32; SEGMENT_INPUT_LEN];
    let mut out = vec![f32::NAN; SEGMENT_LEN];
    assert_eq!(Segment::segment(&mut segmenter, &input, &mut out), Ok(()));
    assert!(
        out.iter().all(|p| p.is_finite() && (0.0..=1.0).contains(p)),
        "a value out of range"
    );
}

/// The bytes are the real model, which ONNX Runtime would accept; only the
/// hash check can refuse them.
#[test]
fn a_model_with_another_digest_is_refused() {
    let mut other = SEGMENTER_SHA256;
    other[0] ^= 1;
    assert_eq!(built(source(bundled_model(), other)), Err(SEGMENT_FATAL));
}

#[test]
fn a_missing_model_file_is_fatal() {
    let test = "a_missing_model_file_is_fatal";
    let dir = std::env::temp_dir().join(format!("garim-{}-{test}", std::process::id()));
    let missing = dir.join("selfie_segmenter_landscape.onnx");
    assert_eq!(built(source(missing, SEGMENTER_SHA256)), Err(SEGMENT_FATAL));
}

#[test]
fn no_source_is_fatal_on_every_call() {
    let mut make = segmenter_factory_or_none(None);
    for _ in 0..2 {
        assert_eq!(make().map(drop), Err(SEGMENT_FATAL));
    }
}

/// The hash step passes (the expected digest is the bytes' own), so the
/// loader is what refuses them.
#[test]
fn a_file_that_is_not_a_model_but_has_the_expected_digest_is_refused_by_the_loader() {
    let bytes = b"not an onnx model".repeat(16);
    let junk = TempFile::new(
        "a_file_that_is_not_a_model_but_has_the_expected_digest_is_refused_by_the_loader",
        &bytes,
    );
    let digest = <[u8; 32]>::from(Sha256::digest(&bytes));
    assert_eq!(built(source(junk.0.clone(), digest)), Err(SEGMENT_FATAL));
}

/// YuNet's model passes its own hash and loads as a session; its input and
/// output are not the segmenter's.
#[test]
fn another_model_with_its_own_digest_is_refused() {
    let yunet = repository_file("models/yunet/face_detection_yunet_2023mar.onnx");
    assert_eq!(built(source(yunet, YUNET_SHA256)), Err(SEGMENT_FATAL));
}
