// SPDX-License-Identifier: GPL-3.0-or-later
//! The pressed install on Windows as a pure machine: which press may start
//! Setup, what its signal and its end do, and what is remembered.

use std::io;
use std::time::Duration;

use garim_vcam::ReaderCount;

use crate::settings::Tried;
use crate::updater::setup::{
    Ended, Events, Exit, Held, NOTICE, Origin, Outcome, Phase, Rows, Setup, SetupParts, TriedThis,
    exit_of, may_start, may_start_unattended, stays_on_signal, tried_this,
};
use crate::updater::{UpdateFile, Version};

/// What the machine asked of its parts, in order.
#[derive(Debug, PartialEq, Eq)]
enum Call {
    Stored(Version),
    Read,
    Started(Version),
    Changed(Version),
    Exit,
    Refused(Held),
    RefusedUnattended(Version),
}

#[derive(Default)]
struct Fake {
    calls: Vec<Call>,
    store_fails: bool,
    start_fails: bool,
    /// The version the last store that succeeded wrote.
    stored: Option<Version>,
    /// What a read answers in place of the stored version, when set.
    read_answer: Option<Tried>,
}

impl SetupParts for Fake {
    fn store_tried(&mut self, v: &Version) -> io::Result<()> {
        self.calls.push(Call::Stored(*v));
        if self.store_fails {
            Err(io::Error::other("store"))
        } else {
            self.stored = Some(*v);
            Ok(())
        }
    }

    fn read_tried(&mut self) -> Tried {
        self.calls.push(Call::Read);
        self.read_answer
            .unwrap_or(self.stored.map_or(Tried::No, Tried::Version))
    }

