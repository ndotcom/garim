// SPDX-License-Identifier: GPL-3.0-or-later
//! The install's sequence (ADR-0029, "Amendment, 2026-12-14 (third): the
//! install's sequence"), driven through a scripted fake of its seams, and
//! `prepare` with fake tools. Nothing here writes a file, runs a tool,
//! reaches the network or starts an application; one test reads this
//! crate's own `updater/install.rs`. Time is an `Instant` the test builds.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use garim_vcam::ReaderCount;

use crate::platform::{
    AtPath, BundleRefusal, InPlaceRefusal, Launch, PutBackFor, Swapped, Unmoved, UnpackError,
    UpdateStart,
};
use crate::updater::Version;
use crate::updater::conditions::{Asked, Blocked};
use crate::updater::install::{
    Ended, Failure, Inputs, Install, Job, NotBegun, NotLaunched, Outcome, Parts, Prepared, Tools,
    Why, Zip, prepare,
};

// ---- prepare, with fake tools ----

/// What the fake `same_file` answers.
#[derive(Clone, Copy)]
enum Same {
    Yes,
    No,
    Unreadable,
}

/// The fake tools' answers, and the tool after which the install is
/// abandoned (`"start"`: before anything).
struct ToolScript {
    same: Same,
    unpack: Result<PathBuf, UnpackError>,
    check: Result<(), BundleRefusal>,
    discard: bool,
    abandon_after: Option<&'static str>,
}

impl ToolScript {
    fn good() -> ToolScript {
        ToolScript {
            same: Same::Yes,
            unpack: Ok(PathBuf::from("/scratch/update/new/Garim.app")),
            check: Ok(()),
            discard: true,
            abandon_after: None,
        }
    }
}

/// The zip every test installs.
fn zip() -> Zip {
    Zip {
        path: PathBuf::from("/scratch/update/Garim-0.2.0-macos-arm64.zip"),
        version: Version::parse("0.2.0").unwrap(),
        sha256: "ab".repeat(32),
    }
}

/// Runs `prepare` on the fake tools: its answer, the tools called in
/// order, and the paths each was handed.
fn run_prepare(script: ToolScript) -> (Prepared, Vec<&'static str>, Vec<PathBuf>) {
    let log: RefCell<Vec<&'static str>> = RefCell::new(Vec::new());
    let paths: RefCell<Vec<PathBuf>> = RefCell::new(Vec::new());
    let abandoned = AtomicBool::new(script.abandon_after == Some("start"));
    let called = |name: &'static str, path: &Path| {
        log.borrow_mut().push(name);
        paths.borrow_mut().push(path.to_path_buf());
        if script.abandon_after == Some(name) {
            abandoned.store(true, Ordering::SeqCst);
        }
    };
    let same_file = |path: &Path, sha256: &str| {
        assert_eq!(sha256, zip().sha256);
        called("same_file", path);
        match script.same {
            Same::Yes => Ok(true),
            Same::No => Ok(false),
            Same::Unreadable => Err(io::Error::other("unreadable")),
        }
    };
    let mut unpack = |zip_path: &Path, update_dir: &Path| {
        assert_eq!(update_dir, Path::new("/scratch/update"));
        called("unpack", zip_path);
        script.unpack.clone()
    };
    let check = |app: &Path| {
        called("check", app);
        script.check
    };
    let discard = |update_dir: &Path| {
        called("discard", update_dir);
        script.discard
    };
    let remove_zip = |path: &Path| called("remove_zip", path);
    let mut tools = Tools {
        same_file: &same_file,
        unpack: &mut unpack,
        check: &check,
        discard: &discard,
        remove_zip: &remove_zip,
    };
    let answer = prepare(&zip(), Path::new("/scratch/update"), &abandoned, &mut tools);
    (answer, log.into_inner(), paths.into_inner())
}

#[test]
fn the_file_is_hashed_again_before_anything_is_unpacked() {
    let (answer, log, paths) = run_prepare(ToolScript::good());
    assert_eq!(answer, Prepared::Ready);
    assert_eq!(log, ["same_file", "unpack", "check"]);
    assert_eq!(paths[0], zip().path);
    assert_eq!(paths[1], zip().path);
}

#[test]
fn a_wrong_file_unpacks_nothing_and_is_removed() {
    let (answer, log, paths) = run_prepare(ToolScript {
        same: Same::No,
        ..ToolScript::good()
    });
    assert_eq!(answer, Prepared::WrongFile);
    assert_eq!(log, ["same_file", "remove_zip"]);
    assert_eq!(paths[1], zip().path);
}

#[test]
fn an_unreadable_file_unpacks_nothing_and_stays() {
    let (answer, log, _) = run_prepare(ToolScript {
        same: Same::Unreadable,
        ..ToolScript::good()
    });
    assert_eq!(answer, Prepared::Unreadable);
    assert_eq!(log, ["same_file"]);
}

/// The unpack's own contract removes what it made; `prepare` adds nothing.
#[test]
fn an_unpack_error_is_handed_on_and_nothing_more_is_done() {
    for error in [
        UnpackError::Place,
        UnpackError::Tool,
        UnpackError::Entries,
        UnpackError::Quarantine,
    ] {
        let (answer, log, _) = run_prepare(ToolScript {
            unpack: Err(error),
            ..ToolScript::good()
        });
        assert_eq!(answer, Prepared::Unpack(error));
        assert_eq!(log, ["same_file", "unpack"]);
    }
}

#[test]
fn a_refused_bundle_is_discarded_and_its_zip_removed() {
    let (answer, log, paths) = run_prepare(ToolScript {
        check: Err(BundleRefusal::Team),
        ..ToolScript::good()
    });
    assert_eq!(answer, Prepared::Refused(BundleRefusal::Team, true));
    assert_eq!(
        log,
        ["same_file", "unpack", "check", "discard", "remove_zip"]
    );
    assert_eq!(paths[3], Path::new("/scratch/update"));
    assert_eq!(paths[4], zip().path);
}

#[test]
fn an_abandoned_prepare_discards_what_it_unpacked_and_keeps_the_zip() {
    let cases: [(&str, &[&str]); 4] = [
        ("start", &[]),
        ("same_file", &["same_file"]),
        ("unpack", &["same_file", "unpack", "discard"]),
        ("check", &["same_file", "unpack", "check", "discard"]),
    ];
    for (after, expected) in cases {
        let (answer, log, _) = run_prepare(ToolScript {
            abandon_after: Some(after),
            ..ToolScript::good()
        });
        assert_eq!(answer, Prepared::Abandoned { discarded: true }, "{after}");
        assert_eq!(log, expected, "{after}");
    }
}

#[test]
fn a_discard_that_fails_is_told_in_the_answer() {
    for after in ["unpack", "check"] {
        let (answer, _, _) = run_prepare(ToolScript {
            abandon_after: Some(after),
            discard: false,
            ..ToolScript::good()
        });
        assert_eq!(answer, Prepared::Abandoned { discarded: false }, "{after}");
    }
    let (answer, _, _) = run_prepare(ToolScript {
        check: Err(BundleRefusal::Version),
        discard: false,
        ..ToolScript::good()
    });
    assert_eq!(answer, Prepared::Refused(BundleRefusal::Version, false));
}

#[test]
fn the_check_runs_on_the_path_the_unpack_gave() {
    let given = PathBuf::from("/elsewhere/new/Garim.app");
    let (_, log, paths) = run_prepare(ToolScript {
        unpack: Ok(given.clone()),
        ..ToolScript::good()
    });
    assert_eq!(log[2], "check");
    assert_eq!(paths[2], given);
}

// ---- the fake seams ----

/// A mutating call the machine made, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Seal(bool),
    HideWindow,
    Start(Job),
    Abandon,
    RemoveZip(PathBuf),
    ReleaseLock,
    Launch(UpdateStart, bool),
    LastWindow(AtPath),
    Exit,
}

/// A query the machine made, recorded apart from the calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Query {
    /// `standing`, with who asked and the instant it was asked for.
    Standing(Asked, Instant),
    StaleAfter,
    Readers,
    Finished,
    Launched,
    LastWindowClosed,
}

/// The scripted seams: answers set by the test, every call recorded, and
/// a clock that is the instant `t0` plus what the test adds.
struct Fake {
    t0: Instant,
    calls: Vec<Call>,
    queries: RefCell<Vec<Query>>,
    standing: Result<(), Blocked>,
    stale_after: Option<Duration>,
    readers: (ReaderCount, Option<Instant>),
    answers: VecDeque<Outcome>,
    released: bool,
    launched: Option<Launch>,
    closed: bool,
}

impl Fake {
    /// Conditions hold, a 10 s bound is published, no count is copied, no
    /// job has answered, the lock releases, no launch answer, no window
    /// closed.
    fn new() -> Fake {
        Fake {
            t0: Instant::now(),
            calls: Vec::new(),
            queries: RefCell::new(Vec::new()),
            standing: Ok(()),
            stale_after: Some(BOUND),
            readers: (ReaderCount::Unknown, None),
            answers: VecDeque::new(),
            released: true,
            launched: None,
            closed: false,
        }
    }

    /// The instant `ms` milliseconds after `t0`.
    fn at(&self, ms: u64) -> Instant {
        self.t0 + Duration::from_millis(ms)
    }

    /// The queries made so far, and forgets them.
    fn take_queries(&self) -> Vec<Query> {
        self.queries.take()
    }

    fn asked(&self, query: Query) {
        self.queries.borrow_mut().push(query);
    }
}

impl Parts for Fake {
    fn standing(&self, asked: Asked, now: Instant) -> Result<(), Blocked> {
        self.asked(Query::Standing(asked, now));
        self.standing
    }
    fn stale_after(&self) -> Option<Duration> {
        self.asked(Query::StaleAfter);
        self.stale_after
    }
    fn readers(&self) -> (ReaderCount, Option<Instant>) {
        self.asked(Query::Readers);
        self.readers
    }
    fn seal(&mut self, sealed: bool) {
        self.calls.push(Call::Seal(sealed));
    }
    fn hide_window(&mut self) {
        self.calls.push(Call::HideWindow);
    }
    fn start(&mut self, job: Job) {
        self.calls.push(Call::Start(job));
    }
    fn abandon(&mut self) {
        self.calls.push(Call::Abandon);
    }
    fn finished(&mut self) -> Option<Outcome> {
        self.asked(Query::Finished);
        self.answers.pop_front()
    }
    fn remove_zip(&mut self, zip: &Path) {
        self.calls.push(Call::RemoveZip(zip.to_path_buf()));
    }
    fn release_lock(&mut self) -> bool {
        self.calls.push(Call::ReleaseLock);
        self.released
    }
    fn launch(&mut self, start: UpdateStart, wants_front: bool) {
        self.calls.push(Call::Launch(start, wants_front));
    }
    fn launched(&self) -> Option<Launch> {
        self.asked(Query::Launched);
        self.launched
    }
    fn last_window(&mut self, at_path: AtPath) {
        self.calls.push(Call::LastWindow(at_path));
    }
    fn last_window_closed(&self) -> bool {
        self.asked(Query::LastWindowClosed);
        self.closed
    }
    fn exit(&mut self) {
        self.calls.push(Call::Exit);
    }
}

/// The bound the fake publishes.
const BOUND: Duration = Duration::from_secs(10);

#[test]
fn the_fake_records_calls_in_order_and_queries_apart() {
    let mut fake = Fake::new();
    fake.answers.push_back(Outcome::Discarded(true));
    fake.seal(true);
    assert_eq!(fake.standing(Asked::Pressed, fake.at(0)), Ok(()));
    fake.start(Job::Discard);
    assert_eq!(fake.finished(), Some(Outcome::Discarded(true)));
    assert_eq!(fake.finished(), None);
    fake.exit();
    assert_eq!(
        fake.calls,
        [Call::Seal(true), Call::Start(Job::Discard), Call::Exit]
    );
    assert_eq!(
        fake.take_queries(),
        [
            Query::Standing(Asked::Pressed, fake.at(0)),
            Query::Finished,
            Query::Finished
        ]
    );
    assert!(fake.take_queries().is_empty());
    assert_eq!(fake.at(1500) - fake.at(500), Duration::from_secs(1));
}

