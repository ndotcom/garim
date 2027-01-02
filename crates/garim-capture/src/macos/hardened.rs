// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture child's read-back of its own hardening (ADR-0018's
//! amendment of 2026-12-30, item 2): before it touches anything, the child
//! reads its process's state back and goes on only when it is what the
//! hardening leaves. The handler's address comes from the code that
//! installed it, in this very process (`garim-app`'s `harden`, through
//! `main` and the entry); the check compares that exact address, not a
//! shape, as Firefox compares its own handler (`Sandbox.cpp`).
//!
//! Read on the calling thread: the core limit, the action of each of the
//! nine fatal signals, the thread's signal mask (a child inherits its
//! starter's, and a synchronous fault whose signal is blocked takes the
//! default action: a report, with the handler installed) and the thread's
//! alternate stack (without one a stack overflow dies with a report). The
//! flags are compared by mask: the kernel may report bits the installer did
//! not set. The alternate stack and the mask are read on the CALLING
//! thread, which for the entry is the main thread; a thread the standard
//! library starts gets an alternate stack whenever the main thread has
//! one, and the threads the system starts for AVFoundation's queues have
//! none (ADR-0018's stated limit).
//!
//! The product's calls here read only. What writes is compiled only for
//! the tests and the helper binary: the test handler's install and the
//! core limit it sets with it, and the `cfg(test)` helpers at the end of
//! the file that undo one part of the hardening (a signal set back to its
//! default, a signal blocked, the alternate stack disabled).

#[cfg(any(test, feature = "helper"))]
use crate::process::hardening::MACOS_FATAL_SIGNAL_STATUS;
use crate::process::hardening::{CORE_LIMIT, MACOS_FATAL_SIGNALS};

/// One signal's action as read back.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Action {
    /// The handler's address; `SIG_DFL` (0) or `SIG_IGN` (1) for none.
    pub(crate) handler: usize,
    pub(crate) flags: i32,
}

/// What the read-back found.
#[derive(Clone, Copy, Debug)]
pub(crate) struct State {
    /// Soft, hard.
    pub(crate) core_limit: (u64, u64),
    /// In `MACOS_FATAL_SIGNALS`' order.
    pub(crate) actions: [Action; 9],
    /// One of the nine is in the calling thread's mask.
    pub(crate) any_blocked: bool,
    /// The calling thread has no alternate stack.
    pub(crate) stack_disabled: bool,
}

/// Whether `state` is what the hardening leaves when it installed
/// `handler`: both limits `CORE_LIMIT`; every action's handler is exactly
/// `handler`, with SA_ONSTACK set and SA_SIGINFO clear; none of the nine
/// blocked; an alternate stack. `handler` 0 or 1 (the default action,
/// ignored) never carries.
pub(crate) fn carries_hardening(state: &State, handler: usize) -> bool {
    let a_handler = handler != libc::SIG_DFL && handler != libc::SIG_IGN;
    let limits = state.core_limit == (CORE_LIMIT, CORE_LIMIT);
    let actions = state.actions.iter().all(|action| {
        action.handler == handler
            && action.flags & libc::SA_ONSTACK != 0
            && action.flags & libc::SA_SIGINFO == 0
    });
    a_handler && limits && actions && !state.any_blocked && !state.stack_disabled
}

/// `getrlimit(RLIMIT_CORE)`, `sigaction` with a null new action for each
/// signal, `pthread_sigmask` with a null new set, `sigaltstack` with a
/// null new stack. `None` when a read fails.
fn read() -> Option<State> {
    Some(State {
        core_limit: read_core_limit()?,
        actions: read_actions()?,
        any_blocked: read_any_blocked()?,
        stack_disabled: read_stack_disabled()?,
    })
}

fn read_core_limit() -> Option<(u64, u64)> {
    let mut limit = libc::rlimit {
        rlim_cur: 1,
        rlim_max: 1,
    };
    // SAFETY: `limit` is a local that outlives the call, which writes it.
    let status = unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut limit) };
    (status == 0).then_some((limit.rlim_cur, limit.rlim_max))
}

fn read_actions() -> Option<[Action; 9]> {
    let mut actions = [Action {
        handler: libc::SIG_DFL,
        flags: 0,
    }; 9];
    for (action, signal) in actions.iter_mut().zip(MACOS_FATAL_SIGNALS) {
        let mut old = libc::sigaction::default();
        // SAFETY: `old` is a local the call writes; no new action is given.
        if unsafe { libc::sigaction(signal, std::ptr::null(), &mut old) } != 0 {
            return None;
        }
        *action = Action {
            handler: old.sa_sigaction,
            flags: old.sa_flags,
        };
    }
    Some(actions)
}

/// A membership the call cannot answer counts as blocked.
fn read_any_blocked() -> Option<bool> {
    let mut mask: libc::sigset_t = 0;
    // SAFETY: `mask` is a local the call writes; with a null new set the
    // mask is not changed.
    let status = unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut mask) };
    if status != 0 {
        return None;
    }
    let mut any = false;
    for signal in MACOS_FATAL_SIGNALS {
        // SAFETY: `mask` is a local the call only reads.
        let member = unsafe { libc::sigismember(&mask, signal) };
        any |= member != 0;
    }
    Some(any)
}

