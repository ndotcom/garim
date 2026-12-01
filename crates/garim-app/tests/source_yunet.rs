// SPDX-License-Identifier: GPL-3.0-or-later
//! The real loop source with the real YuNet detector: it opens the default
//! camera and its frames reach the preview through the detector.
//!
//! Needs the ONNX Runtime library at `GARIM_ONNXRUNTIME_TEST_LIBRARY`. A
//! binary of its own: once `onnx_runtime` has loaded a runtime it hands
//! that one back for any path, so the test in `source.rs` whose runtime
//! must fail to load cannot share this process under `cargo test`.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "source/support.rs"]
#[expect(dead_code, reason = "this binary uses only part of the harness")]
mod support;

use std::path::PathBuf;

use garim_app::pipeline::InferenceState;
use garim_core::{FaceLostSetting, PolicyOutput};
use support::*;

/// The absolute path of the ONNX Runtime library. Panics when the variable
/// is unset, so the test never passes on nothing.
fn library_path() -> PathBuf {
    match std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY") {
        Some(path) => PathBuf::from(path),
        None => panic!(
            "GARIM_ONNXRUNTIME_TEST_LIBRARY is not set: run `python3 scripts/fetch_onnxruntime.py` \
             and set the variable to the absolute library path it prints"
        ),
    }
}

#[test]
fn start_opens_the_default_camera_and_frames_reach_the_preview() {
    let capture = capture();
    let record = capture.record.clone();
    let files = detector(library_path(), bundled_model());
    let mut source = source(capture, Ok(files), transport(|_| {}))
        .with_detector_check(garim_app::source::detector_builds);
    let mut started = start(&mut source).expect("the source started");
    assert_eq!(record.opens(), 1);
    let mut reader = started.pipeline.take_preview().expect("a preview reader");
    reader.want(true);
    let picture = camera_picture();
    // A blank scene leaves the start-up window (500 ms of capture time)
    // as "face not found"; frames are delivered one per composed frame
    // until a preview picture shows it.
    let blurred = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    let mut shown = false;
    for _ in 0..2000 {
        assert!(record.deliver(&picture), "the camera was closed");
        let composed = started.pipeline.status().composed_frames;
        wait(&started, |status| status.composed_frames > composed, 50);
        if reader.take().is_some_and(|image| {
            assert_eq!((image.size().width(), image.size().height()), (1280, 720));
            image.policy() == blurred
        }) {
            shown = true;
            break;
        }
    }
    assert!(shown, "no camera frame reached the preview");
    assert_eq!(started.pipeline.status().inference, InferenceState::Running);
    drop(started);
    assert_eq!(record.closes(), 1);
}
