// SPDX-License-Identifier: GPL-3.0-or-later
//! `onnx_runtime()` refuses bad library paths with an error, never a panic.
//!
//! This binary never loads a real ONNX Runtime library, so every call here
//! reaches the loader fresh (`ort` caches only a successful load). The
//! telemetry switches come from `.cargo/config.toml` (ADR-0007).

use std::path::{Path, PathBuf};

use garim_vision::runtime::{RuntimeError, onnx_runtime};

/// A file under the test target directory holding text, named like a
/// library of this platform, so the loader is asked to open it.
fn not_a_library(name: &str) -> std::io::Result<PathBuf> {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("{name}.{}", std::env::consts::DLL_EXTENSION));
    std::fs::write(&path, "this is text, not a shared library\n")?;
    Ok(path)
}

#[test]
fn relative_library_path_is_refused() {
    let path = Path::new("onnxruntime-library");
    match onnx_runtime(path) {
        Err(RuntimeError::RelativePath(refused)) => assert_eq!(refused, path),
        other => panic!("expected RelativePath, got {other:?}"),
    }
}

#[test]
fn missing_library_is_an_error_not_a_panic() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-such-onnxruntime-library");
    match onnx_runtime(&path) {
        Err(RuntimeError::Missing(missing)) => assert_eq!(missing, path),
        other => panic!("expected Missing, got {other:?}"),
    }
}

#[test]
fn file_that_is_not_a_library_is_an_error_not_a_panic() -> std::io::Result<()> {
    let path = not_a_library("not-a-library")?;
    match onnx_runtime(&path) {
        Err(RuntimeError::Load { path: failed, .. }) => assert_eq!(failed, path),
        other => panic!("expected Load, got {other:?}"),
    }
    Ok(())
}

#[test]
fn a_failure_is_not_remembered() -> std::io::Result<()> {
    let first = not_a_library("first-not-a-library")?;
    let second = not_a_library("second-not-a-library")?;
    for path in [first, second] {
        match onnx_runtime(&path) {
            Err(RuntimeError::Load { path: failed, .. }) => assert_eq!(failed, path),
            other => panic!("expected Load for {}, got {other:?}", path.display()),
        }
    }
    Ok(())
}

/// Set in a child of the test below to the switch the child runs without.
const CHILD_MARKER: &str = "GARIM_SWITCH_CHILD";

/// `onnx_runtime` reads the real process environment, not a stand-in: this
/// test runs itself twice as a child process, each time with one switch
/// removed and the other set to `1`, and the child expects the refusal that
/// names the removed one. No library is loaded, in parent or child.
#[test]
fn onnx_runtime_reads_the_process_environment() {
    const NAME: &str = "onnx_runtime_reads_the_process_environment";
    if let Some(missing) = std::env::var_os(CHILD_MARKER) {
        let library = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        match onnx_runtime(&library) {
            Err(RuntimeError::TelemetrySwitch { variable }) => assert_eq!(variable, missing),
            other => panic!("{missing:?} removed: expected TelemetrySwitch, got {other:?}"),
        }
        return;
    }
    let switches = ["ORT_DISABLE_TELEMETRY", "ORT_RUNNING_UNIT_TESTS"];
    for (removed, kept) in [(switches[0], switches[1]), (switches[1], switches[0])] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture"])
            .env_remove(removed)
            .env(kept, "1")
            .env(CHILD_MARKER, removed)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.contains("test result: ok. 1 passed;"),
            "child without {removed} ({}):\n--- stdout\n{stdout}\n--- stderr\n{stderr}",
            output.status
        );
    }
}
