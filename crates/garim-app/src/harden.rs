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
//! - Windows: first `SetDllDirectoryW("")`, which takes the current
//!   directory out of the process's library search; then `SetErrorMode`
//!   adds `SEM_FAILCRITICALERRORS` and `SEM_NOGPFAULTERRORBOX` to the mode
//!   already set, and `WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP)`.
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
//! The module also holds [`narrow_library_import_search`], which
//! `garim-vision`'s initialising function calls through `loaded_runtime`
//! (`pipeline::yunet`) just before it loads ONNX Runtime (ADR-0007). On
//! Windows it loads that library once, with its own imports (the C++
//! runtime, which Garim does not ship) searched only beside it and in the
//! system directory, never in the current directory or on `PATH`;
//! elsewhere it does nothing.
//!
//! Every `unsafe` block outside the tests is one FFI call with plain
//! integer arguments, a static string, or a pointer to a local that
//! outlives the call.

/// One protection `harden` applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The current directory taken out of the process's library search
    /// (Windows).
    LibrarySearch,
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
            Some((
                Step::LibrarySearch,
                no_current_directory_in_library_search(),
            )),
            Some((Step::ErrorMode, set_error_mode())),
            Some((Step::ErrorReportHeap, no_heap_in_error_reports())),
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

/// A static empty string: `harden` allocates nothing.
#[cfg(windows)]
fn no_current_directory_in_library_search() -> Outcome {
    use windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW;
    // SAFETY: a NUL-terminated static wide string the call only reads.
    match unsafe { SetDllDirectoryW(windows_sys::w!("")) } {
        0 => Outcome::Failed(std::io::Error::last_os_error().raw_os_error().unwrap_or(0)),
        _ => Outcome::Done,
    }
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

/// Loads the ONNX Runtime library at `library` so that its own imports are
/// searched only beside it and in the system directory (Windows), once per
/// process. Off Windows it does nothing and returns `Ok`.
///
/// # Errors
///
/// On Windows: `InvalidInput`, with nothing loaded, for a path that is not
/// absolute, holds a `/` (the loader's search flags want backslashes) or an
/// interior NUL, or differs from the path an earlier call loaded; the
/// system's error when the load fails (126 when the library or one of its
/// imports is not found in those places). Logs nothing.
#[cfg(windows)]
pub(crate) fn narrow_library_import_search(library: &std::path::Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };

    /// The only flags the load uses: the library's own directory and
    /// System32, nothing of the standard search order.
    const SEARCH: u32 = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
    /// The loaded module's handle (as an address) and the path it came
    /// from.
    static LOADED: OnceLock<(usize, PathBuf)> = OnceLock::new();

    let refused = |why: &'static str| Err(Error::new(ErrorKind::InvalidInput, why));
    if let Some((_, loaded)) = LOADED.get() {
        return if loaded == library {
            Ok(())
        } else {
            refused("another library is already loaded")
        };
    }
    if !library.is_absolute() {
        return refused("the library's path is not absolute");
    }
    let mut wide: Vec<u16> = library.as_os_str().encode_wide().collect();
    if wide.contains(&u16::from(b'/')) {
        return refused("the library's path holds a forward slash");
    }
    if wide.contains(&0) {
        return refused("the library's path holds a NUL");
    }
    wide.push(0);
    // SAFETY: `wide` is a NUL-terminated UTF-16 path that lives past the
    // call; the reserved file handle is null as the call requires. The
    // module returned is never freed: the library stays loaded for the
    // life of the process, as the ONNX Runtime binding keeps its own.
    let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), SEARCH) };
    if module.is_null() {
        // Taken before anything else runs, so nothing overwrites it.
        let error = Error::last_os_error();
        drop(wide);
        return Err(error);
    }
    match LOADED.get_or_init(|| (module as usize, library.to_path_buf())) {
        (_, loaded) if loaded == library => Ok(()),
        _ => refused("another library is already loaded"),
    }
}

/// Does nothing off Windows: what it narrows is Windows' own search order
/// for a library's imports.
///
/// # Errors
///
/// None.
#[cfg(not(windows))]
pub(crate) fn narrow_library_import_search(_library: &std::path::Path) -> std::io::Result<()> {
    Ok(())
}

// No test can make `setrlimit`, `prctl` or `WerSetFlags` fail here, so an
// implementation that reports `Done` for a failed call is not caught.
#[cfg(test)]
mod tests {
    use super::*;

