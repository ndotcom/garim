// SPDX-License-Identifier: GPL-3.0-or-later
//! The built program sets the ONNX Runtime switches itself, as its first
//! action, and nothing loads the runtime before `onnx_runtime` (ADR-0007).
//! Each test runs the debug binary's development self-check in a child
//! process with an entirely empty environment, or one holding only the
//! variables the test names: `onnx_runtime` refuses to load the library
//! unless both switches are exactly `1`, so a loaded runtime proves `main`
//! set them.
//!
//! No test runs the program in its idle mode where a window could open: the
//! one run without `--self-check` either has no display (Linux) or stops
//! at a usage error. On Windows this matters twice: a runner whose window
//! station is visible and whose graphics driver cannot make the drawing
//! surface (a basic display driver) would show the message box that says
//! the window could not be opened, and the job would wait for a click
//! until it timed out.
//!
//! These tests run the product binary with piped standard handles; with
//! a pipe as standard error the program joins no console
//! (`platform::attach_parent_console`). `a_redirect_from_cmd_gets_the_usage_line`
//! covers a redirect passed without `STARTF_USESTDHANDLES`.
//!
//! The runs that load the runtime need the library at
//! `GARIM_ONNXRUNTIME_TEST_LIBRARY` in the test's own environment; the
//! child never sees that variable.

#![expect(
    clippy::unwrap_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use garim_app::i18n::{Locale, Strings};
use garim_app::platform::{SYSTEM, System};
use garim_app::start::START_IDS;

const READY: &str = "self-check: runtime loaded and detector ready";
/// The usage error's log line (`start::run`), without its fields.
const USAGE: &str = "does not accept the argument at this position";

/// The absolute path of the ONNX Runtime library. Panics when the variable
/// is unset, so a test that needs the runtime never passes on nothing.
fn library_path() -> PathBuf {
    match std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY") {
        Some(path) => PathBuf::from(path),
        None => panic!(
            "GARIM_ONNXRUNTIME_TEST_LIBRARY is not set: run `python3 scripts/fetch_onnxruntime.py` \
             and set the variable to the absolute library path it prints"
        ),
    }
}

fn bundled_model() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../models/yunet/face_detection_yunet_2023mar.onnx")
}

/// The program with an empty environment, and `--self-check` with the two
/// given paths when there are any.
fn program(paths: Option<(&Path, &Path)>) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_garim-app"));
    command.env_clear();
    if let Some((runtime, model)) = paths {
        command
            .arg("--self-check")
            .arg("--onnxruntime")
            .arg(runtime)
            .arg("--model")
            .arg(model);
    }
    command
}

/// Runs `command`; its exit code and its stderr.
fn outcome(command: &mut Command) -> (Option<i32>, String) {
    let Output { status, stderr, .. } = command.output().unwrap();
    (status.code(), String::from_utf8_lossy(&stderr).into_owned())
}

fn assert_ready(command: &mut Command) {
    let (code, stderr) = outcome(command);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stderr.contains(READY), "{stderr}");
}

#[test]
fn the_program_sets_the_switches_itself() {
    let library = library_path();
    assert_ready(&mut program(Some((&library, &bundled_model()))));
}

/// The installed program finds its library through a canonical path, which
/// on Windows is spelt `\\?\C:\...`; that spelling goes through the narrowed
/// load of the library's imports and the real load, and the check is ready.
#[test]
fn the_self_check_is_ready_with_the_products_path_spelling() {
    let library = std::fs::canonicalize(library_path()).unwrap();
    assert_ready(&mut program(Some((&library, &bundled_model()))));
}

#[test]
fn the_program_overrides_switches_set_to_zero() {
    let library = library_path();
    let mut command = program(Some((&library, &bundled_model())));
    command
        .env("ORT_DISABLE_TELEMETRY", "0")
        .env("ORT_RUNNING_UNIT_TESTS", "0");
    assert_ready(&mut command);
}

/// `ort` loads the library from `ORT_DYLIB_PATH` on its first API call
/// when nothing loaded it before (`ort` rc.15 `src/lib.rs`): a call before
/// `onnx_runtime` would fail on every machine with this path.
#[test]
fn nothing_initialises_the_runtime_before_onnx_runtime() {
    let library = library_path();
    let mut command = program(Some((&library, &bundled_model())));
    command.env("ORT_DYLIB_PATH", "/nonexistent/libonnxruntime");
    assert_ready(&mut command);
}

