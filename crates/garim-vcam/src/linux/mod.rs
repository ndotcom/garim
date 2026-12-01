// SPDX-License-Identifier: GPL-3.0-or-later
//! The Linux transport (ADR-0022): the host writes Garim Camera's
//! v4l2loopback device, one whole YUYV frame per `write`.
//!
//! Each frame is composed into the private staging buffer, converted from
//! the proof's bytes into a YUYV buffer of this transport, and written only
//! after a whole conversion. Before the first frame the take sets the
//! module's `timeout`, loads the neutral frame as its timeout image and
//! writes it into every frame buffer, so a killed, hung or stalled host is
//! replaced by that image within 333 ms by the kernel module itself. The
//! reader count comes from the module's usage event, read on every send;
//! there is no thread.
//!
//! Invariants: `unsafe` stays in `device` and `sys`; no frame byte, buffer
//! address or path is logged, only call names, `errno` values, counts and
//! the node's number; a send allocates nothing in any state.

#![deny(clippy::undocumented_unsafe_blocks)]

mod device;
mod sys;
mod take;
#[cfg(test)]
mod tests;

use garim_core::{FrameSize, OutputFrame, OutputLoan, Published, Recovery, Stage, StageError};

use self::device::{Errno, Node, Nodes, RealNodes};
use self::take::{Cause, Refused, TakeOutcome, take};
use crate::camera::{ReaderCount, SendOutcome, SessionState, Signals, Staging, VirtualCamera};
use crate::sealed::Sealed;
use crate::yuyv::{self, HEIGHT, WIDTH, YUYV_LEN};

const FATAL: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};
const RETRY: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Retry,
};
const WAIT_FOR_DEVICE: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::WaitForDevice,
};

/// The most events read per send. The module subscribes with a queue of
/// one event per subscription and merges a newer event into an older one
/// (`vidioc_subscribe_event` passes 0 elements with `replace` and `merge`
/// hooks, v4l2loopback `v4l2loopback.c` at v0.15.4), and the kernel raises
/// a requested queue length below one to one (`v4l2_event_subscribe`,
/// `drivers/media/v4l2-core/v4l2-event.c` L235-236 at Linux
/// 19cc08c1a6a650f8e54c0461ff198be6448f425d). So at most
/// two are pending, one per id; any bound of two or more reads the newest.
const EVENTS_PER_SEND: usize = 4;

/// This system's transport for frames of `size`: [`LoopbackCamera::new`],
/// which fails as it does. Garim Camera's device has one size, so any
/// `size` other than 1280x720 is `Err(Output, Fatal)`.
pub fn system_camera(size: FrameSize) -> Result<LoopbackCamera, StageError> {
    if (size.width(), size.height()) != (WIDTH as u32, HEIGHT as u32) {
        return Err(FATAL);
    }
    LoopbackCamera::new()
}

