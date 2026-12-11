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
    /// `Some`: the groups run through [`group_asking`] with these items
    /// asking first; `None`: through [`group`].
    asks: Option<[bool; 4]>,
    /// `Some`: the groups run through [`group_enabled`] with these items
    /// enabled (and `asks`, or nothing, asking first).
    enabled: Option<[bool; 4]>,
    /// Every index a group returned, by group, in order.
    returned: Vec<(usize, usize)>,
    /// `Some`: the groups run through [`group_asking_holed`] with this hole
    /// under their items, their area grown to include it.
    hole: Option<f32>,
}

fn window(groups: usize) -> Window {
    Window {
        chosen: vec![1; groups],
        looks: Vec::new(),
        ctx: themed(),
        asks: None,
        enabled: None,
        returned: Vec::new(),
        hole: None,
    }
}

/// A window whose groups run through [`group_asking_holed`] with a hole
/// `height` high directly under their items' track.
fn holed(groups: usize, height: f32) -> Window {
    Window {
        hole: Some(height),
        ..window(groups)
    }
}

/// The hole of group `group` in a [`holed`] window: full width, directly
/// under the track.
fn hole_of(group: usize, height: f32) -> Rect {
    let track = area(group);
    Rect::from_min_max(
        track.left_bottom(),
        track.right_bottom() + vec2(0.0, height),
    )
}

/// A window whose groups run through [`group_enabled`] with `enabled`.
fn enabling(groups: usize, enabled: [bool; 4]) -> Window {
    Window {
        enabled: Some(enabled),
        ..window(groups)
    }
}

/// A window whose groups run through [`group_asking`] with `asks`.
fn asking(groups: usize, asks: [bool; 4]) -> Window {
    Window {
        asks: Some(asks),
        ..window(groups)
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
            let id = group_id(group_index);
            let label = LABELS[group_index];
            let (area, now) = (area(group_index), self.chosen[group_index]);
            let paint = |_: &Painter, index, _: &Item<'_>, look| {
                looks.push((group_index, index, look));
            };
            let asks = self.asks;
            let chosen = match (self.hole, asks, self.enabled) {
                (Some(height), _, _) => {
                    let hole = hole_of(group_index, height);
                    let area = area.union(hole);
                    let none = |_: usize| false;
                    group_asking_holed(ui, id, area, &[hole], label, &items, now, none, paint)
                }
                (None, _, Some(enabled)) => {
                    let asks_first = |at: usize| asks.is_some_and(|asks| asks[at]);
                    let on = |at: usize| enabled[at];
                    group_enabled(ui, id, area, label, &items, now, asks_first, on, paint)
                }
                (None, None, None) => group(ui, id, area, label, &items, now, paint),
                (None, Some(asks), None) => {
                    group_asking(ui, id, area, label, &items, now, |at| asks[at], paint)
                }
            };
            if let Some(chosen) = chosen {
                self.returned.push((group_index, chosen));
                // An item that asks first is the caller's to confirm.
                if !self.asks.is_some_and(|asks| asks[chosen]) {
                    self.chosen[group_index] = chosen;
                }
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

/// The items painted as chosen on the last pass, by group and item.
fn chosen_looks(window: &Window) -> Vec<(usize, usize)> {
    window
        .looks
        .iter()
        .filter(|(_, _, look)| look.chosen)
        .map(|(group, index, _)| (*group, *index))
        .collect()
}

/// The names of the toggled items in `tree`.
fn toggled_names(tree: &Tree) -> Vec<String> {
    items_of(tree)
        .iter()
        .filter(|node| node.toggled() == Some(Toggled::True))
        .filter_map(|node| node.label().map(str::to_owned))
        .collect()
}

type Step = Box<dyn Fn(&mut Window) -> Tree>;

/// The same input through `group` and through `group_asking` with nothing
/// asking gives the same choices, looks, focus and tree on every pass.
#[test]
fn group_asking_with_nothing_asking_is_group() {
    let mut plain = window(2);
    let mut asked = asking(2, [false; 4]);
    let script: Vec<Step> = vec![
        Box::new(|w| w.pass(Vec::new())),
        Box::new(|w| w.pass(key(Key::Tab))),
        Box::new(|w| w.pass(arrow(Key::ArrowRight))),
        Box::new(|w| w.pass(arrow(Key::ArrowDown))),
        Box::new(|w| w.click(item_rect(0, 0).center())),
        Box::new(|w| w.pass(arrow(Key::ArrowLeft))),
        Box::new(|w| w.pass(key(Key::Tab))),
        Box::new(|w| w.pass(arrow(Key::ArrowUp))),
        Box::new(|w| w.click(item_rect(1, 3).center())),
        Box::new(|w| w.pass(key(Key::Escape))),
        Box::new(|w| w.pass(Vec::new())),
    ];
    for (step, run) in script.iter().enumerate() {
        let (one, two) = (run(&mut plain), run(&mut asked));
        assert_eq!(plain.chosen, asked.chosen, "step {step}");
        assert_eq!(plain.looks, asked.looks, "step {step}");
        assert_eq!(plain.returned, asked.returned, "step {step}");
        assert_eq!(plain.focused_group(), asked.focused_group(), "step {step}");
        assert_eq!(toggled_names(&one), toggled_names(&two), "step {step}");
        assert_eq!(focused_label(&one), focused_label(&two), "step {step}");
    }
    assert!(!plain.returned.is_empty(), "the script chose nothing");
}

/// An arrow, a click or an accessibility click onto an item that asks
/// first returns it, but no pass paints or describes it as chosen.
#[test]
fn an_item_that_asks_first_is_returned_but_never_shown_chosen() {
    let mut window = asking(1, [false, false, true, false]);
    window.pass(Vec::new());
    window.pass(key(Key::Tab));
    let tree = window.pass(arrow(Key::ArrowRight));
    assert_eq!(window.returned, [(0, 2)]);
    assert_eq!(chosen_looks(&window), [(0, 1)]);
    assert_eq!(window.rings(), [(0, 1)], "the ring left the chosen item");
    assert_eq!(toggled_names(&tree), [NAMES[1]]);
    let group = tree.of_role(Role::RadioGroup).expect("no group");
    let active = group.active_descendant().and_then(|id| tree.node(id));
    assert_eq!(active.and_then(|node| node.label()), Some(NAMES[1]));
    let tree = window.click(item_rect(0, 2).center());
    assert_eq!(window.returned, [(0, 2), (0, 2)]);
    assert_eq!(chosen_looks(&window), [(0, 1)]);
    assert_eq!(toggled_names(&tree), [NAMES[1]]);
    let request = egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: group_id(0).with(2).accesskit_id(),
        data: None,
    };
    let tree = window.pass(vec![Event::AccessKitActionRequest(request)]);
    assert_eq!(window.returned, [(0, 2), (0, 2), (0, 2)]);
    assert_eq!(chosen_looks(&window), [(0, 1)]);
    assert_eq!(toggled_names(&tree), [NAMES[1]]);
    // An item that does not ask is chosen as `group` chooses it.
    window.pass(arrow(Key::ArrowLeft));
    assert_eq!(window.chosen[0], 0);
}

/// `keys` pressed and released `times` times over, in one pass.
fn arrows(keys: Key, times: usize) -> Vec<Event> {
    (0..times).flat_map(|_| arrow(keys)).collect()
}

/// An AccessKit Click request on item `index` of group 0.
fn accessibility_click(index: usize) -> Vec<Event> {
    let request = egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: item_id(group_id(0), index).accesskit_id(),
        data: None,
    };
    vec![Event::AccessKitActionRequest(request)]
}

