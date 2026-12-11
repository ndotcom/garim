// SPDX-License-Identifier: GPL-3.0-or-later
//! The bundled background model (`models/selfie_segmenter_landscape/`,
//! ADR-0028) against the ONNX Runtime library CI fetches
//! (`GARIM_ONNXRUNTIME_TEST_LIBRARY`), through the matte runner of
//! `garim_vision::hooks`, which refuses a model without exactly one input
//! `input_1` f32 `[n, 144, 256, 3]` and one output `segment_back` f32
//! `[n, 144, 256, 1]`.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

#[expect(dead_code, reason = "this binary uses only the library path")]
mod common;

use std::path::Path;

use common::library_path;
use garim_vision::hooks::{MATTE_INPUT_LEN, MATTE_LEN, MatteRunner};
use garim_vision::runtime::onnx_runtime;

fn segmenter_model_bytes() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../models/selfie_segmenter_landscape/selfie_segmenter_landscape.onnx");
    std::fs::read(path).unwrap()
}

#[test]
fn the_bundled_segmenter_model_has_the_expected_input_and_output() {
    let runtime = onnx_runtime(&library_path()).unwrap();
    let mut runner = MatteRunner::new(runtime, &segmenter_model_bytes()).unwrap();
    let grey = vec![0.5_f32; MATTE_INPUT_LEN];
    let mut matte = vec![f32::NAN; MATTE_LEN];
    runner.run(&grey, &mut matte).unwrap();
    assert!(
        matte.iter().all(|w| (0.0..=1.0).contains(w)),
        "a weight outside [0, 1] or not finite"
    );
}
