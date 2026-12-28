// SPDX-License-Identifier: GPL-3.0-or-later
//! Making the output frame: the plan checks, the one path to the cover, and
//! the proof that a frame left `garim-core` for the slot it was written in.
//! The slot is the memory a transport lends: its private staging buffer,
//! not driver memory.
//!
//! An [`OutputFrame`] is either the neutral frame or what a [`Cover`] wrote
//! over a freshly neutral-filled buffer. The compiler enforces this rather
//! than a convention: `OutputFrame`'s fields are private to the submodule
//! `sealed`, whose one constructor takes a `NeutralFilled` view, and a
//! `NeutralFilled` exists only after every byte was filled. So no byte of a
//! stale buffer or of the camera picture reaches an output frame unless a
//! cover wrote it there (ADR-0004: an error never falls through to the raw
//! frame).
//!
//! A transport lends its slot as an [`OutputLoan`], keeps the loan's
//! [`SlotId`], and after [`compose`] calls [`OutputFrame::publish`] with
//! it. Only the [`Published`] proof that returns lets its `send_with`
//! run. Dropping a loan or an output frame publishes nothing; there is no
//! commit on drop, and the transport's next lend reclaims the slot.

mod sealed;

use std::cell::Cell;
use std::fmt;
use std::ops::Range;

use crate::cover::{CoverPlan, CoverRegion, RegionDraw, Slot, StandRequest};
use crate::error::{Recovery, Stage, StageError};
use crate::frame::{Frame, FrameMut};
use crate::matte::Matte;
use crate::pose::FacePose;
use crate::signal::{FaceLostSetting, PolicyConfig, PolicyOutput};

pub use sealed::{OutputFrame, Published};

/// Identity of one output slot: the address range of the slot's bytes. Two
/// live loans over one memory cannot exist in safe code, so it tells slots
/// apart; it guards against a frame written into one slot being published
/// as another.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SlotId {
    start: usize,
    end: usize,
}

/// Prints the slot's length, never its addresses, which would tell a log
/// reader where memory lies.
impl fmt::Debug for SlotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SlotId")
            .field("len", &self.end.saturating_sub(self.start))
            .finish()
    }
}

impl SlotId {
    fn of(range: Range<usize>) -> SlotId {
        SlotId {
            start: range.start,
            end: range.end,
        }
    }
}

/// A transport's output slot, lent to [`compose`] for one frame. Dropping it
/// publishes nothing and writes nothing.
#[derive(Debug)]
pub struct OutputLoan<'a> {
    frame: FrameMut<'a>,
}

impl<'a> OutputLoan<'a> {
    /// Lends `frame`. A transport lends its private staging buffer, which
    /// holds exactly the frame and which no driver reads; it copies a
    /// [`Published`] proof's bytes into driver memory afterwards and writes
    /// every byte of the picture's rows there, stride padding included
    /// (`garim-vcam`'s crate documentation). This type does not check
    /// where `frame` lives: `garim-vcam` keeps it for its transports, partly
    /// by its types and partly by convention (its crate documentation).
    pub fn new(frame: FrameMut<'a>) -> OutputLoan<'a> {
        OutputLoan { frame }
    }

    /// The slot's identity, to pass to [`OutputFrame::publish`].
    pub fn id(&self) -> SlotId {
        SlotId::of(self.frame.byte_range())
    }
}

/// The frame was published against a slot other than the one it was written
/// in; nothing was published.
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
#[error("output frame was not written in the lent slot")]
pub struct WrongSlot;

/// Whether two address ranges share a byte. Empty and adjacent ranges do not.
pub(crate) fn ranges_overlap(a: Range<usize>, b: Range<usize>) -> bool {
    !a.is_empty() && !b.is_empty() && a.start < b.end && b.start < a.end
}

/// What a [`Cover`] gets: the input frame and the plan it is covered under.
/// Only [`compose`] (and test support) make one, so a cover only ever sees a
/// plan that matched its frame, except through `test_support::run_cover`.
///
/// ```compile_fail
/// use garim_core::{CaptureGeneration, CaptureTime, CoverInput, CoverPlan, FrameBuffer, FrameSize, PixelFormat};
/// let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let time = CaptureTime::from_duration(std::time::Duration::ZERO);
/// let plan = CoverPlan::new();
/// let input = CoverInput { frame: buffer.frame(CaptureGeneration::next(), 0, time), plan: &plan };
/// ```
///
/// ```
/// fn _takes(_: &garim_core::CoverInput<'_>) {}
/// ```
pub struct CoverInput<'a> {
    pub(crate) frame: Frame<'a>,
    pub(crate) plan: &'a CoverPlan,
    /// The person matte offered with this frame, unfiltered;
    /// [`CoverInput::matte`] gives it only within [`Matte::usable_for`]'s
    /// rule.
    matte: Option<&'a Matte>,
    /// What the cover reported, set by [`CoverInput::drew_solid_instead`],
    /// [`CoverInput::stood`], [`CoverInput::stood_with_undrawn`],
    /// [`CoverInput::blurred_instead_of_mask`] and
    /// [`CoverInput::left_undrawn`]. A `Cell` makes the input `!Sync`; it lives
    /// on the output thread for one `cover` call.
    reported: Cell<Reported>,
}

/// What a cover drew instead of, or as, its plan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Drawn {
    /// The plan, as it stands.
    AsPlanned,
    /// The solid whole-frame cover instead of a freeze plan's kept frame.
    SolidInstead,
    /// A kept frame sent again at the plan's stand request; `undrawn` when
    /// that frame had a region left undrawn.
    Stood { undrawn: bool },
    /// The plan, with at least one `Mask` region drawn as its blur.
    BlurredInsteadOfMask,
    /// The plan, with at least one region left as the frame is.
    LeftUndrawn,
}

/// What a sealed frame says beside its policy. At most one: a frame that
/// stood is a kept picture, in which no mask of this frame was drawn,
/// blurred or left undrawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Note {
    /// The frame was drawn as planned, or is neutral.
    Plain,
    /// [`OutputFrame::stood`]; `undrawn` is
    /// [`OutputFrame::stood_with_undrawn`].
    Stood { undrawn: bool },
    /// [`OutputFrame::blurred_instead_of_mask`].
    BlurredInsteadOfMask,
    /// [`OutputFrame::left_undrawn`].
    LeftUndrawn,
}

/// The reports one `cover` call made.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reported {
    /// None: the plan was drawn.
    Nothing,
    /// One report, possibly made more than once.
    One(Drawn),
    /// Two different reports in one draw: neither can be true of every
    /// pixel, so the frame is refused.
    Conflict,
}

