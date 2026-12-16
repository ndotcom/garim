// SPDX-License-Identifier: GPL-3.0-or-later
//! The conditions for an install (ADR-0029, section 7): one value of what a
//! pass knows, and the first condition that does not hold, in the order
//! `Blocked` lists them.

use std::time::Duration;

use garim_vcam::ReaderCount;

use crate::keeper::Phase;
use crate::updater::conditions::{Asked, Blocked, Host, Place, Snapshot, lasting, shown, standing};
use crate::updater::manifest::{Payload, PayloadError};
use crate::updater::{Found, InstallNotHere, InstallShown, SelfOff, SelfVerdict, Team, Version};
use crate::view_model::loop_alive;

const FRESH_FOR: Duration = Duration::from_secs(6);
const FRESH: Duration = Duration::from_millis(100);

/// A pass on which everything holds.
fn holding() -> Snapshot {
    Snapshot {
        offered: true,
        setting_on: true,
        passed: true,
        place: Place {
            in_applications: true,
            same_volume: Some(true),
            writable: true,
        },
        extension_on: true,
        setup_at_rest: true,
        readers: (ReaderCount::Known(0), Some(FRESH)),
        readers_fresh_for: FRESH_FOR,
        no_loop: true,
        window_shown: false,
        zip_ready: true,
    }
}

/// What the unattended and the pressed install are told of `snapshot`.
fn both(snapshot: &Snapshot) -> (Result<(), Blocked>, Result<(), Blocked>) {
    (
        standing(Asked::Unattended, snapshot),
        standing(Asked::Pressed, snapshot),
    )
}

#[test]
fn everything_holding_lets_both_go_on() {
    assert_eq!(both(&holding()), (Ok(()), Ok(())));
}

/// `change` breaks one condition; both are refused with `blocked`.
fn blocks_both(change: impl FnOnce(&mut Snapshot), blocked: Blocked) {
    let mut snapshot = holding();
    change(&mut snapshot);
    assert_eq!(both(&snapshot), (Err(blocked), Err(blocked)));
}

/// `change` breaks one condition; only the unattended is refused.
fn blocks_only_the_unattended(change: impl FnOnce(&mut Snapshot), blocked: Blocked) {
    let mut snapshot = holding();
    change(&mut snapshot);
    assert_eq!(both(&snapshot), (Err(blocked), Ok(())));
}

#[test]
fn a_system_not_offered_blocks_both() {
    blocks_both(|s| s.offered = false, Blocked::NotOffered);
}

#[test]
fn a_check_at_start_that_did_not_pass_blocks_both() {
    blocks_both(|s| s.passed = false, Blocked::NotPassed);
}

#[test]
fn a_bundle_outside_applications_blocks_both() {
    blocks_both(
        |s| s.place.in_applications = false,
        Blocked::NotInApplications,
    );
}

#[test]
fn another_volume_blocks_both() {
    blocks_both(|s| s.place.same_volume = Some(false), Blocked::OtherVolume);
}

#[test]
fn a_place_the_user_may_not_write_blocks_both() {
    blocks_both(|s| s.place.writable = false, Blocked::NotWritable);
}

#[test]
fn a_setting_that_is_off_blocks_only_the_unattended() {
    blocks_only_the_unattended(|s| s.setting_on = false, Blocked::SettingOff);
}

#[test]
fn no_extension_blocks_both() {
    blocks_both(|s| s.extension_on = false, Blocked::NoExtension);
}

/// ADR-0029's amendment of 2026-12-15, item 1: a press needs a
/// switched-on extension too.
#[test]
fn a_press_without_a_switched_on_extension_is_blocked() {
    let mut snapshot = holding();
    snapshot.extension_on = false;
    assert_eq!(
        standing(Asked::Pressed, &snapshot),
        Err(Blocked::NoExtension)
    );
}

#[test]
fn a_setup_that_is_not_at_rest_blocks_both() {
    blocks_both(|s| s.setup_at_rest = false, Blocked::Setup);
}

#[test]
fn a_loop_blocks_both() {
    blocks_both(|s| s.no_loop = false, Blocked::Loop);
}

#[test]
fn a_reader_blocks_both() {
    blocks_both(
        |s| s.readers = (ReaderCount::Known(1), Some(FRESH)),
        Blocked::Readers,
    );
}