fn read_stack_disabled() -> Option<bool> {
    let mut stack = libc::stack_t {
        ss_sp: std::ptr::null_mut(),
        ss_size: 0,
        ss_flags: 0,
    };
    // SAFETY: `stack` is a local the call writes; no new stack is given.
    let status = unsafe { libc::sigaltstack(std::ptr::null(), &mut stack) };
    (status == 0).then_some(stack.ss_flags & libc::SS_DISABLE != 0)
}

/// Whether this process, read now on the calling thread, carries the
/// hardening whose fatal-signal handler is at `handler` (ADR-0018's
/// amendment of 2026-12-30, item 2): both core limits zero, exactly that
/// handler for each of the nine signals on the alternate stack, none of
/// them blocked, and an alternate stack. False when a read fails. Reads
/// only; never panics.
pub fn process_is_hardened(handler: usize) -> bool {
    read().is_some_and(|state| carries_hardening(&state, handler))
}

/// The test handler: its whole body ends the process with the hardening's
/// status.
#[cfg(any(test, feature = "helper"))]
extern "C" fn end_for_a_test(_signal: libc::c_int) {
    // SAFETY: a plain integer argument; the call does not return.
    unsafe { libc::_exit(MACOS_FATAL_SIGNAL_STATUS) }
}

/// Installs the test handler alone for the nine signals, on the alternate
/// stack; its address, or `None` when a call failed.
#[cfg(any(test, feature = "helper"))]
pub(crate) fn install_the_test_handler() -> Option<usize> {
    let handler = end_for_a_test as extern "C" fn(libc::c_int) as usize;
    let action = libc::sigaction {
        sa_sigaction: handler,
        sa_mask: 0,
        sa_flags: libc::SA_ONSTACK,
    };
    for signal in MACOS_FATAL_SIGNALS {
        // SAFETY: `action` is a local that outlives the call, which only
        // reads it; the old action is not asked for.
        if unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) } != 0 {
            return None;
        }
    }
    Some(handler)
}

/// For the tests and the helper's child role only (the helper is not
/// `garim-app` and has no `harden`): the core limit to zero and the test
/// handler for the nine signals, on the alternate stack; the handler's
/// address, or `None` when a call failed. The product never contains it.
#[cfg(any(test, feature = "helper"))]
pub(crate) fn harden_for_a_test() -> Option<usize> {
    let zero = libc::rlimit {
        rlim_cur: CORE_LIMIT,
        rlim_max: CORE_LIMIT,
    };
    // SAFETY: `zero` is a local that outlives the call, which only reads it.
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &zero) } != 0 {
        return None;
    }
    install_the_test_handler()
}

// The calls the own-process tests of `tests/hardened.rs` make to undo one
// part of the hardening after `harden_for_a_test`: each changes this test
// process only, which nextest gives that one test.

/// Sets `signal`'s action back to its default. False when the call failed.
#[cfg(test)]
pub(crate) fn reset_to_default(signal: libc::c_int) -> bool {
    let default = libc::sigaction {
        sa_sigaction: libc::SIG_DFL,
        sa_mask: 0,
        sa_flags: 0,
    };
    // SAFETY: `default` is a local that outlives the call, which only reads
    // it; the old action is not asked for.
    unsafe { libc::sigaction(signal, &default, std::ptr::null_mut()) == 0 }
}

/// Blocks `signal` on the calling thread, or unblocks it. False when a
/// call failed.
#[cfg(test)]
pub(crate) fn block_on_this_thread(signal: libc::c_int, blocked: bool) -> bool {
    let mut set: libc::sigset_t = 0;
    // SAFETY: `set` is a local the calls write and read; the old mask is
    // not asked for.
    unsafe {
        let how = if blocked {
            libc::SIG_BLOCK
        } else {
            libc::SIG_UNBLOCK
        };
        libc::sigemptyset(&mut set) == 0
            && libc::sigaddset(&mut set, signal) == 0
            && libc::pthread_sigmask(how, &set, std::ptr::null_mut()) == 0
    }
}

/// Disables the calling thread's alternate signal stack. The standard
/// library still unmaps the memory when the thread ends. The OS error
/// when the call failed.
#[cfg(test)]
pub(crate) fn disable_this_threads_alternate_stack() -> std::io::Result<()> {
    // The size is checked even for a disable: below the minimum the call
    // fails with ENOMEM (measured on macOS 26.6.2).
    let disabled = libc::stack_t {
        ss_sp: std::ptr::null_mut(),
        ss_size: libc::MINSIGSTKSZ,
        ss_flags: libc::SS_DISABLE,
    };
    // SAFETY: `disabled` is a local that outlives the call, which only reads
    // it; the old stack is not asked for.
    if unsafe { libc::sigaltstack(&disabled, std::ptr::null_mut()) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// The hard core limit, or `None` when it cannot be read.
#[cfg(test)]
pub(crate) fn hard_core_limit() -> Option<u64> {
    let mut limit = libc::rlimit {
        rlim_cur: 1,
        rlim_max: 1,
    };
    // SAFETY: `limit` is a local that outlives the call, which writes it.
    let status = unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut limit) };
    (status == 0).then_some(limit.rlim_max)
}
