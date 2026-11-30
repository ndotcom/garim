// SPDX-License-Identifier: GPL-3.0-or-later
//! Frames as borrowed views over caller-owned memory, and owned buffers.
//!
//! After the capture trait every frame is 8-bit BGRA in one plane with a
//! stride (ADR-0017): backends convert the camera's own layout once, and a
//! transport whose driver wants YUV converts on the way out, in `garim-vcam`.
//!
//! Every view is validated once, at construction: the stride covers a row and
//! the plane holds all its rows. After that no accessor can fail for a reason
//! other than an index out of range, and no accessor ever hands out a byte
//! outside the plane.

use std::fmt;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

mod neutral;

pub(crate) use neutral::NeutralFilled;

/// The memory layout of a frame's pixels. One variant, kept as a field so the
/// layout is stated rather than implied and a plan made for another layout
/// can never match.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PixelFormat {
    /// One plane of B, G, R, A bytes per pixel: 8-bit, full-range sRGB, no
    /// colour attachments (ADR-0017). On output every pixel's A byte is 0xFF.
    Bgra8,
}

/// A frame's dimensions in pixels: both nonzero and at most `i32::MAX`, so
/// every pixel position fits a [`crate::PixelPoint`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FrameSize {
    width: u32,
    height: u32,
}

impl FrameSize {
    /// Fails with [`FrameError::ZeroSize`] when either dimension is zero and
    /// with [`FrameError::TooLarge`] when either exceeds `i32::MAX`.
    pub fn new(width: u32, height: u32) -> Result<FrameSize, FrameError> {
        if width == 0 || height == 0 {
            return Err(FrameError::ZeroSize);
        }
        if width > i32::MAX.unsigned_abs() || height > i32::MAX.unsigned_abs() {
            return Err(FrameError::TooLarge);
        }
        Ok(FrameSize { width, height })
    }

    /// Columns.
    pub const fn width(self) -> u32 {
        self.width
    }

    /// Rows.
    pub const fn height(self) -> u32 {
        self.height
    }
}

/// Bit that [`CaptureGeneration::next`] never sets, left free so test values
/// can never collide with real ones.
pub(crate) const GENERATION_TEST_BIT: u64 = 1 << 63;

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Identifies one uninterrupted run of capture with a fixed device, format
/// and size. Frames of different generations are never compared by sequence.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CaptureGeneration(pub(crate) u64);

impl CaptureGeneration {
    /// A generation no earlier call in this process returned. Values come from
    /// one process-wide counter starting at 1; the top bit is never set. The
    /// counter would have to be called 2^63 times to wrap, which at one call
    /// per nanosecond takes about 292 years.
    pub fn next() -> CaptureGeneration {
        // Uniqueness is all that is needed; no other memory is ordered by it.
        let value = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
        CaptureGeneration(value & !GENERATION_TEST_BIT)
    }
}

/// When a frame arrived: time since the operating system's own origin on its
/// sleep-counting clock (`mach_continuous_time` on macOS, `CLOCK_BOOTTIME` on
/// Linux, the performance counter on Windows; ADR-0017). Platform crates read
/// that clock when the frame arrives, not the device's own timestamp;
/// `garim-core` never reads a clock and only subtracts two of these.
///
/// Because the clock counts sleep, a frame from before a sleep never looks
/// fresh after it, which `std::time::Instant` would not guarantee on macOS
/// and Linux.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct CaptureTime(Duration);

impl CaptureTime {
    /// The time `since_origin` after the clock's origin.
    pub const fn from_duration(since_origin: Duration) -> CaptureTime {
        CaptureTime(since_origin)
    }

    /// Time since the clock's origin.
    pub const fn as_duration(self) -> Duration {
        self.0
    }

    /// How long after `earlier` this time is, or `None` when `earlier` is
    /// later than `self`.
    pub fn checked_duration_since(self, earlier: CaptureTime) -> Option<Duration> {
        self.0.checked_sub(earlier.0)
    }
}

/// Which frame something was computed from: its pixel format, size, capture
/// generation, sequence number and capture time. Obtained only from
/// [`Frame::stamp`] (or [`CapturedFrame::stamp`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FrameStamp {
    format: PixelFormat,
    size: FrameSize,
    generation: CaptureGeneration,
    sequence: u64,
    time: CaptureTime,
}

