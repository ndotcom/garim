// SPDX-License-Identifier: GPL-3.0-or-later
//! The Linux transport (ADR-0022): the host writes Garim Camera's
//! v4l2loopback device through its mapped output buffers, one whole YUYV
//! frame per buffer, queued by index in a cycle.
//!
//! Each frame is composed into the private staging buffer, converted from
//! the proof's bytes into a YUYV buffer of this transport, and copied into
//! the next output buffer and queued only after a whole conversion. Before
//! the first frame the take sets the module's `timeout`, loads the neutral
//! frame as its timeout image, writes it into every output buffer and only
//! then starts the output stream, so no reader can stream a buffer Garim
//! did not write, and a killed, hung or stalled host is replaced by that
//! image within 333 ms by the kernel module itself. The reader count comes
//! from the module's usage event, read on every send; there is no thread.
//!
//! Invariants: `unsafe` stays in `device` and `sys`; the only bytes written
//! into the device's buffers are the placeholder and a published proof's
//! conversion, and a buffer is never queued without being written first;
//! every failed fill or queue closes the device (its maps first); no frame
//! byte, buffer address or path is logged, only call names, `errno`
//! values, counts, the node's number, a take's cause and recovery, and the
//! module's version (at most 64 bytes read, shown escaped); a send allocates nothing
//! in any state.
//!
//! `create` finds or makes the device itself through the module's control
//! device ([`ensure_device`]), once, at the helper's start.
//!
//! `helper` is the camera helper of ADR-0022 ("The helper"): it holds the
//! device with the placeholder while no host feeds it, starts the host
//! when a reader arrives, and lets the device go to it.

#![deny(clippy::undocumented_unsafe_blocks)]

mod create;
mod device;
#[cfg(test)]
mod device_tests;
pub(crate) mod helper;
mod sys;
mod take;
#[cfg(test)]
mod tests;

use std::num::NonZeroU32;

use garim_core::{FrameSize, OutputFrame, OutputLoan, Published, Recovery, Stage, StageError};
use tracing::field::DisplayValue;

pub use self::create::{EnsureError, EnsureStep, Ensured, ensure_device};
use self::device::{Errno, ModuleVersion, Node, Nodes, RealNodes};
use self::take::{Cause, Hold, Refused, TakeOutcome, take};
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
/// [`VirtualCamera::start`] returns `Ok` when it feeds the device, and
/// when it rests: Garim's camera helper (ADR-0022, "The helper") holds the
/// device for this host, which the helper's "holding" lock says
/// ([`crate::helper::LockPaths::holding`]). A take that opened the node and
/// found it held, with that lock held, rests: `Ok`, the session `Owner`
/// and the readers `Known(0)`, nothing open and nothing sent. Each later
/// start probes the lock (one open, one `flock` and one close) and changes
/// nothing while it is held; once it is free (the helper let go, or died
/// and the kernel freed its lock) it writes the session `NotFeeding` and
/// takes the device as from a stop, so `Ok` with `NotFeeding` again marks
/// the start that just took it. Only the close of the node by a take that
/// opened it wakes the helper when a reader was already there, which is
/// why a take refused before any open (the opener limit) does not rest.
/// What rest does not cover: a host that calls no `start` (a window
/// hidden, with no loop) never takes the device the helper let go to it,
/// so a reader that came meanwhile has the module's placeholder until it
/// does; at a hand-over one pass can find the device held by the helper
/// that has just unlocked, which reads as another writer for that pass;
/// a helper that is alive and stuck keeps a host resting while a reader
/// streams its placeholder; while the helper retries a take that fails
/// (it holds its lock for the length of each try), a host whose held take
/// lands inside a try rests for one pass and reads "held" on the next,
/// with a line each time, for as long as the helper's retries go on. Every real camera reads the holding lock's
/// directory from the environment (`XDG_CONFIG_HOME`).
///
/// While another writer holds the device, every start returns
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
/// Taking the device maps every output buffer the module grants, writes
/// the neutral frame into each (zeroing the page-rounded bytes after the
/// picture), and starts the output stream only then: the module allocates
/// its buffers without clearing them, and while `keep_format` is 0 it lets
/// no reader stream before a writer has started its stream. What is left
/// (ADR-0022, "The writer queues mapped buffers"):
///
/// - A device another program left with `keep_format` set lets a reader
///   stream what that program left (its last frames, or uncleared memory
///   if it left no buffers) until the take has cleared the control.
/// - A program can begin to request, map or dequeue the device's buffers
///   without a stream only in the milliseconds between the take's format
///   request and its fill; one that maps in that window keeps what it
///   mapped, memory the module did not clear, for as long as it holds the
///   map, and Garim's takes wait (busy buffers) until it lets go.
/// - When another opener already owns buffers the module grants their
///   count, which can be below the device's own; the buffers beyond it are
///   never written by Garim, as with a `write` writer.
/// - A reader that lags the whole ring of buffers, or copies one while it
///   is written, can get a frame torn between two of Garim's pictures, or
///   a picture and the placeholder (likelier with 1 or 2 buffers); every
///   byte comes from one of Garim's covered pictures or the placeholder.
///
/// Uncleared memory is zeros (dark green in YUYV) on a kernel that zeroes
/// new allocations; otherwise whatever those pages held before, which can
/// be another program's data or a camera frame that was never covered.
/// Only the module clearing its buffers removes it (reported: v4l2loopback
/// issue 678).
pub struct LoopbackCamera {
    inner: Camera<RealNodes>,
}

