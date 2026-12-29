// SPDX-License-Identifier: GPL-3.0-or-later
//! The byte queue over plain words: what crosses, what is refused, and that
//! an index a correct peer never writes stops the queue instead of reading
//! outside it.

use std::sync::atomic::{AtomicU64, Ordering};

use proptest::prelude::*;

use super::super::queue::{
    QUEUE_DATA_BYTES, QUEUE_WORDS, QueueReader, QueueWriter, Read, Wrote, between_loads, has_bytes,
};

fn queue() -> Vec<AtomicU64> {
    (0..QUEUE_WORDS).map(|_| AtomicU64::new(0)).collect()
}

/// `count` bytes, each its own index (mod 251, so a shift shows).
fn bytes(count: usize, from: usize) -> Vec<u8> {
    (from..from + count).map(|at| (at % 251) as u8).collect()
}

fn take_all(reader: &mut QueueReader<'_>, into: &mut [u8]) -> Read {
    reader.take(into)
}

#[test]
fn bytes_cross_whole() {
    let words = queue();
    let (mut tail, mut head) = (0, 0);
    let sent = bytes(64, 0);
    assert_eq!(QueueWriter::new(&words, &mut tail).put(&sent), Wrote::Done);
    let mut into = [0; 128];
    let mut reader = QueueReader::new(&words, &mut head);
    assert_eq!(take_all(&mut reader, &mut into), Read::Bytes(64));
    assert_eq!(&into[..64], &sent[..]);
    assert_eq!(reader.take(&mut into), Read::Empty);
}

#[test]
fn bytes_cross_the_wrap() {
    let words = queue();
    let (mut tail, mut head) = (0, 0);
    let mut into = vec![0; QUEUE_DATA_BYTES];
    // Fill most of it and read it back, so the next record straddles the end.
    let first = bytes(QUEUE_DATA_BYTES - 32, 0);
    assert_eq!(QueueWriter::new(&words, &mut tail).put(&first), Wrote::Done);
    assert_eq!(
        QueueReader::new(&words, &mut head).take(&mut into),
        Read::Bytes(first.len())
    );
    let second = bytes(64, 7);
    assert_eq!(
        QueueWriter::new(&words, &mut tail).put(&second),
        Wrote::Done
    );
    assert_eq!(
        QueueReader::new(&words, &mut head).take(&mut into),
        Read::Bytes(64)
    );
    assert_eq!(&into[..64], &second[..]);
}

#[test]
fn an_empty_queue_gives_nothing() {
    let words = queue();
    let mut head = 0;
    let mut into = [0; 64];
    assert_eq!(
        QueueReader::new(&words, &mut head).take(&mut into),
        Read::Empty
    );
    assert!(!has_bytes(&words, head));
}

#[test]
fn a_full_queue_says_full_and_keeps_what_it_has() {
    let words = queue();
    let (mut tail, mut head) = (0, 0);
    let whole = bytes(QUEUE_DATA_BYTES, 0);
    assert_eq!(QueueWriter::new(&words, &mut tail).put(&whole), Wrote::Done);
    assert_eq!(
        QueueWriter::new(&words, &mut tail).put(&bytes(8, 0)),
        Wrote::Full
    );
    let mut into = vec![0; QUEUE_DATA_BYTES];
    assert_eq!(
        QueueReader::new(&words, &mut head).take(&mut into),
        Read::Bytes(QUEUE_DATA_BYTES)
    );
    assert_eq!(into, whole);
}

#[test]
fn a_closed_queue_is_read_to_its_end_first() {
    let words = queue();
    let (mut tail, mut head) = (0, 0);
    let mut writer = QueueWriter::new(&words, &mut tail);
    assert_eq!(writer.put(&bytes(64, 3)), Wrote::Done);
    writer.close();
    assert!(has_bytes(&words, 0));
    let mut into = [0; 64];
    let mut reader = QueueReader::new(&words, &mut head);
    assert_eq!(reader.take(&mut into), Read::Bytes(64));
    assert_eq!(&into[..], &bytes(64, 3)[..]);
    assert_eq!(reader.take(&mut into), Read::Closed);
    // A closed queue stays a hint for the wake after it was drained.
    assert!(has_bytes(&words, head));
}

#[test]
fn a_head_word_the_peer_rewrote_is_no_hint() {
    let words = queue();
    // Nothing written; the peer scribbles the head word.
    words[1].store(64, Ordering::SeqCst);
    assert!(!has_bytes(&words, 0));
    // A tail a correct writer could not have written is a hint: the take
    // then says `Broken`.
    words[0].store(12, Ordering::SeqCst);
    assert!(has_bytes(&words, 0));
}

#[test]
fn a_tail_beyond_the_capacity_is_broken() {
    let words = queue();
    words[0].store(QUEUE_DATA_BYTES as u64 + 8, Ordering::SeqCst);
    let mut head = 0;
    let mut into = [0; 64];
    assert_eq!(
        QueueReader::new(&words, &mut head).take(&mut into),
        Read::Broken
    );
}

#[test]
fn a_tail_that_is_not_a_multiple_of_eight_is_broken() {
    let words = queue();
    words[0].store(12, Ordering::SeqCst);
    let mut head = 0;
    let mut into = [0; 64];
    assert_eq!(
        QueueReader::new(&words, &mut head).take(&mut into),
        Read::Broken
    );
}

