// SPDX-License-Identifier: GPL-3.0-or-later
//! The seam between the take and the kernel: [`Nodes`] finds and opens
//! device nodes, [`Node`] is one open descriptor. [`RealNodes`] makes the
//! system calls; the unit tests script both traits, which is the only way to
//! test the readings of each `errno` without a kernel. [`Creator`] and
//! [`ControlDevice`] are the same seam for creating the device (`create`),
//! [`RealCreator`] and [`RealControl`] their system calls.
//!
//! Invariants: no video node is opened unless its sysfs `name` was just
//! read as the label; a node closes when dropped; nothing here logs a path,
//! a buffer address or a byte of a picture.

use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::num::NonZeroU32;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::ptr::{self, NonNull};

use super::sys;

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
pub(super) struct RealNodes;

impl RealNodes {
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
}

/// The system, for creating Garim Camera's device; the scan and the
/// version are [`RealNodes`]'.
pub(super) struct RealCreator;

impl Creator for RealCreator {
    type Control = RealControl;

    fn labelled(&mut self, found: &mut NodeNumbers) -> Result<(), Errno> {
        RealNodes.labelled(super::take::LABEL, found)
    }

    fn module_loaded(&mut self) -> bool {
        Path::new(MODULE).try_exists().unwrap_or(true)
    }

    fn module_version(&mut self) -> Result<ModuleVersion, Errno> {
        RealNodes.module_version()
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
/// device is opened `O_CLOEXEC`. A later `Command::spawn` duplicates no
/// mapping only while `std` takes its `posix_spawn` path (not with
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

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::fd::{FromRawFd, OwnedFd};

    use super::Mapping;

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
