// SPDX-License-Identifier: GPL-3.0-or-later
//! Face covers and whole-frame substitutes: the [`garim_core::Cover`] that
//! draws what the cover policy decided.
//!
//! Invariants: allocation-free per frame (every scratch buffer is made by
//! [`FrameCover::new`]); a render error is returned as `Err`, which
//! `garim_core::compose` turns into the neutral frame, never the raw frame
//! (ADR-0004). Integer arithmetic, and in the artwork and the mask's
//! geometry `f32` with IEEE basic operations and square root only, so the
//! output is the same on every platform. A mosaic or a blur reduces detail;
//! Garim covers faces with them and makes no further claim about what they
//! hide.

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use thiserror as _;

mod artwork;
mod blur;
mod composite;
mod dental_mask;
mod frame_cover;
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub mod hooks;
mod kept;
mod mask_draw;
mod mask_geometry;
mod mosaic;
mod own_square;
mod placement;
mod region_blur;
mod settings;
mod three_panel_mask;
mod whole_frame;

pub use artwork::{Artwork, CoverArtwork};
pub use composite::{MATTE_HEIGHT, MATTE_SIZES, MATTE_WIDTH};
/// MEASUREMENT ONLY (branch `measure/matte-temporal`, never merged).
#[doc(hidden)]
pub use composite::{blend_by_alpha, scale_matte_to_plane, strong_blur};
#[doc(hidden)]
pub use composite::{tile_weights, weighted_backdrop};
pub use frame_cover::FrameCover;
pub use mask_geometry::{MaskShape, MaskTestPoints};
pub use own_square::{OWN_SIDE, square_rgba};
pub use settings::{
    BackgroundEffect, Bgr, EmojiChoice, MASK_WHITE, MaskKind, MosaicSize, OwnPick, RenderSettings,
};
pub use whole_frame::{CoverPicture, FittedPicture};