#[test]
fn a_missing_runtime_fails_the_self_check() {
    let missing = std::env::temp_dir().join("garim-no-such-dir/libonnxruntime");
    let (code, stderr) = outcome(&mut program(Some((&missing, &bundled_model()))));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains("ONNX Runtime could not be loaded"),
        "{stderr}"
    );
    assert!(!stderr.contains(READY), "{stderr}");
}

/// A copy of `model` with one bit flipped, under a name carrying the
/// test's in the system's temp directory, deleted on drop.
struct ChangedModel(PathBuf);

impl ChangedModel {
    fn new(test: &str, model: &Path) -> ChangedModel {
        let name = format!("garim-{}-{test}.onnx", std::process::id());
        let path = std::env::temp_dir().join(name);
        let mut bytes = std::fs::read(model).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0x01;
        std::fs::write(&path, bytes).unwrap();
        ChangedModel(path)
    }
}

impl Drop for ChangedModel {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Needs the real library, so the run reaches the hash step.
#[test]
fn a_changed_model_fails_the_self_check() {
    let library = library_path();
    let model = ChangedModel::new("a_changed_model_fails_the_self_check", &bundled_model());
    let (code, stderr) = outcome(&mut program(Some((&library, &model.0))));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("SHA-256 differs"), "{stderr}");
    assert!(stderr.contains("model=\"detector\""), "{stderr}");
    assert!(!stderr.contains(READY), "{stderr}");
}

const LANDMARKER_READY: &str = "self-check: landmarker ready";
const NO_LANDMARKER: &str = "self-check failed: no landmarker";

fn landmark_model() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../models/face_landmarks_detector/face_landmarks_detector.onnx")
}

/// The development self-check with the bundled detector and `landmarks`
/// as `--landmark-model`.
fn with_landmarks(landmarks: &Path) -> Command {
    let library = library_path();
    let mut command = program(Some((&library, &bundled_model())));
    command.arg("--landmark-model").arg(landmarks);
    command
}

#[test]
fn the_self_check_builds_the_landmarker_when_given() {
    let (code, stderr) = outcome(&mut with_landmarks(&landmark_model()));
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stderr.contains(READY), "{stderr}");
    assert!(stderr.contains(LANDMARKER_READY), "{stderr}");
    assert_eq!(
        lines_with(&stderr, &["the face landmarker was built", " build_ms="]),
        1,
        "{stderr}"
    );
    assert_eq!(
        lines_with(&stderr, &["the face landmarker was built"]),
        1,
        "{stderr}"
    );
}

/// How many lines of `stderr` hold every one of `parts`.
fn lines_with(stderr: &str, parts: &[&str]) -> usize {
    stderr
        .lines()
        .filter(|line| parts.iter().all(|part| line.contains(part)))
        .count()
}

/// The detector is built first, so `READY` is logged before the landmark
/// model is refused.
#[test]
fn a_changed_landmark_model_fails_the_self_check() {
    let test = "a_changed_landmark_model_fails_the_self_check";
    let model = ChangedModel::new(test, &landmark_model());
    let (code, stderr) = outcome(&mut with_landmarks(&model.0));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains(READY), "{stderr}");
    assert!(stderr.contains("SHA-256 differs"), "{stderr}");
    assert!(stderr.contains("model=\"landmarks\""), "{stderr}");
    assert!(stderr.contains(NO_LANDMARKER), "{stderr}");
    assert!(!stderr.contains(LANDMARKER_READY), "{stderr}");
    assert!(
        !stderr.contains("the face landmarker was built"),
        "{stderr}"
    );
    assert!(!stderr.contains(test), "a path in the log: {stderr}");
}

#[test]
fn a_missing_landmark_model_fails_the_self_check() {
    let test = "a_missing_landmark_model_fails_the_self_check";
    let dir = std::env::temp_dir().join(format!("garim-{}-{test}", std::process::id()));
    let (code, stderr) = outcome(&mut with_landmarks(&dir.join("missing.onnx")));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains(READY), "{stderr}");
    assert!(
        stderr.contains("the model file could not be read"),
        "{stderr}"
    );
    assert!(stderr.contains("model=\"landmarks\""), "{stderr}");
    assert!(stderr.contains(NO_LANDMARKER), "{stderr}");
    assert!(
        !stderr.contains("the face landmarker was built"),
        "{stderr}"
    );
    assert!(!stderr.contains(test), "a path in the log: {stderr}");
}

