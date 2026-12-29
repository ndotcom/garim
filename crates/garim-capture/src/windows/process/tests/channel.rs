// SPDX-License-Identifier: GPL-3.0-or-later
//! The channel and the wake in one process, over a real section and real
//! events: what wakes a wait, the sticky ask, bytes found without a
//! signal, a peer whose process ended, and a dropped sender. Every wait is
//! bounded; the two that expect a timeout wait 10 ms.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use super::super::channel::{EventWake, FrameNotify, QueueReceiver, QueueSender, incoming};
use super::super::memory::{Direction, WinRegion, region_bytes};
use super::super::queue::{QueueWriter, Wrote};
use super::super::spawn::ProcessWatch;
use super::super::sys::{self, Owned};
use super::ended_process;
use crate::process::seams::{Notify, PeerGone, Put, Receiver, Sender, Wake, Woke};

const BOUND: Duration = Duration::from_secs(10);
const SHORT: Duration = Duration::from_millis(10);

/// The host's ends of one channel and the child's sender, over one region.
struct Rig {
    region: Arc<WinRegion>,
    to_host: Arc<Owned>,
    frame: Arc<Owned>,
    wake: EventWake,
    receiver: QueueReceiver,
}

fn region() -> Arc<WinRegion> {
    let bytes = region_bytes(64).unwrap();
    let section = sys::section(bytes).unwrap();
    Arc::new(WinRegion::new(sys::map(&section, bytes).unwrap(), 64).unwrap())
}

/// The host's side, its peer being `peer`.
fn rig(peer: ProcessWatch) -> Rig {
    let region = region();
    let peer = Arc::new(peer);
    let to_host = Arc::new(sys::event().unwrap());
    let frame = Arc::new(sys::event().unwrap());
    let ask = Arc::new(sys::event().unwrap());
    let (receiver, wake) = incoming(
        Arc::clone(&region),
        Direction::ToHost,
        peer,
        ask,
        Arc::clone(&to_host),
        Some(Arc::clone(&frame)),
    );
    Rig {
        region,
        to_host,
        frame,
        wake,
        receiver,
    }
}

/// A peer that lives as long as the test: this process itself.
fn alive() -> ProcessWatch {
    ProcessWatch::new(sys::open_process(std::process::id(), sys::SYNCHRONIZE).unwrap())
}

impl Rig {
    /// The child's sender of this channel.
    fn child_sender(&self) -> QueueSender {
        QueueSender::new(
            Arc::clone(&self.region),
            Direction::ToHost,
            Arc::clone(&self.to_host),
        )
    }
}

fn record(byte: u8) -> [u8; 64] {
    [byte; 64]
}

#[test]
fn a_record_wakes_the_wait() {
    let mut rig = rig(alive());
    let mut sender = rig.child_sender();
    let writer = thread::spawn(move || assert_eq!(sender.put(&record(1)), Put::Done));
    assert_eq!(rig.wake.wait(BOUND), Woke::Record);
    writer.join().unwrap();
    let mut into = [0; 64];
    assert_eq!(rig.receiver.take(&mut into), Ok(64));
    assert_eq!(into, record(1));
}

/// An ask made before the wait or during it is the same event, signalled
/// before or while the one wait call runs: the "during" case has no state
/// that would make its order real without a sleep, so it is this test.
#[test]
fn an_ask_before_the_wait_returns_asked_once() {
    let mut rig = rig(alive());
    rig.wake.waker().ask();
    assert_eq!(rig.wake.wait(BOUND), Woke::Asked);
    assert_eq!(rig.wake.wait(SHORT), Woke::TimedOut);
    let waker = rig.wake.waker();
    let asking = thread::spawn(move || waker.ask());
    assert_eq!(rig.wake.wait(BOUND), Woke::Asked);
    asking.join().unwrap();
}

#[test]
fn an_ask_after_the_wake_was_dropped_does_nothing() {
    let rig = rig(alive());
    let waker = rig.wake.waker();
    drop(rig);
    // The waker holds its event: the ask signals nobody and fails nothing.
    waker.ask();
    waker.ask();
}

#[test]
fn bytes_already_there_return_record_without_a_signal() {
    let mut rig = rig(alive());
    let mut tail = 0;
    let words = rig.region.queue(Direction::ToHost);
    assert_eq!(
        QueueWriter::new(words, &mut tail).put(&record(2)),
        Wrote::Done
    );
    // No event was set: the memory is the truth.
    assert_eq!(rig.wake.wait(SHORT), Woke::Record);
}

#[test]
fn a_peer_that_rewrites_the_head_does_not_wake_the_wait() {
    let mut rig = rig(alive());
    // Nothing written; the peer scribbles the reader's head word.
    rig.region.queue(Direction::ToHost)[1].store(64, Ordering::SeqCst);
    assert_eq!(rig.wake.wait(SHORT), Woke::TimedOut);
    let mut into = [0; 64];
    assert_eq!(rig.receiver.take(&mut into), Ok(0));
}

#[test]
fn a_dead_peer_with_bytes_gives_record_then_peer_gone() {
    let mut rig = rig(ProcessWatch::new(ended_process()));
    let mut tail = 0;
    let words = rig.region.queue(Direction::ToHost);
    assert_eq!(
        QueueWriter::new(words, &mut tail).put(&record(3)),
        Wrote::Done
    );
    assert_eq!(rig.wake.wait(BOUND), Woke::Record);
    let mut into = [0; 64];
    assert_eq!(rig.receiver.take(&mut into), Ok(64));
    assert_eq!(into, record(3));
    assert_eq!(rig.receiver.take(&mut into), Err(PeerGone));
    assert_eq!(rig.wake.wait(BOUND), Woke::PeerGone);
}

#[test]
fn a_dropped_sender_is_the_peers_end_after_its_bytes() {
    let mut rig = rig(alive());
    let mut sender = rig.child_sender();
    assert_eq!(sender.put(&record(4)), Put::Done);
    drop(sender);
    assert_eq!(rig.wake.wait(BOUND), Woke::Record);
    let mut into = [0; 64];
    assert_eq!(rig.receiver.take(&mut into), Ok(64));
    assert_eq!(rig.receiver.take(&mut into), Err(PeerGone));
}

#[test]
fn a_frame_signal_returns_frame() {
    let mut rig = rig(alive());
    FrameNotify::new(Arc::clone(&rig.frame)).frame();
    assert_eq!(rig.wake.wait(BOUND), Woke::Frame);
}
