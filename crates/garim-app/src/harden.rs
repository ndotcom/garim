// SPDX-License-Identifier: GPL-3.0-or-later
//! Switches off core dumps and error-report memory for this process
//! (ADR-0018), so that when a host aborts with camera frames in memory, the
//! system's own crash collectors take no core file and no report heap from
//! it (ADR-0008, `privacy-invariants.md`).
//!
//! What ADR-0018 lists as not covered stays so: memory paged to swap or
//! written to a hibernation file, `LocalDumps`, dumps an administrator
//! asks for, and kernel crash dumps. Unverified there: stack memory in a
//! macOS `.ips` report, a Windows fast-fail (what Rust's abort uses), and
//! Debian's patched collectors.
//!
//! `main` calls [`harden`] once, right after the ONNX Runtime switches and
//! before any thread exists, and logs the [`Report`]; a failed call is
//! reported, never fatal. The calls per system:
//!
//! - Linux: `prctl(PR_SET_DUMPABLE, 0)`, which per the kernel's
//!   `fs/coredump.c` stops piped collectors too (systemd-coredump, apport;
//!   Debian's patched ones unverified, ADR-0018), then
//!   `setrlimit(RLIMIT_CORE, 0)`.
//! - macOS: `setrlimit(RLIMIT_CORE, 0)`.
//! - Windows: `SetErrorMode` adds `SEM_FAILCRITICALERRORS` and
//!   `SEM_NOGPFAULTERRORBOX` to the mode already set, and
//!   `WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP)`.
//! - Any other system: Garim applies none; the report is empty.
//!
//! Both core limits, soft and hard, are set to 0, as GnuPG and KeePassXC
//! do. That cannot be undone by this process and is inherited by any child
//! process the host starts.
//!
//! A debug build on Linux skips the not-dumpable step so a debugger can
//! attach; a piped collector can then still take a dump of a debug build,
//! and [`Report::all_done`] does not show it (the step is `Skipped`). A
//! release build on Linux, being not dumpable, may refuse a `perf` attach
//! to the running process (untested).
//!
//! Every `unsafe` block outside the tests is one FFI call with plain
//! integer arguments or a pointer to a local that outlives the call.

/// One protection `harden` applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The core-file size limit, soft and hard, set to 0 (Linux, macOS).
    CoreLimit,
    /// The process marked not dumpable, which per the kernel's
    /// `fs/coredump.c` also stops piped collectors; Debian's patched
    /// collectors are unverified (ADR-0018) (Linux).
    NotDumpable,
    /// The error mode that keeps Windows Error Reporting from being invoked
    /// for ordinary faults; a fast-fail (what Rust's abort uses) is
    /// unverified (Windows).
    ErrorMode,
    /// Windows Error Reporting told to collect no heap (Windows).
    ErrorReportHeap,
}

/// What became of one [`Step`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The call succeeded.
    Done,
    /// The call was not made: a debug build on Linux skips the not-dumpable
    /// step so a debugger can attach.
    Skipped,
    /// The call failed with this OS error code (`errno`, or the `HRESULT`
    /// on Windows), and nothing else.
    Failed(i32),
}

/// What [`harden`] did, in the order it did it. Steps that do not exist on
/// this system are absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    steps: [Option<(Step, Outcome)>; 4],
}

impl Report {
    /// The steps that exist on this system, in the order they were made.
    pub fn steps(&self) -> impl Iterator<Item = (Step, Outcome)> + '_ {
        self.steps.iter().flatten().copied()
    }

    /// True when no step failed; a `Skipped` step does not count against it.
    pub fn all_done(&self) -> bool {
        self.steps()
            .all(|(_, outcome)| !matches!(outcome, Outcome::Failed(_)))
    }

    /// A report with chosen outcomes, for the tests of what `main` does
    /// with one.
    #[cfg(test)]
    pub(crate) fn with_steps(steps: [Option<(Step, Outcome)>; 4]) -> Report {
        Report { steps }
    }
}

/// Switches off core dumps and error-report memory for this process.
///
/// Call once, first thing after the ONNX Runtime switches, before any
/// thread exists. Never panics and never allocates; a failed call is
/// reported in the [`Report`], not fatal (ADR-0018: the host continues and
/// says so). A debug build skips Linux's not-dumpable step.
pub fn harden() -> Report {
    harden_with(!cfg!(debug_assertions))
}

