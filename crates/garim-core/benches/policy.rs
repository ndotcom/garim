// SPDX-License-Identifier: GPL-3.0-or-later
//! One criterion group per stage: the cover policy's update (and the
//! health-mask style's two phases, `observe` then `plan`), and `compose`
//! with the fake cover. Synthetic tracks and frames only; public API and
//! `test_support` only.

#![expect(
    clippy::unwrap_used,
    reason = "benchmark setup; a failed setup ends the run"
)]

use std::hint::black_box;
use std::time::Duration;

use criterion::measurement::WallTime;
use criterion::{BenchmarkGroup, Criterion, criterion_group, criterion_main};
use garim_core::test_support::{FakeCover, fixed_generation};
use garim_core::{
    CaptureTime, CoverMargin, CoverPlan, CoverPolicy, Covering, FaceLandmarks, FaceLostSetting,
    FacePose, FaceTrack, FrameBuffer, FrameSize, FrameStamp, LandmarkPoint, LandmarkTarget,
    MaskReadiness, Observation, OutputLoan, PersonSignal, PixelFormat, PixelRect, PolicyConfig,
    PolicyInput, PolicyOutput, TrackId, compose,
};

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

fn frame_720p() -> FrameBuffer {
    let size = FrameSize::new(1280, 720).unwrap();
    FrameBuffer::new(PixelFormat::Bgra8, size).unwrap()
}

fn detected(id: u32, x: i32, y: i32) -> FaceTrack {
    let point = LandmarkPoint { x, y };
    let landmarks = FaceLandmarks {
        right_eye: point,
        left_eye: point,
        nose_tip: point,
        mouth_right: point,
        mouth_left: point,
    };
    let rect = PixelRect {
        x,
        y,
        width: 20,
        height: 20,
    };
    FaceTrack::new(TrackId(id), rect, 0.9, Observation::Detected(landmarks)).unwrap()
}

/// `count` detected 20x20 faces with ids from `first_id`, on a grid of
/// 8 columns at an 80 px pitch starting at row `top`; no face touches
/// another's held region.
fn grid(count: u32, first_id: u32, top: i32) -> Vec<FaceTrack> {
    (0..count)
        .map(|i| {
            let (column, row) = ((i % 8) as i32, (i / 8) as i32);
            detected(first_id + i, 30 + 80 * column, top + 80 * row)
        })
        .collect()
}

fn input<'a>(stamp: FrameStamp, tracks: &'a [FaceTrack]) -> PolicyInput<'a> {
    PolicyInput {
        stamp,
        inference: Ok(tracks),
        person: PersonSignal::Unknown,
        face_lost: FaceLostSetting::StrongBlur,
        margin: CoverMargin::Generous,
        covering: Covering::On,
        unreported_low: false,
    }
}

/// Steady state: the same faces detected again on frames with equal stamps,
/// which the policy accepts.
fn steady(group: &mut BenchmarkGroup<'_, WallTime>, buffer: &FrameBuffer, faces: u32) {
    let stamp = buffer.frame(fixed_generation(1), 0, at(0)).stamp();
    let tracks = grid(faces, 1, 30);
    let config = PolicyConfig::default();
    let mut policy = CoverPolicy::new();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let frame = input(stamp, &tracks);
    assert_eq!(
        policy.update(&frame, &config, &mut plan),
        PolicyOutput::Covered
    );
    group.bench_function(format!("faces_{faces}"), |b| {
        b.iter(|| black_box(policy.update(black_box(&frame), &config, &mut plan)))
    });
}

