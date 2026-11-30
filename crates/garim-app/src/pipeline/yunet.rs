// SPDX-License-Identifier: GPL-3.0-or-later
//! The real face detector behind the loop's [`Detect`] seam, and the
//! factory that loads ONNX Runtime and the YuNet model for it.
//!
//! Every load failure is `Fatal` for the pipeline that met it: the loop
//! keeps the neutral frame, reports the failure, and never builds again; a
//! new [`super::Pipeline::start`] tries afresh, since `onnx_runtime`
//! stores no failure. No project read retries a failed model load on a
//! timer: obs-backgroundremoval's rewrite (`FilterContext.cpp` L275) and
//! OBS `nv-filters` try again only when something changes, MediaPipe's
//! `CalculatorGraph::StartRun` leaves a retry to its caller
//! (`calculator_graph.h` L216-217); `docs/roadmap.md`, section 9, P2.2a.
//!
//! ONNX Runtime is initialised only through
//! [`garim_vision::runtime::onnx_runtime`] (ADR-0007). An error's text may
//! hold the installation's path, which under a home directory contains the
//! user's name; it is logged on this machine only and never leaves it.

use std::path::PathBuf;

use garim_core::{Frame, Recovery, Stage, StageError};
use garim_vision::runtime::{RuntimeError, onnx_runtime};
use garim_vision::{Detection, DetectionRule, DetectorLoadError, YunetDetector};

use super::Detect;

impl Detect for YunetDetector {
    fn detect(&mut self, frame: &Frame<'_>) -> Result<&[Detection], StageError> {
        // The inherent method, named by path so no reader takes it for
        // recursion into this trait method.
        YunetDetector::detect(self, frame)
    }
}

/// Where [`yunet_factory`] loads the runtime and the model from.
///
/// The model file is not checked against a digest here: that check goes
/// inside the factory, on every build, in the task that adds `sha2`
/// (ADR-0019), so a rebuild after a panic is checked as the first build is.
#[derive(Clone, Debug)]
pub struct DetectorSource {
    /// The ONNX Runtime library; must be absolute (ADR-0007), or every
    /// build fails.
    pub runtime_library: PathBuf,
    /// The YuNet 2023mar model file, passed to the loader as given.
    pub model: PathBuf,
    /// Which detections count as faces.
    pub rule: DetectionRule,
}

/// The detector factory [`super::Pipeline::start`] takes. Each call loads
/// the runtime (once per process; `onnx_runtime` keeps it) and builds a
/// detector over `source.model`.
///
/// # Errors
///
/// Every failure, of the runtime or of the model, is
/// `StageError { stage: Detect, recovery: Fatal }`, logged once per call
/// with the error's text.
pub fn yunet_factory(
    source: DetectorSource,
) -> impl FnMut() -> Result<YunetDetector, StageError> + Send + 'static {
    move || {
        let runtime = onnx_runtime(&source.runtime_library).map_err(|error| {
            tracing::error!(%error, "ONNX Runtime could not be loaded");
            load_failed(&error)
        })?;
        YunetDetector::new(runtime, &source.model, source.rule).map_err(|error| {
            tracing::error!(%error, "the face detector could not be built");
            detector_failed(&error)
        })
    }
}

const DETECT_FATAL: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Fatal,
};

/// Exhaustive, without a wildcard: a new variant must be given a recovery
/// on purpose.
fn load_failed(error: &RuntimeError) -> StageError {
    match error {
        RuntimeError::RelativePath(_)
        | RuntimeError::Missing(_)
        | RuntimeError::Load { .. }
        | RuntimeError::Environment(_)
        | RuntimeError::TelemetrySwitch { .. } => DETECT_FATAL,
    }
}

/// Exhaustive, without a wildcard: a new variant must be given a recovery
/// on purpose. `garim-vision` calls each of these permanent for the given
/// model file and rule.
fn detector_failed(error: &DetectorLoadError) -> StageError {
    match error {
        DetectorLoadError::InvalidRule
        | DetectorLoadError::ModelMissing(_)
        | DetectorLoadError::Session(_)
        | DetectorLoadError::UnexpectedModel { .. } => DETECT_FATAL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spelt out rather than `DETECT_FATAL`, so a change to that constant
    /// fails here.
    const EXPECTED: StageError = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Fatal,
    };

    #[test]
    fn every_runtime_failure_is_fatal_for_detection() {
        let errors = [
            RuntimeError::RelativePath(PathBuf::from("libonnxruntime.dylib")),
            RuntimeError::Missing(PathBuf::from("/nowhere/libonnxruntime.dylib")),
            RuntimeError::TelemetrySwitch {
                variable: "ORT_DISABLE_TELEMETRY",
            },
        ];
        for error in errors {
            assert_eq!(load_failed(&error), EXPECTED, "{error:?}");
        }
    }

    #[test]
    fn every_detector_failure_is_fatal_for_detection() {
        let errors = [
            DetectorLoadError::InvalidRule,
            DetectorLoadError::ModelMissing(PathBuf::from("/nowhere/model.onnx")),
            DetectorLoadError::UnexpectedModel {
                detail: String::from("no input"),
            },
        ];
        for error in errors {
            assert_eq!(detector_failed(&error), EXPECTED, "{error:?}");
        }
    }
}
