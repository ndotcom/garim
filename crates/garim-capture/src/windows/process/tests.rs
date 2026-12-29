// SPDX-License-Identifier: GPL-3.0-or-later
//! The process backend's tests that need no second capture process. Those
//! that need a real process start this test binary with an argument it
//! refuses, so it exits at once.

mod backend;
mod channel;
mod enter;
mod memory;
mod policy;
mod queue;
mod sequences;
mod spawn;

use std::ffi::OsString;
use std::time::Duration;

use super::sys::{self, Owned, Signalled};

/// A process that has exited: this test binary, started with an option it
/// does not know, which ends it at once.
fn ended_process() -> Owned {
    let exe = std::env::current_exe().unwrap();
    let mut line = OsString::from("\"");
    line.push(exe.as_os_str());
    line.push("\" --no-such-option-of-garims-tests");
    let job = sys::job_kill_on_close().unwrap();
    let process = sys::start_in_job(exe.as_os_str(), &line, &job).unwrap();
    assert_eq!(
        sys::wait_any(&[process.raw()], Duration::from_secs(30)),
        Signalled::Index(0)
    );
    // libtest rejects an unknown option before it runs any test and exits
    // with 101 (the standard library's `library/test/src/lib.rs`,
    // `test_main`: `parse_opts` fails, "error: {msg}", `ERROR_EXIT_CODE`):
    // anything else would mean the stand-in ran this suite.
    assert_eq!(sys::exit_code(&process), Some(101));
    process
}
