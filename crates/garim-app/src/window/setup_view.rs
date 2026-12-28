// SPDX-License-Identifier: GPL-3.0-or-later
//! The setup view's body (`docs/ui-spec.md` section 4.1): a required step
//! of first run, drawn in the main screen's place under its top bar while
//! [`crate::view_model::setup_step`] names one.
//!
//! Invariants:
//! - The view opens nothing and asks nothing itself: it reports its
//!   button, and the caller decides what a press does.
//! - The mask is drawn with the painter from the tray glyph's geometry
//!   (`assets/tray/mask-solid.svg`): no image file, no texture, and no
//!   accessibility node, since it is decoration.
//! - Nothing takes the keyboard focus by itself; the button is the one
//!   focusable control, and its focus ring shows only while it has the
//!   focus (egui gives none on a click).
//! - The still-missing screen (a restarted Garim still does not list Garim
//!   Camera) has two steps, each with one button: switch Garim Camera off
//!   and on in System Settings, then, once Garim saw it switched off, quit
//!   and open again; on macOS 14 only the second ([`still_missing_step`]).
//! - The button acts once per click and once per first press of Enter or
//!   Space, never on a held key's repeats ([`pressed`]).
//! - The ring of the waiting frames is drawn with the painter, has no
//!   accessibility node (the sentence, the frame's live region, carries
//!   the status) and reads no clock: its turn comes in as [`Ring`].

use std::f32::consts::PI;
use std::sync::Arc;
use std::time::Duration;

use egui::accesskit::{Live, Role};
use egui::epaint::PathShape;
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Color32, CornerRadius, FontSelection, Galley, Id, Painter, Pos2, Rect, Sense, Shape,
    Stroke, Ui, WidgetInfo, WidgetText, pos2, vec2,
};

use crate::i18n::Strings;
use crate::platform::SettingsLayout;
use crate::theme::fonts;
use crate::theme::tokens::{self, Palette, Rgba, TextToken, radius, size, space};
use crate::view_model::{DriverStep, SetupStep};
use crate::window::group::{focus_ring, pressed};

const ACCESS_TITLE_ID: &str = "setup-access-title";
const ACCESS_BODY_ID: &str = "setup-access-body";
const ACCESS_BUTTON_ID: &str = "setup-access-button";
const STEP_1_ID: &str = "setup-step-1";
const STEP_2_ID: &str = "setup-step-2";
const PROGRESS_1_ID: &str = "setup-progress-1";
const PROGRESS_2_ID: &str = "setup-progress-2";
const CHECKING_ID: &str = "setup-checking";
const CHECKING_UPDATE_ID: &str = "setup-checking-update";
const INSTALL_TITLE_ID: &str = "setup-install-title";
const INSTALL_BODY_15_ID: &str = "setup-install-body-15";
const INSTALL_BODY_14_ID: &str = "setup-install-body-14";
const OPEN_SETTINGS_ID: &str = "setup-open-settings";
const SWITCH_ON_TITLE_ID: &str = "setup-switch-on-title";
const SWITCH_ON_BODY_15_ID: &str = "setup-switch-on-body-15";
const SWITCH_ON_BODY_14_ID: &str = "setup-switch-on-body-14";
const RESTART_GARIM_TITLE_ID: &str = "setup-restart-garim-title";
const RESTART_GARIM_BODY_ID: &str = "setup-restart-garim-body";
const RESTART_ID: &str = "setup-restart";
const STILL_MISSING_TITLE_ID: &str = "setup-still-missing-title";
const STILL_MISSING_BODY_ID: &str = "setup-still-missing-body";
const REOPEN_TITLE_ID: &str = "setup-reopen-title";
const REOPEN_BODY_ID: &str = "setup-reopen-body";
const REOPEN_BODY_14_ID: &str = "setup-reopen-body-14";
const RESTART_FAILED_BODY_ID: &str = "setup-restart-failed-body";
const QUIT_ID: &str = "setup-quit";
const RESTART_MAC_TITLE_ID: &str = "setup-restart-mac-title";
const RESTART_MAC_BODY_ID: &str = "setup-restart-mac-body";
const MOVE_TITLE_ID: &str = "setup-move-title";
const MOVE_BODY_ID: &str = "setup-move-body";
const BLOCKED_TITLE_ID: &str = "setup-blocked-title";
const BLOCKED_BODY_ID: &str = "setup-blocked-body";
const FAILED_TITLE_ID: &str = "setup-failed-title";
const FAILED_BODY_ID: &str = "setup-failed-body";
const TRY_AGAIN_ID: &str = "setup-try-again";
const FINDING_TITLE_ID: &str = "setup-finding-title";
const FINDING_BODY_ID: &str = "setup-finding-body";
const UNREADABLE_TITLE_ID: &str = "setup-unreadable-title";
const UNREADABLE_BODY_ID: &str = "setup-unreadable-body";

/// The identifiers of `setup.ftl`, in the files' order, for the tests that
/// hold the files and the code to the same list.
#[cfg(test)]
pub(crate) const SETUP_IDS: &[&str] = &[
    ACCESS_TITLE_ID,
    ACCESS_BODY_ID,
    ACCESS_BUTTON_ID,
    STEP_1_ID,
    STEP_2_ID,
    PROGRESS_1_ID,
    PROGRESS_2_ID,
    CHECKING_ID,
    CHECKING_UPDATE_ID,
    INSTALL_TITLE_ID,
    INSTALL_BODY_15_ID,
    INSTALL_BODY_14_ID,
    OPEN_SETTINGS_ID,
    SWITCH_ON_TITLE_ID,
    SWITCH_ON_BODY_15_ID,
    SWITCH_ON_BODY_14_ID,
    RESTART_GARIM_TITLE_ID,
    RESTART_GARIM_BODY_ID,
    RESTART_ID,
    STILL_MISSING_TITLE_ID,
    STILL_MISSING_BODY_ID,
    REOPEN_TITLE_ID,
    REOPEN_BODY_ID,
    REOPEN_BODY_14_ID,
    RESTART_FAILED_BODY_ID,
    QUIT_ID,
    RESTART_MAC_TITLE_ID,
    RESTART_MAC_BODY_ID,
    MOVE_TITLE_ID,
    MOVE_BODY_ID,
    BLOCKED_TITLE_ID,
    BLOCKED_BODY_ID,
    FAILED_TITLE_ID,
    FAILED_BODY_ID,
    TRY_AGAIN_ID,
    FINDING_TITLE_ID,
    FINDING_BODY_ID,
    UNREADABLE_TITLE_ID,
    UNREADABLE_BODY_ID,
];

/// What the user did in the step in one pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SetupOutput {
    /// The step's button was activated (a click, or a first press of Enter
    /// or Space while it had the focus).
    pub(crate) primary_clicked: bool,
}

/// What the waiting frames show beyond their step: which sentence the
/// checking frame says, and the ring once it is due.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Waiting {
    /// An update's replacement of Garim Camera is not finished: the
    /// checking frame says the update is being finished. Words only.
    pub(crate) replacing: bool,
    /// The ring's turn; `None` before it is due. Drawn only on the
    /// checking and the finding frames ([`waiting_frame`]).
    pub(crate) ring: Option<Ring>,
}

/// The ring's turn as the caller reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ring {
    /// Since the waiting frame began.
    pub(crate) elapsed: Duration,
    /// The system's "Reduce motion" is on: the ring turns at half speed.
    /// Slowed, not stopped: a still indicator reads as a stalled process
    /// (Apple's guideline on progress indicators), and Bootstrap halves its
    /// spinner's speed under `prefers-reduced-motion`.
    pub(crate) reduce_motion: bool,
}

/// Whether `step` is a frame that waits by itself (checking, or the
/// finding frame): the frames with a ring.
pub(crate) fn waiting_frame(step: SetupStep) -> bool {
    matches!(
        step,
        SetupStep::Checking | SetupStep::Driver(DriverStep::Finding)
    )
}

/// The ring's outer diameter: `.spinner` (`design/components.css`).
const RING: f32 = 24.0;
/// The ring's stroke. No design token gives a stroke width, so this is
/// the ring's own: egui's own `Spinner` strokes 3 points (egui 0.37,
/// `spinner.rs`), and this ring is a little lighter at 24 points.
const RING_WIDTH: f32 = 2.5;
/// The ring's arc: three quarters of a turn, of constant length.
const RING_SWEEP: f32 = 1.5 * PI;
/// The points the arc is flattened to, ends included: one every 10
/// degrees, which keeps each chord within a twentieth of a point of the
/// circle at this size.
const RING_POINTS: usize = 28;

/// The ring's start angle after `ring.elapsed`, in radians clockwise from
/// twelve o'clock: one turn a second (as egui's `Spinner` and Primer's),
/// half that under "Reduce motion". A pure function of the time, so a
/// test can pin the turn.
pub(crate) fn ring_angle(ring: Ring) -> f32 {
    let turns_per_second = if ring.reduce_motion { 0.5 } else { 1.0 };
    let turns = (ring.elapsed.as_secs_f64() * turns_per_second).fract();
    (turns * std::f64::consts::TAU) as f32
}

/// Which of its two steps the still-missing screen (a restarted Garim
/// still does not list Garim Camera) shows: each says one act.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StillMissingStep {
    /// Switch Garim Camera off and on again in System Settings; its button
    /// opens the switch's pane.
    FixFirst,
    /// Quit Garim and open it again, then a restart of the Mac; its button
    /// quits.
    Reopen,
}

