// SPDX-License-Identifier: GPL-3.0-or-later
//! Making the output frame: the plan checks and the one path to the cover.
//!
//! An [`OutputFrame`] is either the neutral frame or what a [`Cover`] wrote
//! over a freshly neutral-filled buffer. The compiler enforces this rather
//! than a convention: `OutputFrame`'s fields are private to the submodule
//! `sealed`, whose one constructor takes a `NeutralFilled` view, and a
//! `NeutralFilled` exists only after every byte was filled. So no byte of a
//! stale buffer or of the camera picture reaches an output frame unless a
//! cover wrote it there (ADR-0004: an error never falls through to the raw
//! frame).

mod sealed;

use std::fmt;

use crate::cover::{CoverPlan, CoverRegion};
use crate::error::StageError;
use crate::frame::{Frame, FrameMut};
use crate::signal::PolicyOutput;

pub use sealed::OutputFrame;

/// The oldest plan, in frames of the same capture generation, that
/// [`compose`] still applies. It is the frame-count form of the inference
/// timeout: a plan older than this falls back to the neutral frame.
/// Sequence numbers count every captured frame, dropped ones included, so
/// the age is in captured frames, not processed ones.
///
/// Provisional until phase 2 chooses it, for the lowest frame rate supported,
/// with precedent: pass-through policies may need a shorter limit, and a time
/// bound may replace the frame count
/// (<https://github.com/ndotcom/garim/issues/10>).
pub const MAX_PLAN_AGE: u64 = 15;

/// What a [`Cover`] gets: the input frame and the plan it is covered under.
/// Only [`compose`] (and test support) make one, so a cover only ever sees a
/// plan that matched its frame, except through `test_support::run_cover`.
///
/// ```compile_fail
/// use garim_core::{CaptureGeneration, CoverInput, CoverPlan, FrameBuffer, FrameSize, PixelFormat};
/// let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let plan = CoverPlan::new();
/// let input = CoverInput { frame: buffer.frame(CaptureGeneration::next(), 0), plan: &plan };
/// ```
///
/// ```
/// fn _takes(_: &garim_core::CoverInput<'_>) {}
/// ```
pub struct CoverInput<'a> {
    pub(crate) frame: Frame<'a>,
    pub(crate) plan: &'a CoverPlan,
}

impl<'a> CoverInput<'a> {
    /// The input frame.
    pub fn frame(&self) -> Frame<'a> {
        self.frame
    }

    /// The regions to cover, in the frame's pixel space.
    pub fn regions(&self) -> &'a [CoverRegion] {
        self.plan.regions()
    }

    /// The policy decision for this frame.
    pub fn policy(&self) -> PolicyOutput {
        self.plan.policy()
    }
}

impl fmt::Debug for CoverInput<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoverInput")
            .field("stamp", &self.frame.stamp())
            .field("policy", &self.plan.policy())
            .finish()
    }
}

/// Draws the output of one frame: the cover, blur, whole-frame cover or pass
/// through that the policy decided.
pub trait Cover {
    /// An implementation writes every byte of every plane of `out`, stride
    /// padding included, in every state, in `out`'s own format, and returns
    /// `Err` for a format pair it cannot convert.
    ///
    /// Privacy obligation (ADR-0004): camera pixels are copied unchanged only
    /// under `NoPerson` and `FaceNotFound(ShowAsIs)`; under
    /// `FaceNotFound(StrongBlur)` only blurred pixels are written; under
    /// `FaceNotFound(WholeFrameCover(_))` no camera pixel is written; under
    /// `Covered` and `Holding` every pixel of every region is drawn over.
    /// [`compose`] cannot check this; each implementation's tests must
    /// (track A3).
    fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError>;
}

