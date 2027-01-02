// SPDX-License-Identifier: GPL-3.0-or-later
//! Open, the loop and teardown against the scripted calls. No test opens a
//! device. Every test that opens takes [`one_at_a_time`], since the
//! one-camera guard is process-wide and `cargo test` runs tests on threads
//! of one process.

use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::num::{NonZeroU8, NonZeroU32};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use garim_core::test_support::{FakeCover, fake_plan};
use garim_core::{
    CaptureErrorKind, CoverPlan, FrameBuffer, FrameSize, OutputLoan, PixelFormat, PolicyConfig,
    PolicyOutput, StageError,
};

use super::*;
use crate::capture::{END_FINAL_BOUND, EndState, Ending, How};
use crate::handoff::{PooledFrame, output_for};
use crate::linux::mjpeg;
use crate::linux::mjpeg::tests as mjpeg_tests;
use crate::linux::scripted::{Answer, Call, PollAnswer, Scripted};
use crate::linux::sys::{
    CAP_STREAMING, CAP_VIDEO_CAPTURE, COLORSPACE_DEFAULT, COLORSPACE_SRGB, Capability,
    FRMIVAL_TYPE_DISCRETE, FRMSIZE_TYPE_DISCRETE, FmtDesc, FrmIvalEnum, FrmSizeEnum, PIX_FMT_MJPEG,
    PIX_FMT_YUYV, QUANTIZATION_LIM_RANGE,
};

// --- the counting allocator: `rust.md`'s `unsafe` rule allows test code a
// counting `GlobalAlloc` (approved by the maintainer on 2026-11-30) ------

thread_local! {
    // `const` initialisation with no destructor: using them never
    // allocates. Per thread, so tests counting on other threads of the
    // test process do not add to each other's counts.
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
    /// The largest single allocation made while armed.
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

fn count(size: usize) {
    if ARMED.with(Cell::get) {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        LARGEST.with(|largest| largest.set(largest.get().max(size)));
    }
}

// SAFETY: every method forwards to `System` with the caller's arguments
// unchanged, so `System`'s contract is this allocator's; the counting
// touches only const thread-locals, which neither allocate nor free.
#[expect(unsafe_code, reason = "the test-only counting allocator, rust.md")]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: AllocLayout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: AllocLayout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: AllocLayout, new_size: usize) -> *mut u8 {
        count(new_size);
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
    let before = ALLOCATIONS.with(Cell::get);
    ARMED.with(|armed| armed.set(true));
    work();
    ARMED.with(|armed| armed.set(false));
    ALLOCATIONS.with(Cell::get) - before
}

/// The largest single allocation made by `work` on this thread.
fn largest_allocation_in(work: impl FnOnce()) -> usize {
    LARGEST.with(|largest| largest.set(0));
    ARMED.with(|armed| armed.set(true));
    work();
    ARMED.with(|armed| armed.set(false));
    LARGEST.with(Cell::get)
}

// --- helpers ---------------------------------------------------------------

static OPENING: Mutex<()> = Mutex::new(());

fn one_at_a_time() -> MutexGuard<'static, ()> {
    OPENING.lock().unwrap_or_else(PoisonError::into_inner)
}

const WIDTH: u32 = 8;
const HEIGHT: u32 = 4;
/// One YUYV frame of 8x4 without padding.
const FRAME: u32 = WIDTH * 2 * HEIGHT;
const WAIT: Duration = Duration::from_secs(5);
const TESTING: Bounds = Bounds {
    open: WAIT,
    close: WAIT,
};
const SHORT: Bounds = Bounds {
    open: Duration::from_millis(50),
    close: Duration::from_millis(50),
};
/// The descriptors the scripted calls hand out, in `start`'s order.
const WAKE_READ: Fd = Fd(101);
const WAKE_WRITE: Fd = Fd(102);
const DEVICE: Fd = Fd(103);

fn size() -> FrameSize {
    FrameSize::new(WIDTH, HEIGHT).unwrap()
}

fn request() -> CaptureRequest {
    request_of(size())
}

fn request_of(size: FrameSize) -> CaptureRequest {
    CaptureRequest {
        output_size: size,
        fps: NonZeroU32::new(30).unwrap(),
        consumers: NonZeroU8::MIN,
        when_gone: WhenGone::OpenDefault,
    }
}

fn node() -> PathBuf {
    PathBuf::from("/dev/video0")
}

fn errno(code: i32) -> Errno {
    Errno(code)
}

/// One YUYV frame of luma `y`, neutral chroma, rows `stride` bytes apart
/// with `pad` in the padding.
fn yuyv(stride: u32, y: u8, pad: u8) -> Vec<u8> {
    let mut bytes = vec![pad; (stride * HEIGHT) as usize];
    for row in bytes.chunks_mut(stride as usize) {
        for pair in row[..(WIDTH * 2) as usize].chunks_mut(4) {
            pair.copy_from_slice(&[y, 128, y, 128]);
        }
    }
    bytes
}

/// What the scripted device answers at open.
#[derive(Clone)]
struct Script {
    pixel_format: u32,
    size: FrameSize,
    granted: PixFormat,
    buffers: u32,
    buffer_length: u32,
    /// Each buffer's bytes, by index.
    contents: Vec<Vec<u8>>,
    /// The interval `S_PARM` grants.
    rate: Fract,
    stream_on: Result<(), Errno>,
    /// `QUERYCAP`'s `bus_info`.
    bus_info: &'static str,
}

impl Script {
    /// A YUYV-only 8x4 camera at 30 fps granting two buffers, buffer 0
    /// black and buffer 1 white.
    fn yuyv() -> Script {
        let mut granted = PixFormat::zeroed();
        granted.width = WIDTH;
        granted.height = HEIGHT;
        granted.pixelformat = PIX_FMT_YUYV;
        granted.bytesperline = WIDTH * 2;
        granted.sizeimage = FRAME;
        granted.colorspace = COLORSPACE_SRGB;
        Script {
            pixel_format: PIX_FMT_YUYV,
            size: size(),
            granted,
            buffers: 2,
            buffer_length: FRAME,
            contents: vec![yuyv(WIDTH * 2, 16, 0), yuyv(WIDTH * 2, 235, 0)],
            rate: Fract {
                numerator: 1,
                denominator: 30,
            },
            stream_on: Ok(()),
            bus_info: "usb-0000:00:14.0-1",
        }
    }

    /// Pushes the answers of a whole open, and of the teardown after it.
    fn push(&self, calls: &Scripted) {
        self.push_listing(calls);
        self.push_stream(calls);
    }

    /// Pushes the answers of a reopen's whole open, and of the teardown
    /// after it: [`Script::push`] without the wake pipe.
    fn push_again(&self, calls: &Scripted) {
        self.push_camera(calls);
        self.push_stream(calls);
    }

    /// The answers from the format on, and the teardown's.
    fn push_stream(&self, calls: &Scripted) {
        let mut format = Format::zeroed();
        format.type_ = BUF_TYPE_VIDEO_CAPTURE;
        format.pix = self.granted;
        calls.push(Answer::SetFormat(Ok(format)));
        let mut parm = StreamParm::zeroed();
        parm.capture.capability = CAP_TIMEPERFRAME;
        calls.push(Answer::GetParm(Ok(parm)));
        parm.capture.timeperframe = self.rate;
        calls.push(Answer::SetParm(Ok(parm)));
        let mut granted = RequestBuffers::zeroed();
        granted.count = self.buffers;
        calls.push(Answer::RequestBuffers(Ok(granted)));
        calls.push(Answer::RequestBuffers(Ok(RequestBuffers::zeroed())));
        for index in 0..self.buffers {
            let mut queried = buffer(index);
            queried.length = self.buffer_length;
            queried.m.offset = index * 4096;
            calls.push(Answer::QueryBuffer(Ok(queried)));
            let bytes = self.contents.get(index as usize).cloned();
            calls.push(Answer::Mmap(Ok(bytes.unwrap_or_default())));
            calls.push(Answer::QueueBuffer(Ok(())));
        }
        calls.push(Answer::StreamOn(self.stream_on));
        calls.push(Answer::StreamOff(Ok(())));
    }

    fn push_listing(&self, calls: &Scripted) {
        calls.push(Answer::WakePipe(Ok(())));
        self.push_camera(calls);
    }

