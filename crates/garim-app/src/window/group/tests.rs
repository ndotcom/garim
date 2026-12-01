// SPDX-License-Identifier: GPL-3.0-or-later
//! The group widget, headless: passes with key and pointer events, read
//! from the AccessKit tree, egui's focus and what each item was asked to
//! look like. No time, no sleep.

use super::*;
use crate::window::test_support::{Tree, bounds, click, frame, key, themed};
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Pos2, pos2, vec2};

const NAMES: [&str; 4] = ["One", "Two", "Three", "Four"];
const LABELS: [&str; 2] = ["First group", "Second group"];

/// The groups of a test window, one row each, and what each item was asked
/// to look like on the last pass.
struct Window {
    chosen: Vec<usize>,
    looks: Vec<(usize, usize, ItemLook)>,
    ctx: egui::Context,
}

fn window(groups: usize) -> Window {
    Window {
        chosen: vec![1; groups],
        looks: Vec::new(),
        ctx: themed(),
    }
}

fn group_id(index: usize) -> Id {
    Id::unique(("test-group", index))
}

fn item_rect(group: usize, index: usize) -> Rect {
    let top = 40.0 + 60.0 * group as f32;
    let left = 20.0 + 50.0 * index as f32;
    Rect::from_min_size(pos2(left, top), vec2(40.0, 30.0))
}

/// The track round a group's items, with 4 points of padding.
fn area(group: usize) -> Rect {
    item_rect(group, 0)
        .union(item_rect(group, NAMES.len() - 1))
        .expand(4.0)
}

impl Window {
    fn draw(&mut self, ui: &mut Ui) {
        self.looks.clear();
        for group_index in 0..self.chosen.len() {
            let items: Vec<Item<'_>> = NAMES
                .iter()
                .enumerate()
                .map(|(index, name)| Item {
                    name,
                    rect: item_rect(group_index, index),
                })
                .collect();
            let looks = &mut self.looks;
            let chosen = group(
                ui,
                group_id(group_index),
                area(group_index),
                LABELS[group_index],
                &items,
                self.chosen[group_index],
                |_, index, _, look| looks.push((group_index, index, look)),
            );
            if let Some(chosen) = chosen {
                self.chosen[group_index] = chosen;
            }
        }
    }

    fn pass(&mut self, events: Vec<Event>) -> Tree {
        let ctx = self.ctx.clone();
        frame(&ctx, events, |ui| self.draw(ui))
    }

    fn click(&mut self, at: Pos2) -> Tree {
        let ctx = self.ctx.clone();
        click(&ctx, at, |ui| self.draw(ui))
    }

    /// The items whose ring was asked for on the last pass.
    fn rings(&self) -> Vec<(usize, usize)> {
        self.looks
            .iter()
            .filter(|(_, _, look)| look.focus_ring)
            .map(|(group, index, _)| (*group, *index))
            .collect()
    }

    fn focused_group(&self) -> Option<usize> {
        let focused = self.ctx.memory(|memory| memory.focused())?;
        (0..self.chosen.len()).find(|index| group_id(*index) == focused)
    }
}

fn focused_label(tree: &Tree) -> Option<(Role, String)> {
    let node = tree.focus.as_ref()?;
    Some((node.role(), node.label()?.to_owned()))
}

fn arrow(key_: Key) -> Vec<Event> {
    key(key_)
}

/// A press and release of `key_` with `modifiers` held.
fn with(modifiers: egui::Modifiers, key_: Key) -> Vec<Event> {
    [true, false]
        .into_iter()
        .map(|pressed| Event::Key {
            key: key_,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        })
        .collect()
}

#[test]
fn a_modified_arrow_changes_nothing() {
    let mut window = window(1);
    window.pass(Vec::new());
    window.pass(key(Key::Tab));
    for modifiers in [egui::Modifiers::SHIFT, egui::Modifiers::ALT] {
        window.pass(with(modifiers, Key::ArrowRight));
        assert_eq!(window.chosen[0], 1, "{modifiers:?}");
    }
    // The control: a plain arrow still steps.
    window.pass(arrow(Key::ArrowRight));
    assert_eq!(window.chosen[0], 2);
}

#[test]
fn tab_reaches_the_group_once_and_the_chosen_item_is_its_active_descendant() {
    let mut window = window(2);
    window.pass(Vec::new());
    let tree = window.pass(key(Key::Tab));
    let focused = focused_label(&tree);
    assert_eq!(focused, Some((Role::RadioGroup, LABELS[0].to_owned())));
    let group = tree.focus.as_ref().expect("a focus");
    let active = group.active_descendant().expect("no active descendant");
    let item = tree.node(active).expect("the descendant is in the tree");
    assert_eq!(item.label(), Some(NAMES[1]));
    // One stop: the next Tab leaves for the next group, not an item.
    let tree = window.pass(key(Key::Tab));
    assert_eq!(window.focused_group(), Some(1));
    let focused = focused_label(&tree);
    assert_eq!(focused, Some((Role::RadioGroup, LABELS[1].to_owned())));
}

