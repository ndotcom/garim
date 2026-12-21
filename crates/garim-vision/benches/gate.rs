// SPDX-License-Identifier: GPL-3.0-or-later
//! `gate/five_point_error`, `gate/yaw_against_ray` and `gate/mask_ready`:
//! the mask-ready gate's two measures, and the whole gate, on one plausible
//! face (`hooks::plausible_face`: the
//! synthetic frontal landmarks turned by yaw 25, pitch -10, roll 5 degrees,
//! 50 px between the eyes, 1280x720). For the yaw the pose is fitted once
//! outside the measurement (`pose/face_pose` has its own bench);
//! `mask_ready` fits it itself, so its time includes one `face_pose`.
//! `light/skin_slope`: the scene light's estimate on the same face and pose
//! over a 1280x720 frame whose grey rises from left to right (every sample
//! read, none near black). Synthetic input only; no model runs.

#![expect(
    clippy::unwrap_used,
    reason = "benchmark setup; a failed setup ends the run"
)]

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use std::time::Duration;

use garim_core::test_support::fixed_generation;
use garim_core::{CaptureTime, Frame, FrameSize, PixelFormat};
use garim_vision::hooks::{FaceSpec, plausible_face};
use garim_vision::{face_pose, five_point_error, mask_ready, skin_slope, yaw_against_ray};

fn gate_measures(c: &mut Criterion) {
    let size = FrameSize::new(1280, 720).unwrap();
    let spec = FaceSpec {
        yaw: 25.0,
        pitch: -10.0,
        roll: 5.0,
        centre: [500.0, 300.0],
        eye_distance: 50.0,
    };
    let (points, track) = plausible_face(spec, size).unwrap();
    let pose = face_pose(&points, size).unwrap();
    assert!(five_point_error(&track, &points).is_some() && yaw_against_ray(&pose).is_some());
    assert!(mask_ready(&track, &points, size).ready_to_start);
    let mut group = c.benchmark_group("gate");
    group.bench_function("five_point_error", |b| {
        b.iter(|| five_point_error(black_box(&track), black_box(&points)))
    });
    group.bench_function("yaw_against_ray", |b| {
        b.iter(|| yaw_against_ray(black_box(&pose)))
    });
    group.bench_function("mask_ready", |b| {
        b.iter(|| mask_ready(black_box(&track), black_box(&points), black_box(size)))
    });
    group.finish();
    let bytes: Vec<u8> = (0..720)
        .flat_map(|_| (0..1280).flat_map(|x| [(40 + x / 8) as u8; 3].into_iter().chain([255])))
        .collect();
    let time = CaptureTime::from_duration(Duration::from_millis(1));
    let plane = (&bytes[..], 1280 * 4);
    let frame = Frame::new(
        PixelFormat::Bgra8,
        size,
        fixed_generation(1),
        1,
        time,
        plane,
    )
    .unwrap();
    assert!(skin_slope(&pose, &points, &frame).is_some_and(|slope| slope > 0.0));
    let mut group = c.benchmark_group("light");
    group.bench_function("skin_slope", |b| {
        b.iter(|| skin_slope(black_box(&pose), black_box(&points), black_box(&frame)))
    });
    group.finish();
}

criterion_group!(benches, gate_measures);
criterion_main!(benches);
