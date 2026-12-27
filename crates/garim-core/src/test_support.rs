// SPDX-License-Identifier: GPL-3.0-or-later
//! Fakes and checks for tests of covers and of code that calls
//! [`crate::compose`]. Built for this crate's own tests and behind the
//! `test-support` feature for others; a normal build never enables it. It
//! offers no way to make an `OutputFrame` or a `Published`.

use std::time::Duration;

use crate::cover::{CoverPlan, CoverRegion, RegionDraw, Slot, StandRequest};
use crate::error::StageError;
use crate::frame::{
    CaptureGeneration, Frame, FrameBuffer, FrameMut, FrameStamp, GENERATION_TEST_BIT, PixelFormat,
    plane_geometry,
};
use crate::geometry::PixelRect;
use crate::matte::Matte;
use crate::output::{Cover, CoverInput};
use crate::pose::FacePose;
use crate::signal::{PolicyConfig, PolicyOutput};
use crate::track::{FaceLandmarks, TrackId};

/// The byte [`FakeCover::marker`] writes. Not the neutral fill and not a
/// byte the test pictures use, so its presence proves the cover's output was
/// kept.
const MARKER: u8 = 0x5A;
/// The byte [`FakeCover::writes_elsewhere`] writes into its own buffer.
const SCRATCH: u8 = 0xC3;

#[derive(Clone, Copy)]
enum Mode {
    Marker,
    Failing(StageError),
    PartialThenFailing(StageError),
    WritesNothing,
    WritesElsewhere,
}

/// A [`Cover`] with scripted behaviour that counts its calls.
pub struct FakeCover {
    mode: Mode,
    calls: usize,
    scratch: Vec<u8>,
}

impl FakeCover {
    fn with_mode(mode: Mode) -> FakeCover {
        FakeCover {
            mode,
            calls: 0,
            scratch: vec![0; 64],
        }
    }

    /// Writes the pixel `[0x5A, 0x5A, 0x5A, 0xFF]` over every pixel and 0x5A
    /// over the stride padding, and succeeds. Not a copy of the input.
    pub fn marker() -> FakeCover {
        FakeCover::with_mode(Mode::Marker)
    }

    /// Writes nothing and returns `error`.
    pub fn failing(error: StageError) -> FakeCover {
        FakeCover::with_mode(Mode::Failing(error))
    }

    /// Writes the first half of the plane, padding included, with a copy of
    /// the input's bytes at the same offsets where the input has them (the
    /// marker byte elsewhere), then returns `error`.
    pub fn partial_then_failing(error: StageError) -> FakeCover {
        FakeCover::with_mode(Mode::PartialThenFailing(error))
    }

    /// Writes nothing and succeeds.
    pub fn writes_nothing() -> FakeCover {
        FakeCover::with_mode(Mode::WritesNothing)
    }

    /// Writes 0xC3 into its own scratch buffer, nothing into the output, and
    /// succeeds.
    pub fn writes_elsewhere() -> FakeCover {
        FakeCover::with_mode(Mode::WritesElsewhere)
    }

    /// How many times `cover` was called.
    pub fn calls(&self) -> usize {
        self.calls
    }
}

/// Writes [`MARKER`] pixels with an opaque alpha, and [`MARKER`] in padding.
fn write_marker(out: &mut FrameMut<'_>) {
    let row = plane_geometry(out.format(), out.size()).map_or(0, |(row, _)| row);
    let (bytes, stride) = out.plane_mut();
    for line in bytes.chunks_mut(stride.max(1)) {
        for (column, byte) in line.iter_mut().enumerate() {
            let alpha = column < row && column % 4 == 3;
            *byte = if alpha { 0xFF } else { MARKER };
        }
    }
}

