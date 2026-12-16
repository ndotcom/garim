// SPDX-License-Identifier: GPL-3.0-or-later
//! The body of the Help screen (도움말): one page of headed sections
//! (`docs/ui-spec.md` section 2, item 5), drawn in the window under a top
//! bar with a back button, as Settings and its information screens are.
//!
//! Invariants:
//! - Help opens no address, starts nothing and returns nothing: it is
//!   fixed text. Its headings and paragraphs are drawn with the information
//!   screens' own helpers ([`super::info_view`]), so the screens read alike.
//! - While a bare face is sent or may be held by a reader, the state
//!   table's warning for it stands above the page, as on Settings and its
//!   information screens ([`super::settings_view::warning_strip`]).
//! - The page is one keyboard stop: a focusable group node named by the
//!   screen's title that contains every heading and paragraph, built as
//!   [`super::group`] builds a radio group. While it has the keyboard focus
//!   the plain arrows scroll it by a line, Page Up and Page Down by the
//!   visible height less a line, Home and End to its ends; egui's own move
//!   of the focus by an arrow is cancelled in the same pass, so the focus
//!   stays. Without that focus the keys do nothing here.
//! - The focus ring shows only while the focus came from the keyboard, as
//!   on the window's radio groups; a click on the page gives it no focus.

use egui::accesskit::Role;
use egui::{Event, Id, Key, Rect, Sense, Ui, UiBuilder, vec2};

use crate::i18n::Strings;
use crate::platform::System;
use crate::theme::tokens::{self, radius};
use crate::window::group::{focus_ring, keyboard_mark, pointer_acted_in};
use crate::window::info_view::{ROW, header, padded, text};
use crate::window::settings_view::warning_strip;

/// One line step, in points: Chromium's `kPixelsPerLineStep`
/// (`cc/input/scroll_utils.h`). The page step, the visible height less the
/// same 40, follows the overlap of that file's `CalculatePageStep`, so a
/// reader keeps their place across a page.
const LINE: f32 = 40.0;

/// A scroll to an end: more than any page can be tall, finite so that no
/// infinity reaches egui's arithmetic.
const TO_AN_END: f32 = 1.0e6;

/// The focus ring's distance inside the region's edge: the ring is drawn
/// 2 points outside the rect it is given, so this keeps it on the page.
const RING_INSET: f32 = 2.0;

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
        paragraphs: &["help-bare-1", "help-bare-2", "help-bare-off"],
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

/// Whether the paragraph `id` of [`SECTIONS`] is shown on `system`.
pub(crate) fn shown_on(id: &str, system: System) -> bool {
    system == System::Macos || !MACOS_ONLY.contains(&id)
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
    let had_focus = ui.ctx().memory(|memory| memory.had_focus_last_frame(id));
    let title = strings.label(TITLE_ID);
    let builder = UiBuilder::new()
        .scope_id(id)
        .sense(Sense::focusable_noninteractive())
        .accessibility_role(Role::Group)
        .accessibility_label(title);
    // A scope, not `new_child`: the region takes the rest of the block and
    // the block's layout accounts for it.
    let region = ui.scope_builder(builder, |ui| {
        let scroll = taken_keys(ui, id);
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
        scroll.is_some()
    });
    let area = region.response.rect;
    set_bounds(ui, id, area);
    let pointer_inside = pointer_acted_in(ui, area);
    if keyboard_mark(ui, id, had_focus, pointer_inside, region.inner) {
        let palette = tokens::palette(ui.ctx().theme());
        focus_ring(ui.painter(), area.shrink(RING_INSET), radius::R2, palette);
    }
}

/// The sections of [`SECTIONS`], top to bottom: each heading as the
/// information screens' headers, each paragraph shown on `system`
/// ([`shown_on`]) as their paragraphs.
fn page(ui: &mut Ui, strings: &Strings, system: System) {
    // The rows carry their own padding, as on the information screens.
    ui.spacing_mut().item_spacing.y = 0.0;
    for section in &SECTIONS {
        header(ui, &strings.label(section.heading));
        for id in section.paragraphs.iter().filter(|id| shown_on(id, system)) {
            padded(ui, ROW, |ui| {
                text(ui, &strings.label(id), &tokens::T5_REGULAR, false);
            });
        }
    }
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
/// held key keeps scrolling), taken from the input while the region `id`
/// has the focus; egui's own focus move for an arrow is cancelled, as
/// [`super::group`]'s `step` does. `None` without the focus, under a modal
/// layer, or when no such key was pressed.
fn taken_keys(ui: &Ui, id: Id) -> Option<Scroll> {
    let focused = ui.ctx().memory(|memory| memory.has_focus(id));
    let layer = ui.layer_id();
    if !focused || !ui.ctx().memory(|memory| memory.allows_interaction(layer)) {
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
