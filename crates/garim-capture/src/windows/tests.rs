// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame path against the real Media Foundation, with no camera:
//! samples, buffers and media types built in memory (`MFCreateSample`,
//! `MFCreateMemoryBuffer`, `MFCreate2DMediaBuffer`, `MFCreateMediaType`),
//! and a scripted requester in the reader slot. No test opens or lists a
//! device.

use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::cell::Cell;
use std::marker::PhantomData;
use std::num::NonZeroU8;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use ::windows::Win32::Foundation::{E_FAIL, S_OK};
use ::windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer2, IMFMediaBuffer, IMFMediaType, IMFSample, IMFSourceReaderCallback,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_YUV_MATRIX, MF_SOURCE_READER_FLAG,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READERF_ERROR, MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED,
    MF_SOURCE_READERF_STREAMTICK, MF_VERSION, MF2DBuffer_LockFlags_Write, MFCreate2DMediaBuffer,
    MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video, MFSTARTUP_LITE,
    MFShutdown, MFStartup, MFVideoFormat_MJPG, MFVideoFormat_NV12, MFVideoFormat_YUY2,
};
use ::windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use ::windows::core::{Error, GUID, HRESULT, Interface};
use garim_core::test_support::{FakeCover, fake_plan, fixed_generation};
use garim_core::{
    CaptureErrorKind, CaptureTime, CoverRegion, FrameBuffer, FrameSize, OutputLoan, PixelFormat,
    PixelRect, PolicyConfig, PolicyOutput, StageError, TrackId,
};
use proptest::prelude::*;