#[test]
fn a_shown_window_blocks_only_the_unattended() {
    blocks_only_the_unattended(|s| s.window_shown = true, Blocked::WindowShown);
}

#[test]
fn no_verified_zip_blocks_both() {
    blocks_both(|s| s.zip_ready = false, Blocked::NoZip);
}

/// Without a switched-on extension the macOS watch answers an unknown
/// count; the extension, asked before the count, is the reason reported to
/// both.
#[test]
fn a_press_without_an_extension_is_refused_by_the_extension_before_its_unknown_count() {
    let mut snapshot = holding();
    snapshot.extension_on = false;
    snapshot.readers = (ReaderCount::Unknown, Some(Duration::ZERO));
    assert_eq!(
        both(&snapshot),
        (Err(Blocked::NoExtension), Err(Blocked::NoExtension))
    );
}

#[test]
fn an_unknown_count_is_not_a_known_zero() {
    blocks_both(
        |s| s.readers = (ReaderCount::Unknown, Some(FRESH)),
        Blocked::Readers,
    );
}

#[test]
fn a_count_above_zero_blocks() {
    for count in [1, 2, u32::MAX] {
        blocks_both(
            |s| s.readers = (ReaderCount::Known(count), Some(FRESH)),
            Blocked::Readers,
        );
    }
}

#[test]
fn a_count_without_a_time_blocks() {
    blocks_both(
        |s| s.readers = (ReaderCount::Known(0), None),
        Blocked::Readers,
    );
}

#[test]
fn a_count_older_than_the_bound_blocks_and_one_at_the_bound_passes() {
    let stale = FRESH_FOR + Duration::from_nanos(1);
    blocks_both(
        |s| s.readers = (ReaderCount::Known(0), Some(stale)),
        Blocked::Readers,
    );
    let mut at_bound = holding();
    at_bound.readers = (ReaderCount::Known(0), Some(FRESH_FOR));
    assert_eq!(both(&at_bound), (Ok(()), Ok(())));
}

#[test]
fn an_unread_volume_and_another_volume_both_block_as_other_volume() {
    for volume in [None, Some(false)] {
        blocks_both(|s| s.place.same_volume = volume, Blocked::OtherVolume);
    }
}

#[test]
fn the_first_failing_condition_is_the_one_reported() {
    let mut snapshot = holding();
    snapshot.zip_ready = false;
    snapshot.window_shown = true;
    snapshot.readers = (ReaderCount::Unknown, None);
    snapshot.no_loop = false;
    assert_eq!(both(&snapshot), (Err(Blocked::Loop), Err(Blocked::Loop)));
    snapshot.setup_at_rest = false;
    assert_eq!(both(&snapshot), (Err(Blocked::Setup), Err(Blocked::Setup)));
    snapshot.extension_on = false;
    assert_eq!(
        both(&snapshot),
        (Err(Blocked::NoExtension), Err(Blocked::NoExtension))
    );
    snapshot.setting_on = false;
    assert_eq!(
        both(&snapshot),
        (Err(Blocked::SettingOff), Err(Blocked::NoExtension))
    );
    snapshot.place.writable = false;
    snapshot.place.same_volume = None;
    assert_eq!(
        both(&snapshot),
        (Err(Blocked::OtherVolume), Err(Blocked::OtherVolume))
    );
    snapshot.offered = false;
    snapshot.passed = false;
    assert_eq!(
        both(&snapshot),
        (Err(Blocked::NotOffered), Err(Blocked::NotOffered))
    );
}

/// The table of ADR-0029's conditions, written out apart from the code
/// under test: each row's holding, its reason, and whether a press needs it.
fn table(s: &Snapshot) -> [(bool, Blocked, bool); 12] {
    let count_ok = match s.readers {
        (ReaderCount::Known(0), Some(age)) => age <= s.readers_fresh_for,
        _ => false,
    };
    [
        (s.offered, Blocked::NotOffered, true),
        (s.passed, Blocked::NotPassed, true),
        (s.place.in_applications, Blocked::NotInApplications, true),
        (
            s.place.same_volume == Some(true),
            Blocked::OtherVolume,
            true,
        ),
        (s.place.writable, Blocked::NotWritable, true),
        (s.setting_on, Blocked::SettingOff, false),
        (s.extension_on, Blocked::NoExtension, true),
        (s.setup_at_rest, Blocked::Setup, true),
        (s.no_loop, Blocked::Loop, true),
        (count_ok, Blocked::Readers, true),
        (!s.window_shown, Blocked::WindowShown, false),
        (s.zip_ready, Blocked::NoZip, true),
    ]
}

