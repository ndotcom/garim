// SPDX-License-Identifier: GPL-3.0-or-later
//! The Linux capture backend on V4L2 (ADR-0016 and its second amendment):
//! Garim's own system calls, ioctls on `uoctl`, the rest on `libc`, all
//! through the [`calls::Calls`] seam so every driver value's check is
//! tested without a device.
//!
//! It lists cameras (`nodes.rs`) and opens one in YUYV or Motion-JPEG
//! (`stream.rs`), the latter decoded to BGRA inside the backend by
//! `zune-jpeg` (`mjpeg.rs`), and reports cameras that arrive by watching
//! udev's links in `/dev/v4l/by-path` with inotify (`arrival.rs`).
//!
//! Invariants: `unsafe` stays in `calls.rs`; only `/dev/video*` entries are
//! ever opened as devices, and each one's sysfs name
//! (`/sys/class/video4linux/video<N>/name`) is read first; every open also
//! reads the node's `index` there while it holds the node open; of
//! `/dev/v4l/by-path` only the names and the link targets are read, never
//! a link opened; no pixel, card name, bus, index or path is logged. The
//! wake pipe (`Calls::wake_pipe`) is made with `pipe2(O_CLOEXEC |
//! O_NONBLOCK)`, has both ends in this process, is never inherited and
//! carries single bytes that say "look at the flags" and no frame data:
//! an in-process wake-up, not inter-process communication (ADR-0010).

#![deny(clippy::undocumented_unsafe_blocks)]

mod arrival;
mod calls;
mod choose;
mod mjpeg;
mod nodes;
#[cfg(test)]
mod scripted;
mod stream;
mod sys;

use std::path::{Path, PathBuf};
use std::time::Instant;

use garim_core::{CaptureErrorKind, StageError};

use self::calls::Real;
pub use self::calls::boottime_now as capture_now;
use self::stream::{Bounds, Running};
use crate::capture::{
    Capture, CaptureRequest, Device, DeviceFormat, DeviceId, Diagnostics, Ending, Ends, Haste,
    OnArrival, Reopener,
};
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
    type Camera = V4l2Camera;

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

    /// Opens `device` in YUYV or Motion-JPEG on its own capture thread. Fails with `Busy`
    /// while another camera of this process is open or the device is held
    /// elsewhere; `NotFound` for an id that is not a camera node present
    /// now; `Permission` when access is refused; `FormatNotOffered` when no
    /// YUYV or Motion-JPEG mode crops to the output; `Other` for a driver
    /// value that does not hold, buffers that cannot be allocated, or when
    /// the device has not answered within 10 s.
    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(V4l2Camera, Vec<FrameReceiver>), StageError> {
        let node = known_node(device)?;
        let (running, receivers) =
            stream::start(Real, node, PathBuf::from(DEV), request, Bounds::REAL)?;
        Ok((V4l2Camera { running }, receivers))
    }

    /// Reopens the camera on its own capture thread (`stream.rs`): the
    /// device is torn down, `capture(Timeout)` goes to the receivers and
    /// the device is opened again with the camera's request. Which device:
    /// the node of the last successful open, if it is still listed and
    /// answers `QUERYCAP` with the same `bus_info` and `card` from the
    /// same sysfs `index`; a different camera at that node is never
    /// configured. Otherwise `NotFound`, except for `User` under
    /// `WhenGone::OpenDefault`, which opens the camera a fresh start would
    /// open. A camera that came back under
    /// another number or port is not followed, and two cameras of one model
    /// exchanged on one port and node read as the same camera.
    ///
    /// V4L2 has no interruption, so a request acts whenever the camera is
    /// not closing, no frame has been handed over since the last error,
    /// receiver timeout or reopen, and no reopen that acted is still in
    /// its warm-up (4 s) unanswered; the first open has no warm-up, so a
    /// request in its first seconds acts. A request that arrives while a
    /// reopen is running counts as that one, also when its cause is
    /// stronger: a user's "try again" during a pass for a device's arrival
    /// is not tried again by itself (the contract of [`Reopener::ask`], as
    /// on macOS). A receiver waits about five
    /// frame periods, so a camera slower than about 6 frames a second
    /// reads as silent between its frames, and a request made then
    /// reopens it. A frame that fails its checks is skipped and counted,
    /// not reported, so it answers no warm-up: a camera whose every frame
    /// is refused reads as reopening for the warm-up, then as silent. A
    /// reopen stuck in an ioctl reads as reopening until it returns.
    fn reopener(&self, camera: &V4l2Camera) -> Option<Reopener> {
        Some(camera.running.reopener())
    }

    /// Reports a camera whose udev link appears in `/dev/v4l/by-path`
    /// after the first call, when the listing would list it (`arrival.rs`):
    /// never Garim Camera, a node that is no camera, or a camera present
    /// at the first call. A node refused for access is asked again at each
    /// change of its attributes, seen through the watch on `/dev` (a node
    /// that refuses access cannot itself be watched: `inotify_add_watch(2)`,
    /// `EACCES`); an overflow of the watch is reported as an
    /// arrival. A device with no by-path name is not reported. The watches
    /// are placed before this returns; `notify` runs on the thread
    /// `garim-arrival`. A watch or thread that cannot be made is one
    /// warning, and nothing is reported. Never fails.
    ///
    /// The call itself opens and lists nothing: it places inotify watches
    /// on the three directories. The watcher it starts opens each new
    /// camera node only to ask `VIDIOC_QUERYCAP` and closes it before
    /// `notify` runs (and again at each attribute change while the node
    /// refuses access); it sets no format, requests no buffer and starts no
    /// stream. It never opens Garim Camera's node as a camera: that node is
    /// refused by its sysfs name before any open, and one whose name cannot
    /// be read is closed after `QUERYCAP` names it.
    fn on_arrival(&self, notify: OnArrival) {
        arrival::listen(notify);
    }
}

