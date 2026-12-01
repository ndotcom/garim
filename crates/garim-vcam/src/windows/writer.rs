// SPDX-License-Identifier: GPL-3.0-or-later
//! The host's writes into `Frames`: the header with the magic last, the
//! host state, and one frame into a slot under the sequence rule of
//! ADR-0021.
//!
//! A frame is written as crossbeam-utils 0.8.23's sequence lock writes
//! (`seq_lock.rs` L50-53: a swap to the odd value, then a fence, before the
//! plain writes; L91-93: the closing store): the odd sequence number, a
//! `SeqCst` fence, the pixels, the stamp, the even sequence number, then
//! the published value. Every shared store is `SeqCst` (ADR-0021:
//! "interlocked"). The section is never read back: the host keeps its own
//! copy of the published value.

use std::sync::atomic::{Ordering, fence};

use super::layout::{
    FRAMES_HEADER_SIZE, FRAMES_OFFSET_HOST_STATE, FRAMES_OFFSET_PUBLISHED, next_write,
    write_frames_header,
};
use super::sys::{FramesView, PIXEL_BYTES};

/// The host's writer of one `Frames` section.
#[derive(Debug)]
pub(super) struct FramesWriter {
    /// The newest published value, as last stored.
    published: u32,
}

impl FramesWriter {
    /// Stores the header (state starting, published 0): every word but the
    /// magic, then the magic, so a filter that opens the name between the
    /// creation and the last store sees a zero magic and refuses it.
    /// `None` when the view lacks a header word, which a mapping of the
    /// layout's size never does.
    pub(super) fn init(view: &FramesView) -> Option<FramesWriter> {
        FramesWriter::init_with(view, || {})
    }

    /// [`FramesWriter::init`] with `before_magic` run just before the magic
    /// is stored: the tests' seam.
    pub(super) fn init_with(
        view: &FramesView,
        before_magic: impl FnOnce(),
    ) -> Option<FramesWriter> {
        let mut header = [0_u8; FRAMES_HEADER_SIZE as usize];
        write_frames_header(&mut header).ok()?;
        let words = header.as_chunks::<4>().0;
        for (index, &word) in words.iter().enumerate().skip(1) {
            let value = u32::from_le_bytes(word);
            view.header_word(index)?.store(value, Ordering::SeqCst);
        }
        before_magic();
        let magic = u32::from_le_bytes(*words.first()?);
        view.header_word(0)?.store(magic, Ordering::SeqCst);
        Some(FramesWriter { published: 0 })
    }

    /// Stores the host state (`HOST_STARTING`, `HOST_RUNNING` or
    /// `HOST_STOPPING`).
    pub(super) fn set_state(view: &FramesView, state: u32) {
        if let Some(word) = view.header_word(FRAMES_OFFSET_HOST_STATE as usize / 4) {
            word.store(state, Ordering::SeqCst);
        }
    }

    /// Writes one frame into the slot after the newest and publishes it,
    /// stamped with `now()` read after the pixels are copied. False, with
    /// no word stored and nothing published, when `bytes` is not exactly
    /// one picture. Allocates nothing and takes no lock.
    pub(super) fn write(
        &mut self,
        view: &mut FramesView,
        bytes: &[u8],
        now: impl FnOnce() -> u64,
    ) -> bool {
        self.write_with(view, bytes, now, || {})
    }

    /// [`FramesWriter::write`] with `before_even` run after the pixels and
    /// the stamp, before the even sequence number is stored: the tests'
    /// seam.
    pub(super) fn write_with(
        &mut self,
        view: &mut FramesView,
        bytes: &[u8],
        now: impl FnOnce() -> u64,
        before_even: impl FnOnce(),
    ) -> bool {
        if bytes.len() != PIXEL_BYTES {
            return false;
        }
        let write = next_write(self.published);
        let Some(sequence) = view.sequence(write.slot) else {
            return false;
        };
        sequence.swap(write.writing, Ordering::SeqCst);
        // The odd store alone does not order the plain writes after it: on
        // ARM64 the pixels could become visible before it. The fence keeps
        // them after it (crossbeam's `fence(Release)` after its swap). No
        // test can show a missing fence, since a test steps the writer in
        // program order; review keeps it.
        fence(Ordering::SeqCst);
        if !view.write_pixels(write.slot, bytes) || !view.write_stamp(write.slot, now()) {
            return false;
        }
        before_even();
        let (Some(sequence), Some(published)) = (
            view.sequence(write.slot),
            view.header_word(FRAMES_OFFSET_PUBLISHED as usize / 4),
        ) else {
            return false;
        };
        sequence.store(write.written, Ordering::SeqCst);
        published.store(write.written, Ordering::SeqCst);
        self.published = write.written;
        true
    }
}
