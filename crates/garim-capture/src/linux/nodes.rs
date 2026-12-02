// SPDX-License-Identifier: GPL-3.0-or-later
//! Which `/dev/video*` nodes are cameras, and what each offers.
//!
//! A node is a camera when its `device_caps` (the node's own capabilities,
//! not `capabilities`, which a UVC driver fills with the union of the
//! camera's two nodes) has single-planar capture and streaming and no
//! metadata capture: OBS, libwebrtc and GStreamer test the same field;
//! FFmpeg's use of `capabilities` lists the metadata node (the kernel's
//! `uvc_metadata.c` L36-37 puts VIDEO_CAPTURE in the metadata node's
//! `capabilities`, `uvc_driver.c` L2072 only META_CAPTURE in its
//! `device_caps`; OBS `v4l2-helpers.c` L388-391, libwebrtc
//! `device_info_v4l2.cc` L69-70). A node that also outputs is listed (OBS,
//! libwebrtc); a multi-planar-only node is not (Chromium, OBS and
//! libwebrtc capture single-planar only). Only discrete sizes and intervals are listed.
//!
//! Garim Camera's own v4l2loopback device is never listed or opened here
//! (ADR-0017: the first listed camera is the default, and the host must
//! never read its own output; issue #148). A node whose published name
//! (`/sys/class/video4linux/video<N>/name`) is the device's label
//! (ADR-0022), exactly or followed by the one newline the kernel prints,
//! is refused before it is opened, because with this module any open of
//! the device can take the image-loading role from the writer. After
//! `QUERYCAP` a node whose driver is `v4l2 loopback` and whose card is the
//! label is refused too. Other loopback devices (OBS's, a user's own) stay
//! listed. Accepted: a node whose name cannot be read is opened and
//! judged by driver and card, since refusing it would hide every camera
//! where `/sys` is missing; in a container that numbers devices
//! differently in `/dev` and `/sys` the name read is another device's, so
//! Garim's node is caught only after its open and a camera sharing its
//! sysfs number is hidden (the writer finds its device the same way, so
//! both sides agree); a device that merely carries the same label cannot
//! be told from Garim's.
//!
//! Every enumeration is bounded, so a driver that never answers `EINVAL`
//! cannot spin the caller; the bounds limit a loop and say nothing about
//! real devices. Every descriptor opened here is closed on every path.

use std::path::{Path, PathBuf};

use garim_core::{CaptureErrorKind, FrameSize, StageError};

use super::calls::{CallResult, Calls, Errno, Fd};
use super::sys::{
    BUF_TYPE_VIDEO_CAPTURE, CAP_META_CAPTURE, CAP_STREAMING, CAP_VIDEO_CAPTURE, Capability,
    FRMIVAL_TYPE_DISCRETE, FRMSIZE_TYPE_DISCRETE, FmtDesc, Fract, FrmIvalEnum, FrmSizeEnum, Zeroed,
};
use crate::capture::{Device, DeviceId};

/// The card label of Garim Camera's device, as the writer sets it
/// (ADR-0022; `garim-vcam`'s `LABEL`, checked by a test below).
const GARIM_CAMERA: &str = "Garim Camera";
/// `driver` of `v4l2_capability` as v4l2loopback fills it.
const LOOPBACK_DRIVER: &str = "v4l2 loopback";

/// At most this many pixel formats per node.
const MAX_FORMATS: u32 = 64;
/// At most this many frame sizes per pixel format.
const MAX_SIZES: u32 = 256;
/// At most this many frame intervals per size.
const MAX_INTERVALS: u32 = 64;

/// One discrete size of one pixel format, with its discrete intervals
/// (each with a non-zero numerator and denominator), as the driver listed
/// them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Mode {
    pub(crate) pixel_format: u32,
    pub(crate) size: FrameSize,
    pub(crate) intervals: Vec<Fract>,
}

/// The `video<N>` entries of `dir`, by `N`; empty when `dir` cannot be
/// read.
pub(crate) fn video_nodes(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut nodes: Vec<(u32, PathBuf)> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name();
            let number = name.to_str()?.strip_prefix("video")?;
            let number = number
                .parse()
                .ok()
                .filter(|_| number.bytes().all(|b| b.is_ascii_digit()))?;
            Some((number, entry.path()))
        })
        .collect();
    nodes.sort_unstable();
    nodes.into_iter().map(|(_, path)| path).collect()
}

