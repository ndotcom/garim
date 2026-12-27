// SPDX-License-Identifier: GPL-3.0-or-later
//! The setup driver without the system: the pure functions, the machine with
//! timers as events, and the shell over a fake `System`. No test constructs
//! `Apple`, submits anything, opens a camera or sleeps, and no test reads the
//! clock itself (the driver's shell does, for its launch-step limit). The
//! bounded real waits are: the 10 ms condition-variable timeout of
//! `wait_launch_step_returns_false_when_the_step_never_ends`; the 2 s
//! `recv_timeout` of `wait_launch_step_is_woken_when_the_step_ends`; and
//! the channel waits of the `Blocking` and `HeldActivation` systems and of
//! `hold_queue` (`HOLD`, 300 ms), which a passing run ends as soon as the
//! other side sends.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;

use objc2_foundation::NSError;

use super::*;

/// The bundled extension's versions in these tests.
const OURS: VersionPair = VersionPair {
    bundle: Cow::Borrowed("13"),
    short: Cow::Borrowed("0.1.0"),
};

const ON: Entry = Entry {
    enabled: true,
    awaiting: false,
    uninstalling: false,
    versions: Some(OURS),
};
const OFF: Entry = Entry {
    enabled: false,
    awaiting: false,
    uninstalling: false,
    versions: Some(OURS),
};
const GOING: Entry = Entry {
    enabled: true,
    awaiting: false,
    uninstalling: true,
    versions: Some(OURS),
};

/// An older build of the extension than the bundled one.
const OLD: VersionPair = VersionPair {
    bundle: Cow::Borrowed("12"),
    short: Cow::Borrowed("0.1.0"),
};
const OLD_ON: Entry = Entry {
    enabled: true,
    awaiting: false,
    uninstalling: false,
    versions: Some(OLD),
};
const OLD_GOING: Entry = Entry {
    enabled: true,
    awaiting: false,
    uninstalling: true,
    versions: Some(OLD),
};
const OLD_AWAITING: Entry = Entry {
    enabled: false,
    awaiting: true,
    uninstalling: false,
    versions: Some(OLD),
};
/// Our bundle version with another short string.
const OTHER_SHORT: Entry = Entry {
    enabled: true,
    awaiting: false,
    uninstalling: false,
    versions: Some(VersionPair {
        bundle: Cow::Borrowed("13"),
        short: Cow::Borrowed("0.2.0"),
    }),
};
/// Our short string with another bundle version.
const OTHER_BUNDLE: Entry = Entry {
    enabled: true,
    awaiting: false,
    uninstalling: false,
    versions: Some(VersionPair {
        bundle: Cow::Borrowed("14"),
        short: Cow::Borrowed("0.1.0"),
    }),
};
/// A switched-on copy whose version strings the system gave as nil.
const UNKNOWN_ON: Entry = Entry {
    enabled: true,
    awaiting: false,
    uninstalling: false,
    versions: None,
};

/// What the shell finds at start in an installed bundle whose versions
/// could be read.
fn installed() -> Here {
    Here {
        installed: true,
        ours: Some(OURS),
    }
}

fn not_installed() -> Here {
    Here {
        installed: false,
        ours: None,
    }
}

// --- fold -------------------------------------------------------------------

fn inputs(read: &Read) -> Inputs<'_> {
    Inputs {
        launch_ended: true,
        listed: Some(false),
        answer: None,
        read,
        installed: true,
        settled: false,
        finding: false,
        unreadable: false,
        in_place: read.switched_on(),
    }
}

/// `fold(i)`, after checking that the same inputs before the watch's first
/// look fold as an unlisted camera does: after the launch step, "listed"
/// counts only when it is `Some(true)`.
fn folded(i: Inputs<'_>) -> DriverSetup {
    let unlooked = Inputs {
        listed: None,
        answer: i.answer,
        read: i.read,
        ..i
    };
    let unlisted = Inputs {
        listed: Some(false),
        answer: i.answer,
        read: i.read,
        ..i
    };
    assert_eq!(fold(&unlooked), fold(&unlisted));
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
                for (installed, settled, flags) in [(true, true, true), (false, false, false)] {
                    let i = Inputs {
                        launch_ended: false,
                        listed,
                        answer,
                        read: &read,
                        installed,
                        settled,
                        finding: flags,
                        unreadable: flags,
                        in_place: flags,
                    };
                    assert_eq!(fold(&i), DriverSetup::Unknown);
                }
            }
        }
    }
}

#[test]
fn the_fold_names_each_state_with_listed_unknown() {
    let unlooked = |read, answer, installed| Inputs {
        listed: None,
        answer,
        installed,
        ..inputs(read)
    };
    let off = Read::Entries(vec![OFF]);
    let none = Read::Entries(vec![]);
    let on = Read::Entries(vec![ON]);
    // Rows 9 to 11.
    assert_eq!(
        fold(&unlooked(&off, None, true)),
        DriverSetup::AwaitingApproval
    );
    assert_eq!(
        fold(&unlooked(&Read::Failed, None, false)),
        DriverSetup::Failed(SetupFailure::NotInstalledBundle)
    );
    assert_eq!(
        fold(&unlooked(&none, None, true)),
        DriverSetup::NotRequested
    );
    // Rows 2 to 4.
    let answered = |answer| fold(&unlooked(&on, Some(answer), true));
    assert_eq!(
        answered(Answer::NeedsApproval),
        DriverSetup::AwaitingApproval
    );
    assert_eq!(answered(Answer::AfterRestart), DriverSetup::AfterRestart);
    assert_eq!(
        answered(Answer::Failed(SetupFailure::InvalidBundle)),
        DriverSetup::Failed(SetupFailure::InvalidBundle)
    );
    // Rows 6 and 7: a copy found on; finding, or not yet looked.
    let finding = Inputs {
        finding: true,
        ..unlooked(&on, None, true)
    };
    assert_eq!(fold(&finding), DriverSetup::Finding);
    assert_eq!(fold(&unlooked(&on, None, true)), DriverSetup::Unknown);
    // Row 8.
    let unreadable = Inputs {
        unreadable: true,
        ..unlooked(&Read::Failed, None, true)
    };
    assert_eq!(
        fold(&unreadable),
        DriverSetup::Failed(SetupFailure::StateUnreadable)
    );
    assert_eq!(
        fold(&unlooked(&Read::Failed, None, true)),
        DriverSetup::Unknown
    );
}

#[test]
fn finding_outranks_a_switched_on_read_and_yields_to_a_listed_camera() {
    let on = Read::Entries(vec![ON]);
    let finding = Inputs {
        finding: true,
        settled: true,
        ..inputs(&on)
    };
    assert_eq!(folded(finding), DriverSetup::Finding);
    let listed = Inputs {
        finding: true,
        listed: Some(true),
        ..inputs(&on)
    };
    assert_eq!(folded(listed), DriverSetup::Approved);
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
fn a_failed_read_in_an_installed_bundle_is_unknown_until_it_is_unreadable() {
    let read = Read::Failed;
    assert_eq!(folded(inputs(&read)), DriverSetup::Unknown);
    let unreadable = Inputs {
        unreadable: true,
        ..inputs(&read)
    };
    assert_eq!(
        folded(unreadable),
        DriverSetup::Failed(SetupFailure::StateUnreadable)
    );
    let listed = Inputs {
        unreadable: true,
        listed: Some(true),
        ..inputs(&read)
    };
    assert_eq!(folded(listed), DriverSetup::Approved);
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
            launch_decision(&Read::Entries(entries), true),
            Launch::Skip(Skip::NoSwitchedOnCopy)
        );
    }
}

#[test]
fn a_failed_or_pending_read_never_submits() {
    for read in [Read::Failed, Read::Pending] {
        assert_eq!(launch_decision(&read, true), Launch::Skip(Skip::ReadFailed));
    }
}

#[test]
fn a_switched_on_copy_submits() {
    for entries in [vec![ON], vec![GOING, ON], vec![OFF, ON]] {
        assert_eq!(
            launch_decision(&Read::Entries(entries), true),
            Launch::Submit
        );
    }
}

/// A start without a window (a camera reader's, ADR-0012 item 2) never
/// submits at launch; its other answers are the window start's.
#[test]
fn a_start_without_a_window_never_submits_at_launch() {
    for entries in [vec![ON], vec![OLD_ON], vec![GOING, ON], vec![OFF, ON]] {
        assert_eq!(
            launch_decision(&Read::Entries(entries), false),
            Launch::Skip(Skip::ReadingOnly)
        );
    }
    assert_eq!(
        launch_decision(&Read::Entries(vec![OFF]), false),
        Launch::Skip(Skip::NoSwitchedOnCopy)
    );
    assert_eq!(
        launch_decision(&Read::Failed, false),
        Launch::Skip(Skip::ReadFailed)
    );
}

// --- the start agent's rule -------------------------------------------------

#[test]
fn agent_step_registers_only_when_no_registration_is_known() {
    for status in [3, 0] {
        assert_eq!(agent_step(status), AgentStep::Register, "status {status}");
    }
    for status in [1, 2, -1, 7] {
        assert_eq!(agent_step(status), AgentStep::Leave, "status {status}");
    }
}

/// `ensure_agent` over scripted status reads; the reads made and the
/// registrations made, with the outcome.
fn ensured(statuses: &[isize], answer: Result<(), isize>) -> (AgentOutcome, usize, usize) {
    let mut reads = 0;
    let mut registrations = 0;
    let outcome = ensure_agent(
        || {
            let status = statuses[reads.min(statuses.len() - 1)];
            reads += 1;
            status
        },
        || {
            registrations += 1;
            answer
        },
    );
    (outcome, reads, registrations)
}

#[test]
fn an_enabled_agent_is_never_registered() {
    assert_eq!(ensured(&[1], Ok(())), (AgentOutcome::Left(1), 1, 0));
}

#[test]
fn a_switched_off_agent_is_never_registered() {
    assert_eq!(ensured(&[2], Ok(())), (AgentOutcome::Left(2), 1, 0));
}

#[test]
fn an_unknown_status_is_never_registered() {
    for status in [-1, 7] {
        assert_eq!(
            ensured(&[status], Ok(())),
            (AgentOutcome::Left(status), 1, 0)
        );
    }
}

#[test]
fn a_registration_is_one_call_followed_by_one_more_status_read() {
    assert_eq!(
        ensured(&[3, 1], Ok(())),
        (AgentOutcome::Registered { status_after: 1 }, 2, 1)
    );
}

#[test]
fn an_error_is_not_tried_again_and_the_status_is_still_read() {
    assert_eq!(
        ensured(&[3, 1], Err(5)),
        (
            AgentOutcome::Answered {
                code: 5,
                status_after: 1
            },
            2,
            1
        )
    );
}

#[test]
fn a_registration_that_leaves_the_status_unregistered_reports_it() {
    assert_eq!(
        ensured(&[0, 3], Ok(())),
        (AgentOutcome::Registered { status_after: 3 }, 2, 1)
    );
}

// --- when the machine asks for the start agent ------------------------------

/// A machine that counts `Effect::EnsureStartAgent` over every step it is
/// given, its `Start` included.
struct Asking {
    machine: Machine,
    asks: usize,
}

impl Asking {
    /// Started from `here`; the launch read's id, if one was submitted.
    fn started(window_start: bool, here: Here) -> (Asking, Option<u64>) {
        let mut asking = Asking {
            machine: Machine::new(Bounds::PRODUCT, window_start),
            asks: 0,
        };
        let read = reads_in(&asking.step(Event::Start(here))).first().copied();
        (asking, read)
    }

    /// The launch read's id of an installed window start.
    fn installed() -> (Asking, u64) {
        let (asking, read) = Asking::started(true, installed());
        (asking, read.unwrap_or_default())
    }

    fn step(&mut self, event: Event) -> Vec<Effect> {
        let effects = self.machine.step(event);
        self.asks += asks_in(&effects);
        effects
    }

    /// A refresh's read, answered with `entries`.
    fn reread(&mut self, entries: &[Entry]) {
        let read = one(reads_in(&self.step(Event::Refresh)));
        self.step(found(read, entries));
    }
}

fn asks_in(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|e| **e == Effect::EnsureStartAgent)
        .count()
}

#[test]
fn the_agent_is_asked_for_once_when_the_copy_is_on_and_the_user_opened_the_window() {
    // The read first: the effect comes with the user's opening.
    let (mut asking, read) = Asking::installed();
    assert_eq!(asks_in(&asking.step(found(read, &[ON]))), 0);
    assert_eq!(asks_in(&asking.step(Event::UserOpened)), 1);
    asking.reread(&[ON]);
    asking.step(Event::UserOpened);
    asking.reread(&[ON]);
    assert_eq!(asking.asks, 1, "the read first");
    // The opening first: the effect comes with the read.
    let (mut asking, read) = Asking::installed();
    assert_eq!(asks_in(&asking.step(Event::UserOpened)), 0);
    assert_eq!(asks_in(&asking.step(found(read, &[ON]))), 1);
    asking.step(Event::UserOpened);
    asking.reread(&[ON]);
    asking.step(Event::UserOpened);
    assert_eq!(asking.asks, 1, "the opening first");
}

/// The start an unattended install makes: its window is never opened by
/// the user.
#[test]
fn a_window_the_user_never_opened_asks_for_nothing() {
    let (mut asking, read) = Asking::installed();
    let activation = one(activations_in(&asking.step(found(read, &[ON]))));
    let reread = one(reads_in(&asking.step(completed(activation))));
    asking.step(found(reread, &[ON]));
    asking.reread(&[ON]);
    asking.step(Event::Listed(true));
    assert_eq!(asking.asks, 0);
}

#[test]
fn the_user_opening_with_the_launch_read_still_pending_asks_for_nothing_until_it_answers() {
    let (mut asking, read) = Asking::installed();
    asking.step(Event::UserOpened);
    asking.step(Event::Listed(true));
    asking.step(Event::Refresh);
    assert_eq!(asking.asks, 0, "the launch read has not answered");
    assert_eq!(asks_in(&asking.step(found(read, &[ON]))), 1);
    assert_eq!(asking.asks, 1);
}

#[test]
fn a_read_with_no_switched_on_copy_asks_for_nothing() {
    for entries in [vec![], vec![OFF], vec![OLD_AWAITING]] {
        let (mut asking, read) = Asking::installed();
        asking.step(Event::UserOpened);
        asking.step(found(read, &entries));
        asking.reread(&entries);
        asking.step(Event::UserOpened);
        assert_eq!(asking.asks, 0, "{entries:?}");
    }
}

#[test]
fn a_failed_read_asks_for_nothing() {
    let (mut asking, read) = Asking::installed();
    asking.step(Event::UserOpened);
    asking.step(failed(read, 1));
    asking.step(Event::UserOpened);
    let (mut asking_bound, read) = Asking::installed();
    asking_bound.step(Event::UserOpened);
    asking_bound.step(Event::Timer(Timer::ReadBound(read)));
    assert_eq!((asking.asks, asking_bound.asks), (0, 0));
}

#[test]
fn a_failed_launch_read_then_a_read_with_the_copy_on_asks_once() {
    let (mut asking, read) = Asking::installed();
    asking.step(Event::UserOpened);
    asking.step(failed(read, 1));
    assert_eq!(asking.asks, 0);
    asking.reread(&[ON]);
    asking.reread(&[ON]);
    asking.step(Event::UserOpened);
    assert_eq!(asking.asks, 1);
}

#[test]
fn an_enabled_copy_being_uninstalled_asks_for_nothing() {
    for entries in [vec![GOING], vec![OLD_GOING], vec![GOING, OFF]] {
        let (mut asking, read) = Asking::installed();
        asking.step(Event::UserOpened);
        asking.step(found(read, &entries));
        asking.reread(&entries);
        assert_eq!(asking.asks, 0, "{entries:?}");
    }
}

/// The agent belongs to the host bundle, so the old copy that is still
/// switched on while its replacement is in flight counts.
#[test]
fn a_replacement_in_flight_with_the_old_copy_on_asks_once() {
    let (mut asking, read) = Asking::installed();
    asking.step(Event::UserOpened);
    let effects = asking.step(found(read, &[OLD_ON]));
    let activation = one(activations_in(&effects));
    assert_eq!(asks_in(&effects), 1);
    asking.step(Event::Replacing { id: activation });
    asking.reread(&[OLD_ON, OLD_AWAITING]);
    asking.step(Event::UserOpened);
    assert_eq!(asking.asks, 1);
}

#[test]
fn a_reading_only_driver_never_asks_for_the_agent() {
    let (mut asking, read) = Asking::started(false, installed());
    let read = read.unwrap_or_default();
    asking.step(Event::UserOpened);
    asking.step(found(read, &[OLD_ON]));
    let activation = one(activations_in(&asking.step(Event::Request)));
    let reread = one(reads_in(&asking.step(completed(activation))));
    asking.step(found(reread, &[ON]));
    asking.step(Event::UserOpened);
    asking.reread(&[ON]);
    assert_eq!(asking.asks, 0);
}

/// In a bundle that is not installed no read is submitted, so no read can be
/// accepted and no switched-on copy is ever known: the read's condition
/// already keeps the agent from being asked. The `installed` condition is a
/// second guard that no test can isolate; this test pins only the outcome.
#[test]
fn a_bundle_that_is_not_installed_never_asks_for_the_agent() {
    let (mut asking, read) = Asking::started(true, not_installed());
    assert_eq!(read, None);
    asking.step(Event::UserOpened);
    for event in [
        Event::Refresh,
        found(1, &[ON]),
        Event::Request,
        found(2, &[ON]),
    ] {
        asking.step(event);
    }
    asking.step(Event::UserOpened);
    assert_eq!(asking.asks, 0);
}

/// The shell carries the machine's effect to the system once, from the
/// user's opening through `Driver::user_opened_window`.
#[test]
fn the_driver_hands_the_agent_to_the_system_once_after_the_user_opened() {
    let (system, _) = fake(false);
    let agents = Arc::clone(&system.agents);
    let driver = Driver::new(system, NEVER, installed);
    barrier(&driver);
    send(&driver, found(1, &[ON]));
    assert_eq!(agents.load(Ordering::Relaxed), 0, "not opened yet");
    driver.user_opened_window();
    barrier(&driver);
    assert_eq!(agents.load(Ordering::Relaxed), 1);
    driver.user_opened_window();
    driver.refresh();
    barrier(&driver);
    assert_eq!(agents.load(Ordering::Relaxed), 1, "once per run");
}

/// A switched-on copy is really read on the reading-only driver (by the
/// press's route: the launch read shows the copy off, the press's
/// activation completes and its re-read shows it on) after the user's
/// opening: only the start without a window keeps the agent from being
/// asked.
#[test]
fn a_reading_only_driver_hands_nothing_to_the_system() {
    let (system, submits) = fake(false);
    let agents = Arc::clone(&system.agents);
    let driver = Driver::new_with(system, NEVER, installed, false);
    barrier(&driver);
    driver.user_opened_window();
    send(&driver, found(1, &[OFF]));
    driver.request();
    barrier(&driver);
    let activation = one(lock(&submits)
        .iter()
        .filter(|s| s.0 == Kind::Activation)
        .map(|s| s.1)
        .collect());
    send(&driver, completed(activation));
    let reread = lock(&submits).last().map_or(0, |&(_, id)| id);
    assert_ne!(reread, activation, "the completion's re-read");
    send(&driver, found(reread, &[ON]));
    assert!(driver.snapshot().in_place, "the copy was read on");
    driver.user_opened_window();
    barrier(&driver);
    assert_eq!(agents.load(Ordering::Relaxed), 0);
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

#[test]
fn bundled_versions_reads_the_two_strings_or_gives_none() {
    let made: PathBuf = std::env::temp_dir().join(format!(
        "garim-vcam-setup-versions-test-{}.app",
        std::process::id()
    ));
    // A left-over of an earlier failed run of the same process id.
    let _ = std::fs::remove_dir_all(&made);
    let contents = made.join(EXTENSION_IN_BUNDLE).join("Contents");
    std::fs::create_dir_all(&contents).unwrap();
    assert_eq!(bundled_versions(&made), None, "no Info.plist");
    let with = |keys: &str| {
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\"><dict>{keys}</dict></plist>\n"
        );
        std::fs::write(contents.join("Info.plist"), plist).unwrap();
        bundled_versions(&made)
    };
    let bundle = "<key>CFBundleVersion</key><string>13</string>";
    let short = "<key>CFBundleShortVersionString</key><string>0.1.0</string>";
    assert_eq!(with(&format!("{bundle}{short}")), Some(OURS));
    assert_eq!(with(bundle), None, "the short string is missing");
    assert_eq!(with(short), None, "the bundle version is missing");
    let number = "<key>CFBundleVersion</key><integer>13</integer>";
    assert_eq!(with(&format!("{number}{short}")), None, "not a string");
    std::fs::remove_dir_all(&made).unwrap();
}

#[test]
fn version_pair_needs_both_strings() {
    let text = |s: &str| Some(s.to_owned());
    assert_eq!(version_pair(text("13"), text("0.1.0")), Some(OURS));
    assert_eq!(version_pair(None, text("0.1.0")), None);
    assert_eq!(version_pair(text("13"), None), None);
    assert_eq!(version_pair(None, None), None);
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
    let mut machine = Machine::new(Bounds::PRODUCT, true);
    let read = one(reads_in(&machine.step(Event::Start(installed()))));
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
    let mut machine = Machine::new(Bounds::PRODUCT, true);
    assert_eq!(
        machine.step(Event::Start(installed())),
        [
            Effect::Observe,
            Effect::SubmitRead(1),
            Effect::After(Timer::ReadBound(1), Duration::from_secs(5))
        ]
    );
}

#[test]
fn outside_an_installed_bundle_the_step_ends_at_once() {
    let mut machine = Machine::new(Bounds::PRODUCT, true);
    assert_eq!(
        machine.step(Event::Start(not_installed())),
        [Effect::LaunchEnded]
    );
}

#[test]
fn outside_an_installed_bundle_nothing_is_ever_submitted() {
    let mut machine = Machine::new(Bounds::PRODUCT, true);
    for event in [
        Event::Start(not_installed()),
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

/// A machine of a start without a window whose `Start` (installed) has
/// run; the launch read's id.
fn started_reading_only() -> (Machine, u64) {
    let mut machine = Machine::new(Bounds::PRODUCT, false);
    let read = one(reads_in(&machine.step(Event::Start(installed()))));
    (machine, read)
}

const READING_ONLY_WORDS: &str = "a start for a camera reader: nothing is submitted at launch";

#[test]
fn a_reading_only_driver_reads_and_never_submits_at_launch() {
    let (mut machine, read) = started_reading_only();
    let mut effects = Vec::new();
    let lines = log_record::logged(|| effects = machine.step(found(read, &[OLD_ON])));
    assert_eq!(activations_in(&effects), [] as [u64; 0]);
    assert_eq!(reads_in(&effects), [] as [u64; 0], "the launch read only");
    assert!(
        effects.contains(&Effect::LaunchEnded),
        "the step ends with the read's answer: {effects:?}"
    );
    assert_eq!(count_of(&lines, READING_ONLY_WORDS), 1, "{lines:?}");
    assert!(!machine.snapshot().replacing);
    assert_eq!(machine.phase, Phase::Ended);
}

#[test]
fn a_reading_only_driver_reports_the_extension_in_place() {
    let (mut machine, read) = started_reading_only();
    machine.step(found(read, &[OLD_ON]));
    machine.step(Event::Listed(true));
    let snapshot = machine.snapshot();
    assert_eq!(snapshot.state, DriverSetup::Approved);
    assert!(snapshot.in_place && snapshot.may_open, "{snapshot:?}");
}

#[test]
fn a_press_after_a_reading_only_launch_submits_one_activation() {
    let (system, submits) = fake(false);
    let driver = Driver::new_with(system, NEVER, installed, false);
    barrier(&driver);
    send(&driver, found(1, &[OLD_ON]));
    assert_eq!(
        lock(&submits)
            .iter()
            .filter(|s| s.0 == Kind::Activation)
            .count(),
        0,
        "nothing at launch"
    );
    assert!(driver.snapshot().requests_at_rest);
    driver.request();
    barrier(&driver);
    let activations: Vec<u64> = lock(&submits)
        .iter()
        .filter(|s| s.0 == Kind::Activation)
        .map(|s| s.1)
        .collect();
    let activation = one(activations);
    assert!(!driver.snapshot().requests_at_rest, "the press is alive");
    send(&driver, completed(activation));
    let reread = lock(&submits).last().map_or(0, |&(_, id)| id);
    send(&driver, found(reread, &[ON]));
    assert!(driver.snapshot().requests_at_rest, "at rest again");
}

#[test]
fn a_read_that_never_answers_ends_the_step_at_its_bound() {
    let (mut machine, read) = started();
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    let effects = machine.step(Event::Timer(Timer::ReadBound(read)));
    assert!(effects.contains(&Effect::LaunchEnded));
    assert!(effects.contains(&Effect::Release(read)));
    assert_eq!(activations_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.face().0, DriverSetup::Unknown, "the retries run");
    machine.step(Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::Unknown, "the retries run");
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
    // The slot is free, but the request is kept until its last answer.
    assert!(!effects.contains(&Effect::Release(at_launch)));
    assert_eq!(machine.outstanding, [at_launch]);
    assert_eq!(machine.face().0, DriverSetup::Failed(SetupFailure::Other));
    let from_the_button = requested(&mut machine);
    let effects = machine.step(Event::Timer(Timer::Cap(from_the_button)));
    assert!(!effects.contains(&Effect::Release(from_the_button)));
    assert_eq!(machine.outstanding, [at_launch, from_the_button]);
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
    // The second refresh met the hung read and asked one more after it:
    // the step that frees the slot submits that read.
    assert_eq!(reads_in(&effects).len(), 1);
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
    let mut outside = Machine::new(Bounds::PRODUCT, true);
    outside.step(Event::Start(not_installed()));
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
fn a_refresh_with_no_read_alive_submits_one() {
    let mut machine = launched(&[]);
    assert_eq!(machine.read_alive, None);
    let read = one(reads_in(&machine.step(Event::Refresh)));
    assert_eq!(machine.read_alive.map(|(id, _)| id), Some(read));
}

#[test]
fn a_refresh_while_a_read_is_alive_asks_one_more_after_it() {
    let mut machine = launched(&[]);
    let read = one(reads_in(&machine.step(Event::Refresh)));
    assert_eq!(machine.step(Event::Refresh), [], "nothing at the call");
    assert_eq!(machine.step(Event::Refresh), [], "nor at a second call");
    let after = one(reads_in(&machine.step(found(read, &[]))));
    assert!(after > read);
    assert_eq!(
        reads_in(&machine.step(found(after, &[]))),
        [] as [u64; 0],
        "two calls while alive ask one read"
    );
}

#[test]
fn a_refresh_during_the_launch_read_is_read_again_after_it() {
    // No copy on: the launch ends at its read, and the refresh's read follows.
    let (mut machine, launch) = started();
    assert_eq!(machine.step(Event::Refresh), []);
    let effects = machine.step(found(launch, &[]));
    assert_eq!(activations_in(&effects), [] as [u64; 0]);
    let read = one(reads_in(&effects));
    assert_eq!(machine.phase, Phase::Ended);
    assert_eq!(reads_in(&machine.step(found(read, &[]))), [] as [u64; 0]);

    // A copy on: the update's activation and the refresh's read go out in
    // the same step. That read was submitted before the request ended, so it
    // does not qualify; the read the completion asks for does.
    let (mut machine, launch) = started();
    machine.step(Event::Refresh);
    let effects = machine.step(found(launch, &[ON]));
    let activation = one(activations_in(&effects));
    let early = one(reads_in(&effects));
    assert_eq!(
        reads_in(&machine.step(completed(activation))),
        [] as [u64; 0]
    );
    let late = one(reads_in(&machine.step(found(early, &[ON]))));
    assert!(!machine.qualified, "submitted before the request ended");
    assert_eq!(reads_in(&machine.step(found(late, &[ON]))), [] as [u64; 0]);
    assert!(machine.qualified);
    machine.step(Event::Listed(true));
    machine.step(Event::Listed(true));
    assert!(machine.listed_stays());
}

#[test]
fn a_refresh_outside_an_installed_bundle_says_nothing_to_read() {
    // The machine alone: in the driver `Start` is the queue's first block,
    // so no `Refresh` is stepped before it.
    let mut before_start = Machine::new(Bounds::PRODUCT, true);
    assert_eq!(before_start.step(Event::Refresh), [Effect::NothingToRead]);
    let mut machine = Machine::new(Bounds::PRODUCT, true);
    machine.step(Event::Start(not_installed()));
    assert_eq!(machine.step(Event::Refresh), [Effect::NothingToRead]);
    assert_eq!(machine.snapshot().last_read, LastRead::NothingRead);
}

#[test]
fn last_read_follows_how_each_read_ended() {
    let (mut machine, launch) = started();
    assert_eq!(machine.snapshot().last_read, LastRead::NothingRead);
    machine.step(found(launch, &[]));
    assert_eq!(machine.snapshot().last_read, LastRead::Answered);
    let read = read_after(&mut machine, Event::Refresh);
    assert_eq!(
        machine.snapshot().last_read,
        LastRead::Answered,
        "while the next is in flight"
    );
    machine.step(failed(read, 1));
    assert_eq!(machine.snapshot().last_read, LastRead::Failed);
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[]));
    assert_eq!(machine.snapshot().last_read, LastRead::Answered);
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(Event::NotSubmitted { id: read });
    assert_eq!(machine.snapshot().last_read, LastRead::Failed);
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[]));
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(Event::Timer(Timer::ReadBound(read)));
    assert_eq!(machine.snapshot().last_read, LastRead::Failed);
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[]));
    assert_eq!(machine.snapshot().last_read, LastRead::Answered);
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

// --- in place, may open, finding --------------------------------------------

/// (state, listed, in place, may open), as the shell publishes them.
type Facts = (DriverSetup, Option<bool>, bool, bool);

fn facts(machine: &Machine) -> Facts {
    let s = machine.snapshot();
    (s.state, s.listed, s.in_place, s.may_open)
}

/// The id of the read `event` made `machine` submit.
fn read_after(machine: &mut Machine, event: Event) -> u64 {
    one(reads_in(&machine.step(event)))
}

/// A launched machine with nothing known but `entries` and no look; the
/// button's request answered "completed" after "needs approval"; the
/// request's id and the read the completion submitted.
fn approved_here(entries: &[Entry]) -> (Machine, u64, u64) {
    let mut machine = launched(entries);
    let activation = requested(&mut machine);
    let read = read_after(&mut machine, Event::NeedsApproval { id: activation });
    machine.step(found(read, entries));
    let read = read_after(&mut machine, completed(activation));
    (machine, activation, read)
}

#[test]
fn in_place_follows_a_switched_on_read_or_this_runs_completion() {
    let mut machine = launched(&[OFF]);
    assert!(!machine.snapshot().in_place);
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[OFF, ON]));
    assert!(machine.snapshot().in_place, "a switched-on copy read");
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[GOING]));
    assert!(!machine.snapshot().in_place, "an uninstalling copy is not");
    let (machine, _, _) = approved_here(&[]);
    assert!(machine.snapshot().in_place, "this run's completion");
}

