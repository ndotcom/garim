// SPDX-License-Identifier: GPL-3.0-or-later
//! The host's look at a capture process's ring (ADR-0032) over any words,
//! any expected size and any last frame: it may not panic, and it ends in
//! one of the four outcomes, a ready publication only after the last one.
//! Input, little-endian: width and height (2 bytes each, small so a ring
//! fits), the last publication and its time (8 bytes each), the host's
//! clock (8 bytes), then the region's words.

#![no_main]

use std::sync::atomic::AtomicU64;

use garim_capture::fuzzing::{Take, ring_take};
use libfuzzer_sys::fuzz_target;

const HEAD: usize = 28;

fn u16_at(bytes: &[u8], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut word = [0; 8];
    word.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(word)
}

fuzz_target!(|data: &[u8]| {
    let Some((head, region)) = data.split_first_chunk::<{ HEAD }>() else {
        return;
    };
    let size = (u16_at(head, 0) % 64, u16_at(head, 2) % 64);
    let (last_n, last_ns, now_ns) = (u64_at(head, 4) % 16, u64_at(head, 12), u64_at(head, 20));
    let words: Vec<AtomicU64> = region
        .chunks(8)
        .map(|chunk| {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            AtomicU64::new(u64::from_le_bytes(word))
        })
        .collect();
    match ring_take(&words, size, last_n, last_ns, now_ns) {
        Take::Ready { n, .. } => assert!(n > last_n),
        Take::NoRing | Take::Nothing | Take::Torn | Take::Malformed => {}
    }
});