impl Cover for FakeCover {
    fn cover(&mut self, input: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        self.calls += 1;
        match self.mode {
            Mode::Marker => {
                write_marker(&mut out);
                Ok(())
            }
            Mode::Failing(error) => Err(error),
            Mode::PartialThenFailing(error) => {
                let (from, _) = input.frame().plane();
                let (bytes, _) = out.plane_mut();
                let half = bytes.len() / 2;
                for (offset, byte) in bytes[..half].iter_mut().enumerate() {
                    *byte = from.get(offset).copied().unwrap_or(MARKER);
                }
                Err(error)
            }
            Mode::WritesNothing => Ok(()),
            Mode::WritesElsewhere => {
                self.scratch.fill(SCRATCH);
                Ok(())
            }
        }
    }
}

/// Calls `cover` directly on `out`, without [`crate::compose`]'s checks or
/// neutral pre-fill, so a test sees exactly what the cover writes. Builds no
/// output frame.
pub fn run_cover(
    cover: &mut dyn Cover,
    input: Frame<'_>,
    plan: &CoverPlan,
    out: FrameMut<'_>,
) -> Result<(), StageError> {
    cover.cover(&CoverInput::new(input, plan), out)
}

/// As [`run_cover`], offering `matte` with the frame; the cover sees it
/// through [`CoverInput::matte`], so only within [`Matte::usable_for`]'s
/// rule.
pub fn run_cover_with_matte(
    cover: &mut dyn Cover,
    input: Frame<'_>,
    plan: &CoverPlan,
    matte: Option<&Matte>,
    out: FrameMut<'_>,
) -> Result<(), StageError> {
    cover.cover(&CoverInput::with_matte(input, plan, matte), out)
}

/// As [`run_cover`], and also whether the cover called
/// [`CoverInput::drew_solid_instead`], whatever it returned.
pub fn run_cover_reporting(
    cover: &mut dyn Cover,
    input: Frame<'_>,
    plan: &CoverPlan,
    out: FrameMut<'_>,
) -> (Result<(), StageError>, bool) {
    let input = CoverInput::new(input, plan);
    let result = cover.cover(&input, out);
    (result, input.reported_solid())
}

/// Stride padding the sentinel check adds to every row.
const SENTINEL_PADDING: usize = 8;

/// Checks the [`Cover`] contract that every byte of `out`, stride padding
/// included, is written, and that every pixel's alpha byte is 0xFF. Runs
/// `cover` twice into its own buffer of `output_format` and the input's
/// size, with a stride larger than the row, pre-filled with 0x00 and then
/// 0xFF.
///
/// # Panics
///
/// When the cover errs, when a byte holds 0x00 after the first run and 0xFF
/// after the second ("left unwritten"), or when a pixel's alpha byte is not
/// 0xFF after the first run ("left alpha below 0xFF"), naming the first such
/// byte offset.
pub fn assert_cover_writes_every_byte(
    cover: &mut dyn Cover,
    input: Frame<'_>,
    plan: &CoverPlan,
    output_format: PixelFormat,
) {
    let (format, size) = (output_format, input.size());
    let row = match plane_geometry(format, size) {
        Ok((row, _)) => row,
        Err(error) => panic!("the output format has no layout for the input size: {error}"),
    };
    let stride = row + SENTINEL_PADDING;
    let mut buffer = match FrameBuffer::with_strides(format, size, stride) {
        Ok(buffer) => buffer,
        Err(error) => panic!("cannot allocate the sentinel buffer: {error}"),
    };
    let mut runs = Vec::new();
    for sentinel in [0x00, 0xFF] {
        let mut view = buffer.frame_mut();
        view.plane_mut().0.fill(sentinel);
        if let Err(error) = run_cover(cover, input, plan, view) {
            panic!("cover failed during the sentinel check: {error}");
        }
        let frame = buffer.frame(input.generation(), input.sequence(), input.time());
        runs.push(frame.plane().0.to_vec());
    }
    let unwritten = runs[0]
        .iter()
        .zip(&runs[1])
        .position(|(a, b)| *a == 0x00 && *b == 0xFF);
    if let Some(offset) = unwritten {
        panic!("cover left unwritten byte {offset}");
    }
    let transparent = runs[0].iter().enumerate().position(|(offset, byte)| {
        let column = offset % stride;
        column < row && column % 4 == 3 && *byte != 0xFF
    });
    if let Some(offset) = transparent {
        panic!("cover left alpha below 0xFF at byte {offset}");
    }
}