#[test]
fn the_self_check_without_a_landmark_model_skips_it_and_says_so() {
    let library = library_path();
    let (code, stderr) = outcome(&mut program(Some((&library, &bundled_model()))));
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        stderr.contains("self-check: no landmark model was given; not checked"),
        "{stderr}"
    );
    assert!(!stderr.contains(LANDMARKER_READY), "{stderr}");
}

const SEGMENTER_READY: &str = "self-check: background model ready";
const NO_SEGMENTER: &str = "self-check failed: no background model";

fn segmenter_model() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../models/selfie_segmenter_landscape/selfie_segmenter_landscape.onnx")
}

/// The development self-check with the bundled detector and `segmenter`
/// as `--segmenter-model`.
fn with_segmenter(segmenter: &Path) -> Command {
    let library = library_path();
    let mut command = program(Some((&library, &bundled_model())));
    command.arg("--segmenter-model").arg(segmenter);
    command
}

#[test]
fn the_self_check_without_a_segmenter_model_says_not_checked() {
    let library = library_path();
    let (code, stderr) = outcome(&mut program(Some((&library, &bundled_model()))));
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        stderr.contains("self-check: no background model was given; not checked"),
        "{stderr}"
    );
    assert!(!stderr.contains(SEGMENTER_READY), "{stderr}");
}

#[test]
fn the_self_check_builds_the_segmenter_model() {
    let (code, stderr) = outcome(&mut with_segmenter(&segmenter_model()));
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stderr.contains(READY), "{stderr}");
    assert!(stderr.contains(SEGMENTER_READY), "{stderr}");
    assert_eq!(
        lines_with(&stderr, &["the background model was built", " build_ms="]),
        1,
        "{stderr}"
    );
    assert_eq!(
        lines_with(&stderr, &["the background model was built"]),
        1,
        "{stderr}"
    );
}

#[test]
fn a_missing_segmenter_model_fails_the_self_check() {
    let test = "a_missing_segmenter_model_fails_the_self_check";
    let dir = std::env::temp_dir().join(format!("garim-{}-{test}", std::process::id()));
    let (code, stderr) = outcome(&mut with_segmenter(&dir.join("missing.onnx")));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains(READY), "{stderr}");
    assert!(
        stderr.contains("the model file could not be read"),
        "{stderr}"
    );
    assert!(stderr.contains("model=\"segmenter\""), "{stderr}");
    assert!(stderr.contains(NO_SEGMENTER), "{stderr}");
    assert!(!stderr.contains(SEGMENTER_READY), "{stderr}");
    assert!(
        !stderr.contains("the background model was built"),
        "{stderr}"
    );
    assert!(!stderr.contains(test), "a path in the log: {stderr}");
}

#[test]
fn a_changed_segmenter_model_fails_the_self_check() {
    let test = "a_changed_segmenter_model_fails_the_self_check";
    let model = ChangedModel::new(test, &segmenter_model());
    let (code, stderr) = outcome(&mut with_segmenter(&model.0));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains(READY), "{stderr}");
    assert!(stderr.contains("SHA-256 differs"), "{stderr}");
    assert!(stderr.contains("model=\"segmenter\""), "{stderr}");
    assert!(stderr.contains(NO_SEGMENTER), "{stderr}");
    assert!(!stderr.contains(SEGMENTER_READY), "{stderr}");
    assert!(
        !stderr.contains("the background model was built"),
        "{stderr}"
    );
    assert!(!stderr.contains(test), "a path in the log: {stderr}");
}

/// The line `id` of `start.ftl` in every shipped language: the child's
/// locale under an empty environment is not known for certain (on macOS it
/// follows the user's preferred languages, which an emptied environment
/// does not change), so any shipped language may be the one it writes in.
fn start_line(id: &str) -> Vec<String> {
    Locale::SHIPPED
        .map(|locale| Strings::new(locale).label(id))
        .to_vec()
}

/// How many lines of `stderr` are exactly the start line `id`, in either
/// locale.
fn start_line_count(stderr: &str, id: &str) -> usize {
    let texts = start_line(id);
    stderr
        .lines()
        .filter(|line| texts.contains(&(*line).to_owned()))
        .count()
}

