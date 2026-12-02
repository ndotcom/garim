// SPDX-License-Identifier: GPL-3.0-or-later
//! The seam between the backend and the kernel: every system call the
//! backend makes goes through [`Calls`], one typed method per V4L2 request,
//! so no raw pointer crosses it, and one for the node's published name in
//! sysfs. [`Real`] makes the calls with `libc` and
//! `uoctl`; the scripted implementation (tests only, `scripted.rs`) plays
//! answers and records every call in order, as Chromium tests its V4L2
//! capture against `fake_v4l2_impl.cc` (Chromium's
//! `media/capture/video/linux/`, behind `v4l2_capture_device.h`). The
//! arrival watcher's inotify calls are [`Inotify`]'s; its seam is
//! `arrival.rs`'s `ArrivalSystem`.
//!
//! `EINTR` is retried inside every call but `close`: on Linux the
//! descriptor is released even when `close` reports `EINTR`, so a retry
//! could close a descriptor another thread has just been given (close(2),
//! "Dealing with error returns from close()"; Chromium's
//! `base/files/scoped_file.cc` and the Rust standard library's
//! `OwnedFd::drop` do not retry it either).

use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::time::Duration;

use garim_core::CaptureTime;

use super::sys::{
    Buffer, Capability, FmtDesc, Format, FrmIvalEnum, FrmSizeEnum, RequestBuffers, StreamParm,
    VIDIOC_DQBUF, VIDIOC_ENUM_FMT, VIDIOC_ENUM_FRAMEINTERVALS, VIDIOC_ENUM_FRAMESIZES,
    VIDIOC_G_PARM, VIDIOC_QBUF, VIDIOC_QUERYBUF, VIDIOC_QUERYCAP, VIDIOC_REQBUFS, VIDIOC_S_FMT,
    VIDIOC_S_PARM, VIDIOC_STREAMOFF, VIDIOC_STREAMON, Zeroed,
};

/// An `errno` value a call failed with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Errno(pub(crate) i32);

pub(crate) type CallResult<T> = Result<T, Errno>;

/// A descriptor, closed only through [`Calls::close`]. Not an `OwnedFd`:
/// the scripted implementation hands out numbers no process owns.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Fd(pub(crate) RawFd);

impl AsRawFd for Fd {
    fn as_raw_fd(&self) -> RawFd {
        self.0
    }
}

/// The wake pipe's read end, polled beside the device. Closed with
/// [`Calls::close`] on its [`WakeRead::fd`].
#[derive(Debug)]
pub(crate) struct WakeRead(pub(crate) Fd);

impl WakeRead {
    pub(crate) fn fd(&self) -> Fd {
        self.0
    }
}

/// The wake pipe's write end; [`Calls::close_wake`] consumes it.
#[derive(Debug)]
pub(crate) struct WakeWrite(pub(crate) Fd);

/// What `poll` found; all `false` is a timeout.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) struct Ready {
    /// The device has a frame to dequeue (`POLLIN`).
    pub(crate) frame: bool,
    /// The device reported `POLLERR` or `POLLHUP`.
    pub(crate) device_error: bool,
    /// The wake pipe is readable or its write end was closed (`POLLHUP`).
    pub(crate) woken: bool,
}

/// A memory-mapped driver buffer, unmapped when dropped.
pub(crate) trait Mapping: Send {
    /// The first `len` bytes, or `None` when `len` is zero or larger than
    /// the mapped length: the one place a driver's `bytesused` becomes a
    /// slice.
    fn bytes(&self, len: u32) -> Option<&[u8]>;
}

/// The system calls of the backend. Every method returns the call's
/// `errno` on failure; `EINTR` never reaches the caller except from
/// `close` (module comment).
pub(crate) trait Calls: Send + Sync {
    type Mapping: Mapping;

