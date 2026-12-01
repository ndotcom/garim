// SPDX-License-Identifier: GPL-3.0-or-later
//! The built program sets the ONNX Runtime switches itself, as its first
//! action, and nothing loads the runtime before `onnx_runtime` (ADR-0007).
//! Each test runs the debug binary's development self-check in a child
//! process with an entirely empty environment, or one holding only the
//! variables the test names: `onnx_runtime` refuses to load the library
//! unless both switches are exactly `1`, so a loaded runtime proves `main`
//! set them.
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

const READY: &str = "self-check: runtime loaded and detector ready";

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

/// A copy of the bundled model with one bit flipped, under a unique name
/// in the system's temp directory, deleted on drop.
struct ChangedModel(PathBuf);

impl ChangedModel {
    fn new() -> ChangedModel {
        let name = format!("garim-{}-first-actions.onnx", std::process::id());
        let path = std::env::temp_dir().join(name);
        let mut bytes = std::fs::read(bundled_model()).unwrap();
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
    let model = ChangedModel::new();
    let (code, stderr) = outcome(&mut program(Some((&library, &model.0))));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("SHA-256 differs"), "{stderr}");
    assert!(!stderr.contains(READY), "{stderr}");
}

#[test]
fn no_argument_exits_cleanly() {
    let (code, stderr) = outcome(&mut program(None));
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stderr.contains("no window yet"), "{stderr}");
    // The hardening report reaches the log, so logging started before it.
    assert!(stderr.contains("start-up protection"), "{stderr}");
}
