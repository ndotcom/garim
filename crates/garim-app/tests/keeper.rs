// SPDX-License-Identifier: GPL-3.0-or-later
//! The keeper on fakes: the camera runs while the window is shown or a
//! reader keeps the loop, the window's calls never wait behind a start or a
//! stop, and the policy a reader last took outlives its loop.
//!
//! The source starts real pipelines from the shared harness with the
//! virtual camera made inside `make_camera`, as a real source must. Tests
//! keep the window shown with a pass dated an hour ahead, so only the
//! lease test depends on real time passing. The source hands each loop's
//! fake capture over in `Started::camera`, behind a guard whose drop closes
//! it and is counted; a test holds a stop open with a held cover or
//! detector.
//!
//! Retries: the source keeps the handle `attach` gives it, and each loop's
//! `reopen` records the causes it is called with and sets the shared flag
//! its `reopening` reads, which the test clears as the stream's answer. A
//! test makes a loop stand on a capture error by failing its fake capture,
//! as the pipeline's own tests do.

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
    Keeper, LoopSignals, LoopSource, LoopView, Phase, RetryCause, RetryHandle, StartError, Started,
};
use garim_app::pipeline::{InferenceState, Limits, Settings};
use garim_capture::Access;
use garim_core::{
    CaptureErrorKind, FaceLostSetting, FrameSize, PolicyOutput, Recovery, Stage, StageError,
};
use garim_vcam::{ReaderCount, SessionState};
use support::*;

/// How long a call of the window may take before it counts as waiting.
/// Below the harness's hold guard, so a call that waits for a held stage
/// cannot pass by outlasting the hold.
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
}

type Attempts = Arc<dyn Fn(u64) -> Attempt + Send + Sync>;
type Setups = Arc<dyn Fn(u64) -> Setup + Send + Sync>;

/// Faults the fake source and its signals are scripted with.
#[derive(Clone, Default)]
struct Faults {
    /// The camera's drop closes it, then panics.
    camera_drop_panics: bool,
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
    /// Every camera's drop waits at this gate before it closes the camera.
    camera_drop_hold: Option<Gate>,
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
}

type Asks = Arc<dyn Fn(u64) -> Option<Access> + Send + Sync>;

/// Counts the cameras closed and tells the test of each.
#[derive(Clone)]
struct Closed {
    count: Arc<AtomicU64>,
    each: mpsc::Sender<()>,
}

/// Holds a fake capture open; dropping it closes the capture, as dropping a
/// `Capture::Camera` closes the camera.
struct CameraGuard {
    capture: CaptureCloser,
    closed: Closed,
    panics: bool,
    hold: Option<Gate>,
}

impl Drop for CameraGuard {
    fn drop(&mut self) {
        if let Some(gate) = &self.hold {
            gate.wait();
        }
        self.capture.close();
        self.closed.count.fetch_add(1, Ordering::SeqCst);
        let _ = self.closed.each.send(());
        assert!(!self.panics, "scripted camera drop panic");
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
}

impl Drop for FakeSource {
    fn drop(&mut self) {
        let _ = self.dropped.send(());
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
            capture,
            closed: self.closed.clone(),
            panics: self.faults.camera_drop_panics,
            hold: self.faults.camera_drop_hold.clone(),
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
            keeps_gate: self.faults.keeps_gate.clone(),
            keeps_hold: self.faults.keeps_hold.clone(),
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

    fn access(&self) -> Option<Access> {
        if let Some(gate) = &self.faults.access_hold {
            gate.wait();
        }
        if let Some(armed) = &self.faults.access_panics {
            assert!(!armed.load(Ordering::SeqCst), "scripted access panic");
        }
        *self.faults.access.lock().unwrap()
    }
}

/// The contract of `LoopSignals`: `Unknown` and not kept until the output
/// thread made the camera.
struct FakeSignals {
    made: Made,
    panics: bool,
    readers: Option<Arc<Mutex<ReaderCount>>>,
    keeps_gate: Option<Gate>,
    keeps_hold: Option<(Gate, Arc<AtomicBool>)>,
}

impl LoopSignals for FakeSignals {
    fn readers(&self) -> ReaderCount {
        assert!(!self.panics, "scripted signals panic");
        let Some((signals, _)) = self.made.get() else {
            return ReaderCount::Unknown;
        };
        self.readers
            .as_ref()
            .map_or_else(|| signals.readers(), |readers| *readers.lock().unwrap())
    }

    fn session(&self) -> SessionState {
        assert!(!self.panics, "scripted signals panic");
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
}

fn rig_with(attempts: Attempts, setups: Setups, initial: Settings) -> Rig {
    rig_faulty(attempts, setups, initial, Faults::default())
}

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
    };
    let keeper = Keeper::spawn(Box::new(source), initial).unwrap();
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

