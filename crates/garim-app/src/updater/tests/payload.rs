// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS table's reader: unsigned manifests handed straight to
//! `macos_payload`, as if `verify` had returned them.

use proptest::prelude::*;

use crate::updater::manifest::{
    MAX_FILE_NAME, MAX_PAYLOAD, Payload, PayloadError, Payloads, ReadError, Target, Verdict,
    is_file_name, is_setup_name, is_zip_name, macos_payload, parse_verified,
};
use crate::updater::version::Version;

const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The four manifest lines, then `table` after a blank line.
fn body(table: &str) -> String {
    format!(
        "format = 1\nversion = \"0.1.1\"\nreleased = \"2026-12-08\"\nmin_reader = \"0.1.0\"\n\n{table}"
    )
}

/// A `[platforms.macos-arm64]` table with the three values written as given.
fn table(file: &str, size: &str, sha256: &str) -> String {
    format!("[platforms.macos-arm64]\nfile = {file}\nsize = {size}\nsha256 = {sha256}\n")
}

fn read_table(file: &str, size: &str, sha256: &str) -> Result<Payload, PayloadError> {
    macos_payload(body(&table(file, size, sha256)).as_bytes())
}

/// The table with a well-formed size and hash and the file name `name`.
fn read_name(name: &str) -> Result<Payload, PayloadError> {
    read_table(&format!("\"{name}\""), "1", &format!("\"{HASH}\""))
}

fn read_size(size: &str) -> Result<Payload, PayloadError> {
    read_table("\"a.zip\"", size, &format!("\"{HASH}\""))
}

fn read_hash(hash: &str) -> Result<Payload, PayloadError> {
    read_table("\"a.zip\"", "1", &format!("\"{hash}\""))
}

fn file(name: &str, size: u64) -> Payload {
    Payload::File {
        file: name.to_owned(),
        size,
        sha256: HASH.to_owned(),
    }
}

#[test]
fn a_manifest_without_platforms_tells_only() {
    assert_eq!(macos_payload(body("").as_bytes()), Ok(Payload::None));
}

#[test]
fn a_platforms_table_without_macos_arm64_tells_only() {
    let windows =
        format!("[platforms.windows-x64]\nfile = \"a.zip\"\nsize = 1\nsha256 = \"{HASH}\"\n");
    assert_eq!(macos_payload(body(&windows).as_bytes()), Ok(Payload::None));
}

#[test]
fn a_well_formed_table_gives_file_size_and_hash() {
    let Ok(Payload::File { file, size, sha256 }) = read_table(
        "\"Garim-0.1.1-macos-arm64.zip\"",
        "12345678",
        &format!("\"{HASH}\""),
    ) else {
        panic!("the table was not read as a file");
    };
    assert_eq!(file, "Garim-0.1.1-macos-arm64.zip");
    assert_eq!(size, 12_345_678);
    assert_eq!(sha256, HASH);
}

#[test]
fn the_workflows_own_lines_are_read() {
    // The format string of `scripts/update-manifest.sh` for the table, filled
    // as `printf` fills it.
    let printed = format!(
        "\n[platforms.macos-arm64]\nfile = \"{}\"\nsize = {}\nsha256 = \"{}\"\n",
        "Garim-0.1.1-macos-arm64.zip", "12345678", HASH
    );
    let manifest = format!(
        "format = 1\nversion = \"0.1.1\"\nreleased = \"2026-12-08\"\nmin_reader = \"0.1.0\"\n{printed}"
    );
    assert_eq!(
        macos_payload(manifest.as_bytes()),
        Ok(file("Garim-0.1.1-macos-arm64.zip", 12_345_678))
    );
}

#[test]
fn the_inline_form_is_read() {
    let inline = format!(
        "platforms = {{ macos-arm64 = {{ file = \"a.zip\", size = 7, sha256 = \"{HASH}\" }} }}\n"
    );
    assert_eq!(
        macos_payload(body(&inline).as_bytes()),
        Ok(file("a.zip", 7))
    );
}

