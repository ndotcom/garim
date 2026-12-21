// SPDX-License-Identifier: GPL-3.0-or-later
//! The picker's thumbnails, headless: made one per pass, a picture that
//! does not decode tried once; and the down-scale by itself.

use super::*;
use crate::artwork::{BackgroundPicture, encoded};
use crate::i18n::Locale;
use crate::platform::System;
use crate::window::test_support::{Tree, bounds, frame, frame_high, themed};
use egui::accesskit::Role;
use egui::{Event, Key, UiBuilder};

/// How much taller the frame is than the host: room in which a picker that
/// runs past its host would still be seen.
const BELOW_THE_HOST: f32 = 200.0;

/// One pass of the picker with `chosen`, `opening` or not, and `events`
/// inside a host 420 points wide and `height` high at the screen's top, in
/// a frame [`BELOW_THE_HOST`] taller. The host, a scope with no clip of its
/// own, and not the frame bounds the picker: at the frame's own lower edge
/// the screen's clip would hide a grid that ran past it. Returns the tree
/// and the picture activated.
fn picker_pass(
    ctx: &egui::Context,
    height: f32,
    (chosen, opening): (BackgroundPicture, bool),
    events: Vec<Event>,
) -> (Tree, Option<BackgroundPicture>) {
    let strings = Strings::for_system(Locale::En, System::Macos);
    let thumbs = BackgroundThumbs::new();
    let mut picked = None;
    let tree = frame_high(ctx, (height + BELOW_THE_HOST, true), events, |ui| {
        let builder = UiBuilder::new()
            .id_salt("test-picker-host")
            .max_rect(host(height));
        picked = ui
            .scope_builder(builder, |ui| picker(ui, &strings, chosen, &thumbs, opening))
            .inner;
    });
    (tree, picked)
}

/// The host of `height`: at the screen's top left, 420 points wide.
fn host(height: f32) -> Rect {
    Rect::from_min_size(Pos2::ZERO, vec2(420.0, height))
}

/// The grid's list node of `tree`, its bounds.
fn list_bounds(tree: &Tree) -> Rect {
    bounds(tree.of_role(Role::ListBox).expect("no list node"))
}

/// Runs one pass in which `thumbs` makes what it may; returns the sizes of
/// the images uploaded in it, the font atlas aside.
fn one_pass(ctx: &egui::Context, thumbs: &mut BackgroundThumbs) -> Vec<[usize; 2]> {
    let tree = frame(ctx, Vec::new(), |ui| thumbs.make_one(ui.ctx()));
    let fonts = egui::TextureId::default();
    tree.uploads
        .iter()
        .filter(|(id, _)| *id != fonts)
        .map(|(_, image)| image.size)
        .collect()
}

/// Two by two blocks of a 4 × 2 BGRA picture average into a 2 × 1 RGBA
/// one: each output channel is the rounded mean of its block's.
#[test]
fn the_down_scale_averages_each_block_into_rgba() {
    #[rustfmt::skip]
    let bgra: [u8; 32] = [
        10, 20, 30, 255,   12, 22, 32, 255,   0, 0, 0, 0,   0, 0, 0, 0,
        14, 24, 34, 255,   16, 26, 36, 255,   4, 4, 4, 4,   2, 2, 2, 2,
    ];
    let rgba = down_scaled_rgba(&bgra, [4, 2], [2, 1]);
    assert_eq!(rgba, [33, 23, 13, 255, 2, 2, 2, 2]);
}

/// A ratio that does not divide: every output pixel still averages at
/// least one source pixel, and a one-colour picture stays that colour.
#[test]
fn the_down_scale_of_one_colour_is_that_colour_at_any_ratio() {
    let bgra = [9, 8, 7, 255].repeat(7 * 5);
    let rgba = down_scaled_rgba(&bgra, [7, 5], [3, 2]);
    assert_eq!(rgba, [7, 8, 9, 255].repeat(6));
}

