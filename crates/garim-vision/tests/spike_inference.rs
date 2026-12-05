// SPDX-License-Identifier: GPL-3.0-or-later
//! Spike S2 (ADR-0006, ADR-0007): YuNet loads and runs in ONNX Runtime on a
//! synthetic input, and the process keeps one runtime. CI's telemetry proof
//! measures the process that runs three of these tests (ADR-0007): the
//! detector's model in a bare session, the detector through the product's
//! `YunetDetector`, and the landmark model through the product's
//! `Landmarker`.
//!
//! The ONNX Runtime library comes from `scripts/fetch_onnxruntime.py`; its
//! absolute path is read from `GARIM_ONNXRUNTIME_TEST_LIBRARY`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use garim_core::test_support::fixed_generation;
use garim_core::{CaptureTime, FrameBuffer, FrameSize, MESH_POINTS, MeshPoint, PixelFormat};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{DetectionRule, LandmarkCrop, Landmarker, YunetDetector};
use ort::session::Session;
use ort::value::Tensor;

const SIDE: usize = 640;

/// YuNet's twelve outputs: for strides 8, 16 and 32, one row per anchor
/// (6400, 1600 and 400 of them at 640x640).
const EXPECTED: [(&str, [usize; 3]); 12] = [
    ("cls_8", [1, 6400, 1]),
    ("cls_16", [1, 1600, 1]),
    ("cls_32", [1, 400, 1]),
    ("obj_8", [1, 6400, 1]),
    ("obj_16", [1, 1600, 1]),
    ("obj_32", [1, 400, 1]),
    ("bbox_8", [1, 6400, 4]),
    ("bbox_16", [1, 1600, 4]),
    ("bbox_32", [1, 400, 4]),
    ("kps_8", [1, 6400, 10]),
    ("kps_16", [1, 1600, 10]),
    ("kps_32", [1, 400, 10]),
];

/// One output by name: its shape and its values.
type Outputs = Vec<(String, Vec<usize>, Vec<f32>)>;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn library_path() -> PathBuf {
    match std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY") {
        Some(path) => PathBuf::from(path),
        None => panic!(
            "GARIM_ONNXRUNTIME_TEST_LIBRARY is not set: run `python3 scripts/fetch_onnxruntime.py` \
             and set the variable to the absolute library path it prints"
        ),
    }
}

fn model(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../models/yunet")
        .join(name)
}

/// The landmark model's file, as the product ships it.
fn landmark_model() -> TestResult<Vec<u8>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../models/face_landmarks_detector/face_landmarks_detector.onnx");
    Ok(std::fs::read(path)?)
}

/// A fixed pseudo-random 1x3x640x640 picture with values in `[0, 255]`, as
/// YuNet takes BGR bytes as floats. A linear congruential generator
/// (Numerical Recipes constants) keeps it the same on every machine.
fn synthetic_input() -> Vec<f32> {
    let mut state: u32 = 0x6761_7269;
    (0..3 * SIDE * SIDE)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f32::from((state >> 24) as u8)
        })
        .collect()
}

fn run_ort(model: &Path) -> TestResult<Outputs> {
    let runtime = onnx_runtime(&library_path())?;
    let mut session = Session::builder(runtime.environment())?
        .with_intra_threads(1)?
        .commit_from_file(model)?;
    let input = Tensor::from_array(([1_usize, 3, SIDE, SIDE], synthetic_input()))?;
    let outputs = session.run(ort::inputs!["input" => input])?;
    let mut found = Outputs::new();
    for (name, _) in EXPECTED {
        let (shape, values) = outputs[name].try_extract_tensor::<f32>()?;
        let shape = shape
            .iter()
            .map(|&d| usize::try_from(d))
            .collect::<Result<_, _>>()?;
        found.push((name.to_owned(), shape, values.to_vec()));
    }
    Ok(found)
}

fn output<'a>(outputs: &'a Outputs, name: &str) -> &'a (String, Vec<usize>, Vec<f32>) {
    outputs
        .iter()
        .find(|(found, _, _)| found == name)
        .unwrap_or_else(|| panic!("no output named {name}"))
}

/// The twelve names with their shapes, finite values, and more than one
/// distinct value in each (an output that ignores its input would pass the
/// rest).
fn assert_yunet_outputs(outputs: &Outputs) {
    let mut names: Vec<&str> = outputs.iter().map(|(name, _, _)| name.as_str()).collect();
    names.sort_unstable();
    let mut expected: Vec<&str> = EXPECTED.iter().map(|(name, _)| *name).collect();
    expected.sort_unstable();
    assert_eq!(names, expected);
    for (name, shape) in EXPECTED {
        let (_, found, values) = output(outputs, name);
        assert_eq!(found, &shape, "shape of {name}");
        assert!(values.iter().all(|v| v.is_finite()), "{name} is not finite");
        assert!(values.iter().any(|&v| v != values[0]), "{name} is constant");
    }
}

