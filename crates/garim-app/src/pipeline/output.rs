// SPDX-License-Identifier: GPL-3.0-or-later
//! The output thread: makes the camera, then composes one frame per pair,
//! or the neutral frame when the pair is a capture error, its plan is
//! neutral, it is older than its limit, or the cover cannot be built, and
//! hands each to the transport. While no pair comes it sends the last frame
//! it sent again, unchanged, until that frame is older than the bound by
//! its capture, and then, or at once when that frame may not be held, the
//! neutral frame at the limit.
//!
//! It composes, previews and updates the status from the first frame
//! whether or not the transport feeds a driver (ADR-0023); a frame counts
//! as published only when the transport took it (`SendOutcome::Sent`).
//! The transport is not waited for: each pass of the loop calls its
//! `start` once, before the frame or the try to send one again, which
//! costs one atomic load while a present driver is fed and is a real try
//! while not. A try per pass allocates (the device lookup) on this thread
//! while the driver is absent; `garim-app` and `garim-vcam` are outside the
//! hot-path rule, and the cost is measured in ADR-0023. After a start that
//! succeeded, the first frame handed to the driver is the neutral one
//! (ADR-0004).
//!
//! The pair is taken out of the slot before the panic boundary and lent
//! into it, so a panic in the cover cannot lose its plan. A panicking
//! cover is dropped and built again for the next pair; the frame it was
//! drawing is not sent, because a staging buffer whose closure panicked
//! yields no proof and `garim-vcam` sends nothing without one, and nothing
//! is left to send again: the transport sends again only a frame whose own
//! send ended `Sent`, and this thread forgets what it held.

use std::sync::atomic::Ordering;
use std::time::Duration;

use garim_capture::PooledFrame;
use garim_core::{
    CaptureErrorKind, CaptureGeneration, CaptureTime, Cover, CoverInput, CoverStyle, Covering,
    FaceLostSetting, Fallback, FrameMut, FrameStamp, MATTE_AGE_CAP_FRAMES, MATTE_AGE_TIME, Matte,
    OutputFrame, PolicyOutput, Published, Recovery, RegionDraw, Stage, StageError,
    compose_with_matte,
};
use garim_render::{BackgroundEffect, RenderSettings};
use garim_vcam::{SendOutcome, SessionState, Signals, VirtualCamera};

use super::handoff::Pair;
use super::preview::{MaskHint, PreviewTap};
use super::status::{InferenceState, NeutralCause, Status, Timing};
use super::{Context, HOLD_BOUND, Limits, Settings, catch};

/// What a sent frame was published as, read from its proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    policy: PolicyOutput,
    fallback: Option<Fallback>,
    /// The picture is a kept frame the cover sent again at the plan's stand
    /// request (`Published::stood`); false for the neutral frame.
    stood: bool,
    /// The cover drew a `Mask` region as its blur
    /// (`OutputFrame::blurred_instead_of_mask`, read before the frame was
    /// published); false for the neutral frame.
    mask_blurred: bool,
    /// The frame shows at least one face masked ([`mask_drawn`]); false
    /// for the neutral frame.
    masked: bool,
    /// The cover left a region undrawn, or the frame stood on a kept frame
    /// with one (`Published::left_undrawn`, `Published::stood_with_undrawn`);
    /// false for the neutral frame.
    unmasked: bool,
    /// A matte usable for this frame was offered to the compose and the
    /// frame is not neutral (`Status::matte_available`). It does not say
    /// the background was replaced: a whole-frame cover, a held or a stood
    /// frame draws no composite.
    matte: bool,
    /// The background effect was on when the pair was taken; false for the
    /// neutral frame.
    effect: bool,
    /// The size index `copy_for` gave the offered matte (`MATTE_SIZES`'
    /// order), only when `matte` is true.
    matte_index: Option<usize>,
    /// The offered matte's cell of `Timing::matte_ages`
    /// ([`matte_age_cell`]), only when `matte` is true.
    matte_age: Option<usize>,
}

impl Seen {
    /// `offered`: the offered matte's size index and age cell.
    fn of(
        proof: &Published<'_>,
        (mask_blurred, masked): (bool, bool),
        effect: bool,
        offered: Option<(usize, usize)>,
    ) -> Seen {
        let matte = matte_counts(offered.is_some(), proof.policy());
        let offered = offered.filter(|_| matte);
        Seen {
            policy: proof.policy(),
            fallback: proof.fallback(),
            stood: proof.stood(),
            mask_blurred,
            masked,
            unmasked: proof.left_undrawn() || proof.stood_with_undrawn(),
            matte,
            effect,
            matte_index: offered.map(|(index, _)| index),
            matte_age: offered.map(|(_, age)| age),
        }
    }
}

/// Whether a frame counts as composed with a matte: one usable for it was
/// offered to the compose (`offered`) and the frame is not neutral. The one
/// place of the condition, so the status's `Seen::matte` and the preview
/// picture's flag cannot drift apart.
fn matte_counts(offered: bool, policy: PolicyOutput) -> bool {
    offered && policy != PolicyOutput::Neutral
}

/// The cell of `Timing::matte_ages` for the matte of `matte`'s frame used
/// for `frame`'s. Only a matte `Matte::usable_for` allows reaches here.
/// Cells 0 to 6 are how many frames older the matte is: the same frame,
/// the frame before captured less than [`MATTE_AGE_TIME`] before it, or an
/// older one the time clause allows. Cell 7 is the frame before that only
/// [`garim_core::MATTE_FRAME_BEFORE`]'s clause allows, where the time
/// clause would refuse it (captured [`MATTE_AGE_TIME`] or more before the
/// frame, or after it).
fn matte_age_cell(frame: FrameStamp, matte: FrameStamp) -> usize {
    const FRAME_BEFORE_ALONE: usize = 7;
    let frames = frame.sequence().saturating_sub(matte.sequence());
    let young = frame
        .time()
        .checked_duration_since(matte.time())
        .is_some_and(|age| age < MATTE_AGE_TIME);
    if frames > 0 && !young {
        return FRAME_BEFORE_ALONE;
    }
    usize::try_from(frames.min(MATTE_AGE_CAP_FRAMES)).unwrap_or(FRAME_BEFORE_ALONE)
}

/// A live frame drawn as the picture alone (the picture background with
/// no usable matte): the cover draws no region on it (`garim-render`'s
/// `FrameCover`), so it shows no mask and no blur whatever the plan says.
fn picture_alone(render: RenderSettings, had: bool) -> bool {
    render.background == BackgroundEffect::Picture && !had
}

/// Whether `frame` shows at least one face masked: it covers and did not
/// stand, it is not the picture alone, the cover was built with the hold's
/// switch on (`render`, as in [`mask_hint`]), the plan draws a region
/// `Mask`, and the cover did not say it drew a `Mask` region as its blur or
/// left a region undrawn.
/// With two faces of which one was blurred in its mask's place, or left
/// without its mask, this says
/// no mask, which can only delay the "a mask started" line, never repeat
/// it.
fn mask_drawn(frame: &OutputFrame<'_>, pair: &Pair, render: RenderSettings, had: bool) -> bool {
    matches!(
        frame.policy(),
        PolicyOutput::Covered | PolicyOutput::Holding
    ) && !frame.stood()
        && !picture_alone(render, had)
        && render.mask_hold
        && render.style == CoverStyle::Mask
        && pair
            .plan
            .regions()
            .iter()
            .any(|region| matches!(region.draw(), RegionDraw::Mask(_)))
        && !frame.blurred_instead_of_mask()
        && !frame.left_undrawn()
}

/// The window's hint for `frame` (`PreviewImage::mask_hint`). A face region
/// was drawn as a blur under the health-mask style when the frame covers
/// and did not stand, the cover was built with the hold's effective switch
/// on (`render`, the settings the cover was built for, never the pair's: a
/// pair planned under the mask style and drawn after a change of style is
/// drawn in the new style), and either the plan draws a region `Blur` (read
/// from the plan, which render obeys with the switch on, scanning the
/// regions in place) or the cover said it drew a `Mask` region as its blur
/// (no pose, no shape, or the mask refused). Such a frame is
/// [`MaskHint::Unavailable`] when the pair says the landmark stage was
/// closed for it, else [`MaskHint::Blurred`]; any other frame is
/// [`MaskHint::NoBlur`]. The cover's report is read only under the switch,
/// so with the hold off the hint can never say a blur was drawn. A frame
/// drawn as the picture alone ([`picture_alone`]) drew no region. Before
/// all that, a frame whose cover left a region undrawn, or that stood on a
/// kept frame with one, is [`MaskHint::Unmasked`], read from the cover's
/// report alone (ADR-0004's amendment of 2026-12-21).
fn mask_hint(frame: &OutputFrame<'_>, pair: &Pair, render: RenderSettings, had: bool) -> MaskHint {
    if frame.left_undrawn() || frame.stood_with_undrawn() {
        return MaskHint::Unmasked;
    }
    let drew_blur = matches!(
        frame.policy(),
        PolicyOutput::Covered | PolicyOutput::Holding
    ) && !frame.stood()
        && !picture_alone(render, had)
        && render.mask_hold
        && render.style == CoverStyle::Mask
        && (pair
            .plan
            .regions()
            .iter()
            .any(|region| region.draw() == RegionDraw::Blur)
            || frame.blurred_instead_of_mask());
    match (drew_blur, pair.masks_unavailable) {
        (false, _) => MaskHint::NoBlur,
        (true, false) => MaskHint::Blurred,
        (true, true) => MaskHint::Unavailable,
    }
}

/// Reported for a cover whose build failed with `Fatal` and is not tried
/// again until the render settings change.
const COVER_FATAL: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Fatal,
};

/// What [`Fresh`] returns when its pair turned older than its limit while
/// it was drawn: `compose` then refills the frame neutral and reports it as
/// `Fallback::CoverFailed` with this error. That is a timing drop, not a
/// cover failure; `Status::late` counts it so the two can be told apart.
const LATE: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Retry,
};

/// What a panic inside the transport's `resend` is reported as: an output
/// error that retrying may fix. Like any send error it ends the hold and
/// owes the neutral frame.
const RESEND_PANICKED: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Retry,
};

/// The policy of the freeze setting, whose kept frame is never held and
/// whose pairs are never sent past the output limit: its own bound of 60 s
/// is not stretched. A pair whose plan asks to stand gets the same two
/// rules (`Held::stood`, [`age_limit`]): a frame that shows a kept frame,
/// the freeze's or a stood one, is neither sent again nor sent late beyond
/// the output limit (`privacy-invariants.md`, the Neutral paragraph).
const FROZEN: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);

/// What is remembered of the last frame sent from a pair while it may be
/// sent again; no pixel. The frame's bytes stay in the transport, which
/// alone decides that they may go out again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
    /// The frame's capture time: the bound counts from it, never from a
    /// send.
    captured: CaptureTime,
    /// The policy it was sealed with (`Published::policy`).
    policy: PolicyOutput,
    /// The settings its plan was made under.
    settings: Settings,
    /// The epoch its pair was handed over under.
    epoch: u64,
    /// It showed a kept frame at the plan's stand request (`Seen::stood`).
    stood: bool,
}

/// Whether a frame captured at `captured` is older than `limit` at `now`.
/// An age that cannot be computed (the clock reads earlier than the
/// capture) counts as too old, as `compose` refuses a plan from the future.
fn too_old(now: CaptureTime, captured: CaptureTime, limit: Duration) -> bool {
    now.checked_duration_since(captured)
        .is_none_or(|age| age > limit)
}

/// The bucket of a gap from `prev` to `at` longer than `limit`, or one that
/// cannot be computed; `None` for a gap within `limit`.
fn gap(prev: CaptureTime, at: CaptureTime, limit: Duration) -> Option<usize> {
    too_old(at, prev, limit).then(|| Timing::bucket(at.checked_duration_since(prev)))
}

/// The shorter of `refresh` and what remains of `limit` after `waited`.
fn next_wait(refresh: Duration, limit: Duration, waited: Duration) -> Duration {
    refresh.min(limit.saturating_sub(waited))
}

/// What a wait for a pair that ended with none leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timeout {
    /// The limit since the last attempt has passed: the neutral frame.
    Limit,
    /// Not yet; this much has been waited since the last attempt.
    Below(Duration),
}

/// `waited` before a wait of `wait` that ended with no pair, against
/// `limit`.
fn on_timeout(waited: Duration, wait: Duration, limit: Duration) -> Timeout {
    let waited = waited.saturating_add(wait);
    if waited >= limit {
        Timeout::Limit
    } else {
        Timeout::Below(waited)
    }
}

/// Whether `held` may be sent again, as far as this thread can tell: not a
/// neutral frame, not a kept frame (the freeze's, by the sealed policy: a
/// freeze drawn solid may be held; or one that stood, by the sealed flag: a
/// pair that asked to stand and was drawn live may be held), made under the
/// settings and in the epoch current now, and no neutral frame owed.
/// Whether the frame is still inside the bound, and whether the transport
/// still has it, are judged after this. A change of settings or epoch
/// between this read and the `resend` lets one more already-sent frame out,
/// which the rule allows: it is a frame the cover policy decided for itself.
fn may_hold(
    held: &Held,
    current: Settings,
    epoch: u64,
    force_neutral: bool,
    neutral_after_start: bool,
) -> bool {
    held.policy != PolicyOutput::Neutral
        && held.policy != FROZEN
        && !held.stood
        && held.settings == current
        && held.epoch == epoch
        && !force_neutral
        && !neutral_after_start
}

/// The oldest `pair` may be, by capture time, to be sent: the output limit
/// for a plan that may show a kept frame (the freeze's, or one that asks to
/// stand, whether or not the cover then stands) or one made under other
/// settings than `current`; the bound otherwise. Keyed on the plan, before
/// the draw, so a request the cover draws live is held to the output limit
/// too, as a freeze drawn solid is.
fn age_limit(limits: &Limits, pair: &Pair, current: Settings) -> Duration {
    if held_to_output_limit(pair, current) {
        limits.output_limit
    } else {
        limits.hold_bound()
    }
}

/// Whether [`age_limit`] holds `pair` to the output limit rather than the
/// bound. A pair too old is named by this branch, not by comparing the two
/// durations, which are equal when the output limit is a second or more.
fn held_to_output_limit(pair: &Pair, current: Settings) -> bool {
    pair.plan.policy() == FROZEN || pair.plan.stand().is_some() || pair.settings != current
}

/// Why a pair planned to send a bare face is skipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Skip {
    /// Planned with covering off; the current settings say covering on.
    NotCovering,
    /// Planned "show as is"; the current face-lost setting is another.
    AsIs,
}

/// Whether `pair` was planned to send a bare face under a setting that
/// `current`, the settings this thread just read, does not hold: planned
/// with covering off while covering is on, or "show as is" while the
/// face-lost setting is something else (whatever `covering` is). Such a
/// pair is skipped, never sent (ADR-0004, amendment of 2026-12-13). A pair
/// planned with regions is drawn covered whatever is current, so the
/// reverse needs no check. A pair whose frame is a capture error is
/// planned neutral (`inference.rs`, `plan_next`), so neither clause
/// matches it and it goes out neutral.
fn planned_bare_now_unwanted(pair: &Pair, current: Settings) -> Option<Skip> {
    let policy = pair.plan.policy();
    if current.covering == Covering::On && policy == PolicyOutput::NotCovering {
        Some(Skip::NotCovering)
    } else if policy == AS_IS && current.face_lost != FaceLostSetting::ShowAsIs {
        Some(Skip::AsIs)
    } else {
        None
    }
}

/// The policy of a frame the "show as is" setting sends bare.
const AS_IS: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);

/// The name of every bare neutral frame sent for a pair whose frame is a
/// capture error, whichever branch sends it (an owed neutral frame, a cover
/// that cannot be built, or the composed frame): the capture's answer is
/// what a reader of the status needs to know first. `None` for a frame.
fn capture_cause(frame: &Result<PooledFrame, StageError>) -> Option<NeutralCause> {
    match frame {
        Ok(_) => None,
        Err(error) if error.stage == Stage::Capture(CaptureErrorKind::Timeout) => {
            Some(NeutralCause::CaptureTimeout)
        }
        Err(_) => Some(NeutralCause::CaptureError),
    }
}

/// Records an attempt to send that began at `now`; whether it began more
/// than `limit` after the attempt before it began (an age that cannot be
/// computed counts as more; the first attempt is not late).
fn note_attempt(last: &mut Option<CaptureTime>, now: CaptureTime, limit: Duration) -> bool {
    let late = last.is_some_and(|prev| too_old(now, prev, limit));
    *last = Some(now);
    late
}

/// The cover and how to make it.
struct Covers<C, F> {
    make_cover: F,
    /// The cover and the render settings it was built with.
    cover: Option<(RenderSettings, C)>,
    /// A cover that failed to build with `Fatal` for these settings is not
    /// built again until they change.
    fatal: Option<RenderSettings>,
    /// Capture time and error of the last failed build that was not
    /// `Fatal`: none is tried again until a capture timeout has passed.
    backoff: Option<(CaptureTime, StageError)>,
}

impl<C, F> Covers<C, F>
where
    F: FnMut(RenderSettings) -> Result<C, StageError>,
{
    /// The cover for `render`, built if there is none or the settings
    /// changed, unless building failed less than `wait` of capture time
    /// before `now`.
    fn cover_for(
        &mut self,
        render: RenderSettings,
        now: CaptureTime,
        wait: Duration,
    ) -> Result<&mut C, StageError> {
        if self
            .cover
            .as_ref()
            .is_some_and(|(built, _)| *built != render)
        {
            self.cover = None;
        }
        if self.cover.is_none() {
            self.build(render, now, wait)?;
        }
        self.cover
            .as_mut()
            .map(|(_, cover)| cover)
            .ok_or(COVER_FATAL)
    }

    /// The error that keeps a cover from being drawn, from what the last
    /// builds left, whatever settings they were tried with (a pair is drawn
    /// under its own mask kind, so they need not be the current ones):
    /// `None` while a cover is held; else the most recent failure: a failed
    /// build in back-off (a `Fatal` build clears the back-off, so one that
    /// stands beside a `Fatal` is the newer), else `COVER_FATAL` when a
    /// build failed with `Fatal`; else `None`. Builds nothing.
    fn standing_error(&self) -> Option<StageError> {
        if self.cover.is_some() {
            return None;
        }
        self.backoff
            .map(|(_, error)| error)
            .or(self.fatal.map(|_| COVER_FATAL))
    }

    fn build(
        &mut self,
        render: RenderSettings,
        now: CaptureTime,
        wait: Duration,
    ) -> Result<(), StageError> {
        if self.fatal == Some(render) {
            return Err(COVER_FATAL);
        }
        if let Some((at, error)) = self.backoff
            && now
                .checked_duration_since(at)
                .is_some_and(|since| since < wait)
        {
            return Err(error);
        }
        match (self.make_cover)(render) {
            Ok(cover) => {
                (self.fatal, self.backoff) = (None, None);
                self.cover = Some((render, cover));
                Ok(())
            }
            Err(error) => {
                if error.recovery == Recovery::Fatal {
                    // The newer failure replaces a back-off's, so the
                    // standing error is always the most recent one.
                    (self.fatal, self.backoff) = (Some(render), None);
                } else {
                    self.backoff = Some((now, error));
                }
                Err(error)
            }
        }
    }
}