// ---- the machine ----

/// The launch wait every test builds the machine with.
const LAUNCH_WAIT: Duration = Duration::from_secs(3);

/// The published bound and the two slacks, in milliseconds.
const WAIT_MS: u64 = 10_000;
const GIVE_UP_MS: u64 = 12_000;

/// A pass at `ms` with no input.
fn pass(fake: &Fake, ms: u64) -> Inputs {
    Inputs {
        now: fake.at(ms),
        woke: false,
        demand: false,
        quit: false,
    }
}

/// The three inputs that end an install before the swap, each alone at
/// `ms`, with the reason each gives.
fn interruptions(fake: &Fake, ms: u64) -> [(Inputs, Why); 3] {
    [
        (
            Inputs {
                quit: true,
                ..pass(fake, ms)
            },
            Why::Quit,
        ),
        (
            Inputs {
                demand: true,
                ..pass(fake, ms)
            },
            Why::Demand,
        ),
        (
            Inputs {
                woke: true,
                ..pass(fake, ms)
            },
            Why::Woke,
        ),
    ]
}

/// The version every test installs.
fn version() -> Version {
    zip().version
}

/// A machine sealed at `ms` (begun and its first pass made there) by an
/// unattended install; the queries so far are forgotten.
fn sealed_at(fake: &mut Fake, ms: u64) -> Install {
    let mut install = Install::new(LAUNCH_WAIT);
    let now = fake.at(ms);
    assert_eq!(install.begin(Asked::Unattended, zip(), now, fake), Ok(()));
    assert_eq!(install.step(&pass(fake, ms), fake), None);
    fake.take_queries();
    install
}

/// A machine sealed at 0.
fn sealed(fake: &mut Fake) -> Install {
    sealed_at(fake, 0)
}

/// The calls of a machine sealed and then `rest`.
fn after_seal(rest: &[Call]) -> Vec<Call> {
    let mut calls = vec![Call::Seal(true)];
    calls.extend_from_slice(rest);
    calls
}

/// `fake` copies a known zero stamped at `ms`.
fn zero_at(fake: &mut Fake, ms: u64) {
    fake.readers = (ReaderCount::Known(0), Some(fake.at(ms)));
}

#[test]
fn begin_outside_idle_is_refused() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    let now = fake.at(5);
    assert_eq!(
        install.begin(Asked::Pressed, zip(), now, &mut fake),
        Err(NotBegun::Busy)
    );
    assert_eq!(fake.calls, [Call::Seal(true)]);
    assert!(fake.take_queries().is_empty());
}

#[test]
fn nothing_begins_while_a_condition_fails_or_no_bound_is_published() {
    let mut fake = Fake::new();
    let mut install = Install::new(LAUNCH_WAIT);
    let now = fake.at(0);
    fake.standing = Err(Blocked::Setup);
    assert_eq!(
        install.begin(Asked::Pressed, zip(), now, &mut fake),
        Err(NotBegun::Blocked(Blocked::Setup))
    );
    fake.standing = Ok(());
    fake.stale_after = None;
    assert_eq!(
        install.begin(Asked::Pressed, zip(), now, &mut fake),
        Err(NotBegun::NoBound)
    );
    assert!(fake.calls.is_empty());
    assert_eq!(install.step(&pass(&fake, 1), &mut fake), None);
    assert!(fake.calls.is_empty());
    assert_eq!(install.next_deadline(), None);
}

/// The zip of `version`, otherwise as `zip()`.
fn zip_of(version: &str) -> Zip {
    Zip {
        version: Version::parse(version).unwrap(),
        ..zip()
    }
}

/// Runs an attempt on `zip` from `begin` at `ms` to its prepare job, which
/// answers `WrongFile`: the attempt fails without spending the run.
fn fail_by_wrong_file(install: &mut Install, fake: &mut Fake, zip: Zip, ms: u64) {
    let now = fake.at(ms);
    install.begin(Asked::Unattended, zip, now, fake).unwrap();
    install.step(&pass(fake, ms), fake);
    zero_at(fake, ms + WAIT_MS + 1);
    install.step(&pass(fake, ms + WAIT_MS + 1), fake);
    fake.answers
        .push_back(Outcome::Prepared(Prepared::WrongFile));
    let ended = install.step(&pass(fake, ms + WAIT_MS + 2), fake);
    assert_eq!(ended, Some(Ended::Failed(Failure::WrongFile)));
}

/// `tried` holds the highest version that failed. A lower version cannot
/// fail after a higher one: `begin` refuses every version at or below the
/// highest that failed, so the only way a lower one fails is BEFORE the
/// higher, and `tried` then moves up to the higher.
#[test]
fn a_version_at_or_below_a_tried_one_is_not_begun_again() {
    let mut fake = Fake::new();
    let mut install = Install::new(LAUNCH_WAIT);
    fail_by_wrong_file(&mut install, &mut fake, zip_of("0.2.0"), 0);
    assert_eq!(install.tried(), Some(&Version::parse("0.2.0").unwrap()));
    let begin = |install: &mut Install, fake: &mut Fake, version: &str| {
        let now = fake.at(30_000);
        install.begin(Asked::Unattended, zip_of(version), now, fake)
    };
    for lower in ["0.1.9", "0.2.0"] {
        assert_eq!(
            begin(&mut install, &mut fake, lower),
            Err(NotBegun::Tried),
            "{lower}"
        );
    }
    let calls = after_prepare(&[Call::Seal(false)]);
    assert_eq!(fake.calls, calls);
    assert_eq!(begin(&mut install, &mut fake, "0.3.0"), Ok(()));
    let quit = Inputs {
        quit: true,
        ..pass(&fake, 30_001)
    };
    install.step(&quit, &mut fake);
    fail_by_wrong_file(&mut install, &mut fake, zip_of("0.3.0"), 40_000);
    assert_eq!(install.tried(), Some(&Version::parse("0.3.0").unwrap()));
    assert_eq!(
        begin(&mut install, &mut fake, "0.2.5"),
        Err(NotBegun::Tried)
    );
    assert!(!install.spent());
}

#[test]
fn nothing_begins_in_a_spent_run() {
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    fake.answers
        .push_back(Outcome::Swapped(Swapped::PutBack(PutBackFor::SecondRename)));
    install.step(&pass(&fake, 20_000), &mut fake);
    assert!(install.spent());
    assert_eq!(install.tried(), None);
    let now = fake.at(20_001);
    for version in ["0.2.0", "0.3.0", "9.0.0"] {
        let refused = install.begin(Asked::Pressed, zip_of(version), now, &mut fake);
        assert_eq!(refused, Err(NotBegun::Spent), "{version}");
    }
    let rest = [Call::RemoveZip(zip().path), Call::Seal(false)];
    assert_eq!(fake.calls, after_swap(&rest));
}

/// `begin`'s refusals in their order: an attempt in hand before a spent
/// run, a spent run before a tried version, a tried version before a
/// failed condition, a failed condition before a missing bound.
#[test]
fn begins_refusals_come_in_their_order() {
    // Busy before Spent: a put-back with a quit spends the run and exits.
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    install.step(
        &Inputs {
            quit: true,
            ..pass(&fake, 19_999)
        },
        &mut fake,
    );
    fake.answers
        .push_back(Outcome::Swapped(Swapped::PutBack(PutBackFor::SecondRename)));
    install.step(&pass(&fake, 20_000), &mut fake);
    assert!(install.spent());
    let now = fake.at(20_001);
    let refused = install.begin(Asked::Pressed, zip_of("0.3.0"), now, &mut fake);
    assert_eq!(refused, Err(NotBegun::Busy));

    // Spent before Tried: nothing moved, then its discard failed.
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    fake.answers
        .push_back(Outcome::Swapped(Swapped::NothingMoved(Unmoved::NoRoom)));
    install.step(&pass(&fake, 20_000), &mut fake);
    fake.answers.push_back(Outcome::Discarded(false));
    install.step(&pass(&fake, 20_001), &mut fake);
    assert!(install.spent());
    assert_eq!(
        begin_again(&mut install, &mut fake, 20_002),
        Err(NotBegun::Spent)
    );

    // Tried before Blocked, Blocked before NoBound.
    let mut fake = Fake::new();
    let mut install = Install::new(LAUNCH_WAIT);
    fail_by_wrong_file(&mut install, &mut fake, zip(), 0);
    fake.standing = Err(Blocked::Setup);
    fake.stale_after = None;
    assert_eq!(
        begin_again(&mut install, &mut fake, 20_000),
        Err(NotBegun::Tried)
    );
    let now = fake.at(20_000);
    let refused = install.begin(Asked::Pressed, zip_of("0.3.0"), now, &mut fake);
    assert_eq!(refused, Err(NotBegun::Blocked(Blocked::Setup)));
    fake.standing = Ok(());
    let refused = install.begin(Asked::Pressed, zip_of("0.3.0"), now, &mut fake);
    assert_eq!(refused, Err(NotBegun::NoBound));
    assert_eq!(fake.calls, after_prepare(&[Call::Seal(false)]));
}

#[test]
fn begin_seals_before_anything_else() {
    let mut fake = Fake::new();
    let mut install = Install::new(LAUNCH_WAIT);
    let now = fake.at(0);
    assert_eq!(install.begin(Asked::Pressed, zip(), now, &mut fake), Ok(()));
    assert_eq!(fake.calls, [Call::Seal(true)]);
    assert_eq!(
        fake.take_queries(),
        [Query::Standing(Asked::Pressed, now), Query::StaleAfter]
    );
}

/// Each state that asks the conditions asks them for the pass's own
/// `now` and for who asked for the install (here a press).
#[test]
fn the_conditions_are_asked_at_each_passs_now_for_who_asked() {
    use Query::{Finished, Readers, Standing};
    let pressed = |fake: &Fake, ms| Standing(Asked::Pressed, fake.at(ms));
    let mut fake = Fake::new();
    let mut install = Install::new(LAUNCH_WAIT);
    let now = fake.at(5);
    install
        .begin(Asked::Pressed, zip(), now, &mut fake)
        .unwrap();
    fake.take_queries();
    install.step(&pass(&fake, 7), &mut fake);
    assert_eq!(fake.take_queries(), [pressed(&fake, 7), Readers], "sealed");
    zero_at(&mut fake, 7 + WAIT_MS + 1);
    install.step(&pass(&fake, 7 + WAIT_MS + 1), &mut fake);
    fake.take_queries();
    install.step(&pass(&fake, 7 + WAIT_MS + 2), &mut fake);
    let preparing = [pressed(&fake, 7 + WAIT_MS + 2), Finished];
    assert_eq!(fake.take_queries(), preparing, "preparing");
    fake.answers.push_back(Outcome::Prepared(Prepared::Ready));
    install.step(&pass(&fake, 7 + WAIT_MS + 3), &mut fake);
    fake.take_queries();
    install.step(&pass(&fake, 7 + WAIT_MS + 4), &mut fake);
    let last_look = [pressed(&fake, 7 + WAIT_MS + 4), Finished, Readers];
    assert_eq!(fake.take_queries(), last_look, "last look");
    assert_eq!(fake.calls, after_prepare(&[]));
}

