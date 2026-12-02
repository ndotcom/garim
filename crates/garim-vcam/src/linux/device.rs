// SPDX-License-Identifier: GPL-3.0-or-later
//! The seam between the take and the kernel: [`Nodes`] finds and opens
//! device nodes, [`Node`] is one open descriptor. [`RealNodes`] makes the
//! system calls; the unit tests script both traits, which is the only way to
//! test the readings of each `errno` without a kernel. [`Creator`] and
//! [`ControlDevice`] are the same seam for creating the device (`create`),
//! [`RealCreator`] and [`RealControl`] their system calls. [`HelperSystem`]
//! is the seam of the camera helper (`helper`), [`RealHelper`] its system
//! calls: inotify, `poll`, the keep-alive descriptor, the host's lock and
//! the spawn.
//!
//! Invariants: no video node is opened unless its sysfs `name` was just
//! read as the label (the helper's keep-alive descriptor opens the node
//! `ensure_device` named by that label); a node closes when dropped;
//! nothing here logs a path, a buffer address or a byte of a picture.

use std::ffi::{CString, OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::num::NonZeroU32;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::ptr::{self, NonNull};
use std::time::{Duration, Instant};

use super::create::{EnsureError, Ensured};
use super::sys;
use crate::camera::VirtualCamera;

/// An `errno` value a call failed with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Errno(pub(super) i32);

/// What `QUERYCAP` tells the take: the driver's and the card's names as
/// the kernel's NUL-padded fields, and the node's `device_caps`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Capabilities {
    pub(super) driver: [u8; 16],
    pub(super) card: [u8; 32],
    pub(super) capture: bool,
    pub(super) output: bool,
}

/// The fields of a single-planar format the take asks for and compares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct PixFormat {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) fourcc: u32,
    pub(super) bytes_per_line: u32,
    pub(super) size_image: u32,
}

/// One dequeued event: its id and the first `u32` of its payload, which
/// the module's usage event fills with its count.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Event {
    pub(super) kind: u32,
    pub(super) count: u32,
}

/// The numbers of the nodes found with the label: the first four, and how
/// many there were. The take needs only none, one or more than one.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct NodeNumbers {
    numbers: [u32; 4],
    found: usize,
}

impl NodeNumbers {
    pub(super) fn push(&mut self, number: u32) {
        if let Some(slot) = self.numbers.get_mut(self.found) {
            *slot = number;
        }
        self.found = self.found.saturating_add(1);
    }

    /// The only number, when exactly one was found.
    pub(super) fn single(&self) -> Option<u32> {
        (self.found == 1).then_some(self.numbers[0])
    }

    pub(super) fn found(&self) -> usize {
        self.found
    }
}

/// Finding and opening `/dev/video<n>` nodes.
pub(super) trait Nodes {
    type Node: Node;
    /// Adds to `found` the numbers of the `video<digits>` entries of
    /// `/sys/class/video4linux` whose `name`, without one trailing newline,
    /// is exactly `label`. Other entries (vbi, radio, v4l-subdev) are not
    /// looked at, and no node is opened. Allocates (start only).
    fn labelled(&mut self, label: &str, found: &mut NodeNumbers) -> Result<(), Errno>;
    /// `open(/dev/video<number>, O_RDWR | O_NONBLOCK | O_CLOEXEC)`.
    fn open(&mut self, number: u32) -> Result<Self::Node, Errno>;
    /// The loaded module's `/sys/module/v4l2loopback/version`, read into a
    /// buffer on the stack; the `errno` when it cannot be read.
    fn module_version(&mut self) -> Result<ModuleVersion, Errno>;
    /// Whether Garim's camera helper holds its "holding" lock: the lock
    /// file opened read-only (never made) and tried with a shared,
    /// non-blocking `flock`, released by closing. `false` when the file is
    /// missing, the lock was obtained, the probe failed, or the nodes were
    /// built without the lock's path (the helper's own camera).
    fn helper_holds(&mut self) -> bool;
}

/// The text of the module's `version` attribute: at most 64 bytes, less
/// one trailing newline, unfiltered; a longer file is cut at 64 bytes.
/// Only the bytes read count: equality ignores what the buffer held past
/// them, and [`fmt::Debug`] prints what [`fmt::Display`] does, which
/// escapes every byte that is not printable ASCII, so nothing unprintable
/// reaches a log.
#[derive(Clone, Copy)]
pub(super) struct ModuleVersion {
    bytes: [u8; 64],
    len: usize,
}

impl ModuleVersion {
    /// The first `len` bytes of `bytes` (at most all 64), less one
    /// trailing newline.
    pub(super) fn new(bytes: [u8; 64], len: usize) -> ModuleVersion {
        let mut len = len.min(bytes.len());
        if len > 0 && bytes[len - 1] == b'\n' {
            len -= 1;
        }
        ModuleVersion { bytes, len }
    }

    fn text(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl PartialEq for ModuleVersion {
    fn eq(&self, other: &ModuleVersion) -> bool {
        self.text() == other.text()
    }
}

impl Eq for ModuleVersion {}

impl fmt::Display for ModuleVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.text().escape_ascii())
    }
}

impl fmt::Debug for ModuleVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

/// What creating Garim Camera's device needs of the system (`create`).
pub(super) trait Creator {
    type Control: ControlDevice;
    /// The numbers of the video nodes labelled "Garim Camera"
    /// ([`Nodes::labelled`] with `take::LABEL`).
    fn labelled(&mut self, found: &mut NodeNumbers) -> Result<(), Errno>;
    /// Whether `/sys/module/v4l2loopback` exists: false only when it is
    /// known to be absent; when it cannot be told, true, and the open's own
    /// error decides.
    fn module_loaded(&mut self) -> bool;
    /// As [`Nodes::module_version`].
    fn module_version(&mut self) -> Result<ModuleVersion, Errno>;
    /// `open("/dev/v4l2loopback", O_RDWR | O_CLOEXEC)`.
    fn open_control(&mut self) -> Result<Self::Control, Errno>;
}

/// The module's control device, open. Dropping it closes it, which
/// releases the lock.
pub(super) trait ControlDevice {
    /// A non-blocking exclusive lock on the open file description:
    /// `Ok(false)` when another open file description holds a lock.
    fn try_lock(&mut self) -> Result<bool, Errno>;
    /// `V4L2LOOPBACK_CTL_ADD`; the new node's number.
    fn add(&mut self, config: &sys::LoopbackConfig) -> Result<u32, Errno>;
}

/// One open descriptor of a node; it closes when dropped.
pub(super) trait Node {
    /// `VIDIOC_QUERYCAP`.
    fn capabilities(&self) -> Result<Capabilities, Errno>;
    /// `VIDIOC_S_FMT` on the output side; the format the module granted.
    fn set_output_format(&self, asked: &PixFormat) -> Result<PixFormat, Errno>;
    /// `VIDIOC_G_FMT` on the output side.
    fn output_format(&self) -> Result<PixFormat, Errno>;
    /// `VIDIOC_ENUM_FMT` on the capture side, index 0.
    fn first_capture_format(&self) -> Result<(), Errno>;
    /// `VIDIOC_S_CTRL`.
    fn set_control(&self, id: u32, value: i32) -> Result<(), Errno>;
    /// Loads `picture` as the module's timeout image through this
    /// descriptor, which must hold the image role: one mmap buffer
    /// requested, queried, mapped, filled, unmapped and queued. One method
    /// because the take reacts the same way to any failure inside it.
    fn load_image(&self, picture: &[u8]) -> Result<(), Errno>;
    /// `VIDIOC_S_PARM` on the output side.
    fn set_interval(&self, numerator: u32, denominator: u32) -> Result<(), Errno>;
    /// `VIDIOC_SUBSCRIBE_EVENT` for `event` with `SEND_INITIAL`.
    fn subscribe(&self, event: u32) -> Result<(), Errno>;
    /// `VIDIOC_DQEVENT`; `None` when nothing is pending (`ENOENT`).
    fn next_event(&self) -> Result<Option<Event>, Errno>;
    /// `VIDIOC_REQBUFS` for [`OUTPUT_BUFFERS`] mmap buffers on the output
    /// side, then `QUERYBUF` and `mmap` of each one granted; the count
    /// granted (the module grants at most the device's own count). A grant
    /// of 0 is `Err(EINVAL)`; `EBUSY` is the module's refusal while another
    /// program has the frame memory mapped or another opener holds the
    /// output stream's buffers (`vidioc_reqbufs`). The node keeps
    /// the maps until it is dropped; on an error the maps made so far go
    /// with it. Called once per node. Allocates (take only).
    fn map_buffers(&mut self) -> Result<NonZeroU32, Errno>;
    /// Copies `picture` to the start of buffer `index` and zeros the rest of
    /// its mapped length. `Err(EINVAL)`, with nothing written, for an index
    /// not mapped or a picture longer than the buffer.
    fn fill(&self, index: u32, picture: &[u8]) -> Result<(), Errno>;
    /// `VIDIOC_QBUF` of output buffer `index`: mmap memory, `bytesused` the
    /// frame's length, timestamp zero (the module stamps it; a timestamp
    /// set once makes the module copy every later one, `vidioc_qbuf`).
    /// `Err(EINVAL)` for an index not mapped.
    fn queue(&self, index: u32) -> Result<(), Errno>;
    /// `VIDIOC_STREAMON` on the output side.
    fn start_stream(&self) -> Result<(), Errno>;
}

