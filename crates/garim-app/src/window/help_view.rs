// SPDX-License-Identifier: GPL-3.0-or-later
//! The body of the Help screen (도움말): one page of question rows, each of
//! which opens to its answer under it (`docs/ui-spec.md` section 2, item
//! 5), drawn in the window under a top bar with a back button, as Settings
//! and its information screens are.
//!
//! Invariants:
//! - Help opens no address, starts nothing and returns nothing: it is
//!   fixed text. Its answers are drawn with the information screens' own
//!   paragraph helpers ([`super::info_view`]), so the screens read alike.
//! - While a bare face is sent or may be held by a reader, the state
//!   table's warning for it stands above the page, as on Settings and its
//!   information screens ([`super::settings_view::warning_strip`]).
//! - Every row starts closed. A closed row draws nothing of its answer and
//!   leaves nothing of it in the accessibility tree. Rows open and close
//!   independently and at once, with no animation. Which rows are open
//!   lasts for the run, in egui's temporary data keyed by the section's
//!   place, and is never stored or logged.
//! - Each row is one Tab stop, in order after the bar's buttons, and one
//!   node: a disclosure named by its question with its expanded state (on
//!   macOS and Linux also as `toggled`, the one field their bridges carry
//!   for this role). A click, a first press of Enter or Space, or an
//!   assistive client's Click toggles it once; Expand opens it and
//!   Collapse closes it. A row that takes the keyboard focus, or changes
//!   without the pointer, is brought into view, so nothing opens or closes
//!   out of sight. The focus ring shows while a row has the focus.
//! - The page is a group node named by the screen's title, and no Tab stop
//!   of its own. While a row has the keyboard focus the plain arrows scroll
//!   the page by a line, Page Up and Page Down by the visible height less a
//!   line, Home and End to its ends; egui's own move of the focus by an
//!   arrow is cancelled in the same pass, so the focus stays on the row (no
//!   key moves between rows, as in WAI-ARIA's accordion pattern). Without
//!   that focus the keys do nothing here.
//! - Under a modal layer (the quit question) no key and no
//!   assistive action changes a row or scrolls the page.

use std::sync::Arc;

use egui::accesskit::{Action, Role, Toggled};
use egui::{
    Color32, Event, Galley, Id, Key, PointerButton, Rect, Response, Sense, TextWrapMode, Ui,
    UiBuilder, WidgetInfo, pos2, vec2,
};

use crate::i18n::Strings;
use crate::platform::{self, System};
use crate::theme::tokens::{self, radius, size, space};
use crate::window::group::{bring_into_view, focus_ring, pressed};
use crate::window::icons::{self, Icon};
use crate::window::info_view::{CHEVRON, ROW, padded, text};
use crate::window::settings_view::{self, BODY_END, RING_INSET, warning_strip};

/// One line step, in points: Chromium's `kPixelsPerLineStep`
/// (`cc/input/scroll_utils.h`). The page step, the visible height less the
/// same 40, follows the overlap of that file's `CalculatePageStep`, so a
/// reader keeps their place across a page.
const LINE: f32 = 40.0;

/// A scroll to an end: more than any page can be tall, finite so that no
/// infinity reaches egui's arithmetic.
const TO_AN_END: f32 = 1.0e6;

/// The screen's title in the top bar, and the name of its page.
pub(crate) const TITLE_ID: &str = "help-title";

/// One headed section of the page: its heading's message and its
/// paragraphs' messages, in order.
pub(crate) struct Section {
    pub(crate) heading: &'static str,
    pub(crate) paragraphs: &'static [&'static str],
}

