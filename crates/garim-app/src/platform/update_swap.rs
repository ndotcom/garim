// SPDX-License-Identifier: GPL-3.0-or-later
//! The swap of the installed bundle for an unpacked, already checked one,
//! with its check in place and its undo (ADR-0029).

use std::fs;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Component, Path};
use std::time::SystemTime;

use os::{links, owner_may_write};

use super::BundleRefusal;

/// How a swap ended. Carries no path and nothing read from a bundle, so
/// its `Debug` text is safe to log.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Swapped {
    /// Nothing was moved; the installed Garim is as it was.
    NothingMoved(Unmoved),
    /// The new bundle is in place and passed its check there. `touched`:
    /// its modification time could be set.
    Done {
        /// Whether the bundle's root got the time of now.
        touched: bool,
    },
    /// The installed bundle is back as it was (the rename back
    /// succeeded). This process installs nothing more in this run
    /// (ADR-0029, "Amendment, 2026-12-14 (second)").
    PutBack(PutBackFor),
    /// The undo failed: the installed path does not hold the old Garim.
    NoAppInPlace {
        /// What stands at the installed path.
        at_path: AtPath,
    },
}

/// Why nothing was moved.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Unmoved {
    /// A path given is not absolute, names a `..`, has no name, or is not
    /// spelled plainly (a trailing `/` or `/.`, a doubled `/`).
    Place,
    /// `old` or `refused` already exists in the update directory, or
    /// could not be looked at.
    NotClear,
    /// `new/Garim.app` is not a real directory its owner may write.
    NoNewBundle,
    /// The installed path is not a real directory.
    NoInstalledBundle,
    /// `old` could not be made in the update directory.
    NoRoom,
    /// The installed bundle could not be renamed into `old`.
    FirstRename,
}

/// Why the old bundle was put back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PutBackFor {
    /// The new bundle could not be renamed into place, or something stood
    /// at the installed path before it.
    SecondRename,
    /// The new bundle was refused in place.
    Check(InPlaceRefusal),
}

/// Why the bundle in place is refused: the bundle check's kinds; a regular
/// file with more than one link (or a tree that could not be read to
/// tell); or a check that panicked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum InPlaceRefusal {
    /// The bundle check refused it.
    Bundle(BundleRefusal),
    /// The link walk refused it.
    Links,
    /// The walk or the check panicked.
    Panicked,
}

/// What stands at the installed path after a failed undo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AtPath {
    /// Nothing: the old bundle is in `old/`.
    Nothing,
    /// A real directory that stood at the path when the move out failed:
    /// the refused bundle, or a directory put there after the second
    /// rename (a stated limit).
    RefusedBundle(InPlaceRefusal),
    /// Something this call did not put there, or the path could not be
    /// read: never called Garim.
    Unknown,
}

/// Replaces the installed bundle `installed` by `<update_dir>/new/Garim.app`
/// (unpacked and checked before), checks it again in place with `check`
/// and the link walk, and puts the old one back when it is refused there
/// (ADR-0029, R3): two plain renames through `moves`, each onto a name
/// inside a directory this call has just made or onto the installed path
/// just seen to hold nothing. The old bundle is parked in `old/` and
/// never deleted here (R7). Every path ends in one of [`Swapped`]'s
/// outcomes; nothing is logged; blocks while `check` runs.
pub(super) fn swap(
    installed: &Path,
    update_dir: &Path,
    check: &dyn Fn(&Path) -> Result<(), BundleRefusal>,
    moves: &mut dyn Rename,
) -> Swapped {
    if let Some(unmoved) = unmoved_before(installed, update_dir) {
        return Swapped::NothingMoved(unmoved);
    }
    let old = update_dir.join("old");
    if super::update_unpack::create_new_dir(&old).is_err() {
        return Swapped::NothingMoved(Unmoved::NoRoom);
    }
    let old_app = old.join("Garim.app");
    if moves.rename(installed, &old_app).is_err() {
        // Never a tree removal: an empty `old` is all this call made there.
        // If even this fails, the next start's sweep removes it.
        let _ = fs::remove_dir(&old);
        return Swapped::NothingMoved(Unmoved::FirstRename);
    }
    let new_app = update_dir.join("new").join("Garim.app");
    if !holds_nothing(installed) || moves.rename(&new_app, installed).is_err() {
        return undo(installed, &old_app, PutBackFor::SecondRename, moves);
    }
    match checked_in_place(installed, check) {
        Ok(()) => Swapped::Done {
            touched: touched(installed),
        },
        Err(refusal) => refused_in_place(installed, update_dir, &old_app, refusal, moves),
    }
}

/// The check in place (ADR-0029, R3): first the link walk, and only when
/// it passes `check`, once; so the signature check is the last read of the
/// bundle before the verdict. Both run inside one `catch_unwind`, as the
/// check at start runs its job (`self_check::caught`): a panic left to
/// unwind would leave an unchecked bundle in place with no undo.
fn checked_in_place(
    installed: &Path,
    check: &dyn Fn(&Path) -> Result<(), BundleRefusal>,
) -> Result<(), InPlaceRefusal> {
    panic::catch_unwind(AssertUnwindSafe(|| {
        if !no_file_is_linked_twice(installed) {
            return Err(InPlaceRefusal::Links);
        }
        check(installed).map_err(InPlaceRefusal::Bundle)
    }))
    .unwrap_or(Err(InPlaceRefusal::Panicked))
}

/// After a refusal in place: whatever stands at the installed path (the
/// refused bundle, or anything the user's processes put there since the
/// second rename) is moved into a new `refused/`, the old bundle is put
/// back, and after a working undo `refused/` is removed with what it holds
/// (ADR-0029, R7: the refusing process deletes it); that removal changes
/// nothing in the outcome. A path found empty goes straight to the undo,
/// and a path that cannot be read is [`AtPath::Unknown`]. When `refused/`
/// cannot be made or the move out fails, the path is looked at again
/// ([`not_moved_out`]).
fn refused_in_place(
    installed: &Path,
    update_dir: &Path,
    old_app: &Path,
    refusal: InPlaceRefusal,
    moves: &mut dyn Rename,
) -> Swapped {
    let why = PutBackFor::Check(refusal);
    match fs::symlink_metadata(installed) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return undo(installed, old_app, why, moves);
        }
        Err(_) => {
            return Swapped::NoAppInPlace {
                at_path: AtPath::Unknown,
            };
        }
    }
    let refused = update_dir.join("refused");
    if super::update_unpack::create_new_dir(&refused).is_err() {
        return not_moved_out(installed, old_app, refusal, moves);
    }
    if moves.rename(installed, &refused.join("Garim.app")).is_err() {
        let _ = fs::remove_dir(&refused);
        return not_moved_out(installed, old_app, refusal, moves);
    }
    let outcome = undo(installed, old_app, why, moves);
    if matches!(outcome, Swapped::PutBack(_)) {
        super::update_dir::remove_tree(&refused);
    }
    outcome
}

