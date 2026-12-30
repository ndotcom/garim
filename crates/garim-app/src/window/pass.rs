// SPDX-License-Identifier: GPL-3.0-or-later
//! What the window does on every pass, without drawing: tells the keeper it
//! is shown, adopts the preview reader of the current loop, decides whether
//! the picture on screen may stay, takes the newest picture, and picks the
//! view of the state table for the picture it will draw.
//!
//! Invariants:
//! - The facts are built from [`PreviewTexture::facts`] of the texture
//!   that pass draws, never from the loop's status, which may already
//!   describe a later frame ([`crate::view_model::Facts::picture`]). So is
//!   the mask note, through a strip clock that is dropped with the picture
//!   and started again for each loop.
//! - The picture is cleared, and the reader told to stop copying, before
//!   anything is taken or drawn when the loop is not live, when it is not
//!   the loop the picture came from, on the first pass, and after a gap of
//!   more than [`STALE_AFTER`] between passes by either clock.
//! - A reader is held only for the loop it came from; it is dropped (which
//!   stops its copies) once that loop is not the running one.
//! - Nothing here logs a pixel, a rect, an application name or a path.

use std::time::{Duration, Instant, SystemTime};

use garim_core::{CaptureErrorKind, PolicyOutput, Stage, StageError};
use garim_vcam::ReaderCount;

use crate::keeper::{Keeper, LoopView, Phase, StartError};
use crate::pipeline::{InferenceState, MaskHint, PreviewReader, SILENT_RUN, Status};
use crate::view_model::{
    self, BackgroundNote, BackgroundNoteClock, Dismissed, Facts, HeldClock, Liveness, MaskNote,
    MaskNoteClock, NoMatteOutput, OwnNote, Picture, Readers, RefusedClock, Row, STALE_AFTER,
    StartFailure, StateView, StatusClock,
};
use crate::window::picture::{PictureFacts, PreviewTexture};

/// Whether the picture on screen may be kept on this pass (pure). `false`
/// when the loop is not live, when the loop is not the one the picture came
/// from, on the very first pass (`since_last_pass` is `None`), and when the
/// time since the previous pass exceeds [`STALE_AFTER`] (by [`gap`]).
pub fn keep_picture(
    liveness: Liveness,
    since_last_pass: Option<Duration>,
    same_loop: bool,
) -> bool {
    liveness == Liveness::Live
        && same_loop
        && since_last_pass.is_some_and(|since| since <= STALE_AFTER)
}

/// The longer of the two gaps since the previous pass: by the monotonic
/// clock (which does not count sleep on macOS) and by the wall clock (which
/// does); a wall clock that went backwards counts as zero.
pub fn gap(previous: (Instant, SystemTime), now: (Instant, SystemTime)) -> Duration {
    let monotonic = now.0.saturating_duration_since(previous.0);
    let wall = now.1.duration_since(previous.1).unwrap_or_default();
    monotonic.max(wall)
}

/// The facts for the state table from the keeper's view (pure).
/// `picture` is the facts of the texture drawn on this pass; only its
/// policy is read here. [`Facts::mask_note`] is `None`: the pass sets it
/// from its strip clock, which reads the picture's `stood` and mask hint.
/// [`Facts::background_note`] is `None`: the passes set it from their
/// per-loop note clock ([`Preview::set_background_sent`]), and
/// [`Facts::background_note_leads`] is `false`: a drawn pass sets it.
/// [`Facts::guide`] is `false`: a drawn pass sets it
/// ([`Preview::set_guide`]); unseen facts never carry it. So with
/// [`Facts::cannot_update`] ([`Preview::set_cannot_update`]) and
/// [`Facts::update_not_installed`] ([`Preview::set_update_not_installed`]),
/// and [`Facts::tray_unconfirmed`] ([`Preview::set_tray_confirmed`]);
/// [`Facts::replaced`] is the view's. Nothing reports the normal camera or
/// application names before a later phase, so `normal_camera_in_use` is
/// `false` and no name is set.
/// `refused_long` is [`Facts::refused_long`] from the loop's refusal clock
/// ([`RefusedClock`]), which the caller feeds once per pass.
pub fn facts(
    view: &LoopView,
    liveness: Liveness,
    picture: Option<PictureFacts>,
    refused_long: bool,
) -> Facts {
    let status = view.status.as_ref();
    let standing = status.and_then(|status| status.capture_standing);
    let silent_long =
        standing.is_none() && status.is_some_and(|status| status.capture_silent_run >= SILENT_RUN);
    Facts {
        liveness,
        picture: picture.map(|picture| picture.policy),
        composed: status.and_then(|status| status.composed),
        published: view.published,
        readers: match view.readers {
            ReaderCount::Known(0) => Readers::NoReader,
            ReaderCount::Known(_) => Readers::Reading,
            ReaderCount::Unknown => Readers::Unknown,
        },
        reader_lately: view.reader_lately,
        session: view.session,
        capture_error: capture_error(
            status.and_then(|status| status.capture),
            view.start_error.map(|start| start.error),
        ),
        inference_failed: status
            .is_some_and(|status| matches!(status.inference, InferenceState::Failed(_))),
        start_failed: view.start_error.is_some(),
        transport_start_failed: status.is_some_and(|status| status.transport_start.is_some()),
        refused_long: refused_long && status.is_some(),
        normal_camera_in_use: false,
        garim_camera_app: None,
        normal_camera_app: None,
        start_failure: start_failure_of(view.start_error),
        stopped_on_detector: view
            .start_error
            .is_some_and(|start| start.ended_by_itself && start.error.stage == Stage::Detect),
        // The kinds the camera row names: busy, gone, or no usable picture
        // (`Other`, and `FormatNotOffered`: pictures of a size with no
        // centred crop to the output; both also pick the row's own strip
        // through `camera_silent`). `NoCamera` is a failed start's kind
        // (only `Source::start` makes it); it stands here beside `NotFound`
        // as a guard: a running loop that ever got it had its camera go
        // away, which the camera row says. A camera that has answered only
        // timeouts for `SILENT_RUN` waits, with no error standing, is the
        // same to the user: the camera row with the sentence that no usable
        // picture comes.
        camera_unavailable: matches!(
            standing,
            Some(
                CaptureErrorKind::Busy
                    | CaptureErrorKind::NotFound
                    | CaptureErrorKind::NoCamera
                    | CaptureErrorKind::Other
                    | CaptureErrorKind::FormatNotOffered
            )
        ) || silent_long,
        camera_silent: matches!(
            standing,
            Some(CaptureErrorKind::Other | CaptureErrorKind::FormatNotOffered)
        ) || silent_long,
        can_reopen: view.can_reopen,
        reopening: view.reopening,
        access: view.access,
        loop_exists_or_starting: matches!(view.phase, Phase::Starting | Phase::Running),
        cameras_listed: view.cameras_listed,
        chosen_camera_not_found: chosen_camera_not_found(view),
        camera_outdated: view.camera_outdated,
        mask_note: None,
        background_note: None,
        background_note_leads: false,
        guide: false,
        cannot_update: false,
        update_not_installed: false,
        own_note: None,
        update_notice: None,
        replaced: view.replaced,
        tray_unconfirmed: false,
        camera_end: view.camera_end,
    }
}

/// [`Facts::chosen_camera_not_found`]: the loop's choice is a chosen camera
/// that is still the stored one, and either a failed start that did not end
/// by itself says "not found" at the capture stage, or the running loop's
/// STANDING capture error is "not found". The standing error, not the last
/// one: a running loop's last error is replaced by the next timeout while
/// the camera is still gone.
fn chosen_camera_not_found(view: &LoopView) -> bool {
    let not_found = Stage::Capture(CaptureErrorKind::NotFound);
    let failed_start = view
        .start_error
        .is_some_and(|start| !start.ended_by_itself && start.error.stage == not_found);
    let standing = view
        .status
        .as_ref()
        .and_then(|status| status.capture_standing)
        == Some(CaptureErrorKind::NotFound);
    view.camera_chosen && (failed_start || standing)
}

/// What a failed start says about itself, for the rows of their own and
/// the stopped row's own strip (pure): `None` for a loop that ended by
/// itself, whose camera had been opened, and for every error the window
/// has no words for. A permission error
/// is left to [`Facts::capture_error`], which has its own row.
pub(crate) fn start_failure_of(start: Option<StartError>) -> Option<StartFailure> {
    use CaptureErrorKind::{
        Busy, FormatNotOffered, NoCamera, NotFound, Other, Permission, ProcessNotStarted, Timeout,
    };
    let start = start.filter(|start| !start.ended_by_itself)?;
    match start.error.stage {
        Stage::Capture(NoCamera) => Some(StartFailure::NoCamera),
        Stage::Capture(Busy | NotFound) => Some(StartFailure::CameraUnavailable),
        Stage::Capture(FormatNotOffered) => Some(StartFailure::CameraFormat),
        Stage::Detect => Some(StartFailure::Detector),
        Stage::Capture(ProcessNotStarted) => Some(StartFailure::CaptureProcess),
        Stage::Capture(Permission | Timeout | Other)
        | Stage::Track
        | Stage::Segment
        | Stage::Pose
        | Stage::Render
        | Stage::Output => None,
    }
}

/// The capture error's kind: a permission problem of the running loop or of
/// the failed start first, since that is the one the state table shows;
/// otherwise the running loop's kind, else the failed start's. Only
/// `Stage::Capture` carries a kind; other stages give none.
fn capture_error(
    running: Option<StageError>,
    start: Option<StageError>,
) -> Option<CaptureErrorKind> {
    let kinds = [running, start]
        .into_iter()
        .flatten()
        .filter_map(|error| match error.stage {
            Stage::Capture(kind) => Some(kind),
            _ => None,
        });
    let mut first = None;
    for kind in kinds {
        if kind == CaptureErrorKind::Permission {
            return Some(kind);
        }
        first = first.or(Some(kind));
    }
    first
}

/// The liveness the window shows for the keeper's view (pure). `still_for`
/// is how long the running loop's composed-frame count has stood still.
pub fn shown_liveness(view: &LoopView, still_for: Duration) -> Liveness {
    match view.phase {
        Phase::Running => view_model::liveness(view.status.as_ref(), still_for),
        Phase::Stopping => Liveness::Stopped,
        Phase::Starting | Phase::Idle => Liveness::NotStarted,
    }
}

/// Whether this pass may take and upload a picture: the loop is live, and
/// the view chosen without a picture is not the permission panel, which no
/// picture of this loop could replace (only an as-is picture outranks it,
/// and with camera permission off no camera frame is captured). Deciding
/// with "no picture" and any other row would be wrong: the as-is row without
/// a picture asks for none, yet with its picture it shows it.
fn may_show_preview(view: &LoopView, liveness: Liveness, refused_long: bool) -> bool {
    // Only the picture is read: the camera group changes no picture.
    let without = view_model::window_view(&facts(view, liveness, None, refused_long), false);
    liveness == Liveness::Live && !matches!(without.picture, Picture::Panel { .. })
}

/// What one pass shows: the view and the very texture drawn with it, so a
/// caller cannot pair one pass's picture with another pass's state.
#[derive(Clone, PartialEq, Eq)]
pub struct PassOutput {
    /// The view of the state table for the picture drawn on this pass.
    pub view: StateView,
    /// Whether the view's strip is drawn (it has one and it was not
    /// closed).
    pub strip_shown: bool,
    /// The texture to draw: `Some` only while `view.picture` is
    /// [`Picture::Preview`] and a picture is held. A cheap handle; egui
    /// compares it by id.
    pub texture: Option<egui::TextureHandle>,
    /// The facts `view` was chosen from, so the tray reads the very state
    /// the window drew on this pass.
    pub facts: Facts,
}

/// Prints the view, the strip flag and the texture's id; no pixel. The
/// facts are left out: the view already says what they chose.
impl std::fmt::Debug for PassOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PassOutput")
            .field("view", &self.view)
            .field("strip_shown", &self.strip_shown)
            .field(
                "texture",
                &self.texture.as_ref().map(egui::TextureHandle::id),
            )
            .finish_non_exhaustive()
    }
}

// The window's passes on a still screen come at the tray's poll, and a gap
// longer than the delay restarts the tray clock (`HeldClock::seen`): a poll
// at or above the delay would restart it at every pass and the tray's
// sentence would never show.
const _: () = assert!(
    crate::window::tray::TRAY_POLL.as_nanos() < view_model::MASK_NOTE_SHOW_DELAY.as_nanos()
);

/// Per-window state across passes: the reader of the current loop, its
/// generation, the texture, the status clock, the time of the previous
/// pass, and the strip's dismissal. Lives on the user interface thread.
#[derive(Default)]
pub struct Preview {
    /// The reader and the generation of the loop it belongs to.
    reader: Option<(u64, PreviewReader)>,
    texture: PreviewTexture,
    /// The generation of the loop the texture's picture came from.
    picture_loop: Option<u64>,
    /// One clock per loop, with that loop's generation.
    clock: Option<(u64, StatusClock)>,
    /// One refusal clock per loop, with that loop's generation, fed on
    /// drawn and unseen passes alike.
    refused: Option<(u64, RefusedClock)>,
    /// The face-covered row's strip clock, with the generation of the loop
    /// it was started for; dropped with the picture.
    strip_clock: Option<(u64, MaskNoteClock)>,
    last_pass: Option<(Instant, SystemTime)>,
    dismissed: Dismissed,
    /// The view of the last pass, whose strip [`Preview::close_strip`]
    /// closes.
    last_view: Option<StateView>,
    /// [`Facts::guide`] of the drawn passes ([`Preview::set_guide`]).
    guide: bool,
    /// [`Facts::cannot_update`] of the drawn passes
    /// ([`Preview::set_cannot_update`]).
    cannot_update: bool,
    /// [`Facts::update_not_installed`] of the drawn passes
    /// ([`Preview::set_update_not_installed`]).
    update_not_installed: bool,
    /// [`Facts::own_note`] of the drawn passes ([`Preview::set_own_note`]).
    own_note: Option<OwnNote>,
    /// The drawn passes hold the "Garim Camera missing" row back
    /// ([`Preview::set_hold`], [`view_model::held`]).
    hold: bool,
    /// What the stored settings send without a matte
    /// ([`Preview::set_background_sent`]).
    background_sent: Option<NoMatteOutput>,
    /// One background note clock per loop, with that loop's generation, fed
    /// on drawn and unseen passes alike.
    background: Option<(u64, BackgroundNoteClock)>,
    /// [`Facts::background_note_leads`]: the background note's reason held
    /// after the picture held last showed a face without its mask. Set by
    /// the drawn passes only: false while the picture held shows such a face
    /// or there is no background note, true on a pass whose background
    /// condition held, and unchanged otherwise. It needs no reset of its
    /// own: the note for a face shown without its mask comes only from a
    /// drawn pass, within the hide delay, whose picture held shows such a
    /// face, and that pass sets this false; so a value left true cannot
    /// meet a new unmasked sentence.
    /// A logic-only pass feeds the background clock and leaves this alone,
    /// which errs toward the unmasked sentence.
    background_leads: bool,
    /// The tray's icon was confirmed to be there before the latest pass
    /// ([`Preview::set_tray_confirmed`]); `false` until set.
    tray_confirmed: bool,
    /// How long the tray has gone unconfirmed, fed once per drawn pass.
    /// Not per loop: the tray outlives every loop and every row.
    tray_clock: HeldClock,
}

impl Preview {
    /// No reader, no picture, no pass yet.
    pub fn new() -> Preview {
        Preview::default()
    }

    /// One full pass of the shown window at `now`: tells the keeper the
    /// window is shown, adopts a new loop's reader, applies liveness and the
    /// gap rule (clearing the picture and stopping the copies when it may
    /// not be kept), takes the newest picture, and returns what to draw,
    /// as with Settings' camera group hidden ([`Preview::pass_with`]).
    pub fn pass(
        &mut self,
        ctx: &egui::Context,
        keeper: &Keeper,
        now: (Instant, SystemTime),
    ) -> PassOutput {
        self.pass_with(ctx, keeper, now, true, |_| false)
    }

