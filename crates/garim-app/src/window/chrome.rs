// SPDX-License-Identifier: GPL-3.0-or-later
//! The window's frame: its viewport, its rounded fill, the 52 px top bar
//! that is also its title bar, and the resize zones (ADR-0020;
//! `docs/ui-spec.md` 4.3; `design/components.css` `.topbar`, `.iconbtn`).
//!
//! - macOS keeps the system's three buttons inside a full-size content
//!   view; the bar's content starts after them ([`MAC_BUTTONS_INSET`]) and
//!   Garim draws no close button of its own. The corners are the system's.
//! - Windows and Linux get an undecorated, transparent window: Garim paints
//!   one rounded fill, draws its own close button at the bar's right end,
//!   and gives the window two invisible resize zones, at the top and the
//!   bottom edge only (the width is fixed).
//! - The main screen's bar ([`Bar::Main`]) carries the app's name and the
//!   Settings and Help buttons at the trailing edge, before Close; a
//!   sub-screen's ([`Bar::Sub`]) carries a back button at the leading edge,
//!   then the screen's title, and neither Settings nor Help (ui-spec 4.3). Their icons are
//!   Lucide's, drawn by [`icons`].
//!
//! egui clips to rectangles only, so "content clipped to the rounded fill"
//! means: everything is clipped to the window's rectangle, and the one
//! fill that reaches the top corners, the bar's, rounds those corners
//! itself ([`corner_radius`]). The rounded fill shows only where nothing
//! square is painted over it, so on Windows and Linux the content must
//! stay clear of the bottom corners.
//!
//! Invariants:
//! - Dragging the bar's background moves the window; a click or a double
//!   click on it sends nothing. The drag area is not a Tab stop and offers
//!   no click to a screen reader; each of the bar's buttons is a Tab stop,
//!   with a name and a focus ring, and Enter or Space activates it.
//! - Every text drawn here, the window's title included, comes from
//!   `window.ftl` through [`Strings`].

use egui::accesskit::Live;
use egui::{
    Color32, CornerRadius, CursorIcon, FontSelection, PointerButton, Pos2, Rangef, Rect,
    ResizeDirection, Role, Sense, Stroke, StrokeKind, TextWrapMode, Ui, ViewportBuilder,
    ViewportCommand, WidgetInfo, WidgetText, pos2, vec2,
};

use super::icons::{self, Icon};
use crate::i18n::Strings;
use crate::platform::System;
use crate::theme::fonts;
use crate::theme::tokens::{self, Palette, radius, size, space};

/// The identifiers of `window.ftl`, for the tests that hold the files and
/// the code to the same list.
#[cfg(test)]
pub(crate) const WINDOW_IDS: &[&str] = &[
    APP_NAME_ID,
    CLOSE_ID,
    SETTINGS_ID,
    HELP_ID,
    BACK_ID,
    // The text of the message shown when the window cannot be opened
    // (`platform::tell_window_failed`, read by `main`; its title is
    // `APP_NAME_ID`).
    "window-failed-text",
];

/// The app's name in the top bar and the window's title.
pub(crate) const APP_NAME_ID: &str = "window-app-name";
/// The name of the close button (Windows and Linux).
const CLOSE_ID: &str = "window-close";
/// The name of the main bar's Settings button.
const SETTINGS_ID: &str = "window-settings";
/// The name of the main bar's Help button.
const HELP_ID: &str = "window-help";
/// The name of a sub-screen's back button.
const BACK_ID: &str = "window-back";

/// The application's identifier: eframe's app name and the window's app id
/// (the Wayland `app_id`, the X11 class). Reverse DNS under the project's
/// prefix, which the macOS bundle uses too: the freedesktop Desktop Entry
/// specification asks for reverse-DNS desktop file names, and a Wayland
/// `app_id` should match the desktop file's base name. An identifier, not
/// text, so it is not translated.
pub(crate) const APP_ID: &str = "me.netwalk.garim";

/// Where the bar's content starts on macOS, in points from the window's
/// left edge: the 16 pt margin given to `set_traffic_lights_position`
/// ([`traffic_lights`]), the three system buttons' span as measured on
/// macOS 26 (60 pt from the close button's left edge to the zoom button's
/// right edge; earlier systems draw smaller buttons, about 52 pt, which
/// only leaves more room), and an equal 16 pt margin after them.
pub(crate) const MAC_BUTTONS_INSET: f32 = space::X4 + 60.0 + space::X4;

/// The height of the invisible resize zones at the top and bottom edge, in
/// points (Rerun's edge width, ADR-0020).
const RESIZE_ZONE: f32 = 6.0;

/// The tallest the window may be made. Finite, because egui-winit drops a
/// maximum size with an infinite component
/// (`egui-winit-0.37.0/src/lib.rs`), which would make the width free.
const MAX_HEIGHT: f32 = 4096.0;

/// The viewport for `system`: 420x588 at first, resizable in height only,
/// no maximise button, titled with the app's name in `strings`' locale
/// (the task bar, the window list); on macOS the system's buttons in a
/// full-size content view with a transparent, untitled title bar; on
/// Windows and Linux no decorations and a transparent window, so Garim's
/// rounded fill is the window's shape. Never fails.
pub(crate) fn viewport(system: System, strings: &Strings) -> ViewportBuilder {
    // MEASURING BRANCH, never merged: the mode is read here, at start.
    viewport_in(system, window_mode(system), strings)
}

/// MEASURING BRANCH, never merged: how the Windows window is made, chosen
/// once at start by `GARIM_MEASURE_WINDOW`, to find why the window draws
/// nothing on one OpenGL driver. Off Windows it is always `Default`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WindowMode {
    /// As on main: transparent, cleared to alpha 0, rounded.
    Default,
    /// `opaque`: not transparent, cleared to the panel fill, square.
    Opaque,
    /// `clear-one`: transparent and rounded, cleared to the panel fill
    /// with alpha 1.
    ClearOne,
    /// `minimal`: opaque, square, cleared to the panel fill, with the
    /// system's decorations; the app draws the measuring page instead of
    /// its screens.
    Minimal,
    /// `minimal-undecorated`: [`WindowMode::Minimal`] without decorations.
    MinimalUndecorated,
    /// `no-shadow`: [`WindowMode::Default`]'s window with winit's
    /// undecorated-shadow flag cleared, which egui-winit sets on every
    /// undecorated window and which makes winit move the client area down
    /// one pixel (`platform::clear_undecorated_shadow`).
    NoShadow,
    /// `no-shadow-opaque`: [`WindowMode::Opaque`]'s window with that flag
    /// cleared.
    NoShadowOpaque,
}

impl WindowMode {
    /// MEASURING BRANCH, never merged: the app draws the measuring page.
    pub(crate) fn is_minimal(self) -> bool {
        matches!(self, Self::Minimal | Self::MinimalUndecorated)
    }

    /// MEASURING BRANCH, never merged: the window is `Opaque`'s.
    fn is_opaque(self) -> bool {
        matches!(self, Self::Opaque | Self::NoShadowOpaque)
    }

    /// MEASURING BRANCH, never merged: the app clears winit's
    /// undecorated-shadow flag.
    pub(crate) fn clears_shadow(self) -> bool {
        matches!(self, Self::NoShadow | Self::NoShadowOpaque)
    }
}

/// MEASURING BRANCH, never merged: the variable that chooses the mode.
const WINDOW_MODE_VARIABLE: &str = "GARIM_MEASURE_WINDOW";

/// MEASURING BRANCH, never merged: the mode `value` names; anything else,
/// or no value, is `Default`.
pub(crate) fn window_mode_of(value: Option<&str>) -> WindowMode {
    match value {
        Some("opaque") => WindowMode::Opaque,
        Some("clear-one") => WindowMode::ClearOne,
        Some("minimal") => WindowMode::Minimal,
        Some("minimal-undecorated") => WindowMode::MinimalUndecorated,
        Some("no-shadow") => WindowMode::NoShadow,
        Some("no-shadow-opaque") => WindowMode::NoShadowOpaque,
        _ => WindowMode::Default,
    }
}

