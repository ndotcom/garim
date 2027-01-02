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

/// Derives and impls in `code` that would let a `ty` be copied, defaulted or
/// converted into.
fn forbidden_traits(code: &str, ty: &str) -> Vec<String> {
    let lines = joined_headers(code);
    let copying = |line: &str| {
        ["Clone", "Copy", "Default"]
            .iter()
            .any(|t| line.contains(t))
    };
    let mut found = Vec::new();
    if let Some(declared) = lines
        .iter()
        .position(|l| l.contains(&format!("struct {ty}")))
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
        found.push(format!("no `struct {ty}`"));
    }
    let forbidden_impl = |l: &&String| {
        l.starts_with("impl")
            && l.contains(&format!("for {ty}"))
            && (l.contains("From<") || copying(l))
    };
    found.extend(lines.iter().filter(forbidden_impl).cloned());
    found
}

/// Ways a file holding a sealed `ty` could grow a second door into it: a
/// derive or impl that copies, defaults or converts, a macro, a type alias or
/// `unsafe`.
fn sealed_file_violations(code: &str, ty: &str) -> Vec<String> {
    let mut found = forbidden_traits(code, ty);
    for needle in ["macro_rules!", "unsafe"] {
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

/// Names of the functions in `code` that return a `ty` (or `Self`), less
/// those in `exempt`.
fn makers(code: &str, ty: &str, exempt: &[&str]) -> Vec<String> {
    functions(code)
        .into_iter()
        .filter(|f| f.returns.contains(ty) || f.returns.contains("Self"))
        .map(|f| f.name)
        .filter(|name| !exempt.contains(&name.as_str()))
        .collect()
}

/// The name of the innermost function in `functions` holding byte `at`.
fn holder(functions: &[Function], at: usize) -> String {
    functions
        .iter()
        .filter(|f| f.body.contains(&at))
        .max_by_key(|f| f.body.start)
        .map_or("no function".to_owned(), |f| f.name.clone())
}

/// Ways `output/sealed.rs` could grow a second door into `OutputFrame` or
/// `Published`: the shared ones, a function other than `neutral` and
/// `from_filled` that returns an `OutputFrame`, one other than `publish`
/// that returns a `Published`, a derive or impl that copies or defaults a
/// `Published`, or a `&mut self` method.
fn sealed_module_violations(code: &str) -> Vec<String> {
    let mut found = sealed_file_violations(code, "OutputFrame");
    found.extend(forbidden_traits(code, "Published"));
    let constructors = makers(code, "OutputFrame", &["neutral"]);
    if constructors != ["from_filled"] {
        found.push(format!(
            "constructors other than from_filled: {constructors:?}"
        ));
    }
    let proofs = makers(code, "Published", &[]);
    if proofs != ["publish"] {
        found.push(format!(
            "makers of Published other than publish: {proofs:?}"
        ));
    }
    if code.contains("&mut self") {
        found.push("&mut self".to_owned());
    }
    found
}

/// Ways `frame/neutral.rs` could let a `NeutralFilled` be made without the
/// fill: the shared ones, a maker other than `fill`, or the constructor used
/// outside `fill`, as `NeutralFilled(..)`, `Self(..)` or a value such as
/// `.map(NeutralFilled)`. The type name followed by `<` is a type, not a use
/// of the constructor.
fn neutral_module_violations(code: &str) -> Vec<String> {
    let mut found = sealed_file_violations(code, "NeutralFilled");
    let made_by = makers(code, "NeutralFilled", &[]);
    if made_by != ["fill"] {
        found.push(format!("makers other than fill: {made_by:?}"));
    }
    let functions = functions(code);
    let by_name = code
        .match_indices("NeutralFilled")
        .filter(|(at, name)| !code[at + name.len()..].starts_with('<'));
    let by_self = code.match_indices("Self(");
    for (at, _) in by_name.chain(by_self) {
        let name = holder(&functions, at);
        if starts_word(code, at) && name != "fill" {
            found.push(format!("constructor used in {name}"));
        }
    }
    found
}

/// Functions in `code` that hand out writable access to a filled buffer: a
/// return type naming `FrameMut` or holding `&mut`. In `frame/neutral.rs`
/// there must be none; `cover_with` passes its view only to its closure.
fn writable_view_handouts(code: &str) -> Vec<String> {
    functions(code)
        .into_iter()
        .filter(|f| f.returns.contains("FrameMut") || f.returns.contains("&mut"))
        .map(|f| f.name)
        .collect()
}

fn source(path: &str) -> std::io::Result<String> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    Ok(without_comment_lines(&std::fs::read_to_string(
        src.join(path),
    )?))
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
                  impl<'a> From<FrameMut<'a>>\n    for OutputFrame<'a>\n{\n}\n\
                  pub struct Published<'a> {}\nfn publish(self) -> Result<Published<'a>, WrongSlot> {}\n";
    let found = sealed_module_violations(sample);
    // `wrap` returns `Self`, which the scanner cannot tie to one impl, so it
    // counts as a maker of both types.
    assert_eq!(found.len(), 7, "{found:?}");
    let derive = "#[derive(\n    Clone,\n)]\npub struct OutputFrame<'a> {}\nfn from_filled() -> OutputFrame {}\n\
                  pub struct Published<'a> {}\nfn publish(self) -> Result<Published<'a>, WrongSlot> {}\n";
    assert_eq!(sealed_module_violations(derive).len(), 1);
    // And each way into `Published` other than `publish`.
    let proof = "pub struct OutputFrame<'a> {}\nfn from_filled() -> OutputFrame {}\n\
                 #[derive(Clone)]\npub struct Published<'a> {}\n\
                 fn publish(self) -> Result<Published<'a>, WrongSlot> {}\n\
                 fn forge() -> Published<'static> {}\nimpl Default for Published<'_> {}\n";
    let found = sealed_module_violations(proof);
    assert_eq!(found.len(), 3, "{found:?}");

    let found = sealed_module_violations(&source("output/sealed.rs")?);
    assert!(found.is_empty(), "output/sealed.rs: {found:?}");
    Ok(())
}

#[test]
fn the_neutral_module_has_one_maker() -> Result<(), Box<dyn std::error::Error>> {
    // The scanner must see each way in.
    let sample = "pub(crate) struct NeutralFilled<'a>(FrameMut<'a>);\n\
                  pub(super) fn fill(out: FrameMut<'_>) -> NeutralFilled<'_> { NeutralFilled(out) }\n\
                  impl<'a> NeutralFilled<'a> {\n    fn wrap(f: FrameMut<'a>) -> Self { Self(f) }\n}\n\
                  fn lift(f: FrameMut<'_>) { let _ = Some(f).map(NeutralFilled); }\n";
    let found = neutral_module_violations(sample);
    assert_eq!(
        found,
        [
            "makers other than fill: [\"fill\", \"wrap\"]",
            "constructor used in lift",
            "constructor used in wrap",
        ],
    );

    let found = neutral_module_violations(&source("frame/neutral.rs")?);
    assert!(found.is_empty(), "frame/neutral.rs: {found:?}");
    Ok(())
}

#[test]
fn the_neutral_module_hands_out_no_writable_view() -> Result<(), Box<dyn std::error::Error>> {
    let sample = "pub(crate) fn cover_with<E>(&mut self, write: impl FnOnce(FrameMut<'_>) -> Result<(), E>) \
                  -> Result<(), E> {}\nfn leak(&mut self) -> FrameMut<'_> {}\n\
                  fn bytes(&mut self) -> Option<&mut [u8]> {}\n";
    assert_eq!(writable_view_handouts(sample), ["leak", "bytes"]);

    let neutral = source("frame/neutral.rs")?;
    assert!(
        neutral.contains("fn cover_with<"),
        "cover_with is not in frame/neutral.rs"
    );
    assert_eq!(writable_view_handouts(&neutral), Vec::<String>::new());
    Ok(())
}

/// Test- or development-only features, by the crate that defines them. CI's
/// tree check in `.github/workflows/ci.yml` loops over the same list.
const TEST_ONLY_FEATURES: [(&str, &str); 7] = [
    ("garim-core", "test-support"),
    ("garim-vcam", "fake"),
    ("garim-capture", "fake"),
    ("garim-capture", "dev-hide-modes"),
    ("garim-capture", "helper"),
    ("garim-vision", "test-hooks"),
    ("garim-render", "test-hooks"),
];

/// Whether `line` names `feature` as a TOML string, alone (`"fake"`) or
/// forwarded (`"garim-vcam/fake"`, `"garim-vcam?/fake"`). A crate's own
/// definition, `fake = []`, names it as a key, so it is not an enablement.
fn names_feature(line: &str, feature: &str) -> bool {
    ['"', '\''].iter().any(|quote| {
        line.contains(&format!("{quote}{feature}{quote}"))
            || line.contains(&format!("/{feature}{quote}"))
    })
}

/// Lines of `manifest` that enable one of [`TEST_ONLY_FEATURES`] outside a
/// dev-dependency section: in `[features]` or a normal, build or target
/// dependency table.
fn test_only_feature_enablements(manifest: &str) -> Vec<String> {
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
            && TEST_ONLY_FEATURES
                .iter()
                .any(|(_, feature)| names_feature(trimmed, feature))
        {
            found.push(trimmed.to_owned());
        }
    }
    found
}

#[test]
fn test_only_features_are_not_enabled_by_a_normal_dependency()
-> Result<(), Box<dyn std::error::Error>> {
    // The scanner must see each way in, and leave dev-dependencies alone.
    let sample = "[dependencies]\ngarim-core = { workspace = true, features = [\"test-support\"] }\n\
                  [target.'cfg(unix)'.build-dependencies.garim-core]\nfeatures = [\"test-support\"]\n\
                  [features]\ntest-support = []\ntesting = [\"garim-core/test-support\"]\n\
                  [dev-dependencies]\ngarim-core = { path = \".\", features = [\"test-support\"] }\n";
    assert_eq!(test_only_feature_enablements(sample).len(), 3);
    // Every listed test-only feature, each way in; definitions and
    // dev-dependencies stay allowed.
    let sample = "[dependencies]\ngarim-vcam = { workspace = true, features = [\"fake\"] }\n\
                  garim-vision = { workspace = true, features = ['test-hooks'] }\n\
                  [build-dependencies.garim-capture]\nfeatures = [\"fake\"]\n\
                  [features]\nfake = []\ntest-hooks = []\ndefault = [\"fake\"]\n\
                  testing = [\"garim-vcam/fake\", \"garim-capture?/fake\"]\n\
                  [dev-dependencies]\ngarim-vcam = { path = \".\", features = [\"fake\"] }\n\
                  garim-vision = { workspace = true, features = [\"test-hooks\"] }\n";
    assert_eq!(
        test_only_feature_enablements(sample),
        [
            "garim-vcam = { workspace = true, features = [\"fake\"] }",
            "garim-vision = { workspace = true, features = ['test-hooks'] }",
            "features = [\"fake\"]",
            "default = [\"fake\"]",
            "testing = [\"garim-vcam/fake\", \"garim-capture?/fake\"]",
        ]
    );
    // The development-only feature counts as a test-only one.
    let sample = "[dependencies]\ngarim-capture = { path = \"../garim-capture\", features = [\"dev-hide-modes\"] }\n\
                  [build-dependencies]\ngarim-capture = { path = \"../garim-capture\", features = [\"dev-hide-modes\"] }\n\
                  [features]\ndev-hide-modes = []\n\
                  [dev-dependencies]\ngarim-capture = { path = \"../garim-capture\", features = [\"dev-hide-modes\"] }\n";
    assert_eq!(
        test_only_feature_enablements(sample),
        [
            "garim-capture = { path = \"../garim-capture\", features = [\"dev-hide-modes\"] }",
            "garim-capture = { path = \"../garim-capture\", features = [\"dev-hide-modes\"] }",
        ]
    );
    // A name that merely contains a listed feature is not one.
    assert!(test_only_feature_enablements("[dependencies]\nfakeit = \"1\"\n").is_empty());

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // The root, `crates/*` and ADR-0014's `fuzz/` (its own workspace): a
    // manifest added anywhere else must be added here.
    let mut manifests = vec![root.join("Cargo.toml"), root.join("fuzz/Cargo.toml")];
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
    assert!(manifests.iter().all(|m| m.exists()));
    for manifest in manifests {
        let found = test_only_feature_enablements(&std::fs::read_to_string(&manifest)?);
        assert!(
            found.is_empty(),
            "{} enables a test-only feature: {found:?}",
            manifest.display()
        );
    }
    Ok(())
}

/// The crates whose product sources the pose rule is checked over.
const POSE_RULE_CRATES: [&str; 6] = [
    "garim-core",
    "garim-vision",
    "garim-render",
    "garim-app",
    "garim-vcam",
    "garim-capture",
];

/// The files, relative to `crates/`, that may read a pose's translation:
/// the pose itself, placing the mask's vertices and cords, and the gate's
/// turn of its own pose (ADR-0025; the D5 hand-off design, section 3).
const TRANSLATION_READERS: [&str; 4] = [
    "garim-core/src/pose.rs",
    "garim-render/src/mask_geometry.rs",
    "garim-render/src/mask_draw.rs",
    "garim-vision/src/gate.rs",
];

/// The comparison and ordering tokens a line naming a plan's mask pose may
/// not hold. The ordering operators carry their spaces, as rustfmt writes
/// them, so `-> Option<FacePose>`, generics and `=>` do not match.
const COMPARING: [&str; 18] = [
    "==",
    "!=",
    ".eq(",
    ".ne(",
    ".cmp(",
    "partial_cmp",
    "total_cmp",
    ".max(",
    ".min(",
    "sort",
    " < ",
    " > ",
    " <= ",
    " >= ",
    ".lt(",
    ".gt(",
    ".le(",
    ".ge(",
];

/// Whether a source file, by its path relative to `crates/`, is treated as
/// test code: a `tests` module file or directory, or a `test_*` module
/// (`test_support`, `test_log`).
// By file name, not by the `#[cfg(test)] mod x;` that declares it; the name
// rule is proven by `every_file_skipped_as_test_code_is_declared_test_only`,
// which fails for a file so named whose declaration is not test-only. A
// test-only module named otherwise is checked as product code (it can only
// add findings). `garim-core/src/test_support.rs` is also built with the
// `test-support` feature, which no normal dependency enables (checked
// above).
fn is_test_module_file(path: &str) -> bool {
    path.split('/')
        .map(|part| part.strip_suffix(".rs").unwrap_or(part))
        .any(|part| part == "tests" || part.starts_with("test_"))
}

/// `text`'s lines that are product code: comments removed (a comment after
/// code on a line is not part of the line; a block comment joins the code on
/// its two sides), every item marked exactly `#[cfg(test)]` that the scan can
/// measure removed (a module, function, impl, trait, struct, enum, to
/// its block or `;`; a use, const, static or type to its `;`), and anything
/// else so marked KEPT with only the attribute dropped. Text inside string
/// and character literals is kept as it stands. Lines are trimmed; empty
/// lines are dropped; CRLF reads as LF.
fn product_lines(text: &str) -> Vec<String> {
    let kept = scan::without_test_items(&scan::lex(text));
    kept.iter()
        .map(|&(c, _)| c)
        .collect::<String>()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

// The scan lives in `scan/mod.rs`, a file of its own so that another crate's
// tests can include it too.
mod scan;
/// The app scanner's own planted source (`crates/garim-app/src/main.rs`,
/// `SYNTHETIC`): a marked test module in the middle, with braces in its
/// literals and comments.
const SCAN_SYNTHETIC: &str = concat!(
    "fn a() { tracing::info!(n = 1, \"a\"); }\n",
    "#[cfg(test)]\n",
    "#[path = \"x.rs\"]\n",
    "mod tests {\n",
    "    const S: &str = \"}\"; const R: &str = r#\"}\"#; const C: char = '}';\n",
    "    // } a comment\n",
    "    fn t() { tracing::info!(%hidden); }\n",
    "}\n",
    "fn b() { warn!(%seen, \"see https://example.org/)\"); }\n",
);

#[test]
fn a_test_module_in_the_middle_hides_only_itself() {
    let lines = product_lines(SCAN_SYNTHETIC);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[1].starts_with("fn b() { warn!(%seen,"), "{lines:?}");
    assert!(
        !lines.iter().any(|line| line.contains("hidden")),
        "{lines:?}"
    );
}

#[test]
fn a_brace_inside_a_literal_does_not_end_a_block() {
    let lines = product_lines(SCAN_SYNTHETIC);
    // The `)` inside the message's address does not end anything either.
    assert_eq!(
        lines[1], "fn b() { warn!(%seen, \"see https://example.org/)\"); }",
        "{lines:?}"
    );
}

#[test]
fn a_crlf_source_reads_as_its_lf_form() {
    let crlf = SCAN_SYNTHETIC.replace('\n', "\r\n");
    assert_eq!(product_lines(&crlf), product_lines(SCAN_SYNTHETIC));
    assert_eq!(product_lines(SCAN_SYNTHETIC).len(), 2);
}

#[test]
fn a_marked_module_declaration_is_removed_to_its_semicolon() {
    let source = "#[cfg(test)]\nmod x;\nfn a() { tracing::info!(after); }";
    assert_eq!(product_lines(source), ["fn a() { tracing::info!(after); }"]);
}

#[test]
fn a_marked_const_fn_and_impl_are_removed_whole() {
    let source = concat!(
        "#[cfg(test)]\npub(crate) const fn f() -> u8 { tracing::info!(one); 1 }\n",
        "#[cfg(test)]\nimpl X { fn g() { tracing::info!(two); } }\n",
        "fn b() { tracing::info!(kept); }",
    );
    assert_eq!(product_lines(source), ["fn b() { tracing::info!(kept); }"]);
}

/// Where the app's scanner panics on an item it cannot measure, this one
/// keeps it with only the attribute dropped. A `struct`, the app's example,
/// is measured here; a `union` is not.
#[test]
fn an_unknown_marked_item_is_kept() {
    let source = "#[cfg(test)]\nunion S;\nfn a() { tracing::info!(n); }";
    assert_eq!(
        product_lines(source),
        ["union S;", "fn a() { tracing::info!(n); }"]
    );
}

/// A prefixed raw string read as a plain one would end at its inner quote
/// and open a string that runs to the end, hiding the marker after it.
#[test]
fn c_and_byte_raw_strings_are_literals() {
    for prefix in ["cr", "br", "r"] {
        let source = format!(
            "fn f() {{ let _ = {prefix}#\"a\"b\"#; }}\n#[cfg(test)]\nfn t() {{ SECRET_TEST_LINE }}\nfn g() {{}}\n"
        );
        let first = format!("fn f() {{ let _ = {prefix}#\"a\"b\"#; }}");
        assert_eq!(
            product_lines(&source),
            [first.as_str(), "fn g() {}"],
            "{prefix}"
        );
    }
}

/// Each of these, read wrongly, would hide the marker after it.
#[test]
fn literals_lifetimes_and_nested_comments_leave_the_marker_found() {
    let source = concat!(
        "fn f<'a>(s: &'a str) -> char {\n",
        "    let _ = r#\"a\"b(\"#; let _ = cr#\"a\"(\"#; let _ = c\"(\";\n",
        "    /* outer /* inner ( */ still ( */\n",
        "    '\"'\n",
        "}\n",
        "#[cfg(test)]\nfn t() { SECRET_TEST_LINE }\n",
        "fn g() { tracing::info!(n = 1); }\n",
    );
    let lines = product_lines(source);
    assert!(
        !lines.iter().any(|line| line.contains(PLANTED_TEST)),
        "{lines:?}"
    );
    assert_eq!(
        lines.last().map(String::as_str),
        Some("fn g() { tracing::info!(n = 1); }")
    );
}

/// The product line the scan's self-tests plant after a marked thing, by a
/// word of it; it must always be read.
const PLANTED_PRODUCT: &str = "Covering::Off";
/// The test-only line the scan's self-tests plant inside a marked thing.
const PLANTED_TEST: &str = "SECRET_TEST_LINE";

/// For `text` read as LF and as CRLF: a message for each form whose product
/// lines miss a needle of `read` or hold a needle of `absent`.
fn scan_case_failures(text: &str, read: &[&str], absent: &[&str]) -> Vec<String> {
    let mut failures = Vec::new();
    for form in [text.to_owned(), text.replace('\n', "\r\n")] {
        let lines = product_lines(&form);
        let has = |needle: &&str| lines.iter().any(|line| line.contains(needle));
        if !read.iter().all(has) || absent.iter().any(has) {
            failures.push(format!("{form:?} gave {lines:?}"));
        }
    }
    failures
}

#[test]
fn a_marked_struct_field_hides_nothing_after_it() {
    let text =
        "struct S {\n    #[cfg(test)]\n    SECRET_TEST_LINE: u8,\n}\nfn p() { Covering::Off }\n";
    let expected = [
        "struct S {",
        "SECRET_TEST_LINE: u8,",
        "}",
        "fn p() { Covering::Off }",
    ];
    assert_eq!(product_lines(text), expected);
    assert_eq!(product_lines(&text.replace('\n', "\r\n")), expected);
}

/// Marked things that are not items the scan measures: each keeps its own
/// lines (only the attribute goes) and hides nothing after it.
const MARKED_NON_ITEMS: [&str; 16] = [
    "fn f() -> S {\n    S {\n        #[cfg(test)]\n        a: SECRET_TEST_LINE,\n        b: 2,\n    }\n}\nfn p() { Covering::Off }\n",
    "fn f(v: u8) -> u8 {\n    match v {\n        #[cfg(test)]\n        0 => SECRET_TEST_LINE,\n        _ => 1,\n    }\n}\nfn p() { Covering::Off }\n",
    "fn f(v: u8) -> u8 {\n    match v {\n        #[cfg(test)]\n        0 => { SECRET_TEST_LINE }\n        _ => 1,\n    }\n}\nfn p() { Covering::Off }\n",
    "fn f() {\n    #[cfg(test)]\n    if cond { SECRET_TEST_LINE }\n}\nfn p() { Covering::Off }\n",
    "fn f() {\n    #[cfg(test)]\n    let a = SECRET_TEST_LINE;\n}\nfn p() { Covering::Off }\n",
    "struct S {\n    #[cfg(test)]\n    union: SECRET_TEST_LINE,\n}\nfn p() { Covering::Off }\n",
    "struct S {\n    #[cfg(test)]\n    pub union: SECRET_TEST_LINE,\n}\nfn p() { Covering::Off }\n",
    "fn f() {\n    #[cfg(test)]\n    union = SECRET_TEST_LINE;\n}\nfn p() { Covering::Off }\n",
    // The scan does not step over the literal after `extern`.
    "#[cfg(test)]\nconst extern \"C\" fn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
    "fn f() {\n    #[cfg(test)]\n    const { SECRET_TEST_LINE }\n}\nfn p() { Covering::Off }\n",
    // A truncated file: the marked function never closes.
    "#[cfg(test)]\nfn f() {\n    SECRET_TEST_LINE\nfn p() { Covering::Off }\n",
    // The depth goes negative before the `use` finds its `;`.
    "mod m {\n    #[cfg(test)]\n    use SECRET_TEST_LINE\n}\nfn p() { Covering::Off }\n",
    "fn g<#[cfg(test)] const N: usize>() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\nstruct Y;\n",
    // After an index expression's `]`: not an item position.
    "fn h() {\n    let a = v[0]\n    #[cfg(test)]\n    fn f() { SECRET_TEST_LINE }\n}\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nunion U { a: SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nunion SECRET_TEST_LINE;\nfn p() { Covering::Off }\n",
];

#[test]
fn a_marked_thing_that_is_not_a_measured_item_is_kept() {
    let failures: Vec<String> = MARKED_NON_ITEMS
        .iter()
        .flat_map(|text| scan_case_failures(text, &[PLANTED_PRODUCT, PLANTED_TEST], &[]))
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Marked parameters, arms and statements whose text runs into product
/// code: the needle after each must be read. Each is checked as written and
/// with an attribute standing before the marker.
const MARKED_RUNS_INTO_PRODUCT: [(&str, &str); 10] = [
    (
        "macro_rules! m { ($b:block) => { #[cfg(test)] fn f() $b fn g() { Covering::Off } }; }\n",
        PLANTED_PRODUCT,
    ),
    (
        "trait T {\n    fn g<#[cfg(test)] const N: usize>(\n        x: TcpStream,\n    );\n}\n",
        "TcpStream",
    ),
    (
        "struct S<#[cfg(test)] const N: usize>(\n    TcpStream,\n);\n",
        "TcpStream",
    ),
    (
        "type A<#[cfg(test)] const N: usize> = TcpStream;\n",
        "TcpStream",
    ),
    (
        "fn h() {\n    fn g<#[cfg(test)] const N: usize>() {\n        let s: TcpStream = x;\n    }\n    ;\n}\n",
        "TcpStream",
    ),
    ("fn f(#[cfg(test)] x: u8, y: TcpStream) {}\n", "TcpStream"),
    (
        "fn h() {\n    let c = |#[cfg(test)] x: u8, y: TcpStream| y;\n}\n",
        "TcpStream",
    ),
    (
        "fn f(union: u8) -> u8 {\n    match union {\n        #[cfg(test)] union if union > 0 => 1,\n        _ => { Covering::Off }\n    }\n}\n",
        PLANTED_PRODUCT,
    ),
    (
        "fn f(union: u8) -> u8 {\n    match union {\n        #[cfg(test)] union if <S as T>::OK => 1,\n        _ => { Covering::Off }\n    }\n}\n",
        PLANTED_PRODUCT,
    ),
    (
        "fn f() {\n    #[cfg(test)] union as <u8 as Id>::T;\n    Covering::Off;\n}\n",
        PLANTED_PRODUCT,
    ),
];

#[test]
fn a_marked_parameter_arm_or_statement_hides_no_product_text() {
    let mut failures = Vec::new();
    for (text, needle) in MARKED_RUNS_INTO_PRODUCT {
        let after_attribute = text.replace("#[cfg(test)]", "#[allow(unused)] #[cfg(test)]");
        failures.extend(scan_case_failures(text, &[needle], &[]));
        failures.extend(scan_case_failures(&after_attribute, &[needle], &[]));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Marked items the scan measures, each followed by a product line: the
/// item is gone, the product line is read.
const MARKED_ITEMS: [&str; 18] = [
    "#![allow(x)]\n#[cfg(test)]\nfn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
    "#[doc = \"]\"] #[cfg(test)] fn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
    "#[cfg(test)]#[cfg(test)]mod t { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nmod tests {\n    const A: char = '{';\n    const B: &str = \"}\";\n    const C: &str = \"{{\";\n    const D: &str = r#\"}\"#;\n    /* } */\n    // }\n    fn SECRET_TEST_LINE() {}\n}\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nstruct T {\n    a: SECRET_TEST_LINE,\n}\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nstruct SECRET_TEST_LINE;\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nstruct SECRET_TEST_LINE(u8);\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nenum E {\n    SECRET_TEST_LINE,\n}\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nmod SECRET_TEST_LINE;\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\n#[path = \"x.rs\"]\npub(crate) mod SECRET_TEST_LINE;\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nconst unsafe fn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nconst X: S = S { a: SECRET_TEST_LINE };\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nuse a::{b, SECRET_TEST_LINE};\nfn p() { Covering::Off }\n",
    "use a::b;\n#[cfg(test)]\nfn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
    "fn a() {}\n#[cfg(test)]\nfn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
    "mod m {\n    #[cfg(test)]\n    fn f() { SECRET_TEST_LINE }\n}\nfn p() { Covering::Off }\n",
    "fn a() {}\n#[inline]\n#[cfg(test)]\nfn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
    "#[cfg(test)]\nfn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
];

#[test]
fn a_marked_item_is_removed_to_its_end() {
    let mut failures = Vec::new();
    for text in MARKED_ITEMS {
        failures.extend(scan_case_failures(
            text,
            &[PLANTED_PRODUCT],
            &[PLANTED_TEST, "'{'"],
        ));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_marker_with_nothing_measurable_after_it_is_dropped_without_a_panic() {
    assert_eq!(product_lines("#[cfg(test)]"), Vec::<String>::new());
    assert_eq!(product_lines("#[cfg(test)] pub("), ["pub("]);
}

#[test]
fn only_the_exact_marker_outside_literals_and_comments_marks() {
    let mut failures = Vec::new();
    for text in [
        "#[cfg(any(test, feature = \"fake\"))]\nfn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
        "const M: &str = \"#[cfg(test)]\";\nfn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
        "// #[cfg(test)]\nfn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
        "/* #[cfg(test)] */ fn f() { SECRET_TEST_LINE }\nfn p() { Covering::Off }\n",
    ] {
        failures.extend(scan_case_failures(
            text,
            &[PLANTED_PRODUCT, PLANTED_TEST],
            &[],
        ));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn comments_are_not_part_of_product_lines() {
    for (text, expected) in [
        ("let a = 1; // Covering::Off\n", vec!["let a = 1;"]),
        ("x /* a\nb */ y\n", vec!["x   y"]),
        ("// a comment line alone\n", vec![]),
    ] {
        assert_eq!(product_lines(text), expected, "{text:?}");
        let crlf = text.replace('\n', "\r\n");
        assert_eq!(product_lines(&crlf), expected, "{crlf:?}");
    }
}

/// Each place in the product files of `garim-app/src` among `sources` where
/// a `#[cfg(test)]`, or another `#[cfg(…)]` naming `test`, marks something
/// the scan keeps as product code, as `path: line`.
fn app_kept_marks(sources: &[(String, String)]) -> Vec<String> {
    sources
        .iter()
        .filter(|(path, _)| path.starts_with("garim-app/src/") && !is_test_module_file(path))
        .flat_map(|(path, text)| {
            let (_, kept) = scan::without_test_items_noting(&scan::lex(text));
            kept.into_iter().map(move |line| format!("{path}: {line}"))
        })
        .collect()
}

/// `files` as the rules' `(path, text)` pairs.
fn planted_sources(files: &[(&str, &str)]) -> Vec<(String, String)> {
    files
        .iter()
        .map(|&(path, text)| (path.to_owned(), text.to_owned()))
        .collect()
}

#[test]
fn a_marked_field_in_the_app_is_noted_and_a_marked_item_is_not() {
    let field = "struct S {\n    #[cfg(test)]\n    x: u8,\n}\n";
    let sources = planted_sources(&[
        ("garim-app/src/a.rs", field),
        ("garim-app/src/b.rs", "#[cfg(test)]\nfn f() {}\n"),
        ("garim-app/src/tests.rs", field),
        ("garim-core/src/c.rs", field),
    ]);
    assert_eq!(app_kept_marks(&sources), ["garim-app/src/a.rs: x: u8,"]);
}

#[test]
fn a_test_cfg_of_another_spelling_on_a_kept_thing_is_noted() {
    let sources = planted_sources(&[
        (
            "garim-app/src/a.rs",
            "struct S {\n    #[cfg(all(test, x))]\n    x: u8,\n}\n",
        ),
        (
            "garim-app/src/b.rs",
            "fn f(v: u8) -> u8 {\n    match v {\n        #[cfg(any(test, feature = \"fake\"))]\n        0 => 1,\n        _ => 2,\n    }\n}\n",
        ),
        (
            "garim-app/src/c.rs",
            "#[cfg(any(test, feature = \"fake\"))]\nfn f() {}\nstruct T {\n    #[cfg(windows)]\n    y: u8,\n}\n",
        ),
    ]);
    assert_eq!(
        app_kept_marks(&sources),
        ["garim-app/src/a.rs: x: u8,", "garim-app/src/b.rs: 0 => 1,"]
    );
}

#[test]
fn a_feature_named_like_test_is_not_a_test_cfg() {
    let sources = planted_sources(&[
        (
            "garim-app/src/a.rs",
            "struct S {\n    #[cfg(feature = \"test-hooks\")]\n    x: u8,\n}\n",
        ),
        (
            "garim-app/src/b.rs",
            "struct S {\n    #[cfg(not(feature = \"test-hooks\"))]\n    x: u8,\n}\n",
        ),
        (
            "garim-app/src/c.rs",
            "struct S {\n    #[cfg(any(test, feature = \"test-hooks\"))]\n    x: u8,\n}\n",
        ),
        (
            "garim-app/src/d.rs",
            "struct S {\n    #[cfg(all(test, x))]\n    y: u8,\n}\n",
        ),
    ]);
    assert_eq!(
        app_kept_marks(&sources),
        ["garim-app/src/c.rs: x: u8,", "garim-app/src/d.rs: y: u8,"]
    );
}

/// The exact-list rules read only `garim-app`: there a test-only line that
/// the scan keeps could equal an expected line and stand in for a product
/// line that was removed. So the app marks only items the scan measures,
/// with `#[cfg(test)]` or any other `#[cfg(…)]` naming `test` (`all(test,
/// …)`, `any(test, …)`, `not(test)`); a field, arm, statement or other
/// shape so marked fails here and is taught to the scan before it lands.
#[test]
fn the_app_marks_no_field_arm_or_statement_as_test_only() -> Result<(), Box<dyn std::error::Error>>
{
    let sources = crate_sources("garim-app/src")?;
    assert!(
        sources
            .iter()
            .any(|(path, _)| path == "garim-app/src/main.rs"),
        "the walk did not find garim-app/src/main.rs"
    );
    let found = app_kept_marks(&sources);
    assert!(found.is_empty(), "{}", found.join("\n"));
    Ok(())
}

/// The attribute lines that make a module declaration test-only.
const TEST_ONLY_CFGS: [&str; 2] = [
    "#[cfg(test)]",
    "#[cfg(any(test, feature = \"test-support\"))]",
];

/// One line of a source, comments gone and trimmed, and whether it starts
/// at brace depth 0 outside a literal (a module's own level, not a nested
/// inline module's, nor the inside of a string).
struct LexedLine {
    text: String,
    top: bool,
}

/// `text`'s lines as [`LexedLine`]s; blank lines kept, so an index is a
/// line number. A line's start is its first character that is not
/// whitespace.
fn lexed_lines(text: &str) -> Vec<LexedLine> {
    let mut lines = Vec::new();
    let (mut depth, mut line, mut top) = (0isize, String::new(), None);
    for (c, literal) in scan::lex(text) {
        if c == '\n' {
            lines.push(LexedLine {
                text: line.trim().to_owned(),
                top: top.take().unwrap_or(depth == 0),
            });
            line.clear();
            continue;
        }
        if top.is_none() && !c.is_whitespace() {
            top = Some(depth == 0 && !literal);
        }
        match (c, literal) {
            ('{', false) => depth += 1,
            ('}', false) => depth -= 1,
            _ => {}
        }
        line.push(c);
    }
    lines.push(LexedLine {
        text: line.trim().to_owned(),
        top: top.unwrap_or(depth == 0),
    });
    lines
}

/// The module that `line` declares (`mod name;` or `mod name {`, with an
/// optional visibility), if it declares one.
fn declared_module(line: &str) -> Option<&str> {
    let rest = match line.strip_prefix("pub") {
        Some(after) if after.starts_with('(') => after.split_once(')')?.1,
        Some(after) if after.starts_with(char::is_whitespace) => after,
        Some(_) => return None,
        None => line,
    };
    let rest = rest.trim_start().strip_prefix("mod ")?.trim_start();
    let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_'))?;
    let (name, after) = rest.split_at(end);
    let after = after.trim_start();
    (after == ";" || after.starts_with('{')).then_some(name)
}

/// Whether an attribute line directly above line `at` of `lines` is a
/// whole line of [`TEST_ONLY_CFGS`]. Blank lines (a removed comment leaves
/// one) are stepped over; the run ends at the first other line that does
/// not start with `#[` at the module's own level.
fn marked_test_only(lines: &[LexedLine], at: usize) -> bool {
    lines[..at]
        .iter()
        .rev()
        .filter(|line| !line.text.is_empty())
        .take_while(|line| line.top && line.text.starts_with("#["))
        .any(|line| TEST_ONLY_CFGS.contains(&line.text.as_str()))
}

/// For each declaration of the module `name` at `text`'s own level (brace
/// depth 0, outside literals), whether it is marked test-only.
fn top_level_declarations(text: &str, name: &str) -> Vec<bool> {
    let lines = lexed_lines(text);
    (0..lines.len())
        .filter(|&i| lines[i].top && declared_module(&lines[i].text) == Some(name))
        .map(|i| marked_test_only(&lines, i))
        .collect()
}

/// `target`, the value of a `#[path]` attribute in the file `file`, as a
/// path relative to `crates/`: relative to the directory holding `file`.
fn path_attribute_target(file: &str, target: &str) -> String {
    let mut parts: Vec<&str> = file.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// For a `#[path]` attribute in `path`'s crate naming `path`: whether the
/// `mod` line it stands over is marked test-only. `None` when none names it.
fn declared_through_path(sources: &[(String, String)], path: &str) -> Option<bool> {
    let krate = path.split('/').next()?;
    sources
        .iter()
        .filter(|(file, _)| file.split('/').next() == Some(krate))
        .find_map(|(file, text)| {
            let lines = lexed_lines(text);
            let at = lines.iter().position(|line| {
                line.top
                    && line
                        .text
                        .strip_prefix("#[path = \"")
                        .and_then(|rest| rest.strip_suffix("\"]"))
                        .is_some_and(|target| path_attribute_target(file, target) == path)
            })?;
            let mod_line = (at + 1..lines.len())
                .find(|&i| !lines[i].text.is_empty() && !lines[i].text.starts_with("#["))?;
            let declares = lines[mod_line].top && declared_module(&lines[mod_line].text).is_some();
            Some(declares && marked_test_only(&lines, mod_line))
        })
}

/// Why the file at `path` (relative to `crates/`), which the name rule
/// skips as test code, is not declared test-only in `sources`; `None` when
/// it is. The first component of its path below `src` that has a test
/// module's name is the module looked for, in its parent's module files
/// (both roots, `lib.rs` and `main.rs`, at `src`), and only when none
/// declares it, through a `#[path]` attribute. Every declaration of it at
/// a parent's own level must be marked, in every parent that has one: a
/// marked one beside an unmarked one would leave the file product code.
fn undeclared_test_module(sources: &[(String, String)], path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let stem = |part: &str| part.strip_suffix(".rs").unwrap_or(part).to_owned();
    let Some(k) = (2..parts.len()).find(|&k| is_test_module_file(&stem(parts[k]))) else {
        return Some(format!("{path}: no part of it is a test module's name"));
    };
    let (name, parent) = (stem(parts[k]), parts[..k].join("/"));
    let parents = if k == 2 {
        [format!("{parent}/lib.rs"), format!("{parent}/main.rs")]
    } else {
        [format!("{parent}.rs"), format!("{parent}/mod.rs")]
    };
    let marks: Vec<bool> = sources
        .iter()
        .filter(|(file, _)| parents.contains(file))
        .flat_map(|(_, text)| top_level_declarations(text, &name))
        .collect();
    let declared = if marks.is_empty() {
        declared_through_path(sources, path)
    } else {
        Some(marks.iter().all(|&marked| marked))
    };
    match declared {
        Some(true) => None,
        Some(false) => Some(format!(
            "{path}: its `mod` line has no `#[cfg(test)]` (or `{}`) on a line of its own \
             directly above it; write the attribute on its own line",
            TEST_ONLY_CFGS[1]
        )),
        None => Some(format!("{path}: no `mod` line declares it")),
    }
}

#[test]
fn a_test_module_file_must_be_declared_under_a_test_only_cfg() {
    let file = ("c/src/test_pattern.rs", "fn a() {}\n");
    let check = |lib: &str| {
        undeclared_test_module(
            &planted_sources(&[("c/src/lib.rs", lib), file]),
            "c/src/test_pattern.rs",
        )
    };
    assert!(check("mod test_pattern;\n").is_some());
    assert!(check("#[cfg(any(test, feature = \"fake\"))]\nmod test_pattern;\n").is_some());
    assert!(check("#[cfg(test)] mod test_pattern;\n").is_some());
    assert!(check("\n").is_some());
    assert_eq!(check("#[cfg(test)]\nmod test_pattern;\n"), None);
    assert_eq!(
        check("#[cfg(windows)]\n#[cfg(test)]\nmod test_pattern;\n"),
        None
    );
    assert_eq!(check("#[cfg(test)]\n// why\n\nmod test_pattern;\n"), None);
    let through_path = planted_sources(&[
        (
            "c/src/lib.rs",
            "#[cfg(test)]\n#[path = \"helpers/test_pattern.rs\"]\nmod pattern;\n",
        ),
        ("c/src/helpers/test_pattern.rs", "fn a() {}\n"),
    ]);
    assert_eq!(
        undeclared_test_module(&through_path, "c/src/helpers/test_pattern.rs"),
        None
    );
    let restricted = planted_sources(&[
        (
            "c/src/macos.rs",
            "#[cfg(test)]\npub(in crate::macos) mod tests;\n",
        ),
        ("c/src/macos/tests.rs", "fn a() {}\n"),
    ]);
    assert_eq!(
        undeclared_test_module(&restricted, "c/src/macos/tests.rs"),
        None
    );
}

#[test]
fn only_a_declaration_at_depth_zero_outside_literals_counts_and_each_must_be_marked() {
    let file = ("c/src/tests.rs", "fn a() {}\n");
    let check = |root: &str, text: &str| {
        undeclared_test_module(&planted_sources(&[(root, text), file]), "c/src/tests.rs")
    };
    let nested = "mod inner {\n    #[cfg(test)]\n    mod tests {}\n}\nmod tests;\n";
    assert!(check("c/src/lib.rs", nested).is_some());
    let literal = "const S: &str = r#\"\n#[cfg(test)]\nmod tests;\n\"#;\nmod tests;\n";
    assert!(check("c/src/lib.rs", literal).is_some());
    let twice = "#[cfg(test)]\nmod tests;\n#[cfg(unix)]\nmod tests;\n";
    assert!(check("c/src/lib.rs", twice).is_some());
    let roots = planted_sources(&[
        ("c/src/lib.rs", "#[cfg(test)]\nmod tests;\n"),
        ("c/src/main.rs", "mod tests;\n"),
        file,
    ]);
    assert!(undeclared_test_module(&roots, "c/src/tests.rs").is_some());
}

#[test]
fn a_directory_component_and_a_main_root_are_looked_up() {
    let hold = ("c/src/policy/tests/hold.rs", "fn a() {}\n");
    for parent in ["c/src/policy.rs", "c/src/policy/mod.rs"] {
        let sources = planted_sources(&[(parent, "#[cfg(test)]\nmod tests;\n"), hold]);
        assert_eq!(
            undeclared_test_module(&sources, "c/src/policy/tests/hold.rs"),
            None,
            "{parent}"
        );
        let sources = planted_sources(&[(parent, "mod tests;\n"), hold]);
        assert!(undeclared_test_module(&sources, "c/src/policy/tests/hold.rs").is_some());
    }
    let main = planted_sources(&[
        ("c/src/main.rs", "#[cfg(test)]\nmod test_log;\n"),
        ("c/src/test_log.rs", "fn a() {}\n"),
    ]);
    assert_eq!(undeclared_test_module(&main, "c/src/test_log.rs"), None);
}

#[test]
fn every_file_skipped_as_test_code_is_declared_test_only() -> Result<(), Box<dyn std::error::Error>>
{
    let sources = crate_sources("")?;
    let checked: Vec<&str> = sources
        .iter()
        .map(|(path, _)| path.as_str())
        .filter(|path| path.split('/').nth(1) == Some("src") && is_test_module_file(path))
        .collect();
    for expected in [
        "garim-app/src/window/test_support.rs",
        "garim-core/src/policy/tests/hold.rs",
        "garim-core/src/test_support.rs",
    ] {
        assert!(
            checked.contains(&expected),
            "the walk did not find {expected}"
        );
    }
    let problems: Vec<String> = checked
        .iter()
        .filter_map(|path| undeclared_test_module(&sources, path))
        .collect();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}

/// The lines of `text`, a product source at `path` (relative to
/// `crates/`), that break the pose rule (privacy-invariants, "No
/// recognition, no templates": a pose is never compared; ADR-0025 s.2-3):
/// (a) a line naming `mask_pose` or `mask_poses` that compares or orders;
/// (b) `translation_cm()` outside [`TRANSLATION_READERS`]; (c) a
/// `fn depth(` in `garim-render/src/mask_draw.rs`, where a depth read from
/// the pose would order masks by it.
///
/// Its limits, plainly: it reads one line at a time, by text. It cannot
/// follow a pose into a variable of another name (`let p =
/// input.mask_pose(s);` then `p == q` on the next line passes), nor a
/// comparison split over lines, nor one hidden behind a helper function.
/// It is a net for slips, not a proof; review is the proof.
fn pose_rule_violations(path: &str, text: &str) -> Vec<String> {
    let reads_translation = TRANSLATION_READERS.contains(&path);
    let mut found = Vec::new();
    for line in product_lines(text) {
        let compares = line.contains("mask_pose") && COMPARING.iter().any(|t| line.contains(t));
        let translation = !reads_translation && line.contains("translation_cm()");
        let depth = path == "garim-render/src/mask_draw.rs" && line.contains("fn depth(");
        if compares || translation || depth {
            found.push(format!("{path}: {line}"));
        }
    }
    found
}

/// The pose rule over the product sources of every crate a pose could
/// reach, with self-tests of each pattern. A net for slips, not a proof:
/// see [`pose_rule_violations`] for what it cannot see.
#[test]
fn no_product_code_compares_or_orders_by_a_pose() -> Result<(), Box<dyn std::error::Error>> {
    // Each pattern is caught on a planted line, with LF and with CRLF.
    let planted = [
        (
            "garim-render/src/frame_cover.rs",
            "if input.mask_pose(slot) == other {",
        ),
        (
            "garim-render/src/frame_cover.rs",
            "let a = mask_poses(&plan).ne(&b);",
        ),
        (
            "garim-app/src/pipeline/output.rs",
            "slots.sort_by_key(|s| input.mask_pose(*s));",
        ),
        (
            "garim-core/src/output.rs",
            "let far = a.mask_pose(First).partial_cmp(&b);",
        ),
        (
            "garim-render/src/frame_cover.rs",
            "let z = pose.translation_cm()[2];",
        ),
        (
            "garim-render/src/mask_draw.rs",
            "    pub(crate) fn depth(&self) -> f32 {",
        ),
    ];
    // Every comparing or ordering token, each on a line of its own, so a
    // token dropped from `COMPARING` fails here. The list is written out,
    // not read from `COMPARING`.
    let tokens = [
        "==",
        "!=",
        ".eq(",
        ".ne(",
        ".cmp(",
        "partial_cmp",
        "total_cmp",
        ".max(",
        ".min(",
        "sort",
        " < ",
        " > ",
        " <= ",
        " >= ",
        ".lt(",
        ".gt(",
        ".le(",
        ".ge(",
    ];
    for token in tokens {
        for name in ["input.mask_pose(s)", "mask_poses(&plan)"] {
            let line = format!("let x = {name}{token}y;");
            let found = pose_rule_violations("garim-render/src/frame_cover.rs", &line);
            assert_eq!(found.len(), 1, "{line:?}");
        }
    }
    // A signature, generics and a match arm do not count as ordering.
    let typed = "pub fn mask_pose(&self, slot: Slot) -> Option<FacePose> {
                 let p: [Option<FacePose>; 2] = mask_poses(&plan);
                 Some(_) => input.mask_pose(slot),
";
    assert!(pose_rule_violations("garim-core/src/output.rs", typed).is_empty());
    for (path, line) in planted {
        for ending in ["\n", "\r\n"] {
            let text = format!("fn a() {{{ending}{line}{ending}}}{ending}");
            assert_eq!(
                pose_rule_violations(path, &text).len(),
                1,
                "{path}: {line:?}"
            );
        }
    }
    // Allowed: the named readers, test items, comments, and a line that
    // names a pose without comparing it.
    let allowed = "fn a() {\n    let t = pose.translation_cm();\n}\n";
    assert!(pose_rule_violations("garim-vision/src/gate.rs", allowed).is_empty());
    let tests = "fn a() {}\n#[cfg(test)]\n#[expect(clippy::x, reason = \"y\")]\nmod tests {\n    \
                 fn b() {\n        assert!(input.mask_pose(First) == None);\n    }\n}\n\
                 #[cfg(test)]\nmod more;\nfn c() { let z = pose.translation_cm(); }\n";
    assert_eq!(
        pose_rule_violations("garim-render/src/x.rs", tests),
        ["garim-render/src/x.rs: fn c() { let z = pose.translation_cm(); }"]
    );
    let quiet = "// if a.mask_pose(First) == b { pose.translation_cm() }\n\
                 let pose = input.mask_pose(slot);\n";
    assert!(pose_rule_violations("garim-render/src/x.rs", quiet).is_empty());
    assert!(is_test_module_file("garim-app/src/window/test_support.rs"));
    assert!(is_test_module_file("garim-core/src/policy/tests/hold.rs"));
    assert!(!is_test_module_file("garim-render/src/frame_cover.rs"));

    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut checked = Vec::new();
    let mut found = Vec::new();
    for name in POSE_RULE_CRATES {
        let mut files = Vec::new();
        rust_files(&crates.join(name).join("src"), &[], &mut files)?;
        for file in files {
            let path = file
                .strip_prefix(&crates)?
                .to_string_lossy()
                .replace('\\', "/");
            if is_test_module_file(&path) {
                continue;
            }
            found.extend(pose_rule_violations(
                &path,
                &std::fs::read_to_string(&file)?,
            ));
            checked.push(path);
        }
    }
    // The walk must reach the files the rule is about.
    for path in [
        "garim-core/src/cover.rs",
        "garim-core/src/output.rs",
        "garim-vision/src/gate.rs",
    ] {
        assert!(
            checked.iter().any(|p| p == path),
            "the walk did not find {path}"
        );
    }
    assert!(
        found.is_empty(),
        "a pose compared, ordered or read: {found:?}"
    );
    Ok(())
}

/// The lines of a repository file, with CRLF read as LF (Windows runners
/// check out CRLF).
fn repo_lines(path: &str) -> std::io::Result<Vec<String>> {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path),
    )?;
    Ok(text
        .replace("\r\n", "\n")
        .lines()
        .map(str::to_owned)
        .collect())
}

/// The lines of the block that starts at the line equal to `header` and
/// ends before the next line that `ends` accepts; empty when no line is
/// `header`.
fn block<'a>(lines: &'a [String], header: &str, ends: impl Fn(&str) -> bool) -> &'a [String] {
    let Some(start) = lines.iter().position(|l| l.trim_end() == header) else {
        return &[];
    };
    let rest = &lines[start + 1..];
    let end = rest.iter().position(|l| ends(l)).unwrap_or(rest.len());
    &rest[..end]
}

const CRT_STATIC: &str = r#"rustflags = ["-C", "target-feature=+crt-static"]"#;

/// The Windows host links the C runtime statically (`.cargo/config.toml`),
/// and because an environment `RUSTFLAGS` replaces the configuration's
/// flags, ci.yml's Windows legs of `clippy` and `test` repeat the flag in
/// their job-level `RUSTFLAGS`, so CI tests what is shipped.
#[test]
fn windows_builds_link_the_c_runtime_statically_in_config_and_ci()
-> Result<(), Box<dyn std::error::Error>> {
    let config = repo_lines(".cargo/config.toml")?;
    for triple in ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"] {
        let table = block(&config, &format!("[target.{triple}]"), |l| {
            l.starts_with('[')
        });
        assert!(
            table.iter().any(|l| l.trim() == CRT_STATIC),
            "[target.{triple}] in .cargo/config.toml lacks `{CRT_STATIC}`"
        );
    }
    let ci = repo_lines(".github/workflows/ci.yml")?;
    // A job ends at the next line indented by exactly two spaces.
    let next_job = |l: &str| l.starts_with("  ") && !l.starts_with("   ") && !l.trim().is_empty();
    for job in ["clippy", "test"] {
        let lines = block(&ci, &format!("  {job}:"), next_job);
        // Six spaces: the job's own `env`, not a step's.
        let flags = lines.iter().find(|l| l.starts_with("      RUSTFLAGS: "));
        assert!(
            flags.is_some_and(|l| l.contains("startsWith(matrix.os, 'windows')")
                && l.contains("-D warnings -C target-feature=+crt-static")),
            "ci.yml's job {job} has no job-level RUSTFLAGS with +crt-static for Windows: {flags:?}"
        );
    }
    Ok(())
}

/// ci.yml's `windows-dshow-format` job builds cbindgen with the Rust the
/// runner image ships: rustup's in-place update of a toolchain fails now
/// and then (issue #165), so the job uses no toolchain action and runs no
/// rustup command but `rustup show`.
/// `RUSTUP_TOOLCHAIN` keeps rustup from reading `rust-toolchain.toml`,
/// whose `rust-analyzer` component the image lacks and rustup would install
/// in place, and `RUSTUP_AUTO_INSTALL: "0"` makes a missing toolchain a
/// plain failure.
#[test]
fn the_header_check_builds_cbindgen_with_the_runner_images_rust()
-> Result<(), Box<dyn std::error::Error>> {
    let ci = repo_lines(".github/workflows/ci.yml")?;
    // A job ends at the next line indented by exactly two spaces.
    let next_job = |l: &str| l.starts_with("  ") && !l.starts_with("   ") && !l.trim().is_empty();
    let job = block(&ci, "  windows-dshow-format:", next_job);
    // Six spaces: the job's own `env`, not a step's.
    for line in [
        "      RUSTUP_TOOLCHAIN: stable",
        r#"      RUSTUP_AUTO_INSTALL: "0""#,
    ] {
        assert!(
            job.iter().any(|l| l.trim_end() == line),
            "ci.yml's job windows-dshow-format lacks the job-level line `{line}`"
        );
    }
    let action = job.iter().find(|l| l.contains("rust-toolchain@"));
    assert!(
        action.is_none(),
        "ci.yml's job windows-dshow-format uses a toolchain action: {action:?}"
    );
    // Comment lines are skipped: the job's comment says what rustup would do.
    let other_rustup = job.iter().find(|l| {
        !l.trim_start().starts_with('#')
            && l.match_indices("rustup ")
                .any(|(at, m)| !l[at + m.len()..].starts_with("show"))
    });
    assert!(
        other_rustup.is_none(),
        "ci.yml's job windows-dshow-format runs a rustup command other than `rustup show`: {other_rustup:?}"
    );
    Ok(())
}

/// The DirectShow filter compiles in the "Garim is not running" picture as
/// a committed array (`platform/windows/src/not_running_picture.inc`),
/// generated from the committed PNG. ci.yml's `windows-dshow-format` job
/// runs the generator's tests and the generator itself before its
/// `git diff --exit-code`, so an array that differs from what the PNG
/// gives fails CI. The PNG's hash the generator is given is read here from
/// the row of `not-running.png` in `assets/not-running/SOURCES.md`, the one
/// place that records it, so the step cannot check a different picture.
#[test]
fn the_not_running_picture_is_regenerated_before_the_diff_check()
-> Result<(), Box<dyn std::error::Error>> {
    let sources = repo_lines("assets/not-running/SOURCES.md")?;
    let hash = sources
        .iter()
        .find_map(|l| l.trim_end().strip_prefix("| `not-running.png` | `"))
        .and_then(|rest| rest.strip_suffix("` |"))
        .ok_or("SOURCES.md has no `| `not-running.png` | `<sha-256>` |` row")?;
    let ci = repo_lines(".github/workflows/ci.yml")?;
    // A job ends at the next line indented by exactly two spaces.
    let next_job = |l: &str| l.starts_with("  ") && !l.starts_with("   ") && !l.trim().is_empty();
    let job = block(&ci, "  windows-dshow-format:", next_job);
    let step = |run: &str| job.iter().position(|l| l.trim() == format!("- run: {run}"));
    let generate = format!(
        "python3 -B platform/windows/scripts/generate_picture.py assets/not-running/not-running.png {hash} platform/windows/src/not_running_picture.inc"
    );
    let diff = step("git diff --exit-code").ok_or("windows-dshow-format has no git diff step")?;
    for run in [
        generate.as_str(),
        "python3 -B platform/windows/scripts/tests/generate_picture_test.py",
    ] {
        let at = step(run).ok_or_else(|| format!("windows-dshow-format has no step `{run}`"))?;
        assert!(
            at < diff,
            "windows-dshow-format runs `{run}` after its git diff step"
        );
    }
    Ok(())
}

/// The two lines that generate the licence page in `release.yml`: the
/// plain one, which the archives' job and the Windows setup job each hold
/// once, and the macOS disk image job's, outside the checkout.
const ALLOWED_GENERATE_LINES: [&str; 2] = [
    r#"run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html"#,
    r#"run: cargo about generate --fail about.hbs -o "$RUNNER_TEMP/THIRD_PARTY_LICENSES.html""#,
];

/// How many times each of [`ALLOWED_GENERATE_LINES`] appears in
/// `release.yml`: one per job that holds it.
const GENERATE_LINE_COUNTS: [usize; 2] = [2, 1];

/// A YAML line's code: the text before ` #`, or `None` for a comment line.
fn yaml_code(line: &str) -> Option<&str> {
    if line.trim_start().starts_with('#') {
        return None;
    }
    Some(line.split_once(" #").map_or(line, |(code, _)| code))
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// What is wrong with how `release.yml` generates the licence page; empty
/// when nothing is. Every generate line must be exactly one of
/// [`ALLOWED_GENERATE_LINES`] (which rules out `|| true`, `; true` and a
/// missing `--fail`), each of them must appear as many times as
/// [`GENERATE_LINE_COUNTS`] says, and each one's
/// step must carry no `if:` or `continue-on-error:`. The step must open with
/// a key other than `run` (the real ones open with `- name:`), so
/// `- run: cargo about generate …` is rejected. Not checked here: a
/// job-level `if:` or `continue-on-error:` on the job that holds the step
/// (the disk image job's is checked by
/// `the_release_workflow_names_what_the_macos_scripts_fetch`).
fn licence_page_step_problems(workflow: &str) -> Vec<String> {
    let text = workflow.replace("\r\n", "\n");
    let lines: Vec<&str> = text.lines().collect();
    let generate: Vec<usize> = (0..lines.len())
        .filter(|&i| yaml_code(lines[i]).is_some_and(|c| c.contains("cargo about generate")))
        .collect();
    let mut problems = Vec::new();
    for (allowed, expected) in ALLOWED_GENERATE_LINES.into_iter().zip(GENERATE_LINE_COUNTS) {
        let count = generate
            .iter()
            .filter(|&&i| yaml_code(lines[i]).is_some_and(|c| c.trim() == allowed))
            .count();
        if count != expected {
            problems.push(format!("`{allowed}` appears {count} times, not {expected}"));
        }
    }
    for &at in &generate {
        problems.extend(generate_step_problems(&lines, at));
    }
    problems
}

/// What is wrong with the generate line at `at` and its step.
fn generate_step_problems(lines: &[&str], at: usize) -> Vec<String> {
    let mut problems = Vec::new();
    let code = yaml_code(lines[at]).unwrap_or_default().trim();
    if !ALLOWED_GENERATE_LINES.contains(&code) {
        problems.push(format!(
            "the generate line is `{code}`, not one of {ALLOWED_GENERATE_LINES:?}"
        ));
    }
    let Some(start) = (0..=at)
        .rev()
        // A `- ` deeper than the generate line is a nested list item (in a
        // block scalar, say), not the start of its step.
        .find(|&i| {
            lines[i].trim_start().starts_with("- ")
                && (i == at || indent(lines[i]) < indent(lines[at]))
        })
    else {
        problems.push("the generate line is in no step".to_owned());
        return problems;
    };
    let ends_step = |l: &&str| {
        let t = l.trim_start();
        !t.is_empty() && !t.starts_with('#') && indent(l) <= indent(lines[start])
    };
    let end = lines[start + 1..]
        .iter()
        .position(ends_step)
        .map_or(lines.len(), |p| start + 1 + p);
    // A line deeper than the `run:` key continues its plain scalar
    // (`|| true` on the next line, say).
    let run_indent = indent(lines[at]) + if code.starts_with("- ") { 2 } else { 0 };
    for line in &lines[at + 1..end] {
        if is_code(line) && indent(line) > run_indent {
            problems.push(format!(
                "the line `{}` continues the generate line",
                code_of(line)
            ));
        }
    }
    for line in &lines[start..end] {
        let Some(code) = yaml_code(line) else {
            continue;
        };
        let key = code.trim();
        let key = key.strip_prefix("- ").unwrap_or(key).trim_start();
        if key.starts_with("if:") || key.starts_with("continue-on-error:") {
            problems.push(format!("the generate step has `{key}`"));
        }
    }
    problems
}

/// The licence page that ships in every package is generated with `--fail`,
/// so a dependency with no licence field and no licence files stops the
/// release instead of being left off the page (cargo-about 0.9.3,
/// `src/licenses/resolution.rs`), and nothing in the step undoes that.
#[test]
fn release_licence_page_fails_on_an_unlicensed_crate() -> Result<(), Box<dyn std::error::Error>> {
    let path = ".github/workflows/release.yml";
    let real = repo_lines(path)
        .map_err(|e| format!("cannot read {path}: {e}"))?
        .join("\n");
    let problems = licence_page_step_problems(&real);
    assert!(problems.is_empty(), "release.yml: {problems:?}");
    // The Windows setup job's step, the only one with this
    // `working-directory:` before the plain line.
    let windows = "        working-directory: ${{ github.workspace }}\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n";
    let planted = [
        (
            real.replace(windows, &format!("{windows}        if: false\n")),
            "the generate step has `if: false`",
        ),
        (
            real.replace(
                "      - name: the unsigned disk image\n",
                "      - name: page\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n      - name: the unsigned disk image\n",
            ),
            "appears 3 times, not 2",
        ),
    ];
    assert_cases(licence_page_step_problems, &[], &planted);

    let good = "      - name: page\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n";
    let earlier_if = format!(
        "      - name: win\n        if: runner.os == 'Windows'\n        run: ./x\n{good}      - name: next\n        if: false\n"
    );
    let next_job = format!(
        "jobs:\n  build:\n    steps:\n{good}  other:\n    if: false\n    steps:\n      - run: true\n"
    );
    // The disk image job's line; the shape fixtures carry it so that each
    // fails, or passes, for its own reason.
    let image = "      - name: image page\n        run: cargo about generate --fail about.hbs -o \"$RUNNER_TEMP/THIRD_PARTY_LICENSES.html\"\n";
    // With the Windows setup job's copy of the plain line.
    let both = format!("{image}{good}");
    let passing = [good.to_owned(), earlier_if, next_job].map(|f| format!("{both}{f}"));
    let not_allowed = "`, not one of";
    let step_if = "the generate step has `if:";
    let shapes = [
        ("      - name: page\n        run: cargo about generate about.hbs -o THIRD_PARTY_LICENSES.html\n".to_owned(), not_allowed),
        ("      - name: page\n        run: cargo about generate about.hbs -o THIRD_PARTY_LICENSES.html # --fail\n".to_owned(), not_allowed),
        (format!("{good}{good}"), "appears 3 times"),
        ("      - name: page\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html || true\n".to_owned(), not_allowed),
        ("      - name: page\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html; true\n".to_owned(), not_allowed),
        ("      - if: false\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n".to_owned(), step_if),
        (format!("{good}        if: false\n"), step_if),
        (format!("{good}        continue-on-error: true\n"), "the generate step has `continue-on-error:"),
        ("      - name: page\n        if: false\n        env:\n          X: >-\n            - a\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n".to_owned(), step_if),
        ("      - run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n".to_owned(), not_allowed),
        (format!("{good}          || true\n"), "the line `|| true` continues the generate line"),
    ]
    .map(|(f, e)| (format!("{both}{f}"), e));
    let failing: Vec<(String, &str)> = shapes
        .into_iter()
        .chain([
            // One job lost its page.
            (format!("{good}{good}"), "appears 0 times"),
            (format!("{image}{good}"), "appears 1 times, not 2"),
            (format!("{both}{good}      - name: third\n        run: cargo about generate --fail about.hbs -o other.html\n"), "-o other.html`, not one of"),
            (format!("{both}{good}      - name: third\n        run: cargo about generate --fail about.hbs -o x.html||true\n"), "-o x.html||true`, not one of"),
            (format!("{both}{good}      - name: third\n        run: cargo about generate --fail about.hbs -o \"x\";true\n"), "-o \"x\";true`, not one of"),
        ])
        .collect();
    assert_cases(licence_page_step_problems, &passing, &failing);
    Ok(())
}

/// Runs `check` on each fixture, as written (LF) and with CRLF: a passing
/// one must give no problem, a failing one a problem containing its text.
fn assert_cases(
    check: impl Fn(&str) -> Vec<String>,
    passing: &[String],
    failing: &[(String, &str)],
) {
    let cases = passing
        .iter()
        .map(|f| (f, None))
        .chain(failing.iter().map(|(f, e)| (f, Some(*e))));
    for (lf, expected) in cases {
        for fixture in [lf.clone(), lf.replace('\n', "\r\n")] {
            let problems = check(&fixture);
            match expected {
                None => assert!(problems.is_empty(), "{fixture:?}: {problems:?}"),
                Some(e) => assert!(
                    problems.iter().any(|p| p.contains(e)),
                    "{fixture:?}: expected `{e}` in {problems:?}"
                ),
            }
        }
    }
}

/// Whether a YAML line holds code (not blank, not only a comment).
fn is_code(line: &str) -> bool {
    yaml_code(line).is_some_and(|c| !c.trim().is_empty())
}

/// The trimmed code of a line.
fn code_of(line: &str) -> &str {
    yaml_code(line).unwrap_or_default().trim()
}

/// The blocks of `lines` that open with a code line at exactly `indent`;
/// each runs to before the next code line at `indent` or less.
fn blocks_at<'b, 'a>(lines: &'b [&'a str], indent: usize) -> Vec<&'b [&'a str]> {
    let mut blocks = Vec::new();
    let mut start = None;
    for (i, line) in lines.iter().enumerate() {
        if !is_code(line) || self::indent(line) > indent {
            continue;
        }
        if let Some(s) = start.take() {
            blocks.push(&lines[s..i]);
        }
        if self::indent(line) == indent {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        blocks.push(&lines[s..]);
    }
    blocks
}

/// The trimmed code of `block`'s lines (its first one excluded) at exactly
/// `indent`: the keys of a mapping at that level.
fn keys_at<'a>(block: &[&'a str], indent: usize) -> Vec<&'a str> {
    block[1..]
        .iter()
        .filter(|l| is_code(l) && self::indent(l) == indent)
        .map(|l| code_of(l))
        .collect()
}

/// The block under `block` whose first line is `key`, at `indent`.
fn child<'b, 'a>(block: &'b [&'a str], indent: usize, key: &str) -> Option<&'b [&'a str]> {
    blocks_at(&block[1..], indent)
        .into_iter()
        .find(|b| code_of(b[0]) == key)
}

/// A workflow's jobs: each block under `jobs:`, with its key's indentation.
fn workflow_jobs<'b, 'a>(lines: &'b [&'a str]) -> Vec<(usize, &'b [&'a str])> {
    let Some(at) = lines.iter().position(|l| l.trim_end() == "jobs:") else {
        return Vec::new();
    };
    let rest = &lines[at + 1..];
    let Some(first) = rest.iter().find(|l| is_code(l)) else {
        return Vec::new();
    };
    let job_indent = indent(first);
    blocks_at(rest, job_indent)
        .into_iter()
        .map(|b| (job_indent, b))
        .collect()
}

/// The steps of a job block whose key is at `job_indent`.
fn job_steps<'b, 'a>(job: &'b [&'a str], job_indent: usize) -> Vec<&'b [&'a str]> {
    let Some(steps) = child(job, job_indent + 2, "steps:") else {
        return Vec::new();
    };
    let Some(first) = steps[1..].iter().find(|l| is_code(l)) else {
        return Vec::new();
    };
    blocks_at(&steps[1..], indent(first))
}

/// The value of the script's one line that starts with `<name>=`, single
/// quotes stripped; a comment or an indented line does not count.
fn script_value(script: &[&str], name: &str) -> Result<String, String> {
    let prefix = format!("{name}=");
    let values: Vec<&str> = script
        .iter()
        .filter_map(|l| l.strip_prefix(prefix.as_str()))
        .collect();
    let [value] = values[..] else {
        return Err(format!(
            "the script has {} lines starting `{prefix}`, not one",
            values.len()
        ));
    };
    let value = value.trim();
    Ok(value
        .strip_prefix('\'')
        .and_then(|v| v.strip_suffix('\''))
        .unwrap_or(value)
        .to_owned())
}

/// A step's own keys: the one on its `- ` line and those under it.
fn step_keys<'a>(step: &[&'a str]) -> Vec<&'a str> {
    let mut keys = keys_at(step, indent(step[0]) + 2);
    keys.push(code_of(step[0]).strip_prefix("- ").unwrap_or_default());
    keys
}

/// The keys under a step's `with:`; empty when it has none.
fn step_with<'a>(step: &[&'a str]) -> Vec<&'a str> {
    let at = indent(step[0]) + 2;
    child(step, at, "with:").map_or_else(Vec::new, |w| keys_at(w, at + 2))
}

/// Whether a key can skip a step or a job, or let it fail unseen.
/// The key is read bare, as YAML reads it: `"if":`, `'continue-on-error':`
/// and `if :` are those keys too (as `environment_problems` and
/// `top_level_defaults_problems` read a quoted key).
fn skips(key: &str) -> bool {
    let Some((name, _)) = key.split_once(':') else {
        return false;
    };
    let name = name.trim_end();
    let name = name
        .strip_prefix(['"', '\''])
        .and_then(|n| n.strip_suffix(['"', '\'']))
        .unwrap_or(name);
    matches!(name, "if" | "continue-on-error")
}

fn uses(step: &[&str], action: &str) -> bool {
    step_keys(step)
        .iter()
        .any(|k| k.starts_with(&format!("uses: {action}@")))
}

/// Whether a step uploads `${{ runner.temp }}/<page>` as `<artifact>`, with
/// nothing that skips it and failing when the file is missing.
fn uploads_page(step: &[&str], artifact: &str, page: &str) -> bool {
    let with = step_with(step);
    let path = format!("path: ${{{{ runner.temp }}}}/{page}");
    uses(step, "actions/upload-artifact")
        && !step_keys(step).iter().any(|k| skips(k))
        && with.contains(&format!("name: {artifact}").as_str())
        && with.contains(&path.as_str())
        && with.contains(&"if-no-files-found: error")
}

/// The jobs whose job-level `name:` is `name`, with their key's indentation.
fn named_jobs<'b, 'a>(lines: &'b [&'a str], name: &str) -> Vec<(usize, &'b [&'a str])> {
    workflow_jobs(lines)
        .into_iter()
        .filter(|(at, job)| keys_at(job, at + 2).contains(&format!("name: {name}").as_str()))
        .collect()
}

/// The disk image job's name, as `fetch-licence-page.sh` holds it.
fn image_job_name() -> Result<String, Box<dyn std::error::Error>> {
    let script = repo_lines("platform/macos/scripts/fetch-licence-page.sh")?;
    let script: Vec<&str> = script.iter().map(String::as_str).collect();
    Ok(script_value(&script, "JOB")?)
}

/// The tag guard: the one step of the image job that may be skipped, and
/// only off a push.
const GUARD_STEP: &str = "name: the tag is the workspace's version";
const GUARD_IF: &str = "if: github.event_name == 'push'";

/// What in the job named `job_name` could skip a step or hide a failure:
/// a step-level `if:` or `continue-on-error:` (the tag guard's `if:` is
/// exactly [`GUARD_IF`]), or an upload without `if-no-files-found: error`.
fn image_job_step_problems(workflow: &str, job_name: &str) -> Vec<String> {
    let workflow = workflow.replace("\r\n", "\n");
    let lines: Vec<&str> = workflow.lines().collect();
    let jobs = named_jobs(&lines, job_name);
    let [(job_indent, job)] = jobs[..] else {
        return vec![format!(
            "{} jobs are named `{job_name}`, not one",
            jobs.len()
        )];
    };
    let mut problems = Vec::new();
    for step in job_steps(job, job_indent) {
        let keys = step_keys(step);
        let found: Vec<&str> = keys.iter().copied().filter(|k| skips(k)).collect();
        let label = code_of(step[0]);
        if keys.contains(&GUARD_STEP) {
            if found != [GUARD_IF] {
                problems.push(format!(
                    "the guard step's conditions are {found:?}, not [`{GUARD_IF}`]"
                ));
            }
        } else if !found.is_empty() {
            problems.push(format!("the step `{label}` has {found:?}"));
        }
        if uses(step, "actions/upload-artifact")
            && !step_with(step).contains(&"if-no-files-found: error")
        {
            problems.push(format!(
                "the step `{label}` uploads without `if-no-files-found: error`"
            ));
        }
    }
    problems
}

/// A skipped step of the image job would leave a tag's push without its
/// page or image unseen, and a pushed tag is never moved.
#[test]
fn the_image_job_skips_no_step() -> Result<(), Box<dyn std::error::Error>> {
    let job_name = image_job_name()?;
    let workflow = repo_lines(".github/workflows/release.yml")?.join("\n");
    let problems = image_job_step_problems(&workflow, &job_name);
    assert!(problems.is_empty(), "release.yml: {problems:?}");

    let guard = format!("      - {GUARD_STEP}\n        {GUARD_IF}\n        run: true\n");
    let release = "      - name: the unsigned disk image\n        run: release.sh\n";
    let upload = "      - uses: actions/upload-artifact@v7\n        with:\n          name: a\n          if-no-files-found: error\n";
    let job = |guard: &str, release: &str, upload: &str| {
        format!(
            "jobs:\n  macos-dmg:\n    name: {job_name}\n    steps:\n{guard}{release}{upload}  other:\n    steps:\n      - if: false\n        run: true\n"
        )
    };
    let passing = [job(&guard, release, upload)];
    let failing = [
        (
            job(
                &guard,
                release,
                &upload.replace("with:", "if: false\n        with:"),
            ),
            "has [\"if: false\"]",
        ),
        (
            job(
                &guard,
                &format!("{release}        continue-on-error: true\n"),
                upload,
            ),
            "has [\"continue-on-error: true\"]",
        ),
        (
            job(&guard, release, &upload.replace(": error", ": ignore")),
            "uploads without `if-no-files-found: error`",
        ),
        (
            job(&guard.replace(GUARD_IF, "if: always()"), release, upload),
            "the guard step's conditions",
        ),
    ];
    assert_cases(
        |w| image_job_step_problems(w, &job_name),
        &passing,
        &failing,
    );
    Ok(())
}

/// The script of the `shellcheck` job's step `the usage descriptions are
/// readable`: the usage description's reader on `macos.ftl` of every
/// language `languages.sh` gives the bundle, then on the extension's
/// English file. The step and its job set no `shell:`, so on Linux it runs
/// as `bash -e {0}`, without `pipefail` (GitHub's table of shells); the
/// reasoning below holds only under that shell. The assignment stands
/// alone on its line so that a lister that fails ends the step (bash: an
/// assignment's status is its command substitution's); a `for` over the
/// substitution would run zero times and pass. The `while read` over a
/// here-string is how `bundle-host.sh` reads the same list: no word
/// splitting and no pipe.
const USAGE_CHECK_SCRIPT: [&str; 6] = [
    "tags=$(platform/macos/scripts/languages.sh i18n)",
    "while IFS= read -r language; do",
    r#"platform/macos/scripts/usage-string.sh "i18n/$language/macos.ftl" > /dev/null"#,
    r#"echo "i18n/$language/macos.ftl: accepted""#,
    r#"done <<<"$tags""#,
    "platform/macos/scripts/usage-string.sh --message extension-usage-description i18n/en/macos-extension.ftl > /dev/null",
];

/// What is wrong with the usage description check in `workflow`: not
/// exactly one such step in the job `shellcheck`, its script not
/// [`USAGE_CHECK_SCRIPT`], or a `shell:` on the step or a `defaults:` on
/// the job or the workflow (each would change the shell the script runs
/// under).
fn usage_check_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, "shellcheck") else {
        return vec!["no job has the key `shellcheck`".to_owned()];
    };
    let mut problems = Vec::new();
    if top_block(&lines, "defaults:").is_some() {
        problems.push("the workflow has `defaults:`".to_owned());
    }
    if keys_at(job, at + 2)
        .iter()
        .any(|k| k.starts_with("defaults:"))
    {
        problems.push("the job `shellcheck` has `defaults:`".to_owned());
    }
    let steps = job_steps(job, at);
    let found: Vec<&&[&str]> = steps
        .iter()
        .filter(|s| step_code(s)[0] == "- name: the usage descriptions are readable")
        .collect();
    let [step] = found[..] else {
        problems.push(format!(
            "{} steps are named `the usage descriptions are readable`, not one",
            found.len()
        ));
        return problems;
    };
    if step_keys(step).iter().any(|k| k.starts_with("shell:")) {
        problems.push("the usage description step has `shell:`".to_owned());
    }
    let script = run_script(step);
    if script != USAGE_CHECK_SCRIPT {
        problems.push(format!(
            "the usage description step's script is {script:?}, not {USAGE_CHECK_SCRIPT:?}"
        ));
    }
    problems
}

/// CI reads the camera prompt's text of every language directory the
/// bundle ships, from the list `languages.sh` derives, not from a hand
/// list.
#[test]
fn the_usage_description_check_reads_every_bundled_language()
-> Result<(), Box<dyn std::error::Error>> {
    let ci = repo_lines(".github/workflows/ci.yml")?.join("\n");
    let problems = usage_check_problems(&ci);
    assert!(problems.is_empty(), "{problems:#?}");
    Ok(())
}

/// `lines` with `new` inserted at the one line equal to `anchor` (before
/// it, or after it with `after`); an error unless exactly one line is.
fn with_inserted(
    lines: &[String],
    anchor: &str,
    after: bool,
    new: &[&str],
) -> Result<String, String> {
    let found: Vec<usize> = (0..lines.len()).filter(|&i| lines[i] == anchor).collect();
    let [at] = found[..] else {
        return Err(format!("{} lines are `{anchor}`, not one", found.len()));
    };
    let at = at + usize::from(after);
    let mut out = lines[..at].to_vec();
    out.extend(new.iter().map(|l| (*l).to_owned()));
    out.extend_from_slice(&lines[at..]);
    Ok(out.join("\n"))
}

/// A `shell:` set for the usage description step by the workflow, by its
/// job or by the step itself is each reported, as one problem that names
/// where it is: under another shell the step's reasoning does not hold.
#[test]
fn the_usage_description_check_refuses_another_shell() -> Result<(), Box<dyn std::error::Error>> {
    let ci = repo_lines(".github/workflows/ci.yml")?;
    let cases = [
        (
            with_inserted(
                &ci,
                "jobs:",
                false,
                &["defaults:", "  run:", "    shell: bash {0}"],
            )?,
            "the workflow has `defaults:`",
        ),
        (
            with_inserted(
                &ci,
                "  shellcheck:",
                true,
                &["    defaults:", "      run:", "        shell: bash {0}"],
            )?,
            "the job `shellcheck` has `defaults:`",
        ),
        (
            with_inserted(
                &ci,
                "      - name: the usage descriptions are readable",
                true,
                &["        shell: bash {0}"],
            )?,
            "the usage description step has `shell:`",
        ),
    ];
    for (text, wanted) in cases {
        assert_eq!(usage_check_problems(&text), [wanted]);
    }
    Ok(())
}

/// The script of the `test` job's macOS step `a hardened process leaves no
/// crash report` (ADR-0018's amendment), as [`run_script`] returns it. Two
/// copies of garim-app's lib test binary run the case with `harden`'s
/// signal step (status 70 and its line, no report) and the control without
/// it (death by signal, and a report); a report is named by its
/// executable's file name, so each copy's name says which run made it. The
/// measured case runs first, so the wait for the control's report (kitty's
/// CI's wait for a killed process: 2 s, then each second up to 90, then 1
/// more) also covers a report the measured case could have left.
const CRASH_REPORT_CHECK_SCRIPT: [&str; 32] = [
    "set -euo pipefail",
    "t=$(mktemp -d)",
    r#"cargo test --locked -p garim-app --lib --all-features --no-run --message-format=json > "$t/build.json""#,
    r#"python3 -I -c 'import json, sys; [print(m["executable"]) for m in map(json.loads, open(sys.argv[1])) if m.get("reason") == "compiler-artifact" and m["target"]["name"] == "garim_app" and m["profile"]["test"] and m.get("executable")]' "$t/build.json" > "$t/binaries""#,
    r#"if [ "$(wc -l < "$t/binaries" | tr -d ' ')" != 1 ]; then"#,
    r#"echo "::error::expected one lib test binary of garim-app"; cat "$t/binaries"; exit 1"#,
    "fi",
    r#"bin=$(cat "$t/binaries")"#,
    r#"if [ ! -x "$bin" ]; then echo "::error::not an executable: '$bin'"; exit 1; fi"#,
    r#"cp "$bin" "$t/garim-harden-measured""#,
    r#"cp "$bin" "$t/garim-harden-control""#,
    r#"reports() { find "$HOME/Library/Logs/DiagnosticReports" /Library/Logs/DiagnosticReports -name "$1-*.ips" 2>/dev/null || true; }"#,
    r#"run() { status=0; GARIM_FATAL_SIGNAL_CASE=$2 "$t/$1" --exact harden::tests::fatal_signals::fatal_signal_case --nocapture --test-threads=1 2>"$t/$1.err" || status=$?; }"#,
    "run garim-harden-measured overflow",
    r#"if [ "$status" -ne 70 ] || ! grep -q 'garim: fatal signal, exiting without a crash report' "$t/garim-harden-measured.err"; then"#,
    r#"echo "::error::the hardened case ended with status $status, not 70 with its line"; cat "$t/garim-harden-measured.err"; exit 1"#,
    "fi",
    "run garim-harden-control control-overflow",
    r#"if [ "$status" -le 128 ] || ! grep -q 'has overflowed its stack' "$t/garim-harden-control.err"; then"#,
    r#"echo "::error::the control ended with status $status, not by a signal after its overflow"; cat "$t/garim-harden-control.err"; exit 1"#,
    "fi",
    r#"echo "the control died by signal $((status - 128))""#,
    "sleep 2",
    r#"for _ in $(seq 90); do [ -n "$(reports garim-harden-control)" ] && break; sleep 1; done"#,
    r#"if [ -z "$(reports garim-harden-control)" ]; then"#,
    r#"echo "::error::the control left no crash report: this check can no longer see them"; exit 1"#,
    "fi",
    "sleep 1",
    "reports garim-harden-control",
    r#"if [ -n "$(reports garim-harden-measured)" ]; then"#,
    r#"echo "::error::the hardened case left a crash report"; reports garim-harden-measured; exit 1"#,
    "fi",
];

/// The crash report step's name.
const CRASH_REPORT_STEP: &str = "a hardened process leaves no crash report";

/// `keys` sorted, so that two steps' keys compare as sets ([`step_keys`]
/// puts the `- ` line's key last).
fn sorted<'a>(keys: &[&'a str]) -> Vec<&'a str> {
    let mut keys = keys.to_vec();
    keys.sort_unstable();
    keys
}

/// What is wrong with the crash report step in `workflow`: not exactly one
/// such step in the job `test`, its script not
/// [`CRASH_REPORT_CHECK_SCRIPT`], keys other than exactly its name, `if:`,
/// `shell:` and `run:` (so no `continue-on-error:`, `timeout-minutes:` or
/// `env:`), or not standing after the step `- id: nextest`, whose outcome
/// its `if:` reads.
fn crash_report_check_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, "test") else {
        return vec!["no job has the key `test`".to_owned()];
    };
    let steps = job_steps(job, at);
    let named = format!("- name: {CRASH_REPORT_STEP}");
    let found: Vec<usize> = (0..steps.len())
        .filter(|&i| step_code(steps[i])[0] == named)
        .collect();
    let [index] = found[..] else {
        return vec![format!(
            "{} steps are named `{CRASH_REPORT_STEP}`, not one",
            found.len()
        )];
    };
    let step = steps[index];
    let mut problems = Vec::new();
    let wanted = sorted(&[
        named.strip_prefix("- ").unwrap_or_default(),
        "if: ${{ !cancelled() && runner.os == 'macOS' && steps.nextest.outcome == 'success' }}",
        "shell: bash",
        "run: |",
    ]);
    let keys = sorted(&step_keys(step));
    if keys != wanted {
        problems.push(format!(
            "the crash report step's keys are not the agreed ones: {keys:?}, not {wanted:?}"
        ));
    }
    let script = run_script(step);
    if script != CRASH_REPORT_CHECK_SCRIPT {
        problems.push(format!(
            "the crash report step's script is not CRASH_REPORT_CHECK_SCRIPT: {script:#?}"
        ));
    }
    match steps
        .iter()
        .position(|s| step_code(s)[0] == "- id: nextest")
    {
        Some(nextest) if nextest < index => {}
        Some(_) => problems
            .push("the crash report step does not stand after the step `- id: nextest`".to_owned()),
        None => problems.push("no step of the job `test` begins `- id: nextest`".to_owned()),
    }
    problems
}

/// Whether `problems` is exactly one problem per `wanted`, each beginning
/// with its `wanted` text, in that order.
fn problems_begin_with(problems: &[String], wanted: &[&str]) -> bool {
    problems.len() == wanted.len() && problems.iter().zip(wanted).all(|(p, w)| p.starts_with(w))
}

/// On macOS CI shows that a process with `harden`'s signal step leaves no
/// crash report beside a control that leaves one (ADR-0018's amendment),
/// with the agreed script and nothing that lets the step fail unseen.
#[test]
fn the_crash_report_check_is_the_agreed_script() -> Result<(), Box<dyn std::error::Error>> {
    let ci = repo_lines(".github/workflows/ci.yml")?.join("\n");
    let problems = crash_report_check_problems(&ci);
    assert!(problems.is_empty(), "{problems:#?}");
    Ok(())
}

/// The crash report step with its two runs in the other order, with
/// `continue-on-error: true`, or moved before the nextest step is each
/// refused with its own problem.
#[test]
fn the_crash_report_check_refuses_a_changed_step() -> Result<(), Box<dyn std::error::Error>> {
    let ci = repo_lines(".github/workflows/ci.yml")?;
    let measured = "          run garim-harden-measured overflow";
    let control = "          run garim-harden-control control-overflow";
    let swapped: Vec<String> = ci
        .iter()
        .map(|l| match l.as_str() {
            l if l == measured => control.to_owned(),
            l if l == control => measured.to_owned(),
            l => l.to_owned(),
        })
        .collect();
    let named = format!("      - name: {CRASH_REPORT_STEP}");
    let start = ci
        .iter()
        .position(|l| *l == named)
        .ok_or("no crash report step")?;
    let end = (start + 1..ci.len())
        .find(|&i| !ci[i].trim().is_empty() && indent(&ci[i]) <= 6)
        .ok_or("the crash report step does not end")?;
    let rest: Vec<String> = [&ci[..start], &ci[end..]].concat();
    let step: Vec<&str> = ci[start..end].iter().map(String::as_str).collect();
    let cases = [
        (
            swapped.join("\n"),
            "the crash report step's script is not CRASH_REPORT_CHECK_SCRIPT",
        ),
        (
            with_inserted(&ci, &named, true, &["        continue-on-error: true"])?,
            "the crash report step's keys are not the agreed ones",
        ),
        (
            with_inserted(&rest, "      - id: nextest", false, &step)?,
            "the crash report step does not stand after the step `- id: nextest`",
        ),
    ];
    for (text, wanted) in cases {
        let problems = crash_report_check_problems(&text);
        assert!(problems_begin_with(&problems, &[wanted]), "{problems:#?}");
    }
    Ok(())
}

/// The release harden tests' one line: nextest gives each test its own
/// process, which the macOS fatal-signal handler tests need.
const RELEASE_HARDEN_LINE: &str =
    "cargo nextest run --locked --release -p garim-app --lib -E 'test(harden)'";

/// The line it replaced, which runs every harden test in one process.
const RELEASE_HARDEN_OLD_LINE: &str = "cargo test --locked --release -p garim-app --lib harden";

/// What is wrong with the release harden tests in `workflow`: not exactly
/// one step of the job `test` whose script holds `--release -p garim-app`,
/// its script not [`RELEASE_HARDEN_LINE`], keys other than exactly the
/// Linux-x86-and-macOS `if:` and the `run:`, or any step of any job still
/// running [`RELEASE_HARDEN_OLD_LINE`].
fn release_harden_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, "test") else {
        return vec!["no job has the key `test`".to_owned()];
    };
    let mut problems = Vec::new();
    let steps = job_steps(job, at);
    let found: Vec<&&[&str]> = steps
        .iter()
        .filter(|s| {
            run_script(s)
                .iter()
                .any(|l| l.contains("--release -p garim-app"))
        })
        .collect();
    if let [step] = found[..] {
        let script = run_script(step);
        if script != [RELEASE_HARDEN_LINE] {
            problems.push(format!(
                "the release harden step's script is not RELEASE_HARDEN_LINE: {script:?}"
            ));
        }
        let run = format!("run: {RELEASE_HARDEN_LINE}");
        let wanted = sorted(&[
            "if: matrix.os == 'ubuntu-24.04' || matrix.os == 'macos-26'",
            run.as_str(),
        ]);
        let keys = sorted(&step_keys(step));
        if keys != wanted {
            problems.push(format!(
                "the release harden step's keys are not the agreed ones: {keys:?}, not {wanted:?}"
            ));
        }
    } else {
        problems.push(format!(
            "{} steps of the job `test` run `--release -p garim-app`, not one",
            found.len()
        ));
    }
    let old = workflow_jobs(&lines).into_iter().any(|(at, job)| {
        job_steps(job, at).iter().any(|s| {
            run_script(s)
                .iter()
                .any(|l| l.contains(RELEASE_HARDEN_OLD_LINE))
        })
    });
    if old {
        problems.push(format!("a step still runs `{RELEASE_HARDEN_OLD_LINE}`"));
    }
    problems
}

/// CI runs `harden`'s tests in the release profile, the only one that
/// installs its macOS fatal-signal handlers and makes a Linux process not
/// dumpable (ADR-0018), on Linux x86 and on macOS, under nextest.
#[test]
fn the_release_harden_tests_run_under_nextest_on_linux_and_macos()
-> Result<(), Box<dyn std::error::Error>> {
    let ci = repo_lines(".github/workflows/ci.yml")?.join("\n");
    let problems = release_harden_problems(&ci);
    assert!(problems.is_empty(), "{problems:#?}");
    Ok(())
}

/// The release harden step run by `cargo test` (one process for all the
/// tests) or with `continue-on-error: true` is refused with its problems.
#[test]
fn the_release_harden_check_refuses_a_changed_step() -> Result<(), Box<dyn std::error::Error>> {
    let ci = repo_lines(".github/workflows/ci.yml")?;
    let run = format!("        run: {RELEASE_HARDEN_LINE}");
    let old: Vec<String> = ci
        .iter()
        .map(|l| {
            if *l == run {
                format!("        run: {RELEASE_HARDEN_OLD_LINE}")
            } else {
                l.clone()
            }
        })
        .collect();
    let cases: [(String, &[&str]); 2] = [
        (
            old.join("\n"),
            &[
                "the release harden step's script is not RELEASE_HARDEN_LINE",
                "the release harden step's keys are not the agreed ones",
                "a step still runs",
            ],
        ),
        (
            with_inserted(
                &ci,
                "      - if: matrix.os == 'ubuntu-24.04' || matrix.os == 'macos-26'",
                true,
                &["        continue-on-error: true"],
            )?,
            &["the release harden step's keys are not the agreed ones"],
        ),
    ];
    for (text, wanted) in cases {
        let problems = release_harden_problems(&text);
        assert!(problems_begin_with(&problems, wanted), "{problems:#?}");
    }
    Ok(())
}

/// The image step's script: form B of `release.sh` (the unsigned image and
/// the bundle's archive for the signing job), after unsetting the one
/// variable this workflow sets that form B's `check_rust_environment`
/// refuses (the top-level `CARGO_INCREMENTAL`; `CARGO_TERM_COLOR` is
/// allowed, and the job sets none of its own). An `env:` entry cannot
/// unset a variable.
const IMAGE_SCRIPT: [&str; 3] = [
    "unset CARGO_INCREMENTAL",
    r#"mkdir "$RUNNER_TEMP/dmg""#,
    r#"platform/macos/scripts/release.sh --unsigned --for-signing --third-party-licences "$RUNNER_TEMP/THIRD_PARTY_LICENSES.html" --out "$RUNNER_TEMP/dmg""#,
];

/// The step right after it, `id: bundle`: the one archive form B left, its
/// SHA-256 as the step's output `sha256` (which the job hands on as
/// [`BUNDLE_OUTPUT`]; another job cannot write a job's output).
const BUNDLE_HASH_SCRIPT: [&str; 10] = [
    "set -euo pipefail",
    "shopt -s nullglob",
    r#"archives=("$RUNNER_TEMP"/dmg/*-unsigned-bundle*.zip)"#,
    "if [[ ${#archives[@]} != 1 ]]; then",
    r#"echo "::error::${#archives[@]} unsigned bundle archives in $RUNNER_TEMP/dmg, not one""#,
    "exit 1",
    "fi",
    r#"sha256=$(shasum -a 256 "${archives[0]}" | cut -d ' ' -f 1)"#,
    r#"echo "${archives[0]##*/}: sha256 $sha256""#,
    r#"echo "sha256=$sha256" >> "$GITHUB_OUTPUT""#,
];

/// The image job's one output: the archive's SHA-256, which the hand-over
/// and the signing job compare the downloaded archive with.
const BUNDLE_OUTPUT: &str = "bundle_sha256: ${{ steps.bundle.outputs.sha256 }}";

/// The upload of the bundle's archive: its lines after its `- uses:`
/// line. Kept for a day (the smallest GitHub allows): the signing job
/// takes it minutes later, and the archive is public while it is kept.
const BUNDLE_UPLOAD: [&str; 5] = [
    "with:",
    "name: garim-macos-arm64-unsigned-bundle",
    "path: ${{ runner.temp }}/dmg/*-unsigned-bundle*.zip",
    "if-no-files-found: error",
    "retention-days: 1",
];

/// What is wrong with how the image job (named `job_name`) hands the
/// bundle to the signing job: its `outputs:` not exactly
/// [`BUNDLE_OUTPUT`]; the step `the unsigned disk image` not
/// [`IMAGE_SCRIPT`]; the step right after it not `id: bundle` with
/// [`BUNDLE_HASH_SCRIPT`]; or not exactly one upload of the archive (by
/// its artifact's name or its path), whose lines are [`BUNDLE_UPLOAD`].
fn image_hand_over_problems(workflow: &str, job_name: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let jobs = named_jobs(&lines, job_name);
    let [(at, job)] = jobs[..] else {
        return vec![format!(
            "{} jobs are named `{job_name}`, not one",
            jobs.len()
        )];
    };
    let mut problems = Vec::new();
    let outputs = child(job, at + 2, "outputs:").map_or_else(Vec::new, step_code);
    if outputs != ["outputs:", BUNDLE_OUTPUT] {
        problems.push(format!(
            "the image job's outputs are {outputs:?}, not [`{BUNDLE_OUTPUT}`]"
        ));
    }
    let steps = job_steps(job, at);
    let image = steps
        .iter()
        .position(|s| step_code(s)[0] == "- name: the unsigned disk image");
    match image {
        Some(i) if run_script(steps[i]) == IMAGE_SCRIPT => {}
        _ => problems.push(format!(
            "the step `the unsigned disk image` is not one with the script {IMAGE_SCRIPT:?}"
        )),
    }
    let bundle = image.and_then(|i| steps.get(i + 1));
    let hashes = bundle.is_some_and(|s| {
        step_code(s)[0] == "- id: bundle"
            && step_other_lines(s).is_empty()
            && run_script(s) == BUNDLE_HASH_SCRIPT
    });
    if !hashes {
        problems.push(format!(
            "the step after the image's is not `- id: bundle` with the script {BUNDLE_HASH_SCRIPT:?}"
        ));
    }
    let mut wanted = BUNDLE_UPLOAD.to_vec();
    wanted.sort_unstable();
    let uploads: Vec<&&[&str]> = steps
        .iter()
        .filter(|s| {
            // By its name, or by what it uploads: a second copy of the
            // archive under another name counts.
            let with = step_with(s);
            uses(s, "actions/upload-artifact")
                && (with.contains(&BUNDLE_UPLOAD[1])
                    || with
                        .iter()
                        .any(|w| w.starts_with("path:") && w.contains("unsigned-bundle")))
        })
        .collect();
    let once = matches!(uploads[..], [upload]
        if step_code(upload)[0].starts_with("- uses: actions/upload-artifact@")
            && step_other_lines(upload) == wanted);
    if !once {
        problems.push(format!(
            "the image job does not upload the bundle's archive exactly once as {BUNDLE_UPLOAD:?}"
        ));
    }
    problems
}

/// The image job builds what the signing job signs (form B, with its
/// refusals of stray Cargo variables and ignored files) and hands it on:
/// the archive as an artifact for a day, its SHA-256 as the job's output.
#[test]
fn the_image_job_hands_over_the_bundle() -> Result<(), Box<dyn std::error::Error>> {
    let job_name = image_job_name()?;
    let workflow = release_text()?;
    let problems = image_hand_over_problems(&workflow, &job_name);
    assert!(problems.is_empty(), "release.yml: {problems:?}");

    let good = workflow.replace("\r\n", "\n");
    let line = |l: &str| format!("          {l}\n");
    let failing = [
        (
            good.replace(&line("unset CARGO_INCREMENTAL"), ""),
            "the step `the unsigned disk image` is not one",
        ),
        (
            good.replace(" --for-signing", ""),
            "the step `the unsigned disk image` is not one",
        ),
        (
            good.replace(&line(BUNDLE_HASH_SCRIPT[3]), ""),
            "the step after the image's is not `- id: bundle`",
        ),
        (
            good.replace(
                "      - id: bundle\n",
                "      - id: bundle\n        if: false\n",
            ),
            "the step after the image's is not `- id: bundle`",
        ),
        (
            good.replace(
                BUNDLE_OUTPUT,
                "bundle_sha256: ${{ steps.other.outputs.sha256 }}",
            ),
            "the image job's outputs are",
        ),
        (
            // The bundle's upload is the file's first `retention-days`.
            good.replacen("          retention-days: 1\n", "", 1),
            "does not upload the bundle's archive exactly once",
        ),
        (
            good.replace(
                "name: garim-macos-arm64-unsigned-bundle",
                "name: garim-macos-arm64-bundle",
            ),
            "does not upload the bundle's archive exactly once",
        ),
        // A second upload of the same archive under another name, kept
        // longer.
        (
            good.replacen(
                "          retention-days: 1\n",
                "          retention-days: 1\n      - uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2\n        with:\n          name: kept\n          path: ${{ runner.temp }}/dmg/*-unsigned-bundle*.zip\n          if-no-files-found: error\n          retention-days: 90\n",
                1,
            ),
            "does not upload the bundle's archive exactly once",
        ),
    ];
    assert_cases(
        |w| image_hand_over_problems(w, &job_name),
        std::slice::from_ref(&good),
        &failing,
    );
    Ok(())
}

/// What is wrong with where the generate lines sit: the plain one once in
/// the job with key `build` and once in the job with key `windows-setup`,
/// the `$RUNNER_TEMP` one once in the job named `job_name`.
fn generate_line_job_problems(workflow: &str, job_name: &str) -> Vec<String> {
    let workflow = workflow.replace("\r\n", "\n");
    let lines: Vec<&str> = workflow.lines().collect();
    let keyed = |key: &str| -> Vec<_> {
        workflow_jobs(&lines)
            .into_iter()
            .filter(|(_, j)| job_key(j) == key)
            .collect()
    };
    let [plain, temp] = ALLOWED_GENERATE_LINES;
    let mut problems = Vec::new();
    for (allowed, jobs, which) in [
        (plain, keyed("build"), "build"),
        (plain, keyed(WINDOWS_SETUP), WINDOWS_SETUP),
        (temp, named_jobs(&lines, job_name), job_name),
    ] {
        let once = matches!(jobs[..], [(_, job)]
            if job.iter().filter(|l| code_of(l) == allowed).count() == 1);
        if !once {
            problems.push(format!("`{allowed}` is not once in the one job `{which}`"));
        }
    }
    problems
}

/// Each job's licence page is generated in that job: the archives' in
/// `build`, the setup programs' in `windows-setup`, the disk image's in the
/// image job.
#[test]
fn each_licence_page_line_sits_in_its_job() -> Result<(), Box<dyn std::error::Error>> {
    let job_name = image_job_name()?;
    let workflow = repo_lines(".github/workflows/release.yml")?.join("\n");
    let problems = generate_line_job_problems(&workflow, &job_name);
    assert!(problems.is_empty(), "release.yml: {problems:?}");
    let windows = "        working-directory: ${{ github.workspace }}\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n";
    let lost = workflow.replace(
        windows,
        "        working-directory: ${{ github.workspace }}\n        run: true\n",
    );
    assert_cases(
        |w| generate_line_job_problems(w, &job_name),
        &[],
        &[(lost, "is not once in the one job `windows-setup`")],
    );

    let [plain, temp] = ALLOWED_GENERATE_LINES;
    let jobs = |a: &str, b: &str| {
        format!(
            "jobs:\n  build:\n    steps:\n      - name: page\n        {a}\n  windows-setup:\n    steps:\n      - name: page\n        {plain}\n  macos-dmg:\n    name: {job_name}\n    steps:\n      - name: page\n        {b}\n"
        )
    };
    let passing = [jobs(plain, temp)];
    let failing = [
        (jobs(temp, plain), "is not once in the one job `build`"),
        (
            jobs(&format!("{plain}\n        {plain}"), temp),
            "is not once in the one job `build`",
        ),
    ];
    assert_cases(
        |w| generate_line_job_problems(w, &job_name),
        &passing,
        &failing,
    );
    Ok(())
}

/// What is wrong with how `release.yml` publishes what
/// `fetch-licence-page.sh` fetches (its `JOB`, `ARTIFACT` and `PAGE`);
/// empty when nothing is. The job whose `name:` is `JOB` must be one, must
/// have no job-level `if:` or `continue-on-error:` (a skipped job on a tag
/// push cannot be redone: a pushed tag is never moved), and must hold
/// exactly one step that uploads `${{ runner.temp }}/PAGE` as `ARTIFACT`.
fn fetched_names_problems(workflow: &str, script: &str) -> Vec<String> {
    let workflow = workflow.replace("\r\n", "\n");
    let script = script.replace("\r\n", "\n");
    let script: Vec<&str> = script.lines().collect();
    let (job_name, artifact, page) = match (
        script_value(&script, "JOB"),
        script_value(&script, "ARTIFACT"),
        script_value(&script, "PAGE"),
    ) {
        (Ok(j), Ok(a), Ok(p)) => (j, a, p),
        (j, a, p) => return [j, a, p].into_iter().filter_map(Result::err).collect(),
    };
    let lines: Vec<&str> = workflow.lines().collect();
    let jobs = named_jobs(&lines, &job_name);
    let [(job_indent, job)] = jobs[..] else {
        return vec![format!(
            "{} jobs are named `{job_name}`, not one",
            jobs.len()
        )];
    };
    let mut problems = Vec::new();
    for key in keys_at(job, job_indent + 2) {
        if skips(key) {
            problems.push(format!("the job `{job_name}` has `{key}`"));
        }
    }
    let uploads = job_steps(job, job_indent)
        .into_iter()
        .filter(|s| uploads_page(s, &artifact, &page))
        .count();
    if uploads != 1 {
        problems.push(format!(
            "the job `{job_name}` has {uploads} steps uploading `{page}` as `{artifact}`, not one"
        ));
    }
    problems
}

/// `fetch-licence-page.sh` fetches the licence page from release.yml's run
/// by the job's display name and the artifact's name; a rename on one side
/// alone breaks the signed release, so the two are tied here.
#[test]
fn the_release_workflow_names_what_the_macos_scripts_fetch()
-> Result<(), Box<dyn std::error::Error>> {
    let workflow = repo_lines(".github/workflows/release.yml")?.join("\n");
    let script = repo_lines("platform/macos/scripts/fetch-licence-page.sh")?.join("\n");
    let problems = fetched_names_problems(&workflow, &script);
    assert!(problems.is_empty(), "release.yml: {problems:?}");

    let script = "set -e\nJOB='macOS disk image (unsigned)'\nARTIFACT=third-party-licenses\nPAGE=THIRD_PARTY_LICENSES.html\n";
    let upload = "      - uses: actions/upload-artifact@v7\n        with:\n          name: third-party-licenses\n          path: ${{ runner.temp }}/THIRD_PARTY_LICENSES.html\n          if-no-files-found: error\n";
    let other = "  other:\n    name: other\n    steps:\n      - run: true\n";
    let image_job = |name: &str, extra: &str, steps: &str| {
        format!(
            "jobs:\n{other}  macos-dmg:\n    name: {name}\n{extra}    steps:\n      - uses: actions/checkout@v7\n{steps}{other}"
        )
    };
    let good = image_job("macOS disk image (unsigned)", "", upload);
    let wrong = [
        image_job("macOS disk image", "", upload),
        format!(
            "jobs:\n  other:\n    name: other\n    steps:\n{upload}  macos-dmg:\n    name: macOS disk image (unsigned)\n    steps:\n      - run: true\n"
        ),
        image_job(
            "macOS disk image (unsigned)",
            "",
            "      - name: third-party-licenses\n        uses: actions/upload-artifact@v7\n        with:\n          path: ${{ runner.temp }}/THIRD_PARTY_LICENSES.html\n",
        ),
        image_job(
            "macOS disk image (unsigned)",
            "",
            &upload.replace("upload-artifact", "download-artifact"),
        ),
        image_job(
            "macOS disk image (unsigned)",
            "",
            &upload.replace("${{ runner.temp }}/", ""),
        ),
        image_job("macOS disk image (unsigned)", "    if: false\n", upload),
        image_job(
            "macOS disk image (unsigned)",
            "    continue-on-error: true\n",
            upload,
        ),
    ];
    let cases = std::iter::once((good.clone(), script.to_owned(), true))
        .chain(wrong.into_iter().map(|w| (w, script.to_owned(), false)))
        .chain([(good, script.replace("JOB=", "# JOB="), false)]);
    for (workflow, script, expect_ok) in cases {
        for (w, s) in [
            (workflow.clone(), script.clone()),
            (workflow.replace('\n', "\r\n"), script.replace('\n', "\r\n")),
        ] {
            let problems = fetched_names_problems(&w, &s);
            assert_eq!(problems.is_empty(), expect_ok, "{w:?} {s:?}: {problems:?}");
        }
    }
    Ok(())
}

/// The one condition under which a releasing job runs: a tag's push.
const PUBLISH_IF: &str = "if: github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v')";

/// The action that makes the draft release.
const RELEASE_ACTION: &str = "softprops/action-gh-release";

/// The jobs that make a release (a step uses [`RELEASE_ACTION`]).
fn releasing_jobs<'b, 'a>(lines: &'b [&'a str]) -> Vec<(usize, &'b [&'a str])> {
    workflow_jobs(lines)
        .into_iter()
        .filter(|(at, job)| job_steps(job, *at).iter().any(|s| uses(s, RELEASE_ACTION)))
        .collect()
}

/// What is wrong with the releasing jobs' job-level `if:`; empty when there
/// is at least one and each one's only `if:` is exactly [`PUBLISH_IF`],
/// on one line.
fn publish_guard_problems(workflow: &str) -> Vec<String> {
    let workflow = workflow.replace("\r\n", "\n");
    let lines: Vec<&str> = workflow.lines().collect();
    let jobs = releasing_jobs(&lines);
    if jobs.is_empty() {
        return vec![format!("no job uses `{RELEASE_ACTION}`")];
    }
    let mut problems = Vec::new();
    for (at, job) in jobs {
        let ifs: Vec<&str> = keys_at(job, at + 2)
            .into_iter()
            .filter(|k| k.starts_with("if:"))
            .collect();
        if ifs != [PUBLISH_IF] {
            problems.push(format!(
                "the job `{}`'s job-level `if:` lines are {ifs:?}, not [`{PUBLISH_IF}`]",
                code_of(job[0])
            ));
        }
        // A deeper line under `if:` continues the condition (a plain
        // scalar folded onto the next line, such as `|| always()`).
        let ifs = blocks_at(&job[1..], at + 2)
            .into_iter()
            .filter(|b| code_of(b[0]).starts_with("if:"));
        for line in ifs.flat_map(|b| b[1..].iter().filter(|l| is_code(l))) {
            problems.push(format!(
                "the job `{}`'s job-level `if:` goes on: `{}`",
                code_of(job[0]),
                code_of(line)
            ));
        }
    }
    problems
}

/// Only a tag's push may make the draft release: a manual run builds and
/// uploads artifacts and never publishes.
#[test]
fn the_release_workflow_publishes_only_on_a_tag_push() -> Result<(), Box<dyn std::error::Error>> {
    let workflow = repo_lines(".github/workflows/release.yml")?.join("\n");
    let problems = publish_guard_problems(&workflow);
    assert!(problems.is_empty(), "release.yml: {problems:?}");

    let release = format!("      - uses: {RELEASE_ACTION}@v3\n");
    let job = |guard: &str, step: &str| {
        format!(
            "jobs:\n  build:\n    steps:\n      - run: true\n  publish:\n    needs: build\n{guard}    steps:\n{release}{step}"
        )
    };
    let line = format!("    {PUBLISH_IF}\n");
    let not_guarded = "`publish:`'s job-level `if:` lines are";
    let passing = [job(&line, "")];
    let failing = [
        (job("", ""), not_guarded),
        (job("", &format!("        {PUBLISH_IF}\n")), not_guarded),
        (
            job(&format!("    {PUBLISH_IF} || always()\n"), ""),
            not_guarded,
        ),
        (job(&format!("{line}{line}"), ""), not_guarded),
        (
            job(&format!("{line}      || always()\n"), ""),
            "`publish:`'s job-level `if:` goes on: `|| always()`",
        ),
        (
            format!("{}  again:\n    steps:\n{release}", job(&line, "")),
            "`again:`'s job-level `if:` lines are []",
        ),
        (
            job(&line, "").replace(RELEASE_ACTION, "other/action"),
            "no job uses",
        ),
    ];
    assert_cases(publish_guard_problems, &passing, &failing);
    Ok(())
}

/// Whether a line of a job's `permissions` is one that grants no write:
/// `permissions:` opening a block, `permissions: read-all`,
/// `permissions: {}`, or `<scope>: read` / `<scope>: none`. Anything else
/// (a write, an alias such as `*w`, a flow mapping) is not.
fn reads_only(line: &str) -> bool {
    matches!(
        line,
        "permissions:" | "permissions: read-all" | "permissions: {}"
    ) || line.split_once(": ").is_some_and(|(scope, level)| {
        scope != "permissions"
            && !scope.is_empty()
            && scope.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            && matches!(level, "read" | "none")
    })
}

/// What is wrong with the workflow's permissions: the workflow grants
/// `contents: read` and nothing else, and a job that does not make a
/// release grants itself only what [`reads_only`] accepts, unless its key
/// is in `writers` and it grants exactly `contents: write`.
fn permission_problems(workflow: &str, writers: &[&str]) -> Vec<String> {
    let workflow = workflow.replace("\r\n", "\n");
    let lines: Vec<&str> = workflow.lines().collect();
    let mut problems = Vec::new();
    let top = blocks_at(&lines, 0)
        .into_iter()
        .find(|b| code_of(b[0]) == "permissions:")
        .map_or_else(Vec::new, |b| keys_at(b, 2));
    if top != ["contents: read"] {
        problems.push(format!(
            "the workflow-level permissions are {top:?}, not [\"contents: read\"]"
        ));
    }
    let releasing: Vec<&str> = releasing_jobs(&lines)
        .into_iter()
        .map(|(_, j)| j[0])
        .collect();
    for (at, job) in workflow_jobs(&lines) {
        let granted: Vec<&str> = blocks_at(&job[1..], at + 2)
            .into_iter()
            .filter(|b| code_of(b[0]).starts_with("permissions:"))
            .flat_map(|b| b.iter().filter(|l| is_code(l)).map(|l| code_of(l)))
            .collect();
        let named_writer =
            writers.contains(&job_key(job)) && granted == ["permissions:", "contents: write"];
        if !granted.iter().all(|g| reads_only(g)) && !releasing.contains(&job[0]) && !named_writer {
            problems.push(format!(
                "the job `{}` may write: {granted:?}",
                code_of(job[0])
            ));
        }
    }
    problems
}

/// The jobs of `release.yml` besides the releasing one that may write:
/// `attach`, which attaches the signed files to the draft and holds no
/// credential.
const RELEASE_WRITERS: [&str; 1] = ["attach"];

/// The keys of the jobs of `workflow` whose own `permissions` grant more
/// than [`reads_only`] accepts, in order.
fn writing_jobs(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    workflow_jobs(&lines)
        .into_iter()
        .filter(|(at, job)| {
            blocks_at(&job[1..], at + 2)
                .into_iter()
                .filter(|b| code_of(b[0]).starts_with("permissions:"))
                .flat_map(|b| b.iter().filter(|l| is_code(l)).map(|l| code_of(l)))
                .any(|g| !reads_only(g))
        })
        .map(|(_, job)| job_key(job).to_owned())
        .collect()
}

/// The token every job gets reads only; the job that makes the draft
/// release may write, and in `release.yml` the job that attaches the
/// signed files ([`RELEASE_WRITERS`]); in the signing workflow the two jobs
/// that hold no key ([`SIGN_WRITERS`]). No job that names an environment
/// may write.
#[test]
fn only_the_releasing_job_may_write() -> Result<(), Box<dyn std::error::Error>> {
    let workflow = repo_lines(".github/workflows/release.yml")?.join("\n");
    let problems = permission_problems(&workflow, &RELEASE_WRITERS);
    assert!(problems.is_empty(), "release.yml: {problems:?}");
    assert_eq!(
        writing_jobs(&workflow),
        ["publish", "attach"],
        "release.yml"
    );
    assert_eq!(
        key_and_write_problems("release.yml", &workflow),
        Vec::<String>::new()
    );
    let attach = format!(
        "permissions:\n  contents: read\n{}  attach:\n    needs: [publish, sign]\n    {PUBLISH_IF}\n    permissions:\n      contents: write\n    steps:\n      - run: true\n",
        release_fixture()
    );
    assert_cases(
        |w| permission_problems(w, &RELEASE_WRITERS),
        std::slice::from_ref(&attach),
        &[(
            attach.replace(
                "      contents: write\n    steps:\n      - run: true\n",
                "      contents: write\n      id-token: write\n    steps:\n      - run: true\n",
            ),
            "the job `attach:` may write",
        )],
    );
    assert_cases(
        |w| key_and_write_problems("release.yml", w),
        std::slice::from_ref(&attach),
        &[(
            attach.replace("  attach:\n", "  attach:\n    environment: developer-id\n"),
            "release.yml: the job `attach` names an environment and may write",
        )],
    );

    let file = |top: &str, build: &str| {
        format!(
            "on:\n  push:\npermissions:\n  {top}\njobs:\n  build:\n{build}    steps:\n      - run: true\n  publish:\n    permissions:\n      contents: write\n    steps:\n      - uses: {RELEASE_ACTION}@v3\n"
        )
    };
    let passing = [
        file("contents: read", ""),
        file("contents: read", "    permissions:\n      contents: read\n"),
    ];
    let failing = [
        (
            file("contents: write", ""),
            "the workflow-level permissions are [\"contents: write\"]",
        ),
        (
            file(
                "contents: read",
                "    permissions:\n      contents: write\n",
            ),
            "the job `build:` may write",
        ),
        (
            file("contents: read", "    permissions: write-all\n"),
            "the job `build:` may write",
        ),
        // A YAML alias carries `publish`'s grant to another job without
        // the word `write`.
        (
            file("contents: read", "    permissions: *w\n").replace(
                "    permissions:\n      contents: write\n",
                "    permissions: &w\n      contents: write\n",
            ),
            "the job `build:` may write",
        ),
    ];
    assert_cases(|w| permission_problems(w, &[]), &passing, &failing);

    for (name, text) in workflow_files()? {
        if name != "release.yml" {
            let problems = other_workflow_problems(&name, &text);
            assert!(problems.is_empty(), "{name}: {problems:?}");
        }
    }
    let other = "on:\n  push:\npermissions:\n  contents: read\njobs:\n  lint:\n    permissions:\n      contents: write\n    steps:\n      - run: true\n";
    let releases = other.replace(
        "      - run: true\n",
        &format!("      - uses: {RELEASE_ACTION}@v3\n"),
    );
    assert_cases(
        |w| other_workflow_problems("again.yml", w),
        &[other.replace("contents: write", "contents: read")],
        &[
            (other.to_owned(), "again.yml: the job `lint:` may write"),
            (
                releases,
                "again.yml: the job `lint:` makes a release; only release.yml's `publish` may",
            ),
        ],
    );

    let sign = sign_update_fixture();
    let upload_writes = "    timeout-minutes: 10\n    permissions:\n      contents: write\n";
    let upload_more = sign.replace(
        upload_writes,
        &format!("{upload_writes}      id-token: write\n"),
    );
    assert_cases(
        |w| other_workflow_problems(SIGN_WORKFLOW_NAME, w),
        std::slice::from_ref(&sign),
        &[
            (
                sign.replace(
                    "    environment: release\n",
                    "    environment: release\n    permissions:\n      contents: write\n",
                ),
                "sign-update.yml: the job `sign:` may write",
            ),
            (
                upload_more.clone(),
                "sign-update.yml: the job `upload:` may write",
            ),
        ],
    );
    assert_cases(
        |w| other_workflow_problems("again.yml", w),
        &[],
        &[(upload_more, "again.yml: the job `upload:` may write")],
    );
    Ok(())
}

/// The jobs of the signing workflow that may write: `check` lists drafts,
/// which GitHub lists only to a token with push access, and `upload`
/// attaches the manifest. Neither holds the key (ADR-0029, section 4).
const SIGN_WRITERS: [&str; 2] = ["check", "upload"];

/// What is wrong with a workflow file other than `release.yml`, each
/// problem prefixed with the file's name: its permissions
/// ([`permission_problems`], with [`SIGN_WRITERS`] for the signing
/// workflow alone), or a job that makes a release (only `release.yml`'s
/// `publish` may, which `permission_problems` would otherwise let write).
fn other_workflow_problems(name: &str, workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let writers: &[&str] = if name == SIGN_WORKFLOW_NAME {
        &SIGN_WRITERS
    } else {
        &[]
    };
    permission_problems(workflow, writers)
        .into_iter()
        .chain(releasing_jobs(&lines).into_iter().map(|(_, job)| {
            format!(
                "the job `{}` makes a release; only release.yml's `publish` may",
                code_of(job[0])
            )
        }))
        .map(|p| format!("{name}: {p}"))
        .collect()
}

/// The quoted strings of the first `<key> = [ … ]` list in `lines`, which
/// may span several lines; empty when there is none.
fn string_list(lines: &[String], key: &str) -> std::collections::BTreeSet<String> {
    let opening = format!("{key} = [");
    let Some(start) = lines
        .iter()
        .position(|l| l.trim_start().starts_with(&opening))
    else {
        return std::collections::BTreeSet::new();
    };
    let mut triples = std::collections::BTreeSet::new();
    for line in &lines[start..] {
        let code = line.split_once('#').map_or(line.as_str(), |(code, _)| code);
        triples.extend(code.split('"').skip(1).step_by(2).map(str::to_owned));
        if code.contains(']') {
            break;
        }
    }
    triples
}

/// cargo-about resolves every target's dependencies unless `about.toml`
/// names the targets, and would then list (and refuse) crates Garim never
/// builds, such as `webpki-root-certs` that `rustls-platform-verifier` pulls
/// for wasm32 only. The licence page and `cargo deny` look at the same
/// targets.
#[test]
fn about_and_deny_resolve_the_same_targets() -> Result<(), Box<dyn std::error::Error>> {
    let deny = string_list(&repo_lines("deny.toml")?, "targets");
    let about = string_list(&repo_lines("about.toml")?, "targets");
    assert!(!deny.is_empty(), "deny.toml names no targets");
    assert_eq!(about, deny, "about.toml's targets differ from deny.toml's");
    Ok(())
}

/// The script that checks a generated licence page (#517).
const LICENCE_CHECK_SCRIPT: &str = "scripts/check_licence_page.py";

/// Each job that makes a licence page, by workflow and job key, with the
/// interpreter its check step runs: `python3` on the Linux and macOS
/// runners, `python` on the Windows ones (setup-python's).
const LICENCE_CHECKERS: [(&str, &str, &str); 4] = [
    (".github/workflows/release.yml", "build", "python3"),
    (".github/workflows/release.yml", "windows-setup", "python"),
    (".github/workflows/release.yml", "macos-dmg", "python3"),
    (".github/workflows/ci.yml", "installer", "python"),
];

/// The keys the check step of a licence page may have.
const CHECK_STEP_KEYS: [&str; 4] = ["name", "if", "working-directory", "run"];

/// The page a step generates: the `-o` value of its `run:` line that
/// holds `cargo about generate`; `None` for any other step.
fn generated_page<'a>(step: &[&'a str]) -> Option<&'a str> {
    step_keys(step)
        .into_iter()
        .filter(|k| k.starts_with("run:") && k.contains("cargo about generate"))
        .find_map(|k| k.split_once(" -o ").map(|(_, page)| page.trim()))
}

/// What is wrong with the step that follows a generate step: its one
/// `run:` must be `expected`, and its `working-directory:` and the keys that
/// can skip it (`if:`, `continue-on-error:`) must equal the generate step's;
/// it has no key but [`CHECK_STEP_KEYS`] (a `shell:` or an `env:` could
/// change what the line runs).
fn check_step_problems(page_step: &[&str], next: &[&str], expected: &str) -> Vec<String> {
    let mut problems: Vec<String> = step_keys(next)
        .into_iter()
        .filter(|k| {
            let name = k.split_once(':').map_or(*k, |(name, _)| name).trim();
            let name = name.trim_matches(['"', '\'']);
            !CHECK_STEP_KEYS.contains(&name)
        })
        .map(|k| format!("the check step has `{k}`"))
        .collect();
    let keyed = |step: &[&str], name: &str| -> Vec<String> {
        step_keys(step)
            .into_iter()
            .filter(|k| k.starts_with(name))
            .map(str::to_owned)
            .collect()
    };
    let skipping = |step: &[&str]| -> Vec<String> {
        step_keys(step)
            .into_iter()
            .filter(|k| skips(k))
            .map(str::to_owned)
            .collect()
    };
    let runs = keyed(next, "run:");
    if runs != [expected] {
        problems.push(format!(
            "the step after the licence page's runs {runs:?}, not `{expected}`"
        ));
    }
    let (page_dir, check_dir) = (
        keyed(page_step, "working-directory:"),
        keyed(next, "working-directory:"),
    );
    if page_dir != check_dir {
        problems.push(format!(
            "the check step's `working-directory:` is {check_dir:?}, the page step's {page_dir:?}"
        ));
    }
    let (page_skips, check_skips) = (skipping(page_step), skipping(next));
    if page_skips != check_skips {
        problems.push(format!(
            "the check step's `if:` and `continue-on-error:` keys are {check_skips:?}, the page step's {page_skips:?}"
        ));
    }
    problems
}

/// What is wrong with how `workflow` checks the licence pages it makes;
/// empty when nothing is. `checkers` maps each job key that makes a page
/// to its interpreter: each such job makes exactly one page, a job not in
/// `checkers` makes none, and the step right after each generate step runs
/// `<interpreter> -B scripts/check_licence_page.py <the page>` under the
/// same `working-directory:`, `if:` and `continue-on-error:` keys (`-B`:
/// no `__pycache__`, which the disk image job's `release.sh` refuses in its
/// checkout).
fn licence_check_step_problems(workflow: &str, checkers: &[(&str, &str)]) -> Vec<String> {
    let workflow = workflow.replace("\r\n", "\n");
    let lines: Vec<&str> = workflow.lines().collect();
    let mut problems = Vec::new();
    let mut makers = Vec::new();
    for (job_indent, job) in workflow_jobs(&lines) {
        let key = job_key(job);
        let steps = job_steps(job, job_indent);
        for (i, step) in steps.iter().enumerate() {
            let Some(page) = generated_page(step) else {
                continue;
            };
            makers.push(key);
            let Some(&(_, python)) = checkers.iter().find(|(k, _)| *k == key) else {
                problems.push(format!(
                    "the job `{key}` makes a licence page and has no interpreter for its check"
                ));
                continue;
            };
            let Some(next) = steps.get(i + 1) else {
                problems.push(format!("{key}: no step follows the licence page's"));
                continue;
            };
            let expected = format!("run: {python} -B {LICENCE_CHECK_SCRIPT} {page}");
            problems.extend(
                check_step_problems(step, next, &expected)
                    .into_iter()
                    .map(|p| format!("{key}: {p}")),
            );
        }
    }
    for (key, _) in checkers {
        let made = makers.iter().filter(|k| *k == key).count();
        if made != 1 {
            problems.push(format!(
                "the job `{key}` makes {made} licence pages, not one"
            ));
        }
    }
    problems
}

/// Every licence page a workflow makes is checked in the job that made it,
/// by the step right after the one that generates it, so a page that lost a
/// crate's notice stops the job that would ship it (#517).
#[test]
fn every_licence_page_is_checked_where_it_is_made() -> Result<(), Box<dyn std::error::Error>> {
    for path in [".github/workflows/release.yml", ".github/workflows/ci.yml"] {
        let checkers: Vec<(&str, &str)> = LICENCE_CHECKERS
            .iter()
            .filter(|(p, _, _)| *p == path)
            .map(|&(_, job, python)| (job, python))
            .collect();
        let real = repo_lines(path)
            .map_err(|e| format!("cannot read {path}: {e}"))?
            .join("\n");
        let problems = licence_check_step_problems(&real, &checkers);
        assert!(problems.is_empty(), "{path}: {problems:?}");
        if path.ends_with("release.yml") {
            // The Windows setup job's check, the only `python -B` one there.
            let planted = real.replace(
                "run: python -B scripts/check_licence_page.py THIRD_PARTY_LICENSES.html",
                "run: python3 -B scripts/check_licence_page.py THIRD_PARTY_LICENSES.html",
            );
            assert_cases(
                |w| licence_check_step_problems(w, &checkers),
                &[],
                &[(
                    planted,
                    "windows-setup: the step after the licence page's runs",
                )],
            );
        }
    }

    let checkers = [("build", "python3"), ("win", "python")];
    let page =
        "      - name: page\n        run: cargo about generate --fail about.hbs -o out.html\n";
    let check =
        "      - name: notices\n        run: python3 -B scripts/check_licence_page.py out.html\n";
    let win_page = "      - name: page\n        working-directory: ${{ github.workspace }}\n        if: matrix.x\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n";
    let win_check = "      - name: notices\n        if: matrix.x\n        working-directory: ${{ github.workspace }}\n        run: python -B scripts/check_licence_page.py THIRD_PARTY_LICENSES.html\n";
    let jobs = |build: &str, win: &str| {
        format!("jobs:\n  build:\n    steps:\n{build}      - run: true\n  win:\n    steps:\n{win}")
    };
    let build = format!("{page}{check}");
    let win = format!("{win_page}{win_check}");
    let good = jobs(&build, &win);
    let wrong_build_run = "build: the step after the licence page's runs";
    let wrong_win_run = "win: the step after the licence page's runs";
    let build_skips = "build: the check step's `if:` and `continue-on-error:` keys";
    let failing = [
        // No check step: the next one is `- run: true`.
        (jobs(page, &win), wrong_build_run),
        // The check two steps below.
        (
            jobs(&format!("{page}      - run: echo\n{check}"), &win),
            wrong_build_run,
        ),
        (
            good.replace(
                "check_licence_page.py out.html",
                "check_licence_page.py other.html",
            ),
            wrong_build_run,
        ),
        (good.replace("python3 -B", "python3"), wrong_build_run),
        (good.replace("python -B", "python3 -B"), wrong_win_run),
        (
            jobs(&format!("{build}        if: always()\n"), &win),
            build_skips,
        ),
        (
            jobs(&format!("{build}        continue-on-error: true\n"), &win),
            build_skips,
        ),
        (
            jobs(
                &build,
                &format!(
                    "{win_page}{}",
                    win_check.replace("        working-directory: ${{ github.workspace }}\n", "")
                ),
            ),
            "win: the check step's `working-directory:`",
        ),
        (
            jobs(
                &build,
                &format!(
                    "{win_page}{}",
                    win_check.replace("        if: matrix.x\n", "")
                ),
            ),
            "win: the check step's `if:` and `continue-on-error:` keys",
        ),
        (
            jobs(&build, win_page),
            "win: no step follows the licence page's",
        ),
        (
            jobs(&format!("{build}        shell: bash\n"), &win),
            "build: the check step has `shell: bash`",
        ),
        (
            jobs(&format!("{build}        env:\n          X: y\n"), &win),
            "build: the check step has `env:`",
        ),
        (
            jobs(&format!("{build}{build}"), &win),
            "the job `build` makes 2 licence pages, not one",
        ),
        (
            good.replace("  win:", "  other:"),
            "the job `other` makes a licence page and has no interpreter",
        ),
        (
            good.replace("  win:", "  other:"),
            "the job `win` makes 0 licence pages, not one",
        ),
    ];
    // A Windows checkout reads the workflow with CRLF.
    let crlf = good.replace('\n', "\r\n");
    assert_eq!(
        licence_check_step_problems(&crlf, &checkers),
        Vec::<String>::new()
    );
    assert_cases(
        |w| licence_check_step_problems(w, &checkers),
        &[good],
        &failing,
    );
    Ok(())
}

/// The `run:` key of the step that watches the lock's packages for NOTICE
/// files (#976), and that of the step that runs the watch's unit tests.
const NOTICE_WATCH_RUN: &str = "run: python3 -B scripts/check_notice_files.py";
const NOTICE_TESTS_RUN: &str =
    r#"run: '"${{ steps.py39.outputs.python-path }}" -B scripts/test_check_notice_files.py'"#;

/// What in `ci.yml` would let the notice watch be skipped or fail unseen;
/// empty when nothing would. Exactly one step runs
/// `scripts/check_notice_files.py`: it is in the job `fmt`, its keys are
/// only `name` and `run`, each on one line, and its `run:` is exactly
/// [`NOTICE_WATCH_RUN`]. The job `fmt` has no job-level `if:`,
/// `continue-on-error:`, `needs:` (so the `changes` job cannot skip it),
/// `strategy:` or `defaults:` (whose shell could make the step pass), and
/// `ci-ok` needs it.
/// Exactly one step runs `scripts/test_check_notice_files.py`: it is in
/// `model-licenses`, its `run:` is exactly [`NOTICE_TESTS_RUN`], and it has
/// no key that [`skips`] it.
fn notice_watch_problems(ci: &str) -> Vec<String> {
    let ci = ci.replace("\r\n", "\n");
    let lines: Vec<&str> = ci.lines().collect();
    let key_name = |k: &str| {
        let name = k.split_once(':').map_or(k, |(name, _)| name).trim();
        name.trim_matches(['"', '\'']).to_owned()
    };
    let mut watches = Vec::new();
    let mut tests = Vec::new();
    for (job_indent, job) in workflow_jobs(&lines) {
        for step in job_steps(job, job_indent) {
            let keys = step_keys(step);
            let runs = |script: &str| {
                keys.iter()
                    .any(|&k| key_name(k) == "run" && k.contains(script))
            };
            if runs("scripts/check_notice_files.py") {
                let code_lines = step.iter().filter(|l| is_code(l)).count();
                watches.push((job_key(job), keys.clone(), code_lines));
            }
            if runs("scripts/test_check_notice_files.py") {
                tests.push((job_key(job), keys.clone()));
            }
        }
    }
    let mut problems = Vec::new();
    match watches.as_slice() {
        [(job, keys, code_lines)] => {
            if *job != "fmt" {
                problems.push(format!("the notice watch is in the job `{job}`, not `fmt`"));
            }
            // A deeper line would be joined to the plain value above it.
            if *code_lines != keys.len() {
                problems.push(format!(
                    "the notice watch's step has {code_lines} code lines, not one per key"
                ));
            }
            for &key in keys {
                let name = key_name(key);
                if name != "name" && name != "run" {
                    problems.push(format!("the notice watch's step has `{key}`"));
                } else if name == "run" && key != NOTICE_WATCH_RUN {
                    problems.push(format!(
                        "the notice watch runs `{key}`, not `{NOTICE_WATCH_RUN}`"
                    ));
                }
            }
        }
        _ => problems.push(format!(
            "{} steps run scripts/check_notice_files.py, not one",
            watches.len()
        )),
    }
    match job_by_key(&lines, "fmt") {
        Some((at, job)) => {
            for key in keys_at(job, at + 2) {
                let name = key_name(key);
                if skips(key) || ["needs", "strategy", "defaults"].contains(&name.as_str()) {
                    problems.push(format!("the job `fmt` has `{key}`"));
                }
            }
        }
        None => problems.push("no job `fmt`".to_owned()),
    }
    match job_by_key(&lines, "ci-ok") {
        Some((at, job)) => match job_needs(job, at) {
            Some(needs) if needs.contains(&"fmt") => {}
            needs => problems.push(format!("`ci-ok` needs {needs:?}, without `fmt`")),
        },
        None => problems.push("no job `ci-ok`".to_owned()),
    }
    match tests.as_slice() {
        [(job, keys)] => {
            if *job != "model-licenses" {
                problems.push(format!(
                    "the notice tests are in the job `{job}`, not `model-licenses`"
                ));
            }
            for &key in keys {
                if skips(key) {
                    problems.push(format!("the notice tests' step has `{key}`"));
                } else if key_name(key) == "run" && key != NOTICE_TESTS_RUN {
                    problems.push(format!(
                        "the notice tests run `{key}`, not `{NOTICE_TESTS_RUN}`"
                    ));
                }
            }
        }
        _ => problems.push(format!(
            "{} steps run scripts/test_check_notice_files.py, not one",
            tests.len()
        )),
    }
    problems
}

/// The NOTICE watch over the lock's packages (#976) runs on every pull
/// request and every push to main, in a job `ci-ok` needs and nothing can
/// skip, and its unit tests run on the oldest Python it supports.
#[test]
fn the_notice_watch_runs_where_no_run_skips_it() -> Result<(), Box<dyn std::error::Error>> {
    let real = repo_lines(".github/workflows/ci.yml")?.join("\n");
    let problems = notice_watch_problems(&real);
    assert!(problems.is_empty(), "ci.yml: {problems:?}");

    let watch = "      - name: notice files of the lock's packages\n        run: python3 -B scripts/check_notice_files.py\n";
    let tests = r#"      - name: check_notice_files.py tests on Python 3.9
        run: '"${{ steps.py39.outputs.python-path }}" -B scripts/test_check_notice_files.py'
"#;
    let ci = |fmt_extra: &str, fmt_steps: &str, licence_steps: &str, needs: &str| {
        format!(
            "jobs:\n  changes:\n    steps:\n      - run: true\n  fmt:\n    name: rustfmt\n{fmt_extra}    steps:\n      - run: cargo fmt --all --check\n{fmt_steps}  model-licenses:\n    steps:\n      - run: true\n{licence_steps}  ci-ok:\n    needs: {needs}\n    steps:\n      - run: true\n"
        )
    };
    let needs = "[changes, fmt, model-licenses]";
    let good = ci("", watch, tests, needs);
    let watch_or_true = watch.replace("check_notice_files.py\n", "check_notice_files.py || true\n");
    let tests_or_true = tests.replace(
        "test_check_notice_files.py'",
        "test_check_notice_files.py || true'",
    );
    let failing = [
        (
            ci("", "", &format!("{tests}{watch}"), needs),
            "the notice watch is in the job `model-licenses`, not `fmt`",
        ),
        (
            ci("", &format!("{watch}        if: always()\n"), tests, needs),
            "the notice watch's step has `if: always()`",
        ),
        (
            ci(
                "",
                &format!("{watch}        continue-on-error: true\n"),
                tests,
                needs,
            ),
            "the notice watch's step has `continue-on-error: true`",
        ),
        (
            ci("", &watch_or_true, tests, needs),
            "the notice watch runs `run: python3 -B scripts/check_notice_files.py || true`",
        ),
        (
            ci("    needs: changes\n", watch, tests, needs),
            "the job `fmt` has `needs: changes`",
        ),
        (
            ci(
                "    strategy:\n      matrix:\n        os: [a, b]\n",
                watch,
                tests,
                needs,
            ),
            "the job `fmt` has `strategy:`",
        ),
        (
            ci("    continue-on-error: true\n", watch, tests, needs),
            "the job `fmt` has `continue-on-error: true`",
        ),
        (
            ci("    if: false\n", watch, tests, needs),
            "the job `fmt` has `if: false`",
        ),
        (
            ci("", watch, tests, "[changes, model-licenses]"),
            "`ci-ok` needs Some([\"changes\", \"model-licenses\"]), without `fmt`",
        ),
        (
            ci("", &format!("{watch}{watch}"), tests, needs),
            "2 steps run scripts/check_notice_files.py, not one",
        ),
        (
            ci("", watch, "", needs),
            "0 steps run scripts/test_check_notice_files.py, not one",
        ),
        (
            ci("", &format!("{watch}{tests}"), "", needs),
            "the notice tests are in the job `fmt`, not `model-licenses`",
        ),
        (
            ci("", watch, &tests_or_true, needs),
            "the notice tests run `run: '\"${{ steps.py39.outputs.python-path }}\" -B scripts/test_check_notice_files.py || true'`",
        ),
        (
            ci(
                "",
                watch,
                &format!("{tests}        continue-on-error: true\n"),
                needs,
            ),
            "the notice tests' step has `continue-on-error: true`",
        ),
        // YAML joins a deeper line to a plain `run:` value.
        (
            ci(
                "",
                &watch.replace(
                    "check_notice_files.py\n",
                    "check_notice_files.py\n          || true\n",
                ),
                tests,
                needs,
            ),
            "the notice watch's step has 3 code lines, not one per key",
        ),
        // The same continuation under a step with no `name:`.
        (
            ci(
                "",
                "      - run: python3 -B scripts/check_notice_files.py\n          || true\n",
                tests,
                needs,
            ),
            "the notice watch's step has 2 code lines, not one per key",
        ),
        // Inside the single quotes a continuation leaves the `run:` line
        // without its closing quote, so the exact match refuses it.
        (
            ci(
                "",
                watch,
                &tests.replace(
                    "test_check_notice_files.py'\n",
                    "test_check_notice_files.py\n          || true'\n",
                ),
                needs,
            ),
            "the notice tests run `run: '\"${{ steps.py39.outputs.python-path }}\" -B scripts/test_check_notice_files.py`",
        ),
        (
            ci(
                "    defaults:\n      run:\n        shell: bash -c 'true' {0}\n",
                watch,
                tests,
                needs,
            ),
            "the job `fmt` has `defaults:`",
        ),
    ];
    // `assert_cases` runs each case as written and with CRLF.
    assert_cases(notice_watch_problems, &[good], &failing);
    Ok(())
}

/// The cargo-about version every workflow pins and the one the licence
/// check's hashes were derived for: `cargo-about@` occurs exactly four
/// times over the given workflows, each as the whole line `tool:
/// cargo-about@<v>`, and `<v>` is the value of the script's one unindented
/// `CARGO_ABOUT_VERSION = "<v>"` line.
fn cargo_about_pin_problems(workflows: &[&str], script: &str) -> Vec<String> {
    let script = script.replace("\r\n", "\n");
    let versions: Vec<&str> = script
        .lines()
        .filter_map(|l| l.strip_prefix("CARGO_ABOUT_VERSION = "))
        .collect();
    let [version] = versions[..] else {
        return vec![format!(
            "the script has {} lines starting `CARGO_ABOUT_VERSION = `, not one",
            versions.len()
        )];
    };
    let version = version.trim_end();
    let Some(version) = version.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
        return vec![format!(
            "the script's CARGO_ABOUT_VERSION is `{version}`, not a quoted string"
        )];
    };
    let pin = format!("tool: cargo-about@{version}");
    let mut problems = Vec::new();
    let mut count = 0;
    for workflow in workflows {
        for line in workflow.replace("\r\n", "\n").lines() {
            let here = line.matches("cargo-about@").count();
            count += here;
            if here > 0 && line.trim() != pin {
                problems.push(format!("`{}` is not `{pin}`", line.trim()));
            }
        }
    }
    if count != 4 {
        problems.push(format!("`cargo-about@` occurs {count} times, not 4"));
    }
    problems
}

/// The licence check's standard-text hashes hold for one cargo-about
/// version (through the `spdx` crate it is built with), so a bump of the
/// tool in any workflow fails here until the hashes are derived again.
#[test]
fn the_cargo_about_pins_match_the_licence_check() -> Result<(), Box<dyn std::error::Error>> {
    let release = repo_lines(".github/workflows/release.yml")?.join("\n");
    let ci = repo_lines(".github/workflows/ci.yml")?.join("\n");
    let script = repo_lines(LICENCE_CHECK_SCRIPT)?.join("\n");
    let problems = cargo_about_pin_problems(&[&release, &ci], &script);
    assert!(problems.is_empty(), "{problems:?}");

    let script = "import sys\nCARGO_ABOUT_VERSION = \"0.9.3\"\n";
    let pin = "      with:\n        tool: cargo-about@0.9.3\n";
    let three = format!("{pin}{pin}{pin}");
    let check = |w: &str| {
        let (a, b) = w.split_once("---").unwrap_or((w, ""));
        cargo_about_pin_problems(&[a, b], script)
    };
    let good = format!("{three}---\n{pin}");
    let failing = [
        (
            good.replacen("@0.9.3", "@0.9.4", 1),
            "`tool: cargo-about@0.9.4` is not `tool: cargo-about@0.9.3`",
        ),
        (format!("{good}{pin}"), "occurs 5 times, not 4"),
        (format!("{three}---\n"), "occurs 3 times, not 4"),
        (
            good.replacen(
                "tool: cargo-about@0.9.3",
                "tool: cargo-about@0.9.3 # cargo-about@0.9.3",
                1,
            ),
            "occurs 5 times",
        ),
        (
            good.replacen(
                "tool: cargo-about@0.9.3",
                "run: cargo install cargo-about@0.9.3",
                1,
            ),
            "is not `tool: cargo-about@0.9.3`",
        ),
    ];
    // Workflows and script as a Windows checkout reads them, with CRLF.
    let (crlf_good, crlf_script) = (good.replace('\n', "\r\n"), script.replace('\n', "\r\n"));
    let (a, b) = crlf_good
        .split_once("---")
        .unwrap_or((crlf_good.as_str(), ""));
    assert_eq!(
        cargo_about_pin_problems(&[a, b], &crlf_script),
        Vec::<String>::new()
    );
    assert_cases(check, &[good], &failing);

    let four = format!("{three}{pin}");
    for (script, expected) in [
        // Indented: not the constant's line.
        (
            "    CARGO_ABOUT_VERSION = \"0.9.3\"\n",
            "0 lines starting `CARGO_ABOUT_VERSION = `",
        ),
        (
            "CARGO_ABOUT_VERSION = \"0.9.3\"\nCARGO_ABOUT_VERSION = \"0.9.3\"\n",
            "2 lines starting",
        ),
        ("CARGO_ABOUT_VERSION = '0.9.3'\n", "not a quoted string"),
    ] {
        assert_cases(
            |w| cargo_about_pin_problems(&[w], script),
            &[],
            &[(four.clone(), expected)],
        );
    }
    Ok(())
}

/// The ids of the Python constant `name` in `script`: the first quoted
/// string of each line between the unindented line `<name> = (` or
/// `<name> = {` and the next line that is `)` or `}`; the script writes one
/// id per line. `None` when the constant is not there in that form; a line
/// with more than one quoted string before its first `:` (a tuple line has
/// none) is an error.
fn python_id_lines(
    script: &[&str],
    name: &str,
) -> Option<Result<std::collections::BTreeSet<String>, String>> {
    let start = script.iter().position(|l| {
        let l = l.trim_end();
        l == format!("{name} = (") || l == format!("{name} = {{")
    })?;
    let rest = &script[start + 1..];
    let end = rest
        .iter()
        .position(|l| matches!(l.trim_end(), ")" | "}"))?;
    let mut ids = std::collections::BTreeSet::new();
    for line in rest[..end].iter().map(|l| l.trim()) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let before = line.split_once(':').map_or(line, |(key, _)| key);
        // The quoted strings sit between the odd and even `"`.
        let quoted: Vec<&str> = before.split('"').skip(1).step_by(2).collect();
        if quoted.len() > 1 {
            return Some(Err(format!(
                "a line of {name} holds more than one id: `{line}`"
            )));
        }
        ids.insert(quoted.first().copied().unwrap_or(line).to_owned());
    }
    Some(Ok(ids))
}

/// What is wrong with how the licence check places `about.toml`'s
/// accepted licences; empty when nothing is. The ids of `accepted`, less
/// those with ` WITH ` (cargo-about files such crates under the bare
/// licence), equal the union of the script's `CHECKED_IDS` and
/// `UNCHECKED_IDS`, and the two are disjoint.
fn licence_table_problems(about: &str, script: &str) -> Vec<String> {
    let about: Vec<String> = about
        .replace("\r\n", "\n")
        .lines()
        .map(str::to_owned)
        .collect();
    let script = script.replace("\r\n", "\n");
    let script: Vec<&str> = script.lines().collect();
    let accepted: std::collections::BTreeSet<String> = string_list(&about, "accepted")
        .into_iter()
        .filter(|id| !id.contains(" WITH "))
        .collect();
    let (Some(checked), Some(unchecked)) = (
        python_id_lines(&script, "CHECKED_IDS"),
        python_id_lines(&script, "UNCHECKED_IDS"),
    ) else {
        return vec!["the script lacks CHECKED_IDS or UNCHECKED_IDS, one id per line".to_owned()];
    };
    let (checked, unchecked) = match (checked, unchecked) {
        (Ok(c), Ok(u)) => (c, u),
        (c, u) => return [c.err(), u.err()].into_iter().flatten().collect(),
    };
    let mut problems = Vec::new();
    let both: Vec<_> = checked.intersection(&unchecked).collect();
    if !both.is_empty() {
        problems.push(format!("in both tables: {both:?}"));
    }
    let placed: std::collections::BTreeSet<String> = checked.union(&unchecked).cloned().collect();
    let unplaced: Vec<_> = accepted.difference(&placed).collect();
    if !unplaced.is_empty() {
        problems.push(format!("accepted but in neither table: {unplaced:?}"));
    }
    let unaccepted: Vec<_> = placed.difference(&accepted).collect();
    if !unaccepted.is_empty() {
        problems.push(format!("in a table but not accepted: {unaccepted:?}"));
    }
    problems
}

/// Every licence `about.toml` accepts is placed by the licence check: in
/// `CHECKED_IDS` (its standard text has no line for the project's own
/// notice, so a crate under it must bring its own file) or in
/// `UNCHECKED_IDS` (the standard text is all there is), never both, and no
/// id the page cannot hold is in either (#517).
#[test]
fn the_licence_check_places_every_accepted_licence() -> Result<(), Box<dyn std::error::Error>> {
    let about = repo_lines("about.toml")?.join("\n");
    let script = repo_lines(LICENCE_CHECK_SCRIPT)?.join("\n");
    let problems = licence_table_problems(&about, &script);
    assert!(problems.is_empty(), "{problems:?}");

    let about = "accepted = [\n  \"MIT\", \"Apache-2.0\",\n  \"Apache-2.0 WITH LLVM-exception\", # a comment \"X\"\n]\nworkarounds = [\"ring\"]\n";
    let script = "CHECKED_IDS = (\n    \"MIT\",\n)\nUNCHECKED_IDS = {\n    # Apache's text has no notice line.\n    \"Apache-2.0\": \"no per-crate line\",\n}\n";
    let failing = [
        (
            script.replace("    \"MIT\",\n", ""),
            "accepted but in neither table: [\"MIT\"]",
        ),
        (
            script.replace("    \"MIT\",\n", "    \"MIT\",\n    \"ISC\",\n"),
            "in a table but not accepted: [\"ISC\"]",
        ),
        (
            script.replace("    # Apache", "    \"MIT\": \"x\",\n    # Apache"),
            "in both tables: [\"MIT\"]",
        ),
        (
            script.replace(
                "CHECKED_IDS = (\n    \"MIT\",\n)",
                "CHECKED_IDS = (\"MIT\",)",
            ),
            "lacks CHECKED_IDS or UNCHECKED_IDS",
        ),
        (
            script.replace("UNCHECKED_IDS = {", "UNCHECKED_IDS: dict = {"),
            "lacks CHECKED_IDS or UNCHECKED_IDS",
        ),
        (
            script.replace("    \"MIT\",\n", "    \"MIT\", \"ISC\",\n"),
            "holds more than one id: `\"MIT\", \"ISC\",`",
        ),
        (
            script.replace("    \"Apache-2.0\":", "    \"MIT\" \"Apache-2.0\":"),
            "holds more than one id: `\"MIT\" \"Apache-2.0\": ",
        ),
    ];
    // Both files as a Windows checkout reads them, with CRLF.
    assert_eq!(
        licence_table_problems(&about.replace('\n', "\r\n"), &script.replace('\n', "\r\n")),
        Vec::<String>::new()
    );
    assert_cases(
        |s| licence_table_problems(about, s),
        &[script.to_owned()],
        &failing,
    );
    assert_cases(
        |a| licence_table_problems(a, script),
        &[],
        &[(
            about.replace("\"Apache-2.0\",", "\"Apache-2.0\", \"Zlib\","),
            "accepted but in neither table: [\"Zlib\"]",
        )],
    );
    Ok(())
}

/// The `.rs` files under `crates/<dir>`, as paths relative to `crates/`
/// with `/` separators, each with its text.
fn crate_sources(dir: &str) -> Result<Vec<(String, String)>, Box<dyn std::error::Error>> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&crates.join(dir), &[], &mut files)?;
    let mut sources = Vec::new();
    for file in files {
        let relative = file
            .strip_prefix(&crates)?
            .to_string_lossy()
            .replace('\\', "/");
        sources.push((relative, std::fs::read_to_string(&file)?));
    }
    Ok(sources)
}

/// The update check's crates (ADR-0026).
const UPDATER_CRATES: [&str; 5] = [
    "ureq",
    "rustls",
    "rustls-platform-verifier",
    "ring",
    "minisign-verify",
];

/// The crates of [`UPDATER_CRATES`] (and `toml`) that a manifest's text
/// names as a dependency, comments aside and with spaces and quotes
/// dropped: a key that is the name followed by `=` or `.`; a table header
/// ending in `.<name>]` (`[dependencies.ureq]`); or a renamed dependency's
/// `package = "<name>"`. CRLF reads as LF.
fn named_crates(manifest: &str) -> Vec<&'static str> {
    let text = manifest.replace("\r\n", "\n");
    let names = UPDATER_CRATES.iter().chain(&["toml"]);
    names
        .filter(|name| {
            text.lines().any(|line| {
                // Spaces and both kinds of quotes dropped: `"ureq" = 3`,
                // `[ dependencies."ureq" ]` and `package = 'ureq'` read alike.
                let code = line.split('#').next().unwrap_or_default();
                let flat: String = code
                    .chars()
                    .filter(|c| !matches!(c, ' ' | '\t' | '"' | '\''))
                    .collect();
                let key = flat
                    .strip_prefix(**name)
                    .is_some_and(|rest| rest.starts_with(['=', '.']));
                let table = flat.starts_with('[') && flat.ends_with(&format!(".{name}]"));
                let renamed = flat
                    .match_indices(&format!("package={name}"))
                    .any(|(at, m)| {
                        !flat[at + m.len()..].starts_with(|c: char| {
                            c.is_ascii_alphanumeric() || c == '-' || c == '_'
                        })
                    });
                key || table || renamed
            })
        })
        .copied()
        .collect()
}

/// The manifests of the workspace's members (the root `Cargo.toml`'s
/// `members`, a trailing `/*` expanded to the directories that hold one).
fn member_manifests(root: &Path) -> Result<Vec<PathBuf>, Box<dyn std::error::Error>> {
    let mut manifests = Vec::new();
    for member in string_list(&repo_lines("Cargo.toml")?, "members") {
        if let Some(parent) = member.strip_suffix("/*") {
            for entry in std::fs::read_dir(root.join(parent))? {
                let manifest = entry?.path().join("Cargo.toml");
                if manifest.exists() {
                    manifests.push(manifest);
                }
            }
        } else {
            manifests.push(root.join(member).join("Cargo.toml"));
        }
    }
    Ok(manifests)
}

/// Only the root manifest and `garim-app`'s name the updater's crates; the
/// fuzz crate may name `minisign-verify` (and `toml`), which its
/// `update_manifest` target needs (ADR-0026).
#[test]
fn only_garim_app_and_the_fuzz_crate_name_the_updaters_crates()
-> Result<(), Box<dyn std::error::Error>> {
    for name in UPDATER_CRATES {
        for text in [
            format!("{name} = \"3\"\n"),
            format!("{name}.workspace = true\r\n"),
            format!("[dependencies.{name}]\nversion = \"3\"\n"),
            format!("[target.'cfg(windows)'.dependencies.{name}]\r\nworkspace = true\r\n"),
            format!("http = {{ package = \"{name}\", version = \"3\" }}\n"),
            format!("[dependencies.http]\npackage=\"{name}\"\n"),
            format!("\"{name}\" = \"3\"\n"),
            format!("http = {{ package = '{name}' }}\r\n"),
            format!("[dependencies.\"{name}\"]\nversion = \"3\"\n"),
            format!("[ dependencies.{name} ]\nversion = \"3\"\n"),
        ] {
            assert_eq!(named_crates(&text), [name], "{text:?}");
        }
    }
    assert!(named_crates("ureqx = \"1\"\n# ureq = \"3\"\ntomlx = 1\n").is_empty());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut manifests = member_manifests(&root)?;
    for member in [
        "crates/garim-core/Cargo.toml",
        "platform/linux/garim-camera-helper/Cargo.toml",
    ] {
        assert!(manifests.iter().any(|m| m.ends_with(member)), "{member}");
    }
    manifests.retain(|m| !m.ends_with("crates/garim-app/Cargo.toml"));
    manifests.push(root.join("fuzz/Cargo.toml"));
    for manifest in manifests {
        let fuzz = manifest.ends_with("fuzz/Cargo.toml");
        let found: Vec<&str> = named_crates(&std::fs::read_to_string(&manifest)?)
            .into_iter()
            .filter(|name| *name != "toml" && !(fuzz && *name == "minisign-verify"))
            .collect();
        assert!(
            found.is_empty(),
            "{} names the updater's crates: {found:?}",
            manifest.display()
        );
    }
    Ok(())
}

/// The product lines of `garim-app`'s `text` at `path` (relative to
/// `crates/`) that name the HTTP client or TLS where they may not: only
/// `updater/fetch.rs` and the updater's tests may; `updater/mod.rs` and
/// `updater/redirect.rs` may name `ureq::http::Uri` and nothing else of it.
/// The quoted log target names `"ureq"`, `"ureq_proto"`, `"rustls"` and
/// `"rustls_platform_verifier"` are not read; everything else is.
fn http_client_violations(path: &str, text: &str) -> Vec<String> {
    let free = path == "garim-app/src/updater/fetch.rs"
        || path.starts_with("garim-app/src/updater/tests/");
    let uri_only = [
        "garim-app/src/updater/mod.rs",
        "garim-app/src/updater/redirect.rs",
    ]
    .contains(&path);
    if free {
        return Vec::new();
    }
    product_lines(text)
        .into_iter()
        .filter(|line| {
            let line = if uri_only {
                line.replace("ureq::http::Uri", "")
            } else {
                line.clone()
            };
            // The log target names `updater::QUIET_LOG_TARGETS` lists, as
            // quoted strings, do not name the crates; the rest of the line
            // is read.
            let code = [
                "\"ureq_proto\"",
                "\"ureq\"",
                "\"rustls_platform_verifier\"",
                "\"rustls\"",
            ]
            .iter()
            .fold(line, |code, quoted| code.replace(quoted, ""));
            code.contains("ureq") || code.contains("rustls")
        })
        .map(|line| format!("{path}: {line}"))
        .collect()
}

/// No file of `garim-app` but the updater's fetch names `ureq` or `rustls`
/// (ADR-0026, "One module"), and the fetch sets no proxy.
#[test]
fn only_the_updaters_fetch_names_the_http_client() -> Result<(), Box<dyn std::error::Error>> {
    for (path, line, caught) in [
        ("garim-app/src/start.rs", "let a = ureq::agent();", true),
        ("garim-app/src/updater/mod.rs", "use ureq::Agent;", true),
        (
            "garim-app/src/updater/mod.rs",
            "use ureq::http::Uri;",
            false,
        ),
        (
            "garim-app/src/updater/redirect.rs",
            "rustls::crypto::ring::default_provider();",
            true,
        ),
        ("garim-app/src/updater/fetch.rs", "use ureq::Agent;", false),
        (
            "garim-app/src/updater/tests/wire.rs",
            "use ureq::Agent;",
            false,
        ),
        (
            "garim-app/src/start.rs",
            "// ureq is named in a comment",
            false,
        ),
        (
            "garim-app/src/window/about.rs",
            "if c == '\"' { ureq::get(u) }",
            true,
        ),
        (
            "garim-app/src/window/about.rs",
            "end\"; let a = ureq::agent();",
            true,
        ),
        (
            "garim-app/src/updater/mod.rs",
            "pub const Q: &[&str] = &[\"ureq\", \"ureq_proto\", \"rustls\", \"rustls_platform_verifier\"];",
            false,
        ),
    ] {
        for text in [format!("{line}\n"), format!("{line}\r\n")] {
            assert_eq!(
                !http_client_violations(path, &text).is_empty(),
                caught,
                "{path}: {text:?}"
            );
        }
    }
    let mut found = Vec::new();
    let mut fetch = None;
    for (path, text) in crate_sources("garim-app")? {
        found.extend(http_client_violations(&path, &text));
        if path == "garim-app/src/updater/fetch.rs" {
            fetch = Some(text);
        }
    }
    assert!(
        found.is_empty(),
        "the HTTP client named outside the fetch: {found:?}"
    );
    assert!(
        fetch.is_some_and(|text| text.contains(".proxy(None)")),
        "updater/fetch.rs does not set `.proxy(None)`"
    );
    Ok(())
}

/// Where the two product lines that start an update check live: the press
/// of the About page's button and the logic pass's scheduled ask.
const THE_ASKS: &str = "garim-app/src/window/app.rs";

/// What starts, or could start, an update check outside `updater`, read
/// from `sources` (paths relative to `crates/`), as `path: line`: every
/// product line naming `Trigger::Press` or `Trigger::Schedule`, every
/// invocation of the window's seam `ask_update` (`ask_update)(` or
/// `.ask_update(`), every `UpdateHandle::check(`, every `.check(` on a line
/// naming `Trigger` or `updater`, and every call of the examples' seams
/// `answering(` and `answering_newer(` outside `examples/` (their
/// definitions aside). Test files ([`is_test_module_file`]) and `updater`
/// itself are not read.
fn update_check_starts(sources: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text) in sources {
        if path.starts_with("garim-app/src/updater/") || is_test_module_file(path) {
            continue;
        }
        let example = path.starts_with("garim-app/examples/");
        for line in product_lines(text) {
            let answering = ["answering(", "answering_newer("]
                .iter()
                .any(|name| line.contains(name) && !line.contains(&format!("fn {name}")));
            if line.contains("Trigger::Press")
                || line.contains("Trigger::Schedule")
                || line.contains("ask_update)(")
                || line.contains(".ask_update(")
                || line.contains("UpdateHandle::check(")
                || (line.contains(".check(")
                    && (line.contains("Trigger") || line.contains("updater")))
                || (answering && !example)
            {
                found.push(format!("{path}: {line}"));
            }
        }
    }
    found
}

/// Exactly two product lines outside `updater` start an update check, both
/// in [`THE_ASKS`], each naming its `Trigger` variant and invoking the
/// window's seam on that one line: the press of the About page's button
/// (`Trigger::Press`, ADR-0026) and the logic pass's ask when the schedule
/// says a check is due (`Trigger::Schedule`, ADR-0029). Two, because a
/// check has those two causes and no other; a third line would be a cause
/// nobody decided. The seam's forwarder to the handle takes the trigger
/// and the setting as untyped parameters (`move |trigger, setting_on|
/// asker.check(trigger, setting_on)`), so it names neither a variant nor
/// the seam. A net for slips, by text: a trigger made on another line and
/// handed to a renamed handle is not caught. The real gate is
/// `updater::may_check`, the one function every check passes: a press
/// always may; a scheduled check only when this system offers the
/// automatic check (`platform::auto_update`: macOS only), the setting
/// 자동 업데이트 is on as it stands at the ask, and the check of Garim's own
/// signature at start has passed (`SelfVerdict::Passed`).
#[test]
fn two_product_lines_start_an_update_check() -> Result<(), Box<dyn std::error::Error>> {
    let schedule = "if (self.updates.ask_update)(Trigger::Schedule, on) == Asked::Started {";
    let press = "(self.updates.ask_update)(Trigger::Press, self.auto_on());";
    let planted = |path: &str, text: &str| {
        let sources = vec![
            (THE_ASKS.to_owned(), format!("{schedule}\n{press}\n")),
            (path.to_owned(), text.to_owned()),
        ];
        update_check_starts(&sources).len()
    };
    let caught = [
        ("garim-app/src/window/about_view.rs", "x(Trigger::Press);\n"),
        (
            "garim-app/src/window/about_view.rs",
            "x(Trigger::Schedule);\r\n",
        ),
        (
            "garim-app/src/window/app.rs",
            "ask_update: Box::new(move |_, on| asker.check(Trigger::Schedule, on)),\n",
        ),
        (
            "garim-app/src/window/about_view.rs",
            "(seam.ask_update)(t);\r\n",
        ),
        (
            "garim-app/src/window/about_view.rs",
            "self.updates.ask_update(t);\n",
        ),
        (
            "garim-app/src/window/about_view.rs",
            "UpdateHandle::check(&h, t);\n",
        ),
        (
            "garim-app/src/main.rs",
            "handle.check(updater::Trigger::Press);\n",
        ),
        (
            "garim-app/src/main.rs",
            "let s = UpdateSeam::answering(a);\n",
        ),
        (
            "garim-app/src/main.rs",
            "let s = UpdateSeam::answering_newer(v, d);\n",
        ),
        ("garim-app/examples/fake_video.rs", "x(Trigger::Press);\n"),
        (
            "garim-app/examples/fake_video.rs",
            "x(Trigger::Schedule);\n",
        ),
    ];
    for (path, text) in caught {
        assert_eq!(planted(path, text), 3, "not caught: {path}: {text}");
    }
    let skipped = [
        ("garim-app/src/window/app/tests.rs", "x(Trigger::Press);\n"),
        (
            "garim-app/src/window/app/tests.rs",
            "x(Trigger::Schedule);\n",
        ),
        (
            "garim-app/src/updater/mod.rs",
            "handle.check(Trigger::Press);\n",
        ),
        (
            "garim-app/src/updater/mod.rs",
            "Trigger::Schedule => automatic.offered,\n",
        ),
        (
            "garim-app/examples/fake_video.rs",
            "UpdateSeam::answering(a)\n",
        ),
        (
            "garim-app/examples/fake_video.rs",
            "UpdateSeam::answering_newer(v, d)\n",
        ),
        (
            "garim-app/src/window/app.rs",
            "pub fn answering(a: S) -> S {\n",
        ),
        (
            "garim-app/src/window/app.rs",
            "pub fn answering_newer(v: &str, d: &str) -> Option<S> {\n",
        ),
        (
            "garim-app/src/window/app.rs",
            "ask_update: Box::new(move |trigger, setting_on| asker.check(trigger, setting_on)),\n",
        ),
    ];
    for (path, text) in skipped {
        assert_eq!(planted(path, text), 2, "counted: {path}: {text}");
    }
    let found = update_check_starts(&crate_sources("garim-app")?);
    let expected = [
        format!("{THE_ASKS}: {schedule}"),
        format!("{THE_ASKS}: {press}"),
    ];
    assert_eq!(found, expected, "{found:?}");
    Ok(())
}

/// Where `parse_verified` is named in product code (a call, an alias, a
/// function passed by name), as `path: line`.
fn parse_verified_namings(sources: &[(String, String)]) -> Vec<String> {
    sources
        .iter()
        .filter(|(path, _)| !path.starts_with("garim-app/src/updater/tests/"))
        .flat_map(|(path, text)| {
            product_lines(text)
                .into_iter()
                .filter(|line| line.contains("parse_verified"))
                .map(move |line| format!("{path}: {line}"))
        })
        .collect()
}

/// Unverified bytes are never parsed by a product path: `parse_verified`
/// is named, outside the tests and the fuzz target, only where it is
/// defined and by `read`, which verifies first (ADR-0026, the reader).
#[test]
fn only_read_hands_bytes_to_the_parser() -> Result<(), Box<dyn std::error::Error>> {
    let manifest = "garim-app/src/updater/manifest.rs";
    let expected = [
        format!("{manifest}: parse_verified(verify(body, keys)?, running)"),
        format!(
            "{manifest}: pub(crate) fn parse_verified(manifest: &[u8], running: &str) -> Result<Verdict, ReadError> {{"
        ),
    ];
    let planted = vec![(
        "garim-app/src/updater/mod.rs".to_owned(),
        "let v = manifest::parse_verified(&reply.body, running);\r\n".to_owned(),
    )];
    assert_eq!(parse_verified_namings(&planted).len(), 1);
    let alias = vec![(
        "garim-app/src/updater/mod.rs".to_owned(),
        "use manifest::{parse_verified as parse, read};\n".to_owned(),
    )];
    assert_eq!(parse_verified_namings(&alias).len(), 1);
    for line in [
        "let v = verified.map(parse_verified);\n",
        "let v = parse_verified (bytes, running);\r\n",
    ] {
        let planted = vec![("garim-app/src/updater/mod.rs".to_owned(), line.to_owned())];
        assert_eq!(parse_verified_namings(&planted).len(), 1, "{line:?}");
    }
    assert_eq!(
        parse_verified_namings(&crate_sources("garim-app")?),
        expected
    );
    Ok(())
}

/// The tag guard's code lines, comments dropped and indentation trimmed:
/// the `tag` job's copy and the image job's copy must each be exactly this,
/// so neither can be weakened alone, nor both the same way.
const GUARD_STEP_CODE: [&str; 8] = [
    "- name: the tag is the workspace's version",
    "if: github.event_name == 'push'",
    "run: |",
    "version=$(platform/macos/scripts/workspace-version.sh Cargo.toml)",
    r#"if [[ "$GITHUB_REF_NAME" != "v$version" ]]; then"#,
    r#"echo "::error::the tag $GITHUB_REF_NAME is not v$version (the workspace's version)""#,
    "exit 1",
    "fi",
];

/// A job's key without its colon.
fn job_key<'a>(job: &[&'a str]) -> &'a str {
    let code = code_of(job[0]);
    code.strip_suffix(':').unwrap_or(code)
}

fn is_job_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The jobs a job's job-level `needs:` names, in the forms `needs: x`,
/// `needs: [a, b]` and a block list deeper than the key; `None` for any
/// other form. A job without `needs:` needs nothing.
fn job_needs<'a>(job: &[&'a str], at: usize) -> Option<Vec<&'a str>> {
    let Some(key) = keys_at(job, at + 2)
        .into_iter()
        .find(|k| k.starts_with("needs:"))
    else {
        return Some(Vec::new());
    };
    let value = key["needs:".len()..].trim();
    let names: Vec<&str> = if value.is_empty() {
        let items = child(job, at + 2, "needs:")?;
        items[1..]
            .iter()
            .filter(|l| is_code(l))
            .map(|l| code_of(l).strip_prefix("- ").map(str::trim))
            .collect::<Option<_>>()?
    } else if let Some(list) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        list.split(',')
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .collect()
    } else {
        vec![value]
    };
    (!names.is_empty() && names.iter().all(|n| is_job_name(n))).then_some(names)
}

/// Whether `job` is `tag` or needs, directly or through other jobs, `tag`.
fn reaches_tag<'a>(
    job: &'a str,
    needs: &[(&'a str, Vec<&'a str>)],
    visited: &mut Vec<&'a str>,
) -> bool {
    if job == "tag" {
        return true;
    }
    if visited.contains(&job) {
        return false;
    }
    visited.push(job);
    needs
        .iter()
        .find(|(j, _)| *j == job)
        .is_some_and(|(_, names)| names.iter().any(|n| reaches_tag(n, needs, visited)))
}

/// What in `release.yml` would let a tag that is not the workspace's
/// version build something or make a draft: the job `tag` missing or able
/// to be skipped or to fail unseen, its guard step or the image job's not
/// exactly [`GUARD_STEP_CODE`], or another job that does not need `tag`
/// (directly or through jobs that do) or has a job-level `if:` other than
/// [`PUBLISH_IF`] (one with `always()` would run after `tag` failed).
fn tag_guard_problems(workflow: &str) -> Vec<String> {
    let workflow = workflow.replace("\r\n", "\n");
    let lines: Vec<&str> = workflow.lines().collect();
    let jobs = workflow_jobs(&lines);
    let mut problems = Vec::new();
    match jobs.iter().find(|(_, j)| job_key(j) == "tag") {
        None => problems.push("no job has the key `tag`".to_owned()),
        Some((at, job)) => problems.extend(
            keys_at(job, at + 2)
                .into_iter()
                .filter(|k| skips(k))
                .map(|k| format!("the job `tag` has `{k}`")),
        ),
    }
    for which in ["tag", "macos-dmg"] {
        let guards: Vec<Vec<&str>> = jobs
            .iter()
            .filter(|(_, j)| job_key(j) == which)
            .flat_map(|(at, j)| job_steps(j, *at))
            .filter(|s| step_keys(s).contains(&GUARD_STEP))
            .map(|s| {
                s.iter()
                    .filter(|l| is_code(l))
                    .map(|l| code_of(l))
                    .collect()
            })
            .collect();
        match &guards[..] {
            [guard] if guard[..] == GUARD_STEP_CODE => {}
            [guard] => problems.push(format!(
                "the guard step of `{which}` is {guard:?}, not the guard's code {GUARD_STEP_CODE:?}"
            )),
            _ => problems.push(format!(
                "the job `{which}` has {} guard steps, not one",
                guards.len()
            )),
        }
    }
    let mut needs = Vec::new();
    for (at, job) in &jobs {
        match job_needs(job, *at) {
            Some(names) => needs.push((job_key(job), names)),
            None => problems.push(format!(
                "the job `{}` has needs in a form this test does not read",
                job_key(job)
            )),
        }
    }
    for (at, job) in &jobs {
        let key = job_key(job);
        if key == "tag" {
            continue;
        }
        if !reaches_tag(key, &needs, &mut Vec::new()) {
            problems.push(format!(
                "the job `{key}` does not reach tag through `needs:`"
            ));
        }
        for found in keys_at(job, at + 2)
            .into_iter()
            .filter(|k| k.starts_with("if:"))
        {
            if found != PUBLISH_IF {
                problems.push(format!(
                    "the job `{key}` has the job-level `{found}`, not none or `{PUBLISH_IF}`"
                ));
            }
        }
    }
    problems
}

/// A tag that is not the workspace's version builds nothing and makes no
/// draft: the first job `tag` checks it, and every other job needs it.
#[test]
fn a_wrong_tag_builds_nothing() -> Result<(), Box<dyn std::error::Error>> {
    let workflow = repo_lines(".github/workflows/release.yml")?.join("\n");
    let problems = tag_guard_problems(&workflow);
    assert!(problems.is_empty(), "release.yml: {problems:?}");

    let guard: String = GUARD_STEP_CODE
        .iter()
        .enumerate()
        .map(|(i, l)| {
            format!(
                "{}{l}\n",
                " ".repeat([6, 8, 8].get(i).copied().unwrap_or(10))
            )
        })
        .collect();
    let file = |tag_keys: &str, build_keys: &str, tag_guard: &str, image_guard: &str| {
        format!(
            "jobs:\n  tag:\n    name: tag check\n{tag_keys}    steps:\n      - uses: actions/checkout@v7\n{tag_guard}  build:\n{build_keys}    steps:\n      - name: win\n        if: runner.os == 'Windows'\n        run: true\n  macos-dmg:\n    needs: tag\n    steps:\n{image_guard}  publish:\n    needs: build\n    {PUBLISH_IF}\n    steps:\n      - run: true\n"
        )
    };
    let needs = "    needs: tag\n";
    let ok = |build_keys: &str| file("", build_keys, &guard, &guard);
    let commented = guard
        .replacen("        if:", "        # a note\n        if:", 1)
        .replace("          exit 1", "          # stop\n          exit 1");
    let passing = [
        ok(needs),
        file("", needs, &commented, &guard),
        ok("    needs: [tag]\n"),
        ok("    needs: [ tag, tag ]\n"),
        ok("    needs:\n      - tag\n"),
    ];
    let weak = "not the guard's code";
    let exit_0 = guard.replace("exit 1", "exit 0");
    let or_true = guard.replace("Cargo.toml)", "Cargo.toml) || true");
    let unreached = "the job `build` does not reach tag";
    let failing = [
        (file("", needs, &guard, &exit_0), weak),
        (file("", needs, &exit_0, &guard), "the guard step of `tag`"),
        (file("", needs, &or_true, &or_true), weak),
        (
            ok(needs).replace("  tag:\n", "  check:\n"),
            "no job has the key `tag`",
        ),
        (ok(""), unreached),
        (ok("    needs: nothing\n"), unreached),
        (
            ok("    needs: \"tag\"\n"),
            "`build` has needs in a form this test does not read",
        ),
        (ok("    needs: publish\n"), unreached),
        (
            ok(&format!("{needs}    if: always()\n")),
            "the job-level `if: always()`",
        ),
        (
            ok(&format!("{needs}    if: Always()\n")),
            "the job-level `if: Always()`",
        ),
        (
            ok(&format!("{needs}    if: success() || true\n")),
            "the job-level `if: success() || true`",
        ),
        (
            file("    continue-on-error: true\n", needs, &guard, &guard),
            "the job `tag` has `continue-on-error: true`",
        ),
        (
            file("    if: false\n", needs, &guard, &guard),
            "the job `tag` has `if: false`",
        ),
        (
            file("", needs, &guard, ""),
            "the job `macos-dmg` has 0 guard steps",
        ),
    ];
    assert_cases(tag_guard_problems, &passing, &failing);

    // The signing jobs: the hand-over runs on every run after the image;
    // the signing job and the attach run only on a tag's push.
    let signing = format!(
        "  hand-over:\n    needs: macos-dmg\n    steps:\n      - run: true\n  sign:\n    needs: [macos-dmg, hand-over]\n    {PUBLISH_IF}\n    steps:\n      - run: true\n  attach:\n    needs: [publish, sign]\n    {PUBLISH_IF}\n    steps:\n      - run: true\n"
    );
    let with = |jobs: &str| format!("{}{jobs}", ok(needs));
    assert_cases(
        tag_guard_problems,
        &[with(&signing)],
        &[
            (
                with(&signing.replacen(&format!("    {PUBLISH_IF}\n"), "    if: always()\n", 1)),
                "the job `sign` has the job-level `if: always()`",
            ),
            (
                with(&signing.replace("    needs: macos-dmg\n", "")),
                "the job `hand-over` does not reach tag",
            ),
        ],
    );
    Ok(())
}

/// The public key the `sign` job verifies with: the file the app compiles
/// in (ADR-0026), named literally in the workflow.
const UPDATE_KEY_FILE: &str = "crates/garim-app/src/updater/keys/garim-update-1.pub";

/// The one line in all workflows that names the update key (the signing
/// job of `release.yml` names its seven credentials, [`SIGNING_SECRETS`]).
const UPDATE_KEY_ENV: &str = "GARIM_UPDATE_KEY: ${{ secrets.GARIM_UPDATE_KEY }}";

/// The two script lines that may read the key's variable: the check that
/// it is set, and the write of the key file.
const UPDATE_KEY_READS: [&str; 2] = [
    r#"test -n "$GARIM_UPDATE_KEY" || { echo "::error::the update key's secret is empty"; exit 1; }"#,
    r#"printf 'untrusted comment: garim\n%s\n' "$GARIM_UPDATE_KEY" > "$key""#,
];

/// The `sign` job's one verify line, with the app's key file.
const VERIFY_LINE: &str = r#""$MINISIGN" -V -H -p crates/garim-app/src/updater/keys/garim-update-1.pub -m check.toml -x check.minisig"#;

/// The `sign` job's steps, in order: each step's first line (`uses:` by
/// the action's name alone), for the three scripts every code line after
/// `run: |`, comments dropped and indentation trimmed, and each step's
/// other lines. A script must equal its list, so no spelling of a skip, a
/// trace or a leak can be added to it.
const SIGN_STEPS: [StepSpec; 5] = [
    (
        "- uses: actions/checkout@",
        &[],
        &["with:", "persist-credentials: false"],
    ),
    (
        "- name: the update key is in the repository",
        &KEY_CHECK_SCRIPT,
        &[],
    ),
    ("- name: minisign 2.0.0", &MINISIGN_SCRIPT, &[]),
    (
        "- name: write, sign and check garim-update.txt",
        &SIGN_SCRIPT,
        &[
            "env:",
            UPDATE_KEY_ENV,
            "FILE_NAME: ${{ needs.check.outputs.name }}",
            "FILE_SIZE: ${{ needs.check.outputs.size }}",
            "FILE_SHA256: ${{ needs.check.outputs.sha256 }}",
            WINDOWS_GROUPS_ENV,
        ],
    ),
    (
        "- uses: actions/upload-artifact@",
        &[],
        &[
            "with:",
            "name: update-manifest",
            "path: garim-update.txt",
            "if-no-files-found: error",
        ],
    ),
];

const KEY_CHECK_SCRIPT: [&str; 2] = [
    "set -euo pipefail",
    r#"test -s crates/garim-app/src/updater/keys/garim-update-1.pub || { echo "::error::no update key in the repository: nothing is signed, nothing is published"; exit 1; }"#,
];

const MINISIGN_SCRIPT: [&str; 6] = [
    "set -euo pipefail",
    r#"curl --proto '=https' --tlsv1.2 -fsSL -o "$RUNNER_TEMP/minisign.tar.gz" \"#,
    "https://github.com/jedisct1/minisign/releases/download/2.0.0/minisign-2.0.0-linux.tar.gz",
    r#"echo "4bd0249e44dd9859f90da0b01eff8b837b34f3986bc77db35310ad370790e14f  $RUNNER_TEMP/minisign.tar.gz" | sha256sum -c -"#,
    r#"mkdir "$RUNNER_TEMP/minisign""#,
    r#"tar -xzf "$RUNNER_TEMP/minisign.tar.gz" -C "$RUNNER_TEMP/minisign""#,
];

/// The signing script: the manifest with a table per released target
/// (the Windows groups `check` read from the draft), as many tables as the
/// list names, signed, then joined, bounded, split and verified.
const SIGN_SCRIPT: [&str; 19] = [
    "set -euo pipefail",
    MINISIGN_LINE,
    UPDATE_KEY_READS[0],
    "umask 077",
    r#"key="$RUNNER_TEMP/garim-update.key""#,
    r#"trap 'rm -f "$key"' EXIT"#,
    "version=$(platform/macos/scripts/workspace-version.sh Cargo.toml)",
    r#"read -ra groups <<< "$WINDOWS_GROUPS""#,
    r#"scripts/update-manifest.sh "$version" "$(date -u +%F)" 0.0.1 "$FILE_NAME" "$FILE_SIZE" "$FILE_SHA256" "${groups[@]}" > garim-update.toml"#,
    r#"test "$(grep -c '^\[platforms\.' garim-update.toml)" -eq "$(wc -l < scripts/release-targets)""#,
    UPDATE_KEY_READS[1],
    r#""$MINISIGN" -S -s "$key" -m garim-update.toml -t "garim-update $version""#,
    r#"rm -f "$key""#,
    "cat garim-update.toml.minisig garim-update.toml > garim-update.txt",
    r#"test "$(wc -c < garim-update.txt)" -le 4096"#,
    "head -n 4 garim-update.txt > check.minisig",
    "tail -n +5 garim-update.txt > check.toml",
    "cmp check.toml garim-update.toml",
    VERIFY_LINE,
];

/// The signing script from the join to its end: the manifest is joined,
/// bounded, split the way the app splits it, and verified, and nothing
/// follows the verify.
const SIGN_TAIL: &[&str] = SIGN_SCRIPT.split_at(13).1;

/// Where the signing step finds minisign: the archive's x86_64 binary.
const MINISIGN_LINE: &str = r#"MINISIGN="$RUNNER_TEMP/minisign/minisign-linux/x86_64/minisign""#;

/// The lines of `workflow` with CRLF read as LF.
fn workflow_lines(workflow: &str) -> Vec<String> {
    workflow
        .replace("\r\n", "\n")
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The job whose key is `key`, with its key's indentation.
fn job_by_key<'b, 'a>(lines: &'b [&'a str], key: &str) -> Option<(usize, &'b [&'a str])> {
    workflow_jobs(lines)
        .into_iter()
        .find(|(_, j)| job_key(j) == key)
}

/// The hand-started workflow that signs the update manifest (ADR-0029,
/// section 4), and its file name.
const SIGN_WORKFLOW: &str = ".github/workflows/sign-update.yml";
const SIGN_WORKFLOW_NAME: &str = "sign-update.yml";

/// Every workflow file: its name and its text.
fn workflow_files() -> Result<Vec<(String, String)>, Box<dyn std::error::Error>> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let text = repo_lines(&format!(".github/workflows/{name}"))?.join("\n");
        files.push((name, text));
    }
    files.sort();
    Ok(files)
}

/// The workflow files come in their names' order, whatever order the
/// directory lists them in, so a check that compares what it found in them
/// as a list does not depend on the file system.
#[test]
fn the_workflow_files_are_read_in_order() -> Result<(), Box<dyn std::error::Error>> {
    let names: Vec<String> = workflow_files()?.into_iter().map(|(n, _)| n).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    Ok(())
}

/// Whether `used` (a `uses:` value) is `owner/repo@<40 hex> # v…`.
fn pinned(used: &str) -> bool {
    let Some((action, version)) = used.split_once(" # ") else {
        return false;
    };
    let Some((repo, sha)) = action.split_once('@') else {
        return false;
    };
    let name = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
    };
    matches!(repo.split_once('/'), Some((o, r)) if name(o) && name(r))
        && sha.len() == 40
        && sha.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
        && version.len() > 1
        && version.starts_with('v')
        && !version.contains(char::is_whitespace)
}

/// The `uses:` lines of `workflow` that are not pinned to a commit with
/// the version in a comment.
fn action_pin_problems(workflow: &str) -> Vec<String> {
    workflow_lines(workflow)
        .iter()
        .filter(|l| is_code(l))
        .filter_map(|line| {
            let t = line.trim();
            let used = t.strip_prefix("- ").unwrap_or(t).strip_prefix("uses:")?;
            (!pinned(used.trim())).then(|| format!("`{t}` is not owner/repo@<40 hex> # v…"))
        })
        .collect()
}

/// A tag moves; a commit does not (GitHub's hardening guide; uv and
/// dnscrypt-proxy pin their release actions the same way).
#[test]
fn every_release_action_is_pinned_by_commit() -> Result<(), Box<dyn std::error::Error>> {
    for path in [".github/workflows/release.yml", SIGN_WORKFLOW] {
        let workflow = repo_lines(path)?.join("\n");
        let problems = action_pin_problems(&workflow);
        assert!(problems.is_empty(), "{path}: {problems:?}");
    }

    let sha = "0123456789abcdef0123456789abcdef01234567";
    let step = |used: &str| format!("jobs:\n  a:\n    steps:\n      - uses: {used}\n");
    let passing = [
        step(&format!("actions/checkout@{sha} # v7.0.1")),
        format!("      - name: x\n        uses: o.x/r_y-z@{sha} # v1\n"),
    ];
    let not_pinned = "is not owner/repo@<40 hex>";
    let failing = [
        (step("actions/checkout@v7"), not_pinned),
        (
            step(&format!("actions/checkout@{} # v7", &sha[1..])),
            not_pinned,
        ),
        (step(&format!("actions/checkout@{}", sha)), not_pinned),
        (step("docker://alpine:3.20 # v3"), not_pinned),
        (
            step(&format!("actions/checkout@{} # v7", sha.to_uppercase())),
            not_pinned,
        ),
        (step(&format!("actions/checkout@{sha} # 7.0.1")), not_pinned),
    ];
    assert_cases(action_pin_problems, &passing, &failing);
    Ok(())
}

/// The job-level environments each workflow file may name, as
/// `<job>: <key line>`: the update key's `release` in sign-update.yml's
/// `sign` (ADR-0026), and the Developer ID identity's `developer-id` in
/// release.yml's `sign` (ADR-0029). Any other file names none.
const ENVIRONMENTS: [(&str, &[&str]); 2] = [
    ("release.yml", &["sign: environment: developer-id"]),
    ("sign-update.yml", &["sign: environment: release"]),
];

/// The job-level `environment` keys of every job in each of `files`
/// (name, text), when they are not that file's [`ENVIRONMENTS`] entry.
fn environment_problems(files: &[(String, String)]) -> Vec<String> {
    let mut problems = Vec::new();
    for (file, text) in files {
        let lines = workflow_lines(text);
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let mut found = Vec::new();
        for (at, job) in workflow_jobs(&lines) {
            for key in keys_at(job, at + 2) {
                // A quoted key is the same key to YAML.
                if key
                    .trim_start_matches(['"', '\''])
                    .starts_with("environment")
                {
                    found.push(format!("{}: {key}", job_key(job)));
                }
            }
        }
        let expected = ENVIRONMENTS
            .iter()
            .find(|(name, _)| name == file)
            .map_or(&[][..], |(_, jobs)| *jobs);
        if found != expected {
            problems.push(format!(
                "{file}: the job-level environments are {found:?}, not {expected:?}"
            ));
        }
    }
    problems
}

/// A release workflow that passes every check on the `publish` job; the
/// failing fixtures are edits of it.
fn release_fixture() -> String {
    let sha = "0123456789abcdef0123456789abcdef01234567";
    format!(
        "jobs:
  tag:
    steps:
      - run: true
  build:
    needs: tag
    steps:
      - run: true
  macos-dmg:
    needs: tag
    steps:
      - run: true
  publish:
    needs: [macos-dmg, windows-setup, release-files]
    {PUBLISH_IF}
    permissions:
      contents: write
    runs-on: ubuntu-24.04
    steps:
      - name: GitHub Release (draft)
        uses: {RELEASE_ACTION}@{sha} # v3.0.5
        with:
          draft: true
          generate_release_notes: true
"
    )
}

/// A signing workflow that passes every check on `sign-update.yml`; the
/// failing fixtures are edits of it. Scripts are indented alike, which
/// the checks (trimmed code lines) do not see.
fn sign_update_fixture() -> String {
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let script = |s: &[&str]| s.join("\n          ");
    let [
        ref_check,
        guard,
        fetch,
        draft,
        key_check,
        minisign,
        sign,
        upload,
        read_back,
    ] = [
        &DISPATCH_REF_CODE[2..],
        &DISPATCH_GUARD_CODE[3..],
        FETCH_DRAFT_SCRIPT,
        CHECK_DRAFT_SCRIPT,
        &KEY_CHECK_SCRIPT,
        &MINISIGN_SCRIPT,
        &SIGN_SCRIPT,
        UPLOAD_SCRIPT,
        &UPLOAD_CHECK_SCRIPT,
    ]
    .map(script);
    let on = SIGN_TRIGGER_LINES;
    let [
        run_name,
        group,
        out_name,
        out_size,
        out_sha,
        out_id,
        out_groups,
        token,
        version,
        _input,
        _setup_input,
        _key,
        file_name,
        file_size,
        file_sha,
        release_id,
        groups,
    ] = SIGN_EXPRESSION_LINES.map(|(line, _)| line);
    let files =
        format!("{file_name}\n          {file_size}\n          {file_sha}\n          {groups}");
    format!(
        "{run_name}
on:
  {}
    {}
      {}
        {}
        {}
        {}
      {}
        {}
        {}
        {}
concurrency:
  {group}
  cancel-in-progress: false
permissions:
  contents: read
jobs:
  check:
    name: the draft and the update files
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    permissions:
      contents: write
    outputs:
      {out_name}
      {out_size}
      {out_sha}
      {out_id}
      {out_groups}
    steps:
      - name: dispatched on a tag
        run: |
          {ref_check}
      - uses: actions/checkout@{sha} # v7.0.1
        with:
          persist-credentials: false
      - name: the tag is the workspace's version
        id: version
        run: |
          {guard}
      - name: Fetch the draft
        env:
          {token}
        run: |
          {fetch}
      - name: Check the draft
        id: draft
        env:
          {version}
          {INPUT_ENV}
          {SETUP_INPUT_ENV}
        run: |
          {draft}
  sign:
    name: update manifest
    needs: check
    runs-on: ubuntu-24.04
    timeout-minutes: 10
    environment: release
    steps:
      - uses: actions/checkout@{sha} # v7.0.1
        with:
          persist-credentials: false
      - name: the update key is in the repository
        run: |
          {key_check}
      - name: minisign 2.0.0
        run: |
          {minisign}
      - name: write, sign and check garim-update.txt
        env:
          {UPDATE_KEY_ENV}
          {files}
        run: |
          {sign}
      - uses: actions/upload-artifact@{sha} # v7.0.2
        with:
          name: update-manifest
          path: garim-update.txt
          if-no-files-found: error
  upload:
    name: attach garim-update.txt
    needs: [check, sign]
    runs-on: ubuntu-24.04
    timeout-minutes: 10
    permissions:
      contents: write
    steps:
      - uses: actions/checkout@{sha} # v7.0.1
        with:
          persist-credentials: false
      - uses: actions/download-artifact@{sha} # v8.0.2
        with:
          name: update-manifest
          path: artifacts
      - name: attach garim-update.txt to the draft
        env:
          {token}
          {release_id}
          {files}
        run: |
          {upload}
      - name: Check the draft read back
        run: |
          {read_back}
",
        on[0], on[1], on[2], on[3], on[4], on[5], on[6], on[7], on[8], on[9]
    )
}

/// Each environment is named by one job: `release` (the update key) by
/// sign-update.yml's `sign`, `developer-id` (the Developer ID identity) by
/// release.yml's `sign`; a second job naming one, in any workflow, would be
/// given what it holds too.
#[test]
fn only_the_sign_job_names_an_environment() -> Result<(), Box<dyn std::error::Error>> {
    let problems = environment_problems(&workflow_files()?);
    assert!(problems.is_empty(), "workflows: {problems:?}");

    let good = sign_update_fixture();
    let sign_file = |w: &str| (SIGN_WORKFLOW_NAME.to_owned(), w.to_owned());
    let not_only = "the job-level environments are";
    let upload_needs = "    needs: [check, sign]\n";
    let failing = [
        (
            good.replace(
                "    environment: release\n",
                "    environment:\n      name: release\n",
            ),
            not_only,
        ),
        (
            good.replace("environment: release", "environment: ${{ 'release' }}"),
            not_only,
        ),
        (
            good.replace(
                upload_needs,
                &format!("    environment: release\n{upload_needs}"),
            ),
            "\"upload: environment: release\"",
        ),
        (good.replace("    environment: release\n", ""), "are []"),
        (
            good.replace("environment: release", "'environment': release"),
            not_only,
        ),
        (
            good.replace(
                upload_needs,
                &format!("    \"environment\": release\n{upload_needs}"),
            ),
            // As `{:?}` prints it.
            r#"sign-update.yml: the job-level environments are ["sign: environment: release", "upload: \"environment\": release"]"#,
        ),
    ];
    assert_cases(
        |w| environment_problems(&[sign_file(w)]),
        std::slice::from_ref(&good),
        &failing,
    );
    let release = release_fixture().replace(
        "    needs: [macos-dmg, windows-setup, release-files]\n",
        "    environment: release\n    needs: [macos-dmg, windows-setup, release-files]\n",
    );
    let problems = environment_problems(&[sign_file(&good), ("release.yml".to_owned(), release)]);
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with("release.yml:")
                && p.contains("\"publish: environment: release\"")),
        "{problems:?}"
    );

    // release.yml's `sign` names `developer-id`, and nothing else there
    // names an environment.
    let signing = format!(
        "{}  sign:\n    needs: macos-dmg\n    {PUBLISH_IF}\n    environment: developer-id\n    steps:\n      - run: true\n",
        release_fixture()
    );
    let release_file = |w: &str| ("release.yml".to_owned(), w.to_owned());
    assert_cases(
        |w| environment_problems(&[sign_file(&good), release_file(w)]),
        std::slice::from_ref(&signing),
        &[
            (
                release_fixture(),
                "release.yml: the job-level environments are []",
            ),
            (
                signing.replace("developer-id", "release"),
                "release.yml: the job-level environments are [\"sign: environment: release\"]",
            ),
            (
                signing.replace(
                    "    needs: [macos-dmg, windows-setup, release-files]\n    if:",
                    "    environment: developer-id\n    needs: [macos-dmg, windows-setup, release-files]\n    if:",
                ),
                "publish: environment: developer-id",
            ),
        ],
    );
    // Another workflow file names none.
    assert_cases(
        |w| environment_problems(&[("other.yml".to_owned(), w.to_owned())]),
        &["jobs:\n  a:\n    steps:\n      - run: true\n".to_owned()],
        &[(
            signing.clone(),
            "other.yml: the job-level environments are [\"sign: environment: developer-id\"], not []",
        )],
    );
    Ok(())
}

/// The step of the `sign` job whose `env:` holds [`UPDATE_KEY_ENV`].
fn key_step<'b, 'a>(lines: &'b [&'a str]) -> Option<&'b [&'a str]> {
    let (at, job) = job_by_key(lines, "sign")?;
    job_steps(job, at).into_iter().find(|s| {
        child(s, indent(s[0]) + 2, "env:")
            .is_some_and(|env| env[1..].iter().any(|l| code_of(l) == UPDATE_KEY_ENV))
    })
}

/// What could let the update key reach anything but the signing step's
/// key file: the token `secrets` anywhere in `all` (every workflow file,
/// `sign_update` among them; comments included, any case: expressions
/// ignore case), outside the seven lines of [`SIGNING_SECRETS`] (each at
/// most once; where they stand is [`secret_reach_problems`]'), other than
/// once, on [`UPDATE_KEY_ENV`] in a step `env:` of `sign_update`'s `sign`;
/// a job-level `uses:` in any file; a script line that reads the key other
/// than [`UPDATE_KEY_READS`]; tracing (`set -x`); or a key file written
/// before `umask 077` and the `trap` that removes it, or outside
/// `$RUNNER_TEMP`.
fn update_key_problems(sign_update: &str, all: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    let signing = |l: &str| SIGNING_SECRETS.iter().any(|(s, _)| l.trim() == *s);
    let count: usize = all
        .iter()
        .flat_map(|t| t.lines())
        .filter(|l| !signing(l))
        .map(|l| l.to_lowercase().matches("secrets").count())
        .sum();
    if count != 1 {
        problems.push(format!(
            "the token `secrets` occurs {count} times in the workflows, not once"
        ));
    }
    for (line, _) in SIGNING_SECRETS {
        let found = all
            .iter()
            .flat_map(|t| t.lines())
            .filter(|l| l.trim() == line)
            .count();
        if found > 1 {
            problems.push(format!(
                "the line `{line}` occurs {found} times in the workflows, not at most once"
            ));
        }
    }
    for text in all {
        problems.extend(key_line_problems(text));
    }
    let lines = workflow_lines(sign_update);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some(step) = key_step(&lines) else {
        problems.push(format!(
            "`{UPDATE_KEY_ENV}` is not in a step `env:` of `sign`"
        ));
        return problems;
    };
    let find = |f: &dyn Fn(&str) -> bool| step.iter().position(|l| is_code(l) && f(code_of(l)));
    let write = find(&|c| c == UPDATE_KEY_READS[1]);
    for (what, at) in [
        ("`umask 077`", find(&|c| c == "umask 077")),
        (
            "the `trap`",
            find(&|c| c.starts_with("trap 'rm -f \"$key\"' EXIT")),
        ),
    ] {
        if !matches!((at, write), (Some(a), Some(w)) if a < w) {
            problems.push(format!("{what} does not come before the key is written"));
        }
    }
    if find(&|c| c.starts_with("key=\"$RUNNER_TEMP/")).is_none() {
        problems.push("the key file is not under `$RUNNER_TEMP`".to_owned());
    }
    problems.extend(key_leak_problems(step));
    problems
}

/// What in one workflow file could hand on or show the key: a job-level
/// `uses:` or `secrets:`, a line that reads the key other than
/// [`UPDATE_KEY_ENV`] and [`UPDATE_KEY_READS`], or tracing.
fn key_line_problems(workflow: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    for (at, job) in workflow_jobs(&lines) {
        for key in keys_at(job, at + 2) {
            if key.starts_with("uses:") || key.starts_with("secrets:") {
                problems.push(format!("the job `{}` has `{key}`", job_key(job)));
            }
        }
    }
    for line in lines.iter().filter(|l| is_code(l)) {
        let code = code_of(line);
        if code.contains("GARIM_UPDATE_KEY")
            && code != UPDATE_KEY_ENV
            && !UPDATE_KEY_READS.contains(&code)
        {
            problems.push(format!("the line `{code}` reads the update key"));
        }
        let words: Vec<&str> = code.split_whitespace().collect();
        let short_x = |w: &str| w.starts_with('-') && !w.starts_with("--") && w.contains('x');
        let traces = code.contains("xtrace")
            || words.windows(2).any(|w| w[0] == "set" && short_x(w[1]))
            // A shell that traces: `shell: bash -x {0}`, `- shell: bash -ex {0}`.
            || (code.strip_prefix("- ").unwrap_or(code).starts_with("shell:")
                && words.iter().copied().any(short_x));
        if traces {
            problems.push(format!("the line `{code}` traces the script"));
        }
    }
    problems
}

/// What in the step that holds the key could show it: a command that
/// prints the environment (`env`, `printenv`, alone or in a pipe), a print
/// of the key file, indirect expansion (`${!`), the key file's name set
/// again, or a `shell:` other than the default `bash -e`.
fn key_leak_problems(step: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    if step_keys(step).iter().any(|k| k.starts_with("shell:")) {
        problems.push("the key step has `shell:`".to_owned());
    }
    let code: Vec<&str> = step
        .iter()
        .filter(|l| is_code(l))
        .map(|l| code_of(l))
        .collect();
    for line in &code {
        let shows_env = line
            .split(['|', ';', '&'])
            .any(|part| matches!(part.split_whitespace().next(), Some("env" | "printenv")));
        if shows_env {
            problems.push(format!(
                "the key step has `{line}`, which shows the environment"
            ));
        }
        if line.contains("cat \"$key\"") || line.contains("cat $key") {
            problems.push(format!("the key step prints the key file: `{line}`"));
        }
        if line.contains("${!") {
            problems.push(format!("the key step expands indirectly: `{line}`"));
        }
    }
    let keys = code.iter().filter(|c| c.starts_with("key=")).count();
    if keys != 1 {
        problems.push(format!("the key step sets `key=` {keys} times, not once"));
    }
    problems
}

/// The update key is named once, in the one step that signs, and leaves
/// that step only as the signature.
#[test]
fn the_update_key_is_named_once() -> Result<(), Box<dyn std::error::Error>> {
    let files = workflow_files()?;
    let sign_update = repo_lines(SIGN_WORKFLOW)?.join("\n");
    let all: Vec<String> = files.into_iter().map(|(_, text)| text).collect();
    let problems = update_key_problems(&sign_update, &all);
    assert!(problems.is_empty(), "workflows: {problems:?}");

    let good = sign_update_fixture();
    let twice = "occurs 2 times";
    let [key_test, key_write] = UPDATE_KEY_READS;
    let upload_needs = "    needs: [check, sign]\n";
    let failing = [
        (
            good.replace(
                upload_needs,
                &format!("{upload_needs}    env:\n      X: ${{{{ toJSON(secrets) }}}}\n"),
            ),
            twice,
        ),
        (
            good.replace(
                "    timeout-minutes: 15\n",
                "    timeout-minutes: 15\n    # ${{ secrets['X'] }}\n",
            ),
            twice,
        ),
        (
            good.replace(
                "  upload:\n",
                "  other:\n    needs: check\n    uses: o/r/.github/workflows/x.yml@v1\n    secrets: inherit\n  upload:\n",
            ),
            "the job `other` has `uses:",
        ),
        (
            good.replace(
                upload_needs,
                &format!("{upload_needs}    env:\n      {UPDATE_KEY_ENV}\n"),
            ),
            twice,
        ),
        (
            good.replace(&format!("          {UPDATE_KEY_ENV}\n"), "          X: 1\n")
                .replace(
                    upload_needs,
                    &format!("{upload_needs}    env:\n      {UPDATE_KEY_ENV}\n"),
                ),
            "is not in a step `env:` of `sign`",
        ),
        (
            good.replace(
                key_test,
                &format!("{key_test}\n          # ${{{{ secrets.GARIM_UPDATE_KEY }}}}"),
            ),
            twice,
        ),
        (
            good.replace(
                "    timeout-minutes: 15\n",
                "    timeout-minutes: 15 # ${{ toJSON(secrets) }}\n",
            ),
            twice,
        ),
        (
            good.replace(key_test, &format!("{key_test}\n          echo \"$GARIM_UPDATE_KEY\"")),
            "reads the update key",
        ),
        (
            good.replace(key_test, &format!("{key_test}\n          set -eux")),
            "traces the script",
        ),
        (
            good.replace("          umask 077\n", "")
                .replace(key_write, &format!("{key_write}\n          umask 077")),
            "`umask 077` does not come before",
        ),
        (
            good.replace("          trap 'rm -f \"$key\"' EXIT\n", ""),
            "the `trap` does not come before",
        ),
        (
            good.replace("key=\"$RUNNER_TEMP/", "key=\"/tmp/"),
            "not under `$RUNNER_TEMP`",
        ),
        (
            good.replace(key_test, &format!("{key_test}\n          env")),
            "shows the environment",
        ),
        (
            good.replace(key_test, &format!("{key_test}\n          printenv | base64")),
            "shows the environment",
        ),
        (
            good.replace(key_test, &format!("{key_test}\n          true; env")),
            "shows the environment",
        ),
        (
            good.replace(key_write, &format!("{key_write}\n          cat \"$key\"")),
            "prints the key file",
        ),
        (
            good.replace(key_write, &format!("{key_write}\n          cat $key")),
            "prints the key file",
        ),
        (
            good.replace(key_test, &format!("{key_test}\n          n=GARIM; echo \"${{!n}}\"")),
            "expands indirectly",
        ),
        (
            good.replace(key_write, &format!("{key_write}\n          key=garim-update.toml")),
            "sets `key=` 2 times",
        ),
        (
            good.replace(
                &format!("        env:\n          {UPDATE_KEY_ENV}\n"),
                &format!("        shell: sh\n        env:\n          {UPDATE_KEY_ENV}\n"),
            ),
            "the key step has `shell:`",
        ),
    ];
    assert_cases(
        |w| update_key_problems(w, &[w.to_owned()]),
        std::slice::from_ref(&good),
        &failing,
    );
    let other = "jobs:\n  x:\n    steps:\n      - run: echo ${{ secrets.GITHUB_TOKEN }}\n";
    let release = release_fixture().replace(
        "          draft: true\n",
        "          draft: true\n          token: ${{ secrets.X }}\n",
    );
    let traced = "jobs:\n  x:\n    steps:\n      - run: set -x\n";
    // A shell that traces, at job level or on a step.
    let shell = "jobs:\n  x:\n    defaults:\n      run:\n        shell: bash -x {0}\n    steps:\n      - run: true\n";
    let step_shell = "jobs:\n  x:\n    steps:\n      - shell: bash -ex {0}\n        run: true\n";
    for (second, expected) in [
        (other.to_owned(), twice),
        (release, twice),
        (traced.to_owned(), "traces the script"),
        (shell.to_owned(), "traces the script"),
        (step_shell.to_owned(), "traces the script"),
    ] {
        let problems = update_key_problems(&good, &[good.clone(), second]);
        assert!(
            problems.iter().any(|p| p.contains(expected)),
            "{problems:?}"
        );
    }

    // The signing job's seven lines are the other names the workflows may
    // hold, each once.
    let signing_env: String = SIGNING_SECRETS
        .iter()
        .map(|(line, _)| format!("          {line}\n"))
        .collect();
    let release = format!(
        "{}  sign:\n    steps:\n      - name: x\n        env:\n{signing_env}        run: true\n",
        release_fixture()
    );
    assert_eq!(
        update_key_problems(&good, &[good.clone(), release.clone()]),
        Vec::<String>::new()
    );
    let again = release.replace(
        &format!("          {}\n", SIGNING_SECRETS[0].0),
        &format!("          {0}\n          {0}\n", SIGNING_SECRETS[0].0),
    );
    let problems = update_key_problems(&good, &[good.clone(), again]);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("occurs 2 times in the workflows, not at most once")),
        "{problems:?}"
    );
    let commented = release.replace(
        &format!("          {}\n", SIGNING_SECRETS[0].0),
        &format!("          {} # a note\n", SIGNING_SECRETS[0].0),
    );
    let problems = update_key_problems(&good, &[good.clone(), commented]);
    assert!(problems.iter().any(|p| p.contains(twice)), "{problems:?}");
    Ok(())
}

/// Whether a word is a single-dash option holding the letter `flag`
/// (`-V`, `-HV`, `"-Vm"`).
fn has_flag(word: &str, flag: char) -> bool {
    let word = word.trim_matches(|c| c == '"' || c == '\'');
    word.strip_prefix('-').is_some_and(|f| {
        !f.starts_with('-') && f.contains(flag) && f.chars().all(|c| c.is_ascii_alphanumeric())
    })
}

/// What could let the `sign` job verify with a key the app does not hold:
/// its verify lines not exactly one [`VERIFY_LINE`], an inline key (`-P`)
/// anywhere, or the key file present while the app's updater does not
/// compile it in.
fn verify_key_problems(workflow: &str, key_file_exists: bool, updater: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut problems = Vec::new();
    let flagged = |l: &&&str, flag| code_of(l).split_whitespace().any(|w| has_flag(w, flag));
    let verifies: Vec<&str> = job_by_key(&lines, "sign")
        .map(|(_, job)| {
            job.iter()
                .filter(|l| flagged(l, 'V'))
                .map(|l| code_of(l))
                .collect()
        })
        .unwrap_or_default();
    if verifies != [VERIFY_LINE] {
        problems.push(format!(
            "the verify lines of `sign` are {verifies:?}, not [`{VERIFY_LINE}`]"
        ));
    }
    problems.extend(sign_tail_problems(&lines));
    for line in lines.iter().filter(|l| flagged(l, 'P')) {
        problems.push(format!("the line `{}` passes a key inline", code_of(line)));
    }
    let include = r#"include_str!("keys/garim-update-1.pub")"#;
    if key_file_exists && !updater.contains(include) {
        problems.push(format!(
            "{UPDATE_KEY_FILE} exists and the updater does not hold `{include}`"
        ));
    }
    problems
}

/// What could let the signing step pass without its check: its code from
/// the join to the end not exactly [`SIGN_TAIL`], or `exit 0`, `set +e` or
/// `|| true` anywhere in `sign`.
fn sign_tail_problems(lines: &[&str]) -> Vec<String> {
    let Some((at, job)) = job_by_key(lines, "sign") else {
        return vec!["no job has the key `sign`".to_owned()];
    };
    let mut problems = Vec::new();
    for line in job.iter().filter(|l| is_code(l)) {
        for word in ["exit 0", "set +e", "|| true"] {
            if code_of(line).contains(word) {
                problems.push(format!("`sign` has `{word}`: `{}`", code_of(line)));
            }
        }
    }
    let tails: Vec<Vec<&str>> = job_steps(job, at)
        .into_iter()
        .filter_map(|step| {
            let code: Vec<&str> = step
                .iter()
                .filter(|l| is_code(l))
                .map(|l| code_of(l))
                .collect();
            let from = code.iter().position(|c| *c == SIGN_TAIL[0])?;
            Some(code[from..].to_vec())
        })
        .collect();
    if tails != [SIGN_TAIL] {
        problems.push(format!(
            "the signing script from the join to its end is {tails:?}, not [{SIGN_TAIL:?}]"
        ));
    }
    problems
}

/// The job verifies its signature with the very file the app compiles in,
/// so a manifest the job accepts is one the app accepts.
#[test]
fn the_sign_job_verifies_with_the_apps_key() -> Result<(), Box<dyn std::error::Error>> {
    let workflow = repo_lines(SIGN_WORKFLOW)?.join("\n");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let exists = root.join(UPDATE_KEY_FILE).exists();
    let updater = repo_lines("crates/garim-app/src/updater/mod.rs")?.join("\n");
    let problems = verify_key_problems(&workflow, exists, &updater);
    assert!(problems.is_empty(), "{SIGN_WORKFLOW}: {problems:?}");

    let good = sign_update_fixture();
    let not_one = "the verify lines of `sign` are";
    let failing = [
        (
            good.replace(&format!("-p {UPDATE_KEY_FILE}"), "-P RWQabc"),
            "passes a key inline",
        ),
        (
            good.replace(&format!("-p {UPDATE_KEY_FILE}"), "-p \"$PUB\""),
            not_one,
        ),
        (
            good.replace(
                VERIFY_LINE,
                &format!("{VERIFY_LINE}\n          {VERIFY_LINE}"),
            ),
            not_one,
        ),
        (good.replace(" -V -H ", " -HV "), not_one),
        (good.replace(VERIFY_LINE, "true"), not_one),
        (
            good.replace(VERIFY_LINE, &format!("exit 0\n          {VERIFY_LINE}")),
            "`sign` has `exit 0`",
        ),
        (
            good.replace(SIGN_TAIL[4], &format!("{} || true", SIGN_TAIL[4])),
            "`sign` has `|| true`",
        ),
        (
            good.replace(
                "          umask 077\n",
                "          umask 077\n          set +e\n",
            ),
            "`sign` has `set +e`",
        ),
        (
            good.replace(SIGN_TAIL[3], "cp garim-update.toml check.toml"),
            "the signing script from the join to its end is",
        ),
        (
            good.replace(VERIFY_LINE, &format!("{VERIFY_LINE}\n          true")),
            "the signing script from the join to its end is",
        ),
    ];
    assert_cases(
        |w| verify_key_problems(w, false, ""),
        std::slice::from_ref(&good),
        &failing,
    );
    let missing = verify_key_problems(&good, true, "const KEYS: &[&str] = &[];");
    assert!(
        missing.iter().any(|p| p.contains("does not hold")),
        "{missing:?}"
    );
    assert!(
        verify_key_problems(&good, true, r#"include_str!("keys/garim-update-1.pub")"#).is_empty()
    );
    Ok(())
}

/// What could let the `sign` job be skipped, pass with a step skipped, or
/// lose its file unseen: any step-level `if:` or `continue-on-error:`, any
/// job-level `if:` or `continue-on-error:` on `sign` (it runs on a
/// dispatch, under which [`PUBLISH_IF`] would skip it), an upload of
/// anything but `garim-update.txt` as `update-manifest` failing on a
/// missing file, a checkout that keeps its credentials, a `run: |` script
/// that does not start with `set -euo pipefail`, or a `$MINISIGN` not set
/// once, to [`MINISIGN_LINE`], before its use in its own step.
fn sign_job_problems(workflow: &str) -> Vec<String> {
    let mut problems = image_job_step_problems(workflow, "update manifest");
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, "sign") else {
        problems.push("no job has the key `sign`".to_owned());
        return problems;
    };
    let keys = keys_at(job, at + 2);
    let ifs: Vec<&str> = keys
        .iter()
        .copied()
        .filter(|k| k.starts_with("if:"))
        .collect();
    if !ifs.is_empty() {
        problems.push(format!(
            "the job `sign`'s job-level `if:` lines are {ifs:?}"
        ));
    }
    if keys.iter().any(|k| k.starts_with("continue-on-error:")) {
        problems.push("the job `sign` has `continue-on-error:`".to_owned());
    }
    let steps = job_steps(job, at);
    let uploads = steps
        .iter()
        .filter(|s| {
            let with = step_with(s);
            uses(s, "actions/upload-artifact")
                && with.contains(&"name: update-manifest")
                && with.contains(&"path: garim-update.txt")
                && with.contains(&"if-no-files-found: error")
        })
        .count();
    if uploads != 1 {
        problems.push(format!(
            "`sign` has {uploads} steps uploading garim-update.txt as update-manifest, not one"
        ));
    }
    let all_uploads = steps
        .iter()
        .filter(|s| uses(s, "actions/upload-artifact"))
        .count();
    if all_uploads > 1 {
        problems.push(format!("`sign` has {all_uploads} upload steps, not one"));
    }
    for step in &steps {
        problems.extend(sign_step_problems(step));
    }
    problems.extend(steps_problems("sign", &steps, &SIGN_STEPS));
    let setters = job
        .iter()
        .filter(|l| code_of(l).starts_with("MINISIGN="))
        .count();
    if setters != 1 {
        problems.push(format!("`sign` sets MINISIGN {setters} times, not once"));
    }
    problems
}

/// A step as a steps constant gives it: the start of its first line, its
/// script (the code lines of a `run: |` block, or a one-line `run:`'s
/// value), and its other lines as [`step_other_lines`] gives them.
type StepSpec<'a> = (&'a str, &'a [&'a str], &'a [&'a str]);

/// Whether the steps of the job `job` are `expected` ([`SIGN_STEPS`],
/// [`CHECK_STEPS`], [`UPLOAD_STEPS`], [`HAND_OVER_STEPS`],
/// [`MACOS_SIGN_STEPS`], [`ATTACH_STEPS`]): as many, in order, each opening
/// with its line, each script exactly its list, and each step's other
/// lines (`env:` and its entries, `id:`, `if:`, `with:` and its entries,
/// a `uses:` cut after its `@`) exactly its third list, in any order.
fn steps_problems(job: &str, steps: &[&[&str]], expected: &[StepSpec]) -> Vec<String> {
    if steps.len() != expected.len() {
        return vec![format!(
            "`{job}` has {} steps, not {}",
            steps.len(),
            expected.len()
        )];
    }
    let mut problems = Vec::new();
    for (step, &(first, script, other)) in steps.iter().zip(expected) {
        let first_line = step_code(step)[0];
        let mut wanted: Vec<&str> = other.to_vec();
        wanted.sort_unstable();
        if !first_line.starts_with(first)
            || run_script(step) != script
            || step_other_lines(step) != wanted
        {
            problems.push(format!(
                "the step `{first_line}` is not `{first}` with the script {script:?} and the other lines {wanted:?}"
            ));
        }
    }
    problems
}

/// A step's script: the code lines under its `run: |`, trimmed, comments
/// dropped, or the value of a one-line `run:`; empty without `run:`.
fn run_script<'a>(step: &[&'a str]) -> Vec<&'a str> {
    let run = &step[run_range(step)];
    let Some(first) = run.first() else {
        return Vec::new();
    };
    let key = code_of(first);
    let key = key.strip_prefix("- ").unwrap_or(key);
    if key == "run: |" {
        step_code(&run[1..])
    } else {
        vec![key.strip_prefix("run:").unwrap_or_default().trim()]
    }
}

/// A step's code lines but its first line and its `run:` value, trimmed,
/// a `uses:` line cut after its `@` (so a pin update changes nothing, as
/// [`publish_step_lines`] does), sorted.
fn step_other_lines<'a>(step: &[&'a str]) -> Vec<&'a str> {
    let run = run_range(step);
    let mut lines: Vec<&str> = step
        .iter()
        .enumerate()
        .filter(|&(i, l)| i > 0 && !run.contains(&i) && is_code(l))
        .map(|(_, l)| {
            let code = code_of(l);
            match (code.starts_with("uses:"), code.find('@')) {
                (true, Some(pin)) => &code[..=pin],
                _ => code,
            }
        })
        .collect();
    lines.sort_unstable();
    lines
}

/// The checks of [`sign_job_problems`] that one step decides.
fn sign_step_problems(step: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    let label = code_of(step[0]);
    // Exactly this `with:`: a `ref:` there would run another ref's script
    // with the key.
    if uses(step, "actions/checkout") && step_with(step) != ["persist-credentials: false"] {
        problems.push(format!(
            "the step `{label}` keeps the checkout's credentials or has another `with:`"
        ));
    }
    let code: Vec<&str> = step
        .iter()
        .filter(|l| is_code(l))
        .map(|l| code_of(l))
        .collect();
    if let Some(at) = code.iter().position(|c| *c == "run: |")
        && code.get(at + 1) != Some(&"set -euo pipefail")
    {
        problems.push(format!(
            "the script of `{label}` does not start with `set -euo pipefail`"
        ));
    }
    let set = code.iter().position(|c| c.starts_with("MINISIGN="));
    let used = code.iter().position(|c| c.contains("$MINISIGN"));
    match (set, used) {
        (None, None) => {}
        (Some(s), Some(u)) if s < u && code[s] == MINISIGN_LINE => {}
        _ => problems.push(format!(
            "the step `{label}` does not set `{MINISIGN_LINE}` before it uses it"
        )),
    }
    problems
}

/// A dispatch either signs the manifest or fails where it is seen: no step
/// of `sign` can be skipped, and the job itself has no condition.
#[test]
fn the_sign_job_skips_no_step() -> Result<(), Box<dyn std::error::Error>> {
    let workflow = repo_lines(SIGN_WORKFLOW)?.join("\n");
    let problems = sign_job_problems(&workflow);
    assert!(problems.is_empty(), "{SIGN_WORKFLOW}: {problems:?}");

    let good = sign_update_fixture();
    let environment = "    environment: release\n";
    let key_env = format!("        env:\n          {UPDATE_KEY_ENV}\n");
    let failing = [
        (
            good.replace(&key_env, &format!("        if: false\n{key_env}")),
            "has [\"if: false\"]",
        ),
        (
            good.replace(environment, &format!("    if: always()\n{environment}")),
            "the job `sign`'s job-level `if:` lines are [\"if: always()\"]",
        ),
        // Under a dispatch the tag's push condition is never true.
        (
            good.replace(environment, &format!("    {PUBLISH_IF}\n{environment}")),
            "the job `sign`'s job-level `if:` lines are [\"if: github.event_name",
        ),
        (
            good.replace(
                environment,
                &format!("{environment}    continue-on-error: true\n"),
            ),
            "the job `sign` has `continue-on-error:`",
        ),
        (
            good.replace("path: garim-update.txt", "path: \"*.txt\""),
            "0 steps uploading",
        ),
        (
            good.replace("if-no-files-found: error", "if-no-files-found: warn"),
            "uploads without `if-no-files-found: error`",
        ),
        (
            good.replace(
                "  upload:\n",
                "      - uses: actions/upload-artifact@0123456789abcdef0123456789abcdef01234567 # v7.0.2\n        with:\n          name: key\n          path: ${{ runner.temp }}\n          if-no-files-found: error\n  upload:\n",
            ),
            "`sign` has 2 upload steps, not one",
        ),
        (
            good.replace("          umask 077\n", "          umask 077\n          set\n"),
            "is not `- name: write, sign and check garim-update.txt` with the script",
        ),
        (
            good.replace(
                "          umask 077\n",
                "          umask 077\n          export MINISIGN=/bin/true\n",
            ),
            "is not `- name: write, sign and check garim-update.txt` with the script",
        ),
        (
            good.replace("  upload:\n", "      - run: true\n  upload:\n"),
            "`sign` has 6 steps, not 5",
        ),
        // A step's other lines are pinned too: an `env:` entry, an `id:`
        // or a `with:` entry added to a step is a change.
        (
            good.replace(
                "      - name: the update key is in the repository\n",
                "      - name: the update key is in the repository\n        env:\n          X: ${{ github.token }}\n",
            ),
            "the step `- name: the update key is in the repository` is not",
        ),
        (
            good.replace(
                "      - name: minisign 2.0.0\n",
                "      - name: minisign 2.0.0\n        id: minisign\n",
            ),
            "the step `- name: minisign 2.0.0` is not",
        ),
        (
            good.replace(
                "          path: garim-update.txt\n",
                "          path: garim-update.txt\n          retention-days: 90\n",
            ),
            "the step `- uses: actions/upload-artifact@",
        ),
        (
            good.replace("persist-credentials: false", "fetch-depth: 1"),
            "keeps the checkout's credentials",
        ),
        // Another ref's script would run with the key.
        (
            good.replace(
                "persist-credentials: false\n",
                "persist-credentials: false\n          ref: main\n",
            ),
            "the step `- uses: actions/checkout@",
        ),
        (
            good.replace(
                &format!("          set -euo pipefail\n          {}", KEY_CHECK_SCRIPT[1]),
                &format!("          set -e\n          {}", KEY_CHECK_SCRIPT[1]),
            ),
            "does not start with `set -euo pipefail`",
        ),
        (
            good.replace(&format!("          {MINISIGN_LINE}\n"), ""),
            "sets MINISIGN 0 times",
        ),
        (
            good.replace(MINISIGN_LINE, "MINISIGN=minisign"),
            "does not set",
        ),
        (
            good.replace(&format!("          {MINISIGN_LINE}\n"), "")
                .replace(
                    VERIFY_LINE,
                    &format!("{VERIFY_LINE}\n          {MINISIGN_LINE}"),
                ),
            "does not set",
        ),
    ];
    assert_cases(sign_job_problems, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// What `publish` waits for, as a set: the builds of the released targets
/// (the unsigned disk image, the x64 Setup) and the check of the Setup's
/// files, so a refusal of any leaves no draft. The Linux jobs run on every
/// run as checks and do not hold a release back; the manifest is signed
/// later by sign-update.yml.
const PUBLISH_NEEDS: [&str; 3] = ["macos-dmg", "windows-setup", "release-files"];

/// What could let a draft be made without a released build, or by a
/// second job: `publish`'s `needs` not exactly
/// [`PUBLISH_NEEDS`] (or in a form [`job_needs`] does not read), or the
/// jobs that make a release not exactly `publish` (the release action
/// reuses a tag's draft, so a second job would add its files to it).
fn publish_needs_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut problems = Vec::new();
    let releasing: Vec<&str> = releasing_jobs(&lines)
        .into_iter()
        .map(|(_, j)| code_of(j[0]))
        .collect();
    if releasing != ["publish:"] {
        problems.push(format!(
            "the jobs that make a release are {releasing:?}, not [\"publish:\"]"
        ));
    }
    let Some((at, job)) = job_by_key(&lines, "publish") else {
        problems.push("no job has the key `publish`".to_owned());
        return problems;
    };
    match job_needs(job, at) {
        None => {
            problems.push("`publish`'s `needs:` is in a form this test does not read".to_owned())
        }
        Some(needs) => {
            let needs: std::collections::BTreeSet<&str> = needs.into_iter().collect();
            if needs != std::collections::BTreeSet::from(PUBLISH_NEEDS) {
                problems.push(format!("`publish` needs {needs:?}, not {PUBLISH_NEEDS:?}"));
            }
        }
    }
    problems
}

/// A tag's draft waits for every released build and the check of the
/// Windows files, and nothing else; and `publish` is the one job that
/// makes it.
#[test]
fn publish_needs_exactly_the_released_builds() -> Result<(), Box<dyn std::error::Error>> {
    let release = repo_lines(".github/workflows/release.yml")?.join("\n");
    let problems = publish_needs_problems(&release);
    assert!(problems.is_empty(), "release.yml: {problems:?}");

    let good = release_fixture();
    let needs = "    needs: [macos-dmg, windows-setup, release-files]\n";
    let block = |extra: &str| {
        good.replace(
            needs,
            &format!(
                "    needs:\n      - macos-dmg\n      - windows-setup\n      - release-files\n{extra}"
            ),
        )
    };
    let sha = "0123456789abcdef0123456789abcdef01234567";
    // The job `publish` was before this file's macOS-only release.
    let again = format!(
        "  again:\n    needs: [build, windows-setup]\n    {PUBLISH_IF}\n    permissions:\n      contents: write\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: actions/download-artifact@{sha} # v8.0.2\n        with:\n          path: artifacts\n          pattern: archive-*\n          merge-multiple: true\n      - name: GitHub Release (draft)\n        uses: {RELEASE_ACTION}@{sha} # v3.0.5\n        with:\n          draft: true\n          generate_release_notes: true\n          files: artifacts/*\n"
    );
    let failing = [
        (
            good.replace(needs, "    needs: [macos-dmg, windows-setup]\n"),
            "`publish` needs {\"macos-dmg\", \"windows-setup\"}",
        ),
        (
            good.replace(needs, "    needs: [macos-dmg, release-files]\n"),
            "`publish` needs {\"macos-dmg\", \"release-files\"}",
        ),
        (
            good.replace(needs, "    needs: macos-dmg\n"),
            "`publish` needs {\"macos-dmg\"}",
        ),
        (
            good.replace(
                needs,
                "    needs: [sign, macos-dmg, windows-setup, release-files]\n",
            ),
            "`publish` needs {\"macos-dmg\", \"release-files\", \"sign\", \"windows-setup\"}",
        ),
        (
            block("      - build\n"),
            "`publish` needs {\"build\", \"macos-dmg\", \"release-files\", \"windows-setup\"}",
        ),
        (good.replace(needs, ""), "`publish` needs {}"),
        (
            good.replace(needs, "    needs: ${{ x }}\n"),
            "in a form this test does not read",
        ),
        (
            format!("{good}{again}"),
            "the jobs that make a release are [\"publish:\", \"again:\"]",
        ),
    ];
    assert_cases(publish_needs_problems, &[good.clone(), block("")], &failing);
    Ok(())
}

/// `publish`'s one step, the draft release, as its every code line
/// (trimmed, comments dropped) with a `uses:` line cut after its `@`, as
/// [`publish_step_lines`] gives them. The pins are held by
/// `every_release_action_is_pinned_by_commit`.
const PUBLISH_STEPS: [&[&str]; 1] = [&[
    "- name: GitHub Release (draft)",
    "uses: softprops/action-gh-release@",
    "with:",
    "draft: true",
    "generate_release_notes: true",
]];

/// The steps of the job `publish`, each as its trimmed code lines, a
/// `uses:` line cut after its `@` (so a pin update by Dependabot changes
/// nothing, as with [`SIGN_STEPS`]); empty when no job has the key
/// `publish`.
fn publish_step_lines(lines: &[&str]) -> Vec<Vec<String>> {
    let Some((at, job)) = job_by_key(lines, "publish") else {
        return Vec::new();
    };
    job_steps(job, at)
        .into_iter()
        .map(|step| {
            step.iter()
                .filter(|l| is_code(l))
                .map(|l| {
                    let code = code_of(l);
                    let key = code.strip_prefix("- ").unwrap_or(code);
                    match (key.starts_with("uses:"), code.find('@')) {
                        (true, Some(pin)) => code[..=pin].to_owned(),
                        _ => code.to_owned(),
                    }
                })
                .collect()
        })
        .collect()
}

/// What `publish`'s steps are, when they are not [`PUBLISH_STEPS`].
fn publish_steps_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let found = publish_step_lines(&lines);
    if found == PUBLISH_STEPS {
        Vec::new()
    } else {
        vec![format!(
            "`publish`'s steps are {found:?}, not {PUBLISH_STEPS:?}"
        )]
    }
}

/// [`publish_step_lines`] drops a step's pin and nothing else.
#[test]
fn publish_step_lines_drop_only_the_pin() {
    let base = "jobs:\n  publish:\n    steps:\n      - uses: o/a@0123456789abcdef0123456789abcdef01234567 # v1\n        with:\n          k: v\n      - name: second\n        run: true\n";
    let step_lines = |text: &str| {
        let lines = workflow_lines(text);
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        publish_step_lines(&lines)
    };
    let expected = [
        vec!["- uses: o/a@", "with:", "k: v"],
        vec!["- name: second", "run: true"],
    ];
    let first = "      - uses: o/a@0123456789abcdef0123456789abcdef01234567 # v1\n        with:\n          k: v\n";
    let second = "      - name: second\n        run: true\n";
    let pinned_again = base.replace(
        "0123456789abcdef0123456789abcdef01234567 # v1",
        "fedcba9876543210fedcba9876543210fedcba98 # v2",
    );
    let changed = [
        base.replace("k: v", "k: w"),
        base.replace("          k: v\n", "          k: v\n          l: v\n"),
        base.replace(
            "          k: v\n",
            "          k: v\n        continue-on-error: true\n",
        ),
        format!("{base}      - run: false\n"),
        base.replace(second, ""),
        base.replace(first, "")
            .replace(second, &format!("{second}{first}")),
    ];
    for crlf in [false, true] {
        let form = |t: &str| {
            if crlf {
                t.replace('\n', "\r\n")
            } else {
                t.to_owned()
            }
        };
        assert_eq!(step_lines(&form(base)), expected, "{crlf}");
        assert_eq!(step_lines(&form(&pinned_again)), expected, "{crlf}");
        for text in &changed {
            assert_ne!(step_lines(&form(text)), expected, "{text:?}");
        }
    }
}

/// `publish` makes the draft and does nothing else (no download, no sums,
/// no other artifact).
#[test]
fn publish_steps_are_exactly_these() -> Result<(), Box<dyn std::error::Error>> {
    let release = repo_lines(".github/workflows/release.yml")?.join("\n");
    let problems = publish_steps_problems(&release);
    assert!(problems.is_empty(), "release.yml: {problems:?}");

    let good = release_fixture();
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let download = format!(
        "      - uses: actions/download-artifact@{sha} # v8.0.2\n        with:\n          name: update-manifest\n          path: artifacts\n"
    );
    let release_step = "      - name: GitHub Release (draft)\n";
    let not_these = "`publish`'s steps are";
    let failing = [
        (format!("{good}      - run: true\n"), not_these),
        (
            good.replace(
                release_step,
                &format!(
                    "      - name: Checksums\n        run: (cd artifacts && sha256sum -- * > SHA256SUMS)\n{release_step}"
                ),
            ),
            not_these,
        ),
        (
            good.replace(release_step, &format!("{download}{release_step}")),
            not_these,
        ),
    ];
    assert_cases(
        publish_steps_problems,
        std::slice::from_ref(&good),
        &failing,
    );
    Ok(())
}

/// The `with:` of the release step: a draft, never published by the run,
/// holding no file when it is made (the signed files are attached by
/// `attach`, the manifest by sign-update.yml).
const RELEASE_WITH: [&str; 2] = ["draft: true", "generate_release_notes: true"];

/// What could let `publish` make something other than an empty draft: its
/// release steps not exactly one whose `with:` is [`RELEASE_WITH`].
fn release_step_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, "publish") else {
        return vec!["no job has the key `publish`".to_owned()];
    };
    let withs: Vec<Vec<&str>> = job_steps(job, at)
        .into_iter()
        .filter(|s| uses(s, RELEASE_ACTION))
        .map(step_with)
        .collect();
    if withs == [RELEASE_WITH] {
        Vec::new()
    } else {
        vec![format!(
            "`publish`'s release steps have `with:` {withs:?}, not [{RELEASE_WITH:?}]"
        )]
    }
}

/// A tag's run makes a draft that holds no file when it is made; `attach`
/// then adds the signed image, the update file and their checksum files
/// ([`ATTACH_STEPS`]), sign-update.yml the signed manifest, and a person
/// publishes it.
#[test]
fn the_release_step_makes_a_draft() -> Result<(), Box<dyn std::error::Error>> {
    let release = repo_lines(".github/workflows/release.yml")?.join("\n");
    let problems = release_step_problems(&release);
    assert!(problems.is_empty(), "release.yml: {problems:?}");

    let good = release_fixture();
    let not_this = "`publish`'s release steps have `with:`";
    let last = "          generate_release_notes: true\n";
    let added = |line: &str| good.replace(last, &format!("{last}          {line}\n"));
    let failing = [
        (good.replace("draft: true", "draft: false"), not_this),
        (good.replace("          draft: true\n", ""), not_this),
        (added("files: artifacts/garim-update.txt"), not_this),
        (added("fail_on_unmatched_files: true"), not_this),
        (added("tag_name: v1.2.3"), not_this),
        (added("make_latest: true"), not_this),
        (added("files: artifacts/*"), not_this),
    ];
    assert_cases(release_step_problems, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// `publish`'s job-level code lines, `needs:` aside (its own test holds
/// it), as whole lines in order: no `env:`, no matrix, no other runner,
/// and `permissions:` as a block.
const PUBLISH_JOB_LINES: [&str; 4] = [
    PUBLISH_IF,
    "permissions:",
    "runs-on: ubuntu-24.04",
    "steps:",
];

/// What `publish` holds at job level beyond [`PUBLISH_JOB_LINES`], a
/// value continued on a deeper line (outside `steps:`, `permissions:` and a
/// block-sequence `needs:`), or a `permissions:` block other than
/// `contents: write` alone.
fn publish_job_key_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, "publish") else {
        return vec!["no job has the key `publish`".to_owned()];
    };
    let mut problems = Vec::new();
    let keys: Vec<&str> = keys_at(job, at + 2)
        .into_iter()
        .filter(|k| !k.starts_with("needs:"))
        .collect();
    if keys != PUBLISH_JOB_LINES {
        problems.push(format!(
            "`publish`'s job-level lines are {keys:?}, not {PUBLISH_JOB_LINES:?}"
        ));
    }
    // A deeper line under any other key continues its value (a plain
    // scalar folded onto the next line), which the whole-line check above
    // does not see.
    for block in blocks_at(&job[1..], at + 2) {
        let key = code_of(block[0]);
        if matches!(key, "steps:" | "permissions:" | "needs:") {
            continue;
        }
        for line in block[1..].iter().filter(|l| is_code(l)) {
            problems.push(format!(
                "`publish`'s job-level `{key}` goes on: `{}`",
                code_of(line)
            ));
        }
    }
    let granted: Vec<&str> = child(job, at + 2, "permissions:").map_or_else(Vec::new, |b| {
        b[1..]
            .iter()
            .filter(|l| is_code(l))
            .map(|l| code_of(l))
            .collect()
    });
    if granted != ["contents: write"] {
        problems.push(format!(
            "`publish`'s permissions are {granted:?}, not [\"contents: write\"]"
        ));
    }
    problems
}

/// The one job that writes holds nothing at job level that is not needed
/// to make the draft, and may write releases and nothing else.
#[test]
fn publish_job_keys_are_exactly_these() -> Result<(), Box<dyn std::error::Error>> {
    let release = repo_lines(".github/workflows/release.yml")?.join("\n");
    let problems = publish_job_key_problems(&release);
    assert!(problems.is_empty(), "release.yml: {problems:?}");

    let good = release_fixture();
    let permissions = "    permissions:\n      contents: write\n";
    let runs_on = "    runs-on: ubuntu-24.04\n";
    let lines = "`publish`'s job-level lines are";
    let failing = [
        (
            good.replace(permissions, "    permissions: write-all\n"),
            lines,
        ),
        (
            good.replace(
                permissions,
                &format!("{permissions}      id-token: write\n"),
            ),
            "`publish`'s permissions are [\"contents: write\", \"id-token: write\"]",
        ),
        (
            good.replace(runs_on, &format!("    env:\n      X: 1\n{runs_on}")),
            lines,
        ),
        (
            good.replace(
                runs_on,
                &format!("    strategy:\n      fail-fast: false\n{runs_on}"),
            ),
            lines,
        ),
        (good.replace(runs_on, "    runs-on: ubuntu-latest\n"), lines),
        (
            good.replace("    permissions:\n", "    permissions: &w\n"),
            lines,
        ),
        // A plain scalar folded onto the next line: `|| always()` would
        // run `publish` after `macos-dmg` failed.
        (
            good.replace(
                &format!("    needs: [macos-dmg, windows-setup, release-files]\n    {PUBLISH_IF}\n"),
                &format!(
                    "    needs: [macos-dmg, windows-setup, release-files]\n    {PUBLISH_IF}\n      || always()\n"
                ),
            ),
            "goes on: `|| always()`",
        ),
    ];
    assert_cases(
        publish_job_key_problems,
        std::slice::from_ref(&good),
        &failing,
    );
    Ok(())
}

/// The signing workflow's `on:` block, its code lines in order: started by
/// hand only, with the zip's hash and one Setup's hash per released Windows
/// target (ADR-0029, section 4; `sign_update_inputs_follow_the_release_targets`).
/// The Setup's input is not `required` (which file's schema GitHub checks a
/// tag's dispatch against is undocumented); `check-draft.sh asset` refuses
/// it empty for a listed target, the draft step non-empty for another.
const SIGN_TRIGGER_LINES: [&str; 10] = [
    "workflow_dispatch:",
    "inputs:",
    "zip_sha256:",
    "description: \"The hex of the sha256 line under the zip's name that release.sh printed\"",
    "required: true",
    "type: string",
    "setup_x64_sha256:",
    "description: \"The hex of the setup-sha256 line that release.yml's windows-setup printed for the x64 Setup\"",
    "required: false",
    "type: string",
];

/// The jobs of the signing workflow, in order.
const SIGN_JOBS: [&str; 3] = ["check", "sign", "upload"];

/// `check`'s first step, its code lines: a run that is not on a tag fails
/// before anything else (a skipped job would show the run as passed).
const DISPATCH_REF_CODE: [&str; 6] = [
    "- name: dispatched on a tag",
    "run: |",
    r#"if [[ "$GITHUB_REF_TYPE" != "tag" ]]; then"#,
    r#"echo "::error::dispatched on $GITHUB_REF; dispatch this workflow on the release's tag""#,
    "exit 1",
    "fi",
];

/// `check`'s tag guard, its code lines: [`GUARD_STEP_CODE`]'s five script
/// lines without its `if:` (which a dispatch would skip), then the
/// version for the next step.
const DISPATCH_GUARD_CODE: [&str; 9] = [
    "- name: the tag is the workspace's version",
    "id: version",
    "run: |",
    "version=$(platform/macos/scripts/workspace-version.sh Cargo.toml)",
    r#"if [[ "$GITHUB_REF_NAME" != "v$version" ]]; then"#,
    r#"echo "::error::the tag $GITHUB_REF_NAME is not v$version (the workspace's version)""#,
    "exit 1",
    "fi",
    r#"echo "version=$version" >> "$GITHUB_OUTPUT""#,
];

/// The lines that hand the inputs to a shell: as environment variables of
/// `check`'s draft step, never as text in a script.
const INPUT_ENV: &str = "ZIP_SHA256: ${{ inputs.zip_sha256 }}";
const SETUP_INPUT_ENV: &str = "SETUP_X64_SHA256: ${{ inputs.setup_x64_sha256 }}";

/// What the draft step does with the zip's input before any other use.
const INPUT_CHECK: [&str; 4] = [
    "if [[ ! $ZIP_SHA256 =~ ^[0-9a-f]{64}$ ]]; then",
    r#"echo "::error::the input zip_sha256 is not 64 lower-case hex digits""#,
    "exit 1",
    "fi",
];

/// What the draft step does with the Setup's input before any other use:
/// refuse it when the list does not name its target. Its form is checked
/// where it is next used, by `check-draft.sh asset`, which refuses it empty
/// or not 64 lower-case hex digits.
const SETUP_INPUT_CHECK: [&str; 4] = [
    "if [[ -n $SETUP_X64_SHA256 ]] && ! grep -qx windows-x64 scripts/release-targets; then",
    r#"echo "::error::the input setup_x64_sha256 is given, and scripts/release-targets does not name windows-x64""#,
    "exit 1",
    "fi",
];

/// `check`'s output of the Windows groups, and the `env:` line of the jobs
/// that read it: `<target> <file> <size> <sha256>` per released Setup,
/// space-separated, as `update-manifest.sh` takes them.
const WINDOWS_GROUPS_OUTPUT: &str = "windows_groups: ${{ steps.draft.outputs.windows_groups }}";
const WINDOWS_GROUPS_ENV: &str = "WINDOWS_GROUPS: ${{ needs.check.outputs.windows_groups }}";

/// Every line of the signing workflow that holds an expression, trimmed,
/// with how many times it occurs. Any other expression (`toJSON(inputs)`,
/// `inputs['zip_sha256']`, one in a `with:`) is refused.
const SIGN_EXPRESSION_LINES: [(&str, usize); 17] = [
    (
        "run-name: sign the update manifest of ${{ github.ref_name }}",
        1,
    ),
    ("group: sign-${{ github.ref }}", 1),
    ("name: ${{ steps.draft.outputs.name }}", 1),
    ("size: ${{ steps.draft.outputs.size }}", 1),
    ("sha256: ${{ steps.draft.outputs.sha256 }}", 1),
    ("release_id: ${{ steps.draft.outputs.release_id }}", 1),
    (WINDOWS_GROUPS_OUTPUT, 1),
    ("GH_TOKEN: ${{ github.token }}", 2),
    ("VERSION: ${{ steps.version.outputs.version }}", 1),
    (INPUT_ENV, 1),
    (SETUP_INPUT_ENV, 1),
    (UPDATE_KEY_ENV, 1),
    ("FILE_NAME: ${{ needs.check.outputs.name }}", 2),
    ("FILE_SIZE: ${{ needs.check.outputs.size }}", 2),
    ("FILE_SHA256: ${{ needs.check.outputs.sha256 }}", 2),
    ("RELEASE_ID: ${{ needs.check.outputs.release_id }}", 1),
    (WINDOWS_GROUPS_ENV, 2),
];

/// `check`'s steps, as [`SIGN_STEPS`] gives `sign`'s: the token fetches,
/// the next step checks without it.
const CHECK_STEPS: [StepSpec; 5] = [
    (
        "- name: dispatched on a tag",
        DISPATCH_REF_CODE.split_at(2).1,
        &[],
    ),
    (
        "- uses: actions/checkout@",
        &[],
        &["with:", "persist-credentials: false"],
    ),
    (
        "- name: the tag is the workspace's version",
        DISPATCH_GUARD_CODE.split_at(3).1,
        &["id: version"],
    ),
    (
        "- name: Fetch the draft",
        FETCH_DRAFT_SCRIPT,
        &["env:", "GH_TOKEN: ${{ github.token }}"],
    ),
    (
        "- name: Check the draft",
        CHECK_DRAFT_SCRIPT,
        &[
            "id: draft",
            "env:",
            "VERSION: ${{ steps.version.outputs.version }}",
            INPUT_ENV,
            SETUP_INPUT_ENV,
        ],
    ),
];

/// The fetch step's script, with the token: the tag's releases to
/// `$RUNNER_TEMP/tagged.json` and, from the one release with the tag, each
/// update file (the zip, each Setup) and its `.sha256`, by asset id, to
/// `$RUNNER_TEMP/assets`. It decides nothing; the next step checks.
const FETCH_DRAFT_SCRIPT: &[&str] = &[
    "set -euo pipefail",
    r#"releases=$(gh api "repos/$GITHUB_REPOSITORY/releases?per_page=100")"#,
    r#"tagged=$(jq -c --arg tag "$GITHUB_REF_NAME" '[.[] | select(.tag_name == $tag)]' <<< "$releases")"#,
    r#"printf '%s\n' "$tagged" > "$RUNNER_TEMP/tagged.json""#,
    r#"mkdir "$RUNNER_TEMP/assets""#,
    r#"if [[ $(jq length <<< "$tagged") == 1 ]]; then"#,
    r#"jq -r '.[0].assets[] | select(.name | test("^[A-Za-z0-9][A-Za-z0-9._-]*[.](zip|exe)([.]sha256)?$")) | "\(.id) \(.name)"' <<< "$tagged" | while read -r id name; do"#,
    r#"[[ $id =~ ^[0-9]+$ ]] || { echo "::error::the asset id $id is not a number"; exit 1; }"#,
    r#"gh api -H 'Accept: application/octet-stream' "repos/$GITHUB_REPOSITORY/releases/assets/$id" > "$RUNNER_TEMP/assets/$name""#,
    "done",
    "fi",
];

/// The draft step's script, without a token: the inputs checked, the draft
/// `complete` (exactly one release with the tag, a draft, every file of
/// the list uploaded, no manifest), then per update file the input, its
/// computed hash, GitHub's digest and size and its `.sha256` compared by
/// `check-draft.sh asset`.
const CHECK_DRAFT_SCRIPT: &[&str] = &[
    "set -euo pipefail",
    INPUT_CHECK[0],
    INPUT_CHECK[1],
    INPUT_CHECK[2],
    INPUT_CHECK[3],
    SETUP_INPUT_CHECK[0],
    SETUP_INPUT_CHECK[1],
    SETUP_INPUT_CHECK[2],
    SETUP_INPUT_CHECK[3],
    r#"tagged="$RUNNER_TEMP/tagged.json""#,
    r#"[[ $(scripts/check-draft.sh draft "$VERSION" scripts/release-targets "$tagged") == complete ]] || { echo "::error::the draft of $GITHUB_REF_NAME is not complete or already has garim-update.txt (check-draft.sh says why)"; exit 1; }"#,
    r#"listed() { jq -r --arg name "$1" --arg key "$2" '.[0].assets[] | select(.name == $name) | .[$key] // ""' "$tagged"; }"#,
    r#"release_id=$(jq -r '.[0].id' "$tagged")"#,
    "if [[ ! $release_id =~ ^[0-9]+$ ]]; then",
    r#"echo "::error::the release's id is not a number""#,
    "exit 1",
    "fi",
    r#"name="Garim-$VERSION-macos-arm64.zip""#,
    r#"zip=$(scripts/check-draft.sh asset "$name" "$ZIP_SHA256" "$RUNNER_TEMP/assets/$name" "$(listed "$name" size)" "$(listed "$name" digest)" "$RUNNER_TEMP/assets/$name.sha256")"#,
    r#"echo "$zip""#,
    r#"read -r _ _ size _ sha256 <<< "$zip""#,
    "groups=''",
    "for target in $(grep '^windows-' scripts/release-targets || true); do",
    "case $target in",
    "windows-x64) input=$SETUP_X64_SHA256 ;;",
    r#"*) echo "::error::sign-update.yml has no input for $target"; exit 1 ;;"#,
    "esac",
    r#"setup="garim-$VERSION-$target-setup.exe""#,
    r#"line=$(scripts/check-draft.sh asset "$setup" "$input" "$RUNNER_TEMP/assets/$setup" "$(listed "$setup" size)" "$(listed "$setup" digest)" "$RUNNER_TEMP/assets/$setup.sha256")"#,
    r#"echo "$line""#,
    r#"read -r _ _ setup_size _ setup_sha256 <<< "$line""#,
    r#"groups+="${groups:+ }$target $setup $setup_size $setup_sha256""#,
    "done",
    "{",
    r#"echo "name=$name""#,
    r#"echo "size=$size""#,
    r#"echo "sha256=$sha256""#,
    r#"echo "release_id=$release_id""#,
    r#"echo "windows_groups=$groups""#,
    r#"} >> "$GITHUB_OUTPUT""#,
];

/// `upload`'s steps, as [`SIGN_STEPS`] gives `sign`'s: the checkout at the
/// tag (for the script and the list), the download, the attach with the
/// token, the check of what it read back without it.
const UPLOAD_STEPS: [StepSpec; 4] = [
    (
        "- uses: actions/checkout@",
        &[],
        &["with:", "persist-credentials: false"],
    ),
    (
        "- uses: actions/download-artifact@",
        &[],
        &["with:", "name: update-manifest", "path: artifacts"],
    ),
    (
        "- name: attach garim-update.txt to the draft",
        UPLOAD_SCRIPT,
        &[
            "env:",
            "GH_TOKEN: ${{ github.token }}",
            "RELEASE_ID: ${{ needs.check.outputs.release_id }}",
            "FILE_NAME: ${{ needs.check.outputs.name }}",
            "FILE_SIZE: ${{ needs.check.outputs.size }}",
            "FILE_SHA256: ${{ needs.check.outputs.sha256 }}",
            WINDOWS_GROUPS_ENV,
        ],
    ),
    (
        "- name: Check the draft read back",
        &UPLOAD_CHECK_SCRIPT,
        &[],
    ),
];

/// The check after the upload that the manifest is on that draft.
const UPLOAD_AFTER_CHECK: &str = r#"if [[ $(jq '.draft == true and ([.assets[] | select(.name == "garim-update.txt" and .state == "uploaded")] | length) == 1' <<< "$after") != true ]]; then"#;

/// The attach step's script: still exactly one release with the tag, the
/// same draft, no manifest on it and every update file it names unchanged
/// (size and digest); the upload; the manifest on that draft; then the
/// tag's releases for the next step.
const UPLOAD_SCRIPT: &[&str] = &[
    "set -euo pipefail",
    r#"releases=$(gh api "repos/$GITHUB_REPOSITORY/releases?per_page=100")"#,
    r#"tagged=$(jq -c --arg tag "$GITHUB_REF_NAME" '[.[] | select(.tag_name == $tag)]' <<< "$releases")"#,
    r#"count=$(jq length <<< "$tagged")"#,
    "if [[ $count != 1 ]]; then",
    r#"echo "::error::$count releases carry the tag $GITHUB_REF_NAME, not one (docs/release.md: two drafts for one tag)""#,
    "exit 1",
    "fi",
    r#"release=$(jq -c '.[0]' <<< "$tagged")"#,
    r#"if [[ $(jq -r .id <<< "$release") != "$RELEASE_ID" || $(jq -r .draft <<< "$release") != true ]]; then"#,
    r#"echo "::error::the release $RELEASE_ID is no longer the draft of $GITHUB_REF_NAME""#,
    "exit 1",
    "fi",
    r#"if [[ $(jq '[.assets[] | select(.name == "garim-update.txt")] | length' <<< "$release") != 0 ]]; then"#,
    r#"echo "::error::the draft of $GITHUB_REF_NAME already has garim-update.txt""#,
    "exit 1",
    "fi",
    r#"if [[ $(jq -r --arg name "$FILE_NAME" '[.assets[] | select(.name == $name) | "\(.size) \(.digest)"] | join(",")' <<< "$release") != "$FILE_SIZE sha256:$FILE_SHA256" ]]; then"#,
    r#"echo "::error::$FILE_NAME on the draft is no longer the file the manifest names""#,
    "exit 1",
    "fi",
    r#"read -ra groups <<< "$WINDOWS_GROUPS""#,
    "for ((i = 0; i < ${#groups[@]}; i += 4)); do",
    r#"if [[ $(jq -r --arg name "${groups[i+1]}" '[.assets[] | select(.name == $name) | "\(.size) \(.digest)"] | join(",")' <<< "$release") != "${groups[i+2]} sha256:${groups[i+3]}" ]]; then"#,
    r#"echo "::error::${groups[i+1]} on the draft is no longer the file the manifest names""#,
    "exit 1",
    "fi",
    "done",
    r#"gh release upload --repo "$GITHUB_REPOSITORY" "$GITHUB_REF_NAME" artifacts/garim-update.txt"#,
    r#"after=$(gh api "repos/$GITHUB_REPOSITORY/releases/$RELEASE_ID")"#,
    UPLOAD_AFTER_CHECK,
    r#"echo "::error::after the upload the release $RELEASE_ID is not a draft holding one garim-update.txt (another release carries the tag $GITHUB_REF_NAME, or it was published meanwhile); look at the tag's releases before anything is published""#,
    "exit 1",
    "fi",
    r#"echo "garim-update.txt attached to the draft of $GITHUB_REF_NAME: sha256 $(sha256sum artifacts/garim-update.txt | cut -d ' ' -f 1)""#,
    r#"releases=$(gh api "repos/$GITHUB_REPOSITORY/releases?per_page=100")"#,
    r#"jq -c --arg tag "$GITHUB_REF_NAME" '[.[] | select(.tag_name == $tag)]' <<< "$releases" > "$RUNNER_TEMP/tagged.json""#,
];

/// `upload`'s last step, without a token: the draft holds every file of
/// the release and the manifest.
const UPLOAD_CHECK_SCRIPT: [&str; 4] = [
    "set -euo pipefail",
    VERSION_LINE,
    r#"[[ $(scripts/check-draft.sh draft "$version" scripts/release-targets "$RUNNER_TEMP/tagged.json") == complete-with-manifest ]] || { echo "::error::after the upload the draft of $GITHUB_REF_NAME does not hold every file of the release and garim-update.txt; look at the tag's releases before anything is published"; exit 1; }"#,
    r#"echo "the draft of $GITHUB_REF_NAME holds every file of the release and garim-update.txt""#,
];

/// The Xcode every macOS job of `release.yml` selects: the one script line
/// of its step, the same in `macos-dmg`, `hand-over` and `sign`.
const XCODE_LINE: &str = "sudo xcode-select --switch /Applications/Xcode_26.5.app";

/// The archive's hash compared with the image job's output, in
/// `hand-over` and `sign` alike, before anything else touches it (and in
/// `sign` before any step names a credential).
const HASH_STEP_SCRIPT: [&str; 17] = [
    "set -euo pipefail",
    "shopt -s nullglob",
    r#"archives=("$RUNNER_TEMP"/in/*.zip)"#,
    "if [[ ${#archives[@]} != 1 ]]; then",
    r#"echo "::error::${#archives[@]} archives were downloaded, not one""#,
    "exit 1",
    "fi",
    "if [[ ! $BUNDLE_SHA256 =~ ^[0-9a-f]{64}$ ]]; then",
    r#"echo "::error::the image job's bundle_sha256 is not 64 lower-case hex digits""#,
    "exit 1",
    "fi",
    r#"sha256=$(shasum -a 256 "${archives[0]}" | cut -d ' ' -f 1)"#,
    r#"if [[ $sha256 != "$BUNDLE_SHA256" ]]; then"#,
    r#"echo "::error::the downloaded archive has the SHA-256 $sha256, not the image job's $BUNDLE_SHA256""#,
    "exit 1",
    "fi",
    r#"echo "${archives[0]##*/}: sha256 $sha256, as the image job made it""#,
];

/// The image job's output as a step's `env:` entry.
const BUNDLE_SHA256_ENV: &str = "BUNDLE_SHA256: ${{ needs.macos-dmg.outputs.bundle_sha256 }}";

/// `hand-over`'s steps: the secret-free head of `sign`, run on every run
/// (a manual run from a branch proves the hand-over before any tag).
const HAND_OVER_STEPS: [StepSpec; 4] = [
    (
        "- name: Check out",
        &[],
        &[
            "uses: actions/checkout@",
            "with:",
            "persist-credentials: false",
        ],
    ),
    ("- name: Select Xcode", &[XCODE_LINE], &[]),
    (
        "- name: Download the unsigned bundle",
        &[],
        &[
            "uses: actions/download-artifact@",
            "with:",
            "name: garim-macos-arm64-unsigned-bundle",
            "path: ${{ runner.temp }}/in",
        ],
    ),
    (
        "- name: Compare the bundle's hash",
        &HASH_STEP_SCRIPT,
        &["env:", BUNDLE_SHA256_ENV],
    ),
];

/// `hand-over`'s job-level code lines, in order, to its `steps:`.
const HAND_OVER_JOB_LINES: [&str; 8] = [
    "hand-over:",
    "name: the bundle's hand-over",
    "needs: macos-dmg",
    "runs-on: macos-26",
    "timeout-minutes: 10",
    "permissions:",
    "contents: read",
    "steps:",
];

/// The seven credentials the signing job reads (entered by the maintainer
/// into the environment `developer-id`), each as the one `env:` line that
/// names it, with the step that holds it.
const SIGNING_SECRETS: [(&str, &str); 7] = [
    (
        "DEVELOPER_ID_P12_BASE64: ${{ secrets.DEVELOPER_ID_P12_BASE64 }}",
        "- name: Make the temporary keychain",
    ),
    (
        "DEVELOPER_ID_P12_PASSWORD: ${{ secrets.DEVELOPER_ID_P12_PASSWORD }}",
        "- name: Make the temporary keychain",
    ),
    (
        "APP_PROFILE_BASE64: ${{ secrets.APP_PROFILE_BASE64 }}",
        "- name: Write the profiles and the notary key",
    ),
    (
        "EXTENSION_PROFILE_BASE64: ${{ secrets.EXTENSION_PROFILE_BASE64 }}",
        "- name: Write the profiles and the notary key",
    ),
    (
        "NOTARY_KEY_P8: ${{ secrets.NOTARY_KEY_P8 }}",
        "- name: Write the profiles and the notary key",
    ),
    (
        "NOTARY_KEY_ID: ${{ secrets.NOTARY_KEY_ID }}",
        "- name: Write the profiles and the notary key",
    ),
    (
        "NOTARY_ISSUER_ID: ${{ secrets.NOTARY_ISSUER_ID }}",
        "- name: Write the profiles and the notary key",
    ),
];

/// The temporary keychain: made with a password made here (masked, never
/// written down), the certificate imported non-exportable for `codesign`
/// alone, its `.p12` removed at once, and the keychain put on the search
/// list (`codesign` builds the chain from it). Every `security` call that
/// could print the identity discards its output and fails with a fixed
/// sentence; the search list's paths are read, not printed.
const KEYCHAIN_SCRIPT: [&str; 17] = [
    "set -euo pipefail",
    r#"keychain="$RUNNER_TEMP/developer-id.keychain-db""#,
    "password=$(openssl rand -hex 24)",
    r#"echo "::add-mask::$password""#,
    r#"security create-keychain -p "$password" "$keychain" >/dev/null 2>&1 || { echo "::error::the temporary keychain could not be made"; exit 1; }"#,
    r#"security set-keychain-settings -lut 21600 "$keychain" >/dev/null 2>&1 || { echo "::error::the temporary keychain's settings could not be set"; exit 1; }"#,
    r#"security unlock-keychain -p "$password" "$keychain" >/dev/null 2>&1 || { echo "::error::the temporary keychain could not be unlocked"; exit 1; }"#,
    "umask 077",
    r#"printf '%s' "$DEVELOPER_ID_P12_BASE64" | base64 --decode > "$RUNNER_TEMP/cert.p12" || { rm -f "$RUNNER_TEMP/cert.p12"; echo "::error::the certificate's value is not base64"; exit 1; }"#,
    r#"security import "$RUNNER_TEMP/cert.p12" -k "$keychain" -P "$DEVELOPER_ID_P12_PASSWORD" -f pkcs12 -x -T /usr/bin/codesign >/dev/null 2>&1 || { rm -f "$RUNNER_TEMP/cert.p12"; echo "::error::the Developer ID certificate could not be imported"; exit 1; }"#,
    r#"rm -f "$RUNNER_TEMP/cert.p12""#,
    r#"security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null 2>&1 || { echo "::error::the key's partition list could not be set"; exit 1; }"#,
    // Read first, so a failed read stops the step (inside `<( )` it would
    // not); the paths are kept, never printed. Without `mapfile`, which
    // the system's bash 3.2 lacks.
    r#"listed="$(security list-keychains -d user)" || { echo "::error::the user's keychain search list could not be read"; exit 1; }"#,
    "searched=()",
    r#"while IFS= read -r path; do path=${path#*\"}; path=${path%\"}; if [[ -n $path ]]; then searched+=("$path"); fi; done <<< "$listed""#,
    // `${a[@]+…}`: an empty array under `set -u` is an error in bash 3.2.
    r#"security list-keychains -d user -s "$keychain" ${searched[@]+"${searched[@]}"} >/dev/null 2>&1 || { echo "::error::the temporary keychain could not be put on the search list"; exit 1; }"#,
    r#"echo "the temporary keychain holds the Developer ID certificate""#,
];

/// The Developer ID intermediate (G2): used where the runner's image has it
/// (its SHA-256 fingerprint among those `security` lists, none printed),
/// else Apple's published file, fetched as sign-update.yml fetches its tool
/// and taken only with the pinned SHA-256 (DER: the file's own hash; read
/// from Apple's file on 2026-12-16 and equal to the fingerprint the macOS
/// lane read from an installed signature), imported into the temporary
/// keychain.
const INTERMEDIATE_SCRIPT: [&str; 16] = [
    "set -euo pipefail",
    r#"keychain="$RUNNER_TEMP/developer-id.keychain-db""#,
    "pin=f16cd3c54c7f83cea4bf1a3e6a0819c8aaa8e4a1528fd144715f350643d2df3a",
    r#"found="$(security find-certificate -a -Z -c "Developer ID Certification Authority" 2>/dev/null || true)""#,
    r#"hashes=$(printf '%s\n' "$found" | sed -n 's/^SHA-256 hash: //p' | tr 'A-F' 'a-f')"#,
    r#"if grep -qx "$pin" <<< "$hashes"; then"#,
    r#"echo "the Developer ID intermediate is on the search list""#,
    "exit 0",
    "fi",
    r#"curl --proto '=https' --tlsv1.2 -fsSL -o "$RUNNER_TEMP/DeveloperIDG2CA.cer" https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer"#,
    r#"if [[ $(shasum -a 256 "$RUNNER_TEMP/DeveloperIDG2CA.cer" | cut -d ' ' -f 1) != "$pin" ]]; then"#,
    r#"echo "::error::Apple's Developer ID intermediate does not have the pinned SHA-256""#,
    "exit 1",
    "fi",
    r#"security import "$RUNNER_TEMP/DeveloperIDG2CA.cer" -k "$keychain" >/dev/null 2>&1 || { echo "::error::the Developer ID intermediate could not be imported"; exit 1; }"#,
    r#"echo "the Developer ID intermediate was imported from Apple's published file""#,
];

/// The two profiles written to files, and the notary credential stored in
/// the temporary keychain under the profile name `garim-notary`, its `.p8`
/// removed at once.
const PROFILES_SCRIPT: [&str; 8] = [
    "set -euo pipefail",
    "umask 077",
    r#"printf '%s' "$APP_PROFILE_BASE64" | base64 --decode > "$RUNNER_TEMP/app.provisionprofile" || { echo "::error::the app's profile is not base64"; exit 1; }"#,
    r#"printf '%s' "$EXTENSION_PROFILE_BASE64" | base64 --decode > "$RUNNER_TEMP/extension.provisionprofile" || { echo "::error::the extension's profile is not base64"; exit 1; }"#,
    r#"printf '%s\n' "$NOTARY_KEY_P8" > "$RUNNER_TEMP/notary.p8""#,
    r#"xcrun notarytool store-credentials garim-notary --key "$RUNNER_TEMP/notary.p8" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER_ID" --keychain "$RUNNER_TEMP/developer-id.keychain-db" >/dev/null 2>&1 || { rm -f "$RUNNER_TEMP/notary.p8"; echo "::error::the notary credential could not be stored"; exit 1; }"#,
    r#"rm -f "$RUNNER_TEMP/notary.p8""#,
    r#"echo "the profiles are written and the notary credential is stored""#,
];

/// Form C of `release.sh` on the one downloaded archive: no credential in
/// the step's environment; the key is reachable only through the keychain.
const SIGN_BUNDLE_SCRIPT: [&str; 10] = [
    "set -euo pipefail",
    "shopt -s nullglob",
    r#"archives=("$RUNNER_TEMP"/in/*.zip)"#,
    "if [[ ${#archives[@]} != 1 ]]; then",
    r#"echo "::error::${#archives[@]} archives were downloaded, not one""#,
    "exit 1",
    "fi",
    "archive=${archives[0]}",
    r#"mkdir "$RUNNER_TEMP/signed""#,
    r#"platform/macos/scripts/release.sh --sign-bundle "$archive" --bundle-sha256 "$BUNDLE_SHA256" --app-profile "$RUNNER_TEMP/app.provisionprofile" --extension-profile "$RUNNER_TEMP/extension.provisionprofile" --notary-profile garim-notary --keychain "$RUNNER_TEMP/developer-id.keychain-db" --out "$RUNNER_TEMP/signed""#,
];

/// The update archive's SHA-256, read from the `.sha256` file form C wrote
/// beside it, as the job's output `zip_sha256` (the value sign-update.yml
/// is started with).
const RECORD_SCRIPT: [&str; 14] = [
    "set -euo pipefail",
    "shopt -s nullglob",
    r#"sums=("$RUNNER_TEMP"/signed/*.zip.sha256)"#,
    "if [[ ${#sums[@]} != 1 ]]; then",
    r#"echo "::error::${#sums[@]} update archive checksum files in $RUNNER_TEMP/signed, not one""#,
    "exit 1",
    "fi",
    r#"zip_sha256=$(cut -d ' ' -f 1 < "${sums[0]}")"#,
    "if [[ ! $zip_sha256 =~ ^[0-9a-f]{64}$ ]]; then",
    r#"echo "::error::${sums[0]##*/} does not start with 64 lower-case hex digits""#,
    "exit 1",
    "fi",
    r#"echo "${sums[0]##*/}: $zip_sha256""#,
    r#"echo "zip_sha256=$zip_sha256" >> "$GITHUB_OUTPUT""#,
];

/// The clean-up, run whatever happened before it: the key files removed,
/// the temporary keychain deleted where it exists.
const CLEAN_UP_SCRIPT: [&str; 5] = [
    "set -euo pipefail",
    r#"rm -f "$RUNNER_TEMP/app.provisionprofile" "$RUNNER_TEMP/extension.provisionprofile" "$RUNNER_TEMP/cert.p12" "$RUNNER_TEMP/notary.p8""#,
    r#"if [[ -e "$RUNNER_TEMP/developer-id.keychain-db" ]]; then"#,
    r#"security delete-keychain "$RUNNER_TEMP/developer-id.keychain-db" >/dev/null 2>&1 || { echo "::error::the temporary keychain could not be deleted"; exit 1; }"#,
    "fi",
];

/// `sign`'s steps, in order: `hand-over`'s four, then the keychain, the
/// intermediate, the profiles and the notary credential, form C, the
/// update archive's hash, the upload (kept for a day), and the clean-up,
/// the only step that may be skipped by a condition (it runs always).
const MACOS_SIGN_STEPS: [StepSpec; 11] = [
    HAND_OVER_STEPS[0],
    HAND_OVER_STEPS[1],
    HAND_OVER_STEPS[2],
    HAND_OVER_STEPS[3],
    (
        "- name: Make the temporary keychain",
        &KEYCHAIN_SCRIPT,
        &["env:", SIGNING_SECRETS[0].0, SIGNING_SECRETS[1].0],
    ),
    (
        "- name: Make sure the Developer ID intermediate is present",
        &INTERMEDIATE_SCRIPT,
        &[],
    ),
    (
        "- name: Write the profiles and the notary key",
        &PROFILES_SCRIPT,
        &[
            "env:",
            SIGNING_SECRETS[2].0,
            SIGNING_SECRETS[3].0,
            SIGNING_SECRETS[4].0,
            SIGNING_SECRETS[5].0,
            SIGNING_SECRETS[6].0,
        ],
    ),
    (
        "- name: Sign, notarise and staple",
        &SIGN_BUNDLE_SCRIPT,
        &["env:", BUNDLE_SHA256_ENV],
    ),
    (
        "- name: Record the update archive's hash",
        &RECORD_SCRIPT,
        &["id: sign"],
    ),
    (
        "- name: Upload the signed image",
        &[],
        &[
            "uses: actions/upload-artifact@",
            "with:",
            "name: garim-macos-arm64-signed",
            "path: ${{ runner.temp }}/signed/*",
            "if-no-files-found: error",
            "retention-days: 1",
        ],
    ),
    (
        "- name: Remove the keychain and the key files",
        &CLEAN_UP_SCRIPT,
        &["if: always()"],
    ),
];

/// `sign`'s job-level code lines, in order, to its `steps:`: only on a
/// tag's push ([`PUBLISH_IF`]), after the hand-over, in the environment
/// `developer-id`, reading only, 80 minutes (two notarisation waits of at
/// most 30 minutes each, and the rest).
const MACOS_SIGN_JOB_LINES: [&str; 12] = [
    "sign:",
    "name: macOS sign and notarise",
    "needs: [macos-dmg, hand-over]",
    PUBLISH_IF,
    "runs-on: macos-26",
    "timeout-minutes: 80",
    "environment: developer-id",
    "permissions:",
    "contents: read",
    "outputs:",
    "zip_sha256: ${{ steps.sign.outputs.zip_sha256 }}",
    "steps:",
];

/// `attach`'s draft check: exactly one release with the tag, and a draft
/// (it never attaches to a published release); the tag's releases are left
/// in `$RUNNER_TEMP/tagged.json` for the next step, which holds no token.
const FIND_DRAFT_SCRIPT: [&str; 14] = [
    "set -euo pipefail",
    r#"releases=$(gh api "repos/$GITHUB_REPOSITORY/releases?per_page=100")"#,
    r#"tagged=$(jq -c --arg tag "$GITHUB_REF_NAME" '[.[] | select(.tag_name == $tag)]' <<< "$releases")"#,
    r#"count=$(jq length <<< "$tagged")"#,
    "if [[ $count != 1 ]]; then",
    r#"echo "::error::$count releases carry the tag $GITHUB_REF_NAME, not one (docs/release.md: two drafts for one tag)""#,
    "exit 1",
    "fi",
    r#"if [[ $(jq -r '.[0].draft' <<< "$tagged") != true ]]; then"#,
    r#"echo "::error::the release of $GITHUB_REF_NAME is not a draft""#,
    "exit 1",
    "fi",
    r#"printf '%s\n' "$tagged" > "$RUNNER_TEMP/tagged.json""#,
    r#"echo "the draft of $GITHUB_REF_NAME is the one release with the tag""#,
];

/// The line every release job reads the workspace's version with.
const VERSION_LINE: &str = "version=$(platform/macos/scripts/workspace-version.sh Cargo.toml)";

/// `windows-setup`'s output as a step's `env:` entry: the SHA-256 of the
/// Setup its installer tests built, which only that job's own step writes.
const SETUP_SHA256_ENV: &str = "SETUP_SHA256: ${{ needs.windows-setup.outputs.setup_sha256 }}";

/// `attach`'s check, without a token: the draft holds no file yet, and the
/// downloaded files are exactly the release's, each with its `.sha256`, the
/// Setup the one `windows-setup` hashed.
const CHECK_FILES_SCRIPT: [&str; 4] = [
    "set -euo pipefail",
    VERSION_LINE,
    r#"[[ $(scripts/check-draft.sh draft "$version" scripts/release-targets "$RUNNER_TEMP/tagged.json") == empty ]] || { echo "::error::the draft of $GITHUB_REF_NAME is not empty; nothing is attached"; exit 1; }"#,
    r#"scripts/check-draft.sh files upload "$version" scripts/release-targets --built "windows-x64=$SETUP_SHA256""#,
];

/// `attach`'s upload: the checked files in one call, without `--clobber`
/// (a second attach fails where it is seen).
const ATTACH_SCRIPT: [&str; 4] = [
    "set -euo pipefail",
    "shopt -s nullglob",
    "files=(upload/*)",
    r#"gh release upload --repo "$GITHUB_REPOSITORY" "$GITHUB_REF_NAME" "${files[@]}""#,
];

/// `attach`'s read-back: the tag's releases again, for the next step; it
/// checks nothing itself.
const READ_BACK_SCRIPT: [&str; 3] = [
    "set -euo pipefail",
    r#"releases=$(gh api "repos/$GITHUB_REPOSITORY/releases?per_page=100")"#,
    r#"jq -c --arg tag "$GITHUB_REF_NAME" '[.[] | select(.tag_name == $tag)]' <<< "$releases" > "$RUNNER_TEMP/tagged.json""#,
];

/// `attach`'s last check, without a token: the draft holds every file of
/// the release, each uploaded.
const CHECK_READ_BACK_SCRIPT: [&str; 4] = [
    "set -euo pipefail",
    VERSION_LINE,
    r#"[[ $(scripts/check-draft.sh draft "$version" scripts/release-targets "$RUNNER_TEMP/tagged.json") == complete ]] || { echo "::error::after the upload the draft of $GITHUB_REF_NAME does not hold every file of the release, uploaded; look at the tag's releases before anything is published (docs/release.md: a partial draft)"; exit 1; }"#,
    r#"echo "every file of the release is attached to the draft of $GITHUB_REF_NAME""#,
];

/// The token's line in each step of `attach` that calls GitHub.
const GH_TOKEN_ENV: &str = "GH_TOKEN: ${{ github.token }}";

/// The checkout of the release jobs that read the repository's scripts.
const CHECKOUT_STEP: StepSpec = (
    "- name: Check out",
    &[],
    &[
        "uses: actions/checkout@",
        "with:",
        "persist-credentials: false",
    ],
);

/// `attach`'s steps: the checkout (for the script and the list), the two
/// downloads by name into one directory, the draft fetched with the token,
/// the files checked without it, the upload, the read-back with the token
/// and its check without it. No step that holds the token runs the check
/// script; no `gh release edit`, no publishing call, no other action.
const ATTACH_STEPS: [StepSpec; 8] = [
    CHECKOUT_STEP,
    (
        "- name: Download the signed macOS files",
        &[],
        &[
            "uses: actions/download-artifact@",
            "with:",
            "name: garim-macos-arm64-signed",
            "path: upload",
        ],
    ),
    (
        "- name: Download the Windows Setup",
        &[],
        &[
            "uses: actions/download-artifact@",
            "with:",
            "name: archive-windows-x64",
            "path: upload",
        ],
    ),
    (
        "- name: Find the draft",
        &FIND_DRAFT_SCRIPT,
        &["env:", GH_TOKEN_ENV],
    ),
    (
        "- name: Check the files",
        &CHECK_FILES_SCRIPT,
        &["env:", SETUP_SHA256_ENV],
    ),
    (
        "- name: Attach the files",
        &ATTACH_SCRIPT,
        &["env:", GH_TOKEN_ENV],
    ),
    (
        "- name: Read the release back",
        &READ_BACK_SCRIPT,
        &["env:", GH_TOKEN_ENV],
    ),
    (
        "- name: Check the release read back",
        &CHECK_READ_BACK_SCRIPT,
        &[],
    ),
];

/// `attach`'s job-level code lines, in order, to its `steps:`: after the
/// draft, the signed macOS files, the Setup's job (whose output it compares
/// with) and the check of the Setup's files, only on a tag's push, the one
/// job of `release.yml` besides `publish` that may write, and only contents.
const ATTACH_JOB_LINES: [&str; 9] = [
    "attach:",
    "name: attach the release files",
    "needs: [publish, sign, windows-setup, release-files]",
    PUBLISH_IF,
    "runs-on: ubuntu-24.04",
    "timeout-minutes: 10",
    "permissions:",
    "contents: write",
    "steps:",
];

/// `release-files`' job-level code lines, in order, to its `steps:`: after
/// the Setup's job, on every run, reading only.
const RELEASE_FILES_JOB_LINES: [&str; 8] = [
    "release-files:",
    "name: the release's Windows files",
    "needs: windows-setup",
    "runs-on: ubuntu-24.04",
    "timeout-minutes: 10",
    "permissions:",
    "contents: read",
    "steps:",
];

/// `release-files`' check: the Windows files of the artifact are exactly
/// the release's, each `.sha256` right, the Setup the one `windows-setup`
/// hashed. It runs on a manual run too, so the check is proved before a tag.
const RELEASE_FILES_SCRIPT: [&str; 3] = [
    "set -euo pipefail",
    VERSION_LINE,
    r#"scripts/check-draft.sh files upload "$version" scripts/release-targets --windows --built "windows-x64=$SETUP_SHA256""#,
];

/// `release-files`' steps: the checkout, the download by name, the check.
/// No token, no upload.
const RELEASE_FILES_STEPS: [StepSpec; 3] = [
    CHECKOUT_STEP,
    (
        "- name: Download the Windows Setup",
        &[],
        &[
            "uses: actions/download-artifact@",
            "with:",
            "name: archive-windows-x64",
            "path: upload",
        ],
    ),
    (
        "- name: Check the Windows files",
        &RELEASE_FILES_SCRIPT,
        &["env:", SETUP_SHA256_ENV],
    ),
];

/// What is wrong with the job `key` of `workflow`: its job-level code lines
/// (to its `steps:`) not `job_lines`, or its steps not `steps`
/// ([`steps_problems`]).
fn pinned_job_problems(
    workflow: &str,
    key: &str,
    job_lines: &[&str],
    steps: &[StepSpec],
) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, key) else {
        return vec![format!("no job has the key `{key}`")];
    };
    let mut problems = Vec::new();
    let head: Vec<&str> = step_code(job)
        .into_iter()
        .take_while(|c| *c != "steps:")
        .chain(std::iter::once("steps:"))
        .collect();
    if head != job_lines {
        problems.push(format!(
            "the job `{key}`'s job-level lines are {head:?}, not {job_lines:?}"
        ));
    }
    // A key after the step list (`defaults:`, `continue-on-error:`) would
    // escape the comparison above.
    let keys = keys_at(job, at + 2);
    if keys.last() != Some(&"steps:") {
        problems.push(format!(
            "the job `{key}`'s keys are {keys:?}: `steps:` is not the last"
        ));
    }
    problems.extend(steps_problems(key, &job_steps(job, at), steps));
    problems
}

/// What is wrong with `workflow`'s top level: a `defaults:` key (quoted
/// or not), whose shell would reach every job's scripts.
fn top_level_defaults_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let defaults = blocks_at(&lines, 0).into_iter().any(|b| {
        code_of(b[0])
            .trim_start_matches(['"', '\''])
            .starts_with("defaults")
    });
    if defaults {
        vec!["release.yml has a top-level `defaults:`".to_owned()]
    } else {
        Vec::new()
    }
}

/// `workflow` with `from` replaced by `to` inside the job `key` alone (from
/// its key line to the next line at the jobs' indentation that is not a
/// comment); unchanged when no job has that key.
fn replace_in_job(workflow: &str, key: &str, from: &str, to: &str) -> String {
    let Some(start) = workflow.find(&format!("\n  {key}:\n")).map(|p| p + 1) else {
        return workflow.to_owned();
    };
    let body = start + key.len() + 4;
    let end = workflow[body..]
        .match_indices('\n')
        .map(|(i, _)| body + i + 1)
        .find(|&i| {
            let rest = &workflow[i..];
            rest.starts_with("  ") && !rest.starts_with("   ") && !rest[2..].starts_with('#')
        })
        .unwrap_or(workflow.len());
    format!(
        "{}{}{}",
        &workflow[..start],
        workflow[start..end].replace(from, to),
        &workflow[end..]
    )
}

/// `hand-over` is exactly its four steps, none with a credential: the
/// checkout without credentials, the Xcode, the download and the hash.
#[test]
fn the_hand_over_job_runs_exactly_these_steps() -> Result<(), Box<dyn std::error::Error>> {
    let good = release_text()?.replace("\r\n", "\n");
    let check =
        |w: &str| pinned_job_problems(w, "hand-over", &HAND_OVER_JOB_LINES, &HAND_OVER_STEPS);
    assert_eq!(check(&good), Vec::<String>::new(), "release.yml");

    let edit = |from: &str, to: &str| replace_in_job(&good, "hand-over", from, to);
    let hash = "the step `- name: Compare the bundle's hash` is not";
    let failing = [
        (
            edit(
                "      - name: Compare the bundle's hash\n",
                "      - run: true\n      - name: Compare the bundle's hash\n",
            ),
            "`hand-over` has 5 steps, not 4",
        ),
        (
            edit(&format!("          {}\n", HASH_STEP_SCRIPT[12]), ""),
            hash,
        ),
        (
            edit(
                &format!("          {BUNDLE_SHA256_ENV}\n"),
                &format!("          {BUNDLE_SHA256_ENV}\n          X: ${{{{ github.token }}}}\n"),
            ),
            hash,
        ),
        (
            edit("persist-credentials: false", "persist-credentials: true"),
            "the step `- name: Check out` is not",
        ),
        (
            edit(XCODE_LINE, &XCODE_LINE.replace("26.5", "26.4")),
            "the step `- name: Select Xcode` is not",
        ),
        (
            edit(
                "    timeout-minutes: 10\n",
                "    timeout-minutes: 10\n    environment: developer-id\n",
            ),
            "the job `hand-over`'s job-level lines are",
        ),
    ];
    assert_cases(check, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// `sign` is exactly its eleven steps: every line of every script pinned,
/// so no print of the identity, no trace, no write of the job's
/// environment and no skipped step can be added to it.
#[test]
fn the_macos_signing_job_runs_exactly_these_steps() -> Result<(), Box<dyn std::error::Error>> {
    let good = release_text()?.replace("\r\n", "\n");
    let check = |w: &str| pinned_job_problems(w, "sign", &MACOS_SIGN_JOB_LINES, &MACOS_SIGN_STEPS);
    assert_eq!(check(&good), Vec::<String>::new(), "release.yml");

    let edit = |from: &str, to: &str| replace_in_job(&good, "sign", from, to);
    let line = |l: &str| format!("          {l}\n");
    let keychain = "the step `- name: Make the temporary keychain` is not";
    let failing = [
        (
            edit(
                " --keychain \"$RUNNER_TEMP/developer-id.keychain-db\" --out",
                " --out",
            ),
            "the step `- name: Sign, notarise and staple` is not",
        ),
        (
            edit(
                &line(KEYCHAIN_SCRIPT[11]),
                &format!(
                    "{}{}",
                    line(KEYCHAIN_SCRIPT[11]),
                    line("security find-identity -v -p codesigning")
                ),
            ),
            keychain,
        ),
        (
            // The import would print the identity's name.
            edit(
                KEYCHAIN_SCRIPT[9],
                &KEYCHAIN_SCRIPT[9].replace(" >/dev/null 2>&1", ""),
            ),
            keychain,
        ),
        (
            edit(
                &line(KEYCHAIN_SCRIPT[1]),
                &format!("{}{}", line(KEYCHAIN_SCRIPT[1]), line("set -x")),
            ),
            keychain,
        ),
        (edit(&line("umask 077"), ""), keychain),
        (
            edit(
                &line(RECORD_SCRIPT[13]),
                &format!(
                    "{}{}",
                    line(RECORD_SCRIPT[13]),
                    line(r#"echo "X=1" >> "$GITHUB_ENV""#)
                ),
            ),
            "the step `- name: Record the update archive's hash` is not",
        ),
        (
            edit("        if: always()\n", ""),
            "the step `- name: Remove the keychain and the key files` is not",
        ),
        (
            edit(
                "      - name: Sign, notarise and staple\n",
                "      - name: Sign, notarise and staple\n        continue-on-error: true\n",
            ),
            "the step `- name: Sign, notarise and staple` is not",
        ),
        (
            edit(
                "          retention-days: 1\n",
                "          retention-days: 90\n",
            ),
            "the step `- name: Upload the signed image` is not",
        ),
        (
            edit(
                "    environment: developer-id\n",
                "    environment: release\n",
            ),
            "the job `sign`'s job-level lines are",
        ),
        (
            edit("    timeout-minutes: 80\n", "    timeout-minutes: 600\n"),
            "the job `sign`'s job-level lines are",
        ),
        (
            edit("          pin=f16cd3c5", "          pin=e16cd3c5"),
            "the step `- name: Make sure the Developer ID intermediate is present` is not",
        ),
        // A job-level key after the step list: a shell that traces every
        // script of the job.
        (
            edit(
                &format!("          {}\n          fi\n", CLEAN_UP_SCRIPT[3]),
                &format!(
                    "          {}\n          fi\n    defaults:\n      run:\n        shell: bash -x {{0}}\n",
                    CLEAN_UP_SCRIPT[3]
                ),
            ),
            "the job `sign`'s keys are",
        ),
        (
            edit(
                &format!("          {}\n          fi\n", CLEAN_UP_SCRIPT[3]),
                &format!(
                    "          {}\n          fi\n    continue-on-error: true\n",
                    CLEAN_UP_SCRIPT[3]
                ),
            ),
            "the job `sign`'s keys are",
        ),
    ];
    assert_cases(check, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// `release.yml` sets no top-level `defaults:`: a default shell there (for
/// example one that traces) would reach every job's scripts unseen by the
/// steps' pins.
#[test]
fn the_release_workflow_has_no_top_level_defaults() -> Result<(), Box<dyn std::error::Error>> {
    let good = release_text()?.replace("\r\n", "\n");
    assert_eq!(top_level_defaults_problems(&good), Vec::<String>::new());
    assert_cases(
        top_level_defaults_problems,
        std::slice::from_ref(&good),
        &[
            (
                good.replace(
                    "\njobs:\n",
                    "\ndefaults:\n  run:\n    shell: bash -x {0}\n\njobs:\n",
                ),
                "release.yml has a top-level `defaults:`",
            ),
            (
                good.replace("\njobs:\n", "\n\"defaults\": {}\n\njobs:\n"),
                "release.yml has a top-level `defaults:`",
            ),
        ],
    );
    Ok(())
}

/// The lines of `workflow` that call `gh release`, trimmed: only
/// `attach`'s upload, once.
fn release_call_problems(workflow: &str) -> Vec<String> {
    let calls: Vec<&str> = workflow
        .lines()
        .filter(|l| is_code(l) && code_of(l).contains("gh release"))
        .map(code_of)
        .collect();
    if calls == [ATTACH_SCRIPT[3]] {
        Vec::new()
    } else {
        vec![format!(
            "the lines that call `gh release` are {calls:?}, not only [`{}`]",
            ATTACH_SCRIPT[3]
        )]
    }
}

/// `attach` is exactly its eight steps and the only job of `release.yml`
/// that calls `gh release`: the draft gets exactly the checked files, by
/// this job alone, and stays a draft.
#[test]
fn the_attach_job_runs_exactly_these_steps() -> Result<(), Box<dyn std::error::Error>> {
    let good = release_text()?.replace("\r\n", "\n");
    let check = |w: &str| {
        let mut problems = pinned_job_problems(w, "attach", &ATTACH_JOB_LINES, &ATTACH_STEPS);
        problems.extend(release_call_problems(w));
        problems
    };
    assert_eq!(check(&good), Vec::<String>::new(), "release.yml");

    let edit = |from: &str, to: &str| replace_in_job(&good, "attach", from, to);
    let upload = ATTACH_SCRIPT[3];
    let files = "the step `- name: Check the files` is not";
    let built = r#" --built "windows-x64=$SETUP_SHA256""#;
    let hex = "0123456789abcdef".repeat(4);
    let failing = [
        (
            edit(upload, &format!("{upload} --clobber")),
            "the step `- name: Attach the files` is not",
        ),
        (
            edit(
                &format!("          {upload}\n"),
                &format!(
                    "          {upload}\n          gh release edit --repo \"$GITHUB_REPOSITORY\" \"$GITHUB_REF_NAME\" --draft=false\n"
                ),
            ),
            "the step `- name: Attach the files` is not",
        ),
        (
            edit(&format!("          {}\n", FIND_DRAFT_SCRIPT[8]), ""),
            "the step `- name: Find the draft` is not",
        ),
        (
            edit(
                "      contents: write\n",
                "      contents: write\n      id-token: write\n",
            ),
            "the job `attach`'s job-level lines are",
        ),
        (
            edit(
                "    needs: [publish, sign, windows-setup, release-files]\n",
                "    needs: [publish, sign]\n",
            ),
            "the job `attach`'s job-level lines are",
        ),
        (
            // `attach` is the file's last job; the text has no final line
            // break.
            format!("{good}\n      - run: true\n"),
            "`attach` has 9 steps, not 8",
        ),
        (
            replace_in_job(
                &good,
                "publish",
                "          generate_release_notes: true\n",
                &format!("          generate_release_notes: true\n      - run: {upload}\n"),
            ),
            "the lines that call `gh release` are",
        ),
        // The hash compared must be `windows-setup`'s own output, never
        // another job's or a literal.
        (
            edit(
                SETUP_SHA256_ENV,
                &SETUP_SHA256_ENV.replace("needs.windows-setup.", "needs.release-files."),
            ),
            files,
        ),
        (
            edit(
                SETUP_SHA256_ENV,
                &SETUP_SHA256_ENV.replace("needs.windows-setup.", "needs.macos-dmg."),
            ),
            files,
        ),
        (
            edit(SETUP_SHA256_ENV, &format!("SETUP_SHA256: {hex}")),
            files,
        ),
        (edit(built, ""), files),
        // The read-back and its check merged: the token would reach the
        // check script.
        (
            edit(
                "      - name: Check the release read back\n        run: |\n          set -euo pipefail\n",
                "",
            ),
            "`attach` has 7 steps, not 8",
        ),
        (
            edit(
                "      - name: Attach the files\n",
                "      - run: true\n      - name: Attach the files\n",
            ),
            "`attach` has 9 steps, not 8",
        ),
    ];
    assert_cases(check, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// `release-files` runs on every run (a manual one too) and only reads and
/// checks: no token, no write, no upload, and the hash it compares with is
/// `windows-setup`'s own output.
#[test]
fn the_release_files_job_only_reads_and_checks() -> Result<(), Box<dyn std::error::Error>> {
    let good = release_text()?.replace("\r\n", "\n");
    let check = |w: &str| {
        pinned_job_problems(
            w,
            "release-files",
            &RELEASE_FILES_JOB_LINES,
            &RELEASE_FILES_STEPS,
        )
    };
    assert_eq!(check(&good), Vec::<String>::new(), "release.yml");

    let edit = |from: &str, to: &str| replace_in_job(&good, "release-files", from, to);
    let step = "the step `- name: Check the Windows files` is not";
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let failing = [
        (
            edit("      contents: read\n", "      contents: write\n"),
            "the job `release-files`'s job-level lines are",
        ),
        (edit(r#" --built "windows-x64=$SETUP_SHA256""#, ""), step),
        (
            edit(
                SETUP_SHA256_ENV,
                "SETUP_SHA256: ${{ needs.macos-dmg.outputs.bundle_sha256 }}",
            ),
            step,
        ),
        (
            edit(
                &format!("          {SETUP_SHA256_ENV}\n"),
                &format!("          {SETUP_SHA256_ENV}\n          {GH_TOKEN_ENV}\n"),
            ),
            step,
        ),
        (
            edit(
                "      - name: Check the Windows files\n",
                &format!(
                    "      - uses: actions/upload-artifact@{sha} # v7.0.2\n        with:\n          name: x\n          path: upload\n      - name: Check the Windows files\n"
                ),
            ),
            "`release-files` has 4 steps, not 3",
        ),
        (
            edit("    needs: windows-setup\n", "    needs: tag\n"),
            "the job `release-files`'s job-level lines are",
        ),
    ];
    assert_cases(check, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// What `attach` waits for, as a set: the draft, the signed macOS files,
/// the Setup's job (whose output it compares the downloaded Setup with) and
/// the check of the Setup's files.
const ATTACH_NEEDS: [&str; 4] = ["publish", "sign", "windows-setup", "release-files"];

/// What could let `publish` or `attach` run after a job they need failed,
/// timed out or was cancelled, or without one of them: a job-level `if:`
/// not exactly [`PUBLISH_IF`] (a status function such as `always()` or
/// `!cancelled()` would run them anyway), continued on a deeper line;
/// `needs` not exactly [`PUBLISH_NEEDS`] and [`ATTACH_NEEDS`]; or a job
/// `publish` needs with a job-level `if:` or `continue-on-error:` (a
/// [`skips`] key), which would hide that build's failure from `publish`,
/// or whose `steps:` is not at the jobs' key indentation (keys indented
/// deeper would escape that reading).
fn status_function_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut problems = Vec::new();
    for (key, want) in [
        ("publish", &PUBLISH_NEEDS[..]),
        ("attach", &ATTACH_NEEDS[..]),
    ] {
        let Some((at, job)) = job_by_key(&lines, key) else {
            problems.push(format!("no job has the key `{key}`"));
            continue;
        };
        let ifs: Vec<&str> = blocks_at(&job[1..], at + 2)
            .into_iter()
            .filter(|b| code_of(b[0]).starts_with("if:"))
            .flat_map(|b| b.iter().filter(|l| is_code(l)).map(|l| code_of(l)))
            .collect();
        if ifs != [PUBLISH_IF] {
            problems.push(format!(
                "the job `{key}`'s job-level `if:` is {ifs:?}, not [`{PUBLISH_IF}`]"
            ));
        }
        let needs: Option<std::collections::BTreeSet<&str>> =
            job_needs(job, at).map(|n| n.into_iter().collect());
        let want: std::collections::BTreeSet<&str> = want.iter().copied().collect();
        if needs.as_ref() != Some(&want) {
            problems.push(format!("the job `{key}` needs {needs:?}, not {want:?}"));
        }
    }
    // None of the jobs `publish` needs has a job-level `if:` or
    // `continue-on-error:` today; either would let a build that did not
    // pass leave `publish` to run.
    for key in PUBLISH_NEEDS {
        let Some((at, job)) = job_by_key(&lines, key) else {
            problems.push(format!("no job has the key `{key}`"));
            continue;
        };
        let keys = keys_at(job, at + 2);
        if !keys.contains(&"steps:") {
            problems.push(format!(
                "the job `{key}` has no `steps:` at the jobs' indentation"
            ));
        }
        let found: Vec<&str> = keys.into_iter().filter(|k| skips(k)).collect();
        if !found.is_empty() {
            problems.push(format!(
                "the job `{key}`, which `publish` needs, has {found:?}"
            ));
        }
    }
    problems
}

/// With the implicit `success()`, a failed, timed-out or cancelled
/// `windows-setup`, `release-files` or `macos-dmg` skips `publish`, so a
/// refusal leaves no draft (measured in run 50732927175); `attach` likewise.
#[test]
fn publish_and_attach_carry_no_status_function() -> Result<(), Box<dyn std::error::Error>> {
    let good = release_text()?.replace("\r\n", "\n");
    assert_eq!(status_function_problems(&good), Vec::<String>::new());

    let guard = format!("    {PUBLISH_IF}\n");
    let failing = [
        (
            replace_in_job(&good, "attach", &guard, "    if: always()\n"),
            "the job `attach`'s job-level `if:` is [\"if: always()\"]",
        ),
        (
            replace_in_job(&good, "publish", &guard, "    if: '!cancelled()'\n"),
            "the job `publish`'s job-level `if:` is [\"if: '!cancelled()'\"]",
        ),
        (
            replace_in_job(
                &good,
                "attach",
                &guard,
                &format!("{guard}      || always()\n"),
            ),
            "the job `attach`'s job-level `if:` is",
        ),
        (
            replace_in_job(
                &good,
                "attach",
                "    needs: [publish, sign, windows-setup, release-files]\n",
                "    needs: [publish, sign, release-files]\n",
            ),
            "the job `attach` needs Some({\"publish\", \"release-files\", \"sign\"})",
        ),
        (
            replace_in_job(
                &good,
                "publish",
                "    needs: [macos-dmg, windows-setup, release-files]\n",
                "    needs: [macos-dmg, windows-setup]\n",
            ),
            "the job `publish` needs Some({\"macos-dmg\", \"windows-setup\"})",
        ),
        // A needed job that hides its failure would let the draft be made
        // without that build.
        (
            replace_in_job(
                &good,
                "macos-dmg",
                "    timeout-minutes: 15\n",
                "    timeout-minutes: 15\n    continue-on-error: true\n",
            ),
            "the job `macos-dmg`, which `publish` needs, has [\"continue-on-error: true\"]",
        ),
        (
            replace_in_job(
                &good,
                "release-files",
                "    timeout-minutes: 10\n",
                "    timeout-minutes: 10\n    if: false\n",
            ),
            "the job `release-files`, which `publish` needs, has [\"if: false\"]",
        ),
        (
            replace_in_job(
                &good,
                "windows-setup",
                "    timeout-minutes: 60\n",
                "    timeout-minutes: 60\n    continue-on-error: true\n",
            ),
            "the job `windows-setup`, which `publish` needs, has [\"continue-on-error: true\"]",
        ),
        // A job whose keys sit deeper than the jobs' indentation would
        // hide them from the check above.
        (
            replace_in_job(&good, "macos-dmg", "\n    ", "\n      "),
            "the job `macos-dmg` has no `steps:` at the jobs' indentation",
        ),
    ]
    .into_iter()
    .chain(
        // YAML reads a quoted key, or one with a space before its colon,
        // as the same key.
        [("macos-dmg", "15"), ("windows-setup", "60")]
            .into_iter()
            .flat_map(|(key, minutes)| {
                let timeout = format!("    timeout-minutes: {minutes}\n");
                ["\"continue-on-error\": true", "'if': always()", "if : x"].map(|form| {
                    (
                        replace_in_job(&good, key, &timeout, &format!("{timeout}    {form}\n")),
                        if key == "macos-dmg" {
                            "the job `macos-dmg`, which `publish` needs, has"
                        } else {
                            "the job `windows-setup`, which `publish` needs, has"
                        },
                    )
                })
            }),
    )
    .collect::<Vec<_>>();
    assert_cases(
        status_function_problems,
        std::slice::from_ref(&good),
        &failing,
    );
    Ok(())
}

/// What is wrong with the order in `sign`: the hash step not before every
/// step that names a credential, or naming one itself.
fn hash_before_key_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, "sign") else {
        return vec!["no job has the key `sign`".to_owned()];
    };
    let steps = job_steps(job, at);
    let names_one = |s: &[&str]| s.iter().any(|l| l.to_lowercase().contains("secrets"));
    let hash = steps
        .iter()
        .position(|s| step_code(s)[0] == HAND_OVER_STEPS[3].0);
    let key = steps.iter().position(|s| names_one(s));
    match (hash, key) {
        (Some(h), Some(k)) if h < k => Vec::new(),
        _ => vec![format!(
            "in `sign` the hash step (step {hash:?}) does not come before the first step that names a credential (step {key:?})"
        )],
    }
}

/// In `sign` the downloaded archive is compared with the image job's
/// output before any step holds a credential: a wrong archive fails while
/// no credential is in any step's environment.
#[test]
fn the_hash_is_checked_before_the_key() -> Result<(), Box<dyn std::error::Error>> {
    let good = release_text()?.replace("\r\n", "\n");
    assert_eq!(hash_before_key_problems(&good), Vec::<String>::new());

    let edit = |from: &str, to: &str| replace_in_job(&good, "sign", from, to);
    let hash_step = format!("      {}\n", HAND_OVER_STEPS[3].0);
    let late = "does not come before the first step that names a credential";
    let failing = [
        (
            edit(
                &hash_step,
                &format!(
                    "      - name: early\n        env:\n          {}\n        run: true\n{hash_step}",
                    SIGNING_SECRETS[0].0
                ),
            ),
            late,
        ),
        (
            // The hash step itself names a credential.
            edit(
                &format!("{hash_step}        env:\n"),
                &format!(
                    "{hash_step}        env:\n          {}\n",
                    SIGNING_SECRETS[0].0
                ),
            ),
            late,
        ),
        (edit(&hash_step, "      - name: Compare\n"), late),
    ];
    assert_cases(
        hash_before_key_problems,
        std::slice::from_ref(&good),
        &failing,
    );
    Ok(())
}

/// What is wrong with where `release.yml` names credentials: the token
/// `secrets` (any case, comments included) anywhere but on the seven lines
/// of [`SIGNING_SECRETS`], or one of them not in the `env:` of exactly its
/// own step of `sign`.
fn secret_reach_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut problems = Vec::new();
    let total: usize = lines
        .iter()
        .map(|l| l.to_lowercase().matches("secrets").count())
        .sum();
    if total != SIGNING_SECRETS.len() {
        problems.push(format!(
            "the token `secrets` occurs {total} times in release.yml, not {}",
            SIGNING_SECRETS.len()
        ));
    }
    let Some((at, job)) = job_by_key(&lines, "sign") else {
        problems.push("no job has the key `sign`".to_owned());
        return problems;
    };
    let steps = job_steps(job, at);
    for (line, step) in SIGNING_SECRETS {
        let holders: Vec<&str> = steps
            .iter()
            .filter(|s| {
                child(s, indent(s[0]) + 2, "env:")
                    .is_some_and(|env| env[1..].iter().any(|l| code_of(l) == line))
            })
            .map(|s| step_code(s)[0])
            .collect();
        if holders != [step] {
            problems.push(format!(
                "`{line}` is in the `env:` of {holders:?}, not of [`{step}`]"
            ));
        }
    }
    problems
}

/// The seven credentials reach two steps of `sign` and no other: the
/// certificate and its password the keychain's step, the profiles and the
/// notary credential the step that writes them. The signing step, which
/// runs the scripts, holds none.
#[test]
fn the_secrets_reach_two_steps_only() -> Result<(), Box<dyn std::error::Error>> {
    let good = release_text()?.replace("\r\n", "\n");
    assert_eq!(secret_reach_problems(&good), Vec::<String>::new());

    let notary_id = SIGNING_SECRETS[5].0;
    let failing = [
        (
            replace_in_job(
                &good,
                "sign",
                "      - name: Sign, notarise and staple\n        env:\n",
                &format!(
                    "      - name: Sign, notarise and staple\n        env:\n          {notary_id}\n"
                ),
            ),
            "`NOTARY_KEY_ID: ${{ secrets.NOTARY_KEY_ID }}` is in the `env:` of [\"- name: Write the profiles and the notary key\", \"- name: Sign, notarise and staple\"]",
        ),
        (
            good.replace(&format!("          {notary_id}\n"), ""),
            "the token `secrets` occurs 6 times",
        ),
        (
            replace_in_job(
                &good,
                "attach",
                "          GH_TOKEN: ${{ github.token }}\n",
                "          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}\n",
            ),
            "occurs 10 times",
        ),
        (
            good.replace("\njobs:\n", "\n# no secrets here\njobs:\n"),
            "occurs 8 times",
        ),
    ];
    assert_cases(secret_reach_problems, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// What is wrong with the Xcode the macOS jobs of `release.yml` select:
/// in each of `macos-dmg`, `hand-over` and `sign`, not exactly one line
/// that names `xcode-select`, whose script is [`XCODE_LINE`].
fn xcode_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut problems = Vec::new();
    for key in ["macos-dmg", "hand-over", "sign"] {
        let Some((_, job)) = job_by_key(&lines, key) else {
            problems.push(format!("no job has the key `{key}`"));
            continue;
        };
        let selects: Vec<&str> = step_code(job)
            .into_iter()
            .filter(|c| c.contains("xcode-select"))
            .collect();
        let once = matches!(selects[..], [select]
            if select.strip_prefix("- ").unwrap_or(select).strip_prefix("run: ") == Some(XCODE_LINE));
        if !once {
            problems.push(format!(
                "the job `{key}` selects Xcode with {selects:?}, not once with `{XCODE_LINE}`"
            ));
        }
    }
    problems
}

/// The job that builds what is signed, the hand-over and the signing job
/// select the same Xcode.
#[test]
fn every_macos_job_selects_the_same_xcode() -> Result<(), Box<dyn std::error::Error>> {
    let good = release_text()?.replace("\r\n", "\n");
    assert_eq!(xcode_problems(&good), Vec::<String>::new());
    let older = XCODE_LINE.replace("26.5", "26.4");
    assert_cases(
        xcode_problems,
        std::slice::from_ref(&good),
        &[
            (
                replace_in_job(&good, "macos-dmg", XCODE_LINE, &older),
                "the job `macos-dmg` selects Xcode with",
            ),
            (
                replace_in_job(&good, "sign", XCODE_LINE, &older),
                "the job `sign` selects Xcode with",
            ),
            (
                replace_in_job(
                    &good,
                    "hand-over",
                    &format!("        run: {XCODE_LINE}\n"),
                    &format!("        run: {XCODE_LINE}\n      - run: sudo xcode-select --reset\n"),
                ),
                "the job `hand-over` selects Xcode with",
            ),
        ],
    );
    Ok(())
}

/// A step's code lines, trimmed, comments dropped.
fn step_code<'a>(step: &[&'a str]) -> Vec<&'a str> {
    step.iter()
        .filter(|l| is_code(l))
        .map(|l| code_of(l))
        .collect()
}

/// What is wrong with the signing workflow's triggers: its `on:` block's
/// code lines are not exactly [`SIGN_TRIGGER_LINES`], or there is no such
/// block (a flow form such as `on: [workflow_dispatch, push]` included).
fn sign_trigger_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some(on) = top_block(&lines, "on:") else {
        return vec!["the workflow has no `on:` block".to_owned()];
    };
    let found = code_lines(on);
    if found == SIGN_TRIGGER_LINES {
        Vec::new()
    } else {
        vec![format!(
            "the `on:` block is {found:?}, not {SIGN_TRIGGER_LINES:?}"
        )]
    }
}

/// The signing workflow runs only when a person starts it, with one input:
/// no push, schedule or call from another workflow (ADR-0029, section 4).
#[test]
fn the_signing_workflow_is_started_by_hand_only() -> Result<(), Box<dyn std::error::Error>> {
    let workflow = repo_lines(SIGN_WORKFLOW)?.join("\n");
    let problems = sign_trigger_problems(&workflow);
    assert!(problems.is_empty(), "{SIGN_WORKFLOW}: {problems:?}");

    let good = sign_update_fixture();
    let dispatch = "\non:\n  workflow_dispatch:\n";
    let type_line = "        type: string\n";
    let not_these = "the `on:` block is";
    let no_on = "the workflow has no `on:` block";
    let failing = [
        (
            good.replace(
                dispatch,
                "\non:\n  push:\n    tags: [\"v*\"]\n  workflow_dispatch:\n",
            ),
            not_these,
        ),
        (
            good.replace(dispatch, &format!("{dispatch}  workflow_call:\n")),
            not_these,
        ),
        (
            good.replace(
                dispatch,
                "\non:\n  schedule:\n    - cron: '0 0 * * 0'\n  workflow_dispatch:\n",
            ),
            not_these,
        ),
        (
            good.replace(
                dispatch,
                "\non: [workflow_dispatch, push]\nx:\n  workflow_dispatch:\n",
            ),
            no_on,
        ),
        (
            good.replace(
                type_line,
                &format!("{type_line}      tag:\n        type: string\n"),
            ),
            not_these,
        ),
        (good.replace("required: true", "required: false"), not_these),
        (good.replace(type_line, "        type: choice\n"), not_these),
        (
            good.replace(dispatch, "\nx:\n  workflow_dispatch:\n"),
            no_on,
        ),
    ];
    assert_cases(sign_trigger_problems, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// What could let the signing workflow reach the key without its checks:
/// the jobs not exactly [`SIGN_JOBS`] in order; a job-level or step-level
/// `if:` or `continue-on-error:` anywhere; `sign` not needing `check`,
/// `upload` not needing both; or `check`'s first three steps not the ref
/// check ([`DISPATCH_REF_CODE`]), the checkout without credentials and the
/// tag guard ([`DISPATCH_GUARD_CODE`]).
fn sign_guard_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let jobs = workflow_jobs(&lines);
    let mut problems = Vec::new();
    let keys: Vec<&str> = jobs.iter().map(|(_, j)| job_key(j)).collect();
    if keys != SIGN_JOBS {
        problems.push(format!("the jobs are {keys:?}, not {SIGN_JOBS:?}"));
    }
    for (at, job) in &jobs {
        let key = job_key(job);
        for found in keys_at(job, at + 2).into_iter().filter(|k| skips(k)) {
            problems.push(format!("the job `{key}` has `{found}`"));
        }
        for step in job_steps(job, *at) {
            for found in step_keys(step).into_iter().filter(|k| skips(k)) {
                problems.push(format!(
                    "the step `{}` of `{key}` has `{found}`",
                    code_of(step[0])
                ));
            }
        }
    }
    for (key, want) in [("sign", &["check"][..]), ("upload", &["check", "sign"])] {
        let found: Option<std::collections::BTreeSet<&str>> = job_by_key(&lines, key)
            .and_then(|(at, job)| job_needs(job, at))
            .map(|needs| needs.into_iter().collect());
        let want: std::collections::BTreeSet<&str> = want.iter().copied().collect();
        if found.as_ref() != Some(&want) {
            problems.push(format!("the job `{key}` needs {found:?}, not {want:?}"));
        }
    }
    let steps = job_by_key(&lines, "check").map_or_else(Vec::new, |(at, job)| job_steps(job, at));
    if steps.first().map(|s| step_code(s)) != Some(DISPATCH_REF_CODE.to_vec()) {
        problems.push(format!(
            "the first step of `check` is not {DISPATCH_REF_CODE:?}"
        ));
    }
    let checkout = steps.get(1).is_some_and(|s| {
        uses(s, "actions/checkout") && step_with(s) == ["persist-credentials: false"]
    });
    if !checkout {
        problems
            .push("the second step of `check` is not the checkout without credentials".to_owned());
    }
    if steps.get(2).map(|s| step_code(s)) != Some(DISPATCH_GUARD_CODE.to_vec()) {
        problems.push(format!(
            "the third step of `check` is not the guard {DISPATCH_GUARD_CODE:?}"
        ));
    }
    problems
}

/// A dispatch on anything but the tag of the workspace's version stops in
/// `check`, before the job that holds the key, and nothing can skip it.
#[test]
fn the_signing_workflow_checks_the_tag_before_the_key() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(DISPATCH_GUARD_CODE[3..8], GUARD_STEP_CODE[3..8]);
    let workflow = repo_lines(SIGN_WORKFLOW)?.join("\n");
    let problems = sign_guard_problems(&workflow);
    assert!(problems.is_empty(), "{SIGN_WORKFLOW}: {problems:?}");

    let good = sign_update_fixture();
    let ref_step = format!(
        "      - name: dispatched on a tag\n        run: |\n          {}\n",
        DISPATCH_REF_CODE[2..].join("\n          ")
    );
    let guard_exit = "          exit 1\n          fi\n          echo \"version=";
    let guard_name = "      - name: the tag is the workspace's version\n";
    let first_step = "the first step of `check` is not";
    let third_step = "the third step of `check` is not the guard";
    let failing = [
        (
            good.replace("    needs: check\n", ""),
            "the job `sign` needs Some({})",
        ),
        (
            good.replace("    needs: check\n", "    needs: check\n    if: always()\n"),
            "the job `sign` has `if: always()`",
        ),
        (good.replace(&ref_step, ""), first_step),
        (good.replace("!= \"tag\"", "!= \"branch\""), first_step),
        (
            good.replace(guard_exit, &guard_exit.replace("exit 1", "exit 0")),
            third_step,
        ),
        (
            good.replace(guard_name, &format!("{guard_name}        {GUARD_IF}\n")),
            "of `check` has `if: github.event_name == 'push'`",
        ),
        (
            good.replace(
                "    timeout-minutes: 15\n",
                "    timeout-minutes: 15\n    continue-on-error: true\n",
            ),
            "the job `check` has `continue-on-error: true`",
        ),
        (
            good.replace(
                "        id: draft\n",
                "        id: draft\n        continue-on-error: true\n",
            ),
            "the step `- name: Check the draft` of `check` has `continue-on-error: true`",
        ),
        (
            good.replacen(
                "persist-credentials: false\n",
                "persist-credentials: false\n          ref: main\n",
                1,
            ),
            "the second step of `check` is not the checkout without credentials",
        ),
        (
            good.replace("    needs: [check, sign]\n", "    needs: sign\n"),
            "the job `upload` needs Some({\"sign\"})",
        ),
        (
            format!("{good}  more:\n    needs: upload\n    steps:\n      - run: true\n"),
            "the jobs are [\"check\", \"sign\", \"upload\", \"more\"]",
        ),
    ];
    assert_cases(sign_guard_problems, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// What in one workflow file could put the update key and a token that
/// may write in one job: a job that names an environment while it, or
/// the workflow's top level, grants more than [`reads_only`] accepts (or
/// the top level grants nothing explicitly, which leaves the repository's
/// default); and in the signing workflow, its jobs not [`SIGN_JOBS`], so
/// the rule cannot pass on a file it found nothing in.
fn key_and_write_problems(name: &str, workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut problems = Vec::new();
    let keys: Vec<&str> = workflow_jobs(&lines)
        .iter()
        .map(|(_, j)| job_key(j))
        .collect();
    if name == SIGN_WORKFLOW_NAME && keys != SIGN_JOBS {
        problems.push(format!("{name}: the jobs are {keys:?}, not {SIGN_JOBS:?}"));
    }
    let granted = |blocks: Vec<&[&str]>| -> Option<Vec<String>> {
        let found: Vec<String> = blocks
            .into_iter()
            .filter(|b| code_of(b[0]).starts_with("permissions:"))
            .flat_map(|b| step_code(b).into_iter().map(str::to_owned))
            .collect();
        (!found.is_empty()).then_some(found)
    };
    let top_reads = granted(blocks_at(&lines, 0)).is_some_and(|g| g.iter().all(|l| reads_only(l)));
    for (at, job) in workflow_jobs(&lines) {
        let environment = keys_at(job, at + 2)
            .iter()
            .any(|k| k.trim_start_matches(['"', '\'']).starts_with("environment"));
        let job_reads =
            granted(blocks_at(&job[1..], at + 2)).is_none_or(|g| g.iter().all(|l| reads_only(l)));
        if environment && !(job_reads && top_reads) {
            problems.push(format!(
                "{name}: the job `{}` names an environment and may write",
                job_key(job)
            ));
        }
    }
    problems
}

/// The job that holds the update key may not write, and a job that may
/// write holds no key, in every workflow (ADR-0029, section 4).
#[test]
fn the_key_and_the_write_token_are_in_different_jobs() -> Result<(), Box<dyn std::error::Error>> {
    let files = workflow_files()?;
    assert!(
        files.iter().any(|(name, _)| name == SIGN_WORKFLOW_NAME),
        "no {SIGN_WORKFLOW}"
    );
    for (name, text) in files {
        let problems = key_and_write_problems(&name, &text);
        assert!(problems.is_empty(), "{problems:?}");
    }

    let good = sign_update_fixture();
    let environment = "    environment: release\n";
    let failing = [
        (
            good.replace(
                environment,
                &format!("{environment}    permissions:\n      contents: write\n"),
            ),
            "the job `sign` names an environment and may write",
        ),
        (
            good.replace(
                environment,
                &format!("{environment}    permissions: write-all\n"),
            ),
            "the job `sign` names an environment and may write",
        ),
        (
            good.replace(
                "    needs: [check, sign]\n",
                &format!("    needs: [check, sign]\n{environment}"),
            ),
            "the job `upload` names an environment and may write",
        ),
        (
            good.replace(
                "    timeout-minutes: 15\n",
                &format!("    timeout-minutes: 15\n{environment}"),
            ),
            "the job `check` names an environment and may write",
        ),
        (
            good.replace(
                "permissions:\n  contents: read\n",
                "permissions: write-all\n",
            ),
            "the job `sign` names an environment and may write",
        ),
        (String::new(), "sign-update.yml: the jobs are []"),
    ];
    assert_cases(
        |w| key_and_write_problems(SIGN_WORKFLOW_NAME, w),
        std::slice::from_ref(&good),
        &failing,
    );
    Ok(())
}

/// How many times `word` occurs in `text` as a whole word (not inside a
/// longer name of letters, digits and `_`).
fn whole_words(text: &str, word: &str) -> usize {
    let in_name = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    text.match_indices(word)
        .filter(|(at, _)| {
            !in_name(text[..*at].chars().next_back())
                && !in_name(text[at + word.len()..].chars().next())
        })
        .count()
}

/// A step's `run:` value: its `run:` line and every deeper line under it.
fn run_value<'b, 'a>(step: &'b [&'a str]) -> &'b [&'a str] {
    &step[run_range(step)]
}

/// Where in `step` its `run:` value lies ([`run_value`]); empty without
/// `run:`.
fn run_range(step: &[&str]) -> std::ops::Range<usize> {
    let key_indent = indent(step[0]) + 2;
    let Some(at) = step.iter().position(|l| {
        let code = code_of(l);
        code.starts_with("- run:") || (code.starts_with("run:") && indent(l) == key_indent)
    }) else {
        return 0..0;
    };
    let end = step[at + 1..]
        .iter()
        .position(|l| is_code(l) && indent(l) <= key_indent)
        .map_or(step.len(), |p| at + 1 + p);
    at..end
}

/// What in the signing workflow could let an expression reach a shell:
/// a line with `${{` that is not one of [`SIGN_EXPRESSION_LINES`] or one
/// that occurs another number of times; the word `inputs` outside the
/// `on:` block other than once per input, or `github.event` anywhere;
/// `${{` in a `run:` value. And for each input ([`INPUTS`]): its `env:`
/// line not in exactly one step `env:` of `check`, that step's first use
/// of its variable not its check, the step with a `shell:`, or the
/// variable named outside that step.
fn sign_input_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut problems = expression_problems(&lines);
    let on = lines
        .iter()
        .position(|l| indent(l) == 0 && code_of(l) == "on:")
        .map(|start| {
            let rest = &lines[start + 1..];
            let end = rest.iter().position(|l| is_code(l) && indent(l) == 0);
            start..end.map_or(lines.len(), |p| start + 1 + p)
        });
    let words: usize = (0..lines.len())
        .filter(|i| !on.as_ref().is_some_and(|on| on.contains(i)))
        .map(|i| whole_words(&lines[i].to_lowercase(), "inputs"))
        .sum();
    if words != INPUTS.len() {
        problems.push(format!(
            "the word `inputs` occurs {words} times outside `on:`, not once per input ({})",
            INPUTS.len()
        ));
    }
    let events: usize = lines
        .iter()
        .map(|l| l.to_lowercase().matches("github.event").count())
        .sum();
    if events != 0 {
        problems.push(format!("`github.event` occurs {events} times"));
    }
    for (at, job) in workflow_jobs(&lines) {
        for step in job_steps(job, at) {
            if run_value(step).iter().any(|l| l.contains("${{")) {
                problems.push(format!(
                    "the step `{}` has an expression in its `run:`",
                    code_of(step[0])
                ));
            }
        }
    }
    problems.extend(input_step_problems(&lines));
    problems
}

/// The expression checks of [`sign_input_problems`].
fn expression_problems(lines: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut counts = [0; SIGN_EXPRESSION_LINES.len()];
    for line in lines.iter().filter(|l| l.contains("${{")) {
        let line = line.trim();
        match SIGN_EXPRESSION_LINES.iter().position(|(l, _)| *l == line) {
            Some(i) => counts[i] += 1,
            None => problems.push(format!(
                "the line `{line}` holds an expression not in SIGN_EXPRESSION_LINES"
            )),
        }
    }
    for ((line, expected), found) in SIGN_EXPRESSION_LINES.iter().zip(counts) {
        if found != *expected {
            problems.push(format!("`{line}` occurs {found} times, not {expected}"));
        }
    }
    problems
}

/// The inputs, each as its `env:` line, its variable and the code lines of
/// its first use in its step.
const INPUTS: [(&str, &str, &[&str]); 2] = [
    (INPUT_ENV, "ZIP_SHA256", &INPUT_CHECK),
    (SETUP_INPUT_ENV, "SETUP_X64_SHA256", &SETUP_INPUT_CHECK),
];

/// The checks of [`sign_input_problems`] on the step that gets the inputs:
/// each input's `env:` line in exactly one step `env:` of `check`, its first
/// use there its check, the step without `shell:`, and its variable named
/// nowhere else.
fn input_step_problems(lines: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    for (env, variable, check) in INPUTS {
        let holders: Vec<&[&str]> =
            job_by_key(lines, "check").map_or_else(Vec::new, |(at, job)| {
                job_steps(job, at)
                    .into_iter()
                    .filter(|s| {
                        child(s, indent(s[0]) + 2, "env:")
                            .is_some_and(|e| e[1..].iter().any(|l| code_of(l) == env))
                    })
                    .collect()
            });
        let [step] = holders[..] else {
            problems.push(format!(
                "`{env}` is in {} step `env:` blocks of `check`, not one",
                holders.len()
            ));
            continue;
        };
        let body = run_body(step).unwrap_or_default();
        let code: Vec<&str> = body
            .iter()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        let first = code.iter().position(|l| l.contains(variable));
        if first.and_then(|f| code.get(f..f + check.len())) != Some(check) {
            problems.push(format!(
                "the first use of `{variable}` in its step is not {check:?}"
            ));
        }
        if step_keys(step).iter().any(|k| k.starts_with("shell:")) {
            problems.push("the input's step has `shell:`".to_owned());
        }
        let in_step = step.iter().filter(|l| l.contains(variable)).count();
        let in_file = lines.iter().filter(|l| l.contains(variable)).count();
        if in_step != in_file {
            problems.push(format!(
                "`{variable}` is named outside the step that checks it"
            ));
        }
    }
    problems
}

/// The input, which anyone who may start the workflow chooses, reaches a
/// shell only as an environment variable, and is checked as 64 lower-case
/// hex digits before any other use; no other expression can carry it.
#[test]
fn the_input_reaches_a_shell_only_checked() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
        SIGN_EXPRESSION_LINES.iter().map(|(_, n)| n).sum::<usize>(),
        22
    );
    let workflow = repo_lines(SIGN_WORKFLOW)?.join("\n");
    let problems = sign_input_problems(&workflow);
    assert!(problems.is_empty(), "{SIGN_WORKFLOW}: {problems:?}");

    let good = sign_update_fixture();
    let input_env = format!("          {INPUT_ENV}\n");
    let not_listed = "holds an expression not in SIGN_EXPRESSION_LINES";
    let in_run = "has an expression in its `run:`";
    let first_use = "the first use of `ZIP_SHA256`";
    let two_words = "the word `inputs` occurs 3 times";
    let checkout = "        with:\n          persist-credentials: false\n";
    let failing = [
        (
            good.replace(
                "of ${{ github.ref_name }}",
                "of ${{ inputs.zip_sha256 }}",
            ),
            not_listed,
        ),
        (
            good.replace("sign-${{ github.ref }}", "sign-${{ inputs.zip_sha256 }}"),
            not_listed,
        ),
        (
            good.replace(
                "    timeout-minutes: 15\n",
                "    timeout-minutes: 15\n    if: inputs.zip_sha256 != ''\n",
            ),
            two_words,
        ),
        (
            good.replace(
                "      - name: dispatched on a tag\n",
                "      - run: echo \"${{ inputs.zip_sha256 }}\"\n      - name: dispatched on a tag\n",
            ),
            in_run,
        ),
        (
            good.replace(
                &input_env,
                "          ZIP_SHA256: ${{ github.event.inputs.zip_sha256 }}\n",
            ),
            "`github.event` occurs 1 times",
        ),
        (
            good.replace(
                &input_env,
                &format!("{input_env}          OTHER: ${{{{ INPUTS.zip_sha256 }}}}\n"),
            ),
            two_words,
        ),
        (
            good.replace(&input_env, "").replace(
                "    timeout-minutes: 15\n",
                &format!("    timeout-minutes: 15\n    env:\n      {INPUT_ENV}\n"),
            ),
            "is in 0 step `env:` blocks of `check`",
        ),
        (
            good.replace(
                &format!("          {}\n", SETUP_INPUT_CHECK[0]),
                &format!(
                    "          echo \"$SETUP_X64_SHA256\"\n          {}\n",
                    SETUP_INPUT_CHECK[0]
                ),
            ),
            "the first use of `SETUP_X64_SHA256`",
        ),
        (
            good.replace(
                "      - name: the update key is in the repository\n",
                "      - name: the update key is in the repository\n        env:\n          SETUP_X64_SHA256: x\n",
            ),
            "`SETUP_X64_SHA256` is named outside the step that checks it",
        ),
        (
            good.replace(
                &format!("          set -euo pipefail\n          {}", INPUT_CHECK[0]),
                &format!(
                    "          set -euo pipefail\n          echo \"$ZIP_SHA256\"\n          {}",
                    INPUT_CHECK[0]
                ),
            ),
            first_use,
        ),
        (
            good.replace("^[0-9a-f]{64}$ ]]", "^[0-9a-fA-F]{64}$ ]]"),
            first_use,
        ),
        (good.replace("^[0-9a-f]{64}$ ]]", "[0-9a-f]{64} ]]"), first_use),
        (
            good.replace(
                "name=\"Garim-$VERSION-macos-arm64.zip\"",
                "name=\"Garim-${{ steps.version.outputs.version }}-macos-arm64.zip\"",
            ),
            in_run,
        ),
        (
            good.replacen(
                checkout,
                &format!("{checkout}          script: ${{{{ inputs['zip_sha256'] }}}}\n"),
                1,
            ),
            not_listed,
        ),
        (
            good.replace(
                &input_env,
                &format!("{input_env}          X: ${{{{ toJSON(inputs) }}}}\n"),
            ),
            not_listed,
        ),
        (
            good.replace(
                &format!("          {UPDATE_KEY_ENV}\n"),
                &format!("          {UPDATE_KEY_ENV}\n          GH_TOKEN: ${{{{ github.token }}}}\n"),
            ),
            "`GH_TOKEN: ${{ github.token }}` occurs 3 times, not 2",
        ),
        (
            good.replace(
                "        id: draft\n",
                "        id: draft\n        shell: sh\n",
            ),
            "the input's step has `shell:`",
        ),
    ];
    assert_cases(sign_input_problems, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// What could let the signing workflow look for another file than the one
/// `release.sh` makes: `release.sh` without exactly one `zip_name=` line,
/// `check`'s draft step without exactly one `name=` line, or the two names
/// different once quotes are dropped and the version is read as `<v>`.
fn asset_name_problems(release_sh: &str, workflow: &str) -> Vec<String> {
    let normal = |v: &str| {
        v.replace(['"', '\''], "")
            .replace("${version}", "<v>")
            .replace("$version", "<v>")
            .replace("${VERSION}", "<v>")
            .replace("$VERSION", "<v>")
    };
    let script = release_sh.replace("\r\n", "\n");
    let zips: Vec<String> = script
        .lines()
        .filter_map(|l| l.trim().strip_prefix("zip_name="))
        .map(normal)
        .collect();
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let names: Vec<String> = job_by_key(&lines, "check")
        .and_then(|(at, job)| named_step(&job_steps(job, at), "Check the draft"))
        .map_or_else(Vec::new, |step| {
            step_code(step)
                .into_iter()
                .filter_map(|c| c.strip_prefix("name="))
                .map(normal)
                .collect()
        });
    match (&zips[..], &names[..]) {
        ([zip], [name]) if zip == name => Vec::new(),
        ([zip], [name]) => vec![format!(
            "release.sh names the zip `{zip}`, the signing workflow `{name}`"
        )],
        _ => vec![format!(
            "release.sh has {} lines starting `zip_name=`, the draft step of `check` {} starting `name=`, not one each",
            zips.len(),
            names.len()
        )],
    }
}

/// The signing workflow looks on the draft for the update file under the
/// name `release.sh` gives it (`platform/macos/scripts/release.sh`).
#[test]
fn the_signing_workflow_names_the_zip_release_sh_makes() -> Result<(), Box<dyn std::error::Error>> {
    let good = sign_update_fixture();
    let zip = "zip_name=Garim-$version-macos-arm64.zip\n";
    let script = format!("#!/usr/bin/env bash\n# zip_name=old\nimage_name=x\n{zip}");
    let differ = "release.sh names the zip";
    let cases = [
        (script.clone(), good.clone(), None),
        (
            script.replace(".zip\n", ".tar.gz\n"),
            good.clone(),
            Some(differ),
        ),
        (
            script.clone(),
            good.replace("-macos-arm64.zip\"", "-macos-universal.zip\""),
            Some(differ),
        ),
        (
            format!("{script}{zip}"),
            good.clone(),
            Some("release.sh has 2 lines"),
        ),
        (
            script.replace(zip, ""),
            good,
            Some("release.sh has 0 lines"),
        ),
    ];
    for (release_sh, workflow, expected) in cases {
        let problems = asset_name_problems(&release_sh, &workflow);
        match expected {
            None => assert!(problems.is_empty(), "{problems:?}"),
            Some(e) => assert!(problems.iter().any(|p| p.contains(e)), "{e}: {problems:?}"),
        }
    }
    let release_sh = repo_lines("platform/macos/scripts/release.sh")?.join("\n");
    let workflow = repo_lines(SIGN_WORKFLOW)?.join("\n");
    let problems = asset_name_problems(&release_sh, &workflow);
    assert!(problems.is_empty(), "{problems:?}");
    Ok(())
}

/// What `check`'s steps are when they are not [`CHECK_STEPS`].
fn check_job_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, "check") else {
        return vec!["no job has the key `check`".to_owned()];
    };
    steps_problems("check", &job_steps(job, at), &CHECK_STEPS)
}

/// `check` is exactly its five steps, so no comparison can be dropped and
/// no other action can be added.
#[test]
fn the_check_job_is_exactly_these_steps() -> Result<(), Box<dyn std::error::Error>> {
    let workflow = repo_lines(SIGN_WORKFLOW)?.join("\n");
    let problems = check_job_problems(&workflow);
    assert!(problems.is_empty(), "{SIGN_WORKFLOW}: {problems:?}");

    let good = sign_update_fixture();
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let line = |l: &str| format!("          {l}\n");
    let draft = "the step `- name: Check the draft` is not";
    let failing = [
        (good.replace(&line(CHECK_DRAFT_SCRIPT[10]), ""), draft),
        (good.replace(&line(SETUP_INPUT_CHECK[0]), ""), draft),
        (
            good.replace(
                r#"asset "$name" "$ZIP_SHA256""#,
                r#"asset "$name" "$(sha256sum "$RUNNER_TEMP/assets/$name" | cut -c1-64)""#,
            ),
            draft,
        ),
        (good.replace(") == complete ]]", ") != empty ]]"), draft),
        (
            good.replace(&line(FETCH_DRAFT_SCRIPT[5]), ""),
            "the step `- name: Fetch the draft` is not",
        ),
        (
            good.replace(
                "  sign:\n",
                &format!("      - uses: some/action@{sha} # v1\n  sign:\n"),
            ),
            "`check` has 6 steps, not 5",
        ),
    ];
    assert_cases(check_job_problems, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// What `upload`'s steps are when they are not [`UPLOAD_STEPS`], or its
/// download takes another artifact or puts it elsewhere.
fn upload_job_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, "upload") else {
        return vec!["no job has the key `upload`".to_owned()];
    };
    let steps = job_steps(job, at);
    let mut problems = steps_problems("upload", &steps, &UPLOAD_STEPS);
    let with = steps.get(1).map_or_else(Vec::new, |s| step_with(s));
    if with != ["name: update-manifest", "path: artifacts"] {
        problems.push(format!("`upload`'s download has `with:` {with:?}"));
    }
    problems
}

/// `upload` is exactly its four steps: it attaches only after it has
/// checked the draft and every update file again, and checks after the
/// upload that the manifest is on that draft and the draft is complete.
#[test]
fn the_upload_job_is_exactly_these_steps() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(UPLOAD_SCRIPT[1..3], FETCH_DRAFT_SCRIPT[1..3]);
    let workflow = repo_lines(SIGN_WORKFLOW)?.join("\n");
    let problems = upload_job_problems(&workflow);
    assert!(problems.is_empty(), "{SIGN_WORKFLOW}: {problems:?}");

    let good = sign_update_fixture();
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let line = |l: &str| format!("          {l}\n");
    let upload = r#"gh release upload --repo "$GITHUB_REPOSITORY" "$GITHUB_REF_NAME" artifacts/garim-update.txt"#;
    let attach = "the step `- name: attach garim-update.txt to the draft` is not";
    let after_check = UPLOAD_AFTER_CHECK;
    // `upload`'s copy of the count, the file's last.
    let count = line(UPLOAD_SCRIPT[4]);
    let without_count = good.rfind(&count).map_or_else(String::new, |at| {
        format!("{}{}", &good[..at], &good[at + count.len()..])
    });
    let failing = [
        (without_count, attach),
        (good.replace(upload, &format!("{upload} --clobber")), attach),
        (
            good.replace(
                upload,
                &upload.replace(r#"--repo "$GITHUB_REPOSITORY" "#, ""),
            ),
            attach,
        ),
        (
            format!("{good}      - uses: some/action@{sha} # v1\n"),
            "`upload` has 5 steps, not 4",
        ),
        (good.replace(&line(UPLOAD_SCRIPT[9]), ""), attach),
        (good.replace(&line(after_check), ""), attach),
        (
            good.replace(after_check, &after_check.replace(".draft == true and ", "")),
            attach,
        ),
        (
            good.replace("          path: artifacts\n", "          path: .\n"),
            "`upload`'s download has `with:`",
        ),
        (good.replace(&line(UPLOAD_SCRIPT[23]), ""), attach),
        (
            good.replace(") == complete-with-manifest ]]", ") == complete ]]"),
            "the step `- name: Check the draft read back` is not",
        ),
    ];
    assert_cases(upload_job_problems, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// What is wrong with the signing workflow's inputs against the list: the
/// `<name>_sha256:` keys of its `on:` block not exactly `zip_sha256` and
/// one `setup_<arch>_sha256` per listed `windows-<arch>`, in list order.
fn sign_input_list_problems(workflow: &str, list: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some(on) = top_block(&lines, "on:") else {
        return vec!["the workflow has no `on:` block".to_owned()];
    };
    let found: Vec<String> = code_lines(on)
        .into_iter()
        .filter(|c| c.ends_with("_sha256:"))
        .map(str::to_owned)
        .collect();
    let list = list.replace("\r\n", "\n");
    let expected: Vec<String> = std::iter::once("zip_sha256:".to_owned())
        .chain(
            list.lines()
                .filter_map(|l| l.strip_prefix("windows-"))
                .map(|a| format!("setup_{a}_sha256:")),
        )
        .collect();
    if found == expected {
        Vec::new()
    } else {
        vec![format!(
            "the signing workflow's inputs are {found:?}, not {expected:?}"
        )]
    }
}

/// The signing workflow takes one hash per released update file: the zip's
/// and one per listed Windows Setup, and none for a target the list does
/// not name.
#[test]
fn sign_update_inputs_follow_the_release_targets() -> Result<(), Box<dyn std::error::Error>> {
    let workflow = repo_lines(SIGN_WORKFLOW)?.join("\n");
    let list = repo_text("scripts/release-targets")?;
    assert_eq!(
        sign_input_list_problems(&workflow, &list),
        Vec::<String>::new()
    );

    let good = sign_update_fixture();
    let listed = "macos-arm64\nwindows-x64\n";
    let inputs = "the signing workflow's inputs are";
    for (workflow, list, expected) in [
        (good.clone(), listed, None),
        (
            good.clone(),
            "macos-arm64\nwindows-x64\nwindows-arm64\n",
            Some(inputs),
        ),
        (good.clone(), "macos-arm64\n", Some(inputs)),
        (
            good.replace("setup_x64_sha256:", "setup_arm64_sha256:"),
            listed,
            Some(inputs),
        ),
    ] {
        for w in [workflow.clone(), workflow.replace('\n', "\r\n")] {
            let problems = sign_input_list_problems(&w, list);
            match expected {
                None => assert!(problems.is_empty(), "{list:?}: {problems:?}"),
                Some(e) => assert!(
                    problems.iter().any(|p| p.contains(e)),
                    "{list:?}: {problems:?}"
                ),
            }
        }
    }
    Ok(())
}

/// The key of the job that builds and tests the Windows setup programs
/// (ADR-0027).
const WINDOWS_SETUP: &str = "windows-setup";

fn no_windows_setup() -> Vec<String> {
    vec![format!("no job has the key `{WINDOWS_SETUP}`")]
}

/// The release workflow, as text.
fn release_text() -> std::io::Result<String> {
    Ok(repo_lines(".github/workflows/release.yml")?.join("\n"))
}

/// What could skip a step of `windows-setup` or let it fail unseen: a
/// job-level or step-level `if:` or `continue-on-error:`. A skipped step on
/// a tag's push cannot be redone, since a pushed tag is never moved.
fn windows_setup_skip_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, WINDOWS_SETUP) else {
        return no_windows_setup();
    };
    let mut problems: Vec<String> = keys_at(job, at + 2)
        .into_iter()
        .filter(|k| skips(k))
        .map(|k| format!("the job `{WINDOWS_SETUP}` has `{k}`"))
        .collect();
    for step in job_steps(job, at) {
        for key in step_keys(step).into_iter().filter(|k| skips(k)) {
            problems.push(format!("the step `{}` has `{key}`", code_of(step[0])));
        }
    }
    problems
}

#[test]
fn the_windows_setup_job_skips_no_step() -> Result<(), Box<dyn std::error::Error>> {
    let real = release_text()?;
    let fetch = "      - name: fetch ONNX Runtime\n";
    let failing = [
        (
            real.replace(fetch, &format!("{fetch}        if: false\n")),
            "has `if: false`",
        ),
        (
            real.replace(fetch, &format!("{fetch}        continue-on-error: true\n")),
            "the step `- name: fetch ONNX Runtime` has `continue-on-error: true`",
        ),
        (
            real.replace(
                "    timeout-minutes: 60\n",
                "    timeout-minutes: 60\n    continue-on-error: true\n",
            ),
            "the job `windows-setup` has `continue-on-error: true`",
        ),
        (
            real.replace(
                "    timeout-minutes: 60\n",
                "    timeout-minutes: 60\n    if: false\n",
            ),
            "the job `windows-setup` has `if: false`",
        ),
    ]
    .into_iter()
    .chain(
        // YAML reads a quoted key, or one with a space before its colon,
        // as the same key: at step level and at job level.
        ["\"continue-on-error\": true", "'if': always()", "if : x"]
            .into_iter()
            .flat_map(|form| {
                [
                    (
                        real.replace(fetch, &format!("{fetch}        {form}\n")),
                        "the step `- name: fetch ONNX Runtime` has",
                    ),
                    (
                        real.replace(
                            "    timeout-minutes: 60\n",
                            &format!("    timeout-minutes: 60\n    {form}\n"),
                        ),
                        "the job `windows-setup` has",
                    ),
                ]
            }),
    )
    .collect::<Vec<_>>();
    assert_cases(windows_setup_skip_problems, &[real], &failing);
    Ok(())
}

/// The Arm64X check's condition: the arm64 row stops unless the toolchain
/// check found both ARM64 and Arm64X.
const ARM64X_CHECK_LINE: &str = r#"if ('${{ matrix.arch }}' -eq 'arm64' -and ('${{ steps.toolchain.outputs.arm64 }}' -ne 'true' -or '${{ steps.toolchain.outputs.arm64x }}' -ne 'true')) {"#;

/// What lets the arm64 row go on without an Arm64X toolchain: no step
/// before `build the filters` that holds [`ARM64X_CHECK_LINE`] exactly and
/// exits 1.
fn windows_setup_arm64x_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, WINDOWS_SETUP) else {
        return no_windows_setup();
    };
    let steps = job_steps(job, at);
    let filters = steps
        .iter()
        .position(|s| step_keys(s).contains(&"name: build the filters"));
    let check = steps.iter().position(|s| {
        let code: Vec<&str> = s
            .iter()
            .filter(|l| is_code(l))
            .map(|l| code_of(l))
            .collect();
        code.contains(&ARM64X_CHECK_LINE) && code.contains(&"exit 1")
    });
    match (check, filters) {
        (Some(c), Some(f)) if c < f => Vec::new(),
        _ => vec![format!(
            "the Arm64X check is at step {check:?}, not before `build the filters` ({filters:?})"
        )],
    }
}

#[test]
fn the_windows_setup_job_fails_without_arm64x() -> Result<(), Box<dyn std::error::Error>> {
    let real = release_text()?;
    let start = real
        .find("      - name: the toolchain builds every filter this row ships\n")
        .ok_or("no Arm64X check step in release.yml")?;
    let end = real[start..]
        .find("      - name: the Microsoft C++ runtime on this runner\n")
        .ok_or("no runtime step after the Arm64X check")?
        + start;
    let check = &real[start..end];
    let gone = real.replace(check, "");
    let after = gone.replace(
        "      - run: rustup toolchain install\n        working-directory",
        &format!("{check}      - run: rustup toolchain install\n        working-directory"),
    );
    let not_before = "not before `build the filters`";
    let inverted = real.replace(
        ARM64X_CHECK_LINE,
        &ARM64X_CHECK_LINE.replacen("-ne 'true'", "-eq 'true'", 1),
    );
    assert_cases(
        windows_setup_arm64x_problems,
        std::slice::from_ref(&real),
        &[
            (gone, not_before),
            (after, not_before),
            (inverted, not_before),
        ],
    );
    Ok(())
}

/// The rows of `windows-setup`'s matrix, compared without whitespace: one
/// per released Windows target ([`release_target_problems`] ties them to
/// `scripts/release-targets`). The ARM64 Setup is built and tested by
/// `ci.yml`'s installer job, not here
/// (`the_ci_installer_job_builds_the_arm64_setup`).
const WINDOWS_SETUP_ROWS: [&str; 1] =
    ["- { os: windows-latest, arch: x64, rid: win-x64, triple: x86_64-pc-windows-msvc }"];

/// The host build's first line: it prints the host `rustc -vV` reports and
/// stops unless it is the row's `triple`.
const HOST_CHECK_LINE: &str = r#"$rustHost = (rustc -vV | Select-String '^host: ').Line; Write-Output "rustc $rustHost; this row builds ${{ matrix.triple }}"; if ($rustHost -ne 'host: ${{ matrix.triple }}') { Write-Output '::error::rustc on this runner does not build for ${{ matrix.triple }}'; exit 1 }"#;

/// What is wrong with `windows-setup`'s matrix: `include:` other than
/// [`WINDOWS_SETUP_ROWS`], or a host build whose first code line is not
/// [`HOST_CHECK_LINE`] (a runner whose Rust is another architecture's would
/// build the other program's host).
fn windows_setup_matrix_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, WINDOWS_SETUP) else {
        return no_windows_setup();
    };
    let squeeze = |s: &str| s.split_whitespace().collect::<String>();
    let rows: Vec<String> = child(job, at + 2, "strategy:")
        .and_then(|s| child(s, at + 4, "matrix:"))
        .and_then(|m| child(m, at + 6, "include:"))
        .map_or_else(Vec::new, |rows| {
            rows[1..]
                .iter()
                .filter(|l| is_code(l))
                .map(|l| squeeze(code_of(l)))
                .collect()
        });
    let mut problems = Vec::new();
    if rows != WINDOWS_SETUP_ROWS.map(squeeze) {
        problems.push(format!(
            "the matrix rows are {rows:?}, not {WINDOWS_SETUP_ROWS:?}"
        ));
    }
    let first = job_steps(job, at)
        .into_iter()
        .find(|s| step_keys(s).contains(&"name: build the host and the test host"))
        .and_then(|s| child(s, indent(s[0]) + 2, "run: |"))
        .and_then(|run| run[1..].iter().copied().find(|l| is_code(l)))
        .map(code_of);
    if first != Some(HOST_CHECK_LINE) {
        problems.push(format!(
            "the host build's first line is {first:?}, not `{HOST_CHECK_LINE}`"
        ));
    }
    problems
}

#[test]
fn the_windows_setup_matrix_is_the_released_rows() -> Result<(), Box<dyn std::error::Error>> {
    let real = release_text()?;
    let x64 = "          - { os: windows-latest, arch: x64,   rid: win-x64,   triple: x86_64-pc-windows-msvc }\n";
    let arm = "          - { os: windows-11-arm, arch: arm64, rid: win-arm64, triple: aarch64-pc-windows-msvc }\n";
    let build = "          cargo build --release --locked -p garim-app\n";
    let check = format!("          {HOST_CHECK_LINE}\n");
    let rows = "the matrix rows are";
    let host = "the host build's first line";
    let failing = [
        (real.replace(x64, &format!("{x64}{arm}")), rows),
        (real.replace(x64, ""), rows),
        (real.replace("rid: win-x64", "rid: win-arm64"), rows),
        (real.replace(&check, ""), host),
        (
            real.replace(&check, "")
                .replace(build, &format!("{build}{check}")),
            host,
        ),
        (
            real.replace(
                HOST_CHECK_LINE,
                &HOST_CHECK_LINE.replace("-ne 'host:", "-eq 'host:"),
            ),
            host,
        ),
        (
            real.replace(
                HOST_CHECK_LINE,
                r#"Write-Output "rustc -vV ${{ matrix.triple }}""#,
            ),
            host,
        ),
    ];
    assert_cases(
        windows_setup_matrix_problems,
        std::slice::from_ref(&real),
        &failing,
    );
    Ok(())
}

/// The installer tests' line: it writes the setup program the upload takes.
const WINDOWS_SETUP_TESTS: &str = r#"run: scripts/tests/installer.tests.ps1 -Arch ${{ matrix.arch }} -SourceUrl "${{ github.server_url }}/${{ github.repository }}""#;

/// The upload's name: `archive-windows-<arch>`, which `release-files` and
/// `attach` download by name.
const WINDOWS_SETUP_ARTIFACT: &str = "name: archive-windows-${{ matrix.arch }}";

/// Where the installer tests leave the setup program they ran.
const WINDOWS_SETUP_UPLOAD: &str =
    "${{ runner.temp }}/garim-installer/release/garim-*-windows-*-setup.exe";

/// The upload's lines after its `- uses:` line: the Setup and the
/// `.sha256` the hash step wrote beside it, failing on no file.
const WINDOWS_SETUP_UPLOAD_LINES: [&str; 6] = [
    "with:",
    WINDOWS_SETUP_ARTIFACT,
    "path: |",
    WINDOWS_SETUP_UPLOAD,
    "${{ runner.temp }}/garim-installer/release/garim-*-windows-*-setup.exe.sha256",
    "if-no-files-found: error",
];

/// The step between the installer tests and the upload.
const SETUP_HASH_STEP: &str = "- name: the release Setup's SHA-256 (the sign-update input)";

/// What could publish a setup program the installer tests did not run: not
/// exactly one upload, as the job's last step, directly after the hash step
/// ([`SETUP_HASH_STEP`]) that comes directly after a step whose `run:` is
/// [`WINDOWS_SETUP_TESTS`] with no `env:`; an upload whose lines are not
/// [`WINDOWS_SETUP_UPLOAD_LINES`]; or a code line that calls the packaging
/// script itself.
fn windows_setup_upload_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, WINDOWS_SETUP) else {
        return no_windows_setup();
    };
    let steps = job_steps(job, at);
    let uploads: Vec<usize> = (0..steps.len())
        .filter(|&i| uses(steps[i], "actions/upload-artifact"))
        .collect();
    let mut problems = Vec::new();
    match uploads[..] {
        [u] if u > 1 && u + 1 == steps.len() => {
            let hash = step_code(steps[u - 1])[0];
            if hash != SETUP_HASH_STEP {
                problems.push(format!(
                    "the step before the upload is `{hash}`, not `{SETUP_HASH_STEP}`"
                ));
            }
            let tests = step_keys(steps[u - 2]);
            if !tests.contains(&WINDOWS_SETUP_TESTS) || tests.iter().any(|k| k.starts_with("env:"))
            {
                problems.push(format!(
                    "the step two before the upload has {tests:?}, not `{WINDOWS_SETUP_TESTS}` without `env:`"
                ));
            }
            let mut wanted = WINDOWS_SETUP_UPLOAD_LINES.to_vec();
            wanted.sort_unstable();
            let found = step_other_lines(steps[u]);
            if found != wanted {
                problems.push(format!("the upload's lines are {found:?}, not {wanted:?}"));
            }
        }
        _ => problems.push(format!(
            "the job uploads at steps {uploads:?} of {}, not once as its last step after the tests and the hash",
            steps.len()
        )),
    }
    for line in job.iter().filter(|l| is_code(l)) {
        if code_of(line).contains("package.ps1") {
            problems.push(format!(
                "the line `{}` calls the packaging script",
                code_of(line)
            ));
        }
    }
    problems
}

#[test]
fn the_windows_setup_job_uploads_what_its_tests_ran() -> Result<(), Box<dyn std::error::Error>> {
    let real = release_text()?;
    let tests_step = format!(
        "      - name: installer tests\n        timeout-minutes: 30\n        {WINDOWS_SETUP_TESTS}\n"
    );
    let start = real
        .find(&tests_step)
        .ok_or("no tests step in release.yml")?;
    let upload_at = real[start..]
        .find("      - uses: actions/upload-artifact@")
        .ok_or("no upload after the tests step")?
        + start;
    let upload_len = real[upload_at..]
        .find("\n\n")
        .ok_or("no blank line after the upload")?
        + 1;
    let upload = &real[upload_at..upload_at + upload_len];
    let path_line = format!("            {WINDOWS_SETUP_UPLOAD}\n");
    let sums_line = format!("            {}\n", WINDOWS_SETUP_UPLOAD_LINES[4]);
    let hash = "the step before the upload is";
    let tests = "the step two before the upload has";
    let with = "the upload's lines are";
    let not_once = "not once as its last step";
    let failing = [
        (
            real.replace(
                WINDOWS_SETUP_TESTS,
                "run: scripts/package.ps1 -Arch ${{ matrix.arch }} -OutDir $env:RUNNER_TEMP/garim-installer/release",
            ),
            "calls the packaging script",
        ),
        (
            real.replace(
                upload,
                &format!("{upload}{}", upload.replace("archive-windows-", "archive-windows-x64-test-")),
            ),
            not_once,
        ),
        (
            real.replace(upload, &format!("      - run: echo\n{upload}")),
            hash,
        ),
        (
            real.replace(upload, "").replace(
                &tests_step,
                &format!("{upload}{tests_step}"),
            ),
            not_once,
        ),
        (
            real.replace(
                WINDOWS_SETUP_TESTS,
                &format!("{WINDOWS_SETUP_TESTS} -OutDir x"),
            ),
            tests,
        ),
        (
            real.replace(
                &tests_step,
                &tests_step.replace("        run:", "        env:\n          X: '1'\n        run:"),
            ),
            tests,
        ),
        (real.replace(&path_line, &path_line.replace("release/", "**/")), with),
        (real.replace(&path_line, &path_line.replace("release/", "stage/")), with),
        (real.replace(&sums_line, ""), with),
        (
            real.replace(
                WINDOWS_SETUP_ARTIFACT,
                "name: archive-x86_64-unknown-linux-gnu",
            ),
            with,
        ),
        (
            real.replace(upload, &upload.replace("          if-no-files-found: error\n", "")),
            with,
        ),
    ];
    assert_cases(
        windows_setup_upload_problems,
        std::slice::from_ref(&real),
        &failing,
    );
    Ok(())
}

/// `windows-setup`'s one output: the SHA-256 of the Setup its installer
/// tests built, which `release-files` and `attach` compare the downloaded
/// Setup with (another job cannot write this job's output), and which is
/// the input `setup_x64_sha256` of sign-update.yml.
const SETUP_OUTPUT: &str = "setup_sha256: ${{ steps.setup_hash.outputs.sha256 }}";

/// The hash step's lines besides its first and its script. The row's
/// architecture reaches the script only through `env:`.
const SETUP_HASH_OTHER: [&str; 3] = ["id: setup_hash", "env:", "ARCH: ${{ matrix.arch }}"];

/// The hash step's script (pwsh): exactly one Setup of the row in
/// `release\`; its SHA-256 in lower case; `release-built.sha256`, which the
/// installer tests wrote right after building the release variant, present
/// (a missing file stops the step with its own `::error::` line, not a .NET
/// exception) and exactly 64 lower-case hex bytes equal to it (so the bytes
/// did not change between the build and the upload); the `.sha256` beside
/// the Setup as `<hex>  <name>` + LF without a BOM; the line
/// `setup-sha256 <name> <hex>`; and the step's output.
const SETUP_HASH_SCRIPT: [&str; 12] = [
    r#"$dir = Join-Path $env:RUNNER_TEMP 'garim-installer'"#,
    r#"$setups = @(Get-ChildItem -LiteralPath (Join-Path $dir 'release') -File | Where-Object { $_.Name -clike "garim-*-windows-$env:ARCH-setup.exe" })"#,
    r#"if ($setups.Count -ne 1) { Write-Output "::error::$($setups.Count) Setups of $env:ARCH in $dir/release, not one"; exit 1 }"#,
    r#"$setup = $setups[0]"#,
    r#"$hex = (Get-FileHash -LiteralPath $setup.FullName -Algorithm SHA256).Hash.ToLowerInvariant()"#,
    r#"if (-not (Test-Path -LiteralPath (Join-Path $dir 'release-built.sha256') -PathType Leaf)) { Write-Output '::error::release-built.sha256 is missing: the installer tests did not write it'; exit 1 }"#,
    r#"$built = [IO.File]::ReadAllBytes((Join-Path $dir 'release-built.sha256'))"#,
    r#"$text = [Text.Encoding]::ASCII.GetString($built)"#,
    r#"if ($built.Length -ne 64 -or $text -cnotmatch '^[0-9a-f]{64}$' -or $text -cne $hex) { Write-Output "::error::release-built.sha256 is not the 64 lower-case hex digits $hex of $($setup.Name): the Setup changed after the installer tests built it, or the tests did not record it"; exit 1 }"#,
    r#"[IO.File]::WriteAllText("$($setup.FullName).sha256", "$hex  $($setup.Name)`n", (New-Object Text.UTF8Encoding $false))"#,
    r#"Write-Output "setup-sha256 $($setup.Name) $hex""#,
    r#"Add-Content -LiteralPath $env:GITHUB_OUTPUT -Value "sha256=$hex""#,
];

/// What is wrong with how `windows-setup` hands its Setup's hash over: its
/// `outputs:` not exactly [`SETUP_OUTPUT`]; not exactly one step with
/// `id: setup_hash`, directly after `installer tests` and directly before
/// the upload, that is [`SETUP_HASH_STEP`] with [`SETUP_HASH_SCRIPT`] and
/// [`SETUP_HASH_OTHER`]; or another job declaring the output or the id.
fn setup_hash_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, WINDOWS_SETUP) else {
        return no_windows_setup();
    };
    let mut problems = Vec::new();
    let outputs = child(job, at + 2, "outputs:").map_or_else(Vec::new, step_code);
    if outputs != ["outputs:", SETUP_OUTPUT] {
        problems.push(format!(
            "the Setup job's outputs are {outputs:?}, not [`{SETUP_OUTPUT}`]"
        ));
    }
    let steps = job_steps(job, at);
    let hashing: Vec<usize> = (0..steps.len())
        .filter(|&i| step_code(steps[i]).contains(&"id: setup_hash"))
        .collect();
    let tests = steps
        .iter()
        .position(|s| step_keys(s).contains(&"name: installer tests"));
    let upload = steps
        .iter()
        .position(|s| uses(s, "actions/upload-artifact"));
    match hashing[..] {
        [h] if tests.map(|t| t + 1) == Some(h) && upload == Some(h + 1) => {
            let mut wanted = SETUP_HASH_OTHER.to_vec();
            wanted.sort_unstable();
            let step = steps[h];
            if step_code(step)[0] != SETUP_HASH_STEP
                || run_script(step) != SETUP_HASH_SCRIPT
                || step_other_lines(step) != wanted
            {
                problems.push(format!(
                    "the step `id: setup_hash` is not `{SETUP_HASH_STEP}` with the script {SETUP_HASH_SCRIPT:?} and the other lines {wanted:?}"
                ));
            }
        }
        _ => problems.push(format!(
            "the steps with `id: setup_hash` are {hashing:?}, not one between `installer tests` ({tests:?}) and the upload ({upload:?})"
        )),
    }
    for (other_at, other) in workflow_jobs(&lines) {
        if job_key(other) == WINDOWS_SETUP {
            continue;
        }
        let declares = child(other, other_at + 2, "outputs:")
            .is_some_and(|o| step_code(o).iter().any(|c| c.starts_with("setup_sha256:")))
            || step_code(other).contains(&"id: setup_hash");
        if declares {
            problems.push(format!(
                "the job `{}` declares `setup_sha256` or `id: setup_hash`",
                job_key(other)
            ));
        }
    }
    problems
}

/// `windows-setup` hashes the Setup its tests built, in a step of its own
/// between the tests and the upload, and hands the hash on as its one
/// output, as `macos-dmg` does with the bundle
/// (`the_image_job_hands_over_the_bundle`).
#[test]
fn the_setup_job_hands_over_its_hash() -> Result<(), Box<dyn std::error::Error>> {
    let good = release_text()?.replace("\r\n", "\n");
    assert_eq!(
        setup_hash_problems(&good),
        Vec::<String>::new(),
        "release.yml"
    );

    let start = good
        .find(&format!("      {SETUP_HASH_STEP}\n"))
        .ok_or("no hash step in release.yml")?;
    let end = good[start..]
        .find("      - uses: actions/upload-artifact@")
        .ok_or("no upload after the hash step")?
        + start;
    let hash_step = &good[start..end];
    let upload_end = good[end..]
        .find("\n\n")
        .ok_or("no blank line after the upload")?
        + end
        + 1;
    let upload = &good[end..upload_end];
    let moved = good
        .replace(hash_step, "")
        .replacen(upload, &format!("{upload}{hash_step}"), 1);
    let failing = [
        (
            good.replace(
                SETUP_OUTPUT,
                "setup_sha256: ${{ steps.other.outputs.sha256 }}",
            ),
            "the Setup job's outputs are",
        ),
        (moved, "the steps with `id: setup_hash` are"),
        (
            good.replace(
                &format!("      {BUNDLE_OUTPUT}\n"),
                &format!(
                    "      {BUNDLE_OUTPUT}\n      setup_sha256: ${{{{ steps.bundle.outputs.sha256 }}}}\n"
                ),
            ),
            "the job `macos-dmg` declares `setup_sha256`",
        ),
        (
            good.replace(".Hash.ToLowerInvariant()", ".Hash"),
            "the step `id: setup_hash` is not",
        ),
        (
            good.replace(" -or $text -cne $hex", ""),
            "the step `id: setup_hash` is not",
        ),
    ];
    assert_cases(setup_hash_problems, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// The actions `windows-setup` may use: none restores a cache.
const WINDOWS_SETUP_ACTIONS: [&str; 4] = [
    "actions/checkout",
    "actions/setup-python",
    "taiki-e/install-action",
    "actions/upload-artifact",
];

/// What could feed `windows-setup` from a cache another run wrote: an
/// action not in [`WINDOWS_SETUP_ACTIONS`], or a `with:` key `cache` or
/// `cache-…`.
fn windows_setup_cache_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, WINDOWS_SETUP) else {
        return no_windows_setup();
    };
    let mut problems = Vec::new();
    for step in job_steps(job, at) {
        for used in step_keys(step)
            .iter()
            .filter_map(|k| k.strip_prefix("uses:"))
        {
            let action = used.trim().split('@').next().unwrap_or_default();
            if !WINDOWS_SETUP_ACTIONS.contains(&action) {
                problems.push(format!("the job uses `{action}`"));
            }
        }
        for key in step_with(step) {
            let name = key.split(':').next().unwrap_or_default().trim();
            if name == "cache" || name.starts_with("cache-") {
                problems.push(format!("a step's `with:` has `{key}`"));
            }
        }
    }
    problems
}

#[test]
fn the_windows_setup_job_reads_no_cache() -> Result<(), Box<dyn std::error::Error>> {
    let real = release_text()?;
    let rustup = "      - run: rustup toolchain install\n        working-directory: ${{ github.workspace }}\n";
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let with_step = |used: &str| {
        real.replace(
            rustup,
            &format!("{rustup}      - uses: {used}@{sha} # v1\n"),
        )
    };
    let failing = [
        (
            with_step("Swatinem/rust-cache"),
            "uses `Swatinem/rust-cache`",
        ),
        (with_step("actions/cache"), "uses `actions/cache`"),
        (
            with_step("actions/cache/restore"),
            "uses `actions/cache/restore`",
        ),
        (
            real.replace(
                "          python-version: '3.13'\n          architecture",
                "          python-version: '3.13'\n          cache: pip\n          architecture",
            ),
            "has `cache: pip`",
        ),
    ];
    assert_cases(
        windows_setup_cache_problems,
        std::slice::from_ref(&real),
        &failing,
    );
    Ok(())
}

/// The code lines of `build` that name Windows: its archives are Linux's,
/// and Windows ships as `windows-setup`'s programs.
fn build_windows_row_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((_, job)) = job_by_key(&lines, "build") else {
        return vec!["no job has the key `build`".to_owned()];
    };
    job.iter()
        .filter(|l| is_code(l))
        .map(|l| code_of(l))
        .filter(|c| {
            let c = c.to_lowercase();
            c.contains("windows") || c.contains("msvc")
        })
        .map(|c| format!("`build` has `{c}`"))
        .collect()
}

#[test]
fn build_has_no_windows_row() -> Result<(), Box<dyn std::error::Error>> {
    let real = release_text()?;
    let linux = "          - { os: ubuntu-24.04-arm, target: aarch64-unknown-linux-gnu }\n";
    let back = real.replace(
        linux,
        &format!("{linux}          - {{ os: windows-latest,   target: x86_64-pc-windows-msvc }}\n"),
    );
    assert_cases(
        build_windows_row_problems,
        std::slice::from_ref(&real),
        &[(back, "`build` has `- { os: windows-latest")],
    );
    Ok(())
}

/// The targets a release may name in `scripts/release-targets`, in the
/// only order allowed (the order of `update-manifest.sh`'s tables).
const RELEASE_TARGETS: [&str; 3] = ["macos-arm64", "windows-x64", "windows-arm64"];

/// A file of the repository as text, CRLF read as LF (a Windows runner
/// checks out CRLF), its final line feed kept.
fn repo_text(path: &str) -> std::io::Result<String> {
    Ok(std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path),
    )?
    .replace("\r\n", "\n"))
}

/// What is wrong with the list of released targets (`check-draft.sh`
/// refuses the same, and a carriage return, at run time): no final line
/// feed; a line that is not one of [`RELEASE_TARGETS`] (a blank one
/// included); a target repeated or out of order; no `macos-arm64`.
fn release_targets_problems(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    let mut problems = Vec::new();
    if !text.ends_with('\n') {
        problems.push("the list does not end with a line feed".to_owned());
    }
    let mut last = None;
    for line in text.lines() {
        match RELEASE_TARGETS.iter().position(|t| *t == line) {
            None => problems.push(format!(
                "the list names `{line}`, not one of {RELEASE_TARGETS:?}"
            )),
            Some(i) if last.is_some_and(|l| i <= l) => {
                problems.push(format!("the list has `{line}` again or out of order"))
            }
            Some(i) => last = Some(i),
        }
    }
    if !text.lines().any(|l| l == RELEASE_TARGETS[0]) {
        problems.push("the list does not name macos-arm64".to_owned());
    }
    problems
}

#[test]
fn the_release_targets_file_is_well_formed() -> Result<(), Box<dyn std::error::Error>> {
    let real = repo_text("scripts/release-targets")?;
    assert_eq!(release_targets_problems(&real), Vec::<String>::new());
    let passing = [
        "macos-arm64\n".to_owned(),
        "macos-arm64\nwindows-x64\n".to_owned(),
        "macos-arm64\nwindows-x64\nwindows-arm64\n".to_owned(),
        "macos-arm64\nwindows-arm64\n".to_owned(),
    ];
    let failing = [
        (
            "macos-arm64\nwindows-x64".to_owned(),
            "does not end with a line feed",
        ),
        (
            "macos-arm64\n\nwindows-x64\n".to_owned(),
            "the list names ``",
        ),
        (
            "macos-arm64\nwindows-x64\nwindows-x64\n".to_owned(),
            "`windows-x64` again or out of order",
        ),
        (
            "macos-arm64\nwindows-arm64\nwindows-x64\n".to_owned(),
            "`windows-x64` again or out of order",
        ),
        (
            "macos-arm64\nlinux-x64\n".to_owned(),
            "the list names `linux-x64`",
        ),
        ("windows-x64\n".to_owned(), "does not name macos-arm64"),
        (String::new(), "does not name macos-arm64"),
    ];
    assert_cases(release_targets_problems, &passing, &failing);
    Ok(())
}

/// The `--built` arguments of a code line, each the text between
/// `--built "` and the next `"`.
fn built_arguments(line: &str) -> Vec<&str> {
    line.split("--built \"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap_or_default())
        .collect()
}

/// What could let a listed Windows target be released without its Setup,
/// or a Setup be released that the list does not name, or be compared with
/// another hash than `windows-setup`'s: the `arch:` values of
/// `windows-setup`'s rows not the set of the list's `windows-<arch>` lines;
/// in `release-files` and `attach`, a download by `pattern:`, an
/// `archive-windows-<arch>` downloaded for an unlisted arch or not for a
/// listed one, the check step's `--built` arguments not exactly
/// `windows-<arch>=$SETUP_SHA256` per listed arch, or its `SETUP_SHA256`
/// not [`SETUP_SHA256_ENV`]; or `publish` or `attach` not needing
/// `windows-setup`.
fn release_target_problems(workflow: &str, list: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut problems = Vec::new();
    let list = list.replace("\r\n", "\n");
    let listed: std::collections::BTreeSet<&str> = list
        .lines()
        .filter_map(|l| l.strip_prefix("windows-"))
        .collect();
    let rows: std::collections::BTreeSet<&str> = job_by_key(&lines, WINDOWS_SETUP)
        .and_then(|(at, job)| {
            let matrix = child(job, at + 2, "strategy:")?;
            let matrix = child(matrix, at + 4, "matrix:")?;
            child(matrix, at + 6, "include:")
        })
        .map_or_else(Default::default, |rows| {
            code_lines(rows)
                .into_iter()
                .filter_map(|r| r.split("arch:").nth(1))
                .map(|a| a.split([',', '}']).next().unwrap_or_default().trim())
                .collect()
        });
    if rows != listed {
        problems.push(format!(
            "`{WINDOWS_SETUP}`'s rows build {rows:?}; the list releases {listed:?}"
        ));
    }
    let wanted: std::collections::BTreeSet<String> = listed
        .iter()
        .map(|a| format!("windows-{a}=$SETUP_SHA256"))
        .collect();
    for key in ["release-files", "attach"] {
        let Some((at, job)) = job_by_key(&lines, key) else {
            problems.push(format!("no job has the key `{key}`"));
            continue;
        };
        let steps = job_steps(job, at);
        let downloads: Vec<&str> = steps
            .iter()
            .filter(|s| uses(s, "actions/download-artifact"))
            .flat_map(|s| step_with(s))
            .collect();
        if downloads.iter().any(|w| w.starts_with("pattern:")) {
            problems.push(format!("`{key}` downloads by `pattern:`"));
        }
        for name in downloads
            .iter()
            .filter_map(|w| w.strip_prefix("name: archive-windows-"))
        {
            if !listed.contains(name) {
                problems.push(format!("`{key}` downloads archive-windows-{name}"));
            }
        }
        for arch in &listed {
            if !downloads.contains(&format!("name: archive-windows-{arch}").as_str()) {
                problems.push(format!("`{key}` does not download archive-windows-{arch}"));
            }
        }
        for step in steps.iter().filter(|s| {
            run_script(s)
                .iter()
                .any(|c| c.contains("scripts/check-draft.sh files"))
        }) {
            let built: std::collections::BTreeSet<String> = run_script(step)
                .into_iter()
                .filter(|c| c.contains("scripts/check-draft.sh files"))
                .flat_map(built_arguments)
                .map(str::to_owned)
                .collect();
            if built != wanted {
                problems.push(format!(
                    "the check in `{key}` gives --built {built:?}, not {wanted:?}"
                ));
            }
            let env: Vec<&str> = step_other_lines(step)
                .into_iter()
                .filter(|l| l.starts_with("SETUP_SHA256:"))
                .collect();
            if env != [SETUP_SHA256_ENV] {
                problems.push(format!(
                    "the check in `{key}` maps SETUP_SHA256 as {env:?}, not [`{SETUP_SHA256_ENV}`]"
                ));
            }
        }
    }
    for key in ["publish", "attach"] {
        let needs = job_by_key(&lines, key).and_then(|(at, job)| job_needs(job, at));
        if !needs.is_some_and(|n| n.contains(&WINDOWS_SETUP)) {
            problems.push(format!("`{key}` does not need `{WINDOWS_SETUP}`"));
        }
    }
    problems
}

/// The Windows targets the list releases are exactly the rows
/// `windows-setup` builds, and each one's Setup is downloaded by name and
/// compared with `windows-setup`'s own output (Hammunition ties a static CI
/// matrix to its targets file by sets the same way, test_targets_matrix.py).
#[test]
fn released_windows_targets_are_exactly_the_setup_rows() -> Result<(), Box<dyn std::error::Error>> {
    let good = release_text()?.replace("\r\n", "\n");
    let list = repo_text("scripts/release-targets")?;
    assert_eq!(
        release_target_problems(&good, &list),
        Vec::<String>::new(),
        "release.yml"
    );

    let check = |w: &str| release_target_problems(w, &list);
    let built = r#"--built "windows-x64=$SETUP_SHA256""#;
    let hex = "0123456789abcdef".repeat(4);
    let failing = [
        (
            replace_in_job(
                &good,
                "attach",
                "name: archive-windows-x64",
                "name: archive-windows-arm64",
            ),
            "`attach` downloads archive-windows-arm64",
        ),
        (
            replace_in_job(
                &good,
                "attach",
                "          name: archive-windows-x64\n",
                "          pattern: archive-windows-*\n",
            ),
            "`attach` downloads by `pattern:`",
        ),
        (
            replace_in_job(&good, "release-files", &format!(" {built}"), ""),
            "the check in `release-files` gives --built {}",
        ),
        (
            replace_in_job(
                &good,
                "attach",
                built,
                &format!("--built \"windows-x64={hex}\""),
            ),
            "the check in `attach` gives --built",
        ),
        (
            replace_in_job(&good, "attach", built, r#"--built "windows-x64=$OTHER""#),
            "the check in `attach` gives --built",
        ),
        (
            replace_in_job(
                &good,
                "attach",
                SETUP_SHA256_ENV,
                "SETUP_SHA256: ${{ needs.release-files.outputs.setup_sha256 }}",
            ),
            "the check in `attach` maps SETUP_SHA256",
        ),
        (
            replace_in_job(
                &good,
                "publish",
                "    needs: [macos-dmg, windows-setup, release-files]\n",
                "    needs: [macos-dmg, release-files]\n",
            ),
            "`publish` does not need `windows-setup`",
        ),
    ];
    assert_cases(check, std::slice::from_ref(&good), &failing);

    // The list against the workflow: a listed target with no row, a row
    // with no listed target.
    for (list, expected) in [
        (
            "macos-arm64\nwindows-x64\nwindows-arm64\n",
            "the list releases {\"arm64\", \"x64\"}",
        ),
        (
            "macos-arm64\n",
            "rows build {\"x64\"}; the list releases {}",
        ),
    ] {
        let problems = release_target_problems(&good, list);
        assert!(
            problems.iter().any(|p| p.contains(expected)),
            "{list:?}: {problems:?}"
        );
    }
    Ok(())
}

/// The name `ci.yml`'s installer job runs under; the read of CI before a
/// tag selects `installer (windows-11-arm)` by it (docs/release.md).
const CI_INSTALLER_NAME: &str = "name: installer (${{ matrix.os }})";

/// The installer job's matrix rows, compared without whitespace: the
/// windows-11-arm row is the ARM64 Setup's only build and test.
const CI_INSTALLER_ROWS: [&str; 3] = [
    "- { os: windows-latest, arch: x64, rid: win-x64 }",
    "- { os: windows-2022, arch: x64, rid: win-x64 }",
    "- { os: windows-11-arm, arch: arm64, rid: win-arm64 }",
];

/// The job's one job-level condition.
const CI_INSTALLER_IF: &str = "if: ${{ !cancelled() && needs.changes.outputs.code != 'false' }}";

/// The condition of the build and test steps: skipped only on an ARM
/// runner without Arm64X, where the step below fails on `main`.
const CI_BUILT_IF: &str =
    "if: matrix.os != 'windows-11-arm' || steps.toolchain.outputs.arm64x == 'true'";

/// The hands-on upload's condition.
const CI_HANDS_ON_IF: &str = "if: success() && github.event.pull_request.head.repo.fork != true && (matrix.os != 'windows-11-arm' || steps.toolchain.outputs.arm64x == 'true') && matrix.os != 'windows-2022'";

/// The step that fails on `main` when the ARM runner skipped the build.
const CI_NOT_BUILT_STEP: &str = "- name: installer not built on this runner";
const CI_NOT_BUILT_IF: &str =
    "if: matrix.os == 'windows-11-arm' && steps.toolchain.outputs.arm64x != 'true'";
const CI_NOT_BUILT_LINE: &str =
    r#"if ('${{ github.ref }}' -eq 'refs/heads/main') { Write-Output "::error::$msg"; exit 1 }"#;

/// The step conditions the installer job may hold: by step, the
/// [`skips`] keys allowed; any other step none or [`CI_BUILT_IF`].
fn ci_installer_step_skips(label: &str) -> Vec<Vec<&'static str>> {
    match label {
        CI_NOT_BUILT_STEP => vec![vec![CI_NOT_BUILT_IF]],
        "- name: the installer, for the hands-on rows" => vec![vec![CI_HANDS_ON_IF]],
        "- name: installer tests" => vec![vec![CI_BUILT_IF]],
        _ => vec![vec![], vec![CI_BUILT_IF]],
    }
}

/// What could let `ci.yml`'s installer job pass, or vanish from the read of
/// CI, without building and testing the ARM64 Setup: no job `installer`
/// named [`CI_INSTALLER_NAME`]; its job-level [`skips`] keys not exactly
/// [`CI_INSTALLER_IF`]; a matrix other than `include:` (an `exclude:`) or
/// rows other than [`CI_INSTALLER_ROWS`]; a step condition or a
/// `continue-on-error:` beyond [`ci_installer_step_skips`]; not exactly one
/// `installer tests` step with [`WINDOWS_SETUP_TESTS`]; or the step that
/// fails on `main` without [`CI_NOT_BUILT_LINE`].
fn ci_installer_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some((at, job)) = job_by_key(&lines, "installer") else {
        return vec!["no job has the key `installer`".to_owned()];
    };
    let mut problems = Vec::new();
    let keys = keys_at(job, at + 2);
    if !keys.contains(&CI_INSTALLER_NAME) {
        problems.push(format!("the job's name is not `{CI_INSTALLER_NAME}`"));
    }
    let found: Vec<&str> = keys.iter().copied().filter(|k| skips(k)).collect();
    if found != [CI_INSTALLER_IF] {
        problems.push(format!(
            "the job `installer` has {found:?}, not [`{CI_INSTALLER_IF}`]"
        ));
    }
    let matrix = child(job, at + 2, "strategy:").and_then(|s| child(s, at + 4, "matrix:"));
    let matrix_keys = matrix.map_or_else(Vec::new, |m| keys_at(m, at + 6));
    if matrix_keys != ["include:"] {
        problems.push(format!(
            "the matrix has {matrix_keys:?}, not [\"include:\"]"
        ));
    }
    let squeeze = |s: &str| s.split_whitespace().collect::<String>();
    let rows: Vec<String> = matrix
        .and_then(|m| child(m, at + 6, "include:"))
        .map_or_else(Vec::new, |i| {
            code_lines(i).into_iter().map(squeeze).collect()
        });
    if rows != CI_INSTALLER_ROWS.map(squeeze) {
        problems.push(format!(
            "the matrix rows are {rows:?}, not {CI_INSTALLER_ROWS:?}"
        ));
    }
    let steps = job_steps(job, at);
    for step in &steps {
        let label = code_of(step[0]);
        let found: Vec<&str> = step_keys(step).into_iter().filter(|k| skips(k)).collect();
        if !ci_installer_step_skips(label).contains(&found) {
            problems.push(format!("the step `{label}` has {found:?}"));
        }
    }
    let tests: Vec<&&[&str]> = steps
        .iter()
        .filter(|s| code_of(s[0]) == "- name: installer tests")
        .collect();
    if !matches!(tests[..], [t] if step_keys(t).contains(&WINDOWS_SETUP_TESTS)) {
        problems.push(format!(
            "the job has not one step `installer tests` that runs `{WINDOWS_SETUP_TESTS}`"
        ));
    }
    let fails = steps
        .iter()
        .find(|s| code_of(s[0]) == CI_NOT_BUILT_STEP)
        .is_some_and(|s| step_code(s).contains(&CI_NOT_BUILT_LINE));
    if !fails {
        problems.push(format!(
            "the step `{CI_NOT_BUILT_STEP}` does not hold `{CI_NOT_BUILT_LINE}`"
        ));
    }
    problems
}

/// The ARM64 Setup is not built by `release.yml`; `ci.yml`'s installer job
/// is its build and test on every push to `main`, and the releaser reads
/// that job's result for the commit to be tagged (docs/release.md, "Before
/// a tag"). This pins what that read relies on.
#[test]
fn the_ci_installer_job_builds_the_arm64_setup() -> Result<(), Box<dyn std::error::Error>> {
    let good = repo_lines(".github/workflows/ci.yml")?.join("\n");
    assert_eq!(ci_installer_problems(&good), Vec::<String>::new(), "ci.yml");

    let edit = |from: &str, to: &str| replace_in_job(&good, "installer", from, to);
    let arm = "          - { os: windows-11-arm, arch: arm64, rid: win-arm64 }\n";
    let tests = format!("      - name: installer tests\n        {CI_BUILT_IF}\n");
    let rows = "the matrix rows are";
    let not_built = "does not hold";
    let failing = [
        (edit(arm, ""), rows),
        (
            edit("arch: arm64, rid: win-arm64", "arch: x64, rid: win-arm64"),
            rows,
        ),
        (
            edit(
                "installer (${{ matrix.os }})",
                "installer (${{ matrix.arch }})",
            ),
            "the job's name is not",
        ),
        (edit("; exit 1 }", " }"), not_built),
        (edit("'refs/heads/main'", "'refs/heads/release'"), not_built),
        (
            edit(
                "    timeout-minutes: 90\n",
                "    timeout-minutes: 90\n    continue-on-error: true\n",
            ),
            "the job `installer` has",
        ),
        (
            edit(&tests, &format!("{tests}        continue-on-error: true\n")),
            "the step `- name: installer tests` has",
        ),
        (
            edit(
                "      - name: build the host and the test host\n",
                "      - name: build the host and the test host\n        continue-on-error: true\n",
            ),
            "the step `- name: build the host and the test host` has",
        ),
        (
            edit(
                &format!("        {WINDOWS_SETUP_TESTS}\n"),
                "        run: scripts/tests/installer.tests.ps1 -Arch ${{ matrix.arch }} -Only Compile\n",
            ),
            "not one step `installer tests`",
        ),
        (
            edit(
                "        include:\n",
                "        exclude:\n          - os: windows-11-arm\n        include:\n",
            ),
            "the matrix has",
        ),
        (
            edit(&tests, "      - name: installer tests\n        if: false\n"),
            "the step `- name: installer tests` has",
        ),
    ]
    .into_iter()
    .chain(
        // YAML reads a quoted key, or one with a space before its colon,
        // as the same key.
        ["\"continue-on-error\": true", "'if': always()", "if : x"].map(|form| {
            (
                edit(&tests, &format!("{tests}        {form}\n")),
                "the step `- name: installer tests` has",
            )
        }),
    )
    .collect::<Vec<_>>();
    assert_cases(ci_installer_problems, std::slice::from_ref(&good), &failing);
    Ok(())
}

/// Whether a code line sets a token in an `env:` block.
fn token_entry(code: &str) -> bool {
    code.starts_with("GH_TOKEN:") || code.starts_with("GITHUB_TOKEN:")
}

/// What could hand a token to a step that runs `check-draft.sh` (the script
/// reads files another job's artifact or a draft supplied): a token in the
/// workflow-level `env:`, in the job-level `env:` of a job with such a step,
/// or in the step's own `env:`; or `github.token` or `secrets.` in its
/// `run:`.
fn check_script_token_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut problems = Vec::new();
    if top_block(&lines, "env:").is_some_and(|e| code_lines(e).into_iter().any(token_entry)) {
        problems.push("the workflow-level `env:` holds a token".to_owned());
    }
    for (at, job) in workflow_jobs(&lines) {
        let key = job_key(job);
        let runs: Vec<&[&str]> = job_steps(job, at)
            .into_iter()
            .filter(|s| {
                run_value(s)
                    .iter()
                    .any(|l| code_of(l).contains("check-draft.sh"))
            })
            .collect();
        if runs.is_empty() {
            continue;
        }
        if child(job, at + 2, "env:").is_some_and(|e| code_lines(e).into_iter().any(token_entry)) {
            problems.push(format!(
                "the job `{key}` runs check-draft.sh and its `env:` holds a token"
            ));
        }
        for step in runs {
            let label = code_of(step[0]);
            if child(step, indent(step[0]) + 2, "env:")
                .is_some_and(|e| code_lines(e).into_iter().any(token_entry))
            {
                problems.push(format!(
                    "the step `{label}` of `{key}` runs check-draft.sh and holds a token in its `env:`"
                ));
            }
            let named = run_value(step).iter().any(|l| {
                let l = l.to_lowercase();
                l.contains("github.token") || l.contains("secrets.")
            });
            if named {
                problems.push(format!(
                    "the step `{label}` of `{key}` runs check-draft.sh and names a token in its `run:`"
                ));
            }
        }
    }
    problems
}

/// No step both holds a token and runs `check-draft.sh`: one step fetches
/// JSON or files with the token, the next checks them without it, in both
/// release workflows.
#[test]
fn no_step_that_runs_the_check_script_holds_a_token() -> Result<(), Box<dyn std::error::Error>> {
    let release = release_text()?.replace("\r\n", "\n");
    assert_eq!(
        check_script_token_problems(&release),
        Vec::<String>::new(),
        "release.yml"
    );
    let sign = repo_lines(SIGN_WORKFLOW)?.join("\n");
    assert_eq!(
        check_script_token_problems(&sign),
        Vec::<String>::new(),
        "{SIGN_WORKFLOW}"
    );

    let edit = |key: &str, from: &str, to: &str| replace_in_job(&release, key, from, to);
    let check_line = "          scripts/check-draft.sh files upload";
    let fixture = sign_update_fixture();
    let failing = [
        // `attach`'s read-back and its check in one step.
        (
            edit(
                "attach",
                "      - name: Check the release read back\n        run: |\n          set -euo pipefail\n",
                "",
            ),
            "the step `- name: Read the release back` of `attach` runs check-draft.sh and holds a token",
        ),
        // sign-update's download and `asset` in one step.
        (
            fixture.replace(
                "          mkdir \"$RUNNER_TEMP/assets\"\n",
                "          mkdir \"$RUNNER_TEMP/assets\"\n          scripts/check-draft.sh asset a b c 1 d e\n",
            ),
            "the step `- name: Fetch the draft` of `check` runs check-draft.sh and holds a token",
        ),
        (
            edit(
                "release-files",
                "    timeout-minutes: 10\n",
                "    timeout-minutes: 10\n    env:\n      GH_TOKEN: ${{ github.token }}\n",
            ),
            "the job `release-files` runs check-draft.sh and its `env:` holds a token",
        ),
        (
            edit(
                "release-files",
                &format!("          {SETUP_SHA256_ENV}\n"),
                &format!("          {SETUP_SHA256_ENV}\n          GITHUB_TOKEN: ${{{{ github.token }}}}\n"),
            ),
            "the step `- name: Check the Windows files` of `release-files` runs check-draft.sh and holds a token",
        ),
        (
            edit(
                "release-files",
                check_line,
                &format!("          export GH_TOKEN=${{{{ github.token }}}}\n{check_line}"),
            ),
            "names a token in its `run:`",
        ),
        (
            edit(
                "release-files",
                check_line,
                &format!("          export GH_TOKEN=${{{{ secrets.GITHUB_TOKEN }}}}\n{check_line}"),
            ),
            "names a token in its `run:`",
        ),
        (
            release.replace(
                "env:\n  CARGO_TERM_COLOR: always\n",
                "env:\n  CARGO_TERM_COLOR: always\n  GH_TOKEN: ${{ github.token }}\n",
            ),
            "the workflow-level `env:` holds a token",
        ),
    ];
    assert_cases(
        check_script_token_problems,
        &[release.clone(), fixture.clone()],
        &failing,
    );
    Ok(())
}

/// The draft words each release workflow compares `check-draft.sh draft`
/// with, in order (`draft` exits 0 in all four states, so an uncompared call
/// checks nothing).
const DRAFT_WORDS: [(&str, &[&str]); 2] = [
    ("release.yml", &["empty", "complete"]),
    ("sign-update.yml", &["complete", "complete-with-manifest"]),
];

/// The word a code line compares `check-draft.sh draft`'s output with, when
/// the line is `[[ $(scripts/check-draft.sh draft …) == <word> ]]…`.
fn compared_draft_word(code: &str) -> Option<&str> {
    let rest = code.strip_prefix("[[ $(scripts/check-draft.sh draft ")?;
    let (_, compared) = rest.split_once(") == ")?;
    let (word, _) = compared.split_once(" ]]")?;
    Some(word)
}

/// What is wrong with the calls of `check-draft.sh draft` in a workflow:
/// not each inside `[[ $(…) == <word> ]]`, with `words` in order.
fn draft_word_problems(workflow: &str, words: &[&str]) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let calls: Vec<&str> = lines
        .iter()
        .filter(|l| is_code(l) && code_of(l).contains("check-draft.sh draft"))
        .map(|l| code_of(l))
        .collect();
    let found: Vec<Option<&str>> = calls.iter().map(|c| compared_draft_word(c)).collect();
    let wanted: Vec<Option<&str>> = words.iter().map(|w| Some(*w)).collect();
    if found == wanted {
        Vec::new()
    } else {
        vec![format!(
            "the calls of `check-draft.sh draft` compare with {found:?}, not {wanted:?}: {calls:?}"
        )]
    }
}

#[test]
fn every_draft_word_is_compared() -> Result<(), Box<dyn std::error::Error>> {
    let release = release_text()?.replace("\r\n", "\n");
    let sign = repo_lines(SIGN_WORKFLOW)?.join("\n");
    let [(_, release_words), (_, sign_words)] = DRAFT_WORDS;
    assert_eq!(
        draft_word_problems(&release, release_words),
        Vec::<String>::new()
    );
    assert_eq!(draft_word_problems(&sign, sign_words), Vec::<String>::new());

    let compare = "the calls of `check-draft.sh draft` compare with";
    let failing = [
        (release.replace(") == empty ]]", ") != partial ]]"), compare),
        (release.replace(") == complete ]]", ") == partial ]]"), compare),
        (
            release.replace(
                "[[ $(scripts/check-draft.sh draft \"$version\" scripts/release-targets \"$RUNNER_TEMP/tagged.json\") == empty ]] || { echo",
                "scripts/check-draft.sh draft \"$version\" scripts/release-targets \"$RUNNER_TEMP/tagged.json\" || { echo",
            ),
            compare,
        ),
    ];
    assert_cases(
        |w| draft_word_problems(w, release_words),
        std::slice::from_ref(&release),
        &failing,
    );
    assert_cases(
        |w| draft_word_problems(w, sign_words),
        std::slice::from_ref(&sign),
        &[(
            sign.replace(") == complete-with-manifest ]]", ") == complete ]]"),
            compare,
        )],
    );
    Ok(())
}

/// The network entry points `clippy.toml` must keep, each with the table
/// that holds it (privacy invariant 3).
const NETWORK_ENTRY_POINTS: [(&str, &str); 4] = [
    ("disallowed-types", "std::net::TcpStream"),
    ("disallowed-types", "std::net::TcpListener"),
    ("disallowed-types", "std::net::UdpSocket"),
    (
        "disallowed-methods",
        "std::net::ToSocketAddrs::to_socket_addrs",
    ),
];

/// What `clippy.toml`'s `text` is missing of [`NETWORK_ENTRY_POINTS`]: a
/// path that is not a `path = "…"` value on a non-comment line inside its
/// own table (from `<table> = [` to the next line whose first non-blank
/// character is `]`).
/// CRLF reads as LF.
fn clippy_network_problems(text: &str) -> Vec<String> {
    let lines: Vec<String> = text
        .replace("\r\n", "\n")
        .lines()
        .map(str::to_owned)
        .collect();
    NETWORK_ENTRY_POINTS
        .iter()
        .filter(|(table, path)| {
            !block(&lines, &format!("{table} = ["), |l| {
                l.trim_start().starts_with(']')
            })
            .iter()
            .any(|l| !l.trim_start().starts_with('#') && l.contains(&format!("path = \"{path}\"")))
        })
        .map(|(table, path)| format!("{path} is not in {table}"))
        .collect()
}

/// `clippy.toml` names the three std socket types and the std name lookup,
/// each in its own table, so none can be dropped or misplaced silently.
#[test]
fn clippy_names_the_network_entry_points() -> Result<(), Box<dyn std::error::Error>> {
    let real = repo_lines("clippy.toml")?.join("\n") + "\n";
    let method = "std::net::ToSocketAddrs::to_socket_addrs";
    let entry = real
        .lines()
        .find(|l| l.contains(&format!("path = \"{method}\"")))
        .unwrap_or_default()
        .to_owned();
    let moved = real.replace(&format!("{entry}\n"), "").replace(
        "disallowed-types = [\n",
        &format!("disallowed-types = [\n{entry}\n"),
    );
    let missing = format!("{method} is not in disallowed-methods");
    // Every closing bracket indented (TOML allows it) and a socket type moved
    // into `disallowed-methods`: a table must still end at its own bracket.
    let socket = real
        .lines()
        .find(|l| l.contains("path = \"std::net::UdpSocket\""))
        .unwrap_or_default()
        .to_owned();
    let indented = real
        .replace(&format!("{socket}\n"), "")
        .replace("\n]\n", "\n  ]\n")
        .replace(
            "disallowed-methods = [\n",
            &format!("disallowed-methods = [\n{socket}\n"),
        );
    let socket_missing = "std::net::UdpSocket is not in disallowed-types".to_owned();
    let cases = [
        (real.clone(), None),
        (real.replace(&entry, &format!("# {entry}")), Some(&missing)),
        (
            real.replace(method, "std::net::ToSocketAdrs::to_socket_addrs"),
            Some(&missing),
        ),
        (moved, Some(&missing)),
        (indented, Some(&socket_missing)),
    ];
    for (text, problem) in cases {
        for text in [text.clone(), text.replace('\n', "\r\n")] {
            let found = clippy_network_problems(&text);
            match problem {
                None => assert!(found.is_empty(), "{found:?}"),
                Some(problem) => assert!(found.contains(problem), "{found:?} in {text:?}"),
            }
        }
    }
    Ok(())
}

/// The product lines of the source at `path` that name a name lookup; a
/// test file is not read. Comments are removed by `product_lines`, a
/// comment after code on the same line too, so a name in a comment is not
/// read. The system's own lookup
/// is caught only as `getaddrinfo` or `GetAddrInfo`; one spelled otherwise
/// is review's.
fn name_lookup_lines(path: &str, text: &str) -> Vec<String> {
    if is_test_module_file(path) {
        return Vec::new();
    }
    product_lines(text)
        .into_iter()
        .filter(|line| {
            [
                "to_socket_addrs",
                "ToSocketAddrs",
                "lookup_host",
                "getaddrinfo",
                "GetAddrInfo",
            ]
            .iter()
            .any(|word| line.contains(word))
        })
        .map(|line| format!("{path}: {line}"))
        .collect()
}

/// No workspace member's product code looks up a name: the lint in
/// `clippy.toml` holds the same door by type; this holds it by text, for a
/// call form the lint might not see. `fuzz/` is a separate workspace that
/// is not shipped and is not read here (`cargo lint --workspace` does not
/// reach it either).
#[test]
fn no_product_line_looks_up_a_name() -> Result<(), Box<dyn std::error::Error>> {
    let forms = [
        "let _ = (\"h\", 80).to_socket_addrs();",
        "let _ = \"h:80\".to_socket_addrs();",
        "let _ = String::from(\"h:80\").to_socket_addrs();",
        "let _ = ToSocketAddrs::to_socket_addrs(&x);",
        "let _ = <&str as ToSocketAddrs>::to_socket_addrs(&s);",
        "fn f<A: ToSocketAddrs>(a: A) { let _ = a.to_socket_addrs(); }",
        "let _: Vec<_> = v.iter().map(ToSocketAddrs::to_socket_addrs).collect();",
        "let r = unsafe { libc::getaddrinfo(node, service, &hints, &mut res) };",
        "let r = unsafe { GetAddrInfoW(node, service, &hints, &mut res) };",
    ];
    for ending in ["\n", "\r\n"] {
        for form in forms {
            let text = format!("{form}{ending}");
            assert!(
                !name_lookup_lines("garim-app/src/x.rs", &text).is_empty(),
                "{text:?}"
            );
            assert!(name_lookup_lines("garim-app/src/updater/tests.rs", &text).is_empty());
        }
        let comment = format!("// to_socket_addrs is named in a comment{ending}");
        assert!(name_lookup_lines("garim-app/src/x.rs", &comment).is_empty());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    for manifest in member_manifests(&root)? {
        let mut files = Vec::new();
        rust_files(manifest.parent().unwrap_or(&root), &[], &mut files)?;
        for file in files {
            let path = file
                .strip_prefix(&root)?
                .to_string_lossy()
                .replace('\\', "/");
            found.extend(name_lookup_lines(&path, &std::fs::read_to_string(&file)?));
        }
    }
    assert!(found.is_empty(), "a name lookup in product code: {found:?}");
    Ok(())
}

// The weekly run of Setup's rule for Microsoft's C++ runtime package
// (`runtime-rule.yml`): a monitor of a file Microsoft serves, not a check of
// a change, so it gates nothing; these tests pin what it runs, so that a
// green run means the rule accepted the package the address serves today.

const RUNTIME_RULE: &str = ".github/workflows/runtime-rule.yml";

/// The schedule: weekly, off the hour.
const RUNTIME_RULE_CRON: &str = "- cron: '17 5 * * 1'";

/// The pull requests the workflow runs on: those that touch the rule, the
/// scripts that run it, ONNX Runtime's fetch, or the workflow.
const RUNTIME_RULE_PATHS: [&str; 4] = [
    "platform/windows/installer/**",
    "platform/windows/scripts/**",
    "scripts/fetch_onnxruntime.py",
    ".github/workflows/runtime-rule.yml",
];

/// The matrix rows, compared without whitespace: one per architecture.
const RUNTIME_RULE_ROWS: [&str; 2] = [
    "- { os: windows-latest, arch: x64, rid: win-x64 }",
    "- { os: windows-11-arm, arch: arm64, rid: win-arm64 }",
];

/// The job's steps: a step's name, or its action without the version.
const RUNTIME_RULE_STEPS: [&str; 8] = [
    "uses: actions/checkout@",
    "uses: actions/setup-python@",
    "uses: actions/cache@",
    "name: fetch ONNX Runtime",
    "name: the address",
    "name: download Microsoft's package",
    "name: Setup's rule on that package",
    "name: Setup's logs",
];

/// Lines the address step holds: the mode's output captured as an array
/// (a one-line output would otherwise be a string, whose `-match` is a
/// boolean), exactly one line matching the anchored pattern, and the
/// output written from that line's match, not from a literal.
const RUNTIME_ADDRESS_LINES: [&str; 7] = [
    r#"$out = @(pwsh -NoProfile -NonInteractive -File scripts/tests/installer.tests.ps1 -Arch ${{ matrix.arch }} -Only RuntimeAddress 2>&1 | ForEach-Object { "$_" })"#,
    "$exit = $LASTEXITCODE",
    r"$pattern = '^garim-runtime-address: (https://aka\.ms/\S+)$'",
    r"$found = @($out | Where-Object { $_ -match $pattern })",
    r#"if ($exit -ne 0 -or $found.Count -ne 1) { Write-Output "the address: the mode exited $exit and printed $($found.Count) address lines, not one"; exit 1 }"#,
    "$null = $found[0] -match $pattern",
    r#"Add-Content -LiteralPath $env:GITHUB_OUTPUT -Value "address=$($Matches[1])""#,
];

/// Lines the download step holds: one message prefix for every failure,
/// the address from the address step, the file the rule step reads, the
/// dead short link and the file's first two bytes.
const RUNTIME_DOWNLOAD_LINES: [&str; 6] = [
    r#"function Fail([string]$Why) { Write-Output "could not download Microsoft's package: $Why"; exit 1 }"#,
    "curl.exe --version",
    r#"$answer = curl.exe --silent --show-error --location --max-time 90 --output "$env:RUNNER_TEMP\vc_redist.${{ matrix.arch }}.exe" --write-out '%{http_code} %{url_effective}' $env:ADDRESS"#,
    r#"if ($finalHost -eq 'www.bing.com') { Fail "the short link leads to a search page, so it does not exist: $final" }"#,
    r#"if ($head.Count -lt 2 -or $head[0] -ne 0x4D -or $head[1] -ne 0x5A) { Fail 'the file does not start with MZ, so it is not a Windows program' }"#,
    r#"$item = Get-Item -LiteralPath "$env:RUNNER_TEMP\vc_redist.${{ matrix.arch }}.exe" -ErrorAction SilentlyContinue"#,
];

/// The download step's `env:`.
const RUNTIME_DOWNLOAD_ENV: &str = "ADDRESS: ${{ steps.address.outputs.address }}";

/// The rule step's whole body. It passes only when the mode exits 0 and
/// printed the rule's acceptance, the control's refusal by the signer's
/// name and the minimum read from ONNX Runtime (the patterns are
/// `installer.tests.ps1`'s own; the rule's lines are printed indented).
const RUNTIME_RULE_BODY: &str = r#"if (-not $env:GARIM_INSTALLER_ORT_DIR) { Write-Output 'runtime-rule: did not run (no ONNX Runtime directory)'; exit 1 }
$ErrorActionPreference = 'Continue'
$out = @(pwsh -NoProfile -NonInteractive -File scripts/tests/installer.tests.ps1 -Arch ${{ matrix.arch }} -Only RuntimeRule -RuntimePackage "$env:RUNNER_TEMP\vc_redist.${{ matrix.arch }}.exe" 2>&1 | ForEach-Object { "$_" })
$exit = $LASTEXITCODE
$out
$ran = @($out -match '^\s+garim-runtime-(copy|signature|identity): ').Count -gt 0
$accepted = @($out -match 'garim-runtime-identity: ok$').Count -gt 0
$control = @($out -match 'garim-runtime-signature: not-microsoft \(the signer is not Microsoft Corporation\)$').Count -gt 0
$minimum = @($out -match 'runtime minimum: \d+\.\d+ \(onnxruntime\.dll in ').Count -gt 0
if ($exit -eq 0 -and $accepted -and $control -and $minimum) { Write-Output 'runtime-rule: accepted'; exit 0 }
if ($ran) { Write-Output 'runtime-rule: refused' } else { Write-Output 'runtime-rule: did not run' }
exit 1"#;

/// The workflow, as LF text ending in a newline.
fn runtime_rule_text() -> Result<String, Box<dyn std::error::Error>> {
    let lines = repo_lines(RUNTIME_RULE).map_err(|e| format!("cannot read {RUNTIME_RULE}: {e}"))?;
    Ok(lines.join("\n") + "\n")
}

/// The trimmed code lines of `block`, its first line excluded.
fn code_lines<'a>(block: &[&'a str]) -> Vec<&'a str> {
    block[1..]
        .iter()
        .filter(|l| is_code(l))
        .map(|l| code_of(l))
        .collect()
}

/// The top-level block whose first line is `key`.
fn top_block<'b, 'a>(lines: &'b [&'a str], key: &str) -> Option<&'b [&'a str]> {
    blocks_at(lines, 0)
        .into_iter()
        .find(|b| code_of(b[0]) == key)
}

/// The paths of `on: pull_request: paths:`, as written after `- `.
fn runtime_rule_paths<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    top_block(lines, "on:")
        .and_then(|on| child(on, 2, "pull_request:"))
        .and_then(|pr| child(pr, 4, "paths:"))
        .map_or_else(Vec::new, |p| {
            code_lines(p)
                .into_iter()
                .map(|l| l.strip_prefix("- ").unwrap_or(l))
                .collect()
        })
}

/// The one job of `runtime-rule.yml`, or why there is not exactly one.
fn runtime_rule_job<'b, 'a>(lines: &'b [&'a str]) -> Result<(usize, &'b [&'a str]), String> {
    match workflow_jobs(lines)[..] {
        [(at, job)] if job_key(job) == "runtime-rule" => Ok((at, job)),
        ref jobs => Err(format!(
            "the jobs are {:?}, not [\"runtime-rule\"]",
            jobs.iter().map(|(_, j)| job_key(j)).collect::<Vec<_>>()
        )),
    }
}

/// The step `name: <name>` of the job.
fn named_step<'b, 'a>(steps: &[&'b [&'a str]], name: &str) -> Option<&'b [&'a str]> {
    let key = format!("name: {name}");
    steps
        .iter()
        .copied()
        .find(|s| step_keys(s).contains(&key.as_str()))
}

/// The body of a step's `run: |` block, without its indentation and as
/// written (a `#` in it is the script's, not a YAML comment); `None` when
/// the step has no such block.
fn run_body(step: &[&str]) -> Option<Vec<String>> {
    let key_indent = indent(step[0]) + 2;
    let at = step.iter().position(|l| {
        indent(l) == key_indent && l.trim_end() == format!("{}run: |", " ".repeat(key_indent))
    })?;
    let mut body: Vec<&str> = step[at + 1..]
        .iter()
        .take_while(|l| l.trim().is_empty() || indent(l) > key_indent)
        .copied()
        .collect();
    while body.last().is_some_and(|l| l.trim().is_empty()) {
        body.pop();
    }
    let depth = body
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| indent(l))
        .min()
        .unwrap_or(0);
    Some(
        body.iter()
            .map(|l| l.get(depth..).unwrap_or_default().trim_end().to_owned())
            .collect(),
    )
}

/// What is wrong with the workflow's triggers: other than the weekly
/// schedule, `workflow_dispatch` with nothing under it, and pull requests
/// filtered by exactly [`RUNTIME_RULE_PATHS`] and nothing else.
fn runtime_rule_trigger_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let Some(on) = top_block(&lines, "on:") else {
        return vec!["the workflow has no `on:` block".to_owned()];
    };
    let mut problems = Vec::new();
    let triggers = keys_at(on, 2);
    if triggers != ["schedule:", "workflow_dispatch:", "pull_request:"] {
        problems.push(format!(
            "the triggers are {triggers:?}, not schedule, workflow_dispatch and pull_request"
        ));
    }
    let schedule = child(on, 2, "schedule:").map_or_else(Vec::new, code_lines);
    if schedule != [RUNTIME_RULE_CRON] {
        problems.push(format!(
            "the schedule is {schedule:?}, not [{RUNTIME_RULE_CRON:?}]"
        ));
    }
    let dispatch = child(on, 2, "workflow_dispatch:").map_or_else(Vec::new, code_lines);
    if !dispatch.is_empty() {
        problems.push(format!("workflow_dispatch has {dispatch:?}"));
    }
    let filters = child(on, 2, "pull_request:").map_or_else(Vec::new, |pr| keys_at(pr, 4));
    if filters != ["paths:"] {
        problems.push(format!("pull_request has {filters:?}, not [\"paths:\"]"));
    }
    let paths = runtime_rule_paths(&lines);
    if paths != RUNTIME_RULE_PATHS {
        problems.push(format!(
            "the paths are {paths:?}, not {RUNTIME_RULE_PATHS:?}"
        ));
    }
    problems
}

#[test]
fn the_runtime_rule_triggers_are_exactly_these() -> Result<(), Box<dyn std::error::Error>> {
    let real = runtime_rule_text()?;
    let cron = format!("    {RUNTIME_RULE_CRON}\n");
    let pr = "  pull_request:\n";
    let dispatch = "  workflow_dispatch:\n";
    let failing = [
        (
            real.replace("'17 5 * * 1'", "'0 0 31 2 *'"),
            "the schedule is",
        ),
        (
            real.replace(&cron, &format!("{cron}    - cron: '0 6 * * 1'\n")),
            "the schedule is",
        ),
        (
            real.replace(pr, &format!("{pr}    branches: [main]\n")),
            "pull_request has",
        ),
        (
            real.replace(pr, &format!("{pr}    types: [opened]\n")),
            "pull_request has",
        ),
        (
            real.replace(pr, &format!("{pr}    paths-ignore:\n      - docs/**\n")),
            "pull_request has",
        ),
        (
            real.replace("    paths:\n", "    paths:\n      - '**'\n"),
            "the paths are",
        ),
        (
            real.replace(dispatch, &format!("  push:\n{dispatch}")),
            "the triggers are",
        ),
        (
            real.replace(
                dispatch,
                &format!("  workflow_run:\n    workflows: [CI]\n{dispatch}"),
            ),
            "the triggers are",
        ),
        (
            real.replace(pr, "  pull_request_target:\n"),
            "the triggers are",
        ),
        (
            real.replace(dispatch, "  workflow_dispatch:\n    inputs:\n      x:\n"),
            "workflow_dispatch has",
        ),
    ];
    assert_cases(
        runtime_rule_trigger_problems,
        std::slice::from_ref(&real),
        &failing,
    );
    Ok(())
}

/// What is wrong with the workflow's jobs: not one job `runtime-rule`
/// whose strategy is `fail-fast: false` and a matrix of exactly
/// [`RUNTIME_RULE_ROWS`] under `include:` and nothing else.
fn runtime_rule_job_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (at, job) = match runtime_rule_job(&lines) {
        Ok(found) => found,
        Err(problem) => return vec![problem],
    };
    let mut problems = Vec::new();
    let strategy = child(job, at + 2, "strategy:");
    let keys = strategy.map_or_else(Vec::new, |s| keys_at(s, at + 4));
    if keys != ["fail-fast: false", "matrix:"] {
        problems.push(format!(
            "the strategy is {keys:?}, not fail-fast: false and a matrix"
        ));
    }
    let matrix = strategy.and_then(|s| child(s, at + 4, "matrix:"));
    let keys = matrix.map_or_else(Vec::new, |m| keys_at(m, at + 6));
    if keys != ["include:"] {
        problems.push(format!("the matrix has {keys:?}, not [\"include:\"]"));
    }
    let squeeze = |s: &str| s.split_whitespace().collect::<String>();
    let rows: Vec<String> = matrix
        .and_then(|m| child(m, at + 6, "include:"))
        .map_or_else(Vec::new, |i| {
            code_lines(i).into_iter().map(squeeze).collect()
        });
    if rows != RUNTIME_RULE_ROWS.map(squeeze) {
        problems.push(format!(
            "the matrix rows are {rows:?}, not {RUNTIME_RULE_ROWS:?}"
        ));
    }
    problems
}

#[test]
fn the_runtime_rule_workflow_has_one_job_on_both_architectures()
-> Result<(), Box<dyn std::error::Error>> {
    let real = runtime_rule_text()?;
    let arm = "          - { os: windows-11-arm, arch: arm64, rid: win-arm64 }\n";
    let rows = "the matrix rows are";
    let failing = [
        (
            format!("{real}  second:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: true\n"),
            "the jobs are",
        ),
        (
            real.replace(
                arm,
                &format!("{arm}          - {{ os: windows-2022, arch: x64, rid: win-x64 }}\n"),
            ),
            rows,
        ),
        (real.replace(arm, ""), rows),
        (
            real.replace(
                "        include:\n",
                "        exclude:\n          - os: windows-11-arm\n        include:\n",
            ),
            "the matrix has",
        ),
        (
            real.replace("      fail-fast: false\n", ""),
            "the strategy is",
        ),
    ];
    assert_cases(
        runtime_rule_job_problems,
        std::slice::from_ref(&real),
        &failing,
    );
    Ok(())
}

/// Whether a key can skip a step or a job, its name quoted or not (YAML
/// reads `'if':` as `if:`).
fn runtime_rule_skips(key: &str) -> bool {
    skips(&key.replace(['\'', '"'], ""))
}

/// What could skip a step of the job, let it fail unseen or run it
/// elsewhere than designed: a top-level `defaults:`; a job-level `if:` or
/// `continue-on-error:`; job `defaults:` other than `pwsh` in
/// `platform/windows`; a step's `if:` or `continue-on-error:` other than
/// the upload's `if: failure()`; a step's `shell:` other than the fetch
/// step's `shell: bash`; a step's `working-directory:` other than the
/// fetch step's workspace; a checkout with anything but its `uses:` (a
/// `ref:` would check out other code than the run's).
fn runtime_rule_skip_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut problems = Vec::new();
    if top_block(&lines, "defaults:").is_some() {
        problems.push("the workflow has a top-level `defaults:`".to_owned());
    }
    let (at, job) = match runtime_rule_job(&lines) {
        Ok(found) => found,
        Err(problem) => return vec![problem],
    };
    for key in keys_at(job, at + 2)
        .into_iter()
        .filter(|k| runtime_rule_skips(k))
    {
        problems.push(format!("the job has `{key}`"));
    }
    let defaults = child(job, at + 2, "defaults:").map_or_else(Vec::new, code_lines);
    if defaults != ["run:", "shell: pwsh", "working-directory: platform/windows"] {
        problems.push(format!("the job's defaults are {defaults:?}"));
    }
    for step in job_steps(job, at) {
        let keys = step_keys(step);
        let upload = uses(step, "actions/upload-artifact");
        let fetch = keys.contains(&"name: fetch ONNX Runtime");
        if uses(step, "actions/checkout") && keys.len() != 1 {
            problems.push(format!(
                "the checkout step's keys are {keys:?}, not its `uses:` alone"
            ));
        }
        for key in keys {
            let allowed = (upload && key == "if: failure()")
                || (fetch && key == "shell: bash")
                || (fetch && key == "working-directory: ${{ github.workspace }}");
            let watched = runtime_rule_skips(key)
                || key.starts_with("shell:")
                || key.starts_with("working-directory:");
            if watched && !allowed {
                problems.push(format!("the step `{}` has `{key}`", code_of(step[0])));
            }
        }
    }
    problems
}

#[test]
fn the_runtime_rule_job_skips_nothing() -> Result<(), Box<dyn std::error::Error>> {
    let real = runtime_rule_text()?;
    let job = "    timeout-minutes: 30\n";
    let rule = "      - name: Setup's rule on that package\n";
    let shell = "        shell: pwsh -command \". '{0}'; exit 0\"\n";
    let failing = [
        (
            real.replace(job, &format!("{job}    if: false\n")),
            "the job has `if: false`",
        ),
        (
            real.replace(job, &format!("{job}    continue-on-error: true\n")),
            "the job has `continue-on-error: true`",
        ),
        (
            real.replace(rule, &format!("{rule}        if: false\n")),
            "has `if: false`",
        ),
        (
            real.replace(rule, &format!("{rule}        continue-on-error: true\n")),
            "has `continue-on-error: true`",
        ),
        (
            real.replace(rule, &format!("{rule}{shell}")),
            "has `shell: pwsh -command",
        ),
        (
            real.replace(rule, &format!("{rule}        shell: bash\n")),
            "has `shell: bash`",
        ),
        (
            real.replace("        if: failure()\n", "        if: always()\n"),
            "has `if: always()`",
        ),
        (
            real.replace(
                "        shell: pwsh\n",
                "        shell: pwsh -command \". '{0}'; exit 0\"\n",
            ),
            "the job's defaults are",
        ),
        (
            real.replace("jobs:\n", "defaults:\n  run:\n    shell: bash\njobs:\n"),
            "a top-level `defaults:`",
        ),
        (
            real.replace(rule, &format!("{rule}        'if': false\n")),
            "has `'if': false`",
        ),
        (
            real.replace(
                rule,
                &format!("{rule}        \"continue-on-error\": true\n"),
            ),
            "has `\"continue-on-error\": true`",
        ),
        (
            real.replace(
                "      - uses: actions/checkout@v7\n",
                "      - uses: actions/checkout@v7\n        with:\n          ref: v0.1.0\n",
            ),
            "the checkout step's keys are",
        ),
        (
            real.replace(rule, &format!("{rule}        working-directory: /tmp\n")),
            "has `working-directory: /tmp`",
        ),
    ];
    assert_cases(
        runtime_rule_skip_problems,
        std::slice::from_ref(&real),
        &failing,
    );
    Ok(())
}

/// A step's name, or its action without the version.
fn step_identity(step: &[&str]) -> String {
    let keys = step_keys(step);
    let name = keys.iter().find(|k| k.starts_with("name: "));
    match (name, keys.iter().find(|k| k.starts_with("uses: "))) {
        (Some(name), _) => (*name).to_owned(),
        (None, Some(action)) => action
            .find('@')
            .map_or(*action, |p| &action[..=p])
            .to_owned(),
        (None, None) => code_of(step[0]).to_owned(),
    }
}

/// Which of `lines` the trimmed `body` lacks, each as a problem of `step`.
fn missing_lines(step: &str, body: &[String], lines: &[&str]) -> Vec<String> {
    lines
        .iter()
        .filter(|l| !body.iter().any(|b| b.trim() == **l))
        .map(|l| format!("the step `{step}` lacks the line `{l}`"))
        .collect()
}

/// What is wrong with the job's steps: not exactly [`RUNTIME_RULE_STEPS`]
/// in that order; an address step without `id: address` or one of
/// [`RUNTIME_ADDRESS_LINES`]; a download step whose `env:` is not
/// [`RUNTIME_DOWNLOAD_ENV`] alone or that lacks one of
/// [`RUNTIME_DOWNLOAD_LINES`].
fn runtime_rule_order_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (at, job) = match runtime_rule_job(&lines) {
        Ok(found) => found,
        Err(problem) => return vec![problem],
    };
    let steps = job_steps(job, at);
    let mut problems = Vec::new();
    let found: Vec<String> = steps.iter().map(|s| step_identity(s)).collect();
    if found != RUNTIME_RULE_STEPS {
        problems.push(format!(
            "the steps are {found:?}, not {RUNTIME_RULE_STEPS:?}"
        ));
    }
    match named_step(&steps, "the address") {
        Some(step) => {
            if !step_keys(step).contains(&"id: address") {
                problems.push("the address step has no `id: address`".to_owned());
            }
            let body = run_body(step).unwrap_or_default();
            problems.extend(missing_lines("the address", &body, &RUNTIME_ADDRESS_LINES));
        }
        None => problems.push("no step `the address`".to_owned()),
    }
    match named_step(&steps, "download Microsoft's package") {
        Some(step) => {
            let env = child(step, indent(step[0]) + 2, "env:").map_or_else(Vec::new, code_lines);
            if env != [RUNTIME_DOWNLOAD_ENV] {
                problems.push(format!(
                    "the download's env is {env:?}, not [{RUNTIME_DOWNLOAD_ENV:?}]"
                ));
            }
            let body = run_body(step).unwrap_or_default();
            problems.extend(missing_lines("download", &body, &RUNTIME_DOWNLOAD_LINES));
        }
        None => problems.push("no step `download Microsoft's package`".to_owned()),
    }
    problems
}

#[test]
fn the_runtime_rule_steps_are_in_order() -> Result<(), Box<dyn std::error::Error>> {
    let real = runtime_rule_text()?;
    let start = real
        .find("      - name: download Microsoft's package\n")
        .ok_or("no download step")?;
    let end = real
        .find("      - name: Setup's rule on that package\n")
        .ok_or("no rule step")?;
    let download = &real[start..end];
    let swapped = real.replace(download, "").replace(
        "      - name: the address\n",
        &format!("{download}      - name: the address\n"),
    );
    let between = real.replace(
        "      - name: Setup's rule on that package\n",
        "      - name: something else\n        run: Write-Output x\n      - name: Setup's rule on that package\n",
    );
    let without = |line: &str| {
        real.lines()
            .filter(|l| l.trim() != line)
            .map(|l| format!("{l}\n"))
            .collect::<String>()
    };
    let steps = "the steps are";
    let lacks = "lacks the line";
    let failing = [
        (swapped, steps),
        (between, steps),
        (without(RUNTIME_DOWNLOAD_LINES[3]), lacks),
        (without(RUNTIME_DOWNLOAD_LINES[4]), lacks),
        (without(RUNTIME_DOWNLOAD_LINES[0]), lacks),
        (
            real.replace(
                "--write-out '%{http_code} %{url_effective}' $env:ADDRESS",
                "--write-out '%{http_code} %{url_effective}' https://aka.ms/vc14/vc_redist.x64.exe",
            ),
            lacks,
        ),
        (
            real.replace(
                r#"--output "$env:RUNNER_TEMP\vc_redist.${{ matrix.arch }}.exe" --write-out"#,
                r#"--output "$env:RUNNER_TEMP\other.exe" --write-out"#,
            ),
            lacks,
        ),
        (
            real.replace(
                RUNTIME_DOWNLOAD_ENV,
                "ADDRESS: https://aka.ms/vc14/vc_redist.x64.exe",
            ),
            "the download's env is",
        ),
        (
            real.replace(
                RUNTIME_ADDRESS_LINES[0],
                &RUNTIME_ADDRESS_LINES[0].replacen("@(", "(", 1),
            ),
            lacks,
        ),
        (
            real.replace(RUNTIME_ADDRESS_LINES[2], "$found = $out -match $pattern"),
            lacks,
        ),
        (
            real.replace("        id: address\n", ""),
            "no `id: address`",
        ),
        (
            real.replace(
                r#"-Value "address=$($Matches[1])""#,
                r#"-Value "address=https://aka.ms/x""#,
            ),
            lacks,
        ),
    ];
    assert_cases(
        runtime_rule_order_problems,
        std::slice::from_ref(&real),
        &failing,
    );
    Ok(())
}

/// What is wrong with the rule step: missing, with an `env:`, without
/// `timeout-minutes: 15` (two Setup runs of 5 minutes and a compile), or a
/// body other than [`RUNTIME_RULE_BODY`].
fn runtime_rule_body_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (at, job) = match runtime_rule_job(&lines) {
        Ok(found) => found,
        Err(problem) => return vec![problem],
    };
    let steps = job_steps(job, at);
    let Some(step) = named_step(&steps, "Setup's rule on that package") else {
        return vec!["no step `Setup's rule on that package`".to_owned()];
    };
    let mut problems = Vec::new();
    if step_keys(step).iter().any(|k| k.starts_with("env:")) {
        problems.push("the rule step has an `env:`".to_owned());
    }
    if !step_keys(step).contains(&"timeout-minutes: 15") {
        problems.push("the rule step has no `timeout-minutes: 15`".to_owned());
    }
    let body = run_body(step).map(|b| b.join("\n"));
    if body.as_deref() != Some(RUNTIME_RULE_BODY) {
        problems.push(format!(
            "the rule step's body is {body:?}, not the designed one"
        ));
    }
    problems
}

#[test]
fn the_runtime_rule_step_body_is_exact() -> Result<(), Box<dyn std::error::Error>> {
    let real = runtime_rule_text()?;
    let body = "the rule step's body is";
    let last = "          exit 1\n";
    let failing = [
        (real.replace(last, &format!("{last}          exit 0\n")), body),
        (
            real.replace("if ($exit -eq 0 -and", "if ($exit -ne 1 -and"),
            body,
        ),
        (
            real.lines()
                .filter(|l| !l.contains("$minimum = @("))
                .map(|l| format!("{l}\n"))
                .collect(),
            body,
        ),
        (
            real.replace(
                r#"2>&1 | ForEach-Object { "$_" })
          $exit"#,
                r#"2>&1 | ForEach-Object { "$_" } | Out-Null)
          $exit"#,
            ),
            body,
        ),
        (
            real.replace(
                r#"$out = @(pwsh -NoProfile -NonInteractive -File scripts/tests/installer.tests.ps1 -Arch ${{ matrix.arch }} -Only RuntimeRule"#,
                r#"$out = (pwsh -NoProfile -NonInteractive -File scripts/tests/installer.tests.ps1 -Arch ${{ matrix.arch }} -Only RuntimeRule"#,
            ),
            body,
        ),
        (
            real.replace(
                "      - name: Setup's rule on that package\n",
                "      - name: Setup's rule on that package\n        env:\n          GARIM_INSTALLER_ORT_DIR: x\n",
            ),
            "the rule step has an `env:`",
        ),
    ];
    assert_cases(
        runtime_rule_body_problems,
        std::slice::from_ref(&real),
        &failing,
    );
    Ok(())
}

/// What is wrong with the pull-request filter's paths: none; a glob other
/// than a trailing `/**`; a path, or the directory before `/**`, that is
/// not in the repository (a filter that names nothing never runs).
fn runtime_rule_path_problems(workflow: &str) -> Vec<String> {
    let lines = workflow_lines(workflow);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let paths = runtime_rule_paths(&lines);
    if paths.is_empty() {
        return vec!["the pull-request filter names no path".to_owned()];
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut problems = Vec::new();
    for path in paths {
        let (plain, dir) = match path.strip_suffix("/**") {
            Some(dir) => (dir, true),
            None => (path, false),
        };
        if plain.contains(['*', '?', '[', '!']) {
            problems.push(format!(
                "the path `{path}` has a glob other than a trailing `/**`"
            ));
        } else if (dir && !root.join(plain).is_dir()) || (!dir && !root.join(plain).is_file()) {
            problems.push(format!("the path `{path}` is not in the repository"));
        }
    }
    problems
}

#[test]
fn the_runtime_rule_paths_exist() -> Result<(), Box<dyn std::error::Error>> {
    let real = runtime_rule_text()?;
    let absent = "is not in the repository";
    let failing = [
        (
            real.replace("scripts/fetch_onnxruntime.py", "scripts/fetch_onnx.py"),
            absent,
        ),
        (
            real.replace(
                "platform/windows/installer/**",
                "platform/windows/install/**",
            ),
            absent,
        ),
        (
            real.replace("platform/windows/scripts/**", "platform/*/scripts/**"),
            "has a glob other than",
        ),
        (
            real.replace(
                "    paths:\n",
                "    paths:\n      - platform/windows/installer/garim.iss/**\n",
            ),
            absent,
        ),
    ];
    assert_cases(
        runtime_rule_path_problems,
        std::slice::from_ref(&real),
        &failing,
    );
    Ok(())
}

/// The files that may name a mask shape's own constructor in product code:
/// the shape's module, where `MaskShape::of` turns a kind into a shape, and
/// `hooks.rs`, built only under the `test-hooks` feature, whose
/// `MaskBench::dental` and `three_panel` name a shape on purpose.
const SHAPE_CONSTRUCTORS_ALLOWED_IN: [&str; 2] = [
    "garim-render/src/mask_geometry/shape.rs",
    "garim-render/src/hooks.rs",
];

/// The one product line of `pipeline/output.rs` that names `mask_kind`:
/// the cover a pair is drawn with takes the pair's own kind.
const PAIRS_KIND: &str = "mask_kind: pair.settings.render.mask_kind,";

/// The product lines of `text`, a source at `path` (relative to `crates/`),
/// that break "one mask kind per frame" (ADR-0025, amendment of
/// 2026-12-13): a shape's own constructor (`MaskShape::dental(`,
/// `MaskShape::three_panel(`) in `garim-app/src` or `garim-render/src`
/// outside [`SHAPE_CONSTRUCTORS_ALLOWED_IN`]; in `garim-app/src`,
/// `MaskShape::of(` outside `pipeline/mod.rs` (where the gate builds its
/// two shapes), `.with_mask(` anywhere (a cover gets its mask from its own
/// settings' kind, `with_own_mask`), `MaskReady::new(` outside
/// `source.rs` (the one gate the product starts), and in
/// `pipeline/output.rs` `mask_kind` on any line but [`PAIRS_KIND`] (the
/// output draws a pair with the kind its trust test read, and no other).
/// Test module files and `#[cfg(test)]` items are not read; neither are
/// other crates, tests, benches or examples. By text, one line at a time:
/// a net for slips.
fn one_mask_kind_violations(path: &str, text: &str) -> Vec<String> {
    let app = path.starts_with("garim-app/src/");
    if !(app || path.starts_with("garim-render/src/")) || is_test_module_file(path) {
        return Vec::new();
    }
    let output = path == "garim-app/src/pipeline/output.rs";
    product_lines(text)
        .into_iter()
        .filter(|line| {
            let constructor = (line.contains("MaskShape::dental(")
                || line.contains("MaskShape::three_panel("))
                && !SHAPE_CONSTRUCTORS_ALLOWED_IN.contains(&path);
            let of = line.contains("MaskShape::of(") && path != "garim-app/src/pipeline/mod.rs";
            let gate = line.contains("MaskReady::new(") && path != "garim-app/src/source.rs";
            let kind = output && line.contains("mask_kind") && line != PAIRS_KIND;
            constructor || kind || (app && (of || line.contains(".with_mask(") || gate))
        })
        .map(|line| format!("{path}: {line}"))
        .collect()
}

/// The product lines of `garim-app/src` that name `pattern`, as `path: line`.
fn app_product_lines_naming(sources: &[(String, String)], pattern: &str) -> Vec<String> {
    sources
        .iter()
        .filter(|(path, _)| path.starts_with("garim-app/src/") && !is_test_module_file(path))
        .flat_map(|(path, text)| {
            product_lines(text)
                .into_iter()
                .filter(|line| line.contains(pattern))
                .map(move |line| format!("{path}: {line}"))
        })
        .collect()
}

/// One mask kind per frame, by text: the drawing and the trust test get
/// their shape from the frame's kind, so no product line names a shape's
/// own constructor or hands a cover a shape beside its settings; the gate
/// builds its shapes once, in `MaskReady::new`, which the product calls
/// once (ADR-0025, amendment of 2026-12-13).
#[test]
fn one_mask_kind_per_frame_by_text() -> Result<(), Box<dyn std::error::Error>> {
    // Each pattern caught on a planted line, with LF and with CRLF.
    let planted = [
        ("garim-app/src/artwork.rs", "let s = MaskShape::dental();"),
        (
            "garim-render/src/frame_cover.rs",
            "let s = MaskShape::three_panel()?;",
        ),
        (
            "garim-app/src/pipeline/inference.rs",
            "let s = MaskShape::of(kind);",
        ),
        (
            "garim-app/src/artwork.rs",
            "FrameCover::new(size, render, covers)?.with_mask(shape)",
        ),
        (
            "garim-app/src/window/app.rs",
            "let gate = pipeline::MaskReady::new();",
        ),
        (
            "garim-app/src/pipeline/output.rs",
            "let render = RenderSettings { mask_kind: current.render.mask_kind, ..current.render };",
        ),
    ];
    for (path, line) in planted {
        for ending in ["\n", "\r\n"] {
            let text = format!("fn a() {{{ending}{line}{ending}}}{ending}");
            assert_eq!(
                one_mask_kind_violations(path, &text).len(),
                1,
                "{path}: {line:?}"
            );
        }
    }
    // Allowed: the named places, comments, test items and test files, and
    // the crates the rule does not cover.
    let allowed = [
        (
            "garim-render/src/mask_geometry/shape.rs",
            "MaskKind::Dental => MaskShape::dental(),",
        ),
        (
            "garim-render/src/hooks.rs",
            "MaskBench::with_shape(MaskShape::dental()?, frame)",
        ),
        (
            "garim-app/src/pipeline/mod.rs",
            "let shape = MaskShape::of(kind);",
        ),
        ("garim-app/src/source.rs", "pipeline::MaskReady::new(),"),
        (
            "garim-app/src/artwork.rs",
            "// MaskShape::dental() is named in a comment",
        ),
        (
            "garim-app/src/pipeline/mod.rs",
            "#[cfg(test)]\nfn t() { MaskReady::new(); }",
        ),
        (
            "garim-app/src/window/app/tests.rs",
            "pipeline::MaskReady::new(),",
        ),
        (
            "garim-app/tests/pipeline/support.rs",
            "x.with_mask(MaskShape::dental())",
        ),
        (
            "garim-render/benches/cover.rs",
            "x.with_mask(MaskShape::dental())",
        ),
        ("garim-render/src/frame_cover.rs", "self.with_mask(shape)"),
        (
            "garim-app/src/pipeline/output.rs",
            "mask_kind: pair.settings.render.mask_kind,",
        ),
        (
            "garim-app/src/pipeline/output.rs",
            "#[cfg(test)]\nfn t() { let k = r.mask_kind; }",
        ),
    ];
    for (path, line) in allowed {
        let text = format!("{line}\n");
        let found = one_mask_kind_violations(path, &text);
        assert!(found.is_empty(), "{path}: {found:?}");
    }
    let mut sources = crate_sources("garim-app")?;
    sources.extend(crate_sources("garim-render")?);
    let found: Vec<_> = sources
        .iter()
        .flat_map(|(path, text)| one_mask_kind_violations(path, text))
        .collect();
    assert!(found.is_empty(), "{found:?}");
    // The gate builds its shapes in one line, and the product makes one gate.
    let of = app_product_lines_naming(&sources, "MaskShape::of(");
    let expected_of = ["garim-app/src/pipeline/mod.rs: let shape = MaskShape::of(kind);"];
    assert_eq!(of, expected_of, "{of:?}");
    // The output names the kind once: where it reads the pair's.
    let kinds = app_product_lines_naming(&sources, "mask_kind");
    let in_output: Vec<_> = kinds
        .iter()
        .filter(|line| line.starts_with("garim-app/src/pipeline/output.rs: "))
        .collect();
    assert_eq!(
        in_output,
        [&format!("garim-app/src/pipeline/output.rs: {PAIRS_KIND}")],
        "{in_output:?}"
    );
    let new = app_product_lines_naming(&sources, "MaskReady::new(");
    assert_eq!(
        new,
        ["garim-app/src/source.rs: pipeline::MaskReady::new(),"],
        "{new:?}"
    );
    Ok(())
}

/// The one product line that gives `Covering::Off` as a value: the window's
/// 비활성 segment, the one control that switches covering off (ADR-0004,
/// amendment of 2026-12-13).
const COVERING_OFF_GIVEN: (&str, &str) = (
    "garim-app/src/window/controls.rs",
    "now_covering = Covering::Off;",
);

/// The one product line that names `Covering::Off` to read it outside the
/// window's control: `keeper.rs`'s `effective`, which, while Garim's window
/// is not shown, reads `Off` only to replace it with `On`
/// ([`COVERING_ASSIGNED`]'s line in that file).
const COVERING_OFF_READ: (&str, &str) = (
    "garim-app/src/keeper.rs",
    "if needs.covering_off && given.covering == Covering::Off {",
);

/// The product assignments to a `covering` field: in `garim-app/src`, the
/// only lines with `.covering =` (not `==`) are these, once each. In
/// `keeper.rs`, `effective` may only turn covering on, the constant `On`
/// on its right side. In `window/app.rs`, `App`'s switch takes the bare
/// `covering` bound from the controls' report (`if let Some(covering) =
/// output.covering`). The other writes text can see are refused everywhere
/// in `garim-app/src` ([`writes_covering_otherwise`]): `&mut
/// self.covering`, and a line naming `covering` with `mem::replace`,
/// `mem::swap` or `mem::take`.
const COVERING_ASSIGNED: [(&str, &str); 2] = [
    ("garim-app/src/keeper.rs", "given.covering = Covering::On;"),
    ("garim-app/src/window/app.rs", "self.covering = covering;"),
];

/// The product lines that give a `covering:` field a value: `On` where
/// `UserSettings` builds `pipeline::Settings` (`pipeline_with`) and where
/// `App::new` sets the window's switch; `App::pipeline_settings`, the one
/// builder of the pipeline's snapshot, from that switch; the inference
/// thread handing the snapshot's switch to the policy's `PolicyInput`; and
/// the controls' report of a change.
const COVERING_VALUES: [(&str, &str); 5] = [
    (
        "garim-app/src/pipeline/inference.rs",
        "covering: settings.covering,",
    ),
    ("garim-app/src/settings.rs", "covering: Covering::On,"),
    ("garim-app/src/window/app.rs", "covering: Covering::On,"),
    ("garim-app/src/window/app.rs", "covering: self.covering,"),
    (
        "garim-app/src/window/controls.rs",
        "covering: (now_covering != covering).then_some(now_covering),",
    ),
];

/// The product lines of `text`, a source at `path` (relative to `crates/`),
/// that could switch covering off other than by the window's control
/// (ADR-0004, amendment of 2026-12-13): in every crate's `src`,
/// `Covering::Off` named other than by reading it ([`gives_off`]), spelled
/// another way ([`spells_off_otherwise`]), the type aliased
/// ([`aliases_covering`]), and, in a file that defines or implements
/// `Covering`, `Self::Off` given as a value; in `garim-app/src`, also every
/// line of [`app_line_could_switch`]. A line of
/// [`COVERING_OFF_GIVEN`], [`COVERING_OFF_READ`], [`COVERING_ASSIGNED`] or
/// [`COVERING_VALUES`] is allowed once in its own file; a second copy, or
/// the same line in another file, is found, so a new way to the switch
/// fails here and is looked at. Test module files and `#[cfg(test)]` items
/// are not read; neither are tests, benches or examples. By text, one line
/// at a time: a net for slips, not a proof.
fn covering_off_violations(path: &str, text: &str) -> Vec<String> {
    let product = path.split('/').nth(1) == Some("src") && !is_test_module_file(path);
    if !product {
        return Vec::new();
    }
    let app = path.starts_with("garim-app/src/");
    let mut allowed = covering_lines_allowed_in(path);
    let lines = product_lines(text);
    // Inside `Covering`'s own definition or impls, `Self::Off` is the value.
    let own_impl = path == "garim-core/src/signal.rs"
        || lines
            .iter()
            .any(|line| line.contains("for Covering") || line.contains("impl Covering"));
    let mut found = Vec::new();
    for line in lines {
        let self_off = own_impl
            && line
                .match_indices("Self::Off")
                .any(|(at, found)| !reads_at(&line, at, found.len()));
        let caught = gives_off(&line)
            || spells_off_otherwise(&line)
            || aliases_covering(&line)
            || self_off
            || (app && app_line_could_switch(&line));
        if !caught {
            continue;
        }
        // Each allowed line is used up by its first copy.
        match allowed.iter().position(|allow| *allow == line) {
            Some(at) => {
                allowed.remove(at);
            }
            None => found.push(format!("{path}: {line}")),
        }
    }
    found
}

/// The listed covering lines ([`covering_off_violations`]) of the file at
/// `path`.
fn covering_lines_allowed_in(path: &str) -> Vec<&'static str> {
    [COVERING_OFF_GIVEN, COVERING_OFF_READ]
        .iter()
        .chain(COVERING_ASSIGNED.iter())
        .chain(COVERING_VALUES.iter())
        .filter(|(file, _)| *file == path)
        .map(|(_, line)| *line)
        .collect()
}

/// Whether `line` names `Covering::Off` other than by reading it (a
/// comparison, `== Covering::Off` or `!= Covering::Off`, or a `match` arm,
/// `Covering::Off =>`), or brings `Covering`'s variants into scope
/// (`Covering::*`, `Covering::{`), after which a bare `Off` could give the
/// value unseen. Any other mention gives a field, a binding or an argument
/// the value. For every crate's product code.
fn gives_off(line: &str) -> bool {
    let variants = line.contains("Covering::*") || line.contains("Covering::{");
    variants
        || line
            .match_indices("Covering::Off")
            .any(|(at, found)| !reads_at(line, at, found.len()))
}

/// Whether the `len` bytes at `at` of `line` are read, not given: after
/// `==` or `!=`, or before `=>` (a `match` arm).
fn reads_at(line: &str, at: usize, len: usize) -> bool {
    let before = line[..at].trim_end();
    let after = line[at + len..].trim_start();
    before.ends_with("==") || before.ends_with("!=") || after.starts_with("=>")
}

/// Whether `line` names a variant `Off` through a path the type's name
/// does not lead: a qualified path (`<Covering>::Off`, any `>::Off`) or a
/// macro's (`$t::Off`, `$crate::…::Off`). Read or given alike: no product
/// line spells a variant so, and one that does is looked at.
fn spells_off_otherwise(line: &str) -> bool {
    let path_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == ':' || c == '$';
    line.match_indices("::Off").any(|(at, found)| {
        let next = line[at + found.len()..].chars().next();
        if next.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            return false;
        }
        let before = &line[..at];
        let path = &before[before.trim_end_matches(path_char).len()..];
        before.ends_with('>') || path.contains('$')
    })
}

/// Whether `line` names `Covering` under another name, after which that
/// name's `Off` gives the value unseen: a `type` whose path ends in
/// `Covering` (`type C = garim_core::Covering;`), or `Covering as` in a
/// `use` (on its line or in a group spread over lines). For every crate's
/// product code; a plain `use … Covering;` or a group naming it stays
/// allowed.
fn aliases_covering(line: &str) -> bool {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let typed = line.split_whitespace().any(|word| word == "type")
        && line.contains('=')
        && line
            .strip_suffix("Covering;")
            .is_some_and(|head| !head.ends_with(ident));
    let renamed = line
        .match_indices("Covering as ")
        .any(|(at, _)| !line[..at].ends_with(ident));
    typed || renamed
}

/// Whether `line`, product code of `garim-app/src`, could set covering
/// off: `Covering::Off` named at all, `Covering`'s variants imported whole
/// or in a group, the type re-exported (a `pub use` line naming it), a
/// `covering` field given a value ([`gives_covering_value`]), assigned
/// ([`assigns_covering`]), written another way
/// ([`writes_covering_otherwise`]) or named bare ([`names_covering_bare`]).
fn app_line_could_switch(line: &str) -> bool {
    let named = ["Covering::Off", "Covering::*", "Covering::{"]
        .iter()
        .any(|pattern| line.contains(pattern));
    let reexport = line.starts_with("pub") && line.contains(" use ") && line.contains("Covering");
    named
        || reexport
        || gives_covering_value(line)
        || assigns_covering(line)
        || writes_covering_otherwise(line)
        || names_covering_bare(line)
}

/// Whether `line` could write `App`'s switch other than by assignment: a
/// mutable borrow (`&mut self.covering`), or the standard library's
/// `mem::replace`, `mem::swap` or `mem::take` on a line naming `covering`.
fn writes_covering_otherwise(line: &str) -> bool {
    let swaps = ["mem::replace", "mem::swap", "mem::take"]
        .iter()
        .any(|call| line.contains(call));
    line.contains("&mut self.covering") || (swaps && line.contains("covering"))
}

/// Whether the `covering` found at byte `at` of `line` is the name itself,
/// not the end of another (`skipped_not_covering`, `now_covering`) nor a
/// field read (`settings.covering`).
fn own_covering(line: &str, at: usize) -> bool {
    let before = line[..at].chars().next_back();
    !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

/// Whether `line` gives a `covering:` field a value. A declaration
/// (`covering: Covering,`, `covering: Option<Covering>,`, a parameter
/// `covering: Covering)`) names a type and gives none.
fn gives_covering_value(line: &str) -> bool {
    line.match_indices("covering:").any(|(at, found)| {
        let rest = line[at + found.len()..].trim_start();
        let declared = (rest.starts_with("Covering") && !rest.starts_with("Covering::"))
            || rest.starts_with("Option<Covering>");
        own_covering(line, at) && !declared
    })
}

/// Whether `line` assigns a `covering` field (`.covering =`, not `==`).
fn assigns_covering(line: &str) -> bool {
    line.match_indices(".covering =")
        .any(|(at, found)| !line[at + found.len()..].starts_with('='))
}

/// Whether `line` names `covering` bare before `,`, `}` or the line's end:
/// a shorthand field init, which can hand a `covering` field any binding of
/// that name. Text cannot tell it from a tuple element or a pattern in the
/// same place, so all are refused; the product's parameters and tuples
/// named `covering` end in `)`, `:` or `;`, which a shorthand init cannot.
fn names_covering_bare(line: &str) -> bool {
    line.match_indices("covering").any(|(at, found)| {
        let rest = line[at + found.len()..].trim_start();
        own_covering(line, at)
            && (rest.starts_with(',') || rest.starts_with('}') || rest.is_empty())
    })
}

/// The product lines of `sources` (`src`, outside test modules) that
/// `test` picks, as `path: line`.
fn product_src_lines(sources: &[(String, String)], test: fn(&str) -> bool) -> Vec<String> {
    sources
        .iter()
        .filter(|(path, _)| path.split('/').nth(1) == Some("src") && !is_test_module_file(path))
        .flat_map(|(path, text)| {
            product_lines(text)
                .into_iter()
                .filter(|line| test(line))
                .map(move |line| format!("{path}: {line}"))
        })
        .collect()
}

/// Only the window's control switches covering off (ADR-0004, amendment of
/// 2026-12-13): `Covering::Off` is given as a value on one product line, in
/// `window/controls.rs`; outside it, `garim-app/src` names `Off` only on
/// [`COVERING_OFF_READ`]'s line, where `keeper.rs`'s `effective` reads it to
/// turn covering on while Garim's window is not shown; a `covering` field
/// is assigned only on [`COVERING_ASSIGNED`]'s lines (`App`'s switch from
/// the controls' report, which starts `On`, and `effective`'s `On`); and
/// `covering:` is given a value only on the lines of [`COVERING_VALUES`].
#[test]
fn only_the_windows_control_switches_covering_off() -> Result<(), Box<dyn std::error::Error>> {
    // Each pattern caught on a planted line, with LF and with CRLF, in a
    // file that also holds that file's allowed lines.
    let planted = [
        // (1) `Covering::Off` as a value: a second copy of the control's
        // line, another line in its file, and any other file or crate.
        (
            "garim-app/src/window/controls.rs",
            "now_covering = Covering::Off;",
        ),
        (
            "garim-app/src/window/controls.rs",
            "let off = Covering::Off;",
        ),
        (
            "garim-app/src/window/app.rs",
            "now_covering = Covering::Off;",
        ),
        (
            "garim-app/src/window/app.rs",
            "settings.covering = Covering::Off;",
        ),
        ("garim-app/src/settings.rs", "covering: Covering::Off,"),
        (
            "garim-render/src/frame_cover.rs",
            "draw(frame, Covering::Off)",
        ),
        (
            "garim-core/src/policy.rs",
            "let input = PolicyInput { covering: Covering::Off, ..*input };",
        ),
        ("garim-core/src/policy/hold.rs", "let off = Covering::Off;"),
        (
            "garim-vision/src/tracker.rs",
            "input.covering = Covering::Off;",
        ),
        (
            "garim-vcam/src/lib.rs",
            "let c = if a { Covering::Off } else { b };",
        ),
        // `matches!` on the line does not make `Covering::Off` a read.
        (
            "garim-core/src/policy.rs",
            "let c = matches!(a, B).then_some(Covering::Off);",
        ),
        // Variant imports, aliases and re-exports.
        (
            "garim-app/src/window/app.rs",
            "use garim_core::Covering::*;",
        ),
        (
            "garim-app/src/window/app.rs",
            "use garim_core::Covering::{Off, On};",
        ),
        (
            "garim-app/src/window/app.rs",
            "use garim_core::Covering as C;",
        ),
        (
            "garim-render/src/frame_cover.rs",
            "use garim_core::Covering::*;",
        ),
        (
            "garim-vision/src/lib.rs",
            "use garim_core::Covering::{Off, On};",
        ),
        (
            "garim-core/src/policy.rs",
            "use crate::signal::Covering::{Off};",
        ),
        ("garim-app/src/pipeline/mod.rs", "type Switch = Covering;"),
        (
            "garim-app/src/pipeline/mod.rs",
            "pub use garim_core::Covering;",
        ),
        (
            "garim-app/src/pipeline/mod.rs",
            "pub(crate) use garim_core::{Covering, PolicyOutput};",
        ),
        // `effective` in `keeper.rs` may only turn covering on: giving it
        // `Off` there, a second copy of its lines, or its read of `Off` in
        // another file is found.
        ("garim-app/src/keeper.rs", "given.covering = Covering::Off;"),
        ("garim-app/src/keeper.rs", "given.covering = Covering::On;"),
        (
            "garim-app/src/keeper.rs",
            "if needs.covering_off && given.covering == Covering::Off {",
        ),
        (
            "garim-app/src/window/app.rs",
            "if needs.covering_off && given.covering == Covering::Off {",
        ),
        // (2) `App`'s switch: another value, a second copy, another file.
        (
            "garim-app/src/window/app.rs",
            "self.covering = Covering::Off;",
        ),
        ("garim-app/src/window/app.rs", "self.covering = covering;"),
        (
            "garim-app/src/window/controls.rs",
            "self.covering = covering;",
        ),
        (
            "garim-app/src/window/settings_view.rs",
            "self.covering = other;",
        ),
        // (3) A `covering:` value other than the listed lines, a second
        // copy of one, or one in another file.
        ("garim-app/src/settings.rs", "covering: off,"),
        ("garim-app/src/keeper.rs", "covering: Covering::On,"),
        ("garim-app/src/window/app.rs", "covering: Covering::On,"),
        ("garim-app/src/window/app.rs", "covering: self.covering,"),
        (
            "garim-app/src/pipeline/output.rs",
            "covering: settings.covering,",
        ),
        (
            "garim-app/src/keeper.rs",
            "let s = Settings { covering: Default::default(), ..s };",
        ),
        (
            "garim-app/src/keeper.rs",
            "covering: if off { a } else { b },",
        ),
        // (4) Any other assignment, and a bare `covering` where a
        // shorthand init could stand.
        ("garim-app/src/window/app.rs", "s.covering = flipped;"),
        (
            "garim-app/src/window/app.rs",
            "settings.covering = Covering::On;",
        ),
        (
            "garim-app/src/window/app.rs",
            "next.covering = current.covering;",
        ),
        ("garim-app/src/window/controls.rs", "covering,"),
        (
            "garim-app/src/keeper.rs",
            "let s = Settings { covering, ..s };",
        ),
        (
            "garim-app/src/keeper.rs",
            "Settings { face_lost, covering }",
        ),
        (
            "garim-app/src/keeper.rs",
            "let Settings { covering, .. } = s;",
        ),
        // Other spellings of the value, in any crate: an alias of the type
        // under another name, a qualified path, `Self::Off` where
        // `Covering` is defined or implemented, and a macro's `$t::Off`.
        (
            "garim-render/src/frame_cover.rs",
            "type C = garim_core::Covering;",
        ),
        (
            "garim-core/src/policy.rs",
            "pub(crate) type Switch = crate::signal::Covering;",
        ),
        ("garim-vision/src/lib.rs", "use garim_core::Covering as C;"),
        (
            "garim-core/src/policy.rs",
            "use crate::signal::{Covering as C, PolicyOutput};",
        ),
        ("garim-render/src/frame_cover.rs", "Covering as C,"),
        (
            "garim-render/src/frame_cover.rs",
            "draw(frame, <Covering>::Off)",
        ),
        (
            "garim-app/src/window/app.rs",
            "let c = <garim_core::Covering>::Off;",
        ),
        ("garim-core/src/policy.rs", "let c = <C>::Off;"),
        ("garim-core/src/signal.rs", "let off = Self::Off;"),
        (
            "garim-core/src/policy.rs",
            "impl Not for Covering { fn not(self) -> Self { Self::Off } }",
        ),
        ("garim-render/src/lib.rs", "let c = $t::Off;"),
        ("garim-app/src/window/app.rs", "x == $crate::Covering::Off"),
        // Other writes of `App`'s field: a mutable borrow, and the
        // standard library's replace, swap and take.
        ("garim-app/src/window/app.rs", "flip(&mut self.covering);"),
        (
            "garim-app/src/window/app.rs",
            "let was = std::mem::replace(&mut self.covering, next);",
        ),
        (
            "garim-app/src/window/app.rs",
            "mem::swap(&mut a.covering, &mut b);",
        ),
        (
            "garim-app/src/window/settings_view.rs",
            "let c = core::mem::take(&mut s.covering);",
        ),
    ];
    for (path, line) in planted {
        for ending in ["\n", "\r\n"] {
            let mut lines = covering_lines_allowed_in(path);
            lines.push(line);
            let text = format!("fn a() {{{ending}{}{ending}}}{ending}", lines.join(ending));
            let found = covering_off_violations(path, &text);
            assert_eq!(found, [format!("{path}: {line}")], "{path}: {line:?}");
        }
    }
    // Allowed: the listed lines in their files, declarations, comparisons,
    // the parameters, tuples and patterns named `covering` that the window
    // has, comments, test items and test files.
    let mut allowed: Vec<(&str, &str)> = [COVERING_OFF_GIVEN, COVERING_OFF_READ]
        .into_iter()
        .chain(COVERING_ASSIGNED)
        .chain(COVERING_VALUES)
        .collect();
    allowed.extend([
        ("garim-app/src/pipeline/mod.rs", "pub covering: Covering,"),
        (
            "garim-app/src/pipeline/output.rs",
            "covering == Covering::On && pair.plan.policy() == PolicyOutput::NotCovering",
        ),
        (
            "garim-app/src/pipeline/output.rs",
            "if current.covering == Covering::On && policy == PolicyOutput::NotCovering {",
        ),
        (
            "garim-app/src/pipeline/status.rs",
            "skipped_not_covering: 0,",
        ),
        (
            "garim-app/src/window/controls.rs",
            "pub(crate) covering: Option<Covering>,",
        ),
        (
            "garim-app/src/window/controls.rs",
            "(user, covering): (&UserSettings, Covering),",
        ),
        (
            "garim-app/src/window/controls.rs",
            "let mut now_covering = covering;",
        ),
        (
            "garim-app/src/window/controls.rs",
            "if let Some(index) = style_control(ui, strings, style_row, (user.style, covering)) {",
        ),
        (
            "garim-app/src/window/controls.rs",
            "now_covering = Covering::On;",
        ),
        (
            "garim-app/src/window/controls.rs",
            "middle_control(ui, strings, slot, (&mut next, now_covering), pictures);",
        ),
        (
            "garim-app/src/window/controls.rs",
            "(style, covering): (CoverStyle, Covering),",
        ),
        (
            "garim-app/src/window/controls.rs",
            "let chosen = if covering == Covering::On {",
        ),
        (
            "garim-app/src/window/controls.rs",
            "(next, covering): (&mut UserSettings, Covering),",
        ),
        ("garim-app/src/window/app.rs", "covering: Covering,"),
        (
            "garim-app/src/window/app.rs",
            "if let Some(covering) = output.covering {",
        ),
        (
            "garim-app/src/window/app.rs",
            "if output.covering.is_some() && !sent {",
        ),
        (
            "garim-app/src/window/app.rs",
            "let choices = ((&self.saved.user, self.covering), &mut self.pictures);",
        ),
        (
            "garim-app/src/window/app.rs",
            "let (screen, shown) = (self.screen, (&user, camera, fill, self.covering));",
        ),
        (
            "garim-app/src/window/app.rs",
            "(choices, pictures): ((&UserSettings, Covering), &mut EmojiPictures),",
        ),
        (
            "garim-app/src/window/app.rs",
            "(user, camera, fill, covering): (",
        ),
        (
            "garim-app/src/window/app.rs",
            "let shown = (user, camera, fill, auto_update, covering);",
        ),
        (
            "garim-app/src/window/settings_view.rs",
            "(user, camera, fill, auto_update, covering): Shown<'_>,",
        ),
        ("garim-app/src/window/settings_view.rs", "Covering,"),
        (
            "garim-app/src/window/settings_view.rs",
            "if covering == Covering::On {",
        ),
        ("garim-app/src/pipeline/mod.rs", "use garim_core::Covering;"),
        (
            "garim-app/src/settings.rs",
            "// covering: Covering::Off in a comment",
        ),
        (
            "garim-app/src/pipeline/output.rs",
            "#[cfg(test)]\nfn t() { let s = Settings { covering: Covering::Off, ..s }; }",
        ),
        (
            "garim-app/src/window/app/tests.rs",
            "covering: Covering::Off,",
        ),
        ("garim-app/tests/pipeline.rs", "covering: Covering::Off,"),
        ("garim-app/examples/demo.rs", "covering: Covering::Off,"),
        // `garim-core/src` reads the value: the variant, comparisons and
        // a `match` arm.
        ("garim-core/src/signal.rs", "Off,"),
        (
            "garim-core/src/policy.rs",
            "if input.covering == Covering::Off && output != PolicyOutput::Neutral {",
        ),
        (
            "garim-core/src/policy/hold.rs",
            "} else if input.covering == Covering::Off {",
        ),
        (
            "garim-core/src/policy.rs",
            "if input.covering != Covering::Off {",
        ),
        (
            "garim-core/src/policy.rs",
            "Covering::Off => PolicyOutput::NotCovering,",
        ),
        (
            "garim-core/src/policy/tests/hold.rs",
            "m.rig.covering = Covering::Off;",
        ),
        ("garim-core/tests/alloc.rs", "covering: Covering::Off,"),
        // `Self::Off` read where `Covering` is defined, and given in a file
        // of another enum (the Linux helper's own `Off`); a type whose
        // name only ends in `Covering`; the imports the product has.
        ("garim-core/src/signal.rs", "if self == Self::Off {"),
        ("garim-core/src/signal.rs", "Self::Off => \"off\","),
        ("garim-app/src/linux_env.rs", "Self::Off => \"Off\","),
        ("garim-app/src/linux_env.rs", "let mode = Self::Off;"),
        (
            "garim-render/src/lib.rs",
            "type Cover = garim_core::NotCovering;",
        ),
        (
            "garim-core/src/policy.rs",
            "use crate::signal::{Covering, FaceLostSetting, PersonSignal, PolicyConfig, PolicyOutput};",
        ),
        (
            "garim-app/src/window/controls.rs",
            "use garim_core::{CoverStyle, Covering};",
        ),
        (
            "garim-core/src/lib.rs",
            "Covering, FREEZE_BOUND, FaceLostSetting, PersonSignal, PolicyConfig, PolicyOutput,",
        ),
    ]);
    for (path, line) in allowed {
        for ending in ["\n", "\r\n"] {
            let text = format!("{line}{ending}");
            let found = covering_off_violations(path, &text);
            assert!(found.is_empty(), "{path}: {found:?}");
        }
    }
    let crates = [
        "garim-app",
        "garim-capture",
        "garim-core",
        "garim-render",
        "garim-vcam",
        "garim-vision",
    ];
    let mut everywhere = Vec::new();
    for name in crates {
        everywhere.extend(crate_sources(name)?);
    }
    let found: Vec<_> = everywhere
        .iter()
        .flat_map(|(path, text)| covering_off_violations(path, text))
        .collect();
    assert!(found.is_empty(), "{found:?}");
    // The allowed lines are each there, once: the rule above alone would
    // also pass if one of them were gone.
    let entry = |(path, line): (&str, &str)| format!("{path}: {line}");
    let off = product_src_lines(&everywhere, gives_off);
    assert_eq!(off, [entry(COVERING_OFF_GIVEN)], "{off:?}");
    let app = crate_sources("garim-app")?;
    let mut named_off = product_src_lines(&app, |line| line.contains("Covering::Off"));
    named_off.sort();
    let expected_off = [entry(COVERING_OFF_READ), entry(COVERING_OFF_GIVEN)];
    assert_eq!(named_off, expected_off, "{named_off:?}");
    let mut assigned = product_src_lines(&app, assigns_covering);
    assigned.sort();
    let expected_assigned = COVERING_ASSIGNED.map(entry);
    assert_eq!(assigned, expected_assigned, "{assigned:?}");
    let mut values = product_src_lines(&app, gives_covering_value);
    values.sort();
    let expected = COVERING_VALUES.map(entry);
    assert_eq!(values, expected, "{values:?}");
    // The one-line imports that name `Covering`, all plain: a new one is
    // looked at here (the alias rule above refuses a renaming one).
    let imports_covering = |line: &str| {
        let import = ["use ", "pub use ", "pub(crate) use "]
            .iter()
            .any(|start| line.starts_with(start));
        import && line.contains("Covering")
    };
    let mut imports = product_src_lines(&everywhere, imports_covering);
    imports.sort();
    let expected_imports = [
        "garim-app/src/keeper.rs: use garim_core::{Covering, FaceLostSetting};",
        "garim-app/src/settings.rs: use garim_core::{CoverMargin, CoverStyle, Covering, FaceLostSetting};",
        "garim-app/src/window/app.rs: use garim_core::{Covering, FrameSize};",
        "garim-app/src/window/controls.rs: use garim_core::{CoverStyle, Covering};",
        "garim-app/src/window/settings_view.rs: use garim_core::{CoverMargin, Covering};",
        "garim-core/src/policy.rs: use crate::signal::{Covering, FaceLostSetting, PersonSignal, PolicyConfig, PolicyOutput};",
    ];
    assert_eq!(imports, expected_imports, "{imports:?}");
    Ok(())
}

/// The configuration that runs the CoreML test binary's tests one at a time,
/// as `.config/nextest.toml` ends with it.
const SERIAL_GROUP_CONFIGURATION: &str = "\
# Tests that must not run at the same time as each other. nextest starts
# every test as its own process; a group's `max-threads = 1` runs its tests
# one at a time.
[test-groups]
# Processes that predict through CoreML share Metal's shader cache, one
# directory per user for executables without a bundle. One of these tests
# crashed in that cache's code during a whole run (SIGBUS in
# MTLCompilerFSCache, 2026-12-29); the likely cause is two such processes
# on the cache at once.
coreml = { max-threads = 1 }

[[profile.default.overrides]]
filter = 'binary_id(garim-vision::coreml_session)'
test-group = 'coreml'
";

/// The group's one line, and the override's two, as [`nextest_lines`] gives
/// them.
const COREML_GROUP_LINE: &str = "coreml={max-threads=1}";
const COREML_FILTER_LINE: &str = "filter='binary_id(garim-vision::coreml_session)'";
const COREML_TEST_GROUP_LINE: &str = "test-group='coreml'";

/// The lines of a nextest configuration that carry something: trimmed
/// (which also drops a `\r`), without empty and `#` comment lines, and with
/// every space and tab removed. Text only: a comment after a value stays
/// part of its line, and a value split over lines is not joined.
fn nextest_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.replace([' ', '\t'], ""))
        .collect()
}

/// The lines of the table whose header is at `at`, up to the next header
/// (a line starting `[`) or the end.
fn table_lines(lines: &[String], at: usize) -> Vec<String> {
    lines[at + 1..]
        .iter()
        .take_while(|line| !line.starts_with('['))
        .cloned()
        .collect()
}

/// What keeps the CoreML test binary's tests from running one at a time
/// under `text`, a whole `.config/nextest.toml`; empty when nothing does.
/// The rule is about the whole file, so that nothing can stand before or
/// beside the override: one `[test-groups]` table holding exactly
/// `coreml = { max-threads = 1 }`; one override table in any profile, and
/// it is `[[profile.default.overrides]]` holding exactly the filter of the
/// binary and its group (so no `platform`, retries or timeouts there, and
/// no second override); no inline `overrides = [...]`; and `test-group` on
/// no other line. One spelling is accepted (single quotes, as written).
/// Text matching after [`nextest_lines`]: TOML that means the same in
/// another layout is rejected, which errs on the safe side. A key written
/// with a Unicode escape (deliberate obfuscation) is not seen.
fn serial_group_faults(text: &str) -> Vec<String> {
    let lines = nextest_lines(text);
    let mut faults = Vec::new();
    let headers = |wanted: fn(&str) -> bool| -> Vec<usize> {
        (0..lines.len()).filter(|&at| wanted(&lines[at])).collect()
    };
    match headers(|line| line == "[test-groups]").as_slice() {
        [at] if table_lines(&lines, *at) == [COREML_GROUP_LINE] => {}
        [_] => faults.push(format!(
            "the [test-groups] table must hold exactly the line `{COREML_GROUP_LINE}`"
        )),
        _ => faults.push(format!(
            "expected exactly one `[test-groups]` table holding `{COREML_GROUP_LINE}`"
        )),
    }
    let overrides = headers(|line| line.starts_with('[') && line.contains("overrides"));
    match overrides.as_slice() {
        [at] if lines[*at] == "[[profile.default.overrides]]" => {
            let mut table = table_lines(&lines, *at);
            table.sort();
            if table != [COREML_FILTER_LINE, COREML_TEST_GROUP_LINE] {
                faults.push(format!(
                    "the override must hold exactly `{COREML_FILTER_LINE}` and \
                     `{COREML_TEST_GROUP_LINE}`, found {table:?}"
                ));
            }
        }
        _ => faults.push(format!(
            "expected exactly one override table, `[[profile.default.overrides]]`, \
             found {:?}",
            overrides.iter().map(|&at| &lines[at]).collect::<Vec<_>>()
        )),
    }
    for line in lines.iter().filter(|line| line.starts_with("overrides=")) {
        faults.push(format!("an inline override list: `{line}`"));
    }
    let mut groups: Vec<&str> = lines
        .iter()
        .filter(|line| line.contains("test-group"))
        .map(String::as_str)
        .collect();
    groups.sort_unstable();
    if groups != ["[test-groups]", COREML_TEST_GROUP_LINE] {
        faults.push(format!(
            "`test-group` must appear only on `[test-groups]` and \
             `{COREML_TEST_GROUP_LINE}`, found {groups:?}"
        ));
    }
    faults
}

#[test]
fn the_serial_group_check_rejects_a_loosened_configuration() {
    let correct = SERIAL_GROUP_CONFIGURATION;
    assert_eq!(serial_group_faults(correct), Vec::<String>::new());
    let crlf = correct.replace('\n', "\r\n");
    assert_eq!(serial_group_faults(&crlf), Vec::<String>::new());
    let edited = |from: &str, to: &str| {
        assert!(correct.contains(from), "{from}");
        correct.replace(from, to)
    };
    let loosened = [
        edited("max-threads = 1", "max-threads = 2"),
        edited("filter = 'binary_id(", "filter = 'not binary_id("),
        edited("coreml_session)'", "coreml_session) & test(x)'"),
        edited("[[profile.default.overrides]]", "[[profile.ci.overrides]]"),
        format!("{correct}\n[[profile.ci.overrides]]\nfilter = 'all()'\ntest-group = '@global'\n"),
        edited(
            "[[profile.default.overrides]]",
            "[[profile.default.overrides]]\nfilter = 'package(garim-vision)'\n\
             test-group = 'other'\n\n[[profile.default.overrides]]",
        ),
        edited(
            "test-group = 'coreml'",
            "test-group = 'coreml'\nplatform = 'cfg(target_os = \"linux\")'",
        ),
        edited("[test-groups]\n", "").replace("coreml = { max-threads = 1 }\n", ""),
        correct.replace('\'', "\""),
        format!("{correct}\n[profile.ci]\noverrides = [{{ filter = 'all()', retries = 2 }}]\n"),
        // Caught only by the `test-group` rule: a quoted key over lines.
        format!(
            "{correct}\n[profile.ci]\n\"overrides\" = [\n  \
             {{ filter = 'all()', test-group = '@global' }},\n]\n"
        ),
    ];
    for text in loosened {
        assert!(!serial_group_faults(&text).is_empty(), "accepted:\n{text}");
    }
}

/// The CoreML test binary's tests run one at a time: processes that predict
/// through CoreML share Metal's shader cache; one of these tests crashed in
/// that cache's code during a whole run, the likely cause being two such
/// processes on the cache at once. The file ends with
/// [`SERIAL_GROUP_CONFIGURATION`], so the self-test's fixture cannot drift
/// from it. Not covered: `cargo test`, which runs a binary's tests as
/// threads of one process (the likely cause is across processes).
#[test]
fn the_coreml_test_binary_runs_one_test_at_a_time() -> Result<(), Box<dyn std::error::Error>> {
    // `source` resolves from `crates/garim-core/src`.
    let configuration = source("../../../.config/nextest.toml")?.replace('\r', "");
    assert!(
        format!("{configuration}\n").ends_with(SERIAL_GROUP_CONFIGURATION),
        ".config/nextest.toml must end with SERIAL_GROUP_CONFIGURATION, comments included"
    );
    let faults = serial_group_faults(&configuration);
    assert!(
        faults.is_empty(),
        ".config/nextest.toml must end with the `coreml` test group and its one \
         override exactly as this test writes them. This check refuses on purpose \
         a second test group, any other override (for retries or timeouts too), a \
         `platform` key and double quotes; if one is wanted, change this test \
         knowingly. Faults: {faults:#?}"
    );
    Ok(())
}

/// Whether a Rust file's `text` reaches CoreML: outside `//` comment lines
/// it names `CoreMl` (bare, so a variant imported and used alone counts)
/// or calls `multiclass_preparation(` (a `use` list naming it without the
/// parenthesis does not count). Text matching: a test that drives the
/// product's segmenter source with a real multiclass file reaches CoreML
/// through product code and names neither (none does today; the example
/// `fake_video` pins the landscape model).
fn reaches_coreml(text: &str) -> bool {
    let code = without_comment_lines(text);
    code.contains(COREML_WORD) || code.contains(PREPARATION_CALL)
}

// The two needles of `reaches_coreml`, built so that this file, which the
// walk of `a_file_that_reaches_coreml_is_in_the_serial_group_or_listed`
// reads too, does not name them outside comments.
const COREML_WORD: &str = concat!("Core", "Ml");
const PREPARATION_CALL: &str = concat!("multiclass_preparation", "(");

/// `text`'s lines outside `//` comment lines, trimmed (which drops a `\r`).
fn trimmed_code_lines(text: &str) -> Vec<String> {
    without_comment_lines(text)
        .lines()
        .map(|line| line.trim().to_owned())
        .collect()
}

/// The indices of the `lines` that contain `needle`.
fn lines_with(lines: &[String], needle: &str) -> Vec<usize> {
    (0..lines.len())
        .filter(|&at| lines[at].contains(needle))
        .collect()
}

/// The lines among `lines` that call `name` as a free function: `name(`
/// with no identifier character before it, so `real_replay(` is not a call
/// of `replay`. A turbofish call (`name::<T>(`) is not seen.
fn calls_of(lines: &[String], name: &str) -> Vec<String> {
    let call = format!("{name}(");
    lines
        .iter()
        .filter(|line| {
            line.match_indices(&call).any(|(at, _)| {
                line[..at]
                    .chars()
                    .last()
                    .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
            })
        })
        .cloned()
        .collect()
}

/// The CoreML test binary itself: nothing to check here, since test A
/// (`the_coreml_test_binary_runs_one_test_at_a_time`) puts its tests in the
/// serial group.
fn in_the_serial_group(_text: &str) -> Vec<String> {
    Vec::new()
}

/// Why `pipeline_segmenter.rs` may reach CoreML outside the serial group,
/// asserted on its text: its one preparation is given a file that is not
/// the model (`b"not the bundled multiclass model"`, held by `damaged`),
/// and the product's build ends at the model's hash check (`segment.rs`,
/// `verified_model`) before any session is made. Text matching: it ties
/// the bytes to the source by names and nearness, not by meaning.
fn pipeline_segmenter_faults(text: &str) -> Vec<String> {
    let lines = trimmed_code_lines(text);
    let mut faults = Vec::new();
    if !lines_with(&lines, COREML_WORD).is_empty() {
        faults.push(format!("names `{COREML_WORD}`"));
    }
    let calls = lines_with(&lines, PREPARATION_CALL);
    let [call] = calls.as_slice() else {
        return vec![format!(
            "expected one `{PREPARATION_CALL}`, found {calls:?}"
        )];
    };
    match lines_with(&lines, "MulticlassSource {").as_slice() {
        [at] if lines
            .get(at + 1)
            .is_some_and(|next| next == "model: damaged.0.clone(),") => {}
        found => faults.push(format!(
            "expected one `MulticlassSource {{` followed by `model: damaged.0.clone(),`, \
             found at {found:?}"
        )),
    }
    let bytes = lines
        .iter()
        .position(|line| line == "b\"not the bundled multiclass model\",");
    match (lines_with(&lines, "let damaged = ").as_slice(), bytes) {
        ([held], Some(bytes)) if *held < bytes && bytes - *held <= 5 => {}
        found => faults.push(format!(
            "expected one `let damaged = ` within five lines above the bytes \
             `b\"not the bundled multiclass model\",`, found {found:?}"
        )),
    }
    if !lines[call + 1..]
        .iter()
        .any(|line| line == "Some(multiclass),")
    {
        faults.push("no `Some(multiclass),` after the preparation's call".to_owned());
    }
    faults
}

/// Why `replay_measure` may reach CoreML outside the serial group, asserted
/// on its text: its one preparation is built before `mod tests {`, and its
/// tests build a replay (with its preparation) but never run it: after that
/// line no call of `replay_with` (which runs a replay's preparation), of
/// `replay` or of `measure` (the way to it from `run`), and `.preparation`
/// read only as `.preparations` or `.preparation.is_some()`. Not asserted:
/// calls of `run(`, which its tests make with arguments the parser refuses
/// and for another function of that name. Not covered: the built tool run by
/// a person or a session while tests run shares Metal's cache with them.
fn replay_measure_faults(text: &str) -> Vec<String> {
    let lines = trimmed_code_lines(text);
    let mut faults = Vec::new();
    if !lines_with(&lines, COREML_WORD).is_empty() {
        faults.push(format!("names `{COREML_WORD}`"));
    }
    let calls = lines_with(&lines, PREPARATION_CALL);
    let tests = lines_with(&lines, "mod tests {");
    let ([call], [tests]) = (calls.as_slice(), tests.as_slice()) else {
        return vec![format!(
            "expected one `{PREPARATION_CALL}` and one `mod tests {{`, \
             found {calls:?} and {tests:?}"
        )];
    };
    if call > tests {
        faults.push(format!("`{PREPARATION_CALL}` stands inside `mod tests {{`"));
    }
    let in_tests = &lines[*tests..];
    for name in ["replay_with", "replay", "measure"] {
        for line in calls_of(in_tests, name) {
            faults.push(format!("a test calls `{name}`: `{line}`"));
        }
    }
    for line in in_tests {
        let runs = line.match_indices(".preparation").any(|(at, needle)| {
            let rest = &line[at + needle.len()..];
            !(rest.starts_with('s') || rest.starts_with(".is_some()"))
        });
        if runs {
            faults.push(format!("a test reads the preparation: `{line}`"));
        }
    }
    faults
}

/// The faults a file's text shows against the reason it may reach CoreML.
type ReasonFaults = fn(&str) -> Vec<String>;

/// The test and example files that may reach CoreML, each with the check of
/// the reason it may.
const COREML_REACHERS: [(&str, ReasonFaults); 3] = [
    (
        "crates/garim-vision/tests/coreml_session.rs",
        in_the_serial_group,
    ),
    (
        "crates/garim-app/tests/pipeline_segmenter.rs",
        pipeline_segmenter_faults,
    ),
    (
        "crates/garim-app/examples/replay_measure/main.rs",
        replay_measure_faults,
    ),
];

#[test]
fn the_coreml_reach_check_sees_calls_and_not_comments() {
    assert!(!reaches_coreml(
        "use garim_app::pipeline::{\n    multiclass_preparation,\n};\n"
    ));
    let (word, call) = (COREML_WORD, PREPARATION_CALL);
    assert!(reaches_coreml(&format!(
        "let prepare = {call}None, Some(source));\n"
    )));
    assert!(reaches_coreml(&format!(
        "let provider = Provider::{word} {{ cache }};\n"
    )));
    // A variant imported elsewhere and used alone.
    assert!(reaches_coreml(&format!(
        "let provider = {word} {{ cache }};\n"
    )));
    assert!(!reaches_coreml(&format!(
        "    // Provider::{word} through {call}...)\n"
    )));
}

/// Every test and example file (under `crates/*/tests/` and
/// `crates/*/examples/`, recursively) that reaches CoreML ([`reaches_coreml`])
/// is the binary of the serial group or listed in [`COREML_REACHERS`] with
/// its reason asserted. Not scanned: unit tests under `src/`, which use fake
/// builds. Not covered: `cargo test`, which runs a binary's tests as threads
/// of one process.
#[test]
fn a_file_that_reaches_coreml_is_in_the_serial_group_or_listed()
-> Result<(), Box<dyn std::error::Error>> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&crates)? {
        let crate_dir = entry?.path();
        for part in ["tests", "examples"] {
            let dir = crate_dir.join(part);
            if dir.is_dir() {
                rust_files(&dir, &[], &mut files)?;
            }
        }
    }
    let mut reaching = Vec::new();
    let mut faults = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file)?;
        if !reaches_coreml(&text) {
            continue;
        }
        let parts: Vec<String> = file
            .strip_prefix(&crates)?
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        let path = format!("crates/{}", parts.join("/"));
        match COREML_REACHERS.iter().find(|(listed, _)| *listed == path) {
            Some((_, reason_faults)) => {
                faults.extend(
                    reason_faults(&text)
                        .into_iter()
                        .map(|f| format!("{path}: {f}")),
                );
            }
            None => faults.push(format!(
                "{path}: a test or example that predicts through CoreML shares Metal's \
                 shader cache with every other such process: add its binary to the \
                 `coreml` test group in `.config/nextest.toml` and to this test, or \
                 list it here with the reason it builds no session"
            )),
        }
        reaching.push(path);
    }
    assert!(
        reaching.iter().any(|path| path == COREML_REACHERS[0].0),
        "the walk did not find the CoreML test binary: {reaching:?}"
    );
    assert!(faults.is_empty(), "{faults:#?}");
    Ok(())
}
