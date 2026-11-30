// SPDX-License-Identifier: GPL-3.0-or-later
//! `FrameCover::cover` allocates nothing once the cover exists, from the
//! first frame on, in every state and with every style.
//!
//! A small counting allocator local to this test binary (the test-only
//! exception in `rust.md`) counts the allocations and reallocations made on
//! this thread while it is armed. Every input is built before counting
//! starts, so only the code under test is counted.

#![expect(
    clippy::unwrap_used,
    reason = "test setup; a failed setup fails the test"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
use garim_core::{
    CaptureTime, CoverPlan, CoverRegion, CoverStyle, FaceLostSetting, FrameBuffer, FrameSize,
    PixelFormat, PixelRect, PolicyOutput, WholeFrameFill,
};
use garim_render::{Bgr, FrameCover, MosaicSize, RenderSettings};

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

/// Allocations made by `work` on this thread.
fn allocations_in(work: impl FnOnce()) -> usize {
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    ARMED.with(|armed| armed.set(true));
    work();
    ARMED.with(|armed| armed.set(false));
    ALLOCATIONS.load(Ordering::Relaxed) - before
}

fn settings(style: CoverStyle) -> RenderSettings {
    RenderSettings {
        style,
        colour: Bgr {
            blue: 0x21,
            green: 0x43,
            red: 0x65,
        },
        mosaic: MosaicSize::Fine,
    }
}

fn region(x: i32, y: i32, width: u32, height: u32) -> CoverRegion {
    let rect = PixelRect {
        x,
        y,
        width,
        height,
    };
    CoverRegion::new(rect, None, None).unwrap()
}

#[test]
fn the_counter_sees_an_allocation() {
    assert_eq!(allocations_in(|| drop(black_box(Box::new(7_u64)))), 1);
}

#[test]
fn cover_allocates_nothing_after_construction() {
    use FaceLostSetting::{ShowAsIs, StrongBlur, WholeFrameCover};
    let size = FrameSize::new(320, 180).unwrap();
    let camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    // 320x180 keeps the debug-build test fast; the blur's factor is 4 here,
    // so its downscale, passes and upscale all run, and no buffer depends on
    // the frame size after construction. One region inside, one cut by an
    // edge, one in a corner, two overlapping.
    let regions = [
        region(25, 25, 75, 90),
        region(275, 50, 75, 90),
        region(-12, -12, 50, 50),
        region(125, 75, 50, 50),
        region(150, 88, 50, 50),
    ];
    let policies = [
        PolicyOutput::Covered,
        PolicyOutput::Holding,
        PolicyOutput::FaceNotFound(StrongBlur),
        PolicyOutput::FaceNotFound(WholeFrameCover(WholeFrameFill::Solid)),
        PolicyOutput::FaceNotFound(WholeFrameCover(WholeFrameFill::Image)),
        PolicyOutput::FaceNotFound(ShowAsIs),
        PolicyOutput::NoPerson,
    ];
    let plans: Vec<CoverPlan> = policies
        .iter()
        .map(|policy| fake_plan(frame.stamp(), *policy, &regions))
        .collect();
    for style in [
        CoverStyle::WholeFace,
        CoverStyle::Mosaic,
        CoverStyle::Mask,
        CoverStyle::Emoji,
    ] {
        let mut cover = FrameCover::new(size, settings(style)).unwrap();
        for plan in &plans {
            let counted = allocations_in(|| {
                run_cover(&mut cover, frame, plan, out.frame_mut()).unwrap();
            });
            assert_eq!(counted, 0, "{style:?} {:?}", plan.policy());
        }
    }
}