impl<C: Cover, F> Covers<C, F> {
    /// Has the held cover forget what it keeps from mask poses
    /// (`Cover::forget_mask_poses`), so that nothing derived from a pose
    /// outlives a frame that leaves the loop neutral. Never builds a cover;
    /// does nothing when none is held. Called outside the draw's `catch`:
    /// the call never fails and allocates nothing by its contract, and it
    /// touches only the cover's memory, so its order against the send does
    /// not matter. Under an overload in which every frame turns too old
    /// while drawn, the cover zeroes its dirty slots once per such frame, on
    /// the path that already sends the neutral frame.
    fn forget_mask_poses(&mut self) {
        if let Some((_, cover)) = self.cover.as_mut() {
            cover.forget_mask_poses();
        }
    }
}

/// Draws with the real cover, then checks the pair's age once more against
/// its limit: a pair that turned too old while it waited behind a slow send
/// (a sleep, a stall) must not put its picture out after all.
struct Fresh<'a, C> {
    cover: &'a mut C,
    context: &'a Context,
    captured: CaptureTime,
    limit: Duration,
}

impl<C: Cover> Cover for Fresh<'_, C> {
    fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError> {
        self.cover.cover(input, out)?;
        if too_old((self.context.clock)(), self.captured, self.limit) {
            return Err(LATE);
        }
        Ok(())
    }
}

/// What `send_pair` learned of a pair before it was composed, for the
/// counts and the hold after its send.
#[derive(Clone, Copy)]
struct Taken {
    /// The clock when the pair was taken.
    now: CaptureTime,
    /// Older than the output limit when taken, and neither a capture error
    /// nor a neutral plan.
    late: bool,
    /// The pair's plan was made under the settings current when taken.
    current: bool,
    /// The pair's frame is a capture error: its name ([`capture_cause`]).
    capture: Option<NeutralCause>,
}

/// The counts one send adds to the status besides the outcome's own.
#[derive(Clone, Copy, Default)]
struct Counts {
    /// The bucket of a gap that this sent pair closes, if one counts.
    closed: Option<usize>,
    /// The pair was late when taken or turned late while drawn.
    late: bool,
    /// The bucket of the pair's age when taken, if it was late then.
    late_age: Option<usize>,
    /// The pair was late when taken, was sent, and did not turn late.
    sent_late: bool,
}

struct Output<V, C, F> {
    camera: V,
    /// The camera's signals, read after each start.
    signals: Signals,
    covers: Covers<C, F>,
    /// Set by a send error: the next frame is neutral (`VirtualCamera`'s
    /// contract).
    force_neutral: bool,
    /// Set when a start just succeeded, cleared only by a frame the driver
    /// took: until then every frame is neutral, so the first one handed to
    /// the driver is. A neutral frame composed while not feeding does not
    /// count, which is why this is not `force_neutral`, which every
    /// outcome but an error clears.
    neutral_after_start: bool,
    /// The error of the last failed start, until a start succeeds.
    start_error: Option<StageError>,
    /// Copies each composed frame for the window, sent or not, before it
    /// is published. A frame sent again is not offered.
    preview: Option<PreviewTap>,
    /// The capture time of the last pair the driver took as a processed
    /// frame (not neutral): where the gap `Timing::gaps` counts starts.
    last_pair: Option<CaptureTime>,
    /// The last frame sent from a pair, while it may be sent again. Set
    /// only by a pair the driver took whose plan was made under the
    /// settings current when it was drawn; every other attempt, every
    /// neutral frame and every panic of the cover clears it.
    held: Option<Held>,
    /// The clock when the last attempt to send began (a pair, the neutral
    /// frame, or a frame sent again), for `Timing::late_sends`.
    last_attempt: Option<CaptureTime>,
    /// The last composed frame showed a face masked (`Seen::masked`), for
    /// the edge [`Output::note_mask`] logs. A bit, no geometry.
    mask_shown: bool,
    /// A pair was skipped as planned with covering off after covering was
    /// read on again since the last pair that was not skipped, for the one
    /// line [`Output::note_skip`] logs per run of such skips. A bit.
    skipping: bool,
    /// The same for pairs skipped as planned "show as is" after the
    /// face-lost setting was read as something else. A bit.
    skipping_as_is: bool,
    /// The output's own copy of its pair's matte (ADR-0028), one matte of
    /// each kind's size (`matte::mattes`): one is stamped only between a
    /// pair composed with it and the next attempt to send; each is all zero
    /// whenever unstamped.
    matte: [Matte; 2],
    /// Capture time since which no frame with a matte available was sent
    /// while the effect is on; `None` while it is off and before the
    /// loop's first pair.
    matte_clock: Option<CaptureTime>,
    matte_generation: Option<CaptureGeneration>,
    /// `Status::background_waiting`, written with every status update this
    /// thread makes.
    waiting: bool,
    /// The last effect frame the driver took (not neutral) had a matte, for
    /// `Timing::matte_gaps`. False at the loop's start and set false where
    /// `matte_clock` starts again (the effect off, a new generation), so
    /// frames without a matte before the first one are no gap. A bit.
    had_matte_last: bool,
    /// The cover's panic has been logged since the last pair handled
    /// without one (whatever it drew, or whether it was sent), so a cover
    /// that panics on every frame logs once, as the detector's lasting
    /// fault does. A cover that could not be built neither sets nor clears
    /// it. A bit.
    cover_panic_logged: bool,
}

/// `matte` is the output's matte copy, one of each size, made with the
/// loop's other buffers.
pub(super) fn run<V, C, F>(
    context: &Context,
    make_camera: impl FnOnce() -> Result<V, StageError>,
    make_cover: F,
    preview: Option<PreviewTap>,
    matte: [Matte; 2],
) where
    V: VirtualCamera,
    C: Cover,
    F: FnMut(RenderSettings) -> Result<C, StageError>,
{
    let shared = &*context.shared;
    let Some(camera) = make_camera_or_give_up(context, make_camera) else {
        return;
    };
    let mut output = Output::new(camera, make_cover, preview, matte);
    output.start(context);
    output.send_neutral(context, NeutralCause::StartUp);
    let limit = context.limits.output_limit;
    let refresh = context.limits.refresh();
    // Real time waited since the last attempt, counted from the waits
    // themselves: no `Instant` is read. A wake-up delay per wait is not
    // counted in it.
    let mut waited = Duration::ZERO;
    while !shared.stopping() {
        let interval = if output.held.is_some() {
            refresh
        } else {
            limit
        };
        let wait = next_wait(interval, limit, waited);
        let Some(pair) = shared.slot.take(wait, &shared.stop) else {
            if shared.stopping() {
                break;
            }
            // `take` returns `None` only after the whole wait.
            waited = output.after_wait(context, on_timeout(waited, wait, limit));
            continue;
        };
        if !shared.stopping() {
            output.start(context);
            output.send_pair(context, &pair);
            waited = Duration::ZERO;
        }
        // Shelved before the next `take`, so this thread never holds two.
        shared.slot.shelve(pair.plan);
    }
    output.close_gap(context);
}

/// The camera, or `None` after reporting why not. The thread's guard
/// then stops the loop.
fn make_camera_or_give_up<V>(
    context: &Context,
    make_camera: impl FnOnce() -> Result<V, StageError>,
) -> Option<V> {
    let error = match catch(make_camera) {
        Some(Ok(camera)) => return Some(camera),
        Some(Err(error)) => error,
        None => StageError {
            stage: Stage::Output,
            recovery: Recovery::Fatal,
        },
    };
    tracing::error!(?error, "the virtual camera could not be made");
    context
        .shared
        .update_status(|status| status.output = Some(error));
    None
}

