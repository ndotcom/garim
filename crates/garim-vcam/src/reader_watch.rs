// SPDX-License-Identifier: GPL-3.0-or-later
//! The reader count of Garim Camera for a host with no loop (ADR-0012,
//! amendment of 2026-12-02): one watch per host process, made at start-up
//! and kept until exit, that keeps the count current with no feed and no
//! stream. It handles no frame and opens no camera.
//!
//! Invariant: a count that cannot be read is [`ReaderCount::Unknown`],
//! never zero, so the host never opens the camera on it (ADR-0012 rule 2).

use crate::camera::ReaderCount;
#[cfg(any(test, feature = "fake"))]
use crate::camera::Signals;

/// The reader count of Garim Camera for a host with no loop (ADR-0012
/// rule 2). Made by [`system_reader_watch`] where this system has a watch,
/// or by `fake::reader_watch` in tests; it exists on every system so the
/// host can name it without `cfg`.
pub struct ReaderWatch {
    inner: Inner,
}

/// Where the count comes from. With neither variant compiled (a system
/// with no watch, outside tests) no `ReaderWatch` can be made.
enum Inner {
    #[cfg(target_os = "macos")]
    System(crate::macos::Supervisor),
    #[cfg(any(test, feature = "fake"))]
    Fixed(Signals),
}

impl ReaderWatch {
    #[cfg(target_os = "macos")]
    pub(crate) fn system(supervisor: crate::macos::Supervisor) -> ReaderWatch {
        ReaderWatch {
            inner: Inner::System(supervisor),
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub(crate) fn fixed(signals: Signals) -> ReaderWatch {
        ReaderWatch {
            inner: Inner::Fixed(signals),
        }
    }

    /// `Known(n)` as the driver last published it; `Unknown` while Garim
    /// Camera is absent, not alive, or its count could not be read, and
    /// until the watch's first look has run. A count is never older than
    /// 10 s: 5 s between looks, and unknown once two looks were missed.
    /// The 10 s count the time the computer is awake: the count from before
    /// a sleep stands until the first look after wake. A look that takes
    /// longer than 5 s makes the count `Unknown` for that gap, so the camera
    /// is not opened on it. Any thread; never blocks.
    pub fn readers(&self) -> ReaderCount {
        match self.inner {
            #[cfg(target_os = "macos")]
            Inner::System(ref supervisor) => supervisor.readers(),
            #[cfg(any(test, feature = "fake"))]
            Inner::Fixed(ref signals) => signals.readers(),
        }
    }
}

/// This system's reader watch: `None` here, since this system has no
/// watch yet (Windows and Linux get theirs with their host-start tasks,
/// ADR-0012); the host then behaves as it did without one.
#[cfg(not(target_os = "macos"))]
pub fn system_reader_watch() -> Option<ReaderWatch> {
    None
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn system_reader_watch_is_none_here() {
        assert!(system_reader_watch().is_none());
    }
}
