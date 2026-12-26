// SPDX-License-Identifier: GPL-3.0-or-later
//! Cover regions and the per-frame cover plan the policy hands to the
//! renderer.

use std::fmt;

use crate::frame::{CaptureTime, FrameStamp};
use crate::geometry::PixelRect;
use crate::pose::FacePose;
use crate::signal::PolicyOutput;
use crate::track::{FaceLandmarks, TrackId};

/// The user setting for how far the cover reaches beyond the face box
/// (가리는 범위). A detected face's region is the box grown by 0.1, 0.3 or
/// 0.5 of its size on each side for `Snug`, `Generous` and `VeryGenerous`.
/// A held or remembered face's region uses at least `Generous` and is
/// doubled about its centre, which for a still face reaches 1.1, 1.1 and
/// 1.5 of the box on each side. The policy computes both
/// (`cover_region_for` and `held_region_for` in `policy.rs`).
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

/// What the user chose to cover a face with (가리는 방식): 마스크, 모자이크,
/// 이모지. There is deliberately no default and no parameter here;
/// tracks A3 and A4 decide both.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CoverStyle {
    /// A shaded mask over the face (마스크).
    Mask,
    /// A coarse mosaic over the face (모자이크).
    Mosaic,
    /// An emoji over the face (이모지).
    Emoji,
}

/// One of the two mask slots of the health-mask style (ADR-0004, the
/// amendment of 2026-12-05: at most two faces wear a mask). The policy gives
/// the slots; a landmark run is made per slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    /// The first slot (index 0 of [`crate::MaskReadiness::targets`]).
    First,
    /// The second slot (index 1).
    Second,
}

/// How a cover draws one region.
///
/// `AsStyle` is every region of a plan made by [`crate::CoverPolicy::update`]:
/// the cover draws its own style over it. The health-mask style's plans
/// ([`crate::Observed::plan`]) give every region of a `Covered` or `Holding`
/// plan `Mask` or `Blur`. A cover of the health-mask style draws a `Blur`
/// region so that every pixel of the region is written from the blur (on a
/// flat patch the blurred value can equal the camera's), and a `Mask`
/// region with the mask given for that slot, or blurred; a cover of another
/// style draws its own cover over every pixel of every region whatever its
/// choice.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegionDraw {
    /// The cover's own style.
    AsStyle,
    /// The mask placed for this slot's face.
    Mask(Slot),
    /// A blur over the region, reading the camera frame only.
    Blur,
}

/// The policy's request to send again a kept frame instead of drawing this
/// plan (the standing picture of ADR-0004's amendment of 2026-12-05).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StandRequest {
    /// The earliest capture time a kept frame may have to be sent for this
    /// request: no frame captured before it may stand.
    pub not_before: CaptureTime,
}

/// One area to cover, in the stamped frame's full-size pixel space, with the
/// track it came from and the landmarks of a detected face when there are
/// any.
///
/// The rectangle is the final area: already grown by [`CoverMargin`], and
/// while `Holding` also the held, enlarged box. It is not smoothed; a cover
/// may smooth what it draws, but what a cover draws in it is the style's: a
/// fill or blocks that contain it, a blur over it, or, under the emoji
/// style, the emoji alone (ADR-0015, amended 2026-12-11). Smoothing state
/// is keyed by [`CoverRegion::track`]; a region without a track carries no
/// smoothing state.
#[derive(Clone, Copy)]
pub struct CoverRegion {
    rect: PixelRect,
    track: Option<TrackId>,
    landmarks: Option<FaceLandmarks>,
    draw: RegionDraw,
}

