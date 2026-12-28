// SPDX-License-Identifier: GPL-3.0-or-later
//! The transport against the real frameworks with no extension: a feeding
//! camera over a queue the test makes, whose samples the test dequeues
//! itself, and a lookup by a UID that cannot exist. No test starts a
//! stream on any device.
//!
//! The rows marked `#[ignore]` need the installed extension and run only
//! in a hands-on session with the maintainer
//! (`cargo nextest run -p garim-vcam --run-ignored only`). Besides what
//! each row asserts, the session checks by hand:
//! - the pool's growth while readers hold surfaces, and the copy figure for
//!   the output budget;
//! - that removals show as a falling queue count (otherwise the
//!   queue-altered proc is the fallback);
//! - whether removing a listener waits for a callback in flight, which the
//!   documentation does not settle: a `stop` during heavy property churn
//!   (readers joining and leaving, the device list changing) must return;
//! - that a stop while the extension consumes, repeated, neither crashes
//!   nor grows the process's memory.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use garim_core::test_support::{FakeCover, fake_plan, fixed_generation};
use garim_core::{
    CaptureTime, CoverPlan, FrameBuffer, FrameSize, OutputFrame, OutputLoan, PixelFormat,
    PolicyConfig, PolicyOutput, Published, Recovery, Stage, StageError, compose,
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use std::ffi::c_void;

use dispatch2::{DispatchQueue, DispatchRetained};
use objc2_core_media::{
    CMClock, CMSampleBuffer, CMSimpleQueue, CMVideoFormatDescriptionMatchesImageBuffer,
};
use objc2_core_media_io::{
    CMIOObjectPropertyAddress, CMIOObjectRemovePropertyListenerBlock,
    kCMIODevicePropertyDeviceIsAlive, kCMIOHardwarePropertyDevices, kCMIOObjectSystemObject,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferPool,
    CVPixelBufferUnlockBaseAddress, CVReturn, kCVPixelBufferHeightKey,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelBufferPoolAllocationThresholdKey, kCVPixelBufferWidthKey, kCVPixelFormatType_32ARGB,
    kCVPixelFormatType_32BGRA, kCVReturnSuccess, kCVReturnWouldExceedAllocationThreshold,
};

use self::seams::AfterLookup;
use super::device::{
    BACKSTOP, BAD_OBJECT, DeviceAfterRemoval, ListenerBlock, Listening, Reads, Watch, address,
    device_after_removal, find_device, read_device_after_removal, read_ids, read_u32, readers_for,
    readers_from, removal_went_with_the_device, take_object,
};
use super::reader_watch::{
    Follow, Following, STALE_AFTER, Shared, Supervisor, follow_garim_camera, tick_once,
};
use super::sink::{self, HEIGHT, Locked, Output, ROW, WIDTH};
use super::{Feed, SinkCamera};
use crate::camera::{ReaderCount, SendOutcome, SessionState, Signals, VirtualCamera, Written};

// --- the counting allocator: `rust.md` allows test code a counting
// `GlobalAlloc` (approved by the maintainer on 2026-11-30) --------------

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    // `const` initialisation with no destructor: reading it never allocates.
    static ARMED: Cell<bool> = const { Cell::new(false) };
}

struct Counting;

fn count_one() {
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
        count_one();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_one();
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_one();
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

// --- seams the send path calls in test builds ----------------------------

/// Thread-local, so tests on other threads of `cargo test` do not see
/// each other's settings.
pub(super) mod seams {
    use std::cell::Cell;
    use std::sync::Arc;

    use objc2_core_media::CMSimpleQueue;

    use super::super::device::{Failed, Watch};
    use super::super::{Feed, Refused};
    use crate::camera::Signals;

    /// What the next start does right after its device lookup.
    #[derive(Clone, Copy)]
    pub(super) enum AfterLookup {
        /// Goes on as without the seam.
        GoOn,
        /// Fails as a later system call of the try would (the stream start
        /// of a device that is listed but will not start), whether or not
        /// the device was found.
        Fail,
        /// Opens a feed over a queue the seam makes, with no Core Media I/O:
        /// a start that succeeds.
        Open,
    }

    /// The failure [`AfterLookup::Fail`] gives.
    pub(super) const FAILED: Failed = Failed {
        what: "the sink stream could not be started",
        status: -1,
    };

    thread_local! {
        pub(super) static AFTER_LOOKUP: Cell<AfterLookup> = const { Cell::new(AfterLookup::GoOn) };
        /// Makes the next copy write the marker over half the region, then
        /// panic: a copy that dies half-way.
        pub(super) static PANIC_MID_COPY: Cell<bool> = const { Cell::new(false) };
        /// Makes the next send dequeue and release one sample right after
        /// its enqueue, as a consumer that takes it at once.
        pub(super) static DEQUEUE_AFTER_ENQUEUE: Cell<bool> = const { Cell::new(false) };
        /// Makes the next feed tear-down treat its stream stop as failed.
        pub(super) static STOP_FAILS: Cell<bool> = const { Cell::new(false) };
    }

    /// What [`AFTER_LOOKUP`] scripted for this start, which then goes back
    /// to [`AfterLookup::GoOn`]; `None` to go on.
    pub(in crate::macos) fn after_lookup(signals: &Signals) -> Option<Result<Feed, Refused>> {
        match AFTER_LOOKUP.with(|next| next.replace(AfterLookup::GoOn)) {
            AfterLookup::GoOn => None,
            AfterLookup::Fail => Some(Err(Refused::Call(FAILED))),
            AfterLookup::Open => Some(Ok(Feed {
                queue: super::queue(4),
                watch: Arc::new(Watch::new(signals.clone(), None)),
                listening: None,
                stream: None,
            })),
        }
    }

    pub(in crate::macos) fn stop_fails() -> bool {
        STOP_FAILS.with(|armed| armed.replace(false))
    }

    pub(in crate::macos) fn before_copy(region: &mut [u8]) {
        if PANIC_MID_COPY.with(|armed| armed.replace(false)) {
            let half = region.len() / 2;
            region[..half].fill(super::MARKER);
            panic!("the copy died half-way");
        }
    }

    pub(in crate::macos) fn after_enqueue(queue: &CMSimpleQueue) {
        if DEQUEUE_AFTER_ENQUEUE.with(|armed| armed.replace(false)) {
            drop(super::dequeue_from(queue));
        }
    }
}

// --- helpers -------------------------------------------------------------

const MARKER: u8 = 0x5A;
const SECOND: u64 = 1_000_000_000;

const RETRY: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Retry,
};
const WAIT_FOR_DEVICE: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::WaitForDevice,
};
const WRONG_SLOT: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};
const RESTART: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Restart,
};

thread_local! {
    static NOW: Cell<u64> = const { Cell::new(0) };
}

/// The time source of test cameras: what `set_now` set on this thread.
fn test_now(_: &CMClock) -> u64 {
    NOW.with(Cell::get)
}

fn set_now(nanos: u64) {
    NOW.with(|now| now.set(nanos));
}

/// Now on the host clock, for tests that compare with it.
fn host_now() -> u64 {
    sink::host_now(&sink::host_clock())
}

/// A UID no device has: Garim Camera's is a UUID, this is not one.
fn no_such_uid() -> String {
    format!("garim-test-{:x}-{}", host_now(), std::process::id())
}

impl SinkCamera {
    /// A feeding camera over `queue`, with its device present and no Core
    /// Media I/O: the test is the consumer.
    fn with_test_queue(
        queue: CFRetained<CMSimpleQueue>,
        output: Output,
        now: fn(&CMClock) -> u64,
    ) -> SinkCamera {
        let mut camera = SinkCamera::build(no_such_uid(), output, now).unwrap();
        camera.feed = Some(Feed {
            queue,
            watch: Arc::new(Watch::new(camera.signals.clone(), None)),
            listening: None,
            stream: None,
        });
        camera
    }

    fn queue(&self) -> &CMSimpleQueue {
        &self.feed.as_ref().unwrap().queue
    }

    fn watch(&self) -> &Watch {
        &self.feed.as_ref().unwrap().watch
    }
}

fn queue(capacity: i32) -> CFRetained<CMSimpleQueue> {
    let mut queue: *mut CMSimpleQueue = ptr::null_mut();
    // SAFETY: `queue` is a writable local.
    let status = unsafe { CMSimpleQueue::create(None, capacity, NonNull::from(&mut queue)) };
    assert_eq!(status, 0);
    // SAFETY: a +1 queue, owned here once.
    unsafe { CFRetained::from_raw(NonNull::new(queue).unwrap()) }
}

fn camera_with(capacity: i32, output: Output) -> SinkCamera {
    SinkCamera::with_test_queue(queue(capacity), output, test_now)
}

fn camera() -> SinkCamera {
    camera_with(4, Output::new().unwrap())
}

fn output_of(width: usize, height: usize, pixel_format: u32) -> Output {
    Output::with_pool(sink::pool(width, height, pixel_format, None).unwrap()).unwrap()
}

fn wrong_size_output() -> Output {
    output_of(640, 480, kCVPixelFormatType_32BGRA)
}

fn dequeue_from(queue: &CMSimpleQueue) -> Option<CFRetained<CMSampleBuffer>> {
    // SAFETY: the queue is live; its elements are +1 samples a camera
    // enqueued, each now owned here once.
    unsafe {
        let element = queue.dequeue();
        NonNull::new(element.cast_mut().cast::<CMSampleBuffer>()).map(|p| CFRetained::from_raw(p))
    }
}

fn dequeue(camera: &SinkCamera) -> CFRetained<CMSampleBuffer> {
    dequeue_from(camera.queue()).unwrap()
}

fn image_of(sample: &CMSampleBuffer) -> CFRetained<CVPixelBuffer> {
    // SAFETY: a live sample made over an image buffer.
    unsafe { sample.image_buffer() }.unwrap()
}

/// A copy of what a reader of `buffer` sees: `bytes_per_row * 720` bytes,
/// the stride and the base address (compared, never printed).
fn read_back(buffer: &CVPixelBuffer) -> (Vec<u8>, usize, usize) {
    // SAFETY: the buffer is live; the read-only lock is paired below.
    let status = unsafe { CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
    assert_eq!(status, kCVReturnSuccess);
    let stride = CVPixelBufferGetBytesPerRow(buffer);
    let base = CVPixelBufferGetBaseAddress(buffer).cast::<u8>();
    // SAFETY: locked, and the transport checked `stride * 720` lies within
    // the data before writing it.
    let bytes = unsafe { std::slice::from_raw_parts(base, stride * HEIGHT) }.to_vec();
    // SAFETY: pairs the read-only lock above.
    unsafe { CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
    (bytes, stride, base as usize)
}

/// Fills a fresh buffer of `pool` with `value` and returns it to the pool;
/// its base address.
fn dirty_one_buffer(pool: &CVPixelBufferPool, value: u8) -> usize {
    let mut buffer: *mut CVPixelBuffer = ptr::null_mut();
    // SAFETY: the pool is live and `buffer` a writable local.
    let status =
        unsafe { CVPixelBufferPool::create_pixel_buffer(None, pool, NonNull::from(&mut buffer)) };
    assert_eq!(status, kCVReturnSuccess);
    // SAFETY: a +1 buffer, owned here once.
    let buffer = unsafe { CFRetained::from_raw(NonNull::new(buffer).unwrap()) };
    // SAFETY: the buffer is live; the lock is paired below.
    let status = unsafe { CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags(0)) };
    assert_eq!(status, kCVReturnSuccess);
    let base = CVPixelBufferGetBaseAddress(&buffer).cast::<u8>();
    let len = CVPixelBufferGetBytesPerRow(&buffer) * CVPixelBufferGetHeight(&buffer);
    // SAFETY: locked for writing; the region is the buffer's rows.
    unsafe { std::slice::from_raw_parts_mut(base, len) }.fill(value);
    // SAFETY: pairs the lock above.
    unsafe { CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags(0)) };
    base as usize
}

/// Whether `pool` may make one more buffer while it may hold only one.
fn one_more_buffer(pool: &CVPixelBufferPool) -> CVReturn {
    let one = CFNumber::new_i32(1);
    // SAFETY: a Core Video constant key.
    let key = unsafe { kCVPixelBufferPoolAllocationThresholdKey };
    let aux = CFDictionary::<CFString, CFNumber>::from_slices(&[key], &[&one]);
    let mut buffer: *mut CVPixelBuffer = ptr::null_mut();
    // SAFETY: the pool is live, the dictionary holds a `CFNumber` under a
    // `CFString` key and `buffer` is a writable local.
    let status = unsafe {
        CVPixelBufferPool::create_pixel_buffer_with_aux_attributes(
            None,
            pool,
            Some(aux.as_opaque()),
            NonNull::from(&mut buffer),
        )
    };
    if let Some(made) = NonNull::new(buffer) {
        // SAFETY: a +1 buffer, released here once.
        drop(unsafe { CFRetained::from_raw(made) });
    }
    status
}

/// A camera picture and a `NoPerson` plan for it, so `compose` runs the
/// marker cover.
struct Scene {
    input: FrameBuffer,
    plan: CoverPlan,
    cover: FakeCover,
}

