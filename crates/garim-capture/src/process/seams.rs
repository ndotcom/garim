// SPDX-License-Identifier: GPL-3.0-or-later
//! The seams between the neutral half of the capture process and a
//! system's backend (ADR-0032): the shared memory, the channel's
//! two halves, the wake, the frame signal and the child seen from the
//! host. A backend fills them with what its system can wait on; the
//! neutral loops in `child` (and the host's, later) use nothing else.
//!
//! These are `pub` inside the private `process` module because the public
//! `Capture` impl of a system's unit type will name the types that use
//! them (the compiler's private-interfaces check); nothing here is
//! re-exported.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use garim_core::{CaptureTime, FrameSize};

use super::policy::ReopenPolicy;
use crate::capture::{DeviceId, WhenGone};

/// The capture clock the host reads: `capture_now` in the product, a
/// hand-moved one in tests. The reopen policy's rules, the ready
/// bound and the ring's time check are all counted on it.
pub type Clock = Arc<dyn Fn() -> CaptureTime + Send + Sync>;

/// The memory both processes map, seen as words.
pub trait Region: Send + Sync + 'static {
    /// The ring's words: a sub-slice the backend designates in its mapping,
    /// 8-byte aligned, zero-filled at the start. The host's is exactly
    /// `ring::words_for(size)` long. The child's may be longer (it maps
    /// before it knows the size, so whole pages) and is at least that
    /// long: the ring's writer refuses only one that is too short.
    fn words(&self) -> &[AtomicU64];
}

/// How a [`Sender::put`] ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Put {
    /// The whole record was written.
    Done,
    /// No room for the record now; nothing was written.
    Full,
    /// The peer is gone (it dropped its receiver or its process ended);
    /// nothing was written.
    PeerGone,
}

/// The channel's end: the peer dropped its sender or its process ended
///.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PeerGone;

/// The sending half of a channel. Dropping it is the ASK to the peer.
pub trait Sender: Send + 'static {
    /// Writes all of `record` or none, never blocks, and is the only
    /// writer of its stream, so records never interleave.
    fn put(&mut self, record: &[u8]) -> Put;
}

/// The reading half of a channel.
pub trait Receiver: Send + 'static {
    /// Copies the bytes that are there into the start of `into` and says
    /// how many; never blocks; `Ok(0)` when nothing is there; `Err` at the
    /// channel's end, once the bytes before it were taken.
    fn take(&mut self, into: &mut [u8]) -> Result<usize, PeerGone>;
}

/// What ended a [`Wake::wait`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Woke {
    /// Bytes arrived on the channel this wake watches.
    Record,
    /// The peer signalled a published frame.
    Frame,
    /// This process asked, through a [`Waker`].
    Asked,
    /// The peer is gone.
    PeerGone,
    /// The timeout passed with none of the above.
    TimedOut,
}

/// Waits, without polling, for the first of: a record, a frame signal, a
/// local ask, the peer's end, the timeout.
///
/// Contract: an ask is sticky: one made before `wait` is entered, or
/// during it, makes that `wait` return [`Woke::Asked`] once; an ask on a
/// [`Waker`] whose `Wake` was dropped does nothing.
pub trait Wake: Send + 'static {
    /// Waits at most `timeout` for one of the events above.
    fn wait(&mut self, timeout: Duration) -> Woke;
    /// A handle any thread of this process uses to make `wait` return
    /// [`Woke::Asked`].
    fn waker(&self) -> Arc<dyn Waker>;
}

/// The local ask of a [`Wake`].
pub trait Waker: Send + Sync + 'static {
    /// Makes the wake's current or next `wait` return [`Woke::Asked`]; does
    /// nothing once the wake is dropped. Never blocks.
    fn ask(&self);
}

/// "A frame was published": never blocks, never allocates, at most one
/// pending. Where the wake is the channel itself (macOS) the backend
/// implements it inside its [`Sender`], behind the sender's lock, so the
/// stream keeps one writer.
pub trait Notify: Send + 'static {
    /// Signals the peer's wake.
    fn frame(&mut self);
}

/// Whether a child process has exited; shared, so that the camera, its
/// ending and the host's gate can each hold one.
pub trait Exited: Send + Sync + 'static {
    /// Whether it has exited; never blocks.
    fn has_exited(&self) -> bool;
    /// Waits at most `timeout`; true when it has exited.
    fn wait(&self, timeout: Duration) -> bool;
    /// Ends it; idempotent; never blocks.
    fn terminate(&self);
}

/// A backend could not start a child (`ProcessNotStarted` to the caller).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StartError;

/// What a backend's [`Backend::start`] hands the host for one child.
pub struct Started<B: Backend + ?Sized> {
    /// The memory the child writes its ring into.
    pub region: Arc<B::Region>,
    /// The host's sending half: dropping it asks the child to end.
    pub sender: B::Sender,
    /// The host's reading half.
    pub receiver: B::Receiver,
    /// What the host waits on for this child.
    pub wake: B::Wake,
    /// The child's process; the host wraps it once in its watch.
    pub child: Arc<dyn Exited>,
}

/// A system's way of starting capture processes, used by the host.
pub trait Backend: Send + Sync + 'static {
    /// The shared memory.
    type Region: Region;
    /// The host's sending half.
    type Sender: Sender;
    /// The host's reading half.
    type Receiver: Receiver;
    /// The host's wake.
    type Wake: Wake;

    /// Starts one child. The backend makes a fresh zero-filled region for
    /// `size` and calls `init` on its words BEFORE the child can run (the
    /// host writes the ring's header through it). Returns within a bound
    /// the backend states.
    ///
    /// `still` is the caller's question: is this start still wanted (the
    /// open not given up, the camera not closing; ADR-0032, issue #1135).
    /// A backend whose start waits for something it can leave asks it at
    /// each look of that wait (on the calling thread only, holding no lock
    /// of its own) and on a no returns an error as soon as it can leave
    /// the wait; a child it had made is terminated, not waited for, and was
    /// never handed out. A backend whose start waits on nothing need not
    /// ask. An error is `ProcessNotStarted` unless the caller knows its own
    /// question said no. The gate is marked as starting for as long as this
    /// runs: an end or a quit of the camera is felt only through `still`.
    fn start(
        &self,
        size: FrameSize,
        init: &dyn Fn(&[AtomicU64]),
        still: &dyn Fn() -> bool,
    ) -> Result<Started<Self>, StartError>;

    /// The reopen policy for one camera, made by the host's `open` with
    /// the request's device and `WhenGone`.
    fn policy(&self, device: &DeviceId, when_gone: WhenGone) -> Box<dyn ReopenPolicy>;

    /// The fixed words of a log code the backend owns (0x0100 and above;
    /// the neutral half's are below); `None` for a code it does not know.
    fn log_line(&self, code: u16) -> Option<&'static str>;
}
