// SPDX-License-Identifier: GPL-3.0-or-later
//! What the loop reports to the app: what was last sent and why, and how
//! each stage is doing. Holds no pixel, rect, landmark or device id.

use std::time::Duration;

use garim_core::{CaptureErrorKind, Fallback, PolicyOutput, StageError};

/// How many capture timeouts in a row make a camera "silent for long":
/// ten seconds at the product's capture timeout of 167 ms. Ten seconds is
/// the long end of what comparable projects wait: Chromium waits 10 s for
/// a first frame and OpenCV's Media Foundation backend 10 s per grab, and
/// libwebrtc reports a frozen camera after 4 s (sources at `WARM_UP` in
/// `crates/garim-capture/src/windows/reopen.rs`); Blink's frame monitor,
/// which does not run by default, would mute after 25 frame intervals, 100
/// before a first frame, 0.8 to 3.3 s at 30 fps (sources at `WARM_UP` in
/// `crates/garim-capture/src/macos/reopen.rs`). It is also above the
/// slowest healthy start recorded, up to about 5.8 s without a frame: a
/// first frame after at most 0.82 s, and some starts two to five seconds
/// more (the product's capture limits in `source.rs`).
pub const SILENT_RUN: u64 = 60;

/// How the inference side is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InferenceState {
    /// Detections are arriving.
    Running,
    /// No plan has arrived yet, a panic is being recovered from, or the
    /// output waited longer than [`super::Limits::output_limit`] for one
    /// with no frame it could send again, or held its last frame until it
    /// was older than [`super::Limits::hold_bound`]. Never set while a
    /// frame is being sent again.
    Unavailable,
    /// The detector failed (to build or to run) and is not available on
    /// this frame, or the frame has another size; frames are neutral.
    Failed(StageError),
    /// The inference thread has ended: the loop was stopped, or gave up
    /// because the virtual camera could not be made.
    Stopped,
}

/// Whether the background effect can run (ADR-0028 item 5), as the
/// inference thread last saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundState {
    /// The effect is off (and before a loop's first frame with it on).
    Off,
    /// On and open, no successful run read since the switch-on, the last
    /// loss of the segmenter, the last reopen or the last new capture
    /// generation; also while a step from before a switch-off is in
    /// flight, for [`super::HOLD_BOUND`].
    Starting,
    /// The segmenter answers.
    Running,
    /// Inside a `Restart`'s wait of one capture timeout.
    WaitingToRetry,
    /// Closed by the rule until the effect is switched off and on.
    CannotRun,
    /// A build or run has not answered for [`super::HOLD_BOUND`] of
    /// capture time.
    NotAnswering,
}