/// How many output buffers the writer asks for: the module's
/// `MAX_BUFFERS`. The module grants no more than the device was made with,
/// and when another opener (a reader) already owns buffers it grants their
/// count instead (`vidioc_reqbufs` L1736-1738 at v0.15.4), which can be
/// below the device's own (a reader that asked for 4 on a device of 8);
/// the buffers beyond the grant are then not written by Garim.
pub(super) const OUTPUT_BUFFERS: u32 = 32;
/// The bytes of one frame, which every queued buffer carries
/// (`bytesused`). A smaller count makes the module log a warning per frame
/// (`vidioc_qbuf`).
const FRAME_BYTES: u32 = crate::yuyv::YUYV_LEN as u32;

/// Where the kernel lists video nodes, one directory per node.
const SYSFS_VIDEO4LINUX: &str = "/sys/class/video4linux";
/// The loaded v4l2loopback module's version (ADR-0022).
const MODULE_VERSION: &str = "/sys/module/v4l2loopback/version";
/// Present while the v4l2loopback module is loaded.
const MODULE: &str = "/sys/module/v4l2loopback";
/// The module's control device (ADR-0022, "Who creates the device").
const CONTROL_DEVICE: &str = "/dev/v4l2loopback";

/// The number of a sysfs entry named `video<digits>`; `None` for every
/// other entry (vbi, radio, v4l-subdev, swradio, v4l-touch).
pub(super) fn video_number(entry: &str) -> Option<u32> {
    let digits = entry.strip_prefix("video")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Whether a sysfs `name` attribute is exactly `label`. The kernel prints
/// the attribute with one trailing newline; exactly one is stripped, so a
/// longer name, or the label with something after it, does not match.
pub(super) fn name_matches(contents: &[u8], label: &str) -> bool {
    contents.strip_suffix(b"\n").unwrap_or(contents) == label.as_bytes()
}

/// Whether a NUL-padded kernel text field holds exactly `text`.
pub(super) fn field_is(field: &[u8], text: &str) -> bool {
    let end = field
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(field.len());
    field.get(..end) == Some(text.as_bytes())
}

/// Whether a buffer of `length` bytes holds a picture of `picture` bytes.
/// The module rounds `sizeimage` up to whole pages, so the image buffer is
/// 1843200 bytes with 4 KiB pages, 1851392 with 16 KiB and 1900544 with
/// 64 KiB (`allocate_buffers`, v4l2loopback `v4l2loopback.c` at v0.15.4).
pub(super) fn image_fits(length: u32, picture: usize) -> bool {
    usize::try_from(length).is_ok_and(|length| length >= picture)
}

/// A path made on the stack, so building it allocates nothing; `std`
/// turns a path this short into a C string on the stack too.
struct StackPath {
    bytes: [u8; 64],
    len: usize,
}

impl StackPath {
    fn new(args: std::fmt::Arguments<'_>) -> Result<StackPath, Errno> {
        let mut bytes = [0; 64];
        let mut cursor = &mut bytes[..];
        cursor
            .write_fmt(args)
            .map_err(|_| Errno(libc::ENAMETOOLONG))?;
        let len = 64 - cursor.len();
        Ok(StackPath { bytes, len })
    }

    fn path(&self) -> &Path {
        Path::new(OsStr::from_bytes(&self.bytes[..self.len]))
    }
}

fn errno_of(error: &io::Error) -> Errno {
    Errno(error.raw_os_error().unwrap_or(libc::EIO))
}

/// Runs `call` until it does not fail with `EINTR`.
fn retrying<T>(mut call: impl FnMut() -> io::Result<T>) -> Result<T, Errno> {
    loop {
        match call() {
            Ok(value) => return Ok(value),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(errno_of(&error)),
        }
    }
}

/// Reads up to 64 bytes of a sysfs attribute into `buffer`; the length.
fn read_attribute(path: &Path, buffer: &mut [u8; 64]) -> Result<usize, Errno> {
    let mut file = File::open(path).map_err(|error| errno_of(&error))?;
    let mut len = 0;
    while let Some(rest) = buffer.get_mut(len..).filter(|rest| !rest.is_empty()) {
        match retrying(|| file.read(rest))? {
            0 => break,
            read => len += read,
        }
    }
    Ok(len)
}

/// The system's nodes. Used by `start` only (the take); a send never scans
/// or opens a node, so the stack-built paths below keep a scan cheap
/// rather than serving a per-frame path.
pub(super) struct RealNodes {
    /// The helper's holding lock (`crate::helper::LockPaths::holding`);
    /// `None` for the helper's own camera, which must never read its own
    /// exclusive lock as "the helper holds" (a shared try on a second open
    /// of the file is refused within one process too).
    holding_lock: Option<PathBuf>,
    /// The `errno` of the last failed probe logged, so it is logged once.
    probe_trouble: Option<Errno>,
}

impl RealNodes {
    pub(super) fn new(holding_lock: Option<PathBuf>) -> RealNodes {
        RealNodes {
            holding_lock,
            probe_trouble: None,
        }
    }

    /// Whether `video<number>`'s `name` is `label`, read into a buffer on
    /// the stack: no allocation, and no node is opened. `ENOENT` or
    /// `ENODEV` when the entry is gone.
    pub(super) fn label_is(number: u32, label: &str) -> Result<bool, Errno> {
        let path = StackPath::new(format_args!("{SYSFS_VIDEO4LINUX}/video{number}/name"))?;
        let mut contents = [0; 64];
        let len = read_attribute(path.path(), &mut contents)?;
        Ok(name_matches(&contents[..len], label))
    }
}

impl Nodes for RealNodes {
    type Node = RealNode;

    fn labelled(&mut self, label: &str, found: &mut NodeNumbers) -> Result<(), Errno> {
        let entries = match fs::read_dir(SYSFS_VIDEO4LINUX) {
            Ok(entries) => entries,
            // No video node at all: the directory exists only once the
            // kernel's video core has registered one.
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(errno_of(&error)),
        };
        for entry in entries {
            let entry = entry.map_err(|error| errno_of(&error))?;
            let Some(number) = entry.file_name().to_str().and_then(video_number) else {
                continue;
            };
            match RealNodes::label_is(number, label) {
                Ok(true) => found.push(number),
                // Removed while the directory was read.
                Ok(false) | Err(Errno(libc::ENOENT | libc::ENODEV)) => {}
                Err(errno) => return Err(errno),
            }
        }
        Ok(())
    }

    fn open(&mut self, number: u32) -> Result<RealNode, Errno> {
        let path = StackPath::new(format_args!("/dev/video{number}"))?;
        // `std` adds `O_CLOEXEC` itself.
        let file = retrying(|| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path.path())
        })?;
        Ok(RealNode {
            maps: Vec::new(),
            file,
        })
    }

    fn module_version(&mut self) -> Result<ModuleVersion, Errno> {
        let mut contents = [0; 64];
        let len = read_attribute(Path::new(MODULE_VERSION), &mut contents)?;
        Ok(ModuleVersion::new(contents, len))
    }

    /// One `open`, one `flock` and one `close`, on every pass while the
    /// host rests. `std` builds the C string of a path under 384 bytes on
    /// the stack (`run_path_with_cstr`), so such a probe allocates nothing.
    fn helper_holds(&mut self) -> bool {
        let Some(path) = &self.holding_lock else {
            return false;
        };
        match probe_lock(path) {
            Probe::Yes => true,
            Probe::No => {
                self.probe_trouble = None;
                false
            }
            Probe::Unknown(errno) => {
                if self.probe_trouble != Some(errno) {
                    tracing::info!(
                        errno = errno.0,
                        "the camera helper's lock cannot be probed; counted as not holding"
                    );
                    self.probe_trouble = Some(errno);
                }
                false
            }
        }
    }
}

/// Whether another open of `path` holds a `flock` on it: the file opened
/// read-only (never made) and tried with a shared lock, the kind of lock
/// the host and the helper hold (`std`'s `try_lock` is `flock` on Linux,
/// and `flock` and `fcntl` locks do not see each other, `flock(2)`).
/// `flock` has no probe that does not take: for the instant until the file
/// closes here an exclusive try of the lock's owner is refused, which its
/// own retries absorb. A missing file is `No`.
fn probe_lock(path: &Path) -> Probe {
    match File::open(path) {
        Ok(file) => match file.try_lock_shared() {
            Ok(()) => Probe::No,
            Err(TryLockError::WouldBlock) => Probe::Yes,
            Err(TryLockError::Error(error)) => Probe::Unknown(errno_of(&error)),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Probe::No,
        Err(error) => Probe::Unknown(errno_of(&error)),
    }
}

/// The system, for creating Garim Camera's device; the scan and the
/// version are [`RealNodes`]'.
pub(super) struct RealCreator;

impl Creator for RealCreator {
    type Control = RealControl;

    fn labelled(&mut self, found: &mut NodeNumbers) -> Result<(), Errno> {
        RealNodes::new(None).labelled(super::take::LABEL, found)
    }

    fn module_loaded(&mut self) -> bool {
        Path::new(MODULE).try_exists().unwrap_or(true)
    }

    fn module_version(&mut self) -> Result<ModuleVersion, Errno> {
        RealNodes::new(None).module_version()
    }

    fn open_control(&mut self) -> Result<RealControl, Errno> {
        // `std` adds `O_CLOEXEC` itself.
        let file = retrying(|| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(CONTROL_DEVICE)
        })?;
        Ok(RealControl { file })
    }
}

