// SPDX-License-Identifier: GPL-3.0-or-later
//! The controls under the preview, headless: the AccessKit tree, the shapes
//! painted and what a click returns. Synthetic input only; no time.

use super::*;
use crate::i18n::Locale;
use crate::theme::contrast::{luminance, ratio};
use crate::theme::tokens::{DARK, LIGHT};
use crate::window::icons::{self, Icon};
use crate::window::test_support::{
    Tree, bounds, click, each_shape, frame, painted_texts, themed, whole_width,
};
use egui::accesskit::{Node, Role, Toggled};
use egui::epaint::{CircleShape, RectShape, TextShape};
use egui::{Shape, pos2};

fn english() -> Strings {
    Strings::new(Locale::En)
}

fn user(style: CoverStyle) -> UserSettings {
    UserSettings {
        style,
        ..UserSettings::default()
    }
}

/// One pass of the controls with the background model usable; the tree,
/// what they returned and their rect.
fn draw(
    ctx: &egui::Context,
    strings: &Strings,
    user: &UserSettings,
    pictures: &mut EmojiPictures,
) -> (Tree, Option<UserSettings>, Rect) {
    draw_with(ctx, (strings, user, true), pictures, Vec::new())
}

/// One pass of the controls with `events`, the background model usable
/// when `has_segmenter`.
fn draw_with(
    ctx: &egui::Context,
    (strings, user, has_segmenter): (&Strings, &UserSettings, bool),
    pictures: &mut EmojiPictures,
    events: Vec<egui::Event>,
) -> (Tree, Option<UserSettings>, Rect) {
    let (tree, output, rect) = draw_covering(
        ctx,
        (strings, user, Covering::On),
        has_segmenter,
        pictures,
        events,
    );
    (tree, output.chosen, rect)
}

/// One pass of the controls with `events` and covering as `covering`, the
/// background model usable when `has_segmenter`; the tree, the whole
/// output and the controls' rect.
fn draw_covering(
    ctx: &egui::Context,
    (strings, user, covering): (&Strings, &UserSettings, Covering),
    has_segmenter: bool,
    pictures: &mut EmojiPictures,
    events: Vec<egui::Event>,
) -> (Tree, ControlsOutput, Rect) {
    draw_own(
        ctx,
        (strings, user, covering),
        has_segmenter,
        (pictures, &OwnRow::default()),
        events,
    )
}

/// [`draw_covering`] with what the 이모지 row knows of the own picture.
fn draw_own(
    ctx: &egui::Context,
    (strings, user, covering): (&Strings, &UserSettings, Covering),
    has_segmenter: bool,
    (pictures, own): (&mut EmojiPictures, &OwnRow),
    events: Vec<egui::Event>,
) -> (Tree, ControlsOutput, Rect) {
    let mut output = ControlsOutput::default();
    let mut rect = Rect::NOTHING;
    let tree = frame(ctx, events, |ui| {
        let choices = (user, false, covering);
        let row = (&mut *pictures, own);
        let scope = ui.scope(|ui| controls(ui, strings, choices, row, has_segmenter, false, true));
        output = scope.inner;
        rect = scope.response.rect;
    });
    (tree, output, rect)
}

/// A click on the item named `name` with covering as `covering`; the
/// output of the pass that took the click.
fn click_covering(
    strings: &Strings,
    user: &UserSettings,
    covering: Covering,
    name: &str,
) -> ControlsOutput {
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let shown = (strings, user, covering);
    let (tree, _, _) = draw_covering(&ctx, shown, true, &mut pictures, Vec::new());
    let at = bounds(item(&tree, name)).center();
    let mut output = ControlsOutput::default();
    click(&ctx, at, |ui| {
        let pass = controls(
            ui,
            strings,
            (user, false, covering),
            (&mut pictures, &OwnRow::default()),
            true,
            false,
            true,
        );
        output.chosen = output.chosen.or(pass.chosen);
        output.covering = output.covering.or(pass.covering);
    });
    output
}

fn shown(strings: &Strings, user: &UserSettings) -> (Tree, Rect) {
    let (tree, _, rect) = draw(&themed(), strings, user, &mut EmojiPictures::new());
    (tree, rect)
}

/// A click on the item named `name`; what the controls returned.
fn click_item(strings: &Strings, user: &UserSettings, name: &str) -> Option<UserSettings> {
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let (tree, _, _) = draw(&ctx, strings, user, &mut pictures);
    let at = bounds(item(&tree, name)).center();
    let mut chosen = None;
    click(&ctx, at, |ui| {
        let choices = (user, false, Covering::On);
        let row = (&mut pictures, &OwnRow::default());
        chosen = chosen.or(controls(ui, strings, choices, row, true, false, true).chosen);
    });
    chosen
}

/// The groups, top to bottom, and left to right where two share a top (the
/// 마스크 row's two groups); the update lists nodes in no fixed order.
fn groups(tree: &Tree) -> Vec<&Node> {
    let mut groups: Vec<&Node> = tree
        .nodes
        .iter()
        .filter(|node| node.role() == Role::RadioGroup)
        .collect();
    groups.sort_by(|a, b| {
        let (a, b) = (bounds(a), bounds(b));
        a.top()
            .total_cmp(&b.top())
            .then(a.left().total_cmp(&b.left()))
    });
    groups
}

/// A group's items, left to right.
fn children<'t>(tree: &'t Tree, group: &Node) -> Vec<&'t Node> {
    let mut items: Vec<&Node> = group
        .children()
        .iter()
        .filter_map(|id| tree.node(*id))
        .collect();
    items.sort_by(|a, b| bounds(a).left().total_cmp(&bounds(b).left()));
    items
}

fn item<'t>(tree: &'t Tree, name: &str) -> &'t Node {
    tree.nodes
        .iter()
        .find(|node| node.role() == Role::RadioButton && node.label() == Some(name))
        .unwrap_or_else(|| panic!("no item {name:?}"))
}

fn toggled<'t>(tree: &'t Tree, group: &Node) -> Vec<&'t str> {
    children(tree, group)
        .into_iter()
        .filter(|node| node.toggled() == Some(Toggled::True))
        .filter_map(Node::label)
        .collect()
}

fn painted_rect(text: &TextShape) -> Rect {
    text.galley.rect.translate(text.pos.to_vec2())
}

fn textured(tree: &Tree) -> Vec<&RectShape> {
    let mut found = Vec::new();
    each_shape(tree, &mut |shape| {
        if let Shape::Rect(rect) = shape
            && rect.brush.is_some()
        {
            found.push(rect);
        }
    });
    found
}

fn circles(tree: &Tree) -> Vec<&CircleShape> {
    let mut found = Vec::new();
    each_shape(tree, &mut |shape| {
        if let Shape::Circle(circle) = shape {
            found.push(circle);
        }
    });
    found
}

/// Each offered style's segment is named by its own message.
#[test]
fn the_style_names_follow_the_offered_styles_in_order() {
    let expected = [
        (CoverStyle::Mask, "controls-style-mask"),
        (CoverStyle::Mosaic, "controls-style-mosaic"),
        (CoverStyle::Emoji, "controls-style-emoji"),
    ];
    let found: Vec<_> = OFFERED_STYLES.into_iter().zip(STYLE_IDS).collect();
    assert_eq!(found, expected);
}

#[test]
fn the_middle_control_follows_the_mode() {
    let strings = english();
    let colours = ["White", "Beige", "Pink", "Blue", "Sky", "Black"];
    let expected: [(&str, &[&str]); 3] = [
        ("Mask colour", &colours),
        ("Mosaic size", &["Fine", "Medium", "Coarse"]),
        (
            "Emoji",
            &[
                "Grinning",
                "Tears of joy",
                "Sunglasses",
                "Cat",
                "Dog",
                "Panda",
            ],
        ),
    ];
    for (style, (label, names)) in OFFERED_STYLES.into_iter().zip(expected) {
        let (tree, _) = shown(&strings, &user(style));
        let groups = groups(&tree);
        // Under 마스크 the slot holds two groups: the shapes and the colours.
        let count = if style == CoverStyle::Mask { 4 } else { 3 };
        assert_eq!(groups.len(), count, "{style:?}");
        assert_eq!(groups[0].label(), Some("Cover style"), "{style:?}");
        let found: Vec<_> = children(&tree, group_named(&tree, label))
            .into_iter()
            .map(|node| node.label().unwrap_or_default())
            .collect();
        assert_eq!(found, names, "{style:?}");
        let segments: Vec<_> = children(&tree, groups[0])
            .into_iter()
            .map(|node| node.label().unwrap_or_default())
            .collect();
        assert_eq!(segments, ["Mask", "Mosaic", "Emoji", "Off"]);
    }
}

#[test]
fn the_style_group_has_four_segments() {
    for (locale, names) in [
        (Locale::Ko, ["마스크", "모자이크", "이모지", "비활성"]),
        (Locale::En, ["Mask", "Mosaic", "Emoji", "Off"]),
    ] {
        let (tree, _) = shown(&Strings::new(locale), &user(CoverStyle::Mask));
        let segments: Vec<_> = children(&tree, groups(&tree)[0])
            .into_iter()
            .map(|node| node.label().unwrap_or_default())
            .collect();
        assert_eq!(segments, names, "{locale:?}");
    }
}

// The fourth segment: covering switched off (비활성).

/// The controls drawn with covering as `covering`; the tree and the rect.
fn shown_covering(strings: &Strings, user: &UserSettings, covering: Covering) -> (Tree, Rect) {
    let shown = (strings, user, covering);
    let mut pictures = EmojiPictures::new();
    let (tree, _, rect) = draw_covering(&themed(), shown, true, &mut pictures, Vec::new());
    (tree, rect)
}

#[test]
fn the_fourth_segment_sets_covering_off_and_leaves_the_style() {
    let start = UserSettings {
        colour: Swatch::Sky,
        ..user(CoverStyle::Mosaic)
    };
    let output = click_covering(&english(), &start, Covering::On, "Off");
    assert_eq!(output.covering, Some(Covering::Off));
    assert_eq!(output.chosen, None, "a stored value changed");
}

#[test]
fn a_style_segment_pressed_while_off_sets_covering_on() {
    let strings = english();
    let start = user(CoverStyle::Mask);
    let other = click_covering(&strings, &start, Covering::Off, "Mosaic");
    assert_eq!(other.covering, Some(Covering::On));
    let mosaic = UserSettings {
        style: CoverStyle::Mosaic,
        ..start
    };
    assert_eq!(other.chosen, Some(mosaic));
    // The stored style's own segment: nothing stored changes, and covering
    // comes back on all the same.
    let own = click_covering(&strings, &start, Covering::Off, "Mask");
    assert_eq!(own.covering, Some(Covering::On));
    assert_eq!(own.chosen, None);
}

/// A press of the segment already chosen is no press: nothing is chosen
/// and covering does not change.
#[test]
fn the_current_style_pressed_while_on_gives_no_covering_change() {
    let output = click_covering(&english(), &user(CoverStyle::Mask), Covering::On, "Mask");
    assert_eq!(output, ControlsOutput::default());
}

#[test]
fn another_style_pressed_while_on_gives_no_covering_change() {
    let start = user(CoverStyle::Mask);
    let output = click_covering(&english(), &start, Covering::On, "Mosaic");
    let mosaic = UserSettings {
        style: CoverStyle::Mosaic,
        ..start
    };
    assert_eq!(output.chosen, Some(mosaic));
    assert_eq!(output.covering, None);
}

/// Passes of the controls showing `start`, covering following each change
/// the passes report, one pass per entry of `script`; every output, and
/// the tree of the last pass.
fn keyboard_passes(
    start: &UserSettings,
    mut covering: Covering,
    script: Vec<Vec<egui::Event>>,
) -> (Vec<ControlsOutput>, Tree) {
    let strings = english();
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let mut outputs = Vec::new();
    let mut last = None;
    for events in script {
        let shown = (&strings, start, covering);
        let (tree, output, _) = draw_covering(&ctx, shown, true, &mut pictures, events);
        covering = output.covering.unwrap_or(covering);
        outputs.push(output);
        last = Some(tree);
    }
    (outputs, last.expect("a pass"))
}

#[test]
fn arrow_left_from_off_chooses_the_emoji_style_and_covers() {
    use crate::window::test_support::key;
    use egui::Key;
    let start = user(CoverStyle::Mask);
    let script = vec![Vec::new(), key(Key::Tab), key(Key::ArrowLeft)];
    let (outputs, _) = keyboard_passes(&start, Covering::Off, script);
    let pressed = outputs.last().expect("the arrow's pass");
    assert_eq!(pressed.covering, Some(Covering::On));
    let emoji = UserSettings {
        style: CoverStyle::Emoji,
        ..start
    };
    assert_eq!(pressed.chosen, Some(emoji));
}

#[test]
fn the_fourth_segment_shows_chosen_while_covering_is_off() {
    let strings = english();
    for style in OFFERED_STYLES {
        let (tree, _) = shown_covering(&strings, &user(style), Covering::Off);
        assert_eq!(toggled(&tree, groups(&tree)[0]), ["Off"], "{style:?}");
        let (tree, _) = shown_covering(&strings, &user(style), Covering::On);
        assert_ne!(toggled(&tree, groups(&tree)[0]), ["Off"], "{style:?}");
    }
}

/// Under 비활성 the slot holds one sentence, a label node a screen reader
/// reaches, at the label row's place, and no control; nothing outside the
/// slot moves.
#[test]
fn the_middle_slot_says_faces_are_not_covered_and_keeps_its_height() {
    for locale in Locale::SHIPPED {
        let strings = Strings::new(locale);
        let note = strings.label("controls-off-note");
        let start = user(CoverStyle::Emoji);
        let (tree, whole) = shown_covering(&strings, &start, Covering::Off);
        let groups = groups(&tree);
        assert_eq!(groups.len(), 2, "{locale:?}: a middle control is shown");
        let labels: Vec<&Node> = tree
            .nodes
            .iter()
            // A label node carries its text as its value.
            .filter(|node| node.role() == Role::Label && node.value() == Some(note.as_str()))
            .collect();
        let [label] = labels[..] else {
            panic!("{locale:?}: {} notes", labels.len());
        };
        let at = bounds(label);
        assert!(at.top() >= bounds(groups[0]).bottom(), "{locale:?} {at:?}");
        assert!(at.bottom() <= bounds(groups[1]).top(), "{locale:?} {at:?}");
        let painted = painted_texts(&tree, &note);
        let [text] = painted[..] else {
            panic!("{locale:?}: painted {} times", painted.len());
        };
        assert!(!text.galley.elided, "{locale:?}: cut");
        let (on, on_whole) = shown_covering(&strings, &start, Covering::On);
        assert_eq!(
            rects_outside_the_slot(&tree, whole),
            rects_outside_the_slot(&on, on_whole),
            "{locale:?}"
        );
    }
}

