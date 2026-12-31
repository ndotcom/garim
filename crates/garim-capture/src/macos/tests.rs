// SPDX-License-Identifier: GPL-3.0-or-later
//! The backend against the real frameworks, with no camera: pixel buffers
//! and sample buffers built over test-owned memory, sessions with no
//! device, and notifications posted by the test. No test opens a device or
//! asks for permission.

use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::ffi::c_void;
use std::num::{NonZeroU8, NonZeroU32};
use std::ops::Range;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use garim_core::test_support::{FakeCover, fake_plan, fixed_generation};
use garim_core::{
    CaptureErrorKind, CaptureTime, CoverPlan, CoverRegion, FrameBuffer, FrameSize, OutputLoan,
    PixelFormat, PixelRect, PolicyConfig, PolicyOutput, StageError, TrackId,
};
use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, NSObject};
use objc2_av_foundation::{
    AVCaptureConnection, AVCaptureDeviceWasDisconnectedNotification, AVCaptureOutput,
    AVCaptureSession, AVCaptureSessionErrorKey, AVCaptureSessionRuntimeErrorNotification,
    AVCaptureSessionWasInterruptedNotification, AVCaptureVideoDataOutput, AVFoundationErrorDomain,
};
use objc2_av_foundation::{AVVideoScalingModeKey, AVVideoScalingModeResizeAspectFill};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{
    CMSampleBuffer, CMSampleTimingInfo, CMVideoFormatDescription,
    CMVideoFormatDescriptionCreateForImageBuffer, kCMTimeInvalid,
};
use objc2_core_video::{
    CVAttachmentMode, CVPixelBuffer, CVPixelBufferCreateWithBytes,
    CVPixelBufferCreateWithPlanarBytes, kCVImageBufferYCbCrMatrix_ITU_R_601_4,
    kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVImageBufferYCbCrMatrix_SMPTE_240M_1995,
    kCVImageBufferYCbCrMatrixKey, kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelBufferWidthKey, kCVReturnSuccess,
};
use objc2_foundation::{
    NSDictionary, NSError, NSNotification, NSNotificationCenter, NSNotificationName, NSNumber,
    NSString, NSUnderlyingErrorKey,
};

use super::choose::{Scaled, kind_for_code};
use super::delegate::{
    LockedPixelBuffer, Shared, StateReport, guarded, matrix_of, on_pixel_buffer, on_sample,
    test_seams,
};
use super::reopen::Found;
use super::session::{
    SessionParts, check_silence, codes_of, error_codes, new_hand_off, observe, set_delegate,
};
use super::{AvFoundation, open_error, video_settings};
use crate::capture::{Capture, CaptureRequest, DeviceId, ReopenCause};
use crate::convert::{ColourRange, Matrix, Plane, SourcePicture, SourcePlanes};
use crate::fake::{FakeCapture, FakePicture, Layout, open_fake};
use crate::handoff::{FrameReceiver, PooledFrame, hand_off, output_for};
use crate::open_guard::OpenGuard;
use crate::process::records::ChildState;
use log_count::count_warnings;

// --- the counting allocator: `rust.md`'s `unsafe` rule allows test code a
// counting `GlobalAlloc` (approved by the maintainer on 2026-11-30) ------

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    // `const` initialisation with no destructor: reading it never allocates.
    static ARMED: Cell<bool> = const { Cell::new(false) };
}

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

// --- helpers ---------------------------------------------------------------

/// Tests that take the process-wide one-camera flag run one at a time
/// under `cargo test`, which runs tests on threads of one process.
static OPEN_FLAG: Mutex<()> = Mutex::new(());

fn open_flag() -> MutexGuard<'static, ()> {
    OPEN_FLAG.lock().unwrap_or_else(PoisonError::into_inner)
}

const NO_SUCH_DEVICE: &str = "garim-test-no-such-device";

fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

fn other() -> StageError {
    StageError::capture(CaptureErrorKind::Other)
}

fn request(output: FrameSize) -> CaptureRequest {
    CaptureRequest {
        output_size: output,
        fps: NonZeroU32::new(30).unwrap(),
        consumers: NonZeroU8::MIN,
        when_gone: crate::capture::WhenGone::OpenDefault,
    }
}

/// A `Shared` with `consumers` receivers of `output`-sized frames, as the
/// host's own process has it (no report).
fn new_shared(output: FrameSize, consumers: u8) -> (Arc<Shared>, Vec<FrameReceiver>) {
    new_reporting_shared(output, consumers, None)
}

/// [`new_shared`] with `report` as its report (`Some` as a camera opened in
/// a capture child has it). No timeout hook, so an empty look is a plain
/// timeout and never queries a device.
fn new_reporting_shared(
    output: FrameSize,
    consumers: u8,
    report: Option<StateReport>,
) -> (Arc<Shared>, Vec<FrameReceiver>) {
    let (publisher, receivers) =
        hand_off(output, NonZeroU8::new(consumers).unwrap(), None).unwrap();
    let shared = Shared::new(publisher, no_device, report);
    (Arc::new(shared), receivers)
}

/// A lookup that finds no device, for any id and cause.
fn no_device(_: &str, _: ReopenCause) -> Result<Option<Found>, StageError> {
    Ok(None)
}

/// A pixel buffer over test-owned memory, with no release callback. The
/// buffer is declared first, so it is released before its memory.
struct TestBuffer {
    buffer: CFRetained<CVPixelBuffer>,
    backing: Vec<u8>,
}

