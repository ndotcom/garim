// SPDX-License-Identifier: GPL-3.0-or-later
//! [`FrameCover`]: the one [`Cover`], drawing by the plan's policy.
//!
//! Every drawing routine writes whole pixels with alpha 0xFF, and every
//! byte of the plane that is not a pixel is zeroed afterwards, so the
//! cover writes every byte in every state (`Cover`'s contract). A region's
//! fill or mosaic reads only its source (the camera frame, or under the
//! background effect its composite), never `out`, so overlapping regions
//! never cover each other's output; the artwork of 마스크 is then blended
//! onto the fill already in `out`, and the emoji of 이모지 onto the picture
//! there (ADR-0015, amended 2026-12-11).

use garim_core::{
    Cover, CoverInput, CoverRegion, CoverStyle, FaceLostSetting, Frame, FrameMut, FrameSize,
    PixelFormat, PixelRect, PolicyOutput, Recovery, RegionDraw, Stage, StageError,
};

mod masks;

use crate::MaskShape;
use crate::artwork::{self, Artwork, CoverArtwork, Picture};
use crate::blur::StrongBlur;
use crate::composite::{self, Backdrop, Composite, Person};
use crate::kept::{Kept, KeptFrom};
use crate::mask_draw::mask_colour;
use crate::mosaic;
use crate::placement::Slots;
use crate::region_blur::RegionBlur;
use crate::settings::{BackgroundEffect, MaskKind, RenderSettings};
use masks::{MaskDrawing, Masks};

/// A layout or index that `CoverPlan` and the size guard rule out; this
/// frame goes neutral and the next is tried.
pub(crate) const RETRY: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Retry,
};

/// A frame of another size than the cover was built for: the caller
/// rebuilds the cover.
const RESTART: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Restart,
};

/// A frame size whose scratch sizes overflow.
pub(crate) const FATAL: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Fatal,
};

/// The whole-frame solid cover: pure black, opaque (BGRA). Fixed, whatever
/// the mask's colour (ADR-0004, amendment of 2026-12-14). It fills the
/// frame for `FaceLostSetting::WholeFrameCover`, and for the freeze when no
/// kept frame may be sent. It is not the neutral frame (mid-grey,
/// `garim_core`).
const WHOLE_FRAME_SOLID: [u8; 4] = [0x00, 0x00, 0x00, 0xFF];

/// What one draw did, for `keep`.
#[derive(Clone, Copy)]
enum Drew {
    /// A kept frame sent again at the plan's stand request.
    Stood,
    /// Drawn from this frame: `left_undrawn` when a region was left as the
    /// frame is and reported so; `refused` when a `Mask` region was left
    /// without its mask under [`FrameCover::leaves_undrawn`].
    Live { left_undrawn: bool, refused: bool },
}

impl Drew {
    /// Drawn from this frame, every region covered.
    const LIVE: Drew = Drew::Live {
        left_undrawn: false,
        refused: false,
    };
}

/// The columns `x0..x1` and rows `y0..y1` of a rectangle inside the frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Span {
    pub(crate) x0: usize,
    pub(crate) x1: usize,
    pub(crate) y0: usize,
    pub(crate) y1: usize,
}

impl Span {
    /// `rect` as indices, or `None` when any part of it lies outside `size`
    /// (which `CoverPlan::push` prevents).
    fn inside(rect: PixelRect, size: FrameSize) -> Option<Span> {
        let x0 = usize::try_from(rect.x).ok()?;
        let y0 = usize::try_from(rect.y).ok()?;
        let x1 = x0.checked_add(usize::try_from(rect.width).ok()?)?;
        let y1 = y0.checked_add(usize::try_from(rect.height).ok()?)?;
        let fits = x1 <= usize::try_from(size.width()).ok()?
            && y1 <= usize::try_from(size.height()).ok()?;
        fits.then_some(Span { x0, x1, y0, y1 })
    }

    pub(crate) fn width(self) -> usize {
        self.x1 - self.x0
    }

    pub(crate) fn height(self) -> usize {
        self.y1 - self.y0
    }
}

