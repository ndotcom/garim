// SPDX-License-Identifier: GPL-3.0-or-later
//! The three controls under the preview (`docs/ui-spec.md` section 4):
//! 가리는 방식, a segmented control of four (마스크, 모자이크, 이모지,
//! 비활성), below it the middle control the mode selects, in a slot of one
//! fixed height (two mask-shape buttons (마스크 종류), a divider and the
//! six colour swatches (마스크 색상), the three mosaic sizes, the six
//! emoji and the user's own picture as a seventh tile while there is one,
//! or under 비활성 one sentence and no control), and below the slot
//! 배경, a segmented control of three (그대로, 흐림, 이미지).
//!
//! Invariants:
//! - These controls choose how a face is covered and what is drawn behind
//!   the person: they change only `style`, `mask_shape`, `colour`,
//!   `mosaic`, `emoji` and `background`, and pass every other setting
//!   through as it came. The
//!   fourth segment, 비활성, is the one place in the program that switches
//!   covering off: it is reported as [`ControlsOutput::covering`], never
//!   stored in the settings, and any other style's segment switches it on
//!   again.
//! - Nothing outside the slot moves when the mode changes, and nothing
//!   moves with the language: every rect comes from the tokens and the
//!   width, never from a text's length. A segment's text too long for it
//!   is cut with an ellipsis, as libadwaita's and GTK's toggle groups cut
//!   (`can-shrink`); its accessible name stays whole, and no tooltip is
//!   shown.
//! - Each control is a [`group`] (one Tab stop, arrows inside). The chosen
//!   item is marked by a tick or the segment's fill, never by a ring; the
//!   ring is keyboard focus only. Nothing clips the ring or the badge.
//! - No chosen item's name is painted: the chosen emoji's and the chosen
//!   colour's are carried by their own tile and swatch. The titles of the
//!   label rows are painted text without a node: each group carries its
//!   title as its name. So is the reason at the right of the 배경 label row
//!   while 흐림 and 이미지 are refused: the disabled items' descriptions
//!   carry the reason. The
//!   one exception is the link 이미지 바꾸기 at the right of the 배경 label
//!   row under 이미지, which opens the picker: a real link node, always
//!   followed by the window's navigation chevron, which the plain texts at
//!   that place never carry. Its node is registered before the 배경 group,
//!   from the effect as the pass began, so the keyboard order is the order
//!   seen; it is painted after the group, from this pass's choice, so a
//!   change of effect shows or hides it in the same pass. The other
//!   exceptions are the own picture's links at the right of the 이모지
//!   label row ([`OwnRow`]): 지우기 and the link that opens the system's
//!   file panel. They carry no chevron (neither opens a screen of the
//!   window), are registered before the emoji group in that order, and are
//!   never drawn or described as disabled, since a focused control that
//!   turns disabled loses the focus.
//! - The own picture's tile is an ordinary item of the emoji group: an
//!   arrow or a click chooses it and opens nothing, because a radio item
//!   that opened a panel when arrowed to would change the context on focus
//!   (WCAG 3.2.1). Adding a picture is the link's, outside the group, as
//!   GNOME's Background panel has its "Add Picture…" button outside the
//!   grid.
//! - Sizes, gaps, radii and colours are `design/components.css`'s (`.seg`,
//!   `.group .label`, `.swatches`, `.swatch`, `.picked`) through
//!   [`tokens`]; the few lengths the CSS writes as literals with no token
//!   are named below with their rule.

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{
    Align, Color32, CornerRadius, CursorIcon, FontSelection, Galley, Id, Painter, Pos2, Rect,
    Response, Sense, Shape, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, WidgetInfo,
    WidgetText, epaint::QuadraticBezierShape, pos2, vec2,
};
use garim_core::{CoverStyle, Covering};
use garim_render::{BackgroundEffect, EmojiChoice, MaskKind, MosaicSize, OwnPick};

use crate::i18n::Strings;
use crate::settings::{ALL_MASK_SHAPES, OFFERED_STYLES, Swatch, UserSettings};
use crate::theme::fonts;
use crate::theme::tokens::{self, Palette, TextToken, radius, size, space};
use crate::window::group::{Item, ItemLook, focus_ring, group, group_enabled, item_id, pressed};
use crate::window::icons::{self, Icon};

/// `.seg button`'s `min-height`; no token holds it.
const SEGMENT_HEIGHT: f32 = 34.0;
/// `.seg`: the segments and the track's `padding` (`space-x1`) round them.
const TRACK_HEIGHT: f32 = SEGMENT_HEIGHT + 2.0 * space::X1;
/// `.swatches`: a 32 px swatch or emoji with `padding: 4px 0`.
const ROW_HEIGHT: f32 = size::SWATCH + 2.0 * space::X1;
/// A label row (`.group .label`, `t4-medium`), the group's `gap` and a
/// segmented control: the 가리는 방식 group, and the 배경 group.
const GROUP_HEIGHT: f32 = tokens::T4_MEDIUM.line_height + space::X2 + TRACK_HEIGHT;
/// The middle slot: a label row, the gap and the tallest of the three
/// middle controls, so changing the mode never moves what is below.
const SLOT_HEIGHT: f32 = tokens::T4_MEDIUM.line_height + space::X2 + max(TRACK_HEIGHT, ROW_HEIGHT);
/// `.picked`'s side.
const BADGE: f32 = 14.0;
/// `.picked`'s `right: -3px; top: -3px`.
const BADGE_OVERHANG: f32 = 3.0;
/// `.picked`'s white edge, `box-shadow: 0 0 0 2px`.
const BADGE_EDGE: f32 = 2.0;
/// `.picked .icon`'s side.
const BADGE_TICK: f32 = 9.0;
/// `.icon.s16`: the tick in a swatch's centre.
const SWATCH_TICK: f32 = 16.0;
/// The box of the link's chevron: the bar's icon box, as the box of
/// Settings' rows to its information screens.
const CHEVRON_BOX: f32 = 18.0;
/// The width of the line between the shape buttons and the swatches.
const DIVIDER: f32 = 1.0;
/// The width of a shape button's outline.
const OUTLINE: f32 = 1.5;

