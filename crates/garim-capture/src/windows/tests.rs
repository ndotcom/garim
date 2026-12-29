// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame path against the real Media Foundation, with no camera opened:
//! samples, buffers, media types and attribute stores built in memory
//! (`MFCreateSample`, `MFCreateMemoryBuffer`, `MFCreate2DMediaBuffer`,
//! `MFCreateMediaType`, `MFCreateAttributes`), and a scripted requester
//! in the reader slot. Some tests list the system's real devices; no test
//! activates one. The open and formats calls get only an id that no device
//! has, so those that reach the listing find nothing (`NotFound`). The
//! owner thread's own tests (`reopen`) open through a scripted listing and
//! session builder (`scripted_seams`) instead.

use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::marker::PhantomData;
use std::num::{NonZeroU8, NonZeroU32};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant};

use ::windows::Win32::Foundation::{E_FAIL, HWND, S_OK};
use ::windows::Win32::Media::MediaFoundation::{
    CLSID_VideoProcessorMFT, IMF2DBuffer2, IMFActivate, IMFAttributes, IMFMediaBuffer,
    IMFMediaType, IMFSample, IMFSourceReaderCallback, IMFTransform,
    MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
    MF_E_HW_MFT_FAILED_START_STREAMING, MF_E_INVALIDREQUEST, MF_E_SHUTDOWN,
    MF_E_VIDEO_DEVICE_LOCKED, MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED,
    MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_GEOMETRIC_APERTURE, MF_MT_MAJOR_TYPE, MF_MT_MINIMUM_DISPLAY_APERTURE,
    MF_MT_PAN_SCAN_APERTURE, MF_MT_SAMPLE_SIZE, MF_MT_SUBTYPE, MF_MT_VIDEO_NOMINAL_RANGE,
    MF_MT_YUV_MATRIX, MF_SOURCE_READER_ASYNC_CALLBACK,
    MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, MF_SOURCE_READER_FLAG,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READERF_ERROR, MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED,
    MF_SOURCE_READERF_STREAMTICK, MF_VERSION, MF_XVP_DISABLE_FRC, MF2DBuffer_LockFlags_Write,
    MFCreate2DMediaBuffer, MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFCreateVideoRendererActivate, MFMediaType_Video, MFNominalRange_0_255,
    MFNominalRange_16_235, MFSTARTUP_LITE, MFShutdown, MFStartup, MFVideoFormat_H264,
    MFVideoFormat_MJPG, MFVideoFormat_NV12, MFVideoFormat_YUY2, MFVideoTransferMatrix_BT601,
};
use ::windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance,
    CoInitializeEx, CoUninitialize,
};
use ::windows::core::{Error, GUID, HRESULT, Interface, PCWSTR, w};
use garim_core::test_support::{FakeCover, fake_plan, fixed_generation};
use garim_core::{
    CaptureErrorKind, CaptureTime, CoverRegion, FrameBuffer, FrameSize, OutputLoan, PixelFormat,
    PixelRect, PolicyConfig, PolicyOutput, Recovery, StageError, TrackId,
};
use proptest::prelude::*;

use super::available::{self, Ready};
use super::callback::{
    Callback, Lost, Requester, Script, Session, Shared, Stall, kind_of_status, test_seams,
    timeout_hook,
};
use super::clock::{capture_now, nanos};
use super::owner::{
    Built, Checked, Closed, Command, Configured, FLUSH_BOUND, Job, Listed, NO_MEDIA_FOUNDATION,
    OPEN_BOUND, Owner, Parts, ScaledMode, Seams, Seen, Step, Trace, checked_plan, choose, close,
    decoded_copy, decoding_holds, device_of, devices_with, formats_with, is_the_decoding_asked,
    is_the_type_set, keep_the_cameras_frames, listed, native_type_of, reader_attributes,
    scaled_copy, scaling_holds, serve, serve_until_closed, start, whole_frame_apertures,
};
use super::reopen::{Counts, Reopen};
use super::sample::{test_seams as sample_seams, with_picture};
use super::types::{Packing, SampleLayout, matrix_of, native_matrix, range_of, sample_layout};
use super::{MediaFoundationCamera, OwnerStart, camera_diagnostics, open_with, start_owner};
use crate::capture::{
    ActiveFormat, CaptureRequest, Device, DeviceId, END_FINAL_BOUND, EndState, Ending, Ends, Haste,
    How,
};
use crate::choose::media_foundation::{NativeType, Plan, Subtype};
use crate::convert::{ColourRange, Matrix, SourcePicture, SourcePlanes};
use crate::handoff::{FrameReceiver, PooledFrame, TimeoutHook, hand_off, output_for};
use crate::open_guard::OpenGuard;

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

// --- the fixture -------------------------------------------------------------

/// COM in the multithreaded apartment and Media Foundation started on this
/// thread, undone on drop. `!Send`: both are per thread.
struct MediaFoundationForTest {
    ready: Ready,
    _per_thread: PhantomData<*const ()>,
}

impl MediaFoundationForTest {
    fn start() -> MediaFoundationForTest {
        let ready = available::ready().expect(
            "Media Foundation is missing: on Windows Server install the \
             Server-Media-Foundation feature, on Windows N the Media Feature Pack",
        );
        // SAFETY: no reserved pointer; paired with `CoUninitialize` in drop.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .expect("CoInitializeEx (multithreaded) failed");
        // SAFETY: `ready` proves the libraries are loaded; paired with
        // `MFShutdown` in drop.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.expect("MFStartup failed");
        MediaFoundationForTest {
            ready,
            _per_thread: PhantomData,
        }
    }
}

impl Drop for MediaFoundationForTest {
    fn drop(&mut self) {
        // SAFETY: both pair the calls in `start`, on the same thread.
        unsafe {
            MFShutdown().expect("MFShutdown failed");
            CoUninitialize();
        }
    }
}

// --- pictures and buffers -----------------------------------------------------

const WIDTH: u32 = 34;
const HEIGHT: u32 = 6;
const PAD: u8 = 0xEE;

fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

fn layout(packing: Packing, stride: Option<i32>) -> SampleLayout {
    SampleLayout {
        packing,
        size: size(WIDTH, HEIGHT),
        stride,
        range: ColourRange::Limited,
        matrix: None,
    }
}

/// Bytes in one row of the picture.
fn row_bytes(packing: Packing) -> usize {
    match packing {
        Packing::Nv12 => WIDTH as usize,
        Packing::Yuy2 => 2 * WIDTH as usize,
    }
}

/// Rows in the buffer: NV12's luma rows then its UV rows.
fn rows(packing: Packing) -> usize {
    match packing {
        Packing::Nv12 => HEIGHT as usize * 3 / 2,
        Packing::Yuy2 => HEIGHT as usize,
    }
}

/// The byte at `column` of buffer row `row`: never `PAD`.
fn value(row: usize, column: usize) -> u8 {
    u8::try_from((row * 31 + column * 7) % 200).unwrap()
}

/// The picture's rows `pitch` bytes apart, padding filled with `PAD`.
fn picture_bytes(packing: Packing, pitch: usize) -> Vec<u8> {
    let mut bytes = vec![PAD; pitch * rows(packing)];
    for row in 0..rows(packing) {
        for column in 0..row_bytes(packing) {
            bytes[row * pitch + column] = value(row, column);
        }
    }
    bytes
}

fn memory_buffer(bytes: &[u8], current: usize) -> IMFMediaBuffer {
    let max = u32::try_from(bytes.len().max(1)).unwrap();
    // SAFETY: the fixture started Media Foundation; the buffer is locked
    // once, written within its maximum length and unlocked.
    unsafe {
        let buffer = MFCreateMemoryBuffer(max).unwrap();
        let mut start = std::ptr::null_mut();
        buffer.Lock(&mut start, None, None).unwrap();
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), start, bytes.len());
        buffer.Unlock().unwrap();
        buffer
            .SetCurrentLength(u32::try_from(current).unwrap())
            .unwrap();
        buffer
    }
}

fn fourcc(packing: Packing) -> u32 {
    u32::from_le_bytes(match packing {
        Packing::Nv12 => *b"NV12",
        Packing::Yuy2 => *b"YUY2",
    })
}

/// A 2D buffer holding the picture, and the pitch Media Foundation chose.
fn two_d_buffer(packing: Packing, bottom_up: bool) -> (IMFMediaBuffer, isize) {
    // SAFETY: the fixture started Media Foundation; rows are written
    // through the lock's own scanline and pitch, within its buffer.
    unsafe {
        let buffer = MFCreate2DMediaBuffer(WIDTH, HEIGHT, fourcc(packing), bottom_up).unwrap();
        let two_d: IMF2DBuffer2 = buffer.cast().unwrap();
        let (mut scanline, mut pitch, mut start, mut length) =
            (std::ptr::null_mut(), 0, std::ptr::null_mut(), 0);
        two_d
            .Lock2DSize(
                MF2DBuffer_LockFlags_Write,
                &mut scanline,
                &mut pitch,
                &mut start,
                &mut length,
            )
            .unwrap();
        let pitch = isize::try_from(pitch).unwrap();
        for row in 0..rows(packing) {
            let line = scanline.offset(pitch * isize::try_from(row).unwrap());
            for column in 0..row_bytes(packing) {
                *line.add(column) = value(row, column);
            }
        }
        two_d.Unlock2D().unwrap();
        (buffer, pitch)
    }
}

fn sample_of(buffers: &[&IMFMediaBuffer]) -> IMFSample {
    // SAFETY: the fixture started Media Foundation.
    unsafe {
        let sample = MFCreateSample().unwrap();
        for buffer in buffers {
            sample.AddBuffer(*buffer).unwrap();
        }
        sample
    }
}

/// A memory buffer holding the whole picture, `pitch` bytes per row.
fn whole(packing: Packing, pitch: usize) -> IMFMediaBuffer {
    let bytes = picture_bytes(packing, pitch);
    memory_buffer(&bytes, bytes.len())
}

/// Whether `picture` is the one `picture_bytes` wrote, byte for byte.
fn holds_the_picture(picture: &SourcePicture<'_>, packing: Packing) -> bool {
    let rows_match = |bytes: &[u8], stride: usize, first: usize, count: usize, len: usize| {
        (0..count).all(|row| {
            (0..len).all(|column| bytes[row * stride + column] == value(first + row, column))
        })
    };
    let height = HEIGHT as usize;
    picture.size == size(WIDTH, HEIGHT)
        && match (packing, picture.planes) {
            (Packing::Nv12, SourcePlanes::Nv12 { y, uv }) => {
                rows_match(y.bytes, y.stride, 0, height, WIDTH as usize)
                    && rows_match(uv.bytes, uv.stride, height, height / 2, WIDTH as usize)
            }
            (Packing::Yuy2, SourcePlanes::Yuy2(plane)) => {
                rows_match(plane.bytes, plane.stride, 0, height, 2 * WIDTH as usize)
            }
            _ => false,
        }
}

/// No lock left on this thread, and the buffer locks again.
fn assert_unlocked(buffer: &IMFMediaBuffer) {
    assert_eq!(sample_seams::LOCKS.with(Cell::get), 0, "a lock was left");
    // SAFETY: a lock paired with its unlock.
    unsafe {
        let mut start = std::ptr::null_mut();
        buffer.Lock(&mut start, None, None).expect("second lock");
        buffer.Unlock().unwrap();
    }
}

fn reads(mf: &MediaFoundationForTest, sample: &IMFSample, layout: SampleLayout) -> bool {
    let packing = layout.packing;
    with_picture(mf.ready, sample, layout, false, |picture| {
        holds_the_picture(picture, packing)
    })
    .is_ok_and(|held| held)
}

// --- sample ---------------------------------------------------------------------

#[test]
fn memory_buffers_are_read_byte_for_byte_with_and_without_stride_padding() {
    let mf = MediaFoundationForTest::start();
    for packing in [Packing::Nv12, Packing::Yuy2] {
        let row = row_bytes(packing);
        let row_i32 = i32::try_from(row).unwrap();
        for (pitch, stride) in [
            (row, None),
            (row, Some(row_i32)),
            (row + 6, Some(row_i32 + 6)),
            (row + 64, Some(row_i32 + 64)),
        ] {
            let buffer = whole(packing, pitch);
            let sample = sample_of(&[&buffer]);
            assert!(
                reads(&mf, &sample, layout(packing, stride)),
                "{packing:?} pitch {pitch}"
            );
            assert_unlocked(&buffer);
        }
    }
}

#[test]
fn two_d_buffers_are_read_byte_for_byte_at_their_own_pitch() {
    let mf = MediaFoundationForTest::start();
    for packing in [Packing::Nv12, Packing::Yuy2] {
        let (buffer, pitch) = two_d_buffer(packing, false);
        let sample = sample_of(&[&buffer]);
        // The type's stride says the row is packed; the 2D lock's pitch wins.
        let row = i32::try_from(row_bytes(packing)).unwrap();
        assert!(
            reads(&mf, &sample, layout(packing, Some(row))),
            "{packing:?} pitch {pitch}"
        );
        assert!(reads(&mf, &sample, layout(packing, None)));
        assert_unlocked(&buffer);
    }
}

#[test]
fn a_short_buffer_is_skipped() {
    let mf = MediaFoundationForTest::start();
    for packing in [Packing::Nv12, Packing::Yuy2] {
        let bytes = picture_bytes(packing, row_bytes(packing));
        let buffer = memory_buffer(&bytes, bytes.len() - 1);
        let sample = sample_of(&[&buffer]);
        let read = with_picture(mf.ready, &sample, layout(packing, None), false, |_| ());
        assert!(read.is_err(), "{packing:?}");
        assert_unlocked(&buffer);
    }
}

#[test]
fn a_zero_a_negative_or_a_short_stride_is_skipped() {
    let mf = MediaFoundationForTest::start();
    for packing in [Packing::Nv12, Packing::Yuy2] {
        let row = row_bytes(packing);
        let row_i32 = i32::try_from(row).unwrap();
        let buffer = whole(packing, row);
        let sample = sample_of(&[&buffer]);
        for stride in [0, -row_i32, row_i32 - 2] {
            let read = with_picture(
                mf.ready,
                &sample,
                layout(packing, Some(stride)),
                false,
                |_| (),
            );
            assert!(read.is_err(), "{packing:?} stride {stride}");
            assert_unlocked(&buffer);
        }
    }
}

#[test]
fn an_odd_size_is_skipped() {
    let mf = MediaFoundationForTest::start();
    for (packing, odd) in [
        (Packing::Nv12, size(WIDTH - 1, HEIGHT)),
        (Packing::Nv12, size(WIDTH, HEIGHT - 1)),
        (Packing::Yuy2, size(WIDTH - 1, HEIGHT)),
    ] {
        let buffer = whole(packing, row_bytes(packing));
        let sample = sample_of(&[&buffer]);
        let layout = SampleLayout {
            size: odd,
            ..layout(packing, None)
        };
        assert!(
            with_picture(mf.ready, &sample, layout, false, |_| ()).is_err(),
            "{odd:?}"
        );
        assert_unlocked(&buffer);
    }
}

#[test]
fn two_buffers_in_one_sample_are_skipped() {
    let mf = MediaFoundationForTest::start();
    let first = whole(Packing::Nv12, WIDTH as usize);
    let second = whole(Packing::Nv12, WIDTH as usize);
    let sample = sample_of(&[&first, &second]);
    let read = with_picture(
        mf.ready,
        &sample,
        layout(Packing::Nv12, None),
        false,
        |_| (),
    );
    assert!(read.is_err());
    assert_unlocked(&first);
}

#[test]
fn a_bottom_up_2d_buffer_is_skipped() {
    let mf = MediaFoundationForTest::start();
    // Media Foundation refuses a bottom-up NV12 2D buffer
    // (`MF_E_INVALIDMEDIATYPE`); a packed one it makes.
    let (buffer, pitch) = two_d_buffer(Packing::Yuy2, true);
    assert!(pitch < 0, "MFCreate2DMediaBuffer gave pitch {pitch}");
    let sample = sample_of(&[&buffer]);
    let read = with_picture(
        mf.ready,
        &sample,
        layout(Packing::Yuy2, None),
        false,
        |_| (),
    );
    assert!(read.is_err());
    assert_unlocked(&buffer);
}

#[test]
fn a_2d_buffer_smaller_than_the_layout_is_skipped() {
    let mf = MediaFoundationForTest::start();
    let (buffer, _) = two_d_buffer(Packing::Nv12, false);
    let sample = sample_of(&[&buffer]);
    let taller = SampleLayout {
        size: size(WIDTH, 2 * HEIGHT),
        ..layout(Packing::Nv12, None)
    };
    assert!(with_picture(mf.ready, &sample, taller, false, |_| ()).is_err());
    assert_unlocked(&buffer);
}

