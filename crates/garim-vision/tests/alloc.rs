// SPDX-License-Identifier: GPL-3.0-or-later
//! After warm-up, Garim's code around the detector's run, the tracker, and
//! the landmark model's crop and decode allocate nothing per frame; the run
//! itself (`ort`'s bookkeeping inside `Session::run_with_options`) makes a
//! pinned number of allocations (the hot-path exception in `rust.md`,
//! ADR-0007).
//!
//! A small counting allocator local to this test binary (the test-only
//! exception in `rust.md`) counts what is allocated on this thread while it
//! is armed, into one of two scopes: the run, or everything else in
//! `detect` (or `landmarks`). The `set_around_run` hooks switch scope just
//! before and just after the run call, so the two are measured apart within
//! one call. ONNX Runtime's C++ allocations do not pass through this
//! allocator and are not counted.
//!
//! The counters are per thread, so the tests of this binary may run on
//! parallel threads without counting each other's allocations.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

#[expect(
    dead_code,
    reason = "this binary uses only the scene and detector helpers"
)]
mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::Path;

use common::{Background, Style, detector_with, frame_at, library_path, scene, uniform};
use garim_core::test_support::fixed_generation;
use garim_core::{
    CaptureTime, FaceLandmarks, FaceTrack, FrameStamp, LandmarkPoint, MESH_POINTS, MeshPoint,
    Observation, PixelRect, TrackId,
};
use garim_vision::hooks::{FaceSpec, Stages, eye_distances, plausible_face};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{
    Detection, DetectionRule, FaceTracker, Followed, LandmarkCrop, LandmarkFollower, Landmarker,
    MAX_FOLLOWED, face_pose, five_point_error, mask_ready, skin_slope, yaw_against_ray,
};

/// Not counting.
const OFF: usize = 0;
/// Counting Garim's code.
const AROUND_RUN: usize = 1;
/// Counting inside the run call.
const IN_RUN: usize = 2;

thread_local! {
    // `const` initialisation with no destructor: reading or writing them
    // never allocates.
    static SCOPE: Cell<usize> = const { Cell::new(OFF) };
    /// Allocations and reallocations on this thread, per scope.
    static ALLOCATIONS: Cell<[usize; 3]> = const { Cell::new([0; 3]) };
    static REALLOCATIONS: Cell<[usize; 3]> = const { Cell::new([0; 3]) };
}

/// Counts every allocation and reallocation made on this thread into the
/// current scope.
struct Counting;

fn count(counters: &'static std::thread::LocalKey<Cell<[usize; 3]>>) {
    let scope = SCOPE.with(Cell::get);
    if scope != OFF {
        counters.with(|c| {
            let mut counts = c.get();
            counts[scope] += 1;
            c.set(counts);
        });
    }
}

// SAFETY: every method forwards to `System` with the caller's arguments
// unchanged, so `System`'s contract is this allocator's; the counting
// touches only const thread-locals without destructors, none of which
// allocates or frees.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(&ALLOCATIONS);
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(&ALLOCATIONS);
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count(&REALLOCATIONS);
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The detector's hook: the run call is counted in its own scope.
fn mark_run(inside: bool) {
    SCOPE.with(|scope| {
        if scope.get() != OFF {
            scope.set(if inside { IN_RUN } else { AROUND_RUN });
        }
    });
}

fn snapshot(scope: usize) -> (usize, usize) {
    (
        ALLOCATIONS.with(Cell::get)[scope],
        REALLOCATIONS.with(Cell::get)[scope],
    )
}

/// (allocations, reallocations) made by `work` on this thread outside and
/// inside the run.
fn allocations_in(work: impl FnOnce()) -> [(usize, usize); 2] {
    let before = [snapshot(AROUND_RUN), snapshot(IN_RUN)];
    SCOPE.with(|scope| scope.set(AROUND_RUN));
    work();
    SCOPE.with(|scope| scope.set(OFF));
    let after = [snapshot(AROUND_RUN), snapshot(IN_RUN)];
    [0, 1].map(|i| (after[i].0 - before[i].0, after[i].1 - before[i].1))
}

