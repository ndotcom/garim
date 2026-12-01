// SPDX-License-Identifier: GPL-3.0-or-later
//! The Linux capture backend on V4L2 (ADR-0016 and its second amendment):
//! Garim's own system calls, ioctls on `uoctl`, the rest on `libc`, all
//! through the [`calls::Calls`] seam so every driver value's check is
//! tested without a device.
//!
//! Built in three steps (A6 on Linux). This step lists cameras and their
//! formats; opening one fails with `Other` until step (b) adds streaming,
//! and until then `SystemCapture` on Linux stays `NoBackend`.
//!
//! Invariants: `unsafe` stays in `calls.rs`; only `/dev/video*` entries are
//! ever opened; no pixel, card name, bus or path is logged. The wake pipe
//! (`Calls::wake_pipe`) is made with `pipe2(O_CLOEXEC | O_NONBLOCK)`, has
//! both ends in this process, is never inherited and carries one byte and
//! no frame data: an in-process wake-up, not inter-process communication
//! (ADR-0010).

#![deny(clippy::undocumented_unsafe_blocks)]

mod calls;
mod choose;
mod nodes;
#[cfg(test)]
mod scripted;
mod sys;

use std::convert::Infallible;
use std::path::{Path, PathBuf};

use garim_core::{CaptureErrorKind, StageError};

use self::calls::Real;
use crate::capture::{Capture, CaptureRequest, Device, DeviceFormat, DeviceId};
use crate::handoff::FrameReceiver;

/// Where the kernel's V4L2 nodes are.
const DEV: &str = "/dev";

/// The Linux camera system, through V4L2.
#[derive(Clone, Copy, Debug, Default)]
pub struct V4l2;

/// `device` as one of the `/dev/video*` nodes present now, so no other
/// path reaches an ioctl; `NotFound` otherwise.
fn known_node(device: &DeviceId) -> Result<PathBuf, StageError> {
    (nodes::video_nodes(Path::new(DEV)).into_iter())
        .find(|node| node.as_os_str() == device.0.as_str())
        .ok_or(StageError::capture(CaptureErrorKind::NotFound))
}

impl Capture for V4l2 {
    /// Never made until step (b).
    type Camera = Infallible;

    /// The `/dev/video*` nodes that are cameras (`nodes.rs`); a node that
    /// does not open is left out. Fails with `Permission` only when no
    /// camera is listed and some node refused access.
    fn devices(&self) -> Result<Vec<Device>, StageError> {
        let nodes = nodes::video_nodes(Path::new(DEV));
        nodes::list_cameras(&Real, &nodes)
    }

    /// The discrete modes the device lists, each code as its fourcc.
    /// `NotFound` for an id that is not a camera node present now or a
    /// device unplugged while listing; `Permission` when access is refused.
    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        let node = known_node(device)?;
        let modes = nodes::camera_modes(&Real, &node)?;
        Ok(modes.iter().map(choose::device_format).collect())
    }

    /// Fails with `capture(Other)`: streaming is step (b) of the backend.
    fn open(
        &self,
        _: &DeviceId,
        _: CaptureRequest,
    ) -> Result<(Infallible, Vec<FrameReceiver>), StageError> {
        Err(StageError::capture(CaptureErrorKind::Other))
    }
}
