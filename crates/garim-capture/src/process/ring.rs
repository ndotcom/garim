// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame ring the capture process writes and the host reads: three
//! slots under sequence locks in memory both processes map, seen by both
//! only as `&[AtomicU64]` (ADR-0032).
//!
//! Layout, in words: a header of 8 (`MAGIC` "GARIMCP1", `VERSION` 1, the
//! start's value, `width | height << 32`, `stride | slot_words << 32`,
//! `published`, `wake_pending`, 0); the four shared counters; then three
//! slots, each four header words (sequence, capture time in nanoseconds,
//! epoch, frame bytes) and `slot_words` pixel words. The n-th publication
//! uses slot `(n - 1) % 3`, and both `published` and that slot's even
//! sequence are `2n` (0: nothing published, which is what an all-zero
//! region reads as: a backend makes each region fresh and zero-filled).
//!
//! The writer follows `garim-vcam/src/windows/writer.rs` call for call; the
//! reader is crossbeam-utils' `seq_lock.rs` reader with a cross-check of the
//! sequence against `published`. A header or pixels rewritten under the
//! reader are `Torn`, never `Malformed`: the header is judged only after
//! both sequence reads, and against the host's own copy of the size.
//!
//! What no test here can show: that the orderings hold across cores on a
//! weakly ordered machine (Arm). The tests step the writer and the reader
//! in one thread, in program order, as `writer.rs` says of itself; the
//! fences follow the two forms named above and review keeps them.

use std::sync::atomic::{AtomicU64, Ordering, fence};
use std::time::Duration;

use garim_core::{CaptureTime, Frame, FrameMut, FrameSize};

const MAGIC: u64 = u64::from_le_bytes(*b"GARIMCP1");
const VERSION: u64 = 1;
const AT_MAGIC: usize = 0;
const AT_VERSION: usize = 1;
const AT_START: usize = 2;
const AT_SIZE: usize = 3;
const AT_STRIDE: usize = 4;
const AT_PUBLISHED: usize = 5;
const AT_WAKE_PENDING: usize = 6;
const AT_COUNTERS: usize = 8;
const AT_SLOTS: usize = 12;
const SLOT_HEADER_WORDS: usize = 4;
const SLOT_COUNT: u64 = 3;

/// One of the four counters the child keeps beside the ring; the
/// host reads them for the camera's diagnostics.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Counter {
    /// Frames the child's camera dropped because they came late.
    LateDrops,
    /// The last buffer code the child's camera reported.
    LastBufferCode,
    /// Codes the child's camera reported that it did not know.
    UnknownCode,
    /// Pictures whose layout was out of bounds.
    OutOfBounds,
}

/// The ring's geometry for one size, computed once from the host's or
/// the child's own copy of the size, never from the region.
#[derive(Clone, Copy, Debug)]
struct Layout {
    size: FrameSize,
    stride: usize,
    slot_bytes: usize,
    slot_words: usize,
    total: usize,
}

impl Layout {
    /// `None` when the stride (four bytes a pixel) is not a multiple of
    /// eight, or a length does not fit the header's 32-bit fields or
    /// `usize`.
    fn new(size: FrameSize) -> Option<Layout> {
        let stride = usize::try_from(size.width()).ok()?.checked_mul(4)?;
        let rows = usize::try_from(size.height()).ok()?;
        if !stride.is_multiple_of(8) {
            return None;
        }
        let slot_bytes = stride.checked_mul(rows)?;
        let slot_words = slot_bytes / 8;
        u32::try_from(stride).ok()?;
        u32::try_from(slot_words).ok()?;
        let total = SLOT_HEADER_WORDS
            .checked_add(slot_words)?
            .checked_mul(3)?
            .checked_add(AT_SLOTS)?;
        Some(Layout {
            size,
            stride,
            slot_bytes,
            slot_words,
            total,
        })
    }

    fn size_word(&self) -> u64 {
        u64::from(self.size.width()) | u64::from(self.size.height()) << 32
    }

    fn stride_word(&self) -> u64 {
        self.stride as u64 | (self.slot_words as u64) << 32
    }

    /// The words of publication `n`'s slot, its four header words first;
    /// `None` for `n == 0` or a region too short for that slot.
    fn slot<'a>(&self, words: &'a [AtomicU64], n: u64) -> Option<&'a [AtomicU64]> {
        let index = usize::try_from(n.checked_sub(1)? % SLOT_COUNT).ok()?;
        let length = SLOT_HEADER_WORDS + self.slot_words;
        let start = AT_SLOTS + index * length;
        words.get(start..start.checked_add(length)?)
    }
}

/// The ring's length in words for frames of `size`, or `None` when no ring
/// holds that size: a width whose row (four bytes a pixel) is not a
/// multiple of eight bytes, or a length that overflows. The caller refuses
/// such a size before it starts a child.
pub(crate) fn words_for(size: FrameSize) -> Option<usize> {
    Layout::new(size).map(|layout| layout.total)
}

/// Writes the ring's header for `size` and the start's value into a
/// zero-filled region, before the child can run (the host, through the
/// backend's `start`). Writes nothing when no ring holds `size`, and only
/// the words that exist in a short region: the child then refuses it.
pub(crate) fn init(words: &[AtomicU64], size: FrameSize, start_value: u64) {
    let Some(layout) = Layout::new(size) else {
        return;
    };
    let header = [
        (AT_MAGIC, MAGIC),
        (AT_VERSION, VERSION),
        (AT_START, start_value),
        (AT_SIZE, layout.size_word()),
        (AT_STRIDE, layout.stride_word()),
    ];
    for (at, value) in header {
        if let Some(word) = words.get(at) {
            word.store(value, Ordering::SeqCst);
        }
    }
}

