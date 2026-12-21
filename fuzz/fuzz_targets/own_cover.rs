// SPDX-License-Identifier: GPL-3.0-or-later
//! The reader of the user's own picture on arbitrary bytes (ADR-0030):
//! it may not panic, and a picture it takes is a square of at most 512 a
//! side, of `side * side * 4` bytes, that the renderer accepts. The
//! reader's file is compiled by path: it uses nothing from `garim-app`'s
//! crate root, and depending on `garim-app` would pull its window and
//! runtime into this build.
//!
//! The reader catches a panic inside a third-party decoder and refuses
//! the picture (`own_cover::decoded`). `libfuzzer-sys` installs a panic
//! hook that aborts the process, which would turn that caught panic into
//! a crash, so `init` replaces it with one that only prints: the default
//! report for the first panics, the location alone after them (a run in
//! which the decoder panics often does not flood the log). A panic nobody
//! catches, in Garim's own code, still reaches libfuzzer's outer
//! `catch_unwind`, which aborts and writes the artifact.

#![no_main]

use std::sync::atomic::{AtomicUsize, Ordering};

use libfuzzer_sys::fuzz_target;

#[path = "../../crates/garim-app/src/own_cover.rs"]
#[expect(
    dead_code,
    reason = "the stored copy's half (save, load, remove) is not fuzzed here"
)]
mod own_cover;

/// How many panics are printed in full.
const REPORTED: usize = 8;

fuzz_target!(
    init: {
        // libfuzzer's aborting hook: dropped, never called.
        drop(std::panic::take_hook());
        static PANICS: AtomicUsize = AtomicUsize::new(0);
        std::panic::set_hook(Box::new(|info| {
            if PANICS.fetch_add(1, Ordering::Relaxed) < REPORTED {
                eprintln!("{info}");
            } else if let Some(location) = info.location() {
                eprintln!("panicked at {location}");
            }
        }));
    },
    |data: &[u8]| {
        if let Ok(square) = own_cover::read(data) {
            let side = square.side();
            assert!((1..=512).contains(&side));
            let pixels = side as usize;
            assert_eq!(square.rgba().len(), pixels * pixels * 4);
            assert!(garim_render::Artwork::new(side, square.rgba().to_vec()).is_some());
        }
    }
);