#[test]
fn the_next_deadline_after_begin_is_due_at_once() {
    let mut fake = Fake::new();
    let mut install = Install::new(LAUNCH_WAIT);
    let now = fake.at(5);
    install
        .begin(Asked::Unattended, zip(), now, &mut fake)
        .unwrap();
    assert_eq!(install.next_deadline(), Some(fake.at(5)));
}

#[test]
fn the_seals_time_is_the_first_pass_after_begin() {
    let mut fake = Fake::new();
    let mut install = Install::new(LAUNCH_WAIT);
    let now = fake.at(0);
    install
        .begin(Asked::Unattended, zip(), now, &mut fake)
        .unwrap();
    assert_eq!(install.step(&pass(&fake, 3_000), &mut fake), None);
    assert_eq!(install.next_deadline(), Some(fake.at(3_000 + GIVE_UP_MS)));
    zero_at(&mut fake, WAIT_MS + 1);
    assert_eq!(install.step(&pass(&fake, WAIT_MS + 1), &mut fake), None);
    assert_eq!(fake.calls, [Call::Seal(true)]);
    zero_at(&mut fake, 3_000 + WAIT_MS + 1);
    assert_eq!(
        install.step(&pass(&fake, 3_000 + WAIT_MS + 1), &mut fake),
        None
    );
    assert_eq!(fake.calls, after_seal(&[Call::Start(Job::Prepare(zip()))]));
}

#[test]
fn a_second_attempt_waits_its_own_bound() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    let demand = Inputs {
        demand: true,
        ..pass(&fake, 1)
    };
    assert_eq!(
        install.step(&demand, &mut fake),
        Some(Ended::Postponed(Why::Demand))
    );
    let now = fake.at(30_000);
    install
        .begin(Asked::Unattended, zip(), now, &mut fake)
        .unwrap();
    assert_eq!(install.step(&pass(&fake, 30_000), &mut fake), None);
    zero_at(&mut fake, 15_000);
    assert_eq!(install.step(&pass(&fake, 31_000), &mut fake), None);
    let before = vec![Call::Seal(true), Call::Seal(false), Call::Seal(true)];
    assert_eq!(fake.calls, before);
    zero_at(&mut fake, 30_000 + WAIT_MS + 1);
    assert_eq!(
        install.step(&pass(&fake, 30_000 + WAIT_MS + 1), &mut fake),
        None
    );
    let after = [&before[..], &[Call::Start(Job::Prepare(zip()))]].concat();
    assert_eq!(fake.calls, after);
}

#[test]
fn nothing_is_unpacked_before_a_zero_stamped_after_the_seal_plus_the_bound() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    for ms in [1, 5_000, 9_999] {
        zero_at(&mut fake, ms);
        assert_eq!(install.step(&pass(&fake, ms), &mut fake), None);
    }
    assert_eq!(fake.calls, [Call::Seal(true)]);
    zero_at(&mut fake, WAIT_MS + 1);
    assert_eq!(install.step(&pass(&fake, WAIT_MS + 1), &mut fake), None);
    assert_eq!(fake.calls, after_seal(&[Call::Start(Job::Prepare(zip()))]));
}

#[test]
fn a_zero_stamped_exactly_at_the_bound_is_not_enough() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    zero_at(&mut fake, WAIT_MS);
    for ms in [WAIT_MS, WAIT_MS + 1, GIVE_UP_MS - 1] {
        assert_eq!(install.step(&pass(&fake, ms), &mut fake), None);
    }
    assert_eq!(fake.calls, [Call::Seal(true)]);
}

#[test]
fn a_known_zero_taken_before_the_seal_is_not_used() {
    let mut fake = Fake::new();
    let mut install = sealed_at(&mut fake, 2_000);
    zero_at(&mut fake, 1_000);
    for ms in [2_001, WAIT_MS + 1, 2_000 + GIVE_UP_MS - 1] {
        assert_eq!(install.step(&pass(&fake, ms), &mut fake), None);
    }
    assert_eq!(
        install.step(&pass(&fake, 2_000 + GIVE_UP_MS), &mut fake),
        Some(Ended::Postponed(Why::NoFreshCount))
    );
    assert_eq!(fake.calls, after_seal(&[Call::Seal(false)]));
}

#[test]
fn a_reader_seen_during_the_wait_postpones_and_unseals() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    fake.readers = (ReaderCount::Known(1), Some(fake.at(5_000)));
    assert_eq!(
        install.step(&pass(&fake, 5_000), &mut fake),
        Some(Ended::Postponed(Why::Readers))
    );
    assert_eq!(fake.calls, after_seal(&[Call::Seal(false)]));
    assert_eq!(install.next_deadline(), None);
}

#[test]
fn an_unknown_count_after_the_bound_postpones() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    fake.readers = (ReaderCount::Unknown, Some(fake.at(WAIT_MS + 1)));
    assert_eq!(
        install.step(&pass(&fake, WAIT_MS + 1), &mut fake),
        Some(Ended::Postponed(Why::Readers))
    );
    assert_eq!(fake.calls, after_seal(&[Call::Seal(false)]));
}

#[test]
fn the_wait_is_given_up_at_its_slack() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    assert_eq!(install.step(&pass(&fake, GIVE_UP_MS - 1), &mut fake), None);
    assert_eq!(
        install.step(&pass(&fake, GIVE_UP_MS), &mut fake),
        Some(Ended::Postponed(Why::NoFreshCount))
    );
    assert_eq!(fake.calls, after_seal(&[Call::Seal(false)]));
}

#[test]
fn a_demand_a_wake_a_quit_or_a_failed_condition_while_sealed_postpones() {
    let probe = Fake::new();
    let mut cases: Vec<(Inputs, Option<Blocked>, Why)> = interruptions(&probe, 5)
        .into_iter()
        .map(|(inputs, why)| (inputs, None, why))
        .collect();
    cases.push((
        pass(&probe, 5),
        Some(Blocked::Loop),
        Why::Blocked(Blocked::Loop),
    ));
    for (inputs, blocked, why) in cases {
        let mut fake = Fake::new();
        fake.t0 = probe.t0;
        let mut install = sealed(&mut fake);
        if let Some(blocked) = blocked {
            fake.standing = Err(blocked);
        }
        let expected = Some(Ended::Postponed(why.clone()));
        assert_eq!(install.step(&inputs, &mut fake), expected, "{why:?}");
        assert_eq!(fake.calls, after_seal(&[Call::Seal(false)]), "{why:?}");
    }
}

#[test]
fn a_wake_and_a_fresh_zero_in_one_pass_postpone() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    zero_at(&mut fake, WAIT_MS + 1);
    let woke = Inputs {
        woke: true,
        ..pass(&fake, WAIT_MS + 1)
    };
    assert_eq!(
        install.step(&woke, &mut fake),
        Some(Ended::Postponed(Why::Woke))
    );
    assert_eq!(fake.calls, after_seal(&[Call::Seal(false)]));
}

#[test]
fn a_failed_condition_and_a_fresh_zero_while_sealed_postpone() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    zero_at(&mut fake, WAIT_MS + 1);
    fake.standing = Err(Blocked::Readers);
    assert_eq!(
        install.step(&pass(&fake, WAIT_MS + 1), &mut fake),
        Some(Ended::Postponed(Why::Blocked(Blocked::Readers)))
    );
    assert_eq!(fake.calls, after_seal(&[Call::Seal(false)]));
}

#[test]
fn a_fresh_zero_and_the_slacks_deadline_in_one_pass_go_on() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    zero_at(&mut fake, WAIT_MS + 1);
    assert_eq!(install.step(&pass(&fake, GIVE_UP_MS), &mut fake), None);
    assert_eq!(fake.calls, after_seal(&[Call::Start(Job::Prepare(zip()))]));
}

#[test]
fn a_bound_read_at_begin_is_the_one_used() {
    for later in [Some(Duration::from_secs(20)), None] {
        let mut fake = Fake::new();
        let mut install = sealed(&mut fake);
        fake.stale_after = later;
        zero_at(&mut fake, WAIT_MS + 1);
        assert_eq!(install.step(&pass(&fake, WAIT_MS + 1), &mut fake), None);
        assert_eq!(fake.calls, after_seal(&[Call::Start(Job::Prepare(zip()))]));
    }
}

#[test]
fn a_reader_counted_before_the_seal_still_postpones() {
    let mut fake = Fake::new();
    let mut install = sealed_at(&mut fake, 2_000);
    fake.readers = (ReaderCount::Known(2), Some(fake.at(1_000)));
    assert_eq!(
        install.step(&pass(&fake, 2_001), &mut fake),
        Some(Ended::Postponed(Why::Readers))
    );
    assert_eq!(fake.calls, after_seal(&[Call::Seal(false)]));
}

#[test]
fn an_unknown_count_from_before_the_bound_waits() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    fake.readers = (ReaderCount::Unknown, Some(fake.at(5_000)));
    assert_eq!(install.step(&pass(&fake, 5_000), &mut fake), None);
    assert_eq!(install.step(&pass(&fake, GIVE_UP_MS - 1), &mut fake), None);
    assert_eq!(fake.calls, [Call::Seal(true)]);
}

#[test]
fn no_copy_of_the_count_waits_and_gives_up_at_the_slack() {
    for count in [
        ReaderCount::Known(3),
        ReaderCount::Known(0),
        ReaderCount::Unknown,
    ] {
        let mut fake = Fake::new();
        let mut install = sealed(&mut fake);
        fake.readers = (count, None);
        assert_eq!(install.step(&pass(&fake, WAIT_MS + 1), &mut fake), None);
        assert_eq!(
            install.step(&pass(&fake, GIVE_UP_MS), &mut fake),
            Some(Ended::Postponed(Why::NoFreshCount)),
            "{count:?}"
        );
        assert_eq!(fake.calls, after_seal(&[Call::Seal(false)]), "{count:?}");
    }
}

// ---- the unpack, the drain, the last look ----

/// A machine sealed at 0 whose prepare job was handed over at 10.001 s.
fn preparing(fake: &mut Fake) -> Install {
    let mut install = sealed(fake);
    zero_at(fake, WAIT_MS + 1);
    assert_eq!(install.step(&pass(fake, WAIT_MS + 1), fake), None);
    fake.take_queries();
    install
}

/// The calls up to the prepare job, then `rest`.
fn after_prepare(rest: &[Call]) -> Vec<Call> {
    after_seal(&[&[Call::Start(Job::Prepare(zip()))], rest].concat())
}

/// The ms of the pass in which the prepare job answered `Ready`.
const SINCE_MS: u64 = WAIT_MS + 2;

/// A machine at its last look since `SINCE_MS`.
fn last_look(fake: &mut Fake) -> Install {
    let mut install = preparing(fake);
    fake.answers.push_back(Outcome::Prepared(Prepared::Ready));
    assert_eq!(install.step(&pass(fake, SINCE_MS), fake), None);
    fake.take_queries();
    install
}

/// A machine whose swap job was handed over at `SINCE_MS + 1`.
fn swapping(fake: &mut Fake) -> Install {
    let mut install = last_look(fake);
    zero_at(fake, SINCE_MS + 1);
    assert_eq!(install.step(&pass(fake, SINCE_MS + 1), fake), None);
    fake.take_queries();
    install
}

/// The calls up to the swap job, then `rest`.
fn after_swap(rest: &[Call]) -> Vec<Call> {
    let swap = [Call::HideWindow, Call::Start(Job::Swap(version()))];
    after_prepare(&[&swap[..], rest].concat())
}

/// A machine draining after a demand during the unpack.
fn draining(fake: &mut Fake) -> Install {
    let mut install = preparing(fake);
    let demand = Inputs {
        demand: true,
        ..pass(fake, WAIT_MS + 2)
    };
    assert_eq!(
        install.step(&demand, fake),
        Some(Ended::Postponed(Why::Demand))
    );
    fake.take_queries();
    install
}