/// The still-missing screen's step in System Settings' `layout`, once
/// Garim has `seen_off` the extension switched off after the first step
/// was drawn: the switch first, on macOS 15 and later only (nobody has
/// measured whether macOS 14's page can switch an approved camera
/// extension off and on); quit and open again after a seen switch-off, and
/// on macOS 14 from the start. The one place that decides it: the view,
/// the button and the log all read its answer.
pub(super) fn still_missing_step(layout: SettingsLayout, seen_off: bool) -> StillMissingStep {
    match (layout, seen_off) {
        (SettingsLayout::SequoiaOrLater, false) => StillMissingStep::FixFirst,
        _ => StillMissingStep::Reopen,
    }
}

/// The side of the mask's square place, whose width the glyph's 16 units
/// span (7.5 points per unit); the glyph's centre is the place's centre.
const MASK: f32 = 120.0;
/// The tray glyph's viewBox side; the mask is drawn at `MASK / GLYPH`.
const GLYPH: f32 = 16.0;

/// What one screen of the setup view shows, by message identifier.
struct Content {
    /// The headline; the checking frame has none.
    title: Option<&'static str>,
    /// The sentence.
    body: &'static str,
    /// The button's label; three screens of the Garim Camera step and the
    /// checking frame have none.
    button: Option<&'static str>,
    /// Whether the mask is drawn above the text: on the camera access step
    /// and every screen of the Garim Camera step, not in the checking
    /// frame.
    mask: bool,
}

/// The content of `step`, with the sentence of System Settings' `settings`
/// layout where the path to the switch differs (ui-spec 4.1, the Garim
/// Camera step), on the checking frame the update's sentence while
/// `replacing`, and on the still-missing screen `still_missing`'s.
fn content(
    step: SetupStep,
    settings: SettingsLayout,
    replacing: bool,
    still_missing: StillMissingStep,
) -> Content {
    use DriverStep as S;
    let by_layout = |newer, sonoma| match settings {
        SettingsLayout::Sonoma => sonoma,
        SettingsLayout::SequoiaOrLater => newer,
    };
    let screen = |title, body, button| Content {
        title: Some(title),
        body,
        button,
        mask: true,
    };
    match step {
        SetupStep::CameraAccess => screen(ACCESS_TITLE_ID, ACCESS_BODY_ID, Some(ACCESS_BUTTON_ID)),
        SetupStep::Checking => Content {
            title: None,
            body: if replacing {
                CHECKING_UPDATE_ID
            } else {
                CHECKING_ID
            },
            button: None,
            mask: false,
        },
        SetupStep::Driver(step) => match step {
            S::Install => screen(
                INSTALL_TITLE_ID,
                by_layout(INSTALL_BODY_15_ID, INSTALL_BODY_14_ID),
                Some(OPEN_SETTINGS_ID),
            ),
            S::SwitchOn => screen(
                SWITCH_ON_TITLE_ID,
                by_layout(SWITCH_ON_BODY_15_ID, SWITCH_ON_BODY_14_ID),
                Some(OPEN_SETTINGS_ID),
            ),
            S::RestartGarim => screen(
                RESTART_GARIM_TITLE_ID,
                RESTART_GARIM_BODY_ID,
                Some(RESTART_ID),
            ),
            S::StillMissing => {
                let (title, body, button) = still_missing_ids(still_missing, settings);
                screen(title, body, Some(button))
            }
            S::RestartFailed => screen(
                RESTART_GARIM_TITLE_ID,
                RESTART_FAILED_BODY_ID,
                Some(QUIT_ID),
            ),
            S::RestartMac => screen(RESTART_MAC_TITLE_ID, RESTART_MAC_BODY_ID, None),
            S::MoveToApplications => screen(MOVE_TITLE_ID, MOVE_BODY_ID, Some(QUIT_ID)),
            S::Blocked => screen(BLOCKED_TITLE_ID, BLOCKED_BODY_ID, None),
            S::Failed => screen(FAILED_TITLE_ID, FAILED_BODY_ID, Some(TRY_AGAIN_ID)),
            S::Finding => screen(FINDING_TITLE_ID, FINDING_BODY_ID, None),
            S::Unreadable => screen(UNREADABLE_TITLE_ID, UNREADABLE_BODY_ID, Some(TRY_AGAIN_ID)),
        },
    }
}

/// The still-missing screen's headline, sentence and button at `step` in
/// `settings`' layout. On macOS 14 the screen starts at the second step:
/// its headline states the fact and its sentence carries both acts.
fn still_missing_ids(
    step: StillMissingStep,
    settings: SettingsLayout,
) -> (&'static str, &'static str, &'static str) {
    match (step, settings) {
        (StillMissingStep::FixFirst, _) => (
            STILL_MISSING_TITLE_ID,
            STILL_MISSING_BODY_ID,
            OPEN_SETTINGS_ID,
        ),
        (StillMissingStep::Reopen, SettingsLayout::SequoiaOrLater) => {
            (REOPEN_TITLE_ID, REOPEN_BODY_ID, QUIT_ID)
        }
        (StillMissingStep::Reopen, SettingsLayout::Sonoma) => {
            (STILL_MISSING_TITLE_ID, REOPEN_BODY_14_ID, QUIT_ID)
        }
    }
}

/// Draws `step` into `ui`, whose whole rect is the block under the top bar
/// less its side margins: from the top, 24 points down, the progress bar
/// and the step label when `progress` is given, then the mask (in the
/// checking frame an empty place of the same height, so the text does not
/// jump between screens), the headline and the sentence
/// centred as one column, and the step's button, if it has one, the
/// block's width at its bottom, 16 points up. Where the path in System
/// Settings differs, the sentence is `settings`'. The still-missing screen
/// shows `still_missing` ([`still_missing_step`]); every other screen
/// ignores it. On the checking and the finding frames `waiting` gives the
/// checking sentence and the ring, one gap below the sentence. Never fails.
pub(crate) fn setup_view(
    ui: &mut Ui,
    step: SetupStep,
    progress: Option<(u8, u8)>,
    settings: SettingsLayout,
    still_missing: StillMissingStep,
    strings: &Strings,
    waiting: Waiting,
) -> SetupOutput {
    let palette = tokens::palette(ui.ctx().theme());
    let area = ui.max_rect();
    let content = content(step, settings, waiting.replacing, still_missing);
    let top = match progress {
        Some(progress) => progress_bar(ui, area, progress, strings, palette) + space::X6,
        None => area.top() + space::X6,
    };
    if content.mask {
        let mask_at = pos2(area.center().x - MASK / 2.0, top);
        mask(
            ui.painter(),
            Rect::from_min_size(mask_at, vec2(MASK, MASK)),
            palette,
        );
    }
    let text_bottom = text_block(
        ui,
        (area, top + MASK + space::X6),
        &content,
        strings,
        palette,
    );
    if let Some(turn) = waiting.ring.filter(|_| waiting_frame(step)) {
        let centre = pos2(area.center().x, text_bottom + space::X6 + RING / 2.0);
        ring(ui.painter(), centre, ring_angle(turn), palette);
    }
    let primary_clicked = content
        .button
        .is_some_and(|id| bottom_button(ui, area, &strings.label(id), palette));
    SetupOutput { primary_clicked }
}

/// The headline, if `content` has one, and the sentence, centred in
/// `area`'s width as one column from `top` down. The headline is a polite
/// live region, and so is the sentence of the checking frame, which has no
/// headline: a step that changes by itself (checking to a Garim Camera
/// screen, or to the camera access step) is announced without moving the
/// focus. Returns the bottom of the sentence.
fn text_block(
    ui: &Ui,
    (area, top): (Rect, f32),
    content: &Content,
    strings: &Strings,
    palette: &Palette,
) -> f32 {
    let title = content
        .title
        .map(|id| (id, &tokens::T8_BOLD, palette.fg_neutral, Role::Heading));
    let body = (
        content.body,
        &tokens::T5_REGULAR,
        palette.fg_neutral_muted,
        Role::Label,
    );
    let mut y = top;
    let mut last_bottom = top;
    for (index, (id, token, colour, role)) in title.into_iter().chain([body]).enumerate() {
        let text = strings.label(id);
        let galley = layout(ui, &text, token, colour, area.width());
        let at = (id, pos2(area.center().x, y));
        let (bottom, node) = text_node(ui, at, galley, role, &text);
        if index == 0 {
            ui.ctx()
                .accesskit_node_builder(node, |node| node.set_live(Live::Polite));
        }
        last_bottom = bottom;
        y = bottom + space::X2;
    }
    last_bottom
}

/// The waiting frames' ring centred on `centre`: a three-quarter arc
/// starting `angle` radians clockwise from twelve o'clock, stroked in the
/// accent colour (`bg-brand-solid`, as the mask above it). An accent mark
/// beside the sentence that says the status: its contrast with the block
/// is the recorded exception of its row in `theme::contrast`. No node.
fn ring(painter: &Painter, centre: Pos2, angle: f32, palette: &Palette) {
    let radius = (RING - RING_WIDTH) / 2.0;
    let points = (0..RING_POINTS)
        .map(|step| {
            let at = angle + RING_SWEEP * step as f32 / (RING_POINTS - 1) as f32;
            // Clockwise on screen, where y grows downwards.
            centre + radius * vec2(at.sin(), -at.cos())
        })
        .collect();
    let stroke = Stroke::new(RING_WIDTH, palette.bg_brand_solid.color32());
    painter.add(PathShape::line(points, stroke));
}

