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

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use garim_capture::helper_roles::{
    CHECKER_ADMITTED, CHECKER_NO_SUCH_PEER, CHECKER_NO_SWAP, CHECKER_REFUSED, CHILD_JOINED,
    CHILD_MAPPED_NOTHING, CHILD_NOT_ADMITTED, CHILD_REFUSED, CHILD_WRITTEN, HOST_ADMITTED,
    HOST_NOBODY_CAME, IDENTITY_PREFIX, PATTERN_SEEN, UNCHECKED_ANSWERED,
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