/// The calls of a machine that drains after an abandoned unpack.
fn drained(rest: &[Call]) -> Vec<Call> {
    after_prepare(&[&[Call::Abandon, Call::Seal(false)], rest].concat())
}

/// `begin` again at `ms` with the same zip.
fn begin_again(install: &mut Install, fake: &mut Fake, ms: u64) -> Result<(), NotBegun> {
    let now = fake.at(ms);
    install.begin(Asked::Unattended, zip(), now, fake)
}

#[test]
fn a_demand_a_wake_a_quit_or_a_failed_condition_during_the_unpack_unseals_and_abandons() {
    let probe = Fake::new();
    let mut cases: Vec<(Inputs, Option<Blocked>, Why)> = interruptions(&probe, WAIT_MS + 5)
        .into_iter()
        .map(|(inputs, why)| (inputs, None, why))
        .collect();
    let plain = pass(&probe, WAIT_MS + 5);
    cases.push((plain, Some(Blocked::Setup), Why::Blocked(Blocked::Setup)));
    for (inputs, blocked, why) in cases {
        let mut fake = Fake::new();
        fake.t0 = probe.t0;
        let mut install = preparing(&mut fake);
        if let Some(blocked) = blocked {
            fake.standing = Err(blocked);
        }
        let expected = Some(Ended::Postponed(why.clone()));
        assert_eq!(install.step(&inputs, &mut fake), expected, "{why:?}");
        assert_eq!(install.step(&pass(&fake, WAIT_MS + 6), &mut fake), None);
        assert_eq!(fake.calls, drained(&[]), "{why:?}");
    }
}

#[test]
fn a_demand_and_ready_in_one_pass_postpone_and_the_answer_is_not_lost() {
    let mut fake = Fake::new();
    let mut install = preparing(&mut fake);
    fake.answers.push_back(Outcome::Prepared(Prepared::Ready));
    let demand = Inputs {
        demand: true,
        ..pass(&fake, WAIT_MS + 2)
    };
    assert_eq!(
        install.step(&demand, &mut fake),
        Some(Ended::Postponed(Why::Demand))
    );
    assert!(fake.take_queries().is_empty());
    assert_eq!(install.step(&pass(&fake, WAIT_MS + 3), &mut fake), None);
    assert_eq!(fake.take_queries(), [Query::Finished]);
    assert_eq!(fake.calls, drained(&[Call::Start(Job::Discard)]));
}

#[test]
fn a_ready_answer_after_a_demand_is_discarded_before_anything_begins() {
    let mut fake = Fake::new();
    let mut install = draining(&mut fake);
    assert_eq!(
        begin_again(&mut install, &mut fake, WAIT_MS + 3),
        Err(NotBegun::Busy)
    );
    fake.answers.push_back(Outcome::Prepared(Prepared::Ready));
    assert_eq!(install.step(&pass(&fake, WAIT_MS + 4), &mut fake), None);
    assert_eq!(
        begin_again(&mut install, &mut fake, WAIT_MS + 5),
        Err(NotBegun::Busy)
    );
    fake.answers.push_back(Outcome::Discarded(true));
    assert_eq!(install.step(&pass(&fake, WAIT_MS + 6), &mut fake), None);
    assert_eq!(fake.calls, drained(&[Call::Start(Job::Discard)]));
    assert_eq!(begin_again(&mut install, &mut fake, WAIT_MS + 7), Ok(()));
}

#[test]
fn nothing_begins_again_until_the_worker_has_answered() {
    let mut fake = Fake::new();
    let mut install = draining(&mut fake);
    for ms in [WAIT_MS + 3, 30_000, 90_000] {
        assert_eq!(install.step(&pass(&fake, ms), &mut fake), None);
        assert_eq!(
            begin_again(&mut install, &mut fake, ms),
            Err(NotBegun::Busy)
        );
    }
    fake.answers
        .push_back(Outcome::Prepared(Prepared::Abandoned { discarded: true }));
    assert_eq!(install.step(&pass(&fake, 90_001), &mut fake), None);
    assert_eq!(begin_again(&mut install, &mut fake, 90_002), Ok(()));
    assert_eq!(fake.calls, drained(&[Call::Seal(true)]));
}

#[test]
fn an_abandoned_job_that_fails_by_itself_is_reported_once_more_and_not_tried_again() {
    let cases = [
        (Prepared::WrongFile, Ended::Failed(Failure::WrongFile)),
        (Prepared::Unreadable, Ended::Failed(Failure::Unreadable)),
        (
            Prepared::Unpack(UnpackError::Tool),
            Ended::Failed(Failure::Unpack(UnpackError::Tool)),
        ),
        (
            Prepared::Refused(BundleRefusal::Team, true),
            Ended::Refused(BundleRefusal::Team),
        ),
    ];
    for (answer, expected) in cases {
        let mut fake = Fake::new();
        let mut install = draining(&mut fake);
        fake.answers.push_back(Outcome::Prepared(answer));
        let ended = install.step(&pass(&fake, WAIT_MS + 3), &mut fake);
        assert_eq!(ended, Some(expected.clone()));
        assert_eq!(install.step(&pass(&fake, WAIT_MS + 4), &mut fake), None);
        assert_eq!(fake.calls, drained(&[]), "{expected:?}");
        assert_eq!(install.tried(), Some(&version()));
        assert!(!install.spent(), "{expected:?}");
        let refused = begin_again(&mut install, &mut fake, WAIT_MS + 5);
        assert_eq!(refused, Err(NotBegun::Tried));
    }
}

#[test]
fn a_discard_that_fails_cannot_start_or_panics_ends_the_drain_once_and_keeps_the_version_tried() {
    let answers = [
        Outcome::Discarded(false),
        Outcome::Prepared(Prepared::Abandoned { discarded: false }),
        Outcome::NotStarted,
        Outcome::Panicked,
    ];
    for answer in answers {
        let mut fake = Fake::new();
        let mut install = draining(&mut fake);
        fake.answers.push_back(answer.clone());
        let ended = install.step(&pass(&fake, WAIT_MS + 3), &mut fake);
        assert_eq!(ended, Some(Ended::Failed(Failure::Discard)), "{answer:?}");
        assert_eq!(install.step(&pass(&fake, WAIT_MS + 4), &mut fake), None);
        assert_eq!(fake.calls, drained(&[]), "{answer:?}");
        assert_eq!(install.tried(), Some(&version()));
        assert!(install.spent(), "{answer:?}");
    }
}

#[test]
fn a_wrong_file_an_unreadable_one_an_unpack_error_and_a_refusal_each_end_it_and_are_not_tried_again()
 {
    let cases = [
        (Prepared::WrongFile, Ended::Failed(Failure::WrongFile)),
        (Prepared::Unreadable, Ended::Failed(Failure::Unreadable)),
        (
            Prepared::Unpack(UnpackError::Entries),
            Ended::Failed(Failure::Unpack(UnpackError::Entries)),
        ),
        (
            Prepared::Refused(BundleRefusal::Signature, true),
            Ended::Refused(BundleRefusal::Signature),
        ),
    ];
    for (answer, expected) in cases {
        let mut fake = Fake::new();
        let mut install = preparing(&mut fake);
        fake.answers.push_back(Outcome::Prepared(answer));
        let ended = install.step(&pass(&fake, WAIT_MS + 2), &mut fake);
        assert_eq!(ended, Some(expected.clone()));
        assert_eq!(
            fake.calls,
            after_prepare(&[Call::Seal(false)]),
            "{expected:?}"
        );
        assert_eq!(install.tried(), Some(&version()));
        assert!(!install.spent(), "{expected:?}");
        let refused = begin_again(&mut install, &mut fake, WAIT_MS + 3);
        assert_eq!(refused, Err(NotBegun::Tried));
    }
}

#[test]
fn a_prepare_that_panics_or_cannot_start_ends_the_install() {
    for answer in [Outcome::NotStarted, Outcome::Panicked] {
        let mut fake = Fake::new();
        let mut install = preparing(&mut fake);
        fake.answers.push_back(answer.clone());
        let ended = install.step(&pass(&fake, WAIT_MS + 2), &mut fake);
        assert_eq!(ended, Some(Ended::Failed(Failure::Worker)), "{answer:?}");
        assert_eq!(
            fake.calls,
            after_prepare(&[Call::Seal(false)]),
            "{answer:?}"
        );
        assert_eq!(install.next_deadline(), None);
    }
}

/// A prepare that could not start leaves nothing behind, so only this
/// version is held back; one that panicked may have left a tree, which
/// spends the run, and `begin` answers that first.
#[test]
fn a_job_that_could_not_be_started_or_panicked_is_not_tried_again() {
    let mut fake = Fake::new();
    let mut install = preparing(&mut fake);
    fake.answers.push_back(Outcome::NotStarted);
    install.step(&pass(&fake, WAIT_MS + 2), &mut fake);
    assert_eq!(install.tried(), Some(&version()));
    let refused = begin_again(&mut install, &mut fake, WAIT_MS + 3);
    assert_eq!(refused, Err(NotBegun::Tried));
    assert_eq!(fake.calls, after_prepare(&[Call::Seal(false)]));

    let mut fake = Fake::new();
    let mut install = preparing(&mut fake);
    fake.answers.push_back(Outcome::Panicked);
    install.step(&pass(&fake, WAIT_MS + 2), &mut fake);
    assert_eq!(install.tried(), Some(&version()));
    let refused = begin_again(&mut install, &mut fake, WAIT_MS + 3);
    assert_eq!(refused, Err(NotBegun::Spent));
    assert_eq!(fake.calls, after_prepare(&[Call::Seal(false)]));

    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    fake.answers.push_back(Outcome::NotStarted);
    install.step(&pass(&fake, 20_000), &mut fake);
    assert_eq!(install.tried(), Some(&version()));
    fake.answers.push_back(Outcome::Discarded(true));
    install.step(&pass(&fake, 20_001), &mut fake);
    let refused = begin_again(&mut install, &mut fake, 20_002);
    assert_eq!(refused, Err(NotBegun::Tried));
    let rest = [Call::Start(Job::Discard), Call::Seal(false)];
    assert_eq!(fake.calls, after_swap(&rest));
}

#[test]
fn a_tree_left_by_an_abandoned_or_refused_prepare_spends_the_run() {
    let in_preparing = [
        Outcome::Prepared(Prepared::Refused(BundleRefusal::Team, false)),
        Outcome::Prepared(Prepared::Unpack(UnpackError::Place)),
        Outcome::Panicked,
        Outcome::Discarded(true),
    ];
    for answer in in_preparing {
        let mut fake = Fake::new();
        let mut install = preparing(&mut fake);
        fake.answers.push_back(answer.clone());
        assert!(install.step(&pass(&fake, WAIT_MS + 2), &mut fake).is_some());
        assert!(install.spent(), "{answer:?}");
        let refused = begin_again(&mut install, &mut fake, WAIT_MS + 3);
        assert_eq!(refused, Err(NotBegun::Spent), "{answer:?}");
        let calls = after_prepare(&[Call::Seal(false)]);
        assert_eq!(fake.calls, calls, "{answer:?}");
    }
    let in_draining = [
        Outcome::Prepared(Prepared::Abandoned { discarded: false }),
        Outcome::Prepared(Prepared::Refused(BundleRefusal::Team, false)),
        Outcome::Prepared(Prepared::Unpack(UnpackError::Place)),
    ];
    for answer in in_draining {
        let mut fake = Fake::new();
        let mut install = draining(&mut fake);
        fake.answers.push_back(answer.clone());
        assert!(install.step(&pass(&fake, WAIT_MS + 3), &mut fake).is_some());
        assert!(install.spent(), "{answer:?}");
        assert_eq!(fake.calls, drained(&[]), "{answer:?}");
    }
}

