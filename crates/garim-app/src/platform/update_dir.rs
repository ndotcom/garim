// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's update directory and the sweep of an update's left-overs from
//! it (ADR-0029).

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Garim's update directory: `<the user's cache directory>/<bundle
/// identifier>/update` (on macOS `~/Library/Caches/me.netwalk.garim/update`).
/// `None` when the system names no cache directory. Nothing is created or
/// read; the one environment read is the one `dirs` makes.
pub(crate) fn update_dir() -> Option<PathBuf> {
    Some(
        dirs::cache_dir()?
            .join(super::self_check::APP_ID)
            .join("update"),
    )
}

/// What a sweep did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Swept {
    /// There is no update directory: nothing to do.
    Absent,
    /// The directory or the two above it are not what a sweep may delete
    /// in (a link, not a directory, open to others, of more than one owner),
    /// or the path names a `..`: nothing was touched. Or its listing
    /// failed, at the start or partway: what a sweep had already removed
    /// stays removed.
    Refused,
    /// The known names were looked for.
    Done {
        /// Entries removed.
        removed: u32,
        /// Entries of a known name that are still there: a removal failed,
        /// the entry is a directory under a zip's name, or it vanished or
        /// could not be read between the listing and its removal.
        stuck: u32,
        /// Entries of other names (a name that is not text among them),
        /// left alone.
        foreign: u32,
    },
}

/// Removes an update's left-overs from `dir` by their exact names and
/// nothing else (ADR-0029): the directories `new`, `old` and `refused`
/// (in any ASCII letter case, since a case-insensitive volume treats
/// `OLD` as the `old` an install's rename would meet) with what they hold,
/// and every file whose name `is_zip_name` (the signed name's rule)
/// accepts, with or without `.part` appended. A link at such a name is
/// unlinked itself, never followed. A `dir` with a `..` component is
/// [`Swept::Refused`] before anything is read: the parent and the
/// directory above it that the check reads would not be the two above the
/// update directory. Before anything is read in `dir`, `dir`, its parent
/// and the directory above that must pass the directory check
/// (`sweepable`); else, and when `dir` has no name, no parent's parent or
/// cannot be listed, the answer is [`Swept::Refused`] and nothing was
/// touched. A listing that fails partway is [`Swept::Refused`] too, with
/// what was removed before it removed (`remove_left_overs`). A missing
/// `dir` is [`Swept::Absent`]. Creates and writes nothing, logs nothing,
/// never panics.
pub(crate) fn sweep(dir: &Path, is_zip_name: fn(&str) -> bool) -> Swept {
    if dir.components().any(|part| part == Component::ParentDir) {
        return Swept::Refused;
    }
    let Ok((parent, dir)) = super::spelled_plainly(dir) else {
        return Swept::Refused;
    };
    match fs::symlink_metadata(&dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Swept::Absent,
        Err(_) => return Swept::Refused,
        Ok(_) => {}
    }
    let Some(grandparent) = parent.parent() else {
        return Swept::Refused;
    };
    if !may_sweep(grandparent, parent, &dir) {
        return Swept::Refused;
    }
    match fs::read_dir(&dir) {
        Ok(entries) => remove_left_overs(entries, is_zip_name),
        Err(_) => Swept::Refused,
    }
}

/// What a name in the update directory is to the sweep.
enum Known {
    /// `new`, `old` or `refused`: removed with what it holds.
    Directory,
    /// A signed zip's name, or one with `.part` appended: a file.
    Zip,
}

/// What `name` is to the sweep; `None` for a name it leaves alone. The
/// three directory names ignore ASCII case; a zip's name is the signed
/// name's rule exactly, so `X.ZIP` is not one.
fn known(name: &str, is_zip_name: fn(&str) -> bool) -> Option<Known> {
    if ["new", "old", "refused"]
        .iter()
        .any(|known| name.eq_ignore_ascii_case(known))
    {
        Some(Known::Directory)
    } else if is_zip_name(name) || name.strip_suffix(".part").is_some_and(is_zip_name) {
        Some(Known::Zip)
    } else {
        None
    }
}