/// The controls drawn under 비활성 with covering replaced or not, as the
/// window draws them; the tree and the rect.
fn shown_off(strings: &Strings, user: &UserSettings, replaced: bool) -> (Tree, Rect) {
    let mut pictures = EmojiPictures::new();
    let mut rect = Rect::NOTHING;
    let tree = frame(&themed(), Vec::new(), |ui| {
        let choices = (user, replaced, Covering::Off);
        let row = (&mut pictures, &OwnRow::default());
        let scope = ui.scope(|ui| controls(ui, strings, choices, row, true, false, true));
        rect = scope.response.rect;
    });
    (tree, rect)
}

/// While the loop covers in place of the user's Off, the slot says the
/// setting is not in effect, in the same place and look as its sentence;
/// nothing outside the slot moves.
#[test]
fn the_middle_slot_says_not_in_effect_while_covering_is_replaced_and_keeps_its_height() {
    for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
        let strings = Strings::new(locale);
        let note = strings.label(OFF_NOT_IN_EFFECT_ID);
        assert_ne!(note, strings.label(OFF_NOTE_ID), "{locale:?}");
        let start = user(CoverStyle::Emoji);
        let (tree, whole) = shown_off(&strings, &start, true);
        let groups = groups(&tree);
        assert_eq!(groups.len(), 2, "{locale:?}: a middle control is shown");
        let labels: Vec<&Node> = tree
            .nodes
            .iter()
            .filter(|node| node.role() == Role::Label && node.value() == Some(note.as_str()))
            .collect();
        let [label] = labels[..] else {
            panic!("{locale:?}: {} notes", labels.len());
        };
        let at = bounds(label);
        assert!(at.top() >= bounds(groups[0]).bottom(), "{locale:?} {at:?}");
        assert!(at.bottom() <= bounds(groups[1]).top(), "{locale:?} {at:?}");
        let painted = painted_texts(&tree, &note);
        let [text] = painted[..] else {
            panic!("{locale:?}: painted {} times", painted.len());
        };
        assert!(!text.galley.elided, "{locale:?}: cut");
        let (not_replaced, not_whole) = shown_off(&strings, &start, false);
        assert!(painted_texts(&not_replaced, &note).is_empty(), "{locale:?}");
        assert_eq!(
            rects_outside_the_slot(&tree, whole),
            rects_outside_the_slot(&not_replaced, not_whole),
            "{locale:?}"
        );
        assert!(
            !note.contains(OFF_NOT_IN_EFFECT_ID),
            "{locale:?}: no string"
        );
    }
}

#[test]
fn the_fourth_segment_is_reached_and_chosen_by_the_keyboard() {
    use crate::window::test_support::key;
    use egui::Key;
    let start = user(CoverStyle::Emoji);
    let script = vec![Vec::new(), key(Key::Tab), key(Key::ArrowRight), Vec::new()];
    let (outputs, tree) = keyboard_passes(&start, Covering::On, script);
    let covering: Vec<_> = outputs.iter().map(|output| output.covering).collect();
    assert_eq!(covering, [None, None, Some(Covering::Off), None]);
    assert!(outputs.iter().all(|output| output.chosen.is_none()));
    // The pass after the key shows 비활성 selected to a screen reader.
    assert_eq!(toggled(&tree, groups(&tree)[0]), ["Off"]);
}

/// The swatch row, labelled 마스크 색상, shows under 마스크 and under no
/// other style.
#[test]
fn the_colour_row_shows_under_the_mask_only() {
    let strings = Strings::new(Locale::Ko);
    let pink = |style| UserSettings {
        colour: Swatch::Pink,
        ..user(style)
    };
    let (tree, _) = shown(&strings, &pink(CoverStyle::Mask));
    assert_eq!(toggled(&tree, groups(&tree)[0]), ["마스크"]);
    assert_eq!(toggled(&tree, group_named(&tree, "마스크 색상")), ["핑크"]);
    for style in [CoverStyle::Mosaic, CoverStyle::Emoji] {
        let (tree, _) = shown(&strings, &pink(style));
        assert_ne!(groups(&tree)[1].label(), Some("마스크 색상"), "{style:?}");
        assert!(
            tree.nodes.iter().all(|node| node.label() != Some("핑크")),
            "{style:?}: a swatch is shown"
        );
    }
}

/// A click on `name`; the tree of the pass that made the choice.
fn clicked_tree(strings: &Strings, user: &UserSettings, name: &str) -> Tree {
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let (tree, _, _) = draw(&ctx, strings, user, &mut pictures);
    let at = bounds(item(&tree, name)).center();
    click(&ctx, at, |ui| {
        controls(
            ui,
            strings,
            (user, false, Covering::On),
            (&mut pictures, &OwnRow::default()),
            true,
            false,
            true,
        );
    })
}

#[test]
fn a_mode_change_shows_the_new_middle_control_in_the_same_pass() {
    let tree = clicked_tree(&english(), &user(CoverStyle::Mask), "Mosaic");
    assert_eq!(groups(&tree)[1].label(), Some("Mosaic size"));
    assert_eq!(toggled(&tree, groups(&tree)[0]), ["Mosaic"]);
}

/// The emoji slot paints its label and nothing else, whichever emoji is
/// chosen and in the pass of a click: no emoji's name is painted anywhere,
/// each tile carries its own; and no segmented control paints its chosen
/// segment's name a second time.
#[test]
fn the_emoji_row_paints_no_name_at_its_right() {
    for locale in Locale::SHIPPED {
        let strings = Strings::new(locale);
        let expected = [strings.label("controls-emoji")];
        let names = EMOJI_IDS.map(|id| strings.label(id));
        let unpainted = |tree: &Tree, case: &str| {
            for name in &names {
                assert!(
                    painted_texts(tree, name).is_empty(),
                    "{locale:?} {case}: {name}"
                );
                assert_eq!(item(tree, name).role(), Role::RadioButton);
            }
        };
        for emoji in EMOJI {
            let settings = UserSettings {
                emoji,
                ..user(CoverStyle::Emoji)
            };
            let (tree, whole) = shown(&strings, &settings);
            let texts = texts_in(&tree, slot_of(&tree, whole));
            assert_eq!(texts, expected, "{locale:?} {emoji:?}");
            unpainted(&tree, &format!("{emoji:?}"));
        }
        let start = UserSettings {
            emoji: EmojiChoice::Grinning,
            ..user(CoverStyle::Emoji)
        };
        let (_, whole) = shown(&strings, &start);
        let tree = clicked_tree(&strings, &start, &names[4]);
        assert_eq!(
            toggled(&tree, group_named(&tree, &expected[0])),
            [names[4].as_str()]
        );
        let texts = texts_in(&tree, slot_of(&tree, whole));
        assert_eq!(texts, expected, "{locale:?}: the pass of the click");
        unpainted(&tree, "the pass of the click");
    }
    let (tree, _) = shown(&english(), &user(CoverStyle::Mosaic));
    assert_eq!(painted_texts(&tree, "Medium").len(), 1);
}

#[test]
fn changing_the_mode_keeps_the_mosaic_size_and_the_emoji() {
    let strings = english();
    let start = UserSettings {
        mosaic: MosaicSize::Coarse,
        emoji: EmojiChoice::Cat,
        colour: Swatch::Sky,
        mask_shape: MaskKind::ThreePanel,
        ..user(CoverStyle::Mask)
    };
    let mosaic = click_item(&strings, &start, "Mosaic").expect("a choice");
    assert_eq!(
        mosaic,
        UserSettings {
            style: CoverStyle::Mosaic,
            ..start
        }
    );
    let (tree, _) = shown(&strings, &mosaic);
    assert_eq!(toggled(&tree, groups(&tree)[1]), ["Coarse"]);
    let emoji = click_item(&strings, &mosaic, "Emoji").expect("a choice");
    assert_eq!(
        emoji,
        UserSettings {
            style: CoverStyle::Emoji,
            ..start
        }
    );
    let (tree, _) = shown(&strings, &emoji);
    assert_eq!(toggled(&tree, groups(&tree)[1]), ["Cat"]);
    // Back to 마스크: the second shape is still the chosen one.
    let back = click_item(&strings, &emoji, "Mask").expect("a choice");
    assert_eq!(back, start);
    let (tree, _) = shown(&strings, &back);
    assert_eq!(toggled(&tree, group_named(&tree, "Mask type")), ["Second"]);
    // A round trip through 비활성 stores nothing, and shows it again.
    let off = click_covering(&strings, &start, Covering::On, "Off");
    assert_eq!(off.chosen, None);
    let on = click_covering(&strings, &start, Covering::Off, "Mask");
    assert_eq!((on.chosen, on.covering), (None, Some(Covering::On)));
    let (tree, _) = shown(&strings, &on.chosen.unwrap_or(start));
    assert_eq!(toggled(&tree, group_named(&tree, "Mask type")), ["Second"]);
}

/// Every rect the controls report: their own, and each group's and item's
/// that lies outside the middle slot (the style group above it, the
/// background group below).
fn rects_outside_the_slot(tree: &Tree, whole: Rect) -> Vec<Rect> {
    let groups = groups(tree);
    let mut rects = vec![whole];
    // The first and the last: under 비활성 the slot holds no group.
    for group in [groups[0], groups[groups.len() - 1]] {
        rects.push(bounds(group));
        rects.extend(children(tree, group).into_iter().map(bounds));
    }
    rects
}

#[test]
fn nothing_outside_the_slot_moves_between_modes() {
    let strings = english();
    let mut seen = Vec::new();
    let second = UserSettings {
        mask_shape: MaskKind::ThreePanel,
        ..user(CoverStyle::Mask)
    };
    let modes = OFFERED_STYLES.map(user).into_iter().chain([second]);
    for settings in modes {
        let (tree, whole) = shown(&strings, &settings);
        let groups = groups(&tree);
        // Every group between the first and the last is the slot's.
        let middle = groups[1..groups.len() - 1]
            .iter()
            .fold(Rect::NOTHING, |rect, group| rect.union(bounds(group)));
        assert!(slot_of(&tree, whole).contains_rect(middle), "{settings:?}");
        seen.push((settings, rects_outside_the_slot(&tree, whole)));
    }
    for (settings, rects) in &seen[1..] {
        assert_eq!(rects, &seen[0].1, "{settings:?} moved something");
    }
    // The fourth mode, covering switched off, under each stored style.
    for style in OFFERED_STYLES {
        let (tree, whole) = shown_covering(&strings, &user(style), Covering::Off);
        let rects = rects_outside_the_slot(&tree, whole);
        assert_eq!(rects, seen[0].1, "off over {style:?} moved something");
    }
    // Room for the 배경 row below the slot: one more control's height.
    let (tree, whole) = shown(&strings, &user(CoverStyle::Mosaic));
    let slot = bounds(group_named(&tree, "Mosaic size"));
    let below = whole.bottom() - slot.bottom();
    assert!(below >= GROUP_HEIGHT, "{below}");
}

/// An opaque colour's red, green and blue.
fn rgb(colour: Color32) -> [u8; 3] {
    assert_eq!(colour.a(), 0xff, "{colour:?}");
    [colour.r(), colour.g(), colour.b()]
}

#[test]
fn each_swatch_tick_has_3_to_1_contrast() {
    for palette in [&LIGHT, &DARK] {
        for swatch in SWATCHES {
            let tick = rgb(tick_colour(swatch, palette));
            let measured = ratio(tick, rgb(swatch_colour(swatch, palette)));
            assert!(measured >= 3.0, "{swatch:?}: {measured}");
        }
    }
}

#[test]
fn the_dark_tick_is_dark_in_both_themes() {
    assert_eq!(LIGHT.palette_static_black, DARK.palette_static_black);
    let dark = DARK.palette_static_black.color32();
    let lightness = luminance(rgb(dark));
    assert!(lightness < 0.05, "{lightness}");
    assert_eq!(tick_colour(Swatch::White, &DARK), dark);
    // The tick painted on the white swatch in the dark theme.
    let ctx = themed();
    ctx.set_theme(egui::Theme::Dark);
    let (tree, _, _) = draw(
        &ctx,
        &english(),
        &user(CoverStyle::Mask),
        &mut EmojiPictures::new(),
    );
    // The paths inside the colour group: the shape group's badge and
    // outlines are painted beside it and are not the swatch's tick.
    let colours = bounds(group_named(&tree, "Mask colour"));
    let mut ticks = Vec::new();
    each_shape(&tree, &mut |shape| {
        if let Shape::Path(path) = shape
            && path.points.iter().all(|point| colours.contains(*point))
        {
            ticks.push(path.stroke.color.clone());
        }
    });
    assert_eq!(ticks, [egui::epaint::ColorMode::Solid(dark)]);
}

#[test]
fn an_emoji_tile_shows_its_picture_and_the_badge_when_chosen() {
    let strings = english();
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let dog = UserSettings {
        emoji: EmojiChoice::Dog,
        ..user(CoverStyle::Emoji)
    };
    let (tree, _, _) = draw(&ctx, &strings, &dog, &mut pictures);
    let tiles: Vec<Rect> = children(&tree, groups(&tree)[1])
        .into_iter()
        .map(bounds)
        .collect();
    let pictures_drawn: Vec<Rect> = textured(&tree).iter().map(|rect| rect.rect).collect();
    assert_eq!(pictures_drawn, tiles);
    for tile in &tiles {
        assert_eq!(tile.size(), vec2(size::SWATCH, size::SWATCH));
    }
    for rect in textured(&tree) {
        let id = rect.brush.as_ref().expect("a texture").fill_texture_id;
        let options = ctx.tex_manager().read().meta(id).map(|meta| meta.options);
        assert!(options.and_then(|o| o.mipmap_mode).is_some(), "no mipmaps");
    }
    let tile = tiles[4];
    let centre = pos2(
        tile.right() + BADGE_OVERHANG - BADGE / 2.0,
        tile.top() - BADGE_OVERHANG + BADGE / 2.0,
    );
    let brand = LIGHT.bg_brand_solid.color32();
    let white = LIGHT.palette_static_white.color32();
    let badges: Vec<_> = circles(&tree)
        .into_iter()
        .map(|circle| (circle.center, circle.radius, circle.fill))
        .collect();
    assert_eq!(
        badges,
        [
            (centre, BADGE / 2.0 + BADGE_EDGE, white),
            (centre, BADGE / 2.0, brand)
        ]
    );
}

