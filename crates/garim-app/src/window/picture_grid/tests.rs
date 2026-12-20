// SPDX-License-Identifier: GPL-3.0-or-later
//! The picture grid, headless: passes with key and pointer events, read
//! from the AccessKit tree, egui's focus and what each tile was asked to
//! look like. No time, no sleep.

use super::*;
use crate::window::test_support::{Tree, bounds, click, frame, key, themed};
use egui::accesskit::Role;
use egui::{Event, Key, pos2, vec2};

const NAMES: [&str; 9] = [
    "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine",
];
/// Six rows, for the grid inside a scroll area.
const MANY: [&str; 24] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17",
    "18", "19", "20", "21", "22", "23", "24",
];
const LABEL: &str = "Pictures";

fn grid_id() -> Id {
    Id::unique("test-picture-grid")
}

/// Four tiles to a row, 40 × 30 with 10 between.
fn tile_rect(index: usize) -> Rect {
    let (column, row) = (index % COLUMNS, index / COLUMNS);
    let min = pos2(20.0 + 50.0 * column as f32, 40.0 + 40.0 * row as f32);
    Rect::from_min_size(min, vec2(40.0, 30.0))
}

fn area() -> Rect {
    area_of(NAMES.len())
}

/// The first row's ends and the last row of `count` tiles, with room for
/// the ring.
fn area_of(count: usize) -> Rect {
    tile_rect(0)
        .union(tile_rect(COLUMNS - 1))
        .union(tile_rect(count - 1))
        .expand(4.0)
}

/// A test window: one grid, what it returned, how each tile was asked to
/// look on the last pass, and whether a modal layer is shown above it.
/// With a `viewport`, the grid holds [`MANY`] tiles inside a vertical
/// scroll area of that height, between a focusable widget before it and
/// one after it; `shift` is where the content's origin was on the last
/// pass (the tiles are laid out from it), `offset` the area's scroll and
/// `view` where the area showed its content; `keys_left` the key presses
/// still in the pass's input after the grid ran (those it did not take).
struct Window {
    ctx: egui::Context,
    chosen: usize,
    returned: Vec<usize>,
    looks: Vec<TileLook>,
    modal: bool,
    viewport: Option<f32>,
    shift: egui::Vec2,
    offset: f32,
    view: Rect,
    keys_left: Vec<Key>,
}

fn window(chosen: usize) -> Window {
    Window {
        ctx: themed(),
        chosen,
        returned: Vec::new(),
        looks: Vec::new(),
        modal: false,
        viewport: None,
        shift: egui::Vec2::ZERO,
        offset: 0.0,
        view: Rect::NOTHING,
        keys_left: Vec::new(),
    }
}

/// A window whose grid of [`MANY`] tiles scrolls in an area `height` high.
fn scrolled(chosen: usize, height: f32) -> Window {
    Window {
        viewport: Some(height),
        ..window(chosen)
    }
}

impl Window {
    fn draw(&mut self, ui: &mut Ui) {
        match self.viewport {
            None => self.draw_grid(ui, &NAMES),
            Some(height) => self.draw_scrolled(ui, height),
        }
        self.keys_left = ui.input(|input| {
            input
                .events
                .iter()
                .filter_map(|event| match event {
                    Event::Key {
                        key, pressed: true, ..
                    } => Some(*key),
                    _ => None,
                })
                .collect()
        });
        if self.modal {
            egui::Modal::new(Id::unique("test-modal")).show(ui.ctx(), |ui| ui.label("modal"));
        }
    }

    fn draw_scrolled(&mut self, ui: &mut Ui, height: f32) {
        let _ = ui.button("Before");
        let output = egui::ScrollArea::vertical()
            .max_height(height)
            .auto_shrink([false; 2])
            .animated(false)
            .show(ui, |ui| {
                self.shift = ui.max_rect().min.to_vec2();
                ui.allocate_space(vec2(ui.available_width(), area_of(MANY.len()).max.y));
                self.draw_grid(ui, &MANY);
            });
        self.offset = output.state.clamped_offset().y;
        self.view = output.inner_rect;
        let _ = ui.button("After");
    }