impl TestBuffer {
    fn memory(&self) -> Range<usize> {
        let start = self.backing.as_ptr().addr();
        start..start + self.backing.len()
    }
}

/// Every plane of `picture`, each with its last row's padding filled in.
fn planes_of(picture: &SourcePicture<'_>) -> Vec<(Vec<u8>, usize)> {
    let full = |plane: Plane<'_>, rows: u32| {
        let mut bytes = plane.bytes.to_vec();
        bytes.resize(plane.stride * rows as usize, 0xA5);
        (bytes, plane.stride)
    };
    let height = picture.size.height();
    match picture.planes {
        SourcePlanes::Nv12 { y, uv } => vec![full(y, height), full(uv, height / 2)],
        SourcePlanes::Uyvy(plane) | SourcePlanes::Yuy2(plane) | SourcePlanes::Bgra(plane) => {
            vec![full(plane, height)]
        }
    }
}

fn adopt(status: i32, out: *mut CVPixelBuffer) -> CFRetained<CVPixelBuffer> {
    assert_eq!(
        status, kCVReturnSuccess,
        "CoreVideo refused the test buffer"
    );
    // SAFETY: on success the create function returned a +1 buffer.
    unsafe { CFRetained::from_raw(NonNull::new(out).unwrap()) }
}

/// A packed pixel buffer of `code` over a copy of `picture`'s plane.
fn packed_buffer(picture: &SourcePicture<'_>, code: [u8; 4]) -> TestBuffer {
    let (mut backing, stride) = planes_of(picture).remove(0);
    let mut out = ptr::null_mut();
    // SAFETY: `backing` holds `stride * height` bytes and outlives the
    // buffer (see `TestBuffer`); no release callback is given.
    let status = unsafe {
        CVPixelBufferCreateWithBytes(
            None,
            picture.size.width() as usize,
            picture.size.height() as usize,
            u32::from_be_bytes(code),
            NonNull::new(backing.as_mut_ptr().cast::<c_void>()).unwrap(),
            stride,
            None,
            ptr::null_mut(),
            None,
            NonNull::from(&mut out),
        )
    };
    let buffer = adopt(status, out);
    TestBuffer { buffer, backing }
}

/// A two-plane pixel buffer of `code` over one copy of `picture`'s planes,
/// plane 1 right after plane 0, with `data_size` (the whole copy when
/// `None`) and no `dataPtr`.
fn planar_buffer(
    picture: &SourcePicture<'_>,
    code: [u8; 4],
    data_size: Option<usize>,
) -> TestBuffer {
    let planes = planes_of(picture);
    let (width, height) = (
        picture.size.width() as usize,
        picture.size.height() as usize,
    );
    let mut backing = [planes[0].0.as_slice(), planes[1].0.as_slice()].concat();
    let base = backing.as_mut_ptr();
    let mut bases = [
        base.cast::<c_void>(),
        base.wrapping_add(planes[0].0.len()).cast(),
    ];
    let mut widths = [width, width / 2];
    let mut heights = [height, height / 2];
    let mut strides = [planes[0].1, planes[1].1];
    let mut out = ptr::null_mut();
    // SAFETY: every array has two entries; both planes lie in `backing`,
    // which outlives the buffer (see `TestBuffer`); no release callback.
    let status = unsafe {
        CVPixelBufferCreateWithPlanarBytes(
            None,
            width,
            height,
            u32::from_be_bytes(code),
            ptr::null_mut(),
            data_size.unwrap_or(backing.len()),
            2,
            NonNull::from(&mut bases).cast(),
            NonNull::from(&mut widths).cast(),
            NonNull::from(&mut heights).cast(),
            NonNull::from(&mut strides).cast(),
            None,
            ptr::null_mut(),
            None,
            NonNull::from(&mut out),
        )
    };
    let buffer = adopt(status, out);
    TestBuffer { buffer, backing }
}

/// A bar picture of `layout` at `source`, padded by 24 bytes a row.
fn bars(layout: Layout, source: FrameSize, range: ColourRange) -> FakePicture {
    let mut picture = FakePicture::from_fn(layout, source, |plane, row, column| {
        (column * 7 + row * 13 + plane * 29) as u8
    })
    .padded(24);
    picture.range = range;
    picture
}

/// The five codes the backend reads, each with its layout and range.
const CODES: [([u8; 4], Layout, ColourRange); 5] = [
    (*b"420v", Layout::Nv12, ColourRange::Limited),
    (*b"420f", Layout::Nv12, ColourRange::Full),
    (*b"2vuy", Layout::Uyvy, ColourRange::Limited),
    (*b"yuvs", Layout::Yuy2, ColourRange::Limited),
    (*b"BGRA", Layout::Bgra, ColourRange::Full),
];

fn buffer_for(picture: &SourcePicture<'_>, code: [u8; 4], layout: Layout) -> TestBuffer {
    match layout {
        Layout::Nv12 => planar_buffer(picture, code, None),
        _ => packed_buffer(picture, code),
    }
}

fn rows_of(frame: &PooledFrame) -> Vec<Vec<u8>> {
    let view = frame.frame();
    (0..view.size().height())
        .map(|y| view.row(y).unwrap().to_vec())
        .collect()
}