#[test]
fn ort_runs_yunet_2023mar() -> TestResult {
    assert_yunet_outputs(&run_ort(&model("face_detection_yunet_2023mar.onnx"))?);
    Ok(())
}

/// Detector runs that returned, counted by `ort_runs_the_detector` only.
static DETECTOR_RUNS: AtomicU64 = AtomicU64::new(0);

fn count_detector_run(before: bool) {
    if !before {
        DETECTOR_RUNS.fetch_add(1, Ordering::SeqCst);
    }
}

/// Landmark runs that returned, counted by `ort_runs_the_landmark_model`
/// only.
static LANDMARK_RUNS: AtomicU64 = AtomicU64::new(0);

fn count_landmark_run(before: bool) {
    if !before {
        LANDMARK_RUNS.fetch_add(1, Ordering::SeqCst);
    }
}

/// One detector run through the product's own path (`YunetDetector`: its
/// session loader, run options and preallocated input), in the process CI's
/// telemetry proof measures (ADR-0007). The run is the point, so the run
/// hook counts it: on a black frame an empty list is expected, and an `Ok`
/// alone would also pass a later shortcut that skips the model.
#[test]
fn ort_runs_the_detector() -> TestResult {
    let bytes = std::fs::read(model("face_detection_yunet_2023mar.onnx"))?;
    let mut detector = YunetDetector::new(
        onnx_runtime(&library_path())?,
        &bytes,
        DetectionRule::default(),
    )?;
    detector.set_around_run(count_detector_run);
    let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(1280, 720)?)?;
    let frame = buffer.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    assert!(frame.plane().0.iter().all(|&byte| byte == 0), "not black");
    assert!(
        detector.detect(&frame)?.is_empty(),
        "a face on a black frame"
    );
    assert_eq!(DETECTOR_RUNS.load(Ordering::SeqCst), 1, "detector runs");
    Ok(())
}

/// One landmark run through the product's own path (`Landmarker`: its
/// session loader, the run options with the output selector and the
/// preallocated outputs), in the process CI's telemetry proof measures
/// (ADR-0007). The run itself is the point: the model's value is pinned in
/// `landmark_model.rs`. The frame is all zero, alpha included, so its value
/// is not pinned here; the run hook counts the run, as an `Ok` alone would
/// also pass a later shortcut that skips the model.
#[test]
fn ort_runs_the_landmark_model() -> TestResult {
    let mut landmarker = Landmarker::new(onnx_runtime(&library_path())?, &landmark_model()?)?;
    landmarker.set_around_run(count_landmark_run);
    let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(1280, 720)?)?;
    let frame = buffer.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    assert!(frame.plane().0.iter().all(|&byte| byte == 0), "not black");
    let crop = LandmarkCrop::new([640.0, 360.0], [400.0, 400.0], 0.0).ok_or("crop")?;
    let mut out = [MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    }; MESH_POINTS];
    let logit = landmarker.landmarks(&frame, crop, &mut out)?;
    assert!(logit.is_finite(), "presence logit {logit} is not finite");
    assert_eq!(LANDMARK_RUNS.load(Ordering::SeqCst), 1, "landmark runs");
    Ok(())
}

#[test]
fn a_later_call_returns_the_same_runtime() {
    let first = onnx_runtime(&library_path()).unwrap();
    let missing = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-such-onnxruntime-library");
    let later = onnx_runtime(&missing).unwrap();
    assert!(std::ptr::eq(first, later));
}

/// Pins that concurrent first calls all succeed and share one runtime; it
/// cannot detect a missing `INITIALISING` lock, because `ort`'s own
/// one-environment check is not atomic and the difference is not observable
/// from outside.
#[test]
fn concurrent_first_calls_share_one_runtime() {
    let library = library_path();
    let addresses: Vec<usize> = std::thread::scope(|scope| {
        let calls: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    onnx_runtime(&library).map(|runtime| std::ptr::from_ref(runtime) as usize)
                })
            })
            .collect();
        calls
            .into_iter()
            .map(|call| call.join().unwrap().unwrap())
            .collect()
    });
    assert!(addresses.iter().all(|&address| address == addresses[0]));
}
