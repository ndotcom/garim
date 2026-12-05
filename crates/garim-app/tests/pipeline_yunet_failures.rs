// SPDX-License-Identifier: GPL-3.0-or-later
//! The real detector's factory when ONNX Runtime cannot be loaded: every
//! frame is neutral, the failure is `Fatal`, and the factory is not called
//! again; and the landmark factory's failure in the same case. Kept apart
//! from `pipeline_yunet.rs` because these tests need the runtime never to
//! have loaded in their process; they need no library.
//! They run at a size the detector accepts, so a runtime loaded by mistake
//! would show as `FaceNotFound`, not as a size refusal.
//! With the two telemetry switches unset, every test here fails at the
//! switch check instead of at the path its name describes;
//! `.cargo/config.toml` and CI set them.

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
    DetectorSource, InferenceState, LandmarkSource, landmark_factory, yunet_factory,
};
use garim_core::{FaceLostSetting, FrameSize, Recovery, Stage, StageError};
use garim_vision::{DetectionRule, YunetDetector};
use support::*;

const DETECT_FATAL: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Fatal,
};

fn with_library(runtime_library: PathBuf) -> DetectorSource {
    DetectorSource {
        runtime_library,
        model: crate_file("../../models/yunet/face_detection_yunet_2023mar.onnx"),
        model_sha256: YUNET_SHA256,
        rule: DetectionRule::default(),
    }
}

fn crate_file(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

/// `yunet_factory(source)`, counting its calls in `builds`.
fn counted(
    source: DetectorSource,
    builds: &Arc<AtomicU64>,
) -> impl FnMut() -> Result<YunetDetector, StageError> + Send + 'static {
    let builds = Arc::clone(builds);
    let mut make = yunet_factory(source);
    move || {
        builds.fetch_add(1, Ordering::SeqCst);
        make()
    }
}

/// Under "show as is", so a loop that let frames through would send the
/// camera picture: every frame neutral, the failure reported as `Fatal`,
/// the factory called once.
fn assert_neutral_and_built_once(source: DetectorSource) {
    let builds = Arc::new(AtomicU64::new(0));
    let size = FrameSize::new(640, 360).unwrap();
    let mut harness = Setup {
        settings: settings(FaceLostSetting::ShowAsIs),
        size,
        capture_size: size,
        ring: 8,
        ..Setup::default()
    }
    .start_with_detector(counted(source, &builds));
    assert!(is_neutral(&harness.next()), "start-up");
    for n in 1..=3 {
        let sent = harness.send(n, 600 * u64::from(n));
        assert!(is_neutral(&sent), "frame {n}: {sent:?}");
    }
    let status = harness.wait_status(|status| status.sent == 4);
    assert_eq!(status.inference, InferenceState::Failed(DETECT_FATAL));
    assert_eq!(builds.load(Ordering::SeqCst), 1);
}

#[test]
fn onnx_runtime_missing_ends_in_neutral() {
    assert_neutral_and_built_once(with_library(crate_file("no-such-onnxruntime-library")));
}

#[test]
fn a_relative_runtime_path_ends_in_neutral() {
    assert_neutral_and_built_once(with_library(PathBuf::from("libonnxruntime.dylib")));
}

#[test]
fn a_file_that_is_not_a_library_ends_in_neutral() {
    assert_neutral_and_built_once(with_library(crate_file("Cargo.toml")));
}

/// The landmark factory shares the detector's runtime load and gives its
/// own stage when that fails.
#[test]
fn a_missing_runtime_is_fatal_for_pose() {
    let source = LandmarkSource {
        runtime_library: crate_file("no-such-onnxruntime-library"),
        model: crate_file("../../models/face_landmarks_detector/face_landmarks_detector.onnx"),
        model_sha256: LANDMARKS_SHA256,
    };
    let built = landmark_factory(source)().map(drop);
    let expected = StageError {
        stage: Stage::Pose,
        recovery: Recovery::Fatal,
    };
    assert_eq!(built, Err(expected));
}