    /// The answers of the open, `QUERYCAP` and the modes' enumeration.
    fn push_camera(&self, calls: &Scripted) {
        calls.push(Answer::Open(Ok(())));
        calls.push(Answer::QueryCapability(Ok(self.capability())));
        let mut desc = FmtDesc::zeroed();
        desc.pixelformat = self.pixel_format;
        calls.push(Answer::EnumFormat(Ok(desc)));
        calls.push(Answer::EnumFormat(Err(errno(libc::EINVAL))));
        let mut frame_size = FrmSizeEnum::zeroed();
        frame_size.type_ = FRMSIZE_TYPE_DISCRETE;
        frame_size.discrete = [self.size.width(), self.size.height()];
        calls.push(Answer::EnumFrameSizes(Ok(frame_size)));
        calls.push(Answer::EnumFrameSizes(Err(errno(libc::EINVAL))));
        let mut interval = FrmIvalEnum::zeroed();
        interval.type_ = FRMIVAL_TYPE_DISCRETE;
        interval.discrete = Fract {
            numerator: 1,
            denominator: 30,
        };
        calls.push(Answer::EnumFrameIntervals(Ok(interval)));
        calls.push(Answer::EnumFrameIntervals(Err(errno(libc::EINVAL))));
    }

    /// What the camera answers `QUERYCAP`.
    fn capability(&self) -> Capability {
        let mut capability = Capability::zeroed();
        capability.device_caps = CAP_VIDEO_CAPTURE | CAP_STREAMING;
        capability.bus_info[..self.bus_info.len()].copy_from_slice(self.bus_info.as_bytes());
        capability
    }
}

/// The device root of the tests that never reopen: never read.
fn root() -> PathBuf {
    PathBuf::from("/dev")
}

fn start_with(calls: &Scripted, bounds: Bounds) -> Result<Opening, StageError> {
    start(calls.clone(), node(), root(), request(), bounds)
}

type Opening = (Running<Scripted>, Vec<FrameReceiver>);

/// Opens with `script`, then plays `then` (poll and dequeue answers)
/// before the loop waits for the drop; the park after an error waits too.
fn open(script: &Script, then: impl FnOnce(&Scripted)) -> (Scripted, Opening) {
    let calls = Scripted::new();
    script.push(&calls);
    then(&calls);
    calls.push(Answer::Poll(PollAnswer::UntilWoken));
    calls.push(Answer::Poll(PollAnswer::UntilWoken));
    let opening = start(
        calls.clone(),
        node(),
        root(),
        request_of(script.size),
        TESTING,
    )
    .unwrap();
    (calls, opening)
}

fn frame_ready() -> Answer {
    Answer::Poll(PollAnswer::Now(Ok(Ready {
        frame: true,
        ..Ready::default()
    })))
}

fn dequeued(index: u32, bytesused: u32, flags: u32) -> Answer {
    let mut taken = buffer(index);
    taken.bytesused = bytesused;
    taken.flags = flags;
    Answer::DequeueBuffer(Ok(taken))
}

/// One frame from buffer `index` with `bytesused`, requeued.
fn push_frame(calls: &Scripted, index: u32, bytesused: u32, flags: u32) {
    calls.push(frame_ready());
    calls.push(dequeued(index, bytesused, flags));
    calls.push(Answer::QueueBuffer(Ok(())));
}

fn queued(index: u32) -> Call {
    Call::QueueBuffer {
        fd: DEVICE,
        buffer_type: BUF_TYPE_VIDEO_CAPTURE,
        memory: MEMORY_MMAP,
        index,
    }
}

fn dequeue_call() -> Call {
    Call::DequeueBuffer {
        fd: DEVICE,
        buffer_type: BUF_TYPE_VIDEO_CAPTURE,
        memory: MEMORY_MMAP,
    }
}

/// Waits until the loop has requeued buffer `index` for the `nth` time
/// (counting the queueing at open).
fn wait_requeued(calls: &Scripted, index: u32, nth: usize) {
    let done = |log: &[Call]| log.iter().filter(|call| **call == queued(index)).count() >= nth;
    assert!(calls.wait_for(WAIT, done), "{:?}", calls.log());
}

/// Waits until the loop is parked or waiting for the drop: the last
/// scripted `poll`, which blocks, has been made.
fn wait_parked(calls: &Scripted) {
    let parked = |log: &[Call]| {
        log.iter()
            .any(|call| matches!(call, Call::Poll { device: Fd(-1), .. }))
    };
    assert!(calls.wait_for(WAIT, parked), "{:?}", calls.log());
}

fn kind_of(result: &Result<PooledFrame, StageError>) -> Option<CaptureErrorKind> {
    match result {
        Err(StageError {
            stage: garim_core::Stage::Capture(kind),
            ..
        }) => Some(*kind),
        _ => None,
    }
}

/// The BGRA pixels of `frame`.
fn pixels(frame: &PooledFrame) -> Vec<[u8; 4]> {
    let frame = frame.frame();
    frame.plane().0.as_chunks::<4>().0.to_vec()
}

/// Runs `work` on another thread and fails, rather than hangs, when it
/// does not return within five seconds.
fn returns_in_time<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(work()));
    receiver.recv_timeout(WAIT).expect("did not return in time")
}

/// Waits until the one-camera guard is free again, so the next test's
/// open is not `Busy`.
fn wait_until_free() {
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if OpenGuard::acquire().is_ok() {
            return;
        }
        std::thread::yield_now();
    }
    panic!("the one-camera guard was never released");
}

// --- open ------------------------------------------------------------------

#[test]
fn open_makes_the_calls_in_order() {
    let _one = one_at_a_time();
    let (calls, opening) = open(&Script::yuyv(), |_| {});
    let polled = |log: &[Call]| log.iter().any(|call| matches!(call, Call::Poll { .. }));
    assert!(calls.wait_for(WAIT, polled));
    let fd = DEVICE;
    let buffer_type = BUF_TYPE_VIDEO_CAPTURE;
    let memory = MEMORY_MMAP;
    let expected = vec![
        Call::WakePipe,
        Call::Open(node()),
        Call::QueryCapability(fd),
        Call::EnumFormat {
            fd,
            buffer_type,
            index: 0,
        },
        Call::EnumFormat {
            fd,
            buffer_type,
            index: 1,
        },
        Call::EnumFrameSizes {
            fd,
            pixel_format: PIX_FMT_YUYV,
            index: 0,
        },
        Call::EnumFrameSizes {
            fd,
            pixel_format: PIX_FMT_YUYV,
            index: 1,
        },
        Call::EnumFrameIntervals {
            fd,
            pixel_format: PIX_FMT_YUYV,
            size: [WIDTH, HEIGHT],
            index: 0,
        },
        Call::EnumFrameIntervals {
            fd,
            pixel_format: PIX_FMT_YUYV,
            size: [WIDTH, HEIGHT],
            index: 1,
        },
        Call::SetFormat {
            fd,
            buffer_type,
            pixel_format: PIX_FMT_YUYV,
            size: [WIDTH, HEIGHT],
            field: FIELD_ANY,
        },
        Call::GetParm { fd, buffer_type },
        Call::SetParm {
            fd,
            buffer_type,
            interval: Fract {
                numerator: 1,
                denominator: 30,
            },
        },
        Call::RequestBuffers {
            fd,
            buffer_type,
            memory,
            count: 4,
        },
        Call::QueryBuffer {
            fd,
            buffer_type,
            memory,
            index: 0,
        },
        Call::Mmap {
            fd,
            length: FRAME,
            offset: 0,
        },
        Call::QueryBuffer {
            fd,
            buffer_type,
            memory,
            index: 1,
        },
        Call::Mmap {
            fd,
            length: FRAME,
            offset: 4096,
        },
        queued(0),
        queued(1),
        Call::StreamOn { fd, buffer_type },
        Call::Poll {
            device: fd,
            wake: WAKE_READ,
            timeout: Duration::from_secs(1),
        },
    ];
    assert_eq!(calls.log(), expected);
    let diagnostics = opening.0.diagnostics();
    assert_eq!(diagnostics.active.code, *b"YUYV");
    assert_eq!(diagnostics.active.size, size());
    assert_eq!(diagnostics.last_buffer_code, None);
}

#[test]
fn open_errnos_map_to_their_kinds() {
    let _one = one_at_a_time();
    let cases = [
        (libc::EACCES, CaptureErrorKind::Permission),
        (libc::EPERM, CaptureErrorKind::Permission),
        (libc::EBUSY, CaptureErrorKind::Busy),
        (libc::ENOENT, CaptureErrorKind::NotFound),
        (libc::ENODEV, CaptureErrorKind::NotFound),
        (libc::ENXIO, CaptureErrorKind::NotFound),
        (libc::EIO, CaptureErrorKind::Other),
    ];
    for (code, kind) in cases {
        let calls = Scripted::new();
        calls.push(Answer::WakePipe(Ok(())));
        calls.push(Answer::Open(Err(errno(code))));
        let result = start_with(&calls, TESTING).map(|_| ());
        assert_eq!(result, Err(StageError::capture(kind)), "errno {code}");
    }
}

