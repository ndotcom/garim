// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture trait every per-system backend implements, and the types it
//! lists devices and formats with.
//!
//! A backend converts each camera picture once, on its capture thread, into
//! a pooled BGRA frame at the requested output size (ADR-0013, ADR-0017),
//! and hands consumers a [`PooledFrame`](crate::PooledFrame) through their
//! [`FrameReceiver`]. No platform type and no camera buffer crosses the
//! trait.

use std::num::{NonZeroU8, NonZeroU32};

use garim_core::{FrameSize, StageError};

use crate::convert::Matrix;
use crate::handoff::FrameReceiver;

/// A camera system: lists devices and formats, and opens one device.
///
/// Errors follow the W3C vocabulary of [`garim_core::CaptureErrorKind`]:
/// `Permission` when access is refused or not yet granted, `NotFound` for an
/// unknown or unplugged device, `Busy` when the device is held elsewhere
/// (including by a second `open` here), `FormatNotOffered` when no size
/// has one side equal to the output's (or the output size has an odd side),
/// and `Other` for the rest, each with the kind's own recovery. A system
/// without a backend returns `Fatal` (`NoBackend`).
///
/// Every method runs on the host's control thread.
pub trait Capture {
    /// An open camera. Dropping it closes it: when the drop returns,
    /// capture has stopped, no further frame is published, every receiver
    /// has been woken and from then on returns `capture(Other)`, and the
    /// device is released. Handles still held stay valid; their memory is
    /// freed when the last one drops. A drop never panics.
    type Camera: Send;

    /// The cameras present now. Allocates; not for the frame path.
    fn devices(&self) -> Result<Vec<Device>, StageError>;

    /// The formats `device` offers, reported as the device states them,
    /// without configuring it. Fails with `NotFound` for an unknown id.
    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError>;

    /// Opens `device` and starts capture at `request.output_size`. Returns
    /// the camera and exactly `request.consumers` receivers, one per
    /// consumer thread; none can be added later. The pool is allocated
    /// here, once.
    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(Self::Camera, Vec<FrameReceiver>), StageError>;
}

/// A device's stable identifier on its system: the AVFoundation `uniqueID`,
/// the Media Foundation symbolic link, or the V4L2 device path.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct DeviceId(pub String);

/// A camera as the system lists it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Device {
    /// How to open it.
    pub id: DeviceId,
    /// The name the system shows the user.
    pub name: String,
}

/// One format a device offers.
#[derive(Clone, PartialEq, Debug)]
pub struct DeviceFormat {
    /// The picture size.
    pub size: FrameSize,
    /// The device's own four-character pixel format code, as it reports it.
    pub code: [u8; 4],
    /// The frame rates offered at this size and code.
    pub rates: Vec<RateRange>,
}

/// A range of frame rates; `min_fps == max_fps` for a single rate.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RateRange {
    /// Lowest rate, in frames per second.
    pub min_fps: f64,
    /// Highest rate, in frames per second.
    pub max_fps: f64,
}

/// What [`Capture::open`] is asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CaptureRequest {
    /// The size of every delivered frame. Fixed while the camera is open;
    /// both sides must be even.
    pub output_size: FrameSize,
    /// The frame rate to ask the device for.
    pub fps: NonZeroU32,
    /// How many consumer threads receive frames (inference, output).
    pub consumers: NonZeroU8,
}

/// A device format, as the device runs it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ActiveFormat {
    /// The picture size.
    pub size: FrameSize,
    /// The device's own four-character code.
    pub code: [u8; 4],
    /// The lowest frame rate set.
    pub min_fps: f64,
    /// The highest frame rate set.
    pub max_fps: f64,
}

/// What an open camera has seen, for a person checking a backend
/// (`camera_diagnostics`). Holds no pixel and no buffer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Diagnostics {
    /// The device's format and rate, read back after start.
    pub active: ActiveFormat,
    /// The pixel format asked of the system.
    pub requested_code: [u8; 4],
    /// The pixel format of the last buffer that arrived, if any.
    pub last_buffer_code: Option<[u8; 4]>,
    /// The last buffer's matrix attachment, if it had a known one.
    pub last_matrix: Option<Matrix>,
    /// Pictures dropped because every pool slot was held.
    pub pool_drops: u64,
    /// Frames the system dropped because the capture thread was busy.
    pub late_drops: u64,
    /// Buffers refused because their pixel format has no layout.
    pub unknown_code: u64,
    /// Buffers of a known code refused: a plane outside the buffer's data,
    /// a plane count unlike the layout's, or a buffer that would not lock;
    /// on Linux also a buffer whose length is zero or beyond its mapping,
    /// or a YUYV frame shorter than its picture.
    pub out_of_bounds: u64,
    /// Buffers the system marked as damaged.
    pub flagged: u64,
    /// Compressed frames the decoder refused: unreadable, cut short where
    /// it can tell, larger than its marker buffer, or stating another size.
    pub undecoded: u64,
}