impl FrameStamp {
    /// Pixel format of the stamped frame.
    pub const fn format(self) -> PixelFormat {
        self.format
    }

    /// Size of the stamped frame.
    pub const fn size(self) -> FrameSize {
        self.size
    }

    /// Capture generation of the stamped frame.
    pub const fn generation(self) -> CaptureGeneration {
        self.generation
    }

    /// Sequence number of the stamped frame within its generation.
    pub const fn sequence(self) -> u64 {
        self.sequence
    }

    /// Capture time of the stamped frame.
    pub const fn time(self) -> CaptureTime {
        self.time
    }
}

/// Why a frame, frame view or frame buffer could not be made.
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    /// A width or height of zero.
    #[error("frame width or height is zero")]
    ZeroSize,
    /// A width or height above `i32::MAX`.
    #[error("frame width or height exceeds i32::MAX")]
    TooLarge,
    /// A stride shorter than the bytes of one row.
    #[error("stride is shorter than one row")]
    StrideTooShort,
    /// A plane shorter than its last row's end.
    #[error("plane is too short for its rows")]
    PlaneTooShort,
    /// A length computation that does not fit `usize` (or `isize` for an
    /// allocation).
    #[error("frame layout overflows the address space")]
    Overflow,
    /// The allocator refused the buffer.
    #[error("out of memory for the frame buffer")]
    OutOfMemory,
}

/// Bytes of one row and number of rows of the plane.
pub(crate) fn plane_geometry(
    format: PixelFormat,
    size: FrameSize,
) -> Result<(usize, usize), FrameError> {
    let width = usize::try_from(size.width).map_err(|_| FrameError::Overflow)?;
    let rows = usize::try_from(size.height).map_err(|_| FrameError::Overflow)?;
    let bytes_per_pixel = match format {
        PixelFormat::Bgra8 => 4,
    };
    let row = width
        .checked_mul(bytes_per_pixel)
        .ok_or(FrameError::Overflow)?;
    Ok((row, rows))
}

/// Checks a layout given as (plane length, stride).
fn check_layout(
    format: PixelFormat,
    size: FrameSize,
    (len, stride): (usize, usize),
) -> Result<(), FrameError> {
    let (row, rows) = plane_geometry(format, size)?;
    if stride < row {
        return Err(FrameError::StrideTooShort);
    }
    let end = stride
        .checked_mul(rows.saturating_sub(1))
        .and_then(|start| start.checked_add(row))
        .ok_or(FrameError::Overflow)?;
    if len < end {
        return Err(FrameError::PlaneTooShort);
    }
    Ok(())
}

/// The exact bytes of row `y`, padding excluded.
fn row_range(format: PixelFormat, size: FrameSize, stride: usize, y: u32) -> Option<Range<usize>> {
    let (row, rows) = plane_geometry(format, size).ok()?;
    let y = usize::try_from(y).ok()?;
    if y >= rows {
        return None;
    }
    let start = stride.checked_mul(y)?;
    Some(start..start.checked_add(row)?)
}

/// The addresses `bytes` occupies, for telling two views' memory apart.
pub(crate) fn address_range(bytes: &[u8]) -> Range<usize> {
    let range = bytes.as_ptr_range();
    range.start.addr()..range.end.addr()
}

/// A read-only view of one captured frame in memory the caller owns.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    format: PixelFormat,
    size: FrameSize,
    generation: CaptureGeneration,
    sequence: u64,
    time: CaptureTime,
    plane: (&'a [u8], usize),
}

impl<'a> Frame<'a> {
    /// Wraps a plane given as (bytes, stride), captured at `time`.
    ///
    /// The capture side numbers frames: `sequence` only increases within one
    /// `generation`, and a new generation starts on open, device switch,
    /// format or size change, wake from sleep, and interruption followed by
    /// resume. A plan is matched to a frame by these numbers, so reusing a
    /// generation across such an event would apply a stale plan.
    ///
    /// Fails with [`FrameError::StrideTooShort`], [`FrameError::PlaneTooShort`]
    /// or [`FrameError::Overflow`] when the layout does not hold the frame.
    pub fn new(
        format: PixelFormat,
        size: FrameSize,
        generation: CaptureGeneration,
        sequence: u64,
        time: CaptureTime,
        plane: (&'a [u8], usize),
    ) -> Result<Frame<'a>, FrameError> {
        check_layout(format, size, (plane.0.len(), plane.1))?;
        Ok(Frame {
            format,
            size,
            generation,
            sequence,
            time,
            plane,
        })
    }