/// The tiles read the cover's own bytes (the same static, not a copy).
#[test]
fn the_emoji_tiles_show_the_pictures_the_cover_draws() {
    let pictures = EmojiPictures::new();
    for (index, choice) in EMOJI.into_iter().enumerate() {
        let cover = crate::artwork::emoji_png(choice).unwrap();
        assert_eq!(pictures.sources[index], cover, "{choice:?}");
        assert!(
            std::ptr::eq(pictures.sources[index], cover),
            "{choice:?}: a copy"
        );
    }
}

#[test]
fn a_picture_that_fails_to_decode_leaves_its_tile_named_and_chosen() {
    let mut sources = EmojiPictures::new().sources;
    sources[4] = &sources[4][..sources[4].len() / 2];
    let mut pictures = EmojiPictures::from_sources(sources);
    let dog = UserSettings {
        emoji: EmojiChoice::Dog,
        ..user(CoverStyle::Emoji)
    };
    let ctx = themed();
    let strings = english();
    let mut tree = None;
    let log = crate::test_log::captured(|| {
        draw(&ctx, &strings, &dog, &mut pictures);
        tree = Some(draw(&ctx, &strings, &dog, &mut pictures).0);
    });
    let tree = tree.expect("drawn");
    let warnings = log.lines().filter(|line| line.contains(" WARN ")).count();
    assert_eq!(warnings, 1, "{log}");
    let node = item(&tree, "Dog");
    assert_eq!(node.toggled(), Some(Toggled::True));
    let tile = bounds(node);
    let drawn: Vec<Rect> = textured(&tree).iter().map(|rect| rect.rect).collect();
    assert_eq!(drawn.len(), 5);
    assert!(!drawn.contains(&tile));
    assert_eq!(circles(&tree).len(), 2, "the badge is still drawn");
}

/// The text of each segment of both segmented controls, with the width it
/// may take; Mosaic mode shows both.
fn segment_texts(tree: &Tree) -> Vec<(String, f32)> {
    let mut found = Vec::new();
    for group in groups(tree) {
        for segment in children(tree, group) {
            let name = segment.label().unwrap_or_default().to_owned();
            found.push((name, bounds(segment).width() - 2.0 * space::X2));
        }
    }
    found
}

/// For the failure message of the segment test: every label's whole width
/// against its segment's room, so that a near miss shows beside the miss.
fn segment_table(labels: &[(Locale, String, f32, std::sync::Arc<egui::Galley>)]) -> Vec<String> {
    labels
        .iter()
        .map(|(locale, name, room, galley)| {
            format!(
                "{locale:?} {name:?}: whole {:.1} pt, room {room:.1} pt (wrap {:.1} pt)",
                whole_width(galley),
                galley.job.wrap.max_width
            )
        })
        .collect()
}

