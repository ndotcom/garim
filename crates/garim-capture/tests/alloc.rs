// SPDX-License-Identifier: GPL-3.0-or-later
//! After open, publishing, taking and dropping frames allocates nothing, for
//! every source layout. A small counting allocator local to this test binary
//! (the test-only exception in `rust.md`) counts the allocations made on
//! this thread while it is armed.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::num::NonZeroU8;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use garim_capture::fake::{FakeCapture, FakePicture, Layout, ProcessRing, ProcessTurns, open_fake};
use garim_core::{CaptureGeneration, CaptureTime, FrameBuffer, FrameSize, PixelFormat};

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
    unsafe fn alloc(&self, layout: AllocLayout) -> *mut u8 {
        count();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: AllocLayout) -> *mut u8 {
        count();
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: AllocLayout, new_size: usize) -> *mut u8 {
        count();
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: AllocLayout) {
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

fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

#[test]
fn steady_state_publishes_and_takes_without_allocating() {
    let output = size(640, 360);
    // Every layout uncropped, and NV12 cropped both ways from planes of the
    // minimum length, which takes the last-row-pair path.
    let cases = [
        FakePicture::marker(Layout::Nv12, output),
        FakePicture::marker(Layout::Uyvy, output),
        FakePicture::marker(Layout::Yuy2, output),
        FakePicture::marker(Layout::Bgra, output),
        FakePicture::marker(Layout::Nv12, size(960, 360)).padded(64),
        FakePicture::marker(Layout::Nv12, size(640, 480)).padded(64),
    ];
    for picture in &cases {
        let capture = FakeCapture::new();
        let two = NonZeroU8::MIN.saturating_add(1);
        let (mut camera, mut receivers) = open_fake(&capture, output, two).unwrap();
        let source = picture.picture();
        let mut time = 0;
        let mut frame = || {
            time += 33;
            camera.deliver(
                &source,
                CaptureTime::from_duration(Duration::from_millis(time)),
            );
            let first = receivers[0].next_frame(Duration::ZERO);
            let second = receivers[1].next_frame(Duration::ZERO);
            assert!(first.is_ok() && second.is_ok());
            drop((first, second));
        };
        frame();
        let counted = allocations_in(|| (0..100).for_each(|_| frame()));
        assert_eq!(counted, 0, "{source:?}");
    }
}

/// The capture process's ring (ADR-0032): the child's publish, and the
/// host's per-frame take (peek, copy into a pool slot, hand-off), with the
/// consumer's take and drop, allocate nothing.
#[test]
fn the_rings_publish_and_take_allocate_nothing() {
    let output = size(640, 360);
    let (mut ring, mut receiver) = ProcessRing::new(output).unwrap();
    let picture = FrameBuffer::new(PixelFormat::Bgra8, output).unwrap();
    let mut time = 0;
    let mut frame = || {
        time += 33;
        let at = CaptureTime::from_duration(Duration::from_millis(time));
        let frame = picture.frame(CaptureGeneration::next(), 0, at);
        assert!(ring.publish(&frame));
        assert!(ring.take(at));
        drop(receiver.next_frame(Duration::ZERO).unwrap());
    };
    frame();
    let counted = allocations_in(|| (0..100).for_each(|_| frame()));
    assert_eq!(counted, 0);
}

/// One whole turn of the capture process's reader thread per frame (its
/// look at its state, the wait, the record decoder on `FramePublished`,
/// the record's handling and the take into the pool), with the
/// consumer's take, allocates nothing. The child's side (the writer and
/// its record) runs outside the count.
#[test]
fn one_turn_of_the_capture_processs_reader_allocates_nothing() {
    let mut turns = ProcessTurns::new(size(640, 360)).unwrap();
    turns.child_publishes();
    assert!(turns.turn_and_take());
    let mut counted = 0;
    for _ in 0..100 {
        turns.child_publishes();
        counted += allocations_in(|| assert!(turns.turn_and_take()));
    }
    assert_eq!(counted, 0);
}