    /// D13: the values a capture process checks of itself
    /// (`garim_capture::hardening`) are the ones this module sets, until
    /// this module reads them from there.
    #[test]
    fn the_childs_hardening_values_equal_hardens() {
        use garim_capture::hardening;
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::ErrorReporting::WER_FAULT_REPORTING_FLAG_NOHEAP;
            assert_eq!(error_mode_after(0), hardening::WINDOWS_ERROR_MODE);
            assert_eq!(
                WER_FAULT_REPORTING_FLAG_NOHEAP,
                hardening::WINDOWS_FAULT_REPORTING_FLAGS
            );
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            assert_eq!(core_limit_to_zero(), Outcome::Done);
            let limit = libc::rlim_t::from(hardening::CORE_LIMIT);
            assert_eq!(core_limit(), (limit, limit));
        }
    }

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
    // error mode and the reporting flags here only adds these. Another test
    // of this module sets `SEM_FAILCRITICALERRORS` itself.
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

    /// The library search is narrowed first, so the report keeps the order
    /// the steps were made in.
    #[cfg(windows)]
    #[test]
    fn harden_takes_the_current_directory_out_of_the_library_search() {
        let report = harden();
        assert!(
            report
                .steps()
                .any(|s| s == (Step::LibrarySearch, Outcome::Done))
        );
        let order: Vec<Step> = report.steps().map(|(step, _)| step).collect();
        assert_eq!(
            order,
            [Step::LibrarySearch, Step::ErrorMode, Step::ErrorReportHeap]
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn the_import_search_is_left_alone_off_windows() {
        let relative = std::path::Path::new("not/absolute");
        assert!(narrow_library_import_search(relative).is_ok());
    }

    /// Where `narrow_library_import_search` looks for a library's imports,
    /// shown with three small fixtures built by `rustc` from
    /// `platform/windows/tests/import_search/`: `needs_planted.dll`
    /// imports `planted.dll`, and `control.exe` imports `needs_planted.dll`.
    /// The function keeps one library per process and Windows' search
    /// settings are per process, so each case runs in a child: this test
    /// binary started again for `import_search_case` alone.
    #[cfg(all(windows, any(target_arch = "x86_64", target_arch = "aarch64")))]
    mod import_search {
        use std::path::{Path, PathBuf};
        use std::process::{Command, Output};

        use super::super::narrow_library_import_search;

        const CASE: &str = "GARIM_IMPORT_SEARCH_CASE";
        const LIBRARY: &str = "GARIM_IMPORT_SEARCH_LIBRARY";
        const OTHER: &str = "GARIM_IMPORT_SEARCH_OTHER";
        const DONE: &str = "GARIM_IMPORT_SEARCH_DONE";
        /// `STATUS_DLL_NOT_FOUND`: a program whose import is not found.
        const DLL_NOT_FOUND: i32 = 0xC000_0135_u32 as i32;

        /// A child's run of one case. Returns at once in a test run that
        /// did not ask for a case.
        #[test]
        fn import_search_case() {
            let Some(case) = std::env::var_os(CASE) else {
                return;
            };
            let case = case.into_string().unwrap();
            let library = PathBuf::from(std::env::var_os(LIBRARY).unwrap());
            let result = match case.as_str() {
                "current-directory" | "path" => described(narrow_library_import_search(&library)),
                "beside" => {
                    let other = PathBuf::from(std::env::var_os(OTHER).unwrap());
                    [&library, &library, &other]
                        .map(|path| described(narrow_library_import_search(path)))
                        .join(",")
                }
                "relative" => {
                    described(narrow_library_import_search(Path::new("needs_planted.dll")))
                }
                "slash" => {
                    let slashed = library.to_str().unwrap().replace('\\', "/");
                    described(narrow_library_import_search(Path::new(&slashed)))
                }
                "nul" => {
                    let with_nul = format!("{}\0x", library.to_str().unwrap());
                    described(narrow_library_import_search(Path::new(&with_nul)))
                }
                other => panic!("no such case: {other}"),
            };
            // The leading newline keeps the line whole when the harness has
            // already written the test's name without one.
            println!("\n{DONE} {case} {result}");
        }

        fn described(result: std::io::Result<()>) -> String {
            match result {
                Ok(()) => String::from("ok"),
                Err(error) => match error.raw_os_error() {
                    Some(code) => format!("os-{code}"),
                    None => format!("{:?}", error.kind()),
                },
            }
        }

        /// The directory the test made, removed with everything in it when
        /// the test ends; every child has exited by then.
        struct Scratch(PathBuf);

        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        #[test]
        fn the_import_search_is_narrowed() {
            no_error_boxes_in_children();
            // A space in the name, as under "Program Files".
            let root =
                std::env::temp_dir().join(format!("garim import search {}", std::process::id()));
            std::fs::create_dir(&root).unwrap();
            let scratch = Scratch(root);
            let dirs = Layout::new(&scratch.0);

            run_controls(&dirs);

            // Each subject case holds whatever this process's library
            // search setting is and whether a child inherits it: the
            // function's load searches only the library's directory and
            // System32 by its own flags, and a refusal loads nothing.

            let library = dirs.a.join("needs_planted.dll");
            let case = |name: &str, library: &Path| case_child(name, library, &dirs);
            assert_case(
                case("current-directory", &library).current_dir(&dirs.planted),
                "os-126",
            );
            assert_case(
                case("path", &library).env("PATH", path_with(&dirs.planted)),
                "os-126",
            );
            let beside = dirs.beside.join("needs_planted.dll");
            assert_case(&mut case("beside", &beside), "ok,ok,InvalidInput");
            for refused in ["relative", "slash", "nul"] {
                assert_case(&mut case(refused, &library), "InvalidInput");
            }
        }

        /// A program whose import is missing at start raises a hard error,
        /// shown as a box that waits for a click unless the error mode has
        /// `SEM_FAILCRITICALERRORS`; a child inherits its parent's mode.
        fn no_error_boxes_in_children() {
            use windows_sys::Win32::System::Diagnostics::Debug::{
                GetErrorMode, SEM_FAILCRITICALERRORS, SetErrorMode,
            };
            // SAFETY: no arguments; reads this process's error mode.
            let mode = unsafe { GetErrorMode() };
            // SAFETY: a plain integer argument; it only adds a flag.
            unsafe { SetErrorMode(mode | SEM_FAILCRITICALERRORS) };
        }

        /// The case directories: `a` holds `needs_planted.dll` and
        /// `control.exe`; `planted` only `planted.dll`; `beside` a copy of
        /// `needs_planted.dll` with `planted.dll` next to it; `empty`
        /// nothing.
        struct Layout {
            a: PathBuf,
            planted: PathBuf,
            beside: PathBuf,
            empty: PathBuf,
        }

        impl Layout {
            fn new(root: &Path) -> Layout {
                let build = root.join("build");
                std::fs::create_dir(&build).unwrap();
                compile("planted", "cdylib", &build.join("planted.dll"));
                compile("needs_planted", "cdylib", &build.join("needs_planted.dll"));
                compile("control", "bin", &build.join("control.exe"));
                let layout = Layout {
                    a: root.join("a"),
                    planted: root.join("planted"),
                    beside: root.join("beside"),
                    empty: root.join("empty"),
                };
                let place = [
                    (&layout.a, "needs_planted.dll"),
                    (&layout.a, "control.exe"),
                    (&layout.planted, "planted.dll"),
                    (&layout.beside, "needs_planted.dll"),
                    (&layout.beside, "planted.dll"),
                ];
                for dir in [&layout.a, &layout.planted, &layout.beside, &layout.empty] {
                    std::fs::create_dir(dir).unwrap();
                }
                for (dir, file) in place {
                    std::fs::copy(build.join(file), dir.join(file)).unwrap();
                }
                layout
            }
        }

        /// `RUSTC`, else the `rustc` beside the `cargo` that runs the
        /// tests, else `rustc` from `PATH`.
        fn compiler() -> PathBuf {
            if let Some(rustc) = std::env::var_os("RUSTC") {
                return PathBuf::from(rustc);
            }
            let beside_cargo = std::env::var_os("CARGO").map(|cargo| {
                Path::new(&cargo).with_file_name(format!("rustc{}", std::env::consts::EXE_SUFFIX))
            });
            beside_cargo
                .filter(|rustc| rustc.is_file())
                .unwrap_or_else(|| PathBuf::from("rustc"))
        }

        /// Builds the fixture `name` as `crate_type` into `output`. The C
        /// runtime is linked in (`crt-static`): otherwise each fixture
        /// would import Microsoft's runtime DLLs, and a machine without
        /// them in System32 would fail the narrowed load for that reason
        /// rather than for `planted.dll`. So the only import that can be
        /// missing is the one each case places.
        fn compile(name: &str, crate_type: &str, output: &Path) {
            let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
            let source = manifest
                .join("../../platform/windows/tests/import_search")
                .join(format!("{name}.rs"));
            let target = if cfg!(target_arch = "aarch64") {
                "aarch64-pc-windows-msvc"
            } else {
                "x86_64-pc-windows-msvc"
            };
            let built = Command::new(compiler())
                .current_dir(manifest)
                .args(["--edition", "2024", "--target", target])
                .args(["--crate-type", crate_type, "-D", "warnings"])
                .args(["-C", "target-feature=+crt-static", "-o"])
                .arg(output)
                .arg(&source)
                .output()
                .unwrap();
            assert!(built.status.success(), "{name}: {}", everything(&built));
        }

        /// `dir` before the test's own `PATH`.
        fn path_with(dir: &Path) -> std::ffi::OsString {
            let mut path = dir.as_os_str().to_owned();
            if let Some(old) = std::env::var_os("PATH") {
                path.push(";");
                path.push(old);
            }
            path
        }

        /// The standard search order on this machine and these files: the
        /// program finds `planted.dll` in its current directory and on
        /// `PATH`, outside its own directory and System32, and fails to
        /// start without it.
        ///
        /// The current-directory control runs only under nextest, which
        /// gives every test a process of its own. Under `cargo test` the
        /// tests share one process, another test of this module may already
        /// have taken the current directory out of its search through
        /// `harden()`, and a child may inherit that; the control is then
        /// skipped with a line that says so. Without the control, a machine
        /// whose policy `CWDIllegalInDllSearch` takes the current directory
        /// out would let the current-directory case pass on nothing.
        /// `PATH` is not touched by that setting.
        fn run_controls(dirs: &Layout) {
            let control = dirs.a.join("control.exe");
            if std::env::var_os("NEXTEST_RUN_ID").is_some() {
                let from_current = Command::new(&control)
                    .current_dir(&dirs.planted)
                    .output()
                    .unwrap();
                assert!(
                    from_current.status.success(),
                    "the control found no import in its current directory: exit {}\n{}\n{}",
                    hex(&from_current),
                    current_directory_policy(),
                    everything(&from_current)
                );
            } else {
                println!(
                    "the current-directory control is skipped: outside nextest the tests share \
                     a process, another may have taken the current directory out of the library \
                     search through harden(), and a child may inherit that"
                );
            }
            let from_path = Command::new(&control)
                .current_dir(&dirs.empty)
                .env("PATH", path_with(&dirs.planted))
                .output()
                .unwrap();
            assert!(
                from_path.status.success(),
                "the control found no import on PATH: exit {}\n{}",
                hex(&from_path),
                everything(&from_path)
            );
            let nowhere = Command::new(&control)
                .current_dir(&dirs.empty)
                .output()
                .unwrap();
            assert_eq!(
                nowhere.status.code(),
                Some(DLL_NOT_FOUND),
                "exit {}\n{}",
                hex(&nowhere),
                everything(&nowhere)
            );
        }

        /// `CWDIllegalInDllSearch`, machine-wide and for `control.exe`, as
        /// `reg query` prints it; set, it takes the current directory out
        /// of the standard search.
        fn current_directory_policy() -> String {
            let keys = [
                r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager",
                r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\control.exe",
            ];
            keys.iter()
                .map(|key| {
                    let query = Command::new("reg")
                        .args(["query", key, "/v", "CWDIllegalInDllSearch"])
                        .output();
                    match query {
                        Ok(output) => format!("{key}: {}", everything(&output)),
                        Err(error) => format!("{key}: reg did not run: {error}"),
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        }

        /// This test binary, started again for `import_search_case` alone
        /// with the case `name` and `library`.
        fn case_child(name: &str, library: &Path, dirs: &Layout) -> Command {
            let module = module_path!();
            let within_crate = module.split_once("::").map_or(module, |(_, rest)| rest);
            let mut child = Command::new(std::env::current_exe().unwrap());
            child
                .args(["--exact", &format!("{within_crate}::import_search_case")])
                .args(["--nocapture", "--test-threads=1"])
                .env(CASE, name)
                .env(LIBRARY, library)
                .env(OTHER, dirs.a.join("control.exe"))
                .current_dir(&dirs.empty);
            child
        }

        /// The child exits 0 and prints the case's line with `expected`.
        fn assert_case(child: &mut Command, expected: &str) {
            let case = child
                .get_envs()
                .find(|(key, _)| *key == CASE)
                .and_then(|(_, value)| value)
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap();
            let output = child.output().unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let wanted = format!("{DONE} {case} {expected}");
            assert!(
                output.status.success() && stdout.lines().any(|line| line.trim_end() == wanted),
                "wanted `{wanted}`; exit {}\n{}",
                hex(&output),
                everything(&output)
            );
        }

        fn hex(output: &Output) -> String {
            output.status.code().map_or_else(
                || String::from("none"),
                |code| format!("{:#010X}", code as u32),
            )
        }

        fn everything(output: &Output) -> String {
            format!(
                "stdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )
        }
    }
}