/// As [`harden`]; `not_dumpable` chooses whether Linux's `prctl` is made.
#[cfg(target_os = "linux")]
pub(crate) fn harden_with(not_dumpable: bool) -> Report {
    let dumpable = if not_dumpable {
        make_not_dumpable()
    } else {
        Outcome::Skipped
    };
    Report {
        steps: [
            Some((Step::NotDumpable, dumpable)),
            Some((Step::CoreLimit, core_limit_to_zero())),
            None,
            None,
        ],
    }
}

/// As [`harden`]; macOS has no not-dumpable step.
#[cfg(target_os = "macos")]
pub(crate) fn harden_with(_not_dumpable: bool) -> Report {
    Report {
        steps: [
            Some((Step::CoreLimit, core_limit_to_zero())),
            None,
            None,
            None,
        ],
    }
}

/// As [`harden`]; Windows has no not-dumpable step.
#[cfg(windows)]
pub(crate) fn harden_with(_not_dumpable: bool) -> Report {
    Report {
        steps: [
            Some((Step::ErrorMode, set_error_mode())),
            Some((Step::ErrorReportHeap, no_heap_in_error_reports())),
            None,
            None,
        ],
    }
}

/// As [`harden`]; no protection exists on this system.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) fn harden_with(_not_dumpable: bool) -> Report {
    Report { steps: [None; 4] }
}

/// The OS error of the call that just failed.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn last_errno() -> Outcome {
    Outcome::Failed(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
}

#[cfg(target_os = "linux")]
fn make_not_dumpable() -> Outcome {
    // SAFETY: plain integer arguments; no memory is handed over.
    match unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } {
        -1 => last_errno(),
        _ => Outcome::Done,
    }
}

/// Both limits go to 0: a soft limit alone could be raised again by any
/// code in the process, up to the hard one.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn core_limit_to_zero() -> Outcome {
    let zero = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `zero` is a local that outlives the call, which only reads it.
    match unsafe { libc::setrlimit(libc::RLIMIT_CORE, &zero) } {
        -1 => last_errno(),
        _ => Outcome::Done,
    }
}

/// The error mode `harden` sets: `old` with the two flags added, so a flag
/// another component (a UI library sharing the process) set is kept.
#[cfg(windows)]
fn error_mode_after(old: u32) -> u32 {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
    };
    old | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX
}

/// `SetErrorMode` cannot fail; it returns the previous mode.
#[cfg(windows)]
fn set_error_mode() -> Outcome {
    use windows_sys::Win32::System::Diagnostics::Debug::{GetErrorMode, SetErrorMode};
    // SAFETY: no arguments; reads this process's error mode.
    let old = unsafe { GetErrorMode() };
    // SAFETY: a plain integer argument; no memory is handed over.
    unsafe { SetErrorMode(error_mode_after(old)) };
    Outcome::Done
}

#[cfg(windows)]
fn no_heap_in_error_reports() -> Outcome {
    use windows_sys::Win32::System::ErrorReporting::{
        WER_FAULT_REPORTING_FLAG_NOHEAP, WerSetFlags,
    };
    // SAFETY: a plain integer argument; no memory is handed over.
    match unsafe { WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP) } {
        status if status < 0 => Outcome::Failed(status),
        _ => Outcome::Done,
    }
}

