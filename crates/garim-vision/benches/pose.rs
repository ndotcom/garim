// SPDX-License-Identifier: GPL-3.0-or-later
//! `pose/face_pose`: one head pose, the reprojection refinement included,
//! from MediaPipe's landmarks of the canonical face rendered at a yaw of 20
//! degrees (fixture `axis_006`, `tests/fixtures/SOURCES.md`). Synthetic
//! input only; no model runs.

#![expect(
    clippy::unwrap_used,
    reason = "benchmark setup; a failed setup ends the run"
)]

#[path = "../tests/pose_support/mod.rs"]
#[expect(
    dead_code,
    reason = "the benchmark reads only the landmarks and the size of a fixture"
)]
mod pose_support;

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use garim_vision::face_pose;
use pose_support::{CENTRED, parse};

fn face_pose_yaw_20(c: &mut Criterion) {
    let fixture = parse(CENTRED)
        .into_iter()
        .find(|f| f.id == "axis_006")
        .unwrap();
    assert!(face_pose(&fixture.landmarks, fixture.size).is_ok());
    let mut group = c.benchmark_group("pose");
    group.bench_function("face_pose", |b| {
        b.iter(|| face_pose(black_box(&fixture.landmarks), black_box(fixture.size)).is_ok())
    });
    group.finish();
}

criterion_group!(benches, face_pose_yaw_20);
criterion_main!(benches);