impl LoopbackCamera {
    /// A stopped camera: the staging buffer, the YUYV buffer and the
    /// timeout image (the neutral frame, converted once) are allocated
    /// here; no device is looked at until [`VirtualCamera::start`]. Fails
    /// with stage `Output`, recovery `Fatal`, when a buffer cannot be
    /// allocated or the image cannot be drawn.
    ///
    /// It reads the environment for the camera helper's holding lock
    /// ([`crate::helper::locks`]), so that it can rest while the helper
    /// holds the device; the lock file itself is first looked at by a take
    /// that ends held.
    pub fn new() -> Result<LoopbackCamera, StageError> {
        let holding_lock = crate::helper::locks().map(|locks| locks.holding);
        Ok(LoopbackCamera {
            inner: Camera::new(RealNodes::new(holding_lock))?,
        })
    }

    /// The camera helper's own camera: as [`LoopbackCamera::new`], without
    /// the holding lock, so it never rests. The helper holds that lock
    /// itself while it holds the device, and a probe by a second open of
    /// the file would read the helper's own lock as "the helper holds".
    pub(crate) fn for_helper() -> Result<LoopbackCamera, StageError> {
        Ok(LoopbackCamera {
            inner: Camera::new(RealNodes::new(None))?,
        })
    }
}

impl LoopbackCamera {
    /// Whether the last [`VirtualCamera::start`] found the device held by
    /// another writer or its buffers busy; false after a take, while
    /// resting, and after any other refusal. The camera helper tells a held
    /// take from a refused one by it.
    pub(crate) fn held(&self) -> bool {
        self.inner.held.is_some()
    }
}

impl Sealed for LoopbackCamera {}

