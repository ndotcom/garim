// SPDX-License-Identifier: GPL-3.0-or-later
//! The channel's halves, the wake and the frame signal on Windows
//! (ADR-0032), over the byte queues of one start's section and unnamed
//! auto-reset events.
//!
//! The events are hints and the memory is the truth: a wait first looks at
//! the ask, then at the queue, and only then waits, so a signal an earlier
//! wait consumed cannot strand bytes (the kernel's wait-queue idiom: check
//! the condition, then sleep). The wait is one `WaitForMultipleObjects` of
//! at most four handles: no polling and no thread for the transport.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::memory::{Direction, WinRegion};
use super::queue::{QueueReader, QueueWriter, Read, Wrote, has_bytes};
use super::spawn::ProcessWatch;
use super::sys::{self, Owned, Signalled};
use crate::process::seams::{Exited, Notify, PeerGone, Put, Receiver, Sender, Wake, Waker, Woke};

/// The sending half: the queue one way and the event that tells the peer.
/// Dropping it closes the queue and signals: the ask to the peer.
pub struct QueueSender {
    region: Arc<WinRegion>,
    direction: Direction,
    tail: u64,
    event: Arc<Owned>,
}

impl QueueSender {
    /// The sender of the queue `direction` of `region`, signalling `event`.
    pub(super) fn new(region: Arc<WinRegion>, direction: Direction, event: Arc<Owned>) -> Self {
        QueueSender {
            region,
            direction,
            tail: 0,
            event,
        }
    }
}

impl Sender for QueueSender {
    /// `PeerGone` after a failed signal is the one case in which the bytes
    /// were written: `SetEvent` on an event this side owns fails only when
    /// the handle is gone, and the channel is over then.
    fn put(&mut self, record: &[u8]) -> Put {
        let words = self.region.queue(self.direction);
        match QueueWriter::new(words, &mut self.tail).put(record) {
            Wrote::Done if sys::signal(&self.event) => Put::Done,
            Wrote::Done | Wrote::Broken => Put::PeerGone,
            Wrote::Full => Put::Full,
        }
    }
}

impl Drop for QueueSender {
    fn drop(&mut self) {
        QueueWriter::new(self.region.queue(self.direction), &mut self.tail).close();
        sys::signal(&self.event);
    }
}

/// The reading half: the queue the other way and the peer's process.
pub struct QueueReceiver {
    region: Arc<WinRegion>,
    direction: Direction,
    /// The reader's own count of bytes read, shared with the wake of the
    /// same queue (never the head word in the memory, which the peer can
    /// write); stored only by this receiver.
    head: Arc<AtomicU64>,
    peer: Arc<ProcessWatch>,
}

/// The receiving half of the queue `direction` of `region` and the wake
/// that watches it, sharing the reader's own head: the wake waits on
/// `ask` (this process's own, never shared), `incoming` (set by the peer's
/// sender), `frame` (the host's frame event; `None` in the child) and
/// `peer`, the process the writer lives in.
pub(super) fn incoming(
    region: Arc<WinRegion>,
    direction: Direction,
    peer: Arc<ProcessWatch>,
    ask: Arc<Owned>,
    incoming: Arc<Owned>,
    frame: Option<Arc<Owned>>,
) -> (QueueReceiver, EventWake) {
    let head = Arc::new(AtomicU64::new(0));
    let receiver = QueueReceiver {
        region: Arc::clone(&region),
        direction,
        head: Arc::clone(&head),
        peer: Arc::clone(&peer),
    };
    let wake = EventWake {
        ask,
        incoming,
        frame,
        peer,
        region,
        direction,
        head,
    };
    (receiver, wake)
}

impl QueueReceiver {
    fn read(&mut self, into: &mut [u8]) -> Read {
        let mut head = self.head.load(Ordering::Relaxed);
        let read = QueueReader::new(self.region.queue(self.direction), &mut head).take(into);
        self.head.store(head, Ordering::Relaxed);
        read
    }
}

