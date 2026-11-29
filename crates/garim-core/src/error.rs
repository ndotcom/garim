// SPDX-License-Identifier: GPL-3.0-or-later
//! Pipeline stage errors: which stage failed and what the caller does next.
//! Every one of them sends the neutral frame for the frame it hit.

/// A stage of the frame pipeline.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    /// Reading frames from the camera.
    Capture,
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
    /// Rebuild the stage.
    Restart,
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
