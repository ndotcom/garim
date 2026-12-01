// SPDX-License-Identifier: GPL-3.0-or-later
//! The host's scan of the readers table (ADR-0021) over any table and any
//! remembered state. Input, little-endian: `now` and the last scan (8 bytes
//! each, milliseconds), whether the last scan came after a gap (1 byte, odd
//! for yes), 32 remembered records (token 4, heartbeat 4, time of the last
//! change 8), then the table.

#![no_main]

use std::time::Duration;

use garim_vcam::fuzzing::{ReaderMemory, scan_readers};
use libfuzzer_sys::fuzz_target;

const RECORDS: usize = 32;
/// `now`, the last scan, the gap flag, then the records.
const FIRST_RECORD: usize = 17;
const STATE: usize = FIRST_RECORD + RECORDS * 16;
const TABLE_HEADER: usize = 32;
const RECORD: usize = 8;

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let mut word = [0; 4];
    word.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(word)
}

fn millis_at(bytes: &[u8], at: usize) -> Duration {
    let mut word = [0; 8];
    word.copy_from_slice(&bytes[at..at + 8]);
    Duration::from_millis(u64::from_le_bytes(word))
}

fuzz_target!(|data: &[u8]| {
    let Some((state, table)) = data.split_first_chunk::<{ STATE }>() else {
        return;
    };
    let now = millis_at(state, 0);
    let records = std::array::from_fn(|i| {
        let at = FIRST_RECORD + i * 16;
        (
            u32_at(state, at),
            u32_at(state, at + 4),
            millis_at(state, at + 8),
        )
    });
    let last_scan_after_gap = state[16] & 1 == 1;
    let mut memory = ReaderMemory::from_raw(millis_at(state, 8), last_scan_after_gap, records);
    let Ok(scan) = scan_readers(table, now, &mut memory) else {
        return;
    };
    assert!(scan.count <= 32);
    assert_eq!(scan.count, scan.counted.count_ones());
    assert_eq!(scan.counted & scan.free, 0);
    for i in 0..RECORDS {
        let token = u32_at(table, TABLE_HEADER + i * RECORD);
        assert_eq!(scan.tokens[i], token);
        if token == 0 {
            assert_eq!((scan.counted | scan.free) & (1 << i), 0);
        }
    }
    // Nothing moves between two scans at the same time.
    let again = scan_readers(table, now, &mut memory);
    assert_eq!(again.map(|scan| scan.count), Ok(scan.count));
});
