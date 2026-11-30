// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame side of the macOS transport: the pixel-buffer pool and format
//! description made once, a pool buffer locked for one copy, the sample
//! stamped with host time, and the queue's enqueue and drain.
//!
//! Invariants: a pool buffer is written only between [`Locked::new`] and
//! [`Locked::unlock`]; only a [`Filled`] buffer, unlocked after the whole
//! write, becomes a sample; the queue holds only samples Garim enqueued.

use std::mem;
use std::ptr::{self, NonNull};

use garim_core::{Recovery, Stage, StageError};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::{
    CMClock, CMSampleBuffer, CMSampleTimingInfo, CMSimpleQueue, CMTime, CMTimeFlags,
    CMVideoFormatDescription, CMVideoFormatDescriptionCreate, kCMSimpleQueueError_QueueIsFull,
    kCMTimeInvalid,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetDataSize, CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferPool,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferBytesPerRowAlignmentKey, kCVPixelBufferHeightKey,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_32BGRA, kCVReturnSuccess,
};

use crate::camera::SendOutcome;
use crate::copy::region_fits;

/// The one format the extension takes (ADR-0011): 1280x720 BGRA.
pub(super) const WIDTH: usize = 1280;
pub(super) const HEIGHT: usize = 720;
/// Bytes of one picture row, which is also the staging buffer's stride.
pub(super) const ROW: usize = WIDTH * 4;

pub(super) const RETRY: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Retry,
};

const RESTART: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Restart,
};

const NANOS_PER_SECOND: i32 = 1_000_000_000;

/// The pool the frames are drawn from and the description every sample
/// carries, both made once.
pub(super) struct Output {
    pool: CFRetained<CVPixelBufferPool>,
    format: CFRetained<CMVideoFormatDescription>,
}

impl Output {
    /// A 1280x720 BGRA pool, IOSurface backed, with the extension's
    /// attributes. `Restart` when the pool or the description cannot be
    /// made.
    pub(super) fn new() -> Result<Output, StageError> {
        Output::with_pool(pool(WIDTH, HEIGHT, kCVPixelFormatType_32BGRA, None)?)
    }

    pub(super) fn with_pool(pool: CFRetained<CVPixelBufferPool>) -> Result<Output, StageError> {
        Ok(Output {
            pool,
            format: plain_format()?,
        })
    }

    #[cfg(test)]
    pub(super) fn pool(&self) -> &CVPixelBufferPool {
        &self.pool
    }

    #[cfg(test)]
    pub(super) fn format(&self) -> &CMVideoFormatDescription {
        &self.format
    }

    /// A buffer from the pool. `Retry` when the pool gives none.
    pub(super) fn take_buffer(&self) -> Result<CFRetained<CVPixelBuffer>, StageError> {
        let mut buffer: *mut CVPixelBuffer = ptr::null_mut();
        // SAFETY: the pool is live and `buffer` is a writable local.
        let status = unsafe {
            CVPixelBufferPool::create_pixel_buffer(None, &self.pool, NonNull::from(&mut buffer))
        };
        // SAFETY: a non-null buffer is returned retained for the caller and
        // this is its only owner.
        let owned = NonNull::new(buffer).map(|p| unsafe { CFRetained::from_raw(p) });
        match owned {
            Some(buffer) if status == kCVReturnSuccess => Ok(buffer),
            _ => Err(RETRY),
        }
    }

    /// A sample of `filled`, stamped at `now` on the host clock, carrying
    /// the plain description. `Retry` on failure.
    pub(super) fn sample(
        &self,
        filled: Filled<'_>,
        now: u64,
    ) -> Result<CFRetained<CMSampleBuffer>, StageError> {
        let mut timing = CMSampleTimingInfo {
            duration: time(1, 30),
            presentationTimeStamp: host_time(now),
            // SAFETY: a constant Core Media exports.
            decodeTimeStamp: unsafe { kCMTimeInvalid },
        };
        let mut sample: *mut CMSampleBuffer = ptr::null_mut();
        // SAFETY: the buffer is live and unlocked, the description live,
        // `timing` and `sample` are writable locals, and no callback is
        // passed since the data is ready.
        let status = unsafe {
            CMSampleBuffer::create_for_image_buffer(
                None,
                filled.buffer,
                true,
                None,
                ptr::null_mut(),
                &self.format,
                NonNull::from(&mut timing),
                NonNull::from(&mut sample),
            )
        };
        // SAFETY: a non-null sample is returned retained for the caller and
        // this is its only owner.
        let owned = NonNull::new(sample).map(|p| unsafe { CFRetained::from_raw(p) });
        match owned {
            Some(sample) if status == 0 => Ok(sample),
            _ => Err(RETRY),
        }
    }
}

