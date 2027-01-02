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
    ALL_TOKENS_REFUSED, CHILD_ENDED, COPY_TORN, DROPPED_WATCH_EXIT, FIRST_NONE, FIRST_OPENED,
    IN_ORDER, IN_OUR_JOB, JOB_FIRST_FAILED, JOB_SECOND_STARTED, PEEK_LAST_WHOLE, PEER_GONE,
    PIPE_ENDED, RECORDS_THEN_END, STREAM_FAILED_OTHER, STREAM_TIMED_OUT, exit_line,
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
    // The child said it was ready (so it holds its handles and will not
    // refuse) and parked before its watch on the host started, so neither
    // its watch nor its channel can end it: when its host is killed, only
    // the closing of the host's job can.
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
    // The child published 1 to 3 and was killed inside the publish of 4,
    // which laps the slot of 1: never a frame of the torn slot, never
    // `Malformed`.
    let lines = run("windows-host-torn", &[]);
    assert!(has(&lines, COPY_TORN), "{lines:?}");
    assert!(has(&lines, PEEK_LAST_WHOLE), "{lines:?}");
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

#[test]
fn nothing_is_inherited() {
    let lines = run("windows-host-nothing-inherited", &[]);
    assert!(has(&lines, PIPE_ENDED), "{lines:?}");
}

#[test]
fn a_wrong_token_is_refused_with_2() {
    let lines = run("windows-host-bad-tokens", &[]);
    assert!(has(&lines, ALL_TOKENS_REFUSED), "{lines:?}");
}

#[test]
fn a_child_that_exits_after_a_record_is_read_then_ended() {
    let lines = run("windows-host-code", &["windows-child-capture-panics"]);
    assert!(has(&lines, RECORDS_THEN_END), "{lines:?}");
}

#[test]
fn a_child_that_exits_before_taking_anything_is_seen_by_its_process() {
    // The unhardened child refuses before it takes a handle: no record,
    // and its end is seen through its process.
    let lines = run("windows-host-code", &["windows-child-unhardened"]);
    assert!(has(&lines, FIRST_NONE), "{lines:?}");
    assert!(has(&lines, CHILD_ENDED), "{lines:?}");
}

#[test]
fn terminate_ends_a_suspended_child() {
    let lines = run("windows-host-terminate-suspended", &[]);
    assert!(has(&lines, CHILD_ENDED), "{lines:?}");
    assert!(has(&lines, &exit_line(5)), "{lines:?}");
}

#[test]
fn terminate_ends_a_child_that_ignores_its_channel() {
    let lines = run("windows-host-terminate-ignoring", &[]);
    assert!(has(&lines, CHILD_ENDED), "{lines:?}");
    assert!(has(&lines, &exit_line(5)), "{lines:?}");
}

#[test]
fn a_dropped_watch_ends_no_child() {
    let lines = run("windows-host-dropped-watch", &[]);
    // Its exit code is the one the role terminated it with after the drop:
    // the drop had not ended it.
    assert!(has(&lines, CHILD_ENDED), "{lines:?}");
    assert!(has(&lines, &exit_line(DROPPED_WATCH_EXIT)), "{lines:?}");
}

#[test]
fn a_start_inside_an_outer_job_with_a_ui_limit_is_in_our_job() {
    let lines = run("windows-host-outer-ui-job", &[]);
    assert!(has(&lines, IN_OUR_JOB), "{lines:?}");
}
