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
/// Every method runs on the host's control thread; for `default_device`
/// and `open` that thread is the host's keeper thread.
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

    /// The camera to open when the user has chosen none: the first of
    /// [`Capture::devices`], in the system's listing order. `Ok(None)` when
    /// no camera is listed; an error of `devices` is returned as it is (a
    /// system without a backend returns `Fatal`). Garim's own camera is not
    /// returned where the backend's listing leaves it out: on macOS the
    /// listing leaves Garim Camera out. On Linux the listing must leave
    /// Garim's v4l2loopback node out, and on Windows Garim's device (issue
    /// #148: the Linux lane's task once its virtual camera lands, the
    /// Windows lane's with the filter's registration); until a virtual
    /// camera of Garim's exists on those systems, nothing can be picked
    /// wrongly. The system's own default camera, where the system names
    /// one, is a later task. Allocates; not for the frame path.
    // TODO(#148): the Linux and Windows listings leave Garim's own device out.
    fn default_device(&self) -> Result<Option<DeviceId>, StageError> {
        Ok(self.devices()?.into_iter().next().map(|device| device.id))
    }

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

#[cfg(test)]
pub(crate) mod tests {
    use std::convert::Infallible;

    use garim_core::{CaptureErrorKind, Recovery, Stage};

    use super::*;

    /// A camera system that lists what it was given and opens nothing.
    pub(crate) struct Listing(pub(crate) Result<Vec<Device>, StageError>);

    impl Capture for Listing {
        type Camera = Infallible;

        fn devices(&self) -> Result<Vec<Device>, StageError> {
            self.0.clone()
        }

        fn formats(&self, _: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
            Ok(Vec::new())
        }

        fn open(
            &self,
            _: &DeviceId,
            _: CaptureRequest,
        ) -> Result<(Infallible, Vec<FrameReceiver>), StageError> {
            Err(LISTING_FAILED)
        }
    }

    const LISTING_FAILED: StageError = StageError {
        stage: Stage::Capture(CaptureErrorKind::Other),
        recovery: Recovery::Restart,
    };

    fn device(id: &str) -> Device {
        Device {
            id: DeviceId(id.to_owned()),
            name: id.to_owned(),
        }
    }

    #[test]
    fn the_default_device_is_the_first_listed() {
        let listing = Listing(Ok(vec![device("a"), device("b")]));
        assert_eq!(listing.default_device(), Ok(Some(DeviceId("a".to_owned()))));
    }

    #[test]
    fn no_device_gives_none() {
        assert_eq!(Listing(Ok(Vec::new())).default_device(), Ok(None));
    }

    #[test]
    fn a_listing_error_is_returned() {
        assert_eq!(
            Listing(Err(LISTING_FAILED)).default_device(),
            Err(LISTING_FAILED)
        );
    }
}
