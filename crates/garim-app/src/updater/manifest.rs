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
/// the signature block is under 400 bytes, the four fields under 200.
pub(crate) const MAX_BODY: usize = 4096;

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
