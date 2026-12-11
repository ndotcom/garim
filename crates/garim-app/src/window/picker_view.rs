// SPDX-License-Identifier: GPL-3.0-or-later
//! The background picker's screen (`docs/ui-spec.md` section 4.4): the
//! nine bundled pictures as thumbnails.
//!
//! Invariants:
//! - A thumbnail is made on the window's thread, at most one per pass, and
//!   never on a loop's thread: a photograph's decode took 21 to 26 ms in a
//!   release build on an Apple M1, so the first open of the picker spreads
//!   the nine over nine passes, with a placeholder in each tile until its
//!   picture is ready.
//! - A picture that does not decode is tried once: its tile keeps the
//!   placeholder, and the decoder's one warning names it.
//! - The nine thumbnails, 182 × 102 RGBA each, hold about 0.7 MB.

use egui::{
    Color32, ColorImage, CornerRadius, Id, Painter, Pos2, Rect, Sense, TextureHandle,
    TextureOptions, Ui, pos2, vec2,
};

use crate::artwork::{BackgroundPicture, Encoded, bgra_pixels, encoded};
use crate::i18n::Strings;
use crate::theme::tokens::{self, radius, space};
use crate::window::controls::badge;
use crate::window::group::focus_ring;
use crate::window::picture_grid::{COLUMNS, Tile, TileLook, picture_grid};

/// The picker's title in its top bar.
pub(crate) const TITLE_ID: &str = "picker-title";
/// The grid's accessible name.
pub(crate) const GRID_ID: &str = "picker-grid";
/// The tiles' names, in [`BackgroundPicture::ALL`]'s order: unique, so a
/// screen reader can tell the two living rooms apart.
pub(crate) const PICTURE_IDS: [&str; 9] = [
    "picker-picture-living-room",
    "picker-picture-sea",
    "picker-picture-lake",
    "picker-picture-living",
    "picker-picture-study",
    "picker-picture-cafe",
    "picker-picture-hills",
    "picker-picture-sky",
    "picker-picture-studio",
];