const fn max(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

/// The identifiers of `controls.ftl` (the picker's among them), for the
/// tests that hold the files and the code to the same list.
#[cfg(test)]
pub(crate) const CONTROLS_IDS: &[&str] = &[
    STYLE_ID,
    SEGMENT_IDS[0],
    SEGMENT_IDS[1],
    SEGMENT_IDS[2],
    SEGMENT_IDS[3],
    OFF_NOTE_ID,
    OFF_NOT_IN_EFFECT_ID,
    MASK_SHAPE_ID,
    MASK_SHAPE_IDS[0],
    MASK_SHAPE_IDS[1],
    "controls-mask-colour",
    "controls-mosaic-size",
    "controls-emoji",
    MOSAIC_IDS[0],
    MOSAIC_IDS[1],
    MOSAIC_IDS[2],
    SWATCH_IDS[0],
    SWATCH_IDS[1],
    SWATCH_IDS[2],
    SWATCH_IDS[3],
    SWATCH_IDS[4],
    SWATCH_IDS[5],
    EMOJI_IDS[0],
    EMOJI_IDS[1],
    EMOJI_IDS[2],
    EMOJI_IDS[3],
    EMOJI_IDS[4],
    EMOJI_IDS[5],
    OWN_ID,
    OWN_ADD_ID,
    OWN_CHANGE_ID,
    OWN_CHANGE_NAME_ID,
    OWN_REMOVE_ID,
    OWN_REMOVE_NAME_ID,
    BACKGROUND_ID,
    BACKGROUND_IDS[0],
    BACKGROUND_IDS[1],
    BACKGROUND_IDS[2],
    BACKGROUND_UNAVAILABLE_ID,
    BACKGROUND_UNAVAILABLE_DETAIL_ID,
    BACKGROUND_CHANGE_ID,
    crate::window::picker_view::TITLE_ID,
    crate::window::picker_view::GRID_ID,
    crate::window::picker_view::PICTURE_IDS[0],
    crate::window::picker_view::PICTURE_IDS[1],
    crate::window::picker_view::PICTURE_IDS[2],
    crate::window::picker_view::PICTURE_IDS[3],
    crate::window::picker_view::PICTURE_IDS[4],
    crate::window::picker_view::PICTURE_IDS[5],
    crate::window::picker_view::PICTURE_IDS[6],
    crate::window::picker_view::PICTURE_IDS[7],
    crate::window::picker_view::PICTURE_IDS[8],
    crate::window::picker_view::PICTURE_IDS[9],
    crate::window::picker_view::PICTURE_IDS[10],
    crate::window::picker_view::PICTURE_IDS[11],
    crate::window::picker_view::PICTURE_IDS[12],
    crate::window::picker_view::PICTURE_IDS[13],
    crate::window::picker_view::PICTURE_IDS[14],
    crate::window::picker_view::PICTURE_IDS[15],
    crate::window::picker_view::PICTURE_IDS[16],
    crate::window::picker_view::PICTURE_IDS[17],
    crate::window::picker_view::PICTURE_IDS[18],
    crate::window::picker_view::PICTURE_IDS[19],
    crate::window::picker_view::PICTURE_IDS[20],
    crate::window::picker_view::PICTURE_IDS[21],
    crate::window::picker_view::PICTURE_IDS[22],
    crate::window::picker_view::PICTURE_IDS[23],
];

const STYLE_ID: &str = "controls-style";

const BACKGROUND_ID: &str = "controls-background";
const BACKGROUND_EFFECTS: [BackgroundEffect; 3] = [
    BackgroundEffect::None,
    BackgroundEffect::Blur,
    BackgroundEffect::Picture,
];
const BACKGROUND_IDS: [&str; 3] = [
    "controls-background-none",
    "controls-background-blur",
    "controls-background-image",
];
/// The reason at the right end of the 배경 label row while the effects are
/// refused.
const BACKGROUND_UNAVAILABLE_ID: &str = "controls-background-unavailable";
/// The refused segments' accessible description.
const BACKGROUND_UNAVAILABLE_DETAIL_ID: &str = "controls-background-unavailable-detail";
/// The link that opens the picker, at the right end of the 배경 label row.
const BACKGROUND_CHANGE_ID: &str = "controls-background-change";

/// The names of [`OFFERED_STYLES`], in its order.
const STYLE_IDS: [&str; 3] = [
    "controls-style-mask",
    "controls-style-mosaic",
    "controls-style-emoji",
];

/// The 가리는 방식 group's segments: the three styles, then 비활성, which
/// switches covering off ([`OFF_SEGMENT`]).
const SEGMENT_IDS: [&str; 4] = [
    STYLE_IDS[0],
    STYLE_IDS[1],
    STYLE_IDS[2],
    "controls-style-off",
];

/// The index of 비활성 in [`SEGMENT_IDS`]; it indexes no style.
const OFF_SEGMENT: usize = 3;

/// The sentence the middle slot holds under 비활성.
const OFF_NOTE_ID: &str = "controls-off-note";

/// The sentence the middle slot holds under 비활성 while the loop covers in
/// place of the user's Off (`keeper::Replaced::covering_off`): the choice stays
/// selected and the sentence says it is not in effect.
const OFF_NOT_IN_EFFECT_ID: &str = "controls-off-note-not-in-effect";

/// The shape group's name, which is also the title painted over the shape
/// buttons.
const MASK_SHAPE_ID: &str = "controls-mask-shape";
/// The names of [`ALL_MASK_SHAPES`], in its order: ordinals, since the two
/// designs have no name.
const MASK_SHAPE_IDS: [&str; 2] = ["controls-mask-shape-first", "controls-mask-shape-second"];

const SWATCHES: [Swatch; 6] = [
    Swatch::White,
    Swatch::Beige,
    Swatch::Pink,
    Swatch::Blue,
    Swatch::Sky,
    Swatch::Black,
];
const SWATCH_IDS: [&str; 6] = [
    "controls-colour-white",
    "controls-colour-beige",
    "controls-colour-pink",
    "controls-colour-blue",
    "controls-colour-sky",
    "controls-colour-black",
];

const MOSAICS: [MosaicSize; 3] = [MosaicSize::Fine, MosaicSize::Medium, MosaicSize::Coarse];
const MOSAIC_IDS: [&str; 3] = [
    "controls-mosaic-fine",
    "controls-mosaic-medium",
    "controls-mosaic-coarse",
];

const EMOJI: [EmojiChoice; 6] = [
    EmojiChoice::Grinning,
    EmojiChoice::Joy,
    EmojiChoice::Sunglasses,
    EmojiChoice::Cat,
    EmojiChoice::Dog,
    EmojiChoice::Panda,
];
const EMOJI_IDS: [&str; 6] = [
    "controls-emoji-grinning",
    "controls-emoji-joy",
    "controls-emoji-sunglasses",
    "controls-emoji-cat",
    "controls-emoji-dog",
    "controls-emoji-panda",
];

/// The seventh emoji tile, the user's own picture, after [`EMOJI`]'s.
const OWN_ID: &str = "controls-emoji-own";
const OWN_INDEX: usize = EMOJI.len();
/// The link that opens the file panel while it stands alone.
const OWN_ADD_ID: &str = "controls-own-add";
/// The same link beside 지우기: shorter, named in full on its node.
const OWN_CHANGE_ID: &str = "controls-own-change";
const OWN_CHANGE_NAME_ID: &str = "controls-own-change-name";
/// 지우기, shown and named.
const OWN_REMOVE_ID: &str = "controls-own-remove";
const OWN_REMOVE_NAME_ID: &str = "controls-own-remove-name";
/// The empty own tile's description: the strip's sentence for a picture
/// that cannot be found, so that the tile says it where the user acts.
const OWN_MISSING_ID: &str = "state-strip-own-missing";

/// The emoji tiles' pictures: the cover's own bundled files
/// ([`crate::artwork::emoji_png`]), decoded and uploaded once, the first
/// time the tiles are shown, with mipmaps so the 512 px pictures drawn at
/// 32 px do not alias. A picture that does not decode leaves its tile
/// empty. The own picture's tile has one texture per pick, uploaded when
/// the pick held differs from the one uploaded and dropped when nothing is
/// held.
pub(crate) struct EmojiPictures {
    /// In [`EMOJI`]'s order.
    sources: [&'static [u8]; 6],
    textures: Option<[Option<TextureHandle>; 6]>,
    own: Option<(OwnPick, TextureHandle)>,
}

impl EmojiPictures {
    /// The bundled pictures, not yet decoded.
    pub(crate) fn new() -> EmojiPictures {
        EmojiPictures::from_sources(crate::artwork::bundled_emoji_pngs())
    }

    fn from_sources(sources: [&'static [u8]; 6]) -> EmojiPictures {
        EmojiPictures {
            sources,
            textures: None,
            own: None,
        }
    }

    fn textures(&mut self, ctx: &egui::Context) -> &[Option<TextureHandle>; 6] {
        let sources = &self.sources;
        self.textures
            .get_or_insert_with(|| std::array::from_fn(|index| upload(ctx, sources[index], index)))
    }

    /// The own picture's texture for `tile` (the slot's pick, side and
    /// straight RGBA), uploaded only when its pick differs from the one
    /// uploaded; none, and the old one dropped, when nothing is held or the
    /// pixels are not a square of that side.
    fn own_texture(
        &mut self,
        ctx: &egui::Context,
        tile: Option<&(OwnPick, u32, Arc<[u8]>)>,
    ) -> Option<TextureHandle> {
        let Some((pick, side, rgba)) = tile else {
            self.own = None;
            return None;
        };
        if self.own.as_ref().is_none_or(|(held, _)| held != pick) {
            self.own = own_image(*side, rgba).map(|image| {
                (
                    *pick,
                    ctx.load_texture("garim-emoji-own", image, mipmapped()),
                )
            });
        }
        self.own.as_ref().map(|(_, texture)| texture.clone())
    }
}

/// The own picture's straight RGBA as an image, when it holds exactly
/// `side` squared pixels: the slot promises it, and a wrong length would
/// make egui panic on the window's thread.
fn own_image(side: u32, rgba: &[u8]) -> Option<egui::ColorImage> {
    let side = usize::try_from(side).ok().filter(|side| *side > 0)?;
    let length = side.checked_mul(side)?.checked_mul(4)?;
    (length == rgba.len()).then(|| egui::ColorImage::from_rgba_unmultiplied([side, side], rgba))
}

/// Linear filtering with mipmaps, so pictures of hundreds of pixels drawn
/// at 32 px do not alias.
fn mipmapped() -> TextureOptions {
    TextureOptions {
        mipmap_mode: Some(egui::TextureFilter::Linear),
        ..TextureOptions::LINEAR
    }
}

/// One picture as a texture: decoded as `crate::artwork` decodes it, to
/// straight-alpha RGBA, which `ColorImage::from_rgba_unmultiplied` takes.
fn upload(ctx: &egui::Context, png: &[u8], index: usize) -> Option<TextureHandle> {
    let icon = match eframe::icon_data::from_png_bytes(png) {
        Ok(icon) => icon,
        Err(_) => {
            // The bundled index only: the decoder's text is another library's.
            tracing::warn!(
                picture = index,
                "an emoji picture of the controls does not decode; its tile stays empty"
            );
            return None;
        }
    };
    let side = [icon.width as usize, icon.height as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(side, &icon.rgba);
    Some(ctx.load_texture(format!("garim-emoji-{index}"), image, mipmapped()))
}

/// What the 이모지 row knows of the user's own picture for one pass. No
/// `Debug`: the tile holds pixels, which are never logged.
#[derive(Clone, Default)]
pub(crate) struct OwnRow {
    /// The picture the slot holds: its pick, its side and its straight
    /// RGBA (`OwnCovers::tile`); none while nothing is held.
    pub(crate) tile: Option<(OwnPick, u32, Arc<[u8]>)>,
    /// Whether the system has a file panel: only then is the link that
    /// adds or changes the picture shown.
    pub(crate) panel: bool,
}

/// What one of the own picture's links asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OwnAsk {
    /// The add/change link: open the system's file panel.
    Pick,
    /// 지우기: take the own picture away.
    Remove,
}

/// What the controls did in one pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ControlsOutput {
    /// `user` with this pass's choice applied, when the user changed
    /// something.
    pub(crate) chosen: Option<UserSettings>,
    /// Covering as this pass's press set it, when it changed: `Off` by a
    /// press of 비활성, `On` by a press of any style's segment while it was
    /// off (the stored style's own included, which changes no setting).
    pub(crate) covering: Option<Covering>,
    /// The link 이미지 바꾸기 was activated (a primary click, or a first
    /// Enter or Space while it has the focus).
    pub(crate) change_picture: bool,
    /// One of the own picture's links was activated, as the link above.
    pub(crate) own: Option<OwnAsk>,
}

/// Draws the controls for one pass under what `ui` has placed, at the
/// window's side margins, showing `user` with covering as `covering` (under
/// `Off` the 비활성 segment is chosen and the slot holds its sentence, which
/// says the choice is not in effect while `replaced`: the running loop was
/// handed covering on in its place, `keeper::Replaced::covering_off`), and
/// says what the user did; never touches the settings it does not show.
/// `has_segmenter` says whether the background
/// model is usable: without it 흐림 and 이미지 cannot be chosen.
/// `can_pick` says whether a picture can be picked (the pictures loaded):
/// only then, under 이미지 with the model, is the link 이미지 바꾸기 shown
/// ([`link_drawn`]). `link_ring` says whether the link draws its focus
/// ring while focused: false while it holds a focus the caller gave it
/// after a return made with the pointer. The 이모지 row draws `pictures`
/// and what `emoji_row.1` says of the user's own picture ([`OwnRow`]).
pub(crate) fn controls(
    ui: &mut Ui,
    strings: &Strings,
    (user, replaced, covering): (&UserSettings, bool, Covering),
    emoji_row: (&mut EmojiPictures, &OwnRow),
    has_segmenter: bool,
    can_pick: bool,
    link_ring: bool,
) -> ControlsOutput {
    // The preview and the first control are `space-x4` apart; egui already
    // puts its item spacing between the two allocations.
    let lead = (space::X4 - ui.spacing().item_spacing.y).max(0.0);
    let height = lead + GROUP_HEIGHT + space::X4 + SLOT_HEIGHT + space::X4 + GROUP_HEIGHT;
    let (whole, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let inner = whole.shrink2(vec2(space::X4, 0.0));
    let style_row = Rect::from_min_size(
        inner.min + vec2(0.0, lead),
        vec2(inner.width(), GROUP_HEIGHT),
    );
    let slot = Rect::from_min_size(
        pos2(inner.left(), style_row.bottom() + space::X4),
        vec2(inner.width(), SLOT_HEIGHT),
    );
    let mut next = *user;
    let mut now_covering = covering;
    if let Some(index) = style_control(ui, strings, style_row, (user.style, covering)) {
        if index == OFF_SEGMENT {
            now_covering = Covering::Off;
        } else if let Some(style) = OFFERED_STYLES.get(index) {
            next.style = *style;
            now_covering = Covering::On;
        }
    }
    // From the style and covering chosen in this very pass, so the slot
    // never shows the old mode's control for a frame.
    let own_ask = middle_control(
        ui,
        strings,
        slot,
        (&mut next, replaced, now_covering),
        emoji_row,
    );
    let background_row = Rect::from_min_size(
        pos2(inner.left(), slot.bottom() + space::X4),
        vec2(inner.width(), GROUP_HEIGHT),
    );
    let linked = |effect| link_drawn(effect, has_segmenter, can_pick);
    let text = strings.label(BACKGROUND_CHANGE_ID);
    let link_rect = link_rect(background_row);
    // Before the group, so the link comes first in the keyboard order.
    let id = background_link();
    let link = linked(user.background).then(|| link_node(ui, id, link_rect, &text));
    let background = (user.background, has_segmenter, can_pick && has_segmenter);
    if let Some(effect) = background_control(ui, strings, background_row, background) {
        next.background = effect;
    }
    if linked(next.background) {
        paint_link(
            ui,
            link_rect,
            (&text, true),
            link.as_ref().map(|(response, _)| response),
            link_ring,
        );
    }
    ControlsOutput {
        chosen: (next != *user).then_some(next),
        covering: (now_covering != covering).then_some(now_covering),
        change_picture: link.is_some_and(|(_, activated)| activated),
        own: own_ask,
    }
}

/// The link 이미지 바꾸기's id, so the caller can give it the keyboard
/// focus when the picker opened from it closes.
pub(crate) fn background_link() -> Id {
    Id::unique("garim-controls-background-change")
}

/// Whether the link 이미지 바꾸기 is drawn for the background `effect`:
/// only under 이미지, with the background model usable (`has_segmenter`)
/// and pictures to pick (`can_pick`). The one condition the controls draw
/// the link by, so a caller that focuses it asks the same question.
pub(crate) fn link_drawn(effect: BackgroundEffect, has_segmenter: bool, can_pick: bool) -> bool {
    effect == BackgroundEffect::Picture && has_segmenter && can_pick
}

/// The link's rectangle: the right half of the label row at the top of
/// `row`, the label line's height.
fn link_rect(row: Rect) -> Rect {
    let width = name_width(row);
    Rect::from_min_size(
        pos2(row.right() - width, row.top()),
        vec2(width, tokens::T4_MEDIUM.line_height),
    )
}

/// The link `id`'s node over `rect`, named `name` (its accessible name,
/// which may say more than the text painted), with the pointing hand on
/// hover, never disabled; whether it was activated in this pass
/// ([`pressed`]). Used by the main view's 이미지 바꾸기, the only way to the
/// picker, and by the own picture's links; paint it with [`paint_link`].
pub(crate) fn link_node(ui: &mut Ui, id: Id, rect: Rect, name: &str) -> (Response, bool) {
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(Role::Link, true, name));
    let activated = pressed(ui, &response);
    (response, activated)
}

/// The link painted in `rect`: a faint fill while hovered, the focus ring
/// while it has the focus and `ring` is true, the text right-aligned in
/// `t4-medium` `fg-neutral` (cut with an ellipsis if it does not fit) and
/// with `chevron`, the chevron in its box at the right end (a link to a
/// screen of the window has it; one that acts in place or opens the
/// system's panel has none). `response` is its node's, when
/// it has one in this pass ([`link_node`]). `ring` is false while the link
/// holds a focus given after a return made with the pointer: the ring is
/// for keyboard focus only.
pub(crate) fn paint_link(
    ui: &Ui,
    rect: Rect,
    (text, chevron): (&str, bool),
    response: Option<&Response>,
    ring: bool,
) {
    let palette = tokens::palette(ui.ctx().theme());
    let painter = ui.painter();
    let corners = CornerRadius::same(radius::R2 as u8);
    if response.is_some_and(Response::hovered) {
        painter.rect_filled(rect, corners, palette.bg_neutral_weak_alpha.color32());
    }
    if ring && response.is_some_and(Response::has_focus) {
        focus_ring(painter, rect, radius::R2, palette);
    }
    let colour = palette.fg_neutral.color32();
    let mut right = rect.right();
    if chevron {
        let centre = pos2(rect.right() - CHEVRON_BOX / 2.0, rect.center().y);
        icons::paint(painter, Icon::ChevronRight, centre, CHEVRON_BOX, colour);
        right -= CHEVRON_BOX + space::X1;
    }
    let room = (right - rect.left()).max(0.0);
    let galley = one_row(painter, text, &tokens::T4_MEDIUM, colour, room);
    painter.galley(
        pos2(right - galley.size().x, rect.top()),
        galley,
        Color32::PLACEHOLDER,
    );
}

/// 배경: its label row and its segmented control. Without the model
/// (`has_segmenter` false) only 그대로 can be chosen: the row's label row
/// carries the reason, and each refused segment its fuller sentence as its
/// accessible description. With `beside_link` the label keeps to the row's
/// left half, the link's place. Returns the effect chosen in this pass, if
/// it changed.
fn background_control(
    ui: &mut Ui,
    strings: &Strings,
    row: Rect,
    (background, has_segmenter, beside_link): (BackgroundEffect, bool, bool),
) -> Option<BackgroundEffect> {
    let label = strings.label(BACKGROUND_ID);
    let track = if has_segmenter {
        label_row(ui, row, &label, beside_link)
    } else {
        let reason = strings.label(BACKGROUND_UNAVAILABLE_ID);
        label_row_with_reason(ui, row, &label, &reason)
    };
    let names = BACKGROUND_IDS.map(|id| strings.label(id));
    let chosen = index_of(&BACKGROUND_EFFECTS, background);
    let id = Id::unique("garim-controls-background");
    let enabled = |index| has_segmenter || BACKGROUND_EFFECTS[index] == BackgroundEffect::None;
    let picked = segmented(ui, id, track, &label, &names, chosen, enabled);
    if !has_segmenter {
        let detail = strings.label(BACKGROUND_UNAVAILABLE_DETAIL_ID);
        for index in (0..names.len()).filter(|&index| !enabled(index)) {
            ui.ctx().accesskit_node_builder(item_id(id, index), |node| {
                node.set_description(detail.as_str());
            });
        }
    }
    picked.map(|index| BACKGROUND_EFFECTS[index])
}

/// [`label_row`] for a row whose choices are refused: the label keeps to
/// the row's left half, and `reason` stands at the row's right end in
/// `t4-medium` `fg-neutral`, in the width the label leaves (one line, cut
/// with an ellipsis); when that width cannot hold even the ellipsis,
/// nothing of it is painted: a lone ellipsis would say nothing, and would
/// run into the label. Painted without a node.
fn label_row_with_reason(ui: &Ui, area: Rect, label: &str, reason: &str) -> Rect {
    let palette = tokens::palette(ui.ctx().theme());
    let token = &tokens::T4_MEDIUM;
    let painter = ui.painter();
    let muted = palette.fg_neutral_muted.color32();
    let galley = one_row(painter, label, token, muted, name_width(area));
    let used = galley.size().x;
    painter.galley(area.min, galley, Color32::PLACEHOLDER);
    let allowed = area.width() - used - space::X2;
    let colour = palette.fg_neutral.color32();
    // The character egui cuts a row with, measured as it would be painted.
    let overflow = egui::text::TextWrapping::default().overflow_character;
    let overflow = overflow.map(String::from).unwrap_or_default();
    let ellipsis = one_row(painter, &overflow, token, colour, f32::INFINITY)
        .size()
        .x;
    if allowed >= ellipsis {
        let galley = one_row(painter, reason, token, colour, allowed);
        let pos = pos2(area.right() - galley.size().x, area.top());
        painter.galley(pos, galley, Color32::PLACEHOLDER);
    }
    let top = area.top() + token.line_height + space::X2;
    Rect::from_min_max(pos2(area.left(), top), area.max)
}

/// 가리는 방식: its label row and its segmented control of four, 비활성
/// chosen while covering is off, else the stored `style`. Returns the
/// index of [`SEGMENT_IDS`] pressed in this pass, if it changed.
fn style_control(
    ui: &mut Ui,
    strings: &Strings,
    row: Rect,
    (style, covering): (CoverStyle, Covering),
) -> Option<usize> {
    let label = strings.label(STYLE_ID);
    let track = label_row(ui, row, &label, false);
    let names = SEGMENT_IDS.map(|id| strings.label(id));
    let chosen = if covering == Covering::On {
        index_of(&OFFERED_STYLES, style)
    } else {
        OFF_SEGMENT
    };
    segmented(
        ui,
        Id::unique("garim-controls-style"),
        track,
        &label,
        &names,
        chosen,
        |_| true,
    )
}

/// The middle control of `next`'s mode, in `slot`; writes its choice into
/// `next`. While covering is off the slot holds only [`off_note`]: no
/// swatch, size or emoji, since none of them is used then; with `replaced`
/// (the loop covers in place of the user's Off) its sentence says the
/// choice is not in effect. Returns what an own picture's link asked for,
/// which only the 이모지 row has.
fn middle_control(
    ui: &mut Ui,
    strings: &Strings,
    slot: Rect,
    (next, replaced, covering): (&mut UserSettings, bool, Covering),
    emoji_row: (&mut EmojiPictures, &OwnRow),
) -> Option<OwnAsk> {
    if covering != Covering::On {
        let id = if replaced {
            OFF_NOT_IN_EFFECT_ID
        } else {
            OFF_NOTE_ID
        };
        off_note(ui, slot, &strings.label(id));
        return None;
    }
    if next.style == CoverStyle::Emoji {
        let (chosen, asked) = emoji(ui, strings, slot, next.emoji, emoji_row);
        next.emoji = chosen.unwrap_or(next.emoji);
        return asked;
    }
    match next.style {
        CoverStyle::Mask => {
            let (shape, colour) = mask_row(ui, strings, slot, (next.mask_shape, next.colour));
            if let Some(index) = shape {
                next.mask_shape = ALL_MASK_SHAPES[index];
            }
            if let Some(index) = colour {
                next.colour = SWATCHES[index];
            }
        }
        CoverStyle::Mosaic => {
            let label = strings.label("controls-mosaic-size");
            let track = label_row(ui, slot, &label, false);
            let names = MOSAIC_IDS.map(|id| strings.label(id));
            let chosen = index_of(&MOSAICS, next.mosaic);
            let id = Id::unique("garim-controls-mosaic");
            if let Some(index) = segmented(ui, id, track, &label, &names, chosen, |_| true) {
                next.mosaic = MOSAICS[index];
            }
        }
        // Drawn above.
        CoverStyle::Emoji => {}
    }
    None
}

/// The sentence of the slot under 비활성, at the label row's place in
/// [`label_row`]'s look, as a label node so that a screen reader reaches
/// it; it takes no focus and is no control. Its node's id is fixed, so the
/// sentence is one node across passes.
fn off_note(ui: &mut Ui, slot: Rect, text: &str) {
    label_row(ui, slot, text, false);
    let rect = Rect::from_min_size(slot.min, vec2(slot.width(), tokens::T4_MEDIUM.line_height));
    let response = ui.interact(rect, Id::unique("garim-controls-off-note"), Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
}

fn index_of<T: PartialEq>(all: &[T], value: T) -> usize {
    all.iter().position(|each| *each == value).unwrap_or(0)
}

/// Paints the label of the label row at the top of `area` (`.group
/// .label`, muted, at the left) without a node: the group carries it. With
/// `with_name` the label keeps to the row's left half, leaving the right
/// half to what stands there (the link 이미지 바꾸기). Returns the rest of
/// `area` below the row and the group's gap.
fn label_row(ui: &Ui, area: Rect, label: &str, with_name: bool) -> Rect {
    let width = if with_name {
        name_width(area)
    } else {
        area.width()
    };
    title(ui, area.min, label, width);
    below_the_label_row(area)
}

/// One title of a label row at `pos`, in [`label_row`]'s look, one row cut
/// with an ellipsis at `width`, without a node.
fn title(ui: &Ui, pos: Pos2, text: &str, width: f32) {
    let palette = tokens::palette(ui.ctx().theme());
    let colour = palette.fg_neutral_muted.color32();
    let galley = one_row(ui.painter(), text, &tokens::T4_MEDIUM, colour, width);
    ui.painter().galley(pos, galley, Color32::PLACEHOLDER);
}

/// The rest of `area` below its label row and the group's gap.
fn below_the_label_row(area: Rect) -> Rect {
    let top = area.top() + tokens::T4_MEDIUM.line_height + space::X2;
    Rect::from_min_max(pos2(area.left(), top), area.max)
}

/// The width each half of a label row shared with what stands at its
/// right may take.
fn name_width(area: Rect) -> f32 {
    ((area.width() - space::X2) / 2.0).max(0.0)
}

/// `text` in `token`'s style, one row cut with an ellipsis at `width`.
fn one_row(
    painter: &Painter,
    text: &str,
    token: &TextToken,
    colour: Color32,
    width: f32,
) -> Arc<Galley> {
    let rich = WidgetText::from(fonts::rich(text, token).color(colour));
    let style = painter.ctx().global_style();
    let job = rich.into_layout_job(&style, FontSelection::Default, Align::Min);
    let mut job = Arc::unwrap_or_clone(job);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

/// `.seg` at the top of `area`: the track and `names.len()` equal segments,
/// one row each, as the group `id` named `label`; a segment for which
/// `enabled` is false cannot be chosen ([`group_enabled`]). Returns the
/// index chosen in this pass, if it changed.
fn segmented(
    ui: &mut Ui,
    id: Id,
    area: Rect,
    label: &str,
    names: &[String],
    chosen: usize,
    enabled: impl Fn(usize) -> bool,
) -> Option<usize> {
    let palette = tokens::palette(ui.ctx().theme());
    let track = Rect::from_min_size(area.min, vec2(area.width(), TRACK_HEIGHT));
    let pill = CornerRadius::same((TRACK_HEIGHT / 2.0) as u8);
    ui.painter()
        .rect_filled(track, pill, palette.bg_neutral_weak_alpha.color32());
    let inside = track.shrink(space::X1);
    let width = inside.width() / names.len() as f32;
    let items: Vec<Item<'_>> = names
        .iter()
        .enumerate()
        .map(|(index, name)| Item {
            name,
            rect: Rect::from_min_size(
                inside.min + vec2(width * index as f32, 0.0),
                vec2(width, SEGMENT_HEIGHT),
            ),
        })
        .collect();
    group_enabled(
        ui,
        id,
        track,
        label,
        &items,
        chosen,
        |_| false,
        enabled,
        |painter, _, item, look| {
            segment(painter, item, look, palette);
        },
    )
}

/// One `.seg button`: the chosen one with its fill and edge, its name one
/// row in `t5-bold`, cut to the segment's padding. A segment that cannot be
/// chosen is dimmed (the disabled text colour); one that is chosen anyway
/// keeps its fill with the muted text colour, as libadwaita dims a checked
/// flat button less, since it names the setting still in force.
fn segment(painter: &Painter, item: &Item<'_>, look: ItemLook, palette: &Palette) {
    let radius = SEGMENT_HEIGHT / 2.0;
    if look.focus_ring {
        focus_ring(painter, item.rect, radius, palette);
    }
    if look.chosen {
        let edge = Stroke::new(1.0, palette.stroke_neutral_muted.color32());
        let corners = CornerRadius::same(radius as u8);
        let fill = palette.palette_gray_00.color32();
        painter.rect(item.rect, corners, fill, edge, StrokeKind::Inside);
    }
    let colour = match (look.chosen, look.enabled) {
        (true, true) => palette.fg_neutral,
        (true, false) | (false, true) => palette.fg_neutral_muted,
        (false, false) => palette.fg_disabled,
    };
    let room = item.rect.width() - 2.0 * space::X2;
    let galley = one_row(
        painter,
        item.name,
        &tokens::T5_BOLD,
        colour.color32(),
        room.max(0.0),
    );
    let pos = item.rect.center() - galley.size() / 2.0;
    painter.galley(pos, galley, Color32::PLACEHOLDER);
}

/// The items of a `.swatches` row: 32 px, `space-x4` apart, `space-x1`
/// below the top of `area`.
fn row_items<'a>(area: Rect, names: &'a [String]) -> Vec<Item<'a>> {
    let step = size::SWATCH + space::X4;
    names
        .iter()
        .enumerate()
        .map(|(index, name)| Item {
            name,
            rect: Rect::from_min_size(
                area.min + vec2(step * index as f32, space::X1),
                vec2(size::SWATCH, size::SWATCH),
            ),
        })
        .collect()
}

/// 마스크: two shape buttons, a divider, the six swatches, in one row under
/// a label row of two titles, each over its part: 마스크 종류 at the row's
/// left over the shapes, 마스크 색상 at the first swatch's left. Each title
/// is its group's name, so that what a screen reader says is what is seen;
/// it names the group, not a shape (the two designs are not named, only
/// chosen). Returns the index pressed in each group, the shape's first, if
/// any.
fn mask_row(
    ui: &mut Ui,
    strings: &Strings,
    slot: Rect,
    (shape, colour): (MaskKind, Swatch),
) -> (Option<usize>, Option<usize>) {
    let palette = tokens::palette(ui.ctx().theme());
    let label = strings.label("controls-mask-colour");
    let rects = mask_row_rects(below_the_label_row(slot));
    // The shapes' title keeps `space-x1` clear of the divider; one too long
    // is cut there rather than run into it.
    let shapes_width = rects.divider.left() - space::X1 - slot.left();
    title(ui, slot.min, &strings.label(MASK_SHAPE_ID), shapes_width);
    let colours_left = rects.swatches[0].left();
    let colours_width = slot.right() - colours_left;
    title(ui, pos2(colours_left, slot.top()), &label, colours_width);
    // First, so that Tab reaches the shapes before the colours.
    let shape_changed = shape_group(ui, strings, rects.shapes, shape);
    let divider = palette.stroke_neutral_weak.color32();
    ui.painter().rect_filled(rects.divider, 0, divider);
    let names = SWATCH_IDS.map(|id| strings.label(id));
    let items = items_at(&rects.swatches, &names);
    let chosen = index_of(&SWATCHES, colour);
    let id = Id::unique("garim-controls-colour");
    let changed = group(
        ui,
        id,
        row_rect(&items),
        &label,
        &items,
        chosen,
        |painter, index, item, look| {
            swatch(painter, SWATCHES[index], item.rect, look, palette);
        },
    );
    (shape_changed, changed)
}

/// The shape group over `rects`, `shape` chosen: each button round, with
/// the swatch's 1 px edge whether chosen or not (decoration: the outline
/// inside identifies the button), its outline, and the `.picked` badge when
/// chosen.
/// Its name is the title painted over it, its items are ordinals. Returns
/// the index chosen in this pass, if it changed.
fn shape_group(ui: &mut Ui, strings: &Strings, rects: [Rect; 2], shape: MaskKind) -> Option<usize> {
    let palette = tokens::palette(ui.ctx().theme());
    let label = strings.label(MASK_SHAPE_ID);
    let names = MASK_SHAPE_IDS.map(|id| strings.label(id));
    let items = items_at(&rects, &names);
    let id = Id::unique("garim-controls-mask-shape");
    let chosen = index_of(&ALL_MASK_SHAPES, shape);
    let outline = palette.fg_neutral.color32();
    let edge = Stroke::new(1.0, palette.stroke_neutral_weak.color32());
    group(
        ui,
        id,
        row_rect(&items),
        &label,
        &items,
        chosen,
        |painter, index, item, look| {
            let radius = item.rect.width() / 2.0;
            if look.focus_ring {
                focus_ring(painter, item.rect, radius, palette);
            }
            let corners = CornerRadius::same(radius as u8);
            painter.rect(
                item.rect,
                corners,
                Color32::TRANSPARENT,
                edge,
                StrokeKind::Inside,
            );
            painter.extend(shape_outline(ALL_MASK_SHAPES[index], item.rect, outline));
            if look.chosen {
                badge(painter, item.rect, palette);
            }
        },
    )
}

/// One item per name, at the rect of the same index.
fn items_at<'a>(rects: &[Rect], names: &'a [String]) -> Vec<Item<'a>> {
    rects
        .iter()
        .zip(names)
        .map(|(rect, name)| Item { name, rect: *rect })
        .collect()
}