/// What follows when what stood at the installed path could not be moved
/// out: the path is looked at again, since its entry may have gone since
/// the look before. Gone: the undo, which can now work. A real directory
/// stays and is [`AtPath::RefusedBundle`]; anything else, or a look that
/// fails, is [`AtPath::Unknown`].
fn not_moved_out(
    installed: &Path,
    old_app: &Path,
    refusal: InPlaceRefusal,
    moves: &mut dyn Rename,
) -> Swapped {
    let at_path = match fs::symlink_metadata(installed) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return undo(installed, old_app, PutBackFor::Check(refusal), moves);
        }
        Ok(meta) if meta.file_type().is_dir() => AtPath::RefusedBundle(refusal),
        _ => AtPath::Unknown,
    };
    Swapped::NoAppInPlace { at_path }
}

/// Renames the parked `old_app` back to `installed`, once, and only onto a
/// path just seen to hold nothing (`rename(2)` would silently replace an
/// empty directory there). The undo has worked when this rename has
/// worked: [`Swapped::PutBack`] for `why`, whatever is tidied after it.
fn undo(installed: &Path, old_app: &Path, why: PutBackFor, moves: &mut dyn Rename) -> Swapped {
    if !holds_nothing(installed) {
        return Swapped::NoAppInPlace {
            at_path: AtPath::Unknown,
        };
    }
    if moves.rename(old_app, installed).is_ok() {
        return Swapped::PutBack(why);
    }
    let at_path = if holds_nothing(installed) {
        AtPath::Nothing
    } else {
        AtPath::Unknown
    };
    Swapped::NoAppInPlace { at_path }
}

/// Sets the modification time of the bundle's root directory to now, so
/// that the system notices the new bundle (ADR-0029: after the check in
/// place; a failure stops nothing). Whether it could be set.
fn touched(installed: &Path) -> bool {
    fs::File::open(installed)
        .and_then(|root| root.set_modified(SystemTime::now()))
        .is_ok()
}

/// Step 0: why nothing may be moved, or `None` when the swap may start.
/// Makes nothing; every look is `symlink_metadata` on a path as given,
/// which is its own plain spelling once [`Unmoved::Place`] is passed.
fn unmoved_before(installed: &Path, update_dir: &Path) -> Option<Unmoved> {
    if !spelled_plainly(installed) || !spelled_plainly(update_dir) {
        return Some(Unmoved::Place);
    }
    if !holds_nothing(&update_dir.join("old")) || !holds_nothing(&update_dir.join("refused")) {
        return Some(Unmoved::NotClear);
    }
    // `rename(2)`, CONFORMANCE: "disallow renaming of any write-disabled
    // directory"; the unpack keeps the archive's modes, and without this
    // look the second rename would fail only after the first had moved
    // the old bundle.
    let new_app = update_dir.join("new").join("Garim.app");
    let writable = fs::symlink_metadata(new_app)
        .is_ok_and(|meta| meta.file_type().is_dir() && owner_may_write(&meta));
    if !writable {
        return Some(Unmoved::NoNewBundle);
    }
    if !fs::symlink_metadata(installed).is_ok_and(|meta| meta.file_type().is_dir()) {
        return Some(Unmoved::NoInstalledBundle);
    }
    None
}

/// Whether `path` is absolute, names no `..`, and is spelled exactly as
/// its parent joined with its name: a trailing `/` or `/.` would make a
/// look resolve through a link in the last component, and a doubled `/`
/// is refused with them.
fn spelled_plainly(path: &Path) -> bool {
    path.is_absolute()
        && !path.components().any(|part| part == Component::ParentDir)
        && super::spelled_plainly(path)
            .is_ok_and(|(_, plain)| plain.as_os_str() == path.as_os_str())
}

/// Whether nothing, not even a link, is at `path`; an error other than
/// not-found is not nothing.
fn holds_nothing(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

/// The one seam for moving an entry: `std::fs::rename` in the product; in
/// tests a stand-in that fails, plants something, or stops at a chosen
/// call.
pub(super) trait Rename {
    /// Renames `from` to `to` (`rename(2)`: a link is moved itself, and an
    /// empty directory at `to` is replaced). The swap only names a `to`
    /// inside a directory it has just made, or a path it has just seen
    /// hold nothing.
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()>;
}

/// The product's [`Rename`]: `std::fs::rename`.
pub(super) struct SystemRename;

impl Rename for SystemRename {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }
}

/// Whether `app` is a real directory (not a link) under which no regular
/// file has more than one link (ADR-0029: the check in place refuses such
/// a file). Links are never followed: a link is an entry like any other
/// and is neither counted nor walked into. The walk keeps its own stack,
/// so no depth exhausts the thread's stack. `false` when `app` itself is
/// not a real directory, when anything under it cannot be read, and where
/// the system counts no links: there `false` at once, before anything is
/// read, so a swap there never ends in `Done`.
fn no_file_is_linked_twice(app: &Path) -> bool {
    if !os::COUNTS_LINKS {
        return false;
    }
    if !fs::symlink_metadata(app).is_ok_and(|meta| meta.file_type().is_dir()) {
        return false;
    }
    let mut stack = vec![app.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            return false;
        };
        for entry in entries {
            let Ok(path) = entry.map(|entry| entry.path()) else {
                return false;
            };
            let Ok(meta) = fs::symlink_metadata(&path) else {
                return false;
            };
            let kind = meta.file_type();
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file() && links(&meta) != Some(1) {
                return false;
            }
        }
    }
    true
}

/// The two reads only Unix has: the owner's write bit and the link count.
#[cfg(unix)]
mod os {
    use std::fs::Metadata;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    /// Whether the system counts a file's links.
    pub(super) const COUNTS_LINKS: bool = true;

    /// Whether the entry's owner may write it, by its mode bits alone.
    pub(super) fn owner_may_write(meta: &Metadata) -> bool {
        meta.permissions().mode() & 0o200 != 0
    }

    /// The entry's number of links.
    pub(super) fn links(meta: &Metadata) -> Option<u64> {
        Some(meta.nlink())
    }
}

/// See the Unix arm: no link count is read here, and the write bit is the
/// read-only flag.
#[cfg(not(unix))]
mod os {
    use std::fs::Metadata;

    /// Whether the system counts a file's links.
    pub(super) const COUNTS_LINKS: bool = false;

    /// Whether the entry is not marked read-only.
    pub(super) fn owner_may_write(meta: &Metadata) -> bool {
        !meta.permissions().readonly()
    }

