// SPDX-License-Identifier: GPL-3.0-or-later
//! The output thread: makes the camera, then composes one frame per pair,
//! or the neutral frame when no pair comes in time, when the pair is late,
//! or when the cover cannot be built, and hands each to the transport.
//!
//! It composes, previews and updates the status from the first frame
//! whether or not the transport feeds a driver (ADR-0023); a frame counts
//! as published only when the transport took it (`SendOutcome::Sent`).
//! The transport is not waited for: each pass of the loop calls its
//! `start` once, before the frame, which costs one atomic load while a
//! present driver is fed and is a real try while not. A try per pass
//! allocates (the device lookup) on this thread while the driver is
//! absent; `garim-app` and `garim-vcam` are outside the hot-path rule, and
//! the cost is measured in ADR-0023. After a start that succeeded, the
//! first frame handed to the driver is the neutral one (ADR-0004).
//!
//! The pair is taken out of the slot before the panic boundary and lent
//! into it, so a panic in the cover cannot lose its plan. A panicking
//! cover is dropped and built again for the next pair; the frame it was
//! drawing is not sent, because a staging buffer whose closure panicked
//! yields no proof and `garim-vcam` sends nothing without one.

use std::time::Duration;

use garim_capture::output_for;
use garim_core::{
    CaptureTime, Cover, CoverInput, Fallback, FrameMut, OutputFrame, PolicyOutput, Recovery, Stage,
    StageError,
};
use garim_render::RenderSettings;
use garim_vcam::{SendOutcome, SessionState, Signals, VirtualCamera};

use super::handoff::Pair;
use super::preview::PreviewTap;
use super::status::{InferenceState, Timing};
use super::{Context, catch};

/// What a sent frame was published as.
type Seen = Option<(PolicyOutput, Option<Fallback>)>;

/// Reported for a cover whose build failed with `Fatal` and is not tried
/// again until the render settings change.
const COVER_FATAL: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Fatal,
};

/// What [`Fresh`] returns when its pair turned late while it was drawn:
/// `compose` then refills the frame neutral and reports it as
/// `Fallback::CoverFailed` with this error. That is a timing drop, not a
/// cover failure; `Status::late` counts it so the two can be told apart.
const LATE: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Retry,
};

/// Whether a pair captured at `captured` is too old to send. An age that
/// cannot be computed (the clock reads earlier than the capture) counts as
/// late, as `compose` refuses a plan from the future.
fn is_late(context: &Context, captured: CaptureTime) -> bool {
    too_old(
        (context.clock)().checked_duration_since(captured),
        context.limits.output_limit,
    )
}

/// The rule of [`is_late`] for an age already measured.
fn too_old(age: Option<Duration>, limit: Duration) -> bool {
    age.is_none_or(|age| age > limit)
}

/// The bucket of a gap from `prev` to `at` longer than `limit`, or one that
/// cannot be computed; `None` for a gap within `limit`.
fn gap(prev: CaptureTime, at: CaptureTime, limit: Duration) -> Option<usize> {
    let since = at.checked_duration_since(prev);
    too_old(since, limit).then(|| Timing::bucket(since))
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

    /// The error that keeps the cover for `render` from being drawn, from
    /// what the last build left (a cover failed with `Fatal` for these
    /// settings, or a failed build in back-off); `None` while a cover for
    /// `render` exists or none has failed. Builds nothing.
    fn standing_error(&self, render: RenderSettings) -> Option<StageError> {
        if self
            .cover
            .as_ref()
            .is_some_and(|(built, _)| *built == render)
        {
            return None;
        }
        if self.fatal == Some(render) {
            return Some(COVER_FATAL);
        }
        self.backoff.map(|(_, error)| error)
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
                    self.fatal = Some(render);
                } else {
                    self.backoff = Some((now, error));
                }
                Err(error)
            }
        }
    }
}

/// Draws with the real cover, then checks the pair's age once more: a pair
/// that turned late while it waited behind a slow send (a sleep, a stall)
/// must not put its picture out after all.
struct Fresh<'a, C> {
    cover: &'a mut C,
    context: &'a Context,
    captured: CaptureTime,
}

impl<C: Cover> Cover for Fresh<'_, C> {
    fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError> {
        self.cover.cover(input, out)?;
        if is_late(self.context, self.captured) {
            return Err(LATE);
        }
        Ok(())
    }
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
    /// is published.
    preview: Option<PreviewTap>,
    /// The capture time of the last pair the driver took as a processed
    /// frame (not neutral): where the gap `Timing::gaps` counts starts.
    last_pair: Option<CaptureTime>,
}

