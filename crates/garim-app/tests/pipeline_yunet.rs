// SPDX-License-Identifier: GPL-3.0-or-later
//! The real YuNet detector in the loop: it runs on every frame of a scene
//! without a face, which then follows the face-lost setting, and each way
//! it fails ends in the neutral frame with no second build.
//!
//! Needs the ONNX Runtime library at `GARIM_ONNXRUNTIME_TEST_LIBRARY`; the
//! failures that never load it live in `pipeline_yunet_failures.rs`, since
//! the runtime, once loaded, is kept for the process.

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

use garim_app::pipeline::{DetectorSource, InferenceState, yunet_factory};
use garim_core::{
    FaceLostSetting, FrameSize, PolicyOutput, Recovery, Stage, StageError, WholeFrameFill,
};
use garim_vision::{DetectionRule, YunetDetector};
use support::*;

const DETECT_FATAL: StageError = StageError {
    stage: Stage::Detect,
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

fn source(model: PathBuf) -> DetectorSource {
    DetectorSource {
        runtime_library: library_path(),
        model,
        rule: DetectionRule::default(),
    }
}

fn bundled_model() -> PathBuf {
    repository_file("models/yunet/face_detection_yunet_2023mar.onnx")
}

/// A pipeline at a size the detector accepts, small enough for a fast
/// debug-build run; a ring of 8, read before more frames pile up.
fn at_accepted_size(face_lost: FaceLostSetting) -> Setup {
    let size = FrameSize::new(640, 360).unwrap();
    Setup {
        settings: settings(face_lost),
        size,
        capture_size: size,
        ring: 8,
        ..Setup::default()
    }
}

/// Model runs finished; only the face-lost test installs the hook.
static RUNS: AtomicU64 = AtomicU64::new(0);

fn count_run(before: bool) {
    if !before {
        RUNS.fetch_add(1, Ordering::SeqCst);
    }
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

/// `setup` is under "show as is", so a detector that let frames through
/// would send the camera picture: every frame neutral, the failure
/// reported as `Fatal`, the factory called once.
fn assert_neutral_and_built_once(setup: Setup, source: DetectorSource) {
    let builds = Arc::new(AtomicU64::new(0));
    let mut harness = setup.start_with_detector(counted(source, &builds));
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
fn the_real_detector_runs_in_the_loop_and_a_blank_scene_follows_the_face_lost_setting() {
    use FaceLostSetting::*;
    // One detector for every setting: a session build is the slow part of
    // a debug-build run.
    let mut make = yunet_factory(source(bundled_model()));
    let mut harness = at_accepted_size(StrongBlur).start_with_detector(move || {
        let mut detector = make()?;
        detector.set_around_run(count_run);
        Ok(detector)
    });
    assert!(is_neutral(&harness.next()), "start-up");
    RUNS.store(0, Ordering::SeqCst);
    assert!(
        is_neutral(&harness.send(1, 0)),
        "inside the start-up window"
    );
    assert_eq!(RUNS.load(Ordering::SeqCst), 1);
    let face_lost_settings = [StrongBlur, WholeFrameCover(WholeFrameFill::Solid), ShowAsIs];
    for (n, face_lost) in (2..).zip(face_lost_settings) {
        harness.pipeline().set_settings(settings(face_lost));
        RUNS.store(0, Ordering::SeqCst);
        let sent = harness.send(n, 600 + 100 * u64::from(n));
        assert_eq!(sent.policy, PolicyOutput::FaceNotFound(face_lost));
        assert_eq!(RUNS.load(Ordering::SeqCst), 1, "{face_lost:?}");
    }
}

#[test]
fn a_frame_size_the_detector_does_not_accept_ends_in_neutral() {
    // The harness's 128x72 is refused by the detector.
    let setup = Setup {
        settings: settings(FaceLostSetting::ShowAsIs),
        ..Setup::default()
    };
    assert_neutral_and_built_once(setup, source(bundled_model()));
}

#[test]
fn a_missing_model_ends_in_neutral() {
    let missing = repository_file("models/yunet/no_such_model.onnx");
    let setup = at_accepted_size(FaceLostSetting::ShowAsIs);
    assert_neutral_and_built_once(setup, source(missing));
}

#[test]
fn an_invalid_rule_ends_in_neutral() {
    let rule = DetectionRule {
        min_score: 0.0,
        ..DetectionRule::default()
    };
    let setup = at_accepted_size(FaceLostSetting::ShowAsIs);
    assert_neutral_and_built_once(
        setup,
        DetectorSource {
            rule,
            ..source(bundled_model())
        },
    );
}

#[test]
fn a_new_pipeline_loads_again_after_a_failed_one() {
    let missing = repository_file("models/yunet/no_such_model.onnx");
    let setup = at_accepted_size(FaceLostSetting::ShowAsIs);
    assert_neutral_and_built_once(setup, source(missing));
    let setup = at_accepted_size(FaceLostSetting::StrongBlur);
    let mut harness = setup.start_with_detector(yunet_factory(source(bundled_model())));
    assert!(is_neutral(&harness.next()), "start-up");
    assert!(
        is_neutral(&harness.send(1, 0)),
        "inside the start-up window"
    );
    let sent = harness.send(2, 600);
    assert_eq!(
        sent.policy,
        PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur)
    );
}

#[test]
fn a_file_that_is_not_the_model_ends_in_neutral() {
    let text = repository_file("models/MANIFEST.toml");
    let setup = at_accepted_size(FaceLostSetting::ShowAsIs);
    assert_neutral_and_built_once(setup, source(text));
}
