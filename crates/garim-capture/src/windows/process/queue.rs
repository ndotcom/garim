// SPDX-License-Identifier: GPL-3.0-or-later
//! The byte queue of the capture process's channel on Windows (ADR-0032):
//! one writer, one reader, in memory both processes map, seen as words.
//! Safe code only, and nothing from the rest of the crate, so the fuzz
//! target compiles this file by its path.
//!
//! Layout, in 8-byte words: 0 the tail (bytes ever written, written by the
//! writer only, free-running), 1 the head (bytes ever read, written by the
//! reader only), 2 the closed word (1 once the writer's owner let go), 3
//! zero, then [`QUEUE_DATA_WORDS`] words of data.
//!
//! Each side keeps its own index privately and never reads it back from
//! the memory, and the capacity is the constant, never a word of the
//! memory: an index from the peer that a correct peer never writes is
//! `Broken`, which stops the channel, and nothing is read or written
//! outside the slice. The writer stores the data and then publishes the
//! tail with a release store; the reader loads the tail with acquire,
//! reads the data and only then stores its head with release, which the
//! writer loads with acquire before it reuses the space (`io_uring.7`
//! L335-344 and L385-391 at liburing 2.8; `perf_event.h` L709-725 at Linux
//! v6.12; one reader and one writer need no lock: kfifo, `kfifo.h` L29-37
//! at Linux v6.12). No allocation.

use std::sync::atomic::{AtomicU64, Ordering};

/// The queue's header words: tail, head, closed, zero.
pub(super) const QUEUE_HEADER_WORDS: usize = 4;
/// The queue's data words: 4096 bytes, 64 records of 64 bytes.
pub(super) const QUEUE_DATA_WORDS: usize = 512;
/// One queue's words in all.
pub(super) const QUEUE_WORDS: usize = QUEUE_HEADER_WORDS + QUEUE_DATA_WORDS;
/// The queue's capacity in bytes.
pub(super) const QUEUE_DATA_BYTES: usize = QUEUE_DATA_WORDS * 8;

const TAIL: usize = 0;
const HEAD: usize = 1;
const CLOSED: usize = 2;
const DATA: u64 = QUEUE_DATA_BYTES as u64;

/// How a [`QueueWriter::put`] ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Wrote {
    /// All the bytes were written and published.
    Done,
    /// No room for them now; nothing was written.
    Full,
    /// A length that is not a multiple of eight or above the capacity, a
    /// head the peer could not have written, or a slice too short for the
    /// queue; nothing was written.
    Broken,
}

/// How a [`QueueReader::take`] ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Read {
    /// This many bytes, a multiple of eight, were copied.
    Bytes(usize),
    /// Nothing is there and the writer has not closed.
    Empty,
    /// Nothing is there and the writer closed: every byte before the end
    /// was read.
    Closed,
    /// A tail the peer could not have written, a slice too short for the
    /// queue, or bytes waiting for a buffer shorter than eight bytes.
    Broken,
}

/// The writing end over one queue's words, with the writer's own tail.
pub(super) struct QueueWriter<'a> {
    words: &'a [AtomicU64],
    tail: &'a mut u64,
}

impl<'a> QueueWriter<'a> {
    /// The writer over `words` whose own count of bytes written is `tail`.
    pub(super) fn new(words: &'a [AtomicU64], tail: &'a mut u64) -> QueueWriter<'a> {
        QueueWriter { words, tail }
    }

    /// Writes all of `bytes` or none; never blocks.
    pub(super) fn put(&mut self, bytes: &[u8]) -> Wrote {
        let Ok(len) = u64::try_from(bytes.len()) else {
            return Wrote::Broken;
        };
        if !len.is_multiple_of(8) || len > DATA {
            return Wrote::Broken;
        }
        let (Some(tail_word), Some(head_word), Some(data)) = (
            self.words.get(TAIL),
            self.words.get(HEAD),
            self.words.get(QUEUE_HEADER_WORDS..QUEUE_WORDS),
        ) else {
            return Wrote::Broken;
        };
        let head = head_word.load(Ordering::Acquire);
        let used = self.tail.wrapping_sub(head);
        if used > DATA || !head.is_multiple_of(8) {
            return Wrote::Broken;
        }
        if DATA - used < len {
            return Wrote::Full;
        }
        let first = *self.tail / 8;
        let (chunks, _) = bytes.as_chunks::<8>();
        for (i, chunk) in (0_u64..).zip(chunks) {
            let Some(word) = data.get(data_index(first.wrapping_add(i))) else {
                return Wrote::Broken;
            };
            word.store(u64::from_le_bytes(*chunk), Ordering::Relaxed);
        }
        *self.tail = self.tail.wrapping_add(len);
        tail_word.store(*self.tail, Ordering::Release);
        Wrote::Done
    }

    /// Marks the queue closed: after this writer's last put, on the same
    /// thread, so the reader reads every byte before it sees the end.
    pub(super) fn close(&self) {
        if let Some(closed) = self.words.get(CLOSED) {
            closed.store(1, Ordering::Release);
        }
    }
}

