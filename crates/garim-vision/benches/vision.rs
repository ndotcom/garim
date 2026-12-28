// SPDX-License-Identifier: GPL-3.0-or-later
//! One criterion group per stage of detection and tracking: pre-processing,
//! the segmenter's input conversion, decoding with NMS, the tracker, and a
//! full detect with the real model (which needs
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
use garim_core::{
    CaptureTime, CoverPolicy, FaceLandmarks, FrameBuffer, FrameSize, LandmarkPoint, PixelFormat,
    PixelRect,
};
use garim_vision::hooks::{self, Stages};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{
    Detection, DetectionRule, FaceTracker, SEGMENT_INPUT_LEN, SEGMENT_MAX_INPUT_LEN, SegmenterKind,
    YunetDetector, segmenter_input, segmenter_input_for,
};

/// A frame of `width` by `height` filled with a gradient, so no block is
/// uniform.
fn gradient(width: u32, height: u32) -> FrameBuffer {
    let size = FrameSize::new(width, height).unwrap();
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut view = buffer.frame_mut();
    for (i, byte) in view.plane_mut().0.iter_mut().enumerate() {
        *byte = (i % 251) as u8;
    }
    buffer
}

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

fn preprocess(c: &mut Criterion) {
    let mut group = c.benchmark_group("preprocess");
    for (name, (width, height)) in [("720p", (1280, 720)), ("1080p", (1920, 1080))] {
        let buffer = gradient(width, height);
        let frame = buffer.frame(fixed_generation(1), 0, at(0));
        let mut stages = Stages::new();
        group.bench_function(name, |b| b.iter(|| black_box(stages.preprocess(&frame))));
    }
    group.finish();
}

fn segment_input(c: &mut Criterion) {
    let mut group = c.benchmark_group("segment_input");
    let buffer = gradient(1280, 720);
    let frame = buffer.frame(fixed_generation(1), 0, at(0));
    let mut input = vec![0.0_f32; SEGMENT_INPUT_LEN];
    // A refusal returns early; measuring it would pass unnoticed.
    assert!(segmenter_input(&frame, &mut input));
    group.bench_function("720p", |b| {
        b.iter(|| {
            black_box(segmenter_input(
                black_box(&frame),
                black_box(&mut input[..]),
            ))
        })
    });
    // The multiclass kind's input, 256 x 256 in [-1, 1], into a box of the
    // larger kind's length as the pipeline will hand it.
    let kind = SegmenterKind::Multiclass;
    let mut input = vec![0.0_f32; SEGMENT_MAX_INPUT_LEN];
    assert!(segmenter_input_for(kind, &frame, &mut input));
    group.bench_function("720p_multiclass", |b| {
        b.iter(|| {
            black_box(segmenter_input_for(
                kind,
                black_box(&frame),
                black_box(&mut input[..]),
            ))
        })
    });
    group.finish();
}

/// `person_weights/256x256`: the multiclass segmenter's six logits a pixel
/// reduced to one person weight, over one output of synthetic logits in
/// the range the model was measured to give (about -2.4 to 4.2).
fn person_weights(c: &mut Criterion) {
    let mut group = c.benchmark_group("person_weights");
    let kind = SegmenterKind::Multiclass;
    let logits: Vec<f32> = (0..6 * kind.len())
        .map(|k| (k % 67) as f32 / 10.0 - 2.4)
        .collect();
    let mut person = vec![0.0_f32; kind.len()];
    assert!(hooks::person_weights(&logits, &mut person));
    group.bench_function("256x256", |b| {
        b.iter(|| {
            black_box(hooks::person_weights(
                black_box(&logits),
                black_box(&mut person),
            ))
        })
    });
    group.finish();
}

