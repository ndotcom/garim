// SPDX-License-Identifier: GPL-3.0-or-later
//! [`FrameCover`]: the one [`Cover`], drawing by the plan's policy.
//!
//! Every drawing routine writes whole pixels with alpha 0xFF, and every
//! byte of the plane that is not a pixel is zeroed afterwards, so the
//! cover writes every byte in every state (`Cover`'s contract). A region's
//! fill or mosaic reads only the camera frame, never `out`, so overlapping
//! regions never cover each other's output; the artwork of 마스크 and 이모지
//! is then blended onto the fill already in `out`.

use garim_core::{
    CaptureGeneration, CaptureTime, Cover, CoverInput, CoverRegion, CoverStyle, FREEZE_BOUND,
    FaceLostSetting, Frame, FrameMut, FrameSize, PixelFormat, PixelRect, PolicyOutput, Recovery,
    Stage, StageError, WholeFrameFill,
};

use crate::artwork::{self, CoverArtwork, Picture};
use crate::blur::StrongBlur;
use crate::mosaic;
use crate::placement::Slots;
use crate::settings::RenderSettings;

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
/// [`CoverStyle::Mask`] and [`CoverStyle::Emoji`] first fill the region in
/// the cover colour, exactly as 얼굴 전체, then draw their artwork over it
/// (ADR-0015: the cover is the shape, not the picture). The artwork is
/// placed by the region and the eye line and steadied per track; the fill
/// never is, so lagging or transparent artwork shows the fill, never the
/// face. Filter state lives in the cover: a rebuilt cover, or a new
/// capture generation, starts every track afresh, whose first frame is
/// placed unfiltered.
///
/// [`WholeFrameFill::Image`] (<https://github.com/ndotcom/garim/issues/50>)
/// draws the artwork's [`crate::FittedPicture`], copied row by row with
/// alpha 0xFF, so every pixel is the picture's and none the camera's. With
/// no picture, or one fitted to another size than the cover's (dropped
/// when the cover is built), it draws the solid cover colour, which holds
/// no camera pixel either. [`WholeFrameFill::Solid`] ignores the picture.
///
/// `FaceLostSetting::Freeze` (마지막 화면에서 멈추기): with
/// [`RenderSettings::keep_covered`], the cover keeps a copy of the last
/// frame it drew `Covered` in which every region was a face detected in
/// that frame, after the draw succeeded; never a `Holding`, `FaceNotFound`
/// or `NoPerson` frame, and never after an `Err`. Under the freeze it sends
/// that copy while it is of the frame's capture generation and at most
/// [`FREEZE_BOUND`] older by capture time; otherwise it draws the solid
/// cover colour over every pixel and calls
/// [`CoverInput::drew_solid_instead`]. Either way no pixel of the current
/// camera frame is read. A new capture generation drops the copy. The copy
/// can hold a face, or part of one, that its frame did not cover.
///
/// A mosaic or a blur reduces detail; it is not described as hiding a face
/// beyond that. Their strengths are provisional
/// (<https://github.com/ndotcom/garim/issues/49>).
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
    /// The frame kept for the freeze; `None` without `keep_covered`.
    kept: Option<Kept>,
}

/// The last frame [`FrameCover`] drew `Covered` with every region a face
/// detected in that frame (only those carry landmarks), for
/// `FaceLostSetting::Freeze`. Output pixels only, never the camera's
/// alone; memory only, never logged or written anywhere but the output.
struct Kept {
    /// Tightly packed BGRA rows of the cover's size, alpha 0xFF.
    pixels: Box<[u8]>,
    /// The kept frame's capture generation and time; `None` while nothing
    /// is kept.
    from: Option<(CaptureGeneration, CaptureTime)>,
}