fn scene() -> Scene {
    let size = FrameSize::new(WIDTH as u32, HEIGHT as u32).unwrap();
    let mut input = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    input.frame_mut().plane_mut().0.fill(0x11);
    let stamp = input.frame(fixed_generation(1), 0, at_zero()).stamp();
    let plan = fake_plan(stamp, PolicyOutput::NoPerson, &[]);
    Scene {
        input,
        plan,
        cover: FakeCover::marker(),
    }
}

fn at_zero() -> CaptureTime {
    CaptureTime::from_duration(Duration::ZERO)
}

impl Scene {
    fn compose<'a>(&mut self, loan: OutputLoan<'a>) -> OutputFrame<'a> {
        let input = self.input.frame(fixed_generation(1), 0, at_zero());
        compose(
            input,
            &self.plan,
            &PolicyConfig::default(),
            &mut self.cover,
            loan,
        )
    }
}

/// Publishes what `make_frame` composed; the proof's bytes and their
/// address range (compared, never printed).
fn send(
    camera: &mut SinkCamera,
    make_frame: impl for<'a> FnOnce(OutputLoan<'a>) -> OutputFrame<'a>,
) -> (Result<SendOutcome, StageError>, Vec<u8>, Range<usize>) {
    let (mut recorded, mut range) = (Vec::new(), 0..0);
    let outcome = camera.send_with(|loan| {
        let id = loan.id();
        let proof = make_frame(loan).publish(id).ok()?;
        recorded = proof.bytes().to_vec();
        let bytes = proof.bytes().as_ptr_range();
        range = bytes.start as usize..bytes.end as usize;
        Some(proof)
    });
    (outcome, recorded, range)
}

/// `OutputFrame::neutral` as a function general over the loan's lifetime.
fn neutral(loan: OutputLoan<'_>) -> OutputFrame<'_> {
    OutputFrame::neutral(loan)
}

fn send_neutral(camera: &mut SinkCamera) -> (Result<SendOutcome, StageError>, Vec<u8>) {
    let (outcome, bytes, _) = send(camera, neutral);
    (outcome, bytes)
}

/// The neutral frame, recording nothing: allocates nothing itself.
fn send_neutral_quietly(camera: &mut SinkCamera) -> Result<SendOutcome, StageError> {
    camera.send_with(|loan| {
        let id = loan.id();
        OutputFrame::neutral(loan).publish(id).ok()
    })
}

/// A proof made from a leaked buffer, not from the lent one.
fn send_foreign(camera: &mut SinkCamera) -> Result<SendOutcome, StageError> {
    let size = FrameSize::new(WIDTH as u32, HEIGHT as u32).unwrap();
    let other: &'static mut FrameBuffer = Box::leak(Box::new(
        FrameBuffer::new(PixelFormat::Bgra8, size).unwrap(),
    ));
    camera.send_with(move |_| {
        let foreign = OutputLoan::new(other.frame_mut());
        let id = foreign.id();
        OutputFrame::neutral(foreign).publish(id).ok()
    })
}

/// The picture rows equal `picture` and every padding byte is zero.
fn assert_rows_and_zero_padding(seen: &[u8], stride: usize, picture: &[u8]) {
    assert_eq!(picture.len(), ROW * HEIGHT);
    for (y, row) in seen.chunks_exact(stride).enumerate() {
        assert!(
            row[..ROW] == picture[y * ROW..(y + 1) * ROW],
            "row {y} differs"
        );
        assert!(
            row[ROW..].iter().all(|&b| b == 0),
            "padding of row {y} is not zero"
        );
    }
}

fn queue_is_empty(camera: &SinkCamera) -> bool {
    sink::count(camera.queue()) == 0
}

// --- where the bytes go ---------------------------------------------------

#[test]
fn the_enqueued_image_buffer_comes_from_the_pool() {
    let mut camera = camera();
    assert_eq!(send_neutral(&mut camera).0, Ok(SendOutcome::Sent));
    let attributes = camera.output.pool().pixel_buffer_attributes().unwrap();
    // SAFETY: Core Video's pixel buffer attributes have `CFString` keys.
    let attributes = unsafe { attributes.cast_unchecked::<CFString, CFType>() };
    // SAFETY: Core Video's constant keys.
    let (width, height, format, surface) = unsafe {
        (
            kCVPixelBufferWidthKey,
            kCVPixelBufferHeightKey,
            kCVPixelBufferPixelFormatTypeKey,
            kCVPixelBufferIOSurfacePropertiesKey,
        )
    };
    assert!(attributes.contains_key(surface));
    let number = |key| attributes.get(key)?.downcast::<CFNumber>().ok()?.as_i64();
    let sample = dequeue(&camera);
    let image = image_of(&sample);
    assert_eq!(number(width), Some(CVPixelBufferGetWidth(&image) as i64));
    assert_eq!(number(height), Some(CVPixelBufferGetHeight(&image) as i64));
    assert_eq!(
        number(format),
        Some(i64::from(CVPixelBufferGetPixelFormatType(&image)))
    );
    // The pool holds one buffer, the sample's: it cannot make a second
    // under a threshold of one until the sample is released.
    let pool = camera.output.pool();
    assert_eq!(
        one_more_buffer(pool),
        kCVReturnWouldExceedAllocationThreshold
    );
    drop((image, sample));
    assert_eq!(one_more_buffer(pool), kCVReturnSuccess);
}

#[test]
fn the_enqueued_buffer_lies_outside_the_staging_range() {
    let mut camera = camera();
    let (outcome, _, staging) = send(&mut camera, neutral);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    let (bytes, _, base) = read_back(&image_of(&dequeue(&camera)));
    let driver = base..base + bytes.len();
    assert!(staging.end <= driver.start || driver.end <= staging.start);
}

#[test]
fn the_enqueued_bytes_equal_the_proofs_bytes_after_compose() {
    let (mut camera, mut scene) = (camera(), scene());
    let (outcome, recorded, _) = send(&mut camera, |loan| scene.compose(loan));
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert_eq!(scene.cover.calls(), 1);
    assert!(recorded.contains(&MARKER));
    let (seen, stride, _) = read_back(&image_of(&dequeue(&camera)));
    assert_rows_and_zero_padding(&seen, stride, &recorded);
}

#[test]
fn the_enqueued_bytes_equal_the_proofs_bytes_after_the_neutral_frame() {
    let mut camera = camera();
    let (outcome, recorded) = send_neutral(&mut camera);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert_eq!(&recorded[..4], [0x80, 0x80, 0x80, 0xFF]);
    let (seen, stride, _) = read_back(&image_of(&dequeue(&camera)));
    assert_rows_and_zero_padding(&seen, stride, &recorded);
}

#[test]
fn padding_of_a_padded_pool_buffer_is_zeroed() {
    // Rows aligned to 3072 bytes: 5120 rounds up to 6144.
    let output = Output::with_pool(
        sink::pool(WIDTH, HEIGHT, kCVPixelFormatType_32BGRA, Some(3072)).unwrap(),
    )
    .unwrap();
    let dirtied = dirty_one_buffer(output.pool(), 0xAA);
    let mut camera = camera_with(4, output);
    let (outcome, recorded) = send_neutral(&mut camera);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    let (seen, stride, base) = read_back(&image_of(&dequeue(&camera)));
    assert!(stride > ROW, "the pool ignored the row alignment");
    assert_eq!(base, dirtied, "the pool did not recycle the dirtied buffer");
    assert_rows_and_zero_padding(&seen, stride, &recorded);
}

#[test]
fn the_sample_matches_the_streams_plain_format() {
    let mut camera = camera();
    assert_eq!(send_neutral(&mut camera).0, Ok(SendOutcome::Sent));
    let image = image_of(&dequeue(&camera));
    // SAFETY: both objects are live.
    let matches =
        unsafe { CMVideoFormatDescriptionMatchesImageBuffer(camera.output.format(), &image) };
    assert!(matches);
}

/// With `contract_the_presentation_time_is_host_clock_nanoseconds`, tells a
/// wrong `sink::host_now` from a wrong clock wired in `SinkCamera::new`.
#[test]
fn the_presentation_time_is_host_time_at_enqueue() {
    let mut camera = SinkCamera::with_test_queue(queue(4), Output::new().unwrap(), sink::host_now);
    let before = system_host_nanos();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    let after = system_host_nanos();
    let stamp = stamp_of(&dequeue(&camera));
    assert!(
        (before..=after).contains(&stamp),
        "{before} {stamp} {after}"
    );
}

// --- what is not sent -----------------------------------------------------

#[test]
fn a_full_queue_drops_and_takes_no_pool_buffer() {
    let full = queue(1);
    let mut first = SinkCamera::with_test_queue(full.clone(), Output::new().unwrap(), test_now);
    assert_eq!(send_neutral_quietly(&mut first), Ok(SendOutcome::Sent));
    assert_eq!(send_neutral_quietly(&mut first), Ok(SendOutcome::Dropped));
    // A camera over the same full queue whose pool gives only wrong-sized
    // buffers: taking one would fail with `Retry`, so `Dropped` shows no
    // buffer was taken.
    let mut second = SinkCamera::with_test_queue(full, wrong_size_output(), test_now);
    assert_eq!(send_neutral_quietly(&mut second), Ok(SendOutcome::Dropped));
    assert_eq!(sink::count(first.queue()), 1);
}

#[test]
fn a_pool_buffer_of_the_wrong_size_is_not_sent() {
    let shapes = [
        (640, 480, kCVPixelFormatType_32BGRA),
        (1920, 1080, kCVPixelFormatType_32BGRA),
        (WIDTH, HEIGHT, kCVPixelFormatType_32ARGB),
    ];
    for (width, height, format) in shapes {
        let mut camera = camera_with(4, output_of(width, height, format));
        assert_eq!(
            send_neutral_quietly(&mut camera),
            Err(RETRY),
            "{width}x{height}"
        );
        assert!(queue_is_empty(&camera));
    }
}

/// Core Media also refuses a sample whose buffer does not match the
/// description, so the send above would fail without the transport's own
/// check; this proves the check itself, before any byte is written.
#[test]
fn a_buffer_of_another_shape_is_refused_before_the_copy() {
    let shapes = [
        (WIDTH, HEIGHT, kCVPixelFormatType_32BGRA, Ok(())),
        (1920, 1080, kCVPixelFormatType_32BGRA, Err(RETRY)),
        (WIDTH, 1080, kCVPixelFormatType_32BGRA, Err(RETRY)),
        (WIDTH, HEIGHT, kCVPixelFormatType_32ARGB, Err(RETRY)),
    ];
    for (width, height, format, expected) in shapes {
        let buffer = output_of(width, height, format).take_buffer().unwrap();
        let locked = Locked::new(&buffer).map(drop);
        assert_eq!(locked, expected, "{width}x{height} {format:x}");
    }
}

#[test]
fn a_panic_mid_copy_enqueues_nothing_and_the_next_send_succeeds() {
    let mut camera = camera();
    seams::PANIC_MID_COPY.with(|armed| armed.set(true));
    let unwound = catch_unwind(AssertUnwindSafe(|| send_neutral_quietly(&mut camera)));
    assert!(unwound.is_err());
    assert!(queue_is_empty(&camera));
    let (outcome, recorded) = send_neutral(&mut camera);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    let (seen, stride, _) = read_back(&image_of(&dequeue(&camera)));
    assert!(!seen.contains(&MARKER));
    assert_rows_and_zero_padding(&seen, stride, &recorded);
}

#[test]
fn a_dropped_loan_sends_nothing() {
    let mut camera = camera();
    assert_eq!(camera.send_with(|_| None), Ok(SendOutcome::NothingToSend));
    assert!(queue_is_empty(&camera));
}

#[test]
fn a_closure_returning_none_sends_nothing() {
    let mut camera = camera();
    let outcome = camera.send_with(|loan| {
        let id = loan.id();
        let _ = OutputFrame::neutral(loan).publish(id);
        None
    });
    assert_eq!(outcome, Ok(SendOutcome::NothingToSend));
    assert!(queue_is_empty(&camera));
}

#[test]
fn a_proof_from_another_buffer_is_refused_and_nothing_is_sent() {
    let mut camera = camera();
    assert_eq!(send_foreign(&mut camera), Err(WRONG_SLOT));
    assert!(queue_is_empty(&camera));
}

#[test]
fn a_proof_from_another_buffer_is_refused_even_when_not_feeding() {
    let mut camera = SinkCamera::build(no_such_uid(), Output::new().unwrap(), test_now).unwrap();
    assert_eq!(send_foreign(&mut camera), Err(WRONG_SLOT));
}

#[test]
fn a_panic_in_the_closure_enqueues_nothing_and_leaves_the_camera_usable() {
    let mut camera = camera();
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        camera.send_with(|_| -> Option<Published<'_>> { panic!("cover panicked") })
    }));
    assert!(unwound.is_err());
    assert!(queue_is_empty(&camera));
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
}

#[test]
fn the_closure_runs_once_when_not_feeding() {
    let mut camera = SinkCamera::build(no_such_uid(), Output::new().unwrap(), test_now).unwrap();
    let mut calls = 0;
    let outcome = camera.send_with(|loan| {
        calls += 1;
        let id = loan.id();
        OutputFrame::neutral(loan).publish(id).ok()
    });
    assert_eq!(outcome, Ok(SendOutcome::NotFeeding));
    assert_eq!(calls, 1);
}

// --- ownership -------------------------------------------------------------

#[test]
fn a_dequeue_between_two_sends_is_a_removal() {
    set_now(0);
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    drop(dequeue(&camera));
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(camera.signals().session(), SessionState::Owner);
}

