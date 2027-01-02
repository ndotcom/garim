// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows capture backend on Media Foundation (ADR-0016): an
//! asynchronous source reader on an owner thread per open camera.
//!
//! `open` chooses one native type of the camera; an uncompressed type
//! (NV12, YUY2) is set as it is, a Motion-JPEG one is decoded by the
//! reader (ADR-0016's amendment: converters on), and every setting is read
//! back. Samples arrive on Media Foundation's threads (`callback`), are
//! read in place (`sample`) and converted once into the pool. Errors after
//! open reach every receiver through the callback and the timeout hook. A
//! camera can be reopened inside its hand-off (`reopen`).
//!
//! Invariants: `unsafe` stays in this module; every Media Foundation call
//! is behind the gate (`available`) and made on a thread in the
//! multithreaded apartment that started Media Foundation (`owner`), never
//! on the caller's thread; no camera buffer, plane or pixel leaves the
//! callback, and no device name or path is logged; the frame path
//! allocates nothing.

pub(crate) mod available;
mod callback;
mod clock;
mod owner;
pub(crate) mod process;
mod reopen;
mod sample;
#[cfg(test)]
mod tests;
mod types;

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::{Relaxed, SeqCst};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use garim_core::{FrameSize, StageError};

use self::available::Ready;
use self::callback::{Lost, Shared, timeout_hook};
pub use self::clock::capture_now;
use self::owner::{Closed, Command, DROP_BOUND, Job, OPEN_BOUND, Owner, Seams, Trace, other};
use self::reopen::{Counts, Reopen};
use self::types::{Packing, SampleLayout};
use crate::capture::{
    Capture, CaptureRequest, Device, DeviceFormat, DeviceId, Diagnostics, END_FINAL_BOUND,
    EndState, Ending, Ends, Haste, How, Reopener,
};
use crate::convert::ColourRange;
use crate::handoff::{FrameReceiver, hand_off};
use crate::open_guard::OpenGuard;

/// The Windows camera system, through Media Foundation.
///
/// On a system without Media Foundation (Windows N without the Media
/// Feature Pack, a server without the feature) `devices`, `formats` and
/// `open` fail with `capture(Other)` and `Recovery::Fatal`, having called
/// nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct MediaFoundation;

impl Capture for MediaFoundation {
    type Camera = MediaFoundationCamera;

    /// The video capture devices Media Foundation lists, by symbolic link
    /// and friendly name. Activates nothing. `Other` when listing fails or
    /// when Media Foundation is absent (`Fatal`).
    fn devices(&self) -> Result<Vec<Device>, StageError> {
        owner::devices_with(available::ready(), Trace::default(), OPEN_BOUND)
    }

    /// Every native type of the device's first video stream, its code as
    /// the subtype's four characters. Activates the device to read them,
    /// starts no stream and requests no sample. `NotFound` for an id not
    /// listed; `Permission` when access is refused.
    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        owner::formats_with(available::ready(), device, Trace::default(), OPEN_BOUND)
    }

    /// Opens `device` on a new owner thread and waits up to 10 s for it.
    /// Fails with `Busy` while Garim itself still holds or is closing a
    /// camera (this process opens one camera at a time, as on macOS;
    /// stricter than Media Foundation, which refuses only a second
    /// controlling open of the same device); `NotFound` for an id not
    /// listed; `Permission` when access is refused; `FormatNotOffered`
    /// when no native type crops to the output size or the reader does
    /// not keep the type set; `Other` for the rest, the 10 s bound
    /// included (the owner thread then closes what it built).
    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(MediaFoundationCamera, Vec<FrameReceiver>), StageError> {
        open_with(
            available::ready(),
            device,
            request,
            Trace::default(),
            OPEN_BOUND,
            Seams::product(),
        )
    }

    /// Reopens the camera on its owner thread, which rebuilds the whole
    /// device: the same symbolic link, or for `ReopenCause::User` (also
    /// merged into another cause's pass) when it is no longer listed: under
    /// `WhenGone::OpenDefault` the first camera listed (what
    /// `default_device` opens), under `WhenGone::NotFound` no other camera;
    /// `NotFound` through the receivers otherwise. The same camera is the
    /// same symbolic link, compared exactly: a camera that returns under
    /// another link is not followed (a user's reopen under
    /// `WhenGone::OpenDefault` opens it only if it is the first listed).
    /// Microsoft documents that a device's instance id contains serial
    /// number information if the bus supports it, or some kind of location
    /// information ("Instance IDs",
    /// <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/instance-ids>);
    /// the page does not say which a USB camera without a serial number
    /// gets. The symbolic link appears to contain the instance id, so such
    /// a camera is expected to return under another link in another port,
    /// and two such cameras of one model exchanged on one port to read as
    /// the same camera. Neither is measured. A request while
    /// frames arrive, or inside the 4 s warm-up of a reopen that acted and
    /// is unanswered while the device is listed, does nothing. A drain that
    /// does not end leaks the device and closes every receiver for good, as
    /// a close whose flush never comes does.
    fn reopener(&self, camera: &MediaFoundationCamera) -> Option<Reopener> {
        Some(reopen::handle(
            &camera.reopen,
            camera.owner.commands.clone(),
        ))
    }
}

