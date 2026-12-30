// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame path, on AVFoundation's serial capture queue: the sample
//! buffer's pixel buffer is locked read-only, its planes are bounded and
//! described, the matrix attachment read, and the picture published into
//! the pool. Nothing here allocates; no pixel buffer, plane or byte
//! outlives the callback or leaves the queue: only the converted pool slot
//! does (ADR-0013).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::Ordering::{Relaxed, SeqCst};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use garim_core::{CaptureErrorKind, CaptureTime, FrameSize, StageError};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::{
    AVCaptureConnection, AVCaptureOutput, AVCaptureVideoDataOutputSampleBufferDelegate,
};
use objc2_core_foundation::CFString;
use objc2_core_media::CMSampleBuffer;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBaseAddressOfPlane,
    CVPixelBufferGetBytesPerRow, CVPixelBufferGetBytesPerRowOfPlane, CVPixelBufferGetDataSize,
    CVPixelBufferGetHeight, CVPixelBufferGetHeightOfPlane, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetPlaneCount, CVPixelBufferGetWidth, CVPixelBufferGetWidthOfPlane,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVImageBufferYCbCrMatrix_ITU_R_601_4, kCVImageBufferYCbCrMatrix_ITU_R_709_2,
    kCVImageBufferYCbCrMatrixKey, kCVReturnSuccess,
};

use super::choose::{Scaled, layout_for_code};
use super::reopen::{Acted, Find, reopening};
use crate::convert::{ColourRange, Layout, Matrix, Plane, SourcePicture, SourcePlanes};
use crate::handoff::Publisher;
use crate::process::records::ChildState;

fn other() -> StageError {
    StageError::capture(CaptureErrorKind::Other)
}

/// Where a camera opened in a capture child reports its state to the host
/// (ADR-0032): a closure, so that this backend's tests can record it; the
/// child's system ties it to the child side's state sink.
pub(crate) type StateReport = Arc<dyn Fn(ChildState) + Send + Sync>;

/// No interruption is remembered.
const NOT_INTERRUPTED: u64 = u64::MAX;

/// What the capture queue, the notification blocks, the timeout hook, the
/// reopen queue and the camera share. The diagnostic counters are
/// `Relaxed`: each is read for diagnostics only. The session state (mark,
/// serial, interruption, device) decides whether a reopen acts; it is
/// `SeqCst`, off the frame path.
pub(crate) struct Shared {
    /// `None` once the camera has closed; later callbacks publish nothing.
    publisher: Mutex<Option<Publisher>>,
    /// The publisher's count of frames handed over.
    published: Arc<AtomicU64>,
    /// The publisher's count of errors put in the mailboxes.
    failed: Arc<AtomicU64>,
    /// The last reopen whose session began ([`Acted`]); `None` before the
    /// first. Never cleared: a later restart's reset (a failed one's
    /// included) and every error move `failed` past its baseline, so an
    /// older value reads as answered. One lock so a reader never pairs one reopen's counts
    /// with another's time; held only for a copy, never across a system
    /// call, never on the frame path.
    acted: Mutex<Option<Acted>>,
    /// Frames AVFoundation dropped because the queue was busy.
    pub(crate) late: AtomicU64,
    /// Buffers whose pixel-format code has no layout.
    pub(crate) unknown_code: AtomicU64,
    /// Buffers of a known code refused: a plane outside the buffer's data,
    /// a plane count unlike the layout's, or a buffer that would not lock.
    pub(crate) out_of_bounds: AtomicU64,
    /// The last buffer's code, big-endian; 0 before the first.
    pub(crate) last_code: AtomicU32,
    /// The size the system was asked to deliver when the session's mode
    /// needs scaling, packed by [`pack`]; 0 when nothing was asked. Written
    /// by every start before its session runs, read on the capture queue.
    /// `Relaxed` suffices in both directions: a session stop drains the
    /// capture queue before the next start writes it, so no callback of an
    /// earlier run reads a later value; and the write happens before the
    /// output's delegate is set and before `startRunning`, whose hand-over
    /// to the capture queue orders it before any callback of the new
    /// session.
    asked_size: AtomicU64,
    /// The last delivered size warned about for not being `asked_size`,
    /// packed the same way; 0 before the first warning of a session.
    warned_size: AtomicU64,
    /// The last buffer's matrix attachment: 0 none, 1 BT.601, 2 BT.709.
    pub(crate) last_matrix: AtomicU8,
    /// This session's device was reported unplugged (the notification or
    /// the timeout hook's query); cleared when a session begins.
    pub(crate) disconnected: AtomicBool,
    /// The publisher's mark: `published` when the stream last stopped
    /// counting as delivering. Set by every `Publisher::fail` (each error,
    /// a refused picture's included), a receiver's timeout and a session's
    /// begin. Frames published since mean it delivers again; no clock is
    /// read.
    mark: Arc<AtomicU64>,
    /// The session's number, raised when a session begins; a notification block
    /// or a timeout check made for another number does nothing.
    serial: AtomicU64,
    /// `published` when the session was interrupted, or
    /// [`NOT_INTERRUPTED`]. A frame published since ends it.
    interrupted_at: AtomicU64,
    /// The session's device: its unique id and the address of the
    /// instance opened. Its lock also orders the serial's rise against a
    /// late check's write of `disconnected`.
    device: Mutex<(String, usize)>,
    /// When the timeout hook last queried the device, in milliseconds of
    /// [`capture_now`]; 0 before the first.
    pub(crate) last_query: AtomicU64,
    /// How a device is looked up: by the timeout hook (same id only) and
    /// by a reopen. The tests' finds nothing or records.
    pub(crate) find: Find,
    /// `Some` for a camera opened in a capture child: an interruption and
    /// its end are reported through it and the receivers are not failed
    /// (the child's loop would end the child on an error; the host decides
    /// what an interruption means). `None` in the host's own process.
    report: Option<StateReport>,
}

