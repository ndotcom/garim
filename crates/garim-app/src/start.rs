// SPDX-License-Identifier: GPL-3.0-or-later
//! What `main` does after the ONNX Runtime switches and `harden`: logging
//! to stderr, the hardening report, and the mode its arguments choose.
//! Here rather than in `main.rs` so it can be tested.
//!
//! A release build accepts no argument. A build with debug assertions also
//! accepts `--self-check`, with `--onnxruntime <absolute path>` and
//! `--model <path>` (ADR-0019), which loads the runtime and builds one
//! detector, so the order of `main`'s first actions can be observed from
//! outside (ADR-0007). No mode here opens a camera or a window.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use garim_core::StageError;
use garim_vision::DetectionRule;

use crate::harden::{Outcome, Report};
use crate::install::{self, Paths};
use crate::pipeline::{DetectorSource, yunet_factory};
use crate::platform::StartEnvironment;

/// What the arguments ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// No argument: there is no window yet, so nothing to do.
    Idle,
    /// Load the runtime and build one detector, then exit: from the paths
    /// of `--onnxruntime` and `--model`, or, without both, from the
    /// installation (`install::installed`).
    SelfCheck(Option<Paths>),
}

/// The arguments are not ones this build accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageError {
    /// The 1-based position of the offending argument, or one past the
    /// last when a value is missing. The argument's text is not kept: it
    /// may be a path holding the user's name.
    pub position: usize,
}

/// Installs the stderr logger, at level INFO, without colour and without a
/// writer thread. Reads no environment variable of its own; the `fmt` layer
/// of `tracing-subscriber` reads `NO_COLOR`, after `main` has set the ONNX
/// Runtime switches. A second call changes nothing.
pub fn logging() {
    // An error means a logger is already installed; that one stays.
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .try_init();
}

/// Logs each step of `hardened`: `info` for one done or skipped, `warn`
/// with the OS error code for one that failed (ADR-0018: the host goes on
/// and says so).
pub fn report(hardened: &Report) {
    for (step, outcome) in hardened.steps() {
        match outcome {
            Outcome::Failed(code) => {
                tracing::warn!(?step, code, "start-up protection failed; continuing");
            }
            Outcome::Done | Outcome::Skipped => {
                tracing::info!(?step, ?outcome, "start-up protection")
            }
        }
    }
}

/// Reads the arguments after the program's name.
///
/// # Errors
///
/// [`UsageError`] for any argument when `accept_development` is false; else
/// for an unknown, repeated or value-less argument, or for `--onnxruntime`
/// or `--model` without `--self-check` or without the other one.
pub fn parse(
    args: impl IntoIterator<Item = OsString>,
    accept_development: bool,
) -> Result<Mode, UsageError> {
    let mut args = args.into_iter().zip(1..);
    let (mut self_check, mut runtime, mut model) = (false, None, None);
    // Where the first path argument stood, for the error when no
    // `--self-check` follows.
    let mut first_path = None;
    while let Some((arg, position)) = args.next() {
        let error = UsageError { position };
        // Today a release build refuses every argument; the tray app
        // (track A4) must revisit this before a launcher passes one.
        if !accept_development {
            return Err(error);
        }
        let slot = match arg.to_str() {
            Some("--self-check") if !self_check => {
                self_check = true;
                continue;
            }
            Some("--onnxruntime") => &mut runtime,
            Some("--model") => &mut model,
            _ => return Err(error),
        };
        if slot.is_some() {
            return Err(error);
        }
        let (value, _) = args.next().ok_or(UsageError {
            position: position + 1,
        })?;
        *slot = Some(PathBuf::from(value));
        first_path.get_or_insert(position);
    }
    match (self_check, first_path, runtime, model) {
        (false, None, ..) => Ok(Mode::Idle),
        (true, None, ..) => Ok(Mode::SelfCheck(None)),
        (true, Some(_), Some(runtime_library), Some(model)) => Ok(Mode::SelfCheck(Some(Paths {
            runtime_library,
            model,
        }))),
        // Without `--self-check`, or one path without the other (ADR-0019:
        // a development build takes both).
        (_, Some(position), ..) => Err(UsageError { position }),
    }
}

/// Exit code 2 for a usage error, as GNU coreutils and `clap` use it.
const USAGE_EXIT: u8 = 2;

/// Runs the mode the arguments choose and returns the process's exit code:
/// 0 when it succeeded, 1 when the self-check failed (the detector was not
/// built, or a step of `hardened` failed), 2 for a usage error.
///
/// `environment` is what `platform::settle_start_environment` returned.
/// `Failed` exits 1 before the arguments are read, in every mode: the
/// process does not hold the environment it was started with, or a failed
/// start again may have left it in a state the standard library does not
/// promise (std resets `SIGPIPE` before `execve`). `NoLocalDisplay` and
/// `Settled` change nothing yet; the window will require `Settled`.
///
/// The self-check opens no camera and no window and handles no frame. A
/// failed load logs the runtime library's path (`RuntimeError`'s text), on
/// this machine only; a usage error logs the argument's position, never
/// its text.
pub fn run(
    args: impl IntoIterator<Item = OsString>,
    accept_development: bool,
    hardened: &Report,
    environment: &StartEnvironment,
) -> ExitCode {
    if let StartEnvironment::Failed(kind) = environment {
        tracing::error!(?kind, "the start environment could not be settled");
        return ExitCode::FAILURE;
    }
    match parse(args, accept_development) {
        Ok(Mode::Idle) => {
            tracing::info!("no window yet; nothing to do");
            ExitCode::SUCCESS
        }
        Ok(Mode::SelfCheck(paths)) => self_check_exit(build_detector(paths).is_ok(), hardened),
        Err(UsageError { position }) => {
            tracing::error!(
                position,
                "this build does not accept the argument at this position"
            );
            ExitCode::from(USAGE_EXIT)
        }
    }
}

