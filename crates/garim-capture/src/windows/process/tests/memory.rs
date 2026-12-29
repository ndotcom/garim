// SPDX-License-Identifier: GPL-3.0-or-later
//! One start's memory: the kinds of the kernel objects as the child checks
//! them, a fresh section reads zero, the ring and the two queues lie apart,
//! and a view too small for its layout is refused. (That no handle a start
//! makes is inheritable is in `backend.rs`, which starts a process.)

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::memory::{Direction, WinRegion, region_bytes};
use super::super::queue::QUEUE_WORDS;
use super::super::sys::{self, Kind};
use crate::process::seams::Region;

/// A ring's length for these tests (any multiple of 8 bytes works).
const RING_WORDS: usize = 1000;

fn range(words: &[AtomicU64]) -> Range<usize> {
    let start = words.as_ptr() as usize;
    start..start + words.len() * 8
}

fn region(ring_words: usize) -> WinRegion {
    let bytes = region_bytes(ring_words).unwrap();
    let section = sys::section(bytes).unwrap();
    WinRegion::new(sys::map(&section, bytes).unwrap(), ring_words).unwrap()
}

#[test]
fn a_real_section_is_a_section_and_a_real_event_is_an_event() {
    let section = sys::section(4096).unwrap();
    assert_eq!(sys::kind_of(&section).unwrap(), Kind::Section);
    let event = sys::event().unwrap();
    assert_eq!(sys::kind_of(&event).unwrap(), Kind::Event);
    let mutex = sys::mutex().unwrap();
    assert_eq!(sys::kind_of(&mutex).unwrap(), Kind::Other);
    let process = sys::open_process(std::process::id(), sys::SYNCHRONIZE).unwrap();
    assert_eq!(sys::kind_of(&process).unwrap(), Kind::Other);
}

#[test]
fn a_new_section_is_all_zero() {
    let region = region(RING_WORDS);
    let all = region
        .words()
        .iter()
        .chain(region.queue(Direction::ToChild))
        .chain(region.queue(Direction::ToHost));
    assert!(all.into_iter().all(|word| word.load(Ordering::SeqCst) == 0));
}

#[test]
fn the_ring_and_the_queues_do_not_overlap() {
    let region = region(RING_WORDS);
    let ring = range(region.words());
    let to_child = range(region.queue(Direction::ToChild));
    let to_host = range(region.queue(Direction::ToHost));
    assert_eq!(region.words().len(), RING_WORDS);
    assert_eq!(region.queue(Direction::ToChild).len(), QUEUE_WORDS);
    assert_eq!(region.queue(Direction::ToHost).len(), QUEUE_WORDS);
    // Back to back, in this order, every start a multiple of 8.
    assert_eq!(ring.end, to_child.start);
    assert_eq!(to_child.end, to_host.start);
    assert!(
        [ring.start, to_child.start, to_host.start]
            .iter()
            .all(|at| at % 8 == 0)
    );
}

#[test]
fn a_view_too_small_for_its_layout_is_refused() {
    let small = region_bytes(RING_WORDS).unwrap();
    let section = sys::section(small).unwrap();
    let view = sys::map(&section, small).unwrap();
    // The page rounding may leave room for a few more words; ask for far more.
    assert!(WinRegion::new(view, RING_WORDS + 1_000_000).is_err());
}

#[test]
fn the_layouts_size_is_the_ring_and_two_queues() {
    assert_eq!(
        region_bytes(RING_WORDS),
        Some((RING_WORDS + 2 * QUEUE_WORDS) * 8)
    );
    assert_eq!(region_bytes(usize::MAX), None);
}
