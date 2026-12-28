// SPDX-License-Identifier: GPL-3.0-or-later
//! The start request of a host that launchd started for a camera reader
//! (ADR-0012 items 2 and 6): the launch agent's notification event, which
//! the job must take or be started again (`xpc_events(3)`,
//! `launchd.plist(5)`). This runs before the one-instance lock, so the file
//! holds libxpc on a dispatch queue and nothing else; the session read
//! lives in `console.rs` (a source test holds this file to that).

use std::ffi::{CStr, c_char, c_void};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, Once};
use std::time::Duration;

use block2::{Block, RcBlock};

use crate::start::LaunchEvent;

/// The event stream the launch agent's `LaunchEvents` names.
const STREAM: &CStr = c"com.apple.notifyd.matching";

unsafe extern "C" {
    /// libxpc, in libSystem (`xpc/xpc.h`). A null `targetq` is
    /// libdispatch's default target queue. The header leaves a second call
    /// for the same stream undefined.
    fn xpc_set_event_stream_handler(
        stream: *const c_char,
        targetq: *mut c_void,
        handler: *mut Block<dyn Fn(*mut c_void)>,
    );
}

/// The process's one installation of the handler.
static INSTALLED: Once = Once::new();

/// See [`crate::start::take_launch_event`].
pub(crate) fn take_launch_event(bound: Duration) -> LaunchEvent {
    take_once(&INSTALLED, install, bound)
}

/// Runs `install` at most once per `installed` and waits at most `bound`
/// for the first request on the receiver it gives; every later call
/// answers `None` at once, also after an `install` that panicked (it is
/// not run again: the header leaves a second handler undefined).
pub(super) fn take_once(
    installed: &Once,
    install: impl FnOnce() -> Receiver<()>,
    bound: Duration,
) -> LaunchEvent {
    let mut receiver = None;
    installed.call_once_force(|state| {
        if !state.is_poisoned() {
            receiver = Some(install());
        }
    });
    match receiver {
        Some(receiver) if receiver.recv_timeout(bound).is_ok() => LaunchEvent::Taken,
        _ => LaunchEvent::None,
    }
}

/// Installs the handler: it signals the first event and ignores the rest.
/// The block is leaked: the system calls it for the process's life.
fn install() -> Receiver<()> {
    let (sender, receiver) = mpsc::channel();
    let first = Mutex::new(Some(sender));
    let handler: RcBlock<dyn Fn(*mut c_void)> = RcBlock::new(move |_event: *mut c_void| {
        // Taking the event is what consumes it; nothing in it is read.
        if let Some(sender) = first.lock().ok().and_then(|mut first| first.take()) {
            let _ = sender.send(());
        }
    });
    // SAFETY: the stream name is a NUL-terminated static string; the queue
    // may be null (the header's `_Nullable`); the block is a valid heap
    // block of the `xpc_handler_t` shape (one object argument, no result)
    // and is never released, so it outlives every call. `INSTALLED` makes
    // this the process's only call for the stream.
    unsafe {
        xpc_set_event_stream_handler(
            STREAM.as_ptr(),
            std::ptr::null_mut(),
            RcBlock::as_ptr(&handler),
        );
    }
    std::mem::forget(handler);
    receiver
}
