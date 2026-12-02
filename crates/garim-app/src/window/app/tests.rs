// SPDX-License-Identifier: GPL-3.0-or-later
//! The app's passes, headless: `logic` alone through `Context::run_logic`
//! (as eframe runs it for a hidden or minimised window), and full passes
//! (`logic` then `ui`, as eframe runs them for a shown one), with the
//! window's visibility and close requests given as viewport input, and a
//! recording tray. No window, no status item, no camera; waits are on the
//! keeper's turns, each bounded by a guard; nothing sleeps.

use super::*;
use crate::i18n::Locale;
use crate::keeper::{LoopSignals, Started};
use crate::pipeline::{self, Detect, Limits, Pipeline};
use crate::settings::FaceLost;
use crate::view_model::tray::Glyph;
use crate::view_model::{AppName, Liveness, Row, STRIP_CLOSE_ID, window_view};
use crate::window::test_support::{Tree, bounds, click, frame, key, themed};
use crate::window::tray::recording::{Record, Recording};
use egui::accesskit::Role;
use egui::{
    Event, Key, PointerButton, Pos2, RawInput, Rect, ViewportEvent, ViewportId, ViewportInfo, vec2,
};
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
use std::sync::atomic::{AtomicU64, Ordering};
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
    UserSettings::default().pipeline()
}

/// The default settings, saved nowhere.
fn unsaved() -> Saved {
    Saved::new(UserSettings::default(), None)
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
    let keeper = Keeper::spawn(source, settings()).expect("the keeper starts");
    let strings = Strings::for_system(Locale::En, system);
    (App::new(keeper, strings, system, None, unsaved()), starts)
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

/// A loop whose signals report the reader count in the shared cell, whose
/// detector never finds a face, and whose capture clock reads `clock`
/// milliseconds. Frames arrive only when a test delivers them.
struct ReadingSource {
    count: Arc<Mutex<ReaderCount>>,
    camera: CameraSlot,
    clock: Arc<AtomicU64>,
    /// The signals keep the loop while the count is unknown too.
    keep_unknown: bool,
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

struct NoFaces;

impl Detect for NoFaces {
    fn detect(&mut self, _: &Frame<'_>) -> Result<&[Detection], StageError> {
        Ok(&[])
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
        let capture = garim_capture::fake::FakeCapture::new();
        let (camera, mut receivers) =
            garim_capture::fake::open_fake(&capture, loop_size(), NonZeroU8::MIN)?;
        let receiver = receivers.pop().ok_or(FATAL)?;
        let clock = Arc::clone(&self.clock);
        let pipeline = Pipeline::start(
            receiver,
            loop_size(),
            || garim_vcam::fake::FakeCamera::new(loop_size()).map_err(|_| FATAL),
            || Ok(NoFaces),
            |_| Ok(Grey),
            settings,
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
            reopen: None,
        })
    }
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
    let count = Arc::new(Mutex::new(readers));
    let camera = CameraSlot::default();
    let clock = Arc::new(AtomicU64::new(0));
    let source = Box::new(ReadingSource {
        count: Arc::clone(&count),
        camera: Arc::clone(&camera),
        clock: Arc::clone(&clock),
        keep_unknown,
    });
    let keeper = Keeper::spawn(source, settings).expect("the keeper starts");
    let strings = Strings::for_system(Locale::En, System::Macos);
    let mut app = App::new(keeper, strings, System::Macos, None, unsaved());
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
    let (minimized, occluded) = match visible {
        Some(true) => (Some(false), Some(false)),
        Some(false) => (Some(true), Some(false)),
        None => (None, None),
    };
    let info = ViewportInfo {
        minimized,
        occluded,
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
        let at = now();
        self.on_logic(ui.ctx(), at.0);
        self.on_ui(ui, at);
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
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let parts = Parts {
            strings: Strings::for_system(Locale::En, System::Linux),
            source: Box::new(NoCamera {
                starts: Arc::new(AtomicU64::new(0)),
                kind: CaptureErrorKind::Other,
            }),
            user: UserSettings::default(),
            save_path: None,
            fallback_theme: theme,
        };
        let ctx = egui::Context::default();
        install_theme(&ctx, &parts);
        assert_eq!(ctx.options(|o| o.fallback_theme), theme);
    }
}

#[test]
fn the_window_clears_to_transparent() {
    for system in SYSTEMS {
        let app = app(system);
        for visuals in [egui::Visuals::light(), egui::Visuals::dark()] {
            let colour = eframe::App::clear_color(&app, &visuals);
            assert_eq!(colour, [0.0; 4], "{system:?}");
        }
    }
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
        session: SessionState::Owner,
        capture_error: None,
        inference_failed: false,
        start_failed: false,
        transport_start_failed: false,
        normal_camera_in_use: false,
        garim_camera_app: None,
        normal_camera_app: None,
        start_failure: None,
        camera_unavailable: false,
    }
}

#[test]
fn the_window_paints_exactly_the_pass_it_was_given() {
    for system in SYSTEMS {
        let strings = Strings::for_system(Locale::En, system);
        let shown = output_of(covered_facts(), false);
        let (user, mut pictures) = (UserSettings::default(), EmojiPictures::new());
        let tree = frame(&themed(), Vec::new(), |ui| {
            paint(ui, system, &strings, &shown, (&user, &mut pictures));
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
            assert!(!sent.contains(&ViewportCommand::Visible(false)), "{case}");
            assert!(!app.hidden, "{case}");
        }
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
        let choices = (&app.saved.user, &mut app.pictures);
        paint(ui, System::Macos, &app.strings, &bare, choices);
        app.refusal_dialog(ui.ctx());
    });
    let texts = tree.texts();
    assert!(texts.contains(&warning), "the warning went");
    assert!(texts.contains(&reason), "no reason drawn");
    // The warning's strip still has no close control (ui-spec 6).
    let close = app.strings.label(STRIP_CLOSE_ID);
    assert!(tree.named(&close).is_none(), "the warning can be closed");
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
    app.saved = Saved::new(user, path);
    app
}