impl Shared {
    pub(crate) fn new(publisher: Publisher, find: Find, report: Option<StateReport>) -> Shared {
        Shared {
            published: publisher.published(),
            failed: publisher.failed(),
            acted: Mutex::new(None),
            mark: publisher.mark(),
            publisher: Mutex::new(Some(publisher)),
            late: AtomicU64::new(0),
            unknown_code: AtomicU64::new(0),
            out_of_bounds: AtomicU64::new(0),
            last_code: AtomicU32::new(0),
            asked_size: AtomicU64::new(0),
            warned_size: AtomicU64::new(0),
            last_matrix: AtomicU8::new(0),
            disconnected: AtomicBool::new(false),
            serial: AtomicU64::new(0),
            interrupted_at: AtomicU64::new(NOT_INTERRUPTED),
            device: Mutex::new((String::new(), 0)),
            last_query: AtomicU64::new(0),
            find,
            report,
        }
    }

    /// Records what the next session asked of the system: the size to
    /// deliver under `scaled`, or nothing. Called by every start before
    /// its session runs, so a start without scaling clears an earlier one.
    /// Also forgets the size last warned about, so each session warns
    /// again about a wrong size: that warning is the log's one clue to a
    /// camera that ignores the request, and a reopen must not hide it.
    pub(crate) fn set_asked_size(&self, scaled: Option<Scaled>) {
        let asked = scaled.map_or(0, |scaled| {
            pack(scaled.deliver.width(), scaled.deliver.height())
        });
        self.asked_size.store(asked, Relaxed);
        self.warned_size.store(0, Relaxed);
    }

    /// The publisher's lock. Every write under it is one statement or a
    /// `Publisher` call that leaves the mailboxes consistent, so a poisoned
    /// lock is safe to recover. Never held across an AVFoundation call.
    pub(crate) fn publisher(&self) -> MutexGuard<'_, Option<Publisher>> {
        self.publisher
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts `error` in every mailbox, unless the camera has closed; the
    /// publisher's `fail` marks the stream as not delivering.
    pub(crate) fn fail(&self, error: StageError) {
        if let Some(publisher) = self.publisher().as_mut() {
            publisher.fail(error);
        }
    }

    /// From here on the stream counts as delivering only once a frame has
    /// been handed over.
    pub(crate) fn mark_not_delivering(&self) {
        self.mark_at(self.published.load(SeqCst));
    }

    /// Moves the mark up to `published`, never back: between a silence
    /// check's load of the count and this write, the capture side can
    /// publish and `fail` (which stores the newer count); a plain store
    /// would then put the mark back, and the ended stream would read as
    /// delivering, so a request made before the next timeout would do
    /// nothing. No test can pause between the load and the write; the
    /// tests hand in a stale count instead.
    pub(crate) fn mark_at(&self, published: u64) {
        self.mark.fetch_max(published, SeqCst);
    }