/// The start's value a region's header carries, for a test that writes
/// the ring as its child would.
#[cfg(any(test, feature = "fake"))]
pub(crate) fn start_value(words: &[AtomicU64]) -> Option<u64> {
    words.get(AT_START).map(|word| word.load(Ordering::SeqCst))
}

/// The index of publication `n`'s slot's frame-length word, for a test
/// that writes what no child writes.
#[cfg(test)]
pub(crate) fn slot_length_word(size: FrameSize, n: u64) -> Option<usize> {
    let layout = Layout::new(size)?;
    let index = usize::try_from(n.checked_sub(1)? % SLOT_COUNT).ok()?;
    Some(AT_SLOTS + index * (SLOT_HEADER_WORDS + layout.slot_words) + 3)
}

/// Stores `bytes` into `words`, eight bytes a word in the machine's order,
/// four words a step. `bytes` holds exactly `8 * words.len()` bytes.
fn store_words(words: &[AtomicU64], bytes: &[u8]) {
    let (blocks, rest) = bytes.as_chunks::<32>();
    let (word_blocks, word_rest) = words.as_chunks::<4>();
    for (block, four) in blocks.iter().zip(word_blocks) {
        let (parts, _) = block.as_chunks::<8>();
        for (part, word) in parts.iter().zip(four) {
            word.store(u64::from_ne_bytes(*part), Ordering::Relaxed);
        }
    }
    let (parts, _) = rest.as_chunks::<8>();
    for (part, word) in parts.iter().zip(word_rest) {
        word.store(u64::from_ne_bytes(*part), Ordering::Relaxed);
    }
}

/// Loads `words` into `bytes`, the inverse of [`store_words`].
fn load_words(words: &[AtomicU64], bytes: &mut [u8]) {
    let (blocks, rest) = bytes.as_chunks_mut::<32>();
    let (word_blocks, word_rest) = words.as_chunks::<4>();
    for (block, four) in blocks.iter_mut().zip(word_blocks) {
        let (parts, _) = block.as_chunks_mut::<8>();
        for (part, word) in parts.iter_mut().zip(four) {
            *part = word.load(Ordering::Relaxed).to_ne_bytes();
        }
    }
    let (parts, _) = rest.as_chunks_mut::<8>();
    for (part, word) in parts.iter_mut().zip(word_rest) {
        *part = word.load(Ordering::Relaxed).to_ne_bytes();
    }
}

/// The child's side: the only writer of the ring.
#[derive(Debug)]
pub(crate) struct Writer<'a> {
    words: &'a [AtomicU64],
    layout: Layout,
    published: u64,
}

impl<'a> Writer<'a> {
    /// The writer of a region whose header the host wrote for `size` and
    /// `start_value`. `None` when the header says anything else, the
    /// region is shorter than the ring, or no ring holds `size`: the child
    /// refuses such a region.
    pub(crate) fn new(
        words: &'a [AtomicU64],
        size: FrameSize,
        start_value: u64,
    ) -> Option<Writer<'a>> {
        let layout = Layout::new(size)?;
        if words.len() < layout.total {
            return None;
        }
        let expected = [
            (AT_MAGIC, MAGIC),
            (AT_VERSION, VERSION),
            (AT_START, start_value),
            (AT_SIZE, layout.size_word()),
            (AT_STRIDE, layout.stride_word()),
        ];
        for (at, value) in expected {
            if words.get(at)?.load(Ordering::SeqCst) != value {
                return None;
            }
        }
        let published = words.get(AT_PUBLISHED)?.load(Ordering::SeqCst);
        published.is_multiple_of(2).then_some(Writer {
            words,
            layout,
            published,
        })
    }

    /// Publishes `frame` with `epoch` (the child's capture generation's
    /// number) and calls `notify` when no wake was pending. False, writing
    /// nothing, when the frame is not of the ring's size and stride, its
    /// time does not fit 64 bits of nanoseconds, or the count of
    /// publications would overflow.
    pub(crate) fn publish(&mut self, frame: &Frame<'_>, epoch: u64, notify: impl FnOnce()) -> bool {
        self.publish_inner(frame, epoch, notify, || {})
    }

    /// [`Writer::publish`], running `before_even` after the slot's words
    /// are stored and before its even sequence number: the tests' seam, a
    /// no-op in the product. Also under `helper`, so a lane's helper child
    /// can be stopped inside a publish.
    #[cfg(any(test, feature = "fake", feature = "helper"))]
    pub(crate) fn publish_with(
        &mut self,
        frame: &Frame<'_>,
        epoch: u64,
        notify: impl FnOnce(),
        before_even: impl FnOnce(),
    ) -> bool {
        self.publish_inner(frame, epoch, notify, before_even)
    }

    fn publish_inner(
        &mut self,
        frame: &Frame<'_>,
        epoch: u64,
        notify: impl FnOnce(),
        before_even: impl FnOnce(),
    ) -> bool {
        let (bytes, stride) = frame.plane();
        let (Some(bytes), Ok(time)) = (
            bytes.get(..self.layout.slot_bytes),
            u64::try_from(frame.time().as_duration().as_nanos()),
        ) else {
            return false;
        };
        let Some(n) = (self.published / 2).checked_add(1) else {
            return false;
        };
        let (Some(slot), Some(published), Some(wake)) = (
            self.layout.slot(self.words, n),
            self.words.get(AT_PUBLISHED),
            self.words.get(AT_WAKE_PENDING),
        ) else {
            return false;
        };
        if frame.size() != self.layout.size || stride != self.layout.stride {
            return false;
        }
        let Some(([sequence, stamp, generation, length], pixels)) =
            slot.split_at_checked(SLOT_HEADER_WORDS)
        else {
            return false;
        };
        let Some(even) = n.checked_mul(2) else {
            return false;
        };
        // The orderings of `garim-vcam/src/windows/writer.rs:98-114`, call
        // for call: there the stamp and the pixels are plain copies inside
        // the window the odd number opens; here they are relaxed atomic
        // stores, which is as strong or stronger. The odd store alone does
        // not keep the stores after it on ARM64; the fence does
        // (crossbeam's `fence(Release)` after its swap).
        sequence.swap(even - 1, Ordering::SeqCst);
        fence(Ordering::SeqCst);
        stamp.store(time, Ordering::Relaxed);
        generation.store(epoch, Ordering::Relaxed);
        length.store(self.layout.slot_bytes as u64, Ordering::Relaxed);
        store_words(pixels, bytes);
        before_even();
        sequence.store(even, Ordering::SeqCst);
        published.store(even, Ordering::SeqCst);
        self.published = even;
        if wake.swap(1, Ordering::SeqCst) == 0 {
            notify();
        }
        true
    }

    /// Sets one of the four counters (a relaxed store: the counters order
    /// nothing).
    pub(crate) fn set_counter(&self, which: Counter, value: u64) {
        if let Some(word) = self.words.get(AT_COUNTERS + which as usize) {
            word.store(value, Ordering::Relaxed);
        }
    }
}