pub(super) fn run<V, C, F>(
    context: &Context,
    make_camera: impl FnOnce() -> Result<V, StageError>,
    make_cover: F,
    preview: Option<PreviewTap>,
) where
    V: VirtualCamera,
    C: Cover,
    F: FnMut(RenderSettings) -> Result<C, StageError>,
{
    let shared = &*context.shared;
    let Some(camera) = make_camera_or_give_up(context, make_camera) else {
        return;
    };
    let mut output = Output {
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
    };
    output.start(context);
    output.send_neutral(context);
    while !shared.stopping() {
        let Some(pair) = shared.slot.take(context.limits.output_limit, &shared.stop) else {
            if shared.stopping() {
                break;
            }
            output.start(context);
            output.send_neutral(context);
            shared.update_status(|status| status.inference = InferenceState::Unavailable);
            continue;
        };
        if !shared.stopping() {
            output.start(context);
            output.send_pair(context, &pair);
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
        let render = context.shared.settings().render;
        let standing = self.covers.standing_error(render);
        context.shared.update_status(|status| {
            status.transport_start = None;
            if status.output == Some(failed) {
                status.output = standing;
            }
        });
    }

    fn send_pair(&mut self, context: &Context, pair: &Pair) {
        // The one reading of the clock for the late test, the pair's age,
        // the gap and the cover's back-off.
        let now = (context.clock)();
        let age = now.checked_duration_since(pair.captured);
        if too_old(age, context.limits.output_limit) {
            context.shared.update_status(|status| {
                status.late += 1;
                status.timing.late_ages[Timing::bucket(age)] += 1;
            });
            self.send_neutral(context);
            return;
        }
        if self.force_neutral || self.neutral_after_start {
            self.send_neutral(context);
            return;
        }
        let render = context.shared.settings().render;
        let wait = context.limits.capture_timeout;
        let sent = catch(|| {
            let cover = self.covers.cover_for(render, now, wait)?;
            let mut fresh = Fresh {
                cover,
                context,
                captured: pair.captured,
            };
            let mut seen = None;
            let preview = &mut self.preview;
            let result = self.camera.send_with(|loan| {
                let id = loan.id();
                let frame = output_for(&pair.frame, &pair.plan, &context.policy, &mut fresh, loan);
                if let Some(tap) = preview {
                    tap.offer(&frame);
                }
                let proof = frame.publish(id).ok()?;
                seen = Some((proof.policy(), proof.fallback()));
                Some(proof)
            });
            Ok((result, seen))
        });
        match sent {
            Some(Ok((result, seen))) => self.note_sent(context, pair, now, result, seen),
            Some(Err(error)) => {
                context
                    .shared
                    .update_status(|status| status.output = Some(error));
                self.send_neutral(context);
            }
            None => {
                tracing::warn!("the cover panicked; it is built again for the next frame");
                self.covers.cover = None;
            }
        }
    }

    /// Records a pair's send that ended without a panic or a cover error.
    /// `now` is the clock reading taken at the top of `send_pair`.
    fn note_sent(
        &mut self,
        context: &Context,
        pair: &Pair,
        now: CaptureTime,
        result: Result<SendOutcome, StageError>,
        seen: Seen,
    ) {
        if seen.is_some_and(|(_, fallback)| fallback == Some(Fallback::CoverFailed(LATE))) {
            context.shared.update_status(|status| status.late += 1);
        }
        let sent_pair = result == Ok(SendOutcome::Sent)
            && seen.is_some_and(|(policy, _)| policy != PolicyOutput::Neutral);
        // Measured before `last_pair` moves on, and written in `record`'s
        // one status update.
        let closed = self
            .last_pair
            .filter(|_| sent_pair)
            .and_then(|prev| gap(prev, now, context.limits.output_limit));
        self.record(context, result, seen, true, closed);
        if sent_pair {
            self.last_pair = Some(pair.captured);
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

    fn send_neutral(&mut self, context: &Context) {
        let mut seen = None;
        let preview = &mut self.preview;
        let result = self.camera.send_with(|loan| {
            let id = loan.id();
            let frame = OutputFrame::neutral(loan);
            if let Some(tap) = preview {
                tap.offer(&frame);
            }
            let proof = frame.publish(id).ok()?;
            seen = Some((proof.policy(), proof.fallback()));
            Some(proof)
        });
        self.record(context, result, seen, false, None);
    }

    /// Counts the outcome, and what was composed whatever the outcome. An
    /// output error is cleared only by a sent frame that was composed from a
    /// pair, not by the neutral frame sent because of it, so the report
    /// outlives its own fallback. `closed` is the bucket of a gap that this
    /// sent pair closes, if one counts.
    fn record(
        &mut self,
        context: &Context,
        result: Result<SendOutcome, StageError>,
        seen: Seen,
        composed: bool,
        closed: Option<usize>,
    ) {
        self.force_neutral = result.is_err();
        if result == Ok(SendOutcome::Sent) {
            self.neutral_after_start = false;
        }
        context.shared.update_status(|status| {
            status.composed_frames += 1;
            if let Some(bucket) = closed {
                status.timing.gaps[bucket] += 1;
            }
            if let Some((policy, _)) = seen {
                status.composed = Some(policy);
            }
            match result {
                Ok(SendOutcome::Sent) => {
                    if let Some((policy, fallback)) = seen {
                        status.published = Some(policy);
                        status.fallback = fallback;
                        status.neutral_sent += u64::from(policy == PolicyOutput::Neutral);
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
    use std::time::Duration;

    use garim_core::CaptureTime;

    use super::gap;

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
}