    /// The reset of an acting reopen: fails every receiver with
    /// `capture(Timeout)` and reads the counts of frames and errors, all
    /// under the publisher's lock, so an error of the old session posted
    /// meanwhile is counted before the baseline, not after it. The counts
    /// are `(published, failed)`.
    pub(crate) fn reset_and_count(&self) -> (u64, u64) {
        let mut publisher = self.publisher();
        if let Some(publisher) = publisher.as_mut() {
            publisher.fail(StageError::capture(CaptureErrorKind::Timeout));
        }
        (self.published.load(SeqCst), self.failed.load(SeqCst))
    }

    /// Records that a reopen acted with the counts `reset_and_count` gave
    /// and that its session began (`start_device` returned) at `began`.
    pub(crate) fn note_acted(&self, (published, failed): (u64, u64), began: CaptureTime) {
        *self.acted_lock() = Some(Acted {
            published,
            failed,
            began,
        });
    }

    /// A reopen acted and the stream has not answered it by `now`, inside
    /// the warm-up ([`reopening`] with nothing requested).
    pub(crate) fn acted_unanswered(&self, now: CaptureTime) -> bool {
        let acted = *self.acted_lock();
        let published = self.published.load(SeqCst);
        let failed = self.failed.load(SeqCst);
        reopening(false, acted, published, failed, now)
    }

    /// Only a copy is made under it, so a poisoned lock holds a whole value.
    fn acted_lock(&self) -> MutexGuard<'_, Option<Acted>> {
        self.acted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A frame was handed over since the last error, timeout or reopen.
    pub(crate) fn delivering(&self) -> bool {
        self.published.load(SeqCst) > self.mark.load(SeqCst)
    }

    /// The session was interrupted and neither its end nor a frame has
    /// been seen since.
    pub(crate) fn interrupted(&self) -> bool {
        let at = self.interrupted_at.load(SeqCst);
        at != NOT_INTERRUPTED && self.published.load(SeqCst) <= at
    }

    pub(crate) fn note_interrupted(&self) {
        self.interrupted_at
            .store(self.published.load(SeqCst), SeqCst);
    }

    pub(crate) fn note_interruption_ended(&self) {
        self.interrupted_at.store(NOT_INTERRUPTED, SeqCst);
    }

    /// The session was interrupted: noted, then reported (a child) or the
    /// receivers failed with `Busy` (the host's process). The session
    /// restarts by itself (`AVCaptureSession.h`); in the host's process the
    /// next frame starts a new generation after the `Busy`, in a child the
    /// host's publisher does.
    pub(crate) fn interruption_began(&self) {
        self.note_interrupted();
        match &self.report {
            Some(report) => report(ChildState::InterruptedBegan),
            None => self.fail(StageError::capture(CaptureErrorKind::Busy)),
        }
    }

    /// The interruption ended: the note cleared, and reported in a child.
    pub(crate) fn interruption_ended(&self) {
        self.note_interruption_ended();
        if let Some(report) = &self.report {
            report(ChildState::InterruptedEnded);
        }
    }

    /// The current session's number.
    pub(crate) fn serial(&self) -> u64 {
        self.serial.load(SeqCst)
    }

    fn device_lock(&self) -> MutexGuard<'_, (String, usize)> {
        self.device.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Begins a new session's state for the device `id` whose instance
    /// is at `opened`, all under the device lock: the serial raised first,
    /// so a silence check made for the old session writes nothing after
    /// (`note_disconnected`); then the device, the mark, the interruption
    /// and the unplugged flag.
    pub(crate) fn begin_session(&self, id: &str, opened: usize) {
        let mut device = self.device_lock();
        self.serial.fetch_add(1, SeqCst);
        id.clone_into(&mut device.0);
        device.1 = opened;
        self.mark_not_delivering();
        self.note_interruption_ended();
        self.disconnected.store(false, SeqCst);
        self.last_query.store(0, Relaxed);
    }

    /// The session's device id and the address of the instance opened.
    pub(crate) fn device(&self) -> (String, usize) {
        self.device_lock().clone()
    }

    /// Sets `disconnected` if `serial` is still the session's; returns
    /// whether it did.
    pub(crate) fn note_disconnected(&self, serial: u64) -> bool {
        let _device = self.device_lock();
        let current = self.serial() == serial;
        if current {
            self.disconnected.store(true, SeqCst);
        }
        current
    }
}

