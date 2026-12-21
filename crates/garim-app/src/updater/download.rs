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
//! verified bytes; after any error but [`DownloadError::Directory`] and
//! [`DownloadError::Stopped`] no file of the call is left; once
//! [`Stop::stop`] has returned, the call creates, renames and removes
//! nothing more, since the update directory may then be a successor's
//! (ADR-0029: a download is stopped before a restart releases the lock).
//! Nothing here is logged but a caller's bug ([`download_update`]): the
//! caller logs the error's kind, never a path, which holds the user's name.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Seek as _, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::manifest::{MAX_PAYLOAD, Payload, Target, is_file_name, is_sha256};
use super::setup::Ended as SetupEnded;
use super::{FailureKind, Found, GetBody, MAX_REDIRECTS, Opened, Version, fetch, redirect};
use crate::platform::{self, OpenHeld};

/// The size of one read of the body.
const CHUNK: usize = 64 * 1024;

/// The total deadline of one download (ADR-0029 asks for one and names no
/// number): about 30 MB in it is a floor of about 25 kB/s. A stall is ended
/// sooner, by the client's bound on one read (`fetch::STALL_BOUND`).
pub(crate) const DOWNLOAD_DEADLINE: Duration = Duration::from_secs(20 * 60);

/// Ends a download's use of its directory. Cloned to the job's thread.
#[derive(Clone)]
pub(crate) struct Stop(Arc<Mutex<bool>>);

impl Stop {
    pub(crate) fn new() -> Stop {
        Stop(Arc::new(Mutex::new(false)))
    }

    /// After this returns, the download holding a clone creates, renames and
    /// removes nothing more. Waits for at most one such step in flight; never
    /// for the network; joins nothing. A chunk already read may still be
    /// written to the open `<file>.part` (the write is not under the lock);
    /// if a successor has removed and made that name again meanwhile, the
    /// old handle points at the unlinked file, not at the successor's.
    pub(crate) fn stop(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
    }

    /// For tests: whether [`Stop::stop`] was called.
    #[cfg(test)]
    pub(crate) fn stopped(&self) -> bool {
        self.is_set()
    }

    /// For tests: whether a step is being made under the lock right now
    /// (the lock is held, by this thread or another).
    #[cfg(test)]
    pub(crate) fn held_now(&self) -> bool {
        matches!(self.0.try_lock(), Err(std::sync::TryLockError::WouldBlock))
    }

    /// Whether it was stopped. A poisoned lock (a step panicked) reads as
    /// stopped.
    fn is_set(&self) -> bool {
        self.0.lock().map_or(true, |stopped| *stopped)
    }

    /// `step`, made while the lock is held, unless it was stopped (`None`).
    fn unless_stopped<T>(&self, step: impl FnOnce() -> T) -> Option<T> {
        let stopped = self.0.lock().ok()?;
        if *stopped {
            return None;
        }
        let made = step();
        drop(stopped);
        Some(made)
    }
}

/// The found version's file: what a download asks for and what a refusal
/// is keyed by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UpdateFile {
    pub(crate) version: Version,
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
    /// The target whose table named the file; its name rule is checked
    /// again before the download.
    pub(crate) target: Target,
}

/// `None` when the found version has no file for this build's target.
pub(crate) fn update_file(found: &Found) -> Option<UpdateFile> {
    match (&found.file, found.target) {
        (Ok(Payload::File { file, size, sha256 }), Some(target)) => Some(UpdateFile {
            version: found.version,
            name: file.clone(),
            size: *size,
            sha256: sha256.clone(),
            target,
        }),
        _ => None,
    }
}

/// One attempt at `file` into `dir`, on the calling thread; the deadline,
/// [`DOWNLOAD_DEADLINE`], counts from `now()`. Logs at error level when the
/// file's own values are refused (`Wanted`: they came from a signed
/// manifest, so that is a bug).
pub(crate) fn download_update(
    dir: &Path,
    file: &UpdateFile,
    get: &mut dyn GetBody,
    now: &dyn Fn() -> Instant,
    stop: &Stop,
) -> Result<PathBuf, DownloadError> {
    let wanted = Wanted {
        version: file.version,
        file: &file.name,
        size: file.size,
        sha256: &file.sha256,
        target: file.target,
    };
    let result = download(dir, &wanted, get, now() + DOWNLOAD_DEADLINE, now, stop);
    if result == Err(DownloadError::Wanted) {
        tracing::error!("the update's signed file values were refused by the download");
    }
    result
}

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
    /// The target whose name rule `file` must pass.
    pub(crate) target: Target,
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
    /// [`Stop::stop`] was called; a `<file>.part` may remain.
    Stopped,
}