    fn draw_grid(&mut self, ui: &mut Ui, names: &[&str]) {
        let tiles: Vec<Tile<'_>> = names
            .iter()
            .enumerate()
            .map(|(index, name)| Tile {
                name,
                rect: self.tile(index),
            })
            .collect();
        let area = area_of(names.len()).translate(self.shift);
        let mut looks = Vec::new();
        let paint = |_: &Painter, _: usize, _: &Tile<'_>, look: TileLook| looks.push(look);
        let picked = picture_grid(ui, grid_id(), area, LABEL, &tiles, self.chosen, paint);
        self.looks = looks;
        if let Some(index) = picked {
            self.returned.push(index);
            self.chosen = index;
        }
    }

    /// Where the tile at `index` was on the last pass.
    fn tile(&self, index: usize) -> Rect {
        tile_rect(index).translate(self.shift)
    }

    fn pass(&mut self, events: Vec<Event>) -> Tree {
        let ctx = self.ctx.clone();
        frame(&ctx, events, |ui| self.draw(ui))
    }

    fn click(&mut self, index: usize) -> Tree {
        let ctx = self.ctx.clone();
        let at = self.tile(index).center();
        click(&ctx, at, |ui| self.draw(ui))
    }

    /// Focuses the grid from the keyboard: an empty pass, then Tab until
    /// the grid has the focus (once without a viewport, twice with one).
    fn focused(mut self) -> Window {
        self.pass(Vec::new());
        for _ in 0..3 {
            self.pass(key(Key::Tab));
            if self.has_focus() {
                return self;
            }
        }
        panic!("Tab never reached the grid");
    }

    /// The tiles whose ring was asked for on the last pass.
    fn rings(&self) -> Vec<usize> {
        (0..self.looks.len())
            .filter(|index| self.looks[*index].cursor_ring)
            .collect()
    }

    fn has_focus(&self) -> bool {
        self.ctx.memory(|memory| memory.has_focus(grid_id()))
    }
}

/// The tile the cursor is on, as the ring shows it, after `pressed`.
fn after(window: &mut Window, pressed: Key) -> Vec<usize> {
    window.pass(key(pressed));
    window.rings()
}

#[test]
fn tab_reaches_the_grid_once_with_the_cursor_on_the_chosen_tile() {
    let mut window = window(6).focused();
    assert!(window.has_focus());
    assert_eq!(window.rings(), [6]);
    let tree = window.pass(Vec::new());
    let grid = tree.focus.as_ref().expect("a focus");
    assert_eq!(grid.role(), Role::ListBox);
    let active = grid.active_descendant().expect("no active descendant");
    assert_eq!(
        tree.node(active).and_then(|node| node.label()),
        Some(NAMES[6])
    );
}

#[test]
fn arrows_move_in_two_dimensions_without_wrap() {
    let mut window = window(0).focused();
    for (pressed, expected) in [
        (Key::ArrowRight, 1),
        (Key::ArrowDown, 5),
        (Key::ArrowLeft, 4),
        (Key::ArrowLeft, 4),
        (Key::ArrowUp, 0),
        (Key::ArrowUp, 0),
        (Key::ArrowRight, 1),
        (Key::ArrowRight, 2),
        (Key::ArrowRight, 3),
        (Key::ArrowRight, 3),
    ] {
        assert_eq!(after(&mut window, pressed), [expected], "{pressed:?}");
        assert!(window.has_focus(), "{pressed:?}: focus left");
    }
}

/// Nine tiles: the last row holds one, under the first column.
#[test]
fn the_last_row_has_one_tile() {
    let mut window = window(5).focused();
    assert_eq!(after(&mut window, Key::ArrowDown), [5], "no tile under 5");
    assert_eq!(after(&mut window, Key::ArrowLeft), [4]);
    assert_eq!(after(&mut window, Key::ArrowDown), [8]);
    for pressed in [Key::ArrowRight, Key::ArrowDown, Key::End] {
        assert_eq!(after(&mut window, pressed), [8], "{pressed:?}");
    }
    assert_eq!(after(&mut window, Key::ArrowUp), [4]);
}

