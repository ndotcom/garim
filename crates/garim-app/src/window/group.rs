// SPDX-License-Identifier: GPL-3.0-or-later
//! A radio group that is one Tab stop: the segmented controls and the
//! swatch and emoji rows under the preview (`docs/ui-spec.md` sections 4
//! and 8). It also holds the focus and activation helpers the window's
//! other controls share ([`focus_ring`], [`bring_into_view`], [`pressed`]).
//!
//! Why one focusable node for the whole group, with the items clickable
//! but not focusable: ui-spec 8 asks for "single tab stops with arrow
//! keys", the WAI-ARIA Authoring Practices' radio group pattern moves focus
//! into and out of the group with Tab, and Qt (`qabstractbutton.cpp`),
//! GTK 4 (`gtkcheckbutton.c`) and WinUI's `RadioButtons` do the same. Qt's
//! roving focus (only the chosen item focusable) is not used: in egui 0.37
//! `request_focus` makes a fresh focus record, so an arrow in the next
//! pass would be taken as a spatial move to another widget.
//!
//! Invariants:
//! - The group is one AccessKit `RadioGroup` node named by its label, with
//!   the chosen item as its active descendant; each item is a
//!   `RadioButton` child with its toggled state.
//! - While the group has focus every plain arrow (no modifier held) is
//!   consumed and egui's
//!   spatial focus move is cancelled in the same pass, at the ends too.
//!   Left and Up choose the previous item, Right and Down the next; there
//!   is no wrap (WinUI's `RadioButtons` and GTK stop at the ends), so a
//!   held key cannot cycle the live cover. Space and Enter do nothing: the
//!   focused item is always the chosen one.
//! - A click chooses; it never gives the group focus it did not have, and
//!   a group that had focus keeps it. The focus ring shows only while the
//!   focus came from the keyboard (Tab or an arrow), as the web's
//!   `:focus-visible` and WinUI do: any press or release inside the
//!   group's area, outside its holes ([`group_asking_holed`]), clears that
//!   mark.
//! - An item that asks first ([`group_asking`]) is never painted or
//!   described as chosen by the group itself: it is returned, and becomes
//!   the chosen item only when the caller passes it back as `chosen`.
//! - An item that is not enabled ([`group_enabled`]) is never picked by
//!   the group: a click or an accessibility action on it is ignored, and an
//!   arrow steps over it. It may still be the chosen item, as passed in.

use egui::accesskit::Role;
use egui::{
    CornerRadius, Event, Id, Key, Painter, PointerButton, Rect, Response, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, WidgetInfo, accesskit,
};

use crate::theme::tokens::Palette;

/// The focus ring's width and its distance from the item: `.app
/// :focus-visible` in `design/components.css` (`outline: 2px`,
/// `outline-offset: 2px`).
const RING: f32 = 2.0;

/// One item of a group: its accessible name, which is also the name shown,
/// and where it is.
pub(crate) struct Item<'a> {
    pub(crate) name: &'a str,
    pub(crate) rect: Rect,
}

/// How an item is to be painted on this pass.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct ItemLook {
    /// The item is the chosen one, after this pass's choice.
    pub(crate) chosen: bool,
    /// The focus ring is to be drawn round it (under any badge).
    pub(crate) focus_ring: bool,
    /// The item can be chosen ([`group_enabled`]); `false` asks for a look
    /// that says it cannot. Always `true` under [`group`] and
    /// [`group_asking`].
    pub(crate) enabled: bool,
}

