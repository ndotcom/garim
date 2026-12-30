// SPDX-License-Identifier: GPL-3.0-or-later
//! The child's taking of its handles, with this test process standing in
//! for the host (the child duplicates from the process the token names,
//! which may be itself): what it takes, what it refuses, and the check of
//! its own hardening, and the catch the entry runs inside. The paths that
//! need a second process are run by the helper binary's roles.

use super::super::enter::{carries_hardening, caught, take};
use super::super::memory::region_bytes;
use super::super::spawn::Token;
use super::super::sys::{self, Owned};
use crate::process::child::EXIT_PANICKED;
use crate::process::hardening::{WINDOWS_ERROR_MODE, WINDOWS_FAULT_REPORTING_FLAGS};
use crate::process::seams::Region;

const RING_WORDS: u64 = 64;

/// What a host makes for one start, kept alive by the test.
struct Host {
    section: Owned,
    frame: Owned,
    to_child: Owned,
    to_host: Owned,
}

fn host() -> Host {
    let bytes = region_bytes(RING_WORDS as usize).unwrap();
    Host {
        section: sys::section(bytes).unwrap(),
        frame: sys::event().unwrap(),
        to_child: sys::event().unwrap(),
        to_host: sys::event().unwrap(),
    }
}

impl Host {
    fn token(&self) -> Token {
        Token {
            host: std::process::id(),
            section: self.section.value(),
            frame: self.frame.value(),
            to_child: self.to_child.value(),
            to_host: self.to_host.value(),
            section_bytes: region_bytes(RING_WORDS as usize).unwrap() as u64,
            ring_words: RING_WORDS,
        }
    }
}

#[test]
fn the_child_takes_its_handles_and_maps_the_section() {
    let host = host();
    let taken = take(&host.token()).unwrap();
    assert_eq!(taken.region.words().len(), RING_WORDS as usize);
    for handle in [&taken.watch, &taken.frame, &taken.to_child, &taken.to_host] {
        assert!(!handle.inheritable().unwrap());
    }
    // The section it mapped is the host's: a word written here reads there.
    taken.region.words()[0].store(7, std::sync::atomic::Ordering::SeqCst);
    let bytes = region_bytes(RING_WORDS as usize).unwrap();
    let mine = sys::map(&host.section, bytes).unwrap();
    assert_eq!(mine.words()[0].load(std::sync::atomic::Ordering::SeqCst), 7);
}

#[test]
fn a_handle_of_the_wrong_kind_is_refused() {
    let host = host();
    let mutex = sys::mutex().unwrap();
    let event_as_section = Token {
        section: host.frame.value(),
        ..host.token()
    };
    assert!(take(&event_as_section).is_err());
    let mutex_as_event = Token {
        to_host: mutex.value(),
        ..host.token()
    };
    assert!(take(&mutex_as_event).is_err());
    let section_as_event = Token {
        frame: host.section.value(),
        ..host.token()
    };
    assert!(take(&section_as_event).is_err());
}

#[test]
fn a_section_of_another_size_is_refused() {
    let host = host();
    // A layout consistent in itself but larger than the section.
    let too_big = Token {
        section_bytes: region_bytes(RING_WORDS as usize * 64).unwrap() as u64,
        ring_words: RING_WORDS * 64,
        ..host.token()
    };
    assert!(take(&too_big).is_err());
    let other_ring = Token {
        ring_words: RING_WORDS + 8,
        ..host.token()
    };
    assert!(take(&other_ring).is_err());
}

#[test]
fn a_host_id_that_is_not_a_process_or_a_value_that_is_no_handle_is_refused() {
    let host = host();
    // Process ids are multiples of four; 1 is never one.
    let no_process = Token {
        host: 1,
        ..host.token()
    };
    assert!(take(&no_process).is_err());
    let no_handle = Token {
        to_child: 0xFFFF_FFF0,
        ..host.token()
    };
    assert!(take(&no_handle).is_err());
}

#[test]
fn the_childs_check_needs_both_settings() {
    let mode = WINDOWS_ERROR_MODE;
    let flags = WINDOWS_FAULT_REPORTING_FLAGS;
    assert!(carries_hardening(mode, Ok(flags)));
    assert!(carries_hardening(mode | 0x8000, Ok(flags | 0x4)));
    assert!(!carries_hardening(0, Ok(flags)));
    assert!(!carries_hardening(mode & !0x0002, Ok(flags)));
    assert!(!carries_hardening(mode, Ok(0)));
    assert!(!carries_hardening(
        mode,
        Err(std::io::Error::other("refused"))
    ));
}

#[test]
fn a_panic_in_the_entry_gives_3() {
    assert_eq!(caught(|| panic!("a panic before the loop")), EXIT_PANICKED);
    assert_eq!(EXIT_PANICKED, 3);
    assert_eq!(caught(|| 2), 2);
}

#[test]
fn the_entry_runs_inside_the_catch() {
    let source = include_str!("../enter.rs").replace("\r\n", "\n");
    for text in [source.clone(), source.replace('\n', "\r\n")] {
        let text = text.replace("\r\n", "\n");
        let body: Vec<&str> = text
            .lines()
            .skip_while(|line| !line.starts_with("pub(crate) fn enter("))
            .take_while(|line| *line != "}")
            .collect();
        assert!(!body.is_empty(), "no `enter`");
        assert!(
            body.iter()
                .any(|line| line.contains("ender.end(caught(|| run(")),
            "{body:?}"
        );
    }
}
