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
use garim_core::{MESH_POINTS, MeshPoint};
use garim_vision::hooks::Stages;
use garim_vision::runtime::onnx_runtime;
use garim_vision::{DetectionRule, FaceTracker, LandmarkCrop, Landmarker};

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