#[test]
fn the_picture_carries_the_range_and_matrix_of_the_type() {
    let mf = MediaFoundationForTest::start();
    let sample = sample_of(&[&whole(Packing::Nv12, WIDTH as usize)]);
    for (range, matrix) in [
        (ColourRange::Full, Some(Matrix::Bt709)),
        (ColourRange::Limited, Some(Matrix::Bt601)),
        (ColourRange::Limited, None),
    ] {
        let stated = SampleLayout {
            range,
            matrix,
            ..layout(Packing::Nv12, None)
        };
        let carried = with_picture(mf.ready, &sample, stated, false, |p| (p.range, p.matrix));
        assert_eq!(carried.ok(), Some((range, matrix)));
    }
}

// --- types ------------------------------------------------------------------------

#[test]
fn every_nominal_range_maps_as_documented() {
    // `MFNominalRange`: 1 is 0_255 (`Normal`), 2 is 16_235 (`Wide`), 3 is
    // 48_208, 4 is 64_127, 0 is `Unknown`.
    assert_eq!(range_of(Some(1)), ColourRange::Full);
    for limited in [2, 3, 4] {
        assert_eq!(range_of(Some(limited)), ColourRange::Limited, "{limited}");
    }
}

/// The default: a camera that states no range, or `Unknown`, is read as
/// limited (video) range.
#[test]
fn a_missing_or_unknown_nominal_range_is_limited() {
    for unstated in [None, Some(0), Some(5), Some(u32::MAX)] {
        assert_eq!(range_of(unstated), ColourRange::Limited, "{unstated:?}");
    }
}

#[test]
fn every_yuv_matrix_maps_as_documented() {
    // `MFVideoTransferMatrix`: 1 BT.709, 2 BT.601; 0 `Unknown`; 3 to 12
    // have no conversion here.
    assert_eq!(matrix_of(Some(1)), Some(Matrix::Bt709));
    assert_eq!(matrix_of(Some(2)), Some(Matrix::Bt601));
    for other in [0, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, u32::MAX] {
        assert_eq!(matrix_of(Some(other)), None, "{other}");
    }
    assert_eq!(matrix_of(None), None);
}

#[test]
fn a_media_type_carries_its_range_and_matrix() {
    let mf = MediaFoundationForTest::start();
    let stated = media_type(MFVideoFormat_NV12, Some((640, 480)), None);
    // SAFETY: the fixture started Media Foundation; both attributes are
    // UINT32s.
    unsafe {
        stated.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, 1).unwrap();
        stated.SetUINT32(&MF_MT_YUV_MATRIX, 2).unwrap();
    }
    let found = sample_layout(mf.ready, &stated).unwrap();
    assert_eq!(
        (found.range, found.matrix),
        (ColourRange::Full, Some(Matrix::Bt601))
    );
}

fn media_type(subtype: GUID, frame: Option<(u32, u32)>, stride: Option<i32>) -> IMFMediaType {
    // SAFETY: the fixture started Media Foundation; the keys and
    // values are of the types the attributes hold.
    unsafe {
        let media_type = MFCreateMediaType().unwrap();
        media_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .unwrap();
        media_type.SetGUID(&MF_MT_SUBTYPE, &subtype).unwrap();
        if let Some((width, height)) = frame {
            let packed = (u64::from(width) << 32) | u64::from(height);
            media_type.SetUINT64(&MF_MT_FRAME_SIZE, packed).unwrap();
        }
        if let Some(stride) = stride {
            media_type
                .SetUINT32(&MF_MT_DEFAULT_STRIDE, stride.cast_unsigned())
                .unwrap();
        }
        media_type
    }
}

#[test]
fn a_media_type_is_read_into_its_layout() {
    let mf = MediaFoundationForTest::start();
    let nv12 = media_type(MFVideoFormat_NV12, Some((640, 480)), Some(640));
    assert_eq!(
        sample_layout(mf.ready, &nv12),
        Some(SampleLayout {
            packing: Packing::Nv12,
            size: size(640, 480),
            stride: Some(640),
            range: ColourRange::Limited,
            matrix: None,
        })
    );
    let yuy2 = media_type(MFVideoFormat_YUY2, Some((1280, 720)), None);
    assert_eq!(
        sample_layout(mf.ready, &yuy2),
        Some(SampleLayout {
            packing: Packing::Yuy2,
            size: size(1280, 720),
            stride: None,
            range: ColourRange::Limited,
            matrix: None,
        })
    );
    let bottom_up = media_type(MFVideoFormat_YUY2, Some((640, 480)), Some(-1280));
    assert_eq!(
        sample_layout(mf.ready, &bottom_up).and_then(|found| found.stride),
        Some(-1280)
    );
}

#[test]
fn a_type_the_frame_path_cannot_read_is_refused() {
    let mf = MediaFoundationForTest::start();
    for (subtype, frame) in [
        (MFVideoFormat_MJPG, Some((640, 480))),
        (MFVideoFormat_NV12, None),
        (MFVideoFormat_NV12, Some((0, 480))),
        (MFVideoFormat_NV12, Some((641, 480))),
        (MFVideoFormat_YUY2, Some((640, 481))),
    ] {
        let refused = media_type(subtype, frame, None);
        assert_eq!(sample_layout(mf.ready, &refused), None, "{frame:?}");
    }
}

// --- clock ------------------------------------------------------------------------

#[test]
fn capture_now_never_goes_back() {
    let first = capture_now();
    let second = capture_now();
    assert!(second >= first);
    assert!(first.as_duration() > Duration::ZERO);
}

#[test]
fn counter_ticks_scale_to_nanoseconds() {
    assert_eq!(nanos(3, 1), 3_000_000_000);
    assert_eq!(nanos(10_000_000, 10_000_000), 1_000_000_000);
    assert_eq!(nanos(15, 10_000_000), 1_500);
    assert_eq!(nanos(i64::MAX, 1), u64::MAX);
    assert_eq!(nanos(-1, 10_000_000), 0);
    assert_eq!(nanos(5, 0), 0);
}

proptest! {
    #[test]
    fn scaling_never_overflows_and_never_goes_back(counter in any::<i64>(), frequency in any::<i64>()) {
        let now = nanos(counter, frequency);
        if counter < i64::MAX {
            prop_assert!(nanos(counter + 1, frequency) >= now);
        }
    }
}

// --- callback ---------------------------------------------------------------------

fn other() -> StageError {
    StageError::capture(CaptureErrorKind::Other)
}

fn timeout() -> StageError {
    StageError::capture(CaptureErrorKind::Timeout)
}

fn busy() -> StageError {
    StageError::capture(CaptureErrorKind::Busy)
}

/// A `Shared` publishing `WIDTH` x `HEIGHT` pictures of `packing` to one
/// receiver, its timeout hook on `lost`, an empty reader slot, and session
/// 0 with its callback.
struct Rig {
    shared: Arc<Shared>,
    /// Session 0, the current one.
    session: Arc<Session>,
    /// Why the stream is lost, shared by `shared` and the timeout hook.
    lost: Arc<Lost>,
    /// The COM object Media Foundation would call, over `shared` and
    /// `session`.
    callback: IMFSourceReaderCallback,
    receiver: FrameReceiver,
    requests: Arc<AtomicUsize>,
    /// The publisher's counters; the timeout hook marks through them.
    counts: Counts,
    /// The camera's drop flag `shared` reads.
    closed: Arc<AtomicBool>,
}

fn bare_rig(ready: Ready, packing: Packing) -> Rig {
    let lost = Arc::new(Lost::default());
    let slot = Arc::new(OnceLock::new());
    let (publisher, mut receivers) = hand_off(
        size(WIDTH, HEIGHT),
        NonZeroU8::new(1).unwrap(),
        Some(timeout_hook(
            Arc::clone(&lost),
            Arc::new(AtomicBool::new(true)),
            Arc::clone(&slot),
            Box::new(|| {}),
        )),
    )
    .unwrap();
    let counts = Counts::of(&publisher);
    let _ = slot.set(counts.clone());
    let closed = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Shared::new(
        ready,
        publisher,
        layout(packing, None),
        Arc::clone(&lost),
        Arc::clone(&closed),
    ));
    let session = Arc::new(Session::new(0));
    Rig {
        callback: callback_for(&shared, &session),
        shared,
        session,
        lost,
        receiver: receivers.pop().unwrap(),
        requests: Arc::new(AtomicUsize::new(0)),
        counts,
        closed,
    }
}

/// The reopen state of `rig`'s camera.
fn rig_reopen(rig: &Rig) -> Arc<Reopen> {
    Arc::new(Reopen::new(Arc::clone(&rig.closed), rig.counts.clone()))
}

/// `Parts` for closing `rig`, with its session.
fn rig_parts(rig: &Rig) -> Parts {
    Parts {
        session: Some(Arc::clone(&rig.session)),
        ..Parts::new(Arc::clone(&rig.shared))
    }
}

/// A rig whose reader slot holds a requester that counts requests and
/// reports `current` as the reader's current type.
fn rig(ready: Ready, packing: Packing, current: Option<SampleLayout>) -> Rig {
    let rig = bare_rig(ready, packing);
    let requests = Arc::clone(&rig.requests);
    rig.shared.put_reader(
        0,
        Requester::Scripted(Script {
            on_request: Box::new(move || {
                requests.fetch_add(1, SeqCst);
                Ok(())
            }),
            current,
            ..Script::default()
        }),
    );
    rig
}

fn has(flag: MF_SOURCE_READER_FLAG) -> u32 {
    flag.0.cast_unsigned()
}

fn callback_for(shared: &Arc<Shared>, session: &Arc<Session>) -> IMFSourceReaderCallback {
    Callback {
        shared: Arc::clone(shared),
        session: Arc::clone(session),
    }
    .into()
}

/// A callback over a new session of `shared`'s current number.
fn session_callback(shared: &Arc<Shared>) -> (IMFSourceReaderCallback, Arc<Session>) {
    let session = Arc::new(Session::new(shared.current_session()));
    (callback_for(shared, &session), session)
}

/// Calls `OnReadSample` through the interface, as Media Foundation does;
/// it always returns `S_OK`.
fn deliver_to(
    callback: &IMFSourceReaderCallback,
    status: HRESULT,
    flags: u32,
    sample: Option<&IMFSample>,
) {
    // SAFETY: a live interface; the sample, if any, is live for the call.
    unsafe { callback.OnReadSample(status, 0, flags, 0, sample) }.expect("OnReadSample is S_OK");
}

fn deliver(rig: &Rig, status: HRESULT, flags: u32, sample: Option<&IMFSample>) {
    deliver_to(&rig.callback, status, flags, sample);
}

fn nv12_sample() -> IMFSample {
    sample_of(&[&whole(Packing::Nv12, WIDTH as usize)])
}

fn next(rig: &mut Rig) -> Result<PooledFrame, StageError> {
    rig.receiver.next_frame(Duration::ZERO)
}

fn lost(rig: &mut Rig) -> bool {
    next(rig).err() == Some(other())
}

#[test]
fn a_sample_is_published_and_the_next_requested() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert!(next(&mut rig).is_ok());
    assert_eq!(rig.requests.load(SeqCst), 1);
}

#[test]
fn a_failed_status_or_an_error_or_end_of_stream_flag_ends_the_stream() {
    let mf = MediaFoundationForTest::start();
    for (status, flags) in [
        (E_FAIL, 0),
        (S_OK, has(MF_SOURCE_READERF_ERROR)),
        (S_OK, has(MF_SOURCE_READERF_ENDOFSTREAM)),
    ] {
        let mut rig = rig(mf.ready, Packing::Nv12, None);
        deliver(&rig, status, flags, Some(&nv12_sample()));
        assert_eq!(next(&mut rig).err(), Some(other()), "{status:?} {flags}");
        assert_eq!(rig.requests.load(SeqCst), 0, "{status:?} {flags}");
        // Once taken, the error is reported again by the timeout hook.
        assert!(lost(&mut rig), "{status:?} {flags}");
    }
}

/// The status measured on Windows 11 when another program already streams
/// the camera, against the crate's constant; every other failing status,
/// the two unmapped candidates included, stays `Other`.
#[test]
fn a_start_streaming_failure_reads_busy_and_other_failures_other() {
    let measured = HRESULT(0xC00D3704_u32.cast_signed());
    assert_eq!(measured, MF_E_HW_MFT_FAILED_START_STREAMING);
    assert_eq!(kind_of_status(measured), CaptureErrorKind::Busy);
    for status in [
        E_FAIL,
        MF_E_INVALIDREQUEST,
        MF_E_SHUTDOWN,
        MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED,
        MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED,
        MF_E_VIDEO_DEVICE_LOCKED,
    ] {
        assert_eq!(
            kind_of_status(status),
            CaptureErrorKind::Other,
            "{status:?}"
        );
    }
}

#[test]
fn every_kind_is_kept_as_it_was_stored() {
    use CaptureErrorKind::*;
    assert_eq!(Lost::default().get(), None);
    for kind in [
        Permission,
        NoCamera,
        NotFound,
        Busy,
        FormatNotOffered,
        Timeout,
        Other,
        ProcessNotStarted,
    ] {
        // Exhaustive, so a new kind does not compile until it is listed
        // above.
        match kind {
            Permission | NoCamera | NotFound | Busy | FormatNotOffered | Timeout | Other
            | ProcessNotStarted => {}
        }
        let lost = Lost::default();
        assert_eq!(lost.set(0, kind), kind);
        assert_eq!(lost.get(), Some(kind));
    }
}

#[test]
fn the_first_lost_kind_stays_and_set_returns_it() {
    let lost = Lost::default();
    assert_eq!(lost.set(0, CaptureErrorKind::Busy), CaptureErrorKind::Busy);
    assert_eq!(lost.set(0, CaptureErrorKind::Other), CaptureErrorKind::Busy);
    assert_eq!(lost.get(), Some(CaptureErrorKind::Busy));
}

/// As measured: the start failure comes with the reader's error flag. The
/// error is taken once from the mailbox, then the timeout hook keeps
/// answering `Busy`; the output is the neutral frame.
#[test]
fn busy_stays_busy_after_it_is_taken() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    let flags = has(MF_SOURCE_READERF_ERROR);
    deliver(&rig, MF_E_HW_MFT_FAILED_START_STREAMING, flags, None);
    let first = next(&mut rig);
    assert_eq!(first.as_ref().err(), Some(&busy()));
    assert!(is_neutral(&first));
    assert_eq!(next(&mut rig).err(), Some(busy()));
    assert_eq!(rig.requests.load(SeqCst), 0);
}

#[test]
fn the_busy_status_after_a_published_frame_reads_busy() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert!(next(&mut rig).is_ok());
    deliver(&rig, MF_E_HW_MFT_FAILED_START_STREAMING, 0, None);
    assert_eq!(next(&mut rig).err(), Some(busy()));
    assert_eq!(next(&mut rig).err(), Some(busy()));
    assert_eq!(rig.requests.load(SeqCst), 1);
}

/// The mailbox and the hook agree on the first kind stored: a later busy
/// status does not replace it.
#[test]
fn a_busy_status_after_the_stream_was_lost_as_other_still_sends_other() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    // Built by hand: production always stops the session before it stores
    // a kind, and then no later callback of it reaches `lose`.
    rig.lost.set(0, CaptureErrorKind::Other);
    let flags = has(MF_SOURCE_READERF_ERROR);
    deliver(&rig, MF_E_HW_MFT_FAILED_START_STREAMING, flags, None);
    assert_eq!(next(&mut rig).err(), Some(other()));
    assert_eq!(next(&mut rig).err(), Some(other()));
}

/// A panic in a callback after the stream was lost as `Busy` (here at the
/// stall point that runs before the stop is read; the publish path's
/// panic seam is not reached once the session is stopped) ends the stream
/// as `Other`, which does not replace the stored `Busy`.
#[test]
fn a_panic_after_busy_keeps_busy() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    let flags = has(MF_SOURCE_READERF_ERROR);
    deliver(&rig, MF_E_HW_MFT_FAILED_START_STREAMING, flags, None);
    assert_eq!(next(&mut rig).err(), Some(busy()));
    let planted = rig.shared.stall.set(Box::new(|at, _| {
        if at == Stall::Counted {
            panic!("planted after busy");
        }
    }));
    assert!(planted.is_ok());
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(next(&mut rig).err(), Some(busy()));
    assert_eq!(next(&mut rig).err(), Some(busy()));
    assert_eq!(rig.requests.load(SeqCst), 0);
}