/// Draws the output of one frame: the camera picture with each region
/// covered (`Covered`, `Holding`), the strong blur, the whole-frame cover,
/// or the camera picture (`NoPerson`, `FaceNotFound(ShowAsIs)`).
///
/// Built for one frame size, with every scratch buffer allocated in
/// [`FrameCover::new`]; drawing allocates nothing. A frame of another size
/// is refused with `Err` (stage `Render`, `Restart`) on every frame, so the
/// output stays neutral until the caller builds a new cover, which it does
/// on every new capture generation.
///
/// [`CoverStyle::Mask`]'s 2D artwork first fills the region in the cover
/// colour, then draws its artwork over it (ADR-0015: the cover is the
/// shape, not the picture), so lagging or transparent
/// artwork shows the fill. [`CoverStyle::Emoji`] draws its emoji alone over
/// the camera picture, or under the background effect its composite
/// (ADR-0015, amended 2026-12-11): where the emoji does not reach, lags or
/// is transparent, that picture shows; a region whose emoji cannot be
/// drawn at all is blurred. The artwork is placed by the region and, when
/// its eye points are usable (`placement.rs`), the eye line, and steadied
/// per track; the fill never is. Filter state lives
/// in the cover: a rebuilt cover, or a new capture generation, starts
/// every track afresh, whose first frame is placed unfiltered.
///
/// `FaceLostSetting::WholeFrameCover` (영상을 끄기) draws the whole-frame
/// solid cover, black, over every pixel; it takes no picture and holds no
/// camera pixel (ADR-0004, amendment of 2026-12-14).
///
/// `FaceLostSetting::Freeze` (마지막 장면에서 멈추기): with
/// [`RenderSettings::keep_covered`], the cover keeps a copy of the last
/// frame it drew `Covered` in which every region was a face detected in
/// that frame, after the draw succeeded; never a `Holding`, `FaceNotFound`
/// or `NoPerson` frame, and never after an `Err`. Under the freeze it sends
/// that copy while it is of the frame's capture generation and at most
/// [`FREEZE_BOUND`](garim_core::FREEZE_BOUND) older by capture time;
/// otherwise it draws the whole-frame solid cover, black, over every pixel
/// and calls [`CoverInput::drew_solid_instead`]. Either way no pixel of the
/// current camera frame is read. A new capture generation drops the copy.
/// The copy can hold a face, or part of one, that its frame did not cover.
///
/// The health-mask style's hold ([`RenderSettings::mask_hold`] with
/// [`CoverStyle::Mask`]; ADR-0004, amendment of 2026-12-05): each region is
/// drawn by its [`RegionDraw`]: every region blur first (reading the camera
/// frame only), then the masks far to near. A `Mask` region gets the mask
/// of the shape given by [`FrameCover::with_mask`], placed by
/// [`CoverInput::mask_pose`] for this very frame; with no pose, no shape,
/// a mask the draw refuses, a second region of one slot, or a mask that
/// covers no pixel fully (the frame is then drawn again without it, at
/// most twice), the region gets its blur instead and the cover calls
/// [`CoverInput::blurred_instead_of_mask`]. A masked face's region is not
/// blurred under its mask. Under a plan with [`CoverInput::masks_from_model`]
/// (the hold made it with the landmark model's answers after its first
/// mask, for this very frame) a cover with its mask drawing draws no blur at all (ADR-0004's
/// amendment of 2026-12-21): a `Blur` region, and a `Mask` region in any
/// of the cases above, is left as the picture is, and the cover calls
/// [`CoverInput::left_undrawn`], except over the whole strong blur (흐림
/// with no matte) where no camera pixel shows. Such a frame is kept for a
/// stand only, never for the freeze, and a stand on it calls
/// [`CoverInput::stood_with_undrawn`]; a frame in which a `Mask` region
/// was left without its mask is never kept, as a frame without a matte.
/// A cover built with the switch keeps the last frame it drew
/// live from a `Covered` or `Holding` plan without a stand request, after
/// the whole draw succeeded; for a plan with a request it sends that frame
/// again instead of drawing ([`CoverInput::stood`]) when it is of this
/// capture generation, captured at or after the request's `not_before` and
/// at most [`FREEZE_BOUND`](garim_core::FREEZE_BOUND) before this frame.
/// Once it has drawn a plan with a request live, or failed a draw, it
/// draws every request live until a plan without one has been drawn and
/// kept, so the picture never returns to an older still after a live
/// frame. A stood frame reads no camera pixel. The freeze then sends the
/// kept frame only when it was drawn `Covered` with every region detected.
///
/// The background effect ([`RenderSettings::background`], ADR-0028): before
/// any cover, the camera picture is composited under the frame's person
/// matte ([`CoverInput::matte`], of the model's 256 x 144; a matte of
/// another size is refused with `Err`) over the strong blur or the picture,
/// and the regions are drawn over that composite, their blurs and mosaics
/// sampling it. That strong blur is made without the person (each tap
/// weighted by how much of its tile the matte calls background), so the
/// person's colour does not glow into the background around them. With no
/// matte 흐림 draws the regions over the whole strong blur, and 이미지 draws
/// the picture alone, with no camera pixel and no cover. Under
/// `FaceNotFound(StrongBlur)` 이미지 composites the blurred camera picture;
/// under `NoPerson` and "show as is" the composite is sent with no cover.
/// A live `Covered` or `Holding` frame drawn with no matte is never kept,
/// and no stand after it reaches back to a frame kept before it. A change
/// of the effect forgets the kept frame. The whole-frame covers, the
/// freeze and a stood frame are drawn as without the effect.
///
/// A mosaic or a blur reduces detail; it is not described as hiding a face
/// beyond that. Their strengths are stated where they are defined
/// (`MosaicSize::blocks_across`, and the `blur` and `region_blur` modules).
pub struct FrameCover {
    size: FrameSize,
    /// Bytes of one row's pixels.
    row_bytes: usize,
    rows: usize,
    settings: RenderSettings,
    blur: StrongBlur,
    artwork: CoverArtwork,
    /// The mask tinted with `settings.colour`, premultiplied BGRA.
    tinted_mask: Box<[u8]>,
    slots: Slots,
    /// The frame kept for the freeze and for standing; `None` unless the
    /// cover was built with `keep_covered` or `mask_hold`.
    kept: Option<Kept>,
    /// A plan with a stand request was drawn live, or a draw failed, since
    /// the last frame was kept: no request stands until one is kept.
    drew_live_for_a_stand: bool,
    region_blur: RegionBlur,
    /// The health mask's shape and buffers; `None` until
    /// [`FrameCover::with_mask`] gives a shape.
    masks: Option<MaskDrawing>,
    /// The settings' `mask_kind` when `masks` was given; while `masks` is
    /// `Some` and the settings name another kind, every frame is refused.
    mask_built_for: MaskKind,
    /// The background effect's buffers; `Some` when the cover was built
    /// with an effect. Taken out while covers are drawn over its composite
    /// and put back after, so a panic there leaves `None`, and every later
    /// frame with an effect is refused (the neutral frame), never drawn
    /// without it.
    background: Option<Composite>,
}

impl FrameCover {
    /// A cover for frames of `size`, drawing with `settings` and `artwork`.
    /// Allocates the strong blur's scratch planes and the tinted mask, and
    /// with a background effect two frame-sized pictures (the composite and
    /// the blurred camera, about 7.4 MB at 1280x720, 16.6 MB at 1920x1080
    /// and 66 MB at 3840x2160), made once per cover; a new frame size is a
    /// new cover. The
    /// background effect's picture fitted to another size than `size` is
    /// dropped (이미지's backdrop is then the mask colour), not refused.
    /// Fails (stage `Render`, `Fatal`) only when a scratch size for `size`
    /// overflows.
    pub fn new(
        size: FrameSize,
        settings: RenderSettings,
        mut artwork: CoverArtwork,
    ) -> Result<FrameCover, StageError> {
        let width = usize::try_from(size.width()).map_err(|_| FATAL)?;
        let rows = usize::try_from(size.height()).map_err(|_| FATAL)?;
        let row_bytes = width.checked_mul(4).ok_or(FATAL)?;
        let blur = StrongBlur::new(width, rows).ok_or(FATAL)?;
        let background = match settings.background {
            BackgroundEffect::None => None,
            BackgroundEffect::Blur | BackgroundEffect::Picture => {
                Some(Composite::new(size).ok_or(FATAL)?)
            }
        };
        let kept = if settings.keep_covered || settings.mask_hold {
            let len = row_bytes.checked_mul(rows).ok_or(FATAL)?;
            Some(Kept::new(len, settings.mask_hold))
        } else {
            None
        };
        let mut tinted_mask = vec![0; 4 * (artwork.mask.side() as usize).pow(2)].into_boxed_slice();
        artwork::tint_into(&artwork.mask, settings.colour, &mut tinted_mask);
        if artwork
            .whole_frame
            .as_ref()
            .is_some_and(|p| p.size() != size)
        {
            tracing::debug!(
                "background picture of another size dropped: the backdrop is the mask colour"
            );
            artwork.whole_frame = None;
        }
        tracing::debug!(
            width = size.width(),
            height = size.height(),
            "frame cover built"
        );
        Ok(FrameCover {
            size,
            row_bytes,
            rows,
            settings,
            blur,
            artwork,
            tinted_mask,
            slots: Slots::new(),
            kept,
            drew_live_for_a_stand: false,
            region_blur: RegionBlur::new(width, rows).ok_or(FATAL)?,
            masks: None,
            mask_built_for: settings.mask_kind,
            background,
        })
    }

    /// The shape `Mask` regions are drawn with under the health-mask
    /// style's hold; allocates both mask slots and the strip now (at
    /// 1280x720 about 1.1 MB for the dental shape, 0.14 MB a slot, and
    /// about 1.2 MB for the three-panel one, 0.20 MB a slot; 0.82 MB the
    /// strip). `None`: every `Mask` region is blurred. `Err` (stage
    /// `Render`, `Fatal`) only when the strip's size for the cover's frame
    /// size overflows. The shape is taken to be of the settings'
    /// `mask_kind` at this call (see [`FrameCover::set_settings`]); the
    /// product uses [`FrameCover::with_own_mask`], which cannot give
    /// another, and this stays for tests and benches.
    pub fn with_mask(mut self, shape: Option<MaskShape>) -> Result<FrameCover, StageError> {
        self.masks = match shape {
            Some(shape) => Some(MaskDrawing::new(shape, self.size).ok_or(FATAL)?),
            None => None,
        };
        self.mask_built_for = self.settings.mask_kind;
        Ok(self)
    }