#[test]
fn every_segment_label_fits_uncut_in_every_language() {
    // Every failing label is collected, so one run names them all; on a
    // failure the message also measures every label.
    let mut failures = Vec::new();
    let mut labels = Vec::new();
    for locale in Locale::SHIPPED {
        let strings = Strings::new(locale);
        let (tree, _) = shown(&strings, &user(CoverStyle::Mosaic));
        let segments = segment_texts(&tree);
        assert_eq!(segments.len(), 10, "{locale:?}");
        for (name, room) in segments {
            let painted = painted_texts(&tree, &name);
            let [text] = painted[..] else {
                panic!("{locale:?} {name}: painted {} times", painted.len());
            };
            let width = text.galley.rect.width();
            labels.push((locale, name.clone(), room, text.galley.clone()));
            if text.galley.elided {
                failures.push(format!(
                    "{locale:?} {name}: cut (painted {width} of room {room})"
                ));
            }
            if width > room {
                failures.push(format!("{locale:?} {name}: {width} > {room}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{failures:#?}\n{:#?}",
        segment_table(&labels)
    );
}

#[test]
fn a_label_too_long_is_cut_with_an_ellipsis_inside_its_segment_and_keeps_its_full_name() {
    let long = "Whole face whole face";
    let names = [long, "B", "C", "D"].map(str::to_owned);
    let track = Rect::from_min_size(pos2(16.0, 100.0), vec2(388.0, TRACK_HEIGHT));
    let tree = frame(&themed(), Vec::new(), |ui| {
        segmented(
            ui,
            Id::unique("too-long"),
            track,
            "Label",
            &names,
            1,
            |_| true,
        );
    });
    let painted = painted_texts(&tree, long);
    let [text] = painted[..] else {
        panic!("painted {} times", painted.len());
    };
    assert!(text.galley.elided, "not cut");
    let segment = bounds(item(&tree, long));
    let room = segment.shrink2(vec2(space::X2, 0.0));
    let at = painted_rect(text);
    assert!(at.width() <= room.width(), "{at:?} wider than {room:?}");
    assert!(
        at.left() >= room.left() && at.right() <= room.right(),
        "{at:?}"
    );
}

#[test]
fn the_pseudo_locale_moves_nothing() {
    for style in OFFERED_STYLES {
        let rects = |locale| {
            let (tree, whole) = shown(&Strings::new(locale), &user(style));
            let mut rects = vec![whole];
            for group in groups(&tree) {
                rects.push(bounds(group));
                rects.extend(children(&tree, group).into_iter().map(bounds));
            }
            rects
        };
        assert_eq!(rects(Locale::Pseudo), rects(Locale::En), "{style:?}");
    }
}

fn with_background(background: BackgroundEffect) -> UserSettings {
    UserSettings {
        background,
        ..UserSettings::default()
    }
}

/// The 배경 group, named by `strings`.
fn background_group<'t>(tree: &'t Tree, strings: &Strings) -> &'t Node {
    group_named(tree, &strings.label(BACKGROUND_ID))
}

/// The 배경 group, the last from the top, and its segments' names.
fn background_names(tree: &Tree) -> (Option<String>, Vec<String>) {
    let groups = groups(tree);
    let group = groups[groups.len() - 1];
    let names = children(tree, group)
        .into_iter()
        .map(|node| node.label().unwrap_or_default().to_owned())
        .collect();
    (group.label().map(str::to_owned), names)
}

#[test]
fn the_background_group_has_three_segments() {
    for (locale, label, names) in [
        (Locale::Ko, "배경", ["그대로", "흐림", "이미지"]),
        (Locale::En, "Background", ["As is", "Blur", "Image"]),
    ] {
        let (tree, _) = shown(&Strings::new(locale), &UserSettings::default());
        let (found_label, found) = background_names(&tree);
        assert_eq!(found_label.as_deref(), Some(label), "{locale:?}");
        assert_eq!(found, names, "{locale:?}");
    }
}

#[test]
fn the_chosen_background_follows_the_setting() {
    let strings = english();
    for (effect, name) in [
        (BackgroundEffect::None, "As is"),
        (BackgroundEffect::Blur, "Blur"),
        (BackgroundEffect::Picture, "Image"),
    ] {
        let (tree, _) = shown(&strings, &with_background(effect));
        let group = background_group(&tree, &strings);
        assert_eq!(toggled(&tree, group), [name], "{effect:?}");
    }
}

#[test]
fn a_click_on_a_background_segment_returns_the_setting() {
    let strings = english();
    let start = UserSettings {
        colour: Swatch::Sky,
        ..user(CoverStyle::Emoji)
    };
    for (name, effect) in [
        ("Blur", BackgroundEffect::Blur),
        ("Image", BackgroundEffect::Picture),
    ] {
        let chosen = click_item(&strings, &start, name);
        let expected = UserSettings {
            background: effect,
            ..start
        };
        assert_eq!(chosen, Some(expected), "{name}");
    }
    let back = click_item(&strings, &with_background(BackgroundEffect::Blur), "As is");
    assert_eq!(back, Some(UserSettings::default()));
}

// The refusal: the background model is not usable.

/// One pass of the controls without the background model, in `theme`.
fn refused_in(theme: egui::Theme, strings: &Strings, user: &UserSettings) -> (Tree, Rect) {
    let ctx = themed();
    ctx.set_theme(theme);
    let (tree, _, rect) = draw_with(
        &ctx,
        (strings, user, false),
        &mut EmojiPictures::new(),
        Vec::new(),
    );
    (tree, rect)
}

fn refused(strings: &Strings, user: &UserSettings) -> (Tree, Rect) {
    refused_in(egui::Theme::Light, strings, user)
}

#[test]
fn without_the_model_only_none_can_be_chosen() {
    let strings = english();
    let (tree, _) = refused(&strings, &UserSettings::default());
    let disabled: Vec<(String, bool)> = children(&tree, background_group(&tree, &strings))
        .into_iter()
        .map(|node| {
            (
                node.label().unwrap_or_default().to_owned(),
                node.is_disabled(),
            )
        })
        .collect();
    let expected = [("As is", false), ("Blur", true), ("Image", true)]
        .map(|(name, off)| (name.to_owned(), off));
    assert_eq!(disabled, expected);
    for name in ["Blur", "Image"] {
        let ctx = themed();
        let mut pictures = EmojiPictures::new();
        let user = UserSettings::default();
        let at = bounds(item(&tree, name)).center();
        let mut chosen = None;
        click(&ctx, at, |ui| {
            let choices = (&user, false, Covering::On);
            let row = (&mut pictures, &OwnRow::default());
            chosen = chosen.or(controls(ui, &strings, choices, row, false, false, true).chosen);
        });
        assert_eq!(chosen, None, "{name}");
    }
}

/// Tab reaches the 배경 group and chooses nothing on the way; Left steps
/// over 흐림 to 그대로, and Right from there finds nothing to step to.
#[test]
fn a_stored_picture_reaches_none_by_arrow_when_refused() {
    use egui::Key;
    let strings = english();
    let mut user = with_background(BackgroundEffect::Picture);
    let returned = refused_tab_then(&strings, &mut user, &[Key::ArrowLeft]);
    assert_eq!(returned, [UserSettings::default()]);
    // Tab into 배경 again with 그대로 chosen: arriving chooses nothing, and
    // Right from 그대로 finds nothing to step to.
    let returned = refused_tab_then(&strings, &mut user, &[Key::ArrowRight, Key::ArrowRight]);
    assert!(returned.is_empty(), "{returned:?}");
    assert_eq!(user.background, BackgroundEffect::None);
}

/// Without the background model, in a new context: Tab until 배경 has the
/// focus, then one pass per key of `keys`. Every choice returned on the
/// way, each one applied to `user` before the next pass.
fn refused_tab_then(
    strings: &Strings,
    user: &mut UserSettings,
    keys: &[egui::Key],
) -> Vec<UserSettings> {
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let mut returned = Vec::new();
    let mut pass = |events| {
        let (tree, chosen, _) = draw_with(&ctx, (strings, &*user, false), &mut pictures, events);
        if let Some(next) = chosen {
            returned.push(next);
            *user = next;
        }
        tree
    };
    tab_until(&mut pass, "Background");
    for key in keys {
        pass(crate::window::test_support::key(*key));
    }
    returned
}

#[test]
fn a_stored_effect_stays_chosen_when_refused() {
    let strings = english();
    for (effect, name) in [
        (BackgroundEffect::Blur, "Blur"),
        (BackgroundEffect::Picture, "Image"),
    ] {
        let ctx = themed();
        let user = with_background(effect);
        let (tree, chosen, _) = draw_with(
            &ctx,
            (&strings, &user, false),
            &mut EmojiPictures::new(),
            Vec::new(),
        );
        assert_eq!(chosen, None, "{name}");
        let group = background_group(&tree, &strings);
        assert_eq!(toggled(&tree, group), [name], "{name}");
        assert!(item(&tree, name).is_disabled(), "{name}");
    }
}

/// A segment's fill (the chosen one's, if painted) and its text's colour.
fn segment_look(tree: &Tree, name: &str) -> (Option<Color32>, Color32) {
    let rect = bounds(item(tree, name));
    let mut fill = None;
    each_shape(tree, &mut |shape| {
        if let Shape::Rect(shape) = shape
            && shape.rect == rect
            && shape.fill != Color32::TRANSPARENT
        {
            fill = Some(shape.fill);
        }
    });
    let painted = painted_texts(tree, name);
    let [text] = painted[..] else {
        panic!("{name}: painted {} times", painted.len());
    };
    (fill, text.galley.job.sections[0].format.color)
}

const THEMES: [egui::Theme; 2] = [egui::Theme::Light, egui::Theme::Dark];

#[test]
fn a_chosen_refused_segment_keeps_its_fill_with_muted_text() {
    for theme in THEMES {
        let palette = tokens::palette(theme);
        let (tree, _) = refused_in(theme, &english(), &with_background(BackgroundEffect::Blur));
        let expected = (
            Some(palette.palette_gray_00.color32()),
            palette.fg_neutral_muted.color32(),
        );
        assert_eq!(segment_look(&tree, "Blur"), expected, "{theme:?}");
    }
}

#[test]
fn a_refused_segment_that_is_not_chosen_is_dimmed() {
    for theme in THEMES {
        let palette = tokens::palette(theme);
        let dimmed = (None, palette.fg_disabled.color32());
        let (tree, _) = refused_in(theme, &english(), &with_background(BackgroundEffect::Blur));
        assert_eq!(segment_look(&tree, "Image"), dimmed, "{theme:?}");
        let (tree, _) = refused_in(theme, &english(), &UserSettings::default());
        for name in ["Blur", "Image"] {
            assert_eq!(segment_look(&tree, name), dimmed, "{theme:?} {name}");
        }
    }
}

#[test]
fn enabled_segments_look_as_before() {
    for theme in THEMES {
        let palette = tokens::palette(theme);
        let chosen = (
            Some(palette.palette_gray_00.color32()),
            palette.fg_neutral.color32(),
        );
        let other = (None, palette.fg_neutral_muted.color32());
        let ctx = themed();
        ctx.set_theme(theme);
        let blur = with_background(BackgroundEffect::Blur);
        let (tree, _, _) = draw(&ctx, &english(), &blur, &mut EmojiPictures::new());
        assert_eq!(segment_look(&tree, "Blur"), chosen, "{theme:?}");
        assert_eq!(segment_look(&tree, "As is"), other, "{theme:?}");
        assert_eq!(segment_look(&tree, "Image"), other, "{theme:?}");
        // The one enabled segment of a refused row.
        let (tree, _) = refused_in(theme, &english(), &blur);
        assert_eq!(segment_look(&tree, "As is"), other, "{theme:?}");
        let (tree, _) = refused_in(theme, &english(), &UserSettings::default());
        assert_eq!(segment_look(&tree, "As is"), chosen, "{theme:?}");
    }
}

#[test]
fn the_reason_is_drawn_uncut_in_every_language() {
    for locale in Locale::SHIPPED {
        let strings = Strings::new(locale);
        let reason = strings.label(BACKGROUND_UNAVAILABLE_ID);
        let (tree, _) = refused(&strings, &UserSettings::default());
        let painted = painted_texts(&tree, &reason);
        let [text] = painted[..] else {
            panic!("{locale:?}: painted {} times", painted.len());
        };
        println!(
            "{locale:?}: the reason is {} px wide",
            text.galley.rect.width()
        );
        assert!(
            !text.galley.elided,
            "{locale:?}: cut: {BACKGROUND_UNAVAILABLE_ID} {reason:?}, painted {} pt, whole {:.1} pt, allowed {:.1} pt",
            text.galley.rect.width(),
            whole_width(&text.galley),
            text.galley.job.wrap.max_width
        );
    }
}

/// The reason, at the right end of the 배경 label row, never runs into the
/// label or past the row: under the pseudo-locale both texts are long, and
/// the reason is painted cut with an ellipsis in the width left to it (the
/// other allowed outcome, nothing painted, needs a narrower row).
#[test]
fn the_reason_stays_inside_the_row_under_the_pseudo_locale() {
    let strings = Strings::new(Locale::Pseudo);
    let (tree, whole) = refused(&strings, &UserSettings::default());
    let label = painted_texts(&tree, &strings.label(BACKGROUND_ID));
    let [label] = label[..] else {
        panic!("the label painted {} times", label.len());
    };
    let label = painted_rect(label);
    let reason = painted_texts(&tree, &strings.label(BACKGROUND_UNAVAILABLE_ID));
    let [reason] = reason[..] else {
        panic!("the reason painted {} times", reason.len());
    };
    let at = painted_rect(reason);
    let right = whole.right() - space::X4;
    assert!(
        at.left() >= label.right() + space::X2 - 0.5,
        "{at:?} {label:?}"
    );
    assert!(at.right() <= right + 0.5, "{at:?} {right}");
    assert!(
        (at.right() - right).abs() < 0.5,
        "not right-aligned: {at:?}"
    );
    // At the window's width the pseudo-locale's reason is painted, cut.
    assert!(reason.galley.elided, "{at:?}");
}

/// A label row too narrow to hold even the ellipsis after the label paints
/// no reason, still paints the label, and leaves the same room below as a
/// row with room for the reason.
#[test]
fn a_row_too_narrow_for_the_reason_paints_none() {
    let strings = english();
    let label = strings.label(BACKGROUND_ID);
    let reason = strings.label(BACKGROUND_UNAVAILABLE_ID);
    let row = |width: f32| Rect::from_min_size(pos2(16.0, 100.0), vec2(width, GROUP_HEIGHT));
    let mut below = Vec::new();
    let mut trees = Vec::new();
    for width in [20.0, 388.0] {
        let tree = frame(&themed(), Vec::new(), |ui| {
            below.push(label_row_with_reason(ui, row(width), &label, &reason));
        });
        trees.push(tree);
    }
    let [narrow, wide] = &trees[..] else {
        panic!("two rows");
    };
    assert!(
        painted_texts(narrow, &reason).is_empty(),
        "the reason is painted"
    );
    assert_eq!(painted_texts(narrow, &label).len(), 1, "no label");
    assert_eq!(
        painted_texts(wide, &reason).len(),
        1,
        "the control: no reason"
    );
    assert_eq!(below[0].top(), below[1].top());
    assert_eq!(below[0].bottom(), below[1].bottom());
}

/// Every rect of the controls, all groups and items with their own.
fn every_rect(tree: &Tree, whole: Rect) -> Vec<Rect> {
    let mut rects = vec![whole];
    for group in groups(tree) {
        rects.push(bounds(group));
        rects.extend(children(tree, group).into_iter().map(bounds));
    }
    rects
}

#[test]
fn the_refusal_changes_no_height() {
    for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
        let strings = Strings::new(locale);
        for style in OFFERED_STYLES {
            let settings = UserSettings {
                background: BackgroundEffect::Picture,
                ..user(style)
            };
            let (tree, whole) = shown(&strings, &settings);
            let offered = every_rect(&tree, whole);
            let (tree, whole) = refused(&strings, &settings);
            assert_eq!(every_rect(&tree, whole), offered, "{locale:?} {style:?}");
        }
    }
}

#[test]
fn the_disabled_segments_carry_the_reason_as_their_description() {
    for locale in Locale::SHIPPED {
        let strings = Strings::new(locale);
        let detail = strings.label(BACKGROUND_UNAVAILABLE_DETAIL_ID);
        let (tree, _) = refused(&strings, &with_background(BackgroundEffect::Blur));
        let found: Vec<Option<&str>> = children(&tree, background_group(&tree, &strings))
            .into_iter()
            .map(Node::description)
            .collect();
        assert_eq!(
            found,
            [None, Some(detail.as_str()), Some(detail.as_str())],
            "{locale:?}"
        );
    }
}

#[test]
fn with_the_model_there_is_no_reason_and_no_description() {
    for locale in Locale::SHIPPED {
        let strings = Strings::new(locale);
        let (tree, _) = shown(&strings, &with_background(BackgroundEffect::Blur));
        let reason = strings.label(BACKGROUND_UNAVAILABLE_ID);
        assert!(painted_texts(&tree, &reason).is_empty(), "{locale:?}");
        let group = background_group(&tree, &strings);
        for node in children(&tree, group) {
            assert_eq!(node.description(), None, "{locale:?}");
            assert!(!node.is_disabled(), "{locale:?}");
        }
    }
}

// The link 이미지 바꾸기 on the 배경 row's label line.

/// One pass of the controls with pictures to pick, the model usable when
/// `has_segmenter`; the tree, the output and the rect.
fn draw_link(
    ctx: &egui::Context,
    (strings, user, has_segmenter): (&Strings, &UserSettings, bool),
    pictures: &mut EmojiPictures,
    events: Vec<egui::Event>,
) -> (Tree, ControlsOutput, Rect) {
    draw_picking(ctx, (strings, user, has_segmenter, true), pictures, events)
}

/// [`draw_link`], with pictures to pick only when `can_pick`.
fn draw_picking(
    ctx: &egui::Context,
    (strings, user, has_segmenter, can_pick): (&Strings, &UserSettings, bool, bool),
    pictures: &mut EmojiPictures,
    events: Vec<egui::Event>,
) -> (Tree, ControlsOutput, Rect) {
    let mut output = ControlsOutput::default();
    let mut rect = Rect::NOTHING;
    let tree = frame(ctx, events, |ui| {
        let scope = ui.scope(|ui| {
            controls(
                ui,
                strings,
                (user, false, Covering::On),
                (&mut *pictures, &OwnRow::default()),
                has_segmenter,
                can_pick,
                true,
            )
        });
        output = scope.inner;
        rect = scope.response.rect;
    });
    (tree, output, rect)
}

/// One pass under 이미지 with the model and pictures.
fn with_link(strings: &Strings) -> (Tree, ControlsOutput, Rect) {
    let user = with_background(BackgroundEffect::Picture);
    draw_link(
        &themed(),
        (strings, &user, true),
        &mut EmojiPictures::new(),
        Vec::new(),
    )
}

fn link(tree: &Tree) -> Option<&Node> {
    tree.of_role(Role::Link)
}

/// The lines inside `area` drawn as Lucide's chevron in an 18-pt box,
/// wherever it is placed and in whatever colour.
fn chevrons_in(tree: &Tree, area: Rect) -> usize {
    let model = icons::shapes(Icon::ChevronRight, Pos2::ZERO, 18.0, Color32::WHITE);
    let Some(Shape::Path(model)) = model.first() else {
        panic!("the chevron draws no line")
    };
    let mut found = 0;
    each_shape(tree, &mut |shape| {
        if let Shape::Path(path) = shape
            && path.points.len() == model.points.len()
            && path.points.iter().all(|point| area.contains(*point))
            && path.points.iter().zip(&model.points).all(|(at, like)| {
                let moved = *at - path.points[0];
                (moved - (*like - model.points[0])).length() < 1e-3
            })
        {
            found += 1;
        }
    });
    found
}

/// The label line above `group`: where a row's right-end text stands.
fn label_line(group: &Node) -> Rect {
    let top = bounds(group).top() - space::X2 - tokens::T4_MEDIUM.line_height;
    Rect::from_min_max(
        pos2(bounds(group).left(), top),
        pos2(bounds(group).right(), bounds(group).top()),
    )
}

#[test]
fn the_link_shows_only_under_the_picture_effect_with_the_model_and_pictures() {
    let strings = english();
    let text = strings.label(BACKGROUND_CHANGE_ID);
    for effect in BACKGROUND_EFFECTS {
        for has_segmenter in [true, false] {
            for can_pick in [true, false] {
                let user = with_background(effect);
                let ctx = themed();
                let mut pictures = EmojiPictures::new();
                let shown_with = (&strings, &user, has_segmenter, can_pick);
                let (tree, _, _) = draw_picking(&ctx, shown_with, &mut pictures, vec![]);
                let shown = effect == BackgroundEffect::Picture && has_segmenter && can_pick;
                let case = format!("{effect:?} {has_segmenter} {can_pick}");
                assert_eq!(link(&tree).is_some(), shown, "{case}");
                assert_eq!(
                    painted_texts(&tree, &text).len(),
                    usize::from(shown),
                    "{case}"
                );
            }
        }
    }
}

#[test]
fn the_link_is_a_link_with_a_chevron_and_opens_by_click_and_by_keys() {
    let strings = english();
    let text = strings.label(BACKGROUND_CHANGE_ID);
    let (tree, output, _) = with_link(&strings);
    assert!(!output.change_picture);
    let node = link(&tree).expect("no link");
    assert_eq!(node.label(), Some(text.as_str()));
    let rect = bounds(node);
    assert_eq!(chevrons_in(&tree, rect), 1);
    let background = background_group(&tree, &strings);
    assert!(rect.bottom() <= bounds(background).top(), "{rect:?}");
    assert!((rect.right() - bounds(background).right()).abs() < 0.5);

    let user = with_background(BackgroundEffect::Picture);
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    draw_link(&ctx, (&strings, &user, true), &mut pictures, vec![]);
    let mut opened = false;
    click(&ctx, rect.center(), |ui| {
        let choices = (&user, false, Covering::On);
        let row = (&mut pictures, &OwnRow::default());
        opened |= controls(ui, &strings, choices, row, true, true, true).change_picture;
    });
    assert!(opened, "a click did not open");

    // Tab reaches the link (after the style group and the middle row).
    let ctx = themed();
    let mut pass = |events| draw_link(&ctx, (&strings, &user, true), &mut pictures, events);
    tab_until(|events| pass(events).0, &text);
    let (tree, _, _) = pass(vec![]);
    assert_eq!(tree.focus.as_ref().map(Node::role), Some(Role::Link));
    for key in [egui::Key::Enter, egui::Key::Space] {
        let (_, output, _) = pass(crate::window::test_support::key(key));
        assert!(output.change_picture, "{key:?}");
    }
}

#[test]
fn the_link_always_shows_its_chevron() {
    for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
        let (tree, _, _) = with_link(&Strings::new(locale));
        let rect = bounds(link(&tree).expect("no link"));
        assert_eq!(chevrons_in(&tree, rect), 1, "{locale:?}");
    }
    // Exactly the icon's shapes, at the box's centre at the link's right
    // end, in `fg-neutral`, opaque in both themes.
    let strings = english();
    let user = with_background(BackgroundEffect::Picture);
    for theme in THEMES {
        let colour = tokens::palette(theme).fg_neutral.color32();
        assert_eq!(colour.a(), 255, "{theme:?}");
        let ctx = themed();
        ctx.set_theme(theme);
        let picking = (&strings, &user, true);
        let (tree, _, _) = draw_link(&ctx, picking, &mut EmojiPictures::new(), vec![]);
        let rect = bounds(link(&tree).expect("no link"));
        let centre = pos2(rect.right() - 9.0, rect.center().y);
        assert!(
            icons::is_painted(&tree, Icon::ChevronRight, centre, 18.0, colour),
            "{theme:?}"
        );
    }
}

/// The chosen emoji's name and the refusal's sentence stand at the same
/// place as the link and never carry a chevron (nor does the mask row's
/// label row, which paints no name).
#[test]
fn plain_right_end_texts_carry_no_chevron() {
    let strings = english();
    for (style, group) in [
        (CoverStyle::Mask, "Mask colour"),
        (CoverStyle::Emoji, "Emoji"),
    ] {
        let (tree, _) = shown(&strings, &user(style));
        let middle = group_named(&tree, group);
        assert_eq!(chevrons_in(&tree, label_line(middle)), 0, "{style:?}");
    }
    let user = with_background(BackgroundEffect::Picture);
    let (tree, _) = refused(&strings, &user);
    let background = background_group(&tree, &strings);
    assert_eq!(chevrons_in(&tree, label_line(background)), 0);
}

#[test]
fn the_link_and_the_refusal_never_stand_together() {
    let strings = english();
    let user = with_background(BackgroundEffect::Picture);
    let ctx = themed();
    let (tree, _, _) = draw_link(
        &ctx,
        (&strings, &user, false),
        &mut EmojiPictures::new(),
        vec![],
    );
    assert!(link(&tree).is_none());
    let reason = strings.label(BACKGROUND_UNAVAILABLE_ID);
    assert_eq!(painted_texts(&tree, &reason).len(), 1);
    let text = strings.label(BACKGROUND_CHANGE_ID);
    assert!(painted_texts(&tree, &text).is_empty());
}

#[test]
fn the_link_changes_no_height() {
    let strings = english();
    let user = with_background(BackgroundEffect::Picture);
    let (tree, offered) = shown(&strings, &user);
    let (linked_tree, _, linked) = with_link(&strings);
    assert_eq!(linked, offered);
    assert_eq!(every_rect(&linked_tree, linked), every_rect(&tree, offered));
}

#[test]
fn the_link_fits_uncut_in_every_language() {
    for locale in Locale::SHIPPED {
        let strings = Strings::new(locale);
        let text = strings.label(BACKGROUND_CHANGE_ID);
        let (tree, _, _) = with_link(&strings);
        let painted = painted_texts(&tree, &text);
        let [shape] = painted[..] else {
            panic!("{locale:?}: painted {} times", painted.len());
        };
        assert!(!shape.galley.elided, "{locale:?}: cut");
        println!("{locale:?}: {} wide", painted_rect(shape).width());
    }
}