/// Removes the entries of `entries` that have a known name. Every path
/// removed is the listed directory joined with one entry's own name. The
/// standard library ends a listing at its first error, so the entries
/// after it are never seen: such an error makes the answer
/// [`Swept::Refused`], with what was removed before it removed. No test
/// produces that error, since none can make a listing fail partway on
/// purpose.
fn remove_left_overs(entries: fs::ReadDir, is_zip_name: fn(&str) -> bool) -> Swept {
    let (mut removed, mut stuck, mut foreign) = (0_u32, 0_u32, 0_u32);
    for entry in entries {
        let Ok(entry) = entry else {
            return Swept::Refused;
        };
        let name = entry.file_name();
        let gone = match name.to_str().and_then(|name| known(name, is_zip_name)) {
            Some(Known::Directory) => remove_left_over_dir(&entry.path()),
            Some(Known::Zip) => remove_left_over_file(&entry.path()),
            None => {
                foreign = foreign.saturating_add(1);
                continue;
            }
        };
        if gone {
            removed = removed.saturating_add(1);
        } else {
            stuck = stuck.saturating_add(1);
        }
    }
    Swept::Done {
        removed,
        stuck,
        foreign,
    }
}

/// `new`, `old` or `refused`: a real directory with its tree
/// ([`remove_tree`], which follows no link in it), anything else unlinked
/// itself. Whether it is gone.
fn remove_left_over_dir(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => remove_tree(path),
        Ok(_) => fs::remove_file(path).is_ok(),
        Err(_) => false,
    }
}

/// Removes the real directory at `path` with its tree, following no link,
/// and answers whether that removal succeeded. When the first
/// `remove_dir_all` fails, every real directory of the tree, `path`'s own
/// included, is given mode 0700 (Unix) and the removal is tried once more:
/// an unpacked archive keeps the modes it carries, so a crafted one can hold
/// a directory nobody may list or change, and such a tree would otherwise
/// stay and block every later unpack and sweep (ADR-0029). The mode is set
/// only on what `symlink_metadata` calls a directory, never on a link, so
/// nothing outside the tree changes. Call it only on a path whose place a
/// caller has checked: `new`, `old` or `refused` in the update directory
/// (this module's sweep), or an entry of the CoreML cache directory
/// (`coreml_cache`, which checks that it is a real directory first).
/// The second pass reopens mode bits only: what an access control list or
/// a file flag forbids stays forbidden, and the tree is then left (the
/// sweep counts it stuck; a later unpack finds `new` and refuses). Such a
/// tree can come only from an archive that passed the release's signature
/// and hash checks, or from the user's own processes. Best effort: a
/// failure of the second pass is the answer `false`; never panics, logs
/// nothing.
pub(crate) fn remove_tree(path: &Path) -> bool {
    if fs::remove_dir_all(path).is_ok() {
        return true;
    }
    reopen_tree(path);
    fs::remove_dir_all(path).is_ok()
}

/// Gives every real directory of the tree at `root` mode 0700, each before
/// it is listed, with a stack of its own (no recursion, so no depth can
/// exhaust the thread's stack). Links and files are left alone: setting a
/// mode follows a link. Every failure is skipped.
#[cfg(unix)]
fn reopen_tree(root: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let is_dir = fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_dir());
        if !is_dir {
            continue;
        }
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o700));
        if let Ok(entries) = fs::read_dir(&path) {
            stack.extend(entries.flatten().map(|entry| entry.path()));
        }
    }
}

/// No mode bars an owner's removal here; nothing to reopen.
#[cfg(not(unix))]
fn reopen_tree(_: &Path) {}

/// A zip's name: unlinked when it is not a directory (a signed zip is a
/// file and nothing of Garim's makes a directory of that name, so such a
/// directory is left). Whether it is gone.
fn remove_left_over_file(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_dir() => fs::remove_file(path).is_ok(),
        _ => false,
    }
}

