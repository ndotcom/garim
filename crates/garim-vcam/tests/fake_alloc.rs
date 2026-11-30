// SPDX-License-Identifier: GPL-3.0-or-later
//! A send on a `FakeCamera` built `with_ring`, with an observer attached,
//! allocates nothing, so allocation-counting tests of the frame path can
//! stand on it. A small counting allocator local to this test binary (the
//! test-only exception in `rust.md`) counts the allocations made on this
//! thread while it is armed.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use garim_core::test_support::{fake_plan, fixed_generation};
use garim_core::{
    CaptureTime, Cover, CoverInput, CoverPlan, FrameBuffer, FrameMut, FrameSize, PixelFormat,
    PolicyConfig, PolicyOutput, StageError, compose,
};
use garim_vcam::fake::FakeCamera;
use garim_vcam::{SendOutcome, VirtualCamera};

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

/// Fills the whole output with one byte, so each frame differs.
struct Fill(u8);

impl Cover for Fill {
    fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        out.plane_mut().0.fill(self.0);
        Ok(())
    }
}

/// Everything a send needs, made before the count is armed.
struct Shot {
    input: FrameBuffer,
    plan: CoverPlan,
    cover: Fill,
}

fn zero() -> CaptureTime {
    CaptureTime::from_duration(Duration::ZERO)
}

fn shot(value: u8) -> Shot {
    let input = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(6, 4).unwrap()).unwrap();
    let stamp = input.frame(fixed_generation(1), 0, zero()).stamp();
    Shot {
        plan: fake_plan(stamp, PolicyOutput::NoPerson, &[]),
        input,
        cover: Fill(value),
    }
}

fn take(camera: &mut FakeCamera, shot: &mut Shot) -> Result<SendOutcome, StageError> {
    let config = PolicyConfig::default();
    camera.send_with(|loan| {
        let id = loan.id();
        let input = shot.input.frame(fixed_generation(1), 0, zero());
        compose(input, &shot.plan, &config, &mut shot.cover, loan)
            .publish(id)
            .ok()
    })
}

#[test]
fn sending_with_an_observer_allocates_nothing() {
    let mut camera = FakeCamera::new(FrameSize::new(6, 4).unwrap())
        .unwrap()
        .with_ring(2);
    camera.start().unwrap();
    let observer = camera.observer();
    let [mut first, mut second, mut third] = [1, 2, 3].map(shot);
    // Warm-up: the first lock or notify may set the primitives up.
    assert_eq!(take(&mut camera, &mut first), Ok(SendOutcome::Sent));
    let mut outcomes = [Ok(SendOutcome::NothingToSend); 2];
    // Three sends into two slots: the second pass overwrites a slot.
    let allocations = allocations_in(|| {
        outcomes[0] = take(&mut camera, &mut second);
        outcomes[1] = take(&mut camera, &mut third);
    });
    assert_eq!(outcomes, [Ok(SendOutcome::Sent); 2]);
    assert_eq!(observer.sent(), 3);
    assert_eq!(allocations, 0);
}