/// A generation with the top bit set, so it never equals one from
/// [`CaptureGeneration::next`].
pub fn fixed_generation(value: u64) -> CaptureGeneration {
    CaptureGeneration(value | GENERATION_TEST_BIT)
}

/// A plan for the frame `stamp` came from, under `policy`, holding `regions`
/// clipped to the frame as the policy's own plans are; a region wholly
/// outside the frame is left out. Any policy, pass-through included, which
/// outside `garim-core` only this function can make. Allocates.
pub fn fake_plan(stamp: FrameStamp, policy: PolicyOutput, regions: &[CoverRegion]) -> CoverPlan {
    let mut plan = CoverPlan::with_capacity(regions.len());
    plan.begin(stamp, policy);
    for region in regions {
        plan.push(*region);
    }
    plan
}

/// A region drawn as `draw`, which outside `garim-core` only this function
/// can make (the policy chooses every draw of its own plans). `None` for an
/// empty rectangle, as [`CoverRegion::new`].
pub fn region_drawn(
    rect: PixelRect,
    track: Option<TrackId>,
    landmarks: Option<FaceLandmarks>,
    draw: RegionDraw,
) -> Option<CoverRegion> {
    CoverRegion::new(rect, track, landmarks).map(|region| region.with_draw(draw))
}

/// As [`fake_plan`], with a stand request for `not_before` set on the plan
/// whatever its policy and regions: a plan the policy never makes when the
/// policy is not `Covered` or `Holding` or no region is left. Allocates.
pub fn fake_plan_standing(
    stamp: FrameStamp,
    policy: PolicyOutput,
    regions: &[CoverRegion],
    not_before: crate::frame::CaptureTime,
) -> CoverPlan {
    let mut plan = fake_plan(stamp, policy, regions);
    plan.force_stand(StandRequest { not_before });
    plan
}

/// As [`fake_plan`], marked as made by the mask hold with the landmark
/// model's answers ([`crate::CoverInput::masks_from_model`] for a frame of
/// `stamp`), whatever its policy: a plan the policy never makes when the
/// policy is not `Covered` or `Holding`. The unmarked [`fake_plan`] is the
/// plan of the model-unavailable path. Allocates.
pub fn fake_plan_from_model(
    stamp: FrameStamp,
    policy: PolicyOutput,
    regions: &[CoverRegion],
) -> CoverPlan {
    let mut plan = fake_plan(stamp, policy, regions);
    plan.set_masks_from_model();
    plan
}

/// As [`fake_plan_standing`], marked as [`fake_plan_from_model`] marks.
/// Allocates.
pub fn fake_plan_from_model_standing(
    stamp: FrameStamp,
    policy: PolicyOutput,
    regions: &[CoverRegion],
    not_before: crate::frame::CaptureTime,
) -> CoverPlan {
    let mut plan = fake_plan_standing(stamp, policy, regions, not_before);
    plan.set_masks_from_model();
    plan
}

/// Stores `pose` as `slot`'s mask pose in `plan`, whatever its regions:
/// a plan the policy never makes when `plan` has no `Mask` region of that
/// slot. Outside `garim-core` only this function stores a pose.
pub fn set_mask_pose(plan: &mut CoverPlan, slot: Slot, pose: FacePose) {
    plan.set_mask_pose(slot, pose);
}

/// Stores `x` as `plan`'s mask light, whatever its regions and poses and
/// whatever its size: a plan the policy never makes. Outside `garim-core`
/// only this function stores a light.
pub fn set_mask_light(plan: &mut CoverPlan, x: f32) {
    plan.set_mask_light(x);
}

