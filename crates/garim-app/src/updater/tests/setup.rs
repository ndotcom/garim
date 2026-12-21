// SPDX-License-Identifier: GPL-3.0-or-later
//! The pressed install on Windows as a pure machine: which press may start
//! Setup, what its signal and its end do, and what is remembered.

use std::io;

use garim_vcam::ReaderCount;

use crate::updater::setup::{
    Ended, Events, Exit, Held, Phase, Rows, Setup, SetupParts, exit_of, may_start, stays_on_signal,
};
use crate::updater::{UpdateFile, Version};

/// What the machine asked of its parts, in order.
#[derive(Debug, PartialEq, Eq)]
enum Call {
    Stored(Version),
    Started(Version),
    Changed(Version),
    Exit,
    Refused(Held),
}

#[derive(Default)]
struct Fake {
    calls: Vec<Call>,
    store_fails: bool,
    start_fails: bool,
}

impl SetupParts for Fake {
    fn store_tried(&mut self, v: &Version) -> io::Result<()> {
        self.calls.push(Call::Stored(*v));
        if self.store_fails {
            Err(io::Error::other("store"))
        } else {
            Ok(())
        }
    }

    fn start_setup(&mut self, file: &UpdateFile) -> io::Result<()> {
        self.calls.push(Call::Started(file.version));
        if self.start_fails {
            Err(io::Error::other("event"))
        } else {
            Ok(())
        }
    }

    fn changed(&mut self, file: &UpdateFile) {
        self.calls.push(Call::Changed(file.version));
    }

    fn exit(&mut self) {
        self.calls.push(Call::Exit);
    }

    fn refused(&mut self, held: Held) {
        self.calls.push(Call::Refused(held));
    }
}

fn version() -> Version {
    Version::parse("1.0.2").expect("a version")
}

fn file() -> UpdateFile {
    UpdateFile {
        version: version(),
        name: "Garim-1.0.2-windows-x64-setup.exe".to_owned(),
        size: 10,
        sha256: "0".repeat(64),
        target: crate::updater::Target::WindowsX64,
    }
}

/// Every row allows a press.
fn open() -> Rows {
    Rows {
        in_place: true,
        release: true,
        setup_running: false,
        file_ready: true,
        readers: ReaderCount::Known(0),
    }
}

fn press() -> Events {
    Events {
        install_pressed: true,
        signal: false,
        ended: None,
    }
}

fn signal() -> Events {
    Events {
        install_pressed: false,
        signal: true,
        ended: None,
    }
}

fn ended(how: Ended) -> Events {
    Events {
        install_pressed: false,
        signal: false,
        ended: Some(how),
    }
}

/// A machine that pressed Install and is waiting for Setup's signal.
fn waiting(fake: &mut Fake) -> Setup {
    let mut setup = Setup::default();
    setup.step(&open(), Some(&file()), press(), fake);
    assert_eq!(setup.phase(), &Phase::Waiting { file: file() });
    fake.calls.clear();
    setup
}

/// A machine that stayed open on Setup's signal (a known reader).
fn stayed(fake: &mut Fake) -> Setup {
    let mut setup = waiting(fake);
    let rows = Rows {
        readers: ReaderCount::Known(1),
        ..open()
    };
    setup.step(&rows, Some(&file()), signal(), fake);
    assert_eq!(setup.phase(), &Phase::Stayed { file: file() });
    setup
}

#[test]
fn a_press_is_held_only_by_place_release_waiting_file_and_a_known_reader() {
    assert_eq!(may_start(&open()), Ok(()));
    type Change = fn(&mut Rows);
    let rows: [(Change, Held); 5] = [
        (|r| r.in_place = false, Held::NotInPlace),
        (|r| r.release = false, Held::NotRelease),
        (|r| r.setup_running = true, Held::Waiting),
        (|r| r.file_ready = false, Held::NoFile),
        (|r| r.readers = ReaderCount::Known(1), Held::Reader),
    ];
    for (at, (change, held)) in rows.iter().enumerate() {
        let mut alone = open();
        change(&mut alone);
        assert_eq!(may_start(&alone), Err(*held), "{held:?} alone");
        // With every later row failing too, this row is still the answer.
        let mut with_later = open();
        for (later, _) in &rows[at..] {
            later(&mut with_later);
        }
        assert_eq!(may_start(&with_later), Err(*held), "{held:?} first");
    }
}

