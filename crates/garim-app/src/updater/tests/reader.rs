// SPDX-License-Identifier: GPL-3.0-or-later
//! The reader's tests: signed fixtures for ADR-0026's steps 1 to 3, plain
//! manifests handed to `parse_verified` for steps 4 to 6.

use minisign_verify::{PublicKey, Signature};

use super::fixtures::{GOOD, LEGACY, OTHER_KEY, OTHER_TEST_KEY, TEST_KEY};
use crate::updater::manifest::{
    MAX_BODY, Payload, Payloads, ReadError, Target, Verdict, parse_verified, read, verify,
};
use crate::updater::version::Version;

fn test_key() -> PublicKey {
    PublicKey::from_base64(TEST_KEY).unwrap()
}

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn manifest(version: &str, min_reader: &str) -> String {
    format!(
        "format = 1\nversion = \"{version}\"\nreleased = \"2026-12-08\"\nmin_reader = \"{min_reader}\"\n"
    )
}

/// The four signature lines of [`GOOD`], followed by `manifest`.
fn good_signature_then(manifest: &[u8]) -> Vec<u8> {
    let end = GOOD
        .split_inclusive(|b| *b == b'\n')
        .take(4)
        .map(<[u8]>::len)
        .sum();
    [&GOOD[..end], manifest].concat()
}

#[test]
fn the_pinned_fixture_verifies_and_is_newer_than_0_1_0() {
    assert_eq!(
        read(GOOD, &[test_key()], "0.1.0"),
        Ok(Verdict::Newer {
            version: version("0.1.1"),
            released: "2026-12-08".to_owned(),
            files: Payloads {
                macos_arm64: Ok(Payload::None),
                windows_x64: Ok(Payload::None),
                windows_arm64: Ok(Payload::None),
            },
        })
    );
}

#[test]
fn read_parses_the_verified_text_not_the_whole_body() {
    // The signature lines are not TOML: a reader of the whole body would
    // carry `Err(NotToml)` here, or refuse the file.
    let Ok(Verdict::Newer { files, .. }) = read(GOOD, &[test_key()], "0.1.0") else {
        panic!("the fixture was not read as newer");
    };
    for target in Target::ALL {
        assert_eq!(files.of(Some(target)), Ok(Payload::None), "{target:?}");
    }
}

#[test]
fn a_body_over_4_kib_is_refused() {
    let mut body = GOOD.to_vec();
    body.resize(MAX_BODY + 1, b'\n');
    assert_eq!(verify(&body, &[test_key()]), Err(ReadError::TooLong));
    body.truncate(MAX_BODY);
    // At the bound the body is read (and refused for its padding, not its size).
    assert_ne!(verify(&body, &[test_key()]), Err(ReadError::TooLong));
}

#[test]
fn three_line_feeds_are_malformed() {
    assert_eq!(
        verify(b"a\nb\nc\n", &[test_key()]),
        Err(ReadError::Malformed)
    );
    assert_eq!(verify(b"", &[test_key()]), Err(ReadError::Malformed));
}

#[test]
fn an_unsigned_body_is_refused() {
    let body = format!("a\nb\nc\nd\n{}", manifest("9.9.9", "0.0.0"));
    assert_eq!(
        verify(body.as_bytes(), &[test_key()]),
        Err(ReadError::Signature)
    );
}

#[test]
fn an_unsigned_body_reports_the_signature_not_the_manifest() {
    // The manifest is not TOML at all; the answer is about the signature.
    assert_eq!(
        read(b"a\nb\nc\nd\n= = =\n", &[test_key()], "0.1.0"),
        Err(ReadError::Signature)
    );
}

#[test]
fn a_tampered_manifest_is_refused() {
    let body = good_signature_then(manifest("0.1.2", "0.1.0").as_bytes());
    assert_eq!(verify(&body, &[test_key()]), Err(ReadError::Signature));
}

#[test]
fn a_truncated_signature_is_refused() {
    let at = GOOD.iter().position(|b| *b == b'\n').unwrap() + 20;
    let body = [&GOOD[..at], b"\n", &GOOD[at..]].concat();
    assert_eq!(verify(&body, &[test_key()]), Err(ReadError::Signature));
}

#[test]
fn a_signature_by_an_unknown_key_is_refused() {
    assert_eq!(verify(OTHER_KEY, &[test_key()]), Err(ReadError::Signature));
}