#[test]
fn may_open_needs_the_launch_step_and_in_place_and_latches() {
    let (mut machine, read) = started();
    let activation = one(activations_in(&machine.step(found(read, &[ON]))));
    assert_eq!(
        facts(&machine),
        (DriverSetup::Unknown, None, true, false),
        "in place, but the launch step runs"
    );
    let read = read_after(&mut machine, completed(activation));
    assert_eq!(facts(&machine), (DriverSetup::Unknown, None, true, true));
    machine.step(found(read, &[ON]));
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[OFF]));
    assert_eq!(
        facts(&machine),
        (DriverSetup::AwaitingApproval, None, false, true),
        "no longer in place; may open stays"
    );
    let mut held = launched(&[OFF]);
    held.step(Event::Listed(false));
    assert!(!held.snapshot().may_open, "ended, but not in place");
}

#[test]
fn a_host_that_is_not_installed_may_open_at_once() {
    let mut machine = Machine::new(Bounds::PRODUCT, true);
    machine.step(Event::Start(not_installed()));
    assert_eq!(
        facts(&machine),
        (
            DriverSetup::Failed(SetupFailure::NotInstalledBundle),
            None,
            false,
            true
        )
    );
}

#[test]
fn a_first_approval_publishes_finding_then_approved() {
    let mut machine = launched(&[]);
    assert_eq!(
        facts(&machine),
        (DriverSetup::NotRequested, None, false, false)
    );
    let activation = requested(&mut machine);
    machine.step(Event::NeedsApproval { id: activation });
    assert_eq!(
        facts(&machine),
        (DriverSetup::AwaitingApproval, None, false, false)
    );
    machine.step(completed(activation));
    assert_eq!(facts(&machine), (DriverSetup::Finding, None, true, true));
    machine.step(Event::Listed(true));
    assert_eq!(
        facts(&machine),
        (DriverSetup::Approved, Some(true), true, true)
    );
}

#[test]
fn finding_ends_in_approved_not_visible_at_the_settle() {
    let (mut machine, _, read) = approved_here(&[]);
    machine.step(found(read, &[ON]));
    let episode = one(settles_in(&machine.step(Event::Listed(false))));
    assert_eq!(
        facts(&machine),
        (DriverSetup::Finding, Some(false), true, true)
    );
    let read = read_after(&mut machine, Event::Listed(false));
    machine.step(found(read, &[ON]));
    assert_eq!(machine.face().0, DriverSetup::Finding);
    machine.step(Event::Timer(Timer::Settle(episode)));
    assert_eq!(
        facts(&machine),
        (DriverSetup::ApprovedNotVisible, Some(false), true, true)
    );
}

/// Steps `events` and returns the state after each.
fn states_after(machine: &mut Machine, events: Vec<Event>) -> Vec<DriverSetup> {
    events
        .into_iter()
        .map(|event| {
            machine.step(event);
            machine.face().0
        })
        .collect()
}

#[test]
fn a_launch_that_finds_the_copy_on_never_publishes_finding() {
    let (mut machine, read) = started();
    let mut states = states_after(&mut machine, vec![found(read, &[ON])]);
    let activation = machine.request_alive.unwrap();
    let read = read_after(&mut machine, completed(activation));
    states.push(machine.face().0);
    states.extend(states_after(
        &mut machine,
        vec![
            found(read, &[ON]),
            Event::Listed(false),
            Event::Listed(true),
        ],
    ));
    assert!(!states.contains(&DriverSetup::Finding), "{states:?}");
    assert_eq!(machine.face().0, DriverSetup::Approved);
}

#[test]
fn off_and_on_after_a_look_never_publishes_finding() {
    let mut machine = launched(&[ON]);
    machine.step(Event::Listed(true));
    let read = read_after(&mut machine, Event::Listed(false));
    machine.step(found(read, &[OFF]));
    assert!(!machine.snapshot().in_place);
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[ON]));
    assert_eq!(
        facts(&machine),
        (DriverSetup::Unknown, Some(false), true, true)
    );
}

#[test]
fn a_copy_switched_on_while_held_publishes_finding() {
    let mut machine = launched(&[OFF]);
    assert_eq!(
        facts(&machine),
        (DriverSetup::AwaitingApproval, None, false, false)
    );
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[ON]));
    assert_eq!(facts(&machine), (DriverSetup::Finding, None, true, true));
}

#[test]
fn finding_ends_when_the_copy_is_switched_off_again() {
    let mut machine = launched(&[OFF]);
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[ON]));
    assert_eq!(machine.face().0, DriverSetup::Finding);
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[OFF]));
    assert_eq!(
        facts(&machine),
        (DriverSetup::AwaitingApproval, None, false, true)
    );
    assert!(!machine.finding);
}

#[test]
fn a_completion_counts_as_in_place_when_every_later_read_fails() {
    let (mut machine, activation, read) = approved_here(&[]);
    machine.step(failed(read, 1));
    assert_eq!(facts(&machine), (DriverSetup::Finding, None, true, true));
    let read = read_after(&mut machine, Event::Timer(Timer::Confirm(activation)));
    machine.step(failed(read, 1));
    assert!(machine.snapshot().in_place, "a failed read never clears it");
    assert!(machine.snapshot().may_open);
}

#[test]
fn a_completion_then_a_read_showing_it_off_is_not_in_place() {
    let (mut machine, _, read) = approved_here(&[]);
    machine.step(found(read, &[ON]));
    assert_eq!(machine.confirming, None, "a read showed the copy on");
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[OFF]));
    assert_eq!(
        facts(&machine),
        (DriverSetup::AwaitingApproval, None, false, true)
    );
}

#[test]
fn a_read_right_after_completion_that_shows_it_off_keeps_in_place_until_confirmed_or_settled() {
    let mut machine = launched(&[]);
    let activation = requested(&mut machine);
    let effects = machine.step(completed(activation));
    assert!(effects.contains(&Effect::After(
        Timer::Confirm(activation),
        Bounds::PRODUCT.settle
    )));
    assert!(effects.contains(&Effect::After(Timer::Burst(1), Duration::from_secs(1))));
    assert!(effects.contains(&Effect::After(Timer::Burst(2), Duration::from_secs(2))));
    machine.step(found(one(reads_in(&effects)), &[OFF]));
    assert_eq!(facts(&machine), (DriverSetup::Finding, None, true, true));
    let read = read_after(&mut machine, Event::Timer(Timer::Burst(1)));
    machine.step(found(read, &[ON]));
    assert_eq!(machine.confirming, None, "confirmed by a read");
    assert_eq!(facts(&machine), (DriverSetup::Finding, None, true, true));
}

#[test]
fn a_copy_switched_off_during_confirmation_ends_finding_at_the_confirm_timer() {
    let (mut machine, activation, read) = approved_here(&[]);
    machine.step(found(read, &[OFF]));
    for step in [1, 2] {
        let read = read_after(&mut machine, Event::Timer(Timer::Burst(step)));
        machine.step(found(read, &[OFF]));
        assert_eq!(machine.face().0, DriverSetup::Finding, "burst {step}");
    }
    let read = read_after(&mut machine, Event::Timer(Timer::Confirm(activation)));
    assert_eq!(machine.face().0, DriverSetup::Finding, "until the read");
    machine.step(found(read, &[OFF]));
    let after = facts(&machine);
    assert_ne!(after.0, DriverSetup::Finding);
    assert_eq!(after, (DriverSetup::AwaitingApproval, None, false, true));
}

#[test]
fn a_late_confirm_timer_of_an_earlier_completion_is_ignored() {
    let (mut machine, first, read) = approved_here(&[]);
    machine.step(found(read, &[ON]));
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[OFF]));
    let second = requested(&mut machine);
    let read = read_after(&mut machine, completed(second));
    machine.step(found(read, &[OFF]));
    let effects = machine.step(Event::Timer(Timer::Confirm(first)));
    assert_eq!(reads_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.confirming, Some(second));
    assert!(machine.snapshot().in_place);
}

// --- failed reads ------------------------------------------------------------

const THREE_FAILED: &str =
    "the extension's state could not be read three times; the camera system starts without it";
const OBSERVED: &str = "the system reported a change of the camera extension";

fn retries_in(effects: &[Effect]) -> Vec<(u64, Duration)> {
    effects
        .iter()
        .filter_map(|e| match *e {
            Effect::After(Timer::Retry(id), delay) => Some((id, delay)),
            _ => None,
        })
        .collect()
}

/// Fails `read`, fires the retry it schedules, and returns the retry's read.
fn fail_and_retry(machine: &mut Machine, read: u64) -> u64 {
    let (retry, delay) = one_retry(&machine.step(failed(read, 1)));
    assert_eq!(delay, Duration::from_secs(5));
    read_after(machine, Event::Timer(Timer::Retry(retry)))
}

fn one_retry(effects: &[Effect]) -> (u64, Duration) {
    let retries = retries_in(effects);
    assert_eq!(retries.len(), 1, "{effects:?}");
    retries[0]
}

#[test]
fn three_failed_reads_five_seconds_apart_open_the_gate_and_say_so() {
    let (mut machine, read) = started();
    let read = fail_and_retry(&mut machine, read);
    assert_eq!(facts(&machine), (DriverSetup::Unknown, None, false, false));
    let read = fail_and_retry(&mut machine, read);
    assert_eq!(facts(&machine), (DriverSetup::Unknown, None, false, false));
    let mut effects = Vec::new();
    let lines = log_record::logged(|| effects = machine.step(failed(read, 1)));
    assert_eq!(
        info_and_above(&lines),
        [(tracing::Level::WARN, THREE_FAILED.to_owned())]
    );
    assert!(retries_in(&effects).is_empty(), "no further retry");
    assert_eq!(
        facts(&machine),
        (
            DriverSetup::Failed(SetupFailure::StateUnreadable),
            None,
            false,
            true
        )
    );
    machine.step(Event::Listed(true));
    assert_eq!(
        facts(&machine),
        (DriverSetup::Approved, Some(true), false, true)
    );
}

#[test]
fn reads_that_fail_three_times_then_answer_awaiting_fold_to_awaiting_approval() {
    let (mut machine, read) = started();
    let read = fail_and_retry(&mut machine, read);
    let read = fail_and_retry(&mut machine, read);
    machine.step(failed(read, 1));
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[OFF]));
    assert_eq!(
        facts(&machine),
        (DriverSetup::AwaitingApproval, None, false, true)
    );
    assert_eq!(machine.fail_streak, 0);
}

#[test]
fn failed_reads_outside_the_retry_chain_are_not_counted() {
    let mut machine = launched(&[OFF]);
    let read = read_after(&mut machine, Event::Refresh);
    let (retry, _) = one_retry(&machine.step(failed(read, 1)));
    for _ in 0..5 {
        let read = read_after(&mut machine, Event::Refresh);
        assert!(retries_in(&machine.step(failed(read, 1))).is_empty());
        let read = read_after(&mut machine, Event::Observed);
        machine.step(Event::Timer(Timer::ReadBound(read)));
    }
    assert_eq!(machine.fail_streak, 1);
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
    let read = read_after(&mut machine, Event::Timer(Timer::Retry(retry)));
    machine.step(failed(read, 1));
    assert_eq!(machine.fail_streak, 2, "the retry's own read counts");
}

#[test]
fn a_retry_adopts_a_read_that_is_already_alive() {
    let mut machine = launched(&[OFF]);
    let read = read_after(&mut machine, Event::Refresh);
    let (retry, _) = one_retry(&machine.step(failed(read, 1)));
    let alive = read_after(&mut machine, Event::Refresh);
    let effects = machine.step(Event::Timer(Timer::Retry(retry)));
    assert_eq!(reads_in(&effects), [] as [u64; 0]);
    machine.step(failed(alive, 1));
    assert_eq!(machine.fail_streak, 2);
}

#[test]
fn a_read_that_answers_ends_the_retry_chain() {
    let (mut machine, read) = started();
    let (retry, _) = one_retry(&machine.step(failed(read, 1)));
    let read = read_after(&mut machine, Event::Timer(Timer::Retry(retry)));
    let effects = machine.step(found(read, &[]));
    assert!(retries_in(&effects).is_empty());
    assert_eq!((machine.fail_streak, machine.retry_alive), (0, None));
    assert_eq!(machine.face().0, DriverSetup::NotRequested);
    assert_eq!(
        reads_in(&machine.step(Event::Timer(Timer::Retry(retry)))),
        [] as [u64; 0],
        "a late retry submits nothing"
    );
}

#[test]
fn a_failed_refresh_starts_the_retry_chain() {
    let mut machine = launched(&[OFF]);
    let read = read_after(&mut machine, Event::Refresh);
    assert_eq!(
        one_retry(&machine.step(failed(read, 1))),
        (read, Duration::from_secs(5))
    );
    assert_eq!(machine.fail_streak, 1);
}

#[test]
fn the_fold_names_unreadable_before_a_copy_in_place_and_in_place_before_an_off_read() {
    let on = Read::Entries(vec![ON]);
    let unreadable = Inputs {
        unreadable: true,
        ..inputs(&on)
    };
    assert_eq!(
        folded(unreadable),
        DriverSetup::Failed(SetupFailure::StateUnreadable)
    );
    let off = Read::Entries(vec![OFF]);
    let completed = Inputs {
        in_place: true,
        ..inputs(&off)
    };
    assert_eq!(folded(completed), DriverSetup::Unknown);
    let settled = Inputs {
        in_place: true,
        settled: true,
        ..inputs(&off)
    };
    assert_eq!(folded(settled), DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_lagging_read_after_a_completion_with_the_camera_known_unlisted_is_not_awaiting_approval() {
    let mut machine = launched(&[ON]);
    machine.step(Event::Listed(false));
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[OFF]));
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
    let activation = requested(&mut machine);
    let read = read_after(&mut machine, Event::NeedsApproval { id: activation });
    machine.step(found(read, &[OFF]));
    let read = read_after(&mut machine, completed(activation));
    machine.step(found(read, &[OFF]));
    assert_eq!(
        facts(&machine),
        (DriverSetup::Unknown, Some(false), true, true)
    );
}

#[test]
fn three_failed_reads_say_unreadable_even_with_older_entries_held() {
    let mut machine = launched(&[ON]);
    let read = read_after(&mut machine, Event::Refresh);
    let read = fail_and_retry(&mut machine, read);
    let read = fail_and_retry(&mut machine, read);
    machine.step(failed(read, 1));
    assert_eq!(machine.read, Read::Entries(vec![ON]), "older entries held");
    assert_eq!(
        machine.face().0,
        DriverSetup::Failed(SetupFailure::StateUnreadable)
    );
}

// --- Finding's own bound ------------------------------------------------------

fn finding_ends_in(effects: &[Effect]) -> Vec<(u64, Duration)> {
    effects
        .iter()
        .filter_map(|e| match *e {
            Effect::After(Timer::FindingEnd(id), delay) => Some((id, delay)),
            _ => None,
        })
        .collect()
}

/// A launched machine with nothing known and no look, whose button's
/// request completed: `Finding`. The request, the completion's re-read and
/// the id of the `Timer::FindingEnd` it scheduled.
fn finding_after_completion() -> (Machine, u64, u64, u64) {
    let mut machine = launched(&[]);
    let activation = requested(&mut machine);
    let effects = machine.step(completed(activation));
    let ends = finding_ends_in(&effects);
    assert_eq!(ends.len(), 1, "{effects:?}");
    assert_eq!(ends[0].1, Bounds::PRODUCT.settle * 2);
    assert_eq!(machine.face().0, DriverSetup::Finding);
    (machine, activation, one(reads_in(&effects)), ends[0].0)
}

#[test]
fn finding_ends_at_its_own_bound_when_every_read_fails() {
    let (mut machine, _, read, end) = finding_after_completion();
    let _ = fail_and_retry(&mut machine, read);
    machine.step(Event::Timer(Timer::FindingEnd(end)));
    assert_eq!(
        machine.face().0,
        DriverSetup::Unknown,
        "in place, not settled"
    );
    let (mut machine, _, read, end) = finding_after_completion();
    let read = fail_and_retry(&mut machine, read);
    let read = fail_and_retry(&mut machine, read);
    machine.step(failed(read, 1));
    assert_eq!(machine.face().0, DriverSetup::Finding);
    machine.step(Event::Timer(Timer::FindingEnd(end)));
    assert_eq!(
        machine.face().0,
        DriverSetup::Failed(SetupFailure::StateUnreadable)
    );
}

#[test]
fn finding_ends_at_its_own_bound_when_no_watch_ever_looks() {
    let (mut machine, _, read, end) = finding_after_completion();
    machine.step(found(read, &[ON]));
    assert_eq!(machine.face().0, DriverSetup::Finding);
    machine.step(Event::Timer(Timer::FindingEnd(end)));
    assert_eq!(facts(&machine), (DriverSetup::Unknown, None, true, true));
}

#[test]
fn the_settle_ends_finding_before_its_own_bound() {
    let (mut machine, _, read, end) = finding_after_completion();
    machine.step(found(read, &[ON]));
    let episode = one(settles_in(&machine.step(Event::Listed(false))));
    let read = read_after(&mut machine, Event::Listed(false));
    machine.step(found(read, &[ON]));
    machine.step(Event::Timer(Timer::Settle(episode)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
    assert_eq!(machine.finding_until, None);
    machine.step(Event::Timer(Timer::FindingEnd(end)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_late_finding_timer_is_ignored() {
    let mut machine = launched(&[OFF]);
    let read = read_after(&mut machine, Event::Refresh);
    let (first, _) = finding_ends_in(&machine.step(found(read, &[ON])))[0];
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[OFF]));
    let read = read_after(&mut machine, Event::Refresh);
    let (second, _) = finding_ends_in(&machine.step(found(read, &[ON])))[0];
    assert_ne!(first, second);
    machine.step(Event::Timer(Timer::FindingEnd(first)));
    assert_eq!(machine.face().0, DriverSetup::Finding, "a late timer");
    machine.step(Event::Timer(Timer::FindingEnd(second)));
    assert_eq!(machine.face().0, DriverSetup::Unknown);
}

// --- a first install's "needs approval" --------------------------------------

#[test]
fn a_read_showing_the_copy_on_ends_a_first_installs_needs_approval() {
    let mut machine = launched(&[]);
    let activation = requested(&mut machine);
    let read = read_after(&mut machine, Event::NeedsApproval { id: activation });
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
    machine.step(found(read, &[ON]));
    assert_eq!(facts(&machine), (DriverSetup::Finding, None, true, true));
    assert_eq!(machine.request_alive, Some(activation), "kept for its end");
    machine.step(Event::Timer(Timer::Cap(activation)));
    assert_eq!(
        machine.face().0,
        DriverSetup::Finding,
        "the cap does nothing"
    );
    machine.step(completed(activation));
    assert_eq!(machine.face().0, DriverSetup::Finding);
}

#[test]
fn a_needs_approval_stands_while_another_entry_still_awaits_approval() {
    // An older copy, switched off, is switched on in System Settings in
    // place of approving the new one: the new one still awaits approval.
    const AWAITING: Entry = Entry {
        enabled: false,
        awaiting: true,
        uninstalling: false,
        versions: Some(OURS),
    };
    let mut machine = launched(&[OFF]);
    let activation = requested(&mut machine);
    let read = read_after(&mut machine, Event::NeedsApproval { id: activation });
    machine.step(found(read, &[ON, AWAITING]));
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
}

#[test]
fn an_updates_needs_approval_stands_while_the_old_copy_is_on() {
    let (mut machine, read) = started();
    let activation = one(activations_in(&machine.step(found(read, &[ON]))));
    let read = read_after(&mut machine, Event::NeedsApproval { id: activation });
    machine.step(found(read, &[ON]));
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[ON, OFF]));
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
}

// --- the observer and the cap ----------------------------------------------

#[test]
fn an_observed_change_reads_three_times_over_two_seconds() {
    let mut machine = launched(&[OFF]);
    let mut effects = Vec::new();
    let lines = log_record::logged(|| effects = machine.step(Event::Observed));
    assert_eq!(info_and_above(&lines), [info(OBSERVED)]);
    assert!(effects.contains(&Effect::After(Timer::Burst(1), Duration::from_secs(1))));
    assert!(effects.contains(&Effect::After(Timer::Burst(2), Duration::from_secs(2))));
    let mut reads = vec![one(reads_in(&effects))];
    machine.step(found(reads[0], &[OFF]));
    for step in [1, 2] {
        let read = read_after(&mut machine, Event::Timer(Timer::Burst(step)));
        machine.step(found(read, &[OFF]));
        reads.push(read);
    }
    assert_eq!(reads.len(), 3);
    // A burst step while a read is alive waits for that read's answer.
    let alive = read_after(&mut machine, Event::Refresh);
    assert_eq!(
        reads_in(&machine.step(Event::Timer(Timer::Burst(1)))),
        [] as [u64; 0]
    );
    assert_eq!(reads_in(&machine.step(found(alive, &[OFF]))).len(), 1);
}

#[test]
fn a_capped_request_does_not_outrank_a_copy_that_is_on() {
    let mut machine = launched(&[OFF]);
    machine.step(Event::Listed(false));
    let activation = requested(&mut machine);
    let read = read_after(&mut machine, Event::Timer(Timer::Cap(activation)));
    assert_eq!(machine.face().0, DriverSetup::Failed(SetupFailure::Other));
    machine.step(found(read, &[ON]));
    assert_eq!(machine.answer, None);
    assert_eq!(
        machine.face().0,
        DriverSetup::Unknown,
        "on, not yet settled"
    );
    // A later request's own answer is not the cap's.
    let activation = requested(&mut machine);
    let read = read_after(&mut machine, Event::NeedsApproval { id: activation });
    machine.step(found(read, &[ON]));
    assert_eq!(machine.face().0, DriverSetup::AwaitingApproval);
}

#[test]
fn a_capped_request_followed_by_a_read_showing_it_off_stays_failed() {
    let mut machine = launched(&[OFF]);
    machine.step(Event::Listed(false));
    let activation = requested(&mut machine);
    let read = read_after(&mut machine, Event::Timer(Timer::Cap(activation)));
    machine.step(found(read, &[OFF]));
    assert_eq!(machine.face().0, DriverSetup::Failed(SetupFailure::Other));
}

// --- a request given up at its cap, until its last answer -------------------

/// The launch's request reached its cap and the read the cap asked for
/// answered `entries`; nothing is alive. The request's id.
fn capped_and_read(entries: &[Entry]) -> (Machine, u64) {
    let (mut machine, activation) = launch_requesting();
    let read = read_after(&mut machine, Event::Timer(Timer::Cap(activation)));
    machine.step(found(read, entries));
    assert_eq!((machine.read_alive, machine.request_alive), (None, None));
    assert_eq!(machine.outstanding, [activation]);
    (machine, activation)
}

/// Exactly what a late last answer does when no read is alive: the
/// delegate goes, and one bounded read is asked.
fn assert_released_and_one_read(effects: &[Effect], id: u64) {
    let read = one(reads_in(effects));
    assert_eq!(
        effects,
        [
            Effect::Release(id),
            Effect::SubmitRead(read),
            Effect::After(Timer::ReadBound(read), READ_BOUND),
        ]
    );
}

#[test]
fn a_late_completion_of_a_capped_request_releases_it_and_asks_one_read_only() {
    let (mut machine, activation) = capped_and_read(&[ON]);
    let before = (
        machine.answer,
        machine.capped,
        machine.completed_here,
        machine.confirming,
        machine.replaced,
        machine.phase,
        machine.came_here,
    );
    let effects = machine.step(completed(activation));
    assert_released_and_one_read(&effects, activation);
    assert!(machine.outstanding.is_empty());
    let after = (
        machine.answer,
        machine.capped,
        machine.completed_here,
        machine.confirming,
        machine.replaced,
        machine.phase,
        machine.came_here,
    );
    assert_eq!(after, before);
}

#[test]
fn a_late_needs_approval_of_a_capped_request_changes_nothing() {
    let (mut machine, activation) = capped_and_read(&[ON]);
    let snapshot = machine.snapshot();
    assert_eq!(machine.step(Event::NeedsApproval { id: activation }), []);
    assert_eq!(machine.snapshot(), snapshot);
    assert_eq!(machine.outstanding, [activation]);
}

#[test]
fn a_late_failure_of_a_capped_request_releases_it_and_asks_one_read_only() {
    // A read showing the copy off keeps the cap's answer.
    let (mut machine, activation) = capped_and_read(&[OFF]);
    let effects = machine.step(failed(activation, 9));
    assert_released_and_one_read(&effects, activation);
    assert!(machine.outstanding.is_empty());
    assert_eq!(machine.answer, Some(Answer::Failed(SetupFailure::Other)));
}

#[test]
fn a_late_own_cancel_of_a_capped_request_ends_it_at_its_failed() {
    let (mut machine, activation) = capped_and_read(&[ON]);
    assert_eq!(
        machine.step(Event::ReplacementCancelled { id: activation }),
        []
    );
    assert_eq!(machine.outstanding, [activation]);
    let effects = machine.step(cancelled(activation, 11, true));
    assert_released_and_one_read(&effects, activation);
    assert!(machine.outstanding.is_empty());
}

#[test]
fn a_late_superseded_failure_ends_a_capped_request() {
    let (mut machine, activation) = capped_and_read(&[ON]);
    let button = requested(&mut machine);
    let effects = machine.step(cancelled(activation, 12, false));
    assert_released_and_one_read(&effects, activation);
    assert!(machine.outstanding.is_empty());
    assert_eq!(machine.request_alive, Some(button));
}

#[test]
fn a_late_replacing_after_the_cap_leaves_replacing_false_and_the_verdict_to_the_settle() {
    let (mut machine, read) = started();
    let activation = one(activations_in(&machine.step(found(read, &[OLD_ON]))));
    let capped_read = one(reads_in(&fire(&mut machine, Timer::Cap(activation))));
    assert_eq!(machine.step(Event::Replacing { id: activation }), []);
    assert_eq!(machine.replaced, Replaced::None);
    assert!(!machine.snapshot().replacing);
    machine.step(Event::Listed(true));
    let effects = machine.step(Event::Listed(false));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0], "no check armed");
    let episode = one(settles_in(&effects));
    machine.step(completed(activation));
    assert!(machine.outstanding.is_empty());
    // The cap's read was submitted before the episode began; the one the
    // late completion asked for is the episode's.
    let effects = machine.step(found(capped_read, &[ON]));
    reads_answer(&mut machine, effects, &[ON]);
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    fire(&mut machine, Timer::Settle(episode));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn two_capped_requests_in_one_run_are_outstanding_each_until_its_own_last_answer() {
    let (mut machine, at_launch) = launch_requesting();
    machine.step(Event::Timer(Timer::Cap(at_launch)));
    let button = requested(&mut machine);
    machine.step(Event::Timer(Timer::Cap(button)));
    assert_eq!(machine.outstanding, [at_launch, button]);
    let effects = machine.step(completed(button));
    assert!(effects.contains(&Effect::Release(button)));
    assert_eq!(machine.outstanding, [at_launch]);
    let effects = machine.step(cancelled(at_launch, 12, false));
    assert!(effects.contains(&Effect::Release(at_launch)));
    assert!(machine.outstanding.is_empty());
}

#[test]
fn the_read_a_late_last_answer_asks_for_clears_the_caps_answer() {
    let mut machine = launched(&[OFF]);
    machine.step(Event::Listed(false));
    let activation = requested(&mut machine);
    let read = read_after(&mut machine, Event::Timer(Timer::Cap(activation)));
    machine.step(found(read, &[OFF]));
    assert_eq!(machine.face().0, DriverSetup::Failed(SetupFailure::Other));
    let read = read_after(&mut machine, completed(activation));
    machine.step(found(read, &[ON]));
    assert_eq!(machine.answer, None);
    assert_eq!(
        machine.face().0,
        DriverSetup::Unknown,
        "on, not yet settled"
    );
}

// --- requests at rest -------------------------------------------------------

fn rests(machine: &Machine) -> bool {
    machine.snapshot().requests_at_rest
}

#[test]
fn requests_are_not_at_rest_before_the_launch_step_has_ended() {
    assert!(
        !rests(&Machine::new(Bounds::PRODUCT, true)),
        "a new machine"
    );
    let (machine, _) = started();
    assert!(!rests(&machine), "the launch read is pending");
}

#[test]
fn requests_are_at_rest_when_the_launch_submits_nothing() {
    let (mut machine, read) = started();
    machine.step(failed(read, 1));
    assert!(rests(&machine), "the launch read failed");
    for entries in [&[][..], &[OFF]] {
        let (mut machine, read) = started();
        let effects = machine.step(found(read, entries));
        assert_eq!(activations_in(&effects), [] as [u64; 0]);
        assert!(rests(&machine), "no switched-on copy: {entries:?}");
    }
}

#[test]
fn requests_are_at_rest_outside_an_installed_bundle_once_started() {
    let mut machine = Machine::new(Bounds::PRODUCT, true);
    assert!(!rests(&machine));
    machine.step(Event::Start(not_installed()));
    assert!(rests(&machine));
    machine.step(Event::Request);
    assert!(rests(&machine), "nothing is submitted");
}

#[test]
fn the_launch_request_is_at_rest_only_at_its_last_answer() {
    let last_answers: [fn(u64) -> Event; 3] = [
        completed,
        |id| failed(id, 9),
        // Stepped on the machine alone: the shell raises "not submitted"
        // only in the step that submits, never after an earlier answer.
        |id| Event::NotSubmitted { id },
    ];
    for last in last_answers {
        let (mut machine, activation) = launch_requesting();
        assert!(!rests(&machine), "alive");
        machine.step(Event::Replacing { id: activation });
        assert!(!rests(&machine), "replacing is no answer");
        machine.step(Event::ReplacementCancelled { id: activation });
        assert_eq!(machine.phase, Phase::Ended);
        assert!(!rests(&machine), "an answer, not the last");
        let event = last(activation);
        machine.step(event.clone());
        assert!(rests(&machine), "{event:?}");
    }
}

#[test]
fn a_request_awaiting_approval_is_not_at_rest() {
    let mut machine = launched(&[]);
    assert!(rests(&machine));
    let activation = requested(&mut machine);
    assert!(!rests(&machine));
    let read = read_after(&mut machine, Event::NeedsApproval { id: activation });
    assert!(!rests(&machine), "needs approval");
    for event in [
        found(read, &[OFF]),
        Event::Listed(false),
        Event::Refresh,
        Event::Timer(Timer::Cap(activation)),
    ] {
        machine.step(event.clone());
        assert!(!rests(&machine), "{event:?}");
    }
    machine.step(completed(activation));
    assert!(rests(&machine));
}

#[test]
fn a_request_given_up_at_its_cap_is_not_at_rest_until_its_late_last_answer() {
    let late_answers: [fn(u64) -> Event; 2] = [completed, |id| failed(id, 9)];
    for late in late_answers {
        let mut machine = launched(&[]);
        let first = requested(&mut machine);
        machine.step(Event::Timer(Timer::Cap(first)));
        assert_eq!(machine.request_alive, None, "the button's slot is free");
        assert!(!rests(&machine), "given up, still without its last answer");
        let second = requested(&mut machine);
        machine.step(completed(second));
        assert!(!rests(&machine), "the first is still outstanding");
        let event = late(first);
        machine.step(event.clone());
        assert!(rests(&machine), "{event:?}");
    }
}

#[test]
fn the_buttons_request_is_not_at_rest_until_its_last_answer() {
    let mut machine = launched(&[ON]);
    assert!(rests(&machine));
    let activation = requested(&mut machine);
    assert!(!rests(&machine));
    for event in [Event::Request, Event::Replacing { id: activation }] {
        machine.step(event.clone());
        assert!(!rests(&machine), "{event:?}");
    }
    machine.step(completed(activation));
    assert!(rests(&machine));
}