/// The Linux [`VirtualCamera`]: writes Garim Camera's v4l2loopback device,
/// the one node whose card label is "Garim Camera" (ADR-0022).
///
/// [`VirtualCamera::start`] returns `Ok` only when it feeds the device.
/// While another writer holds it, every start returns
/// `Err(WaitForDevice)` with the session `NotFeeding` (the driver is
/// there, so not `DriverAbsent`; this transport cannot tell whose writer
/// it is, so never `NotOwner`); the host's next pass tries again. What a
/// try that ends held may have done to that device: nothing, when its
/// first format request is refused; when the device is at another size
/// and a reader holds it, the module's `keep_format` written to 0 and the
/// output format taken and released, on every pass until the reader lets
/// go. A refusal after the try has proven its descriptor a writer (a
/// layout other than asked, or a later step failing) may have written
/// `keep_format` 0. A try also holds one of the module's opener slots for
/// its duration, and if another program is loading a timeout image at that
/// instant the try's open can take the image role (the try then closes it,
/// with nothing written to it, and opens again). A failing try costs a fraction
/// of a millisecond: measured with this code in the Linux test guest on
/// 2026-12-02, median 262 µs with the holder at rest and 201 µs while it
/// streams; the largest seen 41.6 ms and 3.7 ms. Readers are 0 or 1 (the
/// module serves one reader at a time) and `Unknown` until the module first
/// reports them after a take.
///
/// Taking the device writes the neutral frame 32 times, once into each of
/// up to 32 frame buffers (the module's maximum), because the module does
/// not clear the buffers it allocates. What is left, at every take of the
/// device by this camera:
///
/// - The device becomes readable when the first of those writes begins,
///   so for that copy and until as many of them have landed as the device
///   has buffers, a reader that starts streaming at that instant can be
///   handed one or more frames (at most the device's buffer count less
///   one) the module allocated without clearing. During that window a
///   program that maps the device's buffers itself, with no stream, can
///   read all of them.
/// - A take that fails partway through its priming leaves the same
///   exposure for the buffers it had not reached.
/// - A device left with `keep_format` set at Garim's own format keeps its
///   earlier writer's buffers through the take (the module keeps buffers of
///   an unchanged size), so until the priming has overwritten them a
///   reader can be handed that writer's last frames.
/// - On a kernel whose pages are larger than 4 KiB the module rounds each
///   buffer up to whole pages, and the bytes after the picture (8 KiB per
///   buffer with 16 KiB pages, 56 KiB with 64 KiB pages) are never written
///   by a `write`, so a reader that maps the buffers can read what the
///   allocation held there for as long as the device is held.
///
/// The uncleared memory is zeros (dark green in YUYV) on a kernel that
/// zeroes new allocations; otherwise whatever those pages held before,
/// which can be another program's data or a camera frame that was never
/// covered. Only the module clearing its buffers removes it (reported:
/// v4l2loopback issue 678). A module built with more than 32 buffers is
/// not covered.
pub struct LoopbackCamera {
    inner: Camera<RealNodes>,
}

impl LoopbackCamera {
    /// A stopped camera: the staging buffer, the YUYV buffer and the
    /// timeout image (the neutral frame, converted once) are allocated
    /// here; no device is looked at until [`VirtualCamera::start`]. Fails
    /// with stage `Output`, recovery `Fatal`, when a buffer cannot be
    /// allocated or the image cannot be drawn.
    pub fn new() -> Result<LoopbackCamera, StageError> {
        Ok(LoopbackCamera {
            inner: Camera::new(RealNodes)?,
        })
    }
}

impl Sealed for LoopbackCamera {}

impl VirtualCamera for LoopbackCamera {
    /// As the trait says, with `Dropped` never returned (a write replaces
    /// the module's frame). While stopped: `NotFeeding`, and nothing is
    /// tried (taking the device is `start`'s). Feeding: the first whole
    /// frame written sets the session `Owner`; `Retry` when the conversion
    /// fails (nothing written), when the write fails or is short (the next
    /// frame writes again), or when the device says another descriptor
    /// writes (the camera stops, session `NotFeeding`, readers `Unknown`,
    /// and the next `start` tries again); `WaitForDevice` when the device
    /// went (session `DriverAbsent`, readers `Known(0)`).
    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        self.inner.send_with(make)
    }

    /// Takes the device: finds the one node with the label, sets the
    /// format, the module's controls and timeout image, subscribes to the
    /// usage event and writes the neutral frame into every frame buffer.
    /// `Ok` at once while feeding; otherwise it writes the session
    /// `NotFeeding` and tries, and `Ok` only when it now feeds (the session
    /// stays `NotFeeding` until the first whole frame is written).
    /// `WaitForDevice` with session `NotFeeding` when another writer holds
    /// the device, on every call until it lets go; `WaitForDevice` with
    /// session `DriverAbsent` and readers `Known(0)` when no node carries
    /// the label, it is not the module's, the module has no usage event, or
    /// the device went; `Restart` (session `NotFeeding`) when two nodes
    /// carry it, the device was made without `exclusive_caps`, the format
    /// is not granted, the image cannot be loaded, a priming write fails or
    /// is short, or a call fails. The call that takes the device writes 32
    /// placeholder frames (about 59 MB of kernel copies; 3 to 7 ms measured
    /// on the test guest).
    fn start(&mut self) -> Result<(), StageError> {
        self.inner.start()
    }

    /// Closes the device; the session becomes `NotFeeding` and the readers
    /// `Unknown`.
    fn stop(&mut self) {
        self.inner.stop();
    }

    fn signals(&self) -> Signals {
        self.inner.signals()
    }
}

/// Where the camera is.
enum State<D> {
    Stopped,
    Feeding { node: D },
}

