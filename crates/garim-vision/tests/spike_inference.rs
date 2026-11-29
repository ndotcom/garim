// SPDX-License-Identifier: GPL-3.0-or-later
//! Spike S2 (ADR-0006, ADR-0007): both YuNet files load and run in ONNX
//! Runtime and in `tract`, and the two runtimes agree on a synthetic input.
//!
//! The ONNX Runtime library comes from `scripts/fetch_onnxruntime.py`; its
//! absolute path is read from `GARIM_ONNXRUNTIME_TEST_LIBRARY`.

use std::path::{Path, PathBuf};

use garim_vision::runtime::onnx_runtime;
use ort::session::Session;
use ort::value::Tensor as OrtTensor;
use tract_onnx::prelude::*;
use tract_onnx::tract_core::internal::Approximation;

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
    let input = OrtTensor::from_array(([1_usize, 3, SIDE, SIDE], synthetic_input()))?;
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

fn run_tract(model: &Path) -> TestResult<Outputs> {
    let inference = tract_onnx::onnx().model_for_path(model)?;
    let mut names = Vec::new();
    for &outlet in inference.output_outlets()? {
        let name = inference
            .outlet_label(outlet)
            .ok_or("an output has no name")?;
        names.push(name.to_owned());
    }
    let plan = inference
        .with_input_fact(0, f32::fact([1, 3, SIDE, SIDE]).into())?
        .into_optimized()?
        .into_runnable()?;
    let input = Tensor::from_shape(&[1, 3, SIDE, SIDE], &synthetic_input())?;
    let outputs = plan.run(tvec!(input.into()))?;
    let mut found = Outputs::new();
    for (name, value) in names.into_iter().zip(outputs.iter()) {
        let values = value
            .to_plain_array_view::<f32>()?
            .iter()
            .copied()
            .collect();
        found.push((name, value.shape().to_vec(), values));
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

/// `tract`'s result against `ort`'s, which is the reference: tract's
/// `Approximate` is `|a - b| <= 1e-4 + 5e-4 * |b|` for `f32`.
fn assert_runtimes_agree(name: &str) -> TestResult {
    let reference = run_ort(&model(name))?;
    let candidate = run_tract(&model(name))?;
    for (output_name, _) in EXPECTED {
        let (_, ort_shape, ort_values) = output(&reference, output_name);
        let (_, tract_shape, tract_values) = output(&candidate, output_name);
        let ort_tensor = Tensor::from_shape(ort_shape, ort_values)?;
        let tract_tensor = Tensor::from_shape(tract_shape, tract_values)?;
        if let Err(error) = tract_tensor.close_enough(&ort_tensor, Approximation::Approximate) {
            panic!("{name} {output_name}: tract disagrees with ort: {error}");
        }
    }
    Ok(())
}

#[test]
fn ort_runs_yunet_2023mar() -> TestResult {
    assert_yunet_outputs(&run_ort(&model("face_detection_yunet_2023mar.onnx"))?);
    Ok(())
}

#[test]
fn ort_runs_yunet_2026may() -> TestResult {
    assert_yunet_outputs(&run_ort(&model("face_detection_yunet_2026may.onnx"))?);
    Ok(())
}

#[test]
fn tract_runs_yunet_2023mar() -> TestResult {
    assert_yunet_outputs(&run_tract(&model("face_detection_yunet_2023mar.onnx"))?);
    Ok(())
}

#[test]
fn tract_runs_yunet_2026may() -> TestResult {
    assert_yunet_outputs(&run_tract(&model("face_detection_yunet_2026may.onnx"))?);
    Ok(())
}

#[test]
fn ort_and_tract_agree_on_yunet_2023mar() -> TestResult {
    assert_runtimes_agree("face_detection_yunet_2023mar.onnx")
}

#[test]
fn ort_and_tract_agree_on_yunet_2026may() -> TestResult {
    assert_runtimes_agree("face_detection_yunet_2026may.onnx")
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
