// SPDX-License-Identifier: GPL-3.0-or-later
//! Frames as borrowed views over caller-owned memory, and an owned buffer.
//!
//! Every view is validated once, at construction: the plane count matches the
//! format, strides cover a row, and each plane holds all its rows. After that
//! no accessor can fail for a reason other than an index out of range, and no
//! accessor ever hands out a byte outside a plane.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

/// The memory layout of a frame's pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PixelFormat {
    /// 8-bit Y plane, then a half-height plane of interleaved U,V pairs, one
    /// pair per 2x2 block. Width and height must be even.
    Nv12,
    /// One plane of Y0 U Y1 V groups, two pixels per group. Width must be even.
    Yuyv422,
    /// One plane of B, G, R, A bytes per pixel.
    Bgra8,
}

impl PixelFormat {
    /// Number of planes a frame of this format has: 2 for NV12, else 1.
    pub const fn plane_count(self) -> usize {
        match self {
            PixelFormat::Nv12 => 2,
            PixelFormat::Yuyv422 | PixelFormat::Bgra8 => 1,
        }
    }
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

/// Which frame something was computed from: its pixel format, size, capture
/// generation and sequence number. Obtained only from [`Frame::stamp`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FrameStamp {
    format: PixelFormat,
    size: FrameSize,
    generation: CaptureGeneration,
    sequence: u64,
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
    /// A size the pixel format cannot subsample (odd width for NV12 or YUYV,
    /// odd height for NV12).
    #[error("frame size is odd where the pixel format subsamples")]
    OddSizeForFormat,
    /// A second plane given for a one-plane format, or missing for NV12.
    #[error("wrong number of planes for the pixel format")]
    WrongPlaneCount,
    /// A stride shorter than the bytes of one row.
    #[error("stride of plane {plane} is shorter than one row")]
    StrideTooShort {
        /// Plane index.
        plane: usize,
    },
    /// A plane shorter than its last row's end.
    #[error("plane {plane} is too short for its rows")]
    PlaneTooShort {
        /// Plane index.
        plane: usize,
    },
    /// A length computation that does not fit `usize` (or `isize` for an
    /// allocation).
    #[error("frame layout overflows the address space")]
    Overflow,
    /// The allocator refused the buffer.
    #[error("out of memory for the frame buffer")]
    OutOfMemory,
}

/// Bytes of one row and number of rows of `plane`, for a size already checked
/// by [`check_size`].
pub(crate) fn plane_geometry(
    format: PixelFormat,
    size: FrameSize,
    plane: usize,
) -> Result<(usize, usize), FrameError> {
    let width = usize::try_from(size.width).map_err(|_| FrameError::Overflow)?;
    let height = usize::try_from(size.height).map_err(|_| FrameError::Overflow)?;
    let bytes_per_pixel = match format {
        PixelFormat::Nv12 => 1,
        PixelFormat::Yuyv422 => 2,
        PixelFormat::Bgra8 => 4,
    };
    let row = width
        .checked_mul(bytes_per_pixel)
        .ok_or(FrameError::Overflow)?;
    let rows = if plane == 1 { height / 2 } else { height };
    Ok((row, rows))
}

fn check_size(format: PixelFormat, size: FrameSize) -> Result<(), FrameError> {
    let odd = match format {
        PixelFormat::Nv12 => !size.width.is_multiple_of(2) || !size.height.is_multiple_of(2),
        PixelFormat::Yuyv422 => !size.width.is_multiple_of(2),
        PixelFormat::Bgra8 => false,
    };
    if odd {
        Err(FrameError::OddSizeForFormat)
    } else {
        Ok(())
    }
}

fn check_plane(
    format: PixelFormat,
    size: FrameSize,
    plane: usize,
    (len, stride): (usize, usize),
) -> Result<(), FrameError> {
    let (row, rows) = plane_geometry(format, size, plane)?;
    if stride < row {
        return Err(FrameError::StrideTooShort { plane });
    }
    let end = stride
        .checked_mul(rows.saturating_sub(1))
        .and_then(|start| start.checked_add(row))
        .ok_or(FrameError::Overflow)?;
    if len < end {
        return Err(FrameError::PlaneTooShort { plane });
    }
    Ok(())
}