    /// The health-mask shape this cover's own settings name
    /// ([`MaskShape::of`] of `mask_kind`): built when `mask_hold` is on and
    /// the style is [`CoverStyle::Mask`], none otherwise (every `Mask`
    /// region then blurs, as when the shape cannot be built). The product's
    /// only way to give a cover its mask, so the drawn shape cannot differ
    /// from the settings' kind. `Err` as [`FrameCover::with_mask`].
    pub fn with_own_mask(self) -> Result<FrameCover, StageError> {
        let shape = if hold_switch(self.settings) {
            MaskShape::of(self.settings.mask_kind)
        } else {
            None
        };
        self.with_mask(shape)
    }

    /// Replaces the settings; the next frame drawn uses them. A new colour
    /// re-tints the mask in place, without allocating. Turning
    /// `keep_covered` off frees the kept frame unless `mask_hold` keeps it,
    /// and turning `mask_hold` off ends standing; turning either on here
    /// makes no buffer and starts no standing, so nothing new is kept for it
    /// until a new cover is built. A change of the hold's effective switch,
    /// or of the style or the colour while either side has `mask_hold`,
    /// forgets the kept frame, so no stand is ever made on a frame drawn
    /// with other settings; so does a change of the background effect,
    /// whatever the hold. An effect given to a cover built without one
    /// makes it refuse every frame (`Retry`) until a new cover is built:
    /// the effect's buffers are made only at construction, and the app
    /// rebuilds the cover on a change of effect, so this never draws the
    /// camera picture without them. In the same way, a `mask_kind` other
    /// than the one a built mask was given for makes the cover refuse every
    /// frame (`Retry`) until the kind matches again or a new cover is built,
    /// so a frame is never drawn with a shape its trust test did not read.
    /// `picture` is not compared: a change of
    /// it alone keeps the kept frame and the picture the cover was built
    /// with, so a new picture needs a new cover (the caller builds one) for
    /// no stand to be made on a frame drawn with another picture. Likewise
    /// an `emoji` of another [`crate::OwnPick`] is a change of settings the
    /// caller answers by building a new cover that holds that pick's
    /// picture: this cover keeps drawing the own picture it was built with
    /// (or, holding none, blurring the region).
    pub fn set_settings(&mut self, settings: RenderSettings) {
        if settings.colour != self.settings.colour {
            artwork::tint_into(&self.artwork.mask, settings.colour, &mut self.tinted_mask);
        }
        if !settings.keep_covered && !settings.mask_hold {
            self.kept = None;
        }
        let looks_changed = self.looks_changed(settings);
        if let Some(kept) = self.kept.as_mut() {
            kept.for_standing &= settings.mask_hold;
            if looks_changed {
                kept.from = None;
            }
        }
        if looks_changed {
            self.drew_live_for_a_stand = true;
        }
        self.settings = settings;
    }

    /// Whether `settings` change the look of a kept frame: the background
    /// effect; the hold's effective switch; or, while either side has
    /// `mask_hold`, the style or the colour (the fill and the mask's tint).
    /// `mosaic` and `emoji` draw nothing under the health-mask style, and
    /// `keep_covered` draws nothing at all. With `mask_hold` off on both
    /// sides the style and the colour do not count, so the freeze's kept
    /// frame survives a new colour.
    fn looks_changed(&self, settings: RenderSettings) -> bool {
        let old = self.settings;
        let under_hold = settings.mask_hold || old.mask_hold;
        let drawn_differently = settings.style != old.style || settings.colour != old.colour;
        hold_switch(settings) != hold_switch(old)
            || (under_hold && drawn_differently)
            || settings.background != old.background
    }

    /// Whether the hold may stand: the effective switch, and a buffer made
    /// for it when the cover was built.
    fn may_stand(&self) -> bool {
        hold_switch(self.settings) && self.kept.as_ref().is_some_and(|k| k.for_standing)
    }

    /// Whether this draw leaves its `Blur` regions, and each `Mask` region
    /// whose mask it cannot draw, as the frame is: a plan the hold made
    /// with the landmark model's answers, after its first mask, for this
    /// very frame (ADR-0004's
    /// amendment of 2026-12-21). Asked only by `draw_live`, after it has
    /// returned for a cover whose hold switch is off (the test
    /// `under_the_mask_style_with_the_hold_off_a_cover_with_its_drawing_leaves_nothing_undrawn`
    /// pins that), and only with the mask drawing; without it every region
    /// is blurred.
    fn leaves_undrawn(input: &CoverInput<'_>) -> bool {
        input.masks_from_model()
    }