#[test]
fn an_answer_of_the_wrong_kind_is_a_failure() {
    let strays = [
        Outcome::Prepared(Prepared::Abandoned { discarded: true }),
        Outcome::Swapped(Swapped::Done { touched: true }),
        Outcome::Discarded(true),
    ];
    for stray in &strays {
        let mut fake = Fake::new();
        let mut install = preparing(&mut fake);
        fake.answers.push_back(stray.clone());
        let ended = install.step(&pass(&fake, WAIT_MS + 2), &mut fake);
        assert_eq!(ended, Some(Ended::Failed(Failure::Unexpected)), "{stray:?}");
        assert_eq!(fake.calls, after_prepare(&[Call::Seal(false)]));
        assert_eq!(install.tried(), Some(&version()));
    }
    for stray in &strays {
        let mut fake = Fake::new();
        let mut install = last_look(&mut fake);
        fake.answers.push_back(stray.clone());
        let ended = install.step(&pass(&fake, SINCE_MS + 1), &mut fake);
        assert_eq!(ended, Some(Ended::Failed(Failure::Unexpected)), "{stray:?}");
        let rest = [Call::Start(Job::Discard), Call::Seal(false)];
        assert_eq!(fake.calls, after_prepare(&rest));
        assert_eq!(install.tried(), Some(&version()));
    }
    let mut fake = Fake::new();
    let mut install = draining(&mut fake);
    fake.answers
        .push_back(Outcome::Swapped(Swapped::Done { touched: false }));
    let ended = install.step(&pass(&fake, WAIT_MS + 3), &mut fake);
    assert_eq!(ended, Some(Ended::Failed(Failure::Discard)));
    assert_eq!(install.tried(), Some(&version()));
}

#[test]
fn a_failed_discard_spends_the_run() {
    let mut fake = Fake::new();
    let mut install = last_look(&mut fake);
    let demand = Inputs {
        demand: true,
        ..pass(&fake, SINCE_MS + 1)
    };
    install.step(&demand, &mut fake);
    fake.answers.push_back(Outcome::Discarded(false));
    let ended = install.step(&pass(&fake, SINCE_MS + 2), &mut fake);
    assert_eq!(ended, Some(Ended::Failed(Failure::Discard)));
    assert!(install.spent());
    let refused = begin_again(&mut install, &mut fake, SINCE_MS + 3);
    assert_eq!(refused, Err(NotBegun::Spent));
    let rest = [Call::Start(Job::Discard), Call::Seal(false)];
    assert_eq!(fake.calls, after_prepare(&rest));
}

#[test]
fn a_postponed_install_may_begin_again() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    let quit = Inputs {
        quit: true,
        ..pass(&fake, 1)
    };
    install.step(&quit, &mut fake);
    assert_eq!(begin_again(&mut install, &mut fake, 2), Ok(()));
    let calls = [Call::Seal(true), Call::Seal(false), Call::Seal(true)];
    assert_eq!(fake.calls, calls);

    let mut fake = Fake::new();
    let mut install = draining(&mut fake);
    fake.answers
        .push_back(Outcome::Prepared(Prepared::Abandoned { discarded: true }));
    assert_eq!(install.step(&pass(&fake, WAIT_MS + 3), &mut fake), None);
    assert_eq!(install.tried(), None);
    assert!(!install.spent());
    assert_eq!(begin_again(&mut install, &mut fake, WAIT_MS + 4), Ok(()));
    assert_eq!(fake.calls, drained(&[Call::Seal(true)]));
}

#[test]
fn the_attempt_in_hand_is_cleared_when_it_ends() {
    let other = Zip {
        path: PathBuf::from("/scratch/update/Garim-0.3.0-macos-arm64.zip"),
        version: Version::parse("0.3.0").unwrap(),
        sha256: "cd".repeat(32),
    };
    let mut fake = Fake::new();
    let mut install = draining(&mut fake);
    fake.answers.push_back(Outcome::Discarded(true));
    install.step(&pass(&fake, WAIT_MS + 3), &mut fake);
    let now = fake.at(20_000);
    install
        .begin(Asked::Unattended, other.clone(), now, &mut fake)
        .unwrap();
    install.step(&pass(&fake, 20_000), &mut fake);
    zero_at(&mut fake, 30_001);
    install.step(&pass(&fake, 30_001), &mut fake);
    let calls = drained(&[Call::Seal(true), Call::Start(Job::Prepare(other))]);
    assert_eq!(fake.calls, calls);
}

#[test]
fn a_missing_attempt_before_the_swap_unseals_spends_the_run_and_fails() {
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    install.forget_attempt();
    assert_eq!(
        install.step(&pass(&fake, 1), &mut fake),
        Some(Ended::Failed(Failure::Unexpected))
    );
    assert_eq!(fake.calls, after_seal(&[Call::Seal(false)]));
    assert!(install.spent());
}

/// After the hand-over, an outcome that needs the attempt and meets none
/// ends as the stray answer does: the last window with an unknown path,
/// sealed, nothing discarded and nothing launched.
#[test]
fn a_missing_attempt_after_the_hand_over_shows_the_last_window_and_stays_sealed() {
    let answers = [
        Outcome::Swapped(Swapped::NothingMoved(Unmoved::FirstRename)),
        Outcome::NotStarted,
        Outcome::Swapped(Swapped::PutBack(PutBackFor::SecondRename)),
        Outcome::Swapped(Swapped::Done { touched: true }),
    ];
    for answer in answers {
        let mut fake = Fake::new();
        let mut install = swapping(&mut fake);
        install.forget_attempt();
        fake.answers.push_back(answer.clone());
        assert_eq!(
            install.step(&pass(&fake, 20_000), &mut fake),
            Some(Ended::NoAppInPlace(AtPath::Unknown)),
            "{answer:?}"
        );
        let shown = [Call::ReleaseLock, Call::LastWindow(AtPath::Unknown)];
        assert_eq!(fake.calls, after_swap(&shown), "{answer:?}");
    }
}

#[test]
fn a_zero_copied_before_the_unpack_ended_does_not_let_the_swap_start() {
    let mut fake = Fake::new();
    let mut install = last_look(&mut fake);
    zero_at(&mut fake, SINCE_MS - 1);
    assert_eq!(install.step(&pass(&fake, SINCE_MS + 500), &mut fake), None);
    assert_eq!(fake.calls, after_prepare(&[]));
}

/// A late pass meets a stamp taken after the unpack ended but more than
/// the slack before the pass: the row measures from the pass, so no swap.
#[test]
fn a_zero_seen_after_the_last_looks_slack_does_not_start_the_swap() {
    let mut fake = Fake::new();
    let mut install = last_look(&mut fake);
    zero_at(&mut fake, SINCE_MS + 500);
    assert_eq!(
        install.step(&pass(&fake, SINCE_MS + 3_000), &mut fake),
        Some(Ended::Postponed(Why::NoFreshCount))
    );
    let rest = [Call::Start(Job::Discard), Call::Seal(false)];
    assert_eq!(fake.calls, after_prepare(&rest));
}

#[test]
fn the_conditions_are_asked_again_before_the_swap() {
    let mut fake = Fake::new();
    let mut install = last_look(&mut fake);
    zero_at(&mut fake, SINCE_MS + 1);
    fake.standing = Err(Blocked::Setup);
    assert_eq!(
        install.step(&pass(&fake, SINCE_MS + 1), &mut fake),
        Some(Ended::Postponed(Why::Blocked(Blocked::Setup)))
    );
    assert_eq!(
        fake.take_queries(),
        [Query::Standing(Asked::Unattended, fake.at(SINCE_MS + 1))]
    );
    let rest = [Call::Start(Job::Discard), Call::Seal(false)];
    assert_eq!(fake.calls, after_prepare(&rest));
}

#[test]
fn a_reader_at_the_last_look_discards_and_postpones() {
    for count in [ReaderCount::Known(1), ReaderCount::Unknown] {
        let mut fake = Fake::new();
        let mut install = last_look(&mut fake);
        fake.readers = (count, Some(fake.at(SINCE_MS + 1)));
        assert_eq!(
            install.step(&pass(&fake, SINCE_MS + 1), &mut fake),
            Some(Ended::Postponed(Why::Readers)),
            "{count:?}"
        );
        let rest = [Call::Start(Job::Discard), Call::Seal(false)];
        assert_eq!(fake.calls, after_prepare(&rest), "{count:?}");
    }
}

#[test]
fn the_last_look_is_given_up_at_its_slack() {
    let mut fake = Fake::new();
    let mut install = last_look(&mut fake);
    fake.readers = (ReaderCount::Unknown, None);
    assert_eq!(install.step(&pass(&fake, SINCE_MS + 999), &mut fake), None);
    assert_eq!(
        install.step(&pass(&fake, SINCE_MS + 1_000), &mut fake),
        Some(Ended::Postponed(Why::NoFreshCount))
    );
    let rest = [Call::Start(Job::Discard), Call::Seal(false)];
    assert_eq!(fake.calls, after_prepare(&rest));
}

#[test]
fn a_demand_and_a_fresh_zero_at_the_last_look_postpone() {
    let probe = Fake::new();
    for (inputs, why) in interruptions(&probe, SINCE_MS + 1) {
        let mut fake = Fake::new();
        fake.t0 = probe.t0;
        let mut install = last_look(&mut fake);
        zero_at(&mut fake, SINCE_MS + 1);
        let ended = install.step(&inputs, &mut fake);
        assert_eq!(ended, Some(Ended::Postponed(why.clone())));
        let rest = [Call::Start(Job::Discard), Call::Seal(false)];
        assert_eq!(fake.calls, after_prepare(&rest), "{why:?}");
    }
}

#[test]
fn a_failed_condition_and_a_fresh_zero_at_the_last_look_postpone() {
    let mut fake = Fake::new();
    let mut install = last_look(&mut fake);
    zero_at(&mut fake, SINCE_MS + 1);
    fake.standing = Err(Blocked::Loop);
    assert_eq!(
        install.step(&pass(&fake, SINCE_MS + 1), &mut fake),
        Some(Ended::Postponed(Why::Blocked(Blocked::Loop)))
    );
    let rest = [Call::Start(Job::Discard), Call::Seal(false)];
    assert_eq!(fake.calls, after_prepare(&rest));
}

#[test]
fn the_window_is_hidden_before_the_swap_is_handed_over() {
    let mut fake = Fake::new();
    swapping(&mut fake);
    assert_eq!(fake.calls, after_swap(&[]));
}

#[test]
fn a_reader_counted_before_the_last_look_waits_to_its_slack() {
    let mut fake = Fake::new();
    let mut install = last_look(&mut fake);
    fake.readers = (ReaderCount::Known(2), Some(fake.at(SINCE_MS - 1)));
    assert_eq!(install.step(&pass(&fake, SINCE_MS + 1), &mut fake), None);
    assert_eq!(install.step(&pass(&fake, SINCE_MS + 999), &mut fake), None);
    assert_eq!(fake.calls, after_prepare(&[]));
    assert_eq!(
        install.step(&pass(&fake, SINCE_MS + 1_000), &mut fake),
        Some(Ended::Postponed(Why::NoFreshCount))
    );
    let rest = [Call::Start(Job::Discard), Call::Seal(false)];
    assert_eq!(fake.calls, after_prepare(&rest));
}

/// The last look's two edges, both inclusive: a zero stamped exactly at
/// the pass that got `Ready`, and a zero whose stamp plus the slack is
/// exactly the pass's `now`.
#[test]
fn a_zero_at_either_edge_of_the_last_look_starts_the_swap() {
    for (stamp, at) in [(SINCE_MS, SINCE_MS + 1), (SINCE_MS + 10, SINCE_MS + 1_010)] {
        let mut fake = Fake::new();
        let mut install = last_look(&mut fake);
        zero_at(&mut fake, stamp);
        assert_eq!(install.step(&pass(&fake, at), &mut fake), None);
        assert_eq!(fake.calls, after_swap(&[]), "stamp {stamp}, pass {at}");
    }
}