/// The layout `Shared` starts with; replaced by the read-back before the
/// first sample is requested, so no sample is read by it.
fn placeholder_layout(size: FrameSize) -> SampleLayout {
    SampleLayout {
        packing: Packing::Nv12,
        size,
        stride: None,
        range: ColourRange::Limited,
        matrix: None,
    }
}

/// `open` with the gate, the trace, the wait for the owner's answer and
/// the owner's seams passed in (the seams the tests use).
fn open_with(
    gate: Option<Ready>,
    device: &DeviceId,
    request: CaptureRequest,
    trace: Trace,
    bound: Duration,
    seams: Seams,
) -> Result<(MediaFoundationCamera, Vec<FrameReceiver>), StageError> {
    let ready = gate.ok_or(owner::NO_MEDIA_FOUNDATION)?;
    let guard = OpenGuard::acquire()?;
    let owned = OwnerStart {
        trace,
        seams,
        guard: Some(guard),
        ask: ask_the_owner,
    };
    start_owner(ready, device, request, bound, owned)
}

/// What the timeout hook's "ask the owner" is made of, given the owner's
/// channel.
type Asker = fn(SyncSender<Command>) -> Box<dyn Fn() + Send + Sync>;

/// The product's: a listing check posted without waiting.
fn ask_the_owner(commands: SyncSender<Command>) -> Box<dyn Fn() + Send + Sync> {
    Box::new(move || {
        let _ = commands.try_send(Command::CheckListed);
    })
}

/// What an owner thread is started with besides the device and request.
struct OwnerStart {
    trace: Trace,
    seams: Seams,
    guard: Option<OpenGuard>,
    ask: Asker,
}

/// Starts the owner thread for `device` and waits up to `bound` for it to
/// open; on expiry the publishing stops and the owner closes what it built
/// on its own.
fn start_owner(
    ready: Ready,
    device: &DeviceId,
    request: CaptureRequest,
    bound: Duration,
    owned: OwnerStart,
) -> Result<(MediaFoundationCamera, Vec<FrameReceiver>), StageError> {
    let (commands, inbox) = sync_channel(1);
    let listed = Arc::new(AtomicBool::new(true));
    let close_asked = Arc::new(AtomicBool::new(false));
    let ask = (owned.ask)(commands.clone());
    let (shared, counts, receivers) = new_hand_off(ready, &request, &listed, &close_asked, ask)?;
    let reopen = Arc::new(Reopen::new(Arc::clone(&close_asked), counts));
    let (answer, answered) = sync_channel(1);
    let (closed_signal, closed) = sync_channel(1);
    let job = Job {
        ready,
        id: device.0.clone(),
        request,
        shared: Arc::clone(&shared),
        guard: owned.guard,
        listed,
        inbox,
        close_asked: Arc::clone(&close_asked),
        answer,
        closed: closed_signal,
        trace: owned.trace,
        reopen: Arc::clone(&reopen),
        seams: owned.seams,
    };
    std::thread::Builder::new()
        .name(String::from("garim-capture-mf"))
        .spawn(move || owner::serve(job))
        .map_err(|_| other())?;
    let owner = Owner {
        commands,
        close_asked,
        closed: Some(closed),
    };
    let Ok(answer) = answered.recv_timeout(bound) else {
        tracing::warn!("the camera did not open within the bound");
        stop_publishing(&owner, &shared);
        owner.close_within(Duration::ZERO);
        return Err(other());
    };
    answer?;
    let camera = MediaFoundationCamera {
        owner,
        shared,
        reopen,
    };
    Ok((camera, receivers))
}