/// Home and End go to the first and the last tile of the grid, and the
/// area follows them.
#[test]
fn home_goes_to_the_first_tile_and_end_to_the_last() {
    let mut window = window(5).focused();
    assert_eq!(after(&mut window, Key::End), [8]);
    assert_eq!(after(&mut window, Key::Home), [0]);
    assert_eq!(after(&mut window, Key::Home), [0]);
    let mut window = scrolled(5, TWO_ROWS).focused();
    // The last row (240..270) at the view's lower edge: the content's end,
    // 274 - 90.
    assert_eq!(paged(&mut window, Key::End), (vec![MANY.len() - 1], 184.0));
    // The first row (40..70) with egui's spacing above it: 40 - 8.
    assert_eq!(paged(&mut window, Key::Home), (vec![0], 32.0));
}

#[test]
fn arrows_move_the_cursor_and_choose_nothing() {
    let mut window = window(0).focused();
    for pressed in [Key::ArrowRight, Key::ArrowDown] {
        window.pass(key(pressed));
    }
    assert_eq!(window.rings(), [5]);
    assert!(window.returned.is_empty(), "{:?}", window.returned);
    assert_eq!(window.chosen, 0);
}

/// A first press chooses the cursor's tile; a held key's repeats do not
/// (egui marks a press of a key already down as a repeat).
#[test]
fn enter_and_space_choose_the_cursor_tile_once() {
    for pressed in [Key::Enter, Key::Space] {
        let mut window = window(0).focused();
        window.pass(key(Key::ArrowRight));
        let down = Event::Key {
            key: pressed,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        window.pass(vec![down.clone()]);
        assert_eq!(window.returned, [1], "{pressed:?}");
        window.pass(key(Key::ArrowRight));
        window.pass(vec![down]);
        assert_eq!(window.returned, [1], "{pressed:?}: a repeat chose");
    }
}

#[test]
fn a_click_chooses_the_tile_and_moves_the_cursor_there() {
    let mut window = window(0).focused();
    window.click(7);
    assert_eq!(window.returned, [7]);
    assert!(window.has_focus(), "the click took the focus away");
    assert_eq!(after(&mut window, Key::ArrowLeft), [6]);
}

#[test]
fn a_click_does_not_give_an_unfocused_grid_focus() {
    let mut window = window(0);
    window.pass(Vec::new());
    window.click(3);
    assert_eq!(window.returned, [3]);
    assert!(!window.has_focus());
    assert!(window.rings().is_empty());
}

#[test]
fn the_grid_is_a_named_list_box_of_options_with_the_chosen_one_selected() {
    let mut window = window(2);
    let tree = window.pass(Vec::new());
    let grid = tree.of_role(Role::ListBox).expect("no list box");
    assert_eq!(grid.label(), Some(LABEL));
    assert_eq!(bounds(grid), area());
    let options: Vec<_> = grid
        .children()
        .iter()
        .map(|id| tree.node(*id).expect("a child node"))
        .collect();
    let names: Vec<_> = options.iter().map(|node| node.label()).collect();
    assert_eq!(names, NAMES.map(Some));
    for (index, option) in options.iter().enumerate() {
        assert_eq!(option.role(), Role::ListBoxOption);
        assert_eq!(bounds(option), tile_rect(index));
        assert_eq!(option.is_selected(), Some(index == 2), "{index}");
        assert!(!option.supports_action(egui::accesskit::Action::Focus));
    }
}

#[test]
fn the_active_descendant_follows_the_cursor() {
    let mut window = window(2).focused();
    window.pass(key(Key::ArrowDown));
    let tree = window.pass(Vec::new());
    let grid = tree.of_role(Role::ListBox).expect("no list box");
    let active = grid.active_descendant().expect("no active descendant");
    assert_eq!(
        tree.node(active).and_then(|node| node.label()),
        Some(NAMES[6])
    );
    let selected: Vec<_> = tree
        .nodes
        .iter()
        .filter(|node| node.is_selected() == Some(true))
        .filter_map(|node| node.label())
        .collect();
    assert_eq!(selected, [NAMES[2]], "the cursor is not the choice");
}

#[test]
fn the_chosen_tile_alone_looks_chosen() {
    let mut window = window(4);
    window.pass(Vec::new());
    let chosen: Vec<_> = (0..9).filter(|i| window.looks[*i].chosen).collect();
    assert_eq!(chosen, [4]);
    assert!(window.rings().is_empty(), "a ring without the focus");
}

#[test]
fn nothing_happens_under_a_modal_layer() {
    let mut window = window(0).focused();
    window.modal = true;
    window.pass(Vec::new());
    // egui moves the focus off the grid when the modal opens; given back,
    // the grid's own check of the layer is what must stop the keys.
    for pressed in [Key::ArrowRight, Key::ArrowDown, Key::Enter, Key::Space] {
        window
            .ctx
            .memory_mut(|memory| memory.request_focus(grid_id()));
        assert!(window.has_focus(), "the grid has no focus");
        window.pass(key(pressed));
    }
    assert!(window.returned.is_empty(), "{:?}", window.returned);
    window.modal = false;
    window.pass(Vec::new());
    assert!(
        window.rings().iter().all(|at| *at == 0),
        "{:?}",
        window.rings()
    );
}

/// Two whole rows and part of a third in view (rows 40 apart, 30 high).
const TWO_ROWS: f32 = 90.0;
/// Three whole rows and part of a fourth.
const THREE_ROWS: f32 = 130.0;

/// In a scroll area the list node's bounds are the part of the grid in
/// view, not the whole grid.
#[test]
fn the_list_nodes_bounds_are_the_visible_part() {
    let mut window = scrolled(0, TWO_ROWS);
    window.pass(Vec::new());
    let tree = window.pass(Vec::new());
    let grid = tree.of_role(Role::ListBox).expect("no list box");
    let whole = area_of(MANY.len()).translate(window.shift);
    assert!(
        whole.bottom() > window.view.bottom(),
        "premise: all in view"
    );
    assert_eq!(bounds(grid), whole.intersect(window.view));
}

/// A press under the area, where a tile cut off by its edge lies, is not
/// the grid's: it does not take the keyboard's ring away, and its release
/// chooses nothing. (The release, a click outside the focused grid, takes
/// the focus: egui's own rule, `SurrenderFocusOn::Clicks`.)
#[test]
fn a_press_below_the_scroll_area_over_a_clipped_row_does_not_count_as_inside_the_grid() {
    let mut window = scrolled(0, TWO_ROWS).focused();
    let hidden = 3 * COLUMNS;
    assert_eq!(window.rings(), [0]);
    let at = window.tile(hidden).center();
    assert!(window.tile(hidden).top() > window.view.bottom(), "premise");
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    window.pass(vec![Event::PointerMoved(at)]);
    window.pass(vec![button(true)]);
    assert_eq!(window.rings(), [0], "the ring was taken away");
    window.pass(vec![button(false)]);
    assert!(window.returned.is_empty(), "{:?}", window.returned);
}

/// The tile the ring is on and the area's scroll after `pressed` and one
/// more pass.
fn paged(window: &mut Window, pressed: Key) -> (Vec<usize>, f32) {
    window.pass(key(pressed));
    window.pass(Vec::new());
    (window.rings(), window.offset)
}

// The offsets below are egui's least scroll to a tile out of view: its far
// edge and `item_spacing` (8) brought to the view's edge, or its near edge
// when that is less (`scroll_area.rs:1236-1239`). Rows lie 40 apart from
// 40, 30 high; the content is 274 high.

/// Page Down moves the cursor down by the whole rows in view, keeping the
/// column, and the area follows.
#[test]
fn page_down_moves_by_the_visible_rows() {
    // From tile 1: two rows down is row 2 (120..150), three is row 3
    // (160..190); either way 150 + 8 - 90 = 190 + 8 - 130 = 68.
    for (height, rows) in [(TWO_ROWS, 2), (THREE_ROWS, 3)] {
        let mut window = scrolled(1, height).focused();
        let (rings, offset) = paged(&mut window, Key::PageDown);
        assert_eq!(rings, [1 + rows * COLUMNS], "{height}");
        assert_eq!(offset, 68.0, "{height}");
    }
}

/// Page Up moves the cursor up by the whole rows in view, keeping the
/// column, and the area follows.
#[test]
fn page_up_moves_by_the_visible_rows() {
    // Two rows: down to 9 (68), to 17 (row 4, 200..230: 230 + 8 - 158 =
    // 80, offset 148), up to 9 (row 2: 148 - 120 + 8 = 36 up, 112).
    // Three rows: down to 13 (68), past the end to 23 (row 5, 240..270:
    // 80 more, clamped to the end, 274 - 130 = 144), up to 11 (row 2:
    // 144 - 120 + 8 = 32 up, 112).
    for (height, ups) in [(TWO_ROWS, 9), (THREE_ROWS, 11)] {
        let mut window = scrolled(1, height).focused();
        paged(&mut window, Key::PageDown);
        paged(&mut window, Key::PageDown);
        let (rings, offset) = paged(&mut window, Key::PageUp);
        assert_eq!(rings, [ups], "{height}");
        assert_eq!(offset, 112.0, "{height}");
    }
}

/// An area lower than a row still pages: by one row.
#[test]
fn a_page_key_in_an_area_shorter_than_a_row_moves_one_row() {
    let mut window = scrolled(1, 20.0).focused();
    assert_eq!(paged(&mut window, Key::PageDown).0, [1 + COLUMNS]);
    assert_eq!(paged(&mut window, Key::PageDown).0, [1 + 2 * COLUMNS]);
    assert_eq!(paged(&mut window, Key::PageUp).0, [1 + COLUMNS]);
}

/// A page past the end lands on the last tile whatever the column, and
/// one past the start on the first. Nine tiles with no scroll area: the
/// whole grid is one page, and the last row has only the first column.
#[test]
fn a_page_past_the_end_lands_on_the_last_tile_and_past_the_start_on_the_first() {
    for from in [5, 4] {
        let mut window = window(from).focused();
        assert_eq!(after(&mut window, Key::PageDown), [8], "from {from}");
        assert_eq!(after(&mut window, Key::PageUp), [0], "from {from}");
    }
    // Two rows from 18 would be 26, past the 24 tiles (the last row full).
    let mut window = scrolled(18, TWO_ROWS).focused();
    assert_eq!(after(&mut window, Key::PageDown), [MANY.len() - 1]);
}

/// A page is the rows the view holds, at the top of the content (where the
/// room above the first row is in view) as in its middle.
#[test]
fn the_page_rows_do_not_change_with_the_scroll_position() {
    let mut window = scrolled(1, TWO_ROWS).focused();
    assert_eq!(paged(&mut window, Key::PageDown), (vec![9], 68.0));
    // Row 3 (160..190) brought in: 190 + 8 - 158 = 40 more.
    assert_eq!(paged(&mut window, Key::ArrowDown), (vec![13], 108.0));
    assert_eq!(paged(&mut window, Key::PageDown).0, [21]);
}

/// Shift+Tab, pressed and released in one pass.
fn shift_tab() -> Vec<Event> {
    [true, false]
        .into_iter()
        .map(|pressed| Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        })
        .collect()
}