fn styled(style: CoverStyle) -> UserSettings {
    UserSettings {
        style,
        ..UserSettings::default()
    }
}

/// A logic pass of a shown window at `now`.
fn logic_at(ctx: &egui::Context, app: &mut App, now: Instant) {
    let _commands = ctx.run_logic(&input(Some(true), false, Vec::new()), |ctx| {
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
    let keeper = Keeper::spawn(Box::new(Remembers(Arc::clone(&seen))), settings())
        .expect("the keeper starts");
    let strings = Strings::for_system(Locale::En, System::Macos);
    let mut app = App::new(keeper, strings, System::Macos, None, unsaved());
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
        styled(CoverStyle::Mosaic).pipeline()
    );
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
        styled(CoverStyle::Emoji).pipeline()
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
        (400, CoverStyle::WholeFace),
        (600, CoverStyle::Mosaic),
        (800, CoverStyle::Emoji),
    ];
    for millis in (0..=1000).step_by(100) {
        if let Some((_, style)) = changes.iter().find(|(when, _)| *when == millis) {
            app.choose(styled(*style), at(millis));
        }
        logic_at(&ctx, &mut app, at(millis));
        assert_eq!(written(&path), None, "written at {millis} ms");
    }
    logic_at(&ctx, &mut app, at(1300));
    assert_eq!(written(&path), Some(styled(CoverStyle::Emoji)));
    fs::remove_file(&path).expect("the file");
    for millis in (1400..=5000).step_by(100) {
        logic_at(&ctx, &mut app, at(millis));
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
        logic_at(&ctx, &mut app, start + SAVE_AFTER);
    });
    assert_eq!(warned, 1);
    assert!(app.saved.unsaved);
    // Were anything tried now, it would succeed and leave a file.
    unblock(&path);
    let warned = warnings_during(|| {
        for millis in (600..=10_600).step_by(100) {
            logic_at(&ctx, &mut app, start + Duration::from_millis(millis));
        }
    });
    assert_eq!(warned, 0);
    assert_eq!(written(&path), None, "tried again");
    // The next choice tries again.
    let then = start + Duration::from_secs(11);
    app.choose(styled(CoverStyle::Emoji), then);
    logic_at(&ctx, &mut app, then + SAVE_AFTER);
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
        logic_at(&ctx, &mut app, start + Duration::from_millis(millis));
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
        choose_and_flush(&mut app, CoverStyle::WholeFace);
        assert_eq!(written(&path), Some(styled(CoverStyle::WholeFace)));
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
        eframe::App::on_exit(&mut app, None);
    });
    assert_eq!(warned, 1, "one warning at the first change");
    let chosen = UserSettings {
        mosaic: MosaicSize::Coarse,
        ..styled(CoverStyle::Mosaic)
    };
    assert_eq!(app.saved.user, chosen);
    app.keeper.not_shown();
    app.keeper.shown(Instant::now());
    assert_eq!(start_number(&app, &seen, 2), chosen.pipeline());
}

/// What the controls do not show passes through as it was loaded.
#[test]
fn the_saved_file_loads_back_as_the_choice() {
    let scratch = Scratch::new("round-trip");
    let loaded = UserSettings {
        face_lost: FaceLost::AsIs,
        face_lost_fill: garim_core::WholeFrameFill::Image,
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
            let (_, _, choice) = paint(ui, System::Macos, &strings, &shown, (&user, &mut pictures));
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
        assert_eq!(groups.len(), 2, "{row:?}");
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

// Settings and About.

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
fn back_on_about_returns_to_settings() {
    let ctx = themed();
    let mut app = app(System::Linux);
    app.set_screen(&ctx, Screen::About);
    let tree = pass_of(&ctx, &mut app);
    assert!(tree.texts().contains(&app.strings.label("about-title")));
    press(&ctx, &mut app, "window-back");
    assert_eq!(app.screen, Screen::Settings);
}

#[test]
fn escape_goes_back_from_settings_and_from_about() {
    for system in SYSTEMS {
        let ctx = themed();
        let mut app = app(system);
        app.set_screen(&ctx, Screen::About);
        pass_of(&ctx, &mut app);
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Settings, "{system:?}");
        escape(&ctx, &mut app);
        assert_eq!(app.screen, Screen::Main, "{system:?}");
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
        paint_sub(ui, System::Macos, strings, screen, facts);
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
fn settings_and_about_show_the_bare_face_warning_while_it_is_sent() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let close = strings.label(STRIP_CLOSE_ID);
    for screen in [Screen::Settings, Screen::About] {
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
    for screen in [Screen::Settings, Screen::About] {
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

#[test]
fn no_warning_strip_on_settings_for_a_covered_state() {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let tree = sub_tree(&strings, Screen::Settings, &covered_facts());
    let mut texts = tree.texts();
    texts.sort();
    let mut expected = vec![
        strings.label("window-back"),
        strings.label("settings-title"),
    ];
    expected.sort();
    assert_eq!(texts, expected);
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
    app.set_screen(&ctx, Screen::About);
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
    for screen in [Screen::Settings, Screen::About] {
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
