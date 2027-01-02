// SPDX-License-Identifier: GPL-3.0-or-later
//! The keeper on fakes: the camera runs while the window is shown or a
//! reader keeps the loop, the window's calls never wait behind a start or a
//! stop, and the policy a reader last took outlives its loop.
//!
//! The source starts real pipelines from the shared harness with the
//! virtual camera made inside `make_camera`, as a real source must. Tests
//! keep the window shown with a pass dated an hour ahead of the keeper's
//! clock, and no test depends on real time passing. The source hands each
//! loop's fake capture over in `Started::camera`, behind a guard whose
//! `end` (or drop) closes it, counted once, and whose ending reports as the
//! test scripts it (`EndScript`); a test holds a stop's join open with a
//! held cover or detector, and its end open with a held ending.
//!
//! Retries: the source keeps the handle `attach` gives it, and each loop's
//! `reopen` records the causes it is called with and sets the shared flag
//! its `reopening` reads, which the test clears as the stream's answer. A
//! test makes a loop stand on a capture error by failing its fake capture,
//! as the pipeline's own tests do.
//!
//! A reader's demand: the source answers `readers` from a cell the test
//! sets (`None` unless the faults give one: today's reader path, kept by
//! the loop's own signals), the signals' session can be set by the test
//! too, and the keeper's clock is an instant fixed when the rig is built
//! plus an offset the test moves forward: it stands still unless a test
//! advances it (the window's passes are dated on that clock, `Rig::now`).
//! A test changes one of them and then waits for a turn that began after
//! the change.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "pipeline/support.rs"]
#[expect(dead_code, reason = "this binary uses only part of the harness")]
mod support;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use garim_app::keeper::{
    CameraChoice, CameraEnd, Keeper, Listing, LockHandle, LoopSignals, LoopSource, LoopView,
    NeedsShown, PASS_LEASE, Phase, QuitOutcome, READER_START_SPACING, RetryCause, RetryHandle,
    START_ALLOWANCE, StartError, Started, TICK, Timing,
};
use garim_app::pipeline::{InferenceState, Limits, SILENT_RUN, Settings};
use garim_capture::{
    Access, Device, DeviceId, END_FINAL_BOUND, EndState, Ending, Ends, Haste, How,
};
use garim_core::{
    CaptureErrorKind, FaceLostSetting, FrameSize, PolicyOutput, Recovery, Stage, StageError,
};
use garim_vcam::fake::{FakeCamera, FakeDriver, SentObserver};
use garim_vcam::{ReaderCount, SessionState};
use support::*;

/// How long a call of the window may take before it counts as waiting.
/// The harness's holds are never released by time, so a call made through
/// `Rig::answers` that waits for a held stage fails here, with a message,
/// instead of blocking the test thread until the runner ends it.
const BOUND: Duration = Duration::from_secs(2);

/// Looks a wait for the keeper may take, each at most `TICK` long: the
/// guard of every such wait.
const LOOKS: u64 = 100;

/// What the fake source does on its `k`-th start, from 0.
#[derive(Clone, Copy, Debug)]
enum Attempt {
    Start,
    Fail(StageError),
    Panic,
    /// Waits at the gate, then fails.
    HoldThenFail(StageError),
    /// Waits at the gate, then starts.
    HoldThenStart,
    /// Opens the camera, then fails.
    FailAfterOpen(StageError),
    /// Opens the camera, then panics.
    PanicAfterOpen,
    /// Calls `retry` with the cause through the handle from `attach`, then
    /// fails, as a source that breaks the handle's contract would.
    RetryThenFail(RetryCause, StageError),
    /// Moves the keeper's clock forward by this much, then starts: a start
    /// that waited (on a permission prompt) that long.
    AdvanceThenStart(Duration),
    /// Moves the keeper's clock forward by this much, then asks whether
    /// the start is still wanted (`LoopSource::start_while`): gives it up
    /// with [`GIVEN_UP`] on a no, else starts.
    AdvanceThenAsk(Duration),
}

/// What a start the rig gave up returns: of no particular kind.
const GIVEN_UP: StageError = StageError {
    stage: Stage::Capture(CaptureErrorKind::Other),
    recovery: Recovery::Restart,
};

type Attempts = Arc<dyn Fn(u64) -> Attempt + Send + Sync>;
type Setups = Arc<dyn Fn(u64) -> Setup + Send + Sync>;

/// Faults the fake source and its signals are scripted with.
#[derive(Clone, Default)]
struct Faults {
    /// The camera's `end` closes it, then panics.
    end_panics: bool,
    /// How every camera's ending goes once `end` has closed it.
    end_script: EndScript,
    /// Every signals call panics.
    signals_panic: bool,
    /// Once the camera was made, the reader count is this instead of the
    /// fake camera's.
    readers: Option<Arc<Mutex<ReaderCount>>>,
    /// `keeps_loop` waits at this gate first.
    keeps_gate: Option<Gate>,
    /// `keeps_loop` waits at this gate once the flag is set: the call the
    /// flag is set before is the first one held.
    keeps_hold: Option<(Gate, Arc<AtomicBool>)>,
    /// Loops come with no `reopen`.
    no_reopen: bool,
    /// Every `reopen` panics after it was recorded.
    reopen_panics: bool,
    /// The first `reopen` of each loop calls `retry(User)` through the
    /// handle from inside the call.
    reopen_retries: bool,
    /// Loops come with a `reopen` and no `reopening`.
    no_reopening: bool,
    /// Every `reopening` call panics.
    reopening_panics: bool,
    /// `reopening` waits at this gate once the flag is set, before it reads.
    reopening_hold: Option<(Gate, Arc<AtomicBool>)>,
    /// Loops come with no `reopen` and a `reopening` that reads true, as a
    /// source that breaks the field's contract would.
    stray_reopening: bool,
    /// Every camera's `end` waits at this gate before it closes the camera:
    /// the keeper's thread is held inside the call, before the join, which
    /// no backend does (`end` returns at once); for tests that read a stop
    /// before its join.
    end_call_hold: Option<Gate>,
    /// Every camera's `end` waits at this gate after it closed the camera:
    /// the keeper is held inside the call while the loop sees the closed
    /// feed.
    end_call_closed_hold: Option<Gate>,
    /// What `access` answers; the test may change it between starts.
    access: Arc<Mutex<Option<Access>>>,
    /// What start `k` stores in `access` before it does anything else, as
    /// a source that asks the system does; `None` from it stores nothing,
    /// as a start that fails before it asks.
    asks: Option<Asks>,
    /// `access` waits at this gate first.
    access_hold: Option<Gate>,
    /// `access` panics while the flag is set.
    access_panics: Option<Arc<AtomicBool>>,
    /// What the source's `readers` answers: `Some` of this cell's count,
    /// or `None` without it.
    demand: Option<Arc<Mutex<ReaderCount>>>,
    /// The source's `readers` answers `None` while the flag is set, as a
    /// source without reader demand, whatever `demand` holds.
    demand_withheld: Option<Arc<AtomicBool>>,
    /// The source's `readers` panics while the flag is set.
    demand_panics: Option<Arc<AtomicBool>>,
    /// The signals' session is this, from the start, instead of the fake
    /// virtual camera's.
    session: Option<Arc<Mutex<SessionState>>>,
    /// The keeper's spacing of reader starts, instead of the default.
    spacing: Option<Duration>,
    /// The rig leaves the keeper's reader starts off, as a host with no
    /// tray does; otherwise it allows them (see [`rig_faulty`]).
    reader_starts_off: bool,
    /// The camera choice the keeper is spawned with; `Automatic` without.
    camera: Option<CameraChoice>,
    /// What the source's `cameras` lists: these cameras, the first as the
    /// default; `None` without, as a source that lists none.
    listing: Option<Arc<Mutex<Vec<Device>>>>,
    /// The source's `cameras` panics while the flag is set.
    listing_panics: Option<Arc<AtomicBool>>,
    /// The source's `cameras` waits at this gate first.
    listing_hold: Option<Gate>,
    /// The source's `readers` waits at this gate once the flag is set,
    /// before it reads: a turn held after its look.
    readers_hold: Option<(Gate, Arc<AtomicBool>)>,
    /// The keeper's stall bound ([`Timing::stall_bound`]); `None` without.
    stall_bound: Option<Duration>,
    /// The keeper's [`Timing::outdated_replace_after`]; its default
    /// without.
    outdated_after: Option<Duration>,
    /// The signals' `readers` (and so `keeps_loop`) panics while the flag
    /// is set.
    signals_readers_panic: Option<Arc<AtomicBool>>,
    /// The keeper's [`Timing::reader_gone_after`]; zero (no wait) unless a
    /// test of the reader's wait sets it.
    reader_gone_after: Duration,
    /// The keeper's [`Timing::reader_unknown_after`]; zero unless set.
    reader_unknown_after: Duration,
    /// The source's drop panics after it told the test: the keeper thread
    /// unwinds out of its last statement.
    source_drop_panics: bool,
    /// The keeper's [`Timing::needs_shown`]; both switches off unless set.
    needs_shown: NeedsShown,
    /// The rig never says that the tray's icon is there: the keeper as it
    /// is before the window's first word ([`Keeper::set_tray_present`]).
    tray_lost: bool,
}

type Asks = Arc<dyn Fn(u64) -> Option<Access> + Send + Sync>;

/// Counts the cameras closed and tells the test of each.
#[derive(Clone)]
struct Closed {
    count: Arc<AtomicU64>,
    each: mpsc::Sender<()>,
}

/// Holds a fake capture open; ending it closes the capture at the call (as
/// the fake backend stops publishing at `end`), and dropping it closes it
/// too, as dropping a `Capture::Camera` does. Closed once, counted once.
struct CameraGuard {
    capture: Option<CaptureCloser>,
    closed: Closed,
    panics: bool,
    hold: Option<Gate>,
    after_close: Option<Gate>,
    script: EndScript,
    nows: EndNows,
}

impl CameraGuard {
    fn close(&mut self) {
        if let Some(capture) = self.capture.take() {
            capture.close();
            self.closed.count.fetch_add(1, Ordering::SeqCst);
            let _ = self.closed.each.send(());
        }
    }
}

impl Drop for CameraGuard {
    fn drop(&mut self) {
        self.close();
    }
}

impl Ends for CameraGuard {
    fn end(mut self: Box<Self>, _haste: Haste, now: Instant) -> Box<dyn Ending> {
        self.nows.ends.lock().unwrap().push(now);
        if let Some(gate) = &self.hold {
            gate.wait();
        }
        self.close();
        if let Some(gate) = &self.after_close {
            gate.wait();
        }
        assert!(!self.panics, "scripted camera end panic");
        Box::new(RigEnding {
            script: self.script.clone(),
            asked_at: now,
            polls: 0,
            nows: self.nows.clone(),
        })
    }
}

/// How a rig camera's ending reports, in the shapes of the fake backend's
/// own scripts (`garim_capture::fake::EndScript`). Whatever the script, the
/// capture is closed inside `end`; only the report of the close is
/// scripted. An ending not ended says `Ending` before
/// [`END_FINAL_BOUND`] from the `now` given to `end` and `NotEnded` from
/// then on, by the `now` each poll passes (except [`EndScript::Told`]).
#[derive(Clone, Default)]
enum EndScript {
    /// `Ended` at the first poll.
    #[default]
    AtOnce,
    /// `Ended` from the poll after this many polls.
    AfterPolls(u32),
    /// `Ended` from the first poll after the release.
    Held(Release),
    /// Never `Ended`.
    Never,
    /// Every poll panics: a backend whose `state` breaks the trait's word.
    Panics,
    /// Whatever the cell says, whatever `now` is: a backend with no bound
    /// of its own, to show that the keeper has none either.
    Told(Arc<Mutex<EndState>>),
}

/// The test's word that a [`EndScript::Held`] close has returned. A clone
/// is the same release.
#[derive(Clone, Default)]
struct Release(Arc<AtomicBool>);

impl Release {
    fn release(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    fn released(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// The `now` of every call of `end` and of every poll, in order, for every
/// camera of a rig.
#[derive(Clone, Default)]
struct EndNows {
    ends: Arc<Mutex<Vec<Instant>>>,
    polls: Arc<Mutex<Vec<Instant>>>,
}

/// A rig camera's ending ([`EndScript`]).
struct RigEnding {
    script: EndScript,
    asked_at: Instant,
    polls: u32,
    nows: EndNows,
}

impl Ending for RigEnding {
    fn state(&mut self, now: Instant) -> EndState {
        self.nows.polls.lock().unwrap().push(now);
        self.polls = self.polls.saturating_add(1);
        let ended = match &self.script {
            EndScript::AtOnce => true,
            EndScript::AfterPolls(polls) => self.polls > *polls,
            EndScript::Held(release) => release.released(),
            EndScript::Never => false,
            EndScript::Panics => panic!("scripted ending state panic"),
            EndScript::Told(state) => return *state.lock().unwrap(),
        };
        if ended {
            EndState::Ended(How::ByItself)
        } else if now.saturating_duration_since(self.asked_at) >= END_FINAL_BOUND {
            EndState::NotEnded
        } else {
            EndState::Ending
        }
    }
}

struct FakeSource {
    attempts: Attempts,
    setups: Setups,
    faults: Faults,
    gate: Gate,
    feeds: mpsc::Sender<Feed>,
    /// The settings each start was given.
    starts: Arc<Mutex<Vec<Settings>>>,
    closed: Closed,
    retry: Retry,
    /// Told when the source is dropped: the keeper thread owns it, so this
    /// is that thread ending.
    dropped: mpsc::Sender<()>,
    /// The offset of the keeper's clock from the rig's fixed start instant.
    clock: Clock,
    /// The choice given before each start, in order.
    choices: Arc<Mutex<Vec<CameraChoice>>>,
    /// How many times `cameras` was called.
    listed: Arc<AtomicU64>,
    /// How many times `readers` was called: the keeper asks once per turn.
    asked: Arc<AtomicU64>,
    /// The `now` of every camera's `end` and of every poll of its ending.
    end_nows: EndNows,
}

/// The offset of the keeper's clock from the rig's fixed start instant,
/// moved only forward: the clock stands still unless a test advances it.
type Clock = Arc<Mutex<Duration>>;

impl Drop for FakeSource {
    fn drop(&mut self) {
        let _ = self.dropped.send(());
        assert!(
            !self.faults.source_drop_panics,
            "scripted source drop panic"
        );
    }
}

/// What the source shares with the test about retries.
#[derive(Clone, Default)]
struct Retry {
    /// The handle `attach` gave.
    handle: Arc<Mutex<Option<RetryHandle>>>,
    /// For every `attach`, the number of starts made before it.
    attaches: Arc<Mutex<Vec<usize>>>,
    /// The causes every loop's `reopen` was called with, in order.
    reopens: Arc<Mutex<Vec<RetryCause>>>,
    /// Set by every `reopen`; read by every loop's `reopening`; cleared by
    /// the test.
    reopening: Arc<AtomicBool>,
}

impl FakeSource {
    fn guard(&self, capture: CaptureCloser) -> CameraGuard {
        CameraGuard {
            capture: Some(capture),
            closed: self.closed.clone(),
            panics: self.faults.end_panics,
            hold: self.faults.end_call_hold.clone(),
            after_close: self.faults.end_call_closed_hold.clone(),
            script: self.faults.end_script.clone(),
            nows: self.end_nows.clone(),
        }
    }

    /// The loop's `reopening` as the faults script it: it reads the shared
    /// flag.
    fn reopening(&self) -> Option<Arc<dyn Fn() -> bool + Send + Sync>> {
        if self.faults.stray_reopening {
            return Some(Arc::new(|| true));
        }
        if self.faults.no_reopen || self.faults.no_reopening {
            return None;
        }
        let flag = Arc::clone(&self.retry.reopening);
        let panics = self.faults.reopening_panics;
        let hold = self.faults.reopening_hold.clone();
        Some(Arc::new(move || {
            assert!(!panics, "scripted reopening panic");
            if let Some((gate, armed)) = &hold
                && armed.load(Ordering::SeqCst)
            {
                gate.wait();
            }
            flag.load(Ordering::SeqCst)
        }))
    }

    /// The loop's `reopen` as the faults script it: it records the cause.
    fn reopen(&self) -> Option<Box<dyn FnMut(RetryCause) + Send>> {
        if self.faults.no_reopen || self.faults.stray_reopening {
            return None;
        }
        let reopens = Arc::clone(&self.retry.reopens);
        let reopening = Arc::clone(&self.retry.reopening);
        let panics = self.faults.reopen_panics;
        let mut inner = if self.faults.reopen_retries {
            self.retry.handle.lock().unwrap().clone()
        } else {
            None
        };
        Some(Box::new(move |cause| {
            reopens.lock().unwrap().push(cause);
            reopening.store(true, Ordering::SeqCst);
            if let Some(handle) = inner.take() {
                handle.retry(RetryCause::User);
            }
            assert!(!panics, "scripted reopen panic");
        }))
    }
}

impl LoopSource for FakeSource {
    fn attach(&mut self, retry: RetryHandle) {
        let starts = self.starts.lock().unwrap().len();
        self.retry.attaches.lock().unwrap().push(starts);
        *self.retry.handle.lock().unwrap() = Some(retry);
    }

    fn start(&mut self, settings: Settings) -> Result<Started, StageError> {
        let k = {
            let mut starts = self.starts.lock().unwrap();
            starts.push(settings);
            starts.len() as u64 - 1
        };
        if let Some(asked) = self.faults.asks.as_ref().and_then(|asks| asks(k)) {
            *self.faults.access.lock().unwrap() = Some(asked);
        }
        match (self.attempts)(k) {
            Attempt::Start => {}
            Attempt::HoldThenStart => self.gate.wait(),
            Attempt::Fail(error) => return Err(error),
            Attempt::Panic => panic!("scripted source panic"),
            Attempt::HoldThenFail(error) => {
                self.gate.wait();
                return Err(error);
            }
            Attempt::FailAfterOpen(error) => {
                let _camera = self.guard(CaptureCloser::opened());
                return Err(error);
            }
            Attempt::PanicAfterOpen => {
                let _camera = self.guard(CaptureCloser::opened());
                panic!("scripted source panic with the camera open");
            }
            Attempt::RetryThenFail(cause, error) => {
                let handle = self.retry.handle.lock().unwrap().clone();
                handle.expect("start before attach").retry(cause);
                return Err(error);
            }
            Attempt::AdvanceThenStart(by) => *self.clock.lock().unwrap() += by,
            // Asked in `start_while`, which comes here only on a yes.
            Attempt::AdvanceThenAsk(_) => {}
        }
        let setup = Setup {
            settings,
            ..(self.setups)(k)
        };
        let (pipeline, feed) = setup.start_loop()?;
        let camera = self.guard(feed.closer());
        let signals = Arc::new(FakeSignals {
            made: Arc::clone(&feed.made),
            panics: self.faults.signals_panic,
            readers: self.faults.readers.clone(),
            session: self.faults.session.clone(),
            keeps_gate: self.faults.keeps_gate.clone(),
            keeps_hold: self.faults.keeps_hold.clone(),
            readers_panic: self.faults.signals_readers_panic.clone(),
        });
        self.feeds.send(feed).unwrap();
        Ok(Started {
            pipeline,
            signals,
            camera: Box::new(camera),
            reopen: self.reopen(),
            reopening: self.reopening(),
        })
    }

    /// Every attempt but [`Attempt::AdvanceThenAsk`] asks nothing, as a
    /// source whose start cannot be left.
    fn start_while(
        &mut self,
        settings: Settings,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Started, StageError> {
        let k = self.starts.lock().unwrap().len() as u64;
        if let Attempt::AdvanceThenAsk(by) = (self.attempts)(k) {
            *self.clock.lock().unwrap() += by;
            if !wanted() {
                self.starts.lock().unwrap().push(settings);
                return Err(GIVEN_UP);
            }
        }
        self.start(settings)
    }

    fn access(&self) -> Option<Access> {
        if let Some(gate) = &self.faults.access_hold {
            gate.wait();
        }
        if let Some(armed) = &self.faults.access_panics {
            assert!(!armed.load(Ordering::SeqCst), "scripted access panic");
        }
        *self.faults.access.lock().unwrap()
    }

    fn set_camera(&mut self, camera: &CameraChoice) {
        self.choices.lock().unwrap().push(camera.clone());
    }

    fn cameras(&self) -> Option<Listing> {
        self.listed.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.faults.listing_hold {
            gate.wait();
        }
        if let Some(armed) = &self.faults.listing_panics {
            assert!(!armed.load(Ordering::SeqCst), "scripted listing panic");
        }
        let entries = self.faults.listing.as_ref()?.lock().unwrap().clone();
        let default = entries.first().map(|device| device.id.clone());
        Some(Listing { entries, default })
    }

    fn readers(&self) -> Option<ReaderCount> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if let Some((gate, armed)) = &self.faults.readers_hold
            && armed.load(Ordering::SeqCst)
        {
            gate.wait();
        }
        if let Some(armed) = &self.faults.demand_panics {
            assert!(!armed.load(Ordering::SeqCst), "scripted readers panic");
        }
        if let Some(withheld) = &self.faults.demand_withheld
            && withheld.load(Ordering::SeqCst)
        {
            return None;
        }
        self.faults
            .demand
            .as_ref()
            .map(|count| *count.lock().unwrap())
    }
}

/// The contract of `LoopSignals`: `Unknown` and not kept until the output
/// thread made the camera.
struct FakeSignals {
    made: Made,
    panics: bool,
    readers: Option<Arc<Mutex<ReaderCount>>>,
    session: Option<Arc<Mutex<SessionState>>>,
    keeps_gate: Option<Gate>,
    keeps_hold: Option<(Gate, Arc<AtomicBool>)>,
    readers_panic: Option<Arc<AtomicBool>>,
}

impl LoopSignals for FakeSignals {
    fn readers(&self) -> ReaderCount {
        assert!(!self.panics, "scripted signals panic");
        if let Some(armed) = &self.readers_panic {
            assert!(!armed.load(Ordering::SeqCst), "scripted readers panic");
        }
        let Some((signals, _)) = self.made.get() else {
            return ReaderCount::Unknown;
        };
        self.readers
            .as_ref()
            .map_or_else(|| signals.readers(), |readers| *readers.lock().unwrap())
    }

    fn session(&self) -> SessionState {
        assert!(!self.panics, "scripted signals panic");
        if let Some(session) = &self.session {
            return *session.lock().unwrap();
        }
        self.made
            .get()
            .map_or(SessionState::NotStarted, |(signals, _)| signals.session())
    }

    fn keeps_loop(&self) -> bool {
        if let Some(gate) = &self.keeps_gate {
            gate.wait();
        }
        if let Some((gate, armed)) = &self.keeps_hold
            && armed.load(Ordering::SeqCst)
        {
            gate.wait();
        }
        matches!(self.readers(), ReaderCount::Known(count) if count > 0)
    }
}

struct Rig {
    keeper: Option<Arc<Keeper>>,
    feeds: mpsc::Receiver<Feed>,
    /// Every loop's feed, closed when the rig drops.
    taken: Vec<Feed>,
    starts: Arc<Mutex<Vec<Settings>>>,
    closed: Arc<AtomicU64>,
    /// One message for every camera closed.
    each_closed: mpsc::Receiver<()>,
    gate: Gate,
    faults: Faults,
    retry: Retry,
    /// A message once the keeper thread dropped the source.
    source_dropped: mpsc::Receiver<()>,
    /// The keeper's clock reads `base + clock`.
    base: Instant,
    clock: Clock,
    choices: Arc<Mutex<Vec<CameraChoice>>>,
    listed: Arc<AtomicU64>,
    asked: Arc<AtomicU64>,
    end_nows: EndNows,
}

fn rig_with(attempts: Attempts, setups: Setups, initial: Settings) -> Rig {
    rig_faulty(attempts, setups, initial, Faults::default())
}

/// A rig on `faults`. Unless `faults.tray_lost`, it says the tray's icon is
/// there right after the keeper is spawned; unless
/// `faults.reader_starts_off`, it then allows reader
/// starts, as the app does while its
/// tray is present; a turn or two may run before that call with the
/// switch off, which can only delay a reader's start, never make a wrong
/// one.
fn rig_faulty(attempts: Attempts, setups: Setups, initial: Settings, faults: Faults) -> Rig {
    let (feeds, received) = mpsc::channel();
    let starts = Arc::new(Mutex::new(Vec::new()));
    let (each, each_closed) = mpsc::channel();
    let closed = Closed {
        count: Arc::new(AtomicU64::new(0)),
        each,
    };
    let gate = Gate::default();
    let retry = Retry::default();
    let (dropped, source_dropped) = mpsc::channel();
    let clock = Clock::default();
    let choices = Arc::new(Mutex::new(Vec::new()));
    let listed = Arc::new(AtomicU64::new(0));
    let asked = Arc::new(AtomicU64::new(0));
    let end_nows = EndNows::default();
    let source = FakeSource {
        attempts,
        setups,
        faults: faults.clone(),
        gate: gate.clone(),
        feeds,
        starts: Arc::clone(&starts),
        closed: closed.clone(),
        retry: retry.clone(),
        dropped,
        clock: Arc::clone(&clock),
        choices: Arc::clone(&choices),
        listed: Arc::clone(&listed),
        asked: Arc::clone(&asked),
        end_nows: end_nows.clone(),
    };
    let offset = Arc::clone(&clock);
    let base = Instant::now();
    let timing = Timing {
        now: Arc::new(move || base + *offset.lock().unwrap()),
        reader_start_spacing: faults.spacing.unwrap_or(READER_START_SPACING),
        stall_bound: faults.stall_bound,
        outdated_replace_after: faults
            .outdated_after
            .unwrap_or(Timing::default().outdated_replace_after),
        reader_gone_after: faults.reader_gone_after,
        reader_unknown_after: faults.reader_unknown_after,
        needs_shown: faults.needs_shown,
        ..Timing::default()
    };
    let camera = faults.camera.clone().unwrap_or(CameraChoice::Automatic);
    let keeper = Keeper::spawn_with(Box::new(source), initial, camera, timing).unwrap();
    // The window's order: the tray's word, then reader starts.
    if !faults.tray_lost {
        keeper.set_tray_present(true);
    }
    if !faults.reader_starts_off {
        keeper.allow_reader_starts(true);
    }
    Rig {
        keeper: Some(Arc::new(keeper)),
        feeds: received,
        taken: Vec::new(),
        starts,
        closed: closed.count,
        each_closed,
        gate,
        faults,
        retry,
        source_dropped,
        base,
        clock,
        choices,
        listed,
        asked,
        end_nows,
    }
}

fn rig() -> Rig {
    rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
    )
}

fn rig_of(setups: Setups) -> Rig {
    rig_with(
        Arc::new(|_| Attempt::Start),
        setups,
        settings(FaceLostSetting::StrongBlur),
    )
}

fn rig_attempting(attempts: Attempts) -> Rig {
    rig_with(
        attempts,
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
    )
}

const ABSENT: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::WaitForDevice,
};

/// What the view says of a start that returned `error`.
const fn start_failed(error: StageError) -> StartError {
    StartError {
        error,
        ended_by_itself: false,
    }
}

/// What the view says of a loop that ended by itself with `error`.
const fn ended_by_itself(error: StageError) -> StartError {
    StartError {
        error,
        ended_by_itself: true,
    }
}

impl Rig {
    fn keeper(&self) -> &Keeper {
        self.keeper.as_ref().unwrap()
    }

    /// The keeper's own clock: it moves only by `advance`.
    fn now(&self) -> Instant {
        self.base + *self.clock.lock().unwrap()
    }

    /// A pass dated an hour ahead: the window counts as shown for the
    /// whole test, until `not_shown`.
    fn show(&self) {
        self.keeper().shown(self.now() + Duration::from_secs(3600));
    }

    fn view(&self) -> LoopView {
        self.keeper().view()
    }

    fn wait(&self, until: impl FnMut(&LoopView) -> bool) -> LoopView {
        self.keeper()
            .wait_for_view(until, LOOKS)
            .unwrap_or_else(|| panic!("the keeper never got there: {:?}", self.view()))
    }

    fn wait_turn(&self) {
        assert!(
            self.keeper().wait_for_turn(GUARD),
            "the keeper did not turn"
        );
    }

    /// Waits for loop `generation` to run.
    fn running(&self, generation: u64) -> LoopView {
        self.wait(|view| view.phase == Phase::Running && view.generation == generation)
    }

    /// The feed of the next loop started.
    fn feed(&mut self) -> &mut Feed {
        let feed = self.feeds.recv_timeout(GUARD).expect("no loop was started");
        self.taken.push(feed);
        self.taken.last_mut().unwrap()
    }

    fn last_feed(&mut self) -> &mut Feed {
        self.taken.last_mut().unwrap()
    }

    /// Waits until the current loop sent `count` frames.
    fn wait_sent(&self, count: u64) {
        self.wait(|view| view.status.is_some_and(|status| status.sent >= count));
    }

    /// Waits for the stop that began to end.
    fn stopped(&self) {
        self.wait(|view| view.phase == Phase::Idle);
    }

    fn starts(&self) -> usize {
        self.starts.lock().unwrap().len()
    }

    /// Cameras closed so far.
    fn closed(&self) -> u64 {
        self.closed.load(Ordering::SeqCst)
    }

    /// Waits up to `within` until one more camera was closed.
    fn wait_closed(&self, within: Duration) {
        self.each_closed
            .recv_timeout(within)
            .expect("no camera was closed");
    }

    /// Whether the last loop's capture was closed.
    fn capture_closed(&self) -> bool {
        self.taken.last().unwrap().closer().is_closed()
    }

    fn retry(&self, cause: RetryCause) {
        self.keeper().retry(cause);
    }

    /// Lets the keeper finish `count` turns that each began after this call.
    fn turns(&self, count: usize) {
        for _ in 0..count {
            self.wait_turn();
        }
    }

    /// The handle the source was given in `attach`.
    fn handle(&self) -> RetryHandle {
        self.retry
            .handle
            .lock()
            .unwrap()
            .clone()
            .expect("attach was not called")
    }

    /// Clears the flag the loops' `reopening` reads, as the stream's
    /// answer to a reopen does.
    fn answer_reopen(&self) {
        self.retry.reopening.store(false, Ordering::SeqCst);
    }

    /// Whether the flag the loops' `reopening` reads is set.
    fn reopen_asked(&self) -> bool {
        self.retry.reopening.load(Ordering::SeqCst)
    }

    /// The causes every `reopen` was called with so far.
    fn reopens(&self) -> Vec<RetryCause> {
        self.retry.reopens.lock().unwrap().clone()
    }

    /// Starts loop 1 and makes its capture report `error`, then waits until
    /// its status says that error stands.
    fn standing_on(&mut self, error: StageError) {
        let Stage::Capture(kind) = error.stage else {
            panic!("not a capture error");
        };
        self.show();
        self.running(1);
        self.feed();
        self.wait_sent(1);
        self.last_feed().fail(error);
        self.wait(|view| {
            view.status
                .is_some_and(|status| status.capture_standing == Some(kind))
        });
    }

    /// Runs `call` with the keeper on another thread and returns its
    /// answer, failing when it takes longer than [`BOUND`].
    fn answers<T: Send + 'static>(&self, call: impl FnOnce(&Keeper) -> T + Send + 'static) -> T {
        let keeper = Arc::clone(self.keeper.as_ref().unwrap());
        let (answer, answered) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let _ = answer.send(call(&keeper));
        });
        answered
            .recv_timeout(BOUND)
            .expect("the window's call waited behind the loop")
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.gate.open();
        if let Some(gate) = &self.faults.keeps_gate {
            gate.open();
        }
        if let Some((gate, _)) = &self.faults.keeps_hold {
            gate.open();
        }
        if let Some(gate) = &self.faults.end_call_hold {
            gate.open();
        }
        if let Some(gate) = &self.faults.end_call_closed_hold {
            gate.open();
        }
        if let EndScript::Held(release) = &self.faults.end_script {
            release.release();
        }
        if let Some((gate, _)) = &self.faults.reopening_hold {
            gate.open();
        }
        if let Some(gate) = &self.faults.access_hold {
            gate.open();
        }
        if let Some((gate, _)) = &self.faults.readers_hold {
            gate.open();
        }
        if let Some(gate) = &self.faults.listing_hold {
            gate.open();
        }
        for feed in &mut self.taken {
            feed.close();
        }
        drop(self.keeper.take());
    }
}