#[test]
fn a_busy_set_format_is_busy() {
    let _one = one_at_a_time();
    let calls = Scripted::new();
    Script::yuyv().push_listing(&calls);
    calls.push(Answer::SetFormat(Err(errno(libc::EBUSY))));
    let result = start_with(&calls, TESTING).map(|_| ());
    assert_eq!(result, Err(StageError::capture(CaptureErrorKind::Busy)));
}

fn refused_with(script: &Script) -> (Scripted, Result<(), StageError>) {
    let calls = Scripted::new();
    script.push(&calls);
    let result = start_with(&calls, TESTING).map(|_| ());
    (calls, result)
}

#[test]
fn a_granted_format_other_than_the_chosen_one_is_refused() {
    let _one = one_at_a_time();
    let not_offered = Err(StageError::capture(CaptureErrorKind::FormatNotOffered));
    let mut other_code = Script::yuyv();
    other_code.granted.pixelformat = PIX_FMT_MJPEG;
    assert_eq!(refused_with(&other_code).1, not_offered);
    let mut other_size = Script::yuyv();
    other_size.granted.width = WIDTH * 2;
    other_size.granted.bytesperline = WIDTH * 4;
    other_size.granted.sizeimage = FRAME * 2;
    assert_eq!(refused_with(&other_size).1, not_offered);
}

#[test]
fn fewer_than_two_buffers_is_refused() {
    let _one = one_at_a_time();
    let mut script = Script::yuyv();
    script.buffers = 1;
    let (calls, result) = refused_with(&script);
    assert_eq!(result, Err(other()));
    assert!(
        !calls
            .log()
            .iter()
            .any(|call| matches!(call, Call::Mmap { .. }))
    );
}

#[test]
fn more_buffers_than_a_queue_holds_is_refused() {
    let _one = one_at_a_time();
    let mut script = Script::yuyv();
    script.buffers = VIDEO_MAX_FRAME + 1;
    let calls = Scripted::new();
    // Only the listing, the format, the rate and the request are answered.
    script.push_listing(&calls);
    let mut format = Format::zeroed();
    format.pix = script.granted;
    calls.push(Answer::SetFormat(Ok(format)));
    calls.push(Answer::GetParm(Ok(StreamParm::zeroed())));
    let mut granted = RequestBuffers::zeroed();
    granted.count = script.buffers;
    calls.push(Answer::RequestBuffers(Ok(granted)));
    calls.push(Answer::RequestBuffers(Ok(RequestBuffers::zeroed())));
    assert_eq!(start_with(&calls, TESTING).map(|_| ()), Err(other()));
}

#[test]
fn a_zero_bytesperline_is_read_as_width_times_two() {
    let mut pix = Script::yuyv().granted;
    pix.bytesperline = 0;
    let granted = yuyv_layout(&pix, size()).unwrap();
    assert_eq!((granted.stride, granted.frame_len), (WIDTH * 2, FRAME));
}

#[test]
fn a_bytesperline_below_one_row_is_refused() {
    let mut pix = Script::yuyv().granted;
    pix.bytesperline = WIDTH * 2 - 1;
    assert_eq!(yuyv_layout(&pix, size()), None);
}

#[test]
fn a_sizeimage_below_stride_times_height_is_refused() {
    let mut pix = Script::yuyv().granted;
    pix.sizeimage = FRAME - 1;
    assert_eq!(yuyv_layout(&pix, size()), None);
}

#[test]
fn a_stride_times_height_that_overflows_is_refused() {
    let mut pix = Script::yuyv().granted;
    pix.bytesperline = u32::MAX / 2;
    pix.sizeimage = u32::MAX;
    assert_eq!(yuyv_layout(&pix, size()), None);
}

#[test]
fn a_buffer_shorter_than_sizeimage_is_refused_at_open() {
    let _one = one_at_a_time();
    let mut script = Script::yuyv();
    script.buffer_length = FRAME - 1;
    assert_eq!(refused_with(&script).1, Err(other()));
    script.buffer_length = 0;
    assert_eq!(refused_with(&script).1, Err(other()));
}

#[test]
fn a_bad_granted_layout_is_refused_at_open() {
    let _one = one_at_a_time();
    let mut script = Script::yuyv();
    script.granted.sizeimage = FRAME - 1;
    assert_eq!(refused_with(&script).1, Err(other()));
}

#[test]
fn a_failed_open_tears_down_in_order() {
    let _one = one_at_a_time();
    // STREAMON fails: the buffers are mapped and requested, not streaming,
    // so there is no STREAMOFF.
    let mut script = Script::yuyv();
    script.stream_on = Err(errno(libc::EIO));
    let (calls, result) = refused_with(&script);
    assert_eq!(result, Err(other()));
    // A failed open returns after the thread's teardown.
    assert!(OpenGuard::acquire().is_ok());
    let log = calls.log();
    let at = log
        .iter()
        .position(|call| matches!(call, Call::StreamOn { .. }));
    let tail = &log[at.unwrap() + 1..];
    let expected = [
        Call::Munmap { offset: 0 },
        Call::Munmap { offset: 4096 },
        Call::RequestBuffers {
            fd: DEVICE,
            buffer_type: BUF_TYPE_VIDEO_CAPTURE,
            memory: MEMORY_MMAP,
            count: 0,
        },
        Call::Close(DEVICE),
        Call::Close(WAKE_READ),
    ];
    let tail: Vec<Call> = (tail.iter())
        .filter(|call| !matches!(call, Call::Wake(_) | Call::CloseWake(_)))
        .cloned()
        .collect();
    assert_eq!(tail, expected, "{log:?}");
}

#[test]
fn a_second_open_is_busy() {
    let _one = one_at_a_time();
    let (_calls, _opening) = open(&Script::yuyv(), |_| {});
    let second = Scripted::new();
    let result = start_with(&second, TESTING).map(|_| ());
    assert_eq!(result, Err(StageError::capture(CaptureErrorKind::Busy)));
    assert!(second.log().is_empty());
}

#[test]
fn the_granted_rate_is_reported() {
    let _one = one_at_a_time();
    let mut script = Script::yuyv();
    script.rate = Fract {
        numerator: 1,
        denominator: 25,
    };
    let (_calls, (running, _receivers)) = open(&script, |_| {});
    let active = running.diagnostics().active;
    assert_eq!((active.min_fps, active.max_fps), (25.0, 25.0));
}

#[test]
fn open_times_out_when_the_device_does_not_answer() {
    let _one = one_at_a_time();
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(Answer::Poll(PollAnswer::UntilWoken));
    calls.hold(&Answer::SetFormat(Ok(Format::zeroed())));
    let opening = calls.clone();
    let result = returns_in_time(move || start_with(&opening, SHORT).map(|_| ()));
    assert_eq!(result, Err(other()));
    calls.release();
    wait_until_free();
}

#[test]
fn a_late_open_tears_down_and_frees_the_guard() {
    let _one = one_at_a_time();
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(Answer::Poll(PollAnswer::UntilWoken));
    calls.hold(&Answer::SetFormat(Ok(Format::zeroed())));
    let opening = calls.clone();
    let result = returns_in_time(move || start_with(&opening, SHORT).map(|_| ()));
    assert_eq!(result, Err(other()));
    // The thread still holds the guard while the device hangs.
    let busy = Err(StageError::capture(CaptureErrorKind::Busy));
    assert_eq!(OpenGuard::acquire().map(|_| ()), busy);
    calls.release();
    wait_until_free();
    let log = calls.log();
    let tail: Vec<&Call> = (log.iter())
        .filter(|call| {
            matches!(
                call,
                Call::StreamOff { .. }
                    | Call::Munmap { .. }
                    | Call::Close(_)
                    | Call::RequestBuffers { count: 0, .. }
            )
        })
        .collect();
    // The caller gave up during `S_FMT`, so the open stopped after the
    // rate: nothing was requested or mapped, and only the closes remain.
    let closed = [&Call::Close(DEVICE), &Call::Close(WAKE_READ)];
    assert_eq!(tail, closed, "{log:?}");
    assert!(!log.iter().any(|call| matches!(call, Call::Mmap { .. })));
}

// --- colour ----------------------------------------------------------------

fn colour(colorspace: u32, ycbcr_enc: u32, quantization: u32) -> Colour {
    let mut pix = PixFormat::zeroed();
    pix.colorspace = colorspace;
    pix.ycbcr_enc = ycbcr_enc;
    pix.quantization = quantization;
    colour_of(&pix)
}