/// The same input through `group` and through `group_enabled` with every
/// item enabled gives the same choices, looks, focus and tree on every
/// pass, several arrows in one pass included.
#[test]
fn group_with_every_item_enabled_is_group() {
    let mut plain = window(2);
    let mut enabled = enabling(2, [true; 4]);
    let script: Vec<Step> = vec![
        Box::new(|w| w.pass(Vec::new())),
        Box::new(|w| w.pass(key(Key::Tab))),
        Box::new(|w| w.pass(arrow(Key::ArrowRight))),
        Box::new(|w| w.pass(arrows(Key::ArrowLeft, 3))),
        Box::new(|w| w.pass(arrows(Key::ArrowDown, 2))),
        Box::new(|w| w.pass([arrow(Key::ArrowRight), arrow(Key::ArrowUp)].concat())),
        Box::new(|w| w.click(item_rect(0, 0).center())),
        Box::new(|w| w.pass(accessibility_click(3))),
        Box::new(|w| w.pass(arrow(Key::ArrowLeft))),
        Box::new(|w| w.pass(key(Key::Tab))),
        Box::new(|w| w.pass(arrow(Key::ArrowUp))),
        Box::new(|w| w.click(item_rect(1, 3).center())),
        Box::new(|w| w.pass(key(Key::Escape))),
        Box::new(|w| w.pass(Vec::new())),
    ];
    for (step, run) in script.iter().enumerate() {
        let (one, two) = (run(&mut plain), run(&mut enabled));
        assert_eq!(plain.chosen, enabled.chosen, "step {step}");
        assert_eq!(plain.looks, enabled.looks, "step {step}");
        assert_eq!(plain.returned, enabled.returned, "step {step}");
        assert_eq!(
            plain.focused_group(),
            enabled.focused_group(),
            "step {step}"
        );
        assert_eq!(toggled_names(&one), toggled_names(&two), "step {step}");
        assert_eq!(focused_label(&one), focused_label(&two), "step {step}");
        let disabled = |tree: &Tree| items_of(tree).iter().filter(|n| n.is_disabled()).count();
        assert_eq!(disabled(&two), 0, "step {step}");
    }
    assert!(plain.returned.len() >= 4, "{:?}", plain.returned);
}

