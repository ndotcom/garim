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
//!   keyboard focus, because an open list must take the keys. A click on an
//!   entry commits it and closes. A click on a field the clip cuts brings
//!   the field into view and opens the list once it is wholly shown (within
//!   a few passes, or not at all).
//! - Disabled, the control is no Tab stop, its node says so, and it gives
//!   up the focus it held; a focused control that does not act (disabled,
//!   its field clipped, no entries) still keeps the arrows from moving the
//!   focus.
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
//!   node, whose value is the chosen entry's whole label; the open list is
//!   a `ListBox` child of it, its rows `ListBoxOption`s with a selected state, clickable but not focusable,
//!   and the highlighted row is the control's active descendant.
//! - A label is never cut: one that does not fit wraps, and the field or
//!   the row that shows it grows to `ROW_MIN` or its lines with
//!   `space::X3` above and below, whichever is taller; the chevron and the
//!   tick stay centred on that height. The open list still shows at most
//!   [`ROWS_SHOWN`] times `ROW_MIN` of height and scrolls.
//! - A control character in a label is drawn, and described, as a space.
//! - The caller's key, which says what the entries are, is stored in every
//!   pass in which the control is drawn. If the list was open at the end of
//!   the pass before and the key differs, the list closes at the top of the
//!   pass, before any input is acted on: no list is drawn, the pass's keys
//!   are taken and dropped (its arrows move no focus), and nothing is
//!   committed. A change while the list is closed does nothing.
//! - After a close by a change, presses and releases where the list stood
//!   (its rectangle grown by the interaction radius) reach nothing for half
//!   a second of the input's time, counted from that pass; a close by the
//!   user leaves no such guard. The guard is an area that already exists
//!   while the list is open, on the order between the page and the list;
//!   it paints nothing and is no Tab stop. It also takes the wheel over its
//!   rectangle, and covers the field's edge nearest the list by the radius
//!   less the gap between them. It lasts until the first pass after its
//!   time (a repaint is asked for then); a guard whose time has passed is
//!   dropped when the control is next drawn. A caller that stops drawing
//!   the control while its list may be open says so ([`vanished`]): a list
//!   open in the pass before is guarded the same way, its field with it.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use egui::accesskit::Role;
use egui::text::TextWrapping;
use egui::{
    Align, Area, Color32, Context, Event, FontSelection, Frame, Galley, Id, InnerResponse, Key,
    Order, Painter, PointerButton, Popup, PopupCloseBehavior, PopupKind, Pos2, Rect, Response,
    ScrollArea, Sense, Stroke, Ui, UiBuilder, Vec2, WidgetInfo, WidgetText, accesskit, pos2, vec2,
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

/// A row's label and tick inset from its sides, so that they line up with
/// the field's label and chevron across the list's margin and edge.
const ROW_INSET: f32 = space::X4 - space::X1 - EDGE;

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

/// A select-only drop-down `id` filling the available width, one row high
/// or taller when the chosen label wraps, showing `entries[chosen]` and
/// labelled by the node `labelled_by`. Returns the index committed in this
/// pass, if any (it may equal `chosen`). With `enabled` false nothing opens
/// or commits and an open list closes. `entries` empty draws an empty field
/// that never opens. `key` says what the entries are (the caller hashes
/// them in order, with what tells two entries of one label apart): when it
/// differs from the last pass's while the list is open, the list closes
/// and nothing is committed in that pass.
pub(crate) fn select(
    ui: &mut Ui,
    id: Id,
    labelled_by: Id,
    entries: &[Entry<'_>],
    chosen: usize,
    enabled: bool,
    key: u64,
) -> Option<usize> {
    let field = field(ui, id, entries.get(chosen), enabled);
    let response = &field.response;
    let now = ui.input(|input| input.time);
    let mut state = load(ui.ctx(), id, now);
    let before = state.highlight;
    let count = entries.len();
    let mut committed = if closed_by_change(ui, id, (key, now), &mut state) {
        None
    } else {
        take_input(ui, response, (count, chosen, enabled), &mut state)
    };
    let open = Popup::is_id_open(ui.ctx(), list_id(id));
    let opening = open && !state.was_open;
    if opening {
        state.highlight = chosen.min(count.saturating_sub(1));
        ui.ctx().request_repaint();
    }
    let mut pass = ListPass::default();
    if open {
        // Scrolled to the highlight only when it opens or a key moves it, so
        // the wheel can scroll away from it.
        let reveal = opening || state.highlight != before;
        pass = list(ui, response, entries, chosen, &mut state, reveal);
        committed = committed.or(pass.picked);
    }
    let radius = ui.style().interaction.interact_radius;
    state.list_rect = pass.rect.map(|list| list.expand(radius));
    guard(ui.ctx(), id, &state, now);
    finish(
        ui,
        field,
        (labelled_by, entries, chosen, enabled),
        &pass,
        state,
    );
    committed
}

/// The field placed for one pass: its response, the chosen label laid out,
/// and whether the control had the focus at the end of the pass before.
struct Field {
    response: Response,
    text: Option<Arc<Galley>>,
    had_focus: bool,
}

/// Lays out `shown`'s label, places the field (taller when the label wraps)
/// and makes it the widget `id`: clickable when `enabled`, otherwise
/// sensing hover only, so that a disabled control is no Tab stop.
fn field(ui: &mut Ui, id: Id, shown: Option<&Entry<'_>>, enabled: bool) -> Field {
    let width = ui.available_width();
    let text_width = width - 2.0 * space::X4 - MARK - space::X2;
    let text = shown.map(|entry| wrapped(ui, entry.label, text_width));
    let size = vec2(width, height_for(text.as_ref()));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let had_focus = ui.ctx().memory(|memory| memory.had_focus_last_frame(id));
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    Field {
        response: ui.interact(rect, id, sense),
        text,
        had_focus,
    }
}

/// The end of a pass: the field painted with its keyboard ring, brought
/// into view when the focus came to it by the keyboard, the control's node
/// described, and `state` stored.
fn finish(
    ui: &Ui,
    field: Field,
    (labelled_by, entries, chosen, enabled): (Id, &[Entry<'_>], usize, bool),
    pass: &ListPass,
    mut state: State,
) {
    let (id, rect, had_focus) = (field.response.id, field.response.rect, field.had_focus);
    // A press or release in the field or in the list clears the keyboard
    // ring, as the web's `:focus-visible` does.
    let pointer_inside = pointer_acted_in(ui, rect) || pass.pointer;
    let ring = keyboard_mark(ui, id, had_focus, pointer_inside, false);
    paint_field(ui, &field.response, field.text, ring);
    let focused = ui.ctx().memory(|memory| memory.has_focus(id));
    if focused && !had_focus && !pointer_inside {
        bring_into_view(ui, rect);
    }
    state.was_open = Popup::is_id_open(ui.ctx(), list_id(id));
    state.pass = ui.ctx().cumulative_pass_nr();
    // Grown as the list's rectangle is, for the guard of `vanished`.
    state.field_rect = Some(rect.expand(ui.style().interaction.interact_radius));
    let shown = (enabled, state.was_open && pass.described);
    describe(ui, (id, labelled_by, rect), entries, chosen, &state, shown);
    ui.data_mut(|data| data.insert_temp(state_id(id), state));
}

/// Stores `key` and, when the list was open at the end of the pass before
/// and `key` differs from the one stored then, closes the list, takes this
/// pass's keys without acting on them (so that its arrows still move no
/// focus) and guards where the list stood until [`GUARD`] after `now`.
/// Returns whether it closed the list: the caller then reads no other input
/// and draws no list in this pass, because after a change the highlight and
/// a row's position can mean another entry.
fn closed_by_change(ui: &Ui, id: Id, (key, now): (u64, f64), state: &mut State) -> bool {
    let stored = std::mem::replace(&mut state.key, key);
    let changed = state.was_open && is_open(ui.ctx(), id) && stored != key;
    if changed {
        Popup::close_id(ui.ctx(), list_id(id));
        keys(ui, true, false);
        state.guard = state.list_rect.map(|rect| (rect, now + GUARD));
    }
    changed
}

/// How long, in seconds of the input's time, a press where a list closed by
/// a change stood reaches nothing. The list vanished by the system's doing,
/// so a press aimed at a row would land on what stood under it. Chromium's
/// protector ignores input for the system's double-click interval after a
/// view is shown or moved (`ui/views/input_event_activation_protector.cc`);
/// egui exposes no such interval, so half a second is fixed here, the size
/// Firefox's notification delay also uses.
const GUARD: f64 = 0.5;

/// The area over the list's rectangle, grown by the interaction radius:
/// shown, taking nothing, while the list is open, so that egui already
/// knows it (an area is never hit in the pass it first appears in); and
/// taking presses and releases, with nothing under it reached, while
/// [`State::guard`] runs, with a repaint asked for at its end. After a
/// close by a change it covers the list's rectangle; after [`vanished`],
/// the rectangle that holds the list's and the field's, each grown by the
/// radius. It paints nothing, allocates nothing, is no Tab stop, and lies
/// on the order above the page and under the open list.
fn guard(ctx: &Context, id: Id, state: &State, now: f64) {
    let (rect, guarding) = match (state.guard, state.list_rect) {
        (Some((rect, until)), _) => {
            let left = Duration::from_secs_f64((until - now).max(0.0));
            ctx.request_repaint_after(left);
            (rect, true)
        }
        (None, Some(rect)) => (rect, false),
        (None, None) => return,
    };
    Area::new(guard_id(id))
        .order(Order::Middle)
        .fixed_pos(rect.min)
        .constrain(false)
        .interactable(guarding)
        .show(ctx, |ui| ui.set_min_size(rect.size()));
}

/// This pass's keys and clicks. While the control has the focus its plain
/// arrows are consumed in every pass, acting or not, so egui never moves
/// the focus spatially from it. Only an enabled control with entries, its
/// field wholly inside the visible clip, in a focused window, acts on them
/// ([`act`]); otherwise its list closes. A disabled control gives up the
/// focus. Returns the committed index, if any.
fn take_input(
    ui: &Ui,
    response: &Response,
    (count, chosen, enabled): (usize, usize, bool),
    state: &mut State,
) -> Option<usize> {
    let (ctx, id) = (ui.ctx(), response.id);
    let may_act = enabled && count > 0 && ui.input(|input| input.focused);
    let acting = may_act && ui.clip_rect().contains_rect(response.rect);
    let focused = ctx.memory(|memory| memory.has_focus(id));
    let open = acting && Popup::is_id_open(ctx, list_id(id));
    let keys = keys(ui, focused || open, open);
    if !enabled && focused {
        ctx.memory_mut(|memory| memory.surrender_focus(id));
    }
    if !acting {
        Popup::close_id(ctx, list_id(id));
        state.pending = if may_act {
            reveal(ui, response, state.pending)
        } else {
            0
        };
        return None;
    }
    act(ui, response, &keys, state, (chosen, count))
}

/// On a field the clip cuts: a pointer click or an accessibility Click
/// brings the field into view (as a control that takes the keyboard focus
/// is) and gives the control the focus; the list then opens once the field
/// is wholly shown ([`State::pending`]). Returns the passes still pending.
fn reveal(ui: &Ui, response: &Response, pending: u8) -> u8 {
    let clicked = response.clicked_by(PointerButton::Primary)
        || ui.input(|input| {
            input.has_accesskit_action_request(response.id, accesskit::Action::Click)
        });
    if !clicked {
        return pending.saturating_sub(1);
    }
    bring_into_view(ui, response.rect);
    let id = response.id;
    ui.ctx().memory_mut(|memory| memory.request_focus(id));
    PENDING_PASSES
}

/// What the open list did in one pass.
#[derive(Default)]
struct ListPass {
    /// The entry a click on a row committed.
    picked: Option<usize>,
    /// The highlighted row's node exists in this pass: not so in the popup's
    /// first, invisible sizing pass, for which egui makes no nodes.
    described: bool,
    /// The pointer was pressed or released inside the list.
    pointer: bool,
    /// The list's rectangle, its frame included.
    rect: Option<Rect>,
}

/// Tells the control `id` that it is not drawn in this pass, for a caller
/// that can stop drawing it while its list is open (the group it stands in
/// is no longer shown). If the list was open at the end of the pass before,
/// egui drops it and what stood under it moves, so the place where it
/// stood is guarded as after a close by a change ([`GUARD`]); a guard that
/// runs is shown until its time. Does nothing else; never fails.
pub(crate) fn vanished(ctx: &Context, id: Id) {
    let now = ctx.input(|input| input.time);
    let mut state = load(ctx, id, now);
    let pass = ctx.cumulative_pass_nr();
    if state.was_open && state.pass + 1 == pass {
        // The field goes with its list, and what stood under it moves too.
        let stood = |list: Rect| state.field_rect.map_or(list, |field| list.union(field));
        state.guard = state.list_rect.map(|list| (stood(list), now + GUARD));
    }
    state.was_open = false;
    state.list_rect = None;
    state.pass = pass;
    guard(ctx, id, &state, now);
    ctx.data_mut(|data| data.insert_temp(state_id(id), state));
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
    /// A click came on the field while the clip cut it: the field was
    /// brought into view, and the list opens in the first pass that shows
    /// it whole, within this many more passes.
    pending: u8,
    /// The caller's key of the last pass in which the control was drawn.
    key: u64,
    /// The open list's rectangle in the last pass, grown by the interaction
    /// radius; `None` when no list was drawn.
    list_rect: Option<Rect>,
    /// Where a list closed by a change stood, and the input time until
    /// which presses there reach nothing.
    guard: Option<(Rect, f64)>,
    /// The field's rectangle in the last pass that drew it, grown by the
    /// interaction radius.
    field_rect: Option<Rect>,
    /// egui's number of the last pass that drew the control or was told
    /// it was not drawn: [`vanished`] guards only a list open in the pass
    /// right before.
    pass: u64,
}

/// The passes after a click on a cut field in which the list may still
/// open: the scroll lands in the next pass, and one more covers a scroll
/// area drawn after the control.
const PENDING_PASSES: u8 = 3;

fn state_id(id: Id) -> Id {
    id.with("garim-select-state")
}

/// The control's state, a guard whose time has passed by `now` dropped, so
/// that it never returns when the control is drawn again later.
fn load(ctx: &Context, id: Id, now: f64) -> State {
    let mut state: State = ctx.data(|data| data.get_temp(state_id(id)).unwrap_or_default());
    if state.guard.is_some_and(|(_, until)| until <= now) {
        state.guard = None;
    }
    state
}

/// The id of `id`'s popup, the one place both [`select`] and [`is_open`]
/// derive it.
fn list_id(id: Id) -> Id {
    id.with("garim-select-list")
}

/// The id of the area that guards where `id`'s list stood.
fn guard_id(id: Id) -> Id {
    id.with("garim-select-guard")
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
    keys: &Keys,
    state: &mut State,
    (chosen, count): (usize, usize),
) -> Option<usize> {
    let (ctx, id) = (ui.ctx(), response.id);
    let list = list_id(id);
    let open = Popup::is_id_open(ctx, list);
    let focused = ctx.memory(|memory| memory.has_focus(id));
    let toggled = response.clicked_by(PointerButton::Primary)
        || ui.input(|input| input.has_accesskit_action_request(id, accesskit::Action::Click));
    // A click on the field while the clip cut it, now wholly shown.
    let revealed = std::mem::take(&mut state.pending) > 0;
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
        } else if let Some(to) = walk(state.highlight, count, keys) {
            state.highlight = to;
            state.by_key = true;
        }
    } else if toggled || revealed || (focused && (keys.activate || keys.forward + keys.back > 0)) {
        Popup::open_id(ctx, list);
        focus();
        state.highlight = chosen;
        state.by_key = !(toggled || revealed);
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
/// a click or the moving pointer did to them. A click on a row commits it,
/// closes the list and gives the control the focus.
fn list(
    ui: &Ui,
    response: &Response,
    entries: &[Entry<'_>],
    chosen: usize,
    state: &mut State,
    reveal: bool,
) -> ListPass {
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
    let Some(shown) = shown else {
        return ListPass::default();
    };
    let focus = || ctx.memory_mut(|memory| memory.request_focus(id));
    let pointer = pointer_acted_in(ui, shown.response.rect);
    if pointer {
        // egui gives the focus away on a press elsewhere than the control;
        // an open list must keep taking the keys.
        focus();
    }
    let picked = shown.inner;
    if picked.is_some() {
        Popup::close_id(ctx, list_id(id));
        focus();
    }
    let described = ctx.has_accesskit_node(row_id(id, state.highlight));
    ListPass {
        picked,
        described,
        pointer,
        rect: Some(shown.response.rect),
    }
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
        .auto_shrink([false, true])
        // egui would ease a scroll to the highlight over the next passes;
        // unanimated, the pass after a key shows the highlighted row.
        .animated(false);
    let out = scroll.show(ui, |ui| {
        let builder = UiBuilder::new()
            .accessibility_parent(id)
            .accessibility_role(Role::ListBox);
        ui.scope_builder(builder, |ui| {
            list_box(ui, id, entries, chosen, state, reveal)
        })
        .inner
    });
    out.inner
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
    let width = ui.available_width() - 2.0 * ROW_INSET - MARK - space::X2;
    for (index, entry) in entries.iter().enumerate() {
        let text = wrapped(ui, entry.label, width);
        let (rect, row) = row(ui, id, index, height_for(Some(&text)));
        if row.clicked() {
            clicked = Some(index);
        }
        if moved && row.hovered() {
            state.highlight = index;
            state.by_key = false;
        }
        describe_row(ui, &row, entry, index == chosen);
        placed.push((rect, text));
    }
    if let Some((rect, _)) = placed.get(state.highlight)
        && reveal
    {
        bring_into_view(ui, *rect);
    }
    paint_rows(ui.painter(), placed, chosen, state);
    // A `Ui`'s node has no bounds of its own: give the list the part of it
    // that the scroll area shows.
    let shown = ui.clip_rect().intersect(ui.min_rect());
    let list = ui.unique_id();
    ui.ctx()
        .accesskit_node_builder(list, |node| node.set_bounds(bounds(shown)));
    clicked
}

/// Each placed row painted with its label: the highlight filled, ringed
/// when it last moved by a key, and the chosen entry ticked.
fn paint_rows(painter: &Painter, placed: Vec<(Rect, Arc<Galley>)>, chosen: usize, state: &State) {
    for (index, (rect, text)) in placed.into_iter().enumerate() {
        let look = RowLook {
            highlighted: index == state.highlight,
            ring: index == state.highlight && state.by_key,
            chosen: index == chosen,
        };
        paint_row(painter, rect, text, look);
    }
}

/// One row of the list, `height` high and as wide as the list: its rect
/// and its response, clickable and not focusable.
fn row(ui: &mut Ui, id: Id, index: usize, height: f32) -> (Rect, Response) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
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
/// hovered or held), the chosen label laid out by [`wrapped`], the chevron
/// at the right, centred on the field's height, and the focus ring while
/// the focus came from the keyboard.
fn paint_field(ui: &Ui, response: &Response, text: Option<Arc<Galley>>, ring: bool) {
    let palette = tokens::palette(ui.ctx().theme());
    let (rect, painter) = (response.rect, ui.painter());
    let fill = if response.hovered() || response.is_pointer_button_down_on() {
        palette.bg_neutral_weak_pressed
    } else {
        palette.bg_neutral_weak
    };
    painter.rect_filled(rect, radius::R2_5, fill.color32());
    let colour = palette.fg_neutral.color32();
    if let Some(text) = text {
        paint_text(
            painter,
            text,
            pos2(rect.left() + space::X4, rect.center().y),
        );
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
/// inside it when asked; the label laid out by [`wrapped`]; the tick at the
/// right of the chosen entry, centred on the row's height. The label and
/// the tick line up with the field's label and chevron above.
fn paint_row(painter: &Painter, rect: Rect, text: Arc<Galley>, look: RowLook) {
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
    paint_text(
        painter,
        text,
        pos2(rect.left() + ROW_INSET, rect.center().y),
    );
    if look.chosen {
        let centre = pos2(rect.right() - ROW_INSET - MARK / 2.0, rect.center().y);
        tick(painter, centre, TICK, palette.fg_neutral.color32());
    }
}

/// `text` in `t5-regular` `fg-neutral`, wrapped at `width`: a label that
/// does not fit takes more lines and is never cut, because its end can be
/// what tells two entries apart.
fn wrapped(ui: &Ui, text: &str, width: f32) -> Arc<Galley> {
    let colour = tokens::palette(ui.ctx().theme()).fg_neutral.color32();
    let text = spaced(text);
    let rich = WidgetText::from(fonts::rich(text, &tokens::T5_REGULAR).color(colour));
    let style = ui.ctx().global_style();
    let job = rich.into_layout_job(&style, FontSelection::Default, Align::Min);
    let mut job = Arc::unwrap_or_clone(job);
    job.wrap = TextWrapping::wrap_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// `label` with every control character as a space. A label can be a
/// device's name, which nothing checks: a line break in it would wrap
/// without bound, and a tab or a bell has no glyph. What is drawn and what
/// is read aloud are the same text.
fn spaced(label: &str) -> Cow<'_, str> {
    if label.chars().any(char::is_control) {
        let each = |c: char| if c.is_control() { ' ' } else { c };
        Cow::Owned(label.chars().map(each).collect())
    } else {
        Cow::Borrowed(label)
    }
}

/// The height of a field or a row showing `text`: `ROW_MIN`, or the text
/// with `space::X3` above and below it when that is taller.
fn height_for(text: Option<&Arc<Galley>>) -> f32 {
    let lines = text.map_or(0.0, |text| text.size().y);
    size::ROW_MIN.max(2.0 * space::X3 + lines)
}

/// `text` with its left edge at `at.x`, centred on `at.y`. In a field or a
/// row of [`height_for`] that puts a wrapped label `space::X3` from the
/// top, and a one-line label where a `ROW_MIN` row centres it.
fn paint_text(painter: &Painter, text: Arc<Galley>, at: Pos2) {
    let pos = at - vec2(0.0, text.size().y / 2.0);
    painter.galley(pos, text, Color32::PLACEHOLDER);
}

/// A row's node: a `ListBoxOption` named by its label, selected when it is
/// the chosen entry (not toggled), with its language when it has one.
fn describe_row(ui: &Ui, row: &Response, entry: &Entry<'_>, chosen: bool) {
    let label = spaced(entry.label);
    row.widget_info(|| WidgetInfo::labeled(Role::ListBoxOption, true, &*label));
    ui.ctx().accesskit_node_builder(row.id, |node| {
        node.set_selected(chosen);
        if let Some(language) = entry.language {
            node.set_language(language);
        }
    });
}

/// The control's node: a `ComboBox` at `rect` labelled by `labelled_by`,
/// whose value is the chosen entry's whole label (and its language),
/// disabled unless `enabled`. Only while the open list's rows are
/// `described` in this pass is it expanded with the highlighted row as its
/// active descendant, so it never names a node the tree does not hold.
fn describe(
    ui: &Ui,
    (id, labelled_by, rect): (Id, Id, Rect),
    entries: &[Entry<'_>],
    chosen: usize,
    state: &State,
    (enabled, described): (bool, bool),
) {
    let shown = entries.get(chosen);
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_role(Role::ComboBox);
        // A disabled control senses no click, so egui gives its node no
        // bounds of its own.
        node.set_bounds(bounds(rect));
        node.clear_label();
        node.push_labelled_by(labelled_by.accesskit_id());
        if !enabled {
            node.set_disabled();
        }
        if let Some(entry) = shown {
            node.set_value(spaced(entry.label));
            if let Some(language) = entry.language {
                node.set_language(language);
            }
        }
        node.set_expanded(described);
        if described {
            node.set_active_descendant(row_id(id, state.highlight).accesskit_id());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::icons::{self, Icon};
    use crate::window::test_support::{
        Tree, bounds, click, each_shape, key, painted_texts, themed,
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
        /// While not drawn, the caller says so ([`vanished`]).
        vanish: bool,
        top: f32,
        width: f32,
        clip: Option<Rect>,
        height: f32,
        focused: bool,
        /// The control stands on a scrolled page instead of at `field()`.
        page: bool,
        /// What the entries are beside their labels: the key hashes both,
        /// as a caller's key hashes its devices and their labels.
        devices: u64,
        returned: Vec<usize>,
        /// The input time of the next pass; `None` lets egui advance it by
        /// a sixtieth of a second a pass.
        time: Option<f64>,
        /// A button on the page at this rect, drawn before the control.
        under: Option<Rect>,
        /// The clicks that button took.
        under_clicks: usize,
        /// The repaint delay the last pass asked for.
        repaint: Duration,
    }

    fn window() -> Window {
        Window {
            ctx: themed(),
            labels: LABELS.iter().map(|label| (*label).to_owned()).collect(),
            chosen: 1,
            enabled: true,
            drawn: true,
            vanish: false,
            top: 100.0,
            width: 300.0,
            clip: None,
            height: tokens::WINDOW_HEIGHT,
            focused: true,
            page: false,
            devices: 0,
            returned: Vec::new(),
            time: None,
            under: None,
            under_clicks: 0,
            repaint: Duration::MAX,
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
            if let Some(under) = self.under
                && ui.put(under, egui::Button::new("Under")).clicked()
            {
                self.under_clicks += 1;
            }
            if self.drawn && self.page {
                // A page taller than the window, scrolled by the wheel, with
                // the control `top` points down it.
                let page = egui::ScrollArea::vertical().id_salt("test-page");
                page.show(ui, |ui| {
                    ui.add_space(self.top);
                    let size = vec2(self.width, size::ROW_MIN);
                    ui.allocate_ui(size, |ui| self.control(ui));
                    ui.add_space(2000.0);
                });
            } else if self.drawn {
                let mut child = ui.new_child(UiBuilder::new().max_rect(self.field()));
                if let Some(clip) = self.clip {
                    child.set_clip_rect(clip);
                }
                self.control(&mut child);
            } else if self.vanish {
                vanished(ui.ctx(), control());
            }
            let after = Rect::from_min_size(pos2(LEFT, self.height - 40.0), vec2(100.0, 30.0));
            ui.put(after, egui::Button::new("After"));
        }

        fn control(&mut self, ui: &mut Ui) {
            let entries: Vec<Entry<'_>> = self
                .labels
                .iter()
                .enumerate()
                .map(|(index, label)| Entry {
                    label,
                    language: LANGUAGES.get(index).copied().flatten(),
                })
                .collect();
            let (chosen, enabled) = (self.chosen, self.enabled);
            let mut key = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(&(&self.labels, self.devices), &mut key);
            let key = std::hash::Hasher::finish(&key);
            let picked = select(ui, control(), label(), &entries, chosen, enabled, key);
            if let Some(index) = picked {
                self.returned.push(index);
                self.chosen = index;
            }
        }

        /// One pass, as `test_support::frame_high` runs it, at `self.time`
        /// when it is set; the pass's repaint delay is kept in `repaint`.
        fn pass(&mut self, events: Vec<Event>) -> Tree {
            let ctx = self.ctx.clone();
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(size::WINDOW_WIDTH, self.height));
            let input = egui::RawInput {
                screen_rect: Some(screen),
                events,
                focused: self.focused,
                time: self.time,
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| self.draw(ui));
            output.textures_delta.clear();
            let root = output.viewport_output.get(&egui::ViewportId::ROOT);
            self.repaint = root.map_or(Duration::MAX, |root| root.repaint_delay);
            let update = output.platform_output.accesskit_update.take();
            let (pairs, focus) = update.map_or((Vec::new(), None), |update| {
                (update.nodes, Some(update.focus))
            });
            let focus = pairs
                .iter()
                .find(|(id, _)| Some(*id) == focus)
                .map(|(_, node)| node.clone());
            let (ids, nodes) = pairs.into_iter().unzip();
            Tree {
                nodes,
                ids,
                uploads: Vec::new(),
                focus,
                shapes: output.shapes,
                commands: output.platform_output.commands,
            }
        }

        /// [`Window::pass`] at the input time `time`.
        fn pass_at(&mut self, time: f64, events: Vec<Event>) -> Tree {
            self.time = Some(time);
            self.pass(events)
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
    }

    fn combo_bounds(tree: &Tree) -> Rect {
        bounds(combo(tree))
    }

    fn list_bounds(tree: &Tree) -> Rect {
        tree.of_role(Role::ListBox).map(bounds).expect("no list")
    }

    /// The control on a page that can scroll, its ten-entry list open.
    fn opened_on_a_page() -> (Window, Tree) {
        let mut window = long_window(10);
        window.page = true;
        let tree = window.opened();
        (window, tree)
    }

    #[test]
    fn the_wheel_over_the_list_scrolls_the_list_and_not_the_page() {
        let (mut window, tree) = opened_on_a_page();
        let (field, list) = (combo_bounds(&tree), list_bounds(&tree));
        let first = row(&tree, "Entry 0");
        window.pass(wheel(first.center(), -200.0));
        let tree = window.pass(Vec::new());
        assert!(window.open());
        assert!(near(combo_bounds(&tree), field), "the page scrolled");
        assert!(near(list_bounds(&tree), list), "the list moved");
        let moved = row(&tree, "Entry 0");
        // egui eases a wheel's scroll over several passes; any move counts.
        assert!(moved.top() < first.top() - 1.0, "{moved:?} {first:?}");
    }

    /// The wheel over the page beside the open list scrolls the page; the
    /// list moves with its field while the field is wholly shown, and
    /// closes, committing nothing, once the field leaves the page's clip.
    #[test]
    fn the_wheel_over_the_page_scrolls_it_and_the_list_follows_or_closes() {
        let (mut window, tree) = opened_on_a_page();
        let field = combo_bounds(&tree);
        let below = list_bounds(&tree).top() - field.bottom();
        // Under the list, over the page (which is as wide as its column).
        let beside = pos2(250.0, window.height - 70.0);
        assert!(beside.y > list_bounds(&tree).bottom() + 20.0);
        window.pass(wheel(beside, -40.0));
        let mut tree = window.pass(Vec::new());
        for _ in 0..20 {
            tree = window.pass(Vec::new());
        }
        let moved = combo_bounds(&tree);
        assert!(moved.top() < field.top() - 1.0, "{moved:?} {field:?}");
        assert!(moved.top() >= 0.0, "{moved:?}");
        assert!(window.open(), "closed while the field is shown");
        let list = list_bounds(&tree);
        let gap = list.top() - moved.bottom();
        assert!((gap - below).abs() < 1.0, "{list:?} {moved:?}");
        window.pass(wheel(beside, -400.0));
        for _ in 0..20 {
            window.pass(Vec::new());
        }
        assert!(!window.open(), "open with its field out of sight");
        assert!(window.returned.is_empty());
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

    /// A click on the visible part of a field the page's clip cuts brings
    /// the field wholly into view and opens the list within three passes,
    /// committing nothing.
    #[test]
    fn a_click_on_a_partly_hidden_field_brings_it_into_view_and_opens_the_list() {
        let mut window = window();
        window.page = true;
        let field = combo_bounds(&window.pass(Vec::new()));
        // Half the field below the window's bottom.
        window.top += window.height - size::ROW_MIN / 2.0 - field.top();
        let field = combo_bounds(&window.pass(Vec::new()));
        assert!(field.bottom() > window.height, "{field:?}");
        assert!(field.top() < window.height - 10.0, "{field:?}");
        // Right of the button at the window's bottom, inside the field.
        window.click(pos2(field.left() + 200.0, field.top() + 8.0));
        let mut shown = false;
        for _ in 0..3 {
            let tree = window.pass(Vec::new());
            let now = combo_bounds(&tree);
            shown = window.open() && now.bottom() <= window.height;
            if shown {
                break;
            }
        }
        assert!(shown, "the field is not in view with its list open");
        assert!(window.has_focus());
        assert!(window.returned.is_empty());
    }

    // Entries that change.

    /// The list's frames painted in this pass, by their floating fill.
    fn floating_frames(tree: &Tree) -> usize {
        let floating = tokens::palette(egui::Theme::Light)
            .bg_layer_floating
            .color32();
        let mut count = 0;
        each_shape(tree, &mut |shape| {
            if let Shape::Rect(shape) = shape
                && shape.fill == floating
            {
                count += 1;
            }
        });
        count
    }

    /// The pass's tree has no list: no `ListBox` node and no frame painted.
    fn no_list_drawn(tree: &Tree) -> bool {
        tree.of_role(Role::ListBox).is_none() && floating_frames(tree) == 0
    }

    #[test]
    fn entries_that_change_while_open_close_the_list() {
        let changes: [fn(&mut Vec<String>); 3] = [
            |labels| labels.push("Deutsch".to_owned()),
            |labels| {
                labels.pop();
            },
            |labels| labels.swap(1, 2),
        ];
        for (at, change) in changes.into_iter().enumerate() {
            let mut window = window();
            window.opened();
            change(&mut window.labels);
            let tree = window.pass(Vec::new());
            assert!(!window.open(), "change {at}: still open");
            assert!(no_list_drawn(&tree), "change {at}: a list is drawn");
            window.pass(Vec::new());
            assert!(!window.open(), "change {at}: open again");
            assert!(window.returned.is_empty(), "change {at}");
        }
    }

    #[test]
    fn the_same_labels_under_another_key_close_the_list() {
        let mut window = window();
        window.opened();
        window.devices = 1;
        let tree = window.pass(Vec::new());
        assert!(!window.open());
        assert!(no_list_drawn(&tree));
        assert!(window.returned.is_empty());
    }

    #[test]
    fn unchanged_entries_keep_an_open_list_open() {
        let mut window = window();
        window.opened();
        for _ in 0..3 {
            window.pass(Vec::new());
            assert!(window.open());
        }
    }

    /// Entries A, B, C with the highlight on B.
    fn abc_opened() -> (Window, Tree) {
        let mut window = window();
        window.labels = ["A", "B", "C"].map(str::to_owned).to_vec();
        window.chosen = 1;
        let tree = window.opened();
        assert_eq!(highlighted(&tree).as_deref(), Some("B"));
        (window, tree)
    }

    fn reorder(window: &mut Window) {
        window.labels = ["A", "C", "B"].map(str::to_owned).to_vec();
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn entries_that_change_in_the_pass_of_an_enter_or_a_row_click_commit_nothing() {
        for pressed in [Key::Enter, Key::Space] {
            let (mut window, _) = abc_opened();
            reorder(&mut window);
            let tree = window.pass(key(pressed));
            assert!(window.returned.is_empty(), "{pressed:?}");
            assert!(!window.open(), "{pressed:?}");
            assert!(no_list_drawn(&tree), "{pressed:?}");
            window.pass(Vec::new());
            assert!(!window.open(), "{pressed:?}: opened");
        }
        let (mut window, tree) = abc_opened();
        let at = row(&tree, "B").center();
        window.pass(vec![Event::PointerMoved(at)]);
        window.pass(vec![button(at, true)]);
        reorder(&mut window);
        let tree = window.pass(vec![button(at, false)]);
        assert!(window.returned.is_empty());
        assert!(!window.open());
        assert!(no_list_drawn(&tree));
        window.pass(Vec::new());
        assert!(window.returned.is_empty());
        assert!(!window.open());
    }

    #[test]
    fn an_arrow_in_the_pass_the_key_changes_keeps_the_focus() {
        for pressed in [
            Key::ArrowDown,
            Key::ArrowUp,
            Key::ArrowLeft,
            Key::ArrowRight,
        ] {
            let mut window = window();
            window.opened();
            window.devices += 1;
            window.pass(key(pressed));
            assert!(!window.open(), "{pressed:?}: open");
            window.pass(Vec::new());
            assert_eq!(focused_widget(&window), Some("control"), "{pressed:?}");
            assert!(!window.open(), "{pressed:?}: opened");
        }
    }

    #[test]
    fn entries_changed_while_closed_then_opened_stay_open() {
        let mut window = window();
        window.focus();
        window.labels.pop();
        window.pass(Vec::new());
        window.pass(key(Key::ArrowDown));
        for _ in 0..3 {
            window.pass(Vec::new());
            assert!(window.open());
        }
    }

    #[test]
    fn down_in_the_pass_the_entries_change_opens_the_list() {
        let mut window = window();
        window.focus();
        window.labels.pop();
        window.pass(key(Key::ArrowDown));
        window.pass(Vec::new());
        assert!(window.open());
    }

    // The guard where a list closed by a change stood.

    /// A time well past the passes run without one, so the guard's tests
    /// read every instant they act at.
    const T: f64 = 10.0;

    /// The list opened by keys and settled, a button on the page under it
    /// at the rect `under` makes of the painted list, and one pass at `T`
    /// that draws the button. The painted list's rect.
    fn with_a_button_under_the_list(under: fn(Rect) -> Rect) -> (Window, Rect) {
        let mut window = window();
        let tree = window.settled();
        let list = painted_list(&tree);
        window.under = Some(under(list));
        window.pass_at(T, Vec::new());
        assert!(window.open());
        (window, list)
    }

    /// A button over the middle of the list.
    fn under_the_middle(list: Rect) -> Rect {
        Rect::from_center_size(list.center(), vec2(120.0, 30.0))
    }

    /// The pointer moves to `at`, presses and releases, in three passes 20
    /// milliseconds apart from `time`.
    fn click_at(window: &mut Window, at: Pos2, time: f64) {
        window.pass_at(time, vec![Event::PointerMoved(at)]);
        window.pass_at(time + 0.02, vec![button(at, true)]);
        window.pass_at(time + 0.04, vec![button(at, false)]);
    }

    /// The key changes at `T + 0.02`, in a pass of its own.
    fn change(window: &mut Window) {
        window.devices += 1;
        window.pass_at(T + 0.02, Vec::new());
        assert!(!window.open(), "the change left the list open");
    }

    #[test]
    fn a_press_right_after_the_list_vanished_reaches_nothing_under_it() {
        // The change in the pass right before the press.
        let (mut window, list) = with_a_button_under_the_list(under_the_middle);
        let at = list.center();
        window.pass_at(T + 0.01, vec![Event::PointerMoved(at)]);
        change(&mut window);
        window.pass_at(T + 0.04, vec![button(at, true)]);
        window.pass_at(T + 0.06, vec![button(at, false)]);
        window.pass_at(T + 0.08, Vec::new());
        assert_eq!(window.under_clicks, 0, "change before the press");
        assert!(window.returned.is_empty());
        // The change in the move pass of a three-pass click.
        let (mut window, list) = with_a_button_under_the_list(under_the_middle);
        window.devices += 1;
        click_at(&mut window, list.center(), T + 0.02);
        window.pass_at(T + 0.08, Vec::new());
        assert_eq!(window.under_clicks, 0, "change in the move pass");
        assert!(window.returned.is_empty());
    }

    #[test]
    fn a_select_no_longer_drawn_guards_where_its_open_list_stood() {
        let (mut window, list) = with_a_button_under_the_list(under_the_middle);
        window.drawn = false;
        window.vanish = true;
        window.pass_at(T + 0.02, Vec::new());
        click_at(&mut window, list.center(), T + 0.04);
        assert_eq!(window.under_clicks, 0, "taken within the guard's time");
        click_at(&mut window, list.center(), T + 0.6);
        assert_eq!(window.under_clicks, 1, "not taken after the guard's time");
    }

    /// The list open and settled, a button on the page at the rect `under`
    /// makes of the field, and one pass at `T` that draws the button. The
    /// field's rect.
    fn with_a_button_by_the_field(under: fn(Rect) -> Rect) -> (Window, Rect) {
        let mut window = window();
        window.settled();
        let field = window.field();
        window.under = Some(under(field));
        window.pass_at(T, Vec::new());
        assert!(window.open());
        (window, field)
    }

    /// The control stops being drawn (`vanished`), and a press comes in
    /// the very next pass at `at`.
    fn vanish_and_press(window: &mut Window, at: Pos2) {
        window.drawn = false;
        window.vanish = true;
        window.pass_at(T + 0.02, Vec::new());
        window.pass_at(T + 0.04, vec![Event::PointerMoved(at), button(at, true)]);
        window.pass_at(T + 0.06, vec![button(at, false)]);
    }

    /// Where the field stood is guarded as where the list stood: a button
    /// that stands there once the control is gone takes no press.
    #[test]
    fn a_vanished_select_guards_where_its_field_stood() {
        let (mut window, field) = with_a_button_by_the_field(|field| field.shrink(4.0));
        vanish_and_press(&mut window, field.center());
        assert_eq!(window.under_clicks, 0);
    }

    /// The field's rectangle is grown by the interaction radius, as the
    /// list's is: a press 2 points inside that margin, above the field,
    /// where nothing of the list reaches, takes nothing under it.
    #[test]
    fn a_vanished_select_guards_the_margin_above_its_field() {
        let above = |field: Rect| {
            Rect::from_min_max(
                pos2(field.left() + 20.0, field.top() - 14.0),
                pos2(field.left() + 200.0, field.top() - 1.0),
            )
        };
        let (mut window, field) = with_a_button_by_the_field(above);
        let radius = window.ctx.global_style().interaction.interact_radius;
        assert!(radius > 2.0, "{radius}");
        let at = pos2(field.left() + 100.0, field.top() - radius + 2.0);
        vanish_and_press(&mut window, at);
        assert_eq!(window.under_clicks, 0);
    }

    /// The guard reaches its whole rectangle in the first pass after the
    /// call, down to the old list's bottom edge: the area's own widget
    /// keeps the list's size for that pass, and its content, sized to the
    /// whole guard in the pass, covers the rest. The field's part of it is
    /// proven by `a_vanished_select_guards_where_its_field_stood` here and
    /// by the settings tests where a face-lost row moves under it.
    #[test]
    fn a_vanished_select_guards_down_to_its_old_lists_bottom() {
        let near_the_bottom = |list: Rect| {
            Rect::from_min_max(
                pos2(list.left() + 20.0, list.bottom() - 20.0),
                pos2(list.left() + 200.0, list.bottom() - 2.0),
            )
        };
        let (mut window, list) = with_a_button_under_the_list(near_the_bottom);
        window.drawn = false;
        window.vanish = true;
        window.pass_at(T + 0.02, Vec::new());
        // The press in the pass right after the call: egui hit-tests it
        // against the widgets of the pass that called.
        let at = pos2(list.left() + 100.0, list.bottom() - 8.0);
        window.pass_at(T + 0.04, vec![Event::PointerMoved(at), button(at, true)]);
        window.pass_at(T + 0.06, vec![button(at, false)]);
        assert_eq!(window.under_clicks, 0);
    }

    /// A pass without the control and without [`vanished`] lies between
    /// the open list and the call: the list was not open in the pass
    /// right before, so nothing is guarded.
    #[test]
    fn vanished_after_passes_without_the_control_does_nothing() {
        let (mut window, list) = with_a_button_under_the_list(under_the_middle);
        window.drawn = false;
        window.pass_at(T + 0.02, Vec::new());
        window.vanish = true;
        window.pass_at(T + 0.04, Vec::new());
        click_at(&mut window, list.center(), T + 0.06);
        assert_eq!(window.under_clicks, 1);
    }

    #[test]
    fn vanished_does_nothing_for_a_list_that_was_closed() {
        let (mut window, list) = with_a_button_under_the_list(under_the_middle);
        window.pass_at(T + 0.02, key(Key::Escape));
        assert!(!window.open());
        window.drawn = false;
        window.vanish = true;
        window.pass_at(T + 0.04, Vec::new());
        click_at(&mut window, list.center(), T + 0.06);
        assert_eq!(window.under_clicks, 1);
    }

    #[test]
    fn a_press_just_inside_the_guards_edge_reaches_nothing_under_it() {
        let across_the_bottom = |list: Rect| {
            Rect::from_min_max(
                pos2(list.left() + 20.0, list.bottom() - 20.0),
                pos2(list.left() + 200.0, list.bottom() + 30.0),
            )
        };
        let (mut window, list) = with_a_button_under_the_list(across_the_bottom);
        change(&mut window);
        // 2 points inside the guard's edge, which lies the interaction
        // radius beyond the list's: just outside the list itself.
        let radius = window.ctx.global_style().interaction.interact_radius;
        assert!(radius > 2.0, "{radius}");
        let at = pos2(list.left() + 100.0, list.bottom() + radius - 2.0);
        click_at(&mut window, at, T + 0.04);
        assert_eq!(window.under_clicks, 0);
    }

    #[test]
    fn the_guard_ends_after_its_time() {
        let (mut window, list) = with_a_button_under_the_list(under_the_middle);
        change(&mut window);
        click_at(&mut window, list.center(), T + 0.3);
        assert_eq!(window.under_clicks, 0, "taken within the guard's time");
        // Past 500 ms from the change, a few passes later.
        click_at(&mut window, list.center(), T + 0.6);
        assert_eq!(window.under_clicks, 1, "not taken after the guard's time");
    }

    #[test]
    fn the_guard_asks_for_a_repaint_at_its_end() {
        // No button under the list: a widget drawn for the first time asks
        // egui for a repaint at once, which would hide the guard's request.
        let mut window = window();
        window.settled();
        window.pass_at(T, Vec::new());
        window.devices += 1;
        window.pass_at(T + 0.02, Vec::new());
        // Only the guard's own request lies in this range: no other one
        // would satisfy the test.
        let asked = window.repaint;
        let causes = window.ctx.repaint_causes();
        assert!(asked <= Duration::from_millis(501), "{asked:?} {causes:?}");
        assert!(asked >= Duration::from_millis(400), "{asked:?} {causes:?}");
        window.pass_at(T + 0.3, Vec::new());
        assert!(
            window.repaint <= Duration::from_millis(221),
            "{:?}",
            window.repaint
        );
    }

    #[test]
    fn the_guard_does_not_return_when_the_select_is_drawn_again_after_its_time() {
        let (mut window, list) = with_a_button_under_the_list(under_the_middle);
        change(&mut window);
        window.drawn = false;
        window.pass_at(T + 0.1, Vec::new());
        window.drawn = true;
        click_at(&mut window, list.center(), T + 2.0);
        assert_eq!(window.under_clicks, 1);
    }

    #[test]
    fn a_list_closed_by_the_user_leaves_no_guard() {
        let closes = [
            key(Key::Escape),
            key(Key::Enter),
            vec![button(pos2(400.0, 500.0), true)],
        ];
        for (at, events) in closes.into_iter().enumerate() {
            let (mut window, list) = with_a_button_under_the_list(under_the_middle);
            window.pass_at(T + 0.02, events);
            window.pass_at(T + 0.04, vec![button(pos2(400.0, 500.0), false)]);
            assert!(!window.open(), "close {at}: still open");
            click_at(&mut window, list.center(), T + 0.06);
            assert_eq!(
                window.under_clicks, 1,
                "close {at}: the click was not taken"
            );
        }
    }

    #[test]
    fn a_click_on_the_fields_edge_by_the_open_list_closes_it() {
        let mut window = window();
        let tree = window.opened();
        let field = combo_bounds(&tree);
        assert!(
            list_bounds(&tree).top() > field.bottom(),
            "the list is not below"
        );
        window.click(pos2(field.center().x, field.bottom() - 0.5));
        window.pass(Vec::new());
        assert!(!window.open());
        assert!(window.returned.is_empty());
    }

    #[test]
    fn a_press_on_the_field_away_from_the_guard_opens_the_list_while_it_runs() {
        let (mut window, _) = with_a_button_under_the_list(under_the_middle);
        change(&mut window);
        let centre = window.field().center();
        click_at(&mut window, centre, T + 0.1);
        window.pass_at(T + 0.2, Vec::new());
        assert!(window.open(), "the field did not open the list");
        assert!(window.returned.is_empty());
    }

    #[test]
    fn a_row_is_taken_on_the_first_press_after_opening_with_the_guard_warmed() {
        let mut window = window();
        window.chosen = 0;
        window.pass(Vec::new());
        window.click(window.field().center());
        let tree = window.pass(Vec::new());
        let second = row(&tree, LABELS[1]).center();
        let tree = window.pass(vec![Event::PointerMoved(second)]);
        assert_eq!(highlighted(&tree).as_deref(), Some(LABELS[1]));
        window.pass(vec![button(second, true)]);
        window.pass(vec![button(second, false)]);
        assert_eq!(window.returned, [1]);
        assert!(!window.open());
    }

    /// The names of the widgets the focus is on after each of three Tabs.
    fn tab_stops(window: &mut Window, from: f64) -> Vec<Option<String>> {
        (1..=3)
            .map(|step| {
                let tree = window.pass_at(from + 0.02 * f64::from(step), key(Key::Tab));
                let focus = tree.focus.as_ref().and_then(|node| node.label());
                focus.map(str::to_owned)
            })
            .collect()
    }

    #[test]
    fn the_guard_is_no_tab_stop_and_adds_no_named_node() {
        let (mut guarded, list) = with_a_button_under_the_list(under_the_middle);
        change(&mut guarded);
        let with_guard = guarded.pass_at(T + 0.04, Vec::new());
        // Its layer is the page's neighbour above, under any popup; its
        // widget takes a click and never a drag.
        let layer = guarded.ctx.layer_id_at(list.center()).expect("no layer");
        assert_eq!(layer.order, egui::Order::Middle);
        let area = guarded.ctx.read_response(guard_id(control()).with("move"));
        let sense = area.expect("no guard widget").sense;
        assert!(sense.senses_click() && !sense.senses_drag(), "{sense:?}");
        let (mut free, _) = with_a_button_under_the_list(under_the_middle);
        free.pass_at(T + 0.02, key(Key::Escape));
        let without = free.pass_at(T + 0.04, Vec::new());
        for (id, node) in with_guard.ids.iter().zip(&with_guard.nodes) {
            if without.ids.contains(id) {
                continue;
            }
            assert_eq!(node.label(), None, "{node:?}");
            assert_eq!(node.value(), None, "{node:?}");
            let role = node.role();
            let generic = matches!(role, Role::GenericContainer | Role::Unknown);
            assert!(generic, "{role:?}");
        }
        assert_eq!(
            tab_stops(&mut guarded, T + 0.04),
            tab_stops(&mut free, T + 0.04)
        );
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

    const LONG: &str = "English, as it is written in a land far away";

    /// The galley's rows read together: what is painted, wrapped or not.
    fn painted_whole(text: &egui::epaint::TextShape) -> String {
        let rows = text.galley.rows.iter().map(|row| row.text());
        rows.collect::<Vec<_>>().join("")
    }

    #[test]
    fn a_long_label_wraps_and_the_value_keeps_it_whole() {
        for theme in THEMES {
            let mut window = themed_window(theme);
            window.width = 160.0;
            window.labels[1] = LONG.to_owned();
            let tree = window.pass(Vec::new());
            let texts = painted_texts(&tree, LONG);
            assert_eq!(texts.len(), 1, "{theme:?}");
            let text = texts[0];
            assert!(!text.galley.elided, "{theme:?}: cut");
            assert!(text.galley.rows.len() > 1, "{theme:?}: one line");
            assert_eq!(painted_whole(text).replace(' ', ""), LONG.replace(' ', ""));
            let colour = text.galley.job.sections[0].format.color;
            let fg = tokens::palette(theme).fg_neutral.color32();
            assert_eq!(colour, fg, "{theme:?}");
            let field = combo_bounds(&tree);
            let high = 2.0 * space::X3 + text.galley.size().y;
            assert!((field.height() - high).abs() < 0.5, "{theme:?}: {field:?}");
            assert!(
                (text.pos.y - field.top() - space::X3).abs() < 0.5,
                "{theme:?}"
            );
            let right = text.visual_bounding_rect().right();
            let chevron = field.right() - space::X4 - MARK;
            assert!(right <= chevron, "{theme:?}: {right} over {chevron}");
            let centre = pos2(field.right() - space::X4 - MARK / 2.0, field.center().y);
            let painted = icons::is_painted(&tree, Icon::ChevronDown, centre, MARK, fg);
            assert!(painted, "{theme:?}: the chevron is not centred");
            assert_eq!(combo(&tree).value(), Some(LONG), "{theme:?}");
        }
    }

    #[test]
    fn a_long_label_wraps_in_its_row_with_the_tick_centred() {
        let mut window = window();
        window.width = 160.0;
        window.labels[1] = LONG.to_owned();
        let tree = window.settled();
        let frame = list_frame(&tree, egui::Theme::Light).rect;
        let texts = painted_texts(&tree, LONG);
        let inside = texts.iter().find(|text| frame.contains(text.pos));
        let text = inside.expect("no row paints the long label");
        assert!(!text.galley.elided, "cut");
        assert!(text.galley.rows.len() > 1, "one line");
        let chosen = row(&tree, LONG);
        let high = 2.0 * space::X3 + text.galley.size().y;
        assert!((chosen.height() - high).abs() < 0.5, "{chosen:?}");
        assert!((text.pos.y - chosen.top() - space::X3).abs() < 0.5);
        let fg = tokens::palette(egui::Theme::Light).fg_neutral.color32();
        let ticks = ticks_in(&tree, chosen, 2.0, fg);
        assert_eq!(ticks.len(), 1, "{ticks:?}");
        let off = (ticks[0].center().y - chosen.center().y).abs();
        assert!(off < 0.5, "the tick is {off} off the row's centre");
        // The other rows stay one row high.
        let english = row(&tree, LABELS[0]);
        assert!(
            (english.height() - size::ROW_MIN).abs() < 0.5,
            "{english:?}"
        );
    }

    #[test]
    fn a_control_character_in_a_label_is_drawn_and_described_as_a_space() {
        let mut window = window();
        window.labels[1] = "A\nB\tC\u{7}D".to_owned();
        let tree = window.settled();
        let clean = "A B C D";
        assert!(painted_texts(&tree, &window.labels[1]).is_empty());
        // The field and the row.
        assert_eq!(painted_texts(&tree, clean).len(), 2);
        assert_eq!(combo(&tree).value(), Some(clean));
        let option = row(&tree, clean);
        assert!((option.height() - size::ROW_MIN).abs() < 0.5, "{option:?}");
        assert!((combo_bounds(&tree).height() - size::ROW_MIN).abs() < 0.5);
    }

    #[test]
    fn a_one_line_label_keeps_the_field_and_its_row_one_row_high() {
        let mut window = window();
        let tree = window.settled();
        let field = combo_bounds(&tree);
        assert!((field.height() - size::ROW_MIN).abs() < 0.5, "{field:?}");
        assert!(near(field, window.field()), "{field:?}");
        for label in LABELS {
            let at = row(&tree, label);
            assert!((at.height() - size::ROW_MIN).abs() < 0.5, "{label}: {at:?}");
        }
        let texts = painted_texts(&tree, LABELS[1]);
        let in_field = texts.iter().find(|text| field.contains(text.pos));
        let text = in_field.expect("no label painted in the field");
        assert_eq!(text.galley.rows.len(), 1);
        assert!((text.pos.y - field.top() - space::X3).abs() < 0.5);
    }

    #[test]
    fn a_list_with_a_four_line_row_shows_at_most_six_rows_high_and_scrolls() {
        let mut window = long_window(6);
        window.labels[2] = "Camera ".repeat(16).trim_end().to_owned();
        let tree = window.opened();
        let list = list_bounds(&tree);
        let tall = row(&tree, &window.labels[2]);
        let texts = painted_texts(&tree, &window.labels[2]);
        let text = texts.first().expect("the long row is not painted");
        assert!(
            text.galley.rows.len() >= 4,
            "{} lines",
            text.galley.rows.len()
        );
        let high = 2.0 * space::X3 + text.galley.size().y;
        assert!((tall.height() - high).abs() < 0.5, "{tall:?}");
        assert!(list.height() <= 6.0 * size::ROW_MIN + 0.5, "{list:?}");
        let last = row(&tree, "Entry 5");
        assert!(last.bottom() > list.bottom() + 1.0, "{last:?} {list:?}");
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

    // A control that is not acting.

    /// The widget egui's focus is on, by name: "control", or another.
    fn focused_widget(window: &Window) -> Option<&'static str> {
        let focused = window.ctx.memory(|memory| memory.focused())?;
        Some(if focused == control() {
            "control"
        } else {
            "another"
        })
    }

    #[test]
    fn a_control_disabled_while_focused_lets_no_arrow_move_the_focus() {
        let mut window = window();
        window.focus();
        window.enabled = false;
        for _ in 0..2 {
            window.pass(key(Key::ArrowDown));
            window.pass(Vec::new());
            assert_ne!(focused_widget(&window), Some("another"));
        }
        assert!(!window.has_focus(), "a disabled control kept the focus");
        assert!(!window.open());
    }

    #[test]
    fn a_disabled_control_is_no_tab_stop_and_is_described_as_disabled() {
        let mut window = window();
        window.enabled = false;
        window.pass(Vec::new());
        let mut names = Vec::new();
        for _ in 0..2 {
            let tree = window.pass(key(Key::Tab));
            let focus = tree.focus.as_ref().and_then(|node| node.label());
            names.push(focus.map(str::to_owned));
        }
        let expected = [Some("Before".to_owned()), Some("After".to_owned())];
        assert_eq!(names, expected);
        let tree = window.pass(Vec::new());
        assert!(combo(&tree).is_disabled());
        window.enabled = true;
        let tree = window.pass(Vec::new());
        assert!(!combo(&tree).is_disabled());
    }

    #[test]
    fn a_focused_control_with_its_field_clipped_lets_no_arrow_move_the_focus() {
        let mut window = window();
        window.focus();
        let field = window.field();
        window.clip = Some(Rect::from_min_max(
            pos2(0.0, field.top() + 10.0),
            pos2(400.0, 600.0),
        ));
        for pressed in [
            Key::ArrowDown,
            Key::ArrowUp,
            Key::ArrowLeft,
            Key::ArrowRight,
        ] {
            window.pass(key(pressed));
            window.pass(Vec::new());
            assert_eq!(focused_widget(&window), Some("control"), "{pressed:?}");
            assert!(!window.open(), "{pressed:?}");
        }
    }

    // The opening pass and the highlight in view.

    /// The tree's ComboBox names no active descendant, or one in the tree.
    fn descendant_is_described(tree: &Tree) -> bool {
        let node = combo(tree);
        let active = node.active_descendant();
        let expanded = node.is_expanded() == Some(true);
        active.is_none_or(|active| tree.node(active).is_some()) && (active.is_some() || !expanded)
    }

    #[test]
    fn the_opening_pass_names_no_descendant_it_does_not_describe() {
        let mut window = window();
        window.focus();
        let tree = window.pass(key(Key::ArrowDown));
        assert!(window.open());
        assert!(descendant_is_described(&tree), "by a key");
        let tree = window.pass(Vec::new());
        assert!(combo(&tree).active_descendant().is_some());
        assert!(descendant_is_described(&tree));
        let mut window = self::window();
        window.pass(Vec::new());
        let tree = window.click(window.field().center());
        assert!(window.open());
        assert!(descendant_is_described(&tree), "by a click");
    }

    #[test]
    fn a_chosen_entry_beyond_six_rows_is_shown_and_highlighted_on_opening() {
        let mut window = long_window(10);
        window.chosen = 8;
        let tree = window.opened();
        assert!(
            shown_rows(&tree).contains(&"Entry 8".to_owned()),
            "{:?}",
            shown_rows(&tree)
        );
        assert_eq!(highlighted(&tree).as_deref(), Some("Entry 8"));
    }

    #[test]
    fn end_and_home_bring_the_last_and_the_first_entry_into_view() {
        let mut window = long_window(10);
        window.opened();
        window.pass(key(Key::End));
        let tree = window.pass(Vec::new());
        let shown = shown_rows(&tree);
        assert_eq!(
            shown.last().map(String::as_str),
            Some("Entry 9"),
            "{shown:?}"
        );
        assert_eq!(highlighted(&tree).as_deref(), Some("Entry 9"));
        window.pass(key(Key::Home));
        let tree = window.pass(Vec::new());
        let shown = shown_rows(&tree);
        assert_eq!(
            shown.first().map(String::as_str),
            Some("Entry 0"),
            "{shown:?}"
        );
        assert_eq!(highlighted(&tree).as_deref(), Some("Entry 0"));
    }

    // Edge cases.

    #[test]
    fn empty_out_of_range_and_single_entries_stay_in_bounds() {
        // No entries: nothing opens, no value.
        let mut window = window();
        window.labels.clear();
        window.chosen = 0;
        window.focus();
        for events in [
            key(Key::ArrowDown),
            key(Key::Enter),
            accessibility_click(control()),
        ] {
            window.pass(events);
            let tree = window.pass(Vec::new());
            assert!(!window.open());
            assert_eq!(combo(&tree).value(), None);
        }
        window.click(window.field().center());
        window.pass(Vec::new());
        assert!(!window.open());
        // `chosen` past the end: the highlight on the last entry.
        let mut window = self::window();
        window.chosen = 7;
        let tree = window.opened();
        assert_eq!(highlighted(&tree).as_deref(), Some("Français"));
        // One entry: every moving key stays on it.
        let mut window = self::window();
        window.labels.truncate(1);
        window.chosen = 0;
        window.opened();
        for pressed in [Key::ArrowDown, Key::ArrowUp, Key::Home, Key::End] {
            let tree = window.pass(key(pressed));
            assert_eq!(highlighted(&tree).as_deref(), Some("System"), "{pressed:?}");
        }
        assert!(window.returned.is_empty());
    }

    #[test]
    fn a_pointer_commit_after_a_key_opening_draws_no_keyboard_ring_on_the_field() {
        let mut window = window();
        let tree = window.opened();
        window.click(row(&tree, "Français").center());
        let tree = window.pass(Vec::new());
        assert_eq!(window.returned, [3]);
        assert!(window.has_focus());
        let ring = tokens::palette(egui::Theme::Light)
            .stroke_focus_ring
            .color32();
        let field = window.field().expand(2.0 * RING);
        assert!(
            rings_in(&tree, field, ring).is_empty(),
            "the keyboard ring is drawn"
        );
    }
}
