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
    // The first row's ends and the last row.
    tile_rect(0)
        .union(tile_rect(COLUMNS - 1))
        .union(tile_rect(NAMES.len() - 1))
        .expand(4.0)
}

/// A test window: one grid, what it returned, how each tile was asked to
/// look on the last pass, and whether a modal layer is shown above it.
struct Window {
    ctx: egui::Context,
    chosen: usize,
    returned: Vec<usize>,
    looks: Vec<TileLook>,
    modal: bool,
}

fn window(chosen: usize) -> Window {
    Window {
        ctx: themed(),
        chosen,
        returned: Vec::new(),
        looks: Vec::new(),
        modal: false,
    }
}

impl Window {
    fn draw(&mut self, ui: &mut Ui) {
        let tiles: Vec<Tile<'_>> = NAMES
            .iter()
            .enumerate()
            .map(|(index, name)| Tile {
                name,
                rect: tile_rect(index),
            })
            .collect();
        let mut looks = Vec::new();
        let paint = |_: &Painter, _: usize, _: &Tile<'_>, look: TileLook| looks.push(look);
        let picked = picture_grid(ui, grid_id(), area(), LABEL, &tiles, self.chosen, paint);
        self.looks = looks;
        if let Some(index) = picked {
            self.returned.push(index);
            self.chosen = index;
        }
        if self.modal {
            egui::Modal::new(Id::unique("test-modal")).show(ui.ctx(), |ui| ui.label("modal"));
        }
    }

    fn pass(&mut self, events: Vec<Event>) -> Tree {
        let ctx = self.ctx.clone();
        frame(&ctx, events, |ui| self.draw(ui))
    }

    fn click(&mut self, index: usize) -> Tree {
        let ctx = self.ctx.clone();
        click(&ctx, tile_rect(index).center(), |ui| self.draw(ui))
    }

    /// Focuses the grid from the keyboard: an empty pass, then Tab.
    fn focused(mut self) -> Window {
        self.pass(Vec::new());
        self.pass(key(Key::Tab));
        self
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
    for pressed in [Key::ArrowRight, Key::ArrowDown, Key::End, Key::Home] {
        assert_eq!(after(&mut window, pressed), [8], "{pressed:?}");
    }
    assert_eq!(after(&mut window, Key::ArrowUp), [4]);
}

#[test]
fn home_and_end_go_to_the_ends_of_the_row() {
    let mut window = window(5).focused();
    assert_eq!(after(&mut window, Key::Home), [4]);
    assert_eq!(after(&mut window, Key::End), [7]);
    assert_eq!(after(&mut window, Key::ArrowUp), [3]);
    assert_eq!(after(&mut window, Key::Home), [0]);
}

#[test]
fn arrows_move_the_cursor_and_choose_nothing() {
    let mut window = window(0).focused();
    for pressed in [Key::ArrowRight, Key::ArrowDown, Key::End, Key::Home] {
        window.pass(key(pressed));
    }
    assert_eq!(window.rings(), [4]);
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