/// Steps looks, a refresh and a reported change, answers each read they
/// ask for (found, failed, or left to its bound, in turn), and fires every
/// timer they arm but a request's cap, until nothing is left; checks after
/// each step that the fact is still `rests`. The kinds stepped.
fn reads_looks_and_timers(machine: &mut Machine, rests_before: bool) -> BTreeSet<EventKind> {
    let mut pending = VecDeque::from([
        Event::Refresh,
        Event::Observed,
        Event::Listed(true),
        Event::Listed(false),
        Event::Listed(true),
    ]);
    let mut kinds = BTreeSet::new();
    let mut reads = 0;
    for _ in 0..200 {
        let Some(event) = pending.pop_front() else {
            return kinds;
        };
        kinds.insert(event_kind(&event));
        let effects = machine.step(event.clone());
        assert_eq!(activations_in(&effects), [] as [u64; 0]);
        assert_eq!(rests(machine), rests_before, "{event:?}");
        for effect in effects {
            match effect {
                Effect::SubmitRead(id) => {
                    reads += 1;
                    match reads % 3 {
                        0 => pending.push_back(failed(id, 1)),
                        1 => pending.push_back(found(id, &[ON])),
                        _ => {}
                    }
                }
                Effect::After(Timer::Cap(_), _) => {}
                Effect::After(timer, _) => pending.push_back(Event::Timer(timer)),
                _ => {}
            }
        }
    }
    panic!("the steps did not run out");
}

#[test]
fn reads_looks_and_their_timers_leave_requests_at_rest_as_it_was() {
    let mut kinds = BTreeSet::new();
    // At rest, and at rest after a replacement (for the stay and the check).
    let mut machine = launched(&[ON]);
    kinds.extend(reads_looks_and_timers(&mut machine, true));
    let mut machine = launched(&[ON]);
    let activation = requested(&mut machine);
    machine.step(Event::Replacing { id: activation });
    machine.step(completed(activation));
    kinds.extend(reads_looks_and_timers(&mut machine, true));
    // A request alive after the launch.
    let mut machine = launched(&[ON]);
    let activation = requested(&mut machine);
    machine.step(Event::Replacing { id: activation });
    kinds.extend(reads_looks_and_timers(&mut machine, false));
    // An id outstanding after a cap.
    let mut machine = launched(&[ON]);
    let activation = requested(&mut machine);
    machine.step(Event::Timer(Timer::Cap(activation)));
    kinds.extend(reads_looks_and_timers(&mut machine, false));
    for kind in [
        EventKind::Refresh,
        EventKind::Observed,
        EventKind::Found,
        EventKind::Failed,
        EventKind::Listed,
        EventKind::ReadBound,
        EventKind::Retry,
        EventKind::Burst,
        EventKind::Settle,
        EventKind::LostCheck,
        EventKind::Stayed,
    ] {
        assert!(kinds.contains(&kind), "{kind:?} was not stepped");
    }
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
    retry: HOUR,
    burst: [HOUR, HOUR],
    replaced_window: HOUR,
    look: HOUR,
};

/// A `System` that records each submit and never answers. Its `InFlight`
/// carries no request: nothing is made or submitted. It keeps each `tell`
/// it is given and registers nothing.
struct Fake {
    submits: Arc<Mutex<Vec<(Kind, u64)>>>,
    refuses: bool,
    tells: Tells,
    observes: bool,
    /// Calls of `ensure_start_agent`; nothing is registered.
    agents: Arc<AtomicUsize>,
}

type Tells = Arc<Mutex<Vec<Tell>>>;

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

    fn observe(&self, _: &DispatchQueue, tell: Tell) -> Option<Observation> {
        lock(&self.tells).push(tell);
        self.observes.then(|| Observation::new(None))
    }

    fn ensure_start_agent(&self) {
        self.agents.fetch_add(1, Ordering::Relaxed);
    }
}

type Submits = Arc<Mutex<Vec<(Kind, u64)>>>;

fn fake(refuses: bool) -> (Box<Fake>, Submits) {
    let (system, submits, _) = fake_observed(refuses, true);
    (system, submits)
}

fn fake_observed(refuses: bool, observes: bool) -> (Box<Fake>, Submits, Tells) {
    let submits = Submits::default();
    let tells = Tells::default();
    let system = Box::new(Fake {
        submits: Arc::clone(&submits),
        refuses,
        tells: Arc::clone(&tells),
        observes,
        agents: Arc::default(),
    });
    (system, submits, tells)
}

/// A driver over the fake whose `Start` has run.
fn driver_with(bounds: Bounds, refuses: bool) -> (Driver, Submits) {
    let (system, submits) = fake(refuses);
    let driver = Driver::new(system, bounds, installed);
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
    assert_eq!(driver.state(), DriverSetup::NotRequested);
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    send(&driver, Event::Listed(false));
    assert_eq!(wakes.load(Ordering::Relaxed), 2, "listed changed");
    send(&driver, Event::Listed(false));
    send(&driver, Event::Refresh);
    assert_eq!(wakes.load(Ordering::Relaxed), 2, "nothing changed");
    driver.request();
    barrier(&driver);
    let activation = lock(&submits).last().map_or(0, |&(_, id)| id);
    // The submitted request made "requests at rest" false.
    assert_eq!(wakes.load(Ordering::Relaxed), 3);
    send(&driver, Event::NeedsApproval { id: activation });
    assert_eq!(driver.state(), DriverSetup::AwaitingApproval);
    assert_eq!(wakes.load(Ordering::Relaxed), 4);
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
    let driver = Driver::with_schedule(system, NEVER, installed, true, |_, _, _| false);
    barrier(&driver);
    assert!(driver.launch_step_ended());
    // Every bound ends at once, the retries' too: three reads, counted in
    // milliseconds, and the gate opens (the safe direction).
    assert_eq!(
        *lock(&submits),
        [(Kind::Read, 1), (Kind::Read, 2), (Kind::Read, 3)]
    );
    assert_eq!(lock(&driver.shared.machine).read, Read::Failed);
    let snapshot = driver.snapshot();
    assert_eq!(
        snapshot.state,
        DriverSetup::Failed(SetupFailure::StateUnreadable)
    );
    assert!(snapshot.may_open);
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
            Event::Replacing { id: 7 },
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
    assert_eq!(
        judge_replacement(Kind::Activation, 7, same, other),
        Judged {
            fact: Some(Event::Replacing { id: 7 }),
            ..replace.clone()
        }
    );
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

define_class!(
    // SAFETY: `NSObject` has no subclassing requirement; the class adds no
    // `Drop`; its ivar is an `Option<&'static str>`.
    #[unsafe(super(NSObject))]
    #[thread_kind = AllocAnyThread]
    #[name = "GarimTestSetupReadProperties"]
    #[ivars = Option<&'static str>]
    struct Properties;

    // The getters of `OSSystemExtensionProperties` a read's delegate sends:
    // a switched-on copy whose short version is "0.1.0" and whose
    // `bundleVersion` is the ivar, nil when it is `None`. The three states
    // return `bool`, as the bindings declare them.
    impl Properties {
        #[unsafe(method(isEnabled))]
        fn is_enabled(&self) -> bool {
            true
        }

        #[unsafe(method(isAwaitingUserApproval))]
        fn is_awaiting_user_approval(&self) -> bool {
            false
        }

        #[unsafe(method(isUninstalling))]
        fn is_uninstalling(&self) -> bool {
            false
        }

        #[unsafe(method_id(bundleVersion))]
        fn bundle_version(&self) -> Option<Retained<NSString>> {
            self.ivars().map(NSString::from_str)
        }

        #[unsafe(method_id(bundleShortVersion))]
        fn bundle_short_version(&self) -> Retained<NSString> {
            NSString::from_str("0.1.0")
        }
    }
);

/// What the driver is given when a read's delegate is handed one
/// `Properties` whose `bundleVersion` is `bundle_version`.
fn found_through_the_delegate(bundle_version: Option<&'static str>) -> Vec<Event> {
    let (driver, _) = driver_with(NEVER, false);
    let read = Delegate::new(Reply::new(Arc::downgrade(&driver.shared), 8, Kind::Read));
    let request = NSObject::new();
    let allocated = Properties::alloc().set_ivars(bundle_version);
    // SAFETY: the ivars are set before `NSObject`'s designated initialiser
    // runs, which `define_class!` requires.
    let properties: Retained<Properties> = unsafe { msg_send![super(allocated), init] };
    let found = NSArray::from_retained_slice(&[properties]);
    // SAFETY: the selector is one the delegate defines, with an object
    // argument for the request, which no delegate method uses, and an array
    // whose elements answer every message `entry_of` sends them
    // (`Properties` declares each with the bindings' types, its
    // `bundleVersion` as nullable, which is what the system may give).
    unsafe {
        let _: () = msg_send![&*read, request: &*request, foundProperties: &*found];
    }
    barrier(&driver);
    lock(&driver.shared.seen)[1..].to_vec()
}

#[test]
fn a_read_with_a_missing_version_string_still_answers() {
    let unknown = Entry {
        versions: None,
        ..ON
    };
    assert_eq!(
        found_through_the_delegate(None),
        [Event::Found {
            id: 8,
            entries: vec![unknown]
        }]
    );
}

#[test]
fn a_read_with_both_version_strings_carries_them_in_order() {
    assert_eq!(
        found_through_the_delegate(Some("13")),
        [Event::Found {
            id: 8,
            entries: vec![ON]
        }]
    );
}

#[test]
fn every_face_survives_its_encoding() {
    use SetupFailure::{
        BlockedByPolicy, InvalidBundle, NotInstalledBundle, Other, StateUnreadable,
    };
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
        DriverSetup::Failed(StateUnreadable),
        DriverSetup::Finding,
    ] {
        assert_eq!(decode(encode(value)), value);
    }
    for listed in [None, Some(false), Some(true)] {
        assert_eq!(decode_listed(encode_listed(listed)), listed);
    }
}

#[test]
fn the_snapshot_is_one_word() {
    use SetupFailure::{BlockedByPolicy, InvalidBundle, NotInstalledBundle, Other};
    let states = [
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
        DriverSetup::Failed(SetupFailure::StateUnreadable),
        DriverSetup::Finding,
    ];
    for state in states {
        for listed in [None, Some(false), Some(true)] {
            for in_place in [false, true] {
                for may_open in [false, true] {
                    let snapshot = SetupSnapshot {
                        state,
                        listed,
                        in_place,
                        may_open,
                        replacing: false,
                        listed_stays: false,
                        requests_at_rest: false,
                        refresh_served: RefreshTicket::new(0),
                        last_read: LastRead::NothingRead,
                    };
                    assert_eq!(unpack(pack(snapshot)), snapshot);
                }
            }
        }
    }
    // The handle's three readers decode the same word.
    let (driver, _) = driver_with(NEVER, false);
    send(&driver, found(1, &[ON]));
    send(&driver, completed(2));
    send(&driver, Event::Listed(false));
    let snapshot = driver.snapshot();
    assert_eq!(
        (
            snapshot.state,
            snapshot.listed,
            snapshot.in_place,
            snapshot.may_open
        ),
        (DriverSetup::Unknown, Some(false), true, true)
    );
    assert_eq!(
        (driver.state(), driver.camera_listed()),
        (snapshot.state, snapshot.listed)
    );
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

/// The delegate the shell keeps for the request `id`, if it keeps one.
fn kept_delegate(driver: &Driver, id: u64) -> Option<Retained<Delegate>> {
    lock(&driver.shared.in_flight)
        .iter()
        .find(|f| f.id == id)
        .map(|f| Retained::clone(&f._delegate))
}

/// A driver whose launch request 2 reached its cap with no answer.
fn capped_driver() -> Driver {
    let (driver, _) = driver_with(NEVER, false);
    send(&driver, found(1, &[ON]));
    send(&driver, Event::Timer(Timer::Cap(2)));
    driver
}

#[test]
fn the_delegate_of_a_capped_request_lives_until_its_last_answer() {
    let driver = capped_driver();
    assert!(in_flight_ids(&driver).contains(&2));
    let weak = {
        let kept = kept_delegate(&driver, 2).expect("the capped request is kept");
        objc2::rc::Weak::from_retained(&kept)
    };
    assert!(weak.load().is_some(), "the shell still holds the delegate");
    send(&driver, completed(2));
    assert!(!in_flight_ids(&driver).contains(&2));
    assert!(weak.load().is_none(), "released at its last answer");
}

#[test]
fn a_late_callback_of_a_capped_request_reaches_the_machine() {
    let driver = capped_driver();
    let kept = kept_delegate(&driver, 2).expect("the capped request is kept");
    let request = NSObject::new();
    // SAFETY: the selector is one the delegate defines, with the argument
    // types its method declares; the request argument, which no delegate
    // method uses, is a stand-in.
    unsafe {
        let _: () = msg_send![&*kept, request: &*request, didFinishWithResult: OSSystemExtensionRequestResult::Completed];
    }
    barrier(&driver);
    assert!(!in_flight_ids(&driver).contains(&2), "released");
    assert!(lock(&driver.shared.machine).outstanding.is_empty());
}

#[test]
fn a_late_replacement_question_at_equal_versions_is_answered_cancel() {
    let driver = capped_driver();
    let kept = kept_delegate(&driver, 2).expect("the capped request is kept");
    let request = NSObject::new();
    let existing = Versions::new("12", "0.1.0");
    let bundled = Versions::new("12", "0.1.0");
    // SAFETY: as in `the_delegate_routes_each_method_to_its_fact`: the
    // request is a stand-in no method uses, and `Versions` answers the two
    // getters the callback sends with the bindings' types.
    let action: OSSystemExtensionReplacementAction = unsafe {
        msg_send![&*kept, request: &*request, actionForReplacingExtension: &*existing, withExtension: &*bundled]
    };
    assert_eq!(action, OSSystemExtensionReplacementAction::Cancel);
    assert!(kept.ivars().cancelled.load(Ordering::Acquire));
}

#[test]
fn follow_turns_each_look_into_listed() {
    use super::super::reader_watch::{Follow, Shared as WatchShared};
    use super::super::tests::{alive, following, look};
    use crate::camera::{ReaderCount, Signals};
    use dispatch2::{DispatchQueue, DispatchRetained};

    let device = alive(true);
    let for_follow = Arc::clone(&device);
    let follow: Follow = Arc::new(
        move |signals: &Signals, _: &DispatchRetained<DispatchQueue>| {
            Ok(Some(following(signals, ReaderCount::Known(0), &for_follow)))
        },
    );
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
    // The panic marks the driver broken, but during the launch step that
    // does not open the gate: no second wake.
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(driver.camera_listed(), Some(false));
    assert!(!driver.snapshot().may_open, "the launch step runs");
    send(&driver, found(1, &[]));
    assert_eq!(driver.state(), DriverSetup::NotRequested);
    assert_eq!(calls.load(Ordering::Relaxed), 2, "the next change wakes");
    assert!(driver.snapshot().may_open, "broken, and the step has ended");
}

#[test]
fn a_panicking_bundle_check_ends_the_launch_as_not_installed() {
    fn panicking_here() -> Here {
        panic!("a bundle check that panics");
    }
    let (system, submits) = fake(false);
    let driver = Driver::new(system, NEVER, panicking_here);
    barrier(&driver);
    assert!(driver.launch_step_ended());
    assert_eq!(
        driver.state(),
        DriverSetup::Failed(SetupFailure::NotInstalledBundle)
    );
    assert!(lock(&submits).is_empty(), "nothing is submitted");
    assert!(driver.snapshot().may_open);
    assert!(!driver.snapshot().listed_stays);
}

#[test]
fn a_panic_masks_listed_stays_for_the_rest_of_the_process() {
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
    assert!(
        driver.shared.broken.load(Ordering::Acquire),
        "the wake panicked"
    );
    for event in [found(1, &[ON]), completed(2), found(3, &[ON])] {
        send(&driver, event);
    }
    send(&driver, Event::Listed(true));
    let before = calls.load(Ordering::Relaxed);
    send(&driver, Event::Listed(true));
    assert!(
        lock(&driver.shared.machine).listed_stays(),
        "the machine holds the fact"
    );
    assert!(!driver.snapshot().listed_stays, "masked after the panic");
    assert_eq!(calls.load(Ordering::Relaxed), before, "no change, no wake");
}

#[test]
fn a_panic_while_listed_stays_is_published_clears_it_with_one_wake() {
    // Reads 1 and 3 are submitted; the third read (the refresh's) panics.
    let driver = Driver::new(Panicking::new(3), NEVER, installed);
    barrier(&driver);
    for event in [
        found(1, &[ON]),
        completed(2),
        found(3, &[ON]),
        Event::Listed(true),
        Event::Listed(true),
    ] {
        send(&driver, event);
    }
    let published = driver.snapshot();
    assert!(published.listed_stays && published.may_open);
    let wakes = counted_wakes(&driver);
    // The step panics in its submit, before it publishes: the word still
    // has the bit, which the panic path clears; "may open" was already
    // set, so that path's two changes make one wake.
    driver.refresh();
    barrier(&driver);
    assert!(driver.shared.broken.load(Ordering::Acquire));
    assert!(!driver.snapshot().listed_stays);
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    send(&driver, Event::Listed(true));
    send(&driver, Event::Listed(true));
    assert!(
        !driver.snapshot().listed_stays,
        "for the rest of the process"
    );
    assert_eq!(wakes.load(Ordering::Relaxed), 1, "nothing else changed");
}

#[test]
fn a_panic_makes_requests_not_at_rest_for_the_rest_of_the_process() {
    // The first two reads submitted (ids 1 and 3) go through; the third,
    // the refresh's read 4, panics in its submit.
    let driver = Driver::new(Panicking::new(3), NEVER, installed);
    barrier(&driver);
    for event in [found(1, &[ON]), completed(2), found(3, &[ON])] {
        send(&driver, event);
    }
    let published = driver.snapshot();
    assert!(published.requests_at_rest && published.may_open);
    let wakes = counted_wakes(&driver);
    driver.refresh();
    barrier(&driver);
    assert!(driver.shared.broken.load(Ordering::Acquire));
    assert!(!driver.snapshot().requests_at_rest);
    assert_eq!(wakes.load(Ordering::Relaxed), 1, "the panic's own wake");
    assert!(
        lock(&driver.shared.machine).quiet(),
        "the machine holds the fact"
    );
    send(&driver, Event::Listed(true));
    assert_eq!(wakes.load(Ordering::Relaxed), 2, "listed changed");
    assert!(
        !driver.snapshot().requests_at_rest,
        "for the rest of the process"
    );
}

#[test]
fn wake_is_called_when_only_listed_stays_flips() {
    let (driver, _) = driver_with(NEVER, false);
    send(&driver, found(1, &[ON]));
    send(&driver, Event::Listed(true));
    send(&driver, completed(2));
    send(&driver, found(3, &[ON]));
    send(&driver, Event::Listed(true));
    assert_eq!(driver.state(), DriverSetup::Approved);
    assert!(!driver.snapshot().listed_stays, "one look so far");
    let wakes = counted_wakes(&driver);
    let before = driver.snapshot();
    send(&driver, Event::Listed(true));
    let after = driver.snapshot();
    assert_eq!(
        after,
        SetupSnapshot {
            listed_stays: true,
            ..before
        },
        "only the fact changed"
    );
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    driver.request();
    barrier(&driver);
    assert!(!driver.snapshot().listed_stays);
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
}

#[test]
fn the_published_snapshot_carries_listed_stays() {
    let (driver, _) = driver_with(NEVER, false);
    for event in [
        found(1, &[ON]),
        completed(2),
        found(3, &[ON]),
        Event::Listed(true),
        Event::Listed(true),
    ] {
        send(&driver, event);
    }
    assert!(driver.snapshot().listed_stays);
}

#[test]
fn a_look_taken_in_after_the_read_but_made_before_it_does_not_count_alone() {
    use super::super::reader_watch::{Follow, Shared as WatchShared};
    use super::super::tests::{alive, following, look as watch_look};
    use crate::camera::{ReaderCount, Signals};
    use dispatch2::{DispatchQueue, DispatchRetained};

    let device = alive(true);
    let for_follow = Arc::clone(&device);
    let follow: Follow = Arc::new(
        move |signals: &Signals, _: &DispatchRetained<DispatchQueue>| {
            Ok(Some(following(signals, ReaderCount::Known(0), &for_follow)))
        },
    );
    // Built without `start`, so no look and no tick runs but the test's.
    let watch = Supervisor {
        shared: Arc::new(WatchShared::new(follow)),
    };
    let (driver, _) = driver_with(NEVER, false);
    send(&driver, found(1, &[ON]));
    send(&driver, completed(2));
    // Made while read 3 is in flight, before its answer.
    watch_look(&watch);
    send(&driver, found(3, &[ON]));
    // The hook-up replays that look: taken in after the read's answer.
    driver.follow(&watch);
    watch.shared.work.exec_sync(|| ());
    barrier(&driver);
    assert_eq!(driver.camera_listed(), Some(true));
    assert!(!driver.snapshot().listed_stays, "one look, made too early");
    watch_look(&watch);
    barrier(&driver);
    assert!(driver.snapshot().listed_stays);
}

#[test]
fn the_clock_exit_opens_may_open_and_listed_stays_is_false() {
    let limit_passed = Bounds {
        wait: Duration::ZERO,
        ..NEVER
    };
    let (driver, _) = driver_with(limit_passed, false);
    send(&driver, found(1, &[ON]));
    send(&driver, Event::Listed(true));
    send(&driver, Event::Listed(true));
    let snapshot = driver.snapshot();
    assert!(snapshot.may_open, "by the clock");
    assert!(!snapshot.listed_stays, "the launch request never answered");
}

#[test]
fn a_panic_during_the_launch_step_opens_only_at_the_limit() {
    let within = Driver::new(Panicking::new(1), NEVER, installed);
    barrier(&within);
    assert!(!within.snapshot().may_open, "the system's answer may come");
    let limit_passed = Bounds {
        wait: Duration::ZERO,
        ..NEVER
    };
    let at_once = Driver::new(Panicking::new(1), limit_passed, installed);
    barrier(&at_once);
    assert!(at_once.snapshot().may_open, "the limit passed");
}

/// A `System` whose reads from the `from`th on panic, as a fault inside a
/// step would.
struct Panicking {
    from: usize,
    reads: AtomicUsize,
}

impl Panicking {
    fn new(from: usize) -> Box<Panicking> {
        Box::new(Panicking {
            from,
            reads: AtomicUsize::new(0),
        })
    }
}

impl System for Panicking {
    fn submit_read(&self, _: &DispatchQueue, reply: Reply) -> Option<InFlight> {
        let read = self.reads.fetch_add(1, Ordering::Relaxed) + 1;
        assert!(read < self.from, "a submit that panics");
        Some(InFlight::new(reply.id, None, Delegate::new(reply)))
    }

    fn submit_activation(&self, _: &DispatchQueue, reply: Reply) -> Option<InFlight> {
        Some(InFlight::new(reply.id, None, Delegate::new(reply)))
    }

    fn observe(&self, _: &DispatchQueue, _: Tell) -> Option<Observation> {
        None
    }

    fn ensure_start_agent(&self) {}
}

#[test]
fn a_panic_after_the_launch_opens_the_gate() {
    let driver = Driver::new(Panicking::new(2), NEVER, installed);
    barrier(&driver);
    let wakes = counted_wakes(&driver);
    send(&driver, found(1, &[OFF]));
    assert!(!driver.snapshot().may_open, "ended, not in place");
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    driver.refresh();
    barrier(&driver);
    let snapshot = driver.snapshot();
    assert!(snapshot.may_open);
    assert_eq!(snapshot.state, DriverSetup::AwaitingApproval);
    assert_eq!(wakes.load(Ordering::Relaxed), 2, "the panic's own wake");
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
    let at_once = Driver::new(Panicking::new(1), limit_passed, installed);
    let within = Driver::new(Panicking::new(1), NEVER, installed);
    barrier(&at_once);
    barrier(&within);
    assert!(at_once.launch_step_ended(), "the limit has passed");
    assert!(!at_once.wait_launch_step(), "the step itself did not end");
    assert!(!within.launch_step_ended(), "within the limit");
}

/// Held by the test that holds the setup queue up; `held_installed` waits
/// for it, as a bundle check stuck in a system call would.
static HELD: Mutex<()> = Mutex::new(());

fn held_installed() -> Here {
    drop(lock(&HELD));
    installed()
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

/// Before its launch step has ended, a driver publishes `Unknown`, never
/// `NotApplicable`: readers take `NotApplicable` to mean this system has
/// no camera extension, so nothing to wait for.
#[test]
fn a_driver_publishes_unknown_before_its_launch_step_has_ended() {
    let held = lock(&HELD);
    let (system, _) = fake(false);
    let driver = Driver::new(system, NEVER, held_installed);
    assert!(!driver.launch_step_ended(), "held, and within the limit");
    assert_eq!(
        driver.snapshot(),
        SetupSnapshot {
            state: DriverSetup::Unknown,
            listed: None,
            in_place: false,
            may_open: false,
            replacing: false,
            listed_stays: false,
            requests_at_rest: false,
            refresh_served: RefreshTicket::new(0),
            last_read: LastRead::NothingRead,
        }
    );
    assert_eq!(driver.state(), DriverSetup::Unknown);
    assert_eq!(driver.camera_listed(), None);
    drop(held);
    barrier(&driver);
}

// --- requests asked and not yet stepped --------------------------------------

/// Queues a block that holds the driver's queue until the returned sender
/// sends, or `HOLD` has passed; returns at once, with the receiver told
/// when the block runs.
fn queue_hold(driver: &Driver) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered, blocked) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    driver.shared.queue.exec_async(move || {
        let _ = entered.send(());
        let _ = released.recv_timeout(HOLD);
    });
    (blocked, release)
}

/// `queue_hold`, returning once the block runs.
fn hold_queue(driver: &Driver) -> mpsc::Sender<()> {
    let (blocked, release) = queue_hold(driver);
    assert_eq!(blocked.recv_timeout(HOLD), Ok(()));
    release
}

fn stepped_a_request(driver: &Driver) -> bool {
    stepped_requests(driver) > 0
}

fn stepped_requests(driver: &Driver) -> usize {
    lock(&driver.shared.seen)
        .iter()
        .filter(|e| **e == Event::Request)
        .count()
}

#[test]
fn two_requests_keep_requests_at_rest_false_until_both_are_stepped() {
    let (driver, submits) = driver_with(NEVER, false);
    send(&driver, found(1, &[]));
    assert!(driver.snapshot().requests_at_rest);
    // On the queue: hold A, request 1, hold B, request 2.
    let release_a = hold_queue(&driver);
    driver.request();
    let (entered_b, release_b) = queue_hold(&driver);
    driver.request();
    assert_eq!(driver.shared.asked.load(Ordering::Acquire), 2);
    assert!(!driver.snapshot().requests_at_rest);
    assert_eq!(stepped_requests(&driver), 0);
    assert_eq!(*lock(&submits), [(Kind::Read, 1)]);
    // Request 1 is stepped and submits activation 2; request 2 waits.
    release_a.send(()).unwrap();
    assert_eq!(entered_b.recv_timeout(HOLD), Ok(()));
    assert_eq!(stepped_requests(&driver), 1);
    assert_eq!(driver.shared.asked.load(Ordering::Acquire), 1);
    assert!(!driver.snapshot().requests_at_rest, "request 2 is asked");
    assert_eq!(*lock(&submits), [(Kind::Read, 1), (Kind::Activation, 2)]);
    // Request 2 finds activation 2 alive and submits nothing.
    release_b.send(()).unwrap();
    barrier(&driver);
    assert_eq!(stepped_requests(&driver), 2);
    assert_eq!(driver.shared.asked.load(Ordering::Acquire), 0);
    assert_eq!(*lock(&submits), [(Kind::Read, 1), (Kind::Activation, 2)]);
    assert!(!driver.snapshot().requests_at_rest, "alive at the system");
    send(&driver, completed(2));
    assert!(driver.snapshot().requests_at_rest);
}

#[test]
fn a_second_request_keeps_requests_at_rest_false_after_the_first_changed_nothing() {
    let (system, submits) = fake(false);
    let driver = Driver::new(system, NEVER, not_installed);
    barrier(&driver);
    assert!(driver.snapshot().requests_at_rest);
    // On the queue: hold A, request 1, hold B, request 2.
    let release_a = hold_queue(&driver);
    driver.request();
    let (entered_b, release_b) = queue_hold(&driver);
    driver.request();
    // Request 1 is stepped and changes nothing; request 2 waits.
    release_a.send(()).unwrap();
    assert_eq!(entered_b.recv_timeout(HOLD), Ok(()));
    assert_eq!(stepped_requests(&driver), 1);
    assert!(
        !driver.snapshot().requests_at_rest,
        "request 2 is asked and not stepped"
    );
    release_b.send(()).unwrap();
    barrier(&driver);
    assert_eq!(stepped_requests(&driver), 2);
    assert!(driver.snapshot().requests_at_rest);
    assert!(lock(&submits).is_empty());
}

#[test]
fn a_driver_shows_requests_at_rest_when_its_launch_has_ended() {
    let (driver, _) = driver_with(NEVER, false);
    assert!(!driver.snapshot().requests_at_rest, "the launch read runs");
    send(&driver, found(1, &[]));
    assert!(driver.snapshot().requests_at_rest);
}

#[test]
fn a_posted_request_makes_requests_at_rest_false_before_its_step_runs() {
    let (driver, submits) = driver_with(NEVER, false);
    send(&driver, found(1, &[]));
    assert!(driver.snapshot().requests_at_rest);
    let release = hold_queue(&driver);
    driver.request();
    assert!(
        !driver.snapshot().requests_at_rest,
        "asked, not yet stepped"
    );
    assert!(!stepped_a_request(&driver));
    assert_eq!(*lock(&submits), [(Kind::Read, 1)]);
    release.send(()).unwrap();
    barrier(&driver);
    assert_eq!(*lock(&submits), [(Kind::Read, 1), (Kind::Activation, 2)]);
    assert!(!driver.snapshot().requests_at_rest, "alive at the system");
    send(&driver, completed(2));
    assert!(driver.snapshot().requests_at_rest);
}

#[test]
fn a_request_that_submits_nothing_wakes_when_it_has_been_stepped() {
    let (system, submits) = fake(false);
    let driver = Driver::new(system, NEVER, not_installed);
    barrier(&driver);
    assert!(driver.snapshot().requests_at_rest);
    let wakes = counted_wakes(&driver);
    let release = hold_queue(&driver);
    driver.request();
    assert!(
        !driver.snapshot().requests_at_rest,
        "asked, not yet stepped"
    );
    assert!(!stepped_a_request(&driver));
    release.send(()).unwrap();
    barrier(&driver);
    assert!(stepped_a_request(&driver));
    assert!(driver.snapshot().requests_at_rest);
    assert_eq!(wakes.load(Ordering::Relaxed), 1, "no word changed");
    assert!(lock(&submits).is_empty());
}

#[test]
fn an_event_stepped_without_a_call_lowers_no_count() {
    let (driver, submits) = driver_with(NEVER, false);
    send(&driver, found(1, &[]));
    send(&driver, Event::Request);
    send(&driver, completed(2));
    assert!(
        driver.snapshot().requests_at_rest,
        "a count lowered without a raise would wrap"
    );
    driver.request();
    barrier(&driver);
    assert!(!driver.snapshot().requests_at_rest);
    let activation = lock(&submits).last().map_or(0, |&(_, id)| id);
    send(&driver, completed(activation));
    assert!(driver.snapshot().requests_at_rest);
}

