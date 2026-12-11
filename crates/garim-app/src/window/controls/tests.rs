// SPDX-License-Identifier: GPL-3.0-or-later
//! The controls under the preview, headless: the AccessKit tree, the shapes
//! painted and what a click returns. Synthetic input only; no time.

use super::*;
use crate::i18n::Locale;
use crate::theme::contrast::{luminance, ratio};
use crate::theme::tokens::{DARK, LIGHT};
use crate::window::test_support::{Tree, bounds, click, each_shape, frame, painted_texts, themed};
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

/// One pass of the controls; the tree, what they returned and their rect.
fn draw(
    ctx: &egui::Context,
    strings: &Strings,
    user: &UserSettings,
    pictures: &mut EmojiPictures,
) -> (Tree, Option<UserSettings>, Rect) {
    let mut chosen = None;
    let mut rect = Rect::NOTHING;
    let tree = frame(ctx, Vec::new(), |ui| {
        let scope = ui.scope(|ui| controls(ui, strings, user, pictures));
        chosen = scope.inner;
        rect = scope.response.rect;
    });
    (tree, chosen, rect)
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
        chosen = chosen.or(controls(ui, strings, user, &mut pictures));
    });
    chosen
}

/// The groups, top to bottom (the update lists nodes in no fixed order).
fn groups(tree: &Tree) -> Vec<&Node> {
    let mut groups: Vec<&Node> = tree
        .nodes
        .iter()
        .filter(|node| node.role() == Role::RadioGroup)
        .collect();
    groups.sort_by(|a, b| bounds(a).top().total_cmp(&bounds(b).top()));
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
        assert_eq!(groups.len(), 2, "{style:?}");
        assert_eq!(groups[0].label(), Some("Cover style"), "{style:?}");
        assert_eq!(groups[1].label(), Some(label), "{style:?}");
        let found: Vec<_> = children(&tree, groups[1])
            .into_iter()
            .map(|node| node.label().unwrap_or_default())
            .collect();
        assert_eq!(found, names, "{style:?}");
        let segments: Vec<_> = children(&tree, groups[0])
            .into_iter()
            .map(|node| node.label().unwrap_or_default())
            .collect();
        assert_eq!(segments, ["Mask", "Mosaic", "Emoji"]);
    }
}

#[test]
fn the_style_group_has_three_segments() {
    for (locale, names) in [
        (Locale::Ko, ["마스크", "모자이크", "이모지"]),
        (Locale::En, ["Mask", "Mosaic", "Emoji"]),
    ] {
        let (tree, _) = shown(&Strings::new(locale), &user(CoverStyle::Mask));
        let segments: Vec<_> = children(&tree, groups(&tree)[0])
            .into_iter()
            .map(|node| node.label().unwrap_or_default())
            .collect();
        assert_eq!(segments, names, "{locale:?}");
    }
}

/// The swatch row, labelled 마스크 색, shows under 마스크 and under no other
/// style; a `WholeFace` held in memory (a style the control does not offer)
/// shows 마스크 chosen and the same row.
#[test]
fn the_colour_row_shows_under_the_mask_only() {
    let strings = Strings::new(Locale::Ko);
    let pink = |style| UserSettings {
        colour: Swatch::Pink,
        ..user(style)
    };
    for style in [CoverStyle::Mask, CoverStyle::WholeFace] {
        let (tree, _) = shown(&strings, &pink(style));
        let groups = groups(&tree);
        assert_eq!(toggled(&tree, groups[0]), ["마스크"], "{style:?}");
        assert_eq!(groups[1].label(), Some("마스크 색"), "{style:?}");
        assert_eq!(toggled(&tree, groups[1]), ["핑크"], "{style:?}");
    }
    for style in [CoverStyle::Mosaic, CoverStyle::Emoji] {
        let (tree, _) = shown(&strings, &pink(style));
        assert_ne!(groups(&tree)[1].label(), Some("마스크 색"), "{style:?}");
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
        controls(ui, strings, user, &mut pictures);
    })
}

#[test]
fn a_mode_change_shows_the_new_middle_control_in_the_same_pass() {
    let tree = clicked_tree(&english(), &user(CoverStyle::Mask), "Mosaic");
    assert_eq!(groups(&tree)[1].label(), Some("Mosaic size"));
    assert_eq!(toggled(&tree, groups(&tree)[0]), ["Mosaic"]);
}

#[test]
fn the_chosen_name_follows_the_choice_in_the_same_pass() {
    let tree = clicked_tree(&english(), &user(CoverStyle::Mask), "Blue");
    assert_eq!(painted_texts(&tree, "Blue").len(), 1);
    assert!(
        painted_texts(&tree, "White").is_empty(),
        "the old name is painted"
    );
}

