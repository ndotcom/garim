// SPDX-License-Identifier: GPL-3.0-or-later
//! What the loop reports to the app: what was last sent and why, and how
//! each stage is doing. Holds no pixel, rect, landmark or device id.

use garim_core::{CaptureErrorKind, Fallback, PolicyOutput, StageError};

/// How the inference side is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InferenceState {
    /// Detections are arriving.
    Running,
    /// No plan has arrived yet, a panic is being recovered from, or the
    /// output waited longer than [`super::Limits::output_limit`] for one.
    Unavailable,
    /// The detector failed (to build, or with `Fatal`); frames are neutral.
    Failed(StageError),
    /// The inference thread has ended: the loop was stopped, or gave up
    /// because the virtual camera could not be made.
    Stopped,
}

/// A copy of the loop's state, read with [`super::Pipeline::status`].
///
/// The fields are written by two threads (`capture` and `inference` by the
/// inference thread, the rest by the output thread), and a copy may be one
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
    /// Frames the driver took.
    pub sent: u64,
    /// Of those, neutral frames.
    pub neutral_sent: u64,
    /// Frames composed but not taken (`Dropped`, `NotFeeding`,
    /// `NothingToSend`).
    pub not_sent: u64,
    /// Frame-and-plan pairs replaced in the mailbox before the output took
    /// them.
    pub dropped_pairs: u64,
    /// Pairs sent as the neutral frame because they were older than
    /// `Limits::output_limit` when taken, or turned so while drawn (a
    /// sleep, a stall). The second kind also shows as `fallback`
    /// `CoverFailed` with stage `Output`; this count is what tells such a
    /// timing drop from a cover failure.
    pub late: u64,
    /// The policy of the last frame the output thread composed, whether or
    /// not the driver then took it: what the preview shows, so a window
    /// showing the preview shows this state. `None` before the first; a
    /// frame that fell back reads as `Neutral`.
    pub composed: Option<PolicyOutput>,
    /// Frames the output thread handed to the transport, whatever the
    /// outcome (sent, not taken, or a send error); a frame whose cover
    /// panicked is not counted. Written by that thread only, so a count
    /// that stands still means the output thread gets no frame out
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
}

impl Status {
    pub(super) const STARTING: Status = Status {
        published: None,
        fallback: None,
        capture: None,
        capture_standing: None,
        inference: InferenceState::Unavailable,
        output: None,
        running: true,
        sent: 0,
        neutral_sent: 0,
        not_sent: 0,
        dropped_pairs: 0,
        late: 0,
        composed: None,
        composed_frames: 0,
        transport_start: None,
    };
}

/// One `tracing` event when what was published, its fallback or the
/// inference state changes; state names only.
pub(super) fn log_change(before: &Status, after: &Status) {
    if (before.published, before.fallback) != (after.published, after.fallback) {
        tracing::info!(published = ?after.published, fallback = ?after.fallback, "output changed");
    }
    if before.inference != after.inference {
        tracing::info!(inference = ?after.inference, "inference state changed");
    }
}