/// A `System` whose activations block its queue until the test releases
/// it, bounded by `HOLD`; it says when it blocks. Reads answer nothing.
struct HeldActivation {
    entered: Mutex<mpsc::Sender<()>>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl System for HeldActivation {
    fn submit_read(&self, _: &DispatchQueue, reply: Reply) -> Option<InFlight> {
        Some(InFlight::new(reply.id, None, Delegate::new(reply)))
    }

    fn submit_activation(&self, _: &DispatchQueue, reply: Reply) -> Option<InFlight> {
        let _ = lock(&self.entered).send(());
        let _ = lock(&self.release).recv_timeout(HOLD);
        Some(InFlight::new(reply.id, None, Delegate::new(reply)))
    }

    fn observe(&self, _: &DispatchQueue, _: Tell) -> Option<Observation> {
        None
    }

    fn ensure_start_agent(&self) {}
}

#[test]
fn a_request_at_the_system_is_not_at_rest_while_its_step_runs() {
    let (entered, blocked) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let system = Box::new(HeldActivation {
        entered: Mutex::new(entered),
        release: Mutex::new(released),
    });
    let driver = Driver::new(system, NEVER, installed);
    barrier(&driver);
    // No switched-on copy: the launch submits no activation.
    send(&driver, found(1, &[]));
    assert!(driver.snapshot().requests_at_rest);
    driver.request();
    assert_eq!(blocked.recv_timeout(HOLD), Ok(()));
    assert!(
        !driver.snapshot().requests_at_rest,
        "the step is in its submit"
    );
    release.send(()).unwrap();
    barrier(&driver);
    assert!(!driver.snapshot().requests_at_rest, "alive at the system");
    send(&driver, completed(2));
    assert!(driver.snapshot().requests_at_rest);
}

#[test]
fn a_request_the_system_does_not_take_wakes_again_when_its_count_returns_to_zero() {
    // The launch read is not submitted: the launch step ends at once.
    let (driver, submits) = driver_with(NEVER, true);
    assert!(driver.snapshot().requests_at_rest);
    let wakes = counted_wakes(&driver);
    driver.request();
    barrier(&driver);
    // The activation, and the read its end asks for, both refused.
    assert_eq!(
        *lock(&submits),
        [(Kind::Read, 1), (Kind::Activation, 2), (Kind::Read, 3)]
    );
    assert_eq!(driver.state(), DriverSetup::Failed(SetupFailure::Other));
    // One wake from the step's publication, made while the call was still
    // counted; one when the count returned to zero.
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
    assert!(driver.snapshot().requests_at_rest);
}

#[test]
fn a_panicking_wake_when_the_asked_count_returns_to_zero_does_not_end_the_process() {
    let (system, _) = fake(false);
    let driver = Driver::new(system, NEVER, not_installed);
    barrier(&driver);
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    driver.set_wake(Arc::new(move || {
        assert!(
            counted.fetch_add(1, Ordering::Relaxed) > 0,
            "the first wake panics"
        );
    }));
    driver.request();
    barrier(&driver);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert!(!driver.shared.broken.load(Ordering::Acquire));
    assert!(driver.snapshot().requests_at_rest);
    send(&driver, Event::Listed(false));
    assert_eq!(calls.load(Ordering::Relaxed), 2, "the next change wakes");
    assert!(
        driver.snapshot().requests_at_rest,
        "a broken driver would mask it"
    );
}

// --- may open by the clock, and the observer --------------------------------

#[test]
fn a_launch_step_that_never_ends_may_open_at_its_limit() {
    let limit_passed = Bounds {
        wait: Duration::ZERO,
        ..NEVER
    };
    let (driver, _) = driver_with(limit_passed, false);
    let snapshot = driver.snapshot();
    assert_eq!(
        (snapshot.state, snapshot.in_place, snapshot.may_open),
        (DriverSetup::Unknown, false, true)
    );
    let (within, _) = driver_with(NEVER, false);
    assert!(!within.snapshot().may_open);
}

/// A `System` whose `at`th read blocks its queue until the test releases
/// it, as a system call that does not return would. It says when it
/// blocks. Both waits are bounded by `HOLD`, which a passing run never
/// reaches.
struct Blocking {
    at: usize,
    reads: AtomicUsize,
    entered: Mutex<mpsc::Sender<()>>,
    release: Mutex<mpsc::Receiver<()>>,
}

const HOLD: Duration = Duration::from_millis(300);

/// The driver, the receiver told when the queue blocks, and the sender
/// that releases it.
fn blocking(at: usize, bounds: Bounds) -> (Driver, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered, blocked) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let system = Box::new(Blocking {
        at,
        reads: AtomicUsize::new(0),
        entered: Mutex::new(entered),
        release: Mutex::new(released),
    });
    (Driver::new(system, bounds, installed), blocked, release)
}

impl System for Blocking {
    fn submit_read(&self, _: &DispatchQueue, reply: Reply) -> Option<InFlight> {
        if self.reads.fetch_add(1, Ordering::Relaxed) + 1 == self.at {
            let _ = lock(&self.entered).send(());
            let _ = lock(&self.release).recv_timeout(HOLD);
        }
        Some(InFlight::new(reply.id, None, Delegate::new(reply)))
    }

    fn submit_activation(&self, _: &DispatchQueue, reply: Reply) -> Option<InFlight> {
        Some(InFlight::new(reply.id, None, Delegate::new(reply)))
    }

    fn observe(&self, _: &DispatchQueue, _: Tell) -> Option<Observation> {
        None
    }

    fn ensure_start_agent(&self) {}
}

#[test]
fn a_queue_held_after_the_launch_may_open_at_the_limit() {
    let limit_passed = Bounds {
        wait: Duration::ZERO,
        ..NEVER
    };
    for (bounds, opens) in [(limit_passed, true), (NEVER, false)] {
        let (driver, blocked, release) = blocking(2, bounds);
        barrier(&driver);
        send(&driver, found(1, &[OFF]));
        assert!(!driver.snapshot().may_open, "the step ended by itself");
        driver.refresh();
        assert_eq!(blocked.recv_timeout(HOLD), Ok(()));
        assert_eq!(driver.snapshot().may_open, opens, "{bounds:?}");
        release.send(()).unwrap();
        barrier(&driver);
        assert_eq!(driver.snapshot().may_open, opens, "{bounds:?}");
    }
}

#[test]
fn a_clock_exit_keeps_may_open_after_the_step_ends() {
    let limit_passed = Bounds {
        wait: Duration::ZERO,
        ..NEVER
    };
    let (driver, blocked, release) = blocking(1, limit_passed);
    assert_eq!(blocked.recv_timeout(HOLD), Ok(()));
    assert!(driver.snapshot().may_open, "held past the limit");
    release.send(()).unwrap();
    barrier(&driver);
    send(&driver, found(1, &[OFF]));
    let snapshot = driver.snapshot();
    assert_eq!(snapshot.state, DriverSetup::AwaitingApproval);
    assert!(!snapshot.in_place);
    assert!(snapshot.may_open, "a clock exit never goes back");
    assert!(
        !lock(&driver.shared.machine).opened,
        "the machine's own latch"
    );
}

#[test]
fn the_observer_is_registered_once_and_its_notice_is_queued() {
    let (system, submits, tells) = fake_observed(false, true);
    let driver = Driver::new(system, NEVER, installed);
    barrier(&driver);
    send(&driver, found(1, &[OFF]));
    send(&driver, Event::Refresh);
    send(&driver, Event::Listed(false));
    assert_eq!(lock(&tells).len(), 1);
    assert!(lock(&driver.shared.observation).is_some());
    let before = lock(&submits).len();
    // The system's thread: the notice is queued, not stepped inline.
    std::thread::scope(|scope| {
        scope.spawn(|| (lock(&tells)[0])());
    });
    barrier(&driver);
    assert!(lock(&driver.shared.seen).contains(&Event::Observed));
    assert_eq!(lock(&submits).len(), before, "a read was still alive");
    assert_eq!(lock(&tells).len(), 1, "registered once");
    let gone = Arc::downgrade(&driver.shared);
    drop(driver);
    assert!(
        gone.upgrade().is_none(),
        "the notice holds the driver weakly"
    );
    (lock(&tells)[0])();
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirement; the class adds no
    // `Drop`; its ivar is a `String`.
    #[unsafe(super(NSObject))]
    #[thread_kind = AllocAnyThread]
    #[name = "GarimTestSetupExtensionInfo"]
    #[ivars = String]
    struct Identified;

    // The one getter of `OSSystemExtensionInfo` the observer reads.
    impl Identified {
        #[unsafe(method_id(bundleIdentifier))]
        fn bundle_identifier(&self) -> Retained<NSString> {
            NSString::from_str(self.ivars())
        }
    }
);

#[test]
fn the_observer_tells_only_of_garims_extension() {
    if !objc2::available!(macos = 15.1) {
        return;
    }
    let told = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&told);
    let observer = Observer::new(Box::new(move || {
        counted.fetch_add(1, Ordering::Relaxed);
    }));
    let info = |identifier: &str| {
        let allocated = Identified::alloc().set_ivars(identifier.to_owned());
        // SAFETY: the ivars are set before `NSObject`'s designated
        // initialiser runs, which `define_class!` requires.
        let info: Retained<Identified> = unsafe { msg_send![super(allocated), init] };
        info
    };
    let ours = info(EXTENSION_ID);
    let other = info("me.netwalk.garim.test-other-extension");
    // SAFETY: each selector is one the class defines, with an object
    // argument; the stand-in answers the only message the observer sends
    // it, `bundleIdentifier`, with the type the bindings declare (`NSString`,
    // non-null).
    unsafe {
        let _: () = msg_send![&*observer, systemExtensionWillBecomeEnabled: &*ours];
        let _: () = msg_send![&*observer, systemExtensionWillBecomeDisabled: &*ours];
        let _: () = msg_send![&*observer, systemExtensionWillBecomeInactive: &*ours];
        let _: () = msg_send![&*observer, systemExtensionWillBecomeEnabled: &*other];
    }
    assert_eq!(told.load(Ordering::Relaxed), 3);
}

#[test]
fn no_observer_is_not_an_error() {
    let (system, submits, tells) = fake_observed(false, false);
    let driver = Driver::new(system, NEVER, installed);
    barrier(&driver);
    assert_eq!(lock(&tells).len(), 1, "asked once");
    assert!(lock(&driver.shared.observation).is_none());
    send(&driver, found(1, &[OFF]));
    driver.refresh();
    barrier(&driver);
    assert_eq!(driver.state(), DriverSetup::AwaitingApproval);
    assert_eq!(*lock(&submits), [(Kind::Read, 1), (Kind::Read, 2)]);
}

#[test]
fn the_published_sequences() {
    type Row = (DriverSetup, Option<bool>, bool, bool);
    fn row(driver: &Driver) -> Row {
        let s = driver.snapshot();
        (s.state, s.listed, s.in_place, s.may_open)
    }
    /// Sends each event and returns the facts and the wake count after it.
    fn run(driver: &Driver, events: Vec<Event>) -> Vec<(Row, usize)> {
        let wakes = counted_wakes(driver);
        events
            .into_iter()
            .map(|event| {
                send(driver, event);
                (row(driver), wakes.load(Ordering::Relaxed))
            })
            .collect()
    }
    use DriverSetup::{Approved, ApprovedNotVisible, AwaitingApproval, Finding, NotRequested};
    use DriverSetup::{Failed, Unknown};
    let (f, t) = (false, true);

    // (i) A first install: the button, the approval, the first look.
    let (driver, _) = driver_with(NEVER, false);
    assert_eq!(row(&driver), (Unknown, None, f, f));
    let first = run(
        &driver,
        vec![
            found(1, &[]),
            Event::Request,
            Event::NeedsApproval { id: 2 },
            found(3, &[OFF]),
            completed(2),
            Event::Listed(false),
            found(4, &[ON]),
            Event::Listed(false),
            found(5, &[ON]),
            Event::Timer(Timer::Settle(1)),
        ],
    );
    // Row 1, the request: only "requests at rest" turns false, and wakes;
    // row 4, its completion, turns it true in a step that wakes anyway.
    assert_eq!(
        first,
        [
            ((NotRequested, None, f, f), 1),
            ((NotRequested, None, f, f), 2),
            ((AwaitingApproval, None, f, f), 3),
            ((AwaitingApproval, None, f, f), 3),
            ((Finding, None, t, t), 4),
            ((Finding, Some(false), t, t), 5),
            ((Finding, Some(false), t, t), 5),
            ((Finding, Some(false), t, t), 5),
            ((Finding, Some(false), t, t), 5),
            ((ApprovedNotVisible, Some(false), t, t), 6),
        ]
    );
    // (i), the camera listed at the first look.
    let (driver, _) = driver_with(NEVER, false);
    let listed = run(
        &driver,
        vec![
            found(1, &[]),
            Event::Request,
            completed(2),
            Event::Listed(true),
        ],
    );
    // One more from row 1, the request, as above.
    assert_eq!(listed[2], ((Finding, None, t, t), 3));
    assert_eq!(listed[3], ((Approved, Some(true), t, t), 4));

    // (ii) and (iii): the launch finds the copy on; its request completes
    // (an update's replacement answers before the step ends, the same way).
    let (driver, _) = driver_with(NEVER, false);
    let ordinary = run(
        &driver,
        vec![found(1, &[ON]), completed(2), Event::Listed(true)],
    );
    assert_eq!(
        ordinary,
        [
            ((Unknown, None, t, f), 1),
            ((Unknown, None, t, t), 2),
            ((Approved, Some(true), t, t), 3),
        ]
    );

    // (iv) Off and on under a running host: no `Finding`.
    let off_and_on = run(
        &driver,
        vec![
            found(3, &[ON]),
            Event::Listed(false),
            found(4, &[OFF]),
            Event::Refresh,
            found(5, &[ON]),
        ],
    );
    assert_eq!(
        off_and_on,
        [
            ((Approved, Some(true), t, t), 0),
            ((Unknown, Some(false), t, t), 1),
            ((AwaitingApproval, Some(false), f, t), 2),
            ((AwaitingApproval, Some(false), f, t), 2),
            ((Unknown, Some(false), t, t), 3),
        ]
    );

    // (iv') Off before the launch, switched on while held.
    let (driver, _) = driver_with(NEVER, false);
    let held = run(
        &driver,
        vec![found(1, &[OFF]), Event::Refresh, found(2, &[ON])],
    );
    assert_eq!(
        held,
        [
            ((AwaitingApproval, None, f, f), 1),
            ((AwaitingApproval, None, f, f), 1),
            ((Finding, None, t, t), 2),
        ]
    );

    // (v) Reads fail from the launch.
    let (driver, _) = driver_with(NEVER, false);
    let failing = run(
        &driver,
        vec![
            failed(1, 1),
            Event::Timer(Timer::Retry(1)),
            failed(2, 1),
            Event::Timer(Timer::Retry(2)),
            failed(3, 1),
            Event::Listed(true),
        ],
    );
    let unreadable = Failed(SetupFailure::StateUnreadable);
    // Row 0: the failed launch read ends the launch step with the state
    // unchanged; only "requests at rest" turns true, and wakes.
    assert_eq!(
        failing,
        [
            ((Unknown, None, f, f), 1),
            ((Unknown, None, f, f), 1),
            ((Unknown, None, f, f), 1),
            ((Unknown, None, f, f), 1),
            ((unreadable, None, f, t), 2),
            ((Approved, Some(true), f, t), 3),
        ]
    );
}

// --- what the driver logs ---------------------------------------------------

/// Records the events logged on a thread that asked to be recorded, with
/// their level and message. One subscriber serves the whole test process,
/// installed as the global default on first use, as
/// `garim-capture/src/macos/tests/log_count.rs` and `windows/tests.rs` do:
/// a per-thread subscriber lets another thread (the shell tests step the
/// machine on a dispatch queue's thread) cache a callsite as never enabled
/// (tokio-rs/tracing issues 3611 and 2874). Those helpers only count
/// warnings; these tests need the text, and DEBUG too, so this keeps both.
pub(in crate::macos) mod log_record {
    use std::cell::{Cell, RefCell};
    use std::fmt;
    use std::sync::OnceLock;

    use tracing::field::{Field, Visit};
    use tracing::level_filters::LevelFilter;
    use tracing::{Event, Level, Metadata, Subscriber, span};

    thread_local! {
        static RECORDING: Cell<bool> = const { Cell::new(false) };
        static LINES: RefCell<Vec<(Level, String)>> = const { RefCell::new(Vec::new()) };
    }

    static INSTALLED: OnceLock<bool> = OnceLock::new();

    /// Runs `body` and returns the events logged on THIS thread while it
    /// ran, DEBUG and above, in order; other threads' events are not kept.
    ///
    /// Panics if another global subscriber was installed first, and if this
    /// thread is already recording.
    pub(in crate::macos) fn logged(body: impl FnOnce()) -> Vec<(Level, String)> {
        let installed = *INSTALLED
            .get_or_init(|| tracing::subscriber::set_global_default(RecordOnThread).is_ok());
        assert!(
            installed,
            "another global tracing subscriber was installed first"
        );
        // Repairs a callsite left "never" by a `register()` that overlapped
        // the first install, as `log_count.rs` does.
        tracing::callsite::rebuild_interest_cache();
        assert!(!RECORDING.with(Cell::get), "this thread already records");
        LINES.with(|lines| lines.borrow_mut().clear());
        let recording = Recording::start();
        body();
        drop(recording);
        LINES.with(RefCell::take)
    }

    /// Ends this thread's recording when dropped, a panic in the body
    /// included.
    struct Recording;

    impl Recording {
        fn start() -> Recording {
            RECORDING.with(|recording| recording.set(true));
            Recording
        }
    }

    impl Drop for Recording {
        fn drop(&mut self) {
            let _ = RECORDING.try_with(|recording| recording.set(false));
        }
    }

    /// The `message` field; `info!("{text}")` hands it over as format
    /// arguments, which reach `record_debug`.
    struct Message(String);

    impl Visit for Message {
        fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
            if field.name() == "message" {
                self.0 = format!("{value:?}");
            }
        }
    }

    /// Interested in DEBUG and above on every thread (an answer that
    /// depended on the thread would be cached for all of them); records on
    /// recording threads only, and decides that before it visits a field,
    /// so a thread that is not recording formats nothing.
    struct RecordOnThread;

    impl Subscriber for RecordOnThread {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            *metadata.level() <= Level::DEBUG
        }
        fn max_level_hint(&self) -> Option<LevelFilter> {
            Some(LevelFilter::DEBUG)
        }
        fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }
        fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
        fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
        fn event(&self, event: &Event<'_>) {
            // `try_with`: an event logged while the thread's locals are
            // torn down is dropped, not a panic.
            if !RECORDING.try_with(Cell::get).unwrap_or(false) {
                return;
            }
            let mut message = Message(String::new());
            event.record(&mut message);
            let line = (*event.metadata().level(), message.0);
            let _ = LINES.try_with(|lines| lines.borrow_mut().push(line));
        }
        fn enter(&self, _: &span::Id) {}
        fn exit(&self, _: &span::Id) {}
    }
}

// --- the fresh read: tickets of `refresh` -------------------------------------

/// The served ticket and the outcome of one snapshot.
fn served(driver: &Driver) -> (RefreshTicket, LastRead) {
    let snapshot = driver.snapshot();
    (snapshot.refresh_served, snapshot.last_read)
}

/// The id of the read submitted last.
fn last_read_id(submits: &Submits) -> u64 {
    lock(submits)
        .iter()
        .rev()
        .find(|&&(kind, _)| kind == Kind::Read)
        .map_or(0, |&(_, id)| id)
}

#[test]
fn tickets_rise_by_one_and_compare() {
    let (driver, _) = driver_with(NEVER, false);
    let start = driver.snapshot().refresh_served;
    let first = driver.refresh();
    let second = driver.refresh();
    barrier(&driver);
    assert!(first > start, "the first ticket is not served at start");
    assert!(second > first);
    assert_eq!(
        (first, second),
        (RefreshTicket::new(1), RefreshTicket::new(2))
    );
}

#[test]
fn a_ticket_is_served_when_the_read_it_asked_for_has_ended() {
    let (driver, submits) = driver_with(NEVER, false);
    send(&driver, found(1, &[]));
    let ticket = driver.refresh();
    barrier(&driver);
    let read = last_read_id(&submits);
    assert_eq!(read, 2);
    assert!(served(&driver).0 < ticket, "the read is in flight");
    send(&driver, found(read, &[]));
    assert_eq!(served(&driver), (ticket, LastRead::Answered));
}

#[test]
fn a_ticket_taken_while_a_read_is_alive_is_not_served_by_that_read() {
    let (driver, submits) = driver_with(NEVER, false);
    // The launch read is alive at the call.
    let ticket = driver.refresh();
    barrier(&driver);
    send(&driver, found(1, &[]));
    assert!(served(&driver).0 < ticket, "read 1 was alive at the call");
    let read = last_read_id(&submits);
    assert_eq!(read, 2, "one more read was submitted after it");
    send(&driver, found(read, &[]));
    assert_eq!(served(&driver), (ticket, LastRead::Answered));
}

#[test]
fn a_ticket_taken_while_a_read_is_being_submitted_is_not_served_by_it() {
    let (driver, entered, release) = blocking(2, NEVER);
    barrier(&driver);
    send(&driver, found(1, &[]));
    let first = driver.refresh();
    assert_eq!(
        entered.recv_timeout(HOLD),
        Ok(()),
        "read 2 is being submitted"
    );
    let second = driver.refresh();
    release.send(()).unwrap();
    barrier(&driver);
    send(&driver, found(2, &[]));
    assert_eq!(served(&driver), (first, LastRead::Answered));
    assert!(
        served(&driver).0 < second,
        "taken while read 2 was at the system"
    );
    send(&driver, found(3, &[]));
    assert_eq!(served(&driver), (second, LastRead::Answered));
}

#[test]
fn a_failed_read_serves_its_ticket_as_failed() {
    let (driver, submits) = driver_with(NEVER, false);
    send(&driver, found(1, &[]));
    let ticket = driver.refresh();
    barrier(&driver);
    send(&driver, failed(last_read_id(&submits), 1));
    assert_eq!(served(&driver), (ticket, LastRead::Failed));
}

#[test]
fn a_read_the_system_does_not_take_serves_its_ticket_as_failed() {
    let (driver, submits) = driver_with(NEVER, true);
    let ticket = driver.refresh();
    barrier(&driver);
    assert_eq!(*lock(&submits), [(Kind::Read, 1), (Kind::Read, 2)]);
    assert_eq!(served(&driver), (ticket, LastRead::Failed));
}

#[test]
fn a_read_out_of_its_bound_serves_its_ticket_as_failed() {
    let (driver, submits) = driver_with(NEVER, false);
    send(&driver, found(1, &[]));
    let ticket = driver.refresh();
    barrier(&driver);
    let read = last_read_id(&submits);
    send(&driver, Event::Timer(Timer::ReadBound(read)));
    assert_eq!(served(&driver), (ticket, LastRead::Failed));
}

#[test]
fn a_read_that_answers_the_same_serves_its_ticket_and_wakes() {
    let (driver, submits) = driver_with(NEVER, false);
    send(&driver, found(1, &[]));
    let ticket = driver.refresh();
    barrier(&driver);
    let before = driver.shared.word.load(Ordering::Acquire);
    let wakes = counted_wakes(&driver);
    send(&driver, found(last_read_id(&submits), &[]));
    assert_eq!(
        driver.shared.word.load(Ordering::Acquire),
        before,
        "the word did not change"
    );
    assert_eq!(served(&driver), (ticket, LastRead::Answered));
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
}

#[test]
fn a_read_with_no_ticket_waiting_and_the_same_answer_wakes_nobody() {
    let (driver, submits) = driver_with(NEVER, false);
    send(&driver, found(1, &[]));
    // A reported change asks a read; no refresh was called.
    send(&driver, Event::Observed);
    let read = last_read_id(&submits);
    assert_eq!(read, 2);
    let wakes = counted_wakes(&driver);
    send(&driver, found(read, &[]));
    assert_eq!(wakes.load(Ordering::Relaxed), 0);
    assert_eq!(served(&driver), (RefreshTicket::new(0), LastRead::Answered));
}

#[test]
fn an_activation_that_ends_does_not_serve_a_ticket_waiting_for_a_read() {
    let (driver, submits) = driver_with(NEVER, false);
    send(&driver, found(1, &[]));
    let first = driver.refresh();
    barrier(&driver);
    let alive = last_read_id(&submits);
    driver.request();
    barrier(&driver);
    let activation = lock(&submits).last().map_or(0, |&(_, id)| id);
    let second = driver.refresh();
    barrier(&driver);
    send(&driver, completed(activation));
    assert!(
        served(&driver).0 < first,
        "an activation's end serves nothing"
    );
    send(&driver, found(alive, &[]));
    assert_eq!(served(&driver).0, first);
    assert!(
        served(&driver).0 < second,
        "that read was alive at the call"
    );
    let after = last_read_id(&submits);
    assert!(after > alive);
    send(&driver, found(after, &[]));
    assert_eq!(served(&driver), (second, LastRead::Answered));
}

#[test]
fn outside_an_installed_bundle_a_ticket_is_served_at_once_with_nothing_read() {
    let (system, submits) = fake(false);
    let driver = Driver::new(system, NEVER, not_installed);
    barrier(&driver);
    let ticket = driver.refresh();
    barrier(&driver);
    assert_eq!(served(&driver), (ticket, LastRead::NothingRead));
    assert!(lock(&submits).is_empty());
}

#[test]
fn a_panicking_bundle_check_serves_tickets_as_failed() {
    fn panicking_here() -> Here {
        panic!("a bundle check that panics");
    }
    let (system, submits) = fake(false);
    let driver = Driver::new(system, NEVER, panicking_here);
    barrier(&driver);
    assert_eq!(served(&driver).1, LastRead::Failed, "from the start");
    let ticket = driver.refresh();
    barrier(&driver);
    assert_eq!(served(&driver), (ticket, LastRead::Failed));
    assert!(lock(&submits).is_empty());
}

#[test]
fn tickets_are_not_served_after_a_panic() {
    // Read 1 goes through; read 2, the refresh's, panics in its submit.
    let driver = Driver::new(Panicking::new(2), NEVER, installed);
    barrier(&driver);
    send(&driver, found(1, &[]));
    let before = driver.refresh();
    barrier(&driver);
    assert!(driver.shared.broken.load(Ordering::Acquire));
    let after = driver.refresh();
    barrier(&driver);
    send(&driver, Event::Timer(Timer::ReadBound(2)));
    send(&driver, Event::Listed(true));
    let (served, _) = served(&driver);
    assert!(served < before && served < after, "{served:?}");
}

#[test]
fn one_read_serves_two_tickets_taken_before_it_went_out() {
    let (driver, submits) = driver_with(NEVER, false);
    send(&driver, found(1, &[]));
    let release = hold_queue(&driver);
    driver.refresh();
    let second = driver.refresh();
    release.send(()).unwrap();
    barrier(&driver);
    assert_eq!(last_read_id(&submits), 2);
    send(&driver, found(2, &[]));
    assert_eq!(served(&driver), (second, LastRead::Answered));
    // The second `Refresh` step met read 2 alive and asked one more after
    // it: exactly one more read goes out when read 2 ends, and no other.
    assert_eq!(
        *lock(&submits),
        [(Kind::Read, 1), (Kind::Read, 2), (Kind::Read, 3)]
    );
    send(&driver, found(3, &[]));
    assert_eq!(lock(&submits).len(), 3);
    assert_eq!(served(&driver), (second, LastRead::Answered));
}

#[test]
fn a_ticket_taken_while_the_launch_read_is_submitted_is_served_by_the_read_after_it() {
    let (driver, entered, release) = blocking(1, NEVER);
    assert_eq!(
        entered.recv_timeout(HOLD),
        Ok(()),
        "the launch read is at the system"
    );
    let ticket = driver.refresh();
    release.send(()).unwrap();
    barrier(&driver);
    let (served_ticket, last_read) = served(&driver);
    assert_eq!(last_read, LastRead::NothingRead);
    assert!(served_ticket < ticket, "the launch read is in flight");
    send(&driver, found(1, &[]));
    assert!(
        served(&driver).0 < ticket,
        "the launch read went out before the call"
    );
    send(&driver, found(2, &[]));
    assert_eq!(served(&driver), (ticket, LastRead::Answered));
}

#[test]
fn a_failed_read_after_an_answer_and_the_answer_after_it_each_wake() {
    let (driver, _) = driver_with(NEVER, false);
    send(&driver, found(1, &[]));
    let state = driver.state();
    let wakes = counted_wakes(&driver);
    // A reported change asks read 2; no ticket is taken. The step changes
    // nothing published (its burst timers never fire here).
    send(&driver, Event::Observed);
    assert_eq!(wakes.load(Ordering::Relaxed), 0);
    send(&driver, failed(2, 1));
    // 1: only `last_read` changed (Answered to Failed). The failure arms a
    // retry, which publishes nothing; the entries read before are kept, so
    // the state stays; one failure is below the three that say unreadable.
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    assert_eq!(driver.state(), state);
    assert_eq!(served(&driver).1, LastRead::Failed);
    send(&driver, Event::Observed);
    send(&driver, found(3, &[]));
    // 2: only `last_read` changed back (Failed to Answered), with the same
    // entries as before the failure.
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
    assert_eq!(driver.state(), state);
    assert_eq!(served(&driver).1, LastRead::Answered);
}

const COMPLETED: &str = "the activation request ended: completed";
const AFTER_RESTART: &str = "the activation request ended: it completes after a restart";
const NEEDS_APPROVAL: &str = "the activation request needs the user's approval";
const NOT_A_FAILURE: &str = "the activation request ended: cancelled or superseded, not a failure";
const REPLACING: &str = "replacing the installed extension: versions differ";

/// The lines at INFO and above.
fn info_and_above(lines: &[(tracing::Level, String)]) -> Vec<(tracing::Level, String)> {
    lines
        .iter()
        .filter(|(level, _)| *level <= tracing::Level::INFO)
        .cloned()
        .collect()
}

fn info(text: &str) -> (tracing::Level, String) {
    (tracing::Level::INFO, text.to_owned())
}

/// A started machine whose launch read found a switched-on copy; the id of
/// the activation the launch submitted.
fn launch_requesting() -> (Machine, u64) {
    let (mut machine, read) = started();
    let activation = one(activations_in(&machine.step(found(read, &[ON]))));
    (machine, activation)
}

fn cancelled(id: u64, code: isize, cancelled_by_us: bool) -> Event {
    Event::Failed {
        id,
        code,
        sysext_domain: true,
        cancelled_by_us,
    }
}

fn finished_with(id: u64, result: Finish) -> Event {
    Event::Finished { id, result }
}

