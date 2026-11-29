// SPDX-License-Identifier: GPL-3.0-or-later
//! Cover regions and the per-frame cover plan the policy hands to the
//! renderer.

use std::fmt;

use crate::frame::FrameStamp;
use crate::geometry::PixelRect;
use crate::signal::PolicyOutput;
use crate::track::FaceLandmarks;

/// The user setting for how far the cover reaches beyond the face box
/// (가리는 범위). The fractions each step stands for are chosen by track A1.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CoverMargin {
    /// Close to the face box.
    Snug,
    /// Wider than the face box; the default.
    #[default]
    Generous,
    /// Wider still.
    VeryGenerous,
}

/// One area to cover, in the stamped frame's pixel space, with the landmarks
/// of a detected face when there are any.
#[derive(Clone, Copy)]
pub struct CoverRegion {
    rect: PixelRect,
    landmarks: Option<FaceLandmarks>,
}

impl CoverRegion {
    /// A region covering `rect`. Returns `None` for an empty rectangle, which
    /// would cover nothing.
    pub fn new(rect: PixelRect, landmarks: Option<FaceLandmarks>) -> Option<CoverRegion> {
        (!rect.is_empty()).then_some(CoverRegion { rect, landmarks })
    }

    /// Area to cover.
    pub fn rect(&self) -> PixelRect {
        self.rect
    }

    /// Landmarks of the face, if it was detected rather than predicted.
    pub fn landmarks(&self) -> Option<FaceLandmarks> {
        self.landmarks
    }
}

/// Prints the rectangle and only whether landmarks are present. A box is a
/// position, not a landmark, so it may be logged; landmark coordinates may
/// not.
impl fmt::Debug for CoverRegion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoverRegion")
            .field("rect", &self.rect)
            .field("has_landmarks", &self.landmarks.is_some())
            .finish()
    }
}

/// The policy's decision for one frame and the regions to cover in it.
/// Reused across frames: [`CoverPlan::begin`] starts a new frame's plan
/// without giving back memory.
pub struct CoverPlan {
    policy: PolicyOutput,
    regions: Vec<CoverRegion>,
    stamp: Option<FrameStamp>,
}

impl CoverPlan {
    /// A plan that was never begun: policy `Neutral`, no regions, no stamp.
    /// Does not allocate.
    pub fn new() -> CoverPlan {
        CoverPlan::with_capacity(0)
    }

    /// As [`CoverPlan::new`], with room for `regions` regions allocated now
    /// so the per-frame path does not have to.
    pub fn with_capacity(regions: usize) -> CoverPlan {
        CoverPlan {
            policy: PolicyOutput::Neutral,
            regions: Vec::with_capacity(regions),
            stamp: None,
        }
    }

    /// Starts the plan for the frame `stamp` came from, under `policy`.
    /// Clears the regions and keeps their capacity.
    ///
    /// Regions are in the stamped frame's pixel space, so a plan computed on
    /// a downscaled inference picture is stamped from, and expressed in, the
    /// full-size frame.
    pub fn begin(&mut self, stamp: FrameStamp, policy: PolicyOutput) {
        self.regions.clear();
        self.stamp = Some(stamp);
        self.policy = policy;
    }

    /// Adds `region`, clipped to the stamped frame. Returns `false`, storing
    /// nothing, when the plan was never begun or no part of the region lies
    /// inside the frame. Never drops a region for lack of room: past the
    /// capacity it grows, which allocates.
    pub fn push(&mut self, region: CoverRegion) -> bool {
        let Some(stamp) = self.stamp else {
            return false;
        };
        let Some(rect) = region.rect.clamped_to(stamp.size()) else {
            return false;
        };
        self.regions.push(CoverRegion {
            rect,
            landmarks: region.landmarks,
        });
        true
    }

    /// The policy decision; `Neutral` until begun.
    pub fn policy(&self) -> PolicyOutput {
        self.policy
    }

    /// The regions pushed since the last `begin`.
    pub fn regions(&self) -> &[CoverRegion] {
        &self.regions
    }

    /// The frame the plan was made for; `None` until begun.
    pub fn stamp(&self) -> Option<FrameStamp> {
        self.stamp
    }
}

impl Default for CoverPlan {
    fn default() -> CoverPlan {
        CoverPlan::new()
    }
}

impl fmt::Debug for CoverPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoverPlan")
            .field("policy", &self.policy)
            .field("regions", &self.regions.len())
            .field("stamp", &self.stamp)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{CaptureGeneration, FrameBuffer, FrameSize, PixelFormat};

    fn rect(x: i32, y: i32, width: u32, height: u32) -> PixelRect {
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    fn region(r: PixelRect) -> CoverRegion {
        CoverRegion::new(r, None).unwrap()
    }

    fn stamp() -> FrameStamp {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(6, 4).unwrap()).unwrap();
        buffer.frame(CaptureGeneration::next(), 0).stamp()
    }

    #[test]
    fn cover_region_refuses_an_empty_rectangle() {
        assert!(CoverRegion::new(rect(0, 0, 0, 3), None).is_none());
        assert!(CoverRegion::new(rect(0, 0, 3, 0), None).is_none());
        assert!(CoverRegion::new(rect(0, 0, 1, 1), None).is_some());
    }

    #[test]
    fn cover_margin_defaults_to_generous() {
        assert_eq!(CoverMargin::default(), CoverMargin::Generous);
    }

    #[test]
    fn cover_plan_push_clips_regions_to_the_frame() {
        let mut plan = CoverPlan::new();
        plan.begin(stamp(), PolicyOutput::Covered);
        assert!(plan.push(region(rect(-2, -2, 4, 4))));
        assert!(plan.push(region(rect(5, 3, 10, 10))));
        assert!(!plan.push(region(rect(6, 0, 2, 2))));
        let rects: Vec<_> = plan.regions().iter().map(CoverRegion::rect).collect();
        assert_eq!(rects, [rect(0, 0, 2, 2), rect(5, 3, 1, 1)]);
    }

    #[test]
    fn cover_plan_push_before_begin_is_refused() {
        let mut plan = CoverPlan::new();
        assert!(!plan.push(region(rect(0, 0, 2, 2))));
        assert!(plan.regions().is_empty());
        assert_eq!(plan.stamp(), None);
        assert_eq!(plan.policy(), PolicyOutput::Neutral);
    }

    #[test]
    fn cover_plan_push_beyond_capacity_never_drops_a_region() {
        let mut plan = CoverPlan::with_capacity(1);
        plan.begin(stamp(), PolicyOutput::Holding);
        for x in 0..5 {
            assert!(plan.push(region(rect(x, 0, 1, 1))));
        }
        assert_eq!(plan.regions().len(), 5);
    }

    #[test]
    fn cover_plan_begin_keeps_grown_capacity() {
        let mut plan = CoverPlan::new();
        plan.begin(stamp(), PolicyOutput::Covered);
        for x in 0..6 {
            plan.push(region(rect(x, 0, 1, 1)));
        }
        let grown = plan.regions.capacity();
        plan.begin(stamp(), PolicyOutput::Covered);
        assert!(plan.regions().is_empty());
        assert_eq!(plan.regions.capacity(), grown);
    }
}
