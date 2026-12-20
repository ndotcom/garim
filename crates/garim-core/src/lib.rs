// SPDX-License-Identifier: GPL-3.0-or-later
//! Frame pipeline, the cover-policy state machine and the shared frame types.
//!
//! Invariants: depends on no platform or ML crate; time is passed in as a
//! parameter and never read here, so the policy is testable without sleeping;
//! an error on the hot path becomes the neutral frame, never the raw frame (ADR-0004).

// Nothing here needs `unsafe` (`rust.md` allows it only in FFI and driver
// glue), and forbidding it keeps a transmute from forging an `OutputFrame`.
#![forbid(unsafe_code)]

mod cover;
mod error;
mod frame;
mod geometry;
mod lin_table;
mod matte;
mod one_euro;
mod output;
mod policy;
mod pose;
mod signal;
mod track;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub use cover::{CoverMargin, CoverPlan, CoverRegion, CoverStyle, RegionDraw, Slot, StandRequest};
pub use error::{CaptureErrorKind, Recovery, Stage, StageError};
pub use frame::{
    CaptureGeneration, CaptureTime, CapturedFrame, Frame, FrameBuffer, FrameError, FrameMut,
    FrameSize, FrameStamp, PixelFormat,
};
pub use geometry::{PixelPoint, PixelRect};
pub use lin_table::SRGB_TO_LINEAR;
pub use matte::{MATTE_AGE_CAP_FRAMES, MATTE_AGE_TIME, MATTE_FRAME_BEFORE, Matte};
pub use one_euro::OneEuro;
pub use output::{
    Cover, CoverInput, Fallback, OutputFrame, OutputLoan, Published, SlotId, WrongSlot, compose,
    compose_with_matte,
};
pub use policy::{
    CoverPolicy, LandmarkTarget, LightSample, MASK_LIGHT_X_MAX, MaskReadiness, Observed,
    PolicyInput,
};
pub use pose::{
    CAMERA_NEAR_CM, CAMERA_TAN_HALF_FOV, FacePose, MESH_POINTS, MeshPoint, Projected, project,
};
pub use signal::{
    Covering, FREEZE_BOUND, FaceLostSetting, PersonSignal, PolicyConfig, PolicyOutput,
};
pub use track::{FaceLandmarks, FaceTrack, LandmarkPoint, Observation, TrackId};

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use tracing as _;
