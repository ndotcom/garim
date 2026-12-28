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
    /// The cover colour, used by every region fill, by the background
    /// effect's backdrop when it has no picture, and as the dental mask's
    /// base colour ([`MASK_WHITE`] draws its own off-white). The
    /// whole-frame cover does not use it: it is black.
    pub colour: Bgr,
    /// The block size of [`CoverStyle::Mosaic`].
    pub mosaic: MosaicSize,
    /// The picture of [`CoverStyle::Emoji`].
    pub emoji: EmojiChoice,
    /// Whether the cover keeps its last covered frame for
    /// `FaceLostSetting::Freeze`: true exactly when that is the user's
    /// face-lost setting, since a `Covered` plan does not carry the setting.
    /// The frame-sized buffer is made by [`crate::FrameCover::new`] only
    /// when this is true; turning it off with
    /// [`crate::FrameCover::set_settings`] frees it, and turning it on there
    /// makes none, so nothing is kept until a new cover is built.
    pub keep_covered: bool,
    /// The health-mask style's hold (ADR-0004, amendment of 2026-12-05):
    /// keep live frames for the standing picture, honour the plan's stand
    /// request, and draw each region by its [`garim_core::RegionDraw`].
    /// Effective only together with [`CoverStyle::Mask`]; under another
    /// style, or when false, the cover draws its style over every region and
    /// never stands. Like `keep_covered`, its frame-sized buffer is made
    /// only by [`crate::FrameCover::new`]: turning it on with
    /// [`crate::FrameCover::set_settings`] keeps nothing for standing until
    /// a new cover is built.
    pub mask_hold: bool,
    /// 배경 (ADR-0028): what is drawn behind the person before any cover.
    /// The buffers an effect needs are made only by
    /// [`crate::FrameCover::new`]; a cover built with
    /// [`BackgroundEffect::None`] and given another effect with
    /// [`crate::FrameCover::set_settings`] refuses every frame (stage
    /// `Render`, `Retry`: the neutral frame) until a new cover is built,
    /// so it never draws the camera picture the user chose to hide.
    pub background: BackgroundEffect,
    /// Which bundled background picture is asked for, as a number the
    /// application assigns. `None`: the picture the cover was built with,
    /// whichever it is. The cover does not read it: it is part of the
    /// settings so that asking for another picture is a change of settings,
    /// which the loop answers by building a cover with that picture.
    pub picture: Option<std::num::NonZeroU8>,
    /// The mask's shape. Read by the trust test of the frame planned under
    /// these settings and by the cover that draws that frame
    /// ([`crate::FrameCover::with_own_mask`]), so the two use one shape.
    pub mask_kind: MaskKind,
}

/// Which mask shape the health-mask style draws and its trust test reads
/// (ADR-0025, amendment of 2026-12-13). [`crate::MaskShape::of`] is the one
/// place a kind becomes a shape.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum MaskKind {
    /// The dental health mask ([`crate::MaskShape::dental`]); the default.
    #[default]
    Dental,
    /// The three-panel folded mask ([`crate::MaskShape::three_panel`]).
    ThreePanel,
}

/// 배경: 그대로, 흐림 or 이미지 (ADR-0028). With an effect, the camera
/// picture is composited under the frame's person matte
/// ([`garim_core::CoverInput::matte`]) over the background before the face
/// covers are drawn, and a face's blur samples that composite. With no
/// usable matte, 흐림 draws the whole frame strongly blurred with the covers
/// over it, and 이미지 draws the picture alone, with no camera pixel and no
/// cover (ADR-0028, item 4).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BackgroundEffect {
    /// 그대로: no effect; the default.
    #[default]
    None,
    /// 흐림: the camera picture strongly blurred behind the person.
    Blur,
    /// 이미지: the whole-frame picture ([`crate::CoverArtwork::whole_frame`])
    /// behind the person; the mask colour when there is none.
    Picture,
}

/// One pick of the user's own picture: a number the application assigns,
/// never reused within a process, so that a new pick is a change of
/// settings (the loop then builds a cover that holds the new picture), as
/// [`RenderSettings::picture`] is for the background.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OwnPick(pub std::num::NonZeroU32);