/// Every receiver's next item.
fn take_all(receivers: &mut [FrameReceiver]) -> Vec<Result<PooledFrame, StageError>> {
    receivers
        .iter_mut()
        .map(|receiver| receiver.next_frame(Duration::ZERO))
        .collect()
}

// --- clock ------------------------------------------------------------------------

#[test]
fn capture_now_never_goes_back() {
    // Reads the real clock, unlike other tests: that reading is the whole job, and `>=` on a clock that never goes back cannot flake.
    let first = crate::capture_now();
    let second = crate::capture_now();
    assert!(second >= first);
    assert!(first.as_duration() > Duration::ZERO);
}

// --- open, the hook -------------------------------------------------------

#[test]
fn opening_an_unknown_device_is_not_found() {
    let _flag = open_flag();
    let not_found = StageError::capture(CaptureErrorKind::NotFound);
    let id = DeviceId(String::from(NO_SUCH_DEVICE));
    assert_eq!(AvFoundation.formats(&id), Err(not_found));
    let opened = AvFoundation.open(&id, request(size(64, 32)));
    assert_eq!(opened.err(), Some(not_found));
    // The flag was released on the way out: a second try is not `Busy`.
    let opened = AvFoundation.open(&id, request(size(64, 32)));
    assert_eq!(opened.err(), Some(not_found));
}

#[test]
fn second_open_while_one_is_open_is_busy() {
    let _flag = open_flag();
    let id = DeviceId(String::from(NO_SUCH_DEVICE));
    let held = OpenGuard::acquire().unwrap();
    let opened = AvFoundation.open(&id, request(size(64, 32)));
    assert_eq!(
        opened.err(),
        Some(StageError::capture(CaptureErrorKind::Busy))
    );
    drop(held);
    let opened = AvFoundation.open(&id, request(size(64, 32)));
    assert_eq!(
        opened.err(),
        Some(StageError::capture(CaptureErrorKind::NotFound))
    );
}

#[test]
fn timeout_hook_reports_not_found_for_a_missing_device() {
    let not_found = StageError::capture(CaptureErrorKind::NotFound);
    // The product's lookup: an id of no device, asked for by the hook
    // (never the user's cause), so no other camera is looked up.
    let (shared, mut receivers) =
        new_hand_off(size(64, 32), NonZeroU8::MIN, super::find_camera, None).unwrap();
    shared.begin_session(NO_SUCH_DEVICE, 0);
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(not_found)
    );
    // The finding sticks, so a timeout within the query limit says so too.
    assert!(shared.disconnected.load(Ordering::Relaxed));
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(not_found)
    );
}

// --- the frame path ---------------------------------------------------------

#[test]
fn each_pixel_format_reads_padded_rows_like_task_1() {
    let output = size(64, 32);
    for (code, layout, range) in CODES {
        let picture = bars(layout, size(64, 36), range);
        let test = buffer_for(&picture.picture(), code, layout);
        let (shared, mut receivers) = new_shared(output, 1);
        on_pixel_buffer(&shared, &test.buffer, at(1));
        let ours = receivers[0].next_frame(Duration::ZERO).unwrap();

        let capture = FakeCapture::new();
        let (mut camera, mut oracle) = open_fake(&capture, output, NonZeroU8::MIN).unwrap();
        camera.deliver(&picture.picture(), at(1));
        let expected = oracle[0].next_frame(Duration::ZERO).unwrap();
        assert_eq!(rows_of(&ours), rows_of(&expected), "{code:?}");
    }
}

#[test]
fn plane_slices_never_exceed_the_pixel_buffer() {
    for (code, layout, range) in CODES {
        let picture = bars(layout, size(64, 36), range);
        let test = buffer_for(&picture.picture(), code, layout);
        let memory = test.memory();
        let locked = LockedPixelBuffer::read_only(&test.buffer).unwrap();
        let planes = if layout == Layout::Nv12 { 2 } else { 1 };
        for index in 0..planes {
            let plane = locked.plane(index).unwrap();
            let start = plane.bytes.as_ptr().addr();
            assert!(memory.contains(&start), "{code:?} plane {index}");
            assert!(
                start + plane.bytes.len() <= memory.end,
                "{code:?} plane {index}"
            );
        }
        assert_eq!(locked.plane(planes).err(), Some(other()));
    }
}

#[test]
fn planar_buffer_smaller_than_stride_times_rows_is_other() {
    let picture = bars(Layout::Nv12, size(64, 32), ColourRange::Limited);
    let planes = planes_of(&picture.picture());
    // The data ends inside plane 1's last row.
    let short = planes[0].0.len() + planes[1].0.len() - planes[1].1 + 8;
    let test = planar_buffer(&picture.picture(), *b"420v", Some(short));
    {
        let locked = LockedPixelBuffer::read_only(&test.buffer).unwrap();
        assert!(locked.plane(0).is_ok());
        assert_eq!(locked.plane(1).err(), Some(other()));
    }
    let (shared, mut receivers) = new_shared(size(64, 32), 2);
    on_pixel_buffer(&shared, &test.buffer, at(1));
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(other()));
    }
    assert_eq!(shared.out_of_bounds.load(Ordering::Relaxed), 1);
}

#[test]
fn zero_data_size_is_other() {
    let picture = bars(Layout::Nv12, size(64, 32), ColourRange::Limited);
    let test = planar_buffer(&picture.picture(), *b"420v", Some(0));
    let locked = LockedPixelBuffer::read_only(&test.buffer).unwrap();
    assert_eq!(locked.plane(0).err(), Some(other()));
    assert_eq!(locked.plane(1).err(), Some(other()));
}