#[test]
fn a_head_ahead_of_the_tail_is_broken_for_the_writer() {
    let words = queue();
    // The reader claims bytes the writer never wrote.
    words[1].store(64, Ordering::SeqCst);
    let mut tail = 0;
    assert_eq!(
        QueueWriter::new(&words, &mut tail).put(&bytes(8, 0)),
        Wrote::Broken
    );
    // And a head that is not a multiple of eight.
    words[1].store(4, Ordering::SeqCst);
    let mut tail = 8;
    assert_eq!(
        QueueWriter::new(&words, &mut tail).put(&bytes(8, 0)),
        Wrote::Broken
    );
}

#[test]
fn a_length_that_is_not_a_multiple_of_eight_is_broken() {
    let words = queue();
    let mut tail = 0;
    let mut writer = QueueWriter::new(&words, &mut tail);
    assert_eq!(writer.put(&bytes(7, 0)), Wrote::Broken);
    assert_eq!(writer.put(&bytes(QUEUE_DATA_BYTES + 8, 0)), Wrote::Broken);
    // Nothing was published.
    assert_eq!(words[0].load(Ordering::SeqCst), 0);
}

#[test]
fn a_short_slice_is_broken_not_a_panic() {
    for len in [0, 1, 3, 4, QUEUE_WORDS - 1] {
        let words: Vec<AtomicU64> = (0..len).map(|_| AtomicU64::new(0)).collect();
        let (mut tail, mut head) = (0, 0);
        assert_eq!(
            QueueWriter::new(&words, &mut tail).put(&bytes(8, 0)),
            Wrote::Broken,
            "{len} words"
        );
        let mut into = [0; 8];
        assert_eq!(
            QueueReader::new(&words, &mut head).take(&mut into),
            Read::Broken,
            "{len} words"
        );
    }
}

#[test]
fn a_take_into_less_than_eight_bytes_is_broken_not_a_spin() {
    let words = queue();
    let (mut tail, mut head) = (0, 0);
    assert_eq!(
        QueueWriter::new(&words, &mut tail).put(&bytes(8, 0)),
        Wrote::Done
    );
    let mut into = [0; 7];
    assert_eq!(
        QueueReader::new(&words, &mut head).take(&mut into),
        Read::Broken
    );
}

#[test]
fn the_end_seen_after_a_late_write_still_reads_the_bytes() {
    let words = std::sync::Arc::new(queue());
    let mut head = 0;
    let late = bytes(64, 9);
    let writing = std::sync::Arc::clone(&words);
    let late_bytes = late.clone();
    // Between the reader's look at the tail (empty) and its look at the
    // closed word, the writer puts its last record and closes.
    let read = between_loads(
        move || {
            let mut tail = 0;
            let mut writer = QueueWriter::new(&writing, &mut tail);
            assert_eq!(writer.put(&late_bytes), Wrote::Done);
            writer.close();
        },
        || {
            let mut into = [0; 64];
            let read = QueueReader::new(&words, &mut head).take(&mut into);
            (read, into)
        },
    );
    assert_eq!(read.0, Read::Bytes(64));
    assert_eq!(&read.1[..], &late[..]);
    let mut into = [0; 64];
    assert_eq!(
        QueueReader::new(&words, &mut head).take(&mut into),
        Read::Closed
    );
}

/// One operation of the property below.
#[derive(Clone, Debug)]
enum Op {
    /// Put a record of this many words.
    Put(usize),
    /// Take into a buffer of this many words.
    Take(usize),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (1_usize..=64).prop_map(Op::Put),
        (1_usize..=128).prop_map(Op::Take),
    ]
}

proptest! {
    /// Puts and takes in any order: every byte read is the next byte
    /// written, a put that does not fit is `Full` and writes nothing, and a
    /// take with nothing there is `Empty`; nothing else ever comes back.
    #[test]
    fn any_interleaving_yields_the_bytes_in_order_or_full_or_empty(
        ops in proptest::collection::vec(op(), 1..200),
    ) {
        let words = queue();
        let (mut tail, mut head) = (0, 0);
        let (mut written, mut read) = (0_usize, 0_usize);
        for op in ops {
            match op {
                Op::Put(n) => {
                    let record = bytes(n * 8, written);
                    let room = QUEUE_DATA_BYTES - (written - read);
                    match QueueWriter::new(&words, &mut tail).put(&record) {
                        Wrote::Done => {
                            prop_assert!(record.len() <= room);
                            written += record.len();
                        }
                        Wrote::Full => prop_assert!(record.len() > room),
                        Wrote::Broken => prop_assert!(false, "a correct put was broken"),
                    }
                }
                Op::Take(n) => {
                    let mut into = vec![0; n * 8];
                    match QueueReader::new(&words, &mut head).take(&mut into) {
                        Read::Bytes(got) => {
                            prop_assert!(got > 0 && got <= into.len());
                            prop_assert_eq!(&into[..got], &bytes(got, read)[..]);
                            read += got;
                        }
                        Read::Empty => prop_assert_eq!(written, read),
                        Read::Closed | Read::Broken => prop_assert!(false, "unexpected end"),
                    }
                }
            }
        }
    }
}