/// With every item enabled the walk is the clamp `step` made before items
/// could be disabled: the net count added, held to the ends.
#[test]
fn the_walk_with_every_item_enabled_is_the_old_clamp() {
    for count in 1..=4_usize {
        for chosen in 0..count {
            for forward in 0..=5 {
                for back in 0..=5 {
                    let walked = walk(chosen, count, (forward, back), &|_| true);
                    let clamped = (chosen + forward).saturating_sub(back).min(count - 1);
                    assert_eq!(walked, clamped, "{count} {chosen} {forward} {back}");
                }
            }
        }
    }
}

/// A `chosen` past the items (the `debug_assert!` is compiled out in a
/// release build) never comes back out of range, whatever the arrows; with
/// no items at all the walk gives 0, as the old clamp did.
#[test]
fn a_walk_from_out_of_range_lands_inside() {
    for arrows in [(1, 0), (0, 1), (0, 0)] {
        let walked = walk(5, 3, arrows, &|_| true);
        assert!(walked < 3, "{arrows:?}: {walked}");
    }
    for arrows in [(1, 0), (0, 1), (0, 0)] {
        assert_eq!(walk(5, 0, arrows, &|_| true), 0, "{arrows:?}");
    }
}

/// A focused group 0 of a window whose items are `enabled`, with `chosen`.
fn focused_enabling(enabled: [bool; 4], chosen: usize) -> Window {
    let mut window = enabling(1, enabled);
    window.chosen[0] = chosen;
    window.pass(Vec::new());
    window.pass(key(Key::Tab));
    window
}

#[test]
fn an_arrow_steps_over_a_disabled_item() {
    let mut window = focused_enabling([true, false, true, true], 0);
    for (pressed, expected) in [
        (Key::ArrowRight, 2),
        (Key::ArrowLeft, 0),
        (Key::ArrowDown, 2),
        (Key::ArrowUp, 0),
    ] {
        window.pass(arrow(pressed));
        assert_eq!(window.chosen[0], expected, "{pressed:?}");
        assert_eq!(window.focused_group(), Some(0), "{pressed:?}");
    }
}

#[test]
fn an_arrow_with_no_enabled_item_ahead_changes_nothing() {
    let mut window = focused_enabling([true, true, false, false], 1);
    for pressed in [Key::ArrowRight, Key::ArrowDown] {
        window.pass(arrow(pressed));
        assert_eq!(window.chosen[0], 1, "{pressed:?}");
        assert_eq!(window.focused_group(), Some(0), "{pressed:?}");
    }
    let mut window = focused_enabling([false, false, true, true], 2);
    for pressed in [Key::ArrowLeft, Key::ArrowUp] {
        window.pass(arrow(pressed));
        assert_eq!(window.chosen[0], 2, "{pressed:?}");
        assert_eq!(window.focused_group(), Some(0), "{pressed:?}");
    }
    assert!(window.returned.is_empty(), "{:?}", window.returned);
}

/// A stored choice that can no longer be made is left by an arrow toward
/// an enabled item, and stays where no enabled item lies ahead.
#[test]
fn a_chosen_disabled_item_is_left_by_arrow() {
    let mut window = focused_enabling([true, false, false, false], 2);
    window.pass(arrow(Key::ArrowRight));
    assert_eq!(window.chosen[0], 2);
    assert!(window.returned.is_empty(), "{:?}", window.returned);
    window.pass(arrow(Key::ArrowLeft));
    assert_eq!(window.chosen[0], 0);
    assert_eq!(window.returned, [(0, 0)]);
    // And it is not returned to.
    window.pass(arrow(Key::ArrowRight));
    assert_eq!(window.chosen[0], 0);
}

/// The net count of a pass's arrows is walked one enabled item at a time,
/// and the walk ends at the last enabled item in its direction.
#[test]
fn several_arrows_in_one_pass_walk_enabled_items() {
    let mut window = focused_enabling([true, false, true, true], 0);
    window.pass(arrows(Key::ArrowRight, 2));
    assert_eq!(window.chosen[0], 3);
    window.pass(arrows(Key::ArrowLeft, 2));
    assert_eq!(window.chosen[0], 0);
    window.pass(arrows(Key::ArrowRight, 3));
    assert_eq!(window.chosen[0], 3, "past the last enabled item");
    window.pass([arrows(Key::ArrowLeft, 2), arrow(Key::ArrowRight)].concat());
    assert_eq!(window.chosen[0], 2, "the net count, one step back");
    window.pass([arrow(Key::ArrowLeft), arrow(Key::ArrowRight)].concat());
    assert_eq!(window.chosen[0], 2, "a net count of nothing");
    assert_eq!(window.focused_group(), Some(0));
}