// No test can make `setrlimit`, `prctl` or `WerSetFlags` fail here, so an
// implementation that reports `Done` for a failed call is not caught.
#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn harden_makes_the_not_dumpable_step_only_in_release() {
        let expected = if cfg!(debug_assertions) {
            Outcome::Skipped
        } else {
            Outcome::Done
        };
        assert_eq!(harden().steps().next(), Some((Step::NotDumpable, expected)));
    }

    #[test]
    fn harden_twice_gives_the_same_report() {
        assert_eq!(harden_with(true), harden_with(true));
        assert_eq!(harden(), harden());
    }

    #[test]
    fn the_report_says_all_done_only_without_a_failure() {
        let done = Report {
            steps: [
                Some((Step::NotDumpable, Outcome::Skipped)),
                Some((Step::CoreLimit, Outcome::Done)),
                None,
                None,
            ],
        };
        assert!(done.all_done());
        let failed = Report {
            steps: [
                Some((Step::NotDumpable, Outcome::Done)),
                Some((Step::CoreLimit, Outcome::Failed(1))),
                None,
                None,
            ],
        };
        assert!(!failed.all_done());
        assert_eq!(
            failed.steps().collect::<Vec<_>>(),
            [
                (Step::NotDumpable, Outcome::Done),
                (Step::CoreLimit, Outcome::Failed(1))
            ]
        );
    }

    /// The core limit as (soft, hard).
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn core_limit() -> (libc::rlim_t, libc::rlim_t) {
        let mut limit = libc::rlimit {
            rlim_cur: 1,
            rlim_max: 1,
        };
        // SAFETY: `limit` is a local that outlives the call.
        let status = unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut limit) };
        assert_eq!(status, 0);
        (limit.rlim_cur, limit.rlim_max)
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn harden_leaves_the_core_limit_at_zero() {
        // A hard limit already at 0 (set by the environment or by another
        // test in this process) leaves the test unable to tell a soft-only
        // implementation apart, so it has nothing to prove there.
        if core_limit().1 == 0 {
            return;
        }
        let report = harden_with(false);
        assert!(
            report
                .steps()
                .any(|s| s == (Step::CoreLimit, Outcome::Done))
        );
        assert_eq!(core_limit(), (0, 0));
    }

    #[cfg(target_os = "linux")]
    fn is_dumpable() -> libc::c_int {
        // SAFETY: plain integer arguments; no memory is handed over.
        unsafe { libc::prctl(libc::PR_GET_DUMPABLE, 0, 0, 0, 0) }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn harden_with_true_makes_the_process_not_dumpable() {
        let report = harden_with(true);
        assert_eq!(
            report.steps().next(),
            Some((Step::NotDumpable, Outcome::Done))
        );
        assert_eq!(is_dumpable(), 0);
    }

    // Asserts the report only: another test in this process may already
    // have made it not dumpable, which cannot be undone.
    #[cfg(target_os = "linux")]
    #[test]
    fn harden_with_false_skips_the_dumpable_step() {
        let report = harden_with(false);
        assert_eq!(
            report.steps().next(),
            Some((Step::NotDumpable, Outcome::Skipped))
        );
    }

    // `/proc/self` changes owner to root once a process is not dumpable;
    // the path to the executable is still needed afterwards (ADR-0019).
    // Meaningful only when run as a user other than root.
    #[cfg(target_os = "linux")]
    #[test]
    fn current_exe_still_resolves_when_not_dumpable() {
        harden_with(true);
        assert_eq!(is_dumpable(), 0);
        assert!(std::env::current_exe().is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn error_mode_after_keeps_flags_already_set() {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX,
        };
        assert_eq!(
            error_mode_after(SEM_NOOPENFILEERRORBOX),
            SEM_NOOPENFILEERRORBOX | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX
        );
    }

    // True whatever other tests in this process did: every writer of the
    // error mode and the reporting flags here only adds these.
    #[cfg(windows)]
    #[test]
    fn harden_sets_both_error_mode_flags() {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            GetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
        };
        let report = harden();
        assert!(
            report
                .steps()
                .any(|s| s == (Step::ErrorMode, Outcome::Done))
        );
        // SAFETY: no arguments; reads this process's error mode.
        let mode = unsafe { GetErrorMode() };
        let both = SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX;
        assert_eq!(mode & both, both);
    }

    #[cfg(windows)]
    #[test]
    fn harden_sets_the_no_heap_reporting_flag() {
        use windows_sys::Win32::System::ErrorReporting::{
            WER_FAULT_REPORTING_FLAG_NOHEAP, WerGetFlags,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let report = harden();
        assert!(
            report
                .steps()
                .any(|s| s == (Step::ErrorReportHeap, Outcome::Done))
        );
        let mut flags = 0;
        // SAFETY: the current-process pseudo-handle needs no closing;
        // `flags` is a local that outlives the call.
        let status = unsafe { WerGetFlags(GetCurrentProcess(), &mut flags) };
        assert_eq!(status, 0);
        assert_ne!(flags & WER_FAULT_REPORTING_FLAG_NOHEAP, 0);
    }
}