#[test]
fn each_pass_makes_one_thumbnail_until_all_are_made() {
    let ctx = themed();
    let mut thumbs = BackgroundThumbs::new();
    for made in 0..COUNT {
        assert!(thumbs.pending(), "after {made}");
        assert_eq!(one_pass(&ctx, &mut thumbs), [[THUMB_WIDTH, THUMB_HEIGHT]]);
    }
    assert!(!thumbs.pending());
    assert!(one_pass(&ctx, &mut thumbs).is_empty());
    assert!((0..COUNT).all(|index| thumbs.texture(index).is_some()));
}

/// Bytes that do not decode: that thumbnail fails once, logs one warning
/// naming its picture, and is not tried again; the others are made.
#[test]
fn a_thumbnail_that_fails_is_tried_once_and_stops_the_repaints() {
    let ctx = themed();
    let mut sources = BackgroundPicture::ALL.map(encoded);
    sources[2] = b"not a jpeg";
    let mut thumbs = BackgroundThumbs::from_sources(sources);
    let mut warnings = Vec::new();
    for _ in 0..COUNT {
        let (_, logged) = crate::test_log::warnings_during(|| one_pass(&ctx, &mut thumbs));
        warnings.extend(logged);
    }
    assert!(!thumbs.pending(), "a failed thumbnail is tried again");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(thumbs.texture(2).is_none());
    assert!(
        (0..COUNT)
            .filter(|i| *i != 2)
            .all(|i| thumbs.texture(i).is_some())
    );
    let (_, logged) = crate::test_log::warnings_during(|| one_pass(&ctx, &mut thumbs));
    assert!(logged.is_empty(), "{logged:?}");
}

/// Runs one pass in which `thumbs` makes the picture at `index`; returns
/// the sizes uploaded in it, the font atlas aside.
fn make_pass(ctx: &egui::Context, thumbs: &mut BackgroundThumbs, index: usize) -> Vec<[usize; 2]> {
    let tree = frame(ctx, Vec::new(), |ui| thumbs.make(index, ui.ctx()));
    let fonts = egui::TextureId::default();
    tree.uploads
        .iter()
        .filter(|(id, _)| *id != fonts)
        .map(|(_, image)| image.size)
        .collect()
}

#[test]
fn a_named_picture_is_made_alone_and_once() {
    let ctx = themed();
    let mut thumbs = BackgroundThumbs::new();
    assert_eq!(
        make_pass(&ctx, &mut thumbs, 4),
        [[THUMB_WIDTH, THUMB_HEIGHT]]
    );
    assert!(thumbs.texture(4).is_some());
    let others = (0..COUNT).filter(|index| *index != 4);
    assert!(others.clone().all(|index| thumbs.texture(index).is_none()));
    assert!(make_pass(&ctx, &mut thumbs, 4).is_empty(), "made twice");
    // An index past the pictures makes nothing.
    assert!(make_pass(&ctx, &mut thumbs, COUNT).is_empty());
    assert!(others.clone().all(|index| thumbs.texture(index).is_none()));
}

#[test]
fn a_named_picture_that_failed_is_not_tried_again() {
    let ctx = themed();
    let mut sources = BackgroundPicture::ALL.map(encoded);
    sources[2] = b"not a jpeg";
    let mut thumbs = BackgroundThumbs::from_sources(sources);
    let (_, logged) = crate::test_log::warnings_during(|| make_pass(&ctx, &mut thumbs, 2));
    assert_eq!(logged.len(), 1, "{logged:?}");
    let (made, logged) = crate::test_log::warnings_during(|| make_pass(&ctx, &mut thumbs, 2));
    assert!(logged.is_empty(), "tried again: {logged:?}");
    assert!(made.is_empty());
    assert!(thumbs.texture(2).is_none());
}

/// After one picture was made by name, the passes of the picker make the
/// rest in their order, skipping it.
#[test]
fn make_one_still_fills_in_order() {
    let ctx = themed();
    let mut thumbs = BackgroundThumbs::new();
    make_pass(&ctx, &mut thumbs, 3);
    for expected in (0..COUNT).filter(|i| *i != 3) {
        assert_eq!(one_pass(&ctx, &mut thumbs).len(), 1, "{expected}");
        assert!(thumbs.texture(expected).is_some(), "{expected}");
        let later = (expected + 1..COUNT).filter(|index| *index != 3);
        assert!(later.clone().all(|index| thumbs.texture(index).is_none()));
    }
    assert!(!thumbs.pending());
}