/// A setup whose cover holds on frame 1.
fn holding_cover() -> Setup {
    Setup {
        cover: script(|n| {
            if n == 1 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        ..Setup::default()
    }
}

/// Starts loop 1 with a held cover and leaves its output stuck inside the
/// send of frame 1.
fn stuck_rig() -> Rig {
    let mut rig = rig_of(Arc::new(|_| holding_cover()));
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.last_feed().deliver(1, 0);
    rig.last_feed().cover.wait_held(1);
    rig
}

#[test]
fn the_window_being_shown_starts_a_loop_and_a_preview() {
    let mut rig = rig();
    assert_eq!(rig.view().phase, Phase::Idle);
    rig.show();
    let view = rig.running(1);
    assert_eq!(view.generation, 1);
    let (generation, mut reader) = rig.keeper().take_preview().expect("no reader");
    assert_eq!(generation, 1);
    assert!(rig.keeper().take_preview().is_none(), "a second reader");
    reader.want(true);
    rig.feed();
    rig.wait_sent(1);
    rig.last_feed().deliver(1, 0);
    rig.last_feed().observer().wait_for(2, GUARD).unwrap();
    let picture = reader.take().expect("no picture");
    assert_eq!(picture.policy(), PolicyOutput::Covered);
}

#[test]
fn not_shown_stops_the_camera_at_once() {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    // The pass is dated an hour ahead: only `not_shown` can stop this loop.
    rig.keeper().not_shown();
    rig.stopped();
    let view = rig.view();
    assert_eq!(view.status, None);
    assert_eq!(rig.closed(), 1, "the camera was not closed");
    assert!(rig.capture_closed());
    assert_eq!(rig.last_feed().detector.alive(), 0, "inference outlived it");
}

#[test]
fn stopping_closes_the_camera_before_the_loop_is_joined() {
    let rig = stuck_rig();
    assert_eq!(rig.closed(), 0);
    rig.answers(Keeper::not_shown);
    // Within the short bound: the hold below outlasts it, so a close that
    // waits for the join fails here.
    rig.wait_closed(BOUND);
    // The output thread is still held inside frame 1's cover, so the join
    // has not returned.
    assert!(rig.capture_closed());
    assert_eq!(rig.answers(Keeper::view).phase, Phase::Stopping);
}

// The camera's end: from a stop's first moment until its ending says
// `Ended`, the view says the end is awaited, and overdue once the ending
// says `NotEnded` (the backend's bound, not the keeper's).

/// The end stays awaited through the join and after it, until the ending
/// says `Ended`: with the loop's output held inside frame 1's cover the
/// join waits, and the view says `Stopping` and `Awaited` while it does;
/// once the join is over the end is still awaited; the ending's release
/// clears it with `Idle`.
#[test]
fn a_stop_publishes_that_the_cameras_end_is_awaited_until_it_returns() {
    let release = Release::default();
    let mut rig = held_end_rig(&release, Arc::new(|_| holding_cover()), Faults::default());
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.last_feed().deliver(1, 0);
    rig.last_feed().cover.wait_held(1);
    rig.keeper().not_shown();
    // The ending was asked (the capture closed at `end`); the join waits.
    rig.wait_closed(GUARD);
    let view = rig.answers(Keeper::view);
    assert_eq!(
        (view.phase, view.camera_end),
        (Phase::Stopping, CameraEnd::Awaited)
    );
    assert!(view.status.is_some(), "the join is held");
    // Closing the feed ends the held cover, and with it the join.
    rig.last_feed().close();
    let view = rig.wait(|view| view.status.is_none());
    assert_eq!(
        (view.phase, view.camera_end),
        (Phase::Stopping, CameraEnd::Awaited)
    );
    release.release();
    let view = rig.wait(|view| view.camera_end == CameraEnd::NotAwaited);
    assert_eq!(view.phase, Phase::Idle);
}

/// Just under the backend's bound the end is awaited, at exactly the bound
/// it is overdue (the ending says `NotEnded` and a turn polls it), and its
/// end clears it.
#[test]
fn an_end_that_takes_longer_than_the_bound_is_overdue_and_clears_when_it_returns() {
    let release = Release::default();
    let rig = held_end_rig(&release, Arc::new(|_| Setup::default()), Faults::default());
    rig.show();
    rig.running(1);
    rig.keeper().not_shown();
    rig.wait_closed(GUARD);
    rig.advance(END_FINAL_BOUND - Duration::from_millis(1));
    rig.wait_turn();
    assert_eq!(rig.answers(Keeper::view).camera_end, CameraEnd::Awaited);
    rig.advance(Duration::from_millis(1));
    rig.wait_turn();
    assert_eq!(rig.answers(Keeper::view).camera_end, CameraEnd::Overdue);
    release.release();
    let view = rig.wait(|view| view.camera_end == CameraEnd::NotAwaited);
    assert_ne!(view.phase, Phase::Running);
    rig.stopped();
}

/// A loop that ended by itself is stopped as any other: it is not idle,
/// and its error is not recorded, before its camera has ended; the record
/// comes with the end.
#[test]
fn a_died_loop_is_not_idle_before_its_cameras_end_returned() {
    let release = Release::default();
    let mut rig = held_end_rig(&release, dying(), Faults::default());
    rig.show();
    rig.feed();
    rig.wait_closed(GUARD);
    let view = rig.answers(Keeper::view);
    assert_eq!(
        (view.phase, view.camera_end, view.start_error),
        (Phase::Stopping, CameraEnd::Awaited, None)
    );
    release.release();
    let view = rig.wait(|view| view.start_error.is_some());
    assert_eq!(
        (view.phase, view.camera_end, view.start_error),
        (
            Phase::Idle,
            CameraEnd::NotAwaited,
            Some(ended_by_itself(OUTPUT_FATAL))
        )
    );
}

/// Loops that end by themselves as they start: their virtual camera cannot
/// be made.
fn dying() -> Setups {
    Arc::new(|_| Setup {
        camera_fails: Some(OUTPUT_FATAL),
        ..Setup::default()
    })
}

/// A quit whose camera's end never comes gives up at the interface
/// thread's bound, and does so again on a later call: the keeper's thread
/// has no bound of its own and goes on waiting.
#[test]
fn a_quit_whose_end_never_comes_reports_still_stopping_at_the_bound() {
    let rig = rig_with_faults(Faults {
        end_script: EndScript::Never,
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    rig.keeper().not_shown();
    rig.wait_closed(GUARD);
    let outcome = rig.answers(|keeper| keeper.quit_and_wait(SHORT));
    assert_eq!(outcome, QuitOutcome::StillStopping);
    rig.advance(Duration::from_secs(3600));
    let outcome = rig.answers(|keeper| keeper.quit_and_wait(SHORT));
    assert_eq!(outcome, QuitOutcome::StillStopping);
    assert!(!rig.keeper().thread_ended());
}

// A pending end (ADR-0032): the camera is ended, not dropped; a stop whose
// ending has not said `Ended` by the join stays `Stopping`, the keeper's
// thread polls it on every turn, and no loop starts until it has ended.

/// A rig whose every camera's ending says `Ended` only once `release` is
/// released, with `faults` for the rest.
fn held_end_rig(release: &Release, setups: Setups, faults: Faults) -> Rig {
    rig_faulty(
        Arc::new(|_| Attempt::Start),
        setups,
        settings(FaceLostSetting::StrongBlur),
        Faults {
            end_script: EndScript::Held(release.clone()),
            ..faults
        },
    )
}

/// The join is over (the loop's threads are gone and its status has left
/// the view), and the ending has not said `Ended`: the phase stays
/// `Stopping`, with the end awaited, on every later turn.
#[test]
fn a_held_end_keeps_the_phase_stopping_after_the_join() {
    let release = Release::default();
    let mut rig = held_end_rig(&release, Arc::new(|_| Setup::default()), Faults::default());
    rig.show();
    rig.running(1);
    rig.feed();
    rig.keeper().not_shown();
    let view = rig.wait(|view| view.status.is_none());
    assert_eq!(rig.last_feed().detector.alive(), 0, "the join is not over");
    assert_eq!(
        (view.phase, view.camera_end),
        (Phase::Stopping, CameraEnd::Awaited)
    );
    rig.turns(2);
    let view = rig.view();
    assert_eq!(
        (view.phase, view.camera_end, view.status),
        (Phase::Stopping, CameraEnd::Awaited, None)
    );
    release.release();
    rig.stopped();
}

/// While an end is pending, nothing that asks for a loop starts one: a
/// reader arriving, a camera arriving, another camera chosen, a poke, the
/// window shown again. Once the ending says `Ended` the keeper is idle and
/// the wanted loop starts within two turns.
#[test]
fn no_loop_starts_while_an_end_is_pending() {
    let release = Release::default();
    let demand = Arc::new(Mutex::new(ReaderCount::Known(0)));
    let faults = Faults {
        demand: Some(Arc::clone(&demand)),
        ..Faults::default()
    };
    let rig = held_end_rig(&release, Arc::new(|_| Setup::default()), faults);
    rig.show();
    rig.running(1);
    rig.keeper().not_shown();
    rig.wait_closed(GUARD);
    rig.turns(2);
    *demand.lock().unwrap() = ReaderCount::Known(1);
    rig.turns(2);
    assert_eq!(rig.starts(), 1, "a reader started a loop");
    rig.handle().retry(RetryCause::Device);
    rig.turns(2);
    assert_eq!(rig.starts(), 1, "a camera arriving started a loop");
    rig.choose(chosen("other"));
    rig.turns(2);
    assert_eq!(rig.starts(), 1, "another camera chosen started a loop");
    rig.wait_turn();
    assert_eq!(rig.starts(), 1, "a poke started a loop");
    rig.show();
    rig.turns(2);
    assert_eq!(rig.starts(), 1, "the window shown again started a loop");
    assert_eq!(rig.view().phase, Phase::Stopping);
    release.release();
    rig.turns(2);
    assert_eq!(rig.starts(), 2, "the wanted loop did not start");
    rig.running(2);
}

/// A loop the turn replaces (the outdated choice's wait is over) is
/// stopped by that turn's look; its end is pending, so that turn starts
/// nothing, and neither does a later one until the end has come.
#[test]
fn a_replaced_loop_whose_end_is_pending_starts_nothing_in_the_same_turn() {
    let release = Release::default();
    let faults = Faults {
        outdated_after: Some(WAIT),
        end_script: EndScript::Held(release.clone()),
        ..Faults::default()
    };
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(0),
        SessionState::NotStarted,
        faults,
    );
    pick_under_the_shown_loop(&mut rig);
    rig.advance(WAIT);
    rig.wait_closed(GUARD);
    rig.turns(2);
    assert_eq!(
        rig.starts(),
        1,
        "the replacement started while the end is pending"
    );
    assert_eq!(rig.view().phase, Phase::Stopping);
    release.release();
    replaced(&rig);
}

/// What one call of the window's wake saw: the keeper's thread writes the
/// phase, the end or the record and calls the wake right after, with no
/// lock held, and it is their only writer, so the view read inside the
/// wake is that write's. `turn` is how many turns the keeper had begun.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Woken {
    phase: Phase,
    end: CameraEnd,
    error: Option<StartError>,
    turn: u64,
}

/// Gives the rig's keeper a wake that keeps what each call saw; the list.
fn recorded_wakes(rig: &Rig) -> Arc<Mutex<Vec<Woken>>> {
    let keeper = Arc::downgrade(rig.keeper.as_ref().unwrap());
    let asked = Arc::clone(&rig.asked);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
    rig.keeper().set_wake(Arc::new(move || {
        if let Some(keeper) = keeper.upgrade() {
            let view = keeper.view();
            kept.lock().unwrap().push(Woken {
                phase: view.phase,
                end: view.camera_end,
                error: view.start_error,
                turn: asked.load(Ordering::SeqCst),
            });
        }
    }));
    seen
}

/// The phases and ends the wakes saw, in order.
fn phases_and_ends(woken: &Mutex<Vec<Woken>>) -> Vec<(Phase, CameraEnd)> {
    let woken = woken.lock().unwrap();
    woken.iter().map(|seen| (seen.phase, seen.end)).collect()
}

/// A pin: an ending that says `Ended` at the first poll (the fake's and a
/// quick close's) stops as a stop always did: `Stopping` with the end
/// awaited, the end no longer awaited while the loop is joined, then
/// `Idle`: three wakes.
#[test]
fn an_end_that_has_ended_at_once_stops_as_before() {
    let rig = rig();
    rig.show();
    rig.running(1);
    rig.turns(2);
    let woken = recorded_wakes(&rig);
    rig.keeper().not_shown();
    rig.stopped();
    rig.turns(2);
    assert_eq!(
        phases_and_ends(&woken),
        [
            (Phase::Stopping, CameraEnd::Awaited),
            (Phase::Stopping, CameraEnd::NotAwaited),
            (Phase::Idle, CameraEnd::NotAwaited),
        ]
    );
}

/// A pin: an ending that says `Ending` at the first poll and `Ended` at
/// the one after the join (a close handed to another thread, as on macOS)
/// goes `Idle` with its end in that same stop, with no turn between:
/// `Stopping` with the end awaited, then `Idle` with it no longer awaited,
/// two wakes, both in the turn that stopped the loop.
#[test]
fn an_end_that_ends_during_the_join_goes_idle_without_another_turn() {
    let rig = rig_with_faults(Faults {
        end_script: EndScript::AfterPolls(1),
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    rig.turns(2);
    let woken = recorded_wakes(&rig);
    rig.keeper().not_shown();
    rig.stopped();
    rig.turns(2);
    assert_eq!(
        phases_and_ends(&woken),
        [
            (Phase::Stopping, CameraEnd::Awaited),
            (Phase::Idle, CameraEnd::NotAwaited),
        ]
    );
    let woken = woken.lock().unwrap();
    assert_eq!(woken[0].turn, woken[1].turn, "a turn passed in between");
}

/// A pin: a replaced loop whose camera ends within the stop is followed by
/// the replacement's start in the same turn. The keeper is held inside the
/// old camera's `end` (no backend holds it there) to read the turn count
/// there, and the replacement's start is held to read it again.
#[test]
fn a_replaced_loop_whose_end_has_ended_restarts_in_the_same_turn() {
    let gate = Gate::default();
    let faults = Faults {
        outdated_after: Some(WAIT),
        end_call_hold: Some(gate.clone()),
        ..Faults::default()
    };
    let mut rig = reader_rig_with(
        Arc::new(|k| {
            if k == 0 {
                Attempt::Start
            } else {
                Attempt::HoldThenStart
            }
        }),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(0),
        SessionState::NotStarted,
        faults,
    );
    pick_under_the_shown_loop(&mut rig);
    rig.advance(WAIT);
    gate.wait_entered();
    let turn = rig.turns_taken();
    gate.open();
    rig.wait(|view| view.phase == Phase::Starting);
    assert_eq!(rig.turns_taken(), turn, "a turn passed before the start");
    rig.gate.open();
    replaced(&rig);
}

/// A rig whose ending is held, stopped by the window's hiding, with the
/// end pending past the join; the release.
fn pending_end(setups: Setups, faults: Faults) -> (Rig, Release) {
    let release = Release::default();
    let rig = held_end_rig(&release, setups, faults);
    rig.show();
    rig.running(1);
    rig.keeper().not_shown();
    rig.wait(|view| view.status.is_none());
    (rig, release)
}

/// The ending says `NotEnded` once the backend's bound has passed: the
/// next turn publishes `Overdue`, and still no loop starts.
#[test]
fn an_end_past_the_backends_bound_is_overdue_and_no_loop_starts() {
    let (rig, _release) = pending_end(Arc::new(|_| Setup::default()), Faults::default());
    rig.advance(END_FINAL_BOUND);
    rig.wait_turn();
    let view = rig.view();
    assert_eq!(
        (view.phase, view.camera_end),
        (Phase::Stopping, CameraEnd::Overdue)
    );
    rig.show();
    rig.turns(2);
    assert_eq!(rig.starts(), 1, "a loop started while the end is overdue");
}

/// An overdue end that ends after all: the keeper's own turns see it, with
/// no call of the window's, and the shown window's loop starts.
#[test]
fn an_overdue_end_that_ends_after_all_lets_the_keeper_go_on_by_itself() {
    let (rig, release) = pending_end(Arc::new(|_| Setup::default()), Faults::default());
    rig.advance(END_FINAL_BOUND);
    rig.show();
    rig.wait(|view| view.camera_end == CameraEnd::Overdue);
    release.release();
    let view = rig.running(2);
    assert_eq!(view.camera_end, CameraEnd::NotAwaited);
}

/// The keeper publishes what the ending says, and nothing of its own: an
/// ending that says `Ending` whatever the clock reads stays awaited long
/// past five seconds; once it says `NotEnded`, the next turn says overdue.
#[test]
fn the_keeper_has_no_bound_of_its_own() {
    let told = Arc::new(Mutex::new(EndState::Ending));
    let rig = rig_with_faults(Faults {
        end_script: EndScript::Told(Arc::clone(&told)),
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    rig.keeper().not_shown();
    rig.wait_closed(GUARD);
    for _ in 0..3 {
        rig.advance(Duration::from_secs(60));
        rig.turns(2);
        assert_eq!(rig.view().camera_end, CameraEnd::Awaited);
    }
    *told.lock().unwrap() = EndState::NotEnded;
    rig.wait_turn();
    assert_eq!(rig.view().camera_end, CameraEnd::Overdue);
    *told.lock().unwrap() = EndState::Ended(How::ByItself);
    rig.stopped();
}

/// A died loop's stop with a held ending, past its join; the release.
fn died_pending(faults: Faults) -> (Rig, Release) {
    let release = Release::default();
    let mut rig = held_end_rig(&release, dying(), faults);
    rig.show();
    rig.feed();
    rig.wait(|view| view.phase == Phase::Stopping && view.status.is_none());
    (rig, release)
}

/// A loop that ended by itself is recorded only when its camera has ended,
/// however many turns pass before, with the counts of the turn it died in.
#[test]
fn a_died_loop_whose_end_is_pending_records_its_failure_when_it_ends() {
    let (rig, release) = died_pending(Faults::default());
    rig.turns(3);
    let view = rig.view();
    assert_eq!(
        (view.phase, view.camera_end, view.start_error),
        (Phase::Stopping, CameraEnd::Awaited, None)
    );
    release.release();
    let view = rig.wait(|view| view.start_error.is_some());
    assert_eq!(
        (view.phase, view.start_error),
        (Phase::Idle, Some(ended_by_itself(OUTPUT_FATAL)))
    );
}

/// The record a turn settles is that turn's failure: a loop that died is
/// not started again by the turn whose poll finds its end, nor later
/// (the user re-arms such a loop), with the window shown throughout.
#[test]
fn a_died_loop_is_not_restarted_in_the_turn_its_end_is_polled_ended() {
    let (rig, release) = died_pending(Faults::default());
    release.release();
    rig.wait(|view| view.start_error.is_some());
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "a died loop was restarted");
}

/// The window's demand ending and returning during the pending end re-arms
/// the died loop as it always did: it starts again once the end has come.
#[test]
fn a_window_hidden_and_shown_while_a_died_loops_end_is_pending_rearms_at_ended() {
    let (mut rig, release) = died_pending(Faults::default());
    rig.keeper().not_shown();
    rig.turns(2);
    rig.show();
    rig.turns(2);
    assert_eq!(rig.starts(), 1, "a start while the end is pending");
    release.release();
    rig.feed();
    assert_eq!(rig.starts(), 2);
}

/// On a source that answers the count: a loop a reader started while the
/// window was never shown dies; the window appearing during its pending
/// end does not re-arm it (the window's first return after a loop died
/// while it was not shown restarts nothing), also once the end has come.
#[test]
fn a_window_that_appears_while_a_died_loops_end_is_pending_does_not_rearm() {
    let release = Release::default();
    let faults = Faults {
        demand: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
        ..Faults::default()
    };
    let mut rig = held_end_rig(&release, dying(), faults);
    rig.feed();
    rig.wait(|view| view.phase == Phase::Stopping && view.status.is_none());
    rig.show();
    rig.turns(2);
    release.release();
    rig.wait(|view| view.start_error.is_some());
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "the window's appearance re-armed it");
}

/// On a source that answers the count, with the window shown throughout:
/// a new reader demand during a died loop's pending end does not re-arm
/// it, also once the end has come.
#[test]
fn a_reader_edge_while_a_died_loops_end_is_pending_does_not_rearm() {
    let demand = Arc::new(Mutex::new(ReaderCount::Known(0)));
    let (rig, release) = died_pending(Faults {
        demand: Some(Arc::clone(&demand)),
        ..Faults::default()
    });
    *demand.lock().unwrap() = ReaderCount::Known(1);
    rig.turns(2);
    release.release();
    rig.wait(|view| view.start_error.is_some());
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "a reader's edge re-armed it");
}

/// The user's retry during a died loop's pending end starts nothing while
/// the end is pending, and re-arms the loop: it starts once the end has
/// come.
#[test]
fn a_users_retry_during_a_died_loops_pending_end_restarts_when_it_ends() {
    let (mut rig, release) = died_pending(Faults::default());
    rig.retry(RetryCause::User);
    rig.turns(2);
    assert_eq!(rig.starts(), 1, "a start while the end is pending");
    release.release();
    rig.feed();
    assert_eq!(rig.starts(), 2);
}

/// A loop released for feeding nothing whose detector is gone too, with
/// its end pending: one record, the detector's, written when the end has
/// come; the release's own is never published.
#[test]
fn a_released_loop_whose_detector_is_gone_records_the_detectors_failure_once() {
    let release = Release::default();
    let (setups, _) = failing_detectors(0, |driver| driver.set_room(false));
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        setups,
        ReaderCount::Known(1),
        SessionState::NotFeeding,
        Faults {
            end_script: EndScript::Held(release.clone()),
            ..Faults::default()
        },
    );
    // As `a_detector_stop_that_meets_a_release_is_recorded_as_the_detectors`.
    rig.begin(1);
    rig.advance(Duration::from_millis(9_500));
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running, "released too early");
    rig.give_up();
    rig.gone_seen();
    let woken = recorded_wakes(&rig);
    rig.advance(Duration::from_millis(600));
    rig.wait_closed(GUARD);
    rig.turns(2);
    let view = rig.view();
    assert_eq!((view.phase, view.start_error), (Phase::Stopping, None));
    release.release();
    assert_eq!(rig.stopped_with_record(), Some(STOPPED_ON_DETECTOR));
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "a reader restarted it");
    let errors: Vec<StartError> = woken
        .lock()
        .unwrap()
        .iter()
        .filter_map(|seen| seen.error)
        .collect();
    assert_eq!(errors, [STOPPED_ON_DETECTOR]);
}

/// The reader count and the listing go on while an end is pending: the
/// view's count follows a reader arriving, and a list asked for is made.
#[test]
fn readers_and_listing_go_on_while_an_end_is_pending() {
    let demand = Arc::new(Mutex::new(ReaderCount::Known(0)));
    let faults = Faults {
        demand: Some(Arc::clone(&demand)),
        listing: Some(Arc::new(Mutex::new(vec![device("a")]))),
        ..Faults::default()
    };
    let (rig, _release) = pending_end(Arc::new(|_| Setup::default()), faults);
    *demand.lock().unwrap() = ReaderCount::Known(1);
    rig.wait(|view| view.readers == ReaderCount::Known(1));
    let listed = rig.view().cameras_listed;
    rig.list();
    rig.wait(|view| view.cameras_listed > listed);
    assert_eq!(rig.view().phase, Phase::Stopping);
    assert_eq!(rig.starts(), 1);
}

/// A quit stops the running loop; its camera's end is held, so the keeper's
/// thread waits for it past the interface thread's bound, and ends when
/// the ending says `Ended`.
#[test]
fn a_quit_with_a_pending_end_waits_for_it() {
    let release = Release::default();
    let rig = held_end_rig(&release, Arc::new(|_| Setup::default()), Faults::default());
    rig.show();
    rig.running(1);
    let outcome = rig.answers(|keeper| keeper.quit_and_wait(SHORT));
    assert_eq!(outcome, QuitOutcome::StillStopping);
    assert!(!rig.keeper().thread_ended());
    assert_eq!(rig.view().phase, Phase::Stopping);
    release.release();
    assert_eq!(rig.keeper().quit_and_wait(GUARD), QuitOutcome::Stopped);
}

/// A quit with no loop and an end pending from an earlier stop waits for
/// that end, and ends idle when it comes.
#[test]
fn a_quit_with_a_pending_end_and_no_loop_waits_for_it() {
    let (rig, release) = pending_end(Arc::new(|_| Setup::default()), Faults::default());
    let outcome = rig.answers(|keeper| keeper.quit_and_wait(SHORT));
    assert_eq!(outcome, QuitOutcome::StillStopping);
    release.release();
    assert_eq!(rig.keeper().quit_and_wait(GUARD), QuitOutcome::Stopped);
    let view = rig.view();
    assert_eq!(
        (view.phase, view.camera_end),
        (Phase::Idle, CameraEnd::NotAwaited)
    );
}

/// `end` and every poll are given the keeper's clock: the rig's, which
/// stands still unless the test moves it.
#[test]
fn the_end_is_asked_with_the_keepers_clock() {
    let release = Release::default();
    let rig = held_end_rig(&release, Arc::new(|_| Setup::default()), Faults::default());
    rig.advance(Duration::from_secs(7));
    rig.show();
    rig.running(1);
    let asked = rig.now();
    rig.keeper().not_shown();
    rig.wait(|view| view.status.is_none());
    assert_eq!(*rig.end_nows.ends.lock().unwrap(), [asked]);
    let polls = rig.end_nows.polls.lock().unwrap().clone();
    assert!(polls.len() >= 2, "{polls:?}");
    assert!(polls.iter().all(|&now| now == asked), "{polls:?}");
    rig.advance(Duration::from_secs(1));
    rig.wait_turn();
    let last = rig.end_nows.polls.lock().unwrap().last().copied();
    assert_eq!(last, Some(asked + Duration::from_secs(1)));
    release.release();
    rig.stopped();
}

#[test]
fn an_ordinary_stop_publishes_no_capture_error() {
    let closed_hold = Gate::default();
    let mut rig = rig_with_faults(Faults {
        end_call_closed_hold: Some(closed_hold.clone()),
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.last_feed().deliver(1, 0);
    rig.wait_sent(2);
    rig.last_feed().deliver(2, 33);
    rig.wait_sent(3);
    let baseline = rig.view().status.unwrap().neutral_sent;
    rig.keeper().not_shown();
    // The keeper is held inside its close, after the capture closed: the
    // loop reads the closed feed while the stop is still under way. The
    // gate has no limit of its own: it stays closed through every look
    // until the test opens it below.
    let status = rig
        .keeper()
        .wait_for_view(
            |view| {
                view.status.is_some_and(|status| {
                    status.capture_standing.is_some() || status.inference == InferenceState::Stopped
                })
            },
            20,
        )
        .and_then(|view| view.status)
        .expect("the loop neither handed the closed feed over nor stopped");
    assert_eq!(status.capture, None, "the stop read as a capture error");
    assert_eq!(status.capture_standing, None);
    assert_eq!(
        status.neutral_sent, baseline,
        "a neutral frame for the stop"
    );
    closed_hold.open();
    rig.stopped();
}

#[test]
fn the_loop_has_ended_while_the_camera_is_still_closing() {
    let gate = Gate::default();
    let rig = rig_with_faults(Faults {
        end_call_hold: Some(gate.clone()),
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    rig.keeper().not_shown();
    // 20 looks of at most `TICK` each; the gate has no limit of its own and
    // stays closed through them until the test opens it below.
    rig.keeper()
        .wait_for_view(|view| view.status.is_some_and(|status| !status.running), 20)
        .expect("the loop runs on while the camera closes");
    gate.open();
    rig.stopped();
}

#[test]
fn the_camera_is_closed_once_per_started_loop() {
    let mut rig = rig_attempting(failing_once());
    rig.show();
    rig.wait(|view| view.start_error.is_some());
    assert_eq!(
        rig.closed(),
        0,
        "a start that opened nothing closed a camera"
    );
    for generation in 1..=2 {
        rig.keeper().not_shown();
        rig.show();
        rig.running(generation);
        rig.feed();
        rig.keeper().not_shown();
        rig.stopped();
        assert_eq!(rig.closed(), generation);
        assert!(rig.capture_closed());
    }
    assert_eq!(rig.starts(), 3);
}

#[test]
fn a_loop_that_died_closes_its_camera() {
    let mut rig = rig_of(Arc::new(|_| Setup {
        camera_fails: Some(OUTPUT_FATAL),
        ..Setup::default()
    }));
    rig.show();
    rig.feed();
    rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    assert_eq!(rig.closed(), 1);
    assert!(rig.capture_closed());
}

/// Pins the contract of `LoopSource::start` as the fake source honours it
/// (a camera opened before an `Err` is closed by the source), and that the
/// keeper reports the error; the keeper itself cannot enforce the close.
#[test]
fn a_start_that_fails_after_opening_the_camera_leaves_it_closed() {
    let rig = rig_attempting(Arc::new(|_| Attempt::FailAfterOpen(ABSENT)));
    rig.show();
    let view = rig.wait(|view| view.start_error.is_some());
    assert_eq!(
        (view.phase, view.start_error),
        (Phase::Idle, Some(start_failed(ABSENT)))
    );
    assert_eq!(rig.closed(), 1);
}

/// Pins the contract of `LoopSource::start` as the fake source honours it
/// (a camera opened before a panic is closed by the unwinding), and that the
/// keeper survives the panic and reports it; the keeper itself cannot
/// enforce the close.
#[test]
fn a_start_that_panics_after_opening_the_camera_leaves_it_closed() {
    let rig = rig_attempting(Arc::new(|_| Attempt::PanicAfterOpen));
    rig.show();
    let view = rig.wait(|view| view.start_error.is_some());
    assert_eq!(view.start_error, Some(start_failed(OUTPUT_FATAL)));
    assert_eq!(rig.closed(), 1);
}

/// A rig whose cameras' `end` closes the capture and then panics.
fn end_panics_rig() -> Rig {
    rig_with_faults(Faults {
        end_panics: true,
        ..Faults::default()
    })
}

/// A panic in `end` does not stop the stop (the loop is joined), but
/// nothing is known of the close, so the device is not taken as released:
/// the end is overdue at once and for good, and no loop starts again.
/// The keeper's thread is left polling an ending that never ends until the
/// test process exits; under nextest each test is its own process.
#[test]
fn a_camera_whose_end_panics_is_not_released_and_nothing_starts() {
    let mut rig = end_panics_rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.keeper().not_shown();
    let view = rig.wait(|view| view.status.is_none());
    assert_eq!(
        (view.phase, view.camera_end),
        (Phase::Stopping, CameraEnd::Overdue)
    );
    assert!(rig.capture_closed());
    rig.show();
    rig.advance(Duration::from_secs(3600));
    rig.turns(3);
    let view = rig.view();
    assert_eq!(
        (view.phase, view.camera_end),
        (Phase::Stopping, CameraEnd::Overdue)
    );
    assert_eq!(rig.starts(), 1, "a loop started after the panic");
}

/// A quit after a panic in `end` waits for an end that never comes and
/// gives up at the interface thread's bound. The keeper's thread is left
/// polling an ending that never ends until the test process exits; under
/// nextest each test is its own process.
#[test]
fn a_quit_after_a_panicking_end_reports_still_stopping() {
    let rig = end_panics_rig();
    rig.show();
    rig.running(1);
    rig.keeper().not_shown();
    rig.wait(|view| view.camera_end == CameraEnd::Overdue);
    let outcome = rig.answers(|keeper| keeper.quit_and_wait(SHORT));
    assert_eq!(outcome, QuitOutcome::StillStopping);
    assert!(!rig.keeper().thread_ended());
}

/// A panic in an ending's `state` (the trait promises only that it never
/// blocks) leaves nothing known of the device: the end is overdue for good,
/// the keeper's thread goes on turning, nothing starts, and a quit gives up
/// at its bound. The keeper's thread is left polling an ending that never
/// ends until the test process exits; under nextest each test is its own
/// process.
#[test]
fn an_ending_whose_state_panics_is_overdue_and_the_keeper_turns_on() {
    let rig = rig_with_faults(Faults {
        end_script: EndScript::Panics,
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    rig.keeper().not_shown();
    let view = rig.wait(|view| view.status.is_none());
    assert_eq!(
        (view.phase, view.camera_end),
        (Phase::Stopping, CameraEnd::Overdue)
    );
    rig.show();
    rig.turns(3);
    let view = rig.view();
    assert_eq!(
        (view.phase, view.camera_end),
        (Phase::Stopping, CameraEnd::Overdue)
    );
    assert_eq!(rig.starts(), 1, "a loop started after the panic");
    let outcome = rig.answers(|keeper| keeper.quit_and_wait(SHORT));
    assert_eq!(outcome, QuitOutcome::StillStopping);
}

#[test]
fn a_panicking_signals_call_reads_as_unknown() {
    let faults = Faults {
        signals_panic: true,
        ..Faults::default()
    };
    let mut rig = rig_faulty(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup {
            camera: Box::new(|camera| camera.set_readers(ReaderCount::Known(1))),
            ..Setup::default()
        }),
        settings(FaceLostSetting::StrongBlur),
        faults,
    );
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    // `keeps_loop` panics on every turn; the loop must keep its phase and
    // nothing may claim it failed.
    rig.wait_turn();
    rig.wait_turn();
    // On the test thread, as the window calls it: a panic would fail here.
    let view = rig.view();
    assert_eq!(view.readers, ReaderCount::Unknown);
    assert_eq!(view.session, SessionState::Unknown);
    assert_eq!(view.phase, Phase::Running);
    assert_eq!(view.start_error, None);
}

#[test]
fn a_reader_leaving_while_hidden_stops_the_camera() {
    let readers = Arc::new(Mutex::new(ReaderCount::Known(1)));
    let faults = Faults {
        readers: Some(Arc::clone(&readers)),
        ..Faults::default()
    };
    let mut rig = rig_faulty(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
        faults,
    );
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait(|view| view.readers == ReaderCount::Known(1));
    rig.keeper().not_shown();
    rig.wait_turn();
    rig.wait_turn();
    assert_eq!(rig.view().phase, Phase::Running, "a reader's loop stopped");
    assert_eq!(rig.closed(), 0);
    *readers.lock().unwrap() = ReaderCount::Known(0);
    rig.stopped();
    assert_eq!(rig.closed(), 1);
    assert!(rig.capture_closed());
}

/// The keeper's behaviour on a source that answers `None` to `readers`
/// (no reader demand: Linux) when its signals answer
/// `keeps_loop == false` on an unknown count (this rig's `FakeSignals`
/// carries its own copy of that rule): with the window hidden the loop
/// stops, and nothing starts it again until the window is shown, since a
/// stopped loop has no signals. With reader demand, a known count starts
/// it again (`an_unknown_count_stops_a_loop_kept_only_by_a_reader_and_a_
/// known_one_starts_it_again`). The real source's rule itself is pinned by
/// `keeps_loop_is_true_only_for_a_known_count_above_zero` in
/// `tests/source.rs`.
#[test]
fn an_unknown_count_with_the_window_hidden_stops_the_loop_for_good() {
    let faults = Faults {
        readers: Some(Arc::new(Mutex::new(ReaderCount::Unknown))),
        ..Faults::default()
    };
    let mut rig = rig_faulty(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
        faults,
    );
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.keeper().not_shown();
    rig.stopped();
    assert_eq!(rig.closed(), 1);
    for _ in 0..3 {
        rig.wait_turn();
    }
    assert_eq!(rig.view().phase, Phase::Idle);
    assert_eq!(rig.starts(), 1, "a loop started with the window hidden");
    rig.show();
    rig.running(2);
}

#[test]
fn quit_during_a_start_closes_the_loop_it_started() {
    let mut rig = rig_attempting(Arc::new(|_| Attempt::HoldThenStart));
    rig.show();
    rig.gate.wait_entered();
    let keeper = rig.keeper.take().unwrap();
    let (done, dropped) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        drop(keeper);
        let _ = done.send(());
    });
    let returned = dropped.recv_timeout(BOUND);
    rig.gate.open();
    assert!(returned.is_ok(), "dropping the keeper waited for the start");
    rig.feed();
    // The keeper closes the camera only on its way to stopping the loop.
    rig.wait_closed(GUARD);
    assert!(rig.capture_closed());
}

#[test]
fn a_hide_and_show_between_two_turns_keeps_the_running_loop() {
    let gate = Gate::default();
    let faults = Faults {
        keeps_gate: Some(gate.clone()),
        ..Faults::default()
    };
    let rig = rig_faulty(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
        faults,
    );
    rig.show();
    rig.running(1);
    // The keeper thread is inside a running turn, past its look: no turn
    // can see the hide alone.
    gate.wait_entered();
    rig.answers(Keeper::not_shown);
    rig.show();
    gate.open();
    rig.wait_turn();
    rig.wait_turn();
    let view = rig.view();
    assert_eq!((view.phase, view.generation), (Phase::Running, 1));
    assert_eq!(rig.closed(), 0, "the camera went off and on");
}

#[test]
fn a_setting_changed_during_a_start_reaches_the_loop_in_that_turn() {
    let keeps_gate = Gate::default();
    let faults = Faults {
        keeps_gate: Some(keeps_gate.clone()),
        ..Faults::default()
    };
    let mut rig = rig_faulty(
        Arc::new(|_| Attempt::HoldThenStart),
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
        faults,
    );
    rig.show();
    rig.gate.wait_entered();
    let mut changed = settings(FaceLostSetting::StrongBlur);
    changed.render.mosaic = garim_render::MosaicSize::Coarse;
    rig.answers(move |keeper| keeper.set_settings(changed));
    rig.gate.open();
    rig.running(1);
    // B reaches the loop before the next turn asks the signals: that turn
    // is held inside `keeps_loop` while the frame is drawn.
    keeps_gate.wait_entered();
    rig.feed();
    rig.wait_sent(1);
    let observer = rig.last_feed().observer();
    rig.last_feed().deliver(1, 0);
    observer.wait_for(2, GUARD).unwrap();
    assert!(
        filled(&observer.record(1).unwrap(), face_a(), CHECKER_MEAN),
        "the change waited for a later turn"
    );
}

#[test]
fn a_setting_changed_while_a_start_runs_wins() {
    let mut rig = rig_attempting(Arc::new(|_| Attempt::HoldThenStart));
    rig.show();
    rig.gate.wait_entered();
    let mut changed = settings(FaceLostSetting::StrongBlur);
    changed.render.mosaic = garim_render::MosaicSize::Coarse;
    rig.answers(move |keeper| keeper.set_settings(changed));
    rig.gate.open();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.wait_turn();
    let observer = rig.last_feed().observer();
    rig.last_feed().deliver(1, 0);
    observer.wait_for(2, GUARD).unwrap();
    assert!(
        filled(&observer.record(1).unwrap(), face_a(), CHECKER_MEAN),
        "the loop runs with the older setting"
    );
}

/// The pass is dated at the keeper's clock, which then moves past the
/// lease by `advance` alone. The plain rig's source starts without moving
/// the clock (`Attempt::Start`), so the pass is still in force while the
/// loop starts and is fed. The decision is pinned without time by the pure
/// tests in `keeper.rs`.
#[test]
fn the_lease_lapsing_stops_the_camera() {
    let mut rig = rig();
    rig.keeper().shown(rig.now());
    rig.running(1);
    rig.feed();
    rig.advance(PASS_LEASE + TICK);
    // No pass renews the lease; the waits call `view` and `take_preview`
    // all along, which must not renew it.
    let _ = rig.keeper().take_preview();
    rig.stopped();
    assert_eq!(rig.starts(), 1);
}

/// The window's pass is dated at the keeper's clock; the start moves the
/// clock past the lease, as a start that waited that long with no drawn
/// pass, and then asks: the window no longer counts as shown and no reader
/// was counted, so the start is given up: no failure, no loop, no start
/// again while no pass comes.
#[test]
fn a_window_start_that_outlives_the_lease_without_a_drawn_pass_is_given_up() {
    let rig = rig_attempting(Arc::new(|_| Attempt::AdvanceThenAsk(PASS_LEASE + TICK)));
    rig.keeper().shown(rig.now());
    // The start is counted when it begins, in `Starting`.
    let idle = rig.wait(|view| rig.starts() == 1 && view.phase == Phase::Idle);
    assert_eq!(idle.start_error, None, "given up, not failed");
    assert_eq!(idle.generation, 0);
    rig.turns(2);
    assert_eq!(rig.starts(), 1);
    assert_eq!(rig.view().phase, Phase::Idle);
}

#[test]
fn quit_does_not_wait_for_the_pipeline() {
    let mut rig = stuck_rig();
    let keeper = rig.keeper.take().unwrap();
    let (done, dropped) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        drop(keeper);
        let _ = done.send(());
    });
    let returned = dropped.recv_timeout(BOUND);
    rig.last_feed().close();
    assert!(returned.is_ok(), "dropping the keeper waited for the loop");
}

/// A bound that no test reaches: a call given it returns only because the
/// loop stopped.
const HOUR: Duration = Duration::from_secs(3600);

/// A bound a held stop always outlasts (a hold ends only when the test
/// releases it), well below [`BOUND`].
const SHORT: Duration = Duration::from_millis(200);

/// Starts loop 1 and waits until it has sent a frame.
fn running_rig() -> Rig {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig
}

#[test]
fn quit_and_wait_returns_stopped_after_the_camera_is_closed() {
    let rig = running_rig();
    assert_eq!(rig.keeper().quit_and_wait(GUARD), QuitOutcome::Stopped);
    // No wait after the return: the close and the source's drop are done.
    assert!(rig.each_closed.try_recv().is_ok(), "the camera is open");
    assert!(rig.source_dropped.try_recv().is_ok(), "the thread runs on");
}

#[test]
fn quit_and_wait_with_no_loop_is_stopped() {
    let rig = rig();
    assert_eq!(rig.keeper().quit_and_wait(GUARD), QuitOutcome::Stopped);
    assert!(rig.source_dropped.try_recv().is_ok(), "the thread runs on");
    assert_eq!(rig.closed(), 0);
}

#[test]
fn quit_and_wait_returns_as_soon_as_the_loop_stopped() {
    let rig = running_rig();
    let outcome = rig.answers(|keeper| keeper.quit_and_wait(HOUR));
    assert_eq!(outcome, QuitOutcome::Stopped);
}

#[test]
fn a_second_quit_and_wait_is_stopped_at_once() {
    let rig = running_rig();
    assert_eq!(rig.keeper().quit_and_wait(GUARD), QuitOutcome::Stopped);
    let again = rig.answers(|keeper| keeper.quit_and_wait(HOUR));
    assert_eq!(again, QuitOutcome::Stopped);
}

#[test]
fn quit_and_wait_gives_up_at_its_bound_on_a_stuck_loop() {
    let mut rig = stuck_rig();
    let outcome = rig.answers(|keeper| keeper.quit_and_wait(SHORT));
    // At once: nothing else ends the held cover, and a stop that is still
    // joining needs it ended.
    rig.last_feed().close();
    assert_eq!(outcome, QuitOutcome::StillStopping);
    assert_eq!(rig.keeper().quit_and_wait(GUARD), QuitOutcome::Stopped);
}

#[test]
fn quit_and_wait_during_a_held_start_gives_up_and_the_started_loop_is_closed_later() {
    let mut rig = rig_attempting(Arc::new(|_| Attempt::HoldThenStart));
    rig.show();
    rig.gate.wait_entered();
    let outcome = rig.keeper().quit_and_wait(SHORT);
    rig.gate.open();
    assert_eq!(outcome, QuitOutcome::StillStopping);
    rig.feed();
    rig.wait_closed(GUARD);
    assert_eq!(rig.keeper().quit_and_wait(GUARD), QuitOutcome::Stopped);
}

#[test]
fn a_quit_during_a_stop_already_running_gives_up_then_ends_on_release() {
    let mut rig = stuck_rig();
    rig.answers(Keeper::not_shown);
    // The stop has begun: the camera is closed, the join is held.
    rig.wait_closed(BOUND);
    let outcome = rig.answers(|keeper| keeper.quit_and_wait(SHORT));
    rig.last_feed().close();
    assert_eq!(outcome, QuitOutcome::StillStopping);
    assert_eq!(rig.keeper().quit_and_wait(GUARD), QuitOutcome::Stopped);
}

#[test]
fn quit_and_wait_returns_when_the_keeper_thread_panicked() {
    let rig = rig_with_faults(Faults {
        source_drop_panics: true,
        ..Faults::default()
    });
    rig.wait_turn();
    // The join, and so its log line, happen on the thread that calls.
    let (outcome, errors) = rig.answers(|keeper| errors_logged(|| keeper.quit_and_wait(HOUR)));
    assert_eq!(outcome, QuitOutcome::Stopped);
    assert!(rig.source_dropped.try_recv().is_ok(), "the source lives");
    let panicked = errors
        .lines()
        .filter(|line| line.contains("the keeper thread panicked"))
        .count();
    assert_eq!(panicked, 1, "{errors}");
}

/// Runs `call` and returns its answer with the ERROR lines logged on this
/// thread meanwhile, through a subscriber scoped to this thread. Only this
/// test's thread ever reaches the line it looks for, so no other thread
/// can have settled that line's callsite before the capture.
fn errors_logged<T>(call: impl FnOnce() -> T) -> (T, String) {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&lines);
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::ERROR)
        .with_writer(move || Sink(Arc::clone(&sink)))
        .finish();
    let answer = tracing::subscriber::with_default(subscriber, call);
    let text = String::from_utf8_lossy(&lines.lock().unwrap()).into_owned();
    (answer, text)
}

