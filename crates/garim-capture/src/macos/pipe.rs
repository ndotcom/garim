// SPDX-License-Identifier: GPL-3.0-or-later
//! The channel between a host and its capture child on macOS: one
//! `pipe(2)` per direction, and the wake that waits on it with `poll`
//! (ADR-0032).
//!
//! Every end made here is close-on-exec, set by `fcntl` directly after
//! `pipe` (macOS has no `pipe2`). In the instant between the two calls a
//! process the host started for anything else could inherit an end; what
//! it could then read or write is this channel's records and the 16-byte
//! spawn value, never the frame memory, which only the rendezvous hands
//! over. The host's own ends are also non-blocking. The ends meant for the
//! child are close-on-exec in the host too: a process the host started
//! for anything else must never inherit the write end of the child's pipe,
//! or the host would not see the child's end of file. The spawn hands
//! them over by `dup2`, which clears the flag on its target.
//!
//! Records are 64 bytes, far under `PIPE_BUF` (512), so one `write` puts
//! a whole record or none. SIGPIPE is ignored by the Rust runtime in every
//! binary, so a write to a pipe whose reader is gone fails with `EPIPE`.
//! On macOS a published frame is the `FramePublished` record on the
//! channel; the wake never says `Frame`.

#![cfg_attr(
    not(any(test, feature = "helper")),
    expect(
        dead_code,
        reason = "the host's side, unused until the product's capture starts children (ADR-0032)"
    )
)]

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::macos::spawn::{CHILD_READS, CHILD_WRITES};
use crate::process::child::{EXIT_CHANNEL_ENDED, Ender};
use crate::process::records::Record;
use crate::process::seams::{Notify, PeerGone, Put, Receiver, Sender, Wake, Waker, Woke};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A descriptor in an option, written in one statement: a panic
    // elsewhere leaves nothing half-done.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `errno` of the last failed call on this thread.