/// The points of each ring a pass painted: its open paths stroked
/// [`RING_WIDTH`] wide in `bg-brand-solid` (the mask's ear loops are
/// wider).
#[cfg(test)]
pub(crate) fn painted_rings(tree: &crate::window::test_support::Tree) -> Vec<Vec<Pos2>> {
    let brand = tokens::palette(egui::Theme::Light).bg_brand_solid.color32();
    let mut rings = Vec::new();
    crate::window::test_support::each_shape(tree, &mut |shape| {
        let Shape::Path(path) = shape else { return };
        let stroked = matches!(path.stroke.color, egui::epaint::ColorMode::Solid(c) if c == brand);
        if !path.closed && stroked && path.stroke.width == RING_WIDTH {
            rings.push(path.points.clone());
        }
    });
    rings
}

/// The step's button named `name`, `area`'s width at its bottom, 16
/// points up ([`brand_button`]); whether it was pressed.
fn bottom_button(ui: &Ui, area: Rect, name: &str, palette: &Palette) -> bool {
    let button = Rect::from_min_max(
        pos2(area.left(), area.bottom() - space::X4 - size::BUTTON_LARGE),
        pos2(area.right(), area.bottom() - space::X4),
    );
    brand_button(ui, button, name, palette)
}

/// `.step-progress` at the top of `area`, 24 points down: `total` segments
/// one `space-x1` high and apart, the `reached` ones in `bg-brand-solid`
/// and the rest in the segmented control's track (`bg-neutral-weak-alpha`),
/// with one accessible node (a label reading "Step n of 2", never a focus
/// stop), then the step label under it, which has no node. Returns the
/// bottom of the step label.
fn progress_bar(
    ui: &Ui,
    area: Rect,
    (reached, total): (u8, u8),
    strings: &Strings,
    palette: &Palette,
) -> f32 {
    let top = area.top() + space::X6;
    let count = f32::from(total.max(1));
    let width = (area.width() - space::X1 * (count - 1.0)) / count;
    let corners = CornerRadius::same((space::X1 / 2.0) as u8);
    for index in 0..total {
        let left = area.left() + f32::from(index) * (width + space::X1);
        let segment = Rect::from_min_size(pos2(left, top), vec2(width, space::X1));
        let fill = if index < reached {
            palette.bg_brand_solid
        } else {
            palette.bg_neutral_weak_alpha
        };
        ui.painter().rect_filled(segment, corners, fill.color32());
    }
    let (name_id, label_id) = if reached <= 1 {
        (PROGRESS_1_ID, STEP_1_ID)
    } else {
        (PROGRESS_2_ID, STEP_2_ID)
    };
    // One plain label says the step: a progress indicator without a number
    // reads as busy or indeterminate on AccessKit's adapters (AT-SPI
    // `Indeterminate`; on Windows a progress bar with no range), and the
    // visible "Step n" gets no node, so the step is said once.
    let bar = Rect::from_min_max(pos2(area.left(), top), pos2(area.right(), top + space::X1));
    let name = strings.label(name_id);
    let response = ui.interact(bar, ui.scope_id().with(name_id), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &name));
    let galley = layout(
        ui,
        &strings.label(label_id),
        &tokens::T4_MEDIUM,
        palette.fg_neutral_muted,
        area.width(),
    );
    let at = pos2(area.center().x, top + space::X1 + space::X2);
    let bottom = galley.rect.translate(at.to_vec2()).bottom();
    ui.painter().galley(at, galley, Color32::PLACEHOLDER);
    bottom
}

/// `text` in `token` and `colour`, wrapped to `width` and centred on its
/// position.
fn layout(ui: &Ui, text: &str, token: &TextToken, colour: Rgba, width: f32) -> Arc<Galley> {
    let rich = WidgetText::from(fonts::rich(text, token).color(colour.color32()));
    let job = rich.into_layout_job(ui.style(), FontSelection::Default, Align::Min);
    let mut job: LayoutJob = Arc::unwrap_or_clone(job);
    job.wrap = TextWrapping::wrap_at_width(width);
    job.halign = Align::Center;
    ui.painter().layout_job(job)
}

/// Paints `galley` centred on `at` (its top) and gives it a node of `role`
/// named `text`, under a key of `id`. Returns the bottom of the text and
/// the node's id.
fn text_node(
    ui: &Ui,
    (id, at): (&str, Pos2),
    galley: Arc<Galley>,
    role: Role,
    text: &str,
) -> (f32, Id) {
    let rect = galley.rect.translate(at.to_vec2());
    ui.painter().galley(at, galley, Color32::PLACEHOLDER);
    let response = ui.interact(rect, ui.scope_id().with(id), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(role, true, text));
    (rect.bottom(), response.id)
}