#[test]
fn matrix_attachment_maps_601_709_else_none() {
    let picture = bars(Layout::Nv12, size(64, 32), ColourRange::Limited);
    let test = planar_buffer(&picture.picture(), *b"420v", None);
    assert_eq!(matrix_of(&test.buffer), None);
    // SAFETY: CoreVideo's constant strings.
    let (key, cases) = unsafe {
        (
            kCVImageBufferYCbCrMatrixKey,
            [
                (kCVImageBufferYCbCrMatrix_ITU_R_709_2, Some(Matrix::Bt709)),
                (kCVImageBufferYCbCrMatrix_ITU_R_601_4, Some(Matrix::Bt601)),
                (kCVImageBufferYCbCrMatrix_SMPTE_240M_1995, None),
            ],
        )
    };
    for (value, expected) in cases {
        // SAFETY: a live buffer, a CoreVideo key and a CFString value.
        unsafe {
            test.buffer
                .set_attachment(key, value, CVAttachmentMode::ShouldPropagate)
        };
        assert_eq!(matrix_of(&test.buffer), expected);
    }
}

/// A ready sample buffer around `buffer`, with no timing.
fn sample_of(buffer: &CVPixelBuffer) -> CFRetained<CMSampleBuffer> {
    let mut description: *const CMVideoFormatDescription = ptr::null();
    // SAFETY: a live image buffer and a valid out-pointer.
    let status = unsafe {
        CMVideoFormatDescriptionCreateForImageBuffer(None, buffer, NonNull::from(&mut description))
    };
    assert_eq!(status, 0);
    // SAFETY: on success the function returned a +1 description.
    let description =
        unsafe { CFRetained::from_raw(NonNull::new(description.cast_mut()).unwrap()) };
    // SAFETY: CoreMedia's constant.
    let invalid = unsafe { kCMTimeInvalid };
    let timing = CMSampleTimingInfo {
        duration: invalid,
        presentationTimeStamp: invalid,
        decodeTimeStamp: invalid,
    };
    let mut sample = ptr::null_mut();
    // SAFETY: the description was made from this buffer; the timing and
    // the out-pointer are valid locals.
    let status = unsafe {
        CMSampleBuffer::create_ready_with_image_buffer(
            None,
            buffer,
            &description,
            NonNull::from(&timing),
            NonNull::from(&mut sample),
        )
    };
    assert_eq!(status, 0);
    // SAFETY: on success the function returned a +1 sample buffer.
    unsafe { CFRetained::from_raw(NonNull::new(sample).unwrap()) }
}

#[test]
fn delegate_publishes_a_synthetic_sample_buffer() {
    let picture = bars(Layout::Nv12, size(64, 32), ColourRange::Limited);
    let test = planar_buffer(&picture.picture(), *b"420v", None);
    let sample = sample_of(&test.buffer);
    let (shared, mut receivers) = new_shared(size(64, 32), 2);
    on_sample(&shared, &sample);
    let frames: Vec<_> = take_all(&mut receivers)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_eq!(frames[0].stamp(), frames[1].stamp());
    assert_eq!(frames[0].stamp().sequence(), 0);
    assert_eq!(super::delegate::last_code(&shared), Some(*b"420v"));
}

#[test]
fn closed_shared_publishes_nothing() {
    let picture = bars(Layout::Bgra, size(64, 32), ColourRange::Full);
    let test = packed_buffer(&picture.picture(), *b"BGRA");
    let (shared, mut receivers) = new_shared(size(64, 32), 2);
    let publisher = shared.publisher().take();
    drop(publisher);
    on_pixel_buffer(&shared, &test.buffer, at(1));
    shared.fail(StageError::capture(CaptureErrorKind::NotFound));
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(other()));
    }
}

#[test]
fn panic_in_the_frame_path_becomes_other() {
    let (shared, mut receivers) = new_shared(size(64, 32), 2);
    guarded(&shared, || panic!("planted"));
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(other()));
    }
}

// --- notifications and tear-down -------------------------------------------

/// Posts a session runtime error with `code`, as AVFoundation does.
fn post_runtime_error(session: &AVCaptureSession, code: isize) {
    // SAFETY: AVFoundation's constant strings.
    let (domain, key, name) = unsafe {
        (
            AVFoundationErrorDomain.unwrap(),
            AVCaptureSessionErrorKey,
            AVCaptureSessionRuntimeErrorNotification,
        )
    };
    // SAFETY: a class method with a live domain and no user info.
    let error = unsafe { NSError::errorWithDomain_code_userInfo(domain, code, None) };
    let value: &AnyObject = &error;
    let info = NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[value]);
    // SAFETY: an `NSDictionary`'s generic types are not checked at run
    // time; the centre reads it as a plain dictionary.
    let info: Retained<NSDictionary> = unsafe { Retained::cast_unchecked(info) };
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: a live name, object and dictionary.
    unsafe { center.postNotificationName_object_userInfo(name, Some(session), Some(&info)) };
}