use super::available::{self, Ready};
use super::callback::{Callback, Requester, Script, Shared, test_seams, timeout_hook};
use super::clock::{capture_now, nanos};
use super::sample::{test_seams as sample_seams, with_picture};
use super::types::{Packing, SampleLayout, matrix_of, range_of, sample_layout};
use crate::convert::{ColourRange, Matrix, SourcePicture, SourcePlanes};
use crate::handoff::{FrameReceiver, PooledFrame, hand_off, output_for};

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
    with_picture(mf.ready, sample, layout, |picture| {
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
        let read = with_picture(mf.ready, &sample, layout(packing, None), |_| ());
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
            let read = with_picture(mf.ready, &sample, layout(packing, Some(stride)), |_| ());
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
            with_picture(mf.ready, &sample, layout, |_| ()).is_err(),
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
    let read = with_picture(mf.ready, &sample, layout(Packing::Nv12, None), |_| ());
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
    let read = with_picture(mf.ready, &sample, layout(Packing::Yuy2, None), |_| ());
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
    assert!(with_picture(mf.ready, &sample, taller, |_| ()).is_err());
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
        let carried = with_picture(mf.ready, &sample, stated, |p| (p.range, p.matrix));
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

/// A `Shared` publishing `WIDTH` x `HEIGHT` pictures of `packing` to one
/// receiver, its timeout hook on `lost`, and an empty reader slot.
struct Rig {
    shared: Arc<Shared>,
    /// The COM object Media Foundation would call, over `shared`.
    callback: IMFSourceReaderCallback,
    receiver: FrameReceiver,
    requests: Arc<AtomicUsize>,
}

fn bare_rig(ready: Ready, packing: Packing) -> Rig {
    let lost = Arc::new(AtomicBool::new(false));
    let (publisher, mut receivers) = hand_off(
        size(WIDTH, HEIGHT),
        NonZeroU8::new(1).unwrap(),
        Some(timeout_hook(Arc::clone(&lost))),
    )
    .unwrap();
    let shared = Arc::new(Shared::new(ready, publisher, layout(packing, None), lost));
    Rig {
        callback: callback_for(&shared),
        shared,
        receiver: receivers.pop().unwrap(),
        requests: Arc::new(AtomicUsize::new(0)),
    }
}

/// A rig whose reader slot holds a requester that counts requests and
/// reports `current` as the reader's current type.
fn rig(ready: Ready, packing: Packing, current: Option<SampleLayout>) -> Rig {
    let rig = bare_rig(ready, packing);
    let requests = Arc::clone(&rig.requests);
    rig.shared.put_reader(Requester::Scripted(Script {
        on_request: Box::new(move || {
            requests.fetch_add(1, SeqCst);
            Ok(())
        }),
        current,
    }));
    rig
}

fn has(flag: MF_SOURCE_READER_FLAG) -> u32 {
    flag.0.cast_unsigned()
}

fn callback_for(shared: &Arc<Shared>) -> IMFSourceReaderCallback {
    Callback(Arc::clone(shared)).into()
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
    rig.shared.closing.store(true, SeqCst);
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    assert_eq!(rig.requests.load(SeqCst), 0);
}

#[test]
fn a_failed_request_ends_the_stream() {
    let mf = MediaFoundationForTest::start();
    let mut rig = bare_rig(mf.ready, Packing::Nv12);
    rig.shared.put_reader(Requester::Scripted(Script {
        on_request: Box::new(|| Err(Error::from_hresult(E_FAIL))),
        current: None,
    }));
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
/// stream (`closing`, `lost`, `Other` for the receivers) and the call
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
    assert!(rig.shared.closing.load(SeqCst));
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
    assert!(!fresh.shared.closing.load(SeqCst));
    assert_eq!(fresh.shared.re_entered.load(SeqCst), 0);
    assert_eq!(fresh.requests.load(SeqCst), 1);
}

/// `take_reader` sets `closing` itself: a reader put back in the slot
/// afterwards is still never asked, and nothing is published.
#[test]
fn a_callback_after_the_reader_was_taken_neither_publishes_nor_requests() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    let taken = rig.shared.take_reader();
    assert!(taken.is_some());
    if let Some(requester) = taken {
        rig.shared.put_reader(requester);
    }
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    assert_eq!(rig.requests.load(SeqCst), 0);
}

#[test]
fn a_late_callback_after_the_publisher_was_taken_publishes_nothing() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    drop(rig.shared.take_publisher());
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    // Closed: every wait now returns `Other` at once.
    assert_eq!(next(&mut rig).err(), Some(other()));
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
    rig.shared.put_reader(Requester::Scripted(Script {
        on_request: Box::new(move || {
            requests.fetch_add(1, SeqCst);
            // Close takes the reader under this lock, so it cannot take
            // it while the request runs.
            let shared = weak.upgrade().unwrap();
            held.store(shared.reader.try_lock().is_err(), SeqCst);
            Ok(())
        }),
        current: None,
    }));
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

#[test]
fn a_re_entered_callback_does_not_take_the_lock() {
    let ready = available::ready().expect("Media Foundation is missing");
    let mut rig = bare_rig(ready, Packing::Nv12);
    let requests = Arc::clone(&rig.requests);
    let weak = Arc::downgrade(&rig.shared);
    rig.shared.put_reader(Requester::Scripted(Script {
        on_request: Box::new(move || {
            requests.fetch_add(1, SeqCst);
            // Media Foundation calling back on the requesting thread.
            if let Some(shared) = weak.upgrade() {
                deliver_to(&callback_for(&shared), S_OK, 0, None);
            }
            Ok(())
        }),
        current: None,
    }));
    let (done, finished) = mpsc::channel();
    let shared = Arc::clone(&rig.shared);
    // On its own thread: a wrong implementation deadlocks there, and this
    // test fails on the bounded wait instead of hanging.
    std::thread::spawn(move || {
        deliver_to(&callback_for(&shared), S_OK, 0, None);
        let _ = done.send(());
    });
    finished
        .recv_timeout(Duration::from_secs(10))
        .expect("the re-entered callback blocked");
    assert_eq!(rig.shared.re_entered.load(SeqCst), 1);
    assert!(rig.shared.closing.load(SeqCst));
    assert_eq!(rig.requests.load(SeqCst), 1);
    // The stream ends through the timeout hook as a lost device.
    assert_eq!(next(&mut rig).err(), Some(other()));
    drop(rig.shared.take_reader());
}

#[test]
fn on_flush_marks_the_reader_flushed() {
    let ready = available::ready().expect("Media Foundation is missing");
    let rig = bare_rig(ready, Packing::Nv12);
    assert!(!rig.shared.flushed());
    // SAFETY: a live interface.
    unsafe { rig.callback.OnFlush(0) }.unwrap();
    assert!(rig.shared.flushed());
}

/// Around `OnReadSample` called through the interface, as Media
/// Foundation calls it (design section 11).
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