    fn refuse_unattended(&mut self, v: &Version) {
        self.calls.push(Call::RefusedUnattended(*v));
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

/// Every row allows a press, and an unattended start too.
fn open() -> Rows {
    Rows {
        in_place: true,
        release: true,
        setup_running: false,
        file_ready: true,
        readers_now: ReaderCount::Known(0),
        readers_last: ReaderCount::Known(0),
        setting_on: true,
        tried: TriedThis::No,
        main_drawn: true,
        focused: Some(true),
        not_locked: true,
        no_dialog: true,
        picture_place_free: true,
        notice_room: true,
    }
}

/// `open()` with both counts set to `readers`.
fn reading(readers: ReaderCount) -> Rows {
    Rows {
        readers_now: readers,
        readers_last: readers,
        ..open()
    }
}

fn press() -> Events {
    Events {
        install_pressed: true,
        ..Events::default()
    }
}

fn signal() -> Events {
    Events {
        signal: true,
        ..Events::default()
    }
}

fn ended(how: Ended) -> Events {
    Events {
        ended: Some(how),
        ..Events::default()
    }
}

/// Waiting for `file()`'s signal after a start by `origin`.
fn waiting_by(origin: Origin) -> Phase {
    Phase::Waiting {
        file: file(),
        origin,
    }
}

/// Stayed open for `file()` after a start by `origin`.
fn stayed_by(origin: Origin) -> Phase {
    Phase::Stayed {
        file: file(),
        origin,
    }
}

/// How the last start of `version()` ended.
fn outcome(exit: Exit) -> Option<Outcome> {
    Some(Outcome {
        exit,
        version: version(),
    })
}

/// A machine that pressed Install and is waiting for Setup's signal.
fn waiting(fake: &mut Fake) -> Setup {
    let mut setup = Setup::default();
    setup.step(&open(), Some(&file()), press(), fake);
    assert_eq!(setup.phase(), &waiting_by(Origin::Pressed));
    fake.calls.clear();
    setup
}

/// A machine that stayed open on Setup's signal (a known reader).
fn stayed(fake: &mut Fake) -> Setup {
    let mut setup = waiting(fake);
    let rows = reading(ReaderCount::Known(1));
    setup.step(&rows, Some(&file()), signal(), fake);
    assert_eq!(setup.phase(), &stayed_by(Origin::Pressed));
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
        (|r| r.readers_now = ReaderCount::Known(1), Held::Reader),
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
    let rows = reading(ReaderCount::Unknown);
    assert_eq!(may_start(&rows), Ok(()));
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    setup.step(&rows, Some(&file()), press(), &mut fake);
    assert_eq!(setup.phase(), &waiting_by(Origin::Pressed));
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
        assert_eq!(setup.phase(), &waiting_by(Origin::Pressed));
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
    assert_eq!(setup.last(), outcome(Exit::NotInstalled));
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
    let reader = reading(ReaderCount::Known(2));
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
    assert_eq!(setup.last(), outcome(Exit::NotInstalled));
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
        let rows = reading(readers);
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
        let rows = reading(readers);
        setup.step(&rows, Some(&file()), signal(), &mut fake);
        setup.step(&rows, Some(&file()), Events::default(), &mut fake);
    }
    assert_eq!(setup.phase(), &stayed_by(Origin::Pressed));
    assert!(fake.calls.is_empty());
}

/// The press reads `readers_now` only and the signal `readers_last` only:
/// a reader known to one and not the other holds or keeps by that one.
#[test]
fn the_press_reads_the_aged_count_and_the_signal_the_last_one() {
    let last_only = Rows {
        readers_now: ReaderCount::Unknown,
        readers_last: ReaderCount::Known(1),
        ..open()
    };
    let now_only = Rows {
        readers_now: ReaderCount::Known(1),
        readers_last: ReaderCount::Known(0),
        ..open()
    };
    assert_eq!(may_start(&last_only), Ok(()));
    assert_eq!(may_start(&now_only), Err(Held::Reader));
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    setup.step(&last_only, Some(&file()), press(), &mut fake);
    assert_eq!(setup.phase(), &waiting_by(Origin::Pressed));
    fake.calls.clear();
    setup.step(&last_only, Some(&file()), signal(), &mut fake);
    assert_eq!(setup.phase(), &stayed_by(Origin::Pressed));
    assert!(fake.calls.is_empty());
    let mut setup = waiting(&mut fake);
    let closes = Rows {
        readers_now: ReaderCount::Known(1),
        readers_last: ReaderCount::Unknown,
        ..open()
    };
    setup.step(&closes, Some(&file()), signal(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Closing { file: file() });
    assert_eq!(fake.calls, [Call::Exit]);
}

#[test]
fn signal_and_exit_in_one_pass_do_not_close_the_host() {
    let mut fake = Fake::default();
    let mut setup = waiting(&mut fake);
    let both = Events {
        signal: true,
        ended: Some(Ended::Exited(Some(7))),
        ..Events::default()
    };
    setup.step(&open(), Some(&file()), both, &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert_eq!(setup.last(), outcome(Exit::Refused));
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
        assert_eq!(setup.last(), outcome(Exit::NotInstalled), "{code:?}");
    }
}

#[test]
fn a_press_while_waiting_or_stayed_is_refused() {
    let mut fake = Fake::default();
    let mut setup = waiting(&mut fake);
    setup.step(&open(), Some(&file()), press(), &mut fake);
    assert_eq!(fake.calls, [Call::Refused(Held::Waiting)]);
    assert_eq!(setup.phase(), &waiting_by(Origin::Pressed));
    let mut fake = Fake::default();
    let mut setup = stayed(&mut fake);
    setup.step(&open(), Some(&file()), press(), &mut fake);
    assert_eq!(fake.calls, [Call::Refused(Held::Waiting)]);
    assert_eq!(setup.phase(), &stayed_by(Origin::Pressed));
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
        assert_eq!(setup.last(), outcome(Exit::Refused), "{how:?}");
        assert!(fake.calls.is_empty(), "{how:?}");
    }
}

/// Only the very version stored holds; an older or a newer one is not
/// compared for order and does not.
#[test]
fn a_stored_older_or_newer_version_does_not_hold_and_the_same_one_does() {
    let parse = |text| Version::parse(text).expect("a version");
    let found = version();
    for (stored, held) in [
        (Tried::No, TriedThis::No),
        (Tried::Version(parse("1.0.1")), TriedThis::No),
        (Tried::Version(parse("1.0.3")), TriedThis::No),
        (Tried::Version(parse("0.9.9")), TriedThis::No),
        (Tried::Version(found), TriedThis::Yes),
    ] {
        assert_eq!(tried_this(&stored, &found, None), held, "{stored:?}");
    }
}

/// A value that cannot be read, and a version whose store failed in this
/// run, hold as unreadable; a refusal of another version does not.
#[test]
fn an_unreadable_value_and_a_refused_version_hold() {
    let found = version();
    let other = Version::parse("1.0.3").expect("a version");
    assert_eq!(
        tried_this(&Tried::Unreadable, &found, None),
        TriedThis::Unreadable
    );
    for stored in [Tried::No, Tried::Version(found), Tried::Unreadable] {
        assert_eq!(
            tried_this(&stored, &found, Some(&found)),
            TriedThis::Unreadable,
            "{stored:?}"
        );
    }
    assert_eq!(tried_this(&Tried::No, &found, Some(&other)), TriedThis::No);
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
    assert_eq!(setup.last(), outcome(Exit::Refused));
    setup.step(&open(), Some(&file()), press(), &mut fake);
    assert_eq!(setup.phase(), &waiting_by(Origin::Pressed));
    assert_eq!(setup.last(), None);
}

// The notice before Garim's own start (the update by itself on Windows).

/// A pass whose `ui` ran and did not draw the notice row.
fn drawn_pass() -> Events {
    Events {
        ui_drawn: true,
        ..Events::default()
    }
}

/// A pass whose `ui` drew the notice row, counting `ms` for it.
fn drawn_for(ms: u64) -> Events {
    Events {
        ui_drawn: true,
        drawn: Some(Duration::from_millis(ms)),
        ..Events::default()
    }
}

/// The first pass of a new showing, drawn.
fn begins() -> Events {
    Events {
        showing_began: true,
        ..drawn_pass()
    }
}

/// The notice for `file()` with nothing counted yet.
fn fresh_notice() -> Phase {
    Phase::Notice {
        file: file(),
        drawn: Duration::ZERO,
    }
}

/// A machine that has just raised its notice at a showing's first pass.
fn noticing(fake: &mut Fake) -> Setup {
    let mut setup = Setup::default();
    setup.step(&open(), Some(&file()), begins(), fake);
    assert_eq!(setup.phase(), &fresh_notice());
    assert!(fake.calls.is_empty());
    setup
}

/// Another version's file.
fn other_file() -> UpdateFile {
    UpdateFile {
        version: Version::parse("1.0.3").expect("a version"),
        ..file()
    }
}

#[test]
fn unattended_needs_every_row() {
    assert_eq!(may_start_unattended(&open()), Ok(()));
    type Change = fn(&mut Rows);
    let rows: [(Change, Held); 9] = [
        (|r| r.setting_on = false, Held::SettingOff),
        (|r| r.tried = TriedThis::Yes, Held::Tried),
        (
            |r| r.readers_now = ReaderCount::Unknown,
            Held::ReadersUnknown,
        ),
        (|r| r.main_drawn = false, Held::NotDrawn),
        (|r| r.focused = Some(false), Held::NoFocus),
        (|r| r.not_locked = false, Held::Locked),
        (|r| r.no_dialog = false, Held::Dialog),
        (|r| r.picture_place_free = false, Held::Panel),
        (|r| r.notice_room = false, Held::NoRoom),
    ];
    for (at, (change, held)) in rows.iter().enumerate() {
        let mut alone = open();
        change(&mut alone);
        assert_eq!(may_start_unattended(&alone), Err(*held), "{held:?} alone");
        let mut with_later = open();
        for (later, _) in &rows[at..] {
            later(&mut with_later);
        }
        assert_eq!(
            may_start_unattended(&with_later),
            Err(*held),
            "{held:?} first"
        );
    }
    // A press's rows come first; an unreadable tried state and an unknown
    // focus hold as well.
    let mut both = open();
    rows[0].0(&mut both);
    both.in_place = false;
    assert_eq!(may_start_unattended(&both), Err(Held::NotInPlace));
    let unreadable = Rows {
        tried: TriedThis::Unreadable,
        ..open()
    };
    assert_eq!(may_start_unattended(&unreadable), Err(Held::Tried));
    let unknown = Rows {
        focused: None,
        ..open()
    };
    assert_eq!(may_start_unattended(&unknown), Err(Held::NoFocus));
}

#[test]
fn an_unknown_or_a_known_reader_holds_an_unattended_start() {
    for (readers, held) in [
        (ReaderCount::Unknown, Held::ReadersUnknown),
        (ReaderCount::Known(1), Held::Reader),
    ] {
        let rows = reading(readers);
        assert_eq!(may_start_unattended(&rows), Err(held), "{readers:?}");
        let mut fake = Fake::default();
        let mut setup = Setup::default();
        setup.step(&rows, Some(&file()), begins(), &mut fake);
        assert_eq!(setup.phase(), &Phase::Idle, "{readers:?}");
        assert!(fake.calls.is_empty(), "{readers:?}");
    }
}

/// The showing's first drawn, focused pass uses its one chance even when a
/// row holds then: a later pass in the same showing raises no notice.
#[test]
fn the_chance_is_used_at_the_showings_first_drawn_focused_pass_whatever_holds() {
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    let off = Rows {
        setting_on: false,
        ..open()
    };
    setup.step(&off, Some(&file()), begins(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    // After every pass: a notice raised here would end at the next pass
    // that does not draw it.
    for pass in 0..3 {
        setup.step(&open(), Some(&file()), drawn_pass(), &mut fake);
        assert_eq!(setup.phase(), &Phase::Idle, "pass {pass}");
    }
    assert!(fake.calls.is_empty());
}

/// A showing's passes before the window has the focus, or before a `ui`
/// ran, do not use the chance.
#[test]
fn the_chance_waits_for_the_first_focused_pass() {
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    let unfocused = Rows {
        focused: Some(false),
        ..open()
    };
    setup.step(&unfocused, Some(&file()), begins(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    let logic_only = Events::default();
    setup.step(&open(), Some(&file()), logic_only, &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    setup.step(&open(), Some(&file()), drawn_pass(), &mut fake);
    assert_eq!(setup.phase(), &fresh_notice());
}

#[test]
fn a_reader_present_at_the_showing_then_gone_raises_no_notice_in_that_showing() {
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    setup.step(
        &reading(ReaderCount::Known(1)),
        Some(&file()),
        begins(),
        &mut fake,
    );
    // After every pass: a notice raised here would end at the next pass
    // that does not draw it.
    for pass in 0..3 {
        setup.step(&open(), Some(&file()), drawn_pass(), &mut fake);
        assert_eq!(setup.phase(), &Phase::Idle, "pass {pass}");
    }
    assert!(fake.calls.is_empty());
}

#[test]
fn a_file_ready_after_the_showing_raises_no_notice() {
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    let no_file = Rows {
        file_ready: false,
        ..open()
    };
    setup.step(&no_file, None, begins(), &mut fake);
    // After every pass: a notice raised here would end at the next pass
    // that does not draw it.
    for pass in 0..3 {
        setup.step(&open(), Some(&file()), drawn_pass(), &mut fake);
        assert_eq!(setup.phase(), &Phase::Idle, "pass {pass}");
    }
    assert!(fake.calls.is_empty());
}

#[test]
fn a_showing_that_begins_off_the_main_screen_raises_no_notice_on_return() {
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    let elsewhere = Rows {
        main_drawn: false,
        ..open()
    };
    setup.step(&elsewhere, Some(&file()), begins(), &mut fake);
    // After every pass: a notice raised here would end at the next pass
    // that does not draw it.
    for pass in 0..3 {
        setup.step(&open(), Some(&file()), drawn_pass(), &mut fake);
        assert_eq!(setup.phase(), &Phase::Idle, "pass {pass}");
    }
    assert!(fake.calls.is_empty());
}

/// A hide ends the showing (and a notice up, storing nothing); the next
/// showing has a chance of its own.
#[test]
fn a_hide_and_a_new_showing_give_a_new_chance() {
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    let elsewhere = Rows {
        main_drawn: false,
        ..open()
    };
    setup.step(&elsewhere, Some(&file()), begins(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    let hidden = Events {
        showing_ended: true,
        ..Events::default()
    };
    setup.step(&open(), Some(&file()), hidden, &mut fake);
    setup.step(&open(), Some(&file()), begins(), &mut fake);
    assert_eq!(setup.phase(), &fresh_notice());
    setup.step(&open(), Some(&file()), hidden, &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert!(fake.calls.is_empty());
}

/// The pass that raises the notice counts nothing for it, whatever it
/// says was drawn.
#[test]
fn the_step_that_begins_the_notice_does_not_end_it() {
    let mut fake = Fake::default();
    let mut setup = Setup::default();
    let long = Events {
        showing_began: true,
        ..drawn_for(60_000)
    };
    setup.step(&open(), Some(&file()), long, &mut fake);
    assert_eq!(setup.phase(), &fresh_notice());
    assert!(fake.calls.is_empty());
}

#[test]
fn a_notice_never_drawn_ends_at_the_next_step() {
    let mut fake = Fake::default();
    let mut setup = noticing(&mut fake);
    setup.step(&open(), Some(&file()), drawn_pass(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert!(!setup.busy());
    assert!(fake.calls.is_empty());
}

#[test]
fn a_logic_only_pass_ends_a_notice() {
    let mut fake = Fake::default();
    let mut setup = noticing(&mut fake);
    setup.step(&open(), Some(&file()), drawn_for(500), &mut fake);
    let counted = Phase::Notice {
        file: file(),
        drawn: Duration::from_millis(500),
    };
    assert_eq!(setup.phase(), &counted);
    setup.step(&open(), Some(&file()), Events::default(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert!(fake.calls.is_empty());
}

#[test]
fn the_notice_time_is_the_sum_of_the_gaps_given() {
    let mut fake = Fake::default();
    let mut setup = noticing(&mut fake);
    for ms in [3000, 4000, 999] {
        setup.step(&open(), Some(&file()), drawn_for(ms), &mut fake);
    }
    let counted = Phase::Notice {
        file: file(),
        drawn: Duration::from_millis(7999),
    };
    assert_eq!(setup.phase(), &counted);
    assert!(fake.calls.is_empty());
    assert_eq!(NOTICE, Duration::from_secs(8));
    setup.step(&open(), Some(&file()), drawn_for(1), &mut fake);
    assert_eq!(setup.phase(), &waiting_by(Origin::Unattended));
    assert_eq!(
        fake.calls,
        [
            Call::Stored(version()),
            Call::Read,
            Call::Started(version())
        ]
    );
}

#[test]
fn a_reader_a_lock_a_dialog_or_lost_focus_during_the_notice_ends_it_and_stores_nothing() {
    type Change = fn(&mut Rows);
    let changes: [(&str, Change); 4] = [
        ("reader", |r| r.readers_now = ReaderCount::Known(1)),
        ("lock", |r| r.not_locked = false),
        ("dialog", |r| r.no_dialog = false),
        ("focus", |r| r.focused = Some(false)),
    ];
    for (what, change) in changes {
        let mut fake = Fake::default();
        let mut setup = noticing(&mut fake);
        let mut rows = open();
        change(&mut rows);
        setup.step(&rows, Some(&file()), drawn_for(500), &mut fake);
        assert_eq!(setup.phase(), &Phase::Idle, "{what}");
        assert!(fake.calls.is_empty(), "{what}");
    }
}

#[test]
fn a_new_ready_file_during_the_notice_ends_it() {
    let mut fake = Fake::default();
    let mut setup = noticing(&mut fake);
    setup.step(&open(), Some(&other_file()), drawn_for(500), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    let mut setup = noticing(&mut fake);
    setup.step(&open(), None, drawn_for(500), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert!(fake.calls.is_empty());
}

/// "Skip this version": the version is stored and read back, nothing is
/// started, and the notice ends.
#[test]
fn skip_stores_the_version_and_starts_nothing() {
    let mut fake = Fake::default();
    let mut setup = noticing(&mut fake);
    let skip = Events {
        skip_pressed: true,
        ..drawn_for(500)
    };
    setup.step(&open(), Some(&file()), skip, &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert_eq!(fake.calls, [Call::Stored(version()), Call::Read]);
    for _ in 0..20 {
        setup.step(&open(), Some(&file()), drawn_for(500), &mut fake);
    }
    assert_eq!(fake.calls.len(), 2);
}

/// A skip whose store fails, or reads back another value, refuses the
/// version for the run (the window keeps it in memory).
#[test]
fn a_skip_whose_store_fails_refuses_the_version_for_the_run() {
    let skip = Events {
        skip_pressed: true,
        ..drawn_for(500)
    };
    let mut fake = Fake {
        store_fails: true,
        ..Fake::default()
    };
    let mut setup = noticing(&mut fake);
    setup.step(&open(), Some(&file()), skip, &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert_eq!(
        fake.calls,
        [Call::Stored(version()), Call::RefusedUnattended(version())]
    );
    let mut fake = Fake {
        read_answer: Some(Tried::Unreadable),
        ..Fake::default()
    };
    let mut setup = noticing(&mut fake);
    setup.step(&open(), Some(&file()), skip, &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert_eq!(
        fake.calls,
        [
            Call::Stored(version()),
            Call::Read,
            Call::RefusedUnattended(version())
        ]
    );
}

/// Install pressed during the notice is a press for the notice's file:
/// one Setup, as a press in idle starts it.
#[test]
fn a_press_during_the_notice_starts_one_setup() {
    let mut fake = Fake::default();
    let mut setup = noticing(&mut fake);
    let pressed = Events {
        install_pressed: true,
        ..drawn_for(500)
    };
    setup.step(&open(), Some(&file()), pressed, &mut fake);
    assert_eq!(setup.phase(), &waiting_by(Origin::Pressed));
    for _ in 0..20 {
        setup.step(&open(), Some(&file()), drawn_for(1000), &mut fake);
    }
    assert_eq!(
        fake.calls,
        [Call::Stored(version()), Call::Started(version())]
    );
}

/// At the notice's end the version is stored and read back before Setup
/// starts; a failed store, or a read that is not that version, starts
/// nothing and refuses the version for the run.
#[test]
fn the_store_is_read_back_before_the_start_and_a_failed_store_starts_nothing_and_refuses() {
    let failing = [
        Fake {
            store_fails: true,
            ..Fake::default()
        },
        Fake {
            read_answer: Some(Tried::No),
            ..Fake::default()
        },
        Fake {
            read_answer: Some(Tried::Version(other_file().version)),
            ..Fake::default()
        },
    ];
    for mut fake in failing {
        let mut setup = noticing(&mut fake);
        setup.step(&open(), Some(&file()), drawn_for(8000), &mut fake);
        assert_eq!(setup.phase(), &Phase::Idle);
        assert_eq!(fake.calls.last(), Some(&Call::RefusedUnattended(version())));
        assert!(!fake.calls.contains(&Call::Started(version())));
    }
}

/// After the notice Setup runs as after a press: waiting for its signal,
/// which closes Garim when no reader is known.
#[test]
fn after_the_notice_setup_is_started_as_a_press_starts_it() {
    let mut fake = Fake::default();
    let mut setup = noticing(&mut fake);
    setup.step(&open(), Some(&file()), drawn_for(8000), &mut fake);
    assert_eq!(setup.phase(), &waiting_by(Origin::Unattended));
    assert!(setup.busy());
    assert_eq!(setup.last(), None);
    fake.calls.clear();
    setup.step(&open(), Some(&file()), signal(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Closing { file: file() });
    assert_eq!(fake.calls, [Call::Exit]);
}

#[test]
fn a_start_that_fails_after_the_notice_keeps_the_version_stored() {
    let mut fake = Fake {
        start_fails: true,
        ..Fake::default()
    };
    let mut setup = noticing(&mut fake);
    setup.step(&open(), Some(&file()), drawn_for(8000), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert_eq!(setup.last(), outcome(Exit::NotInstalled));
    assert_eq!(
        fake.calls,
        [
            Call::Stored(version()),
            Call::Read,
            Call::Started(version())
        ]
    );
    assert_eq!(fake.stored, Some(version()));
}

/// While Setup waits, stayed or closes, a showing, drawn passes and a skip
/// raise and do nothing.
#[test]
fn nothing_of_a_notice_happens_while_waiting_stayed_or_closing() {
    let all = Events {
        showing_began: true,
        skip_pressed: true,
        ..drawn_for(9000)
    };
    let mut fake = Fake::default();
    let mut closing = waiting(&mut fake);
    closing.step(&open(), Some(&file()), signal(), &mut fake);
    fake.calls.clear();
    let mut machines = [waiting(&mut fake), stayed(&mut fake), closing];
    fake.calls.clear();
    for setup in &mut machines {
        let before = setup.phase().clone();
        for _ in 0..3 {
            setup.step(&open(), Some(&file()), all, &mut fake);
        }
        assert_eq!(setup.phase(), &before);
    }
    assert!(fake.calls.is_empty());
}

// What an announced install that did not happen leaves untold.

/// A machine whose notice ran its time and started Setup by itself.
fn unattended(fake: &mut Fake) -> Setup {
    let mut setup = noticing(fake);
    setup.step(&open(), Some(&file()), drawn_for(8000), fake);
    assert_eq!(setup.phase(), &waiting_by(Origin::Unattended));
    fake.calls.clear();
    setup
}

/// A machine whose own start after the notice could not start Setup.
fn unattended_unstarted(fake: &mut Fake) -> Setup {
    fake.start_fails = true;
    let mut setup = noticing(fake);
    setup.step(&open(), Some(&file()), drawn_for(8000), fake);
    assert_eq!(setup.untold(), Some(version()));
    fake.start_fails = false;
    fake.calls.clear();
    setup
}

#[test]
fn an_unattended_setup_that_exits_leaves_the_version_untold() {
    for code in [Some(1), Some(2), Some(0), None, Some(7)] {
        let mut fake = Fake::default();
        let mut setup = unattended(&mut fake);
        assert_eq!(setup.untold(), None, "{code:?}");
        setup.step(
            &open(),
            Some(&file()),
            ended(Ended::Exited(code)),
            &mut fake,
        );
        assert_eq!(setup.untold(), Some(version()), "{code:?}");
        assert_eq!(setup.last(), outcome(exit_of(code)), "{code:?}");
    }
}

#[test]
fn a_pressed_setup_that_exits_leaves_nothing_untold() {
    for how in [
        Ended::Exited(Some(1)),
        Ended::Exited(Some(7)),
        Ended::StartFailed,
        Ended::Changed,
    ] {
        let mut fake = Fake::default();
        let mut setup = waiting(&mut fake);
        setup.step(&open(), Some(&file()), ended(how), &mut fake);
        assert_eq!(setup.untold(), None, "{how:?}");
    }
    let mut fake = Fake::default();
    let mut setup = stayed(&mut fake);
    setup.step(
        &open(),
        Some(&file()),
        ended(Ended::Exited(None)),
        &mut fake,
    );
    assert_eq!(setup.untold(), None);
    let mut fake = Fake {
        start_fails: true,
        ..Fake::default()
    };
    let mut setup = Setup::default();
    setup.step(&open(), Some(&file()), press(), &mut fake);
    assert_eq!(setup.last(), outcome(Exit::NotInstalled));
    assert_eq!(setup.untold(), None);
}

#[test]
fn an_unattended_start_that_cannot_start_is_untold() {
    let mut fake = Fake::default();
    let setup = unattended_unstarted(&mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert_eq!(setup.last(), outcome(Exit::NotInstalled));
    let mut fake = Fake::default();
    let mut setup = unattended(&mut fake);
    setup.step(&open(), Some(&file()), ended(Ended::StartFailed), &mut fake);
    assert_eq!(setup.untold(), Some(version()));
    assert_eq!(setup.last(), outcome(Exit::NotInstalled));
}

/// A version that could not be stored, or read back as stored, starts
/// nothing: the announced install did not happen, and 버전 says so.
#[test]
fn an_unattended_start_whose_store_fails_is_untold_and_reads_not_installed() {
    let failing = [
        Fake {
            store_fails: true,
            ..Fake::default()
        },
        Fake {
            read_answer: Some(Tried::Unreadable),
            ..Fake::default()
        },
    ];
    for mut fake in failing {
        let mut setup = noticing(&mut fake);
        setup.step(&open(), Some(&file()), drawn_for(8000), &mut fake);
        assert_eq!(setup.phase(), &Phase::Idle);
        assert!(!fake.calls.contains(&Call::Started(version())));
        assert_eq!(fake.calls.last(), Some(&Call::RefusedUnattended(version())));
        assert_eq!(setup.untold(), Some(version()));
        assert_eq!(setup.last(), outcome(Exit::NotInstalled));
    }
}

/// The store-failure outcome belongs to Garim's own start only: a skip
/// announced nothing that did not happen.
#[test]
fn a_skip_whose_store_fails_leaves_no_outcome_and_nothing_untold() {
    let skip = Events {
        skip_pressed: true,
        ..drawn_for(500)
    };
    let mut fake = Fake {
        store_fails: true,
        ..Fake::default()
    };
    let mut setup = noticing(&mut fake);
    setup.step(&open(), Some(&file()), skip, &mut fake);
    assert_eq!(fake.calls.last(), Some(&Call::RefusedUnattended(version())));
    assert_eq!(setup.last(), None);
    assert_eq!(setup.untold(), None);
}

#[test]
fn an_unattended_setup_that_stayed_for_a_reader_is_untold_when_it_ends() {
    let mut fake = Fake::default();
    let mut setup = unattended(&mut fake);
    let rows = reading(ReaderCount::Known(1));
    setup.step(&rows, Some(&file()), signal(), &mut fake);
    assert_eq!(setup.phase(), &stayed_by(Origin::Unattended));
    assert_eq!(setup.untold(), None);
    setup.step(
        &rows,
        Some(&file()),
        ended(Ended::Exited(Some(0))),
        &mut fake,
    );
    assert_eq!(setup.untold(), Some(version()));
    assert_eq!(setup.last(), outcome(Exit::Refused));
}

#[test]
fn a_changed_file_after_an_unattended_start_is_untold_with_no_outcome() {
    let mut fake = Fake::default();
    let mut setup = unattended(&mut fake);
    setup.step(&open(), Some(&file()), ended(Ended::Changed), &mut fake);
    assert_eq!(fake.calls, [Call::Changed(version())]);
    assert_eq!(setup.untold(), Some(version()));
    assert_eq!(setup.last(), None);
}

#[test]
fn a_press_that_starts_clears_what_was_untold() {
    let mut fake = Fake::default();
    let mut setup = unattended_unstarted(&mut fake);
    setup.step(&open(), Some(&file()), press(), &mut fake);
    assert_eq!(setup.phase(), &waiting_by(Origin::Pressed));
    assert_eq!(setup.untold(), None);
}

/// A press refused by a reader, or with no ready file, started nothing:
/// what was untold stays.
#[test]
fn a_refused_press_keeps_what_was_untold() {
    let mut fake = Fake::default();
    let mut setup = unattended_unstarted(&mut fake);
    let reader = reading(ReaderCount::Known(1));
    setup.step(&reader, Some(&file()), press(), &mut fake);
    let no_file = Rows {
        file_ready: false,
        ..open()
    };
    setup.step(&no_file, None, press(), &mut fake);
    assert_eq!(
        fake.calls,
        [Call::Refused(Held::Reader), Call::Refused(Held::NoFile)]
    );
    assert_eq!(setup.untold(), Some(version()));
}

/// A notice raised for another version replaces the old news; a showing
/// that raises none keeps it.
#[test]
fn a_raised_notice_clears_what_was_untold() {
    let hidden = Events {
        showing_ended: true,
        ..Events::default()
    };
    let mut fake = Fake::default();
    let mut setup = unattended_unstarted(&mut fake);
    let off = Rows {
        setting_on: false,
        ..open()
    };
    setup.step(&off, Some(&other_file()), hidden, &mut fake);
    setup.step(&off, Some(&other_file()), begins(), &mut fake);
    assert_eq!(setup.phase(), &Phase::Idle);
    assert_eq!(setup.untold(), Some(version()));
    setup.step(&open(), Some(&other_file()), hidden, &mut fake);
    setup.step(&open(), Some(&other_file()), begins(), &mut fake);
    assert!(matches!(setup.phase(), Phase::Notice { .. }));
    assert_eq!(setup.untold(), None);
}

/// Being told clears the version (and leaves 버전's outcome); a later
/// announced install that does not happen is untold again.
#[test]
fn told_clears_it_and_a_later_unattended_failure_raises_it_again() {
    let mut fake = Fake::default();
    let mut setup = unattended_unstarted(&mut fake);
    setup.told();
    assert_eq!(setup.untold(), None);
    assert_eq!(setup.last(), outcome(Exit::NotInstalled));
    let hidden = Events {
        showing_ended: true,
        ..Events::default()
    };
    setup.step(&open(), Some(&file()), hidden, &mut fake);
    setup.step(&open(), Some(&file()), begins(), &mut fake);
    setup.step(&open(), Some(&file()), drawn_for(8000), &mut fake);
    assert_eq!(setup.phase(), &waiting_by(Origin::Unattended));
    setup.step(
        &open(),
        Some(&file()),
        ended(Ended::Exited(Some(1))),
        &mut fake,
    );
    assert_eq!(setup.untold(), Some(version()));
}