#[test]
fn a_uvc_default_colour_is_bt601_limited_never_none() {
    let bt601_limited = Colour {
        range: ColourRange::Limited,
        matrix: Some(Matrix::Bt601),
    };
    let srgb = colour(COLORSPACE_SRGB, YCBCR_ENC_DEFAULT, QUANTIZATION_DEFAULT);
    assert_eq!(srgb, bt601_limited);
    let unset = colour(COLORSPACE_DEFAULT, YCBCR_ENC_DEFAULT, QUANTIZATION_DEFAULT);
    assert_eq!(unset, bt601_limited);
}

#[test]
fn default_values_follow_the_kernels_mapping() {
    let rec709 = colour(COLORSPACE_REC709, YCBCR_ENC_DEFAULT, QUANTIZATION_DEFAULT);
    assert_eq!(rec709.matrix, Some(Matrix::Bt709));
    let p3 = colour(COLORSPACE_DCI_P3, YCBCR_ENC_DEFAULT, QUANTIZATION_DEFAULT);
    assert_eq!(p3.matrix, Some(Matrix::Bt709));
    let jpeg = colour(COLORSPACE_JPEG, YCBCR_ENC_DEFAULT, QUANTIZATION_DEFAULT);
    assert_eq!(
        jpeg,
        Colour {
            range: ColourRange::Full,
            matrix: Some(Matrix::Bt601),
        }
    );
}

#[test]
fn stated_values_override_the_defaults() {
    let stated = colour(COLORSPACE_JPEG, YCBCR_ENC_709, QUANTIZATION_LIM_RANGE);
    assert_eq!(
        stated,
        Colour {
            range: ColourRange::Limited,
            matrix: Some(Matrix::Bt709),
        }
    );
    let full = colour(COLORSPACE_SRGB, YCBCR_ENC_XV601, QUANTIZATION_FULL_RANGE);
    assert_eq!(full.range, ColourRange::Full);
    assert_eq!(full.matrix, Some(Matrix::Bt601));
}

#[test]
fn an_encoding_without_a_matrix_falls_back_to_none() {
    let bt2020 = colour(COLORSPACE_BT2020, YCBCR_ENC_DEFAULT, QUANTIZATION_DEFAULT);
    assert_eq!(bt2020.matrix, None);
    let smpte = colour(
        COLORSPACE_SMPTE240M,
        YCBCR_ENC_DEFAULT,
        QUANTIZATION_DEFAULT,
    );
    assert_eq!(smpte.matrix, None);
}

// --- the loop --------------------------------------------------------------

#[test]
fn frames_are_published_with_their_lengths() {
    let _one = one_at_a_time();
    // `bytesused` beyond one frame (the buffer holds more) is cut to the
    // frame; the white buffer 1 arrives as white.
    let mut script = Script::yuyv();
    script.buffer_length = FRAME * 2;
    script.contents[1].resize((FRAME * 2) as usize, 0);
    let (calls, (running, mut receivers)) = open(&script, |calls| {
        push_frame(calls, 1, FRAME * 2, 0);
    });
    let frame = receivers[0].next_frame(WAIT).unwrap();
    assert!(pixels(&frame).iter().all(|p| p[..3] == [255, 255, 255]));
    wait_requeued(&calls, 1, 2);
    let log = calls.log();
    let dequeue = log.iter().position(|call| *call == dequeue_call()).unwrap();
    assert_eq!(log[dequeue + 1], queued(1));
    let diagnostics = running.diagnostics();
    assert_eq!(diagnostics.last_buffer_code, Some(*b"YUYV"));
    assert_eq!(diagnostics.last_matrix, Some(Matrix::Bt601));
    assert_eq!(refusals(&running), NONE);
}

/// The refusal counters as `[flagged, out_of_bounds, undecoded]`.
fn refusals(running: &Running<Scripted>) -> [u64; 3] {
    let diagnostics = running.diagnostics();
    [
        diagnostics.flagged,
        diagnostics.out_of_bounds,
        diagnostics.undecoded,
    ]
}

/// No frame refused.
const NONE: [u64; 3] = [0, 0, 0];
/// One frame refused, of each kind, in the order of [`refusals`].
const FLAGGED: [u64; 3] = [1, 0, 0];
const OUT_OF_BOUNDS: [u64; 3] = [0, 1, 0];
const UNDECODED: [u64; 3] = [0, 0, 1];

/// `last_buffer_code` and `last_matrix`.
type LastBuffer = (Option<[u8; 4]>, Option<Matrix>);
/// Whether the frame was published, the refusal counters, the last buffer.
type OneFrame = (bool, [u64; 3], LastBuffer);

/// Opens, plays one frame of buffer 0 with `bytesused` and `flags`, and
/// returns whether it was published, the refusal counters, and the last
/// buffer's code and matrix.
fn one_frame(script: &Script, bytesused: u32, flags: u32) -> OneFrame {
    let (calls, (running, mut receivers)) = open(script, |calls| {
        push_frame(calls, 0, bytesused, flags);
    });
    wait_requeued(&calls, 0, 2);
    let published = receivers[0].next_frame(Duration::ZERO).is_ok();
    let diagnostics = running.diagnostics();
    let last = (diagnostics.last_buffer_code, diagnostics.last_matrix);
    (published, refusals(&running), last)
}

/// What [`one_frame`] answers for one buffer of each format.
const YUYV: LastBuffer = (Some(*b"YUYV"), Some(Matrix::Bt601));
const MJPG: LastBuffer = (Some(*b"MJPG"), None);

#[test]
fn an_error_flagged_frame_is_skipped_and_requeued() {
    let _one = one_at_a_time();
    assert_eq!(
        one_frame(&Script::yuyv(), FRAME, BUF_FLAG_ERROR),
        (false, FLAGGED, YUYV)
    );
}

#[test]
fn bytesused_of_zero_is_skipped() {
    let _one = one_at_a_time();
    assert_eq!(
        one_frame(&Script::yuyv(), 0, 0),
        (false, OUT_OF_BOUNDS, YUYV)
    );
}

#[test]
fn bytesused_beyond_the_mapping_is_skipped() {
    let _one = one_at_a_time();
    assert_eq!(
        one_frame(&Script::yuyv(), FRAME + 1, 0),
        (false, OUT_OF_BOUNDS, YUYV)
    );
}

#[test]
fn a_short_yuyv_frame_is_skipped() {
    let _one = one_at_a_time();
    assert_eq!(
        one_frame(&Script::yuyv(), FRAME - 1, 0),
        (false, OUT_OF_BOUNDS, YUYV)
    );
}

#[test]
fn a_whole_frame_is_published() {
    let _one = one_at_a_time();
    assert_eq!(one_frame(&Script::yuyv(), FRAME, 0), (true, NONE, YUYV));
}

#[test]
fn a_frame_is_published_before_its_buffer_is_requeued() {
    let _one = one_at_a_time();
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    push_frame(&calls, 1, FRAME, 0);
    calls.push(Answer::Poll(PollAnswer::UntilWoken));
    // The loop waits in its first `poll` until the open's own QBUFs are
    // done; then requeueing blocks instead, so the frame can arrive only
    // if it was published before its buffer went back.
    calls.hold(&frame_ready());
    let (running, mut receivers) = start_with(&calls, TESTING).unwrap();
    calls.hold(&Answer::QueueBuffer(Ok(())));
    let published = receivers[0].next_frame(WAIT);
    calls.release();
    drop(running);
    assert!(published.is_ok(), "{published:?}");
}

#[test]
fn a_padded_yuyv_stride_is_honoured() {
    let _one = one_at_a_time();
    let stride = WIDTH * 2 + 8;
    let mut script = Script::yuyv();
    script.granted.bytesperline = stride;
    script.granted.sizeimage = stride * HEIGHT;
    script.buffer_length = stride * HEIGHT;
    // White pixels; the padding is black luma with extreme chroma, so any
    // padding byte read as a pixel shows.
    script.contents = vec![yuyv(stride, 235, 0), yuyv(stride, 235, 0)];
    let (_calls, (_running, mut receivers)) = open(&script, |calls| {
        push_frame(calls, 0, stride * HEIGHT, 0);
    });
    let frame = receivers[0].next_frame(WAIT).unwrap();
    let pixels = pixels(&frame);
    assert!(
        pixels.iter().all(|p| p[..3] == [255, 255, 255]),
        "{pixels:?}"
    );
}

/// Opens and plays `then`; returns the first receiver result and the one
/// after it (a short wait, answered by the timeout hook).
fn ended_with(then: impl FnOnce(&Scripted)) -> (Scripted, [Option<CaptureErrorKind>; 2]) {
    let (calls, (_running, mut receivers)) = open(&Script::yuyv(), then);
    let first = kind_of(&receivers[0].next_frame(WAIT));
    wait_parked(&calls);
    let second = kind_of(&receivers[0].next_frame(Duration::from_millis(10)));
    (calls, [first, second])
}

