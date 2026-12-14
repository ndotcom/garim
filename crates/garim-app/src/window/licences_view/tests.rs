// SPDX-License-Identifier: GPL-3.0-or-later
//! The licence screen's table against the repository's records, read at
//! test time by lines, with CRLF normalised (a Windows checkout has it);
//! then the screen as drawn.

use super::*;
use crate::window::test_support::{Tree, bounds, frame_high, painted_texts, themed};
use egui::accesskit::Node;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The repository's root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The text of the repository file `path`, line endings normalised to LF.
fn read(path: &str) -> String {
    let text = std::fs::read_to_string(root().join(path))
        .unwrap_or_else(|error| panic!("{path}: {error}"));
    text.replace("\r\n", "\n")
}

/// The entry keyed `key`; panics when there is none.
fn entry(key: &str) -> &'static Entry {
    ENTRIES
        .iter()
        .find(|entry| entry.key == key)
        .unwrap_or_else(|| panic!("no entry {key}"))
}

/// The keys of every entry.
fn keys() -> BTreeSet<&'static str> {
    ENTRIES.iter().map(|entry| entry.key).collect()
}

/// The models the macOS bundle script packages: the names on its line
/// `bundled_models=(…)`. Panics when the line or its closing bracket is
/// missing, so a renamed line cannot leave the set empty.
fn bundled_models() -> BTreeSet<String> {
    let script = read("platform/macos/scripts/bundle-host.sh");
    let line = script
        .lines()
        .find_map(|line| line.strip_prefix("bundled_models=("))
        .expect("no line starts with bundled_models=(");
    let (names, _) = line.split_once(')').expect("bundled_models has no `)`");
    let names: BTreeSet<String> = names.split_whitespace().map(str::to_owned).collect();
    assert!(!names.is_empty(), "bundled_models is empty");
    names
}

