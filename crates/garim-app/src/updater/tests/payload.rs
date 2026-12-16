// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS table's reader: unsigned manifests handed straight to
//! `macos_payload`, as if `verify` had returned them.

use proptest::prelude::*;

use crate::updater::manifest::{
    MAX_FILE_NAME, MAX_PAYLOAD, Payload, PayloadError, ReadError, Verdict, macos_payload,
    parse_verified,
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

/// `body`'s verdict for a running 0.1.0: newer, 0.1.1 of `body`'s date,
/// with `file`.
fn newer(file: Result<Payload, PayloadError>) -> Result<Verdict, ReadError> {
    Ok(Verdict::Newer {
        version: Version::parse("0.1.1").unwrap(),
        released: "2026-12-08".to_owned(),
        file,
    })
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
        parse_verified(text.as_bytes(), "0.1.0"),
        newer(Ok(file("Garim-0.1.1-macos-arm64.zip", 12_345_678)))
    );
}

#[test]
fn a_newer_manifest_without_a_table_carries_none() {
    assert_eq!(
        parse_verified(body("").as_bytes(), "0.1.0"),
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
            parse_verified(body(&table).as_bytes(), "0.1.0"),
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
        parse_verified(text.as_bytes(), "0.1.0"),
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
            parse_verified(text.as_bytes(), "0.1.0"),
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