/// A copy of the loop's state, read with [`super::Pipeline::status`].
///
/// The fields are written by two threads (`capture`, `capture_standing`,
/// `inference`, `dropped_pairs`, `capture_timeouts`, `capture_silent_run`
/// and `background` by the inference thread, the rest, `matte_available`
/// and `background_waiting` included, by the
/// output thread, which also sets `inference` to `Unavailable` when it
/// waited too long for a plan or its hold ended by age), and a copy may be one
/// update apart between them; a reader that shows the status reads it again
/// on every repaint tick rather than reacting to one field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    /// The policy of the last frame the driver took (`SendOutcome::Sent`),
    /// as published, so a frame that fell back reads as `Neutral`. `None`
    /// before the first.
    pub published: Option<PolicyOutput>,
    /// Why that frame is neutral, if `compose` said.
    pub fallback: Option<Fallback>,
    /// Whether that frame was a kept frame the cover sent again at the
    /// policy's stand request (`Published::stood`), not its own capture.
    /// `false` before the first and for a neutral frame.
    pub published_stood: bool,
    /// Whether the cover drew at least one `Mask` region of that frame as
    /// its blur instead of the mask (`OutputFrame::blurred_instead_of_mask`).
    /// Written by every composed frame the driver took: `false` before the
    /// first, for a neutral frame and for a frame that stood. Unchanged by a
    /// frame sent again, which is the same frame. So right after a send of a
    /// new frame is counted (`sent` is that frame's number plus one) the
    /// flag is that frame's.
    pub published_mask_blurred: bool,
    /// Whether the cover left a region of that frame as the frame is, or the
    /// frame stood on a kept frame that had one, so a face may show without
    /// its mask (`Published::left_undrawn`, `Published::stood_with_undrawn`;
    /// ADR-0004's amendment of 2026-12-21). Written as
    /// `published_mask_blurred` is; `false` for a neutral frame.
    pub published_unmasked: bool,
    /// Whether the background effect can run; written by the inference
    /// thread with each hand-over.
    pub background: BackgroundState,
    /// A matte usable for that frame was offered to the compose and the
    /// frame is not neutral. It does not say the background was replaced
    /// in that frame (a whole-frame cover, a held or a stood frame draws
    /// no composite). Written by every composed frame the driver took, as
    /// `published_mask_blurred` is; `false` for a neutral frame.
    pub matte_available: bool,
    /// The effect is on and no pair has been composed with a matte available
    /// for more than [`super::HOLD_BOUND`] of capture time. A pair that is
    /// skipped or too old, for which no frame was composed and sealed, or
    /// whose frame is neutral, counts as one without; whether the transport
    /// took the frame plays no part. Written with every update the output
    /// thread makes.
    pub background_waiting: bool,
    /// The last capture error, cleared by the next frame.
    pub capture: Option<StageError>,
    /// The kind of the capture error that still stands: set by a capture
    /// error that is not a timeout, kept through timeouts, errors of other
    /// stages and frames of another size than the loop runs at, and cleared
    /// by the first frame at that size (whatever the detector then does).
    /// `None` when a loop starts. A kind only, never a device or a path.
    ///
    /// Why it exists beside `capture`: what the capture side answers after
    /// an error differs by backend (a timeout on Linux, Windows and the
    /// fake; the macOS timeout hook can repeat `NotFound`; a closed camera
    /// answers `Other` each time), and `capture` holds only the last
    /// answer, so a timeout after the error would erase it there. This is
    /// the one fact that says the error still stands whatever the backend
    /// repeats.
    pub capture_standing: Option<CaptureErrorKind>,
    /// The inference side.
    pub inference: InferenceState,
    /// The detector was given up for this loop: its build failed for good,
    /// or it failed on 30 frames in a row (`Fatal` runs aside); with the
    /// error it was given up with. Every frame after it is neutral. Written
    /// by the inference thread in the same update as `inference`, one frame
    /// late after a panic; never cleared in a loop's life.
    pub detector_gone: Option<StageError>,
    /// The last error of the output side: making or starting the camera,
    /// building the cover, or a send. Cleared by the next frame sent.
    pub output: Option<StageError>,
    /// Whether the output thread runs; `false` once it ended: stopped, gave
    /// up because the camera could not be made, or ended by a panic.
    pub running: bool,
    /// Frames the driver took, frames sent again included.
    pub sent: u64,
    /// Of those, neutral frames.
    pub neutral_sent: u64,
    /// Why the frame `published` describes is neutral, when it is a neutral
    /// frame with no `fallback` (one the output thread sent on its own
    /// account, not one `compose` refused); `None` for every other sent
    /// frame and before the first. Written in the same update as
    /// `published`, so a copy holds the two together; a frame that was not
    /// taken (`Dropped`, `NotFeeding`, `NothingToSend`, a send error)
    /// changes neither.
    pub neutral_cause: Option<NeutralCause>,
    /// The ordinal, among the frames the driver took (frames sent again
    /// included, from 0), of the frame `neutral_cause` names: the value
    /// `sent` had before that frame. Meaningful only while `neutral_cause`
    /// is `Some`. A reader that holds the n-th sent frame and a copy with
    /// `sent > n` knows that frame's cause exactly when the copy has
    /// `neutral_cause == Some(_)` and `neutral_at == n`; any other copy
    /// says nothing about frame n.
    pub neutral_at: u64,
    /// The neutral frames with no `fallback` the driver took, by cause,
    /// counted with `neutral_cause`; their total is the number of sent
    /// frames whose policy is `Neutral` and whose fallback is `None`. A
    /// neutral frame that was not taken is not counted, as `neutral_sent`
    /// does not count it.
    pub neutral_causes: NeutralCounts,
    /// Frames composed but not taken (`Dropped`, `NotFeeding`,
    /// `NothingToSend`); a frame sent again that was not taken is not
    /// counted.
    pub not_sent: u64,
    /// Runs of sends the driver refused for want of room
    /// (`SendOutcome::Dropped`, a full driver queue): raised by one at each
    /// refused send, a frame sent again and a neutral frame included, that
    /// follows any other outcome or is the loop's first. Only grows in a
    /// loop's life, so a reader that sees it change knows that a run ended
    /// and another began since its last read, even when `refused_in_run`
    /// is no lower than it was.
    pub refused_runs: u64,
    /// The length, in sends, of the current unbroken run of refusals
    /// counted in `refused_runs`. Ended (set to 0) by any other outcome of
    /// a send or a send again: a frame the driver took (`Sent`), a
    /// transport not fed (`NotFeeding`), a publish that failed
    /// (`NothingToSend`), or a send error. A send again that found nothing
    /// to send reached no driver and changes neither count.
    pub refused_in_run: u64,
    /// Frame-and-plan pairs replaced in the mailbox before the output took
    /// them.
    pub dropped_pairs: u64,
    /// Capture timeouts handed over by the inference thread since the loop
    /// started, whatever their recovery (a timeout met while the loop is
    /// stopping is not handed over and not counted). A silence the capture
    /// names `NotFound` or `Other` is not counted (`capture_standing` shows
    /// that); on Windows a reopen gives every mailbox a timeout, which is
    /// counted although it is not a silence. Kept in the status so a reader
    /// has it in the same copy as `capture` and `dropped_pairs`; the view
    /// does not show it. Counted in the hand-over's own status write, so the
    /// output thread can take that pair and write a line of its own before
    /// the count includes it.
    pub capture_timeouts: u64,
    /// Capture timeouts handed over in a row since the last camera frame
    /// handed over (of any size) or since the loop started. A frame sets
    /// it to zero; a capture error of another kind leaves it (that error
    /// stands and has its own row). Each timeout is one whole wait of the
    /// loop's frame wait, except the one a reopen publishes early, so a
    /// run of [`SILENT_RUN`] is at least about ten seconds without a frame.
    /// The window's camera row and the keeper's rule for a user's retry
    /// read this one count.
    pub capture_silent_run: u64,
    /// Pairs older than `Limits::output_limit` when taken (sent inside
    /// `Limits::hold_bound`, or sent as the neutral frame beyond their
    /// limit), and pairs sent as the neutral frame because they turned
    /// older than their limit while drawn (a sleep, a stall); each pair
    /// once. A capture error and a neutral plan are not counted, nor is a
    /// pair late at the take that goes out neutral because a neutral frame
    /// was owed, its cover could not be built, or its cover panicked. The
    /// second kind also shows as `fallback` `CoverFailed` with stage
    /// `Output`; this count is what tells such a timing drop from a cover
    /// failure.
    pub late: u64,
    /// The policy of the last frame the output thread composed, whether or
    /// not the driver then took it: what the preview shows, so a window
    /// showing the preview shows this state. `None` before the first; a
    /// frame that fell back reads as `Neutral`.
    pub composed: Option<PolicyOutput>,
    /// Frames the output thread handed to the transport, whatever the
    /// outcome (sent, not taken, or a send error), and each attempt to
    /// send its last frame again that reached the transport, so a hold does
    /// not read as a stopped loop; a frame whose cover panicked is not
    /// counted. Written by that thread only, so a count that stands still
    /// means the output thread gets no frame out
    /// (`crate::view_model::liveness`).
    pub composed_frames: u64,
    /// The error of the transport's last failed start (the virtual
    /// camera's start tried on each pass, not the pipeline's own start,
    /// which `LoopView::start_error` names): `None` before any start has
    /// failed and from the moment a start succeeds. It tells a start being
    /// tried (session `NotFeeding`, `None` here) from one that failed
    /// (`NotFeeding`, `Some`): ADR-0023, decision 3. Unlike `output`, no
    /// send's or cover's error is written here.
    pub transport_start: Option<StageError>,
    /// How late the output thread runs, for the log.
    pub timing: Timing,
}