/// Appends what the subscriber writes to the shared buffer.
struct Sink(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn begin_quit_returns_without_waiting() {
    let mut rig = stuck_rig();
    rig.answers(Keeper::begin_quit);
    // The stop it began closes the camera before the held join.
    rig.wait_closed(BOUND);
    rig.last_feed().close();
    assert_eq!(rig.keeper().quit_and_wait(GUARD), QuitOutcome::Stopped);
}

#[test]
fn view_does_not_wait_behind_a_stuck_stop() {
    let rig = stuck_rig();
    rig.answers(Keeper::not_shown);
    let view =
        rig.answers(|keeper| keeper.wait_for_view(|view| view.phase == Phase::Stopping, LOOKS));
    let view = view.expect("the keeper never began the stop");
    assert!(view.status.is_some(), "the stopping loop's status is gone");
    let again = rig.answers(Keeper::view);
    assert_eq!(again.phase, Phase::Stopping);
    rig.answers(Keeper::not_shown);
    rig.answers(|keeper| keeper.set_settings(settings(FaceLostSetting::ShowAsIs)));
    let taken = rig.answers(|keeper| keeper.take_preview().is_none());
    assert!(taken, "a reader of the stopping loop was handed out");
}

#[test]
fn a_frame_sent_during_a_stuck_stop_is_still_seen() {
    let mut rig = rig_of(Arc::new(|_| Setup {
        detect: script(|n| {
            if n == 2 {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        ..holding_cover()
    }));
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.last_feed().deliver(1, 0);
    rig.last_feed().cover.wait_held(1);
    rig.last_feed().deliver(2, 100);
    rig.last_feed().detector.wait_held(1);
    assert_eq!(rig.view().published, Some(PolicyOutput::Neutral));
    rig.answers(Keeper::not_shown);
    rig.answers(|keeper| keeper.wait_for_view(|view| view.phase == Phase::Stopping, LOOKS))
        .expect("the keeper never began the stop");
    // Frame 1 finishes its send; the stop then waits for the inference
    // thread, held inside the detection of frame 2.
    rig.last_feed().cover.release();
    rig.last_feed().observer().wait_for(2, GUARD).unwrap();
    // The observer counts the hand-off; the loop records what it published
    // just after. The phase stays `Stopping` meanwhile: the detector is held.
    rig.wait(|view| view.published == Some(PolicyOutput::Covered));
    let view = rig.answers(Keeper::view);
    assert_eq!(view.phase, Phase::Stopping);
    assert_eq!(view.published, Some(PolicyOutput::Covered));
    rig.last_feed().detector.release();
    rig.stopped();
    assert_eq!(rig.view().published, Some(PolicyOutput::Covered));
}

const AS_IS: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);

/// A rig whose loops detect nothing under "show as is"; loop `k` (from 0)
/// above 0 makes its camera only once `gate` opens.
fn as_is_rig(gate: &Gate) -> Rig {
    let gate = gate.clone();
    rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(move |k| {
            let gate = gate.clone();
            Setup {
                detect: script(|n| {
                    if n == 3 {
                        Step::Hold([None, None])
                    } else {
                        NOTHING
                    }
                }),
                camera: Box::new(move |_| {
                    if k > 0 {
                        gate.wait();
                    }
                }),
                ..Setup::default()
            }
        }),
        settings(FaceLostSetting::ShowAsIs),
    )
}

/// Runs loop 1 until a reader took a bare "show as is" frame, then stops it.
fn publish_as_is_and_stop(rig: &mut Rig) {
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    let observer = rig.last_feed().observer();
    rig.last_feed().deliver(1, 0);
    observer.wait_for(2, GUARD).unwrap();
    rig.last_feed().deliver(2, 600);
    observer.wait_for(3, GUARD).unwrap();
    assert_eq!(observer.record(2).unwrap().policy, AS_IS);
    // Frame 3's detection holds the inference thread, so closing the
    // camera hands the output nothing: no neutral frame follows the bare
    // one before the loop stops.
    rig.last_feed().deliver(3, 700);
    rig.last_feed().detector.wait_held(1);
    rig.keeper().not_shown();
    rig.wait(|view| view.status.is_some_and(|status| !status.running));
    rig.last_feed().detector.release();
    rig.stopped();
    assert_eq!(observer.sent(), 3);
}

#[test]
fn a_dropped_pipeline_keeps_its_last_published_as_is_warning() {
    let mut rig = as_is_rig(&Gate::default());
    publish_as_is_and_stop(&mut rig);
    let view = rig.view();
    assert_eq!((view.phase, view.status), (Phase::Idle, None));
    assert_eq!(view.published, Some(AS_IS));
}

#[test]
fn an_ordinary_stop_under_show_as_is_leaves_the_bare_frame_as_last_published() {
    // No detection holds the inference thread here, so it reads the closed
    // feed at the stop. Were the stop asked for only after the camera's
    // close, that read could hand a capture error's neutral frame over in
    // a race with the stop; asked for first, the read is dropped and the
    // bare frame stays the last one published.
    let mut rig = as_is_rig(&Gate::default());
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    let observer = rig.last_feed().observer();
    rig.last_feed().deliver(1, 0);
    observer.wait_for(2, GUARD).unwrap();
    rig.last_feed().deliver(2, 600);
    observer.wait_for(3, GUARD).unwrap();
    assert_eq!(observer.record(2).unwrap().policy, AS_IS);
    rig.keeper().not_shown();
    rig.stopped();
    assert_eq!(rig.view().published, Some(AS_IS));
}

#[test]
fn a_restarted_loop_keeps_the_last_published_policy_until_a_newer_frame_is_sent() {
    let gate = Gate::default();
    let mut rig = as_is_rig(&gate);
    let _opens = Opens::of([gate.clone()]);
    publish_as_is_and_stop(&mut rig);
    rig.show();
    rig.running(2);
    rig.feed();
    gate.wait_entered();
    // Loop 2 has sent nothing: its status says `None`, which must not
    // erase what the reader may still show.
    let view = rig.view();
    assert_eq!(view.status.map(|status| status.published), Some(None));
    assert_eq!(view.published, Some(AS_IS));
    rig.wait_turn();
    assert_eq!(rig.view().published, Some(AS_IS));
    gate.open();
    rig.wait(|view| view.published == Some(PolicyOutput::Neutral));
}

#[test]
fn a_start_that_fails_is_reported_and_no_reader_exists() {
    let rig = rig_attempting(Arc::new(|_| Attempt::Fail(ABSENT)));
    rig.show();
    let view = rig.wait(|view| view.start_error.is_some());
    assert_eq!(view.start_error, Some(start_failed(ABSENT)));
    assert_eq!(view.phase, Phase::Idle);
    assert_eq!(view.status, None);
    assert_eq!(view.generation, 0);
    assert_eq!(view.readers, ReaderCount::Unknown);
    assert!(rig.keeper().take_preview().is_none());
}

/// Fails the first start, then starts.
fn failing_once() -> Attempts {
    Arc::new(|k| {
        if k == 0 {
            Attempt::Fail(ABSENT)
        } else {
            Attempt::Start
        }
    })
}

#[test]
fn a_failed_start_is_tried_again_only_after_the_window_was_not_shown() {
    let rig = rig_attempting(failing_once());
    rig.show();
    rig.wait(|view| view.start_error.is_some());
    for _ in 0..3 {
        rig.show();
        rig.wait_turn();
    }
    assert_eq!(rig.starts(), 1, "a failed start was retried by itself");
    rig.keeper().not_shown();
    rig.wait_turn();
    assert_eq!(rig.starts(), 1, "started while not shown");
    rig.show();
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn a_quick_hide_and_show_between_two_turns_still_rearms_a_failed_start() {
    let rig = rig_attempting(Arc::new(|k| {
        if k == 0 {
            Attempt::HoldThenFail(ABSENT)
        } else {
            Attempt::Start
        }
    }));
    rig.show();
    // The keeper thread is inside the start: no turn can see the hide.
    rig.gate.wait_entered();
    assert_eq!(rig.answers(Keeper::view).phase, Phase::Starting);
    rig.answers(Keeper::not_shown);
    rig.show();
    rig.gate.open();
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn a_successful_start_clears_the_error() {
    let rig = rig_attempting(failing_once());
    rig.show();
    rig.wait(|view| view.start_error.is_some());
    rig.keeper().not_shown();
    rig.show();
    let view = rig.running(1);
    assert_eq!(view.start_error, None);
}

#[test]
fn a_loop_that_died_shows_its_error_and_waits_for_the_demand_to_return() {
    let mut rig = rig_of(Arc::new(|k| Setup {
        camera_fails: (k == 0).then_some(OUTPUT_FATAL),
        ..Setup::default()
    }));
    rig.show();
    rig.feed();
    let view = rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    assert_eq!(view.start_error, Some(ended_by_itself(OUTPUT_FATAL)));
    assert_eq!(view.status, None);
    for _ in 0..3 {
        rig.wait_turn();
    }
    assert_eq!(rig.starts(), 1, "a dead loop was restarted by itself");
    rig.keeper().not_shown();
    rig.show();
    rig.running(2);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn signals_are_not_started_until_the_output_thread_made_the_camera() {
    let gate = Gate::default();
    let held = gate.clone();
    let mut rig = rig_of(Arc::new(move |_| {
        let gate = held.clone();
        Setup {
            camera: Box::new(move |camera| {
                gate.wait();
                camera.set_readers(ReaderCount::Known(1));
                camera.set_session(SessionState::Owner);
            }),
            ..Setup::default()
        }
    }));
    let _opens = Opens::of([gate.clone()]);
    rig.show();
    rig.running(1);
    rig.feed();
    gate.wait_entered();
    let view = rig.view();
    assert_eq!(view.readers, ReaderCount::Unknown);
    assert_eq!(view.session, SessionState::NotStarted);
    // Not kept by a reader: hiding the window stops the loop.
    rig.keeper().not_shown();
    rig.answers(|keeper| keeper.wait_for_view(|view| view.phase == Phase::Stopping, LOOKS))
        .expect("an unknown reader count kept the loop");
    gate.open();
    rig.stopped();
}

#[test]
fn a_reader_keeps_the_loop_when_the_window_is_not_shown_and_copies_stop() {
    let mut rig = rig_of(Arc::new(|_| Setup {
        camera: Box::new(|camera| {
            camera.set_readers(ReaderCount::Known(1));
            camera.set_session(SessionState::Owner);
        }),
        ..Setup::default()
    }));
    rig.show();
    rig.running(1);
    let (_, mut reader) = rig.keeper().take_preview().unwrap();
    reader.want(true);
    rig.feed();
    // The session reads `Owner` only once a sent frame was judged; a start
    // writes `NotFeeding` before that.
    let view = rig
        .wait(|view| view.readers == ReaderCount::Known(1) && view.session == SessionState::Owner);
    assert_eq!(view.session, SessionState::Owner);
    rig.wait_sent(1);
    let observer = rig.last_feed().observer();
    rig.last_feed().deliver(1, 0);
    observer.wait_for(2, GUARD).unwrap();
    rig.keeper().not_shown();
    rig.wait_turn();
    rig.last_feed().deliver(2, 100);
    observer.wait_for(3, GUARD).unwrap();
    rig.wait_turn();
    let view = rig.view();
    assert_eq!(view.phase, Phase::Running);
    assert!(view.status.unwrap().running);
    assert!(reader.take().is_none(), "a picture was copied for nobody");
}

#[test]
fn the_reader_slot_is_emptied_when_the_loop_stops() {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    let (_, mut reader) = rig.keeper().take_preview().unwrap();
    reader.want(true);
    rig.feed();
    rig.wait_sent(1);
    rig.last_feed().deliver(1, 0);
    rig.last_feed().observer().wait_for(2, GUARD).unwrap();
    rig.keeper().not_shown();
    rig.stopped();
    assert!(rig.keeper().take_preview().is_none());
    assert!(reader.take().is_none(), "a picture of a stopped loop");
    // A loop whose reader was never taken.
    rig.show();
    rig.running(2);
    rig.feed();
    rig.keeper().not_shown();
    rig.stopped();
    assert!(rig.keeper().take_preview().is_none());
}

#[test]
fn settings_reach_a_running_loop_and_a_loop_started_later() {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    // Before the change, under 보통, face A's 3x3 blocks do not hold the
    // 크게 mean.
    let observer = rig.last_feed().observer();
    rig.last_feed().deliver(1, 0);
    observer.wait_for(2, GUARD).unwrap();
    let before = observer.record(1).unwrap();
    assert_eq!(
        (before.policy, before.fallback),
        (PolicyOutput::Covered, None)
    );
    assert!(!filled(&before, face_a(), CHECKER_MEAN));
    let mut changed = settings(FaceLostSetting::StrongBlur);
    changed.render.mosaic = garim_render::MosaicSize::Coarse;
    rig.keeper().set_settings(changed);
    rig.wait_turn();
    rig.last_feed().deliver(2, 100);
    observer.wait_for(3, GUARD).unwrap();
    assert!(filled(&observer.record(2).unwrap(), face_a(), CHECKER_MEAN));
    rig.keeper().not_shown();
    rig.stopped();
    rig.show();
    rig.running(2);
    assert_eq!(rig.starts.lock().unwrap()[1], changed);
    rig.feed();
    rig.wait_sent(1);
    let observer = rig.last_feed().observer();
    rig.last_feed().deliver(1, 0);
    observer.wait_for(2, GUARD).unwrap();
    assert!(filled(&observer.record(1).unwrap(), face_a(), CHECKER_MEAN));
}

#[test]
fn a_panicking_source_is_reported_not_fatal_to_the_keeper() {
    let rig = rig_attempting(Arc::new(|k| {
        if k == 0 {
            Attempt::Panic
        } else {
            Attempt::Start
        }
    }));
    rig.show();
    let view = rig.wait(|view| view.start_error.is_some());
    assert_eq!(view.start_error, Some(start_failed(OUTPUT_FATAL)));
    assert_eq!(view.phase, Phase::Idle);
    rig.keeper().not_shown();
    rig.show();
    rig.running(1);
}

const NOT_FOUND: StageError = StageError::capture(CaptureErrorKind::NotFound);
const NO_CAMERA: StageError = StageError::capture(CaptureErrorKind::NoCamera);
const PERMISSION: StageError = StageError::capture(CaptureErrorKind::Permission);
const BUSY: StageError = StageError::capture(CaptureErrorKind::Busy);
const MODEL: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Fatal,
};

/// Fails the first start with `error`, then starts.
fn failing_once_with(error: StageError) -> Attempts {
    Arc::new(move |k| {
        if k == 0 {
            Attempt::Fail(error)
        } else {
            Attempt::Start
        }
    })
}

/// Holds the first start at the gate and fails it with `error`, then starts.
fn holding_then_failing_with(error: StageError) -> Attempts {
    Arc::new(move |k| {
        if k == 0 {
            Attempt::HoldThenFail(error)
        } else {
            Attempt::Start
        }
    })
}

/// A rig whose first start fails with `error`, shown, once the failure was
/// reported.
fn failed_with(error: StageError) -> Rig {
    let rig = rig_attempting(failing_once_with(error));
    rig.show();
    rig.wait(|view| view.start_error.is_some());
    rig
}

fn rig_with_faults(faults: Faults) -> Rig {
    rig_faulty(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
        faults,
    )
}

/// A rig whose `keeps_loop` can be held from the next call on.
fn holdable() -> (Rig, Gate, Arc<AtomicBool>) {
    let gate = Gate::default();
    let armed = Arc::new(AtomicBool::new(false));
    let rig = rig_with_faults(Faults {
        keeps_hold: Some((gate.clone(), Arc::clone(&armed))),
        ..Faults::default()
    });
    (rig, gate, armed)
}

/// Asserts that `cause` does not re-arm the failed start of `rig`.
fn does_not_rearm(rig: &Rig, cause: RetryCause) {
    let starts = rig.starts();
    rig.retry(cause);
    rig.turns(3);
    assert_eq!(rig.starts(), starts, "{cause:?} re-armed the start");
    assert_eq!(rig.view().phase, Phase::Idle);
}

#[test]
fn a_user_retry_rearms_a_failed_start_while_the_window_is_shown() {
    let rig = failed_with(ABSENT);
    rig.turns(3);
    assert_eq!(rig.starts(), 1);
    rig.retry(RetryCause::User);
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn a_retry_with_the_window_hidden_opens_no_camera() {
    let rig = failed_with(ABSENT);
    rig.keeper().not_shown();
    rig.wait_turn();
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "a retry started a loop nobody wants");
    assert_eq!(rig.view().phase, Phase::Idle);
}

#[test]
fn a_retry_during_a_failing_start_rearms_after_it() {
    let rig = rig_attempting(holding_then_failing_with(ABSENT));
    rig.show();
    rig.gate.wait_entered();
    rig.answers(|keeper| keeper.retry(RetryCause::User));
    rig.gate.open();
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn ten_retries_during_one_start_make_one_more_start() {
    let rig = rig_attempting(Arc::new(|k| match k {
        0 => Attempt::HoldThenFail(ABSENT),
        1 => Attempt::Fail(ABSENT),
        _ => Attempt::Start,
    }));
    rig.show();
    rig.gate.wait_entered();
    for _ in 0..10 {
        rig.answers(|keeper| keeper.retry(RetryCause::User));
    }
    rig.gate.open();
    rig.wait(|view| rig.starts() == 2 && view.start_error.is_some());
    rig.turns(3);
    assert_eq!(rig.starts(), 2);
    assert_eq!(rig.view().phase, Phase::Idle);
}

#[test]
fn a_device_event_does_not_rearm_a_start_that_failed_for_the_model() {
    let rig = failed_with(MODEL);
    does_not_rearm(&rig, RetryCause::Device);
    rig.retry(RetryCause::User);
    rig.running(1);
}

#[test]
fn a_permission_event_does_not_rearm_a_busy_start() {
    let rig = failed_with(BUSY);
    does_not_rearm(&rig, RetryCause::Permission);
    rig.retry(RetryCause::User);
    rig.running(1);
}

#[test]
fn a_device_event_during_a_start_that_fails_for_permission_does_not_rearm_it() {
    let rig = rig_attempting(holding_then_failing_with(PERMISSION));
    rig.show();
    rig.gate.wait_entered();
    rig.answers(|keeper| keeper.retry(RetryCause::Device));
    rig.gate.open();
    rig.wait(|view| view.start_error.is_some());
    rig.turns(3);
    assert_eq!(
        rig.starts(),
        1,
        "a device event re-armed a permission error"
    );
    rig.retry(RetryCause::Permission);
    rig.running(1);
}

#[test]
fn a_permission_answer_rearms_a_not_found_start() {
    let rig = failed_with(NOT_FOUND);
    rig.retry(RetryCause::Permission);
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn a_permission_answer_rearms_a_no_camera_start() {
    let rig = failed_with(NO_CAMERA);
    rig.retry(RetryCause::Permission);
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn a_user_retry_rearms_an_output_failure() {
    let rig = failed_with(OUTPUT_FATAL);
    does_not_rearm(&rig, RetryCause::Device);
    does_not_rearm(&rig, RetryCause::Permission);
    rig.retry(RetryCause::User);
    rig.running(1);
}

/// A rig whose first loop dies at once with `error` as its output error.
fn died_with(error: StageError) -> Rig {
    let mut rig = rig_of(Arc::new(move |k| Setup {
        camera_fails: (k == 0).then_some(error),
        ..Setup::default()
    }));
    rig.show();
    rig.feed();
    rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    rig
}

#[test]
fn a_user_retry_rearms_a_loop_that_ended_by_itself() {
    let rig = died_with(OUTPUT_FATAL);
    rig.turns(3);
    assert_eq!(rig.starts(), 1);
    rig.retry(RetryCause::User);
    rig.running(2);
}

/// The dead loop leaves a capture error that a device or permission event
/// would re-arm as a failed start; as a dead loop's error it is the user's.
#[test]
fn a_device_event_does_not_rearm_a_loop_that_ended_by_itself() {
    let rig = died_with(NOT_FOUND);
    assert_eq!(rig.view().start_error, Some(ended_by_itself(NOT_FOUND)));
    does_not_rearm(&rig, RetryCause::Device);
    does_not_rearm(&rig, RetryCause::Permission);
    rig.retry(RetryCause::User);
    rig.running(2);
}

/// A failed start and a loop that ended by itself carry the same kind of
/// error, and the view tells them apart: only the start may have opened
/// no camera at all.
#[test]
fn the_view_says_a_failed_start_from_a_loop_that_ended_by_itself() {
    let died = died_with(BUSY);
    assert_eq!(died.view().start_error, Some(ended_by_itself(BUSY)));
    let failed = failed_with(BUSY);
    assert_eq!(failed.view().start_error, Some(start_failed(BUSY)));
}

/// A dead loop's record is replaced by the next start's, so the view
/// says the camera was not opened when that start fails at the detector.
#[test]
fn a_start_after_a_dead_loop_that_fails_at_detect_says_no_camera_was_opened() {
    let mut rig = rig_with(
        Arc::new(|k| {
            if k == 0 {
                Attempt::Start
            } else {
                Attempt::Fail(MODEL)
            }
        }),
        Arc::new(|k| Setup {
            camera_fails: (k == 0).then_some(OUTPUT_FATAL),
            ..Setup::default()
        }),
        settings(FaceLostSetting::StrongBlur),
    );
    rig.show();
    rig.feed();
    let view = rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    assert_eq!(view.start_error, Some(ended_by_itself(OUTPUT_FATAL)));
    rig.retry(RetryCause::User);
    // The wait names a record that only the new start can leave, and the
    // count is read after it: a wait's closure sees a view taken before
    // anything else it reads, and the retry wakes the wait before the view
    // has changed.
    let view = rig.wait(|view| view.start_error.is_some_and(|error| !error.ended_by_itself));
    assert_eq!(view.start_error, Some(start_failed(MODEL)));
    assert_eq!(rig.starts(), 2);
}

#[test]
fn a_retry_made_while_running_does_not_restart_a_loop_that_later_died() {
    // The clock panics on frame 1's age: the output thread ends.
    let mut rig = rig_of(Arc::new(|k| Setup {
        clock_panics_at: (k == 0).then_some(1000),
        ..Setup::default()
    }));
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.retry(RetryCause::User);
    rig.turns(2);
    rig.last_feed().deliver(1, 1000);
    rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "a retry made while it ran restarted it");
    rig.retry(RetryCause::User);
    rig.running(2);
}

#[test]
fn the_window_shown_again_still_rearms_without_a_retry() {
    let rig = failed_with(MODEL);
    rig.keeper().not_shown();
    rig.show();
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

/// What a source that breaks `attach`'s contract gets: each `retry` it
/// makes from inside a failing start buys exactly one more start, and the
/// starts end with the calls.
#[test]
fn a_source_that_retries_from_inside_start_gets_one_more_start_per_call() {
    const CALLS: u64 = 3;
    let rig = rig_attempting(Arc::new(|k| {
        if k < CALLS {
            Attempt::RetryThenFail(RetryCause::Device, NOT_FOUND)
        } else {
            Attempt::Fail(NOT_FOUND)
        }
    }));
    rig.show();
    let expected = usize::try_from(CALLS).unwrap() + 1;
    rig.wait(|view| rig.starts() == expected && view.start_error.is_some());
    rig.turns(3);
    assert_eq!(rig.starts(), expected);
}

#[test]
fn a_user_retry_reaches_a_loop_standing_on_a_capture_error_as_one_reopen() {
    let mut rig = rig();
    rig.standing_on(NOT_FOUND);
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::User]);
    let view = rig.view();
    assert_eq!((view.phase, view.generation), (Phase::Running, 1));
    assert_eq!(rig.closed(), 0, "the keeper closed the camera itself");
}

#[test]
fn one_retry_makes_one_reopen_and_the_next_retry_another() {
    let mut rig = rig();
    rig.standing_on(NOT_FOUND);
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::User]);
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::User, RetryCause::User]);
}

#[test]
fn a_permission_retry_reopens_only_a_permission_error() {
    let mut rig = rig();
    rig.standing_on(NOT_FOUND);
    rig.retry(RetryCause::Permission);
    rig.turns(3);
    assert_eq!(rig.reopens(), [], "a permission answer reopened NotFound");
    let mut rig = self::rig();
    rig.standing_on(PERMISSION);
    rig.retry(RetryCause::Permission);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::Permission]);
}

/// The loop a retry started counts that retry as seen: it is not spent a
/// second time as a reopen when the new loop's camera stands on an error.
#[test]
fn the_retry_that_rearmed_a_start_does_not_reopen_the_loop_it_started() {
    let mut rig = failed_with(NOT_FOUND);
    rig.retry(RetryCause::User);
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.last_feed().fail(NOT_FOUND);
    rig.wait(|view| {
        view.status
            .is_some_and(|status| status.capture_standing.is_some())
    });
    rig.turns(3);
    assert_eq!(rig.reopens(), [], "the start's retry was spent again");
}

/// A camera that arrived says nothing about a busy one: a source that
/// repeats device events would otherwise reopen it on every turn.
#[test]
fn a_device_event_does_not_reopen_a_busy_camera() {
    let mut rig = rig();
    rig.standing_on(BUSY);
    rig.retry(RetryCause::Device);
    rig.turns(3);
    assert_eq!(rig.reopens(), [], "a device event reopened a busy camera");
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::User]);
}

/// A camera that arrives reopens one that gives no usable picture only once
/// its unplug has turned the standing kind into "not found": a device event
/// fits a reopen to "not found" and "no camera" only. The event is kept
/// meanwhile and reaches the "not found" once, as an event before its error
/// does (`an_event_before_its_error_reopens_once_when_the_error_stands`).
/// This pins the path the camera row's documentation names; it holds
/// without the camera row reading that kind, and the keeper is not changed
/// for it.
#[test]
fn a_device_arrival_reopens_a_silent_camera_only_once_it_stands_not_found() {
    // A short pause after the first capture error, so the loop reads the
    // second one soon after it; the long output limit as in
    // `a_standing_error_after_frames_of_another_size_still_reopens`.
    let mut rig = rig_of(Arc::new(|_| Setup {
        limits: Limits {
            capture_timeout: Duration::from_millis(50),
            output_limit: Duration::from_secs(60),
        },
        ..Setup::default()
    }));
    rig.standing_on(StageError::capture(CaptureErrorKind::Other));
    rig.retry(RetryCause::Device);
    rig.turns(3);
    assert_eq!(rig.reopens(), [], "a device event reopened a silent camera");
    rig.last_feed().fail(NOT_FOUND);
    rig.wait(|view| {
        view.status
            .is_some_and(|status| status.capture_standing == Some(CaptureErrorKind::NotFound))
    });
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::Device]);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::Device]);
}

#[test]
fn a_retry_never_reopens_a_healthy_loop() {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.retry(RetryCause::User);
    rig.retry(RetryCause::Device);
    rig.turns(3);
    assert_eq!(rig.reopens(), []);
}

/// A camera unplugged and plugged back before its error reaches the status:
/// the event still reaches the error once.
#[test]
fn an_event_before_its_error_reopens_once_when_the_error_stands() {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.retry(RetryCause::Device);
    rig.turns(3);
    assert_eq!(rig.reopens(), []);
    rig.last_feed().fail(NOT_FOUND);
    rig.wait(|view| {
        view.status
            .is_some_and(|status| status.capture_standing.is_some())
    });
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::Device]);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::Device]);
}

#[test]
fn a_retry_reaches_a_hidden_loop_kept_by_a_reader() {
    let mut rig = rig_with_faults(Faults {
        readers: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.wait(|view| view.readers == ReaderCount::Known(1));
    rig.keeper().not_shown();
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running);
    rig.last_feed().fail(NOT_FOUND);
    rig.wait(|view| {
        view.status
            .is_some_and(|status| status.capture_standing.is_some())
    });
    rig.retry(RetryCause::Device);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::Device]);
}

/// Holds a turn that has seen loop 1 stand on `NotFound`; with `hide`, the
/// window is then hidden; a user retry follows and the turn is released.
/// The held turn took its look before `not_shown` and the retry, so it does
/// neither; the turn after it both stops the loop and declines the reopen.
/// The gate only makes both calls land before that same look. Returns the
/// reopens once the loop stopped (with `hide`) or after three more turns.
fn retry_during_a_held_turn(hide: bool) -> Vec<RetryCause> {
    let (mut rig, gate, armed) = holdable();
    rig.standing_on(NOT_FOUND);
    // Every turn that begins from here on reads the standing error.
    rig.wait_turn();
    armed.store(true, Ordering::SeqCst);
    gate.wait_entered();
    if hide {
        rig.answers(Keeper::not_shown);
    }
    rig.answers(|keeper| keeper.retry(RetryCause::User));
    gate.open();
    if hide {
        rig.stopped();
    } else {
        rig.turns(3);
    }
    rig.reopens()
}

#[test]
fn a_retry_does_not_reopen_a_loop_the_turn_stops() {
    assert_eq!(
        retry_during_a_held_turn(true),
        [],
        "a stopped loop reopened"
    );
    // The control: the same script with the window kept shown reopens.
    assert_eq!(retry_during_a_held_turn(false), [RetryCause::User]);
}

/// Two retries made while one turn is held, then the causes the reopens
/// were called with.
fn reopen_cause_of(error: StageError, first: RetryCause, second: RetryCause) -> Vec<RetryCause> {
    let (mut rig, gate, armed) = holdable();
    rig.standing_on(error);
    armed.store(true, Ordering::SeqCst);
    gate.wait_entered();
    rig.answers(move |keeper| keeper.retry(first));
    rig.answers(move |keeper| keeper.retry(second));
    gate.open();
    rig.turns(3);
    rig.reopens()
}

#[test]
fn the_cause_reaches_the_reopen() {
    assert_eq!(
        reopen_cause_of(NOT_FOUND, RetryCause::Device, RetryCause::User),
        [RetryCause::User]
    );
    // A device event does not fit a permission error; the answer does.
    assert_eq!(
        reopen_cause_of(PERMISSION, RetryCause::Device, RetryCause::Permission),
        [RetryCause::Permission]
    );
}

#[test]
fn a_panicking_reopen_is_caught_and_the_keeper_lives() {
    let mut rig = rig_with_faults(Faults {
        reopen_panics: true,
        ..Faults::default()
    });
    rig.standing_on(NOT_FOUND);
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::User]);
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::User, RetryCause::User]);
    let view = rig.answers(Keeper::view);
    assert_eq!((view.phase, view.generation), (Phase::Running, 1));
    assert_eq!(view.start_error, None);
}

#[test]
fn a_retry_called_from_inside_reopen_does_not_deadlock() {
    let mut rig = rig_with_faults(Faults {
        reopen_retries: true,
        ..Faults::default()
    });
    rig.standing_on(NOT_FOUND);
    rig.retry(RetryCause::Device);
    // Bounded: a keeper stuck on its own lock fails here instead of hanging.
    for _ in 0..3 {
        assert!(rig.answers(|keeper| keeper.wait_for_turn(BOUND / 2)));
    }
    // The retry made inside the first reopen reaches a later turn.
    assert_eq!(rig.reopens(), [RetryCause::Device, RetryCause::User]);
}

#[test]
fn a_source_without_reopen_ignores_the_retry() {
    let mut rig = rig_with_faults(Faults {
        no_reopen: true,
        ..Faults::default()
    });
    rig.standing_on(NOT_FOUND);
    rig.retry(RetryCause::User);
    rig.turns(3);
    let view = rig.view();
    assert_eq!((view.phase, view.generation), (Phase::Running, 1));
    assert_eq!(rig.starts(), 1);
    assert_eq!(rig.closed(), 0);
}

#[test]
fn attach_is_called_once_before_the_first_start() {
    let rig = rig();
    rig.show();
    rig.running(1);
    rig.keeper().not_shown();
    rig.stopped();
    rig.show();
    rig.running(2);
    assert_eq!(*rig.retry.attaches.lock().unwrap(), [0]);
}

#[test]
fn a_retry_through_the_handle_from_another_thread_rearms() {
    let rig = failed_with(ABSENT);
    let handle = rig.handle();
    std::thread::spawn(move || handle.retry(RetryCause::User))
        .join()
        .unwrap();
    rig.running(1);
}

#[test]
fn a_retry_after_the_keeper_is_dropped_does_nothing() {
    fn assert_shareable<T: Send + Sync + Clone>() {}
    assert_shareable::<RetryHandle>();
    let mut rig = failed_with(ABSENT);
    let handle = rig.handle();
    drop(rig.keeper.take());
    rig.source_dropped
        .recv_timeout(GUARD)
        .expect("the keeper thread did not end");
    for cause in [RetryCause::User, RetryCause::Device, RetryCause::Permission] {
        handle.clone().retry(cause);
    }
    assert_eq!(rig.starts(), 1);
}

#[test]
fn the_view_says_whether_the_running_loop_can_reopen() {
    let mut rig = rig();
    assert!(!rig.view().can_reopen, "no loop can reopen");
    rig.show();
    assert!(rig.running(1).can_reopen);
    rig.feed();
    rig.keeper().not_shown();
    rig.stopped();
    assert!(!rig.view().can_reopen, "a stopped loop can reopen");
    let rig = rig_with_faults(Faults {
        no_reopen: true,
        ..Faults::default()
    });
    rig.show();
    assert!(!rig.running(1).can_reopen, "a loop without a reopen");
}

#[test]
fn the_view_says_a_reopen_is_unanswered_once_the_keeper_asked() {
    let mut rig = rig();
    rig.standing_on(NOT_FOUND);
    assert!(!rig.view().reopening);
    rig.retry(RetryCause::User);
    rig.turns(1);
    assert_eq!(rig.reopens(), [RetryCause::User]);
    assert!(
        rig.view().reopening,
        "the keeper asked and the view says no"
    );
    // The stream answers: the view says so at once, with no further turn.
    rig.answer_reopen();
    assert!(!rig.view().reopening);
}

#[test]
fn the_view_says_nothing_of_reopening_from_the_moment_a_loop_stops() {
    let gate = Gate::default();
    let mut rig = rig_with_faults(Faults {
        end_call_hold: Some(gate.clone()),
        ..Faults::default()
    });
    rig.standing_on(NOT_FOUND);
    rig.retry(RetryCause::User);
    rig.turns(1);
    let view = rig.view();
    assert!(view.can_reopen && view.reopening, "{view:?}");
    rig.keeper().not_shown();
    // The keeper is inside the stop, held in the camera's `end`.
    gate.wait_entered();
    let view = rig.answers(Keeper::view);
    assert_eq!(view.phase, Phase::Stopping);
    assert!(!view.can_reopen, "a stopping loop can reopen");
    assert!(!view.reopening, "a stopping loop is reopening");
    assert!(rig.reopen_asked(), "the source's flag was cleared");
    gate.open();
    rig.stopped();
}

#[test]
fn reopening_is_false_without_a_reopen_and_with_no_loop() {
    let rig = self::rig();
    rig.retry.reopening.store(true, Ordering::SeqCst);
    assert!(!rig.view().reopening, "no loop is reopening");
    // A source that gives a `reopening` that reads true and no `reopen`:
    // nothing could have asked, so nothing is unanswered.
    let rig = rig_with_faults(Faults {
        stray_reopening: true,
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    let view = rig.view();
    assert!(!view.can_reopen);
    assert!(!view.reopening, "a loop without a reopen is reopening");
}

/// The window's other calls do not wait while `view` is inside the loop's
/// `reopening`: the keeper's lock is released around that call.
#[test]
fn reopening_is_asked_with_the_keepers_lock_released() {
    let gate = Gate::default();
    let armed = Arc::new(AtomicBool::new(false));
    let rig = rig_with_faults(Faults {
        reopening_hold: Some((gate.clone(), Arc::clone(&armed))),
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    armed.store(true, Ordering::SeqCst);
    let keeper = Arc::clone(rig.keeper.as_ref().unwrap());
    let viewer = std::thread::spawn(move || keeper.view());
    gate.wait_entered();
    let ahead = rig.now() + Duration::from_secs(3600);
    rig.answers(move |keeper| keeper.shown(ahead));
    rig.answers(|keeper| keeper.retry(RetryCause::User));
    rig.answers(Keeper::not_shown);
    gate.open();
    viewer.join().unwrap();
}

#[test]
fn a_reopen_without_a_reopening_reads_as_false() {
    let mut rig = rig_with_faults(Faults {
        no_reopening: true,
        ..Faults::default()
    });
    rig.standing_on(NOT_FOUND);
    rig.retry(RetryCause::User);
    rig.turns(1);
    assert_eq!(rig.reopens(), [RetryCause::User]);
    assert!(rig.reopen_asked());
    let view = rig.view();
    assert!(view.can_reopen);
    assert!(!view.reopening);
}

#[test]
fn a_panicking_reopening_call_reads_as_false_and_the_keeper_lives() {
    let mut rig = rig_with_faults(Faults {
        reopening_panics: true,
        ..Faults::default()
    });
    rig.standing_on(NOT_FOUND);
    rig.retry(RetryCause::User);
    rig.turns(1);
    assert!(rig.reopen_asked());
    // On another thread, as the window calls it, and twice: the second
    // call meets a panic already logged.
    for _ in 0..2 {
        let view = rig.answers(Keeper::view);
        assert!(!view.reopening);
        assert_eq!((view.phase, view.generation), (Phase::Running, 1));
        assert_eq!(view.start_error, None);
    }
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::User, RetryCause::User]);
}

/// Starts loop 1, healthy, and lets the keeper see `causes` on it; then
/// makes its camera stand on "not found" and returns the reopens made.
fn reopens_after_a_healthy_turn_saw(causes: &[RetryCause]) -> Vec<RetryCause> {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    for &cause in causes {
        rig.retry(cause);
    }
    rig.turns(3);
    assert_eq!(rig.reopens(), [], "a healthy loop reopened");
    rig.last_feed().fail(NOT_FOUND);
    rig.wait(|view| {
        view.status
            .is_some_and(|status| status.capture_standing.is_some())
    });
    rig.turns(3);
    rig.reopens()
}

/// A press made as the camera recovers is used up by the healthy loop: it
/// cannot reopen the camera at some later error.
#[test]
fn a_press_that_meets_a_recovered_loop_is_not_kept_for_a_later_error() {
    assert_eq!(reopens_after_a_healthy_turn_saw(&[RetryCause::User]), []);
}

/// Only the user's press is used up by a healthy loop; a camera that
/// arrived is kept, and fits the later "not found".
#[test]
fn a_press_and_a_device_event_on_a_healthy_loop_leave_only_the_device_for_a_later_not_found() {
    assert_eq!(
        reopens_after_a_healthy_turn_saw(&[RetryCause::User, RetryCause::Device]),
        [RetryCause::Device]
    );
}

/// Pins existing behaviour: a frame of another size than the loop's does
/// not clear a standing capture error (the pipeline's rule), so a retry
/// still reaches it as a reopen.
#[test]
fn a_standing_error_after_frames_of_another_size_still_reopens() {
    let small = FrameSize::new(64, 36).unwrap();
    let mut rig = rig_of(Arc::new(move |_| Setup {
        capture_size: small,
        // A short pause after the capture error, so the loop takes the
        // frame of another size soon after it. The long output limit, here
        // and in the harness's `PACED` that the other tests use, keeps any
        // frame from being sent again inside a test; `wait_sent` reads
        // `sent` growing as "a new frame was sent", and a resend raises that
        // count too, so do not shorten it without revisiting those waits.
        limits: Limits {
            capture_timeout: Duration::from_millis(50),
            output_limit: Duration::from_secs(60),
        },
        ..Setup::default()
    }));
    rig.standing_on(NOT_FOUND);
    rig.last_feed().deliver_from(1, 0, small);
    let other_size = StageError::capture(CaptureErrorKind::FormatNotOffered);
    let view = rig.wait(|view| {
        view.status
            .is_some_and(|status| status.inference == InferenceState::Failed(other_size))
    });
    let status = view.status.unwrap();
    assert_eq!(status.capture_standing, Some(CaptureErrorKind::NotFound));
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::User]);
}

