// SPDX-License-Identifier: GPL-3.0-or-later
//! What the loop reports to the app: what was last sent and why, and how
//! each stage is doing. Holds no pixel, rect, landmark or device id.

use std::time::Duration;

use garim_core::{CaptureErrorKind, Fallback, PolicyOutput, StageError};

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

/// A copy of the loop's state, read with [`super::Pipeline::status`].
///
/// The fields are written by two threads (`capture`, `capture_standing`,
/// `inference`, `dropped_pairs` and `capture_timeouts` by the inference
/// thread, the rest by the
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
    /// Frames composed but not taken (`Dropped`, `NotFeeding`,
    /// `NothingToSend`); a frame sent again that was not taken is not
    /// counted.
    pub not_sent: u64,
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

/// Counts for the log of how late the loop runs; kept by the output thread.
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
}

impl Timing {
    /// No count yet: what a loop starts with.
    pub const ZERO: Timing = Timing {
        gaps: [0; 3],
        late_ages: [0; 3],
        late_sends: 0,
        resent: 0,
        sent_late: 0,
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
        capture: None,
        capture_standing: None,
        inference: InferenceState::Unavailable,
        output: None,
        running: true,
        sent: 0,
        neutral_sent: 0,
        not_sent: 0,
        dropped_pairs: 0,
        capture_timeouts: 0,
        late: 0,
        composed: None,
        composed_frames: 0,
        transport_start: None,
        timing: Timing::ZERO,
    };
}

/// One `tracing` event per state that changed between `before` and `after`
/// (what was published, its fallback or whether it stood, the inference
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
/// Every count is cumulative since the loop started, so two lines can be
/// subtracted. Each line prints `after`, a copy taken under the status
/// lock, so counts grow in the order of the writes; lines of the two
/// threads may reach the log out of order, so compare counts by their
/// size, not by line order.
pub(super) fn log_change(before: &Status, after: &Status) {
    let output = |status: &Status| (status.published, status.fallback, status.published_stood);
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
        stood = after.published_stood,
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
        not_sent = after.not_sent,
        late = after.late,
        dropped_pairs = after.dropped_pairs,
        capture_timeouts = after.capture_timeouts,
        gaps = ?after.timing.gaps,
        late_ages = ?after.timing.late_ages,
        late_sends = after.timing.late_sends,
        resent = after.timing.resent,
        sent_late = after.timing.sent_late,
        "loop stopped"
    );
}

#[cfg(test)]
mod tests {
    use garim_core::{CaptureErrorKind, Fallback, PolicyOutput, Recovery, Stage, StageError};

    use std::time::Duration;

    use super::{InferenceState, Status, Timing, log_change};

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
                "output changed published=Some(Neutral) fallback=Some(PlanTooOld) stood=true \
                 capture=Some(StageError { stage: Capture(Timeout), recovery: Retry }) \
                 output=Some(StageError { stage: Output, recovery: Retry }) \
                 late=5 dropped_pairs=6 capture_timeouts=7 \
                 gaps=[2, 3, 4] late_ages=[5, 6, 7] late_sends=8 resent=9 sent_late=10"
            ]
        );
    }

    /// A stand starting or ending changes nothing else that is logged and
    /// still writes the output line. Whether a region was blurred is not a
    /// field of the status, so it can make no line: two statuses equal in
    /// every logged field write none.
    #[test]
    fn log_change_writes_one_line_for_published_stood_alone_and_none_for_blurred() {
        let before = running();
        let stood = Status {
            published_stood: true,
            capture_timeouts: 7,
            ..before
        };
        let line = |stood: bool, capture_timeouts: u64| {
            format!(
                "output changed published=Some(Covered) fallback=None stood={stood} \
                 capture=Some(StageError {{ stage: Capture(NotFound), recovery: WaitForDevice }}) \
                 output=Some(StageError {{ stage: Render, recovery: Restart }}) \
                 late=1 dropped_pairs=2 capture_timeouts={capture_timeouts} \
                 gaps=[1, 0, 0] late_ages=[0, 1, 0] late_sends=1 resent=1 sent_late=1"
            )
        };
        assert_eq!(logged(&before, &stood), [line(true, 7)]);
        assert_eq!(logged(&stood, &before), [line(false, 4)]);
        assert!(logged(&stood, &stood).is_empty());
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
        assert!(logged(&before, &late).is_empty());
        assert!(logged(&before, &dropped).is_empty());
        assert!(logged(&before, &timed_out).is_empty());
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
            [
                "loop stopped sent=11 neutral_sent=5 not_sent=6 late=7 dropped_pairs=8 capture_timeouts=9 \
                 gaps=[2, 3, 4] late_ages=[5, 6, 7] late_sends=8 resent=9 sent_late=10"
            ]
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