#[test]
fn a_buffer_index_out_of_range_ends_the_stream() {
    let _one = one_at_a_time();
    let (calls, kinds) = ended_with(|calls| {
        calls.push(frame_ready());
        calls.push(dequeued(2, FRAME, 0));
    });
    let other = Some(CaptureErrorKind::Other);
    assert_eq!(kinds, [other, other]);
    let requeued = |call: &Call| matches!(call, Call::QueueBuffer { index: 2, .. });
    assert!(!calls.log().iter().any(requeued));
}

#[test]
fn a_buffer_never_given_or_none_dequeued_is_no_arrival() {
    let _one = one_at_a_time();
    let (calls, (running, mut receivers)) = open(&Script::yuyv(), |calls| {
        calls.push(frame_ready());
        calls.push(Answer::DequeueBuffer(Err(errno(libc::EAGAIN))));
        calls.push(frame_ready());
        calls.push(dequeued(2, FRAME, 0));
    });
    let ended = kind_of(&receivers[0].next_frame(WAIT));
    assert_eq!(ended, Some(CaptureErrorKind::Other));
    wait_parked(&calls);
    let diagnostics = running.diagnostics();
    assert_eq!(diagnostics.last_buffer_code, None);
    assert_eq!(diagnostics.last_matrix, None);
}

#[test]
fn dqbuf_eio_on_every_call_ends_without_spinning() {
    let _one = one_at_a_time();
    let (calls, kinds) = ended_with(|calls| {
        for _ in 0..3 {
            calls.push(frame_ready());
            calls.push(Answer::DequeueBuffer(Err(errno(libc::EIO))));
        }
    });
    let other = Some(CaptureErrorKind::Other);
    assert_eq!(kinds, [other, other]);
    let dequeues = calls.log().iter().filter(|c| **c == dequeue_call()).count();
    assert_eq!(dequeues, 1);
}

#[test]
fn unplug_reports_not_found_until_the_camera_drops() {
    let _one = one_at_a_time();
    // As the kernel answers once the node is unregistered (`v4l2-dev.c`):
    // `poll` error and hang-up without readable, every ioctl `ENODEV`.
    let (calls, (running, mut receivers)) = open(&Script::yuyv(), |calls| {
        calls.push(unregistered());
        calls.push(Answer::DequeueBuffer(Err(errno(libc::ENODEV))));
    });
    let not_found = Some(CaptureErrorKind::NotFound);
    assert_eq!(kind_of(&receivers[0].next_frame(WAIT)), not_found);
    wait_parked(&calls);
    for _ in 0..3 {
        let later = receivers[0].next_frame(Duration::from_millis(10));
        assert_eq!(kind_of(&later), not_found);
    }
    drop(running);
    let closed = kind_of(&receivers[0].next_frame(Duration::ZERO));
    assert_eq!(closed, Some(CaptureErrorKind::Other));
}

/// What `poll` reports for an unregistered node: `EPOLLERR | EPOLLHUP |
/// EPOLLPRI`, never readable.
fn unregistered() -> Answer {
    Answer::Poll(PollAnswer::Now(Ok(Ready {
        device_error: true,
        ..Ready::default()
    })))
}

#[test]
fn a_device_error_then_enodev_is_not_found() {
    let _one = one_at_a_time();
    let (_calls, kinds) = ended_with(|calls| {
        calls.push(unregistered());
        calls.push(Answer::DequeueBuffer(Err(errno(libc::ENODEV))));
    });
    let not_found = Some(CaptureErrorKind::NotFound);
    assert_eq!(kinds, [not_found, not_found]);
}

#[test]
fn a_device_error_with_another_errno_is_other() {
    let _one = one_at_a_time();
    let (_calls, kinds) = ended_with(|calls| {
        calls.push(unregistered());
        calls.push(Answer::DequeueBuffer(Err(errno(libc::EIO))));
    });
    let other = Some(CaptureErrorKind::Other);
    assert_eq!(kinds, [other, other]);
}

#[test]
fn pollerr_alone_is_other() {
    let _one = one_at_a_time();
    // An error with nothing to dequeue.
    let (calls, kinds) = ended_with(|calls| {
        calls.push(unregistered());
        calls.push(Answer::DequeueBuffer(Err(errno(libc::EAGAIN))));
    });
    let other = Some(CaptureErrorKind::Other);
    assert_eq!(kinds, [other, other]);
    let dequeues = calls.log().iter().filter(|c| **c == dequeue_call()).count();
    assert_eq!(dequeues, 1);
}

#[test]
fn poll_eagain_does_not_spin() {
    let _one = one_at_a_time();
    let (calls, kinds) = ended_with(|calls| {
        for _ in 0..(2 * MAX_IDLE_TURNS) {
            calls.push(Answer::Poll(PollAnswer::Now(Err(errno(libc::EAGAIN)))));
        }
    });
    let other = Some(CaptureErrorKind::Other);
    assert_eq!(kinds, [other, other]);
    let device_polls = (calls.log().iter())
        .filter(|call| matches!(call, Call::Poll { device: DEVICE, .. }))
        .count();
    assert_eq!(device_polls, MAX_IDLE_TURNS as usize);
}

#[test]
fn an_ended_stream_releases_the_device_before_the_drop() {
    let _one = one_at_a_time();
    let (calls, (running, mut receivers)) = open(&Script::yuyv(), |calls| {
        calls.push(unregistered());
        calls.push(Answer::DequeueBuffer(Err(errno(libc::ENODEV))));
    });
    wait_parked(&calls);
    // The camera still exists, the device is already closed, in order,
    // before the park; the guard stays until the drop (as on macOS).
    let log = calls.log();
    let at = (log
        .iter()
        .position(|call| matches!(call, Call::StreamOff { .. })))
    .unwrap();
    let park = (log
        .iter()
        .position(|call| matches!(call, Call::Poll { device: Fd(-1), .. })))
    .unwrap();
    let expected = [
        Call::StreamOff {
            fd: DEVICE,
            buffer_type: BUF_TYPE_VIDEO_CAPTURE,
        },
        Call::Munmap { offset: 0 },
        Call::Munmap { offset: 4096 },
        Call::RequestBuffers {
            fd: DEVICE,
            buffer_type: BUF_TYPE_VIDEO_CAPTURE,
            memory: MEMORY_MMAP,
            count: 0,
        },
        Call::Close(DEVICE),
    ];
    assert_eq!(log[at..park], expected);
    let busy = Err(StageError::capture(CaptureErrorKind::Busy));
    assert_eq!(OpenGuard::acquire().map(|_| ()), busy);
    let later = receivers[0].next_frame(Duration::from_millis(10));
    assert_eq!(kind_of(&later), Some(CaptureErrorKind::NotFound));
    drop(running);
    assert!(OpenGuard::acquire().is_ok());
}

/// Starts with the first open held at `held`, lets `start` time out, then
/// releases the open and waits for its teardown; the log from the first
/// call after `StreamOn` (or from the start), wake calls left out.
fn timed_out_at(held: &Answer) -> Vec<Call> {
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(Answer::Poll(PollAnswer::UntilWoken));
    calls.hold(held);
    let opening = calls.clone();
    let result = returns_in_time(move || start_with(&opening, SHORT).map(|_| ()));
    calls.release();
    assert_eq!(result, Err(other()));
    wait_until_free();
    let log = calls.log();
    let on = log.iter().position(|c| matches!(c, Call::StreamOn { .. }));
    (log[on.map_or(0, |at| at + 1)..].iter())
        .filter(|call| !matches!(call, Call::Wake(_) | Call::CloseWake(_)))
        .cloned()
        .collect()
}

/// Held at `STREAMON`, after the open's last look at `closing`: the stream
/// started, and the thread, whose answer nobody takes, turns it off again.
#[test]
fn a_late_open_that_streamed_turns_streaming_off() {
    let _one = one_at_a_time();
    let tail = timed_out_at(&Answer::StreamOn(Ok(())));
    let expected = [
        Call::StreamOff {
            fd: DEVICE,
            buffer_type: BUF_TYPE_VIDEO_CAPTURE,
        },
        Call::Munmap { offset: 0 },
        Call::Munmap { offset: 4096 },
        Call::RequestBuffers {
            fd: DEVICE,
            buffer_type: BUF_TYPE_VIDEO_CAPTURE,
            memory: MEMORY_MMAP,
            count: 0,
        },
        Call::Close(DEVICE),
        Call::Close(WAKE_READ),
    ];
    assert_eq!(tail, expected);
}