/// `/dev/v4l2loopback`, open; closing it releases the lock.
pub(super) struct RealControl {
    file: File,
}

impl ControlDevice for RealControl {
    /// `std`'s `try_lock`, which on Linux currently is
    /// `flock(LOCK_EX | LOCK_NB)`;
    /// the lock belongs to this open file description, so a second open in
    /// the same process is refused too.
    fn try_lock(&mut self) -> Result<bool, Errno> {
        match self.file.try_lock() {
            Ok(()) => Ok(true),
            Err(TryLockError::WouldBlock) => Ok(false),
            Err(TryLockError::Error(error)) => Err(errno_of(&error)),
        }
    }

    /// A number that does not fit a `u32` is `EOVERFLOW`; the module
    /// returns the new node's `vdev->num`, so it does not happen.
    fn add(&mut self, config: &sys::LoopbackConfig) -> Result<u32, Errno> {
        let arg = ptr::from_ref(config);
        // SAFETY: `self.file` is an open descriptor of the control device
        // and `arg` points at a live `v4l2_loopback_config`, whose layout
        // and the request's size are asserted in `sys`; the module copies
        // it in and keeps no pointer. Retrying on `EINTR` cannot add twice:
        // the module's only `EINTR` comes from waiting for its control
        // mutex, before anything is made (`v4l2loopback.c` at v0.15.4,
        // L3047).
        let number = retrying(|| unsafe { sys::V4L2LOOPBACK_CTL_ADD.ioctl(&self.file, arg) })?;
        u32::try_from(number).map_err(|_| Errno(libc::EOVERFLOW))
    }
}

/// An open `/dev/video<n>`.
pub(super) struct RealNode {
    /// The output buffers `map_buffers` mapped, by index. Declared before
    /// `file` so that every map is unmapped before the descriptor closes,
    /// on every path (stop, a lost device, a refused take, a panic
    /// unwinding): a map holds the open file, the module's release, which
    /// gives back the stream and frees the buffers, runs only after the
    /// last unmap (`v4l2_loopback_close`, `vm_close`), and a map that
    /// outlived the descriptor would leave the device streaming with no
    /// writer and every later take held.
    maps: Vec<Mapping>,
    file: File,
}

impl RealNode {
    fn format_call(
        &self,
        request: uoctl::Ioctl<*mut sys::Format>,
        format: &mut sys::Format,
    ) -> Result<PixFormat, Errno> {
        let arg = ptr::from_mut(format);
        // SAFETY: `self.file` is an open descriptor, `arg` points at a live
        // `v4l2_format` this call holds exclusively, whose layout and the
        // request's size are asserted in `sys`.
        retrying(|| unsafe { request.ioctl(&self.file, arg) })?;
        let pix = format.pix;
        Ok(PixFormat {
            width: pix.width,
            height: pix.height,
            fourcc: pix.pixelformat,
            bytes_per_line: pix.bytesperline,
            size_image: pix.sizeimage,
        })
    }

    fn buffer_call(
        &self,
        request: uoctl::Ioctl<*mut sys::Buffer>,
        buffer: &mut sys::Buffer,
    ) -> Result<(), Errno> {
        let arg = ptr::from_mut(buffer);
        // SAFETY: as `format_call`, for a live, exclusive `v4l2_buffer`.
        retrying(|| unsafe { request.ioctl(&self.file, arg) }).map(|_| ())
    }

    /// `REQBUFS` for `count` mmap buffers of `kind`; the count granted.
    fn request_buffers(&self, kind: u32, count: u32) -> Result<u32, Errno> {
        let mut request = sys::RequestBuffers::ZERO;
        request.count = count;
        request.type_ = kind;
        request.memory = sys::MEMORY_MMAP;
        let arg = ptr::from_mut(&mut request);
        // SAFETY: as `format_call`, for a live, exclusive
        // `v4l2_requestbuffers`.
        retrying(|| unsafe { sys::VIDIOC_REQBUFS.ioctl(&self.file, arg) })?;
        Ok(request.count)
    }

    /// Buffer `index` of `kind` as `QUERYBUF` describes it.
    fn query_buffer(&self, kind: u32, index: u32) -> Result<sys::Buffer, Errno> {
        let mut buffer = sys::Buffer::ZERO;
        buffer.index = index;
        buffer.type_ = kind;
        buffer.memory = sys::MEMORY_MMAP;
        self.buffer_call(sys::VIDIOC_QUERYBUF, &mut buffer)?;
        Ok(buffer)
    }

    /// Buffer `index` of `kind` mapped at its whole (page-rounded) length.
    fn map_buffer(&self, kind: u32, index: u32) -> Result<Mapping, Errno> {
        let buffer = self.query_buffer(kind, index)?;
        let len = usize::try_from(buffer.length).map_err(|_| Errno(libc::EINVAL))?;
        Mapping::new(&self.file, len, buffer.m.offset)
    }

    /// The mapping of buffer `index`; `EINVAL` when there is none.
    fn mapped(&self, index: u32) -> Result<&Mapping, Errno> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.maps.get(index))
            .ok_or(Errno(libc::EINVAL))
    }

    /// `STREAMON` for `kind`.
    fn stream_on(&self, kind: u32) -> Result<(), Errno> {
        let kind = libc::c_int::try_from(kind).map_err(|_| Errno(libc::EINVAL))?;
        let arg = ptr::from_ref(&kind);
        // SAFETY: as `format_call`, for a live `int` the kernel only reads.
        retrying(|| unsafe { sys::VIDIOC_STREAMON.ioctl(&self.file, arg) }).map(|_| ())
    }

    /// The image buffer as `REQBUFS` and `QUERYBUF` describe it: one mmap
    /// buffer on the output side, which on the image's descriptor is the
    /// module's timeout buffer.
    fn image_buffer(&self) -> Result<sys::Buffer, Errno> {
        self.request_buffers(sys::BUF_TYPE_VIDEO_OUTPUT, 1)?;
        self.query_buffer(sys::BUF_TYPE_VIDEO_OUTPUT, 0)
    }
}

/// A shared mapping of a driver buffer, unmapped when dropped, so every
/// return after the `mmap` unmaps it.
///
/// The module and other processes may write these pages at any time (the
/// module copies its timeout image into a frame buffer, and any opener may
/// map the frame memory), so no Rust reference to them is ever formed:
/// they are written only through raw pointers, from Garim's own buffers.
/// Between `map_buffers` and the fill the maps may hold memory the module
/// did not clear, which Garim never reads (core dumps and error-report
/// memory are switched off at start-up by `garim-app`'s `harden`, and
/// nothing here logs a byte).
/// rust-vmm's `vm-memory` states that rule for memory another party
/// writes (`src/volatile_memory.rs` L9-27 at 48373008) and `memmap2`'s
/// `MmapRaw` keeps to it for the same reason (`src/lib.rs` L1122-1130 at
/// 9f87fbc7); the `v4l` and `v4l2r` crates hand out `&mut [u8]` instead.
///
/// No `MADV_DONTFORK`: the product never forks; its one process call on
/// Linux is an `exec` at start-up, which drops every mapping, and the
/// device is opened `O_CLOEXEC`. The camera helper's start of the host
/// (`RealHelper::start_host`, while it may hold these maps) is a plain
/// `Command::spawn` with none of the options below. A `Command::spawn`
/// duplicates no mapping only while `std` takes its `posix_spawn` path (not with
/// `pre_exec`, a uid, gid, groups, chroot, or a changed `PATH` with a
/// program that is not a path: `library/std/src/sys/process/unix/unix.rs`
/// at 1f67e1b8), so whoever adds one adds `MADV_DONTFORK` to these maps
/// (as rdma-core does for memory a device uses, `libibverbs/memory.c`
/// L719-733 at 4b7b208c).
struct Mapping {
    start: NonNull<u8>,
    len: usize,
}