#[test]
fn activation_end_text_names_each_ending() {
    let text = activation_end_text;
    assert_eq!(text(&finished_with(1, Finish::Completed)), Some(COMPLETED));
    assert_eq!(
        text(&finished_with(1, Finish::AfterReboot)),
        Some(AFTER_RESTART)
    );
    assert_eq!(text(&Event::NeedsApproval { id: 1 }), Some(NEEDS_APPROVAL));
    assert_eq!(text(&cancelled(1, 12, false)), Some(NOT_A_FAILURE));
    assert_eq!(text(&cancelled(1, 11, true)), Some(NOT_A_FAILURE));
    let foreign = Event::Failed {
        id: 1,
        code: 12,
        sysext_domain: false,
        cancelled_by_us: false,
    };
    for nothing in [
        Event::ReplacementCancelled { id: 1 },
        cancelled(1, 11, false),
        failed(1, 9),
        foreign,
        Event::NotSubmitted { id: 1 },
        finished_with(1, Finish::Unknown(7)),
        Event::Start(installed()),
        found(1, &[ON]),
        Event::Timer(Timer::Cap(1)),
        Event::Listed(true),
        Event::Request,
        Event::Refresh,
    ] {
        assert_eq!(text(&nothing), None, "{nothing:?}");
    }
}

#[test]
fn a_launch_that_completes_logs_completed_at_info() {
    let (mut machine, activation) = launch_requesting();
    let lines = log_record::logged(|| {
        machine.step(completed(activation));
    });
    assert_eq!(info_and_above(&lines), [info(COMPLETED)]);
}

#[test]
fn a_launch_that_needs_approval_logs_it_at_info() {
    let (mut machine, activation) = launch_requesting();
    let lines = log_record::logged(|| {
        machine.step(Event::NeedsApproval { id: activation });
    });
    assert_eq!(info_and_above(&lines), [info(NEEDS_APPROVAL)]);
}

#[test]
fn a_completion_after_approval_is_logged() {
    let (mut machine, activation) = launch_requesting();
    let lines = log_record::logged(|| {
        machine.step(Event::NeedsApproval { id: activation });
        machine.step(completed(activation));
    });
    assert_eq!(
        info_and_above(&lines),
        [info(NEEDS_APPROVAL), info(COMPLETED)]
    );
}

#[test]
fn a_launch_that_completes_after_a_restart_logs_it_at_info() {
    let (mut machine, activation) = launch_requesting();
    let lines = log_record::logged(|| {
        machine.step(finished_with(activation, Finish::AfterReboot));
    });
    assert_eq!(info_and_above(&lines), [info(AFTER_RESTART)]);
}

#[test]
fn a_superseded_or_own_cancelled_request_does_not_log_completed() {
    for (code, cancelled_by_us) in [(12, false), (11, true)] {
        let (mut machine, activation) = launch_requesting();
        let lines = log_record::logged(|| {
            machine.step(cancelled(activation, code, cancelled_by_us));
        });
        assert_eq!(info_and_above(&lines), [info(NOT_A_FAILURE)], "code {code}");
        assert!(
            lines
                .iter()
                .all(|(_, text)| !text.contains("ended without a failure")),
            "code {code}: {lines:?}"
        );
    }
}

#[test]
fn a_replacement_cancelled_request_does_not_log_completed() {
    let (mut machine, activation) = launch_requesting();
    let lines = log_record::logged(|| {
        machine.step(Event::ReplacementCancelled { id: activation });
    });
    assert_eq!(info_and_above(&lines), []);
}

#[test]
fn a_failed_or_capped_request_adds_no_info_line() {
    type Ending = fn(u64) -> Event;
    let endings: [(Ending, &str); 4] = [
        (|id| failed(id, 9), "the activation request failed"),
        (
            |id| Event::NotSubmitted { id },
            "the activation request could not be submitted",
        ),
        (
            |id| Event::Timer(Timer::Cap(id)),
            "the activation request gave no answer within its cap",
        ),
        (
            |id| finished_with(id, Finish::Unknown(7)),
            "the activation request finished with an unknown result",
        ),
    ];
    for (ending, warning) in endings {
        let (mut machine, activation) = launch_requesting();
        let event = ending(activation);
        let lines = log_record::logged(|| {
            machine.step(event.clone());
        });
        assert_eq!(
            info_and_above(&lines),
            [(tracing::Level::WARN, warning.to_owned())],
            "{event:?}"
        );
        assert_says_no_activation_end(&lines);
    }
}

/// Neither the completed nor the not-a-failure text is among `lines`, at
/// any level.
fn assert_says_no_activation_end(lines: &[(tracing::Level, String)]) {
    assert!(
        lines
            .iter()
            .all(|(_, text)| text != COMPLETED && text != NOT_A_FAILURE),
        "{lines:?}"
    );
}

/// The answers of an activation that is no longer alive.
fn late_answers(id: u64) -> [Event; 3] {
    [
        completed(id),
        Event::NeedsApproval { id },
        cancelled(id, 12, false),
    ]
}

const LATE_COMPLETED: &str = "a request given up at its cap ended: completed";

#[test]
fn a_late_answer_after_the_cap_logs_one_fixed_line() {
    let (mut machine, activation) = launch_requesting();
    machine.step(Event::Timer(Timer::Cap(activation)));
    // The completion is the last answer; the two after it come for a
    // request that is no longer outstanding.
    let lines = log_record::logged(|| {
        for event in late_answers(activation) {
            machine.step(event);
        }
    });
    assert_eq!(info_and_above(&lines), [info(LATE_COMPLETED)]);
    assert_says_no_activation_end(&lines);
    assert_eq!(
        late_end_text(&finished_with(activation, Finish::AfterReboot)),
        "a request given up at its cap ended: it completes after a restart"
    );
    for other in [
        failed(activation, 9),
        cancelled(activation, 12, false),
        finished_with(activation, Finish::Unknown(7)),
    ] {
        assert_eq!(
            late_end_text(&other),
            "a request given up at its cap ended: failed, cancelled or superseded",
            "{other:?}"
        );
    }
}

#[test]
fn an_answer_with_another_id_is_not_logged() {
    let (mut machine, activation) = launch_requesting();
    let lines = log_record::logged(|| {
        for event in late_answers(activation + 100) {
            machine.step(event);
        }
    });
    assert_eq!(info_and_above(&lines), []);
}

#[test]
fn a_superseded_read_does_not_log_the_activation_line() {
    let (mut machine, read) = started();
    let lines = log_record::logged(|| {
        machine.step(cancelled(read, 12, false));
    });
    assert_says_no_activation_end(&lines);
}

#[test]
fn judge_replacement_logs_replacing_only_for_an_activation_with_different_versions() {
    let judged = |kind, new| {
        log_record::logged(|| {
            judge_replacement(kind, 1, ("1", "1.0"), new);
        })
    };
    assert_eq!(
        info_and_above(&judged(Kind::Activation, ("2", "1.0"))),
        [info(REPLACING)]
    );
    assert_eq!(
        info_and_above(&judged(Kind::Activation, ("1", "1.0"))),
        [info("kept the installed extension: same versions")]
    );
    assert_eq!(info_and_above(&judged(Kind::Read, ("2", "1.0"))), []);
}

// --- the replacement and the early verdict ---------------------------------

const FIRST_LOOK_FOUND: &str = "the first look found Garim Camera";
const FIRST_LOOK_MISSED: &str = "the first look did not find Garim Camera";

fn lost_checks_in(effects: &[Effect]) -> Vec<u64> {
    effects
        .iter()
        .filter_map(|e| match *e {
            Effect::After(Timer::LostCheck(n), delay) => {
                assert_eq!(delay, Bounds::PRODUCT.look);
                Some(n)
            }
            _ => None,
        })
        .collect()
}

fn stays_in(effects: &[Effect]) -> Vec<u64> {
    effects
        .iter()
        .filter_map(|e| match *e {
            Effect::After(Timer::Stayed(n), _) => Some(n),
            _ => None,
        })
        .collect()
}

fn window(id: u64) -> Effect {
    Effect::After(Timer::ReplacedWindow(id), Bounds::PRODUCT.replaced_window)
}

fn fire(machine: &mut Machine, timer: Timer) -> Vec<Effect> {
    machine.step(Event::Timer(timer))
}

/// Answers every read `effects` submitted, and every read those answers
/// submitted in turn, with `entries`; all the effects, `effects` included.
fn reads_answer(machine: &mut Machine, effects: Vec<Effect>, entries: &[Entry]) -> Vec<Effect> {
    let mut pending = reads_in(&effects);
    let mut all = effects;
    for _ in 0..10 {
        let Some(read) = pending.pop() else {
            return all;
        };
        let more = machine.step(found(read, entries));
        pending.extend(reads_in(&more));
        all.extend(more);
    }
    panic!("reads keep coming: {all:?}");
}

/// Steps `event` and answers the reads it causes with a switched-on copy.
fn step_on(machine: &mut Machine, event: Event) -> Vec<Effect> {
    let effects = machine.step(event);
    reads_answer(machine, effects, &[ON])
}

/// The launch's update request (the launch read found the copy on) after
/// its replacement callback answered "replace"; the request's id.
fn replacing_launch() -> (Machine, u64) {
    let (mut machine, activation) = launch_requesting();
    assert_eq!(machine.step(Event::Replacing { id: activation }), []);
    (machine, activation)
}

/// `replacing_launch`, then the first look lists the old device and the next
/// look has lost it; the count of the check that loss armed.
fn forced_loss() -> (Machine, u64, u64) {
    let (mut machine, activation) = replacing_launch();
    machine.step(Event::Listed(true));
    let check = one(lost_checks_in(&machine.step(Event::Listed(false))));
    (machine, activation, check)
}

/// `forced_loss`, then "completed" (asserting the window's timer), and the
/// read the loss submitted (still in flight at "completed"), and every read
/// since, answered with the copy on; the count of the check "completed"
/// armed again in place of the loss's.
fn forced_loss_completed() -> (Machine, u64, u64) {
    let (mut machine, activation) = replacing_launch();
    machine.step(Event::Listed(true));
    let mut effects = machine.step(Event::Listed(false));
    let lost = one(lost_checks_in(&effects));
    let at_completed = machine.step(completed(activation));
    assert!(
        at_completed.contains(&window(activation)),
        "{at_completed:?}"
    );
    let check = one(lost_checks_in(&at_completed));
    assert_ne!(check, lost);
    effects.extend(at_completed);
    reads_answer(&mut machine, effects, &[ON]);
    (machine, activation, check)
}

/// Three failed launch reads, so the gate opened with no switched-on copy
/// known.
fn unreadable_at_launch() -> Machine {
    let (mut machine, read) = started();
    let read = fail_and_retry(&mut machine, read);
    let read = fail_and_retry(&mut machine, read);
    machine.step(failed(read, 1));
    assert!(machine.snapshot().may_open);
    machine
}

#[test]
fn a_first_listing_lost_during_a_replacement_waives_the_settle_after_one_look_period() {
    let (mut machine, _, check) = forced_loss_completed();
    step_on(&mut machine, Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::Unknown, "before the check");
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
    // No `Timer::Settle` was ever stepped: the settle time was waived.
}