#[test]
fn right_and_down_choose_the_next_item_left_and_up_the_previous() {
    let mut window = window(1);
    window.pass(Vec::new());
    window.pass(key(Key::Tab));
    for (pressed, expected) in [
        (Key::ArrowRight, 2),
        (Key::ArrowDown, 3),
        (Key::ArrowLeft, 2),
        (Key::ArrowUp, 1),
    ] {
        window.pass(arrow(pressed));
        assert_eq!(window.chosen[0], expected, "{pressed:?}");
        assert_eq!(window.focused_group(), Some(0), "{pressed:?}");
    }
}

/// Two groups one above the other: egui's own spatial move would take an
/// arrow to the other group's nearest item if the group did not cancel it.
#[test]
fn an_arrow_on_the_pass_after_tab_stays_in_the_group() {
    for pressed in [
        Key::ArrowDown,
        Key::ArrowRight,
        Key::ArrowUp,
        Key::ArrowLeft,
    ] {
        let mut window = window(2);
        window.pass(Vec::new());
        window.pass(key(Key::Tab));
        window.pass(arrow(pressed));
        window.pass(Vec::new());
        assert_eq!(window.focused_group(), Some(0), "{pressed:?}");
        assert_eq!(window.chosen[1], 1, "{pressed:?}: the other group moved");
    }
}

#[test]
fn an_arrow_at_either_end_does_nothing() {
    let mut window = window(2);
    window.chosen[0] = NAMES.len() - 1;
    window.pass(Vec::new());
    window.pass(key(Key::Tab));
    for pressed in [Key::ArrowRight, Key::ArrowDown] {
        window.pass(arrow(pressed));
        window.pass(Vec::new());
        assert_eq!(window.chosen[0], NAMES.len() - 1, "{pressed:?}: wrapped");
        assert_eq!(window.focused_group(), Some(0), "{pressed:?}: focus left");
    }
    window.chosen[0] = 0;
    for pressed in [Key::ArrowLeft, Key::ArrowUp] {
        window.pass(arrow(pressed));
        window.pass(Vec::new());
        assert_eq!(window.chosen[0], 0, "{pressed:?}: wrapped");
        assert_eq!(window.focused_group(), Some(0), "{pressed:?}: focus left");
    }
}

#[test]
fn space_and_enter_change_nothing() {
    let mut window = window(1);
    window.pass(Vec::new());
    window.pass(key(Key::Tab));
    for pressed in [Key::Space, Key::Enter] {
        window.pass(key(pressed));
        assert_eq!(window.chosen[0], 1, "{pressed:?}");
        assert_eq!(window.focused_group(), Some(0), "{pressed:?}");
    }
}

fn items_of(tree: &Tree) -> Vec<&egui::accesskit::Node> {
    tree.nodes
        .iter()
        .filter(|node| node.role() == Role::RadioButton)
        .collect()
}

#[test]
fn exactly_one_item_is_toggled() {
    let mut window = window(1);
    for (chosen, name) in NAMES.iter().enumerate() {
        window.chosen[0] = chosen;
        let tree = window.pass(Vec::new());
        let toggled: Vec<_> = items_of(&tree)
            .iter()
            .filter(|node| node.toggled() == Some(Toggled::True))
            .map(|node| node.label().map(str::to_owned))
            .collect();
        assert_eq!(toggled, [Some((*name).to_owned())]);
        let untoggled = items_of(&tree)
            .iter()
            .filter(|node| node.toggled() == Some(Toggled::False))
            .count();
        assert_eq!(untoggled, NAMES.len() - 1);
    }
}

#[test]
fn items_are_radio_buttons_under_the_named_radio_group() {
    let mut window = window(1);
    let tree = window.pass(Vec::new());
    let group = tree.of_role(Role::RadioGroup).expect("no group node");
    assert_eq!(group.label(), Some(LABELS[0]));
    assert_eq!(bounds(group), area(0));
    let children: Vec<_> = group
        .children()
        .iter()
        .map(|id| tree.node(*id).expect("a child node"))
        .collect();
    let names: Vec<_> = children.iter().map(|node| node.label()).collect();
    assert_eq!(names, NAMES.map(Some));
    for (index, child) in children.iter().enumerate() {
        assert_eq!(child.role(), Role::RadioButton);
        assert_eq!(bounds(child), item_rect(0, index));
        assert!(!child.supports_action(egui::accesskit::Action::Focus));
    }
}

