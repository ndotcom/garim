// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows backend of the capture process (ADR-0032): how a host
//! starts a child, the reopen policy it asks, and the fixed words of the
//! log codes it owns.
//!
//! A start is one process creation and waits on nothing: the section and
//! its view, the ring's header written through `init` BEFORE the child can
//! run, four events (frame, to the child, to the host, and the host's own
//! ask), the command line with the token, the start inside the job, and
//! the check that the child is in it. Every failure before the child
//! exists is a `StartError` (`ProcessNotStarted`); nothing fails after it.
//!
//! [`WindowsCapture`] is the product's capture over this backend: one
//! process capture for the whole process, made at its first open.

use std::ffi::OsString;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use garim_core::{CaptureErrorKind, FrameSize, StageError};

use super::super::owner::OPEN_BOUND;
use super::super::{MediaFoundation, capture_now};
use super::channel::{EventWake, QueueReceiver, QueueSender, incoming};
use super::memory::{Direction, WinRegion, region_bytes};
use super::policy::WindowsPolicy;
use super::spawn::{self, Hooks, ProcessWatch, Token, command_line, start_child};
use super::sys;
use crate::capture::{
    Access, Capture, CaptureRequest, Device, DeviceFormat, DeviceId, Ending, OnArrival, Reopener,
    WhenGone,
};
use crate::handoff::FrameReceiver;
use crate::process::host::{ProcessCamera, ProcessCapture};
use crate::process::policy::ReopenPolicy;
use crate::process::ring::words_for;
use crate::process::seams::{Backend, Region, StartError, Started};

/// The log codes this backend owns, with their fixed words: the lines of
/// the in-process backend that say what ADR-0032 is about. The child sends
/// only the code and numbers; the words are the host's.
const LOG_LINES: [(u16, &str); 3] = [
    (0x0100, "the camera did not open within the bound"),
    (0x0101, "the camera did not close within a second"),
    (
        0x0102,
        "the camera did not flush in time; its objects are leaked",
    ),
];

/// The capture process's backend on Windows.
pub struct WindowsBackend {
    /// Words between the executable and the token: none in the product.
    arguments: Vec<OsString>,
    hooks: Hooks,
}

impl WindowsBackend {
    /// The product's backend: no argument, no hook. Reads nothing.
    pub(crate) fn new() -> WindowsBackend {
        WindowsBackend {
            arguments: Vec::new(),
            hooks: Hooks::NONE,
        }
    }

    /// A backend that starts its children with `arguments` before the
    /// token (the helper's role word) and with `hooks`.
    #[cfg(any(test, feature = "helper"))]
    pub(crate) fn with(arguments: Vec<OsString>, hooks: Hooks) -> WindowsBackend {
        WindowsBackend { arguments, hooks }
    }

    /// Its hooks, for the test that pins the product's.
    #[cfg(test)]
    pub(crate) fn hooks(&self) -> Hooks {
        self.hooks
    }

    /// Its arguments, for the test that pins the product's.
    #[cfg(test)]
    pub(crate) fn arguments(&self) -> &[OsString] {
        &self.arguments
    }
}

fn started<T, E>(result: Result<T, E>) -> Result<T, StartError> {
    result.map_err(|_| StartError)
}

impl Backend for WindowsBackend {
    type Region = WinRegion;
    type Sender = QueueSender;
    type Receiver = QueueReceiver;
    type Wake = EventWake;