/// Checks a layout given as (plane length, stride) pairs.
fn check_layout(
    format: PixelFormat,
    size: FrameSize,
    first: (usize, usize),
    second: Option<(usize, usize)>,
) -> Result<(), FrameError> {
    if second.is_some() != (format.plane_count() == 2) {
        return Err(FrameError::WrongPlaneCount);
    }
    check_size(format, size)?;
    check_plane(format, size, 0, first)?;
    if let Some(second) = second {
        check_plane(format, size, 1, second)?;
    }
    Ok(())
}

/// The exact bytes of row `y` of a plane, padding excluded.
fn row_range(
    format: PixelFormat,
    size: FrameSize,
    plane: usize,
    stride: usize,
    y: u32,
) -> Option<std::ops::Range<usize>> {
    let (row, rows) = plane_geometry(format, size, plane).ok()?;
    let y = usize::try_from(y).ok()?;
    if y >= rows {
        return None;
    }
    let start = stride.checked_mul(y)?;
    Some(start..start.checked_add(row)?)
}

/// A read-only view of one captured frame in memory the caller owns.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    format: PixelFormat,
    size: FrameSize,
    generation: CaptureGeneration,
    sequence: u64,
    first: (&'a [u8], usize),
    second: Option<(&'a [u8], usize)>,
}

impl<'a> Frame<'a> {
    /// Wraps planes given as (bytes, stride). `second` is `Some` exactly for
    /// a two-plane format.
    ///
    /// The capture side numbers frames: `sequence` only increases within one
    /// `generation`, and a new generation starts on open, device switch,
    /// format or size change, wake from sleep, and interruption followed by
    /// resume. A plan is matched to a frame by these numbers, so reusing a
    /// generation across such an event would apply a stale plan.
    ///
    /// Fails with [`FrameError::WrongPlaneCount`], [`FrameError::OddSizeForFormat`],
    /// [`FrameError::StrideTooShort`], [`FrameError::PlaneTooShort`] or
    /// [`FrameError::Overflow`] when the layout does not hold the frame.
    pub fn new(
        format: PixelFormat,
        size: FrameSize,
        generation: CaptureGeneration,
        sequence: u64,
        first: (&'a [u8], usize),
        second: Option<(&'a [u8], usize)>,
    ) -> Result<Frame<'a>, FrameError> {
        let lens = |(bytes, stride): (&[u8], usize)| (bytes.len(), stride);
        check_layout(format, size, lens(first), second.map(lens))?;
        Ok(Frame {
            format,
            size,
            generation,
            sequence,
            first,
            second,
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

    /// The stamp that ties results computed from this frame to it.
    pub fn stamp(&self) -> FrameStamp {
        FrameStamp {
            format: self.format,
            size: self.size,
            generation: self.generation,
            sequence: self.sequence,
        }
    }

    /// Bytes and stride of plane `index`, or `None` past the last plane.
    pub fn plane(&self, index: usize) -> Option<(&'a [u8], usize)> {
        match index {
            0 => Some(self.first),
            1 => self.second,
            _ => None,
        }
    }

    /// Exactly the bytes of row `y` of `plane`, stride padding excluded, or
    /// `None` when either is out of range.
    pub fn row(&self, plane: usize, y: u32) -> Option<&'a [u8]> {
        let (bytes, stride) = self.plane(plane)?;
        bytes.get(row_range(self.format, self.size, plane, stride, y)?)
    }
}

impl fmt::Debug for Frame<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("format", &self.format)
            .field("size", &self.size)
            .field("strides", &(self.first.1, self.second.map(|(_, s)| s)))
            .field("generation", &self.generation)
            .field("sequence", &self.sequence)
            .finish()
    }
}

/// Neutral fill: mid-grey, opaque. Provisional until the shared types are
/// frozen (https://github.com/ndotcom/garim/issues/11); until then tests pin
/// these exact bytes.
const NEUTRAL_YUV: u8 = 0x80;
/// Neutral fill for BGRA: B, G, R mid-grey and A opaque. Provisional, as
/// [`NEUTRAL_YUV`] is (https://github.com/ndotcom/garim/issues/11).
const NEUTRAL_BGRA: [u8; 4] = [0x80, 0x80, 0x80, 0xFF];

/// A writable view of output memory the caller owns.
pub struct FrameMut<'a> {
    format: PixelFormat,
    size: FrameSize,
    first: (&'a mut [u8], usize),
    second: Option<(&'a mut [u8], usize)>,
}

impl<'a> FrameMut<'a> {
    /// Wraps planes given as (bytes, stride), with the checks and failures
    /// of [`Frame::new`].
    ///
    /// The memory must not be readable by any consumer until the transport
    /// publishes the `OutputFrame` made from it: until then it may hold
    /// anything, including a stale raw frame.
    pub fn new(
        format: PixelFormat,
        size: FrameSize,
        first: (&'a mut [u8], usize),
        second: Option<(&'a mut [u8], usize)>,
    ) -> Result<FrameMut<'a>, FrameError> {
        let second_layout = second
            .as_ref()
            .map(|(bytes, stride)| (bytes.len(), *stride));
        check_layout(format, size, (first.0.len(), first.1), second_layout)?;
        Ok(FrameMut {
            format,
            size,
            first,
            second,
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
            first: (&mut *self.first.0, self.first.1),
            second: self
                .second
                .as_mut()
                .map(|(bytes, stride)| (&mut **bytes, *stride)),
        }
    }

    /// The whole of plane `index`, padding included, and its stride, or
    /// `None` past the last plane.
    pub fn plane_mut(&mut self, index: usize) -> Option<(&mut [u8], usize)> {
        match index {
            0 => Some((&mut *self.first.0, self.first.1)),
            1 => self
                .second
                .as_mut()
                .map(|(bytes, stride)| (&mut **bytes, *stride)),
            _ => None,
        }
    }

    /// Read-only access to plane `index`, for [`NeutralFilled`].
    fn plane(&self, index: usize) -> Option<(&[u8], usize)> {
        match index {
            0 => Some((&*self.first.0, self.first.1)),
            1 => self
                .second
                .as_ref()
                .map(|(bytes, stride)| (&**bytes, *stride)),
            _ => None,
        }
    }

    /// Exactly the bytes of row `y` of `plane`, padding excluded, or `None`
    /// when either is out of range.
    pub fn row_mut(&mut self, plane: usize, y: u32) -> Option<&mut [u8]> {
        let (format, size) = (self.format, self.size);
        let (bytes, stride) = self.plane_mut(plane)?;
        bytes.get_mut(row_range(format, size, plane, stride, y)?)
    }

    /// Fills every byte of every plane, padding included, with the neutral
    /// fill and returns the proof that it did.
    pub(crate) fn into_neutral(mut self) -> NeutralFilled<'a> {
        self.fill_neutral();
        NeutralFilled(self)
    }

    /// Writes the neutral fill over every byte of every plane, padding
    /// included, so nothing that was in the memory before survives.
    fn fill_neutral(&mut self) {
        match self.format {
            PixelFormat::Nv12 | PixelFormat::Yuyv422 => {
                self.first.0.fill(NEUTRAL_YUV);
                if let Some((bytes, _)) = self.second.as_mut() {
                    bytes.fill(NEUTRAL_YUV);
                }
            }
            PixelFormat::Bgra8 => {
                // The pattern restarts at each row start, padding and any
                // bytes past the last row included. The stride is at least
                // one row (validated), so `max(1)` never changes it.
                let stride = self.first.1.max(1);
                for row in self.first.0.chunks_mut(stride) {
                    for (byte, value) in row.iter_mut().zip(NEUTRAL_BGRA.iter().cycle()) {
                        *byte = *value;
                    }
                }
            }
        }
    }
}

impl fmt::Debug for FrameMut<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FrameMut")
            .field("format", &self.format)
            .field("size", &self.size)
            .field(
                "strides",
                &(self.first.1, self.second.as_ref().map(|(_, s)| *s)),
            )
            .finish()
    }
}

/// A view whose every byte, padding included, held the neutral fill when it
/// was made. The field is private to this module and the only constructor is
/// [`FrameMut::into_neutral`], so holding one proves the fill happened. A
/// cover may write over it afterwards, through [`NeutralFilled::cover_view`];
/// the inner view itself can never be swapped for another.
pub(crate) struct NeutralFilled<'a>(FrameMut<'a>);

impl NeutralFilled<'_> {
    /// Fills every byte again, after a cover wrote part of it and failed.
    pub(crate) fn refill(&mut self) {
        self.0.fill_neutral();
    }

    /// The view a cover writes into.
    pub(crate) fn cover_view(&mut self) -> FrameMut<'_> {
        self.0.reborrow()
    }

    /// Pixel format.
    pub(crate) fn format(&self) -> PixelFormat {
        self.0.format
    }

    /// Dimensions.
    pub(crate) fn size(&self) -> FrameSize {
        self.0.size
    }

    /// Bytes and stride of plane `index`, or `None` past the last plane.
    pub(crate) fn plane(&self, index: usize) -> Option<(&[u8], usize)> {
        self.0.plane(index)
    }
}

