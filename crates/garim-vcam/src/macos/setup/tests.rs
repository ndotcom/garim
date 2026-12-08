// SPDX-License-Identifier: GPL-3.0-or-later
//! The setup driver without the system: the pure functions, the machine with
//! timers as events, and the shell over a fake `System`. No test constructs
//! `Apple`, submits anything, opens a camera or sleeps, and no test reads the
//! clock itself (the driver's shell does, for its launch-step limit). The
//! bounded real waits are two: the 10 ms condition-variable timeout of
//! `wait_launch_step_returns_false_when_the_step_never_ends`, and the 2 s
//! `recv_timeout` of `wait_launch_step_is_woken_when_the_step_ends`.

use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;

use objc2_foundation::NSError;

use super::*;

const ON: Entry = Entry {
    enabled: true,
    awaiting: false,
    uninstalling: false,
};
const OFF: Entry = Entry {
    enabled: false,
    awaiting: false,
    uninstalling: false,
};
const GOING: Entry = Entry {
    enabled: true,
    awaiting: false,
    uninstalling: true,
};

// --- fold -------------------------------------------------------------------

fn inputs(read: &Read) -> Inputs<'_> {
    Inputs {
        launch_ended: true,
        listed: Some(false),
        answer: None,
        read,
        installed: true,
        settled: false,
    }
}

/// `fold(i)`, after checking that the same inputs before the watch's first
/// look are `Unknown`: every row has its `listed: None` case.
fn folded(i: Inputs<'_>) -> DriverSetup {
    let unlooked = Inputs {
        listed: None,
        answer: i.answer,
        read: i.read,
        ..i
    };
    assert_eq!(fold(&unlooked), DriverSetup::Unknown);
    fold(&i)
}

fn every_read() -> Vec<Read> {
    vec![
        Read::Pending,
        Read::Failed,
        Read::Entries(vec![]),
        Read::Entries(vec![ON]),
        Read::Entries(vec![OFF]),
        Read::Entries(vec![GOING]),
    ]
}

fn every_answer() -> Vec<Option<Answer>> {
    vec![
        None,
        Some(Answer::SaysNothing),
        Some(Answer::NeedsApproval),
        Some(Answer::AfterRestart),
        Some(Answer::Failed(SetupFailure::Other)),
    ]
}

#[test]
fn fold_is_unknown_until_the_launch_step_has_ended() {
    for read in every_read() {
        for answer in every_answer() {
            for listed in [None, Some(false), Some(true)] {
                for (installed, settled) in [(true, true), (false, false)] {
                    let i = Inputs {
                        launch_ended: false,
                        listed,
                        answer,
                        read: &read,
                        installed,
                        settled,
                    };
                    assert_eq!(fold(&i), DriverSetup::Unknown);
                }
            }
        }
    }
}

#[test]
fn fold_is_unknown_until_the_watch_has_looked() {
    for read in every_read() {
        for answer in every_answer() {
            for (installed, settled) in [(true, true), (true, false), (false, false)] {
                let i = Inputs {
                    launch_ended: true,
                    listed: None,
                    answer,
                    read: &read,
                    installed,
                    settled,
                };
                assert_eq!(fold(&i), DriverSetup::Unknown);
            }
        }
    }
}

fn listed_with(read: &Read, answer: Answer) -> Inputs<'_> {
    Inputs {
        listed: Some(true),
        answer: Some(answer),
        ..inputs(read)
    }
}

#[test]
fn needs_approval_outranks_a_listed_camera() {
    let read = Read::Entries(vec![ON]);
    assert_eq!(
        folded(listed_with(&read, Answer::NeedsApproval)),
        DriverSetup::AwaitingApproval
    );
}

#[test]
fn after_restart_outranks_a_listed_camera() {
    let read = Read::Entries(vec![ON]);
    assert_eq!(
        folded(listed_with(&read, Answer::AfterRestart)),
        DriverSetup::AfterRestart
    );
}

#[test]
fn each_failure_outranks_a_listed_camera() {
    let read = Read::Entries(vec![ON]);
    for failure in [
        SetupFailure::NotInstalledBundle,
        SetupFailure::BlockedByPolicy,
        SetupFailure::InvalidBundle,
        SetupFailure::Other,
    ] {
        assert_eq!(
            folded(listed_with(&read, Answer::Failed(failure))),
            DriverSetup::Failed(failure)
        );
    }
}

#[test]
fn a_listed_camera_wins_over_a_failed_read() {
    let read = Read::Failed;
    let i = Inputs {
        listed: Some(true),
        ..inputs(&read)
    };
    assert_eq!(folded(i), DriverSetup::Approved);
}

#[test]
fn a_listed_camera_wins_over_no_entry_outside_an_installed_bundle() {
    for read in [Read::Failed, Read::Entries(vec![])] {
        let i = Inputs {
            listed: Some(true),
            installed: false,
            ..inputs(&read)
        };
        assert_eq!(folded(i), DriverSetup::Approved);
    }
}

#[test]
fn error_3_from_the_button_with_no_entry_is_not_installed_bundle() {
    let read = Read::Entries(vec![]);
    let failure = failure_of(3, true, false).map_or(Answer::SaysNothing, Answer::Failed);
    let i = Inputs {
        answer: Some(failure),
        ..inputs(&read)
    };
    assert_eq!(
        folded(i),
        DriverSetup::Failed(SetupFailure::NotInstalledBundle)
    );
}

#[test]
fn needs_approval_after_a_failed_read_is_awaiting_approval() {
    let read = Read::Failed;
    let i = Inputs {
        answer: Some(Answer::NeedsApproval),
        ..inputs(&read)
    };
    assert_eq!(folded(i), DriverSetup::AwaitingApproval);
}

#[test]
fn one_switched_on_entry_among_several_counts() {
    let read = Read::Entries(vec![OFF, GOING, ON, OFF]);
    assert_eq!(folded(inputs(&read)), DriverSetup::Unknown);
    let settled = Inputs {
        settled: true,
        ..inputs(&read)
    };
    assert_eq!(folded(settled), DriverSetup::ApprovedNotVisible);
}

#[test]
fn an_uninstalling_entry_is_skipped() {
    let alone = Read::Entries(vec![GOING]);
    let settled = Inputs {
        settled: true,
        ..inputs(&alone)
    };
    assert_eq!(folded(settled), DriverSetup::NotRequested);
    let beside_an_off_copy = Read::Entries(vec![GOING, OFF]);
    assert_eq!(
        folded(inputs(&beside_an_off_copy)),
        DriverSetup::AwaitingApproval
    );
}

#[test]
fn a_switched_off_copy_is_awaiting_approval() {
    let read = Read::Entries(vec![OFF]);
    assert_eq!(folded(inputs(&read)), DriverSetup::AwaitingApproval);
}

