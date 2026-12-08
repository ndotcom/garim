// SPDX-License-Identifier: GPL-3.0-or-later
//! A library that imports `garim_planted` from `planted.dll`, so loading it
//! makes Windows search for `planted.dll`. The import is declared with
//! `raw-dylib`, so no import library is needed to link it, and the export
//! below calls it, so the linker keeps the import.

// SAFETY: `planted.rs` defines this function with this signature; it takes
// nothing and touches no memory of the caller's.
#[link(name = "planted", kind = "raw-dylib")]
unsafe extern "C" {
    safe fn garim_planted() -> u32;
}

/// What `control` calls.
// SAFETY: no other symbol in these fixtures has this name.
#[unsafe(no_mangle)]
pub extern "C" fn garim_needs_planted() -> u32 {
    garim_planted() + 1
}