    /// A pass dated an hour ahead: the window counts as shown for the
    /// whole test, until `not_shown`.
    fn show(&self) {
        self.keeper()
            .shown(Instant::now() + Duration::from_secs(3600));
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
        if let Some(gate) = &self.faults.camera_drop_hold {
            gate.open();
        }
        if let Some((gate, _)) = &self.faults.reopening_hold {
            gate.open();
        }
        if let Some(gate) = &self.faults.access_hold {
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
    rig.keeper().not_shown();
    // Within the short bound: the hold below outlasts it, so a close that
    // waits for the join fails here.
    rig.wait_closed(BOUND);
    // The output thread is still held inside frame 1's cover, so the join
    // has not returned.
    assert!(rig.capture_closed());
    assert_eq!(rig.answers(Keeper::view).phase, Phase::Stopping);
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

#[test]
fn a_camera_whose_drop_panics_does_not_stop_the_stop() {
    let faults = Faults {
        camera_drop_panics: true,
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
    rig.keeper().not_shown();
    let view = rig.wait(|view| view.phase == Phase::Idle);
    assert_eq!(view.status, None, "the loop was not stopped");
    assert!(rig.capture_closed());
    rig.show();
    rig.running(2);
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

/// The keeper's behaviour when a source's signals answer `keeps_loop ==
/// false` on an unknown count (this rig's `FakeSignals` carries its own
/// copy of that rule): with the window hidden the loop stops, and nothing
/// starts it again until the window is shown, since a stopped loop has no
/// signals. The real source's rule itself is pinned by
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
    changed.render = render(OTHER_COLOUR);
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
        filled(&observer.record(1).unwrap(), face_a(), OTHER_COLOUR),
        "the change waited for a later turn"
    );
}

#[test]
fn a_setting_changed_while_a_start_runs_wins() {
    let mut rig = rig_attempting(Arc::new(|_| Attempt::HoldThenStart));
    rig.show();
    rig.gate.wait_entered();
    let mut changed = settings(FaceLostSetting::StrongBlur);
    changed.render = render(OTHER_COLOUR);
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
        filled(&observer.record(1).unwrap(), face_a(), OTHER_COLOUR),
        "the loop runs with the older setting"
    );
}

/// Takes about `PASS_LEASE + TICK` of real time: the keeper thread reads
/// the clock itself. The decision is pinned without time by the pure tests
/// in `keeper.rs`.
#[test]
fn the_lease_lapsing_stops_the_camera() {
    let mut rig = rig();
    rig.keeper().shown(Instant::now());
    rig.running(1);
    rig.feed();
    // No pass renews the lease; the waits call `view` and `take_preview`
    // all along, which must not renew it.
    let _ = rig.keeper().take_preview();
    rig.stopped();
    assert_eq!(rig.starts(), 1);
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

#[test]
fn view_does_not_wait_behind_a_stuck_stop() {
    let rig = stuck_rig();
    rig.keeper().not_shown();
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
    rig.keeper().not_shown();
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
fn a_restarted_loop_keeps_the_last_published_policy_until_a_newer_frame_is_sent() {
    let gate = Gate::default();
    let mut rig = as_is_rig(&gate);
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
    let mut changed = settings(FaceLostSetting::StrongBlur);
    changed.render = render(OTHER_COLOUR);
    rig.keeper().set_settings(changed);
    rig.wait_turn();
    let observer = rig.last_feed().observer();
    rig.last_feed().deliver(1, 0);
    observer.wait_for(2, GUARD).unwrap();
    assert!(filled(&observer.record(1).unwrap(), face_a(), OTHER_COLOUR));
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
    assert!(filled(&observer.record(1).unwrap(), face_a(), OTHER_COLOUR));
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
    let view = rig
        .wait(|view| rig.starts() == 2 && view.phase == Phase::Idle && view.start_error.is_some());
    assert_eq!(view.start_error, Some(start_failed(MODEL)));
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
        camera_drop_hold: Some(gate.clone()),
        ..Faults::default()
    });
    rig.standing_on(NOT_FOUND);
    rig.retry(RetryCause::User);
    rig.turns(1);
    let view = rig.view();
    assert!(view.can_reopen && view.reopening, "{view:?}");
    rig.keeper().not_shown();
    // The keeper is inside the stop, held in the camera's drop.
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
    rig.answers(|keeper| keeper.shown(Instant::now() + Duration::from_secs(3600)));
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
        // frame of another size soon after it.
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
