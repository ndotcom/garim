// SPDX-License-Identifier: GPL-3.0-or-later
//! The conditions for an install (ADR-0029, section 7): one value of what a
//! pass knows, and the first condition that does not hold, in the order
//! `Blocked` lists them.

use std::time::Duration;

use garim_vcam::ReaderCount;

use crate::keeper::Phase;
use crate::platform::SweepState;
use crate::updater::InstallRetry;
use crate::updater::conditions::{
    Asked, Blocked, Extension, Fetched, Host, Place, RunFacts, Snapshot, extension_decides,
    lasting, shown, standing,
};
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
fn a_place_runs_from_applications_exactly_when_in_applications() {
    for in_applications in [false, true] {
        let place = Place {
            in_applications,
            ..holding().place
        };
        assert_eq!(place.runs_from_applications(), in_applications);
    }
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
        target: Some(crate::updater::manifest::Target::MacosArm64),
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

/// A run with the extension on, a clean sweep, no download, no stop and no
/// refusal: the run's facts that leave rows 1 to 9 as they were.
fn quiet_run() -> RunFacts<'static> {
    RunFacts {
        extension: Extension::On,
        sweep: SweepState::Clean,
        fetched: Fetched::None,
        stopped: false,
        found_refused: false,
    }
}

/// What a Mac offered updates shows of 0.2.0 with a passed check at start.
fn shown_here(place: Option<&Place>) -> InstallShown {
    shown(
        Some(&find("0.2.0")),
        Host::MacOffered,
        &passed(),
        place,
        &quiet_run(),
    )
}

#[test]
fn nothing_found_shows_nothing() {
    for host in [Host::Other, Host::MacNotOffered, Host::MacOffered] {
        for verdict in [SelfVerdict::Pending, passed(), failed()] {
            let other = place(Some(false), true);
            for place in [None, Some(&other)] {
                assert_eq!(
                    shown(None, host, &verdict, place, &quiet_run()),
                    InstallShown::Nothing,
                    "{host:?} {verdict:?} {place:?}"
                );
            }
        }
    }
}

/// Windows' state is `setup::shown`'s: this table answers nothing for it,
/// whatever the place and the verdict.
#[test]
fn the_macos_table_shows_no_install_state_for_a_windows_host() {
    let holds = place(Some(true), true);
    for verdict in [SelfVerdict::Pending, passed(), failed()] {
        for place in [None, Some(&holds)] {
            assert_eq!(
                shown(
                    Some(&find("0.2.0")),
                    Host::WindowsOffered,
                    &verdict,
                    place,
                    &quiet_run()
                ),
                InstallShown::Nothing
            );
        }
    }
}

#[test]
fn another_system_shows_no_install_state() {
    let other = place(Some(false), false);
    for verdict in [SelfVerdict::Pending, passed(), failed()] {
        for place in [None, Some(&other)] {
            assert_eq!(
                shown(
                    Some(&find("0.2.0")),
                    Host::Other,
                    &verdict,
                    place,
                    &quiet_run()
                ),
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
                    shown(Some(&found), host, &verdict, Some(&other), &quiet_run()),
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
                shown(
                    Some(&find("0.2.0")),
                    Host::MacNotOffered,
                    &verdict,
                    place,
                    &quiet_run()
                ),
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
            None,
            &quiet_run()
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
                place,
                &quiet_run()
            ),
            InstallShown::Nothing
        );
    }
}