impl<'a> CoverInput<'a> {
    /// The input for one `cover` call, with nothing reported yet and no
    /// matte offered.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn new(frame: Frame<'a>, plan: &'a CoverPlan) -> CoverInput<'a> {
        CoverInput::with_matte(frame, plan, None)
    }

    /// The input for one `cover` call, with nothing reported yet, offering
    /// `matte` with the frame.
    pub(crate) fn with_matte(
        frame: Frame<'a>,
        plan: &'a CoverPlan,
        matte: Option<&'a Matte>,
    ) -> CoverInput<'a> {
        CoverInput {
            frame,
            plan,
            matte,
            reported: Cell::new(Reported::Nothing),
        }
    }

    /// Records `drawn`; a second, different report is a conflict.
    fn report(&self, drawn: Drawn) {
        let next = match self.reported.get() {
            Reported::Nothing => Reported::One(drawn),
            Reported::One(earlier) if earlier == drawn => Reported::One(drawn),
            Reported::One(_) | Reported::Conflict => Reported::Conflict,
        };
        self.reported.set(next);
    }

    /// Says that the cover drew the solid whole-frame cover over every pixel
    /// in place of what the plan asked. [`compose`] honours it only for a
    /// plan of `FaceNotFound(Freeze)`, sealing the frame as
    /// `FaceNotFound(WholeFrameCover)`; under any other plan it sends
    /// the neutral frame with [`Fallback::CoverFailed`] (stage `Render`,
    /// `Retry`). An `Err` from the same call wins over it.
    pub fn drew_solid_instead(&self) {
        self.report(Drawn::SolidInstead);
    }

    /// Says that the cover sent again a kept frame at the plan's stand
    /// request ([`CoverInput::stand`]) instead of drawing the plan.
    /// [`compose`] honours it only for a `Covered` or `Holding` plan that
    /// carries a request, sealing the frame with the plan's policy and
    /// [`OutputFrame::stood`]; under any other plan, or together with
    /// [`CoverInput::drew_solid_instead`] in the same call, it sends the
    /// neutral frame with [`Fallback::CoverFailed`] (stage `Render`,
    /// `Retry`). An `Err` from the same call wins over it.
    pub fn stood(&self) {
        self.report(Drawn::Stood { undrawn: false });
    }

    /// As [`CoverInput::stood`], for a kept frame that was drawn with a
    /// region left as the frame is ([`CoverInput::left_undrawn`]), so a face
    /// may show in it without its mask. [`compose`] honours it exactly where
    /// it honours `stood`, sealing the frame with [`OutputFrame::stood`] and
    /// [`OutputFrame::stood_with_undrawn`]; together with `stood` or any
    /// other report in the same call it sends the neutral frame with
    /// [`Fallback::CoverFailed`] (stage `Render`, `Retry`).
    pub fn stood_with_undrawn(&self) {
        self.report(Drawn::Stood { undrawn: true });
    }

    /// Says that the cover left at least one region as the frame is (its
    /// source: the camera picture, or its composite), so a face may show in
    /// it: a `Blur` region, or a `Mask` region whose mask it could not draw,
    /// under a plan with [`CoverInput::masks_from_model`] (ADR-0004's
    /// amendment of 2026-12-21). [`compose`] honours it only for a `Covered`
    /// or `Holding` plan with at least one `Mask` or `Blur` region and
    /// [`CoverInput::masks_from_model`], drawn as planned, sealing the frame
    /// with the plan's policy and [`OutputFrame::left_undrawn`]; under any
    /// other plan, or together with any other report in the same call, it
    /// sends the neutral frame with [`Fallback::CoverFailed`] (stage
    /// `Render`, `Retry`). Calling it more than once is the same as once.
    /// An `Err` from the same call wins over it.
    pub fn left_undrawn(&self) {
        self.report(Drawn::LeftUndrawn);
    }

    /// Whether the mask hold made this plan with the landmark model's
    /// answers after the first mask of the hold was placed (in an earlier
    /// live plan), AND the plan was made for this very frame (its stamp
    /// equals the frame's, as for [`CoverInput::mask_pose`]). Only then may
    /// a cover of the mask style with the hold leave a `Blur` region, and a
    /// `Mask` region whose mask it cannot draw, as the frame is (ADR-0004's
    /// amendment of 2026-12-21). `false` before the hold's first mask (the
    /// plan that places it included), for a plan made while the landmark
    /// model is not available ([`crate::Observed::plan_without_model`]),
    /// for a plan that is not `Covered` or `Holding`, and for a plan of an
    /// earlier frame.
    pub fn masks_from_model(&self) -> bool {
        let this_frame = self.plan.stamp() == Some(self.frame.stamp());
        this_frame && self.plan.masks_from_model()
    }

    /// Says that the cover drew at least one `Mask` region as its region's
    /// blur instead of the mask (no pose for its slot, no shape, or the
    /// mask refused). [`compose`] honours it only for a `Covered` or
    /// `Holding` plan with at least one `Mask` region, drawn as planned, sealing the frame with the plan's
    /// policy and [`OutputFrame::blurred_instead_of_mask`]; under any other
    /// plan, or together with [`CoverInput::stood`] or
    /// [`CoverInput::drew_solid_instead`] in the same call, it sends the
    /// neutral frame with [`Fallback::CoverFailed`] (stage `Render`,
    /// `Retry`). Calling it more than once is the same as once. An `Err`
    /// from the same call wins over it. Under a plan with
    /// [`CoverInput::masks_from_model`] a cover of the mask style with the
    /// hold leaves such a region undrawn instead
    /// ([`CoverInput::left_undrawn`]), and calls this only when it has no
    /// mask drawing at all.
    pub fn blurred_instead_of_mask(&self) {
        self.report(Drawn::BlurredInsteadOfMask);
    }

    /// The pose of `slot`'s trusted face, to place its mask: `Some` only
    /// when the plan holds a pose for that slot and was made for this very
    /// frame (its stamp equals the frame's: format, size, generation,
    /// sequence and capture time). For a plan of an earlier frame, one
    /// [`compose`] still accepts within [`PolicyConfig::max_plan_age`], it
    /// is `None`: a pose is never used to draw another frame (ADR-0025,
    /// section 2).
    ///
    /// A requirement on the cover, which `compose` cannot check: a cover
    /// that gets `None` for a `Mask` region must blur that region (and call
    /// [`CoverInput::blurred_instead_of_mask`]), except in a frame drawn with
    /// no camera pixel (이미지 with no matte, ADR-0028), where nothing is
    /// drawn over the picture, and except under a plan with
    /// [`CoverInput::masks_from_model`], where a cover of the mask style with
    /// the hold and its mask drawing leaves the region as the frame is (and
    /// calls [`CoverInput::left_undrawn`]); it never draws a mask
    /// there from a pose it kept or made up.
    pub fn mask_pose(&self, slot: Slot) -> Option<FacePose> {
        let this_frame = self.plan.stamp() == Some(self.frame.stamp());
        self.plan.mask_pose(slot).filter(|_| this_frame)
    }

    /// The scene light's value for this frame's masks (ADR-0025's
    /// amendment): the plan's value when the plan was made for this very
    /// frame (its stamp equals the frame's, as for
    /// [`CoverInput::mask_pose`]), else 0, the base light; a late plan
    /// draws no mask anyway. Always finite and within
    /// ±[`MASK_LIGHT_X_MAX`](crate::MASK_LIGHT_X_MAX): 0 before the scene
    /// light has a contribution in this capture generation and for a plan
    /// with no mask pose. The value has meaning only beside a
    /// [`CoverInput::mask_pose`] of the same plan: the drawing reads it
    /// only there. Never logged.
    pub fn mask_light(&self) -> f32 {
        let this_frame = self.plan.stamp() == Some(self.frame.stamp());
        if this_frame {
            self.plan.mask_light()
        } else {
            0.0
        }
    }

    /// The person matte to composite this frame under (ADR-0028): `Some`
    /// only when one was offered and [`Matte::usable_for`] this very frame
    /// (stamped, of its capture generation, and within that function's
    /// rule of age). The rule is checked here, where the frame is, so no
    /// caller can use an older outline than it allows. Its size is not
    /// checked: the cover checks it against what it scales.
    pub fn matte(&self) -> Option<&'a Matte> {
        let frame = self.frame.stamp();
        self.matte.filter(|matte| matte.usable_for(frame))
    }

    /// The plan's request for the standing picture, if it carries one
    /// ([`CoverPlan::stand`]).
    pub fn stand(&self) -> Option<StandRequest> {
        self.plan.stand()
    }

    /// `false` while the policy holds a record that does not count
    /// (ADR-0004's second amendment of 2026-12-20), detected or within its
    /// grace, or while a detection under the tracker's start bar had no
    /// reported track, in this frame or within one grace period before it
    /// (#38): such a frame, which may show that face or that detection bare,
    /// is never kept for "the last covered frame held still"; it may still
    /// stand. `true` for every plan
    /// the policy did not mark, `Neutral` included.
    pub fn may_freeze(&self) -> bool {
        self.plan.may_freeze()
    }

    /// Whether [`CoverInput::drew_solid_instead`] was called.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn reported_solid(&self) -> bool {
        matches!(
            self.reported.get(),
            Reported::One(Drawn::SolidInstead) | Reported::Conflict
        )
    }

    /// What the cover drew, or the error for two different reports.
    fn drawn(&self) -> Result<Drawn, StageError> {
        match self.reported.get() {
            Reported::Nothing => Ok(Drawn::AsPlanned),
            Reported::One(drawn) => Ok(drawn),
            Reported::Conflict => Err(COVER_REPORT_REFUSED),
        }
    }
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
    /// An implementation writes every byte of `out`, stride padding
    /// included, in every state, and every pixel's fourth byte is 0xFF. It
    /// returns `Err` when it cannot draw.
    ///
    /// Privacy obligation (ADR-0004): the camera picture is copied unchanged
    /// over the whole frame only under `NoPerson`,
    /// `FaceNotFound(ShowAsIs)` and `NotCovering` (the user switched
    /// covering off) with no background effect; with one, its composite
    /// instead (ADR-0028). Under `Covered` and `Holding` the
    /// picture (the camera picture, or its composite) is copied unchanged
    /// only outside the regions, and every pixel of every region is drawn
    /// over, except that a cover of the mask style with the hold and its
    /// mask drawing, given a plan with [`CoverInput::masks_from_model`]
    /// (made for this very frame), may leave a `Blur` region, and a `Mask`
    /// region whose mask it cannot draw, as the picture is, and then calls
    /// [`CoverInput::left_undrawn`] (ADR-0004's amendment of 2026-12-21); a
    /// cover that gets no pose for a `Mask` region of a plan made for
    /// another frame blurs it; under `FaceNotFound(StrongBlur)` only blurred camera pixels are
    /// written, over the background picture under 이미지; under `FaceNotFound(WholeFrameCover)` no camera pixel
    /// is written; under `FaceNotFound(Freeze)` the cover writes either a
    /// frame it drew earlier under that rule (a `Covered` frame in which
    /// every region was a detected face and the plan allowed the freeze,
    /// [`CoverInput::may_freeze`], of the same capture generation, at
    /// most [`FREEZE_BOUND`](crate::FREEZE_BOUND) older by capture time) or
    /// the solid fill, and no pixel of the current camera frame. It calls
    /// [`CoverInput::drew_solid_instead`] only after it has written the
    /// solid fill over every pixel, and under no other plan.
    ///
    /// Regions are drawn in the plan's order. Under the health-mask style
    /// (ADR-0004, amendment of 2026-12-05) each region carries a draw
    /// choice ([`CoverRegion::draw`]): a `Blur` region keeps no unchanged
    /// camera pixel inside it and samples that picture only; a `Mask`
    /// region gets the mask given for that slot, or is blurred (or, under a
    /// plan with [`CoverInput::masks_from_model`], left as the picture is,
    /// as said above); a mask is an
    /// opaque overlay drawn after every blur and writes no camera pixel
    /// back. A cover of another style draws its own cover over every pixel
    /// of every region, whatever its choice.
    ///
    /// For a plan with a stand request ([`CoverInput::stand`]) a cover may
    /// send again, instead of drawing, THE LAST frame it composed live that
    /// fits, and no other: composed from a `Covered` or `Holding` plan of
    /// this style that carried no request (never the drawn part of a plan
    /// with a request, never a `FaceNotFound` frame of any setting, never
    /// `NoPerson` or `NotCovering`), drawn with every face that counted
    /// masked, blurred, or left without its mask in a region the frame
    /// reported as [`CoverInput::left_undrawn`] (a frame in which the cover
    /// could not draw the mask of a `Mask` region is never kept; a face
    /// that did not count has no region, and its plan is not for the
    /// freeze yet may stand), kept only after
    /// the whole draw succeeded, of this capture generation, captured at or
    /// after the request's `not_before` and at most
    /// [`FREEZE_BOUND`](crate::FREEZE_BOUND) before this frame. It never
    /// stands on an older kept frame while a later one fits: after a stand
    /// on a frame captured at 9 s, live frames to 20 s, and a new lapse at
    /// 21 s whose `not_before` is still 0, it stands on the 20 s frame, not
    /// the 9 s one. The frame may be one kept before an output-side event
    /// (a send error, a detector restart, a stop or a start; ADR-0004's
    /// amendment of 2026-12-05, rule 9). Having stood it calls
    /// [`CoverInput::stood`], or [`CoverInput::stood_with_undrawn`] when
    /// the frame it sent had a region left undrawn; with no fitting frame it
    /// draws the plan.
    /// Once it has drawn the plan for a request instead of standing, it
    /// keeps drawing every following plan that carries a request until a
    /// plan without one arrives, so the picture never returns to an older
    /// still after a live frame.
    ///
    /// [`compose`] cannot check this; each implementation's tests must
    /// (track A3).
    fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError>;

    /// Forgets anything derived from a mask pose ([`CoverInput::mask_pose`])
    /// that the cover keeps between calls. The output loop calls it for a
    /// frame whose capture failed and with every neutral frame it sends on
    /// its own, when `cover` is not called (ADR-0025, section 2). The
    /// default does nothing, for a cover that keeps nothing of a pose.
    /// Never fails; an implementation allocates nothing.
    fn forget_mask_poses(&mut self) {}
}