impl Mapping {
    fn new(file: &File, len: usize, offset: u32) -> Result<Mapping, Errno> {
        let offset = libc::off_t::from(offset);
        // SAFETY: a new shared mapping of `len` bytes of an open
        // descriptor at an offset the driver gave; the kernel picks the
        // address, so no existing memory is touched.
        let start = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                offset,
            )
        };
        if start == libc::MAP_FAILED {
            return Err(errno_of(&io::Error::last_os_error()));
        }
        // Without `MAP_FIXED` and with a null hint the kernel does not
        // place a mapping at address 0 unless `vm.mmap_min_addr` is 0;
        // `NonNull` cannot hold it, so such a mapping is unmapped and
        // refused rather than leaked.
        let Some(start) = NonNull::new(start.cast::<u8>()) else {
            // SAFETY: unmaps exactly the mapping just made, of which no
            // reference exists.
            let _ = unsafe { libc::munmap(start, len) };
            return Err(Errno(libc::EFAULT));
        };
        Ok(Mapping { start, len })
    }

    /// Copies `picture` to the start of the mapping and zeros the rest.
    /// `false`, writing nothing, when `picture` is longer than the mapping.
    fn write(&self, picture: &[u8]) -> bool {
        let Some(rest) = self.len.checked_sub(picture.len()) else {
            return false;
        };
        let start = self.start.as_ptr();
        // SAFETY: `start` is a live mapping of `len` writable bytes for as
        // long as this value lives, and `picture.len() + rest == len`, so
        // both writes stay inside it. The source is Garim's own buffer,
        // which cannot overlap a device mapping. The kernel module and other
        // processes may read and write these pages meanwhile: no reference
        // to them exists, and Garim never reads them back, so no Rust read
        // can observe a value another party changed. The copy is plain, not
        // volatile, as `vm-memory`'s own bulk copy into such memory is for
        // anything larger than a word (`copy_slice`, `src/volatile_memory.rs`
        // L1409-1427 at 48373008), though its rule at L9-27 asks for
        // volatile access. A reader that copies while this writes gets a
        // frame torn between two of Garim's pictures, never other bytes.
        unsafe {
            ptr::copy_nonoverlapping(picture.as_ptr(), start, picture.len());
            ptr::write_bytes(start.add(picture.len()), 0, rest);
        }
        true
    }

    /// Copies the start of the mapping into `out`; the count copied. Only
    /// the ignored device tests read a mapping, as a reader would.
    #[cfg(test)]
    fn read_into(&self, out: &mut [u8]) -> usize {
        let count = out.len().min(self.len);
        // SAFETY: `count` bytes from the start of a live mapping of `len`
        // readable bytes into the caller's own buffer, which cannot overlap
        // it; no reference to the mapping is formed, as in `write`.
        unsafe { ptr::copy_nonoverlapping(self.start.as_ptr(), out.as_mut_ptr(), count) };
        count
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: unmaps exactly the mapping `new` made; no reference to it
        // exists.
        let _ = unsafe { libc::munmap(self.start.as_ptr().cast(), self.len) };
    }
}

impl Node for RealNode {
    fn capabilities(&self) -> Result<Capabilities, Errno> {
        let mut capability = sys::Capability::ZERO;
        let arg = ptr::from_mut(&mut capability);
        // SAFETY: as `format_call`, for a live, exclusive `v4l2_capability`.
        retrying(|| unsafe { sys::VIDIOC_QUERYCAP.ioctl(&self.file, arg) })?;
        Ok(Capabilities {
            driver: capability.driver,
            card: capability.card,
            capture: capability.device_caps & sys::CAP_VIDEO_CAPTURE != 0,
            output: capability.device_caps & sys::CAP_VIDEO_OUTPUT != 0,
        })
    }

    fn set_output_format(&self, asked: &PixFormat) -> Result<PixFormat, Errno> {
        // Stride and image size are left zero: the module computes them
        // (`v4l2l_fill_format`), and the take compares what it grants.
        let mut format = sys::Format::ZERO;
        format.type_ = sys::BUF_TYPE_VIDEO_OUTPUT;
        format.pix.width = asked.width;
        format.pix.height = asked.height;
        format.pix.pixelformat = asked.fourcc;
        format.pix.field = sys::FIELD_NONE;
        format.pix.colorspace = sys::COLORSPACE_SMPTE170M;
        self.format_call(sys::VIDIOC_S_FMT, &mut format)
    }

    fn output_format(&self) -> Result<PixFormat, Errno> {
        let mut format = sys::Format::ZERO;
        format.type_ = sys::BUF_TYPE_VIDEO_OUTPUT;
        self.format_call(sys::VIDIOC_G_FMT, &mut format)
    }

    fn first_capture_format(&self) -> Result<(), Errno> {
        let mut description = sys::FmtDesc::ZERO;
        description.type_ = sys::BUF_TYPE_VIDEO_CAPTURE;
        let arg = ptr::from_mut(&mut description);
        // SAFETY: as `format_call`, for a live, exclusive `v4l2_fmtdesc`.
        retrying(|| unsafe { sys::VIDIOC_ENUM_FMT.ioctl(&self.file, arg) }).map(|_| ())
    }

    fn set_control(&self, id: u32, value: i32) -> Result<(), Errno> {
        let mut control = sys::Control { id, value };
        let arg = ptr::from_mut(&mut control);
        // SAFETY: as `format_call`, for a live, exclusive `v4l2_control`.
        retrying(|| unsafe { sys::VIDIOC_S_CTRL.ioctl(&self.file, arg) }).map(|_| ())
    }

    /// Refuses with `EINVAL`, before mapping, a buffer shorter than the
    /// picture. The bytes after the picture are zeroed because a reader can
    /// get them: when the timeout fires the module copies the whole
    /// buffer-sized image into a frame buffer (`get_capture_buffer`), and a
    /// reader that maps its buffers sees that buffer's page padding too;
    /// an image kept from an earlier holder may have left bytes there. A
    /// reader through `read` gets only the capture buffer's `bytesused`
    /// (the module ignores `bytesused` on the image's descriptor:
    /// `vidioc_qbuf` returns at its timeout branch). The unmap on a
    /// failed `QBUF` cannot be scripted; review and the device tests' path
    /// of success cover it.
    fn load_image(&self, picture: &[u8]) -> Result<(), Errno> {
        let mut buffer = self.image_buffer()?;
        if !image_fits(buffer.length, picture.len()) {
            return Err(Errno(libc::EINVAL));
        }
        let len = usize::try_from(buffer.length).map_err(|_| Errno(libc::EINVAL))?;
        let mapping = Mapping::new(&self.file, len, buffer.m.offset)?;
        if !mapping.write(picture) {
            return Err(Errno(libc::EINVAL));
        }
        drop(mapping);
        buffer.bytesused = buffer.length;
        self.buffer_call(sys::VIDIOC_QBUF, &mut buffer)
    }

    fn set_interval(&self, numerator: u32, denominator: u32) -> Result<(), Errno> {
        let mut parm = sys::StreamParm::ZERO;
        parm.type_ = sys::BUF_TYPE_VIDEO_OUTPUT;
        parm.output.timeperframe = sys::Fract {
            numerator,
            denominator,
        };
        let arg = ptr::from_mut(&mut parm);
        // SAFETY: as `format_call`, for a live, exclusive `v4l2_streamparm`.
        retrying(|| unsafe { sys::VIDIOC_S_PARM.ioctl(&self.file, arg) }).map(|_| ())
    }

    fn subscribe(&self, event: u32) -> Result<(), Errno> {
        let mut subscription = sys::EventSubscription::ZERO;
        subscription.type_ = event;
        subscription.flags = sys::EVENT_SUB_FL_SEND_INITIAL;
        let arg = ptr::from_ref(&subscription);
        // SAFETY: as `format_call`, for a live `v4l2_event_subscription`
        // the kernel only reads.
        retrying(|| unsafe { sys::VIDIOC_SUBSCRIBE_EVENT.ioctl(&self.file, arg) }).map(|_| ())
    }

    fn next_event(&self) -> Result<Option<Event>, Errno> {
        let mut event = sys::Event::ZERO;
        let arg = ptr::from_mut(&mut event);
        // SAFETY: as `format_call`, for a live, exclusive `v4l2_event`.
        match retrying(|| unsafe { sys::VIDIOC_DQEVENT.ioctl(&self.file, arg) }) {
            Ok(_) => Ok(Some(Event {
                kind: event.type_,
                count: event.u.count,
            })),
            Err(Errno(libc::ENOENT)) => Ok(None),
            Err(errno) => Err(errno),
        }
    }

    fn map_buffers(&mut self) -> Result<NonZeroU32, Errno> {
        let granted = self.request_buffers(sys::BUF_TYPE_VIDEO_OUTPUT, OUTPUT_BUFFERS)?;
        let granted = NonZeroU32::new(granted).ok_or(Errno(libc::EINVAL))?;
        let count = usize::try_from(granted.get()).map_err(|_| Errno(libc::EINVAL))?;
        self.maps
            .try_reserve_exact(count)
            .map_err(|_| Errno(libc::ENOMEM))?;
        for index in 0..granted.get() {
            let map = self.map_buffer(sys::BUF_TYPE_VIDEO_OUTPUT, index)?;
            self.maps.push(map);
        }
        Ok(granted)
    }

    fn fill(&self, index: u32, picture: &[u8]) -> Result<(), Errno> {
        let map = self.mapped(index)?;
        if map.write(picture) {
            Ok(())
        } else {
            Err(Errno(libc::EINVAL))
        }
    }

