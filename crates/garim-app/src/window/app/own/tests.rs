// SPDX-License-Identifier: GPL-3.0-or-later
//! The landing of a picked picture under the one lock, and the product's
//! reader of a picked path, on temporary files only.

use super::*;
use std::sync::TryLockError;

/// An opaque square of side 2: a picture that draws.
fn square() -> Square {
    Square::new(2, vec![255; 16]).expect("a square")
}

fn picture() -> OwnPicture {
    OwnPicture::new(&square()).expect("a picture that draws")
}

/// A unique directory under the system's temp directory, removed with
/// everything in it when dropped.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "garim-own-pick-test-{}-{unique}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_non_regular_file_is_refused_without_reading() {
    let scratch = Scratch::new("directory");
    let ((), warnings) = crate::test_log::warnings_during(|| {
        let read = read_own_with(&scratch.0, |_| panic!("a directory is never read"));
        assert_eq!(read.err(), Some(Refused::NotAPicture));
    });
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("NotAPicture"), "{warnings:?}");
    let path = scratch.0.to_string_lossy();
    assert!(!warnings[0].contains(path.as_ref()), "{warnings:?}");
}

#[test]
fn a_missing_path_is_unreadable_and_warned_once() {
    let scratch = Scratch::new("missing");
    let missing = scratch.0.join("gone.png");
    let ((), warnings) = crate::test_log::warnings_during(|| {
        assert_eq!(read_own(&missing).err(), Some(Refused::Unreadable));
    });
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("Unreadable"), "{warnings:?}");
    assert!(!warnings[0].contains("gone.png"), "{warnings:?}");
}

#[test]
fn a_small_png_is_read_into_its_square_and_picture() {
    let scratch = Scratch::new("png");
    crate::own_cover::save(&scratch.0, &square()).expect("a PNG written");
    let (read, picture) = read_own(&scratch.0.join("own-cover.png")).expect("read");
    assert_eq!(read, square());
    let own = OwnCovers::default();
    own.install(picture);
    assert!(held(&own).is_some());
}

#[test]
fn a_refusal_of_the_reader_is_not_warned_again() {
    let scratch = Scratch::new("refused");
    crate::own_cover::save(&scratch.0, &square()).expect("a file written");
    let file = scratch.0.join("own-cover.png");
    let ((), warnings) = crate::test_log::warnings_during(|| {
        let read = read_own_with(&file, |_| Err(Refused::TooLarge));
        assert_eq!(read.err(), Some(Refused::TooLarge));
    });
    assert!(warnings.is_empty(), "{warnings:?}");
}

fn held(own: &OwnCovers) -> Option<OwnPick> {
    own.tile().map(|(pick, _, _)| pick)
}

#[test]
fn land_checks_saves_and_installs_under_one_lock() {
    let own = OwnCovers::default();
    let old = own.install(picture());
    let newest = Mutex::new(3);
    let dir = Path::new("never-written");
    let mut saved = false;
    let stale = land(&newest, 2, Some(dir), &square(), picture(), &own, |_, _| {
        saved = true;
        Ok(())
    });
    assert!(stale.is_none());
    assert!(!saved, "a stale read saves nothing");
    assert_eq!(held(&own), Some(old), "a stale read installs nothing");
    let (number, slot) = (&newest, &own);
    let (landed, seen) = std::thread::scope(|scope| {
        let mut waiter = None;
        let landed = land(
            &newest,
            3,
            Some(dir),
            &square(),
            picture(),
            &own,
            |at, kept| {
                // From inside the save: the number's lock is held, and the
                // slot still holds the old pick.
                assert!(matches!(newest.try_lock(), Err(TryLockError::WouldBlock)));
                assert_eq!(held(&own), Some(old));
                assert_eq!(at, dir);
                assert_eq!(kept, &square());
                // An act on the row that waits for the lock meanwhile finds
                // the install done once it has it. The save returns only
                // once the waiter runs, so it is at the lock by the release.
                let (started, running) = mpsc::channel();
                waiter = Some(scope.spawn(move || {
                    let _ = started.send(());
                    let _number = number.lock().unwrap_or_else(PoisonError::into_inner);
                    held(slot)
                }));
                let _ = running.recv();
                Ok(())
            },
        );
        (
            landed,
            waiter.map(|waiter| waiter.join().expect("the waiter")),
        )
    });
    let pick = landed.expect("the newest lands").expect("saved");
    assert_ne!(pick, old);
    assert_eq!(held(&own), Some(pick));
    assert_eq!(seen, Some(Some(pick)), "installed under the lock");
    assert!(newest.try_lock().is_ok(), "the lock is let go");
}

#[test]
fn with_no_directory_land_refuses_and_installs_nothing() {
    let own = OwnCovers::default();
    let old = own.install(picture());
    let newest = Mutex::new(1);
    let landed = land(&newest, 1, None, &square(), picture(), &own, |_, _| {
        panic!("nothing is saved without a directory")
    });
    assert!(matches!(landed, Some(Err(_))));
    assert_eq!(held(&own), Some(old));
}

#[test]
fn a_failed_save_installs_nothing() {
    let own = OwnCovers::default();
    let newest = Mutex::new(1);
    let landed = land(
        &newest,
        1,
        Some(Path::new("x")),
        &square(),
        picture(),
        &own,
        |_, _| Err(io::Error::other("full")),
    );
    assert!(matches!(landed, Some(Err(_))));
    assert_eq!(held(&own), None);
}
