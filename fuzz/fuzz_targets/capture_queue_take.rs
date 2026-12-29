// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows capture process's byte queue (ADR-0032) over any words the
//! peer may have written: a take and a put may not panic or reach outside
//! the words, and each ends in one of its outcomes. Input, little-endian:
//! the reader's own head and the writer's own tail (8 bytes each), the
//! take's buffer length and the put's length in words (1 byte each), then
//! the queue's words (as many as given, so short slices are fuzzed too).
//! The queue's file is compiled by path: it uses nothing but `std`, and it
//! lives in a module that exists only on Windows.

#![no_main]

use std::sync::atomic::AtomicU64;

use libfuzzer_sys::fuzz_target;

#[path = "../../crates/garim-capture/src/windows/process/queue.rs"]
mod queue;

use queue::{QUEUE_DATA_BYTES, QUEUE_WORDS, QueueReader, QueueWriter, Read, Wrote, has_bytes};

const HEAD: usize = 18;

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut word = [0; 8];
    word.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(word)
}

fuzz_target!(|data: &[u8]| {
    let Some((head, rest)) = data.split_first_chunk::<{ HEAD }>() else {
        return;
    };
    let (mut reader_head, mut writer_tail) = (u64_at(head, 0), u64_at(head, 8));
    let (into_len, put_words) = (usize::from(head[16]) * 3, usize::from(head[17]));
    let words: Vec<AtomicU64> = rest
        .chunks(8)
        .take(QUEUE_WORDS + 1)
        .map(|chunk| {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            AtomicU64::new(u64::from_le_bytes(word))
        })
        .collect();
    let _ = has_bytes(&words, reader_head);
    let mut into = vec![0; into_len];
    match QueueReader::new(&words, &mut reader_head).take(&mut into) {
        Read::Bytes(count) => {
            assert!(count > 0 && count % 8 == 0 && count <= into_len && count <= QUEUE_DATA_BYTES);
        }
        Read::Empty | Read::Closed | Read::Broken => {}
    }
    let record = vec![0xA5; put_words * 8];
    let mut writer = QueueWriter::new(&words, &mut writer_tail);
    match writer.put(&record) {
        Wrote::Done | Wrote::Full | Wrote::Broken => {}
    }
    writer.close();
});