    /// [`Preview::pass`], where `camera_group` is asked once, with this
    /// pass's view of the keeper, whether Settings would show its camera
    /// group ([`view_model::camera_group`]), on which the view's action
    /// depends. With `count_shown` false the keeper is not told the window
    /// is shown and no picture is taken, so the preview's copies are not
    /// asked for; everything else of the pass is as with it true.
    pub fn pass_with(
        &mut self,
        ctx: &egui::Context,
        keeper: &Keeper,
        now: (Instant, SystemTime),
        count_shown: bool,
        camera_group: impl FnOnce(&LoopView) -> bool,
    ) -> PassOutput {
        if count_shown {
            keeper.shown(now.0);
        }
        let view = keeper.view();
        self.adopt_reader(keeper, &view);
        let liveness = self.settle(&view, now);
        let refused_long = self.refused_long(&view, now.0);
        if !may_show_preview(&view, liveness, refused_long) {
            self.clear_picture();
        } else if count_shown {
            self.take_picture(ctx, view.generation);
        }
        let group = camera_group(&view);
        self.output(&view, liveness, refused_long, group, count_shown, now.0)
    }

    /// The liveness of `view` at `now`, after applying the gap rule: the
    /// picture is cleared when it may not be kept ([`keep_picture`]).
    fn settle(&mut self, view: &LoopView, now: (Instant, SystemTime)) -> Liveness {
        let liveness = shown_liveness(view, self.still_for(view, now.0));
        let since = self.last_pass.map(|previous| gap(previous, now));
        self.last_pass = Some(now);
        let same_loop = self.picture_loop.is_none_or(|from| from == view.generation);
        if !keep_picture(liveness, since, same_loop) {
            self.clear_picture();
        }
        liveness
    }

    /// Asks the reader of loop `generation`, if held, for pictures and
    /// shows the newest one it has.
    fn take_picture(&mut self, ctx: &egui::Context, generation: u64) {
        let Some((from, reader)) = self.reader.as_mut() else {
            return;
        };
        if *from != generation {
            return;
        }
        reader.want(true);
        if let Some(picture) = reader.take() {
            self.texture.show(ctx, picture);
            self.picture_loop = Some(generation);
        }
    }

    /// The window is not being painted (called from the logic-only pass):
    /// drops a reader that is not the current loop's, clears the picture
    /// and stops the copies, and tells the keeper when the window knows it
    /// is not visible (`Some(false)`). `None` means the toolkit cannot tell.
    pub fn idle(&mut self, keeper: &Keeper, visible: Option<bool>) {
        let view = keeper.view();
        self.drop_stale_reader(&view);
        self.clear_picture();
        if visible == Some(false) {
            keeper.not_shown();
        }
    }

    /// The facts of the state at `now` when no pass draws the window
    /// (hidden, minimised, or a logic-only pass): no picture, and the
    /// liveness on the same per-loop status clock [`Preview::pass`] feeds,
    /// so the tray says what the window would show. It does not tell the
    /// keeper the window is shown.
    pub fn unseen_facts(&mut self, keeper: &Keeper, now: Instant) -> Facts {
        let view = keeper.view();
        self.unseen_facts_of(&view, now)
    }

    /// What [`Preview::unseen_facts`] computes from one view of the keeper:
    /// the facts with no picture, on the loop's clocks, with the background
    /// note of the loop's status (no picture is drawn, so the last published
    /// frame's flags decide a stand and a face without its mask).
    fn unseen_facts_of(&mut self, view: &LoopView, now: Instant) -> Facts {
        let liveness = shown_liveness(view, self.still_for(view, now));
        let refused_long = self.refused_long(view, now);
        let frame = not_described(None, view.status.as_ref());
        let matte = matte_fact(None, view.status.as_ref());
        let (background_note, _) = self.background_note(view, frame, matte, now);
        Facts {
            background_note,
            ..facts(view, liveness, None, refused_long)
        }
    }

    /// The user closed the strip of the view last returned.
    pub fn close_strip(&mut self) {
        if let Some(view) = &self.last_view {
            self.dismissed.close(view);
        }
    }

    /// Whether the guide's sentence may be shown on the passes from now on
    /// ([`Facts::guide`]); `false` until set.
    pub fn set_guide(&mut self, shown: bool) {
        self.guide = shown;
    }

    /// Whether the tray's icon is confirmed to be there for the passes from
    /// now on; `false` until set. A drawn pass that comes while it has been
    /// false for [`view_model::MASK_NOTE_SHOW_DELAY`] carries
    /// [`Facts::tray_unconfirmed`]; unseen facts never do.
    pub fn set_tray_confirmed(&mut self, confirmed: bool) {
        self.tray_confirmed = confirmed;
    }

    /// Whether the sentence that this copy cannot update itself may be
    /// shown on the passes from now on ([`Facts::cannot_update`]); `false`
    /// until set. Unseen facts never carry it.
    pub fn set_cannot_update(&mut self, shown: bool) {
        self.cannot_update = shown;
    }

    /// Whether the sentence that an announced update was not installed may
    /// be shown on the passes from now on ([`Facts::update_not_installed`]);
    /// `false` until set. Unseen facts never carry it.
    pub fn set_update_not_installed(&mut self, shown: bool) {
        self.update_not_installed = shown;
    }

    /// The own picture's note the passes from now on carry
    /// ([`Facts::own_note`]); `None` until set. Unseen facts never carry it.
    pub fn set_own_note(&mut self, note: Option<OwnNote>) {
        self.own_note = note;
    }

    /// Whether the passes from now on read their facts through the hold
    /// ([`view_model::held`]) before the row is chosen; `false` until set.
    pub fn set_hold(&mut self, hold: bool) {
        self.hold = hold;
    }

    /// What the stored settings send while the background effect is on and
    /// no matte applies ([`view_model::no_matte_output`]), for the background
    /// note of the passes from now on; `None` (the effect is off) until set.
    /// A new value drops the note at once (the loop's clock is cleared, not
    /// replaced): a note kept for its hide delay would say what is no longer
    /// sent. The same value again changes nothing.
    pub fn set_background_sent(&mut self, sent: Option<NoMatteOutput>) {
        if sent != self.background_sent
            && let Some((_, clock)) = self.background.as_mut()
        {
            clock.clear();
        }
        self.background_sent = sent;
    }

    /// Whether the strip of the view last returned is the guide's
    /// ([`StateView::guide_strip`]), so a close of it is the guide's.
    pub fn last_strip_is_guide(&self) -> bool {
        self.last_view.as_ref().is_some_and(StateView::guide_strip)
    }

    /// Whether the strip of the view last returned says that this copy
    /// cannot update itself ([`StateView::cannot_update_strip`]), so a close
    /// of it is that sentence's.
    pub fn last_strip_is_cannot_update(&self) -> bool {
        self.last_view
            .as_ref()
            .is_some_and(StateView::cannot_update_strip)
    }

    /// Whether the strip of the view last returned says that an announced
    /// update was not installed ([`StateView::update_not_installed_strip`]),
    /// so a close of it is that sentence's.
    pub fn last_strip_is_update_not_installed(&self) -> bool {
        self.last_view
            .as_ref()
            .is_some_and(StateView::update_not_installed_strip)
    }

    /// The policy of the picture held, if any. For tests.
    #[doc(hidden)]
    pub fn picture_policy(&self) -> Option<PolicyOutput> {
        self.texture.policy()
    }

    /// The generation of the loop whose reader is held. For tests.
    #[doc(hidden)]
    pub fn reader_generation(&self) -> Option<u64> {
        self.reader.as_ref().map(|(generation, _)| *generation)
    }

    /// Drops a stale reader, then asks the keeper for the current loop's
    /// reader while none is held and the loop runs.
    fn adopt_reader(&mut self, keeper: &Keeper, view: &LoopView) {
        self.drop_stale_reader(view);
        if self.reader.is_none() && view.phase == Phase::Running {
            self.reader = keeper.take_preview();
        }
    }

    /// A reader of an older loop, or of a loop that does not run now, is
    /// dropped, and the picture with it. A reader newer than `view` (taken
    /// just after the view was read) is kept for the next pass.
    fn drop_stale_reader(&mut self, view: &LoopView) {
        let stale = self.reader.as_ref().is_some_and(|(generation, _)| {
            *generation < view.generation || view.phase != Phase::Running
        });
        if stale {
            self.reader = None;
            self.clear_picture();
        }
    }

    /// How long the running loop's composed-frame count has stood still,
    /// on that loop's own clock.
    fn still_for(&mut self, view: &LoopView, now: Instant) -> Duration {
        let Some(status) = view.status.as_ref() else {
            return Duration::ZERO;
        };
        if self
            .clock
            .as_ref()
            .is_none_or(|(generation, _)| *generation != view.generation)
        {
            self.clock = Some((view.generation, StatusClock::default()));
        }
        self.clock.as_mut().map_or(Duration::ZERO, |(_, clock)| {
            clock.seen(status.composed_frames, now)
        })
    }

    /// [`Facts::refused_long`] for the running loop at `now`, on that loop's
    /// own refusal clock (a new loop starts a new one, so no run is carried
    /// over from another loop).
    fn refused_long(&mut self, view: &LoopView, now: Instant) -> bool {
        let Some(status) = view.status.as_ref() else {
            return false;
        };
        if self
            .refused
            .as_ref()
            .is_none_or(|(generation, _)| *generation != view.generation)
        {
            self.refused = Some((view.generation, RefusedClock::default()));
        }
        self.refused
            .as_mut()
            .is_some_and(|(_, clock)| clock.seen(status.refused_runs, status.refused_in_run, now))
    }

    fn clear_picture(&mut self) {
        if let Some((_, reader)) = &self.reader {
            reader.want(false);
        }
        self.texture.clear();
        self.picture_loop = None;
        self.strip_clock = None;
    }

    /// The view for the picture held at `now`. A view that asks for no
    /// preview clears the picture, and is then chosen again without it, so
    /// the facts always describe what is drawn. The mask note joins the
    /// facts after the row is known; it changes the strip only, never the
    /// row. `refused_long` was read once for this pass: the facts are built
    /// twice when the picture is cleared, and the clock is fed once.
    /// `count_shown` is [`Preview::pass_with`]'s: when false no picture was
    /// taken, so the one held can be frozen while other frames are sent.
    fn output(
        &mut self,
        view: &LoopView,
        liveness: Liveness,
        refused_long: bool,
        camera_group: bool,
        count_shown: bool,
        now: Instant,
    ) -> PassOutput {
        // The guide joins the facts before the view is chosen: it changes
        // only the strip of three rows, never the row. The hold applies
        // here too, before the row is chosen, so a held row keeps its
        // picture rather than having it cleared below.
        let (guide, hold, own_note) = (self.guide, self.hold, self.own_note);
        let (cannot_update, update_not_installed) = (self.cannot_update, self.update_not_installed);
        // Fed once per pass, before the view is chosen: like the guide it
        // changes only the strip of three rows. A picture on screen decides
        // a stand, a face without its mask and whether its frame had a
        // matte; with none, or when this pass took no picture (the held one
        // may be frozen while the frames sent differ), the last published
        // frame's flags do, as when the window is hidden. The note is
        // computed from the picture held before this pass may clear it
        // below. The mask note, the row and the strip still read the
        // picture held. A stated limit: where the window is drawn but
        // reported not shown, the background note is the last sent frame's
        // while the picture held can be an older one. Which of it and the
        // note for a face shown without its mask has the strip is decided
        // here, once per pass: a picture held that shows such a face, frozen
        // or not, gives the line to the unmasked sentence; else a background
        // condition that held in this pass gives it to the background note;
        // else the one that was true last keeps it
        // (`view_model::preview_strip`).
        let picture = self.texture.facts().filter(|_| count_shown);
        let frame = not_described(picture, view.status.as_ref());
        let matte = matte_fact(picture, view.status.as_ref());
        let (background_note, condition_held) = self.background_note(view, frame, matte, now);
        let background_note_leads = self.update_background_leads(background_note, condition_held);
        // Fed once per drawn pass, as the background note is: the facts
        // are built twice when the picture is cleared.
        let tray_unconfirmed = self.tray_clock.seen(!self.tray_confirmed, now);
        let guided = |picture| {
            let joined = Facts {
                guide,
                cannot_update,
                update_not_installed,
                background_note,
                background_note_leads,
                own_note,
                tray_unconfirmed,
                ..facts(view, liveness, picture, refused_long)
            };
            view_model::held(joined, hold)
        };
        let mut drawn = guided(self.texture.facts());
        let mut shown = view_model::window_view(&drawn, camera_group);
        if !matches!(shown.picture, Picture::Preview { .. }) && self.texture.facts().is_some() {
            self.clear_picture();
            drawn = guided(None);
            shown = view_model::window_view(&drawn, camera_group);
        }
        drawn.mask_note = self.mask_note(view.generation, shown.row, now);
        if drawn.mask_note.is_some() {
            shown = view_model::window_view(&drawn, camera_group);
        }
        self.dismissed.update(&shown);
        let strip_shown = self.dismissed.strip_shown(&shown);
        self.last_view = Some(shown.clone());
        let texture = match shown.picture {
            Picture::Preview { .. } => self.texture.texture().cloned(),
            Picture::Panel { .. } | Picture::Nothing { .. } => None,
        };
        PassOutput {
            view: shown,
            strip_shown,
            texture,
            facts: drawn,
        }
    }

    /// Updates the latch of [`Facts::background_note_leads`] for this drawn
    /// pass's `note` and whether its condition held in this pass, and
    /// returns it. The picture held is read, not the one this pass took: a
    /// frozen picture that shows a face without its mask is what is on
    /// screen.
    fn update_background_leads(
        &mut self,
        note: Option<BackgroundNote>,
        condition_held: bool,
    ) -> bool {
        let held_unmasked = self
            .texture
            .facts()
            .is_some_and(|held| held.mask_hint == MaskHint::Unmasked);
        if held_unmasked || note.is_none() {
            self.background_leads = false;
        } else if condition_held {
            self.background_leads = true;
        }
        self.background_leads
    }

    /// The background note of `view`'s loop at `now`, on that loop's own
    /// clock (a new loop starts a new one, so no note is carried over from
    /// another loop), and whether the clock was given a condition in this
    /// pass. A stand clears the clock: what goes out is then a kept frame,
    /// which the note does not describe, and no condition is given. A frame
    /// said to hold a face without its mask shows no note in that pass: it
    /// was composed with a matte, which the note's sentences deny; the clock
    /// is fed all the same, so the note is back on the next frame it
    /// describes. No status, no note and no condition. `matte` is
    /// [`matte_fact`]'s, of the same frame as `frame`.
    fn background_note(
        &mut self,
        view: &LoopView,
        frame: NotDescribed,
        matte: bool,
        now: Instant,
    ) -> (Option<BackgroundNote>, bool) {
        let Some(status) = view.status.as_ref() else {
            return (None, false);
        };
        if self
            .background
            .as_ref()
            .is_none_or(|(generation, _)| *generation != view.generation)
        {
            self.background = Some((view.generation, BackgroundNoteClock::default()));
        }
        let Some((_, clock)) = self.background.as_mut() else {
            return (None, false);
        };
        if frame == NotDescribed::Stood {
            clock.clear();
            return (None, false);
        }
        let condition = view_model::background_condition(status, matte, self.background_sent);
        let note = clock.seen(condition, now);
        let condition_held = condition.is_some();
        if frame == NotDescribed::Unmasked {
            return (None, condition_held);
        }
        (note, condition_held)
    }