impl DownloadError {
    /// Whether the SERVER'S FILE is wrong for this version (so the caller
    /// does not fetch this version again in this run), as against a
    /// failure that another attempt may not meet (`Wanted` is neither: it
    /// is a caller's bug).
    pub(crate) fn wrong_file(self) -> bool {
        matches!(self, Self::Length | Self::TooLong | Self::Hash)
    }

    /// The file is not to be fetched again in this run: [`Self::wrong_file`],
    /// or `Wanted`, whose values will not change in the run either.
    pub(crate) fn refuses_file(&self) -> bool {
        self.wrong_file() || *self == Self::Wanted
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
/// [`DownloadError::Directory`] and [`DownloadError::Stopped`] no file of
/// this call is left either; after the first an EMPTY `<file>.part`, and
/// the empty directories made for it, may remain where `dir` or its parent
/// pointed, since nothing is removed by a path that may have been swapped;
/// after a stop `<file>.part` may remain (the next start's sweep removes
/// it). An existing `<file>.part` is never touched: the call fails with
/// [`DownloadError::File`].
///
/// `stop` is read where the deadline is read; the creation of `<file>.part`,
/// the rename and the removal after an error are made under its lock and
/// skipped once it is set (a skipped creation or rename ends the call as
/// `Stopped`; a skipped removal leaves `<file>.part`).
pub(crate) fn download(
    dir: &Path,
    wanted: &Wanted<'_>,
    get: &mut dyn GetBody,
    deadline: Instant,
    now: &dyn Fn() -> Instant,
    stop: &Stop,
) -> Result<PathBuf, DownloadError> {
    check_wanted(wanted)?;
    let mut opened = respond(wanted, get, deadline, now, stop)?;
    if opened.length.is_some_and(|length| length != wanted.size) {
        return Err(DownloadError::Length);
    }
    let part = dir.join(format!("{}.part", wanted.file));
    let out = stop
        .unless_stopped(|| place(dir, &part))
        .ok_or(DownloadError::Stopped)??;
    let finished = receive(&mut *opened.body, out, wanted, deadline, now, stop)
        .and_then(|out| finish(out, &part, &dir.join(wanted.file), stop));
    if finished.is_err() {
        // The check tied `part` to the file this call made.
        let _ = stop.unless_stopped(|| fs::remove_file(&part));
    }
    finished
}

/// Step 0: `manifest`'s own rules, again, before anything is asked or made.
fn check_wanted(wanted: &Wanted<'_>) -> Result<(), DownloadError> {
    let size = 0 < wanted.size && wanted.size <= MAX_PAYLOAD;
    if is_file_name(wanted.file, wanted.target) && is_sha256(wanted.sha256) && size {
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
    stop: &Stop,
) -> Result<Opened, DownloadError> {
    let refused = |()| DownloadError::Fetch(FailureKind::Redirect);
    let address = format!(
        "https://github.com/ndotcom/garim/releases/download/v{}/{}",
        wanted.version, wanted.file
    );
    let mut uri = redirect::next_uri(&address).map_err(refused)?;
    for _ in 0..=MAX_REDIRECTS {
        if stop.is_set() {
            return Err(DownloadError::Stopped);
        }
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
    stop: &Stop,
) -> Result<File, DownloadError> {
    let mut buffer = vec![0u8; CHUNK];
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    // The stop and the deadline are checked before reading again, after an
    // `Interrupted` and after a read that gave bytes: a reader that answers
    // `Interrupted` forever, or a body that trickles past it, ends there.
    // The read that ends the body is not checked, so a body whose bytes have
    // all arrived goes on to the length and hash checks whatever the clock
    // says (the rename's lock still answers a stop).
    let ended = || {
        if stop.is_set() {
            Err(DownloadError::Stopped)
        } else if now() >= deadline {
            Err(DownloadError::Fetch(FailureKind::Timeout))
        } else {
            Ok(())
        }
    };
    loop {
        let read = match body.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => {
                ended()?;
                continue;
            }
            Err(error) => return Err(DownloadError::Fetch(fetch::body_error_kind(&error))),
        };
        ended()?;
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

/// Step 7: synced to disk, closed, then renamed over any older file. The
/// sync is made outside the stop's lock: it can be slow and changes no name.
fn finish(out: File, part: &Path, target: &Path, stop: &Stop) -> Result<PathBuf, DownloadError> {
    out.sync_all().map_err(|_| DownloadError::File)?;
    drop(out);
    stop.unless_stopped(|| fs::rename(part, target))
        .ok_or(DownloadError::Stopped)?
        .map_err(|_| DownloadError::File)?;
    Ok(target.to_path_buf())
}

/// Whether the file at `path` has the SHA-256 `sha256_hex`, 64 lower-case
/// hexadecimal digits (an upper-case spelling never matches): the file is
/// read in pieces of [`CHUNK`] bytes, so its size costs no memory. Fails
/// when the file cannot be opened or read. Writes and logs nothing.
pub(crate) fn file_matches(path: &Path, sha256_hex: &str) -> std::io::Result<bool> {
    open_file_matches(&mut File::open(path)?, sha256_hex)
}

/// [`file_matches`] through a handle the caller holds, read from the
/// file's start wherever the handle stands: the second hash before Setup
/// starts reads the very bytes the held handle keeps from change. Fails
/// when the handle cannot be moved or read.
pub(crate) fn open_file_matches(file: &mut File, sha256_hex: &str) -> std::io::Result<bool> {
    file.seek(std::io::SeekFrom::Start(0))?;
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

/// How a started Setup is waited for: its exit code, `None` when it has
/// none.
pub(crate) type SetupWait = Box<dyn FnOnce() -> std::io::Result<Option<i32>> + Send>;

/// The Setup thread's work on the downloaded Setup at `path` with the
/// record `file`, the twin of [`download_update`]: `open` opens the file
/// held (no other program may change it while the handle lives), its bytes
/// are hashed through that handle against the record, and `start` starts
/// Setup with the held handle; then the thread waits for it. Every system
/// call comes in as `open` and `start` (`platform`'s, in the product).
///
/// The open: [`OpenHeld::Busy`] (another program has the file open, a
/// sharing or lock violation on Windows) is `StartFailed` with the file
/// kept, since a later press may find it free. [`OpenHeld::Gone`] and
/// [`OpenHeld::Other`] (an error a later press would meet again, such as
/// access denied) are `Changed`, the file removed if it can be. Then
/// `Changed` when the file cannot be read through the handle or is not the
/// record's (removed, best effort, after the handle is dropped);
/// `StartFailed` when Setup cannot be started; `Exited` with Setup's code
/// (`None` when the wait failed). `None` when `stop` was set: from then on
/// nothing is started, removed or reported, since the window is quitting.
/// The start is made inside the stop's lock, so a stop that returned has
/// either seen it made or kept it from being made. Logs nothing.
pub(crate) fn setup_job(
    path: &Path,
    file: &UpdateFile,
    open: &dyn Fn(&Path) -> Result<File, OpenHeld>,
    start: &dyn Fn(&File, &Path) -> std::io::Result<SetupWait>,
    stop: &Stop,
) -> Option<SetupEnded> {
    let held = match open(path) {
        Ok(mut held) => {
            let same = open_file_matches(&mut held, &file.sha256).unwrap_or(false);
            same.then_some(held)
        }
        Err(OpenHeld::Busy) => return Some(SetupEnded::StartFailed),
        Err(OpenHeld::Gone | OpenHeld::Other) => None,
    };
    let Some(held) = held else {
        // The handle, if any, is closed above: a held file cannot be
        // removed on Windows.
        // Best effort: a removal that fails leaves a file the next sweep
        // removes; a stop set meanwhile reports nothing.
        let _removed = stop.unless_stopped(|| fs::remove_file(path))?;
        return Some(SetupEnded::Changed);
    };
    let started = stop.unless_stopped(|| start(&held, path))?;
    let Ok(wait) = started else {
        return Some(SetupEnded::StartFailed);
    };
    let code = wait().unwrap_or(None);
    drop(held);
    Some(SetupEnded::Exited(code))
}

/// Lower-case hexadecimal, two digits a byte.
fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}