/// A pool of `width` x `height` buffers of `pixel_format`, IOSurface
/// backed, rows aligned to `row_alignment` bytes when given. `Restart` on
/// failure.
pub(super) fn pool(
    width: usize,
    height: usize,
    pixel_format: u32,
    row_alignment: Option<i32>,
) -> Result<CFRetained<CVPixelBufferPool>, StageError> {
    let number = |value: usize| CFNumber::new_i64(i64::try_from(value).unwrap_or(i64::MAX));
    let (width, height) = (number(width), number(height));
    let format = CFNumber::new_i64(i64::from(pixel_format));
    let surface = CFDictionary::<CFString, CFType>::empty();
    let alignment = CFNumber::new_i32(row_alignment.unwrap_or(0));
    // SAFETY: Core Video's constant keys.
    let mut keys: Vec<&CFString> = unsafe {
        vec![
            kCVPixelBufferWidthKey,
            kCVPixelBufferHeightKey,
            kCVPixelBufferPixelFormatTypeKey,
            kCVPixelBufferIOSurfacePropertiesKey,
        ]
    };
    let mut values: Vec<&CFType> = vec![&width, &height, &format, &surface];
    if row_alignment.is_some() {
        // SAFETY: a Core Video constant key.
        keys.push(unsafe { kCVPixelBufferBytesPerRowAlignmentKey });
        values.push(&alignment);
    }
    let attributes = CFDictionary::from_slices(&keys, &values);
    let mut pool: *mut CVPixelBufferPool = ptr::null_mut();
    // SAFETY: the dictionary has `CFString` keys with `CFNumber` and
    // `CFDictionary` values, and `pool` is a writable local.
    let status = unsafe {
        CVPixelBufferPool::create(
            None,
            None,
            Some(attributes.as_opaque()),
            NonNull::from(&mut pool),
        )
    };
    // SAFETY: a non-null pool is returned retained for the caller and this
    // is its only owner.
    let owned = NonNull::new(pool).map(|p| unsafe { CFRetained::from_raw(p) });
    match owned {
        Some(pool) if status == kCVReturnSuccess => Ok(pool),
        _ => {
            tracing::warn!(status, "the pixel buffer pool could not be made");
            Err(RESTART)
        }
    }
}

/// The plain 1280x720 BGRA description the extension builds and checks.
fn plain_format() -> Result<CFRetained<CMVideoFormatDescription>, StageError> {
    let mut format: *const CMVideoFormatDescription = ptr::null();
    // SAFETY: no extensions are passed and `format` is a writable local.
    let status = unsafe {
        CMVideoFormatDescriptionCreate(
            None,
            kCVPixelFormatType_32BGRA,
            WIDTH as i32,
            HEIGHT as i32,
            None,
            NonNull::from(&mut format),
        )
    };
    // SAFETY: a non-null description is returned retained for the caller
    // and this is its only owner.
    let owned = NonNull::new(format.cast_mut()).map(|p| unsafe { CFRetained::from_raw(p) });
    match owned {
        Some(format) if status == 0 => Ok(format),
        _ => {
            tracing::warn!(status, "the video format description could not be made");
            Err(RESTART)
        }
    }
}

fn time(value: i64, timescale: i32) -> CMTime {
    CMTime {
        value,
        timescale,
        flags: CMTimeFlags::Valid,
        epoch: 0,
    }
}

/// `nanos` of host time as a `CMTime`.
pub(super) fn host_time(nanos: u64) -> CMTime {
    time(i64::try_from(nanos).unwrap_or(i64::MAX), NANOS_PER_SECOND)
}

/// The host clock, fetched once per camera when it is built, never on the
/// send path. The binding's own `expect` inside `host_time_clock` can fire
/// only if the system returns no host clock, and then at construction.
pub(super) fn host_clock() -> CFRetained<CMClock> {
    // SAFETY: the call has no precondition; it returns the system's
    // singleton host clock, retained.
    unsafe { CMClock::host_time_clock() }
}

/// Now on `clock`, in nanoseconds: the time source outside tests.
pub(super) fn host_now(clock: &CMClock) -> u64 {
    // SAFETY: the clock is live; reading it has no other precondition.
    nanos_of(unsafe { clock.time() })
}

/// A valid, non-negative `CMTime` in nanoseconds; anything else is 0.
pub(super) fn nanos_of(time: CMTime) -> u64 {
    if !time.flags.contains(CMTimeFlags::Valid) || time.timescale <= 0 {
        return 0;
    }
    let nanos = i128::from(time.value) * i128::from(NANOS_PER_SECOND) / i128::from(time.timescale);
    u64::try_from(nanos).unwrap_or(0)
}

/// A pool buffer locked for writing, with its geometry checked; unlocked
/// when dropped, on every path, unless [`Locked::unlock`] consumed it.
pub(super) struct Locked<'b> {
    buffer: &'b CVPixelBuffer,
    base: NonNull<u8>,
    stride: usize,
}