/// An error in `domain` with `code` and, when given, `underlying` under
/// `underlying_key`.
fn error_with(
    domain: &NSString,
    code: isize,
    underlying_key: &NSString,
    underlying: Option<&AnyObject>,
) -> Retained<NSError> {
    let error_info = underlying
        .map(|value| NSDictionary::<NSString, AnyObject>::from_slices(&[underlying_key], &[value]));
    // SAFETY: a class method with a live domain and user info or none.
    unsafe { NSError::errorWithDomain_code_userInfo(domain, code, error_info.as_deref()) }
}

/// An error in AVFoundation's domain with `code` and, when given,
/// `underlying` under `NSUnderlyingErrorKey`.
fn open_failure(code: isize, underlying: Option<&AnyObject>) -> Retained<NSError> {
    // SAFETY: AVFoundation's and Foundation's constant strings.
    let (domain, underlying_key) =
        unsafe { (AVFoundationErrorDomain.unwrap(), NSUnderlyingErrorKey) };
    error_with(domain, code, underlying_key, underlying)
}

/// A runtime error's user info: an error in AVFoundation's domain with
/// `code` and, when given, `underlying` under `NSUnderlyingErrorKey`.
fn runtime_error_info(code: isize, underlying: Option<&AnyObject>) -> Retained<NSDictionary> {
    // SAFETY: AVFoundation's and Foundation's constant strings.
    let (domain, key, underlying_key) = unsafe {
        (
            AVFoundationErrorDomain.unwrap(),
            AVCaptureSessionErrorKey,
            NSUnderlyingErrorKey,
        )
    };
    let error = error_with(domain, code, underlying_key, underlying);
    let value: &AnyObject = &error;
    let info = NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[value]);
    // SAFETY: an `NSDictionary`'s generic types are not checked at run
    // time; the centre reads it as a plain dictionary.
    unsafe { Retained::cast_unchecked(info) }
}

fn runtime_error_note(info: Option<&NSDictionary>) -> Retained<NSNotification> {
    // SAFETY: AVFoundation's constant string.
    let name = unsafe { AVCaptureSessionRuntimeErrorNotification };
    // SAFETY: a class method with a live name and user info or none.
    unsafe { NSNotification::notificationWithName_object_userInfo(name, None, info) }
}

fn plain_error(code: isize) -> Retained<NSError> {
    // SAFETY: a class method with a live domain and no user info.
    unsafe { NSError::errorWithDomain_code_userInfo(AVFoundationErrorDomain.unwrap(), code, None) }
}

#[test]
fn the_error_codes_are_the_error_and_its_underlying_error() {
    let underlying = plain_error(-12785);
    let info = runtime_error_info(-11800, Some(&underlying));
    assert_eq!(
        error_codes(&runtime_error_note(Some(&info))),
        Some((-11800, Some(-12785)))
    );
}

#[test]
fn an_error_without_an_underlying_error_gives_its_code_alone() {
    let info = runtime_error_info(-11800, None);
    assert_eq!(
        error_codes(&runtime_error_note(Some(&info))),
        Some((-11800, None))
    );
}

#[test]
fn a_note_without_user_info_gives_no_codes() {
    assert_eq!(error_codes(&runtime_error_note(None)), None);
}

#[test]
fn an_underlying_value_that_is_not_an_error_is_left_out() {
    let not_an_error = NSString::from_str("not an error");
    let info = runtime_error_info(-11800, Some(&not_an_error));
    assert_eq!(
        error_codes(&runtime_error_note(Some(&info))),
        Some((-11800, None))
    );
}

#[test]
fn codes_of_an_error_with_an_underlying_error_gives_both() {
    let underlying = plain_error(-12785);
    let error = open_failure(-11800, Some(&underlying));
    assert_eq!(codes_of(&error), (-11800, Some(-12785)));
}

#[test]
fn codes_of_an_error_without_user_info_gives_the_code_alone() {
    assert_eq!(codes_of(&plain_error(-11852)), (-11852, None));
}

#[test]
fn codes_of_ignores_an_underlying_value_that_is_not_an_error() {
    let not_an_error = NSString::from_str("not an error");
    let error = open_failure(-11800, Some(&not_an_error));
    assert_eq!(codes_of(&error), (-11800, None));
}

/// The line's fields (the step and two numbers) are not read here: the
/// counter sees the event, not what it holds.
#[test]
fn an_open_error_with_a_listed_code_warns_once_and_keeps_its_kind() {
    let underlying = plain_error(-12785);
    let error = open_failure(-11852, Some(&underlying));
    let (result, warnings) = count_warnings(|| open_error("input", &error));
    assert_eq!(warnings, 1);
    assert_eq!(result, StageError::capture(kind_for_code(-11852)));
    assert_eq!(result, StageError::capture(CaptureErrorKind::Permission));
}

#[test]
fn an_open_error_with_an_unlisted_code_warns_once_and_is_other() {
    let underlying = plain_error(-12785);
    let error = open_failure(-11800, Some(&underlying));
    let (result, warnings) = count_warnings(|| open_error("lock", &error));
    assert_eq!(warnings, 1);
    assert_eq!(result, StageError::capture(kind_for_code(-11800)));
    assert_eq!(result, StageError::capture(CaptureErrorKind::Other));
}