/// Why [`compose`] sent the neutral frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fallback {
    /// The plan's policy was `Neutral`.
    NeutralPolicy,
    /// The plan was never begun.
    PlanNeverBegun,
    /// The plan was made for a frame of another format, size or capture
    /// generation.
    PlanForAnotherFrame,
    /// The plan is more than [`MAX_PLAN_AGE`] frames older than the input.
    PlanTooOld,
    /// The plan was made for a later frame than the input.
    PlanFromTheFuture,
    /// The input and output sizes differ.
    SizeMismatch,
    /// A `Covered` or `Holding` plan has no region to cover.
    NoRegions,
    /// The cover returned this error.
    CoverFailed(StageError),
}

/// Why the plan cannot be applied to `input` and `out`, if it cannot. The
/// order of the checks decides only which reason is reported; every refusal
/// sends the neutral frame.
fn refusal(input: &Frame<'_>, plan: &CoverPlan, out: &FrameMut<'_>) -> Option<Fallback> {
    let Some(stamp) = plan.stamp() else {
        return Some(Fallback::PlanNeverBegun);
    };
    if plan.policy() == PolicyOutput::Neutral {
        return Some(Fallback::NeutralPolicy);
    }
    // The format too: a capture that changed format without a new generation
    // must not match an old plan. The output format need not match.
    let same_frame = stamp.format() == input.format()
        && stamp.size() == input.size()
        && stamp.generation() == input.generation();
    if !same_frame {
        return Some(Fallback::PlanForAnotherFrame);
    }
    match input.sequence().checked_sub(stamp.sequence()) {
        None => return Some(Fallback::PlanFromTheFuture),
        Some(age) if age > MAX_PLAN_AGE => return Some(Fallback::PlanTooOld),
        Some(_) => {}
    }
    if input.size() != out.size() {
        return Some(Fallback::SizeMismatch);
    }
    let needs_regions = matches!(plan.policy(), PolicyOutput::Covered | PolicyOutput::Holding);
    if needs_regions && plan.regions().is_empty() {
        return Some(Fallback::NoRegions);
    }
    None
}

/// Makes the output frame for `input` in `out`.
///
/// Sends the neutral frame, without calling `cover`, when the plan was never
/// begun, its policy is `Neutral`, it was made for another format, size or
/// generation, it comes from a later frame or more than [`MAX_PLAN_AGE`]
/// frames earlier, the input and output sizes differ, or a `Covered` or
/// `Holding` plan has no region; [`OutputFrame::fallback`] says which.
/// Otherwise it fills all of `out` with the neutral fill, then lets `cover`
/// write over it, so bytes the cover leaves unwritten are neutral, never
/// stale. If the cover errs, all of `out` is filled again and the error is
/// recorded as [`Fallback::CoverFailed`]. It never copies the source into
/// `out`; input and output formats need not match (the cover converts or
/// errs).
///
/// Called once per input frame. The preview is derived from the returned
/// frame, never from a second call. A transport either copies from
/// [`OutputFrame::plane`] or releases its own slot only by consuming the
/// returned frame. It does not log: the output thread logs when `fallback()`
/// or `is_neutral()` changes. A panic inside the cover is not caught here.
pub fn compose<'a>(
    input: Frame<'_>,
    plan: &CoverPlan,
    cover: &mut dyn Cover,
    out: FrameMut<'a>,
) -> OutputFrame<'a> {
    if let Some(reason) = refusal(&input, plan, &out) {
        return sealed::from_filled(out.into_neutral(), PolicyOutput::Neutral, Some(reason));
    }
    let mut filled = out.into_neutral();
    let cover_input = CoverInput { frame: input, plan };
    match filled.cover_with(|out| cover.cover(&cover_input, out)) {
        Ok(()) => sealed::from_filled(filled, plan.policy(), None),
        Err(error) => {
            let reason = Some(Fallback::CoverFailed(error));
            sealed::from_filled(filled, PolicyOutput::Neutral, reason)
        }
    }
}

