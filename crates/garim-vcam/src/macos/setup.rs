// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS driver of [`crate::DriverSetup`] (ADR-0012, amendment "when
//! the host asks for the camera extension"): it reads the camera
//! extension's state at launch, asks for its activation on the update path
//! or at the user's button, and folds the system's answers and the reader
//! watch's "camera listed" into one value.
//!
//! Three layers. Pure functions decide (`fold`, `launch_decision`,
//! `replacement_answer`, `failure_of`, the bundle check). A [`Machine`]
//! reads no clock: time reaches it as timer events, and it judges every
//! answer of the system by the id of the request it belongs to. A thin
//! shell ([`Driver`]) runs the machine on one private serial dispatch queue
//! and carries its effects out through the [`System`] seam, so no test
//! submits anything to the system.
//!
//! Invariants: nothing is submitted to the system unless the process runs
//! from an installed bundle in `/Applications` (not even the read); an
//! activation is submitted at launch only after the read, and only when a
//! switched-on copy exists; every read is bounded and every activation's
//! first answer is capped, so the launch step always ends (a request given
//! up at its cap keeps its delegate until its last answer), and the shell
//! counts it ended once the launch-step limit has passed even if its queue
//! is held up; the delegate and the observer never step the machine inline;
//! the wake is called once per change of the published snapshot, from the
//! queue, with no lock held; "may open" never goes back once true. No
//! device is touched here. Logs carry numbers and fixed text only: no
//! version string, path, device name or id.
//!
//! Stated limits of "listed stays": a read that lags and still shows the
//! old version when the new device is listed keeps it false until a later
//! read; what the system does to a request given up at its cap when the
//! button submits a new one is not measured (it is false while either is
//! outstanding); and a look that lists the old device while no read has
//! answered (the launch read pending or failed) is not recorded as one
//! that saw another version, since only an answered read says which copy
//! is on.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSString, NSURL};
use objc2_system_extensions::{
    OSSystemExtensionErrorCode, OSSystemExtensionErrorDomain, OSSystemExtensionInfo,
    OSSystemExtensionManager, OSSystemExtensionProperties, OSSystemExtensionReplacementAction,
    OSSystemExtensionRequest, OSSystemExtensionRequestDelegate, OSSystemExtensionRequestResult,
    OSSystemExtensionsWorkspace, OSSystemExtensionsWorkspaceObserver,
};

use super::Supervisor;
use crate::setup::{DriverSetup, LastRead, RefreshTicket, SetupFailure, SetupSnapshot, Wake};

#[cfg(test)]
pub(in crate::macos) mod tests;

pub(super) const EXTENSION_ID: &str = "me.netwalk.garim.camera-extension";
/// CMake's OUTPUT_NAME is the identifier (platform/macos/CMakeLists.txt).
const EXTENSION_IN_BUNDLE: &str =
    "Contents/Library/SystemExtensions/me.netwalk.garim.camera-extension.systemextension";
/// DFG's PROPERTIES_TIMEOUT (system_extension.rs:21 at 2a250dae); DDG uses 10 s.
pub(super) const READ_BOUND: Duration = Duration::from_secs(5);
/// Garim's own number: no precedent bounds the request itself. The answers
/// measured on macOS 26.6.2 came within 0.14 s (ADR-0012, amendment of
/// 2026-12-08); 5 s is about 35 times that. It bounds every activation's
/// FIRST answer, the button's too.
pub(super) const REQUEST_CAP: Duration = Duration::from_secs(5);
/// Garim's own number, from the reader watch's cadence: three periods of
/// the watch's 5 s backstop, so that with no listener event and a device
/// listed but not yet alive at +5 s, two more looks come before it fires.
/// Still above the 2 to 3 s the same amendment measured before a replaced
/// camera was listed. STL's 10 s (DEVICE_APPEARS_WITHIN, mod.rs:55) is the
/// nearest precedent.
pub(super) const SETTLE: Duration = Duration::from_secs(15);
/// The longest `wait_launch_step` waits: the read's bound plus the request's
/// cap plus 1 s for the queue's latency.
pub(crate) const LAUNCH_STEP_LIMIT: Duration =
    Duration::from_secs(READ_BOUND.as_secs() + REQUEST_CAP.as_secs() + 1);
/// The longest a refresh's ticket stays unserved while the queue runs: a
/// read in flight at the call may take its whole bound, and the read
/// submitted after it its own; 1 s for the timers' own delay, as
/// `LAUNCH_STEP_LIMIT` has.
pub(crate) const FRESH_READ_WITHIN: Duration = Duration::from_secs(2 * READ_BOUND.as_secs() + 1);

/// The longest the set-up takes, counted from the answer of the reader
/// watch's first look (the first `Listed(false)` the set-up is given; the
/// app owns the time up to it), to first say
/// [`DriverSetup::ApprovedNotVisible`], when all of these hold:
///
/// 1. The launch step ended in one of three ways: (a) this run's request
///    completed (with or without a replacement); (b) this run's replacement
///    was cancelled by Garim itself because the versions are equal
///    (developer mode on); (c) the request reached its cap.
/// 2. Reads: every read answers before its bound (strictly). For (a): a
///    read submitted at or after the completion, and no later than
///    [`SETTLE`] after it, shows the copy switched on, and no read submitted
///    after that one shows it off (the launch's own read, made before the
///    completion, does not count: it always shows the copy on). For (b) and
///    (c): every read submitted after the launch's own read shows the copy
///    switched on.
/// 3. Looks: every look says "not listed", and no stretch of
///    `SETTLE - READ_BOUND` passes without a look (the watch's backstop
///    period is shorter: the first `const` assertion below).
/// 4. The reader watch was made after the launch step ended by its own
///    flag, which the caller can see: `wait_launch_step()` returned `true`
///    (then the first look's answer reaches the set-up after the step that
///    ended the launch; a watch made after the wait's clock gave up can look
///    before the completion, by an amount nothing bounds).
/// 5. The value assumes the set-up's queue delivers its timers on time: any
///    lateness of that queue adds to it one for one (a caller's margin
///    covers that; nothing here can).
///
/// The worst case inside these is (a) with reads showing the copy off until
/// the confirming read (`Timer::Confirm`, completion + `SETTLE`): that read
/// answers "on" just before completion + `SETTLE` + [`READ_BOUND`], the
/// settle episode begins there, and the verdict is said `SETTLE` later.
/// Since under 4 the first look's answer is never before the step that
/// ended the launch, that is within the value counted from the first look's
/// answer too. A first look later than the completion only shortens what
/// remains. In (c) the last answer of the request given up at its cap asks
/// one read, which can put the settle episode's fresh read off by one look
/// and the verdict by less than [`READ_BOUND`], inside the value
/// (`a_late_answer_of_a_capped_request_delays_the_verdict_by_less_than_a_reads_bound`).
///
/// Not covered, each named:
///
/// - the time before the first look's answer (the launch step, bounded by
///   [`LAUNCH_STEP_LIMIT`] from the making of the driver object, and the
///   caller's own delay until the watch is made and looks);
/// - a launch step ended by "needs approval", "after restart" or a failure;
/// - a read that does not answer before its bound, or fails: a retry
///   follows and the verdict, if it comes, comes later than this value;
///   repeated failures end in `Failed(StateUnreadable)`;
/// - for (a), no read showing the copy on by completion + `SETTLE`: the
///   state becomes `AwaitingApproval` (an entry is known that is not being
///   removed) or `NotRequested` (none is) and the set-up asks no later
///   read of its own: no verdict; a read asked from outside (a refresh of
///   the window, a change the system reports) can bring one, later than
///   this value;
/// - a read asked from outside that is still in flight when the confirming
///   read is due: it can put the confirming read off and bring the verdict
///   later than this value;
/// - a read that shows the copy off after one showed it on, and a camera
///   listed and then lost: each starts the settle again; not bounded;
/// - a watch made before the launch step ended by its own flag (condition
///   4), and a late set-up queue (condition 5);
/// - no look ever made: the state stays `Unknown`;
/// - a second request by this run (the button).
///
/// Not enforced by any timer: it is what the machine's timers add up to,
/// held by tests (`the_not_listed_verdict_within_is_the_late_on_timeline`
/// and the `the_not_listed_verdict_comes_within_its_bound_*` tests).
pub(crate) const NOT_LISTED_VERDICT_WITHIN: Duration =
    Duration::from_secs(SETTLE.as_secs() + READ_BOUND.as_secs() + SETTLE.as_secs());

// The bound needs a look inside every stretch of `SETTLE - READ_BOUND`: the
// fresh read is asked by a look and must answer before the settle passes.
const _: () =
    assert!(super::device::BACKSTOP.as_nanos() + READ_BOUND.as_nanos() <= SETTLE.as_nanos());
// The burst's reads have ended when the confirming read is due: the last
// burst step plus two reads' bounds (a read in flight at `Timer::Confirm`
// would delay the confirming read).
const _: () = assert!(BURST[1].as_nanos() + 2 * READ_BOUND.as_nanos() <= SETTLE.as_nanos());

/// The gap between reads of a failing chain; after the third failure in a
/// row the camera system may start without knowing the extension's state.
/// The count is sing-box's (three tries, `SystemExtension.swift` lines
/// 102-119 at 09a1dae5, there 1 s apart); the spacing is the read's own
/// bound, so two reads of the chain never overlap. Others differ: Windscribe
/// retries once (`systemextensions_mac.mm` lines 329-335 at 8df28931);
/// DuckDuckGo, DefGuard, plank and isocast give up at once; IVPN and
/// LemurCam keep the last state. Giving up here is not a report but the
/// moment the camera system may start, so one failed read should not do it,
/// and reads that never answer must not hold the camera back for ever.
pub(super) const RETRY: Duration = READ_BOUND;
/// The re-reads after the system reports a change of the extension, and
/// after this run's request completed: the system's properties can lag its
/// notice (DuckDuckGo waits 300 ms before its re-read,
/// `DuckDuckGoVPNAppDelegate.swift` lines 545-549 at 8ec86549); Garim's own
/// two steps reach well past that.
pub(super) const BURST: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(2)];
/// How long after this run's replacing request ended (completed, or capped)
/// a lost listing still counts as the replaced device's. Garim's own number,
/// measured on an M1 Mac: the old device went 0.08 to 0.23 s before
/// "completed", and the new one was listed 1.0 to 1.5 s after it, 4 to 5 s
/// once when eighty processes
/// loaded the system's camera service; 5 s covers the slowest of those.
pub(super) const REPLACED_WINDOW: Duration = Duration::from_secs(5);

/// The bounds the machine and the shell use.
#[derive(Clone, Copy, Debug)]
pub(super) struct Bounds {
    pub read: Duration,
    pub cap: Duration,
    /// Also how long this run's completion is trusted over a read that shows
    /// the copy off.
    pub settle: Duration,
    pub wait: Duration,
    pub retry: Duration,
    pub burst: [Duration; 2],
    /// After this run's replacing request ended, how long a lost listing
    /// still counts as the replaced device's.
    pub replaced_window: Duration,
    /// One period of the reader watch's own looks: the wait of the check
    /// that says this process does not list Garim Camera, and how long a
    /// listing must stay before `replacing` turns false.
    pub look: Duration,
}

impl Bounds {
    pub(super) const PRODUCT: Bounds = Bounds {
        read: READ_BOUND,
        cap: REQUEST_CAP,
        settle: SETTLE,
        wait: LAUNCH_STEP_LIMIT,
        retry: RETRY,
        burst: BURST,
        replaced_window: REPLACED_WINDOW,
        look: super::device::BACKSTOP,
    };
}

// --- pure parts -----------------------------------------------------------

/// A copy's two version strings (CFBundleVersion,
/// CFBundleShortVersionString). `Cow` so that the tests' entries can stay
/// `const`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct VersionPair {
    pub bundle: Cow<'static, str>,
    pub short: Cow<'static, str>,
}

/// One copy of the extension the system knows, as a read reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub enabled: bool,
    pub awaiting: bool,
    pub uninstalling: bool,
    /// `None` when the system gave either string as nil: unknown, never
    /// equal to the bundled pair.
    pub versions: Option<VersionPair>,
}

/// Both strings, or `None`.
fn version_pair(bundle: Option<String>, short: Option<String>) -> Option<VersionPair> {
    Some(VersionPair {
        bundle: Cow::Owned(bundle?),
        short: Cow::Owned(short?),
    })
}

/// What the last read gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Read {
    Pending,
    Failed,
    Entries(Vec<Entry>),
}

impl Read {
    fn entries(&self) -> &[Entry] {
        match self {
            Read::Entries(entries) => entries,
            Read::Pending | Read::Failed => &[],
        }
    }

    /// A copy that is switched on and not being uninstalled is known.
    fn switched_on(&self) -> bool {
        self.entries().iter().any(|e| e.enabled && !e.uninstalling)
    }
}

/// One answer of this run's request, as the machine judged it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answer {
    SaysNothing,
    NeedsApproval,
    AfterRestart,
    Failed(SetupFailure),
}

pub(super) struct Inputs<'a> {
    pub launch_ended: bool,
    pub listed: Option<bool>,
    pub answer: Option<Answer>,
    pub read: &'a Read,
    pub installed: bool,
    pub settled: bool,
    /// The extension came into place after the launch step, before the
    /// watch looked, and is still in place.
    pub finding: bool,
    /// Three reads in a row failed and none has answered since.
    pub unreadable: bool,
    /// A switched-on copy is known: read, or this run's request completed.
    pub in_place: bool,
}

