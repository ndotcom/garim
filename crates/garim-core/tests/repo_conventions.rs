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

/// Test-only features, by the crate that defines them. CI's tree check in
/// `.github/workflows/ci.yml` loops over the same list.
const TEST_ONLY_FEATURES: [(&str, &str); 5] = [
    ("garim-core", "test-support"),
    ("garim-vcam", "fake"),
    ("garim-capture", "fake"),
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
// ponytail: by file name, not by the `#[cfg(test)] mod x;` that declares
// it. A test-only module named otherwise is checked as product code (it can
// only add findings). A product file named `tests*` or `test_*` WOULD be
// skipped: today the only such file outside `#[cfg(test)]` is
// `garim-core/src/test_support.rs`, built only with the `test-support`
// feature, which no normal dependency enables (checked above).
fn is_test_module_file(path: &str) -> bool {
    path.split('/')
        .map(|part| part.strip_suffix(".rs").unwrap_or(part))
        .any(|part| part == "tests" || part.starts_with("test_"))
}

/// `text`'s lines that are product code: comment lines dropped, and every
/// item under a `#[cfg(test)]` attribute (a module, a function, a `mod x;`
/// line) skipped by brace matching. Line endings are normalised, so a
/// checkout with CRLF reads as one with LF.
fn product_lines(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n");
    let mut kept = Vec::new();
    let (mut skipping, mut depth, mut opened) = (false, 0_i64, false);
    for line in text.lines() {
        let code = line.trim();
        if code.starts_with("//") {
            continue;
        }
        if !skipping {
            if code == "#[cfg(test)]" {
                (skipping, depth, opened) = (true, 0, false);
            } else {
                kept.push(code.to_owned());
            }
            continue;
        }
        if code.starts_with("#[") && !opened {
            continue;
        }
        let opens = i64::try_from(code.matches('{').count()).unwrap_or(i64::MAX);
        let closes = i64::try_from(code.matches('}').count()).unwrap_or(i64::MAX);
        depth += opens - closes;
        opened |= opens > 0;
        if (opened && depth <= 0) || (!opened && code.ends_with(';')) {
            skipping = false;
        }
    }
    kept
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

/// The one line that generates the licence page in `release.yml`.
const LICENCE_PAGE_RUN: &str =
    "run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html";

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
/// when nothing is. The generate line must be exactly [`LICENCE_PAGE_RUN`]
/// (which rules out `|| true`, `; true` and a missing `--fail`), and its step
/// must carry no `if:` or `continue-on-error:`. The step must open with a
/// key other than `run` (the real one opens with `- name:`), so
/// `- run: cargo about generate …` is rejected. Not checked: a job-level
/// `if:` or `continue-on-error:` on the job that holds the step.
fn licence_page_step_problems(workflow: &str) -> Vec<String> {
    let text = workflow.replace("\r\n", "\n");
    let lines: Vec<&str> = text.lines().collect();
    let generate: Vec<usize> = (0..lines.len())
        .filter(|&i| yaml_code(lines[i]).is_some_and(|c| c.contains("cargo about generate")))
        .collect();
    let [at] = generate[..] else {
        return vec![format!(
            "expected exactly one `cargo about generate` line, found {}",
            generate.len()
        )];
    };
    let mut problems = Vec::new();
    let code = yaml_code(lines[at]).unwrap_or_default().trim();
    if code != LICENCE_PAGE_RUN {
        problems.push(format!(
            "the generate line is `{code}`, not `{LICENCE_PAGE_RUN}`"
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

    let good = "      - name: page\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n";
    let earlier_if = format!(
        "      - name: win\n        if: runner.os == 'Windows'\n        run: ./x\n{good}      - name: next\n        if: false\n"
    );
    let next_job = format!(
        "jobs:\n  build:\n    steps:\n{good}  other:\n    if: false\n    steps:\n      - run: true\n"
    );
    let passing = [good.to_owned(), earlier_if, next_job];
    let failing = [
        "      - name: page\n        run: cargo about generate about.hbs -o THIRD_PARTY_LICENSES.html\n".to_owned(),
        "      - name: page\n        run: cargo about generate about.hbs -o THIRD_PARTY_LICENSES.html # --fail\n".to_owned(),
        format!("{good}{good}"),
        "      - name: page\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html || true\n".to_owned(),
        "      - name: page\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html; true\n".to_owned(),
        "      - if: false\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n".to_owned(),
        format!("{good}        if: false\n"),
        format!("{good}        continue-on-error: true\n"),
        "      - name: page\n        if: false\n        env:\n          X: >-\n            - a\n        run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n".to_owned(),
        "      - run: cargo about generate --fail about.hbs -o THIRD_PARTY_LICENSES.html\n".to_owned(),
    ];
    for (lf, expect_ok) in passing
        .iter()
        .map(|f| (f, true))
        .chain(failing.iter().map(|f| (f, false)))
    {
        for fixture in [lf.clone(), lf.replace('\n', "\r\n")] {
            let problems = licence_page_step_problems(&fixture);
            assert_eq!(problems.is_empty(), expect_ok, "{fixture:?}: {problems:?}");
        }
    }
    Ok(())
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
const UPDATER_CRATES: [&str; 3] = ["ureq", "rustls", "minisign-verify"];

/// The crates of [`UPDATER_CRATES`] (and `toml`) that a manifest's text
/// names as a dependency, comments aside: a key that starts with the name
/// followed by ` `, `=` or `.`; a table header ending in `.<name>]`
/// (`[dependencies.ureq]`); or a renamed dependency's `package = "<name>"`.
/// CRLF reads as LF.
fn named_crates(manifest: &str) -> Vec<&'static str> {
    let text = manifest.replace("\r\n", "\n");
    let names = UPDATER_CRATES.iter().chain(&["toml"]);
    names
        .filter(|name| {
            text.lines().any(|line| {
                let code = line.split('#').next().unwrap_or_default().trim();
                let key = code
                    .strip_prefix(**name)
                    .is_some_and(|rest| rest.starts_with([' ', '=', '.']));
                let table = code.starts_with('[') && code.ends_with(&format!(".{name}]"));
                let renamed = code
                    .replace(' ', "")
                    .contains(&format!("package=\"{name}\""));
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
/// Text inside double quotes is not read (a log target's name).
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
            // A string's contents (a log target's name) do not name the crate.
            let code: String = line.split('"').step_by(2).collect();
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

/// Whether a file at `path` (relative to `crates/`) names a call that
/// starts an update check outside the updater.
fn starts_a_check_outside_the_updater(path: &str, text: &str) -> bool {
    !path.starts_with("garim-app/src/updater/")
        && product_lines(text).iter().any(|line| {
            line.contains("UpdateHandle::check(")
                || (line.contains(".check(")
                    && (line.contains("Trigger") || line.contains("updater")))
        })
}

/// Nothing outside `updater` starts a check yet: the one caller, the
/// About page's button, comes with the UI lane's change (ADR-0026).
/// A net for slips, by text: a `.check(` on a line that names `Trigger` or
/// `updater`. A bare `handle.check(t)` with the trigger made on another
/// line is not caught; the real gate is that `Trigger` has one variant,
/// `Press`, and `may_check` is the one function every check passes.
#[test]
fn nothing_outside_the_updater_starts_a_check() -> Result<(), Box<dyn std::error::Error>> {
    for text in [
        "handle.check(Trigger::Press);\n",
        "UpdateHandle::check(&h, t);\r\n",
        "self.updates.check(updater::Trigger::Press);\n",
        "updater_handle.check(t);\n",
        "let t = Trigger::Press; handle.check(t);\r\n",
    ] {
        assert!(starts_a_check_outside_the_updater(
            "garim-app/src/window/about.rs",
            text
        ));
        assert!(!starts_a_check_outside_the_updater(
            "garim-app/src/updater/mod.rs",
            text
        ));
    }
    let found: Vec<String> = crate_sources("garim-app")?
        .into_iter()
        .filter(|(path, text)| starts_a_check_outside_the_updater(path, text))
        .map(|(path, _)| path)
        .collect();
    assert!(
        found.is_empty(),
        "a check started outside the updater: {found:?}"
    );
    Ok(())
}

/// Where `parse_verified(` is named in product code, as `path: line`.
fn parse_verified_namings(sources: &[(String, String)]) -> Vec<String> {
    sources
        .iter()
        .filter(|(path, _)| !path.starts_with("garim-app/src/updater/tests/"))
        .flat_map(|(path, text)| {
            product_lines(text)
                .into_iter()
                .filter(|line| {
                    line.contains("parse_verified(") || line.contains("parse_verified as")
                })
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
    assert_eq!(
        parse_verified_namings(&crate_sources("garim-app")?),
        expected
    );
    Ok(())
}