    /// Pixel format.
    pub fn format(&self) -> PixelFormat {
        self.format
    }

    /// Dimensions.
    pub fn size(&self) -> FrameSize {
        self.size
    }

    /// Capture generation.
    pub fn generation(&self) -> CaptureGeneration {
        self.generation
    }

    /// Sequence number within the generation.
    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    /// When the frame arrived.
    pub fn time(&self) -> CaptureTime {
        self.time
    }

    /// The stamp that ties results computed from this frame to it.
    pub fn stamp(&self) -> FrameStamp {
        FrameStamp {
            format: self.format,
            size: self.size,
            generation: self.generation,
            sequence: self.sequence,
            time: self.time,
        }
    }

    /// Bytes and stride of the plane.
    pub fn plane(&self) -> (&'a [u8], usize) {
        self.plane
    }

    /// Exactly the bytes of row `y`, stride padding excluded, or `None` past
    /// the last row.
    pub fn row(&self, y: u32) -> Option<&'a [u8]> {
        let (bytes, stride) = self.plane;
        bytes.get(row_range(self.format, self.size, stride, y)?)
    }

    /// The addresses the plane occupies.
    pub(crate) fn byte_range(&self) -> Range<usize> {
        address_range(self.plane.0)
    }
}

impl fmt::Debug for Frame<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("format", &self.format)
            .field("size", &self.size)
            .field("stride", &self.plane.1)
            .field("generation", &self.generation)
            .field("sequence", &self.sequence)
            .field("time", &self.time)
            .finish()
    }
}

/// A writable view of output memory the caller owns.
pub struct FrameMut<'a> {
    format: PixelFormat,
    size: FrameSize,
    plane: (&'a mut [u8], usize),
}

impl<'a> FrameMut<'a> {
    /// Wraps a plane given as (bytes, stride), with the checks and failures
    /// of [`Frame::new`].
    ///
    /// Memory meant for output must be neither readable by a consumer nor
    /// written by anything else until the transport holds the
    /// [`Published`](crate::Published) proof made from it: until then it may
    /// hold anything, including a stale raw frame, and a write from
    /// elsewhere would land after the neutral fill.
    pub fn new(
        format: PixelFormat,
        size: FrameSize,
        plane: (&'a mut [u8], usize),
    ) -> Result<FrameMut<'a>, FrameError> {
        check_layout(format, size, (plane.0.len(), plane.1))?;
        Ok(FrameMut {
            format,
            size,
            plane,
        })
    }

    /// Pixel format.
    pub fn format(&self) -> PixelFormat {
        self.format
    }

    /// Dimensions.
    pub fn size(&self) -> FrameSize {
        self.size
    }

    /// A shorter-lived view of the same memory, so a callee can write it and
    /// the caller keep the view.
    pub fn reborrow(&mut self) -> FrameMut<'_> {
        FrameMut {
            format: self.format,
            size: self.size,
            plane: (&mut *self.plane.0, self.plane.1),
        }
    }

    /// The whole plane, padding included, and its stride.
    pub fn plane_mut(&mut self) -> (&mut [u8], usize) {
        (&mut *self.plane.0, self.plane.1)
    }

    /// Read-only access to the plane, for `NeutralFilled`.
    fn plane(&self) -> (&[u8], usize) {
        (&*self.plane.0, self.plane.1)
    }

    /// The plane as a shared borrow for the rest of `'a`, for `NeutralFilled`.
    fn into_plane(self) -> &'a [u8] {
        self.plane.0
    }

    /// Exactly the bytes of row `y`, padding excluded, or `None` past the
    /// last row.
    pub fn row_mut(&mut self, y: u32) -> Option<&mut [u8]> {
        let (format, size) = (self.format, self.size);
        let (bytes, stride) = self.plane_mut();
        bytes.get_mut(row_range(format, size, stride, y)?)
    }

    /// The addresses the plane occupies.
    pub(crate) fn byte_range(&self) -> Range<usize> {
        address_range(self.plane.0)
    }

    /// Fills every byte of the plane, padding included, with the neutral
    /// fill and returns the proof that it did.
    pub(crate) fn into_neutral(self) -> NeutralFilled<'a> {
        neutral::fill(self)
    }
}

