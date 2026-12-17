// SPDX-License-Identifier: GPL-3.0-or-later
//! The app's passes, headless: `logic` alone through `Context::run_logic`
//! (as eframe runs it for a hidden or minimised window), and full passes
//! (`logic` then `ui`, as eframe runs them for a shown one), with the
//! window's visibility and close requests given as viewport input, and a
//! recording tray. No window, no status item, no camera; waits are on the
//! keeper's turns, each bounded by a guard; nothing sleeps.

use super::*;
use crate::i18n::{LanguageChoice, Locale};
use crate::keeper::{LoopSignals, PASS_LEASE, Started, TICK, Timing};
use crate::pipeline::{self, Detect, Limits, Pipeline};
use crate::settings::FaceLost;
use crate::theme::contrast::ratio;
use crate::updater::{FailureKind, InstallNotHere, InstallRetry, SelfOff, SelfVerdict, Version};
use crate::view_model::tray::Glyph;
use crate::view_model::{AppName, Liveness, Row, STRIP_CLOSE_ID};
use crate::window::test_support::{
    Tree, bounds, click, code_above_the_test_module, each_shape, frame, frame_high, key, names,
    painted_texts, themed,
};
use crate::window::tray::recording::{Record, Recording};
use egui::accesskit::{Live, Node, NodeId, Role};
use egui::epaint::TextShape;
use egui::{
    Color32, Event, Key, PointerButton, Pos2, RawInput, Rect, ViewportEvent, ViewportId,
    ViewportInfo, pos2, vec2,
};
use garim_capture::Access;
use garim_capture::fake::{FakePicture, Layout};
use garim_core::{
    CaptureErrorKind, CaptureTime, Cover, CoverInput, CoverMargin, CoverStyle, FaceLostSetting,
    Frame, FrameMut, FrameSize, PolicyConfig, PolicyOutput, Recovery, Stage, StageError,
};
use garim_render::{EmojiChoice, MosaicSize};
use garim_vcam::{ReaderCount, SessionState};
use garim_vision::Detection;
use std::cell::RefCell;
use std::fs;
use std::num::NonZeroU8;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const SYSTEMS: [System; 3] = [System::Macos, System::Windows, System::Linux];
const GUARD: Duration = Duration::from_secs(5);
const FATAL: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

/// A source whose every start fails with a capture error of `kind`, so
/// no camera and no loop exist; it counts the starts tried.
struct NoCamera {
    starts: Arc<AtomicU64>,
    kind: CaptureErrorKind,
}

impl LoopSource for NoCamera {
    fn start(&mut self, _: pipeline::Settings) -> Result<Started, StageError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        Err(StageError {
            stage: Stage::Capture(self.kind),
            recovery: Recovery::Fatal,
        })
    }
}

fn settings() -> pipeline::Settings {
    UserSettings::default().pipeline(false)
}

/// The pass lease of the rigs' keepers. The rigs date their passes by the
/// real clock, and on a loaded machine two passes can come more than
/// [`PASS_LEASE`] apart: the keeper would then end the window's demand and
/// renew it at the next pass, which re-arms a failed start, so a test that
/// is not about the lapse would see a start it did not ask for. The lapse
/// itself is pinned by `a_window_whose_passes_stop_ends_its_demand_after_the_lease`,
/// on a clock only the test moves.
const RIG_LEASE: Duration = Duration::from_secs(3600);

/// A keeper on `source` whose lease is [`RIG_LEASE`].
fn spawn(source: Box<dyn LoopSource>, settings: pipeline::Settings) -> Keeper {
    let timing = Timing {
        pass_lease: RIG_LEASE,
        ..Timing::default()
    };
    let camera = crate::keeper::CameraChoice::Automatic;
    Keeper::spawn_with(source, settings, camera, timing).expect("the keeper starts")
}

/// `app` with the tests' exit wait, [`GUARD`], longer than the product's
/// [`EXIT_WAIT`]: on a loaded machine a stop that is only slow must not
/// make `on_exit` give up and warn in a test that counts warnings. Every
/// helper that builds an `App` goes through this; a test that means to
/// give up sets a short `exit_wait` itself.
fn on_guard(mut app: App) -> App {
    app.exit_wait = GUARD;
    app
}

/// The default settings, saved nowhere.
fn unsaved() -> Saved {
    Saved::new(UserSettings::default(), CameraChoice::Automatic, None)
}

/// A run that started in English with no system language reported, so
/// 시스템 언어 따르기 resolves to English too.
fn english_start() -> StartLanguage {
    StartLanguage {
        running: Locale::En,
        system: Vec::new(),
    }
}

fn app(system: System) -> App {
    counted(system).0
}

/// An app on a [`NoCamera`] source, and the source's start count.
fn counted(system: System) -> (App, Arc<AtomicU64>) {
    counted_with(system, CaptureErrorKind::Other)
}

fn counted_with(system: System, kind: CaptureErrorKind) -> (App, Arc<AtomicU64>) {
    let starts = Arc::new(AtomicU64::new(0));
    let source = Box::new(NoCamera {
        starts: Arc::clone(&starts),
        kind,
    });
    let keeper = spawn(source, settings());
    let strings = Strings::for_system(Locale::En, system);
    (
        on_guard(App::new(
            keeper,
            strings,
            english_start(),
            recording(system).0,
            None,
            unsaved(),
            false,
        )),
        starts,
    )
}

/// The addresses an app was asked to open, in order.
type Asked = Rc<RefCell<Vec<Address>>>;

/// A desktop on `system` whose opener records what it is asked to open
/// and opens nothing; what it records. No test calls the real opener.
fn recording(system: System) -> (Desktop, Asked) {
    let asked = Asked::default();
    let sink = Rc::clone(&asked);
    let open = Box::new(move |address| sink.borrow_mut().push(address));
    // No test opens the real panel; one that asks for it gives its own.
    let pick_picture = Box::new(
        |_: Option<&eframe::Frame>, _: &str, _: SpawnFn<'_>, done: PickDone| {
            done(None);
        },
    );
    let desktop = Desktop {
        system,
        open,
        pick_picture,
    };
    (desktop, asked)
}

/// Gives `app` a fresh recording opener; what it records.
fn opener_on(app: &mut App) -> Asked {
    let (desktop, asked) = recording(app.system);
    app.open = desktop.open;
    asked
}

/// Gives `app` a recording tray; what it records.
fn tray_on(app: &mut App) -> Rc<RefCell<Record>> {
    let record = Rc::new(RefCell::new(Record::default()));
    let handle = Box::new(Recording(Rc::clone(&record)));
    app.tray = Some(TrayState::new(handle));
    record
}

/// The camera of the running loop, while it is open, for a test to
/// deliver frames to; the keeper's drop of [`Closes`] closes it.
type CameraSlot = Arc<Mutex<Option<garim_capture::fake::FakeCamera>>>;

/// The driver of the fake virtual camera of the loop whose output last
/// started, for a test to refuse the frames it is sent.
type DriverSlot = Arc<Mutex<Option<garim_vcam::fake::FakeDriver>>>;

/// A loop whose signals report the reader count in the shared cell, whose
/// detector finds what `found` says, and whose capture clock reads `clock`
/// milliseconds. Frames arrive only when a test delivers them.
struct ReadingSource {
    found: Found,
    count: Arc<Mutex<ReaderCount>>,
    camera: CameraSlot,
    driver: DriverSlot,
    clock: Arc<AtomicU64>,
    /// The signals keep the loop while the count is unknown too.
    keep_unknown: bool,
    /// What each loop's `reopen` and `reopening` are wired to; with `None`
    /// loops come with neither, as on a backend that cannot reopen.
    reopens: Option<Reopens>,
    /// The picture the settings of the cover last built name.
    built: Built,
}

/// The picture the render settings of a loop's last cover build named.
type Built = Arc<Mutex<Option<NonZeroU8>>>;

/// The test's side of [`Started::reopen`] and [`Started::reopening`]: every
/// cause a loop's `reopen` is called with is sent on `causes`, and every
/// `reopening` reads `reopening`, which the test sets and clears as the
/// capture side would. `reopen` does not set it: a test sets it only once
/// it has received the cause, so the switch never runs ahead of the
/// request.
#[derive(Clone)]
struct Reopens {
    causes: std::sync::mpsc::Sender<RetryCause>,
    reopening: Arc<AtomicBool>,
}

impl Reopens {
    fn reopen(&self) -> Box<dyn FnMut(RetryCause) + Send> {
        let causes = self.causes.clone();
        Box::new(move |cause| {
            // The receiver outlives the loop in every test; a send after it
            // went is a test that ended, and nothing waits for the cause.
            let _ = causes.send(cause);
        })
    }

    fn reopening(&self) -> Arc<dyn Fn() -> bool + Send + Sync> {
        let reopening = Arc::clone(&self.reopening);
        Arc::new(move || reopening.load(Ordering::SeqCst))
    }
}

/// Closes the loop's camera when dropped.
struct Closes(CameraSlot);

impl Drop for Closes {
    fn drop(&mut self) {
        if let Ok(mut camera) = self.0.lock() {
            camera.take();
        }
    }
}

/// The shared count, and whether an unknown count keeps the loop.
struct CountSignals(Arc<Mutex<ReaderCount>>, bool);

impl LoopSignals for CountSignals {
    fn readers(&self) -> ReaderCount {
        *self.0.lock().expect("the count")
    }

    fn session(&self) -> SessionState {
        SessionState::Owner
    }

    fn keeps_loop(&self) -> bool {
        match self.readers() {
            ReaderCount::Known(count) => count > 0,
            ReaderCount::Unknown => self.1,
        }
    }
}

/// What a [`ReadingSource`]'s detector finds in every frame.
#[derive(Clone)]
enum Found {
    /// No face.
    NoFaces,
    /// One face, fixed in the frame's middle. The tests that use it run
    /// under a style other than Mask (`UserSettings::pipeline` turns the
    /// mask hold on under Mask alone), so no style asks for landmarks and
    /// the landmarker is never asked for; `landmarker_asked` is set if it
    /// is all the same.
    OneFace { landmarker_asked: Arc<AtomicBool> },
}

impl Found {
    /// A detector that finds what `self` says.
    fn detector(&self) -> Faces {
        match self {
            Found::NoFaces => Faces(Vec::new()),
            Found::OneFace { .. } => Faces(vec![face_in_the_middle()]),
        }
    }
}

/// One detection in the middle of a [`loop_size`] frame, as the scripted
/// detector of the inference tests builds one.
fn face_in_the_middle() -> Detection {
    let rect = garim_core::PixelRect {
        x: 26,
        y: 12,
        width: 12,
        height: 12,
    };
    let centre = garim_core::LandmarkPoint { x: 32, y: 18 };
    let landmarks = garim_core::FaceLandmarks {
        right_eye: centre,
        left_eye: centre,
        nose_tip: centre,
        mouth_right: centre,
        mouth_left: centre,
    };
    Detection::new(rect, 0.9, landmarks).expect("a detection")
}

/// A detector that returns the same faces for every frame.
struct Faces(Vec<Detection>);

impl Detect for Faces {
    fn detect(&mut self, _: &Frame<'_>) -> Result<&[Detection], StageError> {
        Ok(&self.0)
    }
}

/// Draws every frame flat grey: what a frame shows does not matter here,
/// only the policy it was sent under.
struct Grey;

impl Cover for Grey {
    fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        let (plane, _) = out.plane_mut();
        for pixel in plane.chunks_mut(4) {
            pixel.copy_from_slice(&[0x80, 0x80, 0x80, 0xFF][..pixel.len()]);
        }
        Ok(())
    }
}

impl LoopSource for ReadingSource {
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        self.start_loop(settings, false, None)
    }
}

impl ReadingSource {
    /// Starts the loop; with `output_fails` its virtual camera cannot be
    /// made, so the loop ends by itself once it runs. With `held`, the
    /// output thread makes its virtual camera, and so sends its first
    /// (neutral) frame, only once the test sends on that gate.
    fn start_loop(
        &mut self,
        settings: pipeline::Settings,
        output_fails: bool,
        held: Option<std::sync::mpsc::Receiver<()>>,
    ) -> Result<Started, StageError> {
        let capture = garim_capture::fake::FakeCapture::new();
        let (camera, mut receivers) =
            garim_capture::fake::open_fake(&capture, loop_size(), NonZeroU8::MIN)?;
        let receiver = receivers.pop().ok_or(FATAL)?;
        let clock = Arc::clone(&self.clock);
        let driver = Arc::clone(&self.driver);
        let found = self.found.clone();
        let built = Arc::clone(&self.built);
        let asked = match &self.found {
            Found::NoFaces => None,
            Found::OneFace { landmarker_asked } => Some(Arc::clone(landmarker_asked)),
        };
        let pipeline = Pipeline::start(
            receiver,
            loop_size(),
            move || {
                if let Some(gate) = held {
                    gate.recv_timeout(GUARD).map_err(|_| FATAL)?;
                }
                if output_fails {
                    return Err(FATAL);
                }
                let made = garim_vcam::fake::FakeCamera::new(loop_size()).map_err(|_| FATAL)?;
                *driver.lock().map_err(|_| FATAL)? = Some(made.driver());
                Ok(made)
            },
            move || Ok(found.detector()),
            // Fails as a missing model would; the tests that find a face run
            // under a style other than Mask, so it is not called for them
            // (`Found::OneFace` records a call).
            move || -> Result<garim_vision::Landmarker, StageError> {
                if let Some(asked) = &asked {
                    asked.store(true, Ordering::SeqCst);
                }
                Err(FATAL)
            },
            || -> Result<garim_vision::Segmenter, StageError> { Err(FATAL) },
            std::sync::Arc::new(pipeline::SegmenterChoice::new(
                garim_vision::SegmenterKind::Landscape,
            )),
            pipeline::MaskReady::new(),
            move |render: garim_render::RenderSettings| {
                *built.lock().map_err(|_| FATAL)? = render.picture;
                Ok(Grey)
            },
            settings,
            // Tests here read `composed_frames` growing as "a new frame was
            // composed". That holds only because under these long limits no
            // frame is sent again inside a test (a resend raises that count
            // too; it comes 27 s, `Limits::refresh`, after the last attempt),
            // no capture timeout is handed over as a pair (30 s without a
            // frame) and no neutral frame is sent at the output limit (60 s);
            // do not shorten them without revisiting those waits. The one
            // other frame composed is the start-up neutral frame, which the
            // output thread sends as it starts: `deliver_and_pass_until`'s
            // callers wait for it first (`startup_settled`).
            Limits {
                capture_timeout: Duration::from_secs(30),
                output_limit: Duration::from_secs(60),
            },
            PolicyConfig::default(),
            Arc::new(move || at(clock.load(Ordering::SeqCst))),
            pipeline::Preview::On,
        )?;
        *self.camera.lock().map_err(|_| FATAL)? = Some(camera);
        Ok(Started {
            pipeline,
            signals: Arc::new(CountSignals(Arc::clone(&self.count), self.keep_unknown)),
            camera: Box::new(Closes(Arc::clone(&self.camera))),
            reopen: self.reopens.as_ref().map(Reopens::reopen),
            reopening: self.reopens.as_ref().map(Reopens::reopening),
        })
    }
}

/// A [`ReadingSource`] whose `readers` answers its count: a source with
/// reader demand.
struct Demanding(ReadingSource);
impl crate::keeper::LoopSource for Demanding {
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        self.0.start_loop(settings, false, None)
    }
    fn readers(&self) -> Option<ReaderCount> {
        Some(*self.0.count.lock().expect("the count"))
    }
}

/// An app with no tray on a [`Demanding`] source whose count is
/// `Known(0)`, and that count's cell.
fn demanding_app() -> (App, Arc<Mutex<ReaderCount>>) {
    let count = Arc::new(Mutex::new(ReaderCount::Known(0)));
    let source = Box::new(Demanding(ReadingSource {
        found: Found::NoFaces,
        count: Arc::clone(&count),
        camera: CameraSlot::default(),
        driver: DriverSlot::default(),
        clock: Arc::new(AtomicU64::new(0)),
        keep_unknown: false,
        reopens: None,
        built: Arc::default(),
    }));
    let keeper = Keeper::spawn(source, settings()).expect("the keeper starts");
    let app = on_guard(App::new(
        keeper,
        Strings::for_system(Locale::En, System::Macos),
        english_start(),
        recording(System::Macos).0,
        None,
        unsaved(),
        false,
    ));
    (app, count)
}

/// Logic-only passes of a minimised window while the count goes from
/// `Known(0)` to `Known(1)`; whether the keeper then started any loop.
fn a_reader_started_a_loop(ctx: &egui::Context, app: &mut App, count: &Mutex<ReaderCount>) -> bool {
    logic(ctx, app, Some(false), false);
    assert!(app.keeper.wait_for_turn(GUARD));
    *count.lock().expect("the count") = ReaderCount::Known(1);
    for _ in 0..3 {
        logic(ctx, app, Some(false), false);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    let view = app.keeper.view();
    assert_eq!(
        view.readers,
        ReaderCount::Known(1),
        "the count was not seen"
    );
    view.generation != 0 || view.phase != crate::keeper::Phase::Idle
}

/// Pins the keeper's default as seen through the app: with no tray the
/// app never allows reader starts, so a reader starts nothing.
#[test]
fn a_host_with_no_tray_starts_no_loop_for_a_reader() {
    let ctx = themed();
    let (mut app, count) = demanding_app();
    assert!(!a_reader_started_a_loop(&ctx, &mut app, &count));
}

/// Windows' tray cannot tell whether its icon is on screen: a reader
/// starts nothing there either.
#[test]
fn a_tray_whose_presence_is_unknown_lets_no_reader_start_a_loop() {
    let ctx = themed();
    let (mut app, count) = demanding_app();
    tray_on(&mut app).borrow_mut().unknown = true;
    assert!(!a_reader_started_a_loop(&ctx, &mut app, &count));
}

/// A tray that was present and then can no longer tell whether its icon is
/// on screen withdraws the keeper's leave from the next pass on.
#[test]
fn a_tray_that_turns_unknown_disallows_reader_starts() {
    let ctx = themed();
    let (mut app, count) = demanding_app();
    let record = tray_on(&mut app);
    logic(&ctx, &mut app, Some(false), false);
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(app.reader_starts_sent, Some(true), "the tray was present");
    record.borrow_mut().unknown = true;
    // The helper's first pass is the one that sees the change.
    assert!(!a_reader_started_a_loop(&ctx, &mut app, &count));
}

fn loop_size() -> FrameSize {
    FrameSize::new(64, 36).expect("a frame size")
}

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

/// An app with a tray whose loop runs with one known reader (no name).
struct Reading {
    app: App,
    count: Arc<Mutex<ReaderCount>>,
    camera: CameraSlot,
    driver: DriverSlot,
    clock: Arc<AtomicU64>,
    record: Rc<RefCell<Record>>,
    ctx: egui::Context,
}

fn reading() -> Reading {
    reading_with(settings())
}

/// A shown [`Reading`] app whose loops start with `settings`, once its
/// loop runs and reports the reader.
fn reading_with(settings: pipeline::Settings) -> Reading {
    reading_counted(settings, ReaderCount::Known(1))
}

/// A shown [`Reading`] app whose loops start with `settings` and report
/// `readers`, once its loop runs and reports them.
fn reading_counted(settings: pipeline::Settings, readers: ReaderCount) -> Reading {
    reading_source(settings, readers, false)
}

/// As [`reading_counted`], with signals that keep the loop while the
/// count is unknown when `keep_unknown`.
fn reading_source(
    settings: pipeline::Settings,
    readers: ReaderCount,
    keep_unknown: bool,
) -> Reading {
    reading_finding(settings, readers, keep_unknown, Found::NoFaces)
}

/// As [`reading_source`], with a detector that finds what `found` says.
fn reading_finding(
    settings: pipeline::Settings,
    readers: ReaderCount,
    keep_unknown: bool,
    found: Found,
) -> Reading {
    let plain: fn(ReadingSource) -> Box<dyn LoopSource> = |source| Box::new(source);
    reading_wrapped(settings, (readers, keep_unknown, found), plain)
}

/// As [`reading_finding`], with the source `wrap` makes of the rig's.
fn reading_wrapped(
    settings: pipeline::Settings,
    found: (ReaderCount, bool, Found),
    wrap: fn(ReadingSource) -> Box<dyn LoopSource>,
) -> Reading {
    reading_saved(settings, found, wrap, (unsaved(), false, Arc::default()))
}

/// A shown [`Reading`] app on the default source, one known reader and one
/// face found, whose stored settings are `user` and whose installation has
/// a whole-frame picture when `whole_frame_picture`; its loops start with
/// what those settings give the loop. `user`'s style must ask for no
/// landmarks (see [`Found::OneFace`]).
fn reading_stored(user: UserSettings, whole_frame_picture: bool) -> Reading {
    reading_stored_into(user, whole_frame_picture, Arc::default())
}

/// As [`reading_stored`], its loops' covers recording into `built` the
/// picture their settings name.
fn reading_stored_into(user: UserSettings, whole_frame_picture: bool, built: Built) -> Reading {
    let plain: fn(ReadingSource) -> Box<dyn LoopSource> = |source| Box::new(source);
    let saved = Saved::new(user, CameraChoice::Automatic, None);
    let found = Found::OneFace {
        landmarker_asked: Arc::default(),
    };
    reading_saved(
        user.pipeline(whole_frame_picture),
        (ReaderCount::Known(1), false, found),
        plain,
        (saved, whole_frame_picture, built),
    )
}

/// As [`reading_wrapped`], with the app's stored settings, whether its
/// installation has a whole-frame picture, and where its covers record the
/// picture their settings name.
fn reading_saved(
    settings: pipeline::Settings,
    (readers, keep_unknown, found): (ReaderCount, bool, Found),
    wrap: fn(ReadingSource) -> Box<dyn LoopSource>,
    (saved, whole_frame_picture, built): (Saved, bool, Built),
) -> Reading {
    let count = Arc::new(Mutex::new(readers));
    let camera = CameraSlot::default();
    let driver = DriverSlot::default();
    let clock = Arc::new(AtomicU64::new(0));
    let source = wrap(ReadingSource {
        found,
        count: Arc::clone(&count),
        camera: Arc::clone(&camera),
        driver: Arc::clone(&driver),
        clock: Arc::clone(&clock),
        keep_unknown,
        reopens: None,
        built,
    });
    let keeper = spawn(source, settings);
    let strings = Strings::for_system(Locale::En, System::Macos);
    let language = english_start();
    let mut app = on_guard(App::new(
        keeper,
        strings,
        language,
        recording(System::Macos).0,
        None,
        saved,
        whole_frame_picture,
    ));
    let record = tray_on(&mut app);
    let ctx = themed();
    full(&ctx, &mut app, Some(true), false);
    let read = app
        .keeper
        .wait_for_view(|view| view.readers == readers, 100);
    assert!(read.is_some(), "the loop never reported its reader");
    Reading {
        app,
        count,
        camera,
        driver,
        clock,
        record,
        ctx,
    }
}

impl Reading {
    /// Delivers a synthetic frame captured at `millis`, the clock moved
    /// there first so the loop does not count it late.
    fn deliver(&self, millis: u64) {
        self.clock.fetch_max(millis, Ordering::SeqCst);
        let picture = FakePicture::marker(Layout::Bgra, loop_size());
        let mut camera = self.camera.lock().expect("the camera slot");
        let camera = camera.as_mut().expect("the camera is open");
        camera.deliver(&picture.picture(), at(millis));
    }

    /// Makes the virtual camera of the loop whose output last started
    /// refuse every frame from now on: each is dropped, not sent.
    fn refuse_frames(&self) {
        let driver = self.driver.lock().expect("the driver slot");
        driver.as_ref().expect("a virtual camera").set_room(false);
    }

    /// Gives the virtual camera of the loop whose output last started room
    /// again: it takes every frame from now on.
    fn take_frames(&self) {
        self.fake_driver().set_room(true);
    }

    /// The driver of the virtual camera of the loop whose output last
    /// started.
    fn fake_driver(&self) -> garim_vcam::fake::FakeDriver {
        let driver = self.driver.lock().expect("the driver slot");
        driver.clone().expect("a virtual camera")
    }

    /// Posts a capture error of `kind` into the running loop, as a backend
    /// does when its camera fails. Marked `Retry` so the loop's inference
    /// thread does not pause the rig's capture timeout before it reads the
    /// next delivered frame; the window reads only the kind.
    fn fail_capture(&self, kind: CaptureErrorKind) {
        let error = StageError {
            stage: Stage::Capture(kind),
            recovery: Recovery::Retry,
        };
        let mut camera = self.camera.lock().expect("the camera slot");
        camera.as_mut().expect("the camera is open").fail(error);
    }

    /// Sets the reader count and waits until the keeper reports it.
    fn readers(&self, count: ReaderCount) {
        *self.count.lock().expect("the count") = count;
        let seen = self
            .app
            .keeper
            .wait_for_view(|view| view.readers == count, 100);
        assert!(seen.is_some());
    }

    /// The tray's Quit, handled in a logic pass with `visible`.
    fn quit(&mut self, visible: Option<bool>) -> Vec<ViewportCommand> {
        self.record.borrow_mut().queued.push(TrayEvent::Quit);
        logic(&self.ctx, &mut self.app, visible, false)
    }
}

fn now() -> (Instant, SystemTime) {
    (Instant::now(), SystemTime::now())
}

fn screen() -> Rect {
    Rect::from_min_size(
        Pos2::ZERO,
        vec2(tokens::size::WINDOW_WIDTH, tokens::WINDOW_HEIGHT),
    )
}

/// Input for one pass: the window's visibility as eframe reports it
/// (`Some(false)` minimised), a close request, and `events`.
fn input(visible: Option<bool>, close: bool, events: Vec<Event>) -> RawInput {
    input_focused(visible, close, None, events)
}

/// [`input`] with the window's focus as the system reports it (`None`: it
/// cannot tell).
fn input_focused(
    visible: Option<bool>,
    close: bool,
    focused: Option<bool>,
    events: Vec<Event>,
) -> RawInput {
    let (minimized, occluded) = match visible {
        Some(true) => (Some(false), Some(false)),
        Some(false) => (Some(true), Some(false)),
        None => (None, None),
    };
    let info = ViewportInfo {
        minimized,
        occluded,
        focused,
        events: if close {
            vec![ViewportEvent::Close]
        } else {
            Vec::new()
        },
        ..ViewportInfo::default()
    };
    RawInput {
        screen_rect: Some(screen()),
        events,
        viewports: std::iter::once((ViewportId::ROOT, info)).collect(),
        ..RawInput::default()
    }
}

/// A logic-only pass; the commands it sent, in order.
fn logic(
    ctx: &egui::Context,
    app: &mut App,
    visible: Option<bool>,
    close: bool,
) -> Vec<ViewportCommand> {
    let output = ctx.run_logic(&input(visible, close, Vec::new()), |ctx| {
        app.on_logic(ctx, Instant::now());
    });
    output
        .viewport_commands
        .get(&ViewportId::ROOT)
        .cloned()
        .unwrap_or_default()
}

/// A full pass, `logic` then `ui` as eframe runs them; the commands sent.
fn full(
    ctx: &egui::Context,
    app: &mut App,
    visible: Option<bool>,
    close: bool,
) -> Vec<ViewportCommand> {
    let mut output = ctx.run_ui(input(visible, close, Vec::new()), |ui| app.both(ui));
    output.textures_delta.clear();
    output
        .viewport_output
        .remove(&ViewportId::ROOT)
        .map(|viewport| viewport.commands)
        .unwrap_or_default()
}

impl App {
    fn draw_once(&mut self, ctx: &egui::Context) {
        frame(ctx, Vec::new(), |ui| {
            self.draw(ui, now());
        });
    }

    /// `logic` then `ui`, as one full pass of eframe.
    fn both(&mut self, ui: &mut Ui) {
        self.both_at(ui, Instant::now());
    }

    /// [`App::both`] with the pass's time `at`, for the tests that need a
    /// time they control.
    fn both_at(&mut self, ui: &mut Ui, at: Instant) {
        self.on_logic(ui.ctx(), at);
        self.on_ui(ui, (at, SystemTime::now()));
    }
}

/// The tree of the second of two passes of `ui`: egui lays a newly shown
/// area (the dialog's) out invisibly on its first pass.
fn shown_twice(ctx: &egui::Context, mut ui: impl FnMut(&mut Ui)) -> Tree {
    frame(ctx, Vec::new(), &mut ui);
    frame(ctx, Vec::new(), &mut ui)
}

/// Every delay asked of the context's repaint from now on.
fn repaints(ctx: &egui::Context) -> Arc<Mutex<Vec<Duration>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    ctx.set_repaint_observer(move |info| sink.lock().expect("the list").push(info.delay));
    seen
}

fn asked(seen: &Mutex<Vec<Duration>>, delay: Duration) -> bool {
    seen.lock().expect("the list").contains(&delay)
}

/// The commands that show the window and bring it forward, in order.
fn show_commands() -> Vec<ViewportCommand> {
    vec![
        ViewportCommand::Minimized(false),
        ViewportCommand::Visible(true),
        ViewportCommand::Focus,
    ]
}

/// Whether `sent` brings the window forward, the three in order.
fn brought_forward(sent: &[ViewportCommand]) -> bool {
    let wanted = show_commands();
    let picked: Vec<_> = sent
        .iter()
        .filter(|c| wanted.contains(c))
        .cloned()
        .collect();
    picked == wanted
}

/// The tray's last glyph and sentence.
fn last(record: &RefCell<Record>) -> Option<(Glyph, String)> {
    let record = record.borrow();
    let shown = record.shown.last()?;
    Some((shown.glyph, shown.sentence.clone()))
}

/// Waits until `starts` reaches `count`, then for one more keeper turn;
/// the count at the end.
fn settle(app: &App, starts: &AtomicU64, count: u64) -> u64 {
    app.keeper
        .wait_for_view(|_| starts.load(Ordering::SeqCst) >= count, 100);
    assert!(app.keeper.wait_for_turn(GUARD));
    starts.load(Ordering::SeqCst)
}

/// The text of the badge that labels the preview's image node.
fn badge_of(tree: &Tree) -> Option<String> {
    let image = tree.of_role(Role::Image)?;
    let first = image.labelled_by().first()?;
    let node = tree.node(*first)?;
    node.value().or(node.label()).map(str::to_owned)
}

/// The viewport commands one pass of [`App::draw`] sends with `events`.
fn commands(ctx: &egui::Context, app: &mut App, events: Vec<Event>) -> Vec<ViewportCommand> {
    let mut output = ctx.run_ui(input(None, false, events), |ui| {
        app.draw(ui, now());
    });
    output.textures_delta.clear();
    output
        .viewport_output
        .remove(&ViewportId::ROOT)
        .map(|viewport| viewport.commands)
        .unwrap_or_default()
}

// The window as before the tray.

#[test]
fn the_window_installs_the_theme_its_parts_carry() {
    // The fallback and the forced theme differ (or no theme is forced), so an
    // `install_theme` that passed one for the other would fail here.
    let pairs = [
        (egui::Theme::Light, Some(egui::Theme::Dark)),
        (egui::Theme::Dark, Some(egui::Theme::Light)),
        (egui::Theme::Light, None),
        (egui::Theme::Dark, None),
    ];
    for (fallback, forced) in pairs {
        let parts = Parts {
            strings: Strings::for_system(Locale::En, System::Linux),
            system_languages: Vec::new(),
            source: Box::new(NoCamera {
                starts: Arc::new(AtomicU64::new(0)),
                kind: CaptureErrorKind::Other,
            }),
            user: UserSettings::default(),
            camera: CameraChoice::Automatic,
            save_path: None,
            fallback_theme: fallback,
            forced_theme: forced,
            start: StartScreen::Main,
            whole_frame_picture: false,
            backgrounds: None,
            own: None,
            own_refused: None,
            has_segmenter: false,
            guide: crate::settings::Guide::Done,
            access: CameraAccess::granted(),
            driver: DriverSetupSeam::not_applicable(),
            updates: UpdateSeam::unavailable(),
            install_shown: None,
            restart: RestartSeam::never(),
            event_loop_hook: None,
            starts_unseen: false,
            update_start: None,
        };
        let ctx = egui::Context::default();
        install_theme(&ctx, &parts);
        assert_eq!(ctx.options(|o| o.fallback_theme), fallback);
        let preference = forced.map_or(egui::ThemePreference::System, egui::ThemePreference::from);
        assert_eq!(ctx.options(|o| o.theme_preference), preference);
    }
}

/// The fill of the first filled rectangle `tree` paints: the window's own,
/// which `chrome::frame` paints before anything else.
fn first_filled_rect(tree: &Tree) -> Option<Color32> {
    let mut found = None;
    each_shape(tree, &mut |shape| {
        if let egui::Shape::Rect(rect) = shape
            && rect.fill != Color32::TRANSPARENT
            && found.is_none()
        {
            found = Some(rect.fill);
        }
    });
    found
}

/// On macOS the window is opaque: a pass that paints nothing shows the
/// clear colour, which is the window's own fill in either theme.
#[test]
fn on_macos_the_window_clears_to_its_own_fill() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let ctx = themed();
        ctx.set_theme(theme);
        let mut app = app(System::Macos);
        let tree = pass_of(&ctx, &mut app);
        let colour = eframe::App::clear_color(&app, &ctx.global_style().visuals);
        let basement = tokens::palette(theme).bg_layer_basement.color32();
        assert_eq!(colour, basement.to_normalized_gamma_f32(), "{theme:?}");
        assert_eq!(colour[3], 1.0, "{theme:?}");
        let fill = first_filled_rect(&tree).expect("the window's fill");
        assert_eq!(colour, fill.to_normalized_gamma_f32(), "{theme:?}");
    }
    // The theme left to follow the system, which reports dark.
    let ctx = themed();
    let input = RawInput {
        system_theme: Some(egui::Theme::Dark),
        ..RawInput::default()
    };
    let mut output = ctx.run_ui(input, |_| {});
    output.textures_delta.clear();
    let app = app(System::Macos);
    let colour = eframe::App::clear_color(&app, &ctx.global_style().visuals);
    let dark = tokens::DARK.bg_layer_basement.color32();
    assert_eq!(colour, dark.to_normalized_gamma_f32());
}

/// On Windows and Linux the window is transparent outside its rounded
/// fill, and a pass that paints nothing shows nothing.
#[test]
fn on_windows_and_linux_the_window_clears_to_transparent() {
    for system in [System::Windows, System::Linux] {
        let app = app(system);
        for visuals in [egui::Visuals::light(), egui::Visuals::dark()] {
            let colour = eframe::App::clear_color(&app, &visuals);
            assert_eq!(colour, [0.0; 4], "{system:?}");
        }
    }
}

/// A full pass with the window shown and focused, and a close request
/// when `close`; the shapes it painted.
fn full_shapes(ctx: &egui::Context, app: &mut App, close: bool) -> Vec<egui::epaint::ClippedShape> {
    let input = input_focused(Some(true), close, Some(true), Vec::new());
    let mut output = ctx.run_ui(input, |ui| app.both_at(ui, Instant::now()));
    output.textures_delta.clear();
    output.shapes
}

/// A hidden window's pass and a launching window's pass paint nothing, so
/// what they show is the clear colour alone. This pins what the clear
/// colour relies on.
#[test]
fn a_hidden_or_launching_window_paints_nothing() {
    for system in SYSTEMS {
        let ctx = themed();
        let mut hidden = app(system);
        hidden.hidden = true;
        let tree = pass_of(&ctx, &mut hidden);
        assert_eq!(tree.shapes.len(), 0, "hidden {system:?}");
        let mut rig = restarting_on(
            themed(),
            app(system),
            DriverSetup::ApprovedNotVisible,
            false,
        );
        rig.app.attempt = Attempt::Launching;
        rig.app.launch_deadline = Some(rig.at(60_000));
        let tree = rig.drawn_tree(0);
        assert_eq!(tree.shapes.len(), 0, "launching {system:?}");
    }
}

/// The pass that hides the window, by a close to the tray or by the
/// restart rule, paints nothing: on macOS it shows the window's fill, not
/// black. This pins what the clear colour relies on.
#[test]
fn the_pass_that_hides_paints_nothing_over_the_clear_colour() {
    let ctx = themed();
    let mut app = app(System::Macos);
    // Without a tray a close quits, and that pass is drawn.
    tray_on(&mut app);
    assert!(
        !full_shapes(&ctx, &mut app, false).is_empty(),
        "the main view"
    );
    let shapes = full_shapes(&ctx, &mut app, true);
    assert!(app.hidden, "the close hid the window");
    assert_eq!(shapes.len(), 0, "the close's pass");
    let mut rig = restarting();
    let tree = rig.drawn_tree(0);
    assert_eq!(rig.script.launches(), 1, "the premise: fired");
    assert_eq!(tree.shapes.len(), 0, "the restart's pass");
}

#[test]
fn the_window_asks_for_no_system_font_fallback() {
    for system in SYSTEMS {
        let options = native_options(system, &Strings::for_system(Locale::En, system));
        assert!(!options.system_font_fallback, "{system:?}");
        assert!(!options.persist_window, "{system:?}");
    }
}

#[test]
fn the_app_draws_the_bar_and_the_main_view_from_one_pass() {
    let mut app = app(System::Windows);
    let ctx = themed();
    let mut shown = None;
    let tree = frame(&ctx, Vec::new(), |ui| shown = Some(app.draw(ui, now())));
    let shown = shown.expect("a pass ran");
    let strings = &app.strings;
    // A label carries its text as its value.
    let name_text = strings.label("window-app-name");
    let name = tree
        .nodes
        .iter()
        .find(|node| node.value().or(node.label()) == Some(name_text.as_str()))
        .expect("no bar");
    let image = tree.of_role(Role::Image).expect("no preview block");
    assert!(bounds(name).bottom() <= bounds(image).top());
    // The badge that labels the preview is the pass's own.
    assert_eq!(badge_of(&tree), Some(strings.text(&shown.view.badge)));
}

/// A pass the failing source never produces, from `facts`.
fn output_of(facts: Facts, strip_shown: bool) -> PassOutput {
    PassOutput {
        view: window_view(&facts),
        strip_shown,
        texture: None,
        facts,
    }
}

/// A live loop whose covered picture an application reads.
fn covered_facts() -> Facts {
    Facts {
        liveness: Liveness::Live,
        picture: Some(PolicyOutput::Covered),
        composed: Some(PolicyOutput::Covered),
        published: Some(PolicyOutput::Covered),
        readers: Readers::Reading,
        reader_lately: false,
        session: SessionState::Owner,
        capture_error: None,
        inference_failed: false,
        start_failed: false,
        transport_start_failed: false,
        refused_long: false,
        normal_camera_in_use: false,
        garim_camera_app: None,
        normal_camera_app: None,
        start_failure: None,
        stopped_on_detector: false,
        camera_unavailable: false,
        camera_silent: false,
        can_reopen: false,
        reopening: false,
        access: None,
        loop_exists_or_starting: true,
        cameras_listed: 0,
        chosen_camera_not_found: false,
        camera_outdated: false,
        mask_note: None,
        background_note: None,
        guide: false,
        own_note: None,
    }
}

/// The view of `facts` with the camera group hidden, as these tests need
/// it unless they say otherwise.
fn window_view(facts: &Facts) -> crate::view_model::StateView {
    crate::view_model::window_view(facts, false)
}

#[test]
fn the_window_paints_exactly_the_pass_it_was_given() {
    for system in SYSTEMS {
        let strings = Strings::for_system(Locale::En, system);
        let shown = output_of(covered_facts(), false);
        let (user, mut pictures) = (UserSettings::default(), EmojiPictures::new());
        let tree = frame(&themed(), Vec::new(), |ui| {
            paint(
                ui,
                system,
                &strings,
                &shown,
                ((&user, Covering::On), (&mut pictures, &OwnRow::default())),
                (false, false, true),
            );
        });
        let expected = strings.text(&shown.view.badge);
        assert_eq!(badge_of(&tree), Some(expected), "{system:?}");
    }
}

/// With no retry, a failed start is tried again only after the window's demand ended
/// (`keeper::may_start`), so a retry on the next pass shows that `logic`
/// ended it; with `None` or `Some(true)` it does not.
#[test]
fn logic_on_a_window_that_is_not_visible_ends_the_demand() {
    let ctx = themed();
    for (visible, retried) in [(Some(false), true), (None, false), (Some(true), false)] {
        let (mut app, starts) = counted(System::Windows);
        app.draw_once(&ctx);
        assert_eq!(settle(&app, &starts, 1), 1, "{visible:?}");
        logic(&ctx, &mut app, visible, false);
        assert!(app.keeper.wait_for_turn(GUARD));
        app.draw_once(&ctx);
        let expected = if retried { 2 } else { 1 };
        assert_eq!(settle(&app, &starts, expected), expected, "{visible:?}");
    }
}

/// `logic` runs while the window is hidden too, so it must never count as
/// a pass: the keeper is told nothing that starts a loop.
#[test]
fn logic_never_counts_as_a_shown_window() {
    let mut app = app(System::Windows);
    let ctx = themed();
    for visible in [Some(true), None, Some(false)] {
        logic(&ctx, &mut app, visible, false);
        assert!(app.keeper.wait_for_turn(GUARD));
        let view = app.keeper.view();
        assert_eq!(view.start_error, None, "{visible:?}: a start was tried");
    }
    // The control: a full pass does start one (which fails here).
    app.draw_once(&themed());
    let started = app
        .keeper
        .wait_for_view(|view| view.start_error.is_some(), 100);
    assert!(started.is_some());
}

#[test]
fn a_close_click_sends_the_close_command() {
    let mut app = app(System::Linux);
    let ctx = themed();
    let tree = frame(&ctx, Vec::new(), |ui| {
        app.draw(ui, now());
    });
    let label = app.strings.label("window-close");
    let at = bounds(tree.named(&label).expect("no close button")).center();
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut sent = Vec::new();
    for events in [vec![Event::PointerMoved(at)], vec![button(true)]] {
        sent.extend(commands(&ctx, &mut app, events));
    }
    assert!(!sent.contains(&ViewportCommand::Close), "{sent:?}");
    sent.extend(commands(&ctx, &mut app, vec![button(false)]));
    assert!(sent.contains(&ViewportCommand::Close), "{sent:?}");
}

// Closing and hiding.

#[test]
fn close_with_a_tray_hides_and_ends_the_demand_in_the_same_pass() {
    let ctx = themed();
    let (mut app, starts) = counted(System::Macos);
    tray_on(&mut app);
    full(&ctx, &mut app, Some(true), false);
    assert_eq!(settle(&app, &starts, 1), 1);
    let sent = logic(&ctx, &mut app, Some(true), true);
    assert!(sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
    assert!(sent.contains(&ViewportCommand::Visible(false)), "{sent:?}");
    assert!(app.hidden);
    // With no retry, only an end of the demand re-arms the failed start
    // (`keeper::may_start`), and the lease has not lapsed: a pass of the
    // preview now tries again only if hiding ended the demand at once.
    assert!(app.keeper.wait_for_turn(GUARD));
    app.draw_once(&ctx);
    assert_eq!(settle(&app, &starts, 2), 2);
}

#[test]
fn close_without_a_tray_quits() {
    let ctx = themed();
    let failed = || tray_from(Err(NoTray::Failed));
    let elsewhere = || tray_from(Err(NoTray::NotOnThisSystem));
    for (case, tray) in [
        ("none", None),
        ("failed", failed()),
        ("no tray", elsewhere()),
    ] {
        let mut app = app(System::Macos);
        app.tray = tray;
        for visible in [Some(true), Some(false)] {
            let sent = logic(&ctx, &mut app, visible, true);
            assert!(!sent.contains(&ViewportCommand::CancelClose), "{case}");
            // The close goes ahead; the window leaves the screen for the
            // quit's wait, without counting as hidden to the tray.
            assert!(sent.contains(&ViewportCommand::Visible(false)), "{case}");
            assert!(!app.hidden && app.quitting, "{case}");
        }
    }
}

/// A tray that cannot tell whether its icon is on screen (Windows) could
/// leave a hidden window unreachable, so closing quits as with none.
#[test]
fn closing_quits_when_the_tray_presence_is_unknown() {
    let ctx = themed();
    let mut app = app(System::Windows);
    tray_on(&mut app).borrow_mut().unknown = true;
    for visible in [Some(true), Some(false)] {
        let sent = logic(&ctx, &mut app, visible, true);
        assert!(!sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
        assert!(sent.contains(&ViewportCommand::Visible(false)), "{sent:?}");
        assert!(!app.hidden && app.quitting);
    }
}

#[test]
fn a_close_request_in_a_logic_only_pass_hides() {
    let ctx = themed();
    let mut app = app(System::Macos);
    tray_on(&mut app);
    let sent = logic(&ctx, &mut app, Some(false), true);
    assert!(sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
    assert!(sent.contains(&ViewportCommand::Visible(false)), "{sent:?}");
    assert!(app.hidden);
}

/// A [`Scripted`] app with a tray whose first loop runs (its output held
/// at `held` when given), with one known reader, shown; the step sender,
/// kept so that no later start fails for want of a step.
fn scripted_running(
    held: Option<std::sync::mpsc::Receiver<()>>,
) -> (Reading, std::sync::mpsc::Sender<Step>) {
    let (mut run, steps, _) = scripted(System::Macos, settings());
    let step = held.map_or(Step::Start, Step::StartHeld);
    steps.send(step).expect("sent");
    show(&mut run);
    await_running(&run);
    (run, steps)
}

/// The loop's camera is closed: its slot is empty.
fn camera_closed(run: &Reading) -> bool {
    run.camera.lock().expect("the camera slot").is_none()
}

#[test]
fn a_close_that_quits_begins_the_stop_and_hides_the_window() {
    let (mut run, _steps) = scripted_running(None);
    run.app.tray = None;
    let sent = logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(sent.contains(&ViewportCommand::Visible(false)), "{sent:?}");
    assert!(!sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
    assert!(run.app.quitting && !run.app.hidden);
    // Without `on_exit`: the shown window and the reader would keep the
    // loop, so only the quit the close began stops it.
    await_view(&run, |view| view.phase == crate::keeper::Phase::Idle);
    assert!(camera_closed(&run), "the camera is open");
}

#[test]
fn a_close_that_hides_begins_no_stop() {
    let (mut run, _steps) = scripted_running(None);
    let sent = logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
    assert!(run.app.hidden && !run.app.quitting);
    // The keeper still turns, and the reader keeps the loop running.
    assert!(run.app.keeper.wait_for_turn(GUARD), "the keeper ended");
    assert_eq!(run.app.keeper.view().phase, crate::keeper::Phase::Running);
    assert!(!camera_closed(&run), "the camera was closed");
}

#[test]
fn on_exit_returns_only_after_the_loop_stopped() {
    let (mut run, _steps) = scripted_running(None);
    eframe::App::on_exit(&mut run.app, None);
    // No wait after the return: the stop has run to its end.
    assert_eq!(run.app.keeper.view().phase, crate::keeper::Phase::Idle);
    assert!(camera_closed(&run), "the camera is open");
}

#[test]
fn on_exit_gives_up_at_its_bound_and_has_written_the_settings() {
    let scratch = Scratch::new("exit-held");
    let (release, held) = std::sync::mpsc::channel();
    let (mut run, _steps) = scripted_running(Some(held));
    let path = Some(scratch.file());
    run.app.saved = Saved::new(UserSettings::default(), CameraChoice::Automatic, path);
    run.app.choose(styled(CoverStyle::Emoji), later());
    run.app.exit_wait = Duration::from_millis(100);
    // The output thread waits at its gate, so the stop's join is held.
    let began = Instant::now();
    let warned = warnings_during(|| eframe::App::on_exit(&mut run.app, None));
    let took = began.elapsed();
    let phase = run.app.keeper.view().phase;
    // At once: the held output thread gives up after its guard.
    drop(release);
    // The one real duration asserted in these tests: far above the field's
    // 100 ms and far below the product's 3 s and the tests' 5 s, so an
    // `on_exit` that ignores its field fails here.
    assert!(took < Duration::from_secs(2), "on_exit took {took:?}");
    assert_eq!(warned, 1, "the give-up was not said");
    assert_ne!(phase, crate::keeper::Phase::Idle, "the stop was not held");
    assert_eq!(written(&scratch.file()), Some(styled(CoverStyle::Emoji)));
}

/// The system may still deliver full passes to a hidden window; none of
/// them counts as the window being shown, so no loop is ever started.
#[test]
fn a_pass_while_hidden_does_not_renew_the_lease() {
    let ctx = themed();
    let (mut app, starts) = counted(System::Macos);
    tray_on(&mut app);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    for visible in [Some(true), None, Some(true)] {
        full(&ctx, &mut app, visible, false);
    }
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(app.keeper.view().start_error, None);
}

/// The app's own path to the lease: a drawn pass tells the keeper the
/// window is shown with the pass's time (`on_ui`, the preview's pass,
/// `keeper.shown`), logic-only passes do not renew it, and once the
/// default lease has lapsed the keeper ends the window's demand, so the
/// next drawn pass makes a new one and the failed start is tried again.
/// The keeper's clock and every pass are dated `base + offset`, which only
/// the test moves. A clock frozen between the test's moves is safe here
/// because this rig has no reader: neither the reader-start spacing nor
/// the start allowance is consulted.
#[test]
fn a_window_whose_passes_stop_ends_its_demand_after_the_lease() {
    let base = Instant::now();
    let offset = Arc::new(Mutex::new(Duration::ZERO));
    let clock = Arc::clone(&offset);
    let at = move || base + *clock.lock().expect("the offset");
    let timing = Timing {
        now: Arc::new(at.clone()),
        ..Timing::default()
    };
    let (mut app, starts) = counted_on(timing);
    let ctx = themed();
    drawn_at(&ctx, &mut app, at());
    assert_eq!(settle(&app, &starts, 1), 1);
    // Inside the lease, another drawn pass changes nothing.
    drawn_at(&ctx, &mut app, at());
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 1, "started inside the lease");
    // Logic-only passes dated past the lease, made before the keeper's
    // clock gets there so that one which renewed the lease would surely be
    // seen before the lapse.
    let later = base + PASS_LEASE + TICK;
    for visible in [None, Some(true)] {
        logic_at(&ctx, &mut app, visible, later);
    }
    *offset.lock().expect("the offset") = PASS_LEASE + TICK;
    assert!(app.keeper.wait_for_turn(GUARD));
    drawn_at(&ctx, &mut app, later);
    assert_eq!(settle(&app, &starts, 2), 2, "the lapse ended no demand");
}

/// The keeper judges the lapse by its own lease, not by [`PASS_LEASE`]: on
/// a lease twice the default, a pass after the default has run out still
/// finds the window's demand standing, so the failed start is not tried
/// again. On the same clock as
/// `a_window_whose_passes_stop_ends_its_demand_after_the_lease`.
#[test]
fn a_longer_lease_keeps_the_demand_past_the_default() {
    let base = Instant::now();
    let offset = Arc::new(Mutex::new(Duration::ZERO));
    let clock = Arc::clone(&offset);
    let at = move || base + *clock.lock().expect("the offset");
    let timing = Timing {
        now: Arc::new(at.clone()),
        pass_lease: 2 * PASS_LEASE,
        ..Timing::default()
    };
    let (mut app, starts) = counted_on(timing);
    let ctx = themed();
    drawn_at(&ctx, &mut app, at());
    assert_eq!(settle(&app, &starts, 1), 1);
    *offset.lock().expect("the offset") = PASS_LEASE + TICK;
    assert!(app.keeper.wait_for_turn(GUARD));
    drawn_at(&ctx, &mut app, at());
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(
        starts.load(Ordering::SeqCst),
        1,
        "lapsed at the default lease"
    );
}

/// Every pass reports the interface thread alive, and only a drawn one
/// renews the window's demand: under a stall bound, a drawn pass and then
/// passes of `logic` alone, 0.25 s apart for over a lease, end the demand
/// (the next drawn pass tries the failed start again). A `logic` that did
/// not report would leave the window shown until the bound. On a clock
/// only the test moves, as
/// `a_window_whose_passes_stop_ends_its_demand_after_the_lease`.
#[test]
fn every_pass_reports_alive_and_only_a_drawn_one_renews() {
    let base = Instant::now();
    let offset = Arc::new(Mutex::new(Duration::ZERO));
    let clock = Arc::clone(&offset);
    let at = move || base + *clock.lock().expect("the offset");
    let timing = Timing {
        now: Arc::new(at.clone()),
        pass_lease: PASS_LEASE,
        stall_bound: Some(Duration::from_secs(60)),
        ..Timing::default()
    };
    let (mut app, starts) = counted_on(timing);
    let ctx = themed();
    drawn_at(&ctx, &mut app, at());
    assert_eq!(settle(&app, &starts, 1), 1);
    for _ in 0..5 {
        *offset.lock().expect("the offset") += Duration::from_millis(250);
        logic_at(&ctx, &mut app, None, at());
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    drawn_at(&ctx, &mut app, at());
    assert_eq!(settle(&app, &starts, 2), 2, "the passes renewed the demand");
}

/// The keeper is spawned with this system's stall bound and reader-wait
/// bounds: the one call each of `platform::stall_bound`,
/// `platform::reader_gone_after` and `platform::reader_unknown_after`
/// outside tests is in [`run`]'s spawn, given [`platform::SYSTEM`]. The
/// values per system are pinned by `the_stall_bound_is_for_windows_only`
/// and `the_reader_wait_bounds_by_system`. Read by lines, so it holds for
/// a checkout with either line ending; both are checked.
#[test]
fn the_app_gives_the_keeper_the_systems_stall_bound() {
    for ending in ["\n", "\r\n"] {
        let with = |text: &str| text.replace("\r\n", "\n").replace('\n', ending);
        let calls = [
            concat!("platform::stall", "_bound("),
            concat!("platform::reader_gone", "_after("),
            concat!("platform::reader_unknown", "_after("),
        ];
        for call in calls {
            assert_eq!(calls_outside_tests(call, &with), 1, "{call} outside tests");
        }
        the_timing_reaches_the_spawn(&compact_outside_tests(&with(include_str!("../app.rs"))));
    }
}

/// The lock watch is started in [`run`]'s creator, once outside tests,
/// after the keeper is spawned (it is given the keeper's lock handle), and
/// the app keeps it for its life. This source-text test is the ONLY guard
/// of that wiring: the watch itself is tested in `platform::lock_watch`,
/// and it reaches the session service only on Windows. Read by lines, so
/// it holds for a checkout with either line ending; both are checked.
#[test]
fn the_app_starts_the_lock_watch_where_it_spawns_the_keeper() {
    for ending in ["\n", "\r\n"] {
        let with = |text: &str| text.replace("\r\n", "\n").replace('\n', ending);
        let call = concat!("platform::watch", "_lock(");
        assert_eq!(calls_outside_tests(call, &with), 1, "{call} outside tests");
        let file = compact_outside_tests(&with(include_str!("../app.rs")));
        let start = file.find("pubfnrun(").expect("run");
        let body = &file[start..];
        let body = &body[..body.find("Ok(Box::new(app))").expect("the app")];
        let steps = [
            "keeper_and_saved(stored,",
            "letlock=keeper.lock_handle();",
            concat!(
                "letlock_watch=platform::watch",
                "_lock(Box::new(move|locked|lock.set_locked(locked)));"
            ),
            "app.lock_watch=lock_watch;",
        ];
        let at: Vec<usize> = steps
            .iter()
            .map(|step| {
                body.find(step)
                    .unwrap_or_else(|| panic!("{step} in {body}"))
            })
            .collect();
        assert!(at.is_sorted(), "{at:?} in {body}");
    }
}

/// Only Windows has a lock watch.
#[cfg(not(windows))]
#[test]
fn there_is_no_lock_watch_off_windows() {
    assert!(platform::watch_lock(Box::new(|_| {})).is_none());
}

/// Every line with its comment cut, joined with no white space, up to the
/// first `#[cfg(test)]`.
fn compact_outside_tests(text: &str) -> String {
    let compact: String = text
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    compact
        .split("#[cfg(test)]")
        .next()
        .unwrap_or("")
        .to_owned()
}

/// How often `call` occurs outside tests in the crate's sources, each read
/// through `with`.
fn calls_outside_tests(call: &str, with: &dyn Fn(&str) -> String) -> usize {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut pending = vec![root];
    let mut count = 0;
    while let Some(path) = pending.pop() {
        if path.is_dir() {
            let entries = fs::read_dir(&path).expect("the directory");
            pending.extend(entries.map(|entry| entry.expect("an entry").path()));
        } else if path.extension().is_some_and(|ext| ext == "rs") && !path.ends_with("tests.rs") {
            let text = fs::read_to_string(&path).expect("the source");
            count += compact_outside_tests(&with(&text)).matches(call).count();
        }
    }
    count
}

/// In `file` (compacted): [`run`] builds the keeper's `Timing` from the
/// three platform values and hands it to `keeper_and_saved`, which spawns
/// the keeper with it.
fn the_timing_reaches_the_spawn(file: &str) {
    let start = file.find("pubfnrun(").expect("run");
    let length = file[start..].find("Box::new(app)").expect("the app");
    // rustfmt adds a trailing comma when it wraps the arguments.
    let body = file[start..start + length].replace(",)", ")");
    let timing = concat!(
        "lettiming=Timing{stall_bound:platform::stall",
        "_bound(platform::SYSTEM),reader_gone_after:platform::reader_gone",
        "_after(platform::SYSTEM),reader_unknown_after:platform::reader_unknown",
        "_after(platform::SYSTEM),..Timing::default()};"
    );
    let timing_at = body.find(timing).expect(&body);
    let spawn_at = body.find("keeper_and_saved(stored,").expect(&body);
    assert!(timing_at < spawn_at, "{body}");
    assert!(body[spawn_at..].contains(",timing)?;"), "{body}");
    // `keeper_and_saved` hands that timing to the keeper's spawn.
    let start = file.find("fnkeeper_and_saved(").expect("keeper_and_saved");
    let spawned = &file[start..];
    let spawned = &spawned[..spawned.find("Ok((keeper").expect("its end")];
    let spawn = "Keeper::spawn_with(source,settings,camera.clone(),timing)?;";
    assert!(spawned.contains(spawn), "{spawned}");
}

/// An app on a [`NoCamera`] source whose keeper runs with `timing`, and the
/// source's start count.
fn counted_on(timing: Timing) -> (App, Arc<AtomicU64>) {
    let starts = Arc::new(AtomicU64::new(0));
    let source = Box::new(NoCamera {
        starts: Arc::clone(&starts),
        kind: CaptureErrorKind::Other,
    });
    let camera = crate::keeper::CameraChoice::Automatic;
    let keeper = Keeper::spawn_with(source, settings(), camera, timing).expect("the keeper starts");
    let strings = Strings::for_system(Locale::En, System::Macos);
    let desktop = recording(System::Macos).0;
    let app = on_guard(App::new(
        keeper,
        strings,
        english_start(),
        desktop,
        None,
        unsaved(),
        false,
    ));
    (app, starts)
}

/// A drawn pass of a visible window dated `when`.
fn drawn_at(ctx: &egui::Context, app: &mut App, when: Instant) {
    let input = input(Some(true), false, Vec::new());
    let mut output = ctx.run_ui(input, |ui| app.both_at(ui, when));
    output.textures_delta.clear();
}

/// A start that failed neither shows a hidden window again nor, through
/// the hidden passes, starts again. The start is settled while the window
/// is still shown: the keeper keeps a state, not events, so a window
/// hidden before the keeper looked would have started nothing at all. The
/// last assertion catches a hidden pass that leaves the window counted as
/// shown when it ends; a call that the same pass undoes is not seen.
#[test]
fn hidden_survives_a_failed_start() {
    let (ctx, mut app, _, starts) = started_then_hidden();
    let mut sent = Vec::new();
    for _ in 0..3 {
        sent.extend(logic(&ctx, &mut app, Some(false), false));
        sent.extend(full(&ctx, &mut app, Some(true), false));
    }
    assert!(app.hidden);
    assert!(!sent.contains(&ViewportCommand::Visible(true)), "{sent:?}");
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
}

#[test]
fn close_after_open_hides_again() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    logic(&ctx, &mut app, Some(true), true);
    record.borrow_mut().queued.push(TrayEvent::Open);
    logic(&ctx, &mut app, Some(false), false);
    assert!(!app.hidden);
    let sent = logic(&ctx, &mut app, Some(true), true);
    assert!(sent.contains(&ViewportCommand::Visible(false)), "{sent:?}");
    assert!(app.hidden);
}

// The tray's Open.

#[test]
fn the_trays_open_shows_the_window_and_ends_the_hidden_state() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    record.borrow_mut().queued.push(TrayEvent::Open);
    let seen = repaints(&ctx);
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(brought_forward(&sent), "{sent:?}");
    assert!(!app.hidden);
    assert!(asked(&seen, Duration::ZERO), "no repaint asked for");
}

#[test]
fn an_open_while_shown_only_brings_it_forward() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    record.borrow_mut().queued.push(TrayEvent::Open);
    let sent = logic(&ctx, &mut app, Some(true), false);
    assert!(brought_forward(&sent), "{sent:?}");
    for unwanted in [
        ViewportCommand::Visible(false),
        ViewportCommand::CancelClose,
        ViewportCommand::Close,
    ] {
        assert!(!sent.contains(&unwanted), "{sent:?}");
    }
    assert!(!app.hidden && !app.quitting);
}

// Opening Garim again while it runs (`platform::on_reopen`).

/// Gives `app` a fresh receiver of the reopen notices; its sender, which
/// stands for the platform hook's callback.
fn opened_again_on(app: &mut App) -> std::sync::mpsc::Sender<()> {
    let (sender, receiver) = std::sync::mpsc::channel();
    app.opened_again = receiver;
    sender
}

#[test]
fn a_reopen_shows_a_hidden_window_on_the_main_screen() {
    let ctx = themed();
    let mut app = app(System::Macos);
    tray_on(&mut app);
    let opened = opened_again_on(&mut app);
    app.set_screen(&ctx, Screen::Settings);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden && app.screen == Screen::Settings);
    opened.send(()).expect("the receiver");
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(brought_forward(&sent), "{sent:?}");
    assert!(!app.hidden);
    assert_eq!(app.screen, Screen::Main);
}

/// A visible window on Settings stays there: no main-screen pass, so the
/// keeper is asked for no loop.
#[test]
fn a_reopen_brings_a_visible_window_forward_where_it_is() {
    let ctx = themed();
    let (mut app, starts) = counted(System::Macos);
    tray_on(&mut app);
    let opened = opened_again_on(&mut app);
    app.set_screen(&ctx, Screen::Settings);
    full(&ctx, &mut app, Some(true), false);
    opened.send(()).expect("the receiver");
    let sent = full(&ctx, &mut app, Some(true), false);
    assert_eq!(sent, show_commands());
    assert_eq!(app.screen, Screen::Settings);
    full(&ctx, &mut app, Some(true), false);
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0, "a loop was asked for");
}

/// eframe reports a minimised window as not visible; it is not hidden.
#[test]
fn a_reopen_un_minimises_a_window_where_it_is() {
    let ctx = themed();
    let mut app = app(System::Macos);
    tray_on(&mut app);
    let opened = opened_again_on(&mut app);
    app.set_screen(&ctx, Screen::Settings);
    logic(&ctx, &mut app, Some(false), false);
    opened.send(()).expect("the receiver");
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert_eq!(sent, show_commands());
    assert_eq!(app.screen, Screen::Settings);
}

#[test]
fn a_reopen_while_quitting_does_nothing() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    let opened = opened_again_on(&mut app);
    logic(&ctx, &mut app, Some(true), true);
    record.borrow_mut().queued.push(TrayEvent::Quit);
    logic(&ctx, &mut app, Some(false), false);
    assert!(app.quitting);
    opened.send(()).expect("the receiver");
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(!sent.contains(&ViewportCommand::Visible(true)), "{sent:?}");
    assert!(!sent.contains(&ViewportCommand::Focus), "{sent:?}");
    assert!(app.hidden);
}

#[test]
fn a_reopen_with_the_refused_quit_dialog_open_keeps_the_dialog() {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    run.quit(Some(true));
    assert!(run.app.refusal.is_some());
    let opened = opened_again_on(&mut run.app);
    opened.send(()).expect("the receiver");
    let sent = full(&run.ctx, &mut run.app, Some(true), false);
    assert!(brought_forward(&sent), "{sent:?}");
    assert_eq!(run.app.screen, Screen::Settings);
    assert!(run.app.refusal.is_some());
}

/// The close of the same pass wins: the window ends hidden, and a window
/// hidden on Settings keeps that screen.
#[test]
fn a_reopen_in_the_same_pass_as_a_close_request_ends_hidden() {
    let ctx = themed();
    let mut app = app(System::Macos);
    tray_on(&mut app);
    let opened = opened_again_on(&mut app);
    opened.send(()).expect("the receiver");
    let sent = logic(&ctx, &mut app, Some(true), true);
    assert!(!sent.contains(&ViewportCommand::Visible(true)), "{sent:?}");
    assert!(app.hidden);
    app.set_screen(&ctx, Screen::Settings);
    opened.send(()).expect("the receiver");
    let sent = logic(&ctx, &mut app, Some(false), true);
    assert!(!sent.contains(&ViewportCommand::Visible(true)), "{sent:?}");
    assert!(app.hidden);
    assert_eq!(app.screen, Screen::Settings);
}

/// With no tray a close request quits, and a reopen in the same pass
/// neither shows the window nor cancels the close.
#[test]
fn a_reopen_in_the_same_pass_as_a_close_request_without_a_tray_shows_nothing() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let opened = opened_again_on(&mut app);
    opened.send(()).expect("the receiver");
    let sent = logic(&ctx, &mut app, Some(true), true);
    assert!(!sent.contains(&ViewportCommand::Visible(true)), "{sent:?}");
    assert!(!sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
    // The close that goes ahead sets `quitting`; the window is not hidden
    // to the tray.
    assert!(app.quitting && !app.hidden);
}

/// The tray's Quit, refused (an application reads Garim Camera), and a
/// reopen in one pass, the window hidden on Settings. This pins what the
/// code does: the refused Quit shows the window first (`quit_from_tray`
/// calls `show_window`), so the reopen finds it not hidden and only
/// brings it forward; the screen stays and the dialog stays open.
#[test]
fn a_reopen_in_the_same_pass_as_a_refused_tray_quit_keeps_the_dialog_where_it_is() {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(run.app.hidden);
    let opened = opened_again_on(&mut run.app);
    opened.send(()).expect("the receiver");
    let sent = run.quit(Some(false));
    assert!(!sent.contains(&ViewportCommand::Close), "{sent:?}");
    for command in show_commands() {
        assert!(sent.contains(&command), "{sent:?}");
    }
    assert!(!run.app.hidden);
    assert!(run.app.refusal.is_some());
    assert_eq!(run.app.screen, Screen::Settings);
}

/// The tray's Quit, allowed (the reader count is not known and no loop
/// runs), and a reopen in one pass: the quit goes ahead and nothing shows.
#[test]
fn a_reopen_in_the_same_pass_as_the_tray_quit_does_nothing() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    let opened = opened_again_on(&mut app);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    record.borrow_mut().queued.push(TrayEvent::Quit);
    opened.send(()).expect("the receiver");
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(sent.contains(&ViewportCommand::Close), "{sent:?}");
    assert!(!sent.contains(&ViewportCommand::Visible(true)), "{sent:?}");
    assert!(app.hidden && app.quitting);
}

#[test]
fn several_reopens_before_a_pass_act_once() {
    let ctx = themed();
    let mut app = app(System::Macos);
    tray_on(&mut app);
    let opened = opened_again_on(&mut app);
    for _ in 0..3 {
        opened.send(()).expect("the receiver");
    }
    let sent = logic(&ctx, &mut app, Some(true), false);
    assert_eq!(sent, show_commands());
    let sent = logic(&ctx, &mut app, Some(true), false);
    assert!(!sent.contains(&ViewportCommand::Focus), "{sent:?}");
}

#[test]
fn a_reopen_works_without_a_tray() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let opened = opened_again_on(&mut app);
    for visible in [Some(false), Some(true)] {
        opened.send(()).expect("the receiver");
        let sent = logic(&ctx, &mut app, visible, false);
        assert_eq!(sent, show_commands(), "{visible:?}");
    }
}

/// The lines about a reopen logged on this thread while one logic pass
/// runs, after `notices` reopen notices were sent.
fn reopen_lines(
    ctx: &egui::Context,
    app: &mut App,
    notices: usize,
    visible: Option<bool>,
    close: bool,
) -> Vec<String> {
    let opened = opened_again_on(app);
    for _ in 0..notices {
        opened.send(()).expect("the receiver");
    }
    let text = crate::test_log::captured(|| {
        logic(ctx, app, visible, close);
    });
    text.lines()
        .filter(|line| line.contains("opened again"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_reopen_logs_its_answer() {
    /// Brings a tray app into the case's state; the reopen pass's
    /// visibility and close request.
    type Setup = fn(&egui::Context, &mut App) -> (Option<bool>, bool);
    let hidden: Setup = |ctx, app| {
        tray_on(app);
        logic(ctx, app, Some(true), true);
        assert!(app.hidden);
        (Some(false), false)
    };
    let on_settings: Setup = |ctx, app| {
        tray_on(app);
        app.set_screen(ctx, Screen::Settings);
        (Some(true), false)
    };
    let quitting: Setup = |ctx, app| {
        let record = tray_on(app);
        logic(ctx, app, Some(true), true);
        record.borrow_mut().queued.push(TrayEvent::Quit);
        logic(ctx, app, Some(false), false);
        assert!(app.quitting);
        (Some(false), false)
    };
    let closing: Setup = |_, app| {
        tray_on(app);
        (Some(true), true)
    };
    let cases = [
        (hidden, "main-screen"),
        (on_settings, "in-place"),
        (quitting, "ignored"),
        (closing, "ignored"),
    ];
    for (setup, answer) in cases {
        let ctx = themed();
        let mut app = app(System::Macos);
        let (visible, close) = setup(&ctx, &mut app);
        let lines = reopen_lines(&ctx, &mut app, 1, visible, close);
        assert_eq!(lines.len(), 1, "{answer}: {lines:?}");
        assert!(lines[0].contains(" INFO "), "{answer}: {lines:?}");
        let expected = format!("opened again answer=\"{answer}\"");
        assert!(lines[0].contains(&expected), "{answer}: {lines:?}");
    }
}

#[test]
fn two_reopens_before_a_pass_log_one_line() {
    let ctx = themed();
    let mut app = app(System::Macos);
    tray_on(&mut app);
    let lines = reopen_lines(&ctx, &mut app, 2, Some(true), false);
    assert_eq!(lines.len(), 1, "{lines:?}");
}

#[test]
fn a_pass_without_a_reopen_logs_nothing_about_one() {
    let ctx = themed();
    let mut app = app(System::Macos);
    tray_on(&mut app);
    let lines = reopen_lines(&ctx, &mut app, 0, Some(true), false);
    assert!(lines.is_empty(), "{lines:?}");
}

/// The reopen hook is wired in [`run`]'s creator, once outside tests,
/// after the tray is built (the macOS hook wants launching finished, which
/// the tray's status item also needs), and the app keeps the hook and the
/// receiver. Placement only: the hands-on rows prove the timing, and
/// the order in `on_logic` is proved by
/// `a_reopen_in_the_same_pass_as_a_close_request_ends_hidden` and
/// `a_reopen_in_the_same_pass_as_the_tray_quit_does_nothing`. Read by
/// lines, so it holds for a checkout with either line ending; both are
/// checked.
#[test]
fn the_app_installs_the_reopen_hook_where_it_builds_the_tray() {
    for ending in ["\n", "\r\n"] {
        let with = |text: &str| text.replace("\r\n", "\n").replace('\n', ending);
        let call = concat!("platform::on", "_reopen(");
        assert_eq!(calls_outside_tests(call, &with), 1, "{call} outside tests");
        let file = compact_outside_tests(&with(include_str!("../app.rs")));
        let start = file.find("pubfnrun(").expect("run");
        let body = &file[start..];
        let body = &body[..body.find("Ok(Box::new(app))").expect("the app")];
        let steps = [
            "lettray=tray_from(platform::build_tray(",
            "let(opened,opened_again)=mpsc::channel();",
            concat!("letreopen_hook=platform::on", "_reopen(Box::new(move||{"),
            "let_=opened.send(());",
            "wake();}));",
            "letmutapp=App::new(",
            "app.opened_again=opened_again;",
            "app.reopen_hook=reopen_hook;",
        ];
        let at: Vec<usize> = steps
            .iter()
            .map(|step| {
                body.find(step)
                    .unwrap_or_else(|| panic!("{step} in {body}"))
            })
            .collect();
        assert!(at.is_sorted(), "{at:?} in {body}");
    }
}

// The tray's Quit.

#[test]
fn quit_from_the_tray_closes_and_is_not_turned_into_hiding() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    record.borrow_mut().queued.push(TrayEvent::Quit);
    let seen = repaints(&ctx);
    let sent = logic(&ctx, &mut app, Some(true), false);
    assert!(sent.contains(&ViewportCommand::Close), "{sent:?}");
    assert!(asked(&seen, Duration::ZERO), "no repaint asked for");
    // The close request the command causes is let through.
    let sent = logic(&ctx, &mut app, Some(true), true);
    assert!(!sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
    assert!(!app.hidden);
}

#[test]
fn quit_with_an_unknown_reader_count_goes_ahead() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    assert_eq!(app.keeper.view().readers, ReaderCount::Unknown);
    logic(&ctx, &mut app, Some(true), true);
    record.borrow_mut().queued.push(TrayEvent::Quit);
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(sent.contains(&ViewportCommand::Close), "{sent:?}");
    assert!(app.quitting && app.refusal.is_none());
}

#[test]
fn quit_then_open_in_one_drain_quits() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    logic(&ctx, &mut app, Some(true), true);
    record.borrow_mut().queued = vec![TrayEvent::Quit, TrayEvent::Open];
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(sent.contains(&ViewportCommand::Close), "{sent:?}");
    assert!(!sent.contains(&ViewportCommand::Visible(true)), "{sent:?}");
    assert!(app.quitting);
}

#[test]
fn open_then_quit_in_one_drain_quits() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    logic(&ctx, &mut app, Some(true), true);
    record.borrow_mut().queued = vec![TrayEvent::Open, TrayEvent::Quit];
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(sent.contains(&ViewportCommand::Close), "{sent:?}");
    let sent = logic(&ctx, &mut app, Some(true), true);
    assert!(!sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
    assert!(app.quitting);
}

#[test]
fn quit_is_refused_with_a_known_reader_and_the_window_comes_back_with_the_reason() {
    let mut run = reading();
    let sent = run.quit(Some(true));
    assert!(!sent.contains(&ViewportCommand::Close), "{sent:?}");
    assert!(brought_forward(&sent), "{sent:?}");
    assert!(!run.app.quitting);
    let tree = shown_twice(&run.ctx, |ui| run.app.both(ui));
    let reason = run.app.strings.quit_refused(None);
    let ok = run.app.strings.label("tray-quit-refused-ok");
    assert!(tree.texts().contains(&reason), "no reason drawn");
    let button = tree.named(&ok).expect("no button");
    assert_eq!(button.role(), Role::Button);
}

#[test]
fn quit_refused_while_hidden_shows_the_window() {
    let mut run = reading();
    logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(run.app.hidden);
    let sent = run.quit(Some(false));
    assert!(!sent.contains(&ViewportCommand::Close), "{sent:?}");
    assert!(brought_forward(&sent), "{sent:?}");
    assert!(!run.app.hidden && run.app.refusal.is_some());
}

#[test]
fn quit_refused_while_minimised_restores_it() {
    let mut run = reading();
    let sent = run.quit(Some(false));
    assert!(brought_forward(&sent), "{sent:?}");
    assert!(
        sent.contains(&ViewportCommand::Minimized(false)),
        "{sent:?}"
    );
    assert!(run.app.refusal.is_some());
}

#[test]
fn quit_refused_then_allowed_after_the_reader_leaves() {
    let mut run = reading();
    let sent = run.quit(Some(true));
    assert!(!sent.contains(&ViewportCommand::Close), "{sent:?}");
    run.readers(ReaderCount::Known(0));
    let sent = run.quit(Some(true));
    assert!(sent.contains(&ViewportCommand::Close), "{sent:?}");
    assert!(run.app.quitting);
}

// The refused Quit's dialog.

#[test]
fn the_refusal_dialog_goes_when_the_reader_goes() {
    let mut run = reading();
    run.quit(Some(true));
    full(&run.ctx, &mut run.app, Some(true), false);
    assert!(run.app.refusal.is_some());
    run.readers(ReaderCount::Known(0));
    full(&run.ctx, &mut run.app, Some(true), false);
    assert!(run.app.refusal.is_none());
}

#[test]
fn the_refusal_dialog_goes_when_confirmed() {
    let mut run = reading();
    run.quit(Some(true));
    let ok = run.app.strings.label("tray-quit-refused-ok");
    let tree = shown_twice(&run.ctx, |ui| run.app.both(ui));
    let at = bounds(tree.named(&ok).expect("no button")).center();
    click(&run.ctx, at, |ui| run.app.both(ui));
    assert!(run.app.refusal.is_none(), "the button did not close it");
    run.quit(Some(true));
    frame(&run.ctx, Vec::new(), |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some());
    frame(&run.ctx, key(Key::Escape), |ui| run.app.both(ui));
    assert!(run.app.refusal.is_none(), "Escape did not close it");
}

#[test]
fn the_refusal_dialog_goes_when_the_window_is_hidden_again() {
    let mut run = reading();
    run.quit(Some(true));
    assert!(run.app.refusal.is_some());
    logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(run.app.hidden && run.app.refusal.is_none());
}

/// The dialog is drawn over the main view and moves nothing: a bare-face
/// strip that cannot be closed stays in the tree beside it.
#[test]
fn the_refusal_dialog_leaves_a_bare_face_strip_in_place() {
    let mut app = app(System::Macos);
    let zoom = AppName("Zoom".to_owned());
    let reason = app.strings.quit_refused(Some(&zoom));
    app.refusal = Some(Refusal {
        text: reason.clone(),
        focus_pending: true,
    });
    let as_is = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
    let bare = output_of(
        Facts {
            published: Some(as_is),
            ..covered_facts()
        },
        true,
    );
    let warning = bare.view.bare_output_warning().expect("a bare-face row");
    let warning = app.strings.text(warning);
    let tree = shown_twice(&themed(), |ui| {
        let choices = (
            (&app.saved.user, Covering::On),
            (&mut app.pictures, &OwnRow::default()),
        );
        let flags = (app.has_segmenter, false, true);
        paint(ui, System::Macos, &app.strings, &bare, choices, flags);
        app.refusal_dialog(ui.ctx());
    });
    let texts = tree.texts();
    assert!(texts.contains(&warning), "the warning went");
    assert!(texts.contains(&reason), "no reason drawn");
    // The warning's strip still has no close control (ui-spec 6).
    let close = app.strings.label(STRIP_CLOSE_ID);
    assert!(tree.named(&close).is_none(), "the warning can be closed");
}

/// The refusal shows a sentence and no title, so its Dialog node is named
/// by a short string not shown on screen and described by the sentence, in
/// both its forms (with and without the reading app's name).
#[test]
fn the_refusal_dialog_is_named_and_described_by_its_sentence() {
    let zoom = AppName("Zoom".to_owned());
    for reader in [Some(&zoom), None] {
        let mut app = app(System::Macos);
        let reason = app.strings.quit_refused(reader);
        app.refusal = Some(Refusal {
            text: reason.clone(),
            focus_pending: true,
        });
        let tree = shown_twice(&themed(), |ui| app.refusal_dialog(ui.ctx()));
        let dialog = tree.of_role(Role::Dialog).expect("no dialog node");
        let name = app.strings.label("tray-quit-refused-name");
        assert_eq!(dialog.label(), Some(name.as_str()), "{reader:?}");
        assert_eq!(dialog.description(), Some(reason.as_str()), "{reader:?}");
    }
}

/// The confirmation's Dialog node is named by its visible title and
/// described by its sentence.
#[test]
fn the_confirmation_dialog_is_named_by_its_title_and_described_by_its_sentence() {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    app.confirm = Some(Confirm {
        focus_pending: true,
        shown_at: None,
    });
    let tree = shown_twice(&ctx, |ui| app.both(ui));
    let dialog = tree.of_role(Role::Dialog).expect("no dialog node");
    let title = app.strings.label(settings_view::CONFIRM_TITLE_ID);
    let body = app.strings.label(settings_view::CONFIRM_BODY_ID);
    assert_eq!(dialog.label(), Some(title.as_str()));
    assert_eq!(dialog.description(), Some(body.as_str()));
}

/// The colour each section of a painted text is drawn in, as epaint
/// resolves it: the shape's override, else the section's own colour, the
/// placeholder standing for the shape's fallback.
fn painted_colours(text: &TextShape) -> Vec<Color32> {
    let sections = text.galley.job.sections.iter();
    let own = sections.map(|section| match section.format.color {
        Color32::PLACEHOLDER => text.fallback_color,
        colour => colour,
    });
    own.map(|colour| text.override_text_color.unwrap_or(colour))
        .collect()
}

/// The confirmation's stock button 가린 채로 두기 (enabled; the other one is
/// disabled when the dialog opens, and an inactive component is exempt), as
/// painted: its label against the dialog's fill and against each state's
/// button fill, 4.5:1 or more in both themes.
#[test]
fn the_confirmations_keep_button_is_painted_legibly_in_both_themes() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let (ctx, mut app, _) = on_settings(UserSettings::default());
        ctx.set_theme(theme);
        app.confirm = Some(Confirm {
            focus_pending: true,
            shown_at: None,
        });
        let tree = shown_twice(&ctx, |ui| app.both(ui));
        let keep = app.strings.label("confirm-as-is-keep");
        let painted = painted_texts(&tree, &keep);
        let [label] = painted[..] else {
            panic!("{theme:?}: {keep} painted {} times", painted.len());
        };
        assert_eq!(label.opacity_factor, 1.0, "{theme:?}");
        let visuals = ctx.style_of(theme).visuals.clone();
        let widgets = &visuals.widgets;
        let grounds = [
            ("window", visuals.window_fill()),
            ("inactive", widgets.inactive.weak_bg_fill),
            ("hovered", widgets.hovered.weak_bg_fill),
            ("active", widgets.active.weak_bg_fill),
        ];
        let rgb = |colour: Color32| {
            assert_eq!(colour.a(), 0xff, "{theme:?} {colour:?}");
            [colour.r(), colour.g(), colour.b()]
        };
        for colour in painted_colours(label) {
            for (ground, fill) in grounds {
                let measured = ratio(rgb(colour), rgb(fill));
                assert!(measured >= 4.5, "{theme:?} on {ground}: {measured}");
            }
        }
    }
}

/// On Windows and Linux the strip's close button and the window's are both
/// on the main screen; a screen reader tells them apart by name.
#[test]
fn the_strips_close_button_is_not_named_like_the_windows() {
    for system in [System::Windows, System::Linux] {
        for locale in [Locale::En, Locale::Ko] {
            let mut app = app(system);
            app.strings = Strings::for_system(locale, system);
            let feeder = output_of(
                Facts {
                    session: SessionState::NotOwner,
                    ..covered_facts()
                },
                true,
            );
            let tree = frame(&themed(), Vec::new(), |ui| {
                let choices = (
                    (&app.saved.user, Covering::On),
                    (&mut app.pictures, &OwnRow::default()),
                );
                let flags = (app.has_segmenter, false, true);
                paint(ui, system, &app.strings, &feeder, choices, flags);
            });
            let strip = app.strings.label(STRIP_CLOSE_ID);
            let window = app.strings.label("window-close");
            assert_ne!(strip, window, "{system:?} {locale:?}");
            for name in [&strip, &window] {
                let buttons = tree
                    .nodes
                    .iter()
                    .filter(|node| node.role() == Role::Button && node.label() == Some(name));
                assert_eq!(buttons.count(), 1, "{system:?} {locale:?} {name}");
            }
        }
    }
}

/// The bar's title node keeps one id from the main screen to Settings to
/// each information screen and back; it is a polite heading named by the
/// screen's title on a sub-screen, so opening one is announced, and a
/// plain label, not live, on the main screen.
#[test]
fn opening_settings_and_an_info_screen_announces_their_title() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let name = app.strings.label("window-app-name");
    let settings = app.strings.label(settings_view::TITLE_ID);
    let titles = INFO_SCREENS.map(|screen| app.strings.label(info_title(screen)));
    let mut ids = Vec::new();
    for (screen, text, live) in [
        (Screen::Main, &name, None),
        (Screen::Settings, &settings, Some(Live::Polite)),
        (Screen::Story, &titles[0], Some(Live::Polite)),
        (Screen::Maker, &titles[1], Some(Live::Polite)),
        (Screen::Version, &titles[2], Some(Live::Polite)),
        (Screen::Licences, &titles[3], Some(Live::Polite)),
        (Screen::Main, &name, None),
    ] {
        app.set_screen(&ctx, screen);
        let tree = frame(&ctx, Vec::new(), |ui| app.both(ui));
        let role = if live.is_some() {
            Role::Heading
        } else {
            Role::Label
        };
        // 버전's row bears the title's text too, as a label under the bar.
        let at = tree
            .nodes
            .iter()
            .position(|node| {
                node.role() == role && node.label().or(node.value()) == Some(text.as_str())
            })
            .unwrap_or_else(|| panic!("{screen:?}: no title"));
        let node = &tree.nodes[at];
        assert_eq!(node.live(), live, "{screen:?}");
        assert!(bounds(node).bottom() <= tokens::size::TOPBAR, "{screen:?}");
        ids.push(tree.ids[at]);
    }
    assert!(ids.iter().all(|id| *id == ids[0]), "{ids:?}");
}

/// The bare-face warning on Settings, its screens and Help is a polite live
/// region.
#[test]
fn the_bare_face_warning_is_a_polite_live_region() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    for screen in SUB_SCREENS {
        for (row, facts) in bare_facts() {
            let view = window_view(&facts);
            let warning = strings.text(view.bare_output_warning().expect("a warning"));
            let tree = sub_tree(&strings, screen, &facts);
            // A stock label's node, not the text run egui adds under it.
            let node = tree
                .nodes
                .iter()
                .filter(|node| node.role() == Role::Label)
                .find(|node| node.value() == Some(warning.as_str()))
                .unwrap_or_else(|| panic!("{screen:?} {row:?}: no warning"));
            assert_eq!(node.live(), Some(Live::Polite), "{screen:?} {row:?}");
        }
    }
}

/// On Settings, its screens and Help the live nodes are exactly the bar's
/// title and, while a bare face is sent, the warning: nothing else is live.
#[test]
fn only_the_title_and_the_warning_are_live_on_settings_and_its_screens() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let (_, bare) = bare_facts()[0].clone();
    for screen in SUB_SCREENS {
        let title_id = match screen {
            Screen::Settings => settings_view::TITLE_ID,
            Screen::Help => help_view::TITLE_ID,
            _ => info_title(screen),
        };
        let title = strings.label(title_id);
        for (facts, warned) in [(covered_facts(), false), (bare.clone(), true)] {
            let tree = sub_tree(&strings, screen, &facts);
            let mut live: Vec<(Role, Option<&str>)> = tree
                .nodes
                .iter()
                .filter(|node| node.live().is_some())
                .map(|node| (node.role(), node.label().or(node.value())))
                .collect();
            live.sort_unstable_by_key(|(_, text)| text.map(str::to_owned));
            let mut expected = vec![(Role::Heading, Some(title.as_str()))];
            let warning = window_view(&facts)
                .bare_output_warning()
                .map(|message| strings.text(message));
            assert_eq!(warning.is_some(), warned, "{screen:?}");
            if let Some(warning) = &warning {
                expected.push((Role::Label, Some(warning.as_str())));
            }
            expected.sort_unstable_by_key(|(_, text)| text.map(str::to_owned));
            assert_eq!(live, expected, "{screen:?} warned {warned}");
        }
    }
}

/// The headings of each information screen, their text the name: the
/// bar's title, and on 오픈소스 라이선스 the heading of what is shipped.
#[test]
fn the_info_screens_headings_are_headings() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    for screen in INFO_SCREENS {
        let tree = sub_tree(&strings, screen, &covered_facts());
        let headings: Vec<&Node> = tree
            .nodes
            .iter()
            .filter(|node| node.role() == Role::Heading)
            .collect();
        let title = strings.label(info_title(screen));
        let shipped = strings.label("licences-heading");
        // The tree's order is not the drawing order.
        let mut labels: Vec<Option<&str>> = headings.iter().map(|node| node.label()).collect();
        labels.sort_unstable();
        let mut expected = vec![Some(title.as_str())];
        if screen == Screen::Licences {
            expected.push(Some(shipped.as_str()));
        }
        expected.sort_unstable();
        assert_eq!(labels, expected, "{screen:?}");
        assert!(headings.iter().all(|node| node.value().is_none()));
    }
}

#[test]
fn the_refusal_dialogs_button_takes_focus() {
    let mut run = reading();
    run.quit(Some(true));
    let ok = run.app.strings.label("tray-quit-refused-ok");
    let tree = shown_twice(&run.ctx, |ui| run.app.both(ui));
    let focus = tree.focus.expect("nothing has focus");
    assert_eq!(focus.label(), Some(ok.as_str()));
    assert_eq!(focus.role(), Role::Button);
    // Taken once, so the user may Tab away.
    let pending = run
        .app
        .refusal
        .as_ref()
        .map(|refusal| refusal.focus_pending);
    assert_eq!(pending, Some(false));
    frame(&run.ctx, key(Key::Enter), |ui| run.app.both(ui));
    assert!(run.app.refusal.is_none(), "Enter did not confirm");
}

#[test]
fn the_refusal_dialog_goes_on_a_click_beside_it() {
    let mut run = reading();
    run.quit(Some(true));
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    let beside = Pos2::new(8.0, tokens::WINDOW_HEIGHT - 8.0);
    click(&run.ctx, beside, |ui| run.app.both(ui));
    assert!(
        run.app.refusal.is_none(),
        "a click beside it did not close it"
    );
}

#[test]
fn a_close_request_while_quitting_in_a_full_pass_is_let_through() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    record.borrow_mut().queued.push(TrayEvent::Quit);
    let sent = full(&ctx, &mut app, Some(true), false);
    assert!(sent.contains(&ViewportCommand::Close), "{sent:?}");
    let sent = full(&ctx, &mut app, Some(true), true);
    assert!(!sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
    assert!(!app.hidden);
}

#[test]
fn the_tray_is_told_from_unseen_facts_when_ui_runs_hidden() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    app.hidden = true;
    full(&ctx, &mut app, Some(true), false);
    let glyph = last(&record).map(|(glyph, _)| glyph);
    assert_eq!(glyph, Some(Glyph::HollowMask));
    let told = record.borrow().shown.len();
    logic(&ctx, &mut app, Some(false), false);
    assert_eq!(record.borrow().shown.len(), told, "told again");
}

const AS_IS: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);

/// With the window hidden, a reader keeps the loop, and the loop sends a
/// bare "show as is" frame: the tray is then the status line, so it must
/// say so.
#[test]
fn a_bare_face_sent_while_hidden_is_said_by_the_tray() {
    let as_is = pipeline::Settings {
        face_lost: FaceLostSetting::ShowAsIs,
        ..settings()
    };
    let mut run = reading_with(as_is);
    logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(run.app.hidden);
    let mut published = false;
    for frame in 0..40 {
        run.deliver(frame * 300);
        let seen = run
            .app
            .keeper
            .wait_for_view(|view| view.published == Some(AS_IS), 5);
        if seen.is_some() {
            published = true;
            break;
        }
    }
    assert!(published, "the loop never sent a bare frame");
    logic(&run.ctx, &mut run.app, Some(false), false);
    let (glyph, sentence) = last(&run.record).expect("the tray was told");
    assert_eq!(glyph, Glyph::Camera);
    let warnings = ["state-strip-face-lost-as-is", "state-strip-as-is-last-sent"];
    let warnings = warnings.map(|id| run.app.strings.label(id));
    assert!(warnings.contains(&sentence), "not the bare-face warning");
}

// What the tray is told.

#[test]
fn the_tray_is_told_only_of_changes() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    for _ in 0..5 {
        logic(&ctx, &mut app, Some(false), false);
    }
    assert_eq!(record.borrow().shown.len(), 1);
}

/// A drawn pass (`ui` alone) and an unseen one (`logic` alone) each
/// refresh the tray, so a taskbar's change of theme is followed whether
/// the window is drawn or not.
#[test]
fn the_tray_is_refreshed_on_drawn_and_on_unseen_passes() {
    let ctx = themed();
    let mut app = app(System::Windows);
    let unseen = tray_on(&mut app);
    logic(&ctx, &mut app, Some(false), false);
    assert_eq!(unseen.borrow().refreshed, 1);
    let drawn = tray_on(&mut app);
    frame(&ctx, Vec::new(), |ui| app.on_ui(ui, now()));
    assert!(!app.hidden);
    assert_eq!(drawn.borrow().refreshed, 1);
}

#[test]
fn while_hidden_the_tray_follows_the_keeper() {
    let resting = Strings::for_system(Locale::En, System::Macos).label("state-badge-resting");
    let setup = Strings::for_system(Locale::En, System::Macos).label("state-badge-setup-needed");
    for (kind, glyph, sentence) in [
        (CaptureErrorKind::Other, Glyph::HollowMask, resting),
        (CaptureErrorKind::Permission, Glyph::MaskWithDot, setup),
    ] {
        let ctx = themed();
        let (mut app, starts) = counted_with(System::Macos, kind);
        tray_on(&mut app);
        full(&ctx, &mut app, Some(true), false);
        // Settled before the hide: a window hidden before the keeper looked starts nothing.
        assert_eq!(settle(&app, &starts, 1), 1);
        logic(&ctx, &mut app, Some(true), true);
        // A fresh tray remembers nothing, so only the hidden passes can write what is read.
        let record = tray_on(&mut app);
        for _ in 0..2 {
            logic(&ctx, &mut app, Some(false), false);
        }
        assert_eq!(last(&record), Some((glyph, sentence)), "{kind:?}");
    }
}

/// A window with a failed start that the tray shows as stopped while it
/// is shown.
fn stopped_and_shown() -> (egui::Context, App, Rc<RefCell<Record>>) {
    let ctx = themed();
    let (mut app, starts) = counted(System::Macos);
    let record = tray_on(&mut app);
    full(&ctx, &mut app, Some(true), false);
    assert_eq!(settle(&app, &starts, 1), 1);
    full(&ctx, &mut app, Some(true), false);
    let glyph = last(&record).map(|(glyph, _)| glyph);
    assert_eq!(glyph, Some(Glyph::MaskWithDot));
    (ctx, app, record)
}

#[test]
fn a_minimised_window_keeps_the_tray_current() {
    let (ctx, mut app, record) = stopped_and_shown();
    let seen = repaints(&ctx);
    for _ in 0..2 {
        logic(&ctx, &mut app, Some(false), false);
    }
    assert!(asked(&seen, TRAY_POLL), "no pass asked for");
    let glyph = last(&record).map(|(glyph, _)| glyph);
    assert_eq!(glyph, Some(Glyph::HollowMask));
    assert!(!app.hidden);
}

#[test]
fn logic_always_asks_for_the_next_tray_pass() {
    let ctx = themed();
    for hidden in [false, true] {
        for visible in [Some(true), None, Some(false)] {
            let mut app = app(System::Macos);
            tray_on(&mut app);
            app.hidden = hidden;
            let seen = repaints(&ctx);
            logic(&ctx, &mut app, visible, false);
            assert!(asked(&seen, TRAY_POLL), "{hidden} {visible:?}");
        }
    }
}

/// After a full pass the next `logic` leaves the tray to that pass; a
/// second `logic` with no `ui` between tells it, so a pass eframe runs
/// without `ui` for a window reported visible never leaves it behind.
#[test]
fn a_logic_only_pass_while_visible_still_updates_the_tray() {
    let (ctx, mut app, _) = stopped_and_shown();
    let record = tray_on(&mut app);
    logic(&ctx, &mut app, Some(true), false);
    assert!(record.borrow().shown.is_empty());
    logic(&ctx, &mut app, Some(true), false);
    let glyph = last(&record).map(|(glyph, _)| glyph);
    assert_eq!(glyph, Some(Glyph::MaskWithDot));
}

#[test]
fn the_tray_is_updated_in_the_pass_the_window_changes() {
    let (ctx, mut app, record) = stopped_and_shown();
    full(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    let glyph = last(&record).map(|(glyph, _)| glyph);
    assert_eq!(glyph, Some(Glyph::HollowMask));
}

// The controls and the settings file.

/// A unique directory under the system's temp directory, removed with
/// everything in it when dropped; no test touches the real configuration
/// directory.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "garim-app-test-{}-{unique}-{name}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("a scratch directory");
        Scratch(dir)
    }

    fn file(&self) -> std::path::PathBuf {
        self.0.join("settings.toml")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Makes every write to `path` fail: a directory stands where the file
/// would go, so the save's rename fails.
fn block(path: &Path) {
    fs::create_dir_all(path).expect("the blocking directory");
}

fn unblock(path: &Path) {
    fs::remove_dir(path).expect("the blocking directory goes");
}

/// The settings file at `path`, if a file is there.
fn written(path: &Path) -> Option<UserSettings> {
    path.is_file().then(|| crate::settings::load(path))
}

/// An app with no camera whose settings are `user`, saved to `path`.
fn saving(user: UserSettings, path: Option<std::path::PathBuf>) -> App {
    let mut app = app(System::Macos);
    app.saved = Saved::new(user, CameraChoice::Automatic, path);
    app
}

fn styled(style: CoverStyle) -> UserSettings {
    UserSettings {
        style,
        ..UserSettings::default()
    }
}

/// A logic pass at `now`, with the window's visibility as the toolkit
/// reports it (`visible`).
fn logic_at(ctx: &egui::Context, app: &mut App, visible: Option<bool>, now: Instant) {
    let _commands = ctx.run_logic(&input(visible, false, Vec::new()), |ctx| {
        app.on_logic(ctx, now);
    });
}

/// Far enough ahead that no pass run with the real clock reaches the
/// choice's due time.
fn later() -> Instant {
    Instant::now() + Duration::from_secs(3600)
}

/// The warning lines logged on this thread while `run` runs.
fn warnings_during(run: impl FnOnce()) -> usize {
    let text = crate::test_log::captured(run);
    text.lines().filter(|line| line.contains(" WARN ")).count()
}

/// A source whose every start fails, and which keeps the settings each
/// start was given.
struct Remembers(Arc<Mutex<Vec<pipeline::Settings>>>);

impl LoopSource for Remembers {
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        self.0.lock().expect("the list").push(settings);
        Err(StageError {
            stage: Stage::Capture(CaptureErrorKind::Other),
            recovery: Recovery::Fatal,
        })
    }
}

/// An app on a [`Remembers`] source, with a tray, and what it remembers.
fn remembering() -> (App, Arc<Mutex<Vec<pipeline::Settings>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let keeper = spawn(Box::new(Remembers(Arc::clone(&seen))), settings());
    let strings = Strings::for_system(Locale::En, System::Macos);
    let language = english_start();
    let mut app = on_guard(App::new(
        keeper,
        strings,
        language,
        recording(System::Macos).0,
        None,
        unsaved(),
        false,
    ));
    tray_on(&mut app);
    (app, seen)
}

/// Waits until `seen` holds `count` starts; the last.
fn start_number(
    app: &App,
    seen: &Mutex<Vec<pipeline::Settings>>,
    count: usize,
) -> pipeline::Settings {
    let reached = app
        .keeper
        .wait_for_view(|_| seen.lock().expect("the list").len() >= count, 100);
    assert!(reached.is_some(), "start {count} never came");
    *seen.lock().expect("the list").last().expect("a start")
}

/// The centre of the item named `name` in a pass of `app`.
fn item_at(ctx: &egui::Context, app: &mut App, name: &str) -> Pos2 {
    let tree = frame(ctx, Vec::new(), |ui| app.both(ui));
    let node = tree
        .nodes
        .iter()
        .find(|node| node.role() == Role::RadioButton && node.label() == Some(name))
        .unwrap_or_else(|| panic!("no item {name}"));
    bounds(node).center()
}

/// The style group takes the keyboard focus (Tab until it has it).
fn focus_the_style_group(run: &mut Reading) {
    for _ in 0..6 {
        let tree = frame(&run.ctx, key(Key::Tab), |ui| run.app.both(ui));
        let label = tree.focus.as_ref().and_then(|node| node.label());
        if label == Some("Cover style") {
            return;
        }
    }
    panic!("Tab never reached the style group");
}

#[test]
fn a_choice_is_not_made_while_the_refusal_dialog_is_open() {
    let mut run = reading();
    let pink = item_at(&run.ctx, &mut run.app, "Pink");
    focus_the_style_group(&mut run);
    // The refused Quit opens the dialog in the very pass of the arrow.
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    frame(&run.ctx, key(Key::ArrowRight), |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    frame(&run.ctx, key(Key::ArrowRight), |ui| run.app.both(ui));
    click(&run.ctx, pink, |ui| run.app.both(ui));
    assert_eq!(run.app.saved.user, UserSettings::default());
}

#[test]
fn a_choice_reaches_the_keeper_in_the_same_pass() {
    let ctx = themed();
    let (mut app, seen) = remembering();
    let at = item_at(&ctx, &mut app, "Mosaic");
    assert_eq!(start_number(&app, &seen, 1), settings());
    click(&ctx, at, |ui| app.both(ui));
    // No pass of the app after the click: the keeper is asked to start
    // again directly, and starts with what it holds.
    app.keeper.not_shown();
    app.keeper.shown(Instant::now());
    assert_eq!(
        start_number(&app, &seen, 2),
        styled(CoverStyle::Mosaic).pipeline(false)
    );
}

// Covering switched off (비활성): held in memory by the App, sent to the
// keeper with every settings snapshot, never written.

/// Every settings snapshot `app` sends to the keeper from now on, in order.
fn told_settings(app: &mut App) -> Rc<RefCell<Vec<pipeline::Settings>>> {
    let told = Rc::new(RefCell::new(Vec::new()));
    let list = Rc::clone(&told);
    app.told_settings = Some(Box::new(move |sent| list.borrow_mut().push(sent)));
    told
}

/// `user`'s snapshot as `app` would send it, with covering as `covering`.
fn sent_as(app: &App, user: UserSettings, covering: Covering) -> pipeline::Settings {
    pipeline::Settings {
        covering,
        ..user.pipeline_with(app.ready, None)
    }
}

/// Clicks the 가리는 방식 segment named `name` in a pass of `app`.
fn press_segment(ctx: &egui::Context, app: &mut App, name: &str) {
    let at = item_at(ctx, app, name);
    click(ctx, at, |ui| app.both(ui));
}

#[test]
fn choosing_off_sends_covering_off_to_the_keeper_once() {
    let ctx = themed();
    let mut app = saving(styled(CoverStyle::Mosaic), None);
    item_at(&ctx, &mut app, "Off");
    let told = told_settings(&mut app);
    press_segment(&ctx, &mut app, "Off");
    let off = sent_as(&app, styled(CoverStyle::Mosaic), Covering::Off);
    assert_eq!(*told.borrow(), [off]);
    assert_eq!(app.covering, Covering::Off);
    assert_eq!(
        app.saved.user,
        styled(CoverStyle::Mosaic),
        "a stored value changed"
    );
    assert!(!app.saved.unsaved && app.saved.due.is_none());
}

/// A press of the second shape is one settings snapshot sent to the keeper,
/// with covering as it was, and is written to the file as the shape.
#[test]
fn a_shape_press_is_one_settings_send_and_is_saved() {
    let scratch = Scratch::new("mask-shape");
    let ctx = themed();
    let mut app = saving(UserSettings::default(), Some(scratch.file()));
    item_at(&ctx, &mut app, "Second");
    let told = told_settings(&mut app);
    let at = item_at(&ctx, &mut app, "Second");
    click(&ctx, at, |ui| app.both(ui));
    let expected = UserSettings {
        mask_shape: garim_render::MaskKind::ThreePanel,
        ..UserSettings::default()
    };
    assert_eq!(*told.borrow(), [sent_as(&app, expected, Covering::On)]);
    eframe::App::on_exit(&mut app, None);
    let text = fs::read_to_string(scratch.file()).expect("the settings file");
    let normalised = text.replace("\r\n", "\n");
    let line = "mask-shape = \"second\"";
    assert!(normalised.lines().any(|it| it == line), "{text}");
    assert_eq!(written(&scratch.file()), Some(expected));
}

#[test]
fn a_style_press_while_off_sends_once_with_covering_on() {
    let ctx = themed();
    let mut app = saving(UserSettings::default(), None);
    press_segment(&ctx, &mut app, "Off");
    let told = told_settings(&mut app);
    press_segment(&ctx, &mut app, "Mosaic");
    let mosaic = sent_as(&app, styled(CoverStyle::Mosaic), Covering::On);
    assert_eq!(*told.borrow(), [mosaic]);
    assert_eq!(app.covering, Covering::On);
    // The stored style's own segment while off: nothing stored changes,
    // and covering comes on with one send all the same.
    press_segment(&ctx, &mut app, "Off");
    told.borrow_mut().clear();
    press_segment(&ctx, &mut app, "Mosaic");
    assert_eq!(*told.borrow(), [mosaic]);
    assert_eq!(app.covering, Covering::On);
}

#[test]
fn the_current_style_pressed_while_on_sends_nothing() {
    let ctx = themed();
    let mut app = saving(UserSettings::default(), None);
    item_at(&ctx, &mut app, "Mask");
    let told = told_settings(&mut app);
    press_segment(&ctx, &mut app, "Mask");
    assert!(told.borrow().is_empty(), "{:?}", told.borrow());
    assert_eq!(app.covering, Covering::On);
}

/// A colour, a background or a picture chosen while covering is off keeps
/// it off: through the controls, through `choose` and through the picture
/// installed by `drain_picks`.
#[test]
fn a_colour_or_background_change_while_off_keeps_covering_off() {
    let mut run = picking(|_| None);
    // The background model is usable, so 흐림 can be pressed.
    run.app.has_segmenter = true;
    let ctx = run.ctx.clone();
    press_segment(&ctx, &mut run.app, "Off");
    let told = told_settings(&mut run.app);
    press_segment(&ctx, &mut run.app, "Blur");
    let colour = UserSettings {
        colour: crate::settings::Swatch::Pink,
        ..run.app.saved.user
    };
    run.app.choose(colour, Instant::now());
    run.pick(BackgroundPicture::Sea);
    run.rig.release(BackgroundPicture::Sea);
    run.logic();
    assert_eq!(
        run.app.ready,
        Some(BackgroundPicture::Sea.id()),
        "not installed"
    );
    let sent = told.borrow().clone();
    assert_eq!(sent.len(), 4, "{sent:?}");
    assert!(
        sent.iter().all(|it| it.covering == Covering::Off),
        "{sent:?}"
    );
    assert_eq!(
        sent[3],
        sent_as(&run.app, run.app.saved.user, Covering::Off)
    );
    assert_eq!(next_start(&run.app, &run.seen).covering, Covering::Off);
}

#[test]
fn a_choice_made_in_settings_while_off_keeps_covering_off() {
    let (ctx, mut app, seen) = on_settings(UserSettings::default());
    app.set_screen(&ctx, Screen::Main);
    press_segment(&ctx, &mut app, "Off");
    app.set_screen(&ctx, Screen::Settings);
    pass_of(&ctx, &mut app);
    // As `a_setting_chosen_with_no_loop_running_reaches_the_next_loop`: a
    // mouse user scrolls to the item first.
    let name = app.strings.label("settings-margin-very-generous");
    wheel_until_node_inside(&ctx, &mut app, Role::RadioButton, &name);
    let told = told_settings(&mut app);
    choose_item(&ctx, &mut app, "settings-margin-very-generous");
    let chosen = sent_as(&app, margin(CoverMargin::VeryGenerous), Covering::Off);
    assert_eq!(*told.borrow(), [chosen]);
    assert_eq!(next_start(&app, &seen), chosen);
}

#[test]
fn the_fourth_segment_pressed_while_not_free_changes_nothing_and_sends_nothing() {
    let mut run = reading();
    let off = item_at(&run.ctx, &mut run.app, "Off");
    let told = told_settings(&mut run.app);
    // The refused Quit opens the dialog in the very pass of the press.
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    click(&run.ctx, off, |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    click(&run.ctx, off, |ui| run.app.both(ui));
    assert_eq!(run.app.covering, Covering::On);
    assert!(told.borrow().is_empty(), "{:?}", told.borrow());
}

/// Delivers a frame, waits until the loop has composed a frame after it
/// ([`composed_at`]), and runs a pass, from `from` ms on, 300 ms apart,
/// until the pass shows every text of `texts`; the time to deliver the next
/// frame at. Panics after 40 tries, and as [`composed_at`] does when the
/// loop composes nothing after a delivery.
///
/// When this returns no frame it delivered is in flight, provided that
/// when it began nothing was in flight and the start-up neutral frame had
/// been composed ([`startup_settled`]), and that no frame it delivers is
/// skipped uncounted. Under the rig's limits (`ReadingSource::start_loop`)
/// the only frames composed are then those delivered here, so each wait is
/// met by its own frame. A frame planned with covering off and taken after
/// the loop has read covering on is skipped without being counted as
/// composed: so the covering a frame is planned under must not change
/// while it is in flight, which the callers make sure of by waiting for a
/// keeper turn after each press of the control. A caller may then change a
/// setting knowing that every frame it delivered was planned before the
/// change; a frame still in flight could be planned under the new one.
fn deliver_and_pass_until(run: &mut Reading, from: u64, texts: &[String]) -> u64 {
    for step in 0..40 {
        let millis = from + step * 300;
        composed_at(run, millis);
        let tree = pass_of(&run.ctx, &mut run.app);
        let shown = tree.texts();
        if texts.iter().all(|text| shown.contains(text)) {
            return millis + 300;
        }
    }
    panic!("the window never showed {texts:?}");
}

/// A shown app whose loop finds one face and has a reader, covering by
/// mosaic (a style that asks for no landmarks).
fn reading_one_face() -> Reading {
    reading_stored(styled(CoverStyle::Mosaic), false)
}

/// Waits until the loop's output thread has composed its start-up neutral
/// frame, which it sends as it starts with no frame delivered and no pass
/// (`pipeline::output::run`), on its own thread: until then a compose
/// [`composed_at`] waits for may be that frame and not the one delivered.
fn startup_settled(run: &Reading) {
    let seen = run
        .app
        .keeper
        .wait_for_view(|view| composed_frames(view) >= 1, 50);
    assert!(
        seen.is_some(),
        "the start-up neutral frame was not composed"
    );
}

/// Presses the 가리는 방식 segment `name`, then waits for a keeper turn:
/// the press only stores the settings for the keeper
/// (`Keeper::set_settings`), which hands them to the running loop at the
/// end of a turn. A frame planned with covering off and taken after the
/// loop has covering on is skipped without being counted as composed, so
/// no frame is delivered before the loop has the new covering.
fn press_and_hand_over(run: &mut Reading, name: &str) {
    let ctx = run.ctx.clone();
    press_segment(&ctx, &mut run.app, name);
    assert!(run.app.keeper.wait_for_turn(GUARD), "no keeper turn");
}

/// The badge and the strip of the not-covering row sent to a reader.
fn not_covering_sent_texts(app: &App) -> [String; 2] {
    [
        app.strings.label("state-badge-not-covering"),
        app.strings.label("state-strip-not-covering-sent"),
    ]
}

#[test]
fn pressing_off_with_a_reader_turns_the_main_row_yellow() {
    let mut run = reading_one_face();
    startup_settled(&run);
    let covered = [run.app.strings.label("state-badge-face-covered")];
    let next = deliver_and_pass_until(&mut run, 0, &covered);
    press_and_hand_over(&mut run, "Off");
    // The badge and the strip of `Row::NotCoveringSent`, and no other row's:
    // shown only once a frame planned with covering off was published.
    let texts = not_covering_sent_texts(&run.app);
    // The row follows what was published, not the switch: nothing is in
    // flight and the last frame published is still the covered one.
    let shown = pass_of(&run.ctx, &mut run.app).texts();
    assert!(!texts.iter().any(|text| shown.contains(text)), "{shown:?}");
    deliver_and_pass_until(&mut run, next, &texts);
    let shown = pass_of(&run.ctx, &mut run.app).texts();
    assert!(!shown.contains(&covered[0]), "{shown:?}");
}

#[test]
fn switching_back_on_in_the_window_stays_yellow_until_a_covered_frame_is_published() {
    let mut run = reading_one_face();
    startup_settled(&run);
    let covered = [run.app.strings.label("state-badge-face-covered")];
    let next = deliver_and_pass_until(&mut run, 0, &covered);
    press_and_hand_over(&mut run, "Off");
    let texts = not_covering_sent_texts(&run.app);
    let next = deliver_and_pass_until(&mut run, next, &texts);
    // The helper saw each frame it delivered composed, so none is in
    // flight: none can be planned with covering on after the press below
    // and be published covered before the pass after it. The press's keeper
    // turn hands covering on to the loop before the next frame is delivered.
    press_and_hand_over(&mut run, "Mosaic");
    assert_eq!(run.app.covering, Covering::On);
    // One pass with no frame delivered since the press: the loop has
    // published nothing new, so the last frame a reader took is still the
    // one planned with covering off.
    let ctx = run.ctx.clone();
    let tree = pass_of(&ctx, &mut run.app);
    let shown = tree.texts();
    assert!(texts.iter().all(|text| shown.contains(text)), "{shown:?}");
    deliver_and_pass_until(&mut run, next, &covered);
    let shown = pass_of(&ctx, &mut run.app).texts();
    assert!(!texts.iter().any(|text| shown.contains(text)), "{shown:?}");
}

#[test]
fn the_settings_screen_shows_the_off_note_after_off_is_pressed() {
    let ctx = themed();
    let mut app = saving(UserSettings::default(), None);
    let note = app.strings.label("settings-face-lost-off-note");
    press_segment(&ctx, &mut app, "Off");
    app.set_screen(&ctx, Screen::Settings);
    let tree = pass_of(&ctx, &mut app);
    assert!(tree.texts().contains(&note), "no note while off");
    app.set_screen(&ctx, Screen::Main);
    press_segment(&ctx, &mut app, "Emoji");
    app.set_screen(&ctx, Screen::Settings);
    let tree = pass_of(&ctx, &mut app);
    assert!(!tree.texts().contains(&note), "the note stayed");
}

/// The keys of the TOML file at `path`.
fn keys_of(path: &Path) -> std::collections::BTreeSet<String> {
    let text = fs::read_to_string(path).expect("the file");
    let table: toml::Table = text.parse().expect("TOML");
    table.keys().cloned().collect()
}

#[test]
fn choosing_off_writes_nothing_to_the_settings_file() {
    let scratch = Scratch::new("covering-off");
    let path = scratch.file();
    crate::settings::save(&path, &UserSettings::default(), &CameraChoice::Automatic)
        .expect("the first file");
    let before = fs::read(&path).expect("the file");
    let ctx = themed();
    let mut app = saving(UserSettings::default(), Some(path.clone()));
    press_segment(&ctx, &mut app, "Off");
    assert_eq!(app.covering, Covering::Off, "the premise");
    logic_at(&ctx, &mut app, Some(true), Instant::now() + SAVE_AFTER);
    app.saved.flush();
    assert_eq!(
        fs::read(&path).expect("the file"),
        before,
        "the file changed"
    );
    // A stored choice is written, with no key the settings have not
    // always had: the keys of a file `save` writes for the same choice.
    press_segment(&ctx, &mut app, "Mosaic");
    app.saved.flush();
    assert_eq!(written(&path), Some(styled(CoverStyle::Mosaic)));
    let reference = scratch.0.join("reference.toml");
    let mosaic = styled(CoverStyle::Mosaic);
    crate::settings::save(&reference, &mosaic, &CameraChoice::Automatic).expect("a file");
    assert_eq!(keys_of(&path), keys_of(&reference));
}

#[test]
fn a_start_always_covers() {
    let stored = [
        UserSettings::default(),
        styled(CoverStyle::Mosaic),
        styled(CoverStyle::Emoji),
        face_lost(FaceLost::AsIs),
        UserSettings {
            background: BackgroundEffect::Picture,
            ..face_lost(FaceLost::Freeze)
        },
    ];
    for user in stored {
        let ctx = themed();
        let mut app = saving(user, None);
        assert_eq!(app.covering, Covering::On, "{user:?}");
        assert_eq!(app.pipeline_settings(), user.pipeline_with(app.ready, None));
        // The first settings the app sends say covering is on.
        let told = told_settings(&mut app);
        let other = if user.style == CoverStyle::Mask {
            "Emoji"
        } else {
            "Mask"
        };
        press_segment(&ctx, &mut app, other);
        let first = told.borrow().first().copied().expect("a send");
        assert_eq!(first.covering, Covering::On, "{user:?}");
    }
}

#[test]
fn a_choice_made_while_the_loop_is_stopped_reaches_the_next_start() {
    let ctx = themed();
    let (mut app, seen) = remembering();
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    app.choose(styled(CoverStyle::Emoji), later());
    assert!(app.keeper.wait_for_turn(GUARD));
    assert!(
        seen.lock().expect("the list").is_empty(),
        "a hidden window started a loop"
    );
    app.show_window(&ctx);
    full(&ctx, &mut app, Some(true), false);
    assert_eq!(
        start_number(&app, &seen, 1),
        styled(CoverStyle::Emoji).pipeline(false)
    );
}

#[test]
fn clicking_the_chosen_item_changes_nothing_and_marks_nothing_unsaved() {
    let scratch = Scratch::new("chosen");
    let ctx = themed();
    let mut app = saving(UserSettings::default(), Some(scratch.file()));
    let at = item_at(&ctx, &mut app, "Mask");
    click(&ctx, at, |ui| app.both(ui));
    assert!(!app.saved.unsaved && app.saved.due.is_none());
    eframe::App::on_exit(&mut app, None);
    assert_eq!(written(&scratch.file()), None);
}

#[test]
fn the_file_is_written_once_the_choice_has_stood_for_500_ms() {
    let scratch = Scratch::new("debounce");
    let path = scratch.file();
    let ctx = themed();
    let mut app = saving(UserSettings::default(), Some(path.clone()));
    let start = Instant::now();
    let at = |millis| start + Duration::from_millis(millis);
    let changes = [
        (0, CoverStyle::Mosaic),
        (200, CoverStyle::Emoji),
        (400, CoverStyle::Mask),
        (600, CoverStyle::Mosaic),
        (800, CoverStyle::Emoji),
    ];
    for millis in (0..=1000).step_by(100) {
        if let Some((_, style)) = changes.iter().find(|(when, _)| *when == millis) {
            app.choose(styled(*style), at(millis));
        }
        logic_at(&ctx, &mut app, Some(true), at(millis));
        assert_eq!(written(&path), None, "written at {millis} ms");
    }
    logic_at(&ctx, &mut app, Some(true), at(1300));
    assert_eq!(written(&path), Some(styled(CoverStyle::Emoji)));
    fs::remove_file(&path).expect("the file");
    for millis in (1400..=5000).step_by(100) {
        logic_at(&ctx, &mut app, Some(true), at(millis));
    }
    assert_eq!(written(&path), None, "written twice");
}

#[test]
fn hiding_writes_a_pending_choice_at_once() {
    let scratch = Scratch::new("hide");
    let ctx = themed();
    let mut app = saving(UserSettings::default(), Some(scratch.file()));
    tray_on(&mut app);
    app.choose(styled(CoverStyle::Mosaic), later());
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    assert_eq!(written(&scratch.file()), Some(styled(CoverStyle::Mosaic)));
}

#[test]
fn on_exit_writes_a_pending_choice() {
    let scratch = Scratch::new("exit");
    let mut app = saving(UserSettings::default(), Some(scratch.file()));
    app.choose(styled(CoverStyle::Emoji), later());
    eframe::App::on_exit(&mut app, None);
    assert_eq!(written(&scratch.file()), Some(styled(CoverStyle::Emoji)));
}

#[test]
fn after_a_failed_save_ten_seconds_of_passes_make_no_attempt_and_no_log() {
    let scratch = Scratch::new("failed");
    let path = scratch.file();
    let ctx = themed();
    let mut app = saving(UserSettings::default(), Some(path.clone()));
    block(&path);
    let start = Instant::now();
    let warned = warnings_during(|| {
        app.choose(styled(CoverStyle::Mosaic), start);
        logic_at(&ctx, &mut app, Some(true), start + SAVE_AFTER);
    });
    assert_eq!(warned, 1);
    assert!(app.saved.unsaved);
    // Were anything tried now, it would succeed and leave a file.
    unblock(&path);
    let warned = warnings_during(|| {
        for millis in (600..=10_600).step_by(100) {
            logic_at(
                &ctx,
                &mut app,
                Some(true),
                start + Duration::from_millis(millis),
            );
        }
    });
    assert_eq!(warned, 0);
    assert_eq!(written(&path), None, "tried again");
    // The next choice tries again.
    let then = start + Duration::from_secs(11);
    app.choose(styled(CoverStyle::Emoji), then);
    logic_at(&ctx, &mut app, Some(true), then + SAVE_AFTER);
    assert_eq!(written(&path), Some(styled(CoverStyle::Emoji)));
}

#[test]
fn while_hidden_after_a_failed_flush_ten_seconds_of_passes_make_no_attempt() {
    let scratch = Scratch::new("hidden");
    let path = scratch.file();
    let ctx = themed();
    let mut app = saving(UserSettings::default(), Some(path.clone()));
    tray_on(&mut app);
    block(&path);
    let start = Instant::now();
    app.choose(styled(CoverStyle::Mosaic), start);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    unblock(&path);
    for millis in (0..=10_000).step_by(100) {
        logic_at(
            &ctx,
            &mut app,
            Some(true),
            start + Duration::from_millis(millis),
        );
    }
    assert_eq!(written(&path), None, "tried again while hidden");
    eframe::App::on_exit(&mut app, None);
    assert_eq!(written(&path), Some(styled(CoverStyle::Mosaic)));
}

#[test]
fn a_success_after_failures_then_a_new_failure_warns_again() {
    let scratch = Scratch::new("runs");
    let path = scratch.file();
    let mut app = saving(UserSettings::default(), Some(path.clone()));
    let start = Instant::now();
    let mut step = 0;
    let mut choose_and_flush = |app: &mut App, style| {
        step += 1;
        app.choose(styled(style), start + Duration::from_secs(step));
        app.saved.flush();
    };
    let warned = warnings_during(|| {
        block(&path);
        choose_and_flush(&mut app, CoverStyle::Mosaic);
        choose_and_flush(&mut app, CoverStyle::Emoji);
        unblock(&path);
        choose_and_flush(&mut app, CoverStyle::Mosaic);
        assert_eq!(written(&path), Some(styled(CoverStyle::Mosaic)));
        fs::remove_file(&path).expect("the file");
        block(&path);
        choose_and_flush(&mut app, CoverStyle::Mask);
    });
    assert_eq!(warned, 2);
}

#[test]
fn no_configuration_directory_changes_the_cover_and_writes_nothing() {
    let ctx = themed();
    let (mut app, seen) = remembering();
    full(&ctx, &mut app, Some(true), false);
    start_number(&app, &seen, 1);
    let warned = warnings_during(|| {
        let at = item_at(&ctx, &mut app, "Mosaic");
        click(&ctx, at, |ui| app.both(ui));
        let at = item_at(&ctx, &mut app, "Coarse");
        click(&ctx, at, |ui| app.both(ui));
        logic(&ctx, &mut app, Some(true), true);
    });
    let chosen = UserSettings {
        mosaic: MosaicSize::Coarse,
        ..styled(CoverStyle::Mosaic)
    };
    assert_eq!(app.saved.user, chosen);
    app.keeper.not_shown();
    app.keeper.shown(Instant::now());
    assert_eq!(start_number(&app, &seen, 2), chosen.pipeline(false));
    // Last, since the exit stops the keeper for good.
    let warned_at_exit = warnings_during(|| eframe::App::on_exit(&mut app, None));
    assert_eq!(
        warned + warned_at_exit,
        1,
        "one warning at the first change"
    );
}

/// What the controls do not show passes through as it was loaded.
#[test]
fn the_saved_file_loads_back_as_the_choice() {
    let scratch = Scratch::new("round-trip");
    let loaded = UserSettings {
        face_lost: FaceLost::AsIs,
        margin: CoverMargin::VeryGenerous,
        ..UserSettings::default()
    };
    let ctx = themed();
    let mut app = saving(loaded, Some(scratch.file()));
    let at = item_at(&ctx, &mut app, "Emoji");
    click(&ctx, at, |ui| app.both(ui));
    let at = item_at(&ctx, &mut app, "Panda");
    click(&ctx, at, |ui| app.both(ui));
    eframe::App::on_exit(&mut app, None);
    let expected = UserSettings {
        style: CoverStyle::Emoji,
        emoji: EmojiChoice::Panda,
        ..loaded
    };
    assert_eq!(written(&scratch.file()), Some(expected));
}

#[test]
fn the_controls_are_present_and_respond_in_every_state_row() {
    let ctx = themed();
    let strings = Strings::for_system(Locale::En, System::Macos);
    let user = UserSettings::default();
    let mut pictures = EmojiPictures::new();
    for view in crate::view_model::one_view_per_row() {
        let shown = PassOutput {
            strip_shown: view.strip().is_some(),
            view,
            texture: None,
            facts: covered_facts(),
        };
        let mut chosen = None;
        // The bottom of what `paint` laid out: the block's frame, whose
        // bottom margin follows the controls.
        let painted_bottom = std::cell::Cell::new(f32::INFINITY);
        let mut draw = |ui: &mut Ui| {
            let choices = ((&user, Covering::On), (&mut pictures, &OwnRow::default()));
            let (_, _, output) = paint(
                ui,
                System::Macos,
                &strings,
                &shown,
                choices,
                (false, false, true),
            );
            let choice = output.chosen;
            chosen = chosen.or(choice);
            painted_bottom.set(ui.min_rect().bottom());
        };
        let tree = frame(&ctx, Vec::new(), &mut draw);
        let row = shown.view.row;
        let groups: Vec<Rect> = tree
            .nodes
            .iter()
            .filter(|node| node.role() == Role::RadioGroup)
            .map(bounds)
            .collect();
        // Under 마스크, the default: style, mask shape, mask colour, 배경.
        assert_eq!(groups.len(), 4, "{row:?}");
        // The controls end the frame's bottom margin above the window's
        // first height: the frame (controls plus margin) fits, and the
        // groups end above the margin.
        let limit = tokens::WINDOW_HEIGHT - space::X4;
        let bottom = painted_bottom.get();
        assert!(bottom <= tokens::WINDOW_HEIGHT, "{row:?}: {bottom}");
        for group in &groups {
            assert!(group.bottom() <= limit, "{row:?}: {group:?}");
        }
        let mosaic = tree
            .nodes
            .iter()
            .find(|node| node.role() == Role::RadioButton && node.label() == Some("Mosaic"))
            .map(bounds)
            .expect("no Mosaic segment");
        let inside = mosaic.bottom() <= tokens::WINDOW_HEIGHT;
        assert!(inside, "{row:?}: {mosaic:?}");
        click(&ctx, mosaic.center(), &mut draw);
        assert_eq!(chosen, Some(styled(CoverStyle::Mosaic)), "{row:?}");
    }
}

// Settings and its information screens.

/// The four screens Settings' information rows open, in the list's order.
const INFO_SCREENS: [Screen; 4] = [
    Screen::Story,
    Screen::Maker,
    Screen::Version,
    Screen::Licences,
];

/// Every screen drawn by `draw_sub`.
const SUB_SCREENS: [Screen; 7] = [
    Screen::Settings,
    Screen::Story,
    Screen::Maker,
    Screen::Version,
    Screen::Licences,
    Screen::LicenceText,
    Screen::Help,
];

/// The message that names the information `screen`'s row in Settings and
/// titles the screen; for the licence's full text, its title.
fn info_title(screen: Screen) -> &'static str {
    match screen {
        Screen::Story => settings_view::STORY_ID,
        Screen::Maker => info_view::AUTHOR_ID,
        Screen::Licences => info_view::LICENCES_ID,
        Screen::LicenceText => licence_text::TITLE_ID,
        _ => info_view::VERSION_ID,
    }
}

/// One drawn pass of `app` with no input; its tree.
fn pass_of(ctx: &egui::Context, app: &mut App) -> Tree {
    frame(ctx, Vec::new(), |ui| app.both(ui))
}

/// One drawn pass of `app` in which Escape is pressed.
fn escape(ctx: &egui::Context, app: &mut App) {
    frame(ctx, key(Key::Escape), |ui| app.both(ui));
}

/// The centre of the node named by the message `id` in a pass of `app`.
fn centre_of(ctx: &egui::Context, app: &mut App, id: &str) -> Pos2 {
    let name = app.strings.label(id);
    let tree = pass_of(ctx, app);
    let node = tree.named(&name).unwrap_or_else(|| panic!("no {id}"));
    bounds(node).center()
}

/// Clicks the bar button named by the message `id`.
fn press(ctx: &egui::Context, app: &mut App, id: &str) {
    let at = centre_of(ctx, app, id);
    click(ctx, at, |ui| app.both(ui));
}

#[test]
fn the_settings_button_opens_settings_and_back_returns() {
    for system in SYSTEMS {
        let ctx = themed();
        let mut app = app(system);
        press(&ctx, &mut app, "window-settings");
        assert_eq!(app.screen, Screen::Settings, "{system:?}");
        let tree = pass_of(&ctx, &mut app);
        let title = app.strings.label("settings-title");
        assert!(tree.texts().contains(&title), "{system:?}: no title");
        assert!(tree.of_role(Role::Image).is_none(), "{system:?}: a preview");
        press(&ctx, &mut app, "window-back");
        assert_eq!(app.screen, Screen::Main, "{system:?}");
        assert!(pass_of(&ctx, &mut app).of_role(Role::Image).is_some());
    }
}

#[test]
fn back_on_each_info_screen_returns_to_settings() {
    for screen in INFO_SCREENS {
        let ctx = themed();
        let mut app = app(System::Linux);
        app.set_screen(&ctx, screen);
        let tree = pass_of(&ctx, &mut app);
        let title = app.strings.label(info_title(screen));
        assert!(tree.texts().contains(&title), "{screen:?}");
        press(&ctx, &mut app, "window-back");
        assert_eq!(app.screen, Screen::Settings, "{screen:?}");
    }
}

#[test]
fn escape_goes_back_from_each_info_screen() {
    for system in SYSTEMS {
        for screen in INFO_SCREENS {
            let ctx = themed();
            let mut app = app(system);
            app.set_screen(&ctx, screen);
            pass_of(&ctx, &mut app);
            escape(&ctx, &mut app);
            assert_eq!(app.screen, Screen::Settings, "{system:?} {screen:?}");
            escape(&ctx, &mut app);
            assert_eq!(app.screen, Screen::Main, "{system:?} {screen:?}");
        }
    }
}

#[test]
fn escape_on_main_does_nothing() {
    let ctx = themed();
    let mut app = app(System::Windows);
    pass_of(&ctx, &mut app);
    for _ in 0..2 {
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Main);
        assert!(!app.left_main);
    }
}

#[test]
fn escape_that_closes_the_refusal_dialog_does_not_leave_settings() {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    run.quit(Some(true));
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some());
    escape(&run.ctx, &mut run.app);
    assert!(run.app.refusal.is_none(), "Escape did not close it");
    assert_eq!(run.app.screen, Screen::Settings);
    // The dialog opened by the tray in the very pass of the Escape, with
    // nothing focused yet: the Escape is the dialog's.
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    escape(&run.ctx, &mut run.app);
    assert_eq!(run.app.screen, Screen::Settings);
}

#[test]
fn escape_with_a_focused_button_only_drops_the_focus() {
    let ctx = themed();
    let mut app = app(System::Macos);
    app.set_screen(&ctx, Screen::Settings);
    pass_of(&ctx, &mut app);
    let tree = frame(&ctx, key(Key::Tab), |ui| app.both(ui));
    let focused = tree.focus.as_ref().and_then(|node| node.label());
    assert_eq!(focused, Some(app.strings.label("window-back").as_str()));
    escape(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Settings);
    assert_eq!(ctx.memory(|memory| memory.focused()), None);
    escape(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Main);
}

#[test]
fn escape_right_after_keyboard_navigation_goes_back() {
    for between in [0, 1] {
        let ctx = themed();
        let mut app = app(System::Windows);
        let name = app.strings.label("window-settings");
        let mut reached = false;
        for _ in 0..6 {
            let tree = frame(&ctx, key(Key::Tab), |ui| app.both(ui));
            if tree.focus.as_ref().and_then(|node| node.label()) == Some(name.as_str()) {
                reached = true;
                break;
            }
        }
        assert!(reached, "Tab never reached the Settings button");
        frame(&ctx, key(Key::Enter), |ui| app.both(ui));
        assert_eq!(app.screen, Screen::Settings);
        for _ in 0..between {
            pass_of(&ctx, &mut app);
        }
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Main, "{between} passes between");
    }
}

#[test]
fn settings_ends_the_windows_demand() {
    let mut run = reading_counted(settings(), ReaderCount::Known(0));
    let running = run.app.keeper.view();
    assert_eq!(running.phase, crate::keeper::Phase::Running);
    // A Main pass right before renews the lease, so it cannot have lapsed
    // by the time the wait below ends (8 looks of at most 100 ms each).
    pass_of(&run.ctx, &mut run.app);
    run.app.set_screen(&run.ctx, Screen::Settings);
    pass_of(&run.ctx, &mut run.app);
    // Well within the keeper's lease: only the window's own end of demand
    // stops the loop this soon. `the_first_settings_pass_ends_the_demand_once`
    // shows the end of demand itself, without the lease.
    let idle = |view: &crate::keeper::LoopView| view.phase == crate::keeper::Phase::Idle;
    assert!(
        run.app.keeper.wait_for_view(idle, 8).is_some(),
        "still running"
    );
    for _ in 0..3 {
        pass_of(&run.ctx, &mut run.app);
    }
    assert!(run.app.keeper.wait_for_turn(GUARD));
    assert!(
        run.camera.lock().expect("the slot").is_none(),
        "camera open"
    );
    let view = run.app.keeper.view();
    assert_eq!(view.generation, running.generation, "a new start");
    assert!(idle(&view));
    run.app.set_screen(&run.ctx, Screen::Main);
    pass_of(&run.ctx, &mut run.app);
    let again = run.app.keeper.wait_for_view(
        |view| view.phase == crate::keeper::Phase::Running && view.generation > running.generation,
        100,
    );
    assert!(again.is_some(), "no new start back on Main");
}

#[test]
fn a_reader_keeps_the_loop_while_settings_is_shown() {
    let mut run = reading();
    let running = run.app.keeper.view();
    run.app.set_screen(&run.ctx, Screen::Settings);
    for _ in 0..3 {
        pass_of(&run.ctx, &mut run.app);
    }
    assert!(run.app.keeper.wait_for_turn(GUARD));
    let view = run.app.keeper.view();
    assert_eq!(view.phase, crate::keeper::Phase::Running);
    assert_eq!(view.generation, running.generation);
    assert!(run.camera.lock().expect("the slot").is_some());
}

#[test]
fn unseen_facts_reach_the_tray_while_settings_is_shown() {
    let (ctx, mut app, record) = stopped_and_shown();
    app.set_screen(&ctx, Screen::Settings);
    full(&ctx, &mut app, Some(true), false);
    // What a window that asks for no loop shows.
    let glyph = last(&record).map(|(glyph, _)| glyph);
    assert_eq!(glyph, Some(Glyph::HollowMask));
}

#[test]
fn the_refused_quit_dialog_shows_on_settings() {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    pass_of(&run.ctx, &mut run.app);
    let sent = run.quit(Some(true));
    assert!(!sent.contains(&ViewportCommand::Close), "{sent:?}");
    let tree = shown_twice(&run.ctx, |ui| run.app.both(ui));
    let reason = run.app.strings.quit_refused(None);
    assert!(tree.texts().contains(&reason), "no reason drawn");
    let ok = run.app.strings.label("tray-quit-refused-ok");
    assert_eq!(tree.named(&ok).map(|node| node.role()), Some(Role::Button));
    assert_eq!(run.app.screen, Screen::Settings);
}

/// Facts with no picture for each bare-face row that can occur without
/// one: what a sub-screen's pass sees.
fn bare_facts() -> [(Row, Facts); 3] {
    let sent = Facts {
        picture: None,
        published: Some(AS_IS),
        ..covered_facts()
    };
    let last_sent = Facts {
        liveness: Liveness::Stopped,
        ..sent.clone()
    };
    // The composed frame went as it is, and no count says nobody reads.
    let shown_here = Facts {
        picture: None,
        composed: Some(AS_IS),
        readers: Readers::Unknown,
        ..covered_facts()
    };
    [
        (Row::BareFaceSent, sent),
        (Row::BareFaceLastSent, last_sent),
        (Row::BareFaceShownHere, shown_here),
    ]
}

/// One pass of a sub-screen painted from `facts` alone.
fn sub_tree(strings: &Strings, screen: Screen, facts: &Facts) -> Tree {
    frame(&themed(), Vec::new(), |ui| {
        paint_sub(
            ui,
            System::Macos,
            (strings, &english_start()),
            screen,
            facts,
            (&UserSettings::default(), None, true, Covering::On),
            None,
        );
    })
}

/// Delivers frames 300 ms apart from `from` until the published policy
/// meets `until`; the time to deliver the next one at.
fn deliver_until(run: &Reading, from: u64, until: impl Fn(Option<PolicyOutput>) -> bool) -> u64 {
    for step in 0..40 {
        let millis = from + step * 300;
        run.deliver(millis);
        let seen = run
            .app
            .keeper
            .wait_for_view(|view| until(view.published), 5);
        if seen.is_some() {
            return millis + 300;
        }
    }
    panic!("the loop never published what was awaited");
}

#[test]
fn each_info_screen_shows_the_bare_face_warning_while_it_is_sent() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let close = strings.label(STRIP_CLOSE_ID);
    let screens = [
        Screen::Settings,
        Screen::Story,
        Screen::Maker,
        Screen::Version,
    ];
    for screen in screens {
        for (row, facts) in bare_facts() {
            assert_eq!(crate::view_model::window_row(&facts), row);
            let view = window_view(&facts);
            let warning = strings.text(view.bare_output_warning().expect("a warning"));
            let tree = sub_tree(&strings, screen, &facts);
            assert!(tree.texts().contains(&warning), "{screen:?} {row:?}");
            assert!(tree.named(&close).is_none(), "{screen:?} {row:?}");
        }
    }
    // It appears and leaves while the screen is open.
    let as_is = pipeline::Settings {
        face_lost: FaceLostSetting::ShowAsIs,
        ..settings()
    };
    for screen in screens {
        let mut run = reading_with(as_is);
        run.app.set_screen(&run.ctx, screen);
        let warning = run.app.strings.label("state-strip-face-lost-as-is");
        let next = deliver_until(&run, 0, |published| published == Some(AS_IS));
        let tree = pass_of(&run.ctx, &mut run.app);
        assert!(tree.texts().contains(&warning), "{screen:?}: no warning");
        assert!(tree.named(&close).is_none(), "{screen:?}: closable");
        run.app.keeper.set_settings(settings());
        deliver_until(&run, next, |published| published != Some(AS_IS));
        let tree = pass_of(&run.ctx, &mut run.app);
        assert!(!tree.texts().contains(&warning), "{screen:?}: stayed");
        assert_eq!(run.app.screen, screen);
    }
}

/// Frames planned with covering off and published to a reader: Settings and
/// its screens say so under their bar, as for "show as is", with no close;
/// once covering is on again the sentence leaves at the first covered frame
/// published, not before.
#[test]
fn settings_and_its_screens_show_the_not_covering_warning() {
    let off = pipeline::Settings {
        covering: Covering::Off,
        ..settings()
    };
    for screen in [
        Screen::Settings,
        Screen::Story,
        Screen::Maker,
        Screen::Version,
    ] {
        let mut run = reading_with(off);
        run.app.set_screen(&run.ctx, screen);
        let warning = run.app.strings.label("state-strip-not-covering-sent");
        let close = run.app.strings.label(STRIP_CLOSE_ID);
        let not_covering = Some(PolicyOutput::NotCovering);
        let next = deliver_until(&run, 0, |published| published == not_covering);
        let tree = pass_of(&run.ctx, &mut run.app);
        assert!(tree.texts().contains(&warning), "{screen:?}: no warning");
        assert!(tree.named(&close).is_none(), "{screen:?}: closable");
        run.app.keeper.set_settings(settings());
        deliver_until(&run, next, |published| published != not_covering);
        let tree = pass_of(&run.ctx, &mut run.app);
        assert!(!tree.texts().contains(&warning), "{screen:?}: stayed");
    }
}

/// A reader arrives while Settings is up (a screen that asks for no loop):
/// the keeper starts the loop for it, and the sub-screen still says that a
/// bare face goes out, from the facts the tray reads too.
#[test]
fn a_reader_arriving_while_settings_is_up_starts_the_loop_and_the_warning_shows() {
    let count = Arc::new(Mutex::new(ReaderCount::Known(0)));
    let (camera, driver) = (CameraSlot::default(), DriverSlot::default());
    let clock = Arc::new(AtomicU64::new(0));
    let source = Box::new(Demanding(ReadingSource {
        found: Found::NoFaces,
        count: Arc::clone(&count),
        camera: Arc::clone(&camera),
        driver: Arc::clone(&driver),
        clock: Arc::clone(&clock),
        keep_unknown: false,
        reopens: None,
        built: Arc::default(),
    }));
    let as_is = pipeline::Settings {
        face_lost: FaceLostSetting::ShowAsIs,
        ..settings()
    };
    let keeper = spawn(source, as_is);
    let strings = Strings::for_system(Locale::En, System::Macos);
    let desktop = recording(System::Macos).0;
    let mut app = on_guard(App::new(
        keeper,
        strings,
        english_start(),
        desktop,
        None,
        unsaved(),
        false,
    ));
    let record = tray_on(&mut app);
    let ctx = themed();
    app.set_screen(&ctx, Screen::Settings);
    pass_of(&ctx, &mut app);
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(app.keeper.view().phase, crate::keeper::Phase::Idle);
    *count.lock().expect("the count") = ReaderCount::Known(1);
    let running = |view: &crate::keeper::LoopView| view.phase == crate::keeper::Phase::Running;
    assert!(app.keeper.wait_for_view(running, 100).is_some(), "no loop");
    let mut run = Reading {
        app,
        count,
        camera,
        driver,
        clock,
        record,
        ctx,
    };
    deliver_until(&run, 0, |published| published == Some(AS_IS));
    let facts = run
        .app
        .preview
        .unseen_facts(&run.app.keeper, Instant::now());
    assert_eq!(crate::view_model::window_row(&facts), Row::BareFaceSent);
    let warning = run.app.strings.label("state-strip-face-lost-as-is");
    let tree = pass_of(&run.ctx, &mut run.app);
    assert!(tree.texts().contains(&warning), "no warning on Settings");
    assert_eq!(run.app.screen, Screen::Settings);
}

/// A reader starts the loop of a Garim whose window was never shown, under
/// "show as is": no window draws anything, so the tray is the only surface
/// that says a bare face goes out, and it must say so. Only logic passes
/// with the window not visible run here, so the window never asks for a
/// loop: the Idle view at generation 0 before the count rises shows that
/// the start that follows is the reader's.
#[test]
fn a_bare_face_sent_for_a_reader_with_the_window_never_shown_is_said_by_the_tray() {
    let count = Arc::new(Mutex::new(ReaderCount::Known(0)));
    let (camera, driver) = (CameraSlot::default(), DriverSlot::default());
    let clock = Arc::new(AtomicU64::new(0));
    let source = Box::new(Demanding(ReadingSource {
        found: Found::NoFaces,
        count: Arc::clone(&count),
        camera: Arc::clone(&camera),
        driver: Arc::clone(&driver),
        clock: Arc::clone(&clock),
        keep_unknown: false,
        reopens: None,
        built: Arc::default(),
    }));
    let as_is = pipeline::Settings {
        face_lost: FaceLostSetting::ShowAsIs,
        ..settings()
    };
    let mut app = on_guard(App::new(
        spawn(source, as_is),
        Strings::for_system(Locale::En, System::Macos),
        english_start(),
        recording(System::Macos).0,
        None,
        unsaved(),
        false,
    ));
    // A recording tray is present unless a test marks it unknown.
    let record = tray_on(&mut app);
    let ctx = themed();
    logic(&ctx, &mut app, Some(false), false);
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(app.reader_starts_sent, Some(true), "the tray was present");
    for _ in 0..3 {
        logic(&ctx, &mut app, Some(false), false);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    let view = app.keeper.view();
    assert_eq!(view.phase, crate::keeper::Phase::Idle);
    assert_eq!(view.generation, 0, "the window asked for a loop");
    let resting = app.strings.label("state-badge-resting");
    assert_eq!(last(&record), Some((Glyph::HollowMask, resting)));
    *count.lock().expect("the count") = ReaderCount::Known(1);
    let running = |view: &crate::keeper::LoopView| view.phase == crate::keeper::Phase::Running;
    assert!(app.keeper.wait_for_view(running, 100).is_some(), "no loop");
    let mut run = Reading {
        app,
        count,
        camera,
        driver,
        clock,
        record,
        ctx,
    };
    deliver_until(&run, 0, |published| published == Some(AS_IS));
    logic(&run.ctx, &mut run.app, Some(false), false);
    let (glyph, sentence) = last(&run.record).expect("the tray was told");
    assert_eq!(glyph, Glyph::Camera);
    let warnings = ["state-strip-face-lost-as-is", "state-strip-as-is-last-sent"];
    let warnings = warnings.map(|id| run.app.strings.label(id));
    assert!(warnings.contains(&sentence), "not the bare-face warning");
}

#[test]
fn a_sub_screen_repaints_fast_only_while_an_application_reads() {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    pass_of(&run.ctx, &mut run.app);
    let seen = repaints(&run.ctx);
    pass_of(&run.ctx, &mut run.app);
    assert!(asked(&seen, REPAINT), "no fast repaint with a reader");
    let ctx = themed();
    let mut app = app(System::Macos);
    app.set_screen(&ctx, Screen::Settings);
    pass_of(&ctx, &mut app);
    let seen = repaints(&ctx);
    pass_of(&ctx, &mut app);
    assert!(!asked(&seen, REPAINT), "a fast repaint with no reader");
    assert!(asked(&seen, TRAY_POLL), "no repaint asked for");
}

#[test]
fn back_to_main_shows_no_picture_taken_before_settings() {
    let mut run = reading();
    // A Main pass of the running loop adopts its reader and asks for
    // pictures.
    pass_of(&run.ctx, &mut run.app);
    assert!(run.app.preview.reader_generation().is_some());
    let composed = |run: &Reading| {
        let view = run.app.keeper.view();
        view.status.map_or(0, |status| status.composed_frames)
    };
    let deliver = |run: &Reading, millis| {
        let before = composed(run);
        run.deliver(millis);
        let done = |view: &crate::keeper::LoopView| {
            view.status
                .is_some_and(|status| status.composed_frames > before)
        };
        assert!(run.app.keeper.wait_for_view(done, 50).is_some());
    };
    // Copied for the window, not yet taken.
    deliver(&run, 300);
    run.app.set_screen(&run.ctx, Screen::Settings);
    pass_of(&run.ctx, &mut run.app);
    assert_eq!(run.app.preview.picture_policy(), None);
    deliver(&run, 600);
    run.app.set_screen(&run.ctx, Screen::Main);
    pass_of(&run.ctx, &mut run.app);
    assert_eq!(run.app.preview.picture_policy(), None, "an old picture");
    // A keeper turn that read "not shown" while Settings was open may still
    // end the preview's demand after the pass above asked again. The wait
    // returns only when a turn that began after this call has ended; that
    // turn read "shown", and every older turn has ended with it. So the
    // pass below asks for pictures after the last possible stop. The window
    // has the same order: after coming back from Settings the preview may
    // show up to one pass late, and nothing stale is shown.
    assert!(run.app.keeper.wait_for_turn(GUARD));
    pass_of(&run.ctx, &mut run.app);
    assert_eq!(run.app.preview.picture_policy(), None, "an old picture");
    deliver(&run, 900);
    pass_of(&run.ctx, &mut run.app);
    assert!(run.app.preview.picture_policy().is_some(), "no new picture");
}

/// Clicks the button named by the message `id` while the tray's Quit is
/// refused in the pass of the release.
fn click_as_quit_is_refused(run: &mut Reading, id: &str) {
    let at = centre_of(&run.ctx, &mut run.app, id);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&run.ctx, vec![Event::PointerMoved(at)], |ui| {
        run.app.both(ui)
    });
    frame(&run.ctx, vec![button(true)], |ui| run.app.both(ui));
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    frame(&run.ctx, vec![button(false)], |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
}

#[test]
fn nothing_navigates_under_the_refusal_dialog() {
    let mut run = reading();
    click_as_quit_is_refused(&mut run, "window-settings");
    assert_eq!(run.app.screen, Screen::Main);
    run.app.refusal = None;
    run.app.set_screen(&run.ctx, Screen::Settings);
    click_as_quit_is_refused(&mut run, "window-back");
    assert_eq!(run.app.screen, Screen::Settings);
}

/// One press of `key` with no release: `repeat` false for the first press
/// of a key held down, true for the system's repeats after it. egui keeps
/// the flag only while the key is down (`InputState::begin_pass` sets it
/// from its own keys held), which is why there is no release between.
fn pressed(key: Key, repeat: bool) -> Vec<Event> {
    vec![Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: egui::Modifiers::NONE,
    }]
}

/// Escape held down over three passes: its first press, then two repeats.
fn hold_escape(ctx: &egui::Context, app: &mut App, after_first: impl Fn(&App)) {
    frame(ctx, pressed(Key::Escape, false), |ui| app.both(ui));
    after_first(app);
    for _ in 0..2 {
        frame(ctx, pressed(Key::Escape, true), |ui| app.both(ui));
    }
}

#[test]
fn held_escape_goes_back_one_screen() {
    let ctx = themed();
    let mut app = app(System::Macos);
    app.set_screen(&ctx, Screen::Version);
    pass_of(&ctx, &mut app);
    hold_escape(&ctx, &mut app, |app| {
        assert_eq!(app.screen, Screen::Settings);
    });
    assert_eq!(app.screen, Screen::Settings);
}

#[test]
fn held_escape_that_closed_the_refusal_dialog_does_not_leave_settings() {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    run.quit(Some(true));
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some());
    hold_escape(&run.ctx, &mut run.app, |app| {
        assert!(app.refusal.is_none(), "Escape did not close it");
        assert_eq!(app.screen, Screen::Settings);
    });
    assert_eq!(run.app.screen, Screen::Settings);
}

/// A loop that runs while the reader count is unknown can send a bare
/// face, so its warning must not wait for the tray's poll.
#[test]
fn a_sub_screen_repaints_fast_while_a_loop_is_live() {
    let mut run = reading_source(settings(), ReaderCount::Unknown, true);
    let running = |view: &crate::keeper::LoopView| view.phase == crate::keeper::Phase::Running;
    assert!(run.app.keeper.wait_for_view(running, 100).is_some());
    run.app.set_screen(&run.ctx, Screen::Settings);
    pass_of(&run.ctx, &mut run.app);
    // A fresh frame, so the loop's status clock counts it live.
    let before = run
        .app
        .keeper
        .view()
        .status
        .map_or(0, |s| s.composed_frames);
    run.deliver(300);
    let composed =
        |view: &crate::keeper::LoopView| view.status.is_some_and(|s| s.composed_frames > before);
    assert!(run.app.keeper.wait_for_view(composed, 50).is_some());
    let facts = run
        .app
        .preview
        .unseen_facts(&run.app.keeper, Instant::now());
    assert_eq!(
        (facts.readers, facts.liveness),
        (Readers::Unknown, Liveness::Live)
    );
    let seen = repaints(&run.ctx);
    pass_of(&run.ctx, &mut run.app);
    assert!(
        asked(&seen, REPAINT),
        "no fast repaint while a loop is live"
    );
}

/// The keeper re-arms a failed start only after the window's demand ended
/// (`keeper::may_start`). After each Settings pass something else counts
/// the window as shown (`Keeper::shown`, as a Main pass would): a start is
/// tried again exactly when that pass told the keeper `not_shown`.
#[test]
fn the_first_settings_pass_ends_the_demand_once() {
    let ctx = themed();
    let (mut app, starts) = counted(System::Macos);
    pass_of(&ctx, &mut app);
    assert_eq!(settle(&app, &starts, 1), 1);
    app.set_screen(&ctx, Screen::Settings);
    for pass in 0..3 {
        pass_of(&ctx, &mut app);
        app.keeper.shown(Instant::now());
        assert_eq!(settle(&app, &starts, 2), 2, "after Settings pass {pass}");
    }
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 2);
}

#[test]
fn a_logic_only_pass_on_settings_tells_the_tray_the_window_wants_no_loop() {
    let (ctx, mut app, record) = stopped_and_shown();
    app.set_screen(&ctx, Screen::Settings);
    // The first leaves the tray to the drawn pass before it.
    for _ in 0..2 {
        logic(&ctx, &mut app, Some(true), false);
    }
    let glyph = last(&record).map(|(glyph, _)| glyph);
    assert_eq!(glyph, Some(Glyph::HollowMask));
}

#[test]
fn hidden_on_settings_then_shown_starts_no_loop() {
    let mut run = reading_counted(settings(), ReaderCount::Known(0));
    let running = run.app.keeper.view();
    run.app.set_screen(&run.ctx, Screen::Settings);
    logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(run.app.hidden);
    let idle = |view: &crate::keeper::LoopView| view.phase == crate::keeper::Phase::Idle;
    assert!(run.app.keeper.wait_for_view(idle, 100).is_some());
    run.app.show_window(&run.ctx);
    for _ in 0..3 {
        full(&run.ctx, &mut run.app, Some(true), false);
    }
    assert!(run.app.keeper.wait_for_turn(GUARD));
    let view = run.app.keeper.view();
    assert!(idle(&view), "{:?}", view.phase);
    assert_eq!(view.generation, running.generation, "a new start");
}

// The tray's Settings item.

/// An app with a recording tray whose main screen was shown, tried its one
/// failing start, and was then closed to the tray; the source's start
/// count. The window's demand has ended, so the keeper tries a start again
/// as soon as anything counts the window as shown.
fn started_then_hidden() -> (egui::Context, App, Rc<RefCell<Record>>, Arc<AtomicU64>) {
    let ctx = themed();
    let (mut app, starts) = counted(System::Macos);
    let record = tray_on(&mut app);
    full(&ctx, &mut app, Some(true), false);
    assert_eq!(settle(&app, &starts, 1), 1);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    assert!(app.keeper.wait_for_turn(GUARD));
    (ctx, app, record, starts)
}

#[test]
fn the_trays_settings_item_shows_the_window_on_settings() {
    let (ctx, mut app, record, _) = started_then_hidden();
    record.borrow_mut().queued.push(TrayEvent::Settings);
    let seen = repaints(&ctx);
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(brought_forward(&sent), "{sent:?}");
    assert!(!app.hidden);
    assert!(asked(&seen, Duration::ZERO), "no repaint asked for");
    assert_eq!(app.screen, Screen::Settings);
    let tree = pass_of(&ctx, &mut app);
    assert!(tree.texts().contains(&app.strings.label("settings-title")));
}

/// Whether the event's frame is logic only (eframe's pass for a window
/// that is not visible) or also draws, no Main pass runs before Settings.
#[test]
fn opening_settings_from_the_tray_while_hidden_starts_no_loop() {
    for drawn in [false, true] {
        let (ctx, mut app, record, starts) = started_then_hidden();
        record.borrow_mut().queued.push(TrayEvent::Settings);
        if drawn {
            full(&ctx, &mut app, Some(false), false);
        } else {
            logic(&ctx, &mut app, Some(false), false);
        }
        for _ in 0..3 {
            full(&ctx, &mut app, Some(true), false);
        }
        assert!(app.keeper.wait_for_turn(GUARD));
        assert_eq!(starts.load(Ordering::SeqCst), 1, "drawn: {drawn}");
        assert_eq!(app.screen, Screen::Settings);
    }
}

#[test]
fn the_trays_open_item_shows_the_main_screen_after_settings() {
    let (ctx, mut app, record, starts) = started_then_hidden();
    record.borrow_mut().queued.push(TrayEvent::Settings);
    full(&ctx, &mut app, Some(true), false);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    assert_eq!(app.screen, Screen::Settings);
    record.borrow_mut().queued.push(TrayEvent::Open);
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(brought_forward(&sent), "{sent:?}");
    assert_eq!(app.screen, Screen::Main);
    let tree = pass_of(&ctx, &mut app);
    assert!(tree.of_role(Role::Image).is_some(), "no preview");
    assert_eq!(settle(&app, &starts, 2), 2, "no loop started");
}

#[test]
fn the_trays_settings_item_on_a_shown_main_screen_goes_to_settings_and_ends_the_demand() {
    let mut run = reading_counted(settings(), ReaderCount::Known(0));
    let running = run.app.keeper.view();
    assert_eq!(running.phase, crate::keeper::Phase::Running);
    pass_of(&run.ctx, &mut run.app);
    run.record.borrow_mut().queued.push(TrayEvent::Settings);
    let sent = full(&run.ctx, &mut run.app, Some(true), false);
    assert!(brought_forward(&sent), "{sent:?}");
    assert_eq!(run.app.screen, Screen::Settings);
    // Well within the keeper's lease, as in `settings_ends_the_windows_demand`.
    let idle = |view: &crate::keeper::LoopView| view.phase == crate::keeper::Phase::Idle;
    assert!(
        run.app.keeper.wait_for_view(idle, 8).is_some(),
        "still running"
    );
    assert!(run.app.keeper.wait_for_turn(GUARD));
    assert!(
        run.camera.lock().expect("the slot").is_none(),
        "camera open"
    );
}

#[test]
fn the_tray_items_keep_the_refusal_dialogs_button_focused() {
    for event in [TrayEvent::Open, TrayEvent::Settings] {
        let mut run = reading();
        run.quit(Some(true));
        shown_twice(&run.ctx, |ui| run.app.both(ui));
        run.record.borrow_mut().queued.push(event);
        let tree = shown_twice(&run.ctx, |ui| run.app.both(ui));
        assert!(run.app.refusal.is_some(), "{event:?}");
        let ok = run.app.strings.label("tray-quit-refused-ok");
        let focused = tree.focus.as_ref().and_then(|node| node.label());
        assert_eq!(focused, Some(ok.as_str()), "{event:?}");
    }
}

#[test]
fn the_trays_open_item_on_the_main_screen_keeps_the_focus() {
    let mut run = reading();
    let mut group = None;
    for _ in 0..8 {
        frame(&run.ctx, key(Key::Tab), |ui| run.app.both(ui));
        let tree = pass_of(&run.ctx, &mut run.app);
        if tree.focus.as_ref().map(|node| node.role()) == Some(Role::RadioGroup) {
            group = run.ctx.memory(|memory| memory.focused());
            break;
        }
    }
    assert!(group.is_some(), "Tab never reached a control group");
    run.record.borrow_mut().queued.push(TrayEvent::Open);
    pass_of(&run.ctx, &mut run.app);
    pass_of(&run.ctx, &mut run.app);
    assert_eq!(run.ctx.memory(|memory| memory.focused()), group);
}

// Cmd-, on macOS.

/// ⌘ as egui-winit reports it on macOS: both flags set.
const CMD: egui::Modifiers = egui::Modifiers {
    mac_cmd: true,
    command: true,
    ..egui::Modifiers::NONE
};

/// Ctrl as egui-winit reports it on Windows and Linux.
const CTRL: egui::Modifiers = egui::Modifiers {
    ctrl: true,
    command: true,
    ..egui::Modifiers::NONE
};

/// One press of comma with `modifiers` and no release; `repeat` as in
/// [`pressed`].
fn comma(modifiers: egui::Modifiers, repeat: bool) -> Vec<Event> {
    vec![Event::Key {
        key: Key::Comma,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers,
    }]
}

/// Whether `events` hold a press of comma.
fn has_comma(events: &[Event]) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            Event::Key {
                key: Key::Comma,
                pressed: true,
                ..
            }
        )
    })
}

#[test]
fn command_comma_opens_settings_on_macos_only() {
    // Ctrl alone on macOS (`ctrl`, not `command`) is not ⌘, and ⌘ with
    // Shift or Option is another shortcut.
    let cases = [
        CMD,
        CTRL,
        egui::Modifiers::CTRL,
        CMD.plus(egui::Modifiers::SHIFT),
        CMD.plus(egui::Modifiers::ALT),
    ];
    for modifiers in cases {
        for system in SYSTEMS {
            let ctx = themed();
            let mut app = app(system);
            pass_of(&ctx, &mut app);
            let mut left = false;
            frame(&ctx, comma(modifiers, false), |ui| {
                app.both(ui);
                left = ui.input(|input| has_comma(&input.events));
            });
            let opens = system == System::Macos && modifiers == CMD;
            let case = format!("{system:?} {modifiers:?}");
            assert_eq!(app.screen == Screen::Settings, opens, "{case}");
            // The shortcut that acted is consumed; a press that did not
            // act is left to the widgets.
            assert_eq!(left, !opens, "{case}");
        }
    }
}

#[test]
fn command_comma_does_nothing_under_a_dialog_or_on_a_sub_screen() {
    // A fresh context each: egui counts a second press with no release
    // between as a repeat.
    for screen in [
        Screen::Settings,
        Screen::Story,
        Screen::Maker,
        Screen::Version,
    ] {
        let ctx = themed();
        let mut app = app(System::Macos);
        app.set_screen(&ctx, screen);
        pass_of(&ctx, &mut app);
        frame(&ctx, comma(CMD, false), |ui| app.both(ui));
        assert_eq!(app.screen, screen);
    }
    let mut run = reading();
    run.quit(Some(true));
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some());
    frame(&run.ctx, comma(CMD, false), |ui| run.app.both(ui));
    assert_eq!(run.app.screen, Screen::Main);
    assert!(run.app.refusal.is_some());
    // Released, so the next press is a first press again.
    let up = vec![Event::Key {
        key: Key::Comma,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: CMD,
    }];
    frame(&run.ctx, up, |ui| run.app.both(ui));
    // The dialog opened by the tray in the very pass of the press.
    run.app.refusal = None;
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    frame(&run.ctx, comma(CMD, false), |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    assert_eq!(run.app.screen, Screen::Main);
}

/// The system's repeats of a held ⌘-, reach Main again after Escape and
/// must not open Settings a second time.
#[test]
fn a_held_command_comma_opens_settings_once_and_escape_still_goes_back() {
    let ctx = themed();
    let mut app = app(System::Macos);
    pass_of(&ctx, &mut app);
    frame(&ctx, comma(CMD, false), |ui| app.both(ui));
    assert_eq!(app.screen, Screen::Settings);
    frame(&ctx, comma(CMD, true), |ui| app.both(ui));
    assert_eq!(app.screen, Screen::Settings);
    escape(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Main);
    for _ in 0..2 {
        frame(&ctx, comma(CMD, true), |ui| app.both(ui));
        assert_eq!(app.screen, Screen::Main);
    }
}

#[test]
fn a_plain_comma_does_nothing() {
    for system in SYSTEMS {
        let ctx = themed();
        let mut app = app(system);
        pass_of(&ctx, &mut app);
        frame(&ctx, comma(egui::Modifiers::NONE, false), |ui| app.both(ui));
        assert_eq!(app.screen, Screen::Main, "{system:?}");
        assert!(!app.left_main);
    }
}

// Cmd-W on macOS.

/// One key event of W with `modifiers`, pressed or released, never marked
/// as a repeat (egui marks it itself while it holds the key as down).
fn w(modifiers: egui::Modifiers, pressed: bool) -> Event {
    Event::Key {
        key: Key::W,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

/// One press of ⌘W and no release.
fn command_w() -> Vec<Event> {
    vec![w(CMD, true)]
}

/// How many presses of ⌘W `events` hold.
fn command_w_presses(events: &[Event]) -> usize {
    let is_one = |event: &&Event| {
        matches!(
            event,
            Event::Key {
                key: Key::W,
                pressed: true,
                modifiers,
                ..
            } if *modifiers == CMD
        )
    };
    events.iter().filter(is_one).count()
}

/// One full pass of `app` (`logic` then `ui`, through `on_ui`) with
/// `events`: the root viewport's commands, and the events left in the
/// first run's input once the app's pass is done (egui gives a pass it
/// runs again no events).
fn keyed_pass(
    ctx: &egui::Context,
    app: &mut App,
    events: Vec<Event>,
) -> (Vec<ViewportCommand>, Vec<Event>) {
    let mut left = None;
    let mut output = ctx.run_ui(input(None, false, events), |ui| {
        app.both(ui);
        let now_left = ui.input(|input| input.events.clone());
        left.get_or_insert(now_left);
    });
    output.textures_delta.clear();
    let sent = output
        .viewport_output
        .remove(&ViewportId::ROOT)
        .map(|viewport| viewport.commands)
        .unwrap_or_default();
    (sent, left.unwrap_or_default())
}

/// How many `Close` commands `sent` holds.
fn closes(sent: &[ViewportCommand]) -> usize {
    sent.iter()
        .filter(|command| **command == ViewportCommand::Close)
        .count()
}

#[test]
fn command_w_sends_the_close_command_on_macos_only() {
    for modifiers in [CMD, CTRL] {
        for system in SYSTEMS {
            let ctx = themed();
            let mut app = app(system);
            pass_of(&ctx, &mut app);
            let (sent, _) = keyed_pass(&ctx, &mut app, vec![w(modifiers, true)]);
            let closes_now = system == System::Macos && modifiers == CMD;
            assert_eq!(
                closes(&sent),
                usize::from(closes_now),
                "{system:?} {modifiers:?}"
            );
        }
    }
}

#[test]
fn command_w_closes_from_every_screen() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut stepping, _) = stepped(&ctx, &script);
    let tree = pass_of(&ctx, &mut stepping);
    assert!(shows_step(&stepping, &tree), "the premise: a setup frame");
    let (sent, _) = keyed_pass(&ctx, &mut stepping, command_w());
    assert_eq!(closes(&sent), 1, "a setup frame: {sent:?}");
    for screen in [Screen::Main].into_iter().chain(SUB_SCREENS) {
        let ctx = themed();
        let mut app = app(System::Macos);
        app.set_screen(&ctx, screen);
        pass_of(&ctx, &mut app);
        let (sent, _) = keyed_pass(&ctx, &mut app, command_w());
        assert_eq!(closes(&sent), 1, "{screen:?}: {sent:?}");
    }
}

/// A dialog is the window's sheet: while it shows, the window is not
/// closed by the key, which stays in the input.
#[test]
fn command_w_does_nothing_under_a_dialog() {
    let mut run = reading();
    run.quit(Some(true));
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the premise: the refused Quit");
    let (sent, left) = keyed_pass(&run.ctx, &mut run.app, command_w());
    assert_eq!(closes(&sent), 0, "the refused Quit: {sent:?}");
    assert!(run.app.refusal.is_some());
    assert_eq!(command_w_presses(&left), 1);
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    open_confirmation(&ctx, &mut app);
    let (sent, left) = keyed_pass(&ctx, &mut app, command_w());
    assert_eq!(closes(&sent), 0, "the confirmation: {sent:?}");
    assert!(app.confirm.is_some());
    assert_eq!(command_w_presses(&left), 1);
}

#[test]
fn command_w_in_the_pass_the_tray_quit_is_refused_does_nothing() {
    let mut run = reading();
    pass_of(&run.ctx, &mut run.app);
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    let (sent, _) = keyed_pass(&run.ctx, &mut run.app, command_w());
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    assert_eq!(closes(&sent), 0, "{sent:?}");
}

#[test]
fn command_w_with_the_escape_that_closes_a_dialog_does_nothing() {
    let mut events = key(Key::Escape);
    events.extend(command_w());
    let mut run = reading();
    run.quit(Some(true));
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    let (sent, _) = keyed_pass(&run.ctx, &mut run.app, events.clone());
    assert!(run.app.refusal.is_none(), "the premise: Escape closed it");
    assert_eq!(closes(&sent), 0, "the refused Quit: {sent:?}");
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    open_confirmation(&ctx, &mut app);
    let (sent, _) = keyed_pass(&ctx, &mut app, events);
    assert!(app.confirm.is_none(), "the premise: Escape closed it");
    assert_eq!(closes(&sent), 0, "the confirmation: {sent:?}");
}

/// ⌘W in the pass whose click opens the "show as is" confirmation closes
/// the window, and the close that follows keeps the cover. A headless pass
/// cannot turn the command into the close request, so the test sets it.
#[test]
fn command_w_in_the_pass_that_asks_show_as_is_keeps_the_cover() {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    let name = app.strings.label(AS_IS_ID);
    let at = item_at(&ctx, &mut app, &name);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&ctx, vec![Event::PointerMoved(at)], |ui| app.both(ui));
    frame(&ctx, vec![button(true)], |ui| app.both(ui));
    let (sent, _) = keyed_pass(&ctx, &mut app, vec![button(false), w(CMD, true)]);
    assert!(app.confirm.is_some(), "the premise: the click asked");
    assert_eq!(closes(&sent), 1, "{sent:?}");
    full(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    assert!(app.confirm.is_none());
    assert_eq!(app.saved.user, UserSettings::default());
}

#[test]
fn command_w_with_another_modifier_or_a_plain_w_does_nothing() {
    let cases = [
        CMD.plus(egui::Modifiers::SHIFT),
        CMD.plus(egui::Modifiers::ALT),
        CMD.plus(egui::Modifiers::CTRL),
        egui::Modifiers::NONE,
    ];
    for modifiers in cases {
        let ctx = themed();
        let mut app = app(System::Macos);
        pass_of(&ctx, &mut app);
        let (sent, _) = keyed_pass(&ctx, &mut app, vec![w(modifiers, true)]);
        assert_eq!(closes(&sent), 0, "{modifiers:?}: {sent:?}");
    }
}

/// The release of a ⌘W that hid the window can be lost, so egui still
/// holds W as down and marks the next press as a repeat: that press still
/// closes. The close request is not set here, so nothing hides between.
#[test]
fn a_second_command_w_without_a_release_still_closes() {
    let ctx = themed();
    let mut app = app(System::Macos);
    tray_on(&mut app);
    pass_of(&ctx, &mut app);
    let (sent, _) = keyed_pass(&ctx, &mut app, command_w());
    assert_eq!(closes(&sent), 1, "the first: {sent:?}");
    assert!(!app.hidden);
    let (sent, _) = keyed_pass(&ctx, &mut app, command_w());
    assert_eq!(closes(&sent), 1, "the second: {sent:?}");
}

#[test]
fn two_command_w_presses_in_one_pass_send_one_close() {
    let ctx = themed();
    let mut app = app(System::Macos);
    pass_of(&ctx, &mut app);
    let (sent, left) = keyed_pass(&ctx, &mut app, vec![w(CMD, true), w(CMD, true)]);
    assert_eq!(closes(&sent), 1, "{sent:?}");
    assert_eq!(command_w_presses(&left), 0, "{left:?}");
}

#[test]
fn command_w_is_taken_from_the_input() {
    let ctx = themed();
    let mut app = app(System::Macos);
    pass_of(&ctx, &mut app);
    let (_, left) = keyed_pass(&ctx, &mut app, command_w());
    assert_eq!(command_w_presses(&left), 0, "{left:?}");
}

/// With no tray a close quits, from ⌘W as from the red button. A headless
/// pass cannot turn the command into the close request, so the test sets
/// it.
#[test]
fn with_no_tray_command_w_quits_as_the_red_button_does() {
    let ctx = themed();
    let mut app = app(System::Macos);
    app.tray = None;
    pass_of(&ctx, &mut app);
    let (sent, _) = keyed_pass(&ctx, &mut app, command_w());
    assert_eq!(closes(&sent), 1, "{sent:?}");
    let sent = full(&ctx, &mut app, Some(true), true);
    assert!(!sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
    assert!(sent.contains(&ViewportCommand::Visible(false)), "{sent:?}");
    assert!(app.quitting && !app.hidden);
    // With a reader known, as `a_close_that_quits_begins_the_stop_and_hides_the_window`.
    let (mut run, _steps) = scripted_running(None);
    run.app.tray = None;
    let (sent, _) = keyed_pass(&run.ctx, &mut run.app, command_w());
    assert_eq!(closes(&sent), 1, "{sent:?}");
    let sent = logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(sent.contains(&ViewportCommand::Visible(false)), "{sent:?}");
    assert!(!sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
    assert!(run.app.quitting && !run.app.hidden);
    await_view(&run, |view| view.phase == crate::keeper::Phase::Idle);
    assert!(camera_closed(&run), "the camera is open");
}

#[test]
fn a_hidden_or_launching_window_reads_no_command_w() {
    for launching in [false, true] {
        let ctx = themed();
        let mut app = app(System::Macos);
        tray_on(&mut app);
        pass_of(&ctx, &mut app);
        if launching {
            app.attempt = Attempt::Launching;
            app.launch_deadline = Some(Instant::now() + Duration::from_secs(60));
        } else {
            app.hidden = true;
        }
        let (sent, left) = keyed_pass(&ctx, &mut app, command_w());
        assert_eq!(closes(&sent), 0, "launching {launching}: {sent:?}");
        assert_eq!(command_w_presses(&left), 1, "launching {launching}");
    }
}

#[test]
fn a_release_of_w_alone_does_nothing() {
    let ctx = themed();
    let mut app = app(System::Macos);
    pass_of(&ctx, &mut app);
    let (sent, _) = keyed_pass(&ctx, &mut app, vec![w(CMD, false)]);
    assert_eq!(closes(&sent), 0, "{sent:?}");
}

// The Settings list.

type Starts = Arc<Mutex<Vec<pipeline::Settings>>>;

/// An app on a [`Remembers`] source with a tray, holding `user`, shown on
/// Settings with no Main pass before, so no loop has started; its context
/// and what the source remembers.
fn on_settings(user: UserSettings) -> (egui::Context, App, Starts) {
    let ctx = themed();
    let (mut app, seen) = remembering();
    // As `run` starts the keeper with the loaded settings.
    app.keeper.set_settings(user.pipeline(false));
    app.saved = Saved::new(user, CameraChoice::Automatic, None);
    app.set_screen(&ctx, Screen::Settings);
    pass_of(&ctx, &mut app);
    (ctx, app, seen)
}

/// The settings the keeper holds: what the next start is given, asked for
/// with no pass of the app after the last one.
fn next_start(app: &App, seen: &Mutex<Vec<pipeline::Settings>>) -> pipeline::Settings {
    let before = seen.lock().expect("the list").len();
    app.keeper.not_shown();
    app.keeper.shown(Instant::now());
    start_number(app, seen, before + 1)
}

fn face_lost(face_lost: FaceLost) -> UserSettings {
    UserSettings {
        face_lost,
        ..UserSettings::default()
    }
}

fn margin(margin: CoverMargin) -> UserSettings {
    UserSettings {
        margin,
        ..UserSettings::default()
    }
}

/// The node of `role` named `name`, and its id.
fn node_of<'a>(tree: &'a Tree, role: Role, name: &str) -> Option<(NodeId, &'a Node)> {
    let at = tree
        .nodes
        .iter()
        .position(|node| node.role() == role && node.label() == Some(name))?;
    Some((tree.ids[at], &tree.nodes[at]))
}

/// Whether the radio item named by the message `id` is toggled in `tree`.
fn is_on(tree: &Tree, app: &App, id: &str) -> bool {
    let name = app.strings.label(id);
    let (_, node) = node_of(tree, Role::RadioButton, &name).unwrap_or_else(|| panic!("no {id}"));
    node.toggled() == Some(egui::accesskit::Toggled::True)
}

const AS_IS_ID: &str = "settings-face-lost-as-is";
const FREEZE_ID: &str = "settings-face-lost-freeze";
const FACE_LOST_GROUP: &str = "When no face is found";

/// Tab until the node named `name` has the focus; panics after twelve.
fn tab_to(ctx: &egui::Context, app: &mut App, name: &str) {
    for _ in 0..12 {
        let tree = frame(ctx, key(Key::Tab), |ui| app.both(ui));
        if tree.focus.as_ref().and_then(|node| node.label()) == Some(name) {
            return;
        }
    }
    panic!("Tab never reached {name}");
}

/// Clicks the radio item named by the message `id`.
fn choose_item(ctx: &egui::Context, app: &mut App, id: &str) {
    let name = app.strings.label(id);
    let at = item_at(ctx, app, &name);
    click(ctx, at, |ui| app.both(ui));
}

/// Clicks 그대로 보여주기 and lets the confirmation be laid out; its tree.
fn open_confirmation(ctx: &egui::Context, app: &mut App) -> Tree {
    choose_item(ctx, app, AS_IS_ID);
    assert!(app.confirm.is_some(), "no confirmation");
    shown_twice(ctx, |ui| app.both(ui))
}

/// Clicks the dialog button named by the message `id`, in passes timed
/// after the confirm button's pointer delay, as a user who read the dialog.
fn press_button(ctx: &egui::Context, app: &mut App, id: &str) {
    let name = app.strings.label(id);
    let tree = pass_of(ctx, app);
    let (_, node) = node_of(&tree, Role::Button, &name).unwrap_or_else(|| panic!("no {id}"));
    let later = Instant::now() + CONFIRM_ARMS_AFTER;
    click(ctx, bounds(node).center(), |ui| app.both_at(ui, later));
}

#[test]
fn the_margin_group_shows_the_stored_choice() {
    let ids = [
        (CoverMargin::Generous, "settings-margin-generous"),
        (CoverMargin::Snug, "settings-margin-snug"),
        (CoverMargin::VeryGenerous, "settings-margin-very-generous"),
    ];
    for (stored, chosen_id) in ids {
        let (ctx, mut app, _) = on_settings(margin(stored));
        let tree = pass_of(&ctx, &mut app);
        for (_, id) in ids {
            assert_eq!(is_on(&tree, &app, id), id == chosen_id, "{stored:?} {id}");
        }
        let (_, group) = node_of(&tree, Role::RadioGroup, "Cover size").expect("no group");
        let active = group.active_descendant().and_then(|id| tree.node(id));
        let name = app.strings.label(chosen_id);
        assert_eq!(active.and_then(|node| node.label()), Some(name.as_str()));
    }
}

#[test]
fn choosing_a_margin_reaches_the_keeper_in_the_same_pass_and_the_file() {
    let scratch = Scratch::new("margin");
    let (ctx, mut app, seen) = on_settings(UserSettings::default());
    app.saved = Saved::new(
        UserSettings::default(),
        CameraChoice::Automatic,
        Some(scratch.file()),
    );
    // The list is taller than the 588-point window and this item lies
    // below it in English: a mouse user scrolls to it first.
    let name = app.strings.label("settings-margin-snug");
    wheel_until_node_at_rest(&ctx, &mut app, Role::RadioButton, &name);
    choose_item(&ctx, &mut app, "settings-margin-snug");
    assert_eq!(app.saved.user, margin(CoverMargin::Snug));
    assert_eq!(
        next_start(&app, &seen),
        margin(CoverMargin::Snug).pipeline(false)
    );
    assert_eq!(written(&scratch.file()), None, "written before it stood");
    logic_at(&ctx, &mut app, Some(true), Instant::now() + SAVE_AFTER);
    assert_eq!(written(&scratch.file()), Some(margin(CoverMargin::Snug)));
}

#[test]
fn a_setting_chosen_with_no_loop_running_reaches_the_next_loop() {
    let (ctx, mut app, seen) = on_settings(UserSettings::default());
    // The face-lost group's lines push this item below the 588-point
    // window in English: a mouse user scrolls to it first.
    let name = app.strings.label("settings-margin-very-generous");
    wheel_until_node_inside(&ctx, &mut app, Role::RadioButton, &name);
    choose_item(&ctx, &mut app, "settings-margin-very-generous");
    assert!(app.keeper.wait_for_turn(GUARD));
    assert!(seen.lock().expect("the list").is_empty(), "a loop started");
    app.set_screen(&ctx, Screen::Main);
    pass_of(&ctx, &mut app);
    let expected = margin(CoverMargin::VeryGenerous).pipeline(false);
    assert_eq!(start_number(&app, &seen, 1), expected);
}

#[test]
fn nothing_is_chosen_in_settings_under_the_refusal_dialog() {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    pass_of(&run.ctx, &mut run.app);
    for (id, role) in [
        ("settings-margin-snug", Role::RadioButton),
        (AS_IS_ID, Role::RadioButton),
        (settings_view::STORY_ID, Role::Link),
        (info_view::AUTHOR_ID, Role::Link),
        (info_view::VERSION_ID, Role::Link),
    ] {
        run.app.refusal = None;
        // The list is longer than the window: the click must land on the row.
        let name = run.app.strings.label(id);
        wheel_until_node_inside(&run.ctx, &mut run.app, role, &name);
        click_as_quit_is_refused(&mut run, id);
        assert_eq!(run.app.saved.user, UserSettings::default(), "{id}");
        assert!(run.app.confirm.is_none(), "{id}: asked under the dialog");
        assert_eq!(run.app.screen, Screen::Settings, "{id}");
        // With the dialog shown, a click there is the dialog's.
        shown_twice(&run.ctx, |ui| run.app.both(ui));
        let at = centre_of(&run.ctx, &mut run.app, id);
        click(&run.ctx, at, |ui| run.app.both(ui));
        assert_eq!(run.app.saved.user, UserSettings::default(), "{id}");
        assert_eq!(run.app.screen, Screen::Settings, "{id}");
    }
}

/// Each information row is a link; Enter, Space and a click each open its
/// screen, whose bar's title is the row's own name, announced.
#[test]
fn each_info_row_opens_its_screen_with_its_title() {
    for screen in INFO_SCREENS {
        let ctx = themed();
        let mut app = app(System::Linux);
        app.set_screen(&ctx, Screen::Settings);
        let tree = pass_of(&ctx, &mut app);
        let id = info_title(screen);
        let name = app.strings.label(id);
        let (_, link) = node_of(&tree, Role::Link, &name).expect("no link");
        let described = match screen {
            Screen::Version => Some(env!("CARGO_PKG_VERSION")),
            Screen::Licences => Some(LICENCE),
            _ => None,
        };
        assert_eq!(link.description(), described, "{screen:?}");
        for activate in [Key::Enter, Key::Space] {
            tab_to(&ctx, &mut app, &name);
            frame(&ctx, key(activate), |ui| app.both(ui));
            assert_eq!(app.screen, screen, "{activate:?}");
            let tree = pass_of(&ctx, &mut app);
            let title = tree
                .nodes
                .iter()
                .find(|node| node.role() == Role::Heading && node.label() == Some(name.as_str()));
            let title = title.unwrap_or_else(|| panic!("{screen:?}: no title"));
            assert_eq!(title.live(), Some(Live::Polite), "{screen:?}");
            assert!(bounds(title).bottom() <= tokens::size::TOPBAR, "{screen:?}");
            press(&ctx, &mut app, "window-back");
            assert_eq!(app.screen, Screen::Settings, "{activate:?}");
        }
        // With four face-lost options and 언어 the rows sit below the
        // 588-point window, as in the pseudo locale: a mouse user scrolls to
        // them first. The keyboard above did not need to.
        wheel_until_node_at_rest(&ctx, &mut app, Role::Link, &name);
        let at = centre_of(&ctx, &mut app, id);
        click(&ctx, at, |ui| app.both(ui));
        assert_eq!(app.screen, screen);
    }
}

/// Turns the mouse wheel over the list until the node of `role` named
/// `name` lies wholly between the top bar and the window's bottom; panics
/// after 20.
fn wheel_until_node_inside(ctx: &egui::Context, app: &mut App, role: Role, name: &str) {
    for _ in 0..20 {
        let tree = pass_of(ctx, app);
        let (_, node) = node_of(&tree, role, name).expect("no node");
        let rect = bounds(node);
        if rect.top() >= tokens::size::TOPBAR && rect.bottom() <= tokens::WINDOW_HEIGHT {
            return;
        }
        frame(ctx, wheel(-120.0), |ui| app.both(ui));
    }
    panic!("{name} cannot be reached");
}

/// Turns the mouse wheel over the list until the node of `role` named
/// `name` lies inside the window, then lets the list come to rest (egui
/// spreads a wheel's scroll over the passes after it, so a click aimed
/// earlier falls where the row was). Panics unless the node came to rest
/// wholly between the top bar and the window's bottom.
fn wheel_until_node_at_rest(ctx: &egui::Context, app: &mut App, role: Role, name: &str) {
    let rect_now = |app: &mut App| {
        let tree = pass_of(ctx, app);
        let (_, node) = node_of(&tree, role, name).unwrap_or_else(|| panic!("no {name}"));
        bounds(node)
    };
    let inside =
        |rect: Rect| rect.top() >= tokens::size::TOPBAR && rect.bottom() <= tokens::WINDOW_HEIGHT;
    for _ in 0..20 {
        if inside(rect_now(app)) {
            break;
        }
        frame(ctx, wheel(-120.0), |ui| app.both(ui));
    }
    let mut last = rect_now(app);
    let mut rested = false;
    for _ in 0..60 {
        let now = rect_now(app);
        if now == last {
            rested = true;
            break;
        }
        last = now;
    }
    assert!(rested, "{name} never came to rest: last at {last:?}");
    assert!(
        inside(last),
        "{name} came to rest at {last:?}, not inside the window's content {}..{}",
        tokens::size::TOPBAR,
        tokens::WINDOW_HEIGHT
    );
}

#[test]
fn escape_that_drops_group_focus_does_not_leave_settings() {
    let ctx = themed();
    let mut app = app(System::Windows);
    app.set_screen(&ctx, Screen::Settings);
    pass_of(&ctx, &mut app);
    tab_to(&ctx, &mut app, "Cover size");
    escape(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Settings);
    assert_eq!(ctx.memory(|memory| memory.focused()), None);
    escape(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Main);
}

#[test]
fn keyboard_only_main_to_settings_to_each_info_screen_and_back() {
    for screen in INFO_SCREENS {
        let ctx = themed();
        let mut app = app(System::Windows);
        pass_of(&ctx, &mut app);
        let settings = app.strings.label("window-settings");
        tab_to(&ctx, &mut app, &settings);
        frame(&ctx, key(Key::Enter), |ui| app.both(ui));
        assert_eq!(app.screen, Screen::Settings);
        let row = app.strings.label(info_title(screen));
        tab_to(&ctx, &mut app, &row);
        frame(&ctx, key(Key::Enter), |ui| app.both(ui));
        assert_eq!(app.screen, screen);
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Settings, "{screen:?}");
        // The return gave the row the focus: one Escape drops it.
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Settings, "{screen:?}");
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Main, "{screen:?}");
    }
}

/// The mouse wheel over the list, `points` up (negative: the content moves
/// up, showing what is below).
fn wheel(points: f32) -> Vec<Event> {
    let over = Pos2::new(
        tokens::size::WINDOW_WIDTH / 2.0,
        tokens::WINDOW_HEIGHT / 2.0,
    );
    vec![
        Event::PointerMoved(over),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, points),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

#[test]
fn settings_fits_and_scrolls_at_588_points_in_the_pseudo_locale() {
    let ctx = themed();
    let mut app = app(System::Windows);
    app.strings = Strings::for_system(Locale::Pseudo, System::Windows);
    // A pseudo run resolves to no stored choice, so the language note shows:
    // the longest the list gets.
    app.language.running = Locale::Pseudo;
    app.set_screen(&ctx, Screen::Settings);
    let tree = pass_of(&ctx, &mut app);
    let note = app.strings.label("settings-language-note");
    assert!(tree.texts().contains(&note), "no language note");
    assert!(tree.of_role(Role::ComboBox).is_some(), "no language select");
    let width = tokens::size::WINDOW_WIDTH;
    for node in &tree.nodes {
        let rect = bounds(node);
        assert!(rect.right() <= width + 0.5, "{:?} {rect:?}", node.label());
    }
    // The last line is the copyright under the licence row.
    let last = app.strings.label(info_view::COPYRIGHT_ID);
    let inside = |tree: &Tree| {
        let rect = bounds(showing(tree, &last).expect("no copyright"));
        rect.top() >= tokens::size::TOPBAR && rect.bottom() <= tokens::WINDOW_HEIGHT
    };
    let mut tree = tree;
    for _ in 0..20 {
        if inside(&tree) {
            break;
        }
        frame(&ctx, wheel(-120.0), |ui| app.both(ui));
        tree = pass_of(&ctx, &mut app);
    }
    assert!(inside(&tree), "the last line cannot be reached");
    let at = centre_of(&ctx, &mut app, info_view::VERSION_ID);
    click(&ctx, at, |ui| app.both(ui));
    assert_eq!(app.screen, Screen::Version);
}

#[test]
fn the_settings_list_names_its_groups_and_items_for_a_screen_reader() {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    let tree = pass_of(&ctx, &mut app);
    let label = |id: &str| app.strings.label(id);
    let groups = [
        (
            "settings-face-lost",
            vec![
                "settings-face-lost-blur",
                "settings-face-lost-cover",
                FREEZE_ID,
                AS_IS_ID,
            ],
        ),
        (
            "settings-margin",
            vec![
                "settings-margin-generous",
                "settings-margin-snug",
                "settings-margin-very-generous",
            ],
        ),
    ];
    let mut above = f32::NEG_INFINITY;
    for (group_id, item_ids) in groups {
        let (_, group) = node_of(&tree, Role::RadioGroup, &label(group_id)).expect("no group");
        assert!(bounds(group).top() >= above, "{group_id} out of order");
        above = bounds(group).bottom();
        let names: Vec<_> = group
            .children()
            .iter()
            .filter_map(|id| tree.node(*id))
            .map(|node| (node.role(), node.label().map(str::to_owned)))
            .collect();
        let expected: Vec<_> = item_ids
            .iter()
            .map(|id| (Role::RadioButton, Some(label(id))))
            .collect();
        assert_eq!(names, expected, "{group_id}");
    }
    // 언어 after them: a select labelled by its heading, showing the stored
    // choice.
    let combo = tree.of_role(Role::ComboBox).expect("no language select");
    assert!(
        bounds(combo).top() >= above,
        "the language select out of order"
    );
    above = bounds(combo).bottom();
    let heading = combo.labelled_by().first().and_then(|id| tree.node(*id));
    assert_eq!(heading.and_then(Node::value), Some("Language"));
    let follow = label("settings-language-system");
    assert_eq!(combo.value(), Some(follow.as_str()));
    let (_, as_is) = node_of(&tree, Role::RadioButton, &label(AS_IS_ID)).expect("no item");
    let detail = label("settings-as-is-detail");
    assert_eq!(as_is.description(), Some(detail.as_str()));
    let (_, freeze) = node_of(&tree, Role::RadioButton, &label(FREEZE_ID)).expect("no item");
    let detail = label("settings-freeze-detail");
    assert_eq!(freeze.description(), Some(detail.as_str()));
    // The four information links after it, in order, the licence row last
    // and described by the licence's identifier.
    for screen in INFO_SCREENS {
        let name = label(info_title(screen));
        let (_, link) = node_of(&tree, Role::Link, &name).expect("no link");
        assert!(bounds(link).top() >= above, "{name} out of order");
        above = bounds(link).bottom();
    }
    let (_, licence) = node_of(&tree, Role::Link, &label(info_view::LICENCES_ID)).expect("no row");
    assert_eq!(licence.description(), Some(info_view::LICENCE));
}

#[test]
fn no_warning_strip_on_settings_for_a_covered_state() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let texts = sub_tree(&strings, Screen::Settings, &covered_facts()).texts();
    for (row, facts) in bare_facts() {
        let view = window_view(&facts);
        let warning = strings.text(view.bare_output_warning().expect("a warning"));
        assert!(!texts.contains(&warning), "{row:?}");
    }
}

// 언어.

/// The bounds of the language select's field in `tree`.
fn language_field(tree: &Tree) -> Rect {
    bounds(tree.of_role(Role::ComboBox).expect("no language select"))
}

/// Whether the language select's list is open.
fn language_open(ctx: &egui::Context) -> bool {
    select::is_open(ctx, settings_view::language_select())
}

/// Turns the wheel over the list until the language select's field lies
/// wholly between the top bar and the window's bottom, then lets the list
/// come to rest; the field's bounds at rest.
fn language_field_at_rest(ctx: &egui::Context, app: &mut App) -> Rect {
    for _ in 0..20 {
        let rect = language_field(&pass_of(ctx, app));
        if rect.top() >= tokens::size::TOPBAR && rect.bottom() <= tokens::WINDOW_HEIGHT {
            break;
        }
        frame(ctx, wheel(-120.0), |ui| app.both(ui));
    }
    let mut last = Rect::NOTHING;
    for _ in 0..60 {
        let now = language_field(&pass_of(ctx, app));
        if now == last {
            break;
        }
        last = now;
    }
    assert!(
        in_view(last),
        "the language select cannot be reached: {last:?}"
    );
    last
}

/// Passes of `app` until the language field stops moving; its bounds.
fn language_field_still(ctx: &egui::Context, app: &mut App) -> Rect {
    let mut last = Rect::NOTHING;
    for _ in 0..60 {
        let now = language_field(&pass_of(ctx, app));
        if now == last {
            break;
        }
        last = now;
    }
    last
}

/// Settings from its top, scrolled by small wheel turns until the
/// language field is cut by the window's bottom: a click on its visible
/// part opens the list within three passes, and the field is then wholly in
/// view.
#[test]
fn a_click_on_the_language_field_cut_by_the_bottom_opens_the_list() {
    let (ctx, mut app) = settings_at_the_top();
    let mut field = language_field_still(&ctx, &mut app);
    // The list's clip ends 16 above the window's bottom (the block's
    // padding): the click aims at least 6 inside it.
    let clip_bottom = tokens::WINDOW_HEIGHT - space::X4;
    for _ in 0..60 {
        if field.top() < clip_bottom - 12.0 {
            break;
        }
        frame(&ctx, wheel(-10.0), |ui| app.both(ui));
        field = language_field_still(&ctx, &mut app);
    }
    assert!(field.top() < clip_bottom - 12.0, "{field:?}");
    assert!(field.bottom() > clip_bottom, "not cut: {field:?}");
    click(&ctx, pos2(field.center().x, field.top() + 6.0), |ui| {
        app.both(ui)
    });
    let mut seen = Vec::new();
    let opened = (0..3).any(|_| {
        let now = language_field(&pass_of(&ctx, &mut app));
        seen.push((language_open(&ctx), now));
        language_open(&ctx) && in_view(now)
    });
    assert!(
        opened,
        "the click did not open the list: {field:?} {seen:?}"
    );
    assert_eq!(app.saved.user.language, LanguageChoice::System);
}

/// Opens the language select's list with a click on its field, scrolled
/// into view first; the tree of the pass after the opening one.
fn open_language_by_click(ctx: &egui::Context, app: &mut App) -> Tree {
    let field = language_field_at_rest(ctx, app);
    click(ctx, field.center(), |ui| app.both(ui));
    pass_of(ctx, app)
}

/// Opens the language select and clicks its entry named by the message
/// `id`.
fn choose_language(ctx: &egui::Context, app: &mut App, id: &str) {
    let name = app.strings.label(id);
    let tree = open_language_by_click(ctx, app);
    let (_, row) = node_of(&tree, Role::ListBoxOption, &name).unwrap_or_else(|| panic!("no {id}"));
    click(ctx, bounds(row).center(), |ui| app.both(ui));
    assert!(!language_open(ctx), "the list stayed open after {id}");
}

/// Scrolls the radio item named by the message `id` into view and clicks it.
fn choose_row(ctx: &egui::Context, app: &mut App, id: &str) {
    let name = app.strings.label(id);
    wheel_until_node_inside(ctx, app, Role::RadioButton, &name);
    // egui spreads a wheel's scroll over the passes after it: let the list
    // come to rest, or the click falls where the row was a pass before.
    let mut last = None;
    for _ in 0..60 {
        let tree = pass_of(ctx, app);
        let (_, node) = node_of(&tree, Role::RadioButton, &name).expect("no item");
        let now = bounds(node);
        if last == Some(now) {
            break;
        }
        last = Some(now);
    }
    choose_item(ctx, app, id);
}

/// Every name and value in a pass of `app`, sorted, each once: a label in
/// view carries its text as its name and its value, one scrolled out of
/// view as one of them.
fn sorted_texts(ctx: &egui::Context, app: &mut App) -> Vec<String> {
    let mut texts = pass_of(ctx, app).texts();
    texts.sort();
    texts.dedup();
    texts
}

#[test]
fn choosing_a_language_changes_no_string_in_this_run_and_shows_the_note() {
    let (ctx, mut app, seen) = on_settings(UserSettings::default());
    let note = app.strings.label("settings-language-note");
    let before = sorted_texts(&ctx, &mut app);
    assert!(!before.contains(&note), "the note before any choice");
    let pipeline_before = next_start(&app, &seen);
    choose_language(&ctx, &mut app, "language-name-ko");
    assert_eq!(app.saved.user.language, LanguageChoice::Ko);
    assert_eq!(app.saved.user.pipeline(false), settings());
    let mut after = sorted_texts(&ctx, &mut app);
    assert!(after.contains(&note), "no note");
    // A label node names its text and holds it as its value too. The
    // select's value is the choice: 한국어 in place of the follow entry.
    after.retain(|text| *text != note && text != "한국어");
    let follow = app.strings.label("settings-language-system");
    let mut before = before;
    before.retain(|text| *text != follow);
    // The title, the bar's names, the groups and their items: all as before.
    assert_eq!(after, before);
    assert_eq!(app.strings.label("settings-title"), "Settings");
    assert_eq!(next_start(&app, &seen), pipeline_before);
}

/// A Korean system: 한국어 and 시스템 언어 따르기 both give the running
/// locale, so no note; English does; choosing back removes it.
#[test]
fn the_note_is_absent_when_the_choice_resolves_to_the_running_locale() {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    app.strings = Strings::for_system(Locale::Ko, System::Macos);
    app.language = StartLanguage {
        running: Locale::Ko,
        system: vec!["ko-KR".to_owned()],
    };
    let note = app.strings.label("settings-language-note");
    let has_note = |ctx: &egui::Context, app: &mut App| pass_of(ctx, app).texts().contains(&note);
    assert!(!has_note(&ctx, &mut app), "시스템 언어 따르기");
    for (id, shown) in [
        ("language-name-ko", false),
        ("language-name-en", true),
        ("settings-language-system", false),
        ("language-name-en", true),
        ("language-name-ko", false),
    ] {
        choose_language(&ctx, &mut app, id);
        assert_eq!(has_note(&ctx, &mut app), shown, "{id}");
    }
}

/// Under the refused Quit's dialog and under the confirmation, an open
/// language list closes without a choice, a click on the field opens
/// nothing, and the select does not keep the keyboard focus, so no key
/// reaches it.
#[test]
fn nothing_opens_or_is_chosen_in_the_language_select_under_a_dialog() {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    let field = language_field_at_rest(&run.ctx, &mut run.app);
    click(&run.ctx, field.center(), |ui| run.app.both(ui));
    assert!(language_open(&run.ctx), "the list did not open");
    run.quit(Some(true));
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    assert!(!language_open(&run.ctx), "open under the refusal");
    click(&run.ctx, field.center(), |ui| run.app.both(ui));
    pass_of(&run.ctx, &mut run.app);
    assert!(!language_open(&run.ctx), "opened under the refusal");
    assert_eq!(run.app.saved.user, UserSettings::default());
    // Under the confirmation, opened as a click on 그대로 보여주기 opens it,
    // with the language select in view and focused, its list open.
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    open_language_by_click(&ctx, &mut app);
    assert!(language_open(&ctx), "the list did not open");
    app.confirm = Some(Confirm {
        focus_pending: true,
        shown_at: None,
    });
    shown_twice(&ctx, |ui| app.both(ui));
    assert!(!language_open(&ctx), "open under the confirmation");
    let select = settings_view::language_select();
    assert!(
        !ctx.memory(|memory| memory.has_focus(select)),
        "still focused"
    );
    let field = language_field(&pass_of(&ctx, &mut app));
    assert!(in_view(field), "the field is out of view");
    click(&ctx, field.center(), |ui| app.both(ui));
    pass_of(&ctx, &mut app);
    assert!(!language_open(&ctx), "opened under the confirmation");
    assert_eq!(app.saved.user, UserSettings::default());
}

/// The language select focused by Tab, on Settings scrolled to the top.
fn tab_to_language(ctx: &egui::Context, app: &mut App) {
    let id = settings_view::language_select();
    for _ in 0..8 {
        frame(ctx, key(Key::Tab), |ui| app.both(ui));
        if ctx.memory(|memory| memory.has_focus(id)) {
            return;
        }
    }
    panic!("Tab never reached the language select");
}

/// After an open list's Escape: the list is closed and the screen is still
/// Settings; the next Escape drops the focus and stays; the one after goes
/// back to the main screen.
fn assert_escape_closes_then_drops_then_goes_back(ctx: &egui::Context, app: &mut App) {
    let id = settings_view::language_select();
    escape(ctx, app);
    assert!(!language_open(ctx), "Escape left the list open");
    assert_eq!(app.screen, Screen::Settings, "Escape went back");
    pass_of(ctx, app);
    assert!(ctx.memory(|memory| memory.has_focus(id)), "the focus left");
    escape(ctx, app);
    assert_eq!(app.screen, Screen::Settings, "the second Escape went back");
    pass_of(ctx, app);
    assert_eq!(ctx.memory(|memory| memory.focused()), None);
    escape(ctx, app);
    assert_eq!(app.screen, Screen::Main, "the third Escape stayed");
}

#[test]
fn escape_closes_a_list_opened_by_keys_before_it_goes_back() {
    let (ctx, mut app) = settings_at_the_top();
    tab_to_language(&ctx, &mut app);
    frame(&ctx, key(Key::ArrowDown), |ui| app.both(ui));
    pass_of(&ctx, &mut app);
    assert!(language_open(&ctx), "Down did not open the list");
    assert_escape_closes_then_drops_then_goes_back(&ctx, &mut app);
}

#[test]
fn escape_closes_a_list_opened_by_a_click_before_it_goes_back() {
    let (ctx, mut app) = settings_at_the_top();
    assert_eq!(ctx.memory(|memory| memory.focused()), None);
    open_language_by_click(&ctx, &mut app);
    assert!(language_open(&ctx), "the click did not open the list");
    assert_escape_closes_then_drops_then_goes_back(&ctx, &mut app);
}

/// The window's Escape rule asks the select itself, not only the focus:
/// with the list open and no focus recorded at the end of the last pass,
/// Escape still does not go back. That state is set up by hand: a user
/// cannot reach it today, as every opening focuses the control. The guard
/// is kept so that the rule does not depend on that.
#[test]
fn escape_does_not_go_back_while_the_language_list_is_open() {
    let (ctx, mut app) = settings_at_the_top();
    open_language_by_click(&ctx, &mut app);
    assert!(language_open(&ctx));
    app.focused_at_end = None;
    escape(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Settings);
}

/// Leaving Settings, hiding the window and the tray's Open each close an
/// open language list, and it is closed when Settings shows again.
#[test]
fn a_screen_change_hiding_and_the_trays_open_close_the_language_list() {
    let (ctx, mut app) = settings_at_the_top();
    open_language_by_click(&ctx, &mut app);
    app.set_screen(&ctx, Screen::Story);
    pass_of(&ctx, &mut app);
    assert!(!language_open(&ctx), "open after leaving Settings");
    app.set_screen(&ctx, Screen::Settings);
    pass_of(&ctx, &mut app);
    assert!(!language_open(&ctx), "open again on Settings");
    open_language_by_click(&ctx, &mut app);
    app.hide(&ctx);
    pass_of(&ctx, &mut app);
    assert!(!language_open(&ctx), "open after hiding");
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    open_language_by_click(&run.ctx, &mut run.app);
    assert!(language_open(&run.ctx), "the list did not open");
    run.record.borrow_mut().queued.push(TrayEvent::Open);
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    assert_eq!(run.app.screen, Screen::Main);
    assert!(!language_open(&run.ctx), "open after the tray's Open");
}

// Keyboard focus below the fold.

/// Whether `rect` lies wholly between the top bar and the window's bottom.
fn in_view(rect: Rect) -> bool {
    rect.top() >= tokens::size::TOPBAR && rect.bottom() <= tokens::WINDOW_HEIGHT
}

/// The bounds of the node of `role` named `name` in `tree`.
fn bounds_of(tree: &Tree, role: Role, name: &str) -> Rect {
    let (_, node) = node_of(tree, role, name).unwrap_or_else(|| panic!("no {name}"));
    bounds(node)
}

/// An English app on Settings at 588 points, scrolled to the top.
fn settings_at_the_top() -> (egui::Context, App) {
    let ctx = themed();
    let mut app = app(System::Windows);
    app.set_screen(&ctx, Screen::Settings);
    pass_of(&ctx, &mut app);
    (ctx, app)
}

#[test]
fn tab_to_the_language_group_scrolls_it_into_view() {
    let (ctx, mut app) = settings_at_the_top();
    let tree = pass_of(&ctx, &mut app);
    assert!(!in_view(language_field(&tree)), "already in view");
    tab_to_language(&ctx, &mut app);
    let rect = language_field(&pass_of(&ctx, &mut app));
    assert!(in_view(rect), "{rect:?}");
}

#[test]
fn tab_to_each_info_row_scrolls_it_into_view() {
    for screen in INFO_SCREENS {
        let (ctx, mut app) = settings_at_the_top();
        let row = app.strings.label(info_title(screen));
        let tree = pass_of(&ctx, &mut app);
        assert!(
            !in_view(bounds_of(&tree, Role::Link, &row)),
            "{row} already in view"
        );
        tab_to(&ctx, &mut app, &row);
        let tree = pass_of(&ctx, &mut app);
        let rect = bounds_of(&tree, Role::Link, &row);
        assert!(in_view(rect), "{row}: {rect:?}");
    }
}

/// Tab from the top bar through the whole list, four face-lost options and
/// 언어 included, to 오픈소스 라이선스: every stop in the list is wholly in
/// view in the pass after the Tab that reached it.
#[test]
fn every_tab_stop_in_the_settings_list_is_in_view() {
    let (ctx, mut app) = settings_at_the_top();
    let label = |id: &str| app.strings.label(id);
    let groups = ["settings-face-lost", "settings-margin", "settings-language"].map(label);
    let rows = INFO_SCREENS.map(|screen| label(info_title(screen)));
    let about = rows[3].clone();
    let tree = pass_of(&ctx, &mut app);
    let (_, face_lost) = node_of(&tree, Role::RadioGroup, &groups[0]).expect("no group");
    assert_eq!(face_lost.children().len(), 4, "four face-lost options");
    // Below the window before any Tab, so the loop proves Tab scrolls it in.
    let (_, version_row) = node_of(&tree, Role::Link, &about).expect("no version row");
    assert!(
        !in_view(bounds(version_row)),
        "the version row starts in view"
    );
    let mut stops = Vec::new();
    for _ in 0..15 {
        frame(&ctx, key(Key::Tab), |ui| app.both(ui));
        let tree = pass_of(&ctx, &mut app);
        let focus = tree.focus.as_ref().expect("nothing has the focus");
        // The language select has no name of its own: its heading's text.
        let heading = focus.labelled_by().first().and_then(|id| tree.node(*id));
        let name = focus
            .label()
            .or(heading.and_then(Node::value))
            .unwrap_or_default()
            .to_owned();
        let in_list =
            matches!(focus.role(), Role::RadioGroup | Role::ComboBox) || rows.contains(&name);
        if in_list {
            let rect = bounds(focus);
            assert!(in_view(rect), "{name}: {rect:?}");
            stops.push(name.clone());
        }
        if name == about {
            break;
        }
    }
    let expected: Vec<String> = groups.iter().chain(&rows).cloned().collect();
    assert_eq!(stops, expected);
}

/// With a bare-face warning above the list, the row Tab reaches is shown
/// below the strip, not under it.
#[test]
fn tab_to_the_version_row_scrolls_it_below_the_warning_strip() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let (_, facts) = bare_facts().into_iter().next().expect("a row");
    let warning = strings.text(
        window_view(&facts)
            .bare_output_warning()
            .expect("a warning"),
    );
    let about = strings.label(info_view::VERSION_ID);
    let ctx = themed();
    let start = english_start();
    let mut paint = |ui: &mut Ui| {
        let user = UserSettings::default();
        paint_sub(
            ui,
            System::Macos,
            (&strings, &start),
            Screen::Settings,
            &facts,
            (&user, None, true, Covering::On),
            None,
        );
    };
    frame(&ctx, Vec::new(), &mut paint);
    let mut reached = false;
    for _ in 0..14 {
        let tree = frame(&ctx, key(Key::Tab), &mut paint);
        if tree.focus.as_ref().and_then(|node| node.label()) == Some(about.as_str()) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reached {about}");
    let tree = frame(&ctx, Vec::new(), &mut paint);
    let strip = bounds(showing(&tree, &warning).expect("no warning"));
    let row = bounds_of(&tree, Role::Link, &about);
    assert!(row.top() >= strip.bottom(), "{row:?} under {strip:?}");
    assert!(row.bottom() <= tokens::WINDOW_HEIGHT, "{row:?}");
}

/// The list is scrolled so that 그대로 보여주기 shows but the group's first
/// rows do not; when the confirmation closes and the group takes the focus
/// back, the whole group is brought into view.
#[test]
fn the_group_refocused_after_the_confirmation_is_in_view() {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    let group = app.strings.label("settings-face-lost");
    for _ in 0..20 {
        let tree = pass_of(&ctx, &mut app);
        if bounds_of(&tree, Role::RadioGroup, &group).top() < tokens::size::TOPBAR {
            break;
        }
        frame(&ctx, wheel(-20.0), |ui| app.both(ui));
    }
    let tree = pass_of(&ctx, &mut app);
    assert!(
        !in_view(bounds_of(&tree, Role::RadioGroup, &group)),
        "in view"
    );
    let as_is = bounds_of(&tree, Role::RadioButton, &app.strings.label(AS_IS_ID));
    assert!(in_view(as_is), "{as_is:?}");
    open_confirmation(&ctx, &mut app);
    press_button(&ctx, &mut app, "confirm-as-is-keep");
    assert!(app.confirm.is_none(), "the confirmation is still open");
    // The pass that asks for the focus, then the one that draws it.
    pass_of(&ctx, &mut app);
    pass_of(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(
        tree.focus.as_ref().and_then(|node| node.label()),
        Some(group.as_str())
    );
    let rect = bounds_of(&tree, Role::RadioGroup, &group);
    assert!(in_view(rect), "{rect:?}");
}

/// The 가리는 범위 group has the focus with its last row below the window's
/// bottom: the arrows bring the row they choose into view.
#[test]
fn an_arrow_in_a_group_keeps_the_chosen_item_in_view() {
    let (ctx, mut app) = settings_at_the_top();
    let group = app.strings.label("settings-margin");
    tab_to(&ctx, &mut app, &group);
    let last = app.strings.label("settings-margin-very-generous");
    // The wheel moves the list back up until the last row is below the
    // fold; the group keeps the focus, as the pointer presses nothing.
    for _ in 0..20 {
        let tree = pass_of(&ctx, &mut app);
        if bounds_of(&tree, Role::RadioButton, &last).bottom() > tokens::WINDOW_HEIGHT {
            break;
        }
        frame(&ctx, wheel(40.0), |ui| app.both(ui));
    }
    let tree = pass_of(&ctx, &mut app);
    assert!(!in_view(bounds_of(&tree, Role::RadioButton, &last)));
    frame(&ctx, key(Key::ArrowDown), |ui| app.both(ui));
    frame(&ctx, key(Key::ArrowDown), |ui| app.both(ui));
    assert_eq!(app.saved.user.margin, CoverMargin::VeryGenerous);
    let tree = pass_of(&ctx, &mut app);
    let rect = bounds_of(&tree, Role::RadioButton, &last);
    assert!(in_view(rect), "{rect:?}");
}

/// A click on a row that shows of a group partly below the fold does not
/// bring the whole group into view.
#[test]
fn a_click_in_the_list_does_not_scroll_it() {
    let (ctx, mut app) = settings_at_the_top();
    let group = app.strings.label("settings-margin");
    // At the top, the 가리는 범위 group's last row is below the fold.
    let tree = pass_of(&ctx, &mut app);
    let before = bounds_of(&tree, Role::RadioGroup, &group);
    assert!(before.bottom() > tokens::WINDOW_HEIGHT, "{before:?}");
    let name = app.strings.label("settings-margin-snug");
    let rect = bounds_of(&tree, Role::RadioButton, &name);
    let at = pos2(rect.center().x, rect.top().max(tokens::size::TOPBAR) + 4.0);
    assert!(
        at.y < tokens::WINDOW_HEIGHT - 1.0,
        "the row is not on screen"
    );
    click(&ctx, at, |ui| app.both(ui));
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(bounds_of(&tree, Role::RadioGroup, &group), before);
    assert_eq!(app.saved.user.margin, CoverMargin::Snug);
}

// 영상에서 얼굴을 못 찾을 때 and its confirmation.

#[test]
fn the_face_lost_group_shows_the_stored_choice() {
    let ids = [
        (FaceLost::Blur, "settings-face-lost-blur"),
        (FaceLost::Cover, "settings-face-lost-cover"),
        (FaceLost::Freeze, FREEZE_ID),
        (FaceLost::AsIs, AS_IS_ID),
    ];
    for (stored, chosen_id) in ids {
        let (ctx, mut app, _) = on_settings(face_lost(stored));
        let tree = pass_of(&ctx, &mut app);
        for (_, id) in ids {
            assert_eq!(is_on(&tree, &app, id), id == chosen_id, "{stored:?} {id}");
        }
        let detail = app.strings.label("settings-as-is-detail");
        let name = app.strings.label(AS_IS_ID);
        let (_, as_is) = node_of(&tree, Role::RadioButton, &name).expect("no item");
        assert_eq!(as_is.description(), Some(detail.as_str()), "{stored:?}");
        assert!(app.confirm.is_none(), "{stored:?}");
    }
}

#[test]
fn choosing_blur_or_cover_asks_nothing_and_reaches_the_keeper() {
    let (ctx, mut app, seen) = on_settings(UserSettings::default());
    choose_item(&ctx, &mut app, "settings-face-lost-cover");
    assert!(app.confirm.is_none());
    assert_eq!(app.saved.user, face_lost(FaceLost::Cover));
    assert_eq!(
        next_start(&app, &seen),
        face_lost(FaceLost::Cover).pipeline(false)
    );
    choose_item(&ctx, &mut app, "settings-face-lost-blur");
    assert!(app.confirm.is_none());
    assert_eq!(app.saved.user, face_lost(FaceLost::Blur));
    assert_eq!(
        next_start(&app, &seen),
        face_lost(FaceLost::Blur).pipeline(false)
    );
}

/// 영상을 끄기 reaches the keeper as the solid cover, with a picture ready
/// or not; a picture is named only under the 이미지 background with one
/// ready.
#[test]
fn choosing_cover_asks_for_the_solid_cover() {
    for background in [BackgroundEffect::None, BackgroundEffect::Picture] {
        for picture in [true, false] {
            let user = UserSettings {
                background,
                ..UserSettings::default()
            };
            let (ctx, mut app, seen) = on_settings(user);
            app.ready = picture.then(|| app.saved.user.background_picture.id());
            choose_item(&ctx, &mut app, "settings-face-lost-cover");
            let case = format!("{background:?} {picture}");
            assert_eq!(app.saved.user.face_lost, FaceLost::Cover, "{case}");
            let asked = next_start(&app, &seen);
            assert_eq!(asked.face_lost, FaceLostSetting::WholeFrameCover, "{case}");
            let named = background == BackgroundEffect::Picture && picture;
            assert_eq!(asked.render.picture.is_some(), named, "{case}");
        }
    }
}

/// One pass of `app` with `events`, which must not show 그대로 보여주기 as
/// chosen.
fn watched(ctx: &egui::Context, app: &mut App, events: Vec<Event>) {
    let tree = frame(ctx, events, |ui| app.both(ui));
    assert!(!is_on(&tree, app, AS_IS_ID), "a pass shows as-is chosen");
}

/// The stored value, the keeper's settings and the open confirmation after
/// a case of `show_as_is_is_not_chosen_by_an_arrow_alone`; two more passes
/// with the dialog shown, watched too.
fn still_covered(ctx: &egui::Context, app: &mut App, seen: &Starts, stored: FaceLost) {
    for _ in 0..2 {
        watched(ctx, app, Vec::new());
    }
    assert!(app.confirm.is_some(), "no confirmation");
    assert_eq!(app.saved.user, face_lost(stored));
    assert_eq!(next_start(app, seen), face_lost(stored).pipeline(false));
}

#[test]
fn show_as_is_is_not_chosen_by_an_arrow_alone() {
    // One arrow from 멈추기, the item before 그대로 보여주기, down or right.
    for arrow in [Key::ArrowDown, Key::ArrowRight] {
        let (ctx, mut app, seen) = on_settings(face_lost(FaceLost::Freeze));
        tab_to(&ctx, &mut app, FACE_LOST_GROUP);
        watched(&ctx, &mut app, key(arrow));
        still_covered(&ctx, &mut app, &seen, FaceLost::Freeze);
    }
    // ArrowDown held from 가리기: the first repeat stores 멈추기, the
    // second asks, the third reaches the pass that first shows the dialog.
    let (ctx, mut app, seen) = on_settings(face_lost(FaceLost::Cover));
    tab_to(&ctx, &mut app, FACE_LOST_GROUP);
    watched(&ctx, &mut app, pressed(Key::ArrowDown, false));
    assert_eq!(app.saved.user, face_lost(FaceLost::Freeze));
    assert!(app.confirm.is_none());
    watched(&ctx, &mut app, pressed(Key::ArrowDown, true));
    assert!(app.confirm.is_some(), "the second did not ask");
    watched(&ctx, &mut app, pressed(Key::ArrowDown, true));
    still_covered(&ctx, &mut app, &seen, FaceLost::Freeze);
    // Arrows after a click in the focused group.
    let (ctx, mut app, seen) = on_settings(face_lost(FaceLost::Blur));
    tab_to(&ctx, &mut app, FACE_LOST_GROUP);
    choose_item(&ctx, &mut app, FREEZE_ID);
    assert_eq!(app.saved.user, face_lost(FaceLost::Freeze));
    watched(&ctx, &mut app, key(Key::ArrowDown));
    still_covered(&ctx, &mut app, &seen, FaceLost::Freeze);
    // An accessibility client's click on the item.
    let (ctx, mut app, seen) = on_settings(face_lost(FaceLost::Blur));
    let tree = pass_of(&ctx, &mut app);
    let name = app.strings.label(AS_IS_ID);
    let (target, _) = node_of(&tree, Role::RadioButton, &name).expect("no item");
    let request = egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: target,
        data: None,
    };
    watched(&ctx, &mut app, vec![Event::AccessKitActionRequest(request)]);
    still_covered(&ctx, &mut app, &seen, FaceLost::Blur);
}

#[test]
fn a_click_on_show_as_is_opens_the_confirmation_and_chooses_nothing() {
    let (ctx, mut app, seen) = on_settings(UserSettings::default());
    let tree = open_confirmation(&ctx, &mut app);
    assert_eq!(app.saved.user, UserSettings::default());
    assert!(!is_on(&tree, &app, AS_IS_ID));
    let texts = tree.texts();
    for id in ["confirm-as-is-title", "confirm-as-is-body"] {
        assert!(texts.contains(&app.strings.label(id)), "no {id}");
    }
    for id in ["confirm-as-is-keep", "confirm-as-is-show"] {
        let name = app.strings.label(id);
        assert!(node_of(&tree, Role::Button, &name).is_some(), "no {id}");
    }
    assert_eq!(next_start(&app, &seen), settings());
}

#[test]
fn escape_a_click_outside_and_the_default_button_keep_the_cover() {
    for way in ["escape", "outside", "keep"] {
        let (ctx, mut app, seen) = on_settings(UserSettings::default());
        open_confirmation(&ctx, &mut app);
        match way {
            "escape" => escape(&ctx, &mut app),
            "outside" => {
                let beside = Pos2::new(8.0, tokens::WINDOW_HEIGHT - 8.0);
                click(&ctx, beside, |ui| app.both(ui));
            }
            _ => press_button(&ctx, &mut app, "confirm-as-is-keep"),
        }
        assert!(app.confirm.is_none(), "{way}: still open");
        assert_eq!(app.saved.user, UserSettings::default(), "{way}");
        assert!(!app.saved.unsaved, "{way}");
        assert_eq!(app.screen, Screen::Settings, "{way}");
        assert_eq!(next_start(&app, &seen), settings(), "{way}");
    }
}

#[test]
fn only_the_confirm_button_stores_as_is_and_tells_the_keeper() {
    let (ctx, mut app, seen) = on_settings(UserSettings::default());
    open_confirmation(&ctx, &mut app);
    press_button(&ctx, &mut app, "confirm-as-is-show");
    assert!(app.confirm.is_none());
    assert_eq!(app.saved.user, face_lost(FaceLost::AsIs));
    let start = next_start(&app, &seen);
    assert_eq!(start.face_lost, FaceLostSetting::ShowAsIs);
    let tree = pass_of(&ctx, &mut app);
    assert!(
        is_on(&tree, &app, AS_IS_ID),
        "the stored as-is is not shown"
    );
}

#[test]
fn leaving_as_is_asks_nothing() {
    let (ctx, mut app, seen) = on_settings(face_lost(FaceLost::AsIs));
    choose_item(&ctx, &mut app, "settings-face-lost-blur");
    assert!(app.confirm.is_none());
    assert_eq!(app.saved.user, face_lost(FaceLost::Blur));
    assert_eq!(next_start(&app, &seen), settings());
    let (ctx, mut app, _) = on_settings(face_lost(FaceLost::AsIs));
    tab_to(&ctx, &mut app, FACE_LOST_GROUP);
    frame(&ctx, key(Key::ArrowUp), |ui| app.both(ui));
    assert!(app.confirm.is_none());
    assert_eq!(app.saved.user, face_lost(FaceLost::Freeze));
}

#[test]
fn choosing_the_freeze_from_show_as_is_asks_nothing_and_reaches_the_keeper() {
    let (ctx, mut app, seen) = on_settings(face_lost(FaceLost::AsIs));
    choose_item(&ctx, &mut app, FREEZE_ID);
    assert!(app.confirm.is_none());
    assert_eq!(app.saved.user, face_lost(FaceLost::Freeze));
    let start = next_start(&app, &seen);
    assert_eq!(start, face_lost(FaceLost::Freeze).pipeline(false));
    assert_eq!(start.face_lost, FaceLostSetting::Freeze);
    assert!(start.render.keep_covered);
    let tree = pass_of(&ctx, &mut app);
    assert!(is_on(&tree, &app, FREEZE_ID));
}

#[test]
fn choosing_show_as_is_from_the_freeze_still_asks_first() {
    let (ctx, mut app, seen) = on_settings(face_lost(FaceLost::Freeze));
    let tree = open_confirmation(&ctx, &mut app);
    assert!(!is_on(&tree, &app, AS_IS_ID));
    assert!(is_on(&tree, &app, FREEZE_ID));
    assert_eq!(app.saved.user, face_lost(FaceLost::Freeze));
    press_button(&ctx, &mut app, "confirm-as-is-keep");
    assert!(app.confirm.is_none());
    assert_eq!(app.saved.user, face_lost(FaceLost::Freeze));
    let freeze = face_lost(FaceLost::Freeze).pipeline(false);
    assert_eq!(next_start(&app, &seen), freeze);
}

#[test]
fn the_confirmation_opens_with_keep_focused_and_enter_keeps_the_cover() {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    let tree = open_confirmation(&ctx, &mut app);
    let focus = tree.focus.expect("nothing has focus");
    let keep = app.strings.label("confirm-as-is-keep");
    assert_eq!(focus.label(), Some(keep.as_str()));
    assert_eq!(focus.role(), Role::Button);
    frame(&ctx, key(Key::Enter), |ui| app.both(ui));
    assert!(app.confirm.is_none(), "Enter did not close it");
    assert_eq!(app.saved.user, UserSettings::default());
}

#[test]
fn focus_returns_to_the_group_after_the_confirmation_closes() {
    for show in [false, true] {
        let (ctx, mut app, _) = on_settings(UserSettings::default());
        open_confirmation(&ctx, &mut app);
        if show {
            press_button(&ctx, &mut app, "confirm-as-is-show");
        } else {
            frame(&ctx, key(Key::Enter), |ui| app.both(ui));
        }
        assert!(app.confirm.is_none(), "show: {show}");
        // The first pass with no dialog gives the focus back, and it stays.
        for _ in 0..2 {
            let tree = pass_of(&ctx, &mut app);
            let focused = tree.focus.as_ref().and_then(|node| node.label());
            assert_eq!(focused, Some(FACE_LOST_GROUP), "show: {show}");
        }
        let tree = pass_of(&ctx, &mut app);
        let focused = tree.focus.as_ref().and_then(|node| node.label());
        assert_eq!(focused, Some(FACE_LOST_GROUP), "show: {show}");
        let group = settings_view::face_lost_group();
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(group));
    }
}

#[test]
fn closing_to_the_tray_with_the_confirmation_open_keeps_the_cover() {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    open_confirmation(&ctx, &mut app);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    assert!(app.confirm.is_none());
    assert_eq!(app.saved.user, UserSettings::default());
    // The tray's 가림 열기 leaves Settings, and the question with it.
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    let record = tray_on(&mut app);
    open_confirmation(&ctx, &mut app);
    record.borrow_mut().queued.push(TrayEvent::Open);
    pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Main);
    assert!(app.confirm.is_none());
    assert_eq!(app.saved.user, UserSettings::default());
}

#[test]
fn the_confirmation_and_the_refusal_dialog_never_show_together() {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    pass_of(&run.ctx, &mut run.app);
    open_confirmation(&run.ctx, &mut run.app);
    run.quit(Some(true));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    assert!(run.app.confirm.is_none(), "both dialogs are open");
    let tree = shown_twice(&run.ctx, |ui| run.app.both(ui));
    let texts = tree.texts();
    assert!(texts.contains(&run.app.strings.quit_refused(None)));
    let title = run.app.strings.label("confirm-as-is-title");
    assert!(!texts.contains(&title), "the confirmation is drawn");
    assert_eq!(run.app.saved.user, UserSettings::default());
}

/// The click on a row under the dialog is taken by the modal's backdrop,
/// which closes the dialog; the list never sees it.
#[test]
fn nothing_navigates_or_is_chosen_under_the_confirmation() {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    open_confirmation(&ctx, &mut app);
    press(&ctx, &mut app, "window-back");
    assert_eq!(app.screen, Screen::Settings, "back left under the dialog");
    open_confirmation(&ctx, &mut app);
    escape(&ctx, &mut app);
    assert!(app.confirm.is_none(), "Escape did not close it");
    assert_eq!(app.screen, Screen::Settings, "Escape went on to leave");
    // The list is taller than the 588-point window and the row lies below
    // it: it is scrolled into view, and let come to rest, while no dialog
    // stands, so the click under the dialog lands where the row is.
    let snug = app.strings.label("settings-margin-snug");
    wheel_until_node_at_rest(&ctx, &mut app, Role::RadioButton, &snug);
    open_confirmation(&ctx, &mut app);
    choose_item(&ctx, &mut app, "settings-margin-snug");
    assert_eq!(app.saved.user, UserSettings::default());
    assert_eq!(app.screen, Screen::Settings);
}

/// The label of the node with the keyboard focus in `tree`.
fn focused_name(tree: &Tree) -> Option<String> {
    tree.focus
        .as_ref()
        .and_then(|node| node.label())
        .map(str::to_owned)
}

#[test]
fn a_held_arrow_does_not_move_the_focus_to_show_as_is() {
    for arrow in [Key::ArrowRight, Key::ArrowDown] {
        let (ctx, mut app, seen) = on_settings(face_lost(FaceLost::Freeze));
        tab_to(&ctx, &mut app, FACE_LOST_GROUP);
        frame(&ctx, pressed(arrow, false), |ui| app.both(ui));
        assert!(app.confirm.is_some(), "{arrow:?} did not ask");
        let mut tree = None;
        for _ in 0..4 {
            tree = Some(frame(&ctx, pressed(arrow, true), |ui| app.both(ui)));
        }
        let keep = app.strings.label("confirm-as-is-keep");
        let tree = tree.expect("four passes ran");
        assert_eq!(focused_name(&tree), Some(keep), "{arrow:?}");
        frame(&ctx, key(Key::Enter), |ui| app.both(ui));
        assert!(app.confirm.is_none(), "{arrow:?}: Enter did not close it");
        assert_eq!(app.saved.user, face_lost(FaceLost::Freeze), "{arrow:?}");
        let freeze = face_lost(FaceLost::Freeze).pipeline(false);
        assert_eq!(next_start(&app, &seen), freeze, "{arrow:?}");
    }
}

/// Shift and Tab pressed together, then released.
fn shift_tab() -> Vec<Event> {
    [true, false]
        .into_iter()
        .map(|pressed| Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        })
        .collect()
}

#[test]
fn tab_moves_between_the_confirmations_buttons() {
    let height = tokens::WINDOW_HEIGHT;
    let start = Instant::now();
    let (ctx, mut app, _, _) = confirmation_at(height, start, as_is_row());
    let keep = app.strings.label("confirm-as-is-keep");
    let show = app.strings.label("confirm-as-is-show");
    // While 그대로 보여주기 is disabled, Tab skips it: egui offers no focus
    // to a disabled widget, so the focus stays on the only one left.
    let pass = |app: &mut App, events| pass_high(&ctx, app, height, start, events);
    assert_eq!(
        focused_name(&pass(&mut app, Vec::new())),
        Some(keep.clone())
    );
    pass(&mut app, key(Key::Tab));
    assert_eq!(
        focused_name(&pass(&mut app, Vec::new())),
        Some(keep.clone())
    );
    // Once it is enabled, Tab and Shift+Tab move between the two.
    let armed = start + CONFIRM_ARMS_AFTER;
    let pass = |app: &mut App, events| pass_high(&ctx, app, height, armed, events);
    pass(&mut app, Vec::new());
    pass(&mut app, key(Key::Tab));
    assert_eq!(focused_name(&pass(&mut app, Vec::new())), Some(show));
    pass(&mut app, shift_tab());
    assert_eq!(focused_name(&pass(&mut app, Vec::new())), Some(keep));
    assert!(app.confirm.is_some());
    assert_eq!(app.saved.user, UserSettings::default());
}

/// One pass of `app` at window `height` and app time `time`, with
/// `events`; its tree. egui's own time still moves 1/60 s a pass, as no
/// input time is given: that is the clock of its double click.
fn pass_high(
    ctx: &egui::Context,
    app: &mut App,
    height: f32,
    time: Instant,
    events: Vec<Event>,
) -> Tree {
    frame_high(ctx, (height, true), events, |ui| app.both_at(ui, time))
}

/// [`pass_high`] with the window not focused: another application is in
/// front.
fn pass_unfocused(
    ctx: &egui::Context,
    app: &mut App,
    height: f32,
    time: Instant,
    events: Vec<Event>,
) -> Tree {
    frame_high(ctx, (height, false), events, |ui| app.both_at(ui, time))
}

/// A click at `at` over three passes, as [`click`] does, at window
/// `height` and app time `time`.
fn click_high(ctx: &egui::Context, app: &mut App, height: f32, time: Instant, at: Pos2) {
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    pass_high(ctx, app, height, time, vec![Event::PointerMoved(at)]);
    pass_high(ctx, app, height, time, vec![button(true)]);
    pass_high(ctx, app, height, time, vec![button(false)]);
}

/// An app on Settings at window `height` whose confirmation was opened by
/// a click on the 그대로 보여주기 row at `at`, all at app time `start`,
/// and shown once after its measuring pass; the button's centre, and what
/// the source remembers.
fn confirmation_at(height: f32, start: Instant, at: Pos2) -> (egui::Context, App, Starts, Pos2) {
    let (ctx, mut app, seen) = on_settings(UserSettings::default());
    pass_high(&ctx, &mut app, height, start, Vec::new());
    click_high(&ctx, &mut app, height, start, at);
    assert!(app.confirm.is_some(), "the row did not ask");
    pass_high(&ctx, &mut app, height, start, Vec::new());
    let tree = pass_high(&ctx, &mut app, height, start, Vec::new());
    let show = app.strings.label("confirm-as-is-show");
    let (_, button) = node_of(&tree, Role::Button, &show).expect("no button");
    (ctx, app, seen, bounds(button).center())
}

/// The centre of the 그대로 보여주기 row at the window's first height.
fn as_is_row() -> Pos2 {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    let name = app.strings.label(AS_IS_ID);
    item_at(&ctx, &mut app, &name)
}

/// The window height at which the confirmation's 그대로 보여주기 button
/// appears over the 그대로 보여주기 row, and that point. The list is laid
/// out from the top and the dialog is centred, so the button moves by half
/// of a change of height: measured at the first height, then solved.
fn height_with_the_button_on_the_row() -> (f32, Pos2) {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    let name = app.strings.label(AS_IS_ID);
    let tree = pass_of(&ctx, &mut app);
    let (_, row) = node_of(&tree, Role::RadioButton, &name).expect("no row");
    let row = bounds(row);
    let tree = open_confirmation(&ctx, &mut app);
    let show = app.strings.label("confirm-as-is-show");
    let (_, button) = node_of(&tree, Role::Button, &show).expect("no button");
    let button = bounds(button);
    let height = tokens::WINDOW_HEIGHT + 2.0 * (row.center().y - button.center().y);
    (height, pos2(button.center().x, row.center().y))
}

#[test]
fn the_second_click_of_a_double_click_does_not_confirm() {
    let (height, at) = height_with_the_button_on_the_row();
    let start = Instant::now();
    // The first click asks; the second, released 5 passes (83 ms of egui's
    // 1/60 s a pass) later at the same point, is the second click of a
    // double click to egui (300 ms, 6 points). The app's own clock is put
    // past the button's pointer delay, so only the double-click rule can
    // refuse it.
    let (ctx, mut app, seen, button) = confirmation_at(height, start, at);
    assert!((button - at).length() < 1.0, "{button:?} {at:?}");
    let armed = start + CONFIRM_ARMS_AFTER;
    click_high(&ctx, &mut app, height, armed, at);
    assert_eq!(
        app.saved.user,
        UserSettings::default(),
        "the double click stored"
    );
    assert!(app.confirm.is_some(), "the dialog closed");
    assert_eq!(next_start(&app, &seen), settings());
    // Long after, a single click on the button stores.
    for _ in 0..30 {
        pass_high(&ctx, &mut app, height, armed, Vec::new());
    }
    click_high(&ctx, &mut app, height, armed, at);
    assert_eq!(app.saved.user, face_lost(FaceLost::AsIs));
}

/// egui counts a second click as a double click only within 300 ms
/// (`InputState::click_count`); a system's double-click time is often
/// longer, so a second click 400 ms after the dialog appeared on the
/// button under the pointer is, to egui, a single click.
#[test]
fn a_slow_double_click_on_the_row_does_not_confirm() {
    let (height, at) = height_with_the_button_on_the_row();
    let start = Instant::now();
    let (ctx, mut app, seen, _) = confirmation_at(height, start, at);
    // 24 passes: 400 ms of egui's time, past its double-click window.
    let slow = start + Duration::from_millis(400);
    for _ in 0..24 {
        pass_high(&ctx, &mut app, height, slow, Vec::new());
    }
    click_high(&ctx, &mut app, height, slow, at);
    assert_eq!(
        app.saved.user,
        UserSettings::default(),
        "the slow click stored"
    );
    assert!(app.confirm.is_some(), "the dialog closed");
    assert_eq!(next_start(&app, &seen), settings());
}

/// A primary press (`down`) or release at `at`.
fn primary(at: Pos2, down: bool) -> Event {
    Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: down,
        modifiers: egui::Modifiers::NONE,
    }
}

/// On the dialog shown at app time `start` with the button over the row:
/// a move and a press on the button at `start + press`, the release at
/// `start + release`, after enough passes that egui counts no double
/// click; the app and what the source remembers.
fn press_then_release(press: u64, release: u64) -> (App, Starts) {
    let (height, at) = height_with_the_button_on_the_row();
    let start = Instant::now();
    let (ctx, mut app, seen, _) = confirmation_at(height, start, at);
    let press_at = start + Duration::from_millis(press);
    for _ in 0..24 {
        pass_high(&ctx, &mut app, height, press_at, Vec::new());
    }
    let moved = vec![Event::PointerMoved(at)];
    pass_high(&ctx, &mut app, height, press_at, moved);
    pass_high(&ctx, &mut app, height, press_at, vec![primary(at, true)]);
    let release_at = start + Duration::from_millis(release);
    pass_high(&ctx, &mut app, height, release_at, vec![primary(at, false)]);
    (app, seen)
}

#[test]
fn a_press_inside_the_delay_released_after_it_does_not_confirm() {
    let (app, seen) = press_then_release(450, 560);
    assert_eq!(
        app.saved.user,
        UserSettings::default(),
        "the late release stored"
    );
    assert!(app.confirm.is_some(), "the dialog closed");
    assert_eq!(next_start(&app, &seen), settings());
}

/// The dialog shown at S with the button over the row, empty passes up to
/// one at S + `before` ms (enough of them that egui counts no double
/// click), then one pass at S + `pass` ms that delivers `events` built
/// with the button's point; the test window.
struct Late {
    ctx: egui::Context,
    app: App,
    seen: Starts,
    height: f32,
    at: Pos2,
    start: Instant,
}

impl Late {
    fn new(before: u64) -> Late {
        let (height, at) = height_with_the_button_on_the_row();
        let start = Instant::now();
        let (ctx, mut app, seen, _) = confirmation_at(height, start, at);
        let then = start + Duration::from_millis(before);
        for _ in 0..24 {
            pass_high(&ctx, &mut app, height, then, Vec::new());
        }
        Late {
            ctx,
            app,
            seen,
            height,
            at,
            start,
        }
    }

    /// One pass at S + `millis` with `events`; its tree.
    fn pass(&mut self, millis: u64, events: Vec<Event>) -> Tree {
        let then = self.start + Duration::from_millis(millis);
        pass_high(&self.ctx, &mut self.app, self.height, then, events)
    }

    /// One pass at S + `millis` with the window not focused; its tree.
    fn pass_unfocused(&mut self, millis: u64) -> Tree {
        let then = self.start + Duration::from_millis(millis);
        pass_unfocused(&self.ctx, &mut self.app, self.height, then, Vec::new())
    }

    /// Empty passes from S + `from` to S + `to` ms, 20 ms apart: as many
    /// as egui needs to count no double click with a click before them.
    fn wait(&mut self, from: u64, to: u64) {
        for millis in (from..=to).step_by(20) {
            self.pass(millis, Vec::new());
        }
    }

    /// A move, a press and a release on the button, in one pass at S +
    /// `millis`.
    fn click_in_one_pass(&mut self, millis: u64) {
        let at = self.at;
        let click = vec![
            Event::PointerMoved(at),
            primary(at, true),
            primary(at, false),
        ];
        self.pass(millis, click);
    }

    /// Whether the button is disabled in `tree`.
    fn disabled(&self, tree: &Tree) -> bool {
        let show = self.app.strings.label("confirm-as-is-show");
        let (_, button) = node_of(tree, Role::Button, &show).expect("no button");
        button.is_disabled()
    }

    fn stored(&self) -> bool {
        self.app.saved.user == face_lost(FaceLost::AsIs)
    }
}

/// The second line, for a system that does not report the window's focus
/// in its viewport information (here `None`, as in every pass of
/// [`pass_high`]): only egui's own input says the window is unfocused,
/// the confirmation stays open, and its button is disabled meanwhile.
#[test]
fn a_click_that_refocuses_the_window_does_not_confirm() {
    let mut late = Late::new(2000);
    late.pass_unfocused(2100);
    // The pass that brings the window back delivers the click that did it.
    let at = late.at;
    let click = vec![
        Event::WindowFocused(true),
        Event::PointerMoved(at),
        primary(at, true),
        primary(at, false),
    ];
    late.pass(2200, click);
    assert!(!late.stored(), "the activating click stored");
    assert!(late.app.confirm.is_some(), "the dialog closed");
    assert_eq!(next_start(&late.app, &late.seen), settings());
    // 500 ms after the window came back, a click stores.
    late.wait(2220, 2700);
    late.pass(2700, vec![Event::PointerMoved(at)]);
    late.pass(2700, vec![primary(at, true)]);
    late.pass(2700, vec![primary(at, false)]);
    assert!(late.stored(), "no click stored after the delay");
}

/// The second line, as [`a_click_that_refocuses_the_window_does_not_confirm`]:
/// the viewport's focus is unknown, egui's input says unfocused.
#[test]
fn losing_focus_disables_the_button_and_it_arms_again_after_the_delay() {
    let mut late = Late::new(1000);
    let tree = late.pass(1000, Vec::new());
    assert!(
        !late.disabled(&tree),
        "not enabled before the window lost focus"
    );
    let tree = late.pass_unfocused(1100);
    assert!(late.disabled(&tree), "enabled in a window without focus");
    let tree = late.pass(1200, Vec::new());
    assert!(late.disabled(&tree), "enabled at once on refocus");
    let seen = repaints(&late.ctx);
    let tree = late.pass(1500, Vec::new());
    assert!(late.disabled(&tree));
    let remaining = Duration::from_millis(200);
    assert!(
        asked(&seen, remaining),
        "{:?}",
        seen.lock().expect("the list")
    );
    let tree = late.pass(1700, Vec::new());
    assert!(!late.disabled(&tree), "not enabled 500 ms after refocus");
}

#[test]
fn losing_focus_closes_the_confirmation_as_keep() {
    let (ctx, mut app, seen) = on_settings(UserSettings::default());
    open_confirmation(&ctx, &mut app);
    let unfocused = input_focused(Some(true), false, Some(false), Vec::new());
    let _ = ctx.run_logic(&unfocused, |ctx| app.on_logic(ctx, Instant::now()));
    assert!(app.confirm.is_none(), "the dialog stayed open");
    assert!(!app.refocus_face_lost, "the group is refocused later");
    assert_eq!(app.saved.user, UserSettings::default());
    assert_eq!(next_start(&app, &seen), settings());
}

/// The window loses focus while it is not drawn: only a logic pass runs.
/// The click that brings it back is matched against the last drawn pass,
/// in which the button was enabled; the button is no longer drawn.
#[test]
fn a_click_with_focus_regained_and_no_unfocused_pass_drawn_does_not_confirm() {
    let mut late = Late::new(2000);
    let tree = late.pass(2000, Vec::new());
    assert!(!late.disabled(&tree), "not armed");
    let unfocused = input_focused(Some(true), false, Some(false), Vec::new());
    let then = late.start + Duration::from_millis(2100);
    let app = &mut late.app;
    let _ = late
        .ctx
        .run_logic(&unfocused, |ctx| app.on_logic(ctx, then));
    let at = late.at;
    let mut back = input_focused(
        Some(true),
        false,
        Some(true),
        vec![
            Event::WindowFocused(true),
            Event::PointerMoved(at),
            primary(at, true),
            primary(at, false),
        ],
    );
    back.screen_rect = Some(Rect::from_min_size(
        Pos2::ZERO,
        vec2(tokens::size::WINDOW_WIDTH, late.height),
    ));
    let then = late.start + Duration::from_millis(2200);
    let mut output = late.ctx.run_ui(back, |ui| late.app.both_at(ui, then));
    output.textures_delta.clear();
    assert!(!late.stored(), "the activating click stored");
    assert!(late.app.confirm.is_none(), "the dialog is still open");
    assert_eq!(next_start(&late.app, &late.seen), settings());
}

#[test]
fn focus_unknown_keeps_the_confirmation_open() {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    open_confirmation(&ctx, &mut app);
    for focused in [None, Some(true)] {
        let given = input_focused(Some(true), false, focused, Vec::new());
        let _ = ctx.run_logic(&given, |ctx| app.on_logic(ctx, Instant::now()));
        assert!(app.confirm.is_some(), "{focused:?} closed it");
    }
}

#[test]
fn a_click_in_a_pass_long_after_a_disabled_one_does_not_confirm() {
    let mut late = Late::new(100);
    let tree = late.pass(100, Vec::new());
    assert!(late.disabled(&tree));
    late.click_in_one_pass(2000);
    assert!(
        !late.stored(),
        "a click judged against a disabled pass stored"
    );
    assert!(late.app.confirm.is_some(), "the dialog closed");
}

/// A fast click whose press and release reach the app in one pass is
/// judged by the time of the pass before it, the latest time its press
/// can be known not to have come before.
#[test]
fn a_press_and_release_in_one_pass_is_judged_as_a_press() {
    for (before, stores) in [(450, false), (500, true), (700, true)] {
        let mut late = Late::new(before);
        let at = late.at;
        let click = vec![
            Event::PointerMoved(at),
            primary(at, true),
            primary(at, false),
        ];
        late.pass(before + 10, click);
        assert_eq!(late.stored(), stores, "the pass before at {before} ms");
    }
}

#[test]
fn a_press_and_release_in_one_late_pass_do_not_confirm() {
    let mut late = Late::new(450);
    let at = late.at;
    let click = vec![
        Event::PointerMoved(at),
        primary(at, true),
        primary(at, false),
    ];
    late.pass(560, click);
    assert!(!late.stored(), "a press from inside the delay stored");
    assert!(late.app.confirm.is_some(), "the dialog closed");
    assert_eq!(next_start(&late.app, &late.seen), settings());
}

#[test]
fn a_release_and_a_new_press_in_one_pass_are_judged_by_the_first_press() {
    let mut late = Late::new(440);
    let at = late.at;
    late.pass(445, vec![Event::PointerMoved(at)]);
    late.pass(450, vec![primary(at, true)]);
    // A pass while the button is held, past the delay: a press in the next
    // pass is armed, so only the order of that pass's events keeps the
    // unarmed press's release from being judged as the new press.
    late.pass(560, Vec::new());
    late.pass(600, vec![primary(at, false), primary(at, true)]);
    assert!(!late.stored(), "the release of an unarmed press stored");
    assert!(late.app.confirm.is_some(), "the dialog closed");
    // The new press came armed: its own release confirms, once it is held
    // past egui's double-click time (a release 33 ms after the first click
    // at the same point would be the second click of a double).
    for millis in (610..=1000).step_by(20) {
        late.pass(millis, Vec::new());
    }
    late.pass(1000, vec![primary(at, false)]);
    assert!(late.stored(), "the armed press's release did not store");
}

#[test]
fn an_unarmed_press_released_then_a_later_press_confirms() {
    let mut late = Late::new(440);
    let at = late.at;
    late.pass(445, vec![Event::PointerMoved(at)]);
    late.pass(450, vec![primary(at, true)]);
    late.pass(560, vec![primary(at, false)]);
    assert!(!late.stored());
    for millis in (600..=900).step_by(20) {
        late.pass(millis, Vec::new());
    }
    late.pass(900, vec![primary(at, true)]);
    late.pass(950, vec![primary(at, false)]);
    assert!(late.stored(), "a dead end: no later click confirms");
}

#[test]
fn an_armed_press_dragged_off_does_not_confirm_and_a_later_click_does() {
    let mut late = Late::new(590);
    let at = late.at;
    let away = pos2(at.x, at.y + 150.0);
    late.pass(595, vec![Event::PointerMoved(at)]);
    late.pass(600, vec![primary(at, true)]);
    late.pass(620, vec![Event::PointerMoved(away)]);
    late.pass(640, vec![primary(away, false)]);
    assert!(!late.stored(), "a press dragged off stored");
    assert!(late.app.confirm.is_some(), "the dialog closed");
    for millis in (660..=1000).step_by(20) {
        late.pass(millis, Vec::new());
    }
    late.pass(1000, vec![Event::PointerMoved(at)]);
    late.pass(1010, vec![primary(at, true)]);
    late.pass(1020, vec![primary(at, false)]);
    assert!(late.stored(), "a later click did not store");
}

#[test]
fn a_press_after_the_delay_confirms_on_release() {
    let (app, seen) = press_then_release(500, 600);
    assert_eq!(app.saved.user, face_lost(FaceLost::AsIs));
    assert!(app.confirm.is_none());
    assert_eq!(next_start(&app, &seen).face_lost, FaceLostSetting::ShowAsIs);
}

#[test]
fn a_pointer_click_after_the_delay_confirms() {
    let (height, row) = (tokens::WINDOW_HEIGHT, as_is_row());
    for after in [CONFIRM_ARMS_AFTER, Duration::from_millis(1500)] {
        let start = Instant::now();
        let (ctx, mut app, _, button) = confirmation_at(height, start, row);
        click_high(&ctx, &mut app, height, start + after, button);
        assert_eq!(app.saved.user, face_lost(FaceLost::AsIs), "{after:?}");
        assert!(app.confirm.is_none(), "{after:?}");
    }
}

#[test]
fn the_keyboard_confirms_once_the_button_is_armed() {
    let height = tokens::WINDOW_HEIGHT;
    let row = as_is_row();
    let start = Instant::now();
    for (after, stores) in [(100, false), (500, true)] {
        let then = start + Duration::from_millis(after);
        // Tab towards 그대로 보여주기, then Enter: inside the delay Tab skips
        // the disabled button and Enter presses 가린 채로 두기.
        let (ctx, mut app, _, _) = confirmation_at(height, start, row);
        pass_high(&ctx, &mut app, height, then, Vec::new());
        pass_high(&ctx, &mut app, height, then, key(Key::Tab));
        pass_high(&ctx, &mut app, height, then, key(Key::Enter));
        let stored = app.saved.user == face_lost(FaceLost::AsIs);
        assert_eq!(stored, stores, "Enter at {after} ms");
        // An accessibility client's click on it.
        let (ctx, mut app, _, _) = confirmation_at(height, start, row);
        let tree = pass_high(&ctx, &mut app, height, then, Vec::new());
        let show = app.strings.label("confirm-as-is-show");
        let (target, _) = node_of(&tree, Role::Button, &show).expect("no button");
        let request = egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: target,
            data: None,
        };
        let events = vec![Event::AccessKitActionRequest(request)];
        pass_high(&ctx, &mut app, height, then, events);
        let stored = app.saved.user == face_lost(FaceLost::AsIs);
        assert_eq!(stored, stores, "AccessKit at {after} ms");
        assert_eq!(app.confirm.is_some(), !stores, "AccessKit at {after} ms");
    }
}

/// The button arms with no input: the pass that draws it disabled asks
/// for the next pass no later than the moment it arms.
#[test]
fn the_dialog_asks_for_a_pass_by_the_time_the_button_arms() {
    let height = tokens::WINDOW_HEIGHT;
    let start = Instant::now();
    let (ctx, mut app, _, _) = confirmation_at(height, start, as_is_row());
    let seen = repaints(&ctx);
    pass_high(
        &ctx,
        &mut app,
        height,
        start + Duration::from_millis(100),
        Vec::new(),
    );
    let remaining = Duration::from_millis(400);
    assert!(
        asked(&seen, remaining),
        "{:?}",
        seen.lock().expect("the list")
    );
    let tree = pass_high(
        &ctx,
        &mut app,
        height,
        start + CONFIRM_ARMS_AFTER,
        Vec::new(),
    );
    let show = app.strings.label("confirm-as-is-show");
    let (_, button) = node_of(&tree, Role::Button, &show).expect("no button");
    assert!(!button.is_disabled(), "not enabled when armed");
}

#[test]
fn keep_is_never_delayed() {
    let height = tokens::WINDOW_HEIGHT;
    let row = as_is_row();
    let start = Instant::now();
    let (ctx, mut app, _, _) = confirmation_at(height, start, row);
    let tree = pass_high(&ctx, &mut app, height, start, Vec::new());
    let keep = app.strings.label("confirm-as-is-keep");
    let (_, node) = node_of(&tree, Role::Button, &keep).expect("no button");
    click_high(&ctx, &mut app, height, start, bounds(node).center());
    assert!(app.confirm.is_none(), "the keep click waited");
    let beside = pos2(8.0, height - 8.0);
    for close in [key(Key::Escape), Vec::new()] {
        let (ctx, mut app, _, _) = confirmation_at(height, start, row);
        if close.is_empty() {
            click_high(&ctx, &mut app, height, start, beside);
        } else {
            pass_high(&ctx, &mut app, height, start, close);
        }
        assert!(app.confirm.is_none(), "Escape or the backdrop waited");
        assert_eq!(app.saved.user, UserSettings::default());
    }
}

#[test]
fn the_list_is_ignored_in_the_pass_that_first_shows_the_confirmation() {
    // An arrow to the focused group in that pass.
    let (ctx, mut app, seen) = on_settings(face_lost(FaceLost::Cover));
    tab_to(&ctx, &mut app, FACE_LOST_GROUP);
    choose_item(&ctx, &mut app, AS_IS_ID);
    assert!(app.confirm.is_some(), "no confirmation");
    frame(&ctx, key(Key::ArrowUp), |ui| app.both(ui));
    assert_eq!(app.saved.user, face_lost(FaceLost::Cover));
    assert!(!app.saved.unsaved);
    let cover = face_lost(FaceLost::Cover).pipeline(false);
    assert_eq!(next_start(&app, &seen), cover);
    // A click on a margin row released in that pass, the ask made by an
    // accessibility client in the pass of the press.
    let (ctx, mut app, seen) = on_settings(UserSettings::default());
    let snug = app.strings.label("settings-margin-snug");
    // The list is taller than the 588-point window and the row lies below
    // it: it is scrolled into view, and let come to rest, before the press,
    // so the release lands where the row is.
    wheel_until_node_at_rest(&ctx, &mut app, Role::RadioButton, &snug);
    let at = item_at(&ctx, &mut app, &snug);
    let tree = frame(&ctx, vec![Event::PointerMoved(at)], |ui| app.both(ui));
    let (target, _) =
        node_of(&tree, Role::RadioButton, &app.strings.label(AS_IS_ID)).expect("no item");
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let ask = Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: target,
        data: None,
    });
    frame(&ctx, vec![ask, button(true)], |ui| app.both(ui));
    assert!(app.confirm.is_some(), "no confirmation");
    frame(&ctx, vec![button(false)], |ui| app.both(ui));
    assert_eq!(app.saved.user, UserSettings::default());
    assert!(!app.saved.unsaved);
    assert_eq!(next_start(&app, &seen), settings());
}

#[test]
fn asking_while_the_refusal_dialog_is_open_opens_no_confirmation() {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    pass_of(&run.ctx, &mut run.app);
    // The refusal opens in the pass of the click's release.
    click_as_quit_is_refused(&mut run, AS_IS_ID);
    assert!(run.app.confirm.is_none(), "asked under the refusal");
    // And with the refusal already shown, an accessibility click.
    let tree = shown_twice(&run.ctx, |ui| run.app.both(ui));
    let name = run.app.strings.label(AS_IS_ID);
    let (target, _) = node_of(&tree, Role::RadioButton, &name).expect("no item");
    let ask = Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: target,
        data: None,
    });
    frame(&run.ctx, vec![ask], |ui| run.app.both(ui));
    let tree = shown_twice(&run.ctx, |ui| run.app.both(ui));
    assert!(run.app.confirm.is_none(), "asked under the refusal");
    let title = run.app.strings.label("confirm-as-is-title");
    assert!(!tree.texts().contains(&title));
    assert!(run.app.refusal.is_some());
    assert_eq!(run.app.saved.user, UserSettings::default());
}

#[test]
fn hiding_right_after_the_confirmation_closed_does_not_refocus_on_a_later_visit() {
    let (ctx, mut app, _) = on_settings(UserSettings::default());
    let record = tray_on(&mut app);
    open_confirmation(&ctx, &mut app);
    frame(&ctx, key(Key::Enter), |ui| app.both(ui));
    assert!(app.confirm.is_none());
    // Closed to the tray before any drawn pass, then shown on Settings.
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    record.borrow_mut().queued.push(TrayEvent::Settings);
    for _ in 0..2 {
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(focused_name(&tree), None);
    }
    assert_eq!(ctx.memory(|memory| memory.focused()), None);
}

// The information screens' bodies.

/// An app on `screen` on `system` in `locale`, after one drawn pass.
fn on_screen(screen: Screen, system: System, locale: Locale) -> (egui::Context, App) {
    let ctx = themed();
    let mut app = app(system);
    app.strings = Strings::for_system(locale, system);
    app.set_screen(&ctx, screen);
    pass_of(&ctx, &mut app);
    (ctx, app)
}

/// An app on 만든이 on `system` in `locale`, after one drawn pass.
fn on_maker(system: System, locale: Locale) -> (egui::Context, App) {
    on_screen(Screen::Maker, system, locale)
}

/// The first node whose name, value or description is `text`.
fn showing<'a>(tree: &'a Tree, text: &str) -> Option<&'a Node> {
    tree.nodes.iter().find(|node| shows(node, text))
}

/// Whether `node` is named `text`, holds it as its value, or is described
/// by it (an address link describes itself by the address it shows); a
/// text run, which is the text inside such a node, is not one of its own.
fn shows(node: &Node, text: &str) -> bool {
    let carried = [node.label(), node.value(), node.description()];
    node.role() != Role::TextRun && carried.contains(&Some(text))
}

/// The addresses each `OpenUrl` of `trees` asks for.
fn opened(trees: &[Tree]) -> Vec<String> {
    trees
        .iter()
        .flat_map(|tree| &tree.commands)
        .filter_map(|command| match command {
            egui::OutputCommand::OpenUrl(open) => Some(open.url.clone()),
            _ => None,
        })
        .collect()
}

/// A click at `pos` (move, press, release); the tree of every pass.
fn click_all(ctx: &egui::Context, app: &mut App, pos: Pos2) -> Vec<Tree> {
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    [Event::PointerMoved(pos), button(true), button(false)]
        .into_iter()
        .map(|event| frame(ctx, vec![event], |ui| app.both(ui)))
        .collect()
}

#[test]
fn the_version_screen_shows_the_builds_own_version() {
    for system in SYSTEMS {
        let (ctx, mut app) = on_screen(Screen::Version, system, Locale::En);
        let tree = pass_of(&ctx, &mut app);
        let name = app.strings.label("about-version");
        assert!(tree.texts().contains(&name), "{system:?}");
        let version = env!("CARGO_PKG_VERSION");
        assert!(showing(&tree, version).is_some(), "{system:?}");
    }
}

/// ui-spec 7.1's Korean, character for character.
const ABOUT_KOREAN: [(&str, &str); 7] = [
    ("about-author", "만든이"),
    ("about-author-name", "윤성훈(Sunghoon Yoon)"),
    (
        "about-author-line",
        "웹사이트와 응용프로그램 개발, 컨설팅을 하고 있어요. 개발 문의는 언제든 환영해요.",
    ),
    ("about-homepage", "홈페이지"),
    ("about-email", "이메일"),
    ("about-version", "버전"),
    ("about-copyright", "Copyright © 2026 Netwalk Studio"),
];

/// Each of [`ABOUT_KOREAN`]'s messages is drawn on one of the information
/// screens or in Settings, in English and Korean, and its Korean is
/// ui-spec 7.1's; 만든이 shows and paints its three addresses.
#[test]
fn the_info_screens_show_the_author_and_the_addresses() {
    for (system, locale) in [
        (System::Macos, Locale::En),
        (System::Macos, Locale::Ko),
        (System::Windows, Locale::En),
    ] {
        let texts: Vec<String> = [
            Screen::Settings,
            Screen::Story,
            Screen::Maker,
            Screen::Version,
        ]
        .into_iter()
        .flat_map(|screen| {
            let (ctx, mut app) = on_screen(screen, system, locale);
            pass_of(&ctx, &mut app).texts()
        })
        .collect();
        let strings = Strings::for_system(locale, system);
        for (id, _) in ABOUT_KOREAN {
            let text = strings.label(id);
            assert_ne!(text, id, "{locale:?}");
            assert!(texts.contains(&text), "{locale:?} {id}");
        }
        let (ctx, mut app) = on_maker(system, locale);
        let tree = pass_of(&ctx, &mut app);
        for data in [info_view::GITHUB, info_view::HOMEPAGE, info_view::EMAIL] {
            assert!(showing(&tree, data).is_some(), "{locale:?} {data}");
            // A link only describes itself by its address: it must also be
            // drawn.
            let drawn = painted(&tree, data);
            assert_eq!(drawn.len(), 1, "{system:?} {locale:?} {data} drawn");
        }
    }
    let korean = Strings::for_system(Locale::Ko, System::Macos);
    for (id, text) in ABOUT_KOREAN {
        assert_eq!(korean.label(id), text, "{id}");
    }
}

/// The three paragraphs that follow `heading` in `readme`, read by lines:
/// the lines after the heading up to the next line that starts a heading
/// or a bold paragraph, blank lines between them dropped.
fn readme_paragraphs<'r>(readme: &'r str, heading: &str) -> Vec<&'r str> {
    readme
        .lines()
        .skip_while(|line| *line != heading)
        .skip(1)
        .take_while(|line| !line.starts_with('#') && !line.starts_with("**"))
        .filter(|line| !line.trim().is_empty())
        .collect()
}

/// The top of the node that shows `text` in `tree`.
fn top_of(tree: &Tree, text: &str) -> f32 {
    bounds(showing(tree, text).unwrap_or_else(|| panic!("no {text}"))).top()
}

/// The texts of `tree`'s labels below the top bar, `warning` left out,
/// top to bottom (the tree's order is not the drawing order).
fn body_texts(tree: &Tree, warning: Option<&str>) -> Vec<String> {
    let mut labels: Vec<(f32, String)> = tree
        .nodes
        .iter()
        .filter(|node| node.role() == Role::Label)
        .filter(|node| bounds(node).top() >= tokens::size::TOPBAR)
        .filter_map(|node| node.label().or(node.value()).map(|text| (node, text)))
        .filter(|(_, text)| Some(*text) != warning)
        .map(|(node, text)| (bounds(node).top(), text.to_owned()))
        .collect();
    labels.sort_by(|a, b| a.0.total_cmp(&b.0));
    labels.into_iter().map(|(_, text)| text).collect()
}

/// 가림을 만든 이유 shows the README's three paragraphs of its language,
/// as the README has them (read by lines, with LF or CRLF line ends, the
/// typographic characters intact), top to bottom, and nothing else under
/// the bar, with or without the bare-face warning; its only heading is the
/// bar's title.
#[test]
fn the_story_is_the_readmes_three_paragraphs() {
    let readme = include_str!("../../../../../README.md");
    let crlf = readme.replace("\r\n", "\n").replace('\n', "\r\n");
    let (_, bare) = bare_facts().into_iter().next().expect("a row");
    for (locale, heading) in [
        (Locale::Ko, "## 가림을 만든 이야기"),
        (Locale::En, "## The Story Behind Garim"),
    ] {
        let paragraphs = readme_paragraphs(readme, heading);
        assert_eq!(paragraphs, readme_paragraphs(&crlf, heading), "{locale:?}");
        assert_eq!(paragraphs.len(), 3, "{locale:?}");
        let strings = Strings::for_system(locale, System::Macos);
        let title = strings.label(settings_view::STORY_ID);
        for (facts, warned) in [(covered_facts(), false), (bare.clone(), true)] {
            let warning = window_view(&facts)
                .bare_output_warning()
                .map(|message| strings.text(message));
            assert_eq!(warning.is_some(), warned, "{locale:?}: the warning");
            let tree = sub_tree(&strings, Screen::Story, &facts);
            let texts = body_texts(&tree, warning.as_deref());
            assert_eq!(texts, paragraphs, "{locale:?} warned {}", warning.is_some());
            let headings: Vec<Option<&str>> = tree
                .nodes
                .iter()
                .filter(|node| node.role() == Role::Heading)
                .map(|node| node.label())
                .collect();
            assert_eq!(headings, [Some(title.as_str())], "{locale:?}");
        }
    }
    let english = Strings::for_system(Locale::En, System::Macos);
    assert!(english.label("about-readme-1").contains('\u{2014}'));
    assert!(english.label("about-readme-2").contains('\u{2019}'));
}

/// 만든이 shows, top to bottom, the rows 이름 and 닉네임 (the name at the
/// left, the value at the right, on one centre), the sentence about the
/// maker's work, and the GitHub, homepage and e-mail rows; the name is the
/// maintainer's one form in both languages.
#[test]
fn the_maker_screen_shows_the_name_the_nickname_the_line_and_three_addresses() {
    for system in SYSTEMS {
        for locale in [Locale::En, Locale::Ko] {
            let case = format!("{system:?} {locale:?}");
            let (ctx, mut app) = on_maker(system, locale);
            let tree = pass_of(&ctx, &mut app);
            let label = |id: &str| app.strings.label(id);
            let rows = [
                ("about-name-label", "about-author-name"),
                ("about-nickname-label", "about-nickname"),
            ];
            for (name, value) in rows {
                let (name, value) = (label(name), label(value));
                let name = bounds(showing(&tree, &name).expect("no name"));
                let value = bounds(showing(&tree, &value).expect("no value"));
                assert!((name.center().y - value.center().y).abs() < 1.0, "{case}");
                assert!(name.right() <= value.left(), "{case}");
            }
            assert_eq!(
                label("about-author-name"),
                "윤성훈(Sunghoon Yoon)",
                "{case}"
            );
            assert_eq!(label("about-nickname"), "N.com", "{case}");
            let order = [
                label("about-name-label"),
                label("about-nickname-label"),
                label("about-author-line"),
                info_view::GITHUB.to_owned(),
                info_view::HOMEPAGE.to_owned(),
                info_view::EMAIL.to_owned(),
            ];
            let tops: Vec<f32> = order.iter().map(|text| top_of(&tree, text)).collect();
            assert!(
                tops.windows(2).all(|pair| pair[0] < pair[1]),
                "{case} {tops:?}"
            );
        }
    }
}

/// A frozen list of `about.ftl` messages, each of which must be drawn
/// somewhere.
const DRAWN_ABOUT: [&str; 18] = [
    "about-author",
    "about-author-name",
    "about-author-line",
    "about-homepage",
    "about-email",
    "about-version",
    "about-update-check",
    "about-update-sentence",
    "about-update-sentence-automatic",
    "about-update-not-automatic",
    "about-update-checking",
    "about-update-latest",
    "about-update-newer",
    "about-update-failed",
    "about-update-releases",
    "about-licences",
    "about-licences-note",
    "about-copyright",
];

/// A frozen list of messages whose Korean and English must not change:
/// the message, its Korean and its English.
const FROZEN_TEXTS: [(&str, &str, &str); 6] = [
    (
        "about-author-line",
        "웹사이트와 응용프로그램 개발, 컨설팅을 하고 있어요. 개발 문의는 언제든 환영해요.",
        "I build websites and applications and do consulting. Development enquiries are always welcome.",
    ),
    (
        "about-licences-note",
        "가림은 GNU General Public License 버전 3 또는 그 이후 버전으로 배포되고, 보증은 없어요. 가림에 포함된 다른 구성 요소는 각자의 라이선스를 따라요.",
        "Garim is released under the GNU General Public License, version 3 or later, and comes with no warranty. The parts it includes keep their own licences.",
    ),
    (
        "about-copyright",
        "Copyright © 2026 Netwalk Studio",
        "Copyright © 2026 Netwalk Studio",
    ),
    (
        "about-update-sentence",
        "누르면 GitHub에 새 버전이 있는지 한 번 물어봐요. 이때 GitHub와 인증서를 확인해 주는 곳은 이 컴퓨터의 IP 주소를, 네트워크의 이름 서버는 어느 사이트를 묻는지를 알 수 있어요.",
        "Pressing this asks GitHub once whether a newer version exists. GitHub and the services that vouch for its certificate can see this computer's IP address, and the network's name service can see which site is asked.",
    ),
    (
        "about-update-sentence-automatic",
        "가림은 하루에 한 번쯤 GitHub에 새 버전이 있는지 물어봐요. 이때 GitHub와 인증서를 확인해 주는 곳은 이 컴퓨터의 IP 주소를, 네트워크의 이름 서버는 어느 사이트를 묻는지를 알 수 있어요. 설정에서 끌 수 있어요.",
        "Garim asks GitHub about once a day whether a newer version exists. GitHub and the services that vouch for its certificate can see this computer's IP address, and the network's name service can see which site is asked. You can turn this off in Settings.",
    ),
    (
        "about-update-not-automatic",
        "이 가림은 스스로 확인하지 않아요.",
        "This copy of Garim does not check by itself.",
    ),
];

/// Every tree Settings and the three screens draw on `system` in `locale`:
/// 버전 over no update check, and over a scripted one in each state and
/// under each note.
fn every_info_tree(system: System, locale: Locale) -> Vec<Tree> {
    let mut trees: Vec<Tree> = [
        Screen::Settings,
        Screen::Story,
        Screen::Maker,
        Screen::Version,
    ]
    .into_iter()
    .map(|screen| {
        let (ctx, mut app) = on_screen(screen, system, locale);
        pass_of(&ctx, &mut app)
    })
    .collect();
    let states = [
        UpdateState::Idle,
        UpdateState::Checking,
        UpdateState::UpToDate,
        newer(),
        UpdateState::Failed(FailureKind::Connect),
    ];
    for state in states {
        for (setting, verdict) in every_note() {
            let (ctx, mut app, script) = version_updating(system, locale, state.clone());
            app.saved.user.auto_update = setting;
            script.set_verdict(verdict);
            trees.push(pass_of(&ctx, &mut app));
        }
    }
    trees
}

/// Each message of [`DRAWN_ABOUT`] is carried by a node of one of the
/// three screens or of Settings, in some state, in English and Korean, on
/// every system (the automatic sentence and the line under it only on
/// macOS, the only system that draws them); the texts that must not
/// change are as frozen; and the version (on 버전, without and with the update check),
/// the licence's identifier (in Settings), the homepage and the e-mail
/// address (on 만든이) and the releases address (on 버전 with a newer
/// release) are painted where they stand.
#[test]
fn every_listed_about_message_is_drawn_on_an_info_screen_or_in_settings() {
    let macos_only = [
        "about-update-sentence-automatic",
        "about-update-not-automatic",
    ];
    for system in SYSTEMS {
        for locale in [Locale::En, Locale::Ko] {
            let trees = every_info_tree(system, locale);
            let drawn = |text: &str| trees.iter().any(|tree| showing(tree, text).is_some());
            let strings = Strings::for_system(locale, system);
            for id in DRAWN_ABOUT {
                if system != System::Macos && macos_only.contains(&id) {
                    continue;
                }
                let text = if id == crate::i18n::UPDATE_NEWER_ID {
                    strings.update_newer(&newer_version(), "2026-12-31")
                } else {
                    strings.label(id)
                };
                assert!(drawn(&text), "{system:?} {locale:?}: {id} not drawn");
            }
            assert_values_painted(system, locale);
        }
    }
    let (korean, english) = (
        Strings::for_system(Locale::Ko, System::Macos),
        Strings::for_system(Locale::En, System::Macos),
    );
    for (id, ko, en) in FROZEN_TEXTS {
        assert_eq!(korean.label(id), ko, "{id}");
        assert_eq!(english.label(id), en, "{id}");
    }
}

/// The version, the licence's identifier, the homepage, the e-mail address
/// and the releases address are painted, each on the screen that shows it,
/// on `system` in `locale`.
fn assert_values_painted(system: System, locale: Locale) {
    let case = format!("{system:?} {locale:?}");
    let version = env!("CARGO_PKG_VERSION");
    let (ctx, mut app) = on_screen(Screen::Version, system, locale);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(painted(&tree, version).len(), 1, "{case}: version, no key");
    let (ctx, mut app, _) = version_updating(system, locale, UpdateState::Idle);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(painted(&tree, version).len(), 1, "{case}: version, a key");
    let (ctx, mut app, _) = version_updating(system, locale, newer());
    let tree = pass_of(&ctx, &mut app);
    let releases = painted(&tree, info_view::RELEASES_SHOWN);
    assert_eq!(releases.len(), 1, "{case}: releases");
    let (ctx, mut app) = on_maker(system, locale);
    let tree = pass_of(&ctx, &mut app);
    for address in [info_view::HOMEPAGE, info_view::EMAIL] {
        assert_eq!(painted(&tree, address).len(), 1, "{case}: {address}");
    }
    let (ctx, mut app) = on_screen(Screen::Settings, system, locale);
    wheel_until_shown_inside(&ctx, &mut app, info_view::LICENCE);
    let tree = pass_of(&ctx, &mut app);
    let licence = painted(&tree, info_view::LICENCE);
    assert_eq!(licence.len(), 1, "{case}: licence");
}

/// What a drag from `from` to `to` and then the copy key put on the
/// clipboard: the text of every `CopyText` in those passes.
fn copied(ctx: &egui::Context, app: &mut App, from: Pos2, to: Pos2) -> Vec<String> {
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let passes = [
        vec![Event::PointerMoved(from)],
        vec![button(from, true)],
        vec![Event::PointerMoved(to)],
        vec![button(to, false)],
        vec![Event::Copy],
    ];
    passes
        .into_iter()
        .map(|events| frame(ctx, events, |ui| app.both(ui)))
        .flat_map(|tree| tree.commands)
        .filter_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text),
            _ => None,
        })
        .collect()
}

/// A drag across each text of the four screens (on the licence screen the
/// notice, a work's name and an attribution), of the licence's full text
/// (the header's copyright line and a heading), and across the licence note and the copyright
/// line in Settings, then the copy key, copies nothing.
#[test]
fn nothing_on_the_info_screens_can_be_selected_or_copied() {
    for system in SYSTEMS {
        let strings = Strings::for_system(Locale::En, system);
        let cases = [
            (
                Screen::Story,
                vec![
                    strings.label("about-readme-1"),
                    strings.label("about-readme-3"),
                ],
            ),
            (
                Screen::Maker,
                vec![
                    strings.label("about-author-name"),
                    strings.label("about-nickname"),
                    strings.label("about-author-line"),
                    info_view::GITHUB.to_owned(),
                    info_view::HOMEPAGE.to_owned(),
                    info_view::EMAIL.to_owned(),
                ],
            ),
            (Screen::Version, vec![env!("CARGO_PKG_VERSION").to_owned()]),
            (
                Screen::Licences,
                vec![
                    strings.label("licences-notice-terms"),
                    strings.label("licences-yunet"),
                    "Copyright (c) 2020 Shiqi Yu".to_owned(),
                ],
            ),
            (
                Screen::LicenceText,
                vec![
                    "Copyright (C) 2007 Free Software Foundation, Inc. <https://fsf.org/>"
                        .to_owned(),
                    "0. Definitions.".to_owned(),
                ],
            ),
            (
                Screen::Settings,
                vec![
                    strings.label(info_view::LICENCES_NOTE_ID),
                    strings.label(info_view::COPYRIGHT_ID),
                ],
            ),
        ];
        for (screen, texts) in cases {
            let (ctx, mut app) = on_screen(screen, system, Locale::En);
            for text in texts {
                wheel_until_shown_inside(&ctx, &mut app, &text);
                let tree = pass_of(&ctx, &mut app);
                let rect = bounds(showing(&tree, &text).expect("no text"));
                let (from, to) = (rect.left_center() + vec2(1.0, 0.0), rect.right_center());
                let got = copied(&ctx, &mut app, from, to);
                assert_eq!(got, Vec::<String>::new(), "{system:?} {screen:?} {text}");
            }
        }
    }
}

/// The licences row's value as the workspace's manifest gives it.
const LICENCE: &str = "GPL-3.0-or-later";

/// The licences row's name, the sentence under it and the copyright line
/// under that, in `app`'s language.
fn licences_texts(app: &App) -> [String; 3] {
    [
        app.strings.label("about-licences"),
        app.strings.label("about-licences-note"),
        app.strings.label("about-copyright"),
    ]
}

/// Scrolls the screen until the node showing `text` lies inside the window.
fn wheel_until_shown_inside(ctx: &egui::Context, app: &mut App, text: &str) {
    for _ in 0..40 {
        let tree = pass_of(ctx, app);
        let rect = bounds(showing(&tree, text).expect("no node"));
        if rect.top() >= tokens::size::TOPBAR && rect.bottom() <= tokens::WINDOW_HEIGHT {
            return;
        }
        frame(ctx, wheel(-120.0), |ui| app.both(ui));
    }
    panic!("{text} never came inside the window");
}

/// Settings has the licence row, a link described by the licence's
/// identifier, with its note and copyright line as labels under it, and
/// no diagnostics row; a click on the note or the copyright line asks for
/// nothing and moves nothing.
#[test]
fn settings_has_a_licence_link_and_no_diagnostics_row() {
    for system in SYSTEMS {
        for locale in [Locale::En, Locale::Ko] {
            let (ctx, mut app) = on_screen(Screen::Settings, system, locale);
            let asked = opener_on(&mut app);
            let tree = pass_of(&ctx, &mut app);
            let roles = [Role::Link, Role::Label, Role::Label];
            for (text, role) in licences_texts(&app).into_iter().zip(roles) {
                assert_ne!(text, "", "{system:?} {locale:?}");
                let nodes: Vec<&Node> = tree.nodes.iter().filter(|n| shows(n, &text)).collect();
                assert_eq!(nodes.len(), 1, "{system:?} {locale:?} {text}");
                assert_eq!(nodes[0].role(), role, "{system:?} {locale:?} {text}");
            }
            let row = showing(&tree, LICENCE).expect("no identifier");
            assert_eq!(row.role(), Role::Link, "{system:?} {locale:?}");
            for screen in SUB_SCREENS {
                let (ctx, mut other) = on_screen(screen, system, locale);
                for text in pass_of(&ctx, &mut other).texts() {
                    let lower = text.to_lowercase();
                    for absent in ["문제 진단", "diagnos"] {
                        assert!(!lower.contains(absent), "{system:?} {locale:?}: {text}");
                    }
                }
            }
            for text in licences_texts(&app).into_iter().skip(1) {
                wheel_until_shown_inside(&ctx, &mut app, &text);
                let tree = pass_of(&ctx, &mut app);
                let at = bounds(showing(&tree, &text).expect("no node")).center();
                let trees = click_all(&ctx, &mut app, at);
                assert_eq!(opened(&trees), Vec::<String>::new(), "{system:?} {text}");
                assert!(asked.borrow().is_empty(), "{system:?} {locale:?} {text}");
                assert_eq!(app.screen, Screen::Settings, "{system:?} {text}");
                let focus = trees.last().and_then(|tree| tree.focus.clone());
                let focus = focus.filter(|node| node.role() != Role::Window);
                assert!(focus.is_none(), "{system:?} {text}: {focus:?}");
            }
        }
    }
}

#[test]
fn the_licences_row_is_the_same_on_every_system() {
    for locale in [Locale::En, Locale::Ko, Locale::Pseudo] {
        let shown: Vec<Vec<(Role, f32, f32)>> = SYSTEMS
            .iter()
            .map(|&system| {
                let (ctx, mut app) = on_screen(Screen::Settings, system, locale);
                let tree = pass_of(&ctx, &mut app);
                licences_texts(&app)
                    .iter()
                    .map(|text| {
                        let node = showing(&tree, text).expect("no node");
                        let rect = bounds(node);
                        (node.role(), rect.width(), rect.height())
                    })
                    .collect()
            })
            .collect();
        assert!(
            shown.iter().all(|one| *one == shown[0]),
            "{locale:?} {shown:?}"
        );
        // The texts themselves: the same message for every system.
        let texts: Vec<[String; 3]> = SYSTEMS
            .iter()
            .map(|&system| {
                let mut app = app(system);
                app.strings = Strings::for_system(locale, system);
                licences_texts(&app)
            })
            .collect();
        assert!(texts.iter().all(|one| *one == texts[0]), "{locale:?}");
    }
}

/// The copyright line is the maintainer's own text, the same in English
/// and Korean, drawn once under the licences sentence as a block of its
/// own (a row's padding below the sentence and above the line, as between
/// the update sentence and its result line) and muted as that sentence is.
#[test]
fn the_copyright_line_is_the_maintainers_and_follows_the_sentence() {
    for system in SYSTEMS {
        for locale in [Locale::En, Locale::Ko] {
            let (ctx, mut app) = on_screen(Screen::Settings, system, locale);
            let case = format!("{system:?} {locale:?}");
            let copyright = app.strings.label("about-copyright");
            assert_eq!(copyright, "Copyright © 2026 Netwalk Studio", "{case}");
            let note = app.strings.label("about-licences-note");
            // A label paints only while it is inside the window.
            wheel_until_shown_inside(&ctx, &mut app, &copyright);
            let tree = pass_of(&ctx, &mut app);
            let nodes: Vec<&Node> = tree.nodes.iter().filter(|n| shows(n, &copyright)).collect();
            assert_eq!(nodes.len(), 1, "{case}");
            let line = bounds(nodes[0]);
            let above = bounds(showing(&tree, &note).expect("no licences sentence")).bottom();
            let gap = line.top() - above;
            let rows = info_view::ROW.sum().y;
            assert!((gap - rows).abs() < 0.5, "{case}: gap {gap}, not {rows}");
            let between = tree.nodes.iter().filter(|node| {
                let rect = bounds(node);
                node.role() == Role::Label
                    && rect.top() >= above - 0.5
                    && rect.bottom() <= line.top() + 0.5
            });
            assert_eq!(between.count(), 0, "{case}: a Label between");
            let colours = |text: &str| -> Vec<egui::Color32> {
                painted_texts(&tree, text)
                    .iter()
                    .flat_map(|shape| shape.galley.job.sections.iter())
                    .map(|section| section.format.color)
                    .collect()
            };
            let muted = tokens::palette(ctx.theme()).fg_neutral_muted.color32();
            let line_colours = colours(&copyright);
            assert!(!line_colours.is_empty(), "{case}: not painted");
            assert_eq!(line_colours, colours(&note), "{case}");
            assert!(line_colours.iter().all(|c| *c == muted), "{case}");
        }
    }
}

/// The licence's identifier is painted on one line in the licence row,
/// whole, in every language and the pseudo locale.
#[test]
fn the_licence_value_is_one_line_in_every_language_and_the_pseudo_locale() {
    for system in SYSTEMS {
        for locale in [Locale::En, Locale::Ko, Locale::Pseudo] {
            let (ctx, mut app) = on_screen(Screen::Settings, system, locale);
            // A text paints only while it is inside the window.
            wheel_until_shown_inside(&ctx, &mut app, LICENCE);
            let tree = pass_of(&ctx, &mut app);
            let shape = painted_text(&tree, LICENCE);
            let case = format!("{system:?} {locale:?}");
            assert_eq!(shape.galley.rows.len(), 1, "{case}");
            assert!(!shape.galley.elided, "{case}");
        }
    }
}

/// On 가림을 만든 이유 on every system, and on 만든이 on Linux, Tab reaches
/// only the bar's buttons and, where the text is taller than its view,
/// the screen's scrolling region: no control inside the text.
#[test]
fn tab_on_the_story_and_on_linuxs_maker_reaches_only_the_bar_and_the_region() {
    let cases = SYSTEMS
        .map(|system| (Screen::Story, system))
        .into_iter()
        .chain([(Screen::Maker, System::Linux)]);
    for (screen, system) in cases {
        let (ctx, mut app) = on_screen(screen, system, Locale::En);
        let mut reached = 0;
        for _ in 0..12 {
            let tree = frame(&ctx, key(Key::Tab), |ui| app.both(ui));
            // With nothing focused, AccessKit reports the window itself.
            let Some(node) = tree.focus.filter(|node| node.role() != Role::Window) else {
                continue;
            };
            reached += 1;
            if node.role() == Role::ScrollView {
                continue;
            }
            assert_eq!(node.role(), Role::Button, "{:?}", node.label());
            let rect = bounds(&node);
            assert!(rect.bottom() <= tokens::size::TOPBAR, "{rect:?}");
        }
        assert!(reached > 0, "{screen:?} {system:?}: Tab reached nothing");
        assert_eq!(app.screen, screen);
    }
}

#[test]
fn tab_on_the_maker_screen_reaches_only_the_bars_buttons_and_the_address_links() {
    for system in LINKING {
        let (ctx, mut app) = on_maker(system, Locale::En);
        let names = ADDRESS_ROWS.map(|(id, _, _)| app.strings.label(id));
        let mut links = Vec::new();
        for _ in 0..16 {
            let tree = frame(&ctx, key(Key::Tab), |ui| app.both(ui));
            // With nothing focused, AccessKit reports the window itself.
            let Some(node) = tree.focus.filter(|node| node.role() != Role::Window) else {
                continue;
            };
            let (role, label) = (node.role(), node.label().map(str::to_owned));
            let in_bar = bounds(&node).bottom() <= tokens::size::TOPBAR;
            match (role, label) {
                (Role::Button, _) if in_bar => {}
                (Role::Link, Some(name)) if names.contains(&name) => links.push(name),
                (role, label) => panic!("{system:?}: Tab reached {role:?} {label:?}"),
            }
        }
        for name in &names {
            assert!(links.contains(name), "{system:?}: Tab never reached {name}");
        }
        assert_eq!(app.screen, Screen::Maker, "{system:?}");
    }
}

/// The systems on which 만든이's addresses are links.
const LINKING: [System; 2] = [System::Macos, System::Windows];

/// 만든이's three address rows: the message naming each, the address shown
/// and what it asks to open.
const ADDRESS_ROWS: [(&str, &str, Address); 3] = [
    ("about-github", info_view::GITHUB, Address::Github),
    ("about-homepage", info_view::HOMEPAGE, Address::Homepage),
    ("about-email", info_view::EMAIL, Address::Email),
];

/// An app on 만든이 on `system` with a recording opener, scrolled until
/// the address row named by the message `id` lies inside the window; the
/// recorder and the row's name.
fn at_address_row(system: System, id: &str) -> (egui::Context, App, Asked, String) {
    let (ctx, mut app) = on_maker(system, Locale::En);
    let asked = opener_on(&mut app);
    let name = app.strings.label(id);
    wheel_until_node_inside(&ctx, &mut app, Role::Link, &name);
    (ctx, app, asked, name)
}

/// The link node named `name` in a fresh pass, and its id.
fn link_of(ctx: &egui::Context, app: &mut App, name: &str) -> (NodeId, Rect) {
    let tree = pass_of(ctx, app);
    let (id, node) = node_of(&tree, Role::Link, name).unwrap_or_else(|| panic!("no {name}"));
    (id, bounds(node))
}

/// The GitHub, homepage and e-mail rows are links on macOS and Windows and
/// text on Linux; nothing else on 만든이 is a link.
#[test]
fn the_github_row_is_a_link_on_macos_and_windows_and_text_on_linux() {
    for system in SYSTEMS {
        let (ctx, mut app) = on_maker(system, Locale::En);
        let tree = pass_of(&ctx, &mut app);
        for (id, shown, _) in ADDRESS_ROWS {
            let name = app.strings.label(id);
            let showing_it = tree.nodes.iter().filter(|node| shows(node, shown)).count();
            assert_eq!(showing_it, 1, "{system:?} {shown}");
            let named = tree.nodes.iter().filter(|node| shows(node, &name)).count();
            if system == System::Linux {
                assert!(node_of(&tree, Role::Link, &name).is_none(), "{name}");
                let node = showing(&tree, shown).expect("no address");
                assert_eq!(node.role(), Role::Label, "{shown}");
                assert_eq!(named, 1, "{name}");
            } else {
                let (_, link) = node_of(&tree, Role::Link, &name).expect("no link");
                assert_eq!(link.description(), Some(shown), "{system:?}");
                // One node per row: neither the name nor the address is a
                // node of its own beside the link.
                assert_eq!(named, 1, "{system:?} {name}");
                assert_eq!(showing(&tree, shown).map(Node::role), Some(Role::Link));
            }
        }
        let name = app.strings.label("about-author-name");
        let name = showing(&tree, &name).expect("no name");
        assert_eq!(name.role(), Role::Label, "{system:?}");
        let links = tree.nodes.iter().filter(|node| node.role() == Role::Link);
        let expected = if system == System::Linux { 0 } else { 3 };
        assert_eq!(links.count(), expected, "{system:?}");
    }
}

/// A click on the row named by `id` asks for `address`, once, and the
/// passes after it ask for nothing more.
fn a_click_asks_once(id: &str, address: Address) {
    for system in LINKING {
        let (ctx, mut app, asked, name) = at_address_row(system, id);
        let (_, rect) = link_of(&ctx, &mut app, &name);
        click(&ctx, rect.center(), |ui| app.both(ui));
        assert_eq!(*asked.borrow(), [address], "{system:?}");
        shown_twice(&ctx, |ui| app.both(ui));
        assert_eq!(*asked.borrow(), [address], "{system:?}");
    }
}

#[test]
fn clicking_the_github_row_asks_for_github_once() {
    a_click_asks_once("about-github", Address::Github);
}

#[test]
fn clicking_the_homepage_row_asks_for_the_homepage_once() {
    a_click_asks_once("about-homepage", Address::Homepage);
}

#[test]
fn clicking_the_email_row_asks_for_the_email_once() {
    a_click_asks_once("about-email", Address::Email);
}

#[test]
fn enter_and_space_on_a_focused_address_row_ask_once_each() {
    for system in LINKING {
        for (id, _, address) in ADDRESS_ROWS {
            let (ctx, mut app) = on_maker(system, Locale::En);
            let asked = opener_on(&mut app);
            let name = app.strings.label(id);
            tab_to(&ctx, &mut app, &name);
            frame(&ctx, key(Key::Enter), |ui| app.both(ui));
            assert_eq!(*asked.borrow(), [address], "{system:?} Enter");
            frame(&ctx, key(Key::Space), |ui| app.both(ui));
            assert_eq!(*asked.borrow(), [address; 2], "{system:?} Space");
            assert_eq!(app.screen, Screen::Maker, "{system:?}");
        }
    }
}

#[test]
fn a_held_enter_on_an_address_row_asks_once() {
    for system in LINKING {
        for (id, _, address) in ADDRESS_ROWS {
            let (ctx, mut app) = on_maker(system, Locale::En);
            let asked = opener_on(&mut app);
            let name = app.strings.label(id);
            tab_to(&ctx, &mut app, &name);
            frame(&ctx, pressed(Key::Enter, false), |ui| app.both(ui));
            for _ in 0..3 {
                frame(&ctx, pressed(Key::Enter, true), |ui| app.both(ui));
            }
            assert_eq!(*asked.borrow(), [address], "{system:?} {id}");
        }
    }
}

#[test]
fn an_accessibility_click_on_an_address_row_asks_once() {
    for system in LINKING {
        for (id, _, address) in ADDRESS_ROWS {
            let (ctx, mut app) = on_maker(system, Locale::En);
            let asked = opener_on(&mut app);
            let name = app.strings.label(id);
            // No scrolling: an assistive client acts on a node out of view too.
            let (target, _) = link_of(&ctx, &mut app, &name);
            let request = egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: target,
                data: None,
            };
            frame(&ctx, vec![Event::AccessKitActionRequest(request)], |ui| {
                app.both(ui)
            });
            shown_twice(&ctx, |ui| app.both(ui));
            assert_eq!(*asked.borrow(), [address], "{system:?} {id}");
        }
    }
}

#[test]
fn a_double_click_on_an_address_row_asks_twice() {
    for system in LINKING {
        for (id, _, address) in ADDRESS_ROWS {
            let (ctx, mut app, asked, name) = at_address_row(system, id);
            let (_, rect) = link_of(&ctx, &mut app, &name);
            // Two clicks well inside egui's double-click time.
            click(&ctx, rect.center(), |ui| app.both(ui));
            click(&ctx, rect.center(), |ui| app.both(ui));
            assert_eq!(*asked.borrow(), [address; 2], "{system:?} {id}");
        }
    }
}

#[test]
fn a_secondary_click_on_an_address_row_asks_nothing() {
    for (system, (id, _, _)) in LINKING
        .into_iter()
        .flat_map(|system| ADDRESS_ROWS.map(|row| (system, row)))
    {
        let (ctx, mut app, asked, name) = at_address_row(system, id);
        let (_, rect) = link_of(&ctx, &mut app, &name);
        let at = rect.center();
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
        ] {
            frame(&ctx, events, |ui| app.both(ui));
        }
        assert_eq!(*asked.borrow(), Vec::<Address>::new(), "{system:?}");
    }
}

#[test]
fn passes_without_input_ask_nothing() {
    for system in SYSTEMS {
        let ctx = themed();
        let mut app = app(system);
        let asked = opener_on(&mut app);
        shown_twice(&ctx, |ui| app.both(ui));
        for screen in [
            Screen::Settings,
            Screen::Story,
            Screen::Maker,
            Screen::Version,
        ] {
            app.set_screen(&ctx, screen);
            shown_twice(&ctx, |ui| app.both(ui));
        }
        assert_eq!(*asked.borrow(), Vec::<Address>::new(), "{system:?}");
    }
}

#[test]
fn nothing_is_opened_under_a_dialog() {
    for (id, _, _) in ADDRESS_ROWS {
        nothing_is_opened_under_a_dialog_from(id);
    }
}

/// A click on, and Enter on, the address row named by the message `id`,
/// in the pass the refused Quit's dialog opens and while it is open, ask
/// nothing.
fn nothing_is_opened_under_a_dialog_from(id: &str) {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Maker);
    let asked = opener_on(&mut run.app);
    let name = run.app.strings.label(id);
    wheel_until_node_inside(&run.ctx, &mut run.app, Role::Link, &name);
    let (_, rect) = link_of(&run.ctx, &mut run.app, &name);
    let at = rect.center();
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    // A click whose release falls in the pass the dialog opens.
    frame(&run.ctx, vec![Event::PointerMoved(at)], |ui| {
        run.app.both(ui)
    });
    frame(&run.ctx, vec![button(true)], |ui| run.app.both(ui));
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    frame(&run.ctx, vec![button(false)], |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    assert_eq!(*asked.borrow(), Vec::<Address>::new(), "the dialog's pass");
    // A click on the row while the dialog is open.
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    click(&run.ctx, at, |ui| run.app.both(ui));
    assert_eq!(*asked.borrow(), Vec::<Address>::new(), "a click");
    // Enter on the focused row in the pass the dialog opens, then while it
    // is open.
    run.app.refusal = None;
    tab_to(&run.ctx, &mut run.app, &name);
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    frame(&run.ctx, key(Key::Enter), |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    assert_eq!(
        *asked.borrow(),
        Vec::<Address>::new(),
        "Enter, the dialog's pass"
    );
    frame(&run.ctx, key(Key::Enter), |ui| run.app.both(ui));
    assert_eq!(*asked.borrow(), Vec::<Address>::new(), "Enter");
}

/// Clicks, on Main, Settings and 만든이 on `system`, every node whose name,
/// value or description is one of the three addresses, and on 만든이 each
/// address link by its role and name; how many clicks were made, the
/// addresses egui was asked to open, and what the opener was asked for on
/// each screen.
fn click_every_address(system: System) -> (usize, Vec<String>, Vec<(Screen, Address)>) {
    let mut clicks = 0;
    let mut urls = Vec::new();
    let mut asked = Vec::new();
    for screen in [Screen::Main, Screen::Settings, Screen::Maker] {
        let (ctx, mut app) = on_maker(system, Locale::En);
        let recorder = opener_on(&mut app);
        app.set_screen(&ctx, screen);
        let tree = pass_of(&ctx, &mut app);
        let mut centres: Vec<Pos2> = tree
            .nodes
            .iter()
            .filter(|node| ADDRESS_ROWS.iter().any(|(_, text, _)| shows(node, text)))
            .map(|node| bounds(node).center())
            .collect();
        if screen == Screen::Maker && system != System::Linux {
            centres.clear();
            for (id, _, _) in ADDRESS_ROWS {
                let name = app.strings.label(id);
                wheel_until_node_inside(&ctx, &mut app, Role::Link, &name);
                centres.push(link_of(&ctx, &mut app, &name).1.center());
            }
        }
        for at in centres {
            clicks += 1;
            urls.extend(opened(&click_all(&ctx, &mut app, at)));
        }
        asked.extend(recorder.borrow().iter().map(|address| (screen, *address)));
    }
    (clicks, urls, asked)
}

#[test]
fn no_screen_emits_an_open_url() {
    for system in SYSTEMS {
        let (clicks, urls, asked) = click_every_address(system);
        assert!(clicks >= 2, "{system:?}: only {clicks} clicks");
        assert_eq!(urls, Vec::<String>::new(), "{system:?}");
        let expected = if system == System::Linux {
            Vec::new()
        } else {
            vec![
                (Screen::Maker, Address::Github),
                (Screen::Maker, Address::Homepage),
                (Screen::Maker, Address::Email),
            ]
        };
        assert_eq!(asked, expected, "{system:?}");
    }
}

/// A window short enough that 만든이's address rows start below its view:
/// shorter than the product allows, so the tests drawn at this height are
/// mechanism tests of the scroll, not of a size a user can have.
const MAKER_SHORT: f32 = 220.0;

/// A mechanism test in a window shorter than the product allows
/// ([`MAKER_SHORT`]): the e-mail row starts below the view; Tab reaches
/// each address row and it is wholly in view after it.
#[test]
fn tab_reaches_the_address_rows_and_brings_them_into_view() {
    let inside = |rect: Rect| rect.top() >= tokens::size::TOPBAR && rect.bottom() <= MAKER_SHORT;
    let pass = |ctx: &egui::Context, app: &mut App, events: Vec<Event>| {
        frame_high(ctx, (MAKER_SHORT, true), events, |ui| app.both(ui))
    };
    for system in LINKING {
        let (ctx, mut app) = on_maker(system, Locale::Pseudo);
        let email = app.strings.label("about-email");
        let tree = pass(&ctx, &mut app, Vec::new());
        let before = bounds_of(&tree, Role::Link, &email);
        assert!(!inside(before), "{system:?}: in view already: {before:?}");
        for (id, _, _) in ADDRESS_ROWS {
            let name = app.strings.label(id);
            let mut reached = false;
            for _ in 0..8 {
                let tree = pass(&ctx, &mut app, key(Key::Tab));
                if focus_of(&tree).as_deref() == Some(name.as_str()) {
                    reached = true;
                    break;
                }
            }
            assert!(reached, "{system:?}: Tab never reached {name}");
            let rect = bounds_of(&pass(&ctx, &mut app, Vec::new()), Role::Link, &name);
            assert!(inside(rect), "{system:?} {name}: {rect:?}");
        }
        assert_eq!(app.screen, Screen::Maker, "{system:?}");
    }
}

#[test]
fn escape_on_a_focused_address_row_drops_the_focus_first() {
    for system in LINKING {
        let (ctx, mut app) = on_maker(system, Locale::En);
        let name = app.strings.label("about-email");
        tab_to(&ctx, &mut app, &name);
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Maker, "{system:?}");
        assert_eq!(ctx.memory(|memory| memory.focused()), None, "{system:?}");
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Settings, "{system:?}");
    }
}

#[test]
fn the_address_rows_fit_in_the_pseudo_locale() {
    for system in LINKING {
        let (ctx, mut app) = on_maker(system, Locale::Pseudo);
        for (id, _, _) in ADDRESS_ROWS {
            let name = app.strings.label(id);
            wheel_until_node_inside(&ctx, &mut app, Role::Link, &name);
            let (_, rect) = link_of(&ctx, &mut app, &name);
            assert!(rect.left() >= 0.0, "{system:?} {rect:?}");
            assert!(
                rect.right() <= tokens::size::WINDOW_WIDTH + 0.5,
                "{system:?} {rect:?}"
            );
            // One line: the row never wraps.
            assert_eq!(rect.height(), tokens::size::ROW_MIN, "{system:?} {name}");
        }
    }
}

/// The painted text shapes of `tree` reading `text`: where each is and
/// whether it was cut.
fn painted(tree: &Tree, text: &str) -> Vec<(Rect, bool)> {
    tree.shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(shape) if shape.galley.text() == text => {
                Some((clipped.shape.visual_bounding_rect(), shape.galley.elided))
            }
            _ => None,
        })
        .collect()
}

/// The window is one width (`chrome::viewport` fixes its minimum and its
/// maximum), so its narrowest is that width; the pseudo locale's long
/// names press on the address from the left.
#[test]
fn at_the_narrowest_width_the_address_and_glyph_are_whole() {
    use crate::window::icons::{self, Icon};
    let cases = LINKING
        .into_iter()
        .flat_map(|system| [(system, egui::Theme::Light), (system, egui::Theme::Dark)]);
    for (system, theme) in cases {
        let (ctx, mut app) = on_maker(system, Locale::Pseudo);
        ctx.set_theme(theme);
        let colour = tokens::palette(theme).fg_neutral.color32();
        // Opaque, as the icon's round ends need.
        assert_eq!(colour.a(), 255, "{theme:?}");
        for (id, shown, _) in ADDRESS_ROWS {
            let name = app.strings.label(id);
            wheel_until_node_inside(&ctx, &mut app, Role::Link, &name);
            let tree = pass_of(&ctx, &mut app);
            let (_, row) = node_of(&tree, Role::Link, &name).expect("no row");
            let row = bounds(row);
            let [(address, cut)] = painted(&tree, shown)[..] else {
                panic!("{system:?}: {shown} is not painted once");
            };
            assert!(!cut, "{system:?}: {shown} cut");
            // Between the address and the row's end padding: the gap the
            // row keeps before the glyph, then the glyph's 18-pt box. The
            // address's painted rect is its ink, which may reach a fraction
            // of a point past its advance, hence the half point of slack
            // the window's other painted-rect checks allow.
            let room = row.right() - tokens::space::X4 - address.right();
            let wanted = 18.0 + tokens::space::X1 - 0.5;
            assert!(room >= wanted, "{system:?}: {room} for the gap and glyph");
            let centre = egui::pos2(row.right() - tokens::space::X4 - 9.0, row.center().y);
            assert!(
                icons::is_painted(&tree, Icon::ExternalLink, centre, 18.0, colour),
                "{system:?} {theme:?}: the glyph"
            );
            for (rect, _) in painted(&tree, &name) {
                assert!(
                    rect.right() <= address.left(),
                    "{system:?}: {name} over {shown}"
                );
            }
        }
    }
}

/// Each information screen fits the window's one width and scrolls to its
/// last line (the story's last paragraph, the e-mail row, the version) in
/// every language; in the pseudo locale the story is taller than the
/// window, so the scrolling is proved there.
#[test]
fn each_info_screen_fits_and_scrolls_to_its_last_line() {
    for (screen, locale) in INFO_SCREENS
        .into_iter()
        .flat_map(|screen| [Locale::En, Locale::Ko, Locale::Pseudo].map(|locale| (screen, locale)))
    {
        let (ctx, mut app) = on_screen(screen, System::Windows, locale);
        let last = match screen {
            Screen::Story => app.strings.label("about-readme-3"),
            Screen::Maker => info_view::EMAIL.to_owned(),
            Screen::Licences => app.strings.label("licences-rust-libraries-licence"),
            _ => env!("CARGO_PKG_VERSION").to_owned(),
        };
        let inside = |tree: &Tree| {
            let rect = bounds(showing(tree, &last).expect("no last line"));
            rect.top() >= tokens::size::TOPBAR && rect.bottom() <= tokens::WINDOW_HEIGHT
        };
        let mut tree = pass_of(&ctx, &mut app);
        if screen == Screen::Story && locale == Locale::Pseudo {
            assert!(!inside(&tree), "the text fits: this test proves nothing");
        }
        let width = tokens::size::WINDOW_WIDTH;
        for node in &tree.nodes {
            let rect = bounds(node);
            assert!(rect.right() <= width + 0.5, "{:?} {rect:?}", node.label());
        }
        for _ in 0..40 {
            if inside(&tree) {
                break;
            }
            frame(&ctx, wheel(-120.0), |ui| app.both(ui));
            tree = pass_of(&ctx, &mut app);
        }
        assert!(
            inside(&tree),
            "{screen:?} {locale:?}: the last line cannot be reached"
        );
        // Nothing starts below the last line (its row's name beside it may
        // reach a little lower).
        let bottom = bounds(showing(&tree, &last).expect("no line")).bottom();
        let below = tree.nodes.iter().any(|node| {
            matches!(node.role(), Role::Label | Role::Link) && bounds(node).top() >= bottom - 0.5
        });
        assert!(!below, "{screen:?} {locale:?}: not the last line");
    }
}

#[test]
fn the_warning_strip_stays_above_the_scrolling_text() {
    let strings = Strings::for_system(Locale::Pseudo, System::Macos);
    let (_, facts) = bare_facts().into_iter().next().expect("a row");
    let view = window_view(&facts);
    let warning = strings.text(view.bare_output_warning().expect("a warning"));
    let header = strings.label("about-readme-1");
    let lower = strings.label("about-readme-3");
    let ctx = themed();
    let mut paint = |ui: &mut Ui| {
        let user = UserSettings::default();
        let strings = (&strings, &english_start());
        paint_sub(
            ui,
            System::Macos,
            strings,
            Screen::Story,
            &facts,
            (&user, None, true, Covering::On),
            None,
        );
    };
    let before = frame(&ctx, Vec::new(), &mut paint);
    let strip = bounds(showing(&before, &warning).expect("no warning"));
    let first = bounds(showing(&before, &header).expect("no header"));
    assert!(first.top() >= strip.bottom(), "{first:?} under {strip:?}");
    for _ in 0..3 {
        frame(&ctx, wheel(-120.0), &mut paint);
    }
    let after = frame(&ctx, Vec::new(), &mut paint);
    let moved = bounds(showing(&after, &warning).expect("no warning"));
    assert_eq!(moved, strip, "the strip scrolled");
    let probe = |tree: &Tree| bounds(showing(tree, &lower).expect("no paragraph")).top();
    assert!(probe(&after) < probe(&before), "nothing scrolled");
}

// 다시 시도 on the rows of a failed start.

/// What one start of a [`Scripted`] source does.
enum Step {
    /// Fails with a capture error of this kind, with no camera opened.
    Fail(CaptureErrorKind),
    /// Starts a loop as [`ReadingSource`] does.
    Start,
    /// Starts a loop whose output fails, so it ends by itself.
    StartThenEnd,
    /// Starts a loop whose output sends nothing until the gate is sent on.
    StartHeld(std::sync::mpsc::Receiver<()>),
    /// Asks for camera access and is answered with this, as the real
    /// source does: granted starts a loop, pending or refused fails the
    /// start with a permission error. The answer is what `access` says.
    Asked(Access),
}

/// A source whose every start waits for the test's next [`Step`], so a
/// pass can be drawn while a start runs; it counts the starts begun. A
/// start never released within [`GUARD`] fails rather than hang the test.
struct Scripted {
    steps: std::sync::mpsc::Receiver<Step>,
    loops: ReadingSource,
    starts: Arc<AtomicU64>,
    /// The answer of the last [`Step::Asked`].
    access: Option<Access>,
}

impl LoopSource for Scripted {
    fn access(&self) -> Option<Access> {
        self.access
    }

    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        match self.steps.recv_timeout(GUARD) {
            Ok(Step::Asked(access)) => {
                self.access = Some(access);
                if access == Access::Granted {
                    self.loops.start_loop(settings, false, None)
                } else {
                    Err(StageError::capture(CaptureErrorKind::Permission))
                }
            }
            Ok(Step::Fail(kind)) => Err(StageError {
                stage: Stage::Capture(kind),
                recovery: Recovery::Fatal,
            }),
            Ok(Step::Start) => self.loops.start_loop(settings, false, None),
            Ok(Step::StartThenEnd) => self.loops.start_loop(settings, true, None),
            Ok(Step::StartHeld(gate)) => self.loops.start_loop(settings, false, Some(gate)),
            Err(_) => Err(FATAL),
        }
    }
}

/// A [`Scripted`] app on `system` with loops under `settings` and one known
/// reader, not yet shown; the sender of its steps and its start count.
fn scripted(
    system: System,
    settings: pipeline::Settings,
) -> (Reading, std::sync::mpsc::Sender<Step>, Arc<AtomicU64>) {
    scripted_with(system, settings, None)
}

/// As [`scripted`], with loops whose `reopen` and `reopening` are wired to
/// `reopens` when given.
fn scripted_with(
    system: System,
    settings: pipeline::Settings,
    reopens: Option<Reopens>,
) -> (Reading, std::sync::mpsc::Sender<Step>, Arc<AtomicU64>) {
    let (steps, script) = std::sync::mpsc::channel();
    let starts = Arc::new(AtomicU64::new(0));
    let count = Arc::new(Mutex::new(ReaderCount::Known(1)));
    let camera = CameraSlot::default();
    let driver = DriverSlot::default();
    let clock = Arc::new(AtomicU64::new(0));
    let loops = ReadingSource {
        found: Found::NoFaces,
        count: Arc::clone(&count),
        camera: Arc::clone(&camera),
        driver: Arc::clone(&driver),
        clock: Arc::clone(&clock),
        keep_unknown: false,
        reopens,
        built: Arc::default(),
    };
    let source = Box::new(Scripted {
        steps: script,
        loops,
        starts: Arc::clone(&starts),
        access: None,
    });
    let keeper = spawn(source, settings);
    let strings = Strings::for_system(Locale::En, system);
    let language = english_start();
    let mut app = on_guard(App::new(
        keeper,
        strings,
        language,
        recording(system).0,
        None,
        unsaved(),
        false,
    ));
    let record = tray_on(&mut app);
    let run = Reading {
        app,
        count,
        camera,
        driver,
        clock,
        record,
        ctx: themed(),
    };
    (run, steps, starts)
}

/// Waits until the keeper's view meets `until`.
fn await_view(run: &Reading, until: impl FnMut(&crate::keeper::LoopView) -> bool) {
    let seen = run.app.keeper.wait_for_view(until, 100);
    assert!(seen.is_some(), "the keeper never got there");
}

/// Waits until a start has failed (or a loop ended) and the keeper has
/// taken one more turn.
fn await_failure(run: &Reading) {
    await_view(run, |view| view.start_error.is_some());
    assert!(run.app.keeper.wait_for_turn(GUARD));
}

/// Waits until the `n`th start is running, and asserts exactly `n` began.
/// Both are waited on because the keeper publishes `Starting` before it
/// calls the source, so the phase alone can be seen before the count
/// moves. A [`Scripted`] start counts when called and then blocks until
/// the test sends its step, so once the count has reached `n` it cannot
/// move again before the test acts. No keeper turn is awaited: the turn
/// does not end while the start blocks.
fn await_start(run: &Reading, starts: &AtomicU64, n: u64) {
    await_view(run, |view| {
        view.phase == crate::keeper::Phase::Starting && starts.load(Ordering::SeqCst) >= n
    });
    assert_eq!(starts.load(Ordering::SeqCst), n);
}

/// Waits until a loop runs.
fn await_running(run: &Reading) {
    await_view(run, |view| view.phase == crate::keeper::Phase::Running);
}

/// The 다시 시도 button's centre in `tree`, if drawn.
fn try_again_at(tree: &Tree, strings: &Strings) -> Option<Pos2> {
    let name = strings.label("state-action-try-again");
    let (_, node) = node_of(tree, Role::Button, &name)?;
    Some(bounds(node).center())
}

/// A drawn pass of `run`; its tree.
fn pass_run(run: &mut Reading) -> Tree {
    pass_of(&run.ctx, &mut run.app)
}

/// Clicks 다시 시도, which must be drawn.
fn click_try_again(run: &mut Reading) {
    let tree = pass_run(run);
    let at = try_again_at(&tree, &run.app.strings).expect("no 다시 시도");
    click(&run.ctx, at, |ui| run.app.both(ui));
}

/// Shows the window; its first start takes the next step.
fn show(run: &mut Reading) {
    full(&run.ctx, &mut run.app, Some(true), false);
}

fn badge_is(run: &Reading, tree: &Tree, id: &str) -> bool {
    badge_of(tree) == Some(run.app.strings.label(id))
}

#[test]
fn try_again_starts_again_after_a_failed_start() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    steps
        .send(Step::Fail(CaptureErrorKind::Busy))
        .expect("sent");
    show(&mut run);
    await_failure(&run);
    let tree = pass_run(&mut run);
    assert!(badge_is(&run, &tree, "state-badge-check-camera"));
    assert!(try_again_at(&tree, &run.app.strings).is_some(), "no button");
    assert_eq!(starts.load(Ordering::SeqCst), 1, "retried by itself");
    steps.send(Step::Start).expect("sent");
    click_try_again(&mut run);
    await_running(&run);
    assert_eq!(starts.load(Ordering::SeqCst), 2);
    // The picture comes back, and the row and its button are gone.
    await_picture(&mut run);
    let tree = pass_run(&mut run);
    assert!(try_again_at(&tree, &run.app.strings).is_none());
    assert!(!badge_is(&run, &tree, "state-badge-check-camera"));
}

/// Delivers frames to the running loop, a pass after each, until a pass
/// holds a picture. Each step waits for a frame composed after its
/// delivery was made (a late start-up neutral also satisfies that wait, so
/// the loop re-checks the picture rather than trusting one wait).
fn await_picture(run: &mut Reading) {
    let mut millis = 0;
    while run.app.preview.picture_policy().is_none() && millis < 40 * 300 {
        millis += 300;
        let view = run.app.keeper.view();
        let before = view.status.map_or(0, |status| status.composed_frames);
        run.deliver(millis);
        await_view(run, |view| {
            view.status
                .is_some_and(|status| status.composed_frames > before)
        });
        pass_run(run);
    }
    assert!(run.app.preview.picture_policy().is_some(), "no picture");
}

#[test]
fn try_again_calls_one_retry_per_click_and_the_button_leaves_while_starting() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    steps
        .send(Step::Fail(CaptureErrorKind::Busy))
        .expect("sent");
    show(&mut run);
    await_failure(&run);
    let tree = pass_run(&mut run);
    let at = try_again_at(&tree, &run.app.strings).expect("no button");
    click(&run.ctx, at, |ui| run.app.both(ui));
    await_start(&run, &starts, 2);
    // A pass during the start: 준비 중, no button, and a click where it
    // was finds nothing.
    let tree = pass_run(&mut run);
    let preparing = badge_is(&run, &tree, "state-badge-preparing");
    assert!(preparing, "{:?}", badge_of(&tree));
    assert!(try_again_at(&tree, &run.app.strings).is_none());
    click(&run.ctx, at, |ui| run.app.both(ui));
    steps
        .send(Step::Fail(CaptureErrorKind::Busy))
        .expect("sent");
    await_failure(&run);
    assert!(run.app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 2, "one click, one start");
    steps
        .send(Step::Fail(CaptureErrorKind::Busy))
        .expect("sent");
    click_try_again(&mut run);
    await_view(&run, |_| starts.load(Ordering::SeqCst) == 3);
    await_failure(&run);
    assert_eq!(starts.load(Ordering::SeqCst), 3);
}

#[test]
fn no_button_while_starting() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    show(&mut run);
    await_start(&run, &starts, 1);
    let tree = pass_run(&mut run);
    assert!(badge_is(&run, &tree, "state-badge-preparing"));
    assert!(try_again_at(&tree, &run.app.strings).is_none());
    steps
        .send(Step::Fail(CaptureErrorKind::Busy))
        .expect("sent");
    await_failure(&run);
    assert!(try_again_at(&pass_run(&mut run), &run.app.strings).is_some());
}

#[test]
fn a_second_failure_shows_the_row_and_the_button_again() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    for _ in 0..2 {
        steps
            .send(Step::Fail(CaptureErrorKind::Busy))
            .expect("sent");
    }
    show(&mut run);
    await_failure(&run);
    click_try_again(&mut run);
    await_view(&run, |_| starts.load(Ordering::SeqCst) == 2);
    await_failure(&run);
    let tree = pass_run(&mut run);
    assert!(badge_is(&run, &tree, "state-badge-check-camera"));
    let strip = run.app.strings.label("state-strip-cannot-open-camera");
    assert!(tree.texts().contains(&strip), "not the camera row");
    assert!(try_again_at(&tree, &run.app.strings).is_some(), "no button");
}

#[test]
fn try_again_on_the_no_camera_row_starts_again() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    steps
        .send(Step::Fail(CaptureErrorKind::NoCamera))
        .expect("sent");
    show(&mut run);
    await_failure(&run);
    let tree = pass_run(&mut run);
    assert!(badge_is(&run, &tree, "state-badge-no-camera"));
    assert!(try_again_at(&tree, &run.app.strings).is_some(), "no button");
    assert_eq!(starts.load(Ordering::SeqCst), 1, "retried by itself");
    steps.send(Step::Start).expect("sent");
    click_try_again(&mut run);
    await_running(&run);
    assert_eq!(starts.load(Ordering::SeqCst), 2);
}

#[test]
fn a_second_no_camera_failure_shows_the_row_and_the_button_again() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    for _ in 0..2 {
        steps
            .send(Step::Fail(CaptureErrorKind::NoCamera))
            .expect("sent");
    }
    show(&mut run);
    await_failure(&run);
    click_try_again(&mut run);
    await_view(&run, |_| starts.load(Ordering::SeqCst) == 2);
    await_failure(&run);
    let tree = pass_run(&mut run);
    assert!(badge_is(&run, &tree, "state-badge-no-camera"));
    let strip = run.app.strings.label("state-strip-no-camera");
    assert!(tree.texts().contains(&strip), "not the no-camera row");
    assert!(try_again_at(&tree, &run.app.strings).is_some(), "no button");
}

/// A camera that arrives re-arms a "no camera" start as the source's
/// arrival callback does (`RetryCause::Device`): the start runs without a
/// press, and while it runs the row reads 준비 중 with no button, so a
/// click where the button was starts nothing more.
#[test]
fn an_arrival_while_the_no_camera_row_is_up_starts_again_and_the_button_is_gone() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    steps
        .send(Step::Fail(CaptureErrorKind::NoCamera))
        .expect("sent");
    show(&mut run);
    await_failure(&run);
    let tree = pass_run(&mut run);
    assert!(badge_is(&run, &tree, "state-badge-no-camera"));
    let at = try_again_at(&tree, &run.app.strings).expect("no button");
    run.app.keeper.retry(RetryCause::Device);
    await_start(&run, &starts, 2);
    let tree = pass_run(&mut run);
    let preparing = badge_is(&run, &tree, "state-badge-preparing");
    assert!(preparing, "{:?}", badge_of(&tree));
    assert!(try_again_at(&tree, &run.app.strings).is_none());
    click(&run.ctx, at, |ui| run.app.both(ui));
    steps
        .send(Step::Fail(CaptureErrorKind::NoCamera))
        .expect("sent");
    await_failure(&run);
    assert!(run.app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 2, "the click started one");
}

/// The refused Quit's dialog opened in the pass that releases the click
/// (by the tray's Quit in that pass's `logic`): egui blocks the layer under
/// a modal only from the next pass, so the app's own state must refuse it.
#[test]
fn try_again_under_the_refusal_dialog_does_nothing() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    steps
        .send(Step::Fail(CaptureErrorKind::Busy))
        .expect("sent");
    show(&mut run);
    await_failure(&run);
    let tree = pass_run(&mut run);
    let at = try_again_at(&tree, &run.app.strings).expect("no button");
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&run.ctx, vec![Event::PointerMoved(at)], |ui| {
        run.app.both(ui)
    });
    frame(&run.ctx, vec![button(true)], |ui| run.app.both(ui));
    run.app.refusal = Some(Refusal {
        text: String::new(),
        focus_pending: true,
    });
    frame(&run.ctx, vec![button(false)], |ui| run.app.both(ui));
    assert!(run.app.keeper.wait_for_turn(GUARD));
    assert!(run.app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 1, "retried under the dialog");
}

#[test]
fn try_again_on_the_stopped_row_after_a_loop_ended_by_itself_starts_again() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    steps.send(Step::StartThenEnd).expect("sent");
    show(&mut run);
    await_view(&run, |view| {
        view.start_error.is_some_and(|start| start.ended_by_itself)
    });
    assert!(run.app.keeper.wait_for_turn(GUARD));
    let tree = pass_run(&mut run);
    let stopped = badge_is(&run, &tree, "state-badge-stopped");
    assert!(stopped, "{:?}", badge_of(&tree));
    steps.send(Step::Start).expect("sent");
    click_try_again(&mut run);
    await_running(&run);
    assert_eq!(starts.load(Ordering::SeqCst), 2);
}

/// The last frame a reader took went out as is; the loop stopped, and the
/// next start failed: the row is the last-sent warning, with 다시 시도. The
/// restart does not end the warning, which stays while the last frame
/// sent is a bare one, during the start and on the running loop until it
/// sends a frame of its own (its output is held until then); once a frame
/// that is not a bare one has gone out, the warning goes.
#[test]
fn try_again_on_the_bare_face_row_restarts_and_the_warning_stays_until_a_covered_frame_goes_out() {
    let as_is = pipeline::Settings {
        face_lost: FaceLostSetting::ShowAsIs,
        ..settings()
    };
    let (mut run, steps, starts) = scripted(System::Macos, as_is);
    steps.send(Step::Start).expect("sent");
    show(&mut run);
    await_running(&run);
    deliver_until(&run, 300, |published| published == Some(AS_IS));
    // A stop closes the camera before it stops the pipeline, and the loop
    // may send one neutral frame in between; this test is about the case
    // where the transport takes none, so the bare frame stays the last.
    run.refuse_frames();
    // Settings ends the window's demand; with no reader the loop stops.
    *run.count.lock().expect("the count") = ReaderCount::Known(0);
    run.app.set_screen(&run.ctx, Screen::Settings);
    pass_run(&mut run);
    await_view(&run, |view| view.phase == crate::keeper::Phase::Idle);
    assert_eq!(run.app.keeper.view().published, Some(AS_IS));
    steps
        .send(Step::Fail(CaptureErrorKind::Busy))
        .expect("sent");
    *run.count.lock().expect("the count") = ReaderCount::Known(1);
    run.app.set_screen(&run.ctx, Screen::Main);
    pass_run(&mut run);
    await_failure(&run);
    let warning = run.app.strings.label("state-strip-as-is-last-sent");
    let close = run.app.strings.label(STRIP_CLOSE_ID);
    let tree = pass_run(&mut run);
    assert!(tree.texts().contains(&warning), "not the last-sent row");
    assert!(try_again_at(&tree, &run.app.strings).is_some(), "no button");
    // The restart, held before it answers: no new frame has gone out, so
    // the warning stays (unclosable) while the button leaves.
    click_try_again(&mut run);
    await_start(&run, &starts, 3);
    let tree = pass_run(&mut run);
    assert_eq!(run.app.keeper.view().published, Some(AS_IS));
    assert!(tree.texts().contains(&warning), "the warning went");
    assert!(try_again_at(&tree, &run.app.strings).is_none());
    assert!(tree.named(&close).is_none(), "the warning can be closed");
    // The loop runs, its output held: nothing new has gone out.
    let (release, held) = std::sync::mpsc::channel();
    steps.send(Step::StartHeld(held)).expect("sent");
    await_running(&run);
    let tree = pass_run(&mut run);
    assert_eq!(run.app.keeper.view().published, Some(AS_IS));
    let sent = run.app.strings.label("state-strip-face-lost-as-is");
    assert!(
        tree.texts().contains(&sent),
        "the warning went while running"
    );
    assert!(tree.named(&close).is_none(), "the warning can be closed");
    // Frames that are not bare go out: the warning goes.
    run.app.keeper.set_settings(settings());
    release.send(()).expect("released");
    // Waits for the covered frame itself: a frame in flight may still be
    // composed under the old setting, but once a covered one is out none
    // follows.
    let blurred = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    deliver_until(&run, 300, |published| published == Some(blurred));
    let tree = pass_run(&mut run);
    let texts = tree.texts();
    assert!(
        !texts.contains(&warning) && !texts.contains(&sent),
        "{texts:?}"
    );
}

#[test]
fn the_running_camera_row_has_no_button() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let facts = Facts {
        picture: Some(PolicyOutput::Neutral),
        composed: Some(PolicyOutput::Neutral),
        camera_unavailable: true,
        ..covered_facts()
    };
    let shown = output_of(facts, true);
    assert_eq!(shown.view.row, Row::CameraCannotOpen);
    let mut pictures = EmojiPictures::new();
    let user = UserSettings::default();
    let tree = frame(&themed(), Vec::new(), |ui| {
        paint(
            ui,
            System::Macos,
            &strings,
            &shown,
            ((&user, Covering::On), (&mut pictures, &OwnRow::default())),
            (false, false, true),
        );
    });
    let strip = strings.label("state-strip-cannot-open-camera");
    assert!(tree.texts().contains(&strip), "not the camera row");
    assert!(try_again_at(&tree, &strings).is_none());
}

#[test]
fn the_format_row_has_no_button() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    let format = Step::Fail(CaptureErrorKind::FormatNotOffered);
    steps.send(format).expect("sent");
    show(&mut run);
    await_failure(&run);
    let tree = pass_run(&mut run);
    let strip = run.app.strings.label("state-strip-camera-format");
    assert!(tree.texts().contains(&strip), "not the format row");
    assert!(try_again_at(&tree, &run.app.strings).is_none());
    assert_eq!(starts.load(Ordering::SeqCst), 1);
}

/// Enter on another focused button presses that button only: the keeper
/// is asked for no start, taken right after the pass and before Settings'
/// first pass ends the window's demand.
#[test]
fn enter_on_the_bars_settings_button_after_a_failed_start_does_not_retry() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    steps
        .send(Step::Fail(CaptureErrorKind::Busy))
        .expect("sent");
    show(&mut run);
    await_failure(&run);
    assert!(try_again_at(&pass_run(&mut run), &run.app.strings).is_some());
    let name = run.app.strings.label("window-settings");
    tab_to(&run.ctx, &mut run.app, &name);
    frame(&run.ctx, key(Key::Enter), |ui| run.app.both(ui));
    assert!(run.app.keeper.wait_for_turn(GUARD), "a start is running");
    assert_eq!(starts.load(Ordering::SeqCst), 1, "Enter retried");
    assert_eq!(run.app.screen, Screen::Settings);
}

/// The names focused by `tabs` presses of Tab from where the focus is.
fn tab_order(run: &mut Reading, tabs: usize) -> Vec<Option<String>> {
    (0..tabs)
        .map(|_| {
            let tree = frame(&run.ctx, key(Key::Tab), |ui| run.app.both(ui));
            focused_name(&tree)
        })
        .collect()
}

/// Nothing takes the focus back when the row returns: the keyboard user
/// reaches the button again by Tab, as the first stop after the top bar's
/// last button (Help on macOS, Close elsewhere).
#[test]
fn after_a_key_press_the_returning_button_is_the_first_tab_stop_after_the_bar() {
    for system in SYSTEMS {
        let (mut run, steps, starts) = scripted(system, settings());
        steps
            .send(Step::Fail(CaptureErrorKind::Busy))
            .expect("sent");
        show(&mut run);
        await_failure(&run);
        let name = run.app.strings.label("state-action-try-again");
        tab_to(&run.ctx, &mut run.app, &name);
        frame(&run.ctx, key(Key::Enter), |ui| run.app.both(ui));
        await_start(&run, &starts, 2);
        let tree = pass_run(&mut run);
        assert!(
            try_again_at(&tree, &run.app.strings).is_none(),
            "{system:?}"
        );
        let focused = run.ctx.memory(|memory| memory.focused());
        assert_eq!(focused, None, "{system:?}");
        steps
            .send(Step::Fail(CaptureErrorKind::Busy))
            .expect("sent");
        await_failure(&run);
        let tree = pass_run(&mut run);
        assert!(
            try_again_at(&tree, &run.app.strings).is_some(),
            "{system:?}"
        );
        assert_eq!(focused_name(&tree), None, "{system:?}: focus taken back");
        let last = match system {
            System::Macos => "window-help",
            System::Windows | System::Linux => "window-close",
        };
        let last = Some(run.app.strings.label(last));
        let order = tab_order(&mut run, 6);
        let at = order.iter().position(|focused| *focused == last);
        let next = at.and_then(|at| order.get(at + 1));
        assert_eq!(next, Some(&Some(name)), "{system:?}: {order:?}");
    }
}

// 다시 시도 on a running loop's camera row, and 준비 중 while the reopen is
// unanswered.

/// A shown [`Scripted`] app whose loop can reopen its camera, standing on a
/// busy camera.
struct Reopenable {
    run: Reading,
    /// Kept so the source's script stays open while the test runs.
    _steps: std::sync::mpsc::Sender<Step>,
    starts: Arc<AtomicU64>,
    /// The causes the loop's `reopen` was called with.
    causes: std::sync::mpsc::Receiver<RetryCause>,
    /// What the loop's `reopening` reads; the test plays the capture side.
    reopening: Arc<AtomicBool>,
    /// The capture time of the next frame to deliver.
    millis: u64,
}

/// [`standing_on`] a busy camera.
fn standing_on_a_busy_camera() -> Reopenable {
    standing_on(CaptureErrorKind::Busy)
}

/// The loop runs and has sent frames; then its capture reports `kind`, and
/// this waits on the keeper's view until that error stands and the last
/// composed frame is nothing or the neutral one, which is what the running
/// camera row needs.
fn standing_on(kind: CaptureErrorKind) -> Reopenable {
    let (sender, causes) = std::sync::mpsc::channel();
    let reopening = Arc::new(AtomicBool::new(false));
    let reopens = Reopens {
        causes: sender,
        reopening: Arc::clone(&reopening),
    };
    let (mut run, steps, starts) = scripted_with(System::Macos, settings(), Some(reopens));
    steps.send(Step::Start).expect("sent");
    show(&mut run);
    await_running(&run);
    let millis = deliver_until(&run, 300, |published| {
        published.is_some_and(|policy| policy != PolicyOutput::Neutral)
    });
    run.fail_capture(kind);
    await_view(&run, |view| {
        view.status.is_some_and(|status| {
            status.capture_standing == Some(kind)
                && matches!(status.composed, None | Some(PolicyOutput::Neutral))
        })
    });
    Reopenable {
        run,
        _steps: steps,
        starts,
        causes,
        reopening,
        millis,
    }
}

impl Reopenable {
    /// Waits until the loop's `reopen` is called with the user's cause
    /// (another cause, such as the keeper's own for a device event, may come
    /// first and is passed over), then until the keeper finished a turn.
    fn await_user_reopen(&self) {
        loop {
            match self.causes.recv_timeout(GUARD) {
                Ok(RetryCause::User) => break,
                Ok(_) => {}
                Err(error) => panic!("no reopen with the user's cause: {error}"),
            }
        }
        assert!(self.run.app.keeper.wait_for_turn(GUARD));
    }

    /// Sets what the loop's `reopening` reads, as the capture side would.
    fn set_reopening(&self, reopening: bool) {
        self.reopening.store(reopening, Ordering::SeqCst);
    }

    /// A pass; whether it drew the camera row with its strip and button.
    fn camera_row_with_button(&mut self) -> bool {
        let tree = pass_run(&mut self.run);
        let strip = self.run.app.strings.label("state-strip-cannot-open-camera");
        badge_is(&self.run, &tree, "state-badge-check-camera")
            && tree.texts().contains(&strip)
            && try_again_at(&tree, &self.run.app.strings).is_some()
    }

    /// A pass; whether it drew 준비 중 with no strip and no button.
    fn starting_without_button(&mut self) -> bool {
        let tree = pass_run(&mut self.run);
        let strip = self.run.app.strings.label("state-strip-cannot-open-camera");
        badge_is(&self.run, &tree, "state-badge-preparing")
            && !tree.texts().contains(&strip)
            && try_again_at(&tree, &self.run.app.strings).is_none()
    }

    /// Delivers frames until the error no longer stands and a composed
    /// frame that is not the neutral one is on the keeper's view.
    fn deliver_until_answered(&mut self) {
        for _ in 0..40 {
            self.run.deliver(self.millis);
            self.millis += 300;
            let answered = self.run.app.keeper.wait_for_view(
                |view| {
                    view.status.is_some_and(|status| {
                        status.capture_standing.is_none()
                            && status
                                .composed
                                .is_some_and(|policy| policy != PolicyOutput::Neutral)
                    })
                },
                5,
            );
            if answered.is_some() {
                return;
            }
        }
        panic!("the frames never cleared the error");
    }

    /// Delivers frames, a pass after each, until a pass draws a picture
    /// that is not the neutral frame; that pass's tree. The preview stopped
    /// copying while the row drew no picture, so the first pass that asks
    /// again finds none yet. Each step waits for a frame composed after its
    /// delivery.
    fn pictured(&mut self) -> Tree {
        for _ in 0..40 {
            let view = self.run.app.keeper.view();
            let before = view.status.map_or(0, |status| status.composed_frames);
            self.run.deliver(self.millis);
            self.millis += 300;
            await_view(&self.run, |view| {
                view.status
                    .is_some_and(|status| status.composed_frames > before)
            });
            let tree = pass_run(&mut self.run);
            let picture = self.run.app.preview.picture_policy();
            if picture.is_some_and(|policy| policy != PolicyOutput::Neutral) {
                return tree;
            }
        }
        panic!("no picture came back");
    }
}

#[test]
fn try_again_on_a_running_loops_camera_row_asks_for_one_reopen_with_the_users_cause() {
    let mut rig = standing_on_a_busy_camera();
    assert!(rig.camera_row_with_button(), "not the camera row");
    click_try_again(&mut rig.run);
    rig.await_user_reopen();
    // The same loop runs on: a reopen, not a restart.
    let view = rig.run.app.keeper.view();
    assert_eq!(view.phase, crate::keeper::Phase::Running);
    assert_eq!(view.generation, 1);
    assert_eq!(rig.starts.load(Ordering::SeqCst), 1);
    assert!(rig.run.app.keeper.wait_for_turn(GUARD));
    assert!(rig.causes.try_recv().is_err(), "one click, a second reopen");
}

#[test]
fn after_the_press_the_row_reads_starting_until_the_stream_answers() {
    let mut rig = standing_on_a_busy_camera();
    assert!(rig.camera_row_with_button(), "not the camera row");
    click_try_again(&mut rig.run);
    rig.await_user_reopen();
    rig.set_reopening(true);
    assert!(rig.starting_without_button(), "not 준비 중 while reopening");
    // The warm-up bound passed with the error still standing.
    rig.set_reopening(false);
    assert!(rig.camera_row_with_button(), "the row did not return");
    // Another press; then the stream answers with frames.
    click_try_again(&mut rig.run);
    rig.await_user_reopen();
    rig.set_reopening(true);
    assert!(rig.starting_without_button(), "not 준비 중 while reopening");
    rig.deliver_until_answered();
    rig.set_reopening(false);
    let tree = rig.pictured();
    assert!(try_again_at(&tree, &rig.run.app.strings).is_none());
    assert!(!badge_is(&rig.run, &tree, "state-badge-check-camera"));
    assert!(!badge_is(&rig.run, &tree, "state-badge-preparing"));
}

/// As on a failed start's row: the dialog opens in the pass that releases
/// the click, so the app's own state must refuse it.
#[test]
fn try_again_on_the_running_camera_row_under_the_refusal_dialog_makes_no_reopen() {
    let mut rig = standing_on_a_busy_camera();
    let tree = pass_run(&mut rig.run);
    let at = try_again_at(&tree, &rig.run.app.strings).expect("no button");
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let run = &mut rig.run;
    frame(&run.ctx, vec![Event::PointerMoved(at)], |ui| {
        run.app.both(ui)
    });
    frame(&run.ctx, vec![button(true)], |ui| run.app.both(ui));
    run.app.refusal = Some(Refusal {
        text: String::new(),
        focus_pending: true,
    });
    frame(&run.ctx, vec![button(false)], |ui| run.app.both(ui));
    assert!(run.app.keeper.wait_for_turn(GUARD));
    assert!(run.app.keeper.wait_for_turn(GUARD));
    assert!(rig.causes.try_recv().is_err(), "reopened under the dialog");
}

/// Enter on the focused button asks once; the button then leaves with the
/// row, so a second Enter has nothing to press.
#[test]
fn enter_on_the_running_camera_rows_button_asks_once() {
    let mut rig = standing_on_a_busy_camera();
    assert!(rig.camera_row_with_button(), "not the camera row");
    let name = rig.run.app.strings.label("state-action-try-again");
    tab_to(&rig.run.ctx, &mut rig.run.app, &name);
    frame(&rig.run.ctx, key(Key::Enter), |ui| rig.run.app.both(ui));
    rig.await_user_reopen();
    rig.set_reopening(true);
    assert!(rig.starting_without_button(), "not 준비 중 while reopening");
    frame(&rig.run.ctx, key(Key::Enter), |ui| rig.run.app.both(ui));
    assert!(rig.run.app.keeper.wait_for_turn(GUARD));
    assert!(rig.causes.try_recv().is_err(), "the second Enter reopened");
}

/// The tray's facts, built without a drawn pass, carry the two facts from
/// the same view as the rest.
#[test]
fn unseen_facts_carry_the_two_reopen_facts() {
    let mut rig = standing_on_a_busy_camera();
    let now = Instant::now();
    let facts = rig.run.app.preview.unseen_facts(&rig.run.app.keeper, now);
    assert!(facts.can_reopen && !facts.reopening, "{facts:?}");
    assert_eq!(window_view(&facts).row, Row::CameraCannotOpen);
    rig.set_reopening(true);
    let facts = rig.run.app.preview.unseen_facts(&rig.run.app.keeper, now);
    assert!(facts.can_reopen && facts.reopening, "{facts:?}");
    assert_eq!(window_view(&facts).row, Row::Starting);
}

/// The hidden-window path reads a camera that gives no usable picture as
/// the tray's camera check, as it does a busy one.
#[test]
fn unseen_facts_carry_a_silent_camera() {
    let mut rig = standing_on(CaptureErrorKind::Other);
    let facts = rig
        .run
        .app
        .preview
        .unseen_facts(&rig.run.app.keeper, Instant::now());
    assert!(facts.camera_unavailable && facts.camera_silent, "{facts:?}");
    let shown = crate::view_model::tray::tray_view(&facts, false, None);
    assert_eq!(shown.glyph, crate::view_model::tray::Glyph::MaskWithDot);
    assert_eq!(shown.sentence.id(), "state-badge-check-camera");
}

/// The same for a camera whose pictures have no centred crop to the
/// output size.
#[test]
fn unseen_facts_carry_a_camera_whose_pictures_have_no_crop() {
    let mut rig = standing_on(CaptureErrorKind::FormatNotOffered);
    let facts = rig
        .run
        .app
        .preview
        .unseen_facts(&rig.run.app.keeper, Instant::now());
    assert!(facts.camera_unavailable && facts.camera_silent, "{facts:?}");
    let shown = crate::view_model::tray::tray_view(&facts, false, None);
    assert_eq!(shown.glyph, crate::view_model::tray::Glyph::MaskWithDot);
    assert_eq!(shown.sentence.id(), "state-badge-check-camera");
}

// 준비 중 while the system's camera-access prompt is up.

/// A shown [`Scripted`] app on macOS whose first start was left pending by
/// the system's prompt; waits on the two facts the window reads for it,
/// which the keeper publishes together.
fn asking_for_access() -> (Reading, std::sync::mpsc::Sender<Step>, Arc<AtomicU64>) {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    steps.send(Step::Asked(Access::Pending)).expect("sent");
    show(&mut run);
    await_view(&run, |view| {
        view.access == Some(Access::Pending) && view.start_error.is_some()
    });
    (run, steps, starts)
}

/// The user answers the system's prompt with `answer`: the next start is
/// answered so, and the source raises the permission retry.
fn answer_prompt(run: &Reading, steps: &std::sync::mpsc::Sender<Step>, answer: Access) {
    steps.send(Step::Asked(answer)).expect("sent");
    run.app.keeper.retry(RetryCause::Permission);
}

#[test]
fn a_pending_prompt_shows_the_sentence_and_no_button() {
    let (mut run, _steps, starts) = asking_for_access();
    let tree = pass_run(&mut run);
    assert!(badge_is(&run, &tree, "state-badge-preparing"));
    let sentence = run.app.strings.label("state-strip-camera-access-asking");
    assert!(tree.texts().contains(&sentence), "no sentence");
    let title = run.app.strings.label("state-panel-permission-title");
    assert!(!tree.texts().contains(&title), "the refused panel");
    assert!(try_again_at(&tree, &run.app.strings).is_none());
    // Nor one that a later step draws: the row offers no action at all.
    let facts = run
        .app
        .preview
        .unseen_facts(&run.app.keeper, Instant::now());
    assert_eq!(window_view(&facts).action, None);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
}

#[test]
fn when_the_prompt_is_refused_the_panel_replaces_the_sentence() {
    let (mut run, steps, _starts) = asking_for_access();
    let sentence = run.app.strings.label("state-strip-camera-access-asking");
    assert!(
        pass_run(&mut run).texts().contains(&sentence),
        "no sentence"
    );
    answer_prompt(&run, &steps, Access::Refused);
    await_view(&run, |view| {
        view.access == Some(Access::Refused) && view.start_error.is_some()
    });
    let tree = pass_run(&mut run);
    assert!(badge_is(&run, &tree, "state-badge-setup-needed"));
    let title = run.app.strings.label("state-panel-permission-title");
    assert!(tree.texts().contains(&title), "no panel");
    assert!(!tree.texts().contains(&sentence), "the sentence stayed");
}

#[test]
fn when_the_prompt_is_allowed_the_picture_starts() {
    let (mut run, steps, starts) = asking_for_access();
    pass_run(&mut run);
    answer_prompt(&run, &steps, Access::Granted);
    await_running(&run);
    assert_eq!(starts.load(Ordering::SeqCst), 2);
    await_picture(&mut run);
    let tree = pass_run(&mut run);
    let sentence = run.app.strings.label("state-strip-camera-access-asking");
    assert!(!tree.texts().contains(&sentence), "the sentence stayed");
    assert!(!badge_is(&run, &tree, "state-badge-setup-needed"));
}

/// The tray's facts, built without a drawn pass, carry the access from the
/// same view as the rest.
#[test]
fn unseen_facts_carry_the_access_state() {
    let (mut run, _steps, _starts) = asking_for_access();
    let facts = run
        .app
        .preview
        .unseen_facts(&run.app.keeper, Instant::now());
    assert_eq!(facts.access, Some(Access::Pending));
    assert_eq!(window_view(&facts).row, Row::CameraAccessAsking);
}

// When the window cannot be opened.

/// The kinds a test can build: eframe re-exports `egui_glow` (for
/// `OpenGL`) but not glutin or winit, so `Glutin`, `NoGlutinConfigs`,
/// `Winit` and `WinitEventLoop` are not built here; their rows rest on
/// `drawing_surface_could_not_be_made` naming every variant with no `_`
/// arm, and on review. Once the window had opened, no kind is told.
#[test]
fn only_a_drawing_surface_never_made_is_told() {
    let kinds: [(fn() -> eframe::Error, bool); 2] = [
        (|| eframe::Error::AppCreation("no keeper".into()), false),
        (
            || {
                let painter = eframe::egui_glow::PainterError::from(String::from("no context"));
                eframe::Error::OpenGL(painter)
            },
            true,
        ),
    ];
    for (make, surface) in kinds {
        for opened in [false, true] {
            let failed = Failed {
                error: make(),
                opened,
            };
            let told = failed.drawing_surface_could_not_be_made();
            assert_eq!(told, surface && !opened, "{} opened={opened}", failed.error);
        }
    }
}

#[test]
fn the_creators_first_step_marks_the_window_opened() {
    let opened = std::cell::Cell::new(false);
    mark_opened(&opened);
    assert!(opened.get());
}

/// `run`'s text, without comments and whitespace: the creator marks the
/// window opened before anything else it does, so an error from any later
/// step reports an opened window, and the error mapping reads the flag.
#[test]
fn run_marks_the_window_opened_first_and_reports_the_flag() {
    let compact: String = include_str!("../app.rs")
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let start = compact.find("pubfnrun(").unwrap();
    let end = start + compact[start..].find("fninstall_theme(").unwrap();
    let run = &compact[start..end];
    assert!(
        run.contains("Box::new(move|cc|{mark_opened(seen);install_theme("),
        "run is: {run}"
    );
    assert!(run.contains("opened:opened.get()"), "run is: {run}");
    assert!(!run.contains("/*"), "run is: {run}");
}

// 카메라 설정 열기 on the permission panel (macOS).

/// A shown app on macOS whose start was refused camera access, so the
/// permission panel stands, with a fresh recording opener; what it records.
fn refused_on_macos() -> (Reading, Asked) {
    let (mut run, steps, _starts) = scripted(System::Macos, settings());
    steps.send(Step::Asked(Access::Refused)).expect("sent");
    show(&mut run);
    await_view(&run, |view| {
        view.access == Some(Access::Refused) && view.start_error.is_some()
    });
    let asked = opener_on(&mut run.app);
    let tree = pass_run(&mut run);
    assert!(badge_is(&run, &tree, "state-badge-setup-needed"));
    (run, asked)
}

fn settings_button_name(app: &App) -> String {
    app.strings.label("state-action-open-camera-settings")
}

/// The 카메라 설정 열기 button's centre in `tree`, if drawn.
fn settings_button_at(tree: &Tree, app: &App) -> Option<Pos2> {
    let (_, node) = node_of(tree, Role::Button, &settings_button_name(app))?;
    Some(bounds(node).center())
}

#[test]
fn pressing_the_settings_button_opens_the_camera_pane_once() {
    let (mut run, asked) = refused_on_macos();
    let tree = pass_run(&mut run);
    let at = settings_button_at(&tree, &run.app).expect("no button");
    click(&run.ctx, at, |ui| run.app.both(ui));
    assert_eq!(*asked.borrow(), [Address::CameraSettings], "click");
    for pressed in [Key::Enter, Key::Space] {
        let (mut run, asked) = refused_on_macos();
        let name = settings_button_name(&run.app);
        tab_to(&run.ctx, &mut run.app, &name);
        assert!(asked.borrow().is_empty(), "{pressed:?}: asked by Tab");
        frame(&run.ctx, key(pressed), |ui| run.app.both(ui));
        assert_eq!(*asked.borrow(), [Address::CameraSettings], "{pressed:?}");
    }
}

/// The refused Quit's dialog opened in the pass that releases the click,
/// as for 다시 시도: the app's own state must refuse it.
#[test]
fn under_the_refusal_dialog_the_settings_button_opens_nothing() {
    let (mut run, asked) = refused_on_macos();
    let tree = pass_run(&mut run);
    let at = settings_button_at(&tree, &run.app).expect("no button");
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&run.ctx, vec![Event::PointerMoved(at)], |ui| {
        run.app.both(ui)
    });
    frame(&run.ctx, vec![button(true)], |ui| run.app.both(ui));
    run.app.refusal = Some(Refusal {
        text: String::new(),
        focus_pending: true,
    });
    frame(&run.ctx, vec![button(false)], |ui| run.app.both(ui));
    assert!(asked.borrow().is_empty(), "opened under the dialog");
}

// The camera picker.

/// A source that lists `entries` (the first as the default when there are
/// two or more), counts its listings, records the choice each start was
/// handed ([`LoopSource::set_camera`]) and fails every start "not found".
struct Cams {
    entries: Vec<(&'static str, &'static str)>,
    lists: Arc<AtomicU64>,
    choices: Arc<Mutex<Vec<CameraChoice>>>,
    current: CameraChoice,
}

impl LoopSource for Cams {
    fn start(&mut self, _: pipeline::Settings) -> Result<Started, StageError> {
        self.choices
            .lock()
            .expect("the choices")
            .push(self.current.clone());
        Err(StageError::capture(CaptureErrorKind::NotFound))
    }

    fn set_camera(&mut self, camera: &CameraChoice) {
        self.current = camera.clone();
    }

    fn cameras(&self) -> Option<crate::keeper::Listing> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        let entries: Vec<garim_capture::Device> = self
            .entries
            .iter()
            .map(|(id, name)| garim_capture::Device {
                id: garim_capture::DeviceId((*id).to_owned()),
                name: (*name).to_owned(),
            })
            .collect();
        let default = (entries.len() > 1).then(|| entries[0].id.clone());
        Some(crate::keeper::Listing { entries, default })
    }
}

fn chosen_camera(id: &str, name: &str) -> CameraChoice {
    CameraChoice::Chosen {
        id: garim_capture::DeviceId(id.to_owned()),
        name: name.to_owned(),
    }
}

/// What a [`Cams`] app lets a test watch.
struct CamsSeen {
    lists: Arc<AtomicU64>,
    choices: Arc<Mutex<Vec<CameraChoice>>>,
}

/// An app on a [`Cams`] source listing `entries`, its keeper spawned with
/// `stored` as the stored choice (as `run` does with the file's), saving
/// to `path`.
fn cams_app(
    entries: Vec<(&'static str, &'static str)>,
    stored: CameraChoice,
    path: Option<std::path::PathBuf>,
) -> (App, CamsSeen) {
    let seen = CamsSeen {
        lists: Arc::new(AtomicU64::new(0)),
        choices: Arc::default(),
    };
    let source = Box::new(Cams {
        entries,
        lists: Arc::clone(&seen.lists),
        choices: Arc::clone(&seen.choices),
        current: CameraChoice::Automatic,
    });
    let timing = Timing {
        pass_lease: RIG_LEASE,
        ..Timing::default()
    };
    let keeper =
        Keeper::spawn_with(source, settings(), stored.clone(), timing).expect("the keeper starts");
    let app = on_guard(App::new(
        keeper,
        Strings::for_system(Locale::En, System::Macos),
        english_start(),
        recording(System::Macos).0,
        None,
        Saved::new(UserSettings::default(), stored, path),
        false,
    ));
    (app, seen)
}

/// Opens Settings and passes until a listing has been made and drawn.
fn settings_listed(ctx: &egui::Context, app: &mut App) -> Tree {
    app.set_screen(ctx, Screen::Settings);
    pass_of(ctx, app);
    let listed = app
        .keeper
        .wait_for_view(|view| view.cameras_listed > 0, 100);
    assert!(listed.is_some(), "no listing was made");
    pass_of(ctx, app)
}

const TWO: [(&str, &str); 2] = [("a", "Desk"), ("b", "Room")];

/// The camera select's node in `tree`: the combo box labelled by the
/// heading 카메라.
fn camera_combo<'t>(tree: &'t Tree, app: &App) -> Option<&'t egui::accesskit::Node> {
    let title = app.strings.label("settings-camera");
    let heading = tree
        .nodes
        .iter()
        .position(|node| node.role() == Role::Label && node.value() == Some(title.as_str()))
        .map(|at| tree.ids[at])?;
    tree.nodes
        .iter()
        .find(|node| node.role() == Role::ComboBox && node.labelled_by().contains(&heading))
}

/// The camera select's list opened by a click on its field; the centre of
/// the option `name` in it.
fn camera_option_at(ctx: &egui::Context, app: &mut App, name: &str) -> Pos2 {
    let tree = frame(ctx, Vec::new(), |ui| app.both(ui));
    let field = bounds(camera_combo(&tree, app).expect("no camera select"));
    click(ctx, field.center(), |ui| app.both(ui));
    let tree = frame(ctx, Vec::new(), |ui| app.both(ui));
    let node = tree
        .nodes
        .iter()
        .find(|node| node.role() == Role::ListBoxOption && node.label() == Some(name))
        .unwrap_or_else(|| panic!("no option {name}"));
    bounds(node).center()
}

/// Whether the camera select's list is open.
fn camera_list_open(ctx: &egui::Context) -> bool {
    select::is_open(ctx, settings_view::camera_group())
}

#[test]
fn choosing_a_camera_tells_the_keeper_and_saves() {
    let scratch = Scratch::new("camera");
    // Two cameras of one name: the second is labelled "Cam (2)", but its
    // choice must carry the name as listed.
    let twins = vec![("a", "Cam"), ("b", "Cam")];
    let (mut app, seen) = cams_app(twins, CameraChoice::Automatic, Some(scratch.file()));
    let ctx = themed();
    settings_listed(&ctx, &mut app);
    let at = camera_option_at(&ctx, &mut app, "Cam (2)");
    click(&ctx, at, |ui| app.both(ui));
    assert_eq!(app.saved.camera, chosen_camera("b", "Cam"));
    logic_at(&ctx, &mut app, Some(true), Instant::now() + SAVE_AFTER);
    assert_eq!(
        crate::settings::load_camera(&scratch.file()),
        chosen_camera("b", "Cam")
    );
    // Back on the main screen the next start is handed that choice.
    app.set_screen(&ctx, Screen::Main);
    pass_of(&ctx, &mut app);
    let failed = app
        .keeper
        .wait_for_view(|view| view.start_error.is_some(), 100);
    assert!(failed.is_some(), "no start");
    let choices = seen.choices.lock().expect("the choices").clone();
    assert_eq!(choices, [chosen_camera("b", "Cam")]);
}

#[test]
fn choosing_the_default_removes_the_key() {
    let scratch = Scratch::new("camera-default");
    let stored = chosen_camera("b", "Room");
    crate::settings::save(&scratch.file(), &UserSettings::default(), &stored).expect("saved");
    let (mut app, _) = cams_app(TWO.to_vec(), stored, Some(scratch.file()));
    let ctx = themed();
    settings_listed(&ctx, &mut app);
    let default = app
        .strings
        .with_camera_name("settings-camera-default-named", "Desk");
    let at = camera_option_at(&ctx, &mut app, &default);
    click(&ctx, at, |ui| app.both(ui));
    assert_eq!(app.saved.camera, CameraChoice::Automatic);
    logic_at(&ctx, &mut app, Some(true), Instant::now() + SAVE_AFTER);
    let text = fs::read_to_string(scratch.file()).expect("the file");
    assert!(!text.contains("camera"), "{text}");
}

/// A camera chosen in an earlier run comes in the window's parts: the
/// keeper's first start is handed it, and a save of another setting writes
/// it back rather than dropping it.
#[test]
fn a_stored_camera_survives_a_save_of_another_setting() {
    let scratch = Scratch::new("camera-kept");
    let stored = chosen_camera("b", "Room");
    crate::settings::save(&scratch.file(), &UserSettings::default(), &stored).expect("saved");
    let (choices, lists) = (Arc::default(), Arc::default());
    let source: Box<dyn LoopSource> = Box::new(Cams {
        entries: TWO.to_vec(),
        lists,
        choices: Arc::clone(&choices),
        current: CameraChoice::Automatic,
    });
    let timing = Timing {
        pass_lease: RIG_LEASE,
        ..Timing::default()
    };
    let user = UserSettings::default();
    let parts = (source, user, stored.clone(), Some(scratch.file()));
    let (keeper, saved) = keeper_and_saved(parts, false, timing).expect("the keeper starts");
    let mut app = on_guard(App::new(
        keeper,
        Strings::for_system(Locale::En, System::Macos),
        english_start(),
        recording(System::Macos).0,
        None,
        saved,
        false,
    ));
    let ctx = themed();
    full(&ctx, &mut app, Some(true), false);
    assert!(
        app.keeper
            .wait_for_view(|view| view.start_error.is_some(), 100)
            .is_some()
    );
    assert_eq!(
        *choices.lock().expect("the choices"),
        std::slice::from_ref(&stored)
    );
    app.choose(margin(CoverMargin::Snug), Instant::now());
    logic_at(&ctx, &mut app, Some(true), Instant::now() + SAVE_AFTER);
    assert_eq!(written(&scratch.file()), Some(margin(CoverMargin::Snug)));
    assert_eq!(crate::settings::load_camera(&scratch.file()), stored);
}

/// A background stored in an earlier run reaches the keeper's first start,
/// and a change made in the window writes it back and keeps it in the
/// settings the next start is given: no control shows the background, so
/// nothing in the window may drop it.
#[test]
fn a_stored_background_reaches_the_loop_and_survives_a_change_in_the_window() {
    use crate::settings::Swatch;
    use garim_render::BackgroundEffect;
    let scratch = Scratch::new("background-kept");
    let stored = UserSettings {
        background: BackgroundEffect::Blur,
        ..UserSettings::default()
    };
    crate::settings::save(&scratch.file(), &stored, &CameraChoice::Automatic).expect("saved");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let source: Box<dyn LoopSource> = Box::new(Remembers(Arc::clone(&seen)));
    let timing = Timing {
        pass_lease: RIG_LEASE,
        ..Timing::default()
    };
    let user = crate::settings::load(&scratch.file());
    let parts = (source, user, CameraChoice::Automatic, Some(scratch.file()));
    let (keeper, saved) = keeper_and_saved(parts, false, timing).expect("the keeper starts");
    let mut app = on_guard(App::new(
        keeper,
        Strings::for_system(Locale::En, System::Macos),
        english_start(),
        recording(System::Macos).0,
        None,
        saved,
        false,
    ));
    let ctx = themed();
    full(&ctx, &mut app, Some(true), false);
    let first = start_number(&app, &seen, 1);
    assert_eq!(first.render.background, BackgroundEffect::Blur);
    let colour = Swatch::Blue;
    app.choose(
        UserSettings {
            colour,
            ..app.saved.user
        },
        Instant::now(),
    );
    logic_at(&ctx, &mut app, Some(true), Instant::now() + SAVE_AFTER);
    let expected = UserSettings { colour, ..stored };
    assert_eq!(written(&scratch.file()), Some(expected));
    app.keeper.not_shown();
    app.keeper.shown(Instant::now());
    let second = start_number(&app, &seen, 2);
    assert_eq!(second.render.background, BackgroundEffect::Blur);
    assert_eq!(second, expected.pipeline(false));
}

/// The stored background picture, which no control offers, is written back
/// unchanged when the window saves another setting.
#[test]
fn a_stored_background_picture_survives_a_save_of_another_setting() {
    use crate::artwork::BackgroundPicture;
    use crate::settings::Swatch;
    let scratch = Scratch::new("background-picture-kept");
    let stored = UserSettings {
        background_picture: BackgroundPicture::Sky,
        ..UserSettings::default()
    };
    crate::settings::save(&scratch.file(), &stored, &CameraChoice::Automatic).expect("saved");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let source: Box<dyn LoopSource> = Box::new(Remembers(Arc::clone(&seen)));
    let timing = Timing {
        pass_lease: RIG_LEASE,
        ..Timing::default()
    };
    let user = crate::settings::load(&scratch.file());
    let parts = (source, user, CameraChoice::Automatic, Some(scratch.file()));
    let (keeper, saved) = keeper_and_saved(parts, false, timing).expect("the keeper starts");
    let mut app = on_guard(App::new(
        keeper,
        Strings::for_system(Locale::En, System::Macos),
        english_start(),
        recording(System::Macos).0,
        None,
        saved,
        false,
    ));
    let ctx = themed();
    full(&ctx, &mut app, Some(true), false);
    let colour = Swatch::Blue;
    app.choose(
        UserSettings {
            colour,
            ..app.saved.user
        },
        Instant::now(),
    );
    logic_at(&ctx, &mut app, Some(true), Instant::now() + SAVE_AFTER);
    let expected = UserSettings { colour, ..stored };
    assert_eq!(written(&scratch.file()), Some(expected));
    let text = std::fs::read_to_string(scratch.file()).expect("read");
    assert!(
        text.replace("\r\n", "\n")
            .lines()
            .any(|line| line == "background-picture = \"sky\""),
        "{text}"
    );
}

/// The six background notes' identifiers.
const BACKGROUND_STRIPS: [&str; 6] = [
    "state-strip-background-waiting-blur",
    "state-strip-background-waiting-image",
    "state-strip-background-waiting-solid",
    "state-strip-background-unavailable-blur",
    "state-strip-background-unavailable-image",
    "state-strip-background-unavailable-solid",
];

/// Delivers frames 300 ms apart from `from` until the loop says its
/// background effect cannot run; the time to deliver the next one at. The
/// rig's segmenter cannot be built, so an effect that is on closes by rule.
fn deliver_until_the_background_cannot_run(run: &Reading, from: u64) -> u64 {
    for step in 0..40 {
        let millis = from + step * 300;
        run.deliver(millis);
        let closed = run.app.keeper.wait_for_view(
            |view| {
                view.status
                    .is_some_and(|status| status.background == pipeline::BackgroundState::CannotRun)
            },
            5,
        );
        if closed.is_some() {
            return millis + 300;
        }
    }
    panic!("the background effect never closed");
}

/// The background notes a drawn pass of `run` shows once it holds a
/// picture, by identifier; frames are delivered from `from` on, 300 ms
/// apart, each awaited as [`await_picture`] does, until a pass holds one.
fn background_strips_drawn(run: &mut Reading, from: u64) -> Vec<&'static str> {
    let mut millis = from;
    pass_run(run);
    while run.app.preview.picture_policy().is_none() && millis < from + 40 * 300 {
        let view = run.app.keeper.view();
        let before = view.status.map_or(0, |status| status.composed_frames);
        run.deliver(millis);
        await_view(run, |view| {
            view.status
                .is_some_and(|status| status.composed_frames > before)
        });
        pass_run(run);
        millis += 300;
    }
    assert!(run.app.preview.picture_policy().is_some(), "no picture");
    let texts = pass_run(run).texts();
    BACKGROUND_STRIPS
        .into_iter()
        .filter(|id| texts.contains(&run.app.strings.label(id)))
        .collect()
}

/// Delivers frames from `from` until the loop publishes a covered frame
/// and says its background effect cannot run; then the background notes a
/// drawn pass shows with a picture held.
fn covered_with_the_background_closed(run: &mut Reading, from: u64) -> Vec<&'static str> {
    let next = deliver_until_the_background_cannot_run(run, from);
    let next = deliver_until(run, next, |policy| policy == Some(PolicyOutput::Covered));
    background_strips_drawn(run, next)
}

/// Under 이미지 the note names the picture or the solid frame by whether
/// the installation has a whole-frame picture; under 그대로 there is none;
/// a choice of 흐림 in the window is what the note says next. The rig's
/// segmenter cannot be built, so an effect that is on cannot run, and its
/// detector finds one face (under mosaic, which asks for no landmarks), so
/// the covered row is drawn.
#[test]
fn the_app_sets_what_is_sent_without_a_matte_from_the_stored_settings() {
    use garim_render::BackgroundEffect;
    let mosaic = styled(CoverStyle::Mosaic);
    let image = UserSettings {
        background: BackgroundEffect::Picture,
        ..mosaic
    };
    for (whole_frame_picture, expected) in [
        (true, "state-strip-background-unavailable-image"),
        (false, "state-strip-background-unavailable-solid"),
    ] {
        let mut run = reading_stored(image, whole_frame_picture);
        let drawn = covered_with_the_background_closed(&mut run, 0);
        assert_eq!(drawn, [expected], "{whole_frame_picture}");
    }
    let mut run = reading_stored(mosaic, false);
    let next = deliver_until(&run, 0, |policy| policy == Some(PolicyOutput::Covered));
    assert_eq!(background_strips_drawn(&mut run, next), Vec::<&str>::new());
    let blur = UserSettings {
        background: BackgroundEffect::Blur,
        ..run.app.saved.user
    };
    run.app.choose(blur, Instant::now());
    // Later than every frame delivered above (at most 80 of 300 ms each).
    let drawn = covered_with_the_background_closed(&mut run, 30_000);
    assert_eq!(drawn, ["state-strip-background-unavailable-blur"]);
}

/// A click on the segment named `name` of the 배경 row through the app.
fn click_background(run: &mut Reading, name: &str) {
    let at = item_at(&run.ctx, &mut run.app, name);
    click(&run.ctx, at, |ui| run.app.both(ui));
}

/// The rig's segmenter cannot be built, so the loop that was given 흐림
/// says the effect cannot run, and the strip says what it sends instead.
#[test]
fn choosing_blur_in_the_window_reaches_the_loop() {
    use garim_render::BackgroundEffect;
    let mut run = reading_stored(styled(CoverStyle::Mosaic), false);
    run.app.has_segmenter = true;
    click_background(&mut run, "Blur");
    assert_eq!(run.app.saved.user.background, BackgroundEffect::Blur);
    let drawn = covered_with_the_background_closed(&mut run, 0);
    assert_eq!(drawn, ["state-strip-background-unavailable-blur"]);
}

/// Without the model a click on 흐림 changes nothing: the setting, the
/// file and the loop's effect all stay off.
#[test]
fn a_refused_row_cannot_switch_the_effect_on() {
    use garim_render::BackgroundEffect;
    let mosaic = styled(CoverStyle::Mosaic);
    let mut run = reading_stored(mosaic, false);
    assert!(!run.app.has_segmenter);
    click_background(&mut run, "Blur");
    assert_eq!(run.app.saved.user, mosaic);
    assert_eq!(run.app.saved.user.background, BackgroundEffect::None);
    assert!(
        !run.app.saved.unsaved && run.app.saved.due.is_none(),
        "a write is owed"
    );
    let next = deliver_until(&run, 0, |policy| policy == Some(PolicyOutput::Covered));
    let state = run.app.keeper.view().status.map(|status| status.background);
    assert_eq!(state, Some(pipeline::BackgroundState::Off));
    assert_eq!(background_strips_drawn(&mut run, next), Vec::<&str>::new());
}

/// A stored 흐림 with the model missing stays chosen and in force: the
/// loop runs it (and cannot), the strip says so, and the row gives the
/// reason.
#[test]
fn a_stored_effect_with_the_model_missing_shows_the_reason_and_the_note() {
    use garim_render::BackgroundEffect;
    let blur = UserSettings {
        background: BackgroundEffect::Blur,
        ..styled(CoverStyle::Mosaic)
    };
    let mut run = reading_stored(blur, false);
    let drawn = covered_with_the_background_closed(&mut run, 0);
    assert_eq!(drawn, ["state-strip-background-unavailable-blur"]);
    let tree = pass_run(&mut run);
    let reason = run.app.strings.label("controls-background-unavailable");
    assert_eq!(painted_texts(&tree, &reason).len(), 1);
    let segment = tree
        .nodes
        .iter()
        .find(|node| node.role() == Role::RadioButton && node.label() == Some("Blur"))
        .expect("the Blur segment");
    assert!(segment.is_disabled());
    assert_eq!(segment.toggled(), Some(egui::accesskit::Toggled::True));
    assert_eq!(run.app.saved.user, blur);
}

/// 이미지 chosen in the window on an installation without a whole-frame
/// picture: the loop has it, and the note names the solid frame.
#[test]
fn picture_chosen_without_a_bundled_picture_sends_the_solid_cover() {
    use garim_render::BackgroundEffect;
    let mut run = reading_stored(styled(CoverStyle::Mosaic), false);
    run.app.has_segmenter = true;
    click_background(&mut run, "Image");
    assert_eq!(run.app.saved.user.background, BackgroundEffect::Picture);
    let drawn = covered_with_the_background_closed(&mut run, 0);
    assert_eq!(drawn, ["state-strip-background-unavailable-solid"]);
}

/// A reader keeps a loop running on `started_on`, the window on Settings,
/// the source listing [`TWO`].
fn reading_on_settings(started_on: CameraChoice) -> Reading {
    let count = Arc::new(Mutex::new(ReaderCount::Known(1)));
    let (camera, driver) = (CameraSlot::default(), DriverSlot::default());
    let clock = Arc::new(AtomicU64::new(0));
    let source = Box::new(Listed(ReadingSource {
        found: Found::NoFaces,
        count: Arc::clone(&count),
        camera: Arc::clone(&camera),
        driver: Arc::clone(&driver),
        clock: Arc::clone(&clock),
        keep_unknown: false,
        reopens: None,
        built: Arc::default(),
    }));
    let timing = Timing {
        pass_lease: RIG_LEASE,
        ..Timing::default()
    };
    let keeper = Keeper::spawn_with(source, settings(), started_on.clone(), timing)
        .expect("the keeper starts");
    let saved = Saved::new(UserSettings::default(), started_on, None);
    let strings = Strings::for_system(Locale::En, System::Macos);
    let (desktop, _) = recording(System::Macos);
    let mut app = on_guard(App::new(
        keeper,
        strings,
        english_start(),
        desktop,
        None,
        saved,
        false,
    ));
    let record = tray_on(&mut app);
    let ctx = themed();
    full(&ctx, &mut app, Some(true), false);
    let running = app.keeper.wait_for_view(
        |view| view.phase == crate::keeper::Phase::Running && view.readers == ReaderCount::Known(1),
        100,
    );
    assert!(running.is_some(), "the loop never ran");
    let mut run = Reading {
        app,
        count,
        camera,
        driver,
        clock,
        record,
        ctx,
    };
    settings_listed(&run.ctx, &mut run.app);
    run
}

/// A [`ReadingSource`] that also lists [`TWO`].
struct Listed(ReadingSource);

impl LoopSource for Listed {
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        self.0.start_loop(settings, false, None)
    }

    fn cameras(&self) -> Option<crate::keeper::Listing> {
        Cams {
            entries: TWO.to_vec(),
            lists: Arc::default(),
            choices: Arc::default(),
            current: CameraChoice::Automatic,
        }
        .cameras()
    }
}

fn note_shown(run: &mut Reading) -> bool {
    let note = run.app.strings.label("settings-camera-note-in-use");
    pass_run(run).texts().contains(&note)
}

/// Default to a chosen camera: the reader keeps the loop on the default,
/// so the note says the camera changes later.
#[test]
fn the_note_shows_only_while_a_running_loop_stands_on_another_choice() {
    let mut run = reading_on_settings(CameraChoice::Automatic);
    assert!(!note_shown(&mut run), "nothing was changed");
    let at = camera_option_at(&run.ctx, &mut run.app, "Room");
    click(&run.ctx, at, |ui| run.app.both(ui));
    assert!(
        run.app
            .keeper
            .wait_for_view(|view| view.camera_outdated, 100)
            .is_some()
    );
    assert!(note_shown(&mut run));
    // The reader still keeps the loop: it was not restarted.
    assert_eq!(run.app.keeper.view().phase, crate::keeper::Phase::Running);
}

/// Chosen to the default, on a loop that started on the chosen camera.
#[test]
fn the_note_shows_after_a_chosen_camera_is_changed_back_to_the_default_while_a_reader_keeps_the_loop()
 {
    let mut run = reading_on_settings(chosen_camera("b", "Room"));
    assert!(!note_shown(&mut run), "nothing was changed");
    let default = run
        .app
        .strings
        .with_camera_name("settings-camera-default-named", "Desk");
    let at = camera_option_at(&run.ctx, &mut run.app, &default);
    click(&run.ctx, at, |ui| run.app.both(ui));
    assert_eq!(run.app.saved.camera, CameraChoice::Automatic);
    assert!(note_shown(&mut run));
}

/// The chosen camera's row on the main screen: its 카메라 선택 opens
/// Settings with the camera select's field focused, in view and its list
/// closed, by click and by Enter; not under a dialog.
#[test]
fn choose_camera_opens_settings_with_the_camera_select_focused() {
    let label = |app: &App| app.strings.label("state-action-choose-camera");
    let group = |app: &App| app.strings.label("settings-camera");
    let stored = chosen_camera("z", "Gone");
    let ctx = themed();
    // A click.
    let (mut app, _) = cams_app(TWO.to_vec(), stored.clone(), None);
    full(&ctx, &mut app, Some(true), false);
    let failed = app
        .keeper
        .wait_for_view(|view| view.start_error.is_some(), 100);
    assert!(failed.is_some(), "no start");
    let tree = pass_of(&ctx, &mut app);
    let (_, button) = node_of(&tree, Role::Button, &label(&app)).expect("no 카메라 선택");
    click(&ctx, bounds(button).center(), |ui| app.both(ui));
    assert_eq!(app.screen, Screen::Settings);
    let listed = app
        .keeper
        .wait_for_view(|view| view.cameras_listed > 0, 100);
    assert!(listed.is_some());
    pass_of(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    let focus = tree.focus.as_ref().expect("nothing has the focus");
    assert_eq!(focus.role(), Role::ComboBox);
    // The name is read through the node that labels the field.
    let by = focus.labelled_by().first().and_then(|id| tree.node(*id));
    let name = by.and_then(|node| node.label().or(node.value()));
    assert_eq!(name, Some(group(&app).as_str()));
    let field = bounds(focus);
    let shown = Rect::from_min_max(
        pos2(0.0, tokens::size::TOPBAR),
        pos2(tokens::size::WINDOW_WIDTH, tokens::WINDOW_HEIGHT),
    );
    assert!(shown.contains_rect(field), "not in view: {field:?}");
    assert!(!camera_list_open(&ctx), "the list opened");
    // Enter on the focused button.
    let (mut app, _) = cams_app(TWO.to_vec(), stored.clone(), None);
    let ctx = themed();
    full(&ctx, &mut app, Some(true), false);
    assert!(
        app.keeper
            .wait_for_view(|view| view.start_error.is_some(), 100)
            .is_some()
    );
    let name = label(&app);
    tab_to(&ctx, &mut app, &name);
    frame(&ctx, key(Key::Enter), |ui| app.both(ui));
    assert_eq!(app.screen, Screen::Settings);
}

/// 카메라 선택 asked for the camera select's focus, but the listing shows
/// no group (one camera, the default stored): the wish ends at that pass,
/// and a later listing that shows the group does not move the focus.
#[test]
fn the_camera_focus_wish_ends_when_a_listing_shows_no_group() {
    let (mut app, _) = cams_app(vec![("a", "Desk")], CameraChoice::Automatic, None);
    let ctx = themed();
    // No start is asked for (no full pass of the main screen): a failed
    // start would ask a listing of its own, which could land after the
    // list planted below and replace it. Entering Settings asks the only
    // one, and the keeper lists on no timer.
    app.open_camera_group(&ctx);
    pass_of(&ctx, &mut app);
    let listed = app
        .keeper
        .wait_for_view(|view| view.cameras_listed == 1, 100);
    assert!(listed.is_some(), "no listing was made");
    let tree = pass_of(&ctx, &mut app);
    assert!(camera_combo(&tree, &app).is_none(), "the group is shown");
    assert!(!app.focus_camera_group, "the wish is still pending");
    // A later listing shows the group: planted, as the window reads it,
    // since this source lists one camera only.
    let two = crate::keeper::camera_list(crate::keeper::Listing {
        entries: TWO
            .iter()
            .map(|(id, name)| garim_capture::Device {
                id: garim_capture::DeviceId((*id).to_owned()),
                name: (*name).to_owned(),
            })
            .collect(),
        default: None,
    });
    app.cameras.list = Some(Arc::new(two));
    pass_of(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(
        app.keeper.view().cameras_listed,
        1,
        "another listing landed"
    );
    assert!(
        camera_combo(&tree, &app).is_some(),
        "the group is not shown"
    );
    let focused = ctx.memory(|memory| memory.focused());
    assert_ne!(
        focused,
        Some(settings_view::camera_group()),
        "the focus moved"
    );
}

/// A click at `at` whose release comes in the first pass after `open`
/// opened a dialog: the app's own guard is all that stands between the
/// click and its action there, since egui blocks the layer under a modal
/// only from the pass after the one that first shows it.
fn click_as_a_dialog_opens(
    ctx: &egui::Context,
    app: &mut App,
    at: Pos2,
    open: impl FnOnce(&mut App),
) {
    let press = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(ctx, vec![Event::PointerMoved(at)], |ui| app.both(ui));
    frame(ctx, vec![press(true)], |ui| app.both(ui));
    open(app);
    frame(ctx, vec![press(false)], |ui| app.both(ui));
}

#[test]
fn choose_camera_on_the_strip_under_the_refusal_dialog_opens_nothing() {
    let (mut app, _) = cams_app(TWO.to_vec(), chosen_camera("z", "Gone"), None);
    let ctx = themed();
    full(&ctx, &mut app, Some(true), false);
    let failed = app
        .keeper
        .wait_for_view(|view| view.start_error.is_some(), 100);
    assert!(failed.is_some(), "no start");
    let tree = pass_of(&ctx, &mut app);
    let label = app.strings.label("state-action-choose-camera");
    let (_, button) = node_of(&tree, Role::Button, &label).expect("no 카메라 선택");
    // Opened just before the release: with no reader known, a pass's facts
    // close the refused Quit's dialog after its drawing.
    click_as_a_dialog_opens(&ctx, &mut app, bounds(button).center(), |app| {
        app.refusal = Some(Refusal {
            text: String::new(),
            focus_pending: false,
        });
    });
    assert_eq!(app.screen, Screen::Main);
    assert!(!app.focus_camera_group, "a focus is pending");
}

#[test]
fn a_camera_picked_under_either_dialog_is_not_applied() {
    let refusal = |app: &mut App| {
        app.refusal = Some(Refusal {
            text: String::new(),
            focus_pending: false,
        });
    };
    let confirm = |app: &mut App| {
        app.confirm = Some(Confirm {
            focus_pending: false,
            shown_at: None,
        });
    };
    let dialogs: [fn(&mut App); 2] = [refusal, confirm];
    for (at_dialog, open) in dialogs.into_iter().enumerate() {
        let (mut app, _) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
        let ctx = themed();
        settings_listed(&ctx, &mut app);
        let at = camera_option_at(&ctx, &mut app, "Room");
        click_as_a_dialog_opens(&ctx, &mut app, at, open);
        pass_of(&ctx, &mut app);
        assert_eq!(
            app.saved.camera,
            CameraChoice::Automatic,
            "dialog {at_dialog}"
        );
        assert!(
            !camera_list_open(&ctx),
            "dialog {at_dialog}: the list is open"
        );
    }
}

/// Escape closes the open camera list and stays on Settings; the select
/// keeps the focus, so the next Escape drops it (egui's rule) and the one
/// after goes back.
#[test]
fn escape_with_the_camera_list_open_stays_on_settings() {
    let (mut app, _) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    let ctx = themed();
    settings_listed(&ctx, &mut app);
    camera_option_at(&ctx, &mut app, "Room");
    assert!(camera_list_open(&ctx));
    frame(&ctx, key(Key::Escape), |ui| app.both(ui));
    pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Settings);
    assert!(!camera_list_open(&ctx));
    assert_eq!(app.saved.camera, CameraChoice::Automatic);
    frame(&ctx, key(Key::Escape), |ui| app.both(ui));
    pass_of(&ctx, &mut app);
    assert_eq!(
        app.screen,
        Screen::Settings,
        "the Escape that drops the focus went back"
    );
    frame(&ctx, key(Key::Escape), |ui| app.both(ui));
    pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Main, "the last Escape did not go back");
}

/// An app on Settings storing 영상을 끄기, its camera list open; the
/// centre of the first choice row under the list that is not chosen and
/// does not ask first, and the stored settings.
fn camera_list_open_over_a_row(ctx: &egui::Context) -> (App, Pos2, UserSettings) {
    let (mut app, _) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    let user = UserSettings {
        face_lost: FaceLost::Cover,
        ..UserSettings::default()
    };
    app.saved = Saved::new(user, CameraChoice::Automatic, None);
    settings_listed(ctx, &mut app);
    camera_option_at(ctx, &mut app, "Room");
    let tree = pass_of(ctx, &mut app);
    let list = bounds(tree.of_role(Role::ListBox).expect("no list"));
    let row = choice_row_in(&tree, &app, list).expect("no other choice row under the list");
    (app, row, user)
}

/// The centre of the first choice row of `tree` inside `area` that is not
/// chosen and does not ask first.
fn choice_row_in(tree: &Tree, app: &App, area: Rect) -> Option<Pos2> {
    let asks = app.strings.label("settings-face-lost-as-is");
    tree.nodes
        .iter()
        .filter(|node| node.role() == Role::RadioButton)
        .filter(|node| node.toggled() == Some(egui::accesskit::Toggled::False))
        .filter(|node| node.label() != Some(asks.as_str()))
        .map(|node| bounds(node).center())
        .find(|centre| area.contains(*centre))
}

/// The same with the list opened by an accessibility Click on the field.
#[test]
fn escape_with_the_camera_list_opened_by_accessibility_stays_on_settings() {
    let (mut app, _) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    let ctx = themed();
    settings_listed(&ctx, &mut app);
    let request = egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: settings_view::camera_group().accesskit_id(),
        data: None,
    };
    frame(&ctx, vec![Event::AccessKitActionRequest(request)], |ui| {
        app.both(ui)
    });
    pass_of(&ctx, &mut app);
    assert!(camera_list_open(&ctx), "the list did not open");
    frame(&ctx, key(Key::Escape), |ui| app.both(ui));
    pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Settings);
    assert!(!camera_list_open(&ctx));
}

/// A new listing that lands under the open camera list closes it, and the
/// click that follows where it stood, on another setting's row, chooses
/// nothing.
#[test]
fn a_new_listing_under_an_open_camera_list_closes_it_and_chooses_nothing() {
    let ctx = themed();
    let (mut app, at, user) = camera_list_open_over_a_row(&ctx);
    // The same cameras the other way round: the rows' places change.
    let reversed = crate::keeper::camera_list(crate::keeper::Listing {
        entries: TWO
            .iter()
            .rev()
            .map(|(id, name)| garim_capture::Device {
                id: garim_capture::DeviceId((*id).to_owned()),
                name: (*name).to_owned(),
            })
            .collect(),
        default: None,
    });
    app.cameras.list = Some(Arc::new(reversed));
    pass_of(&ctx, &mut app);
    assert!(!camera_list_open(&ctx), "the list stayed open");
    click(&ctx, at, |ui| app.both(ui));
    pass_of(&ctx, &mut app);
    assert_eq!(app.saved.camera, CameraChoice::Automatic);
    assert_eq!(app.saved.user, user, "another setting changed");
    assert!(app.confirm.is_none(), "a dialog opened");
}

/// The control: the list closed by Escape, the same click at once is taken.
#[test]
fn a_click_where_the_camera_list_stood_after_escape_is_taken_in_the_app() {
    let ctx = themed();
    let (mut app, at, user) = camera_list_open_over_a_row(&ctx);
    frame(&ctx, key(Key::Escape), |ui| app.both(ui));
    assert!(!camera_list_open(&ctx), "Escape left the list open");
    click(&ctx, at, |ui| app.both(ui));
    pass_of(&ctx, &mut app);
    assert_ne!(app.saved.user, user, "the click was not taken");
    assert!(app.confirm.is_none(), "a dialog opened");
}

/// Opening the language's list closes the camera's, which chose nothing.
#[test]
fn opening_the_language_list_closes_the_camera_list() {
    let (mut app, _) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    // 영상을 끄기 stored: the default's row, under the camera list, is
    // another choice.
    let user = UserSettings {
        face_lost: FaceLost::Cover,
        ..UserSettings::default()
    };
    app.saved = Saved::new(user, CameraChoice::Automatic, None);
    let ctx = themed();
    settings_listed(&ctx, &mut app);
    camera_option_at(&ctx, &mut app, "Room");
    assert!(camera_list_open(&ctx));
    let tree = pass_of(&ctx, &mut app);
    let camera_list = bounds(tree.of_role(Role::ListBox).expect("no camera list"));
    let language = settings_view::language_select();
    let request = egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: language.accesskit_id(),
        data: None,
    };
    frame(&ctx, vec![Event::AccessKitActionRequest(request)], |ui| {
        app.both(ui)
    });
    for _ in 0..4 {
        if select::is_open(&ctx, language) {
            break;
        }
        pass_of(&ctx, &mut app);
    }
    assert!(select::is_open(&ctx, language), "the language list is shut");
    assert!(!camera_list_open(&ctx), "the camera list is still open");
    assert_eq!(app.saved.camera, CameraChoice::Automatic);
    // A close by the other list leaves no guard: with the language list
    // closed by Escape, a click at once where the camera list stood, on
    // another row, is taken.
    frame(&ctx, key(Key::Escape), |ui| app.both(ui));
    pass_of(&ctx, &mut app);
    assert!(
        !select::is_open(&ctx, language),
        "Escape left the list open"
    );
    // The language list's opening scrolled the page; the wheel, below the
    // camera list's old place, scrolls it back. Its passes stay well within
    // a guard's half second (thirty passes of the harness's clock).
    let below = pos2(
        tokens::size::WINDOW_WIDTH / 2.0,
        tokens::WINDOW_HEIGHT - 60.0,
    );
    assert!(!camera_list.contains(below), "{camera_list:?}");
    let wheel = vec![
        Event::PointerMoved(below),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 4000.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    frame(&ctx, wheel, |ui| app.both(ui));
    let mut tree = pass_of(&ctx, &mut app);
    for _ in 0..12 {
        if choice_row_in(&tree, &app, camera_list).is_some() {
            break;
        }
        tree = pass_of(&ctx, &mut app);
    }
    let before = app.saved.user;
    let at = choice_row_in(&tree, &app, camera_list).unwrap_or_else(|| {
        let rows: Vec<_> = tree
            .nodes
            .iter()
            .filter(|node| node.role() == Role::RadioButton)
            .map(|node| (node.label(), node.toggled(), bounds(node).center()))
            .collect();
        panic!("no other row in {camera_list:?}: {rows:?}")
    });
    click(&ctx, at, |ui| app.both(ui));
    pass_of(&ctx, &mut app);
    assert_ne!(app.saved.user, before, "the click was not taken");
}

#[test]
fn a_camera_picked_under_the_confirm_dialog_is_not_applied() {
    let (mut app, seen) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    let ctx = themed();
    settings_listed(&ctx, &mut app);
    let at = camera_option_at(&ctx, &mut app, "Room");
    click_as_a_dialog_opens(&ctx, &mut app, at, |app| {
        app.confirm = Some(Confirm {
            focus_pending: false,
            shown_at: None,
        });
    });
    assert_eq!(app.saved.camera, CameraChoice::Automatic);
    // The keeper still holds the default: the next start is handed it.
    app.confirm = None;
    app.set_screen(&ctx, Screen::Main);
    pass_of(&ctx, &mut app);
    let failed = app
        .keeper
        .wait_for_view(|view| view.start_error.is_some(), 100);
    assert!(failed.is_some(), "no start");
    let choices = seen.choices.lock().expect("the choices").clone();
    assert_eq!(choices, [CameraChoice::Automatic]);
}

#[test]
fn a_list_is_asked_when_settings_opens_and_after_a_failed_start_and_never_on_a_timer() {
    let (mut app, seen) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    let ctx = themed();
    full(&ctx, &mut app, Some(true), false);
    assert!(
        app.keeper
            .wait_for_view(|view| view.start_error.is_some(), 100)
            .is_some()
    );
    pass_of(&ctx, &mut app);
    let listed = app
        .keeper
        .wait_for_view(|view| view.cameras_listed == 1, 100);
    assert!(listed.is_some(), "a failed start asked no list");
    for _ in 0..5 {
        pass_of(&ctx, &mut app);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(seen.lists.load(Ordering::SeqCst), 1, "listed on a timer");
    app.set_screen(&ctx, Screen::Settings);
    let listed = app
        .keeper
        .wait_for_view(|view| view.cameras_listed == 2, 100);
    assert!(listed.is_some(), "opening Settings asked no list");
    for _ in 0..5 {
        pass_of(&ctx, &mut app);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(seen.lists.load(Ordering::SeqCst), 2, "listed on a timer");
}

/// Once a list was made, the keeper lists again by itself on an arrival:
/// a failed start then asks none.
#[test]
fn a_failed_start_asks_a_list_only_while_none_was_made() {
    let (mut app, seen) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    let ctx = themed();
    full(&ctx, &mut app, Some(true), false);
    assert!(
        app.keeper
            .wait_for_view(|view| view.start_error.is_some(), 100)
            .is_some()
    );
    pass_of(&ctx, &mut app);
    assert!(
        app.keeper
            .wait_for_view(|view| view.cameras_listed == 1, 100)
            .is_some()
    );
    // Another edge into a failed start, as after a retry that failed.
    app.start_failed_seen = false;
    pass_of(&ctx, &mut app);
    assert!(app.keeper.wait_for_turn(GUARD));
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(seen.lists.load(Ordering::SeqCst), 1);
}

#[test]
fn the_list_is_read_once_per_new_listing() {
    let (app, _) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    app.keeper.list_cameras();
    assert!(
        app.keeper
            .wait_for_view(|view| view.cameras_listed == 1, 100)
            .is_some()
    );
    let mut cameras = Cameras::default();
    cameras.refresh(&app.keeper, 1);
    assert!(cameras.list.is_some(), "a new listing was not read");
    // Forgotten here: a read at the same count would bring it back.
    cameras.list = None;
    cameras.refresh(&app.keeper, 1);
    assert!(cameras.list.is_none(), "read again at the same count");
    cameras.refresh(&app.keeper, 2);
    assert!(cameras.list.is_some(), "the next listing was not read");
}

/// The window drew this pass from its own snapshot of the list while the
/// keeper already holds a newer one in another order: the click maps over
/// the items drawn, never over a list read after them.
#[test]
fn a_click_maps_over_the_items_drawn_in_that_pass_when_a_new_list_lands() {
    let (mut app, _) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    let ctx = themed();
    settings_listed(&ctx, &mut app);
    // The snapshot the window draws: the two cameras the other way round.
    let reversed = crate::keeper::camera_list(crate::keeper::Listing {
        entries: TWO
            .iter()
            .rev()
            .map(|(id, name)| garim_capture::Device {
                id: garim_capture::DeviceId((*id).to_owned()),
                name: (*name).to_owned(),
            })
            .collect(),
        default: None,
    });
    app.cameras.list = Some(Arc::new(reversed));
    let at = camera_option_at(&ctx, &mut app, "Room");
    click(&ctx, at, |ui| app.both(ui));
    assert_eq!(app.saved.camera, chosen_camera("b", "Room"));
}

/// Every log call in `code`, from its macro to its closing `);`: each
/// `tracing::` macro, and, when the file imports from `tracing`, each of
/// the level macros called without the prefix.
fn log_calls(code: &str) -> Vec<&str> {
    let macros = [
        "trace!(", "debug!(", "info!(", "warn!(", "error!(", "event!(",
    ];
    let imports = code.contains("use tracing::");
    let mut calls = Vec::new();
    for name in macros {
        for (at, _) in code.match_indices(name) {
            let before = &code[..at];
            let ident = |c: char| c.is_alphanumeric() || c == '_';
            let qualified = before.ends_with("tracing::");
            let bare = !before.ends_with("::") && !before.ends_with(ident);
            if qualified || (bare && imports) {
                let call = &code[at..];
                calls.push(&call[..call.find(");").unwrap_or(call.len())]);
            }
        }
    }
    calls
}

/// Read from the source text, so it catches what is written in a log call
/// itself: a field or a placeholder named after a camera's id, name, label,
/// list or choice (`?name`, `%label`, `{label}`, `name = ..`), and a
/// positional `{}`, `{:?}` or `{:#?}` in a call that mentions one of those
/// words, through `tracing::` or, where the file imports from `tracing`,
/// a bare level macro; and `dbg!`. It cannot see a value renamed before it
/// is logged, a string formatted elsewhere and logged under another name,
/// a log call in another file, or `Debug` of a type that holds a name. Of
/// those types, only the group's items are checked here for having no
/// derived `Debug`.
#[test]
fn no_log_line_formats_a_camera_name_or_id_in_the_window() {
    let sources = [
        include_str!("../app.rs"),
        include_str!("../pass.rs"),
        include_str!("../main_view.rs"),
        include_str!("../settings_view.rs"),
        include_str!("../select.rs"),
        include_str!("../../settings.rs"),
        include_str!("../../view_model.rs"),
    ];
    let forbidden = [
        "camera", "cameras", "choice", "entry", "label", "labels", "name", "items", "list",
        "stored", "id",
    ];
    // Both line endings, so a CRLF checkout (Windows) reads the same.
    let endings = ["\n", "\r\n"];
    let texts = sources.iter().flat_map(|source| {
        endings.map(|ending| source.replace("\r\n", "\n").replace('\n', ending))
    });
    for source in texts {
        let code = code_above_the_test_module(&source);
        assert!(code.contains("fn "), "nothing above the test module");
        for call in log_calls(&code) {
            let positional = ["{}", "{:?}", "{:#?}"].iter().any(|p| call.contains(p));
            for word in forbidden {
                let formatted = [format!("?{word}"), format!("%{word}"), format!("{{{word}")];
                for pattern in formatted {
                    assert!(!call.contains(&pattern), "{call}");
                }
                assert!(!call.contains(&format!("{word} =")), "{call}");
                assert!(!(positional && names(call, word)), "{call}");
            }
        }
        assert!(!code.contains("dbg!("));
    }
    // The group's items hold labels made from names: no `Debug` to print.
    // Every line between the end of the item before the struct and the
    // struct (its doc, attributes, blank lines and comments, a derive split
    // over several lines included), by lines; and no hand-written impl.
    let view_model = include_str!("../../view_model.rs");
    let lines: Vec<&str> = view_model.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.starts_with("pub struct CameraItems"))
        .expect("the items");
    let above = lines[..at]
        .iter()
        .rev()
        .take_while(|line| line.trim_end() != "}");
    for line in above {
        assert!(!line.contains("derive"), "{line}");
    }
    assert!(!view_model.contains("Debug for CameraItems"));
}

/// Tab visits the bar first (on macOS its stops are Settings and Help;
/// the close control is the system's) and then the settings button, as for
/// 다시 시도.
#[test]
fn the_settings_button_is_the_first_tab_stop_after_the_bar() {
    let (mut run, _asked) = refused_on_macos();
    let name = Some(settings_button_name(&run.app));
    let bar = ["window-settings", "window-help"].map(|id| Some(run.app.strings.label(id)));
    let order = tab_order(&mut run, 6);
    assert_eq!(order[..2], bar, "the bar is not first: {order:?}");
    assert_eq!(order.get(2), Some(&name), "{order:?}");
}

// The guide's sentence in the preview's strip.

use crate::settings::{Guide, load_guide};
use crate::view_model::GUIDE_STRIP_ID;

/// `run`'s app with the guide pending, saving to `path`.
fn guided(mut run: Reading, path: Option<std::path::PathBuf>) -> Reading {
    run.app.saved = Saved::new(UserSettings::default(), CameraChoice::Automatic, path);
    run.app.guide = GuideState::from(Guide::Pending);
    assert!(run.app.guide.shown());
    run
}

/// A shown window on a live loop nobody reads whose detector finds one
/// face, under a style that asks for no landmarks (mosaic, with the hold
/// off); and the flag its landmarker factory sets if it is ever asked.
fn one_face_unread() -> (Reading, Arc<AtomicBool>) {
    let asked = Arc::new(AtomicBool::new(false));
    let found = Found::OneFace {
        landmarker_asked: Arc::clone(&asked),
    };
    let mosaic = styled(CoverStyle::Mosaic).pipeline(false);
    assert!(!mosaic.render.mask_hold, "the premise: no landmarks");
    let run = reading_finding(mosaic, ReaderCount::Known(0), false, found);
    (run, asked)
}

/// The product's default style (Mask, its hold on) with a face in view and
/// a landmarker that cannot be built, as with a missing model: once the
/// covered picture has said so for longer than the strip's show delay,
/// the window says masks are unavailable. Time is stepped through the
/// passes' own instants; a frame is delivered before each, so the picture
/// never stands still.
#[test]
fn the_window_shows_masks_unavailable_for_a_face_under_the_default_style() {
    let asked = Arc::new(AtomicBool::new(false));
    let found = Found::OneFace {
        landmarker_asked: Arc::clone(&asked),
    };
    let mut run = reading_finding(settings(), ReaderCount::Known(0), false, found);
    drawn_covered(&mut run);
    let unavailable = run.app.strings.label("state-strip-mask-unavailable");
    let start = Instant::now();
    let mut tree = pass_at(&run.ctx, &mut run.app, start);
    for step in 1..=5 {
        let before = run
            .app
            .keeper
            .view()
            .status
            .map_or(0, |s| s.composed_frames);
        assert!(delivered_if_open(&run), "the loop's camera closed");
        let _ = run.app.keeper.wait_for_view(
            |view| {
                view.status
                    .as_ref()
                    .is_some_and(|s| s.composed_frames > before)
            },
            100,
        );
        tree = pass_at(
            &run.ctx,
            &mut run.app,
            start + Duration::from_millis(300 * step),
        );
    }
    assert!(tree.texts().contains(&unavailable), "{:?}", tree.texts());
    assert!(asked.load(Ordering::SeqCst), "no landmarker was asked for");
}

/// [`one_face_unread`] with the guide pending and saving to `path`.
fn guided_covered(path: Option<std::path::PathBuf>) -> Reading {
    guided(one_face_unread().0, path)
}

/// Whether `tree` paints a picture of the preview: a texture other than
/// the fonts' is drawn, and the window holds the picture.
fn picture_drawn(app: &App, tree: &Tree) -> bool {
    fn paints(shape: &egui::Shape) -> bool {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().any(paints),
            egui::Shape::Rect(rect) => rect
                .brush
                .as_ref()
                .is_some_and(|brush| brush.fill_texture_id != egui::TextureId::default()),
            _ => false,
        }
    }
    app.preview.picture_policy().is_some() && tree.shapes.iter().any(|c| paints(&c.shape))
}

/// Whether `tree` reads 얼굴 가리는 중 over a drawn picture.
fn covered_and_drawn(app: &App, tree: &Tree) -> bool {
    badge_of(tree) == Some(app.strings.label("state-badge-face-covered"))
        && picture_drawn(app, tree)
}

/// Whether `tree` draws the guide's sentence over a covered picture.
fn guide_on_a_covered_picture(app: &App, tree: &Tree) -> bool {
    covered_and_drawn(app, tree) && has_guide(app, tree)
}

/// Delivers a frame to the running loop and draws a pass once a frame
/// composed after it is seen, until a pass draws a tree that meets
/// `until`; that tree. While no camera is open (a loop starting again),
/// or the loop is stopping, a pass is drawn and the keeper's turn awaited
/// instead.
fn drawn_delivering(run: &mut Reading, until: impl Fn(&App, &Tree) -> bool) -> Tree {
    use crate::keeper::Phase;
    let composed = |view: &crate::keeper::LoopView| {
        view.status
            .as_ref()
            .map_or(0, |status| status.composed_frames)
    };
    let ended =
        |view: &crate::keeper::LoopView| matches!(view.phase, Phase::Stopping | Phase::Idle);
    for _ in 0..100 {
        let view = run.app.keeper.view();
        let (before, generation) = (composed(&view), view.generation);
        if !ended(&view) && delivered_if_open(run) {
            // A loop that stops meanwhile composes nothing more, and the
            // next one counts from zero: the wait ends with that loop, the
            // pass below shows what it shows, and the next round goes on.
            let _ = run.app.keeper.wait_for_view(
                |view| composed(view) > before || view.generation != generation || ended(view),
                100,
            );
        } else {
            assert!(run.app.keeper.wait_for_turn(GUARD));
        }
        let tree = pass_of(&run.ctx, &mut run.app);
        if until(&run.app, &tree) {
            return tree;
        }
    }
    panic!("no pass drew what was waited for");
}

/// Delivers the next frame, 300 ms after the last, to the loop's camera if
/// one is open, under the slot's lock so that a loop closing meanwhile is
/// not delivered to; whether it was.
fn delivered_if_open(run: &Reading) -> bool {
    let mut slot = run.camera.lock().expect("the camera slot");
    let Some(camera) = slot.as_mut() else {
        return false;
    };
    let millis = run.clock.load(Ordering::SeqCst) + 300;
    run.clock.fetch_max(millis, Ordering::SeqCst);
    let picture = FakePicture::marker(Layout::Bgra, loop_size());
    camera.deliver(&picture.picture(), at(millis));
    true
}

/// Whether `tree` holds the guide's sentence.
fn has_guide(app: &App, tree: &Tree) -> bool {
    tree.texts().contains(&app.strings.label(GUIDE_STRIP_ID))
}

/// Drawn passes until one draws a tree that meets `until`; that tree.
fn drawn_until(run: &mut Reading, until: impl Fn(&App, &Tree) -> bool) -> Tree {
    for _ in 0..100 {
        let tree = pass_of(&run.ctx, &mut run.app);
        if until(&run.app, &tree) {
            return tree;
        }
        assert!(run.app.keeper.wait_for_turn(GUARD));
    }
    panic!("no pass drew what was waited for");
}

/// Frames delivered and passes drawn until one reads 얼굴 가리는 중 over a
/// drawn picture; that tree. Needs a [`Found::OneFace`] rig.
fn drawn_covered(run: &mut Reading) -> Tree {
    drawn_delivering(run, covered_and_drawn)
}

/// Whether the first pass that reads 얼굴 가리는 중 over a drawn picture
/// draws the guide's sentence.
fn guide_on_covered(run: &mut Reading) -> bool {
    let tree = drawn_covered(run);
    has_guide(&run.app, &tree)
}

/// The centre of the strip's close button in `tree`.
fn close_button(app: &App, tree: &Tree) -> Pos2 {
    let close = app.strings.label(STRIP_CLOSE_ID);
    bounds(tree.named(&close).expect("no close button")).center()
}

/// The keys of the settings file at `path`, each with its text value.
fn stored_keys(path: &Path) -> Vec<(String, Option<String>)> {
    let table: toml::Table = fs::read_to_string(path)
        .expect("the file")
        .parse()
        .expect("TOML");
    table
        .iter()
        .map(|(key, value)| (key.clone(), value.as_str().map(str::to_owned)))
        .collect()
}

fn only_guide_done() -> Vec<(String, Option<String>)> {
    vec![("guide".to_owned(), Some("done".to_owned()))]
}

#[test]
fn the_guide_sentence_is_drawn_on_a_covered_window_and_the_controls_stay() {
    let (run, asked) = one_face_unread();
    let mut run = guided(run, None);
    let tree = drawn_delivering(&mut run, guide_on_a_covered_picture);
    assert!(!asked.load(Ordering::SeqCst), "a landmarker was asked for");
    let close = run.app.strings.label(STRIP_CLOSE_ID);
    assert_eq!(tree.named(&close).map(Node::role), Some(Role::Button));
    let mask = tree
        .nodes
        .iter()
        .find(|node| node.role() == Role::RadioButton && node.label() == Some("Mask"));
    assert!(mask.is_some(), "the controls went");
}

/// A detector that finds no face, nobody reading, the guide pending: the
/// window shows its picture under 얼굴을 찾는 중 with the face-lost setting's
/// own sentence, and no guide.
#[test]
fn a_face_not_found_window_shows_its_own_strip_and_no_guide() {
    let mut run = guided(reading_counted(settings(), ReaderCount::Known(0)), None);
    let looking = run.app.strings.label("state-badge-looking-for-face");
    let tree = drawn_delivering(&mut run, |app, tree| {
        badge_of(tree).as_ref() == Some(&looking) && picture_drawn(app, tree)
    });
    let blurred = run.app.strings.label("state-strip-face-lost-blurred");
    assert!(tree.texts().contains(&blurred), "{:?}", tree.texts());
    assert!(!has_guide(&run.app, &tree));
}

/// The window reads 얼굴 가리는 중 over its own picture, and the tray, which
/// says what is sent to others, rests: nobody reads Garim Camera.
#[test]
fn a_shown_reader_less_covered_window_rests_in_the_tray() {
    let (mut run, asked) = one_face_unread();
    drawn_covered(&mut run);
    assert!(!asked.load(Ordering::SeqCst), "a landmarker was asked for");
    let resting = run.app.strings.label("state-badge-resting");
    assert_eq!(last(&run.record), Some((Glyph::HollowMask, resting)));
}

#[test]
fn closing_the_guide_puts_it_away_for_the_run_and_writes_nothing() {
    let scratch = Scratch::new("guide-closed");
    let path = scratch.file();
    let mut run = guided_covered(Some(path.clone()));
    let tree = drawn_delivering(&mut run, guide_on_a_covered_picture);
    let at = close_button(&run.app, &tree);
    // The pass that takes the click drew the strip before it; the next
    // draws none.
    click(&run.ctx, at, |ui| run.app.both(ui));
    let tree = pass_of(&run.ctx, &mut run.app);
    assert!(!has_guide(&run.app, &tree));
    assert!(!guide_on_covered(&mut run));
    // Hidden and shown again.
    logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(run.app.hidden);
    run.app.show_window(&run.ctx);
    assert!(!guide_on_covered(&mut run));
    // A round trip through Settings.
    run.app.set_screen(&run.ctx, Screen::Settings);
    pass_of(&run.ctx, &mut run.app);
    run.app.set_screen(&run.ctx, Screen::Main);
    assert!(!guide_on_covered(&mut run));
    // The exit's stop finishes inside the bound: no "still stopping".
    let warned = warnings_during(|| eframe::App::on_exit(&mut run.app, None));
    assert_eq!(warned, 0, "the exit warned");
    assert!(!path.exists(), "the close was written");
    // The next run on the same file shows it again: a new app, since the
    // exit stopped this one's keeper for good.
    let mut next = guided_covered(Some(path.clone()));
    next.app.guide = GuideState::from(load_guide(&path));
    drawn_delivering(&mut next, guide_on_a_covered_picture);
}

/// The app's own state keeps the close from acting under a dialog: egui
/// blocks a modal's underlay only from the pass after the one that opened
/// it. The dialog is set by hand for the pass that releases the click,
/// which runs `draw` alone so that nothing else closes it.
#[test]
fn the_guide_close_is_ignored_under_the_refused_quit_dialog() {
    let mut run = guided_covered(None);
    let tree = drawn_delivering(&mut run, guide_on_a_covered_picture);
    let at = close_button(&run.app, &tree);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let release = |run: &mut Reading, refused: bool| {
        frame(&run.ctx, vec![Event::PointerMoved(at)], |ui| {
            run.app.both(ui)
        });
        frame(&run.ctx, vec![button(true)], |ui| run.app.both(ui));
        if refused {
            run.app.refusal = Some(Refusal {
                text: String::new(),
                focus_pending: false,
            });
        }
        frame(&run.ctx, vec![button(false)], |ui| {
            run.app.draw(ui, now());
        });
        assert_eq!(run.app.refusal.is_some(), refused, "the premise");
        run.app.refusal = None;
    };
    release(&mut run, true);
    let tree = pass_of(&run.ctx, &mut run.app);
    assert!(has_guide(&run.app, &tree), "closed under the dialog");
    // The control: the same click with no dialog closes it.
    release(&mut run, false);
    let tree = pass_of(&run.ctx, &mut run.app);
    assert!(!has_guide(&run.app, &tree), "the click did not reach it");
}

#[test]
fn a_reader_seen_ends_the_guide_and_writes_only_that_key() {
    let scratch = Scratch::new("guide-done");
    let path = scratch.file();
    assert!(!path.exists());
    let mut run = guided_covered(Some(path.clone()));
    drawn_delivering(&mut run, guide_on_a_covered_picture);
    run.readers(ReaderCount::Known(1));
    // Every pass from the one whose facts read the reader carries none.
    for _ in 0..5 {
        let tree = pass_of(&run.ctx, &mut run.app);
        assert!(!has_guide(&run.app, &tree));
        assert!(run.app.keeper.wait_for_turn(GUARD));
    }
    assert!(run.app.guide.done && !run.app.guide.owed);
    assert_eq!(stored_keys(&path), only_guide_done());
    run.readers(ReaderCount::Known(0));
    assert!(!guide_on_covered(&mut run));
    // A new run from that file never shows it.
    assert_eq!(load_guide(&path), Guide::Done);
    run.app.guide = GuideState::from(load_guide(&path));
    assert!(!run.app.guide.shown());
    assert!(!guide_on_covered(&mut run));
}

#[test]
fn a_reader_seen_while_hidden_ends_the_guide() {
    let scratch = Scratch::new("guide-hidden");
    let path = scratch.file();
    let ctx = themed();
    let (mut app, count) = demanding_app();
    app.saved = Saved::new(
        UserSettings::default(),
        CameraChoice::Automatic,
        Some(path.clone()),
    );
    app.guide = GuideState::from(Guide::Pending);
    app.hidden = true;
    logic(&ctx, &mut app, Some(false), false);
    assert!(app.keeper.wait_for_turn(GUARD));
    assert!(!app.guide.done, "ended before any reader");
    *count.lock().expect("the count") = ReaderCount::Known(1);
    for _ in 0..5 {
        logic(&ctx, &mut app, Some(false), false);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(app.keeper.view().readers, ReaderCount::Known(1));
    assert!(app.guide.done);
    assert_eq!(stored_keys(&path), only_guide_done());
}

#[test]
fn a_reader_seen_on_settings_ends_the_guide() {
    let scratch = Scratch::new("guide-settings");
    let path = scratch.file();
    let ctx = themed();
    // A source that reports its count with no loop: Settings asks for none.
    let (mut app, count) = demanding_app();
    app.saved = Saved::new(
        UserSettings::default(),
        CameraChoice::Automatic,
        Some(path.clone()),
    );
    app.guide = GuideState::from(Guide::Pending);
    app.set_screen(&ctx, Screen::Settings);
    pass_of(&ctx, &mut app);
    assert!(!app.guide.done, "ended before any reader");
    *count.lock().expect("the count") = ReaderCount::Known(1);
    let seen = app
        .keeper
        .wait_for_view(|view| view.readers == ReaderCount::Known(1), 100);
    assert!(seen.is_some(), "the count was not seen");
    pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Settings);
    assert!(app.guide.done);
    assert_eq!(stored_keys(&path), only_guide_done());
}

#[test]
fn a_reader_seen_after_the_close_still_writes_done() {
    let scratch = Scratch::new("guide-closed-then-seen");
    let path = scratch.file();
    let mut run = guided_covered(Some(path.clone()));
    let tree = drawn_delivering(&mut run, guide_on_a_covered_picture);
    let at = close_button(&run.app, &tree);
    click(&run.ctx, at, |ui| run.app.both(ui));
    assert!(run.app.guide.closed && !run.app.guide.done);
    assert!(!path.exists());
    run.readers(ReaderCount::Known(1));
    pass_of(&run.ctx, &mut run.app);
    assert!(run.app.guide.done);
    assert_eq!(stored_keys(&path), only_guide_done());
}

#[test]
fn a_reader_seen_with_no_save_path_ends_the_guide_for_the_run() {
    let mut run = guided_covered(None);
    drawn_delivering(&mut run, guide_on_a_covered_picture);
    run.readers(ReaderCount::Known(1));
    pass_of(&run.ctx, &mut run.app);
    assert!(run.app.guide.done && !run.app.guide.owed);
    run.readers(ReaderCount::Known(0));
    assert!(!guide_on_covered(&mut run));
}

/// The failure here is the unreadable file: `block` puts a directory at the
/// settings path, and the guide's write refuses to replace a file it cannot
/// read (`InvalidData`) before it tries to write.
#[test]
fn after_a_failed_guide_write_ten_seconds_of_passes_make_no_attempt_and_no_log() {
    let scratch = Scratch::new("guide-failed");
    let path = scratch.file();
    let mut run = guided_covered(Some(path.clone()));
    drawn_delivering(&mut run, guide_on_a_covered_picture);
    block(&path);
    run.readers(ReaderCount::Known(1));
    let warned = warnings_during(|| {
        pass_of(&run.ctx, &mut run.app);
    });
    assert_eq!(warned, 1);
    assert!(run.app.guide.done && run.app.guide.owed);
    // Were anything tried now, it would succeed and leave a file.
    unblock(&path);
    let start = Instant::now();
    let warned = warnings_during(|| {
        for millis in (0..=10_000).step_by(100) {
            let at = start + Duration::from_millis(millis);
            logic_at(&run.ctx, &mut run.app, Some(true), at);
        }
        for _ in 0..5 {
            pass_of(&run.ctx, &mut run.app);
        }
    });
    assert_eq!(warned, 0);
    assert!(!path.exists(), "tried again");
    assert!(run.app.guide.owed);
}

/// The failure here is the unreadable file (`block`, as above); a write
/// that cannot be made is
/// `a_guide_write_that_cannot_be_made_is_tried_again_when_the_window_hides`.
#[test]
fn a_failed_guide_write_is_tried_again_when_the_window_hides() {
    let scratch = Scratch::new("guide-retried");
    let path = scratch.file();
    let mut run = guided_covered(Some(path.clone()));
    drawn_delivering(&mut run, guide_on_a_covered_picture);
    block(&path);
    run.readers(ReaderCount::Known(1));
    pass_of(&run.ctx, &mut run.app);
    assert!(run.app.guide.owed);
    unblock(&path);
    for _ in 0..5 {
        pass_of(&run.ctx, &mut run.app);
    }
    assert!(!path.exists(), "tried before the hide");
    logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(run.app.hidden);
    assert_eq!(stored_keys(&path), only_guide_done());
    assert!(!run.app.guide.owed);
    // Nothing more is owed: the file is not written again.
    fs::remove_file(&path).expect("the file");
    eframe::App::on_exit(&mut run.app, None);
    assert!(!path.exists(), "written again at exit");
}

/// Sets the mode of the scratch directory `dir`.
#[cfg(unix)]
fn set_dir_mode(dir: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(mode)).expect("the mode");
}

/// The failure here is a write that cannot be made: the file's directory
/// is read-only, so no temp file can be created there.
#[cfg(unix)]
#[test]
fn a_guide_write_that_cannot_be_made_is_tried_again_when_the_window_hides() {
    let scratch = Scratch::new("guide-read-only-dir");
    let path = scratch.file();
    let mut run = guided_covered(Some(path.clone()));
    drawn_delivering(&mut run, guide_on_a_covered_picture);
    set_dir_mode(&scratch.0, 0o555);
    run.readers(ReaderCount::Known(1));
    pass_of(&run.ctx, &mut run.app);
    let owed = run.app.guide.owed;
    set_dir_mode(&scratch.0, 0o755);
    assert!(owed, "the write was made");
    for _ in 0..5 {
        pass_of(&run.ctx, &mut run.app);
    }
    assert!(!path.exists(), "tried before the hide");
    logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(run.app.hidden);
    assert_eq!(stored_keys(&path), only_guide_done());
    assert!(!run.app.guide.owed);
    // Nothing more is owed: the file is not written again.
    fs::remove_file(&path).expect("the file");
    eframe::App::on_exit(&mut run.app, None);
    assert!(!path.exists(), "written again at exit");
}

/// A write still owed is tried at exit even when the window was never
/// hidden.
#[test]
fn a_guide_write_owed_is_tried_at_exit_without_a_hide() {
    let scratch = Scratch::new("guide-exit");
    let path = scratch.file();
    let mut run = guided_covered(Some(path.clone()));
    drawn_delivering(&mut run, guide_on_a_covered_picture);
    block(&path);
    run.readers(ReaderCount::Known(1));
    pass_of(&run.ctx, &mut run.app);
    assert!(run.app.guide.owed);
    unblock(&path);
    assert!(!run.app.hidden);
    eframe::App::on_exit(&mut run.app, None);
    assert_eq!(stored_keys(&path), only_guide_done());
    assert!(!run.app.guide.owed);
}

/// While the write keeps failing, each hide tries it again, and only the
/// first failure of the run is logged.
#[test]
fn hiding_twice_with_a_failing_guide_write_logs_once() {
    let scratch = Scratch::new("guide-hide-twice");
    let path = scratch.file();
    let mut run = guided_covered(Some(path.clone()));
    drawn_delivering(&mut run, guide_on_a_covered_picture);
    block(&path);
    run.readers(ReaderCount::Known(1));
    let warned = warnings_during(|| {
        pass_of(&run.ctx, &mut run.app);
    });
    assert_eq!(warned, 1);
    let warned = warnings_during(|| {
        logic(&run.ctx, &mut run.app, Some(true), true);
        assert!(run.app.hidden);
        run.app.show_window(&run.ctx);
        pass_of(&run.ctx, &mut run.app);
        logic(&run.ctx, &mut run.app, Some(true), true);
        assert!(run.app.hidden);
        eframe::App::on_exit(&mut run.app, None);
    });
    assert_eq!(warned, 0);
    assert!(path.is_dir(), "the file was written");
    assert!(run.app.guide.owed);
    unblock(&path);
}

#[test]
fn an_unknown_count_all_run_keeps_the_guide_and_writes_nothing() {
    let scratch = Scratch::new("guide-unknown");
    let path = scratch.file();
    let run = reading_source(settings(), ReaderCount::Unknown, false);
    let mut run = guided(run, Some(path.clone()));
    for _ in 0..10 {
        pass_of(&run.ctx, &mut run.app);
        assert!(run.app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(run.app.keeper.view().readers, ReaderCount::Unknown);
    logic(&run.ctx, &mut run.app, Some(true), true);
    assert!(run.app.hidden);
    eframe::App::on_exit(&mut run.app, None);
    assert!(run.app.guide.shown());
    assert!(!path.exists());
}

#[test]
fn ending_the_guide_sends_no_settings_to_the_keeper_and_changes_no_demand() {
    let scratch = Scratch::new("guide-keeper");
    let mut run = guided_covered(Some(scratch.file()));
    drawn_delivering(&mut run, guide_on_a_covered_picture);
    run.readers(ReaderCount::Known(1));
    let before = run.app.keeper.view();
    let wanted = run.app.wanted(Some(true));
    let starts = run.app.reader_starts_sent;
    pass_of(&run.ctx, &mut run.app);
    assert!(run.app.guide.done, "the premise");
    assert!(run.app.keeper.wait_for_turn(GUARD));
    let after = run.app.keeper.view();
    assert_eq!(after.generation, before.generation, "a new start");
    assert_eq!(after.phase, crate::keeper::Phase::Running);
    assert_eq!(run.app.wanted(Some(true)), wanted);
    assert_eq!(run.app.reader_starts_sent, starts);
    assert!(!run.app.saved.unsaved && run.app.saved.due.is_none());
}

/// Signals that report the shared count, and the session as another
/// program's until `owner` is set.
struct SessionSignals(Arc<Mutex<ReaderCount>>, Arc<AtomicBool>);

impl LoopSignals for SessionSignals {
    fn readers(&self) -> ReaderCount {
        *self.0.lock().expect("the count")
    }

    fn session(&self) -> SessionState {
        if self.1.load(Ordering::SeqCst) {
            SessionState::Owner
        } else {
            SessionState::NotOwner
        }
    }

    fn keeps_loop(&self) -> bool {
        false
    }
}

/// A [`ReadingSource`] whose loops report [`SessionSignals`].
struct Fed(ReadingSource, Arc<AtomicBool>);

impl LoopSource for Fed {
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        let mut started = self.0.start_loop(settings, false, None)?;
        let count = Arc::clone(&self.0.count);
        started.signals = Arc::new(SessionSignals(count, Arc::clone(&self.1)));
        Ok(started)
    }
}

/// The notice strip (another program feeds Garim Camera) and the guide's
/// never share a pass: the first needs a reader that may hold the picture.
/// So the close is driven over two passes, the notice's first.
#[test]
fn closing_a_notice_strip_does_not_close_the_guide() {
    let count = Arc::new(Mutex::new(ReaderCount::Unknown));
    let owner = Arc::new(AtomicBool::new(false));
    let (camera, clock) = (CameraSlot::default(), Arc::new(AtomicU64::new(0)));
    let asked = Arc::new(AtomicBool::new(false));
    let source = Box::new(Fed(
        ReadingSource {
            found: Found::OneFace {
                landmarker_asked: Arc::clone(&asked),
            },
            count: Arc::clone(&count),
            camera: Arc::clone(&camera),
            driver: DriverSlot::default(),
            clock: Arc::clone(&clock),
            keep_unknown: false,
            reopens: None,
            built: Arc::default(),
        },
        Arc::clone(&owner),
    ));
    // A style that asks for no landmarks: this test is about the strips,
    // and its rig's landmarker must never be asked for (`Found::OneFace`).
    let mosaic = styled(CoverStyle::Mosaic).pipeline(false);
    let mut app = on_guard(App::new(
        spawn(source, mosaic),
        Strings::for_system(Locale::En, System::Macos),
        english_start(),
        recording(System::Macos).0,
        None,
        unsaved(),
        false,
    ));
    let record = tray_on(&mut app);
    let run = Reading {
        app,
        count,
        camera,
        driver: DriverSlot::default(),
        clock,
        record,
        ctx: themed(),
    };
    let mut run = guided(run, None);
    let notice = run.app.strings.label("state-strip-other-feeder");
    let tree = drawn_until(&mut run, |_, tree| tree.texts().contains(&notice));
    assert!(!has_guide(&run.app, &tree), "the premise");
    let at = close_button(&run.app, &tree);
    click(&run.ctx, at, |ui| run.app.both(ui));
    let tree = pass_of(&run.ctx, &mut run.app);
    assert!(!tree.texts().contains(&notice), "the notice stayed");
    assert!(!run.app.guide.closed);
    // Nobody reads, and Garim feeds its camera again: the guide's turn, on
    // the covered picture.
    *run.count.lock().expect("the count") = ReaderCount::Known(0);
    owner.store(true, Ordering::SeqCst);
    drawn_delivering(&mut run, guide_on_a_covered_picture);
    assert!(!asked.load(Ordering::SeqCst), "a landmarker was asked for");
}

/// An app nobody told about the background model refuses its effects:
/// only [`run`] sets it from the parts.
#[test]
fn the_app_refuses_until_told_the_model_is_there() {
    assert!(!app(System::Macos).has_segmenter);
}

/// [`run`] hands the window the guide its parts carry, after `App::new`,
/// and `main` fills the parts from the settings file's key, as it does the
/// camera. Read by lines, so it holds for a checkout with either line
/// ending; both are checked.
#[test]
fn the_guide_reaches_the_window_from_the_settings_file() {
    for ending in ["\n", "\r\n"] {
        let with = |text: &str| text.replace("\r\n", "\n").replace('\n', ending);
        let file = compact_outside_tests(&with(include_str!("../app.rs")));
        let start = file.find("pubfnrun(").expect("run");
        let body = &file[start..];
        let body = &body[..body.find("Ok(Box::new(app))").expect("the app")];
        let made = body.find("letmutapp=App::new(").expect(body);
        let given = body
            .find("app.guide=GuideState::from(parts.guide);")
            .expect(body);
        assert!(made < given, "{body}");
        // The background model's check, right after the guide.
        let told = body
            .find("app.has_segmenter=parts.has_segmenter;")
            .expect(body);
        assert!(given < told, "{body}");
        let main = compact_outside_tests(&with(include_str!("../../main.rs")));
        let start = main.find("fnopen_window(").expect("open_window");
        let body = &main[start..];
        let load = concat!(
            "letguide=save_path.as_deref()",
            ".map_or(settings::Guide::Pending,settings::load_guide);"
        );
        let loaded = body.find(load).expect(body);
        let handed = body.find("save_path,guide,").expect(body);
        assert!(loaded < handed, "{body}");
    }
}

// The camera access step of the setup view, on a system without the Garim
// Camera step.

use crate::window::controls::CONTROLS_IDS;

const STEP_TITLE: &str = "setup-access-title";
const STEP_BUTTON: &str = "setup-access-button";
const SETUP_NEEDED: &str = "state-badge-setup-needed";

/// The system's camera access as a test scripts it: the status, how often
/// it was read and asked, what a request turns it into at once (a system
/// that answers inside the request, with no wake), and the wake the window
/// gave it.
#[derive(Clone)]
struct ScriptedAccess {
    status: Rc<Cell<Access>>,
    reads: Rc<Cell<u32>>,
    requests: Rc<Cell<u32>>,
    answer_at_once: Rc<Cell<Option<Access>>>,
    wake: Rc<RefCell<Option<Wake>>>,
}

impl ScriptedAccess {
    fn new(status: Access) -> ScriptedAccess {
        ScriptedAccess {
            status: Rc::new(Cell::new(status)),
            reads: Rc::default(),
            requests: Rc::default(),
            answer_at_once: Rc::default(),
            wake: Rc::default(),
        }
    }

    /// The seam the window holds.
    fn access(&self) -> CameraAccess {
        let (status, reads) = (Rc::clone(&self.status), Rc::clone(&self.reads));
        let asked = self.clone();
        let kept = Rc::clone(&self.wake);
        CameraAccess {
            status: Box::new(move || {
                reads.set(reads.get() + 1);
                status.get()
            }),
            request: Box::new(move || {
                asked.requests.set(asked.requests.get() + 1);
                if let Some(answer) = asked.answer_at_once.get() {
                    asked.status.set(answer);
                }
            }),
            set_wake: Box::new(move |wake| *kept.borrow_mut() = Some(wake)),
        }
    }

    /// The system's answer arrives: the status changes, then the wake the
    /// window gave runs, as the handle calls it.
    fn answer(&self, access: Access) {
        self.status.set(access);
        let wake = self.wake.borrow().clone();
        if let Some(wake) = wake {
            wake();
        }
    }
}

/// An app on `system` on a [`NoCamera`] source whose starts fail with
/// `kind`, its camera access `script`'s with the wake wired as `run` wires
/// it; the source's start count. Its driver setup is not applicable: it
/// models a system without the Garim Camera step, where camera access is
/// the only step.
fn stepped_with(
    system: System,
    ctx: &egui::Context,
    kind: CaptureErrorKind,
    script: &ScriptedAccess,
) -> (App, Arc<AtomicU64>) {
    let (mut app, starts) = counted_with(system, kind);
    app.access = script.access();
    app.set_access_wake(waker(ctx));
    (app, starts)
}

fn stepped(ctx: &egui::Context, script: &ScriptedAccess) -> (App, Arc<AtomicU64>) {
    stepped_with(System::Macos, ctx, CaptureErrorKind::Other, script)
}

/// Whether `tree` draws the access step (its headline).
fn shows_step(app: &App, tree: &Tree) -> bool {
    tree.texts().contains(&app.strings.label(STEP_TITLE))
}

/// Whether `tree` draws the preview block or any of the controls.
fn shows_main(app: &App, tree: &Tree) -> bool {
    let texts = tree.texts();
    tree.of_role(Role::Image).is_some()
        || CONTROLS_IDS
            .iter()
            .any(|id| texts.contains(&app.strings.label(id)))
}

/// Clicks 시작하기 (three passes, after the one that finds it).
fn press_get_started(ctx: &egui::Context, app: &mut App) {
    let at = centre_of(ctx, app, STEP_BUTTON);
    click(ctx, at, |ui| app.both(ui));
}

fn setup_needed(app: &App) -> Option<(Glyph, String)> {
    Some((Glyph::MaskWithDot, app.strings.label(SETUP_NEEDED)))
}

#[test]
fn a_pending_access_draws_the_access_step_and_neither_preview_nor_controls() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, _) = stepped(&ctx, &script);
    for _ in 0..3 {
        let tree = pass_of(&ctx, &mut app);
        assert!(shows_step(&app, &tree));
        assert!(!shows_main(&app, &tree));
        assert!(tree.texts().contains(&app.strings.label(STEP_BUTTON)));
    }
}

#[test]
fn the_access_step_asks_the_keeper_for_no_loop_and_no_start_is_made() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    for _ in 0..10 {
        pass_of(&ctx, &mut app);
        logic(&ctx, &mut app, Some(true), false);
        assert!(!app.wanted(Some(true)), "the drawn path");
        assert!(!app.wanted(None), "the logic-only path");
    }
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(app.keeper.view().start_error, None);
}

#[test]
fn pressing_get_started_asks_for_access_once_and_starts_no_loop() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    pass_of(&ctx, &mut app);
    assert_eq!(
        script.requests.get(),
        0,
        "nothing is asked before the press"
    );
    press_get_started(&ctx, &mut app);
    assert_eq!(script.requests.get(), 1);
    for _ in 0..5 {
        pass_of(&ctx, &mut app);
    }
    assert_eq!(script.requests.get(), 1);
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn the_access_step_stays_while_the_answer_is_pending() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    press_get_started(&ctx, &mut app);
    for _ in 0..10 {
        let tree = pass_of(&ctx, &mut app);
        assert!(shows_step(&app, &tree));
        logic(&ctx, &mut app, Some(true), false);
    }
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn a_grant_brings_the_main_view_and_its_start() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    press_get_started(&ctx, &mut app);
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0, "before the grant");
    script.answer(Access::Granted);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_main(&app, &tree));
    assert!(!shows_step(&app, &tree));
    assert_eq!(settle(&app, &starts, 1), 1);
    for _ in 0..5 {
        pass_of(&ctx, &mut app);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(starts.load(Ordering::SeqCst), 1, "exactly one start");
}

#[test]
fn a_refusal_brings_the_main_view_whose_start_shows_the_permission_panel() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) =
        stepped_with(System::Macos, &ctx, CaptureErrorKind::Permission, &script);
    press_get_started(&ctx, &mut app);
    script.answer(Access::Refused);
    let title = app.strings.label("state-panel-permission-title");
    let mut panel = None;
    for _ in 0..100 {
        let tree = pass_of(&ctx, &mut app);
        assert!(!shows_step(&app, &tree));
        if tree.texts().contains(&title) {
            panel = Some(tree);
            break;
        }
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    assert!(panel.is_some(), "no permission panel");
    assert_eq!(starts.load(Ordering::SeqCst), 1);
}

#[test]
fn a_granted_access_never_draws_the_step() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Granted);
    let (mut app, _) = stepped(&ctx, &script);
    for _ in 0..10 {
        let tree = pass_of(&ctx, &mut app);
        assert!(!shows_step(&app, &tree));
        assert!(shows_main(&app, &tree));
        logic(&ctx, &mut app, Some(true), false);
    }
    assert_eq!(script.reads.get(), 1, "read once, at the first pass");
}

#[test]
fn a_decided_status_is_not_read_again() {
    for decided in [Access::Granted, Access::Refused] {
        let ctx = themed();
        let script = ScriptedAccess::new(decided);
        let (mut app, _) = stepped(&ctx, &script);
        pass_of(&ctx, &mut app);
        // Changed with no answer to a request of this window's: not seen.
        script.status.set(Access::Pending);
        for _ in 0..10 {
            let tree = pass_of(&ctx, &mut app);
            assert!(!shows_step(&app, &tree), "{decided:?}");
            logic(&ctx, &mut app, Some(true), false);
        }
        assert_eq!(script.reads.get(), 1, "{decided:?}");
    }
}

#[test]
fn the_button_is_ignored_under_the_refused_quit_dialog() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, _) = stepped(&ctx, &script);
    let at = centre_of(&ctx, &mut app, STEP_BUTTON);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&ctx, vec![Event::PointerMoved(at)], |ui| app.both(ui));
    frame(&ctx, vec![button(true)], |ui| app.both(ui));
    // The tray's Quit opened it in this pass's `logic`.
    app.refusal = Some(Refusal {
        text: String::new(),
        focus_pending: true,
    });
    frame(&ctx, vec![button(false)], |ui| app.both(ui));
    assert_eq!(script.requests.get(), 0, "asked under the dialog");
}

/// A test-only route: the scripted seam turns the status back to pending
/// and wakes the window, which no product path does once access was
/// decided; it stands for a window that enters the step while a loop of
/// its own runs.
#[test]
fn entering_the_step_from_a_running_main_view_ends_the_demand_in_that_pass() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Granted);
    let (mut app, starts) = stepped(&ctx, &script);
    pass_of(&ctx, &mut app);
    assert_eq!(settle(&app, &starts, 1), 1);
    script.answer(Access::Pending);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_step(&app, &tree));
    script.answer(Access::Granted);
    // With no retry, only an end of the demand re-arms the failed start
    // (`keeper::may_start`), and the rig's lease does not lapse: the main
    // view's next pass starts again only if the step's pass ended it.
    assert!(app.keeper.wait_for_turn(GUARD));
    pass_of(&ctx, &mut app);
    assert_eq!(settle(&app, &starts, 2), 2);
}

#[test]
fn the_step_pass_tells_the_tray_setup_needed_and_the_logic_only_pass_agrees() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, _) = stepped(&ctx, &script);
    let record = tray_on(&mut app);
    // The drawn step's pass tells the tray.
    pass_of(&ctx, &mut app);
    assert_eq!(last(&record), setup_needed(&app));
    // A logic-only pass, with no drawn one before it, tells it the same.
    let (mut unseen, _) = stepped(&ctx, &script);
    let record = tray_on(&mut unseen);
    logic(&ctx, &mut unseen, Some(true), false);
    assert_eq!(record.borrow().shown.len(), 1);
    assert_eq!(last(&record), setup_needed(&unseen));
    // And the drawn pass after it hands the tray nothing new.
    pass_of(&ctx, &mut unseen);
    assert_eq!(record.borrow().shown.len(), 1, "the drawn pass differed");
}

#[test]
fn a_hidden_window_at_launch_with_pending_access_tells_the_tray_setup_needed_and_starts_nothing() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    let record = tray_on(&mut app);
    for _ in 0..5 {
        logic(&ctx, &mut app, Some(false), false);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(last(&record), setup_needed(&app));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn settings_opens_from_the_step_and_back_returns_to_it() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    let record = tray_on(&mut app);
    let at = centre_of(&ctx, &mut app, "window-settings");
    click(&ctx, at, |ui| app.both(ui));
    assert_eq!(app.screen, Screen::Settings);
    let tree = pass_of(&ctx, &mut app);
    assert!(!shows_step(&app, &tree));
    assert_eq!(last(&record), setup_needed(&app), "the tray on Settings");
    let at = centre_of(&ctx, &mut app, "window-back");
    click(&ctx, at, |ui| app.both(ui));
    assert_eq!(app.screen, Screen::Main);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_step(&app, &tree));
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn closing_the_window_on_the_step_hides_it_and_showing_draws_the_step_again() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    let record = tray_on(&mut app);
    pass_of(&ctx, &mut app);
    let sent = logic(&ctx, &mut app, Some(true), true);
    assert!(sent.contains(&ViewportCommand::Visible(false)), "{sent:?}");
    assert!(app.hidden);
    record.borrow_mut().queued.push(TrayEvent::Open);
    let tree = pass_of(&ctx, &mut app);
    assert!(!app.hidden);
    assert!(shows_step(&app, &tree));
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn the_first_tab_stop_after_the_bar_is_the_steps_button() {
    for system in SYSTEMS {
        let ctx = themed();
        let script = ScriptedAccess::new(Access::Pending);
        let (mut app, _) = stepped(&ctx, &script);
        app.system = system;
        app.strings = Strings::for_system(Locale::En, system);
        let mut expected = vec![
            app.strings.label("window-settings"),
            app.strings.label("window-help"),
        ];
        if system != System::Macos {
            expected.push(app.strings.label("window-close"));
        }
        expected.push(app.strings.label(STEP_BUTTON));
        pass_of(&ctx, &mut app);
        let focused = ctx.memory(|memory| memory.focused());
        assert_eq!(focused, None, "{system:?}: nothing takes the focus");
        let mut seen = Vec::new();
        for _ in 0..expected.len() {
            frame(&ctx, key(Key::Tab), |ui| app.both(ui));
            let tree = pass_of(&ctx, &mut app);
            let focus = tree.focus.as_ref().and_then(|node| node.label());
            seen.push(focus.unwrap_or_default().to_owned());
        }
        assert_eq!(seen, expected, "{system:?}");
    }
}

#[test]
fn the_guide_and_the_step_do_not_meet() {
    let mut run = guided_covered(None);
    drawn_delivering(&mut run, guide_on_a_covered_picture);
    let script = ScriptedAccess::new(Access::Granted);
    run.app.access = script.access();
    run.app.set_access_wake(waker(&run.ctx));
    // The test-only route back to a pending status, as above.
    script.answer(Access::Pending);
    for _ in 0..3 {
        let tree = pass_of(&run.ctx, &mut run.app);
        assert!(shows_step(&run.app, &tree));
        assert!(!has_guide(&run.app, &tree));
    }
    script.answer(Access::Granted);
    drawn_delivering(&mut run, guide_on_a_covered_picture);
}

/// [`run`] gives the window the access its parts carry, after `App::new`,
/// and wires the wake to the context's repaint; `main` takes the access
/// from the source's handle before the source moves into the parts. Read
/// by lines, so it holds for a checkout with either line ending; both are
/// checked.
#[test]
fn run_gives_the_window_its_camera_access_and_the_wake() {
    for ending in ["\n", "\r\n"] {
        let with = |text: &str| text.replace("\r\n", "\n").replace('\n', ending);
        let file = compact_outside_tests(&with(include_str!("../app.rs")));
        let start = file.find("pubfnrun(").expect("run");
        let body = &file[start..];
        let body = &body[..body.find("Ok(Box::new(app))").expect("the app")];
        let made = body.find("letmutapp=App::new(").expect(body);
        let given = body.find("app.access=parts.access;").expect(body);
        let wired = body
            .find("app.set_access_wake(waker(&cc.egui_ctx));")
            .expect(body);
        assert!(made < given && given < wired, "{body}");
        let main = compact_outside_tests(&with(include_str!("../../main.rs")));
        let start = main.find("fnopen_window(").expect("open_window");
        let body = &main[start..];
        let taken = body
            .find("access:garim_app::window::CameraAccess::of(source.access_handle()),")
            .expect(body);
        let moved = body.find("source:Box::new(source),").expect(body);
        assert!(taken < moved, "{body}");
    }
}

#[test]
fn the_wake_given_to_the_access_requests_a_repaint() {
    let ctx = themed();
    let seen = repaints(&ctx);
    let script = ScriptedAccess::new(Access::Pending);
    let (app, _) = stepped(&ctx, &script);
    let wake = script
        .wake
        .borrow()
        .clone()
        .expect("the window gave a wake");
    assert!(!app.access_woken.load(Ordering::SeqCst));
    let before = seen.lock().expect("the list").len();
    wake();
    assert!(seen.lock().expect("the list").len() > before, "no repaint");
    assert!(app.access_woken.load(Ordering::SeqCst));
}

#[test]
fn each_press_passes_on_and_reads_the_status_once() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, _) = stepped(&ctx, &script);
    press_get_started(&ctx, &mut app);
    let reads = script.reads.get();
    press_get_started(&ctx, &mut app);
    // The window passes each press on; the handle folds the second
    // (`tests/source.rs`). Each press reads the status once.
    assert_eq!(script.requests.get(), 2);
    assert_eq!(script.reads.get(), reads + 1);
}

#[test]
fn a_press_answered_at_once_leaves_the_step_on_the_same_pass_or_the_next() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    script.answer_at_once.set(Some(Access::Granted));
    let (mut app, starts) = stepped(&ctx, &script);
    press_get_started(&ctx, &mut app);
    assert!(script.wake.borrow().is_some(), "premise: a wake was given");
    let tree = pass_of(&ctx, &mut app);
    assert!(!shows_step(&app, &tree));
    assert!(shows_main(&app, &tree));
    assert_eq!(settle(&app, &starts, 1), 1);
}

#[test]
fn the_status_is_read_at_the_first_pass_on_a_wake_and_after_a_press_only() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, _) = stepped(&ctx, &script);
    let idle = |app: &mut App| {
        for _ in 0..10 {
            pass_of(&ctx, app);
            logic(&ctx, app, Some(true), false);
        }
    };
    idle(&mut app);
    assert_eq!(script.reads.get(), 1, "the first pass");
    press_get_started(&ctx, &mut app);
    idle(&mut app);
    assert_eq!(script.reads.get(), 2, "after the press");
    script.answer(Access::Refused);
    idle(&mut app);
    assert_eq!(script.reads.get(), 3, "on the wake");
}

#[test]
fn a_wake_whose_read_still_says_pending_reads_again_on_the_next_pass() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, _) = stepped(&ctx, &script);
    pass_of(&ctx, &mut app);
    assert_eq!(script.reads.get(), 1);
    // The answer's wake ran, but the status still reads pending.
    script.answer(Access::Pending);
    pass_of(&ctx, &mut app);
    pass_of(&ctx, &mut app);
    assert_eq!(script.reads.get(), 3, "read on each pass after the wake");
    // The status catches up, with no further wake.
    script.status.set(Access::Granted);
    let tree = pass_of(&ctx, &mut app);
    assert!(!shows_step(&app, &tree));
    for _ in 0..5 {
        pass_of(&ctx, &mut app);
    }
    assert_eq!(script.reads.get(), 4, "decided: not read again");
}

/// The real source and its handle: while access is pending, Settings,
/// opened from the step, lists no camera (`LoopSource::cameras` lists only
/// while the status reads granted), and nothing is asked.
#[test]
fn the_settings_screen_from_the_access_step_lists_no_cameras() {
    let ctx = themed();
    let (mut app, script, _) = on_the_real_handle(&ctx);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_step(&app, &tree));
    let tree = settings_listed(&ctx, &mut app);
    assert!(app.cameras.list.is_none());
    assert!(!tree.texts().contains(&app.strings.label("settings-camera")));
    assert_eq!(script.requests(), 0);
}

/// A source that counts the starts of the one it wraps and passes every
/// call on.
struct CountedStarts<S> {
    inner: S,
    starts: Arc<AtomicU64>,
}

impl<S: LoopSource> LoopSource for CountedStarts<S> {
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        self.inner.start(settings)
    }

    fn attach(&mut self, retry: crate::keeper::RetryHandle) {
        self.inner.attach(retry);
    }

    fn access(&self) -> Option<Access> {
        self.inner.access()
    }

    fn readers(&self) -> Option<ReaderCount> {
        self.inner.readers()
    }

    fn set_camera(&mut self, camera: &CameraChoice) {
        self.inner.set_camera(camera);
    }

    fn cameras(&self) -> Option<crate::keeper::Listing> {
        self.inner.cameras()
    }
}

/// An app on the real source over the fake camera system, whose access
/// is pending, with `CameraAccess::of` the source's handle and the wake
/// wired as `run` wires it; the fake's access script and the start count.
/// Every start fails at the detector (none is given), before any camera is
/// asked for.
fn on_the_real_handle(
    ctx: &egui::Context,
) -> (App, garim_capture::fake::FakeAccess, Arc<AtomicU64>) {
    let capture = garim_capture::fake::FakeCapture::new();
    let script = capture.access();
    script.set(Access::Pending);
    let make: fn(FrameSize) -> Result<garim_vcam::fake::FakeCamera, StageError> =
        |size| garim_vcam::fake::FakeCamera::new(size).map_err(|_| FATAL);
    let source = crate::source::Source::from_parts(capture, Err(FATAL), Err(FATAL), make);
    let access = CameraAccess::of(source.access_handle());
    let starts = Arc::new(AtomicU64::new(0));
    let counted = CountedStarts {
        inner: source,
        starts: Arc::clone(&starts),
    };
    let keeper = spawn(Box::new(counted), settings());
    let mut app = on_guard(App::new(
        keeper,
        Strings::for_system(Locale::En, System::Macos),
        english_start(),
        recording(System::Macos).0,
        None,
        unsaved(),
        false,
    ));
    app.access = access;
    app.set_access_wake(waker(ctx));
    (app, script, starts)
}

/// Through the real handle: the press asks the fake camera system once,
/// and its answer reaches the window by the handle's own wake.
#[test]
fn a_grant_through_the_real_handle_leaves_the_step_and_starts_once() {
    let ctx = themed();
    let (mut app, script, starts) = on_the_real_handle(&ctx);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_step(&app, &tree));
    press_get_started(&ctx, &mut app);
    assert_eq!(script.requests(), 1);
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0, "before the answer");
    script.answer(true);
    let tree = pass_of(&ctx, &mut app);
    assert!(
        !shows_step(&app, &tree),
        "the answer did not reach the window"
    );
    assert!(shows_main(&app, &tree));
    assert_eq!(settle(&app, &starts, 1), 1);
    for _ in 0..5 {
        pass_of(&ctx, &mut app);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(starts.load(Ordering::SeqCst), 1, "exactly one start");
}

#[test]
fn a_grant_while_the_window_is_hidden_starts_nothing_until_it_is_shown() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    let record = tray_on(&mut app);
    pass_of(&ctx, &mut app);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    script.answer(Access::Granted);
    for _ in 0..3 {
        logic(&ctx, &mut app, Some(false), false);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(starts.load(Ordering::SeqCst), 0, "a hidden window started");
    assert_ne!(
        last(&record),
        setup_needed(&app),
        "the tray still says setup"
    );
    record.borrow_mut().queued.push(TrayEvent::Open);
    let tree = pass_of(&ctx, &mut app);
    assert!(!app.hidden);
    assert!(shows_main(&app, &tree));
    assert!(!shows_step(&app, &tree));
    assert_eq!(settle(&app, &starts, 1), 1);
    for _ in 0..5 {
        pass_of(&ctx, &mut app);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(starts.load(Ordering::SeqCst), 1, "exactly one start");
}

#[test]
fn a_grant_while_on_settings_brings_the_main_view_on_back() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    let at = centre_of(&ctx, &mut app, "window-settings");
    click(&ctx, at, |ui| app.both(ui));
    assert_eq!(app.screen, Screen::Settings);
    script.answer(Access::Granted);
    for _ in 0..3 {
        pass_of(&ctx, &mut app);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(starts.load(Ordering::SeqCst), 0, "Settings started a loop");
    let at = centre_of(&ctx, &mut app, "window-back");
    click(&ctx, at, |ui| app.both(ui));
    assert_eq!(app.screen, Screen::Main);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_main(&app, &tree));
    assert!(!shows_step(&app, &tree));
    assert_eq!(settle(&app, &starts, 1), 1);
    for _ in 0..5 {
        pass_of(&ctx, &mut app);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(starts.load(Ordering::SeqCst), 1, "exactly one start");
}

// The Garim Camera step of the setup view, behind the driver's setup.

use garim_vcam::fake::{FakeDriverSetup, driver_setup as fake_driver_setup};
use garim_vcam::{DriverSetup, SetupFailure};

const CHECKING: &str = "setup-checking";
const INSTALL_TITLE: &str = "setup-install-title";
const SWITCH_ON_TITLE: &str = "setup-switch-on-title";
const RESTART_GARIM_TITLE: &str = "setup-restart-garim-title";
const OPEN_SETTINGS: &str = "setup-open-settings";
const TRY_AGAIN: &str = "setup-try-again";
const QUIT_GARIM: &str = "setup-quit";
const RESTART_BUTTON: &str = "setup-restart";
const UNLISTED: Option<bool> = Some(false);
const LISTED: Option<bool> = Some(true);

/// Gives `app` the fake driver setup, its launch step ended, answering
/// `state` and `listed`, wired as `run` wires it; the fake's control.
fn driver_on(
    ctx: &egui::Context,
    app: &mut App,
    state: DriverSetup,
    listed: Option<bool>,
) -> FakeDriverSetup {
    let (handle, control) = fake_driver_setup();
    control.end_step();
    control.set(state, listed);
    app.driver = DriverSetupSeam::of(handle);
    (app.driver.set_wake)(Arc::from(waker(ctx)));
    control
}

/// An app on a [`NoCamera`] source, camera access granted, the driver as
/// [`driver_on`] gives it; the control and the source's start count.
fn driven(
    ctx: &egui::Context,
    state: DriverSetup,
    listed: Option<bool>,
) -> (App, FakeDriverSetup, Arc<AtomicU64>) {
    let (mut app, starts) = counted(System::Macos);
    let control = driver_on(ctx, &mut app, state, listed);
    (app, control, starts)
}

/// Whether `tree` holds the string of `id`.
fn shows_id(app: &App, tree: &Tree, id: &str) -> bool {
    tree.texts().contains(&app.strings.label(id))
}

/// `count` drawn passes, each followed by the keeper's turn.
fn passes(ctx: &egui::Context, app: &mut App, count: usize) -> Tree {
    let mut tree = pass_of(ctx, app);
    for _ in 1..count {
        assert!(app.keeper.wait_for_turn(GUARD));
        tree = pass_of(ctx, app);
    }
    assert!(app.keeper.wait_for_turn(GUARD));
    tree
}

/// One drawn pass of a shown window whose focus the system reports as
/// `focused`.
fn focused_pass(ctx: &egui::Context, app: &mut App, focused: Option<bool>) {
    let input = input_focused(Some(true), false, focused, Vec::new());
    let mut output = ctx.run_ui(input, |ui| app.both(ui));
    output.textures_delta.clear();
}

/// One logic-only pass of a shown window whose focus the system reports
/// as `focused`.
fn focused_logic(ctx: &egui::Context, app: &mut App, focused: Option<bool>) {
    let input = input_focused(Some(true), false, focused, Vec::new());
    let _ = ctx.run_logic(&input, |ctx| app.on_logic(ctx, Instant::now()));
}

#[test]
fn granted_access_with_an_unlisted_camera_goes_to_the_garim_camera_step_without_a_start() {
    let ctx = themed();
    let (mut app, _, starts) = driven(&ctx, DriverSetup::NotRequested, UNLISTED);
    for _ in 0..5 {
        let tree = passes(&ctx, &mut app, 1);
        assert!(shows_id(&app, &tree, INSTALL_TITLE));
        assert!(shows_id(&app, &tree, "setup-progress-1"));
        assert!(!shows_main(&app, &tree));
        assert!(!app.wanted(Some(true)));
    }
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn the_checking_frame_wants_no_loop() {
    let ctx = themed();
    let (mut app, _, starts) = driven(&ctx, DriverSetup::Unknown, None);
    for _ in 0..5 {
        let tree = passes(&ctx, &mut app, 1);
        assert!(shows_id(&app, &tree, CHECKING));
        assert!(!shows_main(&app, &tree));
        assert!(tree.of_role(Role::Button).is_none_or(|button| {
            button.label() != Some(app.strings.label(OPEN_SETTINGS).as_str())
        }));
        logic(&ctx, &mut app, Some(true), false);
        assert!(!app.wanted(Some(true)), "the drawn path");
        assert!(!app.wanted(None), "the logic-only path");
    }
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

/// On a loop nobody reads, which only the window's demand keeps: the
/// unlisting neither ends that demand nor starts the loop again.
#[test]
fn a_transient_unlisting_after_the_camera_was_listed_keeps_the_main_view() {
    let mut run = reading_counted(settings(), ReaderCount::Known(0));
    let control = driver_on(&run.ctx, &mut run.app, DriverSetup::Approved, LISTED);
    let tree = pass_of(&run.ctx, &mut run.app);
    assert!(shows_main(&run.app, &tree));
    assert!(run.app.keeper.wait_for_turn(GUARD));
    let before = run.app.keeper.view();
    assert_eq!(before.phase, crate::keeper::Phase::Running, "the premise");
    control.set(DriverSetup::Unknown, UNLISTED);
    for _ in 0..5 {
        let tree = passes(&run.ctx, &mut run.app, 1);
        assert!(shows_main(&run.app, &tree));
        assert!(!shows_id(&run.app, &tree, CHECKING));
    }
    let after = run.app.keeper.view();
    assert_eq!(after.generation, before.generation, "started again");
    assert_eq!(after.phase, crate::keeper::Phase::Running, "stopped");
}

/// One drawn pass of `app` at `at`.
fn pass_at(ctx: &egui::Context, app: &mut App, at: Instant) -> Tree {
    frame(ctx, Vec::new(), |ui| app.both_at(ui, at))
}

/// Clicks the setup view's button named by `id`.
fn press_step(ctx: &egui::Context, app: &mut App, id: &str) {
    let at = centre_of(ctx, app, id);
    click(ctx, at, |ui| app.both(ui));
}

#[test]
fn the_install_button_requests_once_and_opens_settings_when_approval_is_awaited() {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, DriverSetup::NotRequested, UNLISTED);
    let asked = opener_on(&mut app);
    let pressed = Instant::now();
    press_step(&ctx, &mut app, OPEN_SETTINGS);
    assert_eq!(control.requests(), 1);
    assert!(
        asked.borrow().is_empty(),
        "opened before approval was awaited"
    );
    passes(&ctx, &mut app, 3);
    assert_eq!(control.requests(), 1, "asked again");
    // The answer arrives within the limit.
    control.set(DriverSetup::AwaitingApproval, UNLISTED);
    let tree = pass_at(&ctx, &mut app, pressed + Duration::from_secs(2));
    assert!(shows_id(&app, &tree, SWITCH_ON_TITLE));
    assert_eq!(*asked.borrow(), [Address::CameraExtensionSettings]);
    passes(&ctx, &mut app, 3);
    assert_eq!(asked.borrow().len(), 1, "opened more than once");
    assert_eq!(control.requests(), 1);
}

#[test]
fn a_request_that_fails_at_once_opens_nothing() {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, DriverSetup::NotRequested, UNLISTED);
    let asked = opener_on(&mut app);
    let pressed = Instant::now();
    press_step(&ctx, &mut app, OPEN_SETTINGS);
    control.set(DriverSetup::Failed(SetupFailure::Other), UNLISTED);
    let tree = passes(&ctx, &mut app, 3);
    assert!(shows_id(&app, &tree, "setup-failed-title"));
    assert!(asked.borrow().is_empty());
    // Approval awaited past the limit is not this click's answer.
    let past = pressed + OPEN_AFTER_REQUEST_LIMIT + Duration::from_secs(1);
    pass_at(&ctx, &mut app, past);
    control.set(DriverSetup::AwaitingApproval, UNLISTED);
    pass_at(&ctx, &mut app, past + Duration::from_secs(1));
    let tree = passes(&ctx, &mut app, 3);
    assert!(shows_id(&app, &tree, SWITCH_ON_TITLE));
    assert!(asked.borrow().is_empty(), "opened past the limit");
}

#[test]
fn a_failed_request_then_a_later_awaiting_approval_opens_nothing() {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, DriverSetup::NotRequested, UNLISTED);
    let asked = opener_on(&mut app);
    let pressed = Instant::now();
    press_step(&ctx, &mut app, OPEN_SETTINGS);
    control.set(DriverSetup::Failed(SetupFailure::Other), UNLISTED);
    passes(&ctx, &mut app, 3);
    pass_at(&ctx, &mut app, pressed + Duration::from_secs(60));
    control.set(DriverSetup::AwaitingApproval, UNLISTED);
    let tree = passes(&ctx, &mut app, 3);
    assert!(shows_id(&app, &tree, SWITCH_ON_TITLE));
    assert!(asked.borrow().is_empty());
}

#[test]
fn entering_settings_forgets_the_open() {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, DriverSetup::NotRequested, UNLISTED);
    let asked = opener_on(&mut app);
    press_step(&ctx, &mut app, OPEN_SETTINGS);
    press(&ctx, &mut app, "window-settings");
    assert_eq!(app.screen, Screen::Settings);
    control.set(DriverSetup::AwaitingApproval, UNLISTED);
    passes(&ctx, &mut app, 2);
    press(&ctx, &mut app, "window-back");
    assert_eq!(app.screen, Screen::Main);
    let tree = passes(&ctx, &mut app, 3);
    assert!(shows_id(&app, &tree, SWITCH_ON_TITLE));
    assert!(asked.borrow().is_empty());
}

#[test]
fn the_switch_on_button_opens_the_settings_address() {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, DriverSetup::AwaitingApproval, UNLISTED);
    let asked = opener_on(&mut app);
    passes(&ctx, &mut app, 2);
    assert!(asked.borrow().is_empty(), "opened unasked");
    press_step(&ctx, &mut app, OPEN_SETTINGS);
    assert_eq!(*asked.borrow(), [Address::CameraExtensionSettings]);
    assert_eq!(control.requests(), 0);
    passes(&ctx, &mut app, 3);
    assert_eq!(asked.borrow().len(), 1);
}

#[test]
fn the_failed_button_requests_again_and_opens_settings_when_approval_is_awaited() {
    let ctx = themed();
    let failed = DriverSetup::Failed(SetupFailure::InvalidBundle);
    let (mut app, control, _) = driven(&ctx, failed, UNLISTED);
    let asked = opener_on(&mut app);
    press_step(&ctx, &mut app, TRY_AGAIN);
    assert_eq!(control.requests(), 1);
    control.set(DriverSetup::AwaitingApproval, UNLISTED);
    passes(&ctx, &mut app, 3);
    assert_eq!(*asked.borrow(), [Address::CameraExtensionSettings]);
}

/// Screen 3's button restarts Garim (the restart's tests); the move
/// screen's quits.
#[test]
fn the_quit_button_in_the_garim_camera_step_quits_with_no_reader_known() {
    let screens = [(
        DriverSetup::Failed(SetupFailure::NotInstalledBundle),
        "setup-move-title",
    )];
    for (state, title) in screens {
        let ctx = themed();
        let (mut app, control, _) = driven(&ctx, state, UNLISTED);
        let tree = pass_of(&ctx, &mut app);
        assert!(shows_id(&app, &tree, title), "{state:?}");
        assert!(!app.quitting, "{state:?}");
        press_step(&ctx, &mut app, QUIT_GARIM);
        assert!(app.quitting, "{state:?}");
        assert!(app.refusal.is_none(), "{state:?}");
        assert_eq!(control.requests(), 0, "{state:?}");
    }
}

#[test]
fn refresh_is_called_on_showing_and_on_regained_focus_only() {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, DriverSetup::NotRequested, UNLISTED);
    focused_pass(&ctx, &mut app, Some(true));
    assert_eq!(control.refreshes(), 1, "on showing");
    focused_pass(&ctx, &mut app, Some(true));
    focused_pass(&ctx, &mut app, Some(true));
    assert_eq!(control.refreshes(), 1, "kept focus");
    focused_logic(&ctx, &mut app, Some(false));
    assert_eq!(control.refreshes(), 1, "a logic-only pass");
    focused_pass(&ctx, &mut app, Some(true));
    assert_eq!(control.refreshes(), 2, "regained focus");
    focused_pass(&ctx, &mut app, Some(true));
    assert_eq!(control.refreshes(), 2);
    // Checking after the Garim Camera step is the same kind: no refresh.
    control.set(DriverSetup::Unknown, UNLISTED);
    focused_pass(&ctx, &mut app, Some(true));
    assert_eq!(control.refreshes(), 2, "the Garim Camera step to checking");
    // The main view never refreshes, whatever the focus does.
    control.set(DriverSetup::Approved, LISTED);
    for focused in [Some(false), Some(true), None, Some(true)] {
        focused_pass(&ctx, &mut app, focused);
    }
    assert_eq!(control.refreshes(), 2, "the main view");
}

/// A focus lost and regained between two drawn passes, both seen only by
/// logic-only passes, still counts at the next drawn pass.
#[test]
fn a_focus_regained_on_a_logic_only_pass_refreshes_at_the_next_drawn_one() {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, DriverSetup::NotRequested, UNLISTED);
    focused_pass(&ctx, &mut app, Some(true));
    let shown = control.refreshes();
    assert_eq!(shown, 1, "on showing");
    focused_logic(&ctx, &mut app, Some(false));
    focused_logic(&ctx, &mut app, Some(true));
    assert_eq!(control.refreshes(), shown, "a logic-only pass refreshed");
    focused_pass(&ctx, &mut app, Some(true));
    assert_eq!(control.refreshes(), shown + 1, "the regained focus");
    focused_pass(&ctx, &mut app, Some(true));
    assert_eq!(control.refreshes(), shown + 1);
}

#[test]
fn a_hidden_window_never_refreshes() {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, DriverSetup::NotRequested, UNLISTED);
    tray_on(&mut app);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    for focused in [Some(false), Some(true), None, Some(true)] {
        focused_logic(&ctx, &mut app, focused);
        focused_pass(&ctx, &mut app, focused);
    }
    assert_eq!(control.refreshes(), 0);
}

#[test]
fn a_listed_camera_brings_the_main_view_and_exactly_one_start() {
    let ctx = themed();
    let (mut app, control, starts) = driven(&ctx, DriverSetup::NotRequested, UNLISTED);
    passes(&ctx, &mut app, 3);
    control.set(DriverSetup::AwaitingApproval, UNLISTED);
    passes(&ctx, &mut app, 3);
    control.set(DriverSetup::Unknown, UNLISTED);
    passes(&ctx, &mut app, 3);
    assert_eq!(
        starts.load(Ordering::SeqCst),
        0,
        "before the camera is listed"
    );
    control.set(DriverSetup::Approved, LISTED);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_main(&app, &tree));
    assert_eq!(settle(&app, &starts, 1), 1);
    passes(&ctx, &mut app, 5);
    assert_eq!(starts.load(Ordering::SeqCst), 1, "exactly one start");
}

#[test]
fn approval_while_unlisted_keeps_a_step_and_starts_no_loop() {
    let ctx = themed();
    let (mut app, control, starts) = driven(&ctx, DriverSetup::AwaitingApproval, UNLISTED);
    passes(&ctx, &mut app, 2);
    control.set(DriverSetup::Unknown, UNLISTED);
    for _ in 0..5 {
        let tree = passes(&ctx, &mut app, 1);
        assert!(shows_id(&app, &tree, CHECKING));
        logic(&ctx, &mut app, Some(true), false);
        assert!(!app.wanted(Some(true)));
    }
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    control.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    let tree = passes(&ctx, &mut app, 3);
    assert!(shows_id(&app, &tree, RESTART_GARIM_TITLE));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn a_reader_known_during_the_garim_camera_step_still_starts_a_loop() {
    let ctx = themed();
    let (mut app, count) = demanding_app();
    tray_on(&mut app);
    driver_on(&ctx, &mut app, DriverSetup::NotRequested, UNLISTED);
    assert!(a_reader_started_a_loop(&ctx, &mut app, &count));
    assert!(app.setup().is_some(), "the step is still shown");
}

/// A test-only route: the fake turns the camera unlisted with a step to
/// take after it was listed, which stands for a window that enters the
/// Garim Camera step while a loop of its own runs.
#[test]
fn entering_the_garim_camera_step_from_a_running_main_view_ends_the_demand_in_that_pass() {
    let ctx = themed();
    let (mut app, control, starts) = driven(&ctx, DriverSetup::Approved, LISTED);
    pass_of(&ctx, &mut app);
    assert_eq!(settle(&app, &starts, 1), 1);
    control.set(DriverSetup::NotRequested, UNLISTED);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_id(&app, &tree, INSTALL_TITLE));
    control.set(DriverSetup::Approved, LISTED);
    // Only an end of the demand re-arms the failed start, as in the
    // access step's test of the same kind
    // (`entering_the_step_from_a_running_main_view_ends_the_demand_in_that_pass`).
    assert!(app.keeper.wait_for_turn(GUARD));
    pass_of(&ctx, &mut app);
    assert_eq!(settle(&app, &starts, 2), 2);
}

#[test]
fn the_buttons_are_ignored_under_the_refused_quit_dialog() {
    let screens = [
        (DriverSetup::NotRequested, OPEN_SETTINGS),
        (DriverSetup::AwaitingApproval, OPEN_SETTINGS),
        (DriverSetup::Failed(SetupFailure::Other), TRY_AGAIN),
        (DriverSetup::ApprovedNotVisible, RESTART_BUTTON),
    ];
    for (state, id) in screens {
        let ctx = themed();
        let (mut app, control, _) = driven(&ctx, state, UNLISTED);
        let asked = opener_on(&mut app);
        let at = centre_of(&ctx, &mut app, id);
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, vec![Event::PointerMoved(at)], |ui| app.both(ui));
        frame(&ctx, vec![button(true)], |ui| app.both(ui));
        app.refusal = Some(Refusal {
            text: String::new(),
            focus_pending: true,
        });
        frame(&ctx, vec![button(false)], |ui| app.both(ui));
        assert_eq!(control.requests(), 0, "{state:?}");
        assert!(asked.borrow().is_empty(), "{state:?}");
        assert!(!app.quitting, "{state:?}");
        assert_eq!(app.attempt, Attempt::None, "{state:?}");
    }
}

/// The first install, both seams scripted: Garim Camera first, camera
/// access second, and no start before the main view.
#[test]
fn the_extension_step_then_the_access_step_then_the_main_view() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    let control = driver_on(&ctx, &mut app, DriverSetup::NotRequested, UNLISTED);
    let asked = opener_on(&mut app);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_id(&app, &tree, INSTALL_TITLE));
    assert!(shows_id(&app, &tree, "setup-progress-1"));
    assert!(!shows_step(&app, &tree));
    press_step(&ctx, &mut app, OPEN_SETTINGS);
    assert_eq!(control.requests(), 1);
    control.set(DriverSetup::AwaitingApproval, UNLISTED);
    let tree = passes(&ctx, &mut app, 2);
    assert!(shows_id(&app, &tree, SWITCH_ON_TITLE));
    assert_eq!(*asked.borrow(), [Address::CameraExtensionSettings]);
    control.set(DriverSetup::Unknown, UNLISTED);
    let tree = passes(&ctx, &mut app, 3);
    assert!(shows_id(&app, &tree, CHECKING));
    assert_eq!(script.requests.get(), 0, "access asked before Garim Camera");
    control.set(DriverSetup::Approved, LISTED);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_step(&app, &tree));
    assert!(shows_id(&app, &tree, "setup-progress-2"));
    assert_eq!(starts.load(Ordering::SeqCst), 0, "before the main view");
    press_get_started(&ctx, &mut app);
    assert_eq!(script.requests.get(), 1);
    script.answer(Access::Granted);
    let tree = passes(&ctx, &mut app, 2);
    assert!(shows_main(&app, &tree));
    assert_eq!(settle(&app, &starts, 1), 1);
    passes(&ctx, &mut app, 5);
    assert_eq!(starts.load(Ordering::SeqCst), 1, "exactly one start");
}

/// Garim Camera's step is reached while camera access has not been asked:
/// nothing on the way waits for it. In the product the keeper asks the
/// source for readers on every turn, whatever the access; the gate makes
/// the source once the driver says the camera system may be made; making
/// it creates
/// the reader watch, whose first look runs by itself and sets "listed";
/// nothing on that path waits for camera access. Here the fake driver's
/// facts change with no input to the window, and its wake asks for the
/// pass that draws the step.
#[test]
fn the_extension_step_is_reached_with_access_not_asked() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    let control = driver_on(&ctx, &mut app, DriverSetup::Unknown, None);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_id(&app, &tree, CHECKING));
    assert!(!shows_step(&app, &tree));
    let seen = repaints(&ctx);
    control.set(DriverSetup::NotRequested, UNLISTED);
    assert!(asked(&seen, Duration::ZERO), "no repaint asked for");
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_id(&app, &tree, INSTALL_TITLE));
    assert!(shows_id(&app, &tree, "setup-progress-1"));
    assert!(!app.wanted(Some(true)));
    control.set(DriverSetup::Approved, LISTED);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_step(&app, &tree));
    assert!(shows_id(&app, &tree, "setup-progress-2"));
    assert_eq!(script.requests.get(), 0);
    press_get_started(&ctx, &mut app);
    assert_eq!(script.requests.get(), 1);
    assert_eq!(starts.load(Ordering::SeqCst), 0, "before the main view");
    script.answer(Access::Granted);
    let tree = passes(&ctx, &mut app, 2);
    assert!(shows_main(&app, &tree));
    assert_eq!(settle(&app, &starts, 1), 1);
}

/// A refused access does not hide the Garim Camera step: it is drawn as
/// step 1, the permission panel waits for the main view after it, and no
/// loop is asked for meanwhile.
#[test]
fn a_refused_access_draws_the_garim_camera_step_and_asks_for_no_loop() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Refused);
    let (mut app, starts) =
        stepped_with(System::Macos, &ctx, CaptureErrorKind::Permission, &script);
    driver_on(&ctx, &mut app, DriverSetup::NotRequested, UNLISTED);
    let panel = app.strings.label("state-panel-permission-title");
    for _ in 0..5 {
        let tree = passes(&ctx, &mut app, 1);
        assert!(shows_id(&app, &tree, INSTALL_TITLE));
        assert!(shows_id(&app, &tree, "setup-progress-1"));
        assert!(!tree.texts().contains(&panel), "the permission panel");
        assert!(!app.wanted(Some(true)));
    }
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

/// Access pending and Garim Camera never looked for: once the wait runs
/// out, the access step is drawn, without progress (step 1 was never seen
/// done), and nothing is started.
#[test]
fn a_pending_access_whose_wait_runs_out_draws_the_access_step_without_progress() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    driver_on(&ctx, &mut app, DriverSetup::Unknown, None);
    let begun = Instant::now();
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_id(&app, &tree, CHECKING));
    logic_at(
        &ctx,
        &mut app,
        Some(true),
        begun + UNSETTLED_LIMIT + Duration::from_secs(1),
    );
    for _ in 0..3 {
        let tree = passes(&ctx, &mut app, 1);
        assert!(shows_step(&app, &tree));
        assert!(!shows_id(&app, &tree, "setup-progress-1"));
        assert!(!shows_id(&app, &tree, "setup-progress-2"));
        assert!(!app.wanted(Some(true)));
    }
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

/// [`run`] gives the window the driver setup its parts carry, after
/// `App::new`, with a wake that only asks for a repaint; `main` takes it
/// from the gate before the source moves into the parts. Read by lines,
/// so it holds for a checkout with either line ending; both are checked.
#[test]
fn run_gives_the_window_its_driver_setup_and_the_wake() {
    for ending in ["\n", "\r\n"] {
        let with = |text: &str| text.replace("\r\n", "\n").replace('\n', ending);
        let file = compact_outside_tests(&with(include_str!("../app.rs")));
        let start = file.find("pubfnrun(").expect("run");
        let body = &file[start..];
        let body = &body[..body.find("Ok(Box::new(app))").expect("the app")];
        let made = body.find("letmutapp=App::new(").expect(body);
        let given = body.find("app.driver=parts.driver;").expect(body);
        let wired = body
            .find("(app.driver.set_wake)(Arc::from(waker(&cc.egui_ctx)));")
            .expect(body);
        assert!(made < given && given < wired, "{body}");
        let main = compact_outside_tests(&with(include_str!("../../main.rs")));
        let start = main.find("fnopen_window(").expect("open_window");
        let body = &main[start..];
        let taken = body
            .find("driver:garim_app::window::DriverSetupSeam::of(source.driver_setup()),")
            .expect(body);
        let moved = body.find("source:Box::new(source),").expect(body);
        assert!(taken < moved, "{body}");
    }
}

#[test]
fn a_camera_never_listed_leaves_checking_after_its_bound_and_shows_the_start_error() {
    let ctx = themed();
    let (mut app, starts) = counted(System::Macos);
    let (handle, control) = fake_driver_setup();
    control.set_may_open(false);
    app.driver = DriverSetupSeam::of(handle);
    // While the camera system may not open the clock does not run.
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_id(&app, &tree, CHECKING));
    logic_at(&ctx, &mut app, Some(true), later());
    let tree = pass_of(&ctx, &mut app);
    assert!(
        shows_id(&app, &tree, CHECKING),
        "the clock ran under a held gate"
    );
    control.set_may_open(true);
    let begun = Instant::now();
    pass_of(&ctx, &mut app);
    logic_at(&ctx, &mut app, Some(true), begun + Duration::from_secs(29));
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_id(&app, &tree, CHECKING), "left before the bound");
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    logic_at(
        &ctx,
        &mut app,
        Some(true),
        begun + UNSETTLED_LIMIT + Duration::from_secs(1),
    );
    let tree = pass_of(&ctx, &mut app);
    assert!(!shows_id(&app, &tree, CHECKING));
    assert!(shows_main(&app, &tree));
    assert_eq!(settle(&app, &starts, 1), 1);
    let tree = pass_of(&ctx, &mut app);
    assert!(app.keeper.view().start_error.is_some());
    assert_ne!(
        badge_of(&tree),
        Some(app.strings.label("state-badge-preparing")),
        "the start's error is shown"
    );
}

#[test]
fn a_settle_after_the_limit_restarts_the_clock() {
    let ctx = themed();
    let (mut app, control, starts) = driven(&ctx, DriverSetup::Unknown, None);
    let begun = Instant::now();
    pass_of(&ctx, &mut app);
    let tree = pass_at(&ctx, &mut app, begun + Duration::from_secs(31));
    assert!(shows_main(&app, &tree), "past the limit");
    control.set(DriverSetup::AwaitingApproval, UNLISTED);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_id(&app, &tree, SWITCH_ON_TITLE));
    assert!(app.keeper.wait_for_turn(GUARD));
    let before = starts.load(Ordering::SeqCst);
    // Settled, then unsettled again right after a step: the clock starts
    // anew, so the checking frame holds the loop back.
    control.set(DriverSetup::Unknown, UNLISTED);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_id(&app, &tree, CHECKING));
    assert!(!app.wanted(Some(true)));
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), before, "a new start");
}

/// Signals that report Garim Camera absent, and otherwise `inner`'s.
struct AbsentSignals(Arc<dyn LoopSignals>);

impl LoopSignals for AbsentSignals {
    fn readers(&self) -> ReaderCount {
        self.0.readers()
    }

    fn session(&self) -> SessionState {
        SessionState::DriverAbsent
    }

    fn keeps_loop(&self) -> bool {
        self.0.keeps_loop()
    }
}

/// A [`ReadingSource`] whose loops report Garim Camera absent.
struct Absent(ReadingSource);

impl LoopSource for Absent {
    fn start(&mut self, settings: pipeline::Settings) -> Result<Started, StageError> {
        let mut started = self.0.start_loop(settings, false, None)?;
        started.signals = Arc::new(AbsentSignals(Arc::clone(&started.signals)));
        Ok(started)
    }
}

/// A shown window with a tray on a live loop, one face covered, read by one
/// application, whose session says Garim Camera is absent, with the driver
/// unsettled after its first look (`Unknown`, not listed) and the guide
/// pending; the fake's control.
fn absent_and_unsettled() -> (Reading, FakeDriverSetup) {
    let found = Found::OneFace {
        landmarker_asked: Arc::new(AtomicBool::new(false)),
    };
    let mosaic = styled(CoverStyle::Mosaic).pipeline(false);
    let absent: fn(ReadingSource) -> Box<dyn LoopSource> = |source| Box::new(Absent(source));
    let run = reading_wrapped(mosaic, (ReaderCount::Known(1), false, found), absent);
    let mut run = guided(run, None);
    let control = driver_on(&run.ctx, &mut run.app, DriverSetup::Unknown, UNLISTED);
    (run, control)
}

#[test]
fn an_unsettled_state_that_never_settles_shows_the_missing_row_after_the_bound() {
    let (mut run, _control) = absent_and_unsettled();
    let begun = Instant::now();
    // Held: the live covered picture, with no first-run sentence.
    let tree = drawn_delivering(&mut run, covered_and_drawn);
    assert!(!has_guide(&run.app, &tree), "the guide under the hold");
    logic_at(
        &run.ctx,
        &mut run.app,
        Some(true),
        begun + UNSETTLED_LIMIT + Duration::from_secs(1),
    );
    let missing = Some(run.app.strings.label("state-badge-setup-needed"));
    let tree = drawn_delivering(&mut run, |_, tree| badge_of(tree) == missing);
    assert!(!has_guide(&run.app, &tree));
}

#[test]
fn the_tray_and_the_window_agree_while_checking_on_a_logic_only_pass() {
    let (mut run, _control) = absent_and_unsettled();
    drawn_delivering(&mut run, covered_and_drawn);
    let drawn = last(&run.record).expect("the tray was told");
    assert_ne!(
        drawn.0,
        Glyph::MaskWithDot,
        "the missing row reached the tray"
    );
    // The first logic-only pass after a drawn one tells the tray nothing;
    // the second tells it the unseen facts, through the same hold.
    logic(&run.ctx, &mut run.app, Some(true), false);
    logic(&run.ctx, &mut run.app, Some(true), false);
    assert_eq!(last(&run.record), Some(drawn));
    // The checking frame: the drawn pass and a logic-only one agree.
    let ctx = themed();
    let (mut app, _, _) = driven(&ctx, DriverSetup::Unknown, None);
    let record = tray_on(&mut app);
    pass_of(&ctx, &mut app);
    let preparing = Some((
        Glyph::HollowMask,
        app.strings.label("state-badge-preparing"),
    ));
    assert_eq!(last(&record), preparing);
    let (mut unseen, _, _) = driven(&ctx, DriverSetup::Unknown, None);
    let record = tray_on(&mut unseen);
    logic(&ctx, &mut unseen, Some(true), false);
    assert_eq!(last(&record), preparing);
}

#[test]
fn a_request_answered_completed_clears_the_open_and_a_later_switch_off_opens_nothing() {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, DriverSetup::NotRequested, UNLISTED);
    let asked = opener_on(&mut app);
    press_step(&ctx, &mut app, OPEN_SETTINGS);
    control.set(DriverSetup::Approved, LISTED);
    let tree = passes(&ctx, &mut app, 2);
    assert!(shows_main(&app, &tree));
    control.set(DriverSetup::AwaitingApproval, UNLISTED);
    let tree = passes(&ctx, &mut app, 3);
    assert!(shows_id(&app, &tree, SWITCH_ON_TITLE));
    assert!(asked.borrow().is_empty());
}

#[test]
fn hiding_the_window_forgets_the_open() {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, DriverSetup::NotRequested, UNLISTED);
    let record = tray_on(&mut app);
    let asked = opener_on(&mut app);
    press_step(&ctx, &mut app, OPEN_SETTINGS);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    control.set(DriverSetup::AwaitingApproval, UNLISTED);
    record.borrow_mut().queued.push(TrayEvent::Open);
    let tree = passes(&ctx, &mut app, 3);
    assert!(shows_id(&app, &tree, SWITCH_ON_TITLE));
    assert!(asked.borrow().is_empty());
}

/// Gives `app` the fake driver setup as [`driver_on`] does, with the
/// camera system held back (`may_open` false); the control.
fn held_on(
    ctx: &egui::Context,
    app: &mut App,
    state: DriverSetup,
    listed: Option<bool>,
) -> FakeDriverSetup {
    let control = driver_on(ctx, app, state, listed);
    control.set_may_open(false);
    control
}

#[test]
fn the_cameras_are_listed_again_when_the_gate_opens_under_settings() {
    let ctx = themed();
    let (mut app, seen) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    let control = held_on(&ctx, &mut app, DriverSetup::Unknown, None);
    app.set_screen(&ctx, Screen::Settings);
    passes(&ctx, &mut app, 3);
    let lists = || seen.lists.load(Ordering::SeqCst);
    let first = app
        .keeper
        .wait_for_view(|view| view.cameras_listed == 1, 100);
    assert!(first.is_some(), "no listing on entering Settings");
    assert_eq!(lists(), 1);
    control.set_may_open(true);
    passes(&ctx, &mut app, 1);
    let again = app
        .keeper
        .wait_for_view(|view| view.cameras_listed == 2, 100);
    assert!(again.is_some(), "not asked again when the gate opened");
    passes(&ctx, &mut app, 5);
    assert_eq!(lists(), 2, "asked more than once");
}

#[test]
fn settings_shows_no_camera_group_under_a_held_gate() {
    let ctx = themed();
    let (mut app, _) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    let control = held_on(&ctx, &mut app, DriverSetup::NotRequested, None);
    let group = app.strings.label("settings-camera");
    let tree = settings_listed(&ctx, &mut app);
    assert!(
        !tree.texts().contains(&group),
        "the group under a held gate"
    );
    control.set_may_open(true);
    pass_of(&ctx, &mut app);
    let listed = app
        .keeper
        .wait_for_view(|view| view.cameras_listed >= 2, 100);
    assert!(listed.is_some(), "no listing once the gate opened");
    let tree = pass_of(&ctx, &mut app);
    assert!(tree.texts().contains(&group), "no group once listed");
}

/// A listing made while the camera system was held back is not the one
/// the group shows once it may open: a chosen camera would read "not
/// connected" from it.
#[test]
fn no_listing_made_under_a_held_gate_is_shown_after_it_opens() {
    let ctx = themed();
    let stored = chosen_camera("z", "Gone");
    let (mut app, _) = cams_app(TWO.to_vec(), stored.clone(), None);
    let control = held_on(&ctx, &mut app, DriverSetup::NotRequested, UNLISTED);
    settings_listed(&ctx, &mut app);
    app.set_screen(&ctx, Screen::Main);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_id(&app, &tree, INSTALL_TITLE));
    control.set(DriverSetup::Finding, None);
    control.set_may_open(true);
    pass_of(&ctx, &mut app);
    assert!(
        !app.cameras.group_shown(&stored),
        "a listing made under the held gate is shown"
    );
    settings_listed(&ctx, &mut app);
    let listed = app
        .keeper
        .wait_for_view(|view| view.cameras_listed >= 2, 100);
    assert!(listed.is_some(), "no listing since the gate opened");
    let tree = pass_of(&ctx, &mut app);
    let absent = app
        .strings
        .with_camera_name("settings-camera-absent", "Gone");
    assert!(tree.texts().contains(&absent), "no group from the new list");
}

/// A start that fails after the gate opened asks for a list when none was
/// made since, even if one was made while the gate was held.
#[test]
fn a_failed_start_after_the_gate_opened_asks_for_a_list() {
    let ctx = themed();
    let (mut app, _) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    let control = held_on(&ctx, &mut app, DriverSetup::NotRequested, UNLISTED);
    settings_listed(&ctx, &mut app);
    app.set_screen(&ctx, Screen::Main);
    pass_of(&ctx, &mut app);
    assert_eq!(app.keeper.view().cameras_listed, 1, "the premise");
    control.set(DriverSetup::Approved, LISTED);
    control.set_may_open(true);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_main(&app, &tree));
    let failed = app
        .keeper
        .wait_for_view(|view| view.start_error.is_some(), 100);
    assert!(failed.is_some(), "no start");
    passes(&ctx, &mut app, 2);
    let listed = app
        .keeper
        .wait_for_view(|view| view.cameras_listed == 2, 100);
    assert!(listed.is_some(), "no list asked after the failed start");
}

/// Held on Install past the unsettled limit, then the gate opens with the
/// camera not looked for yet: checking, no main view, no start; and no
/// time was on the clock while the gate was held.
#[test]
fn the_unsettled_limit_does_not_run_under_a_held_gate() {
    let ctx = themed();
    let (mut app, control, starts) = driven(&ctx, DriverSetup::NotRequested, None);
    control.set_may_open(false);
    let begun = Instant::now();
    let tree = pass_at(&ctx, &mut app, begun);
    assert!(shows_id(&app, &tree, INSTALL_TITLE));
    let held = begun + UNSETTLED_LIMIT + Duration::from_secs(1);
    let tree = pass_at(&ctx, &mut app, held);
    assert!(shows_id(&app, &tree, INSTALL_TITLE));
    assert_eq!(app.unsettled_since, None, "the clock ran under a held gate");
    assert!(!app.unsettled_long);
    control.set(DriverSetup::Unknown, None);
    control.set_may_open(true);
    let tree = pass_at(&ctx, &mut app, held + Duration::from_millis(100));
    assert!(shows_id(&app, &tree, CHECKING));
    assert!(!shows_main(&app, &tree));
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn the_unsettled_limit_runs_once_the_gate_is_open() {
    let ctx = themed();
    let (mut app, _, starts) = driven(&ctx, DriverSetup::Unknown, None);
    let begun = Instant::now();
    pass_at(&ctx, &mut app, begun);
    let tree = pass_at(
        &ctx,
        &mut app,
        begun + UNSETTLED_LIMIT + Duration::from_secs(1),
    );
    assert!(shows_main(&app, &tree), "past the limit");
    assert_eq!(settle(&app, &starts, 1), 1);
}

const FINDING_TITLE: &str = "setup-finding-title";

/// A first install: a long wait on Install under a held gate leaves no
/// time on the clock, so the finding frame is drawn when the gate opens.
#[test]
fn a_long_wait_on_install_does_not_skip_finding() {
    let ctx = themed();
    let (mut app, control, starts) = driven(&ctx, DriverSetup::NotRequested, None);
    control.set_may_open(false);
    let begun = Instant::now();
    pass_at(&ctx, &mut app, begun);
    let tree = pass_at(&ctx, &mut app, begun + Duration::from_secs(31));
    assert!(shows_id(&app, &tree, INSTALL_TITLE));
    control.set(DriverSetup::Finding, None);
    control.set_may_open(true);
    let tree = pass_at(&ctx, &mut app, begun + Duration::from_secs(32));
    assert!(shows_id(&app, &tree, FINDING_TITLE));
    assert!(!shows_main(&app, &tree));
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn finding_is_kept_through_confirm_and_settle() {
    let ctx = themed();
    let (mut app, _, starts) = driven(&ctx, DriverSetup::Finding, None);
    let begun = Instant::now();
    let tree = pass_at(&ctx, &mut app, begun);
    assert!(shows_id(&app, &tree, FINDING_TITLE));
    assert!(shows_id(&app, &tree, "setup-progress-1"));
    let tree = pass_at(
        &ctx,
        &mut app,
        begun + FINDING_LIMIT - Duration::from_secs(1),
    );
    assert!(
        shows_id(&app, &tree, FINDING_TITLE),
        "left before its limit"
    );
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn finding_gives_way_after_its_limit() {
    for listed in [None, UNLISTED] {
        let ctx = themed();
        let (mut app, _, starts) = driven(&ctx, DriverSetup::Finding, listed);
        let begun = Instant::now();
        pass_at(&ctx, &mut app, begun);
        let past = begun + FINDING_LIMIT + Duration::from_secs(1);
        let tree = pass_at(&ctx, &mut app, past);
        assert!(shows_main(&app, &tree), "{listed:?}");
        assert_eq!(settle(&app, &starts, 1), 1, "{listed:?}");
        passes(&ctx, &mut app, 3);
        assert_eq!(starts.load(Ordering::SeqCst), 1, "{listed:?}: one start");
        // Access pending: the access step, not the main view.
        let script = ScriptedAccess::new(Access::Pending);
        let (mut app, starts) = stepped(&ctx, &script);
        driver_on(&ctx, &mut app, DriverSetup::Finding, listed);
        pass_at(&ctx, &mut app, begun);
        let tree = pass_at(&ctx, &mut app, past);
        assert!(shows_step(&app, &tree), "{listed:?}");
        assert!(app.keeper.wait_for_turn(GUARD));
        assert_eq!(starts.load(Ordering::SeqCst), 0, "{listed:?}");
    }
}

/// The clock starts again when the state turns to `Finding`: time spent
/// unsettled before, even past the unsettled limit, does not shorten it.
#[test]
fn time_unsettled_before_finding_does_not_count_against_it() {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, DriverSetup::Unknown, None);
    let begun = Instant::now();
    pass_at(&ctx, &mut app, begun);
    let tree = pass_at(&ctx, &mut app, begun + Duration::from_secs(29));
    assert!(shows_id(&app, &tree, CHECKING));
    control.set(DriverSetup::Finding, None);
    let turned = begun + Duration::from_secs(30);
    let tree = pass_at(&ctx, &mut app, turned);
    assert!(shows_id(&app, &tree, FINDING_TITLE));
    let tree = pass_at(
        &ctx,
        &mut app,
        turned + FINDING_LIMIT - Duration::from_secs(1),
    );
    assert!(
        shows_id(&app, &tree, FINDING_TITLE),
        "the earlier wait counted"
    );
    // Past the unsettled limit already, on the main view: Finding is drawn.
    let (mut app, control, _) = driven(&ctx, DriverSetup::Unknown, UNLISTED);
    pass_at(&ctx, &mut app, begun);
    let long = begun + UNSETTLED_LIMIT + Duration::from_secs(1);
    let tree = pass_at(&ctx, &mut app, long);
    assert!(shows_main(&app, &tree));
    assert!(app.unsettled_long, "the premise");
    control.set(DriverSetup::Finding, UNLISTED);
    let tree = pass_at(&ctx, &mut app, long + Duration::from_secs(1));
    assert!(shows_id(&app, &tree, FINDING_TITLE));
}

/// The clock starts again when the state leaves `Finding`: time spent on
/// the finding frame does not shorten the checking frame's wait.
#[test]
fn leaving_finding_starts_the_clock_again() {
    let ctx = themed();
    let (mut app, control, starts) = driven(&ctx, DriverSetup::Finding, UNLISTED);
    let begun = Instant::now();
    pass_at(&ctx, &mut app, begun);
    let tree = pass_at(&ctx, &mut app, begun + Duration::from_secs(40));
    assert!(shows_id(&app, &tree, FINDING_TITLE));
    control.set(DriverSetup::Unknown, UNLISTED);
    let left = begun + Duration::from_secs(41);
    let tree = pass_at(&ctx, &mut app, left);
    assert!(
        shows_id(&app, &tree, CHECKING),
        "the time on Finding counted"
    );
    let tree = pass_at(
        &ctx,
        &mut app,
        left + UNSETTLED_LIMIT - Duration::from_secs(1),
    );
    assert!(shows_id(&app, &tree, CHECKING), "left before its limit");
    assert!(!shows_main(&app, &tree));
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

/// The refreshes counted from a baseline taken after the first drawn pass
/// at `begun`, over logic-only passes at 4.9 s, 5 s and 10 s; `prepare`
/// sets the window up after that pass.
fn rereads_over_ten_seconds(
    held: bool,
    state: DriverSetup,
    listed: Option<bool>,
    prepare: impl FnOnce(&egui::Context, &mut App),
) -> [usize; 3] {
    let ctx = themed();
    let (mut app, control, _) = driven(&ctx, state, listed);
    control.set_may_open(!held);
    let begun = Instant::now();
    pass_at(&ctx, &mut app, begun);
    prepare(&ctx, &mut app);
    let base = control.refreshes();
    [4900, 5000, 10_000].map(|millis| {
        logic_at(
            &ctx,
            &mut app,
            Some(true),
            begun + Duration::from_millis(millis),
        );
        control.refreshes() - base
    })
}

#[test]
fn a_held_gate_is_read_again_every_five_seconds_while_a_setup_frame_shows() {
    let install = (DriverSetup::NotRequested, UNLISTED);
    let shown = rereads_over_ten_seconds(true, install.0, install.1, |_, _| {});
    assert_eq!(shown, [0, 1, 2], "a setup frame under a held gate");
    let open = rereads_over_ten_seconds(false, install.0, install.1, |_, _| {});
    assert_eq!(open, [0, 0, 0], "the gate open");
    let listed = (DriverSetup::Approved, LISTED);
    let main = rereads_over_ten_seconds(true, listed.0, listed.1, |_, _| {});
    assert_eq!(main, [0, 0, 0], "no setup frame");
    let settings = rereads_over_ten_seconds(true, install.0, install.1, |ctx, app| {
        app.set_screen(ctx, Screen::Settings);
    });
    assert_eq!(settings, [0, 0, 0], "on Settings");
    let hidden = rereads_over_ten_seconds(true, install.0, install.1, |ctx, app| {
        tray_on(app);
        logic(ctx, app, Some(true), true);
        assert!(app.hidden, "the premise");
    });
    assert_eq!(hidden, [0, 0, 0], "hidden");
}

#[test]
fn the_unreadable_screens_button_reads_again_and_requests_nothing() {
    let ctx = themed();
    let unreadable = DriverSetup::Failed(SetupFailure::StateUnreadable);
    let (mut app, control, _) = driven(&ctx, unreadable, UNLISTED);
    let asked = opener_on(&mut app);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_id(&app, &tree, "setup-unreadable-title"));
    let before = control.refreshes();
    press_step(&ctx, &mut app, TRY_AGAIN);
    assert_eq!(control.refreshes(), before + 1);
    assert_eq!(control.requests(), 0);
    assert!(app.open_after_request.is_none());
    assert!(asked.borrow().is_empty());
}

/// [`DriverSetupSeam::of`] reads the driver's facts in one snapshot, so
/// its state, `listed` and `may_open` agree. Read by lines, so LF and
/// CRLF alike.
#[test]
fn the_seam_reads_the_driver_in_one_snapshot() {
    for ending in ["\n", "\r\n"] {
        let text = include_str!("../app.rs")
            .replace("\r\n", "\n")
            .replace('\n', ending);
        let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
        let start = lines
            .iter()
            .position(|l| l.contains("pub fn of(handle: DriverSetupHandle) -> DriverSetupSeam"))
            .expect("DriverSetupSeam::of");
        let length = lines[start..]
            .iter()
            .position(|l| *l == "    }")
            .expect("its end");
        let body = &lines[start..start + length];
        let count = |call: &str| body.iter().filter(|l| l.contains(call)).count();
        assert_eq!(count(".snapshot()"), 1, "{body:?}");
        for call in [".state()", ".camera_listed()", ".launch_step_ended()"] {
            assert_eq!(count(call), 0, "{call}");
        }
    }
}

// The top bar's lower edge.

/// A drawn pass on `system` of the main view, of the access step and of
/// Settings, by name; each checked to be the view it is named for.
fn bar_views(system: System) -> Vec<(&'static str, Tree)> {
    let ctx = themed();
    let mut main_app = app(system);
    let main = pass_of(&ctx, &mut main_app);
    assert!(shows_main(&main_app, &main), "main: not the main view");
    let script = ScriptedAccess::new(Access::Pending);
    let (mut step_app, _) = stepped_with(system, &ctx, CaptureErrorKind::Other, &script);
    let step = pass_of(&ctx, &mut step_app);
    let is_step = shows_step(&step_app, &step) && !shows_main(&step_app, &step);
    assert!(is_step, "setup: not the access step");
    let strings = Strings::for_system(Locale::En, system);
    // As `sub_tree`, on `system`, but on the same context as the passes
    // above.
    let settings = frame(&ctx, Vec::new(), |ui| {
        paint_sub(
            ui,
            system,
            (&strings, &english_start()),
            Screen::Settings,
            &covered_facts(),
            (&UserSettings::default(), None, true, Covering::On),
            None,
        );
    });
    let title = strings.label("settings-title");
    assert!(settings.texts().contains(&title), "settings: no title");
    vec![("main", main), ("setup", step), ("settings", settings)]
}

/// Every shape `tree` painted, the members of a `Shape::Vec` in its place
/// and the `Vec` itself not given (`test_support::each_shape`).
fn every_shape(tree: &Tree) -> Vec<&egui::Shape> {
    let mut found = Vec::new();
    each_shape(tree, &mut |shape| found.push(shape));
    found
}

/// The rects `tree` filled with `bg-layer-default` across the window's
/// whole width.
fn full_width_default_fills(tree: &Tree) -> Vec<Rect> {
    let fill = crate::theme::tokens::palette(themed().theme())
        .bg_layer_default
        .color32();
    every_shape(tree)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill == fill => Some(rect.rect),
            _ => None,
        })
        .filter(|rect| rect.left() <= 0.0 && rect.right() >= size::WINDOW_WIDTH)
        .collect()
}

#[test]
fn the_first_block_starts_at_the_bars_bottom() {
    for (view, tree) in bar_views(System::Macos) {
        let fills = full_width_default_fills(&tree);
        assert!(fills.iter().any(|r| r.top() == 0.0), "{view}: no bar fill");
        let first = fills
            .iter()
            .filter(|r| r.top() > 0.0)
            .map(|r| r.top())
            .fold(f32::INFINITY, f32::min);
        assert_eq!(first, size::TOPBAR, "{view}: {fills:?}");
    }
}

/// The colours `shape` paints with: its fill and its stroke.
fn colours_of(shape: &egui::Shape) -> Vec<egui::Color32> {
    use egui::epaint::ColorMode;
    let solid = |mode: &ColorMode| match mode {
        ColorMode::Solid(colour) => Some(*colour),
        ColorMode::UV(_) => None,
    };
    match shape {
        egui::Shape::LineSegment { stroke, .. } => vec![stroke.color],
        egui::Shape::Rect(rect) => vec![rect.fill, rect.stroke.color],
        egui::Shape::Path(path) => [Some(path.fill), solid(&path.stroke.color)]
            .into_iter()
            .flatten()
            .collect(),
        _ => Vec::new(),
    }
}

/// However it is drawn (a segment, a rect, a path), nothing in the
/// dividing line's colour spans the window's width at the bar's bottom.
#[test]
fn the_bar_paints_no_line_under_itself() {
    let line = crate::theme::tokens::palette(themed().theme())
        .stroke_neutral_muted
        .color32();
    for (view, tree) in bar_views(System::Macos) {
        let lines: Vec<Rect> = every_shape(&tree)
            .into_iter()
            .filter(|shape| colours_of(shape).contains(&line))
            .map(egui::Shape::visual_bounding_rect)
            .filter(|r| r.left() <= 0.0 && r.right() >= size::WINDOW_WIDTH)
            .filter(|r| r.top() <= size::TOPBAR + 1.0 && r.bottom() >= size::TOPBAR - 1.0)
            .collect();
        assert!(lines.is_empty(), "{view}: {lines:?}");
    }
}

/// Two feathered fills that meet edge to edge over the grey base leave a
/// hairline of it; the bar's fill reaches under the block, which covers it.
#[test]
fn the_bars_fill_reaches_under_its_bottom_edge() {
    for (view, tree) in bar_views(System::Macos) {
        let fills = full_width_default_fills(&tree);
        let bar = fills.iter().find(|r| r.top() == 0.0);
        let bar = bar.unwrap_or_else(|| panic!("{view}: no bar fill"));
        assert_eq!(bar.bottom(), size::TOPBAR + 1.0, "{view}: {bar:?}");
    }
}

// The block under the bar.

/// The full-width `bg-layer-default` fill that starts at the bar's bottom.
fn block_under_bar(tree: &Tree) -> Option<&egui::epaint::RectShape> {
    let fill = crate::theme::tokens::palette(themed().theme())
        .bg_layer_default
        .color32();
    every_shape(tree).into_iter().find_map(|shape| match shape {
        egui::Shape::Rect(rect)
            if rect.fill == fill
                && rect.rect.top() == size::TOPBAR
                && rect.rect.left() <= 0.0
                && rect.rect.right() >= size::WINDOW_WIDTH =>
        {
            Some(rect)
        }
        _ => None,
    })
}

/// The rig's window is `tokens::WINDOW_HEIGHT` high (`test_support::frame`).
#[test]
fn the_last_block_reaches_the_windows_bottom() {
    for system in SYSTEMS {
        for (view, tree) in bar_views(system) {
            let block = block_under_bar(&tree);
            let block = block.unwrap_or_else(|| panic!("{system:?} {view}: no block"));
            let bottom = block.rect.bottom();
            let rect = block.rect;
            assert_eq!(bottom, tokens::WINDOW_HEIGHT, "{system:?} {view}: {rect:?}");
        }
    }
}

/// A block that reaches the window's bottom leaves the corners the
/// window's rounded base leaves clear.
#[test]
fn the_block_keeps_the_windows_bottom_corners() {
    for system in SYSTEMS {
        let r = chrome::corner_radius(system) as u8;
        let expected = egui::CornerRadius {
            nw: 0,
            ne: 0,
            sw: r,
            se: r,
        };
        for (view, tree) in bar_views(system) {
            let block = block_under_bar(&tree);
            let block = block.unwrap_or_else(|| panic!("{system:?} {view}: no block"));
            assert_eq!(block.corner_radius, expected, "{system:?} {view}");
        }
    }
}

// The update check's row on 버전 (ADR-0026).

/// A scripted update check: the state the test sets with the count of
/// checks ended, in one cell as the handle keeps them, every ask that
/// reached it (the trigger and the setting it carried), and the wake the
/// window gave. It answers an ask as the product's handle does: through
/// the gate with its own `offered` and verdict, then by the state; an ask
/// it starts moves the state to `Checking`, as the handle's `check` does on
/// the caller's thread.
#[derive(Clone)]
struct ScriptedUpdates {
    run: Rc<RefCell<(UpdateState, u64)>>,
    asked: Rc<RefCell<Vec<(Trigger, bool)>>>,
    wake: Rc<RefCell<Option<Wake>>>,
    offered: Rc<Cell<bool>>,
    verdict: Rc<RefCell<SelfVerdict>>,
    /// How many times the window read the check's state, and the verdict.
    reads: Rc<Cell<(usize, usize)>>,
    /// What the last verified check found, read with the state.
    found: Rc<RefCell<Option<crate::updater::Found>>>,
}

impl ScriptedUpdates {
    /// Offered the automatic check, its verdict pending.
    fn new(state: UpdateState) -> ScriptedUpdates {
        ScriptedUpdates {
            run: Rc::new(RefCell::new((state, 0))),
            asked: Rc::default(),
            wake: Rc::default(),
            offered: Rc::new(Cell::new(true)),
            verdict: Rc::default(),
            reads: Rc::default(),
            found: Rc::default(),
        }
    }

    /// The window's seam over this script.
    fn seam(&self) -> UpdateSeam {
        let script = self.clone();
        let (now, wake, found) = (
            Rc::clone(&self.run),
            Rc::clone(&self.wake),
            Rc::clone(&self.found),
        );
        let (verdict, reads, verdict_reads) = (
            Rc::clone(&self.verdict),
            Rc::clone(&self.reads),
            Rc::clone(&self.reads),
        );
        UpdateSeam {
            snapshot: Box::new(move || {
                let (state, verdicts) = reads.get();
                reads.set((state + 1, verdicts));
                let (state, finished) = now.borrow().clone();
                (state, finished, found.borrow().clone())
            }),
            ask_update: Box::new(move |trigger, setting_on| script.answer(trigger, setting_on)),
            verdict: Box::new(move || {
                let (state, verdicts) = verdict_reads.get();
                verdict_reads.set((state, verdicts + 1));
                verdict.borrow().clone()
            }),
            set_wake: Box::new(move |given| *wake.borrow_mut() = Some(given)),
        }
    }

    /// How many times the window read the check's state and the verdict
    /// since the last call.
    fn take_reads(&self) -> (usize, usize) {
        self.reads.replace((0, 0))
    }

    /// Records the ask and answers it as the handle would.
    fn answer(&self, trigger: Trigger, setting_on: bool) -> crate::updater::Asked {
        use crate::updater::{Asked, Automatic, may_check};
        self.asked.borrow_mut().push((trigger, setting_on));
        let automatic = Automatic {
            offered: self.offered.get(),
            setting_on,
            passed: matches!(*self.verdict.borrow(), SelfVerdict::Passed { .. }),
        };
        if !may_check(trigger, automatic) {
            return Asked::Refused;
        }
        let mut run = self.run.borrow_mut();
        match run.0 {
            UpdateState::Unavailable => Asked::Unavailable,
            UpdateState::Checking => Asked::InFlight,
            _ => {
                run.0 = UpdateState::Checking;
                Asked::Started
            }
        }
    }

    /// The check at start's verdict as the seam reports it.
    fn set_verdict(&self, verdict: SelfVerdict) {
        *self.verdict.borrow_mut() = verdict;
    }

    /// The state the seam reports.
    fn snapshot_state(&self) -> UpdateState {
        self.run.borrow().0.clone()
    }

    /// The triggers of every ask that reached the seam, in order.
    fn triggers(&self) -> Vec<Trigger> {
        self.asked
            .borrow()
            .iter()
            .map(|(trigger, _)| *trigger)
            .collect()
    }

    /// How many asks of the schedule reached the seam.
    fn scheduled_asks(&self) -> usize {
        self.triggers().iter().filter(|it| !it.is_press()).count()
    }

    /// Sets the state and leaves the count of checks ended as it is.
    fn set(&self, state: UpdateState) {
        self.run.borrow_mut().0 = state;
    }

    /// A check ends with `state`: the state and the count change together.
    fn finish(&self, state: UpdateState) {
        let mut run = self.run.borrow_mut();
        run.0 = state;
        run.1 += 1;
    }

    /// A verified check ends with a newer version: `found` is kept with it,
    /// as the handle keeps it.
    fn find(&self, found: crate::updater::Found) {
        self.finish(UpdateState::Newer {
            version: found.version,
            released: found.released.clone(),
        });
        *self.found.borrow_mut() = Some(found);
    }

    /// A verified check ends up to date: what was found is cleared.
    fn up_to_date(&self) {
        self.finish(UpdateState::UpToDate);
        *self.found.borrow_mut() = None;
    }

    /// How many times the window asked.
    fn asks(&self) -> usize {
        self.asked.borrow().len()
    }

    /// Calls the wake the window gave, as the check's thread would.
    fn wake(&self) {
        let wake = self.wake.borrow().clone();
        if let Some(wake) = wake {
            wake();
        }
    }
}

/// An app on 버전 on `system` in `locale` over a scripted check in
/// `state`, its wake given as `run` gives it, after one drawn pass.
fn version_updating(
    system: System,
    locale: Locale,
    state: UpdateState,
) -> (egui::Context, App, ScriptedUpdates) {
    let ctx = themed();
    let mut app = app(system);
    app.strings = Strings::for_system(locale, system);
    let script = ScriptedUpdates::new(state);
    app.updates = script.seam();
    (app.updates.set_wake)(Arc::from(waker(&ctx)));
    app.set_screen(&ctx, Screen::Version);
    pass_of(&ctx, &mut app);
    (ctx, app, script)
}

/// The version the scripted newer release has.
fn newer_version() -> Version {
    Version::parse("0.2.0").expect("a version")
}

fn newer() -> UpdateState {
    UpdateState::Newer {
        version: newer_version(),
        released: "2026-12-31".to_owned(),
    }
}

const FAILURE_KINDS: [FailureKind; 12] = [
    FailureKind::Connect,
    FailureKind::Tls,
    FailureKind::Timeout,
    FailureKind::Status,
    FailureKind::Redirect,
    FailureKind::TooLong,
    FailureKind::Malformed,
    FailureKind::Signature,
    FailureKind::Format,
    FailureKind::TooOldToRead,
    FailureKind::Panicked,
    FailureKind::Spawn,
];

/// The messages of the row, the newer-version sentence aside.
const UPDATE_IDS: [&str; 8] = [
    "about-update-check",
    "about-update-sentence",
    "about-update-sentence-automatic",
    "about-update-not-automatic",
    "about-update-checking",
    "about-update-latest",
    "about-update-failed",
    "about-update-releases",
];

/// The name of the check button.
fn check_name(app: &App) -> String {
    app.strings.label("about-update-check")
}

/// The check button's node in `tree`, and its id.
fn check_button<'a>(tree: &'a Tree, app: &App) -> (NodeId, &'a Node) {
    node_of(tree, Role::Button, &check_name(app)).expect("no check button")
}

/// The text nodes (not the button it describes) that show `text`.
fn lines_showing<'a>(tree: &'a Tree, text: &str) -> Vec<(NodeId, &'a Node)> {
    tree.ids
        .iter()
        .zip(&tree.nodes)
        .filter(|(_, node)| node.role() == Role::Label && shows(node, text))
        .map(|(id, node)| (*id, node))
        .collect()
}

/// The result line `look` shows, in `app`'s language.
fn result_text(app: &App, look: &UpdateState) -> Option<String> {
    let id = match look {
        UpdateState::Checking => "about-update-checking",
        UpdateState::UpToDate => "about-update-latest",
        UpdateState::Failed(_) => "about-update-failed",
        UpdateState::Newer { version, released } => {
            return Some(app.strings.update_newer(version, released));
        }
        UpdateState::Unavailable | UpdateState::Idle => return None,
    };
    Some(app.strings.label(id))
}

/// Every result line the row can show, in `app`'s language.
fn every_result_text(app: &App) -> Vec<String> {
    let looks = [
        UpdateState::Checking,
        UpdateState::UpToDate,
        newer(),
        UpdateState::Failed(FailureKind::Connect),
    ];
    looks
        .iter()
        .filter_map(|look| result_text(app, look))
        .collect()
}

/// Scrolls the check button into the window and clicks it.
fn click_check(ctx: &egui::Context, app: &mut App) {
    let name = check_name(app);
    wheel_until_node_inside(ctx, app, Role::Button, &name);
    let tree = pass_of(ctx, app);
    let at = bounds_of(&tree, Role::Button, &name).center();
    click(ctx, at, |ui| app.both(ui));
}

/// One pass in which an assistive client clicks the node `target`.
fn accessibility_click(ctx: &egui::Context, app: &mut App, target: NodeId) {
    let request = egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: target,
        data: None,
    };
    frame(ctx, vec![Event::AccessKitActionRequest(request)], |ui| {
        app.both(ui)
    });
}

/// Over the default seam (no update check): no text of the row, the
/// version a plain label, no button below the bar: today's version part.
/// Over a check, the update rows (the tests that follow).
#[test]
fn the_version_screen_is_todays_version_part() {
    for system in SYSTEMS {
        for locale in [Locale::En, Locale::Ko] {
            let (ctx, mut app) = on_screen(Screen::Version, system, locale);
            let tree = pass_of(&ctx, &mut app);
            for id in UPDATE_IDS {
                let text = app.strings.label(id);
                let found = tree.nodes.iter().any(|node| shows(node, &text));
                assert!(!found, "{system:?} {locale:?} {id}");
            }
            for text in every_result_text(&app) {
                assert!(!tree.texts().contains(&text), "{system:?} {text}");
            }
            let version = showing(&tree, env!("CARGO_PKG_VERSION")).expect("no version");
            assert_eq!(version.role(), Role::Label, "{system:?}");
            let buttons = tree.nodes.iter().filter(|node| {
                node.role() == Role::Button && bounds(node).bottom() > tokens::size::TOPBAR
            });
            assert_eq!(buttons.count(), 0, "{system:?} {locale:?}");
        }
    }
}

/// Each node's role and the texts it carries, in drawing order.
fn roles_and_texts(tree: &Tree) -> Vec<(Role, Option<String>, Option<String>)> {
    tree.nodes
        .iter()
        .map(|node| {
            let text = |text: Option<&str>| text.map(str::to_owned);
            (node.role(), text(node.label()), text(node.value()))
        })
        .collect()
}

/// The product's handle over its compiled-in keys draws the idle row, as
/// a seam that answers `Idle` does. It draws and never presses: in a test
/// build a press on the product's handle panics before any client exists.
#[test]
fn version_over_the_products_keys_shows_the_idle_update_row() {
    for system in SYSTEMS {
        for locale in [Locale::En, Locale::Ko] {
            let (ctx, mut app) = on_screen(Screen::Version, system, locale);
            app.updates = UpdateSeam::of(UpdateHandle::new(false));
            let product = pass_of(&ctx, &mut app);
            check_button(&product, &app);
            for text in every_result_text(&app) {
                assert!(!product.texts().contains(&text), "{system:?} {text}");
            }
            app.updates = UpdateSeam::answering(UpdateState::Idle);
            let idle = pass_of(&ctx, &mut app);
            assert_eq!(
                roles_and_texts(&product),
                roles_and_texts(&idle),
                "{system:?} {locale:?}"
            );
        }
    }
}

/// ui-spec 7.1's Korean and its English, character for character.
#[test]
fn the_update_strings_are_the_specifications() {
    let korean = Strings::for_system(Locale::Ko, System::Macos);
    let english = Strings::for_system(Locale::En, System::Macos);
    let pairs = [
        ("about-update-check", "지금 확인", "Check now"),
        (
            "about-update-sentence",
            "누르면 GitHub에 새 버전이 있는지 한 번 물어봐요. 이때 GitHub와 인증서를 확인해 주는 곳은 이 컴퓨터의 IP 주소를, 네트워크의 이름 서버는 어느 사이트를 묻는지를 알 수 있어요.",
            "Pressing this asks GitHub once whether a newer version exists. GitHub and the services that vouch for its certificate can see this computer's IP address, and the network's name service can see which site is asked.",
        ),
        (
            "about-update-checking",
            "새 버전을 확인하고 있어요…",
            "Checking for updates…",
        ),
        (
            "about-update-latest",
            "최신 버전이에요",
            "You have the latest version",
        ),
        (
            "about-update-failed",
            "확인하지 못했어요",
            "Could not check",
        ),
        (
            "about-update-releases",
            "릴리스 페이지 열기",
            "Open the releases page",
        ),
    ];
    for (id, ko, en) in pairs {
        assert_eq!(korean.label(id), ko, "{id}");
        assert_eq!(english.label(id), en, "{id}");
    }
    let version = newer_version();
    assert_eq!(
        korean.update_newer(&version, "2026-12-31"),
        "새 버전이 나왔어요: 0.2.0 (2026-12-31)"
    );
    assert_eq!(
        english.update_newer(&version, "2026-12-31"),
        "A new version is available: 0.2.0 (2026-12-31)"
    );
}

#[test]
fn the_idle_row_shows_the_sentence_and_an_enabled_button_and_no_result() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let tree = pass_of(&ctx, &mut app);
        let (_, button) = check_button(&tree, &app);
        assert!(!button.is_disabled(), "{system:?}");
        let sentence = shown_sentence(&app);
        assert_eq!(lines_showing(&tree, &sentence).len(), 1, "{system:?}");
        for text in every_result_text(&app) {
            assert!(!tree.texts().contains(&text), "{system:?} {text}");
        }
        assert!(showing(&tree, env!("CARGO_PKG_VERSION")).is_some());
        assert_eq!(script.asks(), 0, "{system:?}");
    }
}

/// The bounds of the one Label node showing `text` in `tree`.
fn label_bounds(tree: &Tree, text: &str) -> Rect {
    let lines = lines_showing(tree, text);
    assert_eq!(lines.len(), 1, "{text}");
    bounds(lines[0].1)
}

/// 버전's rows align by centre: in the version row that holds 지금 확인,
/// the name 버전 sits on the button's centre as the version does, and the
/// row keeps its height (the update sentence a row's padding under the
/// button). Without the update row the version row is a plain row: name
/// and value share a centre.
#[test]
fn the_version_rows_label_shares_its_values_centre() {
    for system in SYSTEMS {
        for locale in [Locale::En, Locale::Ko] {
            let case = format!("{system:?} {locale:?}");
            let (ctx, mut app, _) = version_updating(system, locale, UpdateState::Idle);
            let tree = pass_of(&ctx, &mut app);
            let name = app.strings.label("about-version");
            let label = label_bounds(&tree, &name);
            let value = label_bounds(&tree, env!("CARGO_PKG_VERSION"));
            let button = bounds_of(&tree, Role::Button, &check_name(&app));
            let sentence = label_bounds(&tree, &shown_sentence(&app));
            let small = tokens::size::BUTTON_SMALL;
            assert!((button.height() - small).abs() < 0.5, "{case}: {button:?}");
            let centre = button.center().y;
            assert!((label.center().y - centre).abs() < 1.0, "{case}: {label:?}");
            assert!((value.center().y - centre).abs() < 1.0, "{case}: {value:?}");
            let gap = sentence.top() - button.bottom();
            let rows = info_view::ROW.sum().y;
            assert!((gap - rows).abs() < 0.5, "{case}: gap {gap}, not {rows}");

            let (ctx, mut app) = on_screen(Screen::Version, system, locale);
            let tree = pass_of(&ctx, &mut app);
            let label = label_bounds(&tree, &name);
            let value = label_bounds(&tree, env!("CARGO_PKG_VERSION"));
            let centre = label.center().y;
            assert!((value.center().y - centre).abs() < 1.0, "{case}: {value:?}");
            // The plain row is the first under the bar and the block's top
            // padding, and a plain row's height: its centre half of that.
            let top = tokens::size::TOPBAR + tokens::space::X4;
            let expected = top + tokens::size::ROW_MIN / 2.0;
            assert!(
                (centre - expected).abs() < 1.0,
                "{case}: centre {centre}, not {expected}"
            );
            let below = label.bottom().max(value.bottom());
            assert!(below <= top + tokens::size::ROW_MIN, "{case}: {below}");
        }
    }
}

#[test]
fn the_check_button_is_described_by_what_a_press_reveals() {
    for system in SYSTEMS {
        for locale in [Locale::En, Locale::Ko] {
            let (ctx, mut app, _) = version_updating(system, locale, UpdateState::Idle);
            let tree = pass_of(&ctx, &mut app);
            let sentence = shown_sentence(&app);
            let (_, button) = check_button(&tree, &app);
            assert_eq!(button.description(), Some(sentence.as_str()), "{locale:?}");
        }
    }
}

#[test]
fn a_click_on_check_now_asks_once() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        click_check(&ctx, &mut app);
        assert_eq!(script.triggers(), [Trigger::Press], "{system:?}");
        shown_twice(&ctx, |ui| app.both(ui));
        assert_eq!(script.asks(), 1, "{system:?}");
        assert_eq!(app.screen, Screen::Version, "{system:?}");
    }
}

#[test]
fn enter_and_space_ask_once_each() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let name = check_name(&app);
        tab_to(&ctx, &mut app, &name);
        frame(&ctx, key(Key::Enter), |ui| app.both(ui));
        assert_eq!(script.asks(), 1, "{system:?} Enter");
        // The answer, so the button is enabled again.
        script.set(UpdateState::UpToDate);
        frame(&ctx, key(Key::Space), |ui| app.both(ui));
        assert_eq!(script.asks(), 2, "{system:?} Space");
    }
}

#[test]
fn a_held_enter_across_a_fast_failure_asks_once() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let name = check_name(&app);
        tab_to(&ctx, &mut app, &name);
        frame(&ctx, pressed(Key::Enter, false), |ui| app.both(ui));
        assert_eq!(script.asks(), 1, "{system:?}");
        frame(&ctx, pressed(Key::Enter, true), |ui| app.both(ui));
        script.set(UpdateState::Failed(FailureKind::Connect));
        for _ in 0..3 {
            frame(&ctx, pressed(Key::Enter, true), |ui| app.both(ui));
        }
        assert_eq!(script.asks(), 1, "{system:?}");
        let failed = app.strings.label("about-update-failed");
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(lines_showing(&tree, &failed).len(), 1, "{system:?}");
    }
}

#[test]
fn an_accessibility_click_asks_once() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        // No scrolling: an assistive client acts on a node out of view too.
        let (target, _) = check_button(&pass_of(&ctx, &mut app), &app);
        accessibility_click(&ctx, &mut app, target);
        shown_twice(&ctx, |ui| app.both(ui));
        assert_eq!(script.triggers(), [Trigger::Press], "{system:?}");
    }
}

/// Passes, wakes, a change of state, the focus, the pointer over the
/// button and every screen ask nothing: only a press does.
#[test]
fn nothing_is_asked_without_input() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        for pass in 0..200 {
            if pass % 10 == 0 {
                script.wake();
            }
            if pass == 100 {
                script.set(UpdateState::UpToDate);
            }
            pass_of(&ctx, &mut app);
        }
        let name = check_name(&app);
        tab_to(&ctx, &mut app, &name);
        let at = bounds_of(&pass_of(&ctx, &mut app), Role::Button, &name).center();
        frame(&ctx, vec![Event::PointerMoved(at)], |ui| app.both(ui));
        shown_twice(&ctx, |ui| app.both(ui));
        for screen in [Screen::Settings, Screen::Main, Screen::Version] {
            app.set_screen(&ctx, screen);
            shown_twice(&ctx, |ui| app.both(ui));
        }
        assert_eq!(script.asks(), 0, "{system:?}");
    }
}

#[test]
fn nothing_is_asked_under_a_dialog() {
    let mut run = reading();
    let script = ScriptedUpdates::new(UpdateState::Idle);
    run.app.updates = script.seam();
    run.app.set_screen(&run.ctx, Screen::Version);
    let name = check_name(&run.app);
    wheel_until_node_inside(&run.ctx, &mut run.app, Role::Button, &name);
    let at = bounds_of(&pass_of(&run.ctx, &mut run.app), Role::Button, &name).center();
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    // A click whose release falls in the pass the dialog opens.
    frame(&run.ctx, vec![Event::PointerMoved(at)], |ui| {
        run.app.both(ui)
    });
    frame(&run.ctx, vec![button(true)], |ui| run.app.both(ui));
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    frame(&run.ctx, vec![button(false)], |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    assert_eq!(script.asks(), 0, "the dialog's pass");
    // A click on the button while the dialog is open.
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    click(&run.ctx, at, |ui| run.app.both(ui));
    assert_eq!(script.asks(), 0, "a click");
    // Enter on the focused button in the pass the dialog opens, then while
    // it is open.
    run.app.refusal = None;
    tab_to(&run.ctx, &mut run.app, &name);
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    frame(&run.ctx, key(Key::Enter), |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    assert_eq!(script.asks(), 0, "Enter, the dialog's pass");
    frame(&run.ctx, key(Key::Enter), |ui| run.app.both(ui));
    assert_eq!(script.asks(), 0, "Enter");
}

#[test]
fn the_button_is_disabled_while_checking_and_a_press_asks_nothing() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Checking);
        let tree = pass_of(&ctx, &mut app);
        // Its name stays, so a screen reader still finds it.
        let (target, button) = check_button(&tree, &app);
        assert!(button.is_disabled(), "{system:?}");
        let checking = app.strings.label("about-update-checking");
        assert_eq!(lines_showing(&tree, &checking).len(), 1, "{system:?}");
        click_check(&ctx, &mut app);
        accessibility_click(&ctx, &mut app, target);
        let name = check_name(&app);
        tab_to(&ctx, &mut app, &name);
        frame(&ctx, key(Key::Enter), |ui| app.both(ui));
        frame(&ctx, key(Key::Space), |ui| app.both(ui));
        assert_eq!(script.asks(), 0, "{system:?}");
    }
}

#[test]
fn a_disabled_check_button_keeps_the_focus_and_an_accessibility_click_asks_nothing() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let name = check_name(&app);
        tab_to(&ctx, &mut app, &name);
        frame(&ctx, key(Key::Enter), |ui| app.both(ui));
        assert_eq!(script.asks(), 1, "{system:?}");
        let tree = pass_of(&ctx, &mut app);
        let focus = tree.focus.as_ref().expect("no focus");
        assert_eq!(focus.label(), Some(name.as_str()), "{system:?}");
        assert!(focus.is_disabled(), "{system:?}");
        let (target, _) = check_button(&tree, &app);
        accessibility_click(&ctx, &mut app, target);
        assert_eq!(script.asks(), 1, "{system:?}");
        script.set(UpdateState::UpToDate);
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(focused_name(&tree), Some(name.clone()), "{system:?}");
    }
}

#[test]
fn each_result_shows_its_line() {
    for locale in [Locale::En, Locale::Ko] {
        for system in SYSTEMS {
            let (ctx, mut app, script) = version_updating(system, locale, UpdateState::Idle);
            click_check(&ctx, &mut app);
            let mut answers = vec![UpdateState::UpToDate, newer()];
            answers.extend(FAILURE_KINDS.map(UpdateState::Failed));
            for answer in answers {
                script.set(answer.clone());
                let tree = pass_of(&ctx, &mut app);
                let text = result_text(&app, &answer).expect("a line");
                assert_eq!(lines_showing(&tree, &text).len(), 1, "{answer:?}");
                for other in every_result_text(&app) {
                    let shown = tree.texts().contains(&other);
                    assert_eq!(shown, other == text, "{locale:?} {answer:?} {other}");
                }
                if let UpdateState::Failed(kind) = answer {
                    let kind = format!("{kind:?}").to_lowercase();
                    for text in tree.texts() {
                        assert!(!text.to_lowercase().contains(&kind), "{text}");
                    }
                }
            }
            let newer_text = result_text(&app, &newer()).expect("a line");
            assert!(newer_text.contains("0.2.0") && newer_text.contains("2026-12-31"));
        }
    }
}

/// With the update row shown, idle and with a newer release, 버전 ends
/// with the update block: the licence row, its note and the copyright line
/// are not drawn there (they stand in Settings), and nothing lies below
/// the update sentence, or with a newer release below the releases row.
#[test]
fn the_version_screen_ends_with_the_update_block() {
    for system in SYSTEMS {
        for is_newer in [false, true] {
            let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
            if is_newer {
                click_check(&ctx, &mut app);
                script.set(newer());
            }
            let case = format!("{system:?} newer: {is_newer}");
            let tree = pass_of(&ctx, &mut app);
            for text in licences_texts(&app) {
                let all = tree.nodes.iter().filter(|node| shows(node, &text)).count();
                assert_eq!(all, 0, "{case} {text}");
            }
            let last = if is_newer {
                bounds(showing(&tree, info_view::RELEASES_SHOWN).expect("no releases"))
            } else {
                label_bounds(&tree, &shown_sentence(&app))
            };
            // No node of any kind starts below the block's last line.
            let below: Vec<&Node> = tree
                .nodes
                .iter()
                .filter(|node| bounds(node).top() >= last.bottom() - 0.5)
                .collect();
            assert!(below.is_empty(), "{case}: below the block: {below:?}");
        }
    }
}

#[test]
fn the_newer_row_links_to_the_releases_page_on_macos_and_windows_and_shows_text_on_linux() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let name = app.strings.label("about-update-releases");
        click_check(&ctx, &mut app);
        script.set(UpdateState::UpToDate);
        let tree = pass_of(&ctx, &mut app);
        assert!(
            !tree.nodes.iter().any(|node| shows(node, &name)),
            "{system:?}"
        );
        script.set(newer());
        let tree = pass_of(&ctx, &mut app);
        let links = tree.nodes.iter().filter(|node| node.role() == Role::Link);
        if system == System::Linux {
            assert_eq!(links.count(), 0);
            assert!(node_of(&tree, Role::Link, &name).is_none());
            let shown = showing(&tree, info_view::RELEASES_SHOWN).expect("no address");
            assert_eq!(shown.role(), Role::Label);
        } else {
            assert_eq!(links.count(), 1, "{system:?}");
            let (_, link) = node_of(&tree, Role::Link, &name).expect("no link");
            assert_eq!(link.description(), Some(info_view::RELEASES_SHOWN));
        }
    }
}

#[test]
fn the_releases_link_asks_for_the_releases_address_once() {
    for system in LINKING {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        click_check(&ctx, &mut app);
        script.set(newer());
        let asked = opener_on(&mut app);
        let name = app.strings.label("about-update-releases");
        wheel_until_node_inside(&ctx, &mut app, Role::Link, &name);
        let (_, rect) = link_of(&ctx, &mut app, &name);
        let trees = click_all(&ctx, &mut app, rect.center());
        assert_eq!(opened(&trees), Vec::<String>::new(), "{system:?}");
        assert_eq!(*asked.borrow(), [Address::Releases], "{system:?}");
        shown_twice(&ctx, |ui| app.both(ui));
        assert_eq!(*asked.borrow(), [Address::Releases], "{system:?}");
        assert_eq!(script.asks(), 1, "{system:?}");
    }
}

#[test]
fn a_press_while_a_result_is_shown_goes_to_checking() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        click_check(&ctx, &mut app);
        script.set(newer());
        let newer_text = result_text(&app, &newer()).expect("a line");
        assert!(pass_of(&ctx, &mut app).texts().contains(&newer_text));
        click_check(&ctx, &mut app);
        assert_eq!(script.asks(), 2, "{system:?}");
        let tree = pass_of(&ctx, &mut app);
        let checking = app.strings.label("about-update-checking");
        assert_eq!(lines_showing(&tree, &checking).len(), 1, "{system:?}");
        assert!(!tree.texts().contains(&newer_text), "{system:?}");
        let releases = app.strings.label("about-update-releases");
        assert!(!tree.nodes.iter().any(|node| shows(node, &releases)));
    }
}

/// The one result line that `state` shows in `tree`: its id and its live
/// setting (`None`: no live property at all).
fn the_line(tree: &Tree, app: &App, state: &UpdateState) -> (NodeId, Option<Live>) {
    let text = result_text(app, state).expect("a line");
    let [(id, node)] = lines_showing(tree, &text)[..] else {
        panic!("{state:?}: not one line");
    };
    (id, node.live())
}

/// The check the visit returns to is not announced again; its answer,
/// which comes during the visit, is.
#[test]
fn a_check_in_flight_on_return_shows_checking_then_its_answer() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        click_check(&ctx, &mut app);
        app.go_back(&ctx, false);
        pass_of(&ctx, &mut app);
        app.set_screen(&ctx, Screen::Version);
        let tree = pass_of(&ctx, &mut app);
        let (_, live) = the_line(&tree, &app, &UpdateState::Checking);
        assert_eq!(live, None, "{system:?}: checking");
        script.finish(UpdateState::UpToDate);
        script.wake();
        let tree = pass_of(&ctx, &mut app);
        let (_, live) = the_line(&tree, &app, &UpdateState::UpToDate);
        assert_eq!(live, Some(Live::Polite), "{system:?}: the answer");
    }
}

/// An answer that came while the user was elsewhere is shown when 버전 is
/// opened again, and not announced: the visit began with it.
#[test]
fn an_answer_that_arrived_while_away_is_shown_on_return() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        click_check(&ctx, &mut app);
        app.go_back(&ctx, false);
        pass_of(&ctx, &mut app);
        script.finish(UpdateState::UpToDate);
        script.wake();
        pass_of(&ctx, &mut app);
        app.set_screen(&ctx, Screen::Version);
        let tree = pass_of(&ctx, &mut app);
        let (_, live) = the_line(&tree, &app, &UpdateState::UpToDate);
        assert_eq!(live, None, "{system:?}");
        let (_, button) = check_button(&tree, &app);
        assert!(!button.is_disabled(), "{system:?}");
        assert_eq!(script.asks(), 1, "{system:?}");
    }
}

/// Under the refused Quit's dialog 버전 stays drawn: the result stays, and
/// no pass changes its node or its live setting.
#[test]
fn a_result_stays_under_a_dialog() {
    let mut run = reading();
    let script = ScriptedUpdates::new(UpdateState::Idle);
    run.app.updates = script.seam();
    run.app.set_screen(&run.ctx, Screen::Version);
    click_check(&run.ctx, &mut run.app);
    script.finish(UpdateState::UpToDate);
    let latest = UpdateState::UpToDate;
    let before = the_line(&pass_of(&run.ctx, &mut run.app), &run.app, &latest);
    assert_eq!(before.1, Some(Live::Polite));
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    let tree = shown_twice(&run.ctx, |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    assert_eq!(
        the_line(&tree, &run.app, &latest),
        before,
        "under the dialog"
    );
    let tree = pass_of(&run.ctx, &mut run.app);
    assert_eq!(
        the_line(&tree, &run.app, &latest),
        before,
        "under the dialog"
    );
    run.app.refusal = None;
    let tree = pass_of(&run.ctx, &mut run.app);
    assert_eq!(
        the_line(&tree, &run.app, &latest),
        before,
        "after the dialog"
    );
}

/// A result survives hiding and showing the window; shown again it is a
/// new visit's, not announced. The wake that arrives while the window is
/// hidden only asks for a pass.
#[test]
fn a_result_survives_hiding_the_window() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let seen = repaints(&ctx);
        click_check(&ctx, &mut app);
        app.hide(&ctx);
        script.finish(UpdateState::UpToDate);
        script.wake();
        assert!(!seen.lock().expect("the list").is_empty(), "{system:?}");
        pass_of(&ctx, &mut app);
        assert_eq!(script.asks(), 1, "{system:?}");
        app.show_window(&ctx);
        let tree = pass_of(&ctx, &mut app);
        let (_, live) = the_line(&tree, &app, &UpdateState::UpToDate);
        assert_eq!(live, None, "{system:?}");
        assert!(!check_button(&tree, &app).1.is_disabled(), "{system:?}");
    }
}

/// When 버전 opens on a result, the result's node has no live property
/// in the visit's first pass nor in later ones, and keeps its id.
#[test]
fn a_result_present_when_version_opens_is_never_live() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        app.set_screen(&ctx, Screen::Settings);
        pass_of(&ctx, &mut app);
        script.finish(newer());
        app.set_screen(&ctx, Screen::Version);
        let (first, live) = the_line(&pass_of(&ctx, &mut app), &app, &newer());
        assert_eq!(live, None, "{system:?}: the first pass");
        for pass in 0..3 {
            script.wake();
            let seen = the_line(&pass_of(&ctx, &mut app), &app, &newer());
            assert_eq!(seen, (first, None), "{system:?}: pass {pass}");
        }
    }
}

/// A node that is not live carries no live property, not `Off`: the bar's
/// title is then the only node with one.
#[test]
fn a_node_that_is_not_live_has_no_live_property() {
    for system in SYSTEMS {
        let ctx = themed();
        let mut app = app(system);
        let script = ScriptedUpdates::new(UpdateState::Idle);
        script.finish(UpdateState::Failed(FailureKind::Timeout));
        app.updates = script.seam();
        app.set_screen(&ctx, Screen::Version);
        let tree = pass_of(&ctx, &mut app);
        let title = app.strings.label(info_view::VERSION_ID);
        let live: Vec<Option<&str>> = tree
            .nodes
            .iter()
            .filter(|node| node.live().is_some())
            .map(|node| node.label().or(node.value()))
            .collect();
        assert_eq!(live, [Some(title.as_str())], "{system:?}");
        let failed = UpdateState::Failed(FailureKind::Timeout);
        assert_eq!(the_line(&tree, &app, &failed).1, None, "{system:?}");
    }
}

/// The ids of the Label nodes in `tree` that show any result line.
fn result_ids(tree: &Tree, app: &App) -> Vec<NodeId> {
    every_result_text(app)
        .iter()
        .flat_map(|text| lines_showing(tree, text))
        .map(|(id, _)| id)
        .collect()
}

/// 버전 opened while a check runs: its "checking" node is the entry's,
/// not announced, and the answer adds one polite node; no other result
/// node appears in any pass.
#[test]
fn a_result_that_arrives_while_a_check_is_seen_running_adds_no_second_checking_node() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Checking);
        let (checking, live) = the_line(&pass_of(&ctx, &mut app), &app, &UpdateState::Checking);
        assert_eq!(live, None, "{system:?}");
        let mut seen = Vec::new();
        for _ in 0..3 {
            script.wake();
            seen.extend(result_ids(&pass_of(&ctx, &mut app), &app));
        }
        script.finish(UpdateState::UpToDate);
        script.wake();
        let tree = pass_of(&ctx, &mut app);
        let (answer, live) = the_line(&tree, &app, &UpdateState::UpToDate);
        assert_eq!(live, Some(Live::Polite), "{system:?}");
        seen.extend(result_ids(&tree, &app));
        seen.extend(result_ids(&pass_of(&ctx, &mut app), &app));
        assert!(
            seen.iter().all(|id| *id == checking || *id == answer),
            "{system:?}: {seen:?}"
        );
    }
}

/// A result that comes while 버전 is open, without a press of this visit,
/// is a polite node.
#[test]
fn a_result_that_arrives_while_version_is_open_is_a_polite_live_node() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        script.finish(UpdateState::UpToDate);
        script.wake();
        let tree = pass_of(&ctx, &mut app);
        let (_, live) = the_line(&tree, &app, &UpdateState::UpToDate);
        assert_eq!(live, Some(Live::Polite), "{system:?}");
        assert_eq!(script.asks(), 0, "{system:?}");
    }
}

/// A pressed check's "checking" and then its result are polite.
#[test]
fn a_pressed_checks_nodes_are_polite() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        click_check(&ctx, &mut app);
        let tree = pass_of(&ctx, &mut app);
        let (_, live) = the_line(&tree, &app, &UpdateState::Checking);
        assert_eq!(live, Some(Live::Polite), "{system:?}: checking");
        script.finish(UpdateState::UpToDate);
        let tree = pass_of(&ctx, &mut app);
        let (_, live) = the_line(&tree, &app, &UpdateState::UpToDate);
        assert_eq!(live, Some(Live::Polite), "{system:?}: the result");
    }
}

/// The same result after another check, with no press, is another node:
/// its id names the count of checks ended.
#[test]
fn the_same_result_after_another_check_is_another_node() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let failed = UpdateState::Failed(FailureKind::Connect);
        script.finish(failed.clone());
        let (first, live) = the_line(&pass_of(&ctx, &mut app), &app, &failed);
        assert_eq!(live, Some(Live::Polite), "{system:?}: the first");
        script.set(UpdateState::Checking);
        pass_of(&ctx, &mut app);
        script.finish(failed.clone());
        let (second, live) = the_line(&pass_of(&ctx, &mut app), &app, &failed);
        assert_eq!(live, Some(Live::Polite), "{system:?}: the second");
        assert_ne!(first, second, "{system:?}");
    }
}

/// The result the visit began with, given again by another check with no
/// press, is that check's result: its text is the same, and it is polite.
#[test]
fn the_entrys_result_again_after_an_unasked_check_is_polite() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let failed = UpdateState::Failed(FailureKind::Connect);
        app.set_screen(&ctx, Screen::Settings);
        pass_of(&ctx, &mut app);
        script.finish(failed.clone());
        app.set_screen(&ctx, Screen::Version);
        let (_, live) = the_line(&pass_of(&ctx, &mut app), &app, &failed);
        assert_eq!(live, None, "{system:?}: the entry's");
        script.set(UpdateState::Checking);
        pass_of(&ctx, &mut app);
        script.finish(failed.clone());
        let (_, live) = the_line(&pass_of(&ctx, &mut app), &app, &failed);
        assert_eq!(live, Some(Live::Polite), "{system:?}: the next check's");
        assert_eq!(script.asks(), 0, "{system:?}");
    }
}

/// Leaving 버전 and coming back, and hiding and showing the window, each
/// start a new visit, which begins with the result not announced.
#[test]
fn a_new_visit_starts_not_live_again() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        click_check(&ctx, &mut app);
        script.finish(UpdateState::UpToDate);
        let latest = UpdateState::UpToDate;
        let (_, live) = the_line(&pass_of(&ctx, &mut app), &app, &latest);
        assert_eq!(live, Some(Live::Polite), "{system:?}: in the visit");
        app.set_screen(&ctx, Screen::Settings);
        pass_of(&ctx, &mut app);
        app.set_screen(&ctx, Screen::Version);
        let (_, live) = the_line(&pass_of(&ctx, &mut app), &app, &latest);
        assert_eq!(live, None, "{system:?}: back on 버전");
        app.hide(&ctx);
        pass_of(&ctx, &mut app);
        app.show_window(&ctx);
        let (_, live) = the_line(&pass_of(&ctx, &mut app), &app, &latest);
        assert_eq!(live, None, "{system:?}: shown again");
    }
}

/// The idle row draws no result node, in the first pass and later ones.
#[test]
fn the_idle_row_has_no_result_node() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        for _ in 0..3 {
            script.wake();
            let tree = pass_of(&ctx, &mut app);
            assert!(result_ids(&tree, &app).is_empty(), "{system:?}");
        }
    }
}

/// Each look of the result line is a node of its own, polite, so every
/// change of look is a removal and an addition, which screen readers
/// announce; the bar's title and that line are the only live nodes.
#[test]
fn each_look_of_the_result_line_is_its_own_live_node() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let title = app.strings.label(info_view::VERSION_ID);
        let live = |tree: &Tree| -> Vec<String> {
            let mut live: Vec<String> = tree
                .nodes
                .iter()
                .filter(|node| node.live().is_some())
                .filter_map(|node| node.label().or(node.value()).map(str::to_owned))
                .collect();
            live.sort();
            live
        };
        assert_eq!(live(&pass_of(&ctx, &mut app)), std::slice::from_ref(&title));
        click_check(&ctx, &mut app);
        let mut ids = Vec::new();
        let answers = [
            UpdateState::Checking,
            UpdateState::UpToDate,
            newer(),
            UpdateState::Failed(FailureKind::Tls),
        ];
        for answer in &answers {
            ids.push(result_node(&ctx, &mut app, &script, answer, &title));
        }
        for (at, id) in ids.iter().enumerate() {
            let others = ids.iter().enumerate().filter(|(other, _)| *other != at);
            assert!(others.map(|(_, other)| other).all(|other| other != id));
        }
        // Latest again, after a second press: a new addition too.
        click_check(&ctx, &mut app);
        let again = result_node(&ctx, &mut app, &script, &UpdateState::UpToDate, &title);
        assert_ne!(again, ids[1], "{system:?}");
    }
}

/// The scripted check answers `answer`; the id of the one result line a
/// pass then shows, after checking that it is polite and that it and the
/// bar's `title` are the only live nodes.
fn result_node(
    ctx: &egui::Context,
    app: &mut App,
    script: &ScriptedUpdates,
    answer: &UpdateState,
    title: &str,
) -> NodeId {
    script.set(answer.clone());
    let tree = pass_of(ctx, app);
    let text = result_text(app, answer).expect("a line");
    let [(id, node)] = lines_showing(&tree, &text)[..] else {
        panic!("{answer:?}: not one line");
    };
    assert_eq!(node.live(), Some(Live::Polite), "{answer:?}");
    let mut live: Vec<String> = tree
        .nodes
        .iter()
        .filter(|node| node.live().is_some())
        .filter_map(|node| node.label().or(node.value()).map(str::to_owned))
        .collect();
    live.sort();
    let mut expected = vec![title.to_owned(), text];
    expected.sort();
    assert_eq!(live, expected, "{answer:?}");
    id
}

/// The same result twice, with a press between and no pass that saw the
/// check running, is still a removal and an addition: a second "Could not
/// check" is announced.
#[test]
fn a_second_identical_result_is_a_new_live_node() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let title = app.strings.label(info_view::VERSION_ID);
        click_check(&ctx, &mut app);
        let failed = UpdateState::Failed(FailureKind::Timeout);
        let first = result_node(&ctx, &mut app, &script, &failed, &title);
        // The press, and the answer before any pass draws `Checking`.
        let name = check_name(&app);
        tab_to(&ctx, &mut app, &name);
        frame(&ctx, key(Key::Enter), |ui| app.both(ui));
        assert_eq!(script.asks(), 2, "{system:?}");
        let second = result_node(&ctx, &mut app, &script, &failed, &title);
        assert_ne!(first, second, "{system:?}");
    }
}

/// A press of 지금 확인 and the bar's Back in one pass: the press is not
/// swallowed (one ask), and the answer, arriving while the user is on
/// Settings, is shown on the next visit, which begins with it and so does
/// not announce it.
/// The press is an assistive client's click: a pointer press on Back in
/// the same pass takes the keyboard focus from the button before its Enter
/// is read (egui drops the focus on a press elsewhere), so Enter cannot
/// land in that pass, while a client's click needs no focus.
#[test]
fn a_press_in_the_pass_that_goes_back_is_shown_on_return() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let (target, _) = check_button(&pass_of(&ctx, &mut app), &app);
        let back = centre_of(&ctx, &mut app, "window-back");
        frame(&ctx, vec![Event::PointerMoved(back)], |ui| app.both(ui));
        let button = |pressed| Event::PointerButton {
            pos: back,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let request = egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: target,
            data: None,
        };
        let events = vec![
            button(true),
            button(false),
            Event::AccessKitActionRequest(request),
        ];
        frame(&ctx, events, |ui| app.both(ui));
        assert_eq!(
            app.screen,
            Screen::Settings,
            "{system:?}: Back was not taken"
        );
        // The press is not swallowed: it asked once.
        assert_eq!(script.asks(), 1, "{system:?}");
        script.finish(UpdateState::UpToDate);
        pass_of(&ctx, &mut app);
        app.set_screen(&ctx, Screen::Version);
        let tree = pass_of(&ctx, &mut app);
        let (_, live) = the_line(&tree, &app, &UpdateState::UpToDate);
        assert_eq!(live, None, "{system:?}");
    }
}

/// Enter and Space on another focused control act on that control and
/// never ask for a check.
#[test]
fn enter_on_another_control_does_not_ask_for_a_check() {
    for system in SYSTEMS {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        let asked = opener_on(&mut app);
        // A newer release that no press of this run found: its link stands.
        script.set(newer());
        let (other, expected) = if system == System::Linux {
            (app.strings.label("window-close"), Vec::new())
        } else {
            (
                app.strings.label("about-update-releases"),
                vec![Address::Releases; 2],
            )
        };
        tab_to(&ctx, &mut app, &other);
        frame(&ctx, key(Key::Enter), |ui| app.both(ui));
        if system != System::Linux {
            assert_eq!(asked.borrow().len(), 1, "{system:?} Enter");
        }
        frame(&ctx, key(Key::Space), |ui| app.both(ui));
        assert_eq!(script.asks(), 0, "{system:?}");
        if system != System::Linux {
            assert_eq!(*asked.borrow(), expected, "{system:?}");
        }
    }
}

/// Tab goes through the bar's buttons, the check button and, with a newer
/// version, the releases link, in that order.
#[test]
fn tab_reaches_the_bar_the_button_and_the_releases_link_in_order() {
    for system in LINKING {
        let (ctx, mut app, script) = version_updating(system, Locale::En, UpdateState::Idle);
        click_check(&ctx, &mut app);
        script.set(newer());
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        let mut order = Vec::new();
        for _ in 0..12 {
            let tree = frame(&ctx, key(Key::Tab), |ui| app.both(ui));
            let Some(node) = tree.focus.filter(|node| node.role() != Role::Window) else {
                continue;
            };
            if bounds(&node).bottom() <= tokens::size::TOPBAR {
                continue;
            }
            let name = node.label().map(str::to_owned).unwrap_or_default();
            if !order.contains(&name) {
                order.push(name);
            }
        }
        let expected =
            ["about-update-check", "about-update-releases"].map(|id| app.strings.label(id));
        assert_eq!(order, expected, "{system:?}");
        assert_eq!(app.screen, Screen::Version, "{system:?}");
    }
}

#[test]
fn tab_on_version_with_an_update_row_on_linux_reaches_the_bar_and_the_button() {
    let (ctx, mut app, _) = version_updating(System::Linux, Locale::En, UpdateState::Idle);
    let name = check_name(&app);
    let mut reached = false;
    for _ in 0..12 {
        let tree = frame(&ctx, key(Key::Tab), |ui| app.both(ui));
        let Some(node) = tree.focus.filter(|node| node.role() != Role::Window) else {
            continue;
        };
        assert_eq!(node.role(), Role::Button, "{:?}", node.label());
        let in_bar = bounds(&node).bottom() <= tokens::size::TOPBAR;
        let is_check = node.label() == Some(name.as_str());
        assert!(in_bar || is_check, "{:?}", node.label());
        reached |= is_check;
    }
    assert!(reached, "Tab never reached {name}");
}

/// Tab to the button leaves it and its sentence in view together, in the
/// pseudo locale. On 버전 the row stands at the top of every window tall
/// enough for the bar and the button, so the scroll itself is held by
/// `info_view`'s `the_check_button_reached_by_tab_is_brought_into_view_with_its_sentence`,
/// which draws the rows under a filler.
#[test]
fn focusing_the_check_button_brings_its_sentence_into_view() {
    for system in SYSTEMS {
        let (ctx, mut app, _) = version_updating(system, Locale::Pseudo, UpdateState::Idle);
        let name = check_name(&app);
        let sentence = shown_sentence(&app);
        let rects = |tree: &Tree| {
            let [(_, line)] = lines_showing(tree, &sentence)[..] else {
                panic!("not one sentence");
            };
            (bounds_of(tree, Role::Button, &name), bounds(line))
        };
        tab_to(&ctx, &mut app, &name);
        let (button, line) = rects(&pass_of(&ctx, &mut app));
        assert!(in_view(button), "{system:?} {button:?}");
        assert!(in_view(line), "{system:?} {line:?}");
    }
}

/// The three notes 버전 can be in, as the setting and the verdict give
/// them on macOS: the setting off (today's sentence), on with a pending
/// verdict (the automatic sentence), on with an off verdict (today's
/// sentence and the line under it).
fn every_note() -> [(AutoUpdate, SelfVerdict); 3] {
    [
        (AutoUpdate::Off, SelfVerdict::Pending),
        (AutoUpdate::On, SelfVerdict::Pending),
        (AutoUpdate::On, SelfVerdict::Off(SelfOff::NoTeamEntry)),
    ]
}

/// Every look fits the window's width in English, Korean and the pseudo
/// locale, under every note: the button, the version beside it and the
/// result line, and the version is not drawn under the button.
#[test]
fn every_update_state_fits_in_every_language() {
    let width = tokens::size::WINDOW_WIDTH + 0.5;
    for system in SYSTEMS {
        for (locale, (setting, verdict)) in [Locale::En, Locale::Ko, Locale::Pseudo]
            .into_iter()
            .flat_map(|locale| every_note().map(|note| (locale, note)))
        {
            let (ctx, mut app, script) = version_updating(system, locale, UpdateState::Idle);
            app.saved.user.auto_update = setting;
            script.set_verdict(verdict);
            click_check(&ctx, &mut app);
            let version = env!("CARGO_PKG_VERSION");
            for answer in [UpdateState::Checking, UpdateState::UpToDate, newer()] {
                script.set(answer.clone());
                let tree = pass_of(&ctx, &mut app);
                for node in &tree.nodes {
                    let rect = bounds(node);
                    assert!(
                        rect.right() <= width,
                        "{locale:?} {:?} {rect:?}",
                        node.label()
                    );
                }
                let button = bounds_of(&tree, Role::Button, &check_name(&app));
                let shown = bounds(showing(&tree, version).expect("no version"));
                assert!(
                    shown.right() <= button.left(),
                    "{locale:?} {shown:?} {button:?}"
                );
                let text = result_text(&app, &answer).expect("a line");
                assert_eq!(lines_showing(&tree, &text).len(), 1, "{locale:?}");
            }
        }
    }
}

/// The sentence under 지금 확인 that `app` shows over a rig whose verdict
/// is pending: the automatic one on macOS with the setting on.
fn shown_sentence(app: &App) -> String {
    let automatic = app.system == System::Macos && app.saved.user.auto_update == AutoUpdate::On;
    app.strings.label(if automatic {
        "about-update-sentence-automatic"
    } else {
        "about-update-sentence"
    })
}

/// 버전's sentence and the line under it: the automatic sentence on macOS
/// with the setting on and a verdict passed or pending; today's sentence
/// otherwise, with the line "does not check by itself" under it on macOS
/// with the setting on and a verdict off. The button is described by the
/// sentence shown.
#[test]
fn the_sentence_follows_the_setting_the_system_and_the_verdict() {
    let verdicts = [
        SelfVerdict::Pending,
        passed_verdict(),
        SelfVerdict::Off(SelfOff::NoTeamEntry),
        SelfVerdict::Off(SelfOff::Bundle(-67062)),
    ];
    for system in SYSTEMS {
        for locale in [Locale::En, Locale::Ko] {
            for setting in [AutoUpdate::On, AutoUpdate::Off] {
                for verdict in &verdicts {
                    let case = format!("{system:?} {locale:?} {setting:?} {verdict:?}");
                    let (ctx, mut app, script) =
                        version_updating(system, locale, UpdateState::Idle);
                    app.saved.user.auto_update = setting;
                    script.set_verdict(verdict.clone());
                    let tree = pass_of(&ctx, &mut app);
                    let on = system == System::Macos && setting == AutoUpdate::On;
                    let off = matches!(verdict, SelfVerdict::Off(_));
                    let (sentence, other) = if on && !off {
                        ("about-update-sentence-automatic", "about-update-sentence")
                    } else {
                        ("about-update-sentence", "about-update-sentence-automatic")
                    };
                    let (sentence, other) = (app.strings.label(sentence), app.strings.label(other));
                    assert_eq!(lines_showing(&tree, &sentence).len(), 1, "{case}");
                    assert!(!tree.texts().contains(&other), "{case}");
                    let (_, button) = check_button(&tree, &app);
                    assert_eq!(button.description(), Some(sentence.as_str()), "{case}");
                    let line = app.strings.label("about-update-not-automatic");
                    let lines = lines_showing(&tree, &line).len();
                    assert_eq!(lines, usize::from(on && off), "{case}");
                }
            }
        }
    }
}

/// The one painted text that shows exactly `text` in `tree`.
fn painted_text<'t>(tree: &'t Tree, text: &str) -> &'t TextShape {
    let [found] = painted_texts(tree, text)[..] else {
        panic!("{text}: not painted once");
    };
    found
}

/// The line "does not check by itself" is information: a plain label with
/// no live property, under the sentence and drawn exactly as it is (the
/// same font and colour), with nothing else painted for it.
#[test]
fn the_not_automatic_line_is_plain() {
    for locale in [Locale::En, Locale::Ko] {
        let (ctx, mut app, script) = version_updating(System::Macos, locale, UpdateState::Idle);
        script.set_verdict(SelfVerdict::Off(SelfOff::NoTeamEntry));
        let line = app.strings.label("about-update-not-automatic");
        let sentence = app.strings.label("about-update-sentence");
        // Painted only once in view.
        let mut tree = pass_of(&ctx, &mut app);
        for _ in 0..20 {
            let rect = label_bounds(&tree, &line);
            if rect.top() >= tokens::size::TOPBAR && rect.bottom() <= tokens::WINDOW_HEIGHT {
                break;
            }
            frame(&ctx, wheel(-120.0), |ui| app.both(ui));
            tree = pass_of(&ctx, &mut app);
        }
        let [(_, node)] = lines_showing(&tree, &line)[..] else {
            panic!("{locale:?}: not one line");
        };
        assert_eq!(node.role(), Role::Label, "{locale:?}");
        assert_eq!(node.live(), None, "{locale:?}");
        let [(_, above)] = lines_showing(&tree, &sentence)[..] else {
            panic!("{locale:?}: not one sentence");
        };
        assert!(bounds(node).top() >= bounds(above).bottom(), "{locale:?}");
        let (drawn, model) = (painted_text(&tree, &line), painted_text(&tree, &sentence));
        assert_eq!(painted_colours(drawn), painted_colours(model), "{locale:?}");
        let font = |shape: &TextShape| shape.galley.job.sections[0].format.font_id.clone();
        assert_eq!(font(drawn), font(model), "{locale:?}");
        let live = tree
            .nodes
            .iter()
            .filter(|node| node.live().is_some())
            .count();
        assert_eq!(live, 1, "{locale:?}: only the bar's title is live");
    }
}

/// A check the schedule started while 버전 is open ends in a new polite
/// node, as a pressed one does: the window counts the checks ended.
#[test]
fn a_scheduled_result_while_version_is_open_is_a_new_polite_node() {
    let (ctx, mut app, script) = version_updating(System::Macos, Locale::En, UpdateState::Idle);
    script.set_verdict(passed_verdict());
    app.take_updates(script.seam(), Arc::from(waker(&ctx)));
    let mut clocks = Clocks::new();
    schedule_at(&mut app, clocks.now);
    logic_passes(&mut app, &mut clocks, 60, HALF_SECOND);
    assert_eq!(script.scheduled_asks(), 1);
    let tree = pass_of(&ctx, &mut app);
    let (checking, live) = the_line(&tree, &app, &UpdateState::Checking);
    assert_eq!(live, Some(Live::Polite), "checking");
    script.finish(UpdateState::UpToDate);
    script.wake();
    let tree = pass_of(&ctx, &mut app);
    let (result, live) = the_line(&tree, &app, &UpdateState::UpToDate);
    assert_eq!(live, Some(Live::Polite), "the result");
    assert_ne!(result, checking, "the result reuses the node it replaced");
    assert_eq!(script.triggers(), [Trigger::Schedule]);
}

/// The examples' seam is `Idle` (or `Checking`) until it is asked, then
/// shows its answer and wakes the window; it asks nothing by itself.
#[test]
fn the_answering_seam_answers_only_after_it_is_asked() {
    let woken = Arc::new(AtomicU64::new(0));
    for answer in [
        UpdateState::UpToDate,
        newer(),
        UpdateState::Failed(FailureKind::Tls),
    ] {
        let seam = UpdateSeam::answering(answer.clone());
        let count = Arc::clone(&woken);
        (seam.set_wake)(Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        assert_eq!((seam.snapshot)(), (UpdateState::Idle, 0, None));
        let before = woken.load(Ordering::SeqCst);
        (seam.ask_update)(Trigger::Press, true);
        assert_eq!((seam.snapshot)(), (answer, 1, None));
        assert_eq!(woken.load(Ordering::SeqCst), before + 1);
    }
    // An answer of `Checking` is not a check that ended: it does not count.
    let checking = UpdateSeam::answering(UpdateState::Checking);
    assert_eq!((checking.snapshot)(), (UpdateState::Checking, 0, None));
    (checking.ask_update)(Trigger::Press, true);
    assert_eq!((checking.snapshot)(), (UpdateState::Checking, 0, None));
}

/// The examples' newer answer parses its version and takes the date as
/// given; a version that does not parse gives no seam.
#[test]
fn the_answering_newer_seam_answers_the_parsed_version_after_it_is_asked() {
    let seam = UpdateSeam::answering_newer("0.2.0", "2026-12-31").expect("a seam");
    assert_eq!((seam.snapshot)(), (UpdateState::Idle, 0, None));
    (seam.ask_update)(Trigger::Press, true);
    assert_eq!((seam.snapshot)(), (newer(), 1, None));
    for refused in ["0.2", "v0.2.0", "", "0.02.0"] {
        assert!(
            UpdateSeam::answering_newer(refused, "2026-12-31").is_none(),
            "{refused}"
        );
    }
}

/// `run` gives the window the parts' update seam with the context's
/// repaint as its wake, once, through `take_updates`; `main` builds it
/// over the product's handle. Read by lines, for either line ending.
#[test]
fn run_gives_the_window_its_update_seam_and_the_wake() {
    for ending in ["\n", "\r\n"] {
        let with = |text: &str| text.replace("\r\n", "\n").replace('\n', ending);
        let file = compact_outside_tests(&with(include_str!("../app.rs")));
        let start = file.find("pubfnrun(").expect("run");
        let body = &file[start..];
        let body = &body[..body.find("Ok(Box::new(app))").expect("the app")];
        let made = body.find("letmutapp=App::new(").expect(body);
        let taken = body
            .find("app.take_updates(parts.updates,Arc::from(waker(&cc.egui_ctx)));")
            .expect(body);
        assert!(made < taken, "{body}");
        assert_eq!(body.matches("take_updates(").count(), 1, "{body}");
        assert!(!body.contains("app.updates="), "{body}");
        // A planted install state is shown as given; with none the window
        // follows the checks, set where the parts' state was installed.
        let install = body
            .find(
                "matchparts.install_shown{Some(state)=>app.set_install_shown(state),\
                 None=>app.install_follows=true,}",
            )
            .expect(body);
        assert!(taken < install, "{body}");
        assert_eq!(body.matches("install_follows").count(), 1, "{body}");
        assert_eq!(body.matches("set_install_shown(").count(), 1, "{body}");
        let main = compact_outside_tests(&with(include_str!("../../main.rs")));
        let start = main.find("fnopen_window(").expect("open_window");
        let made = main[start..].find(
            "letupdates=garim_app::updater::UpdateHandle::new(garim_app::platform::auto_update(",
        );
        let built = main[start..].find("updates:garim_app::window::UpdateSeam::of(updates),");
        assert!(made.is_some() && made < built, "{}", &main[start..]);
    }
}

/// `run` opens the window on the parts' start screen once, as its last
/// step before handing the app to eframe, after every seam is installed.
/// Read by lines, for either line ending.
#[test]
fn run_opens_the_window_on_the_start_screen_last() {
    for ending in ["\n", "\r\n"] {
        let with = |text: &str| text.replace("\r\n", "\n").replace('\n', ending);
        let file = compact_outside_tests(&with(include_str!("../app.rs")));
        let start = file.find("pubfnrun(").expect("run");
        let body = &file[start..];
        let body = &body[..body.find("Ok(Box::new(app))").expect("the app")];
        assert!(body.contains("letstart=parts.start;"), "{body}");
        assert_eq!(body.matches("open_on(").count(), 1, "{body}");
        assert!(body.ends_with("app.open_on(&cc.egui_ctx,start);"), "{body}");
        let taken = body.find("app.take_updates(").expect(body);
        let opened = body.find("app.open_on(").expect(body);
        assert!(taken < opened, "{body}");
    }
}

// The automatic update check's schedule (ADR-0029, section 6).

/// The verdict that permits the automatic check.
fn passed_verdict() -> SelfVerdict {
    SelfVerdict::Passed {
        team: crate::updater::Team::parse("ABCDE12345").expect("a team"),
    }
}

/// Every reason a run does not update itself.
const SELF_OFFS: [SelfOff; 8] = [
    SelfOff::NoTeamEntry,
    SelfOff::BadTeamEntry,
    SelfOff::RequirementText,
    SelfOff::RunningCode(-67050),
    SelfOff::NotABundle,
    SelfOff::Bundle(-67062),
    SelfOff::Panicked,
    SelfOff::Spawn,
];

/// The two clocks a logic pass reads, stepped together or apart.
struct Clocks {
    now: (Instant, SystemTime),
}

impl Clocks {
    fn new() -> Clocks {
        let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        Clocks {
            now: (Instant::now(), wall),
        }
    }
}

/// One logic pass's schedule at `now`, as `logic` makes it: after the
/// pass's one read of the check.
fn schedule_at(app: &mut App, now: (Instant, SystemTime)) {
    app.read_updates();
    app.pass_schedule(now);
}

/// Passes `count` times, each `period` later on both clocks.
fn logic_passes(app: &mut App, clocks: &mut Clocks, count: u32, period: Duration) {
    for _ in 0..count {
        clocks.now.0 += period;
        clocks.now.1 += period;
        schedule_at(app, clocks.now);
    }
}

const HALF_SECOND: Duration = Duration::from_millis(500);
const MINUTE: Duration = Duration::from_secs(60);
/// Minutes in a day.
const DAY_MINUTES: u32 = 24 * 60;

fn auto_update(on: bool) -> AutoUpdate {
    if on { AutoUpdate::On } else { AutoUpdate::Off }
}

/// An app on `system` with 자동 업데이트 `on`, over a rig that is offered
/// the check with a passed verdict, so only the app keeps an ask from
/// reaching it; its updates taken as `run` takes them, the day's fraction
/// 0.5, and its first logic pass made at the clocks' start.
fn scheduled(system: System, on: bool) -> (App, ScriptedUpdates, Clocks) {
    let mut app = app(system);
    app.saved.user.auto_update = auto_update(on);
    let script = ScriptedUpdates::new(UpdateState::Idle);
    script.set_verdict(passed_verdict());
    app.take_updates(script.seam(), Arc::new(|| {}));
    app.fraction = Box::new(|| 0.5);
    let clocks = Clocks::new();
    schedule_at(&mut app, clocks.now);
    (app, script, clocks)
}

/// One pass at `now` as eframe drives a shown window's: `logic` (the
/// app's logic, then the schedule) and then `ui`.
fn eframe_pass(ctx: &egui::Context, app: &mut App, now: (Instant, SystemTime)) {
    frame(ctx, Vec::new(), |ui| {
        app.on_logic(ui.ctx(), now.0);
        app.pass_schedule(now);
        app.on_ui(ui, now);
    });
}

/// A shown pass on 버전 with the setting on, where the schedule, the row
/// and its note all want the check's state and the verdict, reads each
/// once. A hidden pass (the logic alone) reads each once too: that half
/// pins only that the count does not grow there.
#[test]
fn a_pass_reads_the_check_once_and_the_verdict_once() {
    let ctx = themed();
    let (mut app, script, clocks) = scheduled(System::Macos, true);
    app.set_screen(&ctx, Screen::Version);
    script.take_reads();
    eframe_pass(&ctx, &mut app, clocks.now);
    assert_eq!(script.take_reads(), (1, 1), "a shown pass");
    let _ = ctx.run_logic(&input(Some(false), false, Vec::new()), |ctx| {
        app.on_logic(ctx, clocks.now.0);
        app.pass_schedule(clocks.now);
    });
    assert_eq!(script.take_reads(), (1, 1), "a hidden pass");
}

/// From the first check, taken at 30 s, to the second at the fraction 0.5
/// of the next window, in minutes.
const TO_SECOND_CHECK: u32 = DAY_MINUTES + DAY_MINUTES / 2;

#[test]
fn the_first_scheduled_ask_is_thirty_seconds_after_start_and_not_before() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    logic_passes(&mut app, &mut clocks, 59, HALF_SECOND);
    assert_eq!(script.asks(), 0, "before 30 s");
    logic_passes(&mut app, &mut clocks, 1, HALF_SECOND);
    assert_eq!(*script.asked.borrow(), [(Trigger::Schedule, true)]);
}

#[test]
fn one_ask_per_day_at_the_drawn_moment() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    logic_passes(&mut app, &mut clocks, 60, HALF_SECOND);
    assert_eq!(script.scheduled_asks(), 1);
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, TO_SECOND_CHECK - 1, MINUTE);
    assert_eq!(script.scheduled_asks(), 1, "before the drawn moment");
    logic_passes(&mut app, &mut clocks, 1, MINUTE);
    assert_eq!(script.scheduled_asks(), 2);
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, DAY_MINUTES - 1, MINUTE);
    assert_eq!(script.scheduled_asks(), 2, "a second in the same day");
    logic_passes(&mut app, &mut clocks, 1, MINUTE);
    assert_eq!(script.scheduled_asks(), 3);
}

#[test]
fn no_scheduled_ask_reaches_the_seam_while_the_setting_is_off() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, false);
    logic_passes(&mut app, &mut clocks, 3 * DAY_MINUTES, MINUTE);
    assert_eq!(script.asks(), 0);
}

#[test]
fn no_scheduled_ask_reaches_the_seam_off_macos() {
    for system in [System::Windows, System::Linux] {
        let (mut app, script, mut clocks) = scheduled(system, true);
        assert!(app.schedule.is_none(), "{system:?}: a schedule");
        logic_passes(&mut app, &mut clocks, 3 * DAY_MINUTES, MINUTE);
        assert_eq!(script.asks(), 0, "{system:?}");
    }
}

#[test]
fn a_pending_verdict_holds_the_first_check_and_does_not_lose_it() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    script.set_verdict(SelfVerdict::Pending);
    logic_passes(&mut app, &mut clocks, 10, MINUTE);
    assert_eq!(script.asks(), 0, "asked while pending");
    script.set_verdict(passed_verdict());
    logic_passes(&mut app, &mut clocks, 1, HALF_SECOND);
    assert_eq!(*script.asked.borrow(), [(Trigger::Schedule, true)]);
}

#[test]
fn an_off_verdict_asks_nothing() {
    for off in SELF_OFFS {
        let (mut app, script, mut clocks) = scheduled(System::Macos, true);
        script.set_verdict(SelfVerdict::Off(off));
        logic_passes(&mut app, &mut clocks, 3 * DAY_MINUTES, MINUTE);
        assert_eq!(script.asks(), 0, "{off:?}");
    }
}

#[test]
fn a_scheduled_check_due_while_one_is_in_flight_is_not_started_and_stays_due() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    // A press's check, still running at 30 s.
    script.set(UpdateState::Checking);
    logic_passes(&mut app, &mut clocks, 60, HALF_SECOND);
    assert_eq!(script.scheduled_asks(), 1, "not asked at 30 s");
    logic_passes(&mut app, &mut clocks, 2, HALF_SECOND);
    assert_eq!(script.scheduled_asks(), 3, "not asked again while due");
    // That check finishes while the day's check is due: it takes it.
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, TO_SECOND_CHECK - 1, MINUTE);
    assert_eq!(script.scheduled_asks(), 3, "asked after the check ended");
    logic_passes(&mut app, &mut clocks, 1, MINUTE);
    assert_eq!(script.scheduled_asks(), 4, "the next window's check");
}

#[test]
fn a_pressed_check_that_finishes_while_one_is_due_takes_it() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    script.set_verdict(SelfVerdict::Pending);
    logic_passes(&mut app, &mut clocks, 80, HALF_SECOND);
    app.take_about(&egui::Context::default(), AboutAction::CheckForUpdates);
    script.finish(UpdateState::UpToDate);
    script.set_verdict(passed_verdict());
    logic_passes(&mut app, &mut clocks, TO_SECOND_CHECK - 1, MINUTE);
    assert_eq!(script.triggers(), [Trigger::Press]);
    logic_passes(&mut app, &mut clocks, 1, MINUTE);
    assert_eq!(script.scheduled_asks(), 1, "the next window's check");
}

#[test]
fn a_press_finishing_while_off_takes_the_due_check() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, false);
    logic_passes(&mut app, &mut clocks, 120, HALF_SECOND);
    app.take_about(&egui::Context::default(), AboutAction::CheckForUpdates);
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, 1, HALF_SECOND);
    app.saved.user.auto_update = AutoUpdate::On;
    logic_passes(&mut app, &mut clocks, TO_SECOND_CHECK - 2, MINUTE);
    assert_eq!(*script.asked.borrow(), [(Trigger::Press, false)]);
    logic_passes(&mut app, &mut clocks, 2, MINUTE);
    assert_eq!(script.scheduled_asks(), 1, "the next window's check");
}

#[test]
fn a_press_before_the_due_moment_does_not_move_the_schedule() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    logic_passes(&mut app, &mut clocks, 20, HALF_SECOND);
    app.take_about(&egui::Context::default(), AboutAction::CheckForUpdates);
    logic_passes(&mut app, &mut clocks, 37, HALF_SECOND);
    // The press's check finishes at 29 s.
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, 1, HALF_SECOND);
    logic_passes(&mut app, &mut clocks, 1, HALF_SECOND);
    assert_eq!(script.triggers(), [Trigger::Press], "before 30 s");
    logic_passes(&mut app, &mut clocks, 1, HALF_SECOND);
    assert_eq!(script.triggers(), [Trigger::Press, Trigger::Schedule]);
}

#[test]
fn a_failed_scheduled_check_is_not_asked_again_before_the_next_day() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    logic_passes(&mut app, &mut clocks, 60, HALF_SECOND);
    script.finish(UpdateState::Failed(FailureKind::Connect));
    logic_passes(&mut app, &mut clocks, TO_SECOND_CHECK - 1, MINUTE);
    assert_eq!(script.scheduled_asks(), 1);
    logic_passes(&mut app, &mut clocks, 1, MINUTE);
    assert_eq!(script.scheduled_asks(), 2);
}

#[test]
fn a_refused_scheduled_ask_is_not_taken() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    script.offered.set(false);
    logic_passes(&mut app, &mut clocks, 60, HALF_SECOND);
    assert_eq!(script.scheduled_asks(), 1);
    logic_passes(&mut app, &mut clocks, 3, HALF_SECOND);
    assert_eq!(script.scheduled_asks(), 4, "taken though refused");
    assert_eq!(script.snapshot_state(), UpdateState::Idle);
}

#[test]
fn turning_the_setting_off_stops_the_asks_at_once() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    logic_passes(&mut app, &mut clocks, 60, HALF_SECOND);
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, 60, MINUTE);
    app.saved.user.auto_update = AutoUpdate::Off;
    logic_passes(&mut app, &mut clocks, 3 * DAY_MINUTES, MINUTE);
    assert_eq!(script.asks(), 1);
}

#[test]
fn turning_off_during_a_scheduled_check_lets_it_finish_and_asks_nothing_more() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    logic_passes(&mut app, &mut clocks, 60, HALF_SECOND);
    assert_eq!(script.snapshot_state(), UpdateState::Checking);
    app.saved.user.auto_update = AutoUpdate::Off;
    logic_passes(&mut app, &mut clocks, 10, HALF_SECOND);
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, 3 * DAY_MINUTES, MINUTE);
    assert_eq!(script.asks(), 1);
    assert_eq!(script.snapshot_state(), UpdateState::UpToDate);
}

#[test]
fn time_spent_off_counts_and_an_overdue_check_is_asked_when_turned_on() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, false);
    logic_passes(&mut app, &mut clocks, 10, MINUTE);
    assert_eq!(script.asks(), 0);
    app.saved.user.auto_update = AutoUpdate::On;
    logic_passes(&mut app, &mut clocks, 1, HALF_SECOND);
    assert_eq!(*script.asked.borrow(), [(Trigger::Schedule, true)]);
}

#[test]
fn a_week_off_asks_once_when_turned_on() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, false);
    logic_passes(&mut app, &mut clocks, 7 * DAY_MINUTES, MINUTE);
    app.saved.user.auto_update = AutoUpdate::On;
    logic_passes(&mut app, &mut clocks, 1, HALF_SECOND);
    assert_eq!(script.scheduled_asks(), 1);
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, 60, MINUTE);
    assert_eq!(script.scheduled_asks(), 1);
}

#[test]
fn off_and_on_again_within_a_day_asks_nothing_more() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    logic_passes(&mut app, &mut clocks, 60, HALF_SECOND);
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, 60, MINUTE);
    app.saved.user.auto_update = AutoUpdate::Off;
    logic_passes(&mut app, &mut clocks, 60, MINUTE);
    app.saved.user.auto_update = AutoUpdate::On;
    logic_passes(&mut app, &mut clocks, TO_SECOND_CHECK - 121, MINUTE);
    assert_eq!(script.asks(), 1);
}

#[test]
fn turned_on_before_the_due_moment_waits_out_the_rest() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, false);
    logic_passes(&mut app, &mut clocks, 20, HALF_SECOND);
    app.saved.user.auto_update = AutoUpdate::On;
    logic_passes(&mut app, &mut clocks, 39, HALF_SECOND);
    assert_eq!(script.asks(), 0, "before 30 s");
    logic_passes(&mut app, &mut clocks, 1, HALF_SECOND);
    assert_eq!(*script.asked.borrow(), [(Trigger::Schedule, true)]);
}

#[test]
fn a_sleep_of_days_asks_once() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    logic_passes(&mut app, &mut clocks, 60, HALF_SECOND);
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, 1, HALF_SECOND);
    // Asleep: the wall clock runs on, the monotonic one stands.
    clocks.now.1 += Duration::from_secs(3 * 24 * 60 * 60);
    schedule_at(&mut app, clocks.now);
    assert_eq!(script.scheduled_asks(), 2);
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, 60, MINUTE);
    assert_eq!(script.scheduled_asks(), 2);
}

#[test]
fn a_wall_clock_set_back_does_not_stall_the_asks() {
    let (mut app, script, mut clocks) = scheduled(System::Macos, true);
    logic_passes(&mut app, &mut clocks, 60, HALF_SECOND);
    script.finish(UpdateState::UpToDate);
    logic_passes(&mut app, &mut clocks, 60, MINUTE);
    clocks.now.1 -= Duration::from_secs(24 * 60 * 60);
    logic_passes(&mut app, &mut clocks, TO_SECOND_CHECK - 61, MINUTE);
    assert_eq!(script.scheduled_asks(), 1);
    logic_passes(&mut app, &mut clocks, 1, MINUTE);
    assert_eq!(script.scheduled_asks(), 2);
}

/// [`scheduled`] with the window's real wake, as `run` gives it, and a
/// context to draw passes in.
fn scheduled_drawn(on: bool) -> (egui::Context, App, ScriptedUpdates, Clocks) {
    let ctx = themed();
    let (mut app, script, clocks) = scheduled(System::Macos, on);
    app.take_updates(script.seam(), Arc::from(waker(&ctx)));
    pass_of(&ctx, &mut app);
    (ctx, app, script, clocks)
}

/// The wake the check's thread calls, and the drawn pass it brings, start
/// no check: with the setting off over three days (woken every minute and
/// drawn every hour), and with it on before the first check is due.
#[test]
fn the_wake_never_asks() {
    let (ctx, mut app, script, mut clocks) = scheduled_drawn(false);
    for minute in 0..3 * DAY_MINUTES {
        script.wake();
        if minute % 60 == 0 {
            pass_of(&ctx, &mut app);
        }
        logic_passes(&mut app, &mut clocks, 1, MINUTE);
    }
    assert_eq!(script.asks(), 0, "off");
    let (ctx, mut app, script, mut clocks) = scheduled_drawn(true);
    for _ in 0..58 {
        for _ in 0..10 {
            script.wake();
        }
        pass_of(&ctx, &mut app);
        logic_passes(&mut app, &mut clocks, 1, HALF_SECOND);
    }
    assert_eq!(script.asks(), 0, "on, before 30 s");
}

/// 끄기 chosen on the Settings screen, as a user clicks it, keeps the
/// schedule from asking and is the stored setting.
#[test]
fn turning_off_in_settings_stops_the_scheduled_ask() {
    let (ctx, mut app, script, mut clocks) = scheduled_drawn(true);
    app.strings = Strings::for_system(Locale::Ko, System::Macos);
    app.set_screen(&ctx, Screen::Settings);
    pass_of(&ctx, &mut app);
    choose_row(&ctx, &mut app, "settings-auto-update-off");
    logic_passes(&mut app, &mut clocks, 3 * DAY_MINUTES, MINUTE);
    assert_eq!(script.scheduled_asks(), 0);
    assert_eq!(app.saved.user.auto_update, AutoUpdate::Off);
}

#[test]
fn the_scripted_seams_refuse_the_schedule() {
    use crate::updater::Asked as Answer;
    let seams = [
        UpdateSeam::answering(UpdateState::UpToDate),
        UpdateSeam::answering_newer("0.2.0", "2026-12-31").expect("a seam"),
    ];
    for seam in seams {
        let woken = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&woken);
        (seam.set_wake)(Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        for setting_on in [false, true] {
            assert_eq!(
                (seam.ask_update)(Trigger::Schedule, setting_on),
                Answer::Refused
            );
        }
        assert_eq!((seam.snapshot)(), (UpdateState::Idle, 0, None));
        assert_eq!(woken.load(Ordering::SeqCst), 0);
        assert_eq!((seam.verdict)(), SelfVerdict::Pending);
        assert_eq!((seam.ask_update)(Trigger::Press, true), Answer::Started);
    }
    let none = UpdateSeam::unavailable();
    assert_eq!(
        (none.ask_update)(Trigger::Schedule, true),
        Answer::Unavailable
    );
    assert_eq!((none.verdict)(), SelfVerdict::Pending);
}

#[test]
fn a_press_passes_the_live_setting() {
    for system in SYSTEMS {
        let (mut app, script, _) = scheduled(system, true);
        let ctx = egui::Context::default();
        app.take_about(&ctx, AboutAction::CheckForUpdates);
        script.finish(UpdateState::UpToDate);
        app.saved.user.auto_update = AutoUpdate::Off;
        app.take_about(&ctx, AboutAction::CheckForUpdates);
        let macos = system == System::Macos;
        let expected = [(Trigger::Press, macos), (Trigger::Press, false)];
        assert_eq!(*script.asked.borrow(), expected, "{system:?}");
    }
}

#[test]
fn choosing_on_off_macos_changes_nothing_but_the_stored_setting() {
    for system in [System::Windows, System::Linux] {
        let (mut app, script, mut clocks) = scheduled(system, false);
        for on in [true, false, true] {
            app.saved.user.auto_update = auto_update(on);
            logic_passes(&mut app, &mut clocks, DAY_MINUTES, MINUTE);
            assert!(app.schedule.is_none(), "{system:?}");
        }
        assert_eq!(script.asks(), 0, "{system:?}");
        assert_eq!(app.saved.user.auto_update, AutoUpdate::On, "{system:?}");
    }
}

#[test]
fn take_updates_makes_a_schedule_only_where_offered() {
    for system in SYSTEMS {
        let mut app = app(system);
        assert!(app.schedule.is_none(), "{system:?} before");
        let script = ScriptedUpdates::new(UpdateState::Idle);
        app.take_updates(script.seam(), Arc::new(|| {}));
        assert_eq!(
            app.schedule.is_some(),
            system == System::Macos,
            "{system:?}"
        );
    }
}

#[test]
fn take_updates_makes_none_over_an_unavailable_seam() {
    let mut app = app(System::Macos);
    app.take_updates(UpdateSeam::unavailable(), Arc::new(|| {}));
    assert!(app.schedule.is_none());
    let script = ScriptedUpdates::new(UpdateState::Unavailable);
    app.take_updates(script.seam(), Arc::new(|| {}));
    assert!(app.schedule.is_none());
}

/// Settings draws the 자동 업데이트 group on macOS only, whatever is stored.
#[test]
fn the_auto_update_group_shows_on_macos_only() {
    for system in SYSTEMS {
        for stored in [AutoUpdate::On, AutoUpdate::Off] {
            let ctx = themed();
            let mut app = app(system);
            app.saved.user.auto_update = stored;
            app.set_screen(&ctx, Screen::Settings);
            let tree = pass_of(&ctx, &mut app);
            let group = app.strings.label("settings-auto-update");
            let shown = tree
                .nodes
                .iter()
                .any(|node| node.role() == Role::RadioGroup && node.label() == Some(&group));
            assert_eq!(shown, system == System::Macos, "{system:?} {stored:?}");
        }
    }
}

// Help.

/// An app on `system` in `locale` showing Help, one pass drawn.
fn on_help(system: System, locale: Locale) -> (egui::Context, App) {
    let ctx = themed();
    let mut app = app(system);
    app.strings = Strings::for_system(locale, system);
    app.set_screen(&ctx, Screen::Help);
    pass_of(&ctx, &mut app);
    (ctx, app)
}

/// Help's region in `tree`: the group named by the page's title.
fn help_region<'a>(tree: &'a Tree, app: &App) -> (NodeId, &'a Node) {
    let title = app.strings.label(help_view::TITLE_ID);
    node_of(tree, Role::Group, &title).expect("no Help region")
}

/// The index of Help's last section.
const LAST_SECTION: usize = help_view::SECTIONS.len() - 1;

/// The row of section `index` of Help in `tree`: the disclosure node named
/// by the section's question, and its id.
fn help_row<'a>(tree: &'a Tree, app: &App, index: usize) -> (NodeId, &'a Node) {
    let name = app.strings.label(help_view::SECTIONS[index].heading);
    node_of(tree, Role::DisclosureTriangle, &name).unwrap_or_else(|| panic!("no row {index}"))
}

/// The bounds of Help's row `index` in `tree`.
fn row_rect(tree: &Tree, app: &App, index: usize) -> Rect {
    bounds(help_row(tree, app, index).1)
}

/// Whether Help's row `index` is open in `tree`, by its expanded state.
fn is_open(tree: &Tree, app: &App, index: usize) -> bool {
    help_row(tree, app, index).1.is_expanded() == Some(true)
}

/// Whether each of Help's rows is open in `tree`, in order.
fn open_states(tree: &Tree, app: &App) -> Vec<bool> {
    (0..help_view::SECTIONS.len())
        .map(|index| is_open(tree, app, index))
        .collect()
}

/// A click at the centre of Help's row `index`, then a settled pass; that
/// pass's tree.
fn open_row(ctx: &egui::Context, app: &mut App, index: usize) -> Tree {
    let at = row_rect(&pass_of(ctx, app), app, index).center();
    click(ctx, at, |ui| app.both(ui));
    pass_of(ctx, app)
}

/// One pass in which an assistive client asks `action` of Help's row
/// `index`, then a settled pass; that pass's tree.
fn ask_row(
    ctx: &egui::Context,
    app: &mut App,
    index: usize,
    action: egui::accesskit::Action,
) -> Tree {
    let (target, _) = help_row(&pass_of(ctx, app), app, index);
    let request = egui::accesskit::ActionRequest {
        action,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: target,
        data: None,
    };
    key_then_settle(ctx, app, vec![Event::AccessKitActionRequest(request)])
}

/// Opens every row of Help, last first, by an assistive client's Expand,
/// which reaches a row out of view; each act brings its row into view, so
/// the page ends at its top with the first row's. The last tree.
fn open_every_row(ctx: &egui::Context, app: &mut App) -> Tree {
    let mut tree = pass_of(ctx, app);
    for index in (0..help_view::SECTIONS.len()).rev() {
        tree = ask_row(ctx, app, index, egui::accesskit::Action::Expand);
    }
    assert!(open_states(&tree, app).iter().all(|open| *open));
    tree
}

/// The ids under `root` in reading order (depth first, children in their
/// order), `root` not included.
fn reading_order(tree: &Tree, root: NodeId) -> Vec<NodeId> {
    let children = |id: NodeId| {
        tree.node(id)
            .map_or(Vec::new(), |node| node.children().to_vec())
    };
    let mut stack: Vec<NodeId> = children(root).into_iter().rev().collect();
    let mut order = Vec::new();
    while let Some(id) = stack.pop() {
        order.push(id);
        stack.extend(children(id).into_iter().rev());
    }
    order
}

/// The id of the first node of `tree` that shows `text` ([`shows`]).
fn id_showing(tree: &Tree, text: &str) -> Option<NodeId> {
    let at = tree.nodes.iter().position(|node| shows(node, text))?;
    Some(tree.ids[at])
}

/// Passes of `app` with no input until Help's first row stops moving: egui
/// spreads a wheel's scroll over the passes after it. The last tree.
fn help_at_rest(ctx: &egui::Context, app: &mut App) -> Tree {
    let mut tree = pass_of(ctx, app);
    for _ in 0..60 {
        let before = row_rect(&tree, app, 0).top();
        tree = pass_of(ctx, app);
        if row_rect(&tree, app, 0).top() == before {
            return tree;
        }
    }
    panic!("Help never came to rest");
}

/// Whether `rect` lies wholly inside `area`, top to bottom.
fn within(rect: Rect, area: Rect) -> bool {
    rect.top() >= area.top() && rect.bottom() <= area.bottom()
}

/// One pass of `app` with `events`, then one with none; the second's tree,
/// which shows what the first asked of the scroll area.
fn key_then_settle(ctx: &egui::Context, app: &mut App, events: Vec<Event>) -> Tree {
    frame(ctx, events, |ui| app.both(ui));
    pass_of(ctx, app)
}

/// Whether `tree` paints a focus ring round `area` (a stroke in the ring's
/// colour on a rectangle at least as wide as `area` less the ring's room).
fn ring_round(tree: &Tree, area: Rect) -> bool {
    let ring = tokens::palette(egui::Theme::Light)
        .stroke_focus_ring
        .color32();
    every_shape(tree).into_iter().any(|shape| match shape {
        egui::Shape::Rect(rect) => {
            rect.stroke.color == ring && rect.rect.width() >= area.width() - 8.0
        }
        _ => false,
    })
}

#[test]
fn the_help_button_opens_help_and_back_returns_to_main() {
    for system in SYSTEMS {
        let ctx = themed();
        let mut app = app(system);
        press(&ctx, &mut app, "window-help");
        assert_eq!(app.screen, Screen::Help, "{system:?}");
        let tree = pass_of(&ctx, &mut app);
        let title = app.strings.label(help_view::TITLE_ID);
        assert!(
            node_of(&tree, Role::Heading, &title).is_some(),
            "{system:?}"
        );
        assert!(tree.of_role(Role::Image).is_none(), "{system:?}: a preview");
        let help = app.strings.label("window-help");
        assert!(node_of(&tree, Role::Button, &help).is_none(), "{system:?}");
        press(&ctx, &mut app, "window-back");
        assert_eq!(app.screen, Screen::Main, "{system:?}");
    }
}

#[test]
fn escape_on_help_goes_to_main() {
    for system in SYSTEMS {
        let (ctx, mut app) = on_help(system, Locale::En);
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Main, "{system:?}");
    }
}

#[test]
fn escape_on_a_focused_help_row_unfocuses_then_goes_back() {
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    let first = app.strings.label(help_view::SECTIONS[0].heading);
    tab_to(&ctx, &mut app, &first);
    escape(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Help);
    assert_eq!(ctx.memory(|memory| memory.focused()), None);
    escape(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Main);
}

#[test]
fn help_from_a_setup_step_and_back_returns_to_the_step() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, starts) = stepped(&ctx, &script);
    let at = centre_of(&ctx, &mut app, "window-help");
    click(&ctx, at, |ui| app.both(ui));
    assert_eq!(app.screen, Screen::Help);
    let tree = pass_of(&ctx, &mut app);
    assert!(!shows_step(&app, &tree));
    let at = centre_of(&ctx, &mut app, "window-back");
    click(&ctx, at, |ui| app.both(ui));
    assert_eq!(app.screen, Screen::Main);
    let tree = pass_of(&ctx, &mut app);
    assert!(shows_step(&app, &tree));
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn help_is_not_opened_under_the_refusal_dialog() {
    let mut run = reading();
    click_as_quit_is_refused(&mut run, "window-help");
    assert_eq!(run.app.screen, Screen::Main);
}

/// Help is a screen of its own, as Settings is: leaving the main screen for
/// it ends the window's demand, and it asks for no loop.
#[test]
fn help_asks_for_no_loop() {
    let mut run = reading_counted(settings(), ReaderCount::Known(0));
    assert_eq!(run.app.keeper.view().phase, crate::keeper::Phase::Running);
    press(&run.ctx, &mut run.app, "window-help");
    assert_eq!(run.app.screen, Screen::Help);
    assert!(!run.app.wanted(Some(true)));
    // The first pass drawn on Help ends the window's demand.
    pass_of(&run.ctx, &mut run.app);
    let idle = |view: &crate::keeper::LoopView| view.phase == crate::keeper::Phase::Idle;
    assert!(
        run.app.keeper.wait_for_view(idle, 8).is_some(),
        "still running"
    );
    for _ in 0..3 {
        full(&run.ctx, &mut run.app, Some(true), false);
    }
    assert!(run.app.keeper.wait_for_turn(GUARD));
    assert!(idle(&run.app.keeper.view()), "a loop on Help");
}

#[test]
fn tray_help_while_hidden_shows_the_window_on_help() {
    let (ctx, mut app, record, starts) = started_then_hidden();
    record.borrow_mut().queued.push(TrayEvent::Help);
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(brought_forward(&sent), "{sent:?}");
    assert!(!app.hidden);
    assert_eq!(app.screen, Screen::Help);
    let tree = pass_of(&ctx, &mut app);
    help_region(&tree, &app);
    for _ in 0..3 {
        full(&ctx, &mut app, Some(true), false);
    }
    assert!(app.keeper.wait_for_turn(GUARD));
    assert_eq!(starts.load(Ordering::SeqCst), 1, "a loop for Help");
}

/// The tray's Help from 버전 ends 버전's visit (what the visit began with
/// is dropped), and Back from Help goes to the main screen.
#[test]
fn tray_help_from_version_then_back_goes_to_main() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    app.updates = ScriptedUpdates::new(UpdateState::Idle).seam();
    app.set_screen(&ctx, Screen::Version);
    pass_of(&ctx, &mut app);
    assert!(app.update_at_entry.is_some(), "no visit began");
    assert!(app.install_at_entry.is_some(), "no visit began");
    record.borrow_mut().queued.push(TrayEvent::Help);
    pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Help);
    assert!(app.update_at_entry.is_none());
    assert!(app.install_at_entry.is_none());
    press(&ctx, &mut app, "window-back");
    assert_eq!(app.screen, Screen::Main);
}

#[test]
fn tray_help_under_the_refusal_keeps_the_dialog_focused() {
    let mut run = reading();
    run.quit(Some(true));
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    run.record.borrow_mut().queued.push(TrayEvent::Help);
    let tree = shown_twice(&run.ctx, |ui| run.app.both(ui));
    assert_eq!(run.app.screen, Screen::Help);
    assert!(run.app.refusal.is_some());
    let ok = run.app.strings.label("tray-quit-refused-ok");
    assert_eq!(focused_name(&tree), Some(ok));
}

/// The bar's title node keeps its id from the main screen to Help, where
/// it is a polite heading named Help; it is the only live node there, with
/// the rows closed and with them open.
#[test]
fn the_help_title_is_still_the_only_live_node() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let name = app.strings.label("window-app-name");
    let tree = pass_of(&ctx, &mut app);
    let at = tree
        .nodes
        .iter()
        .position(|node| node.value() == Some(&name));
    let main = tree.ids[at.expect("no app name")];
    press(&ctx, &mut app, "window-help");
    let title = app.strings.label(help_view::TITLE_ID);
    let closed = pass_of(&ctx, &mut app);
    let open = open_every_row(&ctx, &mut app);
    for tree in [closed, open] {
        let live: Vec<(NodeId, Role, Option<&str>)> = tree
            .ids
            .iter()
            .zip(&tree.nodes)
            .filter(|(_, node)| node.live() == Some(Live::Polite))
            .map(|(id, node)| (*id, node.role(), node.label()))
            .collect();
        assert_eq!(live, [(main, Role::Heading, Some(title.as_str()))]);
        assert_eq!(tree.nodes.iter().filter(|n| n.live().is_some()).count(), 1);
    }
}

#[test]
fn help_opens_with_every_row_closed_and_no_answer_in_the_tree() {
    let cases = SYSTEMS
        .into_iter()
        .flat_map(|system| [Locale::En, Locale::Ko].map(|locale| (system, locale)));
    for (system, locale) in cases {
        let (ctx, mut app) = on_help(system, locale);
        let tree = pass_of(&ctx, &mut app);
        let case = (system, locale);
        assert_eq!(open_states(&tree, &app), [false; 9], "{case:?}");
        for index in 0..help_view::SECTIONS.len() {
            let height = row_rect(&tree, &app, index).height();
            assert!(height >= tokens::size::ROW_MIN, "{case:?} {index}");
        }
        for id in help_view::SECTIONS.iter().flat_map(|s| s.paragraphs) {
            let text = app.strings.label(id);
            assert!(showing(&tree, &text).is_none(), "{case:?} {id} in the tree");
            assert!(
                painted_texts(&tree, &text).is_empty(),
                "{case:?} {id} painted"
            );
        }
    }
}

#[test]
fn every_row_is_a_disclosure_named_by_its_question_with_its_state() {
    let (ctx, mut app) = on_help(System::Macos, Locale::En);
    let closed = pass_of(&ctx, &mut app);
    let open = open_every_row(&ctx, &mut app);
    for (tree, state) in [(closed, false), (open, true)] {
        for (index, section) in help_view::SECTIONS.iter().enumerate() {
            let (_, node) = help_row(&tree, &app, index);
            assert_eq!(node.value(), None, "{}", section.heading);
            assert_eq!(node.is_expanded(), Some(state), "{}", section.heading);
            let name = app.strings.label(section.heading);
            assert!(node_of(&tree, Role::Heading, &name).is_none(), "{name}");
        }
    }
}

#[test]
fn the_rows_advertise_expand_and_collapse() {
    use egui::accesskit::Action;
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    let tree = pass_of(&ctx, &mut app);
    for index in 0..help_view::SECTIONS.len() {
        let (_, node) = help_row(&tree, &app, index);
        for action in [
            Action::Focus,
            Action::Click,
            Action::Expand,
            Action::Collapse,
        ] {
            assert!(node.supports_action(action), "{index} {action:?}");
        }
    }
}

/// Windows' bridge reports the expanded state; macOS's and Linux's carry
/// only `toggled` for this role, so they are told the state there too,
/// and Windows is not (it would add a Toggle pattern beside ExpandCollapse).
#[test]
fn each_system_is_told_the_state_in_the_field_its_bridge_reports() {
    use egui::accesskit::Toggled;
    for system in SYSTEMS {
        let (ctx, mut app) = on_help(system, Locale::En);
        let closed = pass_of(&ctx, &mut app);
        let open = open_row(&ctx, &mut app, 0);
        for (tree, state, toggled) in [(closed, false, Toggled::False), (open, true, Toggled::True)]
        {
            let (_, node) = help_row(&tree, &app, 0);
            assert_eq!(node.is_expanded(), Some(state), "{system:?}");
            let wanted = (system != System::Windows).then_some(toggled);
            assert_eq!(node.toggled(), wanted, "{system:?} {state}");
            assert_eq!(node.value(), None, "{system:?}");
        }
    }
}

/// Lucide's chevron at the row's end, as Settings' rows place theirs:
/// pointing down while closed, the same shapes turned half a turn while
/// open.
#[test]
fn the_chevron_points_down_closed_and_up_open_at_the_trailing_edge() {
    use crate::window::icons::{self, Icon};
    use crate::window::info_view::CHEVRON;
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    let colour = tokens::palette(egui::Theme::Light).fg_neutral.color32();
    let centre = |rect: Rect| {
        pos2(
            rect.right() - tokens::space::X4 - CHEVRON / 2.0,
            rect.center().y,
        )
    };
    let tree = pass_of(&ctx, &mut app);
    let at = centre(row_rect(&tree, &app, 0));
    assert!(icons::is_painted(
        &tree,
        Icon::ChevronDown,
        at,
        CHEVRON,
        colour
    ));
    assert!(!icons::is_painted_turned(
        &tree,
        Icon::ChevronDown,
        at,
        CHEVRON,
        colour
    ));
    let tree = open_row(&ctx, &mut app, 0);
    let at = centre(row_rect(&tree, &app, 0));
    assert!(icons::is_painted_turned(
        &tree,
        Icon::ChevronDown,
        at,
        CHEVRON,
        colour
    ));
    assert!(!icons::is_painted(
        &tree,
        Icon::ChevronDown,
        at,
        CHEVRON,
        colour
    ));
}

/// The answer's paragraphs lie between the row and the next one, which
/// moves down by exactly their padded height: an answer clipped, or drawn
/// over the next row, fails. No other row opens.
#[test]
fn a_click_on_a_row_opens_its_answer_under_it_and_only_its_own() {
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    let next_before = row_rect(&pass_of(&ctx, &mut app), &app, 1).top();
    let tree = open_row(&ctx, &mut app, 0);
    let mut wanted = vec![false; 9];
    wanted[0] = true;
    assert_eq!(open_states(&tree, &app), wanted);
    let (row, next) = (row_rect(&tree, &app, 0), row_rect(&tree, &app, 1));
    let mut height = 0.0;
    for id in help_view::SECTIONS[0].paragraphs {
        let text = app.strings.label(id);
        let node = showing(&tree, &text).unwrap_or_else(|| panic!("no {id}"));
        let rect = bounds(node);
        assert!(
            row.bottom() <= rect.top() && rect.bottom() <= next.top(),
            "{id}"
        );
        height += rect.height() + 2.0 * tokens::space::X3;
    }
    assert!((next.top() - next_before - height).abs() < 0.5, "{height}");
    for id in help_view::SECTIONS[1..].iter().flat_map(|s| s.paragraphs) {
        assert!(showing(&tree, &app.strings.label(id)).is_none(), "{id}");
    }
}

#[test]
fn a_second_click_closes_it() {
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    let next_before = row_rect(&pass_of(&ctx, &mut app), &app, 1).top();
    open_row(&ctx, &mut app, 0);
    let tree = open_row(&ctx, &mut app, 0);
    assert_eq!(open_states(&tree, &app), [false; 9]);
    assert_eq!(row_rect(&tree, &app, 1).top(), next_before);
    for id in help_view::SECTIONS[0].paragraphs {
        assert!(showing(&tree, &app.strings.label(id)).is_none(), "{id}");
    }
}

#[test]
fn rows_open_independently() {
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    open_row(&ctx, &mut app, 0);
    let tree = open_row(&ctx, &mut app, 2);
    let mut wanted = vec![false; 9];
    wanted[0] = true;
    wanted[2] = true;
    assert_eq!(open_states(&tree, &app), wanted);
    let tree = open_row(&ctx, &mut app, 0);
    wanted[0] = false;
    assert_eq!(open_states(&tree, &app), wanted);
}

/// The tree of the very pass that handled a click, Enter, an assistive
/// Expand or Collapse already tells the row's new state (`expanded`, and
/// on macOS `toggled`) and holds the answer exactly when it is open: a
/// screen reader hears the change from that pass, not from a later one.
#[test]
fn the_pass_that_toggles_a_row_already_tells_its_new_state() {
    use egui::accesskit::{Action, Toggled};
    let (ctx, mut app) = on_help(System::Macos, Locale::En);
    let check = |tree: &Tree, app: &App, open: bool, how: &str| {
        let (_, node) = help_row(tree, app, 0);
        assert_eq!(node.is_expanded(), Some(open), "{how}");
        let toggled = if open { Toggled::True } else { Toggled::False };
        assert_eq!(node.toggled(), Some(toggled), "{how}");
        for id in help_view::SECTIONS[0].paragraphs {
            let shown = showing(tree, &app.strings.label(id)).is_some();
            assert_eq!(shown, open, "{how} {id}");
        }
    };
    // `click` returns the tree of its last pass, the release's, which is
    // the pass that handles the click.
    let at = row_rect(&pass_of(&ctx, &mut app), &app, 0).center();
    let tree = click(&ctx, at, |ui| app.both(ui));
    check(&tree, &app, true, "click");
    let first = app.strings.label(help_view::SECTIONS[0].heading);
    tab_to(&ctx, &mut app, &first);
    let tree = frame(&ctx, key(Key::Enter), |ui| app.both(ui));
    check(&tree, &app, false, "Enter");
    for (action, open) in [(Action::Expand, true), (Action::Collapse, false)] {
        let (target, _) = help_row(&pass_of(&ctx, &mut app), &app, 0);
        let request = egui::accesskit::ActionRequest {
            action,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: target,
            data: None,
        };
        let events = vec![Event::AccessKitActionRequest(request)];
        let tree = frame(&ctx, events, |ui| app.both(ui));
        check(&tree, &app, open, &format!("{action:?}"));
    }
}

/// A first press of Enter or Space toggles the focused row; a held key's
/// repeat does not, and Enter and Space in one pass toggle once.
#[test]
fn enter_and_space_toggle_the_focused_row_once_per_press() {
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    let first = app.strings.label(help_view::SECTIONS[0].heading);
    tab_to(&ctx, &mut app, &first);
    let mut wanted = vec![false; 9];
    let mut press_and_check = |app: &mut App, events: Vec<Event>, open: bool| {
        let tree = key_then_settle(&ctx, app, events);
        wanted[0] = open;
        assert_eq!(open_states(&tree, app), wanted);
    };
    press_and_check(&mut app, key(Key::Enter), true);
    press_and_check(&mut app, key(Key::Space), false);
    let mut both = key(Key::Enter);
    both.extend(key(Key::Space));
    press_and_check(&mut app, both, true);
    // Held down: the first press, then the system's repeats, no release.
    press_and_check(&mut app, pressed(Key::Enter, false), false);
    for _ in 0..3 {
        press_and_check(&mut app, pressed(Key::Enter, true), false);
    }
}

/// The region keeps its group node named by the title, round the rows,
/// but it is no Tab stop of its own.
#[test]
fn the_help_region_is_a_group_named_by_the_title_and_no_tab_stop() {
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    let title = app.strings.label(help_view::TITLE_ID);
    let tree = pass_of(&ctx, &mut app);
    let (_, region) = help_region(&tree, &app);
    assert_eq!(region.role(), Role::Group);
    assert!(!region.supports_action(egui::accesskit::Action::Focus));
    for _ in 0..14 {
        let tree = frame(&ctx, key(Key::Tab), |ui| app.both(ui));
        let focused = tree.focus.as_ref().and_then(|node| node.label());
        assert_ne!(focused, Some(title.as_str()), "Tab landed on the region");
    }
}

#[test]
fn tab_goes_through_the_bar_then_the_nine_rows_in_order() {
    for system in SYSTEMS {
        let (ctx, mut app) = on_help(system, Locale::En);
        let names: Vec<String> = help_view::SECTIONS
            .iter()
            .map(|section| app.strings.label(section.heading))
            .collect();
        let mut reached = false;
        for _ in 0..12 {
            let tree = frame(&ctx, key(Key::Tab), |ui| app.both(ui));
            let focus = tree.focus.as_ref().expect("Tab left nothing focused");
            if focus.label() == Some(names[0].as_str()) {
                reached = true;
                break;
            }
            assert_eq!(focus.role(), Role::Button, "{system:?}");
            assert!(bounds(focus).bottom() <= tokens::size::TOPBAR, "{system:?}");
        }
        assert!(reached, "{system:?}: Tab never reached the first row");
        for name in &names[1..] {
            let tree = frame(&ctx, key(Key::Tab), |ui| app.both(ui));
            assert_eq!(focused_name(&tree).as_ref(), Some(name), "{system:?}");
        }
        // Tab from the last stop: egui hands the focus to the first stop
        // that asks for it in the next pass (`Focus::interested_in_focus`).
        frame(&ctx, key(Key::Tab), |ui| app.both(ui));
        let tree = pass_of(&ctx, &mut app);
        let back = app.strings.label("window-back");
        assert_eq!(focused_name(&tree), Some(back), "{system:?}");
    }
}

/// The ring follows the row's focus, as on every other row of the window:
/// a click alone gives no focus and so no ring; a row focused by Tab and
/// then clicked keeps both.
#[test]
fn a_focused_row_shows_the_ring_and_a_click_alone_shows_none() {
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    let first = app.strings.label(help_view::SECTIONS[0].heading);
    let tree = pass_of(&ctx, &mut app);
    let row = row_rect(&tree, &app, 0);
    assert!(!ring_round(&tree, row), "a ring without focus");
    let trees = click_all(&ctx, &mut app, row.center());
    assert!(
        !trees.iter().any(|tree| ring_round(tree, row)),
        "a click's ring"
    );
    assert!(
        !ring_round(&pass_of(&ctx, &mut app), row),
        "a ring after a click"
    );
    tab_to(&ctx, &mut app, &first);
    let tree = pass_of(&ctx, &mut app);
    let row = row_rect(&tree, &app, 0);
    assert!(
        row_ring(&tree, row),
        "no ring after Tab, or not at the inset"
    );
    click(&ctx, row.center(), |ui| app.both(ui));
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(focused_name(&tree), Some(first));
    assert!(row_ring(&tree, row), "the click took the ring");
}

/// Whether `tree` paints the focus ring of a row at `row` exactly where the
/// window's other rows paint theirs: round `row` shrunk by
/// `settings_view::RING_INSET`, the stroke's rect 2 points out of that
/// (`group::focus_ring` draws it 2 out, 2 wide).
fn row_ring(tree: &Tree, row: Rect) -> bool {
    use crate::window::settings_view::RING_INSET;
    let ring = tokens::palette(egui::Theme::Light)
        .stroke_focus_ring
        .color32();
    let wanted = row.shrink(RING_INSET).expand(2.0);
    let near =
        |a: Rect, b: Rect| (a.min - b.min).length() < 0.01 && (a.max - b.max).length() < 0.01;
    every_shape(tree).into_iter().any(|shape| match shape {
        egui::Shape::Rect(rect) => rect.stroke.color == ring && near(rect.rect, wanted),
        _ => false,
    })
}

#[test]
fn help_shows_its_sections_in_order_in_each_language() {
    let cases = SYSTEMS
        .into_iter()
        .flat_map(|system| [Locale::En, Locale::Ko].map(|locale| (system, locale)));
    for (system, locale) in cases {
        let (ctx, mut app) = on_help(system, locale);
        let case = (system, locale);
        let count = help_view::SECTIONS.len();
        let tops = |tree: &Tree, app: &App| -> Vec<f32> {
            (0..count).map(|i| row_rect(tree, app, i).top()).collect()
        };
        let closed = tops(&pass_of(&ctx, &mut app), &app);
        assert!(closed.is_sorted_by(|a, b| a < b), "{case:?}: {closed:?}");
        let tree = open_every_row(&ctx, &mut app);
        let open = tops(&tree, &app);
        let (region, _) = help_region(&tree, &app);
        let mut expected = Vec::new();
        for (index, section) in help_view::SECTIONS.iter().enumerate() {
            let next = open.get(index + 1).copied().unwrap_or(f32::INFINITY);
            let mut below = row_rect(&tree, &app, index).bottom();
            expected.push(help_row(&tree, &app, index).0);
            // The order expected is `HELP_IDS`'s, not the drawn list's own,
            // so a reordered section fails.
            let shown = help_view::HELP_IDS
                .iter()
                .filter(|id| section.paragraphs.contains(id))
                .filter(|id| help_view::shown_on(id, system));
            for id in shown {
                let text = app.strings.label(id);
                let node = showing(&tree, &text).unwrap_or_else(|| panic!("{case:?} {id}"));
                let top = bounds(node).top();
                assert!(below <= top && top < next, "{case:?} {id}");
                below = top;
                expected.extend(id_showing(&tree, &text));
            }
        }
        // In the tree too: each open answer's nodes come right after its
        // row's and before the next row's.
        let order: Vec<NodeId> = reading_order(&tree, region)
            .into_iter()
            .filter(|id| expected.contains(id))
            .collect();
        assert_eq!(order, expected, "{case:?}");
        // And nothing more: no paragraph this system is not given (nor any
        // other text) stands under an open row.
        for id in help_view::SECTIONS.iter().flat_map(|s| s.paragraphs) {
            if !help_view::shown_on(id, system) {
                let text = app.strings.label(id);
                assert!(showing(&tree, &text).is_none(), "{case:?} {id}");
            }
        }
        for id in reading_order(&tree, region) {
            let label = tree.node(id).is_some_and(|node| node.role() == Role::Label);
            assert!(!label || expected.contains(&id), "{case:?}: an extra text");
        }
    }
}

/// "Garim Camera is not in the list" has three paragraphs on macOS, the
/// last two about Garim Camera's switch and a restart of the Mac, which
/// are macOS's, and one elsewhere, once its row is open.
#[test]
fn the_missing_section_shows_its_mac_paragraphs_only_on_macos() {
    let mac_only = ["help-missing-2", "help-missing-3"];
    for system in SYSTEMS {
        let (ctx, mut app) = on_help(system, Locale::En);
        let tree = open_row(&ctx, &mut app, 1);
        assert!(is_open(&tree, &app, 1), "{system:?}");
        let shown = |id: &str| showing(&tree, &app.strings.label(id)).is_some();
        assert!(shown("help-missing-1"), "{system:?}");
        for id in mac_only {
            assert_eq!(shown(id), system == System::Macos, "{system:?} {id}");
        }
    }
}

/// Help opens no address and offers nothing to press below the bar: no
/// link, no button, no `OpenUrl`, nothing asked of the opener, whatever is
/// clicked or pressed on it.
#[test]
fn help_asks_no_address_and_has_no_link_or_button_below_the_bar() {
    for system in SYSTEMS {
        let (ctx, mut app) = on_help(system, Locale::En);
        let asked = opener_on(&mut app);
        let tree = pass_of(&ctx, &mut app);
        assert!(tree.of_role(Role::Link).is_none(), "{system:?}");
        for node in tree.nodes.iter().filter(|node| node.role() == Role::Button) {
            assert!(bounds(node).bottom() <= tokens::size::TOPBAR, "{system:?}");
        }
        let mut trees = Vec::new();
        for index in 0..help_view::SECTIONS.len() {
            let at = row_rect(&pass_of(&ctx, &mut app), &app, index).center();
            trees.extend(click_all(&ctx, &mut app, at));
        }
        let first = app.strings.label(help_view::SECTIONS[0].heading);
        tab_to(&ctx, &mut app, &first);
        for pressed in [Key::Enter, Key::Space] {
            trees.push(frame(&ctx, key(pressed), |ui| app.both(ui)));
        }
        assert!(opened(&trees).is_empty(), "{system:?}");
        assert_eq!(*asked.borrow(), Vec::<Address>::new(), "{system:?}");
        assert_eq!(app.screen, Screen::Help, "{system:?}");
        // With answers open, still nothing below the bar is a link or a
        // button: a disclosure is neither.
        let tree = pass_of(&ctx, &mut app);
        assert!(open_states(&tree, &app).iter().any(|open| *open));
        assert!(tree.of_role(Role::Link).is_none(), "{system:?}");
        for node in tree.nodes.iter().filter(|node| node.role() == Role::Button) {
            assert!(bounds(node).bottom() <= tokens::size::TOPBAR, "{system:?}");
        }
    }
}

/// Every text stays inside the window's width in each language, every row
/// open, and in the pseudo-locale, whose page is then taller than the
/// area, the wheel reaches the last section.
#[test]
fn help_fits_in_every_language_and_scrolls_in_the_pseudo_locale() {
    for locale in [Locale::En, Locale::Ko, Locale::Pseudo] {
        let (ctx, mut app) = on_help(System::Windows, locale);
        let mut tree = open_every_row(&ctx, &mut app);
        for node in &tree.nodes {
            let rect = bounds(node);
            let width = tokens::size::WINDOW_WIDTH;
            assert!(rect.right() <= width + 0.5, "{locale:?} {:?}", node.label());
        }
        let area = bounds(help_region(&tree, &app).1);
        let inside = |tree: &Tree, app: &App| within(row_rect(tree, app, LAST_SECTION), area);
        if locale == Locale::Pseudo {
            assert!(
                !inside(&tree, &app),
                "the page fits: this test proves nothing"
            );
        }
        for _ in 0..40 {
            if inside(&tree, &app) {
                break;
            }
            tree = key_then_settle(&ctx, &mut app, wheel(-120.0));
        }
        assert!(
            inside(&tree, &app),
            "{locale:?}: the last section cannot be reached"
        );
    }
}

#[test]
fn a_wheel_over_help_still_scrolls_it() {
    let (ctx, mut app) = on_help(System::Windows, Locale::Pseudo);
    let before = row_rect(&open_every_row(&ctx, &mut app), &app, 0).top();
    let tree = key_then_settle(&ctx, &mut app, wheel(-120.0));
    assert!(row_rect(&tree, &app, 0).top() < before);
}

#[test]
fn help_can_be_scrolled_to_its_end_by_keyboard_alone() {
    let (ctx, mut app) = on_help(System::Windows, Locale::Pseudo);
    let first = app.strings.label(help_view::SECTIONS[0].heading);
    let tree = open_every_row(&ctx, &mut app);
    let area = bounds(help_region(&tree, &app).1);
    let inside = |rect: Rect| within(rect, area);
    assert!(
        !inside(row_rect(&tree, &app, LAST_SECTION)),
        "the page fits"
    );
    tab_to(&ctx, &mut app, &first);
    let mut tree = pass_of(&ctx, &mut app);
    for _ in 0..20 {
        if inside(row_rect(&tree, &app, LAST_SECTION)) {
            break;
        }
        tree = key_then_settle(&ctx, &mut app, key(Key::PageDown));
    }
    assert!(
        inside(row_rect(&tree, &app, LAST_SECTION)),
        "Page Down never reached the end"
    );
    let tree = key_then_settle(&ctx, &mut app, key(Key::Home));
    assert!(inside(row_rect(&tree, &app, 0)));
}

/// Design's strict check, in the pseudo-locale with every row open, whose
/// page is then taller than the area: the arrows move the page by 40
/// points and Page Up and Down by the area's height less 40, read one
/// empty pass after each key; Up at the top does nothing; End shows the
/// last row and Home the first; the focus stays on the first row
/// throughout.
#[test]
fn the_arrow_keys_scroll_and_keep_the_focus_on_the_row() {
    let (ctx, mut app) = on_help(System::Windows, Locale::Pseudo);
    let first = app.strings.label(help_view::SECTIONS[0].heading);
    let tree = open_every_row(&ctx, &mut app);
    let area = bounds(help_region(&tree, &app).1);
    assert!(
        row_rect(&tree, &app, LAST_SECTION).bottom() > area.bottom(),
        "the page fits"
    );
    tab_to(&ctx, &mut app, &first);
    let top = row_rect(&pass_of(&ctx, &mut app), &app, 0).top();
    let page = area.height() - 40.0;
    let step = |app: &mut App, pressed: Key| {
        let tree = key_then_settle(&ctx, app, key(pressed));
        assert_eq!(focused_name(&tree), Some(first.clone()), "{pressed:?}");
        (
            row_rect(&tree, app, 0).top(),
            row_rect(&tree, app, LAST_SECTION),
        )
    };
    assert_eq!(step(&mut app, Key::ArrowUp).0, top);
    assert_eq!(step(&mut app, Key::ArrowDown).0, top - 40.0);
    assert_eq!(step(&mut app, Key::ArrowUp).0, top);
    assert_eq!(step(&mut app, Key::PageDown).0, top - page);
    assert_eq!(step(&mut app, Key::ArrowDown).0, top - page - 40.0);
    assert_eq!(step(&mut app, Key::PageUp).0, top - 40.0);
    let (_, last) = step(&mut app, Key::End);
    assert!(
        last.top() >= area.top() && last.bottom() <= area.bottom(),
        "{last:?}"
    );
    assert_eq!(step(&mut app, Key::Home).0, top);
}

#[test]
fn the_arrow_and_paging_keys_do_nothing_on_help_without_focus_on_a_row() {
    let (ctx, mut app) = on_help(System::Windows, Locale::Pseudo);
    let top = row_rect(&open_every_row(&ctx, &mut app), &app, 0).top();
    for pressed in [Key::ArrowDown, Key::PageDown, Key::End] {
        let tree = key_then_settle(&ctx, &mut app, key(pressed));
        assert_eq!(row_rect(&tree, &app, 0).top(), top, "{pressed:?}");
    }
}

/// A press and release of `pressed` with `modifiers`, in one pass.
fn key_with(pressed: Key, modifiers: egui::Modifiers) -> Vec<Event> {
    [true, false]
        .into_iter()
        .map(|down| Event::Key {
            key: pressed,
            physical_key: None,
            pressed: down,
            repeat: false,
            modifiers,
        })
        .collect()
}

/// Help in the pseudo-locale on Windows with every row open and the first
/// row focused by Tab; that row's top there.
fn help_focused() -> (egui::Context, App, f32) {
    let (ctx, mut app) = on_help(System::Windows, Locale::Pseudo);
    open_every_row(&ctx, &mut app);
    let first = app.strings.label(help_view::SECTIONS[0].heading);
    tab_to(&ctx, &mut app, &first);
    let top = row_rect(&pass_of(&ctx, &mut app), &app, 0).top();
    (ctx, app, top)
}

#[test]
fn a_modified_arrow_does_not_scroll_help() {
    let (ctx, mut app, top) = help_focused();
    for modifiers in [egui::Modifiers::SHIFT, CMD] {
        let tree = key_then_settle(&ctx, &mut app, key_with(Key::ArrowDown, modifiers));
        assert_eq!(row_rect(&tree, &app, 0).top(), top, "{modifiers:?}");
    }
}

#[test]
fn left_and_right_keep_the_focus_on_the_help_row() {
    let (ctx, mut app, top) = help_focused();
    let first = app.strings.label(help_view::SECTIONS[0].heading);
    for pressed in [Key::ArrowLeft, Key::ArrowRight] {
        let tree = key_then_settle(&ctx, &mut app, key(pressed));
        assert_eq!(focused_name(&tree), Some(first.clone()), "{pressed:?}");
        assert_eq!(row_rect(&tree, &app, 0).top(), top, "{pressed:?}");
    }
}

/// No arrow, Home or End moves the focus from one row to another: they
/// scroll the page (APG's accordion as it stands).
#[test]
fn no_arrow_moves_the_focus_between_rows() {
    let (ctx, mut app, _) = help_focused();
    let first = app.strings.label(help_view::SECTIONS[0].heading);
    let keys = [
        Key::ArrowDown,
        Key::ArrowRight,
        Key::ArrowUp,
        Key::ArrowLeft,
        Key::End,
        Key::Home,
    ];
    for pressed in keys {
        let tree = key_then_settle(&ctx, &mut app, key(pressed));
        assert_eq!(focused_name(&tree), Some(first.clone()), "{pressed:?}");
    }
}

/// Each row's node and each open paragraph's node lie inside the region's
/// node, so a screen reader reads the page as the region's content.
#[test]
fn the_help_region_contains_its_rows_and_open_paragraphs() {
    let (ctx, mut app) = on_help(System::Macos, Locale::En);
    let tree = open_every_row(&ctx, &mut app);
    let (region, _) = help_region(&tree, &app);
    let inside = reading_order(&tree, region);
    for index in 0..help_view::SECTIONS.len() {
        let (row, _) = help_row(&tree, &app, index);
        assert!(
            inside.contains(&row),
            "row {index} is not inside the region"
        );
    }
    for id in help_view::SECTIONS.iter().flat_map(|s| s.paragraphs) {
        let text = app.strings.label(id);
        let at = id_showing(&tree, &text).unwrap_or_else(|| panic!("no {id}"));
        assert!(inside.contains(&at), "{id} is not inside the region");
    }
}

/// Help in the pseudo-locale on a reading app with every row open but the
/// third, and the first row focused by Tab; then the refused Quit's dialog,
/// which takes the focus. The first row's id.
fn help_under_the_refusal(run: &mut Reading) -> egui::Id {
    run.app.strings = Strings::for_system(Locale::Pseudo, run.app.system);
    run.app.set_screen(&run.ctx, Screen::Help);
    open_every_row(&run.ctx, &mut run.app);
    ask_row(&run.ctx, &mut run.app, 2, egui::accesskit::Action::Collapse);
    let first = run.app.strings.label(help_view::SECTIONS[0].heading);
    tab_to(&run.ctx, &mut run.app, &first);
    let row = run.ctx.memory(|memory| memory.focused()).expect("no focus");
    run.quit(Some(true));
    shown_twice(&run.ctx, |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    row
}

/// `pressed` under the dialog with the focus put back on `row` just before
/// it. egui lets no focusable widget below a modal layer keep the focus:
/// creating one there calls `Memory::ignore_focus`, which drops it
/// (egui 0.37 `context.rs` l.1543-1546, `memory/mod.rs` l.946-951). So the
/// focus lasts into the pass only until the row's `ui.interact`: the
/// scrolling keys, read before the rows, still see it (and are refused by
/// `taken_keys`' own layer check), but Enter and Space never reach a
/// row's press. A test through this pins that behaviour (no key toggles a
/// row under the dialog), not `asked`'s layer guard, without which it
/// passes too. The settled tree.
fn key_on_a_row_under_the_dialog(run: &mut Reading, row: egui::Id, pressed: Key) -> Tree {
    run.ctx.memory_mut(|memory| memory.request_focus(row));
    assert_eq!(run.ctx.memory(|memory| memory.focused()), Some(row));
    assert!(
        run.app.refusal.is_some(),
        "the dialog went before {pressed:?}"
    );
    key_then_settle(&run.ctx, &mut run.app, key(pressed))
}

/// With a row focused under the refused Quit's dialog, Page Down scrolls
/// nothing behind it.
#[test]
fn keys_under_the_refusal_do_not_scroll_help() {
    let mut run = reading();
    let row = help_under_the_refusal(&mut run);
    let top = row_rect(&pass_of(&run.ctx, &mut run.app), &run.app, 0).top();
    for _ in 0..2 {
        let tree = key_on_a_row_under_the_dialog(&mut run, row, Key::PageDown);
        assert_eq!(row_rect(&tree, &run.app, 0).top(), top);
    }
}

/// Under the refused Quit's dialog nothing changes a row. The key half pins
/// a behaviour (egui drops the focus of a row below the dialog before its
/// press is read, see [`key_on_a_row_under_the_dialog`]), not `asked`'s
/// guard. The assistive
/// half pins the guard: egui filters no Click, Expand or Collapse by
/// layer, so each of the three is refused by `asked` alone, and each is
/// measured from the state it found and asserted on its own, so that
/// every one of them fails without the guard.
#[test]
fn under_the_refusal_dialog_no_key_and_no_accessibility_action_toggles_a_row() {
    use egui::accesskit::Action;
    let mut run = reading();
    let row = help_under_the_refusal(&mut run);
    let tree = pass_of(&run.ctx, &mut run.app);
    let states = open_states(&tree, &run.app);
    assert!(!states[2] && states[0] && states[1] && states[3]);
    let top = row_rect(&tree, &run.app, 0).top();
    for pressed in [Key::Enter, Key::Space, Key::PageDown] {
        let tree = key_on_a_row_under_the_dialog(&mut run, row, pressed);
        assert_eq!(open_states(&tree, &run.app), states, "{pressed:?}");
        assert_eq!(row_rect(&tree, &run.app, 0).top(), top, "{pressed:?}");
    }
    // Each act on a row of its own, so that what one unguarded act changed
    // cannot hide another: rows 1 and 3 are open (a Click or a Collapse
    // would close them), row 2 is closed (an Expand would open it).
    let mut changed = Vec::new();
    for (index, action) in [
        (1, Action::Click),
        (3, Action::Collapse),
        (2, Action::Expand),
    ] {
        let before = pass_of(&run.ctx, &mut run.app);
        let (was, was_top) = (
            open_states(&before, &run.app),
            row_rect(&before, &run.app, 0).top(),
        );
        let tree = ask_row(&run.ctx, &mut run.app, index, action);
        let moved = row_rect(&tree, &run.app, 0).top() != was_top;
        if open_states(&tree, &run.app) != was || moved {
            changed.push(action);
        }
    }
    assert!(changed.is_empty(), "acted on under the dialog: {changed:?}");
}

/// An assistive client's Expand opens a closed row and does nothing to an
/// open one; Collapse closes an open row and does nothing to a closed
/// one. No other row changes.
#[test]
fn an_accesskit_expand_opens_and_collapse_closes_once() {
    use egui::accesskit::Action;
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    let mut wanted = vec![false; 9];
    let steps = [
        (Action::Collapse, false),
        (Action::Expand, true),
        (Action::Expand, true),
        (Action::Collapse, false),
        (Action::Collapse, false),
    ];
    for (action, open) in steps {
        let tree = ask_row(&ctx, &mut app, 3, action);
        wanted[3] = open;
        assert_eq!(open_states(&tree, &app), wanted, "{action:?}");
    }
}

/// An assistive client's Click toggles the row once: not once more by
/// egui's own click for the same request.
#[test]
fn an_accesskit_click_toggles_once() {
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    let mut wanted = vec![false; 9];
    for open in [true, false, true] {
        let tree = ask_row(&ctx, &mut app, 3, egui::accesskit::Action::Click);
        wanted[3] = open;
        assert_eq!(open_states(&tree, &app), wanted);
    }
}

/// Enter on the focused first row after the wheel scrolled it out of view:
/// the row comes back into view in the same act that closes it.
#[test]
fn a_press_on_a_row_scrolled_out_of_view_brings_it_back_and_toggles_it() {
    let (ctx, mut app, _) = help_focused();
    let area = bounds(help_region(&pass_of(&ctx, &mut app), &app).1);
    let mut tree = pass_of(&ctx, &mut app);
    for _ in 0..10 {
        if row_rect(&tree, &app, 0).bottom() < area.top() {
            break;
        }
        frame(&ctx, wheel(-120.0), |ui| app.both(ui));
        tree = help_at_rest(&ctx, &mut app);
    }
    assert!(
        row_rect(&tree, &app, 0).bottom() < area.top(),
        "still in view"
    );
    let tree = key_then_settle(&ctx, &mut app, key(Key::Enter));
    assert!(!is_open(&tree, &app, 0));
    assert!(within(row_rect(&tree, &app, 0), area), "out of view");
}

/// A screen reader's Click, Expand or Collapse on the last row while it is
/// out of view, every other row open: each act brings the row into view.
#[test]
fn an_accessibility_action_on_a_row_out_of_view_brings_it_into_view() {
    use egui::accesskit::Action;
    let (ctx, mut app) = on_help(System::Windows, Locale::Pseudo);
    let tree = open_every_row(&ctx, &mut app);
    let area = bounds(help_region(&tree, &app).1);
    for (action, open) in [
        (Action::Collapse, false),
        (Action::Expand, true),
        (Action::Click, false),
    ] {
        let mut tree = pass_of(&ctx, &mut app);
        for _ in 0..40 {
            if within(row_rect(&tree, &app, 0), area) {
                break;
            }
            frame(&ctx, wheel(120.0), |ui| app.both(ui));
            tree = help_at_rest(&ctx, &mut app);
        }
        let last = row_rect(&tree, &app, LAST_SECTION);
        assert!(!within(last, area), "{action:?}: the last row is in view");
        let tree = ask_row(&ctx, &mut app, LAST_SECTION, action);
        assert_eq!(is_open(&tree, &app, LAST_SECTION), open, "{action:?}");
        let last = row_rect(&tree, &app, LAST_SECTION);
        assert!(within(last, area), "{action:?}: {last:?}");
    }
}

/// Every row open and the page at its end: a click closes the last row, the
/// page grows shorter and its scroll is clamped, so the rows move down
/// under the pointer; the next click at the same place acts on whatever
/// row is now under it, and on no other.
#[test]
fn closing_a_long_answer_at_the_end_clamps_the_scroll_and_the_next_click_acts_on_the_row_under_the_pointer()
 {
    let (ctx, mut app) = on_help(System::Windows, Locale::Pseudo);
    open_every_row(&ctx, &mut app);
    let mut tree = pass_of(&ctx, &mut app);
    for _ in 0..60 {
        let before = row_rect(&tree, &app, 0).top();
        frame(&ctx, wheel(-400.0), |ui| app.both(ui));
        tree = help_at_rest(&ctx, &mut app);
        if row_rect(&tree, &app, 0).top() == before {
            break;
        }
    }
    let at = row_rect(&tree, &app, LAST_SECTION).center();
    let before = row_rect(&tree, &app, LAST_SECTION).top();
    click(&ctx, at, |ui| app.both(ui));
    let tree = pass_of(&ctx, &mut app);
    assert!(!is_open(&tree, &app, LAST_SECTION));
    assert!(
        row_rect(&tree, &app, LAST_SECTION).top() > before,
        "no clamp"
    );
    let states = open_states(&tree, &app);
    let under = (0..help_view::SECTIONS.len()).find(|i| row_rect(&tree, &app, *i).contains(at));
    click(&ctx, at, |ui| app.both(ui));
    let tree = pass_of(&ctx, &mut app);
    for (index, (was, now)) in states.iter().zip(open_states(&tree, &app)).enumerate() {
        assert_eq!(*was != now, under == Some(index), "{index} {under:?}");
    }
}

/// The pseudo-locale's longest question wraps: the row grows past 46
/// points, and nothing is cut: the node's name is the whole question and
/// the painted text has more than one line.
#[test]
fn a_long_question_wraps_and_the_row_grows() {
    let (ctx, mut app) = on_help(System::Windows, Locale::Pseudo);
    let tree = pass_of(&ctx, &mut app);
    let longest = (0..help_view::SECTIONS.len())
        .max_by_key(|i| {
            app.strings
                .label(help_view::SECTIONS[*i].heading)
                .chars()
                .count()
        })
        .expect("sections");
    let name = app.strings.label(help_view::SECTIONS[longest].heading);
    let (_, node) = help_row(&tree, &app, longest);
    assert_eq!(node.label(), Some(name.as_str()));
    assert!(bounds(node).height() > tokens::size::ROW_MIN, "{name}");
    let painted = painted_texts(&tree, &name);
    assert!(
        painted.iter().any(|text| text.galley.rows.len() > 1),
        "{name}"
    );
    // It is laid out in the room `chevron_row` leaves its text: from the
    // row's padding to the gap before the chevron, never over it.
    use crate::window::info_view::CHEVRON;
    use crate::window::settings_view::BODY_END;
    let row = bounds(node);
    let left = row.left() + tokens::space::X4;
    let end = row.right() - tokens::space::X4 - CHEVRON - tokens::space::X1 - BODY_END;
    assert_eq!(painted.len(), 1, "{name}");
    let text = painted[0];
    let (begins, ends) = (
        text.pos.x + text.galley.rect.left(),
        text.pos.x + text.galley.rect.right(),
    );
    assert!((begins - left).abs() < 0.01, "{begins} {left}");
    assert!(ends <= end + 0.01, "{ends} past {end}");
}

/// Help opened, a row opened, the window hidden to the tray, the tray's
/// Open and then the bar's Help: the row is still open.
#[test]
fn hiding_the_window_keeps_the_open_rows() {
    let (ctx, mut app) = on_help(System::Macos, Locale::En);
    let record = tray_on(&mut app);
    open_row(&ctx, &mut app, 4);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    record.borrow_mut().queued.push(TrayEvent::Open);
    pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Main);
    press(&ctx, &mut app, "window-help");
    let tree = pass_of(&ctx, &mut app);
    let mut wanted = vec![false; 9];
    wanted[4] = true;
    assert_eq!(open_states(&tree, &app), wanted);
}

/// Help opened, a row opened, the window hidden, the tray's Help: the row
/// is still open.
#[test]
fn the_trays_help_keeps_the_rows_opened_before() {
    let (ctx, mut app) = on_help(System::Macos, Locale::En);
    let record = tray_on(&mut app);
    open_row(&ctx, &mut app, 5);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    record.borrow_mut().queued.push(TrayEvent::Help);
    pass_of(&ctx, &mut app);
    assert!(!app.hidden);
    assert_eq!(app.screen, Screen::Help);
    let tree = pass_of(&ctx, &mut app);
    let mut wanted = vec![false; 9];
    wanted[5] = true;
    assert_eq!(open_states(&tree, &app), wanted);
}

/// The open state is kept by the section's place, not by its text: a row
/// opened in English is open under its Korean question.
#[test]
fn a_change_of_language_keeps_the_open_rows() {
    let (ctx, mut app) = on_help(System::Macos, Locale::En);
    open_row(&ctx, &mut app, 3);
    app.strings = Strings::for_system(Locale::Ko, System::Macos);
    let tree = pass_of(&ctx, &mut app);
    let mut wanted = vec![false; 9];
    wanted[3] = true;
    assert_eq!(open_states(&tree, &app), wanted);
}

#[test]
fn leaving_help_and_coming_back_keeps_the_open_rows() {
    let (ctx, mut app) = on_help(System::Windows, Locale::En);
    open_row(&ctx, &mut app, 2);
    press(&ctx, &mut app, "window-back");
    assert_eq!(app.screen, Screen::Main);
    press(&ctx, &mut app, "window-help");
    let tree = pass_of(&ctx, &mut app);
    let mut wanted = vec![false; 9];
    wanted[2] = true;
    assert_eq!(open_states(&tree, &app), wanted);
}

// Frames the driver refuses (`Facts::refused_long`). Time is stepped per
// pass, 300 ms apart, and every pass follows a frame the loop composed, so
// the loop stays live by the window's status clock.

const BADGE_COVERED: &str = "state-badge-face-covered";
const BADGE_NOT_CONNECTED: &str = "state-badge-not-connected";

/// A shown window on a live loop with `readers`, kept while the count is
/// unknown, whose detector finds one face under a style that asks for no
/// landmarks: its own row is face covered.
///
/// The rig's wait on the reader count proves a loop start only for a known
/// count; an unknown count is also what the view reads before any start. So
/// this function returns only once the loop is running, which is after its
/// camera is open and a frame can be delivered.
fn one_face_run(readers: ReaderCount) -> Reading {
    let found = Found::OneFace {
        landmarker_asked: Arc::new(AtomicBool::new(false)),
    };
    let mosaic = styled(CoverStyle::Mosaic).pipeline(false);
    let run = reading_finding(mosaic, readers, true, found);
    assert!(
        run.app
            .keeper
            .wait_for_view(|view| view.phase == crate::keeper::Phase::Running, 100)
            .is_some(),
        "the loop never started"
    );
    run
}

/// The output thread's count of frames handed to the transport.
fn composed_frames(view: &crate::keeper::LoopView) -> u64 {
    view.status.map_or(0, |status| status.composed_frames)
}

/// Delivers a frame captured at `millis` and waits until the loop has
/// handed a frame composed after it to the transport, whatever the outcome.
fn composed_at(run: &Reading, millis: u64) {
    let before = composed_frames(&run.app.keeper.view());
    run.deliver(millis);
    let seen = run
        .app
        .keeper
        .wait_for_view(|view| composed_frames(view) > before, 50);
    assert!(seen.is_some(), "the loop composed nothing");
}

/// A drawn pass dated `at`; its tree.
fn tree_at(run: &mut Reading, at: Instant) -> Tree {
    frame(&run.ctx, Vec::new(), |ui| run.app.both_at(ui, at))
}

/// Pass times stepped 300 ms apart from a start, with the frame delivered
/// before each pass.
struct Stepped {
    start: Instant,
    millis: u64,
}

impl Stepped {
    fn new() -> Stepped {
        Stepped {
            start: Instant::now(),
            millis: 0,
        }
    }

    /// The next pass time, 300 ms after the last.
    fn next(&mut self) -> Instant {
        self.millis += 300;
        self.start + Duration::from_millis(self.millis)
    }

    /// Delivers a frame, then draws a pass 300 ms after the last; its tree.
    fn drawn(&mut self, run: &mut Reading) -> Tree {
        let at = self.next();
        composed_at(run, self.millis);
        tree_at(run, at)
    }

    /// Delivers a frame, then runs a logic-only pass of a hidden window
    /// 300 ms after the last.
    fn unseen(&mut self, run: &mut Reading) {
        let at = self.next();
        composed_at(run, self.millis);
        logic_at(&run.ctx, &mut run.app, Some(false), at);
    }

    /// Drawn passes until one reads face covered.
    fn until_covered(&mut self, run: &mut Reading) {
        for _ in 0..20 {
            let tree = self.drawn(run);
            if badge_is(run, &tree, BADGE_COVERED) {
                return;
            }
        }
        panic!("never covered");
    }
}

/// The badge of each of `n` drawn passes, in order.
fn badges(run: &mut Reading, time: &mut Stepped, n: usize) -> Vec<Option<String>> {
    (0..n).map(|_| badge_of(&time.drawn(run))).collect()
}

fn label(run: &Reading, id: &str) -> Option<String> {
    Some(run.app.strings.label(id))
}

/// Guards the fact against a reading keyed on "nothing sent": Garim's
/// Linux camera helper holds the device, every send answers `NotFeeding`
/// and no frame is refused. The window says what its picture is, and the
/// tray rests (nobody reads).
#[test]
fn resting_with_the_window_shown_keeps_the_pictures_row_and_the_tray_rests() {
    let mut run = one_face_run(ReaderCount::Known(0));
    let mut time = Stepped::new();
    time.until_covered(&mut run);
    let driver = run.fake_driver();
    driver.set_resting(true);
    driver.set_present(false);
    time.drawn(&mut run);
    driver.set_present(true);
    let covered = label(&run, BADGE_COVERED);
    assert!(
        badges(&mut run, &mut time, 10)
            .iter()
            .all(|b| *b == covered)
    );
    let resting = run.app.strings.label("state-badge-resting");
    assert_eq!(last(&run.record), Some((Glyph::HollowMask, resting)));
}

/// Guards the fact against a reading keyed on "nothing sent": every start
/// of the transport fails as on first setup while the driver is held back,
/// so every send answers `NotFeeding` and no frame is refused.
#[test]
fn a_transport_whose_starts_fail_keeps_the_pictures_row_past_the_bound() {
    let mut run = one_face_run(ReaderCount::Unknown);
    let mut time = Stepped::new();
    time.until_covered(&mut run);
    let driver = run.fake_driver();
    driver.set_start_fails(Some(StageError {
        stage: Stage::Output,
        recovery: Recovery::WaitForDevice,
    }));
    driver.set_present(false);
    time.drawn(&mut run);
    driver.set_present(true);
    let covered = label(&run, BADGE_COVERED);
    assert!(
        badges(&mut run, &mut time, 10)
            .iter()
            .all(|b| *b == covered)
    );
}

/// Guards the fact against a reading keyed on "nothing sent": no frame
/// arrives for 0.9 s and none is refused.
#[test]
fn a_late_loop_raises_no_row() {
    let mut run = one_face_run(ReaderCount::Unknown);
    let mut time = Stepped::new();
    time.until_covered(&mut run);
    let covered = label(&run, BADGE_COVERED);
    for _ in 0..3 {
        let at = time.next();
        assert_eq!(badge_of(&tree_at(&mut run, at)), covered);
    }
}

/// Guards the fact against a reading keyed on "nothing sent": the driver
/// goes away, so no frame is refused. In this rig the session stays
/// `Owner` and every start before a send fails, so each send answers
/// `NotFeeding` (not a send error, whose neutral frame would read 준비 중),
/// and the row stays the picture's own; never "not connected".
#[test]
fn a_driver_gone_raises_no_refusal_row() {
    let mut run = one_face_run(ReaderCount::Unknown);
    let mut time = Stepped::new();
    time.until_covered(&mut run);
    run.fake_driver().set_present(false);
    let covered = label(&run, BADGE_COVERED);
    let seen = badges(&mut run, &mut time, 10);
    assert!(seen.iter().all(|b| *b == covered), "{seen:?}");
}

/// Guards the fact against a send error read as a refusal: a failed
/// hand-off (`Retry`, as a present driver's) makes the output send the
/// neutral frame, whose row is "preparing", and it ends a run of
/// refusals, so the refusal row ("not connected") is never read, however
/// long the errors last. In the second half the switch is set before room
/// returns, so every hand-off after the refusals fails and none is taken.
/// The pass in which the first error happens still reads covered: its
/// preview was offered before the hand-off.
#[test]
fn send_errors_read_preparing_never_not_connected() {
    let mut run = one_face_run(ReaderCount::Unknown);
    let mut time = Stepped::new();
    time.until_covered(&mut run);
    let covered = label(&run, BADGE_COVERED);
    let preparing = label(&run, "state-badge-preparing");
    let failed = StageError {
        stage: Stage::Output,
        recovery: Recovery::Retry,
    };
    run.fake_driver().set_send_fails(Some(failed));
    // 3 s of errors: past the 2 s bound of the refusal row.
    let seen = badges(&mut run, &mut time, 10);
    assert_eq!(seen[0], covered, "{seen:?}");
    assert!(seen[1..].iter().all(|b| *b == preparing), "{seen:?}");
    run.fake_driver().set_send_fails(None);
    time.until_covered(&mut run);
    run.refuse_frames();
    // 0.9 s of refusals: under the bound.
    let seen = badges(&mut run, &mut time, 3);
    assert!(seen.iter().all(|b| *b == covered), "{seen:?}");
    run.fake_driver().set_send_fails(Some(failed));
    run.take_frames();
    // To 3.0 s after the first refusal.
    let seen = badges(&mut run, &mut time, 8);
    assert_eq!(seen[0], covered, "{seen:?}");
    assert!(seen[1..].iter().all(|b| *b == preparing), "{seen:?}");
}

#[test]
fn refusals_read_not_connected_after_two_seconds_and_covered_again_on_the_first_frame_taken() {
    let mut run = one_face_run(ReaderCount::Unknown);
    let mut time = Stepped::new();
    time.until_covered(&mut run);
    run.refuse_frames();
    // The first refusal is seen on the first of these passes; 2 s later is
    // the eighth's 2.1 s.
    let seen = badges(&mut run, &mut time, 10);
    let (covered, not_connected) = (label(&run, BADGE_COVERED), label(&run, BADGE_NOT_CONNECTED));
    assert!(seen[..7].iter().all(|b| *b == covered), "{seen:?}");
    assert!(seen[7..].iter().all(|b| *b == not_connected), "{seen:?}");
    run.take_frames();
    assert_eq!(badge_of(&time.drawn(&mut run)), covered);
}

#[test]
fn refusals_read_not_connected_on_the_tray_while_the_window_is_hidden() {
    let mut run = one_face_run(ReaderCount::Unknown);
    let mut time = Stepped::new();
    time.until_covered(&mut run);
    let hide = input(Some(true), true, Vec::new());
    let at = time.next();
    let _ = run.ctx.run_logic(&hide, |ctx| run.app.on_logic(ctx, at));
    assert!(run.app.hidden);
    run.refuse_frames();
    let covered = run.app.strings.label(BADGE_COVERED);
    for _ in 0..7 {
        time.unseen(&mut run);
        assert_eq!(last(&run.record), Some((Glyph::SolidMask, covered.clone())));
    }
    // From the first pass past 2 s (the eighth, at 2.1 s) on.
    let not_connected = run.app.strings.label(BADGE_NOT_CONNECTED);
    for _ in 0..3 {
        time.unseen(&mut run);
        let told = Some((Glyph::MaskWithDot, not_connected.clone()));
        assert_eq!(last(&run.record), told);
    }
}

/// Waits until a loop of a later generation than `after` runs and its
/// output has sent its first frame (so its virtual camera is in the slot).
fn await_sending(run: &Reading, after: Option<u64>) {
    await_view(run, |view| {
        after.is_none_or(|old| view.generation > old)
            && view.phase == crate::keeper::Phase::Running
            && view.status.is_some_and(|status| status.sent >= 1)
    });
}

/// The old loop ends inside a run of refusals; the new loop's first pass
/// sees a run as long or longer with the same run count, which only the
/// loop's own clock tells apart from the old one. The new loop's start is
/// held in the scripted source while the pass that asks for it runs, so
/// no pass sees the new loop before its run is that long.
#[test]
fn a_new_loop_does_not_inherit_a_run() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    steps.send(Step::Start).expect("sent");
    show(&mut run);
    await_sending(&run, None);
    let mut time = Stepped::new();
    run.refuse_frames();
    badges(&mut run, &mut time, 4);
    let old = run.app.keeper.view();
    let old_run = old.status.map(|s| (s.refused_runs, s.refused_in_run));
    assert!(old_run.is_some_and(|(runs, in_run)| runs == 1 && in_run >= 4));
    // Settings ends the window's demand; with no reader the loop stops.
    *run.count.lock().expect("the count") = ReaderCount::Known(0);
    run.app.set_screen(&run.ctx, Screen::Settings);
    let at = time.next();
    tree_at(&mut run, at);
    await_view(&run, |view| view.phase == crate::keeper::Phase::Idle);
    *run.count.lock().expect("the count") = ReaderCount::Known(1);
    run.app.set_screen(&run.ctx, Screen::Main);
    // More than 2 s after the old run was first seen; the start it asks
    // for waits for its step.
    let at = time.start + Duration::from_secs(10);
    tree_at(&mut run, at);
    await_start(&run, &starts, 2);
    steps.send(Step::Start).expect("sent");
    await_sending(&run, Some(old.generation));
    run.refuse_frames();
    time.millis = 10_000;
    for _ in 0..6 {
        composed_at(&run, time.millis);
        time.millis += 1;
    }
    let new = run.app.keeper.view().status;
    assert!(new.is_some_and(|s| s.refused_runs == 1 && s.refused_in_run >= 6));
    let seen = badges(&mut run, &mut time, 10);
    let not_connected = label(&run, BADGE_NOT_CONNECTED);
    assert!(seen[..7].iter().all(|b| *b != not_connected), "{seen:?}");
    assert_eq!(seen[9], not_connected, "{seen:?}");
}

// A Garim that cannot see Garim Camera restarts itself.

/// One call the restart's fake seam, or the keeper's reader-start switch,
/// received; in one list, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Call {
    Frontmost,
    Release,
    Retake,
    /// The launch, with the word it hands on.
    Launch(Handed),
    ReaderStarts(bool),
    /// Put in by a test between two passes.
    Pass,
}

/// What a test runs inside the fake release.
type Probe = Box<dyn Fn()>;

/// The restart's seam as a test scripts it: what is in front, whether a
/// release succeeds, what a try of the lock finds, and the launch's
/// answer, which comes only when the test gives it. Starts nothing.
#[derive(Clone)]
struct ScriptedRestart {
    calls: Rc<RefCell<Vec<Call>>>,
    front: Rc<Cell<Frontmost>>,
    released: Rc<Cell<bool>>,
    lock: Rc<Cell<Retake>>,
    answer: Rc<Cell<Option<Launch>>>,
    wake: Rc<RefCell<Option<Wake>>>,
    /// Run inside the release, before it returns.
    on_release: Rc<RefCell<Option<Probe>>>,
    /// The launch call panics.
    panics: Rc<Cell<bool>>,
    /// The launch call answers this itself, before it returns, as the
    /// real call does without a bundle and off macOS.
    answers_inside: Rc<Cell<Option<Launch>>>,
    /// What "Reduce motion" answers.
    reduce_motion: Rc<Cell<bool>>,
    /// How often "Reduce motion" was read; kept out of `calls`, whose
    /// order the restart's tests pin.
    motion_reads: Rc<Cell<usize>>,
}

impl ScriptedRestart {
    fn new() -> ScriptedRestart {
        ScriptedRestart {
            calls: Rc::default(),
            front: Rc::new(Cell::new(Frontmost::Clear)),
            released: Rc::new(Cell::new(true)),
            lock: Rc::new(Cell::new(Retake::Held)),
            answer: Rc::default(),
            wake: Rc::default(),
            on_release: Rc::default(),
            panics: Rc::default(),
            answers_inside: Rc::default(),
            reduce_motion: Rc::default(),
            motion_reads: Rc::default(),
        }
    }

    fn seam(&self, successor: bool) -> RestartSeam {
        let record = |calls: &Rc<RefCell<Vec<Call>>>| {
            let calls = Rc::clone(calls);
            move |call| calls.borrow_mut().push(call)
        };
        let (push, front) = (record(&self.calls), Rc::clone(&self.front));
        let frontmost = Box::new(move || {
            push(Call::Frontmost);
            front.get()
        });
        let (push, released) = (record(&self.calls), Rc::clone(&self.released));
        let probe = Rc::clone(&self.on_release);
        let release = Box::new(move || {
            push(Call::Release);
            if let Some(probe) = probe.borrow().as_ref() {
                probe();
            }
            released.get()
        });
        let (push, lock) = (record(&self.calls), Rc::clone(&self.lock));
        let retake = Box::new(move || {
            push(Call::Retake);
            lock.get()
        });
        let (push, kept, panics) = (
            record(&self.calls),
            Rc::clone(&self.wake),
            Rc::clone(&self.panics),
        );
        let (inside, given) = (Rc::clone(&self.answers_inside), Rc::clone(&self.answer));
        let launch = Box::new(move |handed, wake: Wake| {
            push(Call::Launch(handed));
            *kept.borrow_mut() = Some(Arc::clone(&wake));
            assert!(!panics.get(), "the launch call");
            if let Some(answer) = inside.get() {
                given.set(Some(answer));
                wake();
            }
        });
        let answer = Rc::clone(&self.answer);
        let (reduce, reads) = (
            Rc::clone(&self.reduce_motion),
            Rc::clone(&self.motion_reads),
        );
        RestartSeam {
            successor,
            frontmost,
            release,
            retake,
            launch,
            result: Box::new(move || answer.get()),
            reduce_motion: Box::new(move || {
                reads.set(reads.get() + 1);
                reduce.get()
            }),
        }
    }

    /// The system answers the launch: the answer is kept, then the wake
    /// the window gave runs.
    fn answer(&self, launch: Launch) {
        self.answer.set(Some(launch));
        let wake = self.wake.borrow().clone();
        if let Some(wake) = wake {
            wake();
        }
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }

    fn count(&self, wanted: fn(&Call) -> bool) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|call| wanted(call))
            .count()
    }

    fn launches(&self) -> usize {
        self.count(|call| matches!(call, Call::Launch(_)))
    }

    fn releases(&self) -> usize {
        self.count(|call| *call == Call::Release)
    }

    fn retakes(&self) -> usize {
        self.count(|call| *call == Call::Retake)
    }

    fn reads(&self) -> usize {
        self.count(|call| *call == Call::Frontmost)
    }
}

/// An app in the restart rig: its context, the scripted seam, the fake
/// driver setup, and the time its stepped passes count from.
struct Restarting {
    ctx: egui::Context,
    app: App,
    script: ScriptedRestart,
    driver: FakeDriverSetup,
    start: Instant,
}

/// `app` given the fake driver in `state`, unlisted, and the scripted
/// seam (a successor's when `successor`), with the keeper's reader-start
/// switch recorded in the seam's list.
fn restarting_on(
    ctx: egui::Context,
    mut app: App,
    state: DriverSetup,
    successor: bool,
) -> Restarting {
    let driver = driver_on(&ctx, &mut app, state, UNLISTED);
    let script = ScriptedRestart::new();
    app.restart_seam = script.seam(successor);
    let calls = Rc::clone(&script.calls);
    app.told_reader_starts = Some(Box::new(move |allowed| {
        calls.borrow_mut().push(Call::ReaderStarts(allowed));
    }));
    Restarting {
        ctx,
        app,
        script,
        driver,
        start: Instant::now(),
    }
}

/// An app with no camera in the restart state, no tray.
fn restarting() -> Restarting {
    restarting_on(
        themed(),
        app(System::Macos),
        DriverSetup::ApprovedNotVisible,
        false,
    )
}

/// The restart rig over a shown app whose loop runs and is kept while
/// its reader count is unknown (a tray, quit allowed), in the restart
/// state; the count's cell.
///
/// The rig's wait on the reader count proves a loop start only for a known
/// count; an unknown count is also what the view reads before any start.
/// The restart state ends the window's demand, and the keeper drops a
/// start whose demand ended before it began, so this waits for the loop to
/// run before the state is entered.
fn restarting_alive() -> (Restarting, Arc<Mutex<ReaderCount>>) {
    let run = reading_source(settings(), ReaderCount::Unknown, true);
    wait_for_phase(&run.app, crate::keeper::Phase::Running);
    let count = Arc::clone(&run.count);
    let rig = restarting_on(run.ctx, run.app, DriverSetup::ApprovedNotVisible, false);
    (rig, count)
}

impl Restarting {
    fn at(&self, ms: u64) -> Instant {
        self.start + Duration::from_millis(ms)
    }

    /// A drawn pass at `ms`, shown and focused; the commands it sent.
    fn drawn(&mut self, ms: u64) -> Vec<ViewportCommand> {
        self.drawn_as(ms, Some(true), Some(true))
    }

    /// A drawn pass at `ms` with the window's visibility and focus as the
    /// system reports them; the commands it sent.
    fn drawn_as(
        &mut self,
        ms: u64,
        visible: Option<bool>,
        focused: Option<bool>,
    ) -> Vec<ViewportCommand> {
        let at = self.at(ms);
        let app = &mut self.app;
        let input = input_focused(visible, false, focused, Vec::new());
        let mut output = self.ctx.run_ui(input, |ui| app.both_at(ui, at));
        output.textures_delta.clear();
        output
            .viewport_output
            .remove(&ViewportId::ROOT)
            .map(|viewport| viewport.commands)
            .unwrap_or_default()
    }

    /// A logic-only pass at `ms` with the window's visibility; the
    /// commands it sent.
    fn logic(&mut self, ms: u64, visible: Option<bool>) -> Vec<ViewportCommand> {
        let at = self.at(ms);
        let app = &mut self.app;
        let output = self
            .ctx
            .run_logic(&input(visible, false, Vec::new()), |ctx| {
                app.on_logic(ctx, at)
            });
        output
            .viewport_commands
            .get(&ViewportId::ROOT)
            .cloned()
            .unwrap_or_default()
    }

    /// Clicks the setup view's button named by `id`, the click's passes
    /// at `ms`.
    fn press(&mut self, id: &str, ms: u64) {
        let at = self.at(ms);
        let name = self.app.strings.label(id);
        let app = &mut self.app;
        let tree = frame(&self.ctx, Vec::new(), |ui| app.both_at(ui, at));
        let node = tree.named(&name).unwrap_or_else(|| panic!("no {id}"));
        let centre = bounds(node).center();
        click(&self.ctx, centre, |ui| app.both_at(ui, at));
    }

    /// The step the main screen shows now.
    fn step(&self) -> Option<SetupStep> {
        self.app.setup()
    }

    /// Fires on a shown, focused drawn pass at `ms` (the premise of the
    /// launch tests).
    fn fire(&mut self, ms: u64) -> Vec<ViewportCommand> {
        let sent = self.drawn(ms);
        assert_eq!(self.script.launches(), 1, "the premise: fired");
        assert_eq!(self.app.attempt, Attempt::Launching);
        sent
    }
}

const SCREEN_3: Option<SetupStep> = Some(SetupStep::Driver(DriverStep::RestartGarim));
const SCREEN_5: Option<SetupStep> = Some(SetupStep::Driver(DriverStep::RestartFailed));
const WAITING: Option<SetupStep> = Some(SetupStep::Checking);

/// Waits until the keeper reports `phase`.
fn wait_for_phase(app: &App, phase: crate::keeper::Phase) {
    let seen = app.keeper.wait_for_view(|view| view.phase == phase, 100);
    assert!(seen.is_some(), "the keeper never reached {phase:?}");
}

#[test]
fn the_restart_is_requested_exactly_once() {
    let mut rig = restarting();
    for ms in (0..12_000).step_by(500) {
        rig.drawn(ms);
    }
    assert_eq!(rig.script.launches(), 1);
    assert_eq!(rig.script.releases(), 1);
}

#[test]
fn restart_asks_while_hidden() {
    let mut rig = restarting();
    tray_on(&mut rig.app);
    rig.script.front.set(Frontmost::Busy);
    rig.logic(0, Some(true));
    let close = rig
        .ctx
        .run_logic(&input(Some(true), true, Vec::new()), |ctx| {
            rig.app.on_logic(ctx, rig.start);
        });
    drop(close);
    assert!(rig.app.hidden);
    rig.script.front.set(Frontmost::Clear);
    for ms in [100, 1_000, 2_000] {
        rig.logic(ms, Some(true));
        assert_eq!(rig.app.restart, Restart::Ask);
    }
    assert_eq!(rig.script.releases(), 0);
}

#[test]
fn restart_asks_while_minimised() {
    let mut rig = restarting();
    for ms in [0, 1_000, 2_000] {
        rig.logic(ms, Some(false));
        assert_eq!(rig.app.restart, Restart::Ask);
        assert_eq!(rig.step(), SCREEN_3);
    }
    assert_eq!(rig.script.releases(), 0);
}

#[test]
fn restart_asks_while_on_settings() {
    let mut rig = restarting();
    rig.app.set_screen(&rig.ctx, Screen::Settings);
    for ms in [0, 1_000, 2_000] {
        rig.drawn(ms);
        assert_eq!(rig.app.restart, Restart::Ask);
    }
    assert_eq!(rig.script.releases(), 0);
}

#[test]
fn it_fires_on_a_later_pass_when_the_window_is_shown_again() {
    let mut rig = restarting();
    rig.logic(0, Some(false));
    rig.logic(1_000, Some(false));
    assert_eq!(rig.script.releases(), 0);
    rig.drawn(2_000);
    assert_eq!(rig.script.launches(), 1);
}

#[test]
fn a_wait_for_the_loop_does_not_fire_after_the_window_is_hidden() {
    let (mut rig, count) = restarting_alive();
    rig.drawn(0);
    assert_eq!(rig.app.restart, Restart::Hold, "the premise: a loop runs");
    // Hidden to the tray while the loop stops.
    let close = rig
        .ctx
        .run_logic(&input(Some(true), true, Vec::new()), |ctx| {
            rig.app
                .on_logic(ctx, rig.start + Duration::from_millis(100));
        });
    drop(close);
    assert!(rig.app.hidden);
    *count.lock().expect("the count") = ReaderCount::Known(0);
    wait_for_phase(&rig.app, crate::keeper::Phase::Idle);
    for ms in [1_000, 2_000, 8_000] {
        rig.logic(ms, Some(true));
        assert_eq!(rig.app.restart, Restart::Ask);
    }
    assert_eq!(rig.script.releases(), 0);
}

#[test]
fn a_wait_for_the_loop_does_not_fire_with_system_settings_in_front() {
    let (mut rig, count) = restarting_alive();
    rig.drawn(0);
    assert_eq!(rig.app.restart, Restart::Hold, "the premise: a loop runs");
    rig.script.front.set(Frontmost::Busy);
    *count.lock().expect("the count") = ReaderCount::Known(0);
    wait_for_phase(&rig.app, crate::keeper::Phase::Idle);
    for ms in [1_000, 2_000, 8_000] {
        rig.drawn(ms);
        assert_eq!(rig.app.restart, Restart::Ask);
    }
    assert_eq!(rig.script.releases(), 0);
    // System Settings goes: it fires.
    rig.script.front.set(Frontmost::Clear);
    rig.drawn(9_000);
    assert_eq!(rig.script.launches(), 1);
}

#[test]
fn a_wait_is_dropped_when_the_camera_is_listed_and_a_later_loss_starts_afresh() {
    let (mut rig, _count) = restarting_alive();
    rig.drawn(0);
    assert_eq!(rig.app.hold_since, Some(rig.at(0)));
    rig.driver.set(DriverSetup::Approved, LISTED);
    rig.drawn(1_000);
    assert_eq!(rig.app.hold_since, None, "the state was left");
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    rig.drawn(10_000);
    assert_ne!(
        rig.app.keeper.view().phase,
        crate::keeper::Phase::Idle,
        "the premise: the loop lives"
    );
    assert_eq!(rig.app.hold_since, Some(rig.at(10_000)));
    assert_eq!(rig.app.restart, Restart::Hold, "not given up");
    assert_eq!(rig.app.attempt, Attempt::None);
}

#[test]
fn a_press_lasts_one_pass() {
    let (mut rig, count) = restarting_alive();
    rig.script.front.set(Frontmost::Busy);
    rig.drawn(0);
    assert_eq!(rig.step(), SCREEN_3);
    // The press passes the guard of what is in front, and holds for the
    // loop.
    rig.press(RESTART_BUTTON, 100);
    assert_eq!(rig.app.restart, Restart::Hold);
    assert_eq!(rig.script.releases(), 0);
    *count.lock().expect("the count") = ReaderCount::Known(0);
    wait_for_phase(&rig.app, crate::keeper::Phase::Idle);
    // The next passes are not pressed: System Settings in front asks.
    for ms in [200, 1_000] {
        rig.drawn(ms);
        assert_eq!(rig.app.restart, Restart::Ask);
    }
    assert_eq!(rig.script.releases(), 0);
}

#[test]
fn the_frontmost_application_is_read_once_a_pass() {
    let mut rig = restarting();
    rig.script.front.set(Frontmost::Busy);
    for ms in [0, 500, 1_000] {
        rig.drawn(ms);
        assert_eq!(rig.script.reads(), 1, "a drawn pass");
        rig.logic(ms + 100, Some(true));
        assert_eq!(rig.script.reads(), 2, "a logic-only pass");
        rig.script.calls.borrow_mut().clear();
    }
    // A pass with a press reads once too.
    rig.press(RESTART_BUTTON, 2_000);
    let passes = 4; // the pass that finds the button, and the click's three
    assert_eq!(rig.script.reads(), passes);
    assert_eq!(rig.script.launches(), 1);
}

#[test]
fn the_attempt_is_recorded_before_the_launch_call() {
    let mut rig = restarting();
    rig.script.panics.set(true);
    let pass = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rig.drawn(0)));
    assert!(pass.is_err(), "the premise: the launch was called");
    assert_eq!(rig.app.attempt, Attempt::Launching);
    assert_eq!(rig.app.launch_deadline, Some(rig.at(0) + LAUNCH_DEADLINE));
}

#[test]
fn the_first_pass_of_the_restart_state_tells_the_keeper_before_the_release() {
    let mut rig = restarting_on(themed(), app(System::Macos), DriverSetup::Approved, false);
    rig.driver.set(DriverSetup::Approved, LISTED);
    tray_on(&mut rig.app);
    rig.drawn(0);
    assert_eq!(rig.app.reader_starts_sent, Some(true), "the premise");
    // The main view's start (no camera) is over: the keeper is idle.
    assert!(rig.app.keeper.wait_for_turn(GUARD));
    rig.script.calls.borrow_mut().clear();
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    // The first pass ends the main view's demand and holds; the next fires.
    rig.drawn(1_000);
    rig.drawn(1_100);
    let calls = rig.script.calls();
    let told = calls.iter().position(|c| *c == Call::ReaderStarts(false));
    let released = calls.iter().position(|c| *c == Call::Release);
    assert!(told.is_some() && released.is_some(), "{calls:?}");
    assert!(told < released, "{calls:?}");
}

#[test]
fn the_keeper_never_sees_reader_starts_flip_within_a_pass() {
    let ctx = themed();
    let (mut app, count) = demanding_app();
    tray_on(&mut app);
    let mut rig = restarting_on(ctx, app, DriverSetup::Approved, false);
    rig.driver.set(DriverSetup::Approved, LISTED);
    rig.script.front.set(Frontmost::Busy);
    let states = [
        (DriverSetup::Approved, LISTED),
        (DriverSetup::ApprovedNotVisible, UNLISTED),
        (DriverSetup::ApprovedNotVisible, UNLISTED),
        (DriverSetup::Approved, LISTED),
        (DriverSetup::ApprovedNotVisible, UNLISTED),
    ];
    for (index, (state, listed)) in states.into_iter().enumerate() {
        rig.driver.set(state, listed);
        rig.script.calls.borrow_mut().push(Call::Pass);
        rig.logic(index as u64 * 1_000, Some(false));
        assert!(rig.app.keeper.wait_for_turn(GUARD));
    }
    let calls = rig.script.calls();
    for pass in calls.split(|call| *call == Call::Pass) {
        let told = pass
            .iter()
            .filter(|call| matches!(call, Call::ReaderStarts(_)))
            .count();
        assert!(told <= 1, "a flip within a pass: {calls:?}");
    }
    // A known reader in the state starts no loop.
    *count.lock().expect("the count") = ReaderCount::Known(1);
    for ms in [6_000, 7_000, 8_000] {
        rig.logic(ms, Some(false));
        assert!(rig.app.keeper.wait_for_turn(GUARD));
    }
    let view = rig.app.keeper.view();
    assert_eq!(
        view.readers,
        ReaderCount::Known(1),
        "the count was not seen"
    );
    assert_eq!(view.phase, crate::keeper::Phase::Idle);
    assert_eq!(view.generation, 0);
}

#[test]
fn in_the_restart_state_and_while_launching_the_keeper_allows_no_reader_start() {
    let mut rig = restarting_on(themed(), app(System::Macos), DriverSetup::Approved, false);
    rig.driver.set(DriverSetup::Approved, LISTED);
    tray_on(&mut rig.app);
    rig.drawn(0);
    assert_eq!(rig.app.reader_starts_sent, Some(true), "the ordinary rule");
    rig.script.front.set(Frontmost::Busy);
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    rig.drawn(1_000);
    assert_eq!(rig.app.reader_starts_sent, Some(false), "the state");
    // Left with no attempt: the ordinary rule again.
    rig.driver.set(DriverSetup::Approved, LISTED);
    rig.drawn(2_000);
    assert_eq!(rig.app.reader_starts_sent, Some(true), "left");
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    rig.script.front.set(Frontmost::Clear);
    assert!(rig.app.keeper.wait_for_turn(GUARD));
    // The first pass after the main view ends its demand and holds.
    rig.drawn(2_500);
    assert_eq!(rig.app.reader_starts_sent, Some(false), "the state");
    rig.fire(3_000);
    for ms in [3_500, 4_000] {
        rig.logic(ms, Some(false));
        assert_eq!(rig.app.reader_starts_sent, Some(false), "launching");
    }
    // A failure with the lock retaken: the ordinary rule again.
    rig.script.lock.set(Retake::Taken);
    rig.script.answer(Launch::Refused);
    rig.logic(4_500, Some(false));
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert_eq!(rig.app.reader_starts_sent, Some(true), "failed");
}

#[test]
fn the_hold_clock_starts_at_the_first_pass_of_the_restart_state() {
    let (mut rig, _count) = restarting_alive();
    rig.driver.set(DriverSetup::Approved, LISTED);
    // Ten seconds of a running loop before the state.
    for ms in (0..=10_000).step_by(1_000) {
        rig.drawn(ms);
    }
    assert_eq!(rig.app.hold_since, None);
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    rig.drawn(10_500);
    assert_eq!(rig.app.hold_since, Some(rig.at(10_500)));
    assert_eq!(rig.app.restart, Restart::Hold);
    assert_eq!(rig.app.attempt, Attempt::None);
}

#[test]
fn the_hold_clock_is_not_reset_by_passes_with_frontmost_unknown_or_busy() {
    let (mut rig, _count) = restarting_alive();
    rig.drawn(0);
    assert_eq!(rig.app.restart, Restart::Hold);
    for (ms, front) in [(2_000, Frontmost::Busy), (3_000, Frontmost::Unknown)] {
        rig.script.front.set(front);
        rig.drawn(ms);
        assert_eq!(rig.app.restart, Restart::Ask, "{front:?}");
        assert_eq!(rig.app.hold_since, Some(rig.at(0)), "{front:?}");
    }
    rig.script.front.set(Frontmost::Clear);
    assert_ne!(
        rig.app.keeper.view().phase,
        crate::keeper::Phase::Idle,
        "the premise: the loop lives"
    );
    rig.drawn(5_001);
    assert_eq!(rig.app.restart, Restart::GiveUp);
}

#[test]
fn a_loop_that_does_not_stop_in_time_fails_the_attempt_without_a_launch() {
    let (mut rig, _count) = restarting_alive();
    rig.drawn(0);
    rig.drawn(4_000);
    assert_eq!(rig.app.restart, Restart::Hold);
    assert_ne!(
        rig.app.keeper.view().phase,
        crate::keeper::Phase::Idle,
        "the premise: the loop lives"
    );
    rig.drawn(5_001);
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert_eq!(rig.step(), SCREEN_5);
    rig.drawn(6_000);
    assert_eq!(rig.step(), SCREEN_5);
    assert_eq!(rig.script.releases(), 0);
    assert_eq!(rig.script.launches(), 0);
}

/// The restart rig on an app whose settings are saved to `path`.
fn restarting_saved(path: &Path, state: DriverSetup) -> Restarting {
    let app = saving(UserSettings::default(), Some(path.to_path_buf()));
    let rig = restarting_on(themed(), app, state, false);
    let listed = if state == DriverSetup::Approved {
        LISTED
    } else {
        UNLISTED
    };
    rig.driver.set(state, listed);
    rig
}

/// Records, inside the release, what the settings file holds then.
fn file_at_release(rig: &Restarting, path: &Path) -> Rc<RefCell<Option<Option<UserSettings>>>> {
    let seen: Rc<RefCell<Option<Option<UserSettings>>>> = Rc::default();
    let (sink, path) = (Rc::clone(&seen), path.to_path_buf());
    *rig.script.on_release.borrow_mut() = Some(Box::new(move || {
        *sink.borrow_mut() = Some(written(&path));
    }));
    seen
}

#[test]
fn settings_are_flushed_before_the_release_and_nothing_writes_after() {
    let scratch = Scratch::new("restart-flush");
    let path = scratch.file();
    let mut rig = restarting_saved(&path, DriverSetup::Approved);
    let record = tray_on(&mut rig.app);
    rig.drawn(0);
    // The main view's start (no camera) is over: the keeper is idle.
    assert!(rig.app.keeper.wait_for_turn(GUARD));
    let first = styled(CoverStyle::Emoji);
    rig.app.choose(first, rig.at(0));
    let seen = file_at_release(&rig, &path);
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    // The first pass after the main view flushes, ends its demand and
    // holds; the next fires.
    rig.drawn(50);
    assert_eq!(rig.script.releases(), 0);
    rig.fire(100);
    assert_eq!(
        *seen.borrow(),
        Some(Some(first)),
        "flushed before the release"
    );
    // After the release: a choice, its due time, the tray's items, a hide
    // and the exit write nothing.
    let second = styled(CoverStyle::Mosaic);
    rig.app.choose(second, rig.at(200));
    for event in [TrayEvent::Settings, TrayEvent::Open] {
        record.borrow_mut().queued.push(event);
    }
    rig.logic(2_000, Some(false));
    let close = rig
        .ctx
        .run_logic(&input(Some(false), true, Vec::new()), |ctx| {
            rig.app
                .on_logic(ctx, rig.start + Duration::from_millis(2_100));
        });
    drop(close);
    eframe::App::on_exit(&mut rig.app, None);
    assert_eq!(written(&path), Some(first));
}

#[test]
fn a_choice_made_after_the_first_flush_is_written_before_the_fire() {
    let scratch = Scratch::new("restart-later-choice");
    let path = scratch.file();
    let mut rig = restarting_saved(&path, DriverSetup::ApprovedNotVisible);
    rig.script.front.set(Frontmost::Busy);
    rig.drawn(0);
    let later = styled(CoverStyle::Emoji);
    rig.app.choose(later, rig.at(100));
    let seen = file_at_release(&rig, &path);
    rig.script.front.set(Frontmost::Clear);
    // Unsaved: the rule asks until the write has been made.
    rig.drawn(200);
    assert_eq!(rig.app.restart, Restart::Ask);
    assert_eq!(rig.script.releases(), 0);
    rig.drawn(700);
    rig.drawn(800);
    assert_eq!(rig.script.launches(), 1);
    assert_eq!(*seen.borrow(), Some(Some(later)));
}

#[test]
fn a_press_fires_with_an_unsaved_choice_and_writes_nothing_after_the_release() {
    let scratch = Scratch::new("restart-press-unsaved");
    let path = scratch.file();
    block(&path);
    let mut rig = restarting_saved(&path, DriverSetup::ApprovedNotVisible);
    rig.app.choose(styled(CoverStyle::Emoji), rig.at(0));
    rig.drawn(0);
    rig.drawn(1_000);
    assert_eq!(rig.app.restart, Restart::Ask, "the premise: unsaved");
    rig.press(RESTART_BUTTON, 1_100);
    assert_eq!(rig.script.launches(), 1);
    unblock(&path);
    rig.logic(3_000, Some(false));
    eframe::App::on_exit(&mut rig.app, None);
    assert_eq!(written(&path), None);
}

#[test]
fn a_sealed_writer_keeps_what_it_owes_and_writes_it_when_the_seal_is_lifted() {
    let scratch = Scratch::new("restart-sealed");
    let path = scratch.file();
    let mut rig = restarting_saved(&path, DriverSetup::ApprovedNotVisible);
    rig.app.guide = GuideState::from(crate::settings::Guide::Pending);
    rig.fire(0);
    let chosen = styled(CoverStyle::Emoji);
    rig.app.choose(chosen, rig.at(100));
    // A reader seen while sealed: the guide's own write.
    rig.app.guide.seen(Readers::Reading, Some(&path));
    rig.logic(1_000, Some(false));
    assert_eq!(written(&path), None, "written while sealed");
    assert!(rig.app.saved.unsaved && rig.app.guide.owed);
    rig.script.lock.set(Retake::Taken);
    rig.script.answer(Launch::Refused);
    rig.logic(1_100, Some(false));
    assert_eq!(rig.app.attempt, Attempt::Failed);
    rig.logic(1_200, Some(false));
    assert_eq!(written(&path), Some(chosen), "the owed choice");
    eframe::App::on_exit(&mut rig.app, None);
    assert_eq!(
        crate::settings::load_guide(&path),
        crate::settings::Guide::Done
    );
}

#[test]
fn nothing_is_written_after_the_release_even_when_on_exit_flushes() {
    let scratch = Scratch::new("restart-exit");
    let path = scratch.file();
    let mut rig = restarting_saved(&path, DriverSetup::ApprovedNotVisible);
    rig.app.guide = GuideState::from(crate::settings::Guide::Pending);
    rig.fire(0);
    rig.app.choose(styled(CoverStyle::Emoji), rig.at(100));
    rig.app.guide.seen(Readers::Reading, Some(&path));
    eframe::App::on_exit(&mut rig.app, None);
    assert_eq!(written(&path), None);
    assert!(!path.exists());
}

#[test]
fn the_lock_is_released_before_the_launch() {
    let mut rig = restarting();
    rig.fire(0);
    let calls = rig.script.calls();
    let released = calls.iter().position(|c| *c == Call::Release);
    let launched = calls.iter().position(|c| matches!(c, Call::Launch(_)));
    assert!(released.is_some() && released < launched, "{calls:?}");
    assert_eq!(rig.script.retakes(), 0, "{calls:?}");
}

#[test]
fn a_failed_release_retakes_once_and_fails_the_attempt() {
    let mut rig = restarting();
    rig.script.released.set(false);
    rig.script.lock.set(Retake::Taken);
    let told = animations_on(&mut rig.app);
    let sent = rig.drawn(0);
    assert_eq!(rig.script.releases(), 1);
    assert_eq!(rig.script.retakes(), 1);
    assert_eq!(rig.script.launches(), 0);
    assert!(!rig.app.quitting);
    assert!(!sent.contains(&ViewportCommand::Close), "{sent:?}");
    assert!(!sent.contains(&ViewportCommand::Visible(false)), "{sent:?}");
    assert!(told.borrow().is_empty(), "{:?}", told.borrow());
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert!(!rig.app.saved.sealed, "the seal is lifted");
    rig.drawn(500);
    assert_eq!(rig.step(), SCREEN_5);
    assert_eq!(rig.script.retakes(), 1);
}

/// The release failed and the lock is another's or could not be tried:
/// Garim quits, and the window is hidden in the firing pass, with the
/// animation off, before the close.
#[test]
fn a_restart_that_quits_after_a_failed_release_hides_in_the_same_pass() {
    for lock in [Retake::Held, Retake::Unavailable] {
        let mut rig = restarting();
        rig.script.released.set(false);
        rig.script.lock.set(lock);
        let told = animations_on(&mut rig.app);
        let sent = rig.drawn(0);
        assert_eq!(rig.script.releases(), 1, "{lock:?}");
        assert_eq!(rig.script.retakes(), 1, "{lock:?}");
        assert_eq!(rig.script.launches(), 0, "{lock:?}");
        assert!(rig.app.quitting, "{lock:?}");
        let hidden = sent
            .iter()
            .position(|c| *c == ViewportCommand::Visible(false));
        let closed = sent.iter().position(|c| *c == ViewportCommand::Close);
        assert!(hidden.is_some() && hidden < closed, "{lock:?}: {sent:?}");
        told_as_sent(&told, &sent, &[false]);
    }
}

#[test]
fn a_reported_launch_with_the_lock_held_by_another_quits() {
    let mut rig = restarting();
    rig.fire(0);
    rig.script.lock.set(Retake::Held);
    rig.script.answer(Launch::Launched);
    let told = animations_on(&mut rig.app);
    let sent = rig.logic(200, Some(false));
    assert_eq!(rig.script.retakes(), 1);
    assert!(rig.app.quitting);
    assert!(sent.contains(&ViewportCommand::Close));
    assert!(sent.contains(&ViewportCommand::Visible(false)), "{sent:?}");
    assert_eq!(*told.borrow(), [false]);
}

#[test]
fn a_reported_launch_with_the_lock_free_keeps_the_lock_and_shows_the_failed_screen() {
    let mut rig = restarting();
    rig.fire(0);
    rig.script.lock.set(Retake::Taken);
    rig.script.answer(Launch::Launched);
    rig.logic(200, Some(false));
    assert_eq!(rig.script.retakes(), 1);
    assert!(!rig.app.quitting);
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert_eq!(rig.step(), SCREEN_5);
}

#[test]
fn the_lock_is_tried_once_per_attempt() {
    for lock in [Retake::Taken, Retake::Held] {
        let mut rig = restarting();
        rig.fire(0);
        rig.script.lock.set(lock);
        rig.script.answer(Launch::Launched);
        for ms in (100..12_000).step_by(700) {
            rig.logic(ms, Some(false));
        }
        assert_eq!(rig.script.retakes(), 1, "{lock:?}");
        assert_eq!(rig.script.launches(), 1, "{lock:?}");
    }
}

#[test]
fn a_refused_launch_with_the_lock_free_shows_the_failed_screen() {
    let mut rig = restarting();
    rig.fire(0);
    rig.script.lock.set(Retake::Taken);
    rig.script.answer(Launch::Refused);
    rig.logic(50, Some(false));
    assert_eq!(rig.script.retakes(), 1, "a refusal is not believed either");
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert_eq!(rig.step(), SCREEN_5);
    assert!(!rig.app.quitting);
}

#[test]
fn a_late_launch_tries_the_lock_at_the_deadline() {
    let mut rig = restarting();
    rig.fire(0);
    let repaints = repaints(&rig.ctx);
    for ms in [100, 1_000, 4_999] {
        rig.logic(ms, Some(false));
        assert_eq!(rig.script.retakes(), 0, "before the deadline");
        assert_eq!(rig.step(), WAITING);
    }
    assert!(asked(&repaints, REPAINT), "a pass is asked for");
    rig.logic(5_000, Some(false));
    assert_eq!(rig.script.retakes(), 1);
    assert!(rig.app.quitting, "held: another Garim runs");
}

#[test]
fn a_success_after_the_deadline_changes_nothing_and_launches_nothing() {
    let mut rig = restarting();
    rig.fire(0);
    rig.script.lock.set(Retake::Taken);
    rig.logic(5_000, Some(false));
    assert_eq!(rig.app.attempt, Attempt::Failed);
    rig.script.answer(Launch::Launched);
    for ms in [5_100, 6_000, 20_000] {
        rig.drawn(ms);
    }
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert_eq!(rig.script.retakes(), 1);
    assert_eq!(rig.script.launches(), 1);
    assert!(!rig.app.quitting);
    assert_eq!(rig.step(), SCREEN_5);
}

#[test]
fn a_failed_launch_does_not_retry_by_itself_nor_on_a_press() {
    let mut rig = restarting();
    rig.fire(0);
    rig.script.lock.set(Retake::Taken);
    rig.script.answer(Launch::Refused);
    for ms in [100, 1_000, 10_000, 60_000] {
        rig.drawn(ms);
    }
    assert_eq!(rig.script.launches(), 1);
    // The rule run as a press would run it.
    let ctx = rig.ctx.clone();
    rig.app.press_restart(&ctx, rig.at(61_000));
    assert_eq!(rig.script.launches(), 1);
    // Screen 5's button quits.
    rig.press(QUIT_GARIM, 62_000);
    assert!(rig.app.quitting);
    assert_eq!(rig.script.launches(), 1);
    assert_eq!(rig.script.releases(), 1);
}

#[test]
fn a_lock_unavailable_at_the_try_quits() {
    let mut rig = restarting();
    rig.fire(0);
    rig.script.lock.set(Retake::Unavailable);
    rig.script.answer(Launch::Launched);
    let sent = rig.logic(100, Some(false));
    assert!(rig.app.quitting);
    assert!(sent.contains(&ViewportCommand::Close));
}

#[test]
fn the_old_window_is_hidden_at_the_launch_and_shown_again_on_a_failure() {
    for focused in [Some(true), Some(false)] {
        let mut rig = restarting();
        let sent = rig.drawn_as(0, Some(true), focused);
        assert_eq!(rig.script.launches(), 1, "{focused:?}");
        assert!(
            sent.contains(&ViewportCommand::Visible(false)),
            "{focused:?}"
        );
        assert!(!sent.contains(&ViewportCommand::Close), "{focused:?}");
        let front = focused == Some(true);
        let handed = if front { Handed::Front } else { Handed::Back };
        assert!(rig.script.calls().contains(&Call::Launch(handed)));
        assert!(!rig.app.hidden, "not the tray's hiding");
        rig.script.lock.set(Retake::Taken);
        rig.script.answer(Launch::Refused);
        let sent = rig.logic(100, Some(false));
        assert!(
            sent.contains(&ViewportCommand::Visible(true)),
            "{focused:?}"
        );
        assert_eq!(sent.contains(&ViewportCommand::Focus), front, "{focused:?}");
    }
}

#[test]
fn while_launching_tray_open_settings_help_and_reopen_do_nothing_and_quit_quits() {
    let mut rig = restarting();
    let record = tray_on(&mut rig.app);
    let reopen = opened_again_on(&mut rig.app);
    rig.fire(0);
    for event in [TrayEvent::Open, TrayEvent::Settings, TrayEvent::Help] {
        record.borrow_mut().queued.push(event);
        let sent = rig.logic(100, Some(false));
        assert!(!brought_forward(&sent), "{event:?}");
        assert!(!sent.contains(&ViewportCommand::Visible(true)), "{event:?}");
        assert_eq!(rig.app.screen, Screen::Main, "{event:?}");
    }
    reopen.send(()).expect("the notice");
    let sent = rig.logic(200, Some(false));
    assert!(!sent.contains(&ViewportCommand::Visible(true)));
    assert_eq!(rig.app.attempt, Attempt::Launching);
    record.borrow_mut().queued.push(TrayEvent::Quit);
    let sent = rig.logic(300, Some(false));
    assert!(rig.app.quitting);
    assert!(sent.contains(&ViewportCommand::Close));
}

#[test]
fn while_launching_no_loop_is_asked_for_even_if_the_camera_is_listed() {
    let ctx = themed();
    let (app, starts) = counted(System::Macos);
    let mut rig = restarting_on(ctx, app, DriverSetup::ApprovedNotVisible, false);
    rig.fire(0);
    rig.driver.set(DriverSetup::Approved, LISTED);
    for ms in [100, 200, 1_000, 2_000] {
        rig.drawn(ms);
        assert!(!rig.app.wanted(Some(true)));
        assert!(rig.app.keeper.wait_for_turn(GUARD));
    }
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

#[test]
fn a_result_is_acted_on_after_the_state_left_and_a_failure_then_shows_the_main_view() {
    let ctx = themed();
    let (app, starts) = counted(System::Macos);
    let mut rig = restarting_on(ctx, app, DriverSetup::ApprovedNotVisible, false);
    rig.fire(0);
    rig.driver.set(DriverSetup::Approved, LISTED);
    rig.drawn(100);
    assert_eq!(rig.step(), None, "the state was left");
    rig.script.lock.set(Retake::Taken);
    rig.script.answer(Launch::Refused);
    rig.drawn(200);
    assert_eq!(rig.script.retakes(), 1);
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert_eq!(rig.step(), None, "the main view, not screen 5");
    rig.drawn(300);
    assert!(rig.app.wanted(Some(true)));
    assert_eq!(settle(&rig.app, &starts, 1), 1, "the main view's start");
}

/// A successor sees screen 4 and never restarts, whatever the facts.
#[test]
fn a_successor_shows_still_missing_and_launches_nothing() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    for ms in [0, 1_000, 2_000] {
        rig.drawn(ms);
        assert_eq!(rig.step(), STILL_MISSING);
    }
    rig.reach_step_two(3_000);
    assert_eq!(rig.script.reads(), 0, "nothing in front is asked");
    assert_eq!(rig.script.releases(), 0);
    assert_eq!(rig.script.launches(), 0);
    rig.press(QUIT_GARIM, 4_000);
    assert!(rig.app.quitting);
}

/// The examples' successor seam is `never()`'s but for the flag: the same
/// inert answers, nothing released, launched or read as clear.
#[test]
fn never_as_successor_differs_from_never_only_in_the_flag() {
    let (mut never, mut successor) = (RestartSeam::never(), RestartSeam::never_as_successor());
    assert!(!never.successor);
    assert!(successor.successor);
    for seam in [&mut never, &mut successor] {
        assert_eq!((seam.frontmost)(), Frontmost::Unknown);
        assert!(!(seam.release)());
        assert_eq!((seam.retake)(), Retake::Taken);
        assert_eq!((seam.result)(), None);
        assert!(!(seam.reduce_motion)());
        (seam.launch)(Handed::Front, Arc::new(|| panic!("a wake")));
        assert_eq!((seam.result)(), None, "a launch answered");
    }
}

// An update's start: what an unseen one shows, and the readers' hold.

/// The readers' hold's bound in the tests, on every system (the product's
/// is [`READER_HOLD_BOUND`]).
const TEST_HOLD: Duration = Duration::from_secs(60);

/// The bound in milliseconds, for the rig's pass times.
const TEST_HOLD_MS: u64 = 60_000;

/// The restart rig in `state` for an update start `start` (`None`: a plain
/// start), a tray present, the readers' hold bounded by [`TEST_HOLD`].
/// `unseen` makes it as the start with no window will: hidden, its window
/// never shown; its passes then report the window not visible.
fn update_start_on(state: DriverSetup, start: Option<UpdateStart>, unseen: bool) -> Restarting {
    let mut rig = restarting_on(themed(), app(System::Macos), state, false);
    tray_on(&mut rig.app);
    rig.app.update_start = start;
    rig.app.ever_shown = !unseen;
    rig.app.hidden = unseen;
    rig.app.reader_hold_bound = Some(TEST_HOLD);
    rig
}

/// An unattended update start in `state` whose window was never shown.
fn unseen_on(state: DriverSetup) -> Restarting {
    update_start_on(state, Some(UpdateStart::Unattended), true)
}

/// The successor of an unseen update start: hidden, never shown, marked
/// silent, in the restart state.
fn silent_successor() -> Restarting {
    let mut rig = restarting_on(
        themed(),
        app(System::Macos),
        DriverSetup::ApprovedNotVisible,
        true,
    );
    tray_on(&mut rig.app);
    rig.app.silent_successor = true;
    rig.app.ever_shown = false;
    rig.app.hidden = true;
    rig
}

/// The commands of a show nobody asked for: the window comes back, in
/// order, and takes no focus.
fn shown_unasked(sent: &[ViewportCommand]) -> bool {
    let minimised = sent
        .iter()
        .position(|c| *c == ViewportCommand::Minimized(false));
    let visible = sent
        .iter()
        .position(|c| *c == ViewportCommand::Visible(true));
    minimised.is_some() && minimised < visible && !sent.contains(&ViewportCommand::Focus)
}

/// Whether `sent` makes the window visible.
fn shows_window(sent: &[ViewportCommand]) -> bool {
    sent.contains(&ViewportCommand::Visible(true))
}

#[test]
fn an_update_start_that_is_blind_restarts_once_with_no_window() {
    let mut rig = unseen_on(DriverSetup::ApprovedNotVisible);
    for ms in (0..3_000).step_by(500) {
        let sent = rig.logic(ms, Some(false));
        assert!(!shows_window(&sent), "{ms}: {sent:?}");
    }
    assert_eq!(rig.script.launches(), 1);
    assert!(
        rig.script
            .calls()
            .contains(&Call::Launch(Handed::BackSilent))
    );
    assert!(!rig.app.ever_shown);
}

#[test]
fn an_update_start_restarted_once_never_restarts_again() {
    let mut rig = silent_successor();
    for ms in [0, 1_000, 2_000] {
        rig.logic(ms, Some(false));
        assert_eq!(rig.app.restart, Restart::StillMissing);
    }
    assert_eq!(rig.script.launches(), 0);
    assert_eq!(rig.script.releases(), 0);
}

#[test]
fn a_blind_restarted_one_after_an_update_shows_its_window() {
    let mut rig = silent_successor();
    let sent = rig.logic(0, Some(false));
    assert!(shown_unasked(&sent), "{sent:?}");
    assert!(rig.app.ever_shown);
    assert!(!rig.app.hidden);
    assert_eq!(rig.step(), STILL_MISSING);
    // Shown once: later passes send it again no more.
    let sent = rig.logic(1_000, Some(true));
    assert!(!shows_window(&sent), "{sent:?}");
}

#[test]
fn an_unattended_start_that_must_ask_shows_its_window() {
    let mut rig = unseen_on(DriverSetup::ApprovedNotVisible);
    rig.script.front.set(Frontmost::Busy);
    let sent = rig.logic(0, Some(false));
    assert_eq!(rig.app.restart, Restart::Ask);
    assert!(shown_unasked(&sent), "{sent:?}");
    assert!(rig.app.ever_shown);
    assert_eq!(rig.step(), SCREEN_3);
    // The twin: an ordinary hidden start asks too, and shows nothing.
    let mut twin = update_start_on(DriverSetup::ApprovedNotVisible, None, false);
    twin.app.hidden = true;
    let sent = twin.logic(0, Some(false));
    assert_eq!(twin.app.restart, Restart::Ask);
    assert!(!shows_window(&sent), "{sent:?}");
}

#[test]
fn an_unattended_start_that_gives_up_shows_its_window() {
    let (mut rig, _count) = restarting_alive();
    rig.app.update_start = Some(UpdateStart::Unattended);
    rig.app.ever_shown = false;
    rig.app.hidden = true;
    rig.app.reader_hold_bound = Some(TEST_HOLD);
    let sent = rig.logic(0, Some(false));
    assert_eq!(rig.app.restart, Restart::Hold, "the premise: a loop runs");
    assert!(!shows_window(&sent), "{sent:?}");
    assert_ne!(
        rig.app.keeper.view().phase,
        crate::keeper::Phase::Idle,
        "the premise: the loop lives"
    );
    let sent = rig.logic(5_001, Some(false));
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert!(shown_unasked(&sent), "{sent:?}");
    assert_eq!(rig.step(), SCREEN_5);
    assert_eq!(rig.script.launches(), 0);
}

#[test]
fn an_unattended_start_whose_launch_failed_shows_its_window() {
    let mut rig = unseen_on(DriverSetup::ApprovedNotVisible);
    rig.logic(0, Some(false));
    assert_eq!(rig.script.launches(), 1, "the premise: fired");
    rig.script.lock.set(Retake::Taken);
    rig.script.answer(Launch::Refused);
    let sent = rig.logic(100, Some(false));
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert!(shown_unasked(&sent), "{sent:?}");
    assert!(rig.app.ever_shown);
    assert!(!rig.app.hidden);
    assert_eq!(rig.step(), SCREEN_5);
}

#[test]
fn an_unseen_start_whose_set_up_needs_the_user_shows_its_window() {
    use DriverSetup as D;
    for (state, step, title) in [
        (D::AwaitingApproval, DriverStep::SwitchOn, SWITCH_ON_TITLE),
        (
            D::AfterRestart,
            DriverStep::RestartMac,
            "setup-restart-mac-title",
        ),
        (
            D::Failed(SetupFailure::NotInstalledBundle),
            DriverStep::MoveToApplications,
            "setup-move-title",
        ),
        (
            D::Failed(SetupFailure::BlockedByPolicy),
            DriverStep::Blocked,
            "setup-blocked-title",
        ),
        (
            D::Failed(SetupFailure::InvalidBundle),
            DriverStep::Failed,
            "setup-failed-title",
        ),
        (
            D::Failed(SetupFailure::Other),
            DriverStep::Failed,
            "setup-failed-title",
        ),
        (
            D::Failed(SetupFailure::StateUnreadable),
            DriverStep::Unreadable,
            "setup-unreadable-title",
        ),
    ] {
        let mut rig = unseen_on(state);
        let sent = rig.logic(0, Some(false));
        assert!(shown_unasked(&sent), "{state:?}: {sent:?}");
        assert!(rig.app.ever_shown, "{state:?}");
        assert_eq!(rig.step(), Some(SetupStep::Driver(step)), "{state:?}");
        // The window, now shown, draws that step's own screen.
        let tree = rig.drawn_tree(100);
        assert!(shows_id(&rig.app, &tree, title), "{state:?}: {title}");
    }
}

#[test]
fn an_unseen_start_on_the_install_or_checking_screen_stays_hidden() {
    let mut rig = unseen_on(DriverSetup::NotRequested);
    let sent = rig.logic(0, Some(false));
    assert_eq!(
        rig.step(),
        Some(SetupStep::Driver(DriverStep::Install)),
        "the premise"
    );
    assert!(!shows_window(&sent), "{sent:?}");
    rig.driver.set(DriverSetup::Unknown, None);
    let sent = rig.logic(1_000, Some(false));
    assert_eq!(rig.step(), WAITING, "the premise");
    assert!(!shows_window(&sent), "{sent:?}");
    assert!(!rig.app.ever_shown);
}

#[test]
fn a_one_pass_failure_screen_shows_the_window() {
    let mut rig = unseen_on(DriverSetup::Failed(SetupFailure::Other));
    let sent = rig.logic(0, Some(false));
    assert!(shown_unasked(&sent), "{sent:?}");
    rig.driver.set(DriverSetup::Unknown, None);
    let sent = rig.logic(1_000, Some(true));
    assert!(!sent.contains(&ViewportCommand::Visible(false)), "{sent:?}");
    assert!(rig.app.ever_shown);
    assert!(!rig.app.hidden);
}

#[test]
fn an_approval_waiting_behind_the_old_device_shows_nothing_and_releases_at_the_bound() {
    let mut rig = unseen_on(DriverSetup::AwaitingApproval);
    rig.driver.set(DriverSetup::AwaitingApproval, LISTED);
    for ms in [0, 30_000, TEST_HOLD_MS - 1] {
        let sent = rig.logic(ms, Some(false));
        assert!(!shows_window(&sent), "{ms}: {sent:?}");
        assert_eq!(rig.app.reader_starts_sent, Some(false), "{ms}");
    }
    let sent = rig.logic(TEST_HOLD_MS, Some(false));
    assert!(!shows_window(&sent), "{sent:?}");
    assert_eq!(rig.app.reader_starts_sent, Some(true));
    assert!(!rig.app.ever_shown);
}

#[test]
fn a_window_shown_by_the_rule_does_not_take_the_focus() {
    let mut rig = unseen_on(DriverSetup::ApprovedNotVisible);
    rig.script.front.set(Frontmost::Busy);
    let sent = rig.logic(0, Some(false));
    assert!(shown_unasked(&sent), "{sent:?}");
    assert!(!sent.contains(&ViewportCommand::Focus), "{sent:?}");
}

#[test]
fn a_window_the_user_opens_takes_it() {
    let mut rig = unseen_on(DriverSetup::Unknown);
    let record = tray_on(&mut rig.app);
    record.borrow_mut().queued.push(TrayEvent::Open);
    let sent = rig.logic(0, Some(false));
    assert!(brought_forward(&sent), "{sent:?}");
    assert!(rig.app.ever_shown);
}

#[test]
fn the_window_is_marked_shown_by_each_way_it_appears() {
    // The tray's Open (`show_on`).
    let mut rig = unseen_on(DriverSetup::Unknown);
    tray_on(&mut rig.app)
        .borrow_mut()
        .queued
        .push(TrayEvent::Open);
    rig.logic(0, Some(false));
    assert!(rig.app.ever_shown, "the tray's Open");
    // The system's reopen of a hidden window (`show_on`).
    let mut rig = unseen_on(DriverSetup::Unknown);
    let reopen = opened_again_on(&mut rig.app);
    reopen.send(()).expect("the notice");
    rig.logic(0, Some(false));
    assert!(rig.app.ever_shown, "the reopen");
    // `show_window` itself (a refused Quit, a reopen in place).
    let mut rig = unseen_on(DriverSetup::Unknown);
    rig.app.show_window(&rig.ctx);
    assert!(rig.app.ever_shown, "show_window");
    // The way back after a failed launch (`await_launch`).
    let mut rig = update_start_on(DriverSetup::ApprovedNotVisible, None, false);
    rig.app.ever_shown = false;
    rig.fire(0);
    rig.script.lock.set(Retake::Taken);
    rig.script.answer(Launch::Refused);
    rig.logic(100, Some(false));
    assert!(rig.app.ever_shown, "await_launch");
}

#[test]
fn an_unseen_start_quitting_from_the_tray_shows_nothing() {
    let mut rig = unseen_on(DriverSetup::Unknown);
    let record = tray_on(&mut rig.app);
    record.borrow_mut().queued.push(TrayEvent::Quit);
    rig.logic(0, Some(false));
    assert!(rig.app.quitting, "the premise");
    rig.driver.set(DriverSetup::AwaitingApproval, UNLISTED);
    let sent = rig.logic(100, Some(false));
    assert!(!shows_window(&sent), "{sent:?}");
    assert!(!rig.app.ever_shown);
}

#[test]
fn an_unasked_show_asks_for_a_repaint() {
    let mut rig = unseen_on(DriverSetup::ApprovedNotVisible);
    rig.script.front.set(Frontmost::Busy);
    let seen = repaints(&rig.ctx);
    let sent = rig.logic(0, Some(false));
    assert!(shown_unasked(&sent), "the premise: {sent:?}");
    assert!(asked(&seen, Duration::ZERO));
}

#[test]
fn an_unattended_start_opened_from_the_tray_before_its_verdict_restarts_by_the_ordinary_rule() {
    let mut rig = unseen_on(DriverSetup::Unknown);
    let record = tray_on(&mut rig.app);
    record.borrow_mut().queued.push(TrayEvent::Open);
    rig.logic(0, Some(false));
    assert!(rig.app.ever_shown, "the premise");
    // Hidden again before the verdict: the "window shown" guard is back.
    let close = rig
        .ctx
        .run_logic(&input(Some(true), true, Vec::new()), |ctx| {
            rig.app
                .on_logic(ctx, rig.start + Duration::from_millis(100));
        });
    drop(close);
    assert!(rig.app.hidden);
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    for ms in [1_000, 2_000] {
        let sent = rig.logic(ms, Some(true));
        assert_eq!(rig.app.restart, Restart::Ask);
        assert!(!shows_window(&sent), "{sent:?}");
    }
    assert_eq!(rig.script.launches(), 0);
    record.borrow_mut().queued.push(TrayEvent::Open);
    rig.logic(3_000, Some(true));
    rig.drawn(3_100);
    assert!(rig.script.calls().contains(&Call::Launch(Handed::Front)));
}

#[test]
fn fire_from_an_unseen_start_asks_for_back_silent() {
    let mut rig = unseen_on(DriverSetup::ApprovedNotVisible);
    let sent = rig.logic(0, Some(false));
    assert_eq!(rig.script.launches(), 1, "the premise: fired");
    assert!(
        rig.script
            .calls()
            .contains(&Call::Launch(Handed::BackSilent))
    );
    assert!(!shows_window(&sent), "{sent:?}");
}

#[test]
fn fire_after_the_window_was_shown_hands_on_front_or_back() {
    for start in [UpdateStart::Unattended, UpdateStart::Pressed] {
        for (focused, handed) in [(Some(true), Handed::Front), (Some(false), Handed::Back)] {
            let mut rig = update_start_on(DriverSetup::ApprovedNotVisible, Some(start), false);
            rig.drawn_as(0, Some(true), focused);
            assert_eq!(rig.script.launches(), 1, "{start:?} {focused:?}");
            assert!(
                rig.script.calls().contains(&Call::Launch(handed)),
                "{start:?} {focused:?}"
            );
        }
    }
}

#[test]
fn a_window_shown_by_the_rule_then_restarts_hands_on_front_or_back() {
    for (focused, handed) in [(Some(true), Handed::Front), (Some(false), Handed::Back)] {
        let mut rig = unseen_on(DriverSetup::ApprovedNotVisible);
        rig.script.front.set(Frontmost::Busy);
        let sent = rig.logic(0, Some(false));
        assert!(shown_unasked(&sent), "the premise: {sent:?}");
        rig.script.front.set(Frontmost::Clear);
        rig.drawn_as(1_000, Some(true), focused);
        assert_eq!(rig.script.launches(), 1, "{focused:?}");
        assert!(
            rig.script.calls().contains(&Call::Launch(handed)),
            "{focused:?}"
        );
    }
}

#[test]
fn the_hold_ends_when_the_camera_stays() {
    let mut rig = update_start_on(DriverSetup::Approved, Some(UpdateStart::Unattended), false);
    rig.driver.set(DriverSetup::Approved, LISTED);
    for ms in [0, 1_000] {
        rig.logic(ms, Some(true));
        assert_eq!(rig.app.reader_starts_sent, Some(false), "{ms}");
    }
    rig.driver.set_listed_stays(true);
    rig.logic(2_000, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(true));
    assert!(matches!(rig.app.reader_hold, ReaderHold::Ended));
}

#[test]
fn a_listed_camera_that_may_be_replaced_keeps_readers_held() {
    let mut rig = update_start_on(DriverSetup::Approved, Some(UpdateStart::Unattended), false);
    rig.driver.set(DriverSetup::Approved, LISTED);
    rig.driver.set_replacing(true);
    rig.logic(0, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(false));
    rig.driver.set_replacing(false);
    for ms in [1_000, 30_000, TEST_HOLD_MS - 1] {
        rig.logic(ms, Some(true));
        assert_eq!(rig.app.reader_starts_sent, Some(false), "{ms}");
    }
    rig.logic(TEST_HOLD_MS, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(true));
}

#[test]
fn the_hold_ends_when_the_restart_was_tried() {
    let mut rig = update_start_on(
        DriverSetup::ApprovedNotVisible,
        Some(UpdateStart::Unattended),
        false,
    );
    rig.fire(0);
    assert!(
        matches!(rig.app.reader_hold, ReaderHold::Ended),
        "launching"
    );
    assert_eq!(rig.app.reader_starts_sent, Some(false), "launching blocks");
    rig.script.lock.set(Retake::Taken);
    rig.script.answer(Launch::Refused);
    // The failure's own pass releases readers.
    rig.logic(100, Some(false));
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert_eq!(rig.app.reader_starts_sent, Some(true), "failed");
}

#[test]
fn an_update_start_that_gives_up_releases_readers_as_an_ordinary_start_does() {
    let (mut rig, _count) = restarting_alive();
    rig.app.update_start = Some(UpdateStart::Unattended);
    rig.app.reader_hold_bound = Some(TEST_HOLD);
    rig.drawn(0);
    assert_eq!(rig.app.restart, Restart::Hold, "the premise: a loop runs");
    assert_eq!(rig.app.reader_starts_sent, Some(false));
    // The give-up's own pass releases readers.
    rig.drawn(5_001);
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert_eq!(rig.app.reader_starts_sent, Some(true));
    assert!(matches!(rig.app.reader_hold, ReaderHold::Ended));
}

/// Every state the fake can show with the fact false, but `NotApplicable`
/// (no hold) and `ApprovedNotVisible` (the restart state's own block:
/// [`a_blind_start_keeps_readers_held_until_its_attempt`]).
#[test]
fn every_state_without_the_fact_keeps_readers_held() {
    use DriverSetup as D;
    for state in [
        D::Unknown,
        D::NotRequested,
        D::AwaitingApproval,
        D::Approved,
        D::AfterRestart,
        D::Failed(SetupFailure::NotInstalledBundle),
        D::Failed(SetupFailure::BlockedByPolicy),
        D::Failed(SetupFailure::InvalidBundle),
        D::Failed(SetupFailure::Other),
        D::Failed(SetupFailure::StateUnreadable),
        D::Finding,
    ] {
        for listed in [None, UNLISTED, LISTED] {
            let mut rig = update_start_on(state, Some(UpdateStart::Unattended), false);
            rig.driver.set(state, listed);
            for ms in [0, 30_000, TEST_HOLD_MS - 1] {
                rig.logic(ms, Some(true));
                assert_eq!(
                    rig.app.reader_starts_sent,
                    Some(false),
                    "{state:?} {listed:?} {ms}"
                );
            }
        }
    }
}

#[test]
fn a_blind_start_keeps_readers_held_until_its_attempt() {
    let mut rig = unseen_on(DriverSetup::ApprovedNotVisible);
    rig.script.front.set(Frontmost::Busy);
    for ms in [0, 1_000, 2_000] {
        rig.logic(ms, Some(false));
        assert_eq!(rig.app.reader_starts_sent, Some(false), "{ms}");
        assert!(matches!(rig.app.reader_hold, ReaderHold::Holding { .. }));
    }
    rig.script.front.set(Frontmost::Clear);
    rig.drawn(3_000);
    assert_eq!(rig.script.launches(), 1, "the premise: fired");
    assert!(matches!(rig.app.reader_hold, ReaderHold::Ended));
    assert_eq!(rig.app.reader_starts_sent, Some(false), "launching blocks");
}

#[test]
fn an_update_start_that_must_ask_keeps_readers_held_until_its_attempt_or_the_bound() {
    // Until the bound.
    let mut rig = update_start_on(
        DriverSetup::ApprovedNotVisible,
        Some(UpdateStart::Unattended),
        false,
    );
    rig.script.front.set(Frontmost::Busy);
    for ms in [0, 30_000, TEST_HOLD_MS - 1] {
        rig.drawn(ms);
        assert_eq!(rig.app.restart, Restart::Ask, "{ms}");
        assert!(matches!(rig.app.reader_hold, ReaderHold::Holding { .. }));
    }
    rig.drawn(TEST_HOLD_MS);
    assert!(matches!(rig.app.reader_hold, ReaderHold::Ended));
    // Until its attempt: the press.
    let mut rig = update_start_on(
        DriverSetup::ApprovedNotVisible,
        Some(UpdateStart::Unattended),
        false,
    );
    rig.script.front.set(Frontmost::Busy);
    rig.drawn(0);
    assert!(matches!(rig.app.reader_hold, ReaderHold::Holding { .. }));
    rig.press(RESTART_BUTTON, 1_000);
    assert_eq!(rig.script.launches(), 1, "the premise: fired");
    assert!(matches!(rig.app.reader_hold, ReaderHold::Ended));
}

#[test]
fn the_hold_once_ended_does_not_return() {
    let mut rig = update_start_on(DriverSetup::Unknown, Some(UpdateStart::Unattended), false);
    rig.logic(0, Some(true));
    rig.logic(TEST_HOLD_MS, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(true), "the premise");
    rig.driver.set(DriverSetup::Approved, LISTED);
    rig.driver.set_listed_stays(true);
    rig.logic(TEST_HOLD_MS + 1_000, Some(true));
    rig.driver.set_listed_stays(false);
    for ms in [2_000, 60_000, 600_000] {
        rig.logic(TEST_HOLD_MS + ms, Some(true));
        assert_eq!(rig.app.reader_starts_sent, Some(true), "{ms}");
        assert!(matches!(rig.app.reader_hold, ReaderHold::Ended));
    }
}

#[test]
fn listed_stays_turning_false_after_the_hold_ended_holds_nothing_again() {
    let mut rig = update_start_on(DriverSetup::Approved, Some(UpdateStart::Unattended), false);
    rig.driver.set(DriverSetup::Approved, LISTED);
    rig.logic(0, Some(true));
    rig.driver.set_listed_stays(true);
    rig.logic(1_000, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(true), "the premise");
    rig.driver.set_listed_stays(false);
    for ms in [2_000, 3_000, TEST_HOLD_MS - 1] {
        rig.logic(ms, Some(true));
        assert_eq!(rig.app.reader_starts_sent, Some(true), "{ms}");
    }
}

#[test]
fn no_extension_no_hold() {
    // At start.
    let mut rig = update_start_on(
        DriverSetup::NotApplicable,
        Some(UpdateStart::Unattended),
        false,
    );
    rig.logic(0, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(true));
    // Turning so mid-run.
    let mut rig = update_start_on(DriverSetup::Unknown, Some(UpdateStart::Unattended), false);
    rig.logic(0, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(false), "the premise");
    rig.driver.set(DriverSetup::NotApplicable, None);
    rig.logic(1_000, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(true));
}

#[test]
fn no_verdict_on_this_system_no_hold() {
    let mut rig = update_start_on(DriverSetup::Unknown, Some(UpdateStart::Unattended), false);
    rig.app.reader_hold_bound = None;
    rig.logic(0, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(true));
    assert!(matches!(rig.app.reader_hold, ReaderHold::Off));
}

#[test]
fn a_reader_arriving_just_before_the_bound_is_released_by_the_fact_not_the_bound() {
    let mut rig = update_start_on(DriverSetup::Approved, Some(UpdateStart::Unattended), false);
    rig.driver.set(DriverSetup::Approved, LISTED);
    let log = traced(|| {
        rig.logic(0, Some(true));
        rig.driver.set_listed_stays(true);
        rig.logic(TEST_HOLD_MS - 1, Some(true));
    });
    assert_eq!(rig.app.reader_starts_sent, Some(true));
    assert!(!log.contains(BOUND_LINE), "{log}");
}

/// The one line the hold writes when its bound ends it.
const BOUND_LINE: &str = "the hold of readers after an update ended at its bound";

#[test]
fn the_bound_releases_and_logs_one_line_with_no_field() {
    let mut rig = update_start_on(DriverSetup::Unknown, Some(UpdateStart::Unattended), false);
    let log = traced(|| {
        for ms in [
            0,
            30_000,
            TEST_HOLD_MS - 1,
            TEST_HOLD_MS,
            TEST_HOLD_MS + 1_000,
        ] {
            rig.logic(ms, Some(true));
        }
    });
    assert_eq!(rig.app.reader_starts_sent, Some(true));
    let lines: Vec<&str> = log
        .lines()
        .filter(|line| line.contains(BOUND_LINE))
        .collect();
    assert_eq!(lines.len(), 1, "{log}");
    assert!(lines[0].contains(" INFO "), "{log}");
    assert!(lines[0].trim_end().ends_with(BOUND_LINE), "a field: {log}");
}

#[test]
fn the_bound_does_not_release_in_the_restart_state() {
    let mut rig = update_start_on(
        DriverSetup::ApprovedNotVisible,
        Some(UpdateStart::Unattended),
        false,
    );
    rig.script.front.set(Frontmost::Busy);
    for ms in [0, TEST_HOLD_MS, TEST_HOLD_MS + 10_000] {
        rig.drawn(ms);
        assert_eq!(rig.app.restart, Restart::Ask, "{ms}");
        assert_eq!(rig.app.reader_starts_sent, Some(false), "{ms}");
    }
    assert!(matches!(rig.app.reader_hold, ReaderHold::Ended));
}

#[test]
fn the_hold_asks_for_a_pass_at_its_bound() {
    let mut rig = update_start_on(DriverSetup::Unknown, Some(UpdateStart::Unattended), false);
    let seen = repaints(&rig.ctx);
    rig.logic(0, Some(true));
    assert!(asked(&seen, TEST_HOLD), "{seen:?}");
    rig.logic(20_000, Some(true));
    assert!(
        asked(&seen, TEST_HOLD - Duration::from_secs(20)),
        "{seen:?}"
    );
}

#[test]
fn an_update_start_never_tells_the_keeper_yes_before_an_end() {
    let mut rig = update_start_on(DriverSetup::Unknown, Some(UpdateStart::Unattended), false);
    for ms in [0, 1_000, 30_000, TEST_HOLD_MS - 1] {
        rig.logic(ms, Some(true));
    }
    let told: Vec<Call> = rig
        .script
        .calls()
        .into_iter()
        .filter(|call| matches!(call, Call::ReaderStarts(_)))
        .collect();
    assert_eq!(told, [Call::ReaderStarts(false)]);
    rig.logic(TEST_HOLD_MS, Some(true));
    assert!(rig.script.calls().contains(&Call::ReaderStarts(true)));
}

#[test]
fn a_pressed_update_start_holds_too() {
    let mut rig = update_start_on(DriverSetup::Unknown, Some(UpdateStart::Pressed), false);
    rig.logic(0, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(false));
    assert!(matches!(rig.app.reader_hold, ReaderHold::Holding { .. }));
}

#[test]
fn a_plain_start_and_a_successor_never_hold() {
    let mut rig = update_start_on(DriverSetup::Unknown, None, false);
    rig.logic(0, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(true), "a plain start");
    assert!(matches!(rig.app.reader_hold, ReaderHold::Off));
    let mut rig = restarting_on(themed(), app(System::Macos), DriverSetup::Unknown, true);
    tray_on(&mut rig.app);
    rig.app.reader_hold_bound = Some(TEST_HOLD);
    rig.logic(0, Some(true));
    assert_eq!(rig.app.reader_starts_sent, Some(true), "a successor");
    assert!(matches!(rig.app.reader_hold, ReaderHold::Off));
}

#[test]
fn the_reader_hold_bound_is_built_from_its_parts() {
    assert_eq!(
        READER_HOLD_BOUND,
        reader_hold_bound(NOT_LISTED_VERDICT_WITHIN)
    );
    assert_eq!(
        READER_HOLD_BOUND.is_none(),
        NOT_LISTED_VERDICT_WITHIN.is_none()
    );
    assert_eq!(reader_hold_bound(None), None);
    for verdict in [
        Duration::ZERO,
        Duration::from_secs(35),
        Duration::from_millis(1_000),
    ] {
        let sum = LAUNCH_STEP_LIMIT + FIRST_LOOK_ALLOWANCE + verdict;
        assert_eq!(
            reader_hold_bound(Some(verdict)),
            Some(sum + sum / 4),
            "{verdict:?}"
        );
    }
    assert_eq!(FIRST_LOOK_ALLOWANCE, Duration::from_secs(2));
    assert_eq!(app(System::Macos).reader_hold_bound, READER_HOLD_BOUND);
}

/// Where the driver exports a verdict bound (macOS), the hold's bound is
/// 60 s with today's parts (11 s, 2 s, 35 s and a quarter); elsewhere there
/// is none. [`the_reader_hold_bound_is_built_from_its_parts`] ties the
/// formula; this pins the number the ADR states.
#[test]
fn the_reader_hold_bound_is_sixty_seconds_where_there_is_one() {
    assert!(READER_HOLD_BOUND.is_none_or(|bound| bound == Duration::from_secs(60)));
}

const STILL_MISSING: Option<SetupStep> = Some(SetupStep::Driver(DriverStep::StillMissing));
const STILL_MISSING_TITLE: &str = "setup-still-missing-title";
const REOPEN_TITLE: &str = "setup-reopen-title";

/// A successor in the restart state on System Settings' `layout`, with no
/// reader known (the tray's Quit is allowed).
fn still_missing_on(layout: SettingsLayout) -> Restarting {
    let mut rig = restarting_on(
        themed(),
        app(System::Macos),
        DriverSetup::ApprovedNotVisible,
        true,
    );
    rig.app.layout = layout;
    rig
}

impl Restarting {
    /// From `ms`, drawn passes 100 ms apart: step 1 of the still-missing
    /// screen, the extension read switched off, the checking frame, and
    /// the restart state again, which is step 2.
    fn reach_step_two(&mut self, ms: u64) {
        self.drawn(ms);
        assert_eq!(self.step(), STILL_MISSING, "the premise");
        assert_eq!(self.app.still_missing(), StillMissingStep::FixFirst);
        self.driver.set(DriverSetup::AwaitingApproval, UNLISTED);
        self.drawn(ms + 100);
        self.driver.set(DriverSetup::Unknown, None);
        self.drawn(ms + 200);
        assert_eq!(self.step(), WAITING, "the premise: checking");
        self.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
        self.drawn(ms + 300);
        assert_eq!(self.step(), STILL_MISSING);
        assert_eq!(self.app.still_missing(), StillMissingStep::Reopen);
    }

    /// The headline a drawn pass at `ms` shows.
    fn headline(&mut self, ms: u64) -> Option<String> {
        let tree = self.drawn_tree(ms);
        tree.of_role(Role::Heading)
            .and_then(Node::label)
            .map(str::to_owned)
    }

    /// The string of `id`.
    fn label(&self, id: &str) -> String {
        self.app.strings.label(id)
    }
}

/// Step 1's button opens the camera extensions' page, once, and nothing
/// else in the press's pass: no quit, no refusal (a reader is known, which
/// would refuse a quit), no request of the driver, nothing armed.
#[test]
fn a_press_on_step_one_opens_the_camera_extensions_page_and_nothing_else() {
    let mut rig = restarting_read(true);
    rig.app.layout = SettingsLayout::SequoiaOrLater;
    let asked = opener_on(&mut rig.app);
    rig.drawn(0);
    assert_eq!(rig.step(), STILL_MISSING, "the premise");
    let (requests, refreshes) = (rig.driver.requests(), rig.driver.refreshes());
    rig.press(OPEN_SETTINGS, 100);
    assert_eq!(*asked.borrow(), [Address::CameraExtensionSettings]);
    assert!(!rig.app.quitting);
    assert!(rig.app.refusal.is_none());
    assert_eq!(rig.driver.requests(), requests, "a request");
    assert_eq!(rig.driver.refreshes(), refreshes, "a refresh");
    assert_eq!(rig.app.open_after_request, None, "an open armed");
    assert_eq!(rig.app.still_missing(), StillMissingStep::FixFirst);
}

/// Step 2 shows once Garim read the extension switched off after step 1
/// was drawn, and the restart state came back.
#[test]
fn step_two_shows_after_the_extension_was_seen_off_and_the_screen_returned() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    assert_eq!(rig.headline(0), Some(rig.label(STILL_MISSING_TITLE)));
    rig.reach_step_two(100);
    assert_eq!(rig.headline(500), Some(rig.label(REOPEN_TITLE)));
    let tree = rig.drawn_tree(600);
    assert!(tree.named(&rig.label(QUIT_GARIM)).is_some());
    assert!(tree.named(&rig.label(OPEN_SETTINGS)).is_none());
}

/// A press of step 1's button and the window's focus lost and regained
/// (the user back from System Settings) do not move the screen on.
#[test]
fn a_press_and_a_regained_focus_alone_keep_step_one() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    opener_on(&mut rig.app);
    rig.drawn(0);
    rig.press(OPEN_SETTINGS, 100);
    rig.drawn_as(200, Some(true), Some(false));
    rig.drawn_as(300, Some(true), Some(true));
    rig.drawn(400);
    assert_eq!(rig.step(), STILL_MISSING);
    assert_eq!(rig.app.still_missing(), StillMissingStep::FixFirst);
    assert_eq!(rig.headline(500), Some(rig.label(STILL_MISSING_TITLE)));
}

/// A switch-off read only on logic-only passes counts as one read on a
/// drawn pass does.
#[test]
fn an_off_seen_only_on_a_logic_pass_counts() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    rig.drawn(0);
    rig.driver.set(DriverSetup::AwaitingApproval, UNLISTED);
    rig.logic(100, Some(true));
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    rig.logic(200, Some(true));
    assert_eq!(rig.headline(300), Some(rig.label(REOPEN_TITLE)));
}

/// A driver whose state cannot be read is not a switch-off.
#[test]
fn an_unreadable_driver_by_itself_keeps_step_one() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    rig.drawn(0);
    let unreadable = DriverSetup::Failed(SetupFailure::StateUnreadable);
    rig.driver.set(unreadable, UNLISTED);
    rig.drawn(100);
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    rig.drawn(200);
    assert_eq!(rig.app.still_missing(), StillMissingStep::FixFirst);
    assert_eq!(rig.headline(300), Some(rig.label(STILL_MISSING_TITLE)));
}

/// The frame's log word follows the step: the change to step 2 is one
/// more line, and its headline is a new polite heading.
#[test]
fn the_change_to_step_two_is_logged_once_and_its_headline_is_a_new_polite_heading() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    let lines = frame_lines(|| {
        rig.reach_step_two(0);
        for ms in [400, 500, 600] {
            rig.drawn(ms);
        }
    });
    let names = [
        "still-missing",
        "switch-on",
        "checking",
        "still-missing-reopen",
    ];
    assert_eq!(lines.len(), names.len(), "{lines:?}");
    for (line, name) in lines.iter().zip(names) {
        assert!(
            line.contains(&format!("frame=\"{name}\"")),
            "{name}: {lines:?}"
        );
    }
    let tree = rig.drawn_tree(700);
    let heading = tree.of_role(Role::Heading).expect("a headline");
    assert_eq!(heading.label(), Some(rig.label(REOPEN_TITLE).as_str()));
    assert_eq!(heading.live(), Some(Live::Polite));
}

/// A switch-off read while step 1 was never drawn (the window hidden) is
/// not counted.
#[test]
fn an_off_seen_before_step_one_was_drawn_keeps_step_one() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    rig.logic(0, Some(false));
    assert_eq!(rig.step(), STILL_MISSING, "the premise");
    rig.driver.set(DriverSetup::AwaitingApproval, UNLISTED);
    rig.logic(100, Some(false));
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    rig.logic(200, Some(false));
    assert_eq!(rig.headline(300), Some(rig.label(STILL_MISSING_TITLE)));
}

/// The install screen (the camera removed in System Settings) is not a
/// switch-off.
#[test]
fn an_off_read_as_the_install_screen_keeps_step_one() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    rig.drawn(0);
    rig.driver.set(DriverSetup::NotRequested, UNLISTED);
    rig.drawn(100);
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    assert_eq!(rig.headline(200), Some(rig.label(STILL_MISSING_TITLE)));
}

/// The camera removed in System Settings and installed again: the
/// install's own approval (the still-off screen) is not the user switching
/// the camera off, so the restart state comes back at step 1.
#[test]
fn a_reinstall_after_a_removal_shows_step_one_again() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    rig.drawn(0);
    assert_eq!(rig.step(), STILL_MISSING, "the premise");
    rig.driver.set(DriverSetup::NotRequested, UNLISTED);
    rig.drawn(100);
    rig.driver.set(DriverSetup::AwaitingApproval, UNLISTED);
    rig.drawn(200);
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    assert_eq!(rig.headline(300), Some(rig.label(STILL_MISSING_TITLE)));
}

/// Once Garim Camera was listed, a switch-off counts only after step 1 was
/// drawn again: one read on logic passes alone does not mark step 2.
#[test]
fn an_off_after_the_camera_was_listed_needs_step_one_drawn_again() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    rig.reach_step_two(0);
    rig.driver.set(DriverSetup::Approved, LISTED);
    rig.drawn(400);
    rig.driver.set(DriverSetup::AwaitingApproval, UNLISTED);
    rig.logic(500, Some(true));
    rig.logic(600, Some(true));
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    assert_eq!(rig.headline(700), Some(rig.label(STILL_MISSING_TITLE)));
}

/// On macOS 14 the screen is step 2 from the start: its button quits.
#[test]
fn on_macos_14_a_press_on_the_screen_quits() {
    let mut rig = still_missing_on(SettingsLayout::Sonoma);
    let asked = opener_on(&mut rig.app);
    rig.drawn(0);
    assert_eq!(rig.step(), STILL_MISSING, "the premise");
    rig.press(QUIT_GARIM, 100);
    assert!(rig.app.quitting);
    assert!(asked.borrow().is_empty());
}

#[test]
fn on_macos_14_the_frame_is_logged_as_the_second_step() {
    let mut rig = still_missing_on(SettingsLayout::Sonoma);
    let lines = frame_lines(|| {
        rig.drawn(0);
        rig.drawn(100);
    });
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("frame=\"still-missing-reopen\""),
        "{lines:?}"
    );
}

/// Hiding the window and showing it again keeps step 2.
#[test]
fn hiding_and_showing_the_window_keeps_step_two() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    rig.reach_step_two(0);
    rig.app.hide(&rig.ctx);
    rig.logic(400, Some(false));
    rig.logic(500, Some(false));
    rig.app.show_window(&rig.ctx);
    assert_eq!(rig.headline(600), Some(rig.label(REOPEN_TITLE)));
}

/// A read that finds Garim Camera listed clears the mark whatever the
/// guide shows next (here camera access, still pending): a later
/// still-missing screen in the same process is step 1 again.
#[test]
fn the_cycle_that_ends_with_the_camera_listed_clears_the_mark() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    rig.app.access = CameraAccess {
        status: Box::new(|| Access::Pending),
        request: Box::new(|| {}),
        set_wake: Box::new(drop),
    };
    rig.reach_step_two(0);
    rig.driver.set(DriverSetup::Approved, LISTED);
    rig.drawn(400);
    assert_eq!(rig.step(), Some(SetupStep::CameraAccess), "the premise");
    assert_eq!(rig.app.still_missing(), StillMissingStep::FixFirst);
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    assert_eq!(rig.headline(500), Some(rig.label(STILL_MISSING_TITLE)));
}

/// A process that Garim's restart did not start never shows step 1, so a
/// switch-off it reads marks nothing.
#[test]
fn a_process_that_is_not_a_successor_never_marks() {
    let mut rig = restarting();
    rig.app.layout = SettingsLayout::SequoiaOrLater;
    rig.script.front.set(Frontmost::Busy);
    rig.drawn(0);
    assert_eq!(rig.step(), SCREEN_3, "the premise");
    rig.driver.set(DriverSetup::AwaitingApproval, UNLISTED);
    rig.drawn(100);
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    rig.drawn(200);
    assert_eq!(rig.step(), SCREEN_3);
    assert!(!rig.app.seen_off);
}

/// Step 2's button is the tray's Quit: with no reader known it quits.
#[test]
fn a_press_on_step_two_quits_as_the_trays_quit_does() {
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    let asked = opener_on(&mut rig.app);
    rig.reach_step_two(0);
    rig.press(QUIT_GARIM, 400);
    assert!(rig.app.quitting);
    assert!(rig.app.refusal.is_none());
    assert!(asked.borrow().is_empty());
}

/// The one warning of a restarted Garim that still does not list Garim
/// Camera: fixed text, no field, once per process, on logic-only passes
/// of a hidden window too.
#[test]
fn the_restarted_garims_line_is_logged_once_with_no_field() {
    const LINE: &str = "a restarted Garim still does not list Garim Camera";
    let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
    let text = crate::test_log::captured(|| {
        for ms in [0, 100, 200] {
            rig.logic(ms, Some(false));
        }
        rig.driver.set(DriverSetup::Unknown, None);
        rig.logic(300, Some(false));
        rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
        for ms in [400, 500] {
            rig.logic(ms, Some(false));
        }
    });
    assert_eq!(rig.step(), STILL_MISSING, "the premise");
    let lines: Vec<&str> = text.lines().filter(|line| line.contains(LINE)).collect();
    assert_eq!(lines.len(), 1, "{text}");
    assert!(lines[0].contains(" WARN "), "{lines:?}");
    assert!(lines[0].trim_end().ends_with(LINE), "a field: {lines:?}");
}

impl Restarting {
    /// Clicks the setup view's button named by `id`, every pass at `ms`;
    /// the viewport commands of the click's last pass, the one that takes
    /// the press.
    fn press_sent(&mut self, id: &str, ms: u64) -> Vec<ViewportCommand> {
        let at = self.at(ms);
        let name = self.app.strings.label(id);
        let app = &mut self.app;
        let tree = frame(&self.ctx, Vec::new(), |ui| app.both_at(ui, at));
        let node = tree.named(&name).unwrap_or_else(|| panic!("no {id}"));
        let centre = bounds(node).center();
        let button = |pressed| Event::PointerButton {
            pos: centre,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut sent = Vec::new();
        for events in [
            vec![Event::PointerMoved(centre)],
            vec![button(true)],
            vec![button(false)],
        ] {
            let input = input_focused(Some(true), false, Some(true), events);
            let mut output = self.ctx.run_ui(input, |ui| app.both_at(ui, at));
            output.textures_delta.clear();
            sent = output
                .viewport_output
                .remove(&ViewportId::ROOT)
                .map(|viewport| viewport.commands)
                .unwrap_or_default();
        }
        sent
    }
}

/// The restart rig over a shown app whose loop runs for one known reader
/// (a tray; the tray's Quit is refused), in `state`; a successor's seam
/// when `successor`.
fn restarting_read(successor: bool) -> Restarting {
    let run = reading();
    restarting_on(run.ctx, run.app, DriverSetup::ApprovedNotVisible, successor)
}

#[test]
fn a_press_while_quit_is_refused_shows_the_refusal_dialog() {
    let mut rig = restarting_read(false);
    rig.drawn(0);
    assert_eq!(rig.step(), SCREEN_3, "the premise: a reader, quit refused");
    rig.press(RESTART_BUTTON, 100);
    assert!(rig.app.refusal.is_some(), "the refusal dialog");
    assert_eq!(rig.app.attempt, Attempt::None);
    assert_eq!(rig.script.releases(), 0);
    assert_eq!(rig.script.launches(), 0);
}

/// A demand the window made on the pass before (its lease stands until
/// the keeper's next look) could still start a loop after the release:
/// the first restart pass after a pass that asked for a loop holds.
#[test]
fn a_window_that_asked_for_a_loop_on_the_previous_pass_does_not_fire_on_the_first_restart_pass() {
    let mut rig = restarting_on(themed(), app(System::Macos), DriverSetup::Approved, false);
    rig.driver.set(DriverSetup::Approved, LISTED);
    rig.drawn(0);
    // The main view's start (no camera) has failed: the keeper reads idle
    // while the window's demand still stands.
    assert!(rig.app.keeper.wait_for_turn(GUARD));
    assert_eq!(rig.app.keeper.view().phase, crate::keeper::Phase::Idle);
    rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
    rig.drawn(100);
    assert_eq!(rig.app.restart, Restart::Hold);
    assert_eq!(rig.script.releases(), 0);
    assert!(rig.app.keeper.wait_for_turn(GUARD));
    rig.drawn(200);
    assert_eq!(rig.script.launches(), 1, "the next pass fires");
}

#[test]
fn a_refused_launch_with_the_lock_held_quits() {
    let mut rig = restarting();
    rig.fire(0);
    rig.script.lock.set(Retake::Held);
    rig.script.answer(Launch::Refused);
    let sent = rig.logic(50, Some(false));
    assert_eq!(rig.script.retakes(), 1);
    assert!(rig.app.quitting);
    assert!(sent.contains(&ViewportCommand::Close));
    assert_ne!(rig.step(), SCREEN_5);
    assert!(
        rig.app.saved.sealed,
        "the seal stays: another Garim owns the file"
    );
}

#[test]
fn an_answer_given_inside_the_launch_call_is_acted_on() {
    // The automatic path: acted on by the next pass.
    let mut rig = restarting();
    rig.script.answers_inside.set(Some(Launch::Refused));
    rig.script.lock.set(Retake::Taken);
    rig.fire(0);
    let sent = rig.logic(50, Some(false));
    assert_eq!(rig.script.retakes(), 1);
    assert_eq!(rig.step(), SCREEN_5);
    assert!(sent.contains(&ViewportCommand::Visible(true)));
    // The press path: acted on within the same pass.
    let mut rig = restarting();
    rig.script.front.set(Frontmost::Busy);
    rig.script.answers_inside.set(Some(Launch::Refused));
    rig.script.lock.set(Retake::Taken);
    rig.drawn(0);
    let sent = rig.press_sent(RESTART_BUTTON, 100);
    let hidden = sent
        .iter()
        .position(|c| *c == ViewportCommand::Visible(false));
    let shown = sent
        .iter()
        .position(|c| *c == ViewportCommand::Visible(true));
    assert!(hidden.is_some() && hidden < shown, "{sent:?}");
    assert_eq!(rig.script.retakes(), 1);
    assert_eq!(rig.app.attempt, Attempt::Failed);
    assert_eq!(rig.step(), SCREEN_5);
    assert!(!rig.app.hidden);
    assert!(!rig.app.saved.sealed && !rig.app.guide.sealed);
}

/// A tray whose icon is present until its next refresh, when it leaves;
/// `present` is read live.
struct LeavingTray {
    present: Rc<Cell<bool>>,
    leaves: Rc<Cell<bool>>,
}

impl TrayHandle for LeavingTray {
    fn show(&mut self, _: &Shown) -> bool {
        true
    }

    fn events(&mut self) -> Vec<TrayEvent> {
        Vec::new()
    }

    fn presence(&self) -> TrayPresence {
        if self.present.get() {
            TrayPresence::Present
        } else {
            TrayPresence::Absent
        }
    }

    fn refresh(&mut self) {
        if self.leaves.get() {
            self.present.set(false);
        }
    }
}

/// Outside the restart state the keeper is told about reader starts by
/// the pass's facts only, after the tray's refresh: a tray that leaves in
/// a pass gives one call, never a "yes" before it.
#[test]
fn a_tray_that_leaves_in_a_pass_outside_the_restart_state_flips_nothing() {
    let mut rig = restarting_on(themed(), app(System::Macos), DriverSetup::Approved, false);
    rig.driver.set(DriverSetup::Approved, LISTED);
    let (present, leaves) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(false)));
    let tray = LeavingTray {
        present: Rc::clone(&present),
        leaves: Rc::clone(&leaves),
    };
    rig.app.tray = Some(TrayState::new(Box::new(tray)));
    rig.logic(0, Some(false));
    assert_eq!(rig.app.reader_starts_sent, Some(true));
    present.set(false);
    rig.logic(1_000, Some(false));
    assert_eq!(rig.app.reader_starts_sent, Some(false));
    // Present again until this pass's refresh, which finds it gone.
    present.set(true);
    leaves.set(true);
    rig.script.calls.borrow_mut().clear();
    rig.logic(2_000, Some(false));
    let calls = rig.script.calls();
    assert!(
        !calls.contains(&Call::ReaderStarts(true)),
        "a yes before the refresh: {calls:?}"
    );
    assert_eq!(rig.app.reader_starts_sent, Some(false));
}

#[test]
fn with_no_settings_path_an_unsaved_choice_does_not_hold_the_restart() {
    let mut rig = restarting();
    assert!(rig.app.saved.path.is_none(), "the premise");
    rig.app.choose(styled(CoverStyle::Emoji), rig.at(0));
    rig.drawn(1_000);
    assert_eq!(rig.script.launches(), 1);
}

#[test]
fn a_failure_after_a_close_request_shows_a_window_that_draws() {
    let mut rig = restarting();
    tray_on(&mut rig.app);
    rig.fire(0);
    let close = rig
        .ctx
        .run_logic(&input(Some(false), true, Vec::new()), |ctx| {
            rig.app
                .on_logic(ctx, rig.start + Duration::from_millis(100));
        });
    drop(close);
    assert!(rig.app.hidden, "the premise: the close hid the window");
    rig.script.lock.set(Retake::Taken);
    rig.script.answer(Launch::Refused);
    let sent = rig.logic(200, Some(false));
    assert!(sent.contains(&ViewportCommand::Visible(true)));
    assert!(!rig.app.hidden);
    let at = rig.at(300);
    let app = &mut rig.app;
    let tree = frame(&rig.ctx, Vec::new(), |ui| app.both_at(ui, at));
    let title = app.strings.label(RESTART_GARIM_TITLE);
    assert!(tree.texts().contains(&title), "screen 5 is drawn");
}

/// "가림 종료" on screens 4 (at its second step) and 5 is the tray's Quit:
/// refused while an application reads Garim Camera, with the refusal
/// dialog.
#[test]
fn quit_on_the_restart_failure_screens_is_refused_while_a_reader_is_known() {
    for successor in [true, false] {
        let mut rig = restarting_read(successor);
        rig.app.layout = SettingsLayout::SequoiaOrLater;
        if successor {
            rig.reach_step_two(0);
        } else {
            rig.app.attempt = Attempt::Failed;
        }
        rig.drawn(400);
        let expected = if successor {
            DriverStep::StillMissing
        } else {
            DriverStep::RestartFailed
        };
        assert_eq!(rig.step(), Some(SetupStep::Driver(expected)));
        rig.press(QUIT_GARIM, 500);
        assert!(!rig.app.quitting, "{expected:?}");
        assert!(rig.app.refusal.is_some(), "{expected:?}");
    }
}

/// Nothing is pressed under the refused Quit's dialog on screens 4 (at its
/// second step) and 5.
#[test]
fn quit_on_the_restart_failure_screens_is_ignored_under_the_refusal_dialog() {
    for successor in [true, false] {
        let mut rig = if successor {
            let mut rig = still_missing_on(SettingsLayout::SequoiaOrLater);
            rig.reach_step_two(0);
            rig
        } else {
            let mut rig = restarting();
            rig.app.attempt = Attempt::Failed;
            rig
        };
        let at = centre_of(&rig.ctx, &mut rig.app, QUIT_GARIM);
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let app = &mut rig.app;
        frame(&rig.ctx, vec![Event::PointerMoved(at)], |ui| app.both(ui));
        frame(&rig.ctx, vec![button(true)], |ui| app.both(ui));
        app.refusal = Some(Refusal {
            text: String::new(),
            focus_pending: true,
        });
        frame(&rig.ctx, vec![button(false)], |ui| app.both(ui));
        assert!(!rig.app.quitting, "successor {successor}");
    }
}

// The system's animation of the window: off for a hide, on for a show.

/// What an app's animation switch was told, in order (`true`: on).
type Animations = Rc<RefCell<Vec<bool>>>;

/// Gives `app` a recording animation switch; what it records.
fn animations_on(app: &mut App) -> Animations {
    let told = Animations::default();
    let sink = Rc::clone(&told);
    app.animate_window = Box::new(move |on| sink.borrow_mut().push(on));
    told
}

/// The value of the last `Visible` command in `sent`.
fn last_visible(sent: &[ViewportCommand]) -> Option<bool> {
    sent.iter().rev().find_map(|command| match command {
        ViewportCommand::Visible(visible) => Some(*visible),
        _ => None,
    })
}

/// The switch was told exactly `expected` in the pass that sent `sent`,
/// and its last word agrees with the pass's last `Visible`.
fn told_as_sent(told: &Animations, sent: &[ViewportCommand], expected: &[bool]) {
    let told = told.borrow();
    assert_eq!(*told, expected, "{sent:?}");
    assert_eq!(told.last().copied(), last_visible(sent), "{sent:?}");
}

#[test]
fn a_close_to_the_tray_hides_with_the_animation_off() {
    let ctx = themed();
    let mut app = app(System::Macos);
    tray_on(&mut app);
    let told = animations_on(&mut app);
    let sent = logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden && !app.quitting);
    told_as_sent(&told, &sent, &[false]);
}

#[test]
fn a_restart_fired_by_the_rule_hides_with_the_animation_off() {
    let mut rig = restarting();
    let told = animations_on(&mut rig.app);
    let sent = rig.fire(0);
    told_as_sent(&told, &sent, &[false]);
}

#[test]
fn a_restart_fired_by_the_button_hides_with_the_animation_off() {
    let mut rig = restarting();
    rig.script.front.set(Frontmost::Busy);
    rig.drawn(0);
    assert_eq!(
        rig.script.launches(),
        0,
        "the premise: not fired by the rule"
    );
    let told = animations_on(&mut rig.app);
    let sent = rig.press_sent(RESTART_BUTTON, 100);
    assert_eq!(rig.script.launches(), 1);
    told_as_sent(&told, &sent, &[false]);
}

#[test]
fn a_close_that_quits_hides_with_the_animation_off() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let told = animations_on(&mut app);
    let sent = logic(&ctx, &mut app, Some(true), true);
    assert!(app.quitting);
    told_as_sent(&told, &sent, &[false]);
}

#[test]
fn the_trays_open_shows_with_the_animation_on() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden, "the premise: hidden to the tray");
    let told = animations_on(&mut app);
    record.borrow_mut().queued.push(TrayEvent::Open);
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(!app.hidden);
    told_as_sent(&told, &sent, &[true]);
}

#[test]
fn the_opened_again_notice_shows_with_the_animation_on() {
    let ctx = themed();
    let mut app = app(System::Macos);
    tray_on(&mut app);
    let opened = opened_again_on(&mut app);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden, "the premise: hidden to the tray");
    let told = animations_on(&mut app);
    opened.send(()).expect("the receiver");
    let sent = logic(&ctx, &mut app, Some(false), false);
    assert!(!app.hidden);
    told_as_sent(&told, &sent, &[true]);
}

#[test]
fn a_failed_restart_returns_with_the_animation_on() {
    let mut rig = restarting();
    rig.fire(0);
    let told = animations_on(&mut rig.app);
    rig.script.lock.set(Retake::Taken);
    rig.script.answer(Launch::Refused);
    let sent = rig.logic(100, Some(false));
    assert_eq!(rig.app.attempt, Attempt::Failed);
    told_as_sent(&told, &sent, &[true]);
}

#[test]
fn a_close_and_a_tray_open_in_one_pass_end_shown_with_the_animation_on() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    let told = animations_on(&mut app);
    record.borrow_mut().queued.push(TrayEvent::Open);
    let sent = logic(&ctx, &mut app, Some(true), true);
    assert!(!app.hidden && !app.quitting);
    told_as_sent(&told, &sent, &[false, true]);
}

#[test]
fn hide_show_hide_is_off_on_off() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let record = tray_on(&mut app);
    let told = animations_on(&mut app);
    logic(&ctx, &mut app, Some(true), true);
    record.borrow_mut().queued.push(TrayEvent::Open);
    logic(&ctx, &mut app, Some(false), false);
    logic(&ctx, &mut app, Some(true), true);
    assert!(app.hidden);
    assert_eq!(*told.borrow(), [false, true, false]);
}

#[test]
fn a_pass_that_neither_hides_nor_shows_sets_no_animation() {
    let ctx = themed();
    let mut app = app(System::Macos);
    tray_on(&mut app);
    let told = animations_on(&mut app);
    let mut sent = logic(&ctx, &mut app, Some(true), false);
    sent.extend(full(&ctx, &mut app, Some(true), false));
    sent.extend(full(&ctx, &mut app, Some(false), false));
    told_as_sent(&told, &sent, &[]);
}

/// The window is shown and hidden only through `App::set_window_visible`,
/// so no path can show or hide it without the animation's switch. Read by
/// lines, so it holds for a checkout with either line ending; both are
/// checked.
#[test]
fn every_visible_command_goes_through_the_one_helper() {
    for ending in ["\n", "\r\n"] {
        let with = |text: &str| text.replace("\r\n", "\n").replace('\n', ending);
        let call = concat!("ViewportCommand::Visible", "(");
        assert_eq!(calls_outside_tests(call, &with), 1, "{call} outside tests");
        let file = compact_outside_tests(&with(include_str!("../app.rs")));
        let helper = concat!(
            "fnset_window_visible(&self,ctx:&egui::Context,visible:bool){",
            "(self.animate_window)(visible);",
            "ctx.send_viewport_cmd(ViewportCommand::Visible",
            "(visible));}"
        );
        assert!(file.contains(helper), "the helper's body");
    }
}

/// [`run`] gives the app the platform's switch, once. This source-text
/// test is the only guard of that wiring: every other test gives the app a
/// recording switch, and the platform's needs a window on the main thread.
#[test]
fn the_app_switches_the_animation_through_the_platform() {
    for ending in ["\n", "\r\n"] {
        let with = |text: &str| text.replace("\r\n", "\n").replace('\n', ending);
        let file = compact_outside_tests(&with(include_str!("../app.rs")));
        let start = file.find("pubfnrun(").expect("run");
        let body = &file[start..];
        let body = &body[..body.find("Ok(Box::new(app))").expect("the app")];
        let seam = concat!(
            "app.animate_window=Box::new(platform::window",
            "_animation);"
        );
        assert_eq!(body.matches(seam).count(), 1, "{body}");
    }
}

// The waiting frames: their sentence and their ring.

const CHECKING_UPDATE: &str = "setup-checking-update";
const FINDING_FRAME: Option<SetupStep> = Some(SetupStep::Driver(DriverStep::Finding));

impl Restarting {
    /// A drawn pass at `ms` of a shown window (as [`frame`] gives it); its
    /// tree.
    fn drawn_tree(&mut self, ms: u64) -> Tree {
        let at = self.at(ms);
        let app = &mut self.app;
        frame(&self.ctx, Vec::new(), |ui| app.both_at(ui, at))
    }
}

/// The restart rig with the driver answering `state` and `listed`, the
/// camera system free to open.
fn waiting_rig(state: DriverSetup, listed: Option<bool>) -> Restarting {
    let rig = restarting();
    rig.driver.set(state, listed);
    rig
}

/// The checking frame of the launch: the state not known, no look yet.
fn checking_rig() -> Restarting {
    waiting_rig(DriverSetup::Unknown, None)
}

/// Whether `tree` paints the ring.
fn ring_in(tree: &Tree) -> bool {
    !crate::window::setup_view::painted_rings(tree).is_empty()
}

/// The sentence follows the driver's `replacing` on the checking frame,
/// whatever led to it: the launch's checking and the restart's hold alike.
#[test]
fn the_waiting_sentence_follows_replacing() {
    let mut rig = checking_rig();
    for (ms, replacing) in [(0, false), (100, true), (200, false)] {
        rig.driver.set_replacing(replacing);
        let tree = rig.drawn_tree(ms);
        assert_eq!(rig.step(), WAITING, "{ms}");
        let (said, unsaid) = if replacing {
            (CHECKING_UPDATE, CHECKING)
        } else {
            (CHECKING, CHECKING_UPDATE)
        };
        assert!(shows_id(&rig.app, &tree, said), "{ms}");
        assert!(!shows_id(&rig.app, &tree, unsaid), "{ms}");
    }
    // The restart's hold: a loop that runs keeps the waiting frame.
    let (mut rig, _) = restarting_alive();
    rig.driver.set_replacing(true);
    let tree = rig.drawn_tree(0);
    assert_eq!(rig.app.restart, Restart::Hold, "the premise");
    assert_eq!(rig.step(), WAITING);
    assert!(shows_id(&rig.app, &tree, CHECKING_UPDATE));
    assert!(!shows_id(&rig.app, &tree, CHECKING));
}

/// The finding frame keeps its own headline and sentence while the
/// driver replaces Garim Camera.
#[test]
fn the_finding_frame_keeps_its_words() {
    let mut rig = waiting_rig(DriverSetup::Finding, None);
    for replacing in [false, true] {
        rig.driver.set_replacing(replacing);
        let tree = rig.drawn_tree(0);
        assert_eq!(rig.step(), FINDING_FRAME, "{replacing}");
        assert!(shows_id(&rig.app, &tree, FINDING_TITLE), "{replacing}");
        assert!(
            shows_id(&rig.app, &tree, "setup-finding-body"),
            "{replacing}"
        );
        assert!(!shows_id(&rig.app, &tree, CHECKING), "{replacing}");
        assert!(!shows_id(&rig.app, &tree, CHECKING_UPDATE), "{replacing}");
    }
}

/// A first approval under the shut gate: the driver's `Finding` stands as
/// the finding frame, with its ring after the delay.
#[test]
fn the_finding_frame_stands_under_a_shut_gate() {
    let mut rig = waiting_rig(DriverSetup::Finding, None);
    rig.driver.set_may_open(false);
    let tree = rig.drawn_tree(0);
    assert_eq!(rig.step(), FINDING_FRAME);
    assert!(shows_id(&rig.app, &tree, FINDING_TITLE));
    assert!(!ring_in(&tree), "before the delay");
    let tree = rig.drawn_tree(1_000);
    assert_eq!(rig.step(), FINDING_FRAME);
    assert!(ring_in(&tree), "after the delay");
}

/// An approval that completed inside the launch step (state not known,
/// gate shut, nothing being replaced) reads the checking frame's ordinary
/// sentence. The window reads no launch step of its own: its driver seam
/// gives the snapshot, so a fake whose step was never ended stands for it.
#[test]
fn a_first_approval_inside_the_launch_step_reads_the_ordinary_sentence() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let (handle, control) = fake_driver_setup();
    control.set(DriverSetup::Unknown, None);
    control.set_may_open(false);
    app.driver = DriverSetupSeam::of(handle);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(app.setup(), WAITING);
    assert!(shows_id(&app, &tree, CHECKING));
    assert!(!shows_id(&app, &tree, CHECKING_UPDATE));
}

/// No ring until a second after the waiting frame began; each pass before
/// it asks for one pass at that moment, and none at the window's pace.
#[test]
fn no_ring_before_the_delay_and_one_pass_is_asked_for_at_it() {
    let mut rig = checking_rig();
    let seen = repaints(&rig.ctx);
    for (ms, left) in [(0, 1_000), (400, 600), (999, 1)] {
        seen.lock().expect("the list").clear();
        let tree = rig.drawn_tree(ms);
        assert!(!ring_in(&tree), "{ms}");
        assert!(asked(&seen, Duration::from_millis(left)), "{ms}: {seen:?}");
        assert!(!asked(&seen, REPAINT), "{ms}: {seen:?}");
    }
    let tree = rig.drawn_tree(1_000);
    assert!(ring_in(&tree), "at the delay");
}

/// The clock starts on the first pass of the waiting frames, drawn or not,
/// and runs on through passes that draw nothing and through a flip
/// between checking and the finding frame; another frame clears it.
#[test]
fn the_delay_survives_hidden_passes_and_a_flip_between_checking_and_finding() {
    let mut rig = checking_rig();
    rig.logic(0, Some(false));
    assert_eq!(rig.app.waiting_since, Some(rig.at(0)));
    rig.logic(300, Some(false));
    rig.driver.set(DriverSetup::Finding, None);
    let tree = rig.drawn_tree(500);
    assert_eq!(rig.step(), FINDING_FRAME);
    assert!(!ring_in(&tree), "500");
    rig.driver.set(DriverSetup::Unknown, None);
    rig.logic(700, Some(false));
    let tree = rig.drawn_tree(1_000);
    assert_eq!(rig.step(), WAITING);
    assert!(ring_in(&tree), "one second after the first pass");
    assert_eq!(rig.app.waiting_since, Some(rig.at(0)));
    // Another frame clears it; the waiting frame then starts afresh.
    rig.driver.set(DriverSetup::NotRequested, UNLISTED);
    rig.drawn_tree(1_100);
    assert_eq!(rig.app.waiting_since, None);
    rig.driver.set(DriverSetup::Unknown, None);
    let tree = rig.drawn_tree(1_200);
    assert!(!ring_in(&tree), "afresh");
    assert_eq!(rig.app.waiting_since, Some(rig.at(1_200)));
}

#[test]
fn a_change_of_sentence_does_not_restart_the_rings_delay() {
    let mut rig = checking_rig();
    rig.drawn_tree(0);
    rig.driver.set_replacing(true);
    let tree = rig.drawn_tree(500);
    assert!(shows_id(&rig.app, &tree, CHECKING_UPDATE));
    let tree = rig.drawn_tree(1_000);
    assert!(shows_id(&rig.app, &tree, CHECKING_UPDATE));
    assert!(ring_in(&tree));
    assert_eq!(rig.app.waiting_since, Some(rig.at(0)));
}

/// While the ring turns every drawn pass asks for the window's pace, with
/// "Reduce motion" too (the ring turns slower there; it does not stand).
#[test]
fn the_ring_asks_for_the_windows_pace() {
    for reduce_motion in [false, true] {
        let mut rig = checking_rig();
        rig.script.reduce_motion.set(reduce_motion);
        let seen = repaints(&rig.ctx);
        rig.drawn_tree(0);
        for ms in [1_000, 1_033, 2_000, 5_000] {
            seen.lock().expect("the list").clear();
            let tree = rig.drawn_tree(ms);
            assert!(ring_in(&tree), "{reduce_motion} {ms}");
            assert!(asked(&seen, REPAINT), "{reduce_motion} {ms}: {seen:?}");
        }
    }
}

/// The ring is drawn by the painter alone: the accessibility tree of a
/// waiting frame is the same, node for node, before and after the delay.
#[test]
fn the_waiting_frames_tree_is_the_same_before_and_after_the_delay() {
    for (state, step) in [
        (DriverSetup::Unknown, WAITING),
        (DriverSetup::Finding, FINDING_FRAME),
    ] {
        let mut rig = waiting_rig(state, None);
        rig.drawn_tree(0);
        let before = rig.drawn_tree(900);
        let after = rig.drawn_tree(1_100);
        assert_eq!(rig.step(), step);
        assert!(!ring_in(&before) && ring_in(&after), "{step:?}");
        assert_eq!(before.ids, after.ids, "{step:?}");
        assert_eq!(before.nodes, after.nodes, "{step:?}");
    }
}

/// A rig on each frame that is neither checking nor the finding frame:
/// every other setup frame and the main view (`None`), with the step it
/// shows.
fn other_frames() -> Vec<(Restarting, Option<SetupStep>)> {
    use DriverStep as S;
    use SetupFailure as F;
    let failed = |failure| DriverSetup::Failed(failure);
    let cases = [
        (
            DriverSetup::NotRequested,
            UNLISTED,
            Some(SetupStep::Driver(S::Install)),
        ),
        (
            DriverSetup::AwaitingApproval,
            UNLISTED,
            Some(SetupStep::Driver(S::SwitchOn)),
        ),
        (
            DriverSetup::AfterRestart,
            UNLISTED,
            Some(SetupStep::Driver(S::RestartMac)),
        ),
        (
            failed(F::NotInstalledBundle),
            UNLISTED,
            Some(SetupStep::Driver(S::MoveToApplications)),
        ),
        (
            failed(F::BlockedByPolicy),
            UNLISTED,
            Some(SetupStep::Driver(S::Blocked)),
        ),
        (
            failed(F::Other),
            UNLISTED,
            Some(SetupStep::Driver(S::Failed)),
        ),
        (
            failed(F::StateUnreadable),
            UNLISTED,
            Some(SetupStep::Driver(S::Unreadable)),
        ),
        (DriverSetup::Approved, LISTED, None),
    ];
    let mut rigs: Vec<_> = cases
        .into_iter()
        .map(|(state, listed, expected)| (waiting_rig(state, listed), expected))
        .collect();
    // The restart's three screens.
    let rig = waiting_rig(DriverSetup::ApprovedNotVisible, UNLISTED);
    rig.script.front.set(Frontmost::Busy);
    rigs.push((rig, SCREEN_3));
    let mut rig = waiting_rig(DriverSetup::ApprovedNotVisible, UNLISTED);
    rig.app.attempt = Attempt::Failed;
    rigs.push((rig, SCREEN_5));
    let rig = restarting_on(
        themed(),
        app(System::Macos),
        DriverSetup::ApprovedNotVisible,
        true,
    );
    rigs.push((rig, Some(SetupStep::Driver(S::StillMissing))));
    // The camera access step.
    let mut rig = waiting_rig(DriverSetup::Approved, LISTED);
    rig.app.access = CameraAccess {
        status: Box::new(|| Access::Pending),
        request: Box::new(|| {}),
        set_wake: Box::new(drop),
    };
    rigs.push((rig, Some(SetupStep::CameraAccess)));
    rigs
}

/// Every other setup frame, and the main view, has no ring, however long
/// it stands.
#[test]
fn only_the_waiting_and_finding_frames_have_a_ring() {
    for (mut rig, expected) in other_frames() {
        for ms in [0, 1_000, 5_000] {
            let tree = rig.drawn_tree(ms);
            assert_eq!(rig.step(), expected, "{ms}");
            assert!(!ring_in(&tree), "{expected:?} {ms}");
        }
    }
}

/// No setup frame but the waiting ones asks for the ring's passes: no pass
/// at the window's pace and none at the ring's delay, however long it
/// stands (the main view, which asks for the window's pace for its
/// picture, is left out). A ring that turned on checking asks for nothing
/// once the step has left the waiting frames.
#[test]
fn no_frame_but_the_waiting_ones_asks_for_the_rings_passes() {
    for (mut rig, expected) in other_frames() {
        if expected.is_none() {
            continue;
        }
        let seen = repaints(&rig.ctx);
        for ms in [0, 1_000, 5_000] {
            seen.lock().expect("the list").clear();
            rig.drawn_tree(ms);
            assert_eq!(rig.step(), expected, "{ms}");
            assert!(!asked(&seen, REPAINT), "{expected:?} {ms}: {seen:?}");
            assert!(!asked(&seen, RING_AFTER), "{expected:?} {ms}: {seen:?}");
        }
    }
    let mut rig = checking_rig();
    let seen = repaints(&rig.ctx);
    rig.drawn_tree(0);
    assert!(asked(&seen, RING_AFTER), "the premise: the delay's pass");
    assert!(ring_in(&rig.drawn_tree(1_500)), "the premise: the ring");
    assert!(asked(&seen, REPAINT), "the premise: the ring's pace");
    rig.driver.set(DriverSetup::NotRequested, UNLISTED);
    seen.lock().expect("the list").clear();
    rig.drawn_tree(1_600);
    assert_eq!(rig.step(), Some(SetupStep::Driver(DriverStep::Install)));
    assert!(!asked(&seen, REPAINT), "{seen:?}");
}

/// A window hidden to the tray, or out of sight while a launch is under
/// way, draws no waiting frame: its passes (logic and ui both) read no
/// "Reduce motion", paint no ring and ask for no pass for one. While
/// launching, the launch's own wait asks for the window's pace once per
/// pass; the ring would ask a second time.
#[test]
fn a_hidden_or_launching_window_reads_no_motion_and_asks_for_no_ring_pass() {
    for launching in [false, true] {
        let mut rig = checking_rig();
        if launching {
            rig.app.attempt = Attempt::Launching;
            rig.app.launch_deadline = Some(rig.at(60_000));
        } else {
            rig.app.hidden = true;
        }
        let seen = repaints(&rig.ctx);
        for ms in [0, 1_500] {
            seen.lock().expect("the list").clear();
            let tree = rig.drawn_tree(ms);
            assert_eq!(rig.step(), WAITING, "{launching} {ms}");
            assert!(!ring_in(&tree), "{launching} {ms}");
            let paced = seen
                .lock()
                .expect("the list")
                .iter()
                .filter(|delay| **delay == REPAINT)
                .count();
            assert_eq!(paced, usize::from(launching), "{launching} {ms}: {seen:?}");
            assert!(!asked(&seen, RING_AFTER), "{launching} {ms}: {seen:?}");
        }
        assert_eq!(rig.script.motion_reads.get(), 0, "{launching}");
    }
}

/// "Reduce motion" is read once on each drawn pass of a waiting frame,
/// and on no other pass.
#[test]
fn reduce_motion_is_read_only_on_a_drawn_waiting_frame() {
    let mut rig = checking_rig();
    let reads = Rc::clone(&rig.script.motion_reads);
    rig.logic(0, Some(true));
    rig.logic(1_500, Some(false));
    assert_eq!(reads.get(), 0, "logic-only passes");
    rig.drawn_tree(1_600);
    assert_eq!(reads.get(), 1, "a drawn pass after the delay");
    rig.drawn_tree(1_700);
    assert_eq!(reads.get(), 2, "the next");
    rig.driver.set(DriverSetup::Finding, None);
    rig.drawn_tree(1_800);
    assert_eq!(reads.get(), 3, "the finding frame");
    rig.driver.set(DriverSetup::NotRequested, UNLISTED);
    rig.drawn_tree(3_000);
    rig.driver.set(DriverSetup::Approved, LISTED);
    rig.drawn_tree(4_000);
    assert_eq!(reads.get(), 3, "another screen and the main view");
}

/// The lines about the window's frame logged while `run` runs.
fn frame_lines(run: impl FnOnce()) -> Vec<String> {
    crate::test_log::captured(run)
        .lines()
        .filter(|line| line.contains("setup: the window's frame changed"))
        .map(str::to_owned)
        .collect()
}

/// One INFO line per change of the frame the window shows or would show,
/// with the frame's name, the first frame of a run included; none while
/// it stays. The restart's waiting frame is the checking frame, so its
/// name is `checking`: a run of checking, screen 3, the restart's waiting
/// frame, then the main view logs four lines.
#[test]
fn the_frame_change_is_logged_once_per_change_with_its_name() {
    let mut rig = checking_rig();
    rig.script.front.set(Frontmost::Busy);
    let lines = frame_lines(|| {
        rig.drawn_tree(0);
        rig.drawn_tree(100);
        rig.driver.set(DriverSetup::ApprovedNotVisible, UNLISTED);
        rig.drawn_tree(200);
        rig.drawn_tree(300);
        assert_eq!(rig.step(), SCREEN_3, "the premise");
        rig.script.front.set(Frontmost::Clear);
        rig.drawn_tree(400);
        assert_eq!(rig.step(), WAITING, "the premise: fired");
        rig.logic(500, Some(true));
        rig.driver.set(DriverSetup::Approved, LISTED);
        rig.logic(600, Some(true));
        rig.logic(700, Some(true));
        assert_eq!(rig.step(), None, "the premise");
    });
    let names = ["checking", "restart", "checking", "none"];
    assert_eq!(lines.len(), names.len(), "{lines:?}");
    for (line, name) in lines.iter().zip(names) {
        assert!(line.contains(" INFO "), "{lines:?}");
        assert!(
            line.contains(&format!("frame=\"{name}\"")),
            "{name}: {lines:?}"
        );
    }
    let mut rig = checking_rig();
    let lines = frame_lines(|| {
        for ms in 0..100 {
            rig.drawn_tree(ms * 10);
        }
    });
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("frame=\"checking\""), "{lines:?}");
}

use crate::artwork::{BackgroundPicture, Backgrounds, PickFailed};

/// The picture in use at the pick tests' start.
const START: BackgroundPicture = BackgroundPicture::LivingRoom;

/// The test's side of the pick worker: the picture of each decode as it
/// begins, the gate that lets one decode return, the worker's wake, and how
/// many decodes were made.
struct PickRig {
    calls: std::sync::mpsc::Receiver<BackgroundPicture>,
    gate: std::sync::mpsc::Sender<()>,
    woken: std::sync::mpsc::Receiver<()>,
    decodes: Arc<AtomicU64>,
}

impl PickRig {
    /// Waits for the decode of `picture` to begin, lets it return, and
    /// waits for the worker's wake, which comes after its result is sent.
    fn release(&self, picture: BackgroundPicture) {
        self.began(picture);
        self.finish();
    }

    /// Waits for the decode of `picture` to begin: the worker has taken it
    /// from its mailbox.
    fn began(&self, picture: BackgroundPicture) {
        assert_eq!(self.calls.recv_timeout(GUARD), Ok(picture));
    }

    /// Lets the decode that began return, and waits for the worker's wake.
    fn finish(&self) {
        self.gate.send(()).expect("the decode waits");
        self.woken.recv_timeout(GUARD).expect("the worker's wake");
    }

    fn decodes(&self) -> u64 {
        self.decodes.load(Ordering::SeqCst)
    }
}

/// A picture of one pixel whose width is `width`: the tests tell decodes
/// apart by it in the current entry's print ([`current_entry`]).
fn picture_of_width(width: u32) -> garim_render::CoverPicture {
    let bgra = [0x10, 0x20, 0x30, 0xFF].repeat(width as usize);
    garim_render::CoverPicture::new(width, 1, bgra.into()).expect("a picture")
}

/// The slot's current entry as its `Debug` prints it, read under the
/// slot's lock: the window's pick worker takes that lock, and the derived
/// `Debug` of `Backgrounds` prints no fields while it is held.
fn current_entry(backgrounds: &Backgrounds) -> String {
    backgrounds.current_entry_text()
}

/// Whether the slot's current picture is `picture`, from the decode whose
/// picture is `width` wide.
fn current_is(backgrounds: &Backgrounds, picture: BackgroundPicture, width: u32) -> bool {
    let expected = format!(
        "id: {}, decoded: Some(CoverPicture {{ width: {width},",
        picture.id()
    );
    current_entry(backgrounds).contains(&expected)
}

/// Gives `app` the slot `backgrounds` (its current picture [`START`],
/// ready), a decode that reports each call, waits for the rig's gate, then
/// fails as `fails` says or returns a picture as wide as the decode's
/// number (1 for the first), fitted to the size it is given; and a wake
/// that signals the rig.
fn picks_on(
    app: &mut App,
    backgrounds: &Backgrounds,
    fails: fn(BackgroundPicture) -> Option<PickFailed>,
) -> PickRig {
    let (call, calls) = std::sync::mpsc::channel();
    let (gate, opened) = std::sync::mpsc::channel::<()>();
    let (wake, woken) = std::sync::mpsc::channel();
    let opened = Mutex::new(opened);
    let decodes = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&decodes);
    app.backgrounds = Some(backgrounds.clone());
    app.ready = Some(START.id());
    app.decode = Arc::new(move |picture, size| {
        let number = counted.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = call.send(picture);
        let _ = opened.lock().expect("the gate").recv_timeout(GUARD);
        if let Some(failed) = fails(picture) {
            return Err(failed);
        }
        let decoded = picture_of_width(number as u32);
        let fitted = size.map(|size| {
            let fit = garim_render::FittedPicture::fit(&decoded, size).expect("a fit");
            (size, fit)
        });
        Ok((decoded, fitted))
    });
    app.pick_wake = Arc::new(move || {
        let _ = wake.send(());
    });
    PickRig {
        calls,
        gate,
        woken,
        decodes,
    }
}

/// The stored settings of the pick tests: 배경 이미지, so the picture is in
/// use and the settings name it.
fn under_the_picture() -> UserSettings {
    UserSettings {
        background: garim_render::BackgroundEffect::Picture,
        background_picture: START,
        ..styled(CoverStyle::Mosaic)
    }
}

/// An app on a [`Remembers`] source storing [`under_the_picture`], with a
/// slot holding [`START`] and the pick rig; the slot and what the source
/// remembers.
fn picking(fails: fn(BackgroundPicture) -> Option<PickFailed>) -> Picking {
    let (mut app, seen) = remembering();
    app.saved = Saved::new(under_the_picture(), CameraChoice::Automatic, None);
    let backgrounds = Backgrounds::of(START.id(), Some(picture_of_width(100)));
    let rig = picks_on(&mut app, &backgrounds, fails);
    Picking {
        app,
        seen,
        backgrounds,
        rig,
        starts: 0,
        ctx: themed(),
    }
}

struct Picking {
    app: App,
    seen: Arc<Mutex<Vec<pipeline::Settings>>>,
    backgrounds: Backgrounds,
    rig: PickRig,
    starts: usize,
    ctx: egui::Context,
}

impl Picking {
    /// The user picks `picture` in the window.
    fn pick(&mut self, picture: BackgroundPicture) {
        let next = UserSettings {
            background_picture: picture,
            ..self.app.saved.user
        };
        self.app.choose(next, Instant::now());
    }

    /// One logic pass: the worker's results are taken.
    fn logic(&mut self) {
        logic(&self.ctx, &mut self.app, Some(true), false);
    }

    /// The picture the keeper's settings name, read from a start it is
    /// made to try.
    fn keepers_picture(&mut self) -> Option<NonZeroU8> {
        self.app.keeper.not_shown();
        self.app.keeper.shown(Instant::now());
        self.starts += 1;
        start_number(&self.app, &self.seen, self.starts)
            .render
            .picture
    }
}

/// The pick posts one decode; until it is ready the settings still name the
/// old picture and the slot still holds it; then both name the new one.
#[test]
fn a_pick_posts_one_decode_and_keeps_the_old_picture_until_it_is_ready() {
    let mut run = picking(|_| None);
    run.pick(BackgroundPicture::Sea);
    assert_eq!(
        run.app.saved.user.background_picture,
        BackgroundPicture::Sea
    );
    assert_eq!(run.keepers_picture(), Some(START.id()));
    assert!(current_is(&run.backgrounds, START, 100));
    run.rig.release(BackgroundPicture::Sea);
    assert_eq!(run.app.ready, Some(START.id()), "taken before a logic pass");
    run.logic();
    assert_eq!(run.app.ready, Some(BackgroundPicture::Sea.id()));
    assert!(current_is(&run.backgrounds, BackgroundPicture::Sea, 1));
    assert_eq!(run.keepers_picture(), Some(BackgroundPicture::Sea.id()));
    assert_eq!(run.rig.decodes(), 1);
}

#[test]
fn another_setting_changed_during_a_decode_sends_the_old_picture() {
    use crate::settings::Swatch;
    let mut run = picking(|_| None);
    run.pick(BackgroundPicture::Sea);
    let recoloured = UserSettings {
        colour: Swatch::Blue,
        ..run.app.saved.user
    };
    run.app.choose(recoloured, Instant::now());
    let start = {
        run.app.keeper.not_shown();
        run.app.keeper.shown(Instant::now());
        run.starts += 1;
        start_number(&run.app, &run.seen, run.starts)
    };
    assert_eq!(start.render.colour, Swatch::Blue.bgr());
    assert_eq!(start.render.picture, Some(START.id()));
    run.rig.release(BackgroundPicture::Sea);
    run.logic();
    assert_eq!(run.keepers_picture(), Some(BackgroundPicture::Sea.id()));
    assert_eq!(run.rig.decodes(), 1);
}

#[test]
fn a_second_pick_during_a_decode_wins_and_the_first_never_shows() {
    let mut run = picking(|_| None);
    run.pick(BackgroundPicture::Sea);
    run.rig.began(BackgroundPicture::Sea);
    run.pick(BackgroundPicture::Lake);
    run.rig.finish();
    run.logic();
    assert_eq!(run.app.ready, Some(START.id()), "the first was taken");
    assert!(current_is(&run.backgrounds, START, 100));
    run.rig.release(BackgroundPicture::Lake);
    run.logic();
    assert_eq!(run.app.ready, Some(BackgroundPicture::Lake.id()));
    assert!(current_is(&run.backgrounds, BackgroundPicture::Lake, 2));
    assert_eq!(run.keepers_picture(), Some(BackgroundPicture::Lake.id()));
}

#[test]
fn choosing_the_ready_picture_posts_nothing() {
    let mut run = picking(|_| None);
    run.pick(BackgroundPicture::Sea);
    run.pick(START);
    run.rig.release(BackgroundPicture::Sea);
    run.logic();
    assert_eq!(run.app.ready, Some(START.id()));
    assert!(current_is(&run.backgrounds, START, 100));
    assert_eq!(run.rig.decodes(), 1);
    assert!(run.rig.calls.try_recv().is_err(), "a second decode began");
}

/// A frame size and a tiny artwork, so a test can record a loop's start
/// size in the slot as the source's factory does.
fn record_a_loop_start(backgrounds: &Backgrounds, size: FrameSize) {
    let grey = Arc::new(garim_render::Artwork::new(1, vec![0x80, 0x80, 0x80, 0xFF]).expect("art"));
    let covers = garim_render::CoverArtwork {
        mask: Arc::clone(&grey),
        emoji: std::array::from_fn(|_| Arc::clone(&grey)),
        own: None,
        whole_frame: None,
    };
    let artwork = crate::artwork::BundledArtwork {
        covers,
        backgrounds: backgrounds.clone(),
        own: crate::artwork::OwnCovers::default(),
    };
    let _factory = crate::artwork::cover_factory(Ok(artwork), size);
}

/// A loop started at another size while the decode ran: the result's fit
/// is stale, nothing is installed, the picture is decoded again for the new
/// size and then applied.
#[test]
fn a_result_fitted_for_a_stale_size_is_posted_again_and_then_applied() {
    let mut run = picking(|_| None);
    record_a_loop_start(&run.backgrounds, loop_size());
    run.pick(BackgroundPicture::Sea);
    assert_eq!(
        run.rig.calls.recv_timeout(GUARD),
        Ok(BackgroundPicture::Sea)
    );
    let other = FrameSize::new(32, 18).expect("a size");
    record_a_loop_start(&run.backgrounds, other);
    run.rig.gate.send(()).expect("the decode waits");
    run.rig.woken.recv_timeout(GUARD).expect("the wake");
    run.logic();
    assert_eq!(run.app.ready, Some(START.id()));
    assert!(current_is(&run.backgrounds, START, 100));
    run.rig.release(BackgroundPicture::Sea);
    run.logic();
    assert_eq!(run.app.ready, Some(BackgroundPicture::Sea.id()));
    assert!(current_is(&run.backgrounds, BackgroundPicture::Sea, 2));
    assert_eq!(run.rig.decodes(), 2);
}

fn decode_fails(picture: BackgroundPicture) -> Option<PickFailed> {
    (picture == BackgroundPicture::Sea).then_some(PickFailed::Decode)
}

fn fit_fails(picture: BackgroundPicture) -> Option<PickFailed> {
    (picture == BackgroundPicture::Sea).then_some(PickFailed::Fit)
}

/// A failed decode installs nothing, warns once naming the picture, and
/// puts the chosen picture back to the ready one; nothing is retried.
#[test]
fn a_failed_decode_keeps_the_old_picture_and_puts_the_choice_back() {
    let mut run = picking(decode_fails);
    run.pick(BackgroundPicture::Sea);
    run.rig.release(BackgroundPicture::Sea);
    let ((), warnings) = crate::test_log::warnings_during(|| run.logic());
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("picture=\"sea\""), "{warnings:?}");
    assert_eq!(run.app.saved.user.background_picture, START);
    assert_eq!(run.app.ready, Some(START.id()));
    assert!(current_is(&run.backgrounds, START, 100));
    assert_eq!(run.keepers_picture(), Some(START.id()));
    run.logic();
    assert_eq!(run.rig.decodes(), 1);
}

#[test]
fn a_failed_fit_is_not_retried() {
    let mut run = picking(fit_fails);
    run.pick(BackgroundPicture::Sea);
    run.rig.release(BackgroundPicture::Sea);
    run.logic();
    run.logic();
    assert_eq!(run.app.saved.user.background_picture, START);
    assert_eq!(run.rig.decodes(), 1);
    assert!(run.rig.calls.try_recv().is_err(), "a second decode began");
}

/// A colour changed while a decode is held, and after a decode failed,
/// posts no decode.
#[test]
fn a_setting_change_during_or_after_a_failed_decode_posts_nothing() {
    use crate::settings::Swatch;
    let mut run = picking(decode_fails);
    run.pick(BackgroundPicture::Sea);
    let blue = UserSettings {
        colour: Swatch::Blue,
        ..run.app.saved.user
    };
    run.app.choose(blue, Instant::now());
    run.rig.release(BackgroundPicture::Sea);
    run.logic();
    let pink = UserSettings {
        colour: Swatch::Pink,
        ..run.app.saved.user
    };
    run.app.choose(pink, Instant::now());
    run.logic();
    assert_eq!(run.rig.decodes(), 1);
    assert!(run.rig.calls.try_recv().is_err(), "a second decode began");
}

/// A result for the picture that is already ready is not installed again:
/// the second decode of `Sea` (posted while the first ran) is dropped.
#[test]
fn a_result_for_the_ready_picture_is_dropped() {
    let mut run = picking(|_| None);
    run.pick(BackgroundPicture::Sea);
    run.rig.began(BackgroundPicture::Sea);
    run.pick(BackgroundPicture::Lake);
    run.pick(BackgroundPicture::Sea);
    run.rig.finish();
    run.logic();
    assert_eq!(run.app.ready, Some(BackgroundPicture::Sea.id()));
    run.rig.release(BackgroundPicture::Sea);
    run.logic();
    assert!(current_is(&run.backgrounds, BackgroundPicture::Sea, 1));
    assert_eq!(run.rig.decodes(), 2);
}

/// The pick is saved as any choice is: once it has stood for `SAVE_AFTER`.
#[test]
fn a_pick_is_saved_by_the_ordinary_rule() {
    let scratch = Scratch::new("picked");
    let mut run = picking(|_| None);
    run.app.saved = Saved::new(
        under_the_picture(),
        CameraChoice::Automatic,
        Some(scratch.file()),
    );
    run.pick(BackgroundPicture::Studio);
    logic_at(&run.ctx, &mut run.app, Some(true), Instant::now());
    assert_eq!(written(&scratch.file()), None, "written before it stood");
    logic_at(
        &run.ctx,
        &mut run.app,
        Some(true),
        Instant::now() + SAVE_AFTER,
    );
    let stored = written(&scratch.file()).expect("the file");
    assert_eq!(stored.background_picture, BackgroundPicture::Studio);
    run.rig.release(BackgroundPicture::Studio);
}

/// Drops its sender when dropped: the decode that holds it is gone.
struct Guard(std::sync::mpsc::Sender<()>);

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

#[test]
fn the_worker_ends_when_the_app_is_dropped() {
    let mut run = picking(|_| None);
    let (gone, dropped) = std::sync::mpsc::channel();
    let guard = Guard(gone);
    let inner = Arc::clone(&run.app.decode);
    run.app.decode = Arc::new(move |picture, size| {
        let _held = &guard;
        inner(picture, size)
    });
    run.pick(BackgroundPicture::Sea);
    run.rig.release(BackgroundPicture::Sea);
    drop(run.app);
    assert_eq!(
        dropped.recv_timeout(GUARD),
        Ok(()),
        "the worker kept its decode"
    );
}

/// An app that was given no pictures (its artwork did not load) never
/// decodes: the choice is stored, nothing is posted.
#[test]
fn without_pictures_a_pick_does_nothing() {
    let mut run = picking(|_| None);
    run.app.backgrounds = None;
    run.pick(BackgroundPicture::Sea);
    run.logic();
    assert_eq!(run.rig.decodes(), 0);
    assert!(run.app.picks.is_none());
    assert_eq!(run.app.ready, Some(START.id()));
}

#[test]
fn a_worker_that_cannot_start_puts_the_choice_back() {
    let mut run = picking(|_| None);
    run.app.spawn = |_| Err(std::io::Error::other("no thread"));
    let ((), warnings) = crate::test_log::warnings_during(|| run.pick(BackgroundPicture::Sea));
    // The unsaved app also warns, once, that choices are not saved.
    let about_the_picture = warnings
        .iter()
        .filter(|line| line.contains("picture=\"sea\""))
        .count();
    assert_eq!(about_the_picture, 1, "{warnings:?}");
    assert_eq!(run.app.saved.user.background_picture, START);
    assert_eq!(run.rig.decodes(), 0);
    assert_eq!(run.app.ready, Some(START.id()));
}

/// A decode that panics ends the worker's thread. The thread's end wakes
/// the window (after its sender is gone, so the next pass sees the channel
/// closed): the choice is put back with one warning, and a later pick
/// starts a fresh worker that applies it.
#[test]
fn a_worker_that_panics_puts_the_choice_back_and_a_later_pick_works() {
    let mut run = picking(|_| None);
    let panicked = Arc::new(AtomicBool::new(false));
    let inner = Arc::clone(&run.app.decode);
    run.app.decode = Arc::new(move |picture, size| {
        if !panicked.swap(true, Ordering::SeqCst) {
            panic!("a decode that panics");
        }
        inner(picture, size)
    });
    run.pick(BackgroundPicture::Sea);
    run.rig
        .woken
        .recv_timeout(GUARD)
        .expect("the ended thread's wake");
    let ((), warnings) = crate::test_log::warnings_during(|| run.logic());
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("picture=\"sea\""), "{warnings:?}");
    assert!(run.app.picks.is_none(), "the dead worker was kept");
    assert_eq!(run.app.saved.user.background_picture, START);
    assert_eq!(run.app.ready, Some(START.id()));
    run.pick(BackgroundPicture::Lake);
    run.rig.release(BackgroundPicture::Lake);
    run.logic();
    assert_eq!(run.app.ready, Some(BackgroundPicture::Lake.id()));
    assert!(current_is(&run.backgrounds, BackgroundPicture::Lake, 1));
    assert_eq!(run.keepers_picture(), Some(BackgroundPicture::Lake.id()));
}

/// Two picks before the first's result, on a running loop: with no further
/// input after the decodes return, the loop's cover is built naming the
/// second picture.
#[test]
fn two_quick_picks_end_on_the_second_picture_without_further_input() {
    let built = Built::default();
    let mut run = reading_stored_into(under_the_picture(), true, Arc::clone(&built));
    let backgrounds = Backgrounds::of(START.id(), Some(picture_of_width(100)));
    let rig = picks_on(&mut run.app, &backgrounds, |_| None);
    let next = |picture| UserSettings {
        background_picture: picture,
        ..under_the_picture()
    };
    run.app.choose(next(BackgroundPicture::Sea), Instant::now());
    rig.began(BackgroundPicture::Sea);
    run.app
        .choose(next(BackgroundPicture::Lake), Instant::now());
    rig.finish();
    logic(&run.ctx, &mut run.app, Some(true), false);
    rig.release(BackgroundPicture::Lake);
    logic(&run.ctx, &mut run.app, Some(true), false);
    assert_eq!(run.app.ready, Some(BackgroundPicture::Lake.id()));
    // A keeper turn after the last settings: they are the loop's.
    assert!(run.app.keeper.wait_for_turn(GUARD));
    let before = run
        .app
        .keeper
        .view()
        .status
        .map_or(0, |status| status.composed_frames);
    run.deliver(100);
    await_view(&run, |view| {
        view.status
            .is_some_and(|status| status.composed_frames > before)
    });
    let lake = Some(BackgroundPicture::Lake.id());
    assert_eq!(*built.lock().expect("the built settings"), lake);
}

// The picker's screen.

/// An app on the main screen storing 배경 이미지, with pictures to pick and
/// the background model usable: the link 이미지 바꾸기 is shown.
fn with_pictures(system: System) -> App {
    let mut app = app(system);
    give_pictures(&mut app);
    app
}

fn give_pictures(app: &mut App) {
    app.saved = Saved::new(under_the_picture(), CameraChoice::Automatic, None);
    app.backgrounds = Some(Backgrounds::of(START.id(), Some(picture_of_width(100))));
    app.has_segmenter = true;
}

/// `app` on the picker after one main pass.
fn on_the_picker(ctx: &egui::Context, app: &mut App) -> Tree {
    pass_of(ctx, app);
    app.set_screen(ctx, Screen::Picker);
    pass_of(ctx, app)
}

const LINK_ID: &str = "controls-background-change";

#[test]
fn the_link_opens_the_picker() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    press(&ctx, &mut app, LINK_ID);
    assert_eq!(app.screen, Screen::Picker);
}

#[test]
fn without_pictures_there_is_no_link() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    app.backgrounds = None;
    let tree = pass_of(&ctx, &mut app);
    assert!(tree.of_role(Role::Link).is_none());
}

#[test]
fn the_link_does_nothing_under_the_refusal() {
    let mut run = reading();
    give_pictures(&mut run.app);
    click_as_quit_is_refused(&mut run, LINK_ID);
    assert_eq!(run.app.screen, Screen::Main);
}

#[test]
fn the_picker_keeps_the_loop_wanted() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    on_the_picker(&ctx, &mut app);
    assert!(!app.left_main, "the demand was ended");
    assert!(app.wanted(Some(true)));
    assert_eq!(app.screen, Screen::Picker);
}

#[test]
fn leaving_the_picker_for_another_screen_ends_the_demand() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    on_the_picker(&ctx, &mut app);
    app.set_screen(&ctx, Screen::Settings);
    assert!(app.left_main);
    assert!(!app.wanted(Some(true)));
}

#[test]
fn back_returns_to_the_main_screen() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    on_the_picker(&ctx, &mut app);
    assert_eq!(app.back_target(), Some(Screen::Main));
    press(&ctx, &mut app, "window-back");
    assert_eq!(app.screen, Screen::Main);
    assert!(!app.left_main, "the main screen's demand was ended");
}

// Opening on a named screen (`App::open_on`).

/// What a way to a screen leaves in the app: compared between the user's
/// own path and [`App::open_on`].
#[derive(Debug, PartialEq)]
struct Arrival {
    screen: Screen,
    back: Option<Screen>,
    left_main: bool,
    entry_value_set: bool,
    install_entry_set: bool,
}

fn arrival(app: &App) -> Arrival {
    Arrival {
        screen: app.screen,
        back: app.back_target(),
        left_main: app.left_main,
        entry_value_set: app.update_at_entry.is_some(),
        install_entry_set: app.install_at_entry.is_some(),
    }
}

/// The listings the keeper has made once its thread finished two turns
/// begun after this call, so a list asked for before it has been served.
fn listed(app: &App) -> u64 {
    assert!(app.keeper.wait_for_turn(GUARD));
    assert!(app.keeper.wait_for_turn(GUARD));
    app.keeper.view().cameras_listed
}

/// Passes `app` on the main screen until the window has seen its loop's
/// start fail (the rig's source always fails) and the list that failure
/// asks for is made; returns the listings then, so a later count above it
/// holds only what a way to a screen asked for.
fn settled_on_main(ctx: &egui::Context, app: &mut App) -> u64 {
    for _ in 0..50 {
        pass_of(ctx, app);
        if app.start_failed_seen {
            return listed(app);
        }
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    panic!("the start never failed");
}

/// A rig for opening on `start`: pictures for the picker, and an update
/// check that answers, so 버전's entry value can be set.
fn rig_for(start: StartScreen) -> App {
    let mut app = app(System::Macos);
    if start == StartScreen::Picker {
        give_pictures(&mut app);
    }
    app.updates = ScriptedUpdates::new(UpdateState::Idle).seam();
    app
}

/// The user's own way to `start`, from the main screen.
fn walk_to(ctx: &egui::Context, app: &mut App, start: StartScreen) {
    match start {
        StartScreen::Main => {}
        StartScreen::Settings => press(ctx, app, "window-settings"),
        StartScreen::Help => press(ctx, app, "window-help"),
        StartScreen::Picker => press(ctx, app, LINK_ID),
        StartScreen::Story | StartScreen::Maker | StartScreen::Version | StartScreen::Licences => {
            let id = match start {
                StartScreen::Story => settings_view::STORY_ID,
                StartScreen::Maker => info_view::AUTHOR_ID,
                StartScreen::Licences => info_view::LICENCES_ID,
                _ => info_view::VERSION_ID,
            };
            press(ctx, app, "window-settings");
            // The link sits below the window's first size: a mouse user
            // scrolls to it first, and clicks once the list is at rest.
            let name = app.strings.label(id);
            wheel_until_node_at_rest(ctx, app, Role::Link, &name);
            press(ctx, app, id);
        }
        StartScreen::LicenceText => {
            walk_to(ctx, app, StartScreen::Licences);
            // A click inside the pointer guard's interval would be dropped,
            // as a user's second click of a double click is.
            for _ in 0..40 {
                pass_of(ctx, app);
            }
            press(ctx, app, "licences-full-text-link");
        }
        StartScreen::LanguageRow => {
            press(ctx, app, "window-settings");
            language_field_at_rest(ctx, app);
        }
        StartScreen::SettingsEnd => {
            press(ctx, app, "window-settings");
            let last = app.strings.label(info_view::COPYRIGHT_ID);
            wheel_until_shown_inside(ctx, app, &last);
        }
        StartScreen::LanguageList => {
            press(ctx, app, "window-settings");
            open_language_by_click(ctx, app);
        }
        StartScreen::CameraRow => press(ctx, app, "window-settings"),
        StartScreen::CameraList => {
            press(ctx, app, "window-settings");
            // The group shows only once a listing holds it.
            let tree = frame(ctx, Vec::new(), |ui| app.both(ui));
            if let Some(field) = camera_combo(&tree, app).map(bounds) {
                click(ctx, field.center(), |ui| app.both(ui));
            }
        }
    }
}

/// The example's start on the language list: Settings, scrolled so that
/// the language select's field is in view, its list open by the third
/// drawn pass, nothing chosen; Escape closes it before it goes back.
#[test]
fn opening_on_the_language_list_shows_settings_with_the_list_open() {
    let ctx = themed();
    let mut app = app(System::Macos);
    app.open_on(&ctx, StartScreen::LanguageList);
    assert_eq!(app.screen, Screen::Settings);
    let tree = pass_of(&ctx, &mut app);
    assert!(!in_view(language_field(&tree)), "in view before any pass");
    pass_of(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    assert!(language_open(&ctx), "the list is not open");
    assert!(in_view(language_field(&tree)), "the field is out of view");
    assert_eq!(app.saved.user, UserSettings::default());
    escape(&ctx, &mut app);
    assert!(!language_open(&ctx));
    assert_eq!(app.screen, Screen::Settings);
}

/// One drawn pass of `app` with no input, its window focused or not.
fn pass_focused(ctx: &egui::Context, app: &mut App, focused: bool) -> Tree {
    let size = (tokens::WINDOW_HEIGHT, focused);
    frame_high(ctx, size, Vec::new(), |ui| app.both(ui))
}

/// The select acts only in a focused window: a start on the language list
/// in a window that gets the focus three passes late still opens the list
/// within a few passes after the focus arrives, and the wish then ends.
#[test]
fn the_language_list_start_waits_for_the_windows_focus() {
    let ctx = themed();
    let mut app = app(System::Macos);
    app.open_on(&ctx, StartScreen::LanguageList);
    for _ in 0..3 {
        pass_focused(&ctx, &mut app, false);
    }
    assert!(!language_open(&ctx), "open in an unfocused window");
    let opened = (0..5).any(|_| {
        pass_of(&ctx, &mut app);
        language_open(&ctx)
    });
    assert!(opened, "the list did not open after the focus arrived");
    pass_of(&ctx, &mut app);
    assert_eq!(app.list_wish, None, "the wish outlived the opening");
    assert!(language_open(&ctx), "the list closed again");
    assert_eq!(app.saved.user, UserSettings::default());
}

/// In a window that never gets the focus the start's wish ends at its
/// bound, with the list closed and nothing chosen.
#[test]
fn the_language_list_start_ends_at_its_bound_in_a_window_never_focused() {
    let ctx = themed();
    let mut app = app(System::Macos);
    app.open_on(&ctx, StartScreen::LanguageList);
    for _ in 0..=LIST_WISH_PASSES {
        pass_focused(&ctx, &mut app, false);
    }
    assert_eq!(app.list_wish, None, "the wish outlived its bound");
    assert!(!language_open(&ctx));
    pass_of(&ctx, &mut app);
    assert!(!language_open(&ctx), "the dropped wish opened the list");
    assert_eq!(app.saved.user, UserSettings::default());
}

/// The example's start on Settings' end: Settings, scrolled so that its
/// last line and the information rows show, nothing focused.
#[test]
fn opening_on_settings_end_shows_its_last_line_with_nothing_focused() {
    let ctx = themed();
    let mut app = app(System::Macos);
    app.open_on(&ctx, StartScreen::SettingsEnd);
    assert_eq!(app.screen, Screen::Settings);
    let last = app.strings.label(info_view::COPYRIGHT_ID);
    let rows = INFO_SCREENS.map(|screen| app.strings.label(info_title(screen)));
    let tree = pass_of(&ctx, &mut app);
    assert!(
        !in_view(bounds(showing(&tree, &last).expect("no line"))),
        "premise"
    );
    let mut tree = tree;
    for _ in 0..6 {
        tree = pass_of(&ctx, &mut app);
    }
    let line = bounds(showing(&tree, &last).expect("no line"));
    assert!(in_view(line), "the last line is out of view: {line:?}");
    for row in &rows {
        assert!(in_view(bounds_of(&tree, Role::Link, row)), "{row}");
    }
    assert_eq!(ctx.memory(|memory| memory.focused()), None, "a focus");
    assert_eq!(app.list_wish, None, "the wish outlived the view");
}

/// The example's start on the language row: Settings, scrolled so that the
/// language group's heading and field are both in view, with the list
/// closed and nothing focused, so a picture shows neither a list nor a ring.
#[test]
fn opening_on_the_language_row_shows_the_heading_and_the_field_with_the_list_closed() {
    let ctx = themed();
    let mut app = app(System::Macos);
    app.open_on(&ctx, StartScreen::LanguageRow);
    assert_eq!(app.screen, Screen::Settings);
    let mut tree = pass_of(&ctx, &mut app);
    assert!(!in_view(language_field(&tree)), "in view before any pass");
    for _ in 0..4 {
        tree = pass_of(&ctx, &mut app);
    }
    assert_eq!(app.screen, Screen::Settings);
    // The heading is the Label node that names the select; its text is
    // the node's value.
    let combo = tree.of_role(Role::ComboBox).expect("no language select");
    let heading = combo.labelled_by().first().and_then(|id| tree.node(*id));
    let heading = heading.expect("no heading");
    assert_eq!(
        (heading.role(), heading.value()),
        (Role::Label, Some("Language"))
    );
    let heading = bounds(heading);
    assert!(in_view(heading), "the heading is out of view: {heading:?}");
    assert!(in_view(language_field(&tree)), "the field is out of view");
    assert!(!language_open(&ctx), "the list is open");
    assert!(tree.of_role(Role::ListBox).is_none(), "a list is drawn");
    assert_eq!(ctx.memory(|memory| memory.focused()), None, "a focus");
    assert_eq!(app.list_wish, None, "the wish outlived the view");
    assert_eq!(app.saved.user, UserSettings::default());
}

/// Opened on the camera list: once a listing shows the group, the camera
/// select's list opens within a few passes, its field in view; nothing
/// is chosen and the wish ends.
#[test]
fn opening_on_the_camera_list_shows_settings_with_the_list_open() {
    let ctx = themed();
    let (mut app, _) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    app.open_on(&ctx, StartScreen::CameraList);
    assert_eq!(app.screen, Screen::Settings);
    pass_of(&ctx, &mut app);
    let listed = app
        .keeper
        .wait_for_view(|view| view.cameras_listed > 0, 100);
    assert!(listed.is_some(), "no listing was made");
    let opened = (0..6).any(|_| {
        pass_of(&ctx, &mut app);
        camera_list_open(&ctx)
    });
    assert!(opened, "the camera list did not open");
    let tree = pass_of(&ctx, &mut app);
    let field = bounds(camera_combo(&tree, &app).expect("no camera select"));
    assert!(in_view(field), "the field is out of view: {field:?}");
    assert!(camera_list_open(&ctx), "the list closed again");
    assert_eq!(app.list_wish, None, "the wish outlived the opening");
    assert_eq!(app.saved.camera, CameraChoice::Automatic);
    assert_eq!(app.saved.user, UserSettings::default());
}

/// Opened on the camera row: once a listing shows the group, its heading
/// and field are in view, the list closed and nothing focused.
#[test]
fn opening_on_the_camera_row_shows_the_heading_and_the_field_with_the_list_closed() {
    let ctx = themed();
    let (mut app, _) = cams_app(TWO.to_vec(), CameraChoice::Automatic, None);
    app.open_on(&ctx, StartScreen::CameraRow);
    assert_eq!(app.screen, Screen::Settings);
    pass_of(&ctx, &mut app);
    let listed = app
        .keeper
        .wait_for_view(|view| view.cameras_listed > 0, 100);
    assert!(listed.is_some(), "no listing was made");
    let mut tree = pass_of(&ctx, &mut app);
    for _ in 0..3 {
        tree = pass_of(&ctx, &mut app);
    }
    let combo = camera_combo(&tree, &app).expect("no camera select");
    let heading = combo.labelled_by().first().and_then(|id| tree.node(*id));
    let heading = bounds(heading.expect("no heading"));
    assert!(in_view(heading), "the heading is out of view: {heading:?}");
    assert!(in_view(bounds(combo)), "the field is out of view");
    assert!(!camera_list_open(&ctx), "the list is open");
    assert!(tree.of_role(Role::ListBox).is_none(), "a list is drawn");
    assert_eq!(ctx.memory(|memory| memory.focused()), None, "a focus");
    assert_eq!(app.list_wish, None);
}

#[test]
fn open_on_shows_the_named_screen() {
    for (start, screen, left_main, lists) in [
        (StartScreen::Settings, Screen::Settings, true, 1),
        (StartScreen::Help, Screen::Help, true, 0),
        (StartScreen::Picker, Screen::Picker, false, 0),
        (StartScreen::Story, Screen::Story, true, 1),
        (StartScreen::Maker, Screen::Maker, true, 1),
        (StartScreen::Version, Screen::Version, true, 1),
        (StartScreen::Licences, Screen::Licences, true, 1),
        (StartScreen::LicenceText, Screen::LicenceText, true, 1),
    ] {
        let (walked_ctx, opened_ctx) = (themed(), themed());
        let mut walked = rig_for(start);
        let walked_base = settled_on_main(&walked_ctx, &mut walked);
        walk_to(&walked_ctx, &mut walked, start);
        let mut opened = rig_for(start);
        let opened_base = settled_on_main(&opened_ctx, &mut opened);
        opened.open_on(&opened_ctx, start);
        // Before the opened app's next drawn pass, which ends a demand. The
        // user's way to an information screen drew Settings, whose pass
        // already ended it; the opened app's flag is checked against the
        // table instead, and both are compared again after the pass.
        let mut walked_now = arrival(&walked);
        if matches!(
            start,
            StartScreen::Story
                | StartScreen::Maker
                | StartScreen::Version
                | StartScreen::Licences
                | StartScreen::LicenceText
        ) {
            walked_now.left_main = opened.left_main;
        }
        assert_eq!(arrival(&opened), walked_now, "{start:?}");
        assert_eq!(opened.screen, screen, "{start:?}");
        assert_eq!(opened.left_main, left_main, "{start:?}");
        assert_eq!(listed(&opened) - opened_base, lists, "{start:?}: opened");
        assert_eq!(listed(&walked) - walked_base, lists, "{start:?}: walked");
        let walked_tree = pass_of(&walked_ctx, &mut walked);
        let opened_tree = pass_of(&opened_ctx, &mut opened);
        assert_eq!(arrival(&opened), arrival(&walked), "{start:?}: drawn");
        let focus = (focused_name(&opened_tree), focused_name(&walked_tree));
        assert_eq!(focus.0, focus.1, "{start:?}");
    }
    let ctx = themed();
    let mut version = rig_for(StartScreen::Version);
    version.open_on(&ctx, StartScreen::Version);
    pass_of(&ctx, &mut version);
    assert!(
        version.update_at_entry.is_some(),
        "버전's visit did not begin"
    );
    assert!(
        version.install_at_entry.is_some(),
        "버전's visit did not begin"
    );
}

#[test]
fn opening_on_main_changes_nothing() {
    let ctx = themed();
    let mut app = app(System::Macos);
    let base = settled_on_main(&ctx, &mut app);
    let held = egui::Id::unique("held");
    ctx.memory_mut(|memory| memory.request_focus(held));
    let wish = Some(ReturnWish {
        ring: true,
        to: ReturnTo::MainLink,
    });
    app.return_wish = wish;
    app.open_on(&ctx, StartScreen::Main);
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(held));
    assert_eq!(app.return_wish, wish);
    assert_eq!(app.screen, Screen::Main);
    assert!(!app.left_main);
    assert_eq!(listed(&app), base);
}

#[test]
fn back_from_a_picker_opened_at_start_returns_to_main() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    app.open_on(&ctx, StartScreen::Picker);
    pass_of(&ctx, &mut app);
    press(&ctx, &mut app, "window-back");
    assert_eq!(app.screen, Screen::Main);
}

#[test]
fn back_from_an_info_screen_opened_at_start_returns_to_settings() {
    for start in [
        StartScreen::Story,
        StartScreen::Maker,
        StartScreen::Version,
        StartScreen::Licences,
    ] {
        let ctx = themed();
        let mut app = app(System::Macos);
        app.open_on(&ctx, start);
        pass_of(&ctx, &mut app);
        press(&ctx, &mut app, "window-back");
        assert_eq!(app.screen, Screen::Settings, "{start:?}");
    }
}

#[test]
fn back_from_the_full_text_opened_at_start_returns_to_the_licence_screen() {
    let ctx = themed();
    let mut app = app(System::Macos);
    app.open_on(&ctx, StartScreen::LicenceText);
    pass_of(&ctx, &mut app);
    press(&ctx, &mut app, "window-back");
    assert_eq!(app.screen, Screen::Licences);
    press(&ctx, &mut app, "window-back");
    assert_eq!(app.screen, Screen::Settings);
}

#[test]
fn any_setup_step_sends_the_picker_to_the_main_screen() {
    let ctx = themed();
    let script = ScriptedAccess::new(Access::Pending);
    let (mut app, _) = stepped(&ctx, &script);
    app.set_screen(&ctx, Screen::Picker);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Main);
    assert!(shows_step(&app, &tree));
}

#[test]
fn a_refusal_on_the_picker_shows_its_dialog() {
    let mut run = reading();
    give_pictures(&mut run.app);
    run.app.set_screen(&run.ctx, Screen::Picker);
    run.quit(Some(true));
    let tree = shown_twice(&run.ctx, |ui| run.app.both(ui));
    assert!(run.app.refusal.is_some());
    assert!(tree.of_role(Role::Dialog).is_some(), "no dialog drawn");
    assert_eq!(run.app.screen, Screen::Picker);
}

#[test]
fn the_picker_repaints_at_the_camera_pace() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    on_the_picker(&ctx, &mut app);
    let seen = repaints(&ctx);
    pass_of(&ctx, &mut app);
    assert!(asked(&seen, REPAINT));
}

/// The grid's names, in [`BackgroundPicture::ALL`]'s order, the chosen
/// one selected; the grid inside the window.
#[test]
fn the_picker_shows_nine_tiles_in_order_with_the_chosen_one_selected() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    let tree = on_the_picker(&ctx, &mut app);
    let grid = tree.of_role(Role::ListBox).expect("no grid");
    assert_eq!(
        grid.label(),
        Some(app.strings.label("picker-grid").as_str())
    );
    let options: Vec<_> = grid
        .children()
        .iter()
        .filter_map(|id| tree.node(*id))
        .collect();
    let names: Vec<_> = options.iter().filter_map(|node| node.label()).collect();
    let expected: Vec<String> = BackgroundPicture::ALL
        .iter()
        .map(|picture| {
            app.strings
                .label(&format!("picker-picture-{}", picture.name()))
        })
        .collect();
    assert_eq!(names, expected);
    let selected: Vec<_> = options
        .iter()
        .filter(|node| node.is_selected() == Some(true))
        .filter_map(|node| node.label())
        .collect();
    assert_eq!(selected, [expected[0].as_str()]);
    let area = bounds(grid);
    assert!(area.bottom() <= tokens::WINDOW_HEIGHT, "{area:?}");
    assert!(area.right() <= tokens::size::WINDOW_WIDTH, "{area:?}");
}

/// A tile clicked on the picker is chosen as the controls' choices are.
#[test]
fn a_tile_clicked_on_the_picker_is_chosen() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    let backgrounds = app.backgrounds.clone().expect("pictures");
    let rig = picks_on(&mut app, &backgrounds, |_| None);
    let tree = on_the_picker(&ctx, &mut app);
    let lake = app.strings.label("picker-picture-lake");
    let at = bounds(tree.named(&lake).expect("no tile")).center();
    click(&ctx, at, |ui| app.both(ui));
    assert_eq!(app.saved.user.background_picture, BackgroundPicture::Lake);
    rig.began(BackgroundPicture::Lake);
    rig.finish();
}

/// The strip's 다시 시도 on the picker, clicked by an assistive client,
/// starts again as on the main screen.
#[test]
fn the_strips_buttons_work_on_the_picker() {
    let (mut run, steps, starts) = scripted(System::Macos, settings());
    give_pictures(&mut run.app);
    run.app.set_screen(&run.ctx, Screen::Picker);
    steps
        .send(Step::Fail(CaptureErrorKind::Busy))
        .expect("sent");
    show(&mut run);
    await_failure(&run);
    let tree = pass_run(&mut run);
    assert_eq!(run.app.screen, Screen::Picker);
    let name = run.app.strings.label("state-action-try-again");
    let (target, _) = node_of(&tree, Role::Button, &name).expect("no 다시 시도");
    assert_eq!(starts.load(Ordering::SeqCst), 1, "retried by itself");
    steps.send(Step::Start).expect("sent");
    accessibility_click(&run.ctx, &mut run.app, target);
    await_running(&run);
    assert_eq!(starts.load(Ordering::SeqCst), 2);
    assert_eq!(run.app.screen, Screen::Picker);
}

#[test]
fn close_on_the_picker_closes_the_window_as_on_the_main_screen() {
    let ctx = themed();
    let mut app = with_pictures(System::Linux);
    app.set_screen(&ctx, Screen::Picker);
    let tree = frame(&ctx, Vec::new(), |ui| {
        app.draw(ui, now());
    });
    let label = app.strings.label("window-close");
    let at = bounds(tree.named(&label).expect("no close button")).center();
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let mut sent = Vec::new();
    for events in [
        vec![Event::PointerMoved(at)],
        vec![button(true)],
        vec![button(false)],
    ] {
        sent.extend(commands(&ctx, &mut app, events));
    }
    assert!(sent.contains(&ViewportCommand::Close), "{sent:?}");
    assert_eq!(app.screen, Screen::Picker);
}

#[test]
fn escape_on_the_picker_goes_back_to_the_main_screen() {
    for system in SYSTEMS {
        let ctx = themed();
        let mut app = with_pictures(system);
        on_the_picker(&ctx, &mut app);
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Main, "{system:?}");
        assert!(!app.left_main, "{system:?}: the demand was ended");
    }
}

/// One pass in which an assistive client clicks each of `targets`, in
/// order.
fn accessibility_clicks(ctx: &egui::Context, app: &mut App, targets: &[NodeId]) {
    let events = targets
        .iter()
        .map(|target| {
            Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: *target,
                data: None,
            })
        })
        .collect();
    frame(ctx, events, |ui| app.both(ui));
}

/// The link acts only under the effect of its own pass: clicked in the
/// pass that switches the effect to 흐리게, it opens nothing (and the
/// effect is chosen). The control: the link alone opens the picker.
#[test]
fn a_click_on_the_link_in_the_pass_the_effect_changes_away_opens_nothing() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    let tree = pass_of(&ctx, &mut app);
    let link_name = app.strings.label(LINK_ID);
    let (link, _) = node_of(&tree, Role::Link, &link_name).expect("no link");
    let blur_name = app.strings.label("controls-background-blur");
    let (blur, _) = node_of(&tree, Role::RadioButton, &blur_name).expect("no 흐리게");
    accessibility_clicks(&ctx, &mut app, &[link, blur]);
    assert_eq!(app.screen, Screen::Main);
    assert_eq!(app.saved.user.background, BackgroundEffect::Blur);

    let ctx = themed();
    let mut control = with_pictures(System::Macos);
    let tree = pass_of(&ctx, &mut control);
    let (link, _) = node_of(&tree, Role::Link, &link_name).expect("no link");
    accessibility_clicks(&ctx, &mut control, &[link]);
    assert_eq!(
        control.screen,
        Screen::Picker,
        "the request did not reach it"
    );
}

#[test]
fn the_thumbnails_all_fill_without_input() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    let seen = repaints(&ctx);
    on_the_picker(&ctx, &mut app);
    assert!(
        asked(&seen, Duration::ZERO),
        "no pass asked for the next one"
    );
    for _ in 0..9 {
        pass_of(&ctx, &mut app);
    }
    assert!(!app.thumbs.pending());
    assert!((0..9).all(|index| app.thumbs.texture(index).is_some()));
}

/// The node that carries `text` as its label or value, as (role, live).
fn node_carrying(tree: &Tree, text: &str) -> Option<(Role, Option<Live>)> {
    tree.nodes
        .iter()
        .find(|node| node.label().or(node.value()) == Some(text))
        .map(|node| (node.role(), node.live()))
}

/// The main view's texts (state row, badge, strip) are drawn on the picker
/// from the same pass, for each state swept; while a bare face is sent
/// ("show as is"), its warning is the same node (role and live region) on
/// the picker as on the main view.
#[test]
fn the_picker_shows_what_the_main_view_shows() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let user = under_the_picture();
    let mut facts = vec![covered_facts()];
    facts.push(Facts {
        readers: Readers::NoReader,
        ..covered_facts()
    });
    facts.push(Facts {
        liveness: Liveness::Stopped,
        picture: None,
        start_failed: true,
        ..covered_facts()
    });
    facts.extend(bare_facts().into_iter().map(|(_, facts)| facts));
    for facts in facts {
        let shown = output_of(facts, true);
        let alone = frame(&themed(), Vec::new(), |ui| {
            main_view(ui, &shown, System::Macos, &strings);
        });
        let mut thumbs = crate::window::picker_view::BackgroundThumbs::new();
        let picker = frame(&themed(), Vec::new(), |ui| {
            paint_picker(ui, System::Macos, &strings, &shown, (&user, &mut thumbs));
        });
        if let Some(warning) = shown.view.bare_output_warning() {
            let warning = strings.text(warning);
            let main = node_carrying(&alone, &warning).expect("no warning on the main view");
            let node = node_carrying(&picker, &warning);
            assert_eq!(node, Some(main), "the warning's node on the picker");
        }
        let drawn = picker.texts();
        for text in alone.texts() {
            assert!(drawn.contains(&text), "{text:?} missing on the picker");
        }
    }
}

// Settings' face-lost rows, and the return from the picker.

/// `app`, on the main screen showing the link, on the picker opened by
/// it, after one pass there.
fn picker_by_link(ctx: &egui::Context, app: &mut App) {
    press(ctx, app, LINK_ID);
    assert_eq!(app.screen, Screen::Picker, "the link opened nothing");
    pass_of(ctx, app);
}

fn focus_of(tree: &Tree) -> Option<String> {
    tree.focus
        .as_ref()
        .and_then(|node| node.label())
        .map(str::to_owned)
}

/// A setup step (camera access not yet answered) is pending from now on.
fn step_pending(app: &mut App) {
    app.access_now = Some(Access::Pending);
    assert!(app.setup().is_some(), "no step");
}

#[test]
fn choosing_a_setting_asks_for_another_pass() {
    for chosen in [false, true] {
        let (ctx, mut app, _) = on_settings(UserSettings::default());
        let list = SettingsOutput {
            chosen: chosen.then_some(face_lost(FaceLost::Cover)),
            ..SettingsOutput::default()
        };
        let seen = repaints(&ctx);
        // No input in this pass, so egui itself asks for nothing.
        frame(&ctx, Vec::new(), |ui| {
            app.take_settings(ui.ctx(), list, None, Instant::now());
        });
        assert_eq!(asked(&seen, Duration::ZERO), chosen, "{chosen}");
    }
}

#[test]
fn a_screen_change_and_a_hide_clear_the_link_focus_flags() {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    let wish = ReturnWish {
        ring: false,
        to: ReturnTo::MainLink,
    };
    let link = controls::background_link();
    app.return_wish = Some(wish);
    app.ring_withheld = Some(link);
    app.set_screen(&ctx, Screen::Settings);
    assert!(app.return_wish.is_none());
    assert_eq!(app.ring_withheld, None);
    app.return_wish = Some(wish);
    app.ring_withheld = Some(link);
    app.hide(&ctx);
    assert!(app.return_wish.is_none());
    assert_eq!(app.ring_withheld, None);
}

/// A window short enough that the face-lost group's rows do not all fit
/// in the list's view.
const SHORT: f32 = 180.0;

fn short_pass(ctx: &egui::Context, app: &mut App, events: Vec<Event>) -> Tree {
    frame_high(ctx, (SHORT, true), events, |ui| app.both(ui))
}

fn in_short_view(rect: Rect) -> bool {
    rect.top() >= tokens::size::TOPBAR && rect.bottom() <= SHORT
}

/// An app with pictures on Settings in the short window, storing 영상
/// 전체를 흐리게 하기, its face-lost group focused by Tab.
fn short_settings_focused() -> (egui::Context, App) {
    let ctx = themed();
    let mut app = with_pictures(System::Macos);
    let user = UserSettings {
        face_lost: FaceLost::Blur,
        ..UserSettings::default()
    };
    app.saved = Saved::new(user, CameraChoice::Automatic, None);
    app.set_screen(&ctx, Screen::Settings);
    short_pass(&ctx, &mut app, Vec::new());
    for _ in 0..8 {
        let tree = short_pass(&ctx, &mut app, key(Key::Tab));
        if focus_of(&tree).as_deref() == Some(FACE_LOST_GROUP) {
            return (ctx, app);
        }
    }
    panic!("Tab never reached the face-lost group");
}

#[test]
fn after_a_face_lost_change_the_chosen_row_is_brought_into_view() {
    let (ctx, mut app) = short_settings_focused();
    let steps = [
        ("settings-face-lost-cover", FaceLost::Cover),
        (FREEZE_ID, FaceLost::Freeze),
    ];
    for (id, value) in steps {
        let name = app.strings.label(id);
        let tree = short_pass(&ctx, &mut app, Vec::new());
        let before = bounds_of(&tree, Role::RadioButton, &name);
        assert!(!in_short_view(before), "premise: {id} already in view");
        short_pass(&ctx, &mut app, key(Key::ArrowDown));
        assert_eq!(app.saved.user.face_lost, value);
        short_pass(&ctx, &mut app, Vec::new());
        let tree = short_pass(&ctx, &mut app, Vec::new());
        let row = bounds_of(&tree, Role::RadioButton, &name);
        assert!(in_short_view(row), "{id}: {row:?}");
    }
}

/// In a window too short to show the list, an arrow held from 영상을 끄기
/// to 마지막 장면에서 멈추기 leaves the stepped row in view on every pass
/// after the one that took the arrow: no rows open or close under it.
#[test]
fn a_held_arrow_keeps_the_stepped_row_in_view() {
    let (ctx, mut app) = short_settings_focused();
    short_pass(&ctx, &mut app, key(Key::ArrowDown));
    assert_eq!(app.saved.user.face_lost, FaceLost::Cover);
    let freeze = app.strings.label(FREEZE_ID);
    short_pass(&ctx, &mut app, key(Key::ArrowDown));
    assert_eq!(app.saved.user.face_lost, FaceLost::Freeze);
    for pass in 0..2 {
        let tree = short_pass(&ctx, &mut app, Vec::new());
        let row = bounds_of(&tree, Role::RadioButton, &freeze);
        assert!(in_short_view(row), "pass {pass}: {row:?}");
    }
}

// The return from the picker: the focus on the link that opened it, its
// ring withheld only after a return made with the pointer.

/// How the picker is left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Return {
    Escape,
    /// The bar's Back, reached by Tab and activated by Enter.
    KeyboardBack,
    /// The bar's Back, clicked by an assistive client.
    AssistiveBack,
    /// The bar's Back, clicked with the pointer.
    PointerBack,
}

const RETURNS: [Return; 4] = [
    Return::Escape,
    Return::KeyboardBack,
    Return::AssistiveBack,
    Return::PointerBack,
];

/// An app on `system` with pictures, on the picker opened from the main
/// screen's link, after one pass there.
fn picker_on(system: System) -> (egui::Context, App) {
    let ctx = themed();
    let mut app = with_pictures(system);
    app.saved = Saved::new(under_the_picture(), CameraChoice::Automatic, None);
    pass_of(&ctx, &mut app);
    picker_by_link(&ctx, &mut app);
    (ctx, app)
}

/// Tab until the bar's Back has the focus (at most 40 Tabs), then Enter.
fn activate_back_by_keyboard(ctx: &egui::Context, app: &mut App) {
    let back = app.strings.label("window-back");
    for _ in 0..40 {
        let tree = frame(ctx, key(Key::Tab), |ui| app.both(ui));
        if focus_of(&tree).as_deref() == Some(back.as_str()) {
            frame(ctx, key(Key::Enter), |ui| app.both(ui));
            return;
        }
    }
    panic!("Tab never reached Back");
}

/// Leaves the picker `how`.
fn return_by(ctx: &egui::Context, app: &mut App, how: Return) {
    match how {
        Return::Escape => escape(ctx, app),
        Return::KeyboardBack => activate_back_by_keyboard(ctx, app),
        Return::AssistiveBack => {
            let tree = pass_of(ctx, app);
            let back = app.strings.label("window-back");
            let (target, _) = node_of(&tree, Role::Button, &back).expect("no Back");
            accessibility_clicks(ctx, app, &[target]);
        }
        Return::PointerBack => press(ctx, app, "window-back"),
    }
}

/// Whether `tree` focuses the link and paints a ring round it.
fn link_focus_and_ring(tree: &Tree, app: &App) -> (bool, bool) {
    let link = app.strings.label(LINK_ID);
    let focused = focus_of(tree).as_ref() == Some(&link);
    let ring =
        node_of(tree, Role::Link, &link).is_some_and(|(_, node)| ring_round(tree, bounds(node)));
    (focused, ring)
}

#[test]
fn returning_from_the_picker_focuses_the_main_link() {
    for system in SYSTEMS {
        for how in RETURNS {
            let (ctx, mut app) = picker_on(system);
            return_by(&ctx, &mut app, how);
            assert_eq!(app.screen, Screen::Main, "{system:?} {how:?}");
            let tree = pass_of(&ctx, &mut app);
            let (focused, _) = link_focus_and_ring(&tree, &app);
            assert!(focused, "{system:?} {how:?}: {:?}", focus_of(&tree));
        }
    }
}

/// Every kind of return to the main screen on every system: the link has
/// the focus, with the ring unless the return was made with the pointer,
/// and keeps both in the pass after.
#[test]
fn a_return_to_the_main_screen_shows_no_ring_only_after_the_pointer() {
    for system in SYSTEMS {
        for how in RETURNS {
            let case = format!("{system:?} {how:?}");
            let (ctx, mut app) = picker_on(system);
            return_by(&ctx, &mut app, how);
            let tree = pass_of(&ctx, &mut app);
            let (focused, ring) = link_focus_and_ring(&tree, &app);
            assert!(focused, "{case}");
            assert_eq!(ring, how != Return::PointerBack, "{case}");
            // And in the passes after, while nothing is pressed.
            let tree = pass_of(&ctx, &mut app);
            assert_eq!(link_focus_and_ring(&tree, &app), (true, ring), "{case}");
        }
    }
}

#[test]
fn tab_after_a_pointer_return_goes_on_from_the_link() {
    for system in SYSTEMS {
        let case = format!("{system:?}");
        // Where Tab goes from the link focused by a keyboard return.
        let (ctx, mut app) = picker_on(system);
        return_by(&ctx, &mut app, Return::Escape);
        pass_of(&ctx, &mut app);
        let after_key = focus_of(&frame(&ctx, key(Key::Tab), |ui| app.both(ui)));
        let (ctx, mut app) = picker_on(system);
        return_by(&ctx, &mut app, Return::PointerBack);
        pass_of(&ctx, &mut app);
        let after_pointer = focus_of(&frame(&ctx, key(Key::Tab), |ui| app.both(ui)));
        assert!(after_pointer.is_some(), "{case}");
        assert_ne!(after_pointer, Some(app.strings.label(LINK_ID)), "{case}");
        assert_eq!(after_pointer, after_key, "{case}");
    }
}

#[test]
fn tabbing_away_and_back_shows_the_ring() {
    for system in SYSTEMS {
        let case = format!("{system:?}");
        let (ctx, mut app) = picker_on(system);
        return_by(&ctx, &mut app, Return::PointerBack);
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(link_focus_and_ring(&tree, &app), (true, false), "{case}");
        frame(&ctx, key(Key::Tab), |ui| app.both(ui));
        frame(&ctx, shift_tab(), |ui| app.both(ui));
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(link_focus_and_ring(&tree, &app), (true, true), "{case}");
    }
}

#[test]
fn a_key_press_after_a_pointer_return_shows_the_ring() {
    for system in SYSTEMS {
        let case = format!("{system:?}");
        let (ctx, mut app) = picker_on(system);
        return_by(&ctx, &mut app, Return::PointerBack);
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(link_focus_and_ring(&tree, &app), (true, false), "{case}");
        // A lone Shift: neither activates the link nor moves the focus.
        let tree = frame(&ctx, key(Key::ShiftLeft), |ui| app.both(ui));
        assert_eq!(link_focus_and_ring(&tree, &app), (true, true), "{case}");
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(link_focus_and_ring(&tree, &app), (true, true), "{case}");
    }
}

/// The background is not 이미지, there is no background model, or a setup
/// step is pending: the main screen draws no link, nothing is focused, and
/// the wish is gone after the first pass that would have drawn it.
#[test]
fn returning_to_a_main_screen_without_the_link_focuses_nothing() {
    for system in SYSTEMS {
        for case in ["blur", "no segmenter", "setup step"] {
            let returns: &[Return] = if case == "setup step" {
                &[Return::Escape]
            } else {
                &[Return::Escape, Return::PointerBack]
            };
            for &how in returns {
                let label = format!("{system:?} {case} {how:?}");
                let (ctx, mut app) = picker_on(system);
                match case {
                    "blur" => {
                        let user = UserSettings {
                            background: BackgroundEffect::Blur,
                            ..app.saved.user
                        };
                        app.saved = Saved::new(user, CameraChoice::Automatic, None);
                    }
                    "no segmenter" => app.has_segmenter = false,
                    _ => step_pending(&mut app),
                }
                return_by(&ctx, &mut app, how);
                assert_eq!(app.screen, Screen::Main, "{label}");
                if how == Return::PointerBack {
                    pass_of(&ctx, &mut app);
                }
                assert!(
                    app.return_wish.is_none(),
                    "{label}: the wish outlived the pass"
                );
                let tree = pass_of(&ctx, &mut app);
                assert_eq!(focus_of(&tree), None, "{label}");
                assert_eq!(ctx.memory(|memory| memory.focused()), None, "{label}");
            }
        }
    }
}

/// Escape from the picker lands on a setup step: the wish is dropped then,
/// and when the step ends minutes later nothing takes the focus.
#[test]
fn a_setup_step_met_on_the_return_drops_the_wish_for_good() {
    for system in SYSTEMS {
        let (ctx, mut app) = picker_on(system);
        step_pending(&mut app);
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Main, "{system:?}");
        for _ in 0..3 {
            pass_of(&ctx, &mut app);
        }
        app.access_now = Some(Access::Granted);
        assert!(app.setup().is_none(), "{system:?}: still a step");
        pass_of(&ctx, &mut app);
        let tree = pass_of(&ctx, &mut app);
        assert!(node_of(&tree, Role::Link, &app.strings.label(LINK_ID)).is_some());
        assert_eq!(focus_of(&tree), None, "{system:?}");
        assert!(app.return_wish.is_none(), "{system:?}");
    }
}

/// Under the refused Quit's dialog neither Escape nor Back leaves the
/// picker, and no wish arises. The refusal needs a running loop with a
/// reader, which the test rig builds for macOS only; the dialog's gate
/// (`App::dialog_open`) is the same on every system.
#[test]
fn no_return_and_no_wish_under_a_dialog() {
    for how in [Return::Escape, Return::AssistiveBack, Return::PointerBack] {
        let mut run = reading();
        give_pictures(&mut run.app);
        run.app.set_screen(&run.ctx, Screen::Picker);
        run.quit(Some(true));
        shown_twice(&run.ctx, |ui| run.app.both(ui));
        assert!(run.app.refusal.is_some(), "{how:?}: no refusal");
        return_by(&run.ctx, &mut run.app, how);
        assert_eq!(run.app.screen, Screen::Picker, "{how:?}");
        assert!(run.app.return_wish.is_none(), "{how:?}");
    }
}

/// Hidden to the tray between Back and the next drawn pass: shown again,
/// the main screen focuses nothing.
#[test]
fn hiding_the_window_drops_the_wish() {
    for system in SYSTEMS {
        let (ctx, mut app) = picker_on(system);
        let record = tray_on(&mut app);
        return_by(&ctx, &mut app, Return::PointerBack);
        assert!(app.return_wish.is_some(), "{system:?}: no wish");
        app.hide(&ctx);
        assert!(app.return_wish.is_none(), "{system:?}");
        record.borrow_mut().queued.push(TrayEvent::Open);
        pass_of(&ctx, &mut app);
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Main, "{system:?}");
        assert_eq!(focus_of(&tree), None, "{system:?}");
    }
}

/// The tray's Open while the picker is shown goes to the main screen.
#[test]
fn tray_open_during_the_picker_goes_to_the_main_screen() {
    let (ctx, mut app) = picker_on(System::Macos);
    assert_eq!(app.screen, Screen::Picker, "premise");
    let record = tray_on(&mut app);
    record.borrow_mut().queued.push(TrayEvent::Open);
    pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Main);
}

/// A setup step closes the picker without going back: no wish, and when
/// the step ends nothing takes the focus.
#[test]
fn a_picker_closed_by_a_setup_step_focuses_nothing() {
    for system in SYSTEMS {
        let (ctx, mut app) = picker_on(system);
        step_pending(&mut app);
        pass_of(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Main, "{system:?}");
        assert!(app.return_wish.is_none(), "{system:?}");
        app.access_now = Some(Access::Granted);
        pass_of(&ctx, &mut app);
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(focus_of(&tree), None, "{system:?}");
    }
}

// The return from an information screen: the focus on its row, with the
// ring, only after an open and a Back that were both made without the
// pointer.

/// How an information screen is opened from Settings' list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    /// The row reached by Tab and activated by Enter.
    Keyboard,
    /// The row clicked by an assistive client.
    Assistive,
    /// The row clicked with the pointer, the list at rest.
    Pointer,
}

/// Tab until the node named `name` has the focus; panics after 24.
fn tab_until(ctx: &egui::Context, app: &mut App, name: &str) {
    for _ in 0..24 {
        let tree = frame(ctx, key(Key::Tab), |ui| app.both(ui));
        if focus_of(&tree).as_deref() == Some(name) {
            return;
        }
    }
    panic!("Tab never reached {name}");
}

/// An app on `system` on Settings, after a few passes (the camera listing
/// asked on entering has landed).
fn on_settings_settled(system: System) -> (egui::Context, App) {
    let ctx = themed();
    let mut app = app(system);
    app.set_screen(&ctx, Screen::Settings);
    for _ in 0..3 {
        pass_of(&ctx, &mut app);
        assert!(app.keeper.wait_for_turn(GUARD));
    }
    pass_of(&ctx, &mut app);
    (ctx, app)
}

/// Opens `screen` from Settings' list `how`, then draws one pass of it.
fn open_info(ctx: &egui::Context, app: &mut App, screen: Screen, how: Open) {
    let id = info_title(screen);
    let name = app.strings.label(id);
    match how {
        Open::Keyboard => {
            tab_until(ctx, app, &name);
            frame(ctx, key(Key::Enter), |ui| app.both(ui));
        }
        Open::Assistive => {
            let tree = pass_of(ctx, app);
            let (target, _) = node_of(&tree, Role::Link, &name).expect("no row");
            accessibility_clicks(ctx, app, &[target]);
        }
        Open::Pointer => {
            wheel_until_node_at_rest(ctx, app, Role::Link, &name);
            press(ctx, app, id);
        }
    }
    assert_eq!(app.screen, screen, "{how:?}");
    pass_of(ctx, app);
}

/// Opened without the pointer (Enter, or an assistive client's click) and
/// left without it (Escape, Enter on Back, an assistive client's click on
/// Back): Settings' row of that screen has the focus, with its ring, and is
/// in view.
#[test]
fn back_from_a_screen_opened_by_keyboard_focuses_its_row_with_the_ring() {
    let backs = [Return::Escape, Return::KeyboardBack, Return::AssistiveBack];
    for screen in INFO_SCREENS {
        for open in [Open::Keyboard, Open::Assistive] {
            for back in backs {
                let case = format!("{screen:?} {open:?} {back:?}");
                let (ctx, mut app) = on_settings_settled(System::Windows);
                open_info(&ctx, &mut app, screen, open);
                return_by(&ctx, &mut app, back);
                assert_eq!(app.screen, Screen::Settings, "{case}");
                // The pass that grants the focus asks the scroll; the list
                // lands it in the next.
                pass_of(&ctx, &mut app);
                let tree = pass_of(&ctx, &mut app);
                let row = app.strings.label(info_title(screen));
                assert_eq!(focus_of(&tree), Some(row.clone()), "{case}");
                let rect = bounds_of(&tree, Role::Link, &row);
                assert!(ring_round(&tree, rect), "{case}: no ring");
                assert!(in_view(rect), "{case}: {rect:?}");
            }
        }
    }
}

/// Opened by keyboard but left by a click on Back: nothing is focused, and
/// one Escape then reaches the main screen.
#[test]
fn back_by_pointer_after_a_keyboard_open_focuses_nothing() {
    for screen in INFO_SCREENS {
        let (ctx, mut app) = on_settings_settled(System::Windows);
        open_info(&ctx, &mut app, screen, Open::Keyboard);
        return_by(&ctx, &mut app, Return::PointerBack);
        assert_eq!(app.screen, Screen::Settings, "{screen:?}");
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(focus_of(&tree), None, "{screen:?}");
        assert!(app.return_wish.is_none(), "{screen:?}");
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Main, "{screen:?}");
    }
}

/// Opened by a click: whatever way Back comes, nothing is focused on
/// Settings, and one Escape then reaches the main screen.
#[test]
fn back_from_a_screen_opened_by_pointer_focuses_nothing() {
    for screen in INFO_SCREENS {
        for back in RETURNS {
            let case = format!("{screen:?} {back:?}");
            let (ctx, mut app) = on_settings_settled(System::Windows);
            open_info(&ctx, &mut app, screen, Open::Pointer);
            return_by(&ctx, &mut app, back);
            assert_eq!(app.screen, Screen::Settings, "{case}");
            let tree = pass_of(&ctx, &mut app);
            assert_eq!(focus_of(&tree), None, "{case}");
            escape(&ctx, &mut app);
            assert_eq!(app.screen, Screen::Main, "{case}");
        }
    }
}

/// After a keyboard return the row has the focus: the next Escape drops
/// it, the one after goes back to the main screen.
#[test]
fn after_a_keyboard_return_escape_drops_the_focus_then_goes_back() {
    for screen in INFO_SCREENS {
        let (ctx, mut app) = on_settings_settled(System::Windows);
        open_info(&ctx, &mut app, screen, Open::Keyboard);
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Settings, "{screen:?}");
        pass_of(&ctx, &mut app);
        assert!(
            ctx.memory(|memory| memory.focused()).is_some(),
            "{screen:?}"
        );
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Settings, "{screen:?}");
        assert_eq!(ctx.memory(|memory| memory.focused()), None, "{screen:?}");
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Main, "{screen:?}");
    }
}

/// A screen opened by keyboard and then left by the tray's Help, or kept
/// while the window is hidden and shown again, leaves no return: back on
/// Settings nothing is focused.
#[test]
fn the_trays_help_or_hiding_the_window_leaves_no_return() {
    for screen in INFO_SCREENS {
        let (ctx, mut app) = on_settings_settled(System::Windows);
        let record = tray_on(&mut app);
        open_info(&ctx, &mut app, screen, Open::Keyboard);
        record.borrow_mut().queued.push(TrayEvent::Help);
        pass_of(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Help, "{screen:?}");
        assert_eq!(app.opened_by_keyboard, [false; 2], "{screen:?}: help");
        app.set_screen(&ctx, Screen::Settings);
        pass_of(&ctx, &mut app);
        open_info(&ctx, &mut app, screen, Open::Keyboard);
        app.hide(&ctx);
        assert_eq!(app.opened_by_keyboard, [false; 2], "{screen:?}: hidden");
        app.show_window(&ctx);
        pass_of(&ctx, &mut app);
        assert_eq!(app.screen, screen, "{screen:?}");
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Settings, "{screen:?}");
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(focus_of(&tree), None, "{screen:?}");
    }
}

/// Settings' scroll is kept across a visit to an information screen: a row
/// already in view stays where it was after a return, by pointer and by
/// keyboard; the keyboard's return moves the list only to reveal a row
/// that is not. (A camera listing that lands after the return could move
/// the rows once more; the passes before the open let it land first.)
#[test]
fn back_keeps_settings_scroll_and_moves_it_only_to_reveal_the_row() {
    for screen in INFO_SCREENS {
        let row = |app: &App| app.strings.label(info_title(screen));
        // By pointer: the list scrolled to rest with the row in view.
        let (ctx, mut app) = on_settings_settled(System::Windows);
        open_info(&ctx, &mut app, screen, Open::Pointer);
        return_by(&ctx, &mut app, Return::PointerBack);
        pass_of(&ctx, &mut app);
        let name = row(&app);
        let before = bounds_of(&pass_of(&ctx, &mut app), Role::Link, &name);
        assert!(in_view(before), "{screen:?}: {before:?}");
        open_info(&ctx, &mut app, screen, Open::Pointer);
        return_by(&ctx, &mut app, Return::PointerBack);
        pass_of(&ctx, &mut app);
        let after = bounds_of(&pass_of(&ctx, &mut app), Role::Link, &name);
        assert_eq!(after, before, "{screen:?}: pointer");
        // By keyboard: Tab brought the row into view; the return leaves it.
        open_info(&ctx, &mut app, screen, Open::Keyboard);
        return_by(&ctx, &mut app, Return::Escape);
        let kept = bounds_of(&pass_of(&ctx, &mut app), Role::Link, &name);
        open_info(&ctx, &mut app, screen, Open::Keyboard);
        return_by(&ctx, &mut app, Return::Escape);
        let again = bounds_of(&pass_of(&ctx, &mut app), Role::Link, &name);
        assert_eq!(again, kept, "{screen:?}: keyboard");
        assert!(in_view(again), "{screen:?}: {again:?}");
    }
}

/// Enter held on Back: the first press goes back and the row takes the
/// focus; the key's repeats do not open the screen again.
#[test]
fn a_held_enter_on_back_does_not_reopen_the_screen() {
    for screen in INFO_SCREENS {
        let (ctx, mut app) = on_settings_settled(System::Windows);
        open_info(&ctx, &mut app, screen, Open::Keyboard);
        let back = app.strings.label("window-back");
        tab_until(&ctx, &mut app, &back);
        frame(&ctx, pressed(Key::Enter, false), |ui| app.both(ui));
        assert_eq!(app.screen, Screen::Settings, "{screen:?}");
        for _ in 0..4 {
            frame(&ctx, pressed(Key::Enter, true), |ui| app.both(ui));
            assert_eq!(app.screen, Screen::Settings, "{screen:?}");
        }
        let tree = pass_of(&ctx, &mut app);
        let row = app.strings.label(info_title(screen));
        assert_eq!(focus_of(&tree), Some(row), "{screen:?}");
    }
}

/// After a pointer return, a pointer click on empty space beside the link
/// (the left of its label row) takes the focus from the link at the click,
/// as egui gives up the focus on a click that lands elsewhere (its default
/// `SurrenderFocusOn`); no ring is drawn in the click's passes, the press's
/// (the link still focused) among them, or in the two after.
#[test]
fn the_link_shows_no_ring_after_a_pointer_click_elsewhere() {
    for system in SYSTEMS {
        let case = format!("{system:?}");
        let (ctx, mut app) = picker_on(system);
        return_by(&ctx, &mut app, Return::PointerBack);
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(link_focus_and_ring(&tree, &app), (true, false), "{case}");
        let link = app.strings.label(LINK_ID);
        let (_, node) = node_of(&tree, Role::Link, &link).expect("no link");
        let rect = bounds(node);
        let at = pos2(rect.left() - 8.0, rect.center().y);
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let steps = [
            vec![Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
        ];
        let mut seen = Vec::new();
        for events in steps {
            seen.push(link_focus_and_ring(
                &frame(&ctx, events, |ui| app.both(ui)),
                &app,
            ));
        }
        for _ in 0..2 {
            seen.push(link_focus_and_ring(&pass_of(&ctx, &mut app), &app));
        }
        // Focused through the press, unfocused from the click (the
        // release) on; never a ring, the press's pass included.
        let expected = [
            (true, false),
            (true, false),
            (false, false),
            (false, false),
            (false, false),
        ];
        assert_eq!(seen, expected, "{case}");
        assert_eq!(ctx.memory(|memory| memory.focused()), None, "{case}");
    }
}

#[test]
fn refocus_after_as_is_lands_on_the_face_lost_group() {
    let user = UserSettings {
        face_lost: FaceLost::Cover,
        ..UserSettings::default()
    };
    let (ctx, mut app, _) = on_settings(user);
    pass_of(&ctx, &mut app);
    open_confirmation(&ctx, &mut app);
    press_button(&ctx, &mut app, "confirm-as-is-keep");
    pass_of(&ctx, &mut app);
    pass_of(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(focus_of(&tree).as_deref(), Some(FACE_LOST_GROUP));
}

/// Settings draws no picture under any face-lost choice, so it makes no
/// thumbnail.
#[test]
fn settings_makes_no_thumbnail() {
    for face_lost in [
        FaceLost::Blur,
        FaceLost::Cover,
        FaceLost::Freeze,
        FaceLost::AsIs,
    ] {
        let ctx = themed();
        let mut app = with_pictures(System::Macos);
        let user = UserSettings {
            face_lost,
            ..under_the_picture()
        };
        app.saved = Saved::new(user, CameraChoice::Automatic, None);
        app.set_screen(&ctx, Screen::Settings);
        for _ in 0..3 {
            pass_of(&ctx, &mut app);
        }
        let made: Vec<usize> = (0..BackgroundPicture::ALL.len())
            .filter(|index| app.thumbs.texture(*index).is_some())
            .collect();
        assert_eq!(made, Vec::<usize>::new(), "{face_lost:?}");
    }
}

// The pointer guard after an information screen is opened by the pointer:
// every pass below carries an explicit input time.

/// The input time one clocked pass adds: 0.6 s is 12 passes, so a guard
/// that counted passes instead of time would not end in time.
const STEP: f64 = 0.05;

/// One drawn pass of `app`, `height` tall at the window's width, at input
/// time `time` (seconds) with `events`; its tree, as `test_support::frame`
/// makes it.
fn timed_pass(
    ctx: &egui::Context,
    app: &mut App,
    (time, height): (f64, f32),
    events: Vec<Event>,
) -> Tree {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            vec2(tokens::size::WINDOW_WIDTH, height),
        )),
        events,
        time: Some(time),
        focused: true,
        ..RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.both(ui));
    // No renderer takes the uploads here; egui asserts in debug builds that
    // an unhandled texture update is cleared, not dropped.
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.take();
    let (pairs, focus): (Vec<(NodeId, Node)>, _) = update.map_or((Vec::new(), None), |update| {
        (update.nodes, Some(update.focus))
    });
    let focus = pairs
        .iter()
        .find(|(id, _)| Some(*id) == focus)
        .map(|(_, node)| node.clone());
    let (ids, nodes) = pairs.into_iter().unzip();
    Tree {
        nodes,
        ids,
        uploads: Vec::new(),
        focus,
        shapes: output.shapes,
        commands: output.platform_output.commands,
    }
}

/// A window drawn at explicit input times, [`STEP`] apart unless a pass
/// names its own.
struct Clocked {
    ctx: egui::Context,
    time: f64,
    height: f32,
}

impl Clocked {
    fn new(height: f32) -> Clocked {
        Clocked {
            ctx: themed(),
            time: 10.0,
            height,
        }
    }

    /// One pass [`STEP`] after the last.
    fn pass(&mut self, app: &mut App, events: Vec<Event>) -> Tree {
        self.time += STEP;
        timed_pass(&self.ctx, app, (self.time, self.height), events)
    }

    /// One pass at `time`.
    fn at(&mut self, app: &mut App, time: f64, events: Vec<Event>) -> Tree {
        self.time = time;
        timed_pass(&self.ctx, app, (self.time, self.height), events)
    }
}

/// An app on Windows with a scripted update check, on Settings in
/// `clock`'s window.
fn guarded_rig(clock: &mut Clocked) -> (App, ScriptedUpdates) {
    let mut app = app(System::Windows);
    let script = ScriptedUpdates::new(UpdateState::Idle);
    app.updates = script.seam();
    app.set_screen(&clock.ctx, Screen::Settings);
    for _ in 0..3 {
        clock.pass(&mut app, Vec::new());
    }
    (app, script)
}

/// The centre of 지금 확인 on 버전 in `clock`'s window.
fn check_centre(clock: &mut Clocked, app: &mut App) -> Pos2 {
    app.set_screen(&clock.ctx, Screen::Version);
    clock.pass(app, Vec::new());
    let tree = clock.pass(app, Vec::new());
    let (_, button) = check_button(&tree, app);
    bounds(button).center()
}

/// Scrolls Settings, in small steps, until the row named by the message
/// `id` lies under `at` within the list's view; panics after 400 passes.
fn row_under(clock: &mut Clocked, app: &mut App, id: &str, at: Pos2) {
    let name = app.strings.label(id);
    let visible = |y: f32, height: f32| y > tokens::size::TOPBAR && y < height;
    for _ in 0..400 {
        let tree = clock.pass(app, Vec::new());
        let row = bounds_of(&tree, Role::Link, &name);
        if row.contains(at) && visible(at.y, clock.height) {
            // Let the list come to rest, then check again.
            let mut last = row;
            for _ in 0..30 {
                let now = bounds_of(&clock.pass(app, Vec::new()), Role::Link, &name);
                if now == last {
                    break;
                }
                last = now;
            }
            if last.contains(at) {
                return;
            }
        }
        clock.pass(app, wheel_at(at, -6.0));
    }
    panic!("{name} never came under {at:?}");
}

/// The mouse wheel at `at`, `points` up.
fn wheel_at(at: Pos2, points: f32) -> Vec<Event> {
    vec![
        Event::PointerMoved(at),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, points),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

/// Opens 버전 by a click on its row, the list scrolled to rest with the
/// row in view; the input time of the click's release.
fn open_version_by_click(clock: &mut Clocked, app: &mut App) -> f64 {
    let name = app.strings.label(info_view::VERSION_ID);
    for _ in 0..40 {
        let tree = clock.pass(app, Vec::new());
        if in_view(bounds_of(&tree, Role::Link, &name)) {
            break;
        }
        clock.pass(app, wheel(-120.0));
    }
    let mut at = Rect::NOTHING;
    for _ in 0..60 {
        let now = bounds_of(&clock.pass(app, Vec::new()), Role::Link, &name);
        if now == at {
            break;
        }
        at = now;
    }
    let centre = at.center();
    clock.pass(app, vec![Event::PointerMoved(centre)]);
    clock.pass(app, vec![primary(centre, true)]);
    clock.pass(app, vec![primary(centre, false)]);
    assert_eq!(app.screen, Screen::Version, "the row did not open 버전");
    clock.time
}

/// A mechanism test of the guard on 지금 확인, in a window shorter than the
/// product allows, chosen because in it Settings can be scrolled so that
/// 버전's row lies over where 지금 확인 stands, for certain: a double click
/// on the row there; the first click opens 버전; the second, 350 ms after
/// the first and two passes after the screen's first draw, falls on 지금
/// 확인 and presses nothing.
#[test]
fn a_double_click_on_an_info_row_opens_its_screen_and_presses_nothing_on_it() {
    let mut clock = Clocked::new(220.0);
    let (mut app, script) = guarded_rig(&mut clock);
    let button = check_centre(&mut clock, &mut app);
    app.set_screen(&clock.ctx, Screen::Settings);
    row_under(&mut clock, &mut app, info_view::VERSION_ID, button);
    clock.pass(&mut app, vec![Event::PointerMoved(button)]);
    clock.pass(&mut app, vec![primary(button, true)]);
    let start = clock.time;
    clock.at(&mut app, start + STEP, vec![primary(button, false)]);
    assert_eq!(app.screen, Screen::Version, "the first click");
    clock.at(&mut app, start + 0.15, Vec::new());
    let tree = clock.at(&mut app, start + 0.25, Vec::new());
    let (_, node) = check_button(&tree, &app);
    assert!(bounds(node).contains(button), "premise: not on 지금 확인");
    clock.at(&mut app, start + 0.35, vec![primary(button, true)]);
    clock.at(&mut app, start + 0.4, vec![primary(button, false)]);
    clock.pass(&mut app, Vec::new());
    assert_eq!(script.asks(), 0, "the second click pressed 지금 확인");
    assert_eq!(app.screen, Screen::Version);
}

/// Scrolls Settings, in `clock`'s window, until its last line is in view
/// and the list is at rest; the centre of the row named by the message
/// `id` then.
fn settings_at_its_end(clock: &mut Clocked, app: &mut App, id: &str) -> Pos2 {
    let last = app.strings.label(info_view::COPYRIGHT_ID);
    let name = app.strings.label(id);
    for _ in 0..40 {
        let tree = clock.pass(app, Vec::new());
        if in_view(bounds(showing(&tree, &last).expect("no last line"))) {
            break;
        }
        clock.pass(app, wheel(-120.0));
    }
    let mut at = Rect::NOTHING;
    for _ in 0..60 {
        let now = bounds_of(&clock.pass(app, Vec::new()), Role::Link, &name);
        if now == at {
            break;
        }
        at = now;
    }
    assert!(in_view(at), "{name} out of view: {at:?}");
    at.center()
}

/// A double click, at the window's real size, on the information row at
/// `at` (Settings scrolled to its end): the first click opens `screen`, the
/// second comes 350 ms after the first, two passes after the screen's
/// first draw.
fn double_click_at(clock: &mut Clocked, app: &mut App, at: Pos2, screen: Screen) {
    clock.pass(app, vec![Event::PointerMoved(at)]);
    clock.pass(app, vec![primary(at, true)]);
    let start = clock.time;
    clock.at(app, start + STEP, vec![primary(at, false)]);
    assert_eq!(app.screen, screen, "the first click");
    clock.at(app, start + 0.15, Vec::new());
    clock.at(app, start + 0.25, Vec::new());
    clock.at(app, start + 0.35, vec![primary(at, true)]);
    clock.at(app, start + 0.4, vec![primary(at, false)]);
    clock.pass(app, Vec::new());
}

/// At the window's normal size with Settings scrolled to its end, the
/// second click of a double click on 만든이's row lands on an address row
/// of the screen it opens, and asks for nothing.
#[test]
fn a_double_click_on_the_maker_row_opens_nothing_on_an_address_row() {
    let mut clock = Clocked::new(tokens::WINDOW_HEIGHT);
    let (mut app, _) = guarded_rig(&mut clock);
    let asked = opener_on(&mut app);
    let at = settings_at_its_end(&mut clock, &mut app, info_view::AUTHOR_ID);
    app.set_screen(&clock.ctx, Screen::Maker);
    clock.pass(&mut app, Vec::new());
    let tree = clock.pass(&mut app, Vec::new());
    let under = ADDRESS_ROWS.iter().find(|(id, _, _)| {
        let name = app.strings.label(id);
        node_of(&tree, Role::Link, &name).is_some_and(|(_, node)| bounds(node).contains(at))
    });
    assert!(under.is_some(), "premise: no address row lies at {at:?}");
    app.set_screen(&clock.ctx, Screen::Settings);
    let again = settings_at_its_end(&mut clock, &mut app, info_view::AUTHOR_ID);
    assert_eq!(again, at, "the list moved");
    double_click_at(&mut clock, &mut app, at, Screen::Maker);
    assert_eq!(*asked.borrow(), Vec::<Address>::new());
}

/// The same for 버전's row with a newer version shown, at the window's
/// normal size with Settings scrolled to its end, in the one case this rig
/// draws (Windows, English, no warning strip, the note its default
/// settings give): there the row lies below the whole update block of the screen
/// it opens (the releases link ends above it), so the second click lands
/// on no control, and nothing is asked, neither an address nor a check.
/// What lies there is asserted first; the guard's own work on 지금 확인 is
/// pinned by the mechanism test in a shorter window.
#[test]
fn a_double_click_on_the_version_row_lands_on_no_control_at_the_real_size() {
    let mut clock = Clocked::new(tokens::WINDOW_HEIGHT);
    let (mut app, script) = guarded_rig(&mut clock);
    script.set(newer());
    let asked = opener_on(&mut app);
    let at = settings_at_its_end(&mut clock, &mut app, info_view::VERSION_ID);
    app.set_screen(&clock.ctx, Screen::Version);
    clock.pass(&mut app, Vec::new());
    let tree = clock.pass(&mut app, Vec::new());
    let releases = app.strings.label("about-update-releases");
    let (_, link) = node_of(&tree, Role::Link, &releases).expect("no releases link");
    let controls: Vec<(Role, Option<&str>)> = tree
        .nodes
        .iter()
        .filter(|node| matches!(node.role(), Role::Link | Role::Button))
        .filter(|node| bounds(node).contains(at))
        .map(|node| (node.role(), node.label()))
        .collect();
    assert!(controls.is_empty(), "premise: {at:?} on {controls:?}");
    assert!(
        bounds(link).bottom() <= at.y,
        "premise: the link reaches {at:?}"
    );
    app.set_screen(&clock.ctx, Screen::Settings);
    let again = settings_at_its_end(&mut clock, &mut app, info_view::VERSION_ID);
    assert_eq!(again, at, "the list moved");
    double_click_at(&mut clock, &mut app, at, Screen::Version);
    assert_eq!(*asked.borrow(), Vec::<Address>::new());
    assert_eq!(script.asks(), 0);
}

/// The same for 오픈소스 라이선스's row: at the window's real size the
/// second click lands below the screen's one link, on no control; it stays
/// open, asks for nothing and focuses nothing.
#[test]
fn a_double_click_on_the_licence_row_opens_its_screen_and_asks_nothing() {
    let mut clock = Clocked::new(tokens::WINDOW_HEIGHT);
    let (mut app, script) = guarded_rig(&mut clock);
    let asked = opener_on(&mut app);
    let at = settings_at_its_end(&mut clock, &mut app, info_view::LICENCES_ID);
    double_click_at(&mut clock, &mut app, at, Screen::Licences);
    assert_eq!(app.screen, Screen::Licences);
    assert_eq!(*asked.borrow(), Vec::<Address>::new());
    assert_eq!(script.asks(), 0);
    let tree = clock.pass(&mut app, Vec::new());
    assert_eq!(focus_of(&tree), None);
}

/// A press on 지금 확인 inside the interval, released after it, presses
/// nothing.
#[test]
fn a_press_inside_the_interval_released_after_it_presses_nothing() {
    let mut clock = Clocked::new(tokens::WINDOW_HEIGHT);
    let (mut app, script) = guarded_rig(&mut clock);
    let button = check_centre(&mut clock, &mut app);
    app.set_screen(&clock.ctx, Screen::Settings);
    let opened = open_version_by_click(&mut clock, &mut app);
    clock.at(&mut app, opened + 0.1, vec![Event::PointerMoved(button)]);
    clock.at(&mut app, opened + 0.2, vec![primary(button, true)]);
    for step in 1..8 {
        clock.at(&mut app, opened + 0.2 + f64::from(step) * STEP, Vec::new());
    }
    clock.at(&mut app, opened + 0.6, vec![primary(button, false)]);
    clock.pass(&mut app, Vec::new());
    assert_eq!(script.asks(), 0);
}

/// A click on 지금 확인 that begins after the interval is taken.
#[test]
fn a_click_after_the_interval_is_taken() {
    let mut clock = Clocked::new(tokens::WINDOW_HEIGHT);
    let (mut app, script) = guarded_rig(&mut clock);
    let button = check_centre(&mut clock, &mut app);
    app.set_screen(&clock.ctx, Screen::Settings);
    let opened = open_version_by_click(&mut clock, &mut app);
    clock.at(&mut app, opened + 0.3, vec![Event::PointerMoved(button)]);
    clock.at(&mut app, opened + 0.6, vec![primary(button, true)]);
    clock.at(&mut app, opened + 0.65, vec![primary(button, false)]);
    assert_eq!(script.triggers(), [Trigger::Press]);
}

/// The toolkit's rule, pinned: a press made on 지금 확인 and held while
/// Escape goes back and Enter opens 버전 again from its row (no guard
/// then) is no click when it is released there: egui drops its click
/// candidate once the pressed widget is gone from a pass. No check is
/// asked.
#[test]
fn a_press_held_across_a_screen_change_is_no_click() {
    let mut clock = Clocked::new(tokens::WINDOW_HEIGHT);
    let (mut app, script) = guarded_rig(&mut clock);
    let button = check_centre(&mut clock, &mut app);
    app.set_screen(&clock.ctx, Screen::Settings);
    let opened = open_version_by_click(&mut clock, &mut app);
    clock.at(&mut app, opened + 0.1, vec![Event::PointerMoved(button)]);
    clock.at(&mut app, opened + 0.2, vec![primary(button, true)]);
    clock.pass(&mut app, key(Key::Escape));
    assert_eq!(app.screen, Screen::Settings, "Escape");
    let row = app.strings.label(info_view::VERSION_ID);
    for _ in 0..24 {
        let tree = clock.pass(&mut app, key(Key::Tab));
        if focus_of(&tree).as_deref() == Some(row.as_str()) {
            break;
        }
    }
    clock.pass(&mut app, key(Key::Enter));
    assert_eq!(app.screen, Screen::Version, "the keyboard's reopen");
    assert_eq!(app.guard_until, None, "a keyboard open sets no guard");
    clock.pass(&mut app, Vec::new());
    clock.pass(&mut app, Vec::new());
    clock.pass(&mut app, vec![primary(button, false)]);
    clock.pass(&mut app, Vec::new());
    assert_eq!(script.asks(), 0);
}

/// A press guarded on 버전, held through Escape to Settings and to the
/// main screen and released there, leaves nothing behind: 버전 opened
/// again from its row by the keyboard takes a later click on 지금 확인,
/// which asks once.
#[test]
fn a_guarded_press_released_on_the_main_screen_drops_no_later_click() {
    let mut clock = Clocked::new(tokens::WINDOW_HEIGHT);
    let (mut app, script) = guarded_rig(&mut clock);
    let button = check_centre(&mut clock, &mut app);
    app.set_screen(&clock.ctx, Screen::Settings);
    let opened = open_version_by_click(&mut clock, &mut app);
    clock.at(&mut app, opened + 0.1, vec![Event::PointerMoved(button)]);
    clock.at(&mut app, opened + 0.2, vec![primary(button, true)]);
    clock.pass(&mut app, key(Key::Escape));
    assert_eq!(app.screen, Screen::Settings, "the first Escape");
    clock.pass(&mut app, Vec::new());
    clock.pass(&mut app, key(Key::Escape));
    assert_eq!(app.screen, Screen::Main, "the second Escape");
    clock.pass(&mut app, vec![primary(button, false)]);
    clock.pass(&mut app, Vec::new());
    app.set_screen(&clock.ctx, Screen::Settings);
    clock.pass(&mut app, Vec::new());
    let row = app.strings.label(info_view::VERSION_ID);
    let mut reached = false;
    for _ in 0..24 {
        let tree = clock.pass(&mut app, key(Key::Tab));
        if focus_of(&tree).as_deref() == Some(row.as_str()) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reached {row}");
    clock.pass(&mut app, key(Key::Enter));
    assert_eq!(app.screen, Screen::Version, "the keyboard's open");
    clock.pass(&mut app, Vec::new());
    clock.pass(&mut app, vec![Event::PointerMoved(button)]);
    clock.pass(&mut app, vec![primary(button, true)]);
    clock.pass(&mut app, vec![primary(button, false)]);
    assert_eq!(script.triggers(), [Trigger::Press]);
}

/// The bar's Back is not guarded: a click on it inside the interval goes
/// back.
#[test]
fn back_clicked_within_the_interval_goes_back() {
    let mut clock = Clocked::new(tokens::WINDOW_HEIGHT);
    let (mut app, _) = guarded_rig(&mut clock);
    let opened = open_version_by_click(&mut clock, &mut app);
    let tree = clock.pass(&mut app, Vec::new());
    let back = app.strings.label("window-back");
    let at = bounds_of(&tree, Role::Button, &back).center();
    clock.at(&mut app, opened + 0.15, vec![Event::PointerMoved(at)]);
    clock.at(&mut app, opened + 0.2, vec![primary(at, true)]);
    clock.at(&mut app, opened + 0.25, vec![primary(at, false)]);
    assert_eq!(app.screen, Screen::Settings);
}

/// Keys are not held back: Tab to 지금 확인 and Enter, inside the interval
/// and in passes that carry no pointer release, ask once.
#[test]
fn a_key_on_a_screen_just_opened_by_pointer_is_taken() {
    let mut clock = Clocked::new(tokens::WINDOW_HEIGHT);
    let (mut app, script) = guarded_rig(&mut clock);
    let opened = open_version_by_click(&mut clock, &mut app);
    let name = check_name(&app);
    let mut reached = false;
    for _ in 0..6 {
        let tree = clock.pass(&mut app, key(Key::Tab));
        if focus_of(&tree).as_deref() == Some(name.as_str()) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reached {name}");
    clock.pass(&mut app, key(Key::Enter));
    assert!(clock.time < opened + POINTER_GUARD, "the key came too late");
    assert_eq!(script.triggers(), [Trigger::Press]);
}

// A text-only screen taller than its view: its area is one Tab stop that
// scrolls by keys.

/// One drawn pass of `app` in a window `height` tall; its tree.
fn pass_tall(ctx: &egui::Context, app: &mut App, height: f32, events: Vec<Event>) -> Tree {
    frame_high(ctx, (height, true), events, |ui| app.both(ui))
}

/// The scroll-view nodes of `tree`.
fn regions(tree: &Tree) -> Vec<&Node> {
    tree.nodes
        .iter()
        .filter(|node| node.role() == Role::ScrollView)
        .collect()
}

/// Tabs, in a window `height` tall, until the scroll-view node has the
/// focus; panics after 8.
fn tab_to_region(ctx: &egui::Context, app: &mut App, height: f32) {
    for _ in 0..8 {
        let tree = pass_tall(ctx, app, height, key(Key::Tab));
        if tree.focus.as_ref().map(Node::role) == Some(Role::ScrollView) {
            return;
        }
    }
    panic!("Tab never reached the region");
}

/// Whether the node showing `text` lies wholly between the bar and the
/// bottom of a window `height` tall.
fn shown_in(tree: &Tree, text: &str, height: f32) -> bool {
    let rect = bounds(showing(tree, text).unwrap_or_else(|| panic!("no {text}")));
    rect.top() >= tokens::size::TOPBAR - 0.5 && rect.bottom() <= height + 0.5
}

/// 가림을 만든 이유 in the pseudo locale is taller than the window: Tab
/// reaches its region; End shows its last paragraph, Home its first, and
/// Page Down and Down from the top reach the last one too.
#[test]
fn the_story_screen_reaches_its_last_line_by_keyboard_alone() {
    let height = tokens::WINDOW_HEIGHT;
    let (ctx, mut app) = on_screen(Screen::Story, System::Windows, Locale::Pseudo);
    let (first, last) = (
        app.strings.label("about-readme-1"),
        app.strings.label("about-readme-3"),
    );
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert!(!shown_in(&tree, &last, height), "premise: the story fits");
    tab_to_region(&ctx, &mut app, height);
    pass_tall(&ctx, &mut app, height, key(Key::End));
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert!(shown_in(&tree, &last, height), "End");
    pass_tall(&ctx, &mut app, height, key(Key::Home));
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert!(shown_in(&tree, &first, height), "Home");
    let mut reached = false;
    for step in 0..60 {
        let press = if step % 2 == 0 {
            Key::PageDown
        } else {
            Key::ArrowDown
        };
        pass_tall(&ctx, &mut app, height, key(press));
        if shown_in(
            &pass_tall(&ctx, &mut app, height, Vec::new()),
            &last,
            height,
        ) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Page Down and Down never reached the last line");
    assert_eq!(app.screen, Screen::Story);
}

/// A mechanism test in a window shorter than the product allows
/// ([`MAKER_SHORT`]): on Linux 만든이 is all text; in a window too short for
/// it, its region is a Tab stop, and End shows its last line.
#[test]
fn the_maker_screen_reaches_its_last_line_by_keyboard_alone_on_linux() {
    let height = MAKER_SHORT;
    let (ctx, mut app) = on_screen(Screen::Maker, System::Linux, Locale::Pseudo);
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert!(
        !shown_in(&tree, info_view::EMAIL, height),
        "premise: it fits"
    );
    tab_to_region(&ctx, &mut app, height);
    pass_tall(&ctx, &mut app, height, key(Key::End));
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert!(shown_in(&tree, info_view::EMAIL, height), "End");
}

/// 오픈소스 라이선스 is taller than the window on every system and holds
/// one link: Tab passes the link and reaches the region, named by the
/// screen's title; End shows its last line, Home its notice, and Page Down
/// from the top reaches the last line too.
#[test]
fn the_licence_screen_still_reaches_its_last_line_by_keyboard_alone() {
    let height = tokens::WINDOW_HEIGHT;
    for system in SYSTEMS {
        let (ctx, mut app) = on_screen(Screen::Licences, system, Locale::En);
        let (first, last) = (
            app.strings.label("licences-notice-terms"),
            app.strings.label("licences-rust-libraries-licence"),
        );
        let tree = pass_tall(&ctx, &mut app, height, Vec::new());
        assert!(
            !shown_in(&tree, &last, height),
            "{system:?}: premise broken: the last line is in view before any key"
        );
        let title = app.strings.label(info_view::LICENCES_ID);
        let found = regions(&tree);
        assert_eq!(found.len(), 1, "{system:?}: {found:?}");
        assert_eq!(found[0].label(), Some(title.as_str()), "{system:?}");
        tab_to_region(&ctx, &mut app, height);
        pass_tall(&ctx, &mut app, height, key(Key::End));
        let tree = pass_tall(&ctx, &mut app, height, Vec::new());
        assert!(shown_in(&tree, &last, height), "{system:?}: End");
        pass_tall(&ctx, &mut app, height, key(Key::Home));
        let tree = pass_tall(&ctx, &mut app, height, Vec::new());
        assert!(shown_in(&tree, &first, height), "{system:?}: Home");
        let reached = (0..40).any(|_| {
            pass_tall(&ctx, &mut app, height, key(Key::PageDown));
            shown_in(
                &pass_tall(&ctx, &mut app, height, Vec::new()),
                &last,
                height,
            )
        });
        assert!(reached, "{system:?}: Page Down never reached the last line");
        assert_eq!(app.screen, Screen::Licences, "{system:?}");
    }
}

// The link to the licence's full text, and the full text.

/// The role and name of each node Tab gives the focus to on 오픈소스
/// 라이선스 from nothing focused, over `tabs` Tabs, in a window of the
/// first height; a Tab that focuses nothing is left out.
fn licence_tab_order(app: &mut App, ctx: &egui::Context, tabs: usize) -> Vec<(Role, String)> {
    let height = tokens::WINDOW_HEIGHT;
    (0..tabs)
        .filter_map(|_| {
            let tree = pass_tall(ctx, app, height, key(Key::Tab));
            let focus = tree.focus.filter(|node| node.role() != Role::Window)?;
            Some((focus.role(), focus.label().unwrap_or_default().to_owned()))
        })
        .collect()
}

/// Tab on 오픈소스 라이선스 reaches the bar's buttons, then the link, then
/// the region, then the bar again: the link and the region are its two
/// stops below the bar.
#[test]
fn the_licence_screens_tab_order_is_the_bar_the_link_then_the_region() {
    for system in SYSTEMS {
        let (ctx, mut app) = on_screen(Screen::Licences, system, Locale::En);
        let order = licence_tab_order(&mut app, &ctx, 10);
        let link = app.strings.label("licences-full-text-link");
        let title = app.strings.label(info_view::LICENCES_ID);
        let at = |wanted: &(Role, String)| order.iter().position(|stop| stop == wanted);
        let link_at = at(&(Role::Link, link)).unwrap_or_else(|| panic!("{system:?}: {order:?}"));
        let region_at = at(&(Role::ScrollView, title)).expect("no region stop");
        assert_eq!(region_at, link_at + 1, "{system:?}: {order:?}");
        let before: Vec<Role> = order[..link_at].iter().map(|(role, _)| *role).collect();
        assert!(
            before.iter().all(|role| *role == Role::Button),
            "{system:?}: {order:?}"
        );
        let below = order[..region_at + 1]
            .iter()
            .filter(|(role, _)| *role != Role::Button)
            .count();
        assert_eq!(below, 2, "{system:?}: {order:?}");
    }
}

/// Enter, Space, an assistive client's click and a pointer click on the
/// link each open the full text, whose bar's title is the licence's name,
/// announced.
#[test]
fn the_link_opens_the_full_text_with_its_title() {
    let name_of = |app: &App| app.strings.label("licences-full-text-link");
    for activate in [Key::Enter, Key::Space] {
        let (ctx, mut app) = on_screen(Screen::Licences, System::Windows, Locale::En);
        let name = name_of(&app);
        tab_until(&ctx, &mut app, &name);
        frame(&ctx, key(activate), |ui| app.both(ui));
        assert_eq!(app.screen, Screen::LicenceText, "{activate:?}");
        let tree = pass_of(&ctx, &mut app);
        let title = app.strings.label(licence_text::TITLE_ID);
        assert_eq!(title, "GNU General Public License");
        let heading = tree
            .nodes
            .iter()
            .find(|node| node.role() == Role::Heading && node.label() == Some(title.as_str()))
            .unwrap_or_else(|| panic!("{activate:?}: no title"));
        assert_eq!(heading.live(), Some(Live::Polite), "{activate:?}");
        assert!(bounds(heading).bottom() <= tokens::size::TOPBAR);
    }
    let (ctx, mut app) = on_screen(Screen::Licences, System::Windows, Locale::En);
    let tree = pass_of(&ctx, &mut app);
    let (target, _) = node_of(&tree, Role::Link, &name_of(&app)).expect("no link");
    accessibility_clicks(&ctx, &mut app, &[target]);
    assert_eq!(app.screen, Screen::LicenceText, "an assistive click");
    let (ctx, mut app) = on_screen(Screen::Licences, System::Windows, Locale::En);
    press(&ctx, &mut app, "licences-full-text-link");
    assert_eq!(app.screen, Screen::LicenceText, "a click");
}

/// Back from the full text returns to 오픈소스 라이선스 where it was
/// scrolled: its offset is kept, as Settings' is.
#[test]
fn back_from_the_full_text_returns_to_the_licence_screen_where_it_was() {
    let (ctx, mut app) = on_screen(Screen::Licences, System::Windows, Locale::En);
    let heading = app.strings.label("licences-heading");
    let top_of = |app: &mut App| {
        let tree = pass_of(&ctx, app);
        bounds(showing(&tree, &heading).expect("no heading")).top()
    };
    let first = top_of(&mut app);
    frame(&ctx, wheel(-60.0), |ui| app.both(ui));
    // The wheel's scroll eases out by less than a point a pass at its end,
    // so two equal readings do not yet mean it has stopped: ten do.
    let (mut before, mut same) = (top_of(&mut app), 0);
    for _ in 0..200 {
        let now = top_of(&mut app);
        if now == before {
            same += 1;
            if same == 10 {
                break;
            }
        } else {
            (before, same) = (now, 0);
        }
    }
    assert_eq!(same, 10, "premise: the list never came to rest");
    assert!(before < first - 1.0, "premise: the wheel scrolled nothing");
    let tree = pass_of(&ctx, &mut app);
    let link = app.strings.label("licences-full-text-link");
    let (target, _) = node_of(&tree, Role::Link, &link).expect("no link");
    accessibility_clicks(&ctx, &mut app, &[target]);
    assert_eq!(app.screen, Screen::LicenceText);
    pass_of(&ctx, &mut app);
    press(&ctx, &mut app, "window-back");
    assert_eq!(app.screen, Screen::Licences);
    let after = top_of(&mut app);
    assert!(
        (after - before).abs() < 0.5,
        "the offset moved: {before} to {after}"
    );
}

/// Escape on the full text, nothing focused, goes back to 오픈소스
/// 라이선스; the next Escape to Settings.
#[test]
fn escape_goes_back_from_the_full_text() {
    for system in SYSTEMS {
        let ctx = themed();
        let mut app = app(system);
        app.open_on(&ctx, StartScreen::LicenceText);
        pass_of(&ctx, &mut app);
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Licences, "{system:?}");
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Settings, "{system:?}");
    }
}

/// Opens the full text from 오픈소스 라이선스 `how`, then draws one pass of
/// it.
fn open_text(ctx: &egui::Context, app: &mut App, how: Open) {
    let name = app.strings.label("licences-full-text-link");
    match how {
        Open::Keyboard => {
            tab_until(ctx, app, &name);
            frame(ctx, key(Key::Enter), |ui| app.both(ui));
        }
        Open::Assistive => {
            let tree = pass_of(ctx, app);
            let (target, _) = node_of(&tree, Role::Link, &name).expect("no link");
            accessibility_clicks(ctx, app, &[target]);
        }
        Open::Pointer => {
            // Past the guard's interval that the open of 오픈소스 라이선스
            // by a click may have armed.
            for _ in 0..40 {
                pass_of(ctx, app);
            }
            press(ctx, app, "licences-full-text-link");
        }
    }
    assert_eq!(app.screen, Screen::LicenceText, "{how:?}");
    pass_of(ctx, app);
}

/// Whether the link to the full text has the focus, and a ring round it.
fn text_link_focus_and_ring(tree: &Tree, app: &App) -> (bool, bool) {
    let link = app.strings.label("licences-full-text-link");
    let focused = focus_of(tree).as_ref() == Some(&link);
    let ring =
        node_of(tree, Role::Link, &link).is_some_and(|(_, node)| ring_round(tree, bounds(node)));
    (focused, ring)
}

/// The focus-return table for the link: opened without the pointer and
/// left without it, the link has the focus, with its ring, in view;
/// opened by a click, or left by one, nothing is focused.
#[test]
fn back_from_the_full_text_focuses_the_link_only_after_a_keyboard_open_and_back() {
    for open in [Open::Keyboard, Open::Assistive, Open::Pointer] {
        for back in RETURNS {
            let case = format!("{open:?} {back:?}");
            let (ctx, mut app) = on_screen(Screen::Licences, System::Windows, Locale::En);
            open_text(&ctx, &mut app, open);
            return_by(&ctx, &mut app, back);
            assert_eq!(app.screen, Screen::Licences, "{case}");
            pass_of(&ctx, &mut app);
            let tree = pass_of(&ctx, &mut app);
            let kept = open != Open::Pointer && back != Return::PointerBack;
            let expected = if kept { (true, true) } else { (false, false) };
            assert_eq!(text_link_focus_and_ring(&tree, &app), expected, "{case}");
            if kept {
                let link = app.strings.label("licences-full-text-link");
                assert!(in_view(bounds_of(&tree, Role::Link, &link)), "{case}");
            } else {
                assert_eq!(focus_of(&tree), None, "{case}");
            }
        }
    }
}

/// Settings to 오픈소스 라이선스 by keyboard, to the full text by keyboard,
/// then the bar's Back by keyboard twice: the link has the focus, then
/// Settings' row.
#[test]
fn keyboard_open_text_back_back_returns_focus_to_the_link_then_to_settings_row() {
    let (ctx, mut app) = on_settings_settled(System::Windows);
    open_info(&ctx, &mut app, Screen::Licences, Open::Keyboard);
    open_text(&ctx, &mut app, Open::Keyboard);
    activate_back_by_keyboard(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Licences);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(text_link_focus_and_ring(&tree, &app), (true, true));
    activate_back_by_keyboard(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Settings);
    pass_of(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    let row = app.strings.label(info_view::LICENCES_ID);
    assert_eq!(focus_of(&tree), Some(row.clone()));
    assert!(ring_round(&tree, bounds_of(&tree, Role::Link, &row)));
}

/// 오픈소스 라이선스 by keyboard, the full text by a click, then the bar's
/// Back by keyboard twice: nothing is focused on 오픈소스 라이선스, and
/// Settings' row is: each level keeps its own way of opening.
#[test]
fn pointer_open_text_keyboard_back_back_focuses_nothing_then_the_row() {
    let (ctx, mut app) = on_settings_settled(System::Windows);
    open_info(&ctx, &mut app, Screen::Licences, Open::Keyboard);
    open_text(&ctx, &mut app, Open::Pointer);
    activate_back_by_keyboard(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Licences);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(text_link_focus_and_ring(&tree, &app), (false, false));
    activate_back_by_keyboard(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Settings);
    pass_of(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    let row = app.strings.label(info_view::LICENCES_ID);
    assert_eq!(focus_of(&tree), Some(row));
}

/// 오픈소스 라이선스 by keyboard, the full text by keyboard, the tray's
/// Help, the tray's Settings, 오픈소스 라이선스 by a click, Back by
/// keyboard: no row is focused, since the tray's moves cleared both
/// levels.
#[test]
fn help_from_the_full_text_clears_both_levels() {
    let (ctx, mut app) = on_settings_settled(System::Windows);
    let record = tray_on(&mut app);
    open_info(&ctx, &mut app, Screen::Licences, Open::Keyboard);
    open_text(&ctx, &mut app, Open::Keyboard);
    record.borrow_mut().queued.push(TrayEvent::Help);
    pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Help);
    assert_eq!(app.opened_by_keyboard, [false; 2], "help");
    record.borrow_mut().queued.push(TrayEvent::Settings);
    pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Settings);
    pass_of(&ctx, &mut app);
    open_info(&ctx, &mut app, Screen::Licences, Open::Pointer);
    activate_back_by_keyboard(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Settings);
    pass_of(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(focus_of(&tree), None);
}

/// 오픈소스 라이선스 by keyboard, the full text by keyboard, then the
/// window hidden and shown again: hiding cleared both levels, so Back by
/// keyboard twice focuses neither the link nor Settings' row.
#[test]
fn hiding_the_window_on_the_full_text_clears_both_levels() {
    let (ctx, mut app) = on_settings_settled(System::Windows);
    open_info(&ctx, &mut app, Screen::Licences, Open::Keyboard);
    open_text(&ctx, &mut app, Open::Keyboard);
    app.hide(&ctx);
    assert_eq!(app.opened_by_keyboard, [false; 2], "hidden");
    app.show_window(&ctx);
    pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::LicenceText);
    activate_back_by_keyboard(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Licences);
    pass_of(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(focus_of(&tree), None, "오픈소스 라이선스");
    activate_back_by_keyboard(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Settings);
    pass_of(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(focus_of(&tree), None, "Settings");
}

/// With the region focused and scrolled to its end, Shift+Tab gives the
/// link the focus and brings it into view with its ring.
#[test]
fn shift_tab_from_the_region_brings_the_link_into_view_with_its_ring() {
    let height = tokens::WINDOW_HEIGHT;
    let (ctx, mut app) = on_screen(Screen::Licences, System::Windows, Locale::En);
    tab_to_region(&ctx, &mut app, height);
    pass_tall(&ctx, &mut app, height, key(Key::End));
    let link = app.strings.label("licences-full-text-link");
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert!(
        !in_view(bounds_of(&tree, Role::Link, &link)),
        "premise: the link is in view at the end"
    );
    pass_tall(&ctx, &mut app, height, shifted(Key::Tab));
    pass_tall(&ctx, &mut app, height, Vec::new());
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert_eq!(text_link_focus_and_ring(&tree, &app), (true, true));
    assert!(in_view(bounds_of(&tree, Role::Link, &link)));
}

/// An arrow on the focused link moves the focus as on Settings' rows, by
/// the toolkit's own rule; it never leaves the window with nothing
/// focused.
#[test]
fn an_arrow_on_the_link_never_loses_the_focus() {
    for arrow in [
        Key::ArrowDown,
        Key::ArrowUp,
        Key::ArrowLeft,
        Key::ArrowRight,
    ] {
        let (ctx, mut app) = on_screen(Screen::Licences, System::Windows, Locale::En);
        let link = app.strings.label("licences-full-text-link");
        tab_until(&ctx, &mut app, &link);
        frame(&ctx, key(arrow), |ui| app.both(ui));
        let tree = pass_of(&ctx, &mut app);
        let focus = tree.focus.filter(|node| node.role() != Role::Window);
        assert!(focus.is_some(), "{arrow:?}: the focus is lost");
        assert_eq!(app.screen, Screen::Licences, "{arrow:?}");
    }
}

/// The second click of a double click on Settings' 오픈소스 라이선스 row,
/// landing on the link of the screen it opened, does not open the full
/// text: the pointer guard filters the link's action.
#[test]
fn a_double_click_on_the_licence_row_does_not_open_the_full_text() {
    // At the window's real size Settings' row, at its end, lies below the
    // link; a window shorter than the product allows lets Settings be
    // scrolled until the row lies over the link, whose place does not
    // depend on the window's height.
    let mut clock = Clocked::new(300.0);
    let (mut app, _) = guarded_rig(&mut clock);
    let link = app.strings.label("licences-full-text-link");
    app.set_screen(&clock.ctx, Screen::Licences);
    clock.pass(&mut app, Vec::new());
    let tree = clock.pass(&mut app, Vec::new());
    let at = bounds_of(&tree, Role::Link, &link).center();
    assert!(at.y < clock.height, "premise: the link is out of view");
    app.set_screen(&clock.ctx, Screen::Settings);
    row_under(&mut clock, &mut app, info_view::LICENCES_ID, at);
    double_click_at(&mut clock, &mut app, at, Screen::Licences);
    assert_eq!(
        app.screen,
        Screen::Licences,
        "the second click opened the text"
    );
    let tree = clock.pass(&mut app, Vec::new());
    assert!(
        bounds_of(&tree, Role::Link, &link).contains(at),
        "premise: the second click was not on the link"
    );
}

/// The full text is taller than the window: Tab reaches its region; End
/// shows its last block, Home its first line.
#[test]
fn the_full_text_reaches_its_last_line_by_keyboard_alone() {
    let height = tokens::WINDOW_HEIGHT;
    let (ctx, mut app) = on_screen(Screen::LicenceText, System::Windows, Locale::En);
    // The licence's own first line; the bar's title is set in other case.
    let first = "GNU GENERAL PUBLIC LICENSE";
    // The file's last paragraph, read from a pass tall enough to paint it.
    let last_block = painted_starting(
        &pass_tall(&ctx, &mut app, 60_000.0, Vec::new()),
        "The GNU General Public License does not permit",
    );
    assert!(last_block.ends_with("<https://www.gnu.org/licenses/why-not-lgpl.html>."));
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert!(
        !painted_in_view(&tree, &last_block),
        "premise broken: the end is in view before any key"
    );
    tab_to_region(&ctx, &mut app, height);
    pass_tall(&ctx, &mut app, height, key(Key::End));
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert!(painted_in_view(&tree, &last_block), "End");
    pass_tall(&ctx, &mut app, height, key(Key::Home));
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert!(shown_in(&tree, first, height), "Home");
    assert_eq!(app.screen, Screen::LicenceText);
}

/// The painted text that starts with `start`; panics when none.
fn painted_starting(tree: &Tree, start: &str) -> String {
    let mut found = None;
    each_shape(tree, &mut |shape| {
        if let egui::Shape::Text(text) = shape
            && text.galley.job.text.starts_with(start)
        {
            found = Some(text.galley.job.text.clone());
        }
    });
    found.unwrap_or_else(|| panic!("nothing painted starts with {start}"))
}

/// No region stop where the area holds a Tab stop (만든이 on macOS and
/// Windows, 버전 with its button) or fits its view (버전 without a key,
/// 만든이 on Linux in a full window, 가림을 만든 이유 in a very tall one).
/// The cases with tab stops are drawn in [`MAKER_SHORT`], shorter than the
/// product allows, where their text would otherwise make a region.
#[test]
fn a_screen_with_tab_stops_inside_or_that_fits_has_no_region_stop() {
    let short = MAKER_SHORT;
    for system in LINKING {
        let (ctx, mut app) = on_maker(system, Locale::Pseudo);
        let tree = pass_tall(&ctx, &mut app, short, Vec::new());
        assert!(regions(&tree).is_empty(), "{system:?}: 만든이");
    }
    let (ctx, mut app, _) = version_updating(System::Linux, Locale::Pseudo, UpdateState::Idle);
    let tree = pass_tall(&ctx, &mut app, short, Vec::new());
    assert!(regions(&tree).is_empty(), "버전 with its button");
    let (ctx, mut app) = on_screen(Screen::Version, System::Linux, Locale::Pseudo);
    let tree = pass_tall(&ctx, &mut app, short, Vec::new());
    assert!(regions(&tree).is_empty(), "버전 without a key");
    let (ctx, mut app) = on_maker(System::Linux, Locale::En);
    let tree = pass_tall(&ctx, &mut app, tokens::WINDOW_HEIGHT, Vec::new());
    assert!(regions(&tree).is_empty(), "만든이 that fits");
    let (ctx, mut app) = on_screen(Screen::Story, System::Linux, Locale::En);
    pass_tall(&ctx, &mut app, 4000.0, Vec::new());
    let tree = pass_tall(&ctx, &mut app, 4000.0, Vec::new());
    assert!(regions(&tree).is_empty(), "가림을 만든 이유 that fits");
}

/// The story's region is a scroll view named by the screen's title; with
/// the region focused, Escape drops the focus first, and the next one goes
/// back.
#[test]
fn the_story_region_is_named_by_the_title_and_escape_drops_its_focus_first() {
    let height = tokens::WINDOW_HEIGHT;
    let (ctx, mut app) = on_screen(Screen::Story, System::Macos, Locale::Pseudo);
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    let title = app.strings.label(settings_view::STORY_ID);
    let found = regions(&tree);
    let [region] = found[..] else {
        panic!("not one region: {found:?}");
    };
    assert_eq!(region.label(), Some(title.as_str()));
    tab_to_region(&ctx, &mut app, height);
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    let focused = tree.focus.as_ref().expect("no focus");
    assert!(ring_round(&tree, bounds(focused)), "no ring on the region");
    pass_tall(&ctx, &mut app, height, key(Key::Escape));
    assert_eq!(app.screen, Screen::Story);
    assert_eq!(ctx.memory(|memory| memory.focused()), None);
    pass_tall(&ctx, &mut app, height, key(Key::Escape));
    assert_eq!(app.screen, Screen::Settings);
}

/// With the story's region focused, no arrow moves the focus off it.
#[test]
fn no_arrow_moves_the_focus_off_the_story_region() {
    let height = tokens::WINDOW_HEIGHT;
    let (ctx, mut app) = on_screen(Screen::Story, System::Windows, Locale::Pseudo);
    tab_to_region(&ctx, &mut app, height);
    for arrow in [
        Key::ArrowDown,
        Key::ArrowUp,
        Key::ArrowLeft,
        Key::ArrowRight,
    ] {
        pass_tall(&ctx, &mut app, height, key(arrow));
        let tree = pass_tall(&ctx, &mut app, height, Vec::new());
        let role = tree.focus.as_ref().map(Node::role);
        assert_eq!(role, Some(Role::ScrollView), "{arrow:?}");
    }
}

/// The story in the pseudo locale with its region focused by Tab; the
/// first paragraph's text, to watch the scroll by.
fn story_region_focused() -> (egui::Context, App, String) {
    let (ctx, mut app) = on_screen(Screen::Story, System::Windows, Locale::Pseudo);
    tab_to_region(&ctx, &mut app, tokens::WINDOW_HEIGHT);
    let first = app.strings.label("about-readme-1");
    (ctx, app, first)
}

/// The first paragraph's top after one pass with `events` and one after.
fn top_after(ctx: &egui::Context, app: &mut App, first: &str, events: Vec<Event>) -> f32 {
    let height = tokens::WINDOW_HEIGHT;
    pass_tall(ctx, app, height, events);
    let tree = pass_tall(ctx, app, height, Vec::new());
    bounds(showing(&tree, first).expect("no paragraph")).top()
}

/// Shift and a key pressed together, then released.
fn shifted(key: Key) -> Vec<Event> {
    [true, false]
        .into_iter()
        .map(|pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        })
        .collect()
}

/// With the region focused, Space scrolls a page down, Shift+Space a page
/// back up, and Page Up after Page Down back to the top.
#[test]
fn space_shift_space_and_page_up_scroll_the_story_region() {
    let (ctx, mut app, first) = story_region_focused();
    let top = top_after(&ctx, &mut app, &first, Vec::new());
    let down = top_after(&ctx, &mut app, &first, key(Key::Space));
    assert!(down < top - 1.0, "Space: {top} to {down}");
    let up = top_after(&ctx, &mut app, &first, shifted(Key::Space));
    assert!((up - top).abs() < 0.5, "Shift+Space: {top} to {up}");
    let paged = top_after(&ctx, &mut app, &first, key(Key::PageDown));
    assert!(paged < top - 1.0, "Page Down: {top} to {paged}");
    let back = top_after(&ctx, &mut app, &first, key(Key::PageUp));
    assert!((back - top).abs() < 0.5, "Page Up: {top} to {back}");
}

/// Space on the focused region activates nothing: the screen stays, the
/// focus stays on the region, and no address is asked for.
#[test]
fn space_on_the_focused_region_activates_nothing() {
    let (ctx, mut app, first) = story_region_focused();
    let asked = opener_on(&mut app);
    top_after(&ctx, &mut app, &first, key(Key::Space));
    let tree = pass_tall(&ctx, &mut app, tokens::WINDOW_HEIGHT, Vec::new());
    assert_eq!(app.screen, Screen::Story);
    assert_eq!(tree.focus.as_ref().map(Node::role), Some(Role::ScrollView));
    assert_eq!(*asked.borrow(), Vec::<Address>::new());
}

/// The mouse wheel scrolls the story while its region has the focus, and
/// the focus stays.
#[test]
fn the_wheel_scrolls_while_the_region_has_the_focus() {
    let (ctx, mut app, first) = story_region_focused();
    let top = top_after(&ctx, &mut app, &first, Vec::new());
    let over = pos2(
        tokens::size::WINDOW_WIDTH / 2.0,
        tokens::WINDOW_HEIGHT / 2.0,
    );
    pass_tall(
        &ctx,
        &mut app,
        tokens::WINDOW_HEIGHT,
        wheel_at(over, -120.0),
    );
    let mut moved = top;
    for _ in 0..10 {
        moved = top_after(&ctx, &mut app, &first, Vec::new());
    }
    assert!(moved < top - 1.0, "the wheel: {top} to {moved}");
    let tree = pass_tall(&ctx, &mut app, tokens::WINDOW_HEIGHT, Vec::new());
    assert_eq!(tree.focus.as_ref().map(Node::role), Some(Role::ScrollView));
}

/// A click on the story's text takes no focus when the region has none,
/// and does not drop the region's focus when it has it.
#[test]
fn a_click_on_the_storys_text_neither_takes_nor_drops_the_regions_focus() {
    let height = tokens::WINDOW_HEIGHT;
    let (ctx, mut app) = on_screen(Screen::Story, System::Windows, Locale::Pseudo);
    let first = app.strings.label("about-readme-1");
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    let at = bounds(showing(&tree, &first).expect("no paragraph")).center();
    let click_at = |ctx: &egui::Context, app: &mut App| {
        for events in [
            vec![Event::PointerMoved(at)],
            vec![primary(at, true)],
            vec![primary(at, false)],
        ] {
            pass_tall(ctx, app, height, events);
        }
        pass_tall(ctx, app, height, Vec::new())
    };
    let tree = click_at(&ctx, &mut app);
    assert_eq!(focus_of(&tree), None, "the click took the focus");
    tab_to_region(&ctx, &mut app, height);
    let tree = click_at(&ctx, &mut app);
    let role = tree.focus.as_ref().map(Node::role);
    assert_eq!(role, Some(Role::ScrollView), "the click dropped the focus");
}

/// Back by Enter on the bar's Back from a screen opened by keyboard, and
/// the refused Quit's dialog opening before Settings' first pass: the
/// return is dropped, so nothing is focused once the dialog is gone.
#[test]
fn the_info_rows_return_is_dropped_under_a_dialog() {
    let mut run = reading();
    run.app.set_screen(&run.ctx, Screen::Settings);
    for _ in 0..3 {
        pass_of(&run.ctx, &mut run.app);
    }
    open_info(&run.ctx, &mut run.app, Screen::Version, Open::Keyboard);
    let back = run.app.strings.label("window-back");
    tab_until(&run.ctx, &mut run.app, &back);
    frame(&run.ctx, key(Key::Enter), |ui| run.app.both(ui));
    assert_eq!(run.app.screen, Screen::Settings);
    assert!(run.app.return_wish.is_some(), "premise: no return asked");
    run.record.borrow_mut().queued.push(TrayEvent::Quit);
    pass_of(&run.ctx, &mut run.app);
    assert!(run.app.refusal.is_some(), "the Quit was not refused");
    assert!(
        run.app.return_wish.is_none(),
        "the return outlived the dialog"
    );
    let row = settings_view::info_row(InfoRow::Version);
    let focused = run.ctx.memory(|memory| memory.focused());
    assert_ne!(
        focused,
        Some(row),
        "the row took the focus under the dialog"
    );
    run.app.refusal = None;
    let tree = pass_of(&run.ctx, &mut run.app);
    assert_eq!(focus_of(&tree), None);
}

// 버전 read to its end by keyboard.

/// A window short enough that 버전's update block does not fit under the
/// bar: shorter than the product allows (mechanism tests only).
const VERSION_SHORT: f32 = 260.0;

/// A mechanism test, in a window shorter than the product allows: in the
/// pseudo locale with a newer release shown, Tab to 지금 확인 keeps it in
/// view (the block below it as far as the view holds), and Tab to the
/// releases row brings that into view.
#[test]
fn in_a_window_too_short_for_the_block_the_button_stays_in_view_and_tab_reaches_the_releases_row() {
    let height = VERSION_SHORT;
    let (ctx, mut app, script) = version_updating(System::Macos, Locale::Pseudo, UpdateState::Idle);
    script.finish(newer());
    let releases = app.strings.label("about-update-releases");
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert!(
        !shown_in(&tree, &releases, height),
        "premise: the block fits"
    );
    let name = check_name(&app);
    let mut reached = false;
    for _ in 0..8 {
        let tree = pass_tall(&ctx, &mut app, height, key(Key::Tab));
        if focus_of(&tree).as_deref() == Some(name.as_str()) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reached {name}");
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert!(shown_in(&tree, &name, height), "the button left the view");
    // The line under the button too, so a scroll to the button alone fails.
    let (_, button) = node_of(&tree, Role::Button, &name).expect("no button");
    let sentence = button.description().expect("no sentence");
    assert!(
        painted_in_view(&tree, sentence),
        "the sentence is out of view"
    );
    pass_tall(&ctx, &mut app, height, key(Key::Tab));
    let tree = pass_tall(&ctx, &mut app, height, Vec::new());
    assert_eq!(focus_of(&tree), Some(releases.clone()));
    assert!(shown_in(&tree, &releases, height), "the releases row");
}

/// The last painted text reading `text`: where it lies, and the clip it was
/// painted under (for a line in a scroll area, the area's visible rect).
fn painted_at(tree: &Tree, text: &str) -> Option<(Rect, Rect)> {
    fn find(shape: &egui::Shape, text: &str) -> Option<Rect> {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().rev().find_map(|shape| find(shape, text)),
            egui::Shape::Text(shape) if shape.galley.job.text == text => {
                Some(shape.galley.rect.translate(shape.pos.to_vec2()))
            }
            _ => None,
        }
    }
    tree.shapes
        .iter()
        .rev()
        .find_map(|clipped| find(&clipped.shape, text).map(|rect| (rect, clipped.clip_rect)))
}

/// Whether `text` is painted wholly inside the clip it was painted under.
fn painted_in_view(tree: &Tree, text: &str) -> bool {
    painted_at(tree, text).is_some_and(|(rect, clip)| {
        rect.top() >= clip.top() - 0.5 && rect.bottom() <= clip.bottom() + 0.5
    })
}

/// The notes 버전 can show, each with what lies under the button.
const NOTES: [UpdateNote; 3] = [
    UpdateNote::Pressed,
    UpdateNote::Automatic,
    UpdateNote::NotByItself,
];

/// 버전 at the window's minimum inner size (`chrome::viewport`'s minimum:
/// the window's one width by its first height), drawn by `paint_sub` on
/// `system` in the pseudo locale with the bare-face warning strip shown and
/// a newer release shown under `note`, after Tab has given 지금 확인 the
/// focus; the tree of the pass after, the strip's bottom, and the texts
/// painted on the block's lines (the row's label and the button's name
/// first).
fn version_at_the_minimum(system: System, note: UpdateNote) -> (Tree, f32, Vec<String>) {
    let strings = Strings::for_system(Locale::Pseudo, system);
    let shown = ResultShown {
        look: UpdateLook::Newer {
            version: newer_version(),
            released: "2026-12-31".to_owned(),
        },
        presses: 1,
        finished: 1,
        live: false,
        note,
        install: InstallShown::Nothing,
        install_presses: 0,
        install_changes: 0,
        install_live: false,
    };
    let (tree, strip) = shown_at_the_minimum(system, &strings, &shown);
    let name = strings.label("about-update-check");
    let sentence = match note {
        UpdateNote::Automatic => "about-update-sentence-automatic",
        UpdateNote::Pressed | UpdateNote::NotByItself => "about-update-sentence",
    };
    let mut lines = vec![
        strings.label(info_view::VERSION_ID),
        name,
        env!("CARGO_PKG_VERSION").to_owned(),
        strings.label(sentence),
        strings.update_newer(&newer_version(), "2026-12-31"),
        strings.label("about-update-releases"),
        info_view::RELEASES_SHOWN.to_owned(),
    ];
    if note == UpdateNote::NotByItself {
        lines.push(strings.label("about-update-not-automatic"));
    }
    (tree, strip, lines)
}

/// 버전 showing `shown` at the window's minimum inner size, drawn by
/// `paint_sub` on `system` in `strings` with the bare-face warning strip
/// shown, after Tab has given 지금 확인 the focus; the tree of the pass
/// after, and the strip's bottom.
fn shown_at_the_minimum(system: System, strings: &Strings, shown: &ResultShown) -> (Tree, f32) {
    let (_, facts) = bare_facts().into_iter().next().expect("a row");
    let warning = strings.text(
        window_view(&facts)
            .bare_output_warning()
            .expect("a warning"),
    );
    let start = english_start();
    let user = UserSettings::default();
    let mut paint = |ui: &mut Ui| {
        paint_sub(
            ui,
            system,
            (strings, &start),
            Screen::Version,
            &facts,
            (&user, None, true, Covering::On),
            Some(shown),
        );
    };
    let ctx = themed();
    let name = strings.label("about-update-check");
    frame(&ctx, Vec::new(), &mut paint);
    let mut reached = false;
    for _ in 0..8 {
        let tree = frame(&ctx, key(Key::Tab), &mut paint);
        if focus_of(&tree).as_deref() == Some(name.as_str()) {
            reached = true;
            break;
        }
    }
    let note = shown.note;
    assert!(reached, "{system:?} {note:?}: Tab never reached {name}");
    frame(&ctx, Vec::new(), &mut paint);
    let tree = frame(&ctx, Vec::new(), &mut paint);
    let strip = bounds(showing(&tree, &warning).expect("no warning")).bottom();
    (tree, strip)
}

/// At the window's minimum size, in the pseudo locale, with the warning
/// strip and a newer release shown, under every note: after Tab to 지금
/// 확인 every line of the update block (the row, the sentence, the line
/// "does not check by itself" where it is drawn, the result line, the
/// releases row's name and address) is painted wholly inside the scroll
/// area's visible rect, under the strip.
#[test]
fn at_the_minimum_window_size_the_whole_update_block_is_in_view_with_the_button() {
    for system in SYSTEMS {
        for note in NOTES {
            let (tree, strip, lines) = version_at_the_minimum(system, note);
            for text in &lines {
                let (rect, clip) = painted_at(&tree, text)
                    .unwrap_or_else(|| panic!("{system:?} {note:?}: {text} not painted"));
                let case =
                    format!("{system:?} {note:?} {text}: {rect:?} in {clip:?}, strip {strip}");
                assert!(clip.top() >= strip - 0.5, "{case}");
                assert!(rect.top() >= clip.top() - 0.5, "{case}");
                assert!(rect.bottom() <= clip.bottom() + 0.5, "{case}");
            }
        }
    }
}

/// 버전 is read to its last line by keyboard at its minimum size, the
/// hardest case (a taller window, at the one width, holds more of the
/// screen): Tab to 지금 확인 shows the whole block down to the releases
/// row, the screen's last line.
#[test]
fn the_version_screen_reaches_its_last_line_by_keyboard_alone() {
    for system in SYSTEMS {
        let (tree, _, _) = version_at_the_minimum(system, UpdateNote::NotByItself);
        let shown = painted_in_view(&tree, info_view::RELEASES_SHOWN);
        assert!(shown, "{system:?}: the releases row is out of view");
    }
}

// What 버전 shows of a newer version's install (ADR-0029): one status line,
// 지금 설치, and the releases row. Nothing here makes a state: the tests set
// it as the product's later slice will.

/// Every install state the view draws, every reason and both retries,
/// about the scripted newer version.
fn install_states() -> Vec<InstallShown> {
    let version = newer_version();
    let reasons = [
        InstallNotHere::NotThisMac,
        InstallNotHere::NotInApplications,
        InstallNotHere::CameraOff,
        InstallNotHere::CannotChange,
        InstallNotHere::NotThisCopy,
    ];
    let mut states: Vec<InstallShown> = reasons
        .into_iter()
        .map(|reason| InstallShown::NotHere(reason, version))
        .collect();
    states.extend([
        InstallShown::Offered(version),
        InstallShown::Downloading(version),
        InstallShown::Ready(version),
        InstallShown::ReadyHeld(version),
        InstallShown::Installing(version),
    ]);
    for retry in [InstallRetry::Again, InstallRetry::ByHand] {
        states.push(InstallShown::Failed(retry, version));
        states.push(InstallShown::FetchFailed(retry, version));
    }
    states
}

/// The design's table for `state` under `note`: its line's message, 지금
/// 설치 (`None`: not drawn; otherwise whether it is enabled while no check
/// runs), and whether the releases row stands.
fn install_table(state: InstallShown, note: UpdateNote) -> (&'static str, Option<bool>, bool) {
    let automatic = note == UpdateNote::Automatic;
    match state {
        InstallShown::Nothing => panic!("no line for nothing"),
        InstallShown::NotHere(InstallNotHere::NotThisMac, _) => {
            ("about-install-not-this-mac", None, true)
        }
        InstallShown::NotHere(InstallNotHere::NotInApplications, _) => {
            ("about-install-not-applications", None, true)
        }
        InstallShown::NotHere(InstallNotHere::CameraOff, _) => {
            ("about-install-camera-off", None, true)
        }
        InstallShown::NotHere(InstallNotHere::CannotChange, _) => {
            ("about-install-cannot-change", None, true)
        }
        InstallShown::NotHere(InstallNotHere::NotThisCopy, _) => {
            ("about-install-not-this-copy", None, true)
        }
        InstallShown::Offered(_) => ("about-install-offered", Some(true), true),
        InstallShown::Downloading(_) => ("about-install-downloading", None, false),
        InstallShown::Ready(_) if automatic => ("about-install-ready-automatic", Some(true), false),
        InstallShown::Ready(_) => ("about-install-ready", Some(true), false),
        InstallShown::ReadyHeld(_) => ("about-install-ready-held", Some(true), false),
        InstallShown::Installing(_) => ("about-install-installing", Some(false), false),
        InstallShown::Failed(InstallRetry::Again, _) if automatic => {
            ("about-install-failed-again-automatic", None, true)
        }
        InstallShown::Failed(InstallRetry::Again, _) => ("about-install-failed-again", None, true),
        InstallShown::Failed(InstallRetry::ByHand, _) => {
            ("about-install-failed-by-hand", None, true)
        }
        InstallShown::FetchFailed(InstallRetry::Again, _) => {
            ("about-install-fetch-failed-again", None, true)
        }
        InstallShown::FetchFailed(InstallRetry::ByHand, _) => {
            ("about-install-fetch-failed-by-hand", None, true)
        }
    }
}

/// Whether a download or an install runs in `state`.
fn busy_state(state: InstallShown) -> bool {
    matches!(
        state,
        InstallShown::Downloading(_) | InstallShown::Installing(_)
    )
}

/// The setting and the verdict that give `note` on macOS.
fn set_note(app: &mut App, script: &ScriptedUpdates, note: UpdateNote) {
    let (setting, verdict) = match note {
        UpdateNote::Pressed => (AutoUpdate::Off, SelfVerdict::Pending),
        UpdateNote::Automatic => (AutoUpdate::On, SelfVerdict::Pending),
        UpdateNote::NotByItself => (AutoUpdate::On, SelfVerdict::Off(SelfOff::NoTeamEntry)),
    };
    app.saved.user.auto_update = setting;
    script.set_verdict(verdict);
}

/// An app on macOS in `locale`, over a scripted check in `look`, with
/// `note` and the install's `state` set before 버전 is entered; after the
/// visit's first drawn pass.
fn version_under(
    locale: Locale,
    look: UpdateState,
    state: InstallShown,
    note: UpdateNote,
) -> (egui::Context, App, ScriptedUpdates) {
    let ctx = themed();
    let mut app = app(System::Macos);
    app.strings = Strings::for_system(locale, System::Macos);
    let script = ScriptedUpdates::new(look);
    set_note(&mut app, &script, note);
    app.updates = script.seam();
    (app.updates.set_wake)(Arc::from(waker(&ctx)));
    app.set_install_shown(state);
    app.set_screen(&ctx, Screen::Version);
    pass_of(&ctx, &mut app);
    (ctx, app, script)
}

/// The line `state` shows under `note`, in `app`'s language.
fn install_text(app: &App, state: InstallShown, note: UpdateNote) -> String {
    let (id, _, _) = install_table(state, note);
    app.strings.install_line(id, &newer_version())
}

/// The one Label node showing `text` in `tree`: its id and live setting.
fn one_line(tree: &Tree, text: &str) -> (NodeId, Option<Live>) {
    let [(id, node)] = lines_showing(tree, text)[..] else {
        panic!("{text}: not one line");
    };
    (id, node.live())
}

/// The name of 지금 설치.
fn install_name(app: &App) -> String {
    app.strings.label("about-install-now")
}

/// 지금 설치's node in `tree`, if drawn.
fn install_button<'a>(tree: &'a Tree, app: &App) -> Option<&'a Node> {
    node_of(tree, Role::Button, &install_name(app)).map(|(_, node)| node)
}

/// Scrolls 지금 설치 into the window and clicks it.
fn click_install(ctx: &egui::Context, app: &mut App) {
    let name = install_name(app);
    wheel_until_node_inside(ctx, app, Role::Button, &name);
    let tree = pass_of(ctx, app);
    let at = bounds_of(&tree, Role::Button, &name).center();
    click(ctx, at, |ui| app.both(ui));
}

/// The names of the nodes that carry a polite live property.
fn polite(tree: &Tree) -> Vec<String> {
    tree.nodes
        .iter()
        .filter(|node| node.live() == Some(Live::Polite))
        .filter_map(|node| node.label().or(node.value()).map(str::to_owned))
        .collect()
}

/// The names of the nodes that carry any live property, sorted.
fn with_live(tree: &Tree) -> Vec<String> {
    let mut names: Vec<String> = tree
        .nodes
        .iter()
        .filter(|node| node.live().is_some())
        .filter_map(|node| node.label().or(node.value()).map(str::to_owned))
        .collect();
    names.sort();
    names
}

/// Asserts that the bar's title and `line` are the only nodes of `tree`
/// with a live property: one line, and no live ancestor of it.
fn only_title_and(tree: &Tree, app: &App, line: &str) {
    let mut expected = vec![app.strings.label(info_view::VERSION_ID), line.to_owned()];
    expected.sort();
    assert_eq!(with_live(tree), expected, "{line}");
}

/// Every state, under every note and in both languages: its one line (the
/// message and its version), 지금 설치 drawn and enabled as the design's
/// table says, the releases row, and 지금 확인 disabled only while a
/// download or an install runs. No result line of the check stands beside
/// it.
#[test]
fn each_install_state_draws_its_line_button_and_rows() {
    for locale in [Locale::En, Locale::Ko] {
        for note in NOTES {
            for state in install_states() {
                let case = format!("{locale:?} {note:?} {state:?}");
                let (ctx, mut app, _) = version_under(locale, newer(), state, note);
                let tree = pass_of(&ctx, &mut app);
                let (_, install, releases) = install_table(state, note);
                one_line(&tree, &install_text(&app, state, note));
                for text in every_result_text(&app) {
                    assert!(lines_showing(&tree, &text).is_empty(), "{case}: {text}");
                }
                let drawn = install_button(&tree, &app).map(|node| !node.is_disabled());
                assert_eq!(drawn, install, "{case}");
                let name = app.strings.label("about-update-releases");
                assert_eq!(showing(&tree, &name).is_some(), releases, "{case}");
                let (_, check) = check_button(&tree, &app);
                assert_eq!(check.is_disabled(), busy_state(state), "{case}");
            }
        }
    }
}

/// A download's or an install's line stays while a check runs.
#[test]
fn the_busy_lines_win_over_a_check() {
    let version = newer_version();
    let note = UpdateNote::Automatic;
    for state in [
        InstallShown::Downloading(version),
        InstallShown::Installing(version),
    ] {
        let (ctx, mut app, _) = version_under(Locale::En, UpdateState::Checking, state, note);
        let tree = pass_of(&ctx, &mut app);
        one_line(&tree, &install_text(&app, state, note));
        let checking = app.strings.label("about-update-checking");
        assert!(lines_showing(&tree, &checking).is_empty(), "{state:?}");
    }
}

/// Under every other state a running check shows the checking line alone,
/// 지금 설치 (where drawn) disabled and the releases row as the state has
/// it; once the check ends, whatever it found, the state's line is back.
#[test]
fn the_checking_line_wins_under_every_state_but_the_busy_two_and_the_state_returns() {
    let note = UpdateNote::Pressed;
    let answers = [
        UpdateState::UpToDate,
        newer(),
        UpdateState::Failed(FailureKind::Connect),
    ];
    for state in install_states().into_iter().filter(|it| !busy_state(*it)) {
        for answer in &answers {
            let case = format!("{state:?} {answer:?}");
            let (ctx, mut app, script) = version_under(Locale::En, newer(), state, note);
            script.set(UpdateState::Checking);
            let tree = pass_of(&ctx, &mut app);
            let line = install_text(&app, state, note);
            one_line(&tree, &app.strings.label("about-update-checking"));
            assert!(lines_showing(&tree, &line).is_empty(), "{case}");
            let (_, install, releases) = install_table(state, note);
            let drawn = install_button(&tree, &app).map(|node| !node.is_disabled());
            assert_eq!(drawn, install.map(|_| false), "{case}");
            let name = app.strings.label("about-update-releases");
            assert_eq!(showing(&tree, &name).is_some(), releases, "{case}");
            script.finish(answer.clone());
            let tree = pass_of(&ctx, &mut app);
            one_line(&tree, &line);
            for text in every_result_text(&app) {
                assert!(lines_showing(&tree, &text).is_empty(), "{case}: {text}");
            }
        }
    }
}

/// A state's line stands under every look but `Checking`, as the one line;
/// under `Idle`, which shows no result, it has its node too.
#[test]
fn a_state_line_stands_under_every_other_look() {
    let note = UpdateNote::Pressed;
    let looks = [
        UpdateState::Idle,
        UpdateState::UpToDate,
        newer(),
        UpdateState::Failed(FailureKind::Tls),
    ];
    for state in install_states() {
        for look in &looks {
            let (ctx, mut app, _) = version_under(Locale::En, look.clone(), state, note);
            let tree = pass_of(&ctx, &mut app);
            let line = install_text(&app, state, note);
            one_line(&tree, &line);
            only_title_and(&tree, &app, &line);
        }
    }
}

/// 지금 확인 is disabled while a check runs and while a download or an
/// install runs; enabled under every other state.
#[test]
fn check_now_is_disabled_only_while_checking_downloading_or_installing() {
    let note = UpdateNote::Pressed;
    for state in install_states() {
        for look in [UpdateState::Idle, UpdateState::Checking, newer()] {
            let checking = look == UpdateState::Checking;
            let (ctx, mut app, _) = version_under(Locale::En, look.clone(), state, note);
            let tree = pass_of(&ctx, &mut app);
            let (_, check) = check_button(&tree, &app);
            let disabled = checking || busy_state(state);
            assert_eq!(check.is_disabled(), disabled, "{state:?} {look:?}");
        }
    }
}

/// Under a standing state a press of 지금 확인 asks once: with the switch
/// off it is the only check there is.
#[test]
fn a_press_on_check_under_a_standing_state_asks_once() {
    for state in install_states().into_iter().filter(|it| !busy_state(*it)) {
        let (ctx, mut app, script) = version_under(Locale::En, newer(), state, UpdateNote::Pressed);
        click_check(&ctx, &mut app);
        shown_twice(&ctx, |ui| app.both(ui));
        assert_eq!(script.triggers(), [Trigger::Press], "{state:?}");
    }
}

/// 지금 설치 drawn disabled (offered or ready while a check runs, or while
/// it installs) reports no press, by pointer or by keyboard, and keeps its
/// place and its focus.
#[test]
fn install_now_is_disabled_and_reports_no_press_while_checking_or_installing() {
    let version = newer_version();
    let cases = [
        (UpdateState::Checking, InstallShown::Offered(version)),
        (UpdateState::Checking, InstallShown::Ready(version)),
        (UpdateState::Checking, InstallShown::ReadyHeld(version)),
        (newer(), InstallShown::Installing(version)),
    ];
    for (look, state) in cases {
        let (ctx, mut app, script) =
            version_under(Locale::En, look.clone(), state, UpdateNote::Pressed);
        let node = install_button(&pass_of(&ctx, &mut app), &app).map(Node::is_disabled);
        assert_eq!(node, Some(true), "{state:?}");
        click_install(&ctx, &mut app);
        let name = install_name(&app);
        tab_to(&ctx, &mut app, &name);
        frame(&ctx, key(Key::Enter), |ui| app.both(ui));
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(focus_of(&tree), Some(name), "{state:?}");
        assert_eq!(app.install_presses, 0, "{state:?}");
        assert_eq!(script.asks(), 0, "{state:?}");
    }
}

/// A click on the enabled 지금 설치 counts one press, asks the update check
/// nothing and leaves the state as it was: nothing is begun yet.
#[test]
fn install_now_counts_one_press_and_begins_nothing() {
    let version = newer_version();
    for state in [
        InstallShown::Offered(version),
        InstallShown::Ready(version),
        InstallShown::ReadyHeld(version),
    ] {
        let (ctx, mut app, script) = version_under(Locale::En, newer(), state, UpdateNote::Pressed);
        click_install(&ctx, &mut app);
        shown_twice(&ctx, |ui| app.both(ui));
        assert_eq!(app.install_presses, 1, "{state:?}");
        assert_eq!(script.asks(), 0, "{state:?}");
        assert_eq!(app.install_shown, state, "{state:?}");
        assert_eq!(app.screen, Screen::Version, "{state:?}");
    }
}

/// 지금 설치 is described by the status line as it is shown, which 지금
/// 확인 is not: under `Ready` the ready line (지금 확인 keeps the
/// sentence); under `Offered` while a check runs, the checking line.
#[test]
fn the_install_buttons_description_is_the_status_line_as_shown() {
    let version = newer_version();
    let note = UpdateNote::Pressed;
    let ready = InstallShown::Ready(version);
    let (ctx, mut app, _) = version_under(Locale::En, newer(), ready, note);
    let tree = pass_of(&ctx, &mut app);
    let line = install_text(&app, ready, note);
    let install = install_button(&tree, &app).expect("지금 설치 drawn");
    assert_eq!(install.description(), Some(line.as_str()));
    let sentence = app.strings.label("about-update-sentence");
    let (_, check) = check_button(&tree, &app);
    assert_eq!(check.description(), Some(sentence.as_str()));
    let offered = InstallShown::Offered(version);
    let (ctx, mut app, _) = version_under(Locale::En, UpdateState::Checking, offered, note);
    let tree = pass_of(&ctx, &mut app);
    let checking = app.strings.label("about-update-checking");
    let install = install_button(&tree, &app).expect("지금 설치 drawn");
    assert_eq!(install.description(), Some(checking.as_str()));
}

/// The lines that say Garim installs or tries by itself are shown only
/// under the automatic note; the other two notes show the other line.
#[test]
fn the_automatic_messages_are_used_only_under_the_automatic_note() {
    let version = newer_version();
    let pairs = [
        (
            InstallShown::Ready(version),
            "about-install-ready-automatic",
            "about-install-ready",
        ),
        (
            InstallShown::Failed(InstallRetry::Again, version),
            "about-install-failed-again-automatic",
            "about-install-failed-again",
        ),
    ];
    for (state, automatic, other) in pairs {
        for note in NOTES {
            let (ctx, mut app, _) = version_under(Locale::Ko, newer(), state, note);
            let tree = pass_of(&ctx, &mut app);
            let (shown, hidden) = if note == UpdateNote::Automatic {
                (automatic, other)
            } else {
                (other, automatic)
            };
            let text = |id| app.strings.install_line(id, &version);
            one_line(&tree, &text(shown));
            assert!(lines_showing(&tree, &text(hidden)).is_empty(), "{note:?}");
        }
    }
}

/// Each of the sixteen lines names its version once, directly after ": ",
/// in English and Korean, so no particle follows the number.
#[test]
fn every_state_names_its_version_after_a_colon() {
    let version = newer_version();
    for locale in [Locale::En, Locale::Ko] {
        let strings = Strings::for_system(locale, System::Macos);
        for id in info_view::INSTALL_LINE_IDS {
            let text = strings.install_line(id, &version);
            assert_eq!(text.matches("0.2.0").count(), 1, "{locale:?} {id}: {text}");
            let after = text.contains(": 0.2.0.") || text.ends_with(": 0.2.0");
            assert!(after, "{locale:?} {id}: {text}");
        }
        for state in install_states() {
            let (id, _, _) = install_table(state, UpdateNote::Pressed);
            assert!(info_view::INSTALL_LINE_IDS.contains(&id), "{state:?}");
        }
    }
}

/// A change of state under one look removes the line's node and adds a
/// polite one.
#[test]
fn a_state_change_under_one_look_is_a_new_node() {
    let version = newer_version();
    let note = UpdateNote::Pressed;
    let first = InstallShown::Offered(version);
    let (ctx, mut app, _) = version_under(Locale::En, newer(), first, note);
    let mut ids = vec![one_line(&pass_of(&ctx, &mut app), &install_text(&app, first, note)).0];
    for state in [
        InstallShown::Downloading(version),
        InstallShown::Ready(version),
        InstallShown::Installing(version),
    ] {
        app.set_install_shown(state);
        let tree = pass_of(&ctx, &mut app);
        let line = install_text(&app, state, note);
        let (id, live) = one_line(&tree, &line);
        assert_eq!(live, Some(Live::Polite), "{state:?}");
        only_title_and(&tree, &app, &line);
        assert!(!ids.contains(&id), "{state:?}");
        ids.push(id);
    }
}

/// `Ready` again after `Installing` (a postponed install) is a new node,
/// announced, though the visit began under `Ready`.
#[test]
fn a_return_to_ready_after_installing_is_announced() {
    let version = newer_version();
    let note = UpdateNote::Automatic;
    let ready = InstallShown::Ready(version);
    let (ctx, mut app, _) = version_under(Locale::En, newer(), ready, note);
    let line = install_text(&app, ready, note);
    let (first, live) = one_line(&pass_of(&ctx, &mut app), &line);
    assert_eq!(live, Some(Live::Off));
    app.set_install_shown(InstallShown::Installing(version));
    pass_of(&ctx, &mut app);
    app.set_install_shown(ready);
    let (again, live) = one_line(&pass_of(&ctx, &mut app), &line);
    assert_eq!(live, Some(Live::Polite));
    assert_ne!(again, first);
}

/// A scheduled check under a state (no press in the visit) changes neither
/// the state's node nor its live setting: under `Downloading` the line
/// stays the same node throughout; under `Offered` the checking line comes
/// live-off and the state's node returns as it was, live-off.
#[test]
fn a_scheduled_check_under_a_state_never_changes_the_state_nodes_id_or_live_setting() {
    let version = newer_version();
    let note = UpdateNote::Automatic;
    for state in [
        InstallShown::Downloading(version),
        InstallShown::Offered(version),
    ] {
        let (ctx, mut app, script) = version_under(Locale::En, newer(), state, note);
        let line = install_text(&app, state, note);
        let first = one_line(&pass_of(&ctx, &mut app), &line);
        assert_eq!(first.1, Some(Live::Off), "{state:?}");
        script.set(UpdateState::Checking);
        let tree = pass_of(&ctx, &mut app);
        if busy_state(state) {
            assert_eq!(one_line(&tree, &line), first, "{state:?}: checking");
        } else {
            let checking = app.strings.label("about-update-checking");
            assert_eq!(one_line(&tree, &checking).1, Some(Live::Off), "{state:?}");
        }
        script.finish(newer());
        let tree = pass_of(&ctx, &mut app);
        assert_eq!(one_line(&tree, &line), first, "{state:?}: after");
        assert_eq!(script.asks(), 0, "{state:?}");
    }
}

/// A press of 지금 확인 under a standing state: the checking line and then
/// the state's line are new polite nodes, whether the check finds the same
/// version or fails.
#[test]
fn a_pressed_check_under_a_standing_state_ends_on_a_new_live_node() {
    let version = newer_version();
    let note = UpdateNote::Pressed;
    let state = InstallShown::Offered(version);
    for answer in [newer(), UpdateState::Failed(FailureKind::Timeout)] {
        let (ctx, mut app, script) = version_under(Locale::En, newer(), state, note);
        let line = install_text(&app, state, note);
        let (first, _) = one_line(&pass_of(&ctx, &mut app), &line);
        click_check(&ctx, &mut app);
        let tree = pass_of(&ctx, &mut app);
        let checking = app.strings.label("about-update-checking");
        assert_eq!(one_line(&tree, &checking).1, Some(Live::Polite));
        only_title_and(&tree, &app, &checking);
        script.finish(answer.clone());
        let tree = pass_of(&ctx, &mut app);
        let (id, live) = one_line(&tree, &line);
        assert_eq!(live, Some(Live::Polite), "{answer:?}");
        assert_ne!(id, first, "{answer:?}");
        only_title_and(&tree, &app, &line);
    }
}

/// A press of 지금 설치 that leaves the state as it was is answered: the
/// same line, a new polite node.
#[test]
fn a_press_of_install_that_changes_nothing_announces_the_line_again() {
    let state = InstallShown::ReadyHeld(newer_version());
    let note = UpdateNote::Pressed;
    let (ctx, mut app, _) = version_under(Locale::En, newer(), state, note);
    let line = install_text(&app, state, note);
    let (first, _) = one_line(&pass_of(&ctx, &mut app), &line);
    click_install(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    let (id, live) = one_line(&tree, &line);
    assert_eq!(live, Some(Live::Polite));
    assert_ne!(id, first);
}

/// A state the visit returns to is part of the page: live-off, though it
/// came during the earlier visit.
#[test]
fn leaving_and_returning_under_the_same_state_is_not_live() {
    let version = newer_version();
    let note = UpdateNote::Pressed;
    let (ctx, mut app, _) =
        version_under(Locale::En, newer(), InstallShown::Offered(version), note);
    let state = InstallShown::Downloading(version);
    app.set_install_shown(state);
    let line = install_text(&app, state, note);
    assert_eq!(
        one_line(&pass_of(&ctx, &mut app), &line).1,
        Some(Live::Polite)
    );
    app.go_back(&ctx, false);
    pass_of(&ctx, &mut app);
    app.set_screen(&ctx, Screen::Version);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(one_line(&tree, &line).1, Some(Live::Off));
    assert_eq!(polite(&tree), [app.strings.label(info_view::VERSION_ID)]);
}

/// Hiding the window ends 버전's visit for the install's line as leaving
/// the screen does: a state that came during the visit is, once the window
/// is shown again on 버전, part of the page and live-off.
#[test]
fn hiding_the_window_ends_the_install_keys_visit() {
    let version = newer_version();
    let note = UpdateNote::Pressed;
    let (ctx, mut app, _) =
        version_under(Locale::En, newer(), InstallShown::Offered(version), note);
    let state = InstallShown::Downloading(version);
    app.set_install_shown(state);
    let line = install_text(&app, state, note);
    assert_eq!(
        one_line(&pass_of(&ctx, &mut app), &line).1,
        Some(Live::Polite)
    );
    app.hide(&ctx);
    app.show_window(&ctx);
    let tree = pass_of(&ctx, &mut app);
    assert_eq!(app.screen, Screen::Version);
    assert_eq!(one_line(&tree, &line).1, Some(Live::Off));
}

/// A visit that began with no state and an idle look: a newer version and
/// its offer arriving in one pass are one node, polite.
#[test]
fn a_state_set_during_a_visit_that_began_with_none_is_live() {
    let note = UpdateNote::Pressed;
    let (ctx, mut app, script) =
        version_under(Locale::En, UpdateState::Idle, InstallShown::Nothing, note);
    let state = InstallShown::Offered(newer_version());
    script.finish(newer());
    app.set_install_shown(state);
    let tree = pass_of(&ctx, &mut app);
    let line = install_text(&app, state, note);
    assert_eq!(one_line(&tree, &line).1, Some(Live::Polite));
    only_title_and(&tree, &app, &line);
}

/// With no press of 지금 확인 in the visit, a scheduled check under a
/// standing state is announced neither at its start nor at its end: entered
/// while it runs, or begun during the visit. Its checking line is
/// live-off.
#[test]
fn a_scheduled_check_under_a_standing_state_is_silent_at_both_ends() {
    let state = InstallShown::Offered(newer_version());
    let note = UpdateNote::Automatic;
    let checking = |app: &App| app.strings.label("about-update-checking");
    for entered_checking in [true, false] {
        let look = if entered_checking {
            UpdateState::Checking
        } else {
            newer()
        };
        let (ctx, mut app, script) = version_under(Locale::En, look, state, note);
        let title = app.strings.label(info_view::VERSION_ID);
        let mut trees = vec![pass_of(&ctx, &mut app)];
        if !entered_checking {
            script.set(UpdateState::Checking);
            trees.push(pass_of(&ctx, &mut app));
        }
        let during = trees.last().expect("a pass");
        assert_eq!(one_line(during, &checking(&app)).1, Some(Live::Off));
        script.finish(newer());
        trees.push(pass_of(&ctx, &mut app));
        for tree in &trees {
            assert_eq!(
                polite(tree),
                std::slice::from_ref(&title),
                "{entered_checking}"
            );
        }
    }
}

/// The stated limit: once 지금 확인 was pressed in the visit, a later
/// scheduled check under a standing state is announced at both ends, as one
/// with no state is.
#[test]
fn after_a_press_in_the_visit_a_later_scheduled_check_is_announced() {
    let state = InstallShown::Offered(newer_version());
    let note = UpdateNote::Automatic;
    let (ctx, mut app, script) = version_under(Locale::En, newer(), state, note);
    click_check(&ctx, &mut app);
    script.finish(newer());
    pass_of(&ctx, &mut app);
    script.set(UpdateState::Checking);
    let tree = pass_of(&ctx, &mut app);
    let checking = app.strings.label("about-update-checking");
    assert_eq!(one_line(&tree, &checking).1, Some(Live::Polite));
    script.finish(newer());
    let tree = pass_of(&ctx, &mut app);
    let line = install_text(&app, state, note);
    assert_eq!(one_line(&tree, &line).1, Some(Live::Polite));
    assert_eq!(script.triggers(), [Trigger::Press]);
}

/// The keyboard's focus on 지금 설치 moves to 지금 확인 when the state no
/// longer has the button, even while 지금 확인 is disabled.
#[test]
fn focus_on_install_moves_to_check_when_the_button_goes() {
    let version = newer_version();
    let note = UpdateNote::Pressed;
    let (ctx, mut app, _) =
        version_under(Locale::En, newer(), InstallShown::Offered(version), note);
    let name = install_name(&app);
    tab_to(&ctx, &mut app, &name);
    app.set_install_shown(InstallShown::Downloading(version));
    pass_of(&ctx, &mut app);
    let tree = pass_of(&ctx, &mut app);
    assert!(install_button(&tree, &app).is_none());
    assert_eq!(focus_of(&tree), Some(check_name(&app)));
}

/// Every state fits the window's width in English, Korean and the pseudo
/// locale, under every note: no node reaches past the window's edge.
#[test]
fn every_install_state_fits_in_every_language() {
    let width = tokens::size::WINDOW_WIDTH + 0.5;
    for locale in [Locale::En, Locale::Ko, Locale::Pseudo] {
        for note in NOTES {
            for state in install_states() {
                let (ctx, mut app, _) = version_under(locale, newer(), state, note);
                let tree = pass_of(&ctx, &mut app);
                for node in &tree.nodes {
                    let rect = bounds(node);
                    let name = node.label();
                    let case = format!("{locale:?} {note:?} {state:?} {name:?} {rect:?}");
                    assert!(rect.right() <= width, "{case}");
                }
            }
        }
    }
}

/// At the window's minimum size, in the pseudo locale, with the warning
/// strip, under every note and every state (a newer version found): after
/// Tab to 지금 확인 every line of the update block (the row, the sentence,
/// the line under it where drawn, the state's line, 지금 설치 where drawn,
/// the releases row where it stands) is painted wholly inside the scroll
/// area's visible rect, under the strip.
#[test]
fn at_the_minimum_window_size_every_install_state_is_in_view_with_the_button() {
    for system in SYSTEMS {
        let strings = Strings::for_system(Locale::Pseudo, system);
        for note in NOTES {
            for state in install_states() {
                let shown = ResultShown {
                    look: UpdateLook::Newer {
                        version: newer_version(),
                        released: "2026-12-31".to_owned(),
                    },
                    presses: 1,
                    finished: 1,
                    live: false,
                    note,
                    install: state,
                    install_presses: 0,
                    install_changes: 1,
                    install_live: false,
                };
                let (tree, strip) = shown_at_the_minimum(system, &strings, &shown);
                for text in install_block_lines(&strings, &shown) {
                    let (rect, clip) = painted_at(&tree, &text).unwrap_or_else(|| {
                        panic!("{system:?} {note:?} {state:?}: {text} not painted")
                    });
                    let case = format!(
                        "{system:?} {note:?} {state:?} {text}: {rect:?} in {clip:?}, strip {strip}"
                    );
                    assert!(clip.top() >= strip - 0.5, "{case}");
                    assert!(rect.top() >= clip.top() - 0.5, "{case}");
                    assert!(rect.bottom() <= clip.bottom() + 0.5, "{case}");
                }
            }
        }
    }
}

/// The texts painted on the update block's lines for `shown`, which holds
/// an install state.
fn install_block_lines(strings: &Strings, shown: &ResultShown) -> Vec<String> {
    let sentence = match shown.note {
        UpdateNote::Automatic => "about-update-sentence-automatic",
        UpdateNote::Pressed | UpdateNote::NotByItself => "about-update-sentence",
    };
    let (id, install, releases) = install_table(shown.install, shown.note);
    let mut lines = vec![
        strings.label(info_view::VERSION_ID),
        strings.label("about-update-check"),
        env!("CARGO_PKG_VERSION").to_owned(),
        strings.label(sentence),
        strings.install_line(id, &newer_version()),
    ];
    if shown.note == UpdateNote::NotByItself {
        lines.push(strings.label("about-update-not-automatic"));
    }
    if install.is_some() {
        lines.push(strings.label("about-install-now"));
    }
    if releases {
        lines.push(strings.label("about-update-releases"));
        lines.push(info_view::RELEASES_SHOWN.to_owned());
    }
    lines
}

// The user's own picture: the panel, the read on its thread, the landing
// under the one lock, 지우기, and the row's note. No test opens the real
// panel or reads a user's file: the panel is a recorder, the reader a
// script or the product's on temporary files.

/// Each `done` the recorded panel was handed, to answer when a test says.
type Panels = Rc<RefCell<Vec<PickDone>>>;

/// Gives `app` a panel that records each ask and answers nothing by
/// itself; what it records. The parent is always `None` in tests.
fn panels_on(app: &mut App) -> Panels {
    let panels = Panels::default();
    let sink = Rc::clone(&panels);
    app.pick_picture = Box::new(move |parent, _, _, done| {
        assert!(parent.is_none());
        sink.borrow_mut().push(done);
    });
    panels
}

/// Runs a thread's job on the calling thread, so a read's log lines are
/// the test's own and its result is there at once.
fn inline(job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    job();
    Ok(())
}

/// The reading threads [`joinable`] started, for [`join_readers`].
static READERS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

/// Starts a job on a thread of its own that [`join_readers`] waits for.
fn joinable(job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    let handle = std::thread::Builder::new().spawn(job)?;
    READERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(handle);
    Ok(())
}

/// Waits for every thread [`joinable`] started; whether one panicked.
fn join_readers() -> bool {
    let handles = std::mem::take(&mut *READERS.lock().unwrap_or_else(PoisonError::into_inner));
    let mut panicked = false;
    for handle in handles {
        panicked |= handle.join().is_err();
    }
    panicked
}

/// An opaque square of side 2, and its picture: a picture that draws.
fn own_square() -> own_cover::Square {
    own_cover::Square::new(2, vec![255; 16]).expect("a square")
}

fn own_picture() -> artwork::OwnPicture {
    artwork::OwnPicture::new(&own_square()).expect("a picture that draws")
}

/// The pick the slot holds, if any.
fn held_pick(app: &App) -> Option<OwnPick> {
    app.own.tile().map(|(pick, _, _)| pick)
}

/// A scripted reader: each call counts and returns what `answer` says
/// for that call's number (1 for the first).
fn own_reader(
    app: &mut App,
    answer: impl Fn(u64) -> Result<(), own_cover::Refused> + Send + Sync + 'static,
) -> Arc<AtomicU64> {
    let reads = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&reads);
    app.read_own = Arc::new(move |_| {
        let number = counted.fetch_add(1, Ordering::SeqCst) + 1;
        answer(number).map(|()| (own_square(), own_picture()))
    });
    reads
}

/// A reader that, for a picked file named as one of `names`, waits for
/// that name's gate (opened by the test in any order) and then returns a
/// picture; any other file is a picture at once. Gated by name, not by
/// the order of the calls, which the reading threads race for.
fn gated(app: &mut App, names: &[&'static str]) -> Vec<std::sync::mpsc::Sender<()>> {
    let (senders, receivers): (Vec<_>, Vec<_>) = names
        .iter()
        .map(|_| std::sync::mpsc::channel::<()>())
        .unzip();
    let names = names.to_vec();
    let receivers = Mutex::new(receivers.into_iter().map(Some).collect::<Vec<_>>());
    app.read_own = Arc::new(move |path| {
        let name = path.file_name().and_then(|name| name.to_str());
        let at = names.iter().position(|gated| Some(*gated) == name);
        let gate = at.and_then(|at| receivers.lock().ok()?.get_mut(at)?.take());
        if let Some(gate) = gate {
            let _ = gate.recv_timeout(GUARD);
        }
        Ok((own_square(), own_picture()))
    });
    senders
}

/// An app under 이모지 saving into a scratch directory, with a recorded
/// panel, threads run inline and a reader that returns a picture.
struct OwnRig {
    app: App,
    ctx: egui::Context,
    panels: Panels,
    told: Rc<RefCell<Vec<pipeline::Settings>>>,
    reads: Arc<AtomicU64>,
    scratch: Scratch,
}

fn own_rig() -> OwnRig {
    let scratch = Scratch::new("own");
    let mut app = saving(styled(CoverStyle::Emoji), Some(scratch.file()));
    app.spawn = inline;
    let panels = panels_on(&mut app);
    let reads = own_reader(&mut app, |_| Ok(()));
    let told = told_settings(&mut app);
    OwnRig {
        app,
        ctx: themed(),
        panels,
        told,
        reads,
        scratch,
    }
}

impl OwnRig {
    /// One drawn pass with `events`, then the panel asked at its end, as
    /// eframe's `ui` does; its tree.
    fn pass_with(&mut self, events: Vec<Event>) -> Tree {
        let tree = frame(&self.ctx, events, |ui| self.app.both(ui));
        self.app.ask_panel(None);
        tree
    }

    /// Clicks the link named by the message `id`, then the pass's end.
    fn click_link(&mut self, id: &str) {
        press(&self.ctx, &mut self.app, id);
        self.app.ask_panel(None);
    }

    /// The oldest open panel answers `path`, and the app takes what
    /// arrived.
    fn answer(&mut self, path: Option<std::path::PathBuf>) {
        let done = self.panels.borrow_mut().remove(0);
        done(path);
        self.app.drain_own(Instant::now());
    }

    /// The add link pressed and its panel answered with `path`.
    fn pick(&mut self, path: &str) {
        self.app.panel_wanted = true;
        self.app.ask_panel(None);
        self.answer(Some(self.scratch.0.join(path)));
    }

    fn copy(&self) -> std::path::PathBuf {
        self.scratch.0.join("own-cover.png")
    }

    fn note(&self) -> Option<OwnNote> {
        self.app.own_note()
    }
}

#[test]
fn a_pick_request_asks_the_panel_once_at_the_end_of_the_pass() {
    let mut rig = own_rig();
    rig.pass_with(Vec::new());
    press(&rig.ctx, &mut rig.app, "controls-own-add");
    assert_eq!(rig.panels.borrow().len(), 0, "not inside the pass");
    rig.app.ask_panel(None);
    assert_eq!(rig.panels.borrow().len(), 1);
    rig.app.ask_panel(None);
    rig.pass_with(Vec::new());
    assert_eq!(rig.panels.borrow().len(), 1, "once");
}

#[test]
fn the_panel_is_given_the_filter_name_of_the_strings_shown_when_it_is_asked() {
    let mut rig = own_rig();
    let names = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&names);
    rig.app.pick_picture = Box::new(move |_, filter, _, done| {
        sink.borrow_mut().push(filter.to_owned());
        done(None);
    });
    let ask = |rig: &mut OwnRig| {
        rig.app.panel_wanted = true;
        rig.app.ask_panel(None);
        rig.app.drain_own(Instant::now());
    };
    ask(&mut rig);
    rig.app.strings = Strings::for_system(Locale::Ko, System::Macos);
    ask(&mut rig);
    let korean = rig.app.strings.label(OWN_FILTER_ID);
    let english = Strings::for_system(Locale::En, System::Macos).label(OWN_FILTER_ID);
    assert_ne!(korean, english, "premise: the two names differ");
    assert_eq!(*names.borrow(), [english, korean]);
}

#[test]
fn a_second_press_while_the_panel_is_open_asks_nothing() {
    let mut rig = own_rig();
    rig.pass_with(Vec::new());
    rig.click_link("controls-own-add");
    rig.click_link("controls-own-add");
    assert_eq!(rig.panels.borrow().len(), 1);
    rig.answer(None);
    rig.click_link("controls-own-add");
    assert_eq!(
        rig.panels.borrow().len(),
        1,
        "a closed panel may be asked again"
    );
}

#[test]
fn a_cancelled_panel_spawns_nothing_and_calls_no_reader() {
    let mut rig = own_rig();
    rig.app.spawn = |_| panic!("nothing is started for a cancel");
    rig.app.panel_wanted = true;
    rig.app.ask_panel(None);
    rig.answer(None);
    assert!(!rig.app.panel_open);
    assert_eq!(rig.reads.load(Ordering::SeqCst), 0);
    assert!(rig.told.borrow().is_empty());
    assert!(!rig.copy().exists());
    assert_eq!(held_pick(&rig.app), None);
}

#[test]
fn a_good_pick_installs_then_stores_own_then_sends_settings() {
    let mut rig = own_rig();
    // Told from inside the send: the slot already holds the pick.
    let slot = rig.app.own.clone();
    let list = Rc::clone(&rig.told);
    rig.app.told_settings = Some(Box::new(move |sent| {
        let held = slot.current().map(|(pick, _)| pick);
        assert!(held.is_some(), "sent before the install");
        assert_eq!(
            sent.render.emoji,
            EmojiChoice::Own(held.unwrap_or(OwnPick::STORED))
        );
        list.borrow_mut().push(sent);
    }));
    rig.pick("picked.png");
    assert!(held_pick(&rig.app).is_some());
    assert_eq!(rig.app.saved.user.emoji, EmojiChoice::Own(OwnPick::STORED));
    assert_eq!(rig.told.borrow().len(), 1);
    assert!(rig.copy().is_file());
    assert_eq!(rig.note(), None);
}

#[test]
fn a_second_pick_while_own_is_chosen_sends_settings_again() {
    let mut rig = own_rig();
    rig.pick("first.png");
    let first = held_pick(&rig.app);
    rig.pick("second.png");
    let second = held_pick(&rig.app);
    assert_ne!(first, second);
    let told = rig.told.borrow();
    assert_eq!(told.len(), 2);
    let second = second.unwrap_or(OwnPick::STORED);
    assert_eq!(told[1].render.emoji, EmojiChoice::Own(second));
}

#[test]
fn pipeline_settings_carry_the_slots_pick() {
    let mut rig = own_rig();
    rig.app.saved.user.emoji = EmojiChoice::Own(OwnPick::STORED);
    let pick = rig.app.own.install(own_picture());
    assert_eq!(
        rig.app.pipeline_settings().render.emoji,
        EmojiChoice::Own(pick)
    );
}

#[test]
fn pipeline_settings_with_an_empty_slot_carry_the_stored_pick() {
    let mut rig = own_rig();
    rig.app.saved.user.emoji = EmojiChoice::Own(OwnPick::STORED);
    assert_eq!(
        rig.app.pipeline_settings().render.emoji,
        EmojiChoice::Own(OwnPick::STORED)
    );
}

/// Every refusal of the reader: nothing written, installed or chosen,
/// the note set, and no line of the window's own beside the reader's.
#[test]
fn a_refusal_from_the_reader_is_warned_once() {
    use own_cover::Refused;
    let kinds = [
        Refused::Unreadable,
        Refused::TooLarge,
        Refused::TooWide,
        Refused::NotAPicture,
        Refused::Empty,
    ];
    for kind in kinds {
        let mut rig = own_rig();
        own_reader(&mut rig.app, move |_| {
            tracing::warn!(?kind, "the reader's own line");
            Err(kind)
        });
        let ((), warnings) = crate::test_log::warnings_during(|| rig.pick("refused.png"));
        assert_eq!(warnings.len(), 1, "{kind:?}: {warnings:?}");
        assert!(!rig.copy().exists(), "{kind:?}");
        assert_eq!(held_pick(&rig.app), None, "{kind:?}");
        assert_eq!(rig.app.saved.user.emoji, UserSettings::default().emoji);
        assert!(rig.told.borrow().is_empty(), "{kind:?}");
        let refused = OwnNote::Refused(OwnFailure::Refused(kind));
        assert_eq!(rig.note(), Some(refused), "{kind:?}");
    }
}

#[test]
fn a_refusal_of_the_windows_own_is_warned_once() {
    // A directory picked: the product's reader refuses it unopened.
    let mut rig = own_rig();
    rig.app.read_own = Arc::new(own::read_own);
    let ((), warnings) = crate::test_log::warnings_during(|| rig.pick(""));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("NotAPicture"), "{warnings:?}");
    let refused = OwnNote::Refused(OwnFailure::Refused(own_cover::Refused::NotAPicture));
    assert_eq!(rig.note(), Some(refused));
    // A save that fails: a file stands where the settings' directory is.
    let mut rig = own_rig();
    let blocked = rig.scratch.0.join("a-file");
    fs::write(&blocked, b"").expect("a file");
    rig.app.saved.path = Some(blocked.join("settings.toml"));
    let ((), warnings) = crate::test_log::warnings_during(|| rig.pick("picked.png"));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("could not be kept"), "{warnings:?}");
    assert_eq!(rig.note(), Some(OwnNote::Refused(OwnFailure::NotKept)));
    assert_eq!(held_pick(&rig.app), None);
    assert!(rig.told.borrow().is_empty());
}

/// What `run` logs on this thread at every level, TRACE included, as
/// `tracing_subscriber::fmt` lines without colour and without a time, so
/// that no assertion on the text can depend on the clock. A subscriber of
/// its own for this thread, since `test_log`'s shared one keeps INFO and
/// above.
fn traced(run: impl FnOnce()) -> String {
    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);
    impl io::Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            kept.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, run);
    let kept = lines.0.lock().unwrap_or_else(PoisonError::into_inner);
    String::from_utf8_lossy(&kept).into_owned()
}

#[test]
fn a_traced_line_carries_no_time() {
    let text = traced(|| tracing::info!("a line"));
    let line = text.lines().next().expect(&text);
    assert_eq!(line.split_whitespace().next(), Some("INFO"), "{text}");
}

#[test]
fn no_log_line_holds_the_picked_path() {
    let mut rig = own_rig();
    rig.app.read_own = Arc::new(own::read_own);
    let pictures = rig.scratch.0.join("secret-holiday");
    own_cover::save(&pictures, &own_square()).expect("a picture file");
    fs::rename(
        pictures.join("own-cover.png"),
        pictures.join("secret-holiday.png"),
    )
    .expect("named");
    let text = traced(|| {
        tracing::trace!("the lowest level reaches the capture");
        rig.pick("secret-holiday/secret-holiday.png");
        rig.pick("secret-holiday/missing-holiday.png");
        rig.pick("secret-holiday");
    });
    assert!(text.contains("lowest level"), "TRACE is captured: {text}");
    assert!(held_pick(&rig.app).is_some(), "the good pick landed");
    assert!(text.contains(" WARN "), "the refusals were logged: {text}");
    assert!(!text.contains("holiday"), "{text}");
    let scratch = rig.scratch.0.to_string_lossy().into_owned();
    assert!(!text.contains(&scratch), "{text}");
}

#[test]
fn with_no_settings_directory_a_pick_is_refused_and_nothing_installed() {
    let mut rig = own_rig();
    rig.app.saved.path = None;
    rig.pick("picked.png");
    assert_eq!(rig.note(), Some(OwnNote::Refused(OwnFailure::NotKept)));
    assert_eq!(held_pick(&rig.app), None);
    assert_eq!(rig.app.saved.user.emoji, UserSettings::default().emoji);
}

#[test]
fn a_newer_pick_supersedes_an_older_one_still_reading() {
    let mut rig = own_rig();
    rig.app.spawn = joinable;
    let gates = gated(&mut rig.app, &["older.png", "newer.png"]);
    rig.pick("older.png");
    rig.pick("newer.png");
    // The older read ends first: it lands nothing, and sends nothing.
    let _ = gates[0].send(());
    let _ = gates[1].send(());
    assert!(!join_readers());
    rig.app.drain_own(Instant::now());
    assert_eq!(rig.told.borrow().len(), 1, "one landing");
    let held = held_pick(&rig.app);
    assert!(held.is_some());
    let sent = rig.told.borrow()[0].render.emoji;
    assert_eq!(sent, EmojiChoice::Own(held.unwrap_or(OwnPick::STORED)));
}

#[test]
fn a_newer_pick_that_lands_first_leaves_the_older_nothing() {
    let mut rig = own_rig();
    rig.app.spawn = joinable;
    let gates = gated(&mut rig.app, &["older.png"]);
    let woken = wakes_on(&mut rig.app);
    rig.pick("older.png");
    rig.pick("newer.png");
    // Only the newer one's thread can end while the older one waits.
    let newer_landed = until_landed(&mut rig, &woken);
    assert_eq!(rig.told.borrow().len(), 1);
    assert!(newer_landed.is_some());
    let _ = gates[0].send(());
    assert!(!join_readers());
    rig.app.drain_own(Instant::now());
    assert_eq!(
        held_pick(&rig.app),
        newer_landed,
        "the older installed nothing"
    );
    assert_eq!(rig.told.borrow().len(), 1);
}

#[test]
fn a_landed_pick_superseded_by_a_refused_newer_pick_is_still_sent() {
    let mut rig = own_rig();
    rig.app.saved.user.emoji = EmojiChoice::Own(OwnPick::STORED);
    rig.app.spawn = joinable;
    let (open, gate) = std::sync::mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    rig.app.read_own = Arc::new(move |path| {
        if path.ends_with("b.png") {
            return Err(own_cover::Refused::TooLarge);
        }
        let _ = gate.lock().map(|gate| gate.recv_timeout(GUARD));
        Ok((own_square(), own_picture()))
    });
    rig.pick("a.png");
    let _ = open.send(());
    assert!(!join_readers());
    // a.png has landed (saved and installed); its result waits untaken
    // while b.png's answer arrives and supersedes it, then is refused.
    rig.pick("b.png");
    assert!(!join_readers());
    rig.app.drain_own(Instant::now());
    let held = held_pick(&rig.app);
    assert!(held.is_some(), "a.png is held");
    let last = rig.told.borrow().last().map(|sent| sent.render.emoji);
    assert_eq!(last, held.map(EmojiChoice::Own), "the pipeline has a.png");
}

/// Gives `app` a wake that the test can wait on; set before the picks, so
/// the reading threads carry it.
fn wakes_on(app: &mut App) -> std::sync::mpsc::Receiver<()> {
    let (wake, woken) = std::sync::mpsc::channel();
    let wake = Mutex::new(wake);
    app.pick_wake = Arc::new(move || {
        let _ = wake.lock().map(|wake| wake.send(()));
    });
    woken
}

/// Takes the app's results on each wake until one landed and was taken;
/// the pick held then. Each wait is bounded by [`GUARD`].
fn until_landed(rig: &mut OwnRig, woken: &std::sync::mpsc::Receiver<()>) -> Option<OwnPick> {
    rig.app.drain_own(Instant::now());
    while rig.told.borrow().is_empty() && woken.recv_timeout(GUARD).is_ok() {
        rig.app.drain_own(Instant::now());
    }
    held_pick(&rig.app)
}

#[test]
fn a_reader_that_never_returns_does_not_stop_later_picks() {
    let mut rig = own_rig();
    rig.app.spawn = joinable;
    let gates = gated(&mut rig.app, &["stalled.png"]);
    let woken = wakes_on(&mut rig.app);
    rig.pick("stalled.png");
    rig.pick("later.png");
    assert!(until_landed(&mut rig, &woken).is_some());
    assert_eq!(rig.app.saved.user.emoji, EmojiChoice::Own(OwnPick::STORED));
    // Let the stalled thread go, so the test leaves nothing behind.
    drop(gates);
    assert!(!join_readers());
}

#[test]
fn the_read_runs_only_through_the_spawn_seam() {
    let mut rig = own_rig();
    rig.app.spawn = |_| Err(io::Error::other("no thread"));
    rig.pick("picked.png");
    assert_eq!(rig.reads.load(Ordering::SeqCst), 0);
    assert_eq!(held_pick(&rig.app), None);
}

#[test]
fn a_reading_thread_that_cannot_start_is_refused_as_unreadable() {
    let mut rig = own_rig();
    rig.app.spawn = |_| Err(io::Error::other("no thread"));
    let ((), warnings) = crate::test_log::warnings_during(|| rig.pick("picked.png"));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let refused = OwnNote::Refused(OwnFailure::Refused(own_cover::Refused::Unreadable));
    assert_eq!(rig.note(), Some(refused));
}

#[test]
fn a_panic_in_the_reading_thread_is_unreadable_and_leaves_the_app_usable() {
    let mut rig = own_rig();
    rig.app.spawn = joinable;
    own_reader(&mut rig.app, |number| {
        assert_ne!(number, 1, "the first read fails");
        Ok(())
    });
    rig.pick("first.png");
    assert!(join_readers(), "the thread panicked");
    rig.app.drain_own(Instant::now());
    let refused = OwnNote::Refused(OwnFailure::Refused(own_cover::Refused::Unreadable));
    assert_eq!(rig.note(), Some(refused));
    rig.pick("second.png");
    assert!(!join_readers());
    rig.app.drain_own(Instant::now());
    assert!(held_pick(&rig.app).is_some());
    assert_eq!(rig.note(), None);
}

#[test]
fn a_panel_waiter_that_cannot_start_clears_the_open_panel() {
    let mut rig = own_rig();
    // What `platform::pick_picture` does when its waiting thread cannot
    // start: `done` answers "nothing chosen" at once.
    rig.app.pick_picture = Box::new(|_, _, _, done| done(None));
    rig.pass_with(Vec::new());
    rig.click_link("controls-own-add");
    rig.app.drain_own(Instant::now());
    assert!(!rig.app.panel_open);
    let panels = panels_on(&mut rig.app);
    rig.click_link("controls-own-add");
    assert_eq!(panels.borrow().len(), 1, "a press asks again");
}

#[test]
fn a_remove_before_the_read_lands_wins_and_nothing_is_saved_or_installed() {
    let mut rig = own_rig();
    rig.app.spawn = joinable;
    let gates = gated(&mut rig.app, &["picked.png"]);
    rig.pick("picked.png");
    rig.app.remove_own(&rig.ctx, false, Instant::now());
    let _ = gates[0].send(());
    assert!(!join_readers());
    rig.app.drain_own(Instant::now());
    assert_eq!(held_pick(&rig.app), None);
    assert!(!rig.copy().exists());
    assert_eq!(rig.app.saved.user.emoji, EmojiChoice::Grinning);
}

#[test]
fn a_remove_after_the_read_landed_leaves_no_file_and_an_empty_slot() {
    let mut rig = own_rig();
    rig.app.spawn = joinable;
    rig.pick("picked.png");
    assert!(!join_readers());
    assert!(rig.copy().is_file(), "landed before the remove");
    rig.app.remove_own(&rig.ctx, false, Instant::now());
    rig.app.drain_own(Instant::now());
    assert_eq!(held_pick(&rig.app), None);
    assert!(!rig.copy().exists());
    assert_eq!(rig.app.saved.user.emoji, EmojiChoice::Grinning);
}

/// `app`'s choice of the bundled tile `emoji`, as the controls report it.
fn choose_tile(app: &mut App, emoji: EmojiChoice) {
    let next = UserSettings {
        emoji,
        ..app.saved.user
    };
    let output = ControlsOutput {
        chosen: Some(next),
        ..ControlsOutput::default()
    };
    app.apply_controls(output, Instant::now());
}

#[test]
fn a_tile_chosen_before_the_read_lands_supersedes_it() {
    let mut rig = own_rig();
    rig.app.spawn = joinable;
    let gates = gated(&mut rig.app, &["picked.png"]);
    rig.pick("picked.png");
    choose_tile(&mut rig.app, EmojiChoice::Joy);
    let _ = gates[0].send(());
    assert!(!join_readers());
    rig.app.drain_own(Instant::now());
    assert_eq!(held_pick(&rig.app), None);
    assert!(!rig.copy().exists());
    assert_eq!(rig.app.saved.user.emoji, EmojiChoice::Joy);
}

#[test]
fn a_tile_chosen_after_it_landed_keeps_the_new_picture_unchosen() {
    let mut rig = own_rig();
    rig.app.spawn = joinable;
    rig.pick("picked.png");
    assert!(!join_readers());
    choose_tile(&mut rig.app, EmojiChoice::Joy);
    rig.app.drain_own(Instant::now());
    assert!(held_pick(&rig.app).is_some());
    assert!(rig.copy().is_file());
    assert_eq!(rig.app.saved.user.emoji, EmojiChoice::Joy);
}

#[test]
fn a_style_change_during_a_read_does_not_drop_the_pick() {
    let mut rig = own_rig();
    rig.app.spawn = joinable;
    let gates = gated(&mut rig.app, &["picked.png"]);
    rig.pick("picked.png");
    let next = styled(CoverStyle::Mosaic);
    let output = ControlsOutput {
        chosen: Some(next),
        ..ControlsOutput::default()
    };
    rig.app.apply_controls(output, Instant::now());
    let _ = gates[0].send(());
    assert!(!join_readers());
    rig.app.drain_own(Instant::now());
    assert!(held_pick(&rig.app).is_some());
    assert_eq!(rig.app.saved.user.emoji, EmojiChoice::Own(OwnPick::STORED));
    assert_eq!(rig.app.saved.user.style, CoverStyle::Mosaic);
}

#[test]
fn remove_puts_the_first_emoji_deletes_the_copy_clears_the_slot_and_sends_settings() {
    let mut rig = own_rig();
    rig.pick("picked.png");
    rig.pass_with(Vec::new());
    rig.click_link("controls-own-remove-name");
    assert_eq!(rig.app.saved.user.emoji, EmojiChoice::Grinning);
    assert!(!rig.copy().exists());
    assert_eq!(held_pick(&rig.app), None);
    let last = rig.told.borrow().last().map(|sent| sent.render.emoji);
    assert_eq!(last, Some(EmojiChoice::Grinning));
    assert_eq!(rig.note(), None);
}

#[test]
fn remove_with_a_bundled_choice_keeps_the_choice() {
    let mut rig = own_rig();
    rig.pick("picked.png");
    choose_tile(&mut rig.app, EmojiChoice::Joy);
    let told = rig.told.borrow().len();
    rig.app.remove_own(&rig.ctx, false, Instant::now());
    assert_eq!(rig.app.saved.user.emoji, EmojiChoice::Joy);
    assert!(!rig.copy().exists());
    assert_eq!(held_pick(&rig.app), None);
    assert_eq!(rig.told.borrow().len(), told + 1, "the settings are sent");
}

#[test]
fn a_failed_remove_is_warned_and_said() {
    let mut rig = own_rig();
    rig.pick("picked.png");
    // A directory with something in it where the copy is: it cannot be
    // removed as a file.
    fs::remove_file(rig.copy()).expect("the copy goes");
    fs::create_dir_all(rig.copy().join("inside")).expect("a directory");
    let ((), warnings) = crate::test_log::warnings_during(|| {
        rig.app.remove_own(&rig.ctx, false, Instant::now());
    });
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("could not be removed"), "{warnings:?}");
    assert_eq!(rig.note(), Some(OwnNote::NotRemoved));
    assert_eq!(
        held_pick(&rig.app),
        None,
        "the slot is cleared all the same"
    );
    assert_eq!(rig.app.saved.user.emoji, EmojiChoice::Grinning);
}

#[test]
fn nothing_is_asked_of_the_panel_under_the_quit_refusal() {
    let mut rig = own_rig();
    let add = rig.app.strings.label("controls-own-add");
    tab_to(&rig.ctx, &mut rig.app, &add);
    let text = rig.app.strings.quit_refused(None);
    rig.app.refusal = Some(Refusal {
        text,
        focus_pending: true,
    });
    // Enter on the focused link in the pass that opens the dialog, a drawn
    // pass alone (with no reader, `logic` would close the dialog first):
    // egui blocks the underlay only from the next pass, and the dialog
    // takes the focus only once it has been measured, so here the app's
    // own state must refuse.
    frame(&rig.ctx, key(Key::Enter), |ui| rig.app.on_ui(ui, now()));
    rig.app.ask_panel(None);
    assert!(rig.panels.borrow().is_empty());
    assert!(!rig.app.panel_open);
}

#[test]
fn focus_stays_on_the_add_link_through_a_pick() {
    let mut rig = own_rig();
    let add = rig.app.strings.label("controls-own-add");
    tab_to(&rig.ctx, &mut rig.app, &add);
    rig.pass_with(key(Key::Enter));
    rig.answer(Some(rig.scratch.0.join("picked.png")));
    let tree = rig.pass_with(Vec::new());
    let change = rig.app.strings.label("controls-own-change-name");
    let focused = tree.focus.as_ref().and_then(|node| node.label());
    assert_eq!(focused, Some(change.as_str()));
}

#[test]
fn remove_moves_focus_to_the_add_link() {
    let mut rig = own_rig();
    rig.pick("picked.png");
    let remove = rig.app.strings.label("controls-own-remove-name");
    tab_to(&rig.ctx, &mut rig.app, &remove);
    rig.pass_with(key(Key::Enter));
    let tree = rig.pass_with(Vec::new());
    let add = rig.app.strings.label("controls-own-add");
    let focused = tree.focus.as_ref().and_then(|node| node.label());
    assert_eq!(focused, Some(add.as_str()));
}

#[test]
fn a_pointer_remove_moves_no_focus() {
    let mut rig = own_rig();
    rig.pick("picked.png");
    rig.pass_with(Vec::new());
    rig.click_link("controls-own-remove-name");
    assert_eq!(held_pick(&rig.app), None, "removed");
    let tree = rig.pass_with(Vec::new());
    let add = rig.app.strings.label("controls-own-add");
    let focused = tree.focus.as_ref().and_then(|node| node.label());
    assert_ne!(focused, Some(add.as_str()));
}

#[test]
fn a_refusal_note_stands_until_the_next_act_on_the_row() {
    let refused = Some(OwnNote::Refused(OwnFailure::Refused(
        own_cover::Refused::TooLarge,
    )));
    let refuse = |rig: &mut OwnRig| {
        own_reader(&mut rig.app, |_| Err(own_cover::Refused::TooLarge));
        rig.pick("refused.png");
        assert_eq!(rig.note(), refused);
        own_reader(&mut rig.app, |_| Ok(()));
    };
    let mut rig = own_rig();
    refuse(&mut rig);
    rig.pass_with(Vec::new());
    assert_eq!(rig.note(), refused, "a pass changes nothing");
    rig.pick("picked.png");
    assert_eq!(rig.note(), None, "a pick");
    refuse(&mut rig);
    rig.app.remove_own(&rig.ctx, false, Instant::now());
    assert_eq!(rig.note(), None, "a remove");
    refuse(&mut rig);
    choose_tile(&mut rig.app, EmojiChoice::Cat);
    assert_eq!(rig.note(), None, "a tile");
    refuse(&mut rig);
    let output = ControlsOutput {
        chosen: Some(UserSettings {
            style: CoverStyle::Mask,
            ..rig.app.saved.user
        }),
        ..ControlsOutput::default()
    };
    rig.app.apply_controls(output, Instant::now());
    assert_eq!(rig.app.own_answer, None, "a style");
}

#[test]
fn with_no_artwork_the_window_has_an_empty_slot_of_its_own() {
    let mut rig = own_rig();
    assert_eq!(held_pick(&rig.app), None);
    rig.pick("picked.png");
    assert!(held_pick(&rig.app).is_some());
}

#[test]
fn a_stored_own_with_no_copy_shows_missing() {
    let mut rig = own_rig();
    rig.app.saved.user.emoji = EmojiChoice::Own(OwnPick::STORED);
    let mut shown = None;
    frame(&rig.ctx, Vec::new(), |ui| {
        shown = Some(rig.app.draw(ui, now()))
    });
    let facts = shown.map(|shown| shown.facts);
    assert_eq!(
        facts.and_then(|facts| facts.own_note),
        Some(OwnNote::Missing)
    );
}

// What 버전 shows of a found version's install (ADR-0029), computed from
// the checks.

thread_local! {
    /// How many times this test's app started the place's read.
    static PLACE_SPAWNS: Cell<usize> = const { Cell::new(0) };
}

/// How many times the place's read was started since the last call.
fn take_place_spawns() -> usize {
    PLACE_SPAWNS.with(|spawns| spawns.replace(0))
}

/// Starts the place's read on the calling thread, counted.
fn place_inline(job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    PLACE_SPAWNS.with(|spawns| spawns.set(spawns.get() + 1));
    job();
    Ok(())
}

/// A place's read whose thread cannot be started, counted.
fn place_no_thread(_job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    PLACE_SPAWNS.with(|spawns| spawns.set(spawns.get() + 1));
    Err(io::Error::other("no thread"))
}

/// In Applications with the update directory on another volume: the one
/// place that names a reason.
fn other_volume() -> Place {
    Place {
        in_applications: true,
        same_volume: Some(false),
        writable: false,
    }
}

/// A verified find of `text`, with a file for this Mac or with none.
fn found(text: &str, file: bool) -> crate::updater::Found {
    crate::updater::Found::scripted(Version::parse(text).expect("a version"), file)
}

fn cannot_change(text: &str) -> InstallShown {
    InstallShown::NotHere(
        InstallNotHere::CannotChange,
        Version::parse(text).expect("a version"),
    )
}

/// An app on macOS that follows the checks, as `run` sets it for the
/// product, on `host`, over a scripted check whose verdict is `verdict`;
/// its place read on the calling thread as `place`, and its spawns
/// counted from zero.
fn following(
    host: Host,
    verdict: SelfVerdict,
    place: Option<Place>,
) -> (egui::Context, App, ScriptedUpdates) {
    let ctx = themed();
    let mut app = app(System::Macos);
    app.host = host;
    app.install_follows = true;
    app.place_spawn = place_inline;
    app.read_place = Arc::new(move || place);
    let script = ScriptedUpdates::new(UpdateState::Idle);
    script.set_verdict(verdict);
    app.take_updates(script.seam(), Arc::new(|| {}));
    take_place_spawns();
    (ctx, app, script)
}

/// `count` logic passes of a shown window.
fn logic_shown(ctx: &egui::Context, app: &mut App, count: usize) {
    for _ in 0..count {
        logic(ctx, app, Some(true), false);
    }
}

/// A wake that counts its calls, and the count.
fn counting_wake() -> (Wake, Arc<AtomicU64>) {
    let woken = Arc::new(AtomicU64::new(0));
    let count = Arc::clone(&woken);
    let wake: Wake = Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    (wake, woken)
}

#[test]
fn the_host_for_updates_follows_the_system_and_the_build() {
    assert_eq!(app(System::Windows).host, Host::Other);
    assert_eq!(app(System::Linux).host, Host::Other);
    let mac = if platform::update_offered(System::Macos) {
        Host::MacOffered
    } else {
        Host::MacNotOffered
    };
    assert_eq!(app(System::Macos).host, mac);
}

/// A state a development build plants is shown as given: the checks never
/// replace it and no place is read for it. Following the checks, the same
/// app names the reason.
#[test]
fn the_install_state_follows_the_checks_only_when_it_is_not_planted() {
    let (ctx, mut app, script) =
        following(Host::MacOffered, passed_verdict(), Some(other_volume()));
    app.install_follows = false;
    let planted = InstallShown::Offered(newer_version());
    app.set_install_shown(planted);
    script.find(found("0.2.0", true));
    logic_shown(&ctx, &mut app, 3);
    assert_eq!(app.install_shown, planted);
    assert_eq!(take_place_spawns(), 0);
    app.install_follows = true;
    logic_shown(&ctx, &mut app, 2);
    assert_eq!(app.install_shown, cannot_change("0.2.0"));
}

#[test]
fn the_place_is_read_once_the_check_at_start_passes_before_any_find() {
    let (ctx, mut app, script) =
        following(Host::MacOffered, SelfVerdict::Pending, Some(other_volume()));
    logic_shown(&ctx, &mut app, 3);
    assert_eq!(
        take_place_spawns(),
        0,
        "while the check at start is pending"
    );
    script.set_verdict(passed_verdict());
    logic_shown(&ctx, &mut app, 1);
    assert!(matches!(app.place, PlaceRead::Reading(_)));
    logic_shown(&ctx, &mut app, 1);
    assert!(matches!(app.place, PlaceRead::Read(place) if place == other_volume()));
    logic_shown(&ctx, &mut app, 3);
    assert_eq!(take_place_spawns(), 1);
    assert_eq!(
        app.install_shown,
        InstallShown::Nothing,
        "nothing found yet"
    );
    let others = [
        (Host::MacNotOffered, passed_verdict()),
        (Host::Other, passed_verdict()),
        (Host::MacOffered, SelfVerdict::Off(SelfOff::Bundle(-67062))),
    ];
    for (host, verdict) in others {
        let (ctx, mut app, _script) = following(host, verdict, Some(other_volume()));
        logic_shown(&ctx, &mut app, 3);
        assert_eq!(take_place_spawns(), 0, "{host:?}");
    }
}

#[test]
fn a_mac_that_is_not_offered_updates_names_not_this_mac_and_reads_no_place() {
    let (ctx, mut app, script) = following(
        Host::MacNotOffered,
        SelfVerdict::Pending,
        Some(other_volume()),
    );
    script.find(found("0.2.0", true));
    logic_shown(&ctx, &mut app, 1);
    assert_eq!(
        app.install_shown,
        InstallShown::NotHere(InstallNotHere::NotThisMac, newer_version())
    );
    script.set_verdict(passed_verdict());
    logic_shown(&ctx, &mut app, 3);
    assert_eq!(take_place_spawns(), 0);
}

/// With the place read before the find, one pass shows "newer" and its
/// reason together, so the line changes once.
#[test]
fn a_found_version_with_the_place_already_read_names_its_reason_in_the_same_pass_as_newer() {
    let (ctx, mut app, script) =
        following(Host::MacOffered, passed_verdict(), Some(other_volume()));
    logic_shown(&ctx, &mut app, 2);
    app.set_screen(&ctx, Screen::Version);
    pass_of(&ctx, &mut app);
    let changes = app.install_changes;
    script.find(found("0.2.0", true));
    let tree = pass_of(&ctx, &mut app);
    // The drawn pass itself holds the reason's line: a state computed
    // after the row was built would show it only on the next pass.
    let line = install_text(&app, cannot_change("0.2.0"), app.update_note());
    one_line(&tree, &line);
    assert!(matches!(
        app.update_look().map(|row| row.look),
        Some(UpdateLook::Newer { .. })
    ));
    assert_eq!(app.install_shown, cannot_change("0.2.0"));
    assert_eq!(app.install_changes, changes + 1);
}

#[test]
fn the_place_arriving_wakes_the_window() {
    let (ctx, mut app, _script) =
        following(Host::MacOffered, passed_verdict(), Some(other_volume()));
    let (wake, woken) = counting_wake();
    app.pick_wake = wake;
    app.place_spawn = joinable;
    logic_shown(&ctx, &mut app, 1);
    assert!(!join_readers(), "the reader does not panic");
    assert_eq!(woken.load(Ordering::SeqCst), 1);
    logic_shown(&ctx, &mut app, 1);
    assert!(matches!(app.place, PlaceRead::Read(place) if place == other_volume()));
}

#[test]
fn a_reader_that_panics_ends_unread_after_one_woken_pass() {
    let (ctx, mut app, _script) = following(Host::MacOffered, passed_verdict(), None);
    let (wake, woken) = counting_wake();
    app.pick_wake = wake;
    app.place_spawn = joinable;
    app.read_place = Arc::new(|| panic!("the place's reader panics"));
    logic_shown(&ctx, &mut app, 1);
    assert!(join_readers(), "the reader panicked");
    assert_eq!(woken.load(Ordering::SeqCst), 1);
    logic_shown(&ctx, &mut app, 1);
    assert!(matches!(app.place, PlaceRead::Unread));
}

/// At the wake the channel is already closed, for a reader that answers
/// and for one that panics: the woken pass never waits on an open channel
/// that nothing will fill.
#[test]
fn the_place_job_closes_the_channel_before_it_wakes() {
    type Read = Arc<dyn Fn() -> Option<Place> + Send + Sync>;
    let answers: Read = Arc::new(|| Some(other_volume()));
    let panics: Read = Arc::new(|| panic!("the place's reader panics"));
    for read in [answers, panics] {
        let (sender, receiver) = mpsc::channel();
        let receiver = Arc::new(Mutex::new(receiver));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (looked, kept) = (Arc::clone(&receiver), Arc::clone(&seen));
        let wake: Wake = Arc::new(move || {
            let receiver = looked.lock().expect("the receiver");
            let last = loop {
                if let Err(error) = receiver.try_recv() {
                    break error;
                }
            };
            kept.lock().expect("the list").push(last);
        });
        let job = std::thread::spawn(move || place_job(read, sender, wake));
        let _ = job.join();
        assert_eq!(
            *seen.lock().expect("the list"),
            [mpsc::TryRecvError::Disconnected]
        );
    }
}

/// A failed check, or one in flight, leaves what was found, so the reason
/// stays under those looks.
#[test]
fn a_check_that_fails_or_runs_after_a_find_keeps_the_reason() {
    let (ctx, mut app, script) =
        following(Host::MacOffered, passed_verdict(), Some(other_volume()));
    script.find(found("0.2.0", true));
    logic_shown(&ctx, &mut app, 2);
    assert_eq!(app.install_shown, cannot_change("0.2.0"));
    script.set(UpdateState::Checking);
    logic_shown(&ctx, &mut app, 1);
    assert_eq!(app.install_shown, cannot_change("0.2.0"), "checking");
    script.finish(UpdateState::Failed(FailureKind::Timeout));
    logic_shown(&ctx, &mut app, 1);
    assert_eq!(app.install_shown, cannot_change("0.2.0"), "failed");
}

#[test]
fn a_failed_spawn_never_names_a_place_reason() {
    let (ctx, mut app, script) =
        following(Host::MacOffered, passed_verdict(), Some(other_volume()));
    app.place_spawn = place_no_thread;
    script.find(found("0.2.0", true));
    logic_shown(&ctx, &mut app, 4);
    assert_eq!(app.install_shown, InstallShown::Nothing);
    assert!(matches!(app.place, PlaceRead::Unread));
    assert_eq!(take_place_spawns(), 1, "not asked again");
}

#[test]
fn a_reader_that_answers_nothing_never_names_a_place_reason() {
    let (ctx, mut app, script) = following(Host::MacOffered, passed_verdict(), None);
    script.find(found("0.2.0", true));
    logic_shown(&ctx, &mut app, 4);
    assert_eq!(app.install_shown, InstallShown::Nothing);
    assert!(matches!(app.place, PlaceRead::Unread));
    assert_eq!(take_place_spawns(), 1, "not asked again");
}

#[test]
fn the_install_state_changes_while_hidden() {
    let (ctx, mut app, script) =
        following(Host::MacOffered, passed_verdict(), Some(other_volume()));
    for _ in 0..2 {
        logic(&ctx, &mut app, Some(false), false);
    }
    script.find(found("0.2.0", true));
    logic(&ctx, &mut app, Some(false), false);
    assert_eq!(app.install_shown, cannot_change("0.2.0"));
}

#[test]
fn up_to_date_clears_a_standing_reason() {
    let (ctx, mut app, script) =
        following(Host::MacOffered, passed_verdict(), Some(other_volume()));
    script.find(found("0.2.0", true));
    logic_shown(&ctx, &mut app, 2);
    assert_eq!(app.install_shown, cannot_change("0.2.0"));
    script.up_to_date();
    logic_shown(&ctx, &mut app, 1);
    assert_eq!(app.install_shown, InstallShown::Nothing);
}

#[test]
fn a_newer_find_replaces_the_version_of_a_standing_reason() {
    let (ctx, mut app, script) =
        following(Host::MacOffered, passed_verdict(), Some(other_volume()));
    script.find(found("0.2.0", true));
    logic_shown(&ctx, &mut app, 2);
    assert_eq!(app.install_shown, cannot_change("0.2.0"));
    script.find(found("0.3.0", true));
    logic_shown(&ctx, &mut app, 1);
    assert_eq!(app.install_shown, cannot_change("0.3.0"));
}

/// The line says the kind as a fixed word, once per found version, and
/// never the version.
#[test]
fn a_missing_file_is_logged_once_for_each_version() {
    let (ctx, mut app, script) =
        following(Host::MacOffered, passed_verdict(), Some(other_volume()));
    let text = traced(|| {
        script.find(found("0.2.0", false));
        logic_shown(&ctx, &mut app, 3);
        script.find(found("0.3.0", false));
        logic_shown(&ctx, &mut app, 3);
    });
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("the newer version has no file this Mac can install"))
        .collect();
    assert_eq!(lines.len(), 2, "{text}");
    for line in lines {
        assert!(line.contains("kind=\"none\""), "{line}");
        assert!(!line.contains("0.2") && !line.contains("0.3"), "{line}");
    }
    assert_eq!(app.install_shown, InstallShown::Nothing);
}

/// How many lines of `text` say that a found version has no file.
fn missing_file_lines(text: &str) -> usize {
    text.lines()
        .filter(|line| line.contains("the newer version has no file this Mac can install"))
        .count()
}

/// "Once" is once per run of the same found version: a version found
/// again after another one is logged again.
#[test]
fn a_missing_file_is_logged_again_when_another_version_came_between() {
    let (ctx, mut app, script) =
        following(Host::MacOffered, passed_verdict(), Some(other_volume()));
    let text = traced(|| {
        for version in ["0.2.0", "0.3.0", "0.2.0"] {
            script.find(found(version, false));
            logic_shown(&ctx, &mut app, 2);
        }
    });
    assert_eq!(missing_file_lines(&text), 3, "{text}");
}

#[test]
fn a_missing_file_is_not_logged_where_updates_are_not_offered() {
    for host in [Host::MacNotOffered, Host::Other] {
        let (ctx, mut app, script) = following(host, passed_verdict(), Some(other_volume()));
        let text = traced(|| {
            script.find(found("0.2.0", false));
            logic_shown(&ctx, &mut app, 3);
        });
        assert_eq!(missing_file_lines(&text), 0, "{host:?}: {text}");
    }
}
