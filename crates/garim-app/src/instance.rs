// SPDX-License-Identifier: GPL-3.0-or-later
//! The one-instance lock: one Garim runs per user (ADR-0012, rule 2).
//!
//! A window start takes an exclusive lock on the empty file `garim.lock`
//! in the local configuration directory, beside the settings file, and
//! holds it until the window has closed and `start::run` returns (a
//! process that ends earlier releases it with the file handle), except
//! while a Garim that restarts itself has released it for its successor.
//! A start
//! by a camera reader takes the same lock and drops it before it ends.
//! The file carries nothing and nothing is read from it or written to it
//! (ADR-0010's row for this lock); no path is logged, only an error kind.
//!
//! The file lives beside the settings, as Firefox keeps its lock in the
//! profile directory (`toolkit/profile/nsProfileLock.cpp`) and qBittorrent
//! in its configuration directory, so Garim writes to one place only.
//!
//! When the lock cannot be tried (no configuration directory, the file
//! cannot be made or opened, the file system does not support the lock),
//! the start fails closed with its own reason, as Firefox and
//! LinuxBroadcast (`crates/app/src/lock.rs`) do, unlike qBittorrent, which
//! reads any lock error as another instance.
//!
//! A lock found held is tried again for three and a half seconds
//! ([`ATTEMPTS`] x [`PAUSE`]), since a Garim that is quitting may still
//! hold it: its quit waits for the loop to stop, up to the window's exit
//! wait (three seconds), and the retries outlast that by half a second, so
//! "quit, then start again at once" still gets the lock. Firefox waits five
//! seconds for a closing old process; Garim waits less, since "held" is
//! also the ordinary case of a user starting Garim again while it runs,
//! who learns so only after the retries. Microsoft documents no limit for
//! how late a dead process's lock is released (`LockFileEx`), so a later
//! release reads as held and the user starts Garim again.
//!
//! Anything that clears Garim's configuration directory must leave
//! `garim.lock` alone while Garim runs: on Unix a deleted file would let a
//! second Garim lock a new one. Every way of starting Garim's loop takes
//! this lock: the window start and a start by a reader (ADR-0012 rule 2)
//! both take it, and a reader's start builds no loop yet. A start that may
//! not feed the camera (`garim_vcam::may_feed`) never tries the lock
//! ([`Refusal::BelowMedium`], ADR-0021). Known limit: a
//! lock file left read-only refuses the start, since the file is opened
//! for writing so it can be created.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

/// The lock file's name inside the configuration directory.
const FILE_NAME: &str = "garim.lock";

/// How many times [`acquire`] tries a held lock before it says [`Refusal::Held`].
pub const ATTEMPTS: u32 = 70;

/// The pause `main` makes between two attempts: with [`ATTEMPTS`], three
/// and a half seconds, the window's exit wait and half a second more.
pub const PAUSE: Duration = Duration::from_millis(50);

/// Holds the one-instance lock. `start::run` holds it until the window
/// has closed and `run` returns; it ends when this is dropped, or earlier
/// if the process ends (the system releases it with the file handle, also
/// on an exit that skips `Drop`), or while [`InstanceLock::release`] has
/// let it go.
#[derive(Debug)]
pub struct InstanceLock {
    file: File,
    /// Whether this handle holds the lock now. Kept because Windows
    /// refuses to unlock a file that is not locked, and refuses to lock
    /// again through the handle that holds it.
    held: bool,
}

impl InstanceLock {
    /// Lets the lock go while keeping the file open, so that a successor
    /// can take it. Releasing a lock already released does nothing.
    ///
    /// # Errors
    ///
    /// The system's error when the file cannot be unlocked. After an
    /// `Err` the lock's state is not known to this value (it goes on
    /// counting it as held); a caller that gets `Err` must not start a
    /// successor.
    pub fn release(&mut self) -> std::io::Result<()> {
        if self.held {
            self.file.unlock()?;
            self.held = false;
        }
        Ok(())
    }

