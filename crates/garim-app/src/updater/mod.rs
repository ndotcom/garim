// SPDX-License-Identifier: GPL-3.0-or-later
//! The update check (ADR-0026, ADR-0029): one signed file asked for when
//! the user presses a button, or when the window's schedule says the day's
//! check is due, and nothing else. The newer version's file is downloaded
//! only on the user's press of 지금 설치 ([`download_update`], on a thread
//! the window starts), and installed only by that press, or by Garim going
//! on from the download that press started while its window is the one in
//! use (the `install` module's machine, with its jobs run by `run_job` on
//! one worker the window starts). Nothing installs by itself yet.
//!
//! Invariant: nothing here connects unless [`UpdateHandle::check`] is
//! called with a trigger [`may_check`] allows, and only after the key list
//! holds keys. A press always may; the schedule only where the system
//! offers the automatic check, while the user's setting is on and this
//! copy may check unasked ([`Unasked`]: on macOS the check at start has
//! passed). Nothing about a check is written anywhere;
//! the last verified answer (its version, its date and the signed macOS
//! file's name, size and hash) is kept in memory for the run only. A
//! check sends one GET of a fixed address (no version, no id), the same
//! for a press and the schedule, and follows
//! redirects only to GitHub's hosts; the file is verified with a
//! compiled-in minisign key before anything of it is parsed. The module
//! reaches nothing of the camera, frames or landmarks; what a check logs is
//! its outcome or a [`FailureKind`], never an address, a body or a
//! server's words. The client, the TLS provider and the certificate
//! verifier are built on the check's own thread, never at start-up.

use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use minisign_verify::PublicKey;
use ureq::http::Uri;

/// The pressed install (ADR-0029): the window wires the machine, its seam
/// and the jobs through these names only; the file work stays behind
/// `run_job`. `Asked` is renamed on the way out: `Asked` here is the
/// check's.
pub(crate) use conditions::{Asked as InstallAsked, Blocked, Snapshot, standing};
/// What 버전 shows of a found version's install and what of the run decides
/// it; the window reads the conditions through these names only.
pub(crate) use conditions::{Extension, Fetched, RunFacts, extension_decides};
pub(crate) use conditions::{Host, Place, shown as state_shown};
/// The Windows Setup thread's work on the downloaded file: the window
/// reaches it through this name only.
pub(crate) use download::setup_job;
/// The pressed download of the found version's file (ADR-0029); the window
/// reaches the download through these names only.
pub(crate) use download::{DownloadError, Stop, UpdateFile, download_update, update_file};
#[cfg(test)]
pub(crate) use install::Prepared;
pub(crate) use install::{AfterEnd, OverFacts, ended_shown, install_over};
pub(crate) use install::{Ended, Inputs, Install, Job, NotBegun, Outcome, Zip};
pub(crate) use install::{Parts as InstallParts, remove_update_zip, run_job};
pub use manifest::Target;
/// A target's signed file-name rule, for the sweep of the update directory
/// (`platform`), which takes it as a parameter.
pub(crate) use manifest::name_rule as update_file_rule;
use manifest::{ReadError, Verdict};
pub use self_check::{SelfCheck, SelfOff, SelfVerdict, Team};
pub use version::Version;

pub(crate) mod conditions;
mod download;
mod fetch;
mod install;
mod manifest;
mod redirect;
pub(crate) mod schedule;
mod self_check;
pub(crate) mod setup;
mod version;

#[cfg(test)]
mod tests;

/// Why a check gave no answer. A kind only: never an address, a body or a
/// server's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// No connection: the name did not resolve, or the connection failed or broke.
    Connect,
    /// The TLS handshake or the certificate check failed.
    Tls,
    /// The whole check took longer than its one deadline.
    Timeout,
    /// The server answered with a status other than 200 or a redirect.
    Status,
    /// A redirect went somewhere the check does not follow, or too many came.
    Redirect,
    /// The body was longer than the format allows.
    TooLong,
    /// The body or the signed manifest is not in the expected form.
    Malformed,
    /// No compiled-in key verified the signature.
    Signature,
    /// The manifest's `format` is not one this version reads.
    Format,
    /// The manifest asks for a newer reader than this version.
    TooOldToRead,
    /// The check panicked; the panic was caught on its thread.
    Panicked,
    /// The check's thread could not be started.
    Spawn,
}

