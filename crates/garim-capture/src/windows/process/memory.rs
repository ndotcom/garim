// SPDX-License-Identifier: GPL-3.0-or-later
//! One start's memory (ADR-0032): ONE unnamed section per start, fresh
//! (so zero-filled: "The initial contents of the pages in a file mapping
//! object backed by the operating system paging file are 0 (zero).",
//! Microsoft's `CreateFileMappingW` page), with the default security and
//! one read-write handle and view on each side: both sides write, no
//! reduced copy is handed out, the section has no name to open, and
//! whoever can duplicate it from either process already holds that
//! process.
//!
//! Layout in 8-byte words: the ring (`ring_words`, the host's
//! `ring::words_for(size)`), then the queue to the child, then the queue to
//! the host ([`QUEUE_WORDS`] each).

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use super::queue::QUEUE_WORDS;
use super::sys::{Owned, View, view_bytes};
use crate::process::seams::Region;

/// Which way a queue carries records.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Direction {
    /// From the host to the child.
    ToChild,
    /// From the child to the host.
    ToHost,
}

/// The bytes of one start's section for a ring of `ring_words`, or `None`
/// when that overflows.
pub(super) fn region_bytes(ring_words: usize) -> Option<usize> {
    ring_words.checked_add(2 * QUEUE_WORDS)?.checked_mul(8)
}

/// A mapped view too small for its layout.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct TooSmall;

/// One start's mapped section: the ring and the two queues.
pub struct WinRegion {
    view: View,
    ring_words: usize,
    /// The host's section and shared events, held for as long as the
    /// region: the child takes them by their values in the host, which
    /// must not name another object meanwhile.
    _kept: Vec<Arc<Owned>>,
}

impl WinRegion {
    /// The region over `view` with a ring of `ring_words`; [`TooSmall`]
    /// unless the view holds the whole layout, both as mapped and as the
    /// system reports it.
    pub(super) fn new(view: View, ring_words: usize) -> Result<WinRegion, TooSmall> {
        let needed = region_bytes(ring_words).ok_or(TooSmall)?;
        if view.words().len() * 8 < needed || view_bytes(&view) < needed {
            return Err(TooSmall);
        }
        Ok(WinRegion {
            view,
            ring_words,
            _kept: Vec::new(),
        })
    }

    /// The region holding `handles` (the host's section and events) for
    /// as long as it lives.
    pub(super) fn keeping(mut self, handles: Vec<Arc<Owned>>) -> WinRegion {
        self._kept = handles;
        self
    }

    /// The handles it holds, for the tests' look.
    #[cfg(test)]
    pub(super) fn kept(&self) -> &[Arc<Owned>] {
        &self._kept
    }

    /// The words of the queue that carries records `direction`.
    pub(super) fn queue(&self, direction: Direction) -> &[AtomicU64] {
        let start = match direction {
            Direction::ToChild => self.ring_words,
            Direction::ToHost => self.ring_words + QUEUE_WORDS,
        };
        // `new` checked that the layout fits; an empty slice otherwise,
        // which every queue operation reads as broken.
        self.view
            .words()
            .get(start..start + QUEUE_WORDS)
            .unwrap_or_default()
    }
}

impl Region for WinRegion {
    fn words(&self) -> &[AtomicU64] {
        self.view.words().get(..self.ring_words).unwrap_or_default()
    }
}