impl Window {
    /// Whether the tile at `index` lies whole in the area's view.
    fn in_view(&self, index: usize) -> bool {
        self.view.contains_rect(self.tile(index))
    }
}

/// Tab from the widget before the grid brings the chosen tile, out of
/// view, into view.
#[test]
fn tab_into_a_grid_scrolled_away_brings_the_chosen_tile_into_view() {
    let chosen = MANY.len() - 4;
    let mut window = scrolled(chosen, TWO_ROWS);
    window.pass(Vec::new());
    assert!(!window.in_view(chosen), "premise");
    let mut window = window.focused();
    window.pass(Vec::new());
    assert_eq!(window.rings(), [chosen]);
    assert!(
        window.in_view(chosen),
        "{:?} {:?}",
        window.tile(chosen),
        window.view
    );
}

/// Arrows move the cursor without choosing; Tab away and Tab back puts it
/// on the chosen tile again.
#[test]
fn tab_back_into_the_grid_after_a_move_puts_the_cursor_on_the_chosen_tile() {
    let mut window = scrolled(0, TWO_ROWS).focused();
    window.pass(key(Key::ArrowRight));
    assert_eq!(window.rings(), [1]);
    // To the widget after the grid, round to the one before, and in.
    window.pass(key(Key::Tab));
    assert!(!window.has_focus(), "premise: the focus left");
    for _ in 0..4 {
        window.pass(key(Key::Tab));
        if window.has_focus() {
            break;
        }
    }
    assert!(window.has_focus(), "Tab did not come back");
    window.pass(Vec::new());
    assert_eq!(window.rings(), [0]);
}

