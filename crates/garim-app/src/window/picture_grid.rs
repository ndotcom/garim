// SPDX-License-Identifier: GPL-3.0-or-later
//! A grid of pictures to choose one from, four to a row: the background
//! pictures of the picker (`docs/ui-spec.md` section 4.4).
//!
//! Invariants:
//! - The grid is one Tab stop: one AccessKit `ListBox` node named by its
//!   label, whose `ListBoxOption` children are the tiles, the chosen one
//!   `selected`; its active descendant is the cursor's tile. Tiles are
//!   clickable but not focusable (as [`crate::window::group`]'s items).
//! - While the grid has the focus and no modal layer is above it, the plain
//!   arrows move a cursor (Right/Left one tile, Down/Up one row), Page
//!   Down/Up by the whole rows in view (at least one, in the same column; a
//!   page past an end lands on the last or the first tile), Home and End to
//!   the first and the last tile, and egui's spatial focus move is
//!   cancelled. An arrow with no tile there does nothing: there is no wrap.
//!   The WAI-ARIA listbox pattern and GTK's and Qt's item views move so
//!   (w3.org/WAI/ARIA/apg/patterns/listbox/; `docs/ui-spec.md` 4.4).
//! - A step and a focus gained bring the cursor's tile into view by the
//!   least scroll; a pointer click scrolls nothing. Inside a scroll area
//!   only the part of the grid in view takes the pointer and is the list's
//!   bounds.
//! - Moving keys never choose: a choice costs a decode and a rebuild of the
//!   cover, so selection does not follow focus (the APG's "Deciding When to
//!   Make Selection Automatically Follow Focus"; GNOME Settings' wallpaper
//!   chooser applies a picture on activation only). A first press of Enter
//!   or Space chooses the cursor's tile; a held key's repeats do not. A
//!   click chooses its tile and moves the cursor there.
//! - The cursor lives in egui's temporary data under the grid's id and is
//!   put on the chosen tile whenever the grid gains the focus.
//! - A click never gives the grid a focus it did not have; the focus ring
//!   shows on the cursor's tile only while the focus came from the
//!   keyboard ([`keyboard_mark`]).

use egui::accesskit::Role;
use egui::{Event, Id, Key, Painter, Rect, Sense, Ui, UiBuilder, WidgetInfo};

use crate::window::group::{bring_into_view, keyboard_mark, pointer_acted_in};

/// Tiles to a row.
pub(crate) const COLUMNS: usize = 4;

/// One tile of a grid: its accessible name and where it is.
pub(crate) struct Tile<'a> {
    pub(crate) name: &'a str,
    pub(crate) rect: Rect,
}

/// How a tile is to be painted on this pass.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct TileLook {
    /// The tile is the chosen one, as passed in.
    pub(crate) chosen: bool,
    /// The cursor is on this tile and the grid has the focus from the
    /// keyboard: the focus ring is to be drawn round it.
    pub(crate) cursor_ring: bool,
}