/// Whether the update directory `dir`, its `parent` and the `grandparent`
/// it lies in are what a sweep may delete in. Reads the three entries
/// themselves, not what a link at them points to; any read that fails is a
/// refusal.
#[cfg(unix)]
fn may_sweep(grandparent: &Path, parent: &Path, dir: &Path) -> bool {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let facts = |path: &Path| {
        fs::symlink_metadata(path).ok().map(|meta| Facts {
            is_dir: meta.file_type().is_dir(),
            uid: meta.uid(),
            mode: meta.permissions().mode(),
        })
    };
    match (facts(grandparent), facts(parent), facts(dir)) {
        (Some(grand), Some(parent), Some(dir)) => sweepable(grand, parent, dir),
        _ => false,
    }
}

/// See the Unix arm. Here only that the three are real directories (a link
/// or junction is not): no owner or access list is read. Windows' sweep
/// comes here, for `%LOCALAPPDATA%\me.netwalk.garim\update` under the
/// user's own profile.
#[cfg(not(unix))]
fn may_sweep(grandparent: &Path, parent: &Path, dir: &Path) -> bool {
    [grandparent, parent, dir]
        .iter()
        .all(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()))
}

/// What the directory check reads of one entry.
#[cfg(unix)]
#[derive(Clone, Copy, Debug)]
struct Facts {
    /// A real directory (a link is not).
    is_dir: bool,
    uid: u32,
    mode: u32,
}