/// The hand-off with its timeout hook, and the state the callback and the
/// owner share. The hook marks the stream not delivering through the
/// publisher's counters, which exist only once the hand-off does: they are
/// filled into its slot right after.
fn new_hand_off(
    ready: Ready,
    request: &CaptureRequest,
    listed: &Arc<AtomicBool>,
    closed: &Arc<AtomicBool>,
    ask: Box<dyn Fn() + Send + Sync>,
) -> Result<(Arc<Shared>, Counts, Vec<FrameReceiver>), StageError> {
    let lost = Arc::new(Lost::default());
    let slot = Arc::new(OnceLock::new());
    let hook = timeout_hook(
        Arc::clone(&lost),
        Arc::clone(listed),
        Arc::clone(&slot),
        ask,
    );
    let (publisher, receivers) = hand_off(request.output_size, request.consumers, Some(hook))?;
    let counts = Counts::of(&publisher);
    let _ = slot.set(counts.clone());
    let layout = placeholder_layout(request.output_size);
    let shared = Shared::new(ready, publisher, layout, lost, Arc::clone(closed));
    Ok((Arc::new(shared), counts, receivers))
}

/// An open Media Foundation camera. Dropping it asks its owner thread to
/// close and waits at most one second. In the usual case the drop returns
/// with every receiver woken and closed, the reader flushed and released,
/// the device released, and another camera may be opened. If the owner
/// thread takes longer (a driver that does not flush, or a reopen's call
/// in flight: its drain, its activation or its build), the drop returns
/// after one second and the owner thread finishes on its own. A reopen
/// begins no step once it has seen the drop's flag, which it looks at
/// before the drain, before the look-up, around the activation and before
/// the first request; a drop that lands between a look and the step it
/// guards lets that one step begin, and the close then takes down what it
/// finds. No sample is requested and no frame is published after the drop,
/// and the device is released eventually, or never (leaked, the camera
/// light may stay on; ADR-0016), and until the process restarts this
/// process cannot open another camera (`Busy`). The product's camera
/// (`process::WindowsCapture`, ADR-0032) runs this camera in a capture
/// process, which its host terminates instead, so what is leaked there
/// ends with that process when it exits; a child that does not exit after
/// its terminate is ADR-0032's stated limit (its amendment of 2026-12-29,
/// item 10).
///
/// Its receivers can get `Busy` from the stream when another program holds
/// the camera: Windows reports it at the first frame, not at open.
pub struct MediaFoundationCamera {
    owner: Owner,
    shared: Arc<Shared>,
    reopen: Arc<Reopen>,
}

impl std::fmt::Debug for MediaFoundationCamera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let active = self.shared.configured().map(|configured| configured.active);
        f.debug_struct("MediaFoundationCamera")
            .field("active", &active)
            .finish_non_exhaustive()
    }
}

/// Stops at once, before waiting for the owner thread: the drop's flag
/// first (every reopen handle and every later step of the owner read it,
/// and no sample is requested from then on), then the publisher, so a
/// stuck owner cannot leave the callback publishing to anyone.
fn stop_publishing(owner: &Owner, shared: &Shared) {
    owner.close_asked.store(true, SeqCst);
    drop(shared.take_publisher());
}

