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
//! - The button acts once per click and once per first press of Enter or
//!   Space, never on a held key's repeats ([`pressed`]).

use std::sync::Arc;

use egui::accesskit::Role;
use egui::epaint::CubicBezierShape;
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Color32, CornerRadius, FontSelection, Galley, Painter, Pos2, Rect, Sense, Shape, Stroke,
    Ui, WidgetInfo, WidgetText, pos2, vec2,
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
const INSTALL_TITLE_ID: &str = "setup-install-title";
const INSTALL_BODY_15_ID: &str = "setup-install-body-15";
const INSTALL_BODY_14_ID: &str = "setup-install-body-14";
const OPEN_SETTINGS_ID: &str = "setup-open-settings";
const SWITCH_ON_TITLE_ID: &str = "setup-switch-on-title";
const SWITCH_ON_BODY_15_ID: &str = "setup-switch-on-body-15";
const SWITCH_ON_BODY_14_ID: &str = "setup-switch-on-body-14";
const RESTART_GARIM_TITLE_ID: &str = "setup-restart-garim-title";
const RESTART_GARIM_BODY_ID: &str = "setup-restart-garim-body";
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
    INSTALL_TITLE_ID,
    INSTALL_BODY_15_ID,
    INSTALL_BODY_14_ID,
    OPEN_SETTINGS_ID,
    SWITCH_ON_TITLE_ID,
    SWITCH_ON_BODY_15_ID,
    SWITCH_ON_BODY_14_ID,
    RESTART_GARIM_TITLE_ID,
    RESTART_GARIM_BODY_ID,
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
];

/// What the user did in the step in one pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SetupOutput {
    /// The step's button was activated (a click, or a first press of Enter
    /// or Space while it had the focus).
    pub(crate) primary_clicked: bool,
}

/// The mask's side.
const MASK: f32 = 120.0;
/// The tray glyph's viewBox side; the mask is drawn at `MASK / GLYPH`.
const GLYPH: f32 = 16.0;

/// What one screen of the setup view shows, by message identifier.
struct Content {
    /// The headline; the checking frame has none.
    title: Option<&'static str>,
    /// The sentence.
    body: &'static str,
    /// The button's label; two screens of step 2 and the checking frame
    /// have none.
    button: Option<&'static str>,
    /// Step 1's visual, the mask; no other screen has one in 0.1.0.
    mask: bool,
}

/// The content of `step`, with the sentence of System Settings' `settings`
/// layout where the path to the switch differs (ui-spec 4.1, step 2).
fn content(step: SetupStep, settings: SettingsLayout) -> Content {
    use DriverStep as S;
    let by_layout = |newer, sonoma| match settings {
        SettingsLayout::Sonoma => sonoma,
        SettingsLayout::SequoiaOrLater => newer,
    };
    let screen = |title, body, button| Content {
        title: Some(title),
        body,
        button,
        mask: false,
    };
    match step {
        SetupStep::CameraAccess => Content {
            mask: true,
            ..screen(ACCESS_TITLE_ID, ACCESS_BODY_ID, Some(ACCESS_BUTTON_ID))
        },
        SetupStep::Checking => Content {
            title: None,
            body: CHECKING_ID,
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
            S::RestartGarim => screen(RESTART_GARIM_TITLE_ID, RESTART_GARIM_BODY_ID, Some(QUIT_ID)),
            S::RestartMac => screen(RESTART_MAC_TITLE_ID, RESTART_MAC_BODY_ID, None),
            S::MoveToApplications => screen(MOVE_TITLE_ID, MOVE_BODY_ID, Some(QUIT_ID)),
            S::Blocked => screen(BLOCKED_TITLE_ID, BLOCKED_BODY_ID, None),
            S::Failed => screen(FAILED_TITLE_ID, FAILED_BODY_ID, Some(TRY_AGAIN_ID)),
        },
    }
}