/// Held at `QUERYCAP`, before the open's first look at `closing`: once
/// released, nothing is configured.
#[test]
fn a_late_open_held_at_its_query_configures_nothing() {
    let _one = one_at_a_time();
    let log = timed_out_at(&Answer::QueryCapability(Ok(Capability::zeroed())));
    let configuring = |call: &Call| {
        matches!(
            call,
            Call::SetFormat { .. }
                | Call::SetParm { .. }
                | Call::RequestBuffers { .. }
                | Call::StreamOn { .. }
        )
    };
    assert!(!log.iter().any(configuring), "{log:?}");
    assert!(log.ends_with(&[Call::Close(DEVICE), Call::Close(WAKE_READ)]));
}

#[test]
fn a_late_open_never_leaves_the_stream_on() {
    let _one = one_at_a_time();
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(Answer::Poll(PollAnswer::UntilWoken));
    calls.hold(&Answer::SetFormat(Ok(Format::zeroed())));
    let opening = calls.clone();
    let result = returns_in_time(move || start_with(&opening, SHORT).map(|_| ()));
    calls.release();
    assert_eq!(result, Err(other()));
    wait_until_free();
    let log = calls.log();
    let on = (log.iter())
        .filter(|c| matches!(c, Call::StreamOn { .. }))
        .count();
    let off = (log.iter())
        .filter(|c| matches!(c, Call::StreamOff { .. }))
        .count();
    assert_eq!(on, off, "{log:?}");
    assert!(log.contains(&Call::Close(DEVICE)));
}

#[test]
fn pollerr_with_a_frame_still_dequeues_it() {
    let _one = one_at_a_time();
    let (_calls, (_running, mut receivers)) = open(&Script::yuyv(), |calls| {
        calls.push(Answer::Poll(PollAnswer::Now(Ok(Ready {
            frame: true,
            device_error: true,
            woken: false,
        }))));
        calls.push(dequeued(1, FRAME, 0));
        calls.push(Answer::QueueBuffer(Ok(())));
    });
    assert!(receivers[0].next_frame(WAIT).is_ok());
}

#[test]
fn a_poll_timeout_keeps_waiting() {
    let _one = one_at_a_time();
    let (_calls, (_running, mut receivers)) = open(&Script::yuyv(), |calls| {
        for _ in 0..3 {
            calls.push(Answer::Poll(PollAnswer::Now(Ok(Ready::default()))));
        }
        push_frame(calls, 1, FRAME, 0);
    });
    assert!(receivers[0].next_frame(WAIT).is_ok());
}

#[test]
fn a_panic_in_the_loop_ends_in_other() {
    let _one = one_at_a_time();
    // A frame is ready but the script has no `DQBUF` answer: the scripted
    // call panics inside the loop.
    let (_calls, kinds) = ended_with(|calls| calls.push(frame_ready()));
    let other = Some(CaptureErrorKind::Other);
    assert_eq!(kinds, [other, other]);
}

#[test]
fn a_failed_requeue_ends_the_stream() {
    let _one = one_at_a_time();
    let (calls, (_running, mut receivers)) = open(&Script::yuyv(), |calls| {
        calls.push(frame_ready());
        calls.push(dequeued(1, FRAME, 0));
        calls.push(Answer::QueueBuffer(Err(errno(libc::EINVAL))));
    });
    // Taken only once parked: the frame came first, then the error
    // replaced it (newest wins); later waits get it from the hook.
    wait_parked(&calls);
    let other = Some(CaptureErrorKind::Other);
    assert_eq!(kind_of(&receivers[0].next_frame(Duration::ZERO)), other);
    let later = receivers[0].next_frame(Duration::from_millis(10));
    assert_eq!(kind_of(&later), other);
}

#[test]
fn nothing_is_published_after_the_stream_ended() {
    let _one = one_at_a_time();
    let (calls, kinds) = ended_with(|calls| {
        calls.push(frame_ready());
        calls.push(Answer::DequeueBuffer(Err(errno(libc::ENODEV))));
        push_frame(calls, 1, FRAME, 0);
    });
    let not_found = Some(CaptureErrorKind::NotFound);
    assert_eq!(kinds, [not_found, not_found]);
    let dequeues = calls.log().iter().filter(|c| **c == dequeue_call()).count();
    assert_eq!(dequeues, 1);
}

// --- teardown --------------------------------------------------------------

#[test]
fn drop_stops_in_chromiums_order() {
    let _one = one_at_a_time();
    let (calls, (running, _receivers)) = open(&Script::yuyv(), |_| {});
    drop(running);
    let log = calls.log();
    let at = (log
        .iter()
        .position(|call| matches!(call, Call::StreamOff { .. })))
    .unwrap();
    let expected = [
        Call::StreamOff {
            fd: DEVICE,
            buffer_type: BUF_TYPE_VIDEO_CAPTURE,
        },
        Call::Munmap { offset: 0 },
        Call::Munmap { offset: 4096 },
        Call::RequestBuffers {
            fd: DEVICE,
            buffer_type: BUF_TYPE_VIDEO_CAPTURE,
            memory: MEMORY_MMAP,
            count: 0,
        },
        Call::Close(DEVICE),
        Call::Close(WAKE_READ),
    ];
    let tail: Vec<Call> = (log[at..].iter())
        .filter(|call| !matches!(call, Call::Wake(_) | Call::CloseWake(_)))
        .cloned()
        .collect();
    assert_eq!(tail, expected);
    assert!(log.contains(&Call::CloseWake(WAKE_WRITE)));
    // The guard is free once the drop returned.
    assert!(OpenGuard::acquire().is_ok());
}

#[test]
fn drop_returns_when_the_wake_write_fails() {
    let _one = one_at_a_time();
    let (calls, (running, _receivers)) = open(&Script::yuyv(), |_| {});
    calls.fail_wake();
    returns_in_time(move || drop(running));
    // Closing the write end, not a timeout, ended the wait: the scripted
    // `poll` has none.
    assert!(calls.log().contains(&Call::Close(DEVICE)));
}

#[test]
fn drop_returns_within_a_second_when_teardown_hangs() {
    let _one = one_at_a_time();
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(Answer::Poll(PollAnswer::UntilWoken));
    let (running, mut receivers) = start_with(&calls, SHORT).unwrap();
    calls.hold(&Answer::StreamOff(Ok(())));
    returns_in_time(move || drop(running));
    // Every receiver is closed although the teardown hangs, and the guard
    // stays with the thread until it ends.
    let closed = kind_of(&receivers[0].next_frame(Duration::ZERO));
    assert_eq!(closed, Some(CaptureErrorKind::Other));
    let busy = Err(StageError::capture(CaptureErrorKind::Busy));
    assert_eq!(OpenGuard::acquire().map(|_| ()), busy);
    calls.release();
    wait_until_free();
}

// --- the end (ADR-0032) -----------------------------------------------------

/// Polls `ending` at `now` while it says `Ending`, on another thread, and
/// fails rather than hangs when it does not settle within five seconds.
fn settled(mut ending: Box<dyn Ending>, now: Instant) -> (Box<dyn Ending>, EndState) {
    returns_in_time(move || {
        loop {
            match ending.state(now) {
                EndState::Ending => std::thread::yield_now(),
                state => return (ending, state),
            }
        }
    })
}

#[test]
fn an_end_reports_the_threads_finish() {
    let _one = one_at_a_time();
    let (calls, (running, mut receivers)) = open(&Script::yuyv(), |_| {});
    // An arbitrary origin; every time passed is it plus a chosen duration.
    let start = Instant::now();
    let ending = running.end(start);
    // The receivers are closed by the thread's teardown.
    let (mut ending, state) = settled(ending, start);
    assert_eq!(state, EndState::Ended(How::ByItself));
    assert_eq!(
        ending.state(start + END_FINAL_BOUND),
        EndState::Ended(How::ByItself)
    );
    assert!(calls.log().contains(&Call::Close(DEVICE)));
    assert!(OpenGuard::acquire().is_ok());
    let closed = kind_of(&receivers[0].next_frame(Duration::ZERO));
    assert_eq!(closed, Some(CaptureErrorKind::Other));
}

#[test]
fn a_thread_that_does_not_finish_is_not_ended_then_ended() {
    let _one = one_at_a_time();
    let (calls, (running, _receivers)) = open(&Script::yuyv(), |_| {});
    calls.hold(&Answer::StreamOff(Ok(())));
    let start = Instant::now();
    // `end` returns at once although the teardown hangs.
    let mut ending = returns_in_time(move || running.end(start));
    let stream_off = |log: &[Call]| log.iter().any(|c| matches!(c, Call::StreamOff { .. }));
    assert!(calls.wait_for(WAIT, stream_off));
    assert_eq!(ending.state(start), EndState::Ending);
    assert_eq!(ending.state(start + END_FINAL_BOUND), EndState::NotEnded);
    let busy = Err(StageError::capture(CaptureErrorKind::Busy));
    assert_eq!(OpenGuard::acquire().map(|_| ()), busy);
    assert_eq!(ending.state(start + END_FINAL_BOUND), EndState::NotEnded);
    calls.release();
    let late = start + 2 * END_FINAL_BOUND;
    let (_ending, state) = returns_in_time(move || {
        loop {
            match ending.state(late) {
                EndState::NotEnded => std::thread::yield_now(),
                state => return (ending, state),
            }
        }
    });
    assert_eq!(state, EndState::Ended(How::ByItself));
    assert!(OpenGuard::acquire().is_ok());
}