/// The picker's tile and the room above its first row in `ctx`, at the
/// host's width, as the module computes them.
fn figures(ctx: &egui::Context) -> (egui::Vec2, f32) {
    (tile_size(420.0), lead(&ctx.global_style().spacing))
}

/// A host height with room for `rows` whole rows and half of the next.
fn room_for(ctx: &egui::Context, rows: f32) -> f32 {
    let (tile, lead) = figures(ctx);
    lead + rows * (tile.y + space::X2) + tile.y / 2.0
}

/// At two heights, each less than the three rows of content, the grid's
/// visible part ends exactly at the host's lower edge and starts where the
/// first row does.
#[test]
fn the_grid_takes_the_height_left_under_the_preview_and_no_more() {
    let ctx = themed();
    let (_, lead) = figures(&ctx);
    for rows in [1.0, 2.0] {
        let height = room_for(&ctx, rows);
        let (tree, _) = picker_pass(&ctx, height, (BackgroundPicture::ALL[0], false), Vec::new());
        let seen = list_bounds(&tree);
        assert_eq!(seen.bottom(), host(height).bottom(), "{rows}: {seen:?}");
        assert_eq!(seen.top(), host(height).top() + lead, "{rows}: {seen:?}");
    }
}

/// The opening's offset scrolls by the least that shows the chosen row and
/// the ring's room under it ([`TAIL`]): none for a row in the first view,
/// the row's lower edge at the view's for a lower row, and the row's top
/// for a view lower than a row. Tiles 51 high, 8 apart, 8 above the first.
#[test]
fn the_opening_offset_puts_the_chosen_row_in_view_by_the_least_scroll() {
    let (tile, lead) = (51.0, 8.0);
    assert_eq!(opening_offset(0, tile, lead, 100.0), 0.0);
    // Row 2: 126..177, and the tail: 181 - 100.
    assert_eq!(opening_offset(2, tile, lead, 100.0), 181.0 - 100.0);
    // Row 1 starts at 67; a view of 30 shows its top.
    assert_eq!(opening_offset(1, tile, lead, 30.0), 67.0);
    assert_eq!(TAIL, 4.0);
}

/// Under egui's floor for a scroll area (64 points) and with no room at
/// all, the grid takes no more than its host: the list node is there,
/// with bounds that are not inverted and end at or above the host's
/// lower edge.
#[test]
fn the_grid_takes_no_more_than_the_room_left_when_it_is_under_64_points() {
    let ctx = themed();
    for height in [30.0, 0.0] {
        let (tree, _) = picker_pass(&ctx, height, (BackgroundPicture::ALL[0], false), Vec::new());
        let node = tree.of_role(Role::ListBox).expect("no list node");
        assert!(node.bounds().is_some(), "{height}: no bounds");
        let seen = bounds(node);
        assert!(
            seen.min.x <= seen.max.x && seen.min.y <= seen.max.y,
            "{height}: {seen:?}"
        );
        assert!(seen.bottom() <= host(height).bottom(), "{height}: {seen:?}");
    }
}

/// The bounds of the option named by the message `id` in `tree`.
fn option_bounds(tree: &Tree, id: &str) -> Rect {
    let name = Strings::for_system(Locale::En, System::Macos).label(id);
    bounds(tree.named(&name).expect("no option"))
}

