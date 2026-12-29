// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process across real processes on Windows (ADR-0032),
//! through the test helper binary `capture-helper`: a host role started
//! by the test starts the helper again as its capture child, inside its
//! job. No camera: the children capture from the fake system.
//!
//! Every process a test starts is held by a guard that kills and waits for
//! it when dropped. Every child a host role starts is in that role's
//! kill-on-close job, so it ends when its host ends, however the test
//! ends; the one host a role starts outside a job (`windows-outer`'s)
//! reads its standard input to its end, which comes when the outer role
//! ends. Every wait inside a role is bounded (30 s, 60 s for the stress
//! row) and says which state it reached, so the test's read of the role's
//! output ends within those bounds.

#![cfg(windows)]
#![expect(clippy::unwrap_used, reason = "a failed step fails the test")]

use std::io::Read;
use std::process::{Child, Command, Stdio};

use garim_capture::windows_helper_roles::{
    CHILD_ENDED, FIRST_NONE, FIRST_OPENED, IN_ORDER, JOB_FIRST_FAILED, JOB_SECOND_STARTED,
    PEER_GONE, STREAM_FAILED_OTHER, STREAM_TIMED_OUT, TORN, exit_line,
};

const HELPER: &str = env!("CARGO_BIN_EXE_capture-helper");

/// A started process, killed and waited for if a test fails before its
/// exit.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs the helper in `role` with `args`; its standard output, once it
/// exited successfully, as lines.
fn run(role: &str, args: &[&str]) -> Vec<String> {
    let child = Command::new(HELPER)
        .arg(format!("--role={role}"))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Reaped(child);
    let mut text = String::new();
    child
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    let status = child.0.wait().unwrap();
    assert!(status.success(), "{role} exited {status}: {text}");
    text.lines().map(str::to_owned).collect()
}

fn has(lines: &[String], line: &str) -> bool {
    lines.iter().any(|l| l == line)
}

#[test]
fn closing_the_job_ends_the_child() {
    let lines = run("windows-outer", &["job-ends"]);
    assert!(has(&lines, CHILD_ENDED), "{lines:?}");
}

#[test]
fn a_child_whose_host_died_ends_itself_with_1() {
    // The outer role holds a duplicate of the host's job, so only the
    // child's own watch on its host can end it.
    let lines = run("windows-outer", &["host-dies"]);
    assert!(has(&lines, CHILD_ENDED), "{lines:?}");
    assert!(has(&lines, &exit_line(1)), "{lines:?}");
}

#[test]
fn a_record_crosses_between_two_processes_each_way() {
    // The host's `Start`, chunks and `Open` reach the child, which opens
    // the fake camera and answers `Opened`; the host's end then ends it.
    let lines = run("windows-host-code", &["windows-child-silent"]);
    assert!(has(&lines, FIRST_OPENED), "{lines:?}");
    assert!(has(&lines, &exit_line(1)), "{lines:?}");
}

#[test]
fn a_child_that_is_not_hardened_is_refused_with_2() {
    let lines = run("windows-host-code", &["windows-child-unhardened"]);
    assert!(has(&lines, FIRST_NONE), "{lines:?}");
    assert!(has(&lines, &exit_line(2)), "{lines:?}");
}

#[test]
fn a_panic_on_the_childs_main_thread_ends_it_with_3() {
    let lines = run("windows-host-code", &["windows-child-open-panics"]);
    assert!(has(&lines, FIRST_NONE), "{lines:?}");
    assert!(has(&lines, &exit_line(3)), "{lines:?}");
}

#[test]
fn a_panic_on_the_childs_capture_thread_ends_it_with_4() {
    // A process-wide panic hook added by mistake would end the child
    // before its `Failed` record, with another code.
    let lines = run("windows-host-code", &["windows-child-capture-panics"]);
    assert!(has(&lines, FIRST_OPENED), "{lines:?}");
    assert!(has(&lines, &exit_line(4)), "{lines:?}");
}

#[test]
fn a_child_killed_inside_a_publish_leaves_a_torn_slot_then_the_peers_end() {
    let lines = run("windows-host-torn", &[]);
    assert!(has(&lines, TORN), "{lines:?}");
    assert!(has(&lines, PEER_GONE), "{lines:?}");
}

#[test]
fn ten_thousand_frames_cross_two_processes_in_order() {
    let lines = run("windows-host-stream", &["windows-child-frames"]);
    assert!(has(&lines, IN_ORDER), "{lines:?}");
}

#[test]
fn a_job_that_cannot_be_made_is_a_start_error_and_the_next_start_tries_again() {
    let lines = run("windows-host-job-fails", &[]);
    assert!(has(&lines, JOB_FIRST_FAILED), "{lines:?}");
    assert!(has(&lines, JOB_SECOND_STARTED), "{lines:?}");
}

#[test]
fn a_child_that_opens_and_sends_nothing_gives_timeout() {
    let lines = run("windows-host-stream", &["windows-child-silent"]);
    assert!(has(&lines, STREAM_TIMED_OUT), "{lines:?}");
}

#[test]
fn a_child_that_dies_mid_stream_fails_the_stream_at_once() {
    let lines = run("windows-host-stream", &["windows-child-dies"]);
    assert!(has(&lines, STREAM_FAILED_OTHER), "{lines:?}");
    // At once: no receiver's wait timed out before the error came.
    assert!(!has(&lines, STREAM_TIMED_OUT), "{lines:?}");
}
