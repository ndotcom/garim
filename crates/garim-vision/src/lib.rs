// SPDX-License-Identifier: GPL-3.0-or-later
//! Face detection, landmarks, tracking and segmentation.
//!
//! [`YunetDetector`] finds faces in a frame and [`FaceTracker`] links them
//! across frames into the tracks the cover policy takes. [`Landmarker`]
//! gives one face's 478 surface points and the model's presence logit from
//! a crop of the frame. [`Segmenter`] gives the background effect's person
//! probabilities for a frame scaled to its input (ADR-0028).
//!
//! Invariants:
//! - Detects where a face is, never who it is: a detection is a box, a score
//!   and five landmarks for one frame; nothing is compared, stored or sent,
//!   and no embedding or template is computed.
//! - ONNX Runtime, the only inference runtime, is initialised in one
//!   function ([`runtime::onnx_runtime`]) with telemetry off (ADR-0007).
//! - A failure is an error, never a shorter list of faces, so the caller
//!   sends the neutral frame rather than an uncovered face.

mod decode;
mod gate;
#[cfg(feature = "test-hooks")]
pub mod hooks;
mod landmarks;
mod light;
mod multiclass;
mod pose;
pub mod runtime;
mod segment;
mod track;
mod yunet;

pub use decode::{Detection, DetectionRule};
pub use gate::{Readiness, five_point_error, mask_ready, yaw_against_ray};
pub use landmarks::follow::{CropSource, Followed, LandmarkFollower, MAX_FOLLOWED};
pub use landmarks::{LandmarkCrop, Landmarker, LandmarkerLoadError};
pub use light::skin_slope;
pub use multiclass::MulticlassSegmenter;
pub use pose::{PoseError, eye_distance_px, face_pose};
pub use runtime::Provider;
pub use segment::{
    SEGMENT_HEIGHT, SEGMENT_INPUT_LEN, SEGMENT_LEN, SEGMENT_MAX_INPUT_LEN, SEGMENT_MAX_LEN,
    SEGMENT_WIDTH, Segmenter, SegmenterKind, SegmenterLoadError, segmenter_input,
    segmenter_input_for,
};
pub use track::{FaceTracker, LOST_TRACK_BUFFER};
pub use yunet::{DetectorLoadError, YunetDetector};
