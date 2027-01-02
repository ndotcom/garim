// SPDX-License-Identifier: GPL-3.0-or-later
//! The meeting between processes, through the test helper binary
//! `capture-helper`: what needs a second process (a child, a sender that
//! replaces itself) or a second build (a copy of the helper re-signed ad
//! hoc with another identifier, so its code-directory hash differs). Each
//! test asserts only what it set up: the copy's hash must differ from the
//! original's, or the test fails saying the re-signing did not take.
//!
//! Every process a test starts is held by a guard that kills and reaps it
//! when dropped; every wait is on a process's exit (each host role waits
//! for its own child before it exits), never on time. Lines are compared
//! as a set: a host and its child write to separate pipes.

#![cfg(target_os = "macos")]
#![expect(clippy::unwrap_used, reason = "a failed step fails the test")]

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use garim_capture::helper_roles::{
    ASKED, CHECKER_ADMITTED, CHECKER_NO_SUCH_PEER, CHECKER_NO_SWAP, CHECKER_REFUSED,
    CHILD_ALREADY_GONE, CHILD_JOINED, CHILD_MAPPED_NOTHING, CHILD_NOT_ADMITTED, CHILD_REFUSED,
    CHILD_WRITTEN, END_BY_ITSELF, FDS_PREFIX, FRAMES_CROSSED, HOST_ADMITTED, HOST_NOBODY_CAME,
    IDENTITY_PREFIX, INTERRUPTED_BUSY, OPEN_NOT_STARTED, OPEN_TIMED_OUT, OPENED, PATTERN_SEEN,
    PID_PREFIX, READ_END_BLOCKING, READ_END_NOT_BLOCKING, RELAY_PREFIX, RESPONSIBLE_ITSELF,
    SECOND_TAKE_REFUSED, STARTED, STATUS_EXITED_1, STATUS_EXITED_2, STATUS_EXITED_3, STATUS_KILLED,
    UNCHECKED_ANSWERED, VALUE_TAKEN, VALUE_UNREAD, still_there, wait_gone,
};

const HELPER: &str = env!("CARGO_BIN_EXE_capture-helper");

/// A started process, killed and reaped if a test fails before its exit.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs `exe` in `role` with `args`; its standard output, once it exited
/// successfully, as lines.
fn run(exe: &Path, role: &str, args: &[&Path]) -> Vec<String> {
    let child = Command::new(exe)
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

fn identity(exe: &Path) -> String {
    let lines = run(exe, "macos-identity", &[]);
    let line = lines
        .iter()
        .find_map(|l| l.strip_prefix(IDENTITY_PREFIX))
        .unwrap();
    line.to_owned()
}

/// A copy of the helper, re-signed ad hoc with another identifier, in a
/// directory this test made; removed by its exact paths when dropped. The
/// built binary is never touched.
struct ResignedCopy {
    dir: PathBuf,
    exe: PathBuf,
}

impl ResignedCopy {
    fn make(tag: &str) -> ResignedCopy {
        // Unique within this process (the tag and a count, for tests run
        // as threads) and across runs (the process and the time, read only
        // to make the name). A directory that exists is never reused.
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let pid = std::process::id();
        let name = format!("garim-capture-helper-copy-{tag}-{pid}-{count}-{nanos}");
        let dir = std::env::temp_dir().join(name);
        if std::fs::create_dir(&dir).is_err() {
            panic!("the copy's directory could not be made new (it may already exist)");
        }
        let exe = dir.join("capture-helper");
        let copy = ResignedCopy { dir, exe };
        std::fs::copy(HELPER, &copy.exe).unwrap();
        let codesign = Command::new("/usr/bin/codesign")
            .args([
                "-s",
                "-",
                "-f",
                "-i",
                "me.netwalk.garim.capture-helper-copy",
            ])
            .arg(&copy.exe)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let status = Reaped(codesign).0.wait().unwrap();
        assert!(
            status.success(),
            "the re-signing did not take: codesign {status}"
        );
        assert_ne!(
            identity(&copy.exe),
            identity(Path::new(HELPER)),
            "the re-signing did not take: the copy's code hash is the original's"
        );
        copy
    }
}

impl Drop for ResignedCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.exe);
        let _ = std::fs::remove_dir(&self.dir);
    }
}

fn helper() -> &'static Path {
    Path::new(HELPER)
}