#[test]
fn the_link_hover_fills_its_rect() {
    let strings = english();
    let user = with_background(BackgroundEffect::Picture);
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let (tree, _, _) = draw_link(&ctx, (&strings, &user, true), &mut pictures, vec![]);
    let rect = bounds(link(&tree).expect("no link"));
    let fill = tokens::palette(egui::Theme::Light)
        .bg_neutral_weak_alpha
        .color32();
    let filled = |tree: &Tree| {
        let mut found = 0;
        each_shape(tree, &mut |shape| {
            if let Shape::Rect(shape) = shape
                && shape.rect == rect
                && shape.fill == fill
            {
                found += 1;
            }
        });
        found
    };
    assert_eq!(filled(&tree), 0, "filled without a hover");
    let moved = vec![egui::Event::PointerMoved(rect.center())];
    draw_link(&ctx, (&strings, &user, true), &mut pictures, moved);
    let (tree, _, _) = draw_link(&ctx, (&strings, &user, true), &mut pictures, vec![]);
    assert_eq!(filled(&tree), 1);
}

/// A click on 이미지 paints the link at once; its node follows on the next
/// pass, so the keyboard order stays the order seen.
#[test]
fn choosing_the_picture_effect_paints_the_link_in_the_same_pass() {
    let strings = english();
    let text = strings.label(BACKGROUND_CHANGE_ID);
    let user = with_background(BackgroundEffect::None);
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let (tree, _, _) = draw_link(&ctx, (&strings, &user, true), &mut pictures, vec![]);
    let at = bounds(item(&tree, "Image")).center();
    let mut chosen = None;
    let tree = click(&ctx, at, |ui| {
        let choices = (&user, false, Covering::On);
        let row = (&mut pictures, &OwnRow::default());
        let output = controls(ui, &strings, choices, row, true, true, true);
        chosen = chosen.or(output.chosen);
    });
    assert_eq!(
        chosen.map(|it| it.background),
        Some(BackgroundEffect::Picture)
    );
    assert_eq!(painted_texts(&tree, &text).len(), 1);
    assert!(link(&tree).is_none(), "the node came in the same pass");
}

/// The link's node carries the id the App gives the focus to, and
/// [`link_drawn`] says exactly when the node is there.
#[test]
fn the_link_has_its_public_id_and_link_drawn_is_its_condition() {
    let (tree, _, _) = with_link(&english());
    let at = tree.nodes.iter().position(|node| node.role() == Role::Link);
    let at = at.expect("no link");
    assert_eq!(tree.ids[at], background_link().accesskit_id());
    let strings = english();
    for effect in BACKGROUND_EFFECTS {
        for has_segmenter in [true, false] {
            for can_pick in [true, false] {
                let user = with_background(effect);
                let shown_with = (&strings, &user, has_segmenter, can_pick);
                let mut pictures = EmojiPictures::new();
                let (tree, _, _) = draw_picking(&themed(), shown_with, &mut pictures, vec![]);
                let case = format!("{effect:?} {has_segmenter} {can_pick}");
                let drawn = link_drawn(effect, has_segmenter, can_pick);
                assert_eq!(link(&tree).is_some(), drawn, "{case}");
            }
        }
    }
}

/// Whether `tree` paints the focus ring's stroke round `area`.
fn ring_round_link(tree: &Tree, area: Rect) -> bool {
    let ring = tokens::palette(egui::Theme::Light)
        .stroke_focus_ring
        .color32();
    let mut found = false;
    each_shape(tree, &mut |shape| {
        if let Shape::Rect(shape) = shape
            && shape.stroke.color == ring
            && shape.rect.contains_rect(area)
        {
            found = true;
        }
    });
    found
}

/// The focused link draws its ring only when the caller says so: a focus
/// the App gave it after a return made with the pointer shows none.
#[test]
fn a_focused_link_draws_its_ring_only_when_told() {
    let strings = english();
    let user = with_background(BackgroundEffect::Picture);
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let mut pass = |events, ring| {
        frame(&ctx, events, |ui| {
            controls(
                ui,
                &strings,
                (&user, false, Covering::On),
                (&mut pictures, &OwnRow::default()),
                true,
                true,
                ring,
            );
        })
    };
    tab_until(
        |events| pass(events, true),
        &strings.label(BACKGROUND_CHANGE_ID),
    );
    let tree = pass(vec![], true);
    assert_eq!(tree.focus.as_ref().map(Node::role), Some(Role::Link));
    let rect = bounds(link(&tree).expect("no link"));
    assert!(ring_round_link(&tree, rect), "no ring when told to draw it");
    let tree = pass(vec![], false);
    assert_eq!(tree.focus.as_ref().map(Node::role), Some(Role::Link));
    assert!(!ring_round_link(&tree, rect), "a ring when told not to");
}

// The 마스크 row: two shape buttons, a divider, the six swatches.

/// The group named `label`.
fn group_named<'t>(tree: &'t Tree, label: &str) -> &'t Node {
    groups(tree)
        .into_iter()
        .find(|group| group.label() == Some(label))
        .unwrap_or_else(|| panic!("no group {label:?}"))
}

/// The middle slot as the controls place it, found from the groups above
/// and below it (the first and the last, in any language): `space-x4`
/// under the style group's track, and `space-x4` above the 배경 group's
/// label row; the controls' side margins.
fn slot_of(tree: &Tree, whole: Rect) -> Rect {
    let groups = groups(tree);
    let style = bounds(groups[0]);
    let background = bounds(groups[groups.len() - 1]);
    let label_row = tokens::T4_MEDIUM.line_height + space::X2;
    Rect::from_min_max(
        pos2(whole.left() + space::X4, style.bottom() + space::X4),
        pos2(
            whole.right() - space::X4,
            background.top() - label_row - space::X4,
        ),
    )
}

/// The part of `slot` below its label row and the group's gap: where a
/// row of items starts.
fn below_the_label_row(slot: Rect) -> Rect {
    let top = slot.top() + tokens::T4_MEDIUM.line_height + space::X2;
    Rect::from_min_max(pos2(slot.left(), top), slot.max)
}

/// The slot and the 마스크 row's rects, under the default settings.
fn mask_row_in_the_slot() -> (Rect, Rect, MaskRowRects) {
    let (tree, whole) = shown(&english(), &UserSettings::default());
    let slot = slot_of(&tree, whole);
    (whole, slot, mask_row_rects(below_the_label_row(slot)))
}

/// The outer edge of the focus ring round `item`: 2 px out, 2 px wide.
fn ring_of(item: Rect) -> Rect {
    item.expand(4.0)
}

/// The rect of the `.picked` badge on `tile`, its white edge included.
fn badge_of(tile: Rect) -> Rect {
    let centre = pos2(
        tile.right() + BADGE_OVERHANG - BADGE / 2.0,
        tile.top() - BADGE_OVERHANG + BADGE / 2.0,
    );
    let side = BADGE + 2.0 * BADGE_EDGE;
    Rect::from_center_size(centre, vec2(side, side))
}

/// Every item of the row, shapes first.
fn row_items_of(rects: &MaskRowRects) -> Vec<Rect> {
    rects
        .shapes
        .iter()
        .chain(&rects.swatches)
        .copied()
        .collect()
}

#[test]
fn the_mask_row_lies_inside_the_slot_below_the_label_line() {
    let (whole, slot, rects) = mask_row_in_the_slot();
    let label_line = slot.top() + tokens::T4_MEDIUM.line_height;
    let mut inside: Vec<Rect> = row_items_of(&rects);
    inside.push(rects.divider);
    inside.extend(rects.shapes.map(badge_of));
    for rect in inside {
        assert!(slot.contains_rect(rect), "{rect:?} not in {slot:?}");
        assert!(rect.top() >= label_line, "{rect:?} above {label_line}");
    }
    // The first item's ring reaches 4 px into the 16 px side margin, as the
    // first swatch's and the first emoji tile's always have: on the left it
    // stays inside the controls' own rect.
    for item in row_items_of(&rects) {
        let ring = ring_of(item);
        assert!(ring.top() >= label_line, "{ring:?} above {label_line}");
        assert!(ring.bottom() <= slot.bottom(), "{ring:?} below {slot:?}");
        assert!(ring.right() <= slot.right(), "{ring:?} right of {slot:?}");
        assert!(ring.left() >= whole.left(), "{ring:?} left of {whole:?}");
    }
}

#[test]
fn nothing_in_the_mask_row_overlaps() {
    let (_, _, rects) = mask_row_in_the_slot();
    let items = row_items_of(&rects);
    let rings: Vec<Rect> = items.iter().copied().map(ring_of).collect();
    for (i, ring) in rings.iter().enumerate() {
        for (j, other) in rings.iter().enumerate().skip(i + 1) {
            assert!(
                !ring.intersects(*other),
                "rings {i} and {j}: {ring:?} {other:?}"
            );
        }
        assert!(!ring.intersects(rects.divider), "ring {i} on the divider");
    }
    // The badge on either shape touches nothing but its own button's ring.
    for (index, shape) in rects.shapes.iter().enumerate() {
        let badge = badge_of(*shape);
        assert!(
            !badge.intersects(rects.divider),
            "badge {index} on the divider"
        );
        for (other, ring) in rings.iter().enumerate().filter(|(i, _)| *i != index) {
            assert!(!badge.intersects(*ring), "badge {index} on ring {other}");
        }
    }
}

#[test]
fn the_swatches_keep_their_size_and_step() {
    let (_, _, rects) = mask_row_in_the_slot();
    for rect in rects.swatches.iter().chain(&rects.shapes) {
        assert_eq!(rect.size(), vec2(size::SWATCH, size::SWATCH), "{rect:?}");
    }
    for pair in rects.swatches.windows(2).chain(rects.shapes.windows(2)) {
        assert_eq!(pair[1].left() - pair[0].left(), 48.0, "{pair:?}");
        assert_eq!(pair[1].top(), pair[0].top(), "{pair:?}");
    }
    assert_eq!(rects.shapes[0].top(), rects.swatches[0].top());
}

#[test]
fn every_target_of_the_mask_row_is_at_least_24_square() {
    let (_, _, rects) = mask_row_in_the_slot();
    for rect in row_items_of(&rects) {
        assert!(rect.width() >= 24.0 && rect.height() >= 24.0, "{rect:?}");
    }
}

/// The nodes Tab stops at in a pass: the groups and the link.
fn tab_stops(tree: &Tree) -> usize {
    tree.nodes
        .iter()
        .filter(|node| matches!(node.role(), Role::RadioGroup | Role::Link))
        .count()
}

/// The label of the node that has the focus in `tree`.
fn focused(tree: &Tree) -> Option<&str> {
    tree.focus.as_ref().and_then(Node::label)
}

/// `Tab`, one pass each through `pass`, until the focus is on the node
/// named `target`; the tree of that pass. Panics when the focus has been
/// through as many stops as the first pass shows without reaching it.
fn tab_until(mut pass: impl FnMut(Vec<egui::Event>) -> Tree, target: &str) -> Tree {
    let stops = tab_stops(&pass(Vec::new()));
    for _ in 0..stops {
        let tree = pass(crate::window::test_support::key(egui::Key::Tab));
        if focused(&tree) == Some(target) {
            return tree;
        }
    }
    panic!("Tab never reached {target:?}");
}

/// The label of each node Tab gives the focus to, one press per stop the
/// first pass shows.
fn tab_order(mut pass: impl FnMut(Vec<egui::Event>) -> Tree) -> Vec<String> {
    let stops = tab_stops(&pass(Vec::new()));
    (0..stops)
        .map(|_| {
            let tree = pass(crate::window::test_support::key(egui::Key::Tab));
            focused(&tree).unwrap_or_default().to_owned()
        })
        .collect()
}

#[test]
fn the_divider_is_one_pixel_between_the_groups_and_is_no_node() {
    let (tree, _) = shown(&english(), &UserSettings::default());
    let weak = LIGHT.stroke_neutral_weak.color32();
    let mut dividers = Vec::new();
    each_shape(&tree, &mut |shape| {
        if let Shape::Rect(rect) = shape
            && rect.fill == weak
        {
            dividers.push(rect.rect);
        }
    });
    let [divider] = dividers[..] else {
        panic!("{} filled rects of the divider's colour", dividers.len());
    };
    assert_eq!(divider.size(), vec2(1.0, size::SWATCH));
    let shapes = bounds(group_named(&tree, "Mask type"));
    let colours = bounds(group_named(&tree, "Mask colour"));
    assert_eq!(divider.left() - shapes.right(), space::X3);
    assert_eq!(colours.left() - divider.right(), space::X3);
    assert_eq!(divider.top(), shapes.top());
    let controls = [Role::RadioGroup, Role::RadioButton, Role::Link];
    let on_it = tree
        .nodes
        .iter()
        .filter(|node| controls.contains(&node.role()))
        .filter(|node| bounds(node).contains(divider.center()))
        .count();
    assert_eq!(on_it, 0, "a control lies on the divider");
}

#[test]
fn a_shape_press_changes_the_shape_and_nothing_else() {
    let strings = english();
    let start = UserSettings {
        colour: Swatch::Sky,
        mosaic: MosaicSize::Coarse,
        emoji: EmojiChoice::Cat,
        background: BackgroundEffect::Blur,
        ..user(CoverStyle::Mask)
    };
    let second = UserSettings {
        mask_shape: MaskKind::ThreePanel,
        ..start
    };
    assert_eq!(click_item(&strings, &start, "Second"), Some(second));
    assert_eq!(click_item(&strings, &second, "First"), Some(start));
    assert_eq!(click_item(&strings, &start, "First"), None);
}

#[test]
fn a_colour_press_changes_the_colour_and_nothing_else() {
    let strings = english();
    let start = UserSettings {
        mask_shape: MaskKind::ThreePanel,
        ..user(CoverStyle::Mask)
    };
    let blue = UserSettings {
        colour: Swatch::Blue,
        ..start
    };
    assert_eq!(click_item(&strings, &start, "Blue"), Some(blue));
}

/// The centre of each painted badge (its brand-coloured circle).
fn badge_centres(tree: &Tree) -> Vec<Pos2> {
    let brand = LIGHT.bg_brand_solid.color32();
    circles(tree)
        .into_iter()
        .filter(|circle| circle.fill == brand)
        .map(|circle| circle.center)
        .collect()
}

