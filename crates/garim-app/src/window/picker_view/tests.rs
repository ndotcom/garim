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