/// What the newest publication is, judged by the host.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Peek {
    /// Nothing published since the last frame the host kept.
    Nothing,
    /// The slot changed under the read; nothing is kept, and the next wake
    /// tries again.
    Torn,
    /// Something a correct child never writes: the stream is failed and
    /// the child ended.
    Malformed,
    /// Publication `n`, captured at `time` in the child's `epoch`, ready
    /// to be copied with [`Reader::copy`].
    Ready {
        /// The publication's number.
        n: u64,
        /// When its picture was captured.
        time: CaptureTime,
        /// The child's capture generation's number.
        epoch: u64,
    },
}

/// How a copy of a slot ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CopyOutcome {
    /// The words copied are exactly the publication that was peeked.
    Copied,
    /// The slot changed under the copy (or the region or the output did
    /// not hold it): what was copied must not be used.
    Torn,
}

/// The host's side: reads the ring against the host's own copy of the
/// size.
#[derive(Debug)]
pub(crate) struct Reader<'a> {
    words: &'a [AtomicU64],
    layout: Layout,
}

impl<'a> Reader<'a> {
    /// The reader of a region for frames of `size`; `None` when no ring
    /// holds `size`. A short region is not refused here: every read of it
    /// is `Malformed` or `Torn`, never a panic.
    pub(crate) fn new(words: &'a [AtomicU64], size: FrameSize) -> Option<Reader<'a>> {
        Layout::new(size).map(|layout| Reader { words, layout })
    }

    /// Says that the host has looked: the child's next publication calls
    /// its notify again. The host clears it before [`Reader::peek`].
    pub(crate) fn clear_wake_pending(&self) {
        if let Some(word) = self.words.get(AT_WAKE_PENDING) {
            word.store(0, Ordering::SeqCst);
        }
    }

    /// The four counters, in the order of [`Counter`]; zeros where a short
    /// region lacks them.
    pub(crate) fn counters(&self) -> [u64; 4] {
        [0, 1, 2, 3].map(|i| {
            self.words
                .get(AT_COUNTERS + i)
                .map_or(0, |word| word.load(Ordering::Relaxed))
        })
    }

    /// Judges the newest publication after `last_n`, the last one the host
    /// kept, captured at `last_time` (zero before the first). The host's
    /// clock is read through `now` only once the slot's even sequence has
    /// been seen twice, so a frame stamped and published after the host
    /// began its look is not taken as one from the future. A time later
    /// than that reading or before `last_time`, a frame length
    /// other than the host's own, an odd or backward `published`, or a
    /// region too short for the slot is `Malformed`; a slot that changes
    /// under the read is `Torn`.
    pub(crate) fn peek(
        &self,
        last_n: u64,
        last_time: CaptureTime,
        now: &dyn Fn() -> CaptureTime,
    ) -> Peek {
        self.peek_inner(last_n, last_time, now, || {})
    }

    /// [`Reader::peek`], running `after_first_check` after the first
    /// sequence read and before the header is read: the tests' seam.
    #[cfg(test)]
    pub(crate) fn peek_with(
        &self,
        last_n: u64,
        last_time: CaptureTime,
        now: &dyn Fn() -> CaptureTime,
        after_first_check: impl FnOnce(),
    ) -> Peek {
        self.peek_inner(last_n, last_time, now, after_first_check)
    }

    fn peek_inner(
        &self,
        last_n: u64,
        last_time: CaptureTime,
        now: &dyn Fn() -> CaptureTime,
        after_first_check: impl FnOnce(),
    ) -> Peek {
        let Some(published) = self.words.get(AT_PUBLISHED) else {
            return Peek::Malformed;
        };
        let p = published.load(Ordering::SeqCst);
        if p == 0 || Some(p) == last_n.checked_mul(2) {
            return Peek::Nothing;
        }
        let n = p / 2;
        if !p.is_multiple_of(2) || n < last_n {
            return Peek::Malformed;
        }
        let Some([sequence, stamp, generation, length]) = self
            .layout
            .slot(self.words, n)
            .and_then(|slot| slot.first_chunk::<SLOT_HEADER_WORDS>())
        else {
            return Peek::Malformed;
        };
        // crossbeam-utils' `seq_lock.rs` reader: an acquire load, relaxed
        // reads, an acquire fence, a relaxed load; with the cross-check
        // that the slot holds the publication `published` named.
        let first = sequence.load(Ordering::Acquire);
        if first != p {
            return Peek::Torn;
        }
        after_first_check();
        let time = stamp.load(Ordering::Relaxed);
        let epoch = generation.load(Ordering::Relaxed);
        let bytes = length.load(Ordering::Relaxed);
        fence(Ordering::Acquire);
        if sequence.load(Ordering::Relaxed) != first {
            return Peek::Torn;
        }
        // Only now is the header known to be the one the child wrote.
        let time = CaptureTime::from_duration(Duration::from_nanos(time));
        if bytes != self.layout.slot_bytes as u64 || time < last_time || time > now() {
            return Peek::Malformed;
        }
        Peek::Ready { n, time, epoch }
    }

    /// Copies publication `n`'s pixels into `out`, which must be a frame of
    /// the host's size and stride; `Torn` when the slot changed under the
    /// copy, `out` does not hold it, or the region is too short.
    pub(crate) fn copy(&self, n: u64, out: &mut FrameMut<'_>) -> CopyOutcome {
        self.copy_inner(n, out, || {})
    }

    /// [`Reader::copy`], running `after_first_check` after the first
    /// sequence check and before the words are copied: the tests' seam.
    #[cfg(test)]
    pub(crate) fn copy_with(
        &self,
        n: u64,
        out: &mut FrameMut<'_>,
        after_first_check: impl FnOnce(),
    ) -> CopyOutcome {
        self.copy_inner(n, out, after_first_check)
    }

    fn copy_inner(
        &self,
        n: u64,
        out: &mut FrameMut<'_>,
        after_first_check: impl FnOnce(),
    ) -> CopyOutcome {
        let size = out.size();
        let (bytes, stride) = out.plane_mut();
        let (Some(even), Some(slot), Some(bytes)) = (
            n.checked_mul(2),
            self.layout.slot(self.words, n),
            bytes.get_mut(..self.layout.slot_bytes),
        ) else {
            return CopyOutcome::Torn;
        };
        if size != self.layout.size || stride != self.layout.stride {
            return CopyOutcome::Torn;
        }
        let Some(([sequence, ..], pixels)) = slot.split_at_checked(SLOT_HEADER_WORDS) else {
            return CopyOutcome::Torn;
        };
        if sequence.load(Ordering::Acquire) != even {
            return CopyOutcome::Torn;
        }
        after_first_check();
        load_words(pixels, bytes);
        fence(Ordering::Acquire);
        if sequence.load(Ordering::Relaxed) != even {
            return CopyOutcome::Torn;
        }
        CopyOutcome::Copied
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use garim_core::{CaptureGeneration, CaptureTime, FrameBuffer, FrameSize, PixelFormat};
    use proptest::prelude::*;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
    use std::time::Duration;

    // The layout as the design fixes it; the tests read and write words by
    // these indices to pin it and to make states a running writer leaves.
    const HEADER_SIZE: usize = 3;
    const HEADER_STRIDE: usize = 4;
    const PUBLISHED: usize = 5;
    const WAKE_PENDING: usize = 6;
    const SLOTS: usize = 12;
    const SLOT_HEADER: usize = 4;
    const SEQUENCE: usize = 0;
    const TIME: usize = 1;
    const EPOCH: usize = 2;
    const FRAME_BYTES: usize = 3;

    const START: u64 = 0x5eed_0001;
    /// The host clock's reading in these tests: later than every frame.
    const NOW: CaptureTime = CaptureTime::from_duration(Duration::from_secs(1000));

    fn size(width: u32, height: u32) -> FrameSize {
        FrameSize::new(width, height).unwrap()
    }

    fn at(millis: u64) -> CaptureTime {
        CaptureTime::from_duration(Duration::from_millis(millis))
    }

    fn slot_words(size: FrameSize) -> usize {
        (size.width() * 4 * size.height() / 8) as usize
    }

    /// Index of word `field` of slot `slot`'s header.
    fn slot_word(size: FrameSize, slot: usize, field: usize) -> usize {
        SLOTS + slot * (SLOT_HEADER + slot_words(size)) + field
    }

    fn zeroed(size: FrameSize) -> Vec<AtomicU64> {
        (0..words_for(size).unwrap())
            .map(|_| AtomicU64::new(0))
            .collect()
    }

    fn ring(size: FrameSize) -> Vec<AtomicU64> {
        let words = zeroed(size);
        init(&words, size, START);
        words
    }

    fn word(words: &[AtomicU64], index: usize) -> u64 {
        words[index].load(SeqCst)
    }

    fn set(words: &[AtomicU64], index: usize, value: u64) {
        words[index].store(value, SeqCst);
    }

    /// A picture whose first eight bytes are `n` and whose rest is a
    /// pattern of `n`, so two publications never look alike.
    fn picture(size: FrameSize, n: u64) -> FrameBuffer {
        let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let mut view = buffer.frame_mut();
        let (bytes, _) = view.plane_mut();
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = (i as u64).wrapping_mul(7).wrapping_add(n.wrapping_mul(13)) as u8;
        }
        bytes[..8].copy_from_slice(&n.to_le_bytes());
        buffer
    }

    fn plane(buffer: &FrameBuffer) -> (Vec<u8>, usize) {
        let (bytes, stride) = buffer.frame(CaptureGeneration::next(), 0, at(0)).plane();
        (bytes.to_vec(), stride)
    }

    fn publish(writer: &mut Writer<'_>, picture: &FrameBuffer, time: CaptureTime, epoch: u64) {
        let frame = picture.frame(CaptureGeneration::next(), 0, time);
        assert!(writer.publish(&frame, epoch, || {}));
    }

    /// Publishes picture `n` at `n` milliseconds with epoch `n / 2`.
    fn publish_n(writer: &mut Writer<'_>, size: FrameSize, n: u64) {
        publish(writer, &picture(size, n), at(n), n / 2);
    }

    /// Copies publication `n` into a fresh buffer of the host's size.
    fn copy_out(reader: &Reader<'_>, size: FrameSize, n: u64) -> (CopyOutcome, FrameBuffer) {
        let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let outcome = reader.copy(n, &mut out.frame_mut());
        (outcome, out)
    }

    fn ready(n: u64, time: CaptureTime, epoch: u64) -> Peek {
        Peek::Ready { n, time, epoch }
    }

    #[test]
    fn an_all_zero_region_has_nothing_published() {
        let s = size(4, 2);
        let words = zeroed(s);
        let reader = Reader::new(&words, s).unwrap();
        assert_eq!(reader.peek(0, at(0), &|| NOW), Peek::Nothing);
    }

    #[test]
    fn the_layout_is_the_header_the_counters_and_three_slots() {
        let s = size(1280, 720);
        assert_eq!(
            words_for(s),
            Some(SLOTS + 3 * (SLOT_HEADER + 1280 * 4 * 720 / 8))
        );
        // The pool's stride is four bytes a pixel (`FrameBuffer::new`), and
        // the ring copies whole words: a row that is not a multiple of eight
        // bytes has no ring.
        assert_eq!(words_for(size(5, 2)), None);
        let words = zeroed(size(4, 2));
        assert!(Reader::new(&words, size(5, 2)).is_none());
    }

    #[test]
    fn a_frame_crosses_unchanged() {
        // 6x3: 72 bytes, nine words, not a multiple of the four-word step.
        for s in [size(1280, 720), size(6, 3)] {
            let words = ring(s);
            let mut writer = Writer::new(&words, s, START).unwrap();
            let source = picture(s, 1);
            publish(&mut writer, &source, at(40), 9);
            let reader = Reader::new(&words, s).unwrap();
            assert_eq!(reader.peek(0, at(0), &|| NOW), ready(1, at(40), 9));
            let (outcome, out) = copy_out(&reader, s, 1);
            assert_eq!(outcome, CopyOutcome::Copied);
            let (sent, stride) = plane(&source);
            assert_eq!(plane(&out), (sent, stride));
            assert_eq!(stride, s.width() as usize * 4);
            assert_eq!(word(&words, HEADER_STRIDE) & 0xffff_ffff, stride as u64);
        }
    }

    #[test]
    fn a_slot_being_written_is_torn() {
        let s = size(4, 2);
        let words = ring(s);
        let mut writer = Writer::new(&words, s, START).unwrap();
        let reader = Reader::new(&words, s).unwrap();
        publish_n(&mut writer, s, 1);
        assert_eq!(reader.peek(0, at(0), &|| NOW), ready(1, at(1), 0));
        // The reader holds publication 1 between its peek and its copy;
        // the writer laps it, and the copy runs while slot 0 is odd for
        // publication 4 (the writer's seam).
        publish_n(&mut writer, s, 2);
        publish_n(&mut writer, s, 3);
        let mut during = None;
        let four = picture(s, 4);
        let frame = four.frame(CaptureGeneration::next(), 0, at(4));
        assert!(writer.publish_with(
            &frame,
            2,
            || {},
            || {
                during = Some(copy_out(&reader, s, 1).0);
            }
        ));
        assert_eq!(during, Some(CopyOutcome::Torn));
        // A peek that read `published` before the writer began the lap
        // finds the slot odd: the state that reader sees, made by hand.
        let words = ring(s);
        let mut writer = Writer::new(&words, s, START).unwrap();
        publish_n(&mut writer, s, 1);
        set(&words, slot_word(s, 0, SEQUENCE), 7);
        let reader = Reader::new(&words, s).unwrap();
        assert_eq!(reader.peek(0, at(0), &|| NOW), Peek::Torn);
    }

    #[test]
    fn a_slot_rewritten_during_the_copy_is_torn() {
        let s = size(4, 2);
        let words = ring(s);
        let mut writer = Writer::new(&words, s, START).unwrap();
        let reader = Reader::new(&words, s).unwrap();
        publish_n(&mut writer, s, 1);
        assert_eq!(reader.peek(0, at(0), &|| NOW), ready(1, at(1), 0));
        // The first check passes; the writer laps slot 0 before the words
        // are copied; the second check sees it.
        let mut out = FrameBuffer::new(PixelFormat::Bgra8, s).unwrap();
        let outcome = reader.copy_with(1, &mut out.frame_mut(), || {
            for n in 2..=4 {
                publish_n(&mut writer, s, n);
            }
        });
        assert_eq!(outcome, CopyOutcome::Torn);
        assert_eq!(word(&words, slot_word(s, 0, SEQUENCE)), 8);
    }

    #[test]
    fn a_header_rewritten_before_its_check_is_torn_not_malformed() {
        let s = size(4, 2);
        let words = ring(s);
        let mut writer = Writer::new(&words, s, START).unwrap();
        let reader = Reader::new(&words, s).unwrap();
        publish_n(&mut writer, s, 1);
        // After the first sequence read the writer laps slot 0 with a time
        // past the host's clock, which judged on its own is malformed.
        let late = CaptureTime::from_duration(NOW.as_duration() + Duration::from_millis(1));
        let peek = reader.peek_with(0, at(0), &|| NOW, || {
            publish_n(&mut writer, s, 2);
            publish_n(&mut writer, s, 3);
            publish(&mut writer, &picture(s, 4), late, 2);
        });
        assert_eq!(peek, Peek::Torn);
        assert_eq!(reader.peek(0, at(0), &|| NOW), Peek::Malformed);
    }

    #[test]
    fn a_lapped_reader_is_torn_and_takes_the_newest_next() {
        let s = size(4, 2);
        let words = ring(s);
        let mut writer = Writer::new(&words, s, START).unwrap();
        let reader = Reader::new(&words, s).unwrap();
        publish_n(&mut writer, s, 1);
        assert_eq!(reader.peek(0, at(0), &|| NOW), ready(1, at(1), 0));
        for n in 2..=4 {
            publish_n(&mut writer, s, n);
        }
        assert_eq!(copy_out(&reader, s, 1).0, CopyOutcome::Torn);
        assert_eq!(reader.peek(0, at(0), &|| NOW), ready(4, at(4), 2));
        let (outcome, out) = copy_out(&reader, s, 4);
        assert_eq!(outcome, CopyOutcome::Copied);
        assert_eq!(plane(&out), plane(&picture(s, 4)));
    }

    #[test]
    fn a_slot_left_odd_for_good_is_never_handed_on() {
        let s = size(4, 2);
        let words = ring(s);
        let mut writer = Writer::new(&words, s, START).unwrap();
        let reader = Reader::new(&words, s).unwrap();
        publish_n(&mut writer, s, 1);
        assert_eq!(reader.peek(0, at(0), &|| NOW), ready(1, at(1), 0));
        publish_n(&mut writer, s, 2);
        publish_n(&mut writer, s, 3);
        // The writer died inside publication 4: slot 0 odd and half
        // written, `published` still at 3.
        set(&words, slot_word(s, 0, SEQUENCE), 7);
        set(&words, slot_word(s, 0, TIME), 0);
        set(&words, slot_word(s, 0, SLOT_HEADER), u64::MAX);
        for _ in 0..3 {
            assert_eq!(copy_out(&reader, s, 1).0, CopyOutcome::Torn);
        }
        assert_eq!(reader.peek(0, at(0), &|| NOW), ready(3, at(3), 1));
        let (outcome, out) = copy_out(&reader, s, 3);
        assert_eq!(outcome, CopyOutcome::Copied);
        assert_eq!(plane(&out), plane(&picture(s, 3)));
        for _ in 0..3 {
            assert_eq!(reader.peek(3, at(3), &|| NOW), Peek::Nothing);
        }
    }

    #[test]
    fn a_header_that_does_not_fit_is_malformed_and_copies_nothing() {
        let s = size(4, 2);
        let bytes = 4 * 4 * 2;
        let words = ring(s);
        let mut writer = Writer::new(&words, s, START).unwrap();
        publish_n(&mut writer, s, 1);
        let reader = Reader::new(&words, s).unwrap();
        let field = slot_word(s, 0, FRAME_BYTES);
        assert_eq!(word(&words, field), bytes);
        for wrong in [0, bytes - 8, bytes + 8, u64::MAX] {
            set(&words, field, wrong);
            assert_eq!(reader.peek(0, at(0), &|| NOW), Peek::Malformed, "{wrong}");
        }
        set(&words, field, bytes);
        // The region's own header claiming a larger frame is not read:
        // the host copies its own size's words and nothing beyond them.
        set(&words, HEADER_SIZE, 64 | 64 << 32);
        set(&words, HEADER_STRIDE, 256 | 2048 << 32);
        assert_eq!(reader.peek(0, at(0), &|| NOW), ready(1, at(1), 0));
        let (outcome, out) = copy_out(&reader, s, 1);
        assert_eq!(outcome, CopyOutcome::Copied);
        assert_eq!(plane(&out), plane(&picture(s, 1)));
    }

    #[test]
    fn a_future_or_backward_time_is_malformed() {
        let s = size(4, 2);
        let late = CaptureTime::from_duration(NOW.as_duration() + Duration::from_nanos(1));
        for (time, expected) in [(late, Peek::Malformed), (NOW, ready(1, NOW, 0))] {
            let words = ring(s);
            let mut writer = Writer::new(&words, s, START).unwrap();
            publish(&mut writer, &picture(s, 1), time, 0);
            let reader = Reader::new(&words, s).unwrap();
            assert_eq!(reader.peek(0, at(0), &|| NOW), expected);
        }
        // The host kept publication 1 at 20 ms; the next may not be older.
        for (millis, expected) in [(19, Peek::Malformed), (20, ready(2, at(20), 0))] {
            let words = ring(s);
            let mut writer = Writer::new(&words, s, START).unwrap();
            publish(&mut writer, &picture(s, 1), at(20), 0);
            publish(&mut writer, &picture(s, 2), at(millis), 0);
            let reader = Reader::new(&words, s).unwrap();
            assert_eq!(reader.peek(1, at(20), &|| NOW), expected);
        }
    }

    #[test]
    fn a_short_region_is_malformed_not_a_panic() {
        let s = size(4, 2);
        let words = ring(s);
        let mut writer = Writer::new(&words, s, START).unwrap();
        for n in 1..=3 {
            publish_n(&mut writer, s, n);
        }
        // Publication 3 is in the last slot, so every shorter region cuts
        // the word `published` or that slot.
        for len in 0..words.len() {
            let short: Vec<AtomicU64> = words[..len]
                .iter()
                .map(|w| AtomicU64::new(w.load(SeqCst)))
                .collect();
            let reader = Reader::new(&short, s).unwrap();
            assert_eq!(reader.peek(0, at(0), &|| NOW), Peek::Malformed, "{len}");
            assert_eq!(copy_out(&reader, s, 3).0, CopyOutcome::Torn, "{len}");
        }
    }

    #[test]
    fn three_publications_use_three_slots_in_turn() {
        let s = size(4, 2);
        let words = ring(s);
        let mut writer = Writer::new(&words, s, START).unwrap();
        for n in 1..=4_u64 {
            publish(&mut writer, &picture(s, n), at(10 * n), 100 + n);
            let slot = ((n - 1) % 3) as usize;
            assert_eq!(word(&words, PUBLISHED), 2 * n);
            assert_eq!(word(&words, slot_word(s, slot, SEQUENCE)), 2 * n);
            assert_eq!(word(&words, slot_word(s, slot, TIME)), 10 * n * 1_000_000);
            assert_eq!(word(&words, slot_word(s, slot, EPOCH)), 100 + n);
            assert_eq!(word(&words, slot_word(s, slot, FRAME_BYTES)), 32);
        }
        let sequences: Vec<u64> = (0..3)
            .map(|slot| word(&words, slot_word(s, slot, SEQUENCE)))
            .collect();
        assert_eq!(sequences, [8, 4, 6]);
    }

    #[test]
    fn a_wake_is_signalled_once_until_the_reader_clears_it() {
        let s = size(4, 2);
        let words = ring(s);
        let mut writer = Writer::new(&words, s, START).unwrap();
        let reader = Reader::new(&words, s).unwrap();
        let calls = Cell::new(0);
        let picture = picture(s, 1);
        let send = |writer: &mut Writer<'_>, millis| {
            let frame = picture.frame(CaptureGeneration::next(), 0, at(millis));
            assert!(writer.publish(&frame, 0, || calls.set(calls.get() + 1)));
        };
        send(&mut writer, 1);
        send(&mut writer, 2);
        assert_eq!((calls.get(), word(&words, WAKE_PENDING)), (1, 1));
        reader.clear_wake_pending();
        assert_eq!(word(&words, WAKE_PENDING), 0);
        send(&mut writer, 3);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn a_frame_of_another_size_is_refused_and_publishes_nothing() {
        let s = size(4, 2);
        let words = ring(s);
        let mut writer = Writer::new(&words, s, START).unwrap();
        let other = picture(size(6, 2), 1);
        let frame = other.frame(CaptureGeneration::next(), 0, at(1));
        assert!(!writer.publish(&frame, 0, || {}));
        assert_eq!(word(&words, PUBLISHED), 0);
        let reader = Reader::new(&words, s).unwrap();
        assert_eq!(reader.peek(0, at(0), &|| NOW), Peek::Nothing);
    }

    #[test]
    fn a_writer_refuses_a_region_of_another_start_or_size() {
        let s = size(4, 2);
        let words = ring(s);
        assert!(Writer::new(&words, s, START + 1).is_none());
        assert!(Writer::new(&words, size(2, 4), START).is_none());
        assert!(Writer::new(&zeroed(s), s, START).is_none());
        assert!(Writer::new(&words, s, START).is_some());
    }

    /// The child maps whole pages before it knows the size: a region
    /// longer than the ring is accepted, one shorter is refused.
    #[test]
    fn a_writer_accepts_a_longer_region_and_refuses_a_shorter_one() {
        let s = size(4, 2);
        let needed = words_for(s).unwrap();
        let longer: Vec<AtomicU64> = (0..needed + 100).map(|_| AtomicU64::new(0)).collect();
        init(&longer, s, START);
        let mut writer = Writer::new(&longer, s, START).unwrap();
        publish_n(&mut writer, s, 1);
        assert!(Writer::new(&longer[..needed], s, START).is_some());
        assert!(Writer::new(&longer[..needed - 1], s, START).is_none());
    }

    #[test]
    fn the_counters_cross() {
        let s = size(4, 2);
        let words = ring(s);
        let writer = Writer::new(&words, s, START).unwrap();
        let reader = Reader::new(&words, s).unwrap();
        assert_eq!(reader.counters(), [0; 4]);
        writer.set_counter(Counter::LateDrops, 1);
        writer.set_counter(Counter::LastBufferCode, u64::MAX);
        writer.set_counter(Counter::UnknownCode, 3);
        writer.set_counter(Counter::OutOfBounds, 4);
        assert_eq!(reader.counters(), [1, u64::MAX, 3, 4]);
        assert_eq!(
            &words[8..12]
                .iter()
                .map(|w| w.load(SeqCst))
                .collect::<Vec<_>>(),
            &[1, u64::MAX, 3, 4]
        );
        let short = &words[..10];
        assert_eq!(
            Reader::new(short, s).unwrap().counters(),
            [1, u64::MAX, 0, 0]
        );
    }

    /// What the host keeps between reads, as the reader thread does.
    struct Kept {
        n: u64,
        time: CaptureTime,
    }

    /// The property test's frame size: six words a slot, so the copy's
    /// four-word step has a remainder.
    const PROPERTY_SIZE: (u32, u32) = (6, 2);

    fn property_size() -> FrameSize {
        size(PROPERTY_SIZE.0, PROPERTY_SIZE.1)
    }

    /// Publishes the next picture, `written + 1`, running `before_even`
    /// while its slot is odd.
    fn write_next(writer: &mut Writer<'_>, written: &mut u64, before_even: impl FnOnce()) {
        let n = *written + 1;
        let picture = picture(property_size(), n);
        let frame = picture.frame(CaptureGeneration::next(), 0, at(n));
        assert!(writer.publish_with(&frame, n / 2, || {}, before_even));
        *written = n;
    }

    /// One read by the host, with the writer's steps that `inside_peek` and
    /// `inside_copy` make placed inside the reader's two windows. Whatever
    /// is copied whole must be exactly the publication it was peeked as.
    fn read(
        reader: &Reader<'_>,
        kept: &mut Kept,
        inside_peek: impl FnOnce(),
        inside_copy: impl FnOnce(),
    ) {
        let s = property_size();
        match reader.peek_with(kept.n, kept.time, &|| NOW, inside_peek) {
            Peek::Nothing | Peek::Torn => {}
            Peek::Malformed => panic!("a correct writer was read as malformed"),
            Peek::Ready { n, time, epoch } => {
                assert!(n > kept.n);
                assert_eq!((time, epoch), (at(n), n / 2));
                let mut out = FrameBuffer::new(PixelFormat::Bgra8, s).unwrap();
                if reader.copy_with(n, &mut out.frame_mut(), inside_copy) == CopyOutcome::Copied {
                    assert_eq!(plane(&out), plane(&picture(s, n)));
                    *kept = Kept { n, time };
                }
            }
        }
    }

    #[derive(Clone, Debug)]
    enum Step {
        Write,
        Read,
        ReadInsideWrite,
        WriteInsidePeek(u8),
        WriteInsideCopy(u8),
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            Just(Step::Write),
            Just(Step::Read),
            Just(Step::ReadInsideWrite),
            (1_u8..=4).prop_map(Step::WriteInsidePeek),
            (1_u8..=4).prop_map(Step::WriteInsideCopy),
        ]
    }

