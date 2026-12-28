// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS transport (ADR-0011): the host feeds the Garim Camera
//! extension through its Core Media I/O sink stream. Camera extensions
//! exist from macOS 12.3; the host bundle needs macOS 14
//! (`platform/macos/README.md`, issue #294).
//!
//! Each frame is composed into the private staging buffer (or sent again
//! from it), copied into a pool buffer with every padding byte zeroed,
//! unlocked, wrapped in a sample stamped with host time and only then
//! enqueued: the driver sees
//! nothing before the whole write. The reader count and presence come
//! from a listener and a 5 s backstop on a private queue; whether the
//! driver takes this host's frames is judged from the queue's count.
//!
//! Invariants: `unsafe` stays in this module; no frame byte, buffer
//! address, device name or UID is logged, only status codes and counts;
//! the send path allocates nothing in Garim's code.

#![deny(clippy::undocumented_unsafe_blocks)]

pub(crate) mod console;
mod device;
mod reader_watch;
pub(crate) mod setup;
mod sink;
mod start_agent;
pub(crate) mod start_request;
#[cfg(test)]
mod tests;
mod usage;

use std::sync::Arc;

use garim_core::{FrameSize, OutputLoan, Published, Recovery, Stage, StageError};
use objc2_core_foundation::CFRetained;
use objc2_core_media::{CMClock, CMSimpleQueue};
use objc2_core_media_io::{CMIODeviceID, CMIOStreamID};

use self::device::{Failed, Listening, Reads, WAIT_FOR_DEVICE, Watch};
use self::sink::{HEIGHT, Locked, Output, ROW, WIDTH};
use crate::ReaderCount;
use crate::camera::{SendOutcome, SessionState, Signals, Staging, VirtualCamera};
use crate::copy::copy_rows;
use crate::sealed::Sealed;
use crate::taken::Taken;

pub(crate) use self::reader_watch::STALE_AFTER;
pub(crate) use self::reader_watch::Supervisor;
pub use self::reader_watch::system_reader_watch;
pub use self::usage::SystemUsage;

/// Garim Camera's fixed device UID, as the extension publishes it.
const GARIM_CAMERA_UID: &str = "E07B98A7-01D7-4DD2-9B3D-FA5FB5F04A76";

const FATAL: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

const RESTART: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Restart,
};

/// This system's transport for frames of `size`: [`SinkCamera::new`],
/// which fails as it does. Garim Camera's stream has one size, so any
/// `size` other than 1280x720 is `Err(Output, Fatal)`.
pub fn system_camera(size: FrameSize) -> Result<SinkCamera, StageError> {
    if (size.width(), size.height()) != (WIDTH as u32, HEIGHT as u32) {
        return Err(FATAL);
    }
    SinkCamera::new()
}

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
    /// What the last try ended in, so a try that ends the same way again
    /// logs nothing.
    last_try: Option<Tried>,
}

/// What a try of [`VirtualCamera::start`] ended in, as logged.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tried {
    Fed,
    Absent,
    Failed(&'static str),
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
            last_try: None,
        })
    }

    /// One line when a try ends otherwise than the last one did: status
    /// codes and fixed text only, never a device name or UID.
    fn log_change(&mut self, opened: &Result<Feed, Refused>) {
        let tried = match opened {
            Ok(_) => Tried::Fed,
            Err(Refused::Absent) => Tried::Absent,
            Err(Refused::Call(failed)) => Tried::Failed(failed.what),
        };
        if self.last_try == Some(tried) {
            return;
        }
        self.last_try = Some(tried);
        match opened {
            Ok(_) => tracing::info!("Garim Camera is fed"),
            Err(Refused::Absent) => {
                tracing::info!("Garim Camera is not listed, not alive or has no sink");
            }
            Err(Refused::Call(failed)) => {
                tracing::warn!(status = failed.status, "{}", failed.what);
            }
        }
    }

    /// The staging buffer and, borrowed beside it, everything a hand-off
    /// needs, so a hand-off can run inside [`Staging::send`] and
    /// [`Staging::resend`].
    fn split(&mut self) -> (&mut Staging, Wire<'_>) {
        let wire = Wire {
            feed: self.feed.as_ref(),
            output: &self.output,
            clock: &self.clock,
            now: self.now,
            taken: &mut self.taken,
            signals: &self.signals,
        };
        (&mut self.staging, wire)
    }
}

/// What one hand-off of a picture to the feed reads and judges.
struct Wire<'a> {
    feed: Option<&'a Feed>,
    output: &'a Output,
    clock: &'a CMClock,
    now: fn(&CMClock) -> u64,
    taken: &'a mut Taken,
    signals: &'a Signals,
}

impl Wire<'_> {
    /// Hands `picture` (a proof's bytes, or the same bytes sent again) to
    /// the feed stamped with a fresh host time, then judges the session.
    fn deliver(self, picture: &[u8]) -> Result<SendOutcome, StageError> {
        let Some(feed) = self.feed else {
            return Ok(SendOutcome::NotFeeding);
        };
        let now = (self.now)(self.clock);
        let count = sink::count(&feed.queue);
        self.taken.observe(count, now);
        let outcome = hand_off(self.output, feed, picture, count, now);
        self.taken
            .settle(count, outcome == Ok(SendOutcome::Sent), now);
        let present = feed.watch.present();
        let session = self.taken.judge(present, self.signals.readers(), now);
        self.signals.set_session(session);
        outcome
    }
}

impl Sealed for SinkCamera {}

