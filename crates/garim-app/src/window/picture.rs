// SPDX-License-Identifier: GPL-3.0-or-later
//! The preview picture as an egui texture: one kept image of the loop's
//! frame size, converted from BGRA and uploaded on every new picture.
//!
//! How the upload is done follows LinuxBroadcast
//! (<https://github.com/Pedrojok01/linux-broadcast>, `crates/app/src/ui/mod.rs`),
//! which uploads its full-size preview with
//! `TextureHandle::set(.., TextureOptions::LINEAR)` and makes a new texture
//! when the size changes. Lenny (`desktop/src/ui.rs`, `desktop/src/receiver.rs`)
//! does the same after downscaling in its producer. Both filter with
//! `LINEAR` and no mipmaps. Garim follows LinuxBroadcast: the preview tap
//! copies the full frame, and egui scales it when drawing.
//!
//! Why one image and a skip: egui keeps a clone of the uploaded
//! `Arc<ColorImage>` in its texture delta until the frame is painted
//! (`ImageData::from(Arc<ColorImage>)` keeps the `Arc`, epaint
//! `src/image.rs`). Once it is painted, `Arc::get_mut` succeeds and the same
//! pixels are written again; while egui still holds them, the new picture
//! is skipped and the previous one stays with its own policy, so no second
//! image is allocated and the policy always describes the pixels on screen.
//!
//! Invariants:
//! - The pixels come only from a [`PreviewImage`] (or, for
//!   [`PreviewTexture::upload`], rows of one); they live in memory only and
//!   are never logged. `Debug` prints the size and the policy.
//! - [`PreviewTexture::policy`] is the policy of the picture the texture
//!   holds, and `None` exactly when no texture is held.
//! - A picture whose rows do not fill the image exactly is not uploaded and
//!   changes no policy, so no part of an earlier picture is shown under a
//!   later picture's policy.

use std::sync::Arc;

use egui::{Color32, ColorImage, TextureHandle, TextureOptions};
use garim_core::PolicyOutput;

use crate::pipeline::PreviewImage;

/// Converts BGRA rows (each `4 * width` bytes) into RGBA pixels, row by
/// row, and returns how many pixels the rows held. Alpha is not read: the
/// output is opaque. Pixels beyond `out` are counted, not written; a count
/// other than `out.len()` means the rows did not fit `out`. epaint has no
/// BGRA upload, hence the swap here.
pub fn bgra_rows_to_rgba<'a>(rows: impl Iterator<Item = &'a [u8]>, out: &mut [Color32]) -> usize {
    let mut count = 0;
    for [blue, green, red, _] in rows.flat_map(|row| row.as_chunks::<4>().0) {
        if let Some(out) = out.get_mut(count) {
            *out = Color32::from_rgb(*red, *green, *blue);
        }
        count += 1;
    }
    count
}

/// The texture of the preview picture on screen, with that picture's
/// policy.
#[derive(Default)]
pub struct PreviewTexture {
    /// The kept image; egui holds a clone while an upload is pending.
    image: Option<Arc<ColorImage>>,
    texture: Option<TextureHandle>,
    policy: Option<PolicyOutput>,
}

impl PreviewTexture {
    /// No texture and no image yet; allocates nothing.
    pub fn new() -> PreviewTexture {
        PreviewTexture::default()
    }

    /// Converts `from` into the kept image and uploads it. Skips the
    /// picture (keeps the previous one and its policy) when egui still
    /// holds the image from the last upload.
    pub fn show(&mut self, ctx: &egui::Context, from: &PreviewImage) {
        let size = [from.size().width() as usize, from.size().height() as usize];
        self.upload(ctx, size, from.rows(), from.policy());
    }

    /// [`PreviewTexture::show`] for rows of BGRA pixels of `size`
    /// (width, height) under `policy`. A picture of another size than the
    /// kept image replaces the image and drops the texture. Rows that do
    /// not hold exactly `width * height` pixels are not uploaded and change
    /// no policy, so no part of an earlier picture goes out under a new
    /// policy.
    pub(crate) fn upload<'a>(
        &mut self,
        ctx: &egui::Context,
        size: [usize; 2],
        rows: impl Iterator<Item = &'a [u8]>,
        policy: PolicyOutput,
    ) {
        if self.image.as_ref().is_none_or(|image| image.size != size) {
            self.image = Some(Arc::new(ColorImage::filled(size, Color32::BLACK)));
            self.clear();
        }
        let Some(image) = self.image.as_mut() else {
            return;
        };
        let Some(pixels) = Arc::get_mut(image) else {
            return;
        };
        let given = bgra_rows_to_rgba(rows, &mut pixels.pixels);
        let expected = pixels.pixels.len();
        if given != expected {
            tracing::warn!(
                given,
                expected,
                "a preview picture of the wrong length was skipped"
            );
            return;
        }
        let data = Arc::clone(image);
        match &mut self.texture {
            Some(texture) => texture.set(data, TextureOptions::LINEAR),
            None => {
                let texture = ctx.load_texture("garim-preview", data, TextureOptions::LINEAR);
                self.texture = Some(texture);
            }
        }
        self.policy = Some(policy);
    }

    /// Drops the texture and forgets the policy; nothing is drawn after it
    /// until the next [`PreviewTexture::show`]. The kept image stays for
    /// reuse (it is overwritten by the next picture, or freed with this).
    pub fn clear(&mut self) {
        self.texture = None;
        self.policy = None;
    }

    /// The policy of the picture the texture holds; `None` with no texture.
    pub fn policy(&self) -> Option<PolicyOutput> {
        self.policy
    }

    /// The texture to draw, if any.
    pub fn texture(&self) -> Option<&TextureHandle> {
        self.texture.as_ref()
    }
}

