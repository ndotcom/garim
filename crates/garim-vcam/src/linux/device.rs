// SPDX-License-Identifier: GPL-3.0-or-later
//! The seam between the take and the kernel: [`Nodes`] finds and opens
//! device nodes, [`Node`] is one open descriptor. [`RealNodes`] makes the
//! system calls; the unit tests script both traits, which is the only way to
//! test the readings of each `errno` without a kernel.
//!
//! Invariants: no node is opened unless its sysfs `name` was just read as
//! the label; a node closes when dropped; nothing here logs a path, a
//! buffer address or a byte of a picture.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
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
    /// One `write`; the count the kernel took.
    fn write(&self, frame: &[u8]) -> Result<usize, Errno>;
}

/// Where the kernel lists video nodes, one directory per node.
const SYSFS_VIDEO4LINUX: &str = "/sys/class/video4linux";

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
        Ok(RealNode { file })
    }
}

/// An open `/dev/video<n>`.
pub(super) struct RealNode {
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

    /// The image buffer as `REQBUFS` and `QUERYBUF` describe it: one mmap
    /// buffer on the output side, which on the image's descriptor is the
    /// module's timeout buffer.
    fn image_buffer(&self) -> Result<sys::Buffer, Errno> {
        let mut request = sys::RequestBuffers::ZERO;
        request.count = 1;
        request.type_ = sys::BUF_TYPE_VIDEO_OUTPUT;
        request.memory = sys::MEMORY_MMAP;
        let arg = ptr::from_mut(&mut request);
        // SAFETY: as `format_call`, for a live, exclusive
        // `v4l2_requestbuffers`.
        retrying(|| unsafe { sys::VIDIOC_REQBUFS.ioctl(&self.file, arg) })?;
        let mut buffer = sys::Buffer::ZERO;
        buffer.type_ = sys::BUF_TYPE_VIDEO_OUTPUT;
        buffer.memory = sys::MEMORY_MMAP;
        self.buffer_call(sys::VIDIOC_QUERYBUF, &mut buffer)?;
        Ok(buffer)
    }
}

/// A shared mapping of a driver buffer, unmapped when dropped, so every
/// return after the `mmap` unmaps it.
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
        // place a mapping at address 0 unless `vm.mmap_min_addr` is 0; a
        // slice cannot start there, so such a mapping is unmapped and
        // refused rather than leaked.
        let Some(start) = NonNull::new(start.cast::<u8>()) else {
            // SAFETY: unmaps exactly the mapping just made, of which no
            // reference exists.
            let _ = unsafe { libc::munmap(start, len) };
            return Err(Errno(libc::EFAULT));
        };
        Ok(Mapping { start, len })
    }

    fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: `start` is the start of a live mapping of `len` readable
        // and writable bytes. This value holds the only user-space
        // reference to it until it is unmapped in `drop` (the kernel reads
        // the same pages, which is the point of the mapping), and the
        // returned slice borrows `self`, so it cannot outlive the mapping.
        unsafe { std::slice::from_raw_parts_mut(self.start.as_ptr(), self.len) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: unmaps exactly the mapping `new` made; no slice of it
        // outlives this value.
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
        let mut mapping = Mapping::new(&self.file, len, buffer.m.offset)?;
        let (image, padding) = mapping.bytes_mut().split_at_mut(picture.len());
        image.copy_from_slice(picture);
        padding.fill(0);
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

    fn write(&self, frame: &[u8]) -> Result<usize, Errno> {
        retrying(|| (&self.file).write(frame))
    }
}