#[test]
fn a_reader_error_reaches_the_receiver_as_an_error() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    deliver(&rig, S_OK, has(MF_SOURCE_READERF_ERROR), None);
    let next = next(&mut rig);
    assert_eq!(next.as_ref().err(), Some(&other()));
    assert!(is_neutral(&next));
}

#[test]
fn a_stream_tick_or_a_missing_sample_publishes_nothing_and_requests_the_next() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    deliver(
        &rig,
        S_OK,
        has(MF_SOURCE_READERF_STREAMTICK),
        Some(&nv12_sample()),
    );
    deliver(&rig, S_OK, 0, None);
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    assert_eq!(rig.requests.load(SeqCst), 2);
}

#[test]
fn a_type_change_rereads_the_layout() {
    let mf = MediaFoundationForTest::start();
    for flag in [
        MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
        MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED,
    ] {
        // Read as the old YUY2 layout, the NV12 buffer is too short.
        let current = Some(layout(Packing::Nv12, None));
        let mut rig = rig(mf.ready, Packing::Yuy2, current);
        deliver(&rig, S_OK, 0, Some(&nv12_sample()));
        assert_eq!(next(&mut rig).err(), Some(timeout()));
        deliver(&rig, S_OK, has(flag), Some(&nv12_sample()));
        assert!(next(&mut rig).is_ok(), "{flag:?}");
        assert_eq!(rig.requests.load(SeqCst), 2);
    }
}

#[test]
fn a_type_change_to_a_type_the_frame_path_cannot_read_ends_the_stream() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    let flags = has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    deliver(&rig, S_OK, flags, Some(&nv12_sample()));
    assert_eq!(next(&mut rig).err(), Some(other()));
    assert_eq!(rig.requests.load(SeqCst), 0);
}

#[test]
fn an_empty_reader_slot_is_closing_not_an_error() {
    let mf = MediaFoundationForTest::start();
    let mut rig = bare_rig(mf.ready, Packing::Nv12);
    let flags = has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    deliver(&rig, S_OK, flags, Some(&nv12_sample()));
    assert_eq!(next(&mut rig).err(), Some(timeout()));
}

#[test]
fn nothing_is_published_or_requested_after_closing() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    rig.session.stop();
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    assert_eq!(rig.requests.load(SeqCst), 0);
}

#[test]
fn a_failed_request_ends_the_stream() {
    let mf = MediaFoundationForTest::start();
    let mut rig = bare_rig(mf.ready, Packing::Nv12);
    rig.shared.put_reader(
        0,
        Requester::Scripted(Script {
            on_request: Box::new(|| Err(Error::from_hresult(E_FAIL))),
            current: None,
            ..Script::default()
        }),
    );
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(next(&mut rig).err(), Some(other()));
    assert!(lost(&mut rig));
}

/// The mandatory "model returns nothing" shape for this stage: a sample
/// the frame path cannot read is never published, only counted.
#[test]
fn a_sample_the_frame_path_cannot_read_is_skipped_counted_and_never_published() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    let bytes = picture_bytes(Packing::Nv12, WIDTH as usize);
    let short = sample_of(&[&memory_buffer(&bytes, bytes.len() - 1)]);
    deliver(&rig, S_OK, 0, Some(&short));
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    assert_eq!(rig.shared.skipped.load(SeqCst), 1);
    assert_eq!(rig.requests.load(SeqCst), 1);
}

/// The mandatory "errors" shape, through the interface: a panic inside
/// the callback does not abort the process; it publishes nothing, ends the
/// stream (stopped, `lost`, `Other` for the receivers) and the call
/// returns `S_OK`. The panic happens with the publisher's lock held, which
/// poisons it; closing still works, and the buffer was unlocked.
#[test]
fn a_panic_in_the_publish_path_fails_the_receivers_and_returns() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    test_seams::PANIC.with(|panic| panic.set(true));
    let buffer = whole(Packing::Nv12, WIDTH as usize);
    deliver(&rig, S_OK, 0, Some(&sample_of(&[&buffer])));
    assert_unlocked(&buffer);
    assert_eq!(next(&mut rig).err(), Some(other()));
    assert!(lost(&mut rig));
    assert!(rig.session.stopped());
    assert_eq!(rig.requests.load(SeqCst), 0);
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert!(lost(&mut rig));
    assert!(rig.shared.take_publisher().is_some());
    assert_eq!(next(&mut rig).err(), Some(other()));
}

/// The re-entry flag is per thread, so a panic that left it set would make
/// this thread's next callback, for any camera, look re-entered.
#[test]
fn the_re_entry_flag_is_cleared_after_a_panic() {
    let mf = MediaFoundationForTest::start();
    let panicked = rig(mf.ready, Packing::Nv12, None);
    test_seams::PANIC.with(|panic| panic.set(true));
    deliver(&panicked, S_OK, 0, Some(&nv12_sample()));
    let mut fresh = rig(mf.ready, Packing::Nv12, None);
    deliver(&fresh, S_OK, 0, Some(&nv12_sample()));
    assert!(next(&mut fresh).is_ok());
    assert!(!fresh.session.stopped());
    assert_eq!(fresh.shared.re_entered.load(SeqCst), 0);
    assert_eq!(fresh.requests.load(SeqCst), 1);
}

#[test]
fn a_late_callback_after_the_publisher_was_taken_publishes_nothing() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    drop(rig.shared.take_publisher());
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    // Closed: every wait now returns `Other` at once.
    assert_eq!(next(&mut rig).err(), Some(other()));
    // Nor does it count as a sample that arrived.
    assert_eq!(rig.shared.last_layout(), None);
}

#[test]
fn no_read_is_requested_after_the_reader_is_taken() {
    let mf = MediaFoundationForTest::start();
    let rig = bare_rig(mf.ready, Packing::Nv12);
    let requests = Arc::clone(&rig.requests);
    let held_during_request = Arc::new(AtomicBool::new(false));
    let held = Arc::clone(&held_during_request);
    // A weak reference: the slot belongs to `Shared`, so a strong one
    // would be a cycle.
    let weak = Arc::downgrade(&rig.shared);
    rig.shared.put_reader(
        0,
        Requester::Scripted(Script {
            on_request: Box::new(move || {
                requests.fetch_add(1, SeqCst);
                // Close takes the reader under this lock, so it cannot take
                // it while the request runs.
                let shared = weak.upgrade().unwrap();
                held.store(shared.reader.try_lock().is_err(), SeqCst);
                Ok(())
            }),
            current: None,
            ..Script::default()
        }),
    );
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(rig.requests.load(SeqCst), 1);
    assert!(
        held_during_request.load(SeqCst),
        "the request ran outside the lock"
    );
    assert!(rig.shared.take_reader().is_some());
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    deliver(
        &rig,
        S_OK,
        has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED),
        None,
    );
    assert_eq!(rig.requests.load(SeqCst), 1);
}

/// A rig whose one request calls the callback back on the requesting
/// thread with `status`, run from a thread of its own; panics if that
/// blocks.
fn re_entered_with(status: HRESULT) -> Rig {
    let ready = available::ready().expect("Media Foundation is missing");
    let rig = bare_rig(ready, Packing::Nv12);
    let requests = Arc::clone(&rig.requests);
    let weak = Arc::downgrade(&rig.shared);
    let session = Arc::clone(&rig.session);
    rig.shared.put_reader(
        0,
        Requester::Scripted(Script {
            on_request: Box::new(move || {
                requests.fetch_add(1, SeqCst);
                // Media Foundation calling back on the requesting thread.
                if let Some(shared) = weak.upgrade() {
                    deliver_to(&callback_for(&shared, &session), status, 0, None);
                }
                Ok(())
            }),
            current: None,
            ..Script::default()
        }),
    );
    let (done, finished) = mpsc::channel();
    let (shared, session) = (Arc::clone(&rig.shared), Arc::clone(&rig.session));
    // On its own thread: a wrong implementation deadlocks there, and this
    // test fails on the bounded wait instead of hanging.
    std::thread::spawn(move || {
        deliver_to(&callback_for(&shared, &session), S_OK, 0, None);
        let _ = done.send(());
    });
    finished
        .recv_timeout(Duration::from_secs(10))
        .expect("the re-entered callback blocked");
    rig
}

#[test]
fn a_re_entered_callback_does_not_take_the_lock() {
    let mut rig = re_entered_with(S_OK);
    assert_eq!(rig.shared.re_entered.load(SeqCst), 1);
    assert!(rig.session.stopped());
    assert_eq!(rig.requests.load(SeqCst), 1);
    // The stream ends through the timeout hook as a lost device.
    assert_eq!(next(&mut rig).err(), Some(other()));
    drop(rig.shared.take_reader());
}

#[test]
fn a_re_entered_callback_with_the_start_failure_reads_busy() {
    let mut rig = re_entered_with(MF_E_HW_MFT_FAILED_START_STREAMING);
    assert_eq!(rig.shared.re_entered.load(SeqCst), 1);
    assert_eq!(next(&mut rig).err(), Some(busy()));
    assert_eq!(next(&mut rig).err(), Some(busy()));
    drop(rig.shared.take_reader());
}

#[test]
fn on_flush_marks_the_reader_flushed() {
    let ready = available::ready().expect("Media Foundation is missing");
    let rig = bare_rig(ready, Packing::Nv12);
    assert!(!rig.session.flushed());
    // SAFETY: a live interface.
    unsafe { rig.callback.OnFlush(0) }.unwrap();
    assert!(rig.session.flushed());
}

/// Around `OnReadSample` called through the interface, as Media
/// Foundation calls it.
#[test]
fn the_frame_path_allocates_nothing() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    let memory = nv12_sample();
    let (buffer, _) = two_d_buffer(Packing::Nv12, false);
    let two_d = sample_of(&[&buffer]);
    for sample in [&memory, &two_d] {
        // Warm-up: the first publish starts a generation.
        deliver(&rig, S_OK, 0, Some(sample));
        drop(next(&mut rig).unwrap());
        let count = allocations_in(|| deliver(&rig, S_OK, 0, Some(sample)));
        assert_eq!(count, 0);
        drop(next(&mut rig).unwrap());
    }
}

// --- the neutral frame --------------------------------------------------------

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

/// Whether the output for `next` is the neutral frame, every pixel of it.
fn is_neutral(next: &Result<PooledFrame, StageError>) -> bool {
    let buffer = FrameBuffer::new(PixelFormat::Bgra8, size(64, 32)).unwrap();
    let stamp = buffer.frame(fixed_generation(1), 0, at(0)).stamp();
    let rect = PixelRect {
        x: 2,
        y: 2,
        width: 4,
        height: 4,
    };
    let region = CoverRegion::new(rect, Some(TrackId(1)), None).unwrap();
    let plan = fake_plan(stamp, PolicyOutput::Covered, &[region]);
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size(64, 32)).unwrap();
    let mut cover = FakeCover::marker();
    let frame = output_for(
        next,
        &plan,
        &PolicyConfig::default(),
        &mut cover,
        OutputLoan::new(out.frame_mut()),
    );
    let neutral = frame
        .plane()
        .0
        .iter()
        .enumerate()
        .all(|(at, byte)| *byte == if at % 4 == 3 { 0xFF } else { 0x80 });
    frame.is_neutral() && neutral
}

// --- the owner thread, listing and opening: real Media Foundation calls and
// seams; no device is activated ---------------------------------------------

/// Tests that take the process-wide one-camera guard run one at a time
/// under `cargo test`, which runs tests on threads of one process.
static OPEN_FLAG: Mutex<()> = Mutex::new(());

fn open_flag() -> MutexGuard<'static, ()> {
    OPEN_FLAG.lock().unwrap_or_else(PoisonError::into_inner)
}

const NO_SUCH_DEVICE: &str = "garim-test-no-such-device";

fn missing() -> DeviceId {
    DeviceId(String::from(NO_SUCH_DEVICE))
}

fn request() -> CaptureRequest {
    CaptureRequest {
        output_size: size(64, 32),
        fps: NonZeroU32::new(30).unwrap(),
        consumers: NonZeroU8::MIN,
        when_gone: crate::capture::WhenGone::OpenDefault,
    }
}

fn not_found() -> StageError {
    StageError::capture(CaptureErrorKind::NotFound)
}

/// A trace that records every step and runs `on_step` at each.
fn traced_with(on_step: impl Fn(Step) + Send + Sync + 'static) -> (Trace, Arc<Seen>) {
    let seen = Arc::new(Seen {
        steps: Mutex::new(Vec::new()),
        on_step: Box::new(on_step),
    });
    (
        Trace {
            seen: Some(Arc::clone(&seen)),
        },
        seen,
    )
}

fn traced() -> (Trace, Arc<Seen>) {
    traced_with(|_| {})
}

fn steps(seen: &Seen) -> Vec<Step> {
    seen.steps
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn ready() -> Ready {
    available::ready().expect(
        "Media Foundation is missing: on Windows Server install the \
         Server-Media-Foundation feature, on Windows N the Media Feature Pack",
    )
}

/// What a thread that only starts and stops Media Foundation notes.
const START_AND_STOP: [Step; 4] = [
    Step::EnterApartment,
    Step::StartMediaFoundation,
    Step::StopMediaFoundation,
    Step::LeaveApartment,
];

#[test]
fn the_backend_makes_no_media_foundation_call_without_the_libraries() {
    let _flag = open_flag();
    let (trace, seen) = traced();
    assert_eq!(
        devices_with(None, trace.clone(), OPEN_BOUND),
        Err(NO_MEDIA_FOUNDATION)
    );
    assert_eq!(
        formats_with(None, &missing(), trace.clone(), OPEN_BOUND),
        Err(NO_MEDIA_FOUNDATION)
    );
    let opened = open_with(
        None,
        &missing(),
        request(),
        trace,
        OPEN_BOUND,
        Seams::product(),
    );
    assert_eq!(opened.err(), Some(NO_MEDIA_FOUNDATION));
    assert_eq!(NO_MEDIA_FOUNDATION.recovery, Recovery::Fatal);
    assert!(steps(&seen).is_empty(), "{:?}", steps(&seen));
}

/// The listing's content depends on the machine's cameras and is not
/// asserted; nothing about a listed device is printed.
#[test]
fn listing_starts_and_stops_com_and_media_foundation_in_pairs() {
    let (trace, seen) = traced();
    let listed = devices_with(Some(ready()), trace, OPEN_BOUND);
    assert_eq!(listed.map(drop), Ok(()));
    assert_eq!(steps(&seen), START_AND_STOP);
}

// --- a listed source as a device: attribute stores built in memory, no
// device and no enumeration ------------------------------------------------

/// An attribute store holding `link` as the symbolic link and `name` as
/// the friendly name, each only when given.
fn source(link: Option<PCWSTR>, name: Option<PCWSTR>) -> IMFAttributes {
    // SAFETY: the fixture started Media Foundation; a live store; the keys
    // are static; the values are NUL-terminated and live for the call.
    unsafe {
        let mut store: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut store, 2).unwrap();
        let store = store.unwrap();
        if let Some(link) = link {
            let key = &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK;
            store.SetString(key, link).unwrap();
        }
        if let Some(name) = name {
            store
                .SetString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, name)
                .unwrap();
        }
        store
    }
}

fn device(id: &str, name: &str) -> Device {
    Device {
        id: DeviceId(String::from(id)),
        name: String::from(name),
    }
}

/// Passes a synthetic device-interface path, longer than 128 UTF-16 units
/// and of no real device (every id is zero), as one literal to `$with`:
/// `w` for the wide string, `concat` for the `&str`, so the two cannot
/// differ.
macro_rules! with_long_link {
    ($with:ident) => {
        $with!(
            r"\\?\usb#vid_0000&pid_0000&rev_0000&mi_00#0&00000000&0&0000#{e5323777-f976-4f5b-9b55-b94699c46e44}\{00000000-0000-0000-0000-000000000000}"
        )
    };
}

#[test]
fn a_source_with_a_link_and_a_name_becomes_that_device() {
    let _mf = MediaFoundationForTest::start();
    let link: &str = with_long_link!(concat);
    assert!(link.encode_utf16().count() > 128, "the link is too short");
    let listed = source(Some(with_long_link!(w)), Some(w!("Test camera")));
    assert_eq!(device_of(&listed), Some(device(link, "Test camera")));
}

/// A lossy conversion would list the source under an id `find` never
/// matches.
#[test]
fn a_source_whose_link_is_not_valid_utf16_is_skipped() {
    let _mf = MediaFoundationForTest::start();
    let link: [u16; 2] = [0xD800, 0];
    let listed = source(Some(PCWSTR(link.as_ptr())), Some(w!("Test camera")));
    assert_eq!(device_of(&listed), None);
}

#[test]
fn a_source_without_a_symbolic_link_is_skipped() {
    let _mf = MediaFoundationForTest::start();
    assert_eq!(device_of(&source(None, Some(w!("Test camera")))), None);
}