/// An owned, zero-initialised frame allocation, for tests, previews and
/// transports that need their own memory. Allocated once; never per frame.
pub struct FrameBuffer {
    format: PixelFormat,
    size: FrameSize,
    bytes: Vec<u8>,
    /// Length of the first plane; the second plane, if any, follows it.
    split: usize,
    strides: (usize, Option<usize>),
}

impl FrameBuffer {
    /// A buffer whose strides equal the row bytes. Fails as
    /// [`FrameBuffer::with_strides`] does.
    pub fn new(format: PixelFormat, size: FrameSize) -> Result<FrameBuffer, FrameError> {
        check_size(format, size)?;
        let first = plane_geometry(format, size, 0)?.0;
        let second = match format.plane_count() {
            2 => Some(plane_geometry(format, size, 1)?.0),
            _ => None,
        };
        FrameBuffer::with_strides(format, size, first, second)
    }

    /// A buffer with the given strides; each plane holds `stride * rows`
    /// bytes. Fails with [`FrameError::WrongPlaneCount`],
    /// [`FrameError::OddSizeForFormat`] or [`FrameError::StrideTooShort`] as
    /// [`Frame::new`] does, with [`FrameError::Overflow`] when the total
    /// exceeds `isize::MAX`, and with [`FrameError::OutOfMemory`] when the
    /// allocator refuses.
    pub fn with_strides(
        format: PixelFormat,
        size: FrameSize,
        first: usize,
        second: Option<usize>,
    ) -> Result<FrameBuffer, FrameError> {
        // Each plane holds `stride * rows` bytes, which passes the length
        // check whenever the stride covers a row; `check_layout` decides the
        // rest, so a buffer accepts exactly the layouts a frame view does.
        let plane_len = |plane, stride: usize| -> Result<usize, FrameError> {
            let (_, rows) = plane_geometry(format, size, plane)?;
            stride.checked_mul(rows).ok_or(FrameError::Overflow)
        };
        let split = plane_len(0, first)?;
        let second_layout = second
            .map(|stride| Ok::<_, FrameError>((plane_len(1, stride)?, stride)))
            .transpose()?;
        check_layout(format, size, (split, first), second_layout)?;
        let second_len = second_layout.map_or(0, |(len, _)| len);
        let total = split.checked_add(second_len).ok_or(FrameError::Overflow)?;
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
            split,
            strides: (first, second),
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

    /// A read-only view stamped with `generation` and `sequence`. Cannot
    /// fail: the layout was checked when the buffer was made.
    pub fn frame(&self, generation: CaptureGeneration, sequence: u64) -> Frame<'_> {
        let (first, rest) = self.bytes.split_at(self.split);
        Frame {
            format: self.format,
            size: self.size,
            generation,
            sequence,
            first: (first, self.strides.0),
            second: self.strides.1.map(|stride| (rest, stride)),
        }
    }