/// Why the output thread sent a neutral frame that carries no fallback. A
/// neutral frame with a fallback names its own reason there (the policy's
/// neutral plan, a cover that failed while drawing). A name without a
/// payload, as WebRTC's `qualityLimitationReason` is; counted per cause in
/// [`NeutralCounts`], as WebRTC keeps a record per reason and OBS a counter
/// per cause of a lost frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NeutralCause {
    /// The first frame of a loop, sent before any pair (the start that
    /// opened the feed owes it too; this is the name it gets).
    StartUp,
    /// Owed after a start that opened a new feed: the first frame the
    /// driver takes from it is neutral.
    NewFeed,
    /// Owed after a send, or a send again, that failed.
    AfterSendError,
    /// A pair older than the output limit when taken, held to that limit:
    /// its plan may show a kept frame (the freeze, a stand request) or was
    /// made under other settings than those current.
    TooOldAtOutputLimit,
    /// Any other pair older than the hold bound when taken.
    TooOldAtHoldBound,
    /// The frame being sent again reached the hold bound by its capture.
    HoldEnded,
    /// No pair came within the output limit and no frame could be sent
    /// again.
    NoPairInTime,
    /// The pair's frame is the capture's timeout. A pair whose frame is a
    /// capture error is named by it whichever reason sent its neutral frame.
    CaptureTimeout,
    /// The pair's frame is any other capture error, the closed feed's
    /// included.
    CaptureError,
    /// The cover could not be built: its build failed, is in back-off, or
    /// failed for good under these settings.
    CoverUnavailable,
}

impl NeutralCause {
    /// Every cause, in the order [`NeutralCounts`] keeps them and the log
    /// prints them.
    pub const ALL: [NeutralCause; 10] = [
        NeutralCause::StartUp,
        NeutralCause::NewFeed,
        NeutralCause::AfterSendError,
        NeutralCause::TooOldAtOutputLimit,
        NeutralCause::TooOldAtHoldBound,
        NeutralCause::HoldEnded,
        NeutralCause::NoPairInTime,
        NeutralCause::CaptureTimeout,
        NeutralCause::CaptureError,
        NeutralCause::CoverUnavailable,
    ];

    /// Its place in [`NeutralCause::ALL`]: the declaration order, which
    /// `ALL` follows (tested).
    const fn index(self) -> usize {
        self as usize
    }
}

/// Neutral frames with no fallback the driver took, one count per
/// [`NeutralCause`], in the order of [`NeutralCause::ALL`]. Counts only
/// grow while a loop runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NeutralCounts([u64; 10]);

impl NeutralCounts {
    /// No count yet: what a loop starts with.
    pub const ZERO: NeutralCounts = NeutralCounts([0; 10]);

    /// The count of `cause`.
    pub fn of(&self, cause: NeutralCause) -> u64 {
        self.0[cause.index()]
    }

    /// The sum over every cause.
    pub fn total(&self) -> u64 {
        self.0.iter().sum()
    }

    pub(super) fn count(&mut self, cause: NeutralCause) {
        self.0[cause.index()] += 1;
    }
}