impl fmt::Debug for FrameMut<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FrameMut")
            .field("format", &self.format)
            .field("size", &self.size)
            .field("stride", &self.plane.1)
            .finish()
    }
}

/// An owned, zero-initialised frame allocation, for capture pools, tests,
/// previews and transports that need their own memory. Allocated once; never
/// per frame.
pub struct FrameBuffer {
    format: PixelFormat,
    size: FrameSize,
    bytes: Vec<u8>,
    stride: usize,
}

impl FrameBuffer {
    /// A buffer whose stride equals the row bytes. Fails as
    /// [`FrameBuffer::with_strides`] does.
    pub fn new(format: PixelFormat, size: FrameSize) -> Result<FrameBuffer, FrameError> {
        let (row, _) = plane_geometry(format, size)?;
        FrameBuffer::with_strides(format, size, row)
    }

    /// A buffer with the given stride, holding `stride * rows` bytes. Fails
    /// with [`FrameError::StrideTooShort`] as [`Frame::new`] does, with
    /// [`FrameError::Overflow`] when the total exceeds `isize::MAX`, and with
    /// [`FrameError::OutOfMemory`] when the allocator refuses.
    pub fn with_strides(
        format: PixelFormat,
        size: FrameSize,
        stride: usize,
    ) -> Result<FrameBuffer, FrameError> {
        // `stride * rows` bytes pass the length check whenever the stride
        // covers a row; `check_layout` decides the rest, so a buffer accepts
        // exactly the layouts a frame view does.
        let (_, rows) = plane_geometry(format, size)?;
        let total = stride.checked_mul(rows).ok_or(FrameError::Overflow)?;
        check_layout(format, size, (total, stride))?;
        if isize::try_from(total).is_err() {
            return Err(FrameError::Overflow);
        }
        let mut bytes = Vec::new();
        // No deterministic test reaches this branch: making the allocator
        // refuse a size below isize::MAX depends on the machine.
        bytes
            .try_reserve_exact(total)
            .map_err(|_| FrameError::OutOfMemory)?;
        bytes.resize(total, 0);
        Ok(FrameBuffer {
            format,
            size,
            bytes,
            stride,
        })
    }

    /// Pixel format.
    pub fn format(&self) -> PixelFormat {
        self.format
    }

    /// Dimensions.
    pub fn size(&self) -> FrameSize {
        self.size
    }

    /// A read-only view stamped with `generation`, `sequence` and `time`.
    /// Cannot fail: the layout was checked when the buffer was made.
    pub fn frame(
        &self,
        generation: CaptureGeneration,
        sequence: u64,
        time: CaptureTime,
    ) -> Frame<'_> {
        Frame {
            format: self.format,
            size: self.size,
            generation,
            sequence,
            time,
            plane: (&self.bytes, self.stride),
        }
    }

    /// A writable view of the whole buffer.
    pub fn frame_mut(&mut self) -> FrameMut<'_> {
        FrameMut {
            format: self.format,
            size: self.size,
            plane: (&mut self.bytes, self.stride),
        }
    }
}

impl fmt::Debug for FrameBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FrameBuffer")
            .field("format", &self.format)
            .field("size", &self.size)
            .field("stride", &self.stride)
            .finish()
    }
}

/// A capture pool slot's frame: owned BGRA memory and the stamp of the
/// picture in it. `Send` and `Sync`, so a slot can be shared between the
/// capture, inference and output threads; the pool and the hand-off around
/// it belong to the capture side.
pub struct CapturedFrame {
    buffer: FrameBuffer,
    generation: CaptureGeneration,
    sequence: u64,
    time: CaptureTime,
}