/// The page's sections in order. A later caller may open Help at a
/// section by its index here (ui-spec section 2, item 5); none does yet.
pub(crate) const SECTIONS: [Section; 9] = [
    Section {
        heading: "help-choose-title",
        paragraphs: &["help-choose-1", "help-choose-2"],
    },
    Section {
        heading: "help-missing-title",
        paragraphs: &["help-missing-1", "help-missing-2", "help-missing-3"],
    },
    Section {
        heading: "help-grey-title",
        paragraphs: &["help-grey-1", "help-grey-2"],
    },
    Section {
        heading: "help-blurred-title",
        paragraphs: &["help-blurred-1", "help-blurred-2"],
    },
    Section {
        heading: "help-mask-blur-title",
        paragraphs: &["help-mask-blur-1", "help-mask-blur-2"],
    },
    Section {
        heading: "help-bare-title",
        paragraphs: &[
            "help-bare-1",
            "help-bare-2",
            "help-bare-off",
            "help-bare-windows",
            "help-bare-later",
        ],
    },
    Section {
        heading: "help-show-title",
        paragraphs: &["help-show-1", "help-show-off"],
    },
    Section {
        heading: "help-stop-title",
        paragraphs: &["help-stop-1"],
    },
    Section {
        heading: "help-exam-title",
        paragraphs: &["help-exam-1"],
    },
];

/// The paragraphs shown on macOS only: Garim Camera's switch in System
/// Settings, a restart of the Mac and a new install of the camera
/// extension are macOS's.
const MACOS_ONLY: [&str; 2] = ["help-missing-2", "help-missing-3"];

/// The paragraphs shown only where both "show as is" and 비활성 are
/// replaced while the window is not shown (`platform::needs_shown`): they
/// say when the two settings are not used, which is true only there.
const NOT_SHOWN_ONLY: [&str; 1] = ["help-bare-windows"];

/// Whether the paragraph `id` of [`SECTIONS`] is shown on `system`.
pub(crate) fn shown_on(id: &str, system: System) -> bool {
    let needs = platform::needs_shown(system);
    let not_shown = needs.as_is && needs.covering_off;
    (system == System::Macos || !MACOS_ONLY.contains(&id))
        && (not_shown || !NOT_SHOWN_ONLY.contains(&id))
}

/// The identifiers of `help.ftl`, for the tests that hold the files and
/// the code to the same list.
#[cfg(test)]
pub(crate) const HELP_IDS: &[&str] = &[
    TITLE_ID,
    "help-choose-title",
    "help-choose-1",
    "help-choose-2",
    "help-missing-title",
    "help-missing-1",
    "help-missing-2",
    "help-missing-3",
    "help-grey-title",
    "help-grey-1",
    "help-grey-2",
    "help-blurred-title",
    "help-blurred-1",
    "help-blurred-2",
    "help-mask-blur-title",
    "help-mask-blur-1",
    "help-mask-blur-2",
    "help-bare-title",
    "help-bare-1",
    "help-bare-2",
    "help-bare-off",
    "help-bare-windows",
    "help-bare-later",
    "help-show-title",
    "help-show-1",
    "help-show-off",
    "help-stop-title",
    "help-stop-1",
    "help-exam-title",
    "help-exam-1",
];

/// Draws the Help body into `ui`: `warning`, when given, as a strip at the
/// top that stays put, then the page for `system` in its scrolling region.
/// Asks for nothing and never fails.
pub(crate) fn help_view(ui: &mut Ui, strings: &Strings, system: System, warning: Option<&str>) {
    if let Some(text) = warning {
        warning_strip(ui, text);
    }
    let id = Id::unique("garim-help-region");
    let title = strings.label(TITLE_ID);
    let builder = UiBuilder::new()
        .scope_id(id)
        // Hover only: the rows are the Tab stops, the page holds them.
        .sense(Sense::hover())
        .accessibility_role(Role::Group)
        .accessibility_label(title);
    // A scope, not `new_child`: the region takes the rest of the block and
    // the block's layout accounts for it.
    let region = ui.scope_builder(builder, |ui| {
        let scroll = taken_keys(ui);
        egui::ScrollArea::vertical()
            .id_salt("garim-help")
            .auto_shrink([false; 2])
            // Unanimated, so a key's scroll shows on the next pass at once.
            .animated(false)
            .show(ui, |ui| {
                if let Some(scroll) = scroll {
                    // The content's visible height: the area's, clipped.
                    let delta = scroll.delta(ui.clip_rect().height());
                    ui.scroll_with_delta(vec2(0.0, delta));
                }
                page(ui, strings, system);
            });
    });
    set_bounds(ui, id, region.response.rect);
}