/// MEASURING BRANCH, never merged: the mode on `system`, read from the
/// environment once (the first call, which is the viewport's at start)
/// and logged then; `Default` off Windows without reading anything.
pub(crate) fn window_mode(system: System) -> WindowMode {
    static MODE: std::sync::OnceLock<WindowMode> = std::sync::OnceLock::new();
    if system != System::Windows {
        return WindowMode::Default;
    }
    *MODE.get_or_init(|| {
        let value = std::env::var(WINDOW_MODE_VARIABLE).ok();
        let mode = window_mode_of(value.as_deref());
        tracing::info!(?mode, "MEASURING BRANCH: the window mode");
        mode
    })
}

/// MEASURING BRANCH, never merged: [`viewport`] under `mode`.
fn viewport_in(system: System, mode: WindowMode, strings: &Strings) -> ViewportBuilder {
    let first = vec2(size::WINDOW_WIDTH, tokens::WINDOW_HEIGHT);
    let builder = ViewportBuilder::default()
        .with_title(strings.label(APP_NAME_ID))
        .with_app_id(APP_ID)
        .with_inner_size(first)
        .with_min_inner_size(first)
        .with_max_inner_size(vec2(size::WINDOW_WIDTH, MAX_HEIGHT))
        .with_resizable(true)
        .with_maximize_button(false);
    let builder = builder.with_icon(icon_for(system));
    match system {
        System::Macos => builder
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false),
        // MEASURING BRANCH, never merged.
        System::Windows if mode.is_opaque() => {
            builder.with_decorations(false).with_transparent(false)
        }
        // MEASURING BRANCH, never merged.
        System::Windows if mode.is_minimal() => builder
            .with_decorations(mode == WindowMode::Minimal)
            .with_transparent(false),
        System::Windows | System::Linux => builder.with_decorations(false).with_transparent(true),
    }
}

/// The window's icon on `system`: the app icon (`assets/icon/`, see its
/// `SOURCES.md`) at 256 px on Windows and Linux, which eframe scales for
/// the title bar and the task bar (on Wayland the desktop entry's icon is
/// shown instead). On macOS an empty icon: with it eframe sets none, and
/// the Dock shows the bundle's icon rather than egui's logo, which eframe
/// would set for a viewport without an icon (`eframe` 0.37.0,
/// `native/epi_integration.rs`). A picture that fails to decode gives the
/// empty icon too, never no icon and never a panic.
fn icon_for(system: System) -> egui::IconData {
    const APP_ICON: &[u8] = include_bytes!("../../../../assets/icon/garim-256.png");
    match system {
        System::Macos => egui::IconData::default(),
        System::Windows | System::Linux => {
            eframe::icon_data::from_png_bytes(APP_ICON).unwrap_or_default()
        }
    }
}

/// Where the macOS buttons go, as `eframe::Frame::set_traffic_lights_position`
/// takes it: centred in the bar's height, the close button 16 pt from the
/// left edge.
pub(crate) fn traffic_lights() -> (Rangef, f32) {
    (Rangef::new(0.0, size::TOPBAR), space::X4)
}

/// The radius of the window's corners that Garim draws: none on macOS,
/// whose corners are the system's.
pub(crate) fn corner_radius(system: System) -> f32 {
    // MEASURING BRANCH, never merged.
    corner_radius_in(system, window_mode(system))
}

/// MEASURING BRANCH, never merged: [`corner_radius`] under `mode`; square
/// on Windows under `Opaque`.
fn corner_radius_in(system: System, mode: WindowMode) -> f32 {
    match system {
        System::Macos => 0.0,
        System::Windows if mode.is_opaque() || mode.is_minimal() => 0.0,
        System::Windows | System::Linux => radius::R3,
    }
}

/// MEASURING BRANCH, never merged: the window's clear colour (the app's
/// `clear_color`) on `system` under `mode`: the panel fill on macOS, and
/// on Windows under `Opaque` and `ClearOne` with alpha 1; transparent
/// otherwise.
pub(crate) fn clear_colour(system: System, mode: WindowMode, visuals: &egui::Visuals) -> [f32; 4] {
    let mut fill = visuals.panel_fill.to_normalized_gamma_f32();
    match (system, mode) {
        (System::Macos, _) => fill,
        (
            System::Windows,
            WindowMode::Opaque
            | WindowMode::NoShadowOpaque
            | WindowMode::ClearOne
            | WindowMode::Minimal
            | WindowMode::MinimalUndecorated,
        ) => {
            fill[3] = 1.0;
            fill
        }
        (System::Windows | System::Linux, _) => [0.0; 4],
    }
}

/// The corners of a block under the bar that reaches the window's bottom:
/// its two bottom corners rounded as the window's, its top corners square.
/// Such a block must not paint the corners the window's rounded base
/// leaves clear ([`frame`]). Never fails.
pub(crate) fn block_corners(system: System) -> CornerRadius {
    let r = corner_radius(system) as u8;
    CornerRadius {
        nw: 0,
        ne: 0,
        sw: r,
        se: r,
    }
}

/// Which top bar to draw.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Bar<'a> {
    /// The main screen's: the app's name and the Settings and Help buttons.
    Main,
    /// A sub-screen's: the back button and `title`, cut with an ellipsis
    /// when it does not fit.
    Sub {
        /// The screen's title, already formatted.
        title: &'a str,
    },
}

/// What the top bar reports for one pass. Each flag is set when its button
/// was activated (click, Enter or Space), and is always `false` for a
/// button the bar did not draw.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct BarOutput {
    /// The close button (Windows and Linux only).
    pub(crate) close_clicked: bool,
    /// The Settings button ([`Bar::Main`] only).
    pub(crate) settings_clicked: bool,
    /// The Help button ([`Bar::Main`] only).
    pub(crate) help_clicked: bool,
    /// The back button ([`Bar::Sub`] only).
    pub(crate) back_clicked: bool,
    /// The back button was clicked with the primary pointer button; false
    /// when it was activated by Enter or Space or by an assistive
    /// technology, which click it without a pointer button. Lets a return
    /// made with the pointer withhold the focus ring of what it focuses.
    pub(crate) back_by_pointer: bool,
}

/// Paints the window's fill (`bg-layer-basement`) over `ui`'s whole rect,
/// rounded on Windows and Linux, plain on macOS, and clips `ui` to that
/// rect. Returns the rect the content goes in.
pub(crate) fn frame(ui: &mut Ui, system: System) -> Rect {
    let rect = ui.max_rect();
    ui.set_clip_rect(rect);
    let palette = tokens::palette(ui.ctx().theme());
    let corners = CornerRadius::same(corner_radius(system) as u8);
    ui.painter()
        .rect_filled(rect, corners, palette.bg_layer_basement.color32());
    rect
}