/// Whether `tree` paints a focus ring anywhere.
fn any_ring(tree: &Tree) -> bool {
    let ring = LIGHT.stroke_focus_ring.color32();
    let mut found = false;
    each_shape(tree, &mut |shape| {
        if let Shape::Rect(rect) = shape
            && rect.stroke.color == ring
        {
            found = true;
        }
    });
    found
}

#[test]
fn the_chosen_shape_carries_the_badge_and_no_ring() {
    let strings = english();
    for (kind, chosen, other) in [
        (MaskKind::Dental, "First", "Second"),
        (MaskKind::ThreePanel, "Second", "First"),
    ] {
        let settings = UserSettings {
            mask_shape: kind,
            ..user(CoverStyle::Mask)
        };
        let (tree, _) = shown(&strings, &settings);
        let on_chosen = badge_of(bounds(item(&tree, chosen))).center();
        assert_eq!(badge_centres(&tree), [on_chosen], "{kind:?}");
        let on_other = badge_of(bounds(item(&tree, other))).center();
        assert_ne!(on_other, on_chosen, "{kind:?}");
        assert!(!any_ring(&tree), "{kind:?}: a ring without keyboard focus");
    }
}

#[test]
fn each_shape_button_has_the_swatches_round_border() {
    let strings = english();
    for (theme, palette) in [(egui::Theme::Light, &LIGHT), (egui::Theme::Dark, &DARK)] {
        let edge = Stroke::new(1.0, palette.stroke_neutral_weak.color32());
        for chosen in ALL_MASK_SHAPES {
            let settings = UserSettings {
                mask_shape: chosen,
                ..user(CoverStyle::Mask)
            };
            let ctx = themed();
            ctx.set_theme(theme);
            let (tree, _, _) = draw(&ctx, &strings, &settings, &mut EmojiPictures::new());
            // Chosen or not, each button carries the same edge: it is not
            // the mark of choice (the badge) nor the focus ring.
            for name in ["First", "Second"] {
                let button = bounds(item(&tree, name));
                let mut found = Vec::new();
                each_shape(&tree, &mut |shape| {
                    if let Shape::Rect(rect) = shape
                        && rect.rect == button
                    {
                        found.push(rect.clone());
                    }
                });
                let border = RectShape::new(
                    button,
                    CornerRadius::same(16),
                    Color32::TRANSPARENT,
                    edge,
                    StrokeKind::Inside,
                );
                assert_eq!(found, [border], "{theme:?}, {chosen:?}: {name}");
            }
        }
    }
}

#[test]
fn the_badge_is_painted_over_the_shape_buttons_border() {
    let strings = english();
    let edge = LIGHT.stroke_neutral_weak.color32();
    let white = LIGHT.palette_static_white.color32();
    for (kind, chosen) in [
        (MaskKind::Dental, "First"),
        (MaskKind::ThreePanel, "Second"),
    ] {
        let settings = UserSettings {
            mask_shape: kind,
            ..user(CoverStyle::Mask)
        };
        let (tree, _) = shown(&strings, &settings);
        let button = bounds(item(&tree, chosen));
        let badge = badge_of(button).center();
        let outline = shape_outline(kind, button, LIGHT.fg_neutral.color32());
        let (mut border, mut disc, mut drawing) = (Vec::new(), Vec::new(), Vec::new());
        let mut index = 0;
        each_shape(&tree, &mut |shape| {
            match shape {
                Shape::Rect(rect) if rect.rect == button && rect.stroke.color == edge => {
                    border.push(index);
                }
                Shape::Circle(circle) if circle.fill == white && circle.center == badge => {
                    disc.push(index);
                }
                _ if outline.contains(shape) => drawing.push(index),
                _ => {}
            }
            index += 1;
        });
        assert_eq!(border.len(), 1, "{kind:?}: {border:?}");
        assert_eq!(disc.len(), 1, "{kind:?}: {disc:?}");
        assert_eq!(drawing.len(), outline.len(), "{kind:?}: {drawing:?}");
        let later = disc.iter().chain(&drawing);
        assert!(
            later.into_iter().all(|after| border[0] < *after),
            "{kind:?}: border {border:?}, badge {disc:?}, outline {drawing:?}"
        );
    }
}

/// The texts painted inside `area`, sorted.
fn texts_in(tree: &Tree, area: Rect) -> Vec<String> {
    let mut found = Vec::new();
    each_shape(tree, &mut |shape| {
        if let Shape::Text(text) = shape
            && area.contains_rect(painted_rect(text))
        {
            found.push(text.galley.job.text.clone());
        }
    });
    found.sort();
    found
}

/// The mask row's two titles, the shapes' and the colours', as painted in
/// `tree`; panics unless each is painted once.
fn mask_titles<'t>(tree: &'t Tree, strings: &Strings) -> [&'t TextShape; 2] {
    [MASK_SHAPE_ID, "controls-mask-colour"].map(|id| {
        let title = strings.label(id);
        let painted = painted_texts(tree, &title);
        let [text] = painted[..] else {
            panic!("{title}: painted {} times", painted.len());
        };
        text
    })
}

/// The mask slot paints a title over each of its two parts and nothing
/// else: the shapes' title at the row's left, over the shape buttons; the
/// colours' at the first swatch's left. Neither shape is named, and the
/// chosen colour's name is carried by its swatch only. Each title is
/// painted text, not a node: its group carries it as its name.
#[test]
fn the_mask_row_has_a_title_over_each_part() {
    let mut cut = Vec::new();
    for locale in Locale::SHIPPED {
        let strings = Strings::new(locale);
        let names = [MASK_SHAPE_ID, "controls-mask-colour"].map(|id| strings.label(id));
        let mut expected = names.to_vec();
        expected.sort();
        for kind in ALL_MASK_SHAPES {
            for colour in SWATCHES {
                let settings = UserSettings {
                    mask_shape: kind,
                    colour,
                    ..user(CoverStyle::Mask)
                };
                let (tree, whole) = shown(&strings, &settings);
                let texts = texts_in(&tree, slot_of(&tree, whole));
                assert_eq!(texts, expected, "{locale:?} {kind:?} {colour:?}");
            }
        }
        let (tree, whole) = shown(&strings, &user(CoverStyle::Mask));
        let slot = slot_of(&tree, whole);
        let rects = mask_row_rects(below_the_label_row(slot));
        let [shapes, colours] = mask_titles(&tree, &strings).map(painted_rect);
        assert_eq!(shapes.left(), slot.left(), "{locale:?}");
        assert_eq!(colours.left(), rects.swatches[0].left(), "{locale:?}");
        assert_eq!(
            colours.left(),
            bounds(item(&tree, &strings.label(SWATCH_IDS[0]))).left()
        );
        assert_eq!(shapes.top(), slot.top(), "{locale:?}");
        assert_eq!(colours.top(), slot.top(), "{locale:?}");
        // The shapes' title ends before the row's divider, uncut.
        let room = rects.divider.left() - space::X1;
        assert!(shapes.right() <= room, "{locale:?}: {shapes:?} vs {room}");
        for text in mask_titles(&tree, &strings) {
            if text.galley.elided {
                let room = text.galley.job.wrap.max_width;
                let whole = crate::window::test_support::whole_width(&text.galley);
                cut.push(format!(
                    "{locale:?}: cut: {:?} whole {whole:.1} pt, room {room:.1} pt",
                    text.galley.job.text
                ));
            }
        }
        for name in &names {
            let nodes: Vec<_> = tree
                .nodes
                .iter()
                .filter(|node| node.label() == Some(name) || node.value() == Some(name))
                .collect();
            let [group] = nodes[..] else {
                panic!("{locale:?} {name}: {} nodes", nodes.len());
            };
            assert_eq!(group.role(), Role::RadioGroup, "{locale:?} {name}");
        }
        // In the pass of a click on another colour too, and no shape's and
        // no colour's name is painted anywhere, not only inside the slot.
        let start = user(CoverStyle::Mask);
        let blue = strings.label("controls-colour-blue");
        let tree = clicked_tree(&strings, &start, &blue);
        assert_eq!(
            toggled(&tree, group_named(&tree, &names[1])),
            [blue.as_str()]
        );
        let texts = texts_in(&tree, slot_of(&tree, whole));
        assert_eq!(texts, expected, "{locale:?}: the pass of the click");
        for id in SWATCH_IDS.iter().chain(&MASK_SHAPE_IDS) {
            let name = strings.label(id);
            assert!(painted_texts(&tree, &name).is_empty(), "{locale:?}: {name}");
        }
    }
    assert!(cut.is_empty(), "{cut:#?}");
}

/// Each title of the mask row is laid out to its own part of the row: the
/// shapes' to the room before the divider, the colours' from the first
/// swatch to the slot's right edge. A title too long for its part is cut
/// there rather than run into the divider or past the slot.
#[test]
fn each_mask_title_is_laid_out_to_its_part_of_the_row() {
    for locale in Locale::SHIPPED {
        let strings = Strings::new(locale);
        let (tree, whole) = shown(&strings, &user(CoverStyle::Mask));
        let slot = slot_of(&tree, whole);
        let rects = mask_row_rects(below_the_label_row(slot));
        let widths = mask_titles(&tree, &strings).map(|text| text.galley.job.wrap.max_width);
        let expected = [
            rects.divider.left() - space::X1 - slot.left(),
            slot.right() - rects.swatches[0].left(),
        ];
        for (width, expected) in widths.into_iter().zip(expected) {
            assert!(
                (width - expected).abs() < 0.5,
                "{locale:?}: {width} vs {expected}"
            );
        }
    }
}

/// How far an outline's stroke reaches past the line it follows: half its
/// 1.5 px width.
const HALF_STROKE: f32 = 0.75;

/// How far a closed path's mitered corner reaches past its point: the half
/// stroke over the sine of half the corner's angle, which stays under
/// 1.1 px for corners of `SHARPEST_CORNER` degrees and wider.
const MITER_REACH: f32 = 1.1;
const SHARPEST_CORNER: f32 = 86.0;

/// What the outline rules measure of one shape, in the button's box: its
/// defining points and its segments, each with how far the stroke reaches
/// past it.
struct Reach {
    points: Vec<(Pos2, f32)>,
    segments: Vec<([Pos2; 2], f32)>,
}

/// The points of a chain and its segments (closing it when `closed`), each
/// with `allowance`.
fn chain(points: &[Pos2], closed: bool, allowance: f32) -> Reach {
    let mut segments: Vec<([Pos2; 2], f32)> = points
        .windows(2)
        .map(|pair| ([pair[0], pair[1]], allowance))
        .collect();
    if closed && let (Some(first), Some(last)) = (points.first(), points.last()) {
        segments.push(([*last, *first], allowance));
    }
    Reach {
        points: points.iter().map(|point| (*point, allowance)).collect(),
        segments,
    }
}

/// The angle in degrees at each corner of the closed path `points`.
fn corner_angles(points: &[Pos2]) -> Vec<f32> {
    let count = points.len();
    (0..count)
        .map(|index| {
            let at = points[index];
            let before = points[(index + count - 1) % count] - at;
            let after = points[(index + 1) % count] - at;
            let cosine = before.dot(after) / (before.length() * after.length());
            cosine.clamp(-1.0, 1.0).acos().to_degrees()
        })
        .collect()
}

/// The rules' view of `shape`, from the box whose left top is `origin`. A
/// curve gives its control triangle, inside which it lies. A shape kind the
/// rules do not know, an open path (its joints are not measured), a path
/// corner sharper than `SHARPEST_CORNER`, a stroke wider than the
/// outline's, a rect stroked outside its line or a rect with an unrounded
/// corner fails.
fn reach(shape: &Shape, origin: Pos2) -> Reach {
    let local = |point: Pos2| (point - origin).to_pos2();
    match shape {
        Shape::LineSegment { points, stroke } => {
            assert!(stroke.width <= OUTLINE, "{shape:?}");
            chain(&points.map(local), false, HALF_STROKE)
        }
        Shape::Path(path) => {
            assert!(path.closed, "an open path: {shape:?}");
            assert!(path.stroke.width <= OUTLINE, "{shape:?}");
            let points: Vec<Pos2> = path.points.iter().copied().map(local).collect();
            for angle in corner_angles(&points) {
                assert!(angle >= SHARPEST_CORNER, "a {angle} degree corner");
            }
            chain(&points, true, MITER_REACH)
        }
        Shape::Rect(rect) => {
            assert_eq!(rect.stroke_kind, StrokeKind::Middle, "{shape:?}");
            assert!(rect.stroke.width <= OUTLINE, "{shape:?}");
            // A square corner would miter 0.75·√2 past its point; a rounded
            // one keeps the stroke within the half stroke of the corner.
            let radius = rect.corner_radius;
            let corner_radii = [radius.nw, radius.ne, radius.sw, radius.se];
            assert!(
                corner_radii.iter().all(|radius| *radius >= 1),
                "a rect with an unrounded corner: {shape:?}"
            );
            let box_rect = rect.rect.translate(-origin.to_vec2());
            let corners = [
                box_rect.left_top(),
                box_rect.right_top(),
                box_rect.right_bottom(),
                box_rect.left_bottom(),
            ];
            chain(&corners, true, HALF_STROKE)
        }
        Shape::QuadraticBezier(curve) => {
            assert!(curve.stroke.width <= OUTLINE, "{shape:?}");
            // A quadratic lies inside its control triangle, so the
            // triangle's points and edges bound it exactly.
            chain(&curve.points.map(local), true, HALF_STROKE)
        }
        other => panic!("the outline rules do not know {other:?}"),
    }
}

/// The distance from `point` to the segment `[a, b]`.
fn distance_to_segment(point: Pos2, [a, b]: [Pos2; 2]) -> f32 {
    let along = b - a;
    let t = ((point - a).dot(along) / along.length_sq()).clamp(0.0, 1.0);
    point.distance(a + along * t)
}

