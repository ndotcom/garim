// SPDX-License-Identifier: GPL-3.0-or-later
//! Cover regions and the per-frame cover plan the policy hands to the
//! renderer.

use std::fmt;

use crate::frame::FrameStamp;
use crate::geometry::PixelRect;
use crate::signal::PolicyOutput;
use crate::track::{FaceLandmarks, TrackId};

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

/// What the user chose to cover a face with (가리는 방식): 마스크, 얼굴 전체,
/// 모자이크, 이모지. There is deliberately no default and no parameter here;
/// tracks A3 and A4 decide both.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CoverStyle {
    /// A shaded mask over the face (마스크).
    Mask,
    /// The whole face area drawn over (얼굴 전체).
    WholeFace,
    /// A coarse mosaic over the face (모자이크).
    Mosaic,
    /// An emoji over the face (이모지).
    Emoji,
}

/// One area to cover, in the stamped frame's full-size pixel space, with the
/// track it came from and the landmarks of a detected face when there are
/// any.
///
/// The rectangle is the final area: already grown by [`CoverMargin`], and
/// while `Holding` also the held, enlarged box. It is not smoothed; a cover
/// may smooth what it draws, but its opaque fill contains this rectangle on
/// every frame (ADR-0015). Smoothing state is keyed by [`CoverRegion::track`];
/// a region without a track carries no smoothing state.
#[derive(Clone, Copy)]
pub struct CoverRegion {
    rect: PixelRect,
    track: Option<TrackId>,
    landmarks: Option<FaceLandmarks>,
}

impl CoverRegion {
    /// A region covering `rect`, from `track` if it came from one. Returns
    /// `None` for an empty rectangle, which would cover nothing.
    pub fn new(
        rect: PixelRect,
        track: Option<TrackId>,
        landmarks: Option<FaceLandmarks>,
    ) -> Option<CoverRegion> {
        (!rect.is_empty()).then_some(CoverRegion {
            rect,
            track,
            landmarks,
        })
    }

    /// Area to cover.
    pub fn rect(&self) -> PixelRect {
        self.rect
    }

    /// The track the region came from, or `None` when it came from none.
    /// Valid within one capture generation only, as every [`TrackId`] is.
    pub fn track(&self) -> Option<TrackId> {
        self.track
    }

    /// Landmarks of the face, if it was detected rather than predicted.
    pub fn landmarks(&self) -> Option<FaceLandmarks> {
        self.landmarks
    }
}

/// Prints the rectangle, the track handle and only whether landmarks are
/// present. A box is a position, not a landmark, so it may be logged;
/// landmark coordinates may not.
impl fmt::Debug for CoverRegion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoverRegion")
            .field("rect", &self.rect)
            .field("track", &self.track)
            .field("has_landmarks", &self.landmarks.is_some())
            .finish()
    }
}

/// The policy's decision for one frame and the regions to cover in it.
/// Reused across frames: `begin` starts a new frame's plan without giving
/// back memory.
///
/// Only `garim-core` begins a plan or adds regions to it, so no other crate
/// can make a plan that passes camera pixels through; other crates' tests
/// use `test_support::fake_plan`. A plan made here and never begun is
/// neutral.
///
/// ```compile_fail
/// use garim_core::{CaptureGeneration, CaptureTime, CoverPlan, FrameBuffer, FrameSize, PixelFormat, PolicyOutput};
/// let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let time = CaptureTime::from_duration(std::time::Duration::ZERO);
/// let stamp = buffer.frame(CaptureGeneration::next(), 0, time).stamp();
/// let mut plan = CoverPlan::new();
/// plan.begin(stamp, PolicyOutput::NoPerson);
/// ```
///
/// ```
/// use garim_core::{CaptureGeneration, CaptureTime, CoverPlan, FrameBuffer, FrameSize, PixelFormat, PolicyOutput};
/// let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let time = CaptureTime::from_duration(std::time::Duration::ZERO);
/// let stamp = buffer.frame(CaptureGeneration::next(), 0, time).stamp();
/// let mut plan = CoverPlan::new();
/// let _ = (&mut plan, stamp, PolicyOutput::NoPerson);
/// ```
///
/// ```compile_fail
/// use garim_core::{CoverPlan, CoverRegion, PixelRect};
/// let rect = PixelRect { x: 0, y: 0, width: 2, height: 2 };
/// let region = CoverRegion::new(rect, None, None).unwrap();
/// let mut plan = CoverPlan::new();
/// plan.push(region);
/// ```
///
/// ```
/// use garim_core::{CoverPlan, CoverRegion, PixelRect};
/// let rect = PixelRect { x: 0, y: 0, width: 2, height: 2 };
/// let region = CoverRegion::new(rect, None, None).unwrap();
/// let mut plan = CoverPlan::new();
/// let _ = (&mut plan, region);
/// ```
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
    #[cfg_attr(
        not(any(test, feature = "test-support")),
        expect(
            dead_code,
            reason = "track A1's cover-policy state machine is the caller"
        )
    )]
    pub(crate) fn begin(&mut self, stamp: FrameStamp, policy: PolicyOutput) {
        self.regions.clear();
        self.stamp = Some(stamp);
        self.policy = policy;
    }

    /// Adds `region`, clipped to the stamped frame. Returns `false`, storing
    /// nothing, when the plan was never begun or no part of the region lies
    /// inside the frame. Never drops a region for lack of room: past the
    /// capacity it grows, which allocates.
    #[cfg_attr(
        not(any(test, feature = "test-support")),
        expect(
            dead_code,
            reason = "track A1's cover-policy state machine is the caller"
        )
    )]
    pub(crate) fn push(&mut self, region: CoverRegion) -> bool {
        let Some(stamp) = self.stamp else {
            return false;
        };
        let Some(rect) = region.rect.clamped_to(stamp.size()) else {
            return false;
        };
        self.regions.push(CoverRegion { rect, ..region });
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
    use crate::frame::{CaptureGeneration, CaptureTime, FrameBuffer, FrameSize, PixelFormat};
    use std::time::Duration;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> PixelRect {
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    fn region(r: PixelRect) -> CoverRegion {
        CoverRegion::new(r, None, None).unwrap()
    }

    fn stamp() -> FrameStamp {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(6, 4).unwrap()).unwrap();
        let time = CaptureTime::from_duration(Duration::ZERO);
        buffer.frame(CaptureGeneration::next(), 0, time).stamp()
    }

    #[test]
    fn cover_region_refuses_an_empty_rectangle() {
        assert!(CoverRegion::new(rect(0, 0, 0, 3), None, None).is_none());
        assert!(CoverRegion::new(rect(0, 0, 3, 0), None, None).is_none());
        assert!(CoverRegion::new(rect(0, 0, 1, 1), None, None).is_some());
    }

    #[test]
    fn cover_plan_push_keeps_the_track_id() {
        let mut plan = CoverPlan::new();
        plan.begin(stamp(), PolicyOutput::Covered);
        let tracked = CoverRegion::new(rect(-2, -2, 4, 4), Some(TrackId(7)), None).unwrap();
        assert!(plan.push(tracked));
        assert_eq!(plan.regions()[0].rect(), rect(0, 0, 2, 2));
        assert_eq!(plan.regions()[0].track(), Some(TrackId(7)));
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
