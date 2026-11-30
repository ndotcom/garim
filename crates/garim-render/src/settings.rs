// SPDX-License-Identifier: GPL-3.0-or-later
//! The renderer's own configuration: what the user chose to cover with.

use garim_core::CoverStyle;

/// What the user chose. The caller owns it, builds it from its own settings
/// (this crate reads no file) and may replace it between frames with
/// [`crate::FrameCover::set_settings`]. There is deliberately no `Default`:
/// [`CoverStyle`] has none, and the app chooses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RenderSettings {
    /// How each face region is covered (가리는 방식).
    pub style: CoverStyle,
    /// The cover colour, used by every fill and by the whole-frame cover.
    pub colour: Bgr,
    /// The block size of [`CoverStyle::Mosaic`].
    pub mosaic: MosaicSize,
}

/// An opaque colour in the output's byte order (ADR-0017: BGRA, alpha 0xFF).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Bgr {
    /// Blue.
    pub blue: u8,
    /// Green.
    pub green: u8,
    /// Red.
    pub red: u8,
}

impl Bgr {
    /// The colour as one opaque BGRA pixel.
    pub(crate) const fn pixel(self) -> [u8; 4] {
        [self.blue, self.green, self.red, 0xFF]
    }
}

/// How coarse the mosaic is (잘게 / 보통 / 크게): the number of blocks across
/// the region's longer side.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MosaicSize {
    /// 잘게: 12 blocks across.
    Fine,
    /// 보통: 8 blocks across; the default.
    #[default]
    Medium,
    /// 크게: 5 blocks across.
    Coarse,
}

impl MosaicSize {
    /// Blocks across the longer side of a region.
    ///
    /// Provisional figures (<https://github.com/ndotcom/garim/issues/49>),
    /// from `research_notes/가림 캠 필터 공개코드 조사/
    /// cover_artwork_and_2d_mask.md` Q3: 보통 at most about 8 blocks across
    /// the enlarged box, 잘게 never finer than about 12; 크게 below the about
    /// 6x7 blocks per face that McPherson et al. 2016 still identified. No
    /// mosaic hides a face from a network trained on mosaics: the same paper
    /// identifies faces through all three.
    pub(crate) const fn blocks_across(self) -> usize {
        match self {
            MosaicSize::Fine => 12,
            MosaicSize::Medium => 8,
            MosaicSize::Coarse => 5,
        }
    }
}
