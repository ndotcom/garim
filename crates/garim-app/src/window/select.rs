// SPDX-License-Identifier: GPL-3.0-or-later
//! A select-only drop-down: a field that shows the chosen entry and opens a
//! list of all entries under it (`docs/ui-spec.md` section 7, the language
//! row). It is Garim's own, not egui's `ComboBox`: that one's items are
//! toggle buttons, its open list moves the keyboard focus onto them and
//! wraps at the ends, and arrows on the closed button move the focus away.
//!
//! The keys follow the WAI-ARIA Authoring Practices' select-only combobox,
//! with Win32's choices where the sources disagree: an arrow on the closed
//! control opens the list and changes nothing, and Tab closes an open list
//! without committing, so a change is always an explicit act.
//! - Closed and focused: Down, Up, Enter and Space open the list with the
//!   highlight on the chosen entry; Home, End, Left, Right and letters do
//!   nothing; Escape is not taken (egui drops the focus, as for any widget).
//! - Open: Down and Up move the highlight and stop at the ends; Home and
//!   End go to the first and the last entry; Left and Right do nothing;
//!   Enter and Space commit the highlighted entry and close; Escape closes
//!   without change; Tab and Shift+Tab close without change and the focus
//!   moves on.
//! - A click on the field toggles the list and gives the control the
//!   keyboard focus, which a native pop-up button on macOS does not do:
//!   Garim's does because an open list must take the keys. A click on an
//!   entry commits it and closes.
//!
//! Invariants:
//! - Whether the list is open lives in egui's popup memory, so a pass that
//!   does not draw the control closes it without the caller's code; so do
//!   a click outside the list, the window losing the focus, `enabled ==
//!   false` and a field not wholly inside the visible clip. None of them
//!   commits.
//! - The list toggles only on a pointer click or an accessibility Click,
//!   never on the click egui makes of Enter or Space on a focused widget;
//!   Enter and Space act on their first press only, so a held key opens
//!   once and never commits by repeat.
//! - While the control is focused or its list is open every plain arrow is
//!   consumed and egui's spatial focus move is cancelled in the same pass,
//!   as `group.rs` does for a radio group.
//! - The control is one focusable `ComboBox` node labelled by the caller's
//!   node, whose value is the chosen entry's whole label (the field cuts it
//!   with an ellipsis); the open list is a `ListBox` child of it, its rows
//!   `ListBoxOption`s with a selected state, clickable but not focusable,
//!   and the highlighted row is the control's active descendant.

use std::sync::Arc;

use egui::accesskit::Role;
use egui::text::TextWrapping;
use egui::{
    Align, Color32, Context, Event, FontSelection, Frame, Id, InnerResponse, Key, Painter,
    PointerButton, Popup, PopupCloseBehavior, PopupKind, Pos2, Rect, Response, ScrollArea, Sense,
    Stroke, Ui, UiBuilder, Vec2, WidgetInfo, WidgetText, accesskit, pos2, vec2,
};

use crate::theme::fonts;
use crate::theme::tokens::{self, radius, size, space};
use crate::window::controls::tick;
use crate::window::group::{bring_into_view, focus_ring, keyboard_mark, pointer_acted_in};
use crate::window::icons::{self, Icon};

/// Rows shown before the list scrolls.
const ROWS_SHOWN: usize = 6;

/// The list's edge: 1 point of `stroke-neutral-contrast`.
const EDGE: f32 = 1.0;

/// The box of the field's chevron, and of the tick at the right of the
/// chosen row below it.
const MARK: f32 = 18.0;

/// The tick's side: the swatches' tick, so its stroke is 2 points as an
/// icon's at 24 is.
const TICK: f32 = 16.0;

/// `group::focus_ring`'s width and its distance from what it rings.
const RING: f32 = 2.0;

/// One entry: what is shown and read aloud, and, when it differs from the
/// window's, the language it is written in (a BCP 47 tag).
pub(crate) struct Entry<'a> {
    pub label: &'a str,
    pub language: Option<&'a str>,
}

/// A select-only drop-down `id` filling the available width, one row high,
/// showing `entries[chosen]` and labelled by the node `labelled_by`.
/// Returns the index committed in this pass, if any (it may equal
/// `chosen`). With `enabled` false nothing opens or commits and an open
/// list closes. `entries` empty draws an empty field that never opens.
pub(crate) fn select(
    ui: &mut Ui,
    id: Id,
    labelled_by: Id,
    entries: &[Entry<'_>],
    chosen: usize,
    enabled: bool,
) -> Option<usize> {
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), size::ROW_MIN), Sense::hover());
    let had_focus = ui.ctx().memory(|memory| memory.had_focus_last_frame(id));
    let response = ui.interact(rect, id, Sense::click());
    let acting = enabled
        && !entries.is_empty()
        && ui.clip_rect().contains_rect(rect)
        && ui.input(|input| input.focused);
    let mut state = load(ui.ctx(), id);
    let mut committed = None;
    let before = state.highlight;
    if acting {
        committed = act(ui, &response, &mut state, chosen, entries.len());
    } else {
        Popup::close_id(ui.ctx(), list_id(id));
    }
    let open = Popup::is_id_open(ui.ctx(), list_id(id));
    let opening = open && !state.was_open;
    if opening {
        state.highlight = chosen.min(entries.len().saturating_sub(1));
        ui.ctx().request_repaint();
    }
    if open {
        // Scrolled to the highlight only when it opens or a key moves it, so
        // the wheel can scroll away from it.
        let reveal = opening || state.highlight != before;
        let picked = list(ui, &response, entries, chosen, &mut state, reveal);
        committed = committed.or(picked);
    }
    let pointer_inside = pointer_acted_in(ui, rect);
    let ring = keyboard_mark(ui, id, had_focus, pointer_inside, false);
    paint_field(ui, &response, entries.get(chosen), ring);
    let focused = ui.ctx().memory(|memory| memory.has_focus(id));
    if focused && !had_focus && !pointer_inside {
        bring_into_view(ui, rect);
    }
    state.was_open = Popup::is_id_open(ui.ctx(), list_id(id));
    describe(ui, (id, labelled_by), entries, chosen, &state);
    ui.data_mut(|data| data.insert_temp(state_id(id), state));
    committed
}

/// Whether `id`'s list is open: what the window asks before its own rule
/// for Escape.
pub(crate) fn is_open(ctx: &Context, id: Id) -> bool {
    Popup::is_id_open(ctx, list_id(id))
}