#[test]
fn the_same_in_the_other_order_of_arrival() {
    let (mut machine, activation) = replacing_launch();
    let effects = machine.step(completed(activation));
    assert!(effects.contains(&window(activation)), "{effects:?}");
    reads_answer(&mut machine, effects, &[ON]);
    machine.step(Event::Listed(true));
    let effects = machine.step(Event::Listed(false));
    let check = one(lost_checks_in(&effects));
    reads_answer(&mut machine, effects, &[ON]);
    step_on(&mut machine, Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_loss_before_any_replacement_callback_does_not_count() {
    let (mut machine, activation) = launch_requesting();
    let mut effects = machine.step(Event::Listed(true));
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    effects.extend(machine.step(Event::Replacing { id: activation }));
    // The replacement's completion begins the settle again.
    let at_completed = step_on(&mut machine, completed(activation));
    let episode = one(settles_in(&at_completed));
    effects.extend(at_completed);
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    fire(&mut machine, Timer::Settle(episode));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_users_activation_without_a_replacement_never_arms_the_second_trigger() {
    let mut machine = launched(&[ON]);
    let activation = requested(&mut machine);
    let mut effects = step_on(&mut machine, completed(activation));
    effects.extend(machine.step(Event::Listed(true)));
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    assert!(!machine.came_here);
}

#[test]
fn a_listing_that_followed_a_not_listed_look_is_not_judged_early() {
    let (mut machine, activation) = replacing_launch();
    let mut effects = step_on(&mut machine, Event::Listed(false));
    effects.extend(machine.step(Event::Listed(true)));
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    effects.extend(step_on(&mut machine, completed(activation)));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
}

#[test]
fn two_not_listed_looks_close_together_do_not_decide() {
    let (mut machine, _, check) = forced_loss_completed();
    let mut effects = step_on(&mut machine, Event::Listed(false));
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.lost_check, Some(check));
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_camera_that_is_back_at_the_check_is_not_blind() {
    let (mut machine, _, check) = forced_loss_completed();
    machine.step(Event::Listed(true));
    fire(&mut machine, Timer::LostCheck(check));
    assert_eq!(machine.face().0, DriverSetup::Approved);
    let effects = step_on(&mut machine, Event::Listed(false));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.face().0, DriverSetup::Unknown);
}

#[test]
fn a_loss_after_the_replacement_window_keeps_the_settle() {
    let (mut machine, activation) = replacing_launch();
    step_on(&mut machine, completed(activation));
    fire(&mut machine, Timer::ReplacedWindow(activation));
    machine.step(Event::Listed(true));
    let effects = step_on(&mut machine, Event::Listed(false));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    assert_eq!(settles_in(&effects).len(), 1);
}

#[test]
fn the_confirming_read_showing_the_copy_off_is_not_the_verdict() {
    let (mut machine, activation) = replacing_launch();
    machine.step(Event::Listed(true));
    let read = one(reads_in(&machine.step(Event::Listed(false))));
    let check = one(lost_checks_in(&machine.step(completed(activation))));
    machine.step(Event::Listed(false));
    fire(&mut machine, Timer::LostCheck(check));
    assert_eq!(
        machine.face().0,
        DriverSetup::Unknown,
        "no read of the episode"
    );
    // The read the completion asked for while the first was in flight.
    let read = read_after(&mut machine, found(read, &[OFF]));
    assert_ne!(machine.face().0, DriverSetup::ApprovedNotVisible);
    machine.step(found(read, &[OFF]));
    assert_ne!(machine.face().0, DriverSetup::ApprovedNotVisible);
    assert!(machine.snapshot().in_place, "still being confirmed");
    let read = read_after(&mut machine, Event::Timer(Timer::Confirm(activation)));
    machine.step(found(read, &[OFF]));
    assert_ne!(machine.face().0, DriverSetup::ApprovedNotVisible);
    assert!(!machine.snapshot().in_place);
}

#[test]
fn a_replacement_that_does_not_complete_forgets_itself() {
    type Ending = fn(u64) -> Event;
    let endings: [Ending; 3] = [
        |id| failed(id, 9),
        |id| finished_with(id, Finish::AfterReboot),
        |id| finished_with(id, Finish::Unknown(7)),
    ];
    for ending in endings {
        let (mut machine, activation) = replacing_launch();
        let end = ending(activation);
        let mut effects = step_on(&mut machine, end.clone());
        assert!(!effects.contains(&window(activation)), "{end:?}");
        assert!(!machine.snapshot().replacing, "{end:?}");
        effects.extend(machine.step(Event::Listed(true)));
        effects.extend(step_on(&mut machine, Event::Listed(false)));
        assert_eq!(lost_checks_in(&effects), [] as [u64; 0], "{end:?}");
    }
}

#[test]
fn the_check_due_before_the_pair_waives_the_episode_when_it_begins() {
    let (mut machine, activation) = replacing_launch();
    machine.step(Event::Listed(true));
    let read = one(reads_in(&machine.step(Event::Listed(false))));
    machine.step(found(read, &[OFF]));
    let effects = machine.step(completed(activation));
    let burst_read = one(reads_in(&effects));
    let check = one(lost_checks_in(&effects));
    machine.step(Event::Listed(false));
    fire(&mut machine, Timer::LostCheck(check));
    assert!(machine.waive_due);
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    let effects = machine.step(found(burst_read, &[ON]));
    let episode = one(settles_in(&effects));
    assert_eq!(machine.settle, Settle::Passed(episode), "begun waived");
    assert_eq!(machine.face().0, DriverSetup::Unknown, "no read of it yet");
    reads_answer(&mut machine, effects, &[ON]);
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn replacing_is_published_until_a_listing_has_stayed_one_period() {
    let (mut machine, activation) = launch_requesting();
    assert!(!machine.snapshot().replacing);
    machine.step(Event::Replacing { id: activation });
    assert!(machine.snapshot().replacing);
    step_on(&mut machine, completed(activation));
    machine.step(Event::Listed(true));
    assert!(machine.snapshot().replacing, "listed, not yet stayed");
    let check = one(lost_checks_in(&step_on(&mut machine, Event::Listed(false))));
    step_on(&mut machine, Event::Listed(false));
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    fire(&mut machine, Timer::ReplacedWindow(activation));
    let snapshot = machine.snapshot();
    assert_eq!(snapshot.state, DriverSetup::ApprovedNotVisible);
    assert!(snapshot.replacing, "after the window, in the verdict");
    let stay = one(stays_in(&machine.step(Event::Listed(true))));
    assert!(machine.snapshot().replacing);
    fire(&mut machine, Timer::Stayed(stay));
    assert!(!machine.snapshot().replacing);
}

#[test]
fn replacing_is_false_without_a_replacement() {
    let (mut machine, activation) = launch_requesting();
    step_on(&mut machine, Event::ReplacementCancelled { id: activation });
    machine.step(Event::Listed(true));
    assert!(!machine.snapshot().replacing, "kept");
    let (mut machine, _, read) = approved_here(&[]);
    machine.step(found(read, &[ON]));
    let effects = machine.step(Event::Listed(true));
    assert_eq!(stays_in(&effects), [] as [u64; 0]);
    assert!(!machine.snapshot().replacing, "a first activation");
}

#[test]
fn the_snapshot_word_round_trips_replacing() {
    for replacing in [false, true] {
        for listed in [None, Some(false), Some(true)] {
            for (in_place, may_open) in [(false, false), (true, false), (false, true), (true, true)]
            {
                let snapshot = SetupSnapshot {
                    state: DriverSetup::ApprovedNotVisible,
                    listed,
                    in_place,
                    may_open,
                    replacing,
                    listed_stays: false,
                    requests_at_rest: false,
                    refresh_served: RefreshTicket::new(0),
                    last_read: LastRead::NothingRead,
                };
                assert_eq!(unpack(pack(snapshot)), snapshot);
            }
        }
    }
    let only = SetupSnapshot {
        state: DriverSetup::NotApplicable,
        listed: None,
        in_place: false,
        may_open: false,
        replacing: true,
        listed_stays: false,
        requests_at_rest: false,
        refresh_served: RefreshTicket::new(0),
        last_read: LastRead::NothingRead,
    };
    assert_eq!(pack(only), 1 << 12);
}

#[test]
fn the_snapshot_word_round_trips_listed_stays() {
    let flags = [false, true];
    for listed_stays in flags {
        for replacing in flags {
            for listed in [None, Some(false), Some(true)] {
                for (in_place, may_open) in
                    [(false, false), (true, false), (false, true), (true, true)]
                {
                    let snapshot = SetupSnapshot {
                        state: DriverSetup::Approved,
                        listed,
                        in_place,
                        may_open,
                        replacing,
                        listed_stays,
                        requests_at_rest: false,
                        refresh_served: RefreshTicket::new(0),
                        last_read: LastRead::NothingRead,
                    };
                    assert_eq!(unpack(pack(snapshot)), snapshot);
                }
            }
        }
    }
    let only = SetupSnapshot {
        state: DriverSetup::NotApplicable,
        listed: None,
        in_place: false,
        may_open: false,
        replacing: false,
        listed_stays: true,
        requests_at_rest: false,
        refresh_served: RefreshTicket::new(0),
        last_read: LastRead::NothingRead,
    };
    assert_eq!(pack(only), 1 << 13);
}

#[test]
fn the_snapshot_word_round_trips_requests_at_rest() {
    let flags = [false, true];
    for requests_at_rest in flags {
        for listed_stays in flags {
            for replacing in flags {
                for listed in [None, Some(false), Some(true)] {
                    for (in_place, may_open) in
                        [(false, false), (true, false), (false, true), (true, true)]
                    {
                        let snapshot = SetupSnapshot {
                            state: DriverSetup::AwaitingApproval,
                            listed,
                            in_place,
                            may_open,
                            replacing,
                            listed_stays,
                            requests_at_rest,
                            refresh_served: RefreshTicket::new(0),
                            last_read: LastRead::NothingRead,
                        };
                        assert_eq!(unpack(pack(snapshot)), snapshot);
                    }
                }
            }
        }
    }
    let only = SetupSnapshot {
        state: DriverSetup::NotApplicable,
        listed: None,
        in_place: false,
        may_open: false,
        replacing: false,
        listed_stays: false,
        requests_at_rest: true,
        refresh_served: RefreshTicket::new(0),
        last_read: LastRead::NothingRead,
    };
    assert_eq!(pack(only), 1 << 14);
}

#[test]
fn the_snapshot_word_round_trips_last_read() {
    let flags = [false, true];
    let outcomes = [LastRead::NothingRead, LastRead::Answered, LastRead::Failed];
    for last_read in outcomes {
        for requests_at_rest in flags {
            for listed_stays in flags {
                for replacing in flags {
                    for listed in [None, Some(false), Some(true)] {
                        for (in_place, may_open) in
                            [(false, false), (true, false), (false, true), (true, true)]
                        {
                            let snapshot = SetupSnapshot {
                                state: DriverSetup::Finding,
                                listed,
                                in_place,
                                may_open,
                                replacing,
                                listed_stays,
                                requests_at_rest,
                                refresh_served: RefreshTicket::new(0),
                                last_read,
                            };
                            assert_eq!(unpack(pack(snapshot)), snapshot);
                        }
                    }
                }
            }
        }
    }
    let only = |last_read| SetupSnapshot {
        state: DriverSetup::NotApplicable,
        listed: None,
        in_place: false,
        may_open: false,
        replacing: false,
        listed_stays: false,
        requests_at_rest: false,
        refresh_served: RefreshTicket::new(0),
        last_read,
    };
    assert_eq!(pack(only(LastRead::NothingRead)), 0);
    assert_eq!(pack(only(LastRead::Answered)), 1 << 15);
    assert_eq!(pack(only(LastRead::Failed)), 1 << 16);
    assert_eq!(
        unpack(1 << 15 | 1 << 16).last_read,
        LastRead::Failed,
        "the value that begins nothing"
    );
    // The served ticket is beside the word, not in it.
    let served = SetupSnapshot {
        refresh_served: RefreshTicket::new(7),
        ..only(LastRead::Answered)
    };
    assert_eq!(pack(served), 1 << 15);
    assert_eq!(unpack(pack(served)).refresh_served, RefreshTicket::new(0));
}

#[test]
fn judge_replacement_queues_the_replacing_fact_for_an_activation_only() {
    let same = ("12", "0.1.0");
    let other = ("13", "0.1.0");
    assert_eq!(
        judge_replacement(Kind::Activation, 7, same, other).fact,
        Some(Event::Replacing { id: 7 })
    );
    assert_eq!(judge_replacement(Kind::Read, 8, same, other).fact, None);
    assert_eq!(
        judge_replacement(Kind::Activation, 7, same, same).fact,
        Some(Event::ReplacementCancelled { id: 7 })
    );
}

#[test]
fn the_replacing_fact_is_not_an_answer_of_the_request() {
    let (mut machine, activation) = launch_requesting();
    let effects = machine.step(Event::Replacing { id: activation });
    assert!(!effects.contains(&Effect::LaunchEnded), "{effects:?}");
    assert_eq!(machine.phase, Phase::Requesting(activation));
    assert!(!machine.snapshot().may_open);
    assert_eq!(machine.answer, None);
    let effects = fire(&mut machine, Timer::Cap(activation));
    assert!(effects.contains(&Effect::LaunchEnded));
    assert_eq!(machine.answer, Some(Answer::Failed(SetupFailure::Other)));
}

#[test]
fn a_lost_check_fired_at_once_does_not_decide_on_the_arming_look_alone() {
    let (mut machine, _, check) = forced_loss_completed();
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    step_on(&mut machine, Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_cap_after_replacing_keeps_the_window_for_its_time() {
    let (mut machine, activation) = replacing_launch();
    let effects = fire(&mut machine, Timer::Cap(activation));
    assert!(effects.contains(&window(activation)), "{effects:?}");
    reads_answer(&mut machine, effects, &[ON]);
    assert!(machine.snapshot().may_open);
    machine.step(Event::Listed(true));
    assert_eq!(lost_checks_in(&machine.step(Event::Listed(false))).len(), 1);

    let (mut machine, activation) = replacing_launch();
    step_on(&mut machine, Event::Timer(Timer::Cap(activation)));
    fire(&mut machine, Timer::ReplacedWindow(activation));
    machine.step(Event::Listed(true));
    assert_eq!(
        lost_checks_in(&machine.step(Event::Listed(false))),
        [] as [u64; 0]
    );
}

#[test]
fn a_button_request_inside_the_window_keeps_it_open() {
    let (mut machine, activation) = replacing_launch();
    step_on(&mut machine, completed(activation));
    let button = requested(&mut machine);
    assert_ne!(button, activation);
    step_on(&mut machine, Event::ReplacementCancelled { id: button });
    machine.step(Event::Listed(true));
    assert_eq!(lost_checks_in(&machine.step(Event::Listed(false))).len(), 1);
}

#[test]
fn the_forced_sequence_with_a_read_flip_reaches_the_verdict_at_the_check() {
    let (mut machine, activation) = replacing_launch();
    machine.step(Event::Listed(true));
    let read = one(reads_in(&machine.step(Event::Listed(false))));
    machine.step(found(read, &[OFF]));
    let effects = machine.step(completed(activation));
    let burst_read = one(reads_in(&effects));
    let check = one(lost_checks_in(&effects));
    assert_eq!(
        reads_in(&machine.step(found(burst_read, &[ON]))),
        [] as [u64; 0]
    );
    step_on(&mut machine, Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn replacing_is_false_after_a_replacement_that_failed() {
    for end in [Finish::AfterReboot, Finish::Unknown(7)] {
        let (mut machine, activation) = replacing_launch();
        machine.step(finished_with(activation, end));
        assert!(!machine.snapshot().replacing, "{end:?}");
    }
    let (mut machine, activation) = replacing_launch();
    machine.step(failed(activation, 9));
    assert!(!machine.snapshot().replacing, "failed");
}

#[test]
fn a_stayed_timer_after_a_flip_is_ignored() {
    let (mut machine, activation) = replacing_launch();
    step_on(&mut machine, completed(activation));
    let first = one(stays_in(&machine.step(Event::Listed(true))));
    machine.step(Event::Listed(false));
    let second = one(stays_in(&machine.step(Event::Listed(true))));
    fire(&mut machine, Timer::Stayed(first));
    assert!(machine.snapshot().replacing);
    fire(&mut machine, Timer::Stayed(second));
    assert!(!machine.snapshot().replacing);
}

#[test]
fn approved_not_visible_does_not_flap_while_nothing_changes() {
    let (mut machine, _, check) = forced_loss_completed();
    step_on(&mut machine, Event::Listed(false));
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    let mut states = Vec::new();
    for _ in 0..3 {
        step_on(&mut machine, Event::Listed(false));
        states.push(machine.face().0);
        step_on(&mut machine, Event::Refresh);
        states.push(machine.face().0);
    }
    assert!(
        states.iter().all(|s| *s == DriverSetup::ApprovedNotVisible),
        "{states:?}"
    );
    machine.step(Event::Listed(true));
    assert_eq!(machine.face().0, DriverSetup::Approved);
    let effects = step_on(&mut machine, Event::Listed(false));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    fire(&mut machine, Timer::Settle(one(settles_in(&effects))));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_second_replacement_in_one_run_resets_replacing() {
    let (mut machine, activation) = replacing_launch();
    step_on(&mut machine, completed(activation));
    let stay = one(stays_in(&machine.step(Event::Listed(true))));
    fire(&mut machine, Timer::Stayed(stay));
    assert!(!machine.snapshot().replacing);
    let button = requested(&mut machine);
    machine.step(Event::Replacing { id: button });
    assert!(machine.snapshot().replacing);
    assert_eq!(machine.replaced, Replaced::Open(button));
}

#[test]
fn a_listing_after_a_fired_check_cancels_it() {
    let (mut machine, _, check) = forced_loss_completed();
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    machine.step(Event::Listed(true));
    let effects = step_on(&mut machine, Event::Listed(false));
    let episode = one(settles_in(&effects));
    assert_eq!(machine.settle, Settle::Running(episode));
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    step_on(&mut machine, Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::Unknown, "until the settle");
    fire(&mut machine, Timer::Settle(episode));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_replacement_that_fails_after_the_loss_drops_the_check() {
    let (mut machine, activation, check) = forced_loss();
    step_on(&mut machine, failed(activation, 9));
    assert_eq!(machine.lost_check, None);
    step_on(&mut machine, Event::Listed(false));
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert!(!machine.waive_due);
    assert!(!machine.check_fired);
    assert!(matches!(machine.settle, Settle::Running(_)));
}

#[test]
fn an_ordinary_launch_never_comes_into_place_here() {
    type Ending = fn(u64) -> Event;
    let endings: [Ending; 2] = [|id| Event::ReplacementCancelled { id }, completed];
    for ending in endings {
        let (mut machine, activation) = launch_requesting();
        let mut effects = step_on(&mut machine, ending(activation));
        effects.extend(step_on(&mut machine, Event::Listed(false)));
        effects.extend(step_on(&mut machine, Event::Listed(false)));
        assert!(!machine.came_here);
        assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
        let episode = one(settles_in(&effects));
        assert_eq!(machine.face().0, DriverSetup::Unknown);
        fire(&mut machine, Timer::Settle(episode));
        assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
    }
}

#[test]
fn finding_does_not_begin_in_a_replacement() {
    let (mut machine, activation) = replacing_launch();
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[OFF]));
    machine.step(completed(activation));
    let snapshot = machine.snapshot();
    assert_eq!(snapshot.state, DriverSetup::Unknown);
    assert!(snapshot.replacing);
}

#[test]
fn a_miss_at_the_first_look_after_coming_into_place_waives_after_one_period() {
    let (mut machine, activation) = replacing_launch();
    step_on(&mut machine, completed(activation));
    assert!(machine.came_here);
    let effects = step_on(&mut machine, Event::Listed(false));
    let check = one(lost_checks_in(&effects));
    step_on(&mut machine, Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_listing_before_the_check_cancels_the_first_trigger() {
    let (mut machine, activation) = replacing_launch();
    step_on(&mut machine, completed(activation));
    let check = one(lost_checks_in(&step_on(&mut machine, Event::Listed(false))));
    machine.step(Event::Listed(true));
    assert_eq!(machine.face().0, DriverSetup::Approved);
    fire(&mut machine, Timer::LostCheck(check));
    let effects = step_on(&mut machine, Event::Listed(false));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    step_on(&mut machine, Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::Unknown);
}

#[test]
fn the_first_look_is_logged_once() {
    for (first, text) in [(false, FIRST_LOOK_MISSED), (true, FIRST_LOOK_FOUND)] {
        let mut machine = launched(&[ON]);
        let lines = log_record::logged(|| {
            machine.step(Event::Listed(first));
            machine.step(Event::Listed(first));
            machine.step(Event::Listed(!first));
        });
        assert_eq!(info_and_above(&lines), [info(text)]);
    }
}

#[test]
fn a_first_approval_edge_comes_into_place_once() {
    // By the button's request completing, then a read showing the copy on.
    let (mut machine, _, read) = approved_here(&[]);
    assert!(machine.came_here);
    let mut effects = machine.step(found(read, &[ON]));
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    assert_eq!(lost_checks_in(&effects).len(), 1, "{effects:?}");
    // By a read, then the request completing.
    let mut machine = launched(&[OFF]);
    let read = read_after(&mut machine, Event::Refresh);
    let mut effects = machine.step(found(read, &[ON]));
    assert!(machine.came_here);
    let activation = requested(&mut machine);
    effects.extend(step_on(&mut machine, completed(activation)));
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    assert_eq!(lost_checks_in(&effects).len(), 1, "{effects:?}");
}

#[test]
fn a_first_look_before_coming_into_place_arms_when_it_comes() {
    let mut machine = unreadable_at_launch();
    let effects = machine.step(Event::Listed(false));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    let read = read_after(&mut machine, Event::Refresh);
    let check = one(lost_checks_in(&machine.step(found(read, &[ON]))));
    assert!(machine.came_here);
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert_ne!(machine.face().0, DriverSetup::ApprovedNotVisible);
    step_on(&mut machine, Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_first_look_before_coming_into_place_and_a_listing_since_never_arms() {
    let mut machine = unreadable_at_launch();
    machine.step(Event::Listed(false));
    machine.step(Event::Listed(true));
    let read = read_after(&mut machine, Event::Refresh);
    let mut effects = machine.step(found(read, &[ON]));
    assert!(machine.came_here);
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    let episode = one(settles_in(&effects));
    assert_eq!(machine.settle, Settle::Running(episode));
}

#[test]
fn may_open_is_true_in_the_step_of_completed_for_an_update() {
    let (mut machine, activation) = replacing_launch();
    assert!(!machine.snapshot().may_open);
    machine.step(completed(activation));
    assert!(machine.snapshot().may_open);
}

#[test]
fn a_launch_read_that_failed_then_reads_on_counts_as_coming_into_place() {
    let (mut machine, read) = started();
    machine.step(failed(read, 1));
    assert_eq!(machine.phase, Phase::Ended);
    assert!(!machine.came_here);
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[ON]));
    assert!(machine.came_here);
}

#[test]
fn a_first_look_that_lists_never_arms_the_first_trigger() {
    let (mut machine, _, read) = approved_here(&[]);
    assert!(machine.came_here);
    let mut effects = machine.step(found(read, &[ON]));
    effects.extend(machine.step(Event::Listed(true)));
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    let episode = one(settles_in(&effects));
    assert_eq!(machine.settle, Settle::Running(episode));
}

#[test]
fn a_first_approval_miss_goes_from_finding_to_approved_not_visible_at_the_check() {
    let mut machine = launched(&[OFF]);
    let read = read_after(&mut machine, Event::Refresh);
    machine.step(found(read, &[ON]));
    assert_eq!(machine.face().0, DriverSetup::Finding);
    let finding_end = machine.finding_until.unwrap();
    let check = one(lost_checks_in(&step_on(&mut machine, Event::Listed(false))));
    step_on(&mut machine, Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::Finding);
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
    fire(&mut machine, Timer::FindingEnd(finding_end));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn replacing_stays_true_while_the_old_device_is_listed_before_the_request_ends() {
    let (mut machine, activation) = replacing_launch();
    let effects = step_on(&mut machine, Event::NeedsApproval { id: activation });
    assert!(effects.contains(&Effect::LaunchEnded));
    let effects = machine.step(Event::Listed(true));
    assert_eq!(stays_in(&effects), [] as [u64; 0], "the old device");
    assert!(machine.snapshot().replacing);
    let effects = step_on(&mut machine, completed(activation));
    let stay = one(stays_in(&effects));
    assert!(machine.snapshot().replacing);
    fire(&mut machine, Timer::Stayed(stay));
    assert!(!machine.snapshot().replacing);
}

#[test]
fn a_second_replacement_with_the_camera_listed_throughout_ends_replacing_one_period_after_completed()
 {
    let (mut machine, activation) = replacing_launch();
    step_on(&mut machine, completed(activation));
    let stay = one(stays_in(&machine.step(Event::Listed(true))));
    fire(&mut machine, Timer::Stayed(stay));
    assert!(!machine.snapshot().replacing);
    let button = requested(&mut machine);
    machine.step(Event::Replacing { id: button });
    assert!(machine.snapshot().replacing);
    assert_eq!(stays_in(&machine.step(Event::Listed(true))), [] as [u64; 0]);
    let stay = one(stays_in(&step_on(&mut machine, completed(button))));
    assert_eq!(stays_in(&machine.step(Event::Listed(true))), [] as [u64; 0]);
    assert!(machine.snapshot().replacing);
    fire(&mut machine, Timer::Stayed(stay));
    assert!(!machine.snapshot().replacing);
}

/// The launch's update awaits approval (the launch step ends, the cap never
/// fires), and the old device's listing is lost and its check comes due
/// before "completed"; the machine and the count of that check.
fn check_due_before_completed() -> (Machine, u64, u64) {
    let (mut machine, activation) = replacing_launch();
    step_on(&mut machine, Event::NeedsApproval { id: activation });
    machine.step(Event::Listed(true));
    let check = one(lost_checks_in(&step_on(&mut machine, Event::Listed(false))));
    step_on(&mut machine, Event::Listed(false));
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert!(machine.waive_due);
    (machine, activation, check)
}

#[test]
fn a_check_due_before_completed_is_counted_again_from_completed() {
    let (mut machine, activation, check) = check_due_before_completed();
    let fresh = one(lost_checks_in(&step_on(
        &mut machine,
        completed(activation),
    )));
    assert_ne!(fresh, check);
    assert!(!machine.waive_due);
    assert!(!machine.check_fired);
    step_on(&mut machine, Event::Timer(Timer::LostCheck(fresh)));
    assert_ne!(
        machine.face().0,
        DriverSetup::ApprovedNotVisible,
        "no later look"
    );
    step_on(&mut machine, Event::Listed(false));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn completed_after_a_check_came_due_is_not_the_verdict_in_its_step() {
    let (mut machine, activation, _) = check_due_before_completed();
    step_on(&mut machine, completed(activation));
    assert_ne!(machine.face().0, DriverSetup::ApprovedNotVisible);
    step_on(&mut machine, Event::Listed(true));
    assert_eq!(machine.face().0, DriverSetup::Approved, "the new device");
}

#[test]
fn a_capped_replacement_whose_listing_is_lost_reaches_the_verdict_by_a_read() {
    for (entries, verdict) in [([ON], true), ([OFF], false)] {
        let (mut machine, activation) = replacing_launch();
        let effects = fire(&mut machine, Timer::Cap(activation));
        reads_answer(&mut machine, effects, &entries);
        machine.step(Event::Listed(true));
        let effects = machine.step(Event::Listed(false));
        let check = one(lost_checks_in(&effects));
        reads_answer(&mut machine, effects, &entries);
        let effects = machine.step(Event::Listed(false));
        reads_answer(&mut machine, effects, &entries);
        assert_ne!(machine.face().0, DriverSetup::ApprovedNotVisible);
        let effects = fire(&mut machine, Timer::LostCheck(check));
        reads_answer(&mut machine, effects, &entries);
        assert_eq!(
            machine.face().0 == DriverSetup::ApprovedNotVisible,
            verdict,
            "{entries:?}"
        );
    }
}

fn count_of(lines: &[(tracing::Level, String)], text: &str) -> usize {
    info_and_above(lines)
        .iter()
        .filter(|line| **line == info(text))
        .count()
}

#[test]
fn the_early_verdict_lines_are_logged_once_each() {
    const LOST: &str = "the listed Garim Camera went away during the replacement";
    const NOT_LISTED: &str = "Garim Camera is not listed after the extension came into place";
    const VERDICT: &str = "this process does not list Garim Camera";
    let (mut machine, activation) = replacing_launch();
    let lines = log_record::logged(|| {
        machine.step(Event::Listed(true));
        step_on(&mut machine, Event::Listed(false));
        step_on(&mut machine, completed(activation));
        step_on(&mut machine, Event::Listed(false));
    });
    assert_eq!(count_of(&lines, LOST), 1, "{lines:?}");
    assert_eq!(count_of(&lines, NOT_LISTED), 0, "{lines:?}");

    let (mut machine, activation) = replacing_launch();
    let lines = log_record::logged(|| {
        step_on(&mut machine, completed(activation));
        step_on(&mut machine, Event::Listed(false));
        step_on(&mut machine, Event::Listed(false));
    });
    assert_eq!(count_of(&lines, NOT_LISTED), 1, "{lines:?}");
    assert_eq!(count_of(&lines, LOST), 0, "{lines:?}");

    let (mut machine, _, check) = forced_loss_completed();
    let lines = log_record::logged(|| {
        step_on(&mut machine, Event::Listed(false));
        step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
        for _ in 0..3 {
            step_on(&mut machine, Event::Listed(false));
            step_on(&mut machine, Event::Refresh);
        }
    });
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
    assert_eq!(count_of(&lines, VERDICT), 1, "{lines:?}");
}

#[test]
fn a_second_replacement_that_fails_inside_the_first_window_drops_the_check() {
    // An armed check, then one that fired and waits for a later look.
    for fire_it in [false, true] {
        let (mut machine, activation) = replacing_launch();
        step_on(&mut machine, completed(activation));
        machine.step(Event::Listed(true));
        let check = one(lost_checks_in(&step_on(&mut machine, Event::Listed(false))));
        if fire_it {
            step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
            assert!(machine.check_fired);
        }
        let button = requested(&mut machine);
        machine.step(Event::Replacing { id: button });
        step_on(&mut machine, failed(button, 9));
        assert_eq!(machine.replaced, Replaced::None);
        assert_eq!(machine.lost_check, None);
        assert!(!machine.check_fired);
        assert!(!machine.waive_due);
        step_on(&mut machine, Event::Listed(false));
        step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
        // The failure's answer outranks the settle in the fold, so the
        // settle is read from the machine: it waits for its own time again.
        let Settle::Running(episode) = machine.settle else {
            panic!("{:?}", machine.settle);
        };
        fire(&mut machine, Timer::Settle(episode));
        assert_eq!(machine.settle, Settle::Passed(episode));
    }
}

#[test]
fn the_early_verdict_comes_at_most_once_per_run() {
    let (mut machine, _, check) = forced_loss_completed();
    step_on(&mut machine, Event::Listed(false));
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
    machine.step(Event::Listed(true));
    let button = requested(&mut machine);
    machine.step(Event::Replacing { id: button });
    let mut effects = step_on(&mut machine, completed(button));
    effects.extend(machine.step(Event::Listed(true)));
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    effects.extend(step_on(&mut machine, Event::Listed(false)));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.face().0, DriverSetup::Unknown);
    fire(&mut machine, Timer::Settle(one(settles_in(&effects))));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

/// The launch's request (with `Replacing` when `replacing`) awaits
/// approval; the first look misses (no check is armed: nothing came into
/// place yet) and episode 1's own settle time passes with a read of it
/// showing the copy on; the machine and the request's id.
fn settle_passed_awaiting_approval(replacing: bool) -> (Machine, u64) {
    let (mut machine, activation) = if replacing {
        replacing_launch()
    } else {
        launch_requesting()
    };
    step_on(&mut machine, Event::NeedsApproval { id: activation });
    let effects = step_on(&mut machine, Event::Listed(false));
    assert_eq!(lost_checks_in(&effects), [] as [u64; 0]);
    let episode = one(settles_in(&effects));
    step_on(&mut machine, Event::Refresh);
    fire(&mut machine, Timer::Settle(episode));
    assert_eq!(machine.settle, Settle::Passed(episode));
    assert_eq!(machine.fresh_for, Some(episode));
    (machine, activation)
}

#[test]
fn a_settle_that_passed_before_a_replacement_completed_is_counted_again_from_completed() {
    let (mut machine, activation) = settle_passed_awaiting_approval(true);
    let old = machine.episode;
    let effects = step_on(&mut machine, completed(activation));
    assert_ne!(machine.face().0, DriverSetup::ApprovedNotVisible);
    let episode = one(settles_in(&effects));
    assert_eq!(episode, old + 1);
    assert_eq!(machine.settle, Settle::Running(episode));
    fire(&mut machine, Timer::Settle(old));
    assert_ne!(machine.face().0, DriverSetup::ApprovedNotVisible, "stale");
    assert_eq!(machine.fresh_for, Some(episode), "a read of the new one");
    fire(&mut machine, Timer::Settle(episode));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_completion_without_a_replacement_keeps_its_settle() {
    let (mut machine, activation) = settle_passed_awaiting_approval(false);
    let episode = machine.episode;
    let effects = step_on(&mut machine, completed(activation));
    assert_eq!(settles_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.episode, episode);
    assert_eq!(machine.settle, Settle::Passed(episode));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_second_replacement_that_fails_clears_a_due_waiver_for_the_next_episode() {
    let (mut machine, _, check) = forced_loss_completed();
    step_on(&mut machine, Event::Listed(false));
    step_on(&mut machine, Event::Timer(Timer::LostCheck(check)));
    assert!(machine.waive_due);
    let button = requested(&mut machine);
    machine.step(Event::Replacing { id: button });
    let effects = machine.step(failed(button, 9));
    assert!(!machine.waive_due);
    reads_answer(&mut machine, effects, &[OFF]);
    assert_eq!(machine.settle, Settle::Idle);
    // The pair holds again with no listing in between: a waiver still due
    // would pass this episode at once.
    let read = read_after(&mut machine, Event::Refresh);
    let episode = one(settles_in(&machine.step(found(read, &[ON]))));
    assert_eq!(machine.settle, Settle::Running(episode));
}

const VERDICT_LINE: &str = "this process does not list Garim Camera";

#[test]
fn the_verdict_line_is_logged_once_when_a_check_came_due_before_completed() {
    let mut state = None;
    let lines = log_record::logged(|| {
        let (mut machine, activation, _) = check_due_before_completed();
        let fresh = one(lost_checks_in(&step_on(
            &mut machine,
            completed(activation),
        )));
        step_on(&mut machine, Event::Timer(Timer::LostCheck(fresh)));
        step_on(&mut machine, Event::Listed(false));
        state = Some(machine.face().0);
    });
    assert_eq!(state, Some(DriverSetup::ApprovedNotVisible));
    assert_eq!(count_of(&lines, VERDICT_LINE), 1, "{lines:?}");
}

#[test]
fn a_check_due_before_a_replacement_that_ends_without_completing_keeps_the_settle() {
    let (mut machine, activation, _) = check_due_before_completed();
    let episode = machine.episode;
    assert_eq!(machine.settle, Settle::Running(episode), "no waiver yet");
    step_on(&mut machine, cancelled(activation, 11, true));
    assert_eq!(machine.answer, Some(Answer::SaysNothing));
    assert_ne!(machine.face().0, DriverSetup::ApprovedNotVisible);
    step_on(&mut machine, Event::Listed(false));
    assert_ne!(machine.face().0, DriverSetup::ApprovedNotVisible);
    fire(&mut machine, Timer::Settle(episode));
    assert_eq!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

#[test]
fn a_cap_with_the_old_device_listed_counts_the_stay_from_the_cap() {
    let (mut machine, activation) = replacing_launch();
    assert_eq!(stays_in(&machine.step(Event::Listed(true))), [] as [u64; 0]);
    let stay = one(stays_in(&step_on(
        &mut machine,
        Event::Timer(Timer::Cap(activation)),
    )));
    assert!(machine.snapshot().replacing);
    fire(&mut machine, Timer::Stayed(stay));
    assert!(!machine.snapshot().replacing);
}

#[test]
fn a_cap_or_a_failure_of_the_replacing_request_does_not_restart_the_settle() {
    let (mut machine, activation) = settle_passed_awaiting_approval(true);
    let episode = machine.episode;
    let effects = machine.step(failed(activation, 9));
    assert_eq!(settles_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.episode, episode);
    // The cap fires only before any answer, so its episode is begun by a
    // look while the request is still unanswered (the machine allows it,
    // though the product's watch looks only after the launch step).
    let (mut machine, activation) = replacing_launch();
    let episode = one(settles_in(&step_on(&mut machine, Event::Listed(false))));
    let effects = machine.step(Event::Timer(Timer::Cap(activation)));
    assert_eq!(settles_in(&effects), [] as [u64; 0]);
    assert_eq!(machine.episode, episode);
}

#[test]
fn the_loss_check_is_stale_after_completed() {
    let (mut machine, activation) = replacing_launch();
    machine.step(Event::Listed(true));
    let mut effects = machine.step(Event::Listed(false));
    let lost = one(lost_checks_in(&effects));
    effects.extend(machine.step(completed(activation)));
    reads_answer(&mut machine, effects, &[ON]);
    step_on(&mut machine, Event::Timer(Timer::LostCheck(lost)));
    step_on(&mut machine, Event::Listed(false));
    assert_ne!(machine.face().0, DriverSetup::ApprovedNotVisible);
}

// --- listed_stays -------------------------------------------------------------

/// The published fact.
fn stays(machine: &Machine) -> bool {
    machine.snapshot().listed_stays
}

fn look(machine: &mut Machine, listed: bool) -> Vec<Effect> {
    machine.step(Event::Listed(listed))
}

/// The launch read finds our copy on, its request completes, every read
/// that follows answers `later`, and the camera is listed at two looks.
fn true_path_with(later: &[Entry]) -> Machine {
    let (mut machine, activation) = launch_requesting();
    let effects = machine.step(completed(activation));
    reads_answer(&mut machine, effects, later);
    look(&mut machine, true);
    look(&mut machine, true);
    machine
}

/// The launch read finds our copy on, and its request answers only "our
/// own cancel" (equal versions): the request ends at its `Failed`, and the
/// reads it asked answer `[ON]`. No look yet.
fn own_cancel_ended() -> Machine {
    let (mut machine, activation) = launch_requesting();
    let asked = machine.step(Event::ReplacementCancelled { id: activation });
    machine.step(cancelled(activation, 11, true));
    // The read the cancel asked was submitted while the request was alive;
    // its answer asks the next one, which is the first that can count.
    reads_answer(&mut machine, asked, &[ON]);
    machine
}

#[test]
fn listed_stays_is_false_while_a_request_is_alive_with_the_old_device_listed() {
    let (mut machine, read) = started();
    machine.step(found(read, &[OLD_ON]));
    look(&mut machine, true);
    look(&mut machine, true);
    step_on_entries(&mut machine, Event::Refresh, &[OLD_ON]);
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(machine.request_alive.is_some());
    assert!(!stays(&machine));
}

/// Steps `event` and answers the reads it causes with `entries`.
fn step_on_entries(machine: &mut Machine, event: Event, entries: &[Entry]) -> Vec<Effect> {
    let effects = machine.step(event);
    reads_answer(machine, effects, entries)
}

#[test]
fn listed_stays_is_false_while_an_updates_approval_is_pending() {
    const AWAITING_OURS: Entry = Entry {
        enabled: false,
        awaiting: true,
        uninstalling: false,
        versions: Some(OURS),
    };
    let (mut machine, activation) = {
        let (mut machine, read) = started();
        let activation = one(activations_in(&machine.step(found(read, &[OLD_ON]))));
        (machine, activation)
    };
    step_on_entries(
        &mut machine,
        Event::NeedsApproval { id: activation },
        &[OLD_ON, AWAITING_OURS],
    );
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(!stays(&machine));
}

#[test]
fn listed_stays_is_false_when_a_read_clears_a_first_installs_approval_while_the_request_is_alive() {
    let mut machine = launched(&[]);
    let activation = requested(&mut machine);
    step_on_entries(&mut machine, Event::NeedsApproval { id: activation }, &[ON]);
    assert_eq!(machine.answer, None, "the read cleared the approval");
    look(&mut machine, true);
    look(&mut machine, true);
    assert_eq!(machine.request_alive, Some(activation));
    assert!(!stays(&machine));
}

#[test]
fn listed_stays_is_false_after_a_cap_while_reads_show_the_old_version() {
    let (mut machine, read) = started();
    let activation = one(activations_in(&machine.step(found(read, &[OLD_ON]))));
    machine.step(Event::Replacing { id: activation });
    let effects = fire(&mut machine, Timer::Cap(activation));
    reads_answer(&mut machine, effects, &[OLD_ON]);
    let stay = one(stays_in(&look(&mut machine, true)));
    look(&mut machine, true);
    fire(&mut machine, Timer::ReplacedWindow(activation));
    fire(&mut machine, Timer::Stayed(stay));
    assert!(!machine.snapshot().replacing);
    assert!(!stays(&machine));
}

#[test]
fn listed_stays_is_false_while_a_capped_request_is_outstanding() {
    let (mut machine, _) = capped_and_read(&[ON]);
    look(&mut machine, true);
    look(&mut machine, true);
    step_on(&mut machine, Event::Refresh);
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(!stays(&machine));
}

#[test]
fn listed_stays_is_false_for_a_listing_before_the_request_ended() {
    let (mut machine, activation) = launch_requesting();
    look(&mut machine, true);
    look(&mut machine, true);
    step_on(&mut machine, completed(activation));
    assert!(!stays(&machine));
    look(&mut machine, true);
    assert!(!stays(&machine));
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn listed_stays_is_false_for_a_listing_while_the_launch_read_is_alive() {
    let (mut machine, read) = started();
    look(&mut machine, true);
    look(&mut machine, true);
    let activation = one(activations_in(&machine.step(found(read, &[ON]))));
    let asked = machine.step(Event::ReplacementCancelled { id: activation });
    machine.step(cancelled(activation, 11, true));
    reads_answer(&mut machine, asked, &[ON]);
    assert!(!stays(&machine));
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn listed_stays_needs_two_looks_after_its_read_although_replacing_has_ended() {
    let (mut machine, read) = started();
    let activation = one(activations_in(&machine.step(found(read, &[OLD_ON]))));
    machine.step(Event::Replacing { id: activation });
    step_on(&mut machine, completed(activation));
    let stay = one(stays_in(&look(&mut machine, true)));
    // As a stay timer that could not be scheduled: fired at once.
    fire(&mut machine, Timer::Stayed(stay));
    assert!(!machine.snapshot().replacing);
    assert!(!stays(&machine));
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn a_read_submitted_before_the_request_ended_does_not_count() {
    let (mut machine, activation) = launch_requesting();
    let early = read_after(&mut machine, Event::Refresh);
    machine.step(Event::ReplacementCancelled { id: activation });
    let effects = machine.step(cancelled(activation, 11, true));
    assert_eq!(reads_in(&effects), [] as [u64; 0], "the reread waits");
    let next = one(reads_in(&machine.step(found(early, &[ON]))));
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(!stays(&machine));
    machine.step(found(next, &[ON]));
    assert!(!stays(&machine));
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn listed_stays_is_false_with_an_enabled_copy_of_another_version_beside_ours() {
    assert!(!stays(&true_path_with(&[ON, OLD_ON])));
}

#[test]
fn listed_stays_is_false_when_our_only_copy_is_uninstalling() {
    assert!(!stays(&true_path_with(&[GOING])));
}

#[test]
fn listed_stays_needs_both_version_strings_equal() {
    assert!(!stays(&true_path_with(&[OTHER_SHORT])));
    assert!(!stays(&true_path_with(&[OTHER_BUNDLE])));
}

#[test]
fn an_enabled_entry_of_unknown_versions_makes_listed_stays_false() {
    assert!(!stays(&true_path_with(&[ON, UNKNOWN_ON])));
    assert!(!stays(&true_path_with(&[UNKNOWN_ON])));
}

#[test]
fn listed_stays_is_false_before_the_failed_of_a_cancelled_replacement() {
    let (mut machine, activation) = launch_requesting();
    step_on(&mut machine, Event::ReplacementCancelled { id: activation });
    step_on(&mut machine, Event::Refresh);
    look(&mut machine, true);
    look(&mut machine, true);
    assert_eq!(machine.request_alive, Some(activation));
    assert!(!stays(&machine));
}

#[test]
fn listed_stays_is_false_after_a_cap_until_two_looks_after_the_read_of_our_versions() {
    let (mut machine, activation) = launch_requesting();
    let asked = fire(&mut machine, Timer::Cap(activation));
    machine.step(completed(activation));
    reads_answer(&mut machine, asked, &[ON]);
    assert!(!stays(&machine));
    look(&mut machine, true);
    assert!(!stays(&machine));
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn listed_stays_is_false_for_the_run_after_a_cap_and_a_late_replacing_callback() {
    let (mut machine, read) = started();
    let activation = one(activations_in(&machine.step(found(read, &[OLD_ON]))));
    let asked = fire(&mut machine, Timer::Cap(activation));
    look(&mut machine, true);
    machine.step(Event::Replacing { id: activation });
    machine.step(completed(activation));
    reads_answer(&mut machine, asked, &[ON]);
    step_on(&mut machine, Event::Listed(false));
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(!stays(&machine));
}

#[test]
fn listed_stays_is_false_while_another_version_awaits_approval() {
    assert!(!stays(&true_path_with(&[ON, OLD_AWAITING])));
}

#[test]
fn listed_stays_is_false_after_an_answer_of_after_a_restart() {
    let mut machine = true_path_with(&[ON]);
    let activation = requested(&mut machine);
    step_on(&mut machine, finished_with(activation, Finish::AfterReboot));
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(!stays(&machine));
}

/// The launch's request given up at its cap, then answered "after a
/// restart"; the reads answer `[ON]` and two looks list the camera.
fn late_after_restart() -> Machine {
    let (mut machine, activation) = launch_requesting();
    let asked = fire(&mut machine, Timer::Cap(activation));
    machine.step(finished_with(activation, Finish::AfterReboot));
    reads_answer(&mut machine, asked, &[ON]);
    look(&mut machine, true);
    look(&mut machine, true);
    machine
}

#[test]
fn listed_stays_is_false_after_a_late_answer_of_after_a_restart() {
    assert!(!stays(&late_after_restart()));
}

#[test]
fn a_later_completed_request_does_not_bring_listed_stays_back_after_a_restart() {
    let mut machine = late_after_restart();
    let activation = requested(&mut machine);
    step_on(&mut machine, completed(activation));
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(!stays(&machine));
}

#[test]
fn listed_stays_is_false_when_the_bundled_versions_could_not_be_read() {
    let mut machine = Machine::new(Bounds::PRODUCT, true);
    let unread = Here {
        installed: true,
        ours: None,
    };
    let mut effects = Vec::new();
    let lines = log_record::logged(|| effects = machine.step(Event::Start(unread)));
    assert_eq!(
        info_and_above(&lines),
        [(
            tracing::Level::WARN,
            "the bundled extension's versions could not be read".to_owned()
        )]
    );
    let read = one(reads_in(&effects));
    let activation = one(activations_in(&machine.step(found(read, &[ON]))));
    step_on(&mut machine, completed(activation));
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(!stays(&machine));
}

#[test]
fn one_listed_look_after_the_read_is_not_enough() {
    let (mut machine, activation) = launch_requesting();
    step_on(&mut machine, completed(activation));
    look(&mut machine, true);
    assert!(!stays(&machine));
}

#[test]
fn the_second_listed_look_after_the_read_makes_listed_stays_true() {
    let (mut machine, activation) = launch_requesting();
    step_on(&mut machine, completed(activation));
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn a_not_listed_look_between_them_starts_the_count_again() {
    let (mut machine, activation) = launch_requesting();
    step_on(&mut machine, completed(activation));
    look(&mut machine, true);
    look(&mut machine, false);
    look(&mut machine, true);
    assert!(!stays(&machine));
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn a_reread_that_qualifies_again_keeps_listed_stays() {
    let mut machine = true_path_with(&[ON]);
    assert!(stays(&machine));
    step_on(&mut machine, Event::Timer(Timer::Burst(1)));
    assert!(stays(&machine));
    step_on(&mut machine, Event::Refresh);
    assert!(stays(&machine));
    step_on_entries(&mut machine, Event::Refresh, &[ON, OLD_ON]);
    assert!(!stays(&machine));
}

#[test]
fn a_request_between_two_qualifying_reads_needs_new_looks() {
    let mut machine = true_path_with(&[ON]);
    assert!(stays(&machine));
    let activation = requested(&mut machine);
    assert!(!stays(&machine));
    look(&mut machine, true);
    step_on(&mut machine, completed(activation));
    assert!(!stays(&machine), "right after the qualifying read");
    look(&mut machine, true);
    assert!(!stays(&machine));
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn listed_stays_is_false_while_the_old_copy_is_uninstalling_and_still_listed() {
    assert!(!stays(&true_path_with(&[ON, OLD_GOING])));
}

#[test]
fn listed_stays_is_false_for_the_run_after_a_listing_while_another_version_was_on() {
    let (mut machine, read) = started();
    let activation = one(activations_in(&machine.step(found(read, &[OLD_ON]))));
    look(&mut machine, true);
    machine.step(Event::Replacing { id: activation });
    let lost = look(&mut machine, false);
    let ended = machine.step(completed(activation));
    reads_answer(&mut machine, lost, &[ON]);
    reads_answer(&mut machine, ended, &[ON]);
    let stay = one(stays_in(&look(&mut machine, true)));
    fire(&mut machine, Timer::Stayed(stay));
    look(&mut machine, true);
    assert!(!stays(&machine));
    step_on(&mut machine, Event::Refresh);
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(!stays(&machine));
}

#[test]
fn a_not_listed_look_beside_another_version_is_not_foreign() {
    let (mut machine, read) = started();
    let activation = one(activations_in(&machine.step(found(read, &[OLD_ON]))));
    // Begins a settle episode and asks no read: nothing was listed before.
    let effects = look(&mut machine, false);
    assert_eq!(reads_in(&effects), [] as [u64; 0]);
    machine.step(Event::Replacing { id: activation });
    step_on(&mut machine, completed(activation));
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn listed_stays_is_true_in_a_successor_whose_launch_read_shows_our_versions() {
    let mut machine = own_cancel_ended();
    assert!(machine.in_place_at_launch);
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn listed_stays_is_true_after_an_equal_version_completion_and_two_looks() {
    assert!(stays(&true_path_with(&[ON])));
}

#[test]
fn listed_stays_is_true_with_two_enabled_copies_of_our_versions() {
    assert!(stays(&true_path_with(&[ON, ON])));
}

#[test]
fn listed_stays_is_true_after_its_own_cancel_and_the_failed() {
    let mut machine = own_cancel_ended();
    assert!(!stays(&machine));
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn listed_stays_after_a_completed_replacement_is_true_at_the_second_look_after_its_read() {
    let (mut machine, read) = started();
    let activation = one(activations_in(&machine.step(found(read, &[OLD_ON]))));
    machine.step(Event::Replacing { id: activation });
    step_on(&mut machine, completed(activation));
    fire(&mut machine, Timer::ReplacedWindow(activation));
    assert!(!stays(&machine));
    look(&mut machine, true);
    assert!(!stays(&machine));
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn listed_stays_is_true_after_a_failed_launch_read_and_a_read_of_our_versions() {
    let (mut machine, read) = started();
    machine.step(Event::Timer(Timer::ReadBound(read)));
    assert_eq!(machine.phase, Phase::Ended);
    step_on(&mut machine, Event::Refresh);
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn listed_stays_turns_false_when_the_listing_is_lost() {
    let mut machine = true_path_with(&[ON]);
    assert!(stays(&machine));
    look(&mut machine, false);
    assert!(!stays(&machine));
}

#[test]
fn listed_stays_turns_false_when_the_button_submits_a_request() {
    let mut machine = true_path_with(&[ON]);
    assert!(stays(&machine));
    requested(&mut machine);
    assert!(!stays(&machine));
}

#[test]
fn listed_stays_turns_false_at_a_read_of_another_version() {
    let mut machine = true_path_with(&[ON]);
    assert!(stays(&machine));
    step_on_entries(&mut machine, Event::Refresh, &[OLD_ON]);
    assert!(!stays(&machine));
}

#[test]
fn listed_stays_stands_when_a_later_read_fails() {
    let mut machine = true_path_with(&[ON]);
    assert!(stays(&machine));
    let mut read = read_after(&mut machine, Event::Refresh);
    fire(&mut machine, Timer::ReadBound(read));
    assert!(stays(&machine));
    // Two more counted failures, each of the read its retry made.
    for _ in 0..2 {
        read = one(reads_in(&fire(&mut machine, Timer::Retry(read))));
        fire(&mut machine, Timer::ReadBound(read));
    }
    assert!(machine.fail_streak >= 3, "the state is unreadable");
    assert!(stays(&machine));
}

#[test]
fn listed_stays_stays_false_for_looks_while_the_buttons_request_is_alive() {
    let mut machine = true_path_with(&[ON]);
    assert!(stays(&machine));
    requested(&mut machine);
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(!stays(&machine));
}

/// After the launch's request completed, a read shows `shown`, the camera
/// is listed, then a read shows our copy alone and two looks list it.
fn listed_beside_then_alone(shown: &[Entry]) -> Machine {
    let (mut machine, activation) = launch_requesting();
    step_on_entries(&mut machine, completed(activation), shown);
    look(&mut machine, true);
    step_on(&mut machine, Event::Refresh);
    look(&mut machine, true);
    look(&mut machine, true);
    machine
}

#[test]
fn a_listing_beside_an_uninstalling_copy_of_another_version_is_foreign_for_the_run() {
    assert!(!stays(&listed_beside_then_alone(&[ON, OLD_GOING])));
}

#[test]
fn a_listing_beside_a_switched_on_copy_of_unknown_versions_is_foreign_for_the_run() {
    assert!(!stays(&listed_beside_then_alone(&[ON, UNKNOWN_ON])));
}

#[test]
fn a_copy_of_unknown_versions_awaiting_approval_keeps_listed_stays_false() {
    const AWAITING_UNKNOWN: Entry = Entry {
        enabled: false,
        awaiting: true,
        uninstalling: false,
        versions: None,
    };
    assert!(!stays(&true_path_with(&[ON, AWAITING_UNKNOWN])));
}

#[test]
fn a_late_last_answer_while_the_buttons_request_is_alive_takes_no_mark() {
    let (mut machine, capped) = capped_and_read(&[ON]);
    let button = requested(&mut machine);
    let effects = machine.step(completed(capped));
    assert_eq!(machine.quiet_mark, None);
    reads_answer(&mut machine, effects, &[ON]);
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(!stays(&machine));
    step_on(&mut machine, completed(button));
    look(&mut machine, true);
    look(&mut machine, true);
    assert!(stays(&machine));
}

#[test]
fn at_a_late_last_answer_the_mark_is_taken_before_the_read() {
    let (mut machine, capped) = capped_and_read(&[ON]);
    let read = one(reads_in(&machine.step(completed(capped))));
    let mark = machine.quiet_mark.expect("nothing is outstanding");
    assert!(read > mark, "read {read}, mark {mark}");
}

// --- activations from an ended launch ----------------------------------------

/// The kind of an event, one per `Event` variant and one per `Timer`
/// variant, so a test can say which kinds it stepped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum EventKind {
    Start,
    Found,
    Failed,
    Finished,
    NeedsApproval,
    ReplacementCancelled,
    Replacing,
    NotSubmitted,
    Listed,
    Request,
    Refresh,
    Observed,
    ReadBound,
    Cap,
    Settle,
    Burst,
    Retry,
    Confirm,
    FindingEnd,
    ReplacedWindow,
    LostCheck,
    Stayed,
    UserOpened,
}

const EVENT_KINDS: [EventKind; 23] = [
    EventKind::Start,
    EventKind::Found,
    EventKind::Failed,
    EventKind::Finished,
    EventKind::NeedsApproval,
    EventKind::ReplacementCancelled,
    EventKind::Replacing,
    EventKind::NotSubmitted,
    EventKind::Listed,
    EventKind::Request,
    EventKind::Refresh,
    EventKind::Observed,
    EventKind::ReadBound,
    EventKind::Cap,
    EventKind::Settle,
    EventKind::Burst,
    EventKind::Retry,
    EventKind::Confirm,
    EventKind::FindingEnd,
    EventKind::ReplacedWindow,
    EventKind::LostCheck,
    EventKind::Stayed,
    EventKind::UserOpened,
];

/// Each kind's position in `EVENT_KINDS`. No wildcard arm, so a new
/// `EventKind` does not compile until it has a position;
/// `the_kind_list_holds_each_kind_at_its_position` then checks that every
/// list entry sits at its kind's position. A kind given a position past the
/// list's end is not caught by either.
fn kind_index(kind: EventKind) -> usize {
    match kind {
        EventKind::Start => 0,
        EventKind::Found => 1,
        EventKind::Failed => 2,
        EventKind::Finished => 3,
        EventKind::NeedsApproval => 4,
        EventKind::ReplacementCancelled => 5,
        EventKind::Replacing => 6,
        EventKind::NotSubmitted => 7,
        EventKind::Listed => 8,
        EventKind::Request => 9,
        EventKind::Refresh => 10,
        EventKind::Observed => 11,
        EventKind::ReadBound => 12,
        EventKind::Cap => 13,
        EventKind::Settle => 14,
        EventKind::Burst => 15,
        EventKind::Retry => 16,
        EventKind::Confirm => 17,
        EventKind::FindingEnd => 18,
        EventKind::ReplacedWindow => 19,
        EventKind::LostCheck => 20,
        EventKind::Stayed => 21,
        EventKind::UserOpened => 22,
    }
}

/// Every list entry sits at its kind's position, so no kind is listed
/// twice or out of place.
fn the_kind_list_holds_each_kind_at_its_position() {
    for (i, kind) in EVENT_KINDS.into_iter().enumerate() {
        assert_eq!(kind_index(kind), i, "{kind:?}");
    }
}

/// No wildcard arm, so a new `Event` or `Timer` variant does not compile
/// here until it has a kind.
fn event_kind(event: &Event) -> EventKind {
    match *event {
        Event::Start(_) => EventKind::Start,
        Event::Found { .. } => EventKind::Found,
        Event::Failed { .. } => EventKind::Failed,
        Event::Finished { .. } => EventKind::Finished,
        Event::NeedsApproval { .. } => EventKind::NeedsApproval,
        Event::ReplacementCancelled { .. } => EventKind::ReplacementCancelled,
        Event::Replacing { .. } => EventKind::Replacing,
        Event::NotSubmitted { .. } => EventKind::NotSubmitted,
        Event::Listed(_) => EventKind::Listed,
        Event::Request => EventKind::Request,
        Event::Refresh => EventKind::Refresh,
        Event::Observed => EventKind::Observed,
        Event::UserOpened => EventKind::UserOpened,
        Event::Timer(timer) => match timer {
            Timer::ReadBound(_) => EventKind::ReadBound,
            Timer::Cap(_) => EventKind::Cap,
            Timer::Settle(_) => EventKind::Settle,
            Timer::Burst(_) => EventKind::Burst,
            Timer::Retry(_) => EventKind::Retry,
            Timer::Confirm(_) => EventKind::Confirm,
            Timer::FindingEnd(_) => EventKind::FindingEnd,
            Timer::ReplacedWindow(_) => EventKind::ReplacedWindow,
            Timer::LostCheck(_) => EventKind::LostCheck,
            Timer::Stayed(_) => EventKind::Stayed,
        },
    }
}

/// Steps a machine whose launch has ended and checks the statement the
/// tests below pin: no activation is submitted unless the event is
/// `Request`, and then at most one. `history` collects every event stepped,
/// for the panic message.
fn step_quiet(machine: &mut Machine, event: Event, history: &mut Vec<Event>) -> Vec<Effect> {
    assert_eq!(machine.phase, Phase::Ended, "the launch has not ended");
    let request = event == Event::Request;
    history.push(event.clone());
    let effects = machine.step(event);
    let activations = activations_in(&effects);
    let allowed = usize::from(request);
    assert!(
        activations.len() <= allowed,
        "activations {activations:?} after {history:?}"
    );
    effects
}

/// The machine and the effects of each step that built it, for the timers
/// those steps armed.
type Built = (Machine, Vec<Vec<Effect>>);

/// A new machine with each of `events` stepped in turn; the effects of
/// each step.
fn stepped(events: Vec<Event>) -> Built {
    let mut machine = Machine::new(Bounds::PRODUCT, true);
    let steps = events
        .into_iter()
        .map(|event| machine.step(event))
        .collect();
    (machine, steps)
}

fn at_rest_events() -> Vec<Event> {
    vec![
        Event::Start(installed()),
        found(1, &[ON]),
        completed(2),
        found(3, &[ON]),
    ]
}

/// As `launched(&[ON])`: read 1, activation 2, re-read 3; nothing alive.
fn at_rest() -> Built {
    let (machine, steps) = stepped(at_rest_events());
    assert_eq!(machine.phase, Phase::Ended);
    assert_eq!((machine.read_alive, machine.request_alive), (None, None));
    (machine, steps)
}

fn at_rest_with_a_request_in_flight_events() -> Vec<Event> {
    vec![
        Event::Start(installed()),
        found(1, &[ON]),
        Event::ReplacementCancelled { id: 2 },
        Event::Listed(true),
    ]
}

/// The launch request 2 answered only "replacement cancelled", which ends
/// the launch and keeps the request alive; its re-read 3 is in flight and
/// the camera is listed.
fn at_rest_with_a_request_in_flight() -> Built {
    let (machine, steps) = stepped(at_rest_with_a_request_in_flight_events());
    assert_eq!(machine.phase, Phase::Ended);
    assert_eq!(machine.face().0, DriverSetup::Approved);
    assert_eq!(machine.request_alive, Some(2));
    (machine, steps)
}

fn with_an_unanswered_request_events() -> Vec<Event> {
    let mut events = at_rest_events();
    events.push(Event::Request);
    events
}

/// `at_rest`, then the button's request 4, unanswered.
fn with_an_unanswered_request() -> Built {
    let (machine, steps) = stepped(with_an_unanswered_request_events());
    assert_eq!(machine.request_alive, Some(4));
    (machine, steps)
}

fn after_a_replacement_events() -> Vec<Event> {
    let mut events = with_an_unanswered_request_events();
    events.extend([Event::Replacing { id: 4 }, completed(4)]);
    events
}

/// `at_rest`, then the button's request 4 answered "replace" and completed.
fn after_a_replacement() -> Built {
    let (machine, steps) = stepped(after_a_replacement_events());
    assert_eq!(machine.replaced, Replaced::Open(4));
    (machine, steps)
}

fn ended_with_no_entry_events() -> Vec<Event> {
    vec![Event::Start(installed()), found(1, &[])]
}

/// As `launched(&[])`: the launch read found no entry, so nothing was
/// submitted.
fn ended_with_no_entry() -> Built {
    let (machine, steps) = stepped(ended_with_no_entry_events());
    assert_eq!(machine.phase, Phase::Ended);
    (machine, steps)
}

/// Every event that carries the id of a request, for `id`.
fn id_samples(id: u64) -> Vec<Event> {
    let finishes = [Finish::Completed, Finish::AfterReboot, Finish::Unknown(1)];
    let mut samples = vec![
        found(id, &[ON]),
        failed(id, 1),
        Event::NeedsApproval { id },
        Event::ReplacementCancelled { id },
        Event::Replacing { id },
        Event::NotSubmitted { id },
        Event::Timer(Timer::ReadBound(id)),
        Event::Timer(Timer::Cap(id)),
        Event::Timer(Timer::Retry(id)),
        Event::Timer(Timer::Confirm(id)),
        Event::Timer(Timer::ReplacedWindow(id)),
    ];
    samples.extend(finishes.map(|result| Event::Finished { id, result }));
    samples
}

/// Every timer that carries a count, for `n`.
fn counter_samples(n: u64) -> Vec<Event> {
    [
        Timer::Settle(n),
        Timer::FindingEnd(n),
        Timer::LostCheck(n),
        Timer::Stayed(n),
    ]
    .map(Event::Timer)
    .to_vec()
}

/// From an ended launch, a step submits an activation only if its event is
/// `Request`, and then at most one. It holds because `submit_activation`
/// has two callers: the `Request` arm of `apply`, and `decide`, which runs
/// only while the phase is `Reading`, which only `start` sets, once.
/// Part 1 steps every kind of event; part 2 steps each timer while it is
/// live; part 3 shows that `Request` does submit, so the check is not vacuous.
#[test]
fn an_ended_launch_submits_an_activation_only_on_request() {
    every_kind_but_request_submits_nothing();
    every_timer_while_live_submits_nothing();
    a_request_submits_when_no_request_is_alive();
}

/// `Request` submits one activation when no request is alive, none while
/// one is, and one again once it has ended (answered, or capped).
fn a_request_submits_when_no_request_is_alive() {
    let mut history = Vec::new();
    let (mut machine, _) = at_rest();
    let effects = step_quiet(&mut machine, Event::Request, &mut history);
    assert_eq!(activations_in(&effects).len(), 1, "{history:?}");

    let mut history = Vec::new();
    let (mut machine, _) = at_rest_with_a_request_in_flight();
    let effects = step_quiet(&mut machine, Event::Request, &mut history);
    assert_eq!(activations_in(&effects), [] as [u64; 0], "{history:?}");
    step_quiet(&mut machine, completed(2), &mut history);
    let effects = step_quiet(&mut machine, Event::Request, &mut history);
    assert_eq!(activations_in(&effects).len(), 1, "{history:?}");

    let mut history = Vec::new();
    let (mut machine, _) = with_an_unanswered_request();
    let effects = step_quiet(&mut machine, Event::Request, &mut history);
    assert_eq!(activations_in(&effects), [] as [u64; 0], "{history:?}");
    let effects = step_quiet(&mut machine, Event::Timer(Timer::Cap(4)), &mut history);
    assert_eq!(reads_in(&effects).len(), 1, "{history:?}");
    assert_eq!(activations_in(&effects), [] as [u64; 0], "{history:?}");
    let effects = step_quiet(&mut machine, Event::Request, &mut history);
    assert!(one(activations_in(&effects)) > 4, "{history:?}");
}

/// The timer the step's effects arm, of the kind `kind`; panics if that
/// step armed none, since the sequence then no longer reaches the timer.
fn armed(effects: &[Effect], kind: EventKind) -> Event {
    effects
        .iter()
        .find_map(|e| match *e {
            Effect::After(timer, _) if event_kind(&Event::Timer(timer)) == kind => {
                Some(Event::Timer(timer))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {kind:?} armed in {effects:?}"))
}

/// Steps `timer` with `step_quiet`, and checks that its live arm in
/// `Machine::timer` ran: `fired` is false before the step and true after,
/// which a stale timer (whose arm changes nothing) cannot make true.
fn fire_live(machine: &mut Machine, timer: Event, history: &mut Vec<Event>, fired: Fired) {
    assert!(!fired(machine), "already as if fired: {history:?}");
    let label = format!("{timer:?}");
    step_quiet(machine, timer, history);
    assert!(fired(machine), "{label} was not live after {history:?}");
}

/// What a timer's live arm changes, read from the machine.
type Fired = fn(&Machine) -> bool;

/// Steps `arming` on the machine, then at once fires the timer of `kind`
/// that the last of those steps armed, checked with `fired`.
fn arm_and_fire(mut built: Built, arming: &[Event], kind: EventKind, fired: Fired) {
    let machine = &mut built.0;
    let mut history = Vec::new();
    let mut effects = Vec::new();
    for event in arming {
        effects = step_quiet(machine, event.clone(), &mut history);
    }
    let timer = armed(&effects, kind);
    fire_live(machine, timer, &mut history, fired);
}

/// Fires the timer of `kind` that the builder's last step armed, checked
/// with `fired`.
fn fire_from_last_step(built: Built, kind: EventKind, fired: Fired) {
    let (mut machine, steps) = built;
    let timer = armed(steps.last().map_or(&[][..], Vec::as_slice), kind);
    fire_live(&mut machine, timer, &mut Vec::new(), fired);
}

/// Each `Timer` variant, taken from the effects of the step that armed it
/// and stepped next; each fire is checked to have run the timer's live arm.
fn every_timer_while_live_submits_nothing() {
    let refresh_read = 4;
    arm_and_fire(at_rest(), &[Event::Refresh], EventKind::ReadBound, |m| {
        !m.is_read(4)
    });
    arm_and_fire(
        at_rest(),
        &[Event::Refresh, failed(refresh_read, 1)],
        EventKind::Retry,
        |m| m.retry_alive.is_none(),
    );
    fire_from_last_step(with_an_unanswered_request(), EventKind::Cap, |m| {
        m.request_alive.is_none()
    });
    // `Burst` has no guard, so it is always live; this checks its arm ran.
    arm_and_fire(at_rest(), &[Event::Observed], EventKind::Burst, |m| {
        m.reread
    });
    arm_and_fire(
        at_rest(),
        &[Event::Listed(true), Event::Listed(false)],
        EventKind::Settle,
        |m| matches!(m.settle, Settle::Passed(_)),
    );
    fire_from_last_step(after_a_replacement(), EventKind::Confirm, |m| {
        m.confirming.is_none()
    });
    fire_from_last_step(after_a_replacement(), EventKind::ReplacedWindow, |m| {
        m.replaced == Replaced::Closed
    });
    arm_and_fire(
        after_a_replacement(),
        &[Event::Listed(true)],
        EventKind::Stayed,
        |m| m.stayed,
    );
    arm_and_fire(
        after_a_replacement(),
        &[Event::Listed(false)],
        EventKind::LostCheck,
        |m| m.check_fired,
    );
    let no_entry_reread = 2;
    arm_and_fire(
        ended_with_no_entry(),
        &[Event::Refresh, found(no_entry_reread, &[ON])],
        EventKind::FindingEnd,
        |m| m.finding_until.is_none(),
    );
}

/// Every kind but `Request`, with the ids that are live in some builder
/// (2, 3, 4) and a stale one, on a fresh machine each time. Pins coverage
/// of kinds, not that each event was live.
fn every_kind_but_request_submits_nothing() {
    the_kind_list_holds_each_kind_at_its_position();
    let mut samples = vec![
        Event::Start(installed()),
        Event::Listed(true),
        Event::Listed(false),
        Event::Refresh,
        Event::Observed,
        Event::UserOpened,
        Event::Timer(Timer::Burst(1)),
        Event::Timer(Timer::Burst(2)),
    ];
    for id in [2, 3, 4, 999] {
        samples.extend(id_samples(id));
    }
    for n in [1, 999] {
        samples.extend(counter_samples(n));
    }
    let builders: [fn() -> Built; 3] = [
        at_rest,
        at_rest_with_a_request_in_flight,
        with_an_unanswered_request,
    ];
    let mut stepped = BTreeSet::new();
    for build in builders {
        for event in &samples {
            let (mut machine, _) = build();
            stepped.insert(event_kind(event));
            step_quiet(&mut machine, event.clone(), &mut Vec::new());
        }
    }
    for kind in EVENT_KINDS {
        assert!(
            kind == EventKind::Request || stepped.contains(&kind),
            "{kind:?} was not stepped"
        );
    }
}

/// Adds to the walk's pool what a step's effects make possible next: each
/// armed timer, each answer of a submitted read or activation.
fn feed(pool: &mut Vec<Event>, effects: &[Effect]) {
    for effect in effects {
        match *effect {
            Effect::After(timer, _) => pool.push(Event::Timer(timer)),
            Effect::SubmitRead(id) => pool.extend([
                found(id, &[ON]),
                found(id, &[]),
                failed(id, 1),
                Event::NotSubmitted { id },
            ]),
            Effect::SubmitActivation(id) => {
                pool.extend([
                    Event::NeedsApproval { id },
                    Event::Replacing { id },
                    Event::ReplacementCancelled { id },
                    failed(id, 1),
                    Event::NotSubmitted { id },
                ]);
                let finishes = [Finish::Completed, Finish::AfterReboot, Finish::Unknown(1)];
                pool.extend(finishes.map(|result| Event::Finished { id, result }));
            }
            Effect::Release(_)
            | Effect::LaunchEnded
            | Effect::Observe
            | Effect::NothingToRead
            | Effect::EnsureStartAgent => {}
        }
    }
}

/// The walks' own record of "requests at rest" and of how the last read
/// ended (the alive read's id from `Effect::SubmitRead`, its end from the
/// events that end it), kept only from the events
/// stepped and the effects each step returned, never from the machine's
/// fields.
#[derive(Default)]
struct RestRecord {
    /// `Effect::LaunchEnded` was seen.
    launch_ended: bool,
    /// The activation submitted last, until its last answer or its cap.
    alive: Option<u64>,
    /// `alive` has had an answer of any kind.
    answered: bool,
    /// Activations given up at their cap, until their last answer.
    capped: Vec<u64>,
    /// The read submitted last, until an event ends it.
    read: Option<u64>,
    /// How the last read that ended ended; `None` before any has.
    ended: Option<LastRead>,
    /// `Event::UserOpened` was stepped.
    opened: bool,
    /// `Effect::EnsureStartAgent` given so far.
    agent_asks: usize,
}

impl RestRecord {
    /// Takes in one step: its event, then the effects it returned.
    fn take(&mut self, event: &Event, effects: &[Effect]) {
        let read_end = match *event {
            Event::Found { id, .. } => Some((id, LastRead::Answered)),
            Event::Failed { id, .. }
            | Event::NotSubmitted { id }
            | Event::Timer(Timer::ReadBound(id)) => Some((id, LastRead::Failed)),
            _ => None,
        };
        if let Some((id, how)) = read_end
            && self.read == Some(id)
        {
            self.read = None;
            self.ended = Some(how);
        }
        match *event {
            Event::NeedsApproval { id } | Event::ReplacementCancelled { id }
                if self.alive == Some(id) =>
            {
                self.answered = true;
            }
            Event::Finished { id, .. } | Event::Failed { id, .. } | Event::NotSubmitted { id }
                if self.alive == Some(id) =>
            {
                self.alive = None;
            }
            Event::Timer(Timer::Cap(id)) if self.alive == Some(id) && !self.answered => {
                self.alive = None;
                self.capped.push(id);
            }
            Event::Finished { id, .. } | Event::Failed { id, .. } if self.capped.contains(&id) => {
                self.capped.retain(|&c| c != id);
            }
            _ => {}
        }
        self.opened |= *event == Event::UserOpened;
        for effect in effects {
            match *effect {
                Effect::LaunchEnded => self.launch_ended = true,
                Effect::SubmitActivation(id) => {
                    self.alive = Some(id);
                    self.answered = false;
                }
                Effect::SubmitRead(id) => self.read = Some(id),
                Effect::EnsureStartAgent => self.agent_asks += 1,
                _ => {}
            }
        }
        // Builder steps included: at most one ask per run, never before the
        // user's opening.
        assert!(self.agent_asks <= 1, "asked {} times", self.agent_asks);
        assert!(
            self.agent_asks == 0 || self.opened,
            "asked before an opening"
        );
    }

    fn at_rest(&self) -> bool {
        self.launch_ended && self.alive.is_none() && self.capped.is_empty()
    }

    fn last_read(&self) -> LastRead {
        self.ended.unwrap_or(LastRead::NothingRead)
    }

    /// Takes in one step and checks the machine's facts against the record.
    fn check(&mut self, machine: &Machine, event: &Event, effects: &[Effect], history: &[Event]) {
        self.take(event, effects);
        if effects.contains(&Effect::EnsureStartAgent) {
            assert!(
                machine.window_start && machine.installed && machine.read.switched_on(),
                "asked without a window start and a switched-on read: {history:?}"
            );
        }
        assert_eq!(rests(machine), self.at_rest(), "{history:?}");
        assert_eq!(
            machine.snapshot().last_read,
            self.last_read(),
            "{history:?}"
        );
    }
}

/// One walk from the builder `start`: each pick takes an event from the
/// pool, from its last 12 entries when the pick's flag is set (so the
/// answers and timers the last steps made are often taken soon), else from
/// all of it. After every step, "requests at rest" and the last read are
/// what `RestRecord` says, the record having first taken in the builder's
/// steps; and the start agent is asked for at most once in the whole walk,
/// only after `Event::UserOpened` and only at a step that leaves a window
/// start from an installed bundle with a switched-on read.
fn walk(start: usize, picks: &[(bool, proptest::sample::Index)]) {
    type Start = (fn() -> Vec<Event>, fn() -> Built);
    let builders: [Start; 5] = [
        (at_rest_events, at_rest),
        (
            at_rest_with_a_request_in_flight_events,
            at_rest_with_a_request_in_flight,
        ),
        (
            with_an_unanswered_request_events,
            with_an_unanswered_request,
        ),
        (after_a_replacement_events, after_a_replacement),
        (ended_with_no_entry_events, ended_with_no_entry),
    ];
    let (events, build) = builders[start];
    let (mut machine, steps) = build();
    let mut record = RestRecord::default();
    for (event, effects) in events().iter().zip(&steps) {
        record.take(event, effects);
    }
    assert_eq!(rests(&machine), record.at_rest(), "after the builder");
    assert_eq!(
        machine.snapshot().last_read,
        record.last_read(),
        "after the builder"
    );
    let mut pool = vec![
        Event::Request,
        Event::Refresh,
        Event::Observed,
        Event::Listed(true),
        Event::Listed(false),
        Event::UserOpened,
    ];
    pool.extend(id_samples(999));
    for effects in &steps {
        feed(&mut pool, effects);
    }
    let mut history = Vec::new();
    for (recent, index) in picks {
        let from = if *recent {
            pool.len().saturating_sub(12)
        } else {
            0
        };
        let event = pool[from + index.index(pool.len() - from)].clone();
        let effects = step_quiet(&mut machine, event.clone(), &mut history);
        record.check(&machine, &event, &effects, &history);
        feed(&mut pool, &effects);
    }
}

proptest::proptest! {
    /// No walk of up to 40 steps from an ended launch submits an activation
    /// on any event but `Request`, nor more than one on a `Request`. Adds
    /// breadth to `an_ended_launch_submits_an_activation_only_on_request`
    /// and claims no coverage; `step_quiet` prints the events of a failing
    /// walk.
    #[test]
    fn no_walk_from_an_ended_launch_submits_an_activation_except_on_request(
        start in 0..5usize,
        picks in proptest::collection::vec(
            (proptest::bool::ANY, proptest::arbitrary::any::<proptest::sample::Index>()),
            0..=40,
        ),
    ) {
        walk(start, &picks);
    }
}

// --- listed_stays over random walks -------------------------------------------

/// What the walks' reads answer.
const WALK_READS: [&[Entry]; 6] = [
    &[ON],
    &[OLD_ON],
    &[ON, OLD_GOING],
    &[],
    &[OLD_AWAITING, ON],
    &[UNKNOWN_ON],
];

/// Our copy alone, judged by the checker itself: a switched-on copy of our
/// versions not being uninstalled, and no copy of other or unknown versions
/// switched on or awaiting approval.
fn ours_alone(entries: &[Entry]) -> bool {
    let ours = |e: &Entry| e.versions == Some(OURS);
    entries
        .iter()
        .any(|e| e.enabled && !e.uninstalling && ours(e))
        && !entries
            .iter()
            .any(|e| (e.enabled || e.awaiting) && !ours(e))
}

/// The checker's own record of a walk. It is kept from the events stepped
/// and the machine's state before and after each step (phase, the alive
/// read and request, the last read, the id counter), never from the fields
/// that compute the fact: it notes requests given up at their cap and
/// their last answers itself.
#[derive(Default)]
struct StaysRecord {
    history: Vec<Event>,
    capped: Vec<u64>,
    mark: Option<u64>,
    qualified: bool,
    looks: u8,
    foreign_seen: bool,
    restart_seen: bool,
    /// The history index of the first answered qualifying read since the
    /// mark was taken.
    first_qualifying: Option<usize>,
    /// The fact was true after some step.
    true_seen: bool,
}

impl StaysRecord {
    /// Steps `event` and checks the fact against the record.
    fn step(&mut self, machine: &mut Machine, event: Event) -> Vec<Effect> {
        let next_id = machine.next_id;
        let read_alive = machine.read_alive.map(|(id, _)| id);
        let request_alive = machine.request_alive;
        let other_on = machine
            .read
            .entries()
            .iter()
            .any(|e| e.enabled && e.versions != Some(OURS));
        let effects = machine.step(event.clone());
        self.history.push(event.clone());
        match event {
            Event::Timer(Timer::Cap(id))
                if request_alive == Some(id) && machine.request_alive.is_none() =>
            {
                self.capped.push(id);
            }
            Event::Finished { id, result } if request_alive == Some(id) => {
                self.restart_seen |= result == Finish::AfterReboot;
            }
            Event::Finished { id, result } if self.capped.contains(&id) => {
                self.restart_seen |= result == Finish::AfterReboot;
                self.capped.retain(|&c| c != id);
            }
            Event::Failed { id, .. } if self.capped.contains(&id) => {
                self.capped.retain(|&c| c != id);
            }
            Event::Found { id, ref entries } if read_alive == Some(id) => {
                let qualifies = self.mark.is_some_and(|mark| id > mark) && ours_alone(entries);
                if !qualifies || !self.qualified {
                    self.looks = 0;
                }
                self.qualified = qualifies;
                if qualifies && self.first_qualifying.is_none() {
                    self.first_qualifying = Some(self.history.len() - 1);
                }
            }
            Event::Listed(true) => {
                self.foreign_seen |= other_on;
                if self.qualified {
                    self.looks = (self.looks + 1).min(2);
                }
            }
            Event::Listed(false) => self.looks = 0,
            _ => {}
        }
        self.follow_quiet(machine, next_id);
        if machine.listed_stays() {
            self.true_seen = true;
            self.check();
        }
        effects
    }

    /// The mark: the id counter before the step at which nothing of the
    /// run became outstanding (no read is submitted inside such a step
    /// before the mark is taken).
    fn follow_quiet(&mut self, machine: &Machine, next_id: u64) {
        let quiet = machine.phase == Phase::Ended
            && machine.request_alive.is_none()
            && self.capped.is_empty();
        let mark = match (quiet, self.mark) {
            (false, _) => None,
            (true, None) => Some(next_id),
            (true, kept) => kept,
        };
        if mark != self.mark {
            self.mark = mark;
            self.qualified = false;
            self.looks = 0;
            self.first_qualifying = None;
        }
    }

    fn check(&self) {
        let history = &self.history;
        assert!(self.mark.is_some(), "not quiet: {history:?}");
        assert!(self.qualified, "no qualifying read: {history:?}");
        assert_eq!(self.looks, 2, "{history:?}");
        assert!(!self.foreign_seen, "a foreign listing: {history:?}");
        assert!(
            !self.restart_seen,
            "an answer of after a restart: {history:?}"
        );
        // From the history alone: after the first qualifying read since the
        // mark, two listed looks with no not-listed look between or after.
        let first = self.first_qualifying.expect("a qualifying read");
        let after = &history[first + 1..];
        let since_unlisted = after
            .iter()
            .rposition(|e| *e == Event::Listed(false))
            .map_or(after, |at| &after[at + 1..]);
        let listed = since_unlisted
            .iter()
            .filter(|e| **e == Event::Listed(true))
            .count();
        assert!(listed >= 2, "{history:?}");
    }
}

/// Adds what a step's effects make possible next: each armed timer, each
/// answer of a submitted read (`WALK_READS`, a failure, not submitted) and
/// of a submitted activation (every kind; they stay in the pool, so late
/// answers come too).
fn feed_stays(pool: &mut Vec<Event>, effects: &[Effect]) {
    for effect in effects {
        match *effect {
            Effect::SubmitRead(id) => {
                pool.extend(WALK_READS.map(|entries| found(id, entries)));
                pool.extend([failed(id, 1), Event::NotSubmitted { id }]);
            }
            Effect::SubmitActivation(_) | Effect::After(..) => feed(pool, &[*effect]),
            Effect::Release(_)
            | Effect::LaunchEnded
            | Effect::Observe
            | Effect::NothingToRead
            | Effect::EnsureStartAgent => {}
        }
    }
}

/// A walk from `Start` (installed, our versions known) over `picks` as
/// `walk` takes them; whether the fact was true after some step. After
/// every step, "requests at rest" and the last read are also checked
/// against `RestRecord`.
fn walk_stays(picks: &[(bool, proptest::sample::Index)]) -> bool {
    let mut machine = Machine::new(Bounds::PRODUCT, true);
    let mut record = StaysRecord::default();
    let mut rest = RestRecord::default();
    let mut pool = vec![
        Event::Request,
        Event::Refresh,
        Event::Listed(true),
        Event::Listed(false),
    ];
    let start = Event::Start(installed());
    let effects = record.step(&mut machine, start.clone());
    rest.check(&machine, &start, &effects, &record.history);
    feed_stays(&mut pool, &effects);
    for (recent, index) in picks {
        let from = if *recent {
            pool.len().saturating_sub(12)
        } else {
            0
        };
        let event = pool[from + index.index(pool.len() - from)].clone();
        let effects = record.step(&mut machine, event.clone());
        rest.check(&machine, &event, &effects, &record.history);
        feed_stays(&mut pool, &effects);
    }
    record.true_seen
}

fn stays_picks() -> impl proptest::strategy::Strategy<Value = Vec<(bool, proptest::sample::Index)>>
{
    proptest::collection::vec(
        (
            proptest::bool::ANY,
            proptest::arbitrary::any::<proptest::sample::Index>(),
        ),
        0..=60,
    )
}

proptest::proptest! {
    /// No walk of up to 60 steps from `Start` makes the fact true unless
    /// nothing of the run is outstanding and two listed looks followed the
    /// qualifying reads, by the checker's own record (`StaysRecord`).
    #[test]
    fn no_walk_makes_listed_stays_true_unless_nothing_is_outstanding_and_two_looks_followed_qualifying_reads(
        picks in stays_picks(),
    ) {
        walk_stays(&picks);
    }
}

/// The checker is not vacuous: on a fixed path the fact is true, and the
/// checker passes at every step.
#[test]
fn the_walk_reaches_listed_stays_true_on_a_fixed_path() {
    let mut machine = Machine::new(Bounds::PRODUCT, true);
    let mut record = StaysRecord::default();
    // Ids: read 1, activation 2, read 3, refresh 4, the button's 5, read
    // 6, refresh 7; no timer fires.
    for event in [
        Event::Start(installed()),
        found(1, &[ON]),
        completed(2),
        found(3, &[ON]),
        Event::Listed(true),
        Event::Listed(true),
        Event::Refresh,
        found(4, &[ON]),
        Event::Request,
        completed(5),
        found(6, &[ON]),
        Event::Refresh,
        found(7, &[ON]),
        Event::Listed(true),
        Event::Listed(true),
    ] {
        record.step(&mut machine, event);
    }
    assert!(record.true_seen);
    assert!(machine.listed_stays());
}

/// The random walks reach the fact: of 1,000 walks drawn from proptest's
/// fixed-seed runner, at least one makes it true.
#[test]
fn some_random_walks_reach_listed_stays_true() {
    use proptest::strategy::{Strategy, ValueTree};
    let mut runner = proptest::test_runner::TestRunner::deterministic();
    let strategy = stays_picks();
    let reached = (0..1000)
        .filter(|_| {
            let picks = strategy
                .new_tree(&mut runner)
                .expect("a vector of picks")
                .current();
            walk_stays(&picks)
        })
        .count();
    assert!(reached > 0);
}

// --- how long the set-up takes to say "not listed" ---------------------------

const NS: Duration = Duration::from_nanos(1);
/// A read's delay where a test does not choose one: just inside its bound.
const D: Duration = READ_BOUND.saturating_sub(NS);
/// A short read, for tests whose point is not the read's delay.
const QUICK: Duration = Duration::from_millis(250);
/// When the launch read answers, with the copy on, and the launch's
/// activation is submitted.
const LAUNCH_READ: Duration = Duration::from_secs(1);
/// When the launch's activation answers: inside its cap.
const T_C: Duration = Duration::from_secs(2);
/// Several times the value, for runs that must say nothing.
const LONG: Duration = Duration::from_secs(150);
/// The reader watch's own period.
const LOOK: Duration = Bounds::PRODUCT.look;

/// A read's answer as a test scripts it, from the read's count (0 is the
/// launch read) and the instant it was submitted: after how long, and the
/// entries.
type ReadScript = Box<dyn FnMut(usize, Duration) -> (Duration, Vec<Entry>)>;

/// Drives a `Machine` on a virtual clock as the shell runs it on its queue.
/// Every `Effect::After` is delivered at its due instant, none dropped: the
/// shell has no cancel, and the machine's guards ignore stale ids
/// (`Timer::Burst` carries none and must arrive). Events due at one instant
/// are delivered in the order they were scheduled. Every submitted read is
/// answered by the script; activations are answered by events the test
/// schedules. Every submit is accepted and every timer scheduled, so no
/// effect raises an event that would have to be stepped at once. The state
/// is recorded after each delivered event, as the shell publishes once per
/// handled event.
struct Run {
    machine: Machine,
    now: Duration,
    /// (due, sequence, event): timers, looks and answers alike.
    queue: Vec<(Duration, u64, Event)>,
    seq: u64,
    script: ReadScript,
    /// (instant submitted, id) of each read.
    reads: Vec<(Duration, u64)>,
    activations: Vec<u64>,
    /// (instant armed, timer, due) of each timer.
    armed: Vec<(Duration, Timer, Duration)>,
    /// (instant, event, state after it) of each delivered event.
    steps: Vec<(Duration, Event, DriverSetup)>,
}

impl Run {
    fn new(script: impl FnMut(usize, Duration) -> (Duration, Vec<Entry>) + 'static) -> Run {
        Run {
            machine: Machine::new(Bounds::PRODUCT, true),
            now: Duration::ZERO,
            queue: Vec::new(),
            seq: 0,
            script: Box::new(script),
            reads: Vec::new(),
            activations: Vec::new(),
            armed: Vec::new(),
            steps: Vec::new(),
        }
    }

    fn at(&mut self, due: Duration, event: Event) {
        self.seq += 1;
        self.queue.push((due, self.seq, event));
    }

    /// A look that says "not listed" at `first` and every `every` after it,
    /// up to `until`.
    fn looks(&mut self, first: Duration, every: Duration, until: Duration) {
        let mut at = first;
        while at <= until {
            self.at(at, Event::Listed(false));
            at += every;
        }
    }

    /// Delivers everything due at or before `until`, by (due, sequence).
    fn advance_to(&mut self, until: Duration) {
        while let Some(next) = self.next_due(until) {
            let (due, _, event) = self.queue.swap_remove(next);
            self.now = due;
            for effect in self.machine.step(event.clone()) {
                self.carry_out(effect);
            }
            self.steps.push((due, event, self.state()));
        }
        self.now = until;
    }

    fn next_due(&self, until: Duration) -> Option<usize> {
        let due = self.queue.iter().enumerate();
        due.filter(|(_, (at, _, _))| *at <= until)
            .min_by_key(|(_, (at, seq, _))| (*at, *seq))
            .map(|(index, _)| index)
    }

    fn carry_out(&mut self, effect: Effect) {
        match effect {
            Effect::SubmitRead(id) => {
                let (delay, entries) = (self.script)(self.reads.len(), self.now);
                self.reads.push((self.now, id));
                self.at(self.now + delay, Event::Found { id, entries });
            }
            Effect::SubmitActivation(id) => self.activations.push(id),
            Effect::After(timer, delay) => {
                self.armed.push((self.now, timer, self.now + delay));
                self.at(self.now + delay, Event::Timer(timer));
            }
            Effect::Release(_)
            | Effect::LaunchEnded
            | Effect::Observe
            | Effect::NothingToRead
            | Effect::EnsureStartAgent => {}
        }
    }

    /// Through the product's snapshot and fold.
    fn state(&self) -> DriverSetup {
        self.machine.snapshot().state
    }

    /// The state after the last event delivered at or before `at`.
    fn state_at(&self, at: Duration) -> DriverSetup {
        let before = self.steps.iter().rev().find(|(t, _, _)| *t <= at);
        before.expect("an event was delivered by then").2
    }

    /// The instant of the first step that resulted in `state`.
    fn first(&self, state: DriverSetup) -> Option<Duration> {
        let step = self.steps.iter().find(|(_, _, s)| *s == state);
        step.map(|(at, _, _)| *at)
    }

    fn read_instants(&self) -> Vec<Duration> {
        self.reads.iter().map(|(at, _)| *at).collect()
    }
}

/// A `Run` from `Start` at 0 whose launch read answers at `LAUNCH_READ` with
/// the copy on, and whose later reads `rest` answers; it stands at
/// `LAUNCH_READ`. The id of the launch's activation.
fn launched_run(
    mut rest: impl FnMut(usize, Duration) -> (Duration, Vec<Entry>) + 'static,
) -> (Run, u64) {
    let mut run = Run::new(move |nth, at| {
        if nth == 0 {
            (LAUNCH_READ, vec![ON])
        } else {
            rest(nth, at)
        }
    });
    run.at(Duration::ZERO, Event::Start(installed()));
    run.advance_to(LAUNCH_READ);
    let activation = one(run.activations.clone());
    (run, activation)
}

/// Runs to `first_look` plus the value; the instant of the first "not
/// listed" verdict, if it was said by then.
fn verdict_within(run: &mut Run, first_look: Duration) -> Option<Duration> {
    run.advance_to(first_look + NOT_LISTED_VERDICT_WITHIN);
    run.first(DriverSetup::ApprovedNotVisible)
        .filter(|said| said.saturating_sub(first_look) <= NOT_LISTED_VERDICT_WITHIN)
}

/// The entries a read shows.
fn copy(on: bool) -> Vec<Entry> {
    vec![if on { ON } else { OFF }]
}

#[test]
fn the_run_delivers_timers_in_due_order_and_ties_in_scheduling_order() {
    let s = Duration::from_secs;
    let mut run = Run::new(|_, _| (D, copy(true)));
    // Not started: the machine ignores these, and the order is the Run's.
    for (due, n) in [(s(3), 1), (s(1), 2), (s(2), 3), (s(1), 4), (s(4), 5)] {
        run.at(due, Event::Timer(Timer::Stayed(n)));
    }
    run.advance_to(s(3));
    let delivered: Vec<(Duration, Event)> = run
        .steps
        .iter()
        .map(|(at, event, _)| (*at, event.clone()))
        .collect();
    let stayed = |n| Event::Timer(Timer::Stayed(n));
    assert_eq!(
        delivered,
        [
            (s(1), stayed(2)),
            (s(1), stayed(4)),
            (s(2), stayed(3)),
            (s(3), stayed(1)),
        ]
    );
    assert_eq!(run.now, s(3));
    assert_eq!(run.queue.len(), 1, "the one due later waits");
}

#[test]
fn the_run_delivers_a_superseded_timer_and_the_machine_ignores_it() {
    let s = Duration::from_secs;
    let (mut run, activation) = launched_run(|_, _| (QUICK, copy(true)));
    run.at(T_C, completed(activation));
    for (at, listed) in [(s(20), true), (s(21), false), (s(22), true), (s(23), false)] {
        run.at(at, Event::Listed(listed));
    }
    run.advance_to(s(60));
    let settles: Vec<(Timer, Duration)> = run
        .armed
        .iter()
        .filter(|(_, timer, _)| matches!(timer, Timer::Settle(_)))
        .map(|&(_, timer, due)| (timer, due))
        .collect();
    let [(first, first_due), (_, second_due)] = settles[..] else {
        panic!("two episodes: {settles:?}");
    };
    assert_eq!((first_due, second_due), (s(21) + SETTLE, s(23) + SETTLE));
    let superseded = run
        .steps
        .iter()
        .find(|(at, event, _)| *at == first_due && *event == Event::Timer(first))
        .expect("the superseded timer is delivered");
    assert_eq!(superseded.2, DriverSetup::Unknown, "and ignored");
    assert_eq!(run.first(DriverSetup::ApprovedNotVisible), Some(second_due));
    let delivered = run
        .steps
        .iter()
        .filter(|(_, e, _)| matches!(e, Event::Timer(_)));
    let due = run.armed.iter().filter(|(_, _, due)| *due <= s(60));
    assert_eq!(
        delivered.count(),
        due.count(),
        "every timer due is delivered"
    );
}

/// The Run of `a_fresh_read_after_the_episode_began_lets_settle_say_restart`'s
/// and `switched_off_while_running_is_awaiting_approval_not_restart`'s
/// steps: the launch, a listing at 20 s lost at 21 s, the read that loss
/// asks, and the settle. Reads submitted from 21 s on show `then`. The
/// states after the launch, the loss, the read and the settle.
fn driven_like_launched_then_unlisted(then: bool) -> Vec<DriverSetup> {
    let s = Duration::from_secs;
    let (mut run, activation) = launched_run(move |_, at| (QUICK, copy(at < s(21) || then)));
    run.at(T_C, completed(activation));
    run.at(s(20), Event::Listed(true));
    run.at(s(21), Event::Listed(false));
    run.advance_to(s(40));
    assert!(run.read_instants().contains(&s(21)), "the loss asks a read");
    assert!(
        run.armed.iter().any(|&(at, timer, due)| at == s(21)
            && matches!(timer, Timer::Settle(_))
            && due == s(21) + SETTLE),
        "the loss begins the episode"
    );
    [s(19), s(21), s(21) + QUICK, s(21) + SETTLE]
        .map(|at| run.state_at(at))
        .to_vec()
}

#[test]
fn the_run_reproduces_a_fresh_read_after_the_episode_began_lets_settle_say_restart() {
    let mut machine = launched(&[ON]);
    let mut by_hand = vec![machine.face().0];
    let (episode, read) = unlisted(&mut machine);
    by_hand.push(machine.face().0);
    machine.step(found(read, &[ON]));
    by_hand.push(machine.face().0);
    machine.step(Event::Timer(Timer::Settle(episode)));
    by_hand.push(machine.face().0);
    assert_eq!(by_hand.last(), Some(&DriverSetup::ApprovedNotVisible));
    assert_eq!(driven_like_launched_then_unlisted(true), by_hand);
}

#[test]
fn the_run_reproduces_switched_off_while_running_is_awaiting_approval_not_restart() {
    let mut machine = launched(&[ON]);
    let mut by_hand = vec![machine.face().0];
    let (episode, read) = unlisted(&mut machine);
    by_hand.push(machine.face().0);
    machine.step(found(read, &[OFF]));
    by_hand.push(machine.face().0);
    machine.step(Event::Timer(Timer::Settle(episode)));
    by_hand.push(machine.face().0);
    assert_eq!(by_hand.last(), Some(&DriverSetup::AwaitingApproval));
    assert_eq!(driven_like_launched_then_unlisted(false), by_hand);
}

/// Case (a) at its worst: the launch completes at `T_C`, the first look
/// answers at `T_C`, and later looks fall at `T_C + HALF + k * LOOK`, off
/// the instants of the timers and the reads' answers; reads submitted
/// before `T_C + SETTLE` show the copy off and later ones on; every read
/// answers `D` after it was submitted.
fn late_on_run() -> Run {
    let (mut run, activation) = launched_run(|_, at| (D, copy(at >= T_C + SETTLE)));
    run.at(T_C, completed(activation));
    run.at(T_C, Event::Listed(false));
    run.looks(T_C + HALF, LOOK, T_C + LONG);
    run
}

/// Half a second: looks at this phase tie with no timer or read's answer.
const HALF: Duration = Duration::from_millis(500);

/// The timeline of the design, instant by instant, written by hand from
/// the machine's code and not from the constant.
#[test]
fn a_copy_read_off_until_the_confirming_read_is_said_not_listed_one_settle_after_it_reads_on() {
    let mut run = late_on_run();
    let activation = one(run.activations.clone());
    run.advance_to(T_C);
    assert!(run.machine.completed_here);
    assert_eq!(run.machine.confirming, Some(activation));
    for (timer, due) in [
        (Timer::Burst(1), T_C + Duration::from_secs(1)),
        (Timer::Burst(2), T_C + Duration::from_secs(2)),
        (Timer::Confirm(activation), T_C + SETTLE),
    ] {
        assert!(run.armed.contains(&(T_C, timer, due)), "{timer:?}");
    }
    assert_eq!(run.state(), DriverSetup::Unknown);

    run.advance_to(T_C + D);
    assert_eq!(run.machine.read, Read::Entries(copy(false)), "read 1 off");
    assert!(run.machine.read_alive.is_some(), "read 2 in flight");
    assert_eq!(run.state(), DriverSetup::Unknown);

    run.advance_to(T_C + 2 * D);
    assert_eq!(run.machine.read, Read::Entries(copy(false)), "read 2 off");
    assert_eq!(run.machine.read_alive, None, "no read in flight");
    assert_eq!(run.state(), DriverSetup::Unknown);

    run.advance_to(T_C + SETTLE);
    assert!(
        run.machine.read_alive.is_some(),
        "read 3, the confirming one"
    );
    assert_eq!(run.state(), DriverSetup::Unknown);

    let on_at = T_C + SETTLE + D;
    run.advance_to(on_at);
    assert!(run.machine.read.switched_on(), "read 3 on");
    let episode = run.machine.episode;
    assert!(
        run.armed
            .contains(&(on_at, Timer::Settle(episode), on_at + SETTLE)),
        "the episode begins in the step of the 'on' answer"
    );
    assert_ne!(run.machine.fresh_for, Some(episode));
    assert_eq!(run.state(), DriverSetup::Unknown);

    // The looks fall at T_C + 0.5 s + 5 s * k: the next after the "on"
    // answer.
    let next_look = T_C + Duration::from_millis(20_500);
    run.advance_to(next_look + D);
    assert_eq!(run.machine.fresh_for, Some(episode), "the fresh read");
    assert_eq!(run.state(), DriverSetup::Unknown);

    let verdict = T_C + SETTLE + D + SETTLE;
    run.advance_to(verdict);
    let said = run
        .steps
        .iter()
        .position(|(_, _, s)| *s == DriverSetup::ApprovedNotVisible)
        .expect("said");
    assert_eq!(run.steps[said].0, verdict);
    assert_eq!(run.steps[said - 1].2, DriverSetup::Unknown);
    assert_eq!(
        run.read_instants(),
        [Duration::ZERO, T_C, T_C + D, T_C + SETTLE, next_look]
    );
}

/// The one test that fails when the constant is larger than the machine
/// needs: the late-on timeline's verdict, counted from its first look, lies
/// within 1 µs below the constant (reads answer strictly before their
/// bound, so the constant is a supremum). The `…_comes_within_its_bound_…`
/// tests pass on a padded constant and must not be taken for this one.
#[test]
fn the_not_listed_verdict_within_is_the_late_on_timeline() {
    let mut run = late_on_run();
    run.advance_to(T_C + LONG);
    let said = run.first(DriverSetup::ApprovedNotVisible).expect("said") - T_C;
    let below = NOT_LISTED_VERDICT_WITHIN.saturating_sub(Duration::from_micros(1));
    assert!(
        below < said && said <= NOT_LISTED_VERDICT_WITHIN,
        "said {said:?} after the first look; the constant is {NOT_LISTED_VERDICT_WITHIN:?}"
    );
}

#[test]
fn the_not_listed_verdict_comes_within_its_bound_when_the_launch_completed_and_the_copy_reads_on_at_once()
 {
    let (mut run, activation) = launched_run(|_, _| (D, copy(true)));
    run.at(T_C, completed(activation));
    run.looks(T_C, LOOK, T_C + LONG);
    assert!(verdict_within(&mut run, T_C).is_some(), "{:?}", run.steps);
}

#[test]
fn the_not_listed_verdict_comes_within_its_bound_when_the_episode_begins_with_the_read() {
    let (mut run, activation) = launched_run(|nth, _| (QUICK, copy(nth != 1)));
    run.at(T_C, completed(activation));
    let first_look = T_C + Duration::from_millis(500);
    run.looks(first_look, LOOK, T_C + LONG);
    let said = verdict_within(&mut run, first_look);
    // Read 1 (at the completion) shows the copy off; read 2, asked by the
    // first burst step, shows it on.
    let on_at = T_C + BURST[0] + QUICK;
    assert!(
        run.armed
            .iter()
            .any(|&(at, timer, _)| at == on_at && matches!(timer, Timer::Settle(_))),
        "the episode begins with read 2's answer, after a look"
    );
    assert!(said.is_some(), "{:?}", run.steps);
}

#[test]
fn the_not_listed_verdict_comes_within_its_bound_after_this_runs_replacement() {
    let (mut run, activation) = launched_run(|_, _| (D, copy(true)));
    run.at(T_C - QUICK, Event::Replacing { id: activation });
    run.at(T_C, completed(activation));
    run.looks(T_C, LOOK, T_C + LONG);
    assert!(verdict_within(&mut run, T_C).is_some(), "{:?}", run.steps);
}

#[test]
fn the_not_listed_verdict_comes_within_its_bound_after_a_replacement_garim_cancelled() {
    let (mut run, activation) = launched_run(|_, _| (D, copy(true)));
    run.at(T_C, Event::ReplacementCancelled { id: activation });
    let ours = cancelled(
        activation,
        OSSystemExtensionErrorCode::RequestCanceled.0,
        true,
    );
    run.at(T_C + QUICK, ours);
    run.looks(T_C, LOOK, T_C + LONG);
    assert!(verdict_within(&mut run, T_C).is_some(), "{:?}", run.steps);
}

#[test]
fn the_not_listed_verdict_comes_within_its_bound_after_the_requests_cap() {
    let (mut run, _) = launched_run(|_, _| (D, copy(true)));
    // The cap was armed before the looks were scheduled, so the first look
    // comes after the step that ended the launch.
    let capped = LAUNCH_READ + REQUEST_CAP;
    run.looks(capped, LOOK, capped + LONG);
    assert!(
        verdict_within(&mut run, capped).is_some(),
        "{:?}",
        run.steps
    );
}

/// A request given up at its cap whose late answer asks a read just before
/// the first not-listed look: that read, submitted before the settle
/// episode began, is still in flight at the episode's next look, which then
/// asks no fresh read; the fresh read comes one watch gap later. The cap's
/// own read can do the same; the delay stays below one read's bound.
#[test]
fn a_late_answer_of_a_capped_request_delays_the_verdict_by_less_than_a_reads_bound() {
    let ms = Duration::from_millis;
    let verdict = |late: bool| {
        // Every read answers 4.999 s after it is submitted, with the copy on.
        let (mut run, activation) = launched_run(move |_, _| (ms(4_999), copy(true)));
        if late {
            // The cap came at 6 s and its read answered at 10.999 s.
            run.at(ms(11_000), completed(activation));
        }
        // No gap between looks is longer than `SETTLE - READ_BOUND`.
        for look in [11_010, 15_990, 25_980] {
            run.at(ms(look), Event::Listed(false));
        }
        run.advance_to(ms(60_000));
        run.first(DriverSetup::ApprovedNotVisible)
    };
    let first_look = ms(11_010);
    let with_late = verdict(true).expect("said with the late answer");
    let without = verdict(false).expect("said without it");
    assert_eq!(with_late, ms(30_979), "the read asked at the third look");
    assert_eq!(without, ms(26_010), "at the settle");
    assert!(with_late - first_look < NOT_LISTED_VERDICT_WITHIN);
    assert!(with_late - without < READ_BOUND);
}

/// Which read first shows the copy on in the loop below.
#[derive(Clone, Copy, Debug)]
enum OnFromRead {
    First,
    Second,
    Confirming,
}

#[test]
fn the_not_listed_verdict_comes_within_its_bound_for_every_first_look_and_read_delay() {
    let s = Duration::from_secs;
    // Read 1's delay decides the burst chain, so it takes every value; the
    // later reads take the extremes and the burst's edges, which keeps the
    // loop near a second (all seven for all four reads took 6.4 s).
    let delays = [Duration::ZERO, s(1), BURST[1] - NS, s(2), s(3), s(4), D];
    let later = [Duration::ZERO, s(1), BURST[1] - NS, D];
    let half = Duration::from_millis(500);
    let first_looks: Vec<Duration> = std::iter::once(Duration::ZERO)
        .chain((0..=SETTLE.as_secs()).map(|n| s(n) + half))
        .collect();
    let ons = [
        OnFromRead::First,
        OnFromRead::Second,
        OnFromRead::Confirming,
    ];
    for every in [LOOK, SETTLE - READ_BOUND] {
        for on_from in ons {
            for &first in &first_looks {
                for d1 in delays {
                    for d2 in later {
                        for d3 in later {
                            for d4 in later {
                                let chosen = [d1, d2, d3, d4];
                                let (mut run, activation) = launched_run(move |nth, at| {
                                    let delay = chosen.get(nth - 1).copied().unwrap_or(D);
                                    let on = match on_from {
                                        OnFromRead::First => true,
                                        OnFromRead::Second => nth >= 2,
                                        OnFromRead::Confirming => at >= T_C + SETTLE,
                                    };
                                    (delay, copy(on))
                                });
                                run.at(T_C, completed(activation));
                                let first_look = T_C + first;
                                let until = first_look + NOT_LISTED_VERDICT_WITHIN;
                                run.looks(first_look, every, until);
                                assert!(
                                    verdict_within(&mut run, first_look).is_some(),
                                    "looks every {every:?} from T_C + {first:?}, {on_from:?}, \
                                     delays {chosen:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

/// `LONG` is several times the value.
fn assert_long_enough() {
    assert!(LONG >= 4 * NOT_LISTED_VERDICT_WITHIN);
}

#[test]
fn a_launch_ended_by_needs_approval_is_not_said_not_listed_while_it_waits() {
    assert_long_enough();
    let (mut run, activation) = launched_run(|_, _| (D, copy(true)));
    run.at(T_C, Event::NeedsApproval { id: activation });
    run.looks(T_C, LOOK, T_C + LONG);
    run.advance_to(T_C + LONG);
    assert_eq!(run.first(DriverSetup::ApprovedNotVisible), None);
    let after = run.steps.iter().filter(|(at, _, _)| *at >= T_C);
    assert!(
        after
            .into_iter()
            .all(|(_, _, s)| *s == DriverSetup::AwaitingApproval)
    );
}

#[test]
fn a_read_that_turns_off_again_starts_the_settle_again() {
    let s = Duration::from_secs;
    let off_from = T_C + s(10);
    let on_again = T_C + s(30);
    let (mut run, activation) =
        launched_run(move |_, at| (QUICK, copy(at < off_from || at >= on_again)));
    run.at(T_C, completed(activation));
    run.at(off_from, Event::Refresh);
    run.at(on_again, Event::Refresh);
    run.looks(T_C, LOOK, T_C + LONG);
    run.advance_to(T_C + LONG);
    assert_eq!(
        run.state_at(off_from + QUICK),
        DriverSetup::AwaitingApproval
    );
    // Counted from the read that showed the copy on again, not the first look.
    assert_eq!(
        run.first(DriverSetup::ApprovedNotVisible),
        Some(on_again + QUICK + SETTLE)
    );
}

/// Case (a) with every read after the launch's showing `entries`: the
/// confirming read does not show the copy on.
fn never_on_after_the_completion(entries: &'static [Entry]) -> Run {
    assert_long_enough();
    let (mut run, activation) = launched_run(move |_, _| (D, entries.to_vec()));
    run.at(T_C, completed(activation));
    run.looks(T_C, LOOK, T_C + LONG);
    run.advance_to(T_C + LONG);
    assert_eq!(run.first(DriverSetup::ApprovedNotVisible), None);
    assert_eq!(
        run.read_instants().last(),
        Some(&(T_C + SETTLE)),
        "no read is asked after the confirming one"
    );
    run
}

/// Holds only with no read asked from outside (a refresh, a reported change).
#[test]
fn a_confirming_read_that_reads_off_leaves_awaiting_approval_and_no_verdict() {
    let run = never_on_after_the_completion(&[OFF]);
    assert_eq!(run.state(), DriverSetup::AwaitingApproval);
}

/// Holds only with no read asked from outside (a refresh, a reported change).
#[test]
fn a_confirming_read_that_reads_off_leaves_not_requested_and_no_verdict() {
    let run = never_on_after_the_completion(&[]);
    assert_eq!(run.state(), DriverSetup::NotRequested);
}

#[test]
fn a_confirming_read_that_misses_its_bound_is_said_later_than_the_value() {
    let confirming = T_C + SETTLE;
    // Its answer comes after its bound, never tied with it.
    let late = READ_BOUND + Duration::from_millis(500);
    let (mut run, activation) = launched_run(move |_, at| {
        let delay = if at == confirming { late } else { D };
        (delay, copy(at >= confirming))
    });
    run.at(T_C, completed(activation));
    // Off the tie with the confirming read's bound at `T_C + 20 s`.
    let first_look = T_C + HALF;
    run.looks(first_look, LOOK, T_C + LONG);
    run.advance_to(T_C + LONG);
    let said = run
        .first(DriverSetup::ApprovedNotVisible)
        .expect("said, later");
    assert!(
        said - first_look > NOT_LISTED_VERDICT_WITHIN,
        "said at {said:?}"
    );
}

#[test]
fn a_refresh_in_flight_at_the_confirm_puts_the_confirming_read_off_and_the_verdict_comes_later_than_the_value()
 {
    let refresh = T_C + Duration::from_secs(11);
    let (mut run, activation) = launched_run(move |_, at| (D, copy(at > refresh)));
    run.at(T_C, completed(activation));
    run.at(refresh, Event::Refresh);
    let first_look = T_C + HALF;
    run.looks(first_look, LOOK, T_C + LONG);
    run.advance_to(T_C + LONG);
    // The refresh's read, still in flight at `Timer::Confirm`, answers at
    // `refresh + D`; the confirming read is submitted then.
    assert!(
        run.read_instants().contains(&(refresh + D)),
        "{:?}",
        run.read_instants()
    );
    let said = run
        .first(DriverSetup::ApprovedNotVisible)
        .expect("said, later");
    assert!(said - T_C > NOT_LISTED_VERDICT_WITHIN, "said at {said:?}");
}

#[test]
fn the_public_doc_quotes_the_settle_time_less_a_reads_bound() {
    // The doc of `NOT_LISTED_VERDICT_WITHIN` in the shared `setup.rs` quotes
    // this number ("no stretch of 10 s"); change it with this test.
    assert_eq!(SETTLE - READ_BOUND, Duration::from_secs(10));
}
