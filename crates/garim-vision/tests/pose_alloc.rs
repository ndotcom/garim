// SPDX-License-Identifier: GPL-3.0-or-later
//! `face_pose`, its reprojection refinement included, allocates nothing.
//!
//! Its own test binary with its own counting allocator (the test-only
//! exception in `rust.md`): a binary has one global allocator, and
//! `tests/alloc.rs` holds the detector's. Allocations are counted only on
//! the thread that armed the counter, so the two tests here may run on
//! parallel threads.

#![expect(
    clippy::unwrap_used,
    reason = "fixture parsing outside the measured calls; a failed setup fails the test"
)]

#[expect(
    dead_code,
    reason = "this binary reads only the landmarks and the size of a fixture"
)]
mod pose_support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use garim_core::{FrameSize, MESH_POINTS, MeshPoint};
use garim_vision::{PoseError, eye_distance_px, face_pose};
use pose_support::{CENTRED, Fixture, OFF_AXIS, parse};

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    // `const` initialisation with no destructor: reading it never allocates.
    static ARMED: Cell<bool> = const { Cell::new(false) };
}

/// Counts every allocation and reallocation made on an armed thread.
struct Counting;

fn count() {
    if ARMED.with(Cell::get) {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    }
}

// SAFETY: every method forwards to `System` with the caller's arguments
// unchanged, so `System`'s contract is this allocator's; the counting
// touches only an atomic and a const thread-local, neither of which
// allocates or frees.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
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

/// Allocations made by `work` on this thread. Another armed thread's
/// allocations could add to the shared counter, so each test asserts that
/// none were made at all, which holds whichever thread made them.
fn allocations_in(work: impl FnOnce()) -> usize {
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    ARMED.with(|armed| armed.set(true));
    work();
    ARMED.with(|armed| armed.set(false));
    ALLOCATIONS.load(Ordering::Relaxed) - before
}

#[test]
fn face_pose_does_not_allocate() {
    let fixtures = parse(CENTRED);
    let mut fitted = 0;
    let allocated = allocations_in(|| {
        for f in &fixtures {
            fitted += usize::from(face_pose(&f.landmarks, f.size).is_ok());
        }
    });
    assert_eq!(fitted, fixtures.len());
    assert_eq!(allocated, 0);
}

#[test]
fn refinement_does_not_allocate() {
    // Faces 20 to 35 degrees off the axis: the refinement moves each pose by
    // many degrees, so its steps all run.
    let fixtures = parse(OFF_AXIS);
    let mut fitted = 0;
    let allocated = allocations_in(|| {
        for f in &fixtures {
            fitted += usize::from(face_pose(&f.landmarks, f.size).is_ok());
        }
    });
    assert_eq!(fitted, fixtures.len());
    assert_eq!(allocated, 0);
}

fn centred_row(id: &str) -> Fixture {
    parse(CENTRED).into_iter().find(|f| f.id == id).unwrap()
}

/// `landmarks` scaled by `k` about their first point.
fn scaled(landmarks: &[MeshPoint; MESH_POINTS], k: f32) -> [MeshPoint; MESH_POINTS] {
    let o = landmarks[0];
    landmarks.map(|p| MeshPoint {
        x: o.x + (p.x - o.x) * k,
        y: o.y + (p.y - o.y) * k,
        z: p.z * k,
    })
}

#[test]
fn face_pose_does_not_allocate_on_its_error_paths() {
    let f = centred_row("axis_007");
    let eyes = eye_distance_px(&f.landmarks).unwrap();
    let mut non_finite = f.landmarks;
    non_finite[0].x = f32::NAN;
    let too_small = scaled(&f.landmarks, 6.0 / eyes);
    // 13 px between the eyes in a 40000x40000 frame: within 1e-3 of it.
    let (huge_frame, compact) = (
        FrameSize::new(40_000, 40_000).unwrap(),
        scaled(&f.landmarks, 13.0 / eyes),
    );
    let negated = f.landmarks.map(|p| MeshPoint { z: -p.z, ..p });
    let cases = [
        (non_finite, f.size, PoseError::NonFiniteLandmark),
        (too_small, f.size, PoseError::Degenerate),
        (compact, huge_frame, PoseError::TooCompact),
        (negated, f.size, PoseError::Degenerate),
    ];
    let mut results = [Ok(()); 4];
    let allocated = allocations_in(|| {
        for (result, (landmarks, size, _)) in results.iter_mut().zip(&cases) {
            *result = face_pose(landmarks, *size).map(|_| ());
        }
    });
    assert_eq!(results, cases.map(|(_, _, error)| Err(error)));
    assert_eq!(allocated, 0);
}