impl From<ReadError> for FailureKind {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::TooLong => FailureKind::TooLong,
            ReadError::Malformed => FailureKind::Malformed,
            ReadError::Signature => FailureKind::Signature,
            ReadError::Format => FailureKind::Format,
            ReadError::TooOldToRead => FailureKind::TooOldToRead,
        }
    }
}

/// The most redirects one check follows.
const MAX_REDIRECTS: usize = 5;

/// One request: GET `uri` within `remaining`, following no redirect.
pub(crate) trait Get {
    fn get(&mut self, uri: &Uri, remaining: Duration) -> Result<Reply, FailureKind>;
}

/// What one request returned; `body` holds at most `MAX_BODY + 1` bytes.
#[derive(Clone, Debug)]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) location: Option<String>,
    pub(crate) body: Vec<u8>,
}

/// One GET whose body the caller reads: the update's download (ADR-0029),
/// which needs the declared length and a stream rather than a bounded body
/// in memory.
pub(crate) trait GetBody {
    /// Sends one GET of `uri`, following no redirect, and returns once the
    /// headers are in; a non-200 status is returned, not an error. The
    /// whole exchange, the body's reading included, ends within
    /// `remaining`: a read past it fails with an error that
    /// `fetch::body_error_kind` maps to [`FailureKind::Timeout`]. Fails with
    /// the kind of a connection, TLS or deadline failure before the headers.
    fn open(&mut self, uri: &Uri, remaining: Duration) -> Result<Opened, FailureKind>;
}

/// The type of [`GetBody::open`]'s address, for a test double of `GetBody`
/// outside this module: it must write that parameter's type, and only the
/// updater names the HTTP client (ADR-0026).
#[cfg(test)]
pub(crate) type BodyUri = Uri;

/// What [`GetBody::open`] returned.
pub(crate) struct Opened {
    /// The response's status code.
    pub(crate) status: u16,
    /// The `Location` header when it is present and visible ASCII; not
    /// checked here (the caller passes it through `redirect::next_uri`).
    pub(crate) location: Option<String>,
    /// The `Content-Length` the server declared; `None` when it declared
    /// none (a chunked body).
    pub(crate) length: Option<u64>,
    /// The body, not decoded and not limited: the reader bounds it. A body
    /// with a declared length ends there, and a connection that closes
    /// before it is a read error, never a short end.
    pub(crate) body: Box<dyn io::Read>,
}

/// One check: asks [`redirect::FIRST`], follows at most [`MAX_REDIRECTS`]
/// redirects that [`redirect::next_uri`] accepts, and reads the 200's body
/// against `keys` and `running`. `deadline` is one for the whole chain;
/// each request gets what is left of it by `now`. With no keys nothing is
/// asked.
pub(crate) fn check_once(
    keys: &[PublicKey],
    running: &str,
    get: &mut dyn Get,
    deadline: Instant,
    now: &dyn Fn() -> Instant,
) -> Result<Verdict, FailureKind> {
    if keys.is_empty() {
        return Err(FailureKind::Signature);
    }
    let mut uri = redirect::next_uri(redirect::FIRST).map_err(|()| FailureKind::Redirect)?;
    for _ in 0..=MAX_REDIRECTS {
        let remaining = deadline
            .checked_duration_since(now())
            .filter(|left| !left.is_zero())
            .ok_or(FailureKind::Timeout)?;
        let reply = get.get(&uri, remaining)?;
        match (reply.status, reply.location) {
            (200, _) => return Ok(manifest::read(&reply.body, keys, running)?),
            (301 | 302 | 303 | 307 | 308, Some(location)) => {
                uri = redirect::next_uri(&location).map_err(|()| FailureKind::Redirect)?;
            }
            _ => return Err(FailureKind::Status),
        }
    }
    Err(FailureKind::Redirect)
}
/// The product's public keys: each entry is the whole text of a minisign
/// public key file under `keys/` (a comment line, then the key). The first
/// is the key the release's manifest is signed with, the second the spare
/// (ADR-0026). The list is these two files and nothing else, in every
/// build: a test build compiles the same list.
pub(crate) const KEYS: &[&str] = &[
    include_str!("keys/garim-update-1.pub"),
    include_str!("keys/garim-update-2.pub"),
];