    fn queue(&self, index: u32) -> Result<(), Errno> {
        self.mapped(index)?;
        let mut buffer = sys::Buffer::ZERO;
        buffer.index = index;
        buffer.type_ = sys::BUF_TYPE_VIDEO_OUTPUT;
        buffer.memory = sys::MEMORY_MMAP;
        buffer.bytesused = FRAME_BYTES;
        self.buffer_call(sys::VIDIOC_QBUF, &mut buffer)
    }

    fn start_stream(&self) -> Result<(), Errno> {
        self.stream_on(sys::BUF_TYPE_VIDEO_OUTPUT)
    }
}

/// The keep-alive descriptor of the camera helper.
impl RealNode {
    /// `video<number>` opened read-only and non-blocking (`DQEVENT` then
    /// answers `ENOENT` when nothing is pending): an opener that never
    /// writes, maps or streams, which keeps the module from freeing the
    /// device's buffers and receives its usage event (measured on 0.15.0
    /// and 0.15.3: a read-only opener may subscribe and read controls).
    fn open_read_only(number: u32) -> Result<RealNode, Errno> {
        let path = StackPath::new(format_args!("/dev/video{number}"))?;
        // `std` adds `O_CLOEXEC` itself, so a started host inherits none.
        let file = retrying(|| {
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path.path())
        })?;
        Ok(RealNode {
            maps: Vec::new(),
            file,
        })
    }

    /// `VIDIOC_G_CTRL`: the control's value.
    fn control(&self, id: u32) -> Result<i32, Errno> {
        let mut control = sys::Control { id, value: 0 };
        let arg = ptr::from_mut(&mut control);
        // SAFETY: as `format_call`, for a live, exclusive `v4l2_control`.
        retrying(|| unsafe { sys::VIDIOC_G_CTRL.ioctl(&self.file, arg) })?;
        Ok(control.value)
    }
}

/// The capture side, as a camera client calls it, for the ignored device
/// tests only (`device_tests`): they need a reader that maps, queues,
/// streams and dequeues by raw calls to see what the module hands out.
#[cfg(test)]
impl RealNode {
    /// `video<number>` opened without `O_NONBLOCK`, so `DQBUF` waits.
    pub(super) fn open_blocking(number: u32) -> Result<RealNode, Errno> {
        let path = StackPath::new(format_args!("/dev/video{number}"))?;
        let file = retrying(|| OpenOptions::new().read(true).write(true).open(path.path()))?;
        Ok(RealNode {
            maps: Vec::new(),
            file,
        })
    }

    /// `REQBUFS` on the capture side for `count`, then each granted buffer
    /// mapped; the count granted.
    pub(super) fn map_capture_buffers(&mut self, count: u32) -> Result<u32, Errno> {
        let granted = self.request_buffers(sys::BUF_TYPE_VIDEO_CAPTURE, count)?;
        for index in 0..granted {
            let map = self.map_buffer(sys::BUF_TYPE_VIDEO_CAPTURE, index)?;
            self.maps.push(map);
        }
        Ok(granted)
    }

    /// `QBUF` of capture buffer `index`.
    pub(super) fn queue_capture(&self, index: u32) -> Result<(), Errno> {
        let mut buffer = sys::Buffer::ZERO;
        buffer.index = index;
        buffer.type_ = sys::BUF_TYPE_VIDEO_CAPTURE;
        buffer.memory = sys::MEMORY_MMAP;
        self.buffer_call(sys::VIDIOC_QBUF, &mut buffer)
    }

    /// `STREAMON` on the capture side.
    pub(super) fn start_capture(&self) -> Result<(), Errno> {
        self.stream_on(sys::BUF_TYPE_VIDEO_CAPTURE)
    }

    /// `DQBUF` on the capture side; the buffer's index, with the start of
    /// the buffer copied into `out`.
    pub(super) fn dequeue_capture(&self, out: &mut [u8]) -> Result<u32, Errno> {
        let mut buffer = sys::Buffer::ZERO;
        buffer.type_ = sys::BUF_TYPE_VIDEO_CAPTURE;
        buffer.memory = sys::MEMORY_MMAP;
        self.buffer_call(sys::VIDIOC_DQBUF, &mut buffer)?;
        self.mapped(buffer.index)?.read_into(out);
        Ok(buffer.index)
    }
}

// --- the camera helper's seam ----------------------------------------------

/// Why [`HelperSystem::take`] did not take the device.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Taken {
    /// Another writer holds it, or its buffers are busy.
    Held,
    /// Every other refusal of the take.
    Refused,
}

/// Whether a host runs, read from its one-instance lock (ADR-0010).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Probe {
    Yes,
    No,
    /// The lock could not be probed: the `errno`.
    Unknown(Errno),
}

/// What a try of the helper's holding lock found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum LockTry {
    /// The helper holds it now (or held it already).
    Held,
    /// Another open holds it: a host's probe, for the length of two system
    /// calls.
    WouldBlock,
    /// It could not be tried (the directory unreadable, no `flock` there):
    /// the `errno`.
    Unavailable(Errno),
}

/// What one read of the watches saw; several can be set at once.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) struct Changes {
    /// A `video*` node or the control node was made, changed, closed after
    /// writing, or removed in `/dev`.
    pub(super) dev: bool,
    /// The watched node was closed.
    pub(super) node: bool,
    /// The host's lock file was made or closed after writing.
    pub(super) host_lock: bool,
    /// The helper's autostart entry was removed, renamed away, renamed
    /// over or made, or the watch on its directory was lost: whether it
    /// exists is to be checked.
    pub(super) entry: bool,
}

impl Changes {
    const ALL: Changes = Changes {
        dev: true,
        node: true,
        host_lock: true,
        entry: true,
    };
}

/// What woke the helper.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Wake {
    /// The usage event: readers now streaming (0 or 1).
    Count(u32),
    Changed(Changes),
    /// The bound given to [`HelperSystem::wait`] has passed.
    Deadline,
    /// The node's watch or the keep-alive descriptor was lost: the
    /// `errno`, or `EIO` for an error the descriptor reported.
    WatchLost(Errno),
}

/// What the camera helper needs of the system. Nothing here decides; the
/// decisions are `helper`'s.
pub(super) trait HelperSystem {
    /// [`super::ensure_device`].
    fn ensure(&mut self) -> Result<Ensured, EnsureError>;
    /// Opens the keep-alive descriptor on node `number` (read-only,
    /// subscribed to the usage event with its initial value), places the
    /// watch on the node, and answers the initial count. Replaces an
    /// earlier watch.
    fn watch(&mut self, number: u32) -> Result<u32, Errno>;
    /// Removes the node's watch and closes the keep-alive descriptor.
    fn unwatch(&mut self);
    /// Whether `video<number>`'s sysfs entry still carries the label.
    fn labelled(&mut self, number: u32) -> bool;
    /// Whether a writer holds the device's stream: its sysfs `state`
    /// reads `capture` and `keep_format`, read on the keep-alive
    /// descriptor, is 0. Opens nothing.
    fn writer_holds(&mut self, number: u32) -> Result<bool, Errno>;
    /// Takes the device as the host's writer does and sends nothing.
    fn take(&mut self) -> Result<(), Taken>;
    /// Lets the taken device go.
    fn stop(&mut self);
    /// Takes the helper's holding lock (exclusive, non-blocking; the file
    /// made if missing). Idempotent: while it is held, `Held` with nothing
    /// opened.
    fn hold_lock(&mut self) -> LockTry;
    /// Releases the holding lock, if held.
    fn release_lock(&mut self);
    fn host_running(&mut self) -> Probe;
    /// Whether a host this helper started is still running (not yet
    /// reaped), whether or not it has taken its lock.
    fn started_host_running(&mut self) -> bool;
    fn start_host(&mut self) -> Result<(), Errno>;
    /// How many hosts this helper started have ended, since the last
    /// call, with a status other than success: an exit code other than 0,
    /// or a signal. Reaps first.
    fn failed_hosts(&mut self) -> usize;
    /// Whether the helper's autostart entry exists
    /// ([`crate::helper::entry_present`]: a failed check is "yes"); always
    /// `true` for a helper given no entry.
    fn entry_present(&mut self) -> bool;
    /// Whether the environment names a display (`WAYLAND_DISPLAY` or
    /// `DISPLAY` set and not empty), without which a host cannot open its
    /// window. Asked once, at start. An empty value counts as unset, as
    /// the app reads its own environment (`garim-app`'s `linux_env.rs`:
    /// `Found::wayland_display` is documented "an empty value counts as
    /// unset", and `decide` takes Wayland as present only for a value that
    /// is not empty; an empty `DISPLAY` is not of the local forms
    /// `display_for` accepts and is withheld). The app's check is stricter
    /// (a local display whose socket exists); this one only avoids
    /// starting a host that cannot have any display.
    fn has_display(&mut self) -> bool;
    /// Waits for the next thing, never past `until`.
    fn wait(&mut self, until: Option<Instant>) -> Wake;
    fn now(&mut self) -> Instant;
}