#[test]
fn platforms_that_is_not_a_table_is_refused() {
    for value in ["1", "\"x\"", "[1, 2]"] {
        assert_eq!(
            macos_payload(body(&format!("platforms = {value}\n")).as_bytes()),
            Err(PayloadError::NotATable),
            "platforms = {value}"
        );
    }
}

#[test]
fn macos_arm64_that_is_not_a_table_is_refused() {
    for value in ["1", "\"x\"", "[1, 2]"] {
        assert_eq!(
            macos_payload(body(&format!("[platforms]\nmacos-arm64 = {value}\n")).as_bytes()),
            Err(PayloadError::NotATable),
            "macos-arm64 = {value}"
        );
    }
}

#[test]
fn an_empty_table_fails_on_the_file() {
    assert_eq!(
        macos_payload(body("[platforms.macos-arm64]\n").as_bytes()),
        Err(PayloadError::File)
    );
}

#[test]
fn a_missing_file_size_or_hash_is_refused_as_that_key() {
    let hash = format!("sha256 = \"{HASH}\"\n");
    let cases = [
        (format!("size = 1\n{hash}"), PayloadError::File),
        (format!("file = \"a.zip\"\n{hash}"), PayloadError::Size),
        (
            "file = \"a.zip\"\nsize = 1\n".to_owned(),
            PayloadError::Sha256,
        ),
    ];
    for (keys, error) in cases {
        let text = body(&format!("[platforms.macos-arm64]\n{keys}"));
        assert_eq!(macos_payload(text.as_bytes()), Err(error), "{keys}");
    }
}

#[test]
fn a_key_of_another_type_is_refused_as_that_key() {
    let hash = format!("\"{HASH}\"");
    assert_eq!(read_table("1", "1", &hash), Err(PayloadError::File));
    for size in ["\"1\"", "1.0", "true"] {
        assert_eq!(read_size(size), Err(PayloadError::Size), "size = {size}");
    }
    assert_eq!(read_table("\"a.zip\"", "1", "1"), Err(PayloadError::Sha256));
}

#[test]
fn the_file_name_rule() {
    // The names `scripts/test_update_manifest.sh` refuses for their
    // characters or their ending, and those it accepts; the quote and the
    // line feed are written as TOML escapes.
    let refused = [
        ".",
        "..",
        "new",
        "old",
        "refused",
        "a.zip.part",
        "a.ZIP",
        "zip",
        "azip",
        "",
        "a b.zip",
        "a/b.zip",
        "a\\\".zip",
        "a.zip\\n",
        "é.zip",
    ];
    for name in refused {
        assert_eq!(read_name(name), Err(PayloadError::File), "{name:?}");
    }
    let accepted = [
        ".zip",
        "a_b-c.D9.zip",
        "Garim-0.1.1-macos-arm64.zip",
        "-.zip",
        "a.zip",
    ];
    for name in accepted {
        assert_eq!(read_name(name), Ok(file(name, 1)), "{name:?}");
    }
}

#[test]
fn a_name_of_250_bytes_is_read_and_one_of_251_is_refused() {
    let longest = format!("{}.zip", "a".repeat(MAX_FILE_NAME - 4));
    assert_eq!(longest.len(), 250);
    assert_eq!(read_name(&longest), Ok(file(&longest, 1)));
    let longer = format!("a{longest}");
    assert_eq!(read_name(&longer), Err(PayloadError::File));
}

#[test]
fn a_size_of_zero_or_below_is_refused() {
    for size in ["0", "-1", "-9223372036854775808"] {
        assert_eq!(read_size(size), Err(PayloadError::Size), "size = {size}");
    }
}

#[test]
fn a_size_of_exactly_the_ceiling_is_a_file() {
    assert_eq!(
        read_size(&MAX_PAYLOAD.to_string()),
        Ok(file("a.zip", MAX_PAYLOAD))
    );
}