/// A second visit with a whole row less room than the first, the chosen
/// picture in the last row: from the opening pass through a second of
/// passes after it (60 at the rig's 1/60 s a pass), the chosen tile stays
/// whole in view and where the opening put it. Kept from the first visit,
/// egui's last bounds and velocity would move the offset after that
/// pass's layout.
#[test]
fn the_chosen_tile_stays_in_view_for_a_second_after_the_picker_opens_again_with_less_room() {
    let ctx = themed();
    let (tile, lead) = figures(&ctx);
    let last = BackgroundPicture::ALL.len() - 1;
    let (chosen, id) = (BackgroundPicture::ALL[last], PICTURE_IDS[last]);
    let (row, rows) = (
        last / COLUMNS,
        BackgroundPicture::ALL.len().div_ceil(COLUMNS),
    );
    let first = room_for(&ctx, 2.0);
    let second = first - (tile.y + space::X2);
    let content = lead + rows as f32 * (tile.y + space::X2) - space::X2 + TAIL;
    let reopened = opening_offset(row, tile.y, lead, second);
    assert!(
        reopened - (content - first) >= tile.y + space::X2,
        "premise: {reopened} against the first visit's end {}",
        content - first
    );
    picker_pass(&ctx, first, (chosen, true), Vec::new());
    picker_pass(&ctx, first, (chosen, false), Vec::new());
    let (tree, _) = picker_pass(&ctx, second, (chosen, true), Vec::new());
    let opened = option_bounds(&tree, id);
    assert!(
        list_bounds(&tree).contains_rect(opened),
        "opening: {opened:?}"
    );
    let mut now = opened;
    for pass in 1..=60 {
        let (tree, _) = picker_pass(&ctx, second, (chosen, false), Vec::new());
        now = option_bounds(&tree, id);
        let seen = list_bounds(&tree);
        assert!(seen.contains_rect(now), "pass {pass}: {now:?} in {seen:?}");
    }
    assert_eq!(now, opened);
}

/// The cursor stepped into the last row of a grid taller than its host:
/// on the pass after the key (a scroll asked in a pass moves the content
/// in the next), the focus ring round its tile, which reaches 4 points
/// out, is inside the area's view, edges included. The area fills the
/// host, so its view is the host; the list node's bounds are the tiles in
/// view and leave no room for a ring.
#[test]
fn the_ring_on_the_last_row_is_not_cut_by_the_areas_edge() {
    let ctx = themed();
    let height = room_for(&ctx, 1.0);
    let first = (BackgroundPicture::ALL[0], false);
    picker_pass(&ctx, height, first, Vec::new());
    picker_pass(
        &ctx,
        height,
        first,
        crate::window::test_support::key(Key::Tab),
    );
    for _ in 0..2 {
        picker_pass(
            &ctx,
            height,
            first,
            crate::window::test_support::key(Key::ArrowDown),
        );
    }
    let (tree, _) = picker_pass(&ctx, height, first, Vec::new());
    let ring = option_bounds(&tree, PICTURE_IDS[2 * COLUMNS]).expand(2.0 * RING);
    let view = host(height);
    assert!(view.contains_rect(ring), "{ring:?} in {view:?}");
}