impl CapturedFrame {
    /// Wraps `buffer`, whose current contents are the frame stamped with
    /// `generation`, `sequence` and `time`.
    ///
    /// The stamp must name the buffer's current contents; that is the
    /// caller's responsibility here, and [`CapturedFrame::rewrite`] is the
    /// way to change the slot afterwards.
    pub fn new(
        buffer: FrameBuffer,
        generation: CaptureGeneration,
        sequence: u64,
        time: CaptureTime,
    ) -> CapturedFrame {
        CapturedFrame {
            buffer,
            generation,
            sequence,
            time,
        }
    }

    /// Stamps the slot with the next picture's `generation`, `sequence` and
    /// `time`, then lends its bytes to write that picture into.
    ///
    /// The stamp comes first because new pixels under an old stamp would
    /// give a plan made from them an age of zero and switch the age limit
    /// off; an early stamp over old pixels is harmless, since inference and
    /// output read the same bytes. A slot whose write failed is not handed
    /// on. This follows Chromium's `VideoFramePool::CreateFrame`, which sets
    /// the timestamp on a recycled frame before the caller writes it
    /// (`media/base/video_frame_pool.cc`), rather than libwebrtc, which joins
    /// a timestamp to a pooled buffer afterwards (`VideoFrame::Builder`).
    pub fn rewrite(
        &mut self,
        generation: CaptureGeneration,
        sequence: u64,
        time: CaptureTime,
    ) -> FrameMut<'_> {
        self.generation = generation;
        self.sequence = sequence;
        self.time = time;
        self.buffer.frame_mut()
    }

    /// The frame, with its stamp.
    pub fn frame(&self) -> Frame<'_> {
        self.buffer.frame(self.generation, self.sequence, self.time)
    }

    /// The stamp of the frame.
    pub fn stamp(&self) -> FrameStamp {
        self.frame().stamp()
    }
}