/// What a control keeps between passes, in egui's data store.
#[derive(Clone, Copy, Default)]
struct State {
    /// The highlighted entry of the open list.
    highlight: usize,
    /// The list was open at the end of the last pass: an opening resets
    /// the highlight to the chosen entry.
    was_open: bool,
    /// The list was opened, or the highlight last moved, by a key: the
    /// highlighted row then carries the focus ring.
    by_key: bool,
}

fn state_id(id: Id) -> Id {
    id.with("garim-select-state")
}

fn load(ctx: &Context, id: Id) -> State {
    ctx.data(|data| data.get_temp(state_id(id)).unwrap_or_default())
}

/// The id of `id`'s popup, the one place both [`select`] and [`is_open`]
/// derive it.
fn list_id(id: Id) -> Id {
    id.with("garim-select-list")
}

/// The id of the row of entry `index` in `id`'s list.
fn row_id(id: Id, index: usize) -> Id {
    id.with(("garim-select-row", index))
}

/// The keys of this pass that concern the control.
#[derive(Default)]
struct Keys {
    forward: usize,
    back: usize,
    home: bool,
    end: bool,
    /// A first press of Enter or Space (not a repeat).
    activate: bool,
    escape: bool,
    tab: bool,
}

/// The control's keys and clicks for one pass, on an enabled, visible
/// control in a focused window. Returns the committed index, if any.
fn act(
    ui: &Ui,
    response: &Response,
    state: &mut State,
    chosen: usize,
    count: usize,
) -> Option<usize> {
    let (ctx, id) = (ui.ctx(), response.id);
    let list = list_id(id);
    let open = Popup::is_id_open(ctx, list);
    let focused = response.has_focus();
    let keys = keys(ui, focused || open, open);
    let toggled = response.clicked_by(PointerButton::Primary)
        || ui.input(|input| input.has_accesskit_action_request(id, accesskit::Action::Click));
    let focus = || ctx.memory_mut(|memory| memory.request_focus(id));
    if open {
        if keys.escape || keys.tab {
            Popup::close_id(ctx, list);
            if keys.escape {
                focus();
            }
        } else if keys.activate || toggled {
            Popup::close_id(ctx, list);
            focus();
            return keys.activate.then_some(state.highlight);
        } else if let Some(to) = walk(state.highlight, count, &keys) {
            state.highlight = to;
            state.by_key = true;
        }
    } else if toggled || (focused && (keys.activate || keys.forward + keys.back > 0)) {
        Popup::open_id(ctx, list);
        focus();
        state.highlight = chosen;
        state.by_key = !toggled;
    }
    None
}

/// Where the open list's keys move the highlight from `at`, or `None` when
/// no moving key was pressed. Home and End first, then the net count of
/// arrows; the ends stop, they do not wrap.
fn walk(at: usize, count: usize, keys: &Keys) -> Option<usize> {
    if !(keys.home || keys.end || keys.forward + keys.back > 0) {
        return None;
    }
    let last = count.saturating_sub(1);
    let mut to = at.min(last);
    if keys.home {
        to = 0;
    }
    if keys.end {
        to = last;
    }
    to = if keys.forward >= keys.back {
        (to + (keys.forward - keys.back)).min(last)
    } else {
        to.saturating_sub(keys.back - keys.forward)
    };
    Some(to)
}

/// The keys of this pass. With `mine` (the control focused or its list
/// open) the plain arrows are consumed and egui's spatial focus move is
/// cancelled; with `open` also Home and End.
fn keys(ui: &Ui, mine: bool, open: bool) -> Keys {
    if !mine {
        return Keys::default();
    }
    let mut keys = Keys::default();
    let mut arrows = 0;
    ui.input_mut(|input| {
        // Plain keys only, as egui moves the focus only on plain arrows.
        input.events.retain(|event| {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                repeat,
                ..
            } = event
            else {
                return true;
            };
            if !*repeat && matches!(key, Key::Enter | Key::Space) {
                keys.activate = true;
            }
            if !modifiers.is_none() {
                return true;
            }
            match key {
                Key::ArrowDown => keys.forward += 1,
                Key::ArrowUp => keys.back += 1,
                Key::ArrowLeft | Key::ArrowRight => arrows += 1,
                Key::Home if open => keys.home = true,
                Key::End if open => keys.end = true,
                _ => return true,
            }
            false
        });
        keys.escape = input.key_pressed(Key::Escape);
        keys.tab = input.key_pressed(Key::Tab);
    });
    if arrows + keys.forward + keys.back > 0 {
        ui.ctx()
            .memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    keys
}

