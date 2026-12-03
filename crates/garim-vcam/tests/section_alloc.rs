// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows transport's send path allocates nothing: a send while
//! feeding, a resend while feeding, and a `start` that is not due. A small
//! counting allocator local to this test binary (the test-only exception
//! in `rust.md`) counts the allocations made on this thread while it is
//! armed. The transport has no thread of its own; the reader watch's worker
//! is another thread.

#![cfg(windows)]
#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use garim_core::{FrameSize, OutputFrame, Recovery, StageError};
use garim_vcam::{SectionCamera, SendOutcome, VirtualCamera};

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

fn camera(tag: &str) -> SectionCamera {
    SectionCamera::with_tag(FrameSize::new(1280, 720).unwrap(), tag).unwrap()
}

fn tag(name: &str) -> String {
    format!("alloc{}.{name}", std::process::id())
}

fn send_neutral(camera: &mut SectionCamera) -> Result<SendOutcome, StageError> {
    camera.send_with(|loan| {
        let id = loan.id();
        OutputFrame::neutral(loan).publish(id).ok()
    })
}

#[test]
fn send_with_allocates_nothing_while_feeding() {
    let mut camera = camera(&tag("send"));
    camera.start().unwrap();
    // Warm-up: the first send writes the running state.
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    let mut outcomes = [Ok(SendOutcome::NothingToSend); 4];
    // Four sends: every slot is written at least once more.
    let allocations = allocations_in(|| {
        for outcome in &mut outcomes {
            *outcome = send_neutral(&mut camera);
        }
    });
    assert_eq!(outcomes, [Ok(SendOutcome::Sent); 4]);
    assert_eq!(allocations, 0);
}

#[test]
fn a_resend_while_feeding_allocates_nothing() {
    let mut camera = camera(&tag("resend"));
    camera.start().unwrap();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    // Warm-up, as for a send.
    assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
    let mut outcome = None;
    let allocations = allocations_in(|| outcome = Some(camera.resend()));
    assert_eq!(outcome, Some(Ok(SendOutcome::Sent)));
    assert_eq!(allocations, 0);
}

#[test]
fn a_start_that_is_not_due_allocates_nothing() {
    let tag = tag("start");
    let mut holder = camera(&tag);
    holder.start().unwrap();
    let mut refused = camera(&tag);
    let wait = Err(StageError {
        stage: garim_core::Stage::Output,
        recovery: Recovery::WaitForDevice,
    });
    // The first start is a real try, refused because `holder` has the names.
    assert_eq!(refused.start(), wait);
    let mut again = Ok(());
    let allocations = allocations_in(|| again = refused.start());
    assert_eq!(again, wait);
    assert_eq!(allocations, 0);
}