/// The grid under the preview: the nine pictures, `chosen` badged, at the
/// window's side margins `space-x4` below what `ui` has placed; four tiles
/// to a row, `space-x2` apart, each 16:9. Returns the picture activated in
/// this pass, if any (it may be `chosen`). A tile whose thumbnail is not
/// made shows a placeholder of the same size.
pub(crate) fn picker(
    ui: &mut Ui,
    strings: &Strings,
    chosen: BackgroundPicture,
    thumbs: &BackgroundThumbs,
) -> Option<BackgroundPicture> {
    let palette = tokens::palette(ui.ctx().theme());
    let lead = (space::X4 - ui.spacing().item_spacing.y).max(0.0);
    let width = ui.available_width();
    let inner = width - 2.0 * space::X4;
    let side = (inner - (COLUMNS as f32 - 1.0) * space::X2) / COLUMNS as f32;
    let tile = vec2(side, (side * 9.0 / 16.0).round());
    let rows = BackgroundPicture::ALL.len().div_ceil(COLUMNS) as f32;
    let height = lead + rows * tile.y + (rows - 1.0) * space::X2;
    let (whole, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let origin = pos2(whole.left() + space::X4, whole.top() + lead);
    let names = PICTURE_IDS.map(|id| strings.label(id));
    let tiles: Vec<Tile<'_>> = names
        .iter()
        .enumerate()
        .map(|(index, name)| Tile {
            name,
            rect: tile_rect(origin, tile, index),
        })
        .collect();
    let area = tiles
        .iter()
        .fold(Rect::NOTHING, |area, tile| area.union(tile.rect));
    let at = BackgroundPicture::ALL
        .iter()
        .position(|picture| *picture == chosen)
        .unwrap_or(0);
    let label = strings.label(GRID_ID);
    let id = Id::unique("garim-picker-grid");
    let picked = picture_grid(
        ui,
        id,
        area,
        &label,
        &tiles,
        at,
        |painter, index, tile, look| {
            paint_tile(painter, tile.rect, thumbs.texture(index), look, palette);
        },
    );
    picked.and_then(|index| BackgroundPicture::ALL.get(index).copied())
}

/// The rectangle of the tile at `index` of a grid whose first tile is at
/// `origin`, tiles of `size`, `space-x2` apart.
fn tile_rect(origin: Pos2, size: egui::Vec2, index: usize) -> Rect {
    let (column, row) = ((index % COLUMNS) as f32, (index / COLUMNS) as f32);
    let min = origin + vec2(column * (size.x + space::X2), row * (size.y + space::X2));
    Rect::from_min_size(min, size)
}

/// One tile: the focus ring while the cursor is on it from the keyboard,
/// the thumbnail (or the placeholder, the segmented track's fill), and the
/// badge on the chosen one.
fn paint_tile(
    painter: &Painter,
    rect: Rect,
    texture: Option<&TextureHandle>,
    look: TileLook,
    palette: &tokens::Palette,
) {
    if look.cursor_ring {
        focus_ring(painter, rect, radius::R2, palette);
    }
    let corners = CornerRadius::same(radius::R2 as u8);
    match texture {
        Some(texture) => {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            let shape = egui::epaint::RectShape::filled(rect, corners, Color32::WHITE);
            painter.add(shape.with_texture(texture.id(), uv));
        }
        None => {
            painter.rect_filled(rect, corners, palette.bg_neutral_weak_alpha.color32());
        }
    }
    if look.chosen {
        badge(painter, rect, palette);
    }
}

/// A thumbnail's width: twice a tile's 91 points, so it stays sharp on a
/// display of two pixels to the point.
pub(crate) const THUMB_WIDTH: usize = 182;
/// A thumbnail's height, at the pictures' 16:9.
pub(crate) const THUMB_HEIGHT: usize = 102;

/// One thumbnail's state.
enum Thumb {
    NotTried,
    Failed,
    Ready(TextureHandle),
}

/// The thumbnails of the nine background pictures, in
/// [`BackgroundPicture::ALL`]'s order, made lazily ([`Self::make_one`]).
pub(crate) struct BackgroundThumbs {
    sources: [Encoded; 9],
    thumbs: [Thumb; 9],
}

impl BackgroundThumbs {
    /// The bundled pictures, none made yet.
    pub(crate) fn new() -> BackgroundThumbs {
        BackgroundThumbs::from_sources(BackgroundPicture::ALL.map(encoded))
    }

    /// Thumbnails of `sources`, named in the logs as the bundled pictures
    /// at their places are; none made yet.
    pub(crate) fn from_sources(sources: [Encoded; 9]) -> BackgroundThumbs {
        BackgroundThumbs {
            sources,
            thumbs: std::array::from_fn(|_| Thumb::NotTried),
        }
    }

    /// Makes the first thumbnail not yet tried, if any, as [`Self::make`].
    pub(crate) fn make_one(&mut self, ctx: &egui::Context) {
        let first = self
            .thumbs
            .iter()
            .position(|thumb| matches!(thumb, Thumb::NotTried));
        if let Some(index) = first {
            self.make(index, ctx);
        }
    }

    /// Makes the thumbnail at `index` (in [`BackgroundPicture::ALL`]'s
    /// order) if it was not tried yet, and uploads it to `ctx`: decoded,
    /// averaged down and uploaded on this thread. One that does not decode
    /// is marked failed (the decoder has warned once) and not tried again.
    /// An index past the pictures does nothing.
    pub(crate) fn make(&mut self, index: usize, ctx: &egui::Context) {
        if !matches!(self.thumbs.get(index), Some(Thumb::NotTried)) {
            return;
        }
        let (Some(picture), Some(source)) =
            (BackgroundPicture::ALL.get(index), self.sources.get(index))
        else {
            return;
        };
        let name = picture.name();
        self.thumbs[index] = match bgra_pixels(name, *source) {
            Some((width, height, bgra)) => {
                let size = [width as usize, height as usize];
                let rgba = down_scaled_rgba(&bgra, size, [THUMB_WIDTH, THUMB_HEIGHT]);
                let image = ColorImage::from_rgba_unmultiplied([THUMB_WIDTH, THUMB_HEIGHT], &rgba);
                let texture = ctx.load_texture(
                    format!("garim-background-{name}"),
                    image,
                    TextureOptions::LINEAR,
                );
                Thumb::Ready(texture)
            }
            None => Thumb::Failed,
        };
    }

    /// Whether a thumbnail is still to be tried: the picker asks for
    /// another pass only then.
    pub(crate) fn pending(&self) -> bool {
        self.thumbs
            .iter()
            .any(|thumb| matches!(thumb, Thumb::NotTried))
    }

    /// The thumbnail at `index`, when it is made.
    pub(crate) fn texture(&self, index: usize) -> Option<&TextureHandle> {
        match self.thumbs.get(index) {
            Some(Thumb::Ready(texture)) => Some(texture),
            _ => None,
        }
    }
}

/// `bgra`, a picture of `width` × `height`, averaged down to `to`, as
/// RGBA: each output pixel is the rounded mean of the source pixels its
/// area covers (at least one), alpha included. A box filter is enough for
/// a thumbnail shown at its own size; a picture smaller than `to` is
/// stretched by repeating pixels. `bgra` shorter than the size says reads
/// as transparent black where it ends.
fn down_scaled_rgba(bgra: &[u8], [width, height]: [usize; 2], to: [usize; 2]) -> Vec<u8> {
    let span = |out: usize, of: usize, from: usize| {
        let start = (out * from / of).min(from.saturating_sub(1));
        let end = ((out + 1) * from / of).clamp(start + 1, from.max(start + 1));
        start..end
    };
    let mut rgba = Vec::with_capacity(to[0] * to[1] * 4);
    for y in 0..to[1] {
        for x in 0..to[0] {
            let mut sum = [0u32; 4];
            let mut count = 0u32;
            for row in span(y, to[1], height) {
                for column in span(x, to[0], width) {
                    let at = (row * width + column) * 4;
                    let pixel = bgra.get(at..at + 4).unwrap_or(&[0; 4]);
                    for (total, value) in sum.iter_mut().zip(pixel) {
                        *total += u32::from(*value);
                    }
                    count += 1;
                }
            }
            let mean = sum.map(|total| ((total + count / 2) / count.max(1)) as u8);
            let [blue, green, red, alpha] = mean;
            rgba.extend_from_slice(&[red, green, blue, alpha]);
        }
    }
    rgba
}

#[cfg(test)]
mod tests;