/// The rects of the 마스크 row: the two shape buttons, the divider between
/// the two groups, the six swatches.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MaskRowRects {
    shapes: [Rect; 2],
    divider: Rect,
    swatches: [Rect; 6],
}

/// The 마스크 row's rects from `area`'s left top, `space-x1` below it: the
/// two shape buttons and the six swatches at the swatches' size and step,
/// the 1 px divider `space-x3` from each group, so that the last swatch's
/// focus ring still ends inside the slot. From the tokens alone; no text
/// decides a rect.
fn mask_row_rects(area: Rect) -> MaskRowRects {
    let step = size::SWATCH + space::X4;
    let top = area.top() + space::X1;
    let square = |left: f32| Rect::from_min_size(pos2(left, top), vec2(size::SWATCH, size::SWATCH));
    let divider_left = area.left() + step + size::SWATCH + space::X3;
    let swatches_left = divider_left + DIVIDER + space::X3;
    MaskRowRects {
        shapes: std::array::from_fn(|index| square(area.left() + step * index as f32)),
        divider: Rect::from_min_size(pos2(divider_left, top), vec2(DIVIDER, size::SWATCH)),
        swatches: std::array::from_fn(|index| square(swatches_left + step * index as f32)),
    }
}

/// The outline drawn on the shape button `button` for `kind`, in `colour`
/// (the text colour, so that it reads in both themes whatever colour the
/// mask has). Coordinates in the button's 32 px box from its left top; the
/// drawing is centred one pixel below the circle's centre and its stroke
/// stays 4 px inside the circle and outside the chosen button's badge, so
/// that the badge never covers part of it.
fn shape_outline(kind: MaskKind, button: Rect, colour: Color32) -> Vec<Shape> {
    match kind {
        MaskKind::Dental => first_outline(button, colour),
        MaskKind::ThreePanel => second_outline(button, colour),
    }
}