fn expected(asked: Asked, s: &Snapshot) -> Result<(), Blocked> {
    let pressed = asked == Asked::Pressed;
    table(s)
        .into_iter()
        .find(|&(holds, _, press_needs)| !holds && (press_needs || !pressed))
        .map_or(Ok(()), |(_, blocked, _)| Err(blocked))
}

#[test]
fn every_combination_gives_the_first_failing_row_of_the_table() {
    let stale = FRESH_FOR + Duration::from_millis(1);
    let counts = [
        (ReaderCount::Known(0), Some(FRESH)),
        (ReaderCount::Known(0), Some(FRESH_FOR)),
        (ReaderCount::Known(0), Some(stale)),
        (ReaderCount::Known(0), None),
        (ReaderCount::Known(1), Some(FRESH)),
        (ReaderCount::Unknown, Some(FRESH)),
    ];
    let mut passed = 0;
    for bits in 0u32..(1 << 10) {
        let bit = |n: u32| bits & (1 << n) != 0;
        for same_volume in [Some(true), Some(false), None] {
            for readers in counts {
                let snapshot = Snapshot {
                    offered: bit(0),
                    passed: bit(1),
                    place: Place {
                        in_applications: bit(2),
                        same_volume,
                        writable: bit(3),
                    },
                    setting_on: bit(4),
                    extension_on: bit(5),
                    setup_at_rest: bit(9),
                    no_loop: bit(6),
                    readers,
                    readers_fresh_for: FRESH_FOR,
                    window_shown: bit(7),
                    zip_ready: bit(8),
                };
                for asked in [Asked::Unattended, Asked::Pressed] {
                    let got = standing(asked, &snapshot);
                    assert_eq!(got, expected(asked, &snapshot), "{asked:?} {snapshot:?}");
                    passed += usize::from(got.is_ok());
                }
            }
        }
    }
    // Unattended: one combination of the ten bits, two counts, one
    // volume; pressed: two free bits (setting, window) too.
    assert_eq!(passed, 2 + 2 * 4);
}

/// The caller's `no_loop` is `!loop_alive(phase)`: only the idle phase has
/// no capture loop.
#[test]
fn only_the_idle_phase_is_no_loop() {
    for (phase, no_loop) in [
        (Phase::Idle, true),
        (Phase::Starting, false),
        (Phase::Running, false),
        (Phase::Stopping, false),
    ] {
        assert_eq!(!loop_alive(phase), no_loop, "{phase:?}");
    }
}

/// Every place: in Applications or not, each volume answer, writable or not.
fn every_place() -> Vec<Place> {
    let mut places = Vec::new();
    for in_applications in [true, false] {
        for same_volume in [Some(true), Some(false), None] {
            for writable in [true, false] {
                places.push(Place {
                    in_applications,
                    same_volume,
                    writable,
                });
            }
        }
    }
    places
}

#[test]
fn lasting_is_the_first_five_rows_of_standing() {
    for offered in [true, false] {
        for passed in [true, false] {
            for place in every_place() {
                let mut snapshot = holding();
                snapshot.offered = offered;
                snapshot.passed = passed;
                snapshot.place = place;
                let lasts = lasting(offered, passed, Some(&place));
                assert_eq!(both(&snapshot), (lasts, lasts), "{snapshot:?}");
            }
        }
    }
}

/// `Ok` without a place says only that the first two rows held.
#[test]
fn lasting_without_a_place_asks_only_the_first_two_rows() {
    assert_eq!(lasting(true, true, None), Ok(()));
    assert_eq!(lasting(true, false, None), Err(Blocked::NotPassed));
    for passed in [true, false] {
        assert_eq!(lasting(false, passed, None), Err(Blocked::NotOffered));
    }
}

fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}

/// A verified find of `text` with `file` as the macOS table.
fn find_with(text: &str, file: Result<Payload, PayloadError>) -> Found {
    Found {
        version: version(text),
        released: "2026-12-08".to_owned(),
        file,
    }
}