/// Measured with `ort` 2.0.0-rc.15 and twelve pre-allocated outputs: inside
/// `run_with_options`, four allocations and two reallocations per call.
/// Reading `ort`'s source, these are its output bookkeeping in
/// `Session::run_inner`, which spills past `STACK_SESSION_OUTPUTS = 4` with
/// twelve outputs: the two `SmallVec`s `OutputSelector::resolve_outputs`
/// unzips into (each allocated, then grown once), the output pointers and
/// the collected outputs. An `ort` bump that changes this fails here and is
/// reviewed.
const ORT_PER_RUN: (usize, usize) = (4, 2);

#[test]
fn detect_and_track_do_not_allocate_after_warm_up() {
    let (buffer, _) = scene(Style::Head3d, Background::Textured, (1280, 720), 300.0);
    let mut detector = detector_with(DetectionRule::default());
    detector.set_around_run(mark_run);
    let mut tracker = FaceTracker::new();
    let mut stages = Stages::new();
    stages.set_prior((1, 20, 10), 0.9, [0.5, 0.5, 1.0, 1.0]);
    stages.set_prior((2, 3, 4), 0.8, [0.5, 0.5, 0.5, 0.5]);

    // Warm-up: the first call of each sizes whatever is lazily sized.
    let frame = frame_at(&buffer, 0);
    let detections = detector.detect(&frame).unwrap().to_vec();
    assert_eq!(detections.len(), 1);
    tracker.update(frame.stamp(), &detections).unwrap();
    assert!(stages.preprocess(&frame));
    assert_eq!(stages.decode(frame.size()).unwrap().len(), 2);

    let [stages_and_tracker, _] = allocations_in(|| {
        for millis in 1..=5 {
            let frame = frame_at(&buffer, millis * 33);
            assert!(stages.preprocess(&frame));
            assert_eq!(stages.decode(frame.size()).map(<[_]>::len), Some(2));
            assert_eq!(
                tracker.update(frame.stamp(), &detections).map(<[_]>::len),
                Ok(1)
            );
            assert_eq!(tracker.update(frame.stamp(), &[]).map(<[_]>::len), Ok(1));
        }
    });
    assert_eq!(
        stages_and_tracker,
        (0, 0),
        "pre-processing, decoding, NMS and the tracker"
    );

    for millis in 1..=3 {
        let frame = frame_at(&buffer, 1000 + millis * 33);
        let [around, inside] = allocations_in(|| {
            assert_eq!(detector.detect(&frame).map(<[_]>::len), Ok(1));
        });
        assert_eq!(around, (0, 0), "detect outside the run");
        assert_eq!(inside, ORT_PER_RUN, "the run");
    }
}

/// `count` 100 px detections scoring `score`, 200 px apart from (`x`, `y`).
fn detection_row(count: usize, x: i32, y: i32, score: f32) -> Vec<Detection> {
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
            let rect = PixelRect {
                x: x + 200 * i as i32,
                y,
                width: 100,
                height: 100,
            };
            Detection::new(rect, score, landmarks).unwrap()
        })
        .collect()
}

#[test]
fn tracker_with_tentatives_at_the_bound_allocates_nothing() {
    // 16 reported tracks and 32 tentative ones, all held; then 32 new
    // detections, half at the start bar and half under it, so every new
    // tentative track first drops one: the tracker's vector at its bound.
    let grey = uniform(128, (64, 64));
    let mut tracker = FaceTracker::new();
    let mut first = detection_row(16, 0, 0, 0.9);
    first.extend(detection_row(16, 0, 1000, 0.35));
    assert_eq!(
        tracker
            .update(frame_at(&grey, 0).stamp(), &first)
            .map(<[_]>::len),
        Ok(16)
    );
    let more = detection_row(16, 0, 2000, 0.35);
    assert_eq!(
        tracker
            .update(frame_at(&grey, 33).stamp(), &more)
            .map(<[_]>::len),
        Ok(16)
    );
    let mut last = detection_row(16, 0, 3000, 0.9);
    last.extend(detection_row(16, 0, 4000, 0.35));
    let [around, _] = allocations_in(|| {
        let tracks = tracker.update(frame_at(&grey, 66).stamp(), &last);
        assert_eq!(tracks.map(<[_]>::len), Ok(32));
        assert!(tracker.unreported_low());
    });
    assert_eq!(around, (0, 0), "the tracker at its bound");
}

