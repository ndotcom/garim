// SPDX-License-Identifier: GPL-3.0-or-later
//! The landmark factory with the real ONNX Runtime: it builds the bundled
//! model, and each way the model file can be wrong is `Pose`/`Fatal`. Only
//! the returned errors are asserted here; the log lines are asserted
//! through the program's standard error in `first_actions.rs`. And the
//! real landmarker in the loop, under the health-mask style's hold.
//!
//! Needs the ONNX Runtime library at `GARIM_ONNXRUNTIME_TEST_LIBRARY`; the
//! failure that never loads it lives in `pipeline_yunet_failures.rs`,
//! since the runtime, once loaded, is kept for the process.
//!
//! A build reads and hashes the 4.9 MB model; in a debug build that takes
//! a few hundred milliseconds on a slow machine. The loop tests run under
//! the harness's paced limits (no frame is sent by the output limit within
//! a test, as in `pipeline_yunet.rs`), observe the build through a counting
//! wrapper before the frames whose output they assert, and assert nothing
//! about the frame that builds beyond what any frame may be.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "pipeline/support.rs"]
#[expect(dead_code, reason = "this binary uses only part of the harness")]
mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use garim_app::install::{LANDMARKS_SHA256, YUNET_SHA256};
use garim_app::pipeline::{
    InferenceState, LandmarkSource, Landmarks, landmark_factory, landmark_factory_or_none,
};
use garim_core::{
    FaceLostSetting, Frame, MESH_POINTS, MeshPoint, PolicyOutput, Recovery, Stage, StageError,
};
use garim_vcam::fake::Sent;
use garim_vision::{LandmarkCrop, Landmarker};
use sha2::{Digest, Sha256};
use support::*;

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

#[test]
fn without_a_landmark_model_every_build_is_fatal_for_pose() {
    let mut make = landmark_factory_or_none(None);
    for _ in 0..2 {
        assert_eq!(make().map(drop), Err(POSE_FATAL));
    }
}

/// The real landmarker, counting its runs.
struct Counted {
    inner: Landmarker,
    runs: Arc<AtomicU64>,
}

impl Landmarks for Counted {
    fn landmarks(
        &mut self,
        frame: &Frame<'_>,
        crop: LandmarkCrop,
        out: &mut [MeshPoint; MESH_POINTS],
    ) -> Result<f32, StageError> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        self.inner.landmarks(frame, crop, out)
    }

    fn frame_done(&mut self) {
        self.inner.frame_done();
    }
}

/// What the counting wrapper saw: builds started and runs.
#[derive(Clone, Default)]
struct Counts {
    builds: Arc<AtomicU64>,
    runs: Arc<AtomicU64>,
}

impl Counts {
    fn builds(&self) -> u64 {
        self.builds.load(Ordering::SeqCst)
    }

    fn runs(&self) -> u64 {
        self.runs.load(Ordering::SeqCst)
    }
}

/// The real factory for `source`, counting its builds and the runs of
/// what it builds in `counts`.
fn counted(
    source: LandmarkSource,
    counts: &Counts,
) -> impl FnMut() -> Result<Counted, StageError> + Send + 'static {
    let counts = counts.clone();
    let mut make = landmark_factory(source);
    move || {
        counts.builds.fetch_add(1, Ordering::SeqCst);
        Ok(Counted {
            inner: make()?,
            runs: Arc::clone(&counts.runs),
        })
    }
}

/// Face A covered in frame `n` of `sent`: by the policy, no bare pixel.
fn covered(sent: &Sent, n: u32) -> bool {
    sent.policy == PolicyOutput::Covered
        && frame_number(&sent.bytes) == Some(n)
        && bare_pixels(sent, n, face_a()) == 0
}

#[test]
fn the_real_landmarker_runs_in_the_loop_under_the_switch() {
    // The scripted detector reports face A on every frame; its track is
    // confirmed on frame 4, the first with a landmark target.
    let counts = Counts::default();
    let make = counted(source(bundled_model(), LANDMARKS_SHA256), &counts);
    let mut harness = Setup {
        settings: mask_hold_settings(),
        ..Setup::default()
    }
    .start_with_landmarker(make);
    harness.next();
    // Frame 1 builds the landmarker; it is asserted only through the count.
    harness.send(1, 100);
    assert_eq!(counts.builds(), 1);
    for n in 2..=8 {
        let sent = harness.send(n, 100 * u64::from(n));
        if n >= 4 {
            assert!(covered(&sent, n), "frame {n}: {sent:?}");
        }
    }
    assert_eq!(counts.runs(), 5, "one run on each of frames 4 to 8");
    assert_eq!(counts.builds(), 1);
}

/// A copy of the bundled model with one bit flipped, named after the test,
/// in the system's temp directory; deleted on drop.
fn changed_model(test: &str) -> TempFile {
    let mut bytes = std::fs::read(bundled_model()).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x01;
    TempFile::new(test, &bytes)
}

#[test]
fn a_changed_landmark_model_ends_in_the_decided_output_under_the_style_only() {
    let model =
        changed_model("a_changed_landmark_model_ends_in_the_decided_output_under_the_style_only");
    let counts = Counts::default();
    let make = counted(source(model.0.clone(), LANDMARKS_SHA256), &counts);
    let mut harness = Setup {
        settings: mask_hold_settings(),
        ..Setup::default()
    }
    .start_with_landmarker(make);
    harness.next();
    // Under the style the build fails on frame 1, which is neutral (a
    // neutral frame is all the output limit could send too); the
    // landmarker is unavailable from then on, and face A is blurred.
    let sent = harness.send(1, 100);
    assert!(is_neutral(&sent), "frame 1: {sent:?}");
    for n in 2..=5 {
        let sent = harness.send(n, 100 * u64::from(n));
        assert!(covered(&sent, n), "frame {n}: {sent:?}");
    }
    assert_eq!(counts.builds(), 1);
    let status = harness.wait_status(|status| status.sent == 6);
    assert_eq!(status.inference, InferenceState::Running);
    // Under the other styles the loop covers as without landmarks, after
    // the failed build was observed above.
    let mut whole_face = mask_hold_settings();
    whole_face.render.style = garim_core::CoverStyle::WholeFace;
    for (n, settings) in [(6, whole_face), (7, settings(FaceLostSetting::StrongBlur))] {
        harness.pipeline().set_settings(settings);
        let sent = harness.send(n, 100 * u64::from(n));
        assert!(covered(&sent, n), "frame {n}: {sent:?}");
    }
    assert_eq!(counts.builds(), 1);
}