/// Shift+Tab from the widget after the grid brings the chosen tile into
/// view.
#[test]
fn shift_tab_into_the_grid_brings_the_chosen_tile_into_view() {
    let chosen = MANY.len() - 4;
    let mut window = scrolled(chosen, TWO_ROWS);
    window.pass(Vec::new());
    // With nothing focused Shift+Tab goes to the last widget, then back.
    window.pass(shift_tab());
    window.pass(shift_tab());
    window.pass(Vec::new());
    assert!(window.has_focus(), "Shift+Tab did not reach the grid");
    window.pass(Vec::new());
    assert_eq!(window.rings(), [chosen]);
    assert!(
        window.in_view(chosen),
        "{:?} {:?}",
        window.tile(chosen),
        window.view
    );
}

/// Shift+Tab gives the focus at the start of the next pass, so a key of
/// that pass is read: it moves from the chosen tile, not from where the
/// cursor was left.
#[test]
fn a_key_in_the_pass_that_brings_the_focus_by_shift_tab_moves_from_the_chosen_tile() {
    let mut window = scrolled(4, TWO_ROWS).focused();
    window.pass(key(Key::ArrowDown));
    assert_eq!(window.rings(), [8]);
    window.pass(key(Key::Tab));
    assert!(!window.has_focus(), "premise: the focus left");
    window.pass(shift_tab());
    window.pass(key(Key::ArrowRight));
    assert_eq!(window.rings(), [5]);
}