/// The sections of [`SECTIONS`], top to bottom: each a question row and,
/// while that row is open, its paragraphs shown on `system`
/// ([`shown_on`]) as the information screens' paragraphs. A row opened in
/// this pass shows its answer in this pass.
fn page(ui: &mut Ui, strings: &Strings, system: System) {
    // The rows carry their own padding, as on the information screens.
    ui.spacing_mut().item_spacing.y = 0.0;
    for (index, section) in SECTIONS.iter().enumerate() {
        if !question_row(ui, index, &strings.label(section.heading), system) {
            continue;
        }
        for id in section.paragraphs.iter().filter(|id| shown_on(id, system)) {
            padded(ui, ROW, |ui| {
                text(ui, &strings.label(id), &tokens::T5_REGULAR, false);
            });
        }
    }
}

/// The widget id of section `index`'s row: known before the rows are
/// drawn, so the scrolling keys can ask whether a row has the focus.
fn row_id(index: usize) -> Id {
    Id::unique("garim-help-row").with(index)
}

/// Whether the row `row` is open: temporary data, so it lasts the run and
/// is never stored. Its own key, not the row's id, because the window's
/// helpers keep other `bool`s under ids derived from a widget's.
fn is_open(ctx: &egui::Context, row: Id) -> bool {
    ctx.data(|data| data.get_temp::<bool>(row.with("open")))
        .unwrap_or(false)
}

/// Keeps whether the row `row` is open, as [`is_open`] reads it.
fn set_open(ctx: &egui::Context, row: Id, open: bool) {
    ctx.data_mut(|data| data.insert_temp(row.with("open"), open));
}

/// One question row of section `index`, named `name`: the list's width, at
/// least [`size::ROW_MIN`] tall and taller when the question wraps (it is
/// never cut). Its state changes at most once per pass ([`asked`]) and
/// its node is built with the state after that change. Whether it is open
/// after this pass.
fn question_row(ui: &mut Ui, index: usize, name: &str, system: System) -> bool {
    let width = ui.available_width();
    // The room `chevron_row` leaves its text: padding, chevron, gaps.
    let room = width - 2.0 * space::X4 - CHEVRON - space::X1 - BODY_END;
    let wrap = TextWrapMode::Wrap;
    let question = settings_view::text(ui, name, &tokens::T5_BOLD, room, wrap, false);
    let height = (question.size().y + 2.0 * space::X3).max(size::ROW_MIN);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let response = ui.interact(rect, row_id(index), Sense::click());
    let was = is_open(ui.ctx(), response.id);
    let open = asked(ui, &response, was);
    if open != was {
        set_open(ui.ctx(), response.id, open);
    }
    describe(ui, &response, name, open, system);
    let pointer = ui.input(|input| input.pointer.any_pressed() || input.pointer.any_released());
    let by_keyboard = response.gained_focus() && !pointer;
    // A toggle by a key or an assistive client can reach a row the user
    // scrolled away from: this pass's rect brings it back in the same act.
    let unseen_toggle = open != was && !response.clicked_by(PointerButton::Primary);
    if by_keyboard || unseen_toggle {
        bring_into_view(ui, rect);
    }
    paint_row(ui, rect, question, open, response.has_focus());
    open
}

/// The state a row that was `open` has after this pass: toggled by a
/// press ([`pressed`]: never a held key's repeats, so not egui's own
/// click), opened by an assistive Expand, closed by Collapse. Unchanged
/// while the row's layer does not allow interaction (the quit question
/// stands over Help): egui filters neither an assistive Click nor
/// Expand or Collapse by layer, and this view writes the state itself.
fn asked(ui: &Ui, response: &Response, open: bool) -> bool {
    let layer = ui.layer_id();
    if !ui.ctx().memory(|memory| memory.allows_interaction(layer)) {
        return open;
    }
    let requested =
        |action| ui.input(|input| input.has_accesskit_action_request(response.id, action));
    if pressed(ui, response) {
        !open
    } else if !open && requested(Action::Expand) {
        true
    } else if open && requested(Action::Collapse) {
        false
    } else {
        open
    }
}

