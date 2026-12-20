// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's own picture picked in the window (ADR-0030): the reading of
//! the picked file off the window's thread, and its landing in the slot.
//!
//! The picked path lives only in the panel's answer and the reading
//! thread's stack: it is never stored, logged, put in a span or a panic
//! message. A log line names a refusal's kind only.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, mpsc};

use garim_render::OwnPick;

use super::{Spawn, Wake};
use crate::artwork::{OwnCovers, OwnPicture};
use crate::own_cover::{self, Refused, Square};
use crate::view_model::OwnFailure;

/// How a picked file is read: [`read_own`] in the product, a test's script
/// otherwise.
pub(super) type ReadOwn = Arc<dyn Fn(&Path) -> Result<(Square, OwnPicture), Refused> + Send + Sync>;

/// One reading thread's result: its number and how it ended.
pub(super) type Landed = (u64, Result<OwnPick, OwnFailure>);

/// What a reading thread needs besides its number and path.
pub(super) struct Reading {
    pub(super) newest: Arc<Mutex<u64>>,
    /// The settings' directory, where the copy is kept; `None` keeps none.
    pub(super) dir: Option<PathBuf>,
    pub(super) own: OwnCovers,
    pub(super) read: ReadOwn,
    pub(super) results: mpsc::Sender<Landed>,
    pub(super) wake: Wake,
}

/// Starts, through `spawn`, the thread that reads `path` as pick `n` and
/// lands it ([`land`]). A thread that cannot start is `Unreadable` at once,
/// after one warning naming the error's kind.
pub(super) fn start_read(reading: Reading, n: u64, path: PathBuf, spawn: Spawn) {
    let (results, wake) = (reading.results.clone(), Arc::clone(&reading.wake));
    if let Err(error) = spawn(Box::new(move || read_and_land(reading, n, &path))) {
        let kind = error.kind();
        tracing::warn!(?kind, "the picked picture's reading thread could not start");
        let _ = results.send((n, Err(OwnFailure::Refused(Refused::Unreadable))));
        wake();
    }
}

/// The reading thread: read (outside the lock, so a read that never
/// returns parks only this thread), then [`land`], then one result with a
/// wake. A read superseded by a later act on the row sends nothing.
fn read_and_land(reading: Reading, n: u64, path: &Path) {
    let mut guard = Unwound {
        n,
        results: reading.results.clone(),
        wake: Arc::clone(&reading.wake),
        armed: true,
    };
    let outcome = match (reading.read)(path) {
        Err(kind) => Some(Err(OwnFailure::Refused(kind))),
        Ok((square, picture)) => {
            let dir = reading.dir.as_deref();
            let landed = land(
                &reading.newest,
                n,
                dir,
                &square,
                picture,
                own_cover::save,
                |picture| reading.own.install(picture),
            );
            landed.map(|landed| landed.map_err(not_kept))
        }
    };
    guard.armed = false;
    if let Some(outcome) = outcome
        && reading.results.send((n, outcome)).is_ok()
    {
        (reading.wake)();
    }
}

/// A landing's error, after one warning naming its kind.
fn not_kept(error: io::Error) -> OwnFailure {
    let kind = error.kind();
    tracing::warn!(?kind, "the picked picture could not be kept");
    OwnFailure::NotKept
}

/// Held by a reading thread: dropped in an unwind (a panic in the read or
/// the landing), it sends that pick as `Unreadable` with a wake, so the
/// window stays usable. Disarmed on a normal return.
struct Unwound {
    n: u64,
    results: mpsc::Sender<Landed>,
    wake: Wake,
    armed: bool,
}

impl Drop for Unwound {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        tracing::warn!("the picked picture's reading thread failed");
        let failed = Err(OwnFailure::Refused(Refused::Unreadable));
        if self.results.send((self.n, failed)).is_ok() {
            (self.wake)();
        }
    }
}

/// Reads the picture at the picked `path` ([`read_own_with`] with
/// `own_cover::read`): the product's reader of the window's seam.
pub(super) fn read_own(path: &Path) -> Result<(Square, OwnPicture), Refused> {
    read_own_with(path, own_cover::read)
}

/// Reads the picture at `path` with `read`: anything but a regular file
/// is refused as `NotAPicture` without being opened (a FIFO's open would
/// wait for ever); a failed look or open is `Unreadable`; then `read`
/// (which warns of its own refusals); then the picture made ready, `Empty`
/// when it draws nothing. One warning, naming the kind only, for each
/// refusal `read` did not see itself.
fn read_own_with(
    path: &Path,
    read: impl FnOnce(File) -> Result<Square, Refused>,
) -> Result<(Square, OwnPicture), Refused> {
    match fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err(refused(Refused::NotAPicture)),
        Err(_) => return Err(refused(Refused::Unreadable)),
    }
    let file = File::open(path).map_err(|_| refused(Refused::Unreadable))?;
    let square = read(file)?;
    let picture = OwnPicture::new(&square).ok_or_else(|| refused(Refused::Empty))?;
    Ok((square, picture))
}

/// `kind`, after one warning that names it.
fn refused(kind: Refused) -> Refused {
    tracing::warn!(?kind, "the picked picture was not taken");
    kind
}

/// Lands a read picture: under `newest`'s lock, while `n` is still the
/// newest pick, `save`s `square` into `dir` and then `install`s `picture`.
/// The product passes `own_cover::save` and the slot's install; the two
/// are parameters so that a test can look from inside each that the lock
/// is held. The check, the save and the install run under that one lock,
/// which every later act on the row takes to bump the number, so an older
/// read can never save or install after a newer act, and a removal cannot
/// come between the save and the install and see its picture come back.
///
/// `None` when `n` is no longer the newest (nothing saved or installed).
/// `Some(Err)` when there is no settings directory or the save fails:
/// nothing is installed and the old copy stays.
pub(super) fn land(
    newest: &Mutex<u64>,
    n: u64,
    dir: Option<&Path>,
    square: &Square,
    picture: OwnPicture,
    save: impl FnOnce(&Path, &Square) -> io::Result<()>,
    install: impl FnOnce(OwnPicture) -> OwnPick,
) -> Option<io::Result<OwnPick>> {
    let current = newest.lock().unwrap_or_else(PoisonError::into_inner);
    if *current != n {
        return None;
    }
    let Some(dir) = dir else {
        return Some(Err(io::ErrorKind::NotFound.into()));
    };
    if let Err(error) = save(dir, square) {
        return Some(Err(error));
    }
    let pick = install(picture);
    drop(current);
    Some(Ok(pick))
}

#[cfg(test)]
mod tests;
