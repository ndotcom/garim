// SPDX-License-Identifier: GPL-3.0-or-later
//! The `platform` module's own test, through the built program: on Linux
//! the program settles its environment by starting itself again once
//! (ADR-0010). Linux only, as that module's Linux part is.
//!
//! Each test runs the debug binary with an empty environment plus the
//! variables and the arguments it names. "Started again once" is counted by
//! the hardening report, which every process image logs: its first step's
//! line appears once per image. The session bus address names no socket,
//! so the accessibility query fails at once and accessibility is off.
//! `argv[0]` is not observable from outside and is not tested here.
//!
//! Every test in which a wrong build could reach the idle mode with a
//! settled environment (the two restart tests and the forged-marker test)
//! hands the program an argument it does not accept, so a build that keeps
//! its arguments never reaches a mode that opens a window: a correct build
//! stops where the test expects, and one that took the forged marker as
//! settled stops at the usage error. A build that lost the arguments on the
//! restart would reach the idle mode instead.
//! `without_a_display_nothing_is_started_again` passes no argument, since
//! its line is written only in the idle mode. An image that kept starting
//! itself again would hang its test: nextest ends it (`.config/nextest.toml`),
//! plain `cargo test` does not.

#![cfg(target_os = "linux")]
#![expect(
    clippy::unwrap_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

use std::process::{Command, Output};

use garim_app::i18n::{Locale, Strings};
use garim_app::platform::SYSTEM;

const SETTLED: &str = "start environment settled x11=false session_bus=true accessibility=false";
const NOT_USABLE: &str = "start environment not usable";
/// The first step of `harden::harden` on Linux, as `start::report` logs it.
const FIRST_STEP: &str = "step=NotDumpable";
const SESSION: &str = "unix:path=/nonexistent/garim-test/bus";

/// The program with an empty environment.
fn program() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_garim-app"));
    command.env_clear();
    command
}

/// The program with a Wayland display and a session bus that does not
/// exist.
fn on_wayland() -> Command {
    let mut command = program();
    command
        .env("WAYLAND_DISPLAY", "wayland-test")
        .env("DBUS_SESSION_BUS_ADDRESS", SESSION);
    command
}

/// Runs `command`; its exit code and its stderr.
fn outcome(command: &mut Command) -> (Option<i32>, String) {
    let Output { status, stderr, .. } = command.output().unwrap();
    (status.code(), String::from_utf8_lossy(&stderr).into_owned())
}

fn count(text: &str, line: &str) -> usize {
    text.lines().filter(|held| held.contains(line)).count()
}

/// How many lines of `stderr` are exactly the user's start line `id` in
/// English: the children here set no language variable, so the system
/// reports none and the locale falls back to `en`.
fn start_line_count(stderr: &str, id: &str) -> usize {
    let text = Strings::for_system(Locale::En, SYSTEM).label(id);
    stderr.lines().filter(|line| *line == text).count()
}

/// Proves the program started itself again once and kept the arguments in
/// their positions: a debug build accepts `--self-check` at position 1 and
/// stops at the unknown argument at position 2.
fn assert_started_again_once(command: &mut Command) {
    let (code, stderr) = outcome(command.args(["--self-check", "--garim-test-unknown"]));
    assert_eq!(code, Some(2), "{stderr}");
    assert_eq!(count(&stderr, SETTLED), 1, "{stderr}");
    assert_eq!(count(&stderr, FIRST_STEP), 2, "{stderr}");
    assert_eq!(
        count(&stderr, "does not accept the argument"),
        1,
        "{stderr}"
    );
    assert!(stderr.contains("position=2"), "{stderr}");
    assert!(!stderr.contains("unix:"), "{stderr}");
    assert!(!stderr.contains("/nonexistent"), "{stderr}");
}

#[test]
fn with_a_wayland_display_the_program_starts_itself_once() {
    assert_started_again_once(&mut on_wayland());
}

#[test]
fn without_a_display_nothing_is_started_again() {
    let (code, stderr) = outcome(&mut program());
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(
        start_line_count(&stderr, "start-no-local-display"),
        1,
        "{stderr}"
    );
    let not_usable: Vec<&str> = stderr
        .lines()
        .filter(|line| line.contains(NOT_USABLE))
        .collect();
    assert_eq!(not_usable.len(), 1, "{stderr}");
    assert!(not_usable[0].contains("NoLocalDisplay"), "{stderr}");
    assert_eq!(count(&stderr, FIRST_STEP), 1, "{stderr}");
}

#[test]
fn a_guard_of_another_process_is_ignored() {
    let mut command = on_wayland();
    command.env("GARIM_ENV_SETTLED", "1");
    assert_started_again_once(&mut command);
}

/// The marker equal to the reader's own pid, set by someone else: the
/// image takes it as settled, finds its environment is not what Garim
/// writes, and stops. `/bin/sh` sets the marker to its own pid (`$$`) and
/// replaces itself with the program, which keeps that pid.
#[test]
fn a_forged_guard_with_this_pid_does_not_start() {
    let mut command = Command::new("/bin/sh");
    command
        .env_clear()
        .env("WAYLAND_DISPLAY", "wayland-test")
        .arg("-c")
        .arg("GARIM_ENV_SETTLED=$$ exec \"$0\" \"$1\"")
        .arg(env!("CARGO_BIN_EXE_garim-app"))
        .arg("--garim-test-unknown");
    let (code, stderr) = outcome(&mut command);
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(
        start_line_count(&stderr, "start-could-not-start"),
        1,
        "{stderr}"
    );
    let not_usable: Vec<&str> = stderr
        .lines()
        .filter(|line| line.contains(NOT_USABLE))
        .collect();
    assert_eq!(not_usable.len(), 1, "{stderr}");
    assert!(not_usable[0].contains("NotSettled"), "{stderr}");
    assert_eq!(count(&stderr, FIRST_STEP), 1, "{stderr}");
}