    /// `open(path, O_RDWR | O_NONBLOCK | O_CLOEXEC)`: non-blocking as OBS
    /// (`plugins/linux-v4l2/v4l2-input.c`) and libwebrtc
    /// (`video_capture_v4l2.cc`) open.
    fn open(&self, path: &Path) -> CallResult<Fd>;
    fn close(&self, fd: Fd) -> CallResult<()>;
    fn query_capability(&self, fd: Fd) -> CallResult<Capability>;
    fn enum_format(&self, fd: Fd, desc: &mut FmtDesc) -> CallResult<()>;
    fn enum_frame_sizes(&self, fd: Fd, size: &mut FrmSizeEnum) -> CallResult<()>;
    fn enum_frame_intervals(&self, fd: Fd, interval: &mut FrmIvalEnum) -> CallResult<()>;
    fn set_format(&self, fd: Fd, format: &mut Format) -> CallResult<()>;
    fn get_parm(&self, fd: Fd, parm: &mut StreamParm) -> CallResult<()>;
    fn set_parm(&self, fd: Fd, parm: &mut StreamParm) -> CallResult<()>;
    fn request_buffers(&self, fd: Fd, request: &mut RequestBuffers) -> CallResult<()>;
    fn query_buffer(&self, fd: Fd, buffer: &mut Buffer) -> CallResult<()>;
    fn queue_buffer(&self, fd: Fd, buffer: &mut Buffer) -> CallResult<()>;
    fn dequeue_buffer(&self, fd: Fd, buffer: &mut Buffer) -> CallResult<()>;
    fn stream_on(&self, fd: Fd, buffer_type: u32) -> CallResult<()>;
    fn stream_off(&self, fd: Fd, buffer_type: u32) -> CallResult<()>;
    /// Maps `length` bytes of the device at `offset`, shared, read-only.
    fn mmap(&self, fd: Fd, length: u32, offset: u32) -> CallResult<Self::Mapping>;
    /// Waits for the device or the wake pipe, at most `timeout`. A negative
    /// `device` waits on the wake pipe alone: POSIX `poll` ignores an entry
    /// whose `fd` is negative and returns its `revents` as zero, so `frame`
    /// and `device_error` stay `false` (the capture thread's park).
    fn poll(&self, device: Fd, wake: &WakeRead, timeout: Duration) -> CallResult<Ready>;
    /// `pipe2(O_CLOEXEC | O_NONBLOCK)`.
    fn wake_pipe(&self) -> CallResult<(WakeRead, WakeWrite)>;
    /// Writes one byte; a full pipe already wakes, so `EAGAIN` is `Ok`.
    fn wake(&self, end: &WakeWrite) -> CallResult<()>;
    /// Closes the write end, which makes the read end report hang-up.
    fn close_wake(&self, end: WakeWrite) -> CallResult<()>;
    /// Reads the wake pipe empty, so the next `poll` waits again until a
    /// new byte or the hang-up. Never blocks: the read end is non-blocking.
    fn drain(&self, wake: &WakeRead);
    /// `CLOCK_BOOTTIME`, the capture clock on Linux (ADR-0017).
    fn now(&self) -> CaptureTime;
    /// The node's published name, as [`read_name`] reads it under
    /// `/sys/class/video4linux`; `None` when it cannot be read or is not UTF-8. Allocates: for
    /// opening a node, never for a frame.
    fn node_name(&self, node: &Path) -> Option<String>;
    /// The node's `index` among its device's nodes, as [`read_index`]
    /// reads it under `/sys/class/video4linux`; `None` when it cannot be
    /// read or parsed. Allocates: for opening a node, never for a frame.
    fn node_index(&self, node: &Path) -> Option<u32>;
}

/// Where the kernel publishes one directory per video node.
const SYSFS_VIDEO4LINUX: &str = "/sys/class/video4linux";

/// `<root>/<the node's file name>/name`; under `/sys/class/video4linux`
/// the attribute the kernel prints the device's name into (`name_show`,
/// `drivers/media/v4l2-core/v4l2-dev.c`); `None` for a path with no file
/// name. Built from the file name alone: the backend opens only the
/// `/dev/video<N>` paths its own listing returns, and the kernel names the
/// sysfs entry as the `/dev` one.
fn sysfs_name(root: &Path, node: &Path) -> Option<PathBuf> {
    Some(root.join(node.file_name()?).join("name"))
}

/// The contents of [`sysfs_name`]'s file; `None` when it cannot be read or
/// is not UTF-8. The root is a parameter so a test can read a scratch tree.
pub(super) fn read_name(root: &Path, node: &Path) -> Option<String> {
    std::fs::read_to_string(sysfs_name(root, node)?).ok()
}