/// Draws `step` into `ui`, whose whole rect is the block under the top bar
/// less its side margins: from the top, 24 points down, the progress bar
/// and the step label when `progress` is given, then the visual (step 1's
/// mask; an empty place of the same height on every other screen, so the
/// text does not jump between screens), the headline and the sentence
/// centred as one column, and the step's button, if it has one, the
/// block's width at its bottom, 16 points up. Where the path in System
/// Settings differs, the sentence is `settings`'. Never fails.
pub(crate) fn setup_view(
    ui: &mut Ui,
    step: SetupStep,
    progress: Option<(u8, u8)>,
    settings: SettingsLayout,
    strings: &Strings,
) -> SetupOutput {
    let palette = tokens::palette(ui.ctx().theme());
    let area = ui.max_rect();
    let content = content(step, settings);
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
    text_block(
        ui,
        (area, top + MASK + space::X6),
        &content,
        strings,
        palette,
    );
    let primary_clicked = content
        .button
        .is_some_and(|id| bottom_button(ui, area, &strings.label(id), palette));
    SetupOutput { primary_clicked }
}

/// The headline, if `content` has one, and the sentence, centred in
/// `area`'s width as one column from `top` down.
fn text_block(
    ui: &Ui,
    (area, top): (Rect, f32),
    content: &Content,
    strings: &Strings,
    palette: &Palette,
) {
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
    for (id, token, colour, role) in title.into_iter().chain([body]) {
        let text = strings.label(id);
        let galley = layout(ui, &text, token, colour, area.width());
        y = text_node(ui, (id, pos2(area.center().x, y)), galley, role, &text) + space::X2;
    }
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
/// with one accessible node (a progress indicator named "Step n of 2",
/// never a focus stop), then the step label under it. Returns the bottom
/// of the label.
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
    let bar = Rect::from_min_max(pos2(area.left(), top), pos2(area.right(), top + space::X1));
    let name = strings.label(name_id);
    let response = ui.interact(bar, ui.scope_id().with(name_id), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, &name));
    let text = strings.label(label_id);
    let galley = layout(
        ui,
        &text,
        &tokens::T4_MEDIUM,
        palette.fg_neutral_muted,
        area.width(),
    );
    let at = pos2(area.center().x, top + space::X1 + space::X2);
    text_node(ui, (label_id, at), galley, Role::Label, &text)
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
/// named `text`, under a key of `id`. Returns the bottom of the text.
fn text_node(ui: &Ui, (id, at): (&str, Pos2), galley: Arc<Galley>, role: Role, text: &str) -> f32 {
    let rect = galley.rect.translate(at.to_vec2());
    ui.painter().galley(at, galley, Color32::PLACEHOLDER);
    let response = ui.interact(rect, ui.scope_id().with(id), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(role, true, text));
    rect.bottom()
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

/// The tray's solid mask filling `rect`: the outline's four cubics
/// flattened into one convex polygon (the outline is convex) in
/// `bg-brand-solid`, then the two eyes and the mouth painted over it in
/// the block's `bg-layer-default`.
fn mask(painter: &Painter, rect: Rect, palette: &Palette) {
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * (rect.width() / GLYPH);
    let cubics = [
        [at(8.0, 1.0), at(12.0, 1.0), at(14.0, 3.0), at(14.0, 7.0)],
        [at(14.0, 7.0), at(14.0, 11.0), at(11.0, 15.0), at(8.0, 15.0)],
        [at(8.0, 15.0), at(5.0, 15.0), at(2.0, 11.0), at(2.0, 7.0)],
        [at(2.0, 7.0), at(2.0, 3.0), at(4.0, 1.0), at(8.0, 1.0)],
    ];
    let mut outline = Vec::new();
    for points in cubics {
        let curve =
            CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, Stroke::NONE);
        let flat = curve.flatten(Some(0.1));
        // Each curve starts where the last ended.
        outline.extend(flat.into_iter().skip(usize::from(!outline.is_empty())));
    }
    outline.pop();
    let brand = palette.bg_brand_solid.color32();
    painter.add(Shape::convex_polygon(outline, brand, Stroke::NONE));
    let hole = palette.bg_layer_default.color32();
    for (x, y, w, h) in [
        (4.0, 6.0, 3.0, 2.0),
        (9.0, 6.0, 3.0, 2.0),
        (7.0, 11.0, 2.0, 1.0),
    ] {
        let min = at(x, y);
        let max = at(x + w, y + h);
        painter.rect_filled(Rect::from_min_max(min, max), 0.0, hole);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;
    use crate::platform::System;
    use crate::window::test_support::{Tree, bounds, click, frame, key, themed};
    use egui::accesskit::{Action, Node};
    use egui::epaint::ClippedShape;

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
        (step, progress, layout): (SetupStep, Option<(u8, u8)>, SettingsLayout),
    ) -> SetupOutput {
        let full = ui.max_rect();
        let inner = Rect::from_min_max(
            pos2(full.left() + space::X4, full.top() + size::TOPBAR),
            pos2(full.right() - space::X4, full.bottom()),
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            setup_view(ui, step, progress, layout, strings)
        })
        .inner
    }

    /// The tree of one pass showing `step` in step 2's progress and
    /// `layout`.
    fn tree_of(strings: &Strings, step: SetupStep, layout: SettingsLayout) -> Tree {
        frame(&themed(), Vec::new(), |ui| {
            showing(ui, strings, (step, Some((2, 2)), layout));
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

    #[test]
    fn the_progress_is_named_and_not_a_focus_stop() {
        let strings = english();
        for (progress, name, label, step) in [
            ((1, 2), PROGRESS_1_ID, STEP_1_ID, STEP),
            (
                (2, 2),
                PROGRESS_2_ID,
                STEP_2_ID,
                SetupStep::Driver(DriverStep::Install),
            ),
        ] {
            let tree = frame(&themed(), Vec::new(), |ui| {
                showing(
                    ui,
                    &strings,
                    (step, Some(progress), SettingsLayout::SequoiaOrLater),
                );
            });
            let bar = node(&tree, &strings, name);
            assert_eq!(bar.role(), Role::ProgressIndicator, "{progress:?}");
            assert!(!bar.supports_action(Action::Focus), "{progress:?}");
            assert_eq!(node(&tree, &strings, label).role(), Role::Label);
            // Above the headline.
            let title = match step {
                SetupStep::CameraAccess => ACCESS_TITLE_ID,
                _ => INSTALL_TITLE_ID,
            };
            let title = bounds(node(&tree, &strings, title));
            assert!(bounds(bar).bottom() <= title.top(), "{progress:?}");
            let others = focusable(&tree);
            assert_eq!(others.len(), 1, "{progress:?}: only the button");
        }
        // Without progress, no bar and no label.
        let tree = frame(&themed(), Vec::new(), |ui| {
            block(ui, &strings);
        });
        let texts = tree.texts();
        for id in [PROGRESS_1_ID, PROGRESS_2_ID, STEP_1_ID, STEP_2_ID] {
            assert!(!texts.contains(&strings.label(id)), "{id}");
        }
        assert!(tree.of_role(Role::ProgressIndicator).is_none());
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
    /// layouts; step 1 and step 2 with their progress, checking without.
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
            ];
            for (step, title, body, button) in driver {
                let ids = [Some(title), Some(body), button];
                all.push((SetupStep::Driver(step), Some((2, 2)), layout, ids));
            }
            let access = [
                Some(ACCESS_TITLE_ID),
                Some(ACCESS_BODY_ID),
                Some(ACCESS_BUTTON_ID),
            ];
            all.push((STEP, Some((1, 2)), layout, access));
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
            for locale in [Locale::En, Locale::Ko, Locale::Pseudo] {
                let strings = Strings::for_system(locale, system);
                for (step, progress, layout, [title, body, button]) in every_screen() {
                    // As the window paints it: the frame, the bar, the block.
                    let tree = frame(&themed(), Vec::new(), |ui| {
                        crate::window::app::paint_setup(
                            ui,
                            system,
                            &strings,
                            (step, progress, layout),
                        );
                    });
                    let case = format!("{locale:?} {system:?} {step:?} {progress:?} {layout:?}");
                    let bottom = match button {
                        Some(id) => {
                            let button = bounds(node(&tree, &strings, id));
                            assert!(screen.contains_rect(button), "{case}: {button:?}");
                            assert!(button.top() >= size::TOPBAR, "{case}");
                            // The label on one row inside the button.
                            let label = galleys(&tree.shapes, &strings.label(id));
                            assert_eq!(label.len(), 1, "{case}");
                            assert_eq!(label[0].rows.len(), 1, "{case}");
                            assert!(label[0].size().x <= button.width(), "{case}");
                            button.top()
                        }
                        None => screen.bottom(),
                    };
                    for id in [title, body].into_iter().flatten() {
                        let text = bounds(node(&tree, &strings, id));
                        assert!(screen.contains_rect(text), "{case} {id}: {text:?}");
                        assert!(text.top() >= size::TOPBAR, "{case} {id}");
                        assert!(text.bottom() <= bottom, "{case} {id}");
                    }
                }
            }
        }
    }

    /// Every galley painted with `text`.
    fn galleys(shapes: &[ClippedShape], text: &str) -> Vec<Arc<Galley>> {
        let mut found = Vec::new();
        each_shape(shapes, &mut |shape| {
            if let Shape::Text(shape) = shape
                && shape.galley.job.text == text
            {
                found.push(Arc::clone(&shape.galley));
            }
        });
        found
    }

    fn each_shape(shapes: &[ClippedShape], each: &mut impl FnMut(&Shape)) {
        fn walk(shape: &Shape, each: &mut impl FnMut(&Shape)) {
            if let Shape::Vec(shapes) = shape {
                shapes.iter().for_each(|shape| walk(shape, each));
            } else {
                each(shape);
            }
        }
        shapes.iter().for_each(|clipped| walk(&clipped.shape, each));
    }

    /// Whether a rect is stroked in the focus ring's colour.
    fn ring_painted(tree: &Tree) -> bool {
        let ring = tokens::palette(egui::Theme::Light)
            .stroke_focus_ring
            .color32();
        let mut found = false;
        each_shape(&tree.shapes, &mut |shape| {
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

    #[test]
    fn the_mask_is_drawn_with_no_accessibility_node() {
        let strings = english();
        let tree = frame(&themed(), Vec::new(), |ui| {
            block(ui, &strings);
        });
        let palette = tokens::palette(egui::Theme::Light);
        let (brand, hole) = (
            palette.bg_brand_solid.color32(),
            palette.bg_layer_default.color32(),
        );
        let mut outline = None;
        let mut holes = Vec::new();
        each_shape(&tree.shapes, &mut |shape| match shape {
            Shape::Path(path) if path.fill == brand => outline = Some(path.visual_bounding_rect()),
            Shape::Rect(rect) if rect.fill == hole => holes.push(rect.rect),
            _ => {}
        });
        let outline = outline.expect("no mask outline");
        // The glyph's outline spans 12 x 14 of its 16, at 7.5 points each.
        assert!((outline.width() - 90.0).abs() < 1.0, "{outline:?}");
        assert!((outline.height() - 105.0).abs() < 1.0, "{outline:?}");
        let inside: Vec<_> = holes
            .iter()
            .filter(|rect| outline.contains_rect(**rect))
            .collect();
        assert_eq!(inside.len(), 3, "two eyes and a mouth: {holes:?}");
        let mut meshes = 0;
        each_shape(&tree.shapes, &mut |shape| {
            meshes += usize::from(matches!(shape, Shape::Mesh(_)));
        });
        assert_eq!(meshes, 0, "no image is painted");
        for node in &tree.nodes {
            let rect = bounds(node);
            assert!(
                !outline.contains_rect(rect),
                "a node inside the mask: {node:?}"
            );
            assert_ne!(node.role(), Role::Image);
        }
    }
}
