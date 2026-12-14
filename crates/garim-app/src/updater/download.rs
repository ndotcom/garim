// SPDX-License-Identifier: GPL-3.0-or-later
//! The download of a newer version's signed file (ADR-0029): one GET of
//! the release's address, redirects followed only under the check's host
//! rule, no more bytes written than the signed size, written to
//! `<name>.part` in the update directory and renamed to `<name>` only once
//! its length and SHA-256 are the signed ones.
//!
//! Invariants: the inputs are checked again before anything is asked or
//! created, since a name and a version become an address and a path here;
//! at most `size` bytes are ever on disk; the final name exists only for
//! verified bytes; after any error but [`DownloadError::Directory`] no file
//! of the call is left. Nothing here is logged: the caller logs the error's
//! kind, never a path, which holds the user's name.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use sha2::{Digest, Sha256};

use super::manifest::{MAX_PAYLOAD, is_file_name, is_sha256};
use super::{FailureKind, GetBody, MAX_REDIRECTS, Opened, Version, fetch, redirect};
use crate::platform;

/// The size of one read of the body.
const CHUNK: usize = 64 * 1024;

/// What to fetch: a newer version's signed file.
pub(crate) struct Wanted<'a> {
    /// The release the file belongs to; it names the release's address.
    pub(crate) version: Version,
    /// The file's name as `manifest::Payload::File` holds it, already checked.
    pub(crate) file: &'a str,
    /// The signed size in bytes, above zero and at most `MAX_PAYLOAD`.
    pub(crate) size: u64,
    /// The signed SHA-256, 64 lower-case hexadecimal digits.
    pub(crate) sha256: &'a str,
}

/// Why a download gave no file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DownloadError {
    /// The request failed (no connection, TLS, the deadline, a status, a redirect).
    Fetch(FailureKind),
    /// The server declared a length other than the signed size.
    Length,
    /// More bytes came than the signed size.
    TooLong,
    /// The body ended before the signed size, with no error from the connection.
    Short,
    /// The bytes' SHA-256 is not the signed one.
    Hash,
    /// The update directory is not a private directory of the user's.
    Directory,
    /// `Wanted` does not hold a signed file's name, size and hash.
    Wanted,
    /// A file could not be created, written, synced or renamed.
    File,
}

impl DownloadError {
    /// Whether the SERVER'S FILE is wrong for this version (so the caller
    /// does not fetch this version again in this run), as against a
    /// failure that another attempt may not meet (`Wanted` is neither: it
    /// is a caller's bug).
    pub(crate) fn wrong_file(self) -> bool {
        matches!(self, Self::Length | Self::TooLong | Self::Hash)
    }
}

/// Fetches `wanted` into `dir` and returns the finished file's path,
/// `dir/<file>`, replacing a file of that name only with verified bytes.
/// One attempt. On the clock `now`, `deadline` bounds every request (each
/// gets what is left of it) and every further read of the body; the read
/// that ends a body is bounded by the request's own timeout, and a body
/// whose bytes have all arrived is checked and kept even when the deadline
/// passed while it was written.
///
/// `dir` and its parent are made when missing (the parent's parent must
/// exist) and must be real, private directories of the user's
/// (`platform::check_private_dir`). On any error no byte of the update is
/// left anywhere, provided the removal of `<file>.part` succeeds (it is
/// best effort, and its failure is not reported). After any error but
/// [`DownloadError::Directory`] no file of this call is left either; after
/// that one an EMPTY `<file>.part`, and
/// the empty directories made for it, may remain where `dir` or its parent
/// pointed, since nothing is removed by a path that may have been swapped. An
/// existing `<file>.part` is never touched: the call fails with
/// [`DownloadError::File`].
pub(crate) fn download(
    dir: &Path,
    wanted: &Wanted<'_>,
    get: &mut dyn GetBody,
    deadline: Instant,
    now: &dyn Fn() -> Instant,
) -> Result<PathBuf, DownloadError> {
    check_wanted(wanted)?;
    let mut opened = respond(wanted, get, deadline, now)?;
    if opened.length.is_some_and(|length| length != wanted.size) {
        return Err(DownloadError::Length);
    }
    let part = dir.join(format!("{}.part", wanted.file));
    let out = place(dir, &part)?;
    let finished = receive(&mut *opened.body, out, wanted, deadline, now)
        .and_then(|out| finish(out, &part, &dir.join(wanted.file)));
    if finished.is_err() {
        // The check tied `part` to the file this call made.
        let _ = fs::remove_file(&part);
    }
    finished
}

/// Step 0: `manifest`'s own rules, again, before anything is asked or made.
fn check_wanted(wanted: &Wanted<'_>) -> Result<(), DownloadError> {
    let size = 0 < wanted.size && wanted.size <= MAX_PAYLOAD;
    if is_file_name(wanted.file) && is_sha256(wanted.sha256) && size {
        Ok(())
    } else {
        Err(DownloadError::Wanted)
    }
}