/// The value the guide draws; the first row that applies wins. "Listed"
/// counts only as `Some(true)`: before the watch's first look (it is made
/// only once the camera system may open) the rows below it decide.
pub(super) fn fold(i: &Inputs<'_>) -> DriverSetup {
    if !i.launch_ended {
        return DriverSetup::Unknown;
    }
    match i.answer {
        Some(Answer::NeedsApproval) => return DriverSetup::AwaitingApproval,
        Some(Answer::AfterRestart) => return DriverSetup::AfterRestart,
        Some(Answer::Failed(failure)) => return DriverSetup::Failed(failure),
        Some(Answer::SaysNothing) | None => {}
    }
    if i.listed == Some(true) {
        return DriverSetup::Approved;
    }
    if i.finding {
        return DriverSetup::Finding;
    }
    // Said even when older entries are still held: they are no longer news.
    if i.unreadable {
        return DriverSetup::Failed(SetupFailure::StateUnreadable);
    }
    // In place, not only read as on: a completion whose re-read still shows
    // the copy off is not "waiting for approval".
    if i.in_place {
        return if i.settled {
            DriverSetup::ApprovedNotVisible
        } else {
            DriverSetup::Unknown
        };
    }
    if *i.read == Read::Failed && i.installed {
        // The retries run (`Machine::count_failure`).
        return DriverSetup::Unknown;
    }
    if i.read.entries().iter().any(|e| !e.uninstalling) {
        return DriverSetup::AwaitingApproval;
    }
    if !i.installed {
        return DriverSetup::Failed(SetupFailure::NotInstalledBundle);
    }
    DriverSetup::NotRequested
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Launch {
    Submit,
    Skip(Skip),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Skip {
    ReadFailed,
    NoSwitchedOnCopy,
    /// A start without a window, for a camera reader (ADR-0012 items 2
    /// and 6): replacing the extension at that launch could cut off the
    /// very reader that caused it.
    ReadingOnly,
}

/// Whether the launch submits an activation. Reached only from an installed
/// bundle (a `Start` whose `Here` is not installed ends the step before any
/// read). `window_start` is false for a start without a window, which
/// never submits at launch.
pub(super) fn launch_decision(read: &Read, window_start: bool) -> Launch {
    match read {
        Read::Failed | Read::Pending => Launch::Skip(Skip::ReadFailed),
        Read::Entries(_) if !read.switched_on() => Launch::Skip(Skip::NoSwitchedOnCopy),
        Read::Entries(_) if !window_start => Launch::Skip(Skip::ReadingOnly),
        Read::Entries(_) => Launch::Submit,
    }
}

/// What to do with the start agent (ADR-0012 item 6) at one reading of its
/// `SMAppService` status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AgentStep {
    Register,
    Leave,
}

/// How one `ensure_agent` ended; the numbers are the system's status and
/// error code, logged as numbers only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AgentOutcome {
    /// The status said a registration is known (or is a value Garim does
    /// not know); nothing was registered.
    Left(isize),
    Registered {
        status_after: isize,
    },
    /// The registration answered an error.
    Answered {
        code: isize,
        status_after: isize,
    },
}

/// Registers only when the system knows no registration: `notFound` (3) and
/// `notRegistered` (0). `enabled` (1) is left, also after an update (the
/// bundle replaced at the same path was started by launchd with nothing
/// registered again, on macOS 26). `requiresApproval` (2) is the user's
/// switch turned off, and is left for ever: a registration would bring the
/// system's banner back; firezone and Karabiner-Elements leave it too.
/// Garim never unregisters, so 0 is not a user's "no". Any other value is
/// left.
pub(super) fn agent_step(status: isize) -> AgentStep {
    match status {
        0 | 3 => AgentStep::Register,
        _ => AgentStep::Leave,
    }
}

/// Reads the status once and registers at most once, with no retry: the
/// next run that asks is the retry. After a registration the status is read
/// again whatever it answered, since `register` can answer success when it
/// did not work, and an error with status 1 after it is the wanted state.
pub(super) fn ensure_agent(
    mut status: impl FnMut() -> isize,
    register: impl FnOnce() -> Result<(), isize>,
) -> AgentOutcome {
    let before = status();
    if agent_step(before) == AgentStep::Leave {
        return AgentOutcome::Left(before);
    }
    let answer = register();
    let status_after = status();
    match answer {
        Ok(()) => AgentOutcome::Registered { status_after },
        Err(code) => AgentOutcome::Answered { code, status_after },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Replacement {
    Replace,
    Cancel,
}

/// (bundleVersion, bundleShortVersion) of the installed and the new copy:
/// two copies with the same pair of version strings do not replace each
/// other (ADR-0012, amendment of 2026-12-08, "Replacing an installed copy").
pub(super) fn replacement_answer(existing: (&str, &str), new: (&str, &str)) -> Replacement {
    if existing == new {
        Replacement::Cancel
    } else {
        Replacement::Replace
    }
}

/// What the replacement callback does: the action it answers, whether it
/// marks the cancel as our own (before answering, so the `requestCanceled`
/// failure that follows reads it), and the fact it queues.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Judged {
    pub action: Replacement,
    pub mark_cancelled: bool,
    pub fact: Option<Event>,
}

/// The replacement callback's whole decision, from its request's kind and
/// id and the four version strings.
pub(super) fn judge_replacement(
    kind: Kind,
    id: u64,
    existing: (&str, &str),
    new: (&str, &str),
) -> Judged {
    let replace = Judged {
        action: Replacement::Replace,
        mark_cancelled: false,
        fact: None,
    };
    if kind != Kind::Activation {
        tracing::debug!("a replacement question for a read was ignored");
        return replace;
    }
    match replacement_answer(existing, new) {
        Replacement::Replace => {
            tracing::info!("replacing the installed extension: versions differ");
            Judged {
                fact: Some(Event::Replacing { id }),
                ..replace
            }
        }
        Replacement::Cancel => {
            tracing::info!("kept the installed extension: same versions");
            Judged {
                action: Replacement::Cancel,
                mark_cancelled: true,
                fact: Some(Event::ReplacementCancelled { id }),
            }
        }
    }
}

/// What a failed request means for the guide; `None` says nothing (our own
/// cancel, or a request superseded by a later one, as PTP treats it).
pub(super) fn failure_of(
    code: isize,
    sysext_domain: bool,
    cancelled_by_us: bool,
) -> Option<SetupFailure> {
    type Code = OSSystemExtensionErrorCode;
    if !sysext_domain {
        return Some(SetupFailure::Other);
    }
    match OSSystemExtensionErrorCode(code) {
        Code::MissingEntitlement
        | Code::ExtensionNotFound
        | Code::ExtensionMissingIdentifier
        | Code::DuplicateExtensionIdentifer
        | Code::UnknownExtensionCategory
        | Code::CodeSignatureInvalid
        | Code::ValidationFailed => Some(SetupFailure::InvalidBundle),
        Code::UnsupportedParentBundleLocation => Some(SetupFailure::NotInstalledBundle),
        Code::ForbiddenBySystemPolicy => Some(SetupFailure::BlockedByPolicy),
        Code::RequestCanceled if cancelled_by_us => None,
        Code::RequestSuperseded => None,
        _ => Some(SetupFailure::Other),
    }
}

/// The `.app` that holds `exe`, when `exe` is
/// `/Applications/**/<X>.app/Contents/MacOS/<file>`. `~/Applications` is not
/// counted: Apple asks for "one of the system's Applications directories".
pub(super) fn bundle_of(exe: &Path) -> Option<&Path> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let shaped = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app"
        && app.starts_with("/Applications");
    shaped.then_some(app)
}

/// The extension's directory inside `bundle` exists.
pub(super) fn extension_inside(bundle: &Path) -> bool {
    bundle.join(EXTENSION_IN_BUNDLE).is_dir()
}

/// What the shell finds at start, before anything is submitted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Here {
    pub installed: bool,
    /// The bundled extension's versions; `None` when not installed or
    /// unreadable.
    pub ours: Option<VersionPair>,
}

/// `current_exe`, canonicalised (a translocated app then lies outside
/// `/Applications`), through `bundle_of` and `extension_inside`; any `io`
/// error is "not installed". One path for both facts, so the versions come
/// from the bundle the check accepted. Read once, at start: an update
/// swaps the bundle under a running process.
pub(super) fn here() -> Here {
    let exe = std::env::current_exe()
        .and_then(|exe| exe.canonicalize())
        .ok();
    let app = exe
        .as_deref()
        .and_then(bundle_of)
        .filter(|app| extension_inside(app));
    Here {
        installed: app.is_some(),
        ours: app.and_then(bundled_versions),
    }
}

/// The two version strings of `<app>/<EXTENSION_IN_BUNDLE>/Contents/Info.plist`;
/// `None` if the file cannot be read as a dictionary, or either key is
/// missing or not a string. Runs in an autorelease pool of its own (the
/// shell calls it before `handle`'s). Logs nothing.
pub(super) fn bundled_versions(app: &Path) -> Option<VersionPair> {
    let plist = app.join(EXTENSION_IN_BUNDLE).join("Contents/Info.plist");
    autoreleasepool(|_| {
        let url = NSURL::from_file_path(&plist)?;
        // SAFETY: `url` is a valid file URL; the method reads the file and
        // returns a new dictionary or an error, and touches nothing else.
        // Its values are typed `AnyObject` and checked below before use.
        let dictionary =
            unsafe { NSDictionary::<NSString, AnyObject>::dictionaryWithContentsOfURL_error(&url) }
                .ok()?;
        let text = |key: &str| {
            let value = dictionary.objectForKey(&NSString::from_str(key))?;
            Some(value.downcast::<NSString>().ok()?.to_string())
        };
        version_pair(text("CFBundleVersion"), text("CFBundleShortVersionString"))
    })
}

// --- the machine ------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// `Start` has not been stepped yet.
    NotStarted,
    Reading(u64),
    Requesting(u64),
    Ended,
}