// What the source says of camera access, copied when each start returns.

/// A rig, not yet shown, whose start `k` stores `asks(k)` as the source's
/// answer on access and then does as `attempts` says, with `faults`
/// besides.
fn asking_rig(
    attempts: Attempts,
    asks: impl Fn(u64) -> Option<Access> + Send + Sync + 'static,
    setups: Setups,
    faults: Faults,
) -> Rig {
    rig_faulty(
        attempts,
        setups,
        settings(FaceLostSetting::StrongBlur),
        Faults {
            asks: Some(Arc::new(asks)),
            ..faults
        },
    )
}

/// As [`asking_rig`] with the default setups and no other fault, shown.
fn asking(attempts: Attempts, asks: impl Fn(u64) -> Option<Access> + Send + Sync + 'static) -> Rig {
    let rig = asking_rig(
        attempts,
        asks,
        Arc::new(|_| Setup::default()),
        Faults::default(),
    );
    rig.show();
    rig
}

/// Not yet shown: the first start is left pending and fails for
/// permission, as the system's prompt does; every later one is granted
/// and starts.
fn pending_then_granted() -> Rig {
    asking_rig(
        failing_once_with(PERMISSION),
        |k| {
            Some(if k == 0 {
                Access::Pending
            } else {
                Access::Granted
            })
        },
        Arc::new(|_| Setup::default()),
        Faults::default(),
    )
}

impl Rig {
    /// Changes what the source answers on access, with no start.
    fn set_access(&self, access: Option<Access>) {
        *self.faults.access.lock().unwrap() = access;
    }
}

#[test]
fn the_view_carries_the_access_the_last_start_reported() {
    let rig = pending_then_granted();
    assert_eq!(rig.view().access, None, "before any start");
    rig.show();
    let view = rig.wait(|view| view.start_error.is_some());
    assert_eq!(view.access, Some(Access::Pending));
    rig.retry(RetryCause::Permission);
    let view = rig.running(1);
    assert_eq!(view.access, Some(Access::Granted));
}

/// A source that does not implement `access` keeps the trait's default.
struct CannotTell;

impl LoopSource for CannotTell {
    fn start(&mut self, _settings: Settings) -> Result<Started, StageError> {
        Err(PERMISSION)
    }
}

#[test]
fn a_source_that_cannot_tell_gives_none() {
    let keeper =
        Keeper::spawn(Box::new(CannotTell), settings(FaceLostSetting::StrongBlur)).unwrap();
    keeper.shown(Instant::now() + Duration::from_secs(3600));
    let view = keeper
        .wait_for_view(|view| view.start_error.is_some(), LOOKS)
        .expect("the start never failed");
    assert_eq!(view.access, None);
}

/// The read waits inside the start's turn: until it returns, the view
/// still says the start runs, with no error and the access from before;
/// the first view with the start's error has the access read after it.
#[test]
fn access_is_read_before_the_outcome_is_published() {
    let gate = Gate::default();
    let rig = asking_rig(
        failing_once_with(PERMISSION),
        |_| Some(Access::Pending),
        Arc::new(|_| Setup::default()),
        Faults {
            access_hold: Some(gate.clone()),
            ..Faults::default()
        },
    );
    rig.show();
    // The gate counts the read as it arrives, before it blocks.
    gate.wait_entered();
    let view = rig.answers(Keeper::view);
    assert_eq!(view.phase, Phase::Starting);
    assert_eq!(view.start_error, None);
    assert_eq!(view.access, None);
    gate.open();
    let view = rig.wait(|view| view.start_error.is_some());
    assert_eq!(view.access, Some(Access::Pending));
}

#[test]
fn the_access_is_not_read_between_starts() {
    let rig = pending_then_granted();
    rig.show();
    rig.wait(|view| view.start_error.is_some());
    rig.set_access(Some(Access::Granted));
    rig.turns(3);
    assert_eq!(rig.starts(), 1);
    assert_eq!(rig.view().access, Some(Access::Pending));
}

#[test]
fn the_access_survives_a_stop() {
    let rig = asking(Arc::new(|_| Attempt::Start), |_| Some(Access::Granted));
    rig.running(1);
    rig.set_access(Some(Access::Refused));
    rig.keeper().not_shown();
    let view = rig.wait(|view| view.phase == Phase::Idle);
    assert_eq!(view.access, Some(Access::Granted));
}

#[test]
fn the_access_survives_a_loop_that_ended_by_itself() {
    // The clock panics on frame 1's age: the output thread ends.
    let mut rig = asking_rig(
        Arc::new(|_| Attempt::Start),
        |_| Some(Access::Granted),
        Arc::new(|_| Setup {
            clock_panics_at: Some(1000),
            ..Setup::default()
        }),
        Faults::default(),
    );
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.set_access(Some(Access::Refused));
    rig.last_feed().deliver(1, 1000);
    let view = rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    assert_eq!(
        view.start_error.map(|start| start.ended_by_itself),
        Some(true)
    );
    assert_eq!(view.access, Some(Access::Granted));
}

/// A start that fails before it asks (here at the detector) leaves the
/// source's answer as the start before left it, and the view copies that
/// answer again.
#[test]
fn a_start_that_fails_before_asking_keeps_the_old_access() {
    let rig = asking(
        Arc::new(|k| {
            if k == 0 {
                Attempt::Fail(PERMISSION)
            } else {
                Attempt::Fail(MODEL)
            }
        }),
        |k| (k == 0).then_some(Access::Pending),
    );
    rig.wait(|view| view.start_error.is_some());
    rig.retry(RetryCause::User);
    let view = rig.wait(|view| view.start_error == Some(start_failed(MODEL)));
    assert_eq!(rig.starts(), 2);
    assert_eq!(view.access, Some(Access::Pending));
}

/// The system answers while the start that asked is still failing: the
/// answer's retry re-arms that start, so the next turn starts again and
/// reads the answer.
#[test]
fn a_permission_retry_during_a_failed_start_rearms_it() {
    let rig = asking(holding_then_failing_with(PERMISSION), |k| {
        (k == 0).then_some(Access::Pending)
    });
    rig.gate.wait_entered();
    rig.set_access(Some(Access::Granted));
    rig.answers(|keeper| keeper.retry(RetryCause::Permission));
    rig.gate.open();
    let view = rig.running(1);
    assert_eq!(rig.starts(), 2);
    assert_eq!(view.access, Some(Access::Granted));
}

/// A read that panics publishes no access, so a stale "pending" never
/// outlives it: a permission error then reads the refused panel. The
/// second start fails with another error, so only its own view can meet
/// the wait.
#[test]
fn a_panicking_access_read_leaves_no_access() {
    let armed = Arc::new(AtomicBool::new(false));
    let rig = asking_rig(
        Arc::new(|k| {
            if k == 0 {
                Attempt::Fail(PERMISSION)
            } else {
                Attempt::Fail(MODEL)
            }
        }),
        |k| (k == 0).then_some(Access::Pending),
        Arc::new(|_| Setup::default()),
        Faults {
            access_panics: Some(Arc::clone(&armed)),
            ..Faults::default()
        },
    );
    rig.show();
    let view = rig.wait(|view| view.start_error.is_some());
    assert_eq!(view.access, Some(Access::Pending));
    armed.store(true, Ordering::SeqCst);
    rig.retry(RetryCause::User);
    let view = rig.wait(|view| view.start_error == Some(start_failed(MODEL)));
    assert_eq!(view.access, None);
}

// A reader's demand: a source that answers `readers` starts a loop for a
// known count above zero while the window is not shown (ADR-0012 rule 2).

/// The error a loop released for feeding nothing is recorded with.
const NOT_FED: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Restart,
};

/// Just past [`START_ALLOWANCE`] and [`READER_START_SPACING`] alike.
const PAST: Duration = Duration::from_secs(11);
const _: () = assert!(
    PAST.as_secs() > START_ALLOWANCE.as_secs() && PAST.as_secs() > READER_START_SPACING.as_secs()
);

impl Rig {
    /// Moves the keeper's clock forward by `by`; the next turn reads it.
    fn advance(&self, by: Duration) {
        *self.clock.lock().unwrap() += by;
    }

    /// Sets what the source's `readers` answers, then waits for a turn
    /// that began after it.
    fn readers_now(&self, count: ReaderCount) {
        let cell = self.faults.demand.as_ref().expect("a source with readers");
        *cell.lock().unwrap() = count;
        self.wait_turn();
    }

    /// Sets the session the loops' signals report, then waits for a turn
    /// that began after it.
    fn session_now(&self, session: SessionState) {
        let cell = self.faults.session.as_ref().expect("a scripted session");
        *cell.lock().unwrap() = session;
        self.wait_turn();
    }

    /// Waits for the loop to be released for feeding nothing.
    fn released(&self) -> LoopView {
        self.wait(|view| view.phase == Phase::Idle && view.start_error.is_some())
    }
}

/// A rig, never shown, whose source answers `readers` with `count`, whose
/// loops' session reads `session`, starting as `attempts` and `setups`
/// say, with `faults` besides.
fn reader_rig_with(
    attempts: Attempts,
    setups: Setups,
    count: ReaderCount,
    session: SessionState,
    faults: Faults,
) -> Rig {
    rig_faulty(
        attempts,
        setups,
        settings(FaceLostSetting::StrongBlur),
        Faults {
            demand: Some(Arc::new(Mutex::new(count))),
            session: Some(Arc::new(Mutex::new(session))),
            ..faults
        },
    )
}

/// A never-shown rig whose source answers `count` and whose loops feed.
fn reader_rig(count: ReaderCount) -> Rig {
    reader_rig_attempting(Arc::new(|_| Attempt::Start), count)
}

fn reader_rig_attempting(attempts: Attempts, count: ReaderCount) -> Rig {
    reader_rig_with(
        attempts,
        Arc::new(|_| Setup::default()),
        count,
        SessionState::Owner,
        Faults::default(),
    )
}

/// A never-shown rig whose source answers `Known(1)` and whose loops feed
/// nothing (`session`), with the spacing `spacing`.
fn stalling(session: SessionState, spacing: Option<Duration>) -> Rig {
    reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        session,
        Faults {
            spacing,
            ..Faults::default()
        },
    )
}

#[test]
fn a_known_count_starts_a_loop_with_the_window_hidden() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    let view = rig.running(1);
    assert_eq!(view.readers, ReaderCount::Known(1));
    rig.feed();
    assert_eq!(rig.starts(), 1);
}

/// Three turns with the window never shown, then the starts made.
fn starts_after_three_turns(rig: &Rig) -> usize {
    rig.turns(3);
    assert_eq!(rig.view().phase, Phase::Idle);
    rig.starts()
}

#[test]
fn an_unknown_count_starts_nothing() {
    let rig = reader_rig(ReaderCount::Unknown);
    assert_eq!(starts_after_three_turns(&rig), 0);
}

#[test]
fn a_count_of_zero_starts_nothing() {
    let rig = reader_rig(ReaderCount::Known(0));
    assert_eq!(starts_after_three_turns(&rig), 0);
}

#[test]
fn a_spurious_trigger_does_not_open_the_camera() {
    for count in [ReaderCount::Unknown, ReaderCount::Known(0)] {
        let rig = reader_rig(count);
        assert_eq!(starts_after_three_turns(&rig), 0, "{count:?}");
        assert_eq!(rig.closed(), 0);
    }
    // A failed "not found" start standing, a camera arriving and the count
    // unknown: the retry makes no demand, and an unknown count is none.
    let rig = reader_rig_attempting(failing_once_with(NOT_FOUND), ReaderCount::Unknown);
    rig.show();
    rig.wait(|view| view.start_error.is_some());
    rig.keeper().not_shown();
    rig.wait_turn();
    rig.retry(RetryCause::Device);
    assert_eq!(
        starts_after_three_turns(&rig),
        1,
        "a retry opened the camera"
    );
}

#[test]
fn an_unknown_count_stops_a_loop_kept_only_by_a_reader_and_a_known_one_starts_it_again() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    rig.advance(PAST);
    rig.readers_now(ReaderCount::Unknown);
    let view = rig.wait(|view| view.phase == Phase::Idle);
    assert_eq!(view.start_error, None, "a plain stop recorded a failure");
    assert_eq!(rig.closed(), 1);
    rig.readers_now(ReaderCount::Known(1));
    rig.running(2);
}

#[test]
fn a_reader_started_loop_is_not_stopped_while_its_virtual_camera_starts() {
    let mut rig = stalling(SessionState::NotStarted, None);
    rig.running(1);
    rig.feed();
    for session in [
        SessionState::NotStarted,
        SessionState::NotFeeding,
        SessionState::Unknown,
        SessionState::Owner,
    ] {
        rig.session_now(session);
        rig.wait_turn();
        assert_eq!(rig.view().phase, Phase::Running, "{session:?}");
    }
    assert_eq!((rig.starts(), rig.closed()), (1, 0));
}

#[test]
fn a_start_that_waited_longer_than_the_allowance_gets_its_full_allowance() {
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::AdvanceThenStart(Duration::from_secs(15))),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        SessionState::NotFeeding,
        Faults::default(),
    );
    rig.running(1);
    rig.feed();
    rig.turns(3);
    assert_eq!(rig.view().phase, Phase::Running, "released for the wait");
    rig.advance(Duration::from_secs(9));
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running, "released too early");
    rig.advance(Duration::from_secs(2));
    assert_eq!(rig.released().start_error, Some(ended_by_itself(NOT_FED)));
}

#[test]
fn a_loop_that_never_feeds_is_released_after_the_start_allowance() {
    let mut rig = stalling(SessionState::NotFeeding, None);
    rig.running(1);
    rig.feed();
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running);
    rig.advance(PAST);
    let view = rig.released();
    assert_eq!(view.start_error, Some(ended_by_itself(NOT_FED)));
    assert_eq!((rig.starts(), rig.closed()), (1, 1));
    assert!(rig.capture_closed());
}

#[test]
fn a_brief_not_feeding_in_a_running_loop_does_not_release_it() {
    let mut rig = stalling(SessionState::Owner, None);
    rig.running(1);
    rig.feed();
    rig.advance(Duration::from_secs(30));
    rig.turns(2);
    rig.session_now(SessionState::NotFeeding);
    rig.session_now(SessionState::Owner);
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running);
    assert_eq!(rig.closed(), 0);
}

#[test]
fn a_loop_that_stops_feeding_for_longer_than_the_allowance_is_released() {
    let mut rig = stalling(SessionState::Owner, None);
    rig.running(1);
    rig.feed();
    rig.advance(Duration::from_secs(30));
    rig.turns(2);
    rig.session_now(SessionState::NotFeeding);
    rig.advance(Duration::from_secs(9));
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running, "released too early");
    rig.advance(Duration::from_secs(2));
    assert_eq!(rig.released().start_error, Some(ended_by_itself(NOT_FED)));
}

/// An unknown session says nothing either way: it neither starts nor
/// clears the timer that runs, so a loop that went from not feeding to
/// unknown is still released when the allowance ends.
#[test]
fn an_unknown_session_does_not_restart_the_allowance() {
    let mut rig = stalling(SessionState::NotFeeding, None);
    rig.running(1);
    rig.feed();
    rig.advance(Duration::from_secs(9));
    rig.session_now(SessionState::Unknown);
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running, "released too early");
    rig.advance(Duration::from_secs(2));
    assert_eq!(rig.released().start_error, Some(ended_by_itself(NOT_FED)));
}

/// The window, hidden, calls `not_shown` on every logic pass: none of those
/// calls may re-arm what the keeper recorded.
fn not_shown_on_every_turn(rig: &Rig, turns: usize) {
    for _ in 0..turns {
        rig.keeper().not_shown();
        rig.wait_turn();
    }
}

#[test]
fn a_loop_released_for_feeding_nothing_is_not_restarted_by_a_standing_count() {
    let mut rig = stalling(SessionState::NotFeeding, Some(Duration::ZERO));
    rig.running(1);
    rig.feed();
    rig.advance(PAST);
    rig.released();
    not_shown_on_every_turn(&rig, 5);
    assert_eq!(rig.starts(), 1, "the standing count restarted it");
}

#[test]
fn repeated_not_shown_calls_do_not_rearm_a_failed_start() {
    let rig = reader_rig_with(
        failing_once(),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults {
            spacing: Some(Duration::ZERO),
            ..Faults::default()
        },
    );
    rig.wait(|view| view.start_error.is_some());
    not_shown_on_every_turn(&rig, 5);
    assert_eq!(rig.starts(), 1, "a not_shown call re-armed the start");
}

#[test]
fn a_released_loop_is_started_again_by_a_new_demand_and_by_the_window() {
    let mut rig = stalling(SessionState::NotFeeding, None);
    rig.running(1);
    rig.feed();
    rig.advance(PAST);
    rig.released();
    rig.readers_now(ReaderCount::Known(0));
    rig.readers_now(ReaderCount::Known(1));
    rig.running(2);
    rig.feed();
    rig.advance(PAST);
    rig.wait(|view| view.phase == Phase::Idle && rig.starts() == 2);
    rig.show();
    rig.running(3);
}

#[test]
fn a_driver_that_leaves_and_returns_restarts_the_readers_loop() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    rig.advance(PAST);
    // The device goes: the watch's count turns unknown within one look.
    *rig.faults.session.as_ref().unwrap().lock().unwrap() = SessionState::DriverAbsent;
    rig.readers_now(ReaderCount::Unknown);
    let view = rig.wait(|view| view.phase == Phase::Idle);
    assert_eq!(view.start_error, None, "a plain stop recorded a failure");
    *rig.faults.session.as_ref().unwrap().lock().unwrap() = SessionState::Owner;
    rig.readers_now(ReaderCount::Known(1));
    rig.running(2);
}

#[test]
fn a_driver_absent_with_a_standing_count_is_released_not_restarted() {
    let mut rig = stalling(SessionState::DriverAbsent, None);
    rig.running(1);
    rig.feed();
    for _ in 0..3 {
        rig.advance(PAST);
        rig.turns(2);
    }
    assert_eq!(rig.starts(), 1, "restarted by the standing count");
    let view = rig.view();
    assert_eq!(view.phase, Phase::Idle);
    assert_eq!(view.start_error, Some(ended_by_itself(NOT_FED)));
}

/// Makes the count go to zero and back, past the spacing, `times` times.
fn flicker(rig: &Rig, times: usize) {
    for _ in 0..times {
        rig.readers_now(ReaderCount::Known(0));
        rig.advance(PAST);
        rig.readers_now(ReaderCount::Known(1));
        rig.turns(2);
    }
}

/// A rig whose first loop dies at once with `error`, started for a reader
/// with the window `shown` or not, once the death was recorded.
fn reader_loop_died_with(error: StageError, shown: bool) -> Rig {
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(move |k| Setup {
            camera_fails: (k == 0).then_some(error),
            ..Setup::default()
        }),
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults::default(),
    );
    if shown {
        rig.show();
    }
    rig.feed();
    let view = rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    assert_eq!(view.start_error, Some(ended_by_itself(error)));
    rig
}

#[test]
fn a_reader_flicker_does_not_restart_a_loop_that_died_by_itself() {
    for shown in [false, true] {
        let rig = reader_loop_died_with(OUTPUT_FATAL, shown);
        flicker(&rig, 2);
        assert_eq!(rig.starts(), 1, "shown {shown}");
    }
}

/// Such a loop carries the same error a release is recorded with: the
/// keeper tells them apart by its own record, not by the error.
#[test]
fn a_loop_that_died_of_an_output_restart_is_not_rearmed_by_a_reader_edge() {
    let rig = reader_loop_died_with(NOT_FED, false);
    flicker(&rig, 2);
    assert_eq!(rig.starts(), 1);
}

#[test]
fn a_start_held_by_the_spacing_reads_as_starting_in_the_tray() {
    use garim_app::view_model::Row;
    use garim_app::view_model::tray::{Glyph, tray_view};
    use garim_app::window::pass::{facts, shown_liveness};
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    rig.readers_now(ReaderCount::Unknown);
    rig.wait(|view| view.phase == Phase::Idle);
    rig.readers_now(ReaderCount::Known(1));
    rig.turns(2);
    let view = rig.view();
    assert_eq!(rig.starts(), 1, "the spacing did not hold the start");
    assert_eq!((view.phase, view.start_error), (Phase::Idle, None));
    let facts = facts(&view, shown_liveness(&view, Duration::ZERO), None, false);
    assert_eq!(
        garim_app::view_model::window_view(&facts, false).row,
        Row::Starting
    );
    assert_eq!(tray_view(&facts, false, None).glyph, Glyph::HollowMask);
}

#[test]
fn a_standing_count_does_not_rearm_a_failed_start() {
    let rig = reader_rig_attempting(failing_once(), ReaderCount::Known(1));
    rig.wait(|view| view.start_error.is_some());
    rig.advance(PAST);
    rig.turns(3);
    assert_eq!(rig.starts(), 1);
}

#[test]
fn a_count_that_passed_zero_rearms_a_failed_start() {
    let rig = reader_rig_attempting(failing_once(), ReaderCount::Known(1));
    rig.wait(|view| view.start_error.is_some());
    rig.readers_now(ReaderCount::Known(0));
    rig.advance(PAST);
    rig.readers_now(ReaderCount::Known(1));
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn unknown_then_known_is_not_a_new_demand() {
    let rig = reader_rig_attempting(failing_once(), ReaderCount::Known(1));
    rig.wait(|view| view.start_error.is_some());
    rig.readers_now(ReaderCount::Unknown);
    rig.advance(PAST);
    rig.readers_now(ReaderCount::Known(1));
    rig.turns(2);
    assert_eq!(rig.starts(), 1);
}

#[test]
fn showing_the_window_rearms_a_start_a_reader_made_that_failed() {
    let rig = reader_rig_attempting(failing_once(), ReaderCount::Known(1));
    rig.wait(|view| view.start_error.is_some());
    rig.turns(2);
    assert_eq!(rig.starts(), 1);
    rig.show();
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

/// The first show's start fails: its record carries the epoch that show
/// grew, so the next turns do not take it for a new demand.
#[test]
fn the_first_show_grows_the_epoch_before_any_start() {
    let rig = reader_rig_attempting(failing_once(), ReaderCount::Known(0));
    rig.turns(2);
    assert_eq!(rig.starts(), 0);
    rig.show();
    rig.wait(|view| view.start_error.is_some());
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "the failure was taken for a new demand");
}

#[test]
fn not_shown_then_shown_before_a_turn_still_rearms_once() {
    let rig = reader_rig_attempting(
        Arc::new(|k| match k {
            0 => Attempt::HoldThenFail(ABSENT),
            1 => Attempt::Fail(ABSENT),
            _ => Attempt::Start,
        }),
        ReaderCount::Known(0),
    );
    rig.show();
    // The keeper thread is inside the start: no turn can see the hide.
    rig.gate.wait_entered();
    rig.answers(Keeper::not_shown);
    rig.show();
    rig.gate.open();
    rig.wait(|view| rig.starts() == 2 && view.start_error.is_some());
    rig.turns(3);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn reader_caused_starts_are_paced() {
    let mut rig = reader_rig_attempting(
        Arc::new(|k| {
            if k == 0 {
                Attempt::AdvanceThenStart(Duration::from_secs(5))
            } else {
                Attempt::Start
            }
        }),
        ReaderCount::Known(1),
    );
    rig.running(1);
    rig.feed();
    rig.readers_now(ReaderCount::Unknown);
    rig.wait(|view| view.phase == Phase::Idle);
    rig.readers_now(ReaderCount::Known(1));
    // Nine seconds after the first start BEGAN (it took five).
    rig.advance(Duration::from_secs(4));
    rig.turns(2);
    assert_eq!(rig.starts(), 1, "a second start inside the spacing");
    // Eleven seconds after it began, six after it returned.
    rig.advance(Duration::from_secs(2));
    rig.running(2);
}

#[test]
fn a_start_for_the_shown_window_is_never_paced() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    rig.readers_now(ReaderCount::Unknown);
    rig.wait(|view| view.phase == Phase::Idle);
    rig.show();
    rig.running(2);
}

#[test]
fn a_restart_after_an_unknown_turn_of_a_loop_older_than_the_spacing_is_not_paced() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    rig.advance(PAST);
    rig.readers_now(ReaderCount::Unknown);
    rig.wait(|view| view.phase == Phase::Idle);
    rig.readers_now(ReaderCount::Known(1));
    rig.running(2);
}

#[test]
fn a_permission_answer_restarts_a_readers_start_without_waiting_for_the_spacing() {
    let rig = reader_rig_attempting(failing_once_with(PERMISSION), ReaderCount::Known(1));
    rig.wait(|view| view.start_error.is_some());
    rig.retry(RetryCause::Permission);
    rig.turns(3);
    assert_eq!(rig.starts(), 2, "the spacing held the answer's start");
    assert_eq!(rig.view().phase, Phase::Running);
}

#[test]
fn an_arriving_camera_restarts_a_readers_start_without_waiting_for_the_spacing() {
    let rig = reader_rig_attempting(failing_once_with(NOT_FOUND), ReaderCount::Known(1));
    rig.wait(|view| view.start_error.is_some());
    rig.retry(RetryCause::Device);
    rig.turns(3);
    assert_eq!(rig.starts(), 2, "the spacing held the arrival's start");
    assert_eq!(rig.view().phase, Phase::Running);
}

/// A new demand is a reason to try again, also while the window is shown
/// on the failed start's row.
#[test]
fn a_reader_arriving_rearms_a_failed_start_of_the_shown_window() {
    let rig = reader_rig_attempting(failing_once(), ReaderCount::Known(0));
    rig.show();
    rig.wait(|view| view.start_error.is_some());
    rig.turns(2);
    assert_eq!(rig.starts(), 1);
    rig.readers_now(ReaderCount::Known(1));
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

/// The Windows shape: the source answers `None`, so a count above zero in
/// the loop's signals starts nothing while the window is not shown.
#[test]
fn a_source_without_reader_demand_starts_nothing_for_a_reader() {
    let rig = rig_with_faults(Faults {
        readers: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
        ..Faults::default()
    });
    assert_eq!(starts_after_three_turns(&rig), 0);
}

#[test]
fn the_views_count_is_the_keepers_copy_with_no_loop() {
    let rig = reader_rig_attempting(Arc::new(|_| Attempt::Fail(ABSENT)), ReaderCount::Known(2));
    rig.wait(|view| view.start_error.is_some());
    rig.wait_turn();
    let view = rig.view();
    assert_eq!(
        (view.phase, view.readers),
        (Phase::Idle, ReaderCount::Known(2))
    );
    rig.readers_now(ReaderCount::Known(0));
    assert_eq!(rig.view().readers, ReaderCount::Known(0));
    rig.readers_now(ReaderCount::Unknown);
    assert_eq!(rig.view().readers, ReaderCount::Unknown);
}

#[test]
fn the_views_count_with_a_loop_is_the_keepers_copy_with_the_session_overrides() {
    let mut rig = reader_rig_with(
        Arc::new(|k| {
            if k == 0 {
                Attempt::HoldThenStart
            } else {
                Attempt::Start
            }
        }),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(2),
        SessionState::Owner,
        Faults {
            // The loop's own signals say otherwise: the view must not ask
            // them on a source that answers `readers`.
            readers: Some(Arc::new(Mutex::new(ReaderCount::Known(9)))),
            ..Faults::default()
        },
    );
    rig.gate.wait_entered();
    // Inside the start the copy is still the raw count from before it.
    let view = rig.answers(Keeper::view);
    assert_eq!(
        (view.phase, view.readers),
        (Phase::Starting, ReaderCount::Known(2))
    );
    rig.gate.open();
    rig.running(1);
    rig.feed();
    rig.wait(|view| view.readers == ReaderCount::Known(2));
    for (session, shown) in [
        (SessionState::DriverAbsent, ReaderCount::Known(0)),
        (SessionState::NotFeeding, ReaderCount::Unknown),
        (SessionState::NotStarted, ReaderCount::Unknown),
        (SessionState::Owner, ReaderCount::Known(2)),
        (SessionState::NotOwner, ReaderCount::Known(2)),
    ] {
        rig.session_now(session);
        assert_eq!(rig.view().readers, shown, "{session:?}");
    }
}

// The time the keeper copied the count, for the update's install
// (ADR-0029): the turn's own clock, never the time the system measured it.

#[test]
fn the_count_carries_the_turn_it_was_copied_on() {
    let rig = reader_rig(ReaderCount::Known(0));
    rig.wait_turn();
    assert_eq!(
        rig.keeper().readers_taken(),
        (ReaderCount::Known(0), Some(rig.now()))
    );
}

#[test]
fn the_time_moves_with_each_turn_that_copies() {
    let rig = reader_rig(ReaderCount::Known(0));
    rig.wait_turn();
    let first = rig.now();
    rig.advance(Duration::from_secs(3));
    rig.wait_turn();
    assert_eq!(
        rig.keeper().readers_taken(),
        (ReaderCount::Known(0), Some(first + Duration::from_secs(3)))
    );
}

#[test]
fn an_idle_turn_copies_the_count_and_its_time() {
    let rig = reader_rig_attempting(Arc::new(|_| Attempt::Fail(ABSENT)), ReaderCount::Known(2));
    rig.wait(|view| view.start_error.is_some());
    rig.advance(Duration::from_secs(5));
    rig.readers_now(ReaderCount::Known(0));
    assert_eq!(rig.view().phase, Phase::Idle);
    assert_eq!(
        rig.keeper().readers_taken(),
        (ReaderCount::Known(0), Some(rig.now()))
    );
}

#[test]
fn a_running_loops_turn_copies_the_count_and_its_time() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    for _ in 0..2 {
        rig.advance(Duration::from_secs(2));
        rig.wait_turn();
        let view = rig.view();
        assert_eq!(view.phase, Phase::Running);
        assert_eq!(view.readers, ReaderCount::Known(1));
        assert_eq!(
            rig.keeper().readers_taken(),
            (view.readers, Some(rig.now()))
        );
    }
}

/// A source that answered a count and then answers none: the old count
/// stays with the time it was copied, and so ages.
#[test]
fn a_turn_without_a_count_leaves_the_old_time_to_age() {
    let withheld = Arc::new(AtomicBool::new(false));
    let rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(0),
        SessionState::Owner,
        Faults {
            demand_withheld: Some(Arc::clone(&withheld)),
            ..Faults::default()
        },
    );
    rig.wait_turn();
    let copied = rig.now();
    withheld.store(true, Ordering::SeqCst);
    rig.advance(Duration::from_secs(3));
    rig.turns(3);
    assert_eq!(
        rig.keeper().readers_taken(),
        (ReaderCount::Known(0), Some(copied))
    );
}

/// The loop's signals know a count, but the source answers none: the
/// keeper made no copy, and nothing falls back to the signals.
#[test]
fn no_copy_gives_unknown_and_no_time() {
    let mut rig = rig_with_faults(Faults {
        readers: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait(|view| view.readers == ReaderCount::Known(1));
    assert_eq!(rig.keeper().readers_taken(), (ReaderCount::Unknown, None));
}

#[test]
fn a_source_without_a_count_leaves_no_time() {
    let rig = rig();
    rig.turns(3);
    assert_eq!(rig.keeper().readers_taken(), (ReaderCount::Unknown, None));
}

/// The log line is pinned by a unit test in `keeper.rs`, on the calling
/// thread; here, that the keeper reads it as unknown and lives.
#[test]
fn a_panicking_readers_call_reads_as_unknown_and_is_logged_once() {
    let armed = Arc::new(AtomicBool::new(false));
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults {
            demand_panics: Some(Arc::clone(&armed)),
            ..Faults::default()
        },
    );
    // A loop that only the reader keeps: an ignored panic would keep it.
    rig.running(1);
    rig.feed();
    armed.store(true, Ordering::SeqCst);
    let view = rig.wait(|view| view.phase == Phase::Idle);
    // Unknown, not zero: the copy says so, and no failure is recorded.
    assert_eq!(view.readers, ReaderCount::Unknown);
    assert_eq!(view.start_error, None);
    assert_eq!((rig.starts(), rig.closed()), (1, 1));
    assert_eq!(
        starts_after_three_turns(&rig),
        1,
        "an unknown count started it"
    );
    rig.show();
    rig.running(2);
}

/// On a source that answers the count, a loop that died by itself while
/// the window was not shown waits for the user when the window opens: the
/// window's return, like a new demand, does not re-arm it.
#[test]
fn a_loop_that_died_by_itself_while_hidden_waits_for_the_user_when_the_window_opens_for_a_reader() {
    let rig = reader_loop_died_with(OUTPUT_FATAL, false);
    rig.show();
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "opening the window restarted it");
    assert_eq!(rig.view().start_error, Some(ended_by_itself(OUTPUT_FATAL)));
    rig.retry(RetryCause::User);
    rig.running(2);
}

#[test]
fn the_camera_is_closed_when_the_last_reader_leaves() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    rig.readers_now(ReaderCount::Known(0));
    rig.stopped();
    assert_eq!(rig.closed(), 1);
    assert!(rig.capture_closed());
}

/// A panic in `readers` from a source that never answered `Some` keeps it
/// on today's path: a reader still keeps its loop through the loop's own
/// signals, and the panic does not move it onto the reader's path, where
/// an unknown count would stop the loop.
#[test]
fn a_readers_call_that_panics_before_any_answer_keeps_the_source_off_the_readers_path() {
    let mut rig = rig_with_faults(Faults {
        readers: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
        demand_panics: Some(Arc::new(AtomicBool::new(true))),
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait(|view| view.readers == ReaderCount::Known(1));
    rig.keeper().not_shown();
    rig.turns(3);
    assert_eq!(
        rig.view().phase,
        Phase::Running,
        "the panic stopped the loop"
    );
    assert_eq!(rig.closed(), 0);
}

/// A start an event re-armed leaves no failure standing once it succeeds:
/// later reader starts are spaced as any new demand is.
#[test]
fn a_start_an_event_rearmed_leaves_later_reader_starts_paced() {
    let mut rig = reader_rig_attempting(failing_once_with(PERMISSION), ReaderCount::Known(1));
    rig.wait(|view| view.start_error.is_some());
    rig.retry(RetryCause::Permission);
    rig.running(1);
    rig.feed();
    rig.readers_now(ReaderCount::Known(0));
    rig.stopped();
    rig.readers_now(ReaderCount::Known(1));
    rig.turns(2);
    assert_eq!(
        rig.starts(),
        2,
        "the old failure's retry skipped the spacing"
    );
}

/// A loop that died by itself while a reader read is re-armed by the user
/// only: hiding the window ends a demand and must not start it again for
/// the standing count, with no window on screen.
#[test]
fn hiding_the_window_does_not_restart_a_loop_that_died_by_itself_for_a_reader() {
    let rig = reader_loop_died_with(OUTPUT_FATAL, true);
    rig.keeper().not_shown();
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "restarted behind a hidden window");
    assert_eq!(rig.view().phase, Phase::Idle);
}

/// A rig whose loops each die once their frame 1 is delivered with age
/// 1000 (the clock panics on it: the output thread ends), with `faults`
/// besides.
fn dying_loops_rig(faults: Faults) -> Rig {
    rig_faulty(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup {
            clock_panics_at: Some(1000),
            ..Setup::default()
        }),
        settings(FaceLostSetting::StrongBlur),
        faults,
    )
}

/// Shows the window until loop `generation` runs and a reader count of
/// one is seen, ends the window's demand with one `not_shown`, checks that
/// the reader keeps the loop, then lets it die and waits for the death.
fn die_unseen(rig: &mut Rig, generation: u64) {
    rig.show();
    rig.running(generation);
    rig.feed();
    rig.wait_sent(1);
    rig.wait(|view| view.readers == ReaderCount::Known(1));
    rig.keeper().not_shown();
    rig.turns(2);
    assert_eq!(
        rig.view().phase,
        Phase::Running,
        "the reader did not keep it"
    );
    rig.last_feed().deliver(1, 1000);
    rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
}