#[test]
fn a_dequeue_right_after_the_enqueue_is_a_removal() {
    set_now(0);
    let mut camera = camera();
    seams::DEQUEUE_AFTER_ENQUEUE.with(|armed| armed.set(true));
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    assert!(queue_is_empty(&camera));
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(camera.signals().session(), SessionState::Owner);
}

#[test]
fn a_full_queue_for_the_window_with_readers_is_not_owner() {
    let mut camera = camera_with(1, Output::new().unwrap());
    camera.signals.set_readers(ReaderCount::Known(1));
    set_now(0);
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    set_now(SECOND);
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Dropped));
    assert_eq!(camera.signals().session(), SessionState::Unknown);
    set_now(2 * SECOND);
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Dropped));
    assert_eq!(camera.signals().session(), SessionState::NotOwner);
}

#[test]
fn a_device_gone_sets_driver_absent() {
    set_now(0);
    let mut camera = camera_with(1, Output::new().unwrap());
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    camera.watch().set_present(false);
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Dropped));
    assert_eq!(camera.signals().session(), SessionState::DriverAbsent);
    drop(dequeue(&camera));
    camera.signals.set_session(SessionState::Unknown);
    assert_eq!(send_neutral_quietly(&mut camera), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.signals().session(), SessionState::DriverAbsent);
    assert!(queue_is_empty(&camera));
}

// --- the reader count ------------------------------------------------------

#[test]
fn a_gclc_value_that_is_not_a_short_string_is_unknown() {
    let string = |text: &str| Some(CFRetained::<CFType>::from(CFString::from_str(text)));
    assert_eq!(readers_from(string("3")), ReaderCount::Known(3));
    assert_eq!(readers_from(None), ReaderCount::Unknown);
    let number = CFRetained::<CFType>::from(CFNumber::new_i32(3));
    assert_eq!(readers_from(Some(number)), ReaderCount::Unknown);
    assert_eq!(readers_from(string("00000000003")), ReaderCount::Unknown);
    assert_eq!(readers_from(string("")), ReaderCount::Unknown);
    assert_eq!(readers_from(string("١")), ReaderCount::Unknown);
}

// --- start and stop --------------------------------------------------------

fn stopped_camera() -> SinkCamera {
    SinkCamera::build(no_such_uid(), Output::new().unwrap(), test_now).unwrap()
}

fn after_lookup(next: AfterLookup) {
    seams::AFTER_LOOKUP.with(|armed| armed.set(next));
}

fn session_writes(written: &[Written]) -> Vec<SessionState> {
    written
        .iter()
        .filter_map(|write| match write {
            Written::Session(state) => Some(*state),
            Written::Readers(_) => None,
        })
        .collect()
}

#[test]
fn a_new_camera_is_not_started() {
    let camera = stopped_camera();
    assert_eq!(camera.signals().session(), SessionState::NotStarted);
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
}

#[test]
fn an_absent_device_says_driver_absent_and_zero_readers() {
    let mut camera = stopped_camera();
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(
        camera.signals.take_written(),
        [
            Written::Session(SessionState::NotFeeding),
            Written::Session(SessionState::DriverAbsent),
            Written::Readers(ReaderCount::Known(0)),
        ]
    );
    assert!(camera.feed.is_none());
    assert_eq!(
        send_neutral_quietly(&mut camera),
        Ok(SendOutcome::NotFeeding)
    );
    camera.stop();
    assert!(camera.feed.is_none());
}

#[test]
fn start_while_feeding_a_present_device_does_nothing() {
    let mut camera = camera();
    let before = NonNull::from(camera.queue());
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(NonNull::from(camera.queue()), before);
}

#[test]
fn start_after_the_device_went_looks_it_up_again() {
    let mut camera = camera();
    camera.watch().set_present(false);
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert!(camera.feed.is_none());
    assert_eq!(camera.signals().session(), SessionState::DriverAbsent);
}

#[test]
fn stop_drains_the_queue() {
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(
        one_more_buffer(camera.output.pool()),
        kCVReturnWouldExceedAllocationThreshold
    );
    camera.stop();
    assert_eq!(one_more_buffer(camera.output.pool()), kCVReturnSuccess);
}

#[test]
fn a_failed_stop_leaves_the_queue_undrained() {
    let shared = queue(4);
    let mut camera = SinkCamera::with_test_queue(shared.clone(), Output::new().unwrap(), test_now);
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    seams::STOP_FAILS.with(|armed| armed.set(true));
    camera.stop();
    assert_eq!(sink::count(&shared), 1);
    assert_eq!(sink::drain(&shared), 1);
}

#[test]
fn a_refused_enqueue_releases_the_sample() {
    let mut first = camera_with(1, Output::new().unwrap());
    assert_eq!(send_neutral_quietly(&mut first), Ok(SendOutcome::Sent));
    let output = Output::new().unwrap();
    let buffer = output.take_buffer().unwrap();
    let sample = output.sample(Locked::new(&buffer).unwrap().unlock().unwrap(), 0);
    drop(buffer);
    let enqueued = sink::enqueue(first.queue(), sample.unwrap());
    assert_eq!(enqueued, Ok(SendOutcome::Dropped));
    assert_eq!(one_more_buffer(output.pool()), kCVReturnSuccess);
}

#[test]
fn dropping_the_listeners_removes_them() {
    let watch = Arc::new(Watch::new(Signals::new(), None));
    let devices = [(kCMIOObjectSystemObject, kCMIOHardwarePropertyDevices)];
    let listening = Listening::over(&watch, &devices, Reads::OnItsQueue).unwrap();
    // The test, the listening, its block and the pending backstop tick.
    assert_eq!(Arc::strong_count(&watch), 4);
    drop(listening);
    // Only the test and the backstop tick, which drops its own when it
    // fires and finds the watch closed.
    assert!(Arc::strong_count(&watch) <= 2);
}

#[test]
fn dropping_listeners_that_were_removed_logs_nothing() {
    let watch = Arc::new(Watch::new(Signals::new(), None));
    let devices = [(kCMIOObjectSystemObject, kCMIOHardwarePropertyDevices)];
    let listening = Listening::over(&watch, &devices, Reads::OnItsQueue).unwrap();
    // The removals and their lines run on the dropping thread, before the
    // queue is closed, so the recorder on this thread sees them at DEBUG.
    let lines = super::setup::tests::log_record::logged(|| drop(listening));
    // A removal that succeeded is no event at all: neither the warning nor
    // the quiet line for a device that went.
    for (_, text) in &lines {
        assert_ne!(text, "a Core Media I/O listener could not be removed");
        assert_ne!(text, "a Core Media I/O listener went with its device");
    }
}

fn never_asked() -> bool {
    panic!("the identifier was read when it need not be")
}

fn never_read() -> DeviceAfterRemoval {
    panic!("the device list was read when it need not be")
}

#[test]
fn an_unreadable_device_list_says_unreadable() {
    assert_eq!(
        device_after_removal(None, 8, never_asked),
        DeviceAfterRemoval::Unreadable
    );
}

#[test]
fn an_id_missing_from_the_list_is_absent() {
    assert_eq!(
        device_after_removal(Some(&[]), 8, never_asked),
        DeviceAfterRemoval::Absent
    );
    assert_eq!(
        device_after_removal(Some(&[7, 9]), 8, never_asked),
        DeviceAfterRemoval::Absent
    );
}

#[test]
fn a_listed_id_that_answers_is_listed_answering() {
    assert_eq!(
        device_after_removal(Some(&[7, 8, 9]), 8, || true),
        DeviceAfterRemoval::ListedAnswering
    );
}

#[test]
fn a_listed_id_that_does_not_answer_is_listed_silent() {
    assert_eq!(
        device_after_removal(Some(&[7, 8, 9]), 8, || false),
        DeviceAfterRemoval::ListedSilent
    );
}

#[test]
fn bad_object_on_an_absent_device_went_with_the_device() {
    assert!(removal_went_with_the_device(8, BAD_OBJECT, || {
        DeviceAfterRemoval::Absent
    }));
}

#[test]
fn bad_object_on_a_listed_device_that_no_longer_answers_went_with_the_device() {
    assert!(removal_went_with_the_device(8, BAD_OBJECT, || {
        DeviceAfterRemoval::ListedSilent
    }));
}

#[test]
fn bad_object_with_the_list_unreadable_stays_a_warning() {
    assert!(!removal_went_with_the_device(8, BAD_OBJECT, || {
        DeviceAfterRemoval::Unreadable
    }));
}

#[test]
fn bad_object_on_a_device_that_still_answers_stays_a_warning() {
    assert!(!removal_went_with_the_device(8, BAD_OBJECT, || {
        DeviceAfterRemoval::ListedAnswering
    }));
}

#[test]
fn bad_object_on_the_system_object_stays_a_warning_and_reads_nothing() {
    assert!(!removal_went_with_the_device(
        kCMIOObjectSystemObject,
        BAD_OBJECT,
        never_read
    ));
}

#[test]
fn another_status_stays_a_warning_and_reads_nothing() {
    let bad_device = i32::from_be_bytes(*b"!dev");
    for status in [0, -1, bad_device, 1] {
        assert!(
            !removal_went_with_the_device(8, status, never_read),
            "{status}"
        );
    }
}

#[test]
fn the_bad_object_status_is_the_headers_number() {
    assert_eq!(BAD_OBJECT, 560_947_818);
}

/// An object id no device has: the test checks that it is not listed.
const NO_SUCH_OBJECT: u32 = u32::MAX;

#[test]
fn removing_a_listener_from_an_object_that_does_not_exist_is_bad_object() {
    let devices = read_ids(kCMIOObjectSystemObject, kCMIOHardwarePropertyDevices).unwrap();
    assert!(!devices.contains(&NO_SUCH_OBJECT));
    assert_eq!(
        read_u32(NO_SUCH_OBJECT, kCMIODevicePropertyDeviceIsAlive),
        None
    );
    let queue = DispatchQueue::new("me.netwalk.garim.vcam.test", None);
    let block: ListenerBlock = block2::RcBlock::new(|_: u32, _: *mut CMIOObjectPropertyAddress| {});
    let address = address(kCMIODevicePropertyDeviceIsAlive);
    // SAFETY: the address, queue and block are live locals for the call;
    // nothing was registered, so nothing can call the block afterwards.
    let status = unsafe {
        CMIOObjectRemovePropertyListenerBlock(
            NO_SUCH_OBJECT,
            &address,
            Some(&queue),
            block2::RcBlock::as_ptr(&block),
        )
    };
    assert_eq!(status, BAD_OBJECT);
}

#[test]
fn an_id_that_does_not_exist_reads_as_absent() {
    assert_eq!(
        read_device_after_removal(NO_SUCH_OBJECT),
        DeviceAfterRemoval::Absent
    );
}

#[test]
#[ignore = "needs the installed Garim Camera extension; opens no stream and no camera"]
fn the_installed_garim_camera_reads_as_listed_answering() {
    let device = find_device(super::GARIM_CAMERA_UID).unwrap().unwrap();
    assert_eq!(
        read_device_after_removal(device),
        DeviceAfterRemoval::ListedAnswering
    );
}

#[test]
fn a_partial_property_read_releases_nothing() {
    let string = CFString::from_str("a string long enough not to be a tagged pointer: \u{fc}");
    let before = string.retain_count();
    let extra = CFRetained::into_raw(string.clone())
        .as_ptr()
        .cast::<c_void>();
    let pointer = size_of::<*mut c_void>() as u32;
    for (status, used) in [(0, 4), (-1, pointer)] {
        // SAFETY: on the refused reads `extra` must not be taken.
        assert!(unsafe { take_object(status, used, pointer, extra) }.is_none());
        assert_eq!(string.retain_count(), before + 1);
    }
    // SAFETY: a complete read: the +1 reference made above, owned once.
    let taken = unsafe { take_object(0, pointer, pointer, extra) };
    drop(taken);
    assert_eq!(string.retain_count(), before);
    // SAFETY: a null pointer from a complete read is no object.
    assert!(unsafe { take_object(0, pointer, pointer, ptr::null_mut()) }.is_none());
}

#[test]
fn a_stopped_camera_is_not_feeding() {
    let mut camera = camera();
    camera.signals.set_readers(ReaderCount::Known(2));
    camera.signals.set_session(SessionState::Owner);
    camera.stop();
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    camera.stop();
    assert!(camera.feed.is_none());
}

#[test]
fn a_failed_restart_leaves_not_feeding_and_readers_unknown() {
    let mut camera = stopped_camera();
    camera.signals.set_readers(ReaderCount::Known(2));
    camera.signals.take_written();
    after_lookup(AfterLookup::Fail);
    assert_eq!(camera.start(), Err(RESTART));
    assert_eq!(
        camera.signals.take_written(),
        [
            Written::Session(SessionState::NotFeeding),
            Written::Readers(ReaderCount::Unknown),
        ]
    );
    assert!(camera.feed.is_none());
}

#[test]
fn a_successful_start_writes_no_session() {
    let mut camera = stopped_camera();
    after_lookup(AfterLookup::Open);
    assert_eq!(camera.start(), Ok(()));
    assert!(camera.feed.is_some());
    // `NotFeeding` is the write before the try; the success adds none.
    assert_eq!(
        session_writes(&camera.signals.take_written()),
        [SessionState::NotFeeding]
    );
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
}