/// Runs `work`, turning a panic into `capture(Other)` for every receiver.
/// The delegate's methods and the notification blocks are called from
/// Objective-C frames, which an unwind must never cross.
pub(crate) fn guarded(shared: &Shared, work: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(work)).is_err() {
        shared.fail(other());
    }
}

#[repr(C)]
struct TimebaseInfo {
    numer: u32,
    denom: u32,
}

// Declared here: `libc` 0.2.191 lacks `mach_continuous_time`. Both are in
// libSystem, which every macOS binary links.
// SAFETY: the signatures are `<mach/mach_time.h>`'s; `mach_continuous_time`
// takes nothing and reads a clock, so it is declared safe.
unsafe extern "C" {
    safe fn mach_continuous_time() -> u64;
    fn mach_timebase_info(info: *mut TimebaseInfo) -> i32;
}

/// Now, on the clock every frame's capture time is read from (ADR-0017):
/// `mach_continuous_time` in nanoseconds, which counts sleep. The same
/// reading the backend stamps frames with, so "now minus a frame's capture
/// time" is that frame's age. Never fails (a failed timebase leaves the
/// ticks unscaled), never allocates, callable from any thread.
pub fn capture_now() -> CaptureTime {
    let ticks = u128::from(mach_continuous_time());
    let mut info = TimebaseInfo { numer: 1, denom: 1 };
    // SAFETY: `info` is a valid, writable local of the layout the function
    // fills; it has no other precondition.
    let status = unsafe { mach_timebase_info(&mut info) };
    let nanos = if status == 0 && info.denom != 0 {
        ticks * u128::from(info.numer) / u128::from(info.denom)
    } else {
        ticks
    };
    CaptureTime::from_duration(Duration::from_nanos(
        u64::try_from(nanos).unwrap_or(u64::MAX),
    ))
}

/// A pixel buffer locked read-only; unlocked when this drops, on every
/// path. Not `Clone`: every [`Plane`] borrows the guard, so no slice can
/// outlive the unlock.
pub(crate) struct LockedPixelBuffer<'b> {
    buffer: &'b CVPixelBuffer,
}

impl<'b> LockedPixelBuffer<'b> {
    /// Locks `buffer` for reading. Fails with `capture(Other)` when
    /// CoreVideo refuses the lock.
    pub(crate) fn read_only(buffer: &'b CVPixelBuffer) -> Result<Self, StageError> {
        // SAFETY: `buffer` is a live pixel buffer borrowed for `'b`; a
        // successful read-only lock is paired with exactly one read-only
        // unlock in `Drop`.
        let status =
            unsafe { CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
        if status == kCVReturnSuccess {
            #[cfg(test)]
            test_seams::LOCKS.with(|locks| locks.set(locks.get() + 1));
            Ok(LockedPixelBuffer { buffer })
        } else {
            Err(other())
        }
    }

    /// Plane `index` (0 for a packed buffer), never longer than the
    /// buffer's data. Fails with `capture(Other)` when the bound fails.
    pub(crate) fn plane(&self, index: usize) -> Result<Plane<'_>, StageError> {
        let extent = extent(self.buffer, index)?;
        // SAFETY: `extent` checked that `base` is non-null and that
        // `[base, base + len)` lies inside the buffer's data
        // (`CVPixelBufferGetDataSize` from its start), which stays mapped
        // and unwritten while the read-only lock this guard holds lasts;
        // the slice borrows the guard, so it cannot outlive the lock.
        let bytes = unsafe { std::slice::from_raw_parts(extent.base, extent.len) };
        Ok(Plane {
            bytes,
            stride: extent.stride,
        })
    }
}

impl Drop for LockedPixelBuffer<'_> {
    fn drop(&mut self) {
        // SAFETY: the buffer was locked read-only by `read_only`, once.
        unsafe { CVPixelBufferUnlockBaseAddress(self.buffer, CVPixelBufferLockFlags::ReadOnly) };
        #[cfg(test)]
        test_seams::LOCKS.with(|locks| locks.set(locks.get() - 1));
    }
}

/// What tests reach into the frame path with. Thread-local, so tests on
/// other threads of `cargo test` do not see each other.
#[cfg(test)]
pub(crate) mod test_seams {
    use std::cell::Cell;