/// 32 remembered and 32 detected faces fill all 64 records; every frame
/// then brings a newcomer that finds no free record and is refused, which
/// changes no record, so each iteration sees the same full table.
fn full_table(group: &mut BenchmarkGroup<'_, WallTime>, buffer: &FrameBuffer) {
    let stamp = |millis| {
        buffer
            .frame(fixed_generation(1), millis, at(millis))
            .stamp()
    };
    let (grid_a, grid_b) = (grid(32, 1, 30), grid(32, 101, 390));
    let mut newcomer = grid_b.clone();
    newcomer[31] = detected(200, 1000, 600);
    let config = PolicyConfig::default();
    let mut policy = CoverPolicy::new();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    for (millis, tracks) in [(0, &grid_a[..]), (700, &[]), (733, &grid_b)] {
        policy.update(&input(stamp(millis), tracks), &config, &mut plan);
    }
    let refused = input(stamp(766), &newcomer);
    assert_eq!(
        policy.update(&refused, &config, &mut plan),
        PolicyOutput::Neutral
    );
    group.bench_function("full_table", |b| {
        b.iter(|| black_box(policy.update(black_box(&refused), &config, &mut plan)))
    });
}

/// The health-mask style's two phases for one frame, every listed target
/// answered ready, `poses` given to phase two by slot.
fn observe_and_plan(
    policy: &mut CoverPolicy,
    input: &PolicyInput<'_>,
    config: &PolicyConfig,
    plan: &mut CoverPlan,
    poses: [Option<FacePose>; 2],
) -> PolicyOutput {
    let token = policy.observe(input, config, plan);
    let ready = |listed: Option<TrackId>| {
        listed.map(|track| LandmarkTarget {
            track,
            ready: true,
            ready_to_start: true,
        })
    };
    let [first, second] = token.targets();
    let targets = [ready(first), ready(second)];
    token.plan_with_poses(Ok(MaskReadiness { targets }), poses)
}

/// Steady state under the health-mask style: two faces masked, detected
/// again on frames with equal stamps; `poses` given to phase two, so with
/// a pose for each slot both are stored in the plan.
fn mask_hold(
    group: &mut BenchmarkGroup<'_, WallTime>,
    buffer: &FrameBuffer,
    name: &str,
    poses: [Option<FacePose>; 2],
) {
    let stamp = buffer.frame(fixed_generation(1), 0, at(0)).stamp();
    let tracks = grid(2, 1, 30);
    let config = PolicyConfig::default();
    let mut policy = CoverPolicy::new();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let frame = input(stamp, &tracks);
    let output = observe_and_plan(&mut policy, &frame, &config, &mut plan, poses);
    assert_eq!(output, PolicyOutput::Covered);
    group.bench_function(name, |b| {
        b.iter(|| {
            black_box(observe_and_plan(
                &mut policy,
                black_box(&frame),
                &config,
                &mut plan,
                black_box(poses),
            ))
        })
    });
}

fn policy_update(c: &mut Criterion) {
    let buffer = frame_720p();
    let mut group = c.benchmark_group("policy_update");
    for faces in [1, 8, 32] {
        steady(&mut group, &buffer, faces);
    }
    full_table(&mut group, &buffer);
    mask_hold(&mut group, &buffer, "mask_hold_2", [None; 2]);
    let about_z = [[0.6, -0.8, 0.0], [0.8, 0.6, 0.0], [0.0, 0.0, 1.0]];
    let pose = FacePose::new(about_z, [0.0, 0.0, -50.0], 1.0).unwrap();
    mask_hold(&mut group, &buffer, "mask_hold_2_posed", [Some(pose); 2]);
    group.finish();
}

/// A `Covered` plan made by the policy for one face, composed into a
/// 1280x720 BGRA slot by the fake cover, which writes every byte.
fn compose_720p(c: &mut Criterion) {
    let input_buffer = frame_720p();
    let mut output = frame_720p();
    let frame = input_buffer.frame(fixed_generation(1), 0, at(0));
    let tracks = [detected(1, 600, 300)];
    let config = PolicyConfig::default();
    let mut plan = CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS);
    let covered = CoverPolicy::new().update(&input(frame.stamp(), &tracks), &config, &mut plan);
    assert_eq!(covered, PolicyOutput::Covered);
    let mut cover = FakeCover::marker();
    let mut group = c.benchmark_group("compose");
    group.bench_function("720p_fake_cover", |b| {
        b.iter(|| {
            let loan = OutputLoan::new(output.frame_mut());
            black_box(compose(frame, &plan, &config, &mut cover, loan).policy())
        })
    });
    group.finish();
}

criterion_group!(benches, policy_update, compose_720p);
criterion_main!(benches);
