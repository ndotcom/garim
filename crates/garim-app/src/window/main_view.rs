// SPDX-License-Identifier: GPL-3.0-or-later
//! The preview block of the main window: the 16:9 frame with the picture or
//! its placeholder, the state badge at its top left, the strip along its
//! bottom edge, or the permission panel in place of the picture
//! (`docs/ui-spec.md` sections 4, 6 and 8; `design/components.css`
//! `.media`, `.badge.solid`, `.iconbtn`, `.btn.solid.s`, `.callout.warning`).
//!
//! Invariants:
//! - What is drawn comes from one [`PassOutput`]: its texture only for
//!   [`Picture::Preview`], filling the frame with UV (0,0)-(1,1), shown as
//!   sent, not mirrored.
//! - The strip lies inside the frame and grows upward as far as its text
//!   needs; its text is never cut. The block's height never depends on
//!   whether a strip is shown.
//! - The badge is one row; only an application name too long for the
//!   frame can be cut there, with an ellipsis.
//! - Text drawn on the picture sits on a fill that does not depend on what
//!   the picture shows enough to lose it: the badge is opaque; the strip is
//!   black at a fixed opacity under white text, which holds its contrast
//!   over a white picture (the contrast table measures that case).
//! - The accessibility tree carries formatted strings only: the frame is one
//!   `Image` node with no name or value of its own, labelled by the badge's
//!   node and the strip's (for a panel: its title's and body's), as egui
//!   relates a widget to its label (`Response::labelled_by`); no pixel, and
//!   no string is built from two messages. The 다시 시도 and 카메라 설정
//!   열기 buttons are nodes of their own, not among the frame's labels.
//! - Of the rows' actions two are drawn: [`Action::TryAgain`], as a button
//!   at the strip's trailing end, and [`Action::OpenCameraSettings`], where
//!   the system has a camera settings page
//!   ([`crate::platform::camera_settings_page`]: macOS and Windows), as the
//!   same button under the permission panel's body, the
//!   three centred as one group; neither takes the focus by itself.
//! - The notice row of Garim's own update (Windows) is drawn only while
//!   the facts carry it, over no panel, and only where it has room between
//!   the badge and the strip; its sentence is a polite label among the
//!   frame's labels, its button a node of its own made before the strip's
//!   control, and nothing of it takes the focus. What
//!   the other action opens belongs to a later step. Only a strip with
//!   다시 시도 changes its layout: its row is at least the button's height,
//!   and the text wraps beside it.

use std::sync::Arc;

use egui::accesskit::Live;
use egui::epaint::RectShape;
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Color32, CornerRadius, FontSelection, Galley, Id, Margin, Painter, Pos2, Rect, Role,
    Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, WidgetInfo, WidgetText, pos2, vec2,
};

use crate::i18n::Strings;
use crate::platform::System;
use crate::theme::fonts;
use crate::theme::tokens::{self, Palette, TextToken, radius, size, space};
use crate::view_model::{Action, Picture, STRIP_CLOSE_ID, StateView, Tone, strip_can_close};
use crate::window::group::{focus_ring, pressed};
use crate::window::icons::{self, Icon};
use crate::window::pass::PassOutput;

/// What the user did in the preview block on this pass.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct MainOutput {
    /// The strip's close button was activated (click, Enter or Space).
    pub strip_closed: bool,
    /// 다시 시도 was pressed: a primary click, an assistive client's click,
    /// or a first press of Enter or Space while it has the focus (a held
    /// key's repeats do not count).
    pub try_again: bool,
    /// The permission panel's 카메라 설정 열기 was pressed, as 다시 시도 is.
    pub open_camera_settings: bool,
    /// The strip's 카메라 선택 was pressed, as 다시 시도 is.
    pub choose_camera: bool,
    /// The notice row of Garim's own update (Windows) was drawn in this
    /// pass.
    pub notice_drawn: bool,
    /// The notice row's "Skip this version" was pressed, as 다시 시도 is.
    pub skip_pressed: bool,
    /// The notice row would have room between the badge and the strip (or
    /// the preview's bottom): answered on every pass, with or without a
    /// notice.
    pub notice_room: bool,
    /// The preview shows no panel of its own (the permission panel), so the
    /// picture's place is free for the notice row.
    pub picture_place_free: bool,
}

/// The notice row's sentence; takes `$version`.
pub(crate) const NOTICE_ID: &str = "about-update-notice";
/// The notice row's button.
pub(crate) const NOTICE_SKIP_ID: &str = "about-update-notice-skip";

/// Draws the preview block for one pass on `system`: the frame with the
/// pass's picture or its placeholder, the badge, the strip (when the pass
/// shows it), or the permission panel. The texture is drawn only when the
/// view's picture is [`Picture::Preview`]; without one the placeholder fill
/// is drawn. The panel's 카메라 설정 열기 is drawn where the system has a
/// camera settings page ([`crate::platform::camera_settings_page`]: macOS and
/// Windows).
pub fn main_view(ui: &mut Ui, shown: &PassOutput, system: System, strings: &Strings) -> MainOutput {
    let palette = tokens::palette(ui.ctx().theme());
    let side = space::X4 as i8;
    egui::Frame::NONE
        .fill(palette.bg_layer_default.color32())
        .inner_margin(Margin::symmetric(side, 0))
        .show(ui, |ui| preview_frame(ui, shown, system, strings))
        .inner
}

fn preview_frame(ui: &mut Ui, shown: &PassOutput, system: System, strings: &Strings) -> MainOutput {
    let view = &shown.view;
    let palette = tokens::palette(ui.ctx().theme());
    let width = ui.available_width();
    let (rect, frame) = ui.allocate_exact_size(vec2(width, width * 9.0 / 16.0), Sense::hover());
    let texture = shown
        .texture
        .as_ref()
        .filter(|_| matches!(view.picture, Picture::Preview { .. }));
    fill(ui, rect, texture, &view.picture, palette);
    let mut labels = Vec::with_capacity(4);
    let panel_shown = matches!(view.picture, Picture::Panel { .. });
    let opened = panel_part(ui, (rect, view, system), strings, palette, &mut labels);
    let (badge_id, badge_rect) = badge(ui, rect, &strings.text(&view.badge), view.tone, palette);
    labels.insert(0, badge_id);
    let strip = view.strip().filter(|_| shown.strip_shown).map(|message| {
        let trailing = trailing_for(ui, view, strings, palette);
        strip_layout(ui, rect, strings.text(message), trailing, palette)
    });
    // Created before the strip's control, so Tab reaches the row's button
    // first; the strip's measure is taken first, so the row knows its room.
    let floor = strip
        .as_ref()
        .map_or(rect.bottom(), |strip| strip.rect.top());
    let place = (rect, badge_rect, floor, !panel_shown);
    let notice = shown.facts.update_notice;
    let output = notice_part(ui, place, notice, strings, palette, &mut labels);
    let mut output = strip_part(ui, strip, output, strings, palette, &mut labels);
    output.open_camera_settings = opened;
    frame.widget_info(|| WidgetInfo::new(Role::Image));
    labels
        .into_iter()
        .fold(frame, |frame, label| frame.labelled_by(label));
    output
}

/// The permission panel's part of the preview `frame`, when `view` shows
/// it: its title and body, added to `labels`, and on `system` its button.
/// Whether the button was pressed.
fn panel_part(
    ui: &Ui,
    (frame, view, system): (Rect, &StateView, System),
    strings: &Strings,
    palette: &Palette,
    labels: &mut Vec<Id>,
) -> bool {
    let Picture::Panel { title, body } = view.picture else {
        return false;
    };
    let (title, body) = (strings.label(title), strings.label(body));
    let button = panel_button(ui, view, system, strings, palette);
    let (ids, pressed) = panel(ui, frame, (&title, &body), button, palette);
    labels.extend(ids);
    pressed
}

/// The strip's part of the preview, drawn from its measure when it is
/// shown, after the notice row (so the row's button comes first in Tab
/// order): its sentence added to `labels`, and what was activated on it
/// set in `output`, which is returned.
fn strip_part(
    ui: &Ui,
    strip: Option<StripLayout>,
    output: MainOutput,
    strings: &Strings,
    palette: &Palette,
    labels: &mut Vec<Id>,
) -> MainOutput {
    let Some(strip) = strip else {
        return output;
    };
    let (label, strip_output) = strip_paint(ui, strip, strings, palette);
    labels.push(label);
    MainOutput {
        strip_closed: strip_output.strip_closed,
        try_again: strip_output.try_again,
        choose_camera: strip_output.choose_camera,
        ..output
    }
}

/// The notice row's part of the preview `frame`, under `badge`, above
/// `floor` (the strip's top or the frame's bottom), where the picture's
/// place is `free` (no panel): whether the row has room, answered on every
/// pass, and the row itself for `notice`'s version when it has room and the
/// place is free, its sentence added to `labels`. Returns the output's
/// notice fields; the others are left at their defaults. The strip's
/// sentences are assumed not to reach the row's place at the window's
/// width; for the sentence that an announced update was not installed,
/// `the_not_installed_strip_leaves_the_notice_its_room_at_the_windows_width`
/// pins it.
fn notice_part(
    ui: &Ui,
    (frame, badge, floor, free): (Rect, Rect, f32, bool),
    notice: Option<crate::updater::Version>,
    strings: &Strings,
    palette: &Palette,
    labels: &mut Vec<Id>,
) -> MainOutput {
    let row = NoticeRow::layout(ui, frame, badge, strings, palette);
    let room = row.fits_above(floor);
    let mut output = MainOutput {
        notice_room: room,
        picture_place_free: free,
        ..MainOutput::default()
    };
    if let Some(version) = notice.filter(|_| room && free) {
        let text = strings.install_line(NOTICE_ID, &version);
        let (label, pressed) = row.paint(ui, &text, palette);
        labels.push(label);
        output.notice_drawn = true;
        output.skip_pressed = pressed;
    }
    output
}

/// The frame's fill: the texture (UV (0,0)-(1,1), clipped to the rounded
/// frame), the panel's background, or the placeholder.
fn fill(
    ui: &Ui,
    rect: Rect,
    texture: Option<&TextureHandle>,
    picture: &Picture,
    palette: &Palette,
) {
    let corners = CornerRadius::same(radius::R3 as u8);
    let painter = ui.painter();
    match (texture, picture) {
        (Some(texture), _) => {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            let shape = RectShape::filled(rect, corners, Color32::WHITE);
            painter.add(shape.with_texture(texture.id(), uv));
        }
        (None, Picture::Panel { .. }) => {
            painter.rect_filled(rect, corners, palette.bg_warning_weak.color32());
        }
        (None, _) => {
            painter.rect_filled(rect, corners, palette.palette_gray_300.color32());
        }
    }
}

/// How a text is laid out.
struct Style<'a> {
    token: &'a TextToken,
    colour: Color32,
    width: f32,
    /// One row, cut with an ellipsis; otherwise as many rows as the text
    /// needs, never cut.
    one_row: bool,
    halign: Align,
}

/// `text` laid out in `style`. A one-row layout is cut with an ellipsis;
/// any other wraps and is never cut.
fn layout(ui: &Ui, text: &str, style: &Style<'_>) -> Arc<Galley> {
    let rich = WidgetText::from(fonts::rich(text, style.token).color(style.colour));
    let job = rich.into_layout_job(ui.style(), FontSelection::Default, Align::Min);
    let mut job: LayoutJob = Arc::unwrap_or_clone(job);
    job.wrap = if style.one_row {
        TextWrapping::truncate_at_width(style.width)
    } else {
        TextWrapping::wrap_at_width(style.width)
    };
    job.halign = style.halign;
    ui.painter().layout_job(job)
}

/// Paints `galley` at `pos` with `painter` and gives it an accessibility
/// node of `role` carrying `text`; returns the node's id.
fn text_node(
    ui: &Ui,
    painter: &Painter,
    (id, pos): (Id, Pos2),
    galley: Arc<Galley>,
    role: Role,
    text: &str,
) -> Id {
    let rect = galley.rect.translate(pos.to_vec2());
    painter.galley(pos, galley, Color32::PLACEHOLDER);
    let response = ui.interact(rect, id, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(role, true, text));
    response.id
}

