// SPDX-License-Identifier: GPL-3.0-or-later
//! Repository-wide conventions from `rust.md` that a test can check.

use std::path::{Path, PathBuf};

const SPDX_LINE: &str = "// SPDX-License-Identifier: GPL-3.0-or-later";

/// Collects every `.rs` file under `dir`, skipping `target` and dot directories.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name != "target" && !name.starts_with('.') {
                rust_files(&path, out)?;
            }
        } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

#[test]
fn every_rust_file_starts_with_the_spdx_line() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    rust_files(&root, &mut files)?;
    let mut missing = Vec::new();
    for path in &files {
        let text = std::fs::read_to_string(path)?;
        let first = text.lines().next().unwrap_or_default();
        if first.trim_end_matches('\r') != SPDX_LINE {
            missing.push(path.clone());
        }
    }
    assert!(!files.is_empty());
    assert!(
        files
            .iter()
            .any(|p| p.ends_with("crates/garim-core/tests/repo_conventions.rs"))
    );
    assert!(
        missing.is_empty(),
        "files without the SPDX line: {missing:?}"
    );
    Ok(())
}