    /// Waits on nothing: bounded by one `CreateProcessW`, whose time the
    /// system decides and which is not measured here.
    fn start(
        &self,
        size: FrameSize,
        init: &dyn Fn(&[AtomicU64]),
        // The start waits on nothing, so it asks nothing.
        _still: &dyn Fn() -> bool,
    ) -> Result<Started<WindowsBackend>, StartError> {
        // Read at every start, so no constructor can fail on it.
        let exe = started(std::env::current_exe())?;
        let job = started(spawn::job(&self.hooks))?;
        let ring_words = words_for(size).ok_or(StartError)?;
        let bytes = region_bytes(ring_words).ok_or(StartError)?;
        let section = Arc::new(started(sys::section(bytes))?);
        let view = started(sys::map(&section, bytes))?;
        let [frame, to_child, to_host, ask] = [(); 4].map(|()| sys::event().map(Arc::new));
        let (frame, to_child, to_host, ask) = (
            started(frame)?,
            started(to_child)?,
            started(to_host)?,
            started(ask)?,
        );
        let token = Token {
            host: std::process::id(),
            section: section.value(),
            frame: frame.value(),
            to_child: to_child.value(),
            to_host: to_host.value(),
            section_bytes: bytes as u64,
            ring_words: ring_words as u64,
        };
        let kept = vec![
            section,
            Arc::clone(&frame),
            Arc::clone(&to_child),
            Arc::clone(&to_host),
        ];
        let region = Arc::new(started(WinRegion::new(view, ring_words))?.keeping(kept));
        init(region.words());
        let line = command_line(exe.as_os_str(), &self.arguments, &token).ok_or(StartError)?;
        let child = started(start_child(exe.as_os_str(), &line, &job, &self.hooks))?;
        let watch = Arc::new(ProcessWatch::new(child));
        let (receiver, wake) = incoming(
            Arc::clone(&region),
            Direction::ToHost,
            Arc::clone(&watch),
            ask,
            to_host,
            Some(frame),
        );
        Ok(Started {
            sender: QueueSender::new(Arc::clone(&region), Direction::ToChild, to_child),
            receiver,
            wake,
            region,
            child: watch,
        })
    }

    fn policy(&self, device: &DeviceId, when_gone: WhenGone) -> Box<dyn ReopenPolicy> {
        Box::new(WindowsPolicy::new(device, when_gone))
    }

    fn log_line(&self, code: u16) -> Option<&'static str> {
        LOG_LINES
            .iter()
            .find(|(known, _)| *known == code)
            .map(|(_, line)| *line)
    }
}

/// How long a capture child may take to come up before its own open is
/// counted: from the process's creation until its owner thread begins the
/// open (the loader, `main`'s hardening, the entry's read-back and
/// handles, reading `Open`, and the first load of the three Media
/// Foundation libraries). 10 s: Firefox allows a utility process the same
/// from its spawn to its "init completed"
/// (`dom.ipc.utilityProcess.startup_timeout_ms`, 10000); Chromium's
/// launcher sets no bound and VS Code allows 60 s for each stage of its
/// extension host's start. Not the keeper's `START_ALLOWANCE` (a started
/// loop's first feed) and not the camera filter's `kStartAllowanceMs` (a
/// host's start seen from a reader).
pub(super) const CHILD_START_ALLOWANCE: Duration = Duration::from_secs(10);

/// How long a host waits for its child to say it opened, counted from
/// after the child's process exists: the child's start allowance plus the
/// child's own open bound (`OPEN_BOUND`), so that a child that came up
/// within its allowance answers an open that is slow itself (`Failed`,
/// with its kind) and this wait (`Timeout`) is left for a child that did
/// not come up or does not answer. Near the sum either may come first.
pub(super) const READY_BOUND: Duration = CHILD_START_ALLOWANCE.saturating_add(OPEN_BOUND);

/// The one process capture of this process: its gate is the one child at
/// a time.
static PROCESS: OnceLock<ProcessCapture<WindowsBackend, MediaFoundation>> = OnceLock::new();

/// The process capture, made at the first call. Making it reads nothing
/// and cannot fail.
fn process() -> &'static ProcessCapture<WindowsBackend, MediaFoundation> {
    PROCESS.get_or_init(|| {
        ProcessCapture::new(
            WindowsBackend::new(),
            MediaFoundation,
            Arc::new(capture_now),
            READY_BOUND,
        )
    })
}

