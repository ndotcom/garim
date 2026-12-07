// SPDX-License-Identifier: GPL-3.0-or-later
//! A sample's bytes, read in place: the one buffer of an `IMFSample` is
//! locked for reading, bounded by the length the lock itself reports, and
//! described as a [`SourcePicture`] that lives only inside a closure. The
//! unlock runs on every path. No allocation and no copy by Garim before the
//! publisher converts the picture into its pool.
//!
//! NV12's UV plane is read at `pitch × height`, right after the Y plane.
//! A decoder that pads the height (to a multiple of 16, say) puts it
//! later, which gives wrong colours, never a read out of bounds. It cannot
//! be told from here: a buffer longer than the picture is also what row
//! and allocation alignment produce, and the current type states the
//! picture's height, not the decoder's. Part 2 of A6 task 3 checks it on
//! real cameras.

use std::ptr;

use ::windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMF2DBuffer2, IMFMediaBuffer, IMFSample, MF2DBuffer_LockFlags_Read,
};
use ::windows::core::Interface;
use garim_core::{CaptureErrorKind, FrameSize, StageError};

use super::available::Ready;
use super::types::{Packing, SampleLayout};
use crate::convert::{Plane, SourcePicture, SourcePlanes};

fn other() -> StageError {
    StageError::capture(CaptureErrorKind::Other)
}

