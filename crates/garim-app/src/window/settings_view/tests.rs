// SPDX-License-Identifier: GPL-3.0-or-later
//! The Settings list's radio rows, headless: the rows are driven by the
//! options they are given, not by a count or a position.

use super::*;
use crate::i18n::Locale;
use crate::platform::System;
use crate::window::test_support::{Tree, bounds, click, frame, key, themed};
use egui::Key;
use egui::accesskit::{Role, Toggled};

/// The face-lost options with a fourth, test-only one after the option
/// that asks: it asks nothing and has no line under it.
const FOUR: &[Choice<u8>] = &[
    Choice {
        value: 0,
        label_id: "settings-face-lost-blur",
        asks_first: false,
        detail_id: None,
    },
    Choice {
        value: 1,
        label_id: "settings-face-lost-cover",
        asks_first: false,
        detail_id: None,
    },
    Choice {
        value: 2,
        label_id: "settings-face-lost-as-is",
        asks_first: true,
        detail_id: Some(AS_IS_DETAIL_ID),
    },
    Choice {
        value: 3,
        label_id: "settings-margin-very-generous",
        asks_first: false,
        detail_id: None,
    },
];

/// One window holding the rows of [`FOUR`], showing `current`, and every
/// option they returned.
struct Rows {
    ctx: egui::Context,
    strings: Strings,
    current: u8,
    returned: Vec<(u8, bool)>,
}

impl Rows {
    fn new(current: u8) -> Rows {
        Rows {
            ctx: themed(),
            strings: Strings::for_system(Locale::En, System::Macos),
            current,
            returned: Vec::new(),
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
        let id = face_lost_group();
        let picked = choice_rows(ui, &self.strings, id, FACE_LOST_ID, FOUR, self.current);
        if let Some(choice) = picked {
            self.returned.push((choice.value, choice.asks_first));
            if !choice.asks_first {
                self.current = choice.value;
            }
        }
    }

    fn pass(&mut self, events: Vec<egui::Event>) -> Tree {
        let ctx = self.ctx.clone();
        frame(&ctx, events, |ui| self.draw(ui))
    }
}

fn radio_names(tree: &Tree) -> Vec<String> {
    let group = tree.of_role(Role::RadioGroup).expect("no group");
    group
        .children()
        .iter()
        .filter_map(|id| tree.node(*id))
        .filter(|node| node.role() == Role::RadioButton)
        .filter_map(|node| node.label().map(str::to_owned))
        .collect()
}

#[test]
fn the_options_are_data() {
    let mut rows = Rows::new(2);
    let tree = rows.pass(Vec::new());
    let names = radio_names(&tree);
    let expected: Vec<String> = FOUR
        .iter()
        .map(|choice| rows.strings.label(choice.label_id))
        .collect();
    assert_eq!(names, expected);
    let fourth = tree.named(&expected[3]).expect("no fourth row");
    assert_eq!(fourth.toggled(), Some(Toggled::False));
    // An arrow from the option that asks reaches the fourth, which asks
    // nothing and is chosen at once.
    rows.pass(key(Key::Tab));
    let tree = rows.pass(key(Key::ArrowDown));
    assert_eq!(rows.returned, [(3, false)]);
    assert_eq!(rows.current, 3);
    let tree_after = rows.pass(Vec::new());
    let fourth = tree_after.named(&expected[3]).expect("no fourth row");
    assert_eq!(fourth.toggled(), Some(Toggled::True));
    // Back up onto the option that asks: returned, not chosen, not shown.
    rows.pass(key(Key::ArrowUp));
    assert_eq!(rows.returned, [(3, false), (2, true)]);
    assert_eq!(rows.current, 3);
    // A click on the fourth from another option asks nothing either.
    rows.current = 0;
    let at = bounds(tree.named(&expected[3]).expect("no fourth row")).center();
    let ctx = rows.ctx.clone();
    click(&ctx, at, |ui| rows.draw(ui));
    assert_eq!(rows.current, 3);
}

/// The rows are whole rows: each item's rect spans the list's width, and
/// they follow one another top to bottom in the options' order.
#[test]
fn each_option_is_a_whole_row() {
    let mut rows = Rows::new(0);
    let tree = rows.pass(Vec::new());
    let group = bounds(tree.of_role(Role::RadioGroup).expect("no group"));
    let mut above = f32::NEG_INFINITY;
    for name in radio_names(&tree) {
        let item = bounds(tree.named(&name).expect("an item"));
        assert_eq!((item.left(), item.right()), (group.left(), group.right()));
        assert!(item.height() >= tokens::size::ROW_MIN, "{name}: {item:?}");
        assert!(item.top() >= above, "{name} is out of order");
        above = item.bottom();
    }
}