#[test]
fn the_two_outlines_differ_lie_inside_the_circle_and_clear_of_the_badge() {
    let button = Rect::from_min_size(pos2(100.0, 50.0), vec2(size::SWATCH, size::SWATCH));
    // In the button's box: the circle's centre and the radius the stroke
    // stays within (4 px inside the 16 px circle); the badge's centre and
    // the radius of its disc, its white edge included.
    let centre = pos2(16.0, 16.0);
    let inner = 12.0;
    let badge = pos2(28.0, 4.0);
    let badge_disc = BADGE / 2.0 + BADGE_EDGE;
    assert_eq!(
        badge_of(Rect::from_min_size(Pos2::ZERO, button.size())).center(),
        badge
    );
    let mut outlines = Vec::new();
    for kind in ALL_MASK_SHAPES {
        let shapes = shape_outline(kind, button, Color32::BLACK);
        assert!(!shapes.is_empty(), "{kind:?}: nothing drawn");
        for shape in &shapes {
            let reach = reach(shape, button.min);
            for (point, allowance) in reach.points {
                let out = point.distance(centre) + allowance;
                assert!(
                    out <= inner,
                    "{kind:?}: {point:?} reaches {out} from the centre"
                );
            }
            for (segment, allowance) in reach.segments {
                let clear = distance_to_segment(badge, segment) - allowance;
                assert!(
                    clear >= badge_disc,
                    "{kind:?}: {segment:?} is {clear} from the badge"
                );
            }
        }
        outlines.push(shapes);
    }
    assert_ne!(outlines[0], outlines[1]);
}

/// The shapes painted inside `area`.
fn shapes_in(tree: &Tree, area: Rect) -> Vec<Shape> {
    let mut found = Vec::new();
    each_shape(tree, &mut |shape| {
        if area.contains_rect(shape.visual_bounding_rect()) {
            found.push(shape.clone());
        }
    });
    found
}

#[test]
fn each_shape_button_paints_its_own_outline() {
    let strings = english();
    let text = LIGHT.fg_neutral.color32();
    for chosen in ALL_MASK_SHAPES {
        let settings = UserSettings {
            mask_shape: chosen,
            ..user(CoverStyle::Mask)
        };
        let (tree, _) = shown(&strings, &settings);
        for (name, kind) in [
            ("First", MaskKind::Dental),
            ("Second", MaskKind::ThreePanel),
        ] {
            let button = bounds(item(&tree, name));
            let expected = shape_outline(kind, button, text);
            // The badge paints inside the button too; only the shapes equal
            // to an expected one are counted, and every one must be there.
            let painted = shapes_in(&tree, button);
            let found = expected
                .iter()
                .filter(|shape| painted.contains(shape))
                .count();
            assert_eq!(
                found,
                expected.len(),
                "{chosen:?}: {name} lacks its outline"
            );
        }
    }
}

#[test]
fn a_focused_shape_group_rings_the_chosen_button_round() {
    let ring = LIGHT.stroke_focus_ring.color32();
    for (kind, chosen) in [
        (MaskKind::Dental, "First"),
        (MaskKind::ThreePanel, "Second"),
    ] {
        let start = UserSettings {
            mask_shape: kind,
            ..user(CoverStyle::Mask)
        };
        let strings = english();
        let ctx = themed();
        let mut pictures = EmojiPictures::new();
        let mut pass = |events| draw_with(&ctx, (&strings, &start, true), &mut pictures, events);
        tab_until(|events| pass(events).0, "Mask type");
        let (tree, _, _) = pass(Vec::new());
        let mut rings = Vec::new();
        each_shape(&tree, &mut |shape| {
            if let Shape::Rect(rect) = shape
                && rect.stroke.color == ring
            {
                rings.push((rect.rect, rect.corner_radius));
            }
        });
        // `focus_ring` expands the item by its 2 px ring and rounds the
        // corners by the item's radius plus the ring: 16 + 2 for the round
        // 32 px button, as a swatch's.
        let button = bounds(item(&tree, chosen));
        assert_eq!(
            rings,
            [(button.expand(2.0), CornerRadius::same(18))],
            "{kind:?}"
        );
    }
}

/// Whether `tree` holds the shape group or a shape button.
fn has_shape_buttons(tree: &Tree) -> bool {
    tree.nodes
        .iter()
        .any(|node| matches!(node.label(), Some("Mask type" | "First" | "Second")))
}

#[test]
fn the_shape_buttons_exist_only_under_the_mask_style() {
    let strings = english();
    let (tree, _) = shown(&strings, &user(CoverStyle::Mask));
    assert!(has_shape_buttons(&tree), "none under the mask style");
    for style in [CoverStyle::Mosaic, CoverStyle::Emoji] {
        let (tree, _) = shown(&strings, &user(style));
        assert!(!has_shape_buttons(&tree), "{style:?}");
    }
    let (tree, _) = shown_covering(&strings, &user(CoverStyle::Mask), Covering::Off);
    assert!(!has_shape_buttons(&tree), "with covering off");
}

#[test]
fn the_mask_style_has_four_groups_in_tab_order() {
    let strings = english();
    let order = ["Cover style", "Mask type", "Mask colour", "Background"];
    let (tree, _) = shown(&strings, &UserSettings::default());
    let labels: Vec<_> = groups(&tree).into_iter().filter_map(Node::label).collect();
    assert_eq!(labels, order);
    let user = UserSettings::default();
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let shown = (&strings, &user, true);
    let tabbed = tab_order(|events| draw_with(&ctx, shown, &mut pictures, events).0);
    assert_eq!(tabbed, order);
    // Under 이미지 the link comes between the colours and 배경.
    let linked = with_background(BackgroundEffect::Picture);
    let ctx = themed();
    let shown = (&strings, &linked, true);
    let tabbed = tab_order(|events| draw_link(&ctx, shown, &mut pictures, events).0);
    let link = strings.label(BACKGROUND_CHANGE_ID);
    let expected = [order[0], order[1], order[2], link.as_str(), order[3]];
    assert_eq!(tabbed, expected);
}

#[test]
fn arrows_stay_inside_the_shape_group_and_do_not_wrap() {
    use crate::window::test_support::key;
    use egui::Key;
    for (kind, arrow, moved) in [
        (
            MaskKind::Dental,
            Key::ArrowRight,
            Some(MaskKind::ThreePanel),
        ),
        (MaskKind::ThreePanel, Key::ArrowLeft, Some(MaskKind::Dental)),
        (MaskKind::ThreePanel, Key::ArrowRight, None),
        (MaskKind::Dental, Key::ArrowLeft, None),
    ] {
        let start = UserSettings {
            mask_shape: kind,
            colour: Swatch::Pink,
            ..user(CoverStyle::Mask)
        };
        let strings = english();
        let ctx = themed();
        let mut pictures = EmojiPictures::new();
        let mut pass = |events| draw_with(&ctx, (&strings, &start, true), &mut pictures, events);
        tab_until(|events| pass(events).0, "Mask type");
        let (tree, chosen, _) = pass(key(arrow));
        let expected = moved.map(|mask_shape| UserSettings {
            mask_shape,
            ..start
        });
        assert_eq!(chosen, expected, "{kind:?} {arrow:?}");
        assert_eq!(focused(&tree), Some("Mask type"), "{kind:?} {arrow:?}");
    }
}

#[test]
fn the_shape_group_is_a_named_radio_group_with_ordinal_items() {
    for (locale, name, items) in [
        (Locale::En, "Mask type", ["First", "Second"]),
        (Locale::Ko, "마스크 종류", ["첫 번째", "두 번째"]),
    ] {
        let (tree, _) = shown(&Strings::new(locale), &user(CoverStyle::Mask));
        let group = group_named(&tree, name);
        assert_eq!(group.role(), Role::RadioGroup, "{locale:?}");
        // The name read aloud is the title seen over the buttons.
        assert_eq!(painted_texts(&tree, name).len(), 1, "{locale:?}");
        let found: Vec<_> = children(&tree, group)
            .into_iter()
            .map(|node| node.label().unwrap_or_default())
            .collect();
        assert_eq!(found, items, "{locale:?}");
        assert_eq!(toggled(&tree, group), [items[0]], "{locale:?}");
    }
}

#[test]
fn the_colour_group_keeps_its_label_as_its_name() {
    for (locale, name) in [(Locale::En, "Mask colour"), (Locale::Ko, "마스크 색상")] {
        let strings = Strings::new(locale);
        let (tree, _) = shown(&strings, &user(CoverStyle::Mask));
        let found: Vec<_> = children(&tree, group_named(&tree, name))
            .into_iter()
            .map(|node| node.label().unwrap_or_default().to_owned())
            .collect();
        let expected = SWATCH_IDS.map(|id| strings.label(id));
        assert_eq!(found, expected, "{locale:?}");
        assert_eq!(painted_texts(&tree, name).len(), 1, "{locale:?}");
    }
}

#[test]
fn choosing_away_stops_painting_the_link_in_the_same_pass() {
    let strings = english();
    let text = strings.label(BACKGROUND_CHANGE_ID);
    let user = with_background(BackgroundEffect::Picture);
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let (tree, _, _) = draw_link(&ctx, (&strings, &user, true), &mut pictures, vec![]);
    let at = bounds(item(&tree, "Blur")).center();
    let mut chosen = None;
    let tree = click(&ctx, at, |ui| {
        let choices = (&user, false, Covering::On);
        let row = (&mut pictures, &OwnRow::default());
        let output = controls(ui, &strings, choices, row, true, true, true);
        chosen = chosen.or(output.chosen);
    });
    assert_eq!(chosen.map(|it| it.background), Some(BackgroundEffect::Blur));
    assert!(painted_texts(&tree, &text).is_empty());
}

// The user's own picture: the seventh tile and the two links.

const OWN: EmojiChoice = EmojiChoice::Own(OwnPick::STORED);

/// A held picture as [`OwnRow::tile`] carries it: its pick, side and pixels.
type Tile = (OwnPick, u32, Arc<[u8]>);

/// A held picture of `side` under the pick `pick`: opaque, every pixel
/// distinct enough to tell a copy from a reordering.
fn own_tile(pick: u32, side: u32) -> Tile {
    let pick = OwnPick(std::num::NonZeroU32::new(pick).expect("a pick"));
    let rgba: Vec<u8> = (0..side * side)
        .flat_map(|at| [(at % 251) as u8, (at / 7 % 253) as u8, 90, 255])
        .collect();
    (pick, side, Arc::from(rgba))
}

fn own_row(tile: Option<Tile>, panel: bool) -> OwnRow {
    OwnRow { tile, panel }
}

fn with_emoji(emoji: EmojiChoice) -> UserSettings {
    UserSettings {
        emoji,
        ..user(CoverStyle::Emoji)
    }
}

/// One pass of the controls under 이모지 showing `user` and `own`.
fn draw_row(
    ctx: &egui::Context,
    (strings, user): (&Strings, &UserSettings),
    (pictures, own): (&mut EmojiPictures, &OwnRow),
    events: Vec<egui::Event>,
) -> (Tree, ControlsOutput, Rect) {
    draw_own(
        ctx,
        (strings, user, Covering::On),
        true,
        (pictures, own),
        events,
    )
}

fn draw_row_once(strings: &Strings, user: &UserSettings, own: &OwnRow) -> Tree {
    let mut pictures = EmojiPictures::new();
    draw_row(&themed(), (strings, user), (&mut pictures, own), vec![]).0
}

/// The emoji group's items' names, left to right.
fn emoji_items(tree: &Tree, strings: &Strings) -> Vec<String> {
    let group = group_named(tree, &strings.label("controls-emoji"));
    children(tree, group)
        .into_iter()
        .filter_map(Node::label)
        .map(str::to_owned)
        .collect()
}

/// The links' nodes, left to right.
fn links(tree: &Tree) -> Vec<&Node> {
    let mut found: Vec<&Node> = tree
        .nodes
        .iter()
        .filter(|node| node.role() == Role::Link)
        .collect();
    found.sort_by(|a, b| bounds(a).left().total_cmp(&bounds(b).left()));
    found
}

fn link_names(tree: &Tree) -> Vec<&str> {
    links(tree).into_iter().filter_map(Node::label).collect()
}

/// The 이모지 label row across the whole slot (the emoji group is narrower
/// than the slot; the style group's track spans it). The tiles stand
/// `space::X1` below the group's gap ([`row_items`]), so the line is that
/// much above where [`label_line`] puts it for a track.
fn emoji_label_line(tree: &Tree, strings: &Strings) -> Rect {
    let line = label_line(group_named(tree, &strings.label("controls-emoji")));
    let right = bounds(groups(tree)[0]).right();
    Rect::from_min_max(line.min, pos2(right, line.max.y)).translate(vec2(0.0, -space::X1))
}

#[test]
fn six_tiles_when_nothing_is_held_and_the_choice_is_bundled() {
    let strings = english();
    for panel in [true, false] {
        let tree = draw_row_once(
            &strings,
            &with_emoji(EmojiChoice::Cat),
            &own_row(None, panel),
        );
        let expected = EMOJI_IDS.map(|id| strings.label(id));
        assert_eq!(emoji_items(&tree, &strings), expected, "{panel}");
    }
}

#[test]
fn seven_tiles_when_a_picture_is_held_the_seventh_drawn_from_its_pixels() {
    let strings = english();
    let held = own_tile(2, 6);
    let tree = draw_row_once(
        &strings,
        &with_emoji(EmojiChoice::Cat),
        &own_row(Some(held.clone()), true),
    );
    let names = emoji_items(&tree, &strings);
    assert_eq!(names.len(), 7);
    assert_eq!(names[6], "My picture");
    assert_eq!(names[6], strings.label(OWN_ID));
    let tile = bounds(item(&tree, "My picture"));
    assert_eq!(tile.size(), vec2(size::SWATCH, size::SWATCH));
    let drawn: Vec<&RectShape> = textured(&tree)
        .into_iter()
        .filter(|it| it.rect == tile)
        .collect();
    let [drawn] = drawn[..] else {
        panic!("the own tile is drawn {} times", drawn.len())
    };
    let texture = drawn.brush.as_ref().expect("a texture").fill_texture_id;
    let (_, image) = tree
        .uploads
        .iter()
        .find(|(id, _)| *id == texture)
        .expect("the own picture uploaded");
    assert_eq!(image.size, [6, 6]);
    let expected: Vec<Color32> = held
        .2
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[r, g, b, a]| Color32::from_rgba_unmultiplied(r, g, b, a))
        .collect();
    assert_eq!(image.pixels, expected);
    // Korean names it 내 그림.
    let korean = Strings::new(Locale::Ko);
    let tree = draw_row_once(
        &korean,
        &with_emoji(EmojiChoice::Cat),
        &own_row(Some(held), true),
    );
    assert_eq!(emoji_items(&tree, &korean)[6], "내 그림");
}