/// An open V4L2 camera. Dropping it closes it as [`Capture::Camera`]
/// describes, waiting at most one second for the capture thread's
/// teardown (`STREAMOFF`, unmapping, `REQBUFS(0)`, `close`); every
/// receiver is closed before that teardown starts, and a thread still
/// inside an ioctl after the second is detached. A capture thread stuck in
/// an ioctl that never returns keeps the one-camera guard, so every later
/// open in this process is `Busy` until the process restarts.
///
/// When capture ends with an error (an unplug, a driver error), the device
/// is released at once, before the camera is dropped; the receivers keep
/// reporting the error until a reopen ([`Capture::reopener`]), and a new
/// open stays `Busy` until this value drops.
pub struct V4l2Camera {
    running: Running<Real>,
}

/// By the capture thread's finish, not its drop's bound: the flag and
/// the wake are given at once, and the ending is `Ended` once the thread
/// has torn the device down, released the guard and returned (or
/// panicked, which releases them in the same order); `NotEnded` from
/// [`crate::END_FINAL_BOUND`] while it is still inside an ioctl.
impl Ends for V4l2Camera {
    fn end(self: Box<Self>, _haste: Haste, now: Instant) -> Box<dyn Ending> {
        self.running.end(now)
    }
}

impl std::fmt::Debug for V4l2Camera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("V4l2Camera").finish_non_exhaustive()
    }
}

/// What `camera` has seen so far: always `Some` on Linux. Each skipped
/// frame is counted once: `flagged` for a buffer the driver flagged as
/// damaged, `out_of_bounds` for a length that does not hold the frame,
/// `undecoded` for a Motion-JPEG frame the decoder refuses. Never fails.
pub fn camera_diagnostics(camera: &V4l2Camera) -> Option<Diagnostics> {
    Some(camera.running.diagnostics())
}

/// Sleeps in slices of 250 ms until `done` returns `true` between two
/// slices: V4L2 needs no run loop on the main thread. Never fails.
pub fn serve_main_thread_until(mut done: impl FnMut() -> bool) {
    while !done() {
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}