/// Counts for the log of how late the loop runs, and of the pairs it did
/// not send because covering was switched on again or the face-lost
/// setting was other than the "show as is" they were planned under; kept
/// by the output thread. It also carries the background effect's two frame
/// counts for the "loop stopped" line.
/// Buckets are by length: [up to 0.5 s, up to 1 s, longer or not computable].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// Gaps longer than `Limits::output_limit` in which no pair was sent as a
    /// processed frame, from the last such pair's capture to the clock as the
    /// output thread began sending the next one, or to the stop for a gap
    /// still open then.
    pub gaps: [u64; 3],
    /// Ages at take of the pairs older than `output_limit` when taken,
    /// whether they were then sent (inside [`super::Limits::hold_bound`]) or
    /// not; a capture error and a policy-neutral pair are not counted, nor
    /// is a pair inside its limit that goes out neutral because a neutral
    /// frame was owed, its cover could not be built, or its cover panicked.
    pub late_ages: [u64; 3],
    /// Attempts to send the last frame again that began more than
    /// `output_limit` after the previous attempt of any kind began, by the
    /// loop's clock: the output thread woke late while it held a frame.
    pub late_sends: u64,
    /// Frames sent again that the driver took.
    pub resent: u64,
    /// Pairs the driver took that were older than `output_limit` when
    /// taken and did not turn older than their limit while drawn.
    pub sent_late: u64,
    /// Pairs planned with covering off that were not sent because the
    /// output thread read covering on again: before the draw, or after it
    /// and before the frame left (`output.rs`, `send_pair`). Not logged:
    /// up to three per switch, read by tests.
    pub skipped_not_covering: u64,
    /// Pairs planned "show as is" that were not sent because the output
    /// thread read another face-lost setting: before the draw, or after it
    /// and before the frame left (`output.rs`, `send_pair`). On the "loop
    /// stopped" line: on Windows it counts what the window's going away
    /// withheld.
    pub skipped_as_is: u64,
    /// Composed frames the driver took while the background effect was on,
    /// the neutral frame not counted: a frame the plan sends neutral while
    /// the effect is on (a plan too old, the neutral frame owed after a send
    /// error or a new feed, a capture error), a frame whose compose fell
    /// back to the neutral frame (a cover that failed, a pair that turned
    /// late while drawn) and a frame sent again unchanged (it repeats a frame
    /// already counted; `resent` counts those, not split by effect or matte,
    /// so they cannot be folded back in) are outside this count.
    pub effect_frames: u64,
    /// Those of `effect_frames` for which a matte usable for the frame was
    /// offered to the compose, by the matte's size in
    /// `garim_render::MATTE_SIZES`' order. "Offered" as
    /// [`Status::matte_available`] means it: the matte may be an earlier
    /// frame's, within `garim_core::Matte::usable_for`'s rule, and under a
    /// whole-frame cover, a held or a stood frame no background is drawn
    /// from it. Frames without a matte are `effect_frames` less the sum of
    /// these.
    pub matte_frames: [u64; 2],
    /// Runs of `effect_frames` without a matte that follow one with a
    /// matte: each run counts once, at its first frame. Frames without a
    /// matte before the first matte of a capture generation, or after the
    /// effect is switched on, are not yet a matte lost and count nothing.
    pub matte_gaps: u64,
    /// Those of `effect_frames` with a matte, by how many frames older
    /// than the frame the matte is: cell `d` for `d` = 0 to 6, and cell 7
    /// for a matte of the frame before that only
    /// `garim_core::MATTE_FRAME_BEFORE`'s clause allows (captured
    /// `garim_core::MATTE_AGE_TIME` or more before the frame, or after it).
    /// The cells sum to the sum of `matte_frames`.
    pub matte_ages: [u64; 8],
    /// How long the matte thread's runs took, by the segmenter's kind (in
    /// `garim_render::MATTE_SIZES`' order) and by time: under 20, 33, 50, 66
    /// and 90 ms, and 90 ms or more. Every run that returned is counted,
    /// a failed one included; not a run that panicked, a build, or a run
    /// whose clock went back. Written once, as the output thread ends, in
    /// the update that sets `running` false; zero until then. A run that
    /// returns after that is not counted.
    pub matte_runs: [[u64; 6]; 2],
}

impl Timing {
    /// No count yet: what a loop starts with.
    pub const ZERO: Timing = Timing {
        gaps: [0; 3],
        late_ages: [0; 3],
        late_sends: 0,
        resent: 0,
        sent_late: 0,
        skipped_not_covering: 0,
        skipped_as_is: 0,
        effect_frames: 0,
        matte_frames: [0; 2],
        matte_gaps: 0,
        matte_ages: [0; 8],
        matte_runs: [[0; 6]; 2],
    };

    /// 0 for <= 500 ms, 1 for <= 1 s, 2 for longer or `None` (an age that
    /// cannot be computed counts as too old, as the output thread's age
    /// check does).
    pub(super) fn bucket(age: Option<Duration>) -> usize {
        match age {
            Some(age) if age <= Duration::from_millis(500) => 0,
            Some(age) if age <= Duration::from_secs(1) => 1,
            _ => 2,
        }
    }
}

impl Status {
    pub(super) const STARTING: Status = Status {
        published: None,
        fallback: None,
        published_stood: false,
        published_mask_blurred: false,
        published_unmasked: false,
        background: BackgroundState::Off,
        matte_available: false,
        background_waiting: false,
        capture: None,
        capture_standing: None,
        inference: InferenceState::Unavailable,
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
        composed: None,
        composed_frames: 0,
        transport_start: None,
        timing: Timing::ZERO,
    };