/// The line's fields (numbers only) are not read here: the counter sees
/// the event, not what it holds.
#[test]
fn a_runtime_error_is_logged_as_one_warning() {
    let session = new_session();
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.observers = observe(&session, None, &shared);
    // SAFETY: AVFoundation's constant string.
    let name = unsafe { AVCaptureSessionRuntimeErrorNotification };
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: a live name, object and dictionary or none.
    let post = |info: Option<&NSDictionary>| unsafe {
        center.postNotificationName_object_userInfo(name, Some(&session), info);
    };
    let underlying = plain_error(-12785);
    let info = runtime_error_info(-11800, Some(&underlying));
    let ((), warnings) = count_warnings(|| post(Some(&info)));
    assert_eq!(warnings, 1, "an error with codes");
    let ((), warnings) = count_warnings(|| post(None));
    assert_eq!(warnings, 1, "an error without user info");
    parts.tear_down();
}

fn new_session() -> Retained<AVCaptureSession> {
    // SAFETY: a plain constructor.
    unsafe { AVCaptureSession::new() }
}

#[test]
fn runtime_error_notification_reaches_every_receiver_as_not_found() {
    let session = new_session();
    let (shared, mut receivers) = new_shared(size(64, 32), 3);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.observers = observe(&session, None, &shared);
    post_runtime_error(&session, -11808);
    for next in take_all(&mut receivers) {
        assert_eq!(
            next.err(),
            Some(StageError::capture(CaptureErrorKind::NotFound))
        );
    }
    parts.tear_down();
}

#[test]
fn notification_error_reaches_every_receiver_and_next_frame_is_a_new_generation() {
    let session = new_session();
    let (shared, mut receivers) = new_shared(size(64, 32), 2);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.observers = observe(&session, None, &shared);
    let picture = bars(Layout::Bgra, size(64, 32), ColourRange::Full);
    let test = packed_buffer(&picture.picture(), *b"BGRA");
    on_pixel_buffer(&shared, &test.buffer, at(1));
    let before = receivers[0].next_frame(Duration::ZERO).unwrap().stamp();
    post_runtime_error(&session, -11815);
    let busy = StageError::capture(CaptureErrorKind::Busy);
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(busy));
    }
    on_pixel_buffer(&shared, &test.buffer, at(2));
    let after = receivers[0].next_frame(Duration::ZERO).unwrap().stamp();
    assert_ne!(after.generation(), before.generation());
    assert_eq!(after.sequence(), 0);
    parts.tear_down();
}

#[test]
fn notification_after_teardown_reports_only_the_closed_error() {
    let session = new_session();
    let (shared, mut receivers) = new_shared(size(64, 32), 2);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.observers = observe(&session, None, &shared);
    parts.tear_down();
    post_runtime_error(&session, -11808);
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(other()));
    }
    assert_eq!(parts.caught, 0);
}

#[test]
fn open_failure_mid_configuration_tears_down_without_throw() {
    let session = new_session();
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    // SAFETY: methods on a live session with no device; a plain output.
    let output = unsafe {
        session.beginConfiguration();
        let output = AVCaptureVideoDataOutput::new();
        assert!(session.canAddOutput(&output));
        session.addOutput(&output);
        output
    };
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.configuring = true;
    parts.output = Some(output);
    parts.tear_down();
    assert_eq!(parts.caught, 0);
    // SAFETY: getters on a live session.
    unsafe {
        assert!(!session.isRunning());
        assert_eq!(session.outputs().count(), 0);
    }

    // Running, then inside a configuration: `stopRunning` would throw
    // there, so the commit must come first.
    let session = new_session();
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    // SAFETY: methods on a live session with no input; no device is used.
    unsafe {
        session.startRunning();
        session.beginConfiguration();
    }
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.configuring = true;
    parts.running = true;
    parts.tear_down();
    assert_eq!(parts.caught, 0);
    // SAFETY: a getter on a live session.
    assert!(!unsafe { session.isRunning() });
}

// --- the two mandatory failure modes, through the output -------------------

/// A `Covered` plan for a frame that was never delivered.
fn stale_plan() -> CoverPlan {
    let buffer = FrameBuffer::new(PixelFormat::Bgra8, size(64, 32)).unwrap();
    let stamp = buffer.frame(fixed_generation(1), 0, at(0)).stamp();
    let rect = PixelRect {
        x: 2,
        y: 2,
        width: 4,
        height: 4,
    };
    let region = CoverRegion::new(rect, Some(TrackId(1)), None).unwrap();
    fake_plan(stamp, PolicyOutput::Covered, &[region])
}

/// Whether the output for `next` is the neutral frame, every pixel of it.
fn is_neutral(next: &Result<PooledFrame, StageError>) -> bool {
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size(64, 32)).unwrap();
    let mut cover = FakeCover::marker();
    let config = PolicyConfig::default();
    let frame = output_for(
        next,
        &stale_plan(),
        &config,
        &mut cover,
        OutputLoan::new(buffer.frame_mut()),
    );
    let neutral = frame
        .plane()
        .0
        .iter()
        .enumerate()
        .all(|(at, byte)| *byte == if at % 4 == 3 { 0xFF } else { 0x80 });
    frame.is_neutral() && neutral
}

#[test]
fn avfoundation_camera_that_delivers_nothing_times_out_to_neutral() {
    let (_shared, mut receivers) = new_shared(size(64, 32), 1);
    let next = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(
        next.as_ref().err(),
        Some(&StageError::capture(CaptureErrorKind::Timeout))
    );
    assert!(is_neutral(&next));
}