#[test]
fn a_try_writes_only_not_feeding_or_driver_absent_until_a_frame_is_sent() {
    set_now(0);
    let mut camera = stopped_camera();
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    after_lookup(AfterLookup::Fail);
    assert_eq!(camera.start(), Err(RESTART));
    after_lookup(AfterLookup::Open);
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(camera.start(), Ok(()));
    let tried = session_writes(&camera.signals.take_written());
    assert!(!tried.is_empty());
    assert!(
        tried
            .iter()
            .all(|state| matches!(state, SessionState::NotFeeding | SessionState::DriverAbsent)),
        "{tried:?}"
    );
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(
        session_writes(&camera.signals.take_written()),
        [SessionState::Unknown]
    );
}

#[test]
fn system_camera_refuses_a_size_other_than_1280x720() {
    let size = |width, height| FrameSize::new(width, height).unwrap();
    assert!(super::system_camera(size(1280, 720)).is_ok());
    for (width, height) in [(640, 480), (1920, 1080), (720, 1280)] {
        assert_eq!(
            super::system_camera(size(width, height)).map(drop),
            Err(StageError {
                stage: Stage::Output,
                recovery: Recovery::Fatal,
            }),
            "{width}x{height}"
        );
    }
}

#[test]
fn send_with_allocates_nothing_in_steady_state() {
    let mut camera = camera();
    for _ in 0..3 {
        assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
        drop(dequeue(&camera));
    }
    let mut outcome = None;
    let allocations = allocations_in(|| outcome = Some(send_neutral_quietly(&mut camera)));
    assert_eq!(outcome, Some(Ok(SendOutcome::Sent)));
    assert_eq!(allocations, 0);
}

// --- sending again ---------------------------------------------------------

#[test]
fn a_resend_after_a_sent_frame_sends_the_same_bytes_with_a_new_stamp() {
    let (mut camera, mut scene) = (camera(), scene());
    set_now(SECOND);
    // A composed frame, which a resend could not make again by itself.
    let (outcome, recorded, _) = send(&mut camera, |loan| scene.compose(loan));
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert!(recorded.contains(&MARKER));
    set_now(2 * SECOND);
    assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
    for expected in [SECOND, 2 * SECOND] {
        let sample = dequeue(&camera);
        // SAFETY: a live sample.
        let stamp = sink::nanos_of(unsafe { sample.presentation_time_stamp() });
        assert_eq!(stamp, expected);
        let (seen, stride, _) = read_back(&image_of(&sample));
        assert_rows_and_zero_padding(&seen, stride, &recorded);
    }
    assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
}

#[test]
fn a_resend_after_nothing_to_send_sends_nothing() {
    let (mut camera, mut scene) = (camera(), scene());
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    // The staging buffer now holds marker bytes that were never sent.
    let outcome = camera.send_with(|loan| {
        let id = loan.id();
        let _ = scene.compose(loan).publish(id);
        None
    });
    assert_eq!(outcome, Ok(SendOutcome::NothingToSend));
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(sink::count(camera.queue()), 1);
    let (seen, _, _) = read_back(&image_of(&dequeue(&camera)));
    assert!(!seen.contains(&MARKER));
    assert!(queue_is_empty(&camera));
}

#[test]
fn a_resend_after_a_not_feeding_send_sends_nothing() {
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    // A state the product cannot reach: `stop` and a `start` that tries
    // both forget the frame. Dropping the feed directly checks that the
    // `NotFeeding` send alone leaves nothing to resend.
    camera.feed = None;
    assert_eq!(
        send_neutral_quietly(&mut camera),
        Ok(SendOutcome::NotFeeding)
    );
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
}

#[test]
fn a_resend_after_a_failed_send_sends_nothing() {
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    camera.watch().set_present(false);
    assert_eq!(send_neutral_quietly(&mut camera), Err(WAIT_FOR_DEVICE));
    camera.watch().set_present(true);
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(sink::count(camera.queue()), 1);
}

#[test]
fn a_failed_resend_leaves_nothing_to_resend() {
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    camera.watch().set_present(false);
    assert_eq!(camera.resend(), Err(WAIT_FOR_DEVICE));
    camera.watch().set_present(true);
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(sink::count(camera.queue()), 1);
}

#[test]
fn a_stop_then_start_leaves_nothing_to_resend() {
    let shared = queue(4);
    let mut camera = SinkCamera::with_test_queue(shared.clone(), Output::new().unwrap(), test_now);
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    camera.stop();
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(sink::count(&shared), 0);
    after_lookup(AfterLookup::Open);
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert!(queue_is_empty(&camera));
}

#[test]
fn a_start_while_feeding_keeps_the_frame_resendable() {
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
    assert_eq!(sink::count(camera.queue()), 2);
}

#[test]
fn a_start_that_fails_leaves_nothing_to_resend() {
    // The rig's UID names no device, so a start that goes on past the
    // lookup is `WaitForDevice`; the seam makes a later call fail instead.
    for (next, failed) in [
        (AfterLookup::Fail, RESTART),
        (AfterLookup::GoOn, WAIT_FOR_DEVICE),
    ] {
        let mut camera = camera();
        assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
        camera.watch().set_present(false);
        after_lookup(next);
        assert_eq!(camera.start(), Err(failed));
        assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    }
}

#[test]
fn a_dequeue_between_a_send_and_a_resend_is_a_removal() {
    set_now(0);
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    drop(dequeue(&camera));
    assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
    assert_eq!(camera.signals().session(), SessionState::Owner);
}

#[test]
fn a_resend_to_a_device_gone_sets_driver_absent() {
    set_now(0);
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    drop(dequeue(&camera));
    camera.watch().set_present(false);
    camera.signals.set_session(SessionState::Unknown);
    assert_eq!(camera.resend(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.signals().session(), SessionState::DriverAbsent);
}

#[test]
fn a_resend_into_a_full_queue_is_dropped_and_leaves_nothing_to_resend() {
    let mut camera = camera_with(1, Output::new().unwrap());
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(camera.resend(), Ok(SendOutcome::Dropped));
    drop(dequeue(&camera));
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert!(queue_is_empty(&camera));
}

#[test]
fn a_device_that_went_then_a_new_feed_leaves_nothing_to_resend() {
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    // The device went without a `stop`: the next start tries and opens a
    // new feed.
    camera.watch().set_present(false);
    after_lookup(AfterLookup::Open);
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert!(queue_is_empty(&camera));
}

#[test]
fn a_resend_allocates_nothing() {
    let mut camera = camera();
    for _ in 0..3 {
        assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
        drop(dequeue(&camera));
        assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
        drop(dequeue(&camera));
    }
    let mut outcome = None;
    let allocations = allocations_in(|| outcome = Some(camera.resend()));
    assert_eq!(outcome, Some(Ok(SendOutcome::Sent)));
    assert_eq!(allocations, 0);
}

#[test]
fn a_resend_after_a_foreign_proof_sends_nothing() {
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(send_foreign(&mut camera), Err(WRONG_SLOT));
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(sink::count(camera.queue()), 1);
}

#[test]
fn a_resend_after_a_send_that_panicked_mid_copy_sends_nothing() {
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    seams::PANIC_MID_COPY.with(|armed| armed.set(true));
    let unwound = catch_unwind(AssertUnwindSafe(|| send_neutral_quietly(&mut camera)));
    assert!(unwound.is_err());
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(sink::count(camera.queue()), 1);
}

#[test]
fn a_resend_that_panics_mid_copy_leaves_nothing_to_resend() {
    let mut camera = camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    drop(dequeue(&camera));
    seams::PANIC_MID_COPY.with(|armed| armed.set(true));
    let unwound = catch_unwind(AssertUnwindSafe(|| camera.resend()));
    assert!(unwound.is_err());
    assert!(queue_is_empty(&camera));
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert!(queue_is_empty(&camera));
}

// --- hands-on rows: the installed extension, with the maintainer ---------

/// Sends the neutral frame as fast as the queue takes it until `until`,
/// or until `done` holds; whether it held.
fn feed_until(
    camera: &mut SinkCamera,
    until: Duration,
    done: impl Fn(&SinkCamera) -> bool,
) -> bool {
    let end = Instant::now() + until;
    while Instant::now() < end {
        let _ = send_neutral_quietly(camera);
        if done(camera) {
            return true;
        }
    }
    false
}

#[test]
#[ignore = "needs the installed Garim Camera extension and a reading application"]
fn feeding_reaches_the_extension() {
    let mut camera = SinkCamera::new().unwrap();
    camera.start().unwrap();
    let owner = |c: &SinkCamera| c.signals().session() == SessionState::Owner;
    assert!(feed_until(&mut camera, Duration::from_secs(10), owner));
}

#[test]
#[ignore = "needs the installed extension and a browser page reading Garim Camera"]
fn reader_count_follows_a_reader() {
    let mut camera = SinkCamera::new().unwrap();
    camera.start().unwrap();
    let reading = |c: &SinkCamera| matches!(c.signals().readers(), ReaderCount::Known(n) if n > 0);
    assert!(feed_until(&mut camera, Duration::from_secs(60), reading));
    let stopped = |c: &SinkCamera| c.signals().readers() == ReaderCount::Known(0);
    assert!(feed_until(&mut camera, Duration::from_secs(60), stopped));
}

#[test]
#[ignore = "needs the installed extension, a reader, and `Garim --feed` started after this test"]
fn the_host_reports_when_it_is_not_the_owner() {
    let mut camera = SinkCamera::new().unwrap();
    camera.start().unwrap();
    let not_owner = |c: &SinkCamera| c.signals().session() == SessionState::NotOwner;
    assert!(feed_until(&mut camera, Duration::from_secs(60), not_owner));
}

#[test]
#[ignore = "needs the installed extension; run from a fresh process, on a thread with no run loop"]
fn start_on_a_thread_without_a_run_loop_finds_the_device() {
    let started = std::thread::spawn(|| SinkCamera::new().unwrap().start())
        .join()
        .unwrap();
    assert_eq!(started, Ok(()));
}

#[test]
#[ignore = "needs the installed extension and a reader; watch the process's memory between rounds"]
fn stop_while_the_extension_consumes_leaks_nothing() {
    let mut camera = SinkCamera::new().unwrap();
    for _ in 0..20 {
        camera.start().unwrap();
        feed_until(&mut camera, Duration::from_secs(1), |_| false);
        let watch = Arc::downgrade(&camera.feed.as_ref().unwrap().watch);
        camera.stop();
        // The feed's own reference and the listener block's are gone; at
        // most the pending backstop tick still holds the watch.
        assert!(watch.strong_count() <= 1);
    }
}

#[test]
#[ignore = "needs the extension replaced while feeding, which asks the maintainer for approval"]
fn the_device_is_found_again_after_the_list_changes() {
    let mut camera = SinkCamera::new().unwrap();
    camera.start().unwrap();
    let absent = |c: &SinkCamera| c.signals().session() == SessionState::DriverAbsent;
    assert!(feed_until(&mut camera, Duration::from_secs(120), absent));
    let back = |c: &mut SinkCamera| c.start().is_ok();
    let end = Instant::now() + Duration::from_secs(120);
    let mut found = false;
    while Instant::now() < end && !found {
        found = back(&mut camera);
    }
    assert!(found);
}

// --- the reader watch (ADR-0012, amendment of 2026-12-02) ---------------

#[test]
fn readers_of_a_device_that_is_gone_are_unknown_and_not_read() {
    let read = Cell::new(false);
    let readers = readers_for(false, || {
        read.set(true);
        ReaderCount::Known(3)
    });
    assert_eq!(readers, ReaderCount::Unknown);
    assert!(!read.get());
}

#[test]
fn readers_of_a_present_device_are_what_was_read() {
    for read in [
        ReaderCount::Known(0),
        ReaderCount::Known(3),
        ReaderCount::Unknown,
    ] {
        assert_eq!(readers_for(true, || read), read);
    }
}

/// A `Following` as the tests make it: a real registration on the device
/// list (no device needed), a `Watch` with no device, so nothing ever
/// writes the count but this helper, and liveness read from `alive`.
pub(super) fn following(
    signals: &Signals,
    readers: ReaderCount,
    alive: &Arc<AtomicBool>,
) -> Following {
    signals.set_readers(readers);
    let watch = Arc::new(Watch::new(signals.clone(), None));
    let devices = [(kCMIOObjectSystemObject, kCMIOHardwarePropertyDevices)];
    let listening = Listening::over(&watch, &devices, Reads::OnItsQueue).unwrap();
    let alive = Arc::clone(alive);
    Following::new(Box::new(move || alive.load(Ordering::Acquire)), listening)
}

/// What a scripted `follow` answers on one call.
#[derive(Clone)]
enum Answer {
    Nothing,
    Device(ReaderCount, Arc<AtomicBool>),
    Panic,
}

/// The answers a scripted `follow` gives in order, the last one again on
/// every later call, and how often it was called. Repeating the last answer
/// keeps a test right when a look it did not ask for runs (a camera plugged
/// in during the run, a tick): such a look is legitimate, so the tests
/// assert `calls() >= n`, never `== n`.
struct Script {
    answers: Mutex<Vec<Answer>>,
    calls: AtomicUsize,
}

impl Script {
    fn calls(&self) -> usize {
        self.calls.load(Ordering::Acquire)
    }
}

fn scripted(answers: Vec<Answer>) -> (Follow, Arc<Script>) {
    let script = Arc::new(Script {
        answers: Mutex::new(answers.into_iter().rev().collect()),
        calls: AtomicUsize::new(0),
    });
    let for_follow = Arc::clone(&script);
    let follow: Follow = Arc::new(
        move |signals: &Signals, _: &DispatchRetained<DispatchQueue>| {
            for_follow.calls.fetch_add(1, Ordering::AcqRel);
            let answer = {
                let mut answers = for_follow.answers.lock().unwrap();
                if answers.len() > 1 {
                    answers.pop()
                } else {
                    answers.last().cloned()
                }
            };
            match answer.unwrap_or(Answer::Nothing) {
                Answer::Nothing => Ok(None),
                Answer::Device(readers, alive) => Ok(Some(following(signals, readers, &alive))),
                Answer::Panic => panic!("a scripted follow panicked"),
            }
        },
    );
    (follow, script)
}

pub(super) fn alive(alive: bool) -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(alive))
}