    /// A writable view of the whole buffer.
    pub fn frame_mut(&mut self) -> FrameMut<'_> {
        let (first, rest) = self.bytes.split_at_mut(self.split);
        FrameMut {
            format: self.format,
            size: self.size,
            first: (first, self.strides.0),
            second: self.strides.1.map(|stride| (rest, stride)),
        }
    }
}

impl fmt::Debug for FrameBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FrameBuffer")
            .field("format", &self.format)
            .field("size", &self.size)
            .field("strides", &self.strides)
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

    fn bgra(width: u32, height: u32, bytes: &[u8], stride: usize) -> Result<Frame<'_>, FrameError> {
        Frame::new(
            PixelFormat::Bgra8,
            size(width, height),
            generation(),
            0,
            (bytes, stride),
            None,
        )
    }

    #[test]
    fn frame_rejects_a_stride_shorter_than_the_row() {
        let bytes = [0_u8; 64];
        assert_eq!(
            bgra(4, 2, &bytes, 15).err(),
            Some(FrameError::StrideTooShort { plane: 0 })
        );
        let nv12 = Frame::new(
            PixelFormat::Nv12,
            size(4, 2),
            generation(),
            0,
            (&bytes, 4),
            Some((&bytes, 3)),
        );
        assert_eq!(nv12.err(), Some(FrameError::StrideTooShort { plane: 1 }));
        let mut owned = [0_u8; 64];
        let mutable = FrameMut::new(PixelFormat::Yuyv422, size(4, 2), (&mut owned, 7), None);
        assert_eq!(mutable.err(), Some(FrameError::StrideTooShort { plane: 0 }));
    }

    #[test]
    fn frame_rejects_a_plane_too_short_for_its_rows() {
        let bytes = [0_u8; 64];
        // Two rows of 16 bytes at a stride of 20 end at byte 36.
        assert!(bgra(4, 2, &bytes[..36], 20).is_ok());
        assert_eq!(
            bgra(4, 2, &bytes[..35], 20).err(),
            Some(FrameError::PlaneTooShort { plane: 0 })
        );
        let nv12 = Frame::new(
            PixelFormat::Nv12,
            size(4, 4),
            generation(),
            0,
            (&bytes[..16], 4),
            Some((&bytes[..7], 4)),
        );
        assert_eq!(nv12.err(), Some(FrameError::PlaneTooShort { plane: 1 }));
    }

    #[test]
    fn frame_rejects_odd_sizes_for_subsampled_formats() {
        let bytes = [0_u8; 256];
        let make = |format, width, height| {
            let second = (format == PixelFormat::Nv12).then_some((&bytes[..], 16));
            Frame::new(
                format,
                size(width, height),
                generation(),
                0,
                (&bytes, 16),
                second,
            )
            .err()
        };
        assert_eq!(
            make(PixelFormat::Nv12, 3, 2),
            Some(FrameError::OddSizeForFormat)
        );
        assert_eq!(
            make(PixelFormat::Nv12, 2, 3),
            Some(FrameError::OddSizeForFormat)
        );
        assert_eq!(
            make(PixelFormat::Yuyv422, 3, 2),
            Some(FrameError::OddSizeForFormat)
        );
        assert_eq!(make(PixelFormat::Yuyv422, 2, 3), None);
        assert_eq!(make(PixelFormat::Bgra8, 3, 3), None);
        assert_eq!(
            FrameBuffer::new(PixelFormat::Nv12, size(3, 2)).err(),
            Some(FrameError::OddSizeForFormat)
        );
    }

    #[test]
    fn frame_rejects_the_wrong_number_of_planes() {
        let bytes = [0_u8; 64];
        let nv12 = Frame::new(
            PixelFormat::Nv12,
            size(2, 2),
            generation(),
            0,
            (&bytes, 2),
            None,
        );
        assert_eq!(nv12.err(), Some(FrameError::WrongPlaneCount));
        let bgra = Frame::new(
            PixelFormat::Bgra8,
            size(2, 2),
            generation(),
            0,
            (&bytes, 8),
            Some((&bytes, 8)),
        );
        assert_eq!(bgra.err(), Some(FrameError::WrongPlaneCount));
        let buffer = FrameBuffer::with_strides(PixelFormat::Bgra8, size(2, 2), 8, Some(8));
        assert_eq!(buffer.err(), Some(FrameError::WrongPlaneCount));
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
        assert_eq!(frame.row(0, 0), Some(&bytes[0..8]));
        assert_eq!(frame.row(0, 1), Some(&bytes[12..20]));
        assert_eq!(frame.row(0, 2), None);
        assert_eq!(frame.row(1, 0), None);
        let nv12 = Frame::new(
            PixelFormat::Nv12,
            size(2, 2),
            generation(),
            0,
            (&bytes[..8], 4),
            Some((&bytes[8..], 5)),
        )
        .unwrap();
        assert_eq!(nv12.row(1, 0), Some(&bytes[8..10]));
        assert_eq!(nv12.row(1, 1), None);
    }

    proptest! {
        #[test]
        fn any_accepted_frame_has_every_row_inside_its_plane(
            format in prop_oneof![Just(PixelFormat::Nv12), Just(PixelFormat::Yuyv422), Just(PixelFormat::Bgra8)],
            width in 1_u32..16, height in 1_u32..16,
            stride_extra in 0_usize..8, first_len in 0_usize..600, second_len in 0_usize..600,
        ) {
            let bytes = [0_u8; 600];
            let frame_size = size(width, height);
            let stride = |plane| plane_geometry(format, frame_size, plane).map_or(1, |(row, _)| row + stride_extra);
            let second = (format.plane_count() == 2).then(|| (&bytes[..second_len], stride(1)));
            let made = Frame::new(format, frame_size, generation(), 0, (&bytes[..first_len], stride(0)), second);
            if let Ok(frame) = made {
                for plane in 0..format.plane_count() {
                    let (bytes, _) = frame.plane(plane).unwrap();
                    let (row_bytes, rows) = plane_geometry(format, frame_size, plane).unwrap();
                    let range = bytes.as_ptr_range();
                    for y in 0..rows {
                        let row = frame.row(plane, u32::try_from(y).unwrap()).unwrap();
                        prop_assert_eq!(row.len(), row_bytes);
                        prop_assert!(range.start <= row.as_ptr() && row.as_ptr_range().end <= range.end);
                    }
                    prop_assert!(frame.row(plane, u32::try_from(rows).unwrap()).is_none());
                }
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
        let mut buffer =
            FrameBuffer::with_strides(PixelFormat::Nv12, size(6, 4), 10, Some(12)).unwrap();
        let frame = buffer.frame(generation(), 3);
        assert_eq!(frame.plane(0).map(|(_, s)| s), Some(10));
        assert_eq!(frame.plane(1).map(|(_, s)| s), Some(12));
        assert_eq!(frame.sequence(), 3);
        let mut view = buffer.frame_mut();
        assert_eq!(view.plane_mut(0).map(|(_, s)| s), Some(10));
        assert_eq!(view.plane_mut(1).map(|(_, s)| s), Some(12));
        let plain = FrameBuffer::new(PixelFormat::Bgra8, size(6, 4)).unwrap();
        assert_eq!(
            plain
                .frame(generation(), 0)
                .plane(0)
                .map(|(b, s)| (b.len(), s)),
            Some((96, 24))
        );
    }

    #[test]
    fn frame_buffer_rejects_a_second_stride_shorter_than_the_row() {
        let buffer = FrameBuffer::with_strides(PixelFormat::Nv12, size(2, 2), 2, Some(1));
        assert_eq!(buffer.err(), Some(FrameError::StrideTooShort { plane: 1 }));
    }

    #[test]
    fn frame_buffer_refuses_a_size_beyond_the_address_space() {
        let max = i32::MAX.unsigned_abs();
        assert_eq!(
            FrameBuffer::new(PixelFormat::Bgra8, size(max, max)).err(),
            Some(FrameError::Overflow)
        );
    }
}