#[test]
fn a_click_on_a_disabled_item_is_ignored() {
    let mut window = enabling(1, [true, true, false, true]);
    window.pass(Vec::new());
    let tree = window.click(item_rect(0, 2).center());
    assert_eq!(window.chosen[0], 1);
    assert_eq!(toggled_names(&tree), [NAMES[1]]);
    window.pass(accessibility_click(2));
    let tree = window.pass(Vec::new());
    assert_eq!(window.chosen[0], 1);
    assert_eq!(toggled_names(&tree), [NAMES[1]]);
    assert!(window.returned.is_empty(), "{:?}", window.returned);
    let node = items_of(&tree)
        .into_iter()
        .find(|node| node.label() == Some(NAMES[2]))
        .expect("the disabled item");
    assert!(!node.supports_action(egui::accesskit::Action::Click));
    // The control: an enabled item is still chosen by a click.
    window.click(item_rect(0, 3).center());
    assert_eq!(window.chosen[0], 3);
}

/// The disabled item's node says so, the others' do not; a description a
/// caller adds to that node after the group has drawn it stays.
#[test]
fn a_disabled_item_is_announced_as_disabled() {
    let ctx = themed();
    let items: Vec<Item<'_>> = NAMES
        .iter()
        .enumerate()
        .map(|(index, name)| Item {
            name,
            rect: item_rect(0, index),
        })
        .collect();
    let enabled = [true, false, true, false];
    let tree = frame(&ctx, Vec::new(), |ui| {
        let id = group_id(0);
        let on = |at: usize| enabled[at];
        let paint = |_: &Painter, _, _: &Item<'_>, _| {};
        group_enabled(ui, id, area(0), LABELS[0], &items, 1, |_| false, on, paint);
        ui.ctx()
            .accesskit_node_builder(item_id(id, 1), |node| node.set_description("Why"));
    });
    let nodes = items_of(&tree);
    let by_name = |name: &str| {
        nodes
            .iter()
            .find(|node| node.label() == Some(name))
            .expect("an item")
    };
    for (index, name) in NAMES.iter().enumerate() {
        assert_eq!(by_name(name).is_disabled(), !enabled[index], "{name}");
    }
    let chosen_disabled = by_name(NAMES[1]);
    assert_eq!(chosen_disabled.toggled(), Some(Toggled::True));
    assert_eq!(chosen_disabled.description(), Some("Why"));
}

/// A focused group 0 of a [`holed`] window, its hole `height` high.
fn focused_holed(height: f32) -> Window {
    let mut window = holed(1, height);
    window.pass(Vec::new());
    window.pass(key(Key::Tab));
    assert_eq!(window.focused_group(), Some(0));
    window
}

/// The press in one pass and the release in the next, as a real click:
/// egui gives up a widget's focus only while a button is down.
#[test]
fn a_press_in_a_hole_of_the_area_does_not_keep_the_focus() {
    let mut window = focused_holed(30.0);
    window.click(hole_of(0, 30.0).center());
    window.pass(Vec::new());
    assert_eq!(window.focused_group(), None);
    assert!(window.returned.is_empty(), "{:?}", window.returned);
}

#[test]
fn a_press_outside_the_holes_keeps_it_as_before() {
    let mut window = focused_holed(30.0);
    // The track's padding, inside the area and outside the hole.
    window.click(pos2(area(0).left() + 1.0, area(0).center().y));
    window.pass(Vec::new());
    assert_eq!(window.focused_group(), Some(0));
    assert!(window.rings().is_empty(), "{:?}", window.rings());
    // An item is chosen by a click as without the hole.
    window.click(item_rect(0, 3).center());
    assert_eq!(window.chosen[0], 3);
    assert_eq!(window.focused_group(), Some(0));
}

#[test]
fn a_disabled_item_looks_disabled() {
    let mut window = enabling(1, [true, false, true, false]);
    window.pass(Vec::new());
    let looks: Vec<(usize, bool, bool)> = window
        .looks
        .iter()
        .map(|(_, index, look)| (*index, look.enabled, look.chosen))
        .collect();
    assert_eq!(
        looks,
        [
            (0, true, false),
            (1, false, true),
            (2, true, false),
            (3, false, false)
        ]
    );
}