/// Waits until every block already queued on the watch's work queue,
/// such as the first look, has run.
fn drain(watch: &Supervisor) {
    watch.shared.work.exec_sync(|| {});
}

/// One look on the work queue, as a tick or a notification runs it.
pub(super) fn look(watch: &Supervisor) {
    let shared = &watch.shared;
    shared.work.exec_sync(|| shared.look());
}

fn started(answers: Vec<Answer>) -> (Supervisor, Arc<Script>) {
    let (follow, script) = scripted(answers);
    let watch = Supervisor::start(follow);
    drain(&watch);
    (watch, script)
}

#[test]
fn the_watch_is_unknown_when_nothing_is_found() {
    let (watch, script) = started(vec![Answer::Nothing]);
    assert!(script.calls() >= 1);
    assert_eq!(watch.readers(), ReaderCount::Unknown);
}

#[test]
fn the_watch_reports_the_followed_count() {
    let (watch, _) = started(vec![Answer::Device(ReaderCount::Known(2), alive(true))]);
    assert_eq!(watch.readers(), ReaderCount::Known(2));
}

#[test]
fn the_watch_finds_a_device_that_appears_after_start() {
    // Gated rather than scripted, so a look the test did not ask for cannot
    // make the device appear early.
    let appeared = Arc::new(AtomicBool::new(false));
    let for_follow = Arc::clone(&appeared);
    let follow: Follow = Arc::new(
        move |signals: &Signals, _: &DispatchRetained<DispatchQueue>| {
            Ok(for_follow
                .load(Ordering::Acquire)
                .then(|| following(signals, ReaderCount::Known(1), &alive(true))))
        },
    );
    let watch = Supervisor::start(follow);
    drain(&watch);
    assert_eq!(watch.readers(), ReaderCount::Unknown);
    appeared.store(true, Ordering::Release);
    look(&watch);
    assert_eq!(watch.readers(), ReaderCount::Known(1));
}

#[test]
fn the_watch_follows_a_replaced_device() {
    let old = alive(true);
    let at_second_call = Arc::new(Mutex::new(None));
    let calls = AtomicUsize::new(0);
    let (for_follow, seen) = (Arc::clone(&old), Arc::clone(&at_second_call));
    let follow: Follow = Arc::new(
        move |signals: &Signals, _: &DispatchRetained<DispatchQueue>| {
            if calls.fetch_add(1, Ordering::AcqRel) == 0 {
                return Ok(Some(following(signals, ReaderCount::Known(1), &for_follow)));
            }
            // The test, this closure and, unless it was dropped first, the old
            // `Following`'s liveness check hold `old`.
            *seen.lock().unwrap() = Some((signals.readers(), Arc::strong_count(&for_follow)));
            Ok(Some(following(
                signals,
                ReaderCount::Known(3),
                &alive(true),
            )))
        },
    );
    let watch = Supervisor::start(follow);
    drain(&watch);
    assert_eq!(watch.readers(), ReaderCount::Known(1));
    look(&watch);
    assert_eq!(
        *at_second_call.lock().unwrap(),
        None,
        "an alive device is kept"
    );
    old.store(false, Ordering::Release);
    look(&watch);
    assert_eq!(
        *at_second_call.lock().unwrap(),
        Some((ReaderCount::Unknown, 2)),
        "the old device is dropped and the count unknown before the new one is followed"
    );
    assert_eq!(watch.readers(), ReaderCount::Known(3));
}

#[test]
fn a_device_found_but_not_alive_is_not_followed() {
    let dead = alive(false);
    let (watch, script) = started(vec![Answer::Device(
        ReaderCount::Known(2),
        Arc::clone(&dead),
    )]);
    assert_eq!(watch.readers(), ReaderCount::Unknown);
    assert_eq!(
        Arc::strong_count(&dead),
        2,
        "only the test and the script hold it: its Following was dropped"
    );
    let before = script.calls();
    look(&watch);
    assert!(
        script.calls() > before,
        "nothing is followed, so the next look looks up again"
    );
    assert_eq!(watch.readers(), ReaderCount::Unknown);
}

