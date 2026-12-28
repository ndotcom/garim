// SPDX-License-Identifier: GPL-3.0-or-later
//! The CoreML provider's cache directory (ADR-0028, amendment of
//! 2026-12-14; ADR-0007's amendment): `coreml/` under Garim's per-user
//! cache directory, beside the update's directory and never inside it,
//! with ONE entry whose name carries the model's hash and every setting
//! that changes the compiled form, because ONNX Runtime keys its own cache
//! by the model's tensor names only.
//!
//! Only this module makes, lists or removes anything there; it touches
//! nothing above `coreml/`. Everything here is best effort and logs
//! nothing: the caller logs kinds and counts, never a name or a path.
//!
//! Apple's runtime keeps a cache of its own beside this one, named for the
//! process; Garim neither names nor removes it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The ONNX Runtime version the packages carry, pinned in
/// `scripts/fetch_onnxruntime.py` (a test ties the two). The library's own
/// version is not read at run time: `ort` offers only a build string that
/// can panic on unexpected text.
pub(crate) const ONNXRUNTIME_VERSION: &str = "1.31.0";

/// The `ort` crate's version, pinned in the root `Cargo.toml` (a test ties
/// the two). Raising it means reading `ort::ErrorCode` again: the `?code`
/// entry of the log-line scan's allow-list (`DEBUG_ALLOWED` in `main.rs`)
/// holds only while that enum's variants carry no field.
pub(crate) const ORT_CRATE_VERSION: &str = "2.0.0-rc.15";

/// `<the user's cache directory>/<bundle identifier>/coreml` (on macOS
/// `~/Library/Caches/me.netwalk.garim/coreml`); `None` when the system
/// names no cache directory. Nothing is created or read.
pub(crate) fn coreml_dir() -> Option<PathBuf> {
    Some(
        dirs::cache_dir()?
            .join(super::self_check::APP_ID)
            .join("coreml"),
    )
}

/// The entry's name for the model of `model_sha256`: the hash's first 32
/// hex digits, the model format and compute units the provider is asked
/// for, the pinned ONNX Runtime version, the `ort` crate's version and
/// Garim's own. An entry can then only have been written for those bytes
/// under those settings.
pub(crate) fn entry_name(model_sha256: &[u8; 32]) -> String {
    let hash: String = model_sha256[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!(
        "{hash}-mlprogram-cpuandgpu-ort{ONNXRUNTIME_VERSION}-{ORT_CRATE_VERSION}-{}",
        env!("CARGO_PKG_VERSION")
    )
}

/// Makes `coreml` (and Garim's cache directory above it) and the entry
/// `name` in it, each for the user only where they are made
/// (`make_private_dir`), and answers the entry's path. Refuses with
/// `InvalidData` when Garim's cache directory, `coreml` or the entry is
/// not a real directory (a link among them would move the entry, and the
/// sweep, elsewhere); each is checked before anything is made in it.
pub(crate) fn make_entry(coreml: &Path, name: &str) -> io::Result<PathBuf> {
    let garims = coreml.parent().unwrap_or(coreml);
    for path in [garims, coreml] {
        if fs::symlink_metadata(path).is_ok() {
            real_dir(path)?;
        }
    }
    super::make_private_dir(coreml)?;
    real_dir(garims)?;
    real_dir(coreml)?;
    let entry = coreml.join(name);
    super::make_private_dir(&entry)?;
    real_dir(&entry)?;
    Ok(entry)
}

/// `InvalidData` unless `path` is a directory itself, not a link.
fn real_dir(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.file_type().is_dir() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a real directory",
        ))
    }
}

/// What a sweep did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sweep {
    /// Siblings removed.
    pub(crate) removed: u32,
    /// Siblings still there: their removal failed.
    pub(crate) left: u32,
}