/// An emptied environment has no display on Linux, while elsewhere there
/// is nothing to settle. The child's log must report the outcome this
/// build's `SYSTEM` implies (checked without a `cfg` in the test), and the
/// rest of the run must match that outcome.
///
/// No run reaches the window, which would open and wait for a user: where
/// the environment settles (not Linux), the program gets an argument a
/// debug build does not accept, so it stops at the usage error, which is
/// read after the settle step; on Linux it gets no argument, since the
/// no-display line is written only in the idle mode, and without a display
/// no window can open.
#[test]
fn the_program_settles_before_its_mode_or_says_there_is_no_display() {
    let linux = SYSTEM == System::Linux;
    let mut command = program(None);
    if !linux {
        command.arg("--garim-test-unknown");
    }
    let (code, stderr) = outcome(&mut command);
    // The hardening report reaches the log, so logging started before it.
    assert!(stderr.contains("start-up protection"), "{stderr}");
    let settled = stderr.find("start environment settled");
    assert_eq!(settled.is_some(), !linux, "{stderr}");
    let no_display = start_line_count(&stderr, "start-no-local-display");
    if let Some(settled) = settled {
        assert_eq!(code, Some(2), "{stderr}");
        let usage = stderr.find(USAGE);
        assert!(usage.is_some_and(|usage| usage > settled), "{stderr}");
        assert!(stderr.contains("position=1"), "{stderr}");
        assert_eq!(no_display, 0, "{stderr}");
    } else {
        assert_eq!(code, Some(1), "{stderr}");
        assert!(
            stderr.contains("no local display; the window cannot open"),
            "{stderr}"
        );
        assert_eq!(no_display, 1, "{stderr}");
    }
    assert_eq!(
        start_line_count(&stderr, "start-could-not-start"),
        0,
        "{stderr}"
    );
}

/// A redirect made by cmd (`2>file`) reaches Garim by plain inheritance,
/// without the start-up flag `STARTF_USESTDHANDLES` that `Command` always
/// sets; that is the case in which joining a console would replace the
/// passed standard error with the console's. So the program is started
/// through cmd, which the harness gives pipes and which has a console of
/// its own, and the usage error's lines must be in the file, not in that
/// console. cmd waits for the child and exits with its code. Standard
/// output goes to `nul`, a character device, so that only standard error
/// decides whether the console is joined. `/D` keeps cmd from running a
/// machine's AutoRun commands first, as Rust's standard library does when
/// it starts a batch file.
///
/// cmd does not parse MSVC quoting: with `/S /C` it removes the first and
/// the last quote of the rest of the line and runs what is between, so
/// both paths, which may hold spaces, keep their own quotes.
#[cfg(windows)]
#[test]
fn a_redirect_from_cmd_gets_the_usage_line() {
    use std::ffi::OsString;
    use std::os::windows::process::CommandExt;

    let file = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("garim-{}-cmd-redirect.txt", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let mut line = OsString::from(concat!(
        "/D /S /C \"\"",
        env!("CARGO_BIN_EXE_garim-app"),
        "\" --garim-test-unknown >nul 2>\""
    ));
    line.push(&file);
    line.push("\"\"");
    let mut command = Command::new("cmd");
    command.env_clear().raw_arg(line);
    let (code, cmd_stderr) = outcome(&mut command);
    let logged = std::fs::read_to_string(&file).unwrap_or_default();
    let _ = std::fs::remove_file(&file);
    assert_eq!(code, Some(2), "cmd: {cmd_stderr}; file: {logged}");
    assert!(logged.contains(USAGE), "{logged}");
    assert!(logged.contains("position=1"), "{logged}");
}

/// The self-check ignores whether a display was found (`NoLocalDisplay`
/// on Linux, `Settled` elsewhere) and writes no start line.
#[test]
fn the_self_check_writes_no_start_line_whatever_the_display() {
    let library = library_path();
    let (code, stderr) = outcome(&mut program(Some((&library, &bundled_model()))));
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stderr.contains(READY), "{stderr}");
    for id in START_IDS {
        for text in start_line(id) {
            assert!(!stderr.contains(&text), "{id}: {stderr}");
        }
    }
}