#[test]
fn a_panicking_thread_reads_ended_with_the_guard_released() {
    let _one = one_at_a_time();
    // A frame is ready but there is no `DQBUF` answer: the loop's panic is
    // caught and the device torn down; then the park's `poll` has no
    // answer either, and that panic, outside the loop's catch, ends the
    // thread by unwinding.
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(frame_ready());
    let (running, _receivers) = start_with(&calls, TESTING).unwrap();
    wait_parked(&calls);
    let start = Instant::now();
    let (_ending, state) = settled(running.end(start), start);
    assert_eq!(state, EndState::Ended(How::ByItself));
    assert!(OpenGuard::acquire().is_ok());
}

// --- the two failure modes, through `FrameReceiver` ------------------------

const NEUTRAL: [u8; 4] = [0x80, 0x80, 0x80, 0xFF];

/// Whether the output for `next` is the neutral frame, every pixel.
fn sent_as_neutral(next: &Result<PooledFrame, StageError>) -> bool {
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let mut cover = FakeCover::marker();
    // A plan for the frame when there is one, so only the error decides.
    let plan = match next {
        Ok(frame) => fake_plan(frame.stamp(), PolicyOutput::Covered, &[]),
        Err(_) => CoverPlan::new(),
    };
    let config = PolicyConfig::default();
    let out = OutputLoan::new(buffer.frame_mut());
    let frame = output_for(next, &plan, &config, &mut cover, out);
    let all = frame
        .plane()
        .0
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| *p == NEUTRAL);
    frame.is_neutral() && all
}

#[test]
fn capture_follows_cover_policy_when_the_device_returns_nothing() {
    let _one = one_at_a_time();
    let (_calls, (_running, mut receivers)) = open(&Script::yuyv(), |calls| {
        calls.push(Answer::Poll(PollAnswer::Now(Ok(Ready::default()))));
    });
    let next = receivers[0].next_frame(Duration::from_millis(20));
    assert_eq!(kind_of(&next), Some(CaptureErrorKind::Timeout));
    assert!(sent_as_neutral(&next));
}

#[test]
fn capture_sends_neutral_frame_when_the_device_errors() {
    let _one = one_at_a_time();
    let (_calls, (_running, mut receivers)) = open(&Script::yuyv(), |calls| {
        calls.push(frame_ready());
        calls.push(Answer::DequeueBuffer(Err(errno(libc::EIO))));
    });
    let next = receivers[0].next_frame(WAIT);
    assert_eq!(kind_of(&next), Some(CaptureErrorKind::Other));
    assert!(sent_as_neutral(&next));
}

// --- allocation ------------------------------------------------------------

#[test]
fn the_yuyv_frame_path_does_not_allocate() {
    const FRAMES: usize = 50;
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    for turn in 0..=FRAMES {
        push_frame(&calls, (turn % 2) as u32, FRAME, 0);
    }
    calls.reserve_log(4 * FRAMES + 8);
    let (read, _write) = calls.wake_pipe().unwrap();
    let (mut publisher, mut receivers) = hand_off(size(), NonZeroU8::MIN, None).unwrap();
    let closing = AtomicBool::new(false);
    let mut device = open_device(&calls, &node(), request(), &closing, None).unwrap();
    let shared = Shared::new(&publisher, None);
    let mut stream = Stream {
        publisher: &mut publisher,
        device: &mut device,
        wake: &read,
        shared: &shared,
        idle_turns: 0,
    };
    // The first frame starts a generation; it is not the steady state.
    assert_eq!(stream.step(), Flow::Next);
    drop(receivers[0].next_frame(Duration::ZERO));
    let counted = allocations_in(|| {
        for _ in 0..FRAMES {
            assert_eq!(stream.step(), Flow::Next);
            drop(receivers[0].next_frame(Duration::ZERO));
        }
    });
    assert_eq!(counted, 0);
    assert_eq!(shared.skipped.load(Relaxed), 0);
    assert_eq!(shared.flagged.load(Relaxed), 0);
    assert_eq!(shared.undecoded.load(Relaxed), 0);
    assert!(shared.seen.load(Relaxed));
}

// --- the park's `poll` on the wake pipe alone ------------------------------

#[test]
fn a_negative_device_is_ignored_by_the_scripted_poll() {
    let calls = Scripted::new();
    let everything = Ready {
        frame: true,
        device_error: true,
        woken: false,
    };
    calls.push(Answer::Poll(PollAnswer::Now(Ok(everything))));
    let wake = WakeRead(Fd(1));
    let ready = calls.poll(Fd(-1), &wake, Duration::ZERO);
    assert_eq!(ready, Ok(Ready::default()));
}

#[test]
fn a_negative_device_is_ignored_by_the_real_poll() {
    let calls = crate::linux::calls::Real;
    let (read, write) = calls.wake_pipe().unwrap();
    let idle = calls.poll(Fd(-1), &read, Duration::ZERO);
    assert_eq!(idle, Ok(Ready::default()));
    // Closing the write end alone ends the park: the read end hangs up.
    calls.close_wake(write).unwrap();
    let hung_up = calls.poll(Fd(-1), &read, Duration::from_secs(5));
    let woken = Ready {
        woken: true,
        ..Ready::default()
    };
    assert_eq!(hung_up, Ok(woken));
    calls.close(read.fd()).unwrap();
}

// --- Motion-JPEG -------------------------------------------------------------

/// What a UVC camera's buffer holds past a frame: zeros.
const JPEG_PADDING: u32 = 64;

impl Script {
    /// A Motion-JPEG-only camera of `size` at 30 fps granting two buffers,
    /// each holding `jpeg` followed by zeros.
    fn mjpeg(jpeg: &[u8], size: FrameSize) -> Script {
        let length = u32::try_from(jpeg.len()).unwrap() + JPEG_PADDING;
        let mut frame = jpeg.to_vec();
        frame.resize(length as usize, 0);
        let mut granted = PixFormat::zeroed();
        granted.width = size.width();
        granted.height = size.height();
        granted.pixelformat = PIX_FMT_MJPEG;
        granted.sizeimage = length;
        granted.colorspace = COLORSPACE_JPEG;
        Script {
            pixel_format: PIX_FMT_MJPEG,
            size,
            granted,
            buffer_length: length,
            contents: vec![frame.clone(), frame],
            ..Script::yuyv()
        }
    }
}

/// The 64x16 bands without Huffman tables, as most UVC cameras send them.
fn bands() -> Vec<u8> {
    mjpeg_tests::without_tables(mjpeg_tests::BANDS_420)
}

fn bands_len() -> u32 {
    u32::try_from(bands().len()).unwrap()
}

fn mjpeg_script() -> Script {
    Script::mjpeg(&bands(), mjpeg_tests::size(64, 16))
}

#[test]
fn a_motion_jpeg_camera_publishes_decoded_frames() {
    let _one = one_at_a_time();
    let (calls, (running, mut receivers)) = open(&mjpeg_script(), |calls| {
        push_frame(calls, 1, bands_len(), 0);
    });
    let frame = receivers[0].next_frame(WAIT).unwrap();
    assert_eq!(frame.frame().size(), mjpeg_tests::size(64, 16));
    // The first band is red: in BGRA blue and green low, red high.
    let first = pixels(&frame)[8 * 64 + 8];
    assert!(
        first[0] < 40 && first[1] < 40 && first[2] > 215,
        "{first:?}"
    );
    let asked = |call: &Call| {
        matches!(
            call,
            Call::SetFormat {
                pixel_format: PIX_FMT_MJPEG,
                ..
            }
        )
    };
    assert!(calls.log().iter().any(asked));
    // `pool_drops` is written after the publish: read the diagnostics
    // once the buffer is back.
    wait_requeued(&calls, 1, 2);
    let diagnostics = running.diagnostics();
    assert_eq!(diagnostics.active.code, *b"MJPG");
    assert_eq!(diagnostics.requested_code, *b"MJPG");
    assert_eq!(diagnostics.last_buffer_code, Some(*b"MJPG"));
    assert_eq!(diagnostics.last_matrix, None);
    assert_eq!(refusals(&running), NONE);
}