/// A source without reader demand whose loops' signals read one reader.
fn signals_reader() -> Faults {
    Faults {
        readers: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
        ..Faults::default()
    }
}

/// On a source without reader demand (Linux): a loop that died by
/// itself after the window's demand ended, with no `not_shown` after the
/// death, waits for the user when the window opens, since nothing grew
/// the demand's epoch since the death. A window that keeps calling
/// `not_shown` is the next test's case.
#[test]
fn a_loop_that_died_while_hidden_waits_for_the_user_when_the_window_opens() {
    let mut rig = dying_loops_rig(signals_reader());
    die_unseen(&mut rig, 1);
    rig.show();
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "opening the window restarted it");
    rig.retry(RetryCause::User);
    rig.running(2);
}

/// On a source without reader demand, every `not_shown` grows the demand's
/// epoch, as on a keeper without reader demand: a hidden window calls it
/// on every pass, so a loop that died unseen starts again by itself when
/// the window returns.
#[test]
fn a_loop_that_died_unseen_starts_again_when_the_window_returns_on_a_source_without_reader_demand()
{
    let mut rig = dying_loops_rig(signals_reader());
    die_unseen(&mut rig, 1);
    not_shown_on_every_turn(&rig, 3);
    assert_eq!(rig.starts(), 1, "a loop started with the window hidden");
    rig.show();
    rig.turns(3);
    assert_eq!(rig.starts(), 2, "the window's return did not restart it");
}

/// The mirror on a source that answers the count: the hidden window's
/// `not_shown` on every pass re-arms nothing, so the loop that died unseen
/// waits for the user when the window returns.
#[test]
fn a_loop_that_died_unseen_waits_for_the_user_on_a_source_with_reader_demand() {
    let mut rig = dying_loops_rig(Faults {
        demand: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
        session: Some(Arc::new(Mutex::new(SessionState::Owner))),
        ..Faults::default()
    });
    die_unseen(&mut rig, 1);
    not_shown_on_every_turn(&rig, 3);
    rig.show();
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "the hidden window's passes re-armed it");
    rig.retry(RetryCause::User);
    rig.running(2);
}

/// A source answers `None` while a loop kept by a reader dies unseen, and
/// the hidden window's `not_shown` calls grow the demand's epoch, which
/// arms a start for the window's return; then the source begins to answer
/// `Some(Known(1))`, a reader that asks for a loop. What was armed stands:
/// nothing starts while the window is hidden, although the armed start and
/// the reader's count would allow it, because a loop that died by itself
/// gets no start for a reader while the window is not shown (only the
/// user's retry re-arms it); when the window is shown the armed start
/// happens once, since the epoch already differs from the failure's. From
/// then on the source counts as answering: a second loop that dies unseen
/// is not re-armed by the hidden window's passes.
#[test]
fn a_source_that_first_answers_after_a_death_keeps_what_was_armed() {
    let withheld = Arc::new(AtomicBool::new(true));
    let mut rig = dying_loops_rig(Faults {
        demand_withheld: Some(Arc::clone(&withheld)),
        demand: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
        session: Some(Arc::new(Mutex::new(SessionState::Owner))),
        ..signals_reader()
    });
    die_unseen(&mut rig, 1);
    not_shown_on_every_turn(&rig, 3);
    withheld.store(false, Ordering::SeqCst);
    not_shown_on_every_turn(&rig, 3);
    assert_eq!(rig.starts(), 1, "a loop started with the window hidden");
    rig.show();
    rig.turns(3);
    assert_eq!(rig.starts(), 2, "the armed start did not happen once");
    die_unseen(&mut rig, 2);
    not_shown_on_every_turn(&rig, 3);
    rig.show();
    rig.turns(3);
    assert_eq!(rig.starts(), 2, "the hidden window's passes re-armed it");
}

/// While a reader's start waits on the system's permission prompt the
/// keeper takes no turn, so its count is not refreshed: a quit still
/// counts as cutting that reader for as long as the prompt stands, even
/// after the count went to zero. Pins today's behaviour (stated for the
/// maintainer).
#[test]
fn quit_during_a_readers_start_blocked_on_the_prompt_still_cuts_the_reader() {
    use garim_app::view_model::tray::quit_cuts_a_reader;
    use garim_app::window::pass::{facts, shown_liveness};
    let rig = reader_rig_attempting(
        Arc::new(|k| {
            if k == 0 {
                Attempt::HoldThenStart
            } else {
                Attempt::Start
            }
        }),
        ReaderCount::Known(1),
    );
    rig.gate.wait_entered();
    let quit = || {
        let view = rig.answers(Keeper::view);
        assert_eq!(view.phase, Phase::Starting);
        let facts = facts(&view, shown_liveness(&view, Duration::ZERO), None, false);
        quit_cuts_a_reader(facts.readers, facts.loop_exists_or_starting)
    };
    assert!(quit(), "a quit was not counted as cutting a reader's start");
    *rig.faults.demand.as_ref().unwrap().lock().unwrap() = ReaderCount::Known(0);
    assert!(quit(), "the count was refreshed during the start");
    rig.gate.open();
}

/// A count that flaps between zero and one on every turn makes at most one
/// start per spacing: the first, then none until the spacing has passed
/// since that start began, then one more.
#[test]
fn a_count_flapping_every_turn_starts_at_most_once_per_spacing() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    for _ in 0..3 {
        rig.readers_now(ReaderCount::Known(0));
        rig.readers_now(ReaderCount::Known(1));
    }
    rig.turns(2);
    assert_eq!(
        rig.starts(),
        1,
        "a flap started the camera inside the spacing"
    );
    rig.advance(PAST);
    rig.running(2);
    rig.feed();
    rig.readers_now(ReaderCount::Known(0));
    rig.readers_now(ReaderCount::Known(1));
    rig.turns(2);
    assert_eq!(rig.starts(), 2);
}

/// A reader's start, with the window never shown, that found no camera:
/// the tray reads the "no camera" row with the dotted mask, not resting.
#[test]
fn a_readers_start_that_found_no_camera_reads_its_row_in_the_tray() {
    use garim_app::view_model::Row;
    use garim_app::view_model::tray::{Glyph, tray_view};
    use garim_app::window::pass::{facts, shown_liveness};
    let rig = reader_rig_attempting(
        Arc::new(|_| Attempt::Fail(NO_CAMERA)),
        ReaderCount::Known(1),
    );
    let view = rig.wait(|view| view.start_error.is_some());
    assert_eq!(view.start_error, Some(start_failed(NO_CAMERA)));
    let facts = facts(&view, shown_liveness(&view, Duration::ZERO), None, false);
    assert_eq!(
        garim_app::view_model::window_view(&facts, false).row,
        Row::NoCamera
    );
    let shown = tray_view(&facts, false, None);
    assert_eq!(shown.glyph, Glyph::MaskWithDot);
    assert_eq!(shown.sentence.id(), "state-badge-no-camera");
}

// The app allows reader starts only while its tray is present
// (`Keeper::allow_reader_starts`).

/// A never-shown rig whose source answers `Known(1)` and whose loops feed,
/// with reader starts left off.
fn reader_starts_off_rig() -> Rig {
    reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults {
            reader_starts_off: true,
            ..Faults::default()
        },
    )
}

/// The product's default: the count is known before the keeper is spawned,
/// and nothing allows reader starts.
#[test]
fn no_loop_is_started_for_a_reader_until_the_app_allows_it() {
    let rig = reader_starts_off_rig();
    rig.turns(3);
    assert_eq!(rig.starts(), 0, "a reader started a loop unallowed");
    let view = rig.view();
    assert_eq!(
        (view.phase, view.readers),
        (Phase::Idle, ReaderCount::Known(1))
    );
}

/// The app's hold of readers after an update reaches the keeper only as
/// reader starts not allowed; the source must still be asked for its
/// readers in every turn, with no window, whatever the switch says: that
/// call makes the source and its reader watch, whose looks the driver's
/// "the listed camera stays" needs (ADR-0029, the amendment's item 4).
#[test]
fn the_hold_does_not_keep_the_source_from_being_asked() {
    let rig = reader_starts_off_rig();
    for allowed in [None, Some(false), Some(true), Some(false)] {
        if let Some(allowed) = allowed {
            rig.keeper().allow_reader_starts(allowed);
        }
        rig.wait_turn();
        let before = rig.turns_taken();
        rig.turns(3);
        let asked = rig.turns_taken() - before;
        assert!(asked >= 3, "{allowed:?}: asked {asked} times in 3 turns");
    }
}

#[test]
fn allowing_reader_starts_with_a_reader_present_starts_the_loop() {
    let mut rig = reader_starts_off_rig();
    rig.turns(3);
    assert_eq!(rig.starts(), 0);
    rig.keeper().allow_reader_starts(true);
    rig.running(1);
    rig.feed();
    rig.turns(2);
    assert_eq!(rig.starts(), 1);
}

#[test]
fn a_loop_a_reader_keeps_is_not_stopped_when_reader_starts_are_disallowed() {
    let mut rig = reader_starts_off_rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.keeper().not_shown();
    rig.turns(3);
    assert_eq!(rig.view().phase, Phase::Running, "the switch stopped it");
    assert_eq!((rig.starts(), rig.closed()), (1, 0));
}

#[test]
fn disallowing_reader_starts_stops_no_running_loop_and_starts_none_after_it_ends() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    rig.keeper().allow_reader_starts(false);
    rig.turns(3);
    assert_eq!(rig.view().phase, Phase::Running, "the switch stopped it");
    rig.readers_now(ReaderCount::Known(0));
    rig.stopped();
    assert_eq!(rig.closed(), 1);
    // A new demand, past the spacing: only the switch holds it.
    rig.advance(PAST);
    rig.readers_now(ReaderCount::Known(1));
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "a reader started a loop unallowed");
    assert_eq!(rig.view().phase, Phase::Idle);
}

/// Unlike `unknown_then_known_is_not_a_new_demand`, nothing failed here:
/// there a failed start's record stands and only a new demand re-arms it;
/// here a standing known count asks for a loop by itself.
#[test]
fn a_count_that_turns_known_with_a_reader_present_starts_the_loop() {
    let mut rig = reader_rig(ReaderCount::Unknown);
    rig.turns(3);
    assert_eq!(rig.starts(), 0);
    rig.readers_now(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    rig.turns(2);
    assert_eq!(rig.starts(), 1);
}

/// The user's retry re-arms a loop that died by itself (`may_start`); with
/// the window hidden and reader starts off, nothing asks for a loop, so
/// neither that retry nor a camera event restarts it. In the product the
/// user's retry comes from a shown window; it is used here because it is
/// the only cause that re-arms a loop that ended by itself.
#[test]
fn a_kept_loop_that_died_is_not_restarted_for_a_reader_while_reader_starts_are_disallowed() {
    let mut rig = dying_loops_rig(Faults {
        demand: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
        session: Some(Arc::new(Mutex::new(SessionState::Owner))),
        reader_starts_off: true,
        ..Faults::default()
    });
    die_unseen(&mut rig, 1);
    rig.retry(RetryCause::Device);
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "restarted for a reader unallowed");
    assert_eq!(rig.view().phase, Phase::Idle);
}

/// As `a_released_loop_is_started_again_by_a_new_demand_and_by_the_window`,
/// with reader starts turned off after the reader's start: the new demand
/// that re-arms a release there starts nothing here.
#[test]
fn a_released_loop_is_not_restarted_for_a_reader_while_reader_starts_are_disallowed() {
    let mut rig = stalling(SessionState::NotFeeding, None);
    rig.running(1);
    rig.feed();
    rig.keeper().allow_reader_starts(false);
    rig.advance(PAST);
    rig.released();
    rig.readers_now(ReaderCount::Known(0));
    rig.readers_now(ReaderCount::Known(1));
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "restarted for a reader unallowed");
    assert_eq!(rig.view().phase, Phase::Idle);
}

// The camera choice: the source records the choice it was given before each
// start (`set_camera`) and lists what the faults give (`cameras`).

fn chosen(id: &str) -> CameraChoice {
    CameraChoice::Chosen {
        id: DeviceId(id.to_owned()),
        name: format!("Camera {id}"),
    }
}

fn device(id: &str) -> Device {
    Device {
        id: DeviceId(id.to_owned()),
        name: format!("Camera {id}"),
    }
}

impl Rig {
    /// The choices the starts were given, in order.
    fn choices(&self) -> Vec<CameraChoice> {
        self.choices.lock().unwrap().clone()
    }

    /// How many times the source was asked for its cameras.
    fn listed(&self) -> u64 {
        self.listed.load(Ordering::SeqCst)
    }

    /// Stores `camera` as the choice, failing if the call waits.
    fn choose(&self, camera: CameraChoice) {
        self.answers(move |keeper| keeper.set_camera(camera));
    }

    /// Asks for a list, failing if the call waits.
    fn list(&self) {
        self.answers(Keeper::list_cameras);
    }
}

/// A rig spawned with `camera`, with `faults` besides.
fn choosing(camera: CameraChoice, faults: Faults) -> Rig {
    rig_with_faults(Faults {
        camera: Some(camera),
        ..faults
    })
}

/// Makes the last loop's capture report `error` and waits until its status
/// says that error stands.
fn break_with(rig: &mut Rig, error: StageError) {
    let Stage::Capture(kind) = error.stage else {
        panic!("not a capture error");
    };
    rig.last_feed().fail(error);
    rig.wait(|view| {
        view.status
            .is_some_and(|status| status.capture_standing == Some(kind))
    });
}

#[test]
fn a_start_is_given_the_choice_it_was_spawned_with() {
    let mut rig = choosing(
        chosen("a"),
        Faults {
            demand: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
            ..Faults::default()
        },
    );
    rig.running(1);
    rig.feed();
    assert_eq!(rig.choices(), [chosen("a")]);
}

#[test]
fn the_choice_reaches_the_next_start_not_a_running_loop() {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.choose(chosen("b"));
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "a healthy loop was restarted");
    assert_eq!(rig.view().phase, Phase::Running);
    rig.keeper().not_shown();
    rig.stopped();
    rig.show();
    rig.running(2);
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
}

#[test]
fn setting_the_same_choice_again_counts_no_retry() {
    let rig = failed_with(ABSENT);
    rig.choose(CameraChoice::Automatic);
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "the same choice re-armed the start");
    let rig = rig_faulty(
        failing_once_with(ABSENT),
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
        Faults {
            camera: Some(chosen("a")),
            ..Faults::default()
        },
    );
    rig.show();
    rig.wait(|view| view.start_error.is_some());
    rig.choose(chosen("a"));
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "an equal choice re-armed the start");
}

#[test]
fn choosing_another_camera_rearms_a_start_that_failed() {
    let rig = failed_with(BUSY);
    rig.turns(3);
    assert_eq!(rig.starts(), 1);
    rig.choose(chosen("b"));
    rig.running(1);
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
}

#[test]
fn a_choice_changed_while_no_loop_is_wanted_starts_when_one_is_wanted() {
    let rig = rig();
    rig.choose(chosen("b"));
    rig.turns(3);
    assert_eq!(rig.starts(), 0, "a choice opened a camera nobody wants");
    rig.show();
    rig.running(1);
    rig.turns(2);
    assert_eq!(rig.choices(), [chosen("b")]);
}

#[test]
fn choosing_restarts_a_broken_loop_on_an_outdated_choice_when_shown() {
    let mut rig = rig();
    rig.standing_on(NOT_FOUND);
    rig.choose(chosen("b"));
    let view = rig.running(2);
    assert_eq!(view.start_error, None, "the stop recorded a failure");
    assert_eq!(rig.reopens(), [], "the choice was sent as a reopen");
    assert_eq!(rig.closed(), 1);
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
}

/// A loop a reader keeps while the window is hidden, standing on "not
/// found", gets a new choice: no event reaches it as a reopen, and the
/// window's return then stops it and starts one on the new choice.
fn outdated_loop_left_alone_while_hidden(rig: &Rig) {
    rig.choose(chosen("b"));
    rig.retry(RetryCause::Device);
    rig.retry(RetryCause::Permission);
    rig.turns(3);
    assert_eq!(rig.reopens(), [], "an event reopened an outdated choice");
    assert_eq!((rig.starts(), rig.view().phase), (1, Phase::Running));
    rig.show();
    rig.running(2);
    assert_eq!(rig.reopens(), []);
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
}

#[test]
fn a_broken_loop_on_an_outdated_choice_is_left_alone_while_not_shown() {
    // A source that answers the reader count.
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    break_with(&mut rig, NOT_FOUND);
    outdated_loop_left_alone_while_hidden(&rig);
    // A source that does not: the loop's signals keep it.
    let mut rig = rig_with_faults(signals_reader());
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.wait(|view| view.readers == ReaderCount::Known(1));
    rig.keeper().not_shown();
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running);
    break_with(&mut rig, NOT_FOUND);
    outdated_loop_left_alone_while_hidden(&rig);
}

#[test]
fn a_user_retry_merged_with_a_device_event_after_the_choice_changed_stops_and_starts_fresh() {
    let (mut rig, gate, armed) = holdable();
    rig.standing_on(NOT_FOUND);
    armed.store(true, Ordering::SeqCst);
    gate.wait_entered();
    rig.choose(chosen("b"));
    rig.retry(RetryCause::Device);
    gate.open();
    rig.running(2);
    assert_eq!(rig.reopens(), [], "the merged retry was sent as a reopen");
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
}

#[test]
fn choosing_a_camera_does_not_restart_a_healthy_loop_a_reader_keeps() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.choose(chosen("b"));
    rig.turns(3);
    assert_eq!((rig.starts(), rig.closed()), (1, 0));
    assert_eq!(rig.view().phase, Phase::Running);
}

#[test]
fn a_loop_that_breaks_after_a_change_made_while_healthy_waits_for_the_user() {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.choose(chosen("b"));
    rig.turns(3);
    break_with(&mut rig, NOT_FOUND);
    rig.retry(RetryCause::Device);
    rig.turns(3);
    assert_eq!(rig.reopens(), [], "an arrival reopened an outdated choice");
    assert_eq!(rig.starts(), 1);
    rig.retry(RetryCause::User);
    rig.running(2);
    assert_eq!(rig.reopens(), []);
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
}

#[test]
fn a_loop_on_the_stored_choice_reopens_as_before() {
    let mut rig = choosing(chosen("a"), Faults::default());
    rig.standing_on(NOT_FOUND);
    rig.retry(RetryCause::Device);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::Device]);
    rig.choose(chosen("a"));
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::Device, RetryCause::User]);
    assert_eq!((rig.starts(), rig.view().generation), (1, 1));
}

#[test]
fn a_choice_set_during_a_start_rearms_or_restarts() {
    // The start fails: it is re-armed and starts on the new choice.
    let rig = rig_attempting(holding_then_failing_with(BUSY));
    rig.show();
    rig.gate.wait_entered();
    rig.choose(chosen("b"));
    rig.gate.open();
    rig.running(1);
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
    // The start succeeds on the old choice and later stands on an error:
    // an arrival reaches it as nothing, the user's retry starts fresh.
    let mut rig = rig_attempting(Arc::new(|k| {
        if k == 0 {
            Attempt::HoldThenStart
        } else {
            Attempt::Start
        }
    }));
    rig.show();
    rig.gate.wait_entered();
    rig.choose(chosen("b"));
    rig.gate.open();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "a healthy loop was restarted");
    break_with(&mut rig, NOT_FOUND);
    rig.retry(RetryCause::Device);
    rig.turns(3);
    assert_eq!((rig.reopens(), rig.starts()), (vec![], 1));
    rig.retry(RetryCause::User);
    rig.running(2);
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
}

/// A choice set after a turn's look and before its start reaches that
/// start: the start copies the choice with the counts it is re-armed by.
#[test]
fn a_choice_set_after_a_turns_look_reaches_the_start_of_that_turn() {
    let gate = Gate::default();
    let armed = Arc::new(AtomicBool::new(false));
    let demand = Arc::new(Mutex::new(ReaderCount::Known(0)));
    let rig = rig_with_faults(Faults {
        demand: Some(Arc::clone(&demand)),
        readers_hold: Some((gate.clone(), Arc::clone(&armed))),
        ..Faults::default()
    });
    // Reader starts are allowed in every look from here on.
    rig.turns(2);
    armed.store(true, Ordering::SeqCst);
    gate.wait_entered();
    *demand.lock().unwrap() = ReaderCount::Known(1);
    rig.choose(chosen("b"));
    gate.open();
    rig.running(1);
    assert_eq!(rig.choices(), [chosen("b")]);
}

/// A turn that copied "shown" and is held before its start does not start
/// once the window stopped asking: the window that then reads `Idle` knows
/// no start follows. Nothing failed, so nothing is recorded, and the next
/// show starts as usual.
#[test]
fn a_start_decided_before_the_window_stopped_asking_is_dropped() {
    let listing = Gate::default();
    let hold = Gate::default();
    let armed = Arc::new(AtomicBool::new(false));
    let rig = rig_with_faults(Faults {
        listing_hold: Some(listing.clone()),
        readers_hold: Some((hold.clone(), Arc::clone(&armed))),
        ..Faults::default()
    });
    rig.turns(2);
    // Hold a turn at its end, so that the next turn's look is the first
    // one after the show and is held right after it.
    rig.list();
    listing.wait_entered();
    armed.store(true, Ordering::SeqCst);
    rig.show();
    listing.open();
    hold.wait_entered();
    rig.keeper().not_shown();
    hold.open();
    rig.turns(3);
    assert_eq!(rig.starts(), 0, "a start followed the end of the demand");
    let view = rig.view();
    assert_eq!(view.phase, Phase::Idle);
    assert_eq!(view.start_error, None);
    rig.show();
    rig.running(1);
    assert_eq!(rig.starts(), 1);
}

/// The same for a reader's start held after its look while the app forbids
/// reader starts.
#[test]
fn a_reader_start_decided_before_reader_starts_were_forbidden_is_dropped() {
    let hold = Gate::default();
    let armed = Arc::new(AtomicBool::new(false));
    let rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(0),
        SessionState::Owner,
        Faults {
            readers_hold: Some((hold.clone(), Arc::clone(&armed))),
            ..Faults::default()
        },
    );
    // Reader starts are allowed in every look from here on.
    rig.turns(2);
    armed.store(true, Ordering::SeqCst);
    hold.wait_entered();
    *rig.faults.demand.as_ref().unwrap().lock().unwrap() = ReaderCount::Known(1);
    rig.keeper().allow_reader_starts(false);
    hold.open();
    rig.turns(3);
    assert_eq!(rig.starts(), 0, "a reader start followed the switch");
    let view = rig.view();
    assert_eq!(view.phase, Phase::Idle);
    assert_eq!(view.start_error, None);
    rig.keeper().allow_reader_starts(true);
    rig.running(1);
    assert_eq!(rig.starts(), 1);
}

/// Gates that hold a turn right after its look: `listing` holds the turn
/// before it at its end, `hold` the turn itself in the source's `readers`.
/// One use per rig: an opened gate stays open.
#[derive(Default)]
struct Held {
    listing: Gate,
    hold: Gate,
    armed: Arc<AtomicBool>,
}

impl Held {
    fn faults(&self, faults: Faults) -> Faults {
        Faults {
            listing_hold: Some(self.listing.clone()),
            readers_hold: Some((self.hold.clone(), Arc::clone(&self.armed))),
            ..faults
        }
    }

    /// Holds a turn at its end, runs `change`, and holds the next turn,
    /// whose look is the first one after `change`, right after that look.
    fn after(&self, rig: &Rig, change: impl FnOnce(&Rig)) {
        rig.list();
        self.listing.wait_entered();
        self.armed.store(true, Ordering::SeqCst);
        change(rig);
        self.listing.open();
        self.hold.wait_entered();
    }

    /// Lets the held turn go on to its step.
    fn go_on(&self) {
        self.hold.open();
    }
}

/// Lets three turns pass and checks that none started a loop or recorded
/// a failure.
fn nothing_started(rig: &Rig) {
    rig.turns(3);
    assert_eq!(rig.starts(), 0, "a start followed the end of its demand");
    let view = rig.view();
    assert_eq!(view.phase, Phase::Idle);
    assert_eq!(view.start_error, None);
}

/// A turn decided a start with the window shown and a reader counted; the
/// window hid before the start began. The reader still wants the loop, so
/// that turn starts it, as a reader's start: the spacing runs from it.
#[test]
fn a_window_start_dropped_by_a_hide_still_starts_for_a_counted_reader() {
    let held = Held::default();
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        SessionState::Owner,
        held.faults(Faults::default()),
    );
    // A reader's start at 0 s, ended: a reader's own start is not due
    // again before 10 s.
    rig.running(1);
    rig.feed();
    rig.readers_now(ReaderCount::Known(0));
    rig.stopped();
    rig.advance(Duration::from_secs(5));
    held.after(&rig, Rig::show);
    *rig.faults.demand.as_ref().unwrap().lock().unwrap() = ReaderCount::Known(1);
    rig.keeper().not_shown();
    held.go_on();
    // At 5 s only the held turn's start can start loop 2.
    rig.running(2);
    rig.feed();
    // At 11 s the first start's spacing has passed and this one's (from
    // 5 s) has not: a new demand waits.
    rig.readers_now(ReaderCount::Known(0));
    rig.stopped();
    rig.advance(Duration::from_secs(6));
    rig.readers_now(ReaderCount::Known(1));
    rig.turns(2);
    assert_eq!(rig.starts(), 2, "the start was not spaced as a reader's");
    rig.advance(Duration::from_secs(4));
    rig.running(3);
}

#[test]
fn a_start_whose_lease_ran_out_before_it_began_is_dropped() {
    let held = Held::default();
    let rig = rig_with_faults(held.faults(Faults::default()));
    rig.turns(2);
    held.after(&rig, |rig| rig.keeper().shown(rig.now()));
    rig.advance(PAST);
    held.go_on();
    nothing_started(&rig);
    rig.show();
    rig.running(1);
    assert_eq!(rig.starts(), 1);
}

#[test]
fn a_start_decided_before_the_session_locked_is_dropped() {
    let held = Held::default();
    let rig = rig_with_faults(held.faults(Faults::default()));
    rig.turns(2);
    held.after(&rig, Rig::show);
    rig.lock();
    held.go_on();
    nothing_started(&rig);
    rig.unlock();
    rig.show();
    rig.running(1);
    assert_eq!(rig.starts(), 1);
}

#[test]
fn a_start_decided_before_the_session_locked_is_dropped_for_a_reader() {
    let held = Held::default();
    let rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(0),
        SessionState::Owner,
        held.faults(Faults::default()),
    );
    rig.turns(2);
    held.after(&rig, |_| {});
    *rig.faults.demand.as_ref().unwrap().lock().unwrap() = ReaderCount::Known(1);
    rig.lock();
    held.go_on();
    nothing_started(&rig);
    // The count that stands at the unlock starts the loop.
    rig.unlock();
    rig.running(1);
    assert_eq!(rig.starts(), 1);
}

/// The re-check asks about the demand when the start begins, not about the
/// turn's copy: a window shown again by then is a window that is shown.
#[test]
fn a_window_shown_again_before_the_held_turn_goes_on_starts() {
    let held = Held::default();
    let rig = rig_with_faults(held.faults(Faults::default()));
    rig.turns(2);
    held.after(&rig, Rig::show);
    rig.keeper().not_shown();
    rig.show();
    held.go_on();
    rig.running(1);
    assert_eq!(rig.starts(), 1);
}

#[test]
fn a_retry_whose_demand_ended_before_it_began_is_dropped_and_keeps_the_earlier_error() {
    let held = Held::default();
    let rig = rig_faulty(
        Arc::new(|k| {
            if k == 0 {
                Attempt::Fail(BUSY)
            } else {
                Attempt::Start
            }
        }),
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
        held.faults(Faults::default()),
    );
    rig.show();
    rig.wait(|view| view.start_error == Some(start_failed(BUSY)));
    held.after(&rig, |rig| rig.retry(RetryCause::User));
    rig.keeper().not_shown();
    held.go_on();
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "the retry started after the demand ended");
    assert_eq!(rig.view().start_error, Some(start_failed(BUSY)));
    rig.show();
    rig.wait(|view| view.phase == Phase::Running);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn camera_chosen_is_true_only_for_a_chosen_start_that_is_still_the_choice() {
    let rig = rig();
    rig.show();
    assert!(!rig.running(1).camera_chosen, "automatic read as chosen");
    let rig = choosing(chosen("a"), Faults::default());
    rig.turns(2);
    assert!(!rig.view().camera_chosen, "no loop and no failure");
    rig.show();
    assert!(rig.running(1).camera_chosen);
    rig.choose(chosen("b"));
    assert!(!rig.view().camera_chosen, "the loop's choice is outdated");
    rig.choose(chosen("a"));
    assert!(rig.view().camera_chosen);
    // A failed start.
    let rig = rig_faulty(
        Arc::new(|_| Attempt::Fail(BUSY)),
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
        Faults {
            camera: Some(chosen("a")),
            ..Faults::default()
        },
    );
    rig.show();
    assert!(rig.wait(|view| view.start_error.is_some()).camera_chosen);
    rig.keeper().not_shown();
    rig.wait_turn();
    rig.choose(chosen("b"));
    rig.turns(3);
    assert_eq!(rig.starts(), 1);
    assert!(
        !rig.view().camera_chosen,
        "the failed start's choice is outdated"
    );
    rig.choose(chosen("a"));
    assert!(rig.view().camera_chosen);
}

/// `camera_outdated` says that the loop that runs, or the failed start that
/// stands, was started on a choice that is no longer the stored one, in
/// every direction (default to chosen, chosen to default, chosen to
/// another), on a silent loop too; false with no loop, once a loop ended by
/// itself and once one was released.
#[test]
fn camera_outdated_reads_true_only_while_a_loop_stands_on_another_choice() {
    let rig = rig();
    rig.show();
    // A silent running loop: no frame is ever fed.
    assert!(!rig.running(1).camera_outdated, "nothing changed");
    rig.choose(chosen("a"));
    assert!(rig.view().camera_outdated, "default to chosen");
    rig.choose(CameraChoice::Automatic);
    assert!(!rig.view().camera_outdated, "back to the loop's choice");
    let rig = choosing(chosen("a"), Faults::default());
    rig.turns(2);
    rig.choose(chosen("b"));
    assert!(!rig.view().camera_outdated, "no loop and no failure");
    rig.choose(chosen("a"));
    rig.show();
    assert!(!rig.running(1).camera_outdated);
    rig.choose(CameraChoice::Automatic);
    assert!(rig.view().camera_outdated, "chosen to default");
    rig.choose(chosen("b"));
    assert!(rig.view().camera_outdated, "chosen to another");
    // A failed start that stands.
    let rig = rig_faulty(
        Arc::new(|_| Attempt::Fail(BUSY)),
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
        Faults {
            camera: Some(chosen("a")),
            ..Faults::default()
        },
    );
    rig.show();
    assert!(!rig.wait(|view| view.start_error.is_some()).camera_outdated);
    rig.keeper().not_shown();
    rig.wait_turn();
    rig.choose(CameraChoice::Automatic);
    rig.turns(3);
    assert_eq!(rig.starts(), 1);
    assert!(rig.view().camera_outdated, "the failed start's choice");
}

/// After the loop is gone (ended by itself, or released) nothing stands on
/// a choice, so nothing is outdated.
#[test]
fn camera_outdated_reads_false_once_the_loop_ended_or_was_released() {
    let mut rig = dying_loops_rig(Faults {
        camera: Some(chosen("a")),
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    rig.choose(chosen("b"));
    assert!(rig.view().camera_outdated);
    rig.feed();
    rig.wait_sent(1);
    rig.last_feed().deliver(1, 1000);
    let view = rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    assert!(!view.camera_outdated, "a loop that ended by itself");
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        SessionState::NotFeeding,
        Faults {
            camera: Some(chosen("a")),
            ..Faults::default()
        },
    );
    rig.running(1);
    rig.choose(chosen("b"));
    assert!(rig.view().camera_outdated);
    rig.feed();
    rig.advance(PAST);
    assert!(!rig.released().camera_outdated, "a released loop");
}

/// A rig whose source lists cameras `a` and `b`, with `faults` besides.
fn listing_rig(attempts: Attempts, faults: Faults) -> Rig {
    rig_faulty(
        attempts,
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
        Faults {
            listing: Some(Arc::new(Mutex::new(vec![device("a"), device("b")]))),
            ..faults
        },
    )
}

#[test]
fn a_listing_is_made_only_when_asked_and_never_on_a_turn_that_starts() {
    let rig = listing_rig(Arc::new(|_| Attempt::Start), Faults::default());
    rig.show();
    rig.running(1);
    rig.turns(3);
    assert_eq!(rig.listed(), 0, "listed unasked");
    assert!(rig.keeper().cameras().is_none());
    rig.list();
    rig.wait(|view| view.cameras_listed == 1);
    let list = rig.keeper().cameras().expect("a list");
    let ids: Vec<_> = list
        .entries
        .iter()
        .map(|entry| entry.id.0.as_str())
        .collect();
    assert_eq!(ids, ["a", "b"]);
    assert_eq!(list.default, Some(0));
    rig.turns(3);
    assert_eq!(rig.listed(), 1, "listed again unasked");
    // A list asked during a start is made on the turn after it.
    let hold = Gate::default();
    let armed = Arc::new(AtomicBool::new(false));
    let rig = listing_rig(
        Arc::new(|_| Attempt::HoldThenStart),
        Faults {
            readers_hold: Some((hold.clone(), Arc::clone(&armed))),
            ..Faults::default()
        },
    );
    rig.show();
    rig.gate.wait_entered();
    rig.list();
    armed.store(true, Ordering::SeqCst);
    rig.gate.open();
    // The next turn is held before it could list.
    hold.wait_entered();
    assert_eq!(rig.listed(), 0, "listed on the turn that started");
    hold.open();
    rig.wait(|view| view.cameras_listed == 1);
    assert_eq!(rig.listed(), 1);
}

#[test]
fn an_arrival_lists_again_once_a_list_was_asked() {
    let rig = listing_rig(Arc::new(|_| Attempt::Start), Faults::default());
    rig.retry(RetryCause::Device);
    rig.turns(3);
    assert_eq!(rig.listed(), 0, "an arrival listed before any ask");
    rig.list();
    rig.wait(|view| view.cameras_listed == 1);
    rig.faults
        .listing
        .as_ref()
        .unwrap()
        .lock()
        .unwrap()
        .push(device("c"));
    rig.retry(RetryCause::Device);
    rig.wait(|view| view.cameras_listed == 2);
    assert_eq!(rig.keeper().cameras().expect("a list").entries.len(), 3);
    rig.turns(3);
    assert_eq!(rig.listed(), 2, "one arrival listed more than once");
}

#[test]
fn a_list_asked_during_a_listing_is_made_again() {
    let hold = Gate::default();
    let rig = listing_rig(
        Arc::new(|_| Attempt::Start),
        Faults {
            listing_hold: Some(hold.clone()),
            ..Faults::default()
        },
    );
    rig.list();
    hold.wait_entered();
    rig.list();
    hold.open();
    rig.wait(|view| view.cameras_listed == 2);
    rig.turns(3);
    assert_eq!(rig.listed(), 2);
}

#[test]
fn camera_chosen_reads_false_after_a_chosen_loop_ended_by_itself_and_after_a_release() {
    let mut rig = dying_loops_rig(Faults {
        camera: Some(chosen("a")),
        ..Faults::default()
    });
    rig.show();
    assert!(rig.running(1).camera_chosen);
    rig.feed();
    rig.wait_sent(1);
    rig.last_feed().deliver(1, 1000);
    let view = rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    assert!(!view.camera_chosen, "a loop that ended by itself");
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        SessionState::NotFeeding,
        Faults {
            camera: Some(chosen("a")),
            ..Faults::default()
        },
    );
    assert!(rig.running(1).camera_chosen);
    rig.feed();
    rig.advance(PAST);
    assert!(!rig.released().camera_chosen, "a released loop");
}

#[test]
fn a_panicking_listing_reads_as_no_list() {
    let panics = Arc::new(AtomicBool::new(false));
    let rig = listing_rig(
        Arc::new(|_| Attempt::Start),
        Faults {
            listing_panics: Some(Arc::clone(&panics)),
            ..Faults::default()
        },
    );
    rig.list();
    rig.wait(|view| view.cameras_listed == 1);
    assert!(rig.keeper().cameras().is_some());
    panics.store(true, Ordering::SeqCst);
    rig.list();
    rig.wait(|view| view.cameras_listed == 2);
    assert!(
        rig.keeper().cameras().is_none(),
        "a panic kept the old list"
    );
    rig.show();
    rig.running(1);
}

// The stall bound (`Timing::stall_bound`). These tests never call `show`
// (its pass is dated an hour ahead and would hold the last pass there):
// every pass is dated on the rig's clock, which stands still unless the
// test advances it, so each sequence is exact whatever real time does.

/// Windows' bound (`platform::stall_bound`).
const STALL: Duration = Duration::from_secs(60);
/// The longest stall measured behind a menu held open.
const SIXTEEN: Duration = Duration::from_secs(16);
/// About how often a hidden window's interface thread runs a pass.
const LOGIC_GAP: Duration = Duration::from_millis(250);

fn stalling_rig(stall_bound: Option<Duration>, attempts: Attempts) -> Rig {
    rig_faulty(
        attempts,
        Arc::new(|_| Setup::default()),
        settings(FaceLostSetting::StrongBlur),
        Faults {
            stall_bound,
            ..Faults::default()
        },
    )
}

fn starting() -> Attempts {
    Arc::new(|_| Attempt::Start)
}

impl Rig {
    /// A pass of the interface thread began at `now`, drawn or not.
    fn alive(&self, now: Instant) {
        self.keeper().alive(now);
    }

    /// A pass that draws nothing, `gap` after the clock's last position.
    fn logic_pass_after(&self, gap: Duration) {
        self.advance(gap);
        self.alive(self.now());
    }

    /// A drawn pass at the clock's time: alive, then shown, as the window
    /// reports one.
    fn full_pass(&self) {
        self.alive(self.now());
        self.keeper().shown(self.now());
    }

    /// Loop 1 runs after a drawn pass.
    fn drawn_and_running(&mut self) {
        self.full_pass();
        self.running(1);
        self.feed();
    }

    /// Two later turns find loop 1 still running, and no other was started.
    fn keeps_loop_one(&self) {
        self.turns(2);
        let view = self.view();
        assert_eq!(view.phase, Phase::Running, "{view:?}");
        assert_eq!(view.generation, 1, "{view:?}");
        assert_eq!(self.starts(), 1);
    }

