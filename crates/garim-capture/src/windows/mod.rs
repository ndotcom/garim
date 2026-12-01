// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows capture backend on Media Foundation (ADR-0016): an
//! asynchronous source reader on an owner thread per open camera.
//!
//! `open` chooses one native type of the camera; an uncompressed type
//! (NV12, YUY2) is set as it is, a Motion-JPEG one is decoded by the
//! reader (ADR-0016's amendment: converters on), and every setting is read
//! back. Samples arrive on Media Foundation's threads (`callback`), are
//! read in place (`sample`) and converted once into the pool. Errors after
//! open reach every receiver through the callback and the timeout hook.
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
mod sample;
#[cfg(test)]
mod tests;
mod types;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::{Relaxed, Release};
use std::sync::mpsc::sync_channel;
use std::time::Duration;

use garim_core::{FrameSize, StageError};

use self::available::Ready;
use self::callback::{Lost, Shared, timeout_hook};
pub use self::clock::capture_now;
use self::owner::{Command, Configured, DROP_BOUND, Job, OPEN_BOUND, Owner, Trace, other};
use self::types::{Packing, SampleLayout};
use crate::capture::{Capture, CaptureRequest, Device, DeviceFormat, DeviceId, Diagnostics};
use crate::convert::ColourRange;
use crate::handoff::{FrameReceiver, hand_off};
use crate::open_guard::OpenGuard;

/// The Windows camera system, through Media Foundation.
///
/// On a system without Media Foundation (Windows N without the Media
/// Feature Pack, a server without the feature) `devices` lists nothing and
/// `formats` and `open` fail with `capture(Other)` and `Recovery::Fatal`,
/// having called nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct MediaFoundation;

impl Capture for MediaFoundation {
    type Camera = MediaFoundationCamera;

    /// The video capture devices Media Foundation lists, by symbolic link
    /// and friendly name. Activates nothing. `Other` when listing fails.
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
        )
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

/// `open` with the gate, the trace and the wait for the owner's answer
/// passed in (the seams the tests use).
fn open_with(
    gate: Option<Ready>,
    device: &DeviceId,
    request: CaptureRequest,
    trace: Trace,
    bound: Duration,
) -> Result<(MediaFoundationCamera, Vec<FrameReceiver>), StageError> {
    let ready = gate.ok_or(owner::NO_MEDIA_FOUNDATION)?;
    let guard = OpenGuard::acquire()?;
    let (commands, inbox) = sync_channel(1);
    let (lost, listed) = (Arc::new(Lost::default()), Arc::new(AtomicBool::new(true)));
    let ask = commands.clone();
    let hook = timeout_hook(
        Arc::clone(&lost),
        Arc::clone(&listed),
        Box::new(move || {
            let _ = ask.try_send(Command::CheckListed);
        }),
    );
    let (publisher, receivers) = hand_off(request.output_size, request.consumers, Some(hook))?;
    let layout = placeholder_layout(request.output_size);
    let shared = Arc::new(Shared::new(ready, publisher, layout, lost));
    let (answer, answered) = sync_channel(1);
    let (closed_signal, closed) = sync_channel(1);
    let close_asked = Arc::new(AtomicBool::new(false));
    let job = Job {
        ready,
        id: device.0.clone(),
        request,
        shared: Arc::clone(&shared),
        guard: Some(guard),
        listed,
        inbox,
        close_asked: Arc::clone(&close_asked),
        answer,
        closed: closed_signal,
        trace,
        #[cfg(test)]
        scripted: None,
    };
    std::thread::Builder::new()
        .name(String::from("garim-capture-mf"))
        .spawn(move || owner::serve(job))
        .map_err(|_| other())?;
    let owner = Owner {
        commands,
        close_asked,
        closed,
    };
    let Ok(answer) = answered.recv_timeout(bound) else {
        tracing::warn!("the camera did not open within the bound");
        stop_publishing(&shared);
        owner.close_within(Duration::ZERO);
        return Err(other());
    };
    let configured = answer?;
    let camera = MediaFoundationCamera {
        owner,
        shared,
        configured,
    };
    Ok((camera, receivers))
}

/// An open Media Foundation camera. Dropping it asks its owner thread to
/// close and waits at most one second. In the usual case the drop returns
/// with every receiver woken and closed, the reader flushed and released,
/// the device released, and another camera may be opened. If the owner
/// thread takes longer (a driver that does not flush), the drop returns
/// after one second and the owner thread finishes on its own: the device
/// is released eventually, or never (leaked, the camera light may stay
/// on), and until the process restarts this process cannot open another
/// camera (`Busy`).
///
/// Its receivers can get `Busy` from the stream when another program holds
/// the camera: Windows reports it at the first frame, not at open.
pub struct MediaFoundationCamera {
    owner: Owner,
    shared: Arc<Shared>,
    configured: Configured,
}

impl std::fmt::Debug for MediaFoundationCamera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaFoundationCamera")
            .field("active", &self.configured.active)
            .finish_non_exhaustive()
    }
}

/// Stops publishing at once, before waiting for the owner thread, so a
/// stuck owner cannot leave the callback publishing to anyone.
fn stop_publishing(shared: &Shared) {
    shared.closing.store(true, Release);
    drop(shared.take_publisher());
}

impl Drop for MediaFoundationCamera {
    fn drop(&mut self) {
        stop_publishing(&self.shared);
        if !self.owner.close_within(DROP_BOUND) {
            tracing::warn!("the camera did not close within a second; its thread finishes alone");
        }
    }
}

/// What `camera` has seen so far: always `Some` on Windows. Reads only
/// values stored at open and by the callback (the publisher's lock and
/// the layout's lock are each taken briefly, one after the other); calls
/// no Media Foundation object. Never fails.
///
/// `last_buffer_code` and `last_matrix` are the code and the stated matrix
/// of the type the reader's samples are read by, once a sample has
/// arrived (`None` before). The buffer is the one handed to Garim, decoded
/// for a Motion-JPEG camera, so the code equals `requested_code` until the
/// type changes. `flagged` and `undecoded` are always 0 here:
/// `out_of_bounds` is the one count of every refused sample.
pub fn camera_diagnostics(camera: &MediaFoundationCamera) -> Option<Diagnostics> {
    let last = camera.shared.last_layout();
    Some(Diagnostics {
        active: camera.configured.active,
        requested_code: camera.configured.requested_code,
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
