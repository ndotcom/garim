// SPDX-License-Identifier: GPL-3.0-or-later
//! Starting a capture process on Windows (ADR-0032): the one job per host,
//! the token and the command line, the start inside the job, and the watch
//! on a process.
//!
//! THE JOB: one per host process, made at the first start that needs it
//! and kept (only a job that was made is kept); its processes are killed
//! when its last handle closes, so a host that ends, however it ends, ends
//! its child. The child is put into the job by the job list attribute,
//! from its first instruction (Chromium's sandbox uses the same form,
//! `sandbox/win/src/startup_information_helper.cc` L152-174 at e63d6632),
//! and checked to be in it after the start.

use std::ffi::{OsStr, OsString};
use std::io;
use std::iter::once;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::sys::{self, Owned, Signalled};
use crate::process::seams::Exited;

/// The exit code a host's terminate gives its child ("ended by its host";
/// the neutral half's codes are 1 to 4; never 259, `STILL_ACTIVE`).
pub(super) const EXIT_TERMINATED: u32 = 5;

/// The argument that carries the token to the child.
pub(super) const TOKEN_ARGUMENT: &str = crate::capture_process::ARGUMENT;

/// What a test may bend; every field is off in [`Hooks::NONE`], the only
/// value the product holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Hooks {
    /// Replaces the answer of the check that the child is in the job.
    pub(crate) in_job_says: Option<bool>,
    /// The first start of this process fails to make the job (the helper
    /// only).
    pub(crate) job_fails_once: bool,
    /// The child tells its host it is ready and parks its main thread
    /// after its watch thread started.
    pub(crate) hang_before_run: bool,
    /// The child tells its host it is ready and parks its main thread
    /// before its watch thread starts: only the job can end it then.
    pub(crate) park_before_watch: bool,
}

/// The `Log` code a parked child sends to say it holds its handles (the
/// two park hooks only; never sent in the product).
pub(crate) const READY_LOG_CODE: u16 = 0x01FF;

impl Hooks {
    /// No hook: the product's value.
    pub(crate) const NONE: Hooks = Hooks {
        in_job_says: None,
        job_fails_once: false,
        hang_before_run: false,
        park_before_watch: false,
    };
}

/// This host's job, once made. The lock is held for the making only.
static JOB: Mutex<Option<Arc<Owned>>> = Mutex::new(None);

/// Whether the helper's one failed making of the job has happened.
#[cfg(feature = "helper")]
static JOB_FAILED_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn fails_this_once(hooks: &Hooks) -> bool {
    #[cfg(feature = "helper")]
    {
        hooks.job_fails_once && !JOB_FAILED_ONCE.swap(true, std::sync::atomic::Ordering::SeqCst)
    }
    #[cfg(not(feature = "helper"))]
    {
        let _ = hooks;
        false
    }
}

/// The host's job: the kept one, or a new one, kept when it was made.
pub(super) fn job(hooks: &Hooks) -> io::Result<Arc<Owned>> {
    let mut kept = JOB.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(job) = kept.as_ref() {
        return Ok(Arc::clone(job));
    }
    if fails_this_once(hooks) {
        return Err(io::Error::other("the job could not be made"));
    }
    let job = Arc::new(sys::job_kill_on_close()?);
    *kept = Some(Arc::clone(&job));
    Ok(job)
}

/// What the child needs to take its handles and check its memory; its
/// form is this backend's: `w1` and seven decimal numbers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Token {
    /// The host's process id.
    pub(super) host: u32,
    /// The section's handle value in the host.
    pub(super) section: u64,
    /// The frame event's handle value in the host.
    pub(super) frame: u64,
    /// The host-to-child event's handle value in the host.
    pub(super) to_child: u64,
    /// The child-to-host event's handle value in the host.
    pub(super) to_host: u64,
    /// The section's length in bytes.
    pub(super) section_bytes: u64,
    /// The ring's length in words.
    pub(super) ring_words: u64,
}

impl Token {
    /// The token's text.
    pub(super) fn value(&self) -> String {
        format!(
            "w1,{},{},{},{},{},{},{}",
            self.host,
            self.section,
            self.frame,
            self.to_child,
            self.to_host,
            self.section_bytes,
            self.ring_words
        )
    }