    /// Two later turns find no loop, and no other was started.
    fn stays_idle(&self) {
        self.turns(2);
        assert_eq!(self.view().phase, Phase::Idle);
        assert_eq!(self.starts(), 1);
    }
}

fn sixteen_seconds_without_a_pass(stall_bound: Option<Duration>) -> Rig {
    let mut rig = stalling_rig(stall_bound, starting());
    rig.drawn_and_running();
    rig.advance(SIXTEEN);
    rig
}

#[test]
fn a_shown_window_with_no_pass_for_sixteen_seconds_keeps_its_loop_under_the_stall_bound() {
    let rig = sixteen_seconds_without_a_pass(Some(STALL));
    rig.keeps_loop_one();
    // The stall ends with a logic pass, a turn, then the drawn pass.
    rig.alive(rig.now());
    rig.wait_turn();
    rig.keeper().shown(rig.now());
    rig.keeps_loop_one();
    let control = sixteen_seconds_without_a_pass(None);
    control.stopped();
    assert_eq!(control.starts(), 1);
}

#[test]
fn a_stall_right_after_a_logic_pass_keeps_the_loop() {
    let mut rig = stalling_rig(Some(STALL), starting());
    rig.drawn_and_running();
    rig.logic_pass_after(Duration::from_millis(30));
    rig.logic_pass_after(SIXTEEN);
    // A turn between the pass that ends the stall and the drawn one.
    rig.wait_turn();
    rig.keeper().shown(rig.now());
    rig.keeps_loop_one();
}

#[test]
fn a_stall_after_less_than_a_lease_of_logic_passes_keeps_the_loop() {
    let mut rig = stalling_rig(Some(STALL), starting());
    rig.drawn_and_running();
    for _ in 0..3 {
        rig.logic_pass_after(LOGIC_GAP);
    }
    rig.logic_pass_after(SIXTEEN);
    rig.wait_turn();
    rig.keeper().shown(rig.now());
    rig.keeps_loop_one();
}

#[test]
fn a_stall_whose_first_pass_is_minimised_releases() {
    let mut rig = stalling_rig(Some(STALL), starting());
    rig.drawn_and_running();
    rig.logic_pass_after(SIXTEEN);
    rig.keeper().not_shown();
    rig.wait_turn();
    assert_eq!(rig.view().phase, Phase::Idle);
    assert_eq!(rig.starts(), 1);
}

#[test]
fn alive_passes_with_none_drawn_release_after_a_lease_of_them() {
    for stall_bound in [Some(STALL), None] {
        let mut rig = stalling_rig(stall_bound, starting());
        rig.drawn_and_running();
        for _ in 0..4 {
            rig.logic_pass_after(LOGIC_GAP);
        }
        rig.turns(1);
        assert_eq!(rig.view().phase, Phase::Running, "{stall_bound:?}");
        rig.logic_pass_after(LOGIC_GAP);
        rig.stopped();
        assert_eq!(rig.starts(), 1, "{stall_bound:?}");
    }
}

#[test]
fn a_released_alive_window_stays_released_across_a_stall() {
    let mut rig = stalling_rig(Some(STALL), starting());
    rig.drawn_and_running();
    for _ in 0..5 {
        rig.logic_pass_after(LOGIC_GAP);
    }
    rig.stopped();
    rig.logic_pass_after(SIXTEEN);
    rig.logic_pass_after(LOGIC_GAP);
    rig.stays_idle();
    rig.keeper().shown(rig.now());
    rig.running(2);
}

#[test]
fn a_release_by_the_stall_bound_stays_released_until_a_drawn_pass() {
    let mut rig = stalling_rig(Some(STALL), starting());
    rig.drawn_and_running();
    rig.advance(STALL + Duration::from_millis(1));
    rig.stopped();
    rig.alive(rig.now());
    rig.stays_idle();
    rig.logic_pass_after(LOGIC_GAP);
    rig.stays_idle();
    rig.keeper().shown(rig.now());
    rig.running(2);
}

#[test]
fn a_full_pass_logic_then_drawn_never_releases() {
    let mut rig = stalling_rig(Some(STALL), starting());
    rig.drawn_and_running();
    for _ in 0..6 {
        rig.logic_pass_after(LOGIC_GAP);
        rig.wait_turn();
        rig.keeper().shown(rig.now());
    }
    rig.keeps_loop_one();
}

/// A hidden window's passes show it to nothing: no loop is started while
/// it is hidden, and the failed start stands until a drawn pass brings the
/// demand back. That `alive` leaves the demand's epoch alone is pinned by
/// `alive_leaves_the_demand_epoch_alone` in `keeper.rs`.
#[test]
fn alive_never_shows_a_hidden_window() {
    let rig = stalling_rig(Some(STALL), failing_once());
    rig.full_pass();
    rig.wait(|view| view.start_error.is_some());
    rig.keeper().not_shown();
    rig.wait_turn();
    for _ in 0..6 {
        rig.logic_pass_after(LOGIC_GAP);
        rig.wait_turn();
    }
    assert_eq!(rig.starts(), 1, "a pass that drew nothing started a loop");
    assert!(rig.view().start_error.is_some());
    rig.full_pass();
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn with_no_stall_bound_alive_reports_change_nothing() {
    let mut rig = stalling_rig(None, starting());
    rig.drawn_and_running();
    // Under a stall bound this pass would keep the window shown.
    rig.logic_pass_after(PASS_LEASE + TICK);
    let _ = rig.keeper().take_preview();
    rig.stopped();
    assert_eq!(rig.starts(), 1);
}

/// Released by passes that drew nothing exactly a lease after the drawn
/// one, where the lease alone would still count the window as shown: the
/// drawn pass that follows starts the loop again.
#[test]
fn shown_and_look_agree_on_the_predicate() {
    let mut rig = stalling_rig(Some(STALL), starting());
    rig.drawn_and_running();
    rig.logic_pass_after(Duration::ZERO);
    rig.logic_pass_after(PASS_LEASE / 2);
    rig.logic_pass_after(PASS_LEASE / 2);
    rig.stopped();
    rig.keeper().shown(rig.now());
    rig.wait_turn();
    assert_eq!(rig.view().phase, Phase::Running);
    assert_eq!(rig.view().generation, 2);
}

// A healthy loop on an outdated camera choice that only the shown window
// keeps is replaced by one on the stored choice once nobody has read Garim
// Camera, by a known count, on every turn for
// `Timing::outdated_replace_after` (here `WAIT`). The clock stands still,
// so a wait begins at the clock as it stands on the first turn after the
// pick. `Rig::show` dates its pass an hour ahead, so the clock's moves here
// (well under an hour in all) never lapse the window's lease.

/// The bound the rule's tests inject.
const WAIT: Duration = Duration::from_secs(3);

/// The least step of the clock: `WAIT - STEP` is one step short of it.
const STEP: Duration = Duration::from_nanos(1);

/// A rig on a source that answers the count `count`, whose loops' session
/// reads `session`, starting as `attempts` says with the loops of `setups`,
/// with `WAIT` as the bound; not yet shown.
fn outdated_rig_with(
    attempts: Attempts,
    setups: Setups,
    count: ReaderCount,
    session: SessionState,
) -> Rig {
    reader_rig_with(
        attempts,
        setups,
        count,
        session,
        Faults {
            outdated_after: Some(WAIT),
            ..Faults::default()
        },
    )
}

/// Shows the window, waits for loop 1 to send, then picks camera "b" and
/// lets two turns see it: a wait whose conditions hold began at the clock
/// as it stands.
fn pick_under_the_shown_loop(rig: &mut Rig) {
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.choose(chosen("b"));
    rig.turns(2);
}

/// A shown rig whose source answers `count`, with loop 1 on the default
/// choice and "b" picked: outdated.
fn outdated(count: ReaderCount, session: SessionState) -> Rig {
    let mut rig = outdated_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        count,
        session,
    );
    pick_under_the_shown_loop(&mut rig);
    rig
}

/// Several turns, then: loop 1 still runs, and no camera was closed.
fn still_loop_one(rig: &Rig, why: &str) {
    rig.turns(3);
    let view = rig.view();
    assert_eq!(
        (rig.starts(), rig.closed(), view.generation, view.phase),
        (1, 0, 1, Phase::Running),
        "{why}"
    );
}

/// Waits for loop 2, then checks it is the replacement: one camera closed,
/// no failure recorded, the stored choice opened, nothing outdated.
fn replaced(rig: &Rig) {
    let view = rig.running(2);
    assert_eq!(rig.closed(), 1);
    assert_eq!(view.start_error, None, "the replacement recorded a failure");
    assert!(!view.camera_outdated);
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
}

/// Moves the clock well past the bound several times: no further start.
fn no_further_start(rig: &Rig, starts: usize) {
    for _ in 0..3 {
        rig.advance(PAST);
        rig.turns(3);
    }
    assert_eq!(rig.starts(), starts, "a further start");
}

/// The counted path (macOS). The session reads `NotStarted`, which the
/// window's copy of the count turns into unknown: the rule reads the
/// source's own count, or it would never act here.
#[test]
fn a_healthy_outdated_loop_only_the_window_keeps_is_replaced_after_the_bound() {
    let rig = outdated(ReaderCount::Known(0), SessionState::NotStarted);
    assert_eq!(
        rig.view().readers,
        ReaderCount::Unknown,
        "the window's copy"
    );
    rig.advance(WAIT - STEP);
    still_loop_one(&rig, "replaced before the bound");
    still_loop_one(&rig, "replaced before the bound");
    rig.advance(STEP);
    replaced(&rig);
    no_further_start(&rig, 2);
}

#[test]
fn an_unknown_reader_count_never_replaces_an_outdated_loop() {
    let rig = outdated(ReaderCount::Unknown, SessionState::Owner);
    for _ in 0..3 {
        rig.advance(PAST);
        still_loop_one(&rig, "an unknown count replaced the loop");
    }
}

#[test]
fn a_reader_keeps_an_outdated_loop() {
    let rig = outdated(ReaderCount::Known(1), SessionState::Owner);
    for _ in 0..3 {
        rig.advance(PAST);
        still_loop_one(&rig, "a reader's loop was replaced");
    }
}

#[test]
fn a_short_zero_then_a_reader_does_not_replace() {
    let rig = outdated(ReaderCount::Known(1), SessionState::Owner);
    for _ in 0..2 {
        rig.readers_now(ReaderCount::Known(0));
        rig.advance(WAIT - STEP);
        still_loop_one(&rig, "a short zero replaced the loop");
        rig.readers_now(ReaderCount::Known(1));
        still_loop_one(&rig, "a short zero replaced the loop");
    }
}

#[test]
fn an_unknown_turn_restarts_the_wait() {
    let rig = outdated(ReaderCount::Known(0), SessionState::Owner);
    rig.advance(WAIT - STEP);
    still_loop_one(&rig, "replaced before the bound");
    rig.readers_now(ReaderCount::Unknown);
    rig.readers_now(ReaderCount::Known(0));
    rig.advance(WAIT - STEP);
    still_loop_one(&rig, "an unknown turn did not restart the wait");
    rig.advance(STEP);
    replaced(&rig);
}

/// A regression test only: hiding the window stops a loop nobody keeps, so
/// the wait ends with that loop, and the window's return starts one on the
/// stored choice. It cannot tell a wait that hiding restarts from one that
/// nothing restarts (the wait belongs to the loop the hide stops), so it is
/// not among the tests that reject a wrong rule.
#[test]
fn hiding_the_window_restarts_the_wait() {
    let rig = outdated(ReaderCount::Known(0), SessionState::Owner);
    rig.advance(WAIT - STEP);
    still_loop_one(&rig, "replaced before the bound");
    rig.keeper().not_shown();
    rig.stopped();
    rig.show();
    let view = rig.running(2);
    assert!(!view.camera_outdated);
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
    no_further_start(&rig, 2);
}

/// Outdated, shown and nobody reading past the bound, but standing on a
/// capture error with no user's retry since the pick: left as before, a
/// camera that arrived is not forwarded, and nothing is replaced.
#[test]
fn a_standing_error_on_an_outdated_loop_is_left_as_before() {
    let mut rig = outdated(ReaderCount::Known(0), SessionState::Owner);
    break_with(&mut rig, NOT_FOUND);
    rig.retry(RetryCause::Device);
    for _ in 0..3 {
        rig.advance(PAST);
        still_loop_one(&rig, "a loop on a standing error was replaced");
    }
    assert_eq!(rig.reopens(), [], "an event reached an outdated choice");
}

#[test]
fn a_replacement_whose_start_fails_stands_as_a_failed_start() {
    let mut rig = outdated_rig_with(
        Arc::new(|k| match k {
            0 => Attempt::Start,
            _ => Attempt::Fail(NOT_FOUND),
        }),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(0),
        SessionState::Owner,
    );
    pick_under_the_shown_loop(&mut rig);
    rig.advance(WAIT);
    let view = rig.wait(|view| view.start_error.is_some());
    assert_eq!(view.start_error, Some(start_failed(NOT_FOUND)));
    assert!(!view.camera_outdated);
    assert_eq!((rig.starts(), rig.closed()), (2, 1));
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
    no_further_start(&rig, 2);
}

/// On a source with no count (Windows, Linux) the loop's signals answer.
/// A panicking count and an unknown one, each well past the bound, replace
/// nothing; in the same rig a known zero then does, which shows the rule
/// runs on this path.
#[test]
fn on_a_source_with_no_count_the_signals_known_zero_replaces_and_a_panic_does_not() {
    let count = Arc::new(Mutex::new(ReaderCount::Unknown));
    let panics = Arc::new(AtomicBool::new(true));
    let mut rig = rig_with_faults(Faults {
        readers: Some(Arc::clone(&count)),
        signals_readers_panic: Some(Arc::clone(&panics)),
        outdated_after: Some(WAIT),
        ..Faults::default()
    });
    pick_under_the_shown_loop(&mut rig);
    for _ in 0..3 {
        rig.advance(PAST);
        still_loop_one(&rig, "a panicking count replaced the loop");
    }
    panics.store(false, Ordering::SeqCst);
    for _ in 0..3 {
        rig.advance(PAST);
        still_loop_one(&rig, "an unknown count replaced the loop");
    }
    *count.lock().unwrap() = ReaderCount::Known(0);
    rig.wait(|view| view.readers == ReaderCount::Known(0));
    rig.turns(2);
    rig.advance(WAIT - STEP);
    still_loop_one(&rig, "replaced before the bound");
    rig.advance(STEP);
    replaced(&rig);
}

/// A regression test only: a reader that arrives while the replacement's
/// start runs keeps the new loop once the window hides.
#[test]
fn a_reader_that_arrives_during_the_replacements_start_keeps_the_new_loop() {
    let mut rig = outdated_rig_with(
        Arc::new(|k| match k {
            0 => Attempt::Start,
            _ => Attempt::HoldThenStart,
        }),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(0),
        SessionState::Owner,
    );
    pick_under_the_shown_loop(&mut rig);
    rig.advance(WAIT);
    rig.gate.wait_entered();
    *rig.faults.demand.as_ref().unwrap().lock().unwrap() = ReaderCount::Known(1);
    rig.gate.open();
    replaced(&rig);
    rig.keeper().not_shown();
    rig.turns(3);
    let view = rig.view();
    assert_eq!((view.phase, view.generation), (Phase::Running, 2));
    assert_eq!(rig.closed(), 1);
}

/// Hands-on row 7b, with the default bound: a reader keeps the loop with
/// the window hidden, the user picks another camera, opens the main screen,
/// and the reader leaves; five seconds later the loop is replaced.
#[test]
fn a_pick_under_a_reader_takes_effect_five_seconds_after_the_reader_left() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.choose(chosen("b"));
    rig.show();
    still_loop_one(&rig, "a pick replaced a reader's loop");
    rig.readers_now(ReaderCount::Known(0));
    rig.turns(2);
    rig.advance(Duration::from_secs(5) - STEP);
    still_loop_one(&rig, "replaced before five seconds");
    rig.advance(STEP);
    replaced(&rig);
}

#[test]
fn a_loop_on_the_stored_choice_is_never_replaced() {
    let mut rig = outdated_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(0),
        SessionState::Owner,
    );
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    for _ in 0..3 {
        rig.advance(PAST);
        still_loop_one(&rig, "a loop on the stored choice was replaced");
    }
}

/// Healthy and alone for one step short of the bound; a capture error then
/// stands for turns spanning past the bound; healthy again: the wait begins
/// again when the error clears.
#[test]
fn a_standing_error_during_the_wait_restarts_it() {
    let mut rig = outdated_rig_with(
        Arc::new(|_| Attempt::Start),
        // A short pause after the capture error, so the loop takes the next
        // frame soon after it and the error clears.
        Arc::new(|_| Setup {
            limits: Limits {
                capture_timeout: Duration::from_millis(50),
                output_limit: Duration::from_secs(60),
            },
            ..Setup::default()
        }),
        ReaderCount::Known(0),
        SessionState::Owner,
    );
    pick_under_the_shown_loop(&mut rig);
    rig.advance(WAIT - STEP);
    still_loop_one(&rig, "replaced before the bound");
    break_with(&mut rig, NOT_FOUND);
    rig.advance(WAIT);
    still_loop_one(&rig, "a loop on a standing error was replaced");
    rig.last_feed().deliver(1, 0);
    rig.wait(|view| {
        view.status
            .is_some_and(|status| status.capture_standing.is_none())
    });
    rig.turns(2);
    rig.advance(WAIT - STEP);
    still_loop_one(&rig, "the error's end did not restart the wait");
    rig.advance(STEP);
    replaced(&rig);
}

#[test]
fn picking_the_running_choice_again_restarts_the_wait() {
    let rig = outdated(ReaderCount::Known(0), SessionState::Owner);
    rig.advance(WAIT - STEP);
    still_loop_one(&rig, "replaced before the bound");
    rig.choose(CameraChoice::Automatic);
    rig.turns(2);
    rig.choose(chosen("b"));
    rig.turns(2);
    rig.advance(WAIT - STEP);
    still_loop_one(&rig, "picking the running choice did not restart the wait");
    rig.advance(STEP);
    replaced(&rig);
}

// The screen's lock (`Keeper::set_locked`): while locked the window never
// counts as shown, a reader starts nothing, and a loop a reader keeps runs
// on; after the unlock the window counts again only from its next drawn
// pass. The tests whose name says "both stall settings" run on a keeper
// without a stall bound and on one with Windows' bound.

impl Rig {
    fn lock(&self) {
        self.answers(|keeper| keeper.set_locked(true));
    }

    fn unlock(&self) {
        self.answers(|keeper| keeper.set_locked(false));
    }

    /// Turns the keeper took so far: it asks the source's `readers` once
    /// per turn.
    fn turns_taken(&self) -> u64 {
        self.asked.load(Ordering::SeqCst)
    }
}

const STALL_SETTINGS: [Option<Duration>; 2] = [None, Some(STALL)];

/// Loop 1 runs for the window alone, after a drawn pass on the rig's clock,
/// and a lock stops it.
fn locked_after_a_drawn_loop(stall_bound: Option<Duration>) -> Rig {
    let mut rig = stalling_rig(stall_bound, starting());
    rig.drawn_and_running();
    rig.lock();
    rig.stopped();
    rig
}

#[test]
fn a_lock_stops_a_loop_only_the_window_keeps_within_a_turn() {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.lock();
    rig.wait_turn();
    assert_eq!(rig.view().phase, Phase::Idle, "the lock kept the loop");
    assert_eq!(rig.closed(), 1);
    rig.turns(5);
    assert_eq!((rig.starts(), rig.view().phase), (1, Phase::Idle));
}

/// Both stall settings.
#[test]
fn drawn_passes_behind_a_lock_do_not_show_the_window() {
    for stall_bound in STALL_SETTINGS {
        let rig = locked_after_a_drawn_loop(stall_bound);
        for _ in 0..6 {
            rig.advance(LOGIC_GAP);
            rig.full_pass();
            rig.wait_turn();
        }
        rig.show();
        rig.turns(2);
        assert_eq!(rig.starts(), 1, "{stall_bound:?}");
        assert_eq!(rig.view().phase, Phase::Idle, "{stall_bound:?}");
    }
}

/// Both stall settings. Passes drawn behind the lock, one dated an hour
/// ahead, are not the window's return.
#[test]
fn an_unlock_shows_the_window_only_from_its_next_drawn_pass() {
    for stall_bound in STALL_SETTINGS {
        let rig = locked_after_a_drawn_loop(stall_bound);
        rig.full_pass();
        rig.show();
        rig.unlock();
        rig.turns(3);
        assert_eq!(
            rig.starts(),
            1,
            "an old pass showed the window: {stall_bound:?}"
        );
        rig.full_pass();
        rig.running(2);
    }
}

/// Both stall settings: the lock and the unlock land while a turn that saw
/// the window shown is held.
#[test]
fn a_lock_and_unlock_between_two_turns_needs_a_drawn_pass() {
    for stall_bound in STALL_SETTINGS {
        let gate = Gate::default();
        let mut rig = rig_with_faults(Faults {
            stall_bound,
            keeps_gate: Some(gate.clone()),
            ..Faults::default()
        });
        rig.full_pass();
        rig.running(1);
        rig.feed();
        gate.wait_entered();
        rig.lock();
        rig.unlock();
        gate.open();
        rig.stopped();
        rig.turns(2);
        assert_eq!(rig.starts(), 1, "{stall_bound:?}");
        rig.full_pass();
        rig.running(2);
    }
}

/// The counted path (macOS).
#[test]
fn a_lock_keeps_a_loop_a_reader_keeps() {
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.show();
    rig.running(1);
    rig.feed();
    rig.lock();
    rig.turns(3);
    let view = rig.view();
    assert_eq!((view.phase, view.generation), (Phase::Running, 1));
    assert_eq!(rig.closed(), 0);
    rig.readers_now(ReaderCount::Known(0));
    rig.stopped();
    assert_eq!(rig.closed(), 1);
    rig.readers_now(ReaderCount::Known(1));
    rig.advance(PAST);
    rig.turns(3);
    assert_eq!(
        rig.starts(),
        1,
        "a returning reader started a loop behind the lock"
    );
}

/// The path with no count (Windows, Linux): the loop's signals keep it.
#[test]
fn a_lock_keeps_a_loop_its_signals_keep() {
    let readers = Arc::new(Mutex::new(ReaderCount::Known(1)));
    let mut rig = rig_with_faults(Faults {
        readers: Some(Arc::clone(&readers)),
        ..Faults::default()
    });
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait(|view| view.readers == ReaderCount::Known(1));
    rig.lock();
    rig.turns(3);
    let view = rig.view();
    assert_eq!((view.phase, view.generation), (Phase::Running, 1));
    assert_eq!(rig.closed(), 0);
    *readers.lock().unwrap() = ReaderCount::Known(0);
    rig.stopped();
    assert_eq!(rig.closed(), 1);
}

/// A never-shown counted rig, locked, whose count then went from a known
/// zero to one, past the spacing.
fn a_reader_arrived_behind_a_lock() -> Rig {
    let rig = reader_rig(ReaderCount::Known(0));
    rig.turns(2);
    rig.lock();
    rig.readers_now(ReaderCount::Known(1));
    rig.advance(PAST);
    rig
}

#[test]
fn a_reader_arriving_behind_a_lock_starts_nothing() {
    let rig = a_reader_arrived_behind_a_lock();
    rig.turns(5);
    assert_eq!(rig.starts(), 0, "a reader started a loop behind the lock");
    assert_eq!(rig.view().phase, Phase::Idle);
}

#[test]
fn a_count_that_stands_at_the_unlock_starts_the_loop_for_the_reader() {
    let mut rig = a_reader_arrived_behind_a_lock();
    rig.turns(2);
    rig.unlock();
    rig.running(1);
    rig.feed();
    assert_eq!(rig.starts(), 1);
    // The start was a reader's: the next new demand waits for the spacing.
    rig.readers_now(ReaderCount::Known(0));
    rig.stopped();
    rig.readers_now(ReaderCount::Known(1));
    rig.turns(2);
    assert_eq!(
        rig.starts(),
        1,
        "the unlock's start was not spaced as a reader's"
    );
}

#[test]
fn a_lock_with_an_unknown_count_releases() {
    let mut rig = reader_rig(ReaderCount::Unknown);
    rig.show();
    rig.running(1);
    rig.feed();
    rig.lock();
    rig.stopped();
    assert_eq!(rig.closed(), 1);
    rig.turns(3);
    assert_eq!(rig.starts(), 1);
}

#[test]
fn an_unlock_rearms_a_failed_start_like_unminimising() {
    let rig = rig_attempting(failing_once());
    rig.show();
    rig.wait(|view| view.start_error.is_some());
    rig.lock();
    rig.turns(3);
    rig.unlock();
    rig.turns(2);
    assert_eq!(rig.starts(), 1, "started before a drawn pass");
    rig.show();
    rig.running(1);
    assert_eq!(rig.starts(), 2);
}

/// A loop that died by itself while the window was not shown: neither the
/// lock nor the unlock and the window's return re-arm it; the user does.
#[test]
fn an_unlock_does_not_rearm_a_loop_that_died_by_itself() {
    let rig = reader_loop_died_with(OUTPUT_FATAL, false);
    rig.advance(PAST);
    rig.lock();
    rig.turns(2);
    rig.unlock();
    rig.show();
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "the unlock restarted a dead loop");
    rig.retry(RetryCause::User);
    rig.running(2);
}

/// A failed start that stands with a reader's count, the window shown at
/// the lock: the lock ends the window's demand as hiding it does, so the
/// unlock starts it for the reader, without a drawn pass.
#[test]
fn an_unlock_rearms_a_failed_start_for_a_standing_count() {
    let rig = reader_rig_attempting(
        Arc::new(|k| match k {
            0 | 1 => Attempt::Fail(ABSENT),
            _ => Attempt::Start,
        }),
        ReaderCount::Known(1),
    );
    rig.wait(|view| view.start_error.is_some());
    // The window's return re-arms the reader's failed start: it fails again.
    rig.show();
    rig.wait(|_| rig.starts() == 2);
    rig.lock();
    rig.advance(PAST);
    rig.turns(3);
    assert_eq!(rig.starts(), 2, "started behind the lock");
    rig.unlock();
    rig.running(1);
    assert_eq!(rig.starts(), 3);
}

/// Both stall settings. Two locks are one (one stop, and the unlock and a
/// drawn pass start again); a second unlock is nothing (the loop the
/// window keeps runs on).
#[test]
fn set_locked_twice_is_once() {
    for stall_bound in STALL_SETTINGS {
        let mut rig = stalling_rig(stall_bound, starting());
        rig.drawn_and_running();
        rig.lock();
        rig.lock();
        rig.stopped();
        rig.unlock();
        rig.turns(2);
        assert_eq!(rig.starts(), 1, "{stall_bound:?}");
        rig.full_pass();
        rig.running(2);
        rig.unlock();
        rig.turns(3);
        let view = rig.view();
        assert_eq!(
            (view.phase, view.generation, rig.starts()),
            (Phase::Running, 2, 2),
            "a second unlock hid the window: {stall_bound:?}"
        );
    }
}

/// The lock watch's way in: a handle's lock stops a loop only the window
/// keeps within a turn, as [`Keeper::set_locked`] does, and its unlock
/// lets the next drawn pass start one again.
#[test]
fn a_lock_handle_sets_the_lock_as_the_keeper_does() {
    fn assert_shareable<T: Send + Sync + Clone>() {}
    assert_shareable::<LockHandle>();
    let mut rig = rig();
    let handle = rig.keeper().lock_handle();
    rig.show();
    rig.running(1);
    rig.feed();
    handle.set_locked(true);
    rig.wait_turn();
    assert_eq!(rig.view().phase, Phase::Idle, "the lock kept the loop");
    assert_eq!(rig.closed(), 1);
    handle.set_locked(false);
    rig.full_pass();
    rig.running(2);
}

/// A lock watch left running at quit holds a handle: the keeper's drop
/// still ends its thread, and a later report does not panic.
#[test]
fn dropping_the_keeper_with_a_lock_handle_alive_still_ends_its_loop() {
    let mut rig = rig();
    let handle = rig.keeper().lock_handle();
    drop(rig.keeper.take());
    rig.source_dropped
        .recv_timeout(GUARD)
        .expect("the keeper thread did not end");
    handle.set_locked(true);
    handle.set_locked(false);
}

#[test]
fn set_locked_false_without_a_lock_changes_nothing() {
    for stall_bound in STALL_SETTINGS {
        let mut rig = stalling_rig(stall_bound, starting());
        rig.drawn_and_running();
        rig.unlock();
        rig.keeps_loop_one();
    }
}

#[test]
fn the_outdated_replacement_waits_for_the_unlock() {
    let rig = outdated(ReaderCount::Known(0), SessionState::Owner);
    rig.lock();
    rig.stopped();
    assert_eq!(rig.closed(), 1);
    no_further_start(&rig, 1);
    rig.unlock();
    rig.turns(2);
    assert_eq!(rig.starts(), 1);
    rig.show();
    let view = rig.running(2);
    assert!(!view.camera_outdated);
    assert_eq!(rig.choices(), [CameraChoice::Automatic, chosen("b")]);
}

#[test]
fn a_lock_during_a_start_stops_the_loop_when_the_start_returns() {
    let mut rig = rig_attempting(Arc::new(|_| Attempt::HoldThenStart));
    rig.show();
    rig.gate.wait_entered();
    rig.lock();
    rig.gate.open();
    rig.feed();
    let view = rig.wait(|view| view.phase == Phase::Idle && view.generation == 1);
    assert_eq!(view.start_error, None, "the stop recorded a failure");
    assert_eq!(rig.closed(), 1);
    rig.turns(3);
    assert_eq!(rig.starts(), 1);
}

/// macOS, the window hidden: a reader's start already running at the lock
/// returns into it, and its reader keeps the loop.
#[test]
fn a_reader_start_in_progress_at_the_lock_is_kept_by_its_reader() {
    let mut rig =
        reader_rig_attempting(Arc::new(|_| Attempt::HoldThenStart), ReaderCount::Known(1));
    rig.gate.wait_entered();
    rig.lock();
    rig.gate.open();
    rig.running(1);
    rig.feed();
    rig.turns(3);
    let view = rig.view();
    assert_eq!((view.phase, view.generation), (Phase::Running, 1));
    assert_eq!(rig.closed(), 0);
}

#[test]
fn a_lock_with_the_window_hidden_and_nothing_running_steps_no_epoch() {
    let rig = reader_rig_attempting(failing_once(), ReaderCount::Known(1));
    rig.wait(|view| view.start_error.is_some());
    rig.advance(PAST);
    rig.lock();
    rig.turns(2);
    rig.unlock();
    rig.turns(3);
    assert_eq!(
        rig.starts(),
        1,
        "the lock re-armed the reader's failed start"
    );
}

#[test]
fn not_shown_during_a_lock_then_unlock_starts_only_at_a_drawn_pass() {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.lock();
    rig.stopped();
    not_shown_on_every_turn(&rig, 3);
    rig.unlock();
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "started before a drawn pass");
    rig.show();
    rig.running(2);
}

/// Each drawn pass behind the lock is followed by a wait for the keeper's
/// next turn: a pass that woke the keeper makes that turn at once, so the
/// turns would outrun the ticks; a pass that does not leaves the keeper to
/// its tick, at most one turn per [`TICK`].
#[test]
fn drawn_passes_behind_a_lock_do_not_wake_the_keeper() {
    let rig = locked_after_a_drawn_loop(None);
    rig.wait_turn();
    let (turns, began) = (rig.turns_taken(), Instant::now());
    for _ in 0..20 {
        let before = rig.turns_taken();
        rig.full_pass();
        rig.keeper()
            .wait_for_view(|_| rig.turns_taken() > before, LOOKS)
            .expect("the keeper took no turn");
    }
    let taken = rig.turns_taken() - turns;
    let ticks = (began.elapsed().as_nanos() / TICK.as_nanos()) as u64;
    assert!(
        taken <= ticks + 1,
        "{taken} turns in {ticks} ticks: the passes woke the keeper"
    );
}

/// A loop a reader keeps that dies behind the lock is a loop that died
/// while the window was not shown: the unlock and the window's return
/// leave it to the user's retry, on the counted path and on the path with
/// no count.
#[test]
fn a_reader_kept_loop_that_dies_behind_a_lock_waits_for_the_users_retry() {
    let counted = Faults {
        demand: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
        session: Some(Arc::new(Mutex::new(SessionState::Owner))),
        ..Faults::default()
    };
    for faults in [counted, signals_reader()] {
        let mut rig = dying_loops_rig(faults);
        rig.show();
        rig.running(1);
        rig.feed();
        rig.wait_sent(1);
        rig.wait(|view| view.readers == ReaderCount::Known(1));
        rig.lock();
        rig.turns(2);
        assert_eq!(
            rig.view().phase,
            Phase::Running,
            "the reader did not keep it"
        );
        rig.last_feed().deliver(1, 1000);
        rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
        rig.unlock();
        rig.show();
        rig.turns(3);
        assert_eq!(rig.starts(), 1, "the unlock restarted a dead loop");
        rig.retry(RetryCause::User);
        rig.running(2);
    }
}

/// Shows the window, lets a reader keep loop 1, locks, and lets the loop
/// die behind the lock.
fn died_behind_a_lock(faults: Faults) -> Rig {
    let mut rig = dying_loops_rig(faults);
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.wait(|view| view.readers == ReaderCount::Known(1));
    rig.lock();
    rig.turns(2);
    rig.last_feed().deliver(1, 1000);
    rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    rig
}

/// The counted path: passes drawn behind the lock, each followed by the
/// window's `not_shown`, end no demand (the lock ended it), so the loop
/// that died there still waits for the user after the unlock.
#[test]
fn not_shown_after_a_pass_drawn_behind_a_lock_rearms_nothing() {
    let rig = died_behind_a_lock(Faults {
        demand: Some(Arc::new(Mutex::new(ReaderCount::Known(1)))),
        session: Some(Arc::new(Mutex::new(SessionState::Owner))),
        ..Faults::default()
    });
    for _ in 0..3 {
        rig.full_pass();
        rig.keeper().not_shown();
        rig.wait_turn();
    }
    rig.unlock();
    rig.full_pass();
    rig.turns(3);
    assert_eq!(
        rig.starts(),
        1,
        "a not_shown behind the lock re-armed a dead loop"
    );
    rig.retry(RetryCause::User);
    rig.running(2);
}

/// The path with no count: every `not_shown` ends a demand there, behind a
/// lock as anywhere, so a window that goes on calling it re-arms the loop
/// that died behind the lock, as it re-arms one that died unseen today.
#[test]
fn not_shown_behind_a_lock_rearms_a_dead_loop_on_a_source_with_no_count() {
    let rig = died_behind_a_lock(signals_reader());
    not_shown_on_every_turn(&rig, 3);
    rig.unlock();
    rig.turns(2);
    assert_eq!(rig.starts(), 1, "started before a drawn pass");
    rig.full_pass();
    rig.running(2);
}

/// The app's own switch is not the lock's: off before the lock, still off
/// after the unlock.
#[test]
fn reader_starts_switched_off_before_a_lock_stay_off_after_the_unlock() {
    let rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(0),
        SessionState::Owner,
        Faults {
            reader_starts_off: true,
            ..Faults::default()
        },
    );
    rig.turns(2);
    rig.lock();
    rig.readers_now(ReaderCount::Known(1));
    rig.advance(PAST);
    rig.unlock();
    rig.turns(3);
    assert_eq!(rig.starts(), 0, "the unlock turned reader starts on");
    rig.keeper().allow_reader_starts(true);
    rig.running(1);
}

// The reader's wait (ADR-0012, rule 3's amendment): with the window not
// shown, a loop a reader was keeping is stopped on the first turn at least
// `GONE` after the last turn a reader was known while the count reads a
// known zero, or `UNKNOWN` while it reads unknown. The bounds are injected
// here; the systems' values are pinned in `platform`. The clock stands
// still unless a test advances it, so "the last turn a reader was known" is
// the clock as it stood then.

/// The wait's bound for a known zero, as these tests inject it.
const GONE: Duration = Duration::from_secs(2);
/// The wait's bound for an unknown count, as these tests inject it.
const UNKNOWN: Duration = Duration::from_secs(6);
const SECOND: Duration = Duration::from_secs(1);

/// `faults` with the wait's two bounds.
fn waiting(faults: Faults) -> Faults {
    Faults {
        reader_gone_after: GONE,
        reader_unknown_after: UNKNOWN,
        ..faults
    }
}

/// A never-shown rig with the wait's bounds whose source answers `count`
/// and whose loops' session reads `session`.
fn waiting_rig_with(count: ReaderCount, session: SessionState, faults: Faults) -> Rig {
    reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        count,
        session,
        waiting(faults),
    )
}

/// Loop 1 started for a reader with the window not shown and fed; then the
/// count turned to `count` and one turn read it.
fn a_reader_left(count: ReaderCount) -> Rig {
    let mut rig = waiting_rig_with(
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults::default(),
    );
    rig.running(1);
    rig.feed();
    rig.turns(2);
    rig.readers_now(count);
    rig
}

/// Loop 1 was stopped with no failure recorded, and its camera closed.
fn stopped_plainly(rig: &Rig) {
    let view = rig.wait(|view| view.phase == Phase::Idle);
    assert_eq!(view.start_error, None, "a plain stop recorded a failure");
    assert_eq!((rig.closed(), rig.starts()), (1, 1));
}

/// The row the window's table gives `view` with no picture drawn, as it
/// stands while the window is not shown.
fn row_of(view: &LoopView) -> garim_app::view_model::Row {
    use garim_app::window::pass::{facts, shown_liveness};
    let facts = facts(view, shown_liveness(view, Duration::ZERO), None, false);
    garim_app::view_model::window_view(&facts, false).row
}

#[test]
fn a_known_zero_stops_a_readers_loop_on_the_first_turn_at_the_zero_bound() {
    let rig = a_reader_left(ReaderCount::Known(0));
    still_loop_one(&rig, "stopped on the zero turn");
    rig.advance(GONE - STEP);
    still_loop_one(&rig, "stopped before the bound");
    rig.advance(STEP);
    stopped_plainly(&rig);
}

#[test]
fn an_unknown_count_stops_a_readers_loop_on_the_first_turn_at_the_unknown_bound() {
    let rig = a_reader_left(ReaderCount::Unknown);
    rig.advance(GONE);
    still_loop_one(&rig, "an unknown count was given the zero's bound");
    rig.advance(UNKNOWN - GONE - STEP);
    still_loop_one(&rig, "stopped before the bound");
    rig.advance(STEP);
    stopped_plainly(&rig);
}