/// Why [`compose`] sent the neutral frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fallback {
    /// The input and output views share memory.
    OverlappingBuffers,
    /// The plan's policy was `Neutral`.
    NeutralPolicy,
    /// The plan was never begun.
    PlanNeverBegun,
    /// The plan was made for a frame of another format, size or capture
    /// generation.
    PlanForAnotherFrame,
    /// The plan's frame was captured more than
    /// [`PolicyConfig::max_plan_age`] before the input.
    PlanTooOld,
    /// The plan was made for a later frame than the input, by sequence or by
    /// capture time.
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
fn refusal(
    input: &Frame<'_>,
    plan: &CoverPlan,
    config: &PolicyConfig,
    out: &FrameMut<'_>,
) -> Option<Fallback> {
    // Safe code cannot build a `Frame` and a `FrameMut` over the same bytes,
    // so no test reaches this; it guards memory a transport lends twice.
    if ranges_overlap(input.byte_range(), out.byte_range()) {
        return Some(Fallback::OverlappingBuffers);
    }
    let Some(stamp) = plan.stamp() else {
        return Some(Fallback::PlanNeverBegun);
    };
    if plan.policy() == PolicyOutput::Neutral {
        return Some(Fallback::NeutralPolicy);
    }
    // The format too: a capture that changed format without a new generation
    // must not match an old plan.
    let same_frame = stamp.format() == input.format()
        && stamp.size() == input.size()
        && stamp.generation() == input.generation();
    if !same_frame {
        return Some(Fallback::PlanForAnotherFrame);
    }
    if input.sequence() < stamp.sequence() {
        return Some(Fallback::PlanFromTheFuture);
    }
    match input.time().checked_duration_since(stamp.time()) {
        None => return Some(Fallback::PlanFromTheFuture),
        Some(age) if age > config.max_plan_age() => return Some(Fallback::PlanTooOld),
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

/// Makes the output frame for `input` in the lent slot `out`.
///
/// Sends the neutral frame, without calling `cover`, when the input and
/// output share memory, the plan was never begun, its policy is `Neutral`,
/// it was made for another format, size or generation, it comes from a later
/// frame or from more than [`PolicyConfig::max_plan_age`] of capture time
/// earlier, the input and output sizes differ, or a `Covered` or `Holding`
/// plan has no region; [`OutputFrame::fallback`] says which. Otherwise it
/// fills all of `out` with the neutral fill, then lets `cover` write over
/// it, so bytes the cover leaves unwritten are neutral, never stale. If the
/// cover errs, all of `out` is filled again and the error is recorded as
/// [`Fallback::CoverFailed`]. A cover that reports the solid fill
/// ([`CoverInput::drew_solid_instead`]) under a `FaceNotFound(Freeze)` plan
/// has its frame sealed as `FaceNotFound(WholeFrameCover)`; a cover
/// that reports it stood ([`CoverInput::stood`]) under a `Covered` or
/// `Holding` plan with a stand request has its frame sealed with the plan's
/// policy and [`OutputFrame::stood`] (and [`OutputFrame::stood_with_undrawn`]
/// for [`CoverInput::stood_with_undrawn`]); the reports
/// [`CoverInput::blurred_instead_of_mask`] and [`CoverInput::left_undrawn`]
/// are sealed as their docs say; any other report, or two different
/// reports, is treated as that cover error (stage `Render`, `Retry`). It
/// never copies the source into `out`.
///
/// Called once per input frame. The preview is derived from the returned
/// frame, never from a second call. A transport sends the slot only after
/// [`OutputFrame::publish`] returns its proof. It does not log: the output
/// thread logs when `fallback()` or `is_neutral()` changes. A panic inside
/// the cover is not caught here.
pub fn compose<'a>(
    input: Frame<'_>,
    plan: &CoverPlan,
    config: &PolicyConfig,
    cover: &mut dyn Cover,
    out: OutputLoan<'a>,
) -> OutputFrame<'a> {
    compose_with_matte(input, plan, None, config, cover, out)
}

/// As [`compose`], offering the cover `matte`, the newest person matte the
/// caller holds (ADR-0028). The cover gets it through
/// [`CoverInput::matte`] only when it is usable for `input`; an unusable
/// or absent matte is the same to the cover as none. Every refusal and
/// fallback is [`compose`]'s; a matte never makes a frame neutral or
/// lets one through.
pub fn compose_with_matte<'a>(
    input: Frame<'_>,
    plan: &CoverPlan,
    matte: Option<&Matte>,
    config: &PolicyConfig,
    cover: &mut dyn Cover,
    out: OutputLoan<'a>,
) -> OutputFrame<'a> {
    let out = out.frame;
    if let Some(reason) = refusal(&input, plan, config, &out) {
        return sealed::from_filled(
            out.into_neutral(),
            PolicyOutput::Neutral,
            Some(reason),
            Note::Plain,
        );
    }
    let mut filled = out.into_neutral();
    let cover_input = CoverInput::with_matte(input, plan, matte);
    let drawn = filled.cover_with(|out| {
        cover.cover(&cover_input, out)?;
        policy_drawn(&cover_input, cover_input.drawn()?)
    });
    match drawn {
        Ok((policy, note)) => sealed::from_filled(filled, policy, None, note),
        Err(error) => {
            let reason = Some(Fallback::CoverFailed(error));
            sealed::from_filled(filled, PolicyOutput::Neutral, reason, Note::Plain)
        }
    }
}

/// The error a report the plan does not allow becomes: the cover drew
/// something the policy did not decide, so the frame is neutral.
const COVER_REPORT_REFUSED: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Retry,
};

/// The policy a frame the cover drew under `input`'s plan is sealed with,
/// and its note: the plan's as planned; the solid whole-frame cover for a
/// freeze plan the cover could not honour; the plan's, standing, for a
/// `Covered` or `Holding` plan that asked to stand; the plan's, with a mask
/// blurred, for a `Covered` or `Holding` plan with a `Mask` region; the
/// plan's, with a region left undrawn, for a `Covered` or `Holding` plan
/// with a `Mask` or `Blur` region and [`CoverInput::masks_from_model`]; an
/// error for any other report. The only relabelling is freeze to solid, so
/// the one state machine still decides every frame; a note relabels
/// nothing.
fn policy_drawn(input: &CoverInput<'_>, drawn: Drawn) -> Result<(PolicyOutput, Note), StageError> {
    const FREEZE: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    const SOLID: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);
    let plan = input.plan;
    let planned = plan.policy();
    let covering = matches!(planned, PolicyOutput::Covered | PolicyOutput::Holding);
    let stand = plan.stand().is_some();
    let regions = plan.regions().iter();
    let masks = regions
        .clone()
        .any(|r| matches!(r.draw(), RegionDraw::Mask(_)));
    let blurs = regions.clone().any(|r| r.draw() == RegionDraw::Blur);
    match (drawn, planned) {
        (Drawn::AsPlanned, _) => Ok((planned, Note::Plain)),
        (Drawn::SolidInstead, FREEZE) => Ok((SOLID, Note::Plain)),
        (Drawn::Stood { undrawn }, _) if covering && stand => {
            Ok((planned, Note::Stood { undrawn }))
        }
        (Drawn::BlurredInsteadOfMask, _) if covering && masks => {
            Ok((planned, Note::BlurredInsteadOfMask))
        }
        (Drawn::LeftUndrawn, _) if covering && (masks || blurs) && input.masks_from_model() => {
            Ok((planned, Note::LeftUndrawn))
        }
        (
            Drawn::SolidInstead
            | Drawn::Stood { .. }
            | Drawn::BlurredInsteadOfMask
            | Drawn::LeftUndrawn,
            _,
        ) => Err(COVER_REPORT_REFUSED),
    }
}