    /// Counts one pair planned with covering off that was not sent because
    /// covering was read on again (`Timing::skipped_not_covering`).
    pub(super) fn count_not_covering_skip(&mut self) {
        self.timing.skipped_not_covering += 1;
    }

    /// Counts one pair planned "show as is" that was not sent because
    /// another face-lost setting was read (`Timing::skipped_as_is`).
    pub(super) fn count_as_is_skip(&mut self) {
        self.timing.skipped_as_is += 1;
    }

    /// Counts one send's outcome in `refused_runs` and `refused_in_run`:
    /// `refused` is whether the driver refused it for want of room.
    pub(super) fn count_refusal(&mut self, refused: bool) {
        if !refused {
            self.refused_in_run = 0;
            return;
        }
        if self.refused_in_run == 0 {
            self.refused_runs += 1;
        }
        self.refused_in_run += 1;
    }
}

/// One `tracing` event per state that changed between `before` and `after`
/// (what was published, its fallback, whether it stood or the cover blurred
/// a `Mask` region of it, the inference
/// state, the standing capture error, the loop's end); state names and
/// counts only. Events
/// fire only when one of these states changes, so a state that flips on
/// every frame logs on every frame; a count alone never logs. None of OBS,
/// WebRTC, FFmpeg, GStreamer or Chromium writes a normal-level log line for
/// each late or dropped frame; they keep counts. Here the counts ride on
/// the state-change events, as GStreamer's quality-of-service messages
/// carry running totals, and on one summary when the loop stops, as OBS
/// prints its totals at stop.
///
/// The background's state and whether its matte is waiting each have a
/// line; `matte_available` is printed on the output line but is not one of
/// the states compared, so a matte that comes and goes under load does not
/// write a line per frame.
///
/// The cause of a bare neutral frame is printed on the output line but is
/// not one of the states compared: with a camera gone the cause alternates
/// on every frame (the capture's error, then the wait's limit) while the
/// output stays neutral. So the line names the cause of the first neutral
/// frame of a stretch, the stop line the counts by cause, and the status
/// each frame's.
///
/// Every count is cumulative since the loop started, so two lines can be
/// subtracted. Each line prints `after`, a copy taken under the status
/// lock, so counts grow in the order of the writes; lines of the two
/// threads may reach the log out of order, so compare counts by their
/// size, not by line order.
pub(super) fn log_change(before: &Status, after: &Status) {
    let output = |status: &Status| {
        (
            status.published,
            status.fallback,
            status.published_stood,
            status.published_mask_blurred,
            status.published_unmasked,
        )
    };
    if output(before) != output(after) {
        log_output_change(after);
    }
    if before.inference != after.inference {
        tracing::info!(
            inference = ?after.inference,
            late = after.late,
            dropped_pairs = after.dropped_pairs,
            capture_timeouts = after.capture_timeouts,
            "inference state changed"
        );
    }
    if before.capture_standing != after.capture_standing {
        tracing::info!(standing = ?after.capture_standing, "capture changed");
    }
    if before.background != after.background {
        tracing::info!(background = ?after.background, "background state changed");
    }
    if before.background_waiting != after.background_waiting {
        tracing::info!(
            waiting = after.background_waiting,
            "background matte waiting changed"
        );
    }
    // No field: the inference state's line of the same update names the
    // error (`Failed`).
    if before.detector_gone.is_none() && after.detector_gone.is_some() {
        tracing::warn!("the detector was given up");
    }
    if before.running && !after.running {
        log_stop(after);
    }
}

/// `capture` and `output` are written by other writes than `published`
/// (`capture` by the other thread), so they may be one update apart from
/// it; the counts are what to rely on for why a frame went neutral.
fn log_output_change(after: &Status) {
    tracing::info!(
        published = ?after.published,
        fallback = ?after.fallback,
        neutral_cause = ?after.neutral_cause,
        stood = after.published_stood,
        mask_blurred = after.published_mask_blurred,
        unmasked = after.published_unmasked,
        matte_available = after.matte_available,
        capture = ?after.capture,
        output = ?after.output,
        late = after.late,
        dropped_pairs = after.dropped_pairs,
        capture_timeouts = after.capture_timeouts,
        gaps = ?after.timing.gaps,
        late_ages = ?after.timing.late_ages,
        late_sends = after.timing.late_sends,
        resent = after.timing.resent,
        sent_late = after.timing.sent_late,
        "output changed"
    );
}

/// The loop's totals, once, when the output thread ends. The inference
/// thread's last hand-over can land after it; the later of the two lines
/// (this one and the inference state's change to `Stopped`) carries the
/// final counts.
fn log_stop(after: &Status) {
    tracing::info!(
        sent = after.sent,
        neutral_sent = after.neutral_sent,
        // In `NeutralCause::ALL`'s order.
        neutral_causes = ?after.neutral_causes.0,
        not_sent = after.not_sent,
        late = after.late,
        dropped_pairs = after.dropped_pairs,
        capture_timeouts = after.capture_timeouts,
        gaps = ?after.timing.gaps,
        late_ages = ?after.timing.late_ages,
        late_sends = after.timing.late_sends,
        resent = after.timing.resent,
        sent_late = after.timing.sent_late,
        skipped_as_is = after.timing.skipped_as_is,
        effect_frames = after.timing.effect_frames,
        // By the matte's size, in `garim_render::MATTE_SIZES`' order.
        matte_frames_0 = after.timing.matte_frames[0],
        matte_frames_1 = after.timing.matte_frames[1],
        matte_gaps = after.timing.matte_gaps,
        // By how many frames older the matte is; the last cell: the frame
        // before's clause alone.
        matte_ages = ?after.timing.matte_ages,
        // The run times by kind, in `garim_render::MATTE_SIZES`' order.
        matte_runs_0 = ?after.timing.matte_runs[0],
        matte_runs_1 = ?after.timing.matte_runs[1],
        "loop stopped"
    );
}

