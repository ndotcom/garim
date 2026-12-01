// SPDX-License-Identifier: GPL-3.0-or-later
//! The eframe app: the window's frame and top bar ([`super::chrome`]) around
//! the preview block ([`super::main_view`]), fed by the keeper thread, and
//! [`run`], which opens the window.
//!
//! Invariants:
//! - [`Preview::pass`] runs only on a full pass (`eframe::App::ui`), never
//!   from `eframe::App::logic`, which eframe also calls while the window is
//!   hidden: the keeper's lease ([`crate::keeper::PASS_LEASE`]) must lapse
//!   when full passes stop, so a hidden window releases the camera
//!   (ADR-0012 rule 3).
//! - The window is painted from that very pass's [`PassOutput`]: [`paint`]
//!   gets the output and neither the keeper nor the preview, so it cannot
//!   run a pass of its own, and the state shown is the state of the
//!   picture drawn.
//! - Closing the window quits: until the tray exists nothing can bring a
//!   hidden window back (`docs/ui-spec.md` 4.3), so a close request is
//!   never cancelled. Nothing the app owns joins a thread on drop.
//! - Nothing is stored: eframe's `persistence` feature is off, so eframe
//!   makes no storage (`create_storage` returns `None` without it,
//!   `eframe-0.37.0/src/native/epi_integration.rs`), and
//!   `persist_window` is off as well.

use std::time::{Duration, Instant, SystemTime};

use egui::{Margin, Ui, ViewportCommand};

use crate::i18n::Strings;
use crate::keeper::{Keeper, LoopSource};
use crate::pipeline;
use crate::platform::{self, Settled, System};
use crate::theme::{self, tokens};
use crate::window::chrome::{self, BarOutput};
use crate::window::main_view::{MainOutput, main_view};
use crate::window::pass::{PassOutput, Preview};

/// How often a shown window asks for a pass when nothing else wakes it:
/// about one camera frame at 30 fps, well inside the keeper's lease.
/// LinuxBroadcast polls its loop the same way
/// (`crates/app/src/ui/mod.rs`, `request_repaint_after`).
const REPAINT: Duration = Duration::from_millis(33);

/// What the window needs to start.
pub struct Parts {
    /// The window's strings, in the locale chosen at start-up.
    pub strings: Strings,
    /// Where the frame loop comes from.
    pub source: Box<dyn LoopSource>,
    /// The settings the first loop starts with.
    pub settings: pipeline::Settings,
    /// The theme used only when the system reports none; where it reports
    /// one (macOS and Windows, through winit), the system's theme wins.
    pub fallback_theme: egui::Theme,
}

/// Opens the window and runs it until it is closed. Takes the settled
/// start environment, which only `platform::settle_start_environment`
/// makes, so no window can open before the start-up check (ADR-0010).
///
/// # Errors
///
/// What eframe reports when the window or its GL context cannot be made,
/// and `eframe::Error::AppCreation` when the keeper thread cannot be
/// spawned.
pub fn run(settled: &Settled, parts: Parts) -> eframe::Result {
    // Taking it is the proof of order; what it holds is not used yet.
    let _ = settled;
    let options = native_options(platform::SYSTEM, &parts.strings);
    eframe::run_native(
        chrome::APP_ID,
        options,
        Box::new(move |cc| {
            install_theme(&cc.egui_ctx, &parts);
            let keeper = Keeper::spawn(parts.source, parts.settings)?;
            Ok(Box::new(App::new(keeper, parts.strings, platform::SYSTEM)))
        }),
    )
}

/// Installs Garim's theme into the window's context, with the fallback
/// theme `parts` carries.
fn install_theme(ctx: &egui::Context, parts: &Parts) {
    theme::apply(ctx, parts.fallback_theme);
}

/// eframe's options for the window on `system`.
fn native_options(system: System, strings: &Strings) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: chrome::viewport(system, strings),
        persist_window: false,
        // eframe's fallback logs the first character no bundled font has,
        // and an application's name shown in the window could be one.
        system_font_fallback: false,
        ..eframe::NativeOptions::default()
    }
}

/// The window's state on the user interface thread.
struct App {
    keeper: Keeper,
    preview: Preview,
    strings: Strings,
    system: System,
}