/// The cursor's rule: the chosen tile when the grid gains the focus or
/// nothing is stored, else the stored cursor within the grid.
#[test]
fn the_cursor_is_the_chosen_tile_on_a_gain_or_with_none_stored() {
    assert_eq!(cursor_for(None, 3, 9, false), 3);
    assert_eq!(cursor_for(Some(5), 3, 9, false), 5);
    assert_eq!(cursor_for(Some(5), 3, 9, true), 3);
    assert_eq!(cursor_for(Some(20), 3, 9, false), 8);
}

const EVERY_MOVE: [Move; 8] = [
    Move::Right,
    Move::Left,
    Move::Down,
    Move::Up,
    Move::PageDown,
    Move::PageUp,
    Move::Home,
    Move::End,
];

/// In a grid of one tile every move stays on it.
#[test]
fn every_move_in_a_grid_of_one_stays_on_its_tile() {
    for step in EVERY_MOVE {
        assert_eq!(step.from(0, 1, 1), 0);
    }
}

/// A page as large as `usize` allows does not overflow: it lands on the
/// ends.
#[test]
fn a_page_of_any_size_lands_on_the_ends_without_overflow() {
    assert_eq!(Move::PageDown.from(5, 24, usize::MAX), 23);
    assert_eq!(Move::PageUp.from(5, 24, usize::MAX), 0);
}