/// Whether a writer holds the stream, from the sysfs `state` attribute's
/// text and, only when it reads `capture`, `keep_format`. The module shows
/// `capture` while a writer streams or `keep_format` is set
/// (`attr_show_state`, v4l2loopback `v4l2loopback.c` at v0.15.4; measured
/// on 0.15.0 and 0.15.3: `output` exactly while neither); `keep_format` 1
/// is "not held", because a device another program left with it set and
/// no writer must still be taken (the take clears it).
pub(super) fn writer_holds_from(
    state: &[u8],
    keep_format: impl FnOnce() -> Result<i32, Errno>,
) -> Result<bool, Errno> {
    if !name_matches(state, "capture") {
        return Ok(false);
    }
    Ok(keep_format()? == 0)
}

/// The watch descriptors of the helper's inotify instance and the names
/// of the host's lock file and of the helper's autostart entry.
pub(super) struct Watches {
    pub(super) dev: i32,
    pub(super) node: Option<i32>,
    pub(super) dir: Option<i32>,
    pub(super) lock_name: OsString,
    /// The `autostart` directory that holds the helper's entry.
    pub(super) autostart: Option<i32>,
    pub(super) entry_name: OsString,
}

/// What one read of the inotify descriptor said.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) struct WatchRead {
    pub(super) changes: Changes,
    /// The kernel dropped the node's watch (`IN_IGNORED`, or the node was
    /// deleted).
    pub(super) node_lost: bool,
    /// The kernel dropped the configuration directory's watch.
    pub(super) dir_lost: bool,
    /// The kernel dropped the watch on `/dev`.
    pub(super) dev_lost: bool,
    /// The watch on the `autostart` directory was dropped, or the
    /// directory moved.
    pub(super) autostart_lost: bool,
}

/// The size of `struct inotify_event` before its name (16, asserted in
/// `sys`).
const INOTIFY_HEADER: usize = size_of::<libc::inotify_event>();

impl Watches {
    /// The events in `bytes`, whole `inotify_event` records as `read`
    /// returns them; a truncated record at the end is ignored.
    pub(super) fn read(&self, bytes: &[u8]) -> WatchRead {
        let mut seen = WatchRead::default();
        let mut rest = bytes;
        while let Some((header, after)) = rest.split_first_chunk::<INOTIFY_HEADER>() {
            let word = |at: usize| [header[at], header[at + 1], header[at + 2], header[at + 3]];
            let wd = i32::from_ne_bytes(word(0));
            let mask = u32::from_ne_bytes(word(4));
            let len = usize::try_from(u32::from_ne_bytes(word(12))).unwrap_or(usize::MAX);
            let Some((name, next)) = after.split_at_checked(len) else {
                break;
            };
            let end = name
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(name.len());
            self.note(&mut seen, wd, mask, &name[..end]);
            rest = next;
        }
        seen
    }

    fn note(&self, seen: &mut WatchRead, wd: i32, mask: u32, name: &[u8]) {
        let lost = mask & sys::IN_IGNORED != 0;
        if mask & sys::IN_Q_OVERFLOW != 0 {
            // A lost event may have been the directory's removal or
            // rename: its watch is placed again (on the same directory the
            // kernel answers the same descriptor).
            seen.changes = Changes::ALL;
            seen.dir_lost = true;
            seen.autostart_lost = true;
        } else if self.node == Some(wd) {
            seen.node_lost |= lost || mask & sys::IN_DELETE_SELF != 0;
            seen.changes.node = true;
        } else if self.dir == Some(wd) {
            // A renamed directory keeps its watch and gives no
            // `IN_IGNORED`, so its move is a loss too.
            let gone = lost || mask & (sys::IN_MOVE_SELF | sys::IN_DELETE_SELF) != 0;
            seen.dir_lost |= gone;
            seen.changes.host_lock |= gone || name == self.lock_name.as_bytes();
        } else if self.autostart == Some(wd) {
            // Only the entry's own events, or the directory's loss, call for
            // a check; whether it exists then decides, as systemd's path
            // units treat an event only as a wake (`src/core/path.c` at
            // v257, L201-211) and gpg-agent filters its socket's directory
            // by name (`common/sysutils.c` at gnupg-2.4.7, L1725-1765).
            let gone = lost || mask & (sys::IN_MOVE_SELF | sys::IN_DELETE_SELF) != 0;
            seen.autostart_lost |= gone;
            seen.changes.entry |=
                gone || (name == self.entry_name.as_bytes() && mask & ENTRY_EVENTS != 0);
        } else if self.dev == wd {
            seen.dev_lost |= lost;
            seen.changes.dev |= lost || name.starts_with(b"video") || name == b"v4l2loopback";
        }
    }
}

/// What the helper watches in `/dev`: a node made, its group or mode set
/// (udev's rule), a close after writing (another creator's control node),
/// a node removed.
const DEV_EVENTS: u32 = sys::IN_CREATE | sys::IN_ATTRIB | sys::IN_DELETE | sys::IN_CLOSE_WRITE;
/// On the node: closes only (an open changes nothing the helper reads).
const NODE_EVENTS: u32 = sys::IN_CLOSE_WRITE | sys::IN_CLOSE_NOWRITE | sys::IN_DELETE_SELF;
/// In the configuration directory: the host's lock made, or closed by a
/// host that opened it for writing (its exit or death). The helper's own
/// read-only probe closes it without writing, which is not watched. And
/// the directory itself moved or removed, to watch the path again.
const DIR_EVENTS: u32 =
    sys::IN_CREATE | sys::IN_CLOSE_WRITE | sys::IN_MOVE_SELF | sys::IN_DELETE_SELF;
/// In the `autostart` directory: the helper's entry removed, renamed away,
/// renamed over (the host's own rewrite) or made; and the directory itself
/// moved or removed, to watch the path again.
const AUTOSTART_EVENTS: u32 = ENTRY_EVENTS | sys::IN_MOVE_SELF | sys::IN_DELETE_SELF;
/// The events that name the entry.
const ENTRY_EVENTS: u32 = sys::IN_DELETE | sys::IN_MOVED_FROM | sys::IN_MOVED_TO | sys::IN_CREATE;
/// The most usage events read per wake (see `EVENTS_PER_SEND` in `mod`).
const EVENTS_PER_WAKE: usize = 4;

fn last_errno() -> Errno {
    errno_of(&io::Error::last_os_error())
}

/// A new inotify instance, close-on-exec and non-blocking.
fn inotify_init() -> Result<File, Errno> {
    // SAFETY: no pointer is passed; the call makes a new descriptor.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
    if fd < 0 {
        return Err(last_errno());
    }
    // SAFETY: `fd` was just returned by `inotify_init1` and nothing else
    // owns it.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
}

/// `inotify_add_watch` of `path` for `mask`; the watch descriptor.
fn add_watch(inotify: &File, path: &Path, mask: u32) -> Result<i32, Errno> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| Errno(libc::EINVAL))?;
    // SAFETY: `inotify` is an open inotify descriptor and `path` a live C
    // string the kernel only reads.
    let wd = unsafe { libc::inotify_add_watch(inotify.as_raw_fd(), path.as_ptr(), mask) };
    if wd < 0 { Err(last_errno()) } else { Ok(wd) }
}

fn remove_watch(inotify: &File, wd: i32) {
    // SAFETY: no pointer; a watch already gone answers `EINVAL`, ignored.
    let _ = unsafe { libc::inotify_rm_watch(inotify.as_raw_fd(), wd) };
}

/// `poll` of the inotify descriptor for input and of the keep-alive
/// descriptor, when there is one, for the usage event (`POLLPRI`); the
/// `revents` of each. `timeout` in milliseconds, -1 for none.
fn poll(inotify: &File, keep_alive: Option<&File>, timeout: i32) -> Result<(i16, i16), Errno> {
    let entry = |file: &File, events| libc::pollfd {
        fd: file.as_raw_fd(),
        events,
        revents: 0,
    };
    let mut fds = [entry(inotify, libc::POLLIN), entry(inotify, 0)];
    let mut count: libc::nfds_t = 1;
    if let Some(file) = keep_alive {
        fds[1] = entry(file, libc::POLLPRI);
        count = 2;
    }
    // SAFETY: `fds` is a live array of at least `count` `pollfd`s, each
    // naming an open descriptor; the kernel writes only their `revents`.
    let ready = unsafe { libc::poll(fds.as_mut_ptr(), count, timeout) };
    if ready < 0 {
        return Err(last_errno());
    }
    Ok((fds[0].revents, if count == 2 { fds[1].revents } else { 0 }))
}

/// Milliseconds from now until `until`, rounded up so a wake is never
/// early; -1 for no bound.
fn timeout_ms(until: Option<Instant>) -> i32 {
    let Some(until) = until else {
        return -1;
    };
    let left = until.saturating_duration_since(Instant::now());
    let ms = left
        .as_nanos()
        .div_ceil(Duration::from_millis(1).as_nanos());
    i32::try_from(ms).unwrap_or(i32::MAX)
}

/// The newest usage count pending on `node` (0 or 1, as the transport
/// reads it), or `None` when no usage event was pending.
fn newest_count(node: &RealNode) -> Option<u32> {
    let mut newest = None;
    for _ in 0..EVENTS_PER_WAKE {
        match node.next_event() {
            Ok(Some(event))
                if event.kind == sys::USAGE_UPSTREAM || event.kind == sys::USAGE_UBUNTU =>
            {
                newest = Some(u32::from(event.count != 0));
            }
            Ok(Some(_)) => {}
            Ok(None) => break,
            Err(errno) => {
                tracing::trace!(errno = errno.0, "reading the usage event failed");
                break;
            }
        }
    }
    newest
}