#[test]
fn the_pass_that_receives_ready_does_not_read_the_count() {
    let mut fake = Fake::new();
    let mut install = preparing(&mut fake);
    zero_at(&mut fake, SINCE_MS);
    fake.answers.push_back(Outcome::Prepared(Prepared::Ready));
    assert_eq!(install.step(&pass(&fake, SINCE_MS), &mut fake), None);
    assert_eq!(
        fake.take_queries(),
        [
            Query::Standing(Asked::Unattended, fake.at(SINCE_MS)),
            Query::Finished
        ]
    );
    assert_eq!(fake.calls, after_prepare(&[]));
}

// ---- the swap and after ----

/// The ms at which the swap's outcome arrives in these tests.
const OUTCOME_MS: u64 = 20_000;

/// A put-back, `nothing moved` and a swap not started: the three that
/// unseal without a quit, with what each reports.
fn undone() -> [(Outcome, Ended); 3] {
    [
        (
            Outcome::Swapped(Swapped::PutBack(PutBackFor::SecondRename)),
            Ended::PutBack(PutBackFor::SecondRename),
        ),
        (
            Outcome::Swapped(Swapped::NothingMoved(Unmoved::FirstRename)),
            Ended::Failed(Failure::NothingMoved(Unmoved::FirstRename)),
        ),
        (Outcome::NotStarted, Ended::Failed(Failure::Worker)),
    ]
}

#[test]
fn after_the_swap_began_a_demand_a_wake_and_a_failed_condition_change_nothing() {
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    fake.standing = Err(Blocked::Setup);
    fake.readers = (ReaderCount::Known(4), Some(fake.at(OUTCOME_MS)));
    for inputs in [
        Inputs {
            demand: true,
            ..pass(&fake, OUTCOME_MS)
        },
        Inputs {
            woke: true,
            ..pass(&fake, OUTCOME_MS + 1)
        },
        pass(&fake, 900_000),
    ] {
        assert_eq!(install.step(&inputs, &mut fake), None);
    }
    assert_eq!(fake.take_queries(), [Query::Finished; 3]);
    assert_eq!(fake.calls, after_swap(&[]));
    assert!(install.holds_exit());
}

#[test]
fn nothing_moved_discards_unseals_and_is_not_tried_again() {
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    let moved = Swapped::NothingMoved(Unmoved::NoRoom);
    fake.answers.push_back(Outcome::Swapped(moved));
    assert_eq!(
        install.step(&pass(&fake, OUTCOME_MS), &mut fake),
        Some(Ended::Failed(Failure::NothingMoved(Unmoved::NoRoom)))
    );
    let rest = [Call::Start(Job::Discard), Call::Seal(false)];
    assert_eq!(fake.calls, after_swap(&rest));
    assert_eq!(install.tried(), Some(&version()));
    fake.answers.push_back(Outcome::Discarded(true));
    assert_eq!(install.step(&pass(&fake, OUTCOME_MS + 1), &mut fake), None);
    let refused = begin_again(&mut install, &mut fake, OUTCOME_MS + 2);
    assert_eq!(refused, Err(NotBegun::Tried));
}

#[test]
fn a_swap_that_cannot_start_discards_and_unseals() {
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    fake.answers.push_back(Outcome::NotStarted);
    assert_eq!(
        install.step(&pass(&fake, OUTCOME_MS), &mut fake),
        Some(Ended::Failed(Failure::Worker))
    );
    let rest = [Call::Start(Job::Discard), Call::Seal(false)];
    assert_eq!(fake.calls, after_swap(&rest));
    assert!(!install.holds_exit());
}

#[test]
fn a_put_back_removes_the_zip_unseals_and_nothing_more_is_installed_in_this_run() {
    let reasons = [
        PutBackFor::SecondRename,
        PutBackFor::Check(InPlaceRefusal::Bundle(BundleRefusal::Team)),
        PutBackFor::Check(InPlaceRefusal::Links),
    ];
    for reason in reasons {
        let mut fake = Fake::new();
        let mut install = swapping(&mut fake);
        fake.answers
            .push_back(Outcome::Swapped(Swapped::PutBack(reason)));
        assert_eq!(
            install.step(&pass(&fake, OUTCOME_MS), &mut fake),
            Some(Ended::PutBack(reason))
        );
        let rest = [Call::RemoveZip(zip().path), Call::Seal(false)];
        assert_eq!(fake.calls, after_swap(&rest), "{reason:?}");
        assert!(install.spent());
        let refused = begin_again(&mut install, &mut fake, OUTCOME_MS + 1);
        assert_eq!(refused, Err(NotBegun::Spent));
    }
}

#[test]
fn no_app_in_place_releases_the_lock_shows_the_last_window_stays_sealed_and_exits_when_it_closes() {
    let at_paths = [
        AtPath::Nothing,
        AtPath::RefusedBundle(InPlaceRefusal::Panicked),
        AtPath::Unknown,
    ];
    for at_path in at_paths {
        let mut fake = Fake::new();
        let mut install = swapping(&mut fake);
        fake.answers
            .push_back(Outcome::Swapped(Swapped::NoAppInPlace { at_path }));
        assert_eq!(
            install.step(&pass(&fake, OUTCOME_MS), &mut fake),
            Some(Ended::NoAppInPlace(at_path))
        );
        let shown = [Call::ReleaseLock, Call::LastWindow(at_path)];
        assert_eq!(install.step(&pass(&fake, 900_000), &mut fake), None);
        assert_eq!(fake.calls, after_swap(&shown), "{at_path:?}");
        fake.closed = true;
        assert_eq!(install.step(&pass(&fake, 900_001), &mut fake), None);
        assert_eq!(install.step(&pass(&fake, 900_002), &mut fake), None);
        let exited = [&shown[..], &[Call::Exit]].concat();
        assert_eq!(fake.calls, after_swap(&exited), "{at_path:?}");
    }
}

#[test]
fn a_swap_that_panicked_ends_with_the_last_window_and_an_unknown_path() {
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    fake.answers.push_back(Outcome::Panicked);
    assert_eq!(
        install.step(&pass(&fake, OUTCOME_MS), &mut fake),
        Some(Ended::NoAppInPlace(AtPath::Unknown))
    );
    let shown = [Call::ReleaseLock, Call::LastWindow(AtPath::Unknown)];
    assert_eq!(fake.calls, after_swap(&shown));
}

#[test]
fn a_stray_answer_during_the_swap_ends_with_an_unknown_path() {
    let strays = [
        Outcome::Discarded(true),
        Outcome::Prepared(Prepared::Ready),
        Outcome::Prepared(Prepared::WrongFile),
    ];
    for stray in strays {
        let mut fake = Fake::new();
        let mut install = swapping(&mut fake);
        fake.answers.push_back(stray.clone());
        assert_eq!(
            install.step(&pass(&fake, OUTCOME_MS), &mut fake),
            Some(Ended::NoAppInPlace(AtPath::Unknown)),
            "{stray:?}"
        );
        let shown = [Call::ReleaseLock, Call::LastWindow(AtPath::Unknown)];
        assert_eq!(fake.calls, after_swap(&shown), "{stray:?}");
    }
}

/// A machine whose swap answered `Done` at `OUTCOME_MS`, now launching.
fn launching(fake: &mut Fake) -> Install {
    let mut install = swapping(fake);
    fake.answers
        .push_back(Outcome::Swapped(Swapped::Done { touched: true }));
    assert_eq!(install.step(&pass(fake, OUTCOME_MS), fake), None);
    fake.take_queries();
    install
}

/// The calls of a machine launching, then `rest`.
fn after_launch(rest: &[Call]) -> Vec<Call> {
    let launch = [
        Call::ReleaseLock,
        Call::Launch(UpdateStart::Unattended, false),
    ];
    after_swap(&[&launch[..], rest].concat())
}

#[test]
fn done_releases_the_lock_launches_once_and_exits_on_the_answer() {
    let mut fake = Fake::new();
    let mut install = launching(&mut fake);
    assert_eq!(fake.calls, after_launch(&[]));
    assert_eq!(
        install.step(&pass(&fake, OUTCOME_MS + 100), &mut fake),
        None
    );
    fake.launched = Some(Launch::Launched);
    assert_eq!(
        install.step(&pass(&fake, OUTCOME_MS + 200), &mut fake),
        Some(Ended::HandedOver(Some(Launch::Launched)))
    );
    assert_eq!(
        install.step(&pass(&fake, OUTCOME_MS + 300), &mut fake),
        None
    );
    assert_eq!(fake.calls, after_launch(&[Call::Exit]));
}

#[test]
fn done_exits_at_the_bound_with_no_answer() {
    let mut fake = Fake::new();
    let mut install = launching(&mut fake);
    assert_eq!(
        install.step(&pass(&fake, OUTCOME_MS + 2_999), &mut fake),
        None
    );
    assert_eq!(
        install.step(&pass(&fake, OUTCOME_MS + 3_000), &mut fake),
        Some(Ended::HandedOver(None))
    );
    assert_eq!(fake.calls, after_launch(&[Call::Exit]));
}

#[test]
fn a_refused_launch_exits_too() {
    let mut fake = Fake::new();
    let mut install = launching(&mut fake);
    fake.launched = Some(Launch::Refused);
    assert_eq!(
        install.step(&pass(&fake, OUTCOME_MS + 1), &mut fake),
        Some(Ended::HandedOver(Some(Launch::Refused)))
    );
    assert_eq!(fake.calls, after_launch(&[Call::Exit]));
}

#[test]
fn a_lock_that_cannot_be_released_launches_nothing_and_exits() {
    for quit in [false, true] {
        let mut fake = Fake::new();
        let mut install = swapping(&mut fake);
        fake.released = false;
        let quitting = Inputs {
            quit,
            ..pass(&fake, OUTCOME_MS - 1)
        };
        assert_eq!(install.step(&quitting, &mut fake), None);
        fake.answers
            .push_back(Outcome::Swapped(Swapped::Done { touched: false }));
        assert_eq!(
            install.step(&pass(&fake, OUTCOME_MS), &mut fake),
            Some(Ended::InstalledNotLaunched(NotLaunched::LockHeld)),
            "quit {quit}"
        );
        let rest = [Call::ReleaseLock, Call::Exit];
        assert_eq!(fake.calls, after_swap(&rest), "quit {quit}");
    }
}

#[test]
fn the_unattended_and_the_pressed_install_launch_with_their_own_start() {
    for (asked, start, front) in [
        (Asked::Unattended, UpdateStart::Unattended, false),
        (Asked::Pressed, UpdateStart::Pressed, true),
    ] {
        let mut fake = Fake::new();
        let mut install = Install::new(LAUNCH_WAIT);
        let now = fake.at(0);
        install.begin(asked, zip(), now, &mut fake).unwrap();
        install.step(&pass(&fake, 0), &mut fake);
        zero_at(&mut fake, WAIT_MS + 1);
        install.step(&pass(&fake, WAIT_MS + 1), &mut fake);
        fake.answers.push_back(Outcome::Prepared(Prepared::Ready));
        install.step(&pass(&fake, SINCE_MS), &mut fake);
        zero_at(&mut fake, SINCE_MS + 1);
        install.step(&pass(&fake, SINCE_MS + 1), &mut fake);
        fake.answers
            .push_back(Outcome::Swapped(Swapped::Done { touched: true }));
        assert_eq!(install.step(&pass(&fake, OUTCOME_MS), &mut fake), None);
        install.step(&pass(&fake, OUTCOME_MS + 1), &mut fake);
        let launched = [Call::ReleaseLock, Call::Launch(start, front)];
        assert_eq!(fake.calls, after_swap(&launched), "{asked:?}");
    }
}