/// The log targets of the HTTP client and TLS (`ureq`, `ureq_proto`,
/// `rustls`, `rustls_platform_verifier`). They log addresses, handshake
/// detail and error texts (for one, `rustls-platform-verifier` writes
/// "failed to verify TLS certificate:" with the error), which Garim's log
/// never carries, so the start-up drops every event of these targets; a
/// test fails when `start.rs` does not name this constant. Its stated
/// limit: that test only requires that start-up code names the constant.
pub const QUIET_LOG_TARGETS: &[&str] =
    &["ureq", "ureq_proto", "rustls", "rustls_platform_verifier"];

/// How long one check may take, redirects included.
const CHECK_BUDGET: Duration = Duration::from_secs(30);

/// What asked for a check: a press (ADR-0026) or the schedule (ADR-0029).
/// Both send the same one request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// The user pressed the button that asks.
    Press,
    /// The schedule says the day's check is due.
    Schedule,
}

impl Trigger {
    /// Whether the user pressed for this check.
    pub fn is_press(self) -> bool {
        matches!(self, Trigger::Press)
    }
}

/// What the gate needs to know for a check nobody pressed for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Automatic {
    /// Whether this system offers the automatic check
    /// (`platform::auto_update`).
    pub offered: bool,
    /// Whether the user's setting 자동 업데이트 is on, as it stands at the ask.
    pub setting_on: bool,
    /// Whether this copy may check unasked
    /// ([`UpdateHandle::unasked_allowed`]: on macOS, whether the check at
    /// start has passed).
    pub passed: bool,
}

/// What decides whether this copy may check, and download, without a
/// press (ADR-0029): fixed for the run when the handle is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unasked {
    /// The check at start decides: only a [`SelfVerdict::Passed`] verdict
    /// allows it (macOS, the one system whose signature that check reads).
    BySelfCheck,
    /// Decided by the copy itself, for the whole run (Windows: a release
    /// build that runs from its installed place; Linux: never).
    Fixed(bool),
}

/// Whether `trigger` may start a check. Every attempt passes this one
/// function. A press always may; the schedule only when all three of
/// `automatic`'s conditions hold.
pub fn may_check(trigger: Trigger, automatic: Automatic) -> bool {
    match trigger {
        Trigger::Press => true,
        Trigger::Schedule => automatic.offered && automatic.setting_on && automatic.passed,
    }
}

/// What became of an ask of [`UpdateHandle::check`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// A check began: its thread started, or its start failed and the
    /// check ended at once as [`FailureKind::Spawn`].
    Started,
    /// [`may_check`] said no; nothing changed.
    Refused,
    /// A check is in flight; nothing changed.
    InFlight,
    /// The state is [`UpdateState::Unavailable`]; nothing is ever asked.
    Unavailable,
}

/// What the window shows about updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    /// No key decoded, or a seam without an update check: nothing can be
    /// verified, so nothing is asked. No row is shown.
    Unavailable,
    /// Nothing asked yet.
    Idle,
    /// A check is in flight.
    Checking,
    /// The newest release is not above the running version.
    UpToDate,
    /// A newer release exists; `released` is its date as the signed file
    /// wrote it (`YYYY-MM-DD`).
    Newer {
        /// The newer release's version.
        version: Version,
        /// Its release date, as written.
        released: String,
    },
    /// The check gave no answer, for this kind of reason.
    Failed(FailureKind),
}