/// The label of the queue the caller runs on.
fn current_queue_label() -> String {
    let label = DispatchQueue::label(DispatchQueue::CURRENT_QUEUE_LABEL);
    // SAFETY: libdispatch returns a NUL-terminated label that lives as long
    // as the current queue, which outlives this call.
    unsafe { std::ffi::CStr::from_ptr(label.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

#[test]
fn a_notification_runs_the_look_on_the_work_queue() {
    let (sender, labels) = mpsc::channel();
    let sender = Mutex::new(sender);
    let follow: Follow = Arc::new(move |_: &Signals, _: &DispatchRetained<DispatchQueue>| {
        sender.lock().unwrap().send(current_queue_label()).unwrap();
        Ok(None)
    });
    let watch = Supervisor::start(follow);
    let guard = Duration::from_secs(5);
    let work = "me.netwalk.garim.vcam.reader-watch";
    assert_eq!(labels.recv_timeout(guard).unwrap(), work, "the first look");
    let block = watch
        .shared
        .devices
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .block
        .clone();
    let mut address = CMIOObjectPropertyAddress {
        mSelector: kCMIOHardwarePropertyDevices,
        mScope: 0,
        mElement: 0,
    };
    block.call((1, &raw mut address));
    assert_eq!(
        labels.recv_timeout(guard).unwrap(),
        work,
        "the notified look"
    );
}

/// The label of the queue the reader-watch tests below hand a listening.
const TEST_WORK: &str = "me.netwalk.garim.vcam.test-work";

/// A watch with no device whose every read that is not refused sends the
/// label of the queue it ran on.
fn reporting_watch() -> (Arc<Watch>, mpsc::Receiver<String>) {
    let (sender, labels) = mpsc::channel();
    let sender = Mutex::new(sender);
    let watch = Arc::new(Watch::new(Signals::new(), None));
    watch.on_read(Box::new(move || {
        let _ = sender.lock().unwrap().send(current_queue_label());
    }));
    (watch, labels)
}

/// Calls the listening's block by hand, as Core Media I/O delivers a notice.
fn notify(listening: &Listening) {
    let mut address = CMIOObjectPropertyAddress {
        mSelector: kCMIODevicePropertyDeviceIsAlive,
        mScope: 0,
        mElement: 0,
    };
    listening.block().call((1, &raw mut address));
}

/// Holds `queue` busy until the returned sender is dropped (or for 5 s at
/// most), so a block queued meanwhile waits behind it.
fn hold(queue: &DispatchQueue) -> mpsc::Sender<()> {
    let (release, released) = mpsc::channel::<()>();
    queue.exec_async(move || {
        let _ = released.recv_timeout(Duration::from_secs(5));
    });
    release
}

#[test]
fn the_reader_watchs_listener_reads_on_the_work_queue() {
    let (watch, labels) = reporting_watch();
    let work = DispatchQueue::new(TEST_WORK, None);
    // No property: nothing is registered, so only the test calls the block.
    let listening = Listening::over(&watch, &[], Reads::On(work.clone())).unwrap();
    assert_eq!(labels.try_recv().ok(), None, "no read when it is made");
    let release = hold(&work);
    notify(&listening);
    assert_eq!(labels.try_recv().ok(), None, "the read is queued on work");
    drop(release);
    work.exec_sync(|| {});
    assert_eq!(labels.try_recv().ok().as_deref(), Some(TEST_WORK));
    assert_eq!(labels.try_recv().ok(), None, "exactly one read");
    // Dropped on the test thread: `work` was drained, so nothing is queued.
    drop(listening);
}

#[test]
fn the_reader_watchs_listening_has_no_backstop() {
    let on_work = Arc::new(Watch::new(Signals::new(), None));
    let work = DispatchQueue::new(TEST_WORK, None);
    let listening = Listening::over(&on_work, &[], Reads::On(work)).unwrap();
    // The test, the listening and its block; no backstop tick.
    assert_eq!(Arc::strong_count(&on_work), 3);
    drop(listening);
    let on_its_queue = Arc::new(Watch::new(Signals::new(), None));
    let listening = Listening::over(&on_its_queue, &[], Reads::OnItsQueue).unwrap();
    // The same, and the pending backstop tick.
    assert_eq!(Arc::strong_count(&on_its_queue), 4);
    drop(listening);
}

#[test]
fn the_feeds_listener_still_reads_on_its_own_queue() {
    let (watch, labels) = reporting_watch();
    let listening = Listening::over(&watch, &[], Reads::OnItsQueue).unwrap();
    assert_eq!(
        labels.try_recv().ok().as_deref(),
        Some("me.netwalk.garim.vcam"),
        "the first read, on the listening's queue"
    );
    notify(&listening);
    assert_eq!(
        labels.try_recv().ok(),
        Some(current_queue_label()),
        "the block reads at once, where it is called"
    );
    drop(listening);
}

/// A watch with no device that counts its reads that are not refused.
fn counting_watch() -> (Arc<Watch>, Arc<AtomicUsize>) {
    let reads = Arc::new(AtomicUsize::new(0));
    let for_hook = Arc::clone(&reads);
    let watch = Arc::new(Watch::new(Signals::new(), None));
    watch.on_read(Box::new(move || {
        for_hook.fetch_add(1, Ordering::AcqRel);
    }));
    (watch, reads)
}

#[test]
fn a_read_handed_to_work_runs_unless_its_listening_was_dropped() {
    let work = DispatchQueue::new(TEST_WORK, None);
    // Control: a read handed over runs on `work`.
    let (watch, reads) = counting_watch();
    let listening = Listening::over(&watch, &[], Reads::On(work.clone())).unwrap();
    notify(&listening);
    work.exec_sync(|| {});
    assert_eq!(reads.load(Ordering::Acquire), 1, "the read ran");
    drop(listening);
    // A read queued behind a busy `work`, its listening dropped meanwhile:
    // the drop waits on the listening's own queue, not on `work`.
    let (watch, reads) = counting_watch();
    let listening = Listening::over(&watch, &[], Reads::On(work.clone())).unwrap();
    let release = hold(&work);
    notify(&listening);
    drop(listening);
    drop(release);
    work.exec_sync(|| {});
    assert_eq!(
        reads.load(Ordering::Acquire),
        0,
        "the read ran after the close and was refused"
    );
}

#[test]
fn a_look_after_close_does_nothing() {
    let (follow, script) = scripted(vec![Answer::Device(ReaderCount::Known(2), alive(true))]);
    let shared = Arc::new(Shared::new(follow));
    shared.closed.store(true, Ordering::Release);
    shared.look();
    assert_eq!(script.calls(), 0);
    assert!(
        shared.devices.lock().unwrap().is_none(),
        "no listener registered"
    );
}

#[test]
fn dropping_the_watch_releases_its_state() {
    let device = alive(true);
    let (watch, script) = started(vec![Answer::Device(
        ReaderCount::Known(2),
        Arc::clone(&device),
    )]);
    drop(script);
    assert!(watch.shared.devices.lock().unwrap().is_some());
    let shared = Arc::downgrade(&watch.shared);
    let work = watch.shared.work.clone();
    drop(watch);
    work.exec_sync(|| {});
    assert_eq!(shared.strong_count(), 0);
    assert_eq!(Arc::strong_count(&device), 1, "the Following was dropped");
}

#[test]
fn a_panicking_follow_leaves_unknown_and_the_next_look_recovers() {
    let first = alive(true);
    let (watch, _) = started(vec![
        Answer::Device(ReaderCount::Known(2), Arc::clone(&first)),
        Answer::Panic,
        Answer::Device(ReaderCount::Known(4), alive(true)),
    ]);
    assert_eq!(watch.readers(), ReaderCount::Known(2));
    first.store(false, Ordering::Release);
    look(&watch);
    assert_eq!(watch.readers(), ReaderCount::Unknown);
    assert!(
        watch
            .shared
            .current
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_none()
    );
    look(&watch);
    assert_eq!(watch.readers(), ReaderCount::Known(4));
}

#[test]
#[ignore = "needs the installed Garim Camera extension; opens no stream and no camera"]
fn the_watch_reads_garim_cameras_count_with_no_feed() {
    let watch = Supervisor::start(Arc::new(follow_garim_camera));
    drain(&watch);
    let readers = watch.readers();
    eprintln!("Garim Camera's reader count with no feed: {readers:?}");
    assert!(matches!(readers, ReaderCount::Known(_)), "{readers:?}");
}

#[test]
fn dropping_the_watch_right_after_start_is_clean() {
    let device = alive(true);
    let (follow, script) = scripted(vec![Answer::Device(
        ReaderCount::Known(2),
        Arc::clone(&device),
    )]);
    let watch = Supervisor::start(follow);
    let shared = Arc::downgrade(&watch.shared);
    let work = watch.shared.work.clone();
    drop(watch);
    work.exec_sync(|| {});
    assert!(script.calls() <= 1);
    drop(script);
    assert_eq!(shared.strong_count(), 0);
    assert_eq!(Arc::strong_count(&device), 1, "the Following was dropped");
}

/// What the watch's look hook heard, in order.
fn hooked(watch: &Supervisor) -> Arc<Mutex<Vec<bool>>> {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let for_hook = Arc::clone(&heard);
    watch.on_look(Box::new(move |present| {
        for_hook.lock().unwrap().push(present);
    }));
    heard
}

#[test]
fn the_watch_tells_its_hook_after_each_look() {
    let device = alive(true);
    let (follow, _script) = scripted(vec![Answer::Device(
        ReaderCount::Known(1),
        Arc::clone(&device),
    )]);
    // Built without `start`, so no look and no tick runs but the test's.
    let watch = Supervisor {
        shared: Arc::new(Shared::new(follow)),
    };
    let heard = hooked(&watch);
    drain(&watch);
    assert_eq!(*heard.lock().unwrap(), [] as [bool; 0], "no look yet");
    look(&watch);
    assert_eq!(*heard.lock().unwrap(), [true]);
    device.store(false, Ordering::Release);
    look(&watch);
    assert_eq!(*heard.lock().unwrap(), [true, false]);
}

#[test]
fn a_hook_set_after_the_first_look_hears_it_at_once() {
    let (watch, _) = started(vec![Answer::Device(ReaderCount::Known(2), alive(true))]);
    let heard = hooked(&watch);
    drain(&watch);
    // A tick may have looked again meanwhile; the first word is the at-once one.
    assert_eq!(heard.lock().unwrap().first(), Some(&true));
}

/// When the watch's last look completed.
fn last_look(watch: &Supervisor) -> Instant {
    watch.shared.last_look().unwrap()
}

#[test]
fn a_count_older_than_two_backstops_reads_unknown() {
    let (watch, _) = started(vec![Answer::Device(ReaderCount::Known(2), alive(true))]);
    let looked = last_look(&watch);
    assert_eq!(watch.readers_at(looked + BACKSTOP), ReaderCount::Known(2));
    assert_eq!(
        watch.readers_at(looked + 2 * BACKSTOP),
        ReaderCount::Known(2)
    );
    let stale = looked + 2 * BACKSTOP + Duration::from_millis(1);
    assert_eq!(watch.readers_at(stale), ReaderCount::Unknown);
}

/// The bound the crate publishes is the one the watch applies: a look of
/// exactly that age still gives the count, a nanosecond later `Unknown`.
#[test]
fn the_published_bound_is_the_one_the_watch_judges_by() {
    let (follow, _) = scripted(vec![Answer::Device(ReaderCount::Known(2), alive(true))]);
    // Built without `start`, so the only look is the test's.
    let watch = Supervisor {
        shared: Arc::new(Shared::new(follow)),
    };
    look(&watch);
    let looked = last_look(&watch);
    assert_eq!(crate::reader_count_stale_after(), Some(2 * BACKSTOP));
    let bound = crate::reader_count_stale_after().unwrap();
    assert_eq!(watch.readers_at(looked + bound), ReaderCount::Known(2));
    assert_eq!(
        watch.readers_at(looked + bound + Duration::from_nanos(1)),
        ReaderCount::Unknown
    );
}

#[test]
fn a_fresh_look_makes_the_count_known_again() {
    let (watch, _) = started(vec![Answer::Device(ReaderCount::Known(2), alive(true))]);
    let first = last_look(&watch);
    let stale = first + 2 * BACKSTOP + Duration::from_nanos(1);
    assert_eq!(watch.readers_at(stale), ReaderCount::Unknown);
    look(&watch);
    assert!(last_look(&watch) > first);
    assert_eq!(watch.readers_at(stale), ReaderCount::Known(2));
}

#[test]
fn the_count_is_unknown_before_the_first_look_completes() {
    let (follow, _) = scripted(vec![Answer::Device(ReaderCount::Known(2), alive(true))]);
    // Built without `start`, so no look is queued; followed and counted by
    // hand, so only the missing look can make the answer `Unknown`.
    let watch = Supervisor {
        shared: Arc::new(Shared::new(follow)),
    };
    watch.shared.present.store(true, Ordering::Release);
    watch.shared.signals.set_readers(ReaderCount::Known(2));
    assert!(watch.shared.last_look().is_none());
    assert_eq!(watch.readers(), ReaderCount::Unknown);
}

#[test]
fn a_look_refreshes_the_followed_count() {
    // The product's `alive` re-reads the count through its watch; this
    // `Following`'s `alive` stands in for it by writing a count, which
    // shows each look's liveness check reaches the watch's signals.
    let reads = Arc::new(AtomicUsize::new(0));
    let for_follow = Arc::clone(&reads);
    let follow: Follow = Arc::new(
        move |signals: &Signals, _: &DispatchRetained<DispatchQueue>| {
            let watch = Arc::new(Watch::new(signals.clone(), None));
            let devices = [(kCMIOObjectSystemObject, kCMIOHardwarePropertyDevices)];
            let listening = Listening::over(&watch, &devices, Reads::OnItsQueue).unwrap();
            let (signals, reads) = (signals.clone(), Arc::clone(&for_follow));
            let alive = move || {
                let n = reads.fetch_add(1, Ordering::AcqRel) + 1;
                signals.set_readers(ReaderCount::Known(u32::try_from(n).unwrap()));
                true
            };
            Ok(Some(Following::new(Box::new(alive), listening)))
        },
    );
    let watch = Supervisor::start(follow);
    drain(&watch);
    let after_start = reads.load(Ordering::Acquire);
    look(&watch);
    let after_look = reads.load(Ordering::Acquire);
    assert!(after_look > after_start);
    assert_eq!(
        watch.readers(),
        ReaderCount::Known(u32::try_from(after_look).unwrap())
    );
}

/// A follow that gives, once, a device whose count is 1 and whose liveness
/// check is `alive`; later calls find nothing.
fn follow_with(alive: impl Fn() -> bool + Send + 'static) -> Follow {
    let alive: Mutex<Option<Box<dyn Fn() -> bool + Send>>> = Mutex::new(Some(Box::new(alive)));
    Arc::new(
        move |signals: &Signals, _: &DispatchRetained<DispatchQueue>| {
            let Some(alive) = alive.lock().unwrap().take() else {
                return Ok(None);
            };
            signals.set_readers(ReaderCount::Known(1));
            let watch = Arc::new(Watch::new(signals.clone(), None));
            let listening = Listening::over(&watch, &[], Reads::OnItsQueue).unwrap();
            Ok(Some(Following::new(alive, listening)))
        },
    )
}

/// A liveness check that records when it ran into `inside`, then waits
/// until the clock has moved past that instant, so whatever the look does
/// after it is strictly later; then answers alive, or panics.
fn timed_alive(
    inside: &Arc<Mutex<Option<Instant>>>,
    panics: bool,
) -> impl Fn() -> bool + Send + 'static {
    let inside = Arc::clone(inside);
    move || {
        let now = Instant::now();
        *inside.lock().unwrap() = Some(now);
        while Instant::now() <= now {}
        if panics {
            panic!("a liveness check panicked");
        }
        true
    }
}

/// A watch built without `start`, so the only look is the test's.
fn unstarted(follow: Follow) -> Supervisor {
    Supervisor {
        shared: Arc::new(Shared::new(follow)),
    }
}

#[test]
fn a_look_is_dated_by_its_beginning() {
    let inside = Arc::new(Mutex::new(None));
    let watch = unstarted(follow_with(timed_alive(&inside, false)));
    let before = Instant::now();
    look(&watch);
    let inside = inside.lock().unwrap().unwrap();
    let looked = last_look(&watch);
    assert!(before <= looked, "dated no earlier than the look began");
    assert!(looked <= inside, "dated no later than its own read");
    assert_eq!(watch.readers_at(inside), ReaderCount::Known(1));
    assert_eq!(
        watch.readers_at(inside + STALE_AFTER + Duration::from_nanos(1)),
        ReaderCount::Unknown
    );
}

#[test]
fn a_panicking_look_is_dated_by_its_beginning() {
    let inside = Arc::new(Mutex::new(None));
    let watch = unstarted(follow_with(timed_alive(&inside, true)));
    look(&watch);
    let inside = inside.lock().unwrap().unwrap();
    assert!(last_look(&watch) <= inside);
}

#[test]
fn an_unfinished_look_does_not_advance_last_look() {
    let (entered_tx, entered) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let watch = unstarted(follow_with(move || {
        let _ = entered_tx.send(());
        let _ = released.recv_timeout(Duration::from_secs(5));
        true
    }));
    let shared = Arc::clone(&watch.shared);
    watch.shared.work.exec_async(move || shared.look());
    entered.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(watch.shared.last_look(), None);
    assert_eq!(watch.readers(), ReaderCount::Unknown);
    drop(release);
    drain(&watch);
    assert!(watch.shared.last_look().is_some());
}

#[test]
fn the_next_tick_is_armed_before_the_look() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let for_follow = Arc::clone(&order);
    let follow: Follow = Arc::new(move |_: &Signals, _: &DispatchRetained<DispatchQueue>| {
        for_follow.lock().unwrap().push("looked");
        Ok(None)
    });
    let shared = Arc::new(Shared::new(follow));
    tick_once(&shared, |_| order.lock().unwrap().push("armed"));
    assert_eq!(*order.lock().unwrap(), ["armed", "looked"]);
}

/// `text` read by lines and joined with LF, so a CRLF checkout reads the
/// same.
fn by_lines(text: &str) -> String {
    text.lines().collect::<Vec<_>>().join("\n")
}

/// The part of `source` from the first `from` to the first `to` after it,
/// or to the end.
fn between<'s>(source: &'s str, from: &str, to: Option<&str>) -> &'s str {
    let start = source.find(from).unwrap();
    let rest = &source[start..];
    to.map_or(rest, |to| &rest[..rest.find(to).unwrap()])
}

#[test]
fn the_reader_watch_gives_its_work_queue_to_the_listening() {
    let source = by_lines(include_str!("reader_watch.rs"));
    let follow = between(&source, "pub(super) fn follow_garim_camera", None);
    assert!(follow.contains("Reads::On(work.clone())"));
}

#[test]
fn both_tick_sites_arm_before_they_look() {
    let source = by_lines(include_str!("reader_watch.rs"));
    for (site, call) in [
        (
            between(
                &source,
                "pub(super) fn start(follow",
                Some("pub(super) fn on_look"),
            ),
            "tick_once(&first, schedule_tick)",
        ),
        (
            between(
                &source,
                "fn schedule_tick(",
                Some("pub(super) struct DeviceListListener"),
            ),
            "tick_once(&shared, schedule_tick)",
        ),
    ] {
        assert!(site.contains(call), "{site}");
        assert!(!site.contains(".look()"), "{site}");
    }
}

#[test]
fn the_feed_listens_on_its_own_queue() {
    let source = by_lines(include_str!("mod.rs"));
    assert!(source.contains("Listening::start(&feed.watch, device, Reads::OnItsQueue)"));
}

/// The reader watch's path end to end on its one `work` queue: a notice
/// that arrives while a look is in progress is read only after that look
/// has completed. The listening is made here, reading on the watch's
/// `work`, and handed to the look inside its `Following`, which is how a
/// follow hands one over; so the test keeps a clone of its block and
/// delivers the notice from another thread while the look waits inside
/// `alive`.
#[test]
fn a_read_queued_behind_a_look_waits_for_it() {
    /// A `Following` and the queue its listening reads on.
    type FollowingAndQueue = (Following, DispatchRetained<DispatchQueue>);
    // What the follow hands the look, filled once the watch (and so its
    // `work`) exists.
    let handed: Arc<Mutex<Option<FollowingAndQueue>>> = Arc::new(Mutex::new(None));
    let (given_tx, given) = mpsc::channel();
    let given_tx = Mutex::new(given_tx);
    let for_follow = Arc::clone(&handed);
    let watch = unstarted(Arc::new(
        move |_: &Signals, queue: &DispatchRetained<DispatchQueue>| {
            let Some((following, reads_on)) = for_follow.lock().unwrap().take() else {
                return Ok(None);
            };
            let _ = given_tx
                .lock()
                .unwrap()
                .send(ptr::eq::<DispatchQueue>(&**queue, &*reads_on));
            Ok(Some(following))
        },
    ));
    let work = watch.shared.work.clone();
    let (device, reads) = counting_watch();
    let listening = Listening::over(&device, &[], Reads::On(work.clone())).unwrap();
    let block = listening.block().clone();
    let (entered_tx, entered) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let at_return = Arc::new(AtomicUsize::new(usize::MAX));
    let (for_alive, seen) = (Arc::clone(&reads), Arc::clone(&at_return));
    let alive = move || {
        let _ = entered_tx.send(());
        let _ = released.recv_timeout(Duration::from_secs(5));
        seen.store(for_alive.load(Ordering::Acquire), Ordering::Release);
        true
    };
    *handed.lock().unwrap() = Some((Following::new(Box::new(alive), listening), work));
    let shared = Arc::clone(&watch.shared);
    watch.shared.work.exec_async(move || shared.look());
    let guard = Duration::from_secs(5);
    assert!(
        given.recv_timeout(guard).unwrap(),
        "the follow is given `work`"
    );
    entered.recv_timeout(guard).unwrap();
    let mut address = CMIOObjectPropertyAddress {
        mSelector: kCMIODevicePropertyDeviceIsAlive,
        mScope: 0,
        mElement: 0,
    };
    block.call((1, &raw mut address));
    assert_eq!(reads.load(Ordering::Acquire), 0, "queued behind the look");
    drop(release);
    drain(&watch);
    assert_eq!(
        at_return.load(Ordering::Acquire),
        0,
        "not read during the look"
    );
    assert_eq!(reads.load(Ordering::Acquire), 1, "read once, after it");
    assert!(watch.shared.last_look().is_some());
}