#[test]
fn every_chosen_name_fits_uncut_in_english_and_korean() {
    for locale in [Locale::En, Locale::Ko] {
        let strings = Strings::new(locale);
        let mut cases: Vec<(UserSettings, &str)> = SWATCHES
            .into_iter()
            .zip(SWATCH_IDS)
            .map(|(colour, id)| {
                (
                    UserSettings {
                        colour,
                        ..user(CoverStyle::Mask)
                    },
                    id,
                )
            })
            .collect();
        cases.extend(EMOJI.into_iter().zip(EMOJI_IDS).map(|(emoji, id)| {
            (
                UserSettings {
                    emoji,
                    ..user(CoverStyle::Emoji)
                },
                id,
            )
        }));
        for (settings, id) in cases {
            let name = strings.label(id);
            let (tree, _) = shown(&strings, &settings);
            let painted = painted_texts(&tree, &name);
            let [text] = painted[..] else {
                panic!("{locale:?} {name}: painted {} times", painted.len());
            };
            assert!(!text.galley.elided, "{locale:?} {name}: cut");
        }
    }
}

#[test]
fn changing_the_mode_keeps_the_mosaic_size_and_the_emoji() {
    let strings = english();
    let start = UserSettings {
        mosaic: MosaicSize::Coarse,
        emoji: EmojiChoice::Cat,
        colour: Swatch::Sky,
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
}

/// Every rect the controls report: their own, and each group's and item's
/// that lies outside the middle slot.
fn rects_outside_the_slot(tree: &Tree, whole: Rect) -> Vec<Rect> {
    let groups = groups(tree);
    let style = groups[0];
    let mut rects = vec![whole, bounds(style)];
    rects.extend(children(tree, style).into_iter().map(bounds));
    rects
}

#[test]
fn nothing_outside_the_slot_moves_between_modes() {
    let strings = english();
    let mut seen = Vec::new();
    for style in OFFERED_STYLES {
        let (tree, whole) = shown(&strings, &user(style));
        let slot = bounds(groups(&tree)[1]);
        assert!(whole.contains_rect(slot), "{style:?}");
        seen.push((style, rects_outside_the_slot(&tree, whole)));
    }
    for (style, rects) in &seen[1..] {
        assert_eq!(rects, &seen[0].1, "{style:?} moved something");
    }
    // Room for the 배경 row below the slot: one more control's height.
    let (tree, whole) = shown(&strings, &user(CoverStyle::Mosaic));
    let slot = bounds(groups(&tree)[1]);
    let below = whole.bottom() - slot.bottom();
    assert!(below >= GROUP_HEIGHT, "{below}");
}

#[test]
fn the_chosen_name_is_at_the_right_of_the_label_row_and_is_not_a_node() {
    let strings = english();
    for (settings, name) in [
        (
            UserSettings {
                colour: Swatch::Sky,
                ..user(CoverStyle::Mask)
            },
            "Sky",
        ),
        (
            UserSettings {
                emoji: EmojiChoice::Cat,
                ..user(CoverStyle::Emoji)
            },
            "Cat",
        ),
    ] {
        let (tree, whole) = shown(&strings, &settings);
        let painted = painted_texts(&tree, name);
        let [text] = painted[..] else {
            panic!("{name} painted {} times", painted.len());
        };
        let at = painted_rect(text);
        let right = whole.right() - space::X4;
        assert!(
            (at.right() - right).abs() < 0.5,
            "{name}: {at:?} vs {right}"
        );
        let middle = bounds(groups(&tree)[1]);
        assert!(at.bottom() <= middle.top(), "{name}: not in the label row");
        let nodes = tree
            .nodes
            .iter()
            .filter(|node| node.label() == Some(name) || node.value() == Some(name))
            .count();
        assert_eq!(nodes, 1, "{name}: only the item carries the name");
    }
    // No chosen name for the segmented controls.
    let (tree, _) = shown(&strings, &user(CoverStyle::Mosaic));
    assert_eq!(painted_texts(&tree, "Medium").len(), 1);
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
    let mut ticks = Vec::new();
    each_shape(&tree, &mut |shape| {
        if let Shape::Path(path) = shape {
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
        let cover = crate::artwork::emoji_png(choice);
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

#[test]
fn every_segment_label_fits_uncut_in_english_and_korean() {
    for locale in [Locale::En, Locale::Ko] {
        let strings = Strings::new(locale);
        let (tree, _) = shown(&strings, &user(CoverStyle::Mosaic));
        let segments = segment_texts(&tree);
        assert_eq!(segments.len(), 6, "{locale:?}");
        for (name, room) in segments {
            let painted = painted_texts(&tree, &name);
            let [text] = painted[..] else {
                panic!("{locale:?} {name}: painted {} times", painted.len());
            };
            assert!(!text.galley.elided, "{locale:?} {name}: cut");
            let width = text.galley.rect.width();
            assert!(width <= room, "{locale:?} {name}: {width} > {room}");
        }
    }
}

#[test]
fn a_label_too_long_is_cut_with_an_ellipsis_inside_its_segment_and_keeps_its_full_name() {
    let long = "Whole face whole face";
    let names = [long, "B", "C", "D"].map(str::to_owned);
    let track = Rect::from_min_size(pos2(16.0, 100.0), vec2(388.0, TRACK_HEIGHT));
    let tree = frame(&themed(), Vec::new(), |ui| {
        segmented(ui, Id::unique("too-long"), track, "Label", &names, 1);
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
