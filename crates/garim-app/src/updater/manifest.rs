// SPDX-License-Identifier: GPL-3.0-or-later
//! The reader of `garim-update.txt`, ADR-0026's six steps in order.
//!
//! [`verify`] does steps 1 to 3 (the size bound, the split, the signature)
//! and returns only the signed bytes; [`parse_verified`] does steps 4 to 6 on
//! those bytes. The order rests on that split: nothing of the manifest is
//! parsed unless [`verify`] handed it over, and [`read`] is the one product
//! path that joins them. Pure: this file uses nothing from `crate::` and is
//! compiled by path into the fuzz target, which feeds arbitrary bytes to
//! both halves; neither may panic on any input.

use minisign_verify::{PublicKey, Signature};

use super::version::Version;

/// The largest body read; a longer one is refused. A bound from the format:
/// the signature block is under 400 bytes, the fields and the platform table
/// under 600.
pub(crate) const MAX_BODY: usize = 4096;

/// The largest signed size of the macOS file Garim will fetch: 256 MiB. A
/// larger one is told, never fetched.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "read by the update's install, which is not built")
)]
pub(crate) const MAX_PAYLOAD: u64 = 256 * 1024 * 1024;

/// The longest signed file name read, in bytes: one file name on macOS
/// holds 255 bytes, and the download writes the name with `.part` after it.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS sweeps its update directory")
)]
pub(crate) const MAX_FILE_NAME: usize = 250;

/// What a verified manifest offers a Mac with Apple silicon.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "read by the update's install, which is not built")
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Payload {
    /// No `[platforms.macos-arm64]` table: the version is told, nothing is fetched.
    None,
    /// The file to fetch, each field checked.
    File {
        /// The file's name as signed; it passed the name's rule.
        file: String,
        /// In bytes; above zero and at most [`MAX_PAYLOAD`].
        size: u64,
        /// 64 lower-case hexadecimal digits.
        sha256: String,
    },
    /// A well-formed table whose `size` is above [`MAX_PAYLOAD`]: told, not fetched.
    TooLarge,
}

/// Why a manifest's macOS table was not read.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "read by the update's install, which is not built")
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PayloadError {
    /// Not UTF-8 or not a TOML document (a duplicate key and an integer
    /// beyond 64 bits are refused by the parser as the whole document).
    NotToml,
    /// `platforms`, or `macos-arm64` in it, holds something that is not a table.
    NotATable,
    /// `file` is missing, not a string, or breaks its rule.
    File,
    /// `size` is missing, not an integer, or not above zero.
    Size,
    /// `sha256` is missing, not a string, or not 64 characters of `0-9a-f`.
    Sha256,
}

/// Why a body was not read. Each maps to one `FailureKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadError {
    TooLong,
    Malformed,
    Signature,
    Format,
    TooOldToRead,
}

/// What a verified manifest says about the running version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    UpToDate,
    Newer { version: Version, released: String },
}

/// Steps 1 to 6: `body` is verified with any of `keys`, then read against
/// the `running` version (`CARGO_PKG_VERSION`).
pub(crate) fn read(body: &[u8], keys: &[PublicKey], running: &str) -> Result<Verdict, ReadError> {
    parse_verified(verify(body, keys)?, running)
}

/// Steps 1 to 3: refuses a body over [`MAX_BODY`], splits it after the
/// fourth line feed, decodes the first four lines as a minisign signature
/// and verifies the rest with each key in `keys` (legacy signatures
/// refused). Returns the signed manifest's bytes, unparsed.
pub(crate) fn verify<'a>(body: &'a [u8], keys: &[PublicKey]) -> Result<&'a [u8], ReadError> {
    if body.len() > MAX_BODY {
        return Err(ReadError::TooLong);
    }
    let split = body
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == b'\n')
        .nth(3)
        .map(|(at, _)| at + 1)
        .ok_or(ReadError::Malformed)?;
    let (signature, manifest) = body.split_at(split);
    let signature = std::str::from_utf8(signature)
        .ok()
        .and_then(|lines| Signature::decode(lines).ok())
        .ok_or(ReadError::Signature)?;
    keys.iter()
        .any(|key| key.verify(manifest, &signature, false).is_ok())
        .then_some(manifest)
        .ok_or(ReadError::Signature)
}