#[test]
fn completed_our_cancel_and_superseded_fall_through() {
    let answers = [
        finished(Finish::Completed),
        failure_of(11, true, true).map_or(Answer::SaysNothing, Answer::Failed),
        failure_of(12, true, false).map_or(Answer::SaysNothing, Answer::Failed),
    ];
    for answer in answers {
        assert_eq!(answer, Answer::SaysNothing);
        let off = Read::Entries(vec![OFF]);
        let none = Read::Entries(vec![]);
        let with = |read| Inputs {
            answer: Some(answer),
            ..inputs(read)
        };
        assert_eq!(folded(with(&off)), DriverSetup::AwaitingApproval);
        assert_eq!(folded(with(&none)), DriverSetup::NotRequested);
        let listed = Inputs {
            listed: Some(true),
            ..with(&none)
        };
        assert_eq!(folded(listed), DriverSetup::Approved);
    }
}

#[test]
fn switched_on_unlisted_is_unknown_until_settled_then_approved_not_visible() {
    let read = Read::Entries(vec![ON]);
    assert_eq!(folded(inputs(&read)), DriverSetup::Unknown);
    let settled = Inputs {
        settled: true,
        ..inputs(&read)
    };
    assert_eq!(folded(settled), DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_failed_read_outside_an_installed_bundle_is_not_installed_bundle() {
    let read = Read::Failed;
    let i = Inputs {
        installed: false,
        ..inputs(&read)
    };
    assert_eq!(
        folded(i),
        DriverSetup::Failed(SetupFailure::NotInstalledBundle)
    );
}

#[test]
fn a_failed_read_in_an_installed_bundle_is_not_requested() {
    let read = Read::Failed;
    assert_eq!(folded(inputs(&read)), DriverSetup::NotRequested);
}

#[test]
fn no_entry_is_not_requested() {
    let read = Read::Entries(vec![]);
    assert_eq!(folded(inputs(&read)), DriverSetup::NotRequested);
}

// --- launch decision --------------------------------------------------------

#[test]
fn no_switched_on_copy_never_submits() {
    for entries in [vec![], vec![OFF], vec![GOING], vec![OFF, GOING]] {
        assert_eq!(
            launch_decision(&Read::Entries(entries)),
            Launch::Skip(Skip::NoSwitchedOnCopy)
        );
    }
}

#[test]
fn a_failed_or_pending_read_never_submits() {
    for read in [Read::Failed, Read::Pending] {
        assert_eq!(launch_decision(&read), Launch::Skip(Skip::ReadFailed));
    }
}

#[test]
fn a_switched_on_copy_submits() {
    for entries in [vec![ON], vec![GOING, ON], vec![OFF, ON]] {
        assert_eq!(launch_decision(&Read::Entries(entries)), Launch::Submit);
    }
}

// --- replacement and error mapping -----------------------------------------

#[test]
fn equal_versions_cancel_any_difference_replaces() {
    assert_eq!(
        replacement_answer(("12", "0.1.0"), ("12", "0.1.0")),
        Replacement::Cancel
    );
    assert_eq!(
        replacement_answer(("12", "0.1.0"), ("13", "0.1.0")),
        Replacement::Replace
    );
    assert_eq!(
        replacement_answer(("13", "0.1.0"), ("12", "0.1.0")),
        Replacement::Replace
    );
    assert_eq!(
        replacement_answer(("12", "0.1.0"), ("12", "0.1.1")),
        Replacement::Replace
    );
    assert_eq!(
        replacement_answer(("12", "0.1.1"), ("12", "0.1.0")),
        Replacement::Replace
    );
}

#[test]
fn every_code_maps_as_the_table_says() {
    use SetupFailure::{BlockedByPolicy, InvalidBundle, NotInstalledBundle, Other};
    let table = [
        (0, Some(Other)),
        (1, Some(Other)),
        (2, Some(InvalidBundle)),
        (3, Some(NotInstalledBundle)),
        (4, Some(InvalidBundle)),
        (5, Some(InvalidBundle)),
        (6, Some(InvalidBundle)),
        (7, Some(InvalidBundle)),
        (8, Some(InvalidBundle)),
        (9, Some(InvalidBundle)),
        (10, Some(BlockedByPolicy)),
        (11, Some(Other)),
        (12, None),
        (13, Some(Other)),
        (14, Some(Other)),
    ];
    for (code, expected) in table {
        assert_eq!(failure_of(code, true, false), expected, "code {code}");
        assert_eq!(
            failure_of(code, false, false),
            Some(Other),
            "foreign {code}"
        );
        assert_eq!(failure_of(code, false, true), Some(Other), "foreign {code}");
    }
}

#[test]
fn our_own_cancel_and_superseded_are_not_failures() {
    assert_eq!(failure_of(11, true, true), None);
    assert_eq!(failure_of(12, true, false), None);
    assert_eq!(failure_of(12, true, true), None);
}

#[test]
fn only_a_real_failure_of_the_activation_warns() {
    use tracing::Level;
    let level = |code, cancelled_by_us| failure_log(failure_of(code, true, cancelled_by_us));
    assert_eq!(level(11, true), Level::DEBUG, "our own cancel");
    assert_eq!(level(12, false), Level::DEBUG, "superseded");
    assert_eq!(level(12, true), Level::DEBUG, "superseded");
    assert_eq!(level(11, false), Level::WARN, "a cancel not ours");
    for code in [1, 2, 3, 9, 10, 13] {
        assert_eq!(level(code, false), Level::WARN, "code {code}");
    }
    assert_eq!(
        failure_log(failure_of(11, false, true)),
        Level::WARN,
        "foreign"
    );
}

#[test]
fn a_cancel_not_ours_is_other() {
    assert_eq!(failure_of(11, true, false), Some(SetupFailure::Other));
}

// --- bundle check -----------------------------------------------------------

#[test]
fn an_app_in_applications_is_a_bundle_path() {
    let top = Path::new("/Applications/Garim.app/Contents/MacOS/Garim");
    assert_eq!(bundle_of(top), Some(Path::new("/Applications/Garim.app")));
    let deeper = Path::new("/Applications/Tools/Garim.app/Contents/MacOS/Garim");
    assert_eq!(
        bundle_of(deeper),
        Some(Path::new("/Applications/Tools/Garim.app"))
    );
}

#[test]
fn translocated_bare_binary_and_build_directory_are_not() {
    for exe in [
        "/private/var/folders/ab/xyz/T/AppTranslocation/1A2B/d/Garim.app/Contents/MacOS/Garim",
        "/Applications/garim-app",
        "/Applications/Garim.app/Contents/Resources/Garim",
        "/ApplicationsOld/Garim.app/Contents/MacOS/Garim",
        "/Users/someone/garim/target/release/garim-app",
        "/Users/someone/garim/target/release/Garim.app/Contents/MacOS/Garim",
        "/usr/local/bin/garim-app",
        "Garim",
    ] {
        assert_eq!(bundle_of(Path::new(exe)), None, "{exe}");
    }
}

#[test]
fn home_applications_is_not_counted() {
    let exe = Path::new("/Users/someone/Applications/Garim.app/Contents/MacOS/Garim");
    assert_eq!(bundle_of(exe), None);
}

#[test]
fn the_extension_directory_decides_inside_a_bundle() {
    let made: PathBuf =
        std::env::temp_dir().join(format!("garim-vcam-setup-test-{}.app", std::process::id()));
    let extension = made.join(EXTENSION_IN_BUNDLE);
    std::fs::create_dir_all(&made).unwrap();
    assert!(!extension_inside(&made));
    std::fs::create_dir_all(&extension).unwrap();
    assert!(extension_inside(&made));
    std::fs::remove_dir_all(&made).unwrap();
}

// --- the machine ------------------------------------------------------------

fn reads_in(effects: &[Effect]) -> Vec<u64> {
    effects
        .iter()
        .filter_map(|e| match *e {
            Effect::SubmitRead(id) => Some(id),
            _ => None,
        })
        .collect()
}

fn activations_in(effects: &[Effect]) -> Vec<u64> {
    effects
        .iter()
        .filter_map(|e| match *e {
            Effect::SubmitActivation(id) => Some(id),
            _ => None,
        })
        .collect()
}

fn settles_in(effects: &[Effect]) -> Vec<u64> {
    effects
        .iter()
        .filter_map(|e| match *e {
            Effect::After(Timer::Settle(episode), _) => Some(episode),
            _ => None,
        })
        .collect()
}

fn one(ids: Vec<u64>) -> u64 {
    assert_eq!(ids.len(), 1, "{ids:?}");
    ids[0]
}

/// A machine whose `Start` (installed) has run; the launch read's id.
fn started() -> (Machine, u64) {
    let mut machine = Machine::new(Bounds::PRODUCT);
    let read = one(reads_in(&machine.step(Event::Start { installed: true })));
    (machine, read)
}

fn found(id: u64, entries: &[Entry]) -> Event {
    Event::Found {
        id,
        entries: entries.to_vec(),
    }
}

fn completed(id: u64) -> Event {
    Event::Finished {
        id,
        result: Finish::Completed,
    }
}

fn failed(id: u64, code: isize) -> Event {
    Event::Failed {
        id,
        code,
        sysext_domain: true,
        cancelled_by_us: false,
    }
}

/// A machine whose launch step has ended with `entries` known and nothing
/// in flight; with a switched-on copy, the launch request answered
/// "completed" and its re-read found `entries` again.
fn launched(entries: &[Entry]) -> Machine {
    let (mut machine, read) = started();
    let effects = machine.step(found(read, entries));
    if let Some(&activation) = activations_in(&effects).first() {
        let reread = one(reads_in(&machine.step(completed(activation))));
        machine.step(found(reread, entries));
    }
    assert_eq!(machine.phase, Phase::Ended);
    assert_eq!((machine.read_alive, machine.request_alive), (None, None));
    machine
}

/// The button's request; its id.
fn requested(machine: &mut Machine) -> u64 {
    one(activations_in(&machine.step(Event::Request)))
}

/// The episode a `Listed(true)` then `Listed(false)` begins, and the
/// re-read it submits.
fn unlisted(machine: &mut Machine) -> (u64, u64) {
    machine.step(Event::Listed(true));
    let effects = machine.step(Event::Listed(false));
    (one(settles_in(&effects)), one(reads_in(&effects)))
}

#[test]
fn the_step_submits_one_read_bounded_at_five_seconds() {
    let mut machine = Machine::new(Bounds::PRODUCT);
    assert_eq!(
        machine.step(Event::Start { installed: true }),
        [
            Effect::SubmitRead(1),
            Effect::After(Timer::ReadBound(1), Duration::from_secs(5))
        ]
    );
}

#[test]
fn outside_an_installed_bundle_the_step_ends_at_once() {
    let mut machine = Machine::new(Bounds::PRODUCT);
    assert_eq!(
        machine.step(Event::Start { installed: false }),
        [Effect::LaunchEnded]
    );
}

#[test]
fn outside_an_installed_bundle_nothing_is_ever_submitted() {
    let mut machine = Machine::new(Bounds::PRODUCT);
    for event in [
        Event::Start { installed: false },
        Event::Refresh,
        Event::Request,
        Event::Listed(true),
        Event::Listed(false),
        Event::Refresh,
        Event::Request,
        Event::Listed(true),
        Event::Listed(false),
    ] {
        let effects = machine.step(event);
        assert_eq!(reads_in(&effects), [] as [u64; 0]);
        assert_eq!(activations_in(&effects), [] as [u64; 0]);
    }
    assert_eq!(
        machine.face().0,
        DriverSetup::Failed(SetupFailure::NotInstalledBundle)
    );
}

#[test]
fn a_read_that_never_answers_ends_the_step_at_its_bound() {
    let (mut machine, read) = started();
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    let effects = machine.step(Event::Timer(Timer::ReadBound(read)));
    assert!(effects.contains(&Effect::LaunchEnded));
    assert!(effects.contains(&Effect::Release(read)));
    assert_eq!(activations_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.face().0, DriverSetup::Unknown, "not looked yet");
    machine.step(Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::NotRequested);
}

#[test]
fn a_request_that_never_answers_ends_the_step_at_its_cap() {
    let (mut machine, read) = started();
    let activation = one(activations_in(&machine.step(found(read, &[ON]))));
    assert_ne!(machine.phase, Phase::Ended);
    let effects = machine.step(Event::Timer(Timer::Cap(activation)));
    assert!(effects.contains(&Effect::LaunchEnded));
}

#[test]
fn a_request_that_never_answers_frees_its_slot_at_its_cap_and_fails_other() {
    let (mut machine, read) = started();
    machine.step(Event::Listed(true));
    let at_launch = one(activations_in(&machine.step(found(read, &[ON]))));
    let effects = machine.step(Event::Timer(Timer::Cap(at_launch)));
    assert!(effects.contains(&Effect::Release(at_launch)));
    assert_eq!(machine.face().0, DriverSetup::Failed(SetupFailure::Other));
    let from_the_button = requested(&mut machine);
    let effects = machine.step(Event::Timer(Timer::Cap(from_the_button)));
    assert!(effects.contains(&Effect::Release(from_the_button)));
    assert_eq!(machine.face().0, DriverSetup::Failed(SetupFailure::Other));
    requested(&mut machine);
}

#[test]
fn a_request_awaiting_approval_keeps_its_slot_past_the_cap() {
    let mut machine = launched(&[]);
    machine.step(Event::Listed(false));
    let activation = requested(&mut machine);
    machine.step(Event::NeedsApproval { id: activation });
    let effects = machine.step(Event::Timer(Timer::Cap(activation)));
    assert!(!effects.contains(&Effect::Release(activation)));
    assert_eq!(machine.request_alive, Some(activation));
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
    assert_eq!(
        activations_in(&machine.step(Event::Request)),
        [] as [u64; 0]
    );
}

#[test]
fn a_first_answer_after_the_cap_is_ignored() {
    let mut machine = launched(&[]);
    machine.step(Event::Listed(false));
    let activation = requested(&mut machine);
    machine.step(Event::Timer(Timer::Cap(activation)));
    machine.step(Event::NeedsApproval { id: activation });
    assert_eq!(machine.face().0, DriverSetup::Failed(SetupFailure::Other));
}

#[test]
fn a_later_answer_of_a_request_that_answered_in_time_is_folded() {
    let mut machine = launched(&[]);
    machine.step(Event::Listed(true));
    let activation = requested(&mut machine);
    machine.step(Event::NeedsApproval { id: activation });
    machine.step(Event::Timer(Timer::Cap(activation)));
    let effects = machine.step(completed(activation));
    assert!(effects.contains(&Effect::Release(activation)));
    assert_eq!(machine.answer, Some(Answer::SaysNothing));
    assert_eq!(machine.request_alive, None);
    assert_eq!(machine.face().0, DriverSetup::Approved);
}

#[test]
fn the_step_ends_at_the_first_answer_of_each_kind() {
    let answers: [fn(u64) -> Event; 5] = [
        |id| Event::NeedsApproval { id },
        completed,
        |id| Event::Finished {
            id,
            result: Finish::AfterReboot,
        },
        |id| failed(id, 9),
        |id| Event::ReplacementCancelled { id },
    ];
    for answer in answers {
        let (mut machine, read) = started();
        let activation = one(activations_in(&machine.step(found(read, &[ON]))));
        assert!(
            machine
                .step(answer(activation))
                .contains(&Effect::LaunchEnded)
        );
        assert_eq!(machine.phase, Phase::Ended);
    }
}

#[test]
fn an_activation_is_submitted_only_after_the_read_phase() {
    let (mut machine, read) = started();
    for event in [
        Event::Listed(true),
        Event::Listed(false),
        Event::Request,
        Event::Refresh,
        Event::Timer(Timer::Settle(1)),
        Event::Timer(Timer::Cap(read)),
        Event::Timer(Timer::Cap(read + 1)),
    ] {
        assert_eq!(activations_in(&machine.step(event)), [] as [u64; 0]);
    }
    assert_eq!(activations_in(&machine.step(found(read, &[ON]))).len(), 1);
}

#[test]
fn the_launch_submits_at_most_once() {
    let (mut machine, read) = started();
    let mut activations = activations_in(&machine.step(found(read, &[ON])));
    let activation = activations[0];
    let mut reread = one(reads_in(&machine.step(completed(activation))));
    for _ in 0..3 {
        let mut effects = machine.step(found(reread, &[ON]));
        effects.extend(machine.step(Event::Listed(true)));
        let unlisting = machine.step(Event::Listed(false));
        reread = one(reads_in(&unlisting));
        effects.extend(unlisting);
        activations.extend(activations_in(&effects));
    }
    assert_eq!(activations, [activation]);
}

#[test]
fn nothing_is_retried_after_a_refusal() {
    let (mut machine, read) = started();
    machine.step(Event::Listed(false));
    let activation = one(activations_in(&machine.step(found(read, &[ON]))));
    let reread = one(reads_in(&machine.step(failed(activation, 10))));
    assert_eq!(
        machine.face().0,
        DriverSetup::Failed(SetupFailure::BlockedByPolicy)
    );
    let mut effects = machine.step(found(reread, &[ON]));
    for event in [
        Event::Listed(true),
        Event::Listed(false),
        Event::Refresh,
        Event::Timer(Timer::Cap(activation)),
        Event::Timer(Timer::Settle(1)),
        Event::Timer(Timer::Settle(2)),
    ] {
        effects.extend(machine.step(event));
    }
    assert_eq!(activations_in(&effects), [] as [u64; 0]);
    assert_eq!(activations_in(&machine.step(Event::Request)).len(), 1);
}

#[test]
fn needs_approval_then_completed_reaches_approved() {
    let mut machine = launched(&[]);
    machine.step(Event::Listed(false));
    let activation = requested(&mut machine);
    machine.step(Event::NeedsApproval { id: activation });
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
    machine.step(completed(activation));
    assert_eq!(machine.answer, Some(Answer::SaysNothing));
    machine.step(Event::Listed(true));
    assert_eq!(machine.face().0, DriverSetup::Approved);
}

#[test]
fn an_answer_for_a_read_id_is_ignored() {
    let (mut machine, read) = started();
    for event in [
        Event::NeedsApproval { id: read },
        Event::ReplacementCancelled { id: read },
    ] {
        assert_eq!(machine.step(event), []);
    }
    assert_eq!(machine.answer, None);
    assert_eq!(machine.phase, Phase::Reading(read));
    assert!(machine.is_read(read));
}

#[test]
fn a_finish_for_a_properties_request_ends_nothing() {
    let mut machine = launched(&[]);
    machine.step(Event::Listed(false));
    let activation = requested(&mut machine);
    let read = one(reads_in(
        &machine.step(Event::NeedsApproval { id: activation }),
    ));
    assert_eq!(machine.step(completed(read)), []);
    assert_eq!(machine.request_alive, Some(activation));
    assert_eq!(
        activations_in(&machine.step(Event::Request)),
        [] as [u64; 0]
    );
}

#[test]
fn an_answer_for_a_stale_activation_id_is_ignored() {
    let mut machine = launched(&[]);
    let activation = requested(&mut machine);
    machine.step(completed(activation));
    let effects = machine.step(failed(activation, 9));
    assert!(!effects.contains(&Effect::Release(activation)));
    assert_eq!(machine.answer, Some(Answer::SaysNothing));
    assert_eq!(machine.request_alive, None);
}

#[test]
fn a_read_that_is_not_submitted_counts_as_failed_at_launch() {
    let (mut machine, read) = started();
    let effects = machine.step(Event::NotSubmitted { id: read });
    assert!(effects.contains(&Effect::LaunchEnded));
    assert!(effects.contains(&Effect::Release(read)));
    assert_eq!(activations_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.read, Read::Failed);
}

#[test]
fn an_activation_that_is_not_submitted_is_failed_other_and_frees_its_slot() {
    let mut machine = launched(&[]);
    machine.step(Event::Listed(false));
    let activation = requested(&mut machine);
    let effects = machine.step(Event::NotSubmitted { id: activation });
    assert!(effects.contains(&Effect::Release(activation)));
    assert_eq!(machine.face().0, DriverSetup::Failed(SetupFailure::Other));
    requested(&mut machine);
}

#[test]
fn a_hung_read_frees_its_slot_at_its_bound() {
    let mut machine = launched(&[]);
    let read = one(reads_in(&machine.step(Event::Refresh)));
    assert_eq!(reads_in(&machine.step(Event::Refresh)), [] as [u64; 0]);
    let effects = machine.step(Event::Timer(Timer::ReadBound(read)));
    assert!(effects.contains(&Effect::Release(read)));
    assert_eq!(reads_in(&machine.step(Event::Refresh)).len(), 1);
}

#[test]
fn a_late_answer_of_a_read_past_its_bound_is_ignored() {
    let mut machine = launched(&[OFF]);
    let read = one(reads_in(&machine.step(Event::Refresh)));
    machine.step(Event::Timer(Timer::ReadBound(read)));
    assert_eq!(machine.step(found(read, &[ON])), []);
    assert_eq!(machine.read, Read::Entries(vec![OFF]));
}

#[test]
fn a_refresh_is_bounded_at_five_seconds() {
    let mut machine = launched(&[]);
    let read = machine.next_id + 1;
    assert_eq!(
        machine.step(Event::Refresh),
        [
            Effect::SubmitRead(read),
            Effect::After(Timer::ReadBound(read), Duration::from_secs(5))
        ]
    );
}

#[test]
fn every_answer_is_followed_by_a_read() {
    let mut machine = launched(&[]);
    let first = requested(&mut machine);
    let read = one(reads_in(&machine.step(Event::NeedsApproval { id: first })));
    // An answer while a read is in flight: the read follows that read's answer.
    assert_eq!(reads_in(&machine.step(completed(first))), [] as [u64; 0]);
    let read = one(reads_in(&machine.step(found(read, &[]))));
    // ... or its bound.
    let second = requested(&mut machine);
    assert_eq!(reads_in(&machine.step(failed(second, 9))), [] as [u64; 0]);
    assert_eq!(
        reads_in(&machine.step(Event::Timer(Timer::ReadBound(read)))).len(),
        1
    );
}

#[test]
fn a_reads_answer_submits_no_further_read() {
    let mut machine = launched(&[]);
    let read = one(reads_in(&machine.step(Event::Refresh)));
    assert_eq!(reads_in(&machine.step(found(read, &[]))), [] as [u64; 0]);
}

#[test]
fn unlisted_after_approved_rereads() {
    let mut machine = launched(&[ON]);
    assert_eq!(reads_in(&machine.step(Event::Listed(true))), [] as [u64; 0]);
    assert_eq!(reads_in(&machine.step(Event::Listed(false))).len(), 1);
}

#[test]
fn listed_none_to_false_does_not_reread() {
    let mut machine = launched(&[]);
    assert_eq!(
        reads_in(&machine.step(Event::Listed(false))),
        [] as [u64; 0]
    );
}

/// A copy switched on, listed, then switched off while Garim runs: the look
/// unlists it and the re-read finds no enabled entry. The episode.
fn switched_off_while_running() -> (Machine, u64) {
    let mut machine = launched(&[ON]);
    let (episode, read) = unlisted(&mut machine);
    machine.step(found(read, &[OFF]));
    (machine, episode)
}

#[test]
fn switched_off_while_running_is_awaiting_approval_not_restart() {
    let (mut machine, episode) = switched_off_while_running();
    machine.step(Event::Timer(Timer::Settle(episode)));
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
}

#[test]
fn an_episode_ends_when_no_enabled_entry_remains() {
    let (mut machine, episode) = switched_off_while_running();
    assert_eq!(machine.settle, Settle::Idle);
    machine.step(Event::Timer(Timer::Settle(episode)));
    assert_eq!(machine.settle, Settle::Idle);
}

#[test]
fn stale_entries_never_say_restart() {
    let mut machine = launched(&[ON]);
    let (episode, read) = unlisted(&mut machine);
    machine.step(failed(read, 1));
    machine.step(Event::Timer(Timer::Settle(episode)));
    assert_eq!(machine.face().0, DriverSetup::Unknown);
}

#[test]
fn a_fresh_read_after_the_episode_began_lets_settle_say_restart() {
    let mut machine = launched(&[ON]);
    let (episode, read) = unlisted(&mut machine);
    machine.step(found(read, &[ON]));
    machine.step(Event::Timer(Timer::Settle(episode)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_reread_during_an_episode_does_not_restart_the_settle_clock() {
    let mut machine = launched(&[ON]);
    let (episode, read) = unlisted(&mut machine);
    let mut effects = machine.step(failed(read, 1));
    let unlisting = machine.step(Event::Listed(false));
    let read = one(reads_in(&unlisting));
    effects.extend(unlisting);
    effects.extend(machine.step(found(read, &[ON])));
    let after_fresh = machine.step(Event::Listed(false));
    assert_eq!(reads_in(&after_fresh), [] as [u64; 0], "fresh: no read");
    effects.extend(after_fresh);
    assert_eq!(settles_in(&effects), [] as [u64; 0]);
    machine.step(Event::Timer(Timer::Settle(episode)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_new_episode_after_listed_restarts_the_settle_clock() {
    let mut machine = launched(&[ON]);
    let (first, read) = unlisted(&mut machine);
    machine.step(found(read, &[ON]));
    let (second, read) = unlisted(&mut machine);
    assert_eq!(second, first + 1);
    machine.step(found(read, &[ON]));
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    machine.step(Event::Timer(Timer::Settle(second)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_stale_settle_timer_is_ignored() {
    let mut machine = launched(&[ON]);
    let (first, read) = unlisted(&mut machine);
    machine.step(found(read, &[ON]));
    let (_, read) = unlisted(&mut machine);
    machine.step(found(read, &[ON]));
    machine.step(Event::Timer(Timer::Settle(first)));
    assert_eq!(machine.face().0, DriverSetup::Unknown);
}

#[test]
fn a_second_request_while_one_is_in_flight_submits_nothing() {
    let mut machine = launched(&[]);
    requested(&mut machine);
    assert_eq!(
        activations_in(&machine.step(Event::Request)),
        [] as [u64; 0]
    );
}

#[test]
fn request_before_the_step_ended_or_outside_a_bundle_submits_nothing() {
    let (mut machine, _) = started();
    assert_eq!(machine.step(Event::Request), []);
    let mut outside = Machine::new(Bounds::PRODUCT);
    outside.step(Event::Start { installed: false });
    assert_eq!(outside.step(Event::Request), []);
}

#[test]
fn refresh_never_submits_an_activation() {
    let (mut machine, read) = started();
    let mut effects = machine.step(Event::Refresh);
    machine.step(found(read, &[]));
    effects.extend(machine.step(Event::Refresh));
    assert_eq!(activations_in(&effects), [] as [u64; 0]);
}

#[test]
fn refresh_submits_no_second_read_while_one_is_alive() {
    let mut machine = launched(&[]);
    assert_eq!(reads_in(&machine.step(Event::Refresh)).len(), 1);
    assert_eq!(machine.step(Event::Refresh), []);
}

#[test]
fn a_refresh_keeps_the_last_value_while_in_flight() {
    let mut machine = launched(&[OFF]);
    machine.step(Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
    machine.step(Event::Refresh);
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
}

#[test]
fn a_failed_refresh_keeps_the_last_entries() {
    let mut machine = launched(&[OFF]);
    let read = one(reads_in(&machine.step(Event::Refresh)));
    machine.step(failed(read, 1));
    assert_eq!(machine.read, Read::Entries(vec![OFF]));
    let read = one(reads_in(&machine.step(Event::Refresh)));
    machine.step(Event::NotSubmitted { id: read });
    assert_eq!(machine.read, Read::Entries(vec![OFF]));
}

// --- the driver -------------------------------------------------------------

const HOUR: Duration = Duration::from_secs(3600);

/// Bounds no test reaches: every timer stays pending for the test's life,
/// and the launch-step limit does not pass.
const NEVER: Bounds = Bounds {
    read: HOUR,
    cap: HOUR,
    settle: HOUR,
    wait: HOUR,
};

/// A `System` that records each submit and never answers. Its `InFlight`
/// carries no request: nothing is made or submitted.
struct Fake {
    submits: Arc<Mutex<Vec<(Kind, u64)>>>,
    refuses: bool,
}

impl Fake {
    fn record(&self, reply: Reply) -> Option<InFlight> {
        lock(&self.submits).push((reply.kind, reply.id));
        (!self.refuses).then(|| InFlight::new(reply.id, None, Delegate::new(reply)))
    }
}

impl System for Fake {
    fn submit_read(&self, _: &DispatchQueue, reply: Reply) -> Option<InFlight> {
        self.record(reply)
    }

    fn submit_activation(&self, _: &DispatchQueue, reply: Reply) -> Option<InFlight> {
        self.record(reply)
    }
}

type Submits = Arc<Mutex<Vec<(Kind, u64)>>>;

fn fake(refuses: bool) -> (Box<Fake>, Submits) {
    let submits = Submits::default();
    let system = Box::new(Fake {
        submits: Arc::clone(&submits),
        refuses,
    });
    (system, submits)
}

/// A driver over the fake whose `Start` has run.
fn driver_with(bounds: Bounds, refuses: bool) -> (Driver, Submits) {
    let (system, submits) = fake(refuses);
    let driver = Driver::new(system, bounds, || true);
    barrier(&driver);
    (driver, submits)
}

/// Every block queued so far has run.
fn barrier(driver: &Driver) {
    driver.shared.queue.exec_sync(|| ());
}

/// `event` stepped on the queue, as a delegate's or a timer's block does.
fn send(driver: &Driver, event: Event) {
    let shared = &driver.shared;
    shared.queue.exec_sync(|| shared.handle(event));
}

fn counted_wakes(driver: &Driver) -> Arc<AtomicUsize> {
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wakes);
    driver.set_wake(Arc::new(move || {
        counted.fetch_add(1, Ordering::Relaxed);
    }));
    wakes
}

#[test]
fn wake_is_called_once_per_change_of_the_value() {
    let (driver, submits) = driver_with(NEVER, false);
    let wakes = counted_wakes(&driver);
    send(&driver, found(1, &[]));
    assert_eq!(wakes.load(Ordering::Relaxed), 0, "still Unknown");
    send(&driver, Event::Listed(false));
    assert_eq!(driver.state(), DriverSetup::NotRequested);
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    send(&driver, Event::Listed(false));
    send(&driver, Event::Refresh);
    assert_eq!(wakes.load(Ordering::Relaxed), 1, "nothing changed");
    driver.request();
    barrier(&driver);
    let activation = lock(&submits).last().map_or(0, |&(_, id)| id);
    send(&driver, Event::NeedsApproval { id: activation });
    assert_eq!(driver.state(), DriverSetup::AwaitingApproval);
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
}

#[test]
fn wake_is_called_when_only_camera_listed_changes() {
    let (driver, _) = driver_with(NEVER, false);
    let wakes = counted_wakes(&driver);
    send(&driver, Event::Listed(false));
    assert_eq!(driver.state(), DriverSetup::Unknown);
    assert_eq!(driver.camera_listed(), Some(false));
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
}

#[test]
fn wait_launch_step_returns_true_once_the_step_has_ended() {
    let (driver, _) = driver_with(NEVER, false);
    assert!(!driver.launch_step_ended());
    send(&driver, found(1, &[]));
    assert!(driver.launch_step_ended());
    assert!(driver.wait_launch_step());
}

#[test]
fn wait_launch_step_returns_false_when_the_step_never_ends() {
    let bounds = Bounds {
        wait: Duration::from_millis(10),
        ..NEVER
    };
    let (driver, _) = driver_with(bounds, false);
    assert!(!driver.wait_launch_step());
}

#[test]
fn a_timer_that_cannot_be_scheduled_is_stepped_at_once() {
    let (system, submits) = fake(false);
    let driver = Driver::with_schedule(system, NEVER, || true, |_, _, _| false);
    barrier(&driver);
    assert!(driver.launch_step_ended());
    assert_eq!(*lock(&submits), [(Kind::Read, 1)]);
    assert_eq!(lock(&driver.shared.machine).read, Read::Failed);
}

#[test]
fn a_submit_that_returns_none_frees_the_slot() {
    let (driver, submits) = driver_with(NEVER, true);
    assert!(
        driver.launch_step_ended(),
        "the launch read was not submitted"
    );
    driver.refresh();
    barrier(&driver);
    driver.refresh();
    barrier(&driver);
    assert_eq!(
        *lock(&submits),
        [(Kind::Read, 1), (Kind::Read, 2), (Kind::Read, 3)]
    );
    assert!(lock(&driver.shared.in_flight).is_empty());
}

#[test]
fn the_launch_step_makes_no_device_call() {
    let (driver, submits) = driver_with(NEVER, false);
    send(&driver, found(1, &[ON]));
    send(&driver, completed(2));
    barrier(&driver);
    assert!(driver.launch_step_ended());
    assert_eq!(
        *lock(&submits),
        [(Kind::Read, 1), (Kind::Activation, 2), (Kind::Read, 3)]
    );
    assert_eq!(driver.camera_listed(), None);
    assert!(
        !lock(&driver.shared.seen)
            .iter()
            .any(|e| matches!(e, Event::Listed(_)))
    );
}

// --- the delegate -----------------------------------------------------------

define_class!(
    // SAFETY: `NSObject` has no subclassing requirement; the class adds no
    // `Drop`; its ivars are two `String`s.
    #[unsafe(super(NSObject))]
    #[thread_kind = AllocAnyThread]
    #[name = "GarimTestSetupProperties"]
    #[ivars = (String, String)]
    struct Versions;

    // The two getters of `OSSystemExtensionProperties` the replacement
    // callback reads, so a test can ask it without the framework's objects,
    // whose getters could not be relied on outside a callback.
    impl Versions {
        #[unsafe(method_id(bundleVersion))]
        fn bundle_version(&self) -> Retained<NSString> {
            NSString::from_str(&self.ivars().0)
        }

        #[unsafe(method_id(bundleShortVersion))]
        fn bundle_short_version(&self) -> Retained<NSString> {
            NSString::from_str(&self.ivars().1)
        }
    }
);

impl Versions {
    fn new(version: &str, short: &str) -> Retained<Versions> {
        let allocated = Versions::alloc().set_ivars((version.to_owned(), short.to_owned()));
        // SAFETY: the ivars are set before `NSObject`'s designated
        // initialiser runs, which `define_class!` requires.
        unsafe { msg_send![super(allocated), init] }
    }
}

#[test]
fn the_delegate_routes_each_method_to_its_fact() {
    let (driver, _) = driver_with(NEVER, false);
    let weak = Arc::downgrade(&driver.shared);
    let activation = Delegate::new(Reply::new(weak.clone(), 7, Kind::Activation));
    let read = Delegate::new(Reply::new(weak, 8, Kind::Read));
    // Plain objects stand in for the request and, through the two getters
    // the callback reads, for the properties: no object of the framework is
    // made, so nothing can reach the system daemon.
    let request = NSObject::new();
    let old = Versions::new("12", "0.1.0");
    let new = Versions::new("13", "0.1.0");
    // SAFETY: the extern static is set when the framework loads, and the
    // framework is linked.
    let domain = unsafe { OSSystemExtensionErrorDomain };
    let invalid = NSError::new(3, domain);
    let cancelled = NSError::new(11, domain);
    let foreign = NSError::new(3, &NSString::from_str("me.netwalk.garim.test"));
    let empty = NSArray::<OSSystemExtensionProperties>::new();
    // SAFETY: each selector is one the class defines, with the argument and
    // return types its method declares. Two arguments are stand-ins, which
    // is sound only because of what the methods do with them: no delegate
    // method uses its request argument at all, so an `NSObject` serves;
    // and `replacing` sends only `bundleVersion` and `bundleShortVersion`
    // to the two properties objects, which `Versions` answers with the same
    // types (`NSString`, non-null). Everything else `replacing` does is in
    // `judge_replacement`, which takes plain strings.
    let (replace, cancel) = unsafe {
        let _: () = msg_send![&*activation, requestNeedsUserApproval: &*request];
        let _: () = msg_send![&*activation, request: &*request, didFinishWithResult: OSSystemExtensionRequestResult::Completed];
        let _: () = msg_send![&*activation, request: &*request, didFinishWithResult: OSSystemExtensionRequestResult::WillCompleteAfterReboot];
        let _: () = msg_send![&*activation, request: &*request, didFinishWithResult: OSSystemExtensionRequestResult(5)];
        let _: () = msg_send![&*activation, request: &*request, didFailWithError: &*invalid];
        let _: () = msg_send![&*activation, request: &*request, didFailWithError: &*foreign];
        // Facts that cannot belong to their request are dropped.
        let _: () = msg_send![&*read, requestNeedsUserApproval: &*request];
        let _: () = msg_send![&*activation, request: &*request, foundProperties: &*empty];
        let _: () = msg_send![&*read, request: &*request, foundProperties: &*empty];
        let replace: OSSystemExtensionReplacementAction = msg_send![&*activation, request: &*request, actionForReplacingExtension: &*old, withExtension: &*new];
        let cancel: OSSystemExtensionReplacementAction = msg_send![&*activation, request: &*request, actionForReplacingExtension: &*old, withExtension: &*old];
        let _: () = msg_send![&*activation, request: &*request, didFailWithError: &*cancelled];
        (replace, cancel)
    };
    assert_eq!(replace, OSSystemExtensionReplacementAction::Replace);
    assert_eq!(cancel, OSSystemExtensionReplacementAction::Cancel);
    barrier(&driver);
    let failed = |id, code, sysext_domain, cancelled_by_us| Event::Failed {
        id,
        code,
        sysext_domain,
        cancelled_by_us,
    };
    let finished = |result| Event::Finished { id: 7, result };
    assert_eq!(
        lock(&driver.shared.seen)[1..],
        [
            Event::NeedsApproval { id: 7 },
            finished(Finish::Completed),
            finished(Finish::AfterReboot),
            finished(Finish::Unknown(5)),
            failed(7, 3, true, false),
            failed(7, 3, false, false),
            Event::Found {
                id: 8,
                entries: vec![]
            },
            Event::ReplacementCancelled { id: 7 },
            failed(7, 11, true, true),
        ]
    );
}

#[test]
fn the_replacement_is_judged_from_the_kind_and_the_four_strings() {
    let same = ("12", "0.1.0");
    let other = ("13", "0.1.0");
    let replace = Judged {
        action: Replacement::Replace,
        mark_cancelled: false,
        fact: None,
    };
    assert_eq!(
        judge_replacement(Kind::Activation, 7, same, same),
        Judged {
            action: Replacement::Cancel,
            mark_cancelled: true,
            fact: Some(Event::ReplacementCancelled { id: 7 }),
        }
    );
    assert_eq!(judge_replacement(Kind::Activation, 7, same, other), replace);
    assert_eq!(judge_replacement(Kind::Read, 8, same, same), replace);
    assert_eq!(judge_replacement(Kind::Read, 8, same, other), replace);
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirement; the class adds no
    // `Drop` and no ivars.
    #[unsafe(super(NSObject))]
    #[thread_kind = AllocAnyThread]
    #[name = "GarimTestSetupNoVersions"]
    struct NoVersions;

    // Answers the version getters with nil, which the bindings declare
    // non-null: the read panics in Rust, inside the delegate's guard.
    impl NoVersions {
        #[unsafe(method_id(bundleVersion))]
        fn bundle_version(&self) -> Option<Retained<NSString>> {
            None
        }

        #[unsafe(method_id(bundleShortVersion))]
        fn bundle_short_version(&self) -> Option<Retained<NSString>> {
            None
        }
    }
);

#[test]
fn replacing_on_a_read_or_in_a_panicking_body_answers_replace() {
    let (driver, _) = driver_with(NEVER, false);
    let weak = Arc::downgrade(&driver.shared);
    let activation = Delegate::new(Reply::new(weak.clone(), 7, Kind::Activation));
    let read = Delegate::new(Reply::new(weak, 8, Kind::Read));
    let request = NSObject::new();
    let same = Versions::new("12", "0.1.0");
    let nil = NoVersions::alloc().set_ivars(());
    // SAFETY: the ivars (none) are set before `NSObject`'s designated
    // initialiser runs, which `define_class!` requires.
    let nil: Retained<NoVersions> = unsafe { msg_send![super(nil), init] };
    // SAFETY: as in `the_delegate_routes_each_method_to_its_fact`; here the
    // properties are `Versions` or `NoVersions`, which define the two
    // getters with the same selectors and object return type.
    let (for_read, panicked) = unsafe {
        let for_read: OSSystemExtensionReplacementAction = msg_send![&*read, request: &*request, actionForReplacingExtension: &*same, withExtension: &*same];
        let panicked: OSSystemExtensionReplacementAction = msg_send![&*activation, request: &*request, actionForReplacingExtension: &*nil, withExtension: &*nil];
        (for_read, panicked)
    };
    assert_eq!(for_read, OSSystemExtensionReplacementAction::Replace);
    assert_eq!(panicked, OSSystemExtensionReplacementAction::Replace);
    barrier(&driver);
    assert_eq!(
        lock(&driver.shared.seen).len(),
        1,
        "only Start: no fact queued"
    );
    assert!(!activation.ivars().cancelled.load(Ordering::Acquire));
    assert!(!read.ivars().cancelled.load(Ordering::Acquire));
}

#[test]
fn every_face_survives_its_encoding() {
    use SetupFailure::{BlockedByPolicy, InvalidBundle, NotInstalledBundle, Other};
    for value in [
        DriverSetup::NotApplicable,
        DriverSetup::Unknown,
        DriverSetup::NotRequested,
        DriverSetup::AwaitingApproval,
        DriverSetup::Approved,
        DriverSetup::ApprovedNotVisible,
        DriverSetup::AfterRestart,
        DriverSetup::Failed(NotInstalledBundle),
        DriverSetup::Failed(BlockedByPolicy),
        DriverSetup::Failed(InvalidBundle),
        DriverSetup::Failed(Other),
    ] {
        assert_eq!(decode(encode(value)), value);
    }
    for listed in [None, Some(false), Some(true)] {
        assert_eq!(decode_listed(encode_listed(listed)), listed);
    }
}

fn in_flight_ids(driver: &Driver) -> Vec<u64> {
    lock(&driver.shared.in_flight)
        .iter()
        .map(|f| f.id)
        .collect()
}

#[test]
fn an_answer_releases_its_request() {
    let (driver, _) = driver_with(NEVER, false);
    assert_eq!(in_flight_ids(&driver), [1]);
    send(&driver, found(1, &[ON]));
    assert_eq!(in_flight_ids(&driver), [2], "the read's slot is released");
    send(&driver, completed(2));
    assert_eq!(in_flight_ids(&driver), [3], "the activation's slot too");
    send(&driver, found(3, &[ON]));
    assert_eq!(in_flight_ids(&driver), [] as [u64; 0]);
}

#[test]
fn follow_turns_each_look_into_listed() {
    use super::super::reader_watch::{Follow, Shared as WatchShared};
    use super::super::tests::{alive, following, look};
    use crate::camera::{ReaderCount, Signals};

    let device = alive(true);
    let for_follow = Arc::clone(&device);
    let follow: Follow = Arc::new(move |signals: &Signals| {
        Ok(Some(following(signals, ReaderCount::Known(0), &for_follow)))
    });
    // Built without `start`, so no look and no tick runs but the test's.
    let watch = Supervisor {
        shared: Arc::new(WatchShared::new(follow)),
    };
    let (driver, _) = driver_with(NEVER, false);
    driver.follow(&watch);
    look(&watch);
    barrier(&driver);
    assert_eq!(driver.camera_listed(), Some(true));
    device.store(false, Ordering::Release);
    look(&watch);
    barrier(&driver);
    assert_eq!(driver.camera_listed(), Some(false));
    let gone = Arc::downgrade(&driver.shared);
    drop(driver);
    assert!(gone.upgrade().is_none(), "the hook holds the driver weakly");
    look(&watch);
}

#[test]
fn wait_launch_step_is_woken_when_the_step_ends() {
    let bounds = Bounds {
        wait: Duration::from_secs(10),
        ..NEVER
    };
    let (driver, _) = driver_with(bounds, false);
    // The second bounded real wait of the suite: `recv_timeout`'s 2 s. With
    // a correct `notify_all` the waiter answers as soon as the step ends,
    // so nothing races the bound; without it the waiter sleeps its full
    // 10 s and the receive times out. If the waiter starts only after the
    // step has ended, it answers at once either way: the test then passes
    // without exercising the wake-up, but never fails wrongly.
    std::thread::scope(|scope| {
        let (sender, answer) = mpsc::channel();
        let waiting = &driver;
        scope.spawn(move || sender.send(waiting.wait_launch_step()));
        send(&driver, found(1, &[]));
        assert_eq!(answer.recv_timeout(Duration::from_secs(2)), Ok(true));
    });
}

#[test]
fn a_panicking_wake_does_not_end_the_process() {
    let (driver, _) = driver_with(NEVER, false);
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    driver.set_wake(Arc::new(move || {
        assert!(
            counted.fetch_add(1, Ordering::Relaxed) > 0,
            "the first wake panics"
        );
    }));
    send(&driver, Event::Listed(false));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(driver.camera_listed(), Some(false));
    send(&driver, found(1, &[]));
    assert_eq!(driver.state(), DriverSetup::NotRequested);
    assert_eq!(calls.load(Ordering::Relaxed), 2, "the next change wakes");
}

/// A `System` whose submits panic, as a fault inside a step would.
struct Panicking;

impl System for Panicking {
    fn submit_read(&self, _: &DispatchQueue, _: Reply) -> Option<InFlight> {
        panic!("a submit that panics");
    }

    fn submit_activation(&self, _: &DispatchQueue, _: Reply) -> Option<InFlight> {
        panic!("a submit that panics");
    }
}

#[test]
fn a_launch_step_that_panicked_ends_at_the_limit() {
    // The launch read's submit panics: the step's own flag never comes.
    // Only the launch-step limit ends it, never the panic itself, which
    // may come while the system's answer is still to come.
    let limit_passed = Bounds {
        wait: Duration::ZERO,
        ..NEVER
    };
    let at_once = Driver::new(Box::new(Panicking), limit_passed, || true);
    let within = Driver::new(Box::new(Panicking), NEVER, || true);
    barrier(&at_once);
    barrier(&within);
    assert!(at_once.launch_step_ended(), "the limit has passed");
    assert!(!at_once.wait_launch_step(), "the step itself did not end");
    assert!(!within.launch_step_ended(), "within the limit");
}

/// Held by the test that holds the setup queue up; `held_installed` waits
/// for it, as a bundle check stuck in a system call would.
static HELD: Mutex<()> = Mutex::new(());

fn held_installed() -> bool {
    drop(lock(&HELD));
    true
}

#[test]
fn a_launch_step_held_up_on_its_queue_ends_at_the_limit() {
    let held = lock(&HELD);
    let (system, _) = fake(false);
    let limit_passed = Bounds {
        wait: Duration::ZERO,
        ..NEVER
    };
    let at_once = Driver::new(system, limit_passed, held_installed);
    let (system, _) = fake(false);
    let within = Driver::new(system, NEVER, held_installed);
    assert!(at_once.launch_step_ended(), "the limit has passed");
    assert!(
        !at_once.wait_launch_step(),
        "its return says whether the step itself ended"
    );
    assert!(!within.launch_step_ended(), "held, and within the limit");
    drop(held);
    barrier(&at_once);
    barrier(&within);
}