#[cfg(test)]
mod tests {
    use garim_core::{CaptureErrorKind, Fallback, PolicyOutput, Recovery, Stage, StageError};

    use std::time::Duration;

    use super::{
        BackgroundState, InferenceState, NeutralCause, NeutralCounts, Status, Timing, log_change,
    };

    const TIMEOUT: StageError = StageError::capture(CaptureErrorKind::Timeout);
    const NOT_FOUND: StageError = StageError::capture(CaptureErrorKind::NotFound);
    const SEND_FAILED: StageError = StageError {
        stage: Stage::Output,
        recovery: Recovery::Retry,
    };
    const COVER_FAILED: StageError = StageError {
        stage: Stage::Render,
        recovery: Recovery::Restart,
    };

    /// A loop that runs and has counted something of everything, so that
    /// a line printing a `before` value differs from one printing `after`.
    fn running() -> Status {
        Status {
            published: Some(PolicyOutput::Covered),
            inference: InferenceState::Running,
            capture: Some(NOT_FOUND),
            output: Some(COVER_FAILED),
            sent: 10,
            neutral_sent: 3,
            not_sent: 4,
            dropped_pairs: 2,
            late: 1,
            capture_timeouts: 4,
            composed: Some(PolicyOutput::Covered),
            composed_frames: 14,
            timing: Timing {
                gaps: [1, 0, 0],
                late_ages: [0, 1, 0],
                late_sends: 1,
                resent: 1,
                sent_late: 1,
                skipped_not_covering: 1,
                skipped_as_is: 1,
                effect_frames: 1,
                matte_frames: [1, 0],
                matte_gaps: 1,
                matte_ages: [1, 0, 0, 0, 0, 0, 0, 0],
                matte_runs: [[1, 0, 0, 0, 0, 0], [0; 6]],
            },
            ..Status::STARTING
        }
    }

    /// Timing that differs from `running()`'s in every count.
    const COUNTED: Timing = Timing {
        gaps: [2, 3, 4],
        late_ages: [5, 6, 7],
        late_sends: 8,
        resent: 9,
        sent_late: 10,
        skipped_not_covering: 11,
        skipped_as_is: 36,
        effect_frames: 12,
        matte_frames: [13, 14],
        matte_gaps: 15,
        matte_ages: [16, 17, 18, 19, 20, 21, 22, 23],
        matte_runs: [[24, 25, 26, 27, 28, 29], [30, 31, 32, 33, 34, 35]],
    };