/// The point at `(x, y)` in `button`'s box, from its left top.
fn at(button: Rect, x: f32, y: f32) -> Pos2 {
    button.min + vec2(x, y)
}

/// A straight stroke in `button`'s box from `(x0, y0)` to `(x1, y1)`.
fn line_in(button: Rect, stroke: Stroke, (x0, y0): (f32, f32), (x1, y1): (f32, f32)) -> Shape {
    Shape::line_segment([at(button, x0, y0), at(button, x1, y1)], stroke)
}

/// The first shape's outline: a rounded rectangle with two pleats and a
/// curved loop at each side.
fn first_outline(button: Rect, colour: Color32) -> Vec<Shape> {
    let stroke = Stroke::new(OUTLINE, colour);
    let body = Rect::from_min_max(at(button, 10.0, 12.0), at(button, 22.0, 22.0));
    // A curve, not a three-point chevron, which would read as `<>`.
    let ear = |edge: f32, reach: f32| {
        let points = [
            at(button, edge, 14.0),
            at(button, reach, 17.0),
            at(button, edge, 20.0),
        ];
        let curve =
            QuadraticBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, stroke);
        Shape::QuadraticBezier(curve)
    };
    vec![
        Shape::rect_stroke(body, CornerRadius::same(2), stroke, StrokeKind::Middle),
        line_in(button, stroke, (12.0, 15.5), (20.0, 15.5)),
        line_in(button, stroke, (12.0, 18.5), (20.0, 18.5)),
        ear(10.0, 5.0),
        ear(22.0, 27.0),
    ]
}