/// Builds one detector through the pipeline's factory, from the given
/// paths or else the installation's. Each failure is logged where it
/// happens.
fn build_detector(paths: Option<Paths>) -> Result<(), StageError> {
    let Paths {
        runtime_library,
        model,
    } = match paths {
        Some(paths) => paths,
        None => install::installed()?,
    };
    let mut build = yunet_factory(DetectorSource {
        runtime_library,
        model,
        model_sha256: install::YUNET_SHA256,
        // The rule the pipeline's tests build their detector with.
        rule: DetectionRule::default(),
    });
    build()?;
    tracing::info!("self-check: runtime loaded and detector ready");
    Ok(())
}

/// The self-check's exit code: 0 only when the detector was built and no
/// step of `hardened` failed (plan H4).
fn self_check_exit(detector_built: bool, hardened: &Report) -> ExitCode {
    if !detector_built {
        tracing::error!("self-check failed: no detector");
        return ExitCode::FAILURE;
    }
    if !hardened.all_done() {
        tracing::error!("self-check failed: a start-up protection failed");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::harden::{Outcome, Step};
    use crate::platform::Failure;

    const NO_DISPLAY: StartEnvironment = StartEnvironment::NoLocalDisplay;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn parsed(list: &[&str]) -> Result<Mode, UsageError> {
        parse(args(list), true)
    }

    fn at(position: usize) -> Result<Mode, UsageError> {
        Err(UsageError { position })
    }

    #[test]
    fn no_argument_is_idle_in_every_build() {
        assert_eq!(parse(args(&[]), true), Ok(Mode::Idle));
        assert_eq!(parse(args(&[]), false), Ok(Mode::Idle));
    }

    #[test]
    fn the_development_arguments_choose_the_self_check() {
        assert_eq!(parsed(&["--self-check"]), Ok(Mode::SelfCheck(None)));
        let both = Ok(Mode::SelfCheck(Some(Paths {
            runtime_library: PathBuf::from("/lib/ort"),
            model: PathBuf::from("m.onnx"),
        })));
        assert_eq!(
            parsed(&[
                "--self-check",
                "--onnxruntime",
                "/lib/ort",
                "--model",
                "m.onnx"
            ]),
            both
        );
        assert_eq!(
            parsed(&[
                "--model",
                "m.onnx",
                "--onnxruntime",
                "/lib/ort",
                "--self-check"
            ]),
            both
        );
    }

    #[test]
    fn a_build_without_development_arguments_refuses_every_one() {
        for list in [
            &["--self-check"][..],
            &[
                "--self-check",
                "--onnxruntime",
                "/lib/ort",
                "--model",
                "m.onnx",
            ],
            &["--model", "m.onnx"],
            &["anything"],
        ] {
            assert_eq!(parse(args(list), false), at(1), "{list:?}");
        }
    }

    #[test]
    fn unknown_repeated_and_value_less_arguments_are_usage_errors() {
        assert_eq!(parsed(&["--verbose"]), at(1));
        assert_eq!(parsed(&["--self-check", "--self-check"]), at(2));
        assert_eq!(
            parsed(&["--self-check", "--model", "a", "--model", "b"]),
            at(4)
        );
        assert_eq!(parsed(&["--self-check", "--onnxruntime"]), at(3));
        assert_eq!(parsed(&["--self-check", "--model"]), at(3));
    }

    /// ADR-0019: a development build takes both paths, or neither.
    #[test]
    fn one_path_without_the_other_is_a_usage_error() {
        assert_eq!(
            parsed(&["--self-check", "--onnxruntime", "/lib/ort"]),
            at(2)
        );
        assert_eq!(parsed(&["--self-check", "--model", "m.onnx"]), at(2));
        assert_eq!(parsed(&["--model", "m.onnx", "--self-check"]), at(1));
    }

    #[test]
    fn a_path_without_the_self_check_is_a_usage_error() {
        assert_eq!(parsed(&["--onnxruntime", "/lib/ort"]), at(1));
        assert_eq!(parsed(&["--model", "m.onnx"]), at(1));
    }

    #[test]
    fn run_exits_2_on_a_usage_error_and_0_when_idle() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        assert_eq!(
            run(args(&["--self-check"]), false, &done, &NO_DISPLAY),
            ExitCode::from(2)
        );
        assert_eq!(
            run(args(&["--verbose"]), true, &done, &NO_DISPLAY),
            ExitCode::from(2)
        );
        assert_eq!(run(args(&[]), false, &done, &NO_DISPLAY), ExitCode::SUCCESS);
    }

    #[test]
    fn a_self_check_without_a_runtime_exits_1() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let missing = std::env::temp_dir().join("garim-no-such-dir/libonnxruntime");
        let list = [
            OsString::from("--self-check"),
            OsString::from("--onnxruntime"),
            missing.into_os_string(),
            OsString::from("--model"),
            OsString::from("m.onnx"),
        ];
        assert_eq!(run(list, true, &done, &NO_DISPLAY), ExitCode::from(1));
    }

    #[test]
    fn the_self_check_exits_0_only_when_built_and_hardened() {
        let done = Report::with_steps([
            Some((Step::NotDumpable, Outcome::Skipped)),
            Some((Step::CoreLimit, Outcome::Done)),
            None,
            None,
        ]);
        let failed = Report::with_steps([
            Some((Step::ErrorMode, Outcome::Done)),
            Some((Step::ErrorReportHeap, Outcome::Failed(5))),
            None,
            None,
        ]);
        assert_eq!(self_check_exit(true, &done), ExitCode::SUCCESS);
        assert_eq!(self_check_exit(false, &done), ExitCode::from(1));
        assert_eq!(self_check_exit(true, &failed), ExitCode::from(1));
        assert_eq!(self_check_exit(false, &failed), ExitCode::from(1));
    }

    /// Everything logged while `body` runs, one formatted event per line.
    fn logged(body: impl FnOnce()) -> String {
        #[derive(Clone)]
        struct Shared(Arc<Mutex<Vec<u8>>>);
        impl Write for Shared {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let shared = Shared(Arc::new(Mutex::new(Vec::new())));
        let writer = shared.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(subscriber, body);
        String::from_utf8(shared.0.lock().unwrap().clone()).unwrap()
    }

    #[test]
    fn report_warns_of_a_failed_step_with_its_code() {
        let report = Report::with_steps([
            Some((Step::NotDumpable, Outcome::Skipped)),
            Some((Step::CoreLimit, Outcome::Failed(1))),
            None,
            None,
        ]);
        let text = logged(|| self::report(&report));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].contains(" INFO ") && lines[0].contains("NotDumpable"));
        assert!(lines[0].contains("Skipped"), "{text}");
        assert!(lines[1].contains(" WARN ") && lines[1].contains("CoreLimit"));
        assert!(lines[1].contains("code=1"), "{text}");
    }

    #[test]
    fn report_says_info_for_steps_done() {
        let report = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let text = logged(|| self::report(&report));
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(
            text.contains(" INFO ") && text.contains("CoreLimit"),
            "{text}"
        );
    }

    fn a_missing_runtime() -> Vec<OsString> {
        let missing = std::env::temp_dir().join("garim-no-such-dir/libonnxruntime");
        vec![
            OsString::from("--self-check"),
            OsString::from("--onnxruntime"),
            missing.into_os_string(),
            OsString::from("--model"),
            OsString::from("m.onnx"),
        ]
    }

    #[test]
    fn a_failed_start_environment_exits_1_in_every_mode() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        for kind in [Failure::NoExecutable, Failure::Exec, Failure::NotSettled] {
            let failed = StartEnvironment::Failed(kind);
            for list in [args(&[]), a_missing_runtime(), args(&["--verbose"])] {
                let mut code = None;
                let text = logged(|| code = Some(run(list.clone(), true, &done, &failed)));
                assert_eq!(code, Some(ExitCode::FAILURE), "{kind:?} {list:?}");
                assert!(text.contains("could not be settled"), "{text}");
                assert!(!text.contains("self-check failed"), "{text}");
            }
        }
    }

    #[test]
    fn no_local_display_does_not_stop_the_self_check_or_idle() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        assert_eq!(run(args(&[]), true, &done, &NO_DISPLAY), ExitCode::SUCCESS);
        let mut code = None;
        let text = logged(|| code = Some(run(a_missing_runtime(), true, &done, &NO_DISPLAY)));
        // The self-check ran and failed on its own account.
        assert_eq!(code, Some(ExitCode::FAILURE));
        assert!(text.contains("self-check failed: no detector"), "{text}");
        assert!(!text.contains("could not be settled"), "{text}");
    }

    #[test]
    fn a_settled_environment_runs_idle_and_the_self_check_as_before() {
        let done = Report::with_steps([Some((Step::CoreLimit, Outcome::Done)), None, None, None]);
        let settled =
            StartEnvironment::Settled(crate::platform::Settled::for_tests(true, true, true));
        assert_eq!(run(args(&[]), true, &done, &settled), ExitCode::SUCCESS);
        let mut code = None;
        let text = logged(|| code = Some(run(a_missing_runtime(), true, &done, &settled)));
        assert_eq!(code, Some(ExitCode::FAILURE));
        assert!(text.contains("self-check failed: no detector"), "{text}");
        assert!(!text.contains("could not be settled"), "{text}");
        assert_eq!(
            run(args(&["--verbose"]), true, &done, &settled),
            ExitCode::from(2)
        );
    }
}