impl OwnPick {
    /// The pick the user's stored choice names: "my picture", whichever is
    /// held. The application numbers the picks it installs from 2 on, so
    /// this differs from every one of them.
    pub const STORED: OwnPick = OwnPick(std::num::NonZeroU32::MIN);
}

/// The six emoji of 이모지, in the order of [`crate::CoverArtwork::emoji`]:
/// Noto Emoji's `emoji_u1f600`, `1f602`, `1f60e`, `1f431`, `1f436` and
/// `1f43c` (ADR-0015); and the user's own picture in their place
/// ([`crate::CoverArtwork::own`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum EmojiChoice {
    /// 😀, U+1F600; the default.
    #[default]
    Grinning,
    /// 😂, U+1F602.
    Joy,
    /// 😎, U+1F60E.
    Sunglasses,
    /// 🐱, U+1F431.
    Cat,
    /// 🐶, U+1F436.
    Dog,
    /// 🐼, U+1F43C.
    Panda,
    /// The user's own picture ([`crate::CoverArtwork::own`]); a face is
    /// blurred over its region while the cover holds none.
    Own(OwnPick),
}

impl EmojiChoice {
    /// The index of this emoji in [`crate::CoverArtwork::emoji`]; `None`
    /// for [`EmojiChoice::Own`], which is not in that array.
    pub(crate) const fn index(self) -> Option<usize> {
        match self {
            EmojiChoice::Grinning => Some(0),
            EmojiChoice::Joy => Some(1),
            EmojiChoice::Sunglasses => Some(2),
            EmojiChoice::Cat => Some(3),
            EmojiChoice::Dog => Some(4),
            EmojiChoice::Panda => Some(5),
            EmojiChoice::Own(_) => None,
        }
    }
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

/// The picked colour at which the dental mask draws its own judged
/// off-white: the app's White swatch (R, G, B = f7, f8, f9; `garim-app`'s
/// test `the_white_swatch_is_the_masks_white` ties the two). Every other
/// colour is scaled against it per channel, so no picked colour can fail:
/// any `Bgr` maps to a drawable base colour.
pub const MASK_WHITE: Bgr = Bgr {
    blue: 0xf9,
    green: 0xf8,
    red: 0xf7,
};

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
    /// From `research_notes/가림 캠 필터 공개코드 조사/
    /// cover_artwork_and_2d_mask.md` Q3 (the figures decided by the
    /// coordinator under the maintainer's delegation, 2026-12-26;
    /// `docs/roadmap.md`): 보통 at most about 8 blocks across
    /// the enlarged box, 잘게 never finer than about 12; 크게 below the about
    /// 6x7 blocks per face that McPherson et al. 2016 still identified. No
    /// mosaic hides a face from a network trained on mosaics: the same paper
    /// identifies faces through all three. The count scales with the region;
    /// deface and obs-detect, and blurcam and Webcamoid as the research note
    /// reports them, fix a block size in pixels instead, so their mosaic
    /// weakens as a face grows.
    pub(crate) const fn blocks_across(self) -> usize {
        match self {
            MosaicSize::Fine => 12,
            MosaicSize::Medium => 8,
            MosaicSize::Coarse => 5,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_mask_kind_is_dental() {
        assert_eq!(MaskKind::default(), MaskKind::Dental);
    }

    fn with_emoji(emoji: EmojiChoice) -> RenderSettings {
        RenderSettings {
            style: CoverStyle::Emoji,
            colour: MASK_WHITE,
            mosaic: MosaicSize::Medium,
            emoji,
            keep_covered: false,
            mask_hold: false,
            background: BackgroundEffect::None,
            picture: None,
            mask_kind: MaskKind::Dental,
        }
    }

    #[test]
    fn another_pick_is_another_setting() {
        let pick = |n| EmojiChoice::Own(OwnPick(std::num::NonZeroU32::new(n).unwrap()));
        assert_ne!(with_emoji(pick(2)), with_emoji(pick(3)));
        assert_eq!(with_emoji(pick(2)), with_emoji(pick(2)));
        assert_eq!(OwnPick::STORED.0.get(), 1);
    }

    #[test]
    fn the_emoji_array_is_not_indexed_for_own() {
        assert_eq!(EmojiChoice::Own(OwnPick::STORED).index(), None);
        assert_eq!(EmojiChoice::Grinning.index(), Some(0));
        assert_eq!(EmojiChoice::Panda.index(), Some(5));
    }
}