/// The settle clock of one episode (the `u64`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Settle {
    Idle,
    Running(u64),
    Passed(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Read,
    Activation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Finish {
    Completed,
    AfterReboot,
    Unknown(isize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Timer {
    ReadBound(u64),
    Cap(u64),
    Settle(u64),
    /// One re-read step (1 or 2) after a reported change or a completion.
    Burst(u8),
    /// The next read of a failing chain; the id of the failed read that
    /// scheduled it.
    Retry(u64),
    /// The end of the time a completion is trusted over a read; the id of
    /// the completed request.
    Confirm(u64),
    /// The end of `Finding`'s own bound; the id stored in `finding_until`.
    FindingEnd(u64),
    /// The end of the replacement's window; the id of the replacing request.
    /// If it cannot be scheduled it fires at once, and only a loss before
    /// the request ended then counts.
    ReplacedWindow(u64),
    /// One look period after the check was armed; the count in
    /// `lost_check`. If it cannot be scheduled it fires at once, and the
    /// verdict then rests on the next look that says "not listed".
    LostCheck(u64),
    /// One look period after the camera became listed during a replacement;
    /// the count in `stay_check`. If it cannot be scheduled it fires at
    /// once, and `replacing` turns false at the first listing (words only).
    Stayed(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Event {
    Start(Here),
    // Plain facts from the delegate, each with the id of its request.
    Found {
        id: u64,
        entries: Vec<Entry>,
    },
    Failed {
        id: u64,
        code: isize,
        sysext_domain: bool,
        cancelled_by_us: bool,
    },
    Finished {
        id: u64,
        result: Finish,
    },
    NeedsApproval {
        id: u64,
    },
    ReplacementCancelled {
        id: u64,
    },
    /// The replacement callback of the activation `id` answered "replace".
    /// A recorded fact, not an answer of the request: the request's end,
    /// its cap and the launch step do not move with it.
    Replacing {
        id: u64,
    },
    // From the shell.
    NotSubmitted {
        id: u64,
    },
    Timer(Timer),
    Listed(bool),
    Request,
    Refresh,
    /// The system reported a change of Garim's extension.
    Observed,
    /// The user asked to see Garim's window (opened Garim, or chose Open,
    /// Settings or Help in its tray, or opened it again). Posted only at
    /// those acts, never when the window shows unasked.
    UserOpened,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Effect {
    SubmitRead(u64),
    SubmitActivation(u64),
    Release(u64),
    After(Timer, Duration),
    LaunchEnded,
    /// Ask the system for its notices of extension changes; once.
    Observe,
    /// A refresh was stepped and no read will be made for it: there is
    /// nothing to read here.
    NothingToRead,
    /// See that the start agent is registered (ADR-0012 item 6); at most
    /// once per run.
    EnsureStartAgent,
}

/// Why a read gave no entries.
#[derive(Clone, Copy, Debug)]
enum ReadFailure {
    Failed { code: isize, sysext: bool },
    NotSubmitted,
    NoAnswer,
}

/// This run's replacement of the installed extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Replaced {
    /// No replacement was answered in this run, or the one answered did not
    /// happen (its request failed or ends after a restart of the Mac).
    None,
    /// The callback of request `id` answered "replace"; the window is open
    /// until `Timer::ReplacedWindow(id)`, asked for when that request
    /// completes or is capped.
    Open(u64),
    /// The replacement happened and its window is over.
    Closed,
}

/// The machine. An episode whose re-reads all fail does not stay `Unknown`:
/// the first failure starts the retry chain, and after its third counted
/// failure the value is `Failed(StateUnreadable)` until a read answers.
pub(super) struct Machine {
    bounds: Bounds,
    /// A start with a window; false for a camera reader's start, whose
    /// launch only reads (ADR-0012 item 2). A press still submits.
    window_start: bool,
    installed: bool,
    /// The bundled extension's versions, from `Event::Start`; `None`: not
    /// installed, or unreadable.
    ours: Option<VersionPair>,
    phase: Phase,
    read: Read,
    answer: Option<Answer>,
    listed: Option<bool>,
    settle: Settle,
    episode: u64,
    /// Whether the settle pair held after the last event.
    pair: bool,
    reread: bool,
    /// The episode of the last read submitted during it that answered
    /// `Found` with a switched-on usable entry.
    fresh_for: Option<u64>,
    next_id: u64,
    /// (id, episode current at its submission)
    read_alive: Option<(u64, u64)>,
    request_alive: Option<u64>,
    /// Requests given up at their cap that have not had their last answer;
    /// their delegates are kept, so that answer still comes.
    outstanding: Vec<u64>,
    /// The alive request has answered something.
    request_answered: bool,
    /// The last read failed; only a change is logged above `debug`.
    read_failing: bool,
    /// How the last read that ended ended; set only where a read ends
    /// (`read_answered`), so it is not the negation of `read_failing`.
    last_read: LastRead,
    /// This run's request completed, and no read has shown the copy off
    /// since (outside `confirming`).
    completed_here: bool,
    /// The id of the completion whose `Timer::Confirm` is pending: until it
    /// fires, or a read shows the copy on, a read that shows it off does
    /// not clear `completed_here`.
    confirming: Option<u64>,
    /// The extension came into place after the launch step and before the
    /// watch looked; see `fold`'s `Finding` row.
    finding: bool,
    /// The id of the pending `Timer::FindingEnd` while `finding` is true.
    finding_until: Option<u64>,
    /// Counts `Finding`'s stretches, for their timers' ids.
    findings: u64,
    /// The current `NeedsApproval` answer came while no copy was read as
    /// switched on: a first install's, not an update's.
    approval_without_copy: bool,
    /// Failed reads counted in a row (at most one per retry); 3 is the exit.
    fail_streak: u8,
    /// The id that the pending `Timer::Retry` carries.
    retry_alive: Option<u64>,
    /// The read the last `Timer::Retry` submitted or adopted: only its
    /// failure is counted.
    retry_read: Option<u64>,
    /// The current `Failed(Other)` answer was made by the cap.
    capped: bool,
    /// "May open" was true after some step; never goes back.
    opened: bool,
    replaced: Replaced,
    /// The launch read found a switched-on copy: in place before this run
    /// did anything (an ordinary launch, or a successor).
    in_place_at_launch: bool,
    /// The extension came into place in this run: a replacement completed,
    /// or a first approval (in place for the first time after the launch
    /// read showed no switched-on copy, or failed). Set once.
    came_here: bool,
    /// No look of this run has said "not listed" yet. With `came_here`
    /// (set once) this makes the early verdict at most one per run, a
    /// stated limit: a later replacement's loss waits for the settle time.
    never_unlisted: bool,
    /// This run's first look said "not listed" and no look has listed the
    /// camera since.
    first_look_missed: bool,
    /// The count of the pending `Timer::LostCheck` while the check is armed.
    lost_check: Option<u64>,
    lost_checks: u64,
    /// A `Listed(false)` arrived after the event that armed the check.
    unlisted_since_arming: bool,
    /// The check's timer fired before such a look: the next `Listed(false)`
    /// decides.
    check_fired: bool,
    /// The check came due with the camera not listed: the settle of the
    /// episode (current or next) is waived. Cleared only by a listing, or
    /// when the replacement is forgotten.
    waive_due: bool,
    /// The count of the pending `Timer::Stayed`.
    stay_check: Option<u64>,
    stay_checks: u64,
    /// The camera stayed listed for one look period since the replacement.
    stayed: bool,
    /// While nothing of this run is outstanding (the launch step ended, no
    /// request alive, none given up and unanswered): the last id issued
    /// when that last became true. `None` otherwise.
    quiet_mark: Option<u64>,
    /// The last read that answered since `quiet_mark` was taken was
    /// submitted after it and showed our copy alone (`qualifies`).
    qualified: bool,
    /// Listed looks taken in while `qualified`, since the evidence was last
    /// cleared; saturates at 2. Looks run one at a time on the watch's
    /// serial queue and each is reported at its end, on the same serial
    /// queue as the read's answer: of two looks taken in after a read
    /// answered, the second began after that answer.
    listed_looks_after_read: u8,
    /// A look listed the camera while `read` held a switched-on entry of
    /// other or unknown versions: this process saw the old device, and a
    /// process that saw it does not see a replaced one. Never cleared.
    foreign_listed: bool,
    /// A request of this run answered "after a restart of the Mac", alive
    /// or after its cap. Never cleared.
    after_restart_seen: bool,
    /// `Event::UserOpened` came in this run. Never cleared.
    user_opened: bool,
    /// `Effect::EnsureStartAgent` was given in this run. Never cleared.
    agent_asked: bool,
}

impl Machine {
    pub(super) fn new(bounds: Bounds, window_start: bool) -> Machine {
        Machine {
            bounds,
            window_start,
            installed: false,
            ours: None,
            phase: Phase::NotStarted,
            read: Read::Pending,
            answer: None,
            listed: None,
            settle: Settle::Idle,
            episode: 0,
            pair: false,
            reread: false,
            fresh_for: None,
            next_id: 0,
            read_alive: None,
            request_alive: None,
            outstanding: Vec::new(),
            request_answered: false,
            read_failing: false,
            last_read: LastRead::NothingRead,
            completed_here: false,
            confirming: None,
            finding: false,
            finding_until: None,
            findings: 0,
            approval_without_copy: false,
            fail_streak: 0,
            retry_alive: None,
            retry_read: None,
            capped: false,
            opened: false,
            replaced: Replaced::None,
            in_place_at_launch: false,
            came_here: false,
            never_unlisted: true,
            first_look_missed: false,
            lost_check: None,
            lost_checks: 0,
            unlisted_since_arming: false,
            check_fired: false,
            waive_due: false,
            stay_check: None,
            stay_checks: 0,
            stayed: false,
            quiet_mark: None,
            qualified: false,
            listed_looks_after_read: 0,
            foreign_listed: false,
            after_restart_seen: false,
            user_opened: false,
            agent_asked: false,
        }
    }

    /// The value and "camera listed".
    #[cfg(test)]
    pub(super) fn face(&self) -> (DriverSetup, Option<bool>) {
        let snapshot = self.snapshot();
        (snapshot.state, snapshot.listed)
    }

    /// Everything the shell publishes but the served ticket, which the
    /// machine never sees (the shell fills it).
    pub(super) fn snapshot(&self) -> SetupSnapshot {
        let state = fold(&Inputs {
            launch_ended: self.phase == Phase::Ended,
            listed: self.listed,
            answer: self.answer,
            read: &self.read,
            installed: self.installed,
            settled: self.settled(),
            finding: self.finding && self.in_place(),
            unreadable: self.fail_streak >= 3,
            in_place: self.in_place(),
        });
        SetupSnapshot {
            state,
            listed: self.listed,
            in_place: self.in_place(),
            may_open: self.opened,
            replacing: self.replacing(),
            listed_stays: self.listed_stays(),
            requests_at_rest: self.quiet(),
            refresh_served: RefreshTicket::new(0),
            last_read: self.last_read,
        }
    }

    /// Nothing of this run is outstanding: the launch step has ended, no
    /// activation is alive, and none given up at its cap is still without
    /// its last answer.
    fn quiet(&self) -> bool {
        self.phase == Phase::Ended && self.request_alive.is_none() && self.outstanding.is_empty()
    }

    /// See `SetupSnapshot::listed_stays`. `qualified` carries the
    /// conditions on requests, reads and the bundled versions; two looks
    /// carry the listing after the read (and a listing now, since any
    /// not-listed look resets them).
    fn listed_stays(&self) -> bool {
        self.qualified
            && self.listed_looks_after_read == 2
            && !self.foreign_listed
            && !self.after_restart_seen
    }

    /// The read `id`, whose entries `read` now holds, was submitted after
    /// the quiet mark and shows our copy alone: a switched-on copy of the
    /// bundled versions, not being uninstalled, and no copy of other or
    /// unknown versions switched on (being uninstalled or not) or awaiting
    /// approval.
    fn qualifies(&self, id: u64) -> bool {
        let (Some(ours), Some(mark)) = (&self.ours, self.quiet_mark) else {
            return false;
        };
        let entries = self.read.entries();
        let is_ours = |e: &Entry| e.versions.as_ref() == Some(ours);
        id > mark
            && entries
                .iter()
                .any(|e| e.enabled && !e.uninstalling && is_ours(e))
            && !entries.iter().any(|e| e.enabled && !is_ours(e))
            && !entries.iter().any(|e| e.awaiting && !is_ours(e))
    }

    /// The last read holds a switched-on entry of other or unknown
    /// versions, being uninstalled or not.
    fn other_on(&self) -> bool {
        let Some(ours) = &self.ours else {
            return false;
        };
        self.read
            .entries()
            .iter()
            .any(|e| e.enabled && e.versions.as_ref() != Some(ours))
    }

    /// Takes the quiet mark when nothing of this run is outstanding any
    /// more, drops it when something is; any change of it clears the
    /// evidence of the reads and looks. Called right after `apply`: quiet
    /// changes only there, and a read the same step asks is submitted after
    /// the mark is taken.
    fn follow_quiet(&mut self) {
        let mark = match (self.quiet(), self.quiet_mark) {
            (false, _) => None,
            (true, None) => Some(self.next_id),
            (true, kept) => kept,
        };
        if mark != self.quiet_mark {
            self.quiet_mark = mark;
            self.qualified = false;
            self.listed_looks_after_read = 0;
        }
    }

    /// This run replaced the extension and no listing has stayed one look
    /// period since. The old device's listing, lost within a fraction of a
    /// second, does not clear it.
    fn replacing(&self) -> bool {
        !matches!(self.replaced, Replaced::None) && !self.stayed
    }

    fn settled(&self) -> bool {
        self.settle == Settle::Passed(self.episode) && self.fresh_for == Some(self.episode)
    }

    /// A switched-on copy is known: read, or completed by this run.
    fn in_place(&self) -> bool {
        self.read.switched_on() || self.completed_here
    }

    /// Applies one event; not a hot path.
    pub(super) fn step(&mut self, event: Event) -> Vec<Effect> {
        let mut out = Vec::new();
        let unlisted_look = event == Event::Listed(false);
        let was_in_place = self.in_place();
        self.apply(event, &mut out);
        self.follow_quiet();
        self.follow_first_approval(was_in_place, &mut out);
        self.settle_episode(unlisted_look, &mut out);
        if self.reread && self.read_alive.is_none() && self.installed {
            self.reread = false;
            self.submit_read(&mut out);
        }
        self.follow_finding(was_in_place, &mut out);
        self.opened |= self.phase == Phase::Ended
            && (self.in_place() || !self.installed || self.fail_streak >= 3);
        out
    }

    /// `Finding` begins when the extension comes into place after the
    /// launch step and before the watch has looked (the watch is made only
    /// once the camera system may open, so this is the one stretch in which
    /// nothing looks for the camera yet). It ends with a listed camera, at
    /// the settle, when the copy is no longer in place, or at its own bound
    /// (`Timer::FindingEnd`), which ends it when every later read fails or
    /// no watch ever looks. The bound is twice the settle time: the longest
    /// ordinary `Finding` is the settle path (the first look, the settle,
    /// then a confirming read that waits up to one look of the watch and
    /// its own bound), which stays below it, so `Finding` does not turn to
    /// "checking" just before the guide would say "restart".
    fn follow_finding(&mut self, was_in_place: bool, out: &mut Vec<Effect>) {
        let in_place = self.in_place();
        // Not in a replacement: when the last read before "completed" showed
        // the copy off, "completed" itself makes the edge, and the update's
        // words (`replacing`) belong there, not the finding frame.
        let began = !was_in_place
            && in_place
            && self.phase == Phase::Ended
            && self.listed.is_none()
            && matches!(self.replaced, Replaced::None);
        if began {
            self.finding = true;
        }
        if self.listed == Some(true) || !in_place || self.settled() {
            self.finding = false;
        }
        if !self.finding {
            self.finding_until = None;
        } else if began {
            self.findings += 1;
            self.finding_until = Some(self.findings);
            out.push(Effect::After(
                Timer::FindingEnd(self.findings),
                self.bounds.settle * 2,
            ));
        }
    }

    fn apply(&mut self, event: Event, out: &mut Vec<Effect>) {
        match event {
            Event::Start(here) => self.start(here, out),
            Event::Timer(timer) => self.timer(timer, out),
            Event::Listed(listed) => self.look(listed, out),
            Event::Request => {
                if self.phase == Phase::Ended && self.request_alive.is_none() {
                    self.submit_activation(out);
                }
            }
            // A refresh that meets a read in flight asks one more after it,
            // as client-go's work queue re-queues an item marked dirty while
            // it was processed (v0.30.0, `util/workqueue/queue.go`
            // l.124-127): the read in flight may have been submitted before
            // the caller's call. The step submits it once that read ends.
            Event::Refresh => {
                if self.read_alive.is_some() {
                    self.reread = true;
                } else if self.submit_read(out).is_none() {
                    out.push(Effect::NothingToRead);
                }
            }
            Event::Observed => {
                tracing::info!("the system reported a change of the camera extension");
                self.burst(out);
            }
            Event::UserOpened => {
                self.user_opened = true;
                self.maybe_ask_for_agent(out);
            }
            answer => self.answer(answer, out),
        }
    }

    /// Three reads over two seconds: one now (or after the read in flight)
    /// and one at each burst step, since the system's properties can lag
    /// the change that was reported.
    fn burst(&mut self, out: &mut Vec<Effect>) {
        self.reread = true;
        let [first, second] = self.bounds.burst;
        out.push(Effect::After(Timer::Burst(1), first));
        out.push(Effect::After(Timer::Burst(2), second));
    }

    /// A fact the delegate or the shell reported about one request: applied
    /// only for the alive id of its kind, except the last answer of a
    /// request given up at its cap, which only ends that request.
    fn answer(&mut self, event: Event, out: &mut Vec<Effect>) {
        match event {
            Event::Found { id, entries } if self.is_read(id) => {
                self.read_answered(id, Some(entries), out);
            }
            Event::Failed {
                id,
                code,
                sysext_domain,
                ..
            } if self.is_read(id) => {
                let why = ReadFailure::Failed {
                    code,
                    sysext: sysext_domain,
                };
                self.read_failed(id, why, out);
            }
            Event::NotSubmitted { id } if self.is_read(id) => {
                self.read_failed(id, ReadFailure::NotSubmitted, out);
            }
            // A recorded fact, never an answer: it must not end the launch
            // step or switch the cap off, since the old device is still
            // listed when the callback comes.
            Event::Replacing { id } if self.request_alive == Some(id) => {
                self.replaced = Replaced::Open(id);
                self.stayed = false;
                self.stay_check = None;
            }
            event @ (Event::Failed { id, .. }
            | Event::Finished { id, .. }
            | Event::NeedsApproval { id }
            | Event::ReplacementCancelled { id }
            | Event::NotSubmitted { id })
                if self.request_alive == Some(id) =>
            {
                self.request_answered_with(id, &event, out);
            }
            event @ (Event::Finished { id, .. } | Event::Failed { id, .. })
                if self.outstanding.contains(&id) =>
            {
                self.late_end(id, &event, out);
            }
            _ => tracing::debug!("an answer of a request that is not alive was ignored"),
        }
    }

    fn start(&mut self, here: Here, out: &mut Vec<Effect>) {
        if self.phase != Phase::NotStarted {
            return;
        }
        self.installed = here.installed;
        if !here.installed {
            tracing::info!("not an installed bundle: nothing is submitted to the system");
            self.read = Read::Failed;
            self.end_launch(out);
            return;
        }
        // Fixed words: no path and no version string is logged.
        if here.ours.is_none() {
            tracing::warn!("the bundled extension's versions could not be read");
        }
        self.ours = here.ours;
        // Registered before the read, so a change between the two is not
        // missed.
        out.push(Effect::Observe);
        if let Some(id) = self.submit_read(out) {
            self.phase = Phase::Reading(id);
        }
    }

    /// Asks for the start agent once both facts hold in a window start from
    /// an installed bundle: a read has shown a switched-on copy (during a
    /// replacement in flight the old copy counts: the agent belongs to the
    /// host bundle) and the user asked to see the window. Never in a start
    /// without a window, which a camera caused: that process was started by
    /// the very agent, and nothing here may act on the job that runs it.
    /// Waiting for the user's own act keeps the system's banner about the
    /// background item from coming after an unattended update.
    fn maybe_ask_for_agent(&mut self, out: &mut Vec<Effect>) {
        if self.window_start
            && self.installed
            && self.user_opened
            && self.read.switched_on()
            && !self.agent_asked
        {
            self.agent_asked = true;
            out.push(Effect::EnsureStartAgent);
        }
    }

    fn is_read(&self, id: u64) -> bool {
        self.read_alive.is_some_and(|(alive, _)| alive == id)
    }

    /// Logs a failed read at its level only on a change (the launch read's,
    /// or the first after a success); repeats, as a guide refreshing against
    /// a failing system makes them every few seconds, go to `debug`.
    fn read_failed(&mut self, id: u64, why: ReadFailure, out: &mut Vec<Effect>) {
        let at_launch = self.phase == Phase::Reading(id);
        let repeat = self.read_failing && !at_launch;
        self.read_failing = true;
        match why {
            _ if repeat => tracing::debug!(?why, "the extension read failed again"),
            ReadFailure::Failed { code, sysext } if at_launch => {
                tracing::warn!(code, sysext, "the extension read failed");
            }
            ReadFailure::Failed { code, sysext } => {
                tracing::info!(code, sysext, "the extension read failed");
            }
            ReadFailure::NotSubmitted => {
                tracing::warn!("the extension read could not be submitted");
            }
            ReadFailure::NoAnswer => {
                tracing::warn!("the extension read gave no answer within its bound");
            }
        }
        self.count_failure(id, out);
        self.read_answered(id, None, out);
    }

    /// Counts a failed read toward the exit: the first failure after an
    /// answer, then only the failure of the read each retry made or
    /// adopted, so three counted failures span at least two retry gaps.
    /// (If timers cannot be scheduled the shell fires them at once, and
    /// three failures may then be counted within milliseconds: that opens
    /// the camera system sooner, the safe direction.) Other failed reads
    /// while a chain runs are not counted.
    fn count_failure(&mut self, id: u64, out: &mut Vec<Effect>) {
        if self.fail_streak == 0 {
            self.fail_streak = 1;
        } else if self.retry_read == Some(id) {
            self.retry_read = None;
            self.fail_streak += 1;
        } else {
            return;
        }
        if self.fail_streak >= 3 {
            tracing::warn!(
                "the extension's state could not be read three times; the camera system starts without it"
            );
        } else {
            self.retry_alive = Some(id);
            out.push(Effect::After(Timer::Retry(id), self.bounds.retry));
        }
    }

    /// The alive read answered (`Some` entries) or failed, was not
    /// submitted, or ran out of time (`None`). Never sets `reread`.
    fn read_answered(&mut self, id: u64, found: Option<Vec<Entry>>, out: &mut Vec<Effect>) {
        let submitted_in = self.read_alive.map(|(_, episode)| episode);
        self.read_alive = None;
        self.last_read = if found.is_some() {
            LastRead::Answered
        } else {
            LastRead::Failed
        };
        out.push(Effect::Release(id));
        let at_launch = self.phase == Phase::Reading(id);
        match found {
            Some(entries) => {
                let enabled = entries.iter().filter(|e| e.enabled).count();
                let awaiting = entries.iter().filter(|e| e.awaiting).count();
                let uninstalling = entries.iter().filter(|e| e.uninstalling).count();
                tracing::debug!(
                    enabled,
                    awaiting,
                    uninstalling,
                    "the extension read answered"
                );
                if self.read_failing {
                    tracing::info!("the extension read answers again");
                }
                self.read_failing = false;
                self.read = Read::Entries(entries);
                self.maybe_ask_for_agent(out);
                // A re-read that qualifies again keeps the looks.
                let qualifies = self.qualifies(id);
                if !qualifies || !self.qualified {
                    self.listed_looks_after_read = 0;
                }
                self.qualified = qualifies;
                if at_launch && self.read.switched_on() {
                    self.in_place_at_launch = true;
                }
                self.fail_streak = 0;
                self.retry_alive = None;
                self.retry_read = None;
                self.judge_completion_and_cap();
                let in_episode = matches!(self.settle,
                    Settle::Running(e) | Settle::Passed(e) if e == self.episode);
                if in_episode && submitted_in == Some(self.episode) && self.read.switched_on() {
                    self.fresh_for = Some(self.episode);
                }
            }
            None if at_launch => self.read = Read::Failed,
            None => {}
        }
        if at_launch {
            self.decide(out);
        }
    }

    /// What a read that answered means for this run's completion and the
    /// cap's answer. A switched-on copy confirms the completion and outranks
    /// the cap, which said only "no answer in time". No switched-on copy
    /// clears the completion, except while it is still being confirmed: a
    /// read right after "completed" can still show the copy off. The cost:
    /// a copy really switched off within the settle time after a completion
    /// reads as in place for up to that time.
    fn judge_completion_and_cap(&mut self) {
        if self.read.switched_on() {
            self.confirming = None;
            if self.capped {
                self.answer = None;
                self.capped = false;
            }
            // A first install's "needs approval" is past once its copy reads
            // as on, even before the request's "completed" arrives; the
            // request stays alive for that. Not while another entry still
            // awaits approval: the user may have switched an older copy on
            // instead of approving the new one, whose approval then still
            // waits. An update's (asked while the old copy was on) is never
            // ended by a read.
            if self.approval_without_copy
                && self.answer == Some(Answer::NeedsApproval)
                && !self.read.entries().iter().any(|e| e.awaiting)
            {
                self.answer = None;
                self.approval_without_copy = false;
            }
        } else if self.confirming.is_none() {
            self.completed_here = false;
        }
    }

    fn decide(&mut self, out: &mut Vec<Effect>) {
        match launch_decision(&self.read, self.window_start) {
            Launch::Submit => {
                if let Some(id) = self.submit_activation(out) {
                    self.phase = Phase::Requesting(id);
                }
            }
            Launch::Skip(Skip::ReadFailed) => {
                tracing::info!("the launch submits no activation: the read failed");
                self.end_launch(out);
            }
            Launch::Skip(Skip::NoSwitchedOnCopy) => {
                tracing::info!("the launch submits no activation: no copy is switched on");
                self.end_launch(out);
            }
            Launch::Skip(Skip::ReadingOnly) => {
                tracing::info!("a start for a camera reader: nothing is submitted at launch");
                self.end_launch(out);
            }
        }
    }

    /// Judges an answer of the alive activation. The
    /// latest answer replaces any earlier one.
    fn request_answered_with(&mut self, id: u64, event: &Event, out: &mut Vec<Effect>) {
        if let Some(text) = activation_end_text(event) {
            tracing::info!("{text}");
        }
        let (answer, last) = match *event {
            Event::NeedsApproval { .. } => (Answer::NeedsApproval, false),
            Event::ReplacementCancelled { .. } => (Answer::SaysNothing, false),
            Event::Finished { result, .. } => (finished(result), true),
            Event::Failed {
                code,
                sysext_domain,
                cancelled_by_us,
                ..
            } => {
                let failure = failure_of(code, sysext_domain, cancelled_by_us);
                if failure_log(failure) == tracing::Level::WARN {
                    tracing::warn!(
                        code,
                        sysext = sysext_domain,
                        "the activation request failed"
                    );
                }
                (failure.map_or(Answer::SaysNothing, Answer::Failed), true)
            }
            _ => {
                tracing::warn!("the activation request could not be submitted");
                (Answer::Failed(SetupFailure::Other), true)
            }
        };
        self.request_answered = true;
        self.answer = Some(answer);
        if answer == Answer::AfterRestart {
            self.after_restart_seen = true;
        }
        if answer == Answer::NeedsApproval {
            self.approval_without_copy = !self.read.switched_on();
        }
        let completed = matches!(
            *event,
            Event::Finished {
                result: Finish::Completed,
                ..
            }
        );
        if completed {
            self.completed_here = true;
            self.confirming = Some(id);
            self.burst(out);
            out.push(Effect::After(Timer::Confirm(id), self.bounds.settle));
        }
        if self.phase == Phase::Requesting(id) {
            self.end_launch(out);
        }
        if last {
            self.request_ended(id, completed, out);
        }
        self.reread = true;
    }

    /// The last answer of the request `id`: its slot is freed.
    fn request_ended(&mut self, id: u64, completed: bool, out: &mut Vec<Effect>) {
        self.request_alive = None;
        self.approval_without_copy = false;
        out.push(Effect::Release(id));
        self.replacement_ended(id, completed, out);
    }

    /// The end of the request `id`: when it is the replacing one, a
    /// completion starts the window's last stretch and means the extension
    /// came into place here; any other end means nothing was replaced, and
    /// an armed check goes with it.
    fn replacement_ended(&mut self, id: u64, completed: bool, out: &mut Vec<Effect>) {
        if self.replaced != Replaced::Open(id) {
            return;
        }
        if completed {
            out.push(Effect::After(
                Timer::ReplacedWindow(id),
                self.bounds.replaced_window,
            ));
            self.count_check_from_completed(out);
            // Unlisted time counted before the replacement says nothing of
            // the new device: with the pair broken for this step,
            // `settle_episode` begins a new episode, and the old one's
            // `Timer::Settle` is stale. (A current episode implies the pair:
            // the pair's end sets the settle idle.)
            self.pair = false;
            self.stay_from_the_end(out);
            self.came_into_place(out);
        } else {
            self.replaced = Replaced::None;
            self.lost_check = None;
            self.check_fired = false;
            self.waive_due = false;
        }
    }

    /// The request `id` gave no answer within its cap: its slot is freed,
    /// and it stays outstanding, its delegate kept, until its last answer
    /// (`late_end`).
    fn capped_request(&mut self, id: u64, out: &mut Vec<Effect>) {
        tracing::warn!("the activation request gave no answer within its cap");
        self.request_alive = None;
        self.outstanding.push(id);
        self.answer = Some(Answer::Failed(SetupFailure::Other));
        self.capped = true;
        self.reread = true;
        // The cap does not close the window: the old device may still be
        // listed, and its loss is the case to judge.
        if self.replaced == Replaced::Open(id) {
            out.push(Effect::After(
                Timer::ReplacedWindow(id),
                self.bounds.replaced_window,
            ));
            self.stay_from_the_end(out);
        }
        if self.phase == Phase::Requesting(id) {
            self.end_launch(out);
        }
    }

    /// The last answer of a request given up at its cap: it is no longer
    /// outstanding, its delegate goes, and one read is asked. Nothing else
    /// moves: no answer, launch step, check, window, stay or completion.
    fn late_end(&mut self, id: u64, event: &Event, out: &mut Vec<Effect>) {
        self.outstanding.retain(|&o| o != id);
        if matches!(
            *event,
            Event::Finished {
                result: Finish::AfterReboot,
                ..
            }
        ) {
            self.after_restart_seen = true;
        }
        tracing::info!("{}", late_end_text(event));
        out.push(Effect::Release(id));
        self.reread = true;
    }

    /// A check armed, fired or due before the replacing request completed
    /// judged the old device; the new one is listed about a second after
    /// "completed" at the earliest. So the check is counted again from
    /// here, once, and its verdict again needs the period and a later look.
    fn count_check_from_completed(&mut self, out: &mut Vec<Effect>) {
        if self.lost_check.is_none() && !self.check_fired && !self.waive_due {
            return;
        }
        self.lost_check = None;
        self.check_fired = false;
        self.waive_due = false;
        if self.listed == Some(false) {
            self.start_check(out);
        }
    }

    fn timer(&mut self, timer: Timer, out: &mut Vec<Effect>) {
        match timer {
            Timer::Cap(id) if self.request_alive == Some(id) && !self.request_answered => {
                self.capped_request(id, out);
            }
            Timer::ReadBound(id) if self.is_read(id) => {
                self.read_failed(id, ReadFailure::NoAnswer, out);
            }
            Timer::Settle(episode) if self.settle == Settle::Running(episode) => {
                self.settle = Settle::Passed(episode);
            }
            Timer::Burst(_) => self.reread = true,
            Timer::Retry(id) if self.retry_alive == Some(id) => {
                self.retry_alive = None;
                self.retry_read = match self.read_alive {
                    Some((alive, _)) => Some(alive),
                    None => self.submit_read(out),
                };
            }
            Timer::Confirm(id) if self.confirming == Some(id) => {
                self.confirming = None;
                self.reread = true;
            }
            Timer::FindingEnd(id) if self.finding_until == Some(id) => {
                self.finding = false;
                self.finding_until = None;
            }
            Timer::ReplacedWindow(id) if self.replaced == Replaced::Open(id) => {
                self.replaced = Replaced::Closed;
            }
            Timer::LostCheck(n) if self.lost_check == Some(n) => self.check_due(),
            Timer::Stayed(n) if self.stay_check == Some(n) && self.listed == Some(true) => {
                self.stay_check = None;
                self.stayed = true;
            }
            Timer::ReadBound(_)
            | Timer::Cap(_)
            | Timer::Settle(_)
            | Timer::Retry(_)
            | Timer::Confirm(_)
            | Timer::FindingEnd(_)
            | Timer::ReplacedWindow(_)
            | Timer::LostCheck(_)
            | Timer::Stayed(_) => {}
        }
    }

    /// The settle episode: the pair is "a switched-on usable entry is
    /// known and the camera is not listed".
    fn settle_episode(&mut self, unlisted_look: bool, out: &mut Vec<Effect>) {
        let pair = self.read.switched_on() && self.listed == Some(false);
        match (self.pair, pair) {
            (false, true) => {
                self.episode += 1;
                self.settle = Settle::Running(self.episode);
                out.push(Effect::After(
                    Timer::Settle(self.episode),
                    self.bounds.settle,
                ));
            }
            (true, true) => {
                // At most one read per look of the watch.
                if unlisted_look
                    && self.fresh_for != Some(self.episode)
                    && self.read_alive.is_none()
                {
                    self.reread = true;
                }
            }
            (true, false) => self.settle = Settle::Idle,
            (false, false) => {}
        }
        self.pair = pair;
        // Once per episode: a waiver repeated on every step would ask for a
        // read after every read's answer. Not while the replacing request is
        // alive: the replacement has not happened, and its completion counts
        // the check again (an end without it forgets the check).
        if self.waive_due
            && pair
            && self.settle != Settle::Passed(self.episode)
            && !self.replacing_request_alive()
        {
            self.settle = Settle::Passed(self.episode);
            self.reread = true;
            tracing::info!("this process does not list Garim Camera");
        }
    }

    /// The request whose replacement callback answered "replace" has not
    /// ended (neither completed nor capped).
    fn replacing_request_alive(&self) -> bool {
        matches!(self.replaced, Replaced::Open(id) if self.request_alive == Some(id))
    }

    /// One look of the reader watch.
    fn look(&mut self, listed: bool, out: &mut Vec<Effect>) {
        let first = self.listed.is_none();
        if first && listed {
            tracing::info!("the first look found Garim Camera");
        } else if first {
            tracing::info!("the first look did not find Garim Camera");
        }
        if listed {
            self.foreign_listed |= self.other_on();
            if self.qualified {
                self.listed_looks_after_read = (self.listed_looks_after_read + 1).min(2);
            }
            self.listed_now(out);
        } else {
            self.listed_looks_after_read = 0;
            self.unlisted_now(first, out);
        }
    }

    /// A listing cancels the check and anything it made due, and, in a
    /// replacement, starts the one look period it must stay for.
    fn listed_now(&mut self, out: &mut Vec<Effect>) {
        let newly = self.listed != Some(true);
        self.listed = Some(true);
        self.first_look_missed = false;
        self.lost_check = None;
        self.check_fired = false;
        self.waive_due = false;
        // Until the replacing request ends, a listed camera is the old
        // device: its listing says nothing of the new one.
        if newly
            && !self.replacing_request_alive()
            && !matches!(self.replaced, Replaced::None)
            && !self.stayed
        {
            self.start_stay(out);
        }
    }

    /// One look period that the listing must stay for before `replacing`
    /// turns false; a new count, so an earlier pending timer is ignored.
    fn start_stay(&mut self, out: &mut Vec<Effect>) {
        self.stay_checks += 1;
        self.stay_check = Some(self.stay_checks);
        out.push(Effect::After(
            Timer::Stayed(self.stay_checks),
            self.bounds.look,
        ));
    }

    /// The replacing request ended (completed or capped): a camera listed
    /// throughout gives no change of listing, so its stay is counted from
    /// here.
    fn stay_from_the_end(&mut self, out: &mut Vec<Effect>) {
        if self.listed == Some(true) && !self.stayed {
            self.start_stay(out);
        }
    }

    /// A look that did not list the camera. The check is armed by the loss
    /// of the listing this run's first look found while the replacement's
    /// window is open, or by a first look that missed after the extension
    /// came into place here; the look that arms it does not count as the
    /// look after it.
    fn unlisted_now(&mut self, first: bool, out: &mut Vec<Effect>) {
        let lost = self.listed == Some(true);
        if lost {
            self.reread = true;
        }
        if self.lost_check.is_some() || self.check_fired {
            self.unlisted_since_arming = true;
            if self.check_fired {
                self.check_fired = false;
                self.waive_due = true;
                self.reread = true;
            }
        }
        let lost_in_replacement =
            lost && self.never_unlisted && matches!(self.replaced, Replaced::Open(_));
        self.never_unlisted = false;
        self.stay_check = None;
        self.listed = Some(false);
        if first {
            self.first_look_missed = true;
        }
        if lost_in_replacement {
            self.arm_check(
                "the listed Garim Camera went away during the replacement",
                out,
            );
        } else if first {
            self.arm_first_look_check(out);
        }
    }

    /// The first false-to-true edge of "in place" after the launch read
    /// answered with no switched-on copy, or failed, and with no
    /// replacement answered: a first approval (a failed launch read cannot
    /// tell it from a copy that was on all along).
    fn follow_first_approval(&mut self, was_in_place: bool, out: &mut Vec<Effect>) {
        let edge = !was_in_place && self.in_place();
        let past_launch_read = matches!(self.phase, Phase::Requesting(_) | Phase::Ended);
        if edge
            && past_launch_read
            && !self.in_place_at_launch
            && matches!(self.replaced, Replaced::None)
        {
            self.came_into_place(out);
        }
    }

    fn came_into_place(&mut self, out: &mut Vec<Effect>) {
        if !self.came_here {
            self.came_here = true;
            self.arm_first_look_check(out);
        }
    }

    /// Judged in both orders: at the first look, and when the extension
    /// comes into place after a first look that missed.
    fn arm_first_look_check(&mut self, out: &mut Vec<Effect>) {
        if self.came_here && self.first_look_missed && self.listed == Some(false) {
            self.arm_check(
                "Garim Camera is not listed after the extension came into place",
                out,
            );
        }
    }

    /// One watch period, then a look that says "not listed"; a listing in
    /// between cancels. `text` is fixed: no name or id is logged.
    fn arm_check(&mut self, text: &'static str, out: &mut Vec<Effect>) {
        if self.lost_check.is_some() || self.check_fired {
            return;
        }
        self.start_check(out);
        tracing::info!("{text}");
    }

    fn start_check(&mut self, out: &mut Vec<Effect>) {
        self.lost_checks += 1;
        self.lost_check = Some(self.lost_checks);
        self.unlisted_since_arming = false;
        out.push(Effect::After(
            Timer::LostCheck(self.lost_checks),
            self.bounds.look,
        ));
    }

    /// The check's period has passed. The verdict also needs a look after
    /// the arming one, so a tick that races the timer cannot decide alone.
    fn check_due(&mut self) {
        self.lost_check = None;
        if self.listed != Some(false) {
            return;
        }
        if self.unlisted_since_arming {
            self.waive_due = true;
            self.reread = true;
        } else {
            self.check_fired = true;
        }
    }

    fn end_launch(&mut self, out: &mut Vec<Effect>) {
        self.phase = Phase::Ended;
        out.push(Effect::LaunchEnded);
    }

    fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Every read is bounded. Nothing is submitted outside an installed
    /// bundle.
    fn submit_read(&mut self, out: &mut Vec<Effect>) -> Option<u64> {
        if !self.installed {
            return None;
        }
        let id = self.next_id();
        self.read_alive = Some((id, self.episode));
        out.push(Effect::SubmitRead(id));
        out.push(Effect::After(Timer::ReadBound(id), self.bounds.read));
        Some(id)
    }

    /// Every activation's first answer is capped. Nothing is submitted
    /// outside an installed bundle.
    fn submit_activation(&mut self, out: &mut Vec<Effect>) -> Option<u64> {
        if !self.installed {
            return None;
        }
        let id = self.next_id();
        self.request_alive = Some(id);
        self.request_answered = false;
        self.capped = false;
        self.approval_without_copy = false;
        out.push(Effect::SubmitActivation(id));
        out.push(Effect::After(Timer::Cap(id), self.bounds.cap));
        Some(id)
    }
}

/// The level of an activation's failure line: WARN for a failure. DEBUG
/// means no failure line is written: our own cancel and a superseded
/// request (`failure_of` gives `None`) are ordinary ends, at every launch
/// with System Extension developer mode on, and have their INFO line from
/// `activation_end_text`. With developer mode off the system does not ask
/// the replacement delegate when the installed copy's version identifiers
/// equal the bundle's and keeps the installed copy, so no cancel is made and
/// neither line is written (ADR-0012, amendment of 2026-12-16).
fn failure_log(failure: Option<SetupFailure>) -> tracing::Level {
    if failure.is_some() {
        tracing::Level::WARN
    } else {
        tracing::Level::DEBUG
    }
}

/// The INFO line for an answer of the alive activation, chosen from the
/// event itself: three different events fold to `Answer::SaysNothing`, and
/// only one of them is a completion. `None` where another line already says
/// it (a failure's WARN; the kept copy's line in `judge_replacement`).
fn activation_end_text(event: &Event) -> Option<&'static str> {
    match *event {
        Event::Finished {
            result: Finish::Completed,
            ..
        } => Some("the activation request ended: completed"),
        Event::Finished {
            result: Finish::AfterReboot,
            ..
        } => Some("the activation request ended: it completes after a restart"),
        Event::NeedsApproval { .. } => Some("the activation request needs the user's approval"),
        Event::Failed {
            code,
            sysext_domain,
            cancelled_by_us,
            ..
        } if failure_of(code, sysext_domain, cancelled_by_us).is_none() => {
            Some("the activation request ended: cancelled or superseded, not a failure")
        }
        _ => None,
    }
}

/// The INFO line for the last answer of a request given up at its cap:
/// fixed text, no code.
fn late_end_text(event: &Event) -> &'static str {
    match *event {
        Event::Finished {
            result: Finish::Completed,
            ..
        } => "a request given up at its cap ended: completed",
        Event::Finished {
            result: Finish::AfterReboot,
            ..
        } => "a request given up at its cap ended: it completes after a restart",
        _ => "a request given up at its cap ended: failed, cancelled or superseded",
    }
}

fn finished(result: Finish) -> Answer {
    match result {
        Finish::Completed => Answer::SaysNothing,
        Finish::AfterReboot => Answer::AfterRestart,
        Finish::Unknown(raw) => {
            tracing::warn!(
                raw,
                "the activation request finished with an unknown result"
            );
            Answer::Failed(SetupFailure::Other)
        }
    }
}

// --- the shell --------------------------------------------------------------

/// Taken even when poisoned, as `reader_watch.rs` does: a panic that held
/// the lock leaves state to read, not a lock that can never be taken again.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `work` on `queue` after `delay`; `false` when it could not be
/// scheduled. A field of [`Shared`] so that one test can make it fail:
/// `DispatchTime::try_from` in dispatch2 0.3.1 (`time.rs:43-52`) accepts
/// even `Duration::MAX` (its seconds wrap to -1 as `i64`).
type Schedule = fn(&DispatchQueue, Duration, Box<dyn FnOnce() + Send>) -> bool;

fn dispatch_after(queue: &DispatchQueue, delay: Duration, work: Box<dyn FnOnce() + Send>) -> bool {
    DispatchTime::try_from(delay).is_ok_and(|when| queue.after(when, work).is_ok())
}

/// The macOS driver behind [`crate::DriverSetupHandle`].
pub(crate) struct Driver {
    shared: Arc<Shared>,
}

pub(super) struct Shared {
    queue: DispatchRetained<DispatchQueue>,
    system: Box<dyn System>,
    bounds: Bounds,
    schedule: Schedule,
    /// Touched on `queue` only; the mutex gives `Sync`.
    machine: Mutex<Machine>,
    /// At most one read and one alive activation, and one activation per
    /// request given up at its cap until its last answer.
    in_flight: Mutex<Vec<InFlight>>,
    /// The published snapshot as one word (`pack`), so that a reader gets
    /// every fact of one publication in one load. Written on `queue` only,
    /// by `publish` and by `handle` after a caught panic.
    word: AtomicU32,
    /// Calls of `Driver::request` whose step has not yet published. While
    /// it is not zero the snapshot does not say the requests are at rest.
    /// Raised by the caller of `request`, lowered on `queue` only, by the
    /// block that call queued, after its step.
    asked: AtomicU32,
    /// Tickets issued by `Driver::refresh`; the last one issued. Raised by
    /// the caller before its block is queued, loaded on `queue`.
    refreshes: AtomicU64,
    /// The highest ticket served, as published: stored by `publish` after
    /// the word, loaded by `Driver::snapshot` before it. Never written once
    /// the driver is broken.
    served: AtomicU64,
    /// The bundle check panicked: the extension's state is unknown, not
    /// "nothing to read", so the word says the last read `Failed` where the
    /// machine says `NothingRead`.
    check_failed: AtomicBool,
    /// Which tickets the read alive covers; touched on `queue` only.
    covering: Mutex<Covering>,
    /// A step panicked: the driver can no longer say whether the extension
    /// is in place, so the camera system may open once the launch step has
    /// ended (`broken_after_launch`), and the word never again says the
    /// listed camera stays, nor that its requests are at rest. A panic of
    /// the wake that `request_stepped` calls does not set it: that wake
    /// runs after the step has ended and published, so the machine and the
    /// word are whole; `handle` cannot tell a panicking wake from a
    /// panicking step, and so is broken by either.
    broken: AtomicBool,
    /// When the running `handle` began, in nanoseconds since `made` (at
    /// least 1); 0 while none runs. Known limit: it sees only `handle`, not
    /// a delegate's or a foreign block stuck on `queue` (the delegate's
    /// blocks only queue facts, and the replacement judgement is pure).
    busy_since: AtomicU64,
    /// `snapshot` saw a clock exit; never goes back.
    clock_opened: AtomicBool,
    wake: Mutex<Option<Wake>>,
    ended: Mutex<bool>,
    ended_changed: Condvar,
    /// When the driver was made: the launch step counts as ended once
    /// `bounds.wait` has passed since, even if its own flag never comes
    /// (the queue held up in a system call). The machine reads no clock;
    /// only the shell does.
    made: Instant,
    /// The system's notices of extension changes, registered once by
    /// `Effect::Observe`; `None` before that or when none will come.
    observation: Mutex<Option<Observation>>,
    /// What `handle` received, for the tests.
    #[cfg(test)]
    seen: Mutex<Vec<Event>>,
}

/// The tickets of `Driver::refresh` that reads serve. One read is alive at a
/// time, and the machine releases a read that ends before it submits the
/// next, so one entry is enough.
#[derive(Default)]
struct Covering {
    /// The read not yet ended, and the tickets issued just before it was
    /// handed to the system: exactly the ones it serves.
    read: Option<(u64, u64)>,
    /// The highest ticket served.
    due: u64,
}

/// The system's operations; a seam so that no test submits anything.
/// Each returns at once; answers come back as `Event`s, on `queue`. `None`
/// means nothing was submitted.
pub(super) trait System: Send + Sync {
    fn submit_read(&self, queue: &DispatchQueue, reply: Reply) -> Option<InFlight>;
    fn submit_activation(&self, queue: &DispatchQueue, reply: Reply) -> Option<InFlight>;
    /// Registers for the system's notices of extension changes; `tell` is
    /// called for each that concerns Garim's extension, on any thread, and
    /// must only queue. `None`: no notice will come (not offered, or not
    /// registered), which is not an error.
    fn observe(&self, queue: &DispatchQueue, tell: Tell) -> Option<Observation>;
    /// Sees that the start agent is registered (ADR-0012 item 6): reads the
    /// system's state of it and registers it only when the system knows no
    /// registration. Returns at once; the work runs elsewhere and no answer
    /// comes back.
    fn ensure_start_agent(&self);
}

/// What an observer calls for a notice about Garim's extension.
pub(super) type Tell = Box<dyn Fn() + Send + Sync>;

/// A registered observer, kept for the driver's life. If the driver is
/// dropped (tests only; the product's is the process's), the observer may
/// outlive it in the system's table: its `tell` holds the driver weakly and
/// then does nothing.
pub(super) struct Observation {
    /// `None` only for a test's system, which registers nothing.
    _observer: Option<Retained<Observer>>,
}

impl Observation {
    pub(super) fn new(observer: Option<Retained<Observer>>) -> Observation {
        Observation {
            _observer: observer,
        }
    }
}

/// What a request's delegate needs to report one fact back.
pub(super) struct Reply {
    shared: Weak<Shared>,
    id: u64,
    kind: Kind,
    /// Set by the replacement callback just before it answers "cancel", so
    /// the `requestCanceled` failure that follows is known as our own.
    cancelled: AtomicBool,
}

impl Reply {
    pub(super) fn new(shared: Weak<Shared>, id: u64, kind: Kind) -> Reply {
        Reply {
            shared,
            id,
            kind,
            cancelled: AtomicBool::new(false),
        }
    }
}

/// A submitted request, kept alive until the machine releases its id. The
/// system holds the delegate weakly, so this is what keeps it.
pub(super) struct InFlight {
    id: u64,
    /// `None` only for a test's system, which makes no request.
    _request: Option<Retained<OSSystemExtensionRequest>>,
    _delegate: Retained<Delegate>,
}

// SAFETY: `OSSystemExtensionRequest` is not `Send` only because the
// bindings do not mark it so. Garim calls methods on a request only on the
// setup queue, before `submitRequest`; after that it is only retained and
// released, which is atomic for an `NSObject`. Every `InFlight` is reached
// through `Shared::in_flight`'s mutex. `Retained<Delegate>` is `Send` by
// its ivars.
unsafe impl Send for InFlight {}

impl InFlight {
    pub(super) fn new(
        id: u64,
        request: Option<Retained<OSSystemExtensionRequest>>,
        delegate: Retained<Delegate>,
    ) -> InFlight {
        InFlight {
            id,
            _request: request,
            _delegate: delegate,
        }
    }
}

impl Driver {
    /// The product's driver: the system's requests, the product's bounds and
    /// the real bundle check. Queues the launch step and returns at once.
    pub(crate) fn system() -> Driver {
        Driver::new_with(Box::new(Apple), Bounds::PRODUCT, here, true)
    }

    /// The product's driver for a start without a window that a camera
    /// reader caused (ADR-0012 items 2 and 6): it reads as `system` does
    /// and never submits an activation at launch; a press still does.
    pub(crate) fn reading_only() -> Driver {
        Driver::new_with(Box::new(Apple), Bounds::PRODUCT, here, false)
    }

    /// Tests pass a fake `System`, their own bounds and a function that
    /// gives what the shell finds at start. The bundle check and the read
    /// of the bundled versions run on the queue, not the caller's thread.
    #[cfg(test)]
    pub(super) fn new(system: Box<dyn System>, bounds: Bounds, here: fn() -> Here) -> Driver {
        Driver::new_with(system, bounds, here, true)
    }

    /// `window_start`: false for a start without a window, whose launch
    /// only reads (`launch_decision`).
    pub(super) fn new_with(
        system: Box<dyn System>,
        bounds: Bounds,
        here: fn() -> Here,
        window_start: bool,
    ) -> Driver {
        Driver::with_schedule(system, bounds, here, window_start, dispatch_after)
    }

    fn with_schedule(
        system: Box<dyn System>,
        bounds: Bounds,
        here: fn() -> Here,
        window_start: bool,
        schedule: Schedule,
    ) -> Driver {
        let shared = Arc::new(Shared {
            queue: DispatchQueue::new("me.netwalk.garim.vcam.setup", None),
            system,
            bounds,
            schedule,
            machine: Mutex::new(Machine::new(bounds, window_start)),
            in_flight: Mutex::new(Vec::new()),
            word: AtomicU32::new(pack(Machine::new(bounds, window_start).snapshot())),
            asked: AtomicU32::new(0),
            refreshes: AtomicU64::new(0),
            served: AtomicU64::new(0),
            check_failed: AtomicBool::new(false),
            covering: Mutex::new(Covering::default()),
            broken: AtomicBool::new(false),
            busy_since: AtomicU64::new(0),
            clock_opened: AtomicBool::new(false),
            wake: Mutex::new(None),
            ended: Mutex::new(false),
            ended_changed: Condvar::new(),
            made: Instant::now(),
            observation: Mutex::new(None),
            #[cfg(test)]
            seen: Mutex::new(Vec::new()),
        });
        let start = Arc::clone(&shared);
        // Queued before the driver is returned, so `Start` is the queue's
        // first block and every `Refresh` is stepped after it: a `Refresh`
        // before `Start` exists only in the machine's own tests. That order
        // matters for `Effect::NothingToRead`, which serves tickets at once
        // with nothing read: stepped before `Start` in an installed bundle,
        // it would say "nothing to read here" where a read is to come.
        shared.queue.exec_async(move || {
            // Outside `handle`'s guard, and a dispatch block may not unwind:
            // a check that panics counts as "not installed", so nothing is
            // submitted and the launch step ends at once.
            let here = catch_unwind(here).unwrap_or_else(|_| {
                tracing::error!("the setup driver's bundle check panicked");
                start.check_failed.store(true, Ordering::Release);
                Here {
                    installed: false,
                    ours: None,
                }
            });
            start.handle(Event::Start(here));
        });
        Driver { shared }
    }

    pub(crate) fn state(&self) -> DriverSetup {
        unpack(self.shared.word.load(Ordering::Acquire)).state
    }

    pub(crate) fn camera_listed(&self) -> Option<bool> {
        unpack(self.shared.word.load(Ordering::Acquire)).listed
    }

    /// The last publication, with "may open" also true when the driver is
    /// broken after its launch step has ended, or the clock says it cannot
    /// answer: the launch step's limit
    /// passed without the step's own end, or one step has run longer than
    /// that limit. A clock exit is noticed only here, so it wakes nobody;
    /// once seen it is kept, so "may open" never goes back.
    ///
    /// "Requests at rest" is also false while a call of `request` has not
    /// been stepped (`asked`). The count is loaded before the word, and no
    /// other order is right: the count is lowered only after that call's
    /// step has published, so a count of zero read here was either lowered
    /// already, and the word loaded after it is at least that publication
    /// (false if the step submitted), or not raised yet, and then the call
    /// came after this snapshot began, which is a true answer for this
    /// moment. Loaded the other way round, a reader could take a word from
    /// before the step and a count from after it, and say "at rest" with
    /// the request at the system.
    ///
    /// The served ticket is loaded after the count and before the word, the
    /// reverse of the writer's order: `publish` stores a publication's word
    /// and only then its served ticket. So a served ticket read here was
    /// stored after its word, and the word loaded after it is that
    /// publication's or a later one: a snapshot that shows a ticket served
    /// never carries facts from before the read that served it. Loaded
    /// after the word, it could pair a word from before that read with a
    /// ticket from after it.
    pub(crate) fn snapshot(&self) -> SetupSnapshot {
        let shared = &self.shared;
        let asked = shared.asked.load(Ordering::Acquire);
        let served = shared.served.load(Ordering::Acquire);
        let mut snapshot = unpack(shared.word.load(Ordering::Acquire));
        snapshot.refresh_served = RefreshTicket::new(served);
        if !snapshot.may_open {
            if !shared.clock_opened.load(Ordering::Acquire) && shared.clock_exit() {
                shared.clock_opened.fetch_or(true, Ordering::AcqRel);
            }
            snapshot.may_open =
                shared.broken_after_launch() || shared.clock_opened.load(Ordering::Acquire);
        }
        snapshot.requests_at_rest &= asked == 0;
        snapshot
    }

    pub(crate) fn request(&self) {
        let shared = Arc::clone(&self.shared);
        // Raised before the block is queued, so the block that lowers it
        // runs after the raise, and from this call's return on no snapshot
        // says "at rest" until the step has published.
        self.shared.asked.fetch_add(1, Ordering::AcqRel);
        self.shared.queue.exec_async(move || {
            shared.handle(Event::Request);
            shared.request_stepped();
        });
    }

    /// The user asked to see Garim's window. Called by the public handle at
    /// the user's own acts only; a window shown unasked does not call it.
    pub(crate) fn user_opened_window(&self) {
        self.shared.post(Event::UserOpened);
    }

    pub(crate) fn refresh(&self) -> RefreshTicket {
        // Raised before the block is queued, so the read that block submits
        // (or the one after the read it meets) loads a count that covers it.
        let ticket = self.shared.refreshes.fetch_add(1, Ordering::AcqRel) + 1;
        self.shared.post(Event::Refresh);
        RefreshTicket::new(ticket)
    }

    pub(crate) fn set_wake(&self, wake: Wake) {
        *lock(&self.shared.wake) = Some(wake);
    }

    /// Whether the launch step has ended by its own flag, or the
    /// launch-step limit (`bounds.wait`) has passed since the driver was
    /// made. The second keeps a step whose queue is held up (a blocking
    /// system call; its own bounds are timers on that queue) from holding
    /// the camera system back for ever. A short lock and one clock read.
    pub(crate) fn launch_step_ended(&self) -> bool {
        *lock(&self.shared.ended) || self.shared.made.elapsed() >= self.shared.bounds.wait
    }

    /// Waits for the step's own flag, at most for what is left of the
    /// launch-step limit since the driver was made. Returns the flag: whether
    /// the step itself ended, not whether the limit passed.
    pub(crate) fn wait_launch_step(&self) -> bool {
        let shared = &self.shared;
        let left = shared.bounds.wait.saturating_sub(shared.made.elapsed());
        let ended = lock(&shared.ended);
        let (ended, _) = shared
            .ended_changed
            .wait_timeout_while(ended, left, |ended| !*ended)
            .unwrap_or_else(PoisonError::into_inner);
        *ended
    }

    /// Takes "camera listed" from the watch after each of its looks. The
    /// hook holds the driver weakly and only queues the fact.
    /// `listed_stays` relies on one watch followed once: its looks run one
    /// at a time and each is reported at its end, so of two listed looks
    /// taken in after a read answered the second began after it; two
    /// watches' looks interleave, and every hook-up replays a look that may
    /// have been made before the read.
    pub(crate) fn follow(&self, watch: &Supervisor) {
        let weak = Arc::downgrade(&self.shared);
        watch.on_look(Box::new(move |present| {
            if let Some(shared) = weak.upgrade() {
                shared.post(Event::Listed(present));
            }
        }));
    }
}

impl Shared {
    /// Steps `event` in a block of its own on `queue`.
    fn post(self: &Arc<Shared>, event: Event) {
        let shared = Arc::clone(self);
        self.queue.exec_async(move || shared.handle(event));
    }

    /// Runs on `queue` only. Steps `event` and every event its effects
    /// raise at once, then publishes the snapshot; no lock is held while the
    /// effects run or the wake is called.
    fn handle(self: &Arc<Shared>, event: Event) {
        self.busy_since
            .store(self.nanos().max(1), Ordering::Release);
        autoreleasepool(|_| {
            // A dispatch block may not unwind (dispatch2 runs it through an
            // `extern "C"` function), and the wake, a `System` or the
            // machine could panic. After a caught panic the driver is
            // broken: the word keeps its last stored facts, with "may open"
            // set once the launch step has ended and "listed stays" and
            // "requests at rest" cleared for the rest of the process; the
            // machine keeps whatever the step left (its lock is taken
            // through the poison), and the effects not yet carried out are
            // dropped. A launch step that panicked is not ended here, since
            // the system's answer may still be to come: the launch-step
            // limit ends it for `Driver::launch_step_ended` and opens the
            // gate (`clock_exit`), and the guide's value stays as it was.
            if catch_unwind(AssertUnwindSafe(|| self.handle_unguarded(event))).is_err() {
                tracing::error!("the setup driver's step panicked");
                self.broken.store(true, Ordering::Release);
                // The wake may panic again; it runs no machine code.
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    // A broken driver cannot say the listed camera stays,
                    // nor what of its requests is still in flight.
                    let masked = LISTED_STAYS | REQUESTS_AT_REST;
                    let before = self.word.fetch_and(!masked, Ordering::AcqRel);
                    let mut changed = before & masked != 0;
                    if self.broken_after_launch() {
                        let before = self.word.fetch_or(MAY_OPEN, Ordering::AcqRel);
                        changed |= before & MAY_OPEN == 0;
                    }
                    if changed {
                        self.call_wake();
                    }
                }));
            }
        });
        self.busy_since.store(0, Ordering::Release);
    }

    /// Runs on `queue`, after the step of a `request` call has published.
    /// The count is lowered only here, so an `Event::Request` stepped any
    /// other way lowers nothing. If nothing is asked any more and the word
    /// says "at rest", a reader may have seen `false` by the count alone: it
    /// is woken. `handle` never unwinds, so every raise is lowered once the
    /// queue reaches its block. A dispatch block may not unwind, and the
    /// wake is the app's code; its panic does not break the driver (see
    /// `broken`).
    fn request_stepped(&self) {
        if self.asked.fetch_sub(1, Ordering::AcqRel) == 1
            && self.word.load(Ordering::Acquire) & REQUESTS_AT_REST != 0
            && catch_unwind(AssertUnwindSafe(|| self.call_wake())).is_err()
        {
            tracing::error!("the wake after a stepped request panicked");
        }
    }

    /// A step panicked and the launch step has ended by its own flag: only
    /// then does "broken" open the gate. During the launch step the
    /// system's answer may still come, so a panic then waits for the
    /// step's end or for the launch-step limit (`clock_exit`), as any
    /// stuck launch does. Both facts only ever turn true, so this never
    /// goes back.
    fn broken_after_launch(&self) -> bool {
        self.broken.load(Ordering::Acquire) && *lock(&self.ended)
    }

    /// Nanoseconds since the driver was made.
    fn nanos(&self) -> u64 {
        u64::try_from(self.made.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    /// The driver cannot answer, by the clock: the launch step's limit has
    /// passed without the step's own end, or the running `handle` began
    /// longer than that limit ago.
    fn clock_exit(&self) -> bool {
        let limit = u64::try_from(self.bounds.wait.as_nanos()).unwrap_or(u64::MAX);
        let busy = self.busy_since.load(Ordering::Acquire);
        (busy != 0 && self.nanos().saturating_sub(busy) >= limit)
            || (self.made.elapsed() >= self.bounds.wait && !*lock(&self.ended))
    }

    fn handle_unguarded(self: &Arc<Shared>, event: Event) {
        #[cfg(test)]
        lock(&self.seen).push(event.clone());
        let mut pending = VecDeque::from([event]);
        let mut snapshot = None;
        while let Some(event) = pending.pop_front() {
            let effects = {
                let mut machine = lock(&self.machine);
                let effects = machine.step(event);
                snapshot = Some(machine.snapshot());
                effects
            };
            for effect in effects {
                self.carry_out(effect, &mut pending);
            }
        }
        if let Some(snapshot) = snapshot {
            self.publish(snapshot);
        }
    }

    fn carry_out(self: &Arc<Shared>, effect: Effect, pending: &mut VecDeque<Event>) {
        match effect {
            Effect::SubmitRead(id) | Effect::SubmitActivation(id) => {
                let kind = if matches!(effect, Effect::SubmitRead(_)) {
                    Kind::Read
                } else {
                    Kind::Activation
                };
                if kind == Kind::Read {
                    self.cover(id);
                }
                let reply = Reply::new(Arc::downgrade(self), id, kind);
                let submitted = match kind {
                    Kind::Read => self.system.submit_read(&self.queue, reply),
                    Kind::Activation => self.system.submit_activation(&self.queue, reply),
                };
                match submitted {
                    Some(in_flight) => lock(&self.in_flight).push(in_flight),
                    None => pending.push_back(Event::NotSubmitted { id }),
                }
            }
            Effect::Release(id) => {
                {
                    // An activation's release matches no entry.
                    let mut covering = lock(&self.covering);
                    if let Some((read, tickets)) = covering.read
                        && read == id
                    {
                        covering.read = None;
                        covering.due = covering.due.max(tickets);
                    }
                }
                // Dropped after the lock is released.
                let released = {
                    let mut in_flight = lock(&self.in_flight);
                    let at = in_flight.iter().position(|f| f.id == id);
                    at.map(|at| in_flight.swap_remove(at))
                };
                drop(released);
            }
            Effect::After(timer, delay) => {
                let weak = Arc::downgrade(self);
                let fire = Box::new(move || {
                    if let Some(shared) = weak.upgrade() {
                        shared.handle(Event::Timer(timer));
                    }
                });
                if !(self.schedule)(&self.queue, delay, fire) {
                    // A bound that cannot be scheduled ends at once, not never.
                    tracing::warn!("a setup timer could not be scheduled");
                    pending.push_back(Event::Timer(timer));
                }
            }
            Effect::LaunchEnded => {
                *lock(&self.ended) = true;
                self.ended_changed.notify_all();
            }
            Effect::Observe => {
                let weak = Arc::downgrade(self);
                let tell: Tell = Box::new(move || {
                    if let Some(shared) = weak.upgrade() {
                        shared.post(Event::Observed);
                    }
                });
                let observation = self.system.observe(&self.queue, tell);
                *lock(&self.observation) = observation;
            }
            Effect::NothingToRead => {
                let tickets = self.refreshes.load(Ordering::Acquire);
                let mut covering = lock(&self.covering);
                covering.due = covering.due.max(tickets);
            }
            // No event comes back, so the launch step and its limit are
            // not touched.
            Effect::EnsureStartAgent => self.system.ensure_start_agent(),
        }
    }

    /// Records that read `id` serves the tickets issued so far. Called
    /// BEFORE the read is handed to the system, whatever the system then
    /// answers: a ticket raised before this load was raised before the read
    /// went out, so the read was submitted after that call; one raised
    /// after it is not covered. A read the system does not take is
    /// released in the same `handle` and must find its entry. The lock is
    /// not held across the system call. An entry left by a `System` that
    /// panics in its submit is harmless: the driver is then broken and
    /// `served` is never written again.
    fn cover(&self, id: u64) {
        let tickets = self.refreshes.load(Ordering::Acquire);
        lock(&self.covering).read = Some((id, tickets));
    }

    /// Stores the word, then the served ticket (`Driver::snapshot` loads
    /// them the other way round), and wakes once if either changed.
    fn publish(&self, mut snapshot: SetupSnapshot) {
        // A bundle check that panicked leaves the extension's state unknown.
        if self.check_failed.load(Ordering::Acquire) && snapshot.last_read == LastRead::NothingRead
        {
            snapshot.last_read = LastRead::Failed;
        }
        let mut word = pack(snapshot);
        if self.broken_after_launch() {
            word |= MAY_OPEN;
        }
        // From a caught panic on, during the launch step too: the machine
        // keeps whatever the panicking step left, so neither of these two
        // facts is trusted for the rest of the process.
        let broken = self.broken.load(Ordering::Acquire);
        if broken {
            word &= !(LISTED_STAYS | REQUESTS_AT_REST);
        }
        let mut changed = self.word.swap(word, Ordering::AcqRel) != word;
        // After a panic the shell cannot say what a later step of the
        // machine means, so no ticket is served any more: a caller's bound
        // runs out, which is the rule for a broken driver.
        if !broken {
            let due = lock(&self.covering).due;
            changed |= self.served.swap(due, Ordering::AcqRel) != due;
        }
        if changed {
            self.call_wake();
        }
    }

    /// Called with no lock held.
    fn call_wake(&self) {
        let wake = lock(&self.wake).clone();
        if let Some(wake) = wake {
            wake();
        }
    }
}

fn encode(value: DriverSetup) -> u8 {
    match value {
        DriverSetup::NotApplicable => 0,
        DriverSetup::Unknown => 1,
        DriverSetup::NotRequested => 2,
        DriverSetup::AwaitingApproval => 3,
        DriverSetup::Approved => 4,
        DriverSetup::ApprovedNotVisible => 5,
        DriverSetup::AfterRestart => 6,
        DriverSetup::Failed(SetupFailure::NotInstalledBundle) => 7,
        DriverSetup::Failed(SetupFailure::BlockedByPolicy) => 8,
        DriverSetup::Failed(SetupFailure::InvalidBundle) => 9,
        DriverSetup::Failed(SetupFailure::Other) => 10,
        DriverSetup::Failed(SetupFailure::StateUnreadable) => 11,
        DriverSetup::Finding => 12,
    }
}

fn decode(value: u8) -> DriverSetup {
    match value {
        0 => DriverSetup::NotApplicable,
        2 => DriverSetup::NotRequested,
        3 => DriverSetup::AwaitingApproval,
        4 => DriverSetup::Approved,
        5 => DriverSetup::ApprovedNotVisible,
        6 => DriverSetup::AfterRestart,
        7 => DriverSetup::Failed(SetupFailure::NotInstalledBundle),
        8 => DriverSetup::Failed(SetupFailure::BlockedByPolicy),
        9 => DriverSetup::Failed(SetupFailure::InvalidBundle),
        10 => DriverSetup::Failed(SetupFailure::Other),
        11 => DriverSetup::Failed(SetupFailure::StateUnreadable),
        12 => DriverSetup::Finding,
        _ => DriverSetup::Unknown,
    }
}

fn encode_listed(listed: Option<bool>) -> u8 {
    match listed {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    }
}

fn decode_listed(listed: u8) -> Option<bool> {
    match listed {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// The word's bits: 0-7 the state, 8-9 "listed", 10 "in place", 11 "may
/// open", 12 "replacing", 13 "listed stays", 14 "requests at rest", 15-16
/// the last read (`READ_ANSWERED`, `READ_FAILED`). The served ticket is not
/// in the word: a 64-bit count beside it needs no width and no wrap rule.
const IN_PLACE: u32 = 1 << 10;
const MAY_OPEN: u32 = 1 << 11;
const REPLACING: u32 = 1 << 12;
const LISTED_STAYS: u32 = 1 << 13;
const REQUESTS_AT_REST: u32 = 1 << 14;
const READ_ANSWERED: u32 = 1 << 15;
const READ_FAILED: u32 = 1 << 16;

fn encode_last_read(last_read: LastRead) -> u32 {
    match last_read {
        LastRead::NothingRead => 0,
        LastRead::Answered => READ_ANSWERED,
        LastRead::Failed => READ_FAILED,
    }
}

/// Both bits set is no value `pack` writes; it reads as `Failed`, the
/// outcome on which a caller begins nothing.
fn decode_last_read(word: u32) -> LastRead {
    match (word & READ_ANSWERED != 0, word & READ_FAILED != 0) {
        (false, false) => LastRead::NothingRead,
        (true, false) => LastRead::Answered,
        (_, true) => LastRead::Failed,
    }
}

fn pack(snapshot: SetupSnapshot) -> u32 {
    let mut word =
        u32::from(encode(snapshot.state)) | u32::from(encode_listed(snapshot.listed)) << 8;
    if snapshot.in_place {
        word |= IN_PLACE;
    }
    if snapshot.may_open {
        word |= MAY_OPEN;
    }
    if snapshot.replacing {
        word |= REPLACING;
    }
    if snapshot.listed_stays {
        word |= LISTED_STAYS;
    }
    if snapshot.requests_at_rest {
        word |= REQUESTS_AT_REST;
    }
    word | encode_last_read(snapshot.last_read)
}

fn unpack(word: u32) -> SetupSnapshot {
    let [state, listed, ..] = word.to_le_bytes();
    SetupSnapshot {
        state: decode(state),
        listed: decode_listed(listed & 0b11),
        in_place: word & IN_PLACE != 0,
        may_open: word & MAY_OPEN != 0,
        replacing: word & REPLACING != 0,
        listed_stays: word & LISTED_STAYS != 0,
        requests_at_rest: word & REQUESTS_AT_REST != 0,
        // Filled by `Driver::snapshot` from the value beside the word.
        refresh_served: RefreshTicket::new(0),
        last_read: decode_last_read(word),
    }
}

// --- the system -------------------------------------------------------------

/// The product's [`System`]: System Extensions' requests on the setup queue.
/// No test constructs it.
struct Apple;

impl System for Apple {
    fn submit_read(&self, queue: &DispatchQueue, reply: Reply) -> Option<InFlight> {
        let identifier = NSString::from_str(EXTENSION_ID);
        // SAFETY: the identifier is a valid `NSString`; the queue is the
        // setup queue, which `Shared` retains for longer than any request.
        let request = unsafe {
            OSSystemExtensionRequest::propertiesRequestForExtension_queue(&identifier, queue)
        };
        Some(submit(request, reply))
    }

    fn submit_activation(&self, queue: &DispatchQueue, reply: Reply) -> Option<InFlight> {
        let identifier = NSString::from_str(EXTENSION_ID);
        // SAFETY: as for the read: a valid identifier, and the setup queue,
        // retained by `Shared` for longer than any request.
        let request = unsafe {
            OSSystemExtensionRequest::activationRequestForExtension_queue(&identifier, queue)
        };
        Some(submit(request, reply))
    }

    /// The workspace observer of macOS 15.1 and later. Mozilla VPN registers
    /// the same observer on 15.1 and later and only warns when that fails
    /// (`macosextensioncontroller.mm` lines 41-48 at de078a96): no notice is
    /// a lost hint, not a fault, since the reads go on as before.
    fn observe(&self, _queue: &DispatchQueue, tell: Tell) -> Option<Observation> {
        // Checked before the observer class or the workspace class is first
        // touched: objc2 resolves both at run time, and the workspace and
        // its observer protocol exist only from macOS 15.1 on.
        if !objc2::available!(macos = 15.1) {
            tracing::info!("the system offers no notice of extension changes here");
            return None;
        }
        let observer = Observer::new(tell);
        // SAFETY: `sharedWorkspace` has no precondition, and the class
        // exists on this system (checked above). The host carries the
        // system-extension entitlement the header asks for.
        let workspace = unsafe { OSSystemExtensionsWorkspace::sharedWorkspace() };
        // SAFETY: the observer implements the protocol with the header's
        // types (the coercions below its class), and the returned
        // `Observation` retains it for the driver's life.
        match unsafe { workspace.addObserver_error(ProtocolObject::from_ref(&*observer)) } {
            Ok(()) => Some(Observation::new(Some(observer))),
            Err(error) => {
                tracing::warn!(
                    code = error.code(),
                    "the notice of extension changes could not be registered"
                );
                None
            }
        }
    }

    fn ensure_start_agent(&self) {
        super::start_agent::ensure_elsewhere();
    }
}

/// Sets `request`'s delegate and submits it. Runs on the setup queue, inside
/// `handle`'s autorelease pool; the delegate's methods run on that same
/// serial queue, so none can run before the `InFlight` is stored.
fn submit(request: Retained<OSSystemExtensionRequest>, reply: Reply) -> InFlight {
    let id = reply.id;
    let delegate = Delegate::new(reply);
    // SAFETY: the property is weak; the delegate is retained by the
    // returned `InFlight` until the machine releases its id, and after that
    // the system finds the weak delegate nil and delivers nothing.
    unsafe { request.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    // SAFETY: `sharedManager` has no precondition.
    let manager = unsafe { OSSystemExtensionManager::sharedManager() };
    // SAFETY: the request is fully configured, and its delegate is set and
    // retained.
    unsafe { manager.submitRequest(&request) };
    InFlight::new(id, Some(request), delegate)
}

// --- the delegate -----------------------------------------------------------

define_class!(
    // SAFETY: `NSObject` has no subclassing requirement; the class adds no
    // `Drop`; its ivar (`Reply`: a `Weak<Shared>`, a `u64`, a `Kind` and an
    // `AtomicBool`) is `Send + Sync`, so the class and `Retained<Delegate>`
    // are too.
    #[unsafe(super(NSObject))]
    #[thread_kind = AllocAnyThread]
    #[name = "GarimSetupRequestDelegate"]
    #[ivars = Reply]
    pub(super) struct Delegate;

    // SAFETY: `NSObjectProtocol` has no requirement beyond `NSObject`'s.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the five methods of `OSSystemExtensionRequest.h`, with the
    // Rust types of the crate's `OSSystemExtensionRequestDelegate` trait
    // (objc2-system-extensions 0.3.2, generated from that header).
    // `define_class!` does not compare them (objc2 0.6.5,
    // `__macro_helpers/define_class.rs:376-380`); the
    // coercions below the class make the compiler do it.
    unsafe impl OSSystemExtensionRequestDelegate for Delegate {
        #[unsafe(method(request:actionForReplacingExtension:withExtension:))]
        fn replacing(
            &self,
            _request: &OSSystemExtensionRequest,
            existing: &OSSystemExtensionProperties,
            ext: &OSSystemExtensionProperties,
        ) -> OSSystemExtensionReplacementAction {
            guarded(OSSystemExtensionReplacementAction::Replace, || {
                self.replacement(existing, ext)
            })
        }

        #[unsafe(method(requestNeedsUserApproval:))]
        fn needs_approval(&self, _request: &OSSystemExtensionRequest) {
            guarded((), || {
                let id = self.ivars().id;
                self.tell(Kind::Activation, Event::NeedsApproval { id });
            });
        }

        #[unsafe(method(request:didFinishWithResult:))]
        fn finished(
            &self,
            _request: &OSSystemExtensionRequest,
            result: OSSystemExtensionRequestResult,
        ) {
            guarded((), || {
                let result = match result {
                    OSSystemExtensionRequestResult::Completed => Finish::Completed,
                    OSSystemExtensionRequestResult::WillCompleteAfterReboot => Finish::AfterReboot,
                    other => Finish::Unknown(other.0),
                };
                let id = self.ivars().id;
                self.tell(Kind::Activation, Event::Finished { id, result });
            });
        }

        #[unsafe(method(request:didFailWithError:))]
        fn failed(&self, _request: &OSSystemExtensionRequest, error: &NSError) {
            guarded((), || {
                let reply = self.ivars();
                // SAFETY: the extern static is set when the framework loads,
                // and the framework is linked.
                let domain = unsafe { OSSystemExtensionErrorDomain };
                let fact = Event::Failed {
                    id: reply.id,
                    code: error.code(),
                    sysext_domain: error.domain().isEqualToString(domain),
                    cancelled_by_us: reply.cancelled.load(Ordering::Acquire),
                };
                self.post(fact);
            });
        }

        #[unsafe(method(request:foundProperties:))]
        fn found(
            &self,
            _request: &OSSystemExtensionRequest,
            properties: &NSArray<OSSystemExtensionProperties>,
        ) {
            guarded((), || {
                let entries = properties.iter().map(|p| entry_of(&p)).collect();
                let id = self.ivars().id;
                self.tell(Kind::Read, Event::Found { id, entries });
            });
        }
    }
);

/// The delegate's and the observer's methods' Rust types, each coerced to
/// the type of the crate's trait method it stands for: a method whose types
/// drift from the header's does not compile.
// `define_class!` emits each method as an `extern "C-unwind"` function
// that also takes the selector; the trait's are Rust functions without it.
// These helpers line both up argument by argument, so each method's types
// must equal the trait method's for the crate to compile.
const fn same_1<T, A>(_: extern "C-unwind" fn(&T, Sel, A), _: unsafe fn(&T, A)) {}
const fn same_2<T, A, B>(_: extern "C-unwind" fn(&T, Sel, A, B), _: unsafe fn(&T, A, B)) {}
const fn same_3<T, A, B, C, R>(
    _: extern "C-unwind" fn(&T, Sel, A, B, C) -> R,
    _: unsafe fn(&T, A, B, C) -> R,
) {
}

const _: () = {
    same_3(
        Delegate::replacing,
        <Delegate as OSSystemExtensionRequestDelegate>::request_actionForReplacingExtension_withExtension,
    );
    same_1(
        Delegate::needs_approval,
        <Delegate as OSSystemExtensionRequestDelegate>::requestNeedsUserApproval,
    );
    same_2(
        Delegate::finished,
        <Delegate as OSSystemExtensionRequestDelegate>::request_didFinishWithResult,
    );
    same_2(
        Delegate::failed,
        <Delegate as OSSystemExtensionRequestDelegate>::request_didFailWithError,
    );
    same_2(
        Delegate::found,
        <Delegate as OSSystemExtensionRequestDelegate>::request_foundProperties,
    );
};

impl Delegate {
    pub(super) fn new(reply: Reply) -> Retained<Delegate> {
        let allocated = Delegate::alloc().set_ivars(reply);
        // SAFETY: the ivars are set before `NSObject`'s designated
        // initialiser runs, which `define_class!` requires.
        unsafe { msg_send![super(allocated), init] }
    }

    /// The replacement callback must answer now: it reads the four version
    /// strings, lets `judge_replacement` decide, marks our own cancel before
    /// answering, and only queues the fact.
    fn replacement(
        &self,
        existing: &OSSystemExtensionProperties,
        new: &OSSystemExtensionProperties,
    ) -> OSSystemExtensionReplacementAction {
        let reply = self.ivars();
        // SAFETY: the objects come from the system for the duration of the
        // callback and are read only inside it.
        let versions = unsafe {
            [
                existing.bundleVersion().to_string(),
                existing.bundleShortVersion().to_string(),
                new.bundleVersion().to_string(),
                new.bundleShortVersion().to_string(),
            ]
        };
        let [existing_version, existing_short, new_version, new_short] = &versions;
        let judged = judge_replacement(
            reply.kind,
            reply.id,
            (existing_version, existing_short),
            (new_version, new_short),
        );
        if judged.mark_cancelled {
            reply.cancelled.store(true, Ordering::Release);
        }
        if let Some(fact) = judged.fact {
            self.post(fact);
        }
        match judged.action {
            Replacement::Replace => OSSystemExtensionReplacementAction::Replace,
            Replacement::Cancel => OSSystemExtensionReplacementAction::Cancel,
        }
    }

    /// Queues `fact` when it can belong to this delegate's request.
    fn tell(&self, kind: Kind, fact: Event) {
        if self.ivars().kind == kind {
            self.post(fact);
        } else {
            tracing::debug!("a fact that cannot belong to its request was dropped");
        }
    }

    /// Queues `fact` in a block of its own: no delegate method steps the
    /// machine inline, so no request is submitted inside another's callback.
    fn post(&self, fact: Event) {
        if let Some(shared) = self.ivars().shared.upgrade() {
            shared.post(fact);
        }
    }
}

// --- the observer -----------------------------------------------------------

define_class!(
    // SAFETY: `NSObject` has no subclassing requirement; the class adds no
    // `Drop`; its ivar (`Tell`, a `Send + Sync` closure) makes the class and
    // `Retained<Observer>` `Send + Sync`, which the system's calls on any
    // thread need.
    #[unsafe(super(NSObject))]
    #[thread_kind = AllocAnyThread]
    #[name = "GarimSetupExtensionObserver"]
    #[ivars = Tell]
    pub(super) struct Observer;

    // SAFETY: `NSObjectProtocol` has no requirement beyond `NSObject`'s.
    unsafe impl NSObjectProtocol for Observer {}

    // SAFETY: the three methods of `OSSystemExtensionsWorkspace.h`, with the
    // Rust types of the crate's `OSSystemExtensionsWorkspaceObserver` trait
    // (objc2-system-extensions 0.3.2); the coercions below the class check
    // them, as the delegate's are checked.
    unsafe impl OSSystemExtensionsWorkspaceObserver for Observer {
        #[unsafe(method(systemExtensionWillBecomeEnabled:))]
        fn will_become_enabled(&self, info: &OSSystemExtensionInfo) {
            self.noticed(info);
        }

        #[unsafe(method(systemExtensionWillBecomeDisabled:))]
        fn will_become_disabled(&self, info: &OSSystemExtensionInfo) {
            self.noticed(info);
        }

        #[unsafe(method(systemExtensionWillBecomeInactive:))]
        fn will_become_inactive(&self, info: &OSSystemExtensionInfo) {
            self.noticed(info);
        }
    }
);

const _: () = {
    same_1(
        Observer::will_become_enabled,
        <Observer as OSSystemExtensionsWorkspaceObserver>::systemExtensionWillBecomeEnabled,
    );
    same_1(
        Observer::will_become_disabled,
        <Observer as OSSystemExtensionsWorkspaceObserver>::systemExtensionWillBecomeDisabled,
    );
    same_1(
        Observer::will_become_inactive,
        <Observer as OSSystemExtensionsWorkspaceObserver>::systemExtensionWillBecomeInactive,
    );
};

impl Observer {
    fn new(tell: Tell) -> Retained<Observer> {
        let allocated = Observer::alloc().set_ivars(tell);
        // SAFETY: the ivars are set before `NSObject`'s designated
        // initialiser runs, which `define_class!` requires.
        unsafe { msg_send![super(allocated), init] }
    }

    /// Tells the driver of a notice about Garim's extension; others (the
    /// workspace reports every extension of the app's team) are dropped.
    /// `tell` only queues: the machine is never stepped here.
    fn noticed(&self, info: &OSSystemExtensionInfo) {
        guarded((), || {
            // SAFETY: the object comes from the system for the duration of
            // the callback and is read only inside it.
            let identifier = unsafe { info.bundleIdentifier() };
            if identifier.to_string() == EXTENSION_ID {
                (self.ivars())();
            }
        });
    }
}

/// Runs a delegate body inside an autorelease pool, and stops a panic at the
/// Objective-C boundary: it is logged with fixed text, and `fallback` is
/// answered.
fn guarded<R>(fallback: R, body: impl FnOnce() -> R) -> R {
    autoreleasepool(|_| {
        catch_unwind(AssertUnwindSafe(body)).unwrap_or_else(|_| {
            tracing::error!("a setup delegate method panicked");
            fallback
        })
    })
}

/// One entry of a read. The version strings are sent for by selector, not
/// through the bindings' getters: those declare them non-null and panic on
/// a nil, which would lose the whole read; a nil here is an unknown pair.
fn entry_of(properties: &OSSystemExtensionProperties) -> Entry {
    // SAFETY: the object comes from the system for the duration of the
    // callback and is read only inside it; `bundleVersion` and
    // `bundleShortVersion` take no argument and return an `NSString` or
    // nil, which `Option<Retained<NSString>>` receives.
    unsafe {
        let bundle: Option<Retained<NSString>> = msg_send![properties, bundleVersion];
        let short: Option<Retained<NSString>> = msg_send![properties, bundleShortVersion];
        Entry {
            enabled: properties.isEnabled(),
            awaiting: properties.isAwaitingUserApproval(),
            uninstalling: properties.isUninstalling(),
            versions: version_pair(bundle.map(|s| s.to_string()), short.map(|s| s.to_string())),
        }
    }
}