#[test]
fn a_source_without_a_name_has_an_empty_name() {
    let _mf = MediaFoundationForTest::start();
    let listed = source(Some(w!("\\\\?\\usb#test")), None);
    assert_eq!(device_of(&listed), Some(device("\\\\?\\usb#test", "")));
}

/// The name is read strictly: one that is not valid UTF-16 is empty, and
/// the device is kept (its id is the link). A valid unit stands before
/// the lone surrogate, so a conversion that drops or replaces the bad
/// unit would leave a name that is not empty. Whether such a name should
/// be shown with replacement characters is open:
/// <https://github.com/ndotcom/garim/issues/189>.
#[test]
fn a_source_whose_name_is_not_valid_utf16_has_an_empty_name() {
    let _mf = MediaFoundationForTest::start();
    let name: [u16; 3] = [u16::from(b'A'), 0xD800, 0];
    let listed = source(Some(w!("\\\\?\\usb#test")), Some(PCWSTR(name.as_ptr())));
    assert_eq!(device_of(&listed), Some(device("\\\\?\\usb#test", "")));
}

#[test]
fn a_source_whose_name_is_not_a_string_has_an_empty_name() {
    let _mf = MediaFoundationForTest::start();
    let listed = source(Some(w!("\\\\?\\usb#test")), None);
    // SAFETY: the fixture started Media Foundation; a live store; the key
    // and the value are static GUIDs.
    unsafe {
        listed
            .SetGUID(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &MFVideoFormat_NV12)
            .unwrap();
    }
    assert_eq!(device_of(&listed), Some(device("\\\\?\\usb#test", "")));
}

#[test]
fn a_name_with_non_ascii_text_is_kept() {
    let _mf = MediaFoundationForTest::start();
    let listed = source(Some(w!("\\\\?\\usb#test")), Some(w!("가림 카메라")));
    assert_eq!(
        device_of(&listed).map(|found| found.name),
        Some(String::from("가림 카메라"))
    );
}

#[test]
fn a_source_whose_link_is_not_a_string_is_skipped() {
    let _mf = MediaFoundationForTest::start();
    let listed = source(None, Some(w!("Test camera")));
    // SAFETY: the fixture started Media Foundation; a live store; the key
    // and the value are static GUIDs.
    unsafe {
        listed
            .SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                &MFVideoFormat_NV12,
            )
            .unwrap();
    }
    assert_eq!(device_of(&listed), None);
}

#[test]
fn a_source_with_an_empty_link_is_kept_with_that_id() {
    let _mf = MediaFoundationForTest::start();
    let listed = source(Some(w!("")), Some(w!("Test camera")));
    assert_eq!(device_of(&listed), Some(device("", "Test camera")));
}

#[test]
fn com_and_media_foundation_start_and_stop_in_pairs() {
    let (trace, seen) = traced();
    let formats = formats_with(Some(ready()), &missing(), trace, OPEN_BOUND);
    assert_eq!(formats, Err(not_found()));
    assert_eq!(steps(&seen), START_AND_STOP);
}

#[test]
fn opening_a_device_that_is_not_listed_is_not_found() {
    let _flag = open_flag();
    let (trace, seen) = traced();
    let opened = open_with(
        Some(ready()),
        &missing(),
        request(),
        trace,
        OPEN_BOUND,
        Seams::product(),
    );
    assert_eq!(opened.err(), Some(not_found()));
    assert_eq!(
        steps(&seen),
        [
            Step::EnterApartment,
            Step::StartMediaFoundation,
            Step::TakePublisher,
            Step::TakeReader,
            Step::StopMediaFoundation,
            Step::LeaveApartment,
            Step::ReleaseGuard,
        ]
    );
    // The guard was released before the answer: a second try is not `Busy`.
    let opened = open_with(
        Some(ready()),
        &missing(),
        request(),
        traced().0,
        OPEN_BOUND,
        Seams::product(),
    );
    assert_eq!(opened.err(), Some(not_found()));
}

#[test]
fn a_second_open_while_one_is_open_is_busy() {
    let _flag = open_flag();
    let held = OpenGuard::acquire().unwrap();
    let (trace, seen) = traced();
    let opened = open_with(
        Some(ready()),
        &missing(),
        request(),
        trace,
        OPEN_BOUND,
        Seams::product(),
    );
    assert_eq!(
        opened.err(),
        Some(StageError::capture(CaptureErrorKind::Busy))
    );
    assert!(steps(&seen).is_empty());
    drop(held);
    let opened = open_with(
        Some(ready()),
        &missing(),
        request(),
        traced().0,
        OPEN_BOUND,
        Seams::product(),
    );
    assert_eq!(opened.err(), Some(not_found()));
}

/// The `Reader`'s `Send` and `Sync` rest on every reader living in the
/// multithreaded apartment: a thread already in a single-threaded one
/// starts nothing.
#[test]
fn the_owner_thread_fails_outside_the_multithreaded_apartment() {
    let ready = ready();
    let (trace, seen) = traced();
    let started = std::thread::spawn(move || {
        // SAFETY: no reserved pointer; paired with `CoUninitialize` below.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .expect("CoInitializeEx (apartment-threaded) failed");
        let started = start(ready, &trace).map(drop);
        // SAFETY: pairs the call above, on this thread.
        unsafe { CoUninitialize() };
        started
    })
    .join()
    .unwrap();
    assert_eq!(started, Err(other()));
    assert!(steps(&seen).is_empty(), "{:?}", steps(&seen));
}

/// The close order: publisher, then the reader taken
/// out of the slot, then its flush (with the slot empty and the guard still
/// held), then release, shut-down, and the guard last.
#[test]
fn the_close_sequence_runs_in_order_and_leaves_no_interface() {
    let _flag = open_flag();
    let ready = ready();
    let mut rig = bare_rig(ready, Packing::Nv12);
    // What each step finds: the publisher gone and the reader still in its
    // slot when the publisher step is noted; the slot empty at the reader
    // step.
    let order_held = Arc::new(AtomicBool::new(true));
    let (held, watched) = (Arc::clone(&order_held), Arc::downgrade(&rig.shared));
    let (trace, seen) = traced_with(move |step| {
        let Some(shared) = watched.upgrade() else {
            return;
        };
        let in_slot = shared.reader.try_lock().is_ok_and(|slot| slot.is_some());
        let right = match step {
            Step::TakePublisher => !shared.has_publisher() && in_slot,
            Step::TakeReader => !shared.has_publisher() && !in_slot,
            _ => true,
        };
        if !right {
            held.store(false, SeqCst);
        }
    });
    let guard = OpenGuard::acquire().unwrap();
    let started = start(ready, &trace).unwrap();
    let observed = Arc::new(Mutex::new(Vec::new()));
    let seen_at_flush = Arc::clone(&observed);
    let weak = Arc::downgrade(&rig.shared);
    let session = Arc::clone(&rig.session);
    rig.shared.put_reader(
        0,
        Requester::Scripted(Script {
            on_flush: Box::new(move || {
                let shared = weak.upgrade().unwrap();
                let slot_empty = shared.reader.try_lock().is_ok_and(|slot| slot.is_none());
                let guard_held = OpenGuard::acquire().is_err();
                seen_at_flush.lock().unwrap().push((slot_empty, guard_held));
                // SAFETY: a live interface.
                unsafe { callback_for(&shared, &session).OnFlush(0) }
            }),
            ..Script::default()
        }),
    );
    let closed = close(rig_parts(&rig), started, Some(guard), FLUSH_BOUND, &trace);
    assert_eq!(closed, Closed::Released);
    assert_eq!(
        steps(&seen),
        [
            Step::EnterApartment,
            Step::StartMediaFoundation,
            Step::TakePublisher,
            Step::TakeReader,
            Step::Flush,
            Step::ReleaseReader,
            Step::StopMediaFoundation,
            Step::LeaveApartment,
            Step::ReleaseGuard,
        ]
    );
    // One flush, made with the slot empty and the guard held.
    assert_eq!(*observed.lock().unwrap(), [(true, true)]);
    assert!(order_held.load(SeqCst), "a step ran out of order");
    assert!(rig.shared.reader.lock().unwrap().is_none());
    assert_eq!(next(&mut rig).err(), Some(other()));
    assert!(OpenGuard::acquire().is_ok());
}

/// When `OnFlush` never comes, or the flush itself fails, nothing is shut
/// down: the objects, Media Foundation and the apartment are leaked, and
/// the receivers are still closed. (No guard is passed: a leaked one would
/// hold `Busy` for every later test of this process.)
#[test]
fn a_close_whose_flush_never_comes_leaks_instead_of_shutting_down() {
    let ready = ready();
    for flush_fails in [false, true] {
        let (trace, seen) = traced();
        let mut rig = bare_rig(ready, Packing::Nv12);
        rig.shared.put_reader(
            0,
            Requester::Scripted(Script {
                on_flush: Box::new(move || {
                    if flush_fails {
                        Err(Error::from_hresult(E_FAIL))
                    } else {
                        Ok(())
                    }
                }),
                ..Script::default()
            }),
        );
        // A read is outstanding, so a failed flush cannot prove that no
        // callback will use the reader.
        assert!(rig.shared.request_next(&rig.session));
        let (shared, session) = (Arc::clone(&rig.shared), Arc::clone(&rig.session));
        // On a thread of its own: it ends with COM and Media Foundation
        // started, as a leaking owner thread does.
        let closing = trace.clone();
        let closed = std::thread::spawn(move || {
            let parts = Parts {
                session: Some(session),
                ..Parts::new(shared)
            };
            let started = start(ready, &closing).unwrap();
            close(parts, started, None, Duration::from_millis(20), &closing)
        })
        .join()
        .unwrap();
        assert_eq!(closed, Closed::Leaked, "flush fails: {flush_fails}");
        assert_eq!(
            steps(&seen),
            [
                Step::EnterApartment,
                Step::StartMediaFoundation,
                Step::TakePublisher,
                Step::TakeReader,
                Step::Flush,
                Step::Leak,
            ],
            "flush fails: {flush_fails}"
        );
        assert_eq!(next(&mut rig).err(), Some(other()));
    }
}

/// `open` returns `Other` once its bound passes, while the owner thread is
/// stalled; the owner then closes what it built and releases the guard.
#[test]
fn open_waits_for_the_owner_at_most_its_bound() {
    let _flag = open_flag();
    let (go, stalled) = mpsc::channel::<()>();
    let (guard_released, released) = mpsc::sync_channel::<()>(1);
    let stalled = Mutex::new(stalled);
    let guard_released = Mutex::new(guard_released);
    let (trace, _seen) = traced_with(move |step| {
        if step == Step::EnterApartment {
            let _ = stalled.lock().unwrap().recv();
        }
        if step == Step::ReleaseGuard {
            let _ = guard_released.lock().unwrap().try_send(());
        }
    });
    let ready = ready();
    let (done, opened) = mpsc::channel();
    // On its own thread: an unbounded wait hangs there, and this test
    // fails on its own bounded wait instead.
    std::thread::spawn(move || {
        let opened = open_with(
            Some(ready),
            &missing(),
            request(),
            trace,
            Duration::from_millis(50),
            Seams::product(),
        );
        let _ = done.send(opened.err());
    });
    let opened = opened
        .recv_timeout(Duration::from_secs(10))
        .expect("open did not return within its bound");
    assert_eq!(opened, Some(other()));
    go.send(()).unwrap();
    released
        .recv_timeout(Duration::from_secs(10))
        .expect("the owner thread did not release the guard");
}

/// What a scripted open reports.
fn configured() -> Configured {
    Configured {
        layout: layout(Packing::Nv12, None),
        requested_code: *b"NV12",
        active: ActiveFormat {
            size: size(WIDTH, HEIGHT),
            code: *b"NV12",
            min_fps: 30.0,
            max_fps: 30.0,
        },
        scaled: false,
    }
}

/// A camera whose owner thread never answers the close request.
fn camera_with_a_stuck_owner(
    ready: Ready,
) -> (
    MediaFoundationCamera,
    mpsc::Receiver<Command>,
    mpsc::SyncSender<Closed>,
) {
    let (camera, inbox, closed_signal, _) = stuck_camera_and_receiver(ready);
    (camera, inbox, closed_signal)
}

/// As `camera_with_a_stuck_owner`, with the camera's one receiver.
fn stuck_camera_and_receiver(
    ready: Ready,
) -> (
    MediaFoundationCamera,
    mpsc::Receiver<Command>,
    mpsc::SyncSender<Closed>,
    FrameReceiver,
) {
    let (commands, inbox) = mpsc::sync_channel(1);
    let (closed_signal, closed) = mpsc::sync_channel(1);
    let rig = bare_rig(ready, Packing::Nv12);
    rig.shared.set_configured(configured());
    let reopen = rig_reopen(&rig);
    let camera = MediaFoundationCamera {
        owner: Owner {
            commands,
            close_asked: rig.closed,
            closed: Some(closed),
        },
        shared: rig.shared,
        reopen,
    };
    (camera, inbox, closed_signal, rig.receiver)
}

#[test]
fn dropping_a_camera_whose_owner_does_not_close_returns_within_its_bound() {
    let (camera, inbox, _never) = camera_with_a_stuck_owner(ready());
    let close_asked = Arc::clone(&camera.owner.close_asked);
    let (done, dropped) = mpsc::channel();
    std::thread::spawn(move || {
        drop(camera);
        let _ = done.send(());
    });
    dropped
        .recv_timeout(Duration::from_secs(10))
        .expect("the drop waited without its bound");
    assert!(close_asked.load(SeqCst));
    assert!(matches!(inbox.try_recv(), Ok(Command::Close)));
}

#[test]
fn diagnostics_read_only_what_open_and_the_callback_stored() {
    let (camera, _inbox, closed_signal) = camera_with_a_stuck_owner(ready());
    camera.shared.skipped.store(3, SeqCst);
    let diagnostics = camera_diagnostics(&camera).unwrap();
    assert_eq!(diagnostics.active, configured().active);
    assert_eq!(diagnostics.requested_code, *b"NV12");
    assert_eq!(diagnostics.out_of_bounds, 3);
    assert_eq!(diagnostics.pool_drops, 0);
    // The owner closes at once, so the drop does not wait.
    closed_signal.send(Closed::Released).unwrap();
}

#[test]
fn packing_codes_are_the_four_character_codes() {
    assert_eq!(Packing::Nv12.code(), *b"NV12");
    assert_eq!(Packing::Yuy2.code(), *b"YUY2");
}

/// The last buffer's code and matrix as the diagnostics report them.
fn last_buffer(camera: &MediaFoundationCamera) -> (Option<[u8; 4]>, Option<Matrix>) {
    let diagnostics = camera_diagnostics(camera).unwrap();
    (diagnostics.last_buffer_code, diagnostics.last_matrix)
}

fn nv12_bt709() -> SampleLayout {
    SampleLayout {
        matrix: Some(Matrix::Bt709),
        ..layout(Packing::Nv12, None)
    }
}

fn yuy2_sample() -> IMFSample {
    sample_of(&[&whole(Packing::Yuy2, 2 * WIDTH as usize)])
}

/// The mandatory "returns nothing" case: no sample has reached the frame
/// path, so there is no last buffer. A stream tick (even with a sample), a
/// callback with no sample and a failing status are not samples that
/// arrived.
#[test]
fn diagnostics_have_no_buffer_code_before_a_sample_arrives() {
    let (camera, _inbox, closed_signal) = camera_with_a_stuck_owner(ready());
    assert_eq!(last_buffer(&camera), (None, None));
    closed_signal.send(Closed::Released).unwrap();
    let mf = MediaFoundationForTest::start();
    let empty = rig(mf.ready, Packing::Nv12, None);
    let tick = has(MF_SOURCE_READERF_STREAMTICK);
    deliver(&empty, S_OK, tick, Some(&nv12_sample()));
    assert_eq!(empty.shared.last_layout(), None);
    deliver(&empty, S_OK, 0, None);
    assert_eq!(empty.shared.last_layout(), None);
    let failed = rig(mf.ready, Packing::Nv12, None);
    deliver(&failed, E_FAIL, 0, Some(&nv12_sample()));
    assert_eq!(failed.shared.last_layout(), None);
}