/// Runs `use_picture` on the picture `sample` holds, read as `layout`.
///
/// Fails with `capture(Other)`, without calling `use_picture`, when the
/// sample has other than one buffer, the buffer does not lock, the pitch is
/// not positive or shorter than a row, the size is odd, or the buffer is
/// shorter than the picture. The buffer is never converted to a
/// contiguous one (`ConvertToContiguousBuffer` may copy and allocate).
///
/// With `pitch_from_buffer_only`, a buffer without `IMF2DBuffer2` fails the
/// same way instead of being read with the type's stride or the packed row:
/// a picture the Source Reader's video processor scaled has a current type
/// with no default stride, and its buffer's pitch is not its width (1282
/// wide: 1344; measured on Windows 11 build 26300, ARM64, the software video
/// processor, files as sources, where every such buffer had `IMF2DBuffer2`).
pub(crate) fn with_picture<R>(
    _: Ready,
    sample: &IMFSample,
    layout: SampleLayout,
    pitch_from_buffer_only: bool,
    use_picture: impl FnOnce(&SourcePicture<'_>) -> R,
) -> Result<R, StageError> {
    // SAFETY: `sample` is a live interface the caller holds.
    if unsafe { sample.GetBufferCount() }.map_err(|_| other())? != 1 {
        return Err(other());
    }
    // SAFETY: as above; index 0 exists (counted above).
    let buffer = unsafe { sample.GetBufferByIndex(0) }.map_err(|_| other())?;
    let locked = Locked::read(buffer, layout, pitch_from_buffer_only)?;
    let picture = picture_in(&locked, layout)?;
    Ok(use_picture(&picture))
}

/// How the buffer was locked, so the drop unlocks it the same way.
enum Lock {
    TwoD(IMF2DBuffer2),
    Whole(IMFMediaBuffer),
}

/// A buffer locked for reading; unlocked when this drops. Every slice made
/// from it borrows it, so none outlives the unlock.
struct Locked {
    lock: Lock,
    /// The first row of the picture as the lock returned it.
    scanline: *const u8,
    /// Bytes from one row's start to the next; negative is bottom-up.
    pitch: isize,
    /// Bytes readable from `scanline` on.
    bound: usize,
}

impl Locked {
    /// Through `IMF2DBuffer2::Lock2DSize` when the buffer offers it (its
    /// own pitch and buffer length, as Chromium tries first). A buffer
    /// with neither 2D interface is locked through `IMFMediaBuffer::Lock`,
    /// whose "stride is always the minimum stride for the video format"
    /// (Microsoft Learn, "Uncompressed Video Buffers"): the type's
    /// `MF_MT_DEFAULT_STRIDE`, or the format's packed row when the type has
    /// none, with the current length as the bound. Never
    /// `GetContiguousLength`, which is the packed size, not what the lock
    /// holds.
    ///
    /// A buffer offering `IMF2DBuffer` but not `IMF2DBuffer2` is refused,
    /// so the frame is skipped and counted: `Lock` on it may copy the frame
    /// into a contiguous block (the same page), and `Lock2D` reports no
    /// length to bound a slice by. Every buffer Media Foundation itself
    /// makes on Windows 8 and later offers `IMF2DBuffer2`.
    ///
    /// With `pitch_from_buffer_only`, every buffer without `IMF2DBuffer2`
    /// is refused (`with_picture`).
    fn read(
        buffer: IMFMediaBuffer,
        layout: SampleLayout,
        pitch_from_buffer_only: bool,
    ) -> Result<Locked, StageError> {
        if let Ok(two_d) = buffer.cast::<IMF2DBuffer2>() {
            return Locked::two_d(two_d);
        }
        if pitch_from_buffer_only || buffer.cast::<IMF2DBuffer>().is_ok() {
            return Err(other());
        }
        Locked::whole(buffer, layout)
    }

    fn two_d(buffer: IMF2DBuffer2) -> Result<Locked, StageError> {
        let (mut scanline, mut pitch, mut start, mut length) =
            (ptr::null_mut(), 0, ptr::null_mut(), 0);
        // SAFETY: `buffer` is live; the four out-pointers are valid locals.
        // A successful lock is paired with one `Unlock2D` by `Drop`.
        unsafe {
            buffer.Lock2DSize(
                MF2DBuffer_LockFlags_Read,
                &mut scanline,
                &mut pitch,
                &mut start,
                &mut length,
            )
        }
        .map_err(|_| other())?;
        let mut locked = Locked::guard(Lock::TwoD(buffer), scanline, pitch);
        // The bound runs from the first scanline to the buffer's end.
        let end = (start.addr()).checked_add(usize::try_from(length).map_err(|_| other())?);
        locked.bound = end
            .and_then(|end| end.checked_sub(scanline.addr()))
            .filter(|_| scanline.addr() >= start.addr())
            .ok_or_else(other)?;
        Ok(locked)
    }

    fn whole(buffer: IMFMediaBuffer, layout: SampleLayout) -> Result<Locked, StageError> {
        let pitch = match layout.stride {
            Some(stride) => stride,
            None => i32::try_from(row_bytes(layout)?).map_err(|_| other())?,
        };
        let (mut start, mut current) = (ptr::null_mut(), 0);
        // SAFETY: `buffer` is live; the out-pointers are valid locals. A
        // successful lock is paired with one `Unlock` by `Drop`.
        unsafe { buffer.Lock(&mut start, None, Some(&mut current)) }.map_err(|_| other())?;
        let mut locked = Locked::guard(Lock::Whole(buffer), start, pitch);
        locked.bound = usize::try_from(current).map_err(|_| other())?;
        Ok(locked)
    }

    /// The guard for a lock that succeeded, so every later failure unlocks.
    fn guard(lock: Lock, scanline: *mut u8, pitch: i32) -> Locked {
        #[cfg(test)]
        test_seams::LOCKS.with(|locks| locks.set(locks.get() + 1));
        Locked {
            lock,
            scanline: scanline.cast_const(),
            // `i32` always fits `isize` on the targets Windows runs on.
            pitch: isize::try_from(pitch).unwrap_or(-1),
            bound: 0,
        }
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        // SAFETY: the buffer was locked once, the same way, by `read`.
        let _ = unsafe {
            match &self.lock {
                Lock::TwoD(buffer) => buffer.Unlock2D(),
                Lock::Whole(buffer) => buffer.Unlock(),
            }
        };
        #[cfg(test)]
        test_seams::LOCKS.with(|locks| locks.set(locks.get() - 1));
    }
}

/// Bytes in one row: `width` for NV12's planes, `2 × width` for YUY2.
fn row_bytes(layout: SampleLayout) -> Result<usize, StageError> {
    let width = usize::try_from(layout.size.width()).map_err(|_| other())?;
    match layout.packing {
        Packing::Nv12 => Ok(width),
        Packing::Yuy2 => width.checked_mul(2).ok_or_else(other),
    }
}

/// The picture in `locked`, every size checked against the bound in
/// checked arithmetic before a slice exists.
fn picture_in(locked: &Locked, layout: SampleLayout) -> Result<SourcePicture<'_>, StageError> {
    let size: FrameSize = layout.size;
    if size.width() % 2 == 1 || size.height() % 2 == 1 {
        return Err(other());
    }
    let pitch = usize::try_from(locked.pitch).map_err(|_| other())?;
    if pitch == 0 || pitch < row_bytes(layout)? {
        return Err(other());
    }
    let height = usize::try_from(size.height()).map_err(|_| other())?;
    let luma = pitch.checked_mul(height).ok_or_else(other)?;
    let needed = match layout.packing {
        // The UV plane follows the Y plane at once (Microsoft Learn,
        // "Recommended 8-Bit YUV Formats for Video Rendering").
        Packing::Nv12 => luma.checked_add(luma / 2).ok_or_else(other)?,
        Packing::Yuy2 => luma,
    };
    if locked.scanline.is_null() || needed > locked.bound {
        return Err(other());
    }
    // SAFETY: `scanline` is non-null and `needed` bytes from it lie inside
    // what the lock reports as readable (checked above); the memory stays
    // mapped and unwritten while the lock `locked` holds lasts, and the
    // slice borrows `locked`, so it cannot outlive the unlock.
    let bytes = unsafe { std::slice::from_raw_parts(locked.scanline, needed) };
    let plane = |bytes| Plane {
        bytes,
        stride: pitch,
    };
    let planes = match layout.packing {
        Packing::Nv12 => {
            let (y, uv) = bytes.split_at(luma);
            SourcePlanes::Nv12 {
                y: plane(y),
                uv: plane(uv),
            }
        }
        Packing::Yuy2 => SourcePlanes::Yuy2(plane(bytes)),
    };
    // The device's own range and matrix, as the current type states them
    // (ADR-0017; `types::sample_layout`).
    Ok(SourcePicture {
        size,
        planes,
        range: layout.range,
        matrix: layout.matrix,
    })
}

/// What tests reach into the frame path with. Thread-local, so tests on
/// other threads of `cargo test` do not see each other.
#[cfg(test)]
pub(crate) mod test_seams {
    use std::cell::Cell;

    thread_local! {
        /// Buffer locks taken minus locks released on this thread.
        pub(crate) static LOCKS: Cell<i64> = const { Cell::new(0) };
    }
}