    /// Draws the plan, or stands; returns what it did.
    fn draw(&mut self, input: &CoverInput<'_>, out: &mut FrameMut<'_>) -> Result<Drew, StageError> {
        let frame = input.frame();
        if self.settings.background != BackgroundEffect::None && self.background.is_none() {
            return Err(RETRY);
        }
        if self.masks.is_some() && self.settings.mask_kind != self.mask_built_for {
            return Err(RETRY);
        }
        let drawn = match input.policy() {
            // Nothing to draw over the copy would pass the camera picture
            // through; `compose` refuses this plan too (`NoRegions`).
            PolicyOutput::Covered | PolicyOutput::Holding if input.regions().is_empty() => {
                Err(RETRY)
            }
            PolicyOutput::Covered | PolicyOutput::Holding => return self.draw_covering(input, out),
            PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur) => {
                self.draw_lost_blur(input, out)
            }
            PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover) => {
                self.draw_whole_frame(out)
            }
            // Covering switched off is drawn as the scene with nobody is:
            // the camera picture with the background effect, no region.
            PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs)
            | PolicyOutput::NoPerson
            | PolicyOutput::NotCovering => self.draw_through(&frame, input, out),
            PolicyOutput::FaceNotFound(FaceLostSetting::Freeze) => self.draw_freeze(input, out),
            // `compose` never calls a cover for it.
            PolicyOutput::Neutral => Err(RETRY),
        };
        drawn.map(|()| Drew::LIVE)
    }

    /// A `Covered` or `Holding` plan with regions: the kept frame when the
    /// plan's stand request may be honoured, else the plan drawn live.
    fn draw_covering(
        &mut self,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
    ) -> Result<Drew, StageError> {
        if let Some((pixels, undrawn)) = self.stood_frame(input) {
            copy_rows(pixels, self.row_bytes, out)?;
            if undrawn {
                input.stood_with_undrawn();
            } else {
                input.stood();
            }
            return Ok(Drew::Stood);
        }
        if self.settings.background == BackgroundEffect::None {
            return self.draw_live(&input.frame(), input, out);
        }
        // Taken out so that its composite and `self`'s other buffers can be
        // used together; put back on every return, an `Err` included.
        let mut background = self.background.take().ok_or(RETRY)?;
        let drawn = self.draw_over_composite(&mut background, input, out);
        self.background = Some(background);
        drawn
    }

    /// A live `Covered` or `Holding` frame with the background effect
    /// (ADR-0028): the covers over the composite, or over the whole strong
    /// blur when 흐림 has no matte; 이미지 with no matte draws the picture
    /// alone and no cover, so the frame holds no camera pixel.
    fn draw_over_composite(
        &mut self,
        background: &mut Composite,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
    ) -> Result<Drew, StageError> {
        let frame = input.frame();
        let matte = composite::checked(input.matte())?;
        let backdrop = backdrop(self.settings, &self.artwork).ok_or(RETRY)?;
        let layers = (Person::Camera, backdrop);
        if matte.is_none() && !matches!(backdrop, Backdrop::Blur) {
            background.draw(layers, &frame, None, &mut self.blur, out)?;
            return Ok(Drew::LIVE);
        }
        let source = background.source(layers, &frame, matte, &mut self.blur)?;
        self.draw_live(&source, input, out)
    }

    /// The plan drawn live over `source`, the camera picture or its
    /// composite: every region, with the hold's masks when it is on. Under
    /// [`FrameCover::leaves_undrawn`] with the mask drawing, a region left
    /// undrawn is reported ([`CoverInput::left_undrawn`]) unless the source
    /// is the whole strong blur (흐림 with no matte), where no camera pixel
    /// shows and the frame counts as fully covered.
    fn draw_live(
        &mut self,
        source: &Frame<'_>,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
    ) -> Result<Drew, StageError> {
        if !hold_switch(self.settings) {
            self.draw_regions(source, input, out, &Masks::NONE, (false, false))?;
            return Ok(Drew::LIVE);
        }
        // The hold switch is on here: the return above took every other
        // cover.
        let leave = self.masks.is_some() && Self::leaves_undrawn(input);
        // Taken out for the draw, so that the prepared masks (borrowing its
        // slots) and `self`'s other buffers can be used together; put back
        // on every return, an `Err` included. A panic between the take and
        // the put-back leaves the cover without masks: every later `Mask`
        // region is blurred, which is safe (and the app rebuilds a cover
        // after a panic).
        let mut drawing = self.masks.take();
        let drawn = self.draw_held(drawing.as_mut(), source, input, out, leave);
        self.masks = drawing;
        let (any_left, unmasked) = drawn?;
        if !leave {
            if unmasked {
                input.blurred_instead_of_mask();
            }
            return Ok(Drew::LIVE);
        }
        let whole_blur =
            self.settings.background == BackgroundEffect::Blur && input.matte().is_none();
        let left_undrawn = any_left && !whole_blur;
        if left_undrawn {
            input.left_undrawn();
        }
        Ok(Drew::Live {
            left_undrawn,
            refused: unmasked,
        })
    }

    /// `FaceNotFound(StrongBlur)`: the whole frame strongly blurred; under
    /// 이미지 the blurred camera picture over the picture by the matte, or
    /// the picture alone with no matte (ADR-0028, item 6). Only blurred
    /// camera pixels are written.
    fn draw_lost_blur(
        &mut self,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        let frame = input.frame();
        if self.settings.background != BackgroundEffect::None {
            // Refused in every state the effect draws, this one included,
            // though 흐림 here composites nothing (ADR-0028, item 6).
            composite::checked(input.matte())?;
        }
        match backdrop(self.settings, &self.artwork) {
            None | Some(Backdrop::Blur) => self.blur.draw(&frame, out),
            Some(backdrop) => {
                let background = self.background.as_mut().ok_or(RETRY)?;
                let layers = (Person::Blurred, backdrop);
                background.draw(layers, &frame, input.matte(), &mut self.blur, out)
            }
        }
    }

    /// `NoPerson` and `FaceNotFound(ShowAsIs)`: the camera picture, or with
    /// the background effect the person over the background by the matte,
    /// or the background alone with no matte.
    fn draw_through(
        &mut self,
        frame: &Frame<'_>,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        let Some(backdrop) = backdrop(self.settings, &self.artwork) else {
            return copy_picture(frame, out);
        };
        let background = self.background.as_mut().ok_or(RETRY)?;
        let layers = (Person::Camera, backdrop);
        background.draw(layers, frame, input.matte(), &mut self.blur, out)
    }

    /// The hold's live draw: masks prepared, then the picture, the blurs
    /// and the masks; a mask that covers no pixel fully is dropped and the
    /// frame drawn again from the picture (at most twice: each pass drops
    /// one). With `leave` (and so a drawing) a `Blur` region, and a `Mask`
    /// region without its mask, is left as the picture is instead of
    /// blurred. Returns whether any region was left so, and whether a
    /// `Mask` region is without its mask (blurred, or with `leave` left).
    fn draw_held(
        &mut self,
        drawing: Option<&mut MaskDrawing>,
        source: &Frame<'_>,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
        leave: bool,
    ) -> Result<(bool, bool), StageError> {
        let Some(drawing) = drawing else {
            self.draw_regions(source, input, out, &Masks::NONE, (true, false))?;
            return Ok((false, Masks::NONE.blurs_a_mask_region(input.regions())));
        };
        // Derived from the settings at every draw, so a colour given to
        // `new`, to `set_settings`, before or after `with_mask` is the one
        // drawn; nothing is stored.
        let colour = mask_colour(self.settings.colour);
        let (mut masks, strip) = drawing.prepare(input, self.size);
        loop {
            self.draw_regions(source, input, out, &masks, (true, leave))?;
            if !masks.draw(colour, strip, out)? {
                // After the loop: a mask the redraw dropped counts too.
                let unmasked = masks.blurs_a_mask_region(input.regions());
                let blurs = input.regions().iter().any(|r| r.draw() == RegionDraw::Blur);
                return Ok((leave && (unmasked || blurs), unmasked));
            }
        }
    }

    /// `source` (the camera picture, or its composite), then every region
    /// that is not drawn as a mask: with the hold's switch (`by_choice`) a
    /// `Blur` or `Mask` region as its blur, or, with `leave` too, as
    /// `source` is (nothing drawn); else the style's own cover. Region
    /// blurs and mosaics sample `source` only (ADR-0028, item 6).
    fn draw_regions(
        &mut self,
        source: &Frame<'_>,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
        masks: &Masks<'_>,
        (by_choice, leave): (bool, bool),
    ) -> Result<(), StageError> {
        copy_picture(source, out)?;
        for (index, region) in input.regions().iter().enumerate() {
            let span = Span::inside(region.rect(), self.size).ok_or(RETRY)?;
            match (by_choice, region.draw()) {
                (true, draw) if masks.masks(index, draw) => {}
                (true, RegionDraw::Blur | RegionDraw::Mask(_)) if leave => {}
                (true, RegionDraw::Blur | RegionDraw::Mask(_)) => {
                    let rect = region.rect();
                    let longer = usize::try_from(rect.width.max(rect.height)).map_err(|_| RETRY)?;
                    self.region_blur.draw(source, out, span, longer)?;
                }
                // `AsStyle` with the switch: only a plan of `update` reaching
                // this cover around a settings change; the style's own cover.
                _ => {
                    self.draw_region(source, out, span)?;
                    self.draw_artwork(source, region, span, out)?;
                }
            }
        }
        Ok(())
    }

    /// The kept pixels a stand request of this plan may send, if any, and
    /// whether that frame had a region left undrawn.
    fn stood_frame(&self, input: &CoverInput<'_>) -> Option<(&[u8], bool)> {
        if !self.may_stand() || self.drew_live_for_a_stand {
            return None;
        }
        let request = input.stand()?;
        let frame = input.frame();
        let kept = self.kept.as_ref()?;
        kept.for_stand(frame.generation(), frame.time(), request.not_before)
    }

    /// The solid black ([`WHOLE_FRAME_SOLID`], not the mask colour) over
    /// every pixel; no camera pixel.
    fn draw_whole_frame(&self, out: &mut FrameMut<'_>) -> Result<(), StageError> {
        let span = Span::inside(full(self.size), self.size).ok_or(RETRY)?;
        fill(out, span, WHOLE_FRAME_SOLID)
    }

    /// The kept frame when it may be sent for this frame, else the solid
    /// black ([`WHOLE_FRAME_SOLID`]) over every pixel, reported to
    /// `compose`. Reads no pixel of the camera frame, only its generation
    /// and time.
    fn draw_freeze(
        &self,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        let frame = input.frame();
        let kept = self.kept.as_ref().filter(|_| self.settings.keep_covered);
        match kept.and_then(|k| k.for_freeze(frame.generation(), frame.time())) {
            Some(pixels) => copy_rows(pixels, self.row_bytes, out),
            None => {
                let span = Span::inside(full(self.size), self.size).ok_or(RETRY)?;
                fill(out, span, WHOLE_FRAME_SOLID)?;
                input.drew_solid_instead();
                Ok(())
            }
        }
    }

    /// Keeps `out`'s pixels after a draw that succeeded and did not stand;
    /// `left_undrawn` and `refused` are what the live draw did.
    /// With the hold: every live `Covered` or `Holding` frame of a plan
    /// without a request, which clears the sticky flag, except a frame in
    /// which a `Mask` region was left without its mask (`refused`): it is
    /// treated as a frame without a matte is, never kept and no stand
    /// reaching back past it, so no stand shows a face whose mask was
    /// refused. A frame with a region left undrawn is kept for the stand
    /// only, never for the freeze. Without the hold: a
    /// `Covered` frame with every region a face detected in this frame,
    /// whose plan allows the freeze, when the freeze's setting asks for it.
    fn keep(
        &mut self,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
        (left_undrawn, refused): (bool, bool),
    ) {
        let policy = input.policy();
        let live = matches!(policy, PolicyOutput::Covered | PolicyOutput::Holding);
        let without_matte =
            self.settings.background != BackgroundEffect::None && input.matte().is_none();
        if live && without_matte {
            // Never kept, and no stand reaches back past it to an older
            // kept frame (ADR-0028, item 6).
            self.drew_live_for_a_stand = true;
            return;
        }
        if live && refused {
            // The same treatment (ADR-0004's amendment of 2026-12-21).
            self.drew_live_for_a_stand = true;
            return;
        }
        let all_detected = policy == PolicyOutput::Covered
            && input.regions().iter().all(|r| r.landmarks().is_some())
            && input.may_freeze()
            && !left_undrawn;
        let hold = self.may_stand();
        let wanted = if hold {
            matches!(policy, PolicyOutput::Covered | PolicyOutput::Holding)
                && input.stand().is_none()
        } else {
            self.settings.keep_covered && all_detected
        };
        let Some(kept) = self.kept.as_mut().filter(|_| wanted) else {
            return;
        };
        let frame = input.frame();
        let from = KeptFrom {
            generation: frame.generation(),
            time: frame.time(),
            all_detected,
            undrawn: left_undrawn,
        };
        kept.write(out, self.row_bytes, from);
        if hold && kept.from.is_some() {
            self.drew_live_for_a_stand = false;
        }
    }

    fn draw_region(
        &self,
        frame: &Frame<'_>,
        out: &mut FrameMut<'_>,
        span: Span,
    ) -> Result<(), StageError> {
        let colour = self.settings.colour.pixel();
        match self.settings.style {
            CoverStyle::Mask => fill(out, span, colour),
            // The emoji alone covers (ADR-0015, amended 2026-12-11): `out`
            // keeps the picture `draw_regions` copied.
            CoverStyle::Emoji => Ok(()),
            CoverStyle::Mosaic => {
                let blocks = self.settings.mosaic.blocks_across();
                match mosaic::block_side(span, blocks) {
                    Some(side) if !touches_a_corner(span, self.size) => {
                        mosaic::draw(frame, out, span, side)
                    }
                    _ => fill(out, span, colour),
                }
            }
        }
    }

    /// Draws the artwork of 마스크 over `region`'s fill, or the emoji of
    /// 이모지 alone over the picture `draw_regions` copied from `frame`, its
    /// source (the camera picture, or its composite); nothing for the other
    /// styles. An emoji that cannot be drawn at all (a square under two
    /// pixels a side, a placement that is not finite, or one that misses
    /// the frame; none comes from the detector's regions today) leaves the
    /// region blurred instead, so a region is never left with no cover; that
    /// blur reads `frame` and, drawn in region order, can paint over an
    /// earlier region's emoji where the two overlap. The user's own picture
    /// is drawn as an emoji is; while the cover holds none
    /// ([`CoverArtwork::own`] is `None`) the region gets that same blur, so
    /// the face is never left bare. `Err` only from that blur.
    fn draw_artwork(
        &mut self,
        frame: &Frame<'_>,
        region: &CoverRegion,
        span: Span,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        let picture = match self.settings.style {
            CoverStyle::Mask => Some(Picture::new(
                self.artwork.mask.side() as usize,
                &self.tinted_mask,
            )),
            CoverStyle::Emoji => match self.settings.emoji.index() {
                Some(index) => self.artwork.emoji.get(index).map(|e| e.picture()),
                None => self.artwork.own.as_deref().map(Artwork::picture),
            },
            CoverStyle::Mosaic => return Ok(()),
        };
        let drew = picture.is_some_and(|picture| {
            let at = self.slots.place(region, frame.time());
            artwork::draw(out, picture, at)
        });
        if !drew && self.settings.style == CoverStyle::Emoji {
            let rect = region.rect();
            let longer = usize::try_from(rect.width.max(rect.height)).map_err(|_| RETRY)?;
            self.region_blur.draw(frame, out, span, longer)?;
        }
        Ok(())
    }

    /// Zeroes every byte of the plane that is not a pixel: row padding where
    /// a row has it, and any tail past the last row.
    fn zero_non_pixel_bytes(&self, out: &mut FrameMut<'_>) {
        let (bytes, stride) = out.plane_mut();
        // A stride is at least one row of a nonzero width (`FrameMut::new`).
        for (line, chunk) in bytes.chunks_mut(stride.max(1)).enumerate() {
            let start = if line < self.rows { self.row_bytes } else { 0 };
            if let Some(rest) = chunk.get_mut(start..) {
                rest.fill(0);
            }
        }
    }
}