/// Subscribes `node` to the usage event under either id; `EINVAL` when the
/// module knows neither (as the take's `listen`).
fn subscribe_usage(node: &RealNode) -> Result<(), Errno> {
    let mut subscribed = false;
    for event in [sys::USAGE_UPSTREAM, sys::USAGE_UBUNTU] {
        match node.subscribe(event) {
            Ok(()) => subscribed = true,
            Err(Errno(libc::EINVAL)) => {}
            Err(errno) => return Err(errno),
        }
    }
    if subscribed {
        Ok(())
    } else {
        Err(Errno(libc::EINVAL))
    }
}

/// The helper's holding lock: the open file while it is held; closing it
/// releases the lock.
pub(super) struct HoldingLock {
    path: PathBuf,
    file: Option<File>,
}

impl HoldingLock {
    pub(super) fn new(path: PathBuf) -> HoldingLock {
        HoldingLock { path, file: None }
    }

    /// The file opened (made if missing, never truncated: it is empty and
    /// stays so, as the instance locks are) and locked exclusively without
    /// blocking. While held, `Held` with nothing opened: a second open
    /// would meet this one's own lock and read as contention for ever.
    pub(super) fn hold(&mut self) -> LockTry {
        if self.file.is_some() {
            return LockTry::Held;
        }
        let opened = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&self.path);
        let file = match opened {
            Ok(file) => file,
            Err(error) => return LockTry::Unavailable(errno_of(&error)),
        };
        match file.try_lock() {
            Ok(()) => {
                self.file = Some(file);
                LockTry::Held
            }
            Err(TryLockError::WouldBlock) => LockTry::WouldBlock,
            Err(TryLockError::Error(error)) => LockTry::Unavailable(errno_of(&error)),
        }
    }

    pub(super) fn release(&mut self) {
        self.file = None;
    }
}

/// The system of the camera helper. Every descriptor is opened
/// close-on-exec, so a started host inherits none of them.
pub(super) struct RealHelper {
    /// The one camera the helper takes the device with for its whole life,
    /// so its own dedupe of log lines works.
    camera: super::LoopbackCamera,
    inotify: File,
    watches: Watches,
    /// The directory of the host's lock, to watch it again.
    lock_dir: PathBuf,
    host_lock: PathBuf,
    holding: HoldingLock,
    keep_alive: Option<RealNode>,
    host: Vec<OsString>,
    /// Started hosts not yet reaped.
    children: Vec<Child>,
    /// How many reaped hosts failed, until [`HelperSystem::failed_hosts`]
    /// takes the count.
    failed: usize,
    /// The helper's autostart entry, if it was started by one.
    entry: Option<PathBuf>,
    /// The kind of the last failed check of the entry, as warned.
    said_entry: Option<io::ErrorKind>,
}

impl RealHelper {
    /// Watches `/dev` and the directory of `host_lock`, which must exist.
    /// Only a failed inotify instance or watch on `/dev` is an error: a
    /// directory that cannot be watched leaves the host's lock probed at
    /// every evaluation and the host's writer still waking the helper, with
    /// one warning. PipeWire's V4L2 monitor does the same: a failed
    /// `inotify_init1` ends its monitor, a failed watch leaves that one node
    /// unwatched (`spa/plugins/v4l2/v4l2-udev.c` at b7779e8, L485-486 and
    /// L608-609; L102 and L107).
    ///
    /// With `entry`, its directory is watched too (never made: the host
    /// makes it when it writes the entry); a watch that fails is warned and
    /// leaves the entry checked before each start of a host.
    pub(super) fn new(
        camera: super::LoopbackCamera,
        host: Vec<OsString>,
        host_lock: PathBuf,
        holding_lock: PathBuf,
        entry: Option<PathBuf>,
    ) -> Result<RealHelper, Errno> {
        let (Some(lock_dir), Some(lock_name)) = (host_lock.parent(), host_lock.file_name()) else {
            return Err(Errno(libc::EINVAL));
        };
        let lock_dir = lock_dir.to_path_buf();
        let inotify = inotify_init()?;
        let dev = add_watch(&inotify, Path::new("/dev"), DEV_EVENTS)?;
        let dir = add_watch(&inotify, &lock_dir, DIR_EVENTS)
            .inspect_err(|errno| {
                tracing::warn!(
                    errno = errno.0,
                    "the configuration directory cannot be watched; the host's lock is still probed"
                );
            })
            .ok();
        let entry_name = entry
            .as_deref()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_os_string();
        let autostart = entry
            .as_deref()
            .and_then(Path::parent)
            .and_then(|dir| watch_autostart(&inotify, dir));
        Ok(RealHelper {
            camera,
            watches: Watches {
                dev,
                node: None,
                dir,
                lock_name: lock_name.to_os_string(),
                autostart,
                entry_name,
            },
            inotify,
            lock_dir,
            host_lock,
            holding: HoldingLock::new(holding_lock),
            keep_alive: None,
            host,
            children: Vec::new(),
            failed: 0,
            entry,
            said_entry: None,
        })
    }