    thread_local! {
        /// Read-only locks taken minus locks released on this thread.
        pub(crate) static LOCKS: Cell<i64> = const { Cell::new(0) };
        /// Makes the next frame callback on this thread panic.
        pub(crate) static PANIC: Cell<bool> = const { Cell::new(false) };
    }
}

/// Where a plane starts, its stride, and how many bytes it may be read.
struct Extent {
    base: *const u8,
    len: usize,
    stride: usize,
}

/// One plane's geometry as the buffer reports it, and the start of the
/// buffer's data.
struct Geometry {
    base: *const u8,
    start: *const u8,
    stride: usize,
    width: usize,
    rows: usize,
}

fn geometry(buffer: &CVPixelBuffer, index: usize) -> Result<Geometry, StageError> {
    let whole = CVPixelBufferGetBaseAddress(buffer)
        .cast::<u8>()
        .cast_const();
    if CVPixelBufferGetPlaneCount(buffer) == 0 {
        if index != 0 {
            return Err(other());
        }
        return Ok(Geometry {
            base: whole,
            start: whole,
            stride: CVPixelBufferGetBytesPerRow(buffer),
            width: CVPixelBufferGetWidth(buffer),
            rows: CVPixelBufferGetHeight(buffer),
        });
    }
    if index >= CVPixelBufferGetPlaneCount(buffer) {
        return Err(other());
    }
    let plane = |i| {
        CVPixelBufferGetBaseAddressOfPlane(buffer, i)
            .cast::<u8>()
            .cast_const()
    };
    let first = plane(0);
    // A planar buffer's base address may be a descriptor before plane 0
    // (`CVPixelBuffer.h`, `CVPlanarPixelBufferInfo_YCbCrBiPlanar`): the
    // earlier of the two can only shorten the region the bound allows.
    let start = if whole.is_null() {
        first
    } else {
        whole.min(first)
    };
    Ok(Geometry {
        base: plane(index),
        start,
        stride: CVPixelBufferGetBytesPerRowOfPlane(buffer, index),
        width: CVPixelBufferGetWidthOfPlane(buffer, index),
        rows: CVPixelBufferGetHeightOfPlane(buffer, index),
    })
}

/// Bytes per sample of plane `index`: luma 1 and U, V pairs 2 for NV12,
/// 2 for packed 4:2:2, 4 for BGRA.
fn sample_bytes(layout: Layout, index: usize) -> usize {
    match (layout, index) {
        (Layout::Nv12, 0) => 1,
        (Layout::Nv12 | Layout::Uyvy | Layout::Yuy2, _) => 2,
        (Layout::Bgra, _) => 4,
    }
}

/// The bound on plane `index`, as Chromium takes it
/// (`video_capture_device_avfoundation_mac.mm`): the buffer's data is
/// `CVPixelBufferGetDataSize` bytes from its start, which must be non-zero,
/// and the plane's `stride * (rows - 1) + row` bytes must lie inside it.
/// The last row's padding may lie outside the memory, so it is not counted.
fn extent(buffer: &CVPixelBuffer, index: usize) -> Result<Extent, StageError> {
    let code = CVPixelBufferGetPixelFormatType(buffer).to_be_bytes();
    let (layout, _) = layout_for_code(code).ok_or_else(other)?;
    let size = CVPixelBufferGetDataSize(buffer);
    let found = geometry(buffer, index)?;
    // `size == 0` would also fail the bound below; it is refused by name
    // because CoreVideo returns 0 for non-contiguous planes, which Chromium
    // refuses explicitly (`CHECK(frameSize)`).
    if size == 0 || found.base.is_null() || found.start.is_null() {
        return Err(other());
    }
    let row = found
        .width
        .checked_mul(sample_bytes(layout, index))
        .ok_or_else(other)?;
    if found.stride < row {
        return Err(other());
    }
    let len = found
        .stride
        .checked_mul(found.rows.checked_sub(1).ok_or_else(other)?)
        .and_then(|before_last| before_last.checked_add(row))
        .ok_or_else(other)?;
    let offset = found
        .base
        .addr()
        .checked_sub(found.start.addr())
        .ok_or_else(other)?;
    let end = offset.checked_add(len).ok_or_else(other)?;
    if end > size {
        return Err(other());
    }
    Ok(Extent {
        base: found.base,
        len,
        stride: found.stride,
    })
}