/// What 버전 shows of a newer version's install (ADR-0029): whether it may
/// be installed here, its download, its install and how either failed.
/// Each state names the version it is about. A view's value only: nothing
/// here downloads or installs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InstallShown {
    /// Nothing about an install: 버전 shows the check's result alone.
    Nothing,
    /// A newer version exists that this copy cannot install, and why.
    NotHere(InstallNotHere, Version),
    /// A newer version exists; a press of 지금 설치 downloads and installs
    /// it.
    Offered(Version),
    /// The newer version is being downloaded.
    Downloading(Version),
    /// The newer version is downloaded and verified, waiting to be
    /// installed.
    Ready(Version),
    /// A press of 지금 설치 was refused because an app reads the camera.
    ReadyHeld(Version),
    /// The install runs.
    Installing(Version),
    /// The install did not succeed; what the user can do about it.
    Failed(InstallRetry, Version),
    /// The download did not succeed; what the user can do about it.
    FetchFailed(InstallRetry, Version),
}

/// Why a newer version cannot be installed by this copy, as 버전 words it:
/// by what the user can do, not by the condition's own name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InstallNotHere {
    /// This Mac is not one Garim installs on.
    NotThisMac,
    /// Garim is not in the Applications folder.
    NotInApplications,
    /// Garim Camera is not switched on.
    CameraOff,
    /// Garim's place cannot be changed (another volume, or not writable).
    CannotChange,
    /// This copy may not update itself (its check at start said no).
    NotThisCopy,
}

/// After a failed download or install: whether Garim tries again by
/// itself or later, or the user fetches the version by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InstallRetry {
    /// Tried again: by Garim, or by a press after a restart.
    Again,
    /// Not tried again: the releases page is the way.
    ByHand,
}

/// What the last verified check found: a version above the running one and
/// what the manifest's table for this build's target offers. In memory
/// only, never written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    /// The newer release's version.
    pub(crate) version: Version,
    /// Its release date, as written.
    pub(crate) released: String,
    /// The target's table as read, or why it was not; `Payload::None` for
    /// a build with no target.
    pub(crate) file: Result<manifest::Payload, manifest::PayloadError>,
    /// The target whose table `file` is.
    pub(crate) target: Option<Target>,
}

impl Found {
    /// `None` when the version has a file for this Mac; else why not, as a
    /// fixed word for the log: never the table's text.
    pub(crate) fn no_file(&self) -> Option<&'static str> {
        match self.file {
            Ok(manifest::Payload::File { .. }) => None,
            Ok(manifest::Payload::None) => Some("none"),
            Ok(manifest::Payload::TooLarge) => Some("too large"),
            Err(_) => Some("malformed"),
        }
    }

    /// For the window's tests, which cannot name the manifest's types: a
    /// find of `version` with a file for this Mac when `file`, else with no
    /// macOS table.
    #[cfg(test)]
    pub(crate) fn scripted(version: Version, file: bool) -> Found {
        let payload = if file {
            manifest::Payload::File {
                file: format!("Garim-{version}-macos-arm64.zip"),
                size: 7,
                sha256: "0".repeat(64),
            }
        } else {
            manifest::Payload::None
        };
        Found {
            version,
            released: "2026-12-31".to_owned(),
            file: Ok(payload),
            target: Some(Target::MacosArm64),
        }
    }

    /// For the window's tests: a find of `version` whose file for this Mac
    /// is `bytes`, signed with their size and SHA-256.
    #[cfg(test)]
    pub(crate) fn scripted_signed(version: Version, bytes: &[u8]) -> Found {
        use sha2::{Digest, Sha256};
        let sha256 = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Found {
            file: Ok(manifest::Payload::File {
                file: format!("Garim-{version}-macos-arm64.zip"),
                size: u64::try_from(bytes.len()).expect("a length"),
                sha256,
            }),
            ..Found::scripted(version, true)
        }
    }
}