#[test]
fn a_size_one_above_the_ceiling_is_too_large() {
    assert_eq!(
        read_size(&(MAX_PAYLOAD + 1).to_string()),
        Ok(Payload::TooLarge)
    );
}

#[test]
fn a_size_written_with_underscores_is_the_integer() {
    assert_eq!(read_size("1_000"), Ok(file("a.zip", 1000)));
}

#[test]
fn the_hash_rule() {
    let upper = format!("A{}", &HASH[1..]);
    let letter_g = format!("g{}", &HASH[1..]);
    let cases = [
        HASH[1..].to_owned(),
        format!("{HASH}0"),
        upper,
        letter_g,
        format!(" {}", &HASH[1..]),
        format!("{} ", &HASH[1..]),
    ];
    for hash in cases {
        assert_eq!(read_hash(&hash), Err(PayloadError::Sha256), "{hash:?}");
    }
}

#[test]
fn an_oversized_table_with_a_bad_hash_fails_on_the_hash() {
    assert_eq!(
        read_table("\"a.zip\"", &(MAX_PAYLOAD + 1).to_string(), "\"x\""),
        Err(PayloadError::Sha256)
    );
}

#[test]
fn a_bad_file_and_a_bad_size_fail_on_the_file() {
    assert_eq!(
        read_table("\"a\"", "0", &format!("\"{HASH}\"")),
        Err(PayloadError::File)
    );
}

#[test]
fn a_bad_size_and_a_bad_hash_fail_on_the_size() {
    assert_eq!(
        read_table("\"a.zip\"", "0", "\"x\""),
        Err(PayloadError::Size)
    );
}

#[test]
fn the_tables_other_forms() {
    let keys = format!("file = \"a.zip\"\nsize = 5\nsha256 = \"{HASH}\"\n");
    let header_first = format!("[platforms]\n\n[platforms.macos-arm64]\n{keys}");
    assert_eq!(
        macos_payload(body(&header_first).as_bytes()),
        Ok(file("a.zip", 5))
    );
    let dotted = format!(
        "platforms.macos-arm64.file = \"a.zip\"\nplatforms.macos-arm64.size = 5\nplatforms.macos-arm64.sha256 = \"{HASH}\"\n"
    );
    assert_eq!(
        macos_payload(body(&dotted).as_bytes()),
        Ok(file("a.zip", 5))
    );
    let array = format!("[[platforms.macos-arm64]]\n{keys}");
    assert_eq!(
        macos_payload(body(&array).as_bytes()),
        Err(PayloadError::NotATable)
    );
}

#[test]
fn other_platform_tables_and_unknown_keys_are_ignored() {
    let tables = format!(
        "[platforms.windows-x64]\nfile = 1\n\n[platforms.macos-arm64]\nfile = \"a.zip\"\nsize = 3\nsha256 = \"{HASH}\"\nnotes = \"x\"\n"
    );
    assert_eq!(
        macos_payload(body(&tables).as_bytes()),
        Ok(file("a.zip", 3))
    );
}

#[test]
fn bytes_that_are_not_utf8_or_not_toml_are_refused() {
    assert_eq!(macos_payload(b"\xff\xfe"), Err(PayloadError::NotToml));
    assert_eq!(macos_payload(b"= = ="), Err(PayloadError::NotToml));
}

#[test]
fn a_size_beyond_64_bits_is_the_documents_error() {
    for size in ["9223372036854775808", "18446744073709551616"] {
        assert_eq!(read_size(size), Err(PayloadError::NotToml), "size = {size}");
    }
}

#[test]
fn a_duplicate_key_is_the_documents_error() {
    let text = body(&format!(
        "[platforms.macos-arm64]\nfile = \"a.zip\"\nfile = \"b.zip\"\nsize = 1\nsha256 = \"{HASH}\"\n"
    ));
    assert_eq!(macos_payload(text.as_bytes()), Err(PayloadError::NotToml));
}