impl VirtualCamera for SinkCamera {
    /// As the trait says. The session state is judged after every call
    /// that read the clock, whatever it returns. A full queue gives
    /// `Dropped` before presence is checked, so a send to a device that went
    /// returns `Dropped` while the queue is full, and the signals then show
    /// `DriverAbsent`. Only a hand-off that ends `Sent` leaves the frame
    /// for [`VirtualCamera::resend`].
    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        let (staging, wire) = self.split();
        staging.send(make, |proof| wire.deliver(proof.bytes()))
    }

    /// As the trait says, through the same hand-off as a send: one pool
    /// buffer, one copy of the last sent frame with every padding byte
    /// zeroed, a sample stamped with a fresh host time, the enqueue; a full
    /// queue gives `Dropped`, a device that went `Err(WaitForDevice)`.
    /// Allocates nothing of Garim's own. A resend is a real enqueue, so it
    /// counts in the judgement of the session as a send does.
    fn resend(&mut self) -> Result<SendOutcome, StageError> {
        let (staging, wire) = self.split();
        staging.resend(|picture| wire.deliver(picture))
    }

    /// Looks Garim Camera up by its UID, checks it is alive, takes its
    /// sink by direction, copies the sink's queue, starts watching and
    /// starts the stream. One atomic load and nothing else while feeding a
    /// present device. Otherwise it drops the feed (a device that went is
    /// torn down here), writes the session `NotFeeding` and tries, then
    /// writes the outcome once: success writes no session (the first
    /// send's judgement does, so frames only composed never read as fed);
    /// `WaitForDevice` writes `DriverAbsent` and no reader; `Restart` (a
    /// system call failed) leaves `NotFeeding` and writes the reader count
    /// `Unknown`, since the device is listed and an application may read it.
    /// Logs once per change of what the try ended in, since the host tries
    /// on every pass while not feeding (ADR-0023).
    ///
    /// Costs, on the output thread: with the device absent, about a
    /// microsecond and a few allocations per try (the device list and its
    /// UIDs, ADR-0023's measurement). A device listed whose stream will
    /// not start builds a queue copy and the listeners and runs two
    /// `exec_sync` per try; each such try also leaves a backstop block
    /// scheduled for 5 s, so at 30 tries a second about 150 are alive at
    /// once, each freed when it fires. A device that goes while fed is
    /// noticed when the watch says so, by its listener or within the 5 s
    /// backstop; until then sends answer `Dropped` or `WaitForDevice`.
    /// Every try leaves nothing to resend; the no-op keeps the frame.
    fn start(&mut self) -> Result<(), StageError> {
        if self.feed.as_ref().is_some_and(|feed| feed.watch.present()) {
            return Ok(());
        }
        // A new feed, or none: the last sent frame went to the old one.
        self.feed = None;
        self.staging.forget();
        self.signals.set_session(SessionState::NotFeeding);
        let opened = Feed::open(&self.uid, &self.signals);
        self.log_change(&opened);
        match opened {
            Ok(feed) => {
                self.feed = Some(feed);
                self.taken = Taken::default();
                Ok(())
            }
            Err(Refused::Absent) => {
                self.signals.set_session(SessionState::DriverAbsent);
                self.signals.set_readers(ReaderCount::Known(0));
                Err(WAIT_FOR_DEVICE)
            }
            Err(Refused::Call(_)) => {
                self.signals.set_readers(ReaderCount::Unknown);
                Err(RESTART)
            }
        }
    }

    /// Stops the stream, removes the listeners, releases the samples left
    /// in the queue when the stop succeeded, and sets the session to
    /// `NotFeeding` and the reader count to `Unknown` (an application may
    /// still read the device). When the stream stop fails the queue is not drained: up
    /// to its capacity of old samples, all frames of proofs, stay queued
    /// and are leaked, and only the extension's freshness gate on their
    /// presentation time keeps them from being shown late; one warning
    /// with their count is logged. Leaves nothing to resend.
    fn stop(&mut self) {
        self.feed = None;
        self.staging.forget();
        self.signals.set_session(SessionState::NotFeeding);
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

/// Steps 5 to 12 of a send or a resend of `picture`: room, presence, a
/// pool buffer, the copy, the unlock, the sample and the enqueue. Nothing
/// is visible to the driver before the enqueue; every earlier failure
/// returns the buffer unsent.
fn hand_off(
    output: &Output,
    feed: &Feed,
    picture: &[u8],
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
    if !locked.fill(|region, stride| copy_picture(picture, region, stride)) {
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

/// Why a try found no feed.
enum Refused {
    /// Garim Camera is not listed, not alive or has no sink.
    Absent,
    /// A system call failed.
    Call(Failed),
}

impl From<Failed> for Refused {
    fn from(failed: Failed) -> Refused {
        Refused::Call(failed)
    }
}

impl Feed {
    fn open(uid: &str, signals: &Signals) -> Result<Feed, Refused> {
        let found = device::find_device(uid)?;
        #[cfg(test)]
        if let Some(scripted) = tests::seams::after_lookup(signals) {
            return scripted;
        }
        let device = found.ok_or(Refused::Absent)?;
        if !device::is_alive(device) {
            return Err(Refused::Absent);
        }
        let sink = device::find_sink(device).ok_or(Refused::Absent)?;
        let queue = device::copy_buffer_queue(sink)?;
        let watch = Arc::new(Watch::new(signals.clone(), Some(device)));
        let mut feed = Feed {
            queue,
            watch,
            listening: None,
            stream: None,
        };
        feed.listening = Some(Listening::start(&feed.watch, device, Reads::OnItsQueue)?);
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