/// Draws the 52 px top bar of kind `kind` at the top of `ui` for `system`
/// and moves the window when its background is dragged with the primary
/// button. The buttons are registered in reading order (leading button,
/// Settings, Help, Close), which is their Tab order. Never fails.
pub(crate) fn top_bar(ui: &mut Ui, system: System, strings: &Strings, kind: Bar<'_>) -> BarOutput {
    let palette = tokens::palette(ui.ctx().theme());
    // Allocated, and so registered, before the buttons: they are
    // registered later and win the pointer where they overlap. Drag only:
    // no focusable bit, so no Tab stop, and no click, so no click action
    // for a screen reader. No item spacing after it: the first block
    // starts at the bar's bottom (egui adds the spacing as it allocates).
    let gap = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
    let (bar, drag) = ui.allocate_exact_size(vec2(ui.available_width(), size::TOPBAR), Sense::DRAG);
    ui.spacing_mut().item_spacing.y = gap;
    move_when_dragged(ui, &drag);
    paint_bar(ui, bar, system, palette);
    let close = system != System::Macos;
    let painted = Painted { strings, palette };
    let mut output = BarOutput::default();
    match kind {
        Bar::Main => {
            // `.topbar`'s padding: 16 before the name; the buttons sit 8
            // from the right edge and 8 apart.
            // From the trailing edge: Close (not on macOS), Help, Settings.
            // Registered left to right, so Tab reaches Settings first.
            let start = leading_inset(system, space::X4);
            let help = u8::from(close);
            let name = strings.label(APP_NAME_ID);
            let inset = (start, trailing_inset(help + 2));
            title(ui, (bar, inset), (&name, false), palette);
            let centre = trailing_centre(bar, help + 1);
            output.settings_clicked = painted
                .button(ui, centre, SETTINGS_ID, Icon::Settings)
                .clicked();
            let centre = trailing_centre(bar, help);
            output.help_clicked = painted.button(ui, centre, HELP_ID, Icon::Help).clicked();
        }
        Bar::Sub { title: text } => {
            // `.topbar.back`: 8 before the back button, 8 after it.
            let left = leading_inset(system, space::X2);
            let centre = pos2(bar.left() + left + size::BUTTON_SMALL / 2.0, bar.center().y);
            let back = painted.button(ui, centre, BACK_ID, Icon::Back);
            output.back_clicked = back.clicked();
            output.back_by_pointer = back.clicked_by(PointerButton::Primary);
            let start = left + size::BUTTON_SMALL + space::X2;
            let end = if close { trailing_inset(1) } else { space::X4 };
            title(ui, (bar, (start, end)), (text, true), palette);
        }
    }
    if close {
        let centre = trailing_centre(bar, 0);
        output.close_clicked = painted.button(ui, centre, CLOSE_ID, Icon::Close).clicked();
    }
    output
}

/// Where the bar's content starts: after the system's buttons on macOS,
/// `otherwise` from the left edge elsewhere.
fn leading_inset(system: System, otherwise: f32) -> f32 {
    match system {
        System::Macos => MAC_BUTTONS_INSET,
        System::Windows | System::Linux => otherwise,
    }
}

/// How far from the right edge a text must end to leave room for
/// `buttons` icon buttons: 8 after the last, 8 between them, 8 before the
/// first.
fn trailing_inset(buttons: u8) -> f32 {
    space::X2 + f32::from(buttons) * (size::BUTTON_SMALL + space::X2)
}

/// The centre of the icon button `slot` places from the right edge (0 is
/// the rightmost), 8 from the edge and 8 apart.
fn trailing_centre(bar: Rect, slot: u8) -> Pos2 {
    let x = bar.right() - trailing_inset(slot) - size::BUTTON_SMALL / 2.0;
    pos2(x, bar.center().y)
}

/// Sends `StartDrag` once per primary drag of the bar, when egui has
/// decided the press is a drag (the pointer moved past the click distance,
/// or was held past the click time) and the press began on the bar. A
/// drag-only widget is "dragged" from the press on, so waiting for that
/// decision keeps a click and a double click from sending anything. Two
/// precedents do the same: egui's `custom_window_frame` example (0.37.0)
/// gets the timing from `Sense::click_and_drag` with `drag_started_by`,
/// here without the click sense that would give the area a click action;
/// GTK 4's `GtkWindowHandle` (`gtk/gtkwindowhandle.c`, 4.14.4,
/// `drag_gesture_update_cb`) begins the move only once
/// `gtk_drag_check_threshold_double` passes, once per press (it resets the
/// gesture after `gdk_toplevel_begin_move`), and denies the drag on a
/// second press of a double click.
///
/// The system's move can swallow the button's release (macOS, Wayland,
/// X11), so egui may still count the bar as dragged when the next press
/// comes; requiring the press to have begun on the bar keeps a drag
/// elsewhere in the window from moving it. The flag lives in egui's
/// temporary memory under the area's id, and clears when the drag ends.
fn move_when_dragged(ui: &Ui, drag: &egui::Response) {
    let pressed_here = ui
        .input(|input| input.pointer.press_origin())
        .is_some_and(|origin| drag.rect.contains(origin));
    let decided = pressed_here
        && drag.dragged_by(PointerButton::Primary)
        && ui.input(|input| input.pointer.is_decidedly_dragging());
    let sent = ui.data(|data| data.get_temp::<bool>(drag.id).unwrap_or(false));
    if decided && !sent {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    ui.data_mut(|data| data.insert_temp(drag.id, decided));
}

/// The bar's fill, its top corners rounded as the window's, and no line
/// under it. The fill reaches 1 px below the bar: two feathered fills that
/// meet edge to edge over the window's base leave a hairline of the base
/// between them, and the block painted after the bar covers the overlap.
fn paint_bar(ui: &Ui, bar: Rect, system: System, palette: &Palette) {
    let r = corner_radius(system) as u8;
    let corners = CornerRadius {
        nw: r,
        ne: r,
        sw: 0,
        se: 0,
    };
    let fill = bar.with_max_y(bar.bottom() + 1.0);
    ui.painter()
        .rect_filled(fill, corners, palette.bg_layer_default.color32());
}

/// `text` (the app's name, or a sub-screen's title) in `t6-bold`, as
/// `.topbar .title`: `inset.0` from the bar's left edge, cut with an
/// ellipsis to end `inset.1` before its right edge. Its node is a plain
/// label for the app's name (the window's name, not a section) and, for a
/// sub-screen's title, a heading that is a polite live region: going from
/// the main screen to Settings or one of its screens changes this one node's name, so
/// a screen reader announces the screen that opened. The node keeps one id
/// in both bars for that reason.
fn title(ui: &Ui, (bar, inset): (Rect, (f32, f32)), (text, sub): (&str, bool), palette: &Palette) {
    let rich = fonts::rich(text, &tokens::T6_BOLD).color(palette.fg_neutral.color32());
    let width = (bar.width() - inset.0 - inset.1).max(0.0);
    let galley = WidgetText::from(rich).into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        width,
        FontSelection::Default,
    );
    let pos = pos2(bar.left() + inset.0, bar.center().y - galley.size().y / 2.0);
    let rect = Rect::from_min_size(pos, galley.size());
    ui.painter().galley(pos, galley, Color32::PLACEHOLDER);
    let response = ui.interact(rect, ui.scope_id().with("garim-bar-title"), Sense::hover());
    let role = if sub { Role::Heading } else { Role::Label };
    response.widget_info(|| WidgetInfo::labeled(role, true, text));
    if sub {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_live(Live::Polite));
    }
}

/// What every icon button of the bar is drawn with.
struct Painted<'a> {
    strings: &'a Strings,
    palette: &'a Palette,
}

impl Painted<'_> {
    /// `.iconbtn` centred on `centre`: a focusable button named by the
    /// message `name`, with a focus ring when focused, and `icon` drawn in
    /// an 18-pt box in `fg-neutral`. The button's response, from which the
    /// bar reads whether, and for Back how, it was activated.
    fn button(&self, ui: &Ui, centre: Pos2, name: &str, icon: Icon) -> egui::Response {
        let side = size::BUTTON_SMALL;
        let rect = Rect::from_center_size(centre, vec2(side, side));
        // It takes drags too, so a press on it never makes the bar beneath
        // the drag target (which would move the window); a release within
        // the click distance still clicks. `click_and_drag` keeps the
        // focusable bit and the same AccessKit actions (focus, click) as
        // `click`.
        let id = ui.scope_id().with(("garim-bar-button", name));
        let response = ui.interact(rect, id, Sense::click_and_drag());
        let label = self.strings.label(name);
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
        let painter = ui.painter();
        if response.has_focus() {
            let corners = CornerRadius::same(radius::R2 as u8);
            let ring = Stroke::new(2.0, self.palette.stroke_focus_ring.color32());
            painter.rect_stroke(rect, corners, ring, StrokeKind::Inside);
        }
        icons::paint(
            painter,
            icon,
            centre,
            ICON_BOX,
            self.palette.fg_neutral.color32(),
        );
        response
    }
}

/// The side of the box an icon is drawn in, inside its button.
const ICON_BOX: f32 = 18.0;