impl Kept {
    /// The kept pixels when they are of `generation` and at most
    /// [`FREEZE_BOUND`] older than `time`, `time` not before them.
    fn for_frame(&self, generation: CaptureGeneration, time: CaptureTime) -> Option<&[u8]> {
        let (kept_generation, kept_time) = self.from?;
        let age = time.checked_duration_since(kept_time)?;
        (kept_generation == generation && age <= FREEZE_BOUND).then_some(&self.pixels[..])
    }
}

impl FrameCover {
    /// A cover for frames of `size`, drawing with `settings` and `artwork`.
    /// Allocates the strong blur's scratch planes and the tinted mask. A
    /// whole-frame picture fitted to another size than `size` is dropped
    /// (the solid fill is drawn instead), not refused.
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
        let kept = if settings.keep_covered {
            let len = row_bytes.checked_mul(rows).ok_or(FATAL)?;
            Some(Kept {
                pixels: vec![0; len].into_boxed_slice(),
                from: None,
            })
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
            tracing::debug!("whole-frame picture of another size dropped: the solid fill is drawn");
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
        })
    }

    /// Replaces the settings; the next frame drawn uses them. A new colour
    /// re-tints the mask in place, without allocating. Turning
    /// `keep_covered` off frees the kept frame; turning it on here makes no
    /// buffer, so nothing is kept and the freeze draws the solid cover until
    /// a new cover is built.
    pub fn set_settings(&mut self, settings: RenderSettings) {
        if settings.colour != self.settings.colour {
            artwork::tint_into(&self.artwork.mask, settings.colour, &mut self.tinted_mask);
        }
        if !settings.keep_covered {
            self.kept = None;
        }
        self.settings = settings;
    }

    fn draw(&mut self, input: &CoverInput<'_>, out: &mut FrameMut<'_>) -> Result<(), StageError> {
        let frame = input.frame();
        match input.policy() {
            // Nothing to draw over the copy would pass the camera picture
            // through; `compose` refuses this plan too (`NoRegions`).
            PolicyOutput::Covered | PolicyOutput::Holding if input.regions().is_empty() => {
                Err(RETRY)
            }
            PolicyOutput::Covered | PolicyOutput::Holding => {
                copy_picture(&frame, out)?;
                for region in input.regions() {
                    let span = Span::inside(region.rect(), self.size).ok_or(RETRY)?;
                    self.draw_region(&frame, out, span)?;
                    self.draw_artwork(region, frame.time(), out);
                }
                Ok(())
            }
            PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur) => self.blur.draw(&frame, out),
            PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(choice)) => {
                self.draw_whole_frame(choice, out)
            }
            PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs) | PolicyOutput::NoPerson => {
                copy_picture(&frame, out)
            }
            PolicyOutput::FaceNotFound(FaceLostSetting::Freeze) => self.draw_freeze(input, out),
            // `compose` never calls a cover for it.
            PolicyOutput::Neutral => Err(RETRY),
        }
    }

    /// The picture when `choice` is `Image` and the cover holds one (always
    /// of the cover's size, `new` drops any other), else the solid colour.
    /// Neither holds a camera pixel.
    fn draw_whole_frame(
        &self,
        choice: WholeFrameFill,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        match (choice, &self.artwork.whole_frame) {
            (WholeFrameFill::Image, Some(picture)) => {
                copy_rows(picture.bgra(), self.row_bytes, out)
            }
            (WholeFrameFill::Image | WholeFrameFill::Solid, _) => {
                let span = Span::inside(full(self.size), self.size).ok_or(RETRY)?;
                fill(out, span, self.settings.colour.pixel())
            }
        }
    }

    /// The kept frame when it may be sent for this frame, else the solid
    /// fill over every pixel, reported to `compose`. Reads no pixel of the
    /// camera frame, only its generation and time.
    fn draw_freeze(
        &self,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
    ) -> Result<(), StageError> {
        let frame = input.frame();
        let kept = self.kept.as_ref();
        match kept.and_then(|k| k.for_frame(frame.generation(), frame.time())) {
            Some(pixels) => copy_rows(pixels, self.row_bytes, out),
            None => {
                let span = Span::inside(full(self.size), self.size).ok_or(RETRY)?;
                fill(out, span, self.settings.colour.pixel())?;
                input.drew_solid_instead();
                Ok(())
            }
        }
    }

    /// Keeps `out`'s pixels when the frame was drawn `Covered` with every
    /// region a face detected in this frame and the setting asks for it.
    /// Called only after a draw that succeeded.
    fn keep_if_all_detected(&mut self, input: &CoverInput<'_>, out: &mut FrameMut<'_>) {
        let all_detected = input.policy() == PolicyOutput::Covered
            && input.regions().iter().all(|r| r.landmarks().is_some());
        let Some(kept) = self.kept.as_mut() else {
            return;
        };
        if !(self.settings.keep_covered && all_detected) {
            return;
        }
        let frame = input.frame();
        for (y, to) in (0..self.size.height()).zip(kept.pixels.chunks_exact_mut(self.row_bytes)) {
            match out.row_mut(y) {
                Some(from) if from.len() == to.len() => to.copy_from_slice(from),
                _ => {
                    kept.from = None;
                    return;
                }
            }
        }
        kept.from = Some((frame.generation(), frame.time()));
    }

    fn draw_region(
        &self,
        frame: &Frame<'_>,
        out: &mut FrameMut<'_>,
        span: Span,
    ) -> Result<(), StageError> {
        let colour = self.settings.colour.pixel();
        match self.settings.style {
            CoverStyle::WholeFace | CoverStyle::Mask | CoverStyle::Emoji => fill(out, span, colour),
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

    /// Draws the artwork of 마스크 or 이모지 over `region`'s fill; nothing for
    /// the other styles. Cannot fail: the fill is already drawn.
    fn draw_artwork(&mut self, region: &CoverRegion, time: CaptureTime, out: &mut FrameMut<'_>) {
        let picture = match self.settings.style {
            CoverStyle::Mask => Picture::new(self.artwork.mask.side() as usize, &self.tinted_mask),
            CoverStyle::Emoji => self.artwork.emoji[self.settings.emoji.index()].picture(),
            CoverStyle::WholeFace | CoverStyle::Mosaic => return,
        };
        let at = self.slots.place(region, time);
        artwork::draw(out, picture, at);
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
        if !fits {
            return Err(RESTART);
        }
        self.slots.begin(frame.generation());
        if let Some(kept) = self.kept.as_mut()
            && kept
                .from
                .is_some_and(|(generation, _)| generation != frame.generation())
        {
            kept.from = None;
        }
        let drawn = self.draw(input, &mut out);
        self.slots.end();
        drawn?;
        self.zero_non_pixel_bytes(&mut out);
        self.keep_if_all_detected(input, &mut out);
        Ok(())
    }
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
    use crate::settings::{Bgr, EmojiChoice, MosaicSize};
    use std::sync::Arc;

    fn settings(keep_covered: bool) -> RenderSettings {
        RenderSettings {
            style: CoverStyle::WholeFace,
            colour: Bgr {
                blue: 1,
                green: 2,
                red: 3,
            },
            mosaic: MosaicSize::Medium,
            emoji: EmojiChoice::default(),
            keep_covered,
        }
    }

    fn cover(keep_covered: bool) -> FrameCover {
        let picture = Arc::new(Artwork::new(1, vec![0; 4]).unwrap());
        let artwork = CoverArtwork {
            mask: Arc::clone(&picture),
            emoji: std::array::from_fn(|_| Arc::clone(&picture)),
            whole_frame: None,
        };
        let size = FrameSize::new(8, 6).unwrap();
        FrameCover::new(size, settings(keep_covered), artwork).unwrap()
    }

    #[test]
    fn without_the_setting_no_buffer_is_held() {
        assert!(cover(false).kept.is_none());
        let kept = cover(true).kept.unwrap();
        assert_eq!((kept.pixels.len(), kept.from), (8 * 6 * 4, None));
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