    /// Tries once, without a pause, to take the lock again through the
    /// same open file. `Ok` also when this handle already holds it.
    ///
    /// # Errors
    ///
    /// [`Refusal::Held`] when another handle holds it;
    /// [`Refusal::Unavailable`] with the error's kind when the lock cannot
    /// be tried.
    pub fn retake(&mut self) -> Result<(), Refusal> {
        if self.held {
            return Ok(());
        }
        match next_after(self.file.try_lock(), 1, 1) {
            Next::Locked => {
                self.held = true;
                Ok(())
            }
            Next::Refuse(refusal) => Err(refusal),
            Next::Retry | Next::Held => Err(Refusal::Held),
        }
    }
}

/// The one-instance lock with two holders: `start::open_locked`, for as
/// long as the window runs, so the lock outlives the window on every
/// path; and the window, which releases it for a successor when Garim
/// restarts itself and retakes it when no successor took it. The lock
/// ends when both have dropped it.
pub type SharedLock = std::rc::Rc<std::cell::RefCell<InstanceLock>>;

/// Why no lock was given or tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Another process (or another handle in this one) held the lock at
    /// every attempt.
    Held,
    /// The lock could not be tried: no configuration directory
    /// (`NotFound`), the directory or file could not be made or opened, or
    /// the system does not support the lock there.
    Unavailable(ErrorKind),
    /// This process may not feed the camera (`garim_vcam::may_feed`: on
    /// Windows its integrity level is below medium or could not be read,
    /// or the calling thread is impersonating; ADR-0021, "Who may feed").
    /// The lock was not tried.
    BelowMedium,
}

/// Takes the lock on `dir/garim.lock`, making `dir` if needed. A held lock
/// is tried up to `attempts` times in all (at least once), with `pause`
/// called between two tries (never after the last). Any other error is returned at once,
/// without a pause.
///
/// # Errors
///
/// [`Refusal::Unavailable`] with `NotFound` when `dir` is `None`, or with
/// the error's kind when the directory or file cannot be made or opened or
/// the lock cannot be tried; [`Refusal::Held`] when every attempt found
/// the lock held.
pub fn acquire(
    dir: Option<&Path>,
    attempts: u32,
    pause: &mut dyn FnMut(),
) -> Result<InstanceLock, Refusal> {
    let unavailable = |error: std::io::Error| Refusal::Unavailable(error.kind());
    let dir = dir.ok_or(Refusal::Unavailable(ErrorKind::NotFound))?;
    std::fs::create_dir_all(dir).map_err(unavailable)?;
    // Never truncated: the file is empty and stays so.
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join(FILE_NAME))
        .map_err(unavailable)?;
    let attempts = attempts.max(1);
    for attempt in 1..=attempts {
        match next_after(file.try_lock(), attempt, attempts) {
            Next::Locked => return Ok(InstanceLock { file, held: true }),
            Next::Retry => pause(),
            Next::Held => break,
            Next::Refuse(refusal) => return Err(refusal),
        }
    }
    Err(Refusal::Held)
}

/// What [`acquire`] does after one try of the lock.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    /// The lock is taken.
    Locked,
    /// Held, and attempts remain: pause and try again.
    Retry,
    /// Held at the last attempt.
    Held,
    /// The lock could not be tried; not retried, since it is not a race.
    Refuse(Refusal),
}

