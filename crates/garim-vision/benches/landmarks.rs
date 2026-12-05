// SPDX-License-Identifier: GPL-3.0-or-later
//! The landmark stage: the crop alone (`landmarks/crop_256`) and one whole
//! call with the real model (`landmarks/run`, which needs
//! `GARIM_ONNXRUNTIME_TEST_LIBRARY`). Synthetic inputs only.

#![expect(
    clippy::unwrap_used,
    reason = "benchmark setup; a failed setup ends the run"
)]

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use garim_core::test_support::fixed_generation;
use garim_core::{CaptureTime, FrameBuffer, FrameSize, MESH_POINTS, MeshPoint, PixelFormat};
use garim_vision::hooks::{LANDMARK_INPUT_LEN, landmark_crop};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{LandmarkCrop, Landmarker};

/// A 1280x720 frame filled with a gradient.
fn gradient() -> FrameBuffer {
    let size = FrameSize::new(1280, 720).unwrap();
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut view = buffer.frame_mut();
    for (i, byte) in view.plane_mut().0.iter_mut().enumerate() {
        *byte = (i % 251) as u8;
    }
    buffer
}

/// A rotated crop of a face's size, wholly inside the frame.
fn face_crop() -> LandmarkCrop {
    LandmarkCrop::new([640.0, 360.0], [420.0, 420.0], 0.2).unwrap()
}

fn library() -> PathBuf {
    match std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY") {
        Some(path) => PathBuf::from(path),
        None => panic!("GARIM_ONNXRUNTIME_TEST_LIBRARY is not set"),
    }
}

fn landmarks(c: &mut Criterion) {
    let buffer = gradient();
    let frame = buffer.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    let mut group = c.benchmark_group("landmarks");
    let mut input = vec![0.0_f32; LANDMARK_INPUT_LEN];
    group.bench_function("crop_256", |b| {
        b.iter(|| black_box(landmark_crop(&frame, face_crop(), &mut input)))
    });
    let model = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../models/face_landmarks_detector/face_landmarks_detector.onnx"),
    )
    .unwrap();
    let mut landmarker = Landmarker::new(onnx_runtime(&library()).unwrap(), &model).unwrap();
    let mut out = [MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    }; MESH_POINTS];
    group.bench_function("run", |b| {
        b.iter(|| black_box(landmarker.landmarks(&frame, face_crop(), &mut out)))
    });
    group.finish();
}

criterion_group!(benches, landmarks);
criterion_main!(benches);