/// Measured with `ort` 2.0.0-rc.15 and two pre-allocated outputs (the third
/// deselected): inside `run_with_options`, no allocation on the Rust heap,
/// because two outputs stay within `ort`'s `STACK_SESSION_OUTPUTS = 4`. An
/// `ort` bump that changes this fails here and is reviewed.
const ORT_PER_LANDMARK_RUN: (usize, usize) = (0, 0);

#[test]
fn landmarks_do_not_allocate_outside_the_run() {
    let model = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../models/face_landmarks_detector/face_landmarks_detector.onnx"),
    )
    .unwrap();
    let runtime = onnx_runtime(&library_path()).unwrap();
    let mut landmarker = Landmarker::new(runtime, &model).unwrap();
    landmarker.set_around_run(mark_run);
    let grey = uniform(128, (1280, 720));
    let crop = LandmarkCrop::new([640.0, 360.0], [400.0, 400.0], 0.3).unwrap();
    let mut out = [MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    }; MESH_POINTS];

    // Warm-up: the first run sizes whatever is lazily sized.
    landmarker
        .landmarks(&frame_at(&grey, 0), crop, &mut out)
        .unwrap();
    landmarker.frame_done();

    for millis in 1..=3 {
        let frame = frame_at(&grey, millis * 33);
        let [around, inside] = allocations_in(|| {
            assert!(landmarker.landmarks(&frame, crop, &mut out).is_ok());
            landmarker.frame_done();
        });
        assert_eq!(around, (0, 0), "landmarks outside the run");
        assert_eq!(inside, ORT_PER_LANDMARK_RUN, "the run");
    }
}

/// A detected track `id` with an upright box at `x`.
fn upright_track(id: u32, x: i32) -> FaceTrack {
    let point = |x, y| LandmarkPoint { x, y };
    let landmarks = FaceLandmarks {
        right_eye: point(x + 60, 380),
        left_eye: point(x + 140, 380),
        nose_tip: point(x + 100, 420),
        mouth_right: point(x + 70, 460),
        mouth_left: point(x + 130, 460),
    };
    let rect = PixelRect {
        x,
        y: 300,
        width: 200,
        height: 240,
    };
    FaceTrack::new(TrackId(id), rect, 0.9, Observation::Detected(landmarks)).unwrap()
}

/// 478 points of a face about (`x`, 400): a grid 200 px wide and high.
fn face_points(x: f32) -> [MeshPoint; MESH_POINTS] {
    let mut points = [MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    }; MESH_POINTS];
    for (k, p) in points.iter_mut().enumerate() {
        p.x = x - 100.0 + 200.0 * (k % 22) as f32 / 21.0;
        p.y = 300.0 + 200.0 * (k / 22) as f32 / 21.0;
    }
    points
}