    proptest! {
        /// One writer's publications interleaved with the host's reads at
        /// every window either side opens (the writer's odd sequence, the
        /// reader's header read and its copy): a read gives a whole frame,
        /// exactly as published, or `Torn` (or nothing new), never a mix
        /// and never `Malformed`; and after the last step the newest frame
        /// is taken. It runs in one thread, in program order, so it cannot
        /// show the orderings on a weakly ordered machine (Arm): those
        /// follow crossbeam-utils' `seq_lock.rs` and
        /// `garim-vcam/src/windows/writer.rs`, which says the same of its
        /// own tests.
        #[test]
        fn a_reader_interleaved_with_the_writer_gets_whole_frames_or_torn(
            steps in proptest::collection::vec(step(), 1..64),
        ) {
            let s = property_size();
            let words = ring(s);
            let mut writer = Writer::new(&words, s, START).unwrap();
            let reader = Reader::new(&words, s).unwrap();
            let mut written = 0;
            let mut kept = Kept { n: 0, time: at(0) };
            for step in steps {
                match step {
                    Step::Write => write_next(&mut writer, &mut written, || {}),
                    Step::Read => read(&reader, &mut kept, || {}, || {}),
                    Step::ReadInsideWrite => write_next(&mut writer, &mut written, || {
                        read(&reader, &mut kept, || {}, || {});
                    }),
                    Step::WriteInsidePeek(k) => read(&reader, &mut kept, || {
                        for _ in 0..k {
                            write_next(&mut writer, &mut written, || {});
                        }
                    }, || {}),
                    Step::WriteInsideCopy(k) => read(&reader, &mut kept, || {}, || {
                        for _ in 0..k {
                            write_next(&mut writer, &mut written, || {});
                        }
                    }),
                }
            }
            read(&reader, &mut kept, || {}, || {});
            prop_assert_eq!(kept.n, written);
        }
    }
}