/// A newer verdict as a Mac with Apple silicon takes it: the version, the
/// date and the macOS table's answer; `Ok(None)` up to date.
type MacosView = Result<Option<(Version, String, Result<Payload, PayloadError>)>, ReadError>;

fn macos_of(verdict: Result<Verdict, ReadError>) -> MacosView {
    verdict.map(|verdict| match verdict {
        Verdict::Newer {
            version,
            released,
            files,
        } => Some((version, released, files.of(Some(Target::MacosArm64)))),
        Verdict::UpToDate => None,
    })
}

/// `body`'s verdict for a running 0.1.0, as a Mac takes it: newer, 0.1.1
/// of `body`'s date, with `file`.
fn newer(file: Result<Payload, PayloadError>) -> MacosView {
    Ok(Some((
        Version::parse("0.1.1").unwrap(),
        "2026-12-08".to_owned(),
        file,
    )))
}

/// A read without the newer verdict's file: `Ok(Some)` the version and the
/// date of a newer release, `Ok(None)` up to date, `Err` the kind.
fn without_file(
    verdict: Result<Verdict, ReadError>,
) -> Result<Option<(Version, String)>, ReadError> {
    verdict.map(|verdict| match verdict {
        Verdict::Newer {
            version, released, ..
        } => Some((version, released)),
        Verdict::UpToDate => None,
    })
}

#[test]
fn the_table_does_not_change_the_verdict() {
    let with = body(&table("\"a.zip\"", "1", &format!("\"{HASH}\"")));
    let without = body("");
    for running in ["0.1.0", "0.1.1", "0.2.0"] {
        let (with, without) = (
            parse_verified(with.as_bytes(), running),
            parse_verified(without.as_bytes(), running),
        );
        assert_eq!(without_file(with), without_file(without), "{running}");
    }
}

#[test]
fn a_newer_manifest_with_a_macos_table_carries_its_file() {
    let text = body(&table(
        "\"Garim-0.1.1-macos-arm64.zip\"",
        "12345678",
        &format!("\"{HASH}\""),
    ));
    assert_eq!(
        macos_of(parse_verified(text.as_bytes(), "0.1.0")),
        newer(Ok(file("Garim-0.1.1-macos-arm64.zip", 12_345_678)))
    );
}

#[test]
fn a_newer_manifest_without_a_table_carries_none() {
    assert_eq!(
        macos_of(parse_verified(body("").as_bytes(), "0.1.0")),
        newer(Ok(Payload::None))
    );
}

#[test]
fn a_bad_macos_table_keeps_newer_with_its_kind() {
    // `NotToml` cannot come from a text `parse_verified` accepted.
    let hash = format!("\"{HASH}\"");
    let cases = [
        ("platforms = 1\n".to_owned(), PayloadError::NotATable),
        (table("\"a\"", "1", &hash), PayloadError::File),
        (table("\"a.zip\"", "0", &hash), PayloadError::Size),
        (table("\"a.zip\"", "1", "\"x\""), PayloadError::Sha256),
    ];
    for (table, kind) in cases {
        assert_eq!(
            macos_of(parse_verified(body(&table).as_bytes(), "0.1.0")),
            newer(Err(kind)),
            "{table}"
        );
    }
}

#[test]
fn a_file_over_the_bound_is_too_large_not_an_error() {
    let text = body(&table(
        "\"a.zip\"",
        &(MAX_PAYLOAD + 1).to_string(),
        &format!("\"{HASH}\""),
    ));
    assert_eq!(
        macos_of(parse_verified(text.as_bytes(), "0.1.0")),
        newer(Ok(Payload::TooLarge))
    );
}

#[test]
fn a_bad_table_under_up_to_date_is_up_to_date() {
    for table in ["platforms = 1\n".to_owned(), table("\"a\"", "0", "\"x\"")] {
        let text = body(&table);
        for running in ["0.1.1", "0.2.0"] {
            assert_eq!(
                parse_verified(text.as_bytes(), running),
                Ok(Verdict::UpToDate),
                "{running} {table}"
            );
        }
    }
}

