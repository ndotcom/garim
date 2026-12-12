// SPDX-License-Identifier: GPL-3.0-or-later
//! The opt-in update check (ADR-0026): one signed file asked for when the
//! user presses a button, and nothing else.
//!
//! Invariant: nothing here connects unless [`UpdateHandle::check`] is
//! called with a trigger [`may_check`] allows, and only after the key list
//! holds keys; there is no timer, no setting and no "last checked". A
//! check sends one GET of a fixed address (no version, no id) and follows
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

use manifest::{ReadError, Verdict};
pub use self_check::{SelfCheck, SelfOff, SelfVerdict, Team};
pub use version::Version;

mod fetch;
mod manifest;
mod redirect;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "read by the automatic update check, which is not built"
    )
)]
mod schedule;
mod self_check;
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

/// What asked for a check. One variant: nothing but a press may ask
/// (ADR-0026).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// The user pressed the button that asks.
    Press,
}

/// Whether `trigger` may start a check. Every attempt passes this one
/// function.
pub fn may_check(trigger: Trigger) -> bool {
    matches!(trigger, Trigger::Press)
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

impl From<Verdict> for UpdateState {
    fn from(verdict: Verdict) -> Self {
        match verdict {
            Verdict::UpToDate => UpdateState::UpToDate,
            Verdict::Newer { version, released } => UpdateState::Newer { version, released },
        }
    }
}

type Wake = Arc<dyn Fn() + Send + Sync>;
type MakeGet = Box<dyn Fn() -> Box<dyn Get> + Send + Sync>;
type Spawn = fn(Box<dyn FnOnce() + Send>) -> io::Result<()>;

/// The state and how many checks have ended in this run, kept under one
/// lock so that no reader sees one changed without the other.
struct Run {
    state: UpdateState,
    finished: u64,
}

struct Shared {
    run: Mutex<Run>,
    wake: Mutex<Option<Wake>>,
    keys: Vec<PublicKey>,
    running: String,
    make_get: MakeGet,
    spawn: Spawn,
    self_check: SelfCheck,
}

impl Shared {
    /// Stores a check's final `state` and counts the check as ended, under
    /// the one lock, then wakes.
    fn finish(&self, state: UpdateState) {
        {
            let mut run = lock(&self.run);
            run.state = state;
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

impl Default for UpdateHandle {
    fn default() -> Self {
        UpdateHandle::new()
    }
}

impl UpdateHandle {
    /// The product's handle: its compiled-in keys, this build's version and
    /// the real client. Decodes the keys and nothing else: no client,
    /// provider or verifier is built until a check runs. A key that does
    /// not decode makes the handle [`UpdateState::Unavailable`]. In the
    /// crate's own test build its client and its thread start panic, so no
    /// unit test can reach the network through it.
    pub fn new() -> UpdateHandle {
        UpdateHandle::build(
            product_keys(),
            env!("CARGO_PKG_VERSION"),
            product_make_get(),
            product_spawn,
        )
    }

    /// A handle over scripted requests and a scripted thread start.
    #[cfg(test)]
    pub(crate) fn with(
        keys: Vec<PublicKey>,
        running: &str,
        make_get: MakeGet,
        spawn: Spawn,
    ) -> UpdateHandle {
        UpdateHandle::build(keys, running, make_get, spawn)
    }

    fn build(keys: Vec<PublicKey>, running: &str, make_get: MakeGet, spawn: Spawn) -> UpdateHandle {
        let state = if keys.is_empty() {
            UpdateState::Unavailable
        } else {
            UpdateState::Idle
        };
        let shared = Shared {
            run: Mutex::new(Run { state, finished: 0 }),
            wake: Mutex::new(None),
            keys,
            running: running.to_owned(),
            make_get,
            spawn,
            self_check: SelfCheck::default(),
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

    /// Starts one check on a thread of its own and returns at once. Does
    /// nothing when [`may_check`] says no, while a check is in flight, or
    /// when the state is [`UpdateState::Unavailable`]. A check in flight at
    /// quit is abandoned, never joined.
    pub fn check(&self, trigger: Trigger) {
        if !may_check(trigger) {
            return;
        }
        {
            let mut run = lock(&self.shared.run);
            if matches!(run.state, UpdateState::Checking | UpdateState::Unavailable) {
                return;
            }
            run.state = UpdateState::Checking;
        }
        self.shared.wake();
        let shared = Arc::clone(&self.shared);
        let job = Box::new(move || {
            let state = run_check(&shared);
            tracing::info!(outcome = outcome(&state), "update check finished");
            shared.finish(state);
        });
        if (self.shared.spawn)(job).is_err() {
            let state = UpdateState::Failed(FailureKind::Spawn);
            tracing::info!(outcome = outcome(&state), "update check finished");
            self.shared.finish(state);
        }
    }

    /// `wake` is called once per change of state, from any thread, with no
    /// lock held, so it may read [`UpdateHandle::state`].
    /// A wake that calls [`UpdateHandle::check`] on every change would
    /// check without end; it must not.
    pub fn set_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.shared.wake) = Some(wake);
    }

    /// The holder of the check at start's verdict: every handle cloned from
    /// this one hands out the same holder. Nothing in the handle reads it
    /// yet; it is pending until the check at start sets it.
    pub fn self_check(&self) -> SelfCheck {
        self.shared.self_check.clone()
    }
}

/// One check on the current thread, a panic in it caught.
fn run_check(shared: &Shared) -> UpdateState {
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
    match checked {
        Ok(Ok(verdict)) => verdict.into(),
        Ok(Err(kind)) => UpdateState::Failed(kind),
        Err(_) => UpdateState::Failed(FailureKind::Panicked),
    }
}

/// What the log says of a finished check: the outcome or the kind only,
/// as a fixed word (the app's log lines format no value's text).
fn outcome(state: &UpdateState) -> &'static str {
    match state {
        UpdateState::Unavailable => "unavailable",
        UpdateState::Idle => "idle",
        UpdateState::Checking => "checking",
        UpdateState::UpToDate => "up to date",
        UpdateState::Newer { .. } => "newer release",
        UpdateState::Failed(kind) => match kind {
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

/// A unit test's product handle starts no check: a press panics on the
/// caller's thread.
#[cfg(test)]
fn product_spawn(_job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    panic!("a test reached the network")
}