/// Steps 1 and 2: the release's address, then at most `MAX_REDIRECTS`
/// redirects under the check's host rule, to a 200.
fn respond(
    wanted: &Wanted<'_>,
    get: &mut dyn GetBody,
    deadline: Instant,
    now: &dyn Fn() -> Instant,
) -> Result<Opened, DownloadError> {
    let refused = |()| DownloadError::Fetch(FailureKind::Redirect);
    let address = format!(
        "https://github.com/ndotcom/garim/releases/download/v{}/{}",
        wanted.version, wanted.file
    );
    let mut uri = redirect::next_uri(&address).map_err(refused)?;
    for _ in 0..=MAX_REDIRECTS {
        let remaining = deadline
            .checked_duration_since(now())
            .filter(|left| !left.is_zero())
            .ok_or(DownloadError::Fetch(FailureKind::Timeout))?;
        let opened = get.open(&uri, remaining).map_err(DownloadError::Fetch)?;
        match (opened.status, opened.location) {
            (200, location) => return Ok(Opened { location, ..opened }),
            (301 | 302 | 303 | 307 | 308, Some(location)) => {
                uri = redirect::next_uri(&location).map_err(refused)?;
            }
            _ => return Err(DownloadError::Fetch(FailureKind::Status)),
        }
    }
    Err(DownloadError::Fetch(FailureKind::Redirect))
}

/// Step 4: the directory, the `.part` made exclusively, then the check
/// against the open file.
fn place(dir: &Path, part: &Path) -> Result<File, DownloadError> {
    platform::make_private_dir(dir).map_err(|_| DownloadError::Directory)?;
    let out = platform::create_private_file(part).map_err(|_| DownloadError::File)?;
    platform::check_private_dir(dir, part, &out).map_err(|_| DownloadError::Directory)?;
    Ok(out)
}

/// Steps 5 and 6: the body into `out`, never past the signed size, and its
/// hash compared. A chunk is checked against the size BEFORE it is written,
/// so what is on disk never exceeds it.
fn receive(
    body: &mut dyn Read,
    mut out: File,
    wanted: &Wanted<'_>,
    deadline: Instant,
    now: &dyn Fn() -> Instant,
) -> Result<File, DownloadError> {
    let mut buffer = vec![0u8; CHUNK];
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    // The deadline is checked before reading again, after an `Interrupted`
    // and after a read that gave bytes: a reader that answers `Interrupted`
    // forever, or a body that trickles past it, ends there. The read that
    // ends the body is not checked, so a body whose bytes have all arrived
    // goes on to the length and hash checks whatever the clock says.
    let timed_out = || now() >= deadline;
    loop {
        let read = match body.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => {
                if timed_out() {
                    return Err(DownloadError::Fetch(FailureKind::Timeout));
                }
                continue;
            }
            Err(error) => return Err(DownloadError::Fetch(fetch::body_error_kind(&error))),
        };
        if timed_out() {
            return Err(DownloadError::Fetch(FailureKind::Timeout));
        }
        // A reader that claims more bytes than the buffer holds is a fault
        // on this side, not a wrong file from the server.
        let chunk = buffer.get(..read).ok_or(DownloadError::File)?;
        written = u64::try_from(read)
            .ok()
            .and_then(|read| written.checked_add(read))
            .filter(|total| *total <= wanted.size)
            .ok_or(DownloadError::TooLong)?;
        hasher.update(chunk);
        out.write_all(chunk).map_err(|_| DownloadError::File)?;
    }
    if written < wanted.size {
        return Err(DownloadError::Short);
    }
    if hex(&hasher.finalize()) != wanted.sha256 {
        return Err(DownloadError::Hash);
    }
    Ok(out)
}

/// Step 7: synced to disk, closed, then renamed over any older file.
fn finish(out: File, part: &Path, target: &Path) -> Result<PathBuf, DownloadError> {
    out.sync_all().map_err(|_| DownloadError::File)?;
    drop(out);
    fs::rename(part, target).map_err(|_| DownloadError::File)?;
    Ok(target.to_path_buf())
}

/// Whether the file at `path` has the SHA-256 `sha256_hex`, 64 lower-case
/// hexadecimal digits (an upper-case spelling never matches): the file is
/// read in pieces of [`CHUNK`] bytes, so its size costs no memory. Fails
/// when the file cannot be opened or read. Writes and logs nothing.
pub(crate) fn file_matches(path: &Path, sha256_hex: &str) -> std::io::Result<bool> {
    let mut file = File::open(path)?;
    let mut buffer = vec![0u8; CHUNK];
    let mut hasher = Sha256::new();
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.update(buffer.get(..read).unwrap_or_default()),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(hex(&hasher.finalize()) == sha256_hex)
}

/// Lower-case hexadecimal, two digits a byte.
fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}
