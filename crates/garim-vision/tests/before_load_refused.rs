// SPDX-License-Identifier: GPL-3.0-or-later
//! A hook that fails stops the load: the real library is not loaded.
//!
//! A binary of its own: the runtime is process-wide, and a runtime built by
//! another test in this process would answer before the hook is reached.

#![expect(
    clippy::unwrap_used,
    reason = "the shared test helpers unwrap; a failed setup fails the test"
)]

#[expect(dead_code, reason = "this binary uses only the library path")]
mod common;

use std::path::{Path, PathBuf};

use garim_vision::runtime::{RuntimeError, onnx_runtime, onnx_runtime_before_load};

fn failing(_: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("refused by the test"))
}

/// `ort` keeps the first library that loads and builds every later
/// environment from it, whatever path it is given. So if the first call had
/// loaded the real library, the second call, over a file that is not a
/// library, would succeed; a `Load` error shows nothing was loaded.
#[test]
fn a_failed_hook_loads_nothing() -> std::io::Result<()> {
    let library = common::library_path();
    match onnx_runtime_before_load(&library, failing) {
        Err(RuntimeError::BeforeLoad { path, .. }) => assert_eq!(path, library),
        other => panic!("expected BeforeLoad, got {other:?}"),
    }
    let text: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "before-load-not-a-library.{}",
        std::env::consts::DLL_EXTENSION
    ));
    std::fs::write(&text, "this is text, not a shared library\n")?;
    match onnx_runtime(&text) {
        Err(RuntimeError::Load { .. }) => Ok(()),
        other => panic!("expected Load, got {other:?}"),
    }
}
