// SPDX-License-Identifier: GPL-3.0-or-later
//! The readers table on the host's side: its header, a copy of it made
//! with atomic loads, freeing stale records, one scan, and the host's
//! beat. The reader watch's worker (`watch`) is the one caller; it
//! publishes a count only, and tokens are never logged.

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::layout::{
    HeaderFault, READERS_HEADER_SIZE, READERS_OFFSET_HOST_BEAT, READERS_SECTION_SIZE, RECORD_COUNT,
    RECORD_OFFSET_TOKEN, RECORD_SIZE, ReaderMemory, Scan, scan_readers, write_readers_header,
};
use super::sys::{TABLE_WORDS, TableView};

/// The beat's word index in the section.
const BEAT_WORD: usize = READERS_OFFSET_HOST_BEAT as usize / 4;

/// Stores the readers header's identity words: every word but the magic
/// and the beat, then the magic. The beat is left as it is, so a rewrite
/// of a damaged header does not make a reader take the host for one that
/// stood still or restarted. `None` when the view lacks a header word,
/// which a mapping of the layout's size never does.
pub(super) fn init_table(table: &TableView) -> Option<()> {
    let mut header = [0_u8; READERS_HEADER_SIZE as usize];
    write_readers_header(&mut header).ok()?;
    let words = header.as_chunks::<4>().0;
    for (index, &word) in words.iter().enumerate().skip(1) {
        if index != BEAT_WORD {
            table
                .word(index)?
                .store(u32::from_le_bytes(word), Ordering::SeqCst);
        }
    }
    let magic = u32::from_le_bytes(*words.first()?);
    table.word(0)?.store(magic, Ordering::SeqCst);
    Some(())
}

/// Counts the host's beat up by one, wrapping.
pub(super) fn beat(table: &TableView) {
    if let Some(word) = table.word(BEAT_WORD) {
        word.fetch_add(1, Ordering::SeqCst);
    }
}

/// Copies the whole section into `out`, word by word with atomic loads.
pub(super) fn snapshot(table: &TableView, out: &mut [u8; READERS_SECTION_SIZE as usize]) {
    for (index, bytes) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .enumerate()
        .take(TABLE_WORDS)
    {
        let value = table
            .word(index)
            .map_or(0, |word| word.load(Ordering::SeqCst));
        bytes.copy_from_slice(&value.to_le_bytes());
    }
}

/// Frees record `record` if it still holds `token`, by compare-and-swap on
/// the token alone (ADR-0021): a reader that claimed it anew in between
/// keeps it. True when the record was freed.
pub(super) fn free(table: &TableView, record: u32, token: u32) -> bool {
    let at = READERS_HEADER_SIZE + record * RECORD_SIZE + RECORD_OFFSET_TOKEN;
    table.word(at as usize / 4).is_some_and(|word| {
        word.compare_exchange(token, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    })
}

/// What one scan found and did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Scanned {
    /// The readers counted.
    pub(super) count: u32,
    /// Whether a record still holds a token after this scan's frees.
    pub(super) any_claimed: bool,
    /// The records this scan freed.
    pub(super) freed: u32,
}

/// One scan at `now` on the watch's own monotonic clock: a copy of the
/// table, `scan_readers`, and the stale records freed. A damaged header
/// is its fault; the caller rewrites it.
pub(super) fn scan(
    table: &TableView,
    memory: &mut ReaderMemory,
    now: Duration,
) -> Result<Scanned, HeaderFault> {
    let mut copy = [0_u8; READERS_SECTION_SIZE as usize];
    snapshot(table, &mut copy);
    let scan = scan_readers(&copy, now, memory)?;
    let mut freed = 0;
    for record in 0..RECORD_COUNT {
        if scan.free & (1 << record) != 0 && free(table, record, scan.tokens[record as usize]) {
            freed += 1;
        }
    }
    Ok(Scanned {
        count: scan.count,
        any_claimed: any_claimed(&scan),
        freed,
    })
}

/// Whether a record holds a token that this scan did not mark to free. A
/// free that lost to a new claim reads as unclaimed here; that reader sets
/// `Wake` after its claim, so the next wait ends at once.
fn any_claimed(scan: &Scan) -> bool {
    (0..RECORD_COUNT)
        .any(|record| scan.tokens[record as usize] != 0 && scan.free & (1 << record) == 0)
}