#[test]
fn a_click_chooses_an_item_and_draws_no_focus_ring() {
    let mut window = window(1);
    window.pass(Vec::new());
    window.click(item_rect(0, 3).center());
    assert_eq!(window.chosen[0], 3);
    assert!(window.rings().is_empty(), "{:?}", window.rings());
    window.pass(Vec::new());
    assert!(window.rings().is_empty(), "{:?}", window.rings());
}

#[test]
fn a_click_does_not_give_an_unfocused_group_focus() {
    let mut window = window(1);
    window.pass(Vec::new());
    window.click(item_rect(0, 2).center());
    window.pass(Vec::new());
    assert_eq!(window.focused_group(), None);
}

#[test]
fn a_click_while_the_group_has_focus_keeps_it_and_hides_the_ring() {
    let mut window = window(1);
    window.pass(Vec::new());
    window.pass(key(Key::Tab));
    assert_eq!(window.rings(), [(0, 1)]);
    window.click(item_rect(0, 3).center());
    assert_eq!(window.chosen[0], 3);
    assert_eq!(window.focused_group(), Some(0));
    assert!(window.rings().is_empty(), "{:?}", window.rings());
    window.pass(Vec::new());
    assert_eq!(window.focused_group(), Some(0));
    assert!(window.rings().is_empty(), "{:?}", window.rings());
    // A click on the track's padding, between items, clears it too.
    window.pass(arrow(Key::ArrowLeft));
    assert_eq!(window.rings(), [(0, 2)]);
    window.click(pos2(area(0).left() + 1.0, area(0).center().y));
    assert_eq!(window.focused_group(), Some(0));
    assert!(window.rings().is_empty(), "{:?}", window.rings());
}

#[test]
fn an_arrow_after_a_click_shows_the_ring_again() {
    let mut window = window(1);
    window.pass(Vec::new());
    window.pass(key(Key::Tab));
    window.click(item_rect(0, 0).center());
    assert!(window.rings().is_empty());
    window.pass(arrow(Key::ArrowRight));
    assert_eq!(window.rings(), [(0, 1)]);
    window.pass(Vec::new());
    assert_eq!(window.rings(), [(0, 1)]);
}

#[test]
fn tab_into_the_group_shows_the_ring_in_that_pass_and_the_next() {
    let mut window = window(1);
    window.pass(Vec::new());
    assert!(window.rings().is_empty());
    window.pass(key(Key::Tab));
    assert_eq!(window.rings(), [(0, 1)]);
    window.pass(Vec::new());
    assert_eq!(window.rings(), [(0, 1)]);
}

#[test]
fn the_focus_ring_shows_only_while_the_group_has_focus_from_the_keyboard() {
    let mut window = window(2);
    window.pass(Vec::new());
    window.pass(key(Key::Tab));
    assert_eq!(window.rings(), [(0, 1)]);
    // Focus moves on: the ring follows it to the other group.
    window.pass(key(Key::Tab));
    window.pass(Vec::new());
    assert_eq!(window.rings(), [(1, 1)]);
    // Escape drops egui's focus: no ring anywhere.
    window.pass(key(Key::Escape));
    window.pass(Vec::new());
    assert!(window.rings().is_empty(), "{:?}", window.rings());
}

#[test]
fn two_groups_are_two_tab_stops_in_order() {
    let mut window = window(2);
    window.pass(Vec::new());
    let mut seen = Vec::new();
    for _ in 0..2 {
        let tree = window.pass(key(Key::Tab));
        window.pass(Vec::new());
        seen.push(focused_label(&tree).map(|(_, label)| label));
    }
    assert_eq!(seen, LABELS.map(|label| Some(label.to_owned())));
    let tree = window.pass(Vec::new());
    assert_eq!(
        tree.nodes
            .iter()
            .filter(|n| n.role() == Role::RadioGroup)
            .count(),
        2
    );
}

#[test]
fn the_ring_is_round_the_item_two_points_out() {
    let ctx = themed();
    let palette = crate::theme::tokens::palette(egui::Theme::Light);
    let item = item_rect(0, 0);
    let tree = frame(&ctx, Vec::new(), |ui| {
        focus_ring(ui.painter(), item, 15.0, palette)
    });
    let rings: Vec<_> = tree
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(rect) => Some(rect.clone()),
            _ => None,
        })
        .collect();
    let [ring] = &rings[..] else {
        panic!("not one ring: {rings:?}");
    };
    assert_eq!(ring.stroke.color, palette.stroke_focus_ring.color32());
    assert_eq!(ring.stroke.width, 2.0);
    assert_eq!(ring.stroke_kind, egui::StrokeKind::Outside);
    assert_eq!(ring.rect, item.expand(2.0));
}