    /// The note for the picture held, under `row`, from the strip clock of
    /// loop `generation`. With no picture the clock is dropped and there is
    /// no note: the loop's own status is not read in its place.
    fn mask_note(&mut self, generation: u64, row: Row, now: Instant) -> Option<MaskNote> {
        let Some(picture) = self.texture.facts() else {
            self.strip_clock = None;
            return None;
        };
        if self
            .strip_clock
            .as_ref()
            .is_none_or(|(from, _)| *from != generation)
        {
            self.strip_clock = Some((generation, MaskNoteClock::default()));
        }
        // A face shown without its mask is said first, a stood picture
        // included (it stood on a kept frame with such a face). Otherwise a
        // stood picture says so whatever its hint: the pipeline gives a
        // stood frame the no-blur hint, and standing is what is on screen.
        let condition = match (picture.stood, picture.mask_hint) {
            (_, MaskHint::Unmasked) => Some(MaskNote::Unmasked),
            (true, _) => Some(MaskNote::Standing),
            (false, MaskHint::Unavailable) => Some(MaskNote::Unavailable),
            (false, MaskHint::Blurred) => Some(MaskNote::Blurred),
            (false, MaskHint::NoBlur) => None,
        };
        let (_, clock) = self.strip_clock.as_mut()?;
        clock.seen(row, condition, now)
    }
}

/// Why the frame on screen, or with none the last published one, is not
/// a frame the background note describes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NotDescribed {
    /// It is one the note may describe.
    No,
    /// A kept frame stands: the note is dropped and its clock cleared.
    Stood,
    /// It holds a face without its mask: no note in this pass.
    Unmasked,
}

/// From the picture held, else from the last published frame's flags. The
/// note stands under the picture, so a picture held decides both a stand
/// and a face without its mask. The status's flags are of the last frame
/// SENT and stay as it left them while frames are not sent, so they are
/// read only when no picture is held. A stand wins: a stood frame with an
/// undrawn region carries the unmasked hint too. The matte fact follows the
/// same choice of source ([`matte_fact`]).
fn not_described(picture: Option<PictureFacts>, status: Option<&Status>) -> NotDescribed {
    let (stood, unmasked) = match picture {
        Some(picture) => (picture.stood, picture.mask_hint == MaskHint::Unmasked),
        None => status.map_or((false, false), |status| {
            (status.published_stood, status.published_unmasked)
        }),
    };
    if stood {
        NotDescribed::Stood
    } else if unmasked {
        NotDescribed::Unmasked
    } else {
        NotDescribed::No
    }
}

/// Whether a matte was usable for the frame the background note stands
/// under: the picture's own fact when `picture` is given, else the last
/// published frame's (`Status::matte_available`); false with neither.
fn matte_fact(picture: Option<PictureFacts>, status: Option<&Status>) -> bool {
    picture.map_or_else(
        || status.is_some_and(|status| status.matte_available),
        |picture| picture.matte,
    )
}

