// SPDX-License-Identifier: GPL-3.0-or-later
//! A start whose FIRST argument begins `--capture-process=` is a capture
//! process (ADR-0032) and never becomes an application instance: started by
//! hand here, with no host behind it, it is refused with exit code 2 and
//! prints nothing. The argument in any other position is an ordinary bad
//! argument. Each test runs the built product binary in a child process
//! with an empty environment and piped standard handles (as
//! `first_actions.rs` does; its helpers are private to it), so no run can
//! reach a window: every one ends at the refusal or at the usage error.

#![expect(
    clippy::unwrap_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

use std::process::{Command, Output, Stdio};

/// The usage error's log line (`start::run`), without its fields.
const USAGE: &str = "does not accept the argument at this position";

/// The program with an empty environment and `args`.
fn program(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_garim-app"));
    command.env_clear().args(args);
    command
}

/// Runs `command` to its end; its exit code, its standard output and its
/// standard error. A start that does not end is ended by the test runner's
/// own time limit.
fn run(command: &mut Command) -> (Option<i32>, String, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = command.stdin(Stdio::null()).output().unwrap();
    (
        status.code(),
        String::from_utf8_lossy(&stdout).into_owned(),
        String::from_utf8_lossy(&stderr).into_owned(),
    )
}

#[test]
fn capture_start_by_hand_exits_2_and_prints_nothing() {
    let (code, stdout, stderr) = run(&mut program(&["--capture-process=garbage"]));
    assert_eq!(code, Some(2), "{stderr}");
    assert_eq!(stdout, "");
    assert_eq!(stderr, "");
}

#[test]
fn capture_start_with_a_second_argument_exits_2_and_prints_nothing() {
    let (code, stdout, stderr) = run(&mut program(&["--capture-process=garbage", "extra"]));
    assert_eq!(code, Some(2), "{stderr}");
    assert_eq!(stdout, "");
    assert_eq!(stderr, "");
}

/// Only the first argument asks for a capture process; in second position
/// it is an argument the start does not accept.
#[test]
fn capture_argument_in_second_position_is_a_usage_error() {
    let (code, _, stderr) = run(&mut program(&["extra", "--capture-process=garbage"]));
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains(USAGE), "{stderr}");
}

/// A refused capture start leaves the configuration directory as it was:
/// no instance lock, no settings, no log. A FORWARD PIN: it passes without
/// the capture start's look too (today's usage error also comes before the
/// lock and the settings), so it was not seen failing; it guards a later
/// change that would move the look after anything that writes there. A
/// failing run of it is safe: a start that fell through would be refused by
/// `start::parse` as a usage error before the instance lock, a window or
/// the settings, and `HOME` and `XDG_CONFIG_HOME` point at a temporary
/// directory.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn capture_start_leaves_the_configuration_directory_empty() {
    let home = std::env::temp_dir().join(format!(
        "garim-{}-capture-start-leaves-nothing",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir(&home).unwrap();
    let mut command = program(&["--capture-process=garbage"]);
    command.env("HOME", &home).env("XDG_CONFIG_HOME", &home);
    let (code, _, stderr) = run(&mut command);
    let left: Vec<_> = std::fs::read_dir(&home)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(left.is_empty(), "{left:?}");
}

/// The built binary, started as a capture process with a well-formed token
/// and a pipe's read end at descriptor 3 and a write end at 4 (a shell puts
/// its piped standard input and output there), whose writing end this test
/// closes at once: the child ends at the end of the pipe where the 16
/// bytes of its spawn value should be. Exit 1 and not 2 proves that the
/// hardening's read-back, the token's form and the take of the two ends all
/// passed, since each of them refuses with 2 before the pipe is read. It
/// prints nothing and leaves the configuration directory empty.
#[cfg(target_os = "macos")]
#[test]
fn a_capture_start_with_pipes_and_no_value_passes_its_checks_and_ends_at_the_pipes_end() {
    let home = std::env::temp_dir().join(format!(
        "garim-{}-capture-start-with-pipes",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir(&home).unwrap();
    let mut command = Command::new("/bin/sh");
    command
        .env_clear()
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &home)
        .args(["-c", r#"exec "$1" "$2" 3<&0 4>&1"#, "sh"])
        .arg(env!("CARGO_BIN_EXE_garim-app"))
        .arg("--capture-process=me.netwalk.garim.capture.00000000000000000000000000000000")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    drop(child.stdin.take());
    let Output {
        status,
        stdout,
        stderr,
    } = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&stderr).into_owned();
    let left: Vec<_> = std::fs::read_dir(&home)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(status.code(), Some(1), "{stderr}");
    assert_eq!(stderr, "");
    assert!(stdout.is_empty(), "{stdout:?}");
    assert!(left.is_empty(), "{left:?}");
}