/// The open list under (or above) the field: its popup, its rows, and what
/// a click or the moving pointer did to them. Returns the entry a click on
/// a row committed, after closing the list and giving the control the
/// focus.
fn list(
    ui: &Ui,
    response: &Response,
    entries: &[Entry<'_>],
    chosen: usize,
    state: &mut State,
    reveal: bool,
) -> Option<usize> {
    let (ctx, id) = (ui.ctx(), response.id);
    let palette = tokens::palette(ctx.theme());
    let frame = Frame::NONE
        .fill(palette.bg_layer_floating.color32())
        .corner_radius(radius::R2_5)
        .stroke(Stroke::new(EDGE, palette.stroke_neutral_contrast.color32()))
        .inner_margin(space::X1);
    let width = response.rect.width();
    let inner = width - 2.0 * (space::X1 + EDGE);
    let shown: Option<InnerResponse<Option<usize>>> =
        Popup::new(list_id(id), ctx.clone(), response, ui.layer_id())
            .kind(PopupKind::Popup)
            .open_memory(None)
            .anchor_widget(id)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .gap(space::X1)
            .width(width)
            .frame(frame)
            .show(|ui| {
                ui.set_width(inner);
                rows(ui, id, entries, chosen, state, reveal)
            });
    let shown = shown?;
    let focus = || ctx.memory_mut(|memory| memory.request_focus(id));
    if pointer_acted_in(ui, shown.response.rect) {
        // egui gives the focus away on a press elsewhere than the control;
        // an open list must keep taking the keys.
        focus();
    }
    let picked = shown.inner;
    if picked.is_some() {
        Popup::close_id(ctx, list_id(id));
        focus();
    }
    picked
}

/// The rows of the open list inside a scroll area of at most
/// [`ROWS_SHOWN`] rows, under one `ListBox` node that is the control's
/// child. Returns the entry clicked, by the pointer or an accessibility
/// Click; a row under a moving pointer becomes the highlight.
fn rows(
    ui: &mut Ui,
    id: Id,
    entries: &[Entry<'_>],
    chosen: usize,
    state: &mut State,
    reveal: bool,
) -> Option<usize> {
    let scroll = ScrollArea::vertical()
        .id_salt(id.with("garim-select-scroll"))
        .max_height(ROWS_SHOWN as f32 * size::ROW_MIN)
        .auto_shrink([false, true]);
    scroll
        .show(ui, |ui| {
            let builder = UiBuilder::new()
                .accessibility_parent(id)
                .accessibility_role(Role::ListBox);
            ui.scope_builder(builder, |ui| {
                list_box(ui, id, entries, chosen, state, reveal)
            })
            .inner
        })
        .inner
}

/// The body of [`rows`], inside the `ListBox` scope: each row placed,
/// described and painted. A pointer that moved this pass onto a row makes
/// it the highlight; a key-free highlight carries no ring.
fn list_box(
    ui: &mut Ui,
    id: Id,
    entries: &[Entry<'_>],
    chosen: usize,
    state: &mut State,
    reveal: bool,
) -> Option<usize> {
    let moved = ui.input(|input| {
        let moved = |event: &Event| matches!(event, Event::PointerMoved(_));
        input.events.iter().any(moved)
    });
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let mut clicked = None;
    let mut placed = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let (rect, row) = row(ui, id, index);
        if row.clicked() {
            clicked = Some(index);
        }
        if moved && row.hovered() {
            state.highlight = index;
            state.by_key = false;
        }
        describe_row(ui, &row, entry, index == chosen);
        placed.push(rect);
    }
    if let Some(rect) = placed.get(state.highlight)
        && reveal
    {
        bring_into_view(ui, *rect);
    }
    for (index, (rect, entry)) in placed.iter().zip(entries).enumerate() {
        let look = RowLook {
            highlighted: index == state.highlight,
            ring: index == state.highlight && state.by_key,
            chosen: index == chosen,
        };
        paint_row(ui.painter(), *rect, entry, look);
    }
    // A `Ui`'s node has no bounds of its own: give the list the part of it
    // that the scroll area shows.
    let shown = ui.clip_rect().intersect(ui.min_rect());
    let list = ui.unique_id();
    ui.ctx()
        .accesskit_node_builder(list, |node| node.set_bounds(bounds(shown)));
    clicked
}

/// One row of the list, `ROW_MIN` high and as wide as the list: its rect
/// and its response, clickable and not focusable.
fn row(ui: &mut Ui, id: Id, index: usize) -> (Rect, Response) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, size::ROW_MIN), Sense::hover());
    (rect, ui.interact(rect, row_id(id, index), Sense::CLICK))
}

/// `rect` as AccessKit's bounds.
fn bounds(rect: Rect) -> accesskit::Rect {
    accesskit::Rect {
        x0: rect.min.x.into(),
        y0: rect.min.y.into(),
        x1: rect.max.x.into(),
        y1: rect.max.y.into(),
    }
}

/// The field: filled `bg-neutral-weak` (`bg-neutral-weak-pressed` while
/// hovered or held), the chosen label in `t5-regular` `fg-neutral` on one
/// line cut with an ellipsis, the chevron at the right, and the focus ring
/// while the focus came from the keyboard.
fn paint_field(ui: &Ui, response: &Response, shown: Option<&Entry<'_>>, ring: bool) {
    let palette = tokens::palette(ui.ctx().theme());
    let (rect, painter) = (response.rect, ui.painter());
    let fill = if response.hovered() || response.is_pointer_button_down_on() {
        palette.bg_neutral_weak_pressed
    } else {
        palette.bg_neutral_weak
    };
    painter.rect_filled(rect, radius::R2_5, fill.color32());
    let colour = palette.fg_neutral.color32();
    if let Some(entry) = shown {
        let width = rect.width() - 2.0 * space::X4 - MARK - space::X2;
        let at = pos2(rect.left() + space::X4, rect.center().y);
        one_line(painter, entry.label, at, width, colour);
    }
    let centre = pos2(rect.right() - space::X4 - MARK / 2.0, rect.center().y);
    icons::paint(painter, Icon::ChevronDown, centre, MARK, colour);
    if ring {
        focus_ring(painter, rect, radius::R2_5, palette);
    }
}

/// How a row of the open list is painted on this pass.
struct RowLook {
    highlighted: bool,
    /// The focus ring inside the highlighted row: the highlight last moved
    /// by a key.
    ring: bool,
    chosen: bool,
}

/// A row: the highlighted one filled `bg-neutral-weak`, with the focus ring
/// inside it when asked; the label in `t5-regular` `fg-neutral` cut with an
/// ellipsis; the tick at the right of the chosen entry. The label and the
/// tick line up with the field's label and chevron above.
fn paint_row(painter: &Painter, rect: Rect, entry: &Entry<'_>, look: RowLook) {
    let palette = tokens::palette(painter.ctx().theme());
    if look.highlighted {
        painter.rect_filled(rect, radius::R2, palette.bg_neutral_weak.color32());
    }
    if look.ring {
        // `focus_ring` strokes outside its rect, 2 points out and 2 wide:
        // shrunk by both, its outer edge is the row's, its corners the fill's.
        let inner = 2.0 * RING;
        focus_ring(painter, rect.shrink(inner), radius::R2 - inner, palette);
    }
    let colour = palette.fg_neutral.color32();
    let inset = space::X4 - space::X1 - EDGE;
    let width = rect.width() - 2.0 * inset - MARK - space::X2;
    one_line(
        painter,
        entry.label,
        pos2(rect.left() + inset, rect.center().y),
        width,
        colour,
    );
    if look.chosen {
        let centre = pos2(rect.right() - inset - MARK / 2.0, rect.center().y);
        tick(painter, centre, TICK, colour);
    }
}

/// `text` in `t5-regular` on one line, its left edge and vertical centre at
/// `at`, cut with an ellipsis at `width`.
fn one_line(painter: &Painter, text: &str, at: Pos2, width: f32, colour: Color32) {
    let rich = WidgetText::from(fonts::rich(text, &tokens::T5_REGULAR).color(colour));
    let style = painter.ctx().global_style();
    let job = rich.into_layout_job(&style, FontSelection::Default, Align::Min);
    let mut job = Arc::unwrap_or_clone(job);
    job.wrap = TextWrapping::truncate_at_width(width.max(0.0));
    let galley = painter.layout_job(job);
    let pos = at - vec2(0.0, galley.size().y / 2.0);
    painter.galley(pos, galley, Color32::PLACEHOLDER);
}