/// `.badge.solid` at the frame's top left, 8 px in, one row; a polite
/// status node. Returns the node's id and the badge's rectangle.
fn badge(ui: &Ui, frame: Rect, text: &str, tone: Tone, palette: &Palette) -> (Id, Rect) {
    let (fill, colour) = match tone {
        Tone::Positive => (palette.bg_positive_solid, palette.fg_on_positive_solid),
        Tone::Warning => (palette.bg_warning_solid, palette.fg_on_warning_solid),
        Tone::Neutral => (palette.bg_neutral_solid, palette.fg_neutral_inverted),
    };
    let padding = vec2(space::X2, space::X1);
    let style = Style {
        token: &tokens::T2_MEDIUM,
        colour: colour.color32(),
        width: frame.width() - 2.0 * (space::X2 + padding.x),
        one_row: true,
        halign: Align::Min,
    };
    let galley = layout(ui, text, &style);
    let mut outer = galley.size() + 2.0 * padding;
    // `.badge`'s `min-height`; no token holds it.
    outer.y = outer.y.max(24.0);
    let rect = Rect::from_min_size(frame.min + vec2(space::X2, space::X2), outer);
    let corners = CornerRadius::same(radius::R1_5 as u8);
    ui.painter().rect_filled(rect, corners, fill.color32());
    let pos = pos2(
        rect.left() + padding.x,
        rect.center().y - galley.size().y / 2.0,
    );
    let key = ui.scope_id().with("garim-badge");
    let id = text_node(ui, ui.painter(), (key, pos), galley, Role::Status, text);
    ui.ctx()
        .accesskit_node_builder(id, |node| node.set_live(Live::Polite));
    (id, rect)
}

/// What the strip ends with. The close control never shares a strip with a
/// button: the rows that offer 다시 시도 or 카메라 선택 cannot be closed.
enum Trailing {
    Nothing,
    /// The close control, `.iconbtn`.
    Close,
    /// 다시 시도 or 카메라 선택: the action, its accessible name and its
    /// laid-out label.
    Button(Action, String, Arc<Galley>),
}

impl Trailing {
    /// The width it takes from the text's row, the gap before it included.
    fn width(&self) -> f32 {
        match self {
            Trailing::Nothing => 0.0,
            Trailing::Close => size::BUTTON_SMALL + space::X2,
            Trailing::Button(_, _, label) => button_size(label).x + space::X2,
        }
    }

    /// The least height of the strip's inner row.
    fn min_height(&self) -> f32 {
        match self {
            Trailing::Button(_, _, label) => button_size(label).y,
            Trailing::Nothing | Trailing::Close => 0.0,
        }
    }
}

/// What the strip of `view` ends with: the close control when it may be
/// closed (a notice's, the guide's sentence, the sentence that this copy
/// cannot update itself, or the one that an announced update was not
/// installed), 다시 시도 or 카메라 선택 when the row offers it. The view
/// model's other actions are not drawn on the strip (the panel draws its
/// own).
fn trailing_for(ui: &Ui, view: &StateView, strings: &Strings, palette: &Palette) -> Trailing {
    let own_close =
        view.guide_strip() || view.cannot_update_strip() || view.update_not_installed_strip();
    match view.action {
        _ if strip_can_close(view.row) || own_close => Trailing::Close,
        Some(action @ (Action::TryAgain | Action::ChooseCamera)) => {
            let name = strings.label(action.label_id());
            let colours = ButtonColours::on_picture_band(palette);
            let label = button_label(ui, &name, colours.text);
            Trailing::Button(action, name, label)
        }
        _ => Trailing::Nothing,
    }
}

/// The colours of a solid button: they depend on the ground it stands on.
#[derive(Clone, Copy)]
struct ButtonColours {
    fill: Color32,
    pressed: Color32,
    text: Color32,
}

impl ButtonColours {
    /// On the window's surfaces (the panel): the theme's inverted surface.
    fn on_surface(palette: &Palette) -> Self {
        Self {
            fill: palette.bg_neutral_solid.color32(),
            pressed: palette.bg_neutral_solid_pressed.color32(),
            text: palette.fg_neutral_inverted.color32(),
        }
    }

    /// On the picture band (the strip): light in both themes.
    fn on_picture_band(palette: &Palette) -> Self {
        Self {
            fill: palette.palette_static_white.color32(),
            pressed: palette.bg_on_picture_band_pressed.color32(),
            text: palette.palette_static_black.color32(),
        }
    }
}

/// A solid button's label in `colour`: one row at its full width, never
/// cut; the text beside or above it wraps instead (the window's width is
/// fixed).
fn button_label(ui: &Ui, name: &str, colour: Color32) -> Arc<Galley> {
    let style = Style {
        token: &tokens::T4_BOLD,
        colour,
        width: f32::INFINITY,
        one_row: false,
        halign: Align::Min,
    };
    layout(ui, name, &style)
}

/// The strip, measured and not yet drawn ([`strip_layout`]).
struct StripLayout {
    /// The band, along the frame's bottom edge.
    rect: Rect,
    text: String,
    galley: Arc<Galley>,
    /// The inner row's height: the text's, or the button's when taller.
    inner: f32,
    trailing: Trailing,
}

/// The strip along the frame's bottom edge, inside it, growing upward as
/// far as its text needs, with `trailing` at its end, measured only (no
/// widget): with 다시 시도 the inner row is at least the button's height
/// and a shorter text is centred on it; every other strip is as tall as
/// its text.
fn strip_layout(
    ui: &Ui,
    frame: Rect,
    text: String,
    trailing: Trailing,
    palette: &Palette,
) -> StripLayout {
    let style = Style {
        token: &tokens::T4_REGULAR,
        colour: palette.palette_static_white.color32(),
        width: frame.width() - 2.0 * space::X4 - trailing.width(),
        one_row: false,
        halign: Align::Min,
    };
    let galley = layout(ui, &text, &style);
    let inner = galley.size().y.max(trailing.min_height());
    let height = inner + 2.0 * space::X3;
    let rect = Rect::from_min_max(pos2(frame.left(), frame.bottom() - height), frame.max);
    StripLayout {
        rect,
        text,
        galley,
        inner,
        trailing,
    }
}

/// Draws the strip [`strip_layout`] measured. Returns the text node's id
/// and what was activated.
fn strip_paint(
    ui: &Ui,
    strip: StripLayout,
    strings: &Strings,
    palette: &Palette,
) -> (Id, MainOutput) {
    let StripLayout {
        rect,
        text,
        galley,
        inner,
        trailing,
    } = strip;
    let text_height = galley.size().y;
    let r3 = radius::R3 as u8;
    let corners = CornerRadius {
        nw: 0,
        ne: 0,
        sw: r3,
        se: r3,
    };
    ui.painter()
        .rect_filled(rect, corners, palette.bg_picture_band.color32());
    let pos = rect.min + vec2(space::X4, space::X3 + (inner - text_height) / 2.0);
    let key = ui.scope_id().with("garim-strip");
    let id = text_node(ui, ui.painter(), (key, pos), galley, Role::Label, &text);
    // Polite, as the badge: a strip that appears or changes (a bare face
    // sent, a camera lost) is announced without taking the focus. It stays
    // a label; the badge is the one status node.
    ui.ctx()
        .accesskit_node_builder(id, |node| node.set_live(Live::Polite));
    let mut output = MainOutput::default();
    match trailing {
        Trailing::Nothing => {}
        Trailing::Close => output.strip_closed = close_button(ui, rect, strings, palette),
        Trailing::Button(action, name, label) => {
            let pressed = strip_button(ui, rect, (action, &name, label), palette);
            match action {
                Action::ChooseCamera => output.choose_camera = pressed,
                _ => output.try_again = pressed,
            }
        }
    }
    (id, output)
}

/// The notice row of Garim's own update on Windows, measured: the
/// preview's width, `space::X2` under the badge, in the strip's look (the
/// picture band, white text, the strip's margins) with its button at the
/// trailing end, all four corners rounded.
struct NoticeRow {
    rect: Rect,
    /// The button's accessible name and laid-out label.
    skip: String,
    label: Arc<Galley>,
}

impl NoticeRow {
    /// The row under `badge` in `frame`. Its height is the button's plus
    /// the strip's margins above and below: the sentence is one row of
    /// `T4_REGULAR`, lower than the button, so the height needs no text and
    /// the room is known on every pass, with or without a notice.
    fn layout(ui: &Ui, frame: Rect, badge: Rect, strings: &Strings, palette: &Palette) -> Self {
        let skip = strings.label(NOTICE_SKIP_ID);
        let label = button_label(ui, &skip, ButtonColours::on_picture_band(palette).text);
        let height = button_size(&label).y + 2.0 * space::X3;
        let top = badge.bottom() + space::X2;
        let rect = Rect::from_min_size(pos2(frame.left(), top), vec2(frame.width(), height));
        Self { rect, skip, label }
    }

    /// Whether the row, `space::X2` clear of it, ends above `floor` (the
    /// strip's top, or the frame's bottom).
    fn fits_above(&self, floor: f32) -> bool {
        self.rect.bottom() + space::X2 <= floor
    }

    /// Draws the row with `text`, one row, beside its button: a polite
    /// label (announced, never focused) and a button that never takes the
    /// focus by itself. The label's id and whether the button was pressed.
    fn paint(self, ui: &Ui, text: &str, palette: &Palette) -> (Id, bool) {
        let Self { rect, skip, label } = self;
        let corners = CornerRadius::same(radius::R3 as u8);
        ui.painter()
            .rect_filled(rect, corners, palette.bg_picture_band.color32());
        let button = button_size(&label);
        let style = Style {
            token: &tokens::T4_REGULAR,
            colour: palette.palette_static_white.color32(),
            width: rect.width() - 2.0 * space::X4 - button.x - space::X2,
            one_row: true,
            halign: Align::Min,
        };
        let galley = layout(ui, text, &style);
        let pos = pos2(
            rect.left() + space::X4,
            rect.center().y - galley.size().y / 2.0,
        );
        let key = ui.scope_id().with("garim-notice");
        let id = text_node(ui, ui.painter(), (key, pos), galley, Role::Label, text);
        ui.ctx()
            .accesskit_node_builder(id, |node| node.set_live(Live::Polite));
        let min = pos2(
            rect.right() - space::X4 - button.x,
            rect.center().y - button.y / 2.0,
        );
        let key = ui.scope_id().with("garim-notice-skip");
        let at = Rect::from_min_size(min, button);
        let colours = ButtonColours::on_picture_band(palette);
        let pressed = solid_button(ui, (key, at), (&skip, label), colours, palette);
        (id, pressed)
    }
}

/// `.btn.s`'s box round `label`: padding 8 by 14, at least 36 high.
fn button_size(label: &Galley) -> Vec2 {
    // `.btn.s`'s horizontal padding; no token holds 14.
    let padding = vec2(14.0, space::X2);
    let outer = label.size() + 2.0 * padding;
    vec2(outer.x, outer.y.max(size::BUTTON_SMALL))
}

/// 다시 시도 or 카메라 선택 at the strip's trailing end, `space::X4` in (the
/// text's inset on the other side), vertically centred, each under its own
/// key. Whether it was pressed.
fn strip_button(
    ui: &Ui,
    strip: Rect,
    (action, name, label): (Action, &str, Arc<Galley>),
    palette: &Palette,
) -> bool {
    let size = button_size(&label);
    let min = pos2(
        strip.right() - space::X4 - size.x,
        strip.center().y - size.y / 2.0,
    );
    let rect = Rect::from_min_size(min, size);
    let name_of_key = match action {
        Action::ChooseCamera => "garim-strip-choose-camera",
        _ => "garim-strip-try-again",
    };
    let key = ui.scope_id().with(name_of_key);
    let colours = ButtonColours::on_picture_band(palette);
    solid_button(ui, (key, rect), (name, label), colours, palette)
}