/// The transport over any [`Nodes`]: real ones in [`LoopbackCamera`],
/// scripted ones in the tests.
struct Camera<N: Nodes> {
    nodes: N,
    staging: Staging,
    /// One YUYV frame, reused every send.
    yuyv: Box<[u8]>,
    /// The timeout image: the neutral frame, converted once.
    placeholder: Box<[u8]>,
    signals: Signals,
    state: State<N::Node>,
    /// Whether the session `Owner` was written since the take.
    owner_written: bool,
    /// Whether the last try found the device held, so that state is logged
    /// when it begins and when it ends, not on every pass.
    held: bool,
    /// The cause of the last refusal logged, so a repeated one is not
    /// logged again; cleared when the device is taken and on `stop`.
    last_refusal: Option<Cause>,
    /// The last failed write logged, so a repeated one is not logged
    /// again; cleared by a whole write, a new take and `stop`.
    write_trouble: Option<WriteTrouble>,
}

/// How a write failed, compared to log a new kind once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WriteTrouble {
    Short,
    Failed(i32),
}

/// `len` zero bytes, or `Fatal` when they cannot be allocated (an abort
/// otherwise).
fn zeroed(len: usize) -> Result<Box<[u8]>, StageError> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).map_err(|_| FATAL)?;
    bytes.resize(len, 0);
    Ok(bytes.into_boxed_slice())
}

impl<N: Nodes> Camera<N> {
    /// A stopped camera over `nodes`. The placeholder takes the path a
    /// frame takes: the neutral frame published into the staging buffer
    /// and converted.
    fn new(nodes: N) -> Result<Camera<N>, StageError> {
        let width = u32::try_from(WIDTH).map_err(|_| FATAL)?;
        let height = u32::try_from(HEIGHT).map_err(|_| FATAL)?;
        let size = FrameSize::new(width, height).map_err(|_| FATAL)?;
        let mut staging = Staging::new(size).map_err(|_| FATAL)?;
        let mut placeholder = zeroed(YUYV_LEN)?;
        let neutral = staging.lend_and_check(|loan| {
            let id = loan.id();
            OutputFrame::neutral(loan).publish(id).ok()
        })?;
        let converted = neutral.is_some_and(|proof| yuyv::convert(proof.bytes(), &mut placeholder));
        if !converted {
            return Err(FATAL);
        }
        Ok(Camera {
            nodes,
            staging,
            yuyv: zeroed(YUYV_LEN)?,
            placeholder,
            signals: Signals::new(),
            state: State::Stopped,
            owner_written: false,
            held: false,
            last_refusal: None,
            write_trouble: None,
        })
    }