    /// Reads a token strictly: `w1`, then seven fields of decimal digits
    /// only (no sign, no space), each within `u64` and the first within
    /// `u32`, and nothing more.
    pub(super) fn parse(text: &OsStr) -> Option<Token> {
        let mut fields = text.to_str()?.split(',');
        if fields.next()? != "w1" {
            return None;
        }
        let mut numbers = [0_u64; 7];
        for number in &mut numbers {
            *number = digits(fields.next()?)?;
        }
        if fields.next().is_some() {
            return None;
        }
        let [
            host,
            section,
            frame,
            to_child,
            to_host,
            section_bytes,
            ring_words,
        ] = numbers;
        Some(Token {
            host: u32::try_from(host).ok()?,
            section,
            frame,
            to_child,
            to_host,
            section_bytes,
            ring_words,
        })
    }
}

fn digits(field: &str) -> Option<u64> {
    if field.is_empty() || !field.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    field.parse().ok()
}

/// The child's command line: the executable's path quoted by the rule of
/// `CommandLineToArgvW` (a trailing backslash before the closing quote is
/// doubled), the `arguments` (each one word with no space, tab or quote:
/// empty in the product, the helper's role word in its tests), then the
/// token. `None` for a path with a quote or a word that is not one word.
pub(super) fn command_line(exe: &OsStr, arguments: &[OsString], token: &Token) -> Option<OsString> {
    let quote = u16::from(b'"');
    let path: Vec<u16> = exe.encode_wide().collect();
    if path.contains(&quote) {
        return None;
    }
    let trailing = path
        .iter()
        .rev()
        .take_while(|unit| **unit == u16::from(b'\\'))
        .count();
    let mut line: Vec<u16> = once(quote).chain(path).collect();
    line.extend(std::iter::repeat_n(u16::from(b'\\'), trailing));
    line.push(quote);
    for word in arguments {
        let word: Vec<u16> = word.encode_wide().collect();
        let breaks = [u16::from(b' '), u16::from(b'\t'), quote];
        if word.is_empty() || word.iter().any(|unit| breaks.contains(unit)) {
            return None;
        }
        line.push(u16::from(b' '));
        line.extend(word);
    }
    line.push(u16::from(b' '));
    line.extend(TOKEN_ARGUMENT.encode_utf16());
    line.extend(token.value().encode_utf16());
    Some(OsString::from_wide(&line))
}

/// Starts the child inside `job` and checks that it is in it; a child
/// found outside is terminated and the start fails. A child that refused
/// at once is still in the job to this check: it reads as started and
/// gone, never as a failed start.
pub(super) fn start_child(
    exe: &OsStr,
    line: &OsStr,
    job: &Owned,
    hooks: &Hooks,
) -> io::Result<Owned> {
    let child = sys::start_in_job(exe, line, job)?;
    let inside = match hooks.in_job_says {
        Some(says) => says,
        None => sys::in_job(&child, job).unwrap_or(false),
    };
    if !inside {
        sys::terminate(&child, EXIT_TERMINATED);
        return Err(io::Error::other("the child is not in the job"));
    }
    Ok(child)
}

/// A process seen from another: whether it has exited, a bounded wait, and
/// a terminate. The host's watch on its child and the child's on its host.
pub(crate) struct ProcessWatch {
    process: Owned,
}

impl ProcessWatch {
    /// The watch over `process` (a handle with at least `SYNCHRONIZE`).
    pub(super) fn new(process: Owned) -> ProcessWatch {
        ProcessWatch { process }
    }

    /// The process handle, for a test's or the helper's look.
    #[cfg(any(test, feature = "helper"))]
    pub(super) fn process(&self) -> &Owned {
        &self.process
    }

    /// The handle, for a wait.
    pub(super) fn raw(&self) -> ::windows::Win32::Foundation::HANDLE {
        self.process.raw()
    }
}

impl Exited for ProcessWatch {
    fn has_exited(&self) -> bool {
        sys::exited(&self.process)
    }

    fn wait(&self, timeout: Duration) -> bool {
        sys::wait_any(&[self.process.raw()], timeout) == Signalled::Index(0)
    }

    fn terminate(&self) {
        sys::terminate(&self.process, EXIT_TERMINATED);
    }
}