/// Steps 4 to 6 on bytes [`verify`] returned: a TOML table (unknown keys
/// ignored) with `format` the integer 1, `version` and `min_reader` as
/// [`Version`]s, and `released` a `YYYY-MM-DD` string. A running
/// `x.y.z-anything` counts as `x.y.z` against `min_reader` and as below
/// `x.y.z` against `version`; build metadata `+…` is dropped first.
pub(crate) fn parse_verified(manifest: &[u8], running: &str) -> Result<Verdict, ReadError> {
    let text = std::str::from_utf8(manifest).map_err(|_| ReadError::Malformed)?;
    let table: toml::Table = text.parse().map_err(|_| ReadError::Malformed)?;
    if !matches!(table.get("format"), Some(toml::Value::Integer(1))) {
        return Err(ReadError::Format);
    }
    let version = version_field(&table, "version")?;
    let min_reader = version_field(&table, "min_reader")?;
    let released = match table.get("released") {
        Some(toml::Value::String(date)) if is_date(date) => date.clone(),
        _ => return Err(ReadError::Malformed),
    };
    // Build metadata (`+…`) has no bearing on the order (SemVer 2.0.0, item 10).
    let running = running
        .split_once('+')
        .map_or(running, |(version, _)| version);
    let (release, pre_release) = match running.split_once('-') {
        Some((release, _)) => (release, true),
        None => (running, false),
    };
    let release = Version::parse(release).ok_or(ReadError::Malformed)?;
    if release < min_reader {
        return Err(ReadError::TooOldToRead);
    }
    if version > release || (version == release && pre_release) {
        Ok(Verdict::Newer { version, released })
    } else {
        Ok(Verdict::UpToDate)
    }
}

/// Reads `[platforms.macos-arm64]` from bytes [`verify`] returned; product
/// code hands it nothing else, since the table names the file to fetch.
///
/// `Ok(Payload::None)` when there is no such table (or no `platforms`);
/// `Ok(Payload::File)` when `file` is at most [`MAX_FILE_NAME`] bytes of
/// ASCII letters, digits, `.`, `_` and `-` ending in `.zip`, `size` an
/// integer above zero and at most [`MAX_PAYLOAD`], and `sha256` 64
/// characters of `0-9a-f`; `Ok(Payload::TooLarge)` when all three are
/// well-formed and `size` is above the ceiling. The keys are checked in the
/// order `file`, `size`, `sha256` and the first failure is returned; the
/// ceiling is compared last. Other tables under `platforms` and unknown keys
/// in the table are ignored. Never panics, on any input.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "read by the update's install, which is not built")
)]
pub(crate) fn macos_payload(verified: &[u8]) -> Result<Payload, PayloadError> {
    let text = std::str::from_utf8(verified).map_err(|_| PayloadError::NotToml)?;
    let table: toml::Table = text.parse().map_err(|_| PayloadError::NotToml)?;
    let platforms = match table.get("platforms") {
        None => return Ok(Payload::None),
        Some(toml::Value::Table(platforms)) => platforms,
        Some(_) => return Err(PayloadError::NotATable),
    };
    let mac = match platforms.get("macos-arm64") {
        None => return Ok(Payload::None),
        Some(toml::Value::Table(mac)) => mac,
        Some(_) => return Err(PayloadError::NotATable),
    };
    let file = match mac.get("file") {
        Some(toml::Value::String(name)) if is_file_name(name) => name,
        _ => return Err(PayloadError::File),
    };
    let size = match mac.get("size") {
        Some(toml::Value::Integer(size)) if *size > 0 => {
            u64::try_from(*size).map_err(|_| PayloadError::Size)?
        }
        _ => return Err(PayloadError::Size),
    };
    let sha256 = match mac.get("sha256") {
        Some(toml::Value::String(hash)) if is_sha256(hash) => hash,
        _ => return Err(PayloadError::Sha256),
    };
    if size > MAX_PAYLOAD {
        Ok(Payload::TooLarge)
    } else {
        Ok(Payload::File {
            file: file.clone(),
            size,
            sha256: sha256.clone(),
        })
    }
}

/// At most [`MAX_FILE_NAME`] bytes of ASCII letters, digits, `.`, `_` and
/// `-`, ending in `.zip`: a name that cannot leave the update directory or
/// meet one of its entries.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS sweeps its update directory")
)]
pub(crate) fn is_file_name(name: &str) -> bool {
    name.len() <= MAX_FILE_NAME
        && name.ends_with(".zip")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// 64 lower-case hexadecimal digits.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "read by the update's install, which is not built")
)]
pub(super) fn is_sha256(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn version_field(table: &toml::Table, key: &str) -> Result<Version, ReadError> {
    match table.get(key) {
        Some(toml::Value::String(text)) => Version::parse(text).ok_or(ReadError::Malformed),
        _ => Err(ReadError::Malformed),
    }
}

/// Ten ASCII bytes, `-` at 4 and 7 and digits elsewhere; not checked as a
/// calendar date (it is shown as written).
fn is_date(text: &str) -> bool {
    text.len() == 10
        && text.bytes().enumerate().all(|(at, b)| match at {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
}