/// The picture `locked` holds, described for the publisher; its matrix is
/// left `None` for the caller to fill.
fn picture_of<'a>(
    locked: &'a LockedPixelBuffer<'_>,
    layout: Layout,
    range: ColourRange,
) -> Result<SourcePicture<'a>, StageError> {
    let buffer = locked.buffer;
    let to_u32 = |side: usize| u32::try_from(side).map_err(|_| other());
    let size = FrameSize::new(
        to_u32(CVPixelBufferGetWidth(buffer))?,
        to_u32(CVPixelBufferGetHeight(buffer))?,
    )
    .map_err(|_| other())?;
    let planar = layout == Layout::Nv12;
    if CVPixelBufferGetPlaneCount(buffer) != if planar { 2 } else { 0 } {
        return Err(other());
    }
    let planes = match layout {
        Layout::Nv12 => SourcePlanes::Nv12 {
            y: locked.plane(0)?,
            uv: locked.plane(1)?,
        },
        Layout::Uyvy => SourcePlanes::Uyvy(locked.plane(0)?),
        Layout::Yuy2 => SourcePlanes::Yuy2(locked.plane(0)?),
        Layout::Bgra => SourcePlanes::Bgra(locked.plane(0)?),
    };
    Ok(SourcePicture {
        size,
        planes,
        range,
        matrix: None,
    })
}

/// The buffer's `kCVImageBufferYCbCrMatrixKey` attachment as Chromium
/// reads it: BT.709 or BT.601, else `None` (task 1's height rule). A
/// dictionary lookup and a CoreFoundation retain, no Rust allocation.
pub(crate) fn matrix_of(buffer: &CVPixelBuffer) -> Option<Matrix> {
    // SAFETY: the keys are CoreVideo's constant strings, initialised when
    // the framework loads.
    let (key, bt709, bt601) = unsafe {
        (
            kCVImageBufferYCbCrMatrixKey,
            kCVImageBufferYCbCrMatrix_ITU_R_709_2,
            kCVImageBufferYCbCrMatrix_ITU_R_601_4,
        )
    };
    // SAFETY: a null attachment mode is allowed ("May be NULL",
    // `CVBuffer.h`); the result is a +1 object released when it drops.
    let value = unsafe { buffer.attachment(key, ptr::null_mut()) }?;
    let is = |known: &CFString| *value == **known;
    if is(bt709) {
        Some(Matrix::Bt709)
    } else if is(bt601) {
        Some(Matrix::Bt601)
    } else {
        None
    }
}

fn matrix_tag(matrix: Option<Matrix>) -> u8 {
    match matrix {
        None => 0,
        Some(Matrix::Bt601) => 1,
        Some(Matrix::Bt709) => 2,
    }
}

/// Records the buffer's code; a change to a code without a layout is
/// logged once, not once per frame.
fn note_code(shared: &Shared, code: u32) -> Option<(Layout, ColourRange)> {
    let previous = shared.last_code.swap(code, Relaxed);
    let found = layout_for_code(code.to_be_bytes());
    if found.is_none() {
        shared.unknown_code.fetch_add(1, Relaxed);
        if previous != code {
            tracing::warn!(code = ?code.to_be_bytes(), "camera buffer in a pixel format the backend cannot read");
        }
    }
    found
}

/// A size as one `u64`, `width << 32 | height`; never 0 for a frame size.
fn pack(width: u32, height: u32) -> u64 {
    u64::from(width) << 32 | u64::from(height)
}

/// Under scaling, warns once per change of size when a buffer is not at
/// the size asked of the system; sizes only. The refusal of such a buffer
/// is the hand-off's (`Publisher::publish`), not this function's.
fn note_size(shared: &Shared, width: usize, height: usize) {
    let asked = shared.asked_size.load(Relaxed);
    if asked == 0 {
        return;
    }
    let side = |side: usize| u32::try_from(side).unwrap_or(u32::MAX);
    let got = pack(side(width), side(height));
    if got != asked && shared.warned_size.swap(got, Relaxed) != got {
        tracing::warn!(
            width,
            height,
            asked_width = asked >> 32,
            asked_height = asked & u64::from(u32::MAX),
            "camera buffer not at the size asked of the system"
        );
    }
}