/// The three tracked seeds with a macOS table, as their texts: a good
/// table, one above the bound and one with a bad hash.
fn seed_texts() -> [(&'static str, String, Result<Payload, PayloadError>); 3] {
    let hash = format!("\"{HASH}\"");
    let name = "Garim-0.1.1-macos-arm64.zip";
    [
        (
            "macos-table-good",
            body(&table(&format!("\"{name}\""), "12345678", &hash)),
            Ok(file(name, 12_345_678)),
        ),
        (
            "macos-table-too-large",
            body(&table(
                &format!("\"{name}\""),
                &(MAX_PAYLOAD + 1).to_string(),
                &hash,
            )),
            Ok(Payload::TooLarge),
        ),
        (
            "macos-table-malformed",
            body(&table(&format!("\"{name}\""), "12345678", "\"not-a-hash\"")),
            Err(PayloadError::Sha256),
        ),
    ]
}

#[test]
fn the_fuzz_seeds_with_a_macos_table_are_newer_with_their_file() {
    let seeds =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/update_manifest");
    for (name, text, file) in seed_texts() {
        assert_eq!(
            macos_of(parse_verified(text.as_bytes(), "0.1.0")),
            newer(file),
            "{name}"
        );
        // A Windows checkout may hold the file with CRLF.
        let seed = std::fs::read_to_string(seeds.join(name))
            .unwrap()
            .replace("\r\n", "\n");
        assert_eq!(seed, text, "{name}");
    }
}

/// A newer manifest with all three tables, as the release's manifest holds
/// them: the macOS zip beside the two Windows Setup files.
const THREE_TABLES: &str = "format = 1
version = \"0.1.1\"
released = \"2026-12-08\"
min_reader = \"0.1.0\"

[platforms.macos-arm64]
file = \"Garim-0.1.1-macos-arm64.zip\"
size = 11
sha256 = \"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"

[platforms.windows-x64]
file = \"Garim-0.1.1-windows-x64-setup.exe\"
size = 22
sha256 = \"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"

[platforms.windows-arm64]
file = \"Garim-0.1.1-windows-arm64-setup.exe\"
size = 33
sha256 = \"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"
";

/// The tables of a newer `text` for a running 0.1.0.
fn files_of(text: &str) -> Payloads {
    match parse_verified(text.as_bytes(), "0.1.0") {
        Ok(Verdict::Newer { files, .. }) => files,
        other => panic!("not newer: {other:?}"),
    }
}

/// A table for `target` with a well-formed size and hash and `file` as written.
fn target_table(target: Target, file: &str) -> String {
    format!(
        "[platforms.{}]\nfile = {file}\nsize = 5\nsha256 = \"{HASH}\"\n",
        target.key()
    )
}

/// `Target::ALL` holds each variant once. The match has no wildcard arm,
/// so a new variant does not compile until it is placed here, and the test
/// then fails until `ALL` lists it.
#[test]
fn all_lists_every_target_once() {
    let place = |target: Target| match target {
        Target::MacosArm64 => 0,
        Target::WindowsX64 => 1,
        Target::WindowsArm64 => 2,
    };
    let places: Vec<usize> = Target::ALL.into_iter().map(place).collect();
    assert_eq!(places, [0, 1, 2]);
}

#[test]
fn the_targets_are_the_manifests_table_names() {
    assert_eq!(Target::MacosArm64.key(), "macos-arm64");
    assert_eq!(Target::WindowsX64.key(), "windows-x64");
    assert_eq!(Target::WindowsArm64.key(), "windows-arm64");
}

#[test]
fn each_target_reads_its_own_table() {
    let files = files_of(THREE_TABLES);
    for (target, name, size) in [
        (Target::MacosArm64, "Garim-0.1.1-macos-arm64.zip", 11),
        (Target::WindowsX64, "Garim-0.1.1-windows-x64-setup.exe", 22),
        (
            Target::WindowsArm64,
            "Garim-0.1.1-windows-arm64-setup.exe",
            33,
        ),
    ] {
        assert_eq!(files.of(Some(target)), Ok(file(name, size)), "{target:?}");
    }
}

#[test]
fn a_target_with_no_table_has_no_file() {
    let mac_only = files_of(&body(&target_table(Target::MacosArm64, "\"a.zip\"")));
    assert_eq!(mac_only.of(Some(Target::MacosArm64)), Ok(file("a.zip", 5)));
    assert_eq!(mac_only.of(Some(Target::WindowsX64)), Ok(Payload::None));
    assert_eq!(mac_only.of(Some(Target::WindowsArm64)), Ok(Payload::None));
    let x64_only = files_of(&body(&target_table(Target::WindowsX64, "\"a.exe\"")));
    assert_eq!(x64_only.of(Some(Target::WindowsX64)), Ok(file("a.exe", 5)));
    assert_eq!(x64_only.of(Some(Target::MacosArm64)), Ok(Payload::None));
    assert_eq!(x64_only.of(Some(Target::WindowsArm64)), Ok(Payload::None));
}

#[test]
fn a_malformed_table_of_another_target_does_not_spoil_this_one() {
    let bad_windows = format!(
        "[platforms]\nwindows-arm64 = 3\n\n{}\n{}",
        target_table(Target::MacosArm64, "\"a.zip\""),
        target_table(Target::WindowsX64, "1"),
    );
    let files = files_of(&body(&bad_windows));
    assert_eq!(files.of(Some(Target::MacosArm64)), Ok(file("a.zip", 5)));
    assert_eq!(files.of(Some(Target::WindowsX64)), Err(PayloadError::File));
    assert_eq!(
        files.of(Some(Target::WindowsArm64)),
        Err(PayloadError::NotATable)
    );
    let bad_mac = format!(
        "{}\n{}",
        target_table(Target::MacosArm64, "\"a.exe\""),
        target_table(Target::WindowsArm64, "\"a.exe\""),
    );
    let files = files_of(&body(&bad_mac));
    assert_eq!(files.of(Some(Target::MacosArm64)), Err(PayloadError::File));
    assert_eq!(files.of(Some(Target::WindowsArm64)), Ok(file("a.exe", 5)));
}

#[test]
fn a_windows_file_name_ends_in_exe_and_a_macos_one_in_zip() {
    for target in [Target::WindowsX64, Target::WindowsArm64] {
        assert!(is_file_name("Garim-0.1.1-windows-x64-setup.exe", target));
        assert!(!is_file_name("Garim-0.1.1-macos-arm64.zip", target));
        let table = body(&target_table(target, "\"a.zip\""));
        assert_eq!(
            files_of(&table).of(Some(target)),
            Err(PayloadError::File),
            "{target:?}"
        );
    }
    assert!(is_file_name("a.zip", Target::MacosArm64));
    assert!(!is_file_name("a.exe", Target::MacosArm64));
    // The same characters and length bound for both; only the ending differs.
    for name in ["a.exe", ".exe", "a_b-c.D9.exe"] {
        assert!(is_setup_name(name), "{name}");
        assert!(!is_zip_name(name), "{name}");
    }
    let longest = format!("{}.exe", "a".repeat(MAX_FILE_NAME - 4));
    assert!(is_setup_name(&longest));
    assert!(!is_setup_name(&format!("a{longest}")));
    for name in [
        "a.EXE",
        "a.exe.part",
        "exe",
        "a b.exe",
        "a/b.exe",
        "..\\a.exe",
        "",
    ] {
        assert!(!is_setup_name(name), "{name:?}");
    }
}

/// Windows opens a device, not a file, for a name whose stem before the
/// first dot is a device name (COM and LPT with any one digit, 0 to 9), in
/// any letter case: such a Setup name is
/// refused. A zip's name is not Windows' and keeps its rule.
#[test]
fn a_windows_device_name_is_not_a_setup_name() {
    let refused = [
        "nul.exe",
        "NUL.exe",
        "COM1.exe",
        "com9.exe",
        "COM0.exe",
        "lpt0.exe",
        "lpt1.exe",
        "LPT9.exe",
        "con.setup.exe",
        "Con.exe",
        "prn.exe",
        "aux.exe",
    ];
    for name in refused {
        assert!(!is_setup_name(name), "{name}");
    }
    let accepted = [
        "console.exe",
        "garim-0.1.0-windows-x64-setup.exe",
        "com10.exe",
        "nuls.exe",
        "auxiliary.setup.exe",
    ];
    for name in accepted {
        assert!(is_setup_name(name), "{name}");
    }
    assert!(is_zip_name("nul.zip"));
}

#[test]
fn no_target_reads_no_table() {
    assert_eq!(files_of(THREE_TABLES).of(None), Ok(Payload::None));
    assert_eq!(
        files_of(&body("platforms = 1\n")).of(None),
        Ok(Payload::None)
    );
}

proptest! {
    #[test]
    fn no_input_panics(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        let _ = macos_payload(&bytes);
    }

    #[test]
    fn no_spliced_value_panics(file in ".{0,64}", size in ".{0,32}", sha256 in ".{0,80}") {
        let _ = read_table(&format!("\"{file}\""), &size, &format!("\"{sha256}\""));
        let _ = read_table(&file, &size, &sha256);
    }
}

/// The signing script is held to `setup-names.txt` by its own test; this
/// holds the reader to the same lines, so the two cannot drift apart while
/// both stay green.
#[test]
fn setup_names_agree_with_the_signing_script() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/updater/setup-names.txt");
    // A Windows checkout may hold the file with CRLF.
    let text = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let (mut accepted, mut refused) = (0, 0);
    for line in text.lines().filter(|line| !line.is_empty()) {
        let (name, word) = line
            .rsplit_once(' ')
            .unwrap_or_else(|| panic!("no word: {line}"));
        let accept = match word {
            "accept" => true,
            "refuse" => false,
            _ => panic!("neither accept nor refuse: {line}"),
        };
        assert_eq!(is_setup_name(name), accept, "{line}");
        if accept {
            accepted += 1;
        } else {
            refused += 1;
        }
    }
    assert!(accepted + refused >= 25, "{accepted} + {refused} lines");
    assert!(accepted >= 1 && refused >= 1, "{accepted} / {refused}");
}

