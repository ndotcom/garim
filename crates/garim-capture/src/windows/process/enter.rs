// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process's own side on Windows (ADR-0032): its check of its
//! hardening, the token, the handles it takes from its host and checks,
//! the watch on the host, and the neutral loop. Every refusal is code 2
//! and opens no camera.
//!
//! THE EXIT: every way out ends the process through
//! [`sys::end_this_process`]; the child never returns from `main` and
//! never calls `ExitProcess`, whose page says that when the state of the
//! process's threads is not known `TerminateProcess` is the better call
//! (the owner and callback threads may be inside Media Foundation, and a
//! tidy close is the very thing that may hang). Chromium
//! (`Process::TerminateCurrentProcessImmediately`, `process_win.cc:94-102`
//! at e63d6632) and Firefox (`AppShutdown::DoImmediateExit`,
//! `AppShutdown.cpp:299-309` at 1ca1cf98) end their child processes the
//! same way.
//!
//! A host process id reused after the host's death names another process
//! for the child to open: the job ends the child with its host, and behind
//! that the kind and size checks and the ring's start value refuse what is
//! not this start's.
//!
//! No process-wide panic hook: it would run before unwinding and turn the
//! panics that `run_until` and the in-process backend catch into an exit
//! without their `Failed` record.

use std::ffi::OsStr;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::super::MediaFoundation;
use super::channel::{FrameNotify, QueueSender, incoming};
use super::memory::{Direction, WinRegion, region_bytes};
use super::spawn::{Hooks, ProcessWatch, READY_LOG_CODE, Token};
use super::sys::{self, Kind, Owned};
use crate::capture::Capture;
use crate::process::child::{
    ChildSide, EXIT_CHANNEL_ENDED, EXIT_PANICKED, EXIT_REFUSED, Ender, run_until,
};
use crate::process::hardening::{WINDOWS_ERROR_MODE, WINDOWS_FAULT_REPORTING_FLAGS};
use crate::process::records::Record;
use crate::process::seams::{Exited, Sender};

/// The capture mode on Windows, given the token's text and whether the
/// process's own hardening succeeded. Does not return: every way out ends
/// the process, through one [`Ender`], with the first code decided.
pub(crate) fn enter(token: &OsStr, hardened: bool) -> ! {
    let ender = Ender::new(Arc::new(sys::end_this_process));
    ender.end(caught(|| run(token, hardened, Hooks::NONE, &ender)))
}

/// `run`'s code, or [`EXIT_PANICKED`] for a panic that unwinds out of
/// `run`: in the steps before the loop's own catch (for example the
/// hardening read-back, the token, `take`, the set-up of the queues and
/// the watch), or in a drop on its way out. Such a panic then ends the
/// process through the [`Ender`] too, instead of unwinding out of `main`
/// with the runtime's own exit. Only the code `run` would have returned is
/// replaced: a code already marked through the `Ender` stands.
pub(super) fn caught(run: impl FnOnce() -> u8) -> u8 {
    catch_unwind(AssertUnwindSafe(run)).unwrap_or(EXIT_PANICKED)
}

/// The steps of [`enter`] up to its exit, with Media Foundation; returns
/// the code.
fn run(token: &OsStr, hardened: bool, hooks: Hooks, ender: &Ender) -> u8 {
    run_with(&MediaFoundation, token, hardened, hooks, ender)
}

/// The steps of [`enter`] up to its exit, capturing from `system` (Media
/// Foundation in the product, the fake system in the helper's roles).
/// Returns the code for the caller to end with through `ender`, which the
/// host watch and the child's side share, so that a return after the
/// watch has started still carries the first code decided.
pub(super) fn run_with<S: Capture>(
    system: &S,
    token: &OsStr,
    hardened: bool,
    hooks: Hooks,
    ender: &Ender,
) -> u8 {
    if !hardened || !carries_hardening(sys::error_mode(), sys::fault_flags()) {
        return EXIT_REFUSED;
    }
    let Some(token) = Token::parse(token) else {
        return EXIT_REFUSED;
    };
    let Ok(taken) = take(&token) else {
        return EXIT_REFUSED;
    };
    let Taken {
        watch,
        region,
        frame,
        to_child,
        to_host,
    } = taken;
    let region = Arc::new(region);
    let mut sender = QueueSender::new(Arc::clone(&region), Direction::ToHost, Arc::new(to_host));
    let host = Arc::new(ProcessWatch::new(watch));
    // The two parks are test hooks (`Hooks::NONE` in the product, where
    // both branches are a test of a constant `false`); each first tells
    // the host that the child holds its handles.
    if hooks.park_before_watch {
        ready_and_park(&mut sender);
    }
    if watch_the_host(Arc::clone(&host), ender.clone()).is_err() {
        return EXIT_REFUSED;
    }
    if hooks.hang_before_run {
        ready_and_park(&mut sender);
    }
    let Ok(ask) = sys::event() else {
        return EXIT_REFUSED;
    };
    let (receiver, wake) = incoming(
        Arc::clone(&region),
        Direction::ToChild,
        host,
        Arc::new(ask),
        Arc::new(to_child),
        None,
    );
    let side = ChildSide::new(
        region,
        Arc::new(Mutex::new(sender)),
        receiver,
        wake,
        FrameNotify::new(Arc::new(frame)),
        ender.clone(),
    );
    run_until(system, side, hardened)
}

