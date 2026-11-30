// SPDX-License-Identifier: GPL-3.0-or-later
//! A scriptable [`Capture`] for tests, behind the `fake` feature, which only
//! `[dev-dependencies]` enable.
//!
//! [`FakeCamera`] drives the real publisher on the test's own thread, so the
//! script is the order of calls: a frame is [`FakeCamera::deliver`], an
//! error is [`FakeCamera::fail`], a timeout is no call at all, and a slow
//! consumer is a test that holds its handles. Time is the
//! [`CaptureTime`] the test passes; no clock is read. The fakes allocate
//! freely; they are never on the frame path of a shipped build.

use std::num::NonZeroU8;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use garim_core::{CaptureErrorKind, CaptureTime, FrameSize, StageError};

use crate::capture::{Capture, CaptureRequest, Device, DeviceFormat, DeviceId, RateRange};
pub use crate::convert::Layout;
use crate::convert::{ColourRange, Matrix, Plane, SourcePicture, SourcePlanes};
use crate::handoff::{FrameReceiver, Publisher, hand_off};

/// The one device a [`FakeCapture`] lists.
const DEVICE: &str = "fake-camera";

/// A camera system with one device, `fake-camera`, which one camera at a
/// time may hold.
#[derive(Debug, Default)]
pub struct FakeCapture {
    open_error: Option<StageError>,
    in_use: Arc<AtomicBool>,
}

impl FakeCapture {
    /// A system whose device opens.
    pub fn new() -> FakeCapture {
        FakeCapture::default()
    }

    /// A system whose `open` always fails with `error`.
    pub fn failing_open(error: StageError) -> FakeCapture {
        FakeCapture {
            open_error: Some(error),
            ..FakeCapture::default()
        }
    }

    /// The id of the one device.
    pub fn device() -> DeviceId {
        DeviceId(String::from(DEVICE))
    }

    fn check(&self, device: &DeviceId) -> Result<(), StageError> {
        if device.0 == DEVICE {
            Ok(())
        } else {
            Err(StageError::capture(CaptureErrorKind::NotFound))
        }
    }
}

impl Capture for FakeCapture {
    type Camera = FakeCamera;

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        Ok(vec![Device {
            id: FakeCapture::device(),
            name: String::from("Fake camera"),
        }])
    }

    /// One format: 1280x720 `420v` at 30 fps.
    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        self.check(device)?;
        let size =
            FrameSize::new(1280, 720).map_err(|_| StageError::capture(CaptureErrorKind::Other))?;
        let rates = vec![RateRange {
            min_fps: 30.0,
            max_fps: 30.0,
        }];
        Ok(vec![DeviceFormat {
            size,
            code: *b"420v",
            rates,
        }])
    }

    /// Fails with the scripted error, `NotFound` for another id, `Busy`
    /// while another camera is open, and as the hand-off does.
    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(FakeCamera, Vec<FrameReceiver>), StageError> {
        if let Some(error) = self.open_error {
            return Err(error);
        }
        self.check(device)?;
        if self.in_use.swap(true, Ordering::SeqCst) {
            return Err(StageError::capture(CaptureErrorKind::Busy));
        }
        match hand_off(request.output_size, request.consumers, None) {
            Ok((publisher, receivers)) => {
                let in_use = Arc::clone(&self.in_use);
                Ok((FakeCamera { publisher, in_use }, receivers))
            }
            Err(error) => {
                self.in_use.store(false, Ordering::SeqCst);
                Err(error)
            }
        }
    }
}

/// An open fake camera. Dropping it closes it as the trait describes.
pub struct FakeCamera {
    publisher: Publisher,
    in_use: Arc<AtomicBool>,
}

impl FakeCamera {
    /// Publishes `picture`, captured at `time`, as a backend's capture
    /// thread would, with the same failures.
    pub fn deliver(&mut self, picture: &SourcePicture<'_>, time: CaptureTime) {
        self.publisher.publish(picture, time);
    }

    /// Reports `error` to every receiver, as a backend does for a device
    /// error.
    pub fn fail(&mut self, error: StageError) {
        self.publisher.fail(error);
    }

    /// Pictures dropped because every pool slot was held.
    pub fn dropped_frames(&self) -> u64 {
        self.publisher.dropped_frames()
    }
}

impl Drop for FakeCamera {
    fn drop(&mut self) {
        self.in_use.store(false, Ordering::SeqCst);
    }
}

impl std::fmt::Debug for FakeCamera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeCamera").finish_non_exhaustive()
    }
}

/// A camera picture with owned planes, tightly packed (each stride is one
/// row). Allocates; for tests only.
#[derive(Clone)]
pub struct FakePicture {
    layout: Layout,
    size: FrameSize,
    planes: [(Vec<u8>, usize); 2],
    /// The range [`FakePicture::picture`] reports; `Limited` unless set.
    pub range: ColourRange,
    /// The matrix [`FakePicture::picture`] reports; `None` unless set.
    pub matrix: Option<Matrix>,
}