/// Each `[[model]]` of `models/MANIFEST.toml` as its `name` and `license`.
fn manifest_models() -> Vec<(String, String)> {
    let manifest = read("models/MANIFEST.toml");
    let mut models: Vec<(String, String)> = Vec::new();
    for line in manifest.lines() {
        if line.trim() == "[[model]]" {
            models.push((String::new(), String::new()));
            continue;
        }
        let Some((field, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').to_owned();
        let Some(last) = models.last_mut() else {
            continue;
        };
        match field.trim() {
            "name" => last.0 = value,
            "license" => last.1 = value,
            _ => {}
        }
    }
    assert!(!models.is_empty(), "the manifest names no model");
    models
}

/// How an attribution is quoted from its record.
#[derive(Clone, Copy)]
enum Quote {
    /// Each attribution line is one whole line of the file, trimmed.
    Lines,
    /// The file's first two lines joined by one space.
    FirstTwoLines,
    /// A substring of the one `THIRD_PARTY.md` row keyed by this.
    InRow(&'static str),
    /// A substring of the file.
    Within,
}

/// Every entry that shows an attribution, the file it is quoted from and
/// how.
const QUOTED: [(&str, &str, Quote); 8] = [
    ("yunet", "models/yunet/LICENSE", Quote::Lines),
    (
        "pretendard",
        "assets/fonts/pretendard/OFL.txt",
        Quote::FirstTwoLines,
    ),
    ("noto-emoji", "assets/covers/emoji/LICENSE", Quote::Lines),
    ("lucide", "assets/icons/LICENSE", Quote::Lines),
    (
        "mediapipe",
        "assets/covers/health-mask/LICENSE",
        Quote::Lines,
    ),
    ("seed", "THIRD_PARTY.md", Quote::InRow("design/tokens.json")),
    (
        "fluent-pseudo",
        "THIRD_PARTY.md",
        Quote::InRow("crates/garim-app/src/i18n.rs"),
    ),
    (
        "photographs",
        "assets/backgrounds/photos/SOURCES.md",
        Quote::Within,
    ),
];

/// The `THIRD_PARTY.md` rows each entry covers, by the rows' keys
/// ([`third_party_rows`]).
const COVERS: [(&str, &[&str]); 14] = [
    (
        "face_landmarks_detector",
        &["models/face_landmarks_detector/face_landmarks_detector.onnx"],
    ),
    (
        "selfie_segmenter_landscape",
        &["models/selfie_segmenter_landscape/selfie_segmenter_landscape.onnx"],
    ),
    (
        "selfie_multiclass",
        &["models/selfie_multiclass/selfie_multiclass_256x256.onnx"],
    ),
    ("onnxruntime", &["The ONNX Runtime library"]),
    ("pretendard", &["assets/fonts/pretendard/*.otf"]),
    ("noto-emoji", &["assets/covers/emoji/*.svg"]),
    ("lucide", &["assets/icons/*.svg"]),
    (
        "mediapipe",
        &[
            "crates/garim-core/src/one_euro.rs",
            "crates/garim-vision/src/pose.rs",
            "crates/garim-vision/src/pose/canonical.rs",
            "crates/garim-render/src/dental_mask/mesh.rs",
            "crates/garim-render/src/three_panel_mask/mesh.rs",
            "crates/garim-vision/src/landmarks.rs",
            "crates/garim-vision/src/landmarks/follow.rs",
        ],
    ),
    ("seed", &["design/tokens.json"]),
    ("fluent-pseudo", &["crates/garim-app/src/i18n.rs"]),
    ("photographs", &["assets/backgrounds/photos/*.jpg"]),
    ("libdshowcapture", &["platform/windows/src/media_types.cpp"]),
    ("splitmix", &["platform/windows/src/reader_record.cpp"]),
    ("inno-setup", &["Inno Setup"]),
];

/// The `THIRD_PARTY.md` rows that ship as no entry of the screen, each with
/// why.
const NOT_SHIPPED: [(&str, &str); 5] = [
    (
        "about.hbs",
        "the cargo-about template: its output is the licences page the Rust libraries' entry names",
    ),
    ("fuzz/.gitignore", "the cargo-fuzz templates: fuzzing only"),
    (
        "assets/covers/health-mask/geometry_pipeline_metadata_landmarks.pbtxt",
        "the mask generator's input, not built into the program",
    ),
    (
        "crates/garim-vision/tests/fixtures/pose/face_pose_mediapipe.txt",
        "test data",
    ),
    (
        "crates/garim-vision/tests/fixtures/landmarks/*.txt",
        "test data",
    ),
];

/// The prefixes that key the rows of the table "Bundled at packaging time",
/// so that a version in the cell does not break the tie.
const PACKAGED_PREFIXES: [&str; 2] = ["The ONNX Runtime library", "Inno Setup"];

/// `THIRD_PARTY.md`'s table rows, each with its key and its whole line: in
/// the first table the first backticked path of the first cell; in the
/// table "Bundled at packaging time" the one of [`PACKAGED_PREFIXES`] its
/// first cell starts with. Header and separator rows are skipped.
fn third_party_rows() -> Vec<(String, String)> {
    let text = read("THIRD_PARTY.md");
    let mut packaged = false;
    let mut rows = Vec::new();
    for line in text.lines() {
        if line.starts_with("## Bundled at packaging time") {
            packaged = true;
        }
        let Some(rest) = line.strip_prefix("| ") else {
            continue;
        };
        let first = rest.split(" |").next().unwrap_or_default();
        if first.starts_with("---") || first == "Path in Garim" || first == "What" {
            continue;
        }
        let key = if packaged {
            let prefix = PACKAGED_PREFIXES
                .iter()
                .find(|prefix| first.starts_with(**prefix));
            (*prefix.unwrap_or_else(|| panic!("an unkeyed row: {first}"))).to_owned()
        } else {
            let mut ticks = first.split('`');
            ticks.next();
            ticks
                .next()
                .unwrap_or_else(|| panic!("no path in {first}"))
                .to_owned()
        };
        rows.push((key, line.to_owned()));
    }
    assert!(
        rows.len() > 20,
        "{} rows: the parse lost the table",
        rows.len()
    );
    rows
}

/// Whether `name` is a licence file's name by the packaging script's
/// patterns: `LICEN[CS]E*`, `COPYING*`, `OFL*` or `NOTICE*`, ignoring case.
fn licence_named(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    ["LICENCE", "LICENSE", "COPYING", "OFL", "NOTICE"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Every file under `dir` whose name is a licence file's, as paths
/// relative to the repository's root with `/` between parts.
fn licence_files(dir: &Path, into: &mut Vec<String>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|error| panic!("{dir:?}: {error}"));
    for item in entries {
        let path = item.expect("a directory entry").path();
        if path.is_dir() {
            licence_files(&path, into);
            continue;
        }
        let name = path.file_name().and_then(|name| name.to_str());
        if name.is_some_and(licence_named) {
            let relative = path.strip_prefix(root()).expect("under the root");
            let parts: Vec<String> = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            into.push(parts.join("/"));
        }
    }
}

/// The directory part of a repository path.
fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Models: the entries keyed by the manifest's names are exactly the
/// manifest's models, which are exactly the bundle script's. Assets: every
/// licence file under `assets/` belongs to an entry whose attribution is
/// quoted from a file in the same directory. `THIRD_PARTY.md`: each row is
/// covered by an entry or named as not shipped, and every entry that is
/// neither a model nor tied to an asset licence file covers at least one
/// row (the Rust libraries are listed by the generated page instead).
#[test]
fn the_licence_screen_lists_every_shipped_work_and_nothing_else() {
    let manifest: BTreeSet<String> = manifest_models().into_iter().map(|(n, _)| n).collect();
    assert_eq!(
        bundled_models(),
        manifest,
        "the bundle script and the manifest"
    );
    let keys = keys();
    let models: BTreeSet<String> = keys
        .iter()
        .filter(|key| manifest.contains(**key))
        .map(|key| (*key).to_owned())
        .collect();
    assert_eq!(models, manifest, "the model entries");
    let mut files = Vec::new();
    licence_files(&root().join("assets"), &mut files);
    assert!(!files.is_empty(), "no licence file under assets/");
    let mut tied = BTreeSet::new();
    for file in &files {
        let owner = QUOTED
            .iter()
            .find(|(_, quoted, _)| directory(quoted) == directory(file))
            .unwrap_or_else(|| panic!("{file} belongs to no entry"));
        tied.insert(owner.0);
    }
    for (key, path, _) in QUOTED {
        assert!(keys.contains(key), "{key} quotes {path} but is not listed");
        assert!(root().join(path).is_file(), "{key}: {path} is missing");
    }
    let rows = third_party_rows();
    let covered: BTreeSet<&str> = COVERS
        .iter()
        .flat_map(|(_, rows)| rows.iter().copied())
        .collect();
    let excluded: BTreeSet<&str> = NOT_SHIPPED.iter().map(|(row, _)| *row).collect();
    for (row, _) in &rows {
        let known = covered.contains(row.as_str()) || excluded.contains(row.as_str());
        assert!(
            known,
            "THIRD_PARTY.md's row {row} is neither listed nor excluded"
        );
    }
    let row_keys: BTreeSet<&str> = rows.iter().map(|(row, _)| row.as_str()).collect();
    for row in covered.iter().chain(&excluded) {
        assert!(row_keys.contains(row), "no THIRD_PARTY.md row {row}");
    }
    for (key, _) in COVERS {
        assert!(keys.contains(key), "{key} covers rows but is not listed");
    }
    for key in &keys {
        let model = manifest.contains(*key);
        let exempt = model || tied.contains(key) || *key == "rust-libraries";
        let rowed = COVERS.iter().any(|(owner, _)| owner == key);
        assert!(exempt || rowed, "{key} matches no record");
    }
}

/// The camera filter's two adapted works and the setup program ship on
/// Windows only, ONNX Runtime on macOS and Windows; every other entry on
/// every system.
#[test]
fn the_windows_only_entries_and_onnx_runtime_follow_the_system() {
    let listed =
        |system: System| -> BTreeSet<&str> { entries(system).map(|entry| entry.key).collect() };
    let windows_only = ["libdshowcapture", "splitmix", "inno-setup"];
    let (windows, macos, linux) = (
        listed(System::Windows),
        listed(System::Macos),
        listed(System::Linux),
    );
    assert_eq!(windows, keys(), "Windows ships every entry");
    for key in windows_only {
        assert!(!macos.contains(key), "macOS {key}");
        assert!(!linux.contains(key), "Linux {key}");
    }
    assert!(macos.contains("onnxruntime"));
    assert!(!linux.contains("onnxruntime"));
    assert_eq!(macos.len(), keys().len() - 3);
    assert_eq!(linux.len(), keys().len() - 4);
}

/// Every attribution is quoted from its record: whole trimmed lines of its
/// licence file, Pretendard's two first lines joined, or a substring of
/// its `THIRD_PARTY.md` row or of the photographs' sources.
#[test]
fn each_attribution_is_quoted_from_its_licence_file() {
    for entry in ENTRIES {
        let quoted = QUOTED.iter().find(|(key, _, _)| *key == entry.key);
        assert_eq!(
            quoted.is_some(),
            !entry.attribution.is_empty(),
            "{}: an attribution without its record, or a record unused",
            entry.key
        );
        let Some((key, path, how)) = quoted else {
            continue;
        };
        let text = read(path);
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        for shown in entry.attribution {
            let found = match how {
                Quote::Lines => lines.contains(shown),
                Quote::FirstTwoLines => format!("{} {}", lines[0], lines[1]) == *shown,
                Quote::InRow(row) => third_party_rows()
                    .iter()
                    .any(|(at, line)| at == row && line.contains(shown)),
                Quote::Within => text.contains(shown),
            };
            assert!(found, "{key}: {shown:?} is not in {path}");
        }
    }
}

/// A model's licence, as shown, is the manifest's `license` for it.
#[test]
fn each_model_entrys_licence_is_the_manifests() {
    for (name, licence) in manifest_models() {
        let Licence::Named(shown) = entry(&name).licence else {
            panic!("{name}: no licence name");
        };
        assert_eq!(shown, licence, "{name}");
    }
}

/// The address shown is the one the licence's own sample notice gives,
/// found in `LICENSE` by its content.
#[test]
fn the_shown_address_is_the_licences_own() {
    let licence = read("LICENSE");
    let line = licence
        .lines()
        .find(|line| line.contains("If not, see <"))
        .expect("no sample notice's address in LICENSE");
    let (_, rest) = line.split_once('<').expect("an opening bracket");
    let (address, _) = rest.split_once('>').expect("a closing bracket");
    assert_eq!(GPL_ADDRESS, address);
}

// The screen as drawn.

/// The screen drawn once for `system` in `locale`, in a window tall
/// enough to paint all of it.
fn drawn(system: System, locale: Locale) -> (Tree, Strings) {
    let strings = Strings::for_system(locale, system);
    let tree = frame_high(&themed(), (4000.0, true), Vec::new(), |ui| {
        licences(ui, &strings, system, None);
    });
    (tree, strings)
}

/// The node that carries `text` as its name or value; panics when none.
fn node_showing<'t>(tree: &'t Tree, text: &str) -> &'t Node {
    tree.nodes
        .iter()
        .find(|node| node.label() == Some(text) || node.value() == Some(text))
        .unwrap_or_else(|| panic!("no node shows {text}"))
}

/// The licence line an entry shows, in `strings`' language.
fn licence_text(entry: &Entry, strings: &Strings) -> String {
    match entry.licence {
        Licence::Named(name) => name.to_owned(),
        Licence::Message(id) => strings.label(id),
    }
}

/// Each entry that ships on the system shows its name, what it is for, its
/// licence and its attribution lines, each painted once, top to bottom in
/// the table's order, in both languages and on every system.
#[test]
fn each_entry_shows_its_name_purpose_licence_and_attribution() {
    for system in [System::Macos, System::Windows, System::Linux] {
        for locale in [Locale::En, Locale::Ko] {
            let (tree, strings) = drawn(system, locale);
            let case = format!("{system:?} {locale:?}");
            let mut above = f32::NEG_INFINITY;
            for entry in entries(system) {
                let (name, purpose) = (strings.label(entry.name), strings.label(entry.purpose));
                assert_ne!(name, entry.name, "{case}: {} has no name", entry.key);
                assert_ne!(
                    purpose, entry.purpose,
                    "{case}: {} has no purpose",
                    entry.key
                );
                let licence = licence_text(entry, &strings);
                let texts = [name, purpose, licence];
                let texts = texts
                    .iter()
                    .map(String::as_str)
                    .chain(entry.attribution.iter().copied());
                for text in texts {
                    let painted = painted_texts(&tree, text).len();
                    // Two segmenters share their purpose; two Windows parts too.
                    assert!(painted >= 1, "{case}: {text} painted {painted} times");
                }
                let top = bounds(node_showing(&tree, &strings.label(entry.name))).top();
                assert!(top > above, "{case}: {} out of order", entry.key);
                above = top;
            }
        }
    }
}

/// The notice's two sentences, the second with the licence's address, then
/// the copyright line, all above the list's heading.
#[test]
fn the_notice_shows_its_two_strings_and_the_copyright_line() {
    for locale in [Locale::En, Locale::Ko] {
        let (tree, strings) = drawn(System::Macos, locale);
        let texts = [
            strings.label("licences-notice-terms"),
            strings.licences_notice_texts(GPL_ADDRESS),
            strings.label(info_view::COPYRIGHT_ID),
            strings.label("licences-heading"),
        ];
        assert!(texts[1].contains(GPL_ADDRESS), "{locale:?}");
        let tops: Vec<f32> = texts
            .iter()
            .map(|text| {
                assert_eq!(painted_texts(&tree, text).len(), 1, "{locale:?}: {text}");
                bounds(node_showing(&tree, text)).top()
            })
            .collect();
        assert!(
            tops.windows(2).all(|pair| pair[0] < pair[1]),
            "{locale:?}: {tops:?}"
        );
    }
}

/// Where the window is not in English, the licence names and the
/// attribution lines, which are English quotations, carry `en`; a
/// purpose, in the window's language, carries none. In English nothing is
/// tagged.
#[test]
fn the_english_and_korean_text_nodes_carry_their_language() {
    for locale in [Locale::Ko, Locale::Pseudo, Locale::En] {
        let (tree, strings) = drawn(System::Windows, locale);
        let tag = (locale != Locale::En).then_some("en");
        for entry in entries(System::Windows) {
            let quoted = entry.attribution.iter().copied();
            if let Licence::Named(name) = entry.licence {
                let node = node_showing(&tree, name);
                assert_eq!(node.language(), tag, "{locale:?} {name}");
            } else {
                let line = licence_text(entry, &strings);
                assert_eq!(node_showing(&tree, &line).language(), None, "{locale:?}");
            }
            for line in quoted {
                assert_eq!(
                    node_showing(&tree, line).language(),
                    tag,
                    "{locale:?} {line}"
                );
            }
            let purpose = strings.label(entry.purpose);
            assert_eq!(node_showing(&tree, &purpose).language(), None, "{locale:?}");
        }
    }
}