/// Publishes the picture in `buffer`, which arrived at `time`, or fails
/// every receiver with `capture(Other)` when its code has no layout or a
/// plane fails the bound. The publisher's lock is taken only for the
/// publish itself.
pub(crate) fn on_pixel_buffer(shared: &Shared, buffer: &CVPixelBuffer, time: CaptureTime) {
    let Some((layout, range)) = note_code(shared, CVPixelBufferGetPixelFormatType(buffer)) else {
        shared.fail(other());
        return;
    };
    note_size(
        shared,
        CVPixelBufferGetWidth(buffer),
        CVPixelBufferGetHeight(buffer),
    );
    let matrix = matrix_of(buffer);
    shared.last_matrix.store(matrix_tag(matrix), Relaxed);
    let locked = LockedPixelBuffer::read_only(buffer);
    let picture = locked
        .as_ref()
        .map_err(|e| *e)
        .and_then(|l| picture_of(l, layout, range));
    match picture {
        Ok(picture) => {
            if let Some(publisher) = shared.publisher().as_mut() {
                publisher.publish(&SourcePicture { matrix, ..picture }, time);
            }
        }
        Err(error) => {
            shared.out_of_bounds.fetch_add(1, Relaxed);
            shared.fail(error);
        }
    }
}

/// The frame callback's body: stamps arrival, then publishes the sample's
/// pixel buffer. A sample without one fails every receiver with
/// `capture(Other)`.
pub(crate) fn on_sample(shared: &Shared, sample: &CMSampleBuffer) {
    #[cfg(test)]
    if test_seams::PANIC.with(|panic| panic.replace(false)) {
        panic!("planted in the frame callback");
    }
    let time = capture_now();
    // SAFETY: `sample` is kept alive by AVFoundation for the callback; the
    // pixel buffer is retained by the binding and released at the end of
    // this function, before the callback returns.
    let Some(buffer) = (unsafe { sample.image_buffer() }) else {
        shared.fail(other());
        return;
    };
    on_pixel_buffer(shared, &buffer, time);
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements; the class adds
    // no `Drop` and no ivar other than a thread-safe `Arc<Shared>`.
    #[unsafe(super(NSObject))]
    #[thread_kind = AllocAnyThread]
    #[name = "GarimCaptureSampleDelegate"]
    #[ivars = Arc<Shared>]
    pub(crate) struct SampleDelegate;

    // SAFETY: `NSObjectProtocol` has no requirements beyond `NSObject`'s.
    unsafe impl NSObjectProtocol for SampleDelegate {}

    // SAFETY: both methods have the signatures of
    // `AVCaptureVideoDataOutput.h`'s protocol: (output, sample buffer,
    // connection) and no return value. The connection, which is never
    // read, is taken as `Option` (the same object encoding), so a nil one
    // is not undefined behaviour.
    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for SampleDelegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(
            &self,
            _output: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _connection: Option<&AVCaptureConnection>,
        ) {
            let shared = self.ivars();
            guarded(shared, || on_sample(shared, sample));
        }

        #[unsafe(method(captureOutput:didDropSampleBuffer:fromConnection:))]
        fn did_drop(
            &self,
            _output: &AVCaptureOutput,
            _sample: &CMSampleBuffer,
            _connection: Option<&AVCaptureConnection>,
        ) {
            self.ivars().late.fetch_add(1, Relaxed);
        }
    }
);

impl SampleDelegate {
    pub(crate) fn new(shared: Arc<Shared>) -> Retained<SampleDelegate> {
        let allocated = SampleDelegate::alloc().set_ivars(shared);
        // SAFETY: the ivars are set before `NSObject`'s designated
        // initialiser runs, which `define_class!` requires.
        unsafe { msg_send![super(allocated), init] }
    }
}

/// Reads the counters for `Diagnostics`.
pub(crate) fn last_code(shared: &Shared) -> Option<[u8; 4]> {
    match shared.last_code.load(Relaxed) {
        0 => None,
        code => Some(code.to_be_bytes()),
    }
}

/// The last buffer's matrix attachment.
pub(crate) fn last_matrix(shared: &Shared) -> Option<Matrix> {
    match shared.last_matrix.load(Relaxed) {
        1 => Some(Matrix::Bt601),
        2 => Some(Matrix::Bt709),
        _ => None,
    }
}

/// Pictures the pool dropped; 0 once closed.
pub(crate) fn pool_drops(shared: &Shared) -> u64 {
    shared
        .publisher()
        .as_ref()
        .map_or(0, Publisher::dropped_frames)
}