#[test]
fn a_motion_jpeg_frame_with_its_padding_is_published() {
    let _one = one_at_a_time();
    let whole = bands_len() + JPEG_PADDING;
    assert_eq!(one_frame(&mjpeg_script(), whole, 0), (true, NONE, MJPG));
}

#[test]
fn a_truncated_motion_jpeg_frame_is_skipped_counted_and_requeued() {
    let _one = one_at_a_time();
    // 4:2:2 at 64x16 has two MCU rows; half the bytes end in the first.
    let jpeg = mjpeg_tests::without_tables(mjpeg_tests::BANDS_422_RESTART);
    let script = Script::mjpeg(&jpeg, mjpeg_tests::size(64, 16));
    let half = u32::try_from(jpeg.len() / 2).unwrap();
    assert_eq!(one_frame(&script, half, 0), (false, UNDECODED, MJPG));
}

#[test]
fn an_error_flagged_motion_jpeg_frame_is_skipped() {
    let _one = one_at_a_time();
    let flagged = one_frame(&mjpeg_script(), bands_len(), BUF_FLAG_ERROR);
    assert_eq!(flagged, (false, FLAGGED, MJPG));
}

#[test]
fn a_motion_jpeg_frame_of_another_size_is_skipped() {
    let _one = one_at_a_time();
    let other = mjpeg_tests::claiming(&bands(), 64, 8);
    let script = Script::mjpeg(&other, mjpeg_tests::size(64, 16));
    assert_eq!(one_frame(&script, bands_len(), 0), (false, UNDECODED, MJPG));
}

#[test]
fn bad_motion_jpeg_frames_in_a_row_never_end_the_stream() {
    const BAD: u32 = 25;
    let _one = one_at_a_time();
    let (_calls, (running, mut receivers)) = open(&mjpeg_script(), |calls| {
        for turn in 0..BAD {
            push_frame(calls, turn % 2, bands_len() / 2, 0);
        }
        push_frame(calls, 1, bands_len(), 0);
    });
    let frame = receivers[0].next_frame(WAIT);
    assert!(frame.is_ok(), "{frame:?}");
    assert_eq!(refusals(&running), [0, 0, u64::from(BAD)]);
}

#[test]
fn each_refusal_moves_only_its_own_counter() {
    let _one = one_at_a_time();
    let beyond = bands_len() + JPEG_PADDING + 1;
    let (_calls, (running, mut receivers)) = open(&mjpeg_script(), |calls| {
        // Flagged and empty: the flag is read before the length. No count
        // is 1, so a counter set rather than added to shows.
        push_frame(calls, 0, 0, BUF_FLAG_ERROR);
        push_frame(calls, 1, bands_len(), BUF_FLAG_ERROR);
        push_frame(calls, 1, 0, 0);
        push_frame(calls, 0, 0, 0);
        push_frame(calls, 0, beyond, 0);
        for turn in 0..4 {
            push_frame(calls, turn % 2, bands_len() / 2, 0);
        }
        push_frame(calls, 0, bands_len(), 0);
    });
    let frame = receivers[0].next_frame(WAIT);
    assert!(frame.is_ok(), "{frame:?}");
    assert_eq!(refusals(&running), [2, 3, 4]);
}

#[test]
fn motion_jpeg_capture_follows_cover_policy_when_the_device_returns_nothing() {
    let _one = one_at_a_time();
    let (_calls, (_running, mut receivers)) = open(&mjpeg_script(), |calls| {
        calls.push(Answer::Poll(PollAnswer::Now(Ok(Ready::default()))));
    });
    let next = receivers[0].next_frame(Duration::from_millis(20));
    assert_eq!(kind_of(&next), Some(CaptureErrorKind::Timeout));
    assert!(sent_as_neutral(&next));
}

#[test]
fn motion_jpeg_capture_sends_neutral_frame_when_the_decoder_errors() {
    let _one = one_at_a_time();
    // Every frame fails to decode: each is skipped, nothing is published,
    // and the receiver's wait ends in its timeout, the neutral frame.
    let (calls, (running, mut receivers)) = open(&mjpeg_script(), |calls| {
        for turn in 0..3 {
            push_frame(calls, turn % 2, bands_len() / 2, 0);
        }
    });
    wait_requeued(&calls, 0, 3);
    let next = receivers[0].next_frame(Duration::from_millis(20));
    assert_eq!(kind_of(&next), Some(CaptureErrorKind::Timeout));
    assert!(sent_as_neutral(&next));
    // A refused buffer still arrived.
    let diagnostics = running.diagnostics();
    assert_eq!(diagnostics.last_buffer_code, Some(*b"MJPG"));
    assert_eq!(diagnostics.last_matrix, None);
    assert_eq!(refusals(&running), [0, 0, 3]);
}

/// Allocations `zune-jpeg` 0.5.15 makes decoding the 1280x720 fixture
/// without tables (the `AVI1` path builds the standard tables) to BGRA:
/// 17, measured in an aarch64 Linux container, the figure ADR-0016
/// recorded for a frame with tables. The frame path is held to it.
const DECODE_ALLOCATIONS: usize = 17;

#[test]
fn the_motion_jpeg_frame_path_allocates_only_inside_the_decode() {
    const FRAMES: usize = 10;
    let _one = one_at_a_time();
    let jpeg = mjpeg_tests::without_tables(mjpeg_tests::BANDS_720P);
    let hd = mjpeg_tests::size(1280, 720);
    // The decoder's own count, on the marked frame with the same options.
    let mut scratch = vec![0; jpeg.len() + 9];
    let marked = mjpeg::with_marker(&jpeg, &mut scratch).unwrap();
    let mut out = vec![0; 1280 * 720 * 4];
    let inside = allocations_in(|| {
        let cursor = zune_jpeg::zune_core::bytestream::ZCursor::new(marked);
        let mut decoder = zune_jpeg::JpegDecoder::new_with_options(cursor, mjpeg::options(hd));
        assert!(decoder.decode_into(&mut out).is_ok());
    });
    assert!(inside <= DECODE_ALLOCATIONS, "the decode made {inside}");
    let mut alone = mjpeg::Decoder::new(hd, u32::try_from(jpeg.len()).unwrap()).unwrap();
    let wrapped = allocations_in(|| assert!(alone.decode(&jpeg).is_some()));
    assert_eq!(wrapped, inside, "the decoder's wrapper allocated");
    let calls = Scripted::new();
    Script::mjpeg(&jpeg, hd).push(&calls);
    let used = u32::try_from(jpeg.len()).unwrap();
    for turn in 0..=FRAMES {
        push_frame(&calls, (turn % 2) as u32, used, 0);
    }
    // Room for the open's calls too, which are logged after this.
    calls.reserve_log(4 * FRAMES + 64);
    let (read, _write) = calls.wake_pipe().unwrap();
    let (mut publisher, mut receivers) = hand_off(hd, NonZeroU8::MIN, None).unwrap();
    let closing = AtomicBool::new(false);
    let mut device = open_device(&calls, &node(), request_of(hd), &closing, None).unwrap();
    let shared = Shared::new(&publisher, None);
    let mut stream = Stream {
        publisher: &mut publisher,
        device: &mut device,
        wake: &read,
        shared: &shared,
        idle_turns: 0,
    };
    // The first frame starts a generation; it is not the steady state.
    assert_eq!(stream.step(), Flow::Next);
    drop(receivers[0].next_frame(Duration::ZERO));
    for _ in 0..FRAMES {
        let counted = allocations_in(|| {
            assert_eq!(stream.step(), Flow::Next);
        });
        let taken = allocations_in(|| {
            drop(receivers[0].next_frame(Duration::ZERO));
        });
        assert_eq!(
            (counted, taken),
            (inside, 0),
            "Garim's code around the decode allocated"
        );
    }
    assert_eq!(shared.skipped.load(Relaxed), 0);
    assert_eq!(shared.flagged.load(Relaxed), 0);
    assert_eq!(shared.undecoded.load(Relaxed), 0);
}

#[test]
fn a_header_claiming_a_huge_picture_is_skipped_without_a_large_allocation() {
    let jpeg = mjpeg_tests::without_tables(mjpeg_tests::BANDS_720P);
    let huge = mjpeg_tests::claiming(&jpeg, 16_000, 16_000);
    let mut decoder = mjpeg::Decoder::new(mjpeg_tests::size(1280, 720), 64 * 1024).unwrap();
    let mut decoded = true;
    let largest = largest_allocation_in(|| decoded = decoder.decode(&huge).is_some());
    assert!(!decoded);
    // A 1280x720 BGRA picture is 3.6 MB, a 16000x16000 one 1 GB.
    assert!(largest < 1 << 20, "{largest} bytes");
}

// The reopen (ADR-0013), with the helpers above.
#[path = "reopen_tests.rs"]
mod reopen_tests;