#[test]
fn a_helper_child_of_the_same_binary_is_admitted() {
    let lines = run(helper(), "macos-meet-host", &[helper()]);
    assert!(has(&lines, HOST_ADMITTED), "{lines:?}");
    assert!(has(&lines, CHILD_JOINED), "{lines:?}");
}

#[test]
fn host_and_child_of_this_binary_meet_and_share_memory() {
    let lines = run(helper(), "macos-meet-host", &[helper()]);
    assert!(has(&lines, CHILD_WRITTEN), "{lines:?}");
    assert!(has(&lines, PATTERN_SEEN), "{lines:?}");
}

/// The original host with the copy as its child: the host's check drops
/// the copy's request (nobody came) and the copy, never answered, ends on
/// the kernel's notice. A host that answered before checking would make
/// the copy print its own refusal of the host instead.
#[test]
fn a_request_from_a_resigned_copy_is_never_answered() {
    let copy = ResignedCopy::make("never-answered");
    let lines = run(helper(), "macos-meet-host", &[&copy.exe]);
    assert!(has(&lines, HOST_NOBODY_CAME), "{lines:?}");
    assert!(has(&lines, CHILD_NOT_ADMITTED), "{lines:?}");
    assert!(has(&lines, CHILD_MAPPED_NOTHING), "{lines:?}");
    assert!(!has(&lines, HOST_ADMITTED), "{lines:?}");
}

/// The copy answers with real memory without checking; the original child
/// must refuse it by its check (not "no such peer": the copy waits for
/// its child; not "not admitted": an answer did come).
#[test]
fn the_child_refuses_an_answer_from_a_host_of_another_build() {
    let copy = ResignedCopy::make("unchecked-host");
    let lines = run(&copy.exe, "macos-answer-unchecked", &[helper()]);
    assert!(has(&lines, UNCHECKED_ANSWERED), "{lines:?}");
    assert!(has(&lines, CHILD_REFUSED), "{lines:?}");
    assert!(has(&lines, CHILD_MAPPED_NOTHING), "{lines:?}");
}

/// The copy sends, then replaces itself by `exec` with the original in the
/// same process; only then is the held token checked. A check by process
/// id would find the original there and admit it.
#[test]
fn a_token_of_a_sender_that_swapped_itself_is_refused() {
    let copy = ResignedCopy::make("swap");
    let lines = run(helper(), "macos-swap-checker", &[&copy.exe, helper()]);
    assert!(has(&lines, CHECKER_NO_SUCH_PEER), "{lines:?}");
    for wrong in [CHECKER_ADMITTED, CHECKER_REFUSED, CHECKER_NO_SWAP] {
        assert!(!has(&lines, wrong), "{lines:?}");
    }
}

/// The copy as host: its own check drops the original child's request.
/// This shows the copy's host side only; the child's check is shown by
/// `the_child_refuses_an_answer_from_a_host_of_another_build`.
#[test]
fn a_host_of_another_build_never_answers_a_child_of_this_one() {
    let copy = ResignedCopy::make("copy-host");
    let lines = run(&copy.exe, "macos-meet-host", &[helper()]);
    assert!(has(&lines, HOST_NOBODY_CAME), "{lines:?}");
    assert!(has(&lines, CHILD_NOT_ADMITTED), "{lines:?}");
}

#[test]
fn an_unknown_role_exits_64() {
    let mut child = Reaped(
        Command::new(HELPER)
            .arg("--role=nonsense")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    assert_eq!(child.0.wait().unwrap().code(), Some(64));
}

/// Each copy has a directory of its own, also when one test makes two.
#[test]
fn two_copies_made_in_one_process_have_their_own_directories() {
    let first = ResignedCopy::make("twice");
    let second = ResignedCopy::make("twice");
    assert_ne!(first.dir, second.dir);
}
// The capture child's life: the real backend between two processes, with
// a fake camera in the child. A child whose host is killed is watched by
// its pid through a process event (the host is gone, so nobody here can
// reap it: launchd does).

/// Runs `exe` in `role` with string arguments; its lines once it exited
/// successfully.
fn run_words(exe: &Path, role: &str, args: &[&str]) -> Vec<String> {
    let paths: Vec<&Path> = args.iter().map(Path::new).collect();
    run(exe, role, &paths)
}

/// A wait that only a broken implementation reaches the end of.
const LONG: Duration = Duration::from_secs(30);

fn helper_text() -> &'static str {
    HELPER
}

