// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows capture backend on Media Foundation (ADR-0016), built in
//! steps (A6 task 3). So far the gate before any Media Foundation call and
//! the frame path on samples (`types`, `sample`, `callback`, `clock`), which
//! only the tests drive until step D adds the owner thread that opens a
//! camera; `SystemCapture` on Windows is still `NoBackend`.

pub(crate) mod available;
mod callback;
mod clock;
mod sample;
#[cfg(test)]
mod tests;
mod types;

use ::windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_LITE, MFShutdown, MFStartup};

use available::Ready;

/// Whether Media Foundation starts and shuts down again. The only Media
/// Foundation call before step D replaces it with the backend's owner
/// thread: it gives the delay-load arguments an import of `mfplat.dll` to
/// act on, which `tests/delay_load.rs` checks.
pub(crate) fn media_foundation_starts(_: Ready) -> bool {
    // Holding a `Ready` means the gate already loaded `mfplat.dll` from the
    // system directory, so the delay-load helper's own load by name finds
    // that copy.
    // SAFETY: the library is loaded (above), so the delay-loaded calls
    // resolve; `MFShutdown` runs only after a successful `MFStartup`,
    // pairing the two.
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok() && MFShutdown().is_ok() }
}

/// Test hook for `tests/delay_load.rs` (test-only feature `fake`): whether
/// `mfplat.dll` is loaded in this process. Never loads it.
#[cfg(feature = "fake")]
#[doc(hidden)]
#[must_use]
pub fn media_foundation_is_loaded() -> bool {
    available::mfplat_is_loaded()
}

/// Test hook for `tests/delay_load.rs` (test-only feature `fake`): `None`
/// when the three Media Foundation libraries do not load from the system
/// directory, else whether `MFStartup` and `MFShutdown` succeed.
#[cfg(feature = "fake")]
#[doc(hidden)]
#[must_use]
pub fn media_foundation_starts_if_available() -> Option<bool> {
    available::ready().map(media_foundation_starts)
}