/// `.btn.l.brand.block-w` at `rect`: a focusable button named `name`, its
/// label on one row in `t6-bold` and `fg-on-brand-solid`, its fill
/// `bg-brand-solid`, or the pressed token while hovered or held (the
/// design system has no hover rule of its own, as for the main view's
/// solid buttons), its focus ring the controls'. It never takes the focus
/// by itself. A sibling of the main view's `solid_button`, which is fixed
/// to `.btn.s`'s neutral fill and its 8-point radius; `.btn.l` has 12.
/// Whether it was pressed ([`pressed`]).
fn brand_button(ui: &Ui, rect: Rect, name: &str, palette: &Palette) -> bool {
    let key = ui.scope_id().with("garim-setup-button");
    let response = ui.interact(rect, key, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let fill = if response.hovered() || response.is_pointer_button_down_on() {
        palette.bg_brand_solid_pressed
    } else {
        palette.bg_brand_solid
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(radius::R3 as u8), fill.color32());
    let label = layout(
        ui,
        name,
        &tokens::T6_BOLD,
        palette.fg_on_brand_solid,
        f32::INFINITY,
    );
    let at = pos2(rect.center().x, rect.center().y - label.size().y / 2.0);
    painter.galley(at, label, Color32::PLACEHOLDER);
    if response.has_focus() {
        focus_ring(painter, rect, radius::R3, palette);
    }
    pressed(ui, &response)
}

/// The mask glyph (the tray's solid mask, `assets/tray/mask-solid.svg`),
/// drawn large in `bg-brand-solid` across `rect`'s width: its body one
/// convex polygon, its two ear loops stroked along their centrelines. No
/// image, no texture, no node.
fn mask(painter: &Painter, rect: Rect, palette: &Palette) {
    let unit = rect.width() / GLYPH;
    let at = |point: Pos2| rect.min + point.to_vec2() * unit;
    let brand = palette.bg_brand_solid.color32();
    let body = body_outline().into_iter().map(at).collect();
    painter.add(Shape::convex_polygon(body, brand, Stroke::NONE));
    for left in [true, false] {
        let centreline = loop_centreline(left).into_iter().map(at).collect();
        let stroke = Stroke::new(LOOP_WIDTH * unit, brand);
        painter.add(PathShape::line(centreline, stroke));
    }
}

/// The points each curve of the drawing is flattened to, both ends
/// included; at 7.5 points per unit the chords stay within a fraction of
/// a point of the curve.
const CURVE_POINTS: usize = 10;

/// The y of the nose's control point: the upper slope's line through
/// (3.9, 4.18) and (7.15, 3.05), extended to x 8, a few thousandths of a
/// unit from the file's 2.75. With the control on the slope's line the
/// curve leaves the slope in the slope's own direction (the join is
/// tangent-continuous), so the flattened outline stays convex, as
/// `Shape::convex_polygon` needs, at any number of points per curve.
const NOSE_Y: f32 = 3.05 - 0.85 * (4.18 - 3.05) / (7.15 - 3.9);
/// The chin's control point, the nose's mirrored about y 8.
const CHIN_Y: f32 = GLYPH - NOSE_Y;

/// The radius of a loop's centreline, midway between the file's outer
/// arc (2.5) and inner arc (1.5), and the loop's width.
const LOOP_RADIUS: f32 = 2.0;
const LOOP_WIDTH: f32 = 1.0;

/// The body's outline in glyph units (16-unit grid), clockwise, its six
/// quadratic corners flattened and joined by the file's straight edges;
/// convex.
fn body_outline() -> Vec<Pos2> {
    let curves = [
        [pos2(3.0, 5.5), pos2(3.0, 4.5), pos2(3.9, 4.18)],
        [pos2(7.15, 3.05), pos2(8.0, NOSE_Y), pos2(8.85, 3.05)],
        [pos2(12.1, 4.18), pos2(13.0, 4.5), pos2(13.0, 5.5)],
        [pos2(13.0, 10.5), pos2(13.0, 11.5), pos2(12.1, 11.82)],
        [pos2(8.85, 12.95), pos2(8.0, CHIN_Y), pos2(7.15, 12.95)],
        [pos2(3.9, 11.82), pos2(3.0, 11.5), pos2(3.0, 10.5)],
    ];
    let mut outline = Vec::with_capacity(curves.len() * CURVE_POINTS);
    for [start, control, end] in curves {
        for step in 0..CURVE_POINTS {
            let t = step as f32 / (CURVE_POINTS - 1) as f32;
            let point = start.lerp(control, t).lerp(control.lerp(end, t), t);
            // A repeated point would make a zero turn in the polygon.
            if outline.last() != Some(&point) {
                outline.push(point);
            }
        }
    }
    outline
}

/// One ear loop's centreline in glyph units: from inside the body at
/// (4, 5.5) out along the upper arm, round the upper arc, down the
/// straight piece at x 0.5, round the lower arc and back along the lower
/// arm to (4, 10.5); the left loop, or its mirror about x 8.
fn loop_centreline(left: bool) -> Vec<Pos2> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let arc = |centre_y: f32, from: f32, to: f32| {
        (0..CURVE_POINTS).map(move |step| {
            let angle = from + (to - from) * step as f32 / (CURVE_POINTS - 1) as f32;
            pos2(2.5, centre_y) + LOOP_RADIUS * vec2(angle.cos(), angle.sin())
        })
    };
    std::iter::once(pos2(4.0, 5.5))
        .chain(arc(7.5, -FRAC_PI_2, -PI))
        .chain(arc(8.5, PI, FRAC_PI_2))
        .chain(std::iter::once(pos2(4.0, 10.5)))
        .map(|point| {
            if left {
                point
            } else {
                pos2(GLYPH - point.x, point.y)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;
    use crate::platform::System;
    use crate::window::test_support::{
        Tree, bounds, click, each_shape, frame, key, painted_texts, themed,
    };
    use egui::accesskit::{Action, Live, Node};

    const STEP: SetupStep = SetupStep::CameraAccess;
    const LAYOUTS: [SettingsLayout; 2] = [SettingsLayout::SequoiaOrLater, SettingsLayout::Sonoma];

    /// The block as the app lays it out under the bar: the window's width
    /// less its side margins, from below the bar to the window's bottom.
    fn block(ui: &mut Ui, strings: &Strings) -> SetupOutput {
        showing(ui, strings, (STEP, None, SettingsLayout::SequoiaOrLater))
    }

    /// [`block`] showing `step` with `progress` in `layout`.
    fn showing(
        ui: &mut Ui,
        strings: &Strings,
        shown: (SetupStep, Option<(u8, u8)>, SettingsLayout),
    ) -> SetupOutput {
        showing_with(ui, strings, shown, Waiting::default())
    }

    /// [`showing`] with `waiting`'s sentence and ring.
    fn showing_with(
        ui: &mut Ui,
        strings: &Strings,
        shown: (SetupStep, Option<(u8, u8)>, SettingsLayout),
        waiting: Waiting,
    ) -> SetupOutput {
        showing_as(ui, strings, shown, first_shown(shown.2), waiting)
    }

    /// The still-missing screen's step every helper shows unless a test
    /// names one: what a successor shows before any switch-off was seen.
    fn first_shown(layout: SettingsLayout) -> StillMissingStep {
        still_missing_step(layout, false)
    }

    /// [`showing_with`] with the still-missing screen at `still_missing`.
    fn showing_as(
        ui: &mut Ui,
        strings: &Strings,
        (step, progress, layout): (SetupStep, Option<(u8, u8)>, SettingsLayout),
        still_missing: StillMissingStep,
        waiting: Waiting,
    ) -> SetupOutput {
        let full = ui.max_rect();
        let inner = Rect::from_min_max(
            pos2(full.left() + space::X4, full.top() + size::TOPBAR),
            pos2(full.right() - space::X4, full.bottom()),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            setup_view(ui, step, progress, layout, still_missing, strings, waiting)
        })
        .inner
    }

    /// The tree of one pass showing `step` without progress, with `waiting`.
    fn waiting_tree(strings: &Strings, step: SetupStep, waiting: Waiting) -> Tree {
        frame(&themed(), Vec::new(), |ui| {
            let shown = (step, None, SettingsLayout::SequoiaOrLater);
            showing_with(ui, strings, shown, waiting);
        })
    }

    /// A ring turned `ms` milliseconds since its frame began.
    fn ring_at(ms: u64, reduce_motion: bool) -> Ring {
        Ring {
            elapsed: Duration::from_millis(ms),
            reduce_motion,
        }
    }

    const FINDING: SetupStep = SetupStep::Driver(DriverStep::Finding);

    /// The checking frame says the update while the driver replaces Garim
    /// Camera, and the ordinary sentence otherwise; either is the frame's
    /// polite live region.
    #[test]
    fn the_checking_frame_says_the_update_while_replacing() {
        let strings = english();
        for (replacing, said, unsaid) in [
            (false, CHECKING_ID, CHECKING_UPDATE_ID),
            (true, CHECKING_UPDATE_ID, CHECKING_ID),
        ] {
            let waiting = Waiting {
                replacing,
                ring: None,
            };
            let tree = waiting_tree(&strings, SetupStep::Checking, waiting);
            let texts = tree.texts();
            assert!(texts.contains(&strings.label(said)), "{replacing}");
            assert!(!texts.contains(&strings.label(unsaid)), "{replacing}");
            let sentence = node(&tree, &strings, said);
            assert_eq!(sentence.live(), Some(Live::Polite), "{replacing}");
            assert_eq!(sentence.role(), Role::Label, "{replacing}");
        }
        assert_ne!(
            strings.label(CHECKING_ID),
            strings.label(CHECKING_UPDATE_ID)
        );
    }

    /// The finding frame keeps its headline and sentence whatever
    /// `replacing` says.
    #[test]
    fn the_finding_frame_keeps_its_words() {
        let strings = english();
        for replacing in [false, true] {
            let waiting = Waiting {
                replacing,
                ring: Some(ring_at(1_500, false)),
            };
            let tree = waiting_tree(&strings, FINDING, waiting);
            let title = node(&tree, &strings, FINDING_TITLE_ID);
            assert_eq!(title.role(), Role::Heading, "{replacing}");
            let body = node(&tree, &strings, FINDING_BODY_ID);
            assert_eq!(body.role(), Role::Label, "{replacing}");
            let texts = tree.texts();
            for id in [CHECKING_ID, CHECKING_UPDATE_ID] {
                assert!(!texts.contains(&strings.label(id)), "{replacing} {id}");
            }
        }
    }

    /// The centre of the circle through `a`, `b` and `c`.
    fn circumcentre(a: Pos2, b: Pos2, c: Pos2) -> Pos2 {
        let d = 2.0 * (a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y));
        let sq = |p: Pos2| p.x * p.x + p.y * p.y;
        let x = (sq(a) * (b.y - c.y) + sq(b) * (c.y - a.y) + sq(c) * (a.y - b.y)) / d;
        let y = (sq(a) * (c.x - b.x) + sq(b) * (a.x - c.x) + sq(c) * (b.x - a.x)) / d;
        pos2(x, y)
    }

    /// The angle of `point` about `centre` in degrees, clockwise on screen
    /// from twelve o'clock, in 0..360.
    fn clockwise_degrees(centre: Pos2, point: Pos2) -> f32 {
        let offset = point - centre;
        offset.x.atan2(-offset.y).to_degrees().rem_euclid(360.0)
    }

    /// The painted ring of the checking frame at `ring`: its centre and
    /// the clockwise angles of its first and last points.
    fn drawn_ring(ring: Ring) -> (Pos2, f32, f32) {
        let strings = english();
        let waiting = Waiting {
            replacing: false,
            ring: Some(ring),
        };
        let tree = waiting_tree(&strings, SetupStep::Checking, waiting);
        let rings = painted_rings(&tree);
        let [points] = &rings[..] else {
            panic!("one ring: {rings:?}")
        };
        let (first, last) = (points[0], points[points.len() - 1]);
        let centre = circumcentre(first, points[points.len() / 2], last);
        let start = clockwise_degrees(centre, first);
        (centre, start, clockwise_degrees(centre, last))
    }

    /// The ring at 1.1 s and 1.35 s after its frame began: its start angle
    /// (the pure function's and the painted arc's first point) is
    /// `expected_at_first` degrees, then `turn` degrees further clockwise.
    fn assert_turn(reduce_motion: bool, expected_at_first: f32, turn: f32) {
        let degrees = |ms| ring_angle(ring_at(ms, reduce_motion)).to_degrees();
        let (first, second) = (degrees(1_100), degrees(1_350));
        assert!((first - expected_at_first).abs() < 0.01, "{first}");
        let turned = (second - first).rem_euclid(360.0);
        assert!((turned - turn).abs() < 0.01, "{turned}");
        let (_, first, last) = drawn_ring(ring_at(1_100, reduce_motion));
        assert!((first - expected_at_first).abs() < 1.0, "drawn {first}");
        // Three quarters, clockwise from the start.
        let sweep = (last - first).rem_euclid(360.0);
        assert!((sweep - 270.0).abs() < 1.0, "sweep {sweep}");
        let (_, second, _) = drawn_ring(ring_at(1_350, reduce_motion));
        let turned = (second - first).rem_euclid(360.0);
        assert!((turned - turn).abs() < 1.0, "drawn {turned}");
    }

    #[test]
    fn the_ring_turns_a_quarter_in_a_quarter_second() {
        // 1.1 turns: 36 degrees past twelve.
        assert_turn(false, 36.0, 90.0);
    }

    #[test]
    fn under_reduce_motion_the_ring_turns_an_eighth_in_a_quarter_second() {
        // 0.55 turns: 198 degrees past twelve.
        assert_turn(true, 198.0, 45.0);
    }

    /// Given a ring, the view draws it on checking and on the finding frame
    /// only: 24 points across, centred, one gap below the sentence, in the
    /// window, with no node of its own.
    #[test]
    fn the_view_draws_a_ring_only_on_the_waiting_and_finding_frames() {
        let strings = english();
        let window =
            Rect::from_min_size(Pos2::ZERO, vec2(size::WINDOW_WIDTH, tokens::WINDOW_HEIGHT));
        for (step, progress, layout, [_, body, _]) in every_screen() {
            let mut centre_x = f32::NAN;
            let tree = frame(&themed(), Vec::new(), |ui| {
                centre_x = ui.max_rect().center().x;
                let waiting = Waiting {
                    replacing: false,
                    ring: Some(ring_at(1_500, false)),
                };
                showing_with(ui, &strings, (step, progress, layout), waiting);
            });
            let rings = painted_rings(&tree);
            let case = format!("{step:?} {progress:?} {layout:?}");
            if !matches!(step, SetupStep::Checking | FINDING) {
                assert!(rings.is_empty(), "{case}");
                continue;
            }
            assert_eq!(rings.len(), 1, "{case}");
            let points = &rings[0];
            let last = points.len() - 1;
            let centre = circumcentre(points[0], points[last / 2], points[last]);
            let outer = centre.distance(points[0]) + RING_WIDTH / 2.0;
            assert!((outer - 12.0).abs() < 0.25, "{case}: {outer}");
            assert!((centre.x - centre_x).abs() < 0.5, "{case}: {centre:?}");
            let drawn = Rect::from_center_size(centre, vec2(2.0 * outer, 2.0 * outer));
            let sentence = bounds(node(&tree, &strings, body.expect("a sentence")));
            let gap = drawn.top() - sentence.bottom();
            assert!((gap - space::X6).abs() < 0.5, "{case}: {gap}");
            assert!(window.contains_rect(drawn), "{case}: {drawn:?}");
            for node in &tree.nodes {
                assert!(!drawn.contains_rect(bounds(node)), "{case}: {node:?}");
            }
        }
    }

    /// The tree of one pass showing `step` (a Garim Camera screen) in step
    /// 1's progress and `layout`.
    fn tree_of(strings: &Strings, step: SetupStep, layout: SettingsLayout) -> Tree {
        frame(&themed(), Vec::new(), |ui| {
            showing(ui, strings, (step, Some((1, 2)), layout));
        })
    }

    /// The nodes that take the keyboard focus.
    fn focusable(tree: &Tree) -> Vec<&Node> {
        tree.nodes
            .iter()
            .filter(|node| node.supports_action(Action::Focus))
            .collect()
    }

    /// `step` draws `title` as its heading, `body` as its sentence and
    /// `button` as its one focusable control, or none.
    fn assert_screen(step: DriverStep, title: &str, body: &str, button: Option<&str>) {
        let strings = english();
        let tree = tree_of(
            &strings,
            SetupStep::Driver(step),
            SettingsLayout::SequoiaOrLater,
        );
        assert_eq!(
            node(&tree, &strings, title).role(),
            Role::Heading,
            "{step:?}"
        );
        assert_eq!(node(&tree, &strings, body).role(), Role::Label, "{step:?}");
        let focusable = focusable(&tree);
        let names: Vec<_> = focusable.iter().filter_map(|node| node.label()).collect();
        let expected: Vec<String> = button.map(|id| strings.label(id)).into_iter().collect();
        assert_eq!(names, expected, "{step:?}");
        if let Some(id) = button {
            assert_eq!(node(&tree, &strings, id).role(), Role::Button, "{step:?}");
        }
    }

    #[test]
    fn install_shows_its_headline_sentence_and_its_button_or_none() {
        assert_screen(
            DriverStep::Install,
            INSTALL_TITLE_ID,
            INSTALL_BODY_15_ID,
            Some(OPEN_SETTINGS_ID),
        );
    }

    #[test]
    fn switch_on_shows_its_headline_sentence_and_its_button_or_none() {
        assert_screen(
            DriverStep::SwitchOn,
            SWITCH_ON_TITLE_ID,
            SWITCH_ON_BODY_15_ID,
            Some(OPEN_SETTINGS_ID),
        );
    }

    #[test]
    fn restart_garim_shows_its_headline_sentence_and_its_button_or_none() {
        assert_screen(
            DriverStep::RestartGarim,
            RESTART_GARIM_TITLE_ID,
            RESTART_GARIM_BODY_ID,
            Some(RESTART_ID),
        );
    }

    const STILL_MISSING: SetupStep = SetupStep::Driver(DriverStep::StillMissing);

    /// The still-missing screen in `layout` at `still_missing` draws
    /// `title` as its heading, `body` as its sentence and `button` as its
    /// one focusable control.
    fn assert_still_missing(
        layout: SettingsLayout,
        still_missing: StillMissingStep,
        [title, body, button]: [&str; 3],
    ) {
        let strings = english();
        let tree = frame(&themed(), Vec::new(), |ui| {
            let shown = (STILL_MISSING, Some((1, 2)), layout);
            showing_as(ui, &strings, shown, still_missing, Waiting::default());
        });
        let case = format!("{layout:?} {still_missing:?}");
        let heading = tree.of_role(Role::Heading).expect("a heading");
        assert_eq!(
            heading.label(),
            Some(strings.label(title).as_str()),
            "{case}"
        );
        assert_eq!(heading.live(), Some(Live::Polite), "{case}");
        assert_eq!(node(&tree, &strings, body).role(), Role::Label, "{case}");
        let names: Vec<_> = focusable(&tree).iter().filter_map(|n| n.label()).collect();
        assert_eq!(names, [strings.label(button).as_str()], "{case}");
        assert_eq!(node(&tree, &strings, button).role(), Role::Button, "{case}");
    }

    /// Before a switch-off was seen, on macOS 15 and later: the fact, the
    /// switch, and System Settings' button.
    #[test]
    fn still_missing_first_shows_the_fact_the_switch_and_open_settings() {
        assert_eq!(
            still_missing_step(SettingsLayout::SequoiaOrLater, false),
            StillMissingStep::FixFirst
        );
        assert_still_missing(
            SettingsLayout::SequoiaOrLater,
            StillMissingStep::FixFirst,
            [
                STILL_MISSING_TITLE_ID,
                STILL_MISSING_BODY_ID,
                OPEN_SETTINGS_ID,
            ],
        );
    }

    /// After a switch-off was seen, on macOS 15 and later: quit and open
    /// again, a Mac restart if that fails, and the quit button.
    #[test]
    fn still_missing_after_a_seen_off_shows_reopen_and_quit() {
        assert_eq!(
            still_missing_step(SettingsLayout::SequoiaOrLater, true),
            StillMissingStep::Reopen
        );
        assert_still_missing(
            SettingsLayout::SequoiaOrLater,
            StillMissingStep::Reopen,
            [REOPEN_TITLE_ID, REOPEN_BODY_ID, QUIT_ID],
        );
    }

    /// On macOS 14 the switch is never asked for: the screen is the second
    /// step from the start, under the fact's headline, with one sentence.
    #[test]
    fn on_macos_14_the_screen_starts_at_the_second_step() {
        for seen_off in [false, true] {
            let step = still_missing_step(SettingsLayout::Sonoma, seen_off);
            assert_eq!(step, StillMissingStep::Reopen, "{seen_off}");
        }
        assert_still_missing(
            SettingsLayout::Sonoma,
            StillMissingStep::Reopen,
            [STILL_MISSING_TITLE_ID, REOPEN_BODY_14_ID, QUIT_ID],
        );
        let strings = english();
        let tree = frame(&themed(), Vec::new(), |ui| {
            let shown = (STILL_MISSING, Some((1, 2)), SettingsLayout::Sonoma);
            showing_as(
                ui,
                &strings,
                shown,
                StillMissingStep::Reopen,
                Waiting::default(),
            );
        });
        let texts = tree.texts();
        for id in [REOPEN_TITLE_ID, REOPEN_BODY_ID, STILL_MISSING_BODY_ID] {
            assert!(!texts.contains(&strings.label(id)), "{id}");
        }
    }

    /// The two steps' headlines differ, so the change between them is
    /// announced by the headline's live region as any screen change is.
    #[test]
    fn the_two_steps_have_different_headlines() {
        let strings = english();
        assert_ne!(
            strings.label(STILL_MISSING_TITLE_ID),
            strings.label(REOPEN_TITLE_ID)
        );
    }

    #[test]
    fn restart_failed_shows_the_restart_headline_its_sentence_and_quit() {
        assert_screen(
            DriverStep::RestartFailed,
            RESTART_GARIM_TITLE_ID,
            RESTART_FAILED_BODY_ID,
            Some(QUIT_ID),
        );
    }

    #[test]
    fn restart_mac_shows_its_headline_sentence_and_its_button_or_none() {
        assert_screen(
            DriverStep::RestartMac,
            RESTART_MAC_TITLE_ID,
            RESTART_MAC_BODY_ID,
            None,
        );
    }

    #[test]
    fn move_to_applications_shows_its_headline_sentence_and_its_button_or_none() {
        assert_screen(
            DriverStep::MoveToApplications,
            MOVE_TITLE_ID,
            MOVE_BODY_ID,
            Some(QUIT_ID),
        );
    }

    #[test]
    fn blocked_shows_its_headline_sentence_and_its_button_or_none() {
        assert_screen(DriverStep::Blocked, BLOCKED_TITLE_ID, BLOCKED_BODY_ID, None);
    }

    #[test]
    fn failed_shows_its_headline_sentence_and_its_button_or_none() {
        assert_screen(
            DriverStep::Failed,
            FAILED_TITLE_ID,
            FAILED_BODY_ID,
            Some(TRY_AGAIN_ID),
        );
    }

    #[test]
    fn finding_shows_its_headline_sentence_and_no_button() {
        assert_screen(DriverStep::Finding, FINDING_TITLE_ID, FINDING_BODY_ID, None);
    }

    #[test]
    fn unreadable_shows_its_headline_sentence_and_its_button() {
        assert_screen(
            DriverStep::Unreadable,
            UNREADABLE_TITLE_ID,
            UNREADABLE_BODY_ID,
            Some(TRY_AGAIN_ID),
        );
    }

    #[test]
    fn each_layout_has_its_own_sentence() {
        let strings = english();
        let cases = [
            (DriverStep::Install, INSTALL_BODY_15_ID, INSTALL_BODY_14_ID),
            (
                DriverStep::SwitchOn,
                SWITCH_ON_BODY_15_ID,
                SWITCH_ON_BODY_14_ID,
            ),
        ];
        for (step, newer, sonoma) in cases {
            let step = SetupStep::Driver(step);
            let texts = tree_of(&strings, step, SettingsLayout::SequoiaOrLater).texts();
            assert!(texts.contains(&strings.label(newer)), "{step:?}");
            assert!(!texts.contains(&strings.label(sonoma)), "{step:?}");
            let texts = tree_of(&strings, step, SettingsLayout::Sonoma).texts();
            assert!(texts.contains(&strings.label(sonoma)), "{step:?}");
            assert!(!texts.contains(&strings.label(newer)), "{step:?}");
        }
        assert_ne!(
            strings.label(INSTALL_BODY_15_ID),
            strings.label(INSTALL_BODY_14_ID)
        );
    }

    /// The progress is one plain label, "Step n of 2": a progress
    /// indicator without a number reads as busy or indeterminate on the
    /// platforms' adapters, and the visible "Step n" has no node, so the
    /// step is said once. It takes no focus and lies above the headline.
    #[test]
    fn the_progress_is_one_step_label_and_not_a_focus_stop() {
        let strings = english();
        for (progress, name, label, step) in [
            (
                (1, 2),
                PROGRESS_1_ID,
                STEP_1_ID,
                SetupStep::Driver(DriverStep::Install),
            ),
            ((2, 2), PROGRESS_2_ID, STEP_2_ID, STEP),
        ] {
            let tree = frame(&themed(), Vec::new(), |ui| {
                showing(
                    ui,
                    &strings,
                    (step, Some(progress), SettingsLayout::SequoiaOrLater),
                );
            });
            let name = strings.label(name);
            let named: Vec<&Node> = tree
                .nodes
                .iter()
                .filter(|node| node.label().or(node.value()) == Some(name.as_str()))
                .collect();
            assert_eq!(named.len(), 1, "{progress:?}");
            let bar = named[0];
            assert_eq!(bar.role(), Role::Label, "{progress:?}");
            assert!(!bar.supports_action(Action::Focus), "{progress:?}");
            let label = strings.label(label);
            assert!(!tree.texts().contains(&label), "{progress:?}: {label}");
            assert!(tree.of_role(Role::ProgressIndicator).is_none());
            let title = match step {
                SetupStep::CameraAccess => ACCESS_TITLE_ID,
                _ => INSTALL_TITLE_ID,
            };
            let title = bounds(node(&tree, &strings, title));
            assert!(bounds(bar).bottom() <= title.top(), "{progress:?}");
            assert_eq!(focusable(&tree).len(), 1, "{progress:?}: only the button");
        }
        // Without progress, none of these texts.
        let tree = frame(&themed(), Vec::new(), |ui| {
            block(ui, &strings);
        });
        let texts = tree.texts();
        for id in [PROGRESS_1_ID, PROGRESS_2_ID, STEP_1_ID, STEP_2_ID] {
            assert!(!texts.contains(&strings.label(id)), "{id}");
        }
    }

    /// Every screen's headline is a heading whose text is its name (not a
    /// value) and a polite live region, so a step that changes by itself
    /// is announced.
    #[test]
    fn the_headline_is_a_polite_heading_on_every_screen() {
        let strings = english();
        for (step, progress, layout, [title, _, _]) in every_screen() {
            let Some(title) = title else { continue };
            let tree = frame(&themed(), Vec::new(), |ui| {
                showing(ui, &strings, (step, progress, layout));
            });
            let text = strings.label(title);
            let heading = tree.of_role(Role::Heading).expect("no heading");
            assert_eq!(heading.label(), Some(text.as_str()), "{step:?}");
            assert_eq!(heading.value(), None, "{step:?}");
            assert_eq!(heading.live(), Some(Live::Polite), "{step:?}");
        }
    }

    /// Every screen has exactly one live node: its headline, or on the
    /// checking frame its sentence.
    #[test]
    fn each_screen_has_one_live_node() {
        let strings = english();
        for (step, progress, layout, [title, body, _]) in every_screen() {
            let tree = frame(&themed(), Vec::new(), |ui| {
                showing(ui, &strings, (step, progress, layout));
            });
            let live: Vec<&Node> = tree
                .nodes
                .iter()
                .filter(|node| node.live().is_some())
                .collect();
            assert_eq!(live.len(), 1, "{step:?} {progress:?}: {live:?}");
            let id = title.or(body).expect("a text");
            let text = strings.label(id);
            let found = live[0].label().or(live[0].value());
            assert_eq!(found, Some(text.as_str()), "{step:?} {progress:?}");
        }
    }

    /// The checking frame has no headline; its sentence is the polite live
    /// region. The sentence under a headline is not live.
    #[test]
    fn the_checking_sentence_is_polite() {
        let strings = english();
        let checking = tree_of(
            &strings,
            SetupStep::Checking,
            SettingsLayout::SequoiaOrLater,
        );
        let sentence = node(&checking, &strings, CHECKING_ID);
        assert_eq!(sentence.live(), Some(Live::Polite));
        let tree = frame(&themed(), Vec::new(), |ui| {
            block(ui, &strings);
        });
        assert_eq!(node(&tree, &strings, ACCESS_BODY_ID).live(), None);
    }

    #[test]
    fn the_checking_frame_has_one_sentence_and_no_button() {
        let strings = english();
        let tree = frame(&themed(), Vec::new(), |ui| {
            showing(
                ui,
                &strings,
                (SetupStep::Checking, None, SettingsLayout::SequoiaOrLater),
            );
        });
        assert_eq!(
            node(&tree, &strings, CHECKING_ID).role(),
            Role::Label,
            "the sentence"
        );
        assert!(focusable(&tree).is_empty(), "no button");
        assert!(tree.of_role(Role::Heading).is_none(), "no headline");
        let texts: Vec<String> = SETUP_IDS
            .iter()
            .filter(|id| **id != CHECKING_ID)
            .map(|id| strings.label(id))
            .collect();
        for text in tree.texts() {
            assert!(!texts.contains(&text), "{text}");
        }
    }

    fn english() -> Strings {
        Strings::for_system(Locale::En, System::Macos)
    }

    fn node<'a>(tree: &'a Tree, strings: &Strings, id: &str) -> &'a Node {
        // A label carries its text as its value.
        let name = strings.label(id);
        tree.nodes
            .iter()
            .find(|node| node.label().or(node.value()) == Some(name.as_str()))
            .unwrap_or_else(|| panic!("no node named {name}"))
    }

    #[test]
    fn the_step_shows_its_headline_sentence_and_one_button() {
        let strings = english();
        let tree = frame(&themed(), Vec::new(), |ui| {
            block(ui, &strings);
        });
        assert_eq!(node(&tree, &strings, ACCESS_TITLE_ID).role(), Role::Heading);
        assert_eq!(node(&tree, &strings, ACCESS_BODY_ID).role(), Role::Label);
        assert_eq!(node(&tree, &strings, ACCESS_BUTTON_ID).role(), Role::Button);
        let focusable: Vec<&Node> = tree
            .nodes
            .iter()
            .filter(|node| node.supports_action(Action::Focus))
            .collect();
        assert_eq!(focusable.len(), 1, "one focusable control");
        assert_eq!(
            focusable[0].label(),
            Some(strings.label(ACCESS_BUTTON_ID).as_str())
        );
    }

    /// Whether one pass of `events` over the block reported a press.
    fn pressed_with(ctx: &egui::Context, strings: &Strings, events: Vec<egui::Event>) -> bool {
        let mut output = SetupOutput::default();
        frame(ctx, events, |ui| output = block(ui, strings));
        output.primary_clicked
    }

    #[test]
    fn the_button_reports_a_click_and_enter_and_space() {
        let strings = english();
        let ctx = themed();
        let tree = frame(&ctx, Vec::new(), |ui| {
            block(ui, &strings);
        });
        let centre = bounds(node(&tree, &strings, ACCESS_BUTTON_ID)).center();
        assert!(!pressed_with(&ctx, &strings, Vec::new()), "nothing pressed");
        let mut clicked = false;
        click(&ctx, centre, |ui| {
            clicked |= block(ui, &strings).primary_clicked
        });
        assert!(clicked, "a click");
        for pressed in [egui::Key::Enter, egui::Key::Space] {
            let ctx = themed();
            assert!(
                !pressed_with(&ctx, &strings, key(pressed)),
                "{pressed:?} unfocused"
            );
            pressed_with(&ctx, &strings, key(egui::Key::Tab));
            assert!(pressed_with(&ctx, &strings, key(pressed)), "{pressed:?}");
        }
    }

    /// A screen as painted (step, progress, layout) and the ids of its
    /// headline, sentence and button.
    type Screen = (
        SetupStep,
        Option<(u8, u8)>,
        SettingsLayout,
        [Option<&'static str>; 3],
    );

    /// Every screen with its headline, sentence and button ids, in both
    /// layouts; the Garim Camera screens and the camera access step with
    /// their progress, checking without.
    fn every_screen() -> Vec<Screen> {
        let mut all = Vec::new();
        for layout in LAYOUTS {
            let sonoma = layout == SettingsLayout::Sonoma;
            let pick = |newer, older| if sonoma { older } else { newer };
            let driver = [
                (
                    DriverStep::Install,
                    INSTALL_TITLE_ID,
                    pick(INSTALL_BODY_15_ID, INSTALL_BODY_14_ID),
                    Some(OPEN_SETTINGS_ID),
                ),
                (
                    DriverStep::SwitchOn,
                    SWITCH_ON_TITLE_ID,
                    pick(SWITCH_ON_BODY_15_ID, SWITCH_ON_BODY_14_ID),
                    Some(OPEN_SETTINGS_ID),
                ),
                (
                    DriverStep::RestartGarim,
                    RESTART_GARIM_TITLE_ID,
                    RESTART_GARIM_BODY_ID,
                    Some(RESTART_ID),
                ),
                // As shown before any switch-off was seen ([`first_shown`]).
                (
                    DriverStep::StillMissing,
                    STILL_MISSING_TITLE_ID,
                    pick(STILL_MISSING_BODY_ID, REOPEN_BODY_14_ID),
                    Some(pick(OPEN_SETTINGS_ID, QUIT_ID)),
                ),
                (
                    DriverStep::RestartFailed,
                    RESTART_GARIM_TITLE_ID,
                    RESTART_FAILED_BODY_ID,
                    Some(QUIT_ID),
                ),
                (
                    DriverStep::RestartMac,
                    RESTART_MAC_TITLE_ID,
                    RESTART_MAC_BODY_ID,
                    None,
                ),
                (
                    DriverStep::MoveToApplications,
                    MOVE_TITLE_ID,
                    MOVE_BODY_ID,
                    Some(QUIT_ID),
                ),
                (DriverStep::Blocked, BLOCKED_TITLE_ID, BLOCKED_BODY_ID, None),
                (
                    DriverStep::Failed,
                    FAILED_TITLE_ID,
                    FAILED_BODY_ID,
                    Some(TRY_AGAIN_ID),
                ),
                (DriverStep::Finding, FINDING_TITLE_ID, FINDING_BODY_ID, None),
                (
                    DriverStep::Unreadable,
                    UNREADABLE_TITLE_ID,
                    UNREADABLE_BODY_ID,
                    Some(TRY_AGAIN_ID),
                ),
            ];
            for (step, title, body, button) in driver {
                let ids = [Some(title), Some(body), button];
                all.push((SetupStep::Driver(step), Some((1, 2)), layout, ids));
            }
            let access = [
                Some(ACCESS_TITLE_ID),
                Some(ACCESS_BODY_ID),
                Some(ACCESS_BUTTON_ID),
            ];
            all.push((STEP, Some((2, 2)), layout, access));
            all.push((STEP, None, layout, access));
            all.push((
                SetupStep::Checking,
                None,
                layout,
                [None, Some(CHECKING_ID), None],
            ));
        }
        all
    }

    #[test]
    fn every_step_fits_the_window_in_the_pseudo_locale() {
        let screen =
            Rect::from_min_size(Pos2::ZERO, vec2(size::WINDOW_WIDTH, tokens::WINDOW_HEIGHT));
        assert_eq!(screen.size(), vec2(420.0, 588.0));
        for system in [System::Macos, System::Windows, System::Linux] {
            for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
                let strings = Strings::for_system(locale, system);
                for screen in every_screen() {
                    assert_fits(&strings, screen, first_shown(screen.2));
                }
            }
        }
    }

    /// The second step on macOS 15 and later, which [`every_screen`] does
    /// not hold, fits as every other screen does.
    #[test]
    fn the_second_step_fits_the_window_in_every_locale() {
        let layout = SettingsLayout::SequoiaOrLater;
        let ids = [Some(REOPEN_TITLE_ID), Some(REOPEN_BODY_ID), Some(QUIT_ID)];
        for system in [System::Macos, System::Windows, System::Linux] {
            for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
                let strings = Strings::for_system(locale, system);
                let screen = (STILL_MISSING, Some((1, 2)), layout, ids);
                assert_fits(&strings, screen, StillMissingStep::Reopen);
            }
        }
    }

    /// `screen` painted as the window paints it (the frame, the bar, the
    /// block), the still-missing screen at `still_missing`: its button, if
    /// any, inside the window below the bar with its label on one row; its
    /// headline and sentence inside the window, below the bar and above
    /// the button; its ring, if any, as [`assert_ring_fits`] says.
    fn assert_fits(strings: &Strings, screen: Screen, still_missing: StillMissingStep) {
        let window =
            Rect::from_min_size(Pos2::ZERO, vec2(size::WINDOW_WIDTH, tokens::WINDOW_HEIGHT));
        let system = strings.system();
        let (step, progress, layout, [title, body, button]) = screen;
        let tree = frame(&themed(), Vec::new(), |ui| {
            let shown = (step, progress, layout);
            crate::window::app::paint_setup(
                ui,
                system,
                strings,
                shown,
                still_missing,
                ringing(step),
            );
        });
        let locale = strings.locale();
        let case =
            format!("{locale:?} {system:?} {step:?} {progress:?} {layout:?} {still_missing:?}");
        let bottom = match button {
            Some(id) => {
                let button = bounds(node(&tree, strings, id));
                assert!(window.contains_rect(button), "{case}: {button:?}");
                assert!(button.top() >= size::TOPBAR, "{case}");
                // The label on one row inside the button.
                let label = painted_texts(&tree, &strings.label(id));
                assert_eq!(label.len(), 1, "{case}");
                assert_eq!(label[0].galley.rows.len(), 1, "{case}");
                assert!(label[0].galley.size().x <= button.width(), "{case}");
                button.top()
            }
            None => window.bottom(),
        };
        for id in [title, body].into_iter().flatten() {
            let text = bounds(node(&tree, strings, id));
            assert!(window.contains_rect(text), "{case} {id}: {text:?}");
            assert!(text.top() >= size::TOPBAR, "{case} {id}");
            assert!(text.bottom() <= bottom, "{case} {id}");
        }
        assert_ring_fits(&tree, step, bottom, &case);
    }

    /// What the fit tests give the view: a turning ring on the waiting
    /// frames, nothing on the others.
    fn ringing(step: SetupStep) -> Waiting {
        Waiting {
            replacing: false,
            ring: waiting_frame(step).then_some(ring_at(1_500, false)),
        }
    }

    /// A waiting frame painted its one ring, stroke included, inside the
    /// block (below the bar, within the side margins) and above `bottom`;
    /// any other frame painted none.
    fn assert_ring_fits(tree: &Tree, step: SetupStep, bottom: f32, case: &str) {
        let rings = painted_rings(tree);
        if !waiting_frame(step) {
            assert!(rings.is_empty(), "{case}");
            return;
        }
        assert_eq!(rings.len(), 1, "{case}");
        let block = Rect::from_min_max(
            pos2(space::X4, size::TOPBAR),
            pos2(size::WINDOW_WIDTH - space::X4, bottom),
        );
        let inner = block.shrink(RING_WIDTH / 2.0);
        for point in &rings[0] {
            assert!(
                inner.contains(*point),
                "{case}: {point:?} outside {block:?}"
            );
        }
    }

    /// Whether a rect is stroked in the focus ring's colour.
    fn ring_painted(tree: &Tree) -> bool {
        let ring = tokens::palette(egui::Theme::Light)
            .stroke_focus_ring
            .color32();
        let mut found = false;
        each_shape(tree, &mut |shape| {
            if let Shape::Rect(rect) = shape {
                found |= rect.stroke.color == ring && rect.stroke.width > 0.0;
            }
        });
        found
    }

    #[test]
    fn the_button_has_a_focus_ring_only_from_the_keyboard() {
        let strings = english();
        let ctx = themed();
        let tree = frame(&ctx, Vec::new(), |ui| {
            block(ui, &strings);
        });
        assert!(!ring_painted(&tree), "a ring with nothing focused");
        let centre = bounds(node(&tree, &strings, ACCESS_BUTTON_ID)).center();
        let tree = click(&ctx, centre, |ui| {
            block(ui, &strings);
        });
        assert!(!ring_painted(&tree), "a ring after a click");
        let tree = frame(&ctx, Vec::new(), |ui| {
            block(ui, &strings);
        });
        assert!(!ring_painted(&tree), "a ring the pass after a click");
        frame(&ctx, key(egui::Key::Tab), |ui| {
            block(ui, &strings);
        });
        let tree = frame(&ctx, Vec::new(), |ui| {
            block(ui, &strings);
        });
        let focus = tree.focus.as_ref().and_then(Node::label);
        assert_eq!(focus, Some(strings.label(ACCESS_BUTTON_ID).as_str()));
        assert!(ring_painted(&tree), "no ring with the keyboard's focus");
    }

    /// What a pass painted of the mask: the bounds of each path filled in
    /// the brand colour (the body), and of each open path stroked in it
    /// with the stroke's width (the loops).
    #[derive(Default)]
    struct Drawing {
        bodies: Vec<Rect>,
        loops: Vec<(Rect, f32)>,
    }

    impl Drawing {
        /// The bounds of everything the mask painted.
        fn bounds(&self) -> Rect {
            let loops = self.loops.iter().map(|(rect, _)| *rect);
            self.bodies
                .iter()
                .copied()
                .chain(loops)
                .fold(Rect::NOTHING, |all, rect| all.union(rect))
        }
    }

    /// The bottom of the painted text `text`, which has no node of its own
    /// (the step label under the progress bar): its galley's rect placed at
    /// the shape's position, the rect a text node would have had (not the
    /// ink's bounds, which end higher).
    fn painted_bottom(tree: &Tree, text: &str) -> f32 {
        let mut bottom = None;
        each_shape(tree, &mut |shape| {
            if let Shape::Text(shape) = shape
                && shape.galley.job.text == text
            {
                bottom = Some(shape.galley.rect.translate(shape.pos.to_vec2()).bottom());
            }
        });
        bottom.unwrap_or_else(|| panic!("{text} not painted"))
    }

    fn drawing(tree: &Tree) -> Drawing {
        let brand = tokens::palette(egui::Theme::Light).bg_brand_solid.color32();
        let mut found = Drawing::default();
        each_shape(tree, &mut |shape| {
            let Shape::Path(path) = shape else { return };
            let stroked =
                matches!(path.stroke.color, egui::epaint::ColorMode::Solid(c) if c == brand);
            if path.fill == brand {
                found.bodies.push(path.visual_bounding_rect());
            } else if !path.closed && stroked && path.stroke.width != RING_WIDTH {
                // The waiting frames' ring is not part of the mask.
                let width = path.stroke.width;
                found.loops.push((path.visual_bounding_rect(), width));
            }
        });
        found
    }

    #[test]
    fn the_mask_body_is_convex_and_inside_its_grid() {
        let outline = body_outline();
        let count = outline.len();
        let turns: Vec<f32> = (0..count)
            .map(|i| {
                let (a, b, c) = (
                    outline[i],
                    outline[(i + 1) % count],
                    outline[(i + 2) % count],
                );
                (b - a).x * (c - b).y - (b - a).y * (c - b).x
            })
            .collect();
        let one_way = turns.iter().all(|turn| *turn > 0.0) || turns.iter().all(|turn| *turn < 0.0);
        assert!(one_way, "{turns:?}");
        let bounds = Rect::from_points(&outline);
        let expected = [3.0, 2.902, 13.0, 13.098];
        let actual = [bounds.left(), bounds.top(), bounds.right(), bounds.bottom()];
        for (actual, expected) in actual.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 0.01, "{bounds:?}");
        }
    }

    #[test]
    fn the_right_loop_is_the_left_loop_mirrored() {
        let left = loop_centreline(true);
        let mirrored: Vec<Pos2> = left.iter().map(|p| pos2(GLYPH - p.x, p.y)).collect();
        assert_eq!(loop_centreline(false), mirrored);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        for point in left {
            let on_an_arc = [7.5, 8.5]
                .into_iter()
                .any(|y| near(point.distance(pos2(2.5, y)), LOOP_RADIUS));
            let on_the_side = near(point.x, 0.5);
            let on_an_arm = near(point.y, 5.5) || near(point.y, 10.5);
            assert!(on_an_arc || on_the_side || on_an_arm, "{point:?}");
        }
    }

    /// The drawing spans its place's width, centred on it, and its loops
    /// are mirror images about the body's centre, one on each side.
    #[test]
    fn the_mask_is_centred_with_a_loop_on_each_side() {
        let strings = english();
        let mut centre_x = f32::NAN;
        let tree = frame(&themed(), Vec::new(), |ui| {
            // The block's side margins are equal, so its centre is this.
            centre_x = ui.max_rect().center().x;
            block(ui, &strings);
        });
        let drawing = drawing(&tree);
        let all = drawing.bounds();
        assert!((all.width() - MASK).abs() < 1.0, "{all:?}");
        assert!(
            (all.center().x - centre_x).abs() < 0.5,
            "{all:?} {centre_x}"
        );
        let body = drawing.bodies[0];
        let mut loops: Vec<Rect> = drawing.loops.iter().map(|(rect, _)| *rect).collect();
        loops.sort_by(|a, b| a.left().total_cmp(&b.left()));
        let [left, right] = loops[..] else {
            panic!("two loops: {loops:?}")
        };
        assert!(left.center().x < body.left(), "{left:?} {body:?}");
        assert!(right.center().x > body.right(), "{right:?} {body:?}");
        let mirror = left.center().x + right.center().x - 2.0 * body.center().x;
        assert!(mirror.abs() < 0.5, "{left:?} {right:?} {body:?}");
        assert!(
            (left.width() - right.width()).abs() < 0.5,
            "{left:?} {right:?}"
        );
        assert!((left.top() - right.top()).abs() < 0.5, "{left:?} {right:?}");
        assert!(
            (left.bottom() - right.bottom()).abs() < 0.5,
            "{left:?} {right:?}"
        );
    }

    #[test]
    fn the_mask_is_drawn_with_no_accessibility_node() {
        let strings = english();
        let tree = frame(&themed(), Vec::new(), |ui| {
            block(ui, &strings);
        });
        let drawing = drawing(&tree);
        assert_eq!(drawing.bodies.len(), 1, "one body");
        let body = drawing.bodies[0];
        // The body spans x 3..13 and y 2.902..13.098 of the glyph's 16
        // units, at 7.5 points each.
        assert!((body.width() - 75.0).abs() < 1.0, "{body:?}");
        assert!((body.height() - 76.5).abs() < 1.0, "{body:?}");
        let widths: Vec<f32> = drawing.loops.iter().map(|(_, width)| *width).collect();
        assert_eq!(widths, [7.5, 7.5], "two loops one unit wide");
        let all = drawing.bounds();
        let background = tokens::palette(egui::Theme::Light)
            .bg_layer_default
            .color32();
        each_shape(&tree, &mut |shape| match shape {
            Shape::Rect(rect) if rect.fill == background => {
                assert!(!all.intersects(rect.rect), "a hole in the mask: {rect:?}");
            }
            Shape::Mesh(_) => panic!("an image is painted"),
            _ => {}
        });
        for node in &tree.nodes {
            let rect = bounds(node);
            assert!(!all.contains_rect(rect), "a node inside the mask: {node:?}");
            assert_ne!(node.role(), Role::Image);
        }
    }

    #[test]
    fn the_mask_is_drawn_on_the_access_step_and_every_driver_screen_and_not_while_checking() {
        let strings = english();
        for (step, progress, layout, _) in every_screen() {
            let tree = frame(&themed(), Vec::new(), |ui| {
                showing(ui, &strings, (step, progress, layout));
            });
            let drawing = drawing(&tree);
            let expected = usize::from(step != SetupStep::Checking);
            let case = format!("{step:?} {progress:?} {layout:?}");
            assert_eq!(drawing.bodies.len(), expected, "{case}");
            assert_eq!(drawing.loops.len(), 2 * expected, "{case}");
        }
    }

    #[test]
    fn the_drawing_sits_between_the_progress_bar_and_the_headline() {
        let window =
            Rect::from_min_size(Pos2::ZERO, vec2(size::WINDOW_WIDTH, tokens::WINDOW_HEIGHT));
        for system in [System::Macos, System::Windows, System::Linux] {
            for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
                let strings = Strings::for_system(locale, system);
                for (step, progress, layout, [title, ..]) in every_screen() {
                    let Some(title) = title else { continue };
                    let tree = frame(&themed(), Vec::new(), |ui| {
                        crate::window::app::paint_setup(
                            ui,
                            system,
                            &strings,
                            (step, progress, layout),
                            first_shown(layout),
                            ringing(step),
                        );
                    });
                    let case = format!("{locale:?} {system:?} {step:?} {progress:?} {layout:?}");
                    assert_ring_fits(&tree, step, window.bottom(), &case);
                    let upper = match progress {
                        Some((reached, _)) => {
                            let label = if reached <= 1 { STEP_1_ID } else { STEP_2_ID };
                            painted_bottom(&tree, &strings.label(label))
                        }
                        None => size::TOPBAR,
                    };
                    let lower = bounds(node(&tree, &strings, title)).top();
                    let drawn = drawing(&tree).bounds();
                    assert!(drawn.is_positive(), "{case}: no drawing");
                    assert!(window.contains_rect(drawn), "{case}: {drawn:?}");
                    assert!(drawn.top() >= upper, "{case}: {drawn:?} under {upper}");
                    assert!(drawn.bottom() <= lower, "{case}: {drawn:?} over {lower}");
                }
            }
        }
    }
}