/// Runs the grid `id` over `area` (the tiles and the room round them) for
/// one pass and has `paint` draw each tile; `chosen` indexes `tiles`, which
/// lie in rows of [`COLUMNS`]. Returns the index of a tile activated in
/// this pass (by a click, or Enter or Space on the cursor's tile), which
/// may be `chosen` itself. Never fails; with no tiles it returns `None`.
pub(crate) fn picture_grid(
    ui: &mut Ui,
    id: Id,
    area: Rect,
    label: &str,
    tiles: &[Tile<'_>],
    chosen: usize,
    mut paint: impl FnMut(&Painter, usize, &Tile<'_>, TileLook),
) -> Option<usize> {
    if tiles.is_empty() {
        return None;
    }
    let chosen = chosen.min(tiles.len() - 1);
    // Inside a scroll area the clip is its viewport.
    let view = ui.clip_rect();
    let had_focus = ui.ctx().memory(|memory| memory.had_focus_last_frame(id));
    let focused = ui.ctx().memory(|memory| memory.has_focus(id));
    let (keys, clicked) = members(ui, (id, area, label), tiles, focused);
    // Read after `members`: a forward Tab gives the focus while the grid's
    // scope registers there; Shift+Tab and an assistive client give it at
    // the pass's start, so this pass's keys then move from the chosen tile.
    let gained = ui.ctx().memory(|memory| memory.has_focus(id)) && !had_focus;
    let key = id.with("garim-grid-cursor");
    let stored = ui.data(|data| data.get_temp::<usize>(key));
    let start = clicked.unwrap_or_else(|| cursor_for(stored, chosen, tiles.len(), gained));
    let page = page_rows(tiles, view);
    let (cursor, stepped) = moved(start, &keys.moves, tiles.len(), page);
    let activated = clicked.or(keys.activate.then_some(cursor));
    ui.data_mut(|data| data.insert_temp(key, cursor));
    // Only the part of the grid in view takes the pointer.
    let pointer_inside = pointer_acted_in(ui, area.intersect(view));
    if pointer_inside && had_focus {
        ui.ctx().memory_mut(|memory| memory.request_focus(id));
    }
    let ring = keyboard_mark(ui, id, had_focus, pointer_inside, stepped);
    if stepped || gained {
        bring_into_view(ui, tiles[cursor].rect);
    }
    describe(
        ui,
        (id, visible_bounds(area, view), label),
        tiles,
        chosen,
        cursor,
    );
    for (index, tile) in tiles.iter().enumerate() {
        let look = TileLook {
            chosen: index == chosen,
            cursor_ring: ring && index == cursor,
        };
        paint(ui.painter(), index, tile, look);
    }
    activated
}

/// What the keys of this pass asked of a focused grid.
#[derive(Default)]
struct Keys {
    moves: Vec<Move>,
    activate: bool,
}

/// One cursor move.
#[derive(Clone, Copy)]
enum Move {
    Right,
    Left,
    Down,
    Up,
    PageDown,
    PageUp,
    Home,
    End,
}

impl Move {
    /// Where the cursor goes from `at` in a grid of `count` tiles whose
    /// view holds `page` whole rows; where it is when no tile lies there.
    /// A page past the end lands on the last tile, one past the start on
    /// the first.
    fn from(self, at: usize, count: usize, page: usize) -> usize {
        let jump = page.saturating_mul(COLUMNS);
        let target = match self {
            Move::Right if at % COLUMNS + 1 < COLUMNS => Some(at + 1),
            Move::Left if !at.is_multiple_of(COLUMNS) => Some(at - 1),
            Move::Down => Some(at + COLUMNS),
            Move::Up => at.checked_sub(COLUMNS),
            Move::PageDown => Some(at.saturating_add(jump).min(count - 1)),
            Move::PageUp => Some(at.saturating_sub(jump)),
            Move::Home => Some(0),
            Move::End => Some(count - 1),
            Move::Right | Move::Left => None,
        };
        target.filter(|&to| to < count).unwrap_or(at)
    }
}

/// The part of `area` in `view`, the list's bounds. `intersect` does not
/// check: a grid wholly out of view gives an inverted rectangle, so its
/// bounds become an empty one at the view's edge.
fn visible_bounds(area: Rect, view: Rect) -> Rect {
    let seen = area.intersect(view);
    if seen.is_positive() {
        seen
    } else {
        Rect::from_min_size(view.clamp(area.min), egui::Vec2::ZERO)
    }
}

/// Where the cursor starts this pass in a grid of `count` tiles: on the
/// `chosen` tile when the grid `gained` the focus or nothing is `stored`,
/// else on the stored tile (within the grid).
fn cursor_for(stored: Option<usize>, chosen: usize, count: usize, gained: bool) -> usize {
    match stored {
        Some(at) if !gained => at.min(count - 1),
        _ => chosen,
    }
}

/// Where `moves` take the cursor from `cursor` in a grid of `count` tiles
/// with `page` rows to a page, and whether there was any move (a move with
/// no tile there still counts: it keeps the ring and the view on the
/// cursor).
fn moved(cursor: usize, moves: &[Move], count: usize, page: usize) -> (usize, bool) {
    let to = moves
        .iter()
        .fold(cursor, |at, step| step.from(at, count, page));
    (to, !moves.is_empty())
}

/// The whole rows of `tiles` that `view` holds, at least one: a partly
/// shown row does not count, and the count does not change with the scroll
/// position. With no scroll area the view is the screen and a page is the
/// whole grid.
fn page_rows(tiles: &[Tile<'_>], view: Rect) -> usize {
    let tile = tiles[0].rect.height();
    let pitch = tiles
        .get(COLUMNS)
        .map_or(tile, |below| below.rect.top() - tiles[0].rect.top());
    if pitch <= 0.0 {
        return 1;
    }
    let gap = pitch - tile;
    // `as` saturates: a view of no height gives 0, raised to 1.
    (((view.height() + gap) / pitch).floor() as usize).clamp(1, tiles.len())
}

/// The grid's scope: the focusable list node and the tiles inside it, so
/// AccessKit makes them its children. Returns the keys of this pass (read
/// only while `focused`) and the tile a click chose, if any.
fn members(
    ui: &mut Ui,
    (id, area, label): (Id, Rect, &str),
    tiles: &[Tile<'_>],
    focused: bool,
) -> (Keys, Option<usize>) {
    let builder = UiBuilder::new()
        .scope_id(id)
        .max_rect(area)
        .sense(Sense::focusable_noninteractive())
        .accessibility_role(Role::ListBox)
        .accessibility_label(label);
    // `new_child`, not a scope: the caller has already allocated `area`.
    let mut scope = ui.new_child(builder);
    scope.expand_to_include_rect(area);
    let keys = if focused {
        keys(&scope)
    } else {
        Keys::default()
    };
    let mut clicked = None;
    for (index, tile) in tiles.iter().enumerate() {
        let response = scope.interact(tile.rect, tile_id(id, index), Sense::CLICK);
        if response.clicked() {
            clicked = Some(index);
        }
    }
    (keys, clicked)
}

/// The id of the tile at `index` of the grid `grid`.
fn tile_id(grid: Id, index: usize) -> Id {
    grid.with(("garim-grid-tile", index))
}

/// The plain moving keys of this pass, consumed, and egui's spatial move
/// cancelled when there was any; and whether Enter or Space was first
/// pressed. Nothing while a modal layer is above the grid.
fn keys(ui: &Ui) -> Keys {
    let layer = ui.layer_id();
    if !ui.ctx().memory(|memory| memory.allows_interaction(layer)) {
        return Keys::default();
    }
    let mut keys = Keys::default();
    ui.input_mut(|input| {
        input.events.retain(|event| {
            let Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if !modifiers.is_none() {
                return true;
            }
            let step = match key {
                Key::ArrowRight => Move::Right,
                Key::ArrowLeft => Move::Left,
                Key::ArrowDown => Move::Down,
                Key::ArrowUp => Move::Up,
                Key::PageDown => Move::PageDown,
                Key::PageUp => Move::PageUp,
                Key::Home => Move::Home,
                Key::End => Move::End,
                Key::Enter | Key::Space => {
                    keys.activate |= !repeat;
                    return false;
                }
                _ => return true,
            };
            keys.moves.push(step);
            false
        });
    });
    if !keys.moves.is_empty() {
        ui.ctx()
            .memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
    }
    keys
}

/// The list node, its bounds `area` (the part of the grid in view), and
/// its options for AccessKit.
fn describe(
    ui: &Ui,
    (id, area, label): (Id, Rect, &str),
    tiles: &[Tile<'_>],
    chosen: usize,
    cursor: usize,
) {
    for (index, tile) in tiles.iter().enumerate() {
        let tile_id = tile_id(id, index);
        if let Some(response) = ui.ctx().read_response(tile_id) {
            response.widget_info(|| WidgetInfo::labeled(Role::ListBoxOption, true, tile.name));
        }
        // `WidgetInfo::selected` would say "toggled"; an option is selected.
        ui.ctx().accesskit_node_builder(tile_id, |node| {
            node.set_selected(index == chosen);
        });
    }
    let active = tile_id(id, cursor).accesskit_id();
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_role(Role::ListBox);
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

#[cfg(test)]
mod tests;