type Wake = Arc<dyn Fn() + Send + Sync>;
type MakeGet = Box<dyn Fn() -> Box<dyn Get> + Send + Sync>;
type Spawn = fn(Box<dyn FnOnce() + Send>) -> io::Result<()>;

/// The state, how many checks have ended in this run and what the last
/// verified check found, kept under one lock so that no reader sees one
/// changed without the others.
struct Run {
    state: UpdateState,
    finished: u64,
    /// Set by a verified "newer", cleared by a verified "up to date", left
    /// as it was by every failed check, a verified manifest this version
    /// cannot read (`Format`, `TooOldToRead`) included: a failed check is
    /// not a verified answer about what exists, so it neither sets nor
    /// unsays a found version.
    found: Option<Found>,
}

struct Shared {
    run: Mutex<Run>,
    wake: Mutex<Option<Wake>>,
    keys: Vec<PublicKey>,
    running: String,
    make_get: MakeGet,
    spawn: Spawn,
    self_check: SelfCheck,
    /// Whether this system offers the automatic check; fixed for the run.
    offered: bool,
    /// Which table of a newer manifest this build keeps; fixed for the run.
    target: Option<Target>,
    /// What decides a check nobody pressed for; fixed for the run.
    unasked: Unasked,
}

impl Shared {
    /// Stores a check's final state and what it found, both from `checked`,
    /// and counts the check as ended, under the one lock, then wakes.
    fn finish(&self, checked: Result<Verdict, FailureKind>) {
        {
            let mut run = lock(&self.run);
            run.state = match checked {
                Ok(Verdict::Newer {
                    version,
                    released,
                    files,
                }) => {
                    let state = UpdateState::Newer {
                        version,
                        released: released.clone(),
                    };
                    run.found = Some(Found {
                        version,
                        released,
                        file: files.of(self.target),
                        target: self.target,
                    });
                    state
                }
                Ok(Verdict::UpToDate) => {
                    run.found = None;
                    UpdateState::UpToDate
                }
                Err(kind) => UpdateState::Failed(kind),
            };
            run.finished = run.finished.wrapping_add(1);
        }
        self.wake();
    }