impl<'b> Locked<'b> {
    /// Locks `buffer` and checks it is 1280x720 BGRA with a non-null base,
    /// rows of at least 5120 bytes and data covering every row. `Retry`
    /// when the lock or a check fails; the buffer is then unlocked.
    pub(super) fn new(buffer: &'b CVPixelBuffer) -> Result<Locked<'b>, StageError> {
        // SAFETY: the buffer is live; a successful lock is paired with one
        // unlock, in `Drop` or in `unlock`.
        let status = unsafe { CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags(0)) };
        if status != kCVReturnSuccess {
            return Err(RETRY);
        }
        let mut locked = Locked {
            buffer,
            base: NonNull::dangling(),
            stride: 0,
        };
        let stride = CVPixelBufferGetBytesPerRow(buffer);
        let fits = region_fits(stride, HEIGHT, CVPixelBufferGetDataSize(buffer));
        let base = NonNull::new(CVPixelBufferGetBaseAddress(buffer).cast::<u8>());
        let shaped = CVPixelBufferGetWidth(buffer) == WIDTH
            && CVPixelBufferGetHeight(buffer) == HEIGHT
            && CVPixelBufferGetPixelFormatType(buffer) == kCVPixelFormatType_32BGRA
            && stride >= ROW;
        match base {
            Some(base) if shaped && fits => {
                locked.base = base;
                locked.stride = stride;
                Ok(locked)
            }
            _ => Err(RETRY),
        }
    }

    /// Lends `write` the whole region the driver reads, `stride * 720`
    /// bytes, and its stride; returns what `write` returns.
    pub(super) fn fill(&mut self, write: impl FnOnce(&mut [u8], usize) -> bool) -> bool {
        // SAFETY: the buffer is locked for writing and `new` checked that
        // the base is non-null and that `stride * 720` bytes lie inside its
        // data; no other process can see the buffer before it is enqueued,
        // and the slice's borrow of `self` ends before the unlock.
        let region =
            unsafe { std::slice::from_raw_parts_mut(self.base.as_ptr(), self.stride * HEIGHT) };
        write(region, self.stride)
    }

    /// Unlocks after the whole write: the one way to make a [`Filled`].
    /// `Retry` when Core Video refuses the unlock.
    pub(super) fn unlock(self) -> Result<Filled<'b>, StageError> {
        let buffer = self.buffer;
        // `Drop` would unlock a second time.
        mem::forget(self);
        // SAFETY: the buffer was locked once by `new`, with the same flags.
        let status = unsafe { CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags(0)) };
        if status != kCVReturnSuccess {
            return Err(RETRY);
        }
        Ok(Filled { buffer })
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: the buffer was locked once by `new`, with the same flags,
        // and `unlock` forgets the guard, so this is the only unlock.
        unsafe { CVPixelBufferUnlockBaseAddress(self.buffer, CVPixelBufferLockFlags(0)) };
    }
}

/// A pool buffer written in full and unlocked. Its field is private and
/// [`Locked::unlock`] is its one constructor.
pub(super) struct Filled<'b> {
    buffer: &'b CVPixelBuffer,
}

pub(super) fn count(queue: &CMSimpleQueue) -> usize {
    // SAFETY: the queue is live.
    usize::try_from(unsafe { queue.count() }).unwrap_or(0)
}

pub(super) fn capacity(queue: &CMSimpleQueue) -> usize {
    // SAFETY: the queue is live.
    usize::try_from(unsafe { queue.capacity() }).unwrap_or(0)
}

/// Hands `sample` to the queue: `Sent` once it holds it, `Dropped` when it
/// is full, `Retry` on any other refusal, which releases the sample.
pub(super) fn enqueue(
    queue: &CMSimpleQueue,
    sample: CFRetained<CMSampleBuffer>,
) -> Result<SendOutcome, StageError> {
    let element = CFRetained::into_raw(sample);
    // SAFETY: the element is the +1 sample; on success the queue owns that
    // reference and its consumer releases it.
    let status = unsafe { queue.enqueue(element.cast()) };
    if status == 0 {
        return Ok(SendOutcome::Sent);
    }
    // SAFETY: refused, so the +1 reference passed above is still Garim's.
    drop(unsafe { CFRetained::from_raw(element) });
    if status == kCMSimpleQueueError_QueueIsFull {
        Ok(SendOutcome::Dropped)
    } else {
        tracing::warn!(status, "the sink queue refused a sample");
        Err(RETRY)
    }
}

/// Releases every sample left in the queue; how many there were.
pub(super) fn drain(queue: &CMSimpleQueue) -> usize {
    let mut left = 0;
    loop {
        // SAFETY: the queue is live, and dequeuing from the producer's side
        // is sound because the consumer has stopped: the drain runs only
        // after the stream stop succeeded (or when no stream was started).
        let element = unsafe { queue.dequeue() };
        let Some(element) = NonNull::new(element.cast_mut().cast::<CMSampleBuffer>()) else {
            return left;
        };
        // SAFETY: every element is a +1 sample this camera enqueued, now
        // owned here once.
        drop(unsafe { CFRetained::from_raw(element) });
        left += 1;
    }
}