impl CoverRegion {
    /// A region covering `rect`, from `track` if it came from one, drawn
    /// [`RegionDraw::AsStyle`]. Returns `None` for an empty rectangle, which
    /// would cover nothing.
    pub fn new(
        rect: PixelRect,
        track: Option<TrackId>,
        landmarks: Option<FaceLandmarks>,
    ) -> Option<CoverRegion> {
        (!rect.is_empty()).then_some(CoverRegion {
            rect,
            track,
            landmarks,
            draw: RegionDraw::AsStyle,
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

    /// How the cover draws this region; see [`RegionDraw`].
    pub fn draw(&self) -> RegionDraw {
        self.draw
    }

    /// This region drawn as `draw`. Only the policy chooses a draw.
    #[must_use]
    pub(crate) fn with_draw(self, draw: RegionDraw) -> CoverRegion {
        CoverRegion { draw, ..self }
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
            .field("draw", &self.draw)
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
    stand: Option<StandRequest>,
    /// The pose of each slot's trusted face, by slot (index 0 for
    /// [`Slot::First`]); stored only beside a `Mask` region pushed into this
    /// plan (privacy-invariants, "No recognition, no templates"). Never
    /// printed, compared or kept past `begin`.
    mask_poses: [Option<FacePose>; 2],
    /// The scene light's value for this plan's masks, set beside a mask
    /// pose; 0 otherwise. Never printed; cleared with the poses.
    mask_light: f32,
    /// `false` for a `Covered` or `Holding` plan made while the policy holds
    /// a record that does not count (ADR-0004's second amendment of
    /// 2026-12-20), detected or within its grace, or while a detection under
    /// the tracker's start bar had no reported track, in that frame or
    /// within one grace period before it (#38): such a frame is never kept
    /// for "the last covered frame held still". `true` from `begin` on;
    /// other plans are never kept for the freeze and are not marked.
    may_freeze: bool,
    /// The mask hold made this `Covered` or `Holding` plan with the landmark
    /// model's answers after the hold's first mask (ADR-0004's amendment of
    /// 2026-12-21); read through
    /// [`crate::CoverInput::masks_from_model`]. `false` from `begin` on and
    /// after `clear_mask_poses`.
    masks_from_model: bool,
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
            stand: None,
            mask_poses: [None; 2],
            mask_light: 0.0,
            may_freeze: true,
            masks_from_model: false,
        }
    }

    /// Starts the plan for the frame `stamp` came from, under `policy`.
    /// Clears the regions, keeping their capacity, the stand request, the
    /// mask poses, the mask light and the mark of the landmark model's
    /// answers, and lets the plan freeze again.
    ///
    /// Regions are in the stamped frame's pixel space, so a plan computed on
    /// a downscaled inference picture is stamped from, and expressed in, the
    /// full-size frame.
    pub(crate) fn begin(&mut self, stamp: FrameStamp, policy: PolicyOutput) {
        self.regions.clear();
        self.stamp = Some(stamp);
        self.policy = policy;
        self.stand = None;
        self.mask_poses = [None; 2];
        self.mask_light = 0.0;
        self.may_freeze = true;
        self.masks_from_model = false;
    }

    /// Marks the plan as made by the mask hold with the landmark model's
    /// answers. Only the hold marks, and only a `Covered` or `Holding` plan;
    /// until the next `begin` or `clear_mask_poses`.
    pub(crate) fn set_masks_from_model(&mut self) {
        self.masks_from_model = true;
    }

    /// Whether the mask hold made this plan with the landmark model's
    /// answers, whatever frame the caller is drawing; the check that it is
    /// this plan's frame is [`crate::CoverInput::masks_from_model`]'s.
    pub(crate) fn masks_from_model(&self) -> bool {
        self.masks_from_model
    }

    /// Marks the plan as one that is never kept for "the last covered frame
    /// held still": the policy holds a record that does not count, or a
    /// detection under the tracker's start bar had no reported track in this
    /// frame or within one grace period before it (#38). Until the next
    /// `begin`.
    pub(crate) fn set_not_for_freeze(&mut self) {
        self.may_freeze = false;
    }

    /// Whether a frame drawn from this plan may be kept for the freeze;
    /// read through [`crate::CoverInput::may_freeze`].
    pub(crate) fn may_freeze(&self) -> bool {
        self.may_freeze
    }

    /// Stores `pose` as `slot`'s mask pose. Only the policy stores one, and
    /// only beside that slot's `Mask` region it has just pushed.
    pub(crate) fn set_mask_pose(&mut self, slot: Slot, pose: FacePose) {
        *self.mask_pose_mut(slot) = Some(pose);
    }

    /// `slot`'s mask pose, whatever frame the caller is drawing; the check
    /// that it is this plan's frame is [`crate::CoverInput::mask_pose`]'s.
    pub(crate) fn mask_pose(&self, slot: Slot) -> Option<FacePose> {
        let [first, second] = self.mask_poses;
        match slot {
            Slot::First => first,
            Slot::Second => second,
        }
    }

    fn mask_pose_mut(&mut self, slot: Slot) -> &mut Option<FacePose> {
        let [first, second] = &mut self.mask_poses;
        match slot {
            Slot::First => first,
            Slot::Second => second,
        }
    }

    /// Stores the scene light's value for this plan's masks. The policy
    /// stores it beside a mask pose it has just stored; test support may
    /// set it alone.
    pub(crate) fn set_mask_light(&mut self, x: f32) {
        self.mask_light = x;
    }

    /// The mask light, whatever frame the caller is drawing; the check that
    /// it is this plan's frame is [`crate::CoverInput::mask_light`]'s.
    pub(crate) fn mask_light(&self) -> f32 {
        self.mask_light
    }

    /// Forgets the plan's mask poses, its mask light (back to 0) and its
    /// mark of the landmark model's answers, and nothing else: the policy,
    /// regions, stamp and stand request stay. The output loop calls it before a plan
    /// whose frame was drawn is shelved, and on a plan returned unused, so
    /// that a pose lives only in a plan whose frame is still to be drawn
    /// (ADR-0025, section 2); such a plan is not drawn, so clearing the
    /// mark is the safe side. Never fails, allocates nothing.
    pub fn clear_mask_poses(&mut self) {
        self.mask_poses = [None; 2];
        self.mask_light = 0.0;
        self.masks_from_model = false;
    }

    /// Asks for the standing picture on this plan. Only the policy asks, and
    /// only on a `Covered` or `Holding` plan with regions; on any other plan
    /// this does nothing, so a plan that asks to stand is always a complete
    /// live plan as well.
    pub(crate) fn request_stand(&mut self, request: StandRequest) {
        let covering = matches!(self.policy, PolicyOutput::Covered | PolicyOutput::Holding);
        if covering && !self.regions.is_empty() {
            self.stand = Some(request);
        }
    }

    /// Sets the stand request whatever the plan, for tests that need a plan
    /// the policy never makes (`test_support::fake_plan_standing`).
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn force_stand(&mut self, request: StandRequest) {
        self.stand = Some(request);
    }

    /// Adds `region`, clipped to the stamped frame. Returns `false`, storing
    /// nothing, when the plan was never begun, is a `NotCovering` plan
    /// (which never carries a region), or no part of the region lies inside
    /// the frame. Never drops a region for lack of room: past the capacity
    /// it grows, which allocates.
    pub(crate) fn push(&mut self, region: CoverRegion) -> bool {
        let Some(stamp) = self.stamp else {
            return false;
        };
        if self.policy == PolicyOutput::NotCovering {
            return false;
        }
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

    /// `Some` when the policy asks for the standing picture: a kept frame
    /// sent again instead of this plan. The plan itself is still the
    /// complete live plan for this frame (`policy()` is `Covered` or
    /// `Holding`, every region has its draw choice), so a cover that sends
    /// no kept frame draws it as it stands. `None` for every plan made by
    /// [`crate::CoverPolicy::update`].
    pub fn stand(&self) -> Option<StandRequest> {
        self.stand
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
            .field("stand", &self.stand)
            .field("may_freeze", &self.may_freeze)
            .field("masks_from_model", &self.masks_from_model)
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
    fn request_stand_on_a_plan_that_is_not_covered_or_holding_is_ignored() {
        use crate::signal::FaceLostSetting;
        let request = StandRequest {
            not_before: CaptureTime::from_duration(Duration::ZERO),
        };
        for policy in [
            PolicyOutput::FaceNotFound(FaceLostSetting::Freeze),
            PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs),
            PolicyOutput::NoPerson,
            PolicyOutput::Neutral,
        ] {
            let mut plan = CoverPlan::new();
            plan.begin(stamp(), policy);
            assert!(plan.push(region(rect(0, 0, 2, 2))));
            plan.request_stand(request);
            assert_eq!(plan.stand(), None, "{policy:?}");
        }
        // A covering plan with no region is refused by `compose`; it asks
        // for nothing either.
        let mut plan = CoverPlan::new();
        plan.begin(stamp(), PolicyOutput::Covered);
        plan.request_stand(request);
        assert_eq!(plan.stand(), None);
        for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
            plan.begin(stamp(), policy);
            assert!(plan.push(region(rect(0, 0, 2, 2))));
            plan.request_stand(request);
            assert_eq!(plan.stand(), Some(request), "{policy:?}");
        }
    }

    /// A pose whose every number is written out, so `Debug` output can be
    /// searched for it.
    fn pose() -> FacePose {
        let about_z = [[0.6, -0.8, 0.0], [0.8, 0.6, 0.0], [0.0, 0.0, 1.0]];
        FacePose::new(about_z, [12.5, 37.25, -61.75], 1.875).unwrap()
    }

    /// A covering plan with one `Mask` region per slot and a pose for each.
    fn masked_plan() -> CoverPlan {
        let mut plan = CoverPlan::new();
        plan.begin(stamp(), PolicyOutput::Covered);
        for (x, slot) in [(0, Slot::First), (3, Slot::Second)] {
            assert!(plan.push(region(rect(x, 0, 2, 2)).with_draw(RegionDraw::Mask(slot))));
            plan.set_mask_pose(slot, pose());
        }
        plan
    }

    fn has_poses(plan: &CoverPlan) -> [bool; 2] {
        [Slot::First, Slot::Second].map(|slot| plan.mask_pose(slot).is_some())
    }

    #[test]
    fn begin_clears_the_mask_poses() {
        let mut plan = masked_plan();
        assert_eq!(has_poses(&plan), [true, true]);
        plan.begin(stamp(), PolicyOutput::Covered);
        assert_eq!(has_poses(&plan), [false, false]);
    }

    #[test]
    fn clear_mask_poses_clears_only_the_poses() {
        let mut plan = masked_plan();
        let request = StandRequest {
            not_before: CaptureTime::from_duration(Duration::ZERO),
        };
        plan.request_stand(request);
        let before = (
            plan.policy(),
            plan.stamp(),
            plan.stand(),
            plan.regions().len(),
        );
        plan.clear_mask_poses();
        assert_eq!(has_poses(&plan), [false, false]);
        let after = (
            plan.policy(),
            plan.stamp(),
            plan.stand(),
            plan.regions().len(),
        );
        assert_eq!(after, before);
        let draws: Vec<_> = plan.regions().iter().map(CoverRegion::draw).collect();
        let masks = [
            RegionDraw::Mask(Slot::First),
            RegionDraw::Mask(Slot::Second),
        ];
        assert_eq!(draws, masks);
    }

    #[test]
    fn begin_and_clear_mask_poses_return_the_light_to_zero() {
        let mut plan = masked_plan();
        plan.set_mask_light(0.125);
        plan.clear_mask_poses();
        assert_eq!(plan.mask_light(), 0.0);
        plan.set_mask_light(0.125);
        plan.begin(stamp(), PolicyOutput::Covered);
        assert_eq!(plan.mask_light(), 0.0);
    }

    /// `clear_mask_poses` is called only for a plan that will not be
    /// drawn; it also clears the mark, the safe side.
    #[test]
    fn clear_mask_poses_and_begin_clear_masks_from_model() {
        let mut plan = masked_plan();
        plan.set_masks_from_model();
        assert!(plan.masks_from_model());
        plan.clear_mask_poses();
        assert!(!plan.masks_from_model(), "clear_mask_poses kept the mark");
        plan.set_masks_from_model();
        plan.begin(stamp(), PolicyOutput::Covered);
        assert!(!plan.masks_from_model(), "begin kept the mark");
        assert!(!CoverPlan::with_capacity(4).masks_from_model());
    }

    #[test]
    fn cover_plan_debug_prints_no_light() {
        let mut plan = masked_plan();
        plan.set_mask_light(0.234_567);
        let printed = format!("{plan:?} {plan:#?}");
        assert!(!printed.contains("0.234567"), "{printed}");
        assert!(!printed.contains("light"), "{printed}");
    }

    #[test]
    fn cover_plan_debug_prints_no_pose() {
        let printed = format!("{:?} {:#?}", masked_plan(), masked_plan());
        for number in ["12.5", "37.25", "61.75", "1.875", "0.6", "0.8", "FacePose"] {
            assert!(!printed.contains(number), "{number} in {printed}");
        }
    }

    #[test]
    fn a_region_pushed_into_a_not_covering_plan_is_refused() {
        let mut plan = CoverPlan::new();
        plan.begin(stamp(), PolicyOutput::NotCovering);
        assert!(!plan.push(region(rect(0, 0, 2, 2))));
        assert!(plan.regions().is_empty());
        plan.request_stand(StandRequest {
            not_before: CaptureTime::from_duration(Duration::ZERO),
        });
        assert_eq!(plan.stand(), None);
        // The same buffer begun again under another output takes regions.
        plan.begin(stamp(), PolicyOutput::NoPerson);
        assert!(plan.push(region(rect(0, 0, 2, 2))));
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