#[test]
fn a_legacy_signature_is_refused() {
    // The fixture is a genuine legacy signature: it verifies when legacy
    // signatures are allowed, and the reader does not allow them.
    let text = std::str::from_utf8(LEGACY).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let signature = Signature::decode(&lines[..4].join("\n")).unwrap();
    let signed = &LEGACY[lines[..4].iter().map(|l| l.len() + 1).sum::<usize>()..];
    assert!(test_key().verify(signed, &signature, true).is_ok());
    assert!(test_key().verify(signed, &signature, false).is_err());
    assert_eq!(verify(LEGACY, &[test_key()]), Err(ReadError::Signature));
}

#[test]
fn an_slh_dsa_signature_is_refused() {
    // `GOOD`'s lines with line 2 replaced by an SLH-DSA signature line: `SL`,
    // the test key's id and 7856 signature bytes (`U0z1` is `SL` plus the
    // id's first byte; 10 472 `A`s are 7854 zero bytes). Assertions 1 and 2
    // pin the behaviour of `minisign-verify` at the locked version.
    let text = std::str::from_utf8(GOOD).unwrap();
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let literal = "U0z10eSkoK0IxM5Z";
    // The same key id as `GOOD`'s: only the tag's characters differ.
    assert_eq!(&lines[1][4..16], &literal[4..16]);
    let line_2 = format!("{literal}{}\n", "A".repeat(10472));
    let signature_lines = [lines[0], &line_2, lines[2], lines[3]].concat();
    let manifest = lines[4..].concat();
    let body = [signature_lines.as_str(), &manifest].concat();

    let signature = Signature::decode(&signature_lines).unwrap();
    // For a signature that decoded as SLH-DSA this error comes only from the
    // comparison of key and signature scheme (the crate also gives it for a
    // legacy signature when legacy is not allowed, which is not this case).
    for allow_legacy in [false, true] {
        assert!(matches!(
            test_key().verify(manifest.as_bytes(), &signature, allow_legacy),
            Err(minisign_verify::Error::UnexpectedAlgorithm)
        ));
    }
    // The reader refuses such a file for its size, before the signature
    // step: the signature line alone is longer than `MAX_BODY`. A tripwire:
    // with a body limit above about 11 KB this file would reach the
    // signature step, and the answer expected there is `Signature`.
    assert_eq!(
        verify(body.as_bytes(), &[test_key()]),
        Err(ReadError::TooLong)
    );
}

#[test]
fn no_keys_refuse_every_file() {
    assert_eq!(verify(GOOD, &[]), Err(ReadError::Signature));
}

#[test]
fn either_of_two_keys_is_accepted() {
    let other = PublicKey::from_base64(OTHER_TEST_KEY).unwrap();
    assert!(verify(GOOD, &[other.clone(), test_key()]).is_ok());
    assert!(verify(OTHER_KEY, &[test_key(), other]).is_ok());
}

#[test]
fn format_2_is_refused() {
    for format in ["2", "1.0", "\"1\""] {
        let text = format!(
            "format = {format}\nversion = \"1.0.0\"\nreleased = \"2026-12-08\"\nmin_reader = \"0.0.0\"\n"
        );
        assert_eq!(
            parse_verified(text.as_bytes(), "0.1.0"),
            Err(ReadError::Format),
            "{format}"
        );
    }
    let missing = "version = \"1.0.0\"\nreleased = \"2026-12-08\"\nmin_reader = \"0.0.0\"\n";
    assert_eq!(
        parse_verified(missing.as_bytes(), "0.1.0"),
        Err(ReadError::Format)
    );
}

#[test]
fn a_file_refused_for_its_min_reader_or_format_needs_the_signature() {
    // The window gives these two kinds a sentence of their own, so they
    // must come only from a file a passed key verified.
    let other = PublicKey::from_base64(OTHER_TEST_KEY).unwrap();
    assert_eq!(read(GOOD, &[other], "0.0.9"), Err(ReadError::Signature));
    assert_eq!(
        read(GOOD, &[test_key()], "0.0.9"),
        Err(ReadError::TooOldToRead)
    );
    let format_2 =
        b"format = 2\nversion = \"0.1.1\"\nreleased = \"2026-12-08\"\nmin_reader = \"0.1.0\"\n";
    assert_eq!(
        read(&good_signature_then(format_2), &[test_key()], "0.1.0"),
        Err(ReadError::Signature)
    );
    let unsigned = [b"a\nb\nc\nd\n".as_slice(), format_2].concat();
    assert_eq!(
        read(&unsigned, &[test_key()], "0.1.0"),
        Err(ReadError::Signature)
    );
}