    /// No count here: the walk reads `None` as refused.
    pub(super) fn links(_: &Metadata) -> Option<u64> {
        None
    }
}

/// Off Unix the link walk refuses before the check is ever called, so the
/// module's tests below, which trace the Unix paths, do not run here; this
/// one pins what a swap does instead. The real rename is passed directly:
/// what it asserts needs no record of calls.
#[cfg(test)]
#[cfg(not(unix))]
mod off_unix_tests {
    use std::cell::Cell;
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::instance::tests::Scratch;

    #[test]
    fn the_check_in_place_refuses_by_links_where_links_cannot_be_counted() {
        let scratch = Scratch::new("swap-off-unix");
        let installed = scratch.dir().join("Applications").join("Garim.app");
        let update = scratch.dir().join("update");
        let new_app = update.join("new").join("Garim.app");
        for (app, version) in [(&installed, "old"), (&new_app, "new")] {
            fs::create_dir_all(app).unwrap();
            fs::write(app.join("version"), version).unwrap();
        }
        let called = Cell::new(0);
        let counted = |_: &Path| {
            called.set(called.get() + 1);
            Ok(())
        };
        let outcome = swap(&installed, &update, &counted, &mut SystemRename);
        assert_eq!(
            outcome,
            Swapped::PutBack(PutBackFor::Check(InPlaceRefusal::Links))
        );
        assert_eq!(called.get(), 0);
        assert_eq!(
            fs::read_to_string(installed.join("version")).unwrap(),
            "old"
        );
        assert!(fs::symlink_metadata(update.join("refused")).is_err());
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::fs;
    use std::io;
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::instance::tests::Scratch;

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// The premise of step 0's look at the new bundle's write bit
    /// (`rename(2)`, CONFORMANCE: a write-disabled directory cannot be
    /// renamed), pinned on the file system the tests run on, since the
    /// manual page does not name APFS.
    #[test]
    fn a_write_disabled_directory_cannot_be_renamed() {
        let scratch = Scratch::new("swap-premise");
        let (from, to) = (scratch.dir().join("a"), scratch.dir().join("b"));
        let shut = from.join("Garim.app");
        fs::create_dir_all(&shut).unwrap();
        fs::create_dir_all(&to).unwrap();
        set_mode(&shut, 0o555);
        let renamed = fs::rename(&shut, to.join("Garim.app"));
        let moved = to.join("Garim.app");
        let _ = fs::set_permissions(&shut, fs::Permissions::from_mode(0o755));
        let _ = fs::set_permissions(&moved, fs::Permissions::from_mode(0o755));
        assert!(renamed.is_err());
        assert!(shut.is_dir());
    }

    /// `<scratch>/<name>/Garim.app` holding `Contents/x`, a small tree of
    /// regular files with one link each.
    fn plain_bundle(scratch: &Scratch, name: &str) -> PathBuf {
        let app = scratch.dir().join(name).join("Garim.app");
        fs::create_dir_all(app.join("Contents").join("MacOS")).unwrap();
        fs::write(app.join("Contents").join("x"), b"x").unwrap();
        fs::write(app.join("Contents").join("MacOS").join("garim"), b"g").unwrap();
        app
    }

    #[test]
    fn a_plain_tree_passes() {
        let scratch = Scratch::new("walk-plain");
        assert!(no_file_is_linked_twice(&plain_bundle(&scratch, "a")));
    }

    #[test]
    fn a_file_with_a_second_name_is_found() {
        let scratch = Scratch::new("walk-second-name");
        let inside = plain_bundle(&scratch, "inside");
        let x = inside.join("Contents").join("x");
        fs::hard_link(&x, inside.join("Contents").join("MacOS").join("y")).unwrap();
        assert!(!no_file_is_linked_twice(&inside));
        let outside = plain_bundle(&scratch, "outside");
        let x = outside.join("Contents").join("x");
        fs::hard_link(&x, scratch.dir().join("second")).unwrap();
        assert!(!no_file_is_linked_twice(&outside));
    }

    #[test]
    fn links_are_not_followed() {
        let scratch = Scratch::new("walk-links");
        let app = plain_bundle(&scratch, "a");
        let twice = scratch.dir().join("twice");
        fs::write(&twice, b"t").unwrap();
        fs::hard_link(&twice, scratch.dir().join("twice-2")).unwrap();
        let elsewhere = plain_bundle(&scratch, "elsewhere");
        fs::hard_link(
            elsewhere.join("Contents").join("x"),
            elsewhere.join("Contents").join("x2"),
        )
        .unwrap();
        symlink(&twice, app.join("Contents").join("to-file")).unwrap();
        symlink(&elsewhere, app.join("Contents").join("to-dir")).unwrap();
        symlink(&app, app.join("Contents").join("loop")).unwrap();
        assert!(no_file_is_linked_twice(&app));
    }

    #[test]
    fn a_root_that_is_not_a_real_directory_refuses() {
        let scratch = Scratch::new("walk-root");
        let app = plain_bundle(&scratch, "a");
        let link = scratch.dir().join("Garim.app");
        symlink(&app, &link).unwrap();
        assert!(!no_file_is_linked_twice(&link));
        let file = scratch.dir().join("file");
        fs::write(&file, b"f").unwrap();
        assert!(!no_file_is_linked_twice(&file));
        assert!(!no_file_is_linked_twice(&scratch.dir().join("missing")));
    }

    #[test]
    fn an_unreadable_directory_refuses() {
        let scratch = Scratch::new("walk-unreadable");
        let app = plain_bundle(&scratch, "a");
        let shut = app.join("Contents").join("MacOS");
        set_mode(&shut, 0o000);
        let passed = no_file_is_linked_twice(&app);
        set_mode(&shut, 0o755);
        assert!(!passed);
    }

    /// Something the fake runs before or after one of its calls.
    type Hook = Box<dyn FnMut()>;

    /// The tests' `Rename`: every call is recorded and, unless told
    /// otherwise, done for real through [`SystemRename`]. The first call
    /// is call 1. At a call in `fail_at` nothing is renamed and an error
    /// returned; at `panic_at` it panics in place of the rename, before it
    /// happens; a hook in `before` runs before the call is looked at, one
    /// in `after` once the real rename has been done.
    #[derive(Default)]
    struct Fake {
        calls: Vec<(PathBuf, PathBuf)>,
        fail_at: Vec<usize>,
        panic_at: Option<usize>,
        before: Vec<(usize, Hook)>,
        after: Vec<(usize, Hook)>,
    }

    impl Fake {
        fn run_hooks(hooks: &mut [(usize, Hook)], call: usize) {
            for (at, hook) in hooks.iter_mut() {
                if *at == call {
                    hook();
                }
            }
        }
    }

    impl Rename for Fake {
        fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            self.calls.push((from.to_path_buf(), to.to_path_buf()));
            let call = self.calls.len();
            Self::run_hooks(&mut self.before, call);
            assert_ne!(self.panic_at, Some(call), "a stop at call {call}");
            if self.fail_at.contains(&call) {
                return Err(io::Error::other("failed by the test"));
            }
            SystemRename.rename(from, to)?;
            Self::run_hooks(&mut self.after, call);
            Ok(())
        }
    }