    fn start(&mut self) -> Result<(), StageError> {
        if matches!(self.state, State::Feeding { .. }) {
            return Ok(());
        }
        self.signals.set_session(SessionState::NotFeeding);
        let outcome = take(&mut self.nodes, &self.placeholder);
        self.note_held(matches!(outcome, Ok(TakeOutcome::Held)));
        match outcome {
            Ok(TakeOutcome::Owner { node }) => {
                self.state = State::Feeding { node };
                self.owner_written = false;
                self.last_refusal = None;
                self.write_trouble = None;
                self.signals.set_readers(ReaderCount::Unknown);
                Ok(())
            }
            Ok(TakeOutcome::Held) => {
                self.signals.set_readers(ReaderCount::Unknown);
                Err(WAIT_FOR_DEVICE)
            }
            Err(refused) => {
                self.log_refusal(refused);
                if refused.session == SessionState::DriverAbsent {
                    self.signals.set_session(SessionState::DriverAbsent);
                    self.signals.set_readers(ReaderCount::Known(0));
                } else {
                    self.signals.set_readers(ReaderCount::Unknown);
                }
                Err(refused.error)
            }
        }
    }

    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        let Some(proof) = self.staging.lend_and_check(make)? else {
            return Ok(SendOutcome::NothingToSend);
        };
        let State::Feeding { node } = &self.state else {
            return Ok(SendOutcome::NotFeeding);
        };
        drain_events(node, &self.signals);
        if !yuyv::convert(proof.bytes(), &mut self.yuyv) {
            // The buffer still holds an older frame, which must not go out;
            // nothing is written, as for any failed hand-off.
            return Err(RETRY);
        }
        let written = node.write(&self.yuyv);
        self.after_write(written)
    }

    fn stop(&mut self) {
        self.state = State::Stopped;
        self.signals.set_session(SessionState::NotFeeding);
        self.signals.set_readers(ReaderCount::Unknown);
        self.last_refusal = None;
        self.write_trouble = None;
    }

    fn signals(&self) -> Signals {
        self.signals.clone()
    }

    /// Logs a held device when that state begins and when it ends: the
    /// host tries on every pass, about thirty times a second.
    fn note_held(&mut self, held: bool) {
        if held && !self.held {
            tracing::info!("another writer holds Garim Camera's device; it is tried on every pass");
        } else if !held && self.held {
            tracing::info!("Garim Camera's device is no longer held by another writer");
        }
        self.held = held;
    }

    /// A refusal is warned once per cause: the host calls `start` again on
    /// every pass while it fails.
    fn log_refusal(&mut self, refused: Refused) {
        if self.last_refusal == Some(refused.cause) {
            tracing::debug!(cause = ?refused.cause, "Garim Camera's device was not taken");
        } else {
            tracing::warn!(cause = ?refused.cause, recovery = ?refused.error.recovery, "Garim Camera's device was not taken");
        }
        self.last_refusal = Some(refused.cause);
    }

    fn after_write(&mut self, written: Result<usize, Errno>) -> Result<SendOutcome, StageError> {
        let trouble = match written {
            Ok(YUYV_LEN) => {
                self.write_trouble = None;
                if !self.owner_written {
                    self.signals.set_session(SessionState::Owner);
                    self.owner_written = true;
                }
                return Ok(SendOutcome::Sent);
            }
            // Cannot happen: the module shortens only a count above its
            // buffer, which is the image size rounded up to pages
            // (`v4l2_loopback_write`). Handled as any failed write.
            Ok(_) => WriteTrouble::Short,
            // The descriptor is not the writer (`start_fileio` refuses the
            // output side): someone else writes now. The camera stops and
            // the host's next `start` tries again.
            Err(Errno(libc::EBUSY)) => {
                tracing::info!("another writer took Garim Camera's device");
                self.lose_device(SessionState::NotFeeding, ReaderCount::Unknown);
                return Err(RETRY);
            }
            // The module refuses removal while the device is open, so this
            // is not expected; it is mapped as any device that went.
            Err(Errno(libc::ENODEV | libc::ENXIO)) => {
                self.lose_device(SessionState::DriverAbsent, ReaderCount::Known(0));
                return Err(WAIT_FOR_DEVICE);
            }
            Err(errno) => WriteTrouble::Failed(errno.0),
        };
        // Kept feeding, as pyvirtualcam (`virtual_output.h` L225-229 at
        // 54f28813) and OBS (`v4l2-output.c` L307-314 at 33.0.3) do; the
        // module's timeout covers the gap. Logged when it first appears and
        // when it changes, not on every frame.
        if self.write_trouble != Some(trouble) {
            tracing::warn!(
                ?trouble,
                "writing a frame failed; the next one is written again"
            );
            self.write_trouble = Some(trouble);
        }
        Err(RETRY)
    }

    /// The node is closed (dropped with the state) and the signals follow.
    fn lose_device(&mut self, session: SessionState, readers: ReaderCount) {
        self.state = State::Stopped;
        self.signals.set_session(session);
        self.signals.set_readers(readers);
        self.write_trouble = None;
    }
}

/// Reads the pending usage events; either id sets the reader count to 0 or
/// 1 (0.14 and later report 0 or 1; 0.13 counted readers, so any count
/// above zero is one reader that can be served, ADR-0022). An error ends
/// the reading and is not a send failure.
fn drain_events(node: &impl Node, signals: &Signals) {
    for _ in 0..EVENTS_PER_SEND {
        match node.next_event() {
            Ok(Some(event))
                if event.kind == sys::USAGE_UPSTREAM || event.kind == sys::USAGE_UBUNTU =>
            {
                signals.set_readers(ReaderCount::Known(u32::from(event.count != 0)));
            }
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(errno) => {
                tracing::trace!(errno = errno.0, "reading the usage event failed");
                return;
            }
        }
    }
}

impl<N: Nodes> Drop for Camera<N> {
    fn drop(&mut self) {
        self.stop();
    }
}