/// The row's node: a disclosure named `name` (labeled, never `selected`,
/// which egui turns into `toggled` on every system) with its expanded
/// state, and Expand and Collapse advertised beside egui's Focus and
/// Click. The macOS and Linux bridges carry no expanded state for this
/// role (accesskit issues #551, #824, #904; when they do, `toggled` goes),
/// so they are given it as `toggled` too; Windows is not, where `toggled`
/// would add a Toggle pattern beside ExpandCollapse.
fn describe(ui: &Ui, response: &Response, name: &str, open: bool, system: System) {
    response.widget_info(|| WidgetInfo::labeled(Role::DisclosureTriangle, true, name));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_expanded(open);
        if system != System::Windows {
            node.set_toggled(if open { Toggled::True } else { Toggled::False });
        }
        node.add_action(Action::Expand);
        node.add_action(Action::Collapse);
    });
}

/// Paints a row: the ring while it has the focus (`focused`), as the
/// window's other rows place it; the question at the row's padding,
/// centred on it; the chevron centred at its end, pointing down while
/// closed and up while `open`. No fill and no divider.
fn paint_row(ui: &Ui, rect: Rect, question: Arc<Galley>, open: bool, focused: bool) {
    let palette = tokens::palette(ui.ctx().theme());
    let painter = ui.painter();
    if focused {
        focus_ring(painter, rect.shrink(RING_INSET), radius::R2, palette);
    }
    let at = pos2(
        rect.left() + space::X4,
        rect.center().y - question.size().y / 2.0,
    );
    painter.galley(at, question, Color32::PLACEHOLDER);
    let centre = pos2(rect.right() - space::X4 - CHEVRON / 2.0, rect.center().y);
    let paint = if open {
        icons::paint_turned
    } else {
        icons::paint
    };
    paint(
        painter,
        Icon::ChevronDown,
        centre,
        CHEVRON,
        palette.fg_neutral.color32(),
    );
}

/// The scrolling asked by the keys of one pass, counted per kind.
#[derive(Clone, Copy, Default)]
struct Scroll {
    /// Arrow steps; positive towards the top.
    lines: f32,
    /// Page steps; positive towards the top.
    pages: f32,
    /// Home (positive) or End (negative), the last one pressed.
    end: f32,
}

impl Scroll {
    /// The delta for egui's `scroll_with_delta` (positive moves the
    /// content down, towards the top of the page) when `visible` points of
    /// the page show.
    fn delta(self, visible: f32) -> f32 {
        // At least a line, so a very short area still moves.
        let page = (visible - LINE).max(LINE);
        self.lines * LINE + self.pages * page + self.end * TO_AN_END
    }
}

/// The scrolling keys of this pass (plain presses, repeats included, so a
/// held key keeps scrolling), taken from the input while one of the rows
/// has the focus; egui's own focus move for an arrow is cancelled, as
/// [`super::group`]'s `step` does. `None` without that focus, under a
/// modal layer, or when no such key was pressed.
fn taken_keys(ui: &Ui) -> Option<Scroll> {
    let focused = ui.ctx().memory(|memory| memory.focused());
    let on_a_row = focused.is_some_and(|id| (0..SECTIONS.len()).any(|index| row_id(index) == id));
    let layer = ui.layer_id();
    if !on_a_row || !ui.ctx().memory(|memory| memory.allows_interaction(layer)) {
        return None;
    }
    let mut scroll = Scroll::default();
    let mut taken = (false, false);
    ui.input_mut(|input| {
        input.events.retain(|event| {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if !modifiers.is_none() {
                return true;
            }
            match key {
                Key::ArrowUp => scroll.lines += 1.0,
                Key::ArrowDown => scroll.lines -= 1.0,
                Key::PageUp => scroll.pages += 1.0,
                Key::PageDown => scroll.pages -= 1.0,
                Key::Home => scroll.end = 1.0,
                Key::End => scroll.end = -1.0,
                _ => return true,
            }
            taken.0 = true;
            taken.1 |= matches!(key, Key::ArrowUp | Key::ArrowDown);
            false
        });
    });
    if taken.1 {
        ui.ctx()
            .memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    taken.0.then_some(scroll)
}

/// The region's node covers `area`, as the window's radio groups' nodes
/// cover theirs, so a screen reader can show where the page is.
fn set_bounds(ui: &Ui, id: Id, area: Rect) {
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_bounds(egui::accesskit::Rect {
            x0: area.min.x.into(),
            y0: area.min.y.into(),
            x1: area.max.x.into(),
            y1: area.max.y.into(),
        });
    });
}