/// The reading end over one queue's words, with the reader's own head.
pub(super) struct QueueReader<'a> {
    words: &'a [AtomicU64],
    head: &'a mut u64,
}

impl<'a> QueueReader<'a> {
    /// The reader over `words` whose own count of bytes read is `head`.
    pub(super) fn new(words: &'a [AtomicU64], head: &'a mut u64) -> QueueReader<'a> {
        QueueReader { words, head }
    }

    /// Copies the bytes there, as many whole words as fit `into`; never
    /// blocks.
    pub(super) fn take(&mut self, into: &mut [u8]) -> Read {
        let (Some(tail_word), Some(head_word), Some(closed), Some(data)) = (
            self.words.get(TAIL),
            self.words.get(HEAD),
            self.words.get(CLOSED),
            self.words.get(QUEUE_HEADER_WORDS..QUEUE_WORDS),
        ) else {
            return Read::Broken;
        };
        let tail = tail_word.load(Ordering::Acquire);
        let Some(mut avail) = self.available(tail) else {
            return Read::Broken;
        };
        if avail == 0 {
            #[cfg(test)]
            run_between_loads();
            if closed.load(Ordering::Acquire) != 1 {
                return Read::Empty;
            }
            // A last put made between the two loads is read before the end.
            let again = tail_word.load(Ordering::Acquire);
            if again == tail {
                return Read::Closed;
            }
            match self.available(again) {
                Some(more) => avail = more,
                None => return Read::Broken,
            }
        }
        if into.len() < 8 {
            return Read::Broken;
        }
        let room = u64::try_from(into.len() / 8 * 8).unwrap_or(DATA);
        let count = avail.min(room);
        let first = *self.head / 8;
        let (outs, _) = into.as_chunks_mut::<8>();
        for (i, out) in (0_u64..count / 8).zip(outs) {
            let Some(word) = data.get(data_index(first.wrapping_add(i))) else {
                return Read::Broken;
            };
            *out = word.load(Ordering::Relaxed).to_le_bytes();
        }
        *self.head = self.head.wrapping_add(count);
        head_word.store(*self.head, Ordering::Release);
        match usize::try_from(count) {
            Ok(count) => Read::Bytes(count),
            Err(_) => Read::Broken,
        }
    }

    /// The bytes waiting below `tail`, or `None` when a correct writer
    /// could not have written that tail.
    fn available(&self, tail: u64) -> Option<u64> {
        let avail = tail.wrapping_sub(*self.head);
        (avail <= DATA && avail.is_multiple_of(8)).then_some(avail)
    }
}

/// Whether the queue in `words` has bytes past the reader's own `head`, or
/// is closed: a HINT for the wake, which then takes and judges. The head
/// word in the memory is never read (the peer could rewrite it); a tail a
/// correct writer could not have written, or a slice too short, is a hint
/// too, and the take then says `Broken`.
pub(super) fn has_bytes(words: &[AtomicU64], head: u64) -> bool {
    match (words.get(TAIL), words.get(CLOSED)) {
        (Some(tail), Some(closed)) => {
            tail.load(Ordering::Acquire) != head || closed.load(Ordering::Acquire) == 1
        }
        _ => true,
    }
}

fn data_index(word: u64) -> usize {
    // The remainder is below 512, so it fits every `usize`.
    (word % QUEUE_DATA_WORDS as u64) as usize
}

#[cfg(test)]
std::thread_local! {
    /// The test's work between the reader's load of the tail and its load
    /// of the closed word, so that a late write is made, not hoped for.
    static BETWEEN: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn run_between_loads() {
    if let Some(hook) = BETWEEN.with(|between| between.borrow_mut().take()) {
        hook();
    }
}

/// Runs `work` with `hook` run once, on this thread, inside the first
/// take that finds the queue empty, between its two loads.
#[cfg(test)]
pub(super) fn between_loads<R>(hook: impl FnOnce() + 'static, work: impl FnOnce() -> R) -> R {
    BETWEEN.with(|between| *between.borrow_mut() = Some(Box::new(hook)));
    let result = work();
    BETWEEN.with(|between| *between.borrow_mut() = None);
    result
}