fn pid_in(lines: &[String]) -> i32 {
    lines
        .iter()
        .find_map(|l| l.strip_prefix(PID_PREFIX))
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn a_child_process_opens_and_its_frames_cross() {
    let lines = run_words(
        helper(),
        "macos-process-host",
        &[helper_text(), "macos-capture-child"],
    );
    assert!(has(&lines, OPENED), "{lines:?}");
    assert!(has(&lines, FRAMES_CROSSED), "{lines:?}");
    let ends: Vec<&String> = lines.iter().filter(|l| l.starts_with("end: ")).collect();
    assert_eq!(ends, [END_BY_ITSELF; 3], "{lines:?}");
}

/// A child's interruption, reported on its camera thread inside the
/// neutral loop's wait, crosses the pipe and is `Busy` in the host's
/// mailbox; the child stays: it is not given up (which would end it with
/// 4 or by the terminate) and ends with the channel's 1 only when the
/// host ends the camera.
#[test]
fn a_childs_interruption_is_busy_in_the_hosts_mailbox_and_the_child_stays() {
    let lines = run_words(
        helper(),
        "macos-process-host",
        &[
            helper_text(),
            "host:interrupted",
            "macos-capture-child",
            "interrupted",
        ],
    );
    assert!(has(&lines, OPENED), "{lines:?}");
    assert!(has(&lines, INTERRUPTED_BUSY), "{lines:?}");
    let ends: Vec<&String> = lines.iter().filter(|l| l.starts_with("end: ")).collect();
    assert_eq!(ends, [END_BY_ITSELF; 3], "{lines:?}");
    assert!(has(&lines, STATUS_EXITED_1), "{lines:?}");
}

#[test]
fn a_child_that_does_not_answer_is_terminated() {
    let lines = run_words(
        helper(),
        "macos-process-host",
        &[helper_text(), "host:step", "macos-deaf-child"],
    );
    assert!(has(&lines, OPEN_TIMED_OUT), "{lines:?}");
    assert!(has(&lines, STATUS_KILLED), "{lines:?}");
}

#[test]
fn a_start_whose_child_never_asks_fails_and_the_child_is_ended() {
    let lines = run_words(
        helper(),
        "macos-process-host",
        &[
            helper_text(),
            "host:impatient",
            "macos-deaf-child",
            "no-join",
        ],
    );
    assert!(has(&lines, OPEN_NOT_STARTED), "{lines:?}");
    assert!(has(&lines, STATUS_KILLED), "{lines:?}");
}

/// Starts a host role that holds its child, reads its lines until `last`
/// and the pid have come, checks without waiting that the child is still
/// there, kills the host, and says whether the child went.
fn child_goes_with_its_killed_host(host_words: &[&str], last: &str) -> bool {
    let child = Command::new(HELPER)
        .arg("--role=macos-process-host")
        .args(host_words)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut host = Reaped(child);
    let stdout = host.0.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines();
    let mut seen = Vec::new();
    while !(has(&seen, last) && seen.iter().any(|l| l.starts_with(PID_PREFIX))) {
        let line = lines.next().unwrap().unwrap();
        assert_ne!(line, CHILD_ALREADY_GONE, "{seen:?}");
        seen.push(line);
    }
    let pid = pid_in(&seen);
    assert!(
        still_there(pid),
        "the child was gone before its host: {seen:?}"
    );
    host.0.kill().unwrap();
    host.0.wait().unwrap();
    wait_gone(pid, LONG)
}

/// Killed in three phases. Streaming: the frames that crossed are the
/// sign that the child lived (the neutral half holds it, so the role
/// cannot look). After the start and the request (`gated`): the child was
/// met and SENT its request when its host was killed; this does not show
/// that it sat inside its camera's `open`. After the start alone, before
/// any record. In the last two the role, which holds the child, has seen
/// by a non-blocking reap that it had not exited.
#[test]
fn a_child_whose_host_is_killed_exits() {
    let streaming = [helper_text(), "host:hold", "macos-capture-child"];
    assert!(child_goes_with_its_killed_host(&streaming, FRAMES_CROSSED));
    let gated = [
        helper_text(),
        "host:ask-after-start",
        "macos-capture-child",
        "gated",
    ];
    assert!(child_goes_with_its_killed_host(&gated, ASKED));
    let before_records = [
        helper_text(),
        "host:stop-after-start",
        "macos-capture-child",
    ];
    assert!(child_goes_with_its_killed_host(&before_records, STARTED));
}

/// The host ends itself at its start's first ask, which comes after the
/// spawn and the value's write and before the meeting's first receive:
/// the child it left, in its meeting with no host, goes. Which instant of
/// the child's own coming-up the host left at is not controlled (it may
/// not have read its value yet, or may be asking), and no status is
/// asserted: the child is no longer this test's to reap. The child's
/// side with a living host is shown by
/// `the_real_entry_passes_its_checks_and_ends_at_the_pipes_end`,
/// `the_real_entry_with_a_value_fails_the_meeting` and
/// `a_child_whose_host_is_killed_exits`. The one line is the pid: a host
/// that did not leave at the ask would go on to say more.
#[test]
fn a_child_whose_host_leaves_inside_the_meeting_is_gone() {
    let lines = run_words(
        helper(),
        "macos-process-host",
        &[
            helper_text(),
            "host:leave-in-the-meeting",
            "macos-capture-child",
        ],
    );
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(wait_gone(pid_in(&lines), LONG), "{lines:?}");
}

/// An unhardened child exits 2 before it reads its pipe: the 16 bytes
/// its starter wrote are still there after its exit, and its reading end
/// was not made non-blocking.
#[test]
fn an_unhardened_child_ends_itself_before_it_meets_anyone() {
    let lines = run(helper(), "macos-bare-start", &[helper()]);
    assert!(has(&lines, STATUS_EXITED_2), "{lines:?}");
    assert!(has(&lines, VALUE_UNREAD), "{lines:?}");
    assert!(has(&lines, READ_END_BLOCKING), "{lines:?}");
}

/// `macos-bare-start` with these words after the executable: the child's
/// status and what it left of its pipe.
fn bare_start(words: &[&str]) -> Vec<String> {
    let mut args = vec![helper_text()];
    args.extend_from_slice(words);
    run_words(helper(), "macos-bare-start", &args)
}

/// Refused at the entry's first check, before any descriptor: status 2,
/// the value unread, the reading end still blocking.
fn assert_refused_before_the_pipes(lines: &[String]) {
    assert!(has(lines, STATUS_EXITED_2), "{lines:?}");
    assert!(has(lines, VALUE_UNREAD), "{lines:?}");
    assert!(has(lines, READ_END_BLOCKING), "{lines:?}");
}

/// The child states a hardening it did not make: the read-back refuses
/// the made-up address.
#[test]
fn a_child_that_did_not_harden_itself_is_refused() {
    assert_refused_before_the_pipes(&bare_start(&["child:unhardened"]));
}

/// The child hardened itself, but is told that a step failed.
#[test]
fn a_child_told_it_is_not_hardened_is_refused() {
    assert_refused_before_the_pipes(&bare_start(&["child:told-unhardened"]));
}

/// The child hardened itself, but is told of no handler.
#[test]
fn a_child_told_of_no_handler_is_refused() {
    assert_refused_before_the_pipes(&bare_start(&["child:no-handler-stated"]));
}

/// The host gives the product's one joined argument, and the child takes
/// its name only through the capture start's own parser: a host that gave
/// the prefix and the name as two arguments would make the child end with
/// 9 and the open fail.
#[test]
fn the_joined_argument_reaches_the_child() {
    let lines = run_words(
        helper(),
        "macos-process-host",
        &[helper_text(), "host:joined", "macos-capture-child"],
    );
    assert!(has(&lines, OPENED), "{lines:?}");
    assert!(has(&lines, FRAMES_CROSSED), "{lines:?}");
    let ends: Vec<&String> = lines.iter().filter(|l| l.starts_with("end: ")).collect();
    assert_eq!(ends, [END_BY_ITSELF; 3], "{lines:?}");
}

/// A hardened child whose token is not an endpoint name is refused before
/// it touches descriptors 3 and 4. Its control is
/// `a_well_formed_token_takes_the_pipes`.
#[test]
fn a_malformed_token_leaves_the_pipes_untouched() {
    assert_refused_before_the_pipes(&bare_start(&["child:hardened", "name:garbage"]));
}

/// The control of `a_malformed_token_leaves_the_pipes_untouched`: with a
/// well-formed name nobody checked in, the same child takes its ends,
/// reads the value and fails the meeting.
#[test]
fn a_well_formed_token_takes_the_pipes() {
    let lines = bare_start(&["child:hardened"]);
    assert!(has(&lines, STATUS_EXITED_2), "{lines:?}");
    assert!(has(&lines, VALUE_TAKEN), "{lines:?}");
    assert!(has(&lines, READ_END_NOT_BLOCKING), "{lines:?}");
}

/// The real entry over the real system passes the hardening and the
/// token and ends at its pipe's end, which its starter closed without a
/// value: status 1. No camera is opened: the child ends before the neutral
/// loop.
#[test]
fn the_real_entry_passes_its_checks_and_ends_at_the_pipes_end() {
    let lines = bare_start(&["host:no-value", "child:real"]);
    assert!(has(&lines, STATUS_EXITED_1), "{lines:?}");
}

/// The control of `the_real_entry_passes_its_checks_and_ends_at_the_pipes_end`:
/// the same entry given the value reads it and fails the meeting.
#[test]
fn the_real_entry_with_a_value_fails_the_meeting() {
    let lines = bare_start(&["child:real"]);
    assert!(has(&lines, STATUS_EXITED_2), "{lines:?}");
    assert!(has(&lines, VALUE_TAKEN), "{lines:?}");
}

/// A panic on the camera thread before it serves ends the process with 3.
/// Without the entry's catch the main thread would serve its run loop on:
/// the role's wait for the exit ends at its bound, the role fails, and the
/// child is killed and reaped.
#[test]
fn a_panic_on_the_camera_thread_before_it_serves_exits_3() {
    let lines = bare_start(&["child:panic-early"]);
    assert!(has(&lines, STATUS_EXITED_3), "{lines:?}");
}

/// The helper started in the child's role as any program could, with no
/// descriptor at 3 or 4: through the spawn's own machinery, so that no
/// descriptor of this test process (a jobserver's pipe) can land there.
#[test]
fn a_child_started_by_hand_with_no_pipes_exits_2() {
    let lines = run(helper(), "macos-bare-spawn", &[helper()]);
    assert!(has(&lines, STATUS_EXITED_2), "{lines:?}");
}

/// The inherited ends are taken once: a second take is refused.
#[test]
fn the_inherited_ends_are_taken_only_once() {
    let lines = run_words(
        helper(),
        "macos-relay-host",
        &[helper_text(), "macos-inherit-twice"],
    );
    assert!(
        has(&lines, &format!("{RELAY_PREFIX}{SECOND_TAKE_REFUSED}")),
        "{lines:?}"
    );
}

/// A child of the spawn is its own responsible process: the system judges
/// its use of the camera by its own code, not by the grant of the process
/// that started it. Any other line the child writes is in the message.
#[test]
fn a_spawned_child_is_its_own_responsible_process() {
    let lines = run_words(
        helper(),
        "macos-relay-host",
        &[helper_text(), "macos-responsible"],
    );
    assert!(
        has(&lines, &format!("{RELAY_PREFIX}{RESPONSIBLE_ITSELF}")),
        "{lines:?}"
    );
}

/// A child of the spawn with no ends (the route a program other than the
/// host's backend would take through the spawn's own machinery) is its
/// own responsible process too: the child says so by its exit status,
/// which the host role turns into the same lines as the relayed child's.
/// Any other line (another process, a failed or missing query, a child
/// that never ran its role) is in the message.
#[test]
fn a_child_spawned_without_ends_is_its_own_responsible_process() {
    let lines = run(helper(), "macos-bare-responsible", &[helper()]);
    assert!(has(&lines, RESPONSIBLE_ITSELF), "{lines:?}");
}

/// The copy answers the original child's request with memory, unchecked:
/// the child's check refuses it and the child exits 2. That its camera
/// was never opened follows from the code (the child exits before its
/// loop), not from this test.
#[test]
fn a_child_whose_answer_comes_from_another_build_exits_2() {
    let copy = ResignedCopy::make("unchecked-start");
    let lines = run(&copy.exe, "macos-unchecked-start", &[helper()]);
    assert!(has(&lines, UNCHECKED_ANSWERED), "{lines:?}");
    assert!(has(&lines, STATUS_EXITED_2), "{lines:?}");
}

#[test]
fn the_child_holds_only_its_five_descriptors() {
    let lines = run(helper(), "macos-fds-host", &[helper()]);
    let expected = format!("{FDS_PREFIX} 0 1 2 3 4");
    assert!(has(&lines, &expected), "{lines:?}");
}
