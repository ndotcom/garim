// SPDX-License-Identifier: GPL-3.0-or-later
//! `gate/five_point_error` and `gate/yaw_against_ray`: the mask-ready
//! gate's two measures on one plausible face (`hooks::plausible_face`: the
//! synthetic frontal landmarks turned by yaw 25, pitch -10, roll 5 degrees,
//! 50 px between the eyes, 1280x720). The pose is fitted once outside the
//! measurement (`pose/face_pose` has its own bench). Synthetic input only;
//! no model runs.

#![expect(
    clippy::unwrap_used,
    reason = "benchmark setup; a failed setup ends the run"
)]

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use garim_core::FrameSize;
use garim_vision::hooks::{FaceSpec, plausible_face};
use garim_vision::{face_pose, five_point_error, yaw_against_ray};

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
    let mut group = c.benchmark_group("gate");
    group.bench_function("five_point_error", |b| {
        b.iter(|| five_point_error(black_box(&track), black_box(&points)))
    });
    group.bench_function("yaw_against_ray", |b| {
        b.iter(|| yaw_against_ray(black_box(&pose)))
    });
    group.finish();
}

criterion_group!(benches, gate_measures);
criterion_main!(benches);
