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

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "pipeline/support.rs"]
#[expect(dead_code, reason = "this binary uses only part of the harness")]
mod support;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use garim_app::keeper::{Keeper, LoopSignals, LoopSource, LoopView, Phase, Started};
use garim_app::pipeline::Settings;
use garim_core::{FaceLostSetting, PolicyOutput, Recovery, Stage, StageError};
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
}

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
}

impl Drop for CameraGuard {
    fn drop(&mut self) {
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
}

impl FakeSource {
    fn guard(&self, capture: CaptureCloser) -> CameraGuard {
        CameraGuard {
            capture,
            closed: self.closed.clone(),
            panics: self.faults.camera_drop_panics,
        }
    }
}

impl LoopSource for FakeSource {
    fn start(&mut self, settings: Settings) -> Result<Started, StageError> {
        let k = {
            let mut starts = self.starts.lock().unwrap();
            starts.push(settings);
            starts.len() as u64 - 1
        };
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
        });
        self.feeds.send(feed).unwrap();
        Ok(Started {
            pipeline,
            signals,
            camera: Box::new(camera),
        })
    }
}

/// The contract of `LoopSignals`: `Unknown` and not kept until the output
/// thread made the camera.
struct FakeSignals {
    made: Made,
    panics: bool,
    readers: Option<Arc<Mutex<ReaderCount>>>,
    keeps_gate: Option<Gate>,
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
    let source = FakeSource {
        attempts,
        setups,
        faults: faults.clone(),
        gate: gate.clone(),
        feeds,
        starts: Arc::clone(&starts),
        closed: closed.clone(),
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
    assert_eq!((view.phase, view.start_error), (Phase::Idle, Some(ABSENT)));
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
    assert_eq!(view.start_error, Some(OUTPUT_FATAL));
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
    assert_eq!(view.start_error, Some(ABSENT));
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
    assert_eq!(view.start_error, Some(OUTPUT_FATAL));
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
    assert_eq!(view.start_error, Some(OUTPUT_FATAL));
    assert_eq!(view.phase, Phase::Idle);
    rig.keeper().not_shown();
    rig.show();
    rig.running(1);
}