#[test]
fn a_reader_returning_within_the_zero_bound_keeps_its_loop_and_its_wait_starts_again() {
    let rig = a_reader_left(ReaderCount::Known(0));
    rig.advance(GONE - STEP);
    rig.readers_now(ReaderCount::Known(1));
    still_loop_one(&rig, "a returning reader lost its loop");
    rig.readers_now(ReaderCount::Known(0));
    rig.advance(GONE - STEP);
    still_loop_one(&rig, "the wait was counted from the first departure");
    rig.advance(STEP);
    stopped_plainly(&rig);
}

/// A zero for nearly the bound, one unknown turn past it, then a zero: the
/// unknown turn knew no reader, so the zero turn after it is past the bound.
#[test]
fn an_unknown_turn_inside_a_zero_does_not_restart_the_wait() {
    let rig = a_reader_left(ReaderCount::Known(0));
    rig.advance(GONE - Duration::from_millis(100));
    still_loop_one(&rig, "stopped before the bound");
    rig.advance(Duration::from_millis(200));
    rig.readers_now(ReaderCount::Unknown);
    still_loop_one(
        &rig,
        "an unknown turn within its own bound stopped the loop",
    );
    rig.readers_now(ReaderCount::Known(0));
    stopped_plainly(&rig);
}

#[test]
fn an_unknown_count_for_three_seconds_then_a_zero_stops_on_that_zero_turn() {
    let rig = a_reader_left(ReaderCount::Unknown);
    rig.advance(3 * SECOND);
    still_loop_one(&rig, "stopped before the unknown bound");
    rig.readers_now(ReaderCount::Known(0));
    stopped_plainly(&rig);
}

/// A reader's start held at the gate while the count turns unknown and the
/// clock moves `waited`: the wait counts from the start's return.
fn a_readers_start_that_returned_to_an_unknown_count(waited: Duration) -> Rig {
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::HoldThenStart),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        SessionState::Owner,
        waiting(Faults::default()),
    );
    rig.gate.wait_entered();
    *rig.faults.demand.as_ref().unwrap().lock().unwrap() = ReaderCount::Unknown;
    rig.advance(waited);
    rig.gate.open();
    rig.running(1);
    rig.feed();
    rig
}

#[test]
fn a_readers_start_whose_first_turn_reads_unknown_keeps_its_loop() {
    let rig = a_readers_start_that_returned_to_an_unknown_count(Duration::ZERO);
    still_loop_one(&rig, "the reader's own start was not waited for");
    rig.advance(UNKNOWN);
    stopped_plainly(&rig);
}

#[test]
fn a_readers_start_that_took_longer_than_the_unknown_bound_still_gets_its_wait() {
    let rig = a_readers_start_that_returned_to_an_unknown_count(UNKNOWN + SECOND);
    still_loop_one(&rig, "the wait counted from before the start");
    rig.advance(UNKNOWN - STEP);
    still_loop_one(&rig, "stopped before the bound");
    rig.advance(STEP);
    stopped_plainly(&rig);
}

/// Both counts: no reader was ever known for the loop the window started.
#[test]
fn a_loop_the_window_started_stops_on_the_hiding_turn_when_no_reader_was_known() {
    for count in [ReaderCount::Known(0), ReaderCount::Unknown] {
        let mut rig = waiting_rig_with(count, SessionState::Owner, Faults::default());
        rig.show();
        rig.running(1);
        rig.feed();
        rig.turns(2);
        rig.keeper().not_shown();
        rig.wait_turn();
        assert_eq!(rig.view().phase, Phase::Idle, "{count:?}");
        assert_eq!(rig.closed(), 1, "{count:?}");
    }
}

/// The reader leaves while the window is shown; the window hides a second
/// later: the wait counts from the reader's last known turn.
#[test]
fn a_reader_that_left_before_the_window_hid_is_waited_for_from_its_last_known_turn() {
    let mut rig = waiting_rig_with(
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults::default(),
    );
    rig.show();
    rig.running(1);
    rig.feed();
    rig.turns(2);
    rig.readers_now(ReaderCount::Known(0));
    rig.advance(SECOND);
    rig.keeper().not_shown();
    still_loop_one(
        &rig,
        "the hiding stopped a loop its reader left a second before",
    );
    rig.advance(GONE - SECOND - STEP);
    still_loop_one(&rig, "stopped before the bound");
    rig.advance(STEP);
    stopped_plainly(&rig);
}

#[test]
fn a_count_known_for_ten_seconds_then_unknown_is_waited_for_from_the_last_known_turn() {
    let mut rig = waiting_rig_with(
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults::default(),
    );
    rig.running(1);
    rig.feed();
    rig.advance(10 * SECOND);
    rig.turns(2);
    rig.readers_now(ReaderCount::Unknown);
    rig.advance(UNKNOWN - STEP);
    still_loop_one(&rig, "the wait counted from the start");
    rig.advance(STEP);
    stopped_plainly(&rig);
}

/// A loop standing on "not found" that only the wait keeps: a camera that
/// arrives reaches it only once a reader is known again.
#[test]
fn a_loop_only_the_wait_keeps_gets_no_reopen_until_a_reader_is_known_again() {
    let mut rig = waiting_rig_with(
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults::default(),
    );
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.last_feed().fail(NOT_FOUND);
    rig.wait(|view| {
        view.status
            .is_some_and(|status| status.capture_standing.is_some())
    });
    rig.readers_now(ReaderCount::Known(0));
    rig.retry(RetryCause::Device);
    still_loop_one(&rig, "the wait ended at the device event");
    assert!(rig.reopens().is_empty(), "the wait reopened the camera");
    rig.readers_now(ReaderCount::Known(1));
    rig.turns(2);
    assert_eq!(rig.reopens(), [RetryCause::Device]);
}

/// The loop stops feeding; its allowance runs out during a short zero,
/// which the wait bridges; the reader's return then finds it stalled.
#[test]
fn a_stalled_loop_through_a_short_zero_is_released_and_not_restarted_by_that_reader() {
    let mut rig = waiting_rig_with(
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults {
            spacing: Some(Duration::ZERO),
            ..Faults::default()
        },
    );
    rig.running(1);
    rig.feed();
    rig.advance(30 * SECOND);
    rig.turns(2);
    rig.session_now(SessionState::NotFeeding);
    rig.advance(START_ALLOWANCE - Duration::from_millis(100));
    rig.turns(2);
    rig.readers_now(ReaderCount::Known(0));
    rig.advance(Duration::from_millis(200));
    still_loop_one(&rig, "the short zero stopped the loop");
    rig.readers_now(ReaderCount::Known(1));
    assert_eq!(rig.released().start_error, Some(ended_by_itself(NOT_FED)));
    rig.turns(5);
    assert_eq!(rig.starts(), 1, "the returning reader restarted the loop");
}

/// The path with no count (Windows, Linux): loop 1, started for the shown
/// window, is kept by its signals' known reader after the window hid. The
/// cell is the signals' count; the flag makes their `readers` panic.
fn signals_kept() -> (Rig, Arc<Mutex<ReaderCount>>, Arc<AtomicBool>) {
    let readers = Arc::new(Mutex::new(ReaderCount::Known(1)));
    let panics = Arc::new(AtomicBool::new(false));
    let mut rig = rig_with_faults(waiting(Faults {
        readers: Some(Arc::clone(&readers)),
        signals_readers_panic: Some(Arc::clone(&panics)),
        ..Faults::default()
    }));
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait(|view| view.readers == ReaderCount::Known(1));
    rig.keeper().not_shown();
    still_loop_one(&rig, "the signals' reader did not keep the loop");
    (rig, readers, panics)
}

#[test]
fn on_the_path_with_no_count_a_known_zero_is_waited_for_the_zero_bound() {
    let (rig, readers, _) = signals_kept();
    *readers.lock().unwrap() = ReaderCount::Known(0);
    still_loop_one(&rig, "stopped on the zero turn");
    rig.advance(GONE - STEP);
    still_loop_one(&rig, "stopped before the bound");
    rig.advance(STEP);
    stopped_plainly(&rig);
}

/// An unknown count, and signals that panic.
#[test]
fn on_the_path_with_no_count_an_unknown_count_or_a_panic_is_waited_for_the_unknown_bound() {
    for panic in [false, true] {
        let (rig, readers, panics) = signals_kept();
        if panic {
            panics.store(true, Ordering::SeqCst);
        } else {
            *readers.lock().unwrap() = ReaderCount::Unknown;
        }
        rig.advance(GONE);
        still_loop_one(&rig, &format!("given the zero's bound, panic: {panic}"));
        rig.advance(UNKNOWN - GONE - STEP);
        still_loop_one(&rig, &format!("stopped before the bound, panic: {panic}"));
        rig.advance(STEP);
        stopped_plainly(&rig);
    }
}

/// Signals that never knew a reader (a session not feeding from the start).
#[test]
fn on_the_path_with_no_count_a_loop_no_reader_was_known_for_is_not_waited_for() {
    let mut rig = rig_with_faults(waiting(Faults {
        readers: Some(Arc::new(Mutex::new(ReaderCount::Unknown))),
        ..Faults::default()
    }));
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.keeper().not_shown();
    rig.wait_turn();
    assert_eq!(
        rig.view().phase,
        Phase::Idle,
        "a loop no reader kept waited"
    );
    assert_eq!(rig.closed(), 1);
}

/// Both paths: once the bound stopped the loop, neither a zero nor an
/// unknown count starts one.
#[test]
fn after_a_stop_by_the_bound_a_zero_or_an_unknown_count_starts_nothing() {
    let rig = a_reader_left(ReaderCount::Known(0));
    rig.advance(GONE);
    stopped_plainly(&rig);
    for count in [ReaderCount::Unknown, ReaderCount::Known(0)] {
        rig.advance(PAST);
        rig.readers_now(count);
        rig.turns(2);
        assert_eq!(rig.starts(), 1, "{count:?}");
    }
    let (rig, readers, _) = signals_kept();
    *readers.lock().unwrap() = ReaderCount::Known(0);
    rig.advance(GONE);
    stopped_plainly(&rig);
    for count in [ReaderCount::Unknown, ReaderCount::Known(0)] {
        *readers.lock().unwrap() = count;
        rig.advance(PAST);
        rig.turns(3);
        assert_eq!(rig.starts(), 1, "{count:?}");
    }
}

/// `a_pick_under_a_reader_takes_effect_five_seconds_after_the_reader_left`
/// with the wait's bounds: the shown window's replacement counts from the
/// reader's departure, not from the end of a wait.
#[test]
fn the_reader_wait_does_not_delay_a_shown_windows_replacement() {
    let mut rig = waiting_rig_with(
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults {
            outdated_after: Some(WAIT),
            ..Faults::default()
        },
    );
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.choose(chosen("b"));
    rig.show();
    still_loop_one(&rig, "a pick replaced a reader's loop");
    rig.readers_now(ReaderCount::Known(0));
    rig.turns(2);
    rig.advance(WAIT - STEP);
    still_loop_one(&rig, "replaced before the bound");
    rig.advance(STEP);
    replaced(&rig);
}

/// During the wait the loop runs, the window's copy of the count says what
/// the count reads, and the preview's copies stay ended.
#[test]
fn the_view_during_the_wait_shows_the_count_as_it_is_and_no_copies() {
    for count in [ReaderCount::Known(0), ReaderCount::Unknown] {
        let mut rig = waiting_rig_with(
            ReaderCount::Known(1),
            SessionState::Owner,
            Faults::default(),
        );
        rig.running(1);
        let (_, mut reader) = rig.keeper().take_preview().unwrap();
        reader.want(true);
        rig.feed();
        rig.wait_sent(1);
        rig.readers_now(count);
        rig.wait_turn();
        let observer = rig.last_feed().observer();
        rig.last_feed().deliver(1, 0);
        observer.wait_for(2, GUARD).unwrap();
        rig.wait_turn();
        let view = rig.view();
        assert_eq!((view.phase, view.readers), (Phase::Running, count));
        assert!(view.reader_lately, "{count:?}");
        assert!(reader.take().is_none(), "a picture was copied for nobody");
    }
}

#[test]
fn quit_during_the_wait_stops_the_loop_on_the_quit_turn() {
    let mut rig = a_reader_left(ReaderCount::Known(0));
    still_loop_one(&rig, "stopped on the zero turn");
    drop(rig.keeper.take());
    rig.wait_closed(GUARD);
    rig.source_dropped.recv_timeout(GUARD).unwrap();
    assert_eq!(rig.closed(), 1);
}

/// The window is shown while a reader reads; the reader leaves at the
/// clock's start and the screen locks a second later.
#[test]
fn a_lock_just_after_a_reader_left_waits_the_patience_bound() {
    for (count, bound) in [
        (ReaderCount::Known(0), GONE),
        (ReaderCount::Unknown, UNKNOWN),
    ] {
        let mut rig = waiting_rig_with(
            ReaderCount::Known(1),
            SessionState::Owner,
            Faults::default(),
        );
        rig.show();
        rig.running(1);
        rig.feed();
        rig.turns(2);
        rig.readers_now(count);
        rig.advance(SECOND);
        rig.lock();
        still_loop_one(&rig, &format!("the lock ended the wait: {count:?}"));
        rig.advance(bound - SECOND - STEP);
        still_loop_one(&rig, &format!("stopped before the bound: {count:?}"));
        rig.advance(STEP);
        stopped_plainly(&rig);
    }
}

#[test]
fn a_reader_returning_within_the_bound_behind_a_lock_keeps_its_loop() {
    let rig = a_reader_left(ReaderCount::Known(0));
    rig.lock();
    rig.advance(GONE - STEP);
    rig.readers_now(ReaderCount::Known(1));
    rig.advance(PAST);
    still_loop_one(&rig, "the returning reader lost its loop behind the lock");
}

/// An unlock with no drawn pass after it does not show the window: the
/// wait goes on and ends at its bound.
#[test]
fn an_unlock_during_a_wait_ends_it_at_the_bound() {
    let rig = a_reader_left(ReaderCount::Known(0));
    rig.lock();
    rig.advance(SECOND);
    rig.unlock();
    still_loop_one(&rig, "the unlock ended the wait");
    rig.advance(GONE - SECOND - STEP);
    still_loop_one(&rig, "stopped before the bound");
    rig.advance(STEP);
    stopped_plainly(&rig);
    rig.turns(3);
    assert_eq!(rig.starts(), 1);
}

/// Another host took the frames' name: the count stays known for a moment,
/// then reads unknown, and the unknown's bound applies.
#[test]
fn a_loop_that_lost_the_frames_name_is_stopped_by_the_unknown_bound() {
    let mut rig = waiting_rig_with(
        ReaderCount::Known(1),
        SessionState::NotOwner,
        Faults::default(),
    );
    rig.running(1);
    rig.feed();
    rig.turns(2);
    rig.readers_now(ReaderCount::Unknown);
    rig.advance(GONE);
    still_loop_one(&rig, "stopped at the zero's bound");
    rig.advance(UNKNOWN - GONE - STEP);
    still_loop_one(&rig, "stopped before the bound");
    rig.advance(STEP);
    stopped_plainly(&rig);
}

/// The counted path: what the view says, turn by turn, from the reader's
/// departure to the stop.
#[test]
fn reader_lately_holds_from_the_readers_departure_to_the_bound() {
    for (count, bound) in [
        (ReaderCount::Known(0), GONE),
        (ReaderCount::Unknown, UNKNOWN),
    ] {
        let rig = a_reader_left(count);
        let view = rig.view();
        assert_eq!(view.readers, count);
        assert!(view.reader_lately, "not from the first view: {count:?}");
        rig.advance(bound - STEP);
        assert!(
            rig.view().reader_lately,
            "ended before the bound: {count:?}"
        );
        rig.advance(STEP);
        assert!(
            !rig.view().reader_lately,
            "lasted past the bound: {count:?}"
        );
        stopped_plainly(&rig);
        assert!(!rig.view().reader_lately, "after the stop: {count:?}");
    }
}

#[test]
fn reader_lately_is_false_with_the_window_shown_and_with_zero_bounds() {
    let rig = a_reader_left(ReaderCount::Known(0));
    assert!(rig.view().reader_lately);
    rig.show();
    rig.wait_turn();
    let view = rig.view();
    assert_eq!(
        (view.phase, view.readers),
        (Phase::Running, ReaderCount::Known(0))
    );
    assert!(!view.reader_lately, "said with the window shown");
    let mut rig = reader_rig(ReaderCount::Known(1));
    rig.running(1);
    rig.feed();
    *rig.faults.demand.as_ref().unwrap().lock().unwrap() = ReaderCount::Unknown;
    for _ in 0..3 {
        assert!(!rig.view().reader_lately, "said with zero bounds");
        rig.wait_turn();
    }
    stopped_plainly(&rig);
}

/// The path with no count: the view reads the signals' count live, before
/// the keeper's turn has seen it.
#[test]
fn reader_lately_on_the_path_with_no_count_holds_from_the_first_view_to_the_bound() {
    let (rig, readers, _) = signals_kept();
    *readers.lock().unwrap() = ReaderCount::Known(0);
    let view = rig.view();
    assert_eq!(view.readers, ReaderCount::Known(0));
    assert!(view.reader_lately, "not from the first view");
    rig.advance(GONE - STEP);
    assert!(rig.view().reader_lately, "ended before the bound");
    rig.advance(STEP);
    assert!(!rig.view().reader_lately, "lasted past the bound");
    stopped_plainly(&rig);
    assert!(!rig.view().reader_lately, "after the stop");
}

/// Views from the moment the count stops saying a reader to one step
/// before the bound: the loop runs and the tray, built from the same facts
/// with the window not shown, never reads "resting".
fn no_resting_view_until_the_bound(rig: &Rig, bound: Duration) {
    use garim_app::window::pass::{facts, shown_liveness};
    // A failure names the window's row too.
    let no_resting_tray = || {
        let view = rig.view();
        assert_eq!(view.phase, Phase::Running, "{view:?}");
        let facts = facts(&view, shown_liveness(&view, Duration::ZERO), None, false);
        let tray = garim_app::view_model::tray::tray_view(&facts, false, None);
        let row = row_of(&view);
        let resting = "state-badge-resting";
        assert_ne!(tray.sentence.id(), resting, "{row:?} {view:?}");
    };
    for _ in 0..3 {
        no_resting_tray();
        rig.wait_turn();
    }
    rig.advance(bound - STEP);
    for _ in 0..3 {
        no_resting_tray();
        rig.wait_turn();
    }
}

/// Both paths, both counts; the counted path's count is changed with no
/// turn after it, so the first view may still carry the reader.
#[test]
fn no_view_between_the_readers_last_turn_and_the_bound_reads_resting() {
    for (count, bound) in [
        (ReaderCount::Known(0), GONE),
        (ReaderCount::Unknown, UNKNOWN),
    ] {
        let mut rig = waiting_rig_with(
            ReaderCount::Known(1),
            SessionState::Owner,
            Faults::default(),
        );
        rig.running(1);
        rig.feed();
        rig.wait_sent(1);
        rig.turns(2);
        *rig.faults.demand.as_ref().unwrap().lock().unwrap() = count;
        no_resting_view_until_the_bound(&rig, bound);
        let (rig, readers, _) = signals_kept();
        *readers.lock().unwrap() = count;
        no_resting_view_until_the_bound(&rig, bound);
    }
}

/// The window's copy of a raw zero from a loop that feeds nothing reads
/// unknown, so the view waits for the unknown's bound where the turn waits
/// for the zero's: the turn's stop comes first, and no row before it
/// reads "resting".
#[test]
fn a_not_feeding_loop_through_a_short_zero_reads_no_resting_row_before_its_stop() {
    let mut rig = waiting_rig_with(
        ReaderCount::Known(1),
        SessionState::NotFeeding,
        Faults::default(),
    );
    rig.running(1);
    rig.feed();
    rig.turns(2);
    *rig.faults.demand.as_ref().unwrap().lock().unwrap() = ReaderCount::Known(0);
    no_resting_view_until_the_bound(&rig, GONE);
    rig.advance(STEP);
    stopped_plainly(&rig);
}

/// The loop dies (its output thread ends) while only the wait keeps it:
/// it is recorded as ended by itself, the reader's return does not
/// restart it, and the view no longer says a reader is waited for.
#[test]
fn a_loop_that_ends_by_itself_during_a_wait_is_not_restarted_and_reads_not_lately() {
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup {
            clock_panics_at: Some(1000),
            ..Setup::default()
        }),
        ReaderCount::Known(1),
        SessionState::Owner,
        waiting(Faults {
            spacing: Some(Duration::ZERO),
            ..Faults::default()
        }),
    );
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.turns(2);
    rig.readers_now(ReaderCount::Known(0));
    assert!(rig.view().reader_lately, "the wait did not begin");
    rig.last_feed().deliver(1, 1000);
    let view = rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    assert!(view.start_error.is_some_and(|error| error.ended_by_itself));
    assert!(!view.reader_lately, "a dead loop read as waited for");
    rig.readers_now(ReaderCount::Known(1));
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "the reader's return restarted a dead loop");
    assert!(!rig.view().reader_lately);
}

/// The reader is known again on the very turn the bound is reached: that
/// turn reads a reader, so the loop is kept.
#[test]
fn a_reader_known_again_exactly_at_the_bound_keeps_its_loop() {
    let rig = a_reader_left(ReaderCount::Known(0));
    *rig.faults.demand.as_ref().unwrap().lock().unwrap() = ReaderCount::Known(1);
    rig.advance(GONE);
    still_loop_one(&rig, "the reader's return at the bound lost its loop");
}

/// While a reader's start runs (phase `Starting`), the view says no wait:
/// there is no running loop to wait for, and the stamp of a loop stopped
/// before is gone.
#[test]
fn reader_lately_is_false_while_a_readers_start_is_under_way() {
    let mut rig = reader_rig_with(
        Arc::new(|k| {
            if k == 0 {
                Attempt::Start
            } else {
                Attempt::HoldThenStart
            }
        }),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        SessionState::Owner,
        waiting(Faults {
            spacing: Some(Duration::ZERO),
            ..Faults::default()
        }),
    );
    rig.running(1);
    rig.feed();
    rig.readers_now(ReaderCount::Known(0));
    rig.advance(GONE);
    rig.wait(|view| view.phase == Phase::Idle);
    // Not `readers_now`: the turn that starts is held at the gate.
    *rig.faults.demand.as_ref().unwrap().lock().unwrap() = ReaderCount::Known(1);
    rig.gate.wait_entered();
    for count in [ReaderCount::Known(0), ReaderCount::Unknown] {
        *rig.faults.demand.as_ref().unwrap().lock().unwrap() = count;
        let view = rig.view();
        assert_eq!(view.phase, Phase::Starting, "{count:?}");
        assert!(!view.reader_lately, "{count:?}");
    }
    rig.gate.open();
    rig.running(2);
}

// The detector given up: a loop whose detector failed on 30 frames in a
// row is stopped by the keeper and recorded as a loop that ended by itself
// with the detector's error, once a reader took the neutral frame or, with
// nothing taken, a second after the keeper first saw it.

/// What the view says of a loop stopped because its detector was given up.
const STOPPED_ON_DETECTOR: StartError = ended_by_itself(DETECT_RETRY);

/// The last loop's virtual camera driver, once it was made.
type DriverSlot = Arc<Mutex<Option<FakeDriver>>>;

/// A loop whose detector finds face A on frames up to `found` and fails
/// every later run; its virtual camera's driver is scripted by `driver` as
/// it is made, then kept in `slot`.
fn failing_detector(found: u32, slot: &DriverSlot, driver: fn(&FakeDriver)) -> Setup {
    let slot = Arc::clone(slot);
    Setup {
        detect: script(move |n| {
            if n <= found {
                one(face_a())
            } else {
                Step::Fail(DETECT_RETRY)
            }
        }),
        camera: Box::new(move |camera: &mut FakeCamera| {
            let made = camera.driver();
            driver(&made);
            *slot.lock().unwrap() = Some(made);
        }),
        ..Setup::default()
    }
}

/// Setups of [`failing_detector`] for every loop, and the slot.
fn failing_detectors(found: u32, driver: fn(&FakeDriver)) -> (Setups, DriverSlot) {
    let slot = DriverSlot::default();
    let kept = Arc::clone(&slot);
    let setups: Setups = Arc::new(move |_| failing_detector(found, &kept, driver));
    (setups, slot)
}

/// A shown rig whose loops' detectors fail every run and whose frames are
/// taken.
fn gone_rig() -> Rig {
    let (setups, _) = failing_detectors(0, |_| {});
    let rig = rig_of(setups);
    rig.show();
    rig
}

/// A never-shown rig with a reader (`Known(1)`) whose loops' detectors fail
/// every run, whose signals report `session`, and whose virtual camera
/// takes no frame.
fn gone_reader_rig(session: SessionState) -> Rig {
    let (setups, _) = failing_detectors(0, |driver| driver.set_room(false));
    reader_rig_with(
        Arc::new(|_| Attempt::Start),
        setups,
        ReaderCount::Known(1),
        session,
        Faults::default(),
    )
}

impl Rig {
    /// Takes the feed of loop `generation` once it runs, and waits until
    /// its first frame (the neutral start-up frame) reached the transport.
    fn begin(&mut self, generation: u64) {
        self.running(generation);
        self.feed();
        self.wait(|view| {
            view.status
                .is_some_and(|status| status.composed_frames >= 1)
        });
    }

    /// Delivers each of `frames` to the last loop, 100 ms apart by capture,
    /// each once the frame before it reached the transport, so none is
    /// dropped at the capture's one-frame pool.
    fn compose_each(&mut self, frames: std::ops::RangeInclusive<u32>) {
        for n in frames {
            let composed = self
                .view()
                .status
                .map_or(0, |status| status.composed_frames);
            self.last_feed().deliver(n, 100 * u64::from(n));
            self.wait(|view| {
                view.status
                    .is_some_and(|status| status.composed_frames > composed)
            });
        }
    }

    /// Delivers the 30 failing frames that give the last loop's detector
    /// up (frames 1 to 30), the last without waiting for it.
    fn give_up(&mut self) {
        self.compose_each(1..=29);
        self.last_feed().deliver(30, 3_000);
    }

    /// Waits until the last loop's status says its detector was given up,
    /// then for a turn that began after it: the keeper has seen it.
    fn gone_seen(&self) {
        self.wait(|view| {
            view.status
                .is_some_and(|status| status.detector_gone.is_some())
        });
        self.wait_turn();
    }

    /// Waits for the stop with a record, then for a turn after it (a record
    /// rewritten within a turn is read as the turn left it).
    fn stopped_with_record(&self) -> Option<StartError> {
        self.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
        self.wait_turn();
        self.view().start_error
    }

    /// Starts loop `generation`, gives its detector up and waits for the
    /// stop the keeper makes of it.
    fn stopped_on_detector(&mut self, generation: u64) {
        self.begin(generation);
        self.give_up();
        assert_eq!(self.stopped_with_record(), Some(STOPPED_ON_DETECTOR));
    }
}

#[test]
fn a_loop_whose_detector_is_gone_is_stopped_once_neutral_is_published() {
    let mut rig = gone_rig();
    rig.stopped_on_detector(1);
    assert_eq!(rig.view().phase, Phase::Idle);
    assert_eq!(rig.closed(), 1);
    assert!(rig.capture_closed());
}

#[test]
fn a_loop_whose_detector_is_gone_runs_on_until_neutral_or_the_bound() {
    // Frames 1 and 2 find face A and are taken; then the camera takes
    // nothing, so the last frame a reader took stays covered.
    let (setups, driver) = failing_detectors(2, |_| {});
    let mut rig = rig_of(setups);
    rig.show();
    rig.begin(1);
    rig.compose_each(1..=2);
    rig.wait(|view| {
        view.status
            .is_some_and(|status| status.published == Some(PolicyOutput::Covered))
    });
    driver.lock().unwrap().as_ref().unwrap().set_room(false);
    rig.compose_each(3..=32);
    rig.gone_seen();
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running, "stopped before the bound");
    // The bound is one second from the turn that first saw it; the
    // keeper's clock has stood still since.
    rig.advance(Duration::from_millis(999));
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running, "stopped before the bound");
    rig.advance(Duration::from_millis(1));
    assert_eq!(rig.stopped_with_record(), Some(STOPPED_ON_DETECTOR));
    assert_eq!(rig.closed(), 1);
}

#[test]
fn the_detectors_error_is_recorded_even_with_an_output_error_standing() {
    // Frames 1 to 28 fail and are taken (the neutral frame); the driver
    // then goes, so frame 29's send fails and its error stands when frame
    // 30 gives the detector up.
    let (setups, driver) = failing_detectors(0, |_| {});
    let mut rig = rig_of(setups);
    rig.show();
    rig.begin(1);
    rig.compose_each(1..=28);
    driver.lock().unwrap().as_ref().unwrap().set_present(false);
    rig.compose_each(29..=29);
    let status = rig.view().status.unwrap();
    assert!(status.output.is_some(), "premise: an output error stands");
    assert_eq!(status.published, Some(PolicyOutput::Neutral));
    rig.last_feed().deliver(30, 3_000);
    assert_eq!(rig.stopped_with_record(), Some(STOPPED_ON_DETECTOR));
}

#[test]
fn a_loop_that_ended_by_itself_with_the_detector_gone_keeps_the_detectors_reason() {
    // The driver is gone from the start: nothing is taken, every send
    // fails, so the keeper waits for the bound; then the output thread
    // ends (its clock panics on frame 31's age) with its own error.
    let slot = DriverSlot::default();
    let setup_slot = Arc::clone(&slot);
    let mut rig = rig_of(Arc::new(move |_| Setup {
        clock_panics_at: Some(100_000),
        ..failing_detector(0, &setup_slot, |driver| driver.set_present(false))
    }));
    rig.show();
    rig.begin(1);
    rig.give_up();
    rig.gone_seen();
    let status = rig.view().status.unwrap();
    assert!(status.output.is_some(), "premise: an output error stands");
    assert_eq!(rig.view().phase, Phase::Running);
    rig.last_feed().deliver(31, 100_000);
    assert_eq!(rig.stopped_with_record(), Some(STOPPED_ON_DETECTOR));
}

#[test]
fn a_reader_does_not_restart_a_loop_stopped_on_its_detector() {
    let (setups, _) = failing_detectors(0, |_| {});
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        setups,
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults::default(),
    );
    rig.stopped_on_detector(1);
    rig.turns(3);
    rig.readers_now(ReaderCount::Known(0));
    rig.readers_now(ReaderCount::Known(1));
    rig.advance(PAST);
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "a reader restarted it");
    assert_eq!(rig.view().phase, Phase::Idle);
}

#[test]
fn try_again_after_a_detector_stop_makes_exactly_one_start() {
    let mut rig = gone_rig();
    rig.stopped_on_detector(1);
    rig.retry(RetryCause::User);
    rig.stopped_on_detector(2);
    rig.turns(5);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn the_windows_return_after_a_detector_stop_starts_once() {
    let mut rig = gone_rig();
    rig.stopped_on_detector(1);
    rig.keeper().not_shown();
    rig.wait_turn();
    rig.show();
    rig.stopped_on_detector(2);
    rig.turns(5);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn lock_and_unlock_with_the_window_shown_starts_once() {
    let mut rig = gone_rig();
    rig.stopped_on_detector(1);
    rig.lock();
    rig.wait_turn();
    rig.unlock();
    // The window counts again from its next drawn pass.
    rig.show();
    rig.stopped_on_detector(2);
    rig.turns(5);
    assert_eq!(rig.starts(), 2);
}

#[test]
fn no_start_follows_a_detector_stop_without_a_rearm() {
    let mut rig = gone_rig();
    rig.stopped_on_detector(1);
    rig.turns(5);
    rig.retry(RetryCause::Device);
    rig.turns(3);
    rig.retry(RetryCause::Permission);
    rig.turns(3);
    rig.keeper().not_shown();
    rig.wait_turn();
    rig.lock();
    rig.wait_turn();
    rig.unlock();
    rig.turns(3);
    assert_eq!(rig.starts(), 1);
    assert_eq!(rig.view().phase, Phase::Idle);
}

#[test]
fn a_detector_stop_and_a_stall_in_the_same_turn_end_by_itself() {
    // Nothing is taken, so the detector's stop waits for its bound; the
    // clock then jumps past it and past the start allowance at once.
    let mut rig = gone_reader_rig(SessionState::NotFeeding);
    rig.begin(1);
    rig.give_up();
    rig.gone_seen();
    assert_eq!(rig.view().phase, Phase::Running);
    rig.advance(PAST);
    assert_eq!(rig.stopped_with_record(), Some(STOPPED_ON_DETECTOR));
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "a reader restarted it");
}

#[test]
fn a_detector_stop_that_meets_a_release_is_recorded_as_the_detectors() {
    // The detector is first seen gone 9.5 s after the start: 0.6 s later
    // the start allowance is over (a release) and the detector's bound is
    // not.
    let mut rig = gone_reader_rig(SessionState::NotFeeding);
    rig.begin(1);
    rig.advance(Duration::from_millis(9_500));
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running, "released too early");
    rig.give_up();
    rig.gone_seen();
    rig.advance(Duration::from_millis(600));
    assert_eq!(rig.stopped_with_record(), Some(STOPPED_ON_DETECTOR));
    rig.turns(3);
    assert_eq!(rig.starts(), 1, "a reader restarted it");
}

#[test]
fn a_detector_that_recovers_before_the_bound_keeps_its_loop() {
    // 29 failures in a row, then a detector that finds face A.
    let mut rig = rig_of(Arc::new(|_| Setup {
        detect: script(|n| {
            if n <= 29 {
                Step::Fail(DETECT_RETRY)
            } else {
                one(face_a())
            }
        }),
        ..Setup::default()
    }));
    rig.show();
    rig.begin(1);
    rig.compose_each(1..=40);
    rig.turns(3);
    let view = rig.view();
    assert_eq!((view.phase, view.generation), (Phase::Running, 1));
    assert_eq!(view.start_error, None);
    let status = view.status.unwrap();
    assert_eq!(status.detector_gone, None);
    assert_eq!(status.published, Some(PolicyOutput::Covered));
    assert_eq!(rig.closed(), 0);
    assert!(!rig.capture_closed());
}

/// What a panic in the detector's run is counted as (no error comes with a
/// panic): stage `Detect`, recovery `Fatal`.
const DETECT_PANICKED: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Fatal,
};

#[test]
fn a_detector_that_panics_every_run_is_stopped_like_one_that_fails() {
    let mut rig = rig_of(Arc::new(|_| Setup {
        detect: script(|_| Step::Panic),
        ..Setup::default()
    }));
    rig.show();
    rig.begin(1);
    // A panicking frame hands nothing over; its pool slot is free once its
    // detector was dropped (`alive` back to 0), which comes after the frame.
    let detector = Arc::clone(&rig.last_feed().detector);
    for n in 1..=30u32 {
        rig.last_feed().deliver(n, 100 * u64::from(n));
        rig.wait(|_| detector.builds() == u64::from(n) && detector.alive() == 0);
    }
    // The next frame carries the status the 30th panic left.
    rig.last_feed().deliver(31, 3_100);
    assert_eq!(
        rig.stopped_with_record(),
        Some(ended_by_itself(DETECT_PANICKED))
    );
    assert_eq!(rig.closed(), 1);
    assert!(rig.capture_closed());
}

/// The outdated choice's replacement (`Timing::outdated_replace_after`,
/// `WAIT`) of a loop whose detector is gone but whose stop is not yet due
/// (nothing taken, and less than its second since the keeper saw it):
/// the loop is stopped as any replacement is, with no record, and one new
/// loop starts with a new detector. When that one gives up too, its own
/// stop records the detector, so the window's sentence is not lost. A
/// user's retry does not replace a running loop that stands on no capture
/// error (`meet_retries` uses the press up), so it has no such path.
#[test]
fn an_outdated_choice_replaces_a_loop_whose_detector_is_gone_with_one_new_loop_and_no_record() {
    let (setups, _) = failing_detectors(0, |driver| driver.set_room(false));
    let mut rig = outdated_rig_with(
        Arc::new(|_| Attempt::Start),
        setups,
        ReaderCount::Known(0),
        SessionState::NotStarted,
    );
    rig.show();
    rig.begin(1);
    rig.choose(chosen("b"));
    rig.turns(2);
    // The wait began at the clock as it stands; the detector is seen gone
    // half a second before its end.
    rig.advance(WAIT - Duration::from_millis(500));
    rig.turns(2);
    assert_eq!(rig.view().phase, Phase::Running, "replaced too early");
    rig.give_up();
    rig.gone_seen();
    assert_eq!(rig.view().generation, 1);
    rig.advance(Duration::from_millis(500));
    replaced(&rig);
    assert_eq!(rig.starts(), 2);
    rig.begin(2);
    let status = rig.view().status.unwrap();
    assert_eq!(status.detector_gone, None, "the new loop's detector");
    assert_eq!(
        rig.last_feed().detector.builds(),
        0,
        "premise: a new detector"
    );
    // The new loop gives up too: its own stop records the detector.
    rig.give_up();
    rig.gone_seen();
    rig.advance(Duration::from_secs(1));
    assert_eq!(rig.stopped_with_record(), Some(STOPPED_ON_DETECTOR));
    rig.turns(3);
    assert_eq!(rig.starts(), 2);
}

// The gate of the window's settings (`Timing::needs_shown`): what a running
// loop is given while the window does not count as shown. These tests never
// call `show` (its pass is dated an hour ahead): every pass is dated on the
// rig's clock with `full_pass` and `logic_pass_after`. The source answers
// no reader count, and each loop's signals count one reader, so a loop runs
// on while the window is not shown, kept by its signals. The detector finds
// nothing and never holds, so after the grace period every frame is
// `FaceNotFound` under the face-lost setting the loop holds: the policy of
// the next frame sent says which setting reached the loop.

/// What a frame is sent under once the loop holds the strong blur.
const BLURRED: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);

/// How far apart in capture time the gate tests' frames are: past the
/// grace period, so every frame after the first is `FaceNotFound`.
const FRAME_GAP_MS: u64 = 600;

/// A rig for the gate, its keeper spawned with `initial`, on `faults` with
/// the source answering no count and the loops' signals counting one
/// reader (unless `faults.readers` gives a cell of its own).
fn gate_rig(initial: Settings, faults: Faults) -> Rig {
    gate_rig_with(starting(), Arc::new(|_| finding_nothing()), initial, faults)
}