    /// Calls the wake with no lock held. A panic in it is caught and
    /// dropped, so it can stop neither `check()` nor the check's thread.
    fn wake(&self) {
        let wake = lock(&self.wake).clone();
        if let Some(wake) = wake {
            let _ = panic::catch_unwind(AssertUnwindSafe(|| wake()));
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The app's handle on the update check. Cheap to clone; every clone sees
/// the same state.
#[derive(Clone)]
pub struct UpdateHandle {
    shared: Arc<Shared>,
}

impl UpdateHandle {
    /// The product's handle: its compiled-in keys, this build's version and
    /// the real client; `offered` says whether this system offers the
    /// automatic check (`platform::auto_update`), and `target` which table
    /// of a newer manifest this build keeps (`platform::manifest_target`;
    /// `None` keeps none), and `unasked` what decides a check nobody pressed
    /// for (`platform::unasked_by`). Decodes the keys and
    /// nothing else: no client, provider or verifier is built until a check
    /// runs. A key that does not decode makes the handle
    /// [`UpdateState::Unavailable`]. In the crate's own test build its
    /// client and its thread start panic, so no unit test can reach the
    /// network through it.
    pub fn new(offered: bool, target: Option<Target>, unasked: Unasked) -> UpdateHandle {
        UpdateHandle::build(
            offered,
            target,
            unasked,
            product_keys(),
            env!("CARGO_PKG_VERSION"),
            product_make_get(),
            product_spawn,
        )
    }

    /// A handle over scripted requests and a scripted thread start.
    #[cfg(test)]
    pub(crate) fn with(
        offered: bool,
        target: Option<Target>,
        unasked: Unasked,
        keys: Vec<PublicKey>,
        running: &str,
        make_get: MakeGet,
        spawn: Spawn,
    ) -> UpdateHandle {
        UpdateHandle::build(offered, target, unasked, keys, running, make_get, spawn)
    }

    fn build(
        offered: bool,
        target: Option<Target>,
        unasked: Unasked,
        keys: Vec<PublicKey>,
        running: &str,
        make_get: MakeGet,
        spawn: Spawn,
    ) -> UpdateHandle {
        let state = if keys.is_empty() {
            UpdateState::Unavailable
        } else {
            UpdateState::Idle
        };
        let shared = Shared {
            run: Mutex::new(Run {
                state,
                finished: 0,
                found: None,
            }),
            wake: Mutex::new(None),
            keys,
            running: running.to_owned(),
            make_get,
            spawn,
            self_check: SelfCheck::default(),
            offered,
            target,
            unasked,
        };
        UpdateHandle {
            shared: Arc::new(shared),
        }
    }

    /// The current state. Never blocks for long and never fails.
    pub fn state(&self) -> UpdateState {
        self.snapshot().0
    }

    /// The current state and the number of checks that have ended in this
    /// run, of any outcome (zero when the handle is built; wraps after
    /// `u64::MAX`), read together under one lock: a final state is never
    /// seen with the count it had before it was stored, nor the reverse.
    /// A check that starts does not count. Never blocks for long and never
    /// fails.
    pub fn snapshot(&self) -> (UpdateState, u64) {
        let run = lock(&self.shared.run);
        (run.state.clone(), run.finished)
    }

    /// [`UpdateHandle::snapshot`] with what the last verified check found,
    /// all three read under one lock. A check that starts or fails leaves
    /// the found version; only a verified answer replaces or clears it.
    pub(crate) fn found(&self) -> (UpdateState, u64, Option<Found>) {
        let run = lock(&self.shared.run);
        (run.state.clone(), run.finished, run.found.clone())
    }

    /// Starts one check on a thread of its own and returns at once.
    /// `setting_on` is the user's setting 자동 업데이트 as it stands at this
    /// ask; the handle keeps no copy of it. Does nothing, and says why,
    /// when [`may_check`] says no (with this handle's `offered`, the
    /// setting and the check at start's verdict), when the state is
    /// [`UpdateState::Unavailable`], or while a check is in flight. A check
    /// in flight at quit is abandoned, never joined.
    pub fn check(&self, trigger: Trigger, setting_on: bool) -> Asked {
        let automatic = Automatic {
            offered: self.shared.offered,
            setting_on,
            passed: self.unasked_allowed(),
        };
        if !may_check(trigger, automatic) {
            return Asked::Refused;
        }
        {
            let mut run = lock(&self.shared.run);
            match run.state {
                UpdateState::Unavailable => return Asked::Unavailable,
                UpdateState::Checking => return Asked::InFlight,
                _ => run.state = UpdateState::Checking,
            }
        }
        self.shared.wake();
        let shared = Arc::clone(&self.shared);
        let job = Box::new(move || {
            let checked = run_check(&shared);
            tracing::info!(outcome = outcome(&checked), "update check finished");
            shared.finish(checked);
        });
        if (self.shared.spawn)(job).is_err() {
            let checked = Err(FailureKind::Spawn);
            tracing::info!(outcome = outcome(&checked), "update check finished");
            self.shared.finish(checked);
        }
        Asked::Started
    }

    /// `wake` is called once per change of state, from any thread, with no
    /// lock held, so it may read [`UpdateHandle::state`].
    /// A wake that calls [`UpdateHandle::check`] on every change would
    /// check without end; it must not.
    pub fn set_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.shared.wake) = Some(wake);
    }

    /// Whether this copy may check without a press, as the gate reads it
    /// now: by [`Unasked::BySelfCheck`], whether the check at start's
    /// verdict is [`SelfVerdict::Passed`] (pending or off: no); by
    /// [`Unasked::Fixed`], its value. Never fails.
    pub fn unasked_allowed(&self) -> bool {
        match self.shared.unasked {
            Unasked::BySelfCheck => {
                matches!(self.shared.self_check.verdict(), SelfVerdict::Passed { .. })
            }
            Unasked::Fixed(allowed) => allowed,
        }
    }

    /// What decides this handle's unasked check, as it was made.
    pub(crate) fn unasked(&self) -> Unasked {
        self.shared.unasked
    }

    /// The holder of the check at start's verdict: every handle cloned from
    /// this one hands out the same holder, the one [`UpdateHandle::check`]
    /// reads for the schedule's gate. It is pending until the check at
    /// start sets it.
    pub fn self_check(&self) -> SelfCheck {
        self.shared.self_check.clone()
    }
}

/// One check on the current thread, a panic in it caught.
fn run_check(shared: &Shared) -> Result<Verdict, FailureKind> {
    let deadline = Instant::now() + CHECK_BUDGET;
    let checked = panic::catch_unwind(AssertUnwindSafe(|| {
        let mut get = (shared.make_get)();
        check_once(
            &shared.keys,
            &shared.running,
            &mut *get,
            deadline,
            &Instant::now,
        )
    }));
    checked.unwrap_or(Err(FailureKind::Panicked))
}

/// What the log says of a finished check: the outcome or the kind only,
/// as a fixed word (the app's log lines format no value's text).
fn outcome(checked: &Result<Verdict, FailureKind>) -> &'static str {
    match checked {
        Ok(Verdict::UpToDate) => "up to date",
        Ok(Verdict::Newer { .. }) => "newer release",
        Err(kind) => match kind {
            FailureKind::Connect => "failed: connect",
            FailureKind::Tls => "failed: tls",
            FailureKind::Timeout => "failed: timeout",
            FailureKind::Status => "failed: status",
            FailureKind::Redirect => "failed: redirect",
            FailureKind::TooLong => "failed: too long",
            FailureKind::Malformed => "failed: malformed",
            FailureKind::Signature => "failed: signature",
            FailureKind::Format => "failed: format",
            FailureKind::TooOldToRead => "failed: too old to read",
            FailureKind::Panicked => "failed: panicked",
            FailureKind::Spawn => "failed: spawn",
        },
    }
}