/// Removes every entry of `coreml` but `keep`: a real directory with its
/// tree (`remove_tree`), anything else (a file, a link) unlinked itself,
/// so a link is never followed; a file a user put there is removed too. A
/// sibling that cannot be removed is left and counted. A missing or
/// unlistable `coreml` sweeps nothing, and so does one that is not a real
/// directory or whose parent (Garim's cache directory) is not: checked
/// here, before anything is listed, whatever the caller checked before.
pub(crate) fn sweep_siblings(coreml: &Path, keep: &str) -> Sweep {
    let mut sweep = Sweep {
        removed: 0,
        left: 0,
    };
    let garims = coreml.parent().unwrap_or(coreml);
    if real_dir(garims).is_err() || real_dir(coreml).is_err() {
        return sweep;
    }
    let Ok(entries) = fs::read_dir(coreml) else {
        return sweep;
    };
    for entry in entries.flatten() {
        if entry.file_name() == keep {
            continue;
        }
        if remove_entry(&entry.path()) {
            sweep.removed = sweep.removed.saturating_add(1);
        } else {
            sweep.left = sweep.left.saturating_add(1);
        }
    }
    sweep
}

/// Removes `path`: a real directory with its tree, anything else unlinked
/// itself. Whether it is gone. `path` must be an entry inside `coreml`
/// (the one [`make_entry`] answered, or one [`sweep_siblings`] listed):
/// nothing here checks where it lies.
pub(crate) fn remove_entry(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => super::update_dir::remove_tree(path),
        Ok(_) => fs::remove_file(path).is_ok(),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::instance::tests::Scratch;

    const HASH: [u8; 32] = [
        0xba, 0x51, 0x08, 0x2d, 0x36, 0x68, 0x9b, 0x9e, 0x2a, 0x27, 0xee, 0x46, 0x85, 0x16, 0x1f,
        0x03, 0xd0, 0x3c, 0x66, 0x4c, 0xa6, 0x08, 0xf0, 0xce, 0x33, 0x66, 0x9a, 0x8b, 0xab, 0x3b,
        0x53, 0xfa,
    ];

    /// `<scratch>/caches/me.netwalk.garim/coreml`, with `caches` made.
    fn coreml_in(scratch: &Scratch) -> PathBuf {
        let caches = scratch.dir().join("caches");
        fs::create_dir_all(&caches).unwrap();
        caches.join("me.netwalk.garim").join("coreml")
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_entry_name_is_the_hash_and_the_settings() {
        assert_eq!(
            entry_name(&HASH),
            format!(
                "ba51082d36689b9e2a27ee4685161f03-mlprogram-cpuandgpu-ort{ONNXRUNTIME_VERSION}-\
                 {ORT_CRATE_VERSION}-{}",
                env!("CARGO_PKG_VERSION")
            )
        );
    }

    #[test]
    fn another_model_gives_another_name() {
        let mut other = HASH;
        other[15] ^= 1;
        assert_ne!(entry_name(&other), entry_name(&HASH));
    }

    /// Lines of a repository file, from text read with either line ending:
    /// a Windows checkout has CRLF.
    fn repository_lines(path: &str) -> Vec<Vec<String>> {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path);
        let text = fs::read_to_string(file).unwrap().replace("\r\n", "\n");
        ["\n", "\r\n"]
            .iter()
            .map(|ending| {
                text.replace('\n', ending)
                    .lines()
                    .map(|line| line.trim_end_matches('\r').to_owned())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn the_pinned_runtime_version_is_the_fetch_scripts() {
        for lines in repository_lines("scripts/fetch_onnxruntime.py") {
            let pinned: Vec<&String> = lines
                .iter()
                .filter(|line| line.starts_with("VERSION = "))
                .collect();
            assert_eq!(
                pinned,
                [&format!("VERSION = \"{ONNXRUNTIME_VERSION}\"")],
                "the fetch script's pin"
            );
        }
    }

    #[test]
    fn the_ort_crate_version_is_the_workspaces() {
        for lines in repository_lines("Cargo.toml") {
            let ort: Vec<&String> = lines
                .iter()
                .filter(|line| line.starts_with("ort = "))
                .collect();
            assert_eq!(ort.len(), 1, "{ort:?}");
            let pin = format!("ort = {{ version = \"={ORT_CRATE_VERSION}\",");
            assert!(ort[0].starts_with(&pin), "{}", ort[0]);
        }
    }

    /// The factory's directory is a sibling of the update's, under the same
    /// cache directory of Garim's, and never inside it.
    #[test]
    fn the_cache_directory_is_beside_update_and_never_inside_it() {
        let (Some(coreml), Some(update)) = (coreml_dir(), super::super::update_dir::update_dir())
        else {
            println!("skipped: this system names no cache directory");
            return;
        };
        assert_eq!(coreml.parent(), update.parent());
        assert!(
            coreml.ends_with("me.netwalk.garim/coreml"),
            "{}",
            coreml.display()
        );
        assert!(!coreml.starts_with(&update));
    }

    #[test]
    fn an_entry_is_made_with_its_parents() {
        let scratch = Scratch::new("coreml-make");
        let coreml = coreml_in(&scratch);
        let entry = make_entry(&coreml, "e").unwrap();
        assert_eq!(entry, coreml.join("e"));
        assert!(entry.is_dir());
        // Again: what is there is accepted.
        assert_eq!(make_entry(&coreml, "e").unwrap(), entry);
    }

    #[test]
    fn the_sweep_removes_every_other_entry_and_keeps_the_expected_one() {
        let scratch = Scratch::new("coreml-sweep");
        let coreml = coreml_in(&scratch);
        let entry = make_entry(&coreml, "kept").unwrap();
        fs::write(entry.join("inside"), b"x").unwrap();
        fs::create_dir_all(coreml.join("stale").join("deep")).unwrap();
        fs::write(coreml.join("stale").join("deep").join("f"), b"x").unwrap();
        fs::write(coreml.join("stale-file"), b"x").unwrap();
        assert_eq!(
            sweep_siblings(&coreml, "kept"),
            Sweep {
                removed: 2,
                left: 0
            }
        );
        assert_eq!(names(&coreml), ["kept"]);
        assert_eq!(names(&entry), ["inside"]);
    }

    #[test]
    fn a_missing_coreml_directory_sweeps_nothing() {
        let scratch = Scratch::new("coreml-none");
        let coreml = coreml_in(&scratch);
        assert_eq!(
            sweep_siblings(&coreml, "kept"),
            Sweep {
                removed: 0,
                left: 0
            }
        );
        assert!(!coreml.exists());
    }

    #[test]
    fn a_failed_entry_is_removed_with_what_it_holds() {
        let scratch = Scratch::new("coreml-remove");
        let coreml = coreml_in(&scratch);
        let entry = make_entry(&coreml, "e").unwrap();
        fs::create_dir(entry.join("compiled")).unwrap();
        fs::write(entry.join("compiled").join("model"), b"x").unwrap();
        assert!(remove_entry(&entry));
        assert!(!entry.exists());
        assert!(coreml.is_dir());
    }

    #[cfg(unix)]
    mod unix {
        use std::fs;
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        use std::path::Path;

        use super::super::*;
        use super::{Scratch, coreml_in, names};

        fn mode(path: &Path) -> u32 {
            fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
        }

        fn set_mode(path: &Path, mode: u32) {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }

        #[test]
        fn an_entry_and_its_parents_are_private_to_the_user() {
            let scratch = Scratch::new("coreml-modes");
            let coreml = coreml_in(&scratch);
            let entry = make_entry(&coreml, "e").unwrap();
            assert_eq!(mode(&entry), 0o700);
            assert_eq!(mode(&coreml), 0o700);
            assert_eq!(mode(coreml.parent().unwrap()), 0o700);
        }

        /// A link at `coreml/` (or at Garim's cache directory) would put the
        /// entry, and the sweep, somewhere else: refused, and nothing is
        /// made where it points.
        #[test]
        fn a_link_on_the_way_is_refused() {
            let scratch = Scratch::new("coreml-link");
            let coreml = coreml_in(&scratch);
            let outside = scratch.dir().join("outside");
            fs::create_dir_all(&outside).unwrap();
            fs::create_dir_all(coreml.parent().unwrap()).unwrap();
            symlink(&outside, &coreml).unwrap();
            assert!(make_entry(&coreml, "e").is_err());
            assert!(names(&outside).is_empty());
            fs::remove_file(&coreml).unwrap();
            fs::remove_dir(coreml.parent().unwrap()).unwrap();
            symlink(&outside, coreml.parent().unwrap()).unwrap();
            assert!(make_entry(&coreml, "e").is_err());
            assert!(names(&outside).is_empty());
        }

        #[test]
        fn an_entry_that_is_a_link_is_refused() {
            let scratch = Scratch::new("coreml-entry-link");
            let coreml = coreml_in(&scratch);
            let outside = scratch.dir().join("outside");
            fs::create_dir_all(&outside).unwrap();
            make_entry(&coreml, "other").unwrap();
            symlink(&outside, coreml.join("e")).unwrap();
            assert!(make_entry(&coreml, "e").is_err());
        }

        /// A `coreml` that is a link (or a link at Garim's cache directory
        /// above it) is not listed: nothing where it points is removed and
        /// the sweep reports nothing.
        #[test]
        fn the_sweep_lists_nothing_through_a_link() {
            let scratch = Scratch::new("coreml-sweep-through-link");
            let coreml = coreml_in(&scratch);
            let outside = scratch.dir().join("outside");
            fs::create_dir_all(outside.join("dir")).unwrap();
            fs::write(outside.join("theirs"), b"x").unwrap();
            fs::create_dir_all(coreml.parent().unwrap()).unwrap();
            symlink(&outside, &coreml).unwrap();
            let none = Sweep {
                removed: 0,
                left: 0,
            };
            assert_eq!(sweep_siblings(&coreml, "kept"), none);
            assert_eq!(names(&outside), ["dir", "theirs"]);
            fs::remove_file(&coreml).unwrap();
            let garims = coreml.parent().unwrap();
            fs::remove_dir(garims).unwrap();
            fs::create_dir_all(scratch.dir().join("elsewhere").join("coreml")).unwrap();
            let stale = scratch.dir().join("elsewhere").join("coreml").join("stale");
            fs::write(&stale, b"x").unwrap();
            symlink(scratch.dir().join("elsewhere"), garims).unwrap();
            assert_eq!(sweep_siblings(&coreml, "kept"), none);
            assert!(stale.exists());
        }

        /// A link among the siblings is unlinked itself; what it points to
        /// stays whole.
        #[test]
        fn the_sweep_unlinks_a_link_and_never_follows_it() {
            let scratch = Scratch::new("coreml-sweep-link");
            let coreml = coreml_in(&scratch);
            make_entry(&coreml, "kept").unwrap();
            let outside = scratch.dir().join("outside");
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("theirs"), b"x").unwrap();
            symlink(&outside, coreml.join("link")).unwrap();
            assert_eq!(
                sweep_siblings(&coreml, "kept"),
                Sweep {
                    removed: 1,
                    left: 0
                }
            );
            assert_eq!(names(&coreml), ["kept"]);
            assert_eq!(names(&outside), ["theirs"]);
        }

        /// A sibling that cannot be removed is left and counted; the sweep
        /// goes on and keeps the expected entry.
        #[test]
        fn a_sibling_that_cannot_be_removed_is_left() {
            let scratch = Scratch::new("coreml-stuck");
            let coreml = coreml_in(&scratch);
            make_entry(&coreml, "kept").unwrap();
            fs::write(coreml.join("stale"), b"x").unwrap();
            set_mode(&coreml, 0o500);
            let swept = sweep_siblings(&coreml, "kept");
            set_mode(&coreml, 0o700);
            assert_eq!(
                swept,
                Sweep {
                    removed: 0,
                    left: 1
                }
            );
            assert_eq!(names(&coreml), ["kept", "stale"]);
        }
    }
}