    /// Every entry under `root` by its path below it, sorted: a real
    /// directory ends in `/`, a link in `@`, a regular file stands bare.
    /// Links are not followed.
    fn tree(root: &Path) -> Vec<String> {
        let mut found = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.strip_prefix(root).unwrap().display().to_string();
                let kind = fs::symlink_metadata(&path).unwrap().file_type();
                if kind.is_dir() {
                    found.push(format!("{name}/"));
                    stack.push(path);
                } else if kind.is_symlink() {
                    found.push(format!("{name}@"));
                } else {
                    found.push(name);
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn the_fake_renames_for_real_fails_and_runs_its_hooks() {
        let scratch = Scratch::new("swap-fake");
        let dir = scratch.dir();
        fs::create_dir_all(dir.join("a")).unwrap();
        let mut fake = Fake {
            fail_at: vec![2],
            ..Fake::default()
        };
        let planted = dir.join("planted");
        fake.after
            .push((1, Box::new(move || fs::write(&planted, b"p").unwrap())));
        assert!(fake.rename(&dir.join("a"), &dir.join("b")).is_ok());
        assert!(fake.rename(&dir.join("b"), &dir.join("c")).is_err());
        assert_eq!(tree(&dir), ["b/", "planted"]);
        assert_eq!(
            fake.calls,
            [
                (dir.join("a"), dir.join("b")),
                (dir.join("b"), dir.join("c"))
            ]
        );
    }

    #[test]
    fn a_deep_tree_is_walked_without_recursion() {
        let scratch = Scratch::new("walk-deep");
        let app = scratch.dir().join("Garim.app");
        let mut deep = app.clone();
        for _ in 0..300 {
            deep.push("d");
        }
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("f"), b"f").unwrap();
        assert!(no_file_is_linked_twice(&app));
        fs::hard_link(deep.join("f"), deep.join("g")).unwrap();
        assert!(!no_file_is_linked_twice(&app));
    }

    /// A swap's stand-ins in a scratch directory of the test's own: the
    /// installed bundle `<root>/Applications/Garim.app`, whose
    /// `Contents/version` says `old`, and the update directory
    /// `<root>/update` holding `new/Garim.app`, whose says `new`.
    struct Stage {
        scratch: Scratch,
        installed: PathBuf,
        update: PathBuf,
    }

    impl Stage {
        fn new(name: &str) -> Stage {
            let scratch = Scratch::new(name);
            let installed = scratch.dir().join("Applications").join("Garim.app");
            let update = scratch.dir().join("update");
            for (app, version) in [
                (&installed, "old"),
                (&update.join("new").join("Garim.app"), "new"),
            ] {
                fs::create_dir_all(app.join("Contents")).unwrap();
                fs::write(app.join("Contents").join("version"), version).unwrap();
            }
            Stage {
                scratch,
                installed,
                update,
            }
        }

        fn root(&self) -> PathBuf {
            self.scratch.dir()
        }

        fn new_app(&self) -> PathBuf {
            self.update.join("new").join("Garim.app")
        }

        fn old_app(&self) -> PathBuf {
            self.update.join("old").join("Garim.app")
        }

        fn swap(
            &self,
            check: &dyn Fn(&Path) -> Result<(), BundleRefusal>,
            fake: &mut Fake,
        ) -> Swapped {
            swap(&self.installed, &self.update, check, fake)
        }
    }

    /// What `Contents/version` of the bundle at `app` says.
    fn version_at(app: &Path) -> String {
        fs::read_to_string(app.join("Contents").join("version")).unwrap()
    }

    fn passes(_: &Path) -> Result<(), BundleRefusal> {
        Ok(())
    }

    /// Runs a swap of `installed` and `update` as given that must stop at
    /// step 0, and asserts that nothing was made or moved.
    fn moves_nothing(stage: &Stage, installed: &Path, update: &Path) -> Swapped {
        let before = tree(&stage.root());
        let mut fake = Fake::default();
        let outcome = swap(installed, update, &passes, &mut fake);
        assert!(fake.calls.is_empty(), "{outcome:?}");
        assert_eq!(tree(&stage.root()), before, "{outcome:?}");
        outcome
    }

    /// `path` as text with `tail` appended, which `Path::join` would not
    /// keep.
    fn spelled(path: &Path, tail: &str) -> PathBuf {
        PathBuf::from(format!("{}{tail}", path.display()))
    }

    const PLACE: Swapped = Swapped::NothingMoved(Unmoved::Place);

    #[test]
    fn a_relative_or_dotted_path_moves_nothing() {
        let stage = Stage::new("swap-place");
        let applications = stage.installed.parent().unwrap().to_path_buf();
        fs::create_dir(applications.join("x")).unwrap();
        let dotted = applications.join("x").join("..").join("Garim.app");
        let doubled = spelled(&applications, "//Garim.app");
        for installed in [
            PathBuf::from("Applications/Garim.app"),
            dotted,
            spelled(&stage.installed, "/"),
            spelled(&stage.installed, "/."),
            doubled,
            PathBuf::from("/"),
        ] {
            let outcome = moves_nothing(&stage, &installed, &stage.update);
            assert_eq!(outcome, PLACE, "{}", installed.display());
        }
        for update in [
            PathBuf::from("update"),
            spelled(&stage.update, "/"),
            spelled(&stage.update, "/."),
            PathBuf::from("/"),
        ] {
            let outcome = moves_nothing(&stage, &stage.installed, &update);
            assert_eq!(outcome, PLACE, "{}", update.display());
        }
    }

    #[test]
    fn an_installed_link_spelled_with_a_slash_moves_nothing() {
        let stage = Stage::new("swap-link-slash");
        let real = stage.root().join("real");
        fs::rename(&stage.installed, &real).unwrap();
        symlink(&real, &stage.installed).unwrap();
        for tail in ["/", "/."] {
            let installed = spelled(&stage.installed, tail);
            assert_eq!(moves_nothing(&stage, &installed, &stage.update), PLACE);
        }
        let plain = moves_nothing(&stage, &stage.installed, &stage.update);
        assert_eq!(plain, Swapped::NothingMoved(Unmoved::NoInstalledBundle));
        assert_eq!(version_at(&real), "old");
    }

    #[test]
    fn an_old_or_refused_left_over_moves_nothing() {
        for name in ["old", "refused"] {
            for kind in ["directory", "file", "link"] {
                let stage = Stage::new("swap-left-over");
                let at = stage.update.join(name);
                match kind {
                    "directory" => fs::create_dir(&at).unwrap(),
                    "file" => fs::write(&at, b"x").unwrap(),
                    _ => symlink(stage.root().join("nowhere"), &at).unwrap(),
                }
                let outcome = moves_nothing(&stage, &stage.installed, &stage.update);
                assert_eq!(
                    outcome,
                    Swapped::NothingMoved(Unmoved::NotClear),
                    "{name} {kind}"
                );
            }
        }
        let stage = Stage::new("swap-left-over-case");
        fs::create_dir(stage.update.join("OLD")).unwrap();
        if fs::symlink_metadata(stage.update.join("old")).is_ok() {
            let outcome = moves_nothing(&stage, &stage.installed, &stage.update);
            assert_eq!(outcome, Swapped::NothingMoved(Unmoved::NotClear));
        }
    }

    #[test]
    fn a_missing_linked_or_write_disabled_new_bundle_moves_nothing() {
        let no_new = Swapped::NothingMoved(Unmoved::NoNewBundle);
        for kind in ["missing", "link", "file", "write-disabled"] {
            let stage = Stage::new("swap-no-new");
            let new_app = stage.new_app();
            match kind {
                "missing" => fs::remove_dir_all(&new_app).unwrap(),
                "link" => {
                    let real = stage.root().join("real");
                    fs::rename(&new_app, &real).unwrap();
                    symlink(&real, &new_app).unwrap();
                }
                "file" => {
                    fs::remove_dir_all(&new_app).unwrap();
                    fs::write(&new_app, b"x").unwrap();
                }
                _ => set_mode(&new_app, 0o555),
            }
            let before = tree(&stage.root());
            let mut fake = Fake::default();
            let outcome = swap(&stage.installed, &stage.update, &passes, &mut fake);
            let after = tree(&stage.root());
            if kind == "write-disabled" {
                set_mode(&new_app, 0o755);
            }
            assert_eq!(outcome, no_new, "{kind}");
            assert!(fake.calls.is_empty(), "{kind}");
            assert_eq!(after, before, "{kind}");
            assert_eq!(version_at(&stage.installed), "old", "{kind}");
            assert!(
                fs::symlink_metadata(stage.update.join("old")).is_err(),
                "{kind}"
            );
        }
    }

    #[test]
    fn a_missing_or_linked_installed_bundle_moves_nothing() {
        for kind in ["missing", "link", "file"] {
            let stage = Stage::new("swap-no-installed");
            match kind {
                "missing" => fs::remove_dir_all(&stage.installed).unwrap(),
                "link" => {
                    let real = stage.root().join("real");
                    fs::rename(&stage.installed, &real).unwrap();
                    symlink(&real, &stage.installed).unwrap();
                }
                _ => {
                    fs::remove_dir_all(&stage.installed).unwrap();
                    fs::write(&stage.installed, b"x").unwrap();
                }
            }
            let outcome = moves_nothing(&stage, &stage.installed, &stage.update);
            assert_eq!(
                outcome,
                Swapped::NothingMoved(Unmoved::NoInstalledBundle),
                "{kind}"
            );
        }
    }

    #[test]
    fn old_that_cannot_be_made_moves_nothing() {
        let stage = Stage::new("swap-no-room");
        let before = tree(&stage.root());
        set_mode(&stage.update, 0o555);
        let mut fake = Fake::default();
        let outcome = stage.swap(&passes, &mut fake);
        set_mode(&stage.update, 0o755);
        assert_eq!(outcome, Swapped::NothingMoved(Unmoved::NoRoom));
        assert!(fake.calls.is_empty());
        assert_eq!(tree(&stage.root()), before);
    }

    /// The update directory's tree after a completed swap: the old bundle
    /// parked in `old/`, `new/` emptied.
    const PARKED: [&str; 5] = [
        "new/",
        "old/",
        "old/Garim.app/",
        "old/Garim.app/Contents/",
        "old/Garim.app/Contents/version",
    ];

    #[test]
    fn a_good_swap_puts_the_new_bundle_in_place_and_parks_the_old_one() {
        let stage = Stage::new("swap-good");
        let mut fake = Fake::default();
        let outcome = stage.swap(&passes, &mut fake);
        assert_eq!(outcome, Swapped::Done { touched: true });
        assert_eq!(version_at(&stage.installed), "new");
        assert_eq!(version_at(&stage.old_app()), "old");
        assert_eq!(tree(&stage.update), PARKED);
        assert_eq!(
            fake.calls,
            [
                (stage.installed.clone(), stage.old_app()),
                (stage.new_app(), stage.installed.clone())
            ]
        );
    }

    #[test]
    fn the_first_rename_failing_changes_nothing() {
        let stage = Stage::new("swap-first-fails");
        let before = tree(&stage.root());
        let mut fake = Fake {
            fail_at: vec![1],
            ..Fake::default()
        };
        let outcome = stage.swap(&passes, &mut fake);
        assert_eq!(outcome, Swapped::NothingMoved(Unmoved::FirstRename));
        assert_eq!(fake.calls.len(), 1);
        assert_eq!(tree(&stage.root()), before);
    }

    /// What `old` holds that this call did not put there is never removed
    /// with it: only an empty `old` goes.
    #[test]
    fn the_first_rename_failing_removes_only_an_empty_old() {
        let stage = Stage::new("swap-first-fails-keeps");
        let keep = stage.update.join("old").join("keep");
        let mut fake = Fake {
            fail_at: vec![1],
            ..Fake::default()
        };
        let planted = keep.clone();
        fake.before
            .push((1, Box::new(move || fs::write(&planted, b"k").unwrap())));
        let outcome = stage.swap(&passes, &mut fake);
        assert_eq!(outcome, Swapped::NothingMoved(Unmoved::FirstRename));
        assert!(keep.is_file());
    }

    /// The update directory's tree after the old bundle was put back on a
    /// failed second rename (row E2): `old/` emptied, the new bundle still
    /// in `new/`.
    const BACK_FROM_SECOND: [&str; 5] = [
        "new/",
        "new/Garim.app/",
        "new/Garim.app/Contents/",
        "new/Garim.app/Contents/version",
        "old/",
    ];

    #[test]
    fn the_second_rename_failing_puts_the_old_bundle_back() {
        let stage = Stage::new("swap-second-fails");
        let mut fake = Fake {
            fail_at: vec![2],
            ..Fake::default()
        };
        let outcome = stage.swap(&passes, &mut fake);
        assert_eq!(outcome, Swapped::PutBack(PutBackFor::SecondRename));
        assert_eq!(version_at(&stage.installed), "old");
        assert_eq!(tree(&stage.update), BACK_FROM_SECOND);
    }

    #[test]
    fn something_at_the_installed_path_before_the_second_rename_is_not_renamed_onto() {
        let stage = Stage::new("swap-planted-before-second");
        let mut fake = Fake::default();
        let installed = stage.installed.clone();
        fake.after
            .push((1, Box::new(move || fs::create_dir(&installed).unwrap())));
        let outcome = stage.swap(&passes, &mut fake);
        assert_eq!(
            outcome,
            Swapped::NoAppInPlace {
                at_path: AtPath::Unknown
            }
        );
        assert!(tree(&stage.installed).is_empty());
        assert_eq!(version_at(&stage.old_app()), "old");
        assert_eq!(version_at(&stage.new_app()), "new");
        assert_eq!(fake.calls.len(), 1);
    }

    #[test]
    fn the_undo_is_tried_once() {
        let stage = Stage::new("swap-undo-once");
        let mut fake = Fake {
            fail_at: vec![2, 3],
            ..Fake::default()
        };
        let _ = stage.swap(&passes, &mut fake);
        assert_eq!(fake.calls.len(), 3);
        assert_eq!(fake.calls[2], (stage.old_app(), stage.installed.clone()));
    }

    #[test]
    fn a_failed_undo_reports_what_is_at_the_path() {
        let stage = Stage::new("swap-undo-fails");
        let mut fake = Fake {
            fail_at: vec![2, 3],
            ..Fake::default()
        };
        let outcome = stage.swap(&passes, &mut fake);
        assert_eq!(
            outcome,
            Swapped::NoAppInPlace {
                at_path: AtPath::Nothing
            }
        );
        assert!(fs::symlink_metadata(&stage.installed).is_err());
        assert_eq!(version_at(&stage.old_app()), "old");
        let stage = Stage::new("swap-undo-fails-after-check");
        let mut fake = Fake {
            fail_at: vec![4],
            ..Fake::default()
        };
        let outcome = stage.swap(&refuses, &mut fake);
        assert_eq!(
            outcome,
            Swapped::NoAppInPlace {
                at_path: AtPath::Nothing
            }
        );
        assert!(fs::symlink_metadata(&stage.installed).is_err());
        assert_eq!(version_at(&stage.old_app()), "old");
        // `refused/` is removed only after a working undo.
        let moved_out = stage.update.join("refused").join("Garim.app");
        assert_eq!(version_at(&moved_out), "new");
    }

    /// A check that refuses every bundle for its version.
    fn refuses(_: &Path) -> Result<(), BundleRefusal> {
        Err(BundleRefusal::Version)
    }

    const VERSION_REFUSED: Swapped = Swapped::PutBack(PutBackFor::Check(InPlaceRefusal::Bundle(
        BundleRefusal::Version,
    )));

    /// The update directory's tree after the old bundle was put back on a
    /// refusal in place: `old/` and `new/` emptied, `refused/` removed.
    const BACK_FROM_CHECK: [&str; 2] = ["new/", "old/"];

    #[test]
    fn a_bundle_refused_in_place_is_moved_out_and_the_old_one_put_back() {
        let stage = Stage::new("swap-refused");
        let outcome = stage.swap(&refuses, &mut Fake::default());
        assert_eq!(outcome, VERSION_REFUSED);
        assert_eq!(version_at(&stage.installed), "old");
        assert_eq!(tree(&stage.update), BACK_FROM_CHECK);

        let stage = Stage::new("swap-refused-linked");
        let version = stage.new_app().join("Contents").join("version");
        fs::hard_link(&version, stage.new_app().join("Contents").join("again")).unwrap();
        let called = std::cell::Cell::new(0);
        let counted = |_: &Path| {
            called.set(called.get() + 1);
            Ok(())
        };
        let outcome = stage.swap(&counted, &mut Fake::default());
        assert_eq!(
            outcome,
            Swapped::PutBack(PutBackFor::Check(InPlaceRefusal::Links))
        );
        assert_eq!(called.get(), 0);
        assert_eq!(version_at(&stage.installed), "old");
        assert_eq!(tree(&stage.update), BACK_FROM_CHECK);
    }

    #[test]
    fn a_check_that_panics_is_a_refusal() {
        let stage = Stage::new("swap-check-panics");
        let panics = |_: &Path| -> Result<(), BundleRefusal> { panic!("a check that panics") };
        let outcome = stage.swap(&panics, &mut Fake::default());
        assert_eq!(
            outcome,
            Swapped::PutBack(PutBackFor::Check(InPlaceRefusal::Panicked))
        );
        assert_eq!(version_at(&stage.installed), "old");
        assert_eq!(tree(&stage.update), BACK_FROM_CHECK);
    }

    #[test]
    fn a_refused_bundle_that_vanished_is_followed_by_the_undo() {
        let stage = Stage::new("swap-vanished");
        let gone = stage.root().join("gone");
        let vanishes = |app: &Path| {
            fs::rename(app, &gone).unwrap();
            Err(BundleRefusal::Signature)
        };
        let mut fake = Fake::default();
        let outcome = stage.swap(&vanishes, &mut fake);
        assert_eq!(
            outcome,
            Swapped::PutBack(PutBackFor::Check(InPlaceRefusal::Bundle(
                BundleRefusal::Signature
            )))
        );
        assert_eq!(version_at(&stage.installed), "old");
        assert_eq!(version_at(&gone), "new");
        assert_eq!(tree(&stage.update), BACK_FROM_CHECK);
        assert_eq!(fake.calls.len(), 3);
    }

    #[test]
    fn the_undo_does_not_rename_onto_something_that_appeared() {
        let stage = Stage::new("swap-planted-before-undo");
        let mut fake = Fake::default();
        let installed = stage.installed.clone();
        fake.after
            .push((3, Box::new(move || fs::create_dir(&installed).unwrap())));
        let outcome = stage.swap(&refuses, &mut fake);
        assert_eq!(
            outcome,
            Swapped::NoAppInPlace {
                at_path: AtPath::Unknown
            }
        );
        assert!(tree(&stage.installed).is_empty());
        assert_eq!(version_at(&stage.old_app()), "old");
        assert_eq!(fake.calls.len(), 3);
    }

    #[test]
    fn a_refused_bundle_that_cannot_be_moved_out_stays_and_is_named() {
        let named = Swapped::NoAppInPlace {
            at_path: AtPath::RefusedBundle(InPlaceRefusal::Bundle(BundleRefusal::Version)),
        };
        let stage = Stage::new("swap-refused-is-a-file");
        let refused = stage.update.join("refused");
        let plants_refused = |_: &Path| {
            fs::write(&refused, b"x").unwrap();
            Err(BundleRefusal::Version)
        };
        let outcome = stage.swap(&plants_refused, &mut Fake::default());
        assert_eq!(outcome, named);
        assert_eq!(version_at(&stage.installed), "new");
        assert_eq!(version_at(&stage.old_app()), "old");
        assert!(refused.is_file());

        let stage = Stage::new("swap-move-out-fails");
        let mut fake = Fake {
            fail_at: vec![3],
            ..Fake::default()
        };
        let outcome = stage.swap(&refuses, &mut fake);
        assert_eq!(outcome, named);
        assert_eq!(version_at(&stage.installed), "new");
        assert_eq!(version_at(&stage.old_app()), "old");
        assert!(holds_nothing(&stage.update.join("refused")));

        let stage = Stage::new("swap-move-out-of-a-file-fails");
        let elsewhere = stage.root().join("elsewhere");
        let leaves_a_file = |app: &Path| {
            fs::rename(app, &elsewhere).unwrap();
            fs::write(app, b"x").unwrap();
            Err(BundleRefusal::Version)
        };
        let mut fake = Fake {
            fail_at: vec![3],
            ..Fake::default()
        };
        let outcome = stage.swap(&leaves_a_file, &mut fake);
        assert_eq!(
            outcome,
            Swapped::NoAppInPlace {
                at_path: AtPath::Unknown
            }
        );
        assert!(stage.installed.is_file());
        assert_eq!(version_at(&stage.old_app()), "old");
        assert!(holds_nothing(&stage.update.join("refused")));
    }

    #[test]
    fn something_else_at_the_installed_path_after_the_check_is_moved_out_and_the_old_one_put_back()
    {
        let stage = Stage::new("swap-file-after-check");
        let elsewhere = stage.root().join("elsewhere");
        let leaves_a_file = |app: &Path| {
            fs::rename(app, &elsewhere).unwrap();
            fs::write(app, b"x").unwrap();
            Err(BundleRefusal::Version)
        };
        let outcome = stage.swap(&leaves_a_file, &mut Fake::default());
        assert_eq!(outcome, VERSION_REFUSED);
        assert_eq!(version_at(&stage.installed), "old");
        assert_eq!(tree(&stage.update), BACK_FROM_CHECK);
    }

    #[test]
    fn a_root_that_is_a_link_refuses_and_only_the_link_is_removed() {
        let stage = Stage::new("swap-root-link");
        let good = stage.root().join("good").join("Garim.app");
        fs::create_dir_all(good.parent().unwrap()).unwrap();
        let mut fake = Fake::default();
        let (installed, target) = (stage.installed.clone(), good.clone());
        fake.after.push((
            2,
            Box::new(move || {
                fs::rename(&installed, &target).unwrap();
                symlink(&target, &installed).unwrap();
            }),
        ));
        let called = std::cell::Cell::new(0);
        let counted = |_: &Path| {
            called.set(called.get() + 1);
            Ok(())
        };
        let outcome = stage.swap(&counted, &mut fake);
        assert_eq!(
            outcome,
            Swapped::PutBack(PutBackFor::Check(InPlaceRefusal::Links))
        );
        assert_eq!(called.get(), 0);
        assert_eq!(version_at(&stage.installed), "old");
        assert_eq!(version_at(&good), "new");
        assert_eq!(tree(&stage.update), BACK_FROM_CHECK);
    }

    #[test]
    fn a_working_undo_is_put_back_though_refused_cannot_be_removed() {
        let stage = Stage::new("swap-refused-stays");
        let mut fake = Fake::default();
        let update = stage.update.clone();
        fake.after
            .push((4, Box::new(move || set_mode(&update, 0o555))));
        let outcome = stage.swap(&refuses, &mut fake);
        set_mode(&stage.update, 0o755);
        assert_eq!(outcome, VERSION_REFUSED);
        assert_eq!(version_at(&stage.installed), "old");
        // The removal really failed: the test proves the outcome ignores it.
        assert!(stage.update.join("refused").is_dir());
    }

    /// What `refused` holds that this call did not put there is never
    /// removed with it when the move out fails: only an empty `refused`
    /// goes.
    #[test]
    fn a_failed_move_out_removes_only_an_empty_refused() {
        let stage = Stage::new("swap-move-out-fails-keeps");
        let keep = stage.update.join("refused").join("keep");
        let mut fake = Fake {
            fail_at: vec![3],
            ..Fake::default()
        };
        let planted = keep.clone();
        fake.before
            .push((3, Box::new(move || fs::write(&planted, b"k").unwrap())));
        let outcome = stage.swap(&refuses, &mut fake);
        assert!(
            matches!(outcome, Swapped::NoAppInPlace { .. }),
            "{outcome:?}"
        );
        assert!(keep.is_file());
    }

    /// The entry at the installed path went away between the look after the
    /// refusal and the move out: the move out fails for real, and the undo
    /// that can now work is tried.
    #[test]
    fn a_bundle_gone_when_the_move_out_fails_is_followed_by_the_undo() {
        let stage = Stage::new("swap-gone-at-move-out");
        let gone = stage.root().join("gone");
        let mut fake = Fake::default();
        let (installed, to) = (stage.installed.clone(), gone.clone());
        fake.before
            .push((3, Box::new(move || fs::rename(&installed, &to).unwrap())));
        let outcome = stage.swap(&refuses, &mut fake);
        assert_eq!(outcome, VERSION_REFUSED);
        assert_eq!(version_at(&stage.installed), "old");
        assert_eq!(version_at(&gone), "new");
        assert!(holds_nothing(&stage.update.join("refused")));
    }

    #[test]
    fn the_check_runs_once_on_the_installed_path() {
        let stage = Stage::new("swap-check-once");
        let seen = std::cell::RefCell::new(Vec::new());
        let records = |app: &Path| {
            seen.borrow_mut().push(app.to_path_buf());
            Ok(())
        };
        let outcome = stage.swap(&records, &mut Fake::default());
        assert_eq!(outcome, Swapped::Done { touched: true });
        assert_eq!(
            seen.borrow().as_slice(),
            std::slice::from_ref(&stage.installed)
        );
    }

    /// The modification time of the entry at `path` itself.
    fn modified(path: &Path) -> SystemTime {
        fs::symlink_metadata(path).unwrap().modified().unwrap()
    }

    #[test]
    fn the_touch_comes_only_after_the_check_and_its_failure_stops_nothing() {
        let past = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        let stage = Stage::new("swap-touch");
        let mut fake = Fake::default();
        let installed = stage.installed.clone();
        // After the renames, which may themselves change a moved
        // directory's time.
        fake.after.push((
            2,
            Box::new(move || {
                let root = fs::File::open(&installed).unwrap();
                root.set_modified(past).unwrap();
            }),
        ));
        // Seen through a cell: an assertion in here would be caught by the
        // swap and become a refusal.
        let seen = std::cell::Cell::new(None);
        let records = |app: &Path| {
            seen.set(Some(modified(app)));
            Ok(())
        };
        let outcome = stage.swap(&records, &mut fake);
        assert_eq!(outcome, Swapped::Done { touched: true });
        assert_eq!(seen.get(), Some(past));
        assert!(modified(&stage.installed) > past);

        // Setting a time needs ownership, not write permission, so the
        // root is closed entirely to make the open for the touch fail.
        let stage = Stage::new("swap-touch-fails");
        let closes = |app: &Path| {
            set_mode(app, 0o000);
            Ok(())
        };
        let outcome = stage.swap(&closes, &mut Fake::default());
        set_mode(&stage.installed, 0o755);
        assert_eq!(outcome, Swapped::Done { touched: false });
        assert_eq!(version_at(&stage.installed), "new");
    }

    /// Every outcome's `Debug` text, as a caller may log it, holds no path: no
    /// separator at all, so neither the scratch's nor any other.
    #[test]
    fn an_outcome_prints_no_path() {
        let refusals = [
            InPlaceRefusal::Bundle(BundleRefusal::Version),
            InPlaceRefusal::Links,
            InPlaceRefusal::Panicked,
        ];
        let mut outcomes: Vec<Swapped> = [
            Unmoved::Place,
            Unmoved::NotClear,
            Unmoved::NoNewBundle,
            Unmoved::NoInstalledBundle,
            Unmoved::NoRoom,
            Unmoved::FirstRename,
        ]
        .map(Swapped::NothingMoved)
        .to_vec();
        outcomes.extend([true, false].map(|touched| Swapped::Done { touched }));
        outcomes.push(Swapped::PutBack(PutBackFor::SecondRename));
        for refusal in refusals {
            outcomes.push(Swapped::PutBack(PutBackFor::Check(refusal)));
            outcomes.push(Swapped::NoAppInPlace {
                at_path: AtPath::RefusedBundle(refusal),
            });
        }
        for at_path in [AtPath::Nothing, AtPath::Unknown] {
            outcomes.push(Swapped::NoAppInPlace { at_path });
        }
        // A real outcome too, on the stage's own paths.
        let stage = Stage::new("swap-no-path");
        outcomes.push(stage.swap(&refuses, &mut Fake::default()));
        for outcome in outcomes {
            let text = format!("{outcome:?}");
            assert!(!text.contains('/') && !text.contains('\\'), "{text}");
        }
    }

    /// The entries `tree` lists for a stand-in bundle at `at` (below the
    /// update directory).
    fn bundle(at: &str) -> Vec<String> {
        vec![
            format!("{at}/"),
            format!("{at}/Contents/"),
            format!("{at}/Contents/version"),
        ]
    }

    /// A row of the table of stops: what the installed path holds (`None`:
    /// nothing; else its version) and the update directory's tree, built
    /// from bare entries and bundles.
    fn row(
        installed: Option<&str>,
        entries: &[&str],
        bundles: &[&str],
    ) -> (Option<String>, Vec<String>) {
        let mut tree: Vec<String> = entries.iter().map(|entry| (*entry).to_owned()).collect();
        for at in bundles {
            tree.extend(bundle(at));
        }
        tree.sort();
        (installed.map(str::to_owned), tree)
    }

    /// What `stage` holds now, in a row's terms.
    fn found(stage: &Stage) -> (Option<String>, Vec<String>) {
        let installed = fs::symlink_metadata(&stage.installed)
            .is_ok()
            .then(|| version_at(&stage.installed));
        (installed, tree(&stage.update))
    }

    /// Runs a swap that must be stopped by a panic of the fake, catches
    /// the unwind, and returns what it left.
    fn stopped(
        stage: &Stage,
        check: &dyn Fn(&Path) -> Result<(), BundleRefusal>,
        mut fake: Fake,
    ) -> (Option<String>, Vec<String>) {
        let ended = panic::catch_unwind(AssertUnwindSafe(|| stage.swap(check, &mut fake)));
        assert!(ended.is_err(), "no stop: {ended:?}");
        found(stage)
    }

    /// A panic of the fake after call `at`, once its real rename is done.
    fn stop_after(at: usize) -> Fake {
        let mut fake = Fake::default();
        fake.after
            .push((at, Box::new(move || panic!("a stop after call {at}"))));
        fake
    }

    #[test]
    fn a_stop_at_each_point_leaves_what_the_table_says() {
        let new = "new/Garim.app";
        let (old, refused) = ("old/Garim.app", "refused/Garim.app");
        let at = |call| Fake {
            panic_at: Some(call),
            ..Fake::default()
        };
        let a = stopped(&Stage::new("stop-a"), &passes, at(1));
        assert_eq!(a, row(Some("old"), &["new/", "old/"], &[new]), "A");
        let b = stopped(&Stage::new("stop-b"), &passes, at(2));
        let row_b = row(None, &["new/", "old/"], &[new, old]);
        assert_eq!(b, row_b, "B");
        let in_undo = Fake {
            fail_at: vec![2],
            ..at(3)
        };
        assert_eq!(
            stopped(&Stage::new("stop-b-undo"), &passes, in_undo),
            row_b,
            "B, in the undo"
        );
        let c2 = stopped(&Stage::new("stop-c2"), &refuses, at(3));
        assert_eq!(
            c2,
            row(Some("new"), &["new/", "old/", "refused/"], &[old]),
            "C2"
        );
        let d = stopped(&Stage::new("stop-d"), &refuses, at(4));
        let row_d = row(None, &["new/", "old/", "refused/"], &[old, refused]);
        assert_eq!(d, row_d, "D");
        let e1 = stopped(&Stage::new("stop-e1"), &refuses, stop_after(4));
        let row_e1 = row(Some("old"), &["new/", "old/", "refused/"], &[refused]);
        assert_eq!(e1, row_e1, "E1");
        let e2_fake = Fake {
            fail_at: vec![2],
            ..stop_after(3)
        };
        let e2 = stopped(&Stage::new("stop-e2"), &passes, e2_fake);
        assert_eq!(e2, row(Some("old"), &["new/", "old/"], &[new]), "E2");

        // C1: a kill while the check runs leaves what the check sees; a
        // panic there would be caught and become a refusal.
        let stage = Stage::new("stop-c1");
        let seen = std::cell::RefCell::new(None);
        let records = |_: &Path| {
            *seen.borrow_mut() = Some(found(&stage));
            Ok(())
        };
        let outcome = stage.swap(&records, &mut Fake::default());
        let row_c = row(Some("new"), &["new/", "old/"], &[old]);
        assert_eq!(*seen.borrow(), Some(row_c.clone()), "C1");
        assert_eq!(outcome, Swapped::Done { touched: true });
        assert_eq!(found(&stage), row_c, "C3");
    }
}