/// The mouse wheel at the host's centre, `points` up (negative shows what
/// is below).
fn wheel_over(height: f32, points: f32) -> Vec<Event> {
    let at = host(height).center();
    vec![
        Event::PointerMoved(at),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, points),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

/// Where the first tile is after an opening pass, the wheel over the grid
/// (egui spreads a wheel move over passes, so several follow it), and
/// then after one more pass.
fn first_tile_after_the_wheel(ctx: &egui::Context, height: f32) -> [Rect; 3] {
    let chosen = BackgroundPicture::ALL[0];
    let (tree, _) = picker_pass(ctx, height, (chosen, true), Vec::new());
    let opened = option_bounds(&tree, PICTURE_IDS[0]);
    picker_pass(ctx, height, (chosen, false), wheel_over(height, -40.0));
    for _ in 0..10 {
        picker_pass(ctx, height, (chosen, false), Vec::new());
    }
    let (tree, _) = picker_pass(ctx, height, (chosen, false), Vec::new());
    let wheeled = option_bounds(&tree, PICTURE_IDS[0]);
    let (tree, _) = picker_pass(ctx, height, (chosen, false), Vec::new());
    [opened, wheeled, option_bounds(&tree, PICTURE_IDS[0])]
}

/// The word or substring in `text` that says how a picture was made, if
/// any (ADR-0031: the defaults are generated, and nothing calls them a
/// photograph or a drawing). An English word is a maximal run of ASCII
/// letters, lower-cased, so a hyphen splits; the Korean substrings are
/// searched in the text as it is.
fn says_how_it_was_made(text: &str) -> Option<String> {
    const PREFIXES: [&str; 7] = [
        "photo",
        "draw",
        "paint",
        "illustrat",
        "watercolo",
        "sketch",
        "handmade",
    ];
    const WORDS: [&str; 3] = ["hand", "paper", "papers"];
    const KOREAN: [&str; 9] = [
        "사진",
        "그림",
        "일러스트",
        "유화",
        "수채화",
        "종이",
        "포토",
        "드로잉",
        "촬영",
    ];
    let refused = text
        .split(|c: char| !c.is_ascii_alphabetic())
        .map(str::to_ascii_lowercase)
        .find(|word| {
            PREFIXES.iter().any(|prefix| word.starts_with(prefix)) || WORDS.contains(&word.as_str())
        });
    refused.or_else(|| {
        KOREAN
            .iter()
            .find(|part| text.contains(*part))
            .map(|part| (*part).to_owned())
    })
}

#[test]
fn no_default_backgrounds_stem_name_or_licence_line_says_how_it_was_made() {
    // The checker itself.
    assert_eq!(
        says_how_it_was_made("Living room photos"),
        Some("photos".to_owned())
    );
    assert_eq!(says_how_it_was_made("x-paper-y"), Some("paper".to_owned()));
    assert_eq!(says_how_it_was_made("handle"), None);
    assert_eq!(says_how_it_was_made("거실 사진"), Some("사진".to_owned()));
    assert_eq!(says_how_it_was_made("포토 거실"), Some("포토".to_owned()));
    let mut shipped: Vec<String> = BackgroundPicture::ALL
        .iter()
        .map(|picture| picture.name().to_owned())
        .collect();
    for locale in [Locale::En, Locale::Ko] {
        let strings = Strings::new(locale);
        let ids = PICTURE_IDS
            .iter()
            .chain(&["licences-backgrounds", "licences-backgrounds-licence"]);
        shipped.extend(ids.map(|id| strings.label(id)));
    }
    for text in &shipped {
        assert_eq!(says_how_it_was_made(text), None, "{text:?}");
    }
}

/// Prints the mean time of one headless pass of the picker, its layout
/// and the tessellation of what it painted, over 200 passes made after
/// every thumbnail is made (the thumbnails' decode and upload happen once
/// and are not in it). It asserts nothing about time. Run in a release
/// build:
/// `cargo test --release -p garim-app --lib the_pickers_pass_time -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn the_pickers_pass_time() {
    let ctx = themed();
    let strings = Strings::for_system(Locale::En, System::Macos);
    let mut thumbs = BackgroundThumbs::new();
    while thumbs.pending() {
        one_pass(&ctx, &mut thumbs);
    }
    let chosen = BackgroundPicture::ALL[0];
    let passes = 200;
    let start = std::time::Instant::now();
    for _ in 0..passes {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(tokens::size::WINDOW_WIDTH, tokens::WINDOW_HEIGHT),
            )),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            picker(ui, &strings, chosen, &thumbs, false);
        });
        output.textures_delta.clear();
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        assert!(!primitives.is_empty());
    }
    let took = start.elapsed();
    println!(
        "{} pictures: {:?} a pass, over {passes} passes",
        BackgroundPicture::ALL.len(),
        took / passes
    );
}

#[test]
fn the_wheel_over_a_tile_scrolls_the_grid() {
    let ctx = themed();
    let [opened, wheeled, _] = first_tile_after_the_wheel(&ctx, room_for(&ctx, 1.0));
    assert!(wheeled.top() < opened.top(), "{opened:?} then {wheeled:?}");
}

/// The opening's offset is given for its own pass only: the wheel moves
/// the grid after it, and the next pass leaves it there.
#[test]
fn the_wheel_moves_the_grid_after_an_opening_and_the_next_pass_does_not_scroll_back() {
    let ctx = themed();
    let [opened, wheeled, after] = first_tile_after_the_wheel(&ctx, room_for(&ctx, 1.0));
    assert!(wheeled.top() < opened.top(), "{opened:?} then {wheeled:?}");
    assert_eq!(after, wheeled);
}