impl Cover for FrameCover {
    /// Refuses, before writing, an input or output of another size or
    /// format than the cover was built for (`Restart`) and a `Neutral` plan
    /// (`Retry`).
    fn cover(&mut self, input: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        let frame = input.frame();
        let fits = frame.size() == self.size
            && out.size() == self.size
            && frame.format() == PixelFormat::Bgra8
            && out.format() == PixelFormat::Bgra8;
        // Before the size check: a frame of a new generation zeroes the
        // mask slots even when it is refused.
        if let Some(drawing) = self.masks.as_mut() {
            drawing.begin(frame.generation());
        }
        if !fits {
            self.drew_live_for_a_stand = true;
            return Err(RESTART);
        }
        self.slots.begin(frame.generation());
        if let Some(kept) = self.kept.as_mut()
            && kept
                .from
                .is_some_and(|from| from.generation != frame.generation())
        {
            kept.from = None;
            self.drew_live_for_a_stand = false;
        }
        let drawn = self.draw(input, &mut out);
        self.slots.end();
        // A render error is a Neutral cause the policy never sees: no
        // request stands on a frame kept before it.
        let drew = drawn.inspect_err(|_| self.drew_live_for_a_stand = true)?;
        self.zero_non_pixel_bytes(&mut out);
        if let Drew::Live {
            left_undrawn,
            refused,
        } = drew
        {
            if self.may_stand() && input.stand().is_some() {
                self.drew_live_for_a_stand = true;
            }
            self.keep(input, &mut out, (left_undrawn, refused));
        }
        Ok(())
    }