fn decode_nms(c: &mut Criterion) {
    let mut group = c.benchmark_group("decode_nms");
    let size = FrameSize::new(1280, 720).unwrap();
    let mut blank = Stages::new();
    group.bench_function("blank", |b| {
        b.iter(|| black_box(blank.decode(size).map(<[_]>::len)))
    });
    // Every prior above the threshold with boxes that all overlap: the
    // whole buffer is decoded and sorted, and NMS keeps one.
    let mut crowded = Stages::new();
    for (head, cols) in [(0, 80), (1, 40), (2, 20)] {
        for prior in 0..cols * cols {
            crowded.set_prior(
                (head, prior % cols, prior / cols),
                0.9,
                [0.0, 0.0, 6.0, 6.0],
            );
        }
    }
    group.bench_function("8400_overlapping", |b| {
        b.iter(|| black_box(crowded.decode(size).map(<[_]>::len)))
    });
    group.finish();
}

/// `count` detections scoring `score` on a grid of 8 columns, moved right by
/// `shift`.
fn faces(count: usize, shift: i32, score: f32) -> Vec<Detection> {
    let point = LandmarkPoint { x: 0, y: 0 };
    let landmarks = FaceLandmarks {
        right_eye: point,
        left_eye: point,
        nose_tip: point,
        mouth_right: point,
        mouth_left: point,
    };
    (0..count)
        .map(|i| {
            let (column, row) = ((i % 8) as i32, (i / 8) as i32);
            let rect = PixelRect {
                x: 150 * column + shift,
                y: 150 * row,
                width: 100,
                height: 100,
            };
            Detection::new(rect, score, landmarks).unwrap()
        })
        .collect()
}

fn track_update(c: &mut Criterion) {
    let buffer = gradient(16, 16);
    let frames = [
        faces(CoverPolicy::MAX_FACES, 0, 0.9),
        faces(CoverPolicy::MAX_FACES, 5, 0.9),
    ];
    let mut tracker = FaceTracker::new();
    let mut millis = 0;
    c.bench_function("track_update/max_faces", |b| {
        b.iter(|| {
            millis += 33;
            let stamp = buffer
                .frame(fixed_generation(1), millis, at(millis))
                .stamp();
            let detections = &frames[(millis / 33 % 2) as usize];
            black_box(tracker.update(stamp, detections).map(<[_]>::len))
        })
    });
    // 32 reported and 32 tentative tracks, the tracker's bound, against 32
    // detections that alternate between the two sets, so each frame
    // associates 64 tracks and holds the set it missed.
    let frames = [
        faces(CoverPolicy::MAX_FACES, 0, 0.9),
        faces(CoverPolicy::MAX_FACES, 3000, 0.35),
    ];
    let mut tracker = FaceTracker::new();
    let mut millis = 0;
    for detections in &frames {
        millis += 33;
        let stamp = buffer
            .frame(fixed_generation(1), millis, at(millis))
            .stamp();
        assert_eq!(tracker.update(stamp, detections).map(<[_]>::len), Ok(32));
    }
    c.bench_function("track_update/max_faces_and_tentatives", |b| {
        b.iter(|| {
            millis += 33;
            let stamp = buffer
                .frame(fixed_generation(1), millis, at(millis))
                .stamp();
            let detections = &frames[(millis / 33 % 2) as usize];
            black_box(tracker.update(stamp, detections).map(<[_]>::len))
        })
    });
}

fn library() -> PathBuf {
    match std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY") {
        Some(path) => PathBuf::from(path),
        None => panic!(
            "GARIM_ONNXRUNTIME_TEST_LIBRARY is not set: run `python3 scripts/fetch_onnxruntime.py`"
        ),
    }
}

fn detect_720p(c: &mut Criterion) {
    let runtime = onnx_runtime(&library()).unwrap();
    let model = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../models/yunet/face_detection_yunet_2023mar.onnx"),
    )
    .unwrap();
    let mut detector = YunetDetector::new(runtime, &model, DetectionRule::default()).unwrap();
    let buffer = gradient(1280, 720);
    let frame = buffer.frame(fixed_generation(1), 0, at(0));
    c.bench_function("detect_720p", |b| {
        b.iter(|| black_box(detector.detect(&frame).map(<[_]>::len)))
    });
}

criterion_group!(
    benches,
    preprocess,
    segment_input,
    person_weights,
    decode_nms,
    track_update,
    detect_720p
);
criterion_main!(benches);