/// `.btn.solid.s` at `rect` (the strip's 다시 시도; the panel's 카메라
/// 설정 열기 under its body): a focusable button with the accessible name
/// `name`, filled with `colours`' pressed fill while hovered or held (the
/// design system has no hover rule of its own), its focus ring the
/// controls'. It never takes the focus by itself. Whether it was pressed
/// ([`pressed`]).
fn solid_button(
    ui: &Ui,
    (key, rect): (Id, Rect),
    (name, label): (&str, Arc<Galley>),
    colours: ButtonColours,
    palette: &Palette,
) -> bool {
    let response = ui.interact(rect, key, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let fill = if response.hovered() || response.is_pointer_button_down_on() {
        colours.pressed
    } else {
        colours.fill
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(radius::R2 as u8), fill);
    painter.galley(
        rect.center() - label.size() / 2.0,
        label,
        Color32::PLACEHOLDER,
    );
    if response.has_focus() {
        focus_ring(painter, rect, radius::R2, palette);
    }
    pressed(ui, &response)
}

/// `.iconbtn` at the strip's right end: a focusable button named by
/// [`STRIP_CLOSE_ID`], its cross Lucide's `x` in an 18-pt box, white on the
/// picture band in both themes.
fn close_button(ui: &Ui, strip: Rect, strings: &Strings, palette: &Palette) -> bool {
    let side = size::BUTTON_SMALL;
    let centre = pos2(strip.right() - space::X2 - side / 2.0, strip.center().y);
    let rect = Rect::from_center_size(centre, vec2(side, side));
    let key = ui.scope_id().with("garim-strip-close");
    let response = ui.interact(rect, key, Sense::click());
    let label = strings.label(STRIP_CLOSE_ID);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    let painter = ui.painter();
    if response.has_focus() {
        let corners = CornerRadius::same(radius::R2 as u8);
        let ring = Stroke::new(2.0, palette.stroke_focus_ring.color32());
        painter.rect_stroke(rect, corners, ring, StrokeKind::Inside);
    }
    let white = palette.palette_static_white.color32();
    icons::paint(painter, Icon::Close, centre, CROSS_BOX, white);
    response.clicked()
}

/// The box the strip's cross is drawn in: the bar's icon box.
const CROSS_BOX: f32 = 18.0;

/// The gap between the panel's title and its body.
const TEXT_GAP: f32 = space::X1;

/// The gap between the panel's body and its button: three text gaps, so
/// the action stands apart from the text it follows. Status pages elsewhere
/// keep title and description close and set the action two to four times
/// further off (libadwaita 1.6.0: 12 and 36, compact 12 and 24; Shopify
/// Polaris: 6 and 16).
const ACTION_GAP: f32 = 3.0 * TEXT_GAP;

/// The panel's button, its accessible name and laid-out label: 카메라 설정
/// 열기 when the row offers it and the system has a camera settings page
/// Garim can open ([`crate::platform::camera_settings_page`]).
fn panel_button(
    ui: &Ui,
    view: &StateView,
    system: System,
    strings: &Strings,
    palette: &Palette,
) -> Option<(String, Arc<Galley>)> {
    let offered = view.action == Some(Action::OpenCameraSettings)
        && crate::platform::camera_settings_page(system);
    offered.then(|| {
        let name = strings.label(Action::OpenCameraSettings.label_id());
        let label = button_label(ui, &name, ButtonColours::on_surface(palette).text);
        (name, label)
    })
}

/// The panel's title, body and, when given, its button (name and label)
/// [`ACTION_GAP`] under the body: one group centred in the frame, the texts
/// clipped to it; the title's node is a heading. Returns the two text
/// nodes' ids and whether the button was pressed.
fn panel(
    ui: &Ui,
    frame: Rect,
    (title, body): (&str, &str),
    button: Option<(String, Arc<Galley>)>,
    palette: &Palette,
) -> ([Id; 2], bool) {
    let style = |token| Style {
        token,
        colour: palette.fg_warning_contrast.color32(),
        width: frame.width() - 2.0 * space::X4,
        one_row: false,
        halign: Align::Center,
    };
    let title_galley = layout(ui, title, &style(&tokens::T5_BOLD));
    let body_galley = layout(ui, body, &style(&tokens::T4_REGULAR));
    let size = button.as_ref().map(|(_, label)| button_size(label));
    let under = size.map_or(0.0, |size| ACTION_GAP + size.y);
    let total = title_galley.size().y + TEXT_GAP + body_galley.size().y + under;
    let mut y = frame.center().y - total / 2.0;
    let x = frame.center().x;
    let clipped = ui.painter().with_clip_rect(frame);
    let mut ids = [Id::NULL; 2];
    let texts = [
        (title_galley, title, Role::Heading),
        (body_galley, body, Role::Label),
    ];
    for (index, (galley, text, role)) in texts.into_iter().enumerate() {
        let height = galley.size().y;
        let key = (ui.scope_id().with(("garim-panel", index)), pos2(x, y));
        ids[index] = text_node(ui, &clipped, key, galley, role, text);
        y += height + TEXT_GAP;
    }
    let pressed = button.zip(size).is_some_and(|((name, label), size)| {
        let min = pos2(x - size.x / 2.0, y - TEXT_GAP + ACTION_GAP);
        let key = ui.scope_id().with("garim-panel-open-camera-settings");
        let rect = Rect::from_min_size(min, size);
        let colours = ButtonColours::on_surface(palette);
        solid_button(ui, (key, rect), (&name, label), colours, palette)
    });
    (ids, pressed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;
    use crate::view_model::{
        Action, Facts, Liveness, Readers, Row, StartFailure, StateView, one_view_per_row,
    };
    use crate::window::picture::{PictureFacts, PreviewTexture};
    use crate::window::test_support::{
        Tree, bounds, click, each_shape, frame, key, painted_texts, themed, whole_width,
    };
    use egui::accesskit::{Node, NodeId};
    use egui::epaint::Shape;
    use egui::{ColorImage, Galley, Key, TextureId, TextureOptions};
    use garim_core::{CaptureErrorKind, FaceLostSetting, PolicyOutput};
    use garim_vcam::SessionState;

    const BLUR: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    /// The shipped languages and the pseudo locale.
    const LOCALES: [Locale; Locale::SHIPPED.len() + 1] = {
        let mut all = [Locale::Pseudo; Locale::SHIPPED.len() + 1];
        let mut at = 0;
        while at < Locale::SHIPPED.len() {
            all[at] = Locale::SHIPPED[at];
            at += 1;
        }
        all
    };
    const SYSTEMS: [System; 3] = [System::Macos, System::Windows, System::Linux];

    /// A live loop whose covered picture an app reads.
    fn facts() -> Facts {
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
            background_note_leads: false,
            guide: false,
            cannot_update: false,
            update_not_installed: false,
            own_note: None,
            update_notice: None,
            replaced: crate::keeper::Replaced::default(),
            tray_unconfirmed: false,
            camera_end: crate::keeper::CameraEnd::NotAwaited,
        }
    }

    /// The view of `facts` with the camera group hidden, as most tests
    /// here need it.
    fn window_view(facts: &Facts) -> StateView {
        crate::view_model::window_view(facts, false)
    }

    fn covered() -> StateView {
        window_view(&facts())
    }

    fn blurred() -> StateView {
        window_view(&Facts {
            picture: Some(BLUR),
            ..facts()
        })
    }

    fn other_feeder() -> StateView {
        window_view(&Facts {
            session: SessionState::NotOwner,
            ..facts()
        })
    }

    fn permission() -> StateView {
        window_view(&Facts {
            capture_error: Some(CaptureErrorKind::Permission),
            ..facts()
        })
    }

    fn stopped() -> StateView {
        window_view(&Facts {
            liveness: Liveness::Stopped,
            ..facts()
        })
    }

    fn english() -> Strings {
        Strings::new(Locale::En)
    }

    fn pass(view: &StateView, texture: Option<&TextureHandle>, strip_shown: bool) -> PassOutput {
        PassOutput {
            view: view.clone(),
            strip_shown,
            texture: texture.cloned(),
            // The block draws from the view alone; the facts are the tray's.
            facts: facts(),
        }
    }

    /// One pass drawing `view`; the tree and what the block reported.
    fn draw(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        shown: &PassOutput,
        strings: &Strings,
    ) -> (Tree, MainOutput) {
        let mut output = MainOutput::default();
        let tree = frame(ctx, events, |ui| {
            output = main_view(ui, shown, strings.system(), strings);
        });
        (tree, output)
    }

    fn shown(view: &StateView, strings: &Strings) -> Tree {
        let strip = view.strip().is_some();
        draw(&themed(), Vec::new(), &pass(view, None, strip), strings).0
    }

    fn image(tree: &Tree) -> &Node {
        tree.of_role(Role::Image).expect("no image node")
    }

    /// The nodes that label the image node, in order.
    fn labels(tree: &Tree) -> Vec<&Node> {
        image(tree)
            .labelled_by()
            .iter()
            .map(|id| tree.node(*id).expect("a label node is missing"))
            .collect()
    }

    /// The text a label node carries: a label's value, else its name.
    fn text_of(node: &Node) -> Option<&str> {
        node.value().or(node.label())
    }

    fn texture(ctx: &egui::Context) -> TextureHandle {
        let image = ColorImage::filled([2, 2], Color32::RED);
        ctx.load_texture("test", image, TextureOptions::LINEAR)
    }

    /// The textured rectangles painted with `id`, with their UV.
    fn painted_with(tree: &Tree, id: TextureId) -> Vec<(Rect, Rect)> {
        let mut found = Vec::new();
        each_shape(tree, &mut |shape| match shape {
            Shape::Rect(rect) => {
                if let Some(brush) = rect.brush.as_ref().filter(|b| b.fill_texture_id == id) {
                    found.push((rect.rect, brush.uv));
                }
            }
            Shape::Mesh(mesh) => assert_ne!(mesh.texture_id, id, "the preview drawn as a mesh"),
            _ => {}
        });
        found
    }

    #[test]
    fn every_row_shows_its_badge_text() {
        let strings = english();
        for view in one_view_per_row() {
            let tree = shown(&view, &strings);
            let status = tree.of_role(Role::Status).expect("no status node");
            assert_eq!(status.label(), Some(strings.text(&view.badge).as_str()));
            assert_eq!(status.live(), Some(Live::Polite), "{:?}", view.row);
        }
    }

    /// The strip's sentence is a polite live region, a label (the badge
    /// keeps the one status role), in every row that shows a strip.
    #[test]
    fn the_strip_is_a_polite_live_region_in_every_row_that_shows_one() {
        let strings = english();
        let mut seen = 0;
        for view in one_view_per_row() {
            let Some(message) = view.strip() else {
                continue;
            };
            let sentence = strings.text(message);
            let tree = shown(&view, &strings);
            let node = tree
                .nodes
                .iter()
                .find(|node| text_of(node) == Some(sentence.as_str()))
                .unwrap_or_else(|| panic!("{:?}: no strip node", view.row));
            assert_eq!(node.role(), Role::Label, "{:?}", view.row);
            assert_eq!(node.live(), Some(Live::Polite), "{:?}", view.row);
            seen += 1;
        }
        assert!(seen > 0, "no row with a strip was visited");
    }

    #[test]
    fn the_badge_stays_the_only_status_node() {
        let strings = english();
        for view in one_view_per_row() {
            let tree = shown(&view, &strings);
            let statuses = tree.nodes.iter().filter(|node| node.role() == Role::Status);
            assert_eq!(statuses.count(), 1, "{:?}", view.row);
        }
    }

    /// The panel's title is a heading whose text is its name, not a value.
    #[test]
    fn the_permission_panels_title_is_a_heading() {
        let strings = english();
        let view = permission();
        let Picture::Panel { title, .. } = view.picture else {
            panic!("not a panel: {view:?}");
        };
        let title = strings.label(title);
        let tree = shown(&view, &strings);
        let heading = tree.of_role(Role::Heading).expect("no heading");
        assert_eq!(heading.label(), Some(title.as_str()));
        assert_eq!(heading.value(), None);
    }

    /// Each live node with its text, in one tree; a live node without text
    /// fails the test.
    fn live_nodes(tree: &Tree) -> Vec<(NodeId, String)> {
        tree.ids
            .iter()
            .zip(&tree.nodes)
            .filter(|(_, node)| node.live().is_some())
            .map(|(id, node)| {
                let text = text_of(node).unwrap_or_else(|| panic!("live without text: {node:?}"));
                (*id, text.to_owned())
            })
            .collect()
    }

    /// In every row the live nodes are exactly the badge (a status) and,
    /// when a strip is shown, its sentence (a label); nothing else, the
    /// image included, is live.
    #[test]
    fn only_the_badge_and_the_strip_are_live() {
        let strings = english();
        for view in one_view_per_row() {
            let tree = shown(&view, &strings);
            let live: Vec<&Node> = tree
                .nodes
                .iter()
                .filter(|node| node.live().is_some())
                .collect();
            let expected = 1 + usize::from(view.strip().is_some());
            assert_eq!(live.len(), expected, "{:?}: {live:?}", view.row);
            for node in live {
                let role = node.role();
                assert!(
                    matches!(role, Role::Status | Role::Label),
                    "{:?}: {role:?}",
                    view.row
                );
            }
        }
    }

    /// A view drawn twice gives its live nodes the same ids and texts, so
    /// an adapter has nothing to announce in the second pass.
    #[test]
    fn the_live_nodes_keep_their_id_and_text_between_passes() {
        let strings = english();
        let shown = pass(&blurred(), None, true);
        let ctx = themed();
        let (first, _) = draw(&ctx, Vec::new(), &shown, &strings);
        let (second, _) = draw(&ctx, Vec::new(), &shown, &strings);
        let first = live_nodes(&first);
        assert_eq!(first.len(), 2, "{first:?}");
        assert_eq!(first, live_nodes(&second));
    }

    /// Across a state change the badge and the strip are renamed in place,
    /// each once: the same two ids, each with its new text.
    #[test]
    fn a_state_change_renames_the_badge_and_the_strip_once() {
        let strings = english();
        let (before, after) = (blurred(), other_feeder());
        let ctx = themed();
        let (first, _) = draw(&ctx, Vec::new(), &pass(&before, None, true), &strings);
        let (second, _) = draw(&ctx, Vec::new(), &pass(&after, None, true), &strings);
        // Sorted: the tree's order is not the drawing order.
        let (mut first, mut second) = (live_nodes(&first), live_nodes(&second));
        first.sort_unstable();
        second.sort_unstable();
        let ids = |nodes: &[(NodeId, String)]| nodes.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        assert_eq!(ids(&first), ids(&second), "{first:?} {second:?}");
        let mut texts: Vec<String> = second.into_iter().map(|(_, text)| text).collect();
        texts.sort_unstable();
        let badge = strings.text(&after.badge);
        let sentence = strings.text(after.strip().expect("a strip"));
        let mut expected = [badge, sentence];
        expected.sort_unstable();
        assert_eq!(texts, expected);
        let old: Vec<&String> = first.iter().map(|(_, text)| text).collect();
        assert!(texts.iter().all(|text| !old.contains(&text)), "{old:?}");
    }

    /// A covered picture nobody reads, with the guide pending: the badge
    /// says the face is covered, the image is labelled by that badge and
    /// the guide's sentence, and the picture is painted.
    #[test]
    fn a_reader_less_covered_preview_reads_face_covered_and_the_guide() {
        let strings = english();
        let view = window_view(&Facts {
            readers: Readers::NoReader,
            guide: true,
            ..facts()
        });
        assert_eq!(view.row, Row::FaceCovered);
        assert!(view.guide_strip());
        let ctx = themed();
        let picture = texture(&ctx);
        let shown = pass(&view, Some(&picture), true);
        let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
        let found: Vec<_> = labels(&tree).into_iter().filter_map(text_of).collect();
        let badge = strings.label("state-badge-face-covered");
        let guide = strings.label(crate::view_model::GUIDE_STRIP_ID);
        assert_eq!(found, [badge.as_str(), guide.as_str()]);
        assert_eq!(painted_with(&tree, picture.id()).len(), 1, "no picture");
    }

    #[test]
    fn a_strip_is_drawn_only_when_shown() {
        let strings = english();
        let view = blurred();
        let sentence = strings.text(view.strip().expect("a strip"));
        let ctx = themed();
        let (tree, _) = draw(&ctx, Vec::new(), &pass(&view, None, true), &strings);
        assert!(tree.texts().contains(&sentence));
        let (tree, _) = draw(&ctx, Vec::new(), &pass(&view, None, false), &strings);
        assert!(!tree.texts().iter().any(|text| text.contains(&sentence)));
    }

    #[test]
    fn only_the_notice_guide_and_cannot_update_strips_have_a_close_button() {
        let strings = english();
        let close = strings.label(STRIP_CLOSE_ID);
        let mut closable = Vec::new();
        let (mut guides, mut cannot_update) = (0, 0);
        for view in one_view_per_row() {
            let tree = shown(&view, &strings);
            let button = tree.named(&close);
            let own_close = view.guide_strip()
                || view.cannot_update_strip()
                || view.update_not_installed_strip();
            if (strip_can_close(view.row) || own_close) && view.strip().is_some() {
                let role = button.map(Node::role);
                assert_eq!(role, Some(Role::Button), "{:?}", view.row);
                closable.push(view.row);
                guides += usize::from(view.guide_strip());
                cannot_update += usize::from(view.cannot_update_strip());
            } else {
                assert!(button.is_none(), "{:?}", view.row);
            }
        }
        assert!(closable.contains(&Row::OtherFeeder), "{closable:?}");
        assert!(closable.contains(&Row::NormalCameraInUse), "{closable:?}");
        assert!(guides > 0, "the guide's view was not visited");
        assert!(cannot_update > 0, "the cannot-update view was not visited");
    }

    /// A covered picture or nobody, read by no program, in a copy that
    /// cannot update itself.
    fn cannot_update_views() -> [StateView; 2] {
        let covered = Facts {
            readers: Readers::NoReader,
            cannot_update: true,
            ..facts()
        };
        let nobody = Facts {
            picture: Some(PolicyOutput::NoPerson),
            composed: Some(PolicyOutput::NoPerson),
            ..covered.clone()
        };
        [window_view(&covered), window_view(&nobody)]
    }

    #[test]
    fn the_cannot_update_strip_has_a_close_button() {
        let strings = english();
        let ctx = themed();
        let close = strings.label(STRIP_CLOSE_ID);
        for view in cannot_update_views() {
            assert!(view.cannot_update_strip(), "{:?}", view.row);
            let shown = pass(&view, None, true);
            let (tree, output) = draw(&ctx, Vec::new(), &shown, &strings);
            assert!(!output.strip_closed);
            let button = tree.named(&close).expect("no close");
            assert_eq!(button.role(), Role::Button, "{:?}", view.row);
            let mut closed = false;
            click(&ctx, bounds(button).center(), |ui| {
                closed |= main_view(ui, &shown, strings.system(), &strings).strip_closed;
            });
            assert!(closed, "{:?}", view.row);
        }
    }

    /// In every locale (the pseudo one too) and worded for every system, on
    /// both rows that carry it.
    #[test]
    fn the_cannot_update_strip_is_never_cut() {
        let ctx = themed();
        let mut measured = 0;
        for locale in LOCALES {
            for system in SYSTEMS {
                let strings = Strings::for_system(locale, system);
                for view in cannot_update_views() {
                    let case = format!("{locale:?} {system:?} {:?}", view.row);
                    assert!(view.cannot_update_strip(), "{case}");
                    let tree = draw(&ctx, Vec::new(), &pass(&view, None, true), &strings).0;
                    strip_fits(&tree, &view, &strings, &case);
                    measured += 1;
                }
            }
        }
        assert_eq!(measured, LOCALES.len() * SYSTEMS.len() * 2);
    }

    /// A covered picture or nobody, read by no program, after an announced
    /// update was not installed.
    fn not_installed_views() -> [StateView; 2] {
        let covered = Facts {
            readers: Readers::NoReader,
            update_not_installed: true,
            ..facts()
        };
        let nobody = Facts {
            picture: Some(PolicyOutput::NoPerson),
            composed: Some(PolicyOutput::NoPerson),
            ..covered.clone()
        };
        [window_view(&covered), window_view(&nobody)]
    }

    #[test]
    fn the_not_installed_strip_ends_with_the_close_control() {
        let strings = english();
        let ctx = themed();
        let close = strings.label(STRIP_CLOSE_ID);
        for view in not_installed_views() {
            assert!(view.update_not_installed_strip(), "{:?}", view.row);
            let shown = pass(&view, None, true);
            let (tree, output) = draw(&ctx, Vec::new(), &shown, &strings);
            assert!(!output.strip_closed);
            let button = tree.named(&close).expect("no close");
            assert_eq!(button.role(), Role::Button, "{:?}", view.row);
            let mut closed = false;
            click(&ctx, bounds(button).center(), |ui| {
                closed |= main_view(ui, &shown, strings.system(), &strings).strip_closed;
            });
            assert!(closed, "{:?}", view.row);
        }
    }

    /// Never cut, beside its close control, in every shipped language on
    /// both rows that carry it.
    #[test]
    fn the_sentence_fits_the_strip_in_every_language() {
        let ctx = themed();
        for locale in Locale::SHIPPED {
            let strings = Strings::for_system(locale, System::Windows);
            for view in not_installed_views() {
                let case = format!("{locale:?} {:?}", view.row);
                let tree = draw(&ctx, Vec::new(), &pass(&view, None, true), &strings).0;
                strip_fits(&tree, &view, &strings, &case);
            }
        }
    }

    /// The two sentences said while a chosen setting is replaced and Garim
    /// cannot confirm its tray icon: on the face-covered row with covering
    /// replaced, and on the blurred face-lost row with "show as is"
    /// replaced.
    fn tray_not_confirmed_views() -> [StateView; 2] {
        let covered = Facts {
            replaced: crate::keeper::Replaced {
                covering_off: true,
                show_as_is: false,
            },
            tray_unconfirmed: true,
            ..facts()
        };
        let blurred_policy = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        let blurred = Facts {
            picture: Some(blurred_policy),
            composed: Some(blurred_policy),
            replaced: crate::keeper::Replaced {
                covering_off: false,
                show_as_is: true,
            },
            ..covered.clone()
        };
        [window_view(&covered), window_view(&blurred)]
    }

    /// In every locale (the pseudo one too) and worded for every system.
    #[test]
    fn the_tray_not_confirmed_strips_are_never_cut() {
        let ctx = themed();
        let wanted = [
            crate::view_model::OFF_NOT_IN_EFFECT_STRIP_ID,
            crate::view_model::BLURRED_KEPT_STRIP_ID,
        ];
        let mut measured = 0;
        for locale in LOCALES {
            for system in SYSTEMS {
                let strings = Strings::for_system(locale, system);
                for (view, id) in tray_not_confirmed_views().into_iter().zip(wanted) {
                    let case = format!("{locale:?} {system:?} {:?}", view.row);
                    let strip = view.strip().map(crate::view_model::Message::id);
                    assert_eq!(strip, Some(id), "{case}");
                    let tree = draw(&ctx, Vec::new(), &pass(&view, None, true), &strings).0;
                    strip_fits(&tree, &view, &strings, &case);
                    measured += 1;
                }
            }
        }
        assert_eq!(measured, LOCALES.len() * SYSTEMS.len() * 2);
    }

    /// A pin (it passes without the change it guards): it fails if the
    /// sentence, or the strip's layout, grew until the strip reached the
    /// notice row's place at the window's width (a frame narrowed to 332 pt
    /// makes it fail). The notice row's room is read by the conditions of
    /// Garim's own start (`Rows::notice_room`): a sentence on the strip
    /// that grew into that room would keep a newer version's notice from
    /// rising. At the window's width, in every shipped language, the
    /// not-installed sentence with its close control leaves the room, as
    /// the same facts without it do.
    #[test]
    fn the_not_installed_strip_leaves_the_notice_its_room_at_the_windows_width() {
        let ctx = themed();
        let without = window_view(&Facts {
            readers: Readers::NoReader,
            ..facts()
        });
        for locale in Locale::SHIPPED {
            let strings = Strings::for_system(locale, System::Windows);
            for with in not_installed_views() {
                let case = format!("{locale:?} {:?}", with.row);
                let room = |view: &StateView| {
                    let (tree, output) = draw(&ctx, Vec::new(), &pass(view, None, true), &strings);
                    let frame = bounds(image(&tree)).width();
                    assert_eq!(frame, size::WINDOW_WIDTH - 2.0 * space::X4, "{case}");
                    output.notice_room
                };
                let (sentence, plain) = (room(&with), room(&without));
                assert!(sentence, "{case}");
                assert_eq!(sentence, plain, "{case}");
            }
        }
    }

    #[test]
    fn clicking_the_close_button_reports_it() {
        let strings = english();
        let shown = pass(&other_feeder(), None, true);
        let ctx = themed();
        let (tree, output) = draw(&ctx, Vec::new(), &shown, &strings);
        assert!(!output.strip_closed);
        let close = tree
            .named(&strings.label(STRIP_CLOSE_ID))
            .expect("no close");
        let mut closed = false;
        click(&ctx, bounds(close).center(), |ui| {
            closed |= main_view(ui, &shown, strings.system(), &strings).strip_closed;
        });
        assert!(closed);
    }

    #[test]
    fn the_close_button_is_a_tab_stop_and_enter_activates_it() {
        let strings = english();
        let shown = pass(&other_feeder(), None, true);
        let ctx = themed();
        let close = strings.label(STRIP_CLOSE_ID);
        draw(&ctx, Vec::new(), &shown, &strings);
        let (tree, _) = draw(&ctx, key(Key::Tab), &shown, &strings);
        let focused = tree.focus.as_ref().and_then(|node| node.label());
        assert_eq!(focused, Some(close.as_str()));
        let (_, output) = draw(&ctx, key(Key::Enter), &shown, &strings);
        assert!(output.strip_closed);
    }

    #[test]
    fn the_permission_panel_shows_its_title_and_body() {
        let strings = english();
        let view = permission();
        let Picture::Panel { title, body } = view.picture else {
            panic!("not a panel: {view:?}");
        };
        let (title, body) = (strings.label(title), strings.label(body));
        let tree = shown(&view, &strings);
        let texts = tree.texts();
        assert!(texts.contains(&title) && texts.contains(&body), "{texts:?}");
        let labels: Vec<_> = labels(&tree).into_iter().filter_map(text_of).collect();
        let badge = strings.text(&view.badge);
        assert_eq!(labels, [badge.as_str(), &title, &body]);
    }

    #[test]
    fn the_image_node_is_labelled_by_the_badge_and_the_strip() {
        let strings = english();
        let view = blurred();
        let badge = strings.text(&view.badge);
        let sentence = strings.text(view.strip().expect("a strip"));
        let ctx = themed();
        let (tree, _) = draw(&ctx, Vec::new(), &pass(&view, None, true), &strings);
        let found = labels(&tree);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].role(), Role::Status);
        assert_eq!(text_of(found[0]), Some(badge.as_str()));
        assert_eq!(text_of(found[1]), Some(sentence.as_str()));
        let image = image(&tree);
        assert_eq!((image.label(), image.value()), (None, None));
        let (tree, _) = draw(&ctx, Vec::new(), &pass(&view, None, false), &strings);
        let only: Vec<_> = labels(&tree).into_iter().filter_map(text_of).collect();
        assert_eq!(only, [badge.as_str()]);
    }

    #[test]
    fn no_pixel_reaches_the_accessibility_tree() {
        let strings = english();
        let view = other_feeder();
        let ctx = themed();
        let picture = texture(&ctx);
        let (tree, _) = draw(
            &ctx,
            Vec::new(),
            &pass(&view, Some(&picture), true),
            &strings,
        );
        let image = image(&tree);
        assert!(!image.labelled_by().is_empty());
        assert_eq!((image.label(), image.value()), (None, None));
        assert_eq!(image.numeric_value(), None);
        let allowed = [
            strings.text(&view.badge),
            strings.text(view.strip().expect("a strip")),
            strings.label(STRIP_CLOSE_ID),
        ];
        for text in tree.texts() {
            assert!(allowed.contains(&text), "{text:?}");
        }
    }

    #[test]
    fn the_picture_is_not_mirrored() {
        let strings = english();
        let ctx = themed();
        // One row of two BGRA pixels: red on the left, blue on the right.
        let row: [u8; 8] = [0x00, 0x00, 0xff, 0xff, 0xff, 0x00, 0x00, 0xff];
        let mut picture = PreviewTexture::new();
        picture.upload(
            &ctx,
            [2, 1],
            std::iter::once(row.as_slice()),
            PictureFacts::live(PolicyOutput::Covered),
        );
        let handle = picture.texture().expect("no texture");
        let (tree, _) = draw(
            &ctx,
            Vec::new(),
            &pass(&covered(), Some(handle), false),
            &strings,
        );
        let uploaded = tree
            .uploads
            .iter()
            .find(|(id, _)| *id == handle.id())
            .map(|(_, image)| image)
            .expect("the picture was not uploaded");
        assert_eq!(uploaded.size, [2, 1]);
        assert_eq!(uploaded.pixels[0], Color32::from_rgb(0xff, 0x00, 0x00));
        assert_eq!(uploaded.pixels[1], Color32::from_rgb(0x00, 0x00, 0xff));
        let [(rect, uv)] = painted_with(&tree, handle.id())[..] else {
            panic!("the picture was not painted once");
        };
        assert_eq!(uv, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)));
        let frame = bounds(image(&tree));
        assert_eq!(rect, frame);
        assert_eq!(rect.left(), frame.left(), "u = 0 is not at the left edge");
    }

    #[test]
    fn a_view_without_a_preview_draws_no_texture() {
        let strings = english();
        let ctx = themed();
        let picture = texture(&ctx);
        for view in [stopped(), permission()] {
            assert!(!matches!(view.picture, Picture::Preview { .. }), "{view:?}");
            let strip = view.strip().is_some();
            let shown = pass(&view, Some(&picture), strip);
            let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
            assert!(
                painted_with(&tree, picture.id()).is_empty(),
                "{:?}",
                view.row
            );
        }
    }

    /// The one laid-out text of the pass whose text is `text`.
    fn one_galley(tree: &Tree, text: &str, case: &str) -> Arc<Galley> {
        let mut galleys: Vec<Arc<Galley>> = painted_texts(tree, text)
            .into_iter()
            .map(|shape| Arc::clone(&shape.galley))
            .collect();
        assert_eq!(
            galleys.len(),
            1,
            "{case}: {text:?} laid out {} times",
            galleys.len()
        );
        galleys.remove(0)
    }

    /// The bounds of the node whose text is `text`: a label's value, or a
    /// heading's name (the panel's title).
    fn label_bounds(tree: &Tree, text: &str, case: &str) -> Rect {
        let node = tree.nodes.iter().find(|n| text_of(n) == Some(text));
        bounds(node.unwrap_or_else(|| panic!("{case}: no node for {text:?}")))
    }

    /// Asserts that the panel's title and body of `view`, if it shows the
    /// panel, are laid out whole, lie inside the frame and below the badge.
    fn panel_fits(tree: &Tree, view: &StateView, strings: &Strings, case: &str) {
        let Picture::Panel { title, body } = view.picture else {
            return;
        };
        let frame = bounds(image(tree));
        let badge = bounds(tree.of_role(Role::Status).expect("no badge node"));
        for id in [title, body] {
            let text = strings.label(id);
            assert!(!one_galley(tree, &text, case).elided, "{case} {id}: cut");
            let area = label_bounds(tree, &text, case);
            let inside = frame.contains_rect(area);
            assert!(inside, "{case} {id}: {area:?} outside {frame:?}");
            let below = area.top() >= badge.bottom();
            assert!(below, "{case} {id}: {area:?} reaches the badge {badge:?}");
        }
    }

    /// Every view with a strip, every badge (with the application name
    /// "Zoom" or none) and the permission panel, in every shipped locale and
    /// the pseudo-locale, worded for each of the three systems: no text is
    /// cut, the strip and the panel stay inside the frame, and neither
    /// reaches the badge. A very long application name may still be cut in
    /// the one-row badge, with an ellipsis; the badge then keeps its own row.
    #[test]
    fn no_strip_text_is_ever_cut() {
        // One context for every pass: building one loads the fonts.
        let ctx = themed();
        let mut guides = 0;
        for (locale, system) in LOCALES
            .into_iter()
            .flat_map(|locale| SYSTEMS.map(|system| (locale, system)))
        {
            let strings = Strings::for_system(locale, system);
            for view in one_view_per_row() {
                let case = format!("{locale:?} {system:?} {:?}", view.row);
                let strip_shown = view.strip().is_some();
                let shown = pass(&view, None, strip_shown);
                let tree = draw(&ctx, Vec::new(), &shown, &strings).0;
                strip_fits(&tree, &view, &strings, &case);
                panel_fits(&tree, &view, &strings, &case);
                guides += usize::from(view.guide_strip());
            }
        }
        assert!(guides > 0, "the guide's sentence was not measured");
    }

    /// The sentence shown while the system's camera-access prompt is up, on
    /// no picture, in the pseudo-locale worded for each system.
    #[test]
    fn the_asking_strip_fits_in_the_pseudo_locale() {
        let ctx = themed();
        let view = window_view(&Facts {
            liveness: Liveness::NotStarted,
            picture: None,
            start_failed: true,
            capture_error: Some(CaptureErrorKind::Permission),
            access: Some(garim_capture::Access::Pending),
            ..facts()
        });
        assert_eq!(view.row, Row::CameraAccessAsking);
        for system in SYSTEMS {
            let strings = Strings::for_system(Locale::Pseudo, system);
            let case = format!("{system:?}");
            let tree = draw(&ctx, Vec::new(), &pass(&view, None, true), &strings).0;
            strip_fits(&tree, &view, &strings, &case);
        }
    }

    /// Asserts that the badge of `view` is one whole row, and that its strip,
    /// if any, is whole, inside the frame and below the badge: the strip's
    /// fill begins `space::X3` above its text.
    fn strip_fits(tree: &Tree, view: &StateView, strings: &Strings, case: &str) {
        let badge_text = strings.text(&view.badge);
        let galley = one_galley(tree, &badge_text, case);
        assert!(!galley.elided, "{case}: badge cut");
        assert_eq!(galley.rows.len(), 1, "{case}");
        let Some(message) = view.strip() else {
            return;
        };
        let sentence = strings.text(message);
        assert!(
            !one_galley(tree, &sentence, case).elided,
            "{case}: strip cut"
        );
        let frame = bounds(image(tree));
        let badge = bounds(tree.of_role(Role::Status).expect("no badge node"));
        let text = label_bounds(tree, &sentence, case);
        assert!(frame.contains_rect(text), "{case}: strip outside the frame");
        let fill = strip_fill(tree).unwrap_or_else(|| panic!("{case}: no strip fill"));
        assert!(fill.contains_rect(text), "{case}: text outside the strip");
        let top = fill.top();
        assert!(
            top >= badge.bottom(),
            "{case}: strip at {top} reaches the badge {badge:?}"
        );
    }

    /// The strip's fill: the one rectangle rounded at its bottom corners
    /// only, which is how the strip is painted. `None` without a strip.
    fn strip_fill(tree: &Tree) -> Option<Rect> {
        strip_shape(tree).map(|shape| shape.rect)
    }

    /// The shape [`strip_fill`] finds, with its colour.
    fn strip_shape(tree: &Tree) -> Option<RectShape> {
        let r3 = radius::R3 as u8;
        let strip = CornerRadius {
            nw: 0,
            ne: 0,
            sw: r3,
            se: r3,
        };
        let mut found = Vec::new();
        each_shape(tree, &mut |shape| {
            if let Shape::Rect(rect) = shape
                && rect.corner_radius == strip
            {
                found.push(rect.clone());
            }
        });
        assert!(found.len() <= 1, "{} strip fills", found.len());
        found.into_iter().next()
    }

    /// A context as [`themed`] builds it, drawing in the dark theme: both
    /// styles are installed as the window installs them, and the theme is
    /// set before the first pass.
    fn dark() -> egui::Context {
        let ctx = themed();
        ctx.set_theme(egui::Theme::Dark);
        ctx
    }

    /// Each theme with a context that draws in it.
    fn both_themes() -> [(egui::Theme, egui::Context); 2] {
        [(egui::Theme::Light, themed()), (egui::Theme::Dark, dark())]
    }

    /// The colours of the one galley that reads `text`, one per section.
    fn text_colours(tree: &Tree, text: &str, case: &str) -> Vec<Color32> {
        let galley = one_galley(tree, text, case);
        galley.job.sections.iter().map(|s| s.format.color).collect()
    }

    #[test]
    fn the_strip_is_the_picture_band_in_both_themes() {
        let strings = english();
        let shown = pass(&other_feeder(), None, true);
        for (theme, ctx) in both_themes() {
            assert_eq!(ctx.theme(), theme);
            let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
            let fill = strip_shape(&tree).expect("no strip").fill;
            let band = tokens::palette(theme).bg_picture_band.color32();
            assert_eq!(fill, band, "{theme:?}");
            assert_eq!(fill.a(), 204, "{theme:?}");
        }
    }

    #[test]
    fn the_strip_sentence_and_cross_are_white_in_both_themes() {
        let strings = english();
        let view = other_feeder();
        let sentence = strings.text(view.strip().expect("a strip"));
        let shown = pass(&view, None, true);
        for (theme, ctx) in both_themes() {
            let white = tokens::palette(theme).palette_static_white.color32();
            let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
            let case = format!("{theme:?}");
            let colours = text_colours(&tree, &sentence, &case);
            assert!(!colours.is_empty(), "{case}");
            assert!(colours.iter().all(|c| *c == white), "{case}: {colours:?}");
            // Opaque, as the icon's round ends need.
            assert_eq!(white.a(), 255, "{case}");
            let close = tree.named(&strings.label(STRIP_CLOSE_ID)).expect("a cross");
            let centre = bounds(close).center();
            assert!(
                icons::is_painted(&tree, Icon::Close, centre, 18.0, white),
                "{case}"
            );
        }
    }

    /// The fill of the solid button painted at `rect`.
    fn button_fill(tree: &Tree, rect: Rect, case: &str) -> Color32 {
        let mut found = Vec::new();
        each_shape(tree, &mut |shape| {
            if let Shape::Rect(shape) = shape
                && shape.rect == rect
                && shape.corner_radius == CornerRadius::same(radius::R2 as u8)
                && shape.fill != Color32::TRANSPARENT
            {
                found.push(shape.fill);
            }
        });
        let [fill] = found[..] else {
            panic!("{case}: {} button fills", found.len());
        };
        fill
    }

    #[test]
    fn the_strip_button_is_light_in_both_themes_and_darker_while_hovered_or_held() {
        let strings = english();
        let name = try_again_label(&strings);
        let [cannot_open, ..] = try_again_views();
        let shown = pass(&cannot_open, None, true);
        let press = |at| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        for (theme, ctx) in both_themes() {
            let palette = tokens::palette(theme);
            let case = format!("{theme:?}");
            let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
            let rect = try_again_bounds(&tree, &strings, &case);
            let white = palette.palette_static_white.color32();
            assert_eq!(button_fill(&tree, rect, &case), white, "{case}");
            let black = palette.palette_static_black.color32();
            assert_eq!(text_colours(&tree, &name, &case), [black], "{case}");
            let at = rect.center();
            draw(&ctx, vec![egui::Event::PointerMoved(at)], &shown, &strings);
            let (tree, _) = draw(&ctx, vec![press(at)], &shown, &strings);
            let held = palette.bg_on_picture_band_pressed.color32();
            assert_eq!(button_fill(&tree, rect, &case), held, "{case}");
        }
        // A touch-style press: no pointer move comes before it.
        for (theme, ctx) in both_themes() {
            let case = format!("{theme:?}, touch");
            let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
            let rect = try_again_bounds(&tree, &strings, &case);
            let (tree, _) = draw(&ctx, vec![press(rect.center())], &shown, &strings);
            let held = tokens::palette(theme).bg_on_picture_band_pressed.color32();
            assert_eq!(button_fill(&tree, rect, &case), held, "{case}");
        }
    }

    /// The rectangles stroked in `theme`'s focus-ring colour.
    fn focus_rings(tree: &Tree, theme: egui::Theme) -> Vec<RectShape> {
        let ring = tokens::palette(theme).stroke_focus_ring.color32();
        let mut found = Vec::new();
        each_shape(tree, &mut |shape| {
            if let Shape::Rect(rect) = shape
                && rect.stroke.width > 0.0
                && rect.stroke.color == ring
            {
                found.push(rect.clone());
            }
        });
        found
    }

    #[test]
    fn the_strip_buttons_focus_ring_is_the_controls_ring_in_both_themes() {
        let strings = english();
        let [cannot_open, ..] = try_again_views();
        let shown = pass(&cannot_open, None, true);
        for (theme, ctx) in both_themes() {
            let case = format!("{theme:?}");
            draw(&ctx, Vec::new(), &shown, &strings);
            let (tree, _) = draw(&ctx, key(Key::Tab), &shown, &strings);
            let focused = tree.focus.as_ref().and_then(|node| node.label());
            assert_eq!(focused, Some(try_again_label(&strings).as_str()), "{case}");
            let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
            let button = try_again_bounds(&tree, &strings, &case);
            let rings = focus_rings(&tree, theme);
            let [ring] = &rings[..] else {
                panic!("{case}: {} rings", rings.len());
            };
            assert_eq!(ring.rect, button.expand(2.0), "{case}");
            assert_eq!(ring.stroke_kind, StrokeKind::Outside, "{case}");
        }
    }

    #[test]
    fn the_close_marks_focus_ring_is_the_controls_ring_inside_it_in_both_themes() {
        let strings = english();
        let shown = pass(&other_feeder(), None, true);
        let close = strings.label(STRIP_CLOSE_ID);
        for (theme, ctx) in both_themes() {
            let case = format!("{theme:?}");
            draw(&ctx, Vec::new(), &shown, &strings);
            let (tree, _) = draw(&ctx, key(Key::Tab), &shown, &strings);
            let focused = tree.focus.as_ref().and_then(|node| node.label());
            assert_eq!(focused, Some(close.as_str()), "{case}");
            let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
            let button = bounds(tree.named(&close).expect("no close"));
            let rings = focus_rings(&tree, theme);
            let [ring] = &rings[..] else {
                panic!("{case}: {} rings", rings.len());
            };
            assert_eq!(ring.rect, button, "{case}");
            assert_eq!(ring.stroke_kind, StrokeKind::Inside, "{case}");
        }
    }

    #[test]
    fn the_panel_button_keeps_the_themes_solid_colours() {
        let (strings, shown) = macos_panel(Locale::En);
        let name = settings_label(&strings);
        for (theme, ctx) in both_themes() {
            let palette = tokens::palette(theme);
            let case = format!("{theme:?}");
            let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
            let (_, node) = settings_node(&tree, &strings).expect("no button");
            let fill = button_fill(&tree, bounds(node), &case);
            assert_eq!(fill, palette.bg_neutral_solid.color32(), "{case}");
            let text = palette.fg_neutral_inverted.color32();
            assert_eq!(text_colours(&tree, &name, &case), [text], "{case}");
        }
    }

    // 다시 시도.

    /// No loop after a start that failed as `failure` says; `None` (and the
    /// capture process's failure) for a start that failed without a row of
    /// its own, which reads stopped.
    fn failed(failure: Option<StartFailure>) -> Facts {
        Facts {
            liveness: Liveness::NotStarted,
            picture: None,
            start_failed: true,
            start_failure: failure,
            ..facts()
        }
    }

    /// The seven views that offer 다시 시도: the camera that could not be
    /// opened, no camera listed, the cover that did not start, stopped,
    /// stopped because the capture process could not start, the last bare
    /// frame sent, and the last frame sent with covering off, each after a
    /// failed start.
    fn try_again_views() -> [StateView; 7] {
        let as_is = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
        let views = [
            window_view(&failed(Some(StartFailure::CameraUnavailable))),
            window_view(&failed(Some(StartFailure::NoCamera))),
            window_view(&failed(Some(StartFailure::Detector))),
            window_view(&failed(None)),
            window_view(&failed(Some(StartFailure::CaptureProcess))),
            window_view(&Facts {
                published: Some(as_is),
                ..failed(None)
            }),
            window_view(&Facts {
                published: Some(PolicyOutput::NotCovering),
                ..failed(None)
            }),
        ];
        let rows = views.each_ref().map(|view| view.row);
        let expected = [
            Row::CameraCannotOpen,
            Row::NoCamera,
            Row::CoverNotStarted,
            Row::Stopped,
            Row::Stopped,
            Row::BareFaceLastSent,
            Row::NotCoveringLastSent,
        ];
        assert_eq!(rows, expected);
        for view in &views {
            assert_eq!(view.action, Some(Action::TryAgain), "{:?}", view.row);
        }
        views
    }

    /// A failure label for one of [`try_again_views`]: its row and its
    /// strip's id, since two of them share the stopped row.
    fn case_of(view: &StateView) -> String {
        format!("{:?} {:?}", view.row, view.strip().map(|strip| strip.id()))
    }

    fn try_again_label(strings: &Strings) -> String {
        strings.label(Action::TryAgain.label_id())
    }

    /// The 다시 시도 button's node in `tree`, and its id.
    fn try_again_node<'a>(tree: &'a Tree, strings: &Strings) -> Option<(NodeId, &'a Node)> {
        let name = try_again_label(strings);
        let at = tree
            .nodes
            .iter()
            .position(|node| node.label() == Some(name.as_str()))?;
        Some((tree.ids[at], &tree.nodes[at]))
    }

    fn try_again_bounds(tree: &Tree, strings: &Strings, case: &str) -> Rect {
        let (_, node) =
            try_again_node(tree, strings).unwrap_or_else(|| panic!("{case}: no button"));
        bounds(node)
    }

    /// One press of `key` with `modifiers` and no release; `repeat` false
    /// for the first press of a key held down, true for its repeats.
    fn held(key: Key, repeat: bool, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers,
        }]
    }

    /// A context whose 다시 시도 button in `shown` has the keyboard focus.
    fn focused_on_try_again(shown: &PassOutput, strings: &Strings) -> egui::Context {
        let ctx = themed();
        draw(&ctx, Vec::new(), shown, strings);
        let (tree, _) = draw(&ctx, key(Key::Tab), shown, strings);
        let focused = tree.focus.as_ref().and_then(|node| node.label());
        assert_eq!(focused, Some(try_again_label(strings).as_str()));
        ctx
    }

    #[test]
    fn the_try_again_button_is_drawn_in_the_strip_with_its_name() {
        let strings = english();
        for view in try_again_views() {
            let case = case_of(&view);
            let (tree, _) = draw(&themed(), Vec::new(), &pass(&view, None, true), &strings);
            let (_, node) = try_again_node(&tree, &strings).expect("no button");
            assert_eq!(node.role(), Role::Button, "{case}");
            let button = bounds(node);
            let fill = strip_fill(&tree).expect("no strip");
            assert!(fill.contains_rect(button), "{case}: {button:?} {fill:?}");
            let sentence = strings.text(view.strip().expect("a strip"));
            let text = label_bounds(&tree, &sentence, &case);
            let gap = button.left() - text.right();
            assert!(
                gap >= space::X2 - 0.5,
                "{case}: the button overlaps the text"
            );
        }
    }

    #[test]
    fn the_button_is_not_a_label_of_the_image_node() {
        let strings = english();
        for view in try_again_views() {
            let (tree, _) = draw(&themed(), Vec::new(), &pass(&view, None, true), &strings);
            let (id, _) = try_again_node(&tree, &strings).expect("no button");
            let image = image(&tree);
            let case = case_of(&view);
            assert!(!image.labelled_by().contains(&id), "{case}");
            assert_eq!(image.labelled_by().len(), 2, "{case}");
        }
    }

    /// A button is drawn for 다시 시도, and for 카메라 설정 열기 where the
    /// system has a camera settings page (macOS and Windows); the normal
    /// camera's action opens nothing yet. On every system,
    /// every view of every row draws each button exactly when it is
    /// offered.
    #[test]
    fn no_button_is_drawn_for_actions_not_built_yet() {
        let normal = window_view(&Facts {
            normal_camera_in_use: true,
            normal_camera_app: Some(crate::view_model::AppName("Teams".to_owned())),
            ..facts()
        });
        assert_eq!(normal.action, Some(Action::HowToSwitch));
        for system in SYSTEMS {
            let strings = Strings::for_system(Locale::En, system);
            let label = strings.label(Action::HowToSwitch.label_id());
            assert!(
                shown(&normal, &strings).named(&label).is_none(),
                "{system:?}"
            );
            for view in one_view_per_row() {
                let case = format!("{system:?} {:?} {:?}", view.row, view.action);
                let tree = shown(&view, &strings);
                let drawn = try_again_node(&tree, &strings).is_some();
                assert_eq!(drawn, view.action == Some(Action::TryAgain), "{case}");
                let drawn = settings_node(&tree, &strings).is_some();
                let offered = view.action == Some(Action::OpenCameraSettings);
                let has_page = matches!(system, System::Macos | System::Windows);
                assert_eq!(drawn, offered && has_page, "{case}");
            }
        }
    }

    /// The seven strips with the button, in the pseudo-locale (the longest
    /// label) worded for each system: the sentence and the label are whole,
    /// the label on one row, both inside the strip, apart by `space::X2`.
    #[test]
    fn the_strip_text_is_not_cut_beside_the_button_in_the_pseudo_locale() {
        let ctx = themed();
        for system in SYSTEMS {
            let strings = Strings::for_system(Locale::Pseudo, system);
            let label = try_again_label(&strings);
            for view in try_again_views() {
                let case = format!("{system:?} {}", case_of(&view));
                let (tree, _) = draw(&ctx, Vec::new(), &pass(&view, None, true), &strings);
                strip_fits(&tree, &view, &strings, &case);
                let galley = one_galley(&tree, &label, &case);
                assert!(!galley.elided, "{case}: label cut");
                assert_eq!(galley.rows.len(), 1, "{case}: label wrapped");
                let button = try_again_bounds(&tree, &strings, &case);
                let fill = strip_fill(&tree).expect("no strip");
                assert!(fill.contains_rect(button), "{case}: button outside");
                let sentence = strings.text(view.strip().expect("a strip"));
                let text = label_bounds(&tree, &sentence, &case);
                assert!(text.right() <= button.left() - space::X2 + 0.5, "{case}");
            }
        }
    }

    #[test]
    fn the_longest_strip_with_the_button_stays_clear_of_the_badge() {
        let ctx = themed();
        for system in SYSTEMS {
            let strings = Strings::for_system(Locale::Pseudo, system);
            let mut tallest: Option<(Rect, Rect, String)> = None;
            for view in try_again_views() {
                let case = format!("{system:?} {}", case_of(&view));
                let (tree, _) = draw(&ctx, Vec::new(), &pass(&view, None, true), &strings);
                let fill = strip_fill(&tree).expect("no strip");
                let badge = bounds(tree.of_role(Role::Status).expect("no badge node"));
                if tallest
                    .as_ref()
                    .is_none_or(|(t, ..)| fill.height() > t.height())
                {
                    tallest = Some((fill, badge, case));
                }
            }
            let (fill, badge, case) = tallest.expect("seven strips");
            // More than one row, so the button made the text wrap here.
            assert!(
                fill.height() > size::BUTTON_SMALL + 2.0 * space::X3,
                "{case}"
            );
            assert!(fill.top() >= badge.bottom(), "{case}: {fill:?} {badge:?}");
        }
    }

    #[test]
    fn the_strip_is_tall_enough_for_the_button_on_a_one_line_message() {
        let strings = english();
        let view = window_view(&failed(None));
        let (tree, _) = draw(&themed(), Vec::new(), &pass(&view, None, true), &strings);
        let sentence = strings.text(view.strip().expect("a strip"));
        assert_eq!(one_galley(&tree, &sentence, "stopped").rows.len(), 1);
        let fill = strip_fill(&tree).expect("no strip");
        assert_eq!(fill.height(), size::BUTTON_SMALL + 2.0 * space::X3);
        let button = try_again_bounds(&tree, &strings, "stopped");
        assert_eq!(button.height(), size::BUTTON_SMALL);
        assert!((button.center().y - fill.center().y).abs() < 0.5);
        let text = label_bounds(&tree, &sentence, "stopped");
        assert!((text.center().y - fill.center().y).abs() < 0.5, "{text:?}");
    }

    /// Strips without the button: as tall as their text and `space::X3`
    /// above and below it, the text at the top inset.
    #[test]
    fn the_notice_strips_keep_their_height() {
        let strings = english();
        let format = window_view(&failed(Some(StartFailure::CameraFormat)));
        for view in [blurred(), other_feeder(), stopped(), format] {
            let case = format!("{:?}", view.row);
            let (tree, _) = draw(&themed(), Vec::new(), &pass(&view, None, true), &strings);
            assert!(try_again_node(&tree, &strings).is_none(), "{case}");
            let sentence = strings.text(view.strip().expect("a strip"));
            let galley = one_galley(&tree, &sentence, &case);
            let fill = strip_fill(&tree).expect("no strip");
            assert_eq!(fill.height(), galley.size().y + 2.0 * space::X3, "{case}");
            let text = label_bounds(&tree, &sentence, &case);
            assert_eq!(text.top(), fill.top() + space::X3, "{case}");
        }
    }

    #[test]
    fn the_bare_face_strip_with_the_button_still_has_no_close() {
        let strings = english();
        let [.., bare, not_covering] = try_again_views();
        for view in [bare, not_covering] {
            assert!(view.bare_output_warning().is_some(), "{:?}", view.row);
            let tree = shown(&view, &strings);
            assert!(try_again_node(&tree, &strings).is_some(), "{:?}", view.row);
            let close = tree.named(&strings.label(STRIP_CLOSE_ID));
            assert!(close.is_none(), "{:?}", view.row);
        }
    }

    #[test]
    fn the_button_has_a_focus_ring_when_focused() {
        let strings = english();
        let palette = tokens::palette(egui::Theme::Light);
        let [cannot_open, ..] = try_again_views();
        let shown = pass(&cannot_open, None, true);
        let rings = |tree: &Tree| {
            let mut found = Vec::new();
            each_shape(tree, &mut |shape| {
                if let Shape::Rect(rect) = shape
                    && rect.stroke.color == palette.stroke_focus_ring.color32()
                {
                    found.push(rect.rect);
                }
            });
            found
        };
        let ctx = themed();
        let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
        assert!(rings(&tree).is_empty(), "a ring before any focus");
        let ctx = focused_on_try_again(&shown, &strings);
        let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
        let button = try_again_bounds(&tree, &strings, "focused");
        assert_eq!(rings(&tree), [button.expand(2.0)]);
    }

    #[test]
    fn enter_and_space_press_try_again() {
        let strings = english();
        let [cannot_open, ..] = try_again_views();
        let shown = pass(&cannot_open, None, true);
        for pressed in [Key::Enter, Key::Space] {
            let ctx = focused_on_try_again(&shown, &strings);
            let (_, output) = draw(&ctx, Vec::new(), &shown, &strings);
            assert!(!output.try_again, "{pressed:?}: pressed with no key");
            let (_, output) = draw(&ctx, key(pressed), &shown, &strings);
            assert!(output.try_again, "{pressed:?}");
        }
    }

    #[test]
    fn a_held_enter_presses_try_again_once() {
        let strings = english();
        let [cannot_open, ..] = try_again_views();
        let shown = pass(&cannot_open, None, true);
        let ctx = focused_on_try_again(&shown, &strings);
        let none = egui::Modifiers::NONE;
        let (_, output) = draw(&ctx, held(Key::Enter, false, none), &shown, &strings);
        assert!(output.try_again, "the first press");
        for _ in 0..3 {
            let (_, output) = draw(&ctx, held(Key::Enter, true, none), &shown, &strings);
            assert!(!output.try_again, "a repeat pressed it");
        }
    }

    /// Enter and Space press the button only while it has the focus: drawn
    /// with nothing focused, a key press goes nowhere.
    #[test]
    fn enter_without_the_focus_does_not_press_try_again() {
        let strings = english();
        let [cannot_open, ..] = try_again_views();
        let shown = pass(&cannot_open, None, true);
        let ctx = themed();
        let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
        assert!(try_again_node(&tree, &strings).is_some(), "no button");
        assert_eq!(ctx.memory(|memory| memory.focused()), None);
        for pressed in [Key::Enter, Key::Space] {
            let (_, output) = draw(&ctx, key(pressed), &shown, &strings);
            assert!(!output.try_again, "{pressed:?} pressed it unfocused");
        }
    }

    /// egui activates a focused widget on Enter or Space whatever the
    /// modifiers (`InputState::key_pressed` in `Context::get_response`),
    /// and the window's other buttons follow it, so 다시 시도 does too.
    #[test]
    fn enter_with_a_modifier_presses_try_again_as_egui_does() {
        let strings = english();
        let [cannot_open, ..] = try_again_views();
        let shown = pass(&cannot_open, None, true);
        for modifiers in [egui::Modifiers::SHIFT, egui::Modifiers::COMMAND] {
            let ctx = focused_on_try_again(&shown, &strings);
            let (_, output) = draw(&ctx, held(Key::Enter, false, modifiers), &shown, &strings);
            assert!(output.try_again, "{modifiers:?}");
        }
    }

    #[test]
    fn an_accesskit_click_presses_try_again() {
        let strings = english();
        let [cannot_open, ..] = try_again_views();
        let shown = pass(&cannot_open, None, true);
        let ctx = themed();
        let (tree, output) = draw(&ctx, Vec::new(), &shown, &strings);
        assert!(!output.try_again);
        let (id, _) = try_again_node(&tree, &strings).expect("no button");
        let request = egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: id,
            data: None,
        });
        let (_, output) = draw(&ctx, vec![request], &shown, &strings);
        assert!(output.try_again);
    }

    /// A pointer click is one press even while Enter is held on the
    /// focused button and its repeats arrive in the same passes.
    #[test]
    fn a_pointer_click_during_a_held_key_still_counts() {
        let strings = english();
        let [cannot_open, ..] = try_again_views();
        let shown = pass(&cannot_open, None, true);
        let ctx = focused_on_try_again(&shown, &strings);
        let (tree, first) = draw(
            &ctx,
            held(Key::Enter, false, egui::Modifiers::NONE),
            &shown,
            &strings,
        );
        assert!(first.try_again, "the first press");
        let at = try_again_bounds(&tree, &strings, "held").center();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut outputs = Vec::new();
        for pointer in [egui::Event::PointerMoved(at), button(true), button(false)] {
            let mut events = held(Key::Enter, true, egui::Modifiers::NONE);
            events.push(pointer);
            outputs.push(draw(&ctx, events, &shown, &strings).1.try_again);
        }
        assert_eq!(outputs, [false, false, true]);
    }

    #[test]
    fn a_pointer_click_presses_try_again() {
        let strings = english();
        let [cannot_open, ..] = try_again_views();
        let shown = pass(&cannot_open, None, true);
        let ctx = themed();
        let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
        let at = try_again_bounds(&tree, &strings, "click").center();
        let mut pressed = false;
        click(&ctx, at, |ui| {
            pressed |= main_view(ui, &shown, strings.system(), &strings).try_again;
        });
        assert!(pressed);
    }

    // 카메라 설정 열기.

    fn settings_label(strings: &Strings) -> String {
        strings.label(Action::OpenCameraSettings.label_id())
    }

    /// The 카메라 설정 열기 button's node in `tree`, and its id.
    fn settings_node<'a>(tree: &'a Tree, strings: &Strings) -> Option<(NodeId, &'a Node)> {
        let name = settings_label(strings);
        let at = tree
            .nodes
            .iter()
            .position(|node| node.label() == Some(name.as_str()))?;
        Some((tree.ids[at], &tree.nodes[at]))
    }

    /// The permission panel worded for macOS in `locale`, shown.
    fn macos_panel(locale: Locale) -> (Strings, PassOutput) {
        let view = permission();
        assert_eq!(view.action, Some(Action::OpenCameraSettings));
        assert_eq!(view.strip(), None, "the panel has no strip");
        (
            Strings::for_system(locale, System::Macos),
            pass(&view, None, false),
        )
    }

    /// One test on every host: the button follows the system passed in,
    /// not the build's.
    #[test]
    fn the_settings_button_is_drawn_where_the_system_has_a_camera_page() {
        for system in SYSTEMS {
            let strings = Strings::for_system(Locale::En, system);
            let tree = shown(&permission(), &strings);
            let drawn = settings_node(&tree, &strings).is_some();
            let has_page = matches!(system, System::Macos | System::Windows);
            assert_eq!(drawn, has_page, "{system:?}");
        }
    }

    #[test]
    fn the_settings_button_has_its_name_and_role() {
        for (locale, name) in [
            (Locale::Ko, "카메라 설정 열기"),
            (Locale::En, "Open camera settings"),
        ] {
            let (strings, shown) = macos_panel(locale);
            let (tree, _) = draw(&themed(), Vec::new(), &shown, &strings);
            let (id, node) = settings_node(&tree, &strings).expect("no button");
            assert_eq!(node.label(), Some(name), "{locale:?}");
            assert_eq!(node.role(), Role::Button, "{locale:?}");
            assert!(!image(&tree).labelled_by().contains(&id), "{locale:?}");
        }
    }

    #[test]
    fn the_settings_button_does_not_take_focus_when_the_panel_appears() {
        let (strings, shown) = macos_panel(Locale::En);
        let ctx = themed();
        for _ in 0..3 {
            let (tree, output) = draw(&ctx, Vec::new(), &shown, &strings);
            assert!(settings_node(&tree, &strings).is_some(), "no button");
            assert!(!output.open_camera_settings);
            assert_eq!(ctx.memory(|memory| memory.focused()), None);
        }
    }

    /// A context whose 카메라 설정 열기 in `shown` has the keyboard focus.
    fn focused_on_settings(shown: &PassOutput, strings: &Strings) -> egui::Context {
        let ctx = themed();
        draw(&ctx, Vec::new(), shown, strings);
        let (tree, _) = draw(&ctx, key(Key::Tab), shown, strings);
        let focused = tree.focus.as_ref().and_then(|node| node.label());
        assert_eq!(focused, Some(settings_label(strings).as_str()));
        ctx
    }

    #[test]
    fn a_held_enter_opens_the_pane_once() {
        let (strings, shown) = macos_panel(Locale::En);
        let ctx = focused_on_settings(&shown, &strings);
        let none = egui::Modifiers::NONE;
        let (_, output) = draw(&ctx, held(Key::Enter, false, none), &shown, &strings);
        assert!(output.open_camera_settings, "the first press");
        assert!(!output.try_again);
        for _ in 0..3 {
            let (_, output) = draw(&ctx, held(Key::Enter, true, none), &shown, &strings);
            assert!(!output.open_camera_settings, "a repeat pressed it");
        }
    }

    /// The window's width is fixed, so its first width is the narrowest.
    /// Title, body and button form one group centred in the frame; the
    /// button lies under the body, inside the frame.
    #[test]
    fn the_permission_panel_fits_with_its_button() {
        let ctx = themed();
        for locale in LOCALES {
            let (strings, shown) = macos_panel(locale);
            let case = format!("{locale:?}");
            let (tree, _) = draw(&ctx, Vec::new(), &shown, &strings);
            panel_fits(&tree, &shown.view, &strings, &case);
            let Picture::Panel { title, body } = shown.view.picture else {
                panic!("not a panel");
            };
            let title = label_bounds(&tree, &strings.label(title), &case);
            let body = label_bounds(&tree, &strings.label(body), &case);
            let (_, node) = settings_node(&tree, &strings).expect("no button");
            let button = bounds(node);
            let frame = bounds(image(&tree));
            assert!(frame.contains_rect(button), "{case}: {button:?} {frame:?}");
            assert!(button.top() >= body.bottom(), "{case}: {button:?} {body:?}");
            let label = one_galley(&tree, &settings_label(&strings), &case);
            assert_eq!(label.rows.len(), 1, "{case}: label wrapped");
            assert!(!label.elided, "{case}: label cut");
            let centre = (title.top() + button.bottom()) / 2.0;
            let off = (centre - frame.center().y).abs();
            assert!(off <= 1.0, "{case}: the group is {off} off centre");
        }
    }

    /// Exactly one `[...]` unit of the pseudo-locale.
    fn one_unit(text: &str) -> bool {
        text.starts_with('[') && text.ends_with(']') && text.matches('[').count() == 1
    }

    #[test]
    fn every_rendered_string_is_one_pseudo_unit_inside_the_window() {
        for system in SYSTEMS {
            let strings = Strings::for_system(Locale::Pseudo, system);
            for view in one_view_per_row() {
                let case = format!("{system:?} {:?}", view.row);
                let tree = shown(&view, &strings);
                for node in &tree.nodes {
                    let area = bounds(node);
                    let inside = area.left() >= 0.0 && area.right() <= size::WINDOW_WIDTH;
                    assert!(inside, "{case} {:?} {area:?}", node.role());
                    for text in [node.label(), node.value()].into_iter().flatten() {
                        assert!(one_unit(text), "{case} {text:?}");
                    }
                }
                panel_fits(&tree, &view, &strings, &case);
            }
        }
    }

    #[test]
    fn the_layout_height_does_not_change_with_the_strip() {
        let strings = english();
        let ctx = themed();
        let view = blurred();
        let block = |strip_shown| {
            let mut rect = Rect::NOTHING;
            let shown = pass(&view, None, strip_shown);
            frame(&ctx, Vec::new(), |ui| {
                let scope = ui.scope(|ui| main_view(ui, &shown, strings.system(), &strings));
                rect = scope.response.rect;
            });
            rect
        };
        let (with, without) = (block(true), block(false));
        assert!(with.height() > 0.0);
        assert_eq!(with, without);
    }

    // The notice row of Garim's own update on Windows.

    /// The longest version the row is measured with.
    const LONGEST: &str = "10.12.123";

    fn version(text: &str) -> crate::updater::Version {
        crate::updater::Version::parse(text).expect("a version")
    }

    /// `view` with its strip shown and the notice of `text`'s version up.
    fn noticed(view: &StateView, text: &str) -> PassOutput {
        PassOutput {
            facts: Facts {
                update_notice: Some(version(text)),
                ..facts()
            },
            ..pass(view, None, view.strip().is_some())
        }
    }

    /// The row's sentence for `text`'s version.
    fn notice_sentence(strings: &Strings, text: &str) -> String {
        strings.install_line(NOTICE_ID, &version(text))
    }

    /// The row's band: the one rectangle in the picture band's colour
    /// rounded at all four corners. `None` without the row.
    fn notice_band(tree: &Tree, theme: egui::Theme) -> Option<Rect> {
        let band = tokens::palette(theme).bg_picture_band.color32();
        let corners = CornerRadius::same(radius::R3 as u8);
        let mut found = Vec::new();
        each_shape(tree, &mut |shape| {
            if let Shape::Rect(rect) = shape
                && rect.corner_radius == corners
                && rect.fill == band
            {
                found.push(rect.rect);
            }
        });
        assert!(found.len() <= 1, "{} notice bands", found.len());
        found.into_iter().next()
    }

    /// One pass of `shown` in a preview `width` wide.
    fn draw_narrow(
        ctx: &egui::Context,
        shown: &PassOutput,
        strings: &Strings,
    ) -> (Tree, MainOutput) {
        let mut output = MainOutput::default();
        let tree = frame(ctx, Vec::new(), |ui| {
            ui.set_max_width(160.0);
            output = main_view(ui, shown, strings.system(), strings);
        });
        (tree, output)
    }

    /// In every state row with a picture place of its own, in every shipped
    /// language, the row is drawn with the longest version between the badge
    /// and the strip (or the preview's bottom), `space::X2` clear of both,
    /// inside the frame; over a panel it is not drawn. In a preview too
    /// small for it beside its strip it is not drawn, and the room is said
    /// to be missing.
    #[test]
    fn the_notice_row_is_drawn_under_the_badge_and_above_the_strip() {
        let ctx = themed();
        let theme = ctx.theme();
        // Every row without the room is collected, so one run names them all,
        // with the measures that say by how much.
        let mut no_room = Vec::new();
        for locale in Locale::SHIPPED {
            let strings = Strings::for_system(locale, System::Windows);
            for view in one_view_per_row() {
                let case = format!("{locale:?} {}", case_of(&view));
                let (tree, output) = draw(&ctx, Vec::new(), &noticed(&view, LONGEST), &strings);
                let panel = matches!(view.picture, Picture::Panel { .. });
                assert_eq!(output.picture_place_free, !panel, "{case}");
                if panel {
                    assert!(!output.notice_drawn, "{case}");
                    assert!(notice_band(&tree, theme).is_none(), "{case}");
                    continue;
                }
                if !output.notice_room {
                    no_room.push(no_room_measures(&view, &tree, &strings, &case));
                    continue;
                }
                assert!(output.notice_drawn, "{case}");
                let band = notice_band(&tree, theme).unwrap_or_else(|| panic!("{case}: no row"));
                let frame = bounds(image(&tree));
                assert!(
                    frame.contains_rect(band),
                    "{case}: {band:?} outside {frame:?}"
                );
                let badge = bounds(tree.of_role(Role::Status).expect("no badge"));
                let below = band.top() - badge.bottom();
                assert!(below >= space::X2 - 0.5, "{case}: {below} under the badge");
                let floor = strip_fill(&tree).map_or(frame.bottom(), |strip| strip.top());
                let above = floor - band.bottom();
                assert!(above >= space::X2 - 0.5, "{case}: {above} above the strip");
            }
        }
        assert!(no_room.is_empty(), "{no_room:#?}");
        let strings = Strings::for_system(Locale::En, System::Windows);
        let (tree, output) = draw_narrow(&ctx, &noticed(&blurred(), LONGEST), &strings);
        assert!(!output.notice_room);
        assert!(!output.notice_drawn);
        assert!(notice_band(&tree, theme).is_none());
        assert!(!tree.texts().contains(&notice_sentence(&strings, LONGEST)));
    }

    /// For the failure message of a row with no room for the notice: the
    /// strip's message, its rows, wrap width and row height, the badge's
    /// bottom and the strip's top, the row's height (from the same view
    /// drawn in English, where it fits) and by how many points the row
    /// misses: under the badge by `space::X2`, its height, `space::X2`
    /// above the strip.
    fn no_room_measures(view: &StateView, tree: &Tree, strings: &Strings, case: &str) -> String {
        let strip = view.strip().map(|m| (m.id(), strings.text(m)));
        let rows = strip.as_ref().and_then(|(_, text)| {
            let shape = painted_texts(tree, text).into_iter().next()?;
            let rows = shape.galley.rows.len().max(1);
            let height = shape.galley.size().y / rows as f32;
            Some((rows, shape.galley.job.wrap.max_width, height))
        });
        let badge = tree.of_role(Role::Status).map(|n| bounds(n).bottom());
        let top = strip_fill(tree).map(|s| s.top());
        // A context of its own, so that measuring cannot disturb the test's
        // later passes.
        let ctx = themed();
        let english = Strings::for_system(Locale::En, System::Windows);
        let (fitting, _) = draw(&ctx, Vec::new(), &noticed(view, LONGEST), &english);
        let band = notice_band(&fitting, ctx.theme()).map(|band| band.height());
        let short = badge
            .zip(top)
            .zip(band)
            .map(|((b, t), h)| b + space::X2 + h + space::X2 - t);
        format!(
            "{case}: no room; strip {strip:?}; rows, wrap, row height {rows:?}; \
             badge bottom {badge:?}, strip top {top:?}, row height {band:?}, short by {short:?} pt"
        )
    }

    #[test]
    fn no_notice_over_a_panel() {
        let strings = Strings::for_system(Locale::En, System::Windows);
        let ctx = themed();
        let (tree, output) = draw(&ctx, Vec::new(), &noticed(&permission(), "0.2.0"), &strings);
        assert!(!output.picture_place_free);
        assert!(!output.notice_drawn);
        assert!(!tree.texts().contains(&notice_sentence(&strings, "0.2.0")));
        assert!(tree.named(&strings.label(NOTICE_SKIP_ID)).is_none());
    }

    /// Whether the row would have room, and whether the picture's place is
    /// free, are answered on every pass, with no notice up as well.
    #[test]
    fn the_rooms_answer_exists_before_a_notice() {
        let strings = Strings::for_system(Locale::En, System::Windows);
        let ctx = themed();
        let (tree, output) = draw(&ctx, Vec::new(), &pass(&blurred(), None, true), &strings);
        assert!(output.notice_room);
        assert!(output.picture_place_free);
        assert!(!output.notice_drawn);
        assert!(notice_band(&tree, ctx.theme()).is_none());
        let (_, narrow) = draw_narrow(&ctx, &pass(&blurred(), None, true), &strings);
        assert!(!narrow.notice_room);
        let (_, panel) = draw(&ctx, Vec::new(), &pass(&permission(), None, true), &strings);
        assert!(!panel.picture_place_free);
    }

    /// The sentence is a polite label among the preview image's labels (the
    /// badge stays the one status node), the button a node named by its
    /// text and not among them; nothing takes the focus.
    #[test]
    fn the_notice_row_is_a_polite_label_and_a_named_button_and_takes_no_focus() {
        let strings = Strings::for_system(Locale::En, System::Windows);
        let ctx = themed();
        let sentence = notice_sentence(&strings, "0.2.0");
        let (tree, _) = draw(&ctx, Vec::new(), &noticed(&blurred(), "0.2.0"), &strings);
        let found = labels(&tree);
        let texts: Vec<_> = found.iter().filter_map(|node| text_of(node)).collect();
        let badge = strings.text(&blurred().badge);
        let strip = strings.text(blurred().strip().expect("a strip"));
        assert_eq!(texts, [badge.as_str(), &sentence, &strip]);
        let row = found
            .iter()
            .find(|node| text_of(node) == Some(sentence.as_str()))
            .expect("the row's label");
        assert_eq!(row.role(), Role::Label);
        assert_eq!(row.live(), Some(Live::Polite));
        let statuses = tree.nodes.iter().filter(|n| n.role() == Role::Status);
        assert_eq!(statuses.count(), 1);
        let skip = strings.label(NOTICE_SKIP_ID);
        let button = tree.named(&skip).expect("the skip button");
        assert_eq!(button.role(), Role::Button);
        assert!(!found.iter().any(|node| node.label() == Some(skip.as_str())));
        // With nothing focused, the tree's focus is its root window.
        let focus = tree.focus.as_ref().map(Node::role);
        assert!(matches!(focus, None | Some(Role::Window)), "{focus:?}");
    }

    /// Tab order: the row's button comes before the strip's control.
    #[test]
    fn the_row_is_created_before_the_strips_control() {
        let strings = Strings::for_system(Locale::En, System::Windows);
        let skip = strings.label(NOTICE_SKIP_ID);
        let views = [try_again_views()[0].clone(), other_feeder()];
        let after = [try_again_label(&strings), strings.label(STRIP_CLOSE_ID)];
        for (view, after) in views.iter().zip(after) {
            let ctx = themed();
            let shown = noticed(view, "0.2.0");
            draw(&ctx, Vec::new(), &shown, &strings);
            let (tree, _) = draw(&ctx, key(Key::Tab), &shown, &strings);
            let first = tree.focus.as_ref().and_then(|node| node.label());
            assert_eq!(first, Some(skip.as_str()), "{:?}", view.row);
            let (tree, _) = draw(&ctx, key(Key::Tab), &shown, &strings);
            let second = tree.focus.as_ref().and_then(|node| node.label());
            assert_eq!(second, Some(after.as_str()), "{:?}", view.row);
        }
    }

    /// For the failure message of a notice sentence that was cut: its text,
    /// its whole width and the width allowed, the button's text and box
    /// (the button is kept whole; the sentence takes what is left) and the
    /// row's width.
    fn notice_measures(
        tree: &Tree,
        galley: &Galley,
        strings: &Strings,
        theme: egui::Theme,
    ) -> String {
        let button = strings.label(NOTICE_SKIP_ID);
        let button_whole = painted_texts(tree, &button)
            .first()
            .map(|shape| whole_width(&shape.galley));
        let button_box = tree.named(&button).map(|node| bounds(node).width());
        let band = notice_band(tree, theme).map(|band| band.width());
        format!(
            "{:?} whole {:.1} pt, allowed {:.1} pt; button {button:?} text whole \
             {button_whole:?} pt, button {button_box:?} pt (kept whole); row {band:?} pt",
            galley.text(),
            whole_width(galley),
            galley.job.wrap.max_width
        )
    }

    /// The sentence with the longest version stays one whole row beside
    /// its button, `space::X2` apart, at the preview's width, in every
    /// shipped language.
    #[test]
    fn the_notice_row_fits_one_row_in_every_language_with_the_longest_version() {
        let ctx = themed();
        let mut problems = Vec::new();
        for locale in Locale::SHIPPED {
            let strings = Strings::for_system(locale, System::Windows);
            let sentence = notice_sentence(&strings, LONGEST);
            let (tree, _) = draw(&ctx, Vec::new(), &noticed(&blurred(), LONGEST), &strings);
            let galley = one_galley(&tree, &sentence, &format!("{locale:?}"));
            if galley.elided {
                let measures = notice_measures(&tree, &galley, &strings, ctx.theme());
                problems.push(format!("{locale:?}: cut: {measures}"));
            }
            if galley.rows.len() != 1 {
                problems.push(format!("{locale:?}: {} rows", galley.rows.len()));
            }
            let text = label_bounds(&tree, &sentence, "row");
            let button = bounds(tree.named(&strings.label(NOTICE_SKIP_ID)).expect("button"));
            let gap = button.left() - text.right();
            if gap.is_nan() || gap < space::X2 - 0.5 {
                problems.push(format!("{locale:?}: {text:?} {button:?}"));
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }

    /// A press of the row's button is reported.
    #[test]
    fn a_press_of_skip_is_reported() {
        let strings = Strings::for_system(Locale::En, System::Windows);
        let shown = noticed(&blurred(), "0.2.0");
        let ctx = themed();
        let (tree, output) = draw(&ctx, Vec::new(), &shown, &strings);
        assert!(!output.skip_pressed);
        let skip = tree.named(&strings.label(NOTICE_SKIP_ID)).expect("button");
        let mut pressed = false;
        click(&ctx, bounds(skip).center(), |ui| {
            pressed |= main_view(ui, &shown, strings.system(), &strings).skip_pressed;
        });
        assert!(pressed);
    }
}
