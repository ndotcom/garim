// SPDX-License-Identifier: GPL-3.0-or-later
//! The reader of the user's own picture on arbitrary bytes (ADR-0030):
//! it may not panic, and a picture it takes is a square of at most 512 a
//! side, of `side * side * 4` bytes, that the renderer accepts. The
//! reader's file is compiled by path: it uses nothing from `garim-app`'s
//! crate root, and depending on `garim-app` would pull its window and
//! runtime into this build.

#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../crates/garim-app/src/own_cover.rs"]
#[expect(
    dead_code,
    reason = "the stored copy's half (save, load, remove) is not fuzzed here"
)]
mod own_cover;

fuzz_target!(|data: &[u8]| {
    if let Ok(square) = own_cover::read(data) {
        let side = square.side();
        assert!((1..=512).contains(&side));
        let pixels = side as usize;
        assert_eq!(square.rgba().len(), pixels * pixels * 4);
        assert!(garim_render::Artwork::new(side, square.rgba().to_vec()).is_some());
    }
});
