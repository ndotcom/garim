// SPDX-License-Identifier: GPL-3.0-or-later
//! Spike S2 (ADR-0006, ADR-0007): YuNet loads and runs in ONNX Runtime on a
//! synthetic input, and the process keeps one runtime.
//!
//! The ONNX Runtime library comes from `scripts/fetch_onnxruntime.py`; its
//! absolute path is read from `GARIM_ONNXRUNTIME_TEST_LIBRARY`.

use std::path::{Path, PathBuf};

use garim_vision::runtime::onnx_runtime;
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