// No test here tries to build an `OutputFrame` outside `sealed`: the compiler
// rejects it (E0451 "field `frame` of struct `OutputFrame` is private" for a
// literal, through an alias, a turbofish or a macro alike), and
// `#![forbid(unsafe_code)]` rejects a transmute.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::cover::{CoverPlan, CoverRegion};
    use crate::error::{Recovery, Stage, StageError};
    use crate::frame::{CaptureGeneration, FrameBuffer, FrameSize, PixelFormat, plane_geometry};
    use crate::geometry::PixelRect;
    use crate::signal::{FaceLostSetting, PolicyOutput, WholeFrameFill};
    use crate::test_support::{FakeCover, fixed_generation};
    use crate::track::{FaceLandmarks, FaceTrack, LandmarkPoint, Observation, TrackId};
    use proptest::prelude::*;

    const PADDING: usize = 6;
    const FORMATS: [PixelFormat; 3] = [PixelFormat::Nv12, PixelFormat::Yuyv422, PixelFormat::Bgra8];
    const ERROR: StageError = StageError {
        stage: Stage::Render,
        recovery: Recovery::Retry,
    };
    const BGRA_NEUTRAL: [u8; 4] = [0x80, 0x80, 0x80, 0xFF];

    fn size(width: u32, height: u32) -> FrameSize {
        FrameSize::new(width, height).unwrap()
    }

    fn frame_size() -> FrameSize {
        size(6, 4)
    }

    fn generation() -> CaptureGeneration {
        fixed_generation(1)
    }

    fn rect(x: i32, y: i32, width: u32, height: u32) -> PixelRect {
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    /// A buffer whose every stride is the row plus `PADDING` bytes.
    fn padded(format: PixelFormat, size: FrameSize) -> FrameBuffer {
        let stride = |plane| plane_geometry(format, size, plane).unwrap().0 + PADDING;
        let second = (format.plane_count() == 2).then(|| stride(1));
        FrameBuffer::with_strides(format, size, stride(0), second).unwrap()
    }

    /// Every byte, padding included, takes a value in 0x11..=0x17, none of
    /// which is a neutral, marker or scratch byte.
    fn is_picture_byte(byte: u8) -> bool {
        (0x11..=0x17).contains(&byte)
    }

    fn fill(buffer: &mut FrameBuffer, value: impl Fn(usize) -> u8) {
        let mut view = buffer.frame_mut();
        for plane in 0..2 {
            if let Some((bytes, _)) = view.plane_mut(plane) {
                for (i, byte) in bytes.iter_mut().enumerate() {
                    *byte = value(i);
                }
            }
        }
    }

    fn picture(format: PixelFormat, size: FrameSize) -> FrameBuffer {
        let mut buffer = padded(format, size);
        fill(&mut buffer, |i| 0x11 + (i % 7) as u8);
        buffer
    }

    /// An input picture and an output slot that still holds a stale picture,
    /// as a recycled transport slot may.
    struct Fixture {
        input: FrameBuffer,
        slot: FrameBuffer,
    }

    impl Fixture {
        fn new(input: PixelFormat, output: PixelFormat) -> Fixture {
            Fixture {
                input: picture(input, frame_size()),
                slot: picture(output, frame_size()),
            }
        }
    }

    fn plan_for(frame: &Frame<'_>, policy: PolicyOutput) -> CoverPlan {
        let mut plan = CoverPlan::new();
        plan.begin(frame.stamp(), policy);
        assert!(plan.push(CoverRegion::new(rect(1, 1, 2, 2), None).unwrap()));
        plan
    }

    fn bytes_of<'b>(
        output: &'b OutputFrame<'_>,
    ) -> impl Iterator<Item = (usize, usize, usize, u8)> + 'b {
        (0..2)
            .filter_map(|plane| output.plane(plane).map(|p| (plane, p)))
            .flat_map(|(plane, (bytes, stride))| {
                bytes
                    .iter()
                    .enumerate()
                    .map(move |(offset, byte)| (plane, offset, stride, *byte))
            })
    }

    /// The neutral byte at `offset` of a plane with `stride`: the BGRA
    /// pattern restarts at each row start, padding and short tail included.
    fn neutral_byte(format: PixelFormat, offset: usize, stride: usize) -> u8 {
        match format {
            PixelFormat::Bgra8 => BGRA_NEUTRAL[(offset % stride) % 4],
            PixelFormat::Nv12 | PixelFormat::Yuyv422 => 0x80,
        }
    }

    fn assert_neutral(output: &OutputFrame<'_>) {
        for (plane, offset, stride, byte) in bytes_of(output) {
            let expected = neutral_byte(output.format(), offset, stride);
            assert_eq!(byte, expected, "plane {plane} byte {offset} is not neutral");
        }
    }

    fn any_format() -> impl Strategy<Value = PixelFormat> {
        prop_oneof![
            Just(PixelFormat::Nv12),
            Just(PixelFormat::Yuyv422),
            Just(PixelFormat::Bgra8)
        ]
    }

    /// Any accepted size for `format` up to 16 by 16: dimensions the format
    /// subsamples are rounded up to even.
    fn accepted_size(format: PixelFormat, width: u32, height: u32) -> FrameSize {
        let even = |n: u32| n.next_multiple_of(2);
        match format {
            PixelFormat::Nv12 => size(even(width), even(height)),
            PixelFormat::Yuyv422 => size(even(width), height),
            PixelFormat::Bgra8 => size(width, height),
        }
    }

    /// A plane pre-filled with 0x33, which is not in the neutral pattern:
    /// its stride is the row plus `stride_extra`, and its length the minimum
    /// for its rows plus `tail`.
    fn stale_plane(
        format: PixelFormat,
        size: FrameSize,
        plane: usize,
        (stride_extra, tail): (usize, usize),
    ) -> (Vec<u8>, usize) {
        let (row, rows) = plane_geometry(format, size, plane).unwrap();
        let stride = row + stride_extra;
        (vec![0x33; stride * (rows - 1) + row + tail], stride)
    }

    proptest! {
        #[test]
        fn neutral_fill_leaves_no_byte_unwritten_for_any_accepted_layout(
            format in any_format(), width in 1_u32..=16, height in 1_u32..=16,
            first in (0_usize..6, 0_usize..6), second in (0_usize..6, 0_usize..6),
        ) {
            let size = accepted_size(format, width, height);
            let (mut bytes, stride) = stale_plane(format, size, 0, first);
            let mut chroma = (format.plane_count() == 2).then(|| stale_plane(format, size, 1, second));
            let chroma_view = chroma.as_mut().map(|(bytes, stride)| (&mut bytes[..], *stride));
            let view = FrameMut::new(format, size, (&mut bytes, stride), chroma_view).unwrap();
            let output = OutputFrame::neutral(view);
            for (plane, offset, stride, byte) in bytes_of(&output) {
                prop_assert_eq!(byte, neutral_byte(format, offset, stride), "plane {} byte {}", plane, offset);
            }
        }
    }

    fn assert_every_byte(output: &OutputFrame<'_>, value: u8) {
        for (plane, offset, _, byte) in bytes_of(output) {
            assert_eq!(byte, value, "plane {plane} byte {offset}");
        }
    }

    #[test]
    fn neutral_fill_is_the_formats_neutral_pattern() {
        let mut nv12 = FrameBuffer::new(PixelFormat::Nv12, size(2, 2)).unwrap();
        let mut yuyv = FrameBuffer::new(PixelFormat::Yuyv422, size(2, 2)).unwrap();
        let mut bgra = FrameBuffer::new(PixelFormat::Bgra8, size(2, 2)).unwrap();
        for buffer in [&mut nv12, &mut yuyv, &mut bgra] {
            fill(buffer, |_| 0x11);
        }
        let nv12 = OutputFrame::neutral(nv12.frame_mut());
        assert_eq!(nv12.plane(0).map(|p| p.0), Some(&[0x80_u8; 4][..]));
        assert_eq!(nv12.plane(1).map(|p| p.0), Some(&[0x80_u8; 2][..]));
        let yuyv = OutputFrame::neutral(yuyv.frame_mut());
        assert_eq!(yuyv.plane(0).map(|p| p.0), Some(&[0x80_u8; 8][..]));
        let bgra = OutputFrame::neutral(bgra.frame_mut());
        assert_eq!(
            bgra.plane(0).map(|p| p.0),
            Some(&BGRA_NEUTRAL.repeat(4)[..])
        );
    }

    #[test]
    fn neutral_overwrites_stride_padding() {
        for format in [PixelFormat::Nv12, PixelFormat::Yuyv422] {
            let mut slot = picture(format, frame_size());
            let output = OutputFrame::neutral(slot.frame_mut());
            for plane in 0..format.plane_count() {
                let (row, _) = plane_geometry(format, frame_size(), plane).unwrap();
                let (bytes, stride) = output.plane(plane).unwrap();
                let padding: Vec<u8> = bytes
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| i % stride >= row)
                    .map(|(_, b)| *b)
                    .collect();
                assert!(!padding.is_empty());
                assert!(
                    padding.iter().all(|b| *b == 0x80),
                    "{format:?} plane {plane}"
                );
            }
        }
    }

    #[test]
    fn neutral_fill_of_bgra_padding_with_a_stride_not_a_multiple_of_four() {
        let mut slot = picture(PixelFormat::Bgra8, frame_size());
        let output = OutputFrame::neutral(slot.frame_mut());
        let (bytes, stride) = output.plane(0).unwrap();
        assert_ne!(stride % 4, 0);
        for (offset, byte) in bytes.iter().enumerate() {
            assert_eq!(*byte, BGRA_NEUTRAL[(offset % stride) % 4], "byte {offset}");
        }
    }

    #[test]
    fn neutral_without_input_overwrites_every_byte_of_the_buffer() {
        for format in FORMATS {
            let mut slot = picture(format, frame_size());
            let output = OutputFrame::neutral(slot.frame_mut());
            assert_neutral(&output);
            assert!(output.is_neutral());
            assert_eq!(output.fallback(), None);
        }
    }

    #[test]
    fn compose_wraps_what_the_cover_wrote_when_it_succeeds() {
        let mut f = Fixture::new(PixelFormat::Bgra8, PixelFormat::Bgra8);
        let frame = f.input.frame(generation(), 0);
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = FakeCover::marker();
        let output = compose(frame, &plan, &mut cover, f.slot.frame_mut());
        assert_every_byte(&output, 0x5A);
        assert_eq!(
            (output.policy(), output.fallback()),
            (PolicyOutput::Covered, None)
        );
        assert!(!output.is_neutral());
        assert_eq!(cover.calls(), 1);
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_cover_errors() {
        let mut f = Fixture::new(PixelFormat::Bgra8, PixelFormat::Bgra8);
        let frame = f.input.frame(generation(), 0);
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = FakeCover::failing(ERROR);
        let output = compose(frame, &plan, &mut cover, f.slot.frame_mut());
        assert_neutral(&output);
        assert_eq!(cover.calls(), 1);
    }

    #[test]
    fn compose_leaves_no_input_pixel_when_cover_fails_after_writing_part_of_the_output() {
        for format in FORMATS {
            let mut f = Fixture::new(format, format);
            let frame = f.input.frame(generation(), 0);
            let plan = plan_for(&frame, PolicyOutput::Covered);
            let mut cover = FakeCover::partial_then_failing(ERROR);
            let output = compose(frame, &plan, &mut cover, f.slot.frame_mut());
            assert_neutral(&output);
            assert_eq!(output.fallback(), Some(Fallback::CoverFailed(ERROR)));
        }
    }

    /// Composes with a plan prepared by `plan`, expecting the neutral frame
    /// for `reason` without the cover being called.
    fn assert_refused(
        plan: impl Fn(&Frame<'_>) -> CoverPlan,
        slot_size: FrameSize,
        sequence: u64,
        reason: Fallback,
    ) {
        let input = picture(PixelFormat::Bgra8, frame_size());
        let mut slot = picture(PixelFormat::Bgra8, slot_size);
        let frame = input.frame(generation(), sequence);
        let plan = plan(&frame);
        let mut cover = FakeCover::marker();
        let output = compose(frame, &plan, &mut cover, slot.frame_mut());
        assert_eq!(output.fallback(), Some(reason));
        assert!(output.is_neutral());
        assert_neutral(&output);
        assert_eq!(cover.calls(), 0);
    }

    #[test]
    fn compose_sends_the_neutral_frame_for_the_neutral_policy_without_calling_cover() {
        assert_refused(
            |f| plan_for(f, PolicyOutput::Neutral),
            frame_size(),
            0,
            Fallback::NeutralPolicy,
        );
    }

    #[test]
    fn compose_sends_the_neutral_frame_for_a_plan_never_plan_for() {
        assert_refused(
            |_| CoverPlan::new(),
            frame_size(),
            0,
            Fallback::PlanNeverBegun,
        );
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_input_and_output_sizes_differ() {
        assert_refused(
            |f| plan_for(f, PolicyOutput::Covered),
            size(8, 4),
            0,
            Fallback::SizeMismatch,
        );
    }

    #[test]
    fn compose_reports_plan_never_begun_before_a_size_mismatch() {
        assert_refused(
            |_| CoverPlan::new(),
            size(8, 4),
            0,
            Fallback::PlanNeverBegun,
        );
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_the_plan_was_made_for_another_input_format() {
        let other = picture(PixelFormat::Nv12, frame_size());
        let plan = |f: &Frame<'_>| {
            plan_for(
                &other.frame(f.generation(), f.sequence()),
                PolicyOutput::Covered,
            )
        };
        assert_refused(plan, frame_size(), 0, Fallback::PlanForAnotherFrame);
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_the_plan_was_made_for_another_frame_size() {
        let other = picture(PixelFormat::Bgra8, size(8, 4));
        let plan = |f: &Frame<'_>| {
            plan_for(
                &other.frame(f.generation(), f.sequence()),
                PolicyOutput::Covered,
            )
        };
        assert_refused(plan, frame_size(), 0, Fallback::PlanForAnotherFrame);
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_the_plan_comes_from_another_capture_generation() {
        let other = picture(PixelFormat::Bgra8, frame_size());
        let plan = |f: &Frame<'_>| {
            plan_for(
                &other.frame(fixed_generation(2), f.sequence()),
                PolicyOutput::Covered,
            )
        };
        assert_refused(plan, frame_size(), 0, Fallback::PlanForAnotherFrame);
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_the_plan_is_older_than_the_limit() {
        let other = picture(PixelFormat::Bgra8, frame_size());
        let plan = |f: &Frame<'_>| plan_for(&other.frame(f.generation(), 0), PolicyOutput::Covered);
        assert_refused(plan, frame_size(), MAX_PLAN_AGE + 1, Fallback::PlanTooOld);
    }

    #[test]
    fn compose_accepts_a_plan_exactly_at_the_limit() {
        let mut f = Fixture::new(PixelFormat::Bgra8, PixelFormat::Bgra8);
        let plan = plan_for(&f.input.frame(generation(), 0), PolicyOutput::Covered);
        let mut cover = FakeCover::marker();
        let output = compose(
            f.input.frame(generation(), MAX_PLAN_AGE),
            &plan,
            &mut cover,
            f.slot.frame_mut(),
        );
        assert_eq!(output.fallback(), None);
        assert_eq!(cover.calls(), 1);
    }

    #[test]
    fn compose_refuses_a_plan_from_a_later_frame() {
        let other = picture(PixelFormat::Bgra8, frame_size());
        let plan = |f: &Frame<'_>| plan_for(&other.frame(f.generation(), 5), PolicyOutput::Covered);
        assert_refused(plan, frame_size(), 4, Fallback::PlanFromTheFuture);
    }

    fn without_regions(frame: &Frame<'_>, policy: PolicyOutput) -> CoverPlan {
        let mut plan = CoverPlan::new();
        plan.begin(frame.stamp(), policy);
        plan
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_a_covered_policy_has_no_regions() {
        assert_refused(
            |f| without_regions(f, PolicyOutput::Covered),
            frame_size(),
            0,
            Fallback::NoRegions,
        );
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_a_holding_policy_has_no_regions() {
        assert_refused(
            |f| without_regions(f, PolicyOutput::Holding),
            frame_size(),
            0,
            Fallback::NoRegions,
        );
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_every_region_lies_outside_the_frame() {
        let plan = |f: &Frame<'_>| {
            let mut plan = without_regions(f, PolicyOutput::Covered);
            assert!(!plan.push(CoverRegion::new(rect(100, 100, 2, 2), None).unwrap()));
            assert!(!plan.push(CoverRegion::new(rect(-4, 0, 4, 2), None).unwrap()));
            plan
        };
        assert_refused(plan, frame_size(), 0, Fallback::NoRegions);
    }

    /// Composes with a plan that has no regions under `policy`, expecting the
    /// cover to be called and its output kept.
    fn assert_cover_called_without_regions(policy: PolicyOutput) {
        let mut f = Fixture::new(PixelFormat::Bgra8, PixelFormat::Bgra8);
        let frame = f.input.frame(generation(), 0);
        let plan = without_regions(&frame, policy);
        let mut cover = FakeCover::marker();
        let output = compose(frame, &plan, &mut cover, f.slot.frame_mut());
        assert_eq!((output.policy(), output.fallback()), (policy, None));
        assert!(!output.is_neutral());
        assert_every_byte(&output, 0x5A);
        assert_eq!(cover.calls(), 1);
    }

    #[test]
    fn compose_calls_cover_for_every_face_not_found_setting() {
        for setting in [
            FaceLostSetting::StrongBlur,
            FaceLostSetting::WholeFrameCover(WholeFrameFill::Solid),
            FaceLostSetting::WholeFrameCover(WholeFrameFill::Image),
            FaceLostSetting::ShowAsIs,
        ] {
            assert_cover_called_without_regions(PolicyOutput::FaceNotFound(setting));
        }
    }

    #[test]
    fn compose_calls_cover_for_no_person() {
        assert_cover_called_without_regions(PolicyOutput::NoPerson);
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_the_cover_rejects_the_format_pair() {
        let mut f = Fixture::new(PixelFormat::Nv12, PixelFormat::Bgra8);
        let frame = f.input.frame(generation(), 0);
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = FakeCover::failing(ERROR);
        let output = compose(frame, &plan, &mut cover, f.slot.frame_mut());
        assert_eq!(output.fallback(), Some(Fallback::CoverFailed(ERROR)));
        assert_neutral(&output);
        assert_eq!(cover.calls(), 1);
    }

    #[test]
    fn a_cover_that_writes_nothing_sends_the_neutral_frame() {
        for format in FORMATS {
            let mut f = Fixture::new(format, format);
            let frame = f.input.frame(generation(), 0);
            let plan = plan_for(&frame, PolicyOutput::Covered);
            let mut cover = FakeCover::writes_nothing();
            let output = compose(frame, &plan, &mut cover, f.slot.frame_mut());
            // Every byte, stride padding included.
            assert_neutral(&output);
        }
    }

    #[test]
    fn a_cover_that_writes_to_its_own_buffer_sends_the_neutral_frame() {
        let mut f = Fixture::new(PixelFormat::Bgra8, PixelFormat::Bgra8);
        let frame = f.input.frame(generation(), 0);
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = FakeCover::writes_elsewhere();
        let output = compose(frame, &plan, &mut cover, f.slot.frame_mut());
        for (plane, offset, _, byte) in bytes_of(&output) {
            assert!(
                !is_picture_byte(byte) && byte != 0xC3,
                "plane {plane} byte {offset} is {byte:#04x}"
            );
        }
        assert_neutral(&output);
    }

    #[test]
    fn output_frame_reports_neutral_policy_and_the_reason_after_a_cover_error() {
        let mut f = Fixture::new(PixelFormat::Bgra8, PixelFormat::Bgra8);
        let frame = f.input.frame(generation(), 0);
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = FakeCover::failing(ERROR);
        let output = compose(frame, &plan, &mut cover, f.slot.frame_mut());
        assert!(output.is_neutral());
        assert_eq!(output.policy(), PolicyOutput::Neutral);
        assert_eq!(output.fallback(), Some(Fallback::CoverFailed(ERROR)));
    }

    fn assert_none_contains(texts: &[String], needles: &[&str]) {
        for text in texts {
            for needle in needles {
                assert!(!text.contains(needle), "{needle:?} in {text}");
            }
        }
    }

    #[test]
    fn frame_debug_prints_no_pixel_bytes() {
        let mut buffer = padded(PixelFormat::Bgra8, frame_size());
        fill(&mut buffer, |_| 0xAB);
        let mut slot = padded(PixelFormat::Bgra8, frame_size());
        fill(&mut slot, |_| 0xAB);
        let frame = buffer.frame(fixed_generation(2), 0);
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let input = CoverInput { frame, plan: &plan };
        let mut texts = vec![
            format!("{frame:?}"),
            format!("{frame:#?}"),
            format!("{buffer:?}"),
            format!("{buffer:#?}"),
            format!("{input:?}"),
            format!("{input:#?}"),
        ];
        let view = slot.frame_mut();
        texts.extend([format!("{view:?}"), format!("{view:#?}")]);
        let output = OutputFrame::neutral(view);
        texts.extend([format!("{output:?}"), format!("{output:#?}")]);
        assert_none_contains(&texts, &["171", "ab", "AB"]);
    }

    #[test]
    fn face_landmarks_debug_prints_no_coordinates() {
        let point = LandmarkPoint {
            x: 31337,
            y: -31337,
        };
        let landmarks = FaceLandmarks {
            right_eye: point,
            left_eye: point,
            nose_tip: point,
            mouth_right: point,
            mouth_left: point,
        };
        let observation = Observation::Detected(landmarks);
        let track = FaceTrack::new(TrackId(1), rect(1, 1, 2, 2), 0.5, observation).unwrap();
        let region = CoverRegion::new(rect(1, 1, 2, 2), Some(landmarks)).unwrap();
        let buffer = picture(PixelFormat::Bgra8, frame_size());
        let frame = buffer.frame(fixed_generation(2), 0);
        let mut plan = CoverPlan::new();
        plan.begin(frame.stamp(), PolicyOutput::Covered);
        assert!(plan.push(region));
        let input = CoverInput { frame, plan: &plan };
        let texts: Vec<String> = [
            format!("{point:?}"),
            format!("{point:#?}"),
            format!("{landmarks:?}"),
            format!("{landmarks:#?}"),
            format!("{observation:?}"),
            format!("{observation:#?}"),
            format!("{track:?}"),
            format!("{track:#?}"),
            format!("{region:?}"),
            format!("{region:#?}"),
            format!("{plan:?}"),
            format!("{plan:#?}"),
            format!("{input:?}"),
            format!("{input:#?}"),
        ]
        .into();
        assert_none_contains(&texts, &["31337"]);
        // Pinned exactly, so a derived `Debug` is caught even where the
        // fields it would print hide their own coordinates.
        assert_eq!(format!("{point:?}"), "LandmarkPoint(..)");
        assert_eq!(format!("{landmarks:?}"), "FaceLandmarks { .. }");
    }
}