#[test]
fn a_step_to_a_tile_below_the_visible_area_scrolls_it_into_view() {
    let mut window = scrolled(1, TWO_ROWS).focused();
    window.pass(key(Key::ArrowDown));
    window.pass(key(Key::ArrowDown));
    window.pass(Vec::new());
    assert_eq!(window.rings(), [9]);
    assert!(window.in_view(9), "{:?} {:?}", window.tile(9), window.view);
}

/// The tile stepped to is in view and more than 12 points from the view's
/// edges (egui leaves 8 past a scroll target): nothing scrolls.
#[test]
fn a_step_to_a_visible_tile_scrolls_nothing() {
    let mut window = scrolled(1, THREE_ROWS).focused();
    // Row 1 (80..110) in a view of 130.
    assert_eq!(paged(&mut window, Key::ArrowDown), (vec![5], 0.0));
}

/// A tile cut by the area's lower edge is chosen by a click on its part in
/// view; a click on its place under the area chooses nothing.
#[test]
fn a_click_on_a_tile_cut_by_the_areas_edge_chooses_it_and_a_click_outside_the_area_on_a_clipped_tiles_place_does_not()
 {
    let mut window = scrolled(0, TWO_ROWS);
    window.pass(Vec::new());
    let cut = COLUMNS + 1;
    let tile = window.tile(cut);
    assert!(tile.top() < window.view.bottom() && tile.bottom() > window.view.bottom());
    let ctx = window.ctx.clone();
    let below = egui::pos2(tile.center().x, tile.bottom() - 2.0);
    click(&ctx, below, |ui| window.draw(ui));
    assert!(window.returned.is_empty(), "{:?}", window.returned);
    let inside = egui::pos2(tile.center().x, tile.top() + 2.0);
    click(&ctx, inside, |ui| window.draw(ui));
    assert_eq!(window.returned, [cut]);
}

#[test]
fn a_tile_scrolled_out_of_view_is_still_an_option_of_the_list() {
    let mut window = scrolled(0, TWO_ROWS);
    window.pass(Vec::new());
    let tree = window.pass(Vec::new());
    assert!(!window.in_view(MANY.len() - 1), "premise");
    let grid = tree.of_role(Role::ListBox).expect("no list box");
    let names: Vec<_> = grid
        .children()
        .iter()
        .filter_map(|id| tree.node(*id).and_then(|node| node.label()))
        .collect();
    assert_eq!(names, MANY);
}

#[test]
fn no_page_home_or_end_key_chooses_a_tile() {
    let mut window = scrolled(5, TWO_ROWS).focused();
    for pressed in [Key::PageDown, Key::PageUp, Key::End, Key::Home] {
        window.pass(key(pressed));
    }
    assert!(window.returned.is_empty(), "{:?}", window.returned);
    assert_eq!(window.chosen, 5);
}

/// A view exactly two rows and the gap between them high (30 + 10 + 30)
/// holds two whole rows: the page counts the gap under the last row as the
/// view's (`floor((view + gap) / pitch)`). Dividing the view alone by the
/// pitch gives one row here, and the same as this rule at every other
/// height the tests use (90, 130 and 20 over 40).
#[test]
fn a_view_of_exactly_two_rows_pages_by_two() {
    let mut window = scrolled(1, 70.0).focused();
    assert_eq!(paged(&mut window, Key::PageDown).0, [1 + 2 * COLUMNS]);
}

/// Shift+Page Down on the focused grid moves no cursor and is left in the
/// input for others; the control, a plain Page Down, moves and is taken.
#[test]
fn a_page_key_with_a_modifier_is_left_alone() {
    let mut window = scrolled(1, TWO_ROWS).focused();
    let shifted = [true, false]
        .into_iter()
        .map(|pressed| Event::Key {
            key: Key::PageDown,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        })
        .collect();
    window.pass(shifted);
    assert!(window.keys_left.contains(&Key::PageDown), "taken");
    window.pass(Vec::new());
    assert_eq!(window.rings(), [1]);
    window.pass(key(Key::PageDown));
    assert!(!window.keys_left.contains(&Key::PageDown), "control: left");
    assert_eq!(window.rings(), [1 + 2 * COLUMNS], "control: no move");
}