#[test]
fn avfoundation_runtime_error_or_unreadable_buffer_is_neutral() {
    let session = new_session();
    let (shared, mut receivers) = new_shared(size(64, 32), 1);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.observers = observe(&session, None, &shared);
    let marker = FakePicture::marker(Layout::Bgra, size(64, 32));
    let good = packed_buffer(&marker.picture(), *b"BGRA");
    for code in [-11808, -11814, -11804, -11815, -11836, -11852, -11800] {
        on_pixel_buffer(&shared, &good.buffer, at(1));
        post_runtime_error(&session, code);
        let next = receivers[0].next_frame(Duration::ZERO);
        assert_eq!(
            next.as_ref().err(),
            Some(&StageError::capture(kind_for_code(code)))
        );
        assert!(is_neutral(&next), "code {code}");
    }
    let unreadable = packed_buffer(&marker.picture(), 0x18_u32.to_be_bytes());
    on_pixel_buffer(&shared, &good.buffer, at(2));
    on_pixel_buffer(&shared, &unreadable.buffer, at(3));
    let next = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(next.as_ref().err(), Some(&other()));
    assert!(is_neutral(&next));
    assert_eq!(shared.unknown_code.load(Ordering::Relaxed), 1);
    parts.tear_down();
}

// --- allocation --------------------------------------------------------------

/// Rust allocations only: what CoreVideo, CoreMedia and the Objective-C
/// runtime allocate inside their own calls goes through `malloc` directly
/// and is not counted here.
#[test]
fn frame_path_does_not_allocate() {
    let output = size(640, 360);
    for (code, layout, range) in CODES {
        let picture = bars(layout, size(640, 480), range);
        let test = buffer_for(&picture.picture(), code, layout);
        let sample = sample_of(&test.buffer);
        let (shared, mut receivers) = new_shared(output, 2);
        let mut frame = || {
            on_sample(&shared, &sample);
            // One receiver at a time: collecting them would allocate here.
            for receiver in &mut receivers {
                assert!(receiver.next_frame(Duration::ZERO).is_ok());
            }
        };
        frame();
        let counted = allocations_in(|| (0..50).for_each(|_| frame()));
        assert_eq!(counted, 0, "{code:?}");
    }
}

// --- system scaling: the settings and the size of what arrives -------------

/// The system asked for 1280x720 from a 1920x1080 mode: two unequal,
/// non-square sizes, so a swapped field shows.
fn scaled_from_1080p() -> Option<Scaled> {
    Some(Scaled {
        deliver: size(1280, 720),
        from: size(1920, 1080),
    })
}

fn value_of(settings: &NSDictionary<NSString, AnyObject>, key: &NSString) -> Retained<AnyObject> {
    settings
        .objectForKey(key)
        .expect("the key is in the settings")
}

fn number_of(settings: &NSDictionary<NSString, AnyObject>, key: &NSString) -> u32 {
    value_of(settings, key)
        .downcast::<NSNumber>()
        .expect("a number")
        .unsignedIntValue()
}

#[test]
fn scaled_settings_hold_exactly_the_four_keys() {
    let settings = video_settings(*b"420v", scaled_from_1080p()).unwrap();
    assert_eq!(settings.count(), 4);
    // SAFETY: CoreVideo's and AVFoundation's constant strings.
    let (code, width, height, mode, fill) = unsafe {
        (
            kCVPixelBufferPixelFormatTypeKey.as_ref(),
            kCVPixelBufferWidthKey.as_ref(),
            kCVPixelBufferHeightKey.as_ref(),
            AVVideoScalingModeKey.unwrap(),
            AVVideoScalingModeResizeAspectFill.unwrap(),
        )
    };
    assert_eq!(number_of(&settings, code), u32::from_be_bytes(*b"420v"));
    assert_eq!(number_of(&settings, width), 1280);
    assert_eq!(number_of(&settings, height), 720);
    let mode = value_of(&settings, mode)
        .downcast::<NSString>()
        .expect("a string");
    assert_eq!(&*mode, fill);
}

#[test]
fn unscaled_settings_hold_only_the_pixel_format() {
    let settings = video_settings(*b"yuvs", None).unwrap();
    assert_eq!(settings.count(), 1);
    // SAFETY: CoreVideo's constant string.
    let code = unsafe { kCVPixelBufferPixelFormatTypeKey }.as_ref();
    assert_eq!(number_of(&settings, code), u32::from_be_bytes(*b"yuvs"));
}

/// A `Shared` of `consumers` receivers of 64x36 frames whose system was
/// asked for 64x36 from a 96x54 mode, with the publisher's count of
/// frames handed over.
fn scaled_shared(consumers: u8) -> (Arc<Shared>, Vec<FrameReceiver>, Arc<AtomicU64>) {
    let (publisher, receivers) =
        hand_off(size(64, 36), NonZeroU8::new(consumers).unwrap(), None).unwrap();
    let published = publisher.published();
    let shared = Shared::new(publisher, no_device, None);
    shared.set_asked_size(Some(Scaled {
        deliver: size(64, 36),
        from: size(96, 54),
    }));
    (Arc::new(shared), receivers, published)
}

/// A `420v` buffer of bars at `source`.
fn nv12_at(source: FrameSize) -> TestBuffer {
    let picture = bars(Layout::Nv12, source, ColourRange::Limited);
    planar_buffer(&picture.picture(), *b"420v", None)
}

fn not_offered() -> StageError {
    StageError::capture(CaptureErrorKind::FormatNotOffered)
}

