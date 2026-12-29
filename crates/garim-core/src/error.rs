// SPDX-License-Identifier: GPL-3.0-or-later
//! Pipeline stage errors: which stage failed and what the caller does next.
//! Every one of them sends the neutral frame for the frame it hit.

/// Why reading frames from the camera failed, in the W3C Media Capture
/// vocabulary that browsers report to every meeting app. Platform error codes
/// stay in the capture backend's `tracing` events; the app picks the
/// message to show by kind.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CaptureErrorKind {
    /// The system or the user refused camera access (`NotAllowedError`).
    Permission,
    /// No camera is listed (W3C `NotFoundError`: no device of the kind).
    /// Decided from the backend's device list by the code that starts a
    /// capture, never from a failed open. No backend returns it.
    NoCamera,
    /// The camera asked for is not listed at open, or it was unplugged
    /// while running (`ended`). (Chromium reads a device removed while
    /// opening as `NotReadableError`; Garim keeps one kind for both.)
    NotFound,
    /// Another program holds the camera,
    /// or the system could not start it (`NotReadableError`).
    Busy,
    /// The camera offers no format the backend can read, which can last a
    /// moment after a wake (`OverconstrainedError`).
    FormatNotOffered,
    /// No frame arrived in time; also what a camera that returns nothing
    /// reports (`mute`).
    Timeout,
    /// Any other failure (`AbortError`).
    Other,
    /// The capture process could not be started or asked to open the
    /// camera, or another of this capture's processes is still alive
    /// (ADR-0032). Treated everywhere as `Other` is, except in the window's
    /// list of what a camera itself reports (`window/pass.rs` in
    /// `garim-app`).
    ProcessNotStarted,
}

impl CaptureErrorKind {
    /// What the pipeline does next: retry a timeout, wait for the user or
    /// for a device, and reopen otherwise. Whatever the kind, no input frame
    /// exists, so the output is the neutral frame until the next frame is
    /// processed: a frame of a new generation, or after a timeout the same
    /// generation's next frame.
    pub const fn recovery(self) -> Recovery {
        match self {
            CaptureErrorKind::Permission => Recovery::WaitForUser,
            CaptureErrorKind::NoCamera | CaptureErrorKind::NotFound => Recovery::WaitForDevice,
            CaptureErrorKind::Busy
            | CaptureErrorKind::FormatNotOffered
            | CaptureErrorKind::Other
            | CaptureErrorKind::ProcessNotStarted => Recovery::Restart,
            CaptureErrorKind::Timeout => Recovery::Retry,
        }
    }
}

/// A stage of the frame pipeline.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    /// Reading frames from the camera, and why it failed.
    Capture(CaptureErrorKind),
    /// Face detection.
    Detect,
    /// Track association and prediction.
    Track,
    /// Person segmentation.
    Segment,
    /// Landmarks and pose.
    Pose,
    /// Drawing the cover.
    Render,
    /// Publishing to the virtual camera.
    Output,
}

/// What the pipeline does after a stage error.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Recovery {
    /// Try the next frame.
    Retry,
    /// Rebuild the stage (for capture: reopen the device, with backoff).
    Restart,
    /// Stay neutral until the user acts (for capture: grants access).
    WaitForUser,
    /// Stay neutral until a device appears. It promises no notification
    /// when one does: the caller looks again (for a virtual camera, its
    /// next start).
    WaitForDevice,
    /// Stay neutral and tell the user.
    Fatal,
}

/// A stage failed. Carries no frame data, so it can be logged freely.
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
#[error("{stage:?} stage failed ({recovery:?})")]
pub struct StageError {
    /// Which stage failed.
    pub stage: Stage,
    /// What to do next.
    pub recovery: Recovery,
}

impl StageError {
    /// A capture error of `kind`, with the recovery the kind calls for. The
    /// caller may build a `StageError` directly to escalate, for example a
    /// repeated `Timeout` to `Restart`.
    pub const fn capture(kind: CaptureErrorKind) -> StageError {
        StageError {
            stage: Stage::Capture(kind),
            recovery: kind.recovery(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_error_kinds_map_to_their_recovery() {
        use CaptureErrorKind::*;
        let table = [
            (Permission, Recovery::WaitForUser),
            (NoCamera, Recovery::WaitForDevice),
            (NotFound, Recovery::WaitForDevice),
            (Busy, Recovery::Restart),
            (FormatNotOffered, Recovery::Restart),
            (Timeout, Recovery::Retry),
            (Other, Recovery::Restart),
            (ProcessNotStarted, Recovery::Restart),
        ];
        for (kind, recovery) in table {
            // Exhaustive, so a new kind does not compile until it is listed
            // in the table above.
            match kind {
                Permission | NoCamera | NotFound | Busy | FormatNotOffered | Timeout | Other
                | ProcessNotStarted => {}
            }
            assert_eq!(kind.recovery(), recovery, "{kind:?}");
            let error = StageError::capture(kind);
            assert_eq!(
                (error.stage, error.recovery),
                (Stage::Capture(kind), recovery)
            );
        }
    }
}