/// The decision after try number `attempt` (from 1) of `attempts`.
fn next_after(result: Result<(), TryLockError>, attempt: u32, attempts: u32) -> Next {
    match result {
        Ok(()) => Next::Locked,
        Err(TryLockError::WouldBlock) if attempt < attempts => Next::Retry,
        Err(TryLockError::WouldBlock) => Next::Held,
        Err(TryLockError::Error(error)) => Next::Refuse(Refusal::Unavailable(error.kind())),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A unique directory, removed with everything in it when dropped.
    /// Its lock directory (`dir`) is not made: `acquire` must make it.
    pub(crate) struct Scratch(PathBuf);

    impl Scratch {
        pub(crate) fn new(name: &str) -> Scratch {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let unique = NEXT.fetch_add(1, Ordering::Relaxed);
            Scratch(std::env::temp_dir().join(format!(
                "garim-instance-test-{}-{unique}-{name}",
                std::process::id()
            )))
        }

        /// The directory the lock goes in.
        pub(crate) fn dir(&self) -> PathBuf {
            self.0.join("config")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// `acquire` with `attempts` tries and a pause that only counts.
    fn counted(dir: &Path, attempts: u32) -> (Result<InstanceLock, Refusal>, u32) {
        let mut pauses = 0;
        let result = acquire(Some(dir), attempts, &mut || pauses += 1);
        (result, pauses)
    }

    /// A start right after a quit finds the lock held while the old
    /// process waits for its loop; the retries must outlast that wait.
    #[test]
    fn the_lock_is_retried_for_longer_than_the_quit_waits() {
        let retried = PAUSE * ATTEMPTS;
        let margin = Duration::from_millis(500);
        assert!(retried >= crate::window::app::EXIT_WAIT + margin);
    }

    #[test]
    fn the_first_lock_is_given() {
        let scratch = Scratch::new("first");
        let (result, pauses) = counted(&scratch.dir(), ATTEMPTS);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(pauses, 0);
    }

    #[test]
    fn a_second_lock_is_refused_while_the_first_lives() {
        let scratch = Scratch::new("second");
        let first = counted(&scratch.dir(), ATTEMPTS).0.unwrap();
        let (second, pauses) = counted(&scratch.dir(), ATTEMPTS);
        assert_eq!(second.err(), Some(Refusal::Held));
        assert_eq!(pauses, ATTEMPTS - 1);
        drop(first);
    }

    #[test]
    fn a_lock_is_given_again_after_the_first_is_dropped() {
        let scratch = Scratch::new("again");
        drop(counted(&scratch.dir(), 1).0.unwrap());
        assert!(counted(&scratch.dir(), 1).0.is_ok());
    }

    #[test]
    fn a_lock_released_during_the_retries_is_taken() {
        let scratch = Scratch::new("released");
        let mut first = Some(counted(&scratch.dir(), 1).0.unwrap());
        let mut pauses = 0;
        let second = acquire(Some(&scratch.dir()), ATTEMPTS, &mut || {
            pauses += 1;
            if pauses == 2 {
                drop(first.take());
            }
        });
        assert!(second.is_ok(), "{second:?}");
        assert_eq!(pauses, 2);
        assert!(first.is_none());
    }

    #[test]
    fn an_unmakeable_directory_is_unavailable() {
        let scratch = Scratch::new("io-error");
        std::fs::create_dir_all(&scratch.0).unwrap();
        let file = scratch.0.join("a-file");
        std::fs::write(&file, b"").unwrap();
        let (result, pauses) = counted(&file.join("config"), ATTEMPTS);
        assert!(matches!(result, Err(Refusal::Unavailable(_))), "{result:?}");
        assert_eq!(pauses, 0);
    }

    #[test]
    fn no_configuration_directory_is_unavailable() {
        let mut pauses = 0;
        let result = acquire(None, ATTEMPTS, &mut || pauses += 1);
        assert_eq!(
            result.err(),
            Some(Refusal::Unavailable(ErrorKind::NotFound))
        );
        assert_eq!(pauses, 0);
    }

    #[test]
    fn the_lock_file_stays_empty() {
        let scratch = Scratch::new("empty");
        let lock = counted(&scratch.dir(), 1).0.unwrap();
        let file = scratch.dir().join(FILE_NAME);
        assert_eq!(std::fs::metadata(&file).unwrap().len(), 0);
        drop(lock);
        assert_eq!(std::fs::metadata(&file).unwrap().len(), 0);
    }

    #[test]
    fn a_lock_error_that_is_not_would_block_is_unavailable() {
        for attempt in [1, 2, ATTEMPTS] {
            let error = TryLockError::Error(std::io::Error::from(ErrorKind::Unsupported));
            assert_eq!(
                next_after(Err(error), attempt, ATTEMPTS),
                Next::Refuse(Refusal::Unavailable(ErrorKind::Unsupported)),
                "attempt {attempt}"
            );
        }
    }

    #[test]
    fn a_held_lock_is_retried_until_the_last_attempt() {
        let held = || Err(TryLockError::WouldBlock);
        assert_eq!(next_after(held(), 1, ATTEMPTS), Next::Retry);
        assert_eq!(next_after(held(), ATTEMPTS - 1, ATTEMPTS), Next::Retry);
        assert_eq!(next_after(held(), ATTEMPTS, ATTEMPTS), Next::Held);
        assert_eq!(next_after(held(), 1, 1), Next::Held);
        assert_eq!(next_after(Ok(()), 1, ATTEMPTS), Next::Locked);
        assert_eq!(next_after(Ok(()), ATTEMPTS, ATTEMPTS), Next::Locked);
    }

    #[test]
    fn an_existing_lock_file_is_not_truncated() {
        let scratch = Scratch::new("not-truncated");
        let file = scratch.dir().join(FILE_NAME);
        std::fs::create_dir_all(scratch.dir()).unwrap();
        std::fs::write(&file, b"x").unwrap();
        drop(counted(&scratch.dir(), 1).0.unwrap());
        // Read after the drop: on Windows the lock is mandatory for other handles.
        assert_eq!(std::fs::read(&file).unwrap(), b"x");
    }

    #[test]
    fn a_released_lock_can_be_taken_by_another_handle() {
        let scratch = Scratch::new("released-other");
        let mut first = counted(&scratch.dir(), 1).0.unwrap();
        first.release().unwrap();
        let (second, pauses) = counted(&scratch.dir(), 1);
        assert!(second.is_ok(), "{second:?}");
        assert_eq!(pauses, 0);
        drop(first);
    }

    /// One try, no pause: `retake` has no pause to call, so a return
    /// with `Held` is the proof that it did not wait for the holder.
    #[test]
    fn retake_tries_once_and_reports_held() {
        let scratch = Scratch::new("retake-held");
        let mut first = counted(&scratch.dir(), 1).0.unwrap();
        first.release().unwrap();
        let second = counted(&scratch.dir(), 1).0.unwrap();
        assert_eq!(first.retake(), Err(Refusal::Held));
        drop(second);
        drop(first);
    }

    #[test]
    fn retake_after_release_holds_again() {
        let scratch = Scratch::new("retake-again");
        let mut first = counted(&scratch.dir(), 1).0.unwrap();
        first.release().unwrap();
        assert_eq!(first.retake(), Ok(()));
        let (second, pauses) = counted(&scratch.dir(), 1);
        assert_eq!(second.err(), Some(Refusal::Held));
        assert_eq!(pauses, 0);
        drop(first);
    }

    #[test]
    fn retake_while_held_is_ok_and_keeps_it() {
        let scratch = Scratch::new("retake-while-held");
        let mut first = counted(&scratch.dir(), 1).0.unwrap();
        assert_eq!(first.retake(), Ok(()));
        let (second, pauses) = counted(&scratch.dir(), 1);
        assert_eq!(second.err(), Some(Refusal::Held));
        assert_eq!(pauses, 0);
        drop(first);
    }

    #[test]
    fn a_failed_retake_leaves_it_retakeable() {
        let scratch = Scratch::new("failed-retake");
        let mut first = counted(&scratch.dir(), 1).0.unwrap();
        first.release().unwrap();
        let second = counted(&scratch.dir(), 1).0.unwrap();
        assert_eq!(first.retake(), Err(Refusal::Held));
        drop(second);
        assert_eq!(first.retake(), Ok(()));
        let (third, pauses) = counted(&scratch.dir(), 1);
        assert_eq!(third.err(), Some(Refusal::Held));
        assert_eq!(pauses, 0);
        drop(first);
    }

    #[test]
    fn releasing_twice_is_not_an_error() {
        let scratch = Scratch::new("release-twice");
        let mut first = counted(&scratch.dir(), 1).0.unwrap();
        first.release().unwrap();
        first.release().unwrap();
        assert!(counted(&scratch.dir(), 1).0.is_ok());
    }

    #[test]
    fn a_lock_path_that_is_a_directory_is_unavailable() {
        let scratch = Scratch::new("lock-is-dir");
        std::fs::create_dir_all(scratch.dir().join(FILE_NAME)).unwrap();
        let (result, pauses) = counted(&scratch.dir(), ATTEMPTS);
        assert!(matches!(result, Err(Refusal::Unavailable(_))), "{result:?}");
        assert_eq!(pauses, 0);
    }
}
