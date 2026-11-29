// SPDX-License-Identifier: GPL-3.0-or-later
//! `onnx_runtime()` refuses bad library paths with an error, never a panic.
//!
//! This binary never loads a real ONNX Runtime library, so every call here
//! reaches the loader fresh (`ort` caches only a successful load).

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