// No test here tries to build an `OutputFrame` or a `Published` outside
// `sealed`: the compiler rejects it (E0451 "field `frame` of struct
// `OutputFrame` is private" for a literal, through an alias, a turbofish or a
// macro alike), and `#![forbid(unsafe_code)]` rejects a transmute.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::cover::StandRequest;
    use crate::cover::{CoverPlan, CoverRegion};
    use crate::error::{Recovery, Stage, StageError};
    use crate::frame::{
        CaptureGeneration, CaptureTime, CapturedFrame, FrameBuffer, FrameSize, PixelFormat,
        plane_geometry,
    };
    use crate::geometry::PixelRect;
    use crate::pose::FacePose;
    use crate::signal::{FaceLostSetting, PolicyOutput};
    use crate::test_support::{FakeCover, fake_plan, fake_plan_standing, fixed_generation};
    use crate::track::{FaceLandmarks, FaceTrack, LandmarkPoint, Observation, TrackId};
    use proptest::prelude::*;
    use std::time::Duration;

    const PADDING: usize = 6;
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

    fn at(millis: u64) -> CaptureTime {
        CaptureTime::from_duration(Duration::from_millis(millis))
    }

    fn config() -> PolicyConfig {
        PolicyConfig::default()
    }

    fn rect(x: i32, y: i32, width: u32, height: u32) -> PixelRect {
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    /// A buffer whose stride is the row plus `PADDING` bytes.
    fn padded(size: FrameSize) -> FrameBuffer {
        let stride = plane_geometry(PixelFormat::Bgra8, size).unwrap().0 + PADDING;
        FrameBuffer::with_strides(PixelFormat::Bgra8, size, stride).unwrap()
    }

    /// Every byte, padding included, takes a value in 0x11..=0x17, none of
    /// which is a neutral, marker or scratch byte.
    fn is_picture_byte(byte: u8) -> bool {
        (0x11..=0x17).contains(&byte)
    }

    fn fill(buffer: &mut FrameBuffer, value: impl Fn(usize) -> u8) {
        for (i, byte) in buffer.frame_mut().plane_mut().0.iter_mut().enumerate() {
            *byte = value(i);
        }
    }

    fn picture(size: FrameSize) -> FrameBuffer {
        let mut buffer = padded(size);
        fill(&mut buffer, |i| 0x11 + (i % 7) as u8);
        buffer
    }

    fn lend(buffer: &mut FrameBuffer) -> OutputLoan<'_> {
        OutputLoan::new(buffer.frame_mut())
    }

    /// An input picture and an output slot that still holds a stale picture,
    /// as a recycled transport slot may.
    struct Fixture {
        input: FrameBuffer,
        slot: FrameBuffer,
    }

    impl Fixture {
        fn new() -> Fixture {
            Fixture {
                input: picture(frame_size()),
                slot: picture(frame_size()),
            }
        }
    }

    fn plan_for(frame: &Frame<'_>, policy: PolicyOutput) -> CoverPlan {
        let mut plan = CoverPlan::new();
        plan.begin(frame.stamp(), policy);
        assert!(plan.push(CoverRegion::new(rect(1, 1, 2, 2), None, None).unwrap()));
        plan
    }

    /// (offset, stride, byte) for every byte of the output's plane.
    fn bytes_of<'b>(output: &'b OutputFrame<'_>) -> impl Iterator<Item = (usize, usize, u8)> + 'b {
        let (bytes, stride) = output.plane();
        bytes
            .iter()
            .enumerate()
            .map(move |(offset, byte)| (offset, stride, *byte))
    }

    /// The neutral byte at `offset` of a plane with `stride`: the BGRA
    /// pattern restarts at each row start, padding and short tail included.
    fn neutral_byte(offset: usize, stride: usize) -> u8 {
        BGRA_NEUTRAL[(offset % stride) % 4]
    }

    fn assert_neutral(output: &OutputFrame<'_>) {
        for (offset, stride, byte) in bytes_of(output) {
            assert_eq!(
                byte,
                neutral_byte(offset, stride),
                "byte {offset} is not neutral"
            );
        }
    }

    /// What `FakeCover::marker` leaves: 0x5A, except an opaque alpha byte in
    /// every pixel.
    fn assert_marker(output: &OutputFrame<'_>) {
        let row = plane_geometry(PixelFormat::Bgra8, output.size()).unwrap().0;
        for (offset, stride, byte) in bytes_of(output) {
            let column = offset % stride;
            let expected = if column < row && column % 4 == 3 {
                0xFF
            } else {
                0x5A
            };
            assert_eq!(byte, expected, "byte {offset}");
        }
    }

    /// A plane pre-filled with 0x33, which is not in the neutral pattern:
    /// its stride is the row plus `stride_extra`, and its length the minimum
    /// for its rows plus `tail`.
    fn stale_plane(size: FrameSize, (stride_extra, tail): (usize, usize)) -> (Vec<u8>, usize) {
        let (row, rows) = plane_geometry(PixelFormat::Bgra8, size).unwrap();
        let stride = row + stride_extra;
        (vec![0x33; stride * (rows - 1) + row + tail], stride)
    }

    proptest! {
        #[test]
        fn neutral_fill_leaves_no_byte_unwritten_for_any_accepted_layout(
            width in 1_u32..=16, height in 1_u32..=16, layout in (0_usize..6, 0_usize..6),
        ) {
            let size = size(width, height);
            let (mut bytes, stride) = stale_plane(size, layout);
            let view = FrameMut::new(PixelFormat::Bgra8, size, (&mut bytes, stride)).unwrap();
            let output = OutputFrame::neutral(OutputLoan::new(view));
            for (offset, stride, byte) in bytes_of(&output) {
                prop_assert_eq!(byte, neutral_byte(offset, stride), "byte {}", offset);
            }
        }

        #[test]
        fn ranges_overlap_agrees_with_a_byte_scan(
            a in 0_usize..8, b in 0_usize..8, c in 0_usize..8, d in 0_usize..8,
        ) {
            let (first, second) = (a.min(b)..a.max(b), c.min(d)..c.max(d));
            let scanned = first.clone().any(|byte| second.contains(&byte));
            prop_assert_eq!(ranges_overlap(first, second), scanned);
        }
    }

    #[test]
    fn adjacent_or_empty_ranges_do_not_overlap() {
        assert!(!ranges_overlap(0..2, 2..4));
        assert!(!ranges_overlap(2..4, 0..2));
        assert!(!ranges_overlap(3..3, 0..8));
        assert!(!ranges_overlap(0..8, 3..3));
        assert!(ranges_overlap(0..3, 2..5));
        assert!(ranges_overlap(2..5, 0..3));
    }

    #[test]
    fn neutral_fill_is_the_formats_neutral_pattern() {
        let mut bgra = FrameBuffer::new(PixelFormat::Bgra8, size(2, 2)).unwrap();
        fill(&mut bgra, |_| 0x11);
        let bgra = OutputFrame::neutral(lend(&mut bgra));
        assert_eq!(bgra.plane().0, &BGRA_NEUTRAL.repeat(4)[..]);
    }

    #[test]
    fn neutral_fill_of_bgra_padding_with_a_stride_not_a_multiple_of_four() {
        let mut slot = picture(frame_size());
        let output = OutputFrame::neutral(lend(&mut slot));
        let (bytes, stride) = output.plane();
        assert_ne!(stride % 4, 0);
        for (offset, byte) in bytes.iter().enumerate() {
            assert_eq!(*byte, BGRA_NEUTRAL[(offset % stride) % 4], "byte {offset}");
        }
    }

    #[test]
    fn neutral_without_input_overwrites_every_byte_of_the_buffer() {
        let mut slot = picture(frame_size());
        let output = OutputFrame::neutral(lend(&mut slot));
        assert_neutral(&output);
        assert!(output.is_neutral());
        assert_eq!(output.fallback(), None);
    }

    #[test]
    fn compose_wraps_what_the_cover_wrote_when_it_succeeds() {
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = FakeCover::marker();
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut f.slot));
        assert_marker(&output);
        assert_eq!(
            (output.policy(), output.fallback()),
            (PolicyOutput::Covered, None)
        );
        assert!(!output.is_neutral());
        assert_eq!(cover.calls(), 1);
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_cover_errors() {
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = FakeCover::failing(ERROR);
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut f.slot));
        assert_neutral(&output);
        assert_eq!(cover.calls(), 1);
    }

    #[test]
    fn compose_leaves_no_input_pixel_when_cover_fails_after_writing_part_of_the_output() {
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = FakeCover::partial_then_failing(ERROR);
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut f.slot));
        assert_neutral(&output);
        assert_eq!(output.fallback(), Some(Fallback::CoverFailed(ERROR)));
    }

    /// Composes the input frame `(sequence, time)` with a plan prepared by
    /// `plan`, expecting the neutral frame for `reason` without the cover
    /// being called.
    fn assert_refused(
        plan: impl Fn(&Frame<'_>) -> CoverPlan,
        slot_size: FrameSize,
        (sequence, time): (u64, CaptureTime),
        reason: Fallback,
    ) {
        let input = picture(frame_size());
        let mut slot = picture(slot_size);
        let frame = input.frame(generation(), sequence, time);
        let plan = plan(&frame);
        let mut cover = FakeCover::marker();
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut slot));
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
            (0, at(0)),
            Fallback::NeutralPolicy,
        );
    }

    #[test]
    fn compose_sends_the_neutral_frame_for_a_plan_never_plan_for() {
        assert_refused(
            |_| CoverPlan::new(),
            frame_size(),
            (0, at(0)),
            Fallback::PlanNeverBegun,
        );
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_input_and_output_sizes_differ() {
        assert_refused(
            |f| plan_for(f, PolicyOutput::Covered),
            size(8, 4),
            (0, at(0)),
            Fallback::SizeMismatch,
        );
    }

    #[test]
    fn compose_reports_plan_never_begun_before_a_size_mismatch() {
        assert_refused(
            |_| CoverPlan::new(),
            size(8, 4),
            (0, at(0)),
            Fallback::PlanNeverBegun,
        );
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_the_plan_was_made_for_another_frame_size() {
        let other = picture(size(8, 4));
        let plan = |f: &Frame<'_>| {
            let stamp = other.frame(f.generation(), f.sequence(), f.time());
            plan_for(&stamp, PolicyOutput::Covered)
        };
        assert_refused(
            plan,
            frame_size(),
            (0, at(0)),
            Fallback::PlanForAnotherFrame,
        );
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_the_plan_comes_from_another_capture_generation() {
        let other = picture(frame_size());
        let plan = |f: &Frame<'_>| {
            let stamp = other.frame(fixed_generation(2), f.sequence(), f.time());
            plan_for(&stamp, PolicyOutput::Covered)
        };
        assert_refused(
            plan,
            frame_size(),
            (0, at(0)),
            Fallback::PlanForAnotherFrame,
        );
    }

    /// A plan for frame `sequence` of `generation()`, captured at `time`.
    fn plan_at(sequence: u64, time: CaptureTime) -> impl Fn(&Frame<'_>) -> CoverPlan {
        let other = picture(frame_size());
        move |f: &Frame<'_>| {
            let stamp = other.frame(f.generation(), sequence, time);
            plan_for(&stamp, PolicyOutput::Covered)
        }
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_the_plan_is_older_than_the_limit() {
        assert_refused(
            plan_at(0, at(0)),
            frame_size(),
            (1, at(501)),
            Fallback::PlanTooOld,
        );
    }

    #[test]
    fn compose_refuses_a_plan_from_a_later_frame() {
        assert_refused(
            plan_at(5, at(0)),
            frame_size(),
            (4, at(100)),
            Fallback::PlanFromTheFuture,
        );
    }

    #[test]
    fn compose_refuses_a_plan_captured_after_the_input() {
        assert_refused(
            plan_at(3, at(200)),
            frame_size(),
            (3, at(100)),
            Fallback::PlanFromTheFuture,
        );
    }

    /// The fallback of composing input frame `sequence`, captured `age`
    /// after a `Covered` plan for frame 0 at time zero.
    fn fallback_at_age(sequence: u64, age: Duration) -> Option<Fallback> {
        let mut f = Fixture::new();
        let plan = plan_for(
            &f.input.frame(generation(), 0, at(0)),
            PolicyOutput::Covered,
        );
        let input = f
            .input
            .frame(generation(), sequence, CaptureTime::from_duration(age));
        let mut cover = FakeCover::marker();
        compose(input, &plan, &config(), &mut cover, lend(&mut f.slot)).fallback()
    }

    #[test]
    fn a_plan_older_than_the_limit_is_refused_whatever_the_frame_rate() {
        let limit = config().max_plan_age();
        // Frame rates in tenths of a frame per second: 5, 7.7, 15, 30, 60.
        for tenths in [50_u64, 77, 150, 300, 600] {
            for sequence in 0..=40_u64 {
                let age = Duration::from_nanos(sequence * 10_000_000_000 / tenths);
                let expected = (age > limit).then_some(Fallback::PlanTooOld);
                assert_eq!(
                    fallback_at_age(sequence, age),
                    expected,
                    "{tenths} tenths of a frame per second, frame {sequence} at {age:?}"
                );
            }
        }
    }

    #[test]
    fn a_plan_exactly_at_the_age_limit_is_applied() {
        let limit = config().max_plan_age();
        assert_eq!(fallback_at_age(1, limit), None);
        assert_eq!(
            fallback_at_age(1, limit + Duration::from_nanos(1)),
            Some(Fallback::PlanTooOld)
        );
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
            (0, at(0)),
            Fallback::NoRegions,
        );
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_a_holding_policy_has_no_regions() {
        assert_refused(
            |f| without_regions(f, PolicyOutput::Holding),
            frame_size(),
            (0, at(0)),
            Fallback::NoRegions,
        );
    }

    #[test]
    fn compose_sends_the_neutral_frame_when_every_region_lies_outside_the_frame() {
        let plan = |f: &Frame<'_>| {
            let mut plan = without_regions(f, PolicyOutput::Covered);
            assert!(!plan.push(CoverRegion::new(rect(100, 100, 2, 2), None, None).unwrap()));
            assert!(!plan.push(CoverRegion::new(rect(-4, 0, 4, 2), None, None).unwrap()));
            plan
        };
        assert_refused(plan, frame_size(), (0, at(0)), Fallback::NoRegions);
    }

    /// Composes with a plan that has no regions under `policy`, expecting the
    /// cover to be called and its output kept.
    fn assert_cover_called_without_regions(policy: PolicyOutput) {
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let plan = without_regions(&frame, policy);
        let mut cover = FakeCover::marker();
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut f.slot));
        assert_eq!((output.policy(), output.fallback()), (policy, None));
        assert!(!output.is_neutral());
        assert_marker(&output);
        assert_eq!(cover.calls(), 1);
    }

    #[test]
    fn compose_calls_cover_for_every_face_not_found_setting() {
        for setting in [
            FaceLostSetting::StrongBlur,
            FaceLostSetting::WholeFrameCover,
            FaceLostSetting::ShowAsIs,
            FaceLostSetting::Freeze,
        ] {
            assert_cover_called_without_regions(PolicyOutput::FaceNotFound(setting));
        }
    }

    #[test]
    fn compose_calls_cover_for_no_person() {
        assert_cover_called_without_regions(PolicyOutput::NoPerson);
    }

    const FREEZE: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    const SOLID: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);

    /// The marker cover, which then says it drew the solid cover when
    /// `reports` and returns `result`.
    struct Reports {
        reports: bool,
        result: Result<(), StageError>,
    }

    impl Cover for Reports {
        fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError> {
            FakeCover::marker().cover(input, out)?;
            if self.reports {
                input.drew_solid_instead();
            }
            self.result
        }
    }

    /// The policy and fallback `compose` seals for a plan of `policy` (with
    /// one region) and the cover `Reports { reports, result }`, and whether
    /// the frame holds the marker (else it must be neutral).
    fn sealed(
        policy: PolicyOutput,
        reports: bool,
        result: Result<(), StageError>,
    ) -> (PolicyOutput, Option<Fallback>, bool) {
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let plan = plan_for(&frame, policy);
        let mut cover = Reports { reports, result };
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut f.slot));
        let marked = !output.is_neutral();
        if marked {
            assert_marker(&output);
        } else {
            assert_neutral(&output);
        }
        (output.policy(), output.fallback(), marked)
    }

    /// What `compose` answers when a cover claims the solid cover for a
    /// plan that did not ask for the freeze.
    const CLAIMED: Fallback = Fallback::CoverFailed(StageError {
        stage: Stage::Render,
        recovery: Recovery::Retry,
    });

    #[test]
    fn compose_reports_solid_when_the_cover_fell_back_under_the_freeze() {
        assert_eq!(sealed(FREEZE, true, Ok(())), (SOLID, None, true));
        assert_eq!(sealed(FREEZE, false, Ok(())), (FREEZE, None, true));
    }

    #[test]
    fn compose_goes_neutral_when_a_cover_claims_solid_for_another_plan() {
        for policy in [
            PolicyOutput::Covered,
            PolicyOutput::Holding,
            PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur),
            PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs),
            PolicyOutput::NoPerson,
            SOLID,
        ] {
            let expected = (PolicyOutput::Neutral, Some(CLAIMED), false);
            assert_eq!(sealed(policy, true, Ok(())), expected, "{policy:?}");
        }
    }

    #[test]
    fn a_cover_that_reports_solid_and_then_fails_is_neutral() {
        let expected = (
            PolicyOutput::Neutral,
            Some(Fallback::CoverFailed(ERROR)),
            false,
        );
        assert_eq!(sealed(FREEZE, true, Err(ERROR)), expected);
        assert_eq!(sealed(PolicyOutput::Covered, true, Err(ERROR)), expected);
    }

    fn any_policy() -> impl Strategy<Value = PolicyOutput> {
        use FaceLostSetting::{Freeze, ShowAsIs, StrongBlur, WholeFrameCover};
        prop::sample::select(vec![
            PolicyOutput::Covered,
            PolicyOutput::Holding,
            PolicyOutput::FaceNotFound(StrongBlur),
            PolicyOutput::FaceNotFound(WholeFrameCover),
            PolicyOutput::FaceNotFound(ShowAsIs),
            PolicyOutput::FaceNotFound(Freeze),
            PolicyOutput::NoPerson,
            PolicyOutput::Neutral,
        ])
    }

    proptest! {
        #[test]
        fn the_sealed_policy_is_the_plans_or_solid_for_a_freeze_or_neutral(
            policy in any_policy(), reports in any::<bool>(), fails in any::<bool>(),
        ) {
            let result = if fails { Err(ERROR) } else { Ok(()) };
            let (sealed, fallback, marked) = sealed(policy, reports, result);
            let allowed = sealed == policy
                || (policy == FREEZE && sealed == SOLID)
                || sealed == PolicyOutput::Neutral;
            prop_assert!(allowed, "{policy:?} sealed as {sealed:?}");
            prop_assert_eq!(sealed == PolicyOutput::Neutral, fallback.is_some());
            prop_assert_eq!(marked, sealed != PolicyOutput::Neutral);
            if reports && sealed != PolicyOutput::Neutral {
                prop_assert_eq!((policy, sealed), (FREEZE, SOLID));
            }
            if !reports && !fails && policy != PolicyOutput::Neutral {
                prop_assert_eq!(sealed, policy);
            }
        }
    }

    /// The marker cover, which then reports what `reports` lists.
    struct Standing {
        solid: bool,
        stood: bool,
    }

    impl Cover for Standing {
        fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError> {
            FakeCover::marker().cover(input, out)?;
            if self.solid {
                input.drew_solid_instead();
            }
            if self.stood {
                input.stood();
            }
            Ok(())
        }
    }

    /// What `compose` seals for a plan of `policy` with one region, with a
    /// stand request when `stand`, and the cover `Standing`: the policy,
    /// the fallback, `stood()`, and whether the marker was kept (else the
    /// frame must be neutral).
    fn sealed_standing(
        policy: PolicyOutput,
        stand: bool,
        cover: Standing,
    ) -> (PolicyOutput, Option<Fallback>, bool, bool) {
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let region = CoverRegion::new(rect(1, 1, 2, 2), None, None).unwrap();
        let plan = if stand {
            fake_plan_standing(frame.stamp(), policy, &[region], at(0))
        } else {
            fake_plan(frame.stamp(), policy, &[region])
        };
        let mut cover = cover;
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut f.slot));
        let marked = !output.is_neutral();
        if marked {
            assert_marker(&output);
        } else {
            assert_neutral(&output);
            assert!(!output.stood());
        }
        (output.policy(), output.fallback(), output.stood(), marked)
    }

    const STOOD: Standing = Standing {
        solid: false,
        stood: true,
    };
    const QUIET: Standing = Standing {
        solid: false,
        stood: false,
    };
    const BOTH: Standing = Standing {
        solid: true,
        stood: true,
    };

    fn every_policy() -> [PolicyOutput; 8] {
        use FaceLostSetting::{Freeze, ShowAsIs, StrongBlur, WholeFrameCover};
        [
            PolicyOutput::Covered,
            PolicyOutput::Holding,
            PolicyOutput::FaceNotFound(StrongBlur),
            PolicyOutput::FaceNotFound(WholeFrameCover),
            PolicyOutput::FaceNotFound(ShowAsIs),
            PolicyOutput::FaceNotFound(Freeze),
            PolicyOutput::NoPerson,
            PolicyOutput::Neutral,
        ]
    }

    #[test]
    fn stood_is_sealed_only_for_a_plan_that_asked_to_stand() {
        for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
            let expected = (policy, None, true, true);
            assert_eq!(sealed_standing(policy, true, STOOD), expected, "{policy:?}");
        }
        for policy in every_policy() {
            for stand in [false, true] {
                let (_, _, stood, _) = sealed_standing(policy, stand, STOOD);
                let asked =
                    stand && matches!(policy, PolicyOutput::Covered | PolicyOutput::Holding);
                assert_eq!(stood, asked, "{policy:?}, request {stand}");
            }
        }
    }

    #[test]
    fn a_stand_request_drawn_as_planned_is_sealed_live_and_not_stood() {
        for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
            let expected = (policy, None, false, true);
            assert_eq!(sealed_standing(policy, true, QUIET), expected, "{policy:?}");
        }
    }

    #[test]
    fn stood_without_a_request_is_neutral() {
        for policy in every_policy() {
            let expected = (PolicyOutput::Neutral, Some(CLAIMED), false, false);
            let expected = if policy == PolicyOutput::Neutral {
                (
                    PolicyOutput::Neutral,
                    Some(Fallback::NeutralPolicy),
                    false,
                    false,
                )
            } else {
                expected
            };
            assert_eq!(
                sealed_standing(policy, false, STOOD),
                expected,
                "{policy:?}"
            );
        }
    }

    #[test]
    fn stood_under_a_request_on_another_policy_is_neutral() {
        for policy in every_policy() {
            if matches!(
                policy,
                PolicyOutput::Covered | PolicyOutput::Holding | PolicyOutput::Neutral
            ) {
                continue;
            }
            let expected = (PolicyOutput::Neutral, Some(CLAIMED), false, false);
            assert_eq!(sealed_standing(policy, true, STOOD), expected, "{policy:?}");
        }
    }

    #[test]
    fn two_different_reports_are_neutral() {
        let expected = (PolicyOutput::Neutral, Some(CLAIMED), false, false);
        for (policy, stand) in [
            (PolicyOutput::Covered, true),
            (PolicyOutput::Holding, true),
            (FREEZE, false),
            (FREEZE, true),
        ] {
            let got = sealed_standing(policy, stand, BOTH);
            assert_eq!(got, expected, "{policy:?}, request {stand}");
        }
    }

    #[test]
    fn begin_clears_a_stand_request() {
        let f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let mut plan = plan_for(&frame, PolicyOutput::Covered);
        let request = StandRequest { not_before: at(0) };
        plan.request_stand(request);
        assert_eq!(plan.stand(), Some(request));
        plan.begin(frame.stamp(), PolicyOutput::Covered);
        assert_eq!(plan.stand(), None);
    }

    #[test]
    fn cover_input_exposes_the_plans_stand_request() {
        let f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let region = CoverRegion::new(rect(1, 1, 2, 2), None, None).unwrap();
        let standing = fake_plan_standing(frame.stamp(), PolicyOutput::Covered, &[region], at(7));
        let input = CoverInput::new(frame, &standing);
        assert_eq!(input.stand(), Some(StandRequest { not_before: at(7) }));
        let live = fake_plan(frame.stamp(), PolicyOutput::Covered, &[region]);
        assert_eq!(CoverInput::new(frame, &live).stand(), None);
    }

    #[test]
    fn compose_with_a_standing_cover_seals_the_plans_policy_and_stood() {
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let region = CoverRegion::new(rect(1, 1, 2, 2), None, None).unwrap();
        let plan = fake_plan_standing(frame.stamp(), PolicyOutput::Holding, &[region], at(0));
        let mut cover = STOOD;
        let loan = lend(&mut f.slot);
        let id = loan.id();
        let output = compose(frame, &plan, &config(), &mut cover, loan);
        assert_eq!(
            (output.policy(), output.stood()),
            (PolicyOutput::Holding, true)
        );
        assert_marker(&output);
        let published = output.publish(id).unwrap();
        assert_eq!(
            (published.policy(), published.stood()),
            (PolicyOutput::Holding, true)
        );
        // The neutral frame never stood.
        assert!(!OutputFrame::neutral(lend(&mut f.slot)).stood());
    }

    /// The marker cover, which says it blurred a mask (twice, as a cover
    /// with two blurred masks does) and then reports what it lists.
    #[derive(Clone, Copy)]
    struct BlursAMask {
        solid: bool,
        stood: bool,
    }

    impl Cover for BlursAMask {
        fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError> {
            FakeCover::marker().cover(input, out)?;
            input.blurred_instead_of_mask();
            input.blurred_instead_of_mask();
            if self.solid {
                input.drew_solid_instead();
            }
            if self.stood {
                input.stood();
            }
            Ok(())
        }
    }

    const BLURRED: BlursAMask = BlursAMask {
        solid: false,
        stood: false,
    };

    /// What `compose` seals for a plan of `policy` with one `Mask` region,
    /// with a stand request when `stand`, and `cover`: the policy, the
    /// fallback, `stood()`, `blurred_instead_of_mask()`, and whether the
    /// marker was kept (else the frame must be neutral).
    fn sealed_blurred(
        policy: PolicyOutput,
        stand: bool,
        cover: BlursAMask,
    ) -> (PolicyOutput, Option<Fallback>, bool, bool, bool) {
        sealed_blurred_over(masked_region(Slot::First), policy, stand, cover)
    }

    /// As `sealed_blurred`, with `region` as the plan's one region.
    fn sealed_blurred_over(
        region: CoverRegion,
        policy: PolicyOutput,
        stand: bool,
        mut cover: BlursAMask,
    ) -> (PolicyOutput, Option<Fallback>, bool, bool, bool) {
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let plan = if stand {
            fake_plan_standing(frame.stamp(), policy, &[region], at(0))
        } else {
            fake_plan(frame.stamp(), policy, &[region])
        };
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut f.slot));
        let marked = !output.is_neutral();
        if marked {
            assert_marker(&output);
        } else {
            assert_neutral(&output);
        }
        let flags = (output.stood(), output.blurred_instead_of_mask());
        (output.policy(), output.fallback(), flags.0, flags.1, marked)
    }

    fn masked_region(slot: Slot) -> CoverRegion {
        let draw = crate::cover::RegionDraw::Mask(slot);
        CoverRegion::new(rect(1, 1, 2, 2), None, None)
            .unwrap()
            .with_draw(draw)
    }

    #[test]
    fn compose_seals_blurred_instead_of_mask() {
        for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
            for stand in [false, true] {
                let expected = (policy, None, false, true, true);
                let got = sealed_blurred(policy, stand, BLURRED);
                assert_eq!(got, expected, "{policy:?}, request {stand}");
            }
        }
        // A frame drawn without the report, and the neutral frame, say no.
        let quiet = sealed_standing(PolicyOutput::Covered, false, QUIET);
        assert_eq!(quiet, (PolicyOutput::Covered, None, false, true));
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut quiet = QUIET;
        let output = compose(frame, &plan, &config(), &mut quiet, lend(&mut f.slot));
        assert!(!output.blurred_instead_of_mask());
        assert!(!OutputFrame::neutral(lend(&mut f.slot)).blurred_instead_of_mask());
    }

    #[test]
    fn compose_refuses_blurred_instead_of_mask_under_another_plan_or_with_another_report() {
        let refused = (PolicyOutput::Neutral, Some(CLAIMED), false, false, false);
        for policy in every_policy() {
            if matches!(
                policy,
                PolicyOutput::Covered | PolicyOutput::Holding | PolicyOutput::Neutral
            ) {
                continue;
            }
            assert_eq!(
                sealed_blurred(policy, false, BLURRED),
                refused,
                "{policy:?}"
            );
        }
        let stood = BlursAMask {
            solid: false,
            stood: true,
        };
        let solid = BlursAMask {
            solid: true,
            stood: false,
        };
        for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
            assert_eq!(sealed_blurred(policy, true, stood), refused, "{policy:?}");
            assert_eq!(sealed_blurred(policy, false, solid), refused, "{policy:?}");
        }
        assert_eq!(sealed_blurred(FREEZE, false, solid), refused);
        // A covering plan with no `Mask` region has no mask to blur instead.
        let plain = CoverRegion::new(rect(1, 1, 2, 2), None, None).unwrap();
        let blur = plain.with_draw(crate::cover::RegionDraw::Blur);
        for region in [plain, blur] {
            for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
                let got = sealed_blurred_over(region, policy, false, BLURRED);
                assert_eq!(got, refused, "{policy:?}, {region:?}");
            }
        }
    }

    #[test]
    fn a_cover_forgets_nothing_by_default() {
        let mut cover = FakeCover::marker();
        cover.forget_mask_poses();
        cover.forget_mask_poses();
        assert_eq!(cover.calls(), 0);
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut f.slot));
        assert_eq!(output.policy(), PolicyOutput::Covered);
        assert_marker(&output);
    }

    /// A pose whose every number is written out, so `Debug` output can be
    /// searched for it.
    fn pose() -> FacePose {
        let about_z = [[0.6, -0.8, 0.0], [0.8, 0.6, 0.0], [0.0, 0.0, 1.0]];
        FacePose::new(about_z, [12.5, 37.25, -61.75], 1.875).unwrap()
    }

    /// A `Covered` plan for `frame` with a `Mask` region and a pose for
    /// `Slot::Second` only.
    fn plan_with_a_pose(frame: &Frame<'_>) -> CoverPlan {
        let region = masked_region(Slot::Second);
        let mut plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[region]);
        crate::test_support::set_mask_pose(&mut plan, Slot::Second, pose());
        plan
    }

    #[test]
    fn cover_input_gives_the_pose_for_its_own_frame_only() {
        let f = Fixture::new();
        let frame = f.input.frame(generation(), 5, at(50));
        let plan = plan_with_a_pose(&frame);
        let input = CoverInput::new(frame, &plan);
        assert!(input.mask_pose(Slot::Second) == Some(pose()));
        assert!(input.mask_pose(Slot::First).is_none());
    }

    #[test]
    fn cover_input_gives_no_pose_for_another_frame() {
        let mut f = Fixture::new();
        let planned = f.input.frame(generation(), 5, at(50));
        let plan = plan_with_a_pose(&planned);
        // A later frame of the same generation within `max_plan_age`, which
        // `compose` accepts: the late or next frame drawn under this plan.
        let later = f.input.frame(generation(), 6, at(83));
        assert!(refusal(&later, &plan, &config(), &f.slot.frame_mut()).is_none());
        // The same sequence at another capture time.
        let retimed = f.input.frame(generation(), 5, at(60));
        // Another capture generation.
        let other_generation = f.input.frame(fixed_generation(2), 5, at(50));
        // Another size.
        let small = picture(size(4, 4));
        let resized = small.frame(generation(), 5, at(50));
        for (case, frame) in [
            ("later", later),
            ("retimed", retimed),
            ("other generation", other_generation),
            ("resized", resized),
        ] {
            let input = CoverInput::new(frame, &plan);
            assert!(input.mask_pose(Slot::Second).is_none(), "{case}");
        }
    }

    #[test]
    fn cover_input_gives_the_light_for_its_own_frame_only() {
        let mut f = Fixture::new();
        let planned = f.input.frame(generation(), 5, at(50));
        let mut plan = plan_with_a_pose(&planned);
        crate::test_support::set_mask_light(&mut plan, -0.125);
        assert_eq!(CoverInput::new(planned, &plan).mask_light(), -0.125);
        let later = f.input.frame(generation(), 6, at(83));
        assert!(refusal(&later, &plan, &config(), &f.slot.frame_mut()).is_none());
        let other_generation = f.input.frame(fixed_generation(2), 5, at(50));
        for frame in [later, other_generation] {
            assert_eq!(CoverInput::new(frame, &plan).mask_light(), 0.0);
        }
    }

    #[test]
    fn a_late_plan_gives_no_light() {
        let mut f = Fixture::new();
        let planned = f.input.frame(generation(), 5, at(50));
        let mut plan = plan_with_a_pose(&planned);
        crate::test_support::set_mask_light(&mut plan, 0.25);
        let late = f.input.frame(generation(), 7, at(116));
        assert!(refusal(&late, &plan, &config(), &f.slot.frame_mut()).is_none());
        assert_eq!(CoverInput::new(late, &plan).mask_light(), 0.0);
    }

    #[test]
    fn cover_input_debug_prints_no_pose() {
        let f = Fixture::new();
        let frame = f.input.frame(generation(), 5, at(50));
        let plan = plan_with_a_pose(&frame);
        let input = CoverInput::new(frame, &plan);
        let printed = format!("{input:?} {input:#?}");
        for number in ["12.5", "37.25", "61.75", "1.875", "0.6", "0.8", "FacePose"] {
            assert!(!printed.contains(number), "{number} in {printed}");
        }
    }

    #[test]
    fn a_cover_that_writes_nothing_sends_the_neutral_frame() {
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = FakeCover::writes_nothing();
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut f.slot));
        // Every byte, stride padding included.
        assert_neutral(&output);
    }

    #[test]
    fn a_cover_that_writes_to_its_own_buffer_sends_the_neutral_frame() {
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = FakeCover::writes_elsewhere();
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut f.slot));
        for (offset, _, byte) in bytes_of(&output) {
            assert!(
                !is_picture_byte(byte) && byte != 0xC3,
                "byte {offset} is {byte:#04x}"
            );
        }
        assert_neutral(&output);
    }

    #[test]
    fn output_frame_reports_neutral_policy_and_the_reason_after_a_cover_error() {
        let mut f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = FakeCover::failing(ERROR);
        let output = compose(frame, &plan, &config(), &mut cover, lend(&mut f.slot));
        assert!(output.is_neutral());
        assert_eq!(output.policy(), PolicyOutput::Neutral);
        assert_eq!(output.fallback(), Some(Fallback::CoverFailed(ERROR)));
    }

    #[test]
    fn publish_refuses_a_frame_from_another_slot() {
        let input = picture(frame_size());
        let (mut a, mut b) = (picture(frame_size()), picture(frame_size()));
        let frame = input.frame(generation(), 0, at(0));
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let id_a = lend(&mut a).id();
        let compose_into_b = |b: &mut FrameBuffer| {
            let loan = lend(b);
            let id_b = loan.id();
            let output = compose(frame, &plan, &config(), &mut FakeCover::marker(), loan);
            (id_b, output.publish(id_a).err())
        };
        let (id_b, refused) = compose_into_b(&mut b);
        assert_ne!(id_a, id_b);
        assert_eq!(refused, Some(WrongSlot));

        let output = compose(
            frame,
            &plan,
            &config(),
            &mut FakeCover::marker(),
            lend(&mut b),
        );
        let published = output.publish(id_b).unwrap();
        assert_eq!(published.slot(), id_b);
        assert_eq!(
            SlotId::of(crate::frame::address_range(published.bytes())),
            id_b
        );
        assert_eq!(
            (published.policy(), published.fallback()),
            (PolicyOutput::Covered, None)
        );
    }

    #[test]
    fn rewriting_a_slot_restamps_it_before_any_write() {
        let mut slot = CapturedFrame::new(picture(frame_size()), generation(), 0, at(0));
        let plan = plan_for(&slot.frame(), PolicyOutput::Covered);
        // The view is dropped unwritten: the stamp must already be the new one.
        let _ = slot.rewrite(generation(), 1, at(600));
        assert_eq!((slot.stamp().sequence(), slot.stamp().time()), (1, at(600)));
        let mut out = picture(frame_size());
        let output = compose(
            slot.frame(),
            &plan,
            &config(),
            &mut FakeCover::marker(),
            lend(&mut out),
        );
        assert_eq!(output.fallback(), Some(Fallback::PlanTooOld));
    }

    #[test]
    fn dropping_an_output_loan_writes_nothing() {
        let mut slot = picture(frame_size());
        let before = slot.frame(generation(), 0, at(0)).plane().0.to_vec();
        {
            let _loan = lend(&mut slot);
        }
        // No fill and no commit on drop: the slot is as it was lent, and
        // without a `Published` the transport has nothing to push.
        assert_eq!(slot.frame(generation(), 0, at(0)).plane().0, &before[..]);
    }

    #[test]
    fn cross_thread_types_are_send() {
        fn send_and_sync<T: Send + Sync>() {}
        send_and_sync::<CapturedFrame>();
        send_and_sync::<CoverPlan>();
        send_and_sync::<OutputLoan<'static>>();
        send_and_sync::<OutputFrame<'static>>();
        send_and_sync::<Published<'static>>();
    }

    fn assert_none_contains(texts: &[String], needles: &[&str]) {
        for text in texts {
            for needle in needles {
                assert!(!text.contains(needle), "{needle:?} in {text}");
            }
        }
    }

    /// Writes its byte over every byte, alpha included, and succeeds.
    struct Paints(u8);

    impl Cover for Paints {
        fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
            out.plane_mut().0.fill(self.0);
            Ok(())
        }
    }

    #[test]
    fn frame_debug_prints_no_pixel_bytes() {
        let mut buffer = padded(frame_size());
        fill(&mut buffer, |_| 0xAB);
        let mut slot = padded(frame_size());
        fill(&mut slot, |_| 0xAB);
        let frame = buffer.frame(fixed_generation(2), 0, at(0));
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let input = CoverInput::new(frame, &plan);
        let mut texts = vec![
            format!("{frame:?}"),
            format!("{frame:#?}"),
            format!("{buffer:?}"),
            format!("{buffer:#?}"),
            format!("{input:?}"),
            format!("{input:#?}"),
        ];
        let loan = lend(&mut slot);
        texts.extend([format!("{loan:?}"), format!("{loan:#?}")]);
        let id = loan.id();
        let output = compose(frame, &plan, &config(), &mut Paints(0xAB), loan);
        texts.extend([format!("{output:?}"), format!("{output:#?}")]);
        let published = output.publish(id).unwrap();
        assert!(published.bytes().iter().all(|byte| *byte == 0xAB));
        texts.extend([format!("{published:?}"), format!("{published:#?}")]);
        let mut view_buffer = padded(frame_size());
        let view = view_buffer.frame_mut();
        texts.extend([format!("{view:?}"), format!("{view:#?}")]);
        let captured = CapturedFrame::new(buffer, fixed_generation(2), 0, at(0));
        texts.extend([format!("{captured:?}"), format!("{captured:#?}")]);
        assert_none_contains(&texts, &["171", "ab", "AB"]);
        // A slot prints no address, in decimal or in hex.
        let addresses = [id.start, id.end].map(|a| [a.to_string(), format!("{a:x}")]);
        let addresses: Vec<&str> = addresses.iter().flatten().map(String::as_str).collect();
        assert_none_contains(&[format!("{id:?}"), format!("{id:#?}")], &addresses);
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
        let region = CoverRegion::new(rect(1, 1, 2, 2), Some(TrackId(1)), Some(landmarks)).unwrap();
        let buffer = picture(frame_size());
        let frame = buffer.frame(fixed_generation(2), 0, at(0));
        let mut plan = CoverPlan::new();
        plan.begin(frame.stamp(), PolicyOutput::Covered);
        assert!(plan.push(region));
        let input = CoverInput::new(frame, &plan);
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

    /// Records whether the cover was given a matte, and writes the marker.
    #[derive(Default)]
    struct SeesMatte {
        saw: Option<bool>,
    }

    impl Cover for SeesMatte {
        fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError> {
            self.saw = Some(input.matte().is_some());
            FakeCover::marker().cover(input, out)
        }
    }

    /// A matte run on frame `sequence` of the test generation, captured at
    /// `millis`.
    fn matte_run_on(input: &FrameBuffer, sequence: u64, millis: u64) -> crate::matte::Matte {
        let mut matte = crate::matte::Matte::new(4, 3).unwrap();
        matte.alpha_mut().fill(255);
        matte.commit(input.frame(generation(), sequence, at(millis)).stamp());
        matte
    }

    /// Whether a cover drawing frame 5 + `d`, captured `millis` after frame
    /// 5, through `compose_with_matte` is given the matte run on frame 5.
    fn cover_sees_matte(d: u64, millis: u64) -> bool {
        let mut f = Fixture::new();
        let matte = matte_run_on(&f.input, 5, 165);
        let frame = f.input.frame(generation(), 5 + d, at(165 + millis));
        let plan = plan_for(&frame, PolicyOutput::Covered);
        let mut cover = SeesMatte::default();
        let slot = lend(&mut f.slot);
        compose_with_matte(frame, &plan, Some(&matte), &config(), &mut cover, slot);
        cover.saw.unwrap()
    }

    #[test]
    fn cover_input_gives_the_matte_only_within_the_rule() {
        assert!(cover_sees_matte(0, 0), "this frame's matte");
        assert!(cover_sees_matte(1, 600), "the frame before");
        assert!(cover_sees_matte(6, 198), "six frames, under 200 ms");
        assert!(!cover_sees_matte(2, 200), "at 200 ms");
        assert!(!cover_sees_matte(7, 7), "seven frames");
        let mut f = Fixture::new();
        let matte = matte_run_on(&f.input, 6, 198);
        let earlier = f.input.frame(generation(), 5, at(231));
        let plan = plan_for(&earlier, PolicyOutput::Covered);
        let input = CoverInput::with_matte(earlier, &plan, Some(&matte));
        assert!(input.matte().is_none(), "from a later frame");
        let matte = matte_run_on(&f.input, 0, 0);
        let other = f.input.frame(fixed_generation(9), 0, at(0));
        let plan = plan_for(&other, PolicyOutput::Covered);
        let input = CoverInput::with_matte(other, &plan, Some(&matte));
        assert!(input.matte().is_none(), "another generation");
        let frame = f.input.frame(generation(), 0, at(0));
        assert!(
            CoverInput::new(frame, &plan).matte().is_none(),
            "none offered"
        );
        let mut cover = SeesMatte::default();
        compose(
            frame,
            &plan_for(&frame, PolicyOutput::Covered),
            &config(),
            &mut cover,
            lend(&mut f.slot),
        );
        assert_eq!(cover.saw, Some(false), "compose offers none");
    }

    #[test]
    fn compose_without_a_matte_is_unchanged() {
        let policies = [
            PolicyOutput::Covered,
            PolicyOutput::Neutral,
            PolicyOutput::NoPerson,
        ];
        for policy in policies {
            let mut f = Fixture::new();
            let frame = f.input.frame(generation(), 0, at(0));
            let plan = plan_for(&frame, policy);
            let plain = compose(
                frame,
                &plan,
                &config(),
                &mut FakeCover::marker(),
                lend(&mut f.slot),
            );
            let plain = (plain.plane().0.to_vec(), plain.policy(), plain.fallback());
            let mut slot = picture(frame_size());
            let with = compose_with_matte(
                frame,
                &plan,
                None,
                &config(),
                &mut FakeCover::marker(),
                lend(&mut slot),
            );
            let with = (with.plane().0.to_vec(), with.policy(), with.fallback());
            assert_eq!(plain, with, "{policy:?}");
        }
    }

    // --- a region left undrawn (the mask style with the landmark model) ---

    /// One report a cover may make.
    #[derive(Clone, Copy, Debug)]
    enum Say {
        Undrawn,
        StoodUndrawn,
        Stood,
        Blurred,
    }

    /// The marker cover, which then makes each report of its list in turn.
    struct Says(&'static [Say]);

    impl Cover for Says {
        fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError> {
            FakeCover::marker().cover(input, out)?;
            for say in self.0 {
                match say {
                    Say::Undrawn => input.left_undrawn(),
                    Say::StoodUndrawn => input.stood_with_undrawn(),
                    Say::Stood => input.stood(),
                    Say::Blurred => input.blurred_instead_of_mask(),
                }
            }
            Ok(())
        }
    }

    /// The plan a test seals under: its policy, its one region's draw, a
    /// stand request, and whether the hold made it with the model's answers.
    #[derive(Clone, Copy)]
    struct Planned {
        policy: PolicyOutput,
        draw: crate::cover::RegionDraw,
        stand: bool,
        from_model: bool,
    }

    const MARKED_BLUR: Planned = Planned {
        policy: PolicyOutput::Covered,
        draw: crate::cover::RegionDraw::Blur,
        stand: false,
        from_model: true,
    };

    /// What a sealed frame says: policy, fallback, `stood()`,
    /// `stood_with_undrawn()`, `left_undrawn()`, `blurred_instead_of_mask()`.
    type Seal = (PolicyOutput, Option<Fallback>, bool, bool, bool, bool);

    const REFUSED: Seal = (
        PolicyOutput::Neutral,
        Some(CLAIMED),
        false,
        false,
        false,
        false,
    );

    /// What `compose` seals for the frame at `frame_millis` (sequence 1
    /// when later than 0) under `planned`, made for the frame at 0 ms
    /// (sequence 0) of the same generation, with the cover `says`. Checks
    /// that the published proof agrees.
    fn sealed_saying(planned: Planned, frame_millis: u64, says: &'static [Say]) -> Seal {
        use crate::test_support::{fake_plan_from_model, fake_plan_from_model_standing};
        let mut f = Fixture::new();
        let planned_for = f.input.frame(generation(), 0, at(0)).stamp();
        let sequence = u64::from(frame_millis > 0);
        let frame = f.input.frame(generation(), sequence, at(frame_millis));
        let region = CoverRegion::new(rect(1, 1, 2, 2), None, None)
            .unwrap()
            .with_draw(planned.draw);
        let regions = [region];
        let plan = match (planned.stand, planned.from_model) {
            (false, false) => fake_plan(planned_for, planned.policy, &regions),
            (true, false) => fake_plan_standing(planned_for, planned.policy, &regions, at(0)),
            (false, true) => fake_plan_from_model(planned_for, planned.policy, &regions),
            (true, true) => {
                fake_plan_from_model_standing(planned_for, planned.policy, &regions, at(0))
            }
        };
        let loan = lend(&mut f.slot);
        let id = loan.id();
        let output = compose(frame, &plan, &config(), &mut Says(says), loan);
        if output.is_neutral() {
            assert_neutral(&output);
        } else {
            assert_marker(&output);
        }
        let seal = (
            output.policy(),
            output.fallback(),
            output.stood(),
            output.stood_with_undrawn(),
            output.left_undrawn(),
            output.blurred_instead_of_mask(),
        );
        let published = output.publish(id).unwrap();
        let proof = (
            published.stood(),
            published.stood_with_undrawn(),
            published.left_undrawn(),
        );
        assert_eq!(proof, (seal.2, seal.3, seal.4), "the proof disagrees");
        seal
    }

    #[test]
    fn compose_seals_left_undrawn_under_a_marked_plan_of_this_frame() {
        use crate::cover::{RegionDraw, Slot};
        for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
            for draw in [RegionDraw::Blur, RegionDraw::Mask(Slot::First)] {
                for stand in [false, true] {
                    let planned = Planned {
                        policy,
                        draw,
                        stand,
                        from_model: true,
                    };
                    let got = sealed_saying(planned, 0, &[Say::Undrawn, Say::Undrawn]);
                    let expected = (policy, None, false, false, true, false);
                    assert_eq!(got, expected, "{policy:?}, {draw:?}, request {stand}");
                }
            }
        }
        assert!(!OutputFrame::neutral(lend(&mut Fixture::new().slot)).left_undrawn());
    }

    #[test]
    fn left_undrawn_without_the_mark_is_neutral() {
        let unmarked = Planned {
            from_model: false,
            ..MARKED_BLUR
        };
        assert_eq!(sealed_saying(unmarked, 0, &[Say::Undrawn]), REFUSED);
    }

    #[test]
    fn left_undrawn_for_a_plan_of_another_frame_is_neutral() {
        assert_eq!(sealed_saying(MARKED_BLUR, 33, &[Say::Undrawn]), REFUSED);
    }

    #[test]
    fn left_undrawn_under_a_marked_plan_that_does_not_cover_is_neutral() {
        for policy in [
            PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur),
            PolicyOutput::NoPerson,
        ] {
            let planned = Planned {
                policy,
                ..MARKED_BLUR
            };
            assert_eq!(
                sealed_saying(planned, 0, &[Say::Undrawn]),
                REFUSED,
                "{policy:?}"
            );
        }
    }

    #[test]
    fn a_stood_frame_with_an_undrawn_face_is_sealed_stood_not_neutral() {
        for policy in [PolicyOutput::Covered, PolicyOutput::Holding] {
            for from_model in [false, true] {
                let planned = Planned {
                    policy,
                    stand: true,
                    from_model,
                    ..MARKED_BLUR
                };
                let got = sealed_saying(planned, 0, &[Say::StoodUndrawn]);
                let expected = (policy, None, true, true, false, false);
                assert_eq!(got, expected, "{policy:?}, marked {from_model}");
            }
        }
        let planned = Planned {
            stand: true,
            ..MARKED_BLUR
        };
        let plain = sealed_saying(planned, 0, &[Say::Stood]);
        let expected = (PolicyOutput::Covered, None, true, false, false, false);
        assert_eq!(plain, expected);
        assert!(!OutputFrame::neutral(lend(&mut Fixture::new().slot)).stood_with_undrawn());
    }

    #[test]
    fn stood_with_undrawn_under_a_plan_without_a_request_is_neutral() {
        assert_eq!(sealed_saying(MARKED_BLUR, 0, &[Say::StoodUndrawn]), REFUSED);
    }

    #[test]
    fn stood_with_undrawn_under_a_plan_that_does_not_cover_is_neutral() {
        for policy in [
            PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur),
            PolicyOutput::NoPerson,
        ] {
            let planned = Planned {
                policy,
                stand: true,
                ..MARKED_BLUR
            };
            assert_eq!(
                sealed_saying(planned, 0, &[Say::StoodUndrawn]),
                REFUSED,
                "{policy:?}"
            );
        }
    }

    #[test]
    fn left_undrawn_and_stood_in_one_draw_is_neutral() {
        let planned = Planned {
            stand: true,
            ..MARKED_BLUR
        };
        let pairs: [&'static [Say]; 2] = [
            &[Say::Undrawn, Say::Stood],
            &[Say::Undrawn, Say::StoodUndrawn],
        ];
        for says in pairs {
            assert_eq!(sealed_saying(planned, 0, says), REFUSED, "{says:?}");
        }
    }

    #[test]
    fn left_undrawn_and_blurred_instead_of_mask_in_one_draw_is_neutral() {
        let planned = Planned {
            draw: crate::cover::RegionDraw::Mask(crate::cover::Slot::First),
            ..MARKED_BLUR
        };
        assert_eq!(
            sealed_saying(planned, 0, &[Say::Undrawn, Say::Blurred]),
            REFUSED
        );
    }

    #[test]
    fn stood_and_stood_with_undrawn_in_one_draw_is_neutral() {
        let planned = Planned {
            stand: true,
            ..MARKED_BLUR
        };
        assert_eq!(
            sealed_saying(planned, 0, &[Say::Stood, Say::StoodUndrawn]),
            REFUSED
        );
    }

    #[test]
    fn cover_input_says_masks_from_model_for_a_marked_plan_of_this_frame_only() {
        use crate::test_support::fake_plan_from_model;
        let f = Fixture::new();
        let frame = f.input.frame(generation(), 0, at(0));
        let later = f.input.frame(generation(), 1, at(33));
        let region = CoverRegion::new(rect(1, 1, 2, 2), None, None).unwrap();
        let marked = fake_plan_from_model(frame.stamp(), PolicyOutput::Covered, &[region]);
        let unmarked = fake_plan(frame.stamp(), PolicyOutput::Covered, &[region]);
        assert!(CoverInput::new(frame, &marked).masks_from_model());
        assert!(!CoverInput::new(later, &marked).masks_from_model());
        assert!(!CoverInput::new(frame, &unmarked).masks_from_model());
    }
}
