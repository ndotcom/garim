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
use crate::pipeline::{Detect, Limits, Pipeline};
use crate::view_model::tray::Glyph;
use crate::view_model::{AppName, Liveness, STRIP_CLOSE_ID, window_view};
use crate::window::test_support::{Tree, bounds, click, frame, key, themed};
use crate::window::tray::recording::{Record, Recording};
use egui::accesskit::Role;
use egui::{
    Event, Key, PointerButton, Pos2, RawInput, Rect, ViewportEvent, ViewportId, ViewportInfo, vec2,
};
use garim_capture::fake::{FakePicture, Layout};
use garim_core::{
    CaptureErrorKind, CaptureTime, Cover, CoverInput, FaceLostSetting, Frame, FrameMut, FrameSize,
    PolicyConfig, PolicyOutput, Recovery, Stage, StageError,
};
use garim_vcam::{ReaderCount, SessionState};
use garim_vision::Detection;
use std::cell::RefCell;
use std::num::NonZeroU8;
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
    crate::settings::UserSettings::default().pipeline()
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
    (App::new(keeper, strings, system, None), starts)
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

struct CountSignals(Arc<Mutex<ReaderCount>>);

impl LoopSignals for CountSignals {
    fn readers(&self) -> ReaderCount {
        *self.0.lock().expect("the count")
    }

    fn session(&self) -> SessionState {
        SessionState::Owner
    }

    fn keeps_loop(&self) -> bool {
        matches!(self.readers(), ReaderCount::Known(count) if count > 0)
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
            signals: Arc::new(CountSignals(Arc::clone(&self.count))),
            camera: Box::new(Closes(Arc::clone(&self.camera))),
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
    let count = Arc::new(Mutex::new(ReaderCount::Known(1)));
    let camera = CameraSlot::default();
    let clock = Arc::new(AtomicU64::new(0));
    let source = Box::new(ReadingSource {
        count: Arc::clone(&count),
        camera: Arc::clone(&camera),
        clock: Arc::clone(&clock),
    });
    let keeper = Keeper::spawn(source, settings).expect("the keeper starts");
    let strings = Strings::for_system(Locale::En, System::Macos);
    let mut app = App::new(keeper, strings, System::Macos, None);
    let record = tray_on(&mut app);
    let ctx = themed();
    full(&ctx, &mut app, Some(true), false);
    let read = app
        .keeper
        .wait_for_view(|view| view.readers == ReaderCount::Known(1), 100);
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
            settings: settings(),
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
    }
}

#[test]
fn the_window_paints_exactly_the_pass_it_was_given() {
    for system in SYSTEMS {
        let strings = Strings::for_system(Locale::En, system);
        let shown = output_of(covered_facts(), false);
        let tree = frame(&themed(), Vec::new(), |ui| {
            paint(ui, system, &strings, &shown);
        });
        let expected = strings.text(&shown.view.badge);
        assert_eq!(badge_of(&tree), Some(expected), "{system:?}");
    }
}

/// A failed start is tried again only after the window's demand ended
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
    // Only an end of the demand re-arms the failed start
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

#[test]
fn hidden_survives_a_failed_start() {
    let ctx = themed();
    let (mut app, starts) = counted(System::Macos);
    tray_on(&mut app);
    full(&ctx, &mut app, Some(true), false);
    let mut sent = logic(&ctx, &mut app, Some(true), true);
    assert_eq!(settle(&app, &starts, 1), 1);
    for _ in 0..3 {
        sent.extend(logic(&ctx, &mut app, Some(false), false));
        sent.extend(full(&ctx, &mut app, Some(true), false));
    }
    assert!(app.hidden);
    assert!(!sent.contains(&ViewportCommand::Visible(true)), "{sent:?}");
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
        paint(ui, System::Macos, &app.strings, &bare);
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
        let record = tray_on(&mut app);
        full(&ctx, &mut app, Some(true), false);
        logic(&ctx, &mut app, Some(true), true);
        assert_eq!(settle(&app, &starts, 1), 1);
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