/// The directory check, pure: all three are real directories, `dir` has no
/// group or other bit, `parent` and `grand` no group or other write bit,
/// and one owner holds all three. So nobody but that owner (and the
/// superuser) can rename or replace any of them between the check and the
/// removals, which look the path up again. That the owner is the user is
/// not proven here: the product's path lies under the user's own home,
/// whose upper levels another user cannot own, and a listing of a
/// directory closed to all but its owner fails for anyone else. Not
/// covered: the superuser; an access control list that gives this user
/// rights in another user's directory (modes and owners are read, not
/// lists); a home or `~/Library` the user opened to others above the three
/// levels; and a `HOME` that points into another user's tree (whoever sets
/// the process's environment controls the process already).
#[cfg(unix)]
fn sweepable(grand: Facts, parent: Facts, dir: Facts) -> bool {
    let real = grand.is_dir && parent.is_dir && dir.is_dir;
    let private = dir.mode & 0o077 == 0;
    let closed = parent.mode & 0o022 == 0 && grand.mode & 0o022 == 0;
    let one_owner = dir.uid == parent.uid && parent.uid == grand.uid;
    real && private && closed && one_owner
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::instance::tests::Scratch;

    /// A scratch directory and the update directory three levels below it,
    /// `<scratch>/caches/<id>/update`, all made by the test with modes the
    /// sweep accepts; `<scratch>/caches` is the grandparent. Every sweep in
    /// these tests is of such a directory and nothing else.
    fn update_dir_in(name: &str) -> (Scratch, PathBuf) {
        let scratch = Scratch::new(name);
        let caches = scratch.dir().join("caches");
        let dir = caches.join("me.netwalk.garim").join("update");
        fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            unix::set_mode(&caches, 0o755);
            unix::set_mode(dir.parent().unwrap(), 0o700);
            unix::set_mode(&dir, 0o700);
        }
        (scratch, dir)
    }

    fn swept(dir: &Path) -> Swept {
        sweep(
            dir,
            crate::updater::update_file_rule(crate::updater::Target::MacosArm64),
        )
    }

    /// Windows' sweep is this sweep with the Setup's name rule: it deletes
    /// what carries a Setup's name (and `.part`), leaves every other name,
    /// moves and renames nothing, and leaves the directory. A Setup's name
    /// it cannot delete (here a directory under that name; on Windows also
    /// a file held open) stays and makes the sweep not clean.
    #[test]
    fn the_windows_sweep_deletes_and_never_renames() {
        let (_scratch, dir) = update_dir_in("windows");
        for file in [
            "Garim-1.0.2-windows-x64-setup.exe",
            "Garim-1.0.2-windows-arm64-setup.exe.part",
            "Garim-1.0.2-macos-arm64.zip",
            "notes.txt",
            "a.EXE",
            "a.exe.part.part",
        ] {
            fs::write(dir.join(file), b"x").unwrap();
        }
        fs::create_dir(dir.join("stuck.exe")).unwrap();
        fs::write(dir.join("stuck.exe").join("inside"), b"x").unwrap();
        // macOS's names: nothing on Windows makes them, and the shared
        // sweep removes such a directory with its tree there too, in any
        // letter case.
        for known in ["new", "OLD"] {
            fs::create_dir(dir.join(known)).unwrap();
            fs::write(dir.join(known).join("inside"), b"x").unwrap();
        }
        #[cfg(windows)]
        let held = {
            fs::write(dir.join("held.exe"), b"x").unwrap();
            super::super::open_held(&dir.join("held.exe")).unwrap()
        };
        let rule = crate::updater::update_file_rule(crate::updater::Target::WindowsX64);
        let result = sweep(&dir, rule);
        #[cfg(windows)]
        {
            drop(held);
            assert_eq!(result, done(4, 2, 4));
        }
        #[cfg(not(windows))]
        assert_eq!(result, done(4, 1, 4));
        let mut left = vec![
            "Garim-1.0.2-macos-arm64.zip",
            "a.EXE",
            "a.exe.part.part",
            "notes.txt",
            "stuck.exe",
        ];
        if cfg!(windows) {
            left.push("held.exe");
            left.sort_unstable();
        }
        assert!(dir.is_dir());
        assert_eq!(names(&dir), left);
        assert!(dir.join("stuck.exe").join("inside").is_file());
        assert!(!dir.join("new").exists());
        assert!(!dir.join("OLD").exists());
    }

    /// The names in `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn done(removed: u32, stuck: u32, foreign: u32) -> Swept {
        Swept::Done {
            removed,
            stuck,
            foreign,
        }
    }

    /// Inspects the returned path only: nothing at it is read or swept.
    #[test]
    fn the_update_directory_is_the_bundle_identifiers_update_folder_in_the_cache_directory() {
        let dir = update_dir().unwrap();
        assert!(dir.ends_with(Path::new(super::super::self_check::APP_ID).join("update")));
        assert_eq!(
            dir.parent().and_then(Path::parent),
            dirs::cache_dir().as_deref()
        );
    }

    #[test]
    fn no_directory_is_absent_and_nothing_is_made() {
        let (_scratch, dir) = update_dir_in("absent");
        fs::remove_dir(&dir).unwrap();
        assert_eq!(swept(&dir), Swept::Absent);
        assert!(names(dir.parent().unwrap()).is_empty());
    }

    #[test]
    fn the_sweep_removes_only_its_known_names() {
        let (_scratch, dir) = update_dir_in("known");
        fs::create_dir_all(dir.join("new").join("Garim.app").join("Contents")).unwrap();
        fs::write(
            dir.join("new").join("Garim.app").join("Contents").join("x"),
            b"x",
        )
        .unwrap();
        fs::create_dir(dir.join("old")).unwrap();
        fs::create_dir(dir.join("refused")).unwrap();
        for file in [
            "Garim-0.1.1-macos-arm64.zip",
            "Garim-0.1.1-macos-arm64.zip.part",
            ".zip",
            "notes.txt",
            "new.txt",
            "zip",
            "a.zip.part.part",
            "A.ZIP",
        ] {
            fs::write(dir.join(file), b"x").unwrap();
        }
        fs::create_dir(dir.join("keep")).unwrap();
        assert_eq!(swept(&dir), done(6, 0, 6));
        assert_eq!(
            names(&dir),
            [
                "A.ZIP",
                "a.zip.part.part",
                "keep",
                "new.txt",
                "notes.txt",
                "zip"
            ]
        );
    }

    #[test]
    fn a_directory_named_like_a_zip_is_left_and_counted_stuck() {
        let (_scratch, dir) = update_dir_in("zip-dir");
        fs::create_dir(dir.join("x.zip")).unwrap();
        fs::write(dir.join("x.zip").join("inside"), b"x").unwrap();
        assert_eq!(swept(&dir), done(0, 1, 0));
        assert!(dir.join("x.zip").join("inside").is_file());
    }

    #[test]
    fn a_directory_named_like_a_part_file_is_left_and_counted_stuck() {
        let (_scratch, dir) = update_dir_in("part-dir");
        fs::create_dir(dir.join("x.zip.part")).unwrap();
        assert_eq!(swept(&dir), done(0, 1, 0));
        assert!(dir.join("x.zip.part").is_dir());
    }

    /// With `..` the parent and grandparent the check reads are not the
    /// two directories above the update directory: `<id>/x/..` and
    /// `<id>/x` stand where `<id>` and `caches` should.
    #[test]
    fn a_path_with_a_parent_component_is_refused() {
        let (_scratch, dir) = update_dir_in("parent-component");
        let parent = dir.parent().unwrap();
        fs::create_dir(parent.join("x")).unwrap();
        fs::create_dir(dir.join("old")).unwrap();
        let spelled = parent.join("x").join("..").join("update");
        assert_eq!(swept(&spelled), Swept::Refused);
        assert!(dir.join("old").is_dir());
    }

    #[test]
    fn an_empty_update_directory_is_done_with_nothing() {
        let (_scratch, dir) = update_dir_in("empty");
        assert_eq!(swept(&dir), done(0, 0, 0));
        assert!(dir.is_dir());
    }

    #[test]
    fn a_file_named_new_is_removed() {
        let (_scratch, dir) = update_dir_in("file-new");
        fs::write(dir.join("new"), b"x").unwrap();
        assert_eq!(swept(&dir), done(1, 0, 0));
        assert!(names(&dir).is_empty());
    }

    #[test]
    fn a_left_over_directory_under_another_case_is_removed() {
        let (_scratch, dir) = update_dir_in("case");
        fs::create_dir(dir.join("OLD")).unwrap();
        fs::write(dir.join("OLD").join("x"), b"x").unwrap();
        fs::create_dir(dir.join("New")).unwrap();
        assert_eq!(swept(&dir), done(2, 0, 0));
        assert!(names(&dir).is_empty());
    }

    #[test]
    fn a_file_where_the_directory_should_be_is_refused() {
        let (_scratch, dir) = update_dir_in("file-for-dir");
        fs::remove_dir(&dir).unwrap();
        fs::write(&dir, b"x").unwrap();
        assert_eq!(swept(&dir), Swept::Refused);
        assert!(dir.is_file());
    }

    /// Another user's directory cannot be made in a test without root,
    /// which is why the comparison is a pure function.
    #[cfg(unix)]
    #[test]
    fn one_owner_must_hold_all_three() {
        let dir = |uid, mode| Facts {
            is_dir: true,
            uid,
            mode,
        };
        let not_dir = |uid, mode| Facts {
            is_dir: false,
            uid,
            mode,
        };
        let me = 501;
        let ok = (dir(me, 0o755), dir(me, 0o700), dir(me, 0o700));
        assert!(sweepable(ok.0, ok.1, ok.2));
        assert!(sweepable(dir(me, 0o700), dir(me, 0o755), dir(me, 0o700)));
        let refused = [
            // Another owner at one level.
            (dir(0, 0o755), dir(me, 0o700), dir(me, 0o700)),
            (dir(me, 0o755), dir(0, 0o700), dir(me, 0o700)),
            (dir(me, 0o755), dir(me, 0o700), dir(0, 0o700)),
            // The update directory open to others in any way.
            (dir(me, 0o755), dir(me, 0o700), dir(me, 0o704)),
            (dir(me, 0o755), dir(me, 0o700), dir(me, 0o740)),
            (dir(me, 0o755), dir(me, 0o700), dir(me, 0o701)),
            // A parent or grandparent writable by group or others.
            (dir(me, 0o755), dir(me, 0o720), dir(me, 0o700)),
            (dir(me, 0o755), dir(me, 0o702), dir(me, 0o700)),
            (dir(me, 0o775), dir(me, 0o700), dir(me, 0o700)),
            (dir(me, 0o1777), dir(me, 0o700), dir(me, 0o700)),
            // Not a directory at one level.
            (not_dir(me, 0o755), dir(me, 0o700), dir(me, 0o700)),
            (dir(me, 0o755), not_dir(me, 0o700), dir(me, 0o700)),
            (dir(me, 0o755), dir(me, 0o700), not_dir(me, 0o700)),
        ];
        for (at, (grand, parent, own)) in refused.into_iter().enumerate() {
            assert!(!sweepable(grand, parent, own), "case {at}");
        }
    }

    /// The tests that need modes, owners or links. A test that changes a
    /// mode restores it before its scratch directory is dropped.
    #[cfg(unix)]
    mod unix {
        use std::fs;
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        use std::path::{Path, PathBuf};

        use super::super::Swept;
        use super::{done, names, swept, update_dir_in};

        pub(super) fn set_mode(path: &Path, mode: u32) {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }

        /// The update directory with an `old/` holding a file, to show
        /// that a refused sweep removed nothing.
        fn with_old(dir: &Path) -> PathBuf {
            fs::create_dir(dir.join("old")).unwrap();
            let kept = dir.join("old").join("kept");
            fs::write(&kept, b"x").unwrap();
            kept
        }

        #[test]
        fn a_link_named_like_a_left_over_is_unlinked_and_its_target_kept() {
            let (scratch, dir) = update_dir_in("link-left-over");
            let outside = scratch.dir().join("outside");
            fs::create_dir(&outside).unwrap();
            fs::write(outside.join("kept"), b"x").unwrap();
            let outside_file = scratch.dir().join("outside.zip");
            fs::write(&outside_file, b"x").unwrap();
            symlink(&outside, dir.join("old")).unwrap();
            symlink(&outside_file, dir.join("x.zip")).unwrap();
            assert_eq!(swept(&dir), done(2, 0, 0));
            assert!(names(&dir).is_empty());
            assert!(outside.join("kept").is_file());
            assert!(outside_file.is_file());
        }

        #[test]
        fn a_link_named_refused_to_a_file_outside_is_unlinked_and_the_file_kept() {
            let (scratch, dir) = update_dir_in("link-refused");
            let outside = scratch.dir().join("outside");
            fs::write(&outside, b"x").unwrap();
            symlink(&outside, dir.join("refused")).unwrap();
            assert_eq!(swept(&dir), done(1, 0, 0));
            assert!(names(&dir).is_empty());
            assert!(outside.is_file());
        }

        #[test]
        fn an_update_directory_that_is_a_link_is_refused_and_nothing_is_removed() {
            let (_scratch, dir) = update_dir_in("dir-link");
            let real = dir.parent().unwrap().join("real");
            fs::create_dir(&real).unwrap();
            set_mode(&real, 0o700);
            let kept = with_old(&real);
            fs::remove_dir(&dir).unwrap();
            symlink(&real, &dir).unwrap();
            assert_eq!(swept(&dir), Swept::Refused);
            assert!(kept.is_file());
        }

        #[test]
        fn a_parent_that_is_a_link_is_refused() {
            let (_scratch, dir) = update_dir_in("parent-link");
            let parent = dir.parent().unwrap();
            let caches = parent.parent().unwrap();
            let real = caches.join("real");
            fs::rename(parent, &real).unwrap();
            symlink(&real, parent).unwrap();
            let kept = with_old(&dir);
            assert_eq!(swept(&dir), Swept::Refused);
            assert!(kept.is_file());
        }

        /// POSIX resolves a path that ends in a slash, or in `/.`, through
        /// a link, so such a spelling must not let a link pass as the
        /// directory.
        #[test]
        fn a_path_named_with_a_trailing_slash_cannot_hide_a_link() {
            let (_scratch, dir) = update_dir_in("trailing-slash");
            let real = dir.parent().unwrap().join("real");
            fs::create_dir(&real).unwrap();
            set_mode(&real, 0o700);
            let kept = with_old(&real);
            fs::remove_dir(&dir).unwrap();
            symlink(&real, &dir).unwrap();
            for spelled in [
                PathBuf::from(format!("{}/", dir.display())),
                PathBuf::from(format!("{}/.", dir.display())),
            ] {
                assert_eq!(swept(&spelled), Swept::Refused, "{}", spelled.display());
            }
            assert!(kept.is_file());
        }

        #[test]
        fn an_update_directory_open_to_others_is_refused() {
            let (_scratch, dir) = update_dir_in("dir-open");
            let kept = with_old(&dir);
            set_mode(&dir, 0o755);
            assert_eq!(swept(&dir), Swept::Refused);
            assert!(kept.is_file());
            set_mode(&dir, 0o700);
            assert_eq!(swept(&dir), done(1, 0, 0));
        }

        #[test]
        fn a_parent_writable_by_others_is_refused() {
            let (_scratch, dir) = update_dir_in("parent-open");
            let kept = with_old(&dir);
            let parent = dir.parent().unwrap();
            set_mode(parent, 0o777);
            assert_eq!(swept(&dir), Swept::Refused);
            assert!(kept.is_file());
            set_mode(parent, 0o755);
            assert_eq!(swept(&dir), done(1, 0, 0));
        }

        #[test]
        fn a_grandparent_writable_by_others_is_refused() {
            let (_scratch, dir) = update_dir_in("grandparent-open");
            let kept = with_old(&dir);
            let caches = dir.parent().unwrap().parent().unwrap();
            set_mode(caches, 0o777);
            assert_eq!(swept(&dir), Swept::Refused);
            assert!(kept.is_file());
            set_mode(caches, 0o755);
            assert_eq!(swept(&dir), done(1, 0, 0));
        }

        #[test]
        fn an_update_directory_that_cannot_be_listed_is_refused() {
            let (_scratch, dir) = update_dir_in("unlisted");
            let kept = with_old(&dir);
            set_mode(&dir, 0o300);
            let result = swept(&dir);
            set_mode(&dir, 0o700);
            assert_eq!(result, Swept::Refused);
            assert!(kept.is_file());
        }

        /// Gives every directory in `dirs` that still exists mode 0700, so
        /// that a failed test leaves no scratch directory its drop cannot
        /// remove.
        fn reopen(dirs: &[&Path]) {
            for dir in dirs {
                let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
            }
        }

        #[test]
        fn a_closed_left_over_is_removed_by_the_second_pass() {
            let (_scratch, dir) = update_dir_in("closed-left-over");
            let old = dir.join("old");
            let read_only = old.join("read-only");
            let shut = old.join("shut");
            for closed in [&read_only, &shut] {
                fs::create_dir_all(closed).unwrap();
                fs::write(closed.join("x"), b"x").unwrap();
            }
            set_mode(&read_only, 0o500);
            set_mode(&shut, 0o000);
            let result = swept(&dir);
            reopen(&[&read_only, &shut]);
            assert_eq!(result, done(1, 0, 0));
            assert!(names(&dir).is_empty());
        }

        #[test]
        fn a_tree_with_closed_directories_is_still_removed() {
            let (scratch, dir) = update_dir_in("closed-tree");
            let outside = scratch.dir().join("outside");
            fs::create_dir(&outside).unwrap();
            fs::write(outside.join("kept"), b"x").unwrap();
            set_mode(&outside, 0o750);
            let root = dir.join("new");
            let shut = root.join("shut");
            let read_only = root.join("a").join("read-only");
            for closed in [&shut, &read_only] {
                fs::create_dir_all(closed).unwrap();
                fs::write(closed.join("x"), b"x").unwrap();
            }
            symlink(&outside, read_only.join("link")).unwrap();
            set_mode(&shut, 0o000);
            set_mode(&read_only, 0o500);
            set_mode(&root, 0o000);
            let gone = super::super::remove_tree(&root);
            reopen(&[&root, &shut, &read_only]);
            assert!(gone);
            assert!(fs::symlink_metadata(&root).is_err());
            assert!(outside.join("kept").is_file());
            let mode = fs::metadata(&outside).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o750);
        }

        /// APFS refuses a file name that is not UTF-8, so this runs on the
        /// other Unix systems.
        #[cfg(not(target_os = "macos"))]
        #[test]
        fn a_name_that_is_not_text_is_foreign() {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt as _;
            let (_scratch, dir) = update_dir_in("not-text");
            let name = OsStr::from_bytes(b"old\xff.zip");
            fs::write(dir.join(name), b"x").unwrap();
            assert_eq!(swept(&dir), done(0, 0, 1));
            assert!(dir.join(name).is_file());
        }
    }
}
