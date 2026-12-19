// SPDX-License-Identifier: GPL-3.0-or-later
//! The health mask's part of [`super::FrameCover`]: the shape, the two
//! mask slots and the strip, and the masks of one frame from their
//! preparation to their draw (ADR-0025; the hand-off design D5, sections
//! 3 to 5).
//!
//! Invariants:
//! - A pose is read only through `CoverInput::mask_pose`, for its own
//!   frame, and never kept. The slots hold the posed vertices and the
//!   strip each sub-sample's camera-space depth and triangle, from either
//!   of which a pose could be recovered: both are zeroed on the first
//!   frame of a capture generation the cover has not drawn, and by
//!   [`MaskDrawing::forget`] whenever a mask was prepared since they were
//!   last zeroed (the strip is drawn into only after a prepare). Zeroing
//!   allocates nothing. The prepared masks and the redraw's marks live in
//!   one draw's stack frame and are gone when it returns.
//! - Masks are drawn far to near by the plan's cover-region AREA, the
//!   smaller first, the first slot first on equal areas. "Far to near" is
//!   the principle three.js draws transparent items by
//!   (`WebGLRenderLists.js`, `reversePainterSortStable`, r170), with ties
//!   by creation order; the measure, the region's area, is Garim's own,
//!   because no pose is ever compared (privacy-invariants, "No
//!   recognition, no templates").
//! - Nothing is logged here: the report goes to `compose`, and the app
//!   logs its change.

use garim_core::{
    CaptureGeneration, CoverInput, CoverRegion, FrameMut, FrameSize, RegionDraw, Slot, StageError,
};

use crate::MaskShape;
use crate::mask_draw::{MaskSlot, MaskStrip, Prepared, draw_prepared, prepare_mask};

/// The shape masks are drawn with and the buffers they are drawn in, made
/// once by `FrameCover::with_mask`. Not `Debug`, not `Clone`.
pub(super) struct MaskDrawing {
    shape: MaskShape,
    /// Index 0 for `Slot::First`.
    pub(super) slots: [MaskSlot; 2],
    pub(super) strip: MaskStrip,
    /// The capture generation of the last frame `cover` saw.
    generation: Option<CaptureGeneration>,
    /// A mask was prepared (the slots hold posed data) since they were
    /// last zeroed.
    dirty: bool,
}

impl MaskDrawing {
    /// Both slots and the strip for frames of `size`; `None` when the
    /// strip's size overflows.
    pub(super) fn new(shape: MaskShape, size: FrameSize) -> Option<MaskDrawing> {
        let slots = [MaskSlot::new(shape.draw()), MaskSlot::new(shape.draw())];
        Some(MaskDrawing {
            strip: MaskStrip::new(size)?,
            slots,
            shape,
            generation: None,
            dirty: false,
        })
    }

    /// Zeroes both slots and the strip when a mask was prepared since they
    /// were last zeroed.
    pub(super) fn forget(&mut self) {
        if self.dirty {
            for slot in &mut self.slots {
                slot.clear();
            }
            self.strip.clear();
            self.dirty = false;
        }
    }

    /// Called with every frame `cover` gets: the first frame of a
    /// generation not drawn before zeroes the slots and the strip.
    pub(super) fn begin(&mut self, generation: CaptureGeneration) {
        if self.generation != Some(generation) {
            self.forget();
            self.generation = Some(generation);
        }
    }

    /// Prepares the mask of each slot's first `Mask` region that has a
    /// pose for this frame, lit by the plan's light value for this frame
    /// (read once, kept only in the prepared masks). Writes no pixel.
    pub(super) fn prepare<'b>(
        &'b mut self,
        input: &CoverInput<'_>,
        size: FrameSize,
    ) -> (Masks<'b>, &'b mut MaskStrip) {
        let MaskDrawing {
            shape,
            slots: [first, second],
            strip,
            dirty,
            ..
        } = self;
        let light_x = input.mask_light();
        let mut prepare = |slot: Slot, buffers: &'b mut MaskSlot| {
            let (index, region) = first_region_of(input.regions(), slot)?;
            let pose = input.mask_pose(slot)?;
            *dirty = true;
            let prepared = prepare_mask(shape, &pose, size, light_x, buffers).ok()?;
            Some(Mask {
                region: index,
                area: area(region),
                prepared,
            })
        };
        let masks = [prepare(Slot::First, first), prepare(Slot::Second, second)];
        (Masks { masks }, strip)
    }
}

/// The first `Mask(slot)` region of the plan and its index.
fn first_region_of(regions: &[CoverRegion], slot: Slot) -> Option<(usize, &CoverRegion)> {
    regions
        .iter()
        .enumerate()
        .find(|(_, r)| r.draw() == RegionDraw::Mask(slot))
}

/// The area of the region's rectangle as the plan holds it, which
/// `CoverPlan::push` has already clipped to the frame: a face cut by the
/// frame's edge counts only its part inside.
fn area(region: &CoverRegion) -> u64 {
    let rect = region.rect();
    u64::from(rect.width) * u64::from(rect.height)
}

/// One prepared mask and the plan's region it is drawn for.
struct Mask<'b> {
    region: usize,
    area: u64,
    prepared: Prepared<'static, 'b>,
}

/// The masks of one frame, by slot (index 0 for `Slot::First`).
pub(super) struct Masks<'b> {
    masks: [Option<Mask<'b>>; 2],
}

impl Masks<'_> {
    /// No mask: every `Mask` region is blurred.
    pub(super) const NONE: Masks<'static> = Masks {
        masks: [None, None],
    };

    /// Whether region `index`, of `draw`, is drawn as a mask (else, if it
    /// is a `Mask` or `Blur` region, as its blur).
    pub(super) fn masks(&self, index: usize, draw: RegionDraw) -> bool {
        let RegionDraw::Mask(slot) = draw else {
            return false;
        };
        self.masks[slot_index(slot)]
            .as_ref()
            .is_some_and(|mask| mask.region == index)
    }

    /// Whether any `Mask` region of `regions` is drawn as its blur.
    pub(super) fn blurs_a_mask_region(&self, regions: &[CoverRegion]) -> bool {
        regions
            .iter()
            .enumerate()
            .any(|(i, r)| matches!(r.draw(), RegionDraw::Mask(_)) && !self.masks(i, r.draw()))
    }

    /// Draws the masks over `out` in `colour` (linear, B, G, R:
    /// `mask_colour`'s), far to near; stops at the first that covers no
    /// pixel fully, drops it (its region is blurred from now on) and
    /// returns `true`: the caller draws the frame again from its first
    /// step. `Err` as the draw returns it; `out` may then hold part of a
    /// mask and is not sent.
    pub(super) fn draw(
        &mut self,
        colour: [f32; 3],
        strip: &mut MaskStrip,
        out: &mut FrameMut<'_>,
    ) -> Result<bool, StageError> {
        for index in self.far_to_near() {
            let Some(mask) = &self.masks[index] else {
                continue;
            };
            if draw_prepared(&mask.prepared, colour, strip, out)? == 0 {
                self.masks[index] = None;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The slots' indices, the smaller region's first; the first slot
    /// first on equal areas or when either slot has no mask.
    fn far_to_near(&self) -> [usize; 2] {
        match &self.masks {
            [Some(first), Some(second)] if second.area < first.area => [1, 0],
            _ => [0, 1],
        }
    }
}

fn slot_index(slot: Slot) -> usize {
    match slot {
        Slot::First => 0,
        Slot::Second => 1,
    }
}