impl fmt::Debug for CapturedFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CapturedFrame")
            .field("buffer", &self.buffer)
            .field("generation", &self.generation)
            .field("sequence", &self.sequence)
            .field("time", &self.time)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn size(width: u32, height: u32) -> FrameSize {
        FrameSize::new(width, height).unwrap()
    }

    fn generation() -> CaptureGeneration {
        CaptureGeneration::next()
    }

    fn at(millis: u64) -> CaptureTime {
        CaptureTime::from_duration(Duration::from_millis(millis))
    }

    fn bgra(width: u32, height: u32, bytes: &[u8], stride: usize) -> Result<Frame<'_>, FrameError> {
        Frame::new(
            PixelFormat::Bgra8,
            size(width, height),
            generation(),
            0,
            at(0),
            (bytes, stride),
        )
    }

    #[test]
    fn frame_rejects_a_stride_shorter_than_the_row() {
        let bytes = [0_u8; 64];
        assert_eq!(
            bgra(4, 2, &bytes, 15).err(),
            Some(FrameError::StrideTooShort)
        );
        let mut owned = [0_u8; 64];
        let mutable = FrameMut::new(PixelFormat::Bgra8, size(4, 2), (&mut owned, 15));
        assert_eq!(mutable.err(), Some(FrameError::StrideTooShort));
    }

    #[test]
    fn frame_rejects_a_plane_too_short_for_its_rows() {
        let bytes = [0_u8; 64];
        // Two rows of 16 bytes at a stride of 20 end at byte 36.
        assert!(bgra(4, 2, &bytes[..36], 20).is_ok());
        assert_eq!(
            bgra(4, 2, &bytes[..35], 20).err(),
            Some(FrameError::PlaneTooShort)
        );
    }

    #[test]
    fn frame_rejects_sizes_whose_plane_length_overflows() {
        let bytes = [0_u8; 64];
        assert_eq!(
            bgra(1, 3, &bytes, usize::MAX).err(),
            Some(FrameError::Overflow)
        );
    }

    #[test]
    fn frame_size_rejects_zero_and_dimensions_beyond_i32_max() {
        let max = i32::MAX.unsigned_abs();
        assert_eq!(FrameSize::new(0, 1), Err(FrameError::ZeroSize));
        assert_eq!(FrameSize::new(1, 0), Err(FrameError::ZeroSize));
        assert_eq!(FrameSize::new(max + 1, 1), Err(FrameError::TooLarge));
        assert_eq!(FrameSize::new(1, max + 1), Err(FrameError::TooLarge));
        assert!(FrameSize::new(max, max).is_ok());
    }

    #[test]
    fn frame_row_excludes_stride_padding() {
        let bytes: Vec<u8> = (0..24).collect();
        let frame = bgra(2, 2, &bytes, 12).unwrap();
        assert_eq!(frame.row(0), Some(&bytes[0..8]));
        assert_eq!(frame.row(1), Some(&bytes[12..20]));
        assert_eq!(frame.row(2), None);
    }

    proptest! {
        #[test]
        fn any_accepted_frame_has_every_row_inside_its_plane(
            width in 1_u32..16, height in 1_u32..16,
            stride_extra in 0_usize..8, len in 0_usize..600,
        ) {
            let bytes = [0_u8; 600];
            let frame_size = size(width, height);
            let (row_bytes, rows) = plane_geometry(PixelFormat::Bgra8, frame_size).unwrap();
            let made = bgra(width, height, &bytes[..len], row_bytes + stride_extra);
            if let Ok(frame) = made {
                let range = frame.plane().0.as_ptr_range();
                for y in 0..rows {
                    let row = frame.row(u32::try_from(y).unwrap()).unwrap();
                    prop_assert_eq!(row.len(), row_bytes);
                    prop_assert!(range.start <= row.as_ptr() && row.as_ptr_range().end <= range.end);
                }
                prop_assert!(frame.row(u32::try_from(rows).unwrap()).is_none());
            }
        }

        #[test]
        fn capture_time_difference_round_trips(a in any::<u64>(), b in any::<u64>()) {
            let (a, b) = (CaptureTime(Duration::from_nanos(a)), CaptureTime(Duration::from_nanos(b)));
            match b.checked_duration_since(a) {
                Some(d) => prop_assert!(a <= b && a.as_duration() + d == b.as_duration()),
                None => prop_assert!(a > b),
            }
        }
    }

    #[test]
    fn capture_generations_never_repeat() {
        let threads: Vec<_> = (0..8)
            .map(|_| {
                std::thread::spawn(|| {
                    (0..1000)
                        .map(|_| CaptureGeneration::next().0)
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut seen = std::collections::HashSet::new();
        for thread in threads {
            for value in thread.join().unwrap() {
                assert_eq!(value >> 63, 0);
                assert!(seen.insert(value), "generation {value} repeated");
            }
        }
        assert_eq!(seen.len(), 8000);
    }

    #[test]
    fn frame_buffer_views_have_the_requested_strides() {
        let mut buffer = FrameBuffer::with_strides(PixelFormat::Bgra8, size(6, 4), 30).unwrap();
        let frame = buffer.frame(generation(), 3, at(7));
        assert_eq!(frame.plane().1, 30);
        assert_eq!((frame.sequence(), frame.time()), (3, at(7)));
        assert_eq!(buffer.frame_mut().plane_mut().1, 30);
        let plain = FrameBuffer::new(PixelFormat::Bgra8, size(6, 4)).unwrap();
        let (bytes, stride) = plain.frame(generation(), 0, at(0)).plane();
        assert_eq!((bytes.len(), stride), (96, 24));
    }

    #[test]
    fn frame_buffer_refuses_a_size_beyond_the_address_space() {
        let max = i32::MAX.unsigned_abs();
        assert_eq!(
            FrameBuffer::new(PixelFormat::Bgra8, size(max, max)).err(),
            Some(FrameError::Overflow)
        );
    }

    #[test]
    fn captured_frame_carries_the_stamp_it_was_last_given() {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, size(2, 2)).unwrap();
        let (first, second) = (generation(), generation());
        let mut slot = CapturedFrame::new(buffer, first, 1, at(10));
        assert_eq!(
            (slot.stamp().generation(), slot.stamp().sequence()),
            (first, 1)
        );
        slot.rewrite(second, 2, at(20)).plane_mut().0.fill(0x42);
        let frame = slot.frame();
        assert_eq!(frame.stamp(), slot.stamp());
        assert_eq!(
            (frame.generation(), frame.sequence(), frame.time()),
            (second, 2, at(20))
        );
        assert!(frame.plane().0.iter().all(|byte| *byte == 0x42));
    }
}