// --- the contract with the camera extension's sources ----------------------
//
// An installed extension is kept across app updates while its version does
// not change (ADR-0019, amendment of 2026-12-16), so a newer host must keep
// to what an older extension expects. The extension's half of each item is
// read from its Swift sources here; a change of those sources raises the
// extension's version, and these tests catch a change of the host's half.
// The Swift is read by lines and each value from the one line that holds a
// fixed marker, so a change of the Swift's shape fails loudly.

const CAMERA_IDENTITY: &str =
    include_str!("../../../../platform/macos/CameraExtension/CameraIdentity.swift");
pub(super) const DEVICE_SOURCE: &str =
    include_str!("../../../../platform/macos/CameraExtension/DeviceSource.swift");
const FRAME_POLICY: &str =
    include_str!("../../../../platform/macos/CameraExtension/FramePolicy.swift");
const STREAM_SOURCE: &str =
    include_str!("../../../../platform/macos/CameraExtension/StreamSource.swift");
const SINK_STREAM_SOURCE: &str =
    include_str!("../../../../platform/macos/CameraExtension/SinkStreamSource.swift");
const HOST_DEVICE: &str = include_str!("device.rs");
const HOST_MOD: &str = include_str!("mod.rs");

/// The one line of `source` that holds `marker`, trimmed; panics unless
/// exactly one does and it is code, not a `//` comment. `lines` takes LF
/// and CRLF alike.
pub(super) fn contract_line<'s>(source: &'s str, marker: &str) -> &'s str {
    let found: Vec<&str> = source
        .lines()
        .filter(|line| line.contains(marker))
        .collect();
    assert_eq!(found.len(), 1, "lines holding {marker:?}: {found:?}");
    let line = found[0].trim();
    assert!(
        !line.starts_with("//"),
        "a comment holds {marker:?}: {line:?}"
    );
    line
}

/// The integer after the last `=` of `line`, Swift's `_` separators
/// removed; panics unless the rest of the line is plain decimal digits.
fn contract_number(line: &str) -> u64 {
    let (_, value) = line.rsplit_once('=').unwrap();
    let digits = value.trim().replace('_', "");
    assert!(
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()),
        "not plain decimal: {line:?}"
    );
    digits.parse().unwrap()
}

#[test]
fn contract_lines_are_read_alike_from_lf_and_crlf_text() {
    let lf = "enum A {\n    public static let width = 1_280\n}\n";
    let crlf = lf.replace('\n', "\r\n");
    for text in [lf, crlf.as_str()] {
        let line = contract_line(text, "static let width");
        assert_eq!(line, "public static let width = 1_280");
        assert_eq!(contract_number(line), 1280);
    }
}

#[test]
#[should_panic(expected = "lines holding")]
fn a_contract_marker_on_two_lines_fails() {
    contract_line("let width = 1\nlet width = 2\n", "let width");
}

#[test]
#[should_panic(expected = "a comment holds")]
fn a_contract_marker_only_in_a_comment_fails() {
    contract_line("    // static let width = 1280\n", "static let width");
}

#[test]
#[should_panic(expected = "not plain decimal")]
fn a_contract_number_in_hex_fails() {
    contract_number("static let width = 0x500");
}

#[test]
#[should_panic(expected = "not plain decimal")]
fn a_contract_number_with_a_trailing_comment_fails() {
    contract_number("static let width = 1280 // pixels");
}

/// The device id as `CameraIdentity.swift` spells it: the two lines of
/// eight `0x..` bytes after `deviceID = UUID(`.
fn swift_device_id() -> String {
    contract_line(CAMERA_IDENTITY, "static let deviceID = UUID(");
    let bytes: Vec<String> = CAMERA_IDENTITY
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("0x"))
        .flat_map(|line| line.split(','))
        .map(str::trim)
        .filter(|byte| !byte.is_empty())
        .map(|byte| {
            let digits = byte.strip_prefix("0x").unwrap();
            assert_eq!(digits.len(), 2, "{byte:?}");
            u8::from_str_radix(digits, 16).unwrap();
            digits.to_ascii_uppercase()
        })
        .collect();
    assert_eq!(bytes.len(), 16);
    [
        &bytes[..4],
        &bytes[4..6],
        &bytes[6..8],
        &bytes[8..10],
        &bytes[10..],
    ]
    .map(|group| group.concat())
    .join("-")
}

/// Contract item 1: the host finds the device by the UID the extension
/// publishes (the device id as a UUID string).
#[test]
fn contract_the_device_uid_is_the_extensions_device_id() {
    assert_eq!(super::GARIM_CAMERA_UID, swift_device_id());
}

/// Contract item 2, the value's form (the selector, scope and element are
/// pinned in `device.rs`, where the selector is private): the extension
/// publishes the reader count as a string, `String(count)` of an `Int`,
/// which is plain decimal; the host reads such a string as that count.
#[test]
fn contract_the_reader_count_is_decimal_text() {
    assert_eq!(
        contract_line(STREAM_SOURCE, "let text = "),
        "let text = String(count)"
    );
    contract_line(STREAM_SOURCE, "DeviceSource.readOnly(text)");
    assert_eq!(
        contract_line(STREAM_SOURCE, "var clientCount = "),
        "var clientCount = \"0\""
    );
    contract_line(DEVICE_SOURCE, "Self.readOnly(snapshot.clientCount)");
    contract_line(DEVICE_SOURCE, "static func readOnly(_ value: String)");
    contract_line(
        DEVICE_SOURCE,
        "CMIOExtensionPropertyState(value: value as NSString",
    );
    let string = |count: u32| {
        Some(CFRetained::<CFType>::from(CFString::from_str(
            &count.to_string(),
        )))
    };
    for count in [0, 1, 2, 9, 10, 4_294_967_295] {
        assert_eq!(readers_from(string(count)), ReaderCount::Known(count));
    }
}

/// The size `BufferCheck` accepts, from `FramePolicy.swift`.
fn extension_frame_size() -> (usize, usize) {
    let size = |marker| usize::try_from(contract_number(contract_line(FRAME_POLICY, marker)));
    (
        size("static let width = ").unwrap(),
        size("static let height = ").unwrap(),
    )
}

/// Contract item 3: the sink's frame. The extension takes only buffers of
/// `BufferCheck`'s size and BGRA, and its stream is that size too.
#[test]
fn contract_the_frame_size_and_format_are_the_extensions() {
    assert_eq!(extension_frame_size(), (WIDTH, HEIGHT));
    let size = |marker| usize::try_from(contract_number(contract_line(STREAM_SOURCE, marker)));
    assert_eq!(size("static let width: Int32 = ").unwrap(), WIDTH);
    assert_eq!(size("static let height: Int32 = ").unwrap(), HEIGHT);
    assert!(
        contract_line(FRAME_POLICY, "pixelFormat == ")
            .contains("pixelFormat == kCVPixelFormatType_32BGRA ")
    );
    assert!(
        contract_line(STREAM_SOURCE, "codecType: ")
            .contains("codecType: kCVPixelFormatType_32BGRA,")
    );
    let output = Output::new().unwrap();
    let buffer = output.take_buffer().unwrap();
    assert_eq!(CVPixelBufferGetWidth(&buffer), WIDTH);
    assert_eq!(CVPixelBufferGetHeight(&buffer), HEIGHT);
    assert_eq!(
        CVPixelBufferGetPixelFormatType(&buffer),
        kCVPixelFormatType_32BGRA
    );
}

/// The camera the product builds (`SinkCamera::new`: its pool, its sample
/// description and its clock), fed over a queue the test makes and
/// consumes; nothing is looked up.
fn product_camera() -> SinkCamera {
    let mut camera = SinkCamera::new().unwrap();
    camera.feed = Some(Feed {
        queue: queue(4),
        watch: Arc::new(Watch::new(camera.signals.clone(), None)),
        listening: None,
        stream: None,
    });
    camera
}

/// A valid, numeric `CMTime` in nanoseconds, from its own value and
/// timescale; panics on any other.
fn numeric_nanos(time: objc2_core_media::CMTime) -> u64 {
    use objc2_core_media::CMTimeFlags;
    // `CMTime` is packed: its fields are copied out, never borrowed.
    let (flags, value, timescale) = (time.flags, time.value, time.timescale);
    assert!(flags.contains(CMTimeFlags::Valid), "not valid");
    assert!(
        !flags.intersects(CMTimeFlags::ImpliedValueFlagsMask),
        "not numeric"
    );
    assert!(timescale > 0, "timescale {timescale}");
    u64::try_from(i128::from(value) * 1_000_000_000 / i128::from(timescale)).unwrap()
}

/// Now on the system's host clock, read without `sink`'s helpers: the
/// clock the extension judges a sample's age by.
fn system_host_nanos() -> u64 {
    // SAFETY: the call has no precondition; the system's singleton host
    // clock.
    let clock = unsafe { CMClock::host_time_clock() };
    // SAFETY: a live clock.
    numeric_nanos(unsafe { clock.time() })
}

/// A sample's presentation time in nanoseconds, from its own fields.
fn stamp_of(sample: &CMSampleBuffer) -> u64 {
    // SAFETY: a live sample.
    numeric_nanos(unsafe { sample.presentation_time_stamp() })
}

unsafe extern "C" {
    /// Core Video's own (`CVPixelBufferIOSurface.h`); declared here because
    /// the binding's needs an `objc2-core-video` feature this crate does
    /// not enable. Returns the backing surface, not retained, or null.
    fn CVPixelBufferGetIOSurface(buffer: *const CVPixelBuffer) -> *const c_void;
}

/// A plain description as the extension makes its stream's: BGRA of the
/// given size, no extensions.
fn plain_description(
    width: i32,
    height: i32,
) -> CFRetained<objc2_core_media::CMVideoFormatDescription> {
    let mut made: *const objc2_core_media::CMVideoFormatDescription = ptr::null();
    // SAFETY: no extensions are passed and `made` is a writable local.
    let status = unsafe {
        objc2_core_media::CMVideoFormatDescriptionCreate(
            None,
            kCVPixelFormatType_32BGRA,
            width,
            height,
            None,
            NonNull::from(&mut made),
        )
    };
    assert_eq!(status, 0);
    // SAFETY: a +1 description, owned here once.
    unsafe { CFRetained::from_raw(NonNull::new(made.cast_mut()).unwrap()) }
}

/// Contract item 4: what the extension tests of an incoming buffer
/// (`BufferCheck.accepts`, run by the sink's `take`) holds for the buffer
/// the host sends: 1280x720 BGRA, backed by an IOSurface, and matching a
/// plain BGRA description of the stream's size as the extension builds it
/// (`extensions: nil`). What this cannot prove: the system's own
/// `CMVideoFormatDescriptionMatchesImageBuffer` is run here on this Mac's
/// macOS, not inside the extension's process on the user's; and a buffer
/// that crosses the sink queue arrives as the extension's framework hands
/// it over, which no test without the installed extension sees.
#[test]
fn contract_the_sent_buffer_passes_the_extensions_check() {
    assert_eq!(
        contract_line(FRAME_POLICY, "pixelFormat == "),
        "&& pixelFormat == kCVPixelFormatType_32BGRA && hasIOSurface"
    );
    contract_line(
        FRAME_POLICY,
        "hasIOSurface: CVPixelBufferGetIOSurface(buffer) != nil)",
    );
    contract_line(
        FRAME_POLICY,
        "&& CMVideoFormatDescriptionMatchesImageBuffer(streamFormat, imageBuffer: buffer)",
    );
    contract_line(
        STREAM_SOURCE,
        "width: Self.width, height: Self.height, extensions: nil,",
    );
    contract_line(
        SINK_STREAM_SOURCE,
        "BufferCheck.accepts(buffer, streamFormat:",
    );
    let mut camera = product_camera();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    let image = image_of(&dequeue(&camera));
    let (width, height) = extension_frame_size();
    assert_eq!(CVPixelBufferGetWidth(&image), width);
    assert_eq!(CVPixelBufferGetHeight(&image), height);
    assert_eq!(
        CVPixelBufferGetPixelFormatType(&image),
        kCVPixelFormatType_32BGRA
    );
    // SAFETY: a live buffer; the surface is only compared with null.
    let surface = unsafe { CVPixelBufferGetIOSurface(&raw const *image) };
    assert!(!surface.is_null(), "the sent buffer has no IOSurface");
    let stream_format = plain_description(
        i32::try_from(width).unwrap(),
        i32::try_from(height).unwrap(),
    );
    // SAFETY: both objects are live.
    let matches = unsafe { CMVideoFormatDescriptionMatchesImageBuffer(&stream_format, &image) };
    assert!(matches);
}

