// SPDX-License-Identifier: GPL-3.0-or-later
//! The default backgrounds (`assets/backgrounds/`, ADR-0031): every
//! default has its file and a row in `SOURCES.md` with the file's SHA-256,
//! every row and every file is a default, and `SOURCES.md` states where
//! the pictures came from as `.claude/rules/licensing.md` ("Generated
//! images") asks.

#![expect(
    clippy::unwrap_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

use std::path::{Path, PathBuf};

use garim_app::artwork::BackgroundPicture;
use sha2::{Digest, Sha256};

fn backgrounds_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/backgrounds")
}

/// The record's file rows, `(file, SHA-256 of the bundled file)`: table
/// rows of the form "| `<file>` | `<64 hex>` | `<64 hex>` |". The first
/// hash is the bundled file's, the second its generated original's, which
/// is not in the repository.
fn recorded_hashes(sources: &str) -> Vec<(String, String)> {
    let is_hash = |cell: &str| cell.len() == 64 && cell.bytes().all(|b| b.is_ascii_hexdigit());
    sources
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line
                .strip_prefix('|')?
                .strip_suffix('|')?
                .split('|')
                .collect();
            let [file, bundled, original] = cells.as_slice() else {
                return None;
            };
            let quoted = |cell: &str| {
                let cell = cell.trim();
                cell.strip_prefix('`')?.strip_suffix('`').map(str::to_owned)
            };
            let (file, bundled, original) = (quoted(file)?, quoted(bundled)?, quoted(original)?);
            (is_hash(&bundled) && is_hash(&original)).then(|| (file, bundled.to_ascii_lowercase()))
        })
        .collect()
}

/// One entry of the folder: its name, and its bytes when it is a regular
/// file (`None` for a directory or anything else).
type Entry = (String, Option<Vec<u8>>);

/// The folder's entries, `.DS_Store` aside (the development Mac's file
/// manager makes one; it is not tracked).
fn folder_entries(dir: &Path) -> Vec<Entry> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
            let bytes = is_file.then(|| std::fs::read(entry.path()).ok()).flatten();
            (name, bytes)
        })
        .filter(|(name, _)| name != ".DS_Store")
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What is wrong in a folder of `entries` against its record `sources`,
/// for the defaults `pictures` (their stems): a default without its file
/// or row, a row whose first hash is not its file's, a row that names no
/// default, an entry other than `SOURCES.md` that is not a regular file or
/// has no row, and a row count other than the defaults'.
fn record_faults(entries: &[Entry], sources: &str, pictures: &[&str]) -> Vec<String> {
    let rows = recorded_hashes(sources);
    let mut faults = Vec::new();
    for picture in pictures {
        let file = format!("{picture}.jpg");
        if !entries.iter().any(|(name, _)| *name == file) {
            faults.push(format!("{file}: missing"));
        }
        if !rows.iter().any(|(recorded, _)| *recorded == file) {
            faults.push(format!("{file}: no row"));
        }
    }
    for (file, hash) in &rows {
        if !pictures
            .iter()
            .any(|picture| format!("{picture}.jpg") == *file)
        {
            faults.push(format!("{file}: a row of no default"));
        }
        let bytes = entries.iter().find(|(name, _)| name == file);
        if let Some((_, Some(bytes))) = bytes
            && sha256_hex(bytes) != *hash
        {
            faults.push(format!("{file}: hash differs"));
        }
    }
    for (name, bytes) in entries {
        if name == "SOURCES.md" {
            continue;
        }
        if bytes.is_none() {
            faults.push(format!("{name}: not a regular file"));
        } else if !rows.iter().any(|(recorded, _)| recorded == name) {
            faults.push(format!("{name}: a file with no row"));
        }
    }
    if rows.len() != pictures.len() {
        faults.push(format!(
            "{} rows for {} defaults",
            rows.len(),
            pictures.len()
        ));
    }
    faults
}

fn default_stems() -> Vec<&'static str> {
    BackgroundPicture::ALL.iter().map(|it| it.name()).collect()
}

fn sources_text() -> String {
    std::fs::read_to_string(backgrounds_dir().join("SOURCES.md")).unwrap_or_default()
}

#[test]
fn every_default_background_has_a_sources_row_with_its_hash_and_every_row_is_a_default() {
    let entries = folder_entries(&backgrounds_dir());
    assert_eq!(
        record_faults(&entries, &sources_text(), &default_stems()),
        Vec::<String>::new()
    );
}