    /// The lines `log_change` writes, each from its message on (the time,
    /// the level and the target cut off).
    fn logged(before: &Status, after: &Status) -> Vec<String> {
        let text = crate::test_log::captured(|| log_change(before, after));
        text.lines()
            .map(|line| {
                line.split_once("pipeline::status: ")
                    .map_or(line, |(_, rest)| rest)
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn an_output_change_carries_the_counts_and_both_errors() {
        let before = running();
        let after = Status {
            published: Some(PolicyOutput::Neutral),
            fallback: Some(Fallback::PlanTooOld),
            published_stood: true,
            published_mask_blurred: true,
            capture: Some(TIMEOUT),
            output: Some(SEND_FAILED),
            late: 5,
            dropped_pairs: 6,
            capture_timeouts: 7,
            timing: COUNTED,
            ..before
        };
        assert_eq!(
            logged(&before, &after),
            [
                "output changed published=Some(Neutral) fallback=Some(PlanTooOld) \
                 neutral_cause=None stood=true mask_blurred=true unmasked=false \
                 matte_available=false \
                 capture=Some(StageError { stage: Capture(Timeout), recovery: Retry }) \
                 output=Some(StageError { stage: Output, recovery: Retry }) \
                 late=5 dropped_pairs=6 capture_timeouts=7 \
                 gaps=[2, 3, 4] late_ages=[5, 6, 7] late_sends=8 resent=9 sent_late=10"
            ]
        );
    }

    /// The cover's report that it blurred a `Mask` region changes nothing
    /// else that is logged and still writes the output line, as a stand
    /// starting or ending does. A region the plan drew as a blur is not a
    /// field of the status, so it can make no line: two statuses equal in
    /// every logged field write none.
    #[test]
    fn log_change_writes_one_line_when_the_covers_blur_flag_changes_and_none_for_a_planned_blur() {
        let before = running();
        let line = |stood: bool, blurred: bool, capture_timeouts: u64| {
            format!(
                "output changed published=Some(Covered) fallback=None neutral_cause=None \
                 stood={stood} mask_blurred={blurred} unmasked=false matte_available=false \
                 capture=Some(StageError {{ stage: Capture(NotFound), recovery: WaitForDevice }}) \
                 output=Some(StageError {{ stage: Render, recovery: Restart }}) \
                 late=1 dropped_pairs=2 capture_timeouts={capture_timeouts} \
                 gaps=[1, 0, 0] late_ages=[0, 1, 0] late_sends=1 resent=1 sent_late=1"
            )
        };
        let blurred = Status {
            published_mask_blurred: true,
            capture_timeouts: 7,
            ..before
        };
        assert_eq!(logged(&before, &blurred), [line(false, true, 7)]);
        assert_eq!(logged(&blurred, &before), [line(false, false, 4)]);
        assert!(logged(&blurred, &blurred).is_empty());
        let stood = Status {
            published_stood: true,
            capture_timeouts: 7,
            ..before
        };
        assert_eq!(logged(&before, &stood), [line(true, false, 7)]);
        assert!(logged(&stood, &stood).is_empty());
    }

    /// The twin for a face shown without its mask: the flag alone writes
    /// the output line, once per change, with `unmasked` in it.
    #[test]
    fn log_change_writes_one_line_when_the_unmasked_flag_changes() {
        let before = running();
        let unmasked = Status {
            published_unmasked: true,
            ..before
        };
        let lines = logged(&before, &unmasked);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains(" mask_blurred=false unmasked=true "),
            "{lines:?}"
        );
        let lines = logged(&unmasked, &before);
        assert!(lines[0].contains(" unmasked=false "), "{lines:?}");
        assert!(logged(&unmasked, &unmasked).is_empty());
    }

    #[test]
    fn an_inference_change_carries_the_counts() {
        let before = running();
        let after = Status {
            inference: InferenceState::Unavailable,
            late: 5,
            dropped_pairs: 6,
            capture_timeouts: 7,
            ..before
        };
        assert_eq!(
            logged(&before, &after),
            [
                "inference state changed inference=Unavailable late=5 dropped_pairs=6 capture_timeouts=7"
            ]
        );
    }

    /// The background's state and its waiting fact each write one line of
    /// names and booleans; `matte_available` alone writes none, so a matte
    /// that comes and goes under load does not log a line per frame.
    #[test]
    fn a_background_change_is_one_event_and_the_matte_fact_alone_none() {
        let before = running();
        let after = Status {
            background: BackgroundState::NotAnswering,
            ..before
        };
        assert_eq!(
            logged(&before, &after),
            ["background state changed background=NotAnswering"]
        );
        let waiting = Status {
            background_waiting: true,
            ..before
        };
        assert_eq!(
            logged(&before, &waiting),
            ["background matte waiting changed waiting=true"]
        );
        let available = Status {
            matte_available: true,
            ..before
        };
        assert!(logged(&before, &available).is_empty());
    }

    #[test]
    fn a_standing_capture_error_is_one_event() {
        let before = running();
        let after = Status {
            capture_standing: Some(CaptureErrorKind::NotFound),
            capture_timeouts: 7,
            ..before
        };
        assert_eq!(
            logged(&before, &after),
            ["capture changed standing=Some(NotFound)"]
        );
        let cleared = Status {
            capture_standing: None,
            ..after
        };
        assert_eq!(logged(&after, &cleared), ["capture changed standing=None"]);
    }

    #[test]
    fn a_detector_given_up_is_one_event() {
        let before = running();
        let gone = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Retry,
        };
        let after = Status {
            detector_gone: Some(gone),
            ..before
        };
        let lines = logged(&before, &after);
        assert_eq!(lines, ["the detector was given up"]);
        assert!(logged(&after, &after).is_empty());
    }

    #[test]
    fn a_capture_error_that_comes_and_goes_logs_nothing() {
        let before = running();
        let timed_out = Status {
            capture: Some(TIMEOUT),
            capture_timeouts: 7,
            ..before
        };
        let cleared = Status {
            capture: None,
            capture_timeouts: 8,
            ..timed_out
        };
        assert!(logged(&before, &timed_out).is_empty());
        assert!(logged(&timed_out, &cleared).is_empty());
    }

    /// No count is compared, `capture_timeouts` among them: a count that
    /// changes alone never logs.
    #[test]
    fn a_count_alone_logs_nothing() {
        let before = running();
        let late = Status { late: 9, ..before };
        let dropped = Status {
            dropped_pairs: 9,
            ..before
        };
        let timed_out = Status {
            capture_timeouts: 9,
            ..before
        };
        let by_cause = Status {
            neutral_causes: counts(),
            neutral_at: 9,
            ..before
        };
        assert!(logged(&before, &late).is_empty());
        assert!(logged(&before, &dropped).is_empty());
        assert!(logged(&before, &timed_out).is_empty());
        assert!(logged(&before, &by_cause).is_empty());
    }

    /// Counts that differ by cause: cause k (in `ALL`'s order) counted
    /// k + 1 times.
    fn counts() -> NeutralCounts {
        let mut counts = NeutralCounts::ZERO;
        for (k, cause) in NeutralCause::ALL.into_iter().enumerate() {
            for _ in 0..=k {
                counts.count(cause);
            }
        }
        counts
    }

    /// `running()` after a bare neutral frame named `cause`, sent as the
    /// frame numbered `at`.
    fn neutral(cause: NeutralCause, at: u64) -> Status {
        Status {
            published: Some(PolicyOutput::Neutral),
            neutral_cause: Some(cause),
            neutral_at: at,
            ..running()
        }
    }

    #[test]
    fn neutral_cause_all_is_in_declaration_order_and_counts_by_it() {
        for (k, cause) in NeutralCause::ALL.into_iter().enumerate() {
            assert_eq!(cause.index(), k, "{cause:?}");
            assert_eq!(counts().of(cause), k as u64 + 1, "{cause:?}");
        }
        assert_eq!(counts().total(), 55);
        assert_eq!(NeutralCounts::ZERO.total(), 0);
    }

    /// The cause is printed on the line an output change writes for its
    /// own reasons.
    #[test]
    fn an_output_change_names_the_neutral_cause() {
        let before = running();
        let after = neutral(NeutralCause::NoPairInTime, 10);
        let lines = logged(&before, &after);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].starts_with(
                "output changed published=Some(Neutral) fallback=None \
                 neutral_cause=Some(NoPairInTime) stood=false "
            ),
            "{lines:?}"
        );
    }

    /// A camera gone alternates two causes on every frame; the cause is not
    /// part of what makes the output line, so that writes nothing.
    #[test]
    fn a_change_of_cause_alone_logs_nothing() {
        let before = neutral(NeutralCause::CaptureError, 10);
        let after = neutral(NeutralCause::NoPairInTime, 11);
        assert!(logged(&before, &after).is_empty());
        assert!(logged(&after, &before).is_empty());
    }

    #[test]
    fn a_run_of_neutral_frames_with_one_cause_logs_nothing() {
        let before = neutral(NeutralCause::CaptureTimeout, 10);
        let mut counted = before.neutral_causes;
        counted.count(NeutralCause::CaptureTimeout);
        let after = Status {
            neutral_at: 11,
            neutral_causes: counted,
            sent: 12,
            neutral_sent: 4,
            ..before
        };
        assert!(logged(&before, &after).is_empty());
    }

    #[test]
    fn the_stop_line_carries_the_counts_by_cause() {
        let before = running();
        let after = Status {
            running: false,
            neutral_causes: counts(),
            ..before
        };
        let lines = logged(&before, &after);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains(" neutral_causes=[1, 2, 3, 4, 5, 6, 7, 8, 9, 10] "),
            "{lines:?}"
        );
    }

    /// The timing counts change on frames; they ride on the existing lines.
    #[test]
    fn a_timing_count_alone_logs_nothing() {
        let before = running();
        let after = Status {
            timing: COUNTED,
            ..before
        };
        assert!(logged(&before, &after).is_empty());
    }

    #[test]
    fn a_duration_falls_in_its_bucket() {
        let half = Duration::from_millis(500);
        let second = Duration::from_secs(1);
        let nano = Duration::from_nanos(1);
        assert_eq!(Timing::bucket(Some(half)), 0);
        assert_eq!(Timing::bucket(Some(half + nano)), 1);
        assert_eq!(Timing::bucket(Some(second)), 1);
        assert_eq!(Timing::bucket(Some(second + nano)), 2);
        assert_eq!(Timing::bucket(None), 2);
    }

    /// What every frame changes logs nothing.
    #[test]
    fn frames_sent_or_not_alone_log_nothing() {
        let before = running();
        let after = Status {
            sent: 11,
            not_sent: 5,
            composed_frames: 16,
            ..before
        };
        assert!(logged(&before, &after).is_empty());
    }

    #[test]
    fn an_output_error_alone_logs_nothing() {
        let before = running();
        let after = Status {
            output: Some(SEND_FAILED),
            ..before
        };
        assert!(logged(&before, &after).is_empty());
    }

    #[test]
    fn the_stop_event_carries_the_totals() {
        let before = running();
        let after = Status {
            running: false,
            sent: 11,
            neutral_sent: 5,
            not_sent: 6,
            late: 7,
            dropped_pairs: 8,
            capture_timeouts: 9,
            timing: COUNTED,
            ..before
        };
        assert_eq!(
            logged(&before, &after),
            ["loop stopped sent=11 neutral_sent=5 \
                 neutral_causes=[0, 0, 0, 0, 0, 0, 0, 0, 0, 0] not_sent=6 late=7 dropped_pairs=8 capture_timeouts=9 \
                 gaps=[2, 3, 4] late_ages=[5, 6, 7] late_sends=8 resent=9 sent_late=10 \
                 skipped_as_is=36 \
                 effect_frames=12 matte_frames_0=13 matte_frames_1=14 matte_gaps=15 \
                 matte_ages=[16, 17, 18, 19, 20, 21, 22, 23] \
                 matte_runs_0=[24, 25, 26, 27, 28, 29] matte_runs_1=[30, 31, 32, 33, 34, 35]"]
        );
    }

    #[test]
    fn a_write_after_the_stop_logs_no_second_stop() {
        let before = Status {
            running: false,
            ..running()
        };
        let after = Status {
            inference: InferenceState::Stopped,
            late: 5,
            dropped_pairs: 6,
            capture_timeouts: 7,
            ..before
        };
        assert_eq!(
            logged(&before, &after),
            ["inference state changed inference=Stopped late=5 dropped_pairs=6 capture_timeouts=7"]
        );
    }
}