    /// Zeroes the mask slots when a mask was prepared since they were last
    /// zeroed, whatever generation the cover last drew. No allocation.
    fn forget_mask_poses(&mut self) {
        if let Some(drawing) = self.masks.as_mut() {
            drawing.forget();
        }
    }
}

/// What the background effect of `settings` draws behind the person (the
/// picture, or the mask colour when the cover has none); `None`
/// under 그대로.
fn backdrop(settings: RenderSettings, artwork: &CoverArtwork) -> Option<Backdrop<'_>> {
    match settings.background {
        BackgroundEffect::None => None,
        BackgroundEffect::Blur => Some(Backdrop::Blur),
        BackgroundEffect::Picture => Some(match &artwork.whole_frame {
            Some(picture) => Backdrop::Picture(picture.bgra()),
            None => Backdrop::Solid(settings.colour.pixel()),
        }),
    }
}

/// The hold's effective switch: `mask_hold` under the health-mask style
/// only; another style draws its own cover and never stands.
fn hold_switch(settings: RenderSettings) -> bool {
    settings.mask_hold && settings.style == CoverStyle::Mask
}

fn full(size: FrameSize) -> PixelRect {
    PixelRect {
        x: 0,
        y: 0,
        width: size.width(),
        height: size.height(),
    }
}

/// Whether the region touches two perpendicular frame edges. Clipped on
/// both axes, its size no longer tells the face's scale and a mosaic would
/// come out finer than intended, so it is filled instead. No precedent
/// sizes blocks by the face; this falls back to the stronger cover
/// (`docs/roadmap.md`, section 9, A3.1).
fn touches_a_corner(span: Span, size: FrameSize) -> bool {
    let (width, height) = (size.width() as usize, size.height() as usize);
    let horizontal = span.x0 == 0 || span.x1 == width;
    let vertical = span.y0 == 0 || span.y1 == height;
    horizontal && vertical
}

/// Copies the camera picture's pixels, alpha set to 0xFF.
fn copy_picture(frame: &Frame<'_>, out: &mut FrameMut<'_>) -> Result<(), StageError> {
    for y in 0..frame.size().height() {
        let from = frame.row(y).ok_or(RETRY)?;
        let to = out.row_mut(y).ok_or(RETRY)?;
        if from.len() != to.len() {
            return Err(RETRY);
        }
        to.copy_from_slice(from);
        for px in to.as_chunks_mut::<4>().0 {
            px[3] = 0xFF;
        }
    }
    Ok(())
}

/// Copies `pixels`, tightly packed rows of `row_bytes`, over every row of
/// `out`, alpha set to 0xFF. `Retry` when `pixels` does not hold one row
/// per row of `out`.
fn copy_rows(pixels: &[u8], row_bytes: usize, out: &mut FrameMut<'_>) -> Result<(), StageError> {
    let rows = out.size().height();
    if pixels.len() != row_bytes.checked_mul(rows as usize).ok_or(RETRY)? {
        return Err(RETRY);
    }
    for (y, from) in (0..rows).zip(pixels.chunks_exact(row_bytes)) {
        let to = out.row_mut(y).ok_or(RETRY)?;
        if from.len() != to.len() {
            return Err(RETRY);
        }
        to.copy_from_slice(from);
        for px in to.as_chunks_mut::<4>().0 {
            px[3] = 0xFF;
        }
    }
    Ok(())
}

