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

use std::ffi::OsString;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use garim_core::FrameSize;

use super::channel::{EventWake, QueueReceiver, QueueSender};
use super::memory::{Direction, WinRegion, region_bytes};
use super::policy::WindowsPolicy;
use super::spawn::{self, Hooks, ProcessWatch, Token, command_line, start_child};
use super::sys;
use crate::capture::{DeviceId, WhenGone};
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

    fn start(
        &self,
        size: FrameSize,
        init: &dyn Fn(&[AtomicU64]),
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
        Ok(Started {
            sender: QueueSender::new(Arc::clone(&region), Direction::ToChild, to_child),
            receiver: QueueReceiver::new(
                Arc::clone(&region),
                Direction::ToHost,
                Arc::clone(&watch),
            ),
            wake: EventWake::new(
                ask,
                to_host,
                Some(frame),
                Arc::clone(&watch),
                Arc::clone(&region),
                Direction::ToHost,
            ),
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