/// A guard: the refusal is the hand-off's and passes without the change.
#[test]
fn a_wrong_sized_buffer_under_scaling_fails_every_receiver_and_publishes_nothing() {
    let (shared, mut receivers, published) = scaled_shared(2);
    let wrong = nv12_at(size(96, 54));
    on_pixel_buffer(&shared, &wrong.buffer, at(1));
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(not_offered()));
    }
    assert_eq!(published.load(Ordering::Relaxed), 0);
}

#[test]
fn the_wrong_size_warning_comes_once_per_change_of_size() {
    let (shared, _receivers, _) = scaled_shared(1);
    let large = nv12_at(size(96, 54));
    let small = nv12_at(size(32, 24));
    let ((), warnings) = count_warnings(|| {
        for buffer in [&large, &large, &small, &large] {
            on_pixel_buffer(&shared, &buffer.buffer, at(1));
        }
    });
    assert_eq!(warnings, 3);
}

#[test]
fn a_new_start_warns_again_about_the_same_wrong_size() {
    let (shared, _receivers, _) = scaled_shared(1);
    let wrong = nv12_at(size(96, 54));
    let ((), warnings) = count_warnings(|| {
        on_pixel_buffer(&shared, &wrong.buffer, at(1));
        shared.set_asked_size(Some(Scaled {
            deliver: size(64, 36),
            from: size(96, 54),
        }));
        on_pixel_buffer(&shared, &wrong.buffer, at(2));
    });
    assert_eq!(warnings, 2);
}

/// The publish half is a guard (the hand-off crops a size that fits and
/// starts a generation on a change of size, with or without this change);
/// the warning half is this change's.
#[test]
fn a_croppable_wrong_size_under_scaling_is_published_cropped_and_warned() {
    let (shared, mut receivers, published) = scaled_shared(1);
    let taller = nv12_at(size(64, 48));
    let ((), warnings) = count_warnings(|| on_pixel_buffer(&shared, &taller.buffer, at(1)));
    assert_eq!(warnings, 1);
    assert_eq!(published.load(Ordering::Relaxed), 1);
    let first = receivers[0].next_frame(Duration::ZERO).unwrap();
    assert_eq!(first.frame().size(), size(64, 36));
    let first = first.stamp();
    let right = nv12_at(size(64, 36));
    on_pixel_buffer(&shared, &right.buffer, at(2));
    let second = receivers[0].next_frame(Duration::ZERO).unwrap().stamp();
    assert_ne!(second.generation(), first.generation());
}

#[test]
fn clearing_the_asked_size_stops_the_size_warning() {
    let (shared, mut receivers, _) = scaled_shared(1);
    shared.set_asked_size(None);
    let wrong = nv12_at(size(96, 54));
    let ((), warnings) = count_warnings(|| on_pixel_buffer(&shared, &wrong.buffer, at(1)));
    assert_eq!(warnings, 0);
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(not_offered())
    );
}

#[test]
fn a_refused_buffer_allocates_nothing_after_the_first() {
    let (shared, _receivers, _) = scaled_shared(1);
    let wrong = nv12_at(size(96, 54));
    on_pixel_buffer(&shared, &wrong.buffer, at(1));
    let counted = allocations_in(|| on_pixel_buffer(&shared, &wrong.buffer, at(2)));
    assert_eq!(counted, 0);
}

/// A guard: a buffer at the asked size takes today's path.
#[test]
fn a_right_sized_buffer_under_scaling_publishes_and_warns_nothing() {
    let (shared, mut receivers, published) = scaled_shared(2);
    let right = nv12_at(size(64, 36));
    let ((), warnings) = count_warnings(|| on_pixel_buffer(&shared, &right.buffer, at(1)));
    assert_eq!(warnings, 0);
    for next in take_all(&mut receivers) {
        assert!(next.is_ok());
    }
    assert_eq!(published.load(Ordering::Relaxed), 1);
}

/// A guard: with nothing asked of the system, the refusal is today's and
/// no size warning is logged.
#[test]
fn a_wrong_sized_buffer_without_scaling_is_refused_without_the_size_warning() {
    let (shared, mut receivers) = new_shared(size(64, 36), 2);
    let wrong = nv12_at(size(96, 54));
    let ((), warnings) = count_warnings(|| on_pixel_buffer(&shared, &wrong.buffer, at(1)));
    assert_eq!(warnings, 0);
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(not_offered()));
    }
}

/// Rust allocations only, as in `frame_path_does_not_allocate`. A guard:
/// it passes on the frame path without the size check too, and pins that
/// the check adds no allocation.
#[test]
fn a_scaled_frame_path_does_not_allocate() {
    let (shared, mut receivers, _) = scaled_shared(2);
    let right = nv12_at(size(64, 36));
    let sample = sample_of(&right.buffer);
    let mut frame = || {
        on_sample(&shared, &sample);
        for receiver in &mut receivers {
            assert!(receiver.next_frame(Duration::ZERO).is_ok());
        }
    };
    frame();
    let counted = allocations_in(|| (0..50).for_each(|_| frame()));
    assert_eq!(counted, 0);
}

mod arrival;
mod backend;
mod capture;
mod enter;
mod hardened;
mod log_count;
mod peer;
mod pipe;
mod policy;
mod rendezvous;
mod reopen;
mod spawn;
mod teardown;
