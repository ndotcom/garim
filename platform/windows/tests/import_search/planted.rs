// SPDX-License-Identifier: GPL-3.0-or-later
//! A library with one exported function: the import that `needs_planted`
//! asks for by name. `garim-app`'s test of where a library's imports are
//! searched (`harden::tests`) builds it with `rustc` and places it only
//! where a case says.

/// What `needs_planted` calls.
// SAFETY: no other symbol in these fixtures has this name.
#[unsafe(no_mangle)]
pub extern "C" fn garim_planted() -> u32 {
    7
}