/// The tracking with a scripted run in place of the model: every path of
/// `follow` and `clear` allocates nothing once the follower is made.
#[test]
fn landmark_tracking_does_not_allocate_outside_the_run() {
    let grey = uniform(128, (64, 64));
    let stamp = |generation: u64, millis: u64| -> FrameStamp {
        let time = CaptureTime::from_duration(std::time::Duration::from_millis(millis));
        grey.frame(fixed_generation(generation), millis, time)
            .stamp()
    };
    let (a, b) = (upright_track(1, 400), upright_track(2, 800));
    let (face_a, face_b) = (face_points(500.0), face_points(900.0));
    // The depth of point 0 jumping from -MAX to +MAX overflows the filter's
    // speed: the face restarts at the raw points.
    let (mut deep_a, mut high_a) = (face_a, face_a);
    deep_a[0].z = -f32::MAX;
    high_a[0].z = f32::MAX;
    let mut follower = LandmarkFollower::new();
    let mut out = [[face_a[0]; MESH_POINTS]; MAX_FOLLOWED];
    // Each frame: generation, time, targets, what the runs answer, and the
    // outcome expected.
    let frames: [(u64, u64, &[&FaceTrack], Run, Expect); 13] = [
        (1, 0, &[&a], Run::Present, Expect::Found),   // a new face
        (1, 33, &[&a], Run::Present, Expect::Found),  // tracked
        (1, 66, &[&a], Run::Lost, Expect::Lost),      // a loss
        (1, 99, &[&a], Run::Present, Expect::Found),  // a new start
        (2, 132, &[&a], Run::Present, Expect::Found), // a generation change
        (2, 165, &[&a, &b], Run::Present, Expect::Found), // two faces
        (2, 198, &[&b], Run::Present, Expect::Found), // a freed face
        (2, 231, &[&a, &a], Run::Present, Expect::Failed), // a repeated target
        (2, 264, &[&a, &b], Run::Fails, Expect::Failed), // a failed run
        (2, 297, &[&a], Run::Deep, Expect::Found),    // depth at -MAX
        (2, 330, &[&a], Run::High, Expect::Found),    // a non-finite restart
        (2, 363, &[&a], Run::Present, Expect::Found), // tracked after it
        (2, 396, &[&a, &b], Run::Present, Expect::Found), // after `clear`
    ];
    let [around, _] = allocations_in(|| {
        for (n, (generation, millis, targets, run, expect)) in frames.iter().enumerate() {
            if n == 12 {
                follower.clear();
            }
            let mut call = 0;
            let outcome = follower.follow(
                stamp(*generation, *millis),
                targets,
                |_, points| {
                    call += 1;
                    *points = match run {
                        Run::Deep => deep_a,
                        Run::High => high_a,
                        _ if call == 2 => face_b,
                        _ => face_a,
                    };
                    match run {
                        Run::Lost => Ok(-3.0),
                        Run::Fails => Err(garim_core::StageError {
                            stage: garim_core::Stage::Pose,
                            recovery: garim_core::Recovery::Retry,
                        }),
                        _ => Ok(3.0),
                    }
                },
                &mut out,
            );
            let found = match outcome {
                Err(_) => Expect::Failed,
                Ok([Some(Followed::NotPresent), _]) => Expect::Lost,
                Ok(_) => Expect::Found,
            };
            assert!(found == *expect, "frame {n}");
        }
    });
    assert_eq!(around, (0, 0), "the tracking");
}

/// The gate and its two measures, with the pose and the eye distances they
/// read, on a plausible face:
/// nothing is allocated (they are on the per-frame path of every face with
/// landmarks).
#[test]
fn the_gates_measures_allocate_nothing() {
    let size = garim_core::FrameSize::new(1280, 720).unwrap();
    let spec = FaceSpec {
        yaw: 25.0,
        pitch: -10.0,
        roll: 5.0,
        centre: [500.0, 300.0],
        eye_distance: 50.0,
    };
    let (points, track) = plausible_face(spec, size).unwrap();
    let [around, _] = allocations_in(|| {
        assert!(five_point_error(&track, &points).is_some());
        assert!(eye_distances(&track, &points).is_some());
        let pose = face_pose(&points, size).unwrap();
        assert!(yaw_against_ray(&pose).is_some());
        assert!(mask_ready(&track, &points, size).ready);
    });
    assert_eq!(around, (0, 0), "the gate and its measures");
}

/// The skin slope of a plausible face on a grey 720p frame allocates
/// nothing: it runs per frame for every face given landmarks.
#[test]
fn the_skin_slope_allocates_nothing() {
    let size = garim_core::FrameSize::new(1280, 720).unwrap();
    let spec = FaceSpec {
        yaw: 25.0,
        pitch: -10.0,
        roll: 5.0,
        centre: [500.0, 300.0],
        eye_distance: 50.0,
    };
    let (points, _) = plausible_face(spec, size).unwrap();
    let pose = face_pose(&points, size).unwrap();
    let grey = uniform(128, (1280, 720));
    let frame = frame_at(&grey, 0);
    let [around, _] = allocations_in(|| {
        assert!(skin_slope(&pose, &points, &frame).is_some());
    });
    assert_eq!(around, (0, 0), "the skin slope");
}

/// What the scripted run answers in a frame of the allocation test.
#[derive(Clone, Copy)]
enum Run {
    /// Present, with an ordinary face.
    Present,
    /// Not present.
    Lost,
    /// An error.
    Fails,
    /// Present, the depth of point 0 at -MAX.
    Deep,
    /// Present, the depth of point 0 at +MAX.
    High,
}

/// The outcome expected of a frame of the allocation test.
#[derive(Clone, Copy, PartialEq)]
enum Expect {
    /// `Ok`, landmarks for the first target.
    Found,
    /// `Ok`, `NotPresent` for the first target.
    Lost,
    /// `Err`.
    Failed,
}