/// `<root>/<the node's file name>/index` as a number: under
/// `/sys/class/video4linux` the attribute the kernel prints the node's
/// index among its device's nodes into (`index_show` and
/// `DEVICE_ATTR_RO(index)`, `drivers/media/v4l2-core/v4l2-dev.c` L46-53 at
/// v6.12), which udev's by-path name adds to tell a device's nodes apart
/// (systemd's `rules.d/60-persistent-v4l.rules` L17 at v257).
/// Built from the file name alone, as [`sysfs_name`].
pub(super) fn read_index(root: &Path, node: &Path) -> Option<u32> {
    let path = root.join(node.file_name()?).join("index");
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The calls on the running kernel.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Real;

fn last_errno() -> Errno {
    Errno(
        std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or(libc::EIO),
    )
}

/// Runs `call` until it does not fail with `EINTR`. Unbounded by design:
/// each `EINTR` is a signal delivered during the call, and a retry makes
/// progress once signals stop, as the standard library's `write_all` and
/// `read_exact` retry `Interrupted` without a bound.
fn retrying<T>(mut call: impl FnMut() -> std::io::Result<T>) -> CallResult<T> {
    loop {
        match call() {
            Ok(value) => return Ok(value),
            Err(error) => match error.raw_os_error() {
                Some(libc::EINTR) => {}
                code => return Err(Errno(code.unwrap_or(libc::EIO))),
            },
        }
    }
}

/// A libc call's `-1` as the error of `errno`.
fn checked(result: libc::c_int) -> std::io::Result<libc::c_int> {
    if result == -1 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

macro_rules! ioctl_in_out {
    ($($name:ident($ty:ty) = $request:ident;)*) => {$(
        fn $name(&self, fd: Fd, arg: &mut $ty) -> CallResult<()> {
            // SAFETY: `fd` is a V4L2 node opened by `open` (only `/dev/video*`
            // paths reach it), `arg` is a live, exclusive `#[repr(C)]` value
            // whose layout `sys.rs` asserts against the kernel header, and the
            // request encodes that type's size.
            retrying(|| unsafe { $request.ioctl(&fd, std::ptr::from_mut(arg)) }).map(|_| ())
        }
    )*};
}

impl Calls for Real {
    type Mapping = RealMapping;

    fn open(&self, path: &Path) -> CallResult<Fd> {
        let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| Errno(libc::ENOENT))?;
        let flags = libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC;
        // SAFETY: `path` is a NUL-terminated string that lives across the call.
        retrying(|| checked(unsafe { libc::open(path.as_ptr(), flags) })).map(Fd)
    }

    fn close(&self, fd: Fd) -> CallResult<()> {
        // SAFETY: the caller gives up `fd` here and never uses it again; not
        // retried on `EINTR` (module comment).
        checked(unsafe { libc::close(fd.0) })
            .map(|_| ())
            .map_err(|error| Errno(error.raw_os_error().unwrap_or(libc::EIO)))
    }

    fn query_capability(&self, fd: Fd) -> CallResult<Capability> {
        let mut capability = Capability::zeroed();
        let arg = std::ptr::from_mut(&mut capability);
        // SAFETY: as `ioctl_in_out`: a V4L2 node and a live `v4l2_capability`.
        retrying(|| unsafe { VIDIOC_QUERYCAP.ioctl(&fd, arg) })?;
        Ok(capability)
    }

    ioctl_in_out! {
        enum_format(FmtDesc) = VIDIOC_ENUM_FMT;
        enum_frame_sizes(FrmSizeEnum) = VIDIOC_ENUM_FRAMESIZES;
        enum_frame_intervals(FrmIvalEnum) = VIDIOC_ENUM_FRAMEINTERVALS;
        set_format(Format) = VIDIOC_S_FMT;
        get_parm(StreamParm) = VIDIOC_G_PARM;
        set_parm(StreamParm) = VIDIOC_S_PARM;
        request_buffers(RequestBuffers) = VIDIOC_REQBUFS;
        query_buffer(Buffer) = VIDIOC_QUERYBUF;
        queue_buffer(Buffer) = VIDIOC_QBUF;
        dequeue_buffer(Buffer) = VIDIOC_DQBUF;
    }

    fn stream_on(&self, fd: Fd, buffer_type: u32) -> CallResult<()> {
        let arg = std::ptr::from_ref(&buffer_type).cast::<i32>();
        // SAFETY: a V4L2 node; the kernel reads one `int` through `arg`, which
        // points at a live `u32` of the same size.
        retrying(|| unsafe { VIDIOC_STREAMON.ioctl(&fd, arg) }).map(|_| ())
    }

    fn stream_off(&self, fd: Fd, buffer_type: u32) -> CallResult<()> {
        let arg = std::ptr::from_ref(&buffer_type).cast::<i32>();
        // SAFETY: as `stream_on`.
        retrying(|| unsafe { VIDIOC_STREAMOFF.ioctl(&fd, arg) }).map(|_| ())
    }

    fn mmap(&self, fd: Fd, length: u32, offset: u32) -> CallResult<RealMapping> {
        let len = usize::try_from(length).map_err(|_| Errno(libc::EINVAL))?;
        if len == 0 {
            return Err(Errno(libc::EINVAL));
        }
        let offset = libc::off_t::from(offset);
        let call = || {
            // SAFETY: a fresh shared read-only mapping chosen by the kernel
            // (null hint); `fd` is a V4L2 node and `offset` the driver's
            // `m.offset` for a buffer; nothing is mapped over existing memory.
            let address = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ,
                    libc::MAP_SHARED,
                    fd.0,
                    offset,
                )
            };
            if address == libc::MAP_FAILED {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(address)
            }
        };
        let address = retrying(call)?;
        let address = NonNull::new(address.cast::<u8>()).ok_or(Errno(libc::EINVAL))?;
        Ok(RealMapping { address, len })
    }

    fn poll(&self, device: Fd, wake: &WakeRead, timeout: Duration) -> CallResult<Ready> {
        let millis = libc::c_int::try_from(timeout.as_millis()).unwrap_or(libc::c_int::MAX);
        let mut fds = [
            libc::pollfd {
                fd: device.0,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake.0.0,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // ponytail: an `EINTR` restarts the full timeout; the loop treats a
        // timeout as "wait again", so a longer wait changes nothing.
        // SAFETY: `fds` is a live array of two `pollfd`, and its length is
        // passed with it.
        retrying(|| checked(unsafe { libc::poll(fds.as_mut_ptr(), 2, millis) }))?;
        let [device, wake] = fds;
        Ok(Ready {
            frame: device.revents & libc::POLLIN != 0,
            device_error: device.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0,
            woken: wake.revents != 0,
        })
    }

    fn wake_pipe(&self) -> CallResult<(WakeRead, WakeWrite)> {
        let mut ends: [libc::c_int; 2] = [-1; 2];
        let flags = libc::O_CLOEXEC | libc::O_NONBLOCK;
        // SAFETY: `ends` is a live array of two `int`, which `pipe2` fills.
        retrying(|| checked(unsafe { libc::pipe2(ends.as_mut_ptr(), flags) }))?;
        Ok((WakeRead(Fd(ends[0])), WakeWrite(Fd(ends[1]))))
    }

    fn wake(&self, end: &WakeWrite) -> CallResult<()> {
        let byte = 1u8;
        let written = retrying(|| {
            // SAFETY: writes one byte from a live local to the pipe's write end.
            let result = unsafe { libc::write(end.0.0, std::ptr::from_ref(&byte).cast(), 1) };
            if result == -1 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
        match written {
            Err(Errno(libc::EAGAIN)) => Ok(()),
            other => other,
        }
    }

    fn close_wake(&self, end: WakeWrite) -> CallResult<()> {
        self.close(end.0)
    }

    fn drain(&self, wake: &WakeRead) {
        let mut buffer = [0u8; 64];
        loop {
            // SAFETY: reads into a live local buffer whose length is passed
            // with it, from the pipe's read end, which the capture thread
            // owns until it closes it after its last `poll`.
            let read = unsafe { libc::read(wake.0.0, buffer.as_mut_ptr().cast(), buffer.len()) };
            match usize::try_from(read) {
                Ok(read) if read == buffer.len() => {}
                Ok(_) => return,
                Err(_) if last_errno() == Errno(libc::EINTR) => {}
                // `EAGAIN`: empty. Any other error leaves bytes the next
                // `poll` reports again, which is only an empty wake.
                Err(_) => return,
            }
        }
    }

    fn node_name(&self, node: &Path) -> Option<String> {
        read_name(Path::new(SYSFS_VIDEO4LINUX), node)
    }

    fn node_index(&self, node: &Path) -> Option<u32> {
        read_index(Path::new(SYSFS_VIDEO4LINUX), node)
    }

    fn now(&self) -> CaptureTime {
        boottime_now()
    }
}

/// Now, on the clock every frame's capture time is read from (ADR-0017):
/// `CLOCK_BOOTTIME`, which counts sleep. The same reading the backend
/// stamps frames with (through `Real`), so "now minus a frame's capture
/// time" is that frame's age. Never fails (a failed read gives zero),
/// never allocates, callable from any thread.
pub fn boottime_now() -> CaptureTime {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a live, writable `timespec`. `CLOCK_BOOTTIME`
    // exists since Linux 2.6.39; on a failure `time` stays zero.
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut time) };
    let seconds = u64::try_from(time.tv_sec).unwrap_or(0);
    let nanos = u32::try_from(time.tv_nsec).unwrap_or(0);
    CaptureTime::from_duration(Duration::new(seconds, nanos))
}

/// One inotify instance, made with `IN_CLOEXEC` and without
/// `IN_NONBLOCK`, so [`Inotify::read`] blocks; closed when dropped.
#[derive(Debug)]
pub(crate) struct Inotify(OwnedFd);

impl Inotify {
    pub(crate) fn new() -> CallResult<Inotify> {
        // SAFETY: no argument is a pointer.
        let fd = retrying(|| checked(unsafe { libc::inotify_init1(libc::IN_CLOEXEC) }))?;
        // SAFETY: `fd` was just returned by the kernel and nothing else owns it.
        Ok(Inotify(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    /// `inotify_add_watch(path, mask)`: the watch descriptor.
    pub(crate) fn add_watch(&self, path: &Path, mask: u32) -> CallResult<i32> {
        let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| Errno(libc::ENOENT))?;
        let fd = self.0.as_raw_fd();
        // SAFETY: `fd` is this instance's; `path` is a NUL-terminated string
        // that lives across the call.
        retrying(|| checked(unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) }))
    }

    /// Blocks until events are queued and reads whole events into
    /// `buffer`: how many bytes.
    pub(crate) fn read(&self, buffer: &mut [u8]) -> CallResult<usize> {
        let fd = self.0.as_raw_fd();
        retrying(|| {
            // SAFETY: `buffer` is live and writable for its whole length,
            // which is passed with it.
            let read = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
            usize::try_from(read).map_err(|_| std::io::Error::last_os_error())
        })
    }
}

/// A buffer mapped by [`Real::mmap`]; `munmap` on drop.
#[derive(Debug)]
pub(crate) struct RealMapping {
    address: NonNull<u8>,
    len: usize,
}

// SAFETY: the mapping is plain shared memory owned by this value alone; no
// thread-bound state is attached to it.
unsafe impl Send for RealMapping {}

impl Mapping for RealMapping {
    fn bytes(&self, len: u32) -> Option<&[u8]> {
        let len = usize::try_from(len).ok()?;
        if len == 0 || len > self.len {
            return None;
        }
        // SAFETY: `address` starts a live mapping of `self.len` readable bytes
        // that lasts as long as `self`, and `len <= self.len`.
        Some(unsafe { std::slice::from_raw_parts(self.address.as_ptr(), len) })
    }
}

impl Drop for RealMapping {
    fn drop(&mut self) {
        // SAFETY: unmaps exactly the range `mmap` returned, once; no slice
        // from `bytes` outlives `self`.
        let result = unsafe { libc::munmap(self.address.as_ptr().cast(), self.len) };
        if result == -1 {
            tracing::warn!(errno = last_errno().0, "munmap of a capture buffer failed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linux::scripted::{Answer, Scripted};

    /// `bytes(len)` of a 64-byte mapping: zero and beyond the mapping are
    /// `None`, up to and including its length a slice of `len` bytes.
    const CASES: [(u32, Option<usize>); 5] = [
        (0, None),
        (1, Some(1)),
        (64, Some(64)),
        (65, None),
        (u32::MAX, None),
    ];

    fn check(mapping: &impl Mapping) {
        for (len, expected) in CASES {
            assert_eq!(mapping.bytes(len).map(<[u8]>::len), expected, "len {len}");
        }
    }

    #[test]
    fn the_real_mapping_bounds_bytesused_by_the_table() {
        // SAFETY: a fresh private anonymous mapping chosen by the kernel;
        // nothing is mapped over existing memory.
        let address = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                64,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        assert_ne!(address, libc::MAP_FAILED);
        let address = NonNull::new(address.cast::<u8>()).unwrap();
        // Owns the mapping from here and unmaps it when dropped.
        check(&RealMapping { address, len: 64 });
    }

    #[test]
    fn the_scripted_mapping_bounds_bytesused_by_the_same_table() {
        let calls = Scripted::new();
        calls.push(Answer::Mmap(Ok(vec![0; 64])));
        check(&calls.mmap(Fd(1), 64, 0).unwrap());
    }

    #[test]
    fn the_sysfs_path_is_built_from_the_nodes_file_name() {
        let root = Path::new(SYSFS_VIDEO4LINUX);
        let path = sysfs_name(root, Path::new("/dev/video12"));
        let expected = Path::new("/sys/class/video4linux/video12/name");
        assert_eq!(path.as_deref(), Some(expected));
        assert_eq!(sysfs_name(root, Path::new("/")), None);
    }

    #[test]
    fn eintr_is_retried_until_the_call_answers() {
        let mut interrupted = 2;
        let result = retrying(|| {
            if interrupted > 0 {
                interrupted -= 1;
                Err(std::io::Error::from_raw_os_error(libc::EINTR))
            } else {
                Ok(7)
            }
        });
        assert_eq!((result, interrupted), (Ok(7), 0));
    }

    #[test]
    fn another_errno_is_returned_at_once() {
        let mut calls = 0;
        let result: CallResult<()> = retrying(|| {
            calls += 1;
            Err(std::io::Error::from_raw_os_error(libc::EBUSY))
        });
        assert_eq!((result, calls), (Err(Errno(libc::EBUSY)), 1));
    }

    #[test]
    fn drain_empties_the_real_wake_pipe() {
        let calls = Real;
        let (read, write) = calls.wake_pipe().unwrap();
        // More bytes than one read of the drain takes.
        for _ in 0..100 {
            calls.wake(&write).unwrap();
        }
        let woken = calls.poll(Fd(-1), &read, Duration::ZERO).unwrap();
        calls.drain(&read);
        let after = calls.poll(Fd(-1), &read, Duration::ZERO).unwrap();
        calls.close_wake(write).unwrap();
        calls.close(read.fd()).unwrap();
        assert!(woken.woken);
        assert_eq!(after, Ready::default());
    }

    #[test]
    fn the_index_is_read_from_the_nodes_sysfs_entry() {
        let root = std::env::temp_dir().join(format!("garim-index-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("video3")).unwrap();
        std::fs::write(root.join("video3/index"), "1\n").unwrap();
        std::fs::create_dir_all(root.join("video4")).unwrap();
        std::fs::write(root.join("video4/index"), "x\n").unwrap();
        let found = read_index(&root, Path::new("/dev/video3"));
        let unparsed = read_index(&root, Path::new("/dev/video4"));
        let missing = read_index(&root, Path::new("/dev/video5"));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!((found, unparsed, missing), (Some(1), None, None));
    }

    #[test]
    fn capture_now_never_goes_back() {
        // Reads the real clock, unlike other tests: that reading is the whole job, and `>=` on a clock that never goes back cannot flake.
        let first = crate::capture_now();
        let second = crate::capture_now();
        assert!(second >= first);
        assert!(first.as_duration() > Duration::ZERO);
    }
}