#[test]
fn a_leading_zero_a_sign_a_fourth_field_and_a_30_digit_field_are_malformed() {
    for bad in [
        "01.0.0",
        "+1.0.0",
        "-1.0.0",
        "1.0.0.0",
        "1.0",
        "1..0",
        "1.0.0-rc1",
        " 1.0.0",
        "1.0.123456789012345678901234567890",
        "4294967296.0.0",
    ] {
        assert_eq!(Version::parse(bad), None, "{bad}");
        assert_eq!(
            parse_verified(manifest(bad, "0.0.0").as_bytes(), "0.1.0"),
            Err(ReadError::Malformed),
            "{bad}"
        );
    }
    assert_eq!(Version::parse("0.0.0"), Some(version("0.0.0")));
    assert_eq!(
        Version::parse("4294967295.10.0").map(|v| v.to_string()),
        Some("4294967295.10.0".to_owned())
    );
}

#[test]
fn min_reader_above_the_running_version_is_too_old_to_read() {
    assert_eq!(
        parse_verified(manifest("0.3.0", "0.2.0").as_bytes(), "0.1.9"),
        Err(ReadError::TooOldToRead)
    );
}

#[test]
fn an_equal_or_lower_version_is_up_to_date() {
    for newest in ["0.2.0", "0.1.9"] {
        assert_eq!(
            parse_verified(manifest(newest, "0.0.0").as_bytes(), "0.2.0"),
            Ok(Verdict::UpToDate)
        );
    }
}

#[test]
fn version_0_10_0_is_above_0_9_0() {
    assert!(version("0.10.0") > version("0.9.0"));
    assert!(matches!(
        parse_verified(manifest("0.10.0", "0.0.0").as_bytes(), "0.9.0"),
        Ok(Verdict::Newer { .. })
    ));
}

#[test]
fn a_running_dev_build_reads_its_own_release_and_sees_it_as_newer() {
    assert!(matches!(
        parse_verified(manifest("0.2.0", "0.2.0").as_bytes(), "0.2.0-dev"),
        Ok(Verdict::Newer { .. })
    ));
}

#[test]
fn a_running_0_0_0_cannot_read_a_file_with_min_reader_0_1_0() {
    assert_eq!(
        parse_verified(manifest("0.1.1", "0.1.0").as_bytes(), "0.0.0"),
        Err(ReadError::TooOldToRead)
    );
}

#[test]
fn a_released_date_of_another_shape_is_malformed() {
    for released in [
        "\"2026-1-08\"",
        "\"2026/12/08\"",
        "\"2026-12-08 \"",
        "2026-12-08",
        "1",
    ] {
        let text = format!(
            "format = 1\nversion = \"1.0.0\"\nreleased = {released}\nmin_reader = \"0.0.0\"\n"
        );
        assert_eq!(
            parse_verified(text.as_bytes(), "0.1.0"),
            Err(ReadError::Malformed),
            "{released}"
        );
    }
}

#[test]
fn unknown_keys_are_ignored() {
    let text = format!("{}later = \"anything\"\n", manifest("1.0.0", "0.0.0"));
    assert!(matches!(
        parse_verified(text.as_bytes(), "0.1.0"),
        Ok(Verdict::Newer { .. })
    ));
}

#[test]
fn the_fixture_constants_match_the_recorded_files() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/updater");
    for (file, bytes) in [
        ("garim-update.txt", GOOD),
        ("garim-update-other-key.txt", OTHER_KEY),
        ("garim-update-legacy.txt", LEGACY),
    ] {
        // A Windows checkout may hold the file with CRLF.
        let text = std::fs::read_to_string(dir.join(file))
            .unwrap()
            .replace("\r\n", "\n");
        assert_eq!(text.as_bytes(), bytes, "{file}");
    }
    let public = std::fs::read_to_string(dir.join("test.pub")).unwrap();
    assert_eq!(public.lines().nth(1), Some(TEST_KEY));
}

#[test]
fn a_running_version_with_build_metadata_reads_as_its_release() {
    let file = manifest("0.1.1", "0.1.0");
    assert!(matches!(
        parse_verified(file.as_bytes(), "0.1.0+build.5"),
        Ok(Verdict::Newer { .. })
    ));
    assert_eq!(
        parse_verified(file.as_bytes(), "0.1.1+abc"),
        Ok(Verdict::UpToDate)
    );
    // `+` comes first: `-y` after it is metadata, not a pre-release.
    assert_eq!(
        parse_verified(file.as_bytes(), "0.1.1+x-y"),
        Ok(Verdict::UpToDate)
    );
    assert!(matches!(
        parse_verified(file.as_bytes(), "0.1.1-dev+abc"),
        Ok(Verdict::Newer { .. })
    ));
}

#[test]
fn the_signed_fuzz_seed_is_the_good_fixture() {
    let seed = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz/seeds/update_manifest/signed");
    assert_eq!(std::fs::read(seed).unwrap(), GOOD);
}