/// Prints the reader's generation and the texture's size and policy only.
impl std::fmt::Debug for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Preview")
            .field("reader", &self.reader_generation())
            .field("texture", &self.texture)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keeper::Replaced;
    use crate::pipeline::{NeutralCounts, Timing};
    use garim_capture::Access;
    use garim_core::{FaceLostSetting, Recovery};
    use garim_vcam::SessionState;

    const SECOND: Duration = Duration::from_secs(1);
    const BLUR: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);

    fn status() -> Status {
        Status {
            published: None,
            fallback: None,
            published_stood: false,
            published_mask_blurred: false,
            published_unmasked: false,
            background: crate::pipeline::BackgroundState::Off,
            matte_available: false,
            background_waiting: false,
            capture: None,
            capture_standing: None,
            inference: InferenceState::Running,
            detector_gone: None,
            output: None,
            running: true,
            sent: 0,
            neutral_sent: 0,
            neutral_cause: None,
            neutral_at: 0,
            neutral_causes: NeutralCounts::ZERO,
            not_sent: 0,
            refused_runs: 0,
            refused_in_run: 0,
            dropped_pairs: 0,
            capture_timeouts: 0,
            capture_silent_run: 0,
            late: 0,
            composed: Some(PolicyOutput::Covered),
            composed_frames: 3,
            transport_start: None,
            timing: Timing::ZERO,
        }
    }

    fn running() -> LoopView {
        LoopView {
            phase: Phase::Running,
            generation: 1,
            status: Some(status()),
            readers: ReaderCount::Known(1),
            session: SessionState::Owner,
            published: Some(PolicyOutput::Covered),
            start_error: None,
            can_reopen: false,
            reopening: false,
            access: None,
            camera_chosen: false,
            camera_outdated: false,
            cameras_listed: 0,
            reader_lately: false,
            replaced: Replaced::default(),
            camera_end: crate::keeper::CameraEnd::NotAwaited,
        }
    }

    fn idle() -> LoopView {
        LoopView {
            phase: Phase::Idle,
            status: None,
            readers: ReaderCount::Unknown,
            session: SessionState::Unknown,
            ..running()
        }
    }

    const FRAME: Option<Duration> = Some(Duration::from_millis(33));

    #[test]
    fn a_stopped_loop_keeps_no_picture() {
        assert!(keep_picture(Liveness::Live, FRAME, true));
        for liveness in [Liveness::Stopped, Liveness::NotStarted] {
            assert!(!keep_picture(liveness, FRAME, true), "{liveness:?}");
        }
    }

    #[test]
    fn the_first_pass_keeps_no_picture() {
        assert!(!keep_picture(Liveness::Live, None, true));
    }

    #[test]
    fn a_new_loop_keeps_no_picture() {
        assert!(!keep_picture(Liveness::Live, FRAME, false));
    }

    #[test]
    fn a_gap_longer_than_a_second_keeps_no_picture() {
        assert!(keep_picture(Liveness::Live, Some(SECOND), true));
        let longer = SECOND + Duration::from_millis(1);
        assert!(!keep_picture(Liveness::Live, Some(longer), true));
    }

    #[test]
    fn a_wake_from_sleep_counts_by_the_wall_clock() {
        let (instant, wall) = (Instant::now(), SystemTime::UNIX_EPOCH);
        let hour = Duration::from_secs(3600);
        let previous = (instant, wall);
        // The monotonic clock stood still across the sleep.
        assert_eq!(gap(previous, (instant, wall + hour)), hour);
        assert_eq!(gap(previous, (instant + SECOND, wall)), SECOND);
    }

    #[test]
    fn a_wall_clock_that_went_back_counts_as_zero() {
        let (instant, wall) = (Instant::now(), SystemTime::UNIX_EPOCH + SECOND * 100);
        let later = instant + Duration::from_millis(33);
        assert_eq!(
            gap((instant, wall), (later, wall - SECOND * 50)),
            Duration::from_millis(33)
        );
    }

    #[test]
    fn known_zero_readers_are_no_reader_and_unknown_stays_unknown() {
        let readers = |count| {
            let view = LoopView {
                readers: count,
                ..running()
            };
            facts(&view, Liveness::Live, None, false).readers
        };
        assert_eq!(readers(ReaderCount::Known(0)), Readers::NoReader);
        assert_eq!(readers(ReaderCount::Known(2)), Readers::Reading);
        assert_eq!(readers(ReaderCount::Unknown), Readers::Unknown);
    }

    #[test]
    fn a_failed_start_is_start_failed() {
        let permission = StageError::capture(CaptureErrorKind::Permission);
        let view = LoopView {
            start_error: failed_start(permission),
            ..idle()
        };
        let shown = facts(&view, Liveness::NotStarted, None, false);
        assert!(shown.start_failed);
        assert_eq!(shown.capture_error, Some(CaptureErrorKind::Permission));
        let output = StageError {
            stage: Stage::Output,
            recovery: Recovery::Fatal,
        };
        let view = LoopView {
            start_error: failed_start(output),
            ..idle()
        };
        let shown = facts(&view, Liveness::NotStarted, None, false);
        assert!(shown.start_failed);
        assert_eq!(shown.capture_error, None);
    }

    #[test]
    fn a_permission_problem_wins_over_another_capture_error() {
        let busy = StageError::capture(CaptureErrorKind::Busy);
        let view = LoopView {
            status: Some(Status {
                capture: Some(busy),
                ..status()
            }),
            start_error: failed_start(StageError::capture(CaptureErrorKind::Permission)),
            ..running()
        };
        let shown = facts(&view, Liveness::Live, None, false);
        assert_eq!(shown.capture_error, Some(CaptureErrorKind::Permission));
    }

    #[test]
    fn the_published_policy_comes_from_the_view() {
        let view = LoopView {
            published: Some(BLUR),
            ..running()
        };
        let picture = PictureFacts::live(PolicyOutput::NoPerson);
        let shown = facts(&view, Liveness::Live, Some(picture), false);
        assert_eq!(shown.published, Some(BLUR));
        assert_eq!(shown.picture, Some(PolicyOutput::NoPerson));
        assert_eq!(shown.composed, Some(PolicyOutput::Covered));
    }

    #[test]
    fn a_failed_detector_is_inference_failed() {
        let failed = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Fatal,
        };
        let view = LoopView {
            status: Some(Status {
                inference: InferenceState::Failed(failed),
                ..status()
            }),
            ..running()
        };
        assert!(facts(&view, Liveness::Live, None, false).inference_failed);
        assert!(!facts(&running(), Liveness::Live, None, false).inference_failed);
    }

    #[test]
    fn a_live_loop_without_camera_permission_takes_no_picture() {
        let permission = LoopView {
            status: Some(Status {
                capture: Some(StageError::capture(CaptureErrorKind::Permission)),
                composed: Some(PolicyOutput::Neutral),
                ..status()
            }),
            ..running()
        };
        assert!(!may_show_preview(&permission, Liveness::Live, false));
        assert!(may_show_preview(&running(), Liveness::Live, false));
        assert!(!may_show_preview(&running(), Liveness::Stopped, false));
        // An as-is loop whose picture is not on screen yet asks for none
        // without it, and still takes it: with it, its row shows it.
        let as_is = LoopView {
            status: Some(Status {
                composed: Some(PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs)),
                ..status()
            }),
            readers: ReaderCount::Known(0),
            ..running()
        };
        assert!(may_show_preview(&as_is, Liveness::Live, false));
    }

    /// A live loop whose transport's start failed, so the session is
    /// `NotFeeding` with the start's error kept.
    fn not_connected() -> LoopView {
        let absent = StageError {
            stage: Stage::Output,
            recovery: Recovery::WaitForDevice,
        };
        LoopView {
            status: Some(Status {
                transport_start: Some(absent),
                ..status()
            }),
            session: SessionState::NotFeeding,
            readers: ReaderCount::Unknown,
            ..running()
        }
    }

    #[test]
    fn facts_carry_the_transports_failed_start() {
        assert!(facts(&not_connected(), Liveness::Live, None, false).transport_start_failed);
        assert!(!facts(&running(), Liveness::Live, None, false).transport_start_failed);
        assert!(!facts(&idle(), Liveness::NotStarted, None, false).transport_start_failed);
    }

    /// The row asks for the live picture: the pass takes it, and the view it
    /// returns draws it with the row's strip.
    #[test]
    fn the_not_connected_row_keeps_the_preview() {
        let view = not_connected();
        assert!(may_show_preview(&view, Liveness::Live, false));
        let ctx = egui::Context::default();
        let mut preview = Preview::new();
        let rows = [[0_u8; 8]; 2];
        let rows = rows.iter().map(|row| row.as_slice());
        let covered = PictureFacts::live(PolicyOutput::Covered);
        preview.texture.upload(&ctx, [2, 2], rows, covered);
        let shown = preview.output(&view, Liveness::Live, false, false, true, Instant::now());
        assert_eq!(shown.view.row, view_model::Row::NotFeeding);
        let strip = shown.view.strip().map(view_model::Message::id);
        assert_eq!(strip, Some("state-strip-not-feeding"));
        assert!(matches!(shown.view.picture, Picture::Preview { .. }));
        assert!(shown.texture.is_some());
        assert_eq!(preview.picture_policy(), Some(PolicyOutput::Covered));
        assert!(shown.strip_shown);
    }

    // The guide's sentence.

    /// A live loop that nobody reads (a known count of none); the window
    /// shows its picture's row.
    fn nobody_reads() -> LoopView {
        LoopView {
            readers: ReaderCount::Known(0),
            ..running()
        }
    }

    #[test]
    fn the_pass_gives_the_guide_to_the_view_only_when_set() {
        let ctx = egui::Context::default();
        let mut preview = Preview::new();
        let rows = [[0_u8; 8]; 2];
        let covered = PictureFacts::live(PolicyOutput::Covered);
        preview
            .texture
            .upload(&ctx, [2, 2], rows.iter().map(|row| row.as_slice()), covered);
        let guide = Some(view_model::GUIDE_STRIP_ID);
        for shown in [false, true, false] {
            preview.set_guide(shown);
            let output = preview.output(
                &nobody_reads(),
                Liveness::Live,
                false,
                false,
                true,
                Instant::now(),
            );
            assert_eq!(output.view.row, Row::FaceCovered, "{shown}");
            assert_eq!(output.facts.guide, shown);
            let strip = output.view.strip().map(view_model::Message::id);
            assert_eq!(strip, guide.filter(|_| shown), "{shown}");
            assert_eq!(output.strip_shown, shown);
            assert_eq!(preview.last_strip_is_guide(), shown);
            assert!(output.texture.is_some(), "{shown}");
        }
        // A pass whose facts read a reader carries no sentence.
        preview.set_guide(true);
        let output = preview.output(
            &running(),
            Liveness::Live,
            false,
            false,
            true,
            Instant::now(),
        );
        assert!(output.facts.guide);
        assert_eq!(output.view.row, Row::FaceCovered);
        assert_eq!(output.view.strip(), None);
        assert!(!preview.last_strip_is_guide());
    }

    /// Three passes of a fresh window over a live loop nobody reads, whose
    /// last composed frame is `composed`: the first draws no picture (the
    /// first pass keeps none), the second draws a covered one, and the
    /// third comes after a gap longer than [`STALE_AFTER`], which clears it.
    /// Each pass's row, and whether it drew a texture.
    fn reader_less_passes(composed: Option<PolicyOutput>) -> Vec<(Row, bool)> {
        let ctx = egui::Context::default();
        let mut preview = Preview::new();
        let start = Instant::now();
        let gap = STALE_AFTER + Duration::from_millis(500);
        let passes = [(1, Duration::ZERO, false), (2, SECOND / 10, true)];
        let passes = passes.into_iter().chain([(3, SECOND / 10 + gap, false)]);
        let mut rows = Vec::new();
        for (composed_frames, since, picture) in passes {
            let view = LoopView {
                status: Some(Status {
                    composed,
                    composed_frames,
                    ..status()
                }),
                ..nobody_reads()
            };
            let now = start + since;
            let liveness = preview.settle(&view, (now, SystemTime::UNIX_EPOCH + since));
            if picture {
                let pixels = [[0_u8; 8]; 2];
                let covered = PictureFacts::live(PolicyOutput::Covered);
                let pixels = pixels.iter().map(|row| row.as_slice());
                preview.texture.upload(&ctx, [2, 2], pixels, covered);
                preview.picture_loop = Some(view.generation);
            }
            let shown = preview.output(&view, liveness, false, false, true, now);
            rows.push((shown.view.row, shown.texture.is_some()));
        }
        rows
    }

    #[test]
    fn a_reader_less_live_loop_never_reads_resting_across_passes() {
        let none_composed = reader_less_passes(None);
        let expected = [
            (Row::Preparing, false),
            (Row::FaceCovered, true),
            (Row::Preparing, false),
        ];
        assert_eq!(none_composed, expected);
        let covered_composed = reader_less_passes(Some(PolicyOutput::Covered));
        let expected = [
            (Row::FaceCovered, false),
            (Row::FaceCovered, true),
            (Row::FaceCovered, false),
        ];
        assert_eq!(covered_composed, expected);
    }

    /// A source whose every start fails: the keeper of the test below
    /// starts nothing.
    struct NoStart;

    impl crate::keeper::LoopSource for NoStart {
        fn start(
            &mut self,
            _: crate::pipeline::Settings,
        ) -> Result<crate::keeper::Started, StageError> {
            Err(fatal(Stage::Output))
        }
    }

    #[test]
    fn unseen_facts_never_carry_the_guide() {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let keeper = Keeper::spawn(Box::new(NoStart), settings).expect("the keeper starts");
        let mut preview = Preview::new();
        preview.set_guide(true);
        let facts = preview.unseen_facts(&keeper, Instant::now());
        assert!(!facts.guide);
    }

    #[test]
    fn unseen_facts_never_carry_the_cannot_update_strip() {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let keeper = Keeper::spawn(Box::new(NoStart), settings).expect("the keeper starts");
        let mut preview = Preview::new();
        preview.set_cannot_update(true);
        let facts = preview.unseen_facts(&keeper, Instant::now());
        assert!(!facts.cannot_update);
    }

    #[test]
    fn the_pass_gives_the_cannot_update_strip_to_the_view_only_when_set() {
        let ctx = egui::Context::default();
        let mut preview = Preview::new();
        let rows = [[0_u8; 8]; 2];
        let covered = PictureFacts::live(PolicyOutput::Covered);
        preview
            .texture
            .upload(&ctx, [2, 2], rows.iter().map(|row| row.as_slice()), covered);
        preview.set_guide(true);
        let cannot = Some(view_model::CANNOT_UPDATE_STRIP_ID);
        for shown in [false, true, false] {
            preview.set_cannot_update(shown);
            let output = preview.output(
                &nobody_reads(),
                Liveness::Live,
                false,
                false,
                true,
                Instant::now(),
            );
            assert_eq!(output.facts.cannot_update, shown);
            let strip = output.view.strip().map(view_model::Message::id);
            let expected = cannot
                .filter(|_| shown)
                .or(Some(view_model::GUIDE_STRIP_ID));
            assert_eq!(strip, expected, "{shown}");
            assert_eq!(preview.last_strip_is_cannot_update(), shown);
            assert_eq!(preview.last_strip_is_guide(), !shown);
        }
    }

    #[test]
    fn unseen_facts_never_carry_the_not_installed_strip() {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let keeper = Keeper::spawn(Box::new(NoStart), settings).expect("the keeper starts");
        let mut preview = Preview::new();
        preview.set_update_not_installed(true);
        let facts = preview.unseen_facts(&keeper, Instant::now());
        assert!(!facts.update_not_installed);
    }

    /// The sentence is given to the drawn view only when set, and a close
    /// of it is that sentence's.
    #[test]
    fn the_pass_gives_the_not_installed_strip_to_the_view_only_when_set() {
        let ctx = egui::Context::default();
        let mut preview = Preview::new();
        let rows = [[0_u8; 8]; 2];
        let covered = PictureFacts::live(PolicyOutput::Covered);
        preview
            .texture
            .upload(&ctx, [2, 2], rows.iter().map(|row| row.as_slice()), covered);
        preview.set_guide(true);
        let sentence = Some(view_model::UPDATE_NOT_INSTALLED_STRIP_ID);
        let guide = Some(view_model::GUIDE_STRIP_ID);
        for shown in [false, true, false] {
            preview.set_update_not_installed(shown);
            let output = preview.output(
                &nobody_reads(),
                Liveness::Live,
                false,
                false,
                true,
                Instant::now(),
            );
            assert_eq!(output.facts.update_not_installed, shown);
            let strip = output.view.strip().map(view_model::Message::id);
            assert_eq!(strip, sentence.filter(|_| shown).or(guide), "{shown}");
            assert_eq!(preview.last_strip_is_update_not_installed(), shown);
            assert_eq!(preview.last_strip_is_guide(), !shown);
        }
    }

    // The face-covered row's strip, through the pass's own clock.

    const STANDING_ID: Option<&str> = Some("state-strip-mask-standing");

    const STOOD: PictureFacts = PictureFacts {
        stood: true,
        ..PictureFacts::live(PolicyOutput::Covered)
    };

    /// Passes of a shown window over a live covered loop, at injected
    /// times. Each pass composes a new frame, so the loop stays live.
    struct Passes {
        preview: Preview,
        ctx: egui::Context,
        start: Instant,
        frames: u64,
        /// The loop's status says its last published frame stood.
        published_stood: bool,
        /// How far the wall clock runs ahead of the monotonic one, as after
        /// a sleep the monotonic clock did not count.
        wall_ahead: Duration,
    }

    impl Passes {
        fn new() -> Passes {
            Passes {
                preview: Preview::new(),
                ctx: egui::Context::default(),
                start: Instant::now(),
                frames: 0,
                published_stood: false,
                wall_ahead: Duration::ZERO,
            }
        }

        /// One pass `ms` after the start on loop `generation`, with
        /// `picture` handed over as `take_picture` hands the reader's
        /// newest one; the id of the strip drawn.
        fn at(
            &mut self,
            ms: u64,
            generation: u64,
            picture: Option<PictureFacts>,
        ) -> Option<&'static str> {
            self.frames += 1;
            let view = LoopView {
                generation,
                status: Some(Status {
                    composed_frames: self.frames,
                    published_stood: self.published_stood,
                    ..status()
                }),
                ..running()
            };
            let since = Duration::from_millis(ms);
            let now = self.start + since;
            let liveness = self.preview.settle(
                &view,
                (now, SystemTime::UNIX_EPOCH + since + self.wall_ahead),
            );
            if let Some(picture) = picture.filter(|_| may_show_preview(&view, liveness, false)) {
                let rows = [[0_u8; 8]; 2];
                let rows = rows.iter().map(|row| row.as_slice());
                self.preview
                    .texture
                    .upload(&self.ctx, [2, 2], rows, picture);
                self.preview.picture_loop = Some(generation);
            }
            let shown = self
                .preview
                .output(&view, liveness, false, false, true, now);
            let mut painted = self.ctx.run_ui(egui::RawInput::default(), |_| {});
            painted.textures_delta.clear();
            assert_eq!(shown.view.row, Row::FaceCovered);
            assert!(!shown.strip_shown || shown.view.strip().is_some());
            shown.view.strip().map(view_model::Message::id)
        }

        /// Passes every 100 ms from `from` to `to` inclusive; the strip of
        /// the last.
        fn run(
            &mut self,
            from: u64,
            to: u64,
            picture: Option<PictureFacts>,
        ) -> Option<&'static str> {
            let mut last = None;
            for ms in (from..=to).step_by(100) {
                last = self.at(ms, 1, picture);
            }
            last
        }
    }

    #[test]
    fn a_stood_picture_raises_its_strip_after_one_second() {
        let mut passes = Passes::new();
        assert_eq!(passes.run(0, 900, Some(STOOD)), None);
        assert_eq!(passes.at(1000, 1, Some(STOOD)), STANDING_ID);
        assert_eq!(passes.at(1100, 1, Some(BLURRED)), BLURRED_ID);
    }

    const BLURRED_ID: Option<&str> = Some("state-strip-mask-blurred");
    const UNAVAILABLE_ID: Option<&str> = Some("state-strip-mask-unavailable");

    /// A covered picture with `mask_hint`, whose frame had a matte when
    /// `matte`.
    const fn hinted(mask_hint: MaskHint, matte: bool) -> PictureFacts {
        PictureFacts {
            mask_hint,
            matte,
            ..PictureFacts::live(PolicyOutput::Covered)
        }
    }

    const BLURRED: PictureFacts = hinted(MaskHint::Blurred, false);
    const UNAVAILABLE: PictureFacts = hinted(MaskHint::Unavailable, false);

    #[test]
    fn an_unavailable_picture_shows_its_sentence_after_one_second_and_never_the_blurred_one() {
        let mut passes = Passes::new();
        assert_eq!(passes.run(0, 900, Some(UNAVAILABLE)), None);
        for ms in (1000..=3000).step_by(100) {
            assert_eq!(passes.at(ms, 1, Some(UNAVAILABLE)), UNAVAILABLE_ID, "{ms}");
        }
        // Kept one second after the condition last held, then gone.
        let live = PictureFacts::live(PolicyOutput::Covered);
        assert_eq!(passes.run(3100, 3900, Some(live)), UNAVAILABLE_ID);
        assert_eq!(passes.at(4000, 1, Some(live)), None);
    }

    #[test]
    fn a_blurred_picture_without_the_flag_keeps_the_blurred_sentence_until_an_unavailable_picture_is_on_screen()
     {
        let mut passes = Passes::new();
        assert_eq!(passes.run(0, 1500, Some(BLURRED)), BLURRED_ID);
        assert_eq!(passes.at(1600, 1, Some(UNAVAILABLE)), UNAVAILABLE_ID);
        assert_eq!(passes.at(1700, 1, Some(BLURRED)), BLURRED_ID);
    }

    #[test]
    fn a_restart_storm_shows_only_the_unavailable_sentence() {
        let mut passes = Passes::new();
        assert_eq!(passes.run(0, 600, Some(BLURRED)), None);
        assert_eq!(passes.run(700, 900, Some(UNAVAILABLE)), None);
        assert_eq!(passes.at(1000, 1, Some(UNAVAILABLE)), UNAVAILABLE_ID);
    }

    /// Cannot come from the pipeline (a stood frame's hint is the no-blur
    /// value); pins the ranking.
    #[test]
    fn a_stood_picture_says_standing_whatever_its_hint() {
        for mask_hint in [MaskHint::NoBlur, MaskHint::Blurred, MaskHint::Unavailable] {
            let stood = PictureFacts {
                stood: true,
                ..hinted(mask_hint, false)
            };
            let mut passes = Passes::new();
            assert_eq!(
                passes.run(0, 1000, Some(stood)),
                STANDING_ID,
                "{mask_hint:?}"
            );
        }
    }

    const UNMASKED_ID: Option<&str> = Some("state-strip-mask-unmasked");

    /// A frame that stood on a kept frame with a face left without its mask
    /// is hinted `Unmasked` by the pipeline: that wins over standing, and a
    /// live picture with the hint says it too.
    #[test]
    fn a_stood_picture_with_an_unmasked_face_says_unmasked_not_standing() {
        let stood = PictureFacts {
            stood: true,
            ..UNMASKED
        };
        for picture in [stood, UNMASKED] {
            let mut passes = Passes::new();
            assert_eq!(passes.run(0, 900, Some(picture)), None, "{picture:?}");
            assert_eq!(passes.at(1000, 1, Some(picture)), UNMASKED_ID);
        }
    }

    #[test]
    fn no_picture_no_strip() {
        let mut passes = Passes::new();
        passes.published_stood = true;
        for ms in (0..=3000).step_by(100) {
            assert_eq!(passes.at(ms, 1, None), None, "{ms}");
        }
    }

    #[test]
    fn the_strip_clock_restarts_when_the_picture_is_cleared() {
        // A wake from sleep: 100 ms by the monotonic clock, 3.5 s by the
        // wall clock (`gap` takes the longer). Only the cleared picture
        // restarts the episode here; the strip clock's own gap rule would
        // merge 100 ms.
        let mut passes = Passes::new();
        assert_eq!(passes.run(0, 1500, Some(STOOD)), STANDING_ID);
        passes.wall_ahead = Duration::from_millis(3400);
        assert_eq!(passes.at(1600, 1, Some(STOOD)), None);
        assert_eq!(passes.at(2599, 1, Some(STOOD)), None);
        assert_eq!(passes.at(2600, 1, Some(STOOD)), STANDING_ID);
        // A gap between passes over `STALE_AFTER` by both clocks.
        let mut passes = Passes::new();
        assert_eq!(passes.run(0, 1500, Some(STOOD)), STANDING_ID);
        assert_eq!(passes.at(2501, 1, Some(STOOD)), None);
        assert_eq!(passes.run(2601, 3401, Some(STOOD)), None);
        assert_eq!(passes.at(3500, 1, Some(STOOD)), None);
        assert_eq!(passes.at(3501, 1, Some(STOOD)), STANDING_ID);
        // The window not painted (`Preview::idle` clears the picture).
        let mut passes = Passes::new();
        assert_eq!(passes.run(0, 1500, Some(STOOD)), STANDING_ID);
        passes.preview.clear_picture();
        assert_eq!(passes.run(1600, 2500, Some(STOOD)), None);
        assert_eq!(passes.at(2600, 1, Some(STOOD)), STANDING_ID);
        // A new loop.
        let mut passes = Passes::new();
        assert_eq!(passes.run(0, 1500, Some(STOOD)), STANDING_ID);
        assert_eq!(passes.at(1600, 2, Some(STOOD)), None);
        assert_eq!(passes.at(2599, 2, Some(STOOD)), None);
        assert_eq!(passes.at(2600, 2, Some(STOOD)), STANDING_ID);
    }

    // The time a face was shown without its mask, kept by the strip clock.

    #[test]
    fn a_new_hold_within_the_memory_is_said_at_once() {
        // Bare for 1.5 s; masked pictures long enough to end the episode;
        // blurred pictures as after the hold is dropped; then a bare one.
        let mut passes = Passes::new();
        assert_eq!(passes.run(0, 1500, Some(UNMASKED)), UNMASKED_ID);
        passes.run(1600, 3000, Some(LIVE));
        passes.run(3100, 3400, Some(BLURRED));
        assert_eq!(passes.at(3500, 1, Some(UNMASKED)), UNMASKED_ID);
        // With no bare time before, the same pictures say nothing yet.
        let mut passes = Passes::new();
        passes.run(1600, 3000, Some(LIVE));
        passes.run(3100, 3400, Some(BLURRED));
        assert_eq!(passes.at(3500, 1, Some(UNMASKED)), None);
    }

    #[test]
    fn a_new_loop_or_a_cleared_picture_drops_the_bare_time() {
        // The same loop and picture: 1.1 s after a second in all, a single
        // bare pass is said.
        let mut passes = Passes::new();
        passes.run(0, 1200, Some(UNMASKED));
        passes.run(1300, 2200, Some(LIVE));
        assert_eq!(passes.at(2300, 1, Some(UNMASKED)), UNMASKED_ID);
        // A new loop.
        let mut passes = Passes::new();
        passes.run(0, 1200, Some(UNMASKED));
        for ms in (1300..=2200).step_by(100) {
            passes.at(ms, 2, Some(LIVE));
        }
        assert_eq!(passes.at(2300, 2, Some(UNMASKED)), None);
        // The picture cleared by a gap between passes over `STALE_AFTER`.
        let mut passes = Passes::new();
        passes.run(0, 1200, Some(UNMASKED));
        passes.at(2201, 1, Some(LIVE));
        assert_eq!(passes.at(2300, 1, Some(UNMASKED)), None);
    }

    #[test]
    fn hiding_the_window_drops_the_bare_time() {
        let settings = crate::settings::UserSettings::default().pipeline(false);
        let keeper = Keeper::spawn(Box::new(NoStart), settings).expect("the keeper starts");
        let mut passes = Passes::new();
        passes.run(0, 1200, Some(UNMASKED));
        passes.preview.idle(&keeper, Some(false));
        // Pictured passes in between, so only the hide can forget.
        passes.run(1300, 2200, Some(LIVE));
        assert_eq!(passes.at(2300, 1, Some(UNMASKED)), None);
    }

    // The background effect's note, through the passes' own clock.

    use crate::pipeline::BackgroundState;
    use crate::view_model::{BackgroundFault, BackgroundNote, NoMatteOutput};

    const CANNOT_RUN_BLUR: Option<BackgroundNote> = Some(BackgroundNote {
        fault: BackgroundFault::CannotRun,
        sent: NoMatteOutput::Blurred,
    });
    const WAITING_BLUR: Option<BackgroundNote> = Some(BackgroundNote {
        fault: BackgroundFault::Waiting,
        sent: NoMatteOutput::Blurred,
    });

    /// A live covered loop of `generation` read by one app, whose effect
    /// is in `state` with the two flags, and whose last published frame
    /// stood when `stood`.
    fn background_loop(
        generation: u64,
        state: BackgroundState,
        (matte_available, background_waiting): (bool, bool),
        stood: bool,
    ) -> LoopView {
        LoopView {
            generation,
            status: Some(Status {
                background: state,
                matte_available,
                background_waiting,
                published_stood: stood,
                ..status()
            }),
            ..running()
        }
    }

    /// A loop whose effect cannot run and whose last frame had no matte.
    fn cannot_run(generation: u64, stood: bool) -> LoopView {
        background_loop(
            generation,
            BackgroundState::CannotRun,
            (false, false),
            stood,
        )
    }

    /// A preview that sends the whole frame blurred without a matte.
    fn blurring() -> Preview {
        let mut preview = Preview::new();
        preview.set_background_sent(Some(NoMatteOutput::Blurred));
        preview
    }

    /// One shown pass of `preview` over `view` at `now`, with `picture`
    /// on screen.
    fn shown_with(
        preview: &mut Preview,
        view: &LoopView,
        picture: PictureFacts,
        now: Instant,
    ) -> PassOutput {
        let ctx = egui::Context::default();
        let rows = [[0_u8; 8]; 2];
        let rows = rows.iter().map(|row| row.as_slice());
        // A texture of this call's context, whose upload the pass below
        // hands over (as `Passes::at` does), so the next call may write the
        // picture again.
        preview.texture.clear();
        preview.texture.upload(&ctx, [2, 2], rows, picture);
        preview.picture_loop = Some(view.generation);
        let shown = preview.output(view, Liveness::Live, false, false, true, now);
        let mut painted = ctx.run_ui(egui::RawInput::default(), |_| {});
        painted.textures_delta.clear();
        shown
    }

    const LIVE: PictureFacts = PictureFacts::live(PolicyOutput::Covered);
    /// A live covered picture whose frame was composed with a matte.
    const LIVE_MATTE: PictureFacts = PictureFacts {
        matte: true,
        ..LIVE
    };
    const UNAVAILABLE_BLUR_ID: Option<&str> = Some("state-strip-background-unavailable-blur");

    #[test]
    fn a_hidden_window_tray_says_the_background_cannot_run() {
        let mut preview = blurring();
        let facts = preview.unseen_facts_of(&cannot_run(1, false), Instant::now());
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
        let tray = view_model::tray::tray_view(&facts, false, None);
        assert_eq!(tray.glyph, view_model::tray::Glyph::MaskWithDot);
        assert_eq!(
            tray.sentence.id(),
            "state-strip-background-unavailable-blur"
        );
    }

    #[test]
    fn a_status_that_cannot_run_puts_the_note_on_the_covered_row() {
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, Instant::now());
        assert_eq!(shown.view.row, Row::FaceCovered);
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        let strip = shown.view.strip().map(view_model::Message::id);
        assert_eq!(strip, UNAVAILABLE_BLUR_ID);
        assert!(shown.texture.is_some());
        // Nothing sent without a matte: no note.
        let mut off = Preview::new();
        let shown = shown_with(&mut off, &cannot_run(1, false), LIVE, Instant::now());
        assert_eq!(shown.facts.background_note, None);
    }

    #[test]
    fn a_new_loop_does_not_inherit_the_waiting_note() {
        let start = Instant::now();
        let waits = (false, true);
        let answers = (true, false);
        let first = background_loop(1, BackgroundState::Starting, waits, false);
        let second = background_loop(2, BackgroundState::Running, answers, false);
        let later = start + Duration::from_millis(10);
        // Hidden passes.
        let mut preview = blurring();
        let facts = preview.unseen_facts_of(&first, start);
        assert_eq!(facts.background_note, WAITING_BLUR);
        assert_eq!(
            preview.unseen_facts_of(&second, later).background_note,
            None
        );
        // Shown passes.
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &first, LIVE, start);
        assert_eq!(shown.facts.background_note, WAITING_BLUR);
        let shown = shown_with(&mut preview, &second, LIVE, later);
        assert_eq!(shown.facts.background_note, None);
        // The same loop keeps it for the hide delay.
        let mut preview = blurring();
        shown_with(&mut preview, &first, LIVE, start);
        let same = background_loop(1, BackgroundState::Running, answers, false);
        let shown = shown_with(&mut preview, &same, LIVE, later);
        assert_eq!(shown.facts.background_note, WAITING_BLUR);
    }

    #[test]
    fn a_stand_clears_the_background_note_at_once() {
        let start = Instant::now();
        let later = start + Duration::from_millis(10);
        // The shown pass reads the picture's own flag.
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, start);
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        let shown = shown_with(&mut preview, &cannot_run(1, false), STOOD, later);
        assert_eq!(shown.facts.background_note, None);
        assert_ne!(
            shown.view.strip().map(view_model::Message::id),
            UNAVAILABLE_BLUR_ID
        );
        // The hidden pass reads the status's.
        let mut preview = blurring();
        let facts = preview.unseen_facts_of(&cannot_run(1, false), start);
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
        let facts = preview.unseen_facts_of(&cannot_run(1, true), later);
        assert_eq!(facts.background_note, None);
        // The stand cleared the clock: a pass after it without the
        // condition shows nothing either.
        let answers = background_loop(1, BackgroundState::Running, (true, false), false);
        let after = later + Duration::from_millis(10);
        assert_eq!(
            preview.unseen_facts_of(&answers, after).background_note,
            None
        );
    }

    #[test]
    fn a_preview_with_no_reader_says_the_background_cannot_run() {
        let view = LoopView {
            readers: ReaderCount::Known(0),
            ..background_loop(1, BackgroundState::CannotRun, (true, true), true)
        };
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &view, LIVE, Instant::now());
        assert_eq!(shown.view.row, Row::FaceCovered);
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        let strip = shown.view.strip().map(view_model::Message::id);
        assert_eq!(strip, UNAVAILABLE_BLUR_ID);
    }

    #[test]
    fn switching_the_effect_off_drops_the_note_at_once() {
        let start = Instant::now();
        let later = start + Duration::from_millis(10);
        let mut preview = blurring();
        let facts = preview.unseen_facts_of(&cannot_run(1, false), start);
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
        preview.set_background_sent(None);
        let facts = preview.unseen_facts_of(&cannot_run(1, false), later);
        assert_eq!(facts.background_note, None);
        let tray = view_model::tray::tray_view(&facts, false, None);
        assert_ne!(tray.glyph, view_model::tray::Glyph::MaskWithDot);
        assert_ne!(
            tray.sentence.id(),
            "state-strip-background-unavailable-blur"
        );
        // From 흐림 to 이미지 with the condition gone: the note kept for the
        // hide delay would name what is no longer sent.
        let mut preview = blurring();
        let facts = preview.unseen_facts_of(&cannot_run(1, false), start);
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
        preview.set_background_sent(Some(NoMatteOutput::Picture));
        let answers = background_loop(1, BackgroundState::CannotRun, (true, false), false);
        let facts = preview.unseen_facts_of(&answers, later);
        assert_eq!(facts.background_note, None);
        // The same value again keeps the clock.
        let mut preview = blurring();
        preview.unseen_facts_of(&cannot_run(1, false), start);
        preview.set_background_sent(Some(NoMatteOutput::Blurred));
        let facts = preview.unseen_facts_of(&answers, later);
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
    }

    #[test]
    fn the_hidden_and_the_shown_pass_share_one_background_clock_per_loop() {
        let start = Instant::now();
        let mut preview = blurring();
        let facts = preview.unseen_facts_of(&cannot_run(1, false), start);
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
        let answers = background_loop(1, BackgroundState::Running, (true, false), false);
        let later = start + Duration::from_millis(10);
        let shown = shown_with(&mut preview, &answers, LIVE, later);
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
    }

    /// Under the fixtures' `blurring()` a live frame with a region left
    /// undrawn was composed with a matte.
    const UNMASKED: PictureFacts = hinted(MaskHint::Unmasked, true);

    /// A loop of `generation` whose effect cannot run and whose last frame
    /// had a matte: the background note's condition does not hold.
    fn cannot_run_with_matte(generation: u64) -> LoopView {
        background_loop(generation, BackgroundState::CannotRun, (true, false), false)
    }

    #[test]
    fn an_unmasked_picture_hides_the_background_note_for_that_pass_only() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run(1, false), BLURRED, at(0));
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        let shown = shown_with(&mut preview, &cannot_run_with_matte(1), UNMASKED, at(10));
        assert_eq!(shown.facts.background_note, None);
        // Inside the hide delay: the clock was not cleared.
        let shown = shown_with(&mut preview, &cannot_run_with_matte(1), LIVE_MATTE, at(20));
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        let shown = shown_with(&mut preview, &cannot_run(1, false), BLURRED, at(30));
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
    }

    #[test]
    fn an_unmasked_pass_still_feeds_the_background_clock() {
        let start = Instant::now();
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, start);
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        // The wait past its bound holds the condition under a picture that
        // had a matte.
        let fed = start + Duration::from_millis(900);
        let waiting = background_loop(1, BackgroundState::CannotRun, (true, true), false);
        let shown = shown_with(&mut preview, &waiting, UNMASKED, fed);
        assert_eq!(shown.facts.background_note, None);
        // Within the hide delay of the pass at 0.9 s, past that of the
        // first: the note comes from the unmasked pass's feeding.
        let answers = background_loop(1, BackgroundState::Running, (true, false), false);
        let later = start + Duration::from_millis(1500);
        let shown = shown_with(&mut preview, &answers, LIVE, later);
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
    }

    /// The status's flag is of the last frame sent, which lags the picture
    /// while frames are composed and not sent: a picture with a matte
    /// raises no note beside it, now or later.
    #[test]
    fn a_picture_with_a_matte_beside_a_status_s_old_false_raises_no_background_note() {
        let start = Instant::now();
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE_MATTE, start);
        assert_eq!(shown.facts.background_note, None);
        let later = start + 2 * SECOND;
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE_MATTE, later);
        assert_eq!(shown.facts.background_note, None);
    }

    /// A pin: a face shown without its mask decides the pass before the
    /// matte fact, so even a picture without a matte shows no note then.
    #[test]
    fn an_unmasked_picture_without_a_matte_shows_no_background_note_in_its_pass() {
        let mut premise = blurring();
        let masked = hinted(MaskHint::NoBlur, false);
        let shown = shown_with(&mut premise, &cannot_run(1, false), masked, Instant::now());
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR, "premise");
        let mut preview = blurring();
        let picture = hinted(MaskHint::Unmasked, false);
        let shown = shown_with(&mut preview, &cannot_run(1, false), picture, Instant::now());
        assert_eq!(shown.facts.background_note, None);
    }

    /// The mirror: a picture without a matte raises the note in its first
    /// pass, whatever the status's older flag says.
    #[test]
    fn a_picture_without_a_matte_beside_a_status_s_old_true_raises_the_note_at_once() {
        let mut preview = blurring();
        let shown = shown_with(
            &mut preview,
            &cannot_run_with_matte(1),
            LIVE,
            Instant::now(),
        );
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
    }

    /// A pass that takes no picture reads the last sent frame's flag, as it
    /// reads its stand and its face without a mask, not the frozen
    /// picture's.
    #[test]
    fn a_pass_not_counted_shown_reads_the_status_s_matte_flag_not_the_frozen_picture_s() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run_with_matte(1), LIVE_MATTE, at(0));
        assert_eq!(shown.facts.background_note, None);
        let shown = drawn_unshown(&mut preview, &cannot_run(1, false), at(10));
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        // The mirror, past the hide delay of the shown pass's feeding.
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, at(0));
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        let past = start + view_model::MASK_NOTE_HIDE_DELAY + Duration::from_millis(100);
        let shown = drawn_unshown(&mut preview, &cannot_run_with_matte(1), past);
        assert_eq!(shown.facts.background_note, None);
        let shown = drawn_unshown(&mut preview, &cannot_run_with_matte(1), past + SECOND);
        assert_eq!(shown.facts.background_note, None);
    }

    /// The tray is given a shown pass's facts, so its sentence follows the
    /// picture's own matte fact while an app reads the camera.
    #[test]
    fn the_tray_s_sentence_follows_the_picture_s_matte_flag_in_a_shown_pass() {
        let note = "state-strip-background-unavailable-blur";
        let mut preview = blurring();
        let shown = shown_with(
            &mut preview,
            &cannot_run(1, false),
            LIVE_MATTE,
            Instant::now(),
        );
        let tray = view_model::tray::tray_view(&shown.facts, false, None);
        assert_ne!(tray.sentence.id(), note);
        let mut preview = blurring();
        let shown = shown_with(
            &mut preview,
            &cannot_run_with_matte(1),
            LIVE,
            Instant::now(),
        );
        let tray = view_model::tray::tray_view(&shown.facts, false, None);
        assert_eq!(tray.sentence.id(), note);
    }

    #[test]
    fn a_burst_of_unmasked_frames_blanks_the_note_only_while_it_lasts() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let running = |flags| background_loop(1, BackgroundState::Running, flags, false);
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &running((false, true)), LIVE, at(0));
        assert_eq!(shown.facts.background_note, WAITING_BLUR);
        let shown = shown_with(&mut preview, &running((true, false)), UNMASKED, at(10));
        assert_eq!(shown.facts.background_note, None);
        let shown = shown_with(&mut preview, &running((false, false)), BLURRED, at(20));
        assert_eq!(shown.facts.background_note, WAITING_BLUR);
        let shown = shown_with(&mut preview, &running((false, true)), BLURRED, at(30));
        assert_eq!(shown.facts.background_note, WAITING_BLUR);
    }

    #[test]
    fn a_hidden_pass_shows_no_background_note_while_the_published_frame_is_unmasked() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        // One status update writes the matte flag with the unmasked one, so
        // a published frame with a face without its mask had a matte.
        let published = |published_unmasked| LoopView {
            generation: 1,
            status: Some(Status {
                background: BackgroundState::CannotRun,
                matte_available: true,
                background_waiting: false,
                published_unmasked,
                ..status()
            }),
            ..running()
        };
        let mut preview = blurring();
        let facts = preview.unseen_facts_of(&cannot_run(1, false), at(0));
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
        let facts = preview.unseen_facts_of(&published(true), at(10));
        assert_eq!(facts.background_note, None);
        let facts = preview.unseen_facts_of(&published(false), at(20));
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
    }

    /// A pin: a stand wins over the unmasked hint it carries.
    #[test]
    fn a_stood_picture_with_an_undrawn_region_still_clears_the_clock() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let stood_unmasked = PictureFacts {
            stood: true,
            ..UNMASKED
        };
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, at(0));
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        let shown = shown_with(&mut preview, &cannot_run(1, false), stood_unmasked, at(10));
        assert_eq!(shown.facts.background_note, None);
        // Within what would have been the hide delay: the clock is empty.
        let shown = shown_with(&mut preview, &cannot_run_with_matte(1), LIVE_MATTE, at(20));
        assert_eq!(shown.facts.background_note, None);
    }

    /// A pin: with no picture and neither published flag the note follows
    /// the status's condition and its hide delay.
    #[test]
    fn with_no_picture_and_no_flag_the_status_alone_decides() {
        let start = Instant::now();
        let mut preview = blurring();
        let facts = preview.unseen_facts_of(&cannot_run(1, false), start);
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
        let inside = start + Duration::from_millis(10);
        let facts = preview.unseen_facts_of(&cannot_run_with_matte(1), inside);
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
        let past = start + view_model::MASK_NOTE_HIDE_DELAY;
        let facts = preview.unseen_facts_of(&cannot_run_with_matte(1), past);
        assert_eq!(facts.background_note, None);
    }

    /// A pin: a frame with a matte and no face without its mask keeps the
    /// note for its hide delay.
    #[test]
    fn a_matte_frame_without_an_unmasked_face_keeps_the_notes_tail() {
        let start = Instant::now();
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, start);
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        let inside = start + Duration::from_millis(10);
        for picture in [
            LIVE_MATTE,
            hinted(MaskHint::Blurred, true),
            hinted(MaskHint::Unavailable, true),
        ] {
            let shown = shown_with(&mut preview, &cannot_run_with_matte(1), picture, inside);
            assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR, "{picture:?}");
        }
        let past = start + view_model::MASK_NOTE_HIDE_DELAY;
        let shown = shown_with(&mut preview, &cannot_run_with_matte(1), LIVE_MATTE, past);
        assert_eq!(shown.facts.background_note, None);
    }

    /// A status whose last published frame stood and held a face without
    /// its mask as given.
    fn published(stood: bool, unmasked: bool) -> Status {
        Status {
            published_stood: stood,
            published_unmasked: unmasked,
            ..status()
        }
    }

    #[test]
    fn not_described_reads_the_picture_then_the_published_flags() {
        let stood_unmasked = PictureFacts {
            stood: true,
            ..UNMASKED
        };
        let neither = published(false, false);
        let rows: [(Option<PictureFacts>, Option<Status>, NotDescribed); 11] = [
            (Some(STOOD), Some(neither), NotDescribed::Stood),
            (Some(UNMASKED), Some(neither), NotDescribed::Unmasked),
            (Some(LIVE), Some(neither), NotDescribed::No),
            (Some(stood_unmasked), Some(neither), NotDescribed::Stood),
            // A picture held decides a stand and a face without its mask;
            // the status's flags, of the last frame sent, do not.
            (Some(LIVE), Some(published(true, false)), NotDescribed::No),
            (Some(LIVE), Some(published(false, true)), NotDescribed::No),
            (None, Some(published(true, false)), NotDescribed::Stood),
            (None, Some(published(false, true)), NotDescribed::Unmasked),
            (None, Some(published(true, true)), NotDescribed::Stood),
            (None, Some(neither), NotDescribed::No),
            (None, None, NotDescribed::No),
        ];
        for (picture, status, expected) in rows {
            let got = not_described(picture, status.as_ref());
            assert_eq!(got, expected, "{picture:?} {status:?}");
        }
    }

    /// A loop of generation 1 whose effect cannot run, with the matte
    /// flags `(matte_available, background_waiting)` and the last sent
    /// frame's two flags `(published_stood, published_unmasked)`.
    fn sent_flags(matte: (bool, bool), (stood, unmasked): (bool, bool)) -> LoopView {
        let view = background_loop(1, BackgroundState::CannotRun, matte, stood);
        LoopView {
            status: view.status.map(|status| Status {
                published_unmasked: unmasked,
                ..status
            }),
            ..view
        }
    }

    #[test]
    fn a_whole_blurred_picture_keeps_its_note_while_the_last_sent_frame_was_unmasked() {
        // Frames are not sent, so the status still holds the last sent
        // frame's flag; the picture on screen is whole-blurred.
        let view = sent_flags((true, true), (false, true));
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &view, BLURRED, Instant::now());
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
    }

    /// One drawn pass of `preview` over `view` at `now` that is not counted
    /// shown: no picture is taken, so the one held stays on screen.
    fn drawn_unshown(preview: &mut Preview, view: &LoopView, now: Instant) -> PassOutput {
        preview.output(view, Liveness::Live, false, false, false, now)
    }

    #[test]
    fn a_drawn_pass_that_takes_no_picture_reads_the_published_frame_for_the_background_note() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run_with_matte(1), UNMASKED, at(0));
        assert_eq!(shown.facts.background_note, None);
        // The held picture is frozen; the frames sent have no matte.
        let shown = drawn_unshown(&mut preview, &cannot_run(1, false), at(10));
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
    }

    #[test]
    fn a_frozen_unmasked_picture_says_so_over_the_tray_s_background_note() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut preview = blurring();
        shown_with(&mut preview, &cannot_run_with_matte(1), UNMASKED, at(0));
        drawn_unshown(&mut preview, &cannot_run(1, false), at(500));
        // The mask note is due: the picture held has shown the bare face
        // for over a second.
        let shown = drawn_unshown(&mut preview, &cannot_run(1, false), at(1100));
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        assert_eq!(shown.facts.mask_note, Some(MaskNote::Unmasked));
        let strip = shown.view.strip().map(view_model::Message::id);
        assert_eq!(strip, Some(MaskNote::Unmasked.strip_id()));
    }

    /// A preview whose unmasked note is shown at 1100 ms: shown passes with
    /// an `UNMASKED` picture over a matte status every 0.6 s at most (a gap
    /// of `MASK_NOTE_HIDE_DELAY` or more would start a new episode).
    fn unmasked_note_raised(start: Instant) -> Preview {
        let mut preview = blurring();
        let matte = cannot_run_with_matte(1);
        for millis in [0, 600] {
            let now = start + Duration::from_millis(millis);
            shown_with(&mut preview, &matte, UNMASKED, now);
        }
        let shown = shown_with(
            &mut preview,
            &matte,
            UNMASKED,
            start + Duration::from_millis(1100),
        );
        assert_eq!(strip_of(&shown), Some(MaskNote::Unmasked.strip_id()));
        preview
    }

    fn strip_of(shown: &PassOutput) -> Option<&'static str> {
        shown.view.strip().map(view_model::Message::id)
    }

    #[test]
    fn a_whole_blurred_frame_after_an_unmasked_one_has_its_background_note_at_once() {
        let start = Instant::now();
        let mut preview = unmasked_note_raised(start);
        // The picture's own blurred hint replaces the unmasked note, and the
        // background note leads over it.
        let at = start + Duration::from_millis(1200);
        let shown = shown_with(&mut preview, &cannot_run(1, false), BLURRED, at);
        assert_eq!(strip_of(&shown), UNAVAILABLE_BLUR_ID);
    }

    #[test]
    fn a_live_frame_under_a_live_background_note_yields_the_line_at_once() {
        let start = Instant::now();
        let mut preview = unmasked_note_raised(start);
        let at = start + Duration::from_millis(1200);
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, at);
        assert_eq!(strip_of(&shown), UNAVAILABLE_BLUR_ID);
        let past = start + Duration::from_millis(2150);
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, past);
        assert_eq!(strip_of(&shown), UNAVAILABLE_BLUR_ID);
    }

    /// A pin: with no background note the unmasked note keeps its hide
    /// delay over live frames.
    #[test]
    fn without_a_background_note_a_live_frame_keeps_the_unmasked_note_for_its_hide_delay() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut preview = unmasked_note_raised(start);
        let matte = cannot_run_with_matte(1);
        for millis in [1200, 2099] {
            let shown = shown_with(&mut preview, &matte, LIVE_MATTE, at(millis));
            assert_eq!(shown.facts.background_note, None, "{millis}");
            assert_eq!(strip_of(&shown), UNMASKED_ID, "{millis}");
        }
        // A second after the last unmasked picture, at 1.1 s.
        let shown = shown_with(&mut preview, &matte, LIVE_MATTE, at(2100));
        assert_eq!(strip_of(&shown), None);
    }

    /// The `n`-th pass 33 ms apart after `from` milliseconds past `start`.
    fn pass_at(start: Instant, from: u64, n: u64) -> (u64, Instant) {
        let millis = from + 33 * n;
        (millis, start + Duration::from_millis(millis))
    }

    #[test]
    fn a_frame_without_a_matte_takes_the_line_and_keeps_it_for_its_hold() {
        let start = Instant::now();
        let mut preview = unmasked_note_raised(start);
        let (no_matte, at) = pass_at(start, 1100, 1);
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, at);
        assert_eq!(strip_of(&shown), UNAVAILABLE_BLUR_ID);
        // The background note lingers for a second after that frame; the
        // unmasked note's own tail ends earlier, underneath it.
        for n in 2..=32 {
            let (millis, at) = pass_at(start, 1100, n);
            let shown = shown_with(&mut preview, &cannot_run_with_matte(1), LIVE_MATTE, at);
            let lingers = millis - no_matte < 1000;
            let expected = if lingers { UNAVAILABLE_BLUR_ID } else { None };
            assert_eq!(strip_of(&shown), expected, "{millis}");
        }
    }

    #[test]
    fn an_unmasked_frame_takes_the_line_back_and_keeps_it() {
        let start = Instant::now();
        let mut preview = unmasked_note_raised(start);
        let (_, at) = pass_at(start, 1100, 1);
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, at);
        assert_eq!(strip_of(&shown), UNAVAILABLE_BLUR_ID);
        let (_, at) = pass_at(start, 1100, 2);
        let shown = shown_with(&mut preview, &cannot_run_with_matte(1), UNMASKED, at);
        assert_eq!(strip_of(&shown), UNMASKED_ID);
        // Both notes only linger now (the background one until a second
        // after 1133 ms): the unmasked one, last true, keeps the line.
        for n in 3..=30 {
            let (millis, at) = pass_at(start, 1100, n);
            let picture = if n % 2 == 1 { LIVE_MATTE } else { UNMASKED };
            let shown = shown_with(&mut preview, &cannot_run_with_matte(1), picture, at);
            assert_eq!(strip_of(&shown), UNMASKED_ID, "{millis}");
            if picture == LIVE_MATTE {
                assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR, "{millis}");
            }
        }
    }

    #[test]
    fn a_frozen_masked_picture_under_a_live_background_note_gives_the_note_the_line() {
        let start = Instant::now();
        let mut preview = unmasked_note_raised(start);
        let (_, at) = pass_at(start, 1100, 1);
        shown_with(&mut preview, &cannot_run_with_matte(1), LIVE_MATTE, at);
        // The held masked picture is frozen; the frames sent have no matte.
        let (_, at) = pass_at(start, 1100, 2);
        let shown = drawn_unshown(&mut preview, &cannot_run(1, false), at);
        assert_eq!(shown.facts.mask_note, Some(MaskNote::Unmasked));
        assert_eq!(strip_of(&shown), UNAVAILABLE_BLUR_ID);
    }

    /// A pin: the latch reads the held picture's own hint, which a stood
    /// frame with an undrawn region carries.
    #[test]
    fn a_frozen_stood_unmasked_picture_says_so_over_the_background_note() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let stood_unmasked = PictureFacts {
            stood: true,
            ..UNMASKED
        };
        let mut preview = blurring();
        let matte = cannot_run_with_matte(1);
        for millis in [0, 600] {
            shown_with(&mut preview, &matte, stood_unmasked, at(millis));
        }
        let shown = shown_with(&mut preview, &matte, stood_unmasked, at(1100));
        assert_eq!(strip_of(&shown), UNMASKED_ID);
        let shown = drawn_unshown(&mut preview, &cannot_run(1, false), at(1133));
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        assert_eq!(strip_of(&shown), UNMASKED_ID);
    }

    #[test]
    fn the_memory_s_sentence_yields_to_the_background_note_of_a_whole_blurred_frame() {
        let start = Instant::now();
        let mut preview = blurring();
        let matte = cannot_run_with_matte(1);
        // Bare for 594 ms, masked to 2574 ms, bare again from 2607 ms: the
        // sum reaches a second at 3036 ms (594 + 13 × 33 ms), in an
        // episode that has lasted 429 ms.
        for n in 0..=91 {
            let picture = if n <= 18 || n >= 79 {
                UNMASKED
            } else {
                LIVE_MATTE
            };
            let (millis, at) = pass_at(start, 0, n);
            let shown = shown_with(&mut preview, &matte, picture, at);
            assert_eq!(strip_of(&shown), None, "{millis}");
        }
        let (_, at) = pass_at(start, 0, 92);
        let shown = shown_with(&mut preview, &matte, UNMASKED, at);
        assert_eq!(strip_of(&shown), UNMASKED_ID);
        let (_, at) = pass_at(start, 0, 93);
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, at);
        assert_eq!(shown.facts.mask_note, Some(MaskNote::Unmasked));
        assert_eq!(strip_of(&shown), UNAVAILABLE_BLUR_ID);
    }

    /// A pin: under a running model a lone frame without a matte raises no
    /// background note, so the unmasked note keeps the line.
    #[test]
    fn under_a_running_model_a_frame_without_a_matte_in_a_bare_showing_raises_no_background_note() {
        let start = Instant::now();
        let running = |flags| background_loop(1, BackgroundState::Running, flags, false);
        let mut preview = blurring();
        for millis in [0, 600] {
            let at = start + Duration::from_millis(millis);
            shown_with(&mut preview, &running((true, false)), UNMASKED, at);
        }
        let passes = [
            (1100, (true, false), UNMASKED),
            (1133, (false, false), LIVE),
            (1166, (true, false), UNMASKED),
            (1199, (true, false), UNMASKED),
        ];
        for (millis, flags, picture) in passes {
            let at = start + Duration::from_millis(millis);
            let shown = shown_with(&mut preview, &running(flags), picture, at);
            assert_eq!(shown.facts.background_note, None, "{millis}");
            assert_eq!(strip_of(&shown), UNMASKED_ID, "{millis}");
        }
    }

    /// A logic-only pass feeds the background clock but leaves the latch:
    /// the note it raises lingers on the next drawn pass without the line.
    #[test]
    fn a_logic_only_pass_leaves_the_line_with_the_unmasked_sentence() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut preview = unmasked_note_raised(start);
        let shown = shown_with(
            &mut preview,
            &cannot_run_with_matte(1),
            LIVE_MATTE,
            at(1133),
        );
        assert_eq!(strip_of(&shown), UNMASKED_ID);
        let facts = preview.unseen_facts_of(&cannot_run(1, false), at(1166));
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
        let shown = shown_with(
            &mut preview,
            &cannot_run_with_matte(1),
            LIVE_MATTE,
            at(1199),
        );
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        assert_eq!(strip_of(&shown), UNMASKED_ID);
    }

    /// A pin of the chosen rule over frames that really alternate, each
    /// sent: odd passes a picture without a matte (the background note's
    /// condition holds), even passes one with a face left without its mask
    /// and a matte. Each pass says the sentence true of its own picture.
    #[test]
    fn alternating_frames_with_and_without_a_matte_say_each_pass_s_own_sentence() {
        let start = Instant::now();
        let mut preview = unmasked_note_raised(start);
        for n in 1..=27 {
            let (millis, at) = pass_at(start, 1100, n);
            let (picture, view, expected) = if n % 2 == 1 {
                (LIVE, cannot_run(1, false), UNAVAILABLE_BLUR_ID)
            } else {
                (UNMASKED, cannot_run_with_matte(1), UNMASKED_ID)
            };
            let shown = shown_with(&mut preview, &view, picture, at);
            assert_eq!(strip_of(&shown), expected, "{millis}");
        }
    }

    #[test]
    fn a_drawn_pass_that_takes_no_picture_does_not_stand_on_a_frozen_stood_picture() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run_with_matte(1), STOOD, at(0));
        assert_eq!(shown.facts.background_note, None);
        let shown = drawn_unshown(&mut preview, &cannot_run(1, false), at(10));
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
    }

    #[test]
    fn a_drawn_pass_that_takes_no_picture_hides_the_note_while_the_published_frame_is_unmasked() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut preview = blurring();
        let shown = shown_with(&mut preview, &cannot_run(1, false), LIVE, at(0));
        assert_eq!(shown.facts.background_note, CANNOT_RUN_BLUR);
        // Inside the hide delay, the held picture live and fully masked.
        let view = sent_flags((true, false), (false, true));
        let shown = drawn_unshown(&mut preview, &view, at(10));
        assert_eq!(shown.facts.background_note, None);
    }

    #[test]
    fn an_unseen_pass_with_both_published_flags_clears_the_clock() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut preview = blurring();
        let facts = preview.unseen_facts_of(&cannot_run(1, false), at(0));
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
        let both = sent_flags((true, false), (true, true));
        assert_eq!(preview.unseen_facts_of(&both, at(10)).background_note, None);
        // Within what would have been the hide delay: the stand cleared it.
        let facts = preview.unseen_facts_of(&cannot_run_with_matte(1), at(20));
        assert_eq!(facts.background_note, None);
    }

    #[test]
    fn an_unseen_unmasked_pass_still_feeds_the_background_clock() {
        let start = Instant::now();
        let mut preview = blurring();
        let facts = preview.unseen_facts_of(&cannot_run(1, false), start);
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
        // The condition holds (the wait is past its bound) and the last
        // sent frame held a face without its mask.
        let fed = start + Duration::from_millis(900);
        let unmasked = sent_flags((true, true), (false, true));
        assert_eq!(
            preview.unseen_facts_of(&unmasked, fed).background_note,
            None
        );
        let answers = background_loop(1, BackgroundState::Running, (true, false), false);
        let later = start + Duration::from_millis(1500);
        let facts = preview.unseen_facts_of(&answers, later);
        assert_eq!(facts.background_note, CANNOT_RUN_BLUR);
    }

    #[test]
    fn a_stopping_loop_is_shown_as_stopped() {
        let view = LoopView {
            phase: Phase::Stopping,
            ..running()
        };
        assert_eq!(shown_liveness(&view, Duration::ZERO), Liveness::Stopped);
        assert_eq!(shown_liveness(&running(), Duration::ZERO), Liveness::Live);
        let stale = shown_liveness(&running(), SECOND * 2);
        assert_eq!(stale, Liveness::Stopped);
    }

    #[test]
    fn no_loop_is_shown_as_not_started() {
        for phase in [Phase::Idle, Phase::Starting] {
            let view = LoopView { phase, ..idle() };
            let liveness = shown_liveness(&view, Duration::ZERO);
            assert_eq!(liveness, Liveness::NotStarted, "{phase:?}");
        }
    }

    // The recovery rows, through the real path from the keeper's view.

    use view_model::Row;

    const KINDS: [CaptureErrorKind; 8] = [
        CaptureErrorKind::Permission,
        CaptureErrorKind::NoCamera,
        CaptureErrorKind::NotFound,
        CaptureErrorKind::Busy,
        CaptureErrorKind::FormatNotOffered,
        CaptureErrorKind::Timeout,
        CaptureErrorKind::Other,
        CaptureErrorKind::ProcessNotStarted,
    ];

    /// Every stage but capture.
    const OTHER_STAGES: [Stage; 6] = [
        Stage::Detect,
        Stage::Track,
        Stage::Segment,
        Stage::Pose,
        Stage::Render,
        Stage::Output,
    ];

    fn failed_start(error: StageError) -> Option<StartError> {
        Some(StartError {
            error,
            ended_by_itself: false,
        })
    }

    fn ended(error: StageError) -> Option<StartError> {
        Some(StartError {
            error,
            ended_by_itself: true,
        })
    }

    fn fatal(stage: Stage) -> StageError {
        StageError {
            stage,
            recovery: Recovery::Fatal,
        }
    }

    /// The row the window shows for `view` without a picture, with the
    /// liveness the pass would give it.
    fn row_of(view: &LoopView) -> Row {
        let liveness = shown_liveness(view, Duration::ZERO);
        view_model::window_view(&facts(view, liveness, None, false), false).row
    }

    /// No loop, after a start that returned `start_error`.
    fn after(start_error: Option<StartError>) -> LoopView {
        LoopView {
            start_error,
            ..idle()
        }
    }

    #[test]
    fn failed_start_kinds_table() {
        let expected = |kind| match kind {
            CaptureErrorKind::Busy | CaptureErrorKind::NotFound => Row::CameraCannotOpen,
            CaptureErrorKind::NoCamera => Row::NoCamera,
            CaptureErrorKind::Permission => Row::CameraPermissionOff,
            CaptureErrorKind::FormatNotOffered => Row::CameraFormatUnusable,
            CaptureErrorKind::Timeout
            | CaptureErrorKind::Other
            | CaptureErrorKind::ProcessNotStarted => Row::Stopped,
        };
        for kind in KINDS {
            let view = after(failed_start(StageError::capture(kind)));
            assert_eq!(row_of(&view), expected(kind), "{kind:?}");
        }
        for stage in OTHER_STAGES {
            let view = after(failed_start(fatal(stage)));
            let row = if stage == Stage::Detect {
                Row::CoverNotStarted
            } else {
                Row::Stopped
            };
            assert_eq!(row_of(&view), row, "{stage:?}");
        }
    }

    /// Only "no camera" reads the no-camera row: a camera that is busy or
    /// went away keeps the row that says so.
    #[test]
    fn not_found_and_busy_still_show_the_cannot_open_row() {
        for kind in [CaptureErrorKind::NotFound, CaptureErrorKind::Busy] {
            let view = after(failed_start(StageError::capture(kind)));
            assert_eq!(row_of(&view), Row::CameraCannotOpen, "{kind:?}");
        }
        let view = after(failed_start(StageError::capture(
            CaptureErrorKind::NoCamera,
        )));
        assert_eq!(row_of(&view), Row::NoCamera);
    }

    /// A live loop composing the neutral frame while `kind` stands.
    fn standing(kind: CaptureErrorKind) -> LoopView {
        LoopView {
            status: Some(Status {
                capture: Some(StageError::capture(kind)),
                capture_standing: Some(kind),
                composed: Some(PolicyOutput::Neutral),
                ..status()
            }),
            ..running()
        }
    }

    /// Per standing kind on a live loop: the row, whether the camera row's
    /// fact is read, and the strip the window draws.
    #[test]
    fn running_standing_kinds_table() {
        for kind in KINDS {
            let view = standing(kind);
            let unavailable = matches!(
                kind,
                CaptureErrorKind::Busy
                    | CaptureErrorKind::NotFound
                    | CaptureErrorKind::NoCamera
                    | CaptureErrorKind::Other
                    | CaptureErrorKind::FormatNotOffered
            );
            let (expected, strip) = match kind {
                CaptureErrorKind::Busy
                | CaptureErrorKind::NotFound
                | CaptureErrorKind::NoCamera => (
                    Row::CameraCannotOpen,
                    Some("state-strip-cannot-open-camera"),
                ),
                CaptureErrorKind::Other | CaptureErrorKind::FormatNotOffered => {
                    (Row::CameraCannotOpen, Some("state-strip-camera-silent"))
                }
                CaptureErrorKind::Permission => (Row::CameraPermissionOff, None),
                // The policy's row for the neutral frame, which has no strip.
                // `ProcessNotStarted` is made only by a start's first open and
                // is never published to a running loop (ADR-0032). Should it
                // ever stand, this row has no strip and no button and the
                // silent-run row never replaces it, so it would be silent with
                // no end: the pin shows that state, it does not bless it.
                CaptureErrorKind::Timeout | CaptureErrorKind::ProcessNotStarted => {
                    (Row::Preparing, None)
                }
            };
            let read = facts(&view, Liveness::Live, None, false);
            let shown = view_model::window_view(&read, false);
            assert_eq!(shown.row, expected, "{kind:?}");
            assert_eq!(read.camera_unavailable, unavailable, "{kind:?}");
            assert_eq!(shown.strip().map(|message| message.id()), strip, "{kind:?}");
        }
        assert!(!facts(&running(), Liveness::Live, None, false).camera_unavailable);
        assert!(facts(&silent_for(SILENT_RUN), Liveness::Live, None, false).camera_unavailable);
    }

    /// The fact is the standing kind, or a long silent run with no error
    /// standing, set with `camera_unavailable`. A standing kind decides
    /// whatever the run.
    #[test]
    fn only_other_an_unusable_picture_size_or_a_long_silent_run_read_as_camera_silent() {
        for run in [0, SILENT_RUN] {
            for kind in KINDS {
                let view = standing(kind);
                let view = LoopView {
                    status: view.status.map(|status| Status {
                        capture_silent_run: run,
                        ..status
                    }),
                    ..view
                };
                let read = facts(&view, Liveness::Live, None, false);
                let silent = matches!(
                    kind,
                    CaptureErrorKind::Other | CaptureErrorKind::FormatNotOffered
                );
                assert_eq!(read.camera_silent, silent, "{kind:?} {run}");
                assert!(!read.camera_silent || read.camera_unavailable, "{kind:?}");
            }
        }
        assert!(!facts(&running(), Liveness::Live, None, false).camera_silent);
        let short = facts(&silent_for(SILENT_RUN - 1), Liveness::Live, None, false);
        assert!(!short.camera_silent);
        let long = facts(&silent_for(SILENT_RUN), Liveness::Live, None, false);
        assert!(long.camera_silent && long.camera_unavailable);
    }

    /// `ProcessNotStarted` is a failed start's kind (the capture process's
    /// open, ADR-0032); the list that reads "camera unavailable" names
    /// what a camera itself reports, and it is left out of it on purpose:
    /// standing on a running loop it reads neither unavailable nor silent.
    /// It is made only by a start's first open and is never published to a
    /// running loop; should it ever stand, its row has no strip and no
    /// button and the silent-run row never replaces it, so it would be
    /// silent with no end: the pin shows that state, it does not bless it.
    #[test]
    fn a_process_not_started_is_not_read_as_camera_unavailable() {
        let view = standing(CaptureErrorKind::ProcessNotStarted);
        let read = facts(&view, Liveness::Live, None, false);
        assert!(!read.camera_unavailable);
        assert!(!read.camera_silent);
    }

    /// Only a failed start of the capture process gets the stopped row's
    /// own strip: not a loop that ended by itself, not another failed
    /// start that reads stopped, not the kind standing on a running loop.
    #[test]
    fn a_start_that_could_not_start_the_capture_process_says_so() {
        // The facts, row and strip with the liveness the pass would give.
        let read = |view: &LoopView| {
            let read = facts(view, shown_liveness(view, Duration::ZERO), None, false);
            let shown = view_model::window_view(&read, false);
            let strip = shown.strip().map(|message| message.id());
            (read.start_failure, shown.row, strip, shown.action)
        };
        let not_started = StageError::capture(CaptureErrorKind::ProcessNotStarted);
        let try_again = Some(view_model::Action::TryAgain);
        assert_eq!(
            read(&after(failed_start(not_started))),
            (
                Some(StartFailure::CaptureProcess),
                Row::Stopped,
                Some("state-strip-stopped-not-started"),
                try_again
            )
        );
        let (failure, row, strip, _) = read(&after(ended(not_started)));
        assert_eq!(
            (failure, row, strip),
            (None, Row::Stopped, Some("state-strip-stopped"))
        );
        for kind in [CaptureErrorKind::Timeout, CaptureErrorKind::Other] {
            let (_, row, strip, _) = read(&after(failed_start(StageError::capture(kind))));
            let expected = (Row::Stopped, Some("state-strip-stopped"));
            assert_eq!((row, strip), expected, "{kind:?}");
        }
        let (_, row, strip, _) = read(&standing(CaptureErrorKind::ProcessNotStarted));
        assert_eq!((row, strip), (Row::Preparing, None));
    }

    #[test]
    fn a_standing_format_error_with_a_reopen_running_reads_starting() {
        let view = LoopView {
            can_reopen: true,
            reopening: true,
            ..standing(CaptureErrorKind::FormatNotOffered)
        };
        assert_eq!(row_of(&view), Row::Starting);
    }

    /// Rule 14's camera row sits above rule 15's. The second half is built
    /// by hand to pin that order only: in the loop the two never outlive
    /// each other, since the frame that clears the standing kind also
    /// rewrites the inference state.
    #[test]
    fn a_standing_format_error_outranks_the_other_size_inference_failure() {
        let other_size = StageError::capture(CaptureErrorKind::FormatNotOffered);
        let both = standing(CaptureErrorKind::FormatNotOffered);
        let both = LoopView {
            status: both.status.map(|status| Status {
                inference: InferenceState::Failed(other_size),
                ..status
            }),
            ..both
        };
        assert_eq!(row_of(&both), Row::CameraCannotOpen);
        let inference_only = LoopView {
            status: both.status.map(|status| Status {
                capture: None,
                capture_standing: None,
                ..status
            }),
            ..both
        };
        assert_eq!(row_of(&inference_only), Row::InferenceUnavailable);
    }

    // A camera that answers only timeouts, with no error standing.

    /// A live loop composing the neutral frame after `run` capture timeouts
    /// in a row, with no error standing.
    fn silent_for(run: u64) -> LoopView {
        LoopView {
            status: Some(Status {
                capture: Some(StageError::capture(CaptureErrorKind::Timeout)),
                capture_standing: None,
                capture_silent_run: run,
                composed: Some(PolicyOutput::Neutral),
                ..status()
            }),
            ..running()
        }
    }

    #[test]
    fn a_long_silent_run_is_the_camera_row_with_the_silent_sentence() {
        let short = facts(&silent_for(SILENT_RUN - 1), Liveness::Live, None, false);
        assert!(
            !short.camera_unavailable && !short.camera_silent,
            "{short:?}"
        );
        assert_eq!(view_model::window_view(&short, false).row, Row::Preparing);
        let long = facts(&silent_for(SILENT_RUN), Liveness::Live, None, false);
        assert!(long.camera_unavailable && long.camera_silent, "{long:?}");
        let shown = view_model::window_view(&long, false);
        assert_eq!(shown.row, Row::CameraCannotOpen);
        assert_eq!(
            shown.strip().map(|message| message.id()),
            Some("state-strip-camera-silent")
        );
    }

    #[test]
    fn a_standing_error_keeps_its_own_facts_whatever_the_silent_run() {
        let view = standing(CaptureErrorKind::Busy);
        let view = LoopView {
            status: view.status.map(|status| Status {
                capture_silent_run: SILENT_RUN * 2,
                ..status
            }),
            ..view
        };
        let read = facts(&view, Liveness::Live, None, false);
        assert!(read.camera_unavailable && !read.camera_silent, "{read:?}");
        let shown = view_model::window_view(&read, false);
        assert_eq!(
            shown.strip().map(|message| message.id()),
            Some("state-strip-cannot-open-camera")
        );
    }

    /// Rule 14 reads the picture on screen first, whatever made the fact.
    #[test]
    fn a_long_silent_run_over_a_covered_picture_still_drawn_is_the_pictures_row() {
        let picture = Some(PictureFacts::live(PolicyOutput::Covered));
        let read = facts(&silent_for(SILENT_RUN), Liveness::Live, picture, false);
        assert!(read.camera_unavailable, "{read:?}");
        assert_eq!(view_model::window_view(&read, false).row, Row::FaceCovered);
    }

    /// A reopen of a camera that is still silent does not break the run,
    /// so the row and its button are back once the reopen is answered.
    #[test]
    fn while_reopening_a_long_silent_run_reads_starting_and_the_camera_row_is_back_after_it() {
        let reopening = LoopView {
            can_reopen: true,
            reopening: true,
            ..silent_for(SILENT_RUN + 5)
        };
        assert_eq!(row_of(&reopening), Row::Starting);
        let answered = LoopView {
            reopening: false,
            ..reopening
        };
        let read = facts(&answered, Liveness::Live, None, false);
        let shown = view_model::window_view(&read, true);
        assert_eq!(shown.row, Row::CameraCannotOpen);
        assert_eq!(shown.action, Some(view_model::Action::TryAgain));
    }

    /// A press there would do nothing, so the row offers no button.
    #[test]
    fn a_long_silent_run_on_a_loop_that_cannot_reopen_draws_no_try_again() {
        let view = LoopView {
            can_reopen: false,
            ..silent_for(SILENT_RUN)
        };
        let read = facts(&view, Liveness::Live, None, false);
        let shown = view_model::window_view(&read, true);
        assert_eq!(shown.row, Row::CameraCannotOpen);
        assert_eq!(shown.action, None);
    }

    // The chosen camera.

    /// `view` started on a chosen camera that is still the stored choice.
    fn chosen(view: LoopView) -> LoopView {
        LoopView {
            camera_chosen: true,
            ..view
        }
    }

    #[test]
    fn a_not_found_start_on_the_default_camera_keeps_the_cannot_open_row() {
        let view = after(failed_start(StageError::capture(
            CaptureErrorKind::NotFound,
        )));
        assert!(!facts(&view, Liveness::NotStarted, None, false).chosen_camera_not_found);
        assert_eq!(row_of(&view), Row::CameraCannotOpen);
    }

    #[test]
    fn a_not_found_start_on_the_chosen_camera_reads_the_chosen_camera_row() {
        let view = chosen(after(failed_start(StageError::capture(
            CaptureErrorKind::NotFound,
        ))));
        assert!(facts(&view, Liveness::NotStarted, None, false).chosen_camera_not_found);
        assert_eq!(row_of(&view), Row::ChosenCameraAbsent);
    }

    /// The camera is there, only held: the general row and its 다시 시도.
    #[test]
    fn a_busy_chosen_camera_keeps_the_cannot_open_row_with_try_again() {
        let view = chosen(after(failed_start(StageError::capture(
            CaptureErrorKind::Busy,
        ))));
        let read = facts(&view, Liveness::NotStarted, None, false);
        assert!(!read.chosen_camera_not_found);
        let shown = view_model::window_view(&read, true);
        assert_eq!(shown.row, Row::CameraCannotOpen);
        assert_eq!(shown.action, Some(view_model::Action::TryAgain));
        let running = chosen(standing(CaptureErrorKind::Busy));
        assert!(!facts(&running, Liveness::Live, None, false).chosen_camera_not_found);
        assert_eq!(row_of(&running), Row::CameraCannotOpen);
    }

    /// A running loop's last error is replaced by the next timeout while
    /// the camera is still gone; the standing kind is what says so.
    #[test]
    fn a_running_chosen_camera_not_found_keeps_its_row_when_the_last_error_is_a_timeout() {
        let view = chosen(LoopView {
            status: Some(Status {
                capture: Some(StageError::capture(CaptureErrorKind::Timeout)),
                capture_standing: Some(CaptureErrorKind::NotFound),
                composed: Some(PolicyOutput::Neutral),
                ..status()
            }),
            ..running()
        });
        assert!(facts(&view, Liveness::Live, None, false).chosen_camera_not_found);
        assert_eq!(row_of(&view), Row::ChosenCameraAbsent);
    }

    /// A loop that ended by itself carries no start failure; neither does
    /// a failed start at another stage.
    #[test]
    fn only_a_capture_not_found_reads_as_the_chosen_camera_not_found() {
        let not_found = StageError::capture(CaptureErrorKind::NotFound);
        let ended_by_itself = chosen(after(ended(not_found)));
        assert!(
            !facts(&ended_by_itself, Liveness::NotStarted, None, false).chosen_camera_not_found
        );
        for kind in KINDS {
            let view = chosen(after(failed_start(StageError::capture(kind))));
            let read = facts(&view, Liveness::NotStarted, None, false).chosen_camera_not_found;
            assert_eq!(read, kind == CaptureErrorKind::NotFound, "{kind:?}");
        }
        for stage in OTHER_STAGES {
            let view = chosen(after(failed_start(fatal(stage))));
            assert!(!facts(&view, Liveness::NotStarted, None, false).chosen_camera_not_found);
        }
    }

    #[test]
    fn facts_carry_the_cameras_listed_and_whether_the_camera_is_outdated() {
        let view = LoopView {
            cameras_listed: 3,
            camera_outdated: true,
            ..running()
        };
        let read = facts(&view, Liveness::Live, None, false);
        assert_eq!((read.cameras_listed, read.camera_outdated), (3, true));
    }

    #[test]
    fn facts_carry_whether_the_loop_waits_for_a_reader() {
        for lately in [false, true] {
            let view = LoopView {
                readers: ReaderCount::Known(0),
                reader_lately: lately,
                ..running()
            };
            assert_eq!(
                facts(&view, Liveness::Live, None, false).reader_lately,
                lately
            );
        }
    }

    #[test]
    fn facts_carry_whether_the_loop_can_reopen_and_is_reopening() {
        for (can_reopen, reopening) in [(false, false), (true, false), (true, true)] {
            let view = LoopView {
                can_reopen,
                reopening,
                ..standing(CaptureErrorKind::Busy)
            };
            let read = facts(&view, Liveness::Live, None, false);
            assert_eq!((read.can_reopen, read.reopening), (can_reopen, reopening));
        }
        let view = LoopView {
            can_reopen: true,
            reopening: true,
            ..standing(CaptureErrorKind::Busy)
        };
        assert_eq!(row_of(&view), Row::Starting);
        let read = facts(&idle(), Liveness::NotStarted, None, false);
        assert!(!read.can_reopen && !read.reopening);
    }

    #[test]
    fn facts_say_whether_a_loop_exists_or_is_starting() {
        for (phase, exists) in [
            (Phase::Idle, false),
            (Phase::Starting, true),
            (Phase::Running, true),
            (Phase::Stopping, false),
        ] {
            let view = LoopView { phase, ..running() };
            let read = facts(&view, Liveness::NotStarted, None, false);
            assert_eq!(read.loop_exists_or_starting, exists, "{phase:?}");
        }
    }

    #[test]
    fn facts_carry_the_access_state() {
        let permission = failed_start(StageError::capture(CaptureErrorKind::Permission));
        for access in [
            None,
            Some(Access::Granted),
            Some(Access::Pending),
            Some(Access::Refused),
        ] {
            let view = LoopView {
                access,
                ..after(permission)
            };
            assert_eq!(
                facts(&view, Liveness::NotStarted, None, false).access,
                access
            );
            let row = if access == Some(Access::Pending) {
                Row::CameraAccessAsking
            } else {
                Row::CameraPermissionOff
            };
            assert_eq!(row_of(&view), row, "{access:?}");
        }
    }

    #[test]
    fn a_loop_that_died_after_its_detector_failed_does_not_say_no_camera_was_opened() {
        let view = after(ended(fatal(Stage::Detect)));
        assert_eq!(row_of(&view), Row::Stopped);
    }

    /// A loop the keeper stopped because its detector was given up ends by
    /// itself with the detector's error, of any recovery: the row is
    /// `Stopped` and the facts say why. Any other end, and a failed start at
    /// the detector, do not.
    #[test]
    fn a_loop_stopped_on_its_detector_is_stopped_on_detector() {
        for recovery in [Recovery::Retry, Recovery::Restart, Recovery::Fatal] {
            let gone = StageError {
                stage: Stage::Detect,
                recovery,
            };
            let view = after(ended(gone));
            assert_eq!(row_of(&view), Row::Stopped, "{recovery:?}");
            let read = facts(&view, Liveness::NotStarted, None, false);
            assert!(read.stopped_on_detector, "{recovery:?}");
        }
        for view in [
            after(ended(fatal(Stage::Output))),
            after(ended(StageError::capture(CaptureErrorKind::Busy))),
            after(failed_start(fatal(Stage::Detect))),
            running(),
        ] {
            let read = facts(&view, Liveness::NotStarted, None, false);
            assert!(!read.stopped_on_detector, "{view:?}");
        }
    }

    #[test]
    fn a_loop_that_ended_by_itself_with_a_busy_capture_error_reads_stopped() {
        for kind in [
            CaptureErrorKind::Busy,
            CaptureErrorKind::NotFound,
            CaptureErrorKind::FormatNotOffered,
        ] {
            let view = after(ended(StageError::capture(kind)));
            assert_eq!(row_of(&view), Row::Stopped, "{kind:?}");
        }
    }

    /// Written out again rather than computed, so a wrong arm disagrees.
    #[test]
    fn start_failure_of_table() {
        use StartFailure::{CameraFormat, CameraUnavailable, CaptureProcess, Detector, NoCamera};
        let table = [
            (Stage::Capture(CaptureErrorKind::Permission), None),
            (Stage::Capture(CaptureErrorKind::NoCamera), Some(NoCamera)),
            (
                Stage::Capture(CaptureErrorKind::NotFound),
                Some(CameraUnavailable),
            ),
            (
                Stage::Capture(CaptureErrorKind::Busy),
                Some(CameraUnavailable),
            ),
            (
                Stage::Capture(CaptureErrorKind::FormatNotOffered),
                Some(CameraFormat),
            ),
            (Stage::Capture(CaptureErrorKind::Timeout), None),
            (Stage::Capture(CaptureErrorKind::Other), None),
            (
                Stage::Capture(CaptureErrorKind::ProcessNotStarted),
                Some(CaptureProcess),
            ),
            (Stage::Detect, Some(Detector)),
            (Stage::Track, None),
            (Stage::Segment, None),
            (Stage::Pose, None),
            (Stage::Render, None),
            (Stage::Output, None),
        ];
        for (stage, expected) in table {
            let error = fatal(stage);
            assert_eq!(start_failure_of(failed_start(error)), expected, "{stage:?}");
            assert_eq!(start_failure_of(ended(error)), None, "{stage:?}");
        }
        assert_eq!(start_failure_of(None), None);
    }

    // The sentence said while covering is replaced and the tray is not
    // confirmed.

    const NOT_IN_EFFECT: Option<&str> = Some(view_model::OFF_NOT_IN_EFFECT_STRIP_ID);

    /// A running loop that holds covering on in place of the user's Off.
    fn covering_replaced(generation: u64) -> LoopView {
        LoopView {
            generation,
            replaced: Replaced {
                covering_off: true,
                show_as_is: false,
            },
            ..running()
        }
    }

    /// Drawn passes over loops whose picture the test sets, at times after
    /// `start`.
    struct TrayPasses {
        preview: Preview,
        ctx: egui::Context,
        start: Instant,
    }

    impl TrayPasses {
        fn new() -> TrayPasses {
            TrayPasses {
                preview: Preview::new(),
                ctx: egui::Context::default(),
                start: Instant::now(),
            }
        }

        /// One drawn pass `ms` after the start over `view` with a picture
        /// of `policy` on screen; its row and the id of its strip.
        fn at(
            &mut self,
            ms: u64,
            view: &LoopView,
            policy: PolicyOutput,
        ) -> (Row, Option<&'static str>) {
            let rows = [[0_u8; 8]; 2];
            let rows = rows.iter().map(|row| row.as_slice());
            let picture = PictureFacts::live(policy);
            self.preview
                .texture
                .upload(&self.ctx, [2, 2], rows, picture);
            let now = self.start + Duration::from_millis(ms);
            let shown = self
                .preview
                .output(view, Liveness::Live, false, false, true, now);
            let mut painted = self.ctx.run_ui(egui::RawInput::default(), |_| {});
            painted.textures_delta.clear();
            (
                shown.view.row,
                shown.view.strip().map(view_model::Message::id),
            )
        }

        /// The strip of a covered pass over loop 1 at `ms`.
        fn covered(&mut self, ms: u64) -> Option<&'static str> {
            let (row, strip) = self.at(ms, &covering_replaced(1), PolicyOutput::Covered);
            assert_eq!(row, Row::FaceCovered, "{ms}");
            strip
        }
    }

    #[test]
    fn a_tray_unconfirmed_for_under_a_second_changes_no_strip() {
        let mut passes = TrayPasses::new();
        for ms in (0..=900).step_by(100) {
            assert_eq!(passes.covered(ms), None, "{ms}");
        }
        // A confirmation in between starts the second anew.
        passes.preview.set_tray_confirmed(true);
        assert_eq!(passes.covered(950), None);
        passes.preview.set_tray_confirmed(false);
        assert_eq!(passes.covered(1000), None);
        assert_eq!(passes.covered(1900), None);
    }

    #[test]
    fn a_tray_unconfirmed_for_a_second_raises_the_strip() {
        let mut passes = TrayPasses::new();
        for ms in (0..=900).step_by(100) {
            assert_eq!(passes.covered(ms), None, "{ms}");
        }
        assert_eq!(passes.covered(1000), NOT_IN_EFFECT);
        let shown = passes.preview.output(
            &covering_replaced(1),
            Liveness::Live,
            false,
            false,
            true,
            passes.start + SECOND * 2,
        );
        assert!(shown.facts.tray_unconfirmed);
        assert!(shown.facts.replaced.covering_off);
    }

    #[test]
    fn a_confirmed_tray_drops_it_in_the_next_pass() {
        let mut passes = TrayPasses::new();
        for ms in (0..=1000).step_by(100) {
            passes.covered(ms);
        }
        assert_eq!(passes.covered(1100), NOT_IN_EFFECT, "premise");
        passes.preview.set_tray_confirmed(true);
        assert_eq!(passes.covered(1200), None);
    }

    #[test]
    fn the_tray_clock_outlives_a_new_loop_and_a_change_of_row() {
        let mut passes = TrayPasses::new();
        for ms in (0..=400).step_by(100) {
            assert_eq!(passes.covered(ms), None, "{ms}");
        }
        let (row, _) = passes.at(500, &covering_replaced(1), PolicyOutput::NoPerson);
        assert_eq!(row, Row::NoPerson, "premise: another row");
        let (row, strip) = passes.at(600, &covering_replaced(2), PolicyOutput::Covered);
        assert_eq!((row, strip), (Row::FaceCovered, None), "a new loop");
        let (row, strip) = passes.at(1000, &covering_replaced(2), PolicyOutput::Covered);
        assert_eq!((row, strip), (Row::FaceCovered, NOT_IN_EFFECT));
    }

    /// The reason alone never raises the strip through the pass: with
    /// nothing replaced, a covered picture says nothing new however long the
    /// tray has gone unconfirmed.
    #[test]
    fn a_covered_picture_without_the_bit_says_nothing_new_though_the_tray_is_unconfirmed() {
        let mut passes = TrayPasses::new();
        for ms in (0..=1400).step_by(100) {
            passes.at(ms, &running(), PolicyOutput::Covered);
        }
        let (row, strip) = passes.at(1500, &running(), PolicyOutput::Covered);
        assert_eq!(row, Row::FaceCovered, "premise");
        assert_ne!(strip, NOT_IN_EFFECT);
        let shown = passes.preview.output(
            &running(),
            Liveness::Live,
            false,
            false,
            true,
            passes.start + Duration::from_millis(1600),
        );
        assert!(shown.facts.tray_unconfirmed, "premise: the reason");
        assert!(!shown.facts.replaced.covering_off);
    }

    /// The blurred face-lost row says why through the pass once the tray
    /// has gone unconfirmed for a second while "show as is" is replaced.
    #[test]
    fn the_blurred_row_says_why_through_the_pass() {
        let view = LoopView {
            replaced: Replaced {
                covering_off: false,
                show_as_is: true,
            },
            ..running()
        };
        let mut passes = TrayPasses::new();
        for ms in (0..=1000).step_by(100) {
            passes.at(ms, &view, BLUR);
        }
        let kept = Some(view_model::BLURRED_KEPT_STRIP_ID);
        assert_eq!(
            passes.at(1100, &view, BLUR),
            (Row::FaceNotFoundBlurred, kept)
        );
    }

    /// Facts of a pass that is not drawn carry what the loop holds and never
    /// the reason, however long the tray has gone unconfirmed.
    #[test]
    fn an_undrawn_pass_carries_the_bits_and_no_tray_sentence() {
        let mut passes = TrayPasses::new();
        for ms in (0..=1500).step_by(100) {
            passes.covered(ms);
        }
        assert_eq!(passes.covered(1600), NOT_IN_EFFECT, "premise");
        let view = LoopView {
            replaced: Replaced {
                covering_off: true,
                show_as_is: true,
            },
            ..covering_replaced(1)
        };
        let unseen = passes
            .preview
            .unseen_facts_of(&view, passes.start + Duration::from_millis(1700));
        assert_eq!(unseen.replaced, view.replaced);
        assert!(!unseen.tray_unconfirmed);
    }
}