#[test]
fn diagnostics_report_the_layouts_code_and_matrix_after_a_sample() {
    let mf = MediaFoundationForTest::start();
    let (camera, _inbox, closed_signal) = camera_with_a_stuck_owner(mf.ready);
    camera.shared.set_layout(nv12_bt709());
    let (callback, _session) = session_callback(&camera.shared);
    deliver_to(&callback, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(last_buffer(&camera), (Some(*b"NV12"), Some(Matrix::Bt709)));
    // The fixture is read, not refused.
    assert_eq!(camera_diagnostics(&camera).unwrap().out_of_bounds, 0);
    closed_signal.send(Closed::Released).unwrap();
    drop(camera);
    // The layout differs from what open requested: the layout is reported.
    let (camera, _inbox, closed_signal) = camera_with_a_stuck_owner(mf.ready);
    camera.shared.set_layout(layout(Packing::Yuy2, None));
    let (callback, _session) = session_callback(&camera.shared);
    deliver_to(&callback, S_OK, 0, Some(&yuy2_sample()));
    assert_eq!(
        camera_diagnostics(&camera).unwrap().requested_code,
        *b"NV12"
    );
    assert_eq!(last_buffer(&camera), (Some(*b"YUY2"), None));
    assert_eq!(camera_diagnostics(&camera).unwrap().out_of_bounds, 0);
    closed_signal.send(Closed::Released).unwrap();
}

/// A type change is followed on any callback, but only a sample is an
/// arrival: a change with no sample, or with a tick's sample, is not.
#[test]
fn a_type_change_without_a_sample_is_not_an_arrival() {
    let mf = MediaFoundationForTest::start();
    let rig = rig(mf.ready, Packing::Yuy2, Some(nv12_bt709()));
    let changed = has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    deliver(&rig, S_OK, changed, None);
    assert_eq!(rig.shared.last_layout(), None);
    let tick = has(MF_SOURCE_READERF_STREAMTICK);
    deliver(&rig, S_OK, changed | tick, Some(&nv12_sample()));
    assert_eq!(rig.shared.last_layout(), None);
    assert_eq!(rig.requests.load(SeqCst), 2);
}

/// After a sample has arrived, the type a later change sets is reported
/// from that change on, even when no sample of it comes before the stream
/// is lost.
#[test]
fn after_an_arrival_a_type_change_without_a_sample_is_reported() {
    let mf = MediaFoundationForTest::start();
    let rig = rig(mf.ready, Packing::Yuy2, Some(nv12_bt709()));
    deliver(&rig, S_OK, 0, Some(&yuy2_sample()));
    assert_eq!(rig.shared.last_layout(), Some(layout(Packing::Yuy2, None)));
    let changed = has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    deliver(&rig, S_OK, changed, None);
    deliver(&rig, E_FAIL, 0, None);
    assert!(rig.session.stopped());
    assert_eq!(rig.shared.last_layout(), Some(nv12_bt709()));
}

#[test]
fn diagnostics_follow_a_type_change() {
    let mf = MediaFoundationForTest::start();
    let (camera, _inbox, closed_signal, _receiver) = stuck_camera_and_receiver(mf.ready);
    camera.shared.put_reader(
        0,
        Requester::Scripted(Script {
            current: Some(nv12_bt709()),
            ..Script::default()
        }),
    );
    camera.shared.set_layout(layout(Packing::Yuy2, None));
    let (callback, _session) = session_callback(&camera.shared);
    deliver_to(&callback, S_OK, 0, Some(&yuy2_sample()));
    assert_eq!(last_buffer(&camera), (Some(*b"YUY2"), None));
    let changed = has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    deliver_to(&callback, S_OK, changed, Some(&nv12_sample()));
    assert_eq!(last_buffer(&camera), (Some(*b"NV12"), Some(Matrix::Bt709)));
    closed_signal.send(Closed::Released).unwrap();
}

/// "The last buffer that arrived": a sample the frame path refuses still
/// arrived, so it is counted and its code reported.
#[test]
fn a_refused_sample_still_counts_as_arrived() {
    let mf = MediaFoundationForTest::start();
    let (camera, _inbox, closed_signal) = camera_with_a_stuck_owner(mf.ready);
    let bytes = picture_bytes(Packing::Nv12, WIDTH as usize);
    let short = sample_of(&[&memory_buffer(&bytes, bytes.len() - 1)]);
    let (callback, _session) = session_callback(&camera.shared);
    deliver_to(&callback, S_OK, 0, Some(&short));
    let diagnostics = camera_diagnostics(&camera).unwrap();
    assert_eq!(diagnostics.out_of_bounds, 1);
    assert_eq!(diagnostics.last_buffer_code, Some(*b"NV12"));
    closed_signal.send(Closed::Released).unwrap();
}

/// The mandatory "errors" case: a stream lost after a sample keeps
/// reporting that sample's code and matrix; diagnostics never fail.
#[test]
fn a_lost_stream_keeps_its_last_values() {
    let mf = MediaFoundationForTest::start();
    let (camera, _inbox, closed_signal) = camera_with_a_stuck_owner(mf.ready);
    camera.shared.set_layout(nv12_bt709());
    let (callback, session) = session_callback(&camera.shared);
    deliver_to(&callback, S_OK, 0, Some(&nv12_sample()));
    deliver_to(&callback, E_FAIL, 0, None);
    assert!(session.stopped());
    assert_eq!(last_buffer(&camera), (Some(*b"NV12"), Some(Matrix::Bt709)));
    closed_signal.send(Closed::Released).unwrap();
}

// --- the timeout hook ---------------------------------------------------------

fn hook_with(lost: Option<CaptureErrorKind>, listed: bool) -> (TimeoutHook, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let stored = Arc::new(Lost::default());
    if let Some(kind) = lost {
        stored.set(0, kind);
    }
    let hook = timeout_hook(
        stored,
        Arc::new(AtomicBool::new(listed)),
        Arc::new(OnceLock::new()),
        Box::new(move || {
            count.fetch_add(1, SeqCst);
        }),
    );
    (hook, asked)
}

#[test]
fn the_timeout_hook_reports_not_found_once_the_device_is_not_listed() {
    let (other_kind, busy_kind) = (CaptureErrorKind::Other, CaptureErrorKind::Busy);
    for lost in [None, Some(other_kind), Some(busy_kind)] {
        let (hook, asked) = hook_with(lost, false);
        assert_eq!(hook(), Some(not_found()), "lost: {lost:?}");
        assert_eq!(asked.load(SeqCst), 0);
    }
    assert_eq!(hook_with(Some(other_kind), true).0(), Some(other()));
    assert_eq!(hook_with(Some(busy_kind), true).0(), Some(busy()));
}

#[test]
fn the_timeout_hook_asks_at_most_once_a_second() {
    let (hook, asked) = hook_with(None, true);
    for _ in 0..3 {
        assert_eq!(hook(), None);
    }
    assert_eq!(asked.load(SeqCst), 1);
}

/// The hook's question, answered on the real calls: an id no device has is
/// not listed.
#[test]
fn a_device_that_is_not_listed_is_found_missing() {
    let mf = MediaFoundationForTest::start();
    let listed = listed(mf.ready).unwrap();
    assert!(choose(listed, NO_SUCH_DEVICE, None).is_none());
}

/// The mandatory "returns nothing" case for the device: a receiver whose
/// camera sends nothing times out, and the output is the neutral frame.
#[test]
fn a_media_foundation_camera_that_delivers_nothing_times_out_to_neutral() {
    let mut rig = rig(ready(), Packing::Nv12, None);
    let next = next(&mut rig);
    assert_eq!(next.as_ref().err(), Some(&timeout()));
    assert!(is_neutral(&next));
}

// --- native types and the read-back ------------------------------------------

fn with_rate(media_type: &IMFMediaType, (numerator, denominator): (u32, u32)) {
    // SAFETY: a live media type; `MF_MT_FRAME_RATE` is a UINT64.
    unsafe {
        media_type
            .SetUINT64(
                &MF_MT_FRAME_RATE,
                (u64::from(numerator) << 32) | u64::from(denominator),
            )
            .unwrap();
    }
}

fn video_type(subtype: GUID, frame: (u32, u32), rate: Option<(u32, u32)>) -> IMFMediaType {
    let media_type = media_type(subtype, Some(frame), None);
    if let Some(rate) = rate {
        with_rate(&media_type, rate);
    }
    media_type
}

#[test]
fn a_native_type_is_read_for_the_choice() {
    let _mf = MediaFoundationForTest::start();
    let nv12 = video_type(MFVideoFormat_NV12, (640, 480), Some((30, 1)));
    assert_eq!(
        native_type_of(&nv12),
        Some(NativeType {
            subtype: Subtype::Nv12,
            size: size(640, 480),
            rate: (30, 1),
        })
    );
    let mjpg = video_type(MFVideoFormat_MJPG, (1280, 720), Some((30000, 1001)));
    assert_eq!(
        native_type_of(&mjpg).map(|t| t.subtype),
        Some(Subtype::Mjpg)
    );
    for refused in [
        video_type(MFVideoFormat_H264, (640, 480), Some((30, 1))),
        video_type(MFVideoFormat_NV12, (641, 480), Some((30, 1))),
        video_type(MFVideoFormat_NV12, (0, 480), Some((30, 1))),
        video_type(MFVideoFormat_NV12, (640, 480), Some((0, 1))),
        video_type(MFVideoFormat_NV12, (640, 480), Some((30, 0))),
        video_type(MFVideoFormat_NV12, (640, 480), None),
    ] {
        assert_eq!(native_type_of(&refused), None);
    }
}

#[test]
fn a_current_type_unlike_the_type_set_is_refused() {
    let _mf = MediaFoundationForTest::start();
    let set = video_type(MFVideoFormat_NV12, (640, 480), Some((30, 1)));
    let same = video_type(MFVideoFormat_NV12, (640, 480), Some((30, 1)));
    assert!(is_the_type_set(&set, &same));
    for unlike in [
        video_type(MFVideoFormat_NV12, (1280, 720), Some((30, 1))),
        video_type(MFVideoFormat_NV12, (640, 480), Some((15, 1))),
        video_type(MFVideoFormat_YUY2, (640, 480), Some((30, 1))),
    ] {
        assert!(!is_the_type_set(&set, &unlike));
    }
}

/// The Motion-JPEG read-back: the current type must keep the
/// chosen native size and rate, with the decoded subtype asked for.
#[test]
fn the_decoding_asked_must_keep_the_native_size_and_rate() {
    let _mf = MediaFoundationForTest::start();
    let native = video_type(MFVideoFormat_MJPG, (640, 480), Some((30, 1)));
    let decoded = video_type(MFVideoFormat_NV12, (640, 480), Some((30, 1)));
    assert!(is_the_decoding_asked(&native, MFVideoFormat_NV12, &decoded));
    for (unlike, why) in [
        (
            video_type(MFVideoFormat_NV12, (1280, 720), Some((30, 1))),
            "size",
        ),
        (
            video_type(MFVideoFormat_NV12, (640, 480), Some((15, 1))),
            "rate",
        ),
        (video_type(MFVideoFormat_NV12, (640, 480), None), "no rate"),
        (
            video_type(MFVideoFormat_YUY2, (640, 480), Some((30, 1))),
            "subtype",
        ),
    ] {
        assert!(
            !is_the_decoding_asked(&native, MFVideoFormat_NV12, &unlike),
            "{why}"
        );
    }
}

#[test]
fn a_decoded_copy_keeps_the_native_type_but_the_subtype() {
    let mf = MediaFoundationForTest::start();
    let native = video_type(MFVideoFormat_MJPG, (640, 480), Some((30, 1)));
    let copy = decoded_copy(mf.ready, &native, MFVideoFormat_YUY2).unwrap();
    assert!(is_the_decoding_asked(&native, MFVideoFormat_YUY2, &copy));
}

// --- the scaled types ------------------------------------------------------------

const APERTURES: [GUID; 3] = [
    MF_MT_MINIMUM_DISPLAY_APERTURE,
    MF_MT_GEOMETRIC_APERTURE,
    MF_MT_PAN_SCAN_APERTURE,
];

/// The width and height, or numerator and denominator, of a packed
/// `UINT64` attribute.
fn packed(media_type: &IMFMediaType, key: &GUID) -> Option<(u32, u32)> {
    // SAFETY: a live media type.
    let value = unsafe { media_type.GetUINT64(key) }.ok()?;
    Some((
        u32::try_from(value >> 32).unwrap(),
        (value & 0xFFFF_FFFF) as u32,
    ))
}

fn nominal_range(media_type: &IMFMediaType) -> Option<i32> {
    // SAFETY: a live media type.
    let value = unsafe { media_type.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) }.ok()?;
    Some(value.cast_signed())
}

fn with_range(media_type: &IMFMediaType, range: i32) {
    // SAFETY: a live media type; the range is a UINT32.
    unsafe {
        media_type
            .SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, range.cast_unsigned())
            .unwrap();
    }
}

/// An `MFVideoArea` as its 16 bytes: `MFOffset` x and y (`fract`, then
/// `value`), then the area's `cx` and `cy`, little-endian.
fn area_bytes(offset: (i16, i16), fraction: (u16, u16), area: (i32, i32)) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(fraction.0.to_le_bytes());
    bytes.extend(offset.0.to_le_bytes());
    bytes.extend(fraction.1.to_le_bytes());
    bytes.extend(offset.1.to_le_bytes());
    bytes.extend(area.0.to_le_bytes());
    bytes.extend(area.1.to_le_bytes());
    bytes
}

fn with_blob(media_type: &IMFMediaType, key: &GUID, bytes: &[u8]) {
    // SAFETY: a live media type; the blob is copied.
    unsafe { media_type.SetBlob(key, bytes).unwrap() };
}

fn has_item(attributes: &IMFAttributes, key: &GUID) -> bool {
    // SAFETY: a live store; the key is a static GUID.
    unsafe { attributes.GetItemType(key) }.is_ok()
}

/// A native type as a camera lists it, with a stride, a sample size and
/// all three apertures over the whole frame.
fn camera_type(subtype: GUID) -> IMFMediaType {
    let native = video_type(subtype, (640, 480), Some((30, 1)));
    // SAFETY: a live media type; both are UINT32 attributes.
    unsafe {
        native.SetUINT32(&MF_MT_DEFAULT_STRIDE, 1280).unwrap();
        native.SetUINT32(&MF_MT_SAMPLE_SIZE, 614_400).unwrap();
    }
    for key in &APERTURES {
        with_blob(&native, key, &area_bytes((0, 0), (0, 0), (640, 480)));
    }
    native
}

#[test]
fn scaled_copy_asks_nv12_at_the_covering_size_with_limited_range() {
    let mf = MediaFoundationForTest::start();
    for subtype in [MFVideoFormat_NV12, MFVideoFormat_YUY2, MFVideoFormat_MJPG] {
        let native = camera_type(subtype);
        let asked = scaled_copy(mf.ready, &native, size(1280, 960)).unwrap();
        // SAFETY: a live media type.
        let asked_subtype = unsafe { asked.GetGUID(&MF_MT_SUBTYPE) }.unwrap();
        assert_eq!(asked_subtype, MFVideoFormat_NV12, "{subtype:?}");
        assert_eq!(packed(&asked, &MF_MT_FRAME_SIZE), Some((1280, 960)));
        assert_eq!(packed(&asked, &MF_MT_FRAME_RATE), Some((30, 1)));
        assert_eq!(nominal_range(&asked), Some(MFNominalRange_16_235.0));
        for gone in [MF_MT_DEFAULT_STRIDE, MF_MT_SAMPLE_SIZE]
            .iter()
            .chain(&APERTURES)
        {
            assert!(!has_item(&asked, gone), "{subtype:?} {gone:?}");
        }
        // The native type itself is left as it was.
        assert_eq!(packed(&native, &MF_MT_FRAME_SIZE), Some((640, 480)));
    }
}

/// The current type the reader answers when it scales as asked.
fn scaled_current() -> IMFMediaType {
    let current = video_type(MFVideoFormat_NV12, (1280, 960), Some((30, 1)));
    with_range(&current, MFNominalRange_16_235.0);
    current
}

fn yuy2_native() -> IMFMediaType {
    video_type(MFVideoFormat_YUY2, (640, 480), Some((30, 1)))
}

#[test]
fn scaling_holds_for_the_type_asked() {
    let _mf = MediaFoundationForTest::start();
    let ask = size(1280, 960);
    assert!(scaling_holds(
        &yuy2_native(),
        ask,
        &scaled_current(),
        &yuy2_native()
    ));
}

#[test]
fn scaling_refuses_another_size() {
    let _mf = MediaFoundationForTest::start();
    let current = video_type(MFVideoFormat_NV12, (1280, 720), Some((30, 1)));
    with_range(&current, MFNominalRange_16_235.0);
    let ask = size(1280, 960);
    assert!(!scaling_holds(
        &yuy2_native(),
        ask,
        &current,
        &yuy2_native()
    ));
}

