// SPDX-License-Identifier: GPL-3.0-or-later
//! The one gate before any Media Foundation call.
//!
//! The Media Foundation libraries are delay-loaded (the build scripts,
//! ADR-0016's amendment of 2026-12-01): they are missing on Windows N
//! without the Media Feature Pack and on a server without the feature,
//! and a delay-loaded call into a missing library raises a structured
//! exception stable Rust cannot catch. So every backend function that
//! calls Media Foundation takes a [`Ready`], which only [`ready`] hands
//! out, after `mf.dll`, `mfplat.dll` and `mfreadwrite.dll` all loaded from
//! the system directory. Chromium checks the same way before `MFStartup`
//! (`media/base/win/mf_initializer.cc`).

use std::sync::OnceLock;

use ::windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use ::windows::core::{PCWSTR, w};

/// The libraries this module loads or looks up. Their names are literals
/// here, so no caller hands the loader a string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Library {
    Mf,
    MfPlat,
    MfReadWrite,
    #[cfg(test)]
    Kernel32,
    #[cfg(test)]
    Missing,
}

impl Library {
    /// Lowercase, as `windows-link` writes them: the same library under
    /// another spelling drops out of the delay-load table (windows-rs issue
    /// 5442).
    fn name(self) -> PCWSTR {
        match self {
            Self::Mf => w!("mf.dll"),
            Self::MfPlat => w!("mfplat.dll"),
            Self::MfReadWrite => w!("mfreadwrite.dll"),
            #[cfg(test)]
            Self::Kernel32 => w!("kernel32.dll"),
            #[cfg(test)]
            Self::Missing => w!("garim-no-such-library.dll"),
        }
    }
}

/// Proof that [`ready`] found the three libraries loaded. Zero-sized; the
/// private field keeps code outside this module from making one, so the
/// backend's own functions, which all take it, run only after the check.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ready(());

/// `Some` when `mf.dll`, `mfplat.dll` and `mfreadwrite.dll` all load from
/// the system directory, `None` otherwise. Checked once per process; the
/// libraries are never freed, so a later delay-loaded call cannot race an
/// unload.
pub(crate) fn ready() -> Option<Ready> {
    static LOADED: OnceLock<bool> = OnceLock::new();
    let media_foundation = [Library::Mf, Library::MfPlat, Library::MfReadWrite];
    LOADED
        .get_or_init(|| all_load(&media_foundation, load_from_system_directory))
        .then_some(Ready(()))
}

/// Whether `mf.dll`, `mfplat.dll` and `mfreadwrite.dll`, in that order,
/// are loaded in this process, without loading them.
#[cfg(feature = "fake")]
pub(crate) fn loaded() -> [bool; 3] {
    use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
    [Library::Mf, Library::MfPlat, Library::MfReadWrite].map(|library| {
        // SAFETY: the name is a NUL-terminated UTF-16 literal with a static
        // lifetime (`w!` in `Library::name`); the returned handle is not
        // used.
        unsafe { GetModuleHandleW(library.name()) }.is_ok()
    })
}

/// True only when `load` succeeds for every name.
fn all_load<T: Copy>(names: &[T], load: impl FnMut(T) -> bool) -> bool {
    names.iter().copied().all(load)
}

fn load_from_system_directory(library: Library) -> bool {
    // SAFETY: the name is a NUL-terminated UTF-16 literal with a static
    // lifetime (`w!` in `Library::name`), no file handle is passed (the
    // function requires none), and the module handle is deliberately never
    // freed.
    unsafe { LoadLibraryExW(library.name(), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_library_must_load() {
        assert!(all_load(&[1, 2, 3], |_| true));
        for failing in 1..=3 {
            assert!(!all_load(&[1, 2, 3], |n| n != failing), "{failing}");
        }
    }

    #[test]
    fn a_system_library_loads_from_the_system_directory() {
        assert!(load_from_system_directory(Library::Kernel32));
    }

    #[test]
    fn a_library_that_does_not_exist_does_not_load() {
        assert!(!load_from_system_directory(Library::Missing));
    }
}