/// Contract item 5: the host feeds the stream whose Core Media I/O
/// direction is 0, output; that is the extension's `.sink` stream, and the
/// stream applications read is `.source`. The host's 0 is a literal in
/// `find_sink`, so its line is pinned as text, and so is the one line by
/// which a feed is opened through it.
#[test]
fn contract_the_sink_is_found_by_its_direction() {
    contract_line(SINK_STREAM_SOURCE, "direction: .sink,");
    contract_line(STREAM_SOURCE, "direction: .source,");
    assert_eq!(
        contract_line(HOST_DEVICE, "kCMIOStreamPropertyDirection) =="),
        ".find(|&stream| read_u32(stream, kCMIOStreamPropertyDirection) == Some(0))"
    );
    assert_eq!(
        contract_line(HOST_MOD, "device::find_sink("),
        "let sink = device::find_sink(device).ok_or(Refused::Absent)?;"
    );
}

/// Contract item 6, as source text: the extension reads a sample's
/// presentation time in nanoseconds whatever its timescale
/// (`HostTime.nanoseconds`) and judges its age against now on the system's
/// host clock, its streams on the host-time clock; the host builds its
/// camera with `sink::host_now` as the clock it stamps samples by. That the
/// product's stamp is host time at the send is proved by
/// `contract_the_presentation_time_is_host_clock_nanoseconds` and
/// `contract_a_resend_is_stamped_now`, which read the system's clock.
#[test]
fn contract_the_extension_judges_a_frame_by_its_host_clock() {
    contract_line(
        SINK_STREAM_SOURCE,
        "let presented = HostTime.nanoseconds(CMSampleBufferGetPresentationTimeStamp(sample))",
    );
    contract_line(
        SINK_STREAM_SOURCE,
        "hostNow: HostTime.nanoseconds(CMClockGetTime(CMClockGetHostTimeClock()))",
    );
    contract_line(SINK_STREAM_SOURCE, "clockType: .hostTime,");
    contract_line(FRAME_POLICY, "time.convertScale(1_000_000_000,");
    assert_eq!(
        contract_line(HOST_MOD, "SinkCamera::build(GARIM_CAMERA_UID"),
        "SinkCamera::build(GARIM_CAMERA_UID.to_owned(), Output::new()?, sink::host_now)"
    );
}

/// Contract item 6: the presentation time. The extension judges a sample's
/// age against now on the system's host clock (its lines are pinned by
/// `contract_the_extension_judges_a_frame_by_its_host_clock`); the camera
/// that `SinkCamera::new` builds must stamp each sample with now on that
/// clock. The bracket and the stamp are read here without the host's own
/// helpers. On a machine that has not slept since it started this does not
/// tell the continuous clock from the host clock.
#[test]
fn contract_the_presentation_time_is_host_clock_nanoseconds() {
    let mut camera = product_camera();
    let before = system_host_nanos();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    let after = system_host_nanos();
    let stamp = stamp_of(&dequeue(&camera));
    assert!(
        (before..=after).contains(&stamp),
        "{before} {stamp} {after}"
    );
}

/// Contract item 6, a frame sent again: the extension keeps a sample only
/// while its presentation time is younger than its time-out, so a resend
/// is stamped with now, not with the first send's time. A clock that did
/// not move across the frame's copy is not told apart.
#[test]
fn contract_a_resend_is_stamped_now() {
    let mut camera = product_camera();
    let before = system_host_nanos();
    assert_eq!(send_neutral_quietly(&mut camera), Ok(SendOutcome::Sent));
    let between = system_host_nanos();
    assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
    let after = system_host_nanos();
    let first = stamp_of(&dequeue(&camera));
    let again = stamp_of(&dequeue(&camera));
    assert!(
        (before..=between).contains(&first),
        "{before} {first} {between}"
    );
    assert!(
        (between..=after).contains(&again),
        "{between} {again} {after}"
    );
}

// --- the start by a camera reader (ADR-0012 items 2 and 6) -----------------
//
// One name ties the extension's post, the launch agent's property list and
// the host together; the argument ties the property list to the host. Each
// file is read by lines, so LF and CRLF checkouts read alike.

const START_SIGNAL: &str =
    include_str!("../../../../platform/macos/CameraExtension/StartSignal.swift");
const AGENT_PLIST: &str =
    include_str!("../../../../platform/macos/HostApp/me.netwalk.garim.camera-start.plist");
const CHECK_BUNDLE: &str = include_str!("../../../../platform/macos/scripts/check-bundle.sh");
const START_REQUEST: &str = include_str!("start_request.rs");
const CONSOLE: &str = include_str!("console.rs");

/// The text and its CRLF form.
fn both_line_ends(text: &str) -> [String; 2] {
    let lf = by_lines(text);
    let crlf = lf.replace('\n', "\r\n");
    [lf, crlf]
}

/// The text between the first pair of `"` on `line`.
fn quoted(line: &str) -> &str {
    let (_, rest) = line.split_once('"').unwrap();
    rest.split_once('"').unwrap().0
}

/// The value after `name=` on the one line of the script that assigns it.
fn shell_constant<'s>(script: &'s str, name: &str) -> &'s str {
    let line = contract_line(script, &format!("{name}="));
    line.strip_prefix(&format!("{name}=")).unwrap()
}

/// The `<string>` values of the property list that follow the line
/// `<key>{key}</key>`: one for a string, each for an array of strings.
fn plist_strings(plist: &str, key: &str) -> Vec<String> {
    let wanted = format!("<key>{key}</key>");
    let mut lines = plist.lines().map(str::trim);
    let found: Vec<&str> = plist
        .lines()
        .map(str::trim)
        .filter(|line| *line == wanted)
        .collect();
    assert_eq!(found.len(), 1, "lines holding {wanted:?}");
    lines.find(|line| *line == wanted).unwrap();
    let string = |line: &str| {
        line.strip_prefix("<string>")
            .and_then(|rest| rest.strip_suffix("</string>"))
            .map(str::to_owned)
    };
    let next = lines.next().unwrap();
    if next != "<array>" {
        return vec![string(next).unwrap()];
    }
    lines
        .take_while(|line| *line != "</array>")
        .map(|line| string(line).unwrap())
        .collect()
}

#[test]
fn contract_the_start_notification_is_the_extensions() {
    for swift in both_line_ends(START_SIGNAL) {
        let line = contract_line(&swift, "static let name =");
        assert_eq!(
            quoted(line),
            crate::start::CAMERA_READER_STARTED_NOTIFICATION
        );
    }
    for script in both_line_ends(CHECK_BUNDLE) {
        assert_eq!(
            shell_constant(&script, "START_NOTIFICATION"),
            crate::start::CAMERA_READER_STARTED_NOTIFICATION
        );
    }
}

#[test]
fn contract_the_agent_plist_names_the_notification_and_the_argument() {
    for plist in both_line_ends(AGENT_PLIST) {
        assert_eq!(
            plist_strings(&plist, "Notification"),
            [crate::start::CAMERA_READER_STARTED_NOTIFICATION]
        );
        assert_eq!(
            plist_strings(&plist, "ProgramArguments"),
            ["Garim", crate::start::STARTED_BY_CAMERA_ARGUMENT]
        );
        assert_eq!(
            plist_strings(&plist, "BundleProgram"),
            ["Contents/MacOS/Garim"]
        );
    }
    for script in both_line_ends(CHECK_BUNDLE) {
        assert_eq!(
            shell_constant(&script, "STARTED_BY_CAMERA"),
            crate::start::STARTED_BY_CAMERA_ARGUMENT
        );
    }
}

/// The host registers its start agent by the file name of the committed
/// property list, which the bundle check requires as the only entry of
/// `Contents/Library/LaunchAgents`. The script spells it `$AGENT_LABEL.plist`.
#[test]
fn contract_the_start_agent_list_is_the_committed_file_and_the_bundle_checks() {
    let committed = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../platform/macos/HostApp")
        .join(crate::start::CAMERA_START_AGENT_LIST);
    assert!(committed.is_file(), "{}", committed.display());
    for script in both_line_ends(CHECK_BUNDLE) {
        let label = shell_constant(&script, "AGENT_LABEL");
        assert_eq!(shell_constant(&script, "AGENT_FILE"), "$AGENT_LABEL.plist");
        assert_eq!(
            format!("{label}.plist"),
            crate::start::CAMERA_START_AGENT_LIST
        );
    }
}

/// The launch event is taken before the one-instance lock, where nothing
/// may reach the window server or the application frameworks; so its file
/// holds libxpc alone and the console read, which asks the window server,
/// lives in a file of its own. The whole file is searched, comments
/// included, since a word in it is cheaper to move than to judge.
#[test]
fn the_launch_event_file_names_no_window_server_or_app_framework_symbol() {
    let source = by_lines(START_REQUEST);
    assert!(source.contains("xpc_set_event_stream_handler("));
    for word in [
        "CoreGraphics",
        "CGSession",
        "kCGS",
        "AppKit",
        "app_kit",
        "NSApplication",
        "NSWorkspace",
        "CoreServices",
        "LaunchServices",
        "#[link",
    ] {
        assert!(!source.contains(word), "start_request.rs names {word:?}");
    }
    let links: Vec<&str> = CONSOLE
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("#[link"))
        .collect();
    assert_eq!(
        links,
        [r#"#[link(name = "CoreGraphics", kind = "framework")]"#]
    );
}

#[test]
fn a_second_take_of_the_launch_event_is_refused() {
    use crate::start::LaunchEvent;
    let installed = std::sync::Once::new();
    let first = super::start_request::take_once(
        &installed,
        || {
            let (sender, receiver) = mpsc::channel();
            sender.send(()).unwrap();
            receiver
        },
        Duration::ZERO,
    );
    assert_eq!(first, LaunchEvent::Taken);
    let second =
        super::start_request::take_once(&installed, || panic!("installed twice"), Duration::ZERO);
    assert_eq!(second, LaunchEvent::None);
}

#[test]
fn a_take_with_no_request_within_the_bound_is_none() {
    let installed = std::sync::Once::new();
    let (sender, receiver) = mpsc::channel::<()>();
    let taken = super::start_request::take_once(&installed, move || receiver, Duration::ZERO);
    assert_eq!(taken, crate::start::LaunchEvent::None);
    drop(sender);
}

/// An installer that panicked leaves its `Once` poisoned; a later take
/// answers `None` and never installs again (the header leaves a second
/// handler for the stream undefined).
#[test]
fn a_take_after_a_failed_install_is_none() {
    let installed = std::sync::Once::new();
    let first = catch_unwind(AssertUnwindSafe(|| {
        super::start_request::take_once(&installed, || panic!("install failed"), Duration::ZERO)
    }));
    assert!(first.is_err());
    let second =
        super::start_request::take_once(&installed, || panic!("installed twice"), Duration::ZERO);
    assert_eq!(second, crate::start::LaunchEvent::None);
}

/// `CGSession.h` spells the macro `CFSTR("kCGSSessionOnConsoleKey")`, with
/// a double S: a misspelt key reads as "unknown" on every Mac.
#[test]
fn the_console_key_is_the_headers() {
    assert_eq!(super::console::ON_CONSOLE_KEY, "kCGSSessionOnConsoleKey");
}

#[test]
fn the_console_answer_maps_every_reading() {
    use super::console::console_answer;
    use crate::start::Console;
    assert_eq!(console_answer(None), Console::Unknown, "no dictionary");
    assert_eq!(console_answer(Some(None)), Console::Unknown, "no key");
    assert_eq!(console_answer(Some(Some(true))), Console::Yes);
    assert_eq!(console_answer(Some(Some(false))), Console::No);
}

const START_AGENT: &str = include_str!("start_agent.rs");

/// The start agent is registered by one call and never unregistered: an
/// unregistration kills a Garim the agent started, mid-call. Checked on
/// `start_agent.rs` read by lines: the registration's selector is named
/// once and `unregister` nowhere; `ensure_agent(` stands on one line; and
/// no line's code (the text before any `//`) holds `for`, `loop` or
/// `while` as a word, so nothing in the file repeats the sequence.
#[test]
fn the_start_agent_file_registers_once_and_never_unregisters() {
    let source = by_lines(START_AGENT);
    assert_eq!(source.matches("registerAndReturnError").count(), 1);
    assert!(!source.contains("unregister"));
    let calls = source
        .lines()
        .filter(|l| l.contains("ensure_agent("))
        .count();
    assert_eq!(calls, 1);
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or_default();
        let looping = code
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| matches!(word, "for" | "loop" | "while"));
        assert!(!looping, "{line}");
    }
}

/// Every `.rs` file under `dir`, recursively.
fn rust_files(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

/// The app reaches the agent only through the set-up driver.
#[test]
fn no_file_of_the_app_names_the_service_class() {
    let app = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../garim-app");
    let mut files = Vec::new();
    rust_files(&app.join("src"), &mut files);
    assert!(files.len() > 10, "{} files", files.len());
    for file in files {
        let text = by_lines(&std::fs::read_to_string(&file).unwrap());
        let naming = text.lines().filter(|l| l.contains("SMAppService")).count();
        assert_eq!(naming, 0, "{}", file.display());
    }
}