/// Writes `pixel` over every pixel of `span`.
pub(crate) fn fill(out: &mut FrameMut<'_>, span: Span, pixel: [u8; 4]) -> Result<(), StageError> {
    for y in span.y0..span.y1 {
        let row = out
            .row_mut(u32::try_from(y).map_err(|_| RETRY)?)
            .ok_or(RETRY)?;
        let pixels = row.get_mut(4 * span.x0..4 * span.x1).ok_or(RETRY)?;
        for px in pixels.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&pixel);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artwork::Artwork;
    use crate::mask_draw::MaskSlot;
    use crate::settings::{Bgr, EmojiChoice, MosaicSize};
    use garim_core::CaptureTime;
    use std::sync::Arc;

    fn settings(keep_covered: bool) -> RenderSettings {
        settings_with(keep_covered, false)
    }

    fn settings_with(keep_covered: bool, mask_hold: bool) -> RenderSettings {
        RenderSettings {
            style: CoverStyle::Mosaic,
            colour: Bgr {
                blue: 1,
                green: 2,
                red: 3,
            },
            mosaic: MosaicSize::Medium,
            emoji: EmojiChoice::default(),
            keep_covered,
            mask_hold,
            background: crate::BackgroundEffect::None,
            picture: None,
            mask_kind: crate::MaskKind::Dental,
        }
    }

    fn cover(keep_covered: bool) -> FrameCover {
        cover_with(settings(keep_covered))
    }

    fn cover_with(settings: RenderSettings) -> FrameCover {
        let picture = Arc::new(Artwork::new(1, vec![0; 4]).unwrap());
        let artwork = CoverArtwork {
            mask: Arc::clone(&picture),
            emoji: std::array::from_fn(|_| Arc::clone(&picture)),
            own: None,
            whole_frame: None,
        };
        let size = FrameSize::new(8, 6).unwrap();
        FrameCover::new(size, settings, artwork).unwrap()
    }

    fn mask_hold() -> RenderSettings {
        RenderSettings {
            style: CoverStyle::Mask,
            ..settings_with(false, true)
        }
    }

    /// The switch alone makes the kept buffer; turning both settings off
    /// frees it, and turning the switch on again makes none.
    #[test]
    fn the_switch_alone_holds_a_buffer_until_both_settings_are_off() {
        let mut cover = cover_with(mask_hold());
        assert_eq!(cover.kept.as_ref().map(|k| k.pixels.len()), Some(8 * 6 * 4));
        cover.set_settings(RenderSettings {
            mask_hold: false,
            ..mask_hold()
        });
        assert!(cover.kept.is_none());
        cover.set_settings(mask_hold());
        assert!(cover.kept.is_none());
    }

    /// A new capture generation drops the kept frame and clears the sticky
    /// flag with it (nothing can stand until a frame of the new generation
    /// is kept, which clears the flag anyway: this pins the field).
    #[test]
    fn a_new_generation_clears_the_sticky_flag() {
        use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
        let mut cover = cover_with(mask_hold());
        let size = FrameSize::new(8, 6).unwrap();
        let camera = garim_core::FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let mut out = garim_core::FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let time = CaptureTime::from_duration(std::time::Duration::ZERO);
        let first = camera.frame(fixed_generation(1), 0, time);
        let area = PixelRect {
            x: 1,
            y: 1,
            width: 4,
            height: 4,
        };
        let live = fake_plan(
            first.stamp(),
            PolicyOutput::Covered,
            &[CoverRegion::new(area, None, None).unwrap()],
        );
        run_cover(&mut cover, first, &live, out.frame_mut()).unwrap();
        assert!(cover.kept.as_ref().unwrap().from.is_some(), "kept");
        cover.drew_live_for_a_stand = true;
        let blur = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        run_cover(
            &mut cover,
            first,
            &fake_plan(first.stamp(), blur, &[]),
            out.frame_mut(),
        )
        .unwrap();
        assert!(cover.drew_live_for_a_stand, "same generation: kept");
        let second = camera.frame(fixed_generation(2), 1, time);
        run_cover(
            &mut cover,
            second,
            &fake_plan(second.stamp(), blur, &[]),
            out.frame_mut(),
        )
        .unwrap();
        assert!(cover.kept.as_ref().unwrap().from.is_none(), "dropped");
        assert!(!cover.drew_live_for_a_stand, "new generation: cleared");
    }

    #[test]
    fn without_the_setting_no_buffer_is_held() {
        assert!(cover(false).kept.is_none());
        let kept = cover(true).kept.unwrap();
        assert_eq!((kept.pixels.len(), kept.from), (8 * 6 * 4, None));
    }

    /// A cover of 160x90 with the hold and the dental shape.
    fn dental_cover() -> FrameCover {
        cover_drawing(MaskShape::dental())
    }

    /// A cover of 160x90 with the hold and the three-panel shape.
    fn three_panel_cover() -> FrameCover {
        cover_drawing(MaskShape::three_panel())
    }

    /// A cover of 160x90 with the hold and `shape`.
    fn cover_drawing(shape: Option<MaskShape>) -> FrameCover {
        let picture = Arc::new(Artwork::new(1, vec![0; 4]).unwrap());
        let artwork = CoverArtwork {
            mask: Arc::clone(&picture),
            emoji: std::array::from_fn(|_| Arc::clone(&picture)),
            own: None,
            whole_frame: None,
        };
        FrameCover::new(dental_size(), mask_hold(), artwork)
            .unwrap()
            .with_mask(shape)
            .unwrap()
    }

    fn dental_size() -> FrameSize {
        FrameSize::new(160, 90).unwrap()
    }

    fn face_area() -> PixelRect {
        PixelRect {
            x: 50,
            y: 15,
            width: 60,
            height: 60,
        }
    }

    /// A `Covered` plan for `frame` with one `Mask(First)` region and,
    /// when `posed`, a frontal pose at 40 cm for it.
    fn masked_plan(frame: Frame<'_>, posed: bool) -> garim_core::CoverPlan {
        use garim_core::test_support::{fake_plan, region_drawn, set_mask_pose};
        use garim_core::{FacePose, Slot};
        let region = region_drawn(face_area(), None, None, RegionDraw::Mask(Slot::First)).unwrap();
        let mut plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[region]);
        if posed {
            let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            let pose = FacePose::new(identity, [0.0, 0.0, -40.0], 1.0).unwrap();
            set_mask_pose(&mut plan, Slot::First, pose);
        }
        plan
    }

    /// Whether the slots and the strip hold nothing drawn from a pose.
    fn slots_clear(cover: &FrameCover) -> bool {
        let drawing = cover.masks.as_ref().unwrap();
        drawing.slots.iter().all(MaskSlot::is_clear) && drawing.strip.is_clear()
    }

    /// Draws a masked frame of generation `generation` (it must draw a
    /// mask: the slots are then not clear).
    fn draw_a_mask(cover: &mut FrameCover, camera: &garim_core::FrameBuffer, generation: u64) {
        use garim_core::test_support::{fixed_generation, run_cover};
        let frame = camera.frame(
            fixed_generation(generation),
            0,
            CaptureTime::from_duration(std::time::Duration::ZERO),
        );
        let mut out = garim_core::FrameBuffer::new(PixelFormat::Bgra8, dental_size()).unwrap();
        run_cover(cover, frame, &masked_plan(frame, true), out.frame_mut()).unwrap();
        let drawing = cover.masks.as_ref().unwrap();
        assert!(
            !drawing.slots.iter().all(MaskSlot::is_clear),
            "no mask was prepared"
        );
        assert!(
            !drawing.strip.is_clear(),
            "no mask was drawn into the strip"
        );
    }

    /// A mask drawn in generation A; a frame of generation B with no
    /// `Mask` region (the strong blur): every slot is back to its default.
    #[test]
    fn a_new_generation_zeroes_the_mask_slots() {
        a_new_generation_zeroes_the_mask_slots_of(dental_cover());
    }

    #[test]
    fn a_new_generation_zeroes_the_three_panel_mask_slots() {
        a_new_generation_zeroes_the_mask_slots_of(three_panel_cover());
    }

    fn a_new_generation_zeroes_the_mask_slots_of(mut cover: FrameCover) {
        use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
        let camera = garim_core::FrameBuffer::new(PixelFormat::Bgra8, dental_size()).unwrap();
        draw_a_mask(&mut cover, &camera, 1);
        let time = CaptureTime::from_duration(std::time::Duration::ZERO);
        let same = camera.frame(fixed_generation(1), 1, time);
        let blur = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        let mut out = garim_core::FrameBuffer::new(PixelFormat::Bgra8, dental_size()).unwrap();
        run_cover(
            &mut cover,
            same,
            &fake_plan(same.stamp(), blur, &[]),
            out.frame_mut(),
        )
        .unwrap();
        assert!(!slots_clear(&cover), "zeroed within one generation");
        let next = camera.frame(fixed_generation(2), 2, time);
        run_cover(
            &mut cover,
            next,
            &fake_plan(next.stamp(), blur, &[]),
            out.frame_mut(),
        )
        .unwrap();
        assert!(slots_clear(&cover), "the new generation left the slots");
    }

    /// After a draw, `forget_mask_poses` leaves every slot at its default.
    #[test]
    fn forget_mask_poses_zeroes_the_mask_slots() {
        forget_mask_poses_zeroes_the_mask_slots_of(dental_cover());
    }

    #[test]
    fn forget_mask_poses_zeroes_the_three_panel_mask_slots() {
        forget_mask_poses_zeroes_the_mask_slots_of(three_panel_cover());
    }

    fn forget_mask_poses_zeroes_the_mask_slots_of(mut cover: FrameCover) {
        let camera = garim_core::FrameBuffer::new(PixelFormat::Bgra8, dental_size()).unwrap();
        draw_a_mask(&mut cover, &camera, 1);
        cover.forget_mask_poses();
        assert!(slots_clear(&cover));
    }

    /// A new generation whose frames are all planned neutral never reaches
    /// `cover`: the loop's `forget_mask_poses` zeroes the slots of the
    /// last generation drawn, and again after a later draw of the same
    /// generation.
    #[test]
    fn forget_mask_poses_zeroes_the_slots_after_a_generation_the_cover_never_drew() {
        forget_after_a_generation_the_cover_never_drew(dental_cover());
    }

    #[test]
    fn forget_mask_poses_zeroes_the_three_panel_slots_after_a_generation_the_cover_never_drew() {
        forget_after_a_generation_the_cover_never_drew(three_panel_cover());
    }

    fn forget_after_a_generation_the_cover_never_drew(mut cover: FrameCover) {
        let camera = garim_core::FrameBuffer::new(PixelFormat::Bgra8, dental_size()).unwrap();
        draw_a_mask(&mut cover, &camera, 1);
        cover.forget_mask_poses();
        assert!(slots_clear(&cover), "first forget");
        draw_a_mask(&mut cover, &camera, 1);
        cover.forget_mask_poses();
        assert!(
            slots_clear(&cover),
            "forget after a second draw of the same generation"
        );
    }

    /// The mandatory "model errors" case, from the draw's side: a strip of
    /// another size makes `draw_prepared` err after the picture and blurs
    /// are written; `compose` sends the neutral frame (`CoverFailed`) and
    /// no camera byte.
    #[test]
    fn mask_draw_sends_neutral_frame_when_model_errors_or_times_out() {
        use garim_core::test_support::fixed_generation;
        use garim_core::{Fallback, OutputLoan, PolicyConfig, compose};
        let mut camera = garim_core::FrameBuffer::new(PixelFormat::Bgra8, dental_size()).unwrap();
        camera.frame_mut().plane_mut().0.fill(0x37);
        let mut cover = dental_cover();
        let other = FrameSize::new(161, 90).unwrap();
        cover.masks.as_mut().unwrap().strip = crate::mask_draw::MaskStrip::new(other).unwrap();
        let time = CaptureTime::from_duration(std::time::Duration::ZERO);
        let frame = camera.frame(fixed_generation(1), 0, time);
        let plan = masked_plan(frame, true);
        let mut slot = garim_core::FrameBuffer::new(PixelFormat::Bgra8, dental_size()).unwrap();
        let output = compose(
            frame,
            &plan,
            &PolicyConfig::default(),
            &mut cover,
            OutputLoan::new(slot.frame_mut()),
        );
        assert_eq!(
            output.fallback(),
            Some(Fallback::CoverFailed(RETRY)),
            "the draw's error must reach compose"
        );
        assert!(output.is_neutral());
        assert!(!output.blurred_instead_of_mask());
        let (bytes, _) = output.plane();
        assert!(bytes.chunks(4).all(|px| px == [0x80, 0x80, 0x80, 0xFF]));
        // The mask drawing was put back after the error: with a strip of
        // the right size again, the next posed frame is drawn masked.
        if let Some(drawing) = cover.masks.as_mut() {
            drawing.strip = crate::mask_draw::MaskStrip::new(dental_size()).unwrap();
        }
        let next = camera.frame(fixed_generation(1), 1, time);
        let plan = masked_plan(next, true);
        let output = compose(
            next,
            &plan,
            &PolicyConfig::default(),
            &mut cover,
            OutputLoan::new(slot.frame_mut()),
        );
        assert_eq!(output.fallback(), None);
        assert!(
            !output.blurred_instead_of_mask(),
            "the cover lost its masks after the error"
        );
        assert!(!slots_clear(&cover), "no mask drawn after the error");
    }

    fn one_pixel_artwork() -> CoverArtwork {
        let picture = Arc::new(Artwork::new(1, vec![0; 4]).unwrap());
        CoverArtwork {
            mask: Arc::clone(&picture),
            emoji: std::array::from_fn(|_| Arc::clone(&picture)),
            own: None,
            whole_frame: None,
        }
    }

    /// The hold's settings with the mask shape `kind`.
    fn hold_of(kind: crate::MaskKind) -> RenderSettings {
        RenderSettings {
            mask_kind: kind,
            ..mask_hold()
        }
    }

    /// A 160x90 cover of `settings` given its mask by `with_own_mask`.
    fn own_mask_cover(settings: RenderSettings) -> FrameCover {
        FrameCover::new(dental_size(), settings, one_pixel_artwork())
            .unwrap()
            .with_own_mask()
            .unwrap()
    }

    /// A 160x90 cover of `settings` given `shape` by `with_mask`.
    fn shape_cover(settings: RenderSettings, shape: Option<MaskShape>) -> FrameCover {
        FrameCover::new(dental_size(), settings, one_pixel_artwork())
            .unwrap()
            .with_mask(shape)
            .unwrap()
    }

    /// The pixels `cover` draws for the posed one-`Mask`-region plan over a
    /// synthetic gradient.
    fn drawn_masked(cover: &mut FrameCover) -> Vec<u8> {
        use garim_core::test_support::{fixed_generation, run_cover};
        let mut camera = garim_core::FrameBuffer::new(PixelFormat::Bgra8, dental_size()).unwrap();
        for (k, byte) in camera.frame_mut().plane_mut().0.iter_mut().enumerate() {
            *byte = (k % 251) as u8;
        }
        let time = CaptureTime::from_duration(std::time::Duration::ZERO);
        let frame = camera.frame(fixed_generation(1), 0, time);
        let mut out = garim_core::FrameBuffer::new(PixelFormat::Bgra8, dental_size()).unwrap();
        run_cover(cover, frame, &masked_plan(frame, true), out.frame_mut()).unwrap();
        out.frame_mut().plane_mut().0.to_vec()
    }

    /// Two covers whose settings differ only in the kind draw different
    /// pixels for the same pose, each the pixels of its kind's shape.
    #[test]
    fn a_cover_draws_its_own_settings_kind() {
        use crate::MaskKind::{Dental, ThreePanel};
        let dental = drawn_masked(&mut own_mask_cover(hold_of(Dental)));
        let three_panel = drawn_masked(&mut own_mask_cover(hold_of(ThreePanel)));
        assert_ne!(dental, three_panel, "the kind changed nothing drawn");
        let dental_shape = MaskShape::of(Dental);
        let three_panel_shape = MaskShape::of(ThreePanel);
        assert_eq!(
            dental,
            drawn_masked(&mut shape_cover(hold_of(Dental), dental_shape))
        );
        assert_eq!(
            three_panel,
            drawn_masked(&mut shape_cover(hold_of(ThreePanel), three_panel_shape))
        );
    }

    /// Without the hold, or under another style, `with_own_mask` builds no
    /// mask: a `Mask` region is drawn as by a cover given no shape.
    #[test]
    fn with_own_mask_builds_no_mask_without_the_hold_or_under_another_style() {
        let no_hold = RenderSettings {
            mask_hold: false,
            ..mask_hold()
        };
        let other_style = RenderSettings {
            style: CoverStyle::Mosaic,
            ..mask_hold()
        };
        for settings in [no_hold, other_style] {
            let mut own = own_mask_cover(settings);
            assert!(own.masks.is_none(), "{settings:?}");
            let mut none = shape_cover(settings, None);
            assert_eq!(drawn_masked(&mut own), drawn_masked(&mut none));
        }
    }

    /// A kind changed by `set_settings` under a built mask refuses every
    /// frame with `Retry` (the caller sends the neutral frame) until the
    /// kind matches the built mask again or a new cover is built.
    #[test]
    fn a_kind_changed_by_set_settings_is_refused_until_rebuilt() {
        use crate::MaskKind::{Dental, ThreePanel};
        use garim_core::test_support::{fixed_generation, run_cover};
        let camera = garim_core::FrameBuffer::new(PixelFormat::Bgra8, dental_size()).unwrap();
        let mut out = garim_core::FrameBuffer::new(PixelFormat::Bgra8, dental_size()).unwrap();
        let time = CaptureTime::from_duration(std::time::Duration::ZERO);
        let frame = camera.frame(fixed_generation(1), 0, time);
        let plan = masked_plan(frame, true);
        let mut cover = own_mask_cover(hold_of(Dental));
        cover.set_settings(hold_of(ThreePanel));
        for _ in 0..2 {
            assert_eq!(
                run_cover(&mut cover, frame, &plan, out.frame_mut()),
                Err(RETRY)
            );
        }
        cover.set_settings(hold_of(Dental));
        assert_eq!(run_cover(&mut cover, frame, &plan, out.frame_mut()), Ok(()));
        let mut rebuilt = own_mask_cover(hold_of(ThreePanel));
        assert_eq!(
            run_cover(&mut rebuilt, frame, &plan, out.frame_mut()),
            Ok(())
        );
    }

    #[test]
    fn turning_the_setting_off_frees_the_buffer() {
        let mut cover = cover(true);
        cover.set_settings(settings(false));
        assert!(cover.kept.is_none());
        cover.set_settings(settings(true));
        assert!(cover.kept.is_none());
    }
}