#[test]
fn the_two_table_fixture_gives_each_target_its_file() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/updater/garim-update-two-tables-unsigned.txt");
    // A Windows checkout may hold the file with CRLF.
    let text = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let files = files_of(&text);
    let mac = file("Garim-0.1.1-macos-arm64.zip", 12_345_678);
    assert_eq!(files.of(Some(Target::MacosArm64)), Ok(mac.clone()));
    assert_eq!(
        files.of(Some(Target::WindowsX64)),
        Ok(Payload::File {
            file: "Garim-0.1.1-windows-x64-setup.exe".to_owned(),
            size: 23_456_789,
            sha256: "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210".to_owned(),
        })
    );
    assert_eq!(files.of(Some(Target::WindowsArm64)), Ok(Payload::None));
    assert_eq!(macos_payload(text.as_bytes()), Ok(mac));
}

/// The fuzz seed is the fixture's bytes, and stays a seed the reader takes.
#[test]
fn the_two_table_seed_is_the_fixture_and_the_reader_takes_it() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let seed = std::fs::read(root.join("fuzz/seeds/update_manifest/two-tables-good")).unwrap();
    let fixture =
        std::fs::read(root.join("tests/fixtures/updater/garim-update-two-tables-unsigned.txt"))
            .unwrap();
    assert_eq!(seed, fixture);
    let files = files_of(&String::from_utf8(seed).unwrap().replace("\r\n", "\n"));
    for target in [Target::MacosArm64, Target::WindowsX64] {
        assert!(
            matches!(files.of(Some(target)), Ok(Payload::File { .. })),
            "{target:?}"
        );
    }
}