/// Runs the group `id` over `area` (the items and the track around them)
/// for one pass and has `paint` draw each item; `chosen` indexes `items`.
/// Returns the index chosen in this pass when it differs from `chosen`.
pub(crate) fn group(
    ui: &mut Ui,
    id: Id,
    area: Rect,
    label: &str,
    items: &[Item<'_>],
    chosen: usize,
    paint: impl FnMut(&Painter, usize, &Item<'_>, ItemLook),
) -> Option<usize> {
    group_asking(ui, id, area, label, items, chosen, |_| false, paint)
}

/// [`group`], where the items for which `asks_first` is true are chosen
/// only after the caller has asked the user. When an arrow, a click or an
/// accessibility action picks such an item, its index is returned, but the
/// group is painted and described with `chosen` unchanged, so no pass shows
/// or announces it as selected before the caller has confirmed it.
#[expect(
    clippy::too_many_arguments,
    reason = "group's arguments plus the one predicate; a struct for one caller would only rename them"
)]
pub(crate) fn group_asking(
    ui: &mut Ui,
    id: Id,
    area: Rect,
    label: &str,
    items: &[Item<'_>],
    chosen: usize,
    asks_first: impl Fn(usize) -> bool,
    paint: impl FnMut(&Painter, usize, &Item<'_>, ItemLook),
) -> Option<usize> {
    let enabled = |_: usize| true;
    group_enabled(
        ui, id, area, label, items, chosen, asks_first, enabled, paint,
    )
}

/// [`group_asking`], where an item for which `enabled` is false cannot be
/// chosen: a click or an accessibility action on it is ignored, an arrow
/// steps over it to the next enabled item in its direction (with none, the
/// arrow changes nothing), its node is announced as disabled, and `paint`
/// is told ([`ItemLook::enabled`]) so its look says so. `chosen` may itself
/// be an item that is not enabled (a stored choice that can no longer be
/// made): it stays chosen until another item is picked.
#[expect(
    clippy::too_many_arguments,
    reason = "group_asking's arguments plus the one predicate; a struct for two callers would only rename them"
)]
pub(crate) fn group_enabled(
    ui: &mut Ui,
    id: Id,
    area: Rect,
    label: &str,
    items: &[Item<'_>],
    chosen: usize,
    asks_first: impl Fn(usize) -> bool,
    enabled: impl Fn(usize) -> bool,
    paint: impl FnMut(&Painter, usize, &Item<'_>, ItemLook),
) -> Option<usize> {
    let area = (area, &[][..]);
    run_group(
        ui, id, area, label, items, chosen, asks_first, enabled, paint,
    )
}

/// [`group_asking`] over an `area` with `holes` in it: rectangles inside
/// `area` where the caller draws other controls (a block of rows that
/// depends on one item). A press or release in a hole is a press outside
/// the group: the group gives up the focus (so the control in the hole can
/// take it), and the press neither clears the keyboard mark nor stops the
/// scroll on the focus's arrival. Holes hold no item.
#[expect(
    clippy::too_many_arguments,
    reason = "group_asking's arguments plus the holes; a struct for one caller would only rename them"
)]
pub(crate) fn group_asking_holed(
    ui: &mut Ui,
    id: Id,
    area: Rect,
    holes: &[Rect],
    label: &str,
    items: &[Item<'_>],
    chosen: usize,
    asks_first: impl Fn(usize) -> bool,
    paint: impl FnMut(&Painter, usize, &Item<'_>, ItemLook),
) -> Option<usize> {
    let enabled = |_: usize| true;
    run_group(
        ui,
        id,
        (area, holes),
        label,
        items,
        chosen,
        asks_first,
        enabled,
        paint,
    )
}

/// The body of every group: [`group_enabled`]'s contract over `area` with
/// the `holes` of [`group_asking_holed`].
#[expect(
    clippy::too_many_arguments,
    reason = "group_enabled's arguments; a struct for the three entry points would only rename them"
)]
fn run_group(
    ui: &mut Ui,
    id: Id,
    (area, holes): (Rect, &[Rect]),
    label: &str,
    items: &[Item<'_>],
    chosen: usize,
    asks_first: impl Fn(usize) -> bool,
    enabled: impl Fn(usize) -> bool,
    mut paint: impl FnMut(&Painter, usize, &Item<'_>, ItemLook),
) -> Option<usize> {
    debug_assert!(chosen < items.len(), "chosen is out of range");
    let had_focus = ui.ctx().memory(|memory| memory.had_focus_last_frame(id));
    let (stepped, clicked) = members(ui, (id, area, label), items, chosen, &enabled);
    let picked = clicked.or(stepped).unwrap_or(chosen);
    let now = if asks_first(picked) { chosen } else { picked };
    let (acted, in_hole) = (pointer_acted_in(ui, area), pointer_in_any(ui, holes));
    let pointer_inside = acted && !in_hole;
    // The scope covers the holes, so egui counts it hovered there and would
    // keep its focus over a hole's painted-only parts: give it up here.
    if acted && in_hole {
        ui.ctx().memory_mut(|memory| memory.surrender_focus(id));
    }
    // egui drops the focus of a widget when the pointer acts elsewhere, and
    // judges that when the group's scope closes; asking now is not undone.
    if pointer_inside && had_focus {
        ui.ctx().memory_mut(|memory| memory.request_focus(id));
    }
    let ring = keyboard_mark(ui, id, had_focus, pointer_inside, stepped.is_some());
    if focus_arrived(ui, id) && !pointer_inside {
        bring_into_view(ui, area);
    }
    if let Some(index) = stepped {
        bring_into_view(ui, items[index].rect);
    }
    describe(ui, (id, area, label), items, now, &enabled);
    for (index, item) in items.iter().enumerate() {
        let look = ItemLook {
            chosen: index == now,
            focus_ring: ring && index == now,
            enabled: enabled(index),
        };
        paint(ui.painter(), index, item, look);
    }
    (picked != chosen).then_some(picked)
}

/// The id of the item at `index` of the group `group`: its AccessKit node,
/// for a caller that adds to the item's description.
pub(crate) fn item_id(group: Id, index: usize) -> Id {
    group.with(index)
}

/// The group's scope: the focusable group node and the items inside it, so
/// AccessKit makes them its children. Returns the index an arrow chose and
/// the index a click chose, if any. An item that is not `enabled` senses
/// only hover: no click event, and no Click action is advertised.
fn members(
    ui: &mut Ui,
    (id, area, label): (Id, Rect, &str),
    items: &[Item<'_>],
    chosen: usize,
    enabled: &dyn Fn(usize) -> bool,
) -> (Option<usize>, Option<usize>) {
    let builder = UiBuilder::new()
        .scope_id(id)
        .max_rect(area)
        .sense(Sense::focusable_noninteractive())
        .accessibility_role(Role::RadioGroup)
        .accessibility_label(label);
    // `new_child`, not a scope: the caller has already allocated `area`, so
    // nothing may move the layout's cursor again.
    let mut scope = ui.new_child(builder);
    scope.expand_to_include_rect(area);
    let focused = scope.ctx().memory(|memory| memory.has_focus(id));
    let stepped = if focused {
        step(&scope, chosen, items.len(), enabled)
    } else {
        None
    };
    let mut clicked = None;
    for (index, item) in items.iter().enumerate() {
        let sense = if enabled(index) {
            Sense::CLICK
        } else {
            Sense::hover()
        };
        let response = scope.interact(item.rect, item_id(id, index), sense);
        if response.clicked() && index != chosen {
            clicked = Some(index);
        }
    }
    (stepped, clicked)
}

/// The plain arrows of this pass, consumed, and egui's own spatial move
/// cancelled; the enabled index they lead to ([`walk`]), when any plain
/// arrow was pressed. Nothing while a modal layer (the refused Quit's
/// dialog) is above the group.
fn step(ui: &Ui, chosen: usize, count: usize, enabled: &dyn Fn(usize) -> bool) -> Option<usize> {
    let layer = ui.layer_id();
    if !ui.ctx().memory(|memory| memory.allows_interaction(layer)) {
        return None;
    }
    let (back, forward) = ui.input_mut(|input| {
        let (mut back, mut forward) = (0, 0);
        // Only arrows with no modifier at all: egui's `consume_key` with
        // `Modifiers::NONE` would also take Shift and Alt
        // (`Modifiers::matches_logically`), and egui moves focus only on
        // plain arrows too.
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
            match key {
                Key::ArrowLeft | Key::ArrowUp if modifiers.is_none() => back += 1,
                Key::ArrowRight | Key::ArrowDown if modifiers.is_none() => forward += 1,
                _ => return true,
            }
            false
        });
        (back, forward)
    });
    if back + forward == 0 {
        return None;
    }
    ui.ctx()
        .memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    Some(walk(chosen, count, (forward, back), enabled))
}

/// From `chosen`, the net count of `forward` minus `back` single steps,
/// each to the next index below `count` for which `enabled` is true in its
/// direction; a step with no such index ahead ends the walk where it
/// stands, so there is no wrap. A `chosen` at or past `count` starts from
/// the last index, so the result is always below `count`, or 0 when
/// `count` is 0, as the clamp before it gave: the caller indexes its items with it, and the `debug_assert!`
/// on `chosen` is compiled out of a release build.
fn walk(
    chosen: usize,
    count: usize,
    (forward, back): (usize, usize),
    enabled: &dyn Fn(usize) -> bool,
) -> usize {
    let ahead = forward >= back;
    let mut at = chosen.min(count.saturating_sub(1));
    for _ in 0..forward.abs_diff(back) {
        let next = if ahead {
            (at + 1..count).find(|&index| enabled(index))
        } else {
            (0..at).rev().find(|&index| enabled(index))
        };
        match next {
            Some(index) => at = index,
            None => break,
        }
    }
    at
}

/// Whether the group has the focus now and did not when it was last drawn.
/// Unlike egui's "had focus last frame", this also counts a focus asked for
/// after the group was drawn, as the confirmation's return of the focus is.
fn focus_arrived(ui: &Ui, id: Id) -> bool {
    let key = id.with("garim-focused-when-drawn");
    let focused = ui.ctx().memory(|memory| memory.has_focus(id));
    let before = ui.data(|data| data.get_temp::<bool>(key).unwrap_or(false));
    ui.data_mut(|data| data.insert_temp(key, focused));
    focused && !before
}

/// Scrolls the enclosing scroll area, if any, by the least that shows
/// `rect`, at once: a control that takes the keyboard focus is brought into
/// view, as HTML's `focus()`, Qt's scroll area and GTK's viewport do.
/// Without a scroll area egui ignores the request.
pub(crate) fn bring_into_view(ui: &Ui, rect: Rect) {
    ui.scroll_to_rect_animation(rect, None, egui::style::ScrollAnimation::none());
}

/// Whether the control of `response` was activated on this pass: by the
/// primary pointer button, by an assistive client's click, or by a first
/// press of Enter or Space while it has the focus. Shared by the window's
/// controls whose action must not repeat while a key is held (the strip's
/// 다시 시도, About's address rows). `Response::clicked` is not used: it
/// counts a held key's repeats too, and a control can stay on screen with
/// the focus after it acted (a start that fails before the next pass, an
/// address handed to the system), so each repeat would act once more.
/// Modifiers do not matter, as for egui's own activation of a focused
/// widget (`Context::get_response` reads `InputState::key_pressed`, which
/// ignores them).
pub(crate) fn pressed(ui: &Ui, response: &Response) -> bool {
    let (id, focused) = (response.id, response.has_focus());
    response.clicked_by(PointerButton::Primary)
        || ui.input(|input| {
            let first_key = input.events.iter().any(|event| {
                matches!(
                    event,
                    Event::Key {
                        key: Key::Enter | Key::Space,
                        pressed: true,
                        repeat: false,
                        ..
                    }
                )
            });
            input.has_accesskit_action_request(id, accesskit::Action::Click)
                || (focused && first_key)
        })
}

/// Whether the pointer was pressed or released inside `area` this pass.
pub(crate) fn pointer_acted_in(ui: &Ui, area: Rect) -> bool {
    ui.input(|input| {
        let pointer = &input.pointer;
        let acted = pointer.any_pressed() || pointer.any_released();
        acted && pointer.interact_pos().is_some_and(|at| area.contains(at))
    })
}

/// Whether the pointer's position, the one [`pointer_acted_in`] reads, lies
/// in one of `holes`.
fn pointer_in_any(ui: &Ui, holes: &[Rect]) -> bool {
    let at = ui.input(|input| input.pointer.interact_pos());
    at.is_some_and(|at| holes.iter().any(|hole| hole.contains(at)))
}

/// The "focus came from the keyboard" mark, updated for this pass and
/// returned: set when the group gains focus and on every arrow it handles,
/// cleared by the pointer inside the group and whenever it has no focus.
/// Read after the group's focus is final for the pass.
pub(crate) fn keyboard_mark(
    ui: &Ui,
    id: Id,
    had_focus: bool,
    pointer_inside: bool,
    stepped: bool,
) -> bool {
    let key = id.with("garim-keyboard-focus");
    let focused = ui.ctx().memory(|memory| memory.has_focus(id));
    let before = ui.data(|data| data.get_temp::<bool>(key).unwrap_or(false));
    let gained = focused && !had_focus;
    let mark = focused && !pointer_inside && (before || gained || stepped);
    ui.data_mut(|data| data.insert_temp(key, mark));
    mark
}

/// The group's node and its items' nodes for AccessKit; an item that is
/// not `enabled` is announced as disabled.
fn describe(
    ui: &Ui,
    (id, area, label): (Id, Rect, &str),
    items: &[Item<'_>],
    chosen: usize,
    enabled: &dyn Fn(usize) -> bool,
) {
    for (index, item) in items.iter().enumerate() {
        let response = ui.ctx().read_response(item_id(id, index));
        let on = enabled(index);
        let info = || WidgetInfo::selected(Role::RadioButton, on, index == chosen, item.name);
        if let Some(response) = response {
            response.widget_info(info);
        }
    }
    let active = item_id(id, chosen).accesskit_id();
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_role(Role::RadioGroup);
        node.set_label(label);
        node.set_bounds(egui::accesskit::Rect {
            x0: area.min.x.into(),
            y0: area.min.y.into(),
            x1: area.max.x.into(),
            y1: area.max.y.into(),
        });
        node.set_active_descendant(active);
    });
}

/// The focus ring round an item of corner radius `radius`: 2 points wide,
/// 2 points out, its corners following the item's (as a CSS outline does).
pub(crate) fn focus_ring(painter: &Painter, rect: Rect, radius: f32, palette: &Palette) {
    let corners = CornerRadius::same((radius + RING) as u8);
    let stroke = Stroke::new(RING, palette.stroke_focus_ring.color32());
    painter.rect_stroke(rect.expand(RING), corners, stroke, StrokeKind::Outside);
}

#[cfg(test)]
mod tests;
