// SPDX-License-Identifier: GPL-3.0-or-later
//! Repository-wide conventions from `rust.md` that a test can check.

use std::path::{Path, PathBuf};

const SPDX_LINE: &str = "// SPDX-License-Identifier: GPL-3.0-or-later";

/// The crate roots the walk must find, so a walker that skips sources fails.
const CRATE_ROOTS: [&str; 6] = [
    "crates/garim-core/src/lib.rs",
    "crates/garim-vision/src/lib.rs",
    "crates/garim-render/src/lib.rs",
    "crates/garim-capture/src/lib.rs",
    "crates/garim-vcam/src/lib.rs",
    "crates/garim-app/src/main.rs",
];

fn first_line_is_spdx(text: &str) -> bool {
    text.lines()
        .next()
        .is_some_and(|line| line.trim_end_matches('\r') == SPDX_LINE)
}

/// Collects every entry named `*.rs` under `dir` that is a file or a symlink
/// (symlinks are not followed, so the caller can reject them). Skips dot
/// directories and any directory holding a `CACHEDIR.TAG`, which cargo writes
/// into every target directory whatever its name.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if !hidden && !path.join("CACHEDIR.TAG").exists() {
                rust_files(&path, out)?;
            }
        } else if (file_type.is_file() || file_type.is_symlink())
            && path.extension().is_some_and(|ext| ext == "rs")
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Splits `files` into symlinks (never allowed) and files whose first line is
/// not the SPDX line.
fn violations(files: &[PathBuf]) -> std::io::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut symlinks = Vec::new();
    let mut missing = Vec::new();
    for path in files {
        if path.symlink_metadata()?.file_type().is_symlink() {
            symlinks.push(path.clone());
        } else if !first_line_is_spdx(&std::fs::read_to_string(path)?) {
            missing.push(path.clone());
        }
    }
    Ok((symlinks, missing))
}

/// A fresh scratch directory for one test, outside the repository.
fn scratch_dir(test: &str) -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "garim-repo-conventions-{}-{test}",
        std::process::id()
    ));
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[test]
fn every_rust_file_starts_with_the_spdx_line() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    rust_files(&root, &mut files)?;
    let (symlinks, missing) = violations(&files)?;
    assert!(
        files
            .iter()
            .any(|p| p.ends_with("crates/garim-core/tests/repo_conventions.rs"))
    );
    for crate_root in CRATE_ROOTS {
        assert!(
            files.iter().any(|p| p.ends_with(crate_root)),
            "the walk did not find {crate_root}"
        );
    }
    assert!(
        symlinks.is_empty(),
        "symlinked sources are not allowed: {symlinks:?}"
    );
    assert!(
        missing.is_empty(),
        "files without the SPDX line: {missing:?}"
    );
    Ok(())
}

#[test]
fn spdx_check_rejects_a_missing_or_altered_line() {
    assert!(!first_line_is_spdx(""));
    assert!(!first_line_is_spdx(
        "//SPDX-License-Identifier: GPL-3.0-or-later\n"
    ));
    assert!(!first_line_is_spdx(
        "\u{feff}// SPDX-License-Identifier: GPL-3.0-or-later\n"
    ));
    assert!(!first_line_is_spdx("// SPDX-License-Identifier: MIT\n"));
    assert!(!first_line_is_spdx(
        "//! doc\n// SPDX-License-Identifier: GPL-3.0-or-later\n"
    ));
    assert!(!first_line_is_spdx(
        "// SPDX-License-Identifier: GPL-3.0-or-later OR MIT\n"
    ));
    assert!(!first_line_is_spdx(
        " // SPDX-License-Identifier: GPL-3.0-or-later\n"
    ));
    assert!(first_line_is_spdx(
        "// SPDX-License-Identifier: GPL-3.0-or-later\r\n//! doc\r\n"
    ));
    assert!(first_line_is_spdx(
        "// SPDX-License-Identifier: GPL-3.0-or-later\n//! doc\n"
    ));
}

#[test]
fn walk_skips_cache_tagged_directories_but_not_a_directory_named_target()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = scratch_dir("cachedir")?;
    std::fs::create_dir_all(dir.join("build"))?;
    std::fs::write(
        dir.join("build/CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )?;
    std::fs::write(dir.join("build/generated.rs"), "")?;
    std::fs::create_dir_all(dir.join("target"))?;
    std::fs::write(dir.join("target/source.rs"), "")?;
    let mut files = Vec::new();
    rust_files(&dir, &mut files)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(files, vec![dir.join("target/source.rs")]);
    Ok(())
}

// Creating a symlink on Windows needs a privilege CI does not grant.
#[cfg(unix)]
#[test]
fn symlinked_source_is_reported() -> Result<(), Box<dyn std::error::Error>> {
    let dir = scratch_dir("symlink")?;
    std::fs::write(dir.join("real.txt"), format!("{SPDX_LINE}\n"))?;
    std::os::unix::fs::symlink(dir.join("real.txt"), dir.join("link.rs"))?;
    let mut files = Vec::new();
    rust_files(&dir, &mut files)?;
    let (symlinks, missing) = violations(&files)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(symlinks, vec![dir.join("link.rs")]);
    assert!(missing.is_empty());
    Ok(())
}