#[test]
fn a_known_failed_check_at_start_names_not_this_copy_before_the_place_is_read() {
    let not_this_copy = InstallShown::NotHere(InstallNotHere::NotThisCopy, version("0.2.0"));
    assert_eq!(
        shown(
            Some(&find("0.2.0")),
            Host::MacOffered,
            &failed(),
            None,
            &quiet_run()
        ),
        not_this_copy
    );
    for place in every_place() {
        assert_eq!(
            shown(
                Some(&find("0.2.0")),
                Host::MacOffered,
                &failed(),
                Some(&place),
                &quiet_run()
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

/// Row 8: in Applications and not writable, with the volume on the bundle's
/// or unread; `lasting` answers `NotWritable` for the first and
/// `OtherVolume` for the second, and `shown` reads `writable` itself.
#[test]
fn a_copy_that_is_not_writable_cannot_change() {
    let cannot = InstallShown::NotHere(InstallNotHere::CannotChange, version("0.2.0"));
    for (volume, lasts) in [
        (Some(true), Blocked::NotWritable),
        (None, Blocked::OtherVolume),
    ] {
        let place = place(volume, false);
        assert_eq!(
            (lasting(true, true, Some(&place)), shown_here(Some(&place))),
            (Err(lasts), cannot),
            "{volume:?}"
        );
    }
}

/// Row 6: outside Applications, whatever the volume and writability.
#[test]
fn not_in_applications_is_named() {
    let outside: Vec<Place> = every_place()
        .into_iter()
        .filter(|place| !place.in_applications)
        .collect();
    assert_eq!(outside.len(), 6);
    for place in outside {
        assert_eq!(
            shown_here(Some(&place)),
            InstallShown::NotHere(InstallNotHere::NotInApplications, version("0.2.0")),
            "{place:?}"
        );
    }
}

#[test]
fn the_state_names_the_found_version() {
    let other = place(Some(false), true);
    for text in ["0.2.0", "1.10.3"] {
        let found = find(text);
        let quiet = quiet_run();
        assert_eq!(
            shown(
                Some(&found),
                Host::MacOffered,
                &passed(),
                Some(&other),
                &quiet
            ),
            InstallShown::NotHere(InstallNotHere::CannotChange, version(text))
        );
        assert_eq!(
            shown(Some(&found), Host::MacOffered, &failed(), None, &quiet),
            InstallShown::NotHere(InstallNotHere::NotThisCopy, version(text))
        );
        assert_eq!(
            shown(Some(&found), Host::MacNotOffered, &passed(), None, &quiet),
            InstallShown::NotHere(InstallNotHere::NotThisMac, version(text))
        );
    }
}

/// The place's table, cell by cell: what `lasting` answers and what is
/// shown for the same input, side by side.
#[test]
fn every_cell_of_the_place_follows_lasting() {
    use Blocked::{NotInApplications, NotWritable, OtherVolume};
    let found = version("0.2.0");
    let cannot = InstallShown::NotHere(InstallNotHere::CannotChange, found);
    let outside = InstallShown::NotHere(InstallNotHere::NotInApplications, found);
    let offered = InstallShown::Offered(found);
    let nothing = InstallShown::Nothing;
    let cells = [
        ((true, Some(true), true), Ok(()), offered),
        ((true, Some(true), false), Err(NotWritable), cannot),
        ((true, Some(false), true), Err(OtherVolume), cannot),
        ((true, Some(false), false), Err(OtherVolume), cannot),
        ((true, None, true), Err(OtherVolume), nothing),
        ((true, None, false), Err(OtherVolume), cannot),
        ((false, Some(true), true), Err(NotInApplications), outside),
        ((false, Some(true), false), Err(NotInApplications), outside),
        ((false, Some(false), true), Err(NotInApplications), outside),
        ((false, Some(false), false), Err(NotInApplications), outside),
        ((false, None, true), Err(NotInApplications), outside),
        ((false, None, false), Err(NotInApplications), outside),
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

const EXTENSIONS: [Extension; 3] = [Extension::On, Extension::Off, Extension::Unknown];
const SWEEPS: [SweepState; 3] = [SweepState::Running, SweepState::Clean, SweepState::NotClean];

/// What a Mac offered updates shows of `found`, with a passed check at start
/// and a place where every lasting condition holds, in `run`.
fn shown_of(found: Option<&Found>, run: &RunFacts<'_>) -> InstallShown {
    let holds = place(Some(true), true);
    shown(found, Host::MacOffered, &passed(), Some(&holds), run)
}

/// [`shown_of`] for a find of 0.2.0.
fn shown_in(run: &RunFacts<'_>) -> InstallShown {
    shown_of(Some(&find("0.2.0")), run)
}

/// Every run's facts, with `file` as the download's version and `older`
/// as another.
fn every_run<'a>(file: &'a Version, older: &'a Version) -> Vec<RunFacts<'a>> {
    let mut runs = Vec::new();
    let fetched = [
        Fetched::None,
        Fetched::Running(file),
        Fetched::Ready(file),
        Fetched::FailedPassing(file),
        Fetched::FailedPassing(older),
    ];
    for extension in EXTENSIONS {
        for sweep in SWEEPS {
            for fetched in fetched {
                for (stopped, found_refused) in
                    [(false, false), (false, true), (true, false), (true, true)]
                {
                    runs.push(RunFacts {
                        extension,
                        sweep,
                        fetched,
                        stopped,
                        found_refused,
                    });
                }
            }
        }
    }
    runs
}

/// Every input of `shown` but the run's: no find, a find with and one
/// without a file, every host, verdict and place.
fn every_lasting_input() -> Vec<(Option<Found>, Host, SelfVerdict, Option<Place>)> {
    let mut inputs = Vec::new();
    let finds = [
        None,
        Some(find("0.2.0")),
        Some(find_with("0.2.0", Ok(Payload::None))),
    ];
    let places: Vec<Option<Place>> = std::iter::once(None)
        .chain(every_place().into_iter().map(Some))
        .collect();
    for found in finds {
        for host in [Host::Other, Host::MacNotOffered, Host::MacOffered] {
            for verdict in [SelfVerdict::Pending, passed(), failed()] {
                for place in &places {
                    inputs.push((found.clone(), host, verdict.clone(), *place));
                }
            }
        }
    }
    inputs
}

/// Calls `check` with `shown`'s every input, the table's cross product.
fn for_every_input(
    mut check: impl FnMut(Option<&Found>, Host, &SelfVerdict, Option<&Place>, &RunFacts<'_>),
) {
    let (file, older) = (version("0.2.0"), version("0.1.5"));
    let runs = every_run(&file, &older);
    for (found, host, verdict, place) in every_lasting_input() {
        for run in &runs {
            check(found.as_ref(), host, &verdict, place.as_ref(), run);
        }
    }
}

/// Whether one of rows 1 to 11 answers, written out apart from `shown`.
fn an_earlier_row_answers(
    found: Option<&Found>,
    host: Host,
    verdict: &SelfVerdict,
    place: Option<&Place>,
    run: &RunFacts<'_>,
) -> bool {
    let Some(found) = found else {
        return true;
    };
    if host != Host::MacOffered || found.no_file().is_some() {
        return true;
    }
    if !matches!(verdict, SelfVerdict::Passed { .. }) {
        return true;
    }
    let Some(place) = place else {
        return true;
    };
    if !place.in_applications || place.same_volume != Some(true) || !place.writable {
        return true;
    }
    run.found_refused || run.sweep == SweepState::NotClean || run.stopped
}

#[test]
fn a_running_download_is_shown_whatever_a_later_check_found() {
    let file = version("0.2.0");
    for found in [None, Some(find("0.2.0")), Some(find("0.3.0"))] {
        for extension in EXTENSIONS {
            let run = RunFacts {
                extension,
                fetched: Fetched::Running(&file),
                ..quiet_run()
            };
            assert_eq!(
                shown_of(found.as_ref(), &run),
                InstallShown::Downloading(file),
                "{found:?} {extension:?}"
            );
        }
    }
}

#[test]
fn the_extension_turning_off_during_a_download_keeps_downloading() {
    let file = version("0.2.0");
    for extension in [Extension::Off, Extension::Unknown] {
        let run = RunFacts {
            extension,
            fetched: Fetched::Running(&file),
            ..quiet_run()
        };
        assert_eq!(shown_in(&run), InstallShown::Downloading(file));
    }
}

#[test]
fn a_ready_file_with_the_extension_off_shows_camera_off_and_no_button() {
    let file = version("0.2.0");
    let run = RunFacts {
        extension: Extension::Off,
        fetched: Fetched::Ready(&file),
        ..quiet_run()
    };
    for found in [None, Some(find("0.2.0")), Some(find("0.3.0"))] {
        assert_eq!(
            shown_of(found.as_ref(), &run),
            InstallShown::NotHere(InstallNotHere::CameraOff, file),
            "{found:?}"
        );
    }
}

#[test]
fn a_ready_file_with_the_extension_on_is_ready() {
    let file = version("0.2.0");
    let run = RunFacts {
        fetched: Fetched::Ready(&file),
        ..quiet_run()
    };
    assert_eq!(shown_in(&run), InstallShown::Ready(file));
}

#[test]
fn a_ready_file_is_not_shown_while_the_extension_is_unknown_and_comes_back() {
    let file = version("0.2.0");
    let ready = |extension| RunFacts {
        extension,
        fetched: Fetched::Ready(&file),
        ..quiet_run()
    };
    assert_eq!(shown_in(&ready(Extension::On)), InstallShown::Ready(file));
    assert_eq!(shown_in(&ready(Extension::Unknown)), InstallShown::Nothing);
    assert_eq!(shown_in(&ready(Extension::On)), InstallShown::Ready(file));
}

/// A check after the download answers "up to date" (no find), fails (the
/// find stays) or finds a newer version: the ready file stays.
#[test]
fn a_ready_file_stays_after_up_to_date_a_failed_check_and_a_newer_version() {
    let file = version("0.2.0");
    let run = RunFacts {
        fetched: Fetched::Ready(&file),
        ..quiet_run()
    };
    for found in [None, Some(find("0.2.0")), Some(find("0.3.0"))] {
        assert_eq!(
            shown_of(found.as_ref(), &run),
            InstallShown::Ready(file),
            "{found:?}"
        );
    }
}

/// Row 5 comes before the run's rows; so do rows 6 to 9.
#[test]
fn a_place_not_read_comes_before_the_run_long_bars() {
    let found = find("0.2.0");
    let refused = RunFacts {
        found_refused: true,
        extension: Extension::Off,
        sweep: SweepState::NotClean,
        ..quiet_run()
    };
    assert_eq!(
        shown(Some(&found), Host::MacOffered, &passed(), None, &refused),
        InstallShown::Nothing
    );
    let unread_volume = place(None, true);
    assert_eq!(
        shown(
            Some(&found),
            Host::MacOffered,
            &passed(),
            Some(&unread_volume),
            &refused
        ),
        InstallShown::Nothing
    );
}

#[test]
fn a_refused_file_found_again_after_up_to_date_is_by_hand() {
    for extension in EXTENSIONS {
        for sweep in SWEEPS {
            let run = RunFacts {
                extension,
                sweep,
                found_refused: true,
                ..quiet_run()
            };
            assert_eq!(
                shown_in(&run),
                InstallShown::FetchFailed(InstallRetry::ByHand, version("0.2.0")),
                "{extension:?} {sweep:?}"
            );
        }
    }
}

#[test]
fn nothing_is_offered_while_the_sweep_runs_or_after_it_did_not_end_clean() {
    let running = RunFacts {
        sweep: SweepState::Running,
        ..quiet_run()
    };
    assert_eq!(shown_in(&running), InstallShown::Nothing);
    for extension in EXTENSIONS {
        let not_clean = RunFacts {
            extension,
            sweep: SweepState::NotClean,
            ..quiet_run()
        };
        assert_eq!(shown_in(&not_clean), InstallShown::Nothing, "{extension:?}");
        let stopped = RunFacts {
            extension,
            stopped: true,
            ..quiet_run()
        };
        assert_eq!(shown_in(&stopped), InstallShown::Nothing, "{extension:?}");
    }
}

#[test]
fn camera_off_is_never_shown_while_a_run_long_bar_holds() {
    let off = RunFacts {
        extension: Extension::Off,
        ..quiet_run()
    };
    let refused = RunFacts {
        found_refused: true,
        ..off
    };
    assert_eq!(
        shown_in(&refused),
        InstallShown::FetchFailed(InstallRetry::ByHand, version("0.2.0"))
    );
    let not_clean = RunFacts {
        sweep: SweepState::NotClean,
        ..off
    };
    assert_eq!(shown_in(&not_clean), InstallShown::Nothing);
    let stopped = RunFacts {
        stopped: true,
        ..off
    };
    assert_eq!(shown_in(&stopped), InstallShown::Nothing);
}

#[test]
fn the_extension_off_shows_camera_off() {
    for sweep in SWEEPS
        .into_iter()
        .filter(|&sweep| sweep != SweepState::NotClean)
    {
        let off = RunFacts {
            extension: Extension::Off,
            sweep,
            ..quiet_run()
        };
        assert_eq!(
            shown_in(&off),
            InstallShown::NotHere(InstallNotHere::CameraOff, version("0.2.0")),
            "{sweep:?}"
        );
    }
}

/// The table has no input for what is shown now: off, then on but read
/// unknown, shows nothing.
#[test]
fn camera_off_is_not_kept_through_an_unknown() {
    let with = |extension| RunFacts {
        extension,
        ..quiet_run()
    };
    assert_eq!(
        shown_in(&with(Extension::Off)),
        InstallShown::NotHere(InstallNotHere::CameraOff, version("0.2.0"))
    );
    assert_eq!(shown_in(&with(Extension::Unknown)), InstallShown::Nothing);
}

#[test]
fn an_unknown_extension_offers_nothing() {
    let file = version("0.2.0");
    for fetched in [Fetched::None, Fetched::FailedPassing(&file)] {
        let run = RunFacts {
            extension: Extension::Unknown,
            fetched,
            ..quiet_run()
        };
        assert_eq!(shown_in(&run), InstallShown::Nothing, "{fetched:?}");
    }
}

#[test]
fn an_unknown_extension_while_the_sweep_runs_shows_nothing() {
    let run = RunFacts {
        extension: Extension::Unknown,
        sweep: SweepState::Running,
        ..quiet_run()
    };
    assert_eq!(shown_in(&run), InstallShown::Nothing);
}

#[test]
fn a_passing_failure_of_the_found_version_may_be_fetched_again() {
    let file = version("0.2.0");
    let run = RunFacts {
        fetched: Fetched::FailedPassing(&file),
        ..quiet_run()
    };
    assert_eq!(
        shown_in(&run),
        InstallShown::FetchFailed(InstallRetry::Again, file)
    );
}

#[test]
fn a_passing_failure_of_an_older_version_does_not_mark_the_newer() {
    let older = version("0.2.0");
    let run = RunFacts {
        fetched: Fetched::FailedPassing(&older),
        ..quiet_run()
    };
    assert_eq!(
        shown_of(Some(&find("0.3.0")), &run),
        InstallShown::Offered(version("0.3.0"))
    );
}

#[test]
fn every_lasting_condition_with_the_extension_on_is_an_offer() {
    assert_eq!(
        shown_in(&quiet_run()),
        InstallShown::Offered(version("0.2.0"))
    );
}

/// True for rows B, C, D and 12 to 16, written out apart from the table.
#[test]
fn extension_decides_exactly_for_the_rows_the_extension_decides() {
    for_every_input(|found, host, verdict, place, run| {
        let expected = matches!(run.fetched, Fetched::Ready(_))
            || (!matches!(run.fetched, Fetched::Running(_))
                && !an_earlier_row_answers(found, host, verdict, place, run));
        assert_eq!(
            extension_decides(found, host, verdict, place, run),
            expected,
            "{found:?} {host:?} {verdict:?} {place:?} {run:?}"
        );
    });
}

#[test]
fn every_state_with_a_button_that_starts_a_download_has_the_extension_on_a_clean_sweep_and_no_stop()
{
    for_every_input(|found, host, verdict, place, run| {
        let starts = matches!(
            shown(found, host, verdict, place, run),
            InstallShown::Offered(_) | InstallShown::FetchFailed(InstallRetry::Again, _)
        );
        if starts {
            assert!(
                run.extension == Extension::On
                    && run.sweep == SweepState::Clean
                    && !run.stopped
                    && !run.found_refused
                    && matches!(run.fetched, Fetched::None | Fetched::FailedPassing(_)),
                "{run:?}"
            );
        }
    });
}

#[test]
fn ready_held_installing_and_failed_stay_unreachable() {
    for_every_input(|found, host, verdict, place, run| {
        let state = shown(found, host, verdict, place, run);
        assert!(
            !matches!(
                state,
                InstallShown::ReadyHeld(_) | InstallShown::Installing(_) | InstallShown::Failed(..)
            ),
            "{state:?}"
        );
    });
}
