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
    /// A whole trimmed line of the file is the shown text, one space and
    /// an e-mail address in angle brackets (`<…>` holding an `@` and no
    /// space), and nothing else.
    LineWithoutAddress,
}

/// Whether `line` is `shown`, one space and `<…>` holding an `@` and no
/// space, and nothing else.
fn is_without_address(line: &str, shown: &str) -> bool {
    let Some(rest) = line.strip_prefix(shown) else {
        return false;
    };
    let Some(address) = rest
        .strip_prefix(" <")
        .and_then(|rest| rest.strip_suffix('>'))
    else {
        return false;
    };
    address.contains('@') && !address.contains([' ', '<', '>'])
}

/// Every entry that shows an attribution, the file it is quoted from and
/// how.
const QUOTED: [(&str, &str, Quote); 7] = [
    ("yunet", "models/yunet/LICENSE", Quote::LineWithoutAddress),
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
    (
        "lucide",
        &["assets/icons/*.svg", "assets/not-running/video-off.svg"],
    ),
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
            "crates/garim-vision/src/light/samples.rs",
        ],
    ),
    ("seed", &["design/tokens.json"]),
    ("fluent-pseudo", &["crates/garim-app/src/i18n.rs"]),
    ("backgrounds", &["assets/backgrounds/*.jpg"]),
    ("libdshowcapture", &["platform/windows/src/media_types.cpp"]),
    ("splitmix", &["platform/windows/src/reader_record.cpp"]),
    ("inno-setup", &["Inno Setup"]),
];

/// The `THIRD_PARTY.md` rows that ship as no entry of the screen, each with
/// why.
const NOT_SHIPPED: [(&str, &str); 6] = [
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
    (
        "crates/garim-app/tests/fixtures/jis_x_0208/*.txt",
        "test data: read only by a unit test, in no shipped binary or package",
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
    assert_systems_follow_the_records(&rows);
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
/// licence file (but YuNet's, below), Pretendard JP's two first lines joined,
/// or a substring of its `THIRD_PARTY.md` row.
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
                Quote::LineWithoutAddress => {
                    lines.iter().any(|line| is_without_address(line, shown))
                }
            };
            assert!(found, "{key}: {shown:?} is not in {path}");
        }
    }
}