/// Marks `plan` as one made while the policy held a record that does not
/// count, or while a detection under the tracker's start bar had no
/// reported track in that frame or within one grace period before it
/// (#38), so [`crate::CoverInput::may_freeze`] is `false` for it, whatever
/// its regions.
pub fn set_not_for_freeze(plan: &mut CoverPlan) {
    plan.set_not_for_freeze();
}

/// The mask poses `plan` holds, by slot (index 0 for [`Slot::First`]),
/// whatever frame it is drawn for; for tests that check a pose was cleared.
pub fn mask_poses(plan: &CoverPlan) -> [Option<FacePose>; 2] {
    [plan.mask_pose(Slot::First), plan.mask_pose(Slot::Second)]
}

/// A policy configuration with other limits than [`PolicyConfig::default`].
pub fn policy_config(max_plan_age: Duration, grace_period: Duration) -> PolicyConfig {
    PolicyConfig {
        max_plan_age,
        grace_period,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{CaptureTime, FrameSize};

    fn frame_buffer() -> FrameBuffer {
        FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(6, 4).unwrap()).unwrap()
    }

    fn region(x: i32, track: u32) -> CoverRegion {
        let rect = PixelRect {
            x,
            y: 1,
            width: 2,
            height: 2,
        };
        CoverRegion::new(rect, Some(TrackId(track)), None).unwrap()
    }

    /// Runs the check for a BGRA input written as BGRA.
    fn check(cover: &mut dyn Cover) {
        let buffer = frame_buffer();
        let frame = buffer.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(Duration::ZERO),
        );
        let plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[region(1, 1)]);
        assert_cover_writes_every_byte(cover, frame, &plan, PixelFormat::Bgra8);
    }

    #[test]
    #[should_panic(expected = "left unwritten")]
    fn sentinel_check_fails_a_cover_that_leaves_bytes_unwritten() {
        check(&mut FakeCover::writes_nothing());
    }

    #[test]
    fn sentinel_check_passes_a_cover_that_writes_everything() {
        check(&mut FakeCover::marker());
    }

    /// Writes 0x5A over every byte, alpha included.
    struct Translucent;

    impl Cover for Translucent {
        fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
            out.plane_mut().0.fill(MARKER);
            Ok(())
        }
    }

    #[test]
    #[should_panic(expected = "left alpha below 0xFF at byte 3")]
    fn sentinel_check_fails_a_cover_that_leaves_alpha_below_opaque() {
        check(&mut Translucent);
    }

    /// Writes the marker and says it drew the solid cover.
    struct SaysSolid;

    impl Cover for SaysSolid {
        fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError> {
            FakeCover::marker().cover(input, out)?;
            input.drew_solid_instead();
            Ok(())
        }
    }

    #[test]
    fn run_cover_reporting_returns_whether_the_cover_said_solid() {
        let buffer = frame_buffer();
        let frame = buffer.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(Duration::ZERO),
        );
        let plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[region(1, 1)]);
        let mut out = frame_buffer();
        let said = run_cover_reporting(&mut SaysSolid, frame, &plan, out.frame_mut());
        assert_eq!(said, (Ok(()), true));
        let quiet = run_cover_reporting(&mut FakeCover::marker(), frame, &plan, out.frame_mut());
        assert_eq!(quiet, (Ok(()), false));
    }

    #[test]
    fn fake_plan_builds_the_plan_it_was_given() {
        let buffer = frame_buffer();
        let time = CaptureTime::from_duration(Duration::from_millis(9));
        let stamp = buffer.frame(fixed_generation(3), 4, time).stamp();
        let policy = PolicyOutput::NoPerson;
        let plan = fake_plan(stamp, policy, &[region(1, 1), region(100, 2), region(5, 3)]);
        assert_eq!((plan.stamp(), plan.policy()), (Some(stamp), policy));
        let kept: Vec<_> = plan
            .regions()
            .iter()
            .map(|r| (r.rect().x, r.rect().width, r.track()))
            .collect();
        assert_eq!(kept, [(1, 2, Some(TrackId(1))), (5, 1, Some(TrackId(3)))]);
    }
}
