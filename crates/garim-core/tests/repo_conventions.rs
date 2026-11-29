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
/// directories, any directory holding a `CACHEDIR.TAG`, and the directories in
/// `skip`, which must come from `canonical_dirs`. A target directory restored
/// from a CI cache has no `CACHEDIR.TAG`, so the build's target directory is
/// passed in `skip` rather than guessed from its name.
fn rust_files(dir: &Path, skip: &[PathBuf], out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            let tagged = path.join("CACHEDIR.TAG").exists();
            if !hidden && !tagged && !skip.contains(&path.canonicalize()?) {
                rust_files(&path, skip, out)?;
            }
        } else if (file_type.is_file() || file_type.is_symlink())
            && path.extension().is_some_and(|ext| ext == "rs")
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Canonical forms of the `dirs` that exist, so `a/../b` and a symlinked
/// temporary path compare equal to the paths the walk meets. A directory that
/// does not exist cannot be entered, so dropping it changes nothing.
fn canonical_dirs(dirs: &[PathBuf]) -> Vec<PathBuf> {
    dirs.iter()
        .filter_map(|dir| dir.canonicalize().ok())
        .collect()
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
    let mut target_dirs = vec![root.join("target")];
    // `join` keeps an absolute value as it is and resolves a relative one
    // against the workspace root, as cargo does.
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        target_dirs.push(root.join(dir));
    }
    let mut files = Vec::new();
    rust_files(&root, &canonical_dirs(&target_dirs), &mut files)?;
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
fn walk_skips_tagged_and_listed_directories_but_walks_another_named_target()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = scratch_dir("skip")?;
    std::fs::create_dir_all(dir.join("tagged"))?;
    std::fs::write(
        dir.join("tagged/CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n",
    )?;
    std::fs::write(dir.join("tagged/generated.rs"), "")?;
    // Listed in `skip` (by a non-canonical path) and without a tag, as a
    // target directory restored from a CI cache is.
    std::fs::create_dir_all(dir.join("listed"))?;
    std::fs::write(dir.join("listed/generated.rs"), "")?;
    std::fs::create_dir_all(dir.join("src/target"))?;
    std::fs::write(dir.join("src/target/source.rs"), "")?;
    let skip = canonical_dirs(&[dir.join("src/../listed")]);
    let mut files = Vec::new();
    rust_files(&dir, &skip, &mut files)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(skip.len(), 1);
    assert_eq!(files, vec![dir.join("src/target/source.rs")]);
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
    rust_files(&dir, &[], &mut files)?;
    let (symlinks, missing) = violations(&files)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(symlinks, vec![dir.join("link.rs")]);
    assert!(missing.is_empty());
    Ok(())
}