/// YuNet's line is its licence file's third line without the author's
/// e-mail address, and it is the one entry quoted that way.
#[test]
fn yunets_line_is_the_files_without_its_address() {
    assert_eq!(entry("yunet").attribution, ["Copyright (c) 2020 Shiqi Yu"]);
    let file = read("models/yunet/LICENSE");
    let third = file.lines().nth(2).expect("a third line").trim();
    assert!(
        is_without_address(third, "Copyright (c) 2020 Shiqi Yu"),
        "{third}"
    );
    assert!(
        !is_without_address(third, "Copyright (c) 2020 Shiqi"),
        "{third}"
    );
    let shortened: Vec<&str> = QUOTED
        .iter()
        .filter(|(_, _, how)| matches!(how, Quote::LineWithoutAddress))
        .map(|(key, _, _)| *key)
        .collect();
    assert_eq!(shortened, ["yunet"]);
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

/// The two licence names with spaces that are shown as they are: names
/// the licences give themselves.
const NAMES_WITH_SPACES: [&str; 2] = ["SIL Open Font License 1.1", "Inno Setup License"];

/// A licence shown as it is, in English on every screen, is a licence's
/// identifier or one of [`NAMES_WITH_SPACES`], never English prose: prose
/// goes through the translations.
#[test]
fn every_named_licence_is_an_identifier_not_prose() {
    for entry in ENTRIES {
        let Licence::Named(name) = entry.licence else {
            continue;
        };
        if NAMES_WITH_SPACES.contains(&name) {
            continue;
        }
        assert!(!name.contains(' '), "{}: {name:?} is prose", entry.key);
        let words = name.split(|c: char| !c.is_ascii_alphabetic());
        for word in words {
            // Not `or`: SPDX's `-or-later` is part of an identifier.
            let word = word.to_ascii_lowercase();
            let prose = ["with", "for", "the", "public"].contains(&word.as_str());
            assert!(!prose, "{}: {name:?} holds {word:?}", entry.key);
        }
    }
}

/// A licence line in words keeps the identifiers of the licences it
/// names, as they are, in both languages.
#[test]
fn the_translated_licence_lines_name_their_identifiers() {
    let named: [(&str, &[&str]); 4] = [
        ("onnxruntime", &["MIT"]),
        ("lucide", &["ISC", "MIT"]),
        ("fluent-pseudo", &["Apache-2.0", "MIT"]),
        ("backgrounds", &["GPL-3.0-or-later"]),
    ];
    for locale in Locale::SHIPPED {
        let strings = Strings::new(locale);
        for (key, identifiers) in named {
            let line = licence_text(entry(key), &strings);
            for identifier in identifiers {
                assert!(line.contains(identifier), "{locale:?} {key}: {line}");
            }
        }
    }
}

/// The default backgrounds' licence line says they are generated and
/// names the tool and the licence, in both languages (ADR-0031): a
/// "generated" alone could be read as Garim drawing them.
#[test]
fn the_default_backgrounds_are_said_to_be_generated_with_a_tool() {
    assert!(keys().contains("backgrounds"), "{:?}", keys());
    let expected = [
        (Locale::En, "Generated with OpenAI image generation"),
        (Locale::Ko, "OpenAI 이미지 생성"),
    ];
    for (locale, tool) in expected {
        let strings = Strings::new(locale);
        let id = "licences-backgrounds-licence";
        assert_ne!(strings.label(id), id, "{locale:?}: no message");
        let line = licence_text(entry("backgrounds"), &strings);
        assert!(line.contains(tool), "{locale:?}: {line}");
        assert!(line.contains("GPL-3.0-or-later"), "{locale:?}: {line}");
        for gone in ["CC0", "Wikimedia"] {
            assert!(!line.contains(gone), "{locale:?}: {line}");
        }
    }
}

/// Where the records say an entry ships: an entry for macOS and Windows
/// only covers rows of the table "Bundled at packaging time", which says
/// the Linux packages carry none of it; a Windows-only entry covers only
/// rows keyed under `platform/windows/` or the Inno Setup row; and every
/// row keyed under `platform/windows/` belongs to a Windows-only entry.
fn assert_systems_follow_the_records(rows: &[(String, String)]) {
    let third_party = read("THIRD_PARTY.md");
    let (_, packaged) = third_party
        .split_once("## Bundled at packaging time")
        .expect("no table of what is bundled at packaging time");
    let covers = |key: &str| -> &[&str] {
        COVERS
            .iter()
            .find(|(owner, _)| *owner == key)
            .map_or(&[], |(_, rows)| rows)
    };
    for entry in ENTRIES {
        match entry.ships {
            Ships::Everywhere => {}
            Ships::MacosAndWindows => {
                let linux = "The Linux packages carry none of it yet";
                assert!(packaged.contains(linux), "{}: no Linux sentence", entry.key);
                for row in covers(entry.key) {
                    assert!(PACKAGED_PREFIXES.contains(row), "{}: {row}", entry.key);
                }
            }
            Ships::Windows => {
                let rows = covers(entry.key);
                assert!(!rows.is_empty(), "{}: covers no row", entry.key);
                for row in rows {
                    let windows = row.starts_with("platform/windows/") || *row == "Inno Setup";
                    assert!(windows, "{}: {row}", entry.key);
                }
            }
        }
    }
    for (row, _) in rows
        .iter()
        .filter(|(row, _)| row.starts_with("platform/windows/"))
    {
        let owner = COVERS
            .iter()
            .find(|(_, covered)| covered.contains(&row.as_str()))
            .unwrap_or_else(|| panic!("{row} belongs to no entry"));
        assert_eq!(entry(owner.0).ships, Ships::Windows, "{row}");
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
        let _ = licences(ui, &strings, system, None);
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

/// Each entry that ships on the system shows its name, painted exactly
/// once, top to bottom in the table's order; under it its licence and its
/// attribution lines, each painted at least once (a licence's name repeats
/// across entries); in both languages and on every system.
#[test]
fn each_entry_shows_its_name_licence_and_attribution() {
    for system in [System::Macos, System::Windows, System::Linux] {
        for locale in Locale::SHIPPED {
            let (tree, strings) = drawn(system, locale);
            let case = format!("{system:?} {locale:?}");
            let mut above = f32::NEG_INFINITY;
            for entry in entries(system) {
                let name = strings.label(entry.name);
                assert_ne!(name, entry.name, "{case}: {} has no name", entry.key);
                let once = painted_texts(&tree, &name).len();
                assert_eq!(once, 1, "{case}: {name} painted {once} times");
                let licence = licence_text(entry, &strings);
                let texts = [licence];
                let texts = texts
                    .iter()
                    .map(String::as_str)
                    .chain(entry.attribution.iter().copied());
                for text in texts {
                    let painted = painted_texts(&tree, text).len();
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
    for locale in Locale::SHIPPED {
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

/// Where the window is not in English, the licence identifiers and the
/// attribution lines written in ASCII, which are English quotations, carry
/// `en`; an attribution with other script in it (SEED's Korean company
/// name) and a licence line in words carry none. In English nothing is
/// tagged.
#[test]
fn the_english_and_korean_text_nodes_carry_their_language_in_every_window() {
    for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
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
            // A line with a Korean name in it (SEED's) is not English.
            for line in quoted {
                let expected = tag.filter(|_| line.is_ascii());
                assert_eq!(
                    node_showing(&tree, line).language(),
                    expected,
                    "{locale:?} {line}"
                );
            }
        }
    }
}

/// Under the copyright line and above the list's heading stands one link,
/// "GPL 전문 보기", with its chevron; no other link is on the screen.
#[test]
fn the_licence_screen_has_a_link_to_the_full_text_under_the_notice() {
    use crate::window::icons::{self, Icon};
    for locale in Locale::SHIPPED {
        let (tree, strings) = drawn(System::Macos, locale);
        let name = strings.label("licences-full-text-link");
        let links: Vec<&Node> = tree
            .nodes
            .iter()
            .filter(|node| node.role() == egui::accesskit::Role::Link)
            .collect();
        assert_eq!(links.len(), 1, "{locale:?}");
        assert_eq!(links[0].label(), Some(name.as_str()), "{locale:?}");
        let link = bounds(links[0]);
        let copyright = bounds(node_showing(&tree, &strings.label(info_view::COPYRIGHT_ID)));
        let heading = bounds(node_showing(&tree, &strings.label("licences-heading")));
        assert!(copyright.bottom() <= link.top() + 0.5, "{locale:?}");
        assert!(link.bottom() <= heading.top() + 0.5, "{locale:?}");
        let colour = tokens::palette(egui::Theme::Light).fg_neutral.color32();
        let centre = egui::pos2(link.right() - tokens::space::X4 - 9.0, link.center().y);
        assert!(
            icons::is_painted(&tree, Icon::ChevronRight, centre, 18.0, colour),
            "{locale:?}: no chevron"
        );
    }
}