/// Prints the size and the policy only.
impl std::fmt::Debug for PreviewTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewTexture")
            .field("size", &self.image.as_ref().map(|image| image.size))
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COVERED: PolicyOutput = PolicyOutput::Covered;
    const NEUTRAL: PolicyOutput = PolicyOutput::Neutral;

    /// Two rows of two BGRA pixels, every byte distinct, alphas not 0xFF.
    const ROWS: [[u8; 8]; 2] = [
        [0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08],
        [0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10],
    ];

    fn rows() -> impl Iterator<Item = &'static [u8]> {
        ROWS.iter().map(|row| row.as_slice())
    }

    /// Lets egui take the pending uploads, as a painted frame does.
    fn paint(ctx: &egui::Context) {
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
    }

    fn uploaded(policy: PolicyOutput) -> (egui::Context, PreviewTexture) {
        let ctx = egui::Context::default();
        let mut texture = PreviewTexture::new();
        texture.upload(&ctx, [2, 2], rows(), policy);
        (ctx, texture)
    }

    #[test]
    fn bgra_rows_become_rgba_pixels() {
        let mut out = [Color32::TRANSPARENT; 4];
        assert_eq!(bgra_rows_to_rgba(rows(), &mut out), 4);
        let expected = [
            Color32::from_rgb(0x03, 0x02, 0x01),
            Color32::from_rgb(0x07, 0x06, 0x05),
            Color32::from_rgb(0x0b, 0x0a, 0x09),
            Color32::from_rgb(0x0f, 0x0e, 0x0d),
        ];
        assert_eq!(out, expected);
        assert!(out.iter().all(|pixel| pixel.a() == 0xff));
    }

    #[test]
    fn a_shown_picture_carries_its_policy() {
        let (_ctx, texture) = uploaded(COVERED);
        assert_eq!(texture.policy(), Some(COVERED));
        let handle = texture.texture().expect("no texture");
        assert_eq!(handle.size(), [2, 2]);
    }

    #[test]
    fn a_picture_of_another_size_replaces_the_texture() {
        let (ctx, mut texture) = uploaded(COVERED);
        let first = texture.texture().map(TextureHandle::id);
        paint(&ctx);
        let tall: [&[u8]; 2] = [&ROWS[0][..4], &ROWS[1][..4]];
        texture.upload(&ctx, [1, 2], tall.into_iter(), NEUTRAL);
        let handle = texture.texture().expect("no texture");
        assert_ne!(Some(handle.id()), first);
        assert_eq!(handle.size(), [1, 2]);
        assert_eq!(texture.policy(), Some(NEUTRAL));
        paint(&ctx);
    }

    #[test]
    fn a_picture_still_in_eguis_hands_is_skipped_not_reallocated() {
        let (ctx, mut texture) = uploaded(COVERED);
        let image = texture.image.as_ref().map(Arc::as_ptr);
        texture.upload(&ctx, [2, 2], rows(), NEUTRAL);
        assert_eq!(texture.policy(), Some(COVERED));
        assert_eq!(texture.image.as_ref().map(Arc::as_ptr), image);
        // Once painted, the same image takes the next picture.
        paint(&ctx);
        texture.upload(&ctx, [2, 2], rows(), NEUTRAL);
        assert_eq!(texture.policy(), Some(NEUTRAL));
        assert_eq!(texture.image.as_ref().map(Arc::as_ptr), image);
        paint(&ctx);
    }

    #[test]
    fn a_short_picture_is_not_uploaded() {
        let (ctx, mut texture) = uploaded(COVERED);
        paint(&ctx);
        let short: [&[u8]; 1] = [&ROWS[0]];
        texture.upload(&ctx, [2, 2], short.into_iter(), NEUTRAL);
        assert_eq!(texture.policy(), Some(COVERED));
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        assert!(
            output.textures_delta.set.is_empty(),
            "a short picture was uploaded"
        );
        output.textures_delta.clear();
        // A picture longer than its size is refused too, and a first
        // picture that does not fit leaves no texture.
        let mut fresh = PreviewTexture::new();
        fresh.upload(&ctx, [1, 1], rows(), NEUTRAL);
        assert!(fresh.texture().is_none());
        assert_eq!(fresh.policy(), None);
        paint(&ctx);
    }

    #[test]
    fn clear_drops_the_texture_and_the_policy() {
        let (ctx, mut texture) = uploaded(COVERED);
        texture.clear();
        assert!(texture.texture().is_none());
        assert_eq!(texture.policy(), None);
        paint(&ctx);
    }

    #[test]
    fn the_debug_output_holds_no_pixel() {
        let (ctx, texture) = uploaded(COVERED);
        let printed = format!("{texture:?}");
        assert!(
            printed.contains("[2, 2]") && printed.contains("Covered"),
            "{printed}"
        );
        assert!(
            !printed.contains("pixels") && !printed.contains("Color32"),
            "{printed}"
        );
        paint(&ctx);
    }
}
