// SPDX-License-Identifier: GPL-3.0-or-later
//! The picker's thumbnails, headless: made one per pass, a picture that
//! does not decode tried once; and the down-scale by itself.

use super::*;
use crate::artwork::{BackgroundPicture, Encoded, encoded};
use crate::window::test_support::{frame, themed};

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
fn each_pass_makes_one_thumbnail_until_all_nine_are_made() {
    let ctx = themed();
    let mut thumbs = BackgroundThumbs::new();
    for made in 0..9 {
        assert!(thumbs.pending(), "after {made}");
        assert_eq!(one_pass(&ctx, &mut thumbs), [[THUMB_WIDTH, THUMB_HEIGHT]]);
    }
    assert!(!thumbs.pending());
    assert!(one_pass(&ctx, &mut thumbs).is_empty());
    assert!((0..9).all(|index| thumbs.texture(index).is_some()));
}

/// Bytes that do not decode: that thumbnail fails once, logs one warning
/// naming its picture, and is not tried again; the others are made.
#[test]
fn a_thumbnail_that_fails_is_tried_once_and_stops_the_repaints() {
    let ctx = themed();
    let mut sources = BackgroundPicture::ALL.map(encoded);
    sources[2] = Encoded::Png(b"not a png");
    let mut thumbs = BackgroundThumbs::from_sources(sources);
    let mut warnings = Vec::new();
    for _ in 0..9 {
        let (_, logged) = crate::test_log::warnings_during(|| one_pass(&ctx, &mut thumbs));
        warnings.extend(logged);
    }
    assert!(!thumbs.pending(), "a failed thumbnail is tried again");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(thumbs.texture(2).is_none());
    assert!(
        (0..9)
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
    let others = (0..9).filter(|index| *index != 4);
    assert!(others.clone().all(|index| thumbs.texture(index).is_none()));
    assert!(make_pass(&ctx, &mut thumbs, 4).is_empty(), "made twice");
    // An index past the pictures makes nothing.
    assert!(make_pass(&ctx, &mut thumbs, 9).is_empty());
    assert!(others.clone().all(|index| thumbs.texture(index).is_none()));
}

#[test]
fn a_named_picture_that_failed_is_not_tried_again() {
    let ctx = themed();
    let mut sources = BackgroundPicture::ALL.map(encoded);
    sources[2] = Encoded::Png(b"not a png");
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
    for expected in [0, 1, 2, 4, 5, 6, 7, 8] {
        assert_eq!(one_pass(&ctx, &mut thumbs).len(), 1, "{expected}");
        assert!(thumbs.texture(expected).is_some(), "{expected}");
        let later = (expected + 1..9).filter(|index| *index != 3);
        assert!(later.clone().all(|index| thumbs.texture(index).is_none()));
    }
    assert!(!thumbs.pending());
}