/// A setup whose detector finds nothing and never holds.
fn finding_nothing() -> Setup {
    Setup {
        detect: script(|_| NOTHING),
        ..Setup::default()
    }
}

/// [`gate_rig`] with the source's `attempts` and `setups`.
fn gate_rig_with(attempts: Attempts, setups: Setups, initial: Settings, faults: Faults) -> Rig {
    let readers = faults
        .readers
        .clone()
        .unwrap_or_else(|| Arc::new(Mutex::new(ReaderCount::Known(1))));
    rig_faulty(
        attempts,
        setups,
        initial,
        Faults {
            readers: Some(readers),
            ..faults
        },
    )
}

impl Rig {
    /// Delivers the current loop's next frame, [`FRAME_GAP_MS`] of capture
    /// time after the one before (the first at 0), waits for its send and
    /// returns the policy it was sent under. The loop must have sent its
    /// start's neutral frame.
    fn next_frame_policy(&mut self) -> PolicyOutput {
        let observer = self.last_feed().observer();
        self.next_policy_on(&observer)
    }

    /// [`Rig::next_frame_policy`] read through `observer`, the last loop's
    /// virtual camera's, for a loop the keeper has not published yet.
    fn next_policy_on(&mut self, observer: &SentObserver) -> PolicyOutput {
        let sent = observer.sent();
        assert!(sent >= 1, "the loop has not sent its start's frame");
        let n = u32::try_from(sent).unwrap();
        self.last_feed().deliver(n, FRAME_GAP_MS * (sent - 1));
        observer.wait_for(sent + 1, GUARD).unwrap();
        observer.record(sent).unwrap().policy
    }

    /// Loop `generation` runs and has sent its start's frame and one frame
    /// past the grace period's start, so the next frame is `FaceNotFound`.
    fn gated_loop_runs(&mut self, generation: u64) {
        self.running(generation);
        self.feed();
        self.wait_sent(1);
        self.next_frame_policy();
    }

    /// A drawn pass, then loop 1 runs past its first frame.
    fn begin_gated(&mut self) {
        self.full_pass();
        self.gated_loop_runs(1);
    }
}

/// The rig's premise: the next frame's policy names the face-lost setting
/// the loop holds, so a test can see "show as is" become the strong blur.
#[test]
fn the_gate_rig_tells_show_as_is_from_strong_blur() {
    for (face_lost, expected) in [
        (FaceLostSetting::ShowAsIs, AS_IS),
        (FaceLostSetting::StrongBlur, BLURRED),
    ] {
        let mut rig = gate_rig(settings(face_lost), Faults::default());
        rig.begin_gated();
        assert_eq!(rig.next_frame_policy(), expected, "{face_lost:?}");
        assert_eq!(rig.next_frame_policy(), expected, "{face_lost:?}");
    }
}

/// Windows' switches without the covering one: "show as is" only.
const AS_IS_SWITCH: NeedsShown = NeedsShown {
    as_is: true,
    covering_off: false,
};

/// The covering switch alone.
const COVERING_SWITCH: NeedsShown = NeedsShown {
    as_is: false,
    covering_off: true,
};

const NOT_COVERING: PolicyOutput = PolicyOutput::NotCovering;

/// A gate rig under "show as is" with the "show as is" switch on and a
/// gate in the source's listing, so a test can hold the keeper's thread.
fn as_is_gate(faults: Faults) -> Rig {
    gate_rig(
        settings(FaceLostSetting::ShowAsIs),
        Faults {
            needs_shown: AS_IS_SWITCH,
            listing_hold: Some(Gate::default()),
            ..faults
        },
    )
}

/// The default settings with covering off.
fn covering_off() -> Settings {
    Settings {
        covering: garim_core::Covering::Off,
        ..settings(FaceLostSetting::StrongBlur)
    }
}

/// A count cell for the source's `readers` (`Faults::demand`).
fn count(readers: u32) -> Option<Arc<Mutex<ReaderCount>>> {
    Some(Arc::new(Mutex::new(ReaderCount::Known(readers))))
}

impl Rig {
    /// Holds the keeper's thread inside a listing of the cameras (the
    /// rig's `listing_hold`), so no turn runs until the rig drops: what a
    /// frame shows after a call of the window's was written by that call.
    /// Once per rig: the gate stays open once opened.
    fn hold_keeper(&self) {
        self.keeper().list_cameras();
        self.faults
            .listing_hold
            .as_ref()
            .expect("a rig with a listing gate")
            .wait_entered();
    }
}

#[test]
fn a_signals_kept_loop_gets_the_default_when_the_window_says_it_is_not_shown() {
    let mut rig = as_is_gate(Faults::default());
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), AS_IS, "premise");
    rig.keeper().not_shown();
    rig.wait_turn();
    assert_eq!(
        rig.view().phase,
        Phase::Running,
        "premise: the signals keep it"
    );
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

#[test]
fn a_signals_kept_loop_gets_the_default_when_the_session_locks() {
    let mut rig = as_is_gate(Faults::default());
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), AS_IS, "premise");
    rig.hold_keeper();
    rig.keeper().set_locked(true);
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

/// A listing on Windows can take about 20 s; the call itself closes the
/// gate meanwhile.
#[test]
fn the_gate_closes_in_the_call_while_the_keeper_is_listing_cameras() {
    let mut rig = as_is_gate(Faults::default());
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), AS_IS, "premise");
    rig.hold_keeper();
    rig.keeper().not_shown();
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

/// The window's own order: entering Settings asks for the list
/// (`set_screen`), then Settings' first pass begins and reports the window
/// not shown.
#[test]
fn opening_settings_then_the_first_pass_of_settings_gates_while_the_list_is_being_made() {
    let mut rig = as_is_gate(Faults::default());
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), AS_IS, "premise");
    rig.hold_keeper();
    rig.alive(rig.now());
    rig.keeper().not_shown();
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

#[test]
fn a_drawn_pass_opens_the_gate_in_that_call() {
    let mut rig = as_is_gate(Faults::default());
    rig.begin_gated();
    rig.keeper().not_shown();
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), BLURRED, "premise");
    rig.hold_keeper();
    rig.full_pass();
    assert_eq!(rig.next_frame_policy(), AS_IS);
}

/// An unlock forgets the window's passes: only the next drawn pass opens
/// the gate again.
#[test]
fn an_unlock_keeps_the_gate_closed_until_the_next_drawn_pass() {
    let mut rig = as_is_gate(Faults::default());
    rig.begin_gated();
    rig.keeper().set_locked(true);
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), BLURRED, "premise");
    rig.keeper().set_locked(false);
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), BLURRED);
    rig.hold_keeper();
    rig.full_pass();
    assert_eq!(rig.next_frame_policy(), AS_IS);
}

/// No pass at all and no call: inside the stall bound the window still
/// counts as shown (a reading of the lease alone would gate at once); past
/// it, the next turn gates.
#[test]
fn a_stall_bound_lapse_with_no_call_gates_the_loop_on_the_next_turn() {
    let mut rig = as_is_gate(Faults {
        stall_bound: Some(STALL),
        ..Faults::default()
    });
    rig.begin_gated();
    rig.advance(SIXTEEN);
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), AS_IS, "inside the bound");
    rig.advance(STALL - SIXTEEN + Duration::from_millis(1));
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

/// Passes that draw nothing for a lease release the window (the stall
/// rule); no call says so, and the next turn gates.
#[test]
fn a_lease_lapse_with_logic_passes_gates_the_loop() {
    let mut rig = as_is_gate(Faults {
        stall_bound: Some(STALL),
        ..Faults::default()
    });
    rig.begin_gated();
    for _ in 0..4 {
        rig.logic_pass_after(LOGIC_GAP);
    }
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), AS_IS, "premise: within the lease");
    rig.logic_pass_after(LOGIC_GAP);
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

/// The window changes the user's settings while the gate is closed: the
/// loop gets the new render settings (its cover is built again for them)
/// and still the strong blur.
#[test]
fn settings_changed_by_the_window_while_the_gate_is_closed_stay_gated() {
    let mut rig = as_is_gate(Faults::default());
    rig.begin_gated();
    rig.keeper().not_shown();
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), BLURRED, "premise");
    let builds = rig.last_feed().cover.builds();
    rig.hold_keeper();
    rig.keeper().set_settings(Settings {
        render: render(OTHER_COLOUR),
        ..settings(FaceLostSetting::ShowAsIs)
    });
    assert_eq!(rig.next_frame_policy(), BLURRED);
    assert!(
        rig.last_feed().cover.builds() > builds,
        "the new render settings did not reach the loop"
    );
}

/// A reader starts a loop while the window was never shown: the start
/// itself is given the default.
#[test]
fn a_loop_started_while_the_window_is_not_shown_gets_the_default_from_its_start() {
    let mut rig = as_is_gate(Faults {
        demand: count(1),
        ..Faults::default()
    });
    rig.gated_loop_runs(1);
    let given = rig.starts.lock().unwrap()[0];
    assert_eq!(given.face_lost, FaceLostSetting::StrongBlur);
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

/// The source's count keeps the loop once the window goes (the loop's own
/// signals may not have a count yet when the start returns); no reader
/// starts one.
fn slow_start_rig(needs_shown: NeedsShown, faults: Faults) -> Rig {
    gate_rig_with(
        Arc::new(|k| {
            if k == 0 {
                Attempt::HoldThenStart
            } else {
                Attempt::Start
            }
        }),
        Arc::new(|_| finding_nothing()),
        settings(FaceLostSetting::ShowAsIs),
        Faults {
            needs_shown,
            demand: count(1),
            reader_starts_off: true,
            ..faults
        },
    )
}

#[test]
fn a_window_gone_during_a_slow_start_gates_the_first_frame() {
    let mut rig = slow_start_rig(AS_IS_SWITCH, Faults::default());
    rig.full_pass();
    rig.gate.wait_entered();
    rig.keeper().not_shown();
    rig.gate.open();
    rig.gated_loop_runs(1);
    assert_eq!(
        rig.starts.lock().unwrap()[0].face_lost,
        FaceLostSetting::ShowAsIs,
        "premise: the start was given the user's value"
    );
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

/// A regression test: today's path for a change made inside a start.
#[test]
fn settings_changed_during_a_slow_start_reach_the_loop_when_it_returns() {
    let mut rig = slow_start_rig(NeedsShown::default(), Faults::default());
    rig.full_pass();
    rig.gate.wait_entered();
    rig.keeper()
        .set_settings(settings(FaceLostSetting::StrongBlur));
    rig.gate.open();
    rig.gated_loop_runs(1);
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

/// The loop is published only after the access state is read, so the test
/// holds that read and reads the frames through the virtual camera's own
/// observer, which the camera's script hands out once it is made.
#[test]
fn a_window_gone_during_a_start_is_gated_before_the_access_state_is_read() {
    let (observers, made) = mpsc::channel::<SentObserver>();
    let access = Gate::default();
    let mut rig = gate_rig_with(
        Arc::new(|k| {
            if k == 0 {
                Attempt::HoldThenStart
            } else {
                Attempt::Start
            }
        }),
        Arc::new(move |_| {
            let observers = observers.clone();
            Setup {
                camera: Box::new(move |camera: &mut FakeCamera| {
                    let _ = observers.send(camera.observer());
                }),
                ..finding_nothing()
            }
        }),
        settings(FaceLostSetting::ShowAsIs),
        Faults {
            needs_shown: AS_IS_SWITCH,
            demand: count(1),
            reader_starts_off: true,
            access_hold: Some(access.clone()),
            ..Faults::default()
        },
    );
    rig.full_pass();
    rig.gate.wait_entered();
    rig.keeper().not_shown();
    rig.gate.open();
    access.wait_entered();
    rig.feed();
    let observer = made.recv_timeout(GUARD).expect("the camera was not made");
    observer.wait_for(1, GUARD).unwrap();
    rig.next_policy_on(&observer);
    assert_eq!(rig.next_policy_on(&observer), BLURRED);
    let view = rig.answers(Keeper::view);
    assert_eq!(view.phase, Phase::Starting, "premise: the access is held");
}

/// A start that failed while the window was shown, given "show as is",
/// leaves no record for the next start, made for a reader while the
/// window is not shown: that start's settings are the default. Runs on a
/// source that answers a count (a known zero, then one), with reader starts
/// allowed (the rig's default) and their spacing zero, so a reader carries
/// the second start while the window is not shown.
#[test]
fn a_failed_start_while_shown_does_not_leave_its_value_for_a_start_made_while_not_shown() {
    let rig = gate_rig_with(
        Arc::new(|k| {
            if k == 0 {
                Attempt::Fail(ABSENT)
            } else {
                Attempt::Start
            }
        }),
        Arc::new(|_| finding_nothing()),
        settings(FaceLostSetting::ShowAsIs),
        Faults {
            needs_shown: AS_IS_SWITCH,
            demand: count(0),
            spacing: Some(Duration::ZERO),
            ..Faults::default()
        },
    );
    rig.full_pass();
    rig.wait(|view| view.start_error == Some(start_failed(ABSENT)));
    rig.keeper().not_shown();
    rig.readers_now(ReaderCount::Known(1));
    rig.running(1);
    let starts = rig.starts.lock().unwrap().clone();
    assert_eq!(starts[0].face_lost, FaceLostSetting::ShowAsIs, "premise");
    assert_eq!(starts[1].face_lost, FaceLostSetting::StrongBlur);
}

#[test]
fn a_drawn_pass_behind_the_lock_keeps_the_gate_closed() {
    let mut rig = as_is_gate(Faults::default());
    rig.begin_gated();
    rig.keeper().set_locked(true);
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), BLURRED, "premise");
    rig.hold_keeper();
    rig.full_pass();
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

/// macOS and Linux: no switch, so the loop gets the user's setting whether
/// the window is shown, not shown or locked.
#[test]
fn without_the_switch_the_loop_gets_show_as_is_throughout() {
    let mut rig = gate_rig(settings(FaceLostSetting::ShowAsIs), Faults::default());
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), AS_IS);
    rig.keeper().not_shown();
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), AS_IS);
    rig.keeper().set_locked(true);
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), AS_IS);
}

/// A loop the source's count keeps is gated as one its signals keep.
#[test]
fn a_counted_reader_kept_loop_is_gated_alike() {
    let mut rig = as_is_gate(Faults {
        demand: count(1),
        reader_starts_off: true,
        ..Faults::default()
    });
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), AS_IS, "premise");
    rig.hold_keeper();
    rig.keeper().not_shown();
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

#[test]
fn under_the_covering_switch_covering_off_becomes_on_while_not_shown_and_off_again_when_shown() {
    let mut rig = gate_rig(
        covering_off(),
        Faults {
            needs_shown: COVERING_SWITCH,
            listing_hold: Some(Gate::default()),
            ..Faults::default()
        },
    );
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), NOT_COVERING, "premise");
    rig.hold_keeper();
    rig.keeper().not_shown();
    assert_eq!(rig.next_frame_policy(), BLURRED);
    rig.full_pass();
    assert_eq!(rig.next_frame_policy(), NOT_COVERING);
}

/// Windows' value, both switches on, with the user's covering off AND
/// "show as is": while not shown the loop holds covering on and the strong
/// blur; a drawn pass gives it the user's settings again. After the drawn
/// pass the frame shows only that covering is off again: the face-lost
/// value is not visible under covering off (the "show as is" tests show
/// its return).
#[test]
fn under_both_switches_covering_off_and_show_as_is_become_covering_on_and_strong_blur_while_not_shown()
 {
    let mut rig = gate_rig(
        Settings {
            covering: garim_core::Covering::Off,
            ..settings(FaceLostSetting::ShowAsIs)
        },
        Faults {
            needs_shown: NeedsShown {
                as_is: true,
                covering_off: true,
            },
            listing_hold: Some(Gate::default()),
            ..Faults::default()
        },
    );
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), NOT_COVERING, "premise");
    rig.hold_keeper();
    rig.keeper().not_shown();
    assert_eq!(rig.next_frame_policy(), BLURRED);
    rig.full_pass();
    assert_eq!(rig.next_frame_policy(), NOT_COVERING);
}

#[test]
fn with_only_the_as_is_switch_covering_off_is_left_alone() {
    let mut rig = gate_rig(
        covering_off(),
        Faults {
            needs_shown: AS_IS_SWITCH,
            listing_hold: Some(Gate::default()),
            ..Faults::default()
        },
    );
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), NOT_COVERING, "premise");
    rig.hold_keeper();
    rig.keeper().not_shown();
    assert_eq!(rig.next_frame_policy(), NOT_COVERING);
}

// The tray's word (`Keeper::set_tray_present`): while the tray's icon is not
// there, a loop holds the default under the switches, also while the window
// is shown.

/// The call itself hands the default over: the keeper's thread is held.
#[test]
fn a_shown_loop_gets_the_default_when_the_tray_is_lost() {
    let mut rig = as_is_gate(Faults::default());
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), AS_IS, "premise");
    rig.hold_keeper();
    rig.keeper().set_tray_present(false);
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

#[test]
fn covering_off_becomes_on_when_the_tray_is_lost() {
    let mut rig = gate_rig(
        covering_off(),
        Faults {
            needs_shown: COVERING_SWITCH,
            listing_hold: Some(Gate::default()),
            ..Faults::default()
        },
    );
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), NOT_COVERING, "premise");
    rig.hold_keeper();
    rig.keeper().set_tray_present(false);
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

#[test]
fn the_users_settings_return_when_the_tray_is_back_and_the_window_is_shown() {
    let mut rig = as_is_gate(Faults::default());
    rig.begin_gated();
    rig.keeper().set_tray_present(false);
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), BLURRED, "premise");
    rig.hold_keeper();
    rig.keeper().set_tray_present(true);
    assert_eq!(rig.next_frame_policy(), AS_IS);
}

/// The tray's return does not open the gate for a window that is not
/// shown; the next drawn pass does.
#[test]
fn a_tray_back_while_the_window_is_not_shown_keeps_the_gate_closed() {
    let mut rig = as_is_gate(Faults::default());
    rig.begin_gated();
    rig.keeper().set_tray_present(false);
    rig.keeper().not_shown();
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), BLURRED, "premise");
    rig.hold_keeper();
    rig.keeper().set_tray_present(true);
    assert_eq!(rig.next_frame_policy(), BLURRED);
    rig.full_pass();
    assert_eq!(rig.next_frame_policy(), AS_IS);
}

/// The keeper starts with no word of the tray: a start made before the
/// window's first word is given the default.
#[test]
fn a_loop_started_before_the_first_hand_over_gets_the_default() {
    let mut rig = as_is_gate(Faults {
        tray_lost: true,
        ..Faults::default()
    });
    rig.begin_gated();
    let given = rig.starts.lock().unwrap()[0];
    assert_eq!(given.face_lost, FaceLostSetting::StrongBlur);
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

#[test]
fn a_tray_lost_during_a_slow_start_gates_the_first_frame() {
    let mut rig = slow_start_rig(AS_IS_SWITCH, Faults::default());
    rig.full_pass();
    rig.gate.wait_entered();
    rig.keeper().set_tray_present(false);
    rig.gate.open();
    rig.gated_loop_runs(1);
    assert_eq!(
        rig.starts.lock().unwrap()[0].face_lost,
        FaceLostSetting::ShowAsIs,
        "premise: the start was given the user's value"
    );
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

/// The tray decides what the loop is handed, not whether the window wants
/// it: with no reader keeping the loop (the signals count none), the
/// window's shown passes keep it running after the tray is lost.
#[test]
fn the_windows_loop_goes_on_while_the_tray_is_lost() {
    let mut rig = as_is_gate(Faults {
        readers: count(0),
        ..Faults::default()
    });
    rig.begin_gated();
    rig.keeper().set_tray_present(false);
    rig.turns(2);
    let view = rig.view();
    assert_eq!((view.phase, view.generation), (Phase::Running, 1));
    assert_eq!(rig.starts(), 1);
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

/// "Show as is" chosen while the tray's icon is not there reaches the loop
/// as the default, in the call: the keeper's thread is held. The rig is
/// [`as_is_gate`]'s with the strong blur as the user's first setting.
#[test]
fn a_choice_made_while_the_tray_is_lost_is_held_at_the_default() {
    let mut rig = gate_rig(
        settings(FaceLostSetting::StrongBlur),
        Faults {
            needs_shown: AS_IS_SWITCH,
            listing_hold: Some(Gate::default()),
            ..Faults::default()
        },
    );
    rig.begin_gated();
    rig.keeper().set_tray_present(false);
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), BLURRED, "premise");
    rig.hold_keeper();
    rig.keeper()
        .set_settings(settings(FaceLostSetting::ShowAsIs));
    assert_eq!(rig.next_frame_policy(), BLURRED);
}

/// macOS and Linux: no switch, so a lost tray leaves "show as is".
#[test]
fn without_the_switch_a_lost_tray_changes_nothing() {
    let mut rig = gate_rig(settings(FaceLostSetting::ShowAsIs), Faults::default());
    rig.begin_gated();
    assert_eq!(rig.next_frame_policy(), AS_IS, "premise");
    rig.keeper().set_tray_present(false);
    rig.wait_turn();
    assert_eq!(rig.next_frame_policy(), AS_IS);
}

// The window's wake: every write of the phase calls it once, with no lock
// of the keeper held; nothing else does.

/// Gives the rig's keeper a wake that counts its calls; the count.
fn counted_wake(rig: &Rig) -> Arc<AtomicU64> {
    let count = Arc::new(AtomicU64::new(0));
    let calls = Arc::clone(&count);
    rig.keeper().set_wake(Arc::new(move || {
        calls.fetch_add(1, Ordering::SeqCst);
    }));
    count
}

/// Starting, then Idle with the error: two writes.
#[test]
fn a_failed_start_wakes_the_window_twice() {
    let rig = rig_attempting(Arc::new(|_| Attempt::Fail(ABSENT)));
    let wakes = counted_wake(&rig);
    rig.show();
    rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    rig.turns(2);
    assert_eq!(rig.starts(), 1);
    assert_eq!(wakes.load(Ordering::SeqCst), 2);
}

/// Starting, then Running: two writes.
#[test]
fn a_start_that_runs_wakes_the_window_twice() {
    let rig = rig();
    let wakes = counted_wake(&rig);
    rig.show();
    rig.running(1);
    rig.turns(2);
    assert_eq!(wakes.load(Ordering::SeqCst), 2);
}

/// Stopping with the camera's end awaited, the end returned (the phase is
/// still Stopping, but the surfaces stop saying the camera is closing), then
/// Idle: three writes after the start's two.
#[test]
fn a_stop_asked_for_wakes_the_window_three_times() {
    let rig = rig();
    let wakes = counted_wake(&rig);
    rig.show();
    rig.running(1);
    rig.turns(2);
    assert_eq!(wakes.load(Ordering::SeqCst), 2, "the start");
    rig.keeper().not_shown();
    rig.stopped();
    rig.turns(2);
    assert_eq!(wakes.load(Ordering::SeqCst), 2 + 3);
}

/// A loop that died: the stop's Stopping, the camera's end returned and
/// Idle, then the record's Idle with the error (the second Idle turns the
/// row into the error row), after the start's two. Nothing starts again:
/// the user re-arms such a loop.
#[test]
fn a_loop_that_ends_by_itself_wakes_the_window_four_times() {
    let mut rig = rig_of(Arc::new(|_| Setup {
        camera_fails: Some(OUTPUT_FATAL),
        ..Setup::default()
    }));
    let wakes = counted_wake(&rig);
    rig.show();
    rig.feed();
    rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    rig.turns(2);
    assert_eq!(rig.starts(), 1);
    assert_eq!(wakes.load(Ordering::SeqCst), 2 + 4);
}

/// A stop whose ending is held past the join, then released: `Stopping`
/// with the end awaited (the stop's first write); the first poll's
/// `Ending` is already what is stored, so it writes nothing; the join's
/// last write, which takes the status (the phase stays `Stopping` and the
/// end awaited, but the window must re-read a status that is gone); every
/// later poll's `Ending` writes nothing; the release's `Idle`. Three
/// writes after the start's two.
#[test]
fn a_held_stop_wakes_the_window_three_times() {
    let release = Release::default();
    let rig = held_end_rig(&release, Arc::new(|_| Setup::default()), Faults::default());
    let wakes = counted_wake(&rig);
    rig.show();
    rig.running(1);
    rig.turns(2);
    assert_eq!(wakes.load(Ordering::SeqCst), 2, "the start");
    rig.keeper().not_shown();
    rig.wait(|view| view.status.is_none());
    rig.turns(3);
    assert_eq!(wakes.load(Ordering::SeqCst), 2 + 2, "while pending");
    release.release();
    rig.stopped();
    rig.turns(2);
    assert_eq!(wakes.load(Ordering::SeqCst), 2 + 3);
}

/// As [`a_held_stop_wakes_the_window_three_times`], with the backend's
/// bound crossed while the end is pending: the first poll that reads
/// `NotEnded` publishes `Overdue` (one write), later ones write nothing.
/// Four writes after the start's two.
#[test]
fn an_overdue_held_stop_wakes_the_window_four_times() {
    let release = Release::default();
    let rig = held_end_rig(&release, Arc::new(|_| Setup::default()), Faults::default());
    let wakes = counted_wake(&rig);
    rig.show();
    rig.running(1);
    rig.turns(2);
    rig.keeper().not_shown();
    rig.wait(|view| view.status.is_none());
    rig.advance(END_FINAL_BOUND);
    rig.turns(3);
    assert_eq!(rig.view().camera_end, CameraEnd::Overdue);
    assert_eq!(wakes.load(Ordering::SeqCst), 2 + 3, "while overdue");
    release.release();
    rig.stopped();
    rig.turns(2);
    assert_eq!(wakes.load(Ordering::SeqCst), 2 + 4);
}

/// A loop that died with its ending held: the stop's `Stopping`, the
/// join's last write, then at the end one write: the end is stored with
/// no announcement of its own and the record's `Idle` with the error
/// announces both. Three writes after the start's two (the end that came
/// at once gives four: `a_loop_that_ends_by_itself_wakes_the_window_four_times`).
#[test]
fn a_died_loop_with_a_held_end_wakes_the_window_three_times() {
    let release = Release::default();
    let mut rig = held_end_rig(&release, dying(), Faults::default());
    let wakes = counted_wake(&rig);
    rig.show();
    rig.feed();
    rig.wait(|view| view.phase == Phase::Stopping && view.status.is_none());
    rig.turns(2);
    release.release();
    rig.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    rig.turns(2);
    assert_eq!(rig.starts(), 1);
    assert_eq!(wakes.load(Ordering::SeqCst), 2 + 3);
}

/// Settings handed over and a reader count that changes while a loop runs
/// write no phase: nobody is woken.
#[test]
fn a_change_that_is_not_the_phase_wakes_nobody() {
    let demand = Arc::new(Mutex::new(ReaderCount::Known(0)));
    let rig = rig_with_faults(Faults {
        demand: Some(Arc::clone(&demand)),
        ..Faults::default()
    });
    let wakes = counted_wake(&rig);
    rig.show();
    rig.running(1);
    rig.turns(2);
    assert_eq!(wakes.load(Ordering::SeqCst), 2, "the start");
    let mut changed = settings(FaceLostSetting::StrongBlur);
    changed.render.mosaic = garim_render::MosaicSize::Coarse;
    rig.keeper().set_settings(changed);
    *demand.lock().unwrap() = ReaderCount::Known(1);
    rig.turns(3);
    let view = rig.view();
    assert_eq!((view.phase, view.generation), (Phase::Running, 1));
    assert_eq!(view.readers, ReaderCount::Known(1));
    assert_eq!(wakes.load(Ordering::SeqCst), 2);
}

/// The wake reads the keeper's view, which takes the keeper's lock: called
/// under that lock it would never return, the keeper would turn no more,
/// and the waits below would fail at their bound. Five wakes: the start's
/// two and the stop's three, one of them the camera's end returned.
#[test]
fn no_wake_is_called_under_the_keepers_lock() {
    let rig = rig();
    let keeper = Arc::downgrade(rig.keeper.as_ref().unwrap());
    let views = Arc::new(AtomicU64::new(0));
    let seen = Arc::clone(&views);
    rig.keeper().set_wake(Arc::new(move || {
        if let Some(keeper) = keeper.upgrade() {
            keeper.view();
            seen.fetch_add(1, Ordering::SeqCst);
        }
    }));
    rig.show();
    rig.running(1);
    rig.keeper().not_shown();
    rig.stopped();
    rig.turns(2);
    assert_eq!(views.load(Ordering::SeqCst), 5);
}

// A camera that answers only timeouts, with no error standing: silent for
// long at `SILENT_RUN` of them in a row.

const TIMEOUT: StageError = StageError::capture(CaptureErrorKind::Timeout);

/// A setup whose capture times out for real every 50 ms while no frame
/// comes, so a loop that gets none passes `SILENT_RUN` timeouts within a
/// few seconds; the long output limit keeps the watchdog's frames away.
/// For tests that need only "at or past the bound".
fn timing_out() -> Setup {
    Setup {
        limits: Limits {
            capture_timeout: Duration::from_millis(50),
            output_limit: Duration::from_secs(60),
        },
        ..Setup::default()
    }
}

impl Rig {
    /// Waits until the running loop's camera has answered at least `run`
    /// timeouts in a row with no error standing.
    fn silent_at_least(&self, run: u64) {
        self.wait(|view| {
            view.status.is_some_and(|status| {
                status.capture_standing.is_none() && status.capture_silent_run >= run
            })
        });
    }

    /// Publishes timeouts into the last loop one at a time, each awaited in
    /// its status, until its run is exactly `run`. Its loop must wait for
    /// frames longer than the test lasts (the default limits), so no timeout
    /// comes but these.
    fn silent_exactly(&mut self, run: u64) {
        let now = self
            .view()
            .status
            .map_or(0, |status| status.capture_silent_run);
        for next in now + 1..=run {
            self.last_feed().fail(TIMEOUT);
            self.wait(|view| {
                view.status
                    .is_some_and(|status| status.capture_silent_run == next)
            });
        }
    }
}

#[test]
fn a_user_retry_on_a_long_silent_loop_asks_one_reopen() {
    let mut rig = rig_of(Arc::new(|_| timing_out()));
    rig.show();
    rig.running(1);
    rig.feed();
    rig.silent_at_least(SILENT_RUN);
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::User]);
    rig.turns(3);
    assert_eq!(
        rig.reopens(),
        [RetryCause::User],
        "one press, a second reopen"
    );
    assert_eq!((rig.starts(), rig.view().generation), (1, 1));
}

/// A reader keeps loop 1 on the default choice; "b" was picked while it
/// sent frames (the pick's press used up), then its camera fell silent for
/// long. The run is published, so the pick lands before it.
fn silent_outdated_under_a_reader() -> Rig {
    let mut rig = outdated_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        SessionState::Owner,
    );
    pick_under_the_shown_loop(&mut rig);
    rig.silent_exactly(SILENT_RUN);
    rig
}

#[test]
fn a_user_retry_on_a_silent_loop_with_an_outdated_choice_and_a_reader_replaces_it_when_shown() {
    let rig = silent_outdated_under_a_reader();
    still_loop_one(&rig, "the silence alone replaced the loop");
    rig.retry(RetryCause::User);
    replaced(&rig);
    assert_eq!(rig.reopens(), [], "the old camera was reopened");
}

#[test]
fn a_user_retry_on_a_silent_loop_with_an_outdated_choice_and_a_reader_does_nothing_while_not_shown()
{
    let rig = silent_outdated_under_a_reader();
    rig.keeper().not_shown();
    rig.turns(2);
    rig.retry(RetryCause::User);
    still_loop_one(&rig, "a hidden window's press replaced the loop");
    assert_eq!(rig.reopens(), [], "the old camera was reopened");
}

/// One timeout short of the bound the loop is still warming up: the press
/// is used up, so the bound reached later with no new press asks nothing.
#[test]
fn a_user_retry_on_a_loop_still_warming_up_is_used_up() {
    let mut rig = rig();
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.silent_exactly(SILENT_RUN - 1);
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [], "a warming-up loop was reopened");
    rig.silent_exactly(SILENT_RUN);
    rig.turns(3);
    assert_eq!(rig.reopens(), [], "a used-up press reopened at the bound");
}

#[test]
fn a_camera_pick_during_a_loops_warm_up_with_a_reader_does_not_replace_it() {
    let mut rig = outdated_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| Setup::default()),
        ReaderCount::Known(1),
        SessionState::Owner,
    );
    rig.show();
    rig.running(1);
    rig.feed();
    rig.wait_sent(1);
    rig.silent_exactly(SILENT_RUN - 1);
    rig.choose(chosen("b"));
    still_loop_one(&rig, "a pick during the warm-up replaced the loop");
    assert_eq!(rig.reopens(), []);
}

/// Only the user's retry fits a silent camera: a camera that arrived or a
/// permission answer says nothing about it.
#[test]
fn a_device_or_permission_retry_on_a_silent_loop_asks_nothing() {
    let mut rig = rig_of(Arc::new(|_| timing_out()));
    rig.show();
    rig.running(1);
    rig.feed();
    rig.silent_at_least(SILENT_RUN);
    rig.retry(RetryCause::Device);
    rig.retry(RetryCause::Permission);
    rig.turns(3);
    assert_eq!(rig.reopens(), [], "an event reopened a silent camera");
}

/// A pick counts a user's retry: on a silent loop it replaces the loop
/// while the window is shown and does nothing while it is not; in neither
/// is the old camera reopened.
#[test]
fn a_camera_pick_on_a_silent_loop_never_reopens_the_old_camera() {
    let mut rig = rig_of(Arc::new(|_| timing_out()));
    rig.show();
    rig.running(1);
    rig.feed();
    rig.silent_at_least(SILENT_RUN);
    rig.choose(chosen("b"));
    rig.running(2);
    assert_eq!(rig.reopens(), [], "the old camera was reopened");
    let mut rig = reader_rig_with(
        Arc::new(|_| Attempt::Start),
        Arc::new(|_| timing_out()),
        ReaderCount::Known(1),
        SessionState::Owner,
        Faults::default(),
    );
    rig.running(1);
    rig.feed();
    rig.silent_at_least(SILENT_RUN);
    rig.choose(chosen("b"));
    rig.turns(3);
    let view = rig.view();
    assert_eq!((rig.starts(), view.generation), (1, 1), "replaced unshown");
    assert_eq!(rig.reopens(), [], "the old camera was reopened");
}

/// The run belongs to its loop: the replacement of a silent loop starts
/// at zero, and the window does not read its camera as unavailable. The
/// replacement waits for frames longer than the test lasts, so no timeout
/// of its own comes.
#[test]
fn a_replacement_loop_after_a_silent_one_starts_with_no_silent_run() {
    use garim_app::window::pass::{facts, shown_liveness};
    let mut rig = rig_of(Arc::new(|k| {
        if k == 0 {
            timing_out()
        } else {
            Setup::default()
        }
    }));
    rig.show();
    rig.running(1);
    rig.feed();
    rig.silent_at_least(SILENT_RUN);
    rig.choose(chosen("b"));
    rig.running(2);
    let view = rig.wait(|view| view.generation == 2 && view.status.is_some());
    assert_eq!(view.status.map(|status| status.capture_silent_run), Some(0));
    let read = facts(&view, shown_liveness(&view, Duration::ZERO), None, false);
    assert!(!read.camera_unavailable && !read.camera_silent, "{read:?}");
}

/// The press's reopen remembers every count of that moment, as for a
/// standing error: a camera that arrived during the silence does not
/// reopen a "not found" that stands later.
#[test]
fn a_press_on_a_silent_loop_takes_the_device_count_with_it() {
    let mut rig = rig_of(Arc::new(|_| timing_out()));
    rig.show();
    rig.running(1);
    rig.feed();
    rig.silent_at_least(SILENT_RUN);
    rig.retry(RetryCause::Device);
    rig.turns(3);
    rig.retry(RetryCause::User);
    rig.turns(3);
    assert_eq!(rig.reopens(), [RetryCause::User]);
    rig.answer_reopen();
    break_with(&mut rig, NOT_FOUND);
    rig.turns(3);
    assert_eq!(
        rig.reopens(),
        [RetryCause::User],
        "the earlier event reopened"
    );
}

/// The shape of the outdated wait's test, with the camera silent for long:
/// a silence is not a standing error to that wait, which still replaces
/// the loop at its bound.
#[test]
fn with_no_reader_the_outdated_wait_still_replaces_a_silent_loop() {
    let mut rig = outdated(ReaderCount::Known(0), SessionState::Owner);
    rig.silent_exactly(SILENT_RUN);
    rig.advance(WAIT - STEP);
    still_loop_one(&rig, "replaced before the bound");
    rig.advance(STEP);
    replaced(&rig);
    assert_eq!(rig.reopens(), []);
}

/// The hold is armed before the keeper is spawned, so its first turn waits
/// in the source's `readers`, the turn's first call: no turn has finished
/// until that one returns.
#[test]
fn the_keeper_has_finished_no_turn_until_its_first_one_returns() {
    let gate = Gate::default();
    let rig = rig_with_faults(Faults {
        readers_hold: Some((gate.clone(), Arc::new(AtomicBool::new(true)))),
        ..Faults::default()
    });
    gate.wait_entered();
    assert_eq!(rig.keeper().turns_finished(), 0);
    gate.open();
    rig.wait_turn();
    assert!(rig.keeper().turns_finished() >= 2);
}

/// A call of the window's that wakes the keeper (a listing asked again)
/// while a listing holds its turn leaves the count of turns as it stood:
/// it counts finished turns, not changes.
#[test]
fn the_count_of_turns_stands_while_a_listing_blocks() {
    let gate = Gate::default();
    let rig = rig_with_faults(Faults {
        listing_hold: Some(gate.clone()),
        ..Faults::default()
    });
    rig.hold_keeper();
    let before = rig.keeper().turns_finished();
    rig.keeper().list_cameras();
    assert_eq!(rig.keeper().turns_finished(), before);
    gate.open();
    rig.wait_turn();
    assert!(rig.keeper().turns_finished() > before);
}

#[test]
fn the_keeper_says_when_its_thread_has_ended() {
    let rig = rig();
    rig.wait_turn();
    assert!(!rig.keeper().thread_ended());
    assert_eq!(rig.keeper().quit_and_wait(GUARD), QuitOutcome::Stopped);
    assert!(rig.keeper().thread_ended());
}
