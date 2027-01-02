// SPDX-License-Identifier: GPL-3.0-or-later
//! The product's capture on macOS (ADR-0032): [`MacCapture`], one process
//! capture for the whole process over the macOS backend, made at its
//! first open; everything that opens no camera is [`AvFoundation`]'s.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use garim_core::{CaptureErrorKind, StageError};

use super::backend::{MacBackend, READY_BOUND};
use super::{AvFoundation, capture_now};
use crate::capture::{
    Access, Capture, CaptureRequest, Device, DeviceFormat, DeviceId, Ending, OnArrival, Reopener,
};
use crate::handoff::FrameReceiver;
use crate::process::host::{ProcessCamera, ProcessCapture};
use crate::process::seams::Backend;

/// The one process capture of this process: its gate is the one child at
/// a time.
pub(super) static PROCESS: OnceLock<ProcessCapture<MacBackend, AvFoundation>> = OnceLock::new();

/// The process capture, made at the first call. Making it reads nothing
/// and cannot fail.
fn process() -> &'static ProcessCapture<MacBackend, AvFoundation> {
    PROCESS.get_or_init(|| {
        ProcessCapture::new(
            MacBackend::product(),
            AvFoundation,
            Arc::new(capture_now),
            READY_BOUND,
        )
    })
}

/// The look-up, then the process's open: `device` is looked for in
/// `process`'s own listing, by its exact id. A device that is not listed
/// is `NotFound` and starts no child, as the in-process `open` answers; a
/// listing error is returned as it is and starts no child; otherwise what
/// the process's `open_while` gives for `wanted`. The macOS twin of the
/// Windows module's function of this name: two callers, so not shared.
pub(super) fn open_through<B: Backend, L: Capture + Send + Sync + 'static>(
    process: &ProcessCapture<B, L>,
    device: &DeviceId,
    request: CaptureRequest,
    wanted: &dyn Fn() -> bool,
) -> Result<(ProcessCamera<B>, Vec<FrameReceiver>), StageError> {
    // On macOS the listing never fails (`AvFoundation::devices`); the `?`
    // is the trait's type. It leaves Garim Camera out, as the child's own
    // look-up does, so this refusal and the child's agree.
    let listed = process.devices()?;
    if !listed.iter().any(|known| known.id == *device) {
        return Err(StageError::capture(CaptureErrorKind::NotFound));
    }
    // `wanted` is not asked here: the caller asks directly before it calls,
    // and the process capture asks first thing.
    process.open_while(device, request, wanted)
}

/// The product's capture on macOS (ADR-0032): everything that opens no
/// camera is the in-process backend's ([`AvFoundation`]); a camera is
/// opened in a capture process, one at a time for the whole process.
///
/// Only for a program whose `main` enters the capture process for
/// `--capture-process=` (`capture_process::enter`): the child is the
/// current executable, read again at every start. The child is its own
/// responsible process, judged by its own code, which for this program's
/// own executable is the application's: the camera grant is the
/// application's either way and the child raises no prompt of its own;
/// this process's access question is unchanged.
///
/// `open` fails, before any child is started, with `NotFound` for a
/// device not listed or an id longer than 448 bytes, `Other` for a size
/// no ring holds (an odd width), and `FormatNotOffered` for an odd height
/// (the hand-off's refusal, which comes after the gate's reservation: so
/// while another camera of this process is open an odd height answers
/// `ProcessNotStarted`, and it may first wait for a terminated child); and
/// then as the process capture's `open` does: `ProcessNotStarted` while
/// another camera of this process is open or still starting (the
/// in-process backend answered `Busy` there), after waiting up to
/// [`END_FINAL_BOUND`](crate::END_FINAL_BOUND) for one that was
/// terminated, and when no child could be started or asked to open: the
/// executable's path could not be read, the spawn failed, or the meeting
/// or one of its validations failed within its 10 s (a child that refuses
/// with 2; after the bundle was replaced, either the host's own identity
/// cannot be made, a file overwritten in place or removed, or a child of
/// the new file is started, with no camera grant of the application's (it
/// is judged by its own code), and refused at the meeting: within one look
/// (100 ms) of its exit when it exits, after up to 10 s when it stays
/// alive and silent; until Garim is started again every start does the
/// same); the
/// child's own kind when its open failed (`Permission`, `Busy`,
/// `NotFound`, `FormatNotOffered`, `Other`); `Timeout` when the child has
/// not said it opened within 10 s of the ask, after which it is terminated
/// and nothing starts it again by itself; and `Other` for a child that
/// ended or wrote what a child never writes, and when the reader thread
/// cannot be started. `open_while` fails as `open` does, and with `Other`
/// when the caller's question said no while the open waited: no child is
/// started when it said no before the start; a started child is
/// terminated and its end is reported by `left_behind`. The question cuts
/// the meeting inside the start within one look (100 ms), the start's child
/// killed, and the wait for the child's `Opened`; it does not cut the wait
/// for an earlier child's exit (up to 5 s), and nothing is asked once the
/// child said it opened.
///
/// A limit: a reopen's start is made on the camera's reader thread and
/// waits in the meeting for up to 10 s (`START_BOUND`) for a child that is
/// alive and silent. While it does, the gate is marked as starting, so an
/// open of a camera answers `ProcessNotStarted` at once. An end or a quit
/// of the camera cuts that start within one look; what nothing cuts is the
/// gate's wait for an earlier child's exit. This happens only when a child
/// is slow to come up or never does.
#[derive(Clone, Copy, Debug, Default)]
pub struct MacCapture;

impl Capture for MacCapture {
    type Camera = ProcessCamera<MacBackend>;

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        AvFoundation.devices()
    }

    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        AvFoundation.formats(device)
    }

    fn default_device(&self) -> Result<Option<DeviceId>, StageError> {
        AvFoundation.default_device()
    }

    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(ProcessCamera<MacBackend>, Vec<FrameReceiver>), StageError> {
        open_through(process(), device, request, &|| true)
    }

    fn open_while(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(ProcessCamera<MacBackend>, Vec<FrameReceiver>), StageError> {
        open_through(process(), device, request, wanted)
    }

    /// The process capture's answer, when this process has one. Reads
    /// `PROCESS` without making it: a process that was never asked to open
    /// a camera has no capture process to wait for, and making the host
    /// value here would give it one it never used.
    fn left_behind(&self, now: Instant) -> Option<Box<dyn Ending>> {
        PROCESS.get().and_then(|process| process.left_behind(now))
    }

    fn access_status(&self) -> Access {
        AvFoundation.access_status()
    }

    fn request_access(&self, on_answer: Box<dyn FnOnce(bool) + Send>) -> Access {
        AvFoundation.request_access(on_answer)
    }

    fn reopener(&self, camera: &ProcessCamera<MacBackend>) -> Option<Reopener> {
        process().reopener(camera)
    }

    fn on_arrival(&self, notify: OnArrival) {
        AvFoundation.on_arrival(notify);
    }
}