/// A verified find of `text` with a file for this Mac.
fn find(text: &str) -> Found {
    find_with(
        text,
        Ok(Payload::File {
            file: "Garim.zip".to_owned(),
            size: 7,
            sha256: "0".repeat(64),
        }),
    )
}

fn passed() -> SelfVerdict {
    SelfVerdict::Passed {
        team: Team::parse("ABCDE12345").unwrap(),
    }
}

fn failed() -> SelfVerdict {
    SelfVerdict::Off(SelfOff::Bundle(1))
}

/// A place in Applications on the bundle's volume, writable or not.
fn place(same_volume: Option<bool>, writable: bool) -> Place {
    Place {
        in_applications: true,
        same_volume,
        writable,
    }
}

/// What a Mac offered updates shows of 0.2.0 with a passed check at start.
fn shown_here(place: Option<&Place>) -> InstallShown {
    shown(Some(&find("0.2.0")), Host::MacOffered, &passed(), place)
}

#[test]
fn nothing_found_shows_nothing() {
    for host in [Host::Other, Host::MacNotOffered, Host::MacOffered] {
        for verdict in [SelfVerdict::Pending, passed(), failed()] {
            let other = place(Some(false), true);
            for place in [None, Some(&other)] {
                assert_eq!(
                    shown(None, host, &verdict, place),
                    InstallShown::Nothing,
                    "{host:?} {verdict:?} {place:?}"
                );
            }
        }
    }
}

#[test]
fn another_system_shows_no_install_state() {
    let other = place(Some(false), false);
    for verdict in [SelfVerdict::Pending, passed(), failed()] {
        for place in [None, Some(&other)] {
            assert_eq!(
                shown(Some(&find("0.2.0")), Host::Other, &verdict, place),
                InstallShown::Nothing
            );
        }
    }
}

#[test]
fn a_found_version_without_a_file_shows_nothing() {
    let other = place(Some(false), false);
    for file in [
        Ok(Payload::None),
        Ok(Payload::TooLarge),
        Err(PayloadError::Size),
    ] {
        let found = find_with("0.2.0", file);
        for host in [Host::MacNotOffered, Host::MacOffered] {
            for verdict in [passed(), failed()] {
                assert_eq!(
                    shown(Some(&found), host, &verdict, Some(&other)),
                    InstallShown::Nothing,
                    "{found:?} {host:?}"
                );
            }
        }
    }
}

#[test]
fn an_intel_mac_with_a_found_version_is_not_this_mac() {
    let other = place(Some(false), false);
    for verdict in [passed(), failed()] {
        for place in [None, Some(&other)] {
            assert_eq!(
                shown(Some(&find("0.2.0")), Host::MacNotOffered, &verdict, place),
                InstallShown::NotHere(InstallNotHere::NotThisMac, version("0.2.0"))
            );
        }
    }
}

#[test]
fn an_intel_mac_names_not_this_mac_while_the_check_at_start_is_pending() {
    assert_eq!(
        shown(
            Some(&find("0.2.0")),
            Host::MacNotOffered,
            &SelfVerdict::Pending,
            None
        ),
        InstallShown::NotHere(InstallNotHere::NotThisMac, version("0.2.0"))
    );
}

#[test]
fn a_pending_check_at_start_shows_nothing() {
    let other = place(Some(false), false);
    for place in [None, Some(&other)] {
        assert_eq!(
            shown(
                Some(&find("0.2.0")),
                Host::MacOffered,
                &SelfVerdict::Pending,
                place
            ),
            InstallShown::Nothing
        );
    }
}

#[test]
fn a_known_failed_check_at_start_names_not_this_copy_before_the_place_is_read() {
    let not_this_copy = InstallShown::NotHere(InstallNotHere::NotThisCopy, version("0.2.0"));
    assert_eq!(
        shown(Some(&find("0.2.0")), Host::MacOffered, &failed(), None),
        not_this_copy
    );
    for place in every_place() {
        assert_eq!(
            shown(
                Some(&find("0.2.0")),
                Host::MacOffered,
                &failed(),
                Some(&place)
            ),
            not_this_copy,
            "{place:?}"
        );
    }
}