    /// Reaps the started hosts that have ended, counting those that
    /// failed.
    fn reap(&mut self) {
        let failed = &mut self.failed;
        self.children.retain_mut(|child| match child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                tracing::info!(code = status.code(), "a started host ended");
                if ended_failed(status) {
                    *failed += 1;
                }
                false
            }
            Err(error) => {
                tracing::debug!(
                    errno = errno_of(&error).0,
                    "waiting for a started host failed"
                );
                false
            }
        });
    }

    /// Everything pending on the inotify descriptor; the watches the kernel
    /// dropped on `/dev` and on the configuration directory are made again
    /// here (the directory first), and the node's is answered as lost.
    fn read_watches(&mut self) -> Option<Wake> {
        let mut seen = WatchRead::default();
        let mut buffer = [0u8; 4096];
        loop {
            match (&self.inotify).read(&mut buffer) {
                Ok(0) => break,
                Ok(len) => {
                    let read = self.watches.read(&buffer[..len]);
                    seen.changes.dev |= read.changes.dev;
                    seen.changes.node |= read.changes.node;
                    seen.changes.host_lock |= read.changes.host_lock;
                    seen.node_lost |= read.node_lost;
                    seen.dir_lost |= read.dir_lost;
                    seen.dev_lost |= read.dev_lost;
                    seen.changes.entry |= read.changes.entry;
                    seen.autostart_lost |= read.autostart_lost;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        self.watch_again(seen);
        if seen.node_lost {
            return Some(Wake::WatchLost(Errno(libc::ENODEV)));
        }
        (seen.changes != Changes::default()).then_some(Wake::Changed(seen.changes))
    }

    fn watch_again(&mut self, seen: WatchRead) {
        if seen.dev_lost {
            match add_watch(&self.inotify, Path::new("/dev"), DEV_EVENTS) {
                Ok(wd) => self.watches.dev = wd,
                Err(errno) => tracing::warn!(errno = errno.0, "watching /dev again failed"),
            }
        }
        if seen.dir_lost {
            // A moved directory keeps its old watch; it goes first.
            if let Some(old) = self.watches.dir.take() {
                remove_watch(&self.inotify, old);
            }
            let made = fs::create_dir_all(&self.lock_dir).map_err(|error| errno_of(&error));
            match made.and_then(|()| add_watch(&self.inotify, &self.lock_dir, DIR_EVENTS)) {
                Ok(wd) => self.watches.dir = Some(wd),
                Err(errno) => tracing::warn!(
                    errno = errno.0,
                    "watching the configuration directory again failed"
                ),
            }
        }
        if seen.autostart_lost {
            if let Some(old) = self.watches.autostart.take() {
                remove_watch(&self.inotify, old);
            }
            if let Some(dir) = self.entry.as_deref().and_then(Path::parent) {
                self.watches.autostart = watch_autostart(&self.inotify, dir);
            }
        }
    }
}

/// The watch on the `autostart` directory `dir`, which is never made here;
/// a failure is warned and leaves none.
fn watch_autostart(inotify: &File, dir: &Path) -> Option<i32> {
    add_watch(inotify, dir, AUTOSTART_EVENTS)
        .inspect_err(|errno| {
            tracing::warn!(
                errno = errno.0,
                "the autostart directory cannot be watched; the entry is checked before each start of a host"
            );
        })
        .ok()
}

/// Whether a reaped host failed: an exit code other than 0, or a signal.
/// An exit 0 (the host's "already running", `garim-app`'s `start.rs`) is
/// not a failure.
fn ended_failed(status: ExitStatus) -> bool {
    !status.success()
}

impl HelperSystem for RealHelper {
    fn ensure(&mut self) -> Result<Ensured, EnsureError> {
        super::ensure_device()
    }

    fn watch(&mut self, number: u32) -> Result<u32, Errno> {
        self.unwatch();
        let node = RealNode::open_read_only(number)?;
        subscribe_usage(&node)?;
        let path = StackPath::new(format_args!("/dev/video{number}"))?;
        self.watches.node = Some(add_watch(&self.inotify, path.path(), NODE_EVENTS)?);
        let count = newest_count(&node).unwrap_or(0);
        self.keep_alive = Some(node);
        Ok(count)
    }

    fn unwatch(&mut self) {
        if let Some(wd) = self.watches.node.take() {
            remove_watch(&self.inotify, wd);
        }
        self.keep_alive = None;
    }

    fn labelled(&mut self, number: u32) -> bool {
        RealNodes::label_is(number, super::take::LABEL).unwrap_or(false)
    }

    fn writer_holds(&mut self, number: u32) -> Result<bool, Errno> {
        let path = StackPath::new(format_args!("{SYSFS_VIDEO4LINUX}/video{number}/state"))?;
        let mut contents = [0; 64];
        let len = read_attribute(path.path(), &mut contents)?;
        let keep_alive = self.keep_alive.as_ref().ok_or(Errno(libc::EBADF))?;
        writer_holds_from(&contents[..len], || {
            keep_alive.control(sys::CID_KEEP_FORMAT)
        })
    }

    fn take(&mut self) -> Result<(), Taken> {
        match self.camera.start() {
            Ok(()) => Ok(()),
            Err(_) if self.camera.held() => Err(Taken::Held),
            Err(_) => Err(Taken::Refused),
        }
    }

    fn stop(&mut self) {
        self.camera.stop();
    }

    fn hold_lock(&mut self) -> LockTry {
        self.holding.hold()
    }

    fn release_lock(&mut self) {
        self.holding.release();
    }

    /// [`probe_lock`] on the host's lock: a host's exclusive try is refused
    /// for the instant of the probe, which its own retries absorb.
    fn host_running(&mut self) -> Probe {
        probe_lock(&self.host_lock)
    }

    fn started_host_running(&mut self) -> bool {
        self.reap();
        !self.children.is_empty()
    }

    /// Standard input and output null, standard error inherited, so the
    /// host's log lines reach the journal with the helper's.
    fn start_host(&mut self) -> Result<(), Errno> {
        let Some((program, args)) = self.host.split_first() else {
            return Err(Errno(libc::EINVAL));
        };
        let child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| errno_of(&error))?;
        self.children.push(child);
        Ok(())
    }

    fn failed_hosts(&mut self) -> usize {
        self.reap();
        std::mem::take(&mut self.failed)
    }

    fn entry_present(&mut self) -> bool {
        crate::helper::entry_present_of(self.entry.as_deref(), &mut self.said_entry)
    }

    fn has_display(&mut self) -> bool {
        let named = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        named("WAYLAND_DISPLAY") || named("DISPLAY")
    }

    fn wait(&mut self, until: Option<Instant>) -> Wake {
        loop {
            self.reap();
            let keep_alive = self.keep_alive.as_ref().map(|node| &node.file);
            let (watches, node) = match poll(&self.inotify, keep_alive, timeout_ms(until)) {
                Ok(ready) => ready,
                Err(Errno(libc::EINTR)) => continue,
                Err(errno) => {
                    // No descriptor can be waited on when the wait itself
                    // fails, so the bound is slept out: a `poll` that keeps
                    // failing then costs one wake per bound, not a spin.
                    if let Some(left) =
                        until.map(|until| until.saturating_duration_since(Instant::now()))
                    {
                        std::thread::sleep(left);
                    }
                    return Wake::WatchLost(errno);
                }
            };
            if node & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                return Wake::WatchLost(Errno(libc::EIO));
            }
            if node & libc::POLLPRI != 0
                && let Some(count) = self.keep_alive.as_ref().and_then(newest_count)
            {
                return Wake::Count(count);
            }
            if watches != 0
                && let Some(wake) = self.read_watches()
            {
                return wake;
            }
            if until.is_some_and(|until| Instant::now() >= until) {
                return Wake::Deadline;
            }
        }
    }

    fn now(&mut self) -> Instant {
        Instant::now()
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::fd::{FromRawFd, OwnedFd};

    use super::{HoldingLock, LockTry, Mapping, Nodes, RealNodes, ended_failed};

    /// A fresh directory under the system's temporary directory, removed
    /// when dropped.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path =
                std::env::temp_dir().join(format!("garim-lock-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Scratch(path)
        }

        fn lock(&self) -> std::path::PathBuf {
            self.0.join("garim-camera-holding.lock")
        }

        /// The lock file made and held exclusively, as the helper holds it.
        fn held(&self) -> File {
            let file = File::create(self.lock()).unwrap();
            file.try_lock().unwrap();
            file
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_free_probe_leaves_no_lock() {
        let scratch = Scratch::new("free");
        File::create(scratch.lock()).unwrap();
        assert!(!RealNodes::new(Some(scratch.lock())).helper_holds());
        let other = File::open(scratch.lock()).unwrap();
        assert!(other.try_lock().is_ok(), "the probe's lock outlived it");
    }

    #[test]
    fn a_held_lock_reads_as_the_helper_holding() {
        let scratch = Scratch::new("held");
        let _helper = scratch.held();
        let mut nodes = RealNodes::new(Some(scratch.lock()));
        assert!(nodes.helper_holds());
        assert!(nodes.helper_holds(), "a probe changes nothing");
    }

    #[test]
    fn a_missing_lock_file_reads_as_not_holding() {
        let scratch = Scratch::new("missing");
        assert!(!RealNodes::new(Some(scratch.lock())).helper_holds());
        assert!(!scratch.lock().exists(), "the probe made the file");
    }

    #[test]
    fn a_probe_that_fails_reads_as_not_holding() {
        let scratch = Scratch::new("failing");
        File::create(scratch.lock()).unwrap();
        // A path through a file: `ENOTDIR`.
        let below_a_file = scratch.lock().join("lock");
        assert!(!RealNodes::new(Some(below_a_file)).helper_holds());
    }

    #[test]
    fn a_camera_without_a_holding_lock_never_reads_the_helper_as_holding() {
        let scratch = Scratch::new("none");
        let _helper = scratch.held();
        assert!(!RealNodes::new(None).helper_holds());
    }

    /// A host killed by a signal failed as much as one that exited non-zero;
    /// an exit 0 did not fail (wait statuses as `waitpid` gives them).
    #[test]
    fn a_host_ended_by_a_signal_counts_as_failed() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::ExitStatus;
        assert!(ended_failed(ExitStatus::from_raw(libc::SIGKILL)));
        assert!(ended_failed(ExitStatus::from_raw(libc::SIGSEGV)));
        assert!(ended_failed(ExitStatus::from_raw(1 << 8)));
        assert!(!ended_failed(ExitStatus::from_raw(0)));
    }

    #[test]
    fn hold_lock_twice_is_held_not_contended() {
        let scratch = Scratch::new("twice");
        let mut lock = HoldingLock::new(scratch.lock());
        assert_eq!(lock.hold(), LockTry::Held);
        assert_eq!(lock.hold(), LockTry::Held);
        assert!(RealNodes::new(Some(scratch.lock())).helper_holds());
        lock.release();
        assert!(!RealNodes::new(Some(scratch.lock())).helper_holds());
    }

    #[test]
    fn a_holding_lock_another_open_holds_is_contended() {
        let scratch = Scratch::new("contended");
        let probe = File::create(scratch.lock()).unwrap();
        probe.try_lock_shared().unwrap();
        assert_eq!(HoldingLock::new(scratch.lock()).hold(), LockTry::WouldBlock);
    }

    /// An anonymous memory file of `len` bytes of 0xFF, standing in for a
    /// driver buffer.
    fn memory_file(len: usize) -> File {
        // SAFETY: a C string literal and no flags; the call creates a new
        // descriptor and touches no memory of ours.
        let fd = unsafe { libc::memfd_create(c"garim-mapping-test".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(fd >= 0, "memfd_create failed");
        // SAFETY: `fd` was just returned by `memfd_create` and nothing else
        // owns it.
        let mut file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        file.write_all(&vec![0xFF; len]).unwrap();
        file
    }

    fn contents(file: &mut File) -> Vec<u8> {
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.read_to_end(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn the_picture_goes_to_the_start_and_the_tail_after_the_picture_is_zeroed() {
        let mut file = memory_file(8192);
        let mapping = Mapping::new(&file, 8192, 0).unwrap();
        let picture: Vec<u8> = (0..5000).map(|byte| (byte % 251) as u8).collect();
        assert!(mapping.write(&picture));
        drop(mapping);
        let bytes = contents(&mut file);
        assert_eq!(bytes[..5000], picture[..]);
        assert!(bytes[5000..].iter().all(|&byte| byte == 0), "the tail");
    }

    #[test]
    fn a_picture_longer_than_the_mapping_writes_nothing() {
        let mut file = memory_file(4096);
        let mapping = Mapping::new(&file, 4096, 0).unwrap();
        assert!(!mapping.write(&[1; 4097]));
        drop(mapping);
        assert!(contents(&mut file).iter().all(|&byte| byte == 0xFF));
    }
}