#[test]
fn an_unknown_count_does_not_hold_a_press() {
    let rows = Rows {
        readers: ReaderCount::Unknown,
        ..open()
    };
    assert_eq!(may_start(&rows), Ok(()));
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    setup.step(&rows, Some(&file()), press(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Waiting { file: file() });
}

#[test]
fn a_pressed_start_stores_the_version_and_a_failed_store_does_not_hold_it() {
    for store_fails in [false, true] {
        let mut fake = Fake {
            store_fails,
            ..Fake::default()
        };
        let mut setup = Setup::default();
        setup.step(&open(), Some(&file()), press(), &mut fake);
        assert_eq!(
            fake.calls,
            [Call::Stored(version()), Call::Started(version())],
            "store fails: {store_fails}"
        );
        assert_eq!(setup.phase(), &Phase::Waiting { file: file() });
        assert!(setup.busy());
        assert_eq!(setup.last(), None);
    }
}

#[test]
fn an_event_that_cannot_be_made_starts_no_setup() {
    let mut fake = Fake {
        start_fails: true,
        ..Fake::default()
    };
    let mut setup = Setup::default();
    setup.step(&open(), Some(&file()), press(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert_eq!(setup.last(), Some(Exit::NotInstalled));
    assert_eq!(
        fake.calls,
        [Call::Stored(version()), Call::Started(version())]
    );
}

#[test]
fn a_press_with_no_ready_file_or_a_held_row_is_refused() {
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    let no_file = Rows {
        file_ready: false,
        ..open()
    };
    setup.step(&no_file, None, press(), &mut fake);
    let reader = Rows {
        readers: ReaderCount::Known(2),
        ..open()
    };
    setup.step(&reader, Some(&file()), press(), &mut fake);
    assert_eq!(
        fake.calls,
        [Call::Refused(Held::NoFile), Call::Refused(Held::Reader)]
    );
    assert_eq!(setup.phase(), &Phase::Idle);
}

#[test]
fn a_start_failure_ends_waiting_as_not_installed() {
    let mut fake = Fake::default();
    let mut setup = waiting(&mut fake);
    setup.step(&open(), Some(&file()), ended(Ended::StartFailed), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert_eq!(setup.last(), Some(Exit::NotInstalled));
    assert!(fake.calls.is_empty());
}

#[test]
fn a_changed_file_ends_waiting_and_is_refused_for_the_run() {
    let mut fake = Fake::default();
    let mut setup = waiting(&mut fake);
    setup.step(&open(), Some(&file()), ended(Ended::Changed), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert_eq!(setup.last(), None);
    assert_eq!(fake.calls, [Call::Changed(version())]);
}

#[test]
fn the_signal_closes_on_zero_and_on_unknown_and_stays_on_a_known_reader() {
    assert!(!stays_on_signal(ReaderCount::Known(0)));
    assert!(!stays_on_signal(ReaderCount::Unknown));
    assert!(stays_on_signal(ReaderCount::Known(1)));
    for readers in [ReaderCount::Known(0), ReaderCount::Unknown] {
        let mut fake = Fake::default();
        let mut setup = waiting(&mut fake);
        let rows = Rows { readers, ..open() };
        setup.step(&rows, Some(&file()), signal(), &mut fake);
        assert_eq!(
            setup.phase(),
            &Phase::Closing { file: file() },
            "{readers:?}"
        );
        assert_eq!(fake.calls, [Call::Exit], "{readers:?}");
    }
    let mut fake = Fake::default();
    stayed(&mut fake);
    assert!(fake.calls.is_empty());
}

#[test]
fn a_host_that_stayed_does_not_close_later() {
    let mut fake = Fake::default();
    let mut setup = stayed(&mut fake);
    for readers in [ReaderCount::Known(0), ReaderCount::Unknown] {
        let rows = Rows { readers, ..open() };
        setup.step(&rows, Some(&file()), signal(), &mut fake);
        setup.step(&rows, Some(&file()), Events::default(), &mut fake);
    }
    assert_eq!(setup.phase(), &Phase::Stayed { file: file() });
    assert!(fake.calls.is_empty());
}

#[test]
fn signal_and_exit_in_one_pass_do_not_close_the_host() {
    let mut fake = Fake::default();
    let mut setup = waiting(&mut fake);
    let both = Events {
        install_pressed: false,
        signal: true,
        ended: Some(Ended::Exited(Some(7))),
    };
    setup.step(&open(), Some(&file()), both, &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert_eq!(setup.last(), Some(Exit::Refused));
    assert!(fake.calls.is_empty());
}

#[test]
fn a_signal_outside_waiting_is_ignored() {
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    setup.step(&open(), Some(&file()), signal(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert!(fake.calls.is_empty());
}

#[test]
fn an_end_after_the_signal_while_closing_changes_nothing() {
    let mut fake = Fake::default();
    let mut setup = waiting(&mut fake);
    setup.step(&open(), Some(&file()), signal(), &mut fake);
    fake.calls.clear();
    for how in [
        Ended::Exited(Some(0)),
        Ended::Exited(Some(7)),
        Ended::StartFailed,
        Ended::Changed,
    ] {
        setup.step(&open(), Some(&file()), ended(how), &mut fake);
    }
    setup.step(&open(), Some(&file()), press(), &mut fake);
    setup.step(&open(), Some(&file()), signal(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Closing { file: file() });
    assert_eq!(setup.last(), None);
    assert!(fake.calls.is_empty());
}

#[test]
fn exit_seven_says_refused_and_every_other_code_says_not_installed() {
    assert_eq!(exit_of(Some(7)), Exit::Refused);
    for code in [Some(0), Some(1), Some(2), Some(5), Some(255), None] {
        assert_eq!(exit_of(code), Exit::NotInstalled, "{code:?}");
        let mut fake = Fake::default();
        let mut setup = waiting(&mut fake);
        setup.step(
            &open(),
            Some(&file()),
            ended(Ended::Exited(code)),
            &mut fake,
        );
        assert_eq!(setup.phase(), &Phase::Idle);
        assert_eq!(setup.last(), Some(Exit::NotInstalled), "{code:?}");
    }
}

#[test]
fn a_press_while_waiting_or_stayed_is_refused() {
    let mut fake = Fake::default();
    let mut setup = waiting(&mut fake);
    setup.step(&open(), Some(&file()), press(), &mut fake);
    assert_eq!(fake.calls, [Call::Refused(Held::Waiting)]);
    assert_eq!(setup.phase(), &Phase::Waiting { file: file() });
    let mut fake = Fake::default();
    let mut setup = stayed(&mut fake);
    setup.step(&open(), Some(&file()), press(), &mut fake);
    assert_eq!(fake.calls, [Call::Refused(Held::Waiting)]);
    assert_eq!(setup.phase(), &Phase::Stayed { file: file() });
}

#[test]
fn an_end_while_stayed_says_refused_whatever_the_code() {
    for how in [
        Ended::Exited(Some(0)),
        Ended::Exited(Some(7)),
        Ended::Exited(None),
        Ended::StartFailed,
        Ended::Changed,
    ] {
        let mut fake = Fake::default();
        let mut setup = stayed(&mut fake);
        setup.step(&open(), Some(&file()), ended(how), &mut fake);
        assert_eq!(setup.phase(), &Phase::Idle, "{how:?}");
        assert_eq!(setup.last(), Some(Exit::Refused), "{how:?}");
        assert!(fake.calls.is_empty(), "{how:?}");
    }
}

#[test]
fn a_press_after_an_end_starts_again_and_forgets_the_last_end() {
    let mut fake = Fake::default();
    let mut setup = stayed(&mut fake);
    setup.step(
        &open(),
        Some(&file()),
        ended(Ended::Exited(None)),
        &mut fake,
    );
    assert_eq!(setup.last(), Some(Exit::Refused));
    setup.step(&open(), Some(&file()), press(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Waiting { file: file() });
    assert_eq!(setup.last(), None);
}