#[test]
fn scaling_refuses_another_subtype() {
    let _mf = MediaFoundationForTest::start();
    let current = video_type(MFVideoFormat_YUY2, (1280, 960), Some((30, 1)));
    with_range(&current, MFNominalRange_16_235.0);
    let ask = size(1280, 960);
    assert!(!scaling_holds(
        &yuy2_native(),
        ask,
        &current,
        &yuy2_native()
    ));
}

#[test]
fn scaling_refuses_another_rate() {
    let _mf = MediaFoundationForTest::start();
    let current = video_type(MFVideoFormat_NV12, (1280, 960), Some((15, 1)));
    with_range(&current, MFNominalRange_16_235.0);
    let ask = size(1280, 960);
    assert!(!scaling_holds(
        &yuy2_native(),
        ask,
        &current,
        &yuy2_native()
    ));
}

#[test]
fn scaling_refuses_a_missing_range() {
    let _mf = MediaFoundationForTest::start();
    let current = video_type(MFVideoFormat_NV12, (1280, 960), Some((30, 1)));
    let ask = size(1280, 960);
    assert!(!scaling_holds(
        &yuy2_native(),
        ask,
        &current,
        &yuy2_native()
    ));
}

#[test]
fn scaling_refuses_a_full_range() {
    let _mf = MediaFoundationForTest::start();
    let current = video_type(MFVideoFormat_NV12, (1280, 960), Some((30, 1)));
    with_range(&current, MFNominalRange_0_255.0);
    let ask = size(1280, 960);
    assert!(!scaling_holds(
        &yuy2_native(),
        ask,
        &current,
        &yuy2_native()
    ));
}

#[test]
fn scaling_refuses_another_native_type_in_use() {
    let _mf = MediaFoundationForTest::start();
    let ask = size(1280, 960);
    for in_use in [
        video_type(MFVideoFormat_YUY2, (640, 480), Some((15, 1))),
        video_type(MFVideoFormat_YUY2, (1280, 720), Some((30, 1))),
        video_type(MFVideoFormat_NV12, (640, 480), Some((30, 1))),
    ] {
        assert!(!scaling_holds(
            &yuy2_native(),
            ask,
            &scaled_current(),
            &in_use
        ));
    }
}

#[test]
fn whole_frame_apertures_accepts_none_and_full_frame() {
    let _mf = MediaFoundationForTest::start();
    assert!(whole_frame_apertures(&yuy2_native()));
    assert!(whole_frame_apertures(&camera_type(MFVideoFormat_YUY2)));
}

#[test]
fn whole_frame_apertures_refuses_a_smaller_area() {
    let _mf = MediaFoundationForTest::start();
    for key in &APERTURES {
        let native = yuy2_native();
        with_blob(&native, key, &area_bytes((0, 0), (0, 0), (640, 472)));
        assert!(!whole_frame_apertures(&native), "{key:?}");
    }
}

#[test]
fn whole_frame_apertures_refuses_a_negative_area() {
    let _mf = MediaFoundationForTest::start();
    let native = yuy2_native();
    let bytes = area_bytes((0, 0), (0, 0), (-640, 480));
    with_blob(&native, &MF_MT_GEOMETRIC_APERTURE, &bytes);
    assert!(!whole_frame_apertures(&native));
}

#[test]
fn whole_frame_apertures_refuses_an_offset() {
    let _mf = MediaFoundationForTest::start();
    for (offset, fraction) in [((2, 0), (0, 0)), ((0, 2), (0, 0)), ((0, 0), (0, 1))] {
        let native = yuy2_native();
        let bytes = area_bytes(offset, fraction, (640, 480));
        with_blob(&native, &MF_MT_GEOMETRIC_APERTURE, &bytes);
        assert!(!whole_frame_apertures(&native), "{offset:?} {fraction:?}");
    }
}

#[test]
fn whole_frame_apertures_refuses_a_blob_of_another_length() {
    let _mf = MediaFoundationForTest::start();
    let whole = area_bytes((0, 0), (0, 0), (640, 480));
    let mut longer = whole.clone();
    longer.extend([0, 0, 0, 0]);
    for bytes in [&whole[..15], &longer[..]] {
        let native = yuy2_native();
        with_blob(&native, &MF_MT_MINIMUM_DISPLAY_APERTURE, bytes);
        assert!(!whole_frame_apertures(&native), "{}", bytes.len());
    }
    // An aperture that is not a blob at all.
    let native = yuy2_native();
    // SAFETY: a live media type.
    unsafe { native.SetUINT32(&MF_MT_PAN_SCAN_APERTURE, 0).unwrap() };
    assert!(!whole_frame_apertures(&native));
}

#[test]
fn native_matrix_is_stated_or_follows_the_mode_s_height() {
    // A 480-line mode is BT.601 though its scaled picture has 960 lines.
    assert_eq!(native_matrix(None, 480), Matrix::Bt601);
    assert_eq!(native_matrix(None, 1080), Matrix::Bt709);
    let bt601 = Some(MFVideoTransferMatrix_BT601.0.cast_unsigned());
    assert_eq!(native_matrix(bt601, 1080), Matrix::Bt601);
    assert_eq!(native_matrix(None, 576), Matrix::Bt601);
    assert_eq!(native_matrix(None, 578), Matrix::Bt709);
}

/// The standing proof that a camera that opens today gets today's reader:
/// one item, the callback, and no advanced processing.
#[test]
fn reader_attributes_without_the_processor_hold_only_the_callback() {
    let mf = MediaFoundationForTest::start();
    let rig = bare_rig(mf.ready, Packing::Nv12);
    let attributes = reader_attributes(mf.ready, &rig.callback, false).unwrap();
    // SAFETY: a live store.
    assert_eq!(unsafe { attributes.GetCount() }.unwrap(), 1);
    assert!(has_item(&attributes, &MF_SOURCE_READER_ASYNC_CALLBACK));
    let advanced = &MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING;
    assert!(!has_item(&attributes, advanced));
}

#[test]
fn reader_attributes_with_the_processor_add_the_advanced_key() {
    let mf = MediaFoundationForTest::start();
    let rig = bare_rig(mf.ready, Packing::Nv12);
    let attributes = reader_attributes(mf.ready, &rig.callback, true).unwrap();
    // SAFETY: a live store.
    assert_eq!(unsafe { attributes.GetCount() }.unwrap(), 2);
    assert!(has_item(&attributes, &MF_SOURCE_READER_ASYNC_CALLBACK));
    let advanced = &MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING;
    // SAFETY: a live store.
    assert_eq!(unsafe { attributes.GetUINT32(advanced) }.unwrap(), 1);
}

// --- the plan against the reader ------------------------------------------------

/// Two native types: 640x480 and 1920x1080, both NV12 at 30 fps.
fn two_modes() -> [NativeType; 2] {
    [(640, 480), (1920, 1080)].map(|(width, height)| NativeType {
        subtype: Subtype::Nv12,
        size: size(width, height),
        rate: (30, 1),
    })
}

fn mode_of(native: NativeType, ask: FrameSize) -> ScaledMode {
    ScaledMode { native, ask }
}

#[test]
fn plan_native_without_a_scaled_reader_is_native() {
    let types = two_modes();
    assert_eq!(
        checked_plan(Plan::Native(1), &types, None),
        Ok(Checked::Native(1))
    );
}

#[test]
fn plan_native_with_a_scaled_reader_is_format_not_offered() {
    let types = two_modes();
    let mode = mode_of(types[0], size(1280, 960));
    let checked = checked_plan(Plan::Native(1), &types, Some(mode));
    assert_eq!(checked, Err(not_offered()));
}

#[test]
fn plan_scaled_without_a_scaled_reader_needs_scaling() {
    let types = two_modes();
    let plan = Plan::Scaled {
        native: 0,
        ask: size(1280, 960),
    };
    let mode = mode_of(types[0], size(1280, 960));
    assert_eq!(
        checked_plan(plan, &types, None),
        Ok(Checked::NeedsScaling(mode))
    );
}

#[test]
fn plan_scaled_to_the_same_mode_is_scaled() {
    let types = two_modes();
    let plan = Plan::Scaled {
        native: 0,
        ask: size(1280, 960),
    };
    let mode = mode_of(types[0], size(1280, 960));
    assert_eq!(
        checked_plan(plan, &types, Some(mode)),
        Ok(Checked::Scaled(0))
    );
}

#[test]
fn plan_scaled_to_another_mode_with_a_scaled_reader_is_format_not_offered() {
    let types = two_modes();
    let plan = Plan::Scaled {
        native: 1,
        ask: size(1280, 720),
    };
    let mode = mode_of(types[0], size(1280, 720));
    assert_eq!(checked_plan(plan, &types, Some(mode)), Err(not_offered()));
}

#[test]
fn plan_scaled_to_another_ask_is_format_not_offered() {
    let types = two_modes();
    let plan = Plan::Scaled {
        native: 0,
        ask: size(1280, 960),
    };
    let mode = mode_of(types[0], size(1282, 962));
    assert_eq!(checked_plan(plan, &types, Some(mode)), Err(not_offered()));
}

/// The attribute lands in the transform's own attribute store, under the
/// documented key: on the system's Video Processor MFT
/// (`CLSID_VideoProcessorMFT`).
#[test]
fn keep_the_cameras_frames_sets_the_attribute_on_a_real_processor() {
    let _mf = MediaFoundationForTest::start();
    // SAFETY: COM is initialised on this thread (`MediaFoundationForTest`);
    // the class id is static; no outer object.
    let processor: IMFTransform =
        unsafe { CoCreateInstance(&CLSID_VideoProcessorMFT, None, CLSCTX_INPROC_SERVER) }
            .expect("the system's Video Processor MFT");
    assert_eq!(keep_the_cameras_frames(&processor), Ok(()));
    // SAFETY: a live transform; the key is static.
    let set = unsafe {
        processor
            .GetAttributes()
            .and_then(|store| store.GetUINT32(&MF_XVP_DISABLE_FRC))
    };
    assert_eq!(set.ok(), Some(1));
}

// --- the frame path under scaling ------------------------------------------------

/// A sample whose one buffer is an NV12 2D buffer of `width` x `height`
/// (its bytes are whatever Media Foundation gives it).
fn two_d_sample(width: u32, height: u32) -> IMFSample {
    // SAFETY: the caller started Media Foundation.
    let buffer = unsafe { MFCreate2DMediaBuffer(width, height, fourcc(Packing::Nv12), false) };
    sample_of(&[&buffer.unwrap()])
}

#[test]
fn plain_buffer_is_refused_when_the_pitch_must_come_from_the_buffer() {
    let mf = MediaFoundationForTest::start();
    let buffer = whole(Packing::Nv12, WIDTH as usize);
    let read = with_picture(
        mf.ready,
        &sample_of(&[&buffer]),
        layout(Packing::Nv12, None),
        true,
        |_| (),
    );
    assert!(read.is_err());
    assert_unlocked(&buffer);
    let (two_d, _) = two_d_buffer(Packing::Nv12, false);
    let sample = sample_of(&[&two_d]);
    let read = with_picture(mf.ready, &sample, layout(Packing::Nv12, None), true, |p| {
        holds_the_picture(p, Packing::Nv12)
    });
    assert_eq!(read, Ok(true));
}

#[test]
fn plain_buffer_is_read_as_today_otherwise() {
    let mf = MediaFoundationForTest::start();
    let buffer = whole(Packing::Nv12, WIDTH as usize);
    assert!(reads(
        &mf,
        &sample_of(&[&buffer]),
        layout(Packing::Nv12, None)
    ));
}

/// What a scaled session is configured with: `layout`, read as asked.
fn scaled_configured_with(layout: SampleLayout) -> Configured {
    Configured {
        layout,
        scaled: true,
        ..configured()
    }
}

/// A rig configured as a scaled session of `layout`, its reader reporting
/// `current` after a type change.
fn scaled_rig(ready: Ready, layout: SampleLayout, current: Option<SampleLayout>) -> Rig {
    let rig = rig(ready, layout.packing, current);
    rig.shared.set_configured(scaled_configured_with(layout));
    rig
}

fn not_offered() -> StageError {
    StageError::capture(CaptureErrorKind::FormatNotOffered)
}

fn nv12_34x6() -> SampleLayout {
    layout(Packing::Nv12, None)
}

#[test]
fn unreadable_first_sample_under_scaling_loses_the_session() {
    let mf = MediaFoundationForTest::start();
    let mut rig = scaled_rig(mf.ready, nv12_34x6(), None);
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(next(&mut rig).err(), Some(not_offered()));
    assert_eq!(rig.requests.load(SeqCst), 0);
    assert!(rig.session.stopped());
    assert_eq!(
        rig.shared.lost_kind(),
        Some(CaptureErrorKind::FormatNotOffered)
    );
    // The timeout hook keeps reporting it.
    assert_eq!(next(&mut rig).err(), Some(not_offered()));
}

/// A stream tick is not a sample read: an unreadable sample after it is
/// still the session's first.
#[test]
fn first_unreadable_sample_after_a_stream_tick_under_scaling_loses_the_session() {
    let mf = MediaFoundationForTest::start();
    let mut rig = scaled_rig(mf.ready, nv12_34x6(), None);
    let tick = has(MF_SOURCE_READERF_STREAMTICK);
    deliver(&rig, S_OK, tick, Some(&two_d_sample(WIDTH, HEIGHT)));
    deliver(&rig, S_OK, tick, None);
    assert_eq!(rig.requests.load(SeqCst), 2);
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(next(&mut rig).err(), Some(not_offered()));
    assert_eq!(rig.requests.load(SeqCst), 2);
    assert_eq!(
        rig.shared.lost_kind(),
        Some(CaptureErrorKind::FormatNotOffered)
    );
}

#[test]
fn unreadable_later_sample_under_scaling_is_skipped() {
    let mf = MediaFoundationForTest::start();
    let mut rig = scaled_rig(mf.ready, nv12_34x6(), None);
    deliver(&rig, S_OK, 0, Some(&two_d_sample(WIDTH, HEIGHT)));
    assert!(next(&mut rig).is_ok());
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    assert_eq!(rig.shared.skipped.load(SeqCst), 1);
    assert_eq!(rig.requests.load(SeqCst), 2);
    assert_eq!(rig.shared.lost_kind(), None);
}

#[test]
fn unreadable_first_sample_without_scaling_is_skipped_as_today() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    let bytes = picture_bytes(Packing::Nv12, WIDTH as usize);
    let short = sample_of(&[&memory_buffer(&bytes, bytes.len() - 1)]);
    deliver(&rig, S_OK, 0, Some(&short));
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    assert_eq!(rig.shared.skipped.load(SeqCst), 1);
    assert_eq!(rig.requests.load(SeqCst), 1);
    assert_eq!(rig.shared.lost_kind(), None);
}