/// The checker itself, on copies in memory of a small folder.
#[test]
fn the_checker_catches_a_changed_byte_a_missing_row_and_swapped_hashes() {
    let (a, b) = (b"first".to_vec(), b"second".to_vec());
    let (hash_a, hash_b) = (sha256_hex(&a), sha256_hex(&b));
    let original = "0".repeat(64);
    let row =
        |file: &str, first: &str, second: &str| format!("| `{file}` | `{first}` | `{second}` |\n");
    let record = format!(
        "| File | SHA-256 of the bundled file | SHA-256 of the original |\n| --- | --- | --- |\n{}{}",
        row("a.jpg", &hash_a, &original),
        row("b.jpg", &hash_b, &original),
    );
    let entries = |a: &[u8], b: &[u8]| -> Vec<Entry> {
        vec![
            ("SOURCES.md".to_owned(), Some(Vec::new())),
            ("a.jpg".to_owned(), Some(a.to_vec())),
            ("b.jpg".to_owned(), Some(b.to_vec())),
        ]
    };
    let pictures = ["a", "b"];
    assert_eq!(
        record_faults(&entries(&a, &b), &record, &pictures),
        Vec::<String>::new()
    );
    // A changed byte.
    let mut changed = b.clone();
    changed[0] ^= 1;
    assert_eq!(
        record_faults(&entries(&a, &changed), &record, &pictures),
        ["b.jpg: hash differs"]
    );
    // A missing row.
    let one_row = row("a.jpg", &hash_a, &original);
    assert_eq!(
        record_faults(&entries(&a, &b), &one_row, &pictures),
        [
            "b.jpg: no row",
            "b.jpg: a file with no row",
            "1 rows for 2 defaults"
        ]
    );
    // The two hashes of a row swapped.
    let swapped = format!(
        "{}{}",
        row("a.jpg", &original, &hash_a),
        row("b.jpg", &hash_b, &original)
    );
    assert_eq!(
        record_faults(&entries(&a, &b), &swapped, &pictures),
        ["a.jpg: hash differs"]
    );
    // A directory, a missing file and a row of no default.
    let mut odd = entries(&a, &b);
    odd.retain(|(name, _)| name != "b.jpg");
    odd.push(("photos".to_owned(), None));
    let extra = format!("{record}{}", row("c.jpg", &hash_a, &original));
    assert_eq!(
        record_faults(&odd, &extra, &pictures),
        [
            "b.jpg: missing",
            "c.jpg: a row of no default",
            "photos: not a regular file",
            "3 rows for 2 defaults",
        ]
    );
}

/// What `SOURCES.md`'s text lacks or claims wrongly. Phrases are searched
/// with every run of whitespace, line ends included, as one space, so a
/// phrase broken across lines (LF or CRLF) is found.
fn sources_faults(text: &str) -> Vec<String> {
    const REQUIRED: [&str; 10] = [
        "generated images, not photographs and not drawings",
        "OpenAI",
        "the maintainer's personal ChatGPT Pro plan",
        "An AI coding agent wrote the prompts",
        "no person changed a picture",
        "to the extent that the file is subject to copyright",
        "We hereby assign to you all our right, title, and interest, if any, in and to Output.",
        "Represent that Output was human-generated when it was not.",
        "Effective: January 1, 2026",
        "https://openai.com/policies/row-terms-of-use/",
    ];
    const FORBIDDEN: [&str; 9] = [
        "own drawing",
        "drawn by",
        "hand-made",
        "no third-party origin",
        "nothing traced",
        "made for Garim",
        "©",
        "PENDING",
        "to be confirmed",
    ];
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut faults = Vec::new();
    for phrase in REQUIRED {
        if !joined.contains(phrase) {
            faults.push(format!("lacks {phrase:?}"));
        }
    }
    for phrase in FORBIDDEN {
        if joined.contains(phrase) {
            faults.push(format!("says {phrase:?}"));
        }
    }
    if text.lines().any(|line| line.starts_with('[')) {
        faults.push("a line starts with [".to_owned());
    }
    if text.lines().any(|line| line.starts_with("Copyright")) {
        faults.push("a line starts with Copyright".to_owned());
    }
    faults
}

/// `text` with its line ends as a CRLF checkout has them, whichever line
/// ends it had.
fn crlf(text: &str) -> String {
    lf(text).replace('\n', "\r\n")
}

/// `text` with LF line ends, whichever line ends it had: a Windows runner
/// checks the record out with CRLF.
fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

#[test]
fn the_record_says_what_the_rule_asks() {
    assert_eq!(sources_faults(&sources_text()), Vec::<String>::new());
}

/// The checker itself: a CRLF checkout (Windows runners) still passes and
/// still gives every row; a placeholder line and two claims are refused;
/// an empty text lacks every required phrase.
#[test]
fn the_record_check_catches_a_placeholder_a_claim_and_reads_crlf() {
    let text = lf(&std::fs::read_to_string(backgrounds_dir().join("SOURCES.md")).unwrap());
    let crlf_text = crlf(&text);
    assert_eq!(sources_faults(&crlf_text), Vec::<String>::new());
    assert_eq!(recorded_hashes(&crlf_text).len(), 24);
    // A checkout that is already CRLF (Windows runners) goes through the
    // same conversion and comes out the same.
    assert_eq!(crlf(&crlf(&text)), crlf(&text));
    assert_eq!(recorded_hashes(&crlf(&crlf(&text))).len(), 24);
    let placeholder = format!("{text}\n[to be confirmed]\n");
    assert_eq!(
        sources_faults(&placeholder),
        ["says \"to be confirmed\"", "a line starts with ["]
    );
    let drawn = format!("{text}\nThe picture was drawn by someone.\n");
    assert_eq!(sources_faults(&drawn), ["says \"drawn by\""]);
    let pending = format!("{text}\nPENDING\n");
    assert_eq!(sources_faults(&pending), ["says \"PENDING\""]);
    assert_eq!(sources_faults("").len(), 10);
}
