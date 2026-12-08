// SPDX-License-Identifier: GPL-3.0-or-later
//! A program that imports `garim_needs_planted` from `needs_planted.dll`.
//! Windows resolves its imports, and theirs, by the standard search order
//! when the process starts: the test runs it to show that order on the
//! same machine and files as the narrowed load.

// SAFETY: `needs_planted.rs` defines this function with this signature; it
// takes nothing and touches no memory of the caller's.
#[link(name = "needs_planted", kind = "raw-dylib")]
unsafe extern "C" {
    safe fn garim_needs_planted() -> u32;
}

fn main() {
    assert_eq!(garim_needs_planted(), 8);
}
