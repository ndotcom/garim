// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process's record decoder (ADR-0032, D4) over any bytes in
//! any splits: it may not panic, never reads more whole records than the
//! bytes hold, and the same bytes read the same in one take or many.
//! Input: one byte for how many split sizes follow, the sizes, then the
//! stream.

#![no_main]

use garim_capture::fuzzing::decode_records;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&count, rest)) = data.split_first() else {
        return;
    };
    let count = usize::from(count).min(rest.len());
    let (splits, stream) = rest.split_at(count);
    let split = decode_records(stream, splits);
    assert!(split.records <= stream.len() / 64);
    assert!(split.malformed || split.ended);
    let whole = decode_records(stream, &[64]);
    assert_eq!(split, whole);
});
