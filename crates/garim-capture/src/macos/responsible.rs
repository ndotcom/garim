// SPDX-License-Identifier: GPL-3.0-or-later
//! Which process the system holds responsible for this one: how the test
//! helper shows that a child of the spawn was disclaimed. It asks only
//! about this process, and its answer carries no pid, so nothing of it can
//! validate a peer (ADR-0032: a pid is never trusted). It is built only
//! with the `helper` feature, which the product never turns on (held by
//! `garim-core/tests/repo_conventions.rs` and CI's feature-tree check), so
//! the product holds no call that names a process by its id. The rows in
//! `tests/peer.rs` pin this module's code line by line.

use std::ffi::CStr;

use super::spawn;

/// The system call that answers which process is responsible for a pid
/// (`libquarantine`, re-exported by libSystem; declared in no SDK header).
const QUERY: &CStr = c"responsibility_get_pid_responsible_for_pid";

/// The query's signature: a pid by value, a pid back, as Chromium's
/// `base/process/process_info_mac.mm` declares it.
type Query = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;

/// Which process the system holds responsible for this one. Carries no
/// pid.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Responsible {
    /// This process itself.
    Itself,
    /// Another process.
    Another,
    /// The query answered -1 (its error, as Chromium's
    /// `base/process/process_info_mac.mm` reads it) or 0, which is read as
    /// a failure too: pid 0 is the kernel's and never a user process's
    /// responsible process.
    Failed,
    /// No loaded image exports the query.
    Missing,
}

/// Asks the system which process is responsible for this one.
pub(super) fn responsible_of_this_process() -> Responsible {
    let Some(symbol) = spawn::system_function(QUERY) else {
        return Responsible::Missing;
    };
    // SAFETY: the symbol of this name has the signature `Query`; it is not
    // null (the lookup checked), and a data pointer from `dlsym` and a
    // function pointer have the same size here.
    let query = unsafe { std::mem::transmute::<*mut libc::c_void, Query>(symbol) };
    // SAFETY: `getpid` takes nothing and cannot fail.
    let own = unsafe { libc::getpid() };
    // SAFETY: takes a pid by value and returns one; no memory is passed.
    let answer = unsafe { query(own) };
    match answer {
        answer if answer <= 0 => Responsible::Failed,
        answer if answer == own => Responsible::Itself,
        _ => Responsible::Another,
    }
}