impl Receiver for QueueReceiver {
    fn take(&mut self, into: &mut [u8]) -> Result<usize, PeerGone> {
        match self.read(into) {
            Read::Bytes(count) => Ok(count),
            Read::Empty if self.peer.has_exited() => {
                // The bytes written before the death are read first.
                match self.read(into) {
                    Read::Bytes(count) => Ok(count),
                    Read::Empty | Read::Closed | Read::Broken => Err(PeerGone),
                }
            }
            Read::Empty => Ok(0),
            Read::Closed | Read::Broken => Err(PeerGone),
        }
    }
}

/// What one side waits on: its own ask, the incoming queue's event, the
/// frame event (the host's only) and the peer's process. Made by
/// [`incoming`] with its receiver.
pub struct EventWake {
    ask: Arc<Owned>,
    incoming: Arc<Owned>,
    frame: Option<Arc<Owned>>,
    peer: Arc<ProcessWatch>,
    region: Arc<WinRegion>,
    direction: Direction,
    /// The receiver's own head (see [`QueueReceiver`]).
    head: Arc<AtomicU64>,
}

impl EventWake {
    fn has_bytes(&self) -> bool {
        has_bytes(
            self.region.queue(self.direction),
            self.head.load(Ordering::Relaxed),
        )
    }
}

impl Wake for EventWake {
    fn wait(&mut self, timeout: Duration) -> Woke {
        // The ask is auto-reset: one ask makes one wait return, whether it
        // was made before the wait or during it.
        if sys::wait_any(&[self.ask.raw()], Duration::ZERO) == Signalled::Index(0) {
            return Woke::Asked;
        }
        if self.has_bytes() {
            return Woke::Record;
        }
        let (ask, incoming, peer) = (self.ask.raw(), self.incoming.raw(), self.peer.raw());
        let (signalled, frame_at) = match &self.frame {
            Some(frame) => (
                sys::wait_any(&[ask, incoming, frame.raw(), peer], timeout),
                Some(2),
            ),
            None => (sys::wait_any(&[ask, incoming, peer], timeout), None),
        };
        match signalled {
            Signalled::Index(0) => Woke::Asked,
            Signalled::Index(1) => Woke::Record,
            Signalled::Index(at) if Some(at) == frame_at => Woke::Frame,
            // The peer's process: a dead peer stays signalled, so the bytes
            // it wrote are drained first, then its end is said.
            Signalled::Index(_) if self.has_bytes() => Woke::Record,
            Signalled::Index(_) | Signalled::Failed => Woke::PeerGone,
            Signalled::TimedOut => Woke::TimedOut,
        }
    }

    fn waker(&self) -> Arc<dyn Waker> {
        Arc::new(EventWaker {
            ask: Arc::clone(&self.ask),
        })
    }
}

/// The local ask of an [`EventWake`]; holds the event alive, so an ask
/// after the wake was dropped signals an event nobody waits on.
struct EventWaker {
    ask: Arc<Owned>,
}

impl Waker for EventWaker {
    fn ask(&self) {
        sys::signal(&self.ask);
    }
}

/// "A frame was published": sets the host's frame event; never blocks,
/// never allocates, at most one pending (the event is auto-reset).
pub(super) struct FrameNotify {
    frame: Arc<Owned>,
}

impl FrameNotify {
    /// The signal over the frame event the host waits on.
    pub(super) fn new(frame: Arc<Owned>) -> Self {
        FrameNotify { frame }
    }
}

impl Notify for FrameNotify {
    fn frame(&mut self) {
        // A failed signal is a host that is gone; the channel says so.
        sys::signal(&self.frame);
    }
}

#[cfg(test)]
impl EventWake {
    /// This side's own ask event, for the tests' look.
    pub(super) fn ask_event(&self) -> &Owned {
        &self.ask
    }
}

#[cfg(any(test, feature = "helper"))]
impl QueueReceiver {
    /// The peer's process, for the tests' and the helper's look.
    pub(super) fn peer(&self) -> &ProcessWatch {
        &self.peer
    }
}