/// The look-up, then the process's open: `device` is looked for in
/// `process`'s own listing, by its exact id. A device that is not listed
/// is `NotFound` and starts no child, as the in-process `open` answers; a
/// listing error is returned as it is and starts no child; otherwise what
/// the process's `open_while` gives for `wanted`.
pub(super) fn open_through<B: Backend, L: Capture + Send + Sync + 'static>(
    process: &ProcessCapture<B, L>,
    device: &DeviceId,
    request: CaptureRequest,
    wanted: &dyn Fn() -> bool,
) -> Result<(ProcessCamera<B>, Vec<FrameReceiver>), StageError> {
    let listed = process.devices()?;
    if !listed.iter().any(|known| known.id == *device) {
        return Err(StageError::capture(CaptureErrorKind::NotFound));
    }
    // `wanted` is not asked here: the caller asks directly before it calls,
    // and the process capture asks first thing after the listing. It is not
    // `Send` and is never polled from the listing's thread
    // (`garim-capture-mf`).
    process.open_while(device, request, wanted)
}

/// The product's capture on Windows (ADR-0032): everything that opens no
/// camera is the in-process backend's ([`MediaFoundation`]); a camera is
/// opened in a capture process, one at a time for the whole process.
///
/// Only for a program whose `main` enters the capture process for
/// `--capture-process=` (`capture_process::enter`): the child is the
/// current executable.
///
/// `formats` runs in this process and activates the device to read its
/// types, as listing does (`MediaFoundation::formats`).
///
/// `open` fails, before any child is started, with a listing's own error,
/// `NotFound` for a device not listed or an id longer than 448 bytes,
/// `Other` for a size no ring holds (an odd width), and
/// `FormatNotOffered` for an odd height (the hand-off's refusal); and then
/// as the process capture's `open` does: `ProcessNotStarted` while another
/// camera of this process is open or still starting (the in-process
/// backend answered `Busy` there), after waiting up to
/// [`END_FINAL_BOUND`](crate::END_FINAL_BOUND) for one that was
/// terminated, and when no child could be started or asked to open; the
/// child's own kind when its open failed; `Timeout` when the child has not
/// answered within 20 s (10 s for it to come up and its own 10 s open
/// bound); and `Other` for a child that ended or wrote what a child never
/// writes, and when the reader thread cannot be started. `open_while` fails
/// as `open` does, and with `Other` when the caller's question said no
/// while the open waited: no child is started when it said no before the
/// start; a started child is terminated and its end is reported by
/// `left_behind`. The wait for an earlier child's exit is not cut short by
/// it, and nothing is asked once the child said it opened.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsCapture;

impl Capture for WindowsCapture {
    type Camera = ProcessCamera<WindowsBackend>;

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        MediaFoundation.devices()
    }

    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        MediaFoundation.formats(device)
    }

    fn default_device(&self) -> Result<Option<DeviceId>, StageError> {
        MediaFoundation.default_device()
    }

    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(ProcessCamera<WindowsBackend>, Vec<FrameReceiver>), StageError> {
        open_through(process(), device, request, &|| true)
    }

    fn open_while(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(ProcessCamera<WindowsBackend>, Vec<FrameReceiver>), StageError> {
        open_through(process(), device, request, wanted)
    }

    /// The process capture's answer, when this process has one. Reads
    /// `PROCESS` without making it: a process that opened no camera has no
    /// capture process to wait for, and making the host value here would
    /// give it one it never used.
    fn left_behind(&self, now: Instant) -> Option<Box<dyn Ending>> {
        PROCESS.get().and_then(|process| process.left_behind(now))
    }

    fn access_status(&self) -> Access {
        MediaFoundation.access_status()
    }

    fn request_access(&self, on_answer: Box<dyn FnOnce(bool) + Send>) -> Access {
        MediaFoundation.request_access(on_answer)
    }

    fn reopener(&self, camera: &ProcessCamera<WindowsBackend>) -> Option<Reopener> {
        process().reopener(camera)
    }

    fn on_arrival(&self, notify: OnArrival) {
        MediaFoundation.on_arrival(notify);
    }
}
