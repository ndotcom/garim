// SPDX-License-Identifier: GPL-3.0-or-later
//! The one-camera guard every backend shares: a process opens at most one
//! camera at a time, and a second `open` is `Busy` until the first camera's
//! guard drops.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::SeqCst;

use garim_core::{CaptureErrorKind, StageError};

/// Set while a camera of this process is open (one camera per process).
static OPEN: AtomicBool = AtomicBool::new(false);

/// Holds the process's one open camera; dropping it lets the next open in.
pub(crate) struct OpenGuard(());

impl OpenGuard {
    /// Fails with `capture(Busy)` while another camera of this process is
    /// open: switching devices is drop, then open.
    pub(crate) fn acquire() -> Result<OpenGuard, StageError> {
        OPEN.compare_exchange(false, true, SeqCst, SeqCst)
            .map(|_| OpenGuard(()))
            .map_err(|_| StageError::capture(CaptureErrorKind::Busy))
    }
}

impl Drop for OpenGuard {
    fn drop(&mut self) {
        OPEN.store(false, SeqCst);
    }
}