#[test]
fn the_seal_is_never_lifted_after_done_or_no_app() {
    let outcomes = [
        (
            Outcome::Swapped(Swapped::Done { touched: true }),
            Call::Launch(UpdateStart::Unattended, false),
        ),
        (
            Outcome::Swapped(Swapped::NoAppInPlace {
                at_path: AtPath::Nothing,
            }),
            Call::LastWindow(AtPath::Nothing),
        ),
    ];
    for (outcome, then) in outcomes {
        let mut fake = Fake::new();
        let mut install = swapping(&mut fake);
        fake.answers.push_back(outcome.clone());
        install.step(&pass(&fake, OUTCOME_MS), &mut fake);
        for (ms, inputs) in [1, 2, 3].into_iter().zip(interruptions(&fake, OUTCOME_MS)) {
            install.step(
                &Inputs {
                    now: fake.at(OUTCOME_MS + ms),
                    ..inputs.0
                },
                &mut fake,
            );
        }
        fake.launched = Some(Launch::Launched);
        fake.closed = true;
        install.step(&pass(&fake, OUTCOME_MS + 10), &mut fake);
        let calls = after_swap(&[Call::ReleaseLock, then, Call::Exit]);
        assert_eq!(fake.calls, calls, "{outcome:?}");
    }
}

// ---- a quit after the hand-over ----

/// A quit at `ms` with nothing else.
fn quit_at(fake: &Fake, ms: u64) -> Inputs {
    Inputs {
        quit: true,
        ..pass(fake, ms)
    }
}

#[test]
fn a_quit_during_the_swap_waits_for_its_outcome() {
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    assert_eq!(
        install.step(&quit_at(&fake, OUTCOME_MS - 1), &mut fake),
        None
    );
    assert_eq!(fake.calls, after_swap(&[]));
    assert!(install.holds_exit());
    fake.answers
        .push_back(Outcome::Swapped(Swapped::Done { touched: true }));
    assert_eq!(
        install.step(&pass(&fake, OUTCOME_MS), &mut fake),
        Some(Ended::InstalledNotLaunched(NotLaunched::Quit))
    );
    assert_eq!(fake.calls, after_swap(&[Call::ReleaseLock, Call::Exit]));
    assert!(!install.holds_exit());
}

/// Each outcome, with what it reports and the calls after the swap job,
/// when a quit was asked before it.
fn outcomes_after_a_quit() -> Vec<(Outcome, Ended, Vec<Call>)> {
    let shown = |at_path| vec![Call::ReleaseLock, Call::LastWindow(at_path)];
    vec![
        (
            Outcome::Swapped(Swapped::NothingMoved(Unmoved::FirstRename)),
            Ended::Failed(Failure::NothingMoved(Unmoved::FirstRename)),
            vec![Call::Exit],
        ),
        (
            Outcome::NotStarted,
            Ended::Failed(Failure::Worker),
            vec![Call::Exit],
        ),
        (
            Outcome::Swapped(Swapped::PutBack(PutBackFor::SecondRename)),
            Ended::PutBack(PutBackFor::SecondRename),
            vec![Call::RemoveZip(zip().path), Call::Exit],
        ),
        (
            Outcome::Swapped(Swapped::NoAppInPlace {
                at_path: AtPath::Nothing,
            }),
            Ended::NoAppInPlace(AtPath::Nothing),
            shown(AtPath::Nothing),
        ),
        (
            Outcome::Panicked,
            Ended::NoAppInPlace(AtPath::Unknown),
            shown(AtPath::Unknown),
        ),
        (
            Outcome::Swapped(Swapped::Done { touched: true }),
            Ended::InstalledNotLaunched(NotLaunched::Quit),
            vec![Call::ReleaseLock, Call::Exit],
        ),
    ]
}

#[test]
fn a_quit_on_every_pass_during_the_swap_still_reaches_each_outcome() {
    for (outcome, ended, calls) in outcomes_after_a_quit() {
        let mut fake = Fake::new();
        let mut install = swapping(&mut fake);
        for ms in [1, 2, 3] {
            let quit = quit_at(&fake, OUTCOME_MS - 10 + ms);
            assert_eq!(install.step(&quit, &mut fake), None);
        }
        fake.answers.push_back(outcome);
        let quit = quit_at(&fake, OUTCOME_MS);
        assert_eq!(install.step(&quit, &mut fake), Some(ended.clone()));
        assert_eq!(fake.calls, after_swap(&calls), "{ended:?}");
    }
}

#[test]
fn a_quit_and_the_outcome_in_one_pass_are_both_acted_on() {
    for (outcome, ended, calls) in outcomes_after_a_quit() {
        let mut fake = Fake::new();
        let mut install = swapping(&mut fake);
        fake.answers.push_back(outcome);
        let quit = quit_at(&fake, OUTCOME_MS);
        assert_eq!(install.step(&quit, &mut fake), Some(ended.clone()));
        assert_eq!(fake.calls, after_swap(&calls), "{ended:?}");
    }
}

#[test]
fn a_put_back_nothing_moved_or_a_swap_not_started_with_a_quit_exits_without_unsealing() {
    for (outcome, ended) in undone() {
        let mut fake = Fake::new();
        let mut install = swapping(&mut fake);
        install.step(&quit_at(&fake, OUTCOME_MS - 1), &mut fake);
        fake.answers.push_back(outcome);
        assert_eq!(
            install.step(&pass(&fake, OUTCOME_MS), &mut fake),
            Some(ended.clone())
        );
        assert_eq!(install.step(&pass(&fake, OUTCOME_MS + 1), &mut fake), None);
        let exited = match ended {
            Ended::PutBack(_) => vec![Call::RemoveZip(zip().path), Call::Exit],
            _ => vec![Call::Exit],
        };
        assert_eq!(fake.calls, after_swap(&exited), "{ended:?}");
        assert!(!install.holds_exit());
    }
}

#[test]
fn a_quit_during_a_swap_that_installs_exits_without_launching() {
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    install.step(&quit_at(&fake, OUTCOME_MS - 1), &mut fake);
    fake.answers
        .push_back(Outcome::Swapped(Swapped::Done { touched: true }));
    install.step(&pass(&fake, OUTCOME_MS), &mut fake);
    install.step(&pass(&fake, OUTCOME_MS + 5_000), &mut fake);
    assert!(
        !fake
            .calls
            .iter()
            .any(|call| matches!(call, Call::Launch(..)))
    );
    assert_eq!(fake.calls, after_swap(&[Call::ReleaseLock, Call::Exit]));
}

#[test]
fn a_quit_during_a_swap_that_leaves_no_app_still_shows_the_last_window() {
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    install.step(&quit_at(&fake, OUTCOME_MS - 1), &mut fake);
    fake.answers
        .push_back(Outcome::Swapped(Swapped::NoAppInPlace {
            at_path: AtPath::Nothing,
        }));
    install.step(&quit_at(&fake, OUTCOME_MS), &mut fake);
    install.step(&quit_at(&fake, OUTCOME_MS + 1), &mut fake);
    let shown = [Call::ReleaseLock, Call::LastWindow(AtPath::Nothing)];
    assert_eq!(fake.calls, after_swap(&shown));
    fake.closed = true;
    install.step(&pass(&fake, OUTCOME_MS + 2), &mut fake);
    let exited = [&shown[..], &[Call::Exit]].concat();
    assert_eq!(fake.calls, after_swap(&exited));
}

#[test]
fn a_quit_while_launching_or_with_no_app_changes_nothing() {
    let mut fake = Fake::new();
    let mut install = launching(&mut fake);
    assert_eq!(
        install.step(&quit_at(&fake, OUTCOME_MS + 1), &mut fake),
        None
    );
    assert_eq!(fake.calls, after_launch(&[]));
    assert_eq!(
        install.step(&quit_at(&fake, OUTCOME_MS + 3_000), &mut fake),
        Some(Ended::HandedOver(None))
    );

    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    fake.answers
        .push_back(Outcome::Swapped(Swapped::NoAppInPlace {
            at_path: AtPath::Unknown,
        }));
    install.step(&pass(&fake, OUTCOME_MS), &mut fake);
    for ms in [1, 2, 3] {
        assert_eq!(
            install.step(&quit_at(&fake, OUTCOME_MS + ms), &mut fake),
            None
        );
    }
    let shown = [Call::ReleaseLock, Call::LastWindow(AtPath::Unknown)];
    assert_eq!(fake.calls, after_swap(&shown));
}

// ---- the whole ----

#[test]
fn holds_exit_is_true_while_swapping_and_false_otherwise() {
    let mut fake = Fake::new();
    assert!(!Install::new(LAUNCH_WAIT).holds_exit());
    assert!(!sealed(&mut fake).holds_exit());
    assert!(!preparing(&mut Fake::new()).holds_exit());
    assert!(!last_look(&mut Fake::new()).holds_exit());
    assert!(!draining(&mut Fake::new()).holds_exit());
    assert!(swapping(&mut Fake::new()).holds_exit());
    let mut fake = Fake::new();
    let mut install = launching(&mut fake);
    assert!(!install.holds_exit());
    fake.launched = Some(Launch::Launched);
    install.step(&pass(&fake, OUTCOME_MS + 1), &mut fake);
    assert!(!install.holds_exit());
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    fake.answers.push_back(Outcome::Panicked);
    install.step(&pass(&fake, OUTCOME_MS), &mut fake);
    assert!(!install.holds_exit());
}

#[test]
fn the_next_deadline_is_the_wait_the_last_look_or_the_launch() {
    let mut fake = Fake::new();
    assert_eq!(sealed(&mut fake).next_deadline(), Some(fake.at(GIVE_UP_MS)));
    assert_eq!(preparing(&mut Fake::new()).next_deadline(), None);
    let mut fake = Fake::new();
    let install = last_look(&mut fake);
    assert_eq!(install.next_deadline(), Some(fake.at(SINCE_MS + 1_000)));
    assert_eq!(draining(&mut Fake::new()).next_deadline(), None);
    assert_eq!(swapping(&mut Fake::new()).next_deadline(), None);
    let mut fake = Fake::new();
    let install = launching(&mut fake);
    assert_eq!(install.next_deadline(), Some(fake.at(OUTCOME_MS + 3_000)));
    assert_eq!(Install::new(LAUNCH_WAIT).next_deadline(), None);
    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    fake.answers.push_back(Outcome::Panicked);
    install.step(&pass(&fake, OUTCOME_MS), &mut fake);
    assert_eq!(install.next_deadline(), None);
}

#[test]
fn step_in_idle_and_exiting_calls_no_seam() {
    let mut fake = Fake::new();
    let mut install = Install::new(LAUNCH_WAIT);
    let busy = Inputs {
        now: fake.at(1),
        woke: true,
        demand: true,
        quit: true,
    };
    assert_eq!(install.step(&busy, &mut fake), None);
    assert!(fake.calls.is_empty());
    assert!(fake.take_queries().is_empty());

    let mut fake = Fake::new();
    let mut install = launching(&mut fake);
    fake.launched = Some(Launch::Launched);
    install.step(&pass(&fake, OUTCOME_MS + 1), &mut fake);
    fake.take_queries();
    let calls = fake.calls.clone();
    let busy = Inputs {
        now: fake.at(OUTCOME_MS + 2),
        woke: true,
        demand: true,
        quit: true,
    };
    assert_eq!(install.step(&busy, &mut fake), None);
    assert_eq!(fake.calls, calls);
    assert!(fake.take_queries().is_empty());
}

