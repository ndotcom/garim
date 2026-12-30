// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process's entry on macOS (ADR-0032; ADR-0018's amendment of
//! 2026-12-30): the checks a capture start makes, in a pinned order and
//! before it touches anything they guard, and then the camera thread and
//! the main thread's run loop. Every refusal ends the process with 2 by
//! `exit_now`, printing nothing.
//!
//! The order: the hardening the start states, read back from the process
//! itself (`hardened`), before anything else is touched; the token's form,
//! before descriptors 3 and 4 are (a start by hand can inherit a
//! stranger's pipes there, which the take would make non-blocking and read
//! from); the take of the inherited ends, on the main thread before any
//! thread of the mode exists; the camera thread, which serves the backend's
//! child side; and the main thread's run loop, which AVFoundation's
//! notifications need.
//!
//! The first exit code: before the camera thread, refusals (a failed
//! spawn of that thread is one), and 3 for a panic in one of the first
//! steps (a panic during that panic aborts; where the hardening's
//! fatal-signal handler is installed it ends the process with its status,
//! 70); on the camera thread before the neutral loop, `serve`'s 1 and 2,
//! and 3 for a panic there; from the neutral loop on, the loop's own cell
//! decides, with these exceptions. A panic that unwinds out of `serve`
//! after the cell was marked (a panic in the drops at the loop's end) ends
//! the process with 3 whatever stood. A panic in the main thread's own
//! loop code ends it with 3 whatever stood. A panic inside a run-loop or
//! AVFoundation callback cannot unwind through the system's C frames: it
//! aborts, and the fatal-signal handler of the hardening ends the process
//! with its status (70).
//!
//! A refusal prints nothing. A panic prints the runtime's standard panic
//! line to standard error before the exit (a child its host started has
//! `/dev/null` there), so no panic message in this mode may format a
//! device's name or id.

use std::ffi::CString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::thread;

use crate::capture::Capture;
use crate::capture_process::Hardening;
use crate::macos::pipe::{PipeReceiver, PipeSender, PipeWake};
use crate::macos::rendezvous::is_endpoint_name;
use crate::macos::spawn::exit_now;
use crate::macos::{ChildAvFoundation, backend, hardened, pipe, serve_main_thread_until};
use crate::process::child::{EXIT_PANICKED, EXIT_REFUSED, StateSink};

/// The name of the camera thread.
pub(crate) const CAMERA_THREAD: &str = "garim-capture-camera";

/// The endpoint name a capture start's token carries, when the token has
/// exactly its form (`rendezvous::is_endpoint_name`); `None` otherwise.
pub(crate) fn endpoint_name(token: &str) -> Option<CString> {
    if !is_endpoint_name(token) {
        return None;
    }
    CString::new(token).ok()
}

/// Becomes the capture process over the real system, whose cameras report
/// an interruption to the host; never returns.
pub(crate) fn enter_capture_process(token: &str, hardening: Hardening) -> ! {
    enter_with(ChildAvFoundation::new, token, hardening, || ())
}

/// Becomes the capture process over the system `make` builds from the
/// child side's state sink (on the camera thread, so the system need not be
/// `Send`), in the module's order; `on_camera_thread` runs first on the
/// camera thread (the helper's roles use it). Never returns. To be called
/// on the main thread.
pub(crate) fn enter_with<S, M>(
    make: M,
    token: &str,
    hardening: Hardening,
    on_camera_thread: impl FnOnce() + Send + 'static,
) -> !
where
    S: Capture,
    M: FnOnce(StateSink) -> S + Send + 'static,
{
    let (ends, name) = match caught(|| first_steps(token, hardening)) {
        Ok(entered) => entered,
        Err(code) => exit_now(code),
    };
    let camera = thread::Builder::new()
        .name(CAMERA_THREAD.to_owned())
        .spawn(move || {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                on_camera_thread();
                backend::serve(make, ends, &name);
            }));
            exit_now(EXIT_PANICKED)
        });
    if camera.is_err() {
        exit_now(EXIT_REFUSED)
    }
    // With `done` never true the run loop is served for good; only a
    // panic in its own code returns here.
    let _ = catch_unwind(|| serve_main_thread_until(|| false));
    exit_now(EXIT_PANICKED)
}

/// What the entry's first steps hand on: the inherited ends and the
/// endpoint's name.
type Entered = ((PipeSender, PipeReceiver, PipeWake), CString);

/// `run`, with a panic in it turned into the code a panic ends with (3),
/// so that no step before the camera thread leaves through `main` with
/// the runtime's own exit. The closure's captures are not used after a
/// panic: the process ends.
pub(super) fn caught<T>(run: impl FnOnce() -> Result<T, u8>) -> Result<T, u8> {
    catch_unwind(AssertUnwindSafe(run)).unwrap_or(Err(EXIT_PANICKED))
}

/// The entry's steps before the camera thread, in the module's order: the
/// hardening read back, the token's form, the take of the inherited ends.
/// `Err`: the code to end with (2 for every refusal). Its one caller is
/// `enter_with`, first thing on the main thread, before any thread of the
/// mode exists, which the take below relies on.
fn first_steps(token: &str, hardening: Hardening) -> Result<Entered, u8> {
    let Some(handler) = hardening
        .fatal_signal_handler
        .filter(|_| hardening.all_done)
    else {
        return Err(EXIT_REFUSED);
    };
    if !hardened::process_is_hardened(handler) {
        return Err(EXIT_REFUSED);
    }
    let Some(name) = endpoint_name(token) else {
        return Err(EXIT_REFUSED);
    };
    // SAFETY: this is the capture process's entry, on its main thread, and
    // this is its first use of descriptors 3 and 4, which its starter
    // handed it; no thread of the mode exists yet and nothing else in the
    // process owns them.
    let taken = unsafe { pipe::from_inherited() };
    let Ok(ends) = taken else {
        return Err(EXIT_REFUSED);
    };
    Ok((ends, name))
}