/// The compiled-in keys, decoded as minisign reads its own key files. A
/// key that does not decode leaves no key at all: the handle is then
/// [`UpdateState::Unavailable`] and nothing is ever fetched.
fn product_keys() -> Vec<PublicKey> {
    let keys: Result<Vec<PublicKey>, _> = KEYS.iter().map(|key| PublicKey::decode(key)).collect();
    keys.unwrap_or_else(|_| {
        tracing::warn!("update check: a compiled-in key does not decode");
        Vec::new()
    })
}

/// The real client, made on the check's thread.
#[cfg(not(test))]
fn product_make_get() -> MakeGet {
    use fetch::Fetch;
    Box::new(|| Box::new(Fetch::new()))
}

/// A unit test's product handle has no client: making one panics.
#[cfg(test)]
fn product_make_get() -> MakeGet {
    Box::new(|| -> Box<dyn Get> { panic!("a test reached the network") })
}

#[cfg(not(test))]
fn product_spawn(job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    std::thread::Builder::new()
        .name("garim-update-check".to_owned())
        .spawn(job)
        .map(drop)
}

/// The product's client for a download, made on the download's thread.
#[cfg(not(test))]
pub(crate) fn make_get_body() -> Box<dyn GetBody> {
    Box::new(fetch::Fetch::new())
}

/// A unit test has no client for a download: making one panics, so no
/// test can reach the network through the window's download.
#[cfg(test)]
pub(crate) fn make_get_body() -> Box<dyn GetBody> {
    panic!("a test reached the network")
}

/// A unit test's product handle starts no check: a press panics on the
/// caller's thread.
#[cfg(test)]
fn product_spawn(_job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    panic!("a test reached the network")
}