#[test]
fn the_empty_tile_stands_for_a_stored_own_choice_with_nothing_held() {
    let strings = english();
    let missing = strings.label(OWN_MISSING_ID);
    assert_eq!(missing, "Your picture can't be found. Choose it again");
    let start = with_emoji(OWN);
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let own = own_row(None, true);
    let (tree, _, _) = draw_row(&ctx, (&strings, &start), (&mut pictures, &own), vec![]);
    assert_eq!(emoji_items(&tree, &strings).len(), 7);
    let node = item(&tree, "My picture");
    assert_eq!(node.toggled(), Some(Toggled::True));
    assert_eq!(node.description(), Some(missing.as_str()));
    let tile = bounds(node);
    assert!(
        textured(&tree).iter().all(|it| it.rect != tile),
        "a picture drawn"
    );
    let fill = LIGHT.bg_neutral_weak_alpha.color32();
    let mut filled = 0;
    each_shape(&tree, &mut |shape| {
        if let Shape::Rect(shape) = shape
            && shape.rect == tile
            && shape.fill == fill
        {
            filled += 1;
        }
    });
    assert_eq!(filled, 1, "the neutral fill");
    // Another tile chosen: the empty tile is gone with the own choice.
    let at = bounds(item(&tree, "Cat")).center();
    let mut chosen = None;
    click(&ctx, at, |ui| {
        let row = (&mut pictures, &own);
        chosen = chosen.or(controls(
            ui,
            &strings,
            (&start, false, Covering::On),
            row,
            true,
            false,
            true,
        )
        .chosen);
    });
    let chosen = chosen.expect("a choice");
    assert_eq!(chosen.emoji, EmojiChoice::Cat);
    let tree = draw_row_once(&strings, &chosen, &own);
    assert_eq!(emoji_items(&tree, &strings).len(), 6);
    // A held picture's tile carries no such sentence.
    let tree = draw_row_once(&strings, &start, &own_row(Some(own_tile(2, 4)), true));
    assert_eq!(item(&tree, "My picture").description(), None);
}

#[test]
fn the_own_choice_marks_the_own_tile_and_no_bundled_one() {
    let strings = english();
    for tile in [Some(own_tile(3, 4)), None] {
        let tree = draw_row_once(&strings, &with_emoji(OWN), &own_row(tile.clone(), false));
        let group = group_named(&tree, "Emoji");
        assert_eq!(toggled(&tree, group), ["My picture"], "{}", tile.is_some());
        let own = bounds(item(&tree, "My picture"));
        let centre = pos2(
            own.right() + BADGE_OVERHANG - BADGE / 2.0,
            own.top() - BADGE_OVERHANG + BADGE / 2.0,
        );
        let badges: Vec<Pos2> = circles(&tree)
            .into_iter()
            .map(|circle| circle.center)
            .collect();
        assert_eq!(badges, [centre, centre], "{}", tile.is_some());
    }
}

#[test]
fn arrows_choose_the_own_tile_as_any_other_and_ask_for_nothing() {
    use crate::window::test_support::key;
    use egui::Key;
    let strings = english();
    let held = own_row(Some(own_tile(2, 4)), true);
    for (start, arrow, expected) in [
        (EmojiChoice::Panda, Key::ArrowRight, OWN),
        (OWN, Key::ArrowLeft, EmojiChoice::Panda),
    ] {
        let user = with_emoji(start);
        let ctx = themed();
        let mut pictures = EmojiPictures::new();
        let mut pass = |events| draw_row(&ctx, (&strings, &user), (&mut pictures, &held), events);
        tab_until(|events| pass(events).0, "Emoji");
        let (_, output, _) = pass(key(arrow));
        assert_eq!(
            output.chosen.map(|it| it.emoji),
            Some(expected),
            "{start:?}"
        );
        assert_eq!(output.own, None, "{start:?}");
    }
}

#[test]
fn a_click_on_the_own_tile_chooses_it_and_asks_for_nothing() {
    let strings = english();
    let user = with_emoji(EmojiChoice::Dog);
    let held = own_row(Some(own_tile(2, 4)), true);
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let (tree, _, _) = draw_row(&ctx, (&strings, &user), (&mut pictures, &held), vec![]);
    let at = bounds(item(&tree, "My picture")).center();
    let mut output = ControlsOutput::default();
    click(&ctx, at, |ui| {
        let pass = controls(
            ui,
            &strings,
            (&user, false, Covering::On),
            (&mut pictures, &held),
            true,
            false,
            true,
        );
        output.chosen = output.chosen.or(pass.chosen);
        output.own = output.own.or(pass.own);
    });
    assert_eq!(output.chosen.map(|it| it.emoji), Some(OWN));
    assert_eq!(output.own, None);
}

#[test]
fn index_six_maps_to_the_own_choice() {
    for (index, choice) in EMOJI.into_iter().enumerate() {
        assert_eq!(emoji_choice(index), choice);
    }
    assert_eq!(emoji_choice(OWN_INDEX), OWN);
    assert_eq!(OWN_INDEX, 6);
}

/// The own links in each state, with a file panel or without: which exist,
/// their accessible names and the texts painted; never disabled, never a
/// chevron, the add/change link always under one id.
#[test]
fn the_own_links_follow_the_state_and_the_file_panel() {
    let strings = english();
    let held = Some(own_tile(2, 4));
    let cases: [(&str, EmojiChoice, Option<Tile>); 3] = [
        ("none held", EmojiChoice::Cat, None),
        ("held", EmojiChoice::Cat, held.clone()),
        ("own stored and missing", OWN, None),
    ];
    for (case, choice, tile) in cases {
        for panel in [true, false] {
            let removable = tile.is_some() || choice == OWN;
            let tree = draw_row_once(&strings, &with_emoji(choice), &own_row(tile.clone(), panel));
            let (names, texts): (Vec<&str>, Vec<&str>) = match (removable, panel) {
                (false, true) => (vec!["Add my picture"], vec!["Add my picture"]),
                (false, false) => (vec![], vec![]),
                (true, true) => (
                    vec!["Remove my picture", "Change my picture"],
                    vec!["Remove", "Change"],
                ),
                (true, false) => (vec!["Remove my picture"], vec!["Remove"]),
            };
            assert_eq!(link_names(&tree), names, "{case} {panel}");
            for text in &texts {
                assert_eq!(
                    painted_texts(&tree, text).len(),
                    1,
                    "{case} {panel}: {text}"
                );
            }
            for node in links(&tree) {
                assert!(!node.is_disabled(), "{case} {panel}");
            }
            let line = emoji_label_line(&tree, &strings);
            for node in links(&tree) {
                assert!(line.contains_rect(bounds(node)), "{case} {panel}");
            }
            assert_eq!(chevrons_in(&tree, line), 0, "{case} {panel}");
            if panel {
                let at = tree
                    .nodes
                    .iter()
                    .position(|node| node.label() == names.last().copied());
                let at = at.expect("the add/change link");
                assert_eq!(tree.ids[at], own_add_link().accesskit_id(), "{case}");
            }
        }
    }
}

#[test]
fn the_own_links_come_before_the_group_in_the_keyboard_order() {
    let strings = english();
    let user = with_emoji(EmojiChoice::Cat);
    let held = own_row(Some(own_tile(2, 4)), true);
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let order =
        tab_order(|events| draw_row(&ctx, (&strings, &user), (&mut pictures, &held), events).0);
    let expected = [
        "Cover style",
        "Remove my picture",
        "Change my picture",
        "Emoji",
        "Background",
    ];
    assert_eq!(order, expected);
}

#[test]
fn the_own_links_ask_by_click_and_by_a_first_key_press_only() {
    let strings = english();
    let user = with_emoji(EmojiChoice::Cat);
    let held = own_row(Some(own_tile(2, 4)), true);
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let (tree, output, _) = draw_row(&ctx, (&strings, &user), (&mut pictures, &held), vec![]);
    assert_eq!(output.own, None);
    for (name, ask) in [
        ("Remove my picture", OwnAsk::Remove),
        ("Change my picture", OwnAsk::Pick),
    ] {
        let at = bounds(tree.named(name).expect(name)).center();
        let mut asked = None;
        click(&ctx, at, |ui| {
            let row = (&mut pictures, &held);
            asked = asked.or(controls(
                ui,
                &strings,
                (&user, false, Covering::On),
                row,
                true,
                false,
                true,
            )
            .own);
        });
        assert_eq!(asked, Some(ask), "{name}");
    }
    let mut pass = |events| draw_row(&ctx, (&strings, &user), (&mut pictures, &held), events);
    for (name, ask) in [
        ("Remove my picture", OwnAsk::Remove),
        ("Change my picture", OwnAsk::Pick),
    ] {
        tab_until(|events| pass(events).0, name);
        for key in [egui::Key::Enter, egui::Key::Space] {
            // egui marks a press as a repeat itself, by whether the key is
            // still down: so the key is held across the first two passes.
            let event = |pressed, repeat| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat,
                modifiers: egui::Modifiers::NONE,
            };
            let (_, output, _) = pass(vec![event(true, false)]);
            assert_eq!(output.own, Some(ask), "{name} {key:?}");
            let (_, output, _) = pass(vec![event(true, true)]);
            assert_eq!(output.own, None, "{name} {key:?}: a held key's repeat");
            pass(vec![event(false, false)]);
        }
    }
}

#[test]
fn the_add_link_alone_asks_for_a_pick() {
    let strings = english();
    let user = with_emoji(EmojiChoice::Cat);
    let own = own_row(None, true);
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let (tree, _, _) = draw_row(&ctx, (&strings, &user), (&mut pictures, &own), vec![]);
    let at = bounds(tree.named("Add my picture").expect("the add link")).center();
    let mut asked = None;
    click(&ctx, at, |ui| {
        let row = (&mut pictures, &own);
        asked = asked.or(controls(
            ui,
            &strings,
            (&user, false, Covering::On),
            row,
            true,
            false,
            true,
        )
        .own);
    });
    assert_eq!(asked, Some(OwnAsk::Pick));
}

/// Both links fit the label row's right half beside the label, apart and
/// in order, in Korean, English and the pseudo locale; a text cut keeps
/// its full name on its node.
#[test]
fn the_own_links_fit_the_label_row_in_every_language() {
    for locale in Locale::SHIPPED.into_iter().chain([Locale::Pseudo]) {
        let strings = Strings::new(locale);
        let user = with_emoji(EmojiChoice::Cat);
        for tile in [None, Some(own_tile(2, 4))] {
            let tree = draw_row_once(&strings, &user, &own_row(tile.clone(), true));
            let half = link_rect(emoji_label_line(&tree, &strings));
            let rects: Vec<Rect> = links(&tree).into_iter().map(bounds).collect();
            for rect in &rects {
                assert!(
                    half.contains_rect(*rect),
                    "{locale:?}: {rect:?} outside {half:?}"
                );
                assert!(rect.width() > 0.0, "{locale:?}");
            }
            if let [remove, change] = rects[..] {
                assert!(
                    remove.right() + space::X2 <= change.left() + 0.01,
                    "{locale:?}"
                );
                assert!((change.right() - half.right()).abs() < 0.01, "{locale:?}");
            }
            let shown = if tile.is_some() {
                vec![
                    (OWN_REMOVE_ID, OWN_REMOVE_NAME_ID),
                    (OWN_CHANGE_ID, OWN_CHANGE_NAME_ID),
                ]
            } else {
                vec![(OWN_ADD_ID, OWN_ADD_ID)]
            };
            assert_eq!(
                link_names(&tree),
                shown
                    .iter()
                    .map(|(_, name)| strings.label(name))
                    .collect::<Vec<_>>()
            );
            for (text, _) in shown {
                let text = strings.label(text);
                let painted = painted_texts(&tree, &text);
                let elided = painted.iter().any(|shape| shape.galley.elided);
                assert!(
                    locale == Locale::Pseudo || (painted.len() == 1 && !elided),
                    "{locale:?}: {text} painted {} times, cut {elided}",
                    painted.len()
                );
            }
        }
    }
}

#[test]
fn the_background_link_keeps_its_chevron_beside_the_own_links() {
    let strings = english();
    let user = UserSettings {
        background: BackgroundEffect::Picture,
        ..with_emoji(EmojiChoice::Cat)
    };
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let own = own_row(Some(own_tile(2, 4)), true);
    let tree = frame(&ctx, vec![], |ui| {
        let row = (&mut pictures, &own);
        controls(
            ui,
            &strings,
            (&user, false, Covering::On),
            row,
            true,
            true,
            true,
        );
    });
    let background = tree.named("Change image").expect("the 배경 link");
    assert_eq!(chevrons_in(&tree, bounds(background)), 1);
    let line = emoji_label_line(&tree, &strings);
    assert_eq!(links(&tree).len(), 3);
    assert_eq!(chevrons_in(&tree, line), 0);
}

#[test]
fn the_own_texture_is_replaced_when_the_pick_differs_and_dropped_with_the_tile() {
    let strings = english();
    let user = with_emoji(EmojiChoice::Cat);
    let ctx = themed();
    let mut pictures = EmojiPictures::new();
    let pass = |tile: Option<Tile>, pictures: &mut EmojiPictures| {
        let own = own_row(tile, false);
        let (tree, _, _) = draw_row(&ctx, (&strings, &user), (pictures, &own), vec![]);
        tree.uploads
            .iter()
            .filter(|(_, image)| image.size == [4, 4] || image.size == [5, 5])
            .count()
    };
    assert_eq!(pass(Some(own_tile(2, 4)), &mut pictures), 1);
    let first = pictures
        .own
        .as_ref()
        .map(|(pick, texture)| (*pick, texture.id()));
    assert_eq!(
        pass(Some(own_tile(2, 4)), &mut pictures),
        0,
        "the same pick again"
    );
    assert_eq!(
        pictures
            .own
            .as_ref()
            .map(|(pick, texture)| (*pick, texture.id())),
        first
    );
    assert_eq!(pass(Some(own_tile(3, 5)), &mut pictures), 1, "a new pick");
    let second = pictures
        .own
        .as_ref()
        .map(|(pick, texture)| (*pick, texture.id()));
    assert_ne!(second, first);
    assert_eq!(second.map(|(pick, _)| pick.0.get()), Some(3));
    assert_eq!(pass(None, &mut pictures), 0);
    assert!(pictures.own.is_none(), "the texture outlived the picture");
}

#[test]
fn pixels_that_are_not_the_side_squared_give_no_texture() {
    assert!(own_image(4, &[0; 4 * 4 * 4]).is_some());
    assert!(own_image(4, &[0; 4 * 4 * 4 - 1]).is_none());
    assert!(own_image(0, &[]).is_none());
    let (pick, _, rgba) = own_tile(2, 4);
    let strings = english();
    let tree = draw_row_once(
        &strings,
        &with_emoji(OWN),
        &own_row(Some((pick, 5, rgba)), false),
    );
    let tile = bounds(item(&tree, "My picture"));
    assert!(textured(&tree).iter().all(|it| it.rect != tile));
}