#[test]
fn a_state_calls_only_the_queries_its_rows_name() {
    use Query::*;
    let standing = |fake: &Fake, ms| Standing(Asked::Unattended, fake.at(ms));
    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    install.step(&pass(&fake, 1), &mut fake);
    assert_eq!(fake.take_queries(), [standing(&fake, 1), Readers], "sealed");
    fake.standing = Err(Blocked::Loop);
    install.step(&pass(&fake, 2), &mut fake);
    let failed = [standing(&fake, 2)];
    assert_eq!(fake.take_queries(), failed, "sealed, a condition fails");

    let mut fake = Fake::new();
    let mut install = preparing(&mut fake);
    install.step(&pass(&fake, WAIT_MS + 2), &mut fake);
    let asked = [standing(&fake, WAIT_MS + 2), Finished];
    assert_eq!(fake.take_queries(), asked, "preparing");

    let mut fake = Fake::new();
    let mut install = last_look(&mut fake);
    install.step(&pass(&fake, SINCE_MS + 1), &mut fake);
    let asked = [standing(&fake, SINCE_MS + 1), Finished, Readers];
    assert_eq!(fake.take_queries(), asked, "last look");

    let mut fake = Fake::new();
    let mut install = draining(&mut fake);
    install.step(&pass(&fake, WAIT_MS + 3), &mut fake);
    assert_eq!(fake.take_queries(), [Finished], "draining");

    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    install.step(&pass(&fake, OUTCOME_MS - 1), &mut fake);
    assert_eq!(fake.take_queries(), [Finished], "swapping");

    let mut fake = Fake::new();
    let mut install = launching(&mut fake);
    install.step(&pass(&fake, OUTCOME_MS + 1), &mut fake);
    assert_eq!(fake.take_queries(), [Launched], "launching");

    let mut fake = Fake::new();
    let mut install = swapping(&mut fake);
    fake.answers.push_back(Outcome::Panicked);
    install.step(&pass(&fake, OUTCOME_MS), &mut fake);
    fake.take_queries();
    install.step(&pass(&fake, OUTCOME_MS + 1), &mut fake);
    assert_eq!(fake.take_queries(), [LastWindowClosed], "no app");
}

/// Names every variant `Ended` can hold, down to its innermost kind, with
/// no wildcard: a variant added anywhere stops this from compiling until
/// it is matched here, beside `every_end`, which must list it too.
fn every_kind_is_named(ended: &Ended) {
    let refusal = |kind: &BundleRefusal| match kind {
        BundleRefusal::Place
        | BundleRefusal::Signature
        | BundleRefusal::Unreadable
        | BundleRefusal::Team
        | BundleRefusal::Version
        | BundleRefusal::MinimumSystem
        | BundleRefusal::Architecture => {}
    };
    let in_place = |kind: &InPlaceRefusal| match kind {
        InPlaceRefusal::Bundle(kind) => refusal(kind),
        InPlaceRefusal::Links | InPlaceRefusal::Panicked => {}
    };
    match ended {
        Ended::Postponed(
            Why::Quit | Why::Demand | Why::Woke | Why::Readers | Why::NoFreshCount,
        ) => {}
        Ended::Postponed(Why::Blocked(
            Blocked::NotOffered
            | Blocked::NotPassed
            | Blocked::NotInApplications
            | Blocked::OtherVolume
            | Blocked::NotWritable
            | Blocked::SettingOff
            | Blocked::NoExtension
            | Blocked::Setup
            | Blocked::Loop
            | Blocked::Readers
            | Blocked::WindowShown
            | Blocked::NoZip,
        )) => {}
        Ended::Failed(
            Failure::WrongFile
            | Failure::Unreadable
            | Failure::Worker
            | Failure::Unexpected
            | Failure::Discard,
        ) => {}
        Ended::Failed(Failure::Unpack(
            UnpackError::Place | UnpackError::Tool | UnpackError::Entries | UnpackError::Quarantine,
        )) => {}
        Ended::Failed(Failure::NothingMoved(
            Unmoved::Place
            | Unmoved::NotClear
            | Unmoved::NoNewBundle
            | Unmoved::NoInstalledBundle
            | Unmoved::NoRoom
            | Unmoved::FirstRename,
        )) => {}
        Ended::Refused(kind) => refusal(kind),
        Ended::PutBack(PutBackFor::SecondRename) => {}
        Ended::PutBack(PutBackFor::Check(kind)) => in_place(kind),
        Ended::NoAppInPlace(AtPath::Nothing | AtPath::Unknown) => {}
        Ended::NoAppInPlace(AtPath::RefusedBundle(kind)) => in_place(kind),
        Ended::HandedOver(None | Some(Launch::Launched | Launch::Refused)) => {}
        Ended::InstalledNotLaunched(NotLaunched::Quit | NotLaunched::LockHeld) => {}
    }
}

/// Every value `Ended` can hold, down to its innermost kind.
fn every_end() -> Vec<Ended> {
    let blocked = [
        Blocked::NotOffered,
        Blocked::NotPassed,
        Blocked::NotInApplications,
        Blocked::OtherVolume,
        Blocked::NotWritable,
        Blocked::SettingOff,
        Blocked::NoExtension,
        Blocked::Setup,
        Blocked::Loop,
        Blocked::Readers,
        Blocked::WindowShown,
        Blocked::NoZip,
    ];
    let refusals = [
        BundleRefusal::Place,
        BundleRefusal::Signature,
        BundleRefusal::Unreadable,
        BundleRefusal::Team,
        BundleRefusal::Version,
        BundleRefusal::MinimumSystem,
        BundleRefusal::Architecture,
    ];
    let unpack = [
        UnpackError::Place,
        UnpackError::Tool,
        UnpackError::Entries,
        UnpackError::Quarantine,
    ];
    let unmoved = [
        Unmoved::Place,
        Unmoved::NotClear,
        Unmoved::NoNewBundle,
        Unmoved::NoInstalledBundle,
        Unmoved::NoRoom,
        Unmoved::FirstRename,
    ];
    let in_place: Vec<InPlaceRefusal> = refusals
        .iter()
        .map(|r| InPlaceRefusal::Bundle(*r))
        .chain([InPlaceRefusal::Links, InPlaceRefusal::Panicked])
        .collect();
    let mut all: Vec<Ended> = [
        Why::Quit,
        Why::Demand,
        Why::Woke,
        Why::Readers,
        Why::NoFreshCount,
    ]
    .into_iter()
    .chain(blocked.map(Why::Blocked))
    .map(Ended::Postponed)
    .collect();
    let failures = [
        Failure::WrongFile,
        Failure::Unreadable,
        Failure::Worker,
        Failure::Unexpected,
        Failure::Discard,
    ];
    all.extend(failures.map(Ended::Failed));
    all.extend(unpack.map(|e| Ended::Failed(Failure::Unpack(e))));
    all.extend(unmoved.map(|u| Ended::Failed(Failure::NothingMoved(u))));
    all.extend(refusals.map(Ended::Refused));
    all.push(Ended::PutBack(PutBackFor::SecondRename));
    all.extend(
        in_place
            .iter()
            .map(|r| Ended::PutBack(PutBackFor::Check(*r))),
    );
    all.push(Ended::NoAppInPlace(AtPath::Nothing));
    all.push(Ended::NoAppInPlace(AtPath::Unknown));
    all.extend(
        in_place
            .iter()
            .map(|r| Ended::NoAppInPlace(AtPath::RefusedBundle(*r))),
    );
    all.extend([None, Some(Launch::Launched), Some(Launch::Refused)].map(Ended::HandedOver));
    all.extend([NotLaunched::Quit, NotLaunched::LockHeld].map(Ended::InstalledNotLaunched));
    all
}

/// The log lines a closure wrote on this thread.
fn logged(run: impl FnOnce()) -> Vec<String> {
    crate::test_log::captured(run)
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn every_report_is_logged_once_by_its_own_fixed_word() {
    let all = every_end();
    assert_eq!(all.len(), 65);
    all.iter().for_each(every_kind_is_named);
    let words: std::collections::HashSet<&str> =
        all.iter().map(crate::updater::install::end_word).collect();
    assert_eq!(words.len(), all.len(), "the words are distinct");
    for word in &words {
        let plain = word.chars().all(|c| c.is_ascii_lowercase() || c == '-');
        assert!(!word.is_empty() && plain, "{word}");
    }

    let mut fake = Fake::new();
    let mut install = sealed(&mut fake);
    let quiet = logged(|| {
        install.step(&pass(&fake, 1), &mut fake);
    });
    assert!(quiet.is_empty(), "{quiet:?}");
    let demand = Inputs {
        demand: true,
        ..pass(&fake, 2)
    };
    let lines = logged(|| {
        assert!(install.step(&demand, &mut fake).is_some());
    });
    assert_eq!(lines.len(), 1, "{lines:?}");
    let word = crate::updater::install::end_word(&Ended::Postponed(Why::Demand));
    assert!(lines[0].contains("update install ended"), "{lines:?}");
    assert!(lines[0].contains(&format!("end=\"{word}\"")), "{lines:?}");

    let mut fake = Fake::new();
    let mut install = launching(&mut fake);
    let lines = logged(|| {
        install.step(&pass(&fake, OUTCOME_MS + 3_000), &mut fake);
    });
    let word = crate::updater::install::end_word(&Ended::HandedOver(None));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(&format!("end=\"{word}\"")), "{lines:?}");
}

/// After the swap job is handed over, whatever comes in,
/// the machine reaches nothing but the swap's answer, the lock's release,
/// the launch, the last window, the exit, the zip's removal and a discard;
/// it unseals only after an undo it was not asked to quit through.
#[test]
fn no_input_reaches_the_drivers_request_after_rename_1() {
    for quit in [false, true] {
        for (outcome, ended, _) in outcomes_after_a_quit() {
            let mut fake = Fake::new();
            let mut install = swapping(&mut fake);
            let handed = fake.calls.len();
            fake.standing = Err(Blocked::Setup);
            for (inputs, _) in interruptions(&fake, OUTCOME_MS - 5) {
                install.step(
                    &Inputs {
                        quit: inputs.quit && quit,
                        ..inputs
                    },
                    &mut fake,
                );
            }
            fake.answers.push_back(outcome.clone());
            fake.answers.push_back(Outcome::Discarded(true));
            for ms in 0..5 {
                let busy = Inputs {
                    demand: true,
                    woke: true,
                    quit,
                    ..pass(&fake, OUTCOME_MS + ms * 1_000)
                };
                install.step(&busy, &mut fake);
            }
            fake.launched = Some(Launch::Launched);
            fake.closed = true;
            install.step(&pass(&fake, OUTCOME_MS + 10_000), &mut fake);
            let undone = !quit
                && matches!(
                    ended,
                    Ended::PutBack(_) | Ended::Failed(Failure::NothingMoved(_) | Failure::Worker)
                );
            for call in &fake.calls[handed..] {
                match call {
                    Call::Seal(false) => assert!(undone, "{ended:?} quit {quit}"),
                    Call::Start(Job::Discard)
                    | Call::RemoveZip(_)
                    | Call::ReleaseLock
                    | Call::Launch(..)
                    | Call::LastWindow(_)
                    | Call::Exit => {}
                    other => panic!("{other:?} after the swap ({ended:?}, quit {quit})"),
                }
            }
            for query in fake.take_queries() {
                let allowed = matches!(
                    query,
                    Query::Finished | Query::Launched | Query::LastWindowClosed
                );
                assert!(allowed, "{query:?} after the swap ({ended:?}, quit {quit})");
            }
        }
    }
}

/// The lock is never taken again: the seams have no way to, and the
/// module's code does not name the lock's retake.
#[test]
fn the_install_never_names_the_locks_retake() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/updater/install.rs");
    let text = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let needle = ["re", "take"].concat();
    let code: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .collect();
    assert!(code.len() > 100);
    assert!(!code.iter().any(|line| line.contains(&needle)));
}