impl App {
    fn new(keeper: Keeper, strings: Strings, system: System) -> App {
        App {
            keeper,
            preview: Preview::new(),
            strings,
            system,
        }
    }

    /// One full pass at `now`: the preview's pass, the window painted from
    /// its output, then what the user did. Returns the output painted.
    fn draw(&mut self, ui: &mut Ui, now: (Instant, SystemTime)) -> PassOutput {
        let shown = self.preview.pass(ui.ctx(), &self.keeper, now);
        let (bar, main) = paint(ui, self.system, &self.strings, &shown);
        if main.strip_closed {
            self.preview.close_strip();
        }
        if bar.close_clicked {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        shown
    }

    /// What a logic-only call does: when the system says the window is not
    /// visible, the picture goes and the keeper is told at once. It never
    /// counts as a shown window (no [`Preview::pass`]). `None` (the toolkit
    /// cannot tell) and `Some(true)` leave it to the full pass that
    /// follows, or to the lease.
    fn on_logic(&mut self, visible: Option<bool>) {
        if visible == Some(false) {
            self.preview.idle(&self.keeper, visible);
        }
    }
}

/// Paints the window for one pass from `shown` alone: the frame, the top
/// bar, the resize zones and the preview block. Returns what the user did
/// in the bar and in the block.
fn paint(
    ui: &mut Ui,
    system: System,
    strings: &Strings,
    shown: &PassOutput,
) -> (BarOutput, MainOutput) {
    chrome::frame(ui, system);
    let bar = chrome::top_bar(ui, system, strings);
    chrome::resize_zones(ui, system);
    let palette = tokens::palette(ui.ctx().theme());
    let block = tokens::space::X4 as i8;
    let main = egui::Frame::NONE
        .fill(palette.bg_layer_default.color32())
        .inner_margin(Margin::symmetric(0, block))
        .show(ui, |ui| main_view(ui, shown, strings))
        .inner;
    (bar, main)
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.on_logic(ctx.input(|input| input.viewport().visible()));
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let (bar, left) = chrome::traffic_lights();
        frame.set_traffic_lights_position(ui.ctx(), bar, left);
        self.draw(ui, (Instant::now(), SystemTime::now()));
        ui.ctx().request_repaint_after(REPAINT);
    }

    /// Transparent, so the corners outside Garim's rounded fill show what
    /// is behind the window (egui's `custom_window_frame` example does the
    /// same). On macOS the fill covers the whole window.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;
    use crate::view_model::{Facts, Liveness, Readers, window_view};
    use crate::window::test_support::{Tree, bounds, frame, themed};
    use egui::accesskit::Role;
    use egui::{Event, PointerButton, Pos2, RawInput, Rect, vec2};
    use garim_core::{CaptureErrorKind, PolicyOutput, Recovery, Stage, StageError};
    use garim_vcam::SessionState;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    const SYSTEMS: [System; 3] = [System::Macos, System::Windows, System::Linux];

    /// A source whose every start fails, so no camera and no loop exist;
    /// it counts the starts tried.
    struct NoCamera(Arc<AtomicU64>);