/// Whether the error mode and the fault-reporting flags carry what
/// `garim-app`'s `harden` sets (ADR-0018): the two together kept a full
/// dump from being written in the guest's measurement; they were not
/// measured apart.
pub(super) fn carries_hardening(mode: u32, flags: io::Result<u32>) -> bool {
    mode & WINDOWS_ERROR_MODE == WINDOWS_ERROR_MODE
        && flags.is_ok_and(|flags| {
            flags & WINDOWS_FAULT_REPORTING_FLAGS == WINDOWS_FAULT_REPORTING_FLAGS
        })
}

/// What the child took from its host and checked.
pub(super) struct Taken {
    /// The host's process, with `SYNCHRONIZE` only.
    pub(super) watch: Owned,
    /// The mapped section.
    pub(super) region: WinRegion,
    /// The frame event.
    pub(super) frame: Owned,
    /// The host-to-child event.
    pub(super) to_child: Owned,
    /// The child-to-host event.
    pub(super) to_host: Owned,
}

/// Why the child refuses (code 2); the cause is not told.
#[derive(Debug)]
pub(super) struct Refused;

impl From<io::Error> for Refused {
    fn from(_: io::Error) -> Refused {
        Refused
    }
}

/// Opens the host (the watch FIRST, so that no instant is without it),
/// takes the section and the three events, drops the right to duplicate,
/// checks each one's kind before anything is waited on or mapped
/// (ADR-0032's amendment, point 1; Chromium's `TakeHandleOfType`,
/// `base/win/scoped_handle.cc:85-99` at e63d6632), and maps the section
/// after checking its size against the layout.
pub(super) fn take(token: &Token) -> Result<Taken, Refused> {
    let watch = sys::open_process(token.host, sys::SYNCHRONIZE)?;
    let (section, frame, to_child, to_host) = {
        // Microsoft: this right lets its holder duplicate the process's
        // pseudo-handle with full access; it is held for these four calls.
        let dup = sys::open_process(token.host, sys::DUPLICATE_HANDLES)?;
        (
            sys::take_from(&dup, token.section)?,
            sys::take_from(&dup, token.frame)?,
            sys::take_from(&dup, token.to_child)?,
            sys::take_from(&dup, token.to_host)?,
        )
    };
    if sys::kind_of(&section)? != Kind::Section {
        return Err(Refused);
    }
    for event in [&frame, &to_child, &to_host] {
        if sys::kind_of(event)? != Kind::Event {
            return Err(Refused);
        }
    }
    let ring_words = usize::try_from(token.ring_words).map_err(|_| Refused)?;
    let bytes = usize::try_from(token.section_bytes).map_err(|_| Refused)?;
    if region_bytes(ring_words) != Some(bytes) {
        return Err(Refused);
    }
    let region = WinRegion::new(sys::map(&section, bytes)?, ring_words).map_err(|_| Refused)?;
    Ok(Taken {
        watch,
        region,
        frame,
        to_child,
        to_host,
    })
}

/// Tells the host, by one fixed `Log` record, that the child holds its
/// handles, then parks this thread for good: a test hook's.
fn ready_and_park(sender: &mut QueueSender) -> ! {
    let _ = sender.put(
        &Record::Log {
            code: READY_LOG_CODE,
            numbers: [0; 3],
        }
        .encode(),
    );
    loop {
        thread::park();
    }
}

/// Starts the thread that ends this process with 1 when the host ends (3
/// when its own body panics); it waits on the host and on nothing else. It
/// ends through `ender`: if the cell already holds a code, the watch exits
/// with that code.
fn watch_the_host(host: Arc<ProcessWatch>, ender: Ender) -> io::Result<()> {
    thread::Builder::new()
        .name(String::from("garim-capture-host-watch"))
        .spawn::<_, ()>(move || {
            let waited = catch_unwind(AssertUnwindSafe(|| host.wait(Duration::MAX)));
            ender.end(if waited.is_ok() {
                EXIT_CHANNEL_ENDED
            } else {
                EXIT_PANICKED
            })
        })
        .map(drop)
}
