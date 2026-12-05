// SPDX-License-Identifier: GPL-3.0-or-later
//! The factory that builds the face landmarker (ADR-0024) from the
//! process's ONNX Runtime and the face-landmark model, checked against its
//! digest before any byte reaches the loader (ADR-0019, amendment of
//! 2026-12-05).
//!
//! Every failure is `StageError { stage: Pose, recovery: Fatal }`: the
//! runtime, the file and the model are each permanent for what was given,
//! as for the detector (`yunet.rs`, whose module comment cites the
//! projects that do not retry a failed load). A failure logs a kind chosen
//! here, never a path or an error's text.

use std::path::PathBuf;

use garim_core::{Recovery, Stage, StageError};
use garim_vision::{Landmarker, LandmarkerLoadError};

use super::yunet::{loaded_runtime, verified_model};

/// Where [`landmark_factory`] loads the runtime and the model from, and the
/// digest the model must have.
#[derive(Clone, Debug)]
pub struct LandmarkSource {
    /// The ONNX Runtime library; must be absolute (ADR-0007), or every
    /// build fails.
    pub runtime_library: PathBuf,
    /// The face-landmark model file. Read whole on every build; only its
    /// bytes, once they match `model_sha256`, reach the loader.
    pub model: PathBuf,
    /// The SHA-256 the model file must have
    /// ([`crate::install::LANDMARKS_SHA256`] for the bundled one), checked
    /// on every build.
    pub model_sha256: [u8; 32],
}

/// The landmarker factory. Each call loads the runtime (once per process;
/// `onnx_runtime` keeps it), reads and hashes `source.model`, and builds a
/// landmarker from the bytes it hashed.
///
/// # Errors
///
/// Every failure, of the runtime, of the model file (unreadable, or a
/// digest other than `source.model_sha256`) or of the model, is
/// `StageError { stage: Pose, recovery: Fatal }`, logged once per call by
/// kind, without a path.
pub fn landmark_factory(
    source: LandmarkSource,
) -> impl FnMut() -> Result<Landmarker, StageError> + Send + 'static {
    move || {
        let runtime = loaded_runtime(&source.runtime_library, POSE_FATAL)?;
        let model = verified_model(&source.model, &source.model_sha256, "landmarks", POSE_FATAL)?;
        Landmarker::new(runtime, &model).map_err(|error| {
            let (kind, failed) = landmarker_failed(&error);
            tracing::error!(kind, "the face landmarker could not be built");
            failed
        })
    }
}

const POSE_FATAL: StageError = StageError {
    stage: Stage::Pose,
    recovery: Recovery::Fatal,
};

/// The kind a failed build logs and the error it becomes. Exhaustive,
/// without a wildcard: a new variant must be given a kind and a recovery
/// on purpose. `Session` wraps `ort`'s text, so only the kind is logged;
/// `garim-vision` calls each variant permanent for the given bytes.
fn landmarker_failed(error: &LandmarkerLoadError) -> (&'static str, StageError) {
    match error {
        LandmarkerLoadError::Session(_) => ("session", POSE_FATAL),
        LandmarkerLoadError::UnexpectedModel => ("unexpected-model", POSE_FATAL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Session` holds an `ort` error, which this crate cannot build (it
    /// does not depend on `ort`); its arm is a string constant in the same
    /// exhaustive match. Spelt out rather than `POSE_FATAL`, so a change to
    /// that constant fails here.
    #[test]
    fn a_model_of_another_shape_logs_its_kind_and_is_fatal_for_pose() {
        let expected = StageError {
            stage: Stage::Pose,
            recovery: Recovery::Fatal,
        };
        let (kind, failed) = landmarker_failed(&LandmarkerLoadError::UnexpectedModel);
        assert_eq!((kind, failed), ("unexpected-model", expected));
        assert!(!kind.contains(['/', '\\']), "{kind}");
    }
}