    impl LoopSource for NoCamera {
        fn start(&mut self, _: pipeline::Settings) -> Result<crate::keeper::Started, StageError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(StageError {
                stage: Stage::Capture(CaptureErrorKind::Other),
                recovery: Recovery::Fatal,
            })
        }
    }

    fn app(system: System) -> App {
        counted(system).0
    }

    /// An app on a [`NoCamera`] source, and the source's start count.
    fn counted(system: System) -> (App, Arc<AtomicU64>) {
        let starts = Arc::new(AtomicU64::new(0));
        let settings = crate::settings::UserSettings::default().pipeline();
        let source = Box::new(NoCamera(Arc::clone(&starts)));
        let keeper = Keeper::spawn(source, settings).expect("the keeper starts");
        let strings = Strings::for_system(Locale::En, system);
        (App::new(keeper, strings, system), starts)
    }

    #[test]
    fn the_window_installs_the_theme_its_parts_carry() {
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let parts = Parts {
                strings: Strings::for_system(Locale::En, System::Linux),
                source: Box::new(NoCamera(Arc::new(AtomicU64::new(0)))),
                settings: crate::settings::UserSettings::default().pipeline(),
                fallback_theme: theme,
            };
            let ctx = egui::Context::default();
            install_theme(&ctx, &parts);
            assert_eq!(ctx.options(|o| o.fallback_theme), theme);
        }
    }

    fn now() -> (Instant, SystemTime) {
        (Instant::now(), SystemTime::now())
    }

    /// The viewport commands one pass of the app sends with `events`.
    fn commands(ctx: &egui::Context, app: &mut App, events: Vec<Event>) -> Vec<ViewportCommand> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(tokens::size::WINDOW_WIDTH, tokens::WINDOW_HEIGHT),
            )),
            events,
            ..RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            app.draw(ui, now());
        });
        output.textures_delta.clear();
        output
            .viewport_output
            .remove(&egui::ViewportId::ROOT)
            .map(|viewport| viewport.commands)
            .unwrap_or_default()
    }

    /// The text of the badge that labels the preview's image node.
    fn badge_of(tree: &Tree) -> Option<String> {
        let image = tree.of_role(Role::Image)?;
        let first = image.labelled_by().first()?;
        let node = tree.node(*first)?;
        node.value().or(node.label()).map(str::to_owned)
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

    /// A view the failing source never produces: a live loop whose covered
    /// picture an application reads.
    fn covered() -> PassOutput {
        let view = window_view(&Facts {
            liveness: Liveness::Live,
            picture: Some(PolicyOutput::Covered),
            composed: Some(PolicyOutput::Covered),
            published: Some(PolicyOutput::Covered),
            readers: Readers::Reading,
            session: SessionState::Owner,
            capture_error: None,
            inference_failed: false,
            start_failed: false,
            normal_camera_in_use: false,
            garim_camera_app: None,
            normal_camera_app: None,
        });
        PassOutput {
            view,
            strip_shown: false,
            texture: None,
        }
    }

    #[test]
    fn the_window_paints_exactly_the_pass_it_was_given() {
        for system in SYSTEMS {
            let strings = Strings::for_system(Locale::En, system);
            let shown = covered();
            let tree = frame(&themed(), Vec::new(), |ui| {
                paint(ui, system, &strings, &shown);
            });
            let expected = strings.text(&shown.view.badge);
            assert_eq!(badge_of(&tree), Some(expected), "{system:?}");
        }
    }

    /// Waits until `starts` reaches `count`, then for one more keeper turn;
    /// the count at the end.
    fn settle(app: &App, starts: &AtomicU64, count: u64) -> u64 {
        app.keeper
            .wait_for_view(|_| starts.load(Ordering::SeqCst) >= count, 100);
        assert!(app.keeper.wait_for_turn(Duration::from_secs(5)));
        starts.load(Ordering::SeqCst)
    }

    /// A failed start is tried again only after the window's demand ended
    /// (`keeper::may_start`), so a retry on the next pass shows that
    /// `on_logic` ended it; with `None` or `Some(true)` it does not.
    #[test]
    fn logic_on_a_window_that_is_not_visible_ends_the_demand() {
        let ctx = themed();
        for (visible, retried) in [(Some(false), true), (None, false), (Some(true), false)] {
            let (mut app, starts) = counted(System::Windows);
            app.draw_once(&ctx);
            assert_eq!(settle(&app, &starts, 1), 1, "{visible:?}");
            app.on_logic(visible);
            assert!(app.keeper.wait_for_turn(Duration::from_secs(5)));
            app.draw_once(&ctx);
            let expected = if retried { 2 } else { 1 };
            assert_eq!(settle(&app, &starts, expected), expected, "{visible:?}");
        }
    }

    /// `logic` runs while the window is hidden too, so it must never count
    /// as a pass: the keeper is told nothing that starts a loop.
    #[test]
    fn logic_never_counts_as_a_shown_window() {
        let mut app = app(System::Windows);
        for visible in [Some(true), None, Some(false)] {
            app.on_logic(visible);
            assert!(app.keeper.wait_for_turn(Duration::from_secs(5)));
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

    impl App {
        fn draw_once(&mut self, ctx: &egui::Context) {
            frame(ctx, Vec::new(), |ui| {
                self.draw(ui, now());
            });
        }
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
}