fn errno() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Sets close-on-exec on `fd`.
fn set_cloexec(fd: RawFd) -> io::Result<()> {
    // SAFETY: `fcntl` writes only the descriptor's flags; `fd` is a
    // descriptor this process owns, alive for the call.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Makes `fd`'s open file description non-blocking (each end of a pipe
/// has its own, so the other end is not touched).
fn set_nonblock(fd: RawFd) -> io::Result<()> {
    // SAFETY: `fcntl` reads and writes only the description's status
    // flags; `fd` is a descriptor this process owns, alive for the call.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    // SAFETY: as above.
    if flags >= 0 && unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// One pipe: its read end and its write end, both close-on-exec; each
/// non-blocking as asked.
fn pipe_ends(read_nonblock: bool, write_nonblock: bool) -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: `fds` is two writable descriptors' room, as `pipe` asks.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `pipe` succeeded, so both numbers are new descriptors that
    // nothing else in this process owns.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    set_cloexec(read.as_raw_fd())?;
    set_cloexec(write.as_raw_fd())?;
    if read_nonblock {
        set_nonblock(read.as_raw_fd())?;
    }
    if write_nonblock {
        set_nonblock(write.as_raw_fd())?;
    }
    Ok((read, write))
}

/// The sending half: the write end of one pipe.
pub(crate) struct PipeSender {
    fd: OwnedFd,
}

/// The reading half: the read end of one pipe, shared with its wake.
pub(crate) struct PipeReceiver {
    fd: Arc<OwnedFd>,
}

/// Waits on the read end of one pipe and on a self-pipe of this process
/// that the waker writes.
pub(crate) struct PipeWake {
    watched: Arc<OwnedFd>,
    /// The self-pipe's read end.
    asks: OwnedFd,
    waker: Arc<PipeWaker>,
}

/// The local ask: the self-pipe's write end, taken out when the wake is
/// dropped.
pub(crate) struct PipeWaker {
    asks: Mutex<Option<OwnedFd>>,
}

fn receiving(read: OwnedFd) -> io::Result<(PipeReceiver, PipeWake)> {
    let watched = Arc::new(read);
    let receiver = PipeReceiver {
        fd: Arc::clone(&watched),
    };
    Ok((receiver, wake_on(watched)?))
}

/// One direction with both halves in this process: its sender, and the
/// receiver with the wake that watches it.
#[cfg(test)]
pub(crate) fn channel() -> io::Result<(PipeSender, PipeReceiver, PipeWake)> {
    let (read, write) = pipe_ends(true, true)?;
    let (receiver, wake) = receiving(read)?;
    Ok((PipeSender { fd: write }, receiver, wake))
}

/// The host-to-child direction: the host's sender (non-blocking) and the
/// child's read end (blocking until the child makes it otherwise), both
/// close-on-exec. Fails when a pipe cannot be made or a flag set.
pub(crate) fn to_child() -> io::Result<(PipeSender, OwnedFd)> {
    let (read, write) = pipe_ends(false, true)?;
    Ok((PipeSender { fd: write }, read))
}

/// The child-to-host direction: the child's write end (blocking until the
/// child makes it otherwise), and the host's receiver with its wake, all
/// close-on-exec. Fails when a pipe cannot be made or a flag set.
pub(crate) fn from_child() -> io::Result<(OwnedFd, PipeReceiver, PipeWake)> {
    let (read, write) = pipe_ends(true, false)?;
    let (receiver, wake) = receiving(read)?;
    Ok((write, receiver, wake))
}

fn wake_on(watched: Arc<OwnedFd>) -> io::Result<PipeWake> {
    let (asks, ask_end) = pipe_ends(true, true)?;
    Ok(PipeWake {
        watched,
        asks,
        waker: Arc::new(PipeWaker {
            asks: Mutex::new(Some(ask_end)),
        }),
    })
}

/// Whether `fd` is an open pipe end opened for `access` (`O_RDONLY` or
/// `O_WRONLY`).
fn is_pipe_end(fd: RawFd, access: i32) -> bool {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `stat` is room for one `struct stat`; `fstat` writes it or
    // fails, and fails on a number nothing is open on.
    if unsafe { libc::fstat(fd, stat.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: `fstat` succeeded, so it wrote the whole struct.
    let mode = unsafe { stat.assume_init() }.st_mode;
    // SAFETY: reads the descriptor's status flags only.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    mode & libc::S_IFMT == libc::S_IFIFO && flags >= 0 && flags & libc::O_ACCMODE == access
}

/// Whether `read` and `write` are a pipe's read and write ends: the
/// check the child makes of what it inherited before it owns them.
pub(crate) fn check_inherited(read: RawFd, write: RawFd) -> io::Result<()> {
    if read != write && is_pipe_end(read, libc::O_RDONLY) && is_pipe_end(write, libc::O_WRONLY) {
        Ok(())
    } else {
        Err(io::Error::from(io::ErrorKind::InvalidInput))
    }
}

/// Whether the inherited ends were taken already in this process.
static TAKEN: AtomicBool = AtomicBool::new(false);

/// The child's side: takes the two ends its host handed over at
/// [`CHILD_READS`] and [`CHILD_WRITES`], once per process, after checking
/// that they are a read end and a write end of pipes, and makes them
/// close-on-exec and non-blocking. Fails when called again, or when either
/// is missing or not a pipe of that direction (a start by a program that
/// handed nothing).
///
/// # Safety
///
/// Only in a capture child, as its first use of descriptors 3 and 4,
/// which its starter handed it and nothing else in the process owns: the
/// owners made here close them when dropped.
pub(crate) unsafe fn from_inherited() -> io::Result<(PipeSender, PipeReceiver, PipeWake)> {
    check_inherited(CHILD_READS, CHILD_WRITES)?;
    if TAKEN.swap(true, Ordering::SeqCst) {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    // SAFETY: the two fixed numbers are open pipe ends (checked above);
    // the caller promises nothing else owns them, and the flag above makes
    // this the one call that takes them, so each gets exactly one owner.
    let (read, write) = unsafe {
        (
            OwnedFd::from_raw_fd(CHILD_READS),
            OwnedFd::from_raw_fd(CHILD_WRITES),
        )
    };
    for fd in [read.as_raw_fd(), write.as_raw_fd()] {
        set_cloexec(fd)?;
        set_nonblock(fd)?;
    }
    let (receiver, wake) = receiving(read)?;
    Ok((PipeSender { fd: write }, receiver, wake))
}

/// [`from_inherited`] for the test helper's roles. Refuses, touching no
/// descriptor, unless this process is the helper binary `capture-helper`
/// started in a role (its first argument begins with `--role=`): a test
/// that called a role in its own process would otherwise take 3 and 4
/// from whatever holds them there (a job server's pipe).
#[cfg(feature = "helper")]
pub(crate) fn inherited_for_helper() -> io::Result<(PipeSender, PipeReceiver, PipeWake)> {
    let helper = std::env::current_exe()
        .is_ok_and(|exe| exe.file_name().is_some_and(|name| name == "capture-helper"));
    let in_a_role = std::env::args_os()
        .nth(1)
        .is_some_and(|first| first.as_encoded_bytes().starts_with(b"--role="));
    if !(helper && in_a_role) {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    // SAFETY: the guard above: this process is the helper binary started in
    // a role, a process entry that a test or a role started through `spawn`
    // with the two ends at 3 and 4; nothing in the role's process owns them
    // before this call.
    unsafe { from_inherited() }
}

impl AsRawFd for PipeSender {
    fn as_raw_fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }
}

impl AsRawFd for PipeReceiver {
    fn as_raw_fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }
}

impl Sender for PipeSender {
    fn put(&mut self, record: &[u8]) -> Put {
        // Longer than an atomic write could go in part: never written.
        if record.len() > libc::PIPE_BUF {
            return Put::Full;
        }
        loop {
            // SAFETY: `record` is readable for its length; the descriptor
            // is owned by `self`.
            let n =
                unsafe { libc::write(self.fd.as_raw_fd(), record.as_ptr().cast(), record.len()) };
            if n >= 0 {
                // At most `PIPE_BUF` bytes to a pipe go whole or not at all.
                return Put::Done;
            }
            match errno() {
                libc::EINTR => {}
                libc::EAGAIN => return Put::Full,
                _ => return Put::PeerGone,
            }
        }
    }
}

impl Receiver for PipeReceiver {
    fn take(&mut self, into: &mut [u8]) -> Result<usize, PeerGone> {
        if into.is_empty() {
            return Ok(0);
        }
        loop {
            // SAFETY: `into` is writable for its length; the descriptor is
            // owned by `self` (shared with its wake).
            let n =
                unsafe { libc::read(self.fd.as_raw_fd(), into.as_mut_ptr().cast(), into.len()) };
            match n {
                0 => return Err(PeerGone),
                n if n > 0 => return Ok(n.unsigned_abs()),
                _ => match errno() {
                    libc::EINTR => {}
                    libc::EAGAIN => return Ok(0),
                    _ => return Err(PeerGone),
                },
            }
        }
    }
}

/// `timeout` in whole milliseconds for `poll`, rounded up so that a wait
/// of less than one never returns at once, and capped.
fn poll_millis(timeout: Duration) -> i32 {
    let millis = timeout.as_micros().div_ceil(1000);
    i32::try_from(millis).unwrap_or(i32::MAX)
}

impl PipeWake {
    /// Reads away every byte of asks there now; the self-pipe is
    /// non-blocking.
    fn drain_asks(&self) {
        let mut bytes = [0u8; 64];
        loop {
            // SAFETY: `bytes` is writable for its length; the descriptor
            // is owned by `self`.
            let n = unsafe {
                libc::read(
                    self.asks.as_raw_fd(),
                    bytes.as_mut_ptr().cast(),
                    bytes.len(),
                )
            };
            if n <= 0 && !(n < 0 && errno() == libc::EINTR) {
                return;
            }
        }
    }
}

impl Wake for PipeWake {
    fn wait(&mut self, timeout: Duration) -> Woke {
        let mut fds = [
            libc::pollfd {
                fd: self.watched.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.asks.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        loop {
            // SAFETY: `fds` is two valid entries, as the count says; both
            // descriptors are owned by `self` for the call.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, poll_millis(timeout)) };
            // A signal waits again with the whole timeout (no clock is
            // read); nothing in Garim sends a signal over and over.
            if n < 0 && errno() == libc::EINTR {
                continue;
            }
            if n < 0 {
                // A poll that fails cannot wait: the channel is lost.
                return Woke::PeerGone;
            }
            break;
        }
        let [watched, asks] = fds;
        if asks.revents & libc::POLLIN != 0 {
            self.drain_asks();
            return Woke::Asked;
        }
        if watched.revents & libc::POLLIN != 0 {
            return Woke::Record;
        }
        if watched.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
            return Woke::PeerGone;
        }
        Woke::TimedOut
    }

    fn waker(&self) -> Arc<dyn Waker> {
        self.waker.clone()
    }
}

impl Drop for PipeWake {
    fn drop(&mut self) {
        // A later ask then does nothing: the write end is closed here.
        drop(lock(&self.waker.asks).take());
    }
}

impl Waker for PipeWaker {
    fn ask(&self) {
        let asks = lock(&self.asks);
        if let Some(fd) = asks.as_ref() {
            let byte = 1u8;
            // SAFETY: one readable byte; the descriptor is held under the
            // lock, so it is not closed during the call. `EAGAIN` means an
            // ask is already pending: nothing more is needed.
            let _ = unsafe { libc::write(fd.as_raw_fd(), (&raw const byte).cast(), 1) };
        }
    }
}

/// The frame notice on macOS: the `FramePublished` record, put under the
/// lock every other record of the child takes, so the stream keeps one
/// writer.
pub(crate) struct FrameNotify<S> {
    sender: Arc<Mutex<S>>,
    ender: Ender,
}

impl<S: Sender> FrameNotify<S> {
    /// The notice over `sender`; `ender` ends the child when it cannot go,
    /// with the code already decided, or 1.
    pub(crate) fn new(sender: Arc<Mutex<S>>, ender: Ender) -> FrameNotify<S> {
        FrameNotify { sender, ender }
    }
}

impl<S: Sender> Notify for FrameNotify<S> {
    fn frame(&mut self) {
        let put = lock(&self.sender).put(&Record::FramePublished.encode());
        // A full pipe holds 1024 unread records (64 KiB, measured on
        // macOS 26.6.2 by `a_full_pipe_says_full_and_writes_nothing`): the
        // host has stopped reading. Dropping the notice would leave the ring's wake
        // word set with no record on its way, so the child ends as it does
        // for every other record on a full channel.
        if put != Put::Done {
            self.ender.end(EXIT_CHANNEL_ENDED)
        }
    }
}

/// Descriptor flags, for the tests and the helper's roles.
#[cfg(any(test, feature = "helper"))]
pub(crate) struct Flags {
    /// Read by the tests only.
    #[cfg(test)]
    pub(crate) close_on_exec: bool,
    pub(crate) non_blocking: bool,
}

/// The flags of `fd`, or `None` when nothing is open on it.
#[cfg(any(test, feature = "helper"))]
pub(crate) fn flags_of(fd: RawFd) -> Option<Flags> {
    // SAFETY: reads the descriptor's flags only.
    let (fd_flags, fl_flags) = unsafe {
        (
            libc::fcntl(fd, libc::F_GETFD),
            libc::fcntl(fd, libc::F_GETFL),
        )
    };
    (fd_flags >= 0 && fl_flags >= 0).then_some(Flags {
        #[cfg(test)]
        close_on_exec: fd_flags & libc::FD_CLOEXEC != 0,
        non_blocking: fl_flags & libc::O_NONBLOCK != 0,
    })
}

/// The wake's self-pipe read end, for the tests.
#[cfg(test)]
pub(crate) fn asks_fd(wake: &PipeWake) -> RawFd {
    wake.asks.as_raw_fd()
}

/// The waker's self-pipe write end while it holds one, for the tests.
#[cfg(test)]
pub(crate) fn waker_fd(wake: &PipeWake) -> Option<RawFd> {
    lock(&wake.waker.asks).as_ref().map(AsRawFd::as_raw_fd)
}

/// The wake's own waker, for the tests.
#[cfg(test)]
pub(crate) fn concrete_waker(wake: &PipeWake) -> Arc<PipeWaker> {
    Arc::clone(&wake.waker)
}

#[cfg(test)]
impl PipeWaker {
    /// Whether it still holds the self-pipe's write end.
    pub(crate) fn holds_its_end(&self) -> bool {
        lock(&self.asks).is_some()
    }
}

/// How many bytes wait unread in the pipe whose read end is `fd`: for the
/// helper role that shows a child left its pipe unread.
#[cfg(feature = "helper")]
pub(crate) fn bytes_waiting(fd: &OwnedFd) -> io::Result<usize> {
    let mut count: libc::c_int = 0;
    // SAFETY: `count` is a valid out-pointer for `FIONREAD`'s one int;
    // the descriptor is borrowed for the call.
    if unsafe { libc::ioctl(fd.as_raw_fd(), libc::FIONREAD, &mut count) } != 0 {
        return Err(io::Error::last_os_error());
    }
    usize::try_from(count).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))
}
