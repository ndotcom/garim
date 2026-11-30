// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS transport (ADR-0011), for macOS 13.0 and later: the host feeds
//! the Garim Camera extension through its Core Media I/O sink stream.
//!
//! Each frame is composed into the private staging buffer, copied into a
//! pool buffer with every padding byte zeroed, unlocked, wrapped in a
//! sample stamped with host time and only then enqueued: the driver sees
//! nothing before the whole write. The reader count and presence come
//! from a listener and a 5 s backstop on a private queue; whether the
//! driver takes this host's frames is judged from the queue's count.
//!
//! Invariants: `unsafe` stays in this module; no frame byte, buffer
//! address, device name or UID is logged, only status codes and counts;
//! the send path allocates nothing in Garim's code.

#![deny(clippy::undocumented_unsafe_blocks)]

mod device;
mod sink;
#[cfg(test)]
mod tests;
mod usage;

use std::sync::Arc;

use garim_core::{FrameSize, OutputLoan, Published, Recovery, Stage, StageError};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{CMClock, CMSimpleQueue};
use objc2_core_media_io::{CMIODeviceID, CMIOStreamID};

use self::device::{Listening, WAIT_FOR_DEVICE, Watch};
use self::sink::{HEIGHT, Locked, Output, ROW, WIDTH};
use crate::ReaderCount;
use crate::camera::{SendOutcome, SessionState, Signals, Staging, VirtualCamera};
use crate::copy::copy_rows;
use crate::sealed::Sealed;
use crate::taken::Taken;

pub use self::usage::SystemUsage;

/// Garim Camera's fixed device UID, as the extension publishes it.
const GARIM_CAMERA_UID: &str = "E07B98A7-01D7-4DD2-9B3D-FA5FB5F04A76";

const FATAL: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

/// The [`VirtualCamera`] of macOS: feeds Garim Camera's sink stream.
///
/// Built and owned by the output thread; not `Send`, since the Core Media
/// and Core Video objects it holds are not. [`SinkCamera::signals`] is the
/// handle other threads read.
pub struct SinkCamera {
    staging: Staging,
    output: Output,
    uid: String,
    signals: Signals,
    /// The host clock, kept from construction.
    clock: CFRetained<CMClock>,
    /// Now on `clock` in nanoseconds; a seam so tests set the time.
    now: fn(&CMClock) -> u64,
    feed: Option<Feed>,
    taken: Taken,
}

impl SinkCamera {
    /// A stopped camera with its 1280x720 staging buffer, pool and format
    /// description; nothing is looked up until [`VirtualCamera::start`].
    /// Fails with stage `Output`: `Fatal` when the staging buffer cannot be
    /// allocated, `Restart` when the pool or the description cannot be
    /// made.
    pub fn new() -> Result<SinkCamera, StageError> {
        SinkCamera::build(GARIM_CAMERA_UID.to_owned(), Output::new()?, sink::host_now)
    }

    fn build(
        uid: String,
        output: Output,
        now: fn(&CMClock) -> u64,
    ) -> Result<SinkCamera, StageError> {
        let size = FrameSize::new(WIDTH as u32, HEIGHT as u32).map_err(|_| FATAL)?;
        Ok(SinkCamera {
            staging: Staging::new(size).map_err(|_| FATAL)?,
            output,
            uid,
            signals: Signals::new(),
            clock: sink::host_clock(),
            now,
            feed: None,
            taken: Taken::default(),
        })
    }
}

impl Sealed for SinkCamera {}