/// A row's node: a `ListBoxOption` named by its label, selected when it is
/// the chosen entry (not toggled), with its language when it has one.
fn describe_row(ui: &Ui, row: &Response, entry: &Entry<'_>, chosen: bool) {
    row.widget_info(|| WidgetInfo::labeled(Role::ListBoxOption, true, entry.label));
    ui.ctx().accesskit_node_builder(row.id, |node| {
        node.set_selected(chosen);
        if let Some(language) = entry.language {
            node.set_language(language);
        }
    });
}

/// The control's node: a `ComboBox` labelled by `labelled_by`, whose value
/// is the chosen entry's whole label (and its language), expanded while
/// the list is open, with the highlighted row as its active descendant.
fn describe(
    ui: &Ui,
    (id, labelled_by): (Id, Id),
    entries: &[Entry<'_>],
    chosen: usize,
    state: &State,
) {
    let shown = entries.get(chosen);
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_role(Role::ComboBox);
        node.clear_label();
        node.push_labelled_by(labelled_by.accesskit_id());
        if let Some(entry) = shown {
            node.set_value(entry.label);
            if let Some(language) = entry.language {
                node.set_language(language);
            }
        }
        node.set_expanded(state.was_open);
        if state.was_open {
            node.set_active_descendant(row_id(id, state.highlight).accesskit_id());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::icons::{self, Icon};
    use crate::window::test_support::{
        Tree, bounds, click, each_shape, frame_high, key, painted_texts, themed,
    };
    use egui::accesskit::{Action, ActionRequest, Node, Role, TreeId};
    use egui::epaint::{ColorMode, CornerRadius, RectShape};
    use egui::{Color32, Event, Key, Modifiers, Pos2, Rect, Shape, UiBuilder, pos2};

    const LABELS: [&str; 4] = ["System", "English", "한국어", "Français"];
    const LANGUAGES: [Option<&str>; 4] = [None, Some("en"), Some("ko"), Some("fr")];
    const LEFT: f32 = 20.0;

    fn control() -> Id {
        Id::unique("test-select")
    }

    fn label() -> Id {
        Id::unique("test-select-label")
    }

    /// A test window: a button, the control, a button, in a column.
    struct Window {
        ctx: Context,
        labels: Vec<String>,
        chosen: usize,
        enabled: bool,
        drawn: bool,
        top: f32,
        width: f32,
        clip: Option<Rect>,
        height: f32,
        focused: bool,
        returned: Vec<usize>,
    }

    fn window() -> Window {
        Window {
            ctx: themed(),
            labels: LABELS.iter().map(|label| (*label).to_owned()).collect(),
            chosen: 1,
            enabled: true,
            drawn: true,
            top: 100.0,
            width: 300.0,
            clip: None,
            height: tokens::WINDOW_HEIGHT,
            focused: true,
            returned: Vec::new(),
        }
    }

    /// A window of `count` entries named "Entry 0", "Entry 1", ...
    fn long_window(count: usize) -> Window {
        Window {
            labels: (0..count).map(|index| format!("Entry {index}")).collect(),
            chosen: 0,
            ..window()
        }
    }

    impl Window {
        fn field(&self) -> Rect {
            Rect::from_min_size(pos2(LEFT, self.top), vec2(self.width, size::ROW_MIN))
        }

        fn draw(&mut self, ui: &mut Ui) {
            let before = Rect::from_min_size(pos2(LEFT, 10.0), vec2(100.0, 30.0));
            ui.put(before, egui::Button::new("Before"));
            if self.drawn {
                let mut child = ui.new_child(UiBuilder::new().max_rect(self.field()));
                if let Some(clip) = self.clip {
                    child.set_clip_rect(clip);
                }
                let entries: Vec<Entry<'_>> = self
                    .labels
                    .iter()
                    .enumerate()
                    .map(|(index, label)| Entry {
                        label,
                        language: LANGUAGES.get(index).copied().flatten(),
                    })
                    .collect();
                let picked = select(
                    &mut child,
                    control(),
                    label(),
                    &entries,
                    self.chosen,
                    self.enabled,
                );
                if let Some(index) = picked {
                    self.returned.push(index);
                    self.chosen = index;
                }
            }
            let after = Rect::from_min_size(pos2(LEFT, self.height - 40.0), vec2(100.0, 30.0));
            ui.put(after, egui::Button::new("After"));
        }

        fn pass(&mut self, events: Vec<Event>) -> Tree {
            let ctx = self.ctx.clone();
            let (height, focused) = (self.height, self.focused);
            frame_high(&ctx, (height, focused), events, |ui| self.draw(ui))
        }

        fn click(&mut self, at: Pos2) -> Tree {
            let ctx = self.ctx.clone();
            click(&ctx, at, |ui| self.draw(ui))
        }

        fn open(&self) -> bool {
            is_open(&self.ctx, control())
        }

        fn has_focus(&self) -> bool {
            self.ctx.memory(|memory| memory.has_focus(control()))
        }

        /// Tab until the control has the focus; a fresh pass first.
        fn focus(&mut self) {
            self.pass(Vec::new());
            for _ in 0..3 {
                if self.has_focus() {
                    return;
                }
                self.pass(key(Key::Tab));
            }
            assert!(self.has_focus(), "Tab never reached the control");
        }

        /// The control focused by Tab and its list opened by Down; the tree
        /// of the pass after the opening one.
        fn opened(&mut self) -> Tree {
            self.focus();
            self.pass(key(Key::ArrowDown));
            self.pass(Vec::new())
        }
    }

    fn combo(tree: &Tree) -> &Node {
        tree.of_role(Role::ComboBox).expect("no ComboBox")
    }

    /// The label of the control's active descendant.
    fn highlighted(tree: &Tree) -> Option<String> {
        let active = combo(tree).active_descendant()?;
        tree.node(active)?.label().map(str::to_owned)
    }

    fn row(tree: &Tree, label: &str) -> Rect {
        let found = tree
            .nodes
            .iter()
            .find(|node| node.role() == Role::ListBoxOption && node.label() == Some(label));
        bounds(found.unwrap_or_else(|| panic!("no row {label}")))
    }

    fn accessibility_click(target: Id) -> Vec<Event> {
        let request = ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: target.accesskit_id(),
            data: None,
        };
        vec![Event::AccessKitActionRequest(request)]
    }

    fn press(key_: Key, repeat: bool) -> Event {
        Event::Key {
            key: key_,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: Modifiers::NONE,
        }
    }

    // The keys, closed.

    #[test]
    fn down_up_enter_and_space_open_on_the_chosen_entry_and_commit_nothing() {
        for pressed in [Key::ArrowDown, Key::ArrowUp, Key::Enter, Key::Space] {
            let mut window = window();
            window.focus();
            window.pass(key(pressed));
            let tree = window.pass(Vec::new());
            assert!(window.open(), "{pressed:?}: not open");
            assert_eq!(
                highlighted(&tree).as_deref(),
                Some(LABELS[1]),
                "{pressed:?}"
            );
            assert!(window.returned.is_empty(), "{pressed:?}");
            assert!(window.has_focus(), "{pressed:?}");
        }
    }

    #[test]
    fn home_end_left_right_and_letters_do_nothing_on_the_closed_control() {
        for pressed in [Key::Home, Key::End, Key::ArrowLeft, Key::ArrowRight, Key::E] {
            let mut window = window();
            window.focus();
            let mut events = key(pressed);
            events.push(Event::Text("e".to_owned()));
            window.pass(events);
            window.pass(Vec::new());
            assert!(!window.open(), "{pressed:?}: opened");
            assert!(window.has_focus(), "{pressed:?}: the focus moved");
            assert!(window.returned.is_empty(), "{pressed:?}");
        }
    }

    #[test]
    fn escape_on_the_closed_control_is_not_taken() {
        let mut window = window();
        window.focus();
        window.pass(key(Key::Escape));
        assert!(!window.open());
        // egui's own rule: a plain Escape drops the focus.
        assert!(!window.has_focus());
    }

    // The keys, open.

    #[test]
    fn down_and_up_step_and_stop_at_the_ends() {
        let mut window = window();
        window.opened();
        let mut seen = Vec::new();
        for pressed in [Key::ArrowDown; 3].into_iter().chain([Key::ArrowUp; 4]) {
            let tree = window.pass(key(pressed));
            seen.push(highlighted(&tree).unwrap_or_default());
        }
        let expected = [
            "한국어",
            "Français",
            "Français",
            "한국어",
            "English",
            "System",
            "System",
        ];
        assert_eq!(seen, expected);
        assert!(window.open());
        assert!(window.returned.is_empty());
        assert!(window.has_focus());
    }

    #[test]
    fn home_and_end_go_to_the_first_and_the_last_entry() {
        let mut window = window();
        window.opened();
        let tree = window.pass(key(Key::End));
        assert_eq!(highlighted(&tree).as_deref(), Some("Français"));
        let tree = window.pass(key(Key::Home));
        assert_eq!(highlighted(&tree).as_deref(), Some("System"));
        assert!(window.open());
        assert!(window.returned.is_empty());
    }

    #[test]
    fn left_and_right_do_nothing_in_the_open_list() {
        let mut window = window();
        window.opened();
        for pressed in [Key::ArrowLeft, Key::ArrowRight] {
            let tree = window.pass(key(pressed));
            assert_eq!(
                highlighted(&tree).as_deref(),
                Some(LABELS[1]),
                "{pressed:?}"
            );
            assert!(window.open(), "{pressed:?}");
            assert!(window.has_focus(), "{pressed:?}");
        }
    }

    #[test]
    fn enter_and_space_commit_the_highlight_close_and_keep_the_focus() {
        for pressed in [Key::Enter, Key::Space] {
            let mut window = window();
            window.opened();
            window.pass(key(Key::ArrowDown));
            window.pass(key(pressed));
            let tree = window.pass(Vec::new());
            assert_eq!(window.returned, [2], "{pressed:?}");
            assert!(!window.open(), "{pressed:?}");
            assert!(window.has_focus(), "{pressed:?}");
            assert_eq!(combo(&tree).value(), Some("한국어"), "{pressed:?}");
        }
    }

    #[test]
    fn escape_closes_without_change_and_keeps_the_focus() {
        let mut window = window();
        window.opened();
        window.pass(key(Key::ArrowDown));
        window.pass(key(Key::Escape));
        window.pass(Vec::new());
        assert!(!window.open());
        assert!(window.returned.is_empty());
        assert!(window.has_focus());
    }

    #[test]
    fn tab_and_shift_tab_close_without_committing_and_move_the_focus() {
        for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
            let mut window = window();
            window.opened();
            window.pass(key(Key::ArrowDown));
            let tab = [true, false].map(|pressed| Event::Key {
                key: Key::Tab,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            });
            window.pass(tab.to_vec());
            assert!(!window.open(), "{modifiers:?}");
            // egui moves the focus back a pass late (`Focus::interested_in_focus`).
            let tree = window.pass(Vec::new());
            assert!(window.returned.is_empty(), "{modifiers:?}");
            assert!(!window.has_focus(), "{modifiers:?}");
            let name = if modifiers.shift { "Before" } else { "After" };
            let focus = tree.focus.as_ref().and_then(|node| node.label());
            assert_eq!(focus, Some(name), "{modifiers:?}");
        }
    }

    #[test]
    fn a_held_enter_opens_once_and_commits_nothing() {
        let mut window = window();
        window.focus();
        window.pass(vec![press(Key::Enter, false)]);
        for _ in 0..3 {
            window.pass(vec![press(Key::Enter, true)]);
        }
        let release = Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        window.pass(vec![release]);
        assert!(window.open());
        assert!(window.returned.is_empty());
    }

    // The pointer.

    #[test]
    fn a_click_toggles_the_list_and_gives_the_control_the_focus() {
        let mut window = window();
        window.pass(Vec::new());
        let centre = window.field().center();
        window.click(centre);
        window.pass(Vec::new());
        assert!(window.open());
        assert!(window.has_focus());
        window.click(centre);
        window.pass(Vec::new());
        assert!(!window.open());
        assert!(window.has_focus());
        assert!(window.returned.is_empty());
    }

    #[test]
    fn a_click_then_escape_in_the_very_next_pass_closes_and_keeps_the_focus() {
        let mut window = window();
        window.pass(Vec::new());
        window.click(window.field().center());
        window.pass(key(Key::Escape));
        window.pass(Vec::new());
        assert!(!window.open());
        assert!(window.has_focus());
    }

    #[test]
    fn a_click_on_an_entry_commits_it_closes_and_focuses_the_control() {
        let mut window = window();
        window.pass(Vec::new());
        window.click(window.field().center());
        let tree = window.pass(Vec::new());
        window.click(row(&tree, "Français").center());
        window.pass(Vec::new());
        assert_eq!(window.returned, [3]);
        assert!(!window.open());
        assert!(window.has_focus());
    }

    #[test]
    fn down_after_a_click_on_an_entry_opens_the_list_and_keeps_the_focus() {
        let mut window = window();
        window.pass(Vec::new());
        window.click(window.field().center());
        let tree = window.pass(Vec::new());
        window.click(row(&tree, "Français").center());
        window.pass(key(Key::ArrowDown));
        let tree = window.pass(Vec::new());
        assert!(window.open());
        assert!(window.has_focus());
        assert_eq!(highlighted(&tree).as_deref(), Some("Français"));
    }

    #[test]
    fn a_click_outside_closes_without_change() {
        let mut window = window();
        window.pass(Vec::new());
        window.click(window.field().center());
        window.pass(Vec::new());
        window.click(pos2(400.0, 500.0));
        window.pass(Vec::new());
        assert!(!window.open());
        assert!(window.returned.is_empty());
    }

    #[test]
    fn an_accessibility_click_toggles_the_control_and_commits_an_option() {
        let mut window = window();
        window.pass(Vec::new());
        window.pass(accessibility_click(control()));
        window.pass(Vec::new());
        assert!(window.open());
        window.pass(accessibility_click(control()));
        window.pass(Vec::new());
        assert!(!window.open());
        window.pass(accessibility_click(control()));
        window.pass(Vec::new());
        window.pass(accessibility_click(row_id(control(), 2)));
        window.pass(Vec::new());
        assert_eq!(window.returned, [2]);
        assert!(!window.open());
    }

    #[test]
    fn down_opens_with_the_ring_on_the_chosen_row() {
        let mut window = window();
        window.opened();
        let ring = window
            .ctx
            .data(|data| data.get_temp::<State>(state_id(control())));
        let state = ring.expect("no state");
        assert_eq!(state.highlight, 1);
        assert!(state.by_key);
    }

    #[test]
    fn a_resting_pointer_does_not_undo_the_arrows() {
        let mut window = window();
        window.chosen = 0;
        let tree = window.opened();
        let over = row(&tree, "System").center();
        let tree = window.pass(vec![Event::PointerMoved(over)]);
        assert_eq!(highlighted(&tree).as_deref(), Some("System"));
        window.pass(key(Key::ArrowDown));
        let tree = window.pass(key(Key::ArrowDown));
        assert_eq!(highlighted(&tree).as_deref(), Some("한국어"));
        let tree = window.pass(Vec::new());
        assert_eq!(highlighted(&tree).as_deref(), Some("한국어"));
    }

    #[test]
    fn a_moving_pointer_moves_the_highlight_and_clears_the_key_mark() {
        let mut window = window();
        let tree = window.opened();
        let over = row(&tree, "Français").center();
        let tree = window.pass(vec![Event::PointerMoved(over)]);
        assert_eq!(highlighted(&tree).as_deref(), Some("Français"));
        let state = window
            .ctx
            .data(|data| data.get_temp::<State>(state_id(control())));
        assert!(!state.expect("no state").by_key);
    }

    fn wheel(at: Pos2, points: f32) -> Vec<Event> {
        vec![
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, points),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]
    }

    /// The rows of the tree whose bounds lie inside the list's clip.
    /// The labels of the rows inside the list's shown part, top to bottom.
    fn shown_rows(tree: &Tree) -> Vec<String> {
        let list = tree.of_role(Role::ListBox).map(bounds).expect("no list");
        let mut shown: Vec<(f32, String)> = tree
            .nodes
            .iter()
            .filter(|node| node.role() == Role::ListBoxOption)
            .filter(|node| list.contains_rect(bounds(node)))
            .filter_map(|node| Some((bounds(node).top(), node.label()?.to_owned())))
            .collect();
        shown.sort_by(|a, b| a.0.total_cmp(&b.0));
        shown.into_iter().map(|(_, label)| label).collect()
    }

    #[test]
    fn ten_entries_show_six_rows_and_the_wheel_over_the_list_scrolls_it() {
        let mut window = long_window(10);
        let tree = window.opened();
        let first = row(&tree, "Entry 0");
        let sixth = row(&tree, "Entry 5");
        let seventh = row(&tree, "Entry 6");
        let list = tree.of_role(Role::ListBox).map(bounds).expect("no list");
        assert!((sixth.bottom() - first.top() - 6.0 * size::ROW_MIN).abs() < 0.5);
        assert!(
            (list.height() - 6.0 * size::ROW_MIN).abs() < 0.5,
            "{list:?}"
        );
        assert!(seventh.top() >= list.bottom() - 0.5, "{seventh:?} {list:?}");
        let six: Vec<String> = (0..6).map(|index| format!("Entry {index}")).collect();
        assert_eq!(shown_rows(&tree), six);
        window.pass(wheel(first.center(), -200.0));
        let tree = window.pass(Vec::new());
        let moved = row(&tree, "Entry 0");
        // egui eases a wheel's scroll over several passes; any move counts.
        assert!(moved.top() < first.top() - 1.0, "{moved:?} {first:?}");
        assert!(window.open());
    }

    #[test]
    fn a_click_on_the_scroll_bar_track_leaves_the_list_open() {
        let mut window = long_window(10);
        let tree = window.opened();
        let list = tree.of_role(Role::ListBox).map(bounds).expect("no list");
        let track = pos2(list.right() - 3.0, list.bottom() - 20.0);
        window.pass(vec![Event::PointerMoved(track)]);
        window.click(track);
        window.pass(Vec::new());
        assert!(window.open());
        assert!(window.returned.is_empty());
        assert!(window.has_focus());
    }

    // Closing without the caller's code.

    #[test]
    fn the_list_closes_when_the_control_is_not_drawn() {
        let mut window = window();
        window.opened();
        window.drawn = false;
        window.pass(Vec::new());
        window.drawn = true;
        window.pass(Vec::new());
        assert!(!window.open());
        assert!(window.returned.is_empty());
    }

    #[test]
    fn the_list_closes_when_the_control_is_disabled_and_nothing_opens_it() {
        let mut window = window();
        window.opened();
        window.enabled = false;
        window.pass(Vec::new());
        assert!(!window.open());
        for events in [
            key(Key::ArrowDown),
            key(Key::Enter),
            accessibility_click(control()),
        ] {
            window.pass(events);
            window.pass(Vec::new());
            assert!(!window.open());
        }
        window.click(window.field().center());
        window.pass(Vec::new());
        assert!(!window.open());
        assert!(window.returned.is_empty());
    }

    #[test]
    fn the_list_closes_when_the_window_loses_focus() {
        let mut window = window();
        window.opened();
        window.focused = false;
        window.pass(Vec::new());
        window.focused = true;
        window.pass(Vec::new());
        assert!(!window.open());
        assert!(window.returned.is_empty());
    }

    #[test]
    fn the_list_closes_when_the_field_leaves_the_clip() {
        let mut window = window();
        window.opened();
        let field = window.field();
        window.clip = Some(Rect::from_min_max(
            pos2(0.0, field.top() + 10.0),
            pos2(400.0, 600.0),
        ));
        window.pass(Vec::new());
        window.clip = None;
        window.pass(Vec::new());
        assert!(!window.open());
        assert!(window.returned.is_empty());
    }

    // The nodes.

    #[test]
    fn the_control_is_a_combo_box_labelled_by_the_given_node() {
        let mut window = window();
        let tree = window.pass(Vec::new());
        let node = combo(&tree);
        assert_eq!(node.labelled_by(), [label().accesskit_id()]);
        assert_eq!(node.value(), Some("English"));
        assert_eq!(node.language(), Some("en"));
        assert_eq!(node.is_expanded(), Some(false));
        assert_eq!(node.active_descendant(), None);
        assert!(tree.of_role(Role::ListBox).is_none());
        window.chosen = 0;
        let tree = window.pass(Vec::new());
        assert_eq!(combo(&tree).value(), Some("System"));
        assert_eq!(combo(&tree).language(), None);
    }

    #[test]
    fn the_open_list_is_a_list_box_of_options_under_the_control() {
        let mut window = window();
        let tree = window.opened();
        let node = combo(&tree);
        assert_eq!(node.is_expanded(), Some(true));
        let list_at = tree
            .nodes
            .iter()
            .position(|node| node.role() == Role::ListBox);
        let list_id = tree.ids[list_at.expect("no ListBox")];
        assert!(
            node.children().contains(&list_id),
            "not the control's child"
        );
        let list = tree.node(list_id).expect("no list");
        let options: Vec<&Node> = list
            .children()
            .iter()
            .filter_map(|child| tree.node(*child))
            .collect();
        let labels: Vec<_> = options.iter().map(|option| option.label()).collect();
        assert_eq!(labels, LABELS.map(Some));
        for (index, option) in options.iter().enumerate() {
            assert_eq!(option.role(), Role::ListBoxOption);
            assert_eq!(option.is_selected(), Some(index == 1), "{index}");
            assert_eq!(option.toggled(), None, "{index}");
            assert_eq!(option.language(), LANGUAGES[index], "{index}");
            assert!(option.supports_action(Action::Click), "{index}");
            assert!(!option.supports_action(Action::Focus), "{index}");
        }
        let active = node.active_descendant();
        assert_eq!(active, Some(row_id(control(), 1).accesskit_id()));
    }

    // The look.

    const THEMES: [egui::Theme; 2] = [egui::Theme::Light, egui::Theme::Dark];

    impl Window {
        /// [`Window::opened`], then passes until egui's fade-in of a new
        /// area (`Area::fade_in`, over egui's default animation time of
        /// 0.2 s, at the harness's predicted 1/60 s a pass: 12 passes) has
        /// ended, so colours are read at full opacity. The tree of the
        /// last pass.
        fn settled(&mut self) -> Tree {
            self.opened();
            for _ in 0..15 {
                self.pass(Vec::new());
            }
            self.pass(Vec::new())
        }
    }

    fn themed_window(theme: egui::Theme) -> Window {
        let window = window();
        window.ctx.set_theme(theme);
        window
    }

    fn near(a: Rect, b: Rect) -> bool {
        a.min.distance(b.min) < 0.5 && a.max.distance(b.max) < 0.5
    }

    /// The filled rectangles painted exactly over `rect`.
    fn fills(tree: &Tree, rect: Rect) -> Vec<Color32> {
        let mut found = Vec::new();
        each_shape(tree, &mut |shape| {
            if let Shape::Rect(shape) = shape
                && near(shape.rect, rect)
                && shape.fill != Color32::TRANSPARENT
            {
                found.push(shape.fill);
            }
        });
        found
    }

    /// The rectangles stroked in `colour` that lie inside `area`.
    fn rings_in(tree: &Tree, area: Rect, colour: Color32) -> Vec<Rect> {
        let mut found = Vec::new();
        each_shape(tree, &mut |shape| {
            if let Shape::Rect(shape) = shape
                && shape.stroke.color == colour
                && shape.stroke.width > 0.0
                && area.expand(0.5).contains_rect(shape.visual_bounding_rect())
            {
                found.push(shape.rect);
            }
        });
        found
    }

    /// The list's frame: the one rectangle filled with the floating layer.
    fn list_frame(tree: &Tree, theme: egui::Theme) -> &RectShape {
        let floating = tokens::palette(theme).bg_layer_floating.color32();
        let mut found = Vec::new();
        each_shape(tree, &mut |shape| {
            if let Shape::Rect(shape) = shape
                && shape.fill == floating
            {
                found.push(shape);
            }
        });
        assert_eq!(found.len(), 1, "{theme:?}: frames {found:?}");
        found[0]
    }

    /// The three-point lines of `width` in `colour` inside `area`: ticks.
    fn ticks_in(tree: &Tree, area: Rect, width: f32, colour: Color32) -> Vec<Rect> {
        let mut found = Vec::new();
        each_shape(tree, &mut |shape| {
            if let Shape::Path(path) = shape
                && path.points.len() == 3
                && path.stroke.width == width
                && path.stroke.color == ColorMode::Solid(colour)
                && area.contains_rect(shape.visual_bounding_rect())
            {
                found.push(shape.visual_bounding_rect());
            }
        });
        found
    }

    #[test]
    fn the_field_is_filled_weak_and_pressed_while_hovered_in_both_themes() {
        for theme in THEMES {
            let palette = tokens::palette(theme);
            let mut window = themed_window(theme);
            let tree = window.pass(Vec::new());
            let field = window.field();
            assert_eq!(
                fills(&tree, field),
                [palette.bg_neutral_weak.color32()],
                "{theme:?}"
            );
            let tree = window.pass(vec![Event::PointerMoved(field.center())]);
            let pressed = palette.bg_neutral_weak_pressed.color32();
            assert_eq!(fills(&tree, field), [pressed], "{theme:?}");
            let mut corners = Vec::new();
            each_shape(&tree, &mut |shape| {
                if let Shape::Rect(shape) = shape
                    && near(shape.rect, field)
                {
                    corners.push(shape.corner_radius);
                }
            });
            let radius = CornerRadius::same(radius::R2_5 as u8);
            assert_eq!(corners, [radius], "{theme:?}");
        }
    }

    #[test]
    fn the_chosen_label_is_cut_on_one_line_and_the_value_keeps_it_whole() {
        let long = "English, as it is written in a land far away";
        for theme in THEMES {
            let mut window = themed_window(theme);
            window.width = 160.0;
            window.labels[1] = long.to_owned();
            let tree = window.pass(Vec::new());
            let texts = painted_texts(&tree, long);
            assert_eq!(texts.len(), 1, "{theme:?}");
            let text = texts[0];
            assert!(text.galley.elided, "{theme:?}: not cut");
            assert_eq!(text.galley.rows.len(), 1, "{theme:?}");
            let colour = text.galley.job.sections[0].format.color;
            assert_eq!(
                colour,
                tokens::palette(theme).fg_neutral.color32(),
                "{theme:?}"
            );
            let right = text.visual_bounding_rect().right();
            let chevron = window.field().right() - space::X4 - 18.0;
            assert!(right <= chevron, "{theme:?}: {right} over {chevron}");
            assert_eq!(combo(&tree).value(), Some(long), "{theme:?}");
        }
    }

    #[test]
    fn the_chevron_is_lucides_chevron_down_at_the_right_of_the_field() {
        for theme in THEMES {
            let mut window = themed_window(theme);
            let tree = window.pass(Vec::new());
            let field = window.field();
            let centre = pos2(field.right() - space::X4 - 9.0, field.center().y);
            let colour = tokens::palette(theme).fg_neutral.color32();
            let painted = icons::is_painted(&tree, Icon::ChevronDown, centre, 18.0, colour);
            assert!(painted, "{theme:?}");
        }
    }

    #[test]
    fn the_tick_is_on_the_chosen_row_only() {
        for theme in THEMES {
            let mut window = themed_window(theme);
            let tree = window.settled();
            let colour = tokens::palette(theme).fg_neutral.color32();
            let frame = list_frame(&tree, theme).rect;
            let ticks = ticks_in(&tree, frame, 2.0, colour);
            assert_eq!(ticks.len(), 1, "{theme:?}: {ticks:?}");
            let chosen = row(&tree, LABELS[1]);
            assert!(chosen.contains_rect(ticks[0]), "{theme:?}: {ticks:?}");
            assert!(
                ticks[0].center().x > chosen.center().x,
                "{theme:?}: not at the right"
            );
        }
    }

    #[test]
    fn the_highlight_is_filled_and_ringed_after_a_key_and_not_after_the_pointer() {
        for theme in THEMES {
            let palette = tokens::palette(theme);
            let (weak, ring) = (
                palette.bg_neutral_weak.color32(),
                palette.stroke_focus_ring.color32(),
            );
            let mut window = themed_window(theme);
            window.settled();
            let tree = window.pass(key(Key::ArrowDown));
            let third = row(&tree, LABELS[2]);
            assert_eq!(fills(&tree, third), [weak], "{theme:?}");
            assert_eq!(rings_in(&tree, third, ring).len(), 1, "{theme:?}");
            let fourth = row(&tree, LABELS[3]);
            let tree = window.pass(vec![Event::PointerMoved(fourth.center())]);
            assert_eq!(fills(&tree, fourth), [weak], "{theme:?}");
            assert!(fills(&tree, third).is_empty(), "{theme:?}");
            let frame = list_frame(&tree, theme).rect;
            assert!(rings_in(&tree, frame, ring).is_empty(), "{theme:?}");
        }
    }

    #[test]
    fn the_list_has_a_one_point_edge_of_the_contrast_stroke() {
        for theme in THEMES {
            let mut window = themed_window(theme);
            let tree = window.settled();
            let frame = list_frame(&tree, theme);
            let edge = tokens::palette(theme).stroke_neutral_contrast.color32();
            assert_eq!(frame.stroke.width, 1.0, "{theme:?}");
            assert_eq!(frame.stroke.color, edge, "{theme:?}");
            let radius = CornerRadius::same(radius::R2_5 as u8);
            assert_eq!(frame.corner_radius, radius, "{theme:?}");
        }
    }

    // The placement.

    /// The list's frame as painted, stroke included.
    fn painted_list(tree: &Tree) -> Rect {
        let theme = egui::Theme::Light;
        Shape::Rect(list_frame(tree, theme).clone()).visual_bounding_rect()
    }

    #[test]
    fn the_list_opens_under_the_control_as_wide_as_it() {
        let mut window = window();
        let tree = window.settled();
        let list = painted_list(&tree);
        let field = window.field();
        assert!(
            (list.top() - field.bottom() - space::X1).abs() < 1.0,
            "{list:?}"
        );
        assert!((list.left() - field.left()).abs() < 1.0, "{list:?}");
        assert!((list.right() - field.right()).abs() < 1.0, "{list:?}");
    }

    #[test]
    fn the_list_opens_above_a_control_low_in_the_window() {
        let mut window = window();
        window.top = window.height - 100.0;
        let tree = window.settled();
        let list = painted_list(&tree);
        let field = window.field();
        assert!(
            (field.top() - list.bottom() - space::X1).abs() < 1.0,
            "{list:?}"
        );
        assert!((list.right() - field.right()).abs() < 1.0, "{list:?}");
    }

    #[test]
    fn the_list_never_leaves_the_window() {
        for top in [60.0, 250.0, 480.0] {
            let mut window = long_window(10);
            window.top = top;
            let tree = window.settled();
            let list = painted_list(&tree);
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(size::WINDOW_WIDTH, window.height));
            assert!(screen.contains_rect(list), "{top}: {list:?}");
        }
    }
}