impl VirtualCamera for LoopbackCamera {
    /// As the trait says, with `Dropped` never returned (each frame goes to
    /// the next buffer of the module's ring). While stopped: `NotFeeding`,
    /// and nothing is tried (taking the device is `start`'s). Feeding: the
    /// first frame queued sets the session `Owner`; `Retry` when the
    /// conversion fails (nothing written or queued), or when the copy into
    /// the buffer or its queue fails (the camera closes the device, session
    /// `NotFeeding`, readers `Unknown`, and the next `start` takes it
    /// again); `WaitForDevice` when the device went (session
    /// `DriverAbsent`, readers `Known(0)`).
    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        self.inner.send_with(make)
    }

    /// Always `Ok(NothingToSend)`: sending again is not built for Linux
    /// yet (issue #327), so this transport never holds a frame.
    fn resend(&mut self) -> Result<SendOutcome, StageError> {
        self.inner.resend()
    }

    /// Takes the device: finds the one node with the label, sets the
    /// format, the module's controls and timeout image, subscribes to the
    /// usage event, maps the output buffers, writes the neutral frame into
    /// every one and starts the output stream. `Ok` at once while feeding,
    /// and while resting with the helper's lock still held (nothing
    /// written); otherwise it writes the session `NotFeeding` and tries,
    /// and `Ok` when it now feeds (the session stays `NotFeeding` until the
    /// first frame is queued) or now rests (the session `Owner`, readers
    /// `Known(0)`). `WaitForDevice` with session `NotFeeding` when
    /// another writer holds the device, or its buffers are busy, on every
    /// call until it lets go; `WaitForDevice` with
    /// session `DriverAbsent` and readers `Known(0)` when no node carries
    /// the label, it is not the module's, the module has no usage event, or
    /// the device went; `Restart` (session `NotFeeding`) when two nodes
    /// carry it, the device was made without `exclusive_caps`, the format
    /// is not granted, the image cannot be loaded, mapping, filling or
    /// queueing the buffers or starting the stream fails, or a call fails.
    /// The call that takes the device copies the placeholder (1.8 MB) once
    /// into each of the device's buffers: measured in the Linux test guest
    /// on v4l2loopback 0.15.3, five takes each: 1.8 to 7.0 ms on a device
    /// with the module's default of 2 buffers, 5.2 to 58 ms with 8. While a
    /// fill or queue keeps failing, every call is such a take.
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
    /// Garim's camera helper holds the device for this host: nothing is
    /// open, and the next `start` probes the helper's lock first.
    Resting,
    /// `next` is the buffer the next frame goes to, below `buffers`.
    Feeding {
        node: D,
        buffers: NonZeroU32,
        next: u32,
    },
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
    /// Why the last try found the device held, so that state is logged
    /// when it begins, changes and ends, not on every pass.
    held: Option<Hold>,
    /// The cause of the last refusal logged, so a repeated one is not
    /// logged again; cleared when the device is taken and on `stop`.
    last_refusal: Option<Cause>,
    /// The `errno` of the last failed fill or queue warned, so a repeated
    /// one is not warned again; cleared by a frame sent and by `stop`, not
    /// by a take, which follows every failure.
    queue_trouble: Option<i32>,
    /// The module's version (or the `errno` of its read) last logged at
    /// `info` when the device was taken; `None` until then. Not cleared by
    /// `stop` or a lost device: the module is the same unless reloaded, and
    /// every take reads it again to see a reload.
    logged_version: Option<Result<ModuleVersion, Errno>>,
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
            held: None,
            last_refusal: None,
            queue_trouble: None,
            logged_version: None,
        })
    }

    /// Resting, the helper's lock is probed before anything else: while
    /// it reads held nothing is written, opened or logged; once free, the
    /// take below runs exactly as from `Stopped`.
    fn start(&mut self) -> Result<(), StageError> {
        match self.state {
            State::Feeding { .. } => return Ok(()),
            State::Resting if self.nodes.helper_holds() => return Ok(()),
            State::Resting | State::Stopped => self.state = State::Stopped,
        }
        self.take_path()
    }

    /// Writes the session `NotFeeding` and takes the device. A take held
    /// after an open of the node, with the helper's lock held, rests:
    /// the close of that node is what makes the helper look again when a
    /// reader was already streaming its placeholder (its node watch), so
    /// a take refused before any open (the opener limit) does not rest.
    fn take_path(&mut self) -> Result<(), StageError> {
        self.signals.set_session(SessionState::NotFeeding);
        let outcome = take(&mut self.nodes, &self.placeholder);
        if matches!(outcome, Ok(TakeOutcome::Held { opened: true, .. }))
            && self.nodes.helper_holds()
        {
            self.rest();
            return Ok(());
        }
        self.note_held(match outcome {
            Ok(TakeOutcome::Held { hold, .. }) => Some(hold),
            _ => None,
        });
        match outcome {
            Ok(TakeOutcome::Owner {
                node,
                number,
                buffers,
            }) => {
                let version = self.nodes.module_version();
                self.log_taken(number, buffers, version);
                self.state = State::Feeding {
                    node,
                    buffers,
                    next: 0,
                };
                self.owner_written = false;
                self.last_refusal = None;
                self.signals.set_readers(ReaderCount::Unknown);
                Ok(())
            }
            Ok(TakeOutcome::Held { .. }) => {
                self.signals.set_readers(ReaderCount::Unknown);
                Err(WAIT_FOR_DEVICE)
            }
            Err(refused) => {
                let version = self.nodes.module_version();
                self.log_refusal(refused, version);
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

    /// Garim's helper holds the device for this host. The window draws
    /// `Owner` with `Known(0)` as resting; `Known(0)` is asserted, not
    /// read: a resting host holds no descriptor. The held state is cleared
    /// without its line, so a writer found later is logged afresh.
    fn rest(&mut self) {
        self.state = State::Resting;
        self.held = None;
        self.signals.set_session(SessionState::Owner);
        self.signals.set_readers(ReaderCount::Known(0));
        tracing::info!(
            "Garim's camera helper holds Garim Camera's device; this host rests until it lets go"
        );
    }

    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        let Some(proof) = self.staging.lend_and_check(make)? else {
            return Ok(SendOutcome::NothingToSend);
        };
        let State::Feeding {
            node,
            buffers,
            next,
        } = &mut self.state
        else {
            return Ok(SendOutcome::NotFeeding);
        };
        drain_events(node, &self.signals);
        if !yuyv::convert(proof.bytes(), &mut self.yuyv) {
            // The buffer still holds an older frame, which must not go out;
            // nothing is written or queued, as for any failed hand-off.
            return Err(RETRY);
        }
        // Converted into the camera's own buffer and copied, as Webcamoid
        // does (`VCam::write`, `src/vcam.cpp` L173-193, then `writeFrame`,
        // `v4l2lb/src/vcamv4l2lb.cpp` L912-928 at 0e242328), not in place as
        // `v4l2-ctl` and libcamera do: no slice over a mapping exists, and a
        // reader lagging the whole ring sees a buffer change for the length
        // of a copy, not of a conversion.
        let queued = node
            .fill(*next, &self.yuyv)
            .and_then(|()| node.queue(*next));
        if queued.is_ok() {
            // `next` is below `buffers`, so the sum cannot overflow, and
            // `buffers` is never 0.
            *next = (*next + 1) % buffers.get();
        }
        self.after_queue(queued)
    }

    /// A stub: nothing is ever sendable again here, so `send_with` keeps
    /// [`Staging::lend_and_check`], which never arms the staging buffer.
    /// The real resend is issue #327
    /// (<https://github.com/ndotcom/garim/issues/327>).
    fn resend(&mut self) -> Result<SendOutcome, StageError> {
        Ok(SendOutcome::NothingToSend)
    }

    fn stop(&mut self) {
        self.state = State::Stopped;
        self.signals.set_session(SessionState::NotFeeding);
        self.signals.set_readers(ReaderCount::Unknown);
        self.last_refusal = None;
        self.queue_trouble = None;
    }

    fn signals(&self) -> Signals {
        self.signals.clone()
    }

    /// Logs a held device when that state begins and when it ends: the
    /// host tries on every pass, about thirty times a second.
    fn note_held(&mut self, held: Option<Hold>) {
        if held != self.held {
            match held {
                Some(Hold::Writer) => tracing::info!(
                    "another writer holds Garim Camera's device; it is tried on every pass"
                ),
                Some(Hold::BusyBuffers) => tracing::info!(
                    "Garim Camera's buffers are busy (mapped by another program, or another opener holds the stream); it is tried on every pass"
                ),
                None => tracing::info!("Garim Camera's device is no longer held"),
            }
        }
        self.held = held;
    }

    /// The take at `info` when the module's version differs from the last
    /// one logged here, else at `debug`: a report then names the module it
    /// ran on without a line per pass while a send keeps failing.
    fn log_taken(
        &mut self,
        number: u32,
        buffers: NonZeroU32,
        version: Result<ModuleVersion, Errno>,
    ) {
        let buffers = buffers.get();
        let (shown, version_errno) = version_fields(version);
        if self.logged_version == Some(version) {
            tracing::debug!(
                number,
                buffers,
                version = shown,
                version_errno,
                "Garim Camera's device is taken"
            );
        } else {
            tracing::info!(
                number,
                buffers,
                version = shown,
                version_errno,
                "Garim Camera's device is taken"
            );
            self.logged_version = Some(version);
        }
    }

    /// A refusal is warned once per cause: the host calls `start` again on
    /// every pass while it fails. The warning is deduplicated by cause only,
    /// so a reloaded module refused for the same cause shows its new version
    /// at `debug`.
    fn log_refusal(&mut self, refused: Refused, version: Result<ModuleVersion, Errno>) {
        let (shown, version_errno) = version_fields(version);
        if self.last_refusal == Some(refused.cause) {
            tracing::debug!(cause = ?refused.cause, version = shown, version_errno, "Garim Camera's device was not taken");
        } else {
            tracing::warn!(cause = ?refused.cause, recovery = ?refused.error.recovery, version = shown, version_errno, "Garim Camera's device was not taken");
        }
        self.last_refusal = Some(refused.cause);
    }

    /// A frame filled and queued sets the session `Owner` once. Any error
    /// loses the device, so the host's next `start` takes it again: the one
    /// error a queue can realistically meet, `EINVAL`, means Garim's own
    /// buffer state is wrong, and a take resets it. pyvirtualcam
    /// (`virtual_output.h` L225-229 at 54f28813) and OBS (`v4l2-output.c`
    /// L307-314 at 33.0.3) retry a failed `write` on every frame with no
    /// back-off; the host's every-pass `start` is the same shape, with a
    /// take in place of their `write`.
    fn after_queue(&mut self, queued: Result<(), Errno>) -> Result<SendOutcome, StageError> {
        match queued {
            Ok(()) => {
                self.queue_trouble = None;
                if !self.owner_written {
                    self.signals.set_session(SessionState::Owner);
                    self.owner_written = true;
                }
                Ok(SendOutcome::Sent)
            }
            // The module refuses removal while the device is open, so this
            // is not expected; it is mapped as any device that went.
            Err(Errno(libc::ENODEV | libc::ENXIO)) => {
                self.lose_device(SessionState::DriverAbsent, ReaderCount::Known(0));
                Err(WAIT_FOR_DEVICE)
            }
            Err(errno) => {
                self.log_queue_trouble(errno);
                self.lose_device(SessionState::NotFeeding, ReaderCount::Unknown);
                Err(RETRY)
            }
        }
    }

    /// Warned when the `errno` differs from the last one warned: while a
    /// queue fails on every frame the host takes the device again on every
    /// pass, about thirty times a second.
    fn log_queue_trouble(&mut self, errno: Errno) {
        if self.queue_trouble == Some(errno.0) {
            tracing::debug!(errno = errno.0, "writing or queueing a frame failed again");
        } else {
            tracing::warn!(
                errno = errno.0,
                "writing or queueing a frame failed; Garim Camera's device is taken again"
            );
            self.queue_trouble = Some(errno.0);
        }
    }

    /// The node is closed (dropped with the state) and the signals follow.
    fn lose_device(&mut self, session: SessionState, readers: ReaderCount) {
        self.state = State::Stopped;
        self.signals.set_session(session);
        self.signals.set_readers(readers);
    }
}

/// The module's version as a log field, or the `errno` of its read; a
/// field that is `None` is not recorded.
fn version_fields(
    version: Result<ModuleVersion, Errno>,
) -> (Option<DisplayValue<ModuleVersion>>, Option<i32>) {
    match version {
        Ok(version) => (Some(tracing::field::display(version)), None),
        Err(errno) => (None, Some(errno.0)),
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