impl VirtualCamera for SinkCamera {
    /// As the trait says. The session state is judged after every call
    /// that read the clock, whatever it returns. A full queue gives
    /// `Dropped` before presence is checked, so a send to a device that went
    /// returns `Dropped` while the queue is full, and the signals then show
    /// `DriverAbsent`.
    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        let Some(proof) = self.staging.lend_and_check(make)? else {
            return Ok(SendOutcome::NothingToSend);
        };
        let Some(feed) = &self.feed else {
            return Ok(SendOutcome::NotFeeding);
        };
        let now = (self.now)(&self.clock);
        let count = sink::count(&feed.queue);
        self.taken.observe(count, now);
        let outcome = hand_off(&self.output, feed, &proof, count, now);
        self.taken
            .settle(count, outcome == Ok(SendOutcome::Sent), now);
        let present = feed.watch.present();
        let session = self.taken.judge(present, self.signals.readers(), now);
        self.signals.set_session(session);
        outcome
    }

    /// Looks Garim Camera up by its UID, checks it is alive, takes its
    /// sink by direction, copies the sink's queue, starts watching and
    /// starts the stream. A no-op while feeding a present device; a camera
    /// feeding a device that went is torn down and looked up again.
    /// `WaitForDevice` (session `DriverAbsent`) when the device is not
    /// listed, not alive or has no sink; `Restart` (session `Unknown`) when
    /// a system call fails.
    fn start(&mut self) -> Result<(), StageError> {
        if self.feed.as_ref().is_some_and(|feed| feed.watch.present()) {
            return Ok(());
        }
        self.stop();
        match Feed::open(&self.uid, &self.signals) {
            Ok(feed) => {
                self.feed = Some(feed);
                self.taken = Taken::default();
                self.signals.set_session(SessionState::Unknown);
                Ok(())
            }
            Err(error) => {
                let absent = error.recovery == Recovery::WaitForDevice;
                let session = if absent {
                    SessionState::DriverAbsent
                } else {
                    SessionState::Unknown
                };
                self.signals.set_session(session);
                Err(error)
            }
        }
    }

    /// Stops the stream, removes the listeners, releases the samples left
    /// in the queue when the stop succeeded, and sets both signals to
    /// `Unknown`. When the stream stop fails the queue is not drained: up
    /// to its capacity of old samples, all frames of proofs, stay queued
    /// and are leaked, and only the extension's freshness gate on their
    /// presentation time keeps them from being shown late; one warning
    /// with their count is logged.
    fn stop(&mut self) {
        self.feed = None;
        self.signals.set_session(SessionState::Unknown);
        self.signals.set_readers(ReaderCount::Unknown);
    }

    fn signals(&self) -> Signals {
        self.signals.clone()
    }
}

impl Drop for SinkCamera {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Steps 5 to 12 of a send: room, presence, a pool buffer, the copy, the
/// unlock, the sample and the enqueue. Nothing is visible to the driver
/// before the enqueue; every earlier failure returns the buffer unsent.
fn hand_off(
    output: &Output,
    feed: &Feed,
    proof: &Published<'_>,
    count: usize,
    now: u64,
) -> Result<SendOutcome, StageError> {
    if count >= sink::capacity(&feed.queue) {
        return Ok(SendOutcome::Dropped);
    }
    if !feed.watch.present() {
        return Err(WAIT_FOR_DEVICE);
    }
    let buffer = output.take_buffer()?;
    let mut locked = Locked::new(&buffer)?;
    if !locked.fill(|region, stride| copy_picture(proof.bytes(), region, stride)) {
        return Err(sink::RETRY);
    }
    let sample = output.sample(locked.unlock()?, now)?;
    let outcome = sink::enqueue(&feed.queue, sample);
    #[cfg(test)]
    tests::seams::after_enqueue(&feed.queue);
    outcome
}

fn copy_picture(picture: &[u8], region: &mut [u8], stride: usize) -> bool {
    #[cfg(test)]
    tests::seams::before_copy(region);
    copy_rows(picture, ROW, region, stride)
}

/// One feeding session. Dropping it stops the stream, removes the
/// listeners and, only when the stop succeeded, releases what is left in
/// the queue; then the queue is released.
struct Feed {
    queue: CFRetained<CMSimpleQueue>,
    watch: Arc<Watch>,
    listening: Option<Listening>,
    /// Set once the stream started.
    stream: Option<(CMIODeviceID, CMIOStreamID)>,
}

impl Feed {
    fn open(uid: &str, signals: &Signals) -> Result<Feed, StageError> {
        let device = device::find_device(uid)?.ok_or(WAIT_FOR_DEVICE)?;
        if !device::is_alive(device) {
            return Err(WAIT_FOR_DEVICE);
        }
        let sink = device::find_sink(device).ok_or(WAIT_FOR_DEVICE)?;
        let queue = device::copy_buffer_queue(sink)?;
        let watch = Arc::new(Watch::new(signals.clone(), Some(device)));
        let mut feed = Feed {
            queue,
            watch,
            listening: None,
            stream: None,
        };
        feed.listening = Some(Listening::start(&feed.watch, device)?);
        device::start_stream(device, sink)?;
        feed.stream = Some((device, sink));
        Ok(feed)
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        let stopped = self
            .stream
            .is_none_or(|(device, sink)| device::stop_stream(device, sink));
        #[cfg(test)]
        let stopped = stopped && !tests::seams::stop_fails();
        drop(self.listening.take());
        self.watch.close();
        if stopped {
            sink::drain(&self.queue);
        } else {
            // The consumer may still dequeue, and a queue is safe for one
            // dequeuing thread only, so the samples are left: at most the
            // queue's capacity, all frames of proofs, never released
            // (`CMSimpleQueue` does not retain its elements). Only the
            // extension's freshness gate on their presentation time keeps
            // them from being shown late.
            let left = sink::count(&self.queue);
            tracing::warn!(
                left,
                "the sink stream did not stop; samples left queued and leaked"
            );
        }
    }
}