/// The cameras among `nodes`. A node that does not open or answer is
/// left out, as Chromium's `GetDevicesInfo`
/// (`media/capture/video/linux/video_capture_device_factory_v4l2.cc`
/// L191-194, `continue` after a failed open) and OBS's `v4l2_device_list`
/// (`plugins/linux-v4l2/v4l2-input.c` L373-375) do. Unlike them, when no
/// camera is listed and some node refused access (`EACCES`, `EPERM`), the
/// answer is `capture(Permission)`, not an empty list: a user outside the
/// `video` group is told why, as the capture trait promises.
pub(crate) fn list_cameras(
    calls: &impl Calls,
    nodes: &[PathBuf],
) -> Result<Vec<Device>, StageError> {
    let mut refused = false;
    let mut cameras = Vec::new();
    for node in nodes {
        match OpenNode::camera(calls, node) {
            Ok(open) => cameras.extend(node.to_str().map(|id| Device {
                id: DeviceId(id.to_owned()),
                name: name_of(&open.capability.card),
            })),
            Err(Refused::Open(Errno(libc::EACCES | libc::EPERM))) => refused = true,
            Err(_) => {}
        }
    }
    if cameras.is_empty() && refused {
        return Err(StageError::capture(CaptureErrorKind::Permission));
    }
    Ok(cameras)
}

/// What the listing's rule says of one node, for the arrival watcher
/// (`arrival.rs`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Probe {
    /// The listing would list it.
    Camera,
    /// Never a camera: Garim Camera's, not a capture node, a metadata
    /// node, or a node whose `QUERYCAP` failed. Not asked again.
    NotACamera,
    /// `open` refused access (`EACCES`, `EPERM`); may open later.
    RefusedForAccess,
    /// `open` failed otherwise (busy, gone).
    Failed,
}

/// [`list_cameras`]'s rule for `node` alone: Garim Camera is refused by
/// its sysfs name before any open, then [`OpenNode::camera`] decides. The
/// node is closed before this returns, on every path.
pub(crate) fn probe(calls: &impl Calls, node: &Path) -> Probe {
    match OpenNode::camera(calls, node) {
        Ok(open) => {
            drop(open);
            Probe::Camera
        }
        Err(Refused::NotACamera) => Probe::NotACamera,
        Err(Refused::Open(Errno(libc::EACCES | libc::EPERM))) => Probe::RefusedForAccess,
        Err(Refused::Open(_)) => Probe::Failed,
    }
}

/// The modes of the camera at `node`. Fails with `NotFound` when it is
/// not a camera or goes away (`ENODEV`) while listing, and with the kind
/// of its `open` errno otherwise; any other failing enumeration ends that
/// list with what it found.
pub(crate) fn camera_modes(calls: &impl Calls, node: &Path) -> Result<Vec<Mode>, StageError> {
    open_camera(calls, node).map(|(_, modes)| modes)
}

/// The camera at `node`, still open, with its modes; fails as
/// [`camera_modes`] does. Dropping the [`OpenNode`] closes it.
pub(crate) fn open_camera<'a, C: Calls>(
    calls: &'a C,
    node: &Path,
) -> Result<(OpenNode<'a, C>, Vec<Mode>), StageError> {
    let not_found = StageError::capture(CaptureErrorKind::NotFound);
    let open = OpenNode::camera(calls, node).map_err(|refused| match refused {
        Refused::Open(errno) => StageError::capture(open_error(errno)),
        Refused::NotACamera => not_found,
    })?;
    let modes = modes_of(&open).map_err(|Gone| not_found)?;
    Ok((open, modes))
}

fn modes_of(open: &OpenNode<'_, impl Calls>) -> Result<Vec<Mode>, Gone> {
    let mut modes = Vec::new();
    for pixel_format in bounded(MAX_FORMATS, "formats", |index| open.format(index))? {
        let sizes = bounded(MAX_SIZES, "sizes", |index| open.size(pixel_format, index))?;
        for size in sizes {
            let intervals = bounded(MAX_INTERVALS, "intervals", |index| {
                open.interval(pixel_format, size, index)
            })?;
            modes.push(Mode {
                pixel_format,
                size,
                intervals,
            });
        }
    }
    Ok(modes)
}

