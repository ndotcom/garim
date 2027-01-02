// SPDX-License-Identifier: GPL-3.0-or-later
//! `capture-helper`: a test helper, never packaged. The integration tests
//! start it as a second process in one role, named by its first argument
//! `--role=<name>`; each role writes fixed lines to standard output. An
//! unknown or missing role writes one fixed line to standard error and
//! exits 64 (`EX_USAGE`). On a system with no roles every role is unknown.

use std::io::Write;
use std::process::ExitCode;

#[cfg(target_os = "macos")]
use garim_capture::helper_roles;
#[cfg(windows)]
use garim_capture::windows_helper_roles;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (role, rest) = match args.split_first() {
        Some((first, rest)) => (first.strip_prefix("--role="), rest),
        None => (None, &[][..]),
    };
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    match role {
        #[cfg(target_os = "macos")]
        Some("macos-meet-host") => helper_roles::meet_host(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-meet-child") => helper_roles::meet_child(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-swap-sender") => helper_roles::swap_sender(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-idle") => helper_roles::idle(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-swap-checker") => helper_roles::swap_checker(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-answer-unchecked") => helper_roles::answer_unchecked(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-identity") => helper_roles::identity(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-capture-child") => helper_roles::capture_child(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-deaf-child") => helper_roles::deaf_child(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-process-host") => helper_roles::process_host(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-fds-host") => helper_roles::fds_host(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-fds") => helper_roles::fds(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-bare-start") => helper_roles::bare_start(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-unchecked-start") => helper_roles::unchecked_start(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-relay-host") => helper_roles::relay_host(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-inherit-twice") => helper_roles::inherit_twice(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-bare-spawn") => helper_roles::bare_spawn(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-responsible") => helper_roles::responsible(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-responsible-status") => helper_roles::responsible_status(rest, &mut out),
        #[cfg(target_os = "macos")]
        Some("macos-bare-responsible") => helper_roles::bare_responsible(rest, &mut out),
        #[cfg(windows)]
        Some("windows-child-silent") => windows_helper_roles::child_silent(rest, &mut out),
        #[cfg(windows)]
        Some("windows-child-open-panics") => {
            windows_helper_roles::child_open_panics(rest, &mut out)
        }
        #[cfg(windows)]
        Some("windows-child-hang") => windows_helper_roles::child_hang(rest, &mut out),
        #[cfg(windows)]
        Some("windows-child-unhardened") => windows_helper_roles::child_unhardened(rest, &mut out),
        #[cfg(windows)]
        Some("windows-child-capture-panics") => {
            windows_helper_roles::child_capture_panics(rest, &mut out)
        }
        #[cfg(windows)]
        Some("windows-child-frames") => windows_helper_roles::child_frames(rest, &mut out),
        #[cfg(windows)]
        Some("windows-child-dies") => windows_helper_roles::child_dies(rest, &mut out),
        #[cfg(windows)]
        Some("windows-child-torn") => windows_helper_roles::child_torn(rest, &mut out),
        #[cfg(windows)]
        Some("windows-host-code") => windows_helper_roles::host_code(rest, &mut out),
        #[cfg(windows)]
        Some("windows-host-stream") => windows_helper_roles::host_stream(rest, &mut out),
        #[cfg(windows)]
        Some("windows-host-torn") => windows_helper_roles::host_torn(rest, &mut out),
        #[cfg(windows)]
        Some("windows-host-job-fails") => windows_helper_roles::host_job_fails(rest, &mut out),
        #[cfg(windows)]
        Some("windows-host-hold") => windows_helper_roles::host_hold(rest, &mut out),
        #[cfg(windows)]
        Some("windows-outer") => windows_helper_roles::outer(rest, &mut out),
        #[cfg(windows)]
        Some("windows-child-park") => windows_helper_roles::child_park(rest, &mut out),
        #[cfg(windows)]
        Some("windows-host-bad-tokens") => windows_helper_roles::host_bad_tokens(rest, &mut out),
        #[cfg(windows)]
        Some("windows-host-terminate-suspended") => {
            windows_helper_roles::host_terminate_suspended(rest, &mut out)
        }
        #[cfg(windows)]
        Some("windows-host-terminate-ignoring") => {
            windows_helper_roles::host_terminate_ignoring(rest, &mut out)
        }
        #[cfg(windows)]
        Some("windows-host-dropped-watch") => {
            windows_helper_roles::host_dropped_watch(rest, &mut out)
        }
        #[cfg(windows)]
        Some("windows-host-outer-ui-job") => {
            windows_helper_roles::host_outer_ui_job(rest, &mut out)
        }
        #[cfg(windows)]
        Some("windows-host-nothing-inherited") => {
            windows_helper_roles::host_nothing_inherited(rest, &mut out)
        }
        _ => {
            // Where no arm above exists, these are what the roles would use.
            let _ = (rest, &mut out);
            let _ = writeln!(std::io::stderr().lock(), "capture-helper: unknown role");
            ExitCode::from(64)
        }
    }
}
