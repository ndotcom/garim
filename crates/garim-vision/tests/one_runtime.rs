// SPDX-License-Identifier: GPL-3.0-or-later
//! ONNX Runtime is initialised in one place, with telemetry off (ADR-0007).
//! `clippy.toml` disallows the calls by path; this scan also catches a name
//! clippy cannot resolve (a renamed import, a path after an `ort` bump).

use std::path::{Path, PathBuf};

/// Calls that load or initialise ONNX Runtime.
const FORBIDDEN: [&str; 3] = ["init_from", "ort::init", "ort::api"];
/// The one file that may name them.
const RUNTIME: &str = "crates/garim-vision/src/runtime.rs";
/// This file, which names them as strings.
const THIS_FILE: &str = "crates/garim-vision/tests/one_runtime.rs";

/// Every `*.rs` file under `dir`, skipping dot directories and `target`.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if entry.file_type()?.is_dir() {
            if !name.starts_with('.') && name != "target" {
                rust_files(&path, out)?;
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
    Ok(())
}

#[test]
fn onnx_runtime_is_initialised_in_one_place_with_telemetry_off() -> std::io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for dir in ["crates", "platform"] {
        if root.join(dir).is_dir() {
            rust_files(&root.join(dir), &mut files)?;
        }
    }
    assert!(
        files.iter().any(|f| f.ends_with(RUNTIME)),
        "the walk missed {RUNTIME}"
    );
    let mut offenders = Vec::new();
    for file in &files {
        if file.ends_with(RUNTIME) || file.ends_with(THIS_FILE) {
            continue;
        }
        let text = std::fs::read_to_string(file)?;
        if FORBIDDEN.iter().any(|call| text.contains(call)) {
            offenders.push(file.display().to_string());
        }
    }
    assert_eq!(
        offenders,
        Vec::<String>::new(),
        "only {RUNTIME} may initialise ONNX Runtime"
    );
    let runtime = std::fs::read_to_string(root.join(RUNTIME))?;
    assert!(runtime.contains(".with_telemetry(false)"));
    Ok(())
}