impl<V, C, F> Output<V, C, F>
where
    V: VirtualCamera,
    C: Cover,
    F: FnMut(RenderSettings) -> Result<C, StageError>,
{
    fn new(
        camera: V,
        make_cover: F,
        preview: Option<PreviewTap>,
        matte: [Matte; 2],
    ) -> Output<V, C, F> {
        Output {
            signals: camera.signals(),
            camera,
            covers: Covers {
                make_cover,
                cover: None,
                fatal: None,
                backoff: None,
            },
            force_neutral: false,
            neutral_after_start: false,
            start_error: None,
            preview,
            last_pair: None,
            held: None,
            last_attempt: None,
            mask_shown: false,
            skipping: false,
            skipping_as_is: false,
            matte,
            matte_clock: None,
            matte_generation: None,
            waiting: false,
            had_matte_last: false,
            cover_panic_logged: false,
        }
    }

    /// What a wait that ended with no pair does: at the limit, exactly what
    /// the loop did before a frame could be held (a start, the neutral
    /// frame, inference `Unavailable`); below it, the refresh's try to send
    /// the held frame again. Returns what has been waited since the last
    /// attempt.
    fn after_wait(&mut self, context: &Context, timeout: Timeout) -> Duration {
        match timeout {
            Timeout::Limit => {
                self.start(context);
                self.send_neutral(context, NeutralCause::NoPairInTime);
                context
                    .shared
                    .update_status(|status| status.inference = InferenceState::Unavailable);
                Duration::ZERO
            }
            Timeout::Below(waited) => {
                if self.refresh_tick(context) {
                    Duration::ZERO
                } else {
                    waited
                }
            }
        }
    }

    /// The pass's one start. `Ok` while the session still reads
    /// `NotFeeding`, the value a try writes first and a send's judgement
    /// never does, means this start just succeeded: the next frame handed
    /// to the driver is the neutral one, and the start's old error is
    /// cleared. A failed start reports its error on every pass.
    ///
    /// Only the failed start's own error is cleared: `Ok` can also come
    /// again before a send was judged (the session stays `NotFeeding` when
    /// a send returns before the transport's judgement), and the status
    /// may then hold another stage's error. The fake transport cannot reach
    /// that: while the after-start flag is set only the neutral frame is
    /// composed, and its send is judged; on macOS it takes a neutral frame
    /// whose proof cannot be made.
    fn start(&mut self, context: &Context) {
        match self.camera.start() {
            Ok(()) => {
                if self.signals.session() == SessionState::NotFeeding {
                    self.neutral_after_start = true;
                }
                // Any `Ok` clears a recorded failure, not only the one
                // above: on Linux a start that rests (`Ok` with the session
                // `Owner`, because Garim's camera helper holds the device)
                // can follow a failed one, and resting is not a failure.
                if let Some(failed) = self.start_error.take() {
                    self.clear_start_error(context, failed);
                }
            }
            Err(error) => {
                self.start_error = Some(error);
                context.shared.update_status(|status| {
                    status.output = Some(error);
                    status.transport_start = Some(error);
                });
            }
        }
    }

    /// The start's error goes from the status in one update. The cover's
    /// own failure, if it stands, is again what makes the picture neutral.
    fn clear_start_error(&self, context: &Context, failed: StageError) {
        let standing = self.covers.standing_error();
        context.shared.update_status(|status| {
            status.transport_start = None;
            if status.output == Some(failed) {
                status.output = standing;
            }
        });
    }

    /// While a frame is held, the refresh's try to send it again. Returns
    /// whether it attempted to send anything (the frame again, or the
    /// neutral frame because the frame grew older than the bound).
    ///
    /// Nothing is sent when the frame may no longer be held: the neutral
    /// frame then comes at the limit, counted from the last attempt.
    fn refresh_tick(&mut self, context: &Context) -> bool {
        let Some(held) = self.held else {
            return false;
        };
        // A frame sent again is not composed: the copy is not needed for
        // this attempt to send or after it, and is cleared so that no matte
        // outlives the frame it was for.
        self.drop_matte();
        // May open a new feed, which owes the neutral frame and leaves the
        // transport nothing to send again.
        self.start(context);
        let shared = &context.shared;
        let epoch = shared.epoch.load(Ordering::Acquire);
        let (force, after_start) = (self.force_neutral, self.neutral_after_start);
        if !may_hold(&held, shared.settings(), epoch, force, after_start) {
            self.held = None;
            return false;
        }
        let now = (context.clock)();
        if too_old(now, held.captured, context.limits.hold_bound()) {
            self.send_neutral(context, NeutralCause::HoldEnded);
            shared.update_status(|status| status.inference = InferenceState::Unavailable);
            return true;
        }
        let before = self.last_attempt;
        let late = note_attempt(&mut self.last_attempt, now, context.limits.output_limit);
        // A panic in the transport is a send error retrying may fix, as a
        // `Staging` whose hand-off panicked leaves nothing to send again.
        let result = catch(|| self.camera.resend()).unwrap_or(Err(RESEND_PANICKED));
        if result == Ok(SendOutcome::NothingToSend) {
            // Not an attempt: nothing reached the transport's driver.
            self.held = None;
            self.last_attempt = before;
            return false;
        }
        self.note_resent(context, result, late);
        true
    }

    /// Records a send again that reached the transport. Only `Sent` keeps
    /// the frame held; it adds to `sent` but changes nothing of what was
    /// published, composed or previewed: the frame is the same.
    fn note_resent(
        &mut self,
        context: &Context,
        result: Result<SendOutcome, StageError>,
        late: bool,
    ) {
        let sent = result == Ok(SendOutcome::Sent);
        if !sent {
            self.held = None;
        }
        self.force_neutral = result.is_err();
        context.shared.update_status(|status| {
            status.composed_frames += 1;
            status.count_refusal(result == Ok(SendOutcome::Dropped));
            status.timing.late_sends += u64::from(late);
            if sent {
                status.sent += 1;
                status.timing.resent += 1;
            }
            if let Err(error) = result {
                status.output = Some(error);
            }
        });
    }

    fn send_pair(&mut self, context: &Context, pair: &Pair) {
        self.held = None;
        self.drop_matte();
        // The one reading of the settings and of the clock for the pair's
        // age, the gap and the cover's back-off.
        let current = context.shared.settings();
        let effect_on = current.render.background != BackgroundEffect::None;
        let now = (context.clock)();
        // A capture error or a neutral plan goes out neutral at once,
        // whatever its age.
        let immediate = pair.frame.is_err() || pair.plan.policy() == PolicyOutput::Neutral;
        let capture = capture_cause(&pair.frame);
        let limit = age_limit(&context.limits, pair, current);
        let late_at_take = too_old(now, pair.captured, context.limits.output_limit);
        if !immediate && too_old(now, pair.captured, limit) {
            let age = now.checked_duration_since(pair.captured);
            context.shared.update_status(|status| {
                status.late += 1;
                status.timing.late_ages[Timing::bucket(age)] += 1;
            });
            let cause = if held_to_output_limit(pair, current) {
                NeutralCause::TooOldAtOutputLimit
            } else {
                NeutralCause::TooOldAtHoldBound
            };
            self.note_matte(effect_on, pair, false);
            self.send_neutral(context, cause);
            return;
        }
        if self.force_neutral || self.neutral_after_start {
            // Both can be set (a send of the owed frame failed): the send
            // error is the newer fact.
            let owed = if self.force_neutral {
                NeutralCause::AfterSendError
            } else {
                NeutralCause::NewFeed
            };
            self.note_matte(effect_on, pair, false);
            self.send_neutral(context, capture.unwrap_or(owed));
            return;
        }
        // Check 1 of 2: once this thread has read covering on, a pair
        // planned with it off is not composed, previewed, sent or held, and
        // once it has read a face-lost setting other than "show as is", a
        // pair planned "show as is" is not either; the next pair planned
        // under what is current is sent (ADR-0004, amendment of
        // 2026-12-13). After the two branches above, so a skip never puts
        // off an owed neutral frame.
        if let Some(skip) = planned_bare_now_unwanted(pair, current) {
            self.note_matte(effect_on, pair, false);
            self.note_skip(context, skip);
            return;
        }
        (self.skipping, self.skipping_as_is) = (false, false);
        let taken = Taken {
            now,
            late: late_at_take && !immediate,
            current: pair.settings == current,
            capture,
        };
        // The newest matte the store keeps that `Matte::usable_for` allows
        // for this frame; with none the frame is drawn as having no matte.
        let store = &context.shared.background.store;
        let had = match &pair.frame {
            Ok(frame) if effect_on => store.copy_for(frame.stamp(), &mut self.matte),
            _ => None,
        };
        // The kind is the one render field the pair's trust test read, so
        // the pair is drawn with a cover of its own kind; every other field
        // is the current style, so a colour click shows on the next frame.
        let render = RenderSettings {
            mask_kind: pair.settings.render.mask_kind,
            ..current.render
        };
        match self.compose_and_send(context, pair, render, now, limit, had) {
            Some(Ok((result, seen, skipped))) => {
                self.cover_panic_logged = false;
                // A capture error, a neutral plan (a new generation's first
                // frames among them) and a frame `compose` refused all come
                // out neutral here; with nothing published the cover's last
                // draw is not known either. Before the status counts it.
                if seen.is_none_or(|seen| seen.policy == PolicyOutput::Neutral) {
                    self.covers.forget_mask_poses();
                }
                self.note_mask(seen.is_some_and(|seen| seen.masked));
                self.note_matte(effect_on, pair, seen.is_some_and(|seen| seen.matte));
                // A pair refused by check 2 is counted as composed and not
                // sent, and leaves the published state as it was.
                self.note_sent(context, pair, taken, result, seen);
                if let Some(skip) = skipped {
                    self.note_skip(context, skip);
                }
            }
            Some(Err(error)) => {
                context
                    .shared
                    .update_status(|status| status.output = Some(error));
                self.note_matte(effect_on, pair, false);
                self.send_neutral(context, capture.unwrap_or(NeutralCause::CoverUnavailable));
            }
            None => self.note_cover_panic(effect_on, pair),
        }
    }

    /// After the cover panicked: it is dropped, to be built again for the
    /// next frame, and the panic is logged once per run of panics.
    fn note_cover_panic(&mut self, effect_on: bool, pair: &Pair) {
        if !self.cover_panic_logged {
            tracing::warn!("the cover panicked; it is built again for the next frame");
        }
        self.cover_panic_logged = true;
        self.covers.cover = None;
        self.mask_shown = false;
        self.note_matte(effect_on, pair, false);
    }

    /// Clears the matte copy when it holds one; an unstamped copy is all
    /// zero, so this is a check, not a write.
    fn drop_matte(&mut self) {
        for matte in &mut self.matte {
            if matte.stamp().is_some() {
                matte.clear();
            }
        }
    }

    /// Moves the one-second clock for `pair` (ADR-0028, item 4): with the
    /// effect off it stops; it starts again at the loop's first pair with
    /// the effect on, at a switch-on and at a new capture generation; a
    /// frame sent with a matte available resets it; every other frame lets
    /// it run. All in capture time; no clock is read.
    fn note_matte(&mut self, effect_on: bool, pair: &Pair, matte_available: bool) {
        if !effect_on {
            (self.matte_clock, self.waiting) = (None, false);
            self.had_matte_last = false;
            return;
        }
        let generation = pair
            .frame
            .as_ref()
            .ok()
            .map(|frame| frame.stamp().generation());
        let new_generation = generation.is_some_and(|seen| Some(seen) != self.matte_generation);
        if generation.is_some() {
            self.matte_generation = generation;
        }
        if new_generation {
            self.had_matte_last = false;
        }
        if self.matte_clock.is_none() || new_generation || matte_available {
            self.matte_clock = Some(pair.captured);
        }
        // A gap that cannot be computed is not past the bound.
        self.waiting = self
            .matte_clock
            .and_then(|since| pair.captured.checked_duration_since(since))
            .is_some_and(|age| age > HOLD_BOUND);
    }

    /// Follows the runs of effect frames without a matte for
    /// `Timing::matte_gaps`: true at a frame without one when the last
    /// counted frame had one. Only an effect frame the driver took that is
    /// not neutral counts or moves the flag; a frame sent again never
    /// reaches here.
    fn note_matte_lost(
        &mut self,
        result: &Result<SendOutcome, StageError>,
        seen: Option<Seen>,
    ) -> bool {
        let sent = *result == Ok(SendOutcome::Sent);
        let Some(seen) =
            seen.filter(|seen| sent && seen.effect && seen.policy != PolicyOutput::Neutral)
        else {
            return false;
        };
        let lost = self.had_matte_last && !seen.matte;
        self.had_matte_last = seen.matte;
        lost
    }

    /// Composes `pair` with its own plan under `render`, with the matte copy
    /// `had` names (the one `copy_for` wrote), and hands it to the transport, inside the panic
    /// boundary: `None` after a panic, an `Err` when the cover cannot be
    /// built. The third value is check 2 of the rule on bare pairs: the
    /// shared settings are read again after the draw, and a pair planned
    /// with covering off, or "show as is", is not offered to the preview or
    /// published when they do not hold that setting
    /// ([`planned_bare_now_unwanted`]; the transport then has nothing of it
    /// to send again). A change that lands after this read lets that one
    /// frame out.
    ///
    /// The neutral frame's deadline after a skip, by either check: the
    /// loop sets its real waiting time back to zero after every
    /// `send_pair`, skipped or not, and with nothing held it then waits the
    /// whole output limit before it sends the neutral frame, so the
    /// deadline counts from the skip. Skips cannot put it off for long:
    /// only pairs planned before the inference thread read covering on are
    /// skipped, and at most three can be: the one being drawn, the one in
    /// the hand-off's slot and the one the inference thread was planning
    /// from its earlier snapshot. The capture-time `last_attempt`, moved
    /// before the draw, feeds only `Timing::late_sends`.
    #[expect(
        clippy::type_complexity,
        reason = "the outcome of one boundary, read once by the caller"
    )]
    fn compose_and_send(
        &mut self,
        context: &Context,
        pair: &Pair,
        render: RenderSettings,
        now: CaptureTime,
        limit: Duration,
        had: Option<usize>,
    ) -> Option<Result<(Result<SendOutcome, StageError>, Option<Seen>, Option<Skip>), StageError>>
    {
        let wait = context.limits.capture_timeout;
        catch(|| {
            let cover = self.covers.cover_for(render, now, wait)?;
            let mut fresh = Fresh {
                cover,
                context,
                captured: pair.captured,
                limit,
            };
            let (mut seen, mut skipped) = (None, None);
            let preview = &mut self.preview;
            let matte = had.and_then(|index| self.matte.get(index));
            // The index and the age cell, kept before `had` names the
            // presence alone.
            let frame_stamp = pair.frame.as_ref().ok().map(PooledFrame::stamp);
            let offered = had.zip(frame_stamp).and_then(|(index, frame)| {
                let matte = matte.and_then(Matte::stamp)?;
                Some((index, matte_age_cell(frame, matte)))
            });
            let had = matte.is_some();
            // `render` is the current settings' style, read once with
            // `send_pair`'s `effect_on`.
            let effect = render.background != BackgroundEffect::None;
            note_attempt(&mut self.last_attempt, now, context.limits.output_limit);
            let result = self.camera.send_with(|loan| {
                let id = loan.id();
                // `garim_capture::output_for`'s two branches, with the matte.
                let frame = match &pair.frame {
                    Ok(frame) => compose_with_matte(
                        frame.frame(),
                        &pair.plan,
                        matte,
                        &context.policy,
                        &mut fresh,
                        loan,
                    ),
                    Err(_) => OutputFrame::neutral(loan),
                };
                skipped = planned_bare_now_unwanted(pair, context.shared.settings());
                if skipped.is_some() {
                    return None;
                }
                if let Some(tap) = preview {
                    tap.offer(
                        &frame,
                        mask_hint(&frame, pair, render, had),
                        matte_counts(offered.is_some(), frame.policy()),
                    );
                }
                let mask_blurred = frame.blurred_instead_of_mask();
                let masked = mask_drawn(&frame, pair, render, had);
                let proof = frame.publish(id).ok()?;
                seen = Some(Seen::of(&proof, (mask_blurred, masked), effect, offered));
                Some(proof)
            });
            Ok((result, seen, skipped))
        })
    }

    /// Counts a pair skipped by either check of the rule on bare pairs, by
    /// its kind, and logs once per run of skips of that kind, never per
    /// frame.
    fn note_skip(&mut self, context: &Context, skip: Skip) {
        match skip {
            Skip::NotCovering => {
                if !self.skipping {
                    tracing::debug!("covering is on again: pairs planned without it are not sent");
                }
                self.skipping = true;
                context
                    .shared
                    .update_status(Status::count_not_covering_skip);
            }
            Skip::AsIs => {
                if !self.skipping_as_is {
                    tracing::debug!(
                        "show as is no longer holds: pairs planned under it are not sent"
                    );
                }
                self.skipping_as_is = true;
                context.shared.update_status(Status::count_as_is_skip);
            }
        }
    }

    /// Logs "a mask started" when this composed frame shows a face masked
    /// and the frame composed before it showed none: once per episode,
    /// never per frame. Every neutral frame and every panic of the cover
    /// end the episode, so the line comes again after a start, a wake, a
    /// device change, an error, a stand or a frame without a mask.
    fn note_mask(&mut self, masked: bool) {
        if masked && !self.mask_shown {
            tracing::info!("a mask started");
        }
        self.mask_shown = masked;
    }

    /// Records a pair's send that ended without a panic or a cover error,
    /// and holds the frame when the driver took it and its plan was made
    /// under the settings it was drawn under.
    fn note_sent(
        &mut self,
        context: &Context,
        pair: &Pair,
        taken: Taken,
        result: Result<SendOutcome, StageError>,
        seen: Option<Seen>,
    ) {
        let turned_late =
            seen.is_some_and(|seen| seen.fallback == Some(Fallback::CoverFailed(LATE)));
        let sent = result == Ok(SendOutcome::Sent);
        let sent_pair = sent && seen.is_some_and(|seen| seen.policy != PolicyOutput::Neutral);
        let limit = context.limits.output_limit;
        let counts = Counts {
            // Measured before `last_pair` moves on.
            closed: self
                .last_pair
                .filter(|_| sent_pair)
                .and_then(|prev| gap(prev, taken.now, limit)),
            late: taken.late || turned_late,
            late_age: taken
                .late
                .then(|| Timing::bucket(taken.now.checked_duration_since(pair.captured))),
            sent_late: taken.late && sent && !turned_late,
        };
        // A composed frame is a bare neutral one only for a capture error.
        self.record(context, result, seen, true, counts, taken.capture);
        if sent_pair {
            self.last_pair = Some(pair.captured);
        }
        // A pair composed neutral is never held; `may_hold` refuses a
        // neutral frame too.
        if let Some(seen) = seen.filter(|_| sent_pair && taken.current) {
            self.held = Some(Held {
                captured: pair.captured,
                policy: seen.policy,
                settings: pair.settings,
                epoch: pair.epoch,
                stood: seen.stood,
            });
        }
    }

    /// Counts the gap still open when the loop stops, from the last pair
    /// sent to now. A loop that ends by a panic outside the frame's `catch`,
    /// or that could not make its camera, does not get here.
    fn close_gap(&mut self, context: &Context) {
        let Some(prev) = self.last_pair else {
            return;
        };
        if let Some(bucket) = gap(prev, (context.clock)(), context.limits.output_limit) {
            context
                .shared
                .update_status(|status| status.timing.gaps[bucket] += 1);
        }
    }

    /// Sends the neutral frame, named `cause` in the status if the driver
    /// takes it, and has the cover forget its mask poses (before the status
    /// counts the frame).
    fn send_neutral(&mut self, context: &Context, cause: NeutralCause) {
        self.held = None;
        self.drop_matte();
        self.covers.forget_mask_poses();
        let now = (context.clock)();
        note_attempt(&mut self.last_attempt, now, context.limits.output_limit);
        let mut seen = None;
        let preview = &mut self.preview;
        let result = self.camera.send_with(|loan| {
            let id = loan.id();
            let frame = OutputFrame::neutral(loan);
            if let Some(tap) = preview {
                tap.offer(&frame, MaskHint::NoBlur, false);
            }
            let proof = frame.publish(id).ok()?;
            seen = Some(Seen::of(&proof, (false, false), false, None));
            Some(proof)
        });
        self.mask_shown = false;
        self.record(context, result, seen, false, Counts::default(), Some(cause));
    }

    /// Counts the outcome, and what was composed whatever the outcome. An
    /// output error is cleared only by a sent frame that was composed from a
    /// pair, not by the neutral frame sent because of it, so the report
    /// outlives its own fallback. `cause` names the frame if the driver
    /// took it and it is neutral with no fallback; any other frame taken
    /// clears the name, so it always describes `published`.
    fn record(
        &mut self,
        context: &Context,
        result: Result<SendOutcome, StageError>,
        seen: Option<Seen>,
        composed: bool,
        counts: Counts,
        cause: Option<NeutralCause>,
    ) {
        self.force_neutral = result.is_err();
        if result == Ok(SendOutcome::Sent) {
            self.neutral_after_start = false;
        }
        let waiting = self.waiting;
        let matte_lost = self.note_matte_lost(&result, seen);
        context.shared.update_status(|status| {
            status.background_waiting = waiting;
            status.composed_frames += 1;
            status.count_refusal(result == Ok(SendOutcome::Dropped));
            status.late += u64::from(counts.late);
            status.timing.sent_late += u64::from(counts.sent_late);
            if let Some(bucket) = counts.closed {
                status.timing.gaps[bucket] += 1;
            }
            if let Some(bucket) = counts.late_age {
                status.timing.late_ages[bucket] += 1;
            }
            if let Some(seen) = seen {
                status.composed = Some(seen.policy);
            }
            match result {
                Ok(SendOutcome::Sent) => {
                    status.published_mask_blurred = seen.is_some_and(|seen| seen.mask_blurred);
                    status.published_unmasked = seen.is_some_and(|seen| seen.unmasked);
                    status.matte_available = seen.is_some_and(|seen| seen.matte);
                    if let Some(seen) = seen {
                        status.published = Some(seen.policy);
                        status.fallback = seen.fallback;
                        status.published_stood = seen.stood;
                        status.neutral_sent += u64::from(seen.policy == PolicyOutput::Neutral);
                        let bare = seen.policy == PolicyOutput::Neutral && seen.fallback.is_none();
                        status.neutral_cause = cause.filter(|_| bare);
                        if let Some(cause) = status.neutral_cause {
                            // Before `sent` counts this frame: its ordinal.
                            status.neutral_at = status.sent;
                            status.neutral_causes.count(cause);
                        }
                        if seen.effect && seen.policy != PolicyOutput::Neutral {
                            status.timing.effect_frames += 1;
                            let size = seen.matte_index;
                            if let Some(slot) =
                                size.and_then(|i| status.timing.matte_frames.get_mut(i))
                            {
                                *slot += 1;
                            }
                            let age = seen.matte_age;
                            if let Some(cell) =
                                age.and_then(|i| status.timing.matte_ages.get_mut(i))
                            {
                                *cell += 1;
                            }
                            status.timing.matte_gaps += u64::from(matte_lost);
                        }
                    }
                    status.sent += 1;
                    if composed {
                        status.output = None;
                    }
                }
                Ok(SendOutcome::Dropped | SendOutcome::NotFeeding | SendOutcome::NothingToSend) => {
                    status.not_sent += 1;
                }
                Err(error) => status.output = Some(error),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU8;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Duration;

    use garim_capture::fake::open_fake;
    use garim_capture::fake::{FakeCamera as CaptureCamera, FakeCapture, FakePicture, Layout};
    use garim_capture::{FrameReceiver, PooledFrame};
    use garim_core::test_support::{fake_plan, fake_plan_standing, region_drawn};
    use garim_core::{
        CaptureErrorKind, CaptureTime, Cover, CoverInput, CoverMargin, CoverPlan, CoverStyle,
        FaceLostSetting, Fallback, FrameMut, FrameSize, Matte, PixelRect, PolicyConfig,
        PolicyOutput, Recovery, RegionDraw, Stage, StageError,
    };
    use garim_render::{FrameCover, RenderSettings};
    use garim_vcam::VirtualCamera as _;
    use garim_vcam::fake::FakeCamera;

    use super::{
        COVER_FATAL, Counts, Covers, Held, LATE, Output, Timeout, age_limit, gap, may_hold,
        next_wait, note_attempt, on_timeout, too_old,
    };
    use crate::pipeline::handoff::{Pair, Slot};
    use crate::pipeline::preview::{self, MaskHint, PreviewReader, PreviewTap};
    use crate::pipeline::status::{NeutralCause, Status};
    use crate::pipeline::{Context, Limits, Settings, Shared, lock};

    const SEND_FAILED: StageError = StageError {
        stage: Stage::Output,
        recovery: Recovery::Retry,
    };

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn at(millis: u64) -> CaptureTime {
        CaptureTime::from_duration(ms(millis))
    }

    fn settings() -> Settings {
        crate::settings::UserSettings::default().pipeline(false)
    }

    fn held() -> Held {
        Held {
            captured: at(0),
            policy: PolicyOutput::Covered,
            settings: settings(),
            epoch: 3,
            stood: false,
        }
    }

    const BUILD_RESTART: StageError = StageError {
        stage: Stage::Render,
        recovery: Recovery::Restart,
    };

    /// The error a cover build stands on is found without the settings it
    /// was tried with: a `Fatal` build for one kind with no cover held is
    /// `COVER_FATAL`; a back-off that follows it, for another kind, is the
    /// more recent failure and is what stands; a cover held stands on
    /// nothing.
    #[test]
    fn standing_error_reports_a_back_off_that_follows_a_fatal_build() {
        let dental = settings().render;
        let three_panel = RenderSettings {
            mask_kind: garim_render::MaskKind::ThreePanel,
            ..dental
        };
        let mut answers = [Err(COVER_FATAL), Err(BUILD_RESTART), Ok(())].into_iter();
        let mut covers = Covers {
            make_cover: move |_| answers.next().unwrap_or(Ok(())),
            cover: None,
            fatal: None,
            backoff: None,
        };
        let wait = ms(100);
        assert_eq!(covers.standing_error(), None, "nothing failed yet");
        assert!(covers.cover_for(dental, at(0), wait).is_err());
        assert_eq!(covers.standing_error(), Some(COVER_FATAL));
        assert!(covers.cover_for(three_panel, at(0), wait).is_err());
        assert_eq!(covers.standing_error(), Some(BUILD_RESTART));
        assert!(covers.cover_for(three_panel, at(100), wait).is_ok());
        assert_eq!(covers.standing_error(), None, "a cover is held");
    }

    /// The other order: a back-off, then a `Fatal` build for another kind
    /// once the back-off allows a try. The `Fatal` failure is the more
    /// recent one and is what stands, not the back-off before it.
    #[test]
    fn standing_error_reports_a_fatal_build_that_follows_a_back_off() {
        let dental = settings().render;
        let three_panel = RenderSettings {
            mask_kind: garim_render::MaskKind::ThreePanel,
            ..dental
        };
        let mut answers = [Err(BUILD_RESTART), Err(COVER_FATAL)].into_iter();
        let mut covers = Covers {
            make_cover: move |_| answers.next().unwrap_or(Ok(())),
            cover: None,
            fatal: None,
            backoff: None,
        };
        let wait = ms(100);
        assert!(covers.cover_for(dental, at(0), wait).is_err());
        assert_eq!(covers.standing_error(), Some(BUILD_RESTART));
        assert!(covers.cover_for(three_panel, at(100), wait).is_err());
        assert_eq!(covers.standing_error(), Some(COVER_FATAL));
    }

    #[test]
    fn a_gap_counts_only_when_longer_than_the_limit() {
        let limit = Duration::from_millis(100);
        let prev = CaptureTime::from_duration(Duration::from_secs(1));
        let at = |since: Duration| CaptureTime::from_duration(Duration::from_secs(1) + since);
        assert_eq!(gap(prev, at(limit), limit), None);
        assert_eq!(
            gap(prev, at(limit + Duration::from_nanos(1)), limit),
            Some(0)
        );
        assert_eq!(gap(prev, at(Duration::from_millis(700)), limit), Some(1));
    }

    #[test]
    fn next_wait_is_the_shorter_of_the_refresh_and_what_remains_of_the_limit() {
        let (refresh, limit) = (ms(45), ms(100));
        assert_eq!(next_wait(refresh, limit, Duration::ZERO), refresh);
        assert_eq!(next_wait(refresh, limit, ms(45)), ms(45));
        assert_eq!(next_wait(refresh, limit, ms(90)), ms(10));
        assert_eq!(next_wait(limit, limit, ms(30)), ms(70));
        assert_eq!(next_wait(refresh, limit, limit), Duration::ZERO);
        assert_eq!(next_wait(refresh, limit, ms(150)), Duration::ZERO);
    }

    #[test]
    fn too_old_at_the_limit_is_false_one_nanosecond_later_true_and_an_uncomputable_age_is_too_old()
    {
        let limit = Duration::from_secs(1);
        let captured = at(1000);
        assert!(!too_old(captured, captured, limit));
        assert!(!too_old(at(2000), captured, limit));
        let later = CaptureTime::from_duration(ms(2000) + Duration::from_nanos(1));
        assert!(too_old(later, captured, limit));
        assert!(
            too_old(at(999), captured, limit),
            "a clock before the capture"
        );
    }

    /// Each condition fails alone; with all of them met the frame may be
    /// held, and a freeze drawn solid is sealed as the solid cover and may
    /// be held too.
    #[test]
    fn may_hold_refuses_each_condition_alone() {
        let (held, current) = (held(), settings());
        assert!(may_hold(&held, current, 3, false, false));
        let solid = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);
        let solid = Held {
            policy: solid,
            ..held
        };
        assert!(may_hold(&solid, current, 3, false, false));
        for policy in [
            PolicyOutput::Neutral,
            PolicyOutput::FaceNotFound(FaceLostSetting::Freeze),
        ] {
            let refused = Held { policy, ..held };
            assert!(!may_hold(&refused, current, 3, false, false), "{policy:?}");
        }
        let margin = if current.margin == CoverMargin::Snug {
            CoverMargin::Generous
        } else {
            CoverMargin::Snug
        };
        let other = Settings { margin, ..current };
        assert!(!may_hold(&held, other, 3, false, false), "the margin");
        assert!(!may_hold(&held, current, 4, false, false), "the epoch");
        assert!(!may_hold(&held, current, 3, true, false), "a send error");
        assert!(!may_hold(&held, current, 3, false, true), "a start");
        let stood = Held {
            stood: true,
            ..held
        };
        assert!(!may_hold(&stood, current, 3, false, false), "a stood frame");
    }

    #[test]
    fn on_timeout_reaches_the_limit_only_at_the_limit() {
        let limit = ms(100);
        assert_eq!(
            on_timeout(Duration::ZERO, ms(45), limit),
            Timeout::Below(ms(45))
        );
        assert_eq!(on_timeout(ms(45), ms(45), limit), Timeout::Below(ms(90)));
        assert_eq!(on_timeout(ms(90), ms(10), limit), Timeout::Limit);
        assert_eq!(on_timeout(Duration::ZERO, limit, limit), Timeout::Limit);
        // A refused refresh before the limit sends nothing: the wait after
        // it is what remains of the limit.
        let Timeout::Below(waited) = on_timeout(Duration::ZERO, ms(45), limit) else {
            panic!("the limit at 45 ms");
        };
        assert_eq!(next_wait(limit, limit, waited), ms(55));
    }

    #[test]
    fn an_attempt_later_than_the_limit_after_the_last_is_late() {
        let limit = ms(100);
        let mut last = None;
        assert!(!note_attempt(&mut last, at(0), limit), "the first attempt");
        assert!(!note_attempt(&mut last, at(100), limit));
        assert!(note_attempt(&mut last, at(201), limit));
        assert_eq!(last, Some(at(201)));
        assert!(note_attempt(&mut last, at(100), limit), "a clock behind");
    }

    /// The output's matte copy, as `Pipeline::start` makes it.
    fn matte() -> Matte {
        Matte::new(garim_vision::SEGMENT_WIDTH, garim_vision::SEGMENT_HEIGHT).unwrap()
    }

    /// The output's copy: one matte of each size.
    fn mattes() -> [Matte; 2] {
        super::super::matte::mattes().unwrap()
    }

    fn context(size: FrameSize) -> Context {
        let slot = Slot::new([CoverPlan::new(), CoverPlan::new()]);
        Context {
            shared: Arc::new(Shared::new(settings(), slot).unwrap()),
            size,
            limits: Limits {
                capture_timeout: ms(50),
                output_limit: ms(100),
            },
            policy: PolicyConfig::default(),
            clock: Arc::new(|| at(0)),
            // The capture timeout, as `Pipeline::start` gives it.
            frame_wait: ms(50),
        }
    }

    /// The fake transport cannot be told to fail once it runs on the
    /// output thread, so the refresh is driven here: a resend that fails
    /// ends the hold, reports the error, and owes the neutral frame.
    #[test]
    fn a_resend_error_makes_the_next_frame_neutral() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let no_cover = |_| -> Result<FrameCover, StageError> { Err(SEND_FAILED) };
        let mut output = Output::new(FakeCamera::new(size).unwrap(), no_cover, None, mattes());
        output.start(&context);
        output.send_neutral(&context, NeutralCause::StartUp);
        assert!(!output.force_neutral && !output.neutral_after_start);
        // The neutral frame left the transport something to send again; a
        // held record that may be sent again points at it.
        output.held = Some(Held { epoch: 0, ..held() });
        output.camera.fail_next_send(SEND_FAILED);
        assert!(
            output.refresh_tick(&context),
            "a failed resend is an attempt"
        );
        assert!(output.force_neutral);
        assert_eq!(output.held, None);
        let status = lock(&context.shared.status).0;
        assert_eq!(status.output, Some(SEND_FAILED));
        assert_eq!((status.composed_frames, status.sent), (2, 1));
        assert!(!output.refresh_tick(&context), "nothing is held");
    }

    /// A resend that answers `NotFeeding` (no transport does today; the
    /// trait rules it out) is an attempt that ends the hold and owes no
    /// neutral frame beyond the limit's.
    #[test]
    fn a_resend_answering_not_feeding_ends_the_hold() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let no_cover = |_| -> Result<FrameCover, StageError> { Err(SEND_FAILED) };
        let mut output = Output::new(FakeCamera::new(size).unwrap(), no_cover, None, mattes());
        output.start(&context);
        output.send_neutral(&context, NeutralCause::StartUp);
        output.held = Some(Held { epoch: 0, ..held() });
        output
            .camera
            .answer_next_resend(garim_vcam::SendOutcome::NotFeeding);
        assert!(
            output.refresh_tick(&context),
            "an answered resend is an attempt"
        );
        assert_eq!(output.held, None);
        assert!(!output.force_neutral && !output.neutral_after_start);
        let status = lock(&context.shared.status).0;
        assert_eq!(
            (
                status.composed_frames,
                status.sent,
                status.not_sent,
                status.output
            ),
            (2, 1, 0, None)
        );
        assert!(!output.refresh_tick(&context), "nothing is held");
    }

    /// Draws nothing; a capture error's pair never reaches it.
    struct NoDraw;

    impl Cover for NoDraw {
        fn cover(&mut self, _: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            Ok(())
        }
    }

    /// A pair composed neutral (here a capture error's) that the driver
    /// took leaves nothing held, so the loop waits for the limit, not for a
    /// refresh. The rig cannot see this: a neutral `held` sends nothing and
    /// changes no status, it only wakes the loop at the refresh.
    #[test]
    fn nothing_is_held_after_a_neutral_pair() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let cover = |_| -> Result<NoDraw, StageError> { Ok(NoDraw) };
        let mut output = Output::new(FakeCamera::new(size).unwrap(), cover, None, mattes());
        output.start(&context);
        output.send_neutral(&context, NeutralCause::StartUp);
        let pair = Pair {
            frame: Err(StageError::capture(CaptureErrorKind::Timeout)),
            plan: CoverPlan::new(),
            captured: at(0),
            settings: settings(),
            epoch: 0,
            masks_unavailable: false,
        };
        output.send_pair(&context, &pair);
        let status = lock(&context.shared.status).0;
        assert_eq!(
            (status.sent, status.published),
            (2, Some(PolicyOutput::Neutral))
        );
        assert_eq!(output.held, None);
    }

    /// Sends the kept frame at the plan's stand request whenever the plan
    /// carries one, as the health-mask cover does once it keeps a frame;
    /// otherwise draws nothing over the neutral fill.
    struct StandWhenAsked;

    impl Cover for StandWhenAsked {
        fn cover(&mut self, input: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            if input.stand().is_some() {
                input.stood();
            }
            Ok(())
        }
    }

    /// Frames of one fake camera, captured at the time a test names.
    struct Frames {
        camera: CaptureCamera,
        receiver: FrameReceiver,
        picture: FakePicture,
        _capture: FakeCapture,
    }

    impl Frames {
        fn new(size: FrameSize) -> Frames {
            let capture = FakeCapture::new();
            let (camera, mut receivers) = open_fake(&capture, size, NonZeroU8::MIN).unwrap();
            Frames {
                camera,
                receiver: receivers.remove(0),
                picture: FakePicture::marker(Layout::Bgra, size),
                _capture: capture,
            }
        }

        fn at(&mut self, millis: u64) -> PooledFrame {
            self.camera.deliver(&self.picture.picture(), at(millis));
            self.receiver.next_frame(Duration::from_secs(1)).unwrap()
        }
    }

    fn face() -> PixelRect {
        PixelRect {
            x: 8,
            y: 8,
            width: 16,
            height: 16,
        }
    }

    /// A pair of the frame captured at 0 ms under `settings()`, with one
    /// face region drawn `draw`, asking to stand when `stand` is true.
    fn pair_of(frames: &mut Frames, draw: RegionDraw, stand: bool) -> Pair {
        let frame = frames.at(0);
        let region = region_drawn(face(), None, None, draw).unwrap();
        let policy = PolicyOutput::Covered;
        let plan = if stand {
            fake_plan_standing(frame.stamp(), policy, &[region], at(0))
        } else {
            fake_plan(frame.stamp(), policy, &[region])
        };
        Pair {
            frame: Ok(frame),
            plan,
            captured: at(0),
            settings: settings(),
            epoch: 0,
            masks_unavailable: false,
        }
    }

    /// The output limit for a plan that asks to stand, whether or not the
    /// cover then stands; the hold bound for the same plan without the
    /// request; the output limit for the freeze.
    #[test]
    fn age_limit_is_the_output_limit_for_a_plan_with_a_stand_request() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let limits = &context.limits;
        assert!(limits.output_limit < limits.hold_bound());
        let mut frames = Frames::new(size);
        let standing = pair_of(&mut frames, RegionDraw::AsStyle, true);
        assert_eq!(
            age_limit(limits, &standing, settings()),
            limits.output_limit
        );
        let live = pair_of(&mut frames, RegionDraw::AsStyle, false);
        assert_eq!(age_limit(limits, &live, settings()), limits.hold_bound());
        let stamp = live.plan.stamp().unwrap();
        let freeze = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
        let frozen = Pair {
            plan: fake_plan(stamp, freeze, &[]),
            ..live
        };
        assert_eq!(age_limit(limits, &frozen, settings()), limits.output_limit);
    }

    /// The covering switch is part of the settings both checks compare
    /// whole: a frame held under one value is not sent again under the
    /// other, and a pair made under the other value is held to the output
    /// limit, as for any other change of settings.
    #[test]
    fn settings_with_another_covering_are_other_settings() {
        let (held, current) = (held(), settings());
        assert_eq!(current.covering, garim_core::Covering::On);
        let off = Settings {
            covering: garim_core::Covering::Off,
            ..current
        };
        assert!(may_hold(&held, current, 3, false, false), "the premise");
        assert!(!may_hold(&held, off, 3, false, false));
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let limits = &context.limits;
        let live = pair_of(&mut Frames::new(size), RegionDraw::AsStyle, false);
        assert_eq!(age_limit(limits, &live, current), limits.hold_bound());
        assert_eq!(age_limit(limits, &live, off), limits.output_limit);
    }

    /// The face-lost setting is part of the settings `may_hold` compares
    /// whole: a frame held under "show as is" is not sent again under
    /// another face-lost setting.
    #[test]
    fn settings_with_another_face_lost_are_other_settings() {
        let as_is = Settings {
            face_lost: FaceLostSetting::ShowAsIs,
            ..settings()
        };
        let held = Held {
            policy: PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs),
            settings: as_is,
            ..held()
        };
        let blurred = Settings {
            face_lost: FaceLostSetting::StrongBlur,
            ..as_is
        };
        assert!(may_hold(&held, as_is, 3, false, false), "the premise");
        assert!(!may_hold(&held, blurred, 3, false, false));
    }

    /// The output for `context`, with the neutral frame sent after its
    /// start, so the next pair the driver takes may be held. `cover` makes
    /// the cover for any render settings.
    fn started<C: Cover>(
        context: &Context,
        cover: impl Fn() -> C,
        preview: Option<PreviewTap>,
    ) -> Output<FakeCamera, C, impl FnMut(RenderSettings) -> Result<C, StageError>> {
        let make = move |_| Ok(cover());
        // The ring lets a test read each sent frame's policy and fallback.
        let camera = FakeCamera::new(context.size).unwrap().with_ring(64);
        let mut output = Output::new(camera, make, preview, mattes());
        output.start(context);
        output.send_neutral(context, NeutralCause::StartUp);
        output
    }

    #[test]
    fn a_stood_pair_sent_is_held_as_stood_and_not_sent_again() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let mut output = started(&context, || StandWhenAsked, None);
        let mut frames = Frames::new(size);
        output.send_pair(&context, &pair_of(&mut frames, RegionDraw::AsStyle, true));
        assert_eq!(output.held.map(|held| held.stood), Some(true));
        let status = lock(&context.shared.status).0;
        assert_eq!(status.published, Some(PolicyOutput::Covered));
        assert!(status.published_stood);
        assert!(
            !output.refresh_tick(&context),
            "a stood frame was sent again"
        );
        assert_eq!(output.held, None);
        assert_eq!(lock(&context.shared.status).0.timing.resent, 0);
        output.send_neutral(&context, NeutralCause::NoPairInTime);
        assert!(
            !lock(&context.shared.status).0.published_stood,
            "the neutral frame sent after it did not stand"
        );
    }

    /// Advances the test clock to `to` inside `cover()`, as a draw that
    /// takes that long does, then stands at the plan's request.
    struct StandsLate {
        now: Arc<AtomicU64>,
        to: u64,
    }

    impl Cover for StandsLate {
        fn cover(&mut self, input: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            self.now.store(self.to, Ordering::SeqCst);
            if input.stand().is_some() {
                input.stood();
            }
            Ok(())
        }
    }

    /// `context(size)` with a clock that reads `now` in milliseconds.
    fn context_reading(size: FrameSize, now: &Arc<AtomicU64>) -> Context {
        let now = Arc::clone(now);
        Context {
            clock: Arc::new(move || at(now.load(Ordering::SeqCst))),
            ..context(size)
        }
    }

    /// A stand pair is held to the output limit, not the hold bound: older
    /// than the limit at the take it goes out neutral; fresh at the take but
    /// past the limit after its draw it is sealed neutral as late. Neither
    /// is stood or held.
    #[test]
    fn a_stand_pair_older_than_the_output_limit_is_neutral_and_one_that_turns_late_while_drawn_is_too()
     {
        let size = FrameSize::new(64, 48).unwrap();
        let now = Arc::new(AtomicU64::new(0));
        let context = context_reading(size, &now);
        let limits = context.limits;
        // Between the output limit (100 ms) and the hold bound (1 s).
        let between = 150;
        assert!(ms(between) > limits.output_limit && ms(between) < limits.hold_bound());
        let stands = || StandsLate {
            now: Arc::clone(&now),
            to: between,
        };
        let mut frames = Frames::new(size);

        let mut output = started(&context, stands, None);
        now.store(between, Ordering::SeqCst);
        output.send_pair(&context, &pair_of(&mut frames, RegionDraw::AsStyle, true));
        let status = lock(&context.shared.status).0;
        assert_eq!(
            (status.published, status.published_stood),
            (Some(PolicyOutput::Neutral), false),
            "late at the take"
        );
        assert_eq!(output.held, None);

        now.store(0, Ordering::SeqCst);
        let mut output = started(&context, stands, None);
        output.send_pair(&context, &pair_of(&mut frames, RegionDraw::AsStyle, true));
        let status = lock(&context.shared.status).0;
        assert_eq!(
            (status.published, status.fallback, status.published_stood),
            (
                Some(PolicyOutput::Neutral),
                Some(Fallback::CoverFailed(LATE)),
                false
            ),
            "late after the draw"
        );
        assert_eq!(output.held, None);
    }

    /// A pair that asked to stand but that the cover drew live is a frame
    /// of its own capture and may be sent again.
    #[test]
    fn a_stand_pair_drawn_live_is_held_as_not_stood() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(size);
        output.send_pair(&context, &pair_of(&mut frames, RegionDraw::AsStyle, true));
        let held = output.held.unwrap();
        assert!(!held.stood);
        assert!(may_hold(&held, settings(), 0, false, false));
        assert!(!lock(&context.shared.status).0.published_stood);
        assert!(output.refresh_tick(&context));
        assert_eq!(lock(&context.shared.status).0.timing.resent, 1);
    }

    /// What the window is handed: `(stood, mask_hint)` of the newest
    /// picture.
    fn facts(reader: &mut PreviewReader) -> Option<(bool, MaskHint)> {
        reader
            .take()
            .map(|image| (image.stood(), image.mask_hint()))
    }

    fn wanted(size: FrameSize) -> (PreviewTap, PreviewReader) {
        let (tap, reader) = preview::pair(size).unwrap();
        reader.want(true);
        (tap, reader)
    }

    #[test]
    fn preview_image_carries_stood_with_the_picture() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let (tap, mut reader) = wanted(size);
        let mut output = started(&context, || StandWhenAsked, Some(tap));
        let mut frames = Frames::new(size);
        output.send_pair(&context, &pair_of(&mut frames, RegionDraw::AsStyle, true));
        assert_eq!(facts(&mut reader), Some((true, NO_BLUR)));
        output.send_pair(&context, &pair_of(&mut frames, RegionDraw::AsStyle, false));
        assert_eq!(facts(&mut reader), Some((false, NO_BLUR)));
        let (tap, mut reader) = wanted(size);
        let mut live = started(&context, || NoDraw, Some(tap));
        live.send_pair(&context, &pair_of(&mut frames, RegionDraw::AsStyle, true));
        assert_eq!(
            facts(&mut reader),
            Some((false, NO_BLUR)),
            "a request drawn live"
        );
    }

    const NO_BLUR: MaskHint = MaskHint::NoBlur;

    /// Fails every draw, so `compose` seals the frame neutral.
    struct FailsToDraw;

    impl Cover for FailsToDraw {
        fn cover(&mut self, _: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            Err(StageError {
                stage: Stage::Render,
                recovery: Recovery::Retry,
            })
        }
    }

    /// `settings()` with the cover's own render settings set to `style`
    /// and the health-mask hold to `mask_hold`.
    fn with_cover(style: CoverStyle, mask_hold: bool) -> Settings {
        let current = settings();
        let render = RenderSettings {
            style,
            mask_hold,
            ..current.render
        };
        Settings { render, ..current }
    }

    /// A blur hint only when the settings the cover is built for (those
    /// current when drawn, not the pair's) have the mask style's hold on,
    /// the frame did not stand, and a region was planned as a blur or the
    /// cover said it blurred a `Mask` region: then
    /// `Unavailable` when the pair says the landmark stage is closed, else
    /// `Blurred`. Every other case is the no-blur value whatever the flag.
    #[test]
    fn the_mask_hint_is_blurred_or_unavailable_only_with_a_blur_drawn_under_the_covers_own_switch()
    {
        assert_mask_hints(false, MaskHint::Blurred);
        assert_mask_hints(true, MaskHint::Unavailable);
    }

    /// Stands at the plan's stand request, as [`StandWhenAsked`]; otherwise
    /// says it drew every `Mask` region as its blur (as the health-mask
    /// cover does for a region with no pose), drawing nothing.
    struct StandsOrBlursMasks;

    impl Cover for StandsOrBlursMasks {
        fn cover(&mut self, input: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            if input.stand().is_some() {
                input.stood();
            } else if input
                .regions()
                .iter()
                .any(|region| matches!(region.draw(), RegionDraw::Mask(_)))
            {
                input.blurred_instead_of_mask();
            }
            Ok(())
        }
    }

    fn mask_region() -> RegionDraw {
        RegionDraw::Mask(garim_core::Slot::First)
    }

    /// The cases of the mask-hint test with pairs whose flag is `closed`;
    /// `blurred` is the hint of a frame drawn with a blur under the switch.
    fn assert_mask_hints(closed: bool, blurred: MaskHint) {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let (tap, mut reader) = wanted(size);
        let mut output = started(&context, || StandsOrBlursMasks, Some(tap));
        let mut frames = Frames::new(size);
        let mask = with_cover(CoverStyle::Mask, true);
        let blur_pair = |frames: &mut Frames, stand: bool| Pair {
            settings: mask,
            masks_unavailable: closed,
            ..pair_of(frames, RegionDraw::Blur, stand)
        };
        let send = |output: &mut Output<_, _, _>, current: Settings, pair: &Pair| {
            *lock(&context.shared.settings) = current;
            output.send_pair(&context, pair);
        };
        send(&mut output, mask, &blur_pair(&mut frames, false));
        assert_eq!(facts(&mut reader), Some((false, blurred)), "the switch on");
        let emoji = with_cover(CoverStyle::Emoji, true);
        send(&mut output, emoji, &blur_pair(&mut frames, false));
        assert_eq!(facts(&mut reader), Some((false, NO_BLUR)), "another style");
        let off = with_cover(CoverStyle::Mask, false);
        send(&mut output, off, &blur_pair(&mut frames, false));
        assert_eq!(facts(&mut reader), Some((false, NO_BLUR)), "the hold off");
        let as_style = Pair {
            settings: mask,
            masks_unavailable: closed,
            ..pair_of(&mut frames, RegionDraw::AsStyle, false)
        };
        send(&mut output, mask, &as_style);
        assert_eq!(facts(&mut reader), Some((false, NO_BLUR)), "no blur region");
        send(&mut output, mask, &blur_pair(&mut frames, true));
        assert_eq!(facts(&mut reader), Some((true, NO_BLUR)), "a stood frame");
        send(&mut output, mask, &blur_pair(&mut frames, false));
        assert_eq!(facts(&mut reader), Some((false, blurred)));
        // A plan with `Mask` regions only: the cover's own report alone
        // gives the blur hint, and only under the switch.
        let mask_pair = |frames: &mut Frames| Pair {
            settings: mask,
            masks_unavailable: closed,
            ..pair_of(frames, mask_region(), false)
        };
        send(&mut output, mask, &mask_pair(&mut frames));
        assert_eq!(facts(&mut reader), Some((false, blurred)), "the report");
        send(&mut output, emoji, &mask_pair(&mut frames));
        let emoji_hint = facts(&mut reader);
        assert_eq!(
            emoji_hint,
            Some((false, NO_BLUR)),
            "reported, another style"
        );
        send(&mut output, off, &mask_pair(&mut frames));
        let off_hint = facts(&mut reader);
        assert_eq!(off_hint, Some((false, NO_BLUR)), "reported, the hold off");
        output.send_neutral(&context, NeutralCause::NoPairInTime);
        let neutral = facts(&mut reader);
        assert_eq!(neutral, Some((false, NO_BLUR)), "the neutral frame");
        let (tap, mut reader) = wanted(size);
        let mut failing = started(&context, || FailsToDraw, Some(tap));
        *lock(&context.shared.settings) = mask;
        failing.send_pair(&context, &blur_pair(&mut frames, false));
        assert_eq!(
            lock(&context.shared.status).0.published,
            Some(PolicyOutput::Neutral)
        );
        let fell_back = facts(&mut reader);
        assert_eq!(fell_back, Some((false, NO_BLUR)), "a frame that fell back");
    }

    /// The status's flag follows the cover's report on each frame the
    /// driver took: set by a frame whose `Mask` region the cover blurred,
    /// cleared by the neutral frame sent after it and by a frame that stood.
    #[test]
    fn the_status_flag_clears_with_a_neutral_frame_or_a_stand() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let mut output = started(&context, || StandsOrBlursMasks, None);
        let mut frames = Frames::new(size);
        let flag = || status_of(&context).published_mask_blurred;
        output.send_pair(&context, &pair_of(&mut frames, mask_region(), false));
        assert!(flag(), "premise: the cover's report is published");
        output.send_neutral(&context, NeutralCause::NoPairInTime);
        assert!(!flag(), "the neutral frame");
        output.send_pair(&context, &pair_of(&mut frames, mask_region(), false));
        assert!(flag(), "premise: set again");
        output.send_pair(&context, &pair_of(&mut frames, mask_region(), true));
        assert!(status_of(&context).published_stood, "premise: it stood");
        assert!(!flag(), "a frame that stood");
    }

    /// The loop's log: one "output changed" line each time the cover's
    /// report changes from one sent frame to the next, none while it stays,
    /// and none for a region the plan itself drew as a blur. Driven on this
    /// thread, where the log of the status's writes is captured.
    #[test]
    fn a_mask_blurred_by_the_cover_is_logged_once_per_change() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let mut output = started(&context, || StandsOrBlursMasks, None);
        let mut frames = Frames::new(size);
        let draws = [
            mask_region(),
            mask_region(),
            RegionDraw::Blur,
            RegionDraw::Blur,
            mask_region(),
        ];
        let text = crate::test_log::captured(|| {
            for draw in draws {
                output.send_pair(&context, &pair_of(&mut frames, draw, false));
            }
        });
        let changes: Vec<bool> = text
            .lines()
            .filter(|line| line.contains("output changed"))
            .map(|line| line.contains(" mask_blurred=true "))
            .collect();
        assert_eq!(changes, [true, false, true], "{text}");
    }

    /// "a mask started" is logged once over ten masked frames in a row, and
    /// again on the first masked frame after a frame with no mask, after
    /// the neutral frame and after a frame that stood; never for a mask the
    /// cover drew as its blur. Driven on this thread, where the log is
    /// captured.
    #[test]
    fn a_mask_start_is_logged_once_per_run_of_masked_frames() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        assert!(settings().render.mask_hold, "premise: the hold is on");
        let mut output = started(&context, || StandWhenAsked, None);
        let mut frames = Frames::new(size);
        let starts = |text: &str| text.matches("a mask started").count();
        let text = crate::test_log::captured(|| {
            send_masked(&mut output, &context, &mut frames, 10);
        });
        assert_eq!(starts(&text), 1, "{text}");
        let text = crate::test_log::captured(|| {
            output.send_pair(&context, &pair_of(&mut frames, RegionDraw::Blur, false));
            send_masked(&mut output, &context, &mut frames, 2);
        });
        assert_eq!(starts(&text), 1, "after a frame with no mask: {text}");
        let text = crate::test_log::captured(|| {
            output.send_neutral(&context, NeutralCause::NoPairInTime);
            send_masked(&mut output, &context, &mut frames, 3);
        });
        assert_eq!(starts(&text), 1, "after the neutral frame: {text}");
        let text = crate::test_log::captured(|| {
            output.send_pair(&context, &pair_of(&mut frames, mask_region(), true));
            send_masked(&mut output, &context, &mut frames, 2);
        });
        assert_eq!(starts(&text), 1, "after a frame that stood: {text}");
        // A frame sent again between two masked frames composes nothing:
        // no line, and the bit stays as the frame's own send left it.
        let text = crate::test_log::captured(|| {
            assert!(output.refresh_tick(&context), "premise: sent again");
        });
        assert!(output.mask_shown, "the frame sent again changed the bit");
        let text = text
            + &crate::test_log::captured(|| {
                send_masked(&mut output, &context, &mut frames, 1);
            });
        assert_eq!(starts(&text), 0, "a frame sent again: {text}");
        // A plan with a `Mask` region drawn by a cover built for another
        // style, or with the hold off: no mask, so no line.
        output.send_neutral(&context, NeutralCause::NoPairInTime);
        let others = [
            with_cover(CoverStyle::Mosaic, true),
            with_cover(CoverStyle::Mask, false),
        ];
        for current in others {
            *lock(&context.shared.settings) = current;
            let text = crate::test_log::captured(|| {
                send_masked(&mut output, &context, &mut frames, 2);
            });
            assert_eq!(starts(&text), 0, "{:?}: {text}", current.render);
        }
        *lock(&context.shared.settings) = settings();
        let mut blurring = started(&context, || StandsOrBlursMasks, None);
        let text = crate::test_log::captured(|| {
            send_masked(&mut blurring, &context, &mut frames, 3);
        });
        assert_eq!(starts(&text), 0, "a mask drawn as its blur: {text}");
    }

    /// Sends `n` pairs of one face planned masked.
    fn send_masked<C: Cover, F: FnMut(RenderSettings) -> Result<C, StageError>>(
        output: &mut Output<FakeCamera, C, F>,
        context: &Context,
        frames: &mut Frames,
        n: usize,
    ) {
        for _ in 0..n {
            output.send_pair(context, &pair_of(frames, mask_region(), false));
        }
    }

    /// A frame sent again is the same frame: its send is counted and the
    /// flag stays what that frame's own send wrote (no line is logged for
    /// it either).
    #[test]
    fn a_frame_sent_again_leaves_the_flag_as_it_was() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let mut output = started(&context, || StandsOrBlursMasks, None);
        let mut frames = Frames::new(size);
        output.send_pair(&context, &pair_of(&mut frames, mask_region(), false));
        let before = status_of(&context);
        assert!(before.published_mask_blurred, "premise: set");
        assert!(output.refresh_tick(&context), "premise: sent again");
        let after = status_of(&context);
        assert_eq!(after.timing.resent, before.timing.resent + 1, "premise");
        assert_eq!(after.sent, before.sent + 1, "premise: counted");
        assert!(after.published_mask_blurred, "the resend changed the flag");
    }

    // A face left without its mask (ADR-0004's amendment of 2026-12-21):
    // the cover's reports `left_undrawn` and `stood_with_undrawn`, under a
    // plan the hold made with the landmark model's answers.

    /// As [`pair_of`], the plan marked as made with the landmark model's
    /// answers, as the hold's plans are while the model is available.
    fn marked_pair_of(frames: &mut Frames, draw: RegionDraw, stand: bool) -> Pair {
        use garim_core::test_support::{fake_plan_from_model, fake_plan_from_model_standing};
        let pair = pair_of(frames, draw, stand);
        let stamp = pair.plan.stamp().unwrap();
        let regions = pair.plan.regions();
        let plan = if stand {
            fake_plan_from_model_standing(stamp, PolicyOutput::Covered, regions, at(0))
        } else {
            fake_plan_from_model(stamp, PolicyOutput::Covered, regions)
        };
        Pair { plan, ..pair }
    }

    /// Stands at the plan's stand request on a frame with a face left
    /// undrawn; otherwise says it left a region undrawn, drawing nothing.
    struct LeavesUndrawn;

    impl Cover for LeavesUndrawn {
        fn cover(&mut self, input: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            if input.stand().is_some() {
                input.stood_with_undrawn();
            } else {
                input.left_undrawn();
            }
            Ok(())
        }
    }

    /// `Unmasked` for a live frame with a region left undrawn and for a
    /// frame that stood on such a kept frame, under the cover's switch;
    /// `Blurred` still for a mask the cover blurred, and nothing for a
    /// fully masked frame.
    #[test]
    fn the_hint_says_unmasked_for_a_live_and_a_stood_frame_and_not_for_a_blurred_one() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        *lock(&context.shared.settings) = with_cover(CoverStyle::Mask, true);
        let (tap, mut reader) = wanted(size);
        let mut output = started(&context, || LeavesUndrawn, Some(tap));
        let mut frames = Frames::new(size);
        for draw in [RegionDraw::Blur, mask_region()] {
            output.send_pair(&context, &marked_pair_of(&mut frames, draw, false));
            let live = facts(&mut reader);
            assert_eq!(live, Some((false, MaskHint::Unmasked)), "{draw:?}");
        }
        output.send_pair(&context, &marked_pair_of(&mut frames, mask_region(), true));
        let stood = facts(&mut reader);
        assert_eq!(stood, Some((true, MaskHint::Unmasked)), "a stood frame");
        let (tap, mut reader) = wanted(size);
        let mut blurring = started(&context, || StandsOrBlursMasks, Some(tap));
        blurring.send_pair(&context, &marked_pair_of(&mut frames, mask_region(), false));
        let blurred = facts(&mut reader);
        assert_eq!(blurred, Some((false, MaskHint::Blurred)), "a blurred mask");
    }

    #[test]
    fn a_fully_masked_frame_hint_is_not_unmasked() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        *lock(&context.shared.settings) = with_cover(CoverStyle::Mask, true);
        let (tap, mut reader) = wanted(size);
        let mut output = started(&context, || StandWhenAsked, Some(tap));
        let mut frames = Frames::new(size);
        output.send_pair(&context, &marked_pair_of(&mut frames, mask_region(), false));
        assert_eq!(facts(&mut reader), Some((false, NO_BLUR)));
    }

    /// 흐림 with no matte: the cover draws the whole strong blur and
    /// reports nothing (`garim-render`'s
    /// `under_blur_with_no_matte_an_undrawn_region_is_not_reported_bare`);
    /// the hint reads the plan's `Blur` region as today: blurred, which is
    /// true of every face in that frame.
    #[test]
    fn under_blur_with_no_matte_the_hint_says_blurred_not_unmasked() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let current = with_cover(CoverStyle::Mask, true);
        let render = RenderSettings {
            background: BackgroundEffect::Blur,
            ..current.render
        };
        *lock(&context.shared.settings) = Settings { render, ..current };
        let (tap, mut reader) = wanted(size);
        let mut output = started(&context, || StandWhenAsked, Some(tap));
        let mut frames = Frames::new(size);
        let pair = marked_pair_of(&mut frames, RegionDraw::Blur, false);
        output.send_pair(&context, &pair);
        assert_eq!(facts(&mut reader), Some((false, MaskHint::Blurred)));
    }

    /// The status's flag `published_unmasked` follows the cover's reports
    /// on each frame the driver took, the stood one included, and is logged
    /// once per change.
    #[test]
    fn an_unmasked_face_is_logged_once_per_change() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let mut output = started(&context, || LeavesUndrawn, None);
        let mut frames = Frames::new(size);
        let flag = |context: &Context| status_of(context).published_unmasked;
        let sends = [(true, false), (true, false), (false, false), (true, true)];
        let mut flags = Vec::new();
        let text = crate::test_log::captured(|| {
            for (marked, stand) in sends {
                let pair = if marked {
                    marked_pair_of(&mut frames, mask_region(), stand)
                } else {
                    pair_of(&mut frames, RegionDraw::AsStyle, false)
                };
                output.send_pair(&context, &pair);
                flags.push(flag(&context));
            }
        });
        // The unmarked pair's report is refused: the neutral frame.
        assert_eq!(flags, [true, true, false, true], "{text}");
        let changes: Vec<bool> = text
            .lines()
            .filter(|line| line.contains("output changed"))
            .map(|line| line.contains(" unmasked=true "))
            .collect();
        assert_eq!(changes, [true, false, true], "{text}");
    }

    /// Panics in `cover` while `panicking` is set; otherwise draws nothing.
    struct PanicsWhenSet {
        panicking: Arc<AtomicBool>,
    }

    impl Cover for PanicsWhenSet {
        fn cover(&mut self, _: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            assert!(
                !self.panicking.load(Ordering::SeqCst),
                "the fake cover fails"
            );
            Ok(())
        }
    }

    /// A cover that panics frame after frame logs once; a frame handled
    /// without a panic re-arms the line.
    #[test]
    fn a_cover_that_panics_on_every_frame_is_logged_once() {
        const MESSAGE: &str = "the cover panicked";
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let panicking = Arc::new(AtomicBool::new(true));
        let builds = Arc::new(AtomicU64::new(0));
        let cover = {
            let (panicking, builds) = (Arc::clone(&panicking), Arc::clone(&builds));
            move || {
                builds.fetch_add(1, Ordering::SeqCst);
                PanicsWhenSet {
                    panicking: Arc::clone(&panicking),
                }
            }
        };
        let mut output = started(&context, cover, None);
        let mut frames = Frames::new(size);
        let built = || builds.load(Ordering::SeqCst);
        let text = crate::test_log::captured(|| {
            for _ in 0..3 {
                let before = built();
                output.send_pair(&context, &ordinary(&mut frames));
                assert!(built() > before, "the cover was not built for this pair");
            }
        });
        assert_eq!(text.matches(MESSAGE).count(), 1, "{text}");
        panicking.store(false, Ordering::SeqCst);
        let observer = output.camera.observer();
        let sent = observer.sent();
        let text_clean = crate::test_log::captured(|| {
            output.send_pair(&context, &ordinary(&mut frames));
        });
        assert_eq!(observer.sent(), sent + 1, "the clean pair was not sent");
        let last = observer.record(sent).unwrap();
        assert_eq!(last.policy, PolicyOutput::Covered, "the clean pair");
        assert_eq!(text_clean.matches(MESSAGE).count(), 0, "{text_clean}");
        panicking.store(true, Ordering::SeqCst);
        let text_again = crate::test_log::captured(|| {
            output.send_pair(&context, &ordinary(&mut frames));
        });
        assert_eq!(text_again.matches(MESSAGE).count(), 1, "{text_again}");
    }

    /// The twin of [`a_frame_sent_again_leaves_the_flag_as_it_was`].
    #[test]
    fn a_frame_sent_again_leaves_the_unmasked_flag_as_it_was() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let mut output = started(&context, || LeavesUndrawn, None);
        let mut frames = Frames::new(size);
        output.send_pair(&context, &marked_pair_of(&mut frames, mask_region(), false));
        let before = status_of(&context);
        assert!(before.published_unmasked, "premise: set");
        assert!(output.refresh_tick(&context), "premise: sent again");
        let after = status_of(&context);
        assert_eq!(after.timing.resent, before.timing.resent + 1, "premise");
        assert!(after.published_unmasked, "the resend changed the flag");
    }

    /// A frame with a face left without its mask is not a masked frame for
    /// the "a mask started" line.
    #[test]
    fn a_mask_start_is_not_logged_for_a_frame_left_undrawn() {
        let size = FrameSize::new(64, 48).unwrap();
        let context = context(size);
        let mut output = started(&context, || LeavesUndrawn, None);
        let mut frames = Frames::new(size);
        let text = crate::test_log::captured(|| {
            for _ in 0..3 {
                output.send_pair(&context, &marked_pair_of(&mut frames, mask_region(), false));
            }
        });
        assert_eq!(text.matches("a mask started").count(), 0, "{text}");
    }

    const TIMEOUT: StageError = StageError::capture(CaptureErrorKind::Timeout);
    const NOT_FOUND: StageError = StageError::capture(CaptureErrorKind::NotFound);
    /// A cover build that fails without `Fatal`: the cover is in back-off.
    const BUILD_FAILED: StageError = StageError {
        stage: Stage::Render,
        recovery: Recovery::Retry,
    };

    fn status_of(context: &Context) -> Status {
        lock(&context.shared.status).0
    }

    fn cause_of(context: &Context) -> Option<NeutralCause> {
        status_of(context).neutral_cause
    }

    /// A pair whose frame is the capture's `error`.
    fn error_pair(error: StageError) -> Pair {
        Pair {
            frame: Err(error),
            plan: CoverPlan::new(),
            captured: at(0),
            settings: settings(),
            epoch: 0,
            masks_unavailable: false,
        }
    }

    /// An ordinary pair (one face, no stand request) captured at 0 ms.
    fn ordinary(frames: &mut Frames) -> Pair {
        pair_of(frames, RegionDraw::AsStyle, false)
    }

    /// A pair of a frame captured at 0 ms whose plan is `policy` with no
    /// region.
    fn planned(frames: &mut Frames, policy: PolicyOutput) -> Pair {
        let pair = ordinary(frames);
        let stamp = pair.plan.stamp().unwrap();
        Pair {
            plan: fake_plan(stamp, policy, &[]),
            ..pair
        }
    }

    /// The output for `context` whose every cover build fails with
    /// `BUILD_FAILED`, after its start-up neutral frame.
    fn without_cover(
        context: &Context,
    ) -> Output<FakeCamera, NoDraw, impl FnMut(RenderSettings) -> Result<NoDraw, StageError>> {
        let make = |_| Err(BUILD_FAILED);
        let camera = FakeCamera::new(context.size).unwrap().with_ring(64);
        let mut output = Output::new(camera, make, None, mattes());
        output.start(context);
        output.send_neutral(context, NeutralCause::StartUp);
        output
    }

    /// Owes the neutral frame after a send error: a pair whose send fails.
    fn fail_a_send<C: Cover, F>(output: &mut Output<FakeCamera, C, F>, context: &Context)
    where
        F: FnMut(RenderSettings) -> Result<C, StageError>,
    {
        let mut frames = Frames::new(context.size);
        output.camera.fail_next_send(SEND_FAILED);
        output.send_pair(context, &ordinary(&mut frames));
        assert!(output.force_neutral);
    }

    /// A neutral frame owed after a start that opened a new feed: the feed
    /// stops and the next start opens it again.
    #[test]
    fn the_neutral_owed_after_a_new_feed_is_named() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        output.camera.stop();
        output.start(&context);
        assert!(output.neutral_after_start);
        let mut frames = Frames::new(context.size);
        output.send_pair(&context, &ordinary(&mut frames));
        assert_eq!(cause_of(&context), Some(NeutralCause::NewFeed));
    }

    #[test]
    fn the_neutral_owed_after_a_send_error_is_named() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(context.size);
        fail_a_send(&mut output, &context);
        output.send_pair(&context, &ordinary(&mut frames));
        assert_eq!(cause_of(&context), Some(NeutralCause::AfterSendError));
        // After a failed send again.
        output.send_pair(&context, &ordinary(&mut frames));
        assert!(output.held.is_some());
        output.camera.fail_next_send(SEND_FAILED);
        assert!(output.refresh_tick(&context));
        output.send_pair(&context, &ordinary(&mut frames));
        assert_eq!(cause_of(&context), Some(NeutralCause::AfterSendError));
    }

    /// Between the output limit (100 ms) and the hold bound (1 s).
    const BETWEEN: u64 = 150;

    #[test]
    fn a_stand_or_freeze_pair_too_old_is_named_by_the_output_limit() {
        let size = FrameSize::new(64, 48).unwrap();
        let now = Arc::new(AtomicU64::new(0));
        let context = context_reading(size, &now);
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(size);
        let stand = pair_of(&mut frames, RegionDraw::AsStyle, true);
        let freeze = planned(
            &mut frames,
            PolicyOutput::FaceNotFound(FaceLostSetting::Freeze),
        );
        now.store(BETWEEN, Ordering::SeqCst);
        for pair in [stand, freeze] {
            output.send_neutral(&context, NeutralCause::NoPairInTime);
            output.send_pair(&context, &pair);
            assert_eq!(cause_of(&context), Some(NeutralCause::TooOldAtOutputLimit));
        }
    }

    #[test]
    fn an_ordinary_pair_too_old_is_named_by_the_hold_bound() {
        let size = FrameSize::new(64, 48).unwrap();
        let now = Arc::new(AtomicU64::new(0));
        let context = context_reading(size, &now);
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(size);
        let pair = ordinary(&mut frames);
        now.store(1500, Ordering::SeqCst);
        output.send_pair(&context, &pair);
        assert_eq!(cause_of(&context), Some(NeutralCause::TooOldAtHoldBound));
    }

    /// With an output limit of a second the two limits are equal: only the
    /// branch that chose the limit tells the two names apart.
    #[test]
    fn a_pair_too_old_is_named_by_the_branch_even_when_hold_bound_equals_output_limit() {
        let size = FrameSize::new(64, 48).unwrap();
        let now = Arc::new(AtomicU64::new(0));
        let context = Context {
            limits: Limits {
                capture_timeout: ms(50),
                output_limit: ms(1000),
            },
            ..context_reading(size, &now)
        };
        assert_eq!(context.limits.hold_bound(), context.limits.output_limit);
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(size);
        let stand = pair_of(&mut frames, RegionDraw::AsStyle, true);
        let live = ordinary(&mut frames);
        now.store(1500, Ordering::SeqCst);
        output.send_pair(&context, &stand);
        assert_eq!(cause_of(&context), Some(NeutralCause::TooOldAtOutputLimit));
        output.send_pair(&context, &live);
        assert_eq!(cause_of(&context), Some(NeutralCause::TooOldAtHoldBound));
    }

    /// An ordinary pair made under settings that changed before its take is
    /// held to the output limit, not the hold bound, and named by it.
    #[test]
    fn a_pair_too_old_under_changed_settings_is_named_by_the_output_limit() {
        let size = FrameSize::new(64, 48).unwrap();
        let now = Arc::new(AtomicU64::new(0));
        let context = context_reading(size, &now);
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(size);
        let pair = ordinary(&mut frames);
        let changed = with_cover(CoverStyle::Emoji, !pair.settings.render.mask_hold);
        assert_ne!(pair.settings, changed);
        *lock(&context.shared.settings) = changed;
        now.store(BETWEEN, Ordering::SeqCst);
        output.send_pair(&context, &pair);
        assert_eq!(cause_of(&context), Some(NeutralCause::TooOldAtOutputLimit));
    }

    #[test]
    fn the_end_of_a_hold_is_named() {
        let size = FrameSize::new(64, 48).unwrap();
        let now = Arc::new(AtomicU64::new(0));
        let context = context_reading(size, &now);
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(size);
        output.send_pair(&context, &ordinary(&mut frames));
        assert!(output.held.is_some());
        now.store(1500, Ordering::SeqCst);
        assert!(output.refresh_tick(&context));
        assert_eq!(cause_of(&context), Some(NeutralCause::HoldEnded));
    }

    #[test]
    fn no_pair_in_time_is_named() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        output.after_wait(&context, Timeout::Limit);
        assert_eq!(cause_of(&context), Some(NeutralCause::NoPairInTime));
    }

    #[test]
    fn a_capture_timeout_pair_is_named() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        output.send_pair(&context, &error_pair(TIMEOUT));
        assert_eq!(cause_of(&context), Some(NeutralCause::CaptureTimeout));
    }

    #[test]
    fn a_capture_error_pair_is_named() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        output.send_pair(&context, &error_pair(NOT_FOUND));
        assert_eq!(cause_of(&context), Some(NeutralCause::CaptureError));
    }

    #[test]
    fn a_cover_that_cannot_be_built_is_named() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = without_cover(&context);
        let mut frames = Frames::new(context.size);
        output.send_pair(&context, &ordinary(&mut frames));
        assert_eq!(cause_of(&context), Some(NeutralCause::CoverUnavailable));
    }

    /// The start-up neutral frame is dropped while the start answered `Ok`:
    /// the neutral frame stays owed and the next pair's is the new feed's.
    #[test]
    fn the_start_up_neutral_not_delivered_makes_the_next_new_feed() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let camera = FakeCamera::new(context.size).unwrap();
        let mut output = Output::new(camera, |_| Ok(NoDraw), None, mattes());
        output.camera.set_room(false);
        output.start(&context);
        output.send_neutral(&context, NeutralCause::StartUp);
        assert!(output.neutral_after_start);
        assert_eq!(cause_of(&context), None);
        output.camera.set_room(true);
        let mut frames = Frames::new(context.size);
        output.send_pair(&context, &ordinary(&mut frames));
        assert_eq!(cause_of(&context), Some(NeutralCause::NewFeed));
    }

    #[test]
    fn the_limit_names_no_pair_in_time_although_its_start_opened_a_feed() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        output.camera.stop();
        output.after_wait(&context, Timeout::Limit);
        assert!(!output.neutral_after_start, "the owed frame was this one");
        assert_eq!(cause_of(&context), Some(NeutralCause::NoPairInTime));
    }

    /// The refresh's own start opens a new feed and sends nothing; the
    /// neutral frame at the limit after it is the limit's.
    #[test]
    fn a_refresh_whose_start_opened_a_feed_leaves_the_limit_to_name_no_pair_in_time() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(context.size);
        output.send_pair(&context, &ordinary(&mut frames));
        output.camera.stop();
        let sent = status_of(&context).sent;
        assert!(!output.refresh_tick(&context), "nothing sent");
        assert_eq!(status_of(&context).sent, sent);
        assert_eq!(cause_of(&context), None, "the pair's frame stands");
        output.after_wait(&context, Timeout::Limit);
        assert_eq!(cause_of(&context), Some(NeutralCause::NoPairInTime));
    }

    #[test]
    fn a_pair_too_old_under_an_owed_neutral_is_named_too_old() {
        let size = FrameSize::new(64, 48).unwrap();
        let now = Arc::new(AtomicU64::new(0));
        let context = context_reading(size, &now);
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(size);
        let pair = ordinary(&mut frames);
        fail_a_send(&mut output, &context);
        now.store(1500, Ordering::SeqCst);
        output.send_pair(&context, &pair);
        assert_eq!(cause_of(&context), Some(NeutralCause::TooOldAtHoldBound));
    }

    /// The start-up neutral frame is dropped (a new feed owed), then the
    /// owed frame's own send fails (a send error owed too).
    #[test]
    fn both_owed_flags_name_after_send_error() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let camera = FakeCamera::new(context.size).unwrap();
        let mut output = Output::new(camera, |_| Ok(NoDraw), None, mattes());
        output.camera.set_room(false);
        output.start(&context);
        output.send_neutral(&context, NeutralCause::StartUp);
        output.camera.set_room(true);
        let mut frames = Frames::new(context.size);
        output.camera.fail_next_send(SEND_FAILED);
        output.send_pair(&context, &ordinary(&mut frames));
        assert!(output.force_neutral && output.neutral_after_start);
        output.send_pair(&context, &ordinary(&mut frames));
        assert_eq!(cause_of(&context), Some(NeutralCause::AfterSendError));
    }

    #[test]
    fn a_capture_timeout_pair_under_an_owed_neutral_is_named_capture_timeout() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        fail_a_send(&mut output, &context);
        output.send_pair(&context, &error_pair(TIMEOUT));
        assert_eq!(cause_of(&context), Some(NeutralCause::CaptureTimeout));
    }

    #[test]
    fn a_capture_timeout_pair_with_the_cover_in_backoff_is_named_capture_timeout() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = without_cover(&context);
        output.send_pair(&context, &error_pair(TIMEOUT));
        assert_eq!(cause_of(&context), Some(NeutralCause::CaptureTimeout));
    }

    #[test]
    fn a_capture_error_pair_under_an_owed_neutral_or_with_the_cover_unavailable_is_named_capture_error()
     {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        fail_a_send(&mut output, &context);
        output.send_pair(&context, &error_pair(NOT_FOUND));
        assert_eq!(cause_of(&context), Some(NeutralCause::CaptureError));
        let context = self::context(FrameSize::new(64, 48).unwrap());
        let mut output = without_cover(&context);
        output.send_pair(&context, &error_pair(NOT_FOUND));
        assert_eq!(cause_of(&context), Some(NeutralCause::CaptureError));
    }

    /// The cover is asked for before the plan is looked at: a neutral plan
    /// met while the cover is in back-off leaves as a bare neutral frame.
    #[test]
    fn a_policy_neutral_pair_with_the_cover_unavailable_is_named_cover_unavailable() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = without_cover(&context);
        let mut frames = Frames::new(context.size);
        output.send_pair(&context, &planned(&mut frames, PolicyOutput::Neutral));
        let status = status_of(&context);
        assert_eq!(status.fallback, None);
        assert_eq!(status.neutral_cause, Some(NeutralCause::CoverUnavailable));
    }

    #[test]
    fn a_policy_neutral_pair_under_an_owed_neutral_is_named_by_the_owed_cause() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(context.size);
        fail_a_send(&mut output, &context);
        output.send_pair(&context, &planned(&mut frames, PolicyOutput::Neutral));
        let status = status_of(&context);
        assert_eq!(status.fallback, None);
        assert_eq!(status.neutral_cause, Some(NeutralCause::AfterSendError));
    }

    /// A covered frame, a neutral plan's frame (`NeutralPolicy`) and a
    /// cover-failed frame each clear the cause; the counts stay.
    #[test]
    fn the_cause_is_cleared_by_any_other_sent_frame() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(context.size);
        let pairs = [
            ordinary(&mut frames),
            planned(&mut frames, PolicyOutput::Neutral),
        ];
        for pair in &pairs {
            output.after_wait(&context, Timeout::Limit);
            assert_eq!(cause_of(&context), Some(NeutralCause::NoPairInTime));
            output.send_pair(&context, pair);
            assert_eq!(cause_of(&context), None, "{:?}", status_of(&context));
        }
        let mut failing = started(&context, || FailsToDraw, None);
        failing.after_wait(&context, Timeout::Limit);
        failing.send_pair(&context, &ordinary(&mut frames));
        let status = status_of(&context);
        assert!(matches!(status.fallback, Some(Fallback::CoverFailed(_))));
        assert_eq!(status.neutral_cause, None);
        assert_eq!(status.neutral_causes.of(NeutralCause::NoPairInTime), 3);
    }

    /// Dropped and failed neutral frames leave the cause, its ordinal and
    /// the counts as the last frame taken left them.
    #[test]
    fn a_neutral_frame_that_was_not_delivered_is_neither_named_nor_counted() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        let before = status_of(&context);
        assert_eq!(before.neutral_cause, Some(NeutralCause::StartUp));
        output.camera.set_room(false);
        output.after_wait(&context, Timeout::Limit);
        output.camera.set_room(true);
        output.camera.fail_next_send(SEND_FAILED);
        output.after_wait(&context, Timeout::Limit);
        let after = status_of(&context);
        assert_eq!(after.not_sent, before.not_sent + 1);
        assert_eq!(after.output, Some(SEND_FAILED));
        assert_eq!(
            (after.neutral_cause, after.neutral_at, after.neutral_causes),
            (
                before.neutral_cause,
                before.neutral_at,
                before.neutral_causes
            )
        );
    }

    /// The start-up frame is frame 0, a pair's frame 1, its send again 2,
    /// and the neutral frame at the limit 3.
    #[test]
    fn neutral_at_is_the_ordinal_of_the_frame_among_sent_frames() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        assert_eq!(status_of(&context).neutral_at, 0);
        let mut frames = Frames::new(context.size);
        output.send_pair(&context, &ordinary(&mut frames));
        assert!(output.refresh_tick(&context));
        assert_eq!(status_of(&context).timing.resent, 1);
        output.after_wait(&context, Timeout::Limit);
        let status = status_of(&context);
        assert_eq!((status.neutral_at, status.sent), (3, 4));
        assert_eq!(status.neutral_cause, Some(NeutralCause::NoPairInTime));
    }

    /// A run through several causes, frames that are not bare neutral, and
    /// frames not taken; the fake camera's record of each sent frame's
    /// policy and fallback is the oracle.
    #[test]
    fn the_per_cause_counts_add_up_to_the_bare_neutral_frames_sent() {
        let size = FrameSize::new(64, 48).unwrap();
        let now = Arc::new(AtomicU64::new(0));
        let context = context_reading(size, &now);
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(size);
        output.send_pair(&context, &ordinary(&mut frames));
        output.after_wait(&context, Timeout::Limit);
        output.send_pair(&context, &error_pair(TIMEOUT));
        output.send_pair(&context, &error_pair(NOT_FOUND));
        output.send_pair(&context, &planned(&mut frames, PolicyOutput::Neutral));
        output.camera.set_room(false);
        output.after_wait(&context, Timeout::Limit);
        output.camera.set_room(true);
        fail_a_send(&mut output, &context);
        output.send_pair(&context, &ordinary(&mut frames));
        output.send_pair(&context, &error_pair(TIMEOUT));
        let late = ordinary(&mut frames);
        now.store(1500, Ordering::SeqCst);
        output.send_pair(&context, &late);

        let status = status_of(&context);
        let observer = output.camera.observer();
        assert_eq!(observer.sent(), status.sent);
        let records: Vec<_> = (0..status.sent)
            .map(|n| observer.record(n).unwrap())
            .collect();
        let neutral = |fallback: bool| {
            records
                .iter()
                .filter(|sent| {
                    sent.policy == PolicyOutput::Neutral && sent.fallback.is_some() == fallback
                })
                .count() as u64
        };
        let counts = status.neutral_causes;
        assert_eq!(counts.total(), neutral(false));
        assert_eq!(counts.total(), status.neutral_sent - neutral(true));
        let expected = [
            (NeutralCause::StartUp, 1),
            (NeutralCause::NoPairInTime, 1),
            (NeutralCause::CaptureTimeout, 2),
            (NeutralCause::CaptureError, 1),
            (NeutralCause::AfterSendError, 1),
            (NeutralCause::TooOldAtHoldBound, 1),
        ];
        for cause in NeutralCause::ALL {
            let wanted = expected
                .iter()
                .find(|(named, _)| *named == cause)
                .map_or(0, |(_, n)| *n);
            assert_eq!(counts.of(cause), wanted, "{cause:?}");
        }
    }

    /// A camera gone: its timeout hook answers a standing error after each
    /// capture timeout, so error pairs alternate with the wait's limit, and
    /// the cause alternates with them. Only the change to neutral logs.
    #[test]
    fn a_camera_gone_with_its_hook_error_logs_no_line_per_frame() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(context.size);
        output.send_pair(&context, &ordinary(&mut frames));
        let text = crate::test_log::captured(|| {
            for _ in 0..5 {
                output.send_pair(&context, &error_pair(NOT_FOUND));
                output.after_wait(&context, Timeout::Limit);
            }
        });
        let changes = text.matches("output changed").count();
        assert_eq!(changes, 1, "{text}");
        let counts = status_of(&context).neutral_causes;
        assert_eq!(counts.of(NeutralCause::CaptureError), 5);
        assert_eq!(counts.of(NeutralCause::NoPairInTime), 5);
    }

    /// `(refused_runs, refused_in_run)` of the status.
    fn refusals(context: &Context) -> (u64, u64) {
        let status = status_of(context);
        (status.refused_runs, status.refused_in_run)
    }

    /// The output after its start-up frame and one refused pair: a run of
    /// one.
    fn refusing(
        context: &Context,
    ) -> Output<FakeCamera, NoDraw, impl FnMut(RenderSettings) -> Result<NoDraw, StageError>> {
        let mut output = started(context, || NoDraw, None);
        output.camera.set_room(false);
        let mut frames = Frames::new(context.size);
        output.send_pair(context, &ordinary(&mut frames));
        assert_eq!(refusals(context), (1, 1));
        output
    }

    #[test]
    fn a_run_of_refusals_is_counted_and_a_new_run_raises_the_run_counter() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        assert_eq!(refusals(&context), (0, 0), "the start-up frame was taken");
        let mut frames = Frames::new(context.size);
        output.camera.set_room(false);
        for _ in 0..3 {
            output.send_pair(&context, &ordinary(&mut frames));
        }
        assert_eq!(refusals(&context), (1, 3));
        output.camera.set_room(true);
        output.send_pair(&context, &ordinary(&mut frames));
        output.camera.set_room(false);
        for _ in 0..2 {
            output.send_pair(&context, &ordinary(&mut frames));
        }
        assert_eq!(refusals(&context), (2, 2));
    }

    #[test]
    fn a_sent_frame_ends_the_run() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = refusing(&context);
        output.camera.set_room(true);
        let mut frames = Frames::new(context.size);
        output.send_pair(&context, &ordinary(&mut frames));
        assert_eq!(refusals(&context), (1, 0));
    }

    /// The room is given back first where needed: the fake checks room
    /// before a scripted send error.
    #[test]
    fn an_error_or_not_feeding_or_a_failed_publish_ends_the_run() {
        let size = FrameSize::new(64, 48).unwrap();
        let mut frames = Frames::new(size);
        let context = self::context(size);
        let mut output = refusing(&context);
        output.camera.set_room(true);
        output.camera.fail_next_send(SEND_FAILED);
        output.send_pair(&context, &ordinary(&mut frames));
        assert_eq!(refusals(&context), (1, 0), "a send error");
        let context = self::context(size);
        let mut output = refusing(&context);
        output.camera.stop();
        output.send_pair(&context, &ordinary(&mut frames));
        assert_eq!(status_of(&context).not_sent, 2);
        assert_eq!(refusals(&context), (1, 0), "not feeding");
        let context = self::context(size);
        let mut output = refusing(&context);
        let nothing = Ok(garim_vcam::SendOutcome::NothingToSend);
        output.record(&context, nothing, None, true, Counts::default(), None);
        assert_eq!(refusals(&context), (1, 0), "a failed publish");
    }

    /// Send errors in a row (the frame after the first is the neutral one
    /// it owes) keep the run ended and begin none.
    #[test]
    fn send_errors_in_a_row_keep_the_run_ended() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = refusing(&context);
        output.camera.set_room(true);
        let mut frames = Frames::new(context.size);
        for _ in 0..3 {
            output.camera.fail_next_send(SEND_FAILED);
            output.send_pair(&context, &ordinary(&mut frames));
            assert_eq!(status_of(&context).output, Some(SEND_FAILED));
            assert_eq!(refusals(&context), (1, 0));
        }
    }

    /// A refused frame is not sendable again, so a send again is refused
    /// only first in a run; the refused pair after it continues that run.
    #[test]
    fn a_refused_resend_continues_the_run() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = started(&context, || NoDraw, None);
        let mut frames = Frames::new(context.size);
        output.send_pair(&context, &ordinary(&mut frames));
        assert!(output.held.is_some());
        output.camera.set_room(false);
        assert!(output.refresh_tick(&context), "the send again was tried");
        assert_eq!(refusals(&context), (1, 1));
        output.send_pair(&context, &ordinary(&mut frames));
        assert_eq!(refusals(&context), (1, 2));
    }

    #[test]
    fn a_refused_neutral_frame_continues_the_run() {
        let context = context(FrameSize::new(64, 48).unwrap());
        let mut output = refusing(&context);
        output.after_wait(&context, Timeout::Limit);
        assert_eq!(
            status_of(&context).not_sent,
            2,
            "the neutral frame was sent"
        );
        assert_eq!(refusals(&context), (1, 2));
    }

    // --- The background effect's matte on the output thread ---

    use garim_core::FrameStamp;
    use garim_render::BackgroundEffect;

    /// What a [`Records`] cover was offered, per draw: the matte's frame
    /// sequence and first weight, or `None` for no matte.
    type Offered = Arc<std::sync::Mutex<Vec<Option<(u64, u8)>>>>;

    /// Draws nothing and records which matte each draw was offered
    /// (`CoverInput::matte`, which offers only one usable for the frame).
    struct Records(Offered);

    impl Cover for Records {
        fn cover(&mut self, input: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
            let offered = input
                .matte()
                .map(|m| (m.stamp().map_or(0, FrameStamp::sequence), m.alpha()[0]));
            lock(&self.0).push(offered);
            Ok(())
        }
    }

    fn with_background(background: BackgroundEffect) -> Settings {
        let current = settings();
        let render = RenderSettings {
            background,
            ..current.render
        };
        Settings { render, ..current }
    }

    /// The rig of these tests: a clock the test moves, the current settings
    /// under `background`, a recording cover, frames of one camera.
    struct MatteRig {
        context: Context,
        now: Arc<AtomicU64>,
        offered: Offered,
        frames: Frames,
        settings: Settings,
    }

    impl MatteRig {
        fn new(background: BackgroundEffect) -> MatteRig {
            let size = FrameSize::new(64, 48).unwrap();
            let now = Arc::new(AtomicU64::new(0));
            let context = context_reading(size, &now);
            let settings = with_background(background);
            *lock(&context.shared.settings) = settings;
            MatteRig {
                context,
                now,
                offered: Offered::default(),
                frames: Frames::new(size),
                settings,
            }
        }

        fn set(&mut self, background: BackgroundEffect) {
            self.settings = with_background(background);
            *lock(&self.context.shared.settings) = self.settings;
        }

        /// A covered pair of a frame captured at `millis` (the clock set
        /// there too), under `policy`.
        fn pair(&mut self, millis: u64, policy: PolicyOutput) -> Pair {
            self.now.store(millis, Ordering::SeqCst);
            let frame = self.frames.at(millis);
            let region = region_drawn(face(), None, None, RegionDraw::AsStyle).unwrap();
            let regions: &[_] = if policy == PolicyOutput::Covered {
                &[region]
            } else {
                &[]
            };
            Pair {
                plan: fake_plan(frame.stamp(), policy, regions),
                frame: Ok(frame),
                captured: at(millis),
                settings: self.settings,
                epoch: 0,
                masks_unavailable: false,
            }
        }

        /// Stores a matte of `value` for `stamp`.
        fn put(&self, stamp: FrameStamp, value: u8) {
            self.put_matte(matte(), stamp, value);
        }

        /// Stores a matte of the second size (the multiclass model's,
        /// 256 x 256) of `value` for `stamp`.
        fn put_square(&self, stamp: FrameStamp, value: u8) {
            let kind = garim_vision::SegmenterKind::Multiclass;
            self.put_matte(
                Matte::new(kind.width(), kind.height()).unwrap(),
                stamp,
                value,
            );
        }

        fn put_matte(&self, mut matte: Matte, stamp: FrameStamp, value: u8) {
            matte.alpha_mut().fill(value);
            matte.commit(stamp);
            let store = &self.context.shared.background.store;
            assert!(store.put(&matte, store.count()), "premise: stored");
        }

        /// The background effect's two counts: frames, and frames with a
        /// matte by size.
        fn counts(&self) -> (u64, [u64; 2]) {
            let timing = self.status().timing;
            (timing.effect_frames, timing.matte_frames)
        }

        fn last_offered(&self) -> Option<(u64, u8)> {
            lock(&self.offered).last().copied().flatten()
        }

        fn status(&self) -> Status {
            lock(&self.context.shared.status).0
        }
    }

    /// The started output for `context`, its cover recording into `offered`.
    fn records_output(
        context: &Context,
        offered: Offered,
    ) -> Output<FakeCamera, Records, impl FnMut(RenderSettings) -> Result<Records, StageError>>
    {
        started(context, move || Records(Arc::clone(&offered)), None)
    }

    fn stamp_of(pair: &Pair) -> FrameStamp {
        pair.frame.as_ref().unwrap().stamp()
    }

    #[test]
    fn the_output_copy_is_zeroed_when_the_effect_is_switched_off() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let first = rig.pair(0, PolicyOutput::Covered);
        rig.put(stamp_of(&first), 200);
        output.send_pair(&rig.context, &first);
        assert!(output.matte[0].stamp().is_some(), "premise: a copy");
        assert!(rig.status().matte_available);
        rig.set(BackgroundEffect::None);
        let second = rig.pair(33, PolicyOutput::Covered);
        output.send_pair(&rig.context, &second);
        assert_eq!(output.matte[0].stamp(), None);
        assert!(output.matte[0].alpha().iter().all(|&a| a == 0));
        assert!(!rig.status().matte_available);
    }

    /// A new generation's frame finds no matte (the store keeps the old
    /// one's): the copy is cleared, also when only capture errors follow.
    #[test]
    fn the_output_copy_is_zeroed_on_a_new_generation() {
        for errors_only in [false, true] {
            let mut rig = MatteRig::new(BackgroundEffect::Blur);
            let context = rig.context.clone();
            let mut output = records_output(&context, Arc::clone(&rig.offered));
            let first = rig.pair(0, PolicyOutput::Covered);
            rig.put(stamp_of(&first), 200);
            output.send_pair(&rig.context, &first);
            assert!(output.matte[0].stamp().is_some(), "premise: a copy");
            if errors_only {
                let error = Pair {
                    frame: Err(StageError::capture(CaptureErrorKind::NotFound)),
                    plan: CoverPlan::new(),
                    ..rig.pair(33, PolicyOutput::Covered)
                };
                output.send_pair(&rig.context, &error);
            } else {
                rig.frames = Frames::new(rig.context.size);
                let next = rig.pair(33, PolicyOutput::Covered);
                output.send_pair(&rig.context, &next);
                assert_eq!(rig.last_offered(), None);
            }
            assert_eq!(output.matte[0].stamp(), None, "{errors_only}");
            assert!(output.matte[0].alpha().iter().all(|&a| a == 0));
        }
    }

    /// Under the picture with no matte the cover draws no region, so the
    /// hint says no blur and no mask is logged, whatever the plan says.
    #[test]
    fn a_picture_alone_frame_says_no_mask_and_no_blur() {
        let mut rig = MatteRig::new(BackgroundEffect::Picture);
        let mut masked = with_cover(CoverStyle::Mask, true);
        masked.render.background = BackgroundEffect::Picture;
        rig.settings = masked;
        *lock(&rig.context.shared.settings) = masked;
        let (tap, mut reader) = wanted(rig.context.size);
        let mut output = started(&rig.context, || NoDraw, Some(tap));
        let _ = reader.take();
        for draw in [RegionDraw::Blur, RegionDraw::Mask(garim_core::Slot::First)] {
            let frame = rig.frames.at(0);
            let region = region_drawn(face(), None, None, draw).unwrap();
            let pair = Pair {
                plan: fake_plan(frame.stamp(), PolicyOutput::Covered, &[region]),
                frame: Ok(frame),
                captured: at(0),
                settings: masked,
                epoch: 0,
                masks_unavailable: false,
            };
            let text = crate::test_log::captured(|| output.send_pair(&rig.context, &pair));
            assert!(!text.contains("a mask started"), "{draw:?}: {text}");
            assert_eq!(
                facts(&mut reader).map(|f| f.1),
                Some(MaskHint::NoBlur),
                "{draw:?}"
            );
        }
    }

    /// The matte flag of the newest picture the window is handed.
    fn matte_of(reader: &mut PreviewReader) -> Option<bool> {
        reader.take().map(|image| image.matte())
    }

    /// `records_output` with a preview tap whose reader wants pictures; the
    /// start's neutral picture is taken already.
    #[expect(
        clippy::type_complexity,
        reason = "the output and its reader, taken apart once by each caller"
    )]
    fn previewed(
        context: &Context,
        offered: Offered,
    ) -> (
        Output<FakeCamera, Records, impl FnMut(RenderSettings) -> Result<Records, StageError>>,
        PreviewReader,
    ) {
        let (tap, mut reader) = wanted(context.size);
        let output = started(context, move || Records(Arc::clone(&offered)), Some(tap));
        let _ = reader.take();
        (output, reader)
    }

    /// A frame the driver took: its picture says what the status says of
    /// it, with a usable matte and without one. The second frame comes from
    /// a new camera, so a new capture generation: in the first one's, the
    /// first frame's matte would still be usable for the frame after it.
    #[test]
    fn a_sent_frame_s_picture_carries_the_status_s_matte_flag() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let (mut output, mut reader) = previewed(&context, Arc::clone(&rig.offered));
        let first = rig.pair(0, PolicyOutput::Covered);
        rig.put(stamp_of(&first), 200);
        output.send_pair(&rig.context, &first);
        let with = matte_of(&mut reader);
        assert_eq!(with, Some(rig.status().matte_available));
        rig.frames = Frames::new(rig.context.size);
        let next = rig.pair(33, PolicyOutput::Covered);
        output.send_pair(&rig.context, &next);
        let without = matte_of(&mut reader);
        assert_eq!(without, Some(rig.status().matte_available));
        assert_ne!(with, without, "premise: the two frames differ");
    }

    /// A frame composed and refused for want of room is shown with its own
    /// matte fact, while the status keeps the fact of the frame the driver
    /// took last.
    #[test]
    fn a_dropped_frame_s_picture_carries_its_own_matte_flag_and_the_status_keeps_the_sent_frame_s()
    {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let (mut output, mut reader) = previewed(&context, Arc::clone(&rig.offered));
        let first = rig.pair(0, PolicyOutput::Covered);
        output.send_pair(&rig.context, &first);
        assert_eq!(matte_of(&mut reader), Some(false));
        assert!(!rig.status().matte_available, "premise: sent without");
        let not_sent = rig.status().not_sent;
        output.camera.set_room(false);
        let second = rig.pair(33, PolicyOutput::Covered);
        rig.put(stamp_of(&second), 200);
        output.send_pair(&rig.context, &second);
        assert_eq!(matte_of(&mut reader), Some(true));
        assert!(!rig.status().matte_available);
        assert_eq!(rig.status().not_sent, not_sent + 1);
    }

    /// A neutral plan goes out at once, yet its matte is copied and offered
    /// to the compose: the frame is neutral, so its picture has no matte.
    /// The neutral frame the output sends on its own account has none
    /// either.
    #[test]
    fn a_frame_composed_neutral_with_a_matte_offered_gives_a_picture_without_one() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let (mut output, mut reader) = previewed(&context, Arc::clone(&rig.offered));
        let pair = rig.pair(0, PolicyOutput::Neutral);
        rig.put(stamp_of(&pair), 200);
        output.send_pair(&rig.context, &pair);
        assert!(output.matte[0].stamp().is_some(), "premise: a copy");
        assert_eq!(matte_of(&mut reader), Some(false));
        output.send_neutral(&rig.context, NeutralCause::NoPairInTime);
        assert_eq!(matte_of(&mut reader), Some(false), "the owed neutral frame");
    }

    /// The one-second fact: false at exactly a second without a matte,
    /// true past it, false again at the next frame with a matte; a neutral
    /// frame does not reset the clock.
    #[test]
    fn background_waiting_comes_only_after_a_second_without_a_matte() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        // Each pair is dropped after its send: the camera's pool is small.
        let first = rig.pair(0, PolicyOutput::Covered);
        rig.put(stamp_of(&first), 200);
        output.send_pair(&context, &first);
        drop(first);
        output.send_pair(&context, &rig.pair(500, PolicyOutput::Neutral));
        output.send_pair(&context, &rig.pair(1000, PolicyOutput::Covered));
        assert!(!rig.status().background_waiting, "at the bound");
        output.send_pair(&context, &rig.pair(1001, PolicyOutput::Covered));
        assert!(rig.status().background_waiting, "past it");
        let with = rig.pair(1100, PolicyOutput::Covered);
        rig.put(stamp_of(&with), 200);
        output.send_pair(&context, &with);
        assert!(!rig.status().background_waiting);
    }

    /// The clock starts again at the switch-on and at a new generation.
    #[test]
    fn the_waiting_clock_restarts_at_the_loop_start_the_switch_on_and_a_new_generation() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let covered = PolicyOutput::Covered;
        // The loop's first pair: nothing before it counts.
        output.send_pair(&context, &rig.pair(5000, covered));
        assert!(!rig.status().background_waiting, "loop start");
        output.send_pair(&context, &rig.pair(6001, covered));
        assert!(rig.status().background_waiting, "premise");
        rig.set(BackgroundEffect::None);
        output.send_pair(&context, &rig.pair(6100, covered));
        assert!(!rig.status().background_waiting, "off");
        rig.set(BackgroundEffect::Blur);
        output.send_pair(&context, &rig.pair(6200, covered));
        assert!(!rig.status().background_waiting, "switch-on");
        output.send_pair(&context, &rig.pair(7201, covered));
        assert!(rig.status().background_waiting, "premise");
        rig.frames = Frames::new(rig.context.size);
        output.send_pair(&context, &rig.pair(7300, covered));
        assert!(!rig.status().background_waiting, "new generation");
    }

    /// Sixty-one seconds of freeze pairs: with a matte available for each,
    /// the fact never comes; with none, it comes after the bound.
    #[test]
    fn a_held_frame_over_a_working_segmenter_does_not_turn_waiting_on() {
        let freeze = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
        for available in [true, false] {
            let mut rig = MatteRig::new(BackgroundEffect::Blur);
            let context = rig.context.clone();
            let mut output = records_output(&context, Arc::clone(&rig.offered));
            let mut waiting_at = None;
            for k in 0..=610 {
                let pair = rig.pair(k * 100, freeze);
                if available {
                    rig.put(stamp_of(&pair), 200);
                }
                output.send_pair(&rig.context, &pair);
                let status = rig.status();
                assert_eq!(status.published, Some(freeze), "premise {k}");
                assert_eq!(status.matte_available, available, "{k}");
                if status.background_waiting && waiting_at.is_none() {
                    waiting_at = Some(k * 100);
                }
            }
            let expected = (!available).then_some(1100);
            assert_eq!(waiting_at, expected, "{available}");
        }
    }

    /// A pair planned "show as is" while the loop's setting is the strong
    /// blur, and one planned with covering off while covering is on, are
    /// each skipped and counted as their own kind. Each kind has its own
    /// "logged in this run of skips" bit, which a pair that is sent clears
    /// for both: two separate runs of one kind log twice, and the two kinds
    /// alternating in one run log once each. The lines are DEBUG, below
    /// what `test_log` captures, so the bits that decide them are read.
    #[test]
    fn each_kind_of_skip_is_logged_once_per_run_of_skips() {
        let mut rig = MatteRig::new(BackgroundEffect::None);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let as_is = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
        let not_covering = PolicyOutput::NotCovering;
        let covered = PolicyOutput::Covered;
        // (the policy of the pair, the two bits after it: covering, as is)
        let steps = [
            (covered, (false, false)),
            (as_is, (false, true)),
            (as_is, (false, true)),
            (covered, (false, false)),
            (as_is, (false, true)),
            (covered, (false, false)),
            (not_covering, (true, false)),
            (as_is, (true, true)),
            (not_covering, (true, true)),
            (as_is, (true, true)),
            (covered, (false, false)),
        ];
        for (k, (policy, bits)) in steps.into_iter().enumerate() {
            let millis = 100 * u64::try_from(k).unwrap();
            output.send_pair(&context, &rig.pair(millis, policy));
            let seen = (output.skipping, output.skipping_as_is);
            assert_eq!(seen, bits, "step {k}, {policy:?}");
        }
        let timing = rig.status().timing;
        assert_eq!((timing.skipped_as_is, timing.skipped_not_covering), (5, 2));
    }

    /// Frame n is composed after the mattes of n+1 and n+2 were stored: it
    /// is offered its own.
    #[test]
    fn a_matte_is_not_evicted_before_its_frame_is_composed() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let n = rig.pair(0, PolicyOutput::Covered);
        let stamp = stamp_of(&n);
        rig.put(stamp, 10);
        for millis in [33, 66] {
            let later = rig.pair(millis, PolicyOutput::Covered);
            rig.put(stamp_of(&later), 99);
        }
        rig.now.store(70, Ordering::SeqCst);
        output.send_pair(&rig.context, &n);
        assert_eq!(rig.last_offered(), Some((stamp.sequence(), 10)));
        assert!(rig.status().matte_available);
    }

    /// n's matte is 1.0, n+1's 0.0; pair n sent while n+1's is stored is
    /// offered n's.
    #[test]
    fn a_late_frame_uses_its_own_frames_matte() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let n = rig.pair(0, PolicyOutput::Covered);
        rig.put(stamp_of(&n), 255);
        let next = rig.pair(33, PolicyOutput::Covered);
        rig.put(stamp_of(&next), 0);
        output.send_pair(&rig.context, &n);
        assert_eq!(rig.last_offered(), Some((stamp_of(&n).sequence(), 255)));
        assert!(rig.status().matte_available);
    }

    /// Five newer mattes stored while n waits: n is offered none.
    #[test]
    fn a_late_frame_whose_matte_was_evicted_has_no_matte() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let n = rig.pair(0, PolicyOutput::Covered);
        rig.put(stamp_of(&n), 255);
        for k in 1..=5 {
            let later = rig.pair(k * 10, PolicyOutput::Covered);
            rig.put(stamp_of(&later), 9);
        }
        output.send_pair(&rig.context, &n);
        assert_eq!(rig.last_offered(), None);
        assert!(!rig.status().matte_available);
    }

    /// No matte for n+1: it is offered n's (age 1), not none.
    #[test]
    fn skipped_frame_within_bound_uses_kept_matte_not_whole_blur() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let n = rig.pair(0, PolicyOutput::Covered);
        rig.put(stamp_of(&n), 77);
        output.send_pair(&rig.context, &n);
        let next = rig.pair(33, PolicyOutput::Covered);
        output.send_pair(&rig.context, &next);
        assert_eq!(rig.last_offered(), Some((stamp_of(&n).sequence(), 77)));
        assert!(rig.status().matte_available);
    }

    /// With the effect off a matte stored for the pair's own frame is not
    /// offered, and the output does not even ask for the store's lock.
    #[test]
    fn the_output_takes_no_matte_and_no_store_lock_with_the_effect_off() {
        let mut rig = MatteRig::new(BackgroundEffect::None);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let pair = rig.pair(0, PolicyOutput::Covered);
        rig.put(stamp_of(&pair), 200);
        let store = &context.shared.background.store;
        let locks = store.locks();
        output.send_pair(&context, &pair);
        assert!(!lock(&rig.offered).is_empty(), "premise: composed");
        assert_eq!(rig.last_offered(), None);
        assert_eq!(store.locks(), locks, "the store's lock");
        assert!(!rig.status().matte_available);
    }

    // --- The background effect's counts for the "loop stopped" line ---

    #[test]
    fn the_effect_off_counts_no_effect_frame() {
        let mut rig = MatteRig::new(BackgroundEffect::None);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        for k in 0..3 {
            let pair = rig.pair(k * 33, PolicyOutput::Covered);
            rig.put(stamp_of(&pair), 200);
            output.send_pair(&context, &pair);
        }
        assert_eq!(
            rig.status().sent,
            4,
            "premise: the start-up frame and three"
        );
        assert_eq!(rig.counts(), (0, [0, 0]));
    }

    #[test]
    fn every_effect_frame_with_a_matte_is_counted_in_its_sizes_counter() {
        for (square, expected) in [(false, [3, 0]), (true, [0, 3])] {
            let mut rig = MatteRig::new(BackgroundEffect::Blur);
            let context = rig.context.clone();
            let mut output = records_output(&context, Arc::clone(&rig.offered));
            for k in 0..3 {
                let pair = rig.pair(k * 33, PolicyOutput::Covered);
                if square {
                    rig.put_square(stamp_of(&pair), 200);
                } else {
                    rig.put(stamp_of(&pair), 200);
                }
                output.send_pair(&context, &pair);
            }
            assert_eq!(rig.counts(), (3, expected), "{square}");
        }
    }

    #[test]
    fn an_effect_frame_without_a_matte_is_counted_only_as_an_effect_frame() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        // A new generation's frames find no matte: two without, then one with.
        for k in 0..2 {
            output.send_pair(&context, &rig.pair(k * 33, PolicyOutput::Covered));
        }
        let with = rig.pair(66, PolicyOutput::Covered);
        rig.put(stamp_of(&with), 200);
        output.send_pair(&context, &with);
        let (effect, mattes) = rig.counts();
        assert_eq!(effect, 3);
        assert_eq!(effect - mattes.iter().sum::<u64>(), 2);
    }

    /// Not counted: the neutral frame of a neutral plan, a composed frame
    /// whose compose fell back to neutral (fresh at the take, late after
    /// its draw), and a frame the driver did not take.
    #[test]
    fn a_neutral_frame_and_a_frame_the_driver_did_not_take_are_not_counted() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let neutral = rig.pair(0, PolicyOutput::Neutral);
        rig.put(stamp_of(&neutral), 200);
        output.send_pair(&context, &neutral);
        assert_eq!(
            rig.status().published,
            Some(PolicyOutput::Neutral),
            "premise"
        );
        output.camera.set_room(false);
        let refused = rig.pair(33, PolicyOutput::Covered);
        rig.put(stamp_of(&refused), 200);
        output.send_pair(&context, &refused);
        assert_eq!(rig.status().not_sent, 1, "premise: not taken");
        assert_eq!(rig.counts(), (0, [0, 0]));

        let now = Arc::clone(&rig.now);
        let late = move || StandsLate {
            now: Arc::clone(&now),
            to: 5000,
        };
        let mut output = started(&context, late, None);
        let fresh = rig.pair(100, PolicyOutput::Covered);
        rig.put(stamp_of(&fresh), 200);
        output.send_pair(&context, &fresh);
        let status = rig.status();
        assert_eq!(
            (status.published, status.fallback),
            (
                Some(PolicyOutput::Neutral),
                Some(Fallback::CoverFailed(LATE))
            ),
            "premise: the compose fell back"
        );
        assert_eq!(rig.counts(), (0, [0, 0]));
    }

    #[test]
    fn a_frame_sent_again_is_not_counted() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let pair = rig.pair(0, PolicyOutput::Covered);
        rig.put(stamp_of(&pair), 200);
        output.send_pair(&context, &pair);
        assert!(output.held.is_some(), "premise: held");
        let before = rig.status();
        rig.now.store(150, Ordering::SeqCst);
        assert!(output.refresh_tick(&context), "premise: sent again");
        let after = rig.status();
        assert_eq!((after.sent, after.timing.resent), (before.sent + 1, 1));
        assert_eq!(rig.counts(), (1, [1, 0]));
    }

    /// The matte-age counts after a rig sends a frame at `millis[0]` with
    /// its own matte stored, makes (and drops unsent) frames at the middle
    /// times, and sends a frame at the last time with no matte of its own.
    fn ages_after(millis: &[u64]) -> [u64; 8] {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let (first, rest) = millis.split_first().unwrap();
        let (last, middle) = rest.split_last().unwrap();
        let with = rig.pair(*first, PolicyOutput::Covered);
        rig.put(stamp_of(&with), 200);
        output.send_pair(&context, &with);
        drop(with);
        for &m in middle {
            drop(rig.pair(m, PolicyOutput::Covered));
        }
        output.send_pair(&context, &rig.pair(*last, PolicyOutput::Covered));
        rig.status().timing.matte_ages
    }

    /// Each frame sent with a matte is counted once, by how many frames
    /// older its matte is (0 to 6), or in the last cell when only the frame
    /// before's clause allows it (200 ms or more, or time gone back).
    #[test]
    fn the_age_of_the_matte_used_is_counted_once_per_frame() {
        let one_at = |cell: usize| {
            let mut ages = [1, 0, 0, 0, 0, 0, 0, 0];
            ages[cell] += 1;
            ages
        };
        assert_eq!(ages_after(&[0, 33, 66, 100]), one_at(3), "3 at 100 ms");
        let six = [0, 33, 66, 99, 132, 165, 198];
        assert_eq!(ages_after(&six), one_at(6), "6 at 198 ms");
        assert_eq!(
            ages_after(&[0, 600]),
            one_at(7),
            "the frame before at 600 ms"
        );
        assert_eq!(ages_after(&[600, 500]), one_at(7), "time gone back");
        assert_eq!(
            ages_after(&[0, 199]),
            one_at(1),
            "the frame before at 199 ms"
        );
        assert_eq!(
            ages_after(&[0, 200]),
            one_at(7),
            "the frame before at 200 ms"
        );
    }

    /// Makes a pair at each time and, as its [`Offer`] says, stores its own
    /// matte and sends it, sends it alone, or drops it unsent. Returns the
    /// rig's gap count.
    fn gaps_after<C, F>(
        rig: &mut MatteRig,
        output: &mut Output<FakeCamera, C, F>,
        steps: &[(u64, Offer)],
    ) -> u64
    where
        C: Cover,
        F: FnMut(RenderSettings) -> Result<C, StageError>,
    {
        let context = rig.context.clone();
        for &(millis, step) in steps {
            let pair = rig.pair(millis, PolicyOutput::Covered);
            match step {
                Offer::Skip => continue,
                Offer::With => rig.put(stamp_of(&pair), 200),
                Offer::Without => {}
            }
            output.send_pair(&context, &pair);
        }
        rig.status().timing.matte_gaps
    }

    /// How [`gaps_after`] treats a frame.
    #[derive(Clone, Copy)]
    enum Offer {
        With,
        Without,
        Skip,
    }

    /// With, without, without, with, without: two runs without a matte,
    /// each counted once (a frame two frames and 200 ms after the last
    /// matte has none).
    #[test]
    fn a_run_of_matte_less_frames_counts_once() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let steps = [
            (0, Offer::With),
            (100, Offer::Skip),
            (200, Offer::Without),
            (300, Offer::Without),
            (400, Offer::With),
            (500, Offer::Skip),
            (600, Offer::Without),
        ];
        assert_eq!(gaps_after(&mut rig, &mut output, &steps), 2);
        let (effect, mattes) = rig.counts();
        assert_eq!((effect, mattes.iter().sum::<u64>()), (5, 2), "premise");
    }

    /// Frames without a matte before the loop's first matte are not yet a
    /// matte lost: no gap.
    #[test]
    fn matte_less_frames_before_the_first_matte_are_no_gap() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let steps = [(0, Offer::Without), (33, Offer::Without), (66, Offer::With)];
        assert_eq!(gaps_after(&mut rig, &mut output, &steps), 0);
    }

    /// After the effect is switched off and on, and after a new capture
    /// generation, the first frames without a matte are not yet a matte
    /// lost.
    #[test]
    fn a_switch_off_and_on_starts_without_a_gap() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        assert_eq!(gaps_after(&mut rig, &mut output, &[(0, Offer::With)]), 0);
        rig.set(BackgroundEffect::None);
        assert_eq!(
            gaps_after(&mut rig, &mut output, &[(100, Offer::Without)]),
            0
        );
        rig.set(BackgroundEffect::Blur);
        let after_on = [(300, Offer::Without), (400, Offer::With)];
        assert_eq!(gaps_after(&mut rig, &mut output, &after_on), 0, "switch-on");
        rig.frames = Frames::new(rig.context.size);
        let new_feed = [(433, Offer::Without)];
        assert_eq!(
            gaps_after(&mut rig, &mut output, &new_feed),
            0,
            "new generation"
        );
    }

    /// A frame sent again moves neither count: the ages and the gaps are
    /// as before it, and the next frame without a matte is the one gap.
    #[test]
    fn a_frame_sent_again_counts_no_gap_and_no_age() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        assert_eq!(gaps_after(&mut rig, &mut output, &[(0, Offer::With)]), 0);
        assert!(output.held.is_some(), "premise: held");
        let before = rig.status();
        rig.now.store(150, Ordering::SeqCst);
        assert!(output.refresh_tick(&context), "premise: sent again");
        let after = rig.status();
        assert_eq!(after.timing.resent, before.timing.resent + 1, "premise");
        assert_eq!(after.timing.matte_ages, before.timing.matte_ages);
        assert_eq!(after.timing.matte_gaps, before.timing.matte_gaps);
        let lost = [(200, Offer::Skip), (300, Offer::Without)];
        assert_eq!(gaps_after(&mut rig, &mut output, &lost), 1);
        assert_eq!(rig.status().timing.matte_ages, before.timing.matte_ages);
    }

    /// "Offered" is the matte's presence, not a composite drawn: a whole
    /// frame cover with a matte in the store counts it.
    #[test]
    fn a_whole_frame_cover_with_a_matte_in_the_store_counts_as_offered() {
        let mut rig = MatteRig::new(BackgroundEffect::Blur);
        let context = rig.context.clone();
        let mut output = records_output(&context, Arc::clone(&rig.offered));
        let cover = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);
        let pair = rig.pair(0, cover);
        rig.put(stamp_of(&pair), 200);
        output.send_pair(&context, &pair);
        assert_eq!(rig.status().published, Some(cover), "premise");
        assert_eq!(rig.counts(), (1, [1, 0]));
    }
}