/// The capture error kind for the errno of a failed `open`: refused access
/// is `Permission`, a held device `Busy`, a missing one `NotFound`.
fn open_error(errno: Errno) -> CaptureErrorKind {
    match errno.0 {
        libc::EACCES | libc::EPERM => CaptureErrorKind::Permission,
        libc::EBUSY => CaptureErrorKind::Busy,
        libc::ENOENT | libc::ENODEV | libc::ENXIO => CaptureErrorKind::NotFound,
        _ => CaptureErrorKind::Other,
    }
}

/// One answer of an enumeration.
enum Entry<T> {
    Item(T),
    /// A listed entry the backend cannot use; the list goes on.
    Skip,
    /// The end of the list, or a failure that ends it.
    End,
}

/// The device went away while it was being listed (`ENODEV`).
struct Gone;

/// The entry for an enumeration call's result: `item` on success.
fn entry<T>(result: CallResult<()>, item: impl FnOnce() -> Entry<T>) -> Result<Entry<T>, Gone> {
    match result {
        Ok(()) => Ok(item()),
        Err(Errno(libc::ENODEV)) => Err(Gone),
        Err(_) => Ok(Entry::End),
    }
}

/// The items of `next(0)`, `next(1)`, ... up to the first `End`, making
/// at most `limit` calls; reaching the limit is logged.
fn bounded<T>(
    limit: u32,
    what: &str,
    mut next: impl FnMut(u32) -> Result<Entry<T>, Gone>,
) -> Result<Vec<T>, Gone> {
    let mut found = Vec::new();
    for index in 0..limit {
        match next(index)? {
            Entry::Item(item) => found.push(item),
            Entry::Skip => {}
            Entry::End => return Ok(found),
        }
    }
    tracing::warn!(limit, what, "a capture device's list reached its bound");
    Ok(found)
}

/// Whether a published name is Garim Camera's: the label, with at most
/// the one trailing newline the kernel prints stripped (module comment).
fn is_garims_name(name: &str) -> bool {
    name.strip_suffix('\n').unwrap_or(name) == GARIM_CAMERA
}

/// Whether `QUERYCAP` names Garim Camera's device: both fields, so a real
/// camera that happens to carry the label stays listed.
fn is_garims_device(capability: &Capability) -> bool {
    name_of(&capability.driver) == LOOPBACK_DRIVER && name_of(&capability.card) == GARIM_CAMERA
}

/// Whether the node's own capabilities make it a camera (module comment).
fn is_camera(capability: &Capability) -> bool {
    let caps = capability.device_caps;
    let needed = CAP_VIDEO_CAPTURE | CAP_STREAMING;
    caps & needed == needed && caps & CAP_META_CAPTURE == 0
}

/// A kernel text field up to its first NUL; empty when that is not UTF-8.
fn name_of(card: &[u8]) -> String {
    std::str::from_utf8(until_nul(card))
        .unwrap_or_default()
        .to_owned()
}

/// A kernel text field's bytes up to its first NUL.
fn until_nul(field: &[u8]) -> &[u8] {
    field.split(|&b| b == 0).next().unwrap_or_default()
}

/// What a camera's node answered at an open, so that a later open at the
/// same path can tell whether the same camera answers there: `QUERYCAP`'s
/// `bus_info` and `card` up to their first NUL (the kernel's
/// `Documentation/userspace-api/media/v4l/vidioc-querycap.rst` at v6.12:
/// `card` "should be combined with the character device file name ... or
/// the `bus_info` string to avoid ambiguities", L70-72, and `bus_info` is
/// there "to distinguish multiple identical devices", L74-77), and the
/// node's sysfs `index`, since every node of one device shares the first
/// two (udev's by-path name adds the index for that reason: systemd's
/// `rules.d/60-persistent-v4l.rules` L17 at v257 names a node
/// `v4l/by-path/$env{ID_PATH}-video-index$attr{index}`). An empty `bus_info` and an index
/// that cannot be read (`None`) are compared as they are. Never logged.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Identity {
    bus_info: Vec<u8>,
    card: Vec<u8>,
    index: Option<u32>,
}

/// A node opened for queries, closed when dropped, so every path out of
/// a listing (and, in `stream.rs`, out of a stream) closes it.
pub(crate) struct OpenNode<'a, C: Calls> {
    calls: &'a C,
    fd: Fd,
    capability: Capability,
}

/// Why a node is not an open camera.
enum Refused {
    /// `open` failed with this errno.
    Open(Errno),
    /// `QUERYCAP` failed, or the node is not a camera, or it is Garim
    /// Camera's.
    NotACamera,
}