/// `text` without its comment lines, so doc comments and doctests do not
/// count as code.
fn without_comment_lines(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A function item found by [`functions`]: its name, its return type (empty
/// for none) and the byte range of its body (braces included).
struct Function {
    name: String,
    returns: String,
    body: std::ops::Range<usize>,
}

/// The index just past the brace that closes the one at `open`.
fn matching_brace(code: &str, open: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (offset, c) in code[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + offset + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn starts_word(code: &str, at: usize) -> bool {
    code[..at]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_alphanumeric() && c != '_')
}

/// Every `fn` with a body in `code`, found by brace matching. Good enough for
/// the files checked here, whose code has no braces inside string or char literals once
/// comment lines are removed.
fn functions(code: &str) -> Vec<Function> {
    let mut found = Vec::new();
    for (at, _) in code.match_indices("fn ") {
        let rest = &code[at + 3..];
        let (Some(open), semi) = (rest.find('{'), rest.find(';')) else {
            continue;
        };
        if !starts_word(code, at) || semi.is_some_and(|semi| semi < open) {
            continue;
        }
        let signature = &rest[..open];
        let open = at + 3 + open;
        if let Some(close) = matching_brace(code, open) {
            found.push(Function {
                name: rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect(),
                returns: signature
                    .split_once("->")
                    .map_or(String::new(), |(_, ret)| ret.trim().to_owned()),
                body: open..close,
            });
        }
    }
    found
}

/// `code`'s lines, with every `impl` header joined up to its `{` and every
/// `#[derive(` joined up to its `]`, so a header rustfmt splits over several
/// lines is matched as one.
fn joined_headers(code: &str) -> Vec<String> {
    let mut joined = Vec::new();
    let mut pending: Option<(String, char)> = None;
    for line in code.lines().map(str::trim) {
        let (text, end) = match pending.take() {
            Some((text, end)) => (format!("{text} {line}"), end),
            None if line.starts_with("impl") => (line.to_owned(), '{'),
            None if line.starts_with("#[derive(") => (line.to_owned(), ']'),
            None => (line.to_owned(), '\n'),
        };
        if end == '\n' || line.contains(end) {
            joined.push(text);
        } else {
            pending = Some((text, end));
        }
    }
    joined.extend(pending.map(|(text, _)| text));
    joined
}

/// Derives and impls in `code` that would let an `OutputFrame` be copied,
/// defaulted or converted into.
fn forbidden_output_frame_traits(code: &str) -> Vec<String> {
    let lines = joined_headers(code);
    let copying = |line: &str| {
        ["Clone", "Copy", "Default"]
            .iter()
            .any(|t| line.contains(t))
    };
    let mut found = Vec::new();
    if let Some(declared) = lines
        .iter()
        .position(|l| l.contains("pub struct OutputFrame"))
    {
        let attributes = lines[..declared]
            .iter()
            .rev()
            .take_while(|l| l.starts_with("#["));
        found.extend(
            attributes
                .filter(|l| l.contains("derive(") && copying(l))
                .cloned(),
        );
    } else {
        found.push("no `pub struct OutputFrame`".to_owned());
    }
    let forbidden_impl = |l: &&String| {
        l.starts_with("impl")
            && l.contains("for OutputFrame")
            && (l.contains("From<") || copying(l))
    };
    found.extend(lines.iter().filter(forbidden_impl).cloned());
    found
}

/// Ways `output/sealed.rs` could grow a second door into `OutputFrame`: a
/// function other than `neutral` and `from_filled` that returns one, a
/// `&mut self` method, a macro, a type alias, `unsafe`, or a derive or impl
/// that copies, defaults or converts.
fn sealed_module_violations(code: &str) -> Vec<String> {
    let mut found = forbidden_output_frame_traits(code);
    let constructors: Vec<String> = functions(code)
        .into_iter()
        .filter(|f| f.returns.contains("OutputFrame") || f.returns.contains("Self"))
        .map(|f| f.name)
        .filter(|name| name != "neutral")
        .collect();
    if constructors != ["from_filled"] {
        found.push(format!(
            "constructors other than from_filled: {constructors:?}"
        ));
    }
    for needle in ["&mut self", "macro_rules!", "unsafe"] {
        if code.contains(needle) {
            found.push(needle.to_owned());
        }
    }
    if code
        .match_indices("type ")
        .any(|(at, _)| starts_word(code, at))
    {
        found.push("type alias".to_owned());
    }
    found
}

/// Where `code` (frame.rs) builds a `NeutralFilled`, named by the function
/// holding each construction.
fn neutral_filled_constructions(code: &str) -> Vec<String> {
    let functions = functions(code);
    code.match_indices("NeutralFilled(")
        .filter(|(at, _)| starts_word(code, *at))
        .map(|(at, _)| {
            functions
                .iter()
                .filter(|f| f.body.contains(&at))
                .max_by_key(|f| f.body.start)
                .map_or("no function".to_owned(), |f| f.name.clone())
        })
        .collect()
}

#[test]
fn the_sealed_output_module_has_one_constructor() -> Result<(), Box<dyn std::error::Error>> {
    // The scanner must see each way in, split headers included.
    let sample = "pub struct OutputFrame<'a> {}\n\
                  pub(super) fn from_filled<'a>(f: NeutralFilled<'a>) -> OutputFrame<'a> {}\n\
                  impl<'a> OutputFrame<'a> {\n    pub fn wrap(out: FrameMut<'a>) -> Self {\n        \
                  OutputFrame::<'a> { frame: out }\n    }\n    fn poke(&mut self) {}\n}\n\
                  type Out<'a> = OutputFrame<'a>;\nmacro_rules! make { ($t:ty) => {} }\n\
                  fn forge() -> Option<OutputFrame<'static>> { unsafe { None } }\n\
                  impl<'a> From<FrameMut<'a>>\n    for OutputFrame<'a>\n{\n}\n";
    let found = sealed_module_violations(sample);
    assert_eq!(found.len(), 6, "{found:?}");
    let derive = "#[derive(\n    Clone,\n)]\npub struct OutputFrame<'a> {}\nfn from_filled() -> OutputFrame {}\n";
    assert_eq!(sealed_module_violations(derive).len(), 1);

    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let sealed = without_comment_lines(&std::fs::read_to_string(src.join("output/sealed.rs"))?);
    let found = sealed_module_violations(&sealed);
    assert!(found.is_empty(), "output/sealed.rs: {found:?}");
    Ok(())
}

#[test]
fn only_into_neutral_constructs_a_neutral_filled_view() -> Result<(), Box<dyn std::error::Error>> {
    let sample = "fn into_neutral() { NeutralFilled(x) }\nfn other() { NeutralFilled(y) }\n";
    assert_eq!(
        neutral_filled_constructions(sample),
        ["into_neutral", "other"]
    );

    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let frame = without_comment_lines(&std::fs::read_to_string(src.join("frame.rs"))?);
    assert_eq!(neutral_filled_constructions(&frame), ["into_neutral"]);
    Ok(())
}

/// Lines of `manifest` that enable garim-core's `test-support` outside a
/// dev-dependency section: in `[features]` or a normal, build or target
/// dependency table. garim-core's own definition, `test-support = []`, is
/// not an enablement.
fn test_support_enablements(manifest: &str) -> Vec<String> {
    let mut checked = false;
    let mut found = Vec::new();
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            let header = trimmed.trim_matches(|c| c == '[' || c == ']');
            let dependencies =
                header.contains("dependencies") && !header.contains("dev-dependencies");
            checked = dependencies || header == "features";
        } else if checked
            && !trimmed.starts_with('#')
            && trimmed.contains("test-support")
            && !trimmed.replace(' ', "").starts_with("test-support=[]")
        {
            found.push(trimmed.to_owned());
        }
    }
    found
}

#[test]
fn test_support_is_not_enabled_by_a_normal_dependency() -> Result<(), Box<dyn std::error::Error>> {
    // The scanner must see each way in, and leave dev-dependencies alone.
    let sample = "[dependencies]\ngarim-core = { workspace = true, features = [\"test-support\"] }\n\
                  [target.'cfg(unix)'.build-dependencies.garim-core]\nfeatures = [\"test-support\"]\n\
                  [features]\ntest-support = []\ntesting = [\"garim-core/test-support\"]\n\
                  [dev-dependencies]\ngarim-core = { path = \".\", features = [\"test-support\"] }\n";
    assert_eq!(test_support_enablements(sample).len(), 3);

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut manifests = vec![root.join("Cargo.toml")];
    for entry in std::fs::read_dir(root.join("crates"))? {
        let manifest = entry?.path().join("Cargo.toml");
        if manifest.exists() {
            manifests.push(manifest);
        }
    }
    assert!(
        manifests
            .iter()
            .any(|m| m.ends_with("crates/garim-core/Cargo.toml"))
    );
    for manifest in manifests {
        let found = test_support_enablements(&std::fs::read_to_string(&manifest)?);
        assert!(
            found.is_empty(),
            "{} enables test-support: {found:?}",
            manifest.display()
        );
    }
    Ok(())
}