/// The invisible resize zones along the top and bottom edge of `ui`'s
/// rect, on Windows and Linux only (macOS keeps the system's frame, which
/// resizes by itself). A primary press in one starts the system's resize
/// toward that edge. Call it after [`top_bar`], so the top zone wins over
/// the bar's drag area where they overlap.
pub(crate) fn resize_zones(ui: &mut Ui, system: System) {
    if system == System::Macos {
        return;
    }
    let window = ui.max_rect();
    let zones = [
        (ResizeDirection::North, window.top()),
        (ResizeDirection::South, window.bottom() - RESIZE_ZONE),
    ];
    for (direction, top) in zones {
        let rect = Rect::from_min_size(
            Pos2::new(window.left(), top),
            vec2(window.width(), RESIZE_ZONE),
        );
        let key = ("garim-resize", direction == ResizeDirection::North);
        let response = ui
            .interact(rect, ui.scope_id().with(key), Sense::DRAG)
            .on_hover_cursor(CursorIcon::ResizeVertical);
        let pressed = ui.input(|input| input.pointer.primary_pressed());
        if pressed && response.hovered() {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;
    use crate::window::test_support::{Tree, bounds, click, frame as pass, key, themed};
    use egui::Key;

    const SYSTEMS: [System; 3] = [System::Macos, System::Windows, System::Linux];

    /// The app name's node: a label carries its text as its value.
    fn app_name_node<'t>(tree: &'t Tree, strings: &Strings) -> Option<&'t egui::accesskit::Node> {
        let text = strings.label(APP_NAME_ID);
        tree.nodes
            .iter()
            .find(|node| node.value().or(node.label()) == Some(text.as_str()))
    }

    /// Whether `command` resizes or moves the window.
    fn moves(command: &ViewportCommand) -> bool {
        matches!(
            command,
            ViewportCommand::BeginResize(_) | ViewportCommand::StartDrag
        )
    }

    fn english(system: System) -> Strings {
        Strings::for_system(Locale::En, system)
    }

    fn viewport_of(system: System) -> ViewportBuilder {
        viewport(system, &english(system))
    }

    /// One pass of the bar alone; the tree and what the bar reported.
    fn bar(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        system: System,
        strings: &Strings,
    ) -> (Tree, BarOutput) {
        sub_bar(ctx, events, system, strings, Bar::Main)
    }

    /// One pass of the bar of kind `kind` alone.
    fn sub_bar(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        system: System,
        strings: &Strings,
        kind: Bar<'_>,
    ) -> (Tree, BarOutput) {
        let mut output = BarOutput::default();
        let tree = pass(ctx, events, |ui| {
            output = top_bar(ui, system, strings, kind)
        });
        (tree, output)
    }

    /// A sub-screen's title is a polite heading (its text the name, not a
    /// value), so opening the screen is announced; the main bar's app name
    /// is the window's name, a plain label that is not live. One node id in
    /// both bars, so going from one to the other renames that node.
    #[test]
    fn the_sub_bars_title_is_a_heading_and_the_main_bars_is_not() {
        use egui::accesskit::Live;
        for system in SYSTEMS {
            let strings = english(system);
            let ctx = themed();
            let (tree, _) = bar(&ctx, Vec::new(), system, &strings);
            let name = strings.label(APP_NAME_ID);
            let at = tree
                .nodes
                .iter()
                .position(|node| node.value() == Some(name.as_str()));
            let main = at.unwrap_or_else(|| panic!("{system:?}: no app name"));
            assert_eq!(tree.nodes[main].role(), Role::Label, "{system:?}");
            assert_eq!(tree.nodes[main].live(), None, "{system:?}");
            assert!(tree.of_role(Role::Heading).is_none(), "{system:?}");
            let title = "Settings";
            let (sub, _) = sub_bar(&ctx, Vec::new(), system, &strings, Bar::Sub { title });
            let at = sub
                .nodes
                .iter()
                .position(|node| node.role() == Role::Heading);
            let heading = at.unwrap_or_else(|| panic!("{system:?}: no heading"));
            assert_eq!(sub.nodes[heading].label(), Some(title), "{system:?}");
            assert_eq!(sub.nodes[heading].value(), None, "{system:?}");
            assert_eq!(sub.nodes[heading].live(), Some(Live::Polite), "{system:?}");
            assert_eq!(tree.ids[main], sub.ids[heading], "{system:?}: one node id");
        }
    }

    /// The label of the node keyboard focus is on.
    fn focused(tree: &Tree) -> Option<String> {
        tree.focus
            .as_ref()
            .and_then(|node| node.label())
            .map(str::to_owned)
    }

    /// The viewport commands one pass of `ui` sends.
    fn commands(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        ui: impl FnMut(&mut Ui),
    ) -> Vec<ViewportCommand> {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(size::WINDOW_WIDTH, tokens::WINDOW_HEIGHT),
            )),
            events,
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, ui);
        output.textures_delta.clear();
        output
            .viewport_output
            .remove(&egui::ViewportId::ROOT)
            .map(|viewport| viewport.commands)
            .unwrap_or_default()
    }

    fn press(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn the_mac_bar_has_no_close_button_and_starts_after_the_lights() {
        let strings = english(System::Macos);
        let (tree, _) = bar(&themed(), Vec::new(), System::Macos, &strings);
        assert!(tree.named(&strings.label(CLOSE_ID)).is_none());
        let name = app_name_node(&tree, &strings).expect("no app name");
        // 16 pt margin, 60 pt of buttons (macOS 26), 16 pt margin.
        assert_eq!(MAC_BUTTONS_INSET, 92.0);
        assert_eq!(bounds(name).left(), MAC_BUTTONS_INSET);
    }

    #[test]
    fn the_windows_and_linux_bars_end_with_a_named_close_button() {
        for system in [System::Windows, System::Linux] {
            let strings = english(system);
            let (tree, _) = bar(&themed(), Vec::new(), system, &strings);
            let close = tree
                .named(&strings.label(CLOSE_ID))
                .expect("no close button");
            assert_eq!(close.role(), Role::Button, "{system:?}");
            let rect = bounds(close);
            assert_eq!(rect.right(), size::WINDOW_WIDTH - space::X2, "{system:?}");
            assert_eq!(rect.width(), size::BUTTON_SMALL, "{system:?}");
            let name = bounds(app_name_node(&tree, &strings).expect("no name"));
            assert_eq!(name.left(), space::X4, "{system:?}");
            assert!(name.right() <= rect.left(), "{system:?}");
        }
    }

    #[test]
    fn the_close_button_is_a_tab_stop_and_enter_activates_it() {
        for system in [System::Windows, System::Linux] {
            let strings = english(system);
            let ctx = themed();
            bar(&ctx, Vec::new(), system, &strings);
            // The Settings and Help buttons come first.
            bar(&ctx, key(Key::Tab), system, &strings);
            bar(&ctx, key(Key::Tab), system, &strings);
            let (tree, _) = bar(&ctx, key(Key::Tab), system, &strings);
            assert_eq!(focused(&tree), Some(strings.label(CLOSE_ID)));
            let (_, output) = bar(&ctx, key(Key::Enter), system, &strings);
            assert!(output.close_clicked, "{system:?}");
            assert!(!output.settings_clicked, "{system:?}");
        }
    }

    #[test]
    fn the_main_bar_has_the_settings_button_before_close() {
        for system in SYSTEMS {
            let strings = english(system);
            let ctx = themed();
            let (tree, _) = bar(&ctx, Vec::new(), system, &strings);
            let settings = tree.named(&strings.label(SETTINGS_ID));
            let settings = settings.expect("no Settings button");
            assert_eq!(settings.role(), Role::Button, "{system:?}");
            let rect = bounds(settings);
            assert_eq!(rect.width(), size::BUTTON_SMALL, "{system:?}");
            let name = bounds(app_name_node(&tree, &strings).expect("no name"));
            assert!(name.right() <= rect.left(), "{system:?}");
            // Help sits between Settings and Close, or between Settings and
            // the edge on macOS.
            let help = bounds(tree.named(&strings.label(HELP_ID)).expect("no Help"));
            assert_eq!(rect.right() + space::X2, help.left(), "{system:?}");
            match tree.named(&strings.label(CLOSE_ID)).map(bounds) {
                Some(close) => assert_eq!(help.right() + space::X2, close.left(), "{system:?}"),
                None => assert_eq!(help.right(), size::WINDOW_WIDTH - space::X2, "{system:?}"),
            }
            assert!(tree.named(&strings.label(BACK_ID)).is_none(), "{system:?}");
            // Settings is the first Tab stop; Enter activates it.
            let (tree, _) = bar(&ctx, key(Key::Tab), system, &strings);
            assert_eq!(focused(&tree), Some(strings.label(SETTINGS_ID)));
            let (_, output) = bar(&ctx, key(Key::Enter), system, &strings);
            assert!(
                output.settings_clicked && !output.close_clicked,
                "{system:?}"
            );
        }
    }

    /// ui-spec 4.3: Settings, Help, then Close (Windows and Linux), left to
    /// right; each a named button, Tab reaching them in that order, Enter
    /// on Help reporting Help alone.
    #[test]
    fn the_main_bar_has_settings_then_help_then_close() {
        for system in SYSTEMS {
            let strings = english(system);
            let ctx = themed();
            let (tree, _) = bar(&ctx, Vec::new(), system, &strings);
            let mut ids = vec![SETTINGS_ID, HELP_ID];
            if system != System::Macos {
                ids.push(CLOSE_ID);
            }
            let lefts: Vec<f32> = ids
                .iter()
                .map(|id| {
                    let node = tree.named(&strings.label(id)).expect("a button");
                    assert_eq!(node.role(), Role::Button, "{system:?} {id}");
                    bounds(node).left()
                })
                .collect();
            assert!(lefts.is_sorted(), "{system:?}: {lefts:?}");
            for id in &ids {
                let (tree, _) = bar(&ctx, key(Key::Tab), system, &strings);
                assert_eq!(focused(&tree), Some(strings.label(id)), "{system:?}");
                if *id == HELP_ID {
                    let (_, output) = bar(&ctx, key(Key::Enter), system, &strings);
                    let others = output.settings_clicked || output.close_clicked;
                    assert!(output.help_clicked && !others, "{system:?}");
                }
            }
        }
    }

    #[test]
    fn the_sub_bar_has_no_help_button() {
        for system in SYSTEMS {
            let strings = english(system);
            let kind = Bar::Sub { title: "Help" };
            let (tree, _) = sub_bar(&themed(), Vec::new(), system, &strings, kind);
            let buttons: Vec<_> = tree
                .nodes
                .iter()
                .filter(|node| node.role() == Role::Button)
                .map(|node| node.label().map(str::to_owned))
                .collect();
            assert!(
                !buttons.contains(&Some(strings.label(HELP_ID))),
                "{system:?}"
            );
            assert!(
                buttons.contains(&Some(strings.label(BACK_ID))),
                "{system:?}"
            );
        }
    }

    /// Each bar button paints its Lucide icon in an 18-pt box on the
    /// button's centre, in `fg-neutral`, which is opaque in both themes
    /// (the round ends lie over the line and would darken a translucent
    /// one).
    #[test]
    fn the_bar_buttons_paint_their_icons_in_fg_neutral_in_both_themes() {
        use crate::window::icons::{self, Icon};
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            let colour = tokens::palette(theme).fg_neutral.color32();
            assert_eq!(colour.a(), 255, "{theme:?}");
            for system in SYSTEMS {
                let strings = english(system);
                let ctx = themed();
                ctx.set_theme(theme);
                let (main, _) = bar(&ctx, Vec::new(), system, &strings);
                let title = "Settings";
                let (sub, _) = sub_bar(&ctx, Vec::new(), system, &strings, Bar::Sub { title });
                let mut wanted = vec![
                    (&main, SETTINGS_ID, Icon::Settings),
                    (&main, HELP_ID, Icon::Help),
                    (&sub, BACK_ID, Icon::Back),
                ];
                if system != System::Macos {
                    wanted.push((&main, CLOSE_ID, Icon::Close));
                    wanted.push((&sub, CLOSE_ID, Icon::Close));
                }
                for (tree, id, icon) in wanted {
                    let node = tree.named(&strings.label(id)).expect("a button");
                    let centre = bounds(node).center();
                    assert!(
                        icons::is_painted(tree, icon, centre, 18.0, colour),
                        "{theme:?} {system:?} {id}"
                    );
                }
            }
        }
    }

    /// With three buttons the pseudo-locale's app name is laid out in the
    /// room the bar leaves it: not cut, and ending before Settings.
    #[test]
    fn the_pseudo_app_name_is_whole_and_ends_before_settings_with_three_buttons() {
        for system in SYSTEMS {
            let strings = Strings::for_system(Locale::Pseudo, system);
            let name = strings.label(APP_NAME_ID);
            let (tree, _) = bar(&themed(), Vec::new(), system, &strings);
            assert_eq!(elided(&tree, &name), [false], "{system:?}");
            let settings = tree.named(&strings.label(SETTINGS_ID)).map(bounds);
            let shown = app_name_node(&tree, &strings).map(bounds).expect("a name");
            assert!(
                shown.right() <= settings.expect("Settings").left(),
                "{system:?}"
            );
        }
    }

    #[test]
    fn the_sub_bar_has_back_then_title_and_no_settings_button() {
        for system in SYSTEMS {
            let strings = english(system);
            let ctx = themed();
            let kind = Bar::Sub { title: "Settings" };
            let (tree, _) = sub_bar(&ctx, Vec::new(), system, &strings, kind);
            // No Settings button; the title, a heading, carries the same
            // name.
            let settings = strings.label(SETTINGS_ID);
            let button = tree
                .nodes
                .iter()
                .find(|node| node.role() == Role::Button && node.label() == Some(&settings));
            assert!(button.is_none(), "{system:?}");
            let named: Vec<Role> = tree
                .nodes
                .iter()
                .filter(|node| node.label() == Some("Settings"))
                .map(|node| node.role())
                .collect();
            assert_eq!(named, [Role::Heading], "{system:?}");
            let back = tree.named(&strings.label(BACK_ID)).expect("no back button");
            assert_eq!(back.role(), Role::Button, "{system:?}");
            let back = bounds(back);
            let leading = match system {
                System::Macos => MAC_BUTTONS_INSET,
                System::Windows | System::Linux => space::X2,
            };
            assert_eq!(back.left(), leading, "{system:?}");
            // A sub-screen's title is a heading: its text is its name.
            let title = tree
                .nodes
                .iter()
                .find(|node| node.label() == Some("Settings"));
            let title = bounds(title.expect("no title"));
            assert_eq!(title.left(), back.right() + space::X2, "{system:?}");
            let close = tree.named(&strings.label(CLOSE_ID)).map(bounds);
            assert_eq!(close.is_some(), system != System::Macos, "{system:?}");
            if let Some(close) = close {
                assert!(title.right() <= close.left(), "{system:?}");
            }
            // Tab order: back, then Close.
            let (tree, _) = sub_bar(&ctx, key(Key::Tab), system, &strings, kind);
            assert_eq!(focused(&tree), Some(strings.label(BACK_ID)), "{system:?}");
            let (_, output) = sub_bar(&ctx, key(Key::Enter), system, &strings, kind);
            assert!(output.back_clicked && !output.close_clicked, "{system:?}");
            if system != System::Macos {
                let (tree, _) = sub_bar(&ctx, key(Key::Tab), system, &strings, kind);
                assert_eq!(focused(&tree), Some(strings.label(CLOSE_ID)), "{system:?}");
            }
        }
    }

    /// Back says it was clicked by the pointer only for a primary-button
    /// click: Enter on the focused button and an assistive technology's
    /// click activate it without the pointer.
    #[test]
    fn back_by_pointer_is_true_only_for_a_pointer_click() {
        for system in SYSTEMS {
            let strings = english(system);
            let ctx = themed();
            let kind = Bar::Sub { title: "Settings" };
            let (tree, _) = sub_bar(&ctx, Vec::new(), system, &strings, kind);
            let name = strings.label(BACK_ID);
            let at = tree
                .nodes
                .iter()
                .position(|node| node.label() == Some(&name));
            let at = at.unwrap_or_else(|| panic!("{system:?}: no Back"));
            let centre = bounds(&tree.nodes[at]).center();
            let target = tree.ids[at];
            let moved = vec![egui::Event::PointerMoved(centre)];
            sub_bar(&ctx, moved, system, &strings, kind);
            sub_bar(&ctx, vec![press(centre, true)], system, &strings, kind);
            let released = vec![press(centre, false)];
            let (_, output) = sub_bar(&ctx, released, system, &strings, kind);
            assert!(output.back_clicked && output.back_by_pointer, "{system:?}");

            let ctx = themed();
            sub_bar(&ctx, Vec::new(), system, &strings, kind);
            sub_bar(&ctx, key(Key::Tab), system, &strings, kind);
            let (_, output) = sub_bar(&ctx, key(Key::Enter), system, &strings, kind);
            assert!(output.back_clicked && !output.back_by_pointer, "{system:?}");

            let ctx = themed();
            sub_bar(&ctx, Vec::new(), system, &strings, kind);
            let assisted = vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Click,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: target,
                    data: None,
                },
            )];
            let (_, output) = sub_bar(&ctx, assisted, system, &strings, kind);
            assert!(output.back_clicked && !output.back_by_pointer, "{system:?}");
        }
    }

    /// The laid-out texts of `tree` whose text is `text`, and whether each
    /// was cut.
    fn elided(tree: &Tree, text: &str) -> Vec<bool> {
        let mut found = Vec::new();
        for clipped in &tree.shapes {
            if let egui::Shape::Text(shape) = &clipped.shape
                && shape.galley.job.text == text
            {
                found.push(shape.galley.elided);
            }
        }
        found
    }

    /// The pseudo-locale's titles fit whole; a title many times longer is
    /// cut with an ellipsis and still ends before Close (or before the
    /// bar's 16 pt margin on macOS).
    #[test]
    fn the_title_is_elided_in_the_pseudo_locale() {
        for system in SYSTEMS {
            let strings = Strings::for_system(Locale::Pseudo, system);
            let short = strings.label("settings-title");
            let long = short.repeat(8);
            for (text, cut) in [(short, false), (long, true)] {
                let kind = Bar::Sub { title: &text };
                let (tree, _) = sub_bar(&themed(), Vec::new(), system, &strings, kind);
                assert_eq!(elided(&tree, &text), [cut], "{system:?} {text}");
                let title = tree.nodes.iter().find(|node| node.label() == Some(&text));
                let title = bounds(title.expect("no title node"));
                let limit = tree
                    .named(&strings.label(CLOSE_ID))
                    .map_or(size::WINDOW_WIDTH - space::X4, |close| bounds(close).left());
                assert!(title.right() <= limit, "{system:?}: {title:?} past {limit}");
            }
        }
    }

    #[test]
    fn clicking_the_close_button_reports_it() {
        let strings = english(System::Windows);
        let ctx = themed();
        let (tree, output) = bar(&ctx, Vec::new(), System::Windows, &strings);
        assert!(!output.close_clicked);
        let close = tree.named(&strings.label(CLOSE_ID)).expect("no close");
        let mut clicked = false;
        click(&ctx, bounds(close).center(), |ui| {
            clicked |= top_bar(ui, System::Windows, &strings, Bar::Main).close_clicked;
        });
        assert!(clicked);
    }

    #[test]
    fn the_drag_area_is_not_a_tab_stop() {
        for system in SYSTEMS {
            let strings = english(system);
            let ctx = themed();
            bar(&ctx, Vec::new(), system, &strings);
            // The drag area is registered first: were it a Tab stop, it
            // would take the focus before the bar's first button.
            let (tree, _) = bar(&ctx, key(Key::Tab), system, &strings);
            assert_eq!(
                focused(&tree),
                Some(strings.label(SETTINGS_ID)),
                "{system:?}"
            );
        }
    }

    #[test]
    fn dragging_the_bar_moves_the_window_on_every_system() {
        for system in SYSTEMS {
            let strings = english(system);
            let ctx = themed();
            let at = pos2(size::WINDOW_WIDTH / 2.0, size::TOPBAR / 2.0);
            let end = at + vec2(40.0, 0.0);
            let mut sent = Vec::new();
            let mut steps = drag_from(at);
            let first = steps.len();
            steps.extend([vec![press(end, false)]]);
            steps.extend(drag_from(at));
            for (index, events) in steps.into_iter().enumerate() {
                sent.extend(commands(&ctx, events, |ui| {
                    top_bar(ui, system, &strings, Bar::Main);
                }));
                if index + 1 == first {
                    assert_eq!(starts(&sent), 1, "{system:?}: one drag, one move");
                }
            }
            assert_eq!(starts(&sent), 2, "{system:?}: the flag clears on release");
        }
    }

    /// A move to `at`, a press there, and two moves of 20 pt to the right,
    /// with no release: one pass each.
    fn drag_from(at: Pos2) -> Vec<Vec<egui::Event>> {
        vec![
            vec![egui::Event::PointerMoved(at)],
            vec![press(at, true)],
            vec![egui::Event::PointerMoved(at + vec2(20.0, 0.0))],
            vec![egui::Event::PointerMoved(at + vec2(40.0, 0.0))],
        ]
    }

    /// How many `StartDrag` commands `sent` holds.
    fn starts(sent: &[ViewportCommand]) -> usize {
        sent.iter()
            .filter(|command| **command == ViewportCommand::StartDrag)
            .count()
    }

    #[test]
    fn the_viewport_is_height_only() {
        for system in SYSTEMS {
            let viewport = viewport_of(system);
            let min = viewport.min_inner_size.expect("a minimum");
            let max = viewport.max_inner_size.expect("a maximum");
            assert_eq!(min.x, size::WINDOW_WIDTH, "{system:?}");
            assert_eq!(max.x, min.x, "{system:?}");
            assert!(max.y.is_finite() && max.y > min.y, "{system:?}");
            assert_eq!(
                viewport.inner_size,
                Some(vec2(size::WINDOW_WIDTH, tokens::WINDOW_HEIGHT))
            );
            assert_eq!(viewport.resizable, Some(true), "{system:?}");
        }
    }

    #[test]
    fn the_viewport_has_an_icon_on_every_system() {
        for system in SYSTEMS {
            let icon = viewport_of(system).icon.expect("an icon");
            if system == System::Macos {
                assert_eq!(*icon, egui::IconData::default());
            } else {
                assert_eq!((icon.width, icon.height), (256, 256), "{system:?}");
                assert_eq!(icon.rgba.len(), 256 * 256 * 4, "{system:?}");
            }
        }
    }

    #[test]
    fn only_the_mac_keeps_system_decorations() {
        let mac = viewport_of(System::Macos);
        assert_ne!(mac.decorations, Some(false));
        assert_ne!(mac.transparent, Some(true));
        assert_eq!(mac.fullsize_content_view, Some(true));
        assert_eq!(mac.titlebar_shown, Some(false));
        assert_eq!(mac.title_shown, Some(false));
        for system in [System::Windows, System::Linux] {
            let viewport = viewport_of(system);
            assert_eq!(viewport.decorations, Some(false), "{system:?}");
            assert_eq!(viewport.transparent, Some(true), "{system:?}");
            assert_ne!(viewport.fullsize_content_view, Some(true), "{system:?}");
        }
    }

    // MEASURING BRANCH, never merged: the window mode of
    // `GARIM_MEASURE_WINDOW`.
    const MODES: [WindowMode; 3] = [
        WindowMode::Default,
        WindowMode::Opaque,
        WindowMode::ClearOne,
    ];

    // MEASURING BRANCH, never merged.
    #[test]
    fn the_window_mode_is_read_from_its_value() {
        for value in [None, Some(""), Some("x"), Some("OPAQUE")] {
            assert_eq!(window_mode_of(value), WindowMode::Default, "{value:?}");
        }
        assert_eq!(window_mode_of(Some("opaque")), WindowMode::Opaque);
        assert_eq!(window_mode_of(Some("clear-one")), WindowMode::ClearOne);
    }

    // MEASURING BRANCH, never merged.
    #[test]
    fn only_the_opaque_mode_makes_the_windows_window_opaque_and_square() {
        let strings = english(System::Windows);
        for mode in MODES {
            let viewport = viewport_in(System::Windows, mode, &strings);
            let opaque = mode == WindowMode::Opaque;
            assert_eq!(viewport.decorations, Some(false), "{mode:?}");
            assert_eq!(viewport.transparent, Some(!opaque), "{mode:?}");
            let radius = if opaque { 0.0 } else { radius::R3 };
            assert_eq!(corner_radius_in(System::Windows, mode), radius, "{mode:?}");
        }
    }

    // MEASURING BRANCH, never merged.
    #[test]
    fn the_windows_clear_colour_follows_the_mode() {
        for visuals in [egui::Visuals::light(), egui::Visuals::dark()] {
            let mut fill = visuals.panel_fill.to_normalized_gamma_f32();
            fill[3] = 1.0;
            let clear = |mode| clear_colour(System::Windows, mode, &visuals);
            assert_eq!(clear(WindowMode::Default), [0.0; 4]);
            assert_eq!(clear(WindowMode::Opaque), fill);
            assert_eq!(clear(WindowMode::ClearOne), fill);
        }
    }

    // MEASURING BRANCH, never merged.
    #[test]
    fn macos_and_linux_ignore_the_window_mode() {
        let visuals = egui::Visuals::dark();
        let panel = visuals.panel_fill.to_normalized_gamma_f32();
        for system in [System::Macos, System::Linux] {
            let strings = english(system);
            let clear = if system == System::Macos {
                panel
            } else {
                [0.0; 4]
            };
            let radius = if system == System::Macos {
                0.0
            } else {
                radius::R3
            };
            let transparent = viewport_of(system).transparent;
            for mode in MODES {
                let viewport = viewport_in(system, mode, &strings);
                assert_eq!(viewport.transparent, transparent, "{system:?} {mode:?}");
                assert_eq!(clear_colour(system, mode, &visuals), clear, "{system:?}");
                assert_eq!(corner_radius_in(system, mode), radius, "{system:?}");
            }
            assert_eq!(window_mode(system), WindowMode::Default, "{system:?}");
        }
    }

    // MEASURING BRANCH, never merged: the two modes that draw a minimal page.
    const MINIMAL: [WindowMode; 2] = [WindowMode::Minimal, WindowMode::MinimalUndecorated];

    // MEASURING BRANCH, never merged.
    #[test]
    fn the_minimal_modes_are_read_from_their_values() {
        assert_eq!(window_mode_of(Some("minimal")), WindowMode::Minimal);
        assert_eq!(
            window_mode_of(Some("minimal-undecorated")),
            WindowMode::MinimalUndecorated
        );
        assert_eq!(window_mode_of(Some("Minimal")), WindowMode::Default);
        assert!(MINIMAL.iter().all(|mode| mode.is_minimal()));
        assert!(!MODES.iter().any(|mode| mode.is_minimal()));
    }

    // MEASURING BRANCH, never merged.
    #[test]
    fn the_minimal_modes_make_the_windows_window_opaque_and_square() {
        let strings = english(System::Windows);
        for (mode, decorated) in [
            (WindowMode::Minimal, true),
            (WindowMode::MinimalUndecorated, false),
        ] {
            let viewport = viewport_in(System::Windows, mode, &strings);
            assert_eq!(viewport.decorations, Some(decorated), "{mode:?}");
            assert_eq!(viewport.transparent, Some(false), "{mode:?}");
            assert_eq!(corner_radius_in(System::Windows, mode), 0.0, "{mode:?}");
            for visuals in [egui::Visuals::light(), egui::Visuals::dark()] {
                let mut fill = visuals.panel_fill.to_normalized_gamma_f32();
                fill[3] = 1.0;
                assert_eq!(clear_colour(System::Windows, mode, &visuals), fill);
            }
        }
    }

    // MEASURING BRANCH, never merged.
    #[test]
    fn macos_and_linux_ignore_the_minimal_modes() {
        let visuals = egui::Visuals::dark();
        for system in [System::Macos, System::Linux] {
            let strings = english(system);
            let plain = viewport_in(system, WindowMode::Default, &strings);
            let radius = corner_radius_in(system, WindowMode::Default);
            let clear = clear_colour(system, WindowMode::Default, &visuals);
            for mode in MINIMAL {
                let viewport = viewport_in(system, mode, &strings);
                assert_eq!(viewport.transparent, plain.transparent, "{system:?}");
                assert_eq!(viewport.decorations, plain.decorations, "{system:?}");
                assert_eq!(corner_radius_in(system, mode), radius, "{system:?}");
                assert_eq!(clear_colour(system, mode, &visuals), clear, "{system:?}");
            }
        }
    }

    // MEASURING BRANCH, never merged: each mode that clears winit's
    // undecorated-shadow flag, with the mode whose window it otherwise is.
    const NO_SHADOW: [(WindowMode, WindowMode); 2] = [
        (WindowMode::NoShadow, WindowMode::Default),
        (WindowMode::NoShadowOpaque, WindowMode::Opaque),
    ];

    // MEASURING BRANCH, never merged.
    #[test]
    fn the_no_shadow_modes_are_read_from_their_values() {
        assert_eq!(window_mode_of(Some("no-shadow")), WindowMode::NoShadow);
        assert_eq!(
            window_mode_of(Some("no-shadow-opaque")),
            WindowMode::NoShadowOpaque
        );
        assert_eq!(window_mode_of(Some("No-Shadow")), WindowMode::Default);
        assert!(NO_SHADOW.iter().all(|(mode, _)| mode.clears_shadow()));
        let mut others = MODES.iter().chain(MINIMAL.iter());
        assert!(!others.any(|mode| mode.clears_shadow()));
        assert!(!NO_SHADOW.iter().any(|(mode, _)| mode.is_minimal()));
    }

    // MEASURING BRANCH, never merged.
    #[test]
    fn the_no_shadow_modes_make_the_window_of_their_twin() {
        let visuals = egui::Visuals::dark();
        for system in [System::Windows, System::Macos, System::Linux] {
            let strings = english(system);
            for (mode, twin) in NO_SHADOW {
                let (viewport, expected) = (
                    viewport_in(system, mode, &strings),
                    viewport_in(system, twin, &strings),
                );
                let at = format!("{system:?} {mode:?}");
                assert_eq!(viewport.decorations, expected.decorations, "{at}");
                assert_eq!(viewport.transparent, expected.transparent, "{at}");
                let radius = corner_radius_in(system, twin);
                assert_eq!(corner_radius_in(system, mode), radius, "{at}");
                let clear = clear_colour(system, twin, &visuals);
                assert_eq!(clear_colour(system, mode, &visuals), clear, "{at}");
            }
        }
    }

    #[test]
    fn no_maximize_button_on_any_system() {
        for system in SYSTEMS {
            assert_eq!(
                viewport_of(system).maximize_button,
                Some(false),
                "{system:?}"
            );
        }
    }

    #[test]
    fn the_bar_is_52_points_high_on_every_system() {
        for system in SYSTEMS {
            let strings = english(system);
            let mut rect = Rect::NOTHING;
            pass(&themed(), Vec::new(), |ui| {
                rect = ui
                    .scope(|ui| top_bar(ui, system, &strings, Bar::Main))
                    .response
                    .rect;
            });
            assert_eq!(rect.height(), size::TOPBAR, "{system:?}");
            assert_eq!(rect.width(), size::WINDOW_WIDTH, "{system:?}");
        }
    }

    #[test]
    fn the_resize_zones_exist_only_without_system_decorations() {
        for system in SYSTEMS {
            let ctx = themed();
            let mut sent = Vec::new();
            for (edge, direction) in [
                (1.0, ResizeDirection::North),
                (tokens::WINDOW_HEIGHT - 1.0, ResizeDirection::South),
            ] {
                let at = pos2(size::WINDOW_WIDTH / 2.0, edge);
                for events in [vec![egui::Event::PointerMoved(at)], vec![press(at, true)]] {
                    sent.extend(commands(&ctx, events, |ui| resize_zones(ui, system)));
                }
                sent.extend(commands(&ctx, vec![press(at, false)], |ui| {
                    resize_zones(ui, system);
                }));
                let resized = sent.contains(&ViewportCommand::BeginResize(direction));
                assert_eq!(resized, system != System::Macos, "{system:?} {direction:?}");
            }
        }
    }

    #[test]
    fn a_press_in_the_middle_starts_no_resize() {
        let ctx = themed();
        let at = pos2(size::WINDOW_WIDTH / 2.0, tokens::WINDOW_HEIGHT / 2.0);
        let mut sent = Vec::new();
        for events in [vec![egui::Event::PointerMoved(at)], vec![press(at, true)]] {
            sent.extend(commands(&ctx, events, |ui| {
                resize_zones(ui, System::Windows);
            }));
        }
        assert!(!sent.iter().any(moves), "{sent:?}");
    }

    /// Exactly one `[...]` unit of the pseudo-locale.
    fn one_unit(text: &str) -> bool {
        text.starts_with('[') && text.ends_with(']') && text.matches('[').count() == 1
    }

    #[test]
    fn every_bar_text_is_one_pseudo_unit_inside_the_window() {
        for system in SYSTEMS {
            let strings = Strings::for_system(Locale::Pseudo, system);
            let (tree, _) = bar(&themed(), Vec::new(), system, &strings);
            let mut texts = 0;
            for node in &tree.nodes {
                for text in [node.label(), node.value()].into_iter().flatten() {
                    assert!(one_unit(text), "{system:?} {text:?}");
                    let area = bounds(node);
                    let inside = area.left() >= 0.0 && area.right() <= size::WINDOW_WIDTH;
                    assert!(inside, "{system:?} {text:?} {area:?}");
                    texts += 1;
                }
            }
            let expected = if system == System::Macos { 3 } else { 4 };
            assert_eq!(texts, expected, "{system:?}");
        }
    }

    #[test]
    fn the_title_is_the_app_name_in_the_locale() {
        for (locale, title) in [(Locale::En, "Garim"), (Locale::Ko, "가림")] {
            for system in SYSTEMS {
                let strings = Strings::for_system(locale, system);
                let viewport = viewport(system, &strings);
                assert_eq!(viewport.title.as_deref(), Some(title), "{system:?}");
                assert_eq!(viewport.app_id.as_deref(), Some(APP_ID), "{system:?}");
            }
        }
    }

    #[test]
    fn the_bar_exposes_no_clickable_node_but_its_buttons() {
        use egui::accesskit::Action;
        for system in SYSTEMS {
            let strings = english(system);
            for (kind, first) in [
                (Bar::Main, &[SETTINGS_ID, HELP_ID][..]),
                (Bar::Sub { title: "Settings" }, &[BACK_ID][..]),
            ] {
                let (tree, _) = sub_bar(&themed(), Vec::new(), system, &strings, kind);
                let mut clickable: Vec<_> = tree
                    .nodes
                    .iter()
                    .filter(|node| node.supports_action(Action::Click))
                    .map(|node| node.label().map(str::to_owned))
                    .collect();
                clickable.sort();
                let mut expected: Vec<_> = first.iter().map(|id| Some(strings.label(id))).collect();
                if system != System::Macos {
                    expected.push(Some(strings.label(CLOSE_ID)));
                }
                expected.sort();
                assert_eq!(clickable, expected, "{system:?} {kind:?}");
            }
        }
    }

    /// The viewport commands of passes of the bar and the resize zones, as
    /// the window draws them, one pass per entry of `steps`.
    fn bar_and_zones(system: System, steps: Vec<Vec<egui::Event>>) -> (Vec<ViewportCommand>, bool) {
        let strings = english(system);
        let ctx = themed();
        let mut sent = Vec::new();
        let mut closed = false;
        for events in steps {
            sent.extend(commands(&ctx, events, |ui| {
                closed |= top_bar(ui, system, &strings, Bar::Main).close_clicked;
                resize_zones(ui, system);
            }));
        }
        (sent, closed)
    }

    #[test]
    fn a_double_click_on_the_bar_sends_no_viewport_command() {
        let at = pos2(size::WINDOW_WIDTH / 2.0, size::TOPBAR / 2.0);
        for system in SYSTEMS {
            let steps = vec![
                vec![egui::Event::PointerMoved(at)],
                vec![press(at, true)],
                vec![press(at, false)],
                vec![press(at, true)],
                vec![press(at, false)],
            ];
            let (sent, _) = bar_and_zones(system, steps);
            let sent: Vec<_> = sent.into_iter().filter(moves).collect();
            assert!(sent.is_empty(), "{system:?}: {sent:?}");
        }
    }

    #[test]
    fn a_press_on_the_top_edge_resizes_and_does_not_drag() {
        let edge = pos2(210.0, 2.0);
        let steps = vec![
            vec![egui::Event::PointerMoved(edge)],
            vec![press(edge, true)],
            vec![egui::Event::PointerMoved(edge + vec2(0.0, 20.0))],
            vec![egui::Event::PointerMoved(edge + vec2(0.0, 40.0))],
            vec![press(edge + vec2(0.0, 40.0), false)],
        ];
        let (sent, _) = bar_and_zones(System::Windows, steps);
        assert!(sent.contains(&ViewportCommand::BeginResize(ResizeDirection::North)));
        assert!(!sent.contains(&ViewportCommand::StartDrag), "{sent:?}");
        // The close button's top row, just below the zone.
        let close = size::WINDOW_WIDTH - space::X2 - size::BUTTON_SMALL / 2.0;
        let top_row = pos2(close, (size::TOPBAR - size::BUTTON_SMALL) / 2.0 + 0.5);
        let steps = vec![
            vec![egui::Event::PointerMoved(top_row)],
            vec![press(top_row, true)],
            vec![press(top_row, false)],
        ];
        let (sent, closed) = bar_and_zones(System::Windows, steps);
        assert!(closed);
        assert!(!sent.iter().any(moves), "{sent:?}");
    }

    /// A drag of the bar whose release the system's move swallowed, then a
    /// second press and drag at `second`: the `StartDrag` commands of all.
    fn after_a_lost_release(system: System, second: Pos2) -> usize {
        let on_bar = pos2(size::WINDOW_WIDTH / 2.0, size::TOPBAR / 2.0);
        let mut steps = drag_from(on_bar);
        steps.extend(drag_from(second));
        starts(&bar_and_zones(system, steps).0)
    }

    #[test]
    fn a_drag_after_a_lost_release_moves_only_from_the_bar() {
        for system in SYSTEMS {
            let below = after_a_lost_release(system, pos2(210.0, 300.0));
            assert_eq!(
                below, 1,
                "{system:?}: a drag below the bar moved the window"
            );
            // The recovery: a new press on the bar moves it again.
            let on_bar = after_a_lost_release(system, pos2(100.0, size::TOPBAR / 2.0));
            assert_eq!(on_bar, 2, "{system:?}");
        }
    }

    #[test]
    fn a_drag_from_the_close_button_neither_moves_nor_closes() {
        for system in [System::Windows, System::Linux] {
            let centre = pos2(
                size::WINDOW_WIDTH - space::X2 - size::BUTTON_SMALL / 2.0,
                size::TOPBAR / 2.0,
            );
            let left = centre - vec2(20.0, 0.0);
            let steps = vec![
                vec![egui::Event::PointerMoved(centre)],
                vec![press(centre, true)],
                vec![egui::Event::PointerMoved(left)],
                vec![press(left, false)],
            ];
            let (sent, closed) = bar_and_zones(system, steps);
            assert!(!closed, "{system:?}");
            assert!(!sent.iter().any(moves), "{system:?}: {sent:?}");
        }
    }
}