impl<'a, C: Calls> OpenNode<'a, C> {
    /// The open descriptor; valid until `self` drops.
    pub(crate) fn fd(&self) -> Fd {
        self.fd
    }

    /// The camera's identity, read while `self` holds `node` open, so the
    /// index read is the open node's: the kernel frees a node's number
    /// only in the device's release, once its last user has closed it
    /// (`devnode_clear` in `v4l2_device_release`,
    /// `drivers/media/v4l2-core/v4l2-dev.c` L174-197 at v6.12).
    pub(crate) fn identity(&self, node: &Path) -> Identity {
        Identity {
            bus_info: until_nul(&self.capability.bus_info).to_vec(),
            card: until_nul(&self.capability.card).to_vec(),
            index: self.calls.node_index(node),
        }
    }

    /// The node, open, when it is not Garim Camera's (module comment),
    /// opens, answers `QUERYCAP` and is a camera.
    fn camera(calls: &'a C, node: &Path) -> Result<Self, Refused> {
        if calls
            .node_name(node)
            .is_some_and(|name| is_garims_name(&name))
        {
            return Err(Refused::NotACamera);
        }
        let fd = calls.open(node).map_err(Refused::Open)?;
        let mut open = OpenNode {
            calls,
            fd,
            capability: Capability::zeroed(),
        };
        let capability = calls.query_capability(fd);
        open.capability = capability.map_err(|_| Refused::NotACamera)?;
        if is_camera(&open.capability) && !is_garims_device(&open.capability) {
            Ok(open)
        } else {
            Err(Refused::NotACamera)
        }
    }

    fn format(&self, index: u32) -> Result<Entry<u32>, Gone> {
        let mut desc = FmtDesc::zeroed();
        desc.index = index;
        desc.type_ = BUF_TYPE_VIDEO_CAPTURE;
        let result = self.calls.enum_format(self.fd, &mut desc);
        entry(result, || Entry::Item(desc.pixelformat))
    }

    /// The `index`th size. A size that is not discrete ends the list (a
    /// stepwise or continuous list has one entry); a zero side is skipped.
    fn size(&self, pixel_format: u32, index: u32) -> Result<Entry<FrameSize>, Gone> {
        let mut size = FrmSizeEnum::zeroed();
        size.index = index;
        size.pixel_format = pixel_format;
        let result = self.calls.enum_frame_sizes(self.fd, &mut size);
        entry(result, || {
            if size.type_ != FRMSIZE_TYPE_DISCRETE {
                return Entry::End;
            }
            match FrameSize::new(size.discrete[0], size.discrete[1]) {
                Ok(size) => Entry::Item(size),
                Err(_) => Entry::Skip,
            }
        })
    }

    /// The `index`th interval; one that is not discrete or has a zero term
    /// is skipped.
    fn interval(
        &self,
        pixel_format: u32,
        size: FrameSize,
        index: u32,
    ) -> Result<Entry<Fract>, Gone> {
        let mut interval = FrmIvalEnum::zeroed();
        interval.index = index;
        interval.pixel_format = pixel_format;
        interval.width = size.width();
        interval.height = size.height();
        let result = self.calls.enum_frame_intervals(self.fd, &mut interval);
        entry(result, || {
            let Fract {
                numerator,
                denominator,
            } = interval.discrete;
            if interval.type_ == FRMIVAL_TYPE_DISCRETE && numerator != 0 && denominator != 0 {
                Entry::Item(interval.discrete)
            } else {
                Entry::Skip
            }
        })
    }
}

impl<C: Calls> Drop for OpenNode<'_, C> {
    fn drop(&mut self) {
        if let Err(errno) = self.calls.close(self.fd) {
            tracing::debug!(errno = errno.0, "closing a listed capture device failed");
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod label {
    /// The writer's label is read from its source, as the macOS backend
    /// checks its camera's id against the Swift source (`macos/choose.rs`):
    /// the two crates share no constant.
    #[test]
    fn the_label_and_the_driver_are_the_writers() {
        let writer = include_str!("../../../garim-vcam/src/linux/take.rs");
        let label = format!("const LABEL: &str = {:?};", super::GARIM_CAMERA);
        assert!(writer.contains(&label), "garim-vcam's LABEL is not {label}");
        let driver = format!(
            "const LOOPBACK_DRIVER: &str = {:?};",
            super::LOOPBACK_DRIVER
        );
        assert!(
            writer.contains(&driver),
            "garim-vcam's driver is not {driver}"
        );
    }
}