#[test]
fn first_sample_check_runs_again_after_a_reopen() {
    let mf = MediaFoundationForTest::start();
    let mut rig = scaled_rig(mf.ready, nv12_34x6(), None);
    deliver(&rig, S_OK, 0, Some(&two_d_sample(WIDTH, HEIGHT)));
    assert!(next(&mut rig).is_ok());
    rig.shared.advance(&rig.counts);
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    let (callback, session) = session_callback(&rig.shared);
    rig.shared
        .put_reader(session.number(), Requester::Scripted(Script::default()));
    deliver_to(&callback, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(next(&mut rig).err(), Some(not_offered()));
    assert!(session.stopped());
    assert_eq!(
        rig.shared.lost_kind(),
        Some(CaptureErrorKind::FormatNotOffered)
    );
}

/// The two flags by which the reader says a type changed.
const TYPE_CHANGES: [MF_SOURCE_READER_FLAG; 2] = [
    MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
];

/// Frames the rig's publisher has handed over. Read before `next`: a
/// failure displaces a waiting frame, so the error alone cannot tell a
/// sample published and then lost from one never published.
fn published(rig: &Rig) -> u64 {
    rig.counts.now().0
}

/// After one sample read, a readable sample carrying `flag` ends a scaled
/// session: nothing of it is published, nothing more is requested, and
/// the kind is `FormatNotOffered`. The reader reports the configured
/// layout again, so a change that is re-read and followed would pass
/// the sample on.
fn a_type_change_after_a_sample_ends_the_scaled_session(flag: MF_SOURCE_READER_FLAG) {
    let mf = MediaFoundationForTest::start();
    let mut rig = scaled_rig(mf.ready, nv12_34x6(), Some(nv12_34x6()));
    deliver(&rig, S_OK, 0, Some(&two_d_sample(WIDTH, HEIGHT)));
    assert!(next(&mut rig).is_ok());
    deliver(&rig, S_OK, has(flag), Some(&two_d_sample(WIDTH, HEIGHT)));
    assert_eq!(published(&rig), 1, "{flag:?}");
    assert_eq!(rig.requests.load(SeqCst), 1, "{flag:?}");
    assert_eq!(rig.shared.skipped.load(SeqCst), 0, "{flag:?}");
    assert!(rig.session.stopped(), "{flag:?}");
    assert_eq!(
        rig.shared.lost_kind(),
        Some(CaptureErrorKind::FormatNotOffered),
        "{flag:?}"
    );
    assert_eq!(next(&mut rig).err(), Some(not_offered()), "{flag:?}");
    // A later callback of the stopped session publishes nothing.
    deliver(&rig, S_OK, 0, Some(&two_d_sample(WIDTH, HEIGHT)));
    assert_eq!(published(&rig), 1, "{flag:?}");
}

#[test]
fn a_native_type_change_under_scaling_ends_the_session_and_publishes_nothing_of_it() {
    a_type_change_after_a_sample_ends_the_scaled_session(MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED);
}

#[test]
fn a_current_type_change_under_scaling_ends_the_session_and_publishes_nothing_of_it() {
    a_type_change_after_a_sample_ends_the_scaled_session(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
}

#[test]
fn a_type_change_on_a_scaled_sessions_first_sample_ends_it_with_nothing_published() {
    let mf = MediaFoundationForTest::start();
    for flag in TYPE_CHANGES {
        let rig = scaled_rig(mf.ready, nv12_34x6(), Some(nv12_34x6()));
        let requests_at_open = rig.requests.load(SeqCst);
        deliver(&rig, S_OK, has(flag), Some(&two_d_sample(WIDTH, HEIGHT)));
        assert_eq!(published(&rig), 0, "{flag:?}");
        assert_eq!(rig.requests.load(SeqCst), requests_at_open, "{flag:?}");
        assert_eq!(rig.shared.skipped.load(SeqCst), 0, "{flag:?}");
        assert!(rig.session.stopped(), "{flag:?}");
        assert_eq!(
            rig.shared.lost_kind(),
            Some(CaptureErrorKind::FormatNotOffered),
            "{flag:?}"
        );
    }
}

/// A reader whose current type cannot be read is not asked: the kind is
/// `FormatNotOffered`, not the `Other` of an unreadable type.
#[test]
fn a_type_change_under_scaling_is_lost_before_the_layout_is_read() {
    let mf = MediaFoundationForTest::start();
    for flag in TYPE_CHANGES {
        let rig = scaled_rig(mf.ready, nv12_34x6(), None);
        deliver(&rig, S_OK, has(flag), Some(&two_d_sample(WIDTH, HEIGHT)));
        assert_eq!(published(&rig), 0, "{flag:?}");
        assert!(rig.session.stopped(), "{flag:?}");
        assert_eq!(
            rig.shared.lost_kind(),
            Some(CaptureErrorKind::FormatNotOffered),
            "{flag:?}"
        );
    }
}

/// An error or end of stream that comes with a type change is lost as
/// `Other` before the type change is looked at; nothing is published.
#[test]
fn an_error_with_a_type_change_under_scaling_is_other() {
    let mf = MediaFoundationForTest::start();
    for ending in [MF_SOURCE_READERF_ERROR, MF_SOURCE_READERF_ENDOFSTREAM] {
        for flag in TYPE_CHANGES {
            let rig = scaled_rig(mf.ready, nv12_34x6(), Some(nv12_34x6()));
            let flags = has(ending) | has(flag);
            deliver(&rig, S_OK, flags, Some(&two_d_sample(WIDTH, HEIGHT)));
            assert_eq!(published(&rig), 0, "{ending:?} {flag:?}");
            assert_eq!(
                rig.shared.lost_kind(),
                Some(CaptureErrorKind::Other),
                "{ending:?} {flag:?}"
            );
        }
    }
}

/// The scaled rule follows the configuration of the session being built:
/// once an unscaled configuration is set, a type change is followed.
#[test]
fn a_type_change_after_reconfiguring_unscaled_is_followed() {
    let mf = MediaFoundationForTest::start();
    let mut rig = scaled_rig(mf.ready, nv12_34x6(), Some(nv12_34x6()));
    rig.shared.set_configured(configured());
    let changed = has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    deliver(&rig, S_OK, changed, Some(&nv12_sample()));
    assert!(next(&mut rig).is_ok());
    assert_eq!(rig.shared.lost_kind(), None);
}

/// The flag ends the session whether or not a sample comes with it.
#[test]
fn a_type_change_under_scaling_without_a_sample_ends_the_session() {
    let mf = MediaFoundationForTest::start();
    let tick = has(MF_SOURCE_READERF_STREAMTICK);
    for flag in TYPE_CHANGES {
        let ticked = two_d_sample(WIDTH, HEIGHT);
        for (extra, sample) in [(0, None), (tick, Some(&ticked))] {
            let rig = scaled_rig(mf.ready, nv12_34x6(), Some(nv12_34x6()));
            deliver(&rig, S_OK, has(flag) | extra, sample);
            assert_eq!(rig.requests.load(SeqCst), 0, "{flag:?} {extra}");
            assert_eq!(published(&rig), 0, "{flag:?} {extra}");
            assert_eq!(rig.shared.skipped.load(SeqCst), 0, "{flag:?} {extra}");
            assert!(rig.session.stopped(), "{flag:?} {extra}");
            assert_eq!(
                rig.shared.lost_kind(),
                Some(CaptureErrorKind::FormatNotOffered),
                "{flag:?} {extra}"
            );
        }
    }
}

/// A callback of a session whose reader was taken (a close or a reopen)
/// leaves quietly: no capture error is put in front of an ordinary close.
#[test]
fn a_type_change_under_scaling_with_an_empty_slot_is_closing_not_an_error() {
    let mf = MediaFoundationForTest::start();
    let mut rig = bare_rig(mf.ready, Packing::Nv12);
    rig.shared
        .set_configured(scaled_configured_with(nv12_34x6()));
    let changed = has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    deliver(&rig, S_OK, changed, Some(&two_d_sample(WIDTH, HEIGHT)));
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    assert_eq!(rig.shared.lost_kind(), None);
}

#[test]
fn current_type_change_without_scaling_is_followed_as_today() {
    let mf = MediaFoundationForTest::start();
    let relabelled = SampleLayout {
        range: ColourRange::Full,
        matrix: Some(Matrix::Bt709),
        ..nv12_34x6()
    };
    let rig = rig(mf.ready, Packing::Nv12, Some(relabelled));
    rig.shared.set_layout(SampleLayout {
        matrix: Some(Matrix::Bt601),
        ..nv12_34x6()
    });
    let changed = has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    deliver(&rig, S_OK, changed, Some(&nv12_sample()));
    assert_eq!(rig.shared.last_layout(), Some(relabelled));
}

// --- close after a failed flush, an unplug, listing bounds, drop ----------------

/// After the stream was lost no read is outstanding: a reader that then
/// refuses `Flush` (an unplugged camera) is released, with the guard, so
/// the next open is not `Busy`. (An outstanding read still leaks:
/// `a_close_whose_flush_never_comes_leaks_instead_of_shutting_down`.)
#[test]
fn a_failed_flush_with_no_request_pending_releases_the_guard() {
    let _flag = open_flag();
    let ready = ready();
    let (trace, seen) = traced();
    let rig = bare_rig(ready, Packing::Nv12);
    rig.shared.put_reader(
        0,
        Requester::Scripted(Script {
            on_flush: Box::new(|| Err(Error::from_hresult(E_FAIL))),
            ..Script::default()
        }),
    );
    // A read made and answered: nothing is outstanding.
    assert!(rig.shared.request_next(&rig.session));
    deliver(&rig, S_OK, has(MF_SOURCE_READERF_ERROR), None);
    assert!(!rig.session.pending());
    let guard = OpenGuard::acquire().unwrap();
    let started = start(ready, &trace).unwrap();
    let closed = close(rig_parts(&rig), started, Some(guard), FLUSH_BOUND, &trace);
    assert_eq!(closed, Closed::Released);
    let steps = steps(&seen);
    assert!(!steps.contains(&Step::Leak), "{steps:?}");
    assert_eq!(steps.last(), Some(&Step::ReleaseGuard));
    assert!(OpenGuard::acquire().is_ok());
}

#[test]
fn a_read_is_pending_from_its_request_to_its_callback() {
    let rig = rig(ready(), Packing::Nv12, None);
    assert!(!rig.session.pending());
    assert!(rig.shared.request_next(&rig.session));
    assert!(rig.session.pending());
    deliver(&rig, S_OK, has(MF_SOURCE_READERF_ERROR), None);
    assert!(!rig.session.pending());
}

/// An unplug ends the stream (`lost`) before anyone asks whether the device
/// is still listed: the hook still asks, at most once a second, and says
/// `NotFound` once the owner thread found it gone.
#[test]
fn an_unplugged_device_is_asked_about_and_reported_not_found() {
    let listed = Arc::new(AtomicBool::new(true));
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let lost = Arc::new(Lost::default());
    lost.set(0, CaptureErrorKind::Other);
    let hook = timeout_hook(
        lost,
        Arc::clone(&listed),
        Arc::new(OnceLock::new()),
        Box::new(move || {
            count.fetch_add(1, SeqCst);
        }),
    );
    assert_eq!(hook(), Some(other()));
    assert_eq!(hook(), Some(other()));
    assert_eq!(asked.load(SeqCst), 1);
    listed.store(false, SeqCst);
    assert_eq!(hook(), Some(not_found()));
}

/// The Motion-JPEG read-back also checks the native type the
/// reader runs on: still the one chosen.
#[test]
fn the_native_type_must_hold_after_the_decoding_is_set() {
    let _mf = MediaFoundationForTest::start();
    let native = video_type(MFVideoFormat_MJPG, (640, 480), Some((30, 1)));
    let decoded = video_type(MFVideoFormat_NV12, (640, 480), Some((30, 1)));
    let same = video_type(MFVideoFormat_MJPG, (640, 480), Some((30, 1)));
    assert!(decoding_holds(&native, MFVideoFormat_NV12, &decoded, &same));
    for other_native in [
        video_type(MFVideoFormat_MJPG, (1280, 720), Some((30, 1))),
        video_type(MFVideoFormat_MJPG, (640, 480), Some((15, 1))),
        video_type(MFVideoFormat_YUY2, (640, 480), Some((30, 1))),
    ] {
        assert!(!decoding_holds(
            &native,
            MFVideoFormat_NV12,
            &decoded,
            &other_native
        ));
    }
}

/// A listing whose thread hangs (a driver stuck in `ActivateObject`, here
/// a stalled step) returns `Other` once its bound passes; the thread is
/// left to finish.
#[test]
fn listing_waits_for_its_thread_at_most_its_bound() {
    for formats in [false, true] {
        let (go, stalled) = mpsc::channel::<()>();
        let stalled = Mutex::new(stalled);
        let (trace, _seen) = traced_with(move |step| {
            if step == Step::EnterApartment {
                let _ = stalled.lock().unwrap().recv();
            }
        });
        let ready = ready();
        let (done, listed) = mpsc::channel();
        // On its own thread: an unbounded wait hangs there, and this test
        // fails on its own bounded wait instead.
        std::thread::spawn(move || {
            let bound = Duration::from_millis(50);
            let error = if formats {
                formats_with(Some(ready), &missing(), trace, bound).err()
            } else {
                devices_with(Some(ready), trace, bound).err()
            };
            let _ = done.send(error);
        });
        let error = listed
            .recv_timeout(Duration::from_secs(10))
            .expect("the listing did not return within its bound");
        assert_eq!(error, Some(other()), "formats: {formats}");
        go.send(()).unwrap();
    }
}

/// A panic while an open camera is served (the "still listed" check) is
/// caught, so the owner thread goes on to the close sequence rather than
/// unwinding past it.
#[test]
fn a_panic_while_serving_an_open_camera_is_caught() {
    let (trace, seen) = traced_with(|step| {
        if step == Step::CheckListed {
            panic!("planted in the listed check");
        }
    });
    let rig = bare_rig(ready(), Packing::Nv12);
    let (commands, inbox) = mpsc::sync_channel(1);
    let (answer, _answered) = mpsc::sync_channel(1);
    let (closed, _closed) = mpsc::sync_channel(1);
    let mut job = Job {
        ready: ready(),
        id: String::from(NO_SUCH_DEVICE),
        request: request(),
        shared: Arc::clone(&rig.shared),
        guard: None,
        listed: Arc::new(AtomicBool::new(true)),
        inbox,
        close_asked: Arc::clone(&rig.closed),
        answer,
        closed,
        trace,
        reopen: rig_reopen(&rig),
        seams: Seams::product(),
    };
    commands.send(Command::CheckListed).unwrap();
    let mut parts = Parts::new(Arc::clone(&rig.shared));
    let served = std::panic::catch_unwind(AssertUnwindSafe(|| {
        serve_until_closed(&mut job, &mut parts)
    }));
    assert!(served.is_ok(), "the panic escaped");
    assert_eq!(steps(&seen), [Step::CheckListed]);
}

/// Dropping the camera closes its receivers and stops publishing at once,
/// even when its owner thread never gets to the close sequence.
#[test]
fn a_dropped_camera_publishes_nothing_even_when_its_owner_is_stuck() {
    let mf = MediaFoundationForTest::start();
    let (camera, _inbox, _never, mut receiver) = stuck_camera_and_receiver(mf.ready);
    let shared = Arc::clone(&camera.shared);
    drop(camera);
    let (callback, _session) = session_callback(&shared);
    deliver_to(&callback, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(receiver.next_frame(Duration::ZERO).err(), Some(other()));
}

/// A rig whose reader refuses `Flush` and whose session's one callback is
/// held running (stalled before it reads its sample, with no read
/// outstanding); the sender releases it.
fn rig_with_a_running_callback(
    ready: Ready,
) -> (Rig, mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let rig = bare_rig(ready, Packing::Nv12);
    rig.shared.put_reader(
        0,
        Requester::Scripted(Script {
            on_flush: Box::new(|| Err(Error::from_hresult(E_FAIL))),
            ..Script::default()
        }),
    );
    let (entered, inside) = mpsc::sync_channel::<()>(1);
    let (go, stalled) = mpsc::channel::<()>();
    let stalled = Mutex::new(stalled);
    let planted = rig.shared.stall.set(Box::new(move |at, _| {
        if at == Stall::Counted {
            let _ = entered.try_send(());
            let _ = stalled.lock().unwrap().recv();
        }
    }));
    assert!(planted.is_ok());
    let (shared, session) = (Arc::clone(&rig.shared), Arc::clone(&rig.session));
    let callback = std::thread::spawn(move || {
        deliver_to(&callback_for(&shared, &session), S_OK, 0, None);
    });
    inside
        .recv_timeout(Duration::from_secs(10))
        .expect("the callback did not start");
    assert!(!rig.session.pending());
    assert_eq!(rig.session.running(), 1);
    (rig, go, callback)
}

/// A callback still running when close starts may still touch Media
/// Foundation objects: after a failed `Flush`, with no read outstanding,
/// close waits for it within its bound, and leaks rather than shutting
/// down under it when it does not return in time.
#[test]
fn a_failed_flush_while_a_callback_runs_leaks() {
    let ready = ready();
    let (rig, go, callback) = rig_with_a_running_callback(ready);
    let (trace, seen) = traced();
    let (shared, session) = (Arc::clone(&rig.shared), Arc::clone(&rig.session));
    // On a thread of its own: it ends with COM and Media Foundation
    // started, as a leaking owner thread does.
    let closed = std::thread::spawn(move || {
        let parts = Parts {
            session: Some(session),
            ..Parts::new(shared)
        };
        let started = start(ready, &trace).unwrap();
        close(parts, started, None, Duration::from_millis(50), &trace)
    })
    .join()
    .unwrap();
    assert_eq!(closed, Closed::Leaked);
    let steps = steps(&seen);
    assert_eq!(steps.last(), Some(&Step::Leak), "{steps:?}");
    go.send(()).unwrap();
    callback.join().unwrap();
    assert_eq!(rig.session.running(), 0);
}

/// The same callback, returning once close has begun its wait (an
/// unplug's last callback finishing): close releases everything and the
/// guard step is noted, with no leak.
#[test]
fn a_failed_flush_waits_for_a_finishing_callback_and_releases() {
    let ready = ready();
    let (rig, go, callback) = rig_with_a_running_callback(ready);
    let (waiting, waits) = mpsc::channel();
    let waiting = Mutex::new(waiting);
    let (trace, seen) = traced_with(move |step| {
        if step == Step::Idle {
            let _ = waiting.lock().unwrap().send(());
        }
    });
    let (shared, session) = (Arc::clone(&rig.shared), Arc::clone(&rig.session));
    let closing = std::thread::spawn(move || {
        let parts = Parts {
            session: Some(session),
            ..Parts::new(shared)
        };
        let started = start(ready, &trace).unwrap();
        close(parts, started, None, FLUSH_BOUND, &trace)
    });
    waits
        .recv_timeout(Duration::from_secs(10))
        .expect("close did not wait for the running callback");
    go.send(()).unwrap();
    assert_eq!(closing.join().unwrap(), Closed::Released);
    callback.join().unwrap();
    let steps = steps(&seen);
    assert_eq!(steps.last(), Some(&Step::ReleaseGuard), "{steps:?}");
    assert!(!steps.contains(&Step::Leak), "{steps:?}");
}

/// `serve` itself, opened through a scripted session: a panic while it serves the
/// open camera is caught, and the close sequence still runs to its end and
/// signals `closed`.
#[test]
fn a_panic_while_serving_still_runs_the_close_sequence() {
    let _flag = open_flag();
    let (trace, seen) = traced_with(|step| {
        if step == Step::CheckListed {
            panic!("planted in the listed check");
        }
    });
    let rig = bare_rig(ready(), Packing::Nv12);
    let (seams, _scripts) = scripted_seams(vec![scripted()], &[NO_SUCH_DEVICE], FLUSH_BOUND);
    let (commands, inbox) = mpsc::sync_channel(1);
    let (answer, answered) = mpsc::sync_channel(1);
    let (closed, closed_signal) = mpsc::sync_channel(1);
    let job = Job {
        ready: ready(),
        id: String::from(NO_SUCH_DEVICE),
        request: request(),
        shared: Arc::clone(&rig.shared),
        guard: Some(OpenGuard::acquire().unwrap()),
        listed: Arc::new(AtomicBool::new(true)),
        inbox,
        close_asked: Arc::clone(&rig.closed),
        answer,
        closed,
        trace,
        reopen: rig_reopen(&rig),
        seams,
    };
    let owner = std::thread::spawn(move || serve(job));
    let opened = answered.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(opened.is_ok());
    commands.send(Command::CheckListed).unwrap();
    closed_signal
        .recv_timeout(Duration::from_secs(10))
        .expect("closed was not signalled");
    owner.join().unwrap();
    let steps = steps(&seen);
    let after = steps
        .iter()
        .position(|step| *step == Step::CheckListed)
        .unwrap();
    assert_eq!(
        steps[after + 1..],
        [
            Step::TakePublisher,
            Step::TakeReader,
            Step::Flush,
            Step::ReleaseReader,
            Step::StopMediaFoundation,
            Step::LeaveApartment,
            Step::ReleaseGuard,
        ]
    );
    assert!(OpenGuard::acquire().is_ok());
}

// --- the end (ADR-0032) ---------------------------------------------------------

/// The timeout hook's "ask the owner" of the end's tests: nothing.
fn ask_nothing_of_the_owner(_: mpsc::SyncSender<Command>) -> Box<dyn Fn() + Send + Sync> {
    Box::new(|| {})
}

/// A camera on the real owner thread with one scripted session whose
/// flush does `flush`, no guard (a leaked one would make every later test
/// of the process `Busy`), and the owner's steps sent to the receiver.
fn owned_camera(
    flush: Flush,
    flush_bound: Duration,
) -> (MediaFoundationCamera, mpsc::Receiver<Step>) {
    let (sent, steps) = mpsc::channel();
    let sent = Mutex::new(sent);
    let (trace, _seen) = traced_with(move |step| {
        let _ = sent.lock().unwrap().send(step);
    });
    let mut script = scripted();
    script.flush = flush;
    let (seams, _scripts) = scripted_seams(vec![script], &["A"], flush_bound);
    let owned = OwnerStart {
        trace,
        seams,
        guard: None,
        ask: ask_nothing_of_the_owner,
    };
    let request = CaptureRequest {
        output_size: size(WIDTH, HEIGHT),
        ..request()
    };
    let device = DeviceId(String::from("A"));
    let bound = Duration::from_secs(10);
    let (camera, _receivers) =
        start_owner(ready(), &device, request, bound, owned).expect("the scripted open failed");
    (camera, steps)
}

/// The owner's steps up to and including the first `step`, each waited
/// for at most ten seconds.
fn steps_until(steps: &mpsc::Receiver<Step>, step: Step) -> Vec<Step> {
    let mut seen = Vec::new();
    while seen.last() != Some(&step) {
        let next = steps.recv_timeout(Duration::from_secs(10));
        seen.push(next.expect("the step did not come"));
    }
    seen
}

/// Polls `ending` at `now` while it says `while_it_says`. Not bounded
/// here: a wrong implementation hangs, and nextest's timeout fails it.
fn settled(ending: &mut dyn Ending, now: Instant, while_it_says: EndState) -> EndState {
    loop {
        match ending.state(now) {
            state if state == while_it_says => std::thread::yield_now(),
            state => return state,
        }
    }
}

#[test]
fn an_end_reports_a_release_as_ended() {
    let (camera, inbox, closed_signal) = camera_with_a_stuck_owner(ready());
    // An arbitrary origin; every time passed is it plus a chosen duration.
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    assert!(matches!(inbox.try_recv(), Ok(Command::Close)));
    assert_eq!(ending.state(start), EndState::Ending);
    closed_signal.send(Closed::Released).unwrap();
    assert_eq!(ending.state(start), EndState::Ended(How::ByItself));
    assert_eq!(
        ending.state(start + END_FINAL_BOUND),
        EndState::Ended(How::ByItself)
    );
}

/// The ask does not receive, so a signal sent before `end` is still read.
#[test]
fn an_end_after_the_owner_already_closed_is_still_ended() {
    let (camera, _inbox, closed_signal) = camera_with_a_stuck_owner(ready());
    closed_signal.send(Closed::Released).unwrap();
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    assert_eq!(ending.state(start), EndState::Ended(How::ByItself));
}

#[test]
fn a_leaked_close_is_not_ended_for_good() {
    let (camera, _steps) = owned_camera(Flush::Never, Duration::from_millis(20));
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    // Read at `start`, where time alone never says `NotEnded`: the leak does.
    let state = settled(&mut *ending, start, EndState::Ending);
    assert_eq!(state, EndState::NotEnded);
    for _ in 0..3 {
        assert_eq!(ending.state(start), EndState::NotEnded);
        assert_eq!(ending.state(start + END_FINAL_BOUND), EndState::NotEnded);
    }
}

#[test]
fn a_close_under_way_is_ending_then_not_ended_then_ended() {
    let (go, gate) = mpsc::channel();
    let flush = Flush::Gated(Arc::new(Mutex::new(gate)));
    let (camera, steps) = owned_camera(flush, FLUSH_BOUND);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    let mut seen = steps_until(&steps, Step::Flush);
    assert_eq!(ending.state(start), EndState::Ending);
    let just_before = start + END_FINAL_BOUND - Duration::from_nanos(1);
    assert_eq!(ending.state(just_before), EndState::Ending);
    let late = start + END_FINAL_BOUND;
    assert_eq!(ending.state(late), EndState::NotEnded);
    assert_eq!(ending.state(late), EndState::NotEnded);
    go.send(()).unwrap();
    let state = settled(&mut *ending, late, EndState::NotEnded);
    assert_eq!(state, EndState::Ended(How::ByItself));
    // The owner notes the guard's release before it sends `Released`.
    seen.extend(steps.try_iter());
    assert_eq!(seen.last(), Some(&Step::ReleaseGuard), "{seen:?}");
    assert!(!seen.contains(&Step::Leak), "{seen:?}");
}

/// Pins the camera's behaviour after `end`, not which call stops the
/// publishing (the drop inside `end` would do it too).
#[test]
fn no_frame_is_published_after_end() {
    let mf = MediaFoundationForTest::start();
    let (camera, _inbox, _never, mut receiver) = stuck_camera_and_receiver(mf.ready);
    let shared = Arc::clone(&camera.shared);
    let close_asked = Arc::clone(&camera.owner.close_asked);
    let _ending = Box::new(camera).end(Haste::Ordinary, Instant::now());
    assert!(close_asked.load(SeqCst));
    assert!(!shared.has_publisher());
    let (callback, _session) = session_callback(&shared);
    deliver_to(&callback, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(receiver.next_frame(Duration::ZERO).err(), Some(other()));
}

/// With an owner that never answers, `end` and the drop of its ending
/// return, and the ask reached the owner: nothing waited without bound.
/// (A wait bounded by `DROP_BOUND` would pass here too; the test below
/// pins that the drop after an end does not wait at all.)
#[test]
fn a_dropped_ending_does_not_wait() {
    let (camera, inbox, _never) = camera_with_a_stuck_owner(ready());
    let ending = Box::new(camera).end(Haste::Ordinary, Instant::now());
    drop(ending);
    assert!(matches!(inbox.try_recv(), Ok(Command::Close)));
}

/// An owner whose signal an end has taken does not wait for it: right
/// code returns at once; code that waits for a signal waits for ever
/// here, and nextest's timeout ends it.
#[test]
fn an_owner_without_its_signal_closes_at_once() {
    let (mut camera, _inbox, _never) = camera_with_a_stuck_owner(ready());
    camera.owner.closed = None;
    assert!(camera.owner.close_within(Duration::MAX));
}

#[test]
fn a_camera_dropped_without_end_closes_as_before() {
    let (camera, steps) = owned_camera(Flush::Comes, FLUSH_BOUND);
    drop(camera);
    let seen = steps_until(&steps, Step::ReleaseGuard);
    assert!(seen.contains(&Step::Flush), "{seen:?}");
    assert!(!seen.contains(&Step::Leak), "{seen:?}");
}

// --- scripted sessions: the owner thread's seams in tests ------------------------

/// What a scripted session's `Flush` does.
#[derive(Clone)]
enum Flush {
    /// Accepted, and `OnFlush` follows at once.
    Comes,
    /// Accepted, and `OnFlush` never comes.
    Never,
    /// Refused.
    Refused,
    /// Waits inside `Flush` until the test sends on (or drops) the gate's
    /// sender, then accepted, with `OnFlush` at once: a close under way.
    Gated(Arc<Mutex<mpsc::Receiver<()>>>),
}

/// One session the scripted builder makes, in order: the first for the
/// open, then one per reopen that reaches the build.
struct Scripted {
    flush: Flush,
    /// What the builder returns.
    result: Result<Built, StageError>,
    /// `ReadSample` fails.
    refuse_request: bool,
    /// The reader goes into the slot even when `result` is an error.
    put_on_error: bool,
    /// The builder waits on it (after it handed the callback over).
    stall: Option<mpsc::Receiver<()>>,
    /// The builder panics (after it handed the callback over).
    panic: bool,
    /// `ReadSample` calls made of this session's reader.
    requests: Arc<AtomicUsize>,
    /// The layout the reader reports for its current type after a type
    /// change; `None` reads as a type that cannot be read.
    current: Option<SampleLayout>,
    /// What the listing answers from the end of this build on (a device
    /// gone, or a listing that fails, between two builds of one open).
    then_list: Option<Result<Vec<String>, ()>>,
    /// The builder sets the camera's drop flag at the end of this build.
    close_after: bool,
    /// The builder records an activation object in the parts (one that
    /// activates nothing), so its shut-down is noted.
    activation: bool,
}

fn scripted() -> Scripted {
    Scripted {
        flush: Flush::Comes,
        result: Ok(Built::Ready(configured())),
        refuse_request: false,
        put_on_error: false,
        stall: None,
        panic: false,
        requests: Arc::new(AtomicUsize::new(0)),
        current: None,
        then_list: None,
        close_after: false,
        activation: false,
    }
}

/// An activation object that is never activated: the video renderer's,
/// made on the calling thread, which has Media Foundation started.
fn inert_activation() -> IMFActivate {
    // SAFETY: Media Foundation is started on the owner thread that builds;
    // a null window is allowed until the object is activated, which it
    // never is.
    unsafe { MFCreateVideoRendererActivate(HWND::default()) }.unwrap()
}

/// What the tests see of scripted seams.
struct Scripts {
    /// For each build: the link the builder was handed and the owner's own
    /// callback object for the new session.
    built: mpsc::Receiver<(String, Callback)>,
    /// Builder calls, the open's included.
    builds: Arc<AtomicUsize>,
    /// The links listed now, or a listing that fails.
    listing: Arc<Mutex<Result<Vec<String>, ()>>>,
    /// Set by a test: the next listing signals the first and waits on the
    /// second before it answers.
    pause: Arc<Mutex<Option<ListingPause>>>,
    /// For each build, the mode it was asked to scale (`Fresh::scaled`).
    scaled: Arc<Mutex<Vec<Option<ScaledMode>>>>,
    /// For each listing, whether the reader slot was empty when it began
    /// (true before the first build).
    slot_empty: Arc<Mutex<Vec<bool>>>,
}

type ListingPause = (mpsc::Sender<()>, mpsc::Receiver<()>);

/// A requester for the scripted session `script` of `session`.
fn scripted_reader(script: &Scripted, session: Arc<Session>) -> Requester {
    let (requests, refuse) = (Arc::clone(&script.requests), script.refuse_request);
    let flush = script.flush.clone();
    Requester::Scripted(Script {
        on_request: Box::new(move || {
            requests.fetch_add(1, SeqCst);
            if refuse {
                Err(Error::from_hresult(E_FAIL))
            } else {
                Ok(())
            }
        }),
        on_flush: Box::new(move || match &flush {
            Flush::Comes => {
                session.note_flushed();
                Ok(())
            }
            Flush::Gated(gate) => {
                let _ = gate.lock().unwrap().recv();
                session.note_flushed();
                Ok(())
            }
            Flush::Never => Ok(()),
            Flush::Refused => Err(Error::from_hresult(E_FAIL)),
        }),
        current: script.current,
    })
}

/// Seams whose listing lists `ids` (changed through `Scripts::listing`)
/// and whose builder makes `scripts` in order; an empty queue is `Other`.
fn scripted_seams(scripts: Vec<Scripted>, ids: &[&str], flush_bound: Duration) -> (Seams, Scripts) {
    let ids: Vec<String> = ids.iter().map(|id| String::from(*id)).collect();
    let listing = Arc::new(Mutex::new(Ok(ids)));
    let listed_now = Arc::clone(&listing);
    let pause = Arc::new(Mutex::new(None::<ListingPause>));
    let paused = Arc::clone(&pause);
    let (sent, built) = mpsc::channel();
    let builds = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&builds);
    let mut queue = std::collections::VecDeque::from(scripts);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let asked_now = Arc::clone(&asked);
    let at_listing = Arc::new(Mutex::new(Vec::new()));
    let at_listing_now = Arc::clone(&at_listing);
    let known = Arc::new(OnceLock::<Arc<Shared>>::new());
    let known_now = Arc::clone(&known);
    let listing_after = Arc::clone(&listing);
    let seams = Seams {
        listing: Box::new(move |_: Ready| {
            let empty = known_now
                .get()
                .is_none_or(|shared| shared.reader.lock().unwrap().is_none());
            at_listing_now.lock().unwrap().push(empty);
            let held = paused.lock().unwrap().take();
            if let Some((entered, go)) = held {
                let _ = entered.send(());
                let _ = go.recv();
            }
            match &*listed_now.lock().unwrap() {
                Ok(ids) => Ok(ids
                    .iter()
                    .map(|id| Listed {
                        device: device(id, ""),
                        activation: None,
                    })
                    .collect()),
                Err(()) => Err(other()),
            }
        }),
        build: Box::new(move |parts, fresh| {
            counted.fetch_add(1, SeqCst);
            let _ = known.set(Arc::clone(&parts.shared));
            asked_now.lock().unwrap().push(fresh.scaled);
            let Some(script) = queue.pop_front() else {
                return Err(other());
            };
            let session = Arc::clone(&fresh.callback.session);
            let _ = sent.send((fresh.found.device.id.0.clone(), fresh.callback));
            if let Some(stall) = &script.stall {
                let _ = stall.recv();
            }
            assert!(!script.panic, "planted in the builder");
            // A build that needs scaling leaves nothing in the slot, as
            // the product's does.
            if matches!(script.result, Ok(Built::Ready(_))) || script.put_on_error {
                let reader = scripted_reader(&script, session);
                parts.shared.put_reader(fresh.session, reader);
            }
            if let Some(listing) = script.then_list {
                *listing_after.lock().unwrap() = listing;
            }
            if script.activation {
                parts.activation = Some(inert_activation());
            }
            if script.close_after {
                fresh.closed.store(true, SeqCst);
            }
            script.result
        }),
        flush_bound,
    };
    let scripts = Scripts {
        built,
        builds,
        listing,
        pause,
        scaled: asked,
        slot_empty: at_listing,
    };
    (seams, scripts)
}

mod reopen;