/// The second shape's outline: six points with pointed ends and two folds.
/// No cords: one from an upper corner would lie under the chosen button's
/// badge on one side only.
fn second_outline(button: Rect, colour: Color32) -> Vec<Shape> {
    let stroke = Stroke::new(OUTLINE, colour);
    let corners = [
        (7.0, 17.0),
        (11.0, 12.0),
        (21.0, 12.0),
        (25.0, 17.0),
        (21.0, 22.0),
        (11.0, 22.0),
    ];
    let outline = corners.iter().map(|&(x, y)| at(button, x, y)).collect();
    vec![
        Shape::closed_line(outline, stroke),
        line_in(button, stroke, (10.0, 15.5), (22.0, 15.5)),
        line_in(button, stroke, (10.0, 18.5), (22.0, 18.5)),
    ]
}

/// The rect round a row's items.
fn row_rect(items: &[Item<'_>]) -> Rect {
    items
        .iter()
        .fold(Rect::NOTHING, |rect, item| rect.union(item.rect))
}

/// One `.swatch`: the colour with its 1 px inner edge, the tick when chosen.
fn swatch(painter: &Painter, swatch: Swatch, rect: Rect, look: ItemLook, palette: &Palette) {
    let radius = rect.width() / 2.0;
    if look.focus_ring {
        focus_ring(painter, rect, radius, palette);
    }
    let edge = Stroke::new(1.0, palette.stroke_neutral_weak.color32());
    let corners = CornerRadius::same(radius as u8);
    let fill = swatch_colour(swatch, palette);
    painter.rect(rect, corners, fill, edge, StrokeKind::Inside);
    if look.chosen {
        tick(
            painter,
            rect.center(),
            SWATCH_TICK,
            tick_colour(swatch, palette),
        );
    }
}

/// A swatch's colour: its `mask-*` token.
fn swatch_colour(swatch: Swatch, palette: &Palette) -> Color32 {
    let token = match swatch {
        Swatch::White => palette.mask_white,
        Swatch::Beige => palette.mask_beige,
        Swatch::Pink => palette.mask_pink,
        Swatch::Blue => palette.mask_blue,
        Swatch::Sky => palette.mask_sky,
        Swatch::Black => palette.mask_black,
    };
    token.color32()
}

/// The tick's colour on `swatch`: white on 블루 and 블랙, otherwise a dark
/// that stays dark in both themes (`fg-neutral` turns light in the dark
/// theme, and the swatches do not change with it).
fn tick_colour(swatch: Swatch, palette: &Palette) -> Color32 {
    if swatch.tick_is_white() {
        palette.palette_static_white.color32()
    } else {
        palette.palette_static_black.color32()
    }
}

/// A tick of `side` centred on `centre`, as two strokes.
///
/// The shape is Garim's own: three points and a stroke of an eighth of the
/// side (2 px at the swatch's 16). It is drawn here because the reference
/// CSS uses an icon glyph (`.icon`) whose path is not in the repository.
pub(crate) fn tick(painter: &Painter, centre: Pos2, side: f32, colour: Color32) {
    let at = |x: f32, y: f32| centre + vec2((x - 0.5) * side, (y - 0.5) * side);
    let points = vec![at(0.2, 0.52), at(0.42, 0.72), at(0.8, 0.3)];
    painter.line(points, Stroke::new(side / 8.0, colour));
}

/// 이모지: the six pictures drawn bare at 32 px, then the user's own
/// picture as a seventh tile while the slot holds one or the own choice is
/// stored (with none held, an empty tile carrying the sentence that the
/// picture cannot be found), the chosen one with the `.picked` badge on its
/// top right corner; and before the group, the own picture's links
/// ([`own_links`]). Returns the choice made in this pass, if it changed,
/// and what a link asked for.
fn emoji(
    ui: &mut Ui,
    strings: &Strings,
    slot: Rect,
    choice: EmojiChoice,
    (pictures, own): (&mut EmojiPictures, &OwnRow),
) -> (Option<EmojiChoice>, Option<OwnAsk>) {
    let label = strings.label("controls-emoji");
    let stored = matches!(choice, EmojiChoice::Own(_));
    let with_own = stored || own.tile.is_some();
    let mut names: Vec<String> = EMOJI_IDS.iter().map(|id| strings.label(id)).collect();
    names.extend(with_own.then(|| strings.label(OWN_ID)));
    // The own choice is the own tile's, never a bundled tile's by default.
    let chosen = if stored {
        OWN_INDEX
    } else {
        index_of(&EMOJI, choice)
    };
    let area = label_row(ui, slot, &label, with_own || own.panel);
    // Before the group, so the links come first in the keyboard order.
    let asked = own_links(ui, strings, slot, (own, with_own));
    let id = Id::unique("garim-controls-emoji");
    let picked = emoji_group(ui, (id, area, &label), (&names, chosen), (pictures, own));
    // The own choice stored and nothing held: the picture cannot be found.
    if with_own && own.tile.is_none() {
        describe_missing(ui, item_id(id, OWN_INDEX), &strings.label(OWN_MISSING_ID));
    }
    (picked.map(emoji_choice), asked)
}

/// The emoji tiles' radio group `id` in `area`, named `label`: one tile
/// per name, `chosen` marked, the own tile drawn from `own`'s picture (or
/// empty with none held). The index chosen in this pass, if any.
fn emoji_group(
    ui: &mut Ui,
    (id, area, label): (Id, Rect, &str),
    (names, chosen): (&[String], usize),
    (pictures, own): (&mut EmojiPictures, &OwnRow),
) -> Option<usize> {
    let palette = tokens::palette(ui.ctx().theme());
    let items = row_items(area, names);
    let own_texture = pictures.own_texture(ui.ctx(), own.tile.as_ref());
    let textures = pictures.textures(ui.ctx());
    group(
        ui,
        id,
        row_rect(&items),
        label,
        &items,
        chosen,
        |painter, index, item, look| {
            let texture = textures
                .get(index)
                .map_or(own_texture.as_ref(), Option::as_ref);
            let empty = index == OWN_INDEX && texture.is_none();
            emoji_tile(painter, item.rect, (texture, empty), look, palette);
        },
    )
}

/// Gives the own tile's node `tile` the sentence `missing` as its
/// accessible description: the own choice is stored and no picture held.
fn describe_missing(ui: &Ui, tile: Id, missing: &str) {
    ui.ctx().accesskit_node_builder(tile, |node| {
        node.set_description(missing);
    });
}

/// One emoji tile in `rect`: its picture, or with `empty` the neutral fill
/// of the own tile that has no picture (a bundled picture that does not
/// decode leaves its tile bare); the ring under the badge.
fn emoji_tile(
    painter: &Painter,
    rect: Rect,
    (texture, empty): (Option<&TextureHandle>, bool),
    look: ItemLook,
    palette: &Palette,
) {
    if look.focus_ring {
        focus_ring(painter, rect, 0.0, palette);
    }
    if let Some(texture) = texture {
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let shape = egui::epaint::RectShape::filled(rect, 0, Color32::WHITE);
        painter.add(shape.with_texture(texture.id(), uv));
    } else if empty {
        painter.rect_filled(rect, 0, palette.bg_neutral_weak_alpha.color32());
    }
    if look.chosen {
        badge(painter, rect, palette);
    }
}

/// The choice of the emoji tile at `index`: a bundled emoji, or past them
/// the own picture, stored under its fixed name.
fn emoji_choice(index: usize) -> EmojiChoice {
    EMOJI
        .get(index)
        .copied()
        .unwrap_or(EmojiChoice::Own(OwnPick::STORED))
}

/// The id of the link that adds or changes the own picture, so the caller
/// can give it the keyboard focus after 지우기.
pub(crate) fn own_add_link() -> Id {
    Id::unique("garim-controls-own-add")
}

fn own_remove_link() -> Id {
    Id::unique("garim-controls-own-remove")
}

/// The own picture's links at the right end of `slot`'s label row, each a
/// node and painted at once, 지우기 first, from the state as the pass
/// began: 지우기 while `removable` (a picture held or the own choice
/// stored); with a file panel, one link of one id that reads "add my
/// picture" alone and "change" beside 지우기, so the long text never shares
/// the row. Returns what the link activated in this pass asked for.
fn own_links(
    ui: &mut Ui,
    strings: &Strings,
    slot: Rect,
    (own, removable): (&OwnRow, bool),
) -> Option<OwnAsk> {
    let remove = removable.then_some((OWN_REMOVE_ID, OWN_REMOVE_NAME_ID));
    let add = own.panel.then_some(if removable {
        (OWN_CHANGE_ID, OWN_CHANGE_NAME_ID)
    } else {
        (OWN_ADD_ID, OWN_ADD_ID)
    });
    let links = [remove, add]
        .map(|link| link.map(|(text, name)| (strings.label(text), strings.label(name))));
    let texts = [0, 1].map(|at| links[at].as_ref().map(|(text, _)| text.as_str()));
    let rects = own_link_rects(ui.painter(), slot, texts);
    let each = [
        (own_remove_link(), OwnAsk::Remove),
        (own_add_link(), OwnAsk::Pick),
    ];
    let mut asked = None;
    for (at, (id, ask)) in each.into_iter().enumerate() {
        let (Some((text, name)), Some(rect)) = (&links[at], rects[at]) else {
            continue;
        };
        let (response, activated) = link_node(ui, id, rect, name);
        // The ring follows the focus: the window gives these links focus
        // only after keyboard use.
        paint_link(ui, rect, (text, false), Some(&response), true);
        if activated {
            asked = asked.or(Some(ask));
        }
    }
    asked
}

/// The rects of 지우기 and the add/change link, for the `texts` shown, at
/// the right end of `slot`'s label row. The add link alone takes the row's
/// right half, as 이미지 바꾸기 does. With 지우기 each is as wide as its
/// text in `t4-medium`, the add/change link at the right end and 지우기 the
/// row's gap before it; 지우기 takes at most half of the right half, and
/// the other link what is left, so a text that does not fit is cut (its
/// full name is on its node) and neither link is ever empty.
fn own_link_rects(painter: &Painter, slot: Rect, texts: [Option<&str>; 2]) -> [Option<Rect>; 2] {
    let half = link_rect(slot);
    let [Some(remove), add] = texts else {
        return [None, texts[1].map(|_| half)];
    };
    let width = |text: &str, room: f32| {
        let galley = one_row(
            painter,
            text,
            &tokens::T4_MEDIUM,
            Color32::PLACEHOLDER,
            f32::INFINITY,
        );
        galley.size().x.ceil().min(room.max(0.0))
    };
    let at_right = |right: f32, width: f32| {
        Rect::from_min_max(pos2(right - width, half.top()), pos2(right, half.bottom()))
    };
    let remove_room = if add.is_some() {
        (half.width() - space::X2) / 2.0
    } else {
        half.width()
    };
    let remove_width = width(remove, remove_room);
    let add_rect = add.map(|text| {
        let room = half.width() - remove_width - space::X2;
        at_right(half.right(), width(text, room))
    });
    let end = add_rect.map_or(half.right(), |rect| rect.left() - space::X2);
    [Some(at_right(end, remove_width)), add_rect]
}

/// `.picked`: 14 px, overhanging the tile's top right corner by 3 px, with
/// a 2 px white edge and a white 9 px tick. Also the picker's mark of the
/// chosen picture.
pub(crate) fn badge(painter: &Painter, tile: Rect, palette: &Palette) {
    let radius = BADGE / 2.0;
    let centre = pos2(
        tile.right() + BADGE_OVERHANG - radius,
        tile.top() - BADGE_OVERHANG + radius,
    );
    let white = palette.palette_static_white.color32();
    painter.circle_filled(centre, radius + BADGE_EDGE, white);
    painter.circle_filled(centre, radius, palette.bg_brand_solid.color32());
    tick(
        painter,
        centre,
        BADGE_TICK,
        palette.fg_on_brand_solid.color32(),
    );
}

#[cfg(test)]
mod tests;