#[test]
fn a_place_not_read_shows_nothing() {
    assert_eq!(shown_here(None), InstallShown::Nothing);
}

#[test]
fn another_volume_names_cannot_change() {
    for writable in [true, false] {
        assert_eq!(
            shown_here(Some(&place(Some(false), writable))),
            InstallShown::NotHere(InstallNotHere::CannotChange, version("0.2.0"))
        );
    }
}

#[test]
fn an_unread_volume_names_no_reason() {
    assert_eq!(shown_here(Some(&place(None, true))), InstallShown::Nothing);
}

/// Whether the system's answer about writing can be trusted in the signed
/// host is not known, so "not writable" alone names no reason.
#[test]
fn not_writable_names_no_reason_until_it_is_measured() {
    for volume in [Some(true), None] {
        assert_eq!(
            shown_here(Some(&place(volume, false))),
            InstallShown::Nothing,
            "{volume:?}"
        );
    }
}

/// The outside-Applications reason promises an install once Garim is
/// moved, which this slice cannot honour.
#[test]
fn not_in_applications_names_no_place_reason_in_this_slice() {
    let outside: Vec<Place> = every_place()
        .into_iter()
        .filter(|place| !place.in_applications)
        .collect();
    assert_eq!(outside.len(), 6);
    for place in outside {
        assert_eq!(shown_here(Some(&place)), InstallShown::Nothing, "{place:?}");
    }
}

/// The two inputs whose outcome is withheld here: a place where every
/// lasting condition holds (it would be an offer or "camera off") and one
/// outside Applications.
#[test]
fn what_would_be_offered_is_nothing_in_this_slice() {
    let holds = place(Some(true), true);
    assert_eq!(lasting(true, true, Some(&holds)), Ok(()));
    assert_eq!(shown_here(Some(&holds)), InstallShown::Nothing);
    let outside = Place {
        in_applications: false,
        ..holds
    };
    assert_eq!(
        lasting(true, true, Some(&outside)),
        Err(Blocked::NotInApplications)
    );
    assert_eq!(shown_here(Some(&outside)), InstallShown::Nothing);
}

#[test]
fn the_state_names_the_found_version() {
    let other = place(Some(false), true);
    for text in ["0.2.0", "1.10.3"] {
        assert_eq!(
            shown(Some(&find(text)), Host::MacOffered, &passed(), Some(&other)),
            InstallShown::NotHere(InstallNotHere::CannotChange, version(text))
        );
        assert_eq!(
            shown(Some(&find(text)), Host::MacOffered, &failed(), None),
            InstallShown::NotHere(InstallNotHere::NotThisCopy, version(text))
        );
        assert_eq!(
            shown(Some(&find(text)), Host::MacNotOffered, &passed(), None),
            InstallShown::NotHere(InstallNotHere::NotThisMac, version(text))
        );
    }
}

/// The place's table, cell by cell: what `lasting` answers and what is
/// shown for the same input, side by side.
#[test]
fn every_cell_of_the_place_follows_lasting() {
    use Blocked::{NotInApplications, NotWritable, OtherVolume};
    let cannot = InstallShown::NotHere(InstallNotHere::CannotChange, version("0.2.0"));
    let nothing = InstallShown::Nothing;
    let cells = [
        ((true, Some(true), true), Ok(()), nothing),
        ((true, Some(true), false), Err(NotWritable), nothing),
        ((true, Some(false), true), Err(OtherVolume), cannot),
        ((true, Some(false), false), Err(OtherVolume), cannot),
        ((true, None, true), Err(OtherVolume), nothing),
        ((true, None, false), Err(OtherVolume), nothing),
        ((false, Some(true), true), Err(NotInApplications), nothing),
        ((false, Some(true), false), Err(NotInApplications), nothing),
        ((false, Some(false), true), Err(NotInApplications), nothing),
        ((false, Some(false), false), Err(NotInApplications), nothing),
        ((false, None, true), Err(NotInApplications), nothing),
        ((false, None, false), Err(NotInApplications), nothing),
    ];
    for ((in_applications, same_volume, writable), lasts, state) in cells {
        let place = Place {
            in_applications,
            same_volume,
            writable,
        };
        assert_eq!(
            (lasting(true, true, Some(&place)), shown_here(Some(&place))),
            (lasts, state),
            "{place:?}"
        );
    }
}