/// The close is the owner thread's, and its signal says how it ended:
/// `end` stops publishing at once, asks the owner to close without
/// waiting, and watches that signal. `Ended` once the owner released its
/// objects and the guard (not that the device is off: the Frame Server can
/// keep it for its clients); `NotEnded` for good when the close leaked
/// (the guard is then held until the process ends, and the next open is
/// `Busy`; the product's camera, in a capture process, ends that process
/// instead, ADR-0032) or the thread ended without a signal; `NotEnded` from
/// [`crate::END_FINAL_BOUND`] while the close is still under way, and
/// `Ended` if it later releases. The camera's drop after an `end` does not
/// wait. An `open` that timed out returns no camera while its owner thread
/// goes on and may still open the device, then close it, leak it or hang;
/// nothing ends that device, and nothing reports it.
impl Ends for MediaFoundationCamera {
    fn end(mut self: Box<Self>, _haste: Haste, now: Instant) -> Box<dyn Ending> {
        stop_publishing(&self.owner, &self.shared);
        self.owner.ask_to_close();
        // Only an end takes the receiver, and it consumes the camera; one
        // that was somehow gone reads as disconnected: `NotEnded`.
        let closed = (self.owner.closed.take()).unwrap_or_else(|| sync_channel(0).1);
        Box::new(WindowsEnding {
            started: now,
            closed,
            known: None,
        })
    }
}

/// The [`Ending`] of a Media Foundation camera: reads the owner's signal.
struct WindowsEnding {
    started: Instant,
    closed: Receiver<Closed>,
    /// The outcome once the signal said it; it never changes after.
    known: Option<EndState>,
}

impl Ending for WindowsEnding {
    fn state(&mut self, now: Instant) -> EndState {
        if let Some(known) = self.known {
            return known;
        }
        let known = match self.closed.try_recv() {
            Ok(Closed::Released) => EndState::Ended(How::ByItself),
            Ok(Closed::Leaked) | Err(TryRecvError::Disconnected) => EndState::NotEnded,
            Err(TryRecvError::Empty) => {
                let late = now.saturating_duration_since(self.started) >= END_FINAL_BOUND;
                return if late {
                    EndState::NotEnded
                } else {
                    EndState::Ending
                };
            }
        };
        self.known = Some(known);
        known
    }
}

impl Drop for MediaFoundationCamera {
    fn drop(&mut self) {
        stop_publishing(&self.owner, &self.shared);
        if !self.owner.close_within(DROP_BOUND) {
            tracing::warn!("the camera did not close within a second; its thread finishes alone");
        }
    }
}

/// What `camera` has seen so far: always `Some` for an open camera on
/// Windows. Reads only the configuration of the current session (a
/// reopen's from its first request on; after a reopen's build failed, the
/// last one made) and values the callback stored (the configuration's,
/// the publisher's and the layout's locks are each taken briefly, one
/// after the other); calls no Media Foundation object. Never fails.
///
/// `last_buffer_code` and `last_matrix` are the code and the stated matrix
/// of the type the reader's samples are read by, once a sample of the
/// current session has arrived (`None` before, and after a reopen until its
/// first sample). The buffer is the one handed to Garim, decoded
/// for a Motion-JPEG camera, so the code equals `requested_code` until the
/// type changes. `flagged` and `undecoded` are always 0 here:
/// `out_of_bounds` is the one count of every refused sample.
pub fn camera_diagnostics(camera: &MediaFoundationCamera) -> Option<Diagnostics> {
    let configured = camera.shared.configured()?;
    let last = camera.shared.last_layout();
    Some(Diagnostics {
        active: configured.active,
        requested_code: configured.requested_code,
        last_buffer_code: last.map(|layout| layout.packing.code()),
        last_matrix: last.and_then(|layout| layout.matrix),
        pool_drops: camera.shared.pool_drops(),
        late_drops: 0,
        unknown_code: 0,
        out_of_bounds: camera.shared.skipped.load(Relaxed),
        flagged: 0,
        undecoded: 0,
    })
}

/// Sleeps in slices of 250 ms until `done` returns `true` between two
/// slices: Media Foundation needs no run loop on the main thread. Never
/// fails.
pub fn serve_main_thread_until(mut done: impl FnMut() -> bool) {
    while !done() {
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Test hook for `tests/delay_load.rs` (test-only feature `fake`): whether
/// `mf.dll`, `mfplat.dll` and `mfreadwrite.dll`, in that order, are loaded
/// in this process. Never loads them.
#[cfg(feature = "fake")]
#[doc(hidden)]
#[must_use]
pub fn media_foundation_libraries_loaded() -> [bool; 3] {
    available::loaded()
}