/// Prints the description and the planes' lengths, never their bytes.
impl std::fmt::Debug for FakePicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakePicture")
            .field("picture", &self.picture())
            .finish()
    }
}

/// The YUV marker: dark, and neither neutral nor the fake cover's byte.
const MARKER_YUV: [u8; 3] = [0x28, 0x90, 0x70];
/// The BGRA marker pixel.
const MARKER_BGRA: [u8; 4] = [0x11, 0x22, 0x33, 0xFF];

impl FakePicture {
    /// A picture whose byte at (`plane`, `row`, `column`) is
    /// `byte(plane, row, column)`, column counted in bytes. NV12 has the
    /// luma plane 0 (`width` bytes by `height` rows) and the U, V plane 1
    /// (`width` bytes by `height / 2` rows); UYVY and YUY2 have one plane of
    /// `2 * width` bytes a row, BGRA one of `4 * width`.
    pub fn from_fn(
        layout: Layout,
        size: FrameSize,
        byte: impl Fn(usize, usize, usize) -> u8,
    ) -> FakePicture {
        let (width, height) = (size.width() as usize, size.height() as usize);
        let shapes = match layout {
            Layout::Nv12 => [(width, height), (width, height / 2)],
            Layout::Uyvy | Layout::Yuy2 => [(2 * width, height), (0, 0)],
            Layout::Bgra => [(4 * width, height), (0, 0)],
        };
        let planes = [0, 1].map(|plane| {
            let (row, rows) = shapes[plane];
            let bytes = (0..rows * row)
                .map(|at| byte(plane, at / row.max(1), at % row.max(1)))
                .collect();
            (bytes, row)
        });
        FakePicture {
            layout,
            size,
            planes,
            range: ColourRange::Limited,
            matrix: None,
        }
    }

    /// Every pixel one marker colour: `[0x11, 0x22, 0x33, 0xFF]` for BGRA,
    /// and Y 0x28, U 0x90, V 0x70 for the YUV layouts. None of its bytes is
    /// the neutral 0x80 or the fake cover's 0x5A.
    pub fn marker(layout: Layout, size: FrameSize) -> FakePicture {
        let [y, u, v] = MARKER_YUV;
        FakePicture::from_fn(layout, size, move |plane, _, column| match layout {
            Layout::Nv12 if plane == 0 => y,
            Layout::Nv12 => [u, v][column % 2],
            Layout::Uyvy => [u, y, v, y][column % 4],
            Layout::Yuy2 => [y, u, y, v][column % 4],
            Layout::Bgra => MARKER_BGRA[column % 4],
        })
    }

    /// The same picture with `extra` bytes of padding after every row, and
    /// each plane cut to the shortest length a camera may hand over:
    /// `stride * (rows - 1) + row`, no padding after the last row.
    pub fn padded(&self, extra: usize) -> FakePicture {
        let mut picture = self.clone();
        for (bytes, stride) in &mut picture.planes {
            let row = *stride;
            if row == 0 {
                continue;
            }
            let mut padded = Vec::new();
            for line in bytes.chunks(row) {
                padded.extend_from_slice(line);
                padded.resize(padded.len() + extra, 0xA5);
            }
            padded.truncate(padded.len() - extra);
            *bytes = padded;
            *stride = row + extra;
        }
        picture
    }

    /// A BGRA marker picture whose last row is missing.
    pub fn short(size: FrameSize) -> FakePicture {
        let mut picture = FakePicture::marker(Layout::Bgra, size);
        let (bytes, stride) = &mut picture.planes[0];
        bytes.truncate(bytes.len() - *stride);
        picture
    }

    /// A BGRA picture with no bytes at all.
    pub fn empty(size: FrameSize) -> FakePicture {
        let mut picture = FakePicture::marker(Layout::Bgra, size);
        picture.planes[0].0.clear();
        picture
    }

    /// The picture as a backend would describe it.
    pub fn picture(&self) -> SourcePicture<'_> {
        let [(first, stride), (second, second_stride)] = &self.planes;
        let plane = Plane {
            bytes: first,
            stride: *stride,
        };
        let planes = match self.layout {
            Layout::Nv12 => SourcePlanes::Nv12 {
                y: plane,
                uv: Plane {
                    bytes: second,
                    stride: *second_stride,
                },
            },
            Layout::Uyvy => SourcePlanes::Uyvy(plane),
            Layout::Yuy2 => SourcePlanes::Yuy2(plane),
            Layout::Bgra => SourcePlanes::Bgra(plane),
        };
        SourcePicture {
            size: self.size,
            planes,
            range: self.range,
            matrix: self.matrix,
        }
    }
}

/// Opens [`FakeCapture::device`] of `capture` at `output_size` for
/// `consumers` consumers at 30 fps.
pub fn open_fake(
    capture: &FakeCapture,
    output_size: FrameSize,
    consumers: NonZeroU8,
) -> Result<(FakeCamera, Vec<FrameReceiver>), StageError> {
    let request = CaptureRequest {
        output_size,
        fps: std::num::NonZeroU32::MIN.saturating_add(29),
        consumers,
    };
    capture.open(&FakeCapture::device(), request)
}
