// SPDX-License-Identifier: GPL-3.0-or-later
//! The landmark stage: the crop alone (`landmarks/crop_256`), one whole
//! call with the real model (`landmarks/run`, which needs
//! `GARIM_ONNXRUNTIME_TEST_LIBRARY`), and the tracking around a run
//! (`landmarks/smooth_478`, a scripted run in place of the model).
//! Synthetic inputs only.

#![expect(
    clippy::unwrap_used,
    reason = "benchmark setup; a failed setup ends the run"
)]

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use garim_core::test_support::fixed_generation;
use garim_core::{
    CaptureTime, FaceLandmarks, FaceTrack, FrameBuffer, FrameSize, LandmarkPoint, MESH_POINTS,
    MeshPoint, Observation, PixelFormat, PixelRect, TrackId,
};
use garim_vision::hooks::{LANDMARK_INPUT_LEN, landmark_crop};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{LandmarkCrop, LandmarkFollower, Landmarker, MAX_FOLLOWED};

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

/// A detected upright face: box (540, 240, 200, 240).
fn detected_face() -> FaceTrack {
    let point = |x, y| LandmarkPoint { x, y };
    let landmarks = FaceLandmarks {
        right_eye: point(600, 320),
        left_eye: point(680, 320),
        nose_tip: point(640, 360),
        mouth_right: point(610, 400),
        mouth_left: point(670, 400),
    };
    let rect = PixelRect {
        x: 540,
        y: 240,
        width: 200,
        height: 240,
    };
    FaceTrack::new(TrackId(1), rect, 1.0, Observation::Detected(landmarks)).unwrap()
}

/// 478 points on a 200 px grid about (640 + `dx`, 360), depth by index.
fn grid(dx: f32) -> [MeshPoint; MESH_POINTS] {
    let mut points = [MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    }; MESH_POINTS];
    for (k, p) in points.iter_mut().enumerate() {
        p.x = 540.0 + dx + 200.0 * (k % 22) as f32 / 21.0;
        p.y = 260.0 + 200.0 * (k / 22) as f32 / 21.0;
        p.z = 0.1 * k as f32;
    }
    points
}

/// One `LandmarkFollower::follow` of a tracked face, 33 ms after the last,
/// with a run that only copies 478 points: the bounds, the next crop and
/// the smoothing of 478 points (the work besides the model's run).
fn smoothing(c: &mut Criterion) {
    let buffer = gradient();
    let track = detected_face();
    let moves = [grid(0.0), grid(3.0)];
    let mut follower = LandmarkFollower::new();
    let mut out = [[MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    }; MESH_POINTS]; MAX_FOLLOWED];
    let mut n = 0_u64;
    let mut group = c.benchmark_group("landmarks");
    group.bench_function("smooth_478", |b| {
        b.iter(|| {
            n += 1;
            let time = CaptureTime::from_duration(Duration::from_millis(33 * n));
            let stamp = buffer.frame(fixed_generation(1), n, time).stamp();
            let points = &moves[(n % 2) as usize];
            black_box(follower.follow(
                stamp,
                &[&track],
                |_, out| {
                    *out = *points;
                    Ok(3.0)
                },
                &mut out,
            ))
        })
    });
    group.finish();
}

criterion_group!(benches, smoothing, landmarks);
criterion_main!(benches);
