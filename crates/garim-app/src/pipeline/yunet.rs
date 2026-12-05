// SPDX-License-Identifier: GPL-3.0-or-later
//! The real face detector behind the loop's [`Detect`] seam, and the
//! factory that loads ONNX Runtime and the YuNet model for it. Its runtime
//! load and its hash check are shared with the landmark factory
//! (`landmarks.rs`), which passes its own stage and model name.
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
//! [`garim_vision::runtime::onnx_runtime`] (ADR-0007). A failure logs a
//! kind chosen here, never an error's text: that text may hold the
//! installation's path, which under a home directory contains the user's
//! name, or another library's words.

use std::path::{Path, PathBuf};

use garim_core::{Frame, Recovery, Stage, StageError};
use garim_vision::runtime::{OnnxRuntime, RuntimeError, onnx_runtime};
use garim_vision::{Detection, DetectionRule, DetectorLoadError, YunetDetector};
use sha2::{Digest, Sha256};

use super::Detect;

impl Detect for YunetDetector {
    fn detect(&mut self, frame: &Frame<'_>) -> Result<&[Detection], StageError> {
        // The inherent method, named by path so no reader takes it for
        // recursion into this trait method.
        YunetDetector::detect(self, frame)
    }
}

/// Where [`yunet_factory`] loads the runtime and the model from, and the
/// digest the model must have.
#[derive(Clone, Debug)]
pub struct DetectorSource {
    /// The ONNX Runtime library; must be absolute (ADR-0007), or every
    /// build fails.
    pub runtime_library: PathBuf,
    /// The YuNet 2023mar model file. Read whole on every build; only its
    /// bytes, once they match `model_sha256`, reach the loader.
    pub model: PathBuf,
    /// The SHA-256 the model file must have
    /// ([`crate::install::YUNET_SHA256`] for the bundled one), checked on
    /// every build, so a rebuild after a panic is checked as the first is
    /// (ADR-0019).
    pub model_sha256: [u8; 32],
    /// Which detections count as faces.
    pub rule: DetectionRule,
}

/// The detector factory [`super::Pipeline::start`] takes. Each call loads
/// the runtime (once per process; `onnx_runtime` keeps it), reads and
/// hashes `source.model`, and builds a detector from the bytes it hashed.
///
/// # Errors
///
/// Every failure, of the runtime, of the model file (unreadable, or a
/// digest other than `source.model_sha256`) or of the model, is
/// `StageError { stage: Detect, recovery: Fatal }`, logged once per call.
pub fn yunet_factory(
    source: DetectorSource,
) -> impl FnMut() -> Result<YunetDetector, StageError> + Send + 'static {
    move || {
        let runtime = loaded_runtime(&source.runtime_library, DETECT_FATAL)?;
        let model = verified_model(
            &source.model,
            &source.model_sha256,
            "detector",
            DETECT_FATAL,
        )?;
        YunetDetector::new(runtime, &model, source.rule).map_err(|error| {
            let kind = detector_failure_kind(&error);
            tracing::error!(kind, "the face detector could not be built");
            detector_failed(&error)
        })
    }
}

/// The process's ONNX Runtime from `library` (loaded once per process;
/// `onnx_runtime` keeps it). Shared by the detector's and the landmarker's
/// factories, so both load the one runtime the same way.
///
/// # Errors
///
/// `fatal`, the caller's stage, for every [`RuntimeError`], after logging
/// its kind (and the switch's name for `TelemetrySwitch`), never its text.
pub(super) fn loaded_runtime(
    library: &Path,
    fatal: StageError,
) -> Result<&'static OnnxRuntime, StageError> {
    onnx_runtime(library).map_err(|error| {
        let variable = match &error {
            RuntimeError::TelemetrySwitch { variable } => Some(*variable),
            _ => None,
        };
        let kind = runtime_failure_kind(&error);
        tracing::error!(kind, variable, "ONNX Runtime could not be loaded");
        load_failed(&error, fatal)
    })
}

/// The bytes of the file at `path`, only when their SHA-256 is `expected`.
/// Returning the bytes rather than a verdict means a model can be built
/// only from what was checked: there is no window between the check and
/// the load in which the file could be replaced. The file is read at build
/// time, not per frame (the larger, the landmark model, is about 4.9 MB).
///
/// `model` names which model failed in the log line ("detector" or
/// "landmarks"). Neither digest is logged on a mismatch (neither helps
/// anyone); an unreadable file logs its `io::ErrorKind`, never the path.
///
/// # Errors
///
/// `fatal`, the caller's stage, when the file cannot be read or its digest
/// is not `expected`.
pub(super) fn verified_model(
    path: &Path,
    expected: &[u8; 32],
    model: &'static str,
    fatal: StageError,
) -> Result<Vec<u8>, StageError> {
    // No size cap: the installed path is fixed inside Garim's own
    // installation (ADR-0019), and a development path is the developer's.
    let bytes = std::fs::read(path).map_err(|error| {
        tracing::error!(kind = ?error.kind(), model, "the model file could not be read");
        fatal
    })?;
    if Sha256::digest(&bytes)[..] != expected[..] {
        tracing::error!(
            model,
            "the model file is not the bundled model: its SHA-256 differs"
        );
        return Err(fatal);
    }
    Ok(bytes)
}

const DETECT_FATAL: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Fatal,
};

/// Exhaustive, without a wildcard: a new variant must be given a recovery
/// on purpose. Every one is `fatal`, the caller's stage.
fn load_failed(error: &RuntimeError, fatal: StageError) -> StageError {
    match error {
        RuntimeError::RelativePath(_)
        | RuntimeError::Missing(_)
        | RuntimeError::Load { .. }
        | RuntimeError::Environment(_)
        | RuntimeError::TelemetrySwitch { .. } => fatal,
    }
}

/// The kind a failed load logs, chosen here: `RuntimeError`'s text holds
/// the library's path (under a home directory, the user's name) and `ort`'s
/// own errors. The path needs no printing: ADR-0019 fixes it. Exhaustive,
/// without a wildcard, as [`load_failed`].
fn runtime_failure_kind(error: &RuntimeError) -> &'static str {
    match error {
        RuntimeError::RelativePath(_) => "relative-path",
        RuntimeError::Missing(_) => "missing",
        RuntimeError::Load { .. } => "load",
        RuntimeError::Environment(_) => "environment",
        RuntimeError::TelemetrySwitch { .. } => "telemetry-switch",
    }
}

/// Exhaustive, without a wildcard: a new variant must be given a recovery
/// on purpose. `garim-vision` calls each of these permanent for the given
/// model file and rule.
fn detector_failed(error: &DetectorLoadError) -> StageError {
    match error {
        DetectorLoadError::InvalidRule
        | DetectorLoadError::Session(_)
        | DetectorLoadError::UnexpectedModel { .. } => DETECT_FATAL,
    }
}

/// The kind a failed build logs, chosen here: `Session` wraps `ort`'s
/// text. Exhaustive, without a wildcard, as [`detector_failed`].
fn detector_failure_kind(error: &DetectorLoadError) -> &'static str {
    match error {
        DetectorLoadError::InvalidRule => "invalid-rule",
        DetectorLoadError::Session(_) => "session",
        DetectorLoadError::UnexpectedModel { .. } => "unexpected-model",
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
            assert_eq!(load_failed(&error, DETECT_FATAL), EXPECTED, "{error:?}");
        }
    }

    #[test]
    fn every_detector_failure_is_fatal_for_detection() {
        let errors = [
            DetectorLoadError::InvalidRule,
            DetectorLoadError::UnexpectedModel {
                detail: String::from("no input"),
            },
        ];
        for error in errors {
            assert_eq!(detector_failed(&error), EXPECTED, "{error:?}");
        }
    }

    /// `Load`, `Environment` and `Session` hold `ort`'s errors, which this
    /// crate cannot build (it does not depend on `ort`); their arms are
    /// string constants in the same exhaustive match.
    #[test]
    fn each_failure_logs_its_own_kind_and_no_path() {
        let runtime = [
            (
                RuntimeError::RelativePath(PathBuf::from("libonnxruntime.dylib")),
                "relative-path",
            ),
            (
                RuntimeError::Missing(PathBuf::from("/Users/someone/libonnxruntime.dylib")),
                "missing",
            ),
            (
                RuntimeError::TelemetrySwitch {
                    variable: "ORT_DISABLE_TELEMETRY",
                },
                "telemetry-switch",
            ),
        ];
        let detector = [
            (DetectorLoadError::InvalidRule, "invalid-rule"),
            (
                DetectorLoadError::UnexpectedModel {
                    detail: String::from("/Users/someone/model.onnx"),
                },
                "unexpected-model",
            ),
        ];
        let kinds = runtime
            .iter()
            .map(|(error, kind)| (runtime_failure_kind(error), *kind))
            .chain(
                detector
                    .iter()
                    .map(|(error, kind)| (detector_failure_kind(error), *kind)),
            );
        for (logged, expected) in kinds {
            assert_eq!(logged, expected);
            assert!(!logged.contains(['/', '\\']), "{logged}");
        }
    }

    fn bundled_model() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../models/yunet")
            .join(crate::install::YUNET_FILE)
    }

    #[test]
    fn the_bundled_model_is_returned_whole_when_its_digest_matches() {
        let bytes = verified(&bundled_model(), &crate::install::YUNET_SHA256);
        assert_eq!(bytes, Ok(std::fs::read(bundled_model()).unwrap()));
    }

    /// `verified_model` as the detector's factory calls it.
    fn verified(path: &Path, expected: &[u8; 32]) -> Result<Vec<u8>, StageError> {
        verified_model(path, expected, "detector", DETECT_FATAL)
    }

    #[test]
    fn a_wrong_digest_returns_an_error_and_no_bytes() {
        let mut wrong = crate::install::YUNET_SHA256;
        wrong[31] ^= 1;
        assert_eq!(verified(&bundled_model(), &wrong), Err(EXPECTED));
    }

    #[test]
    fn a_missing_model_is_refused_by_the_hash_step() {
        let missing = bundled_model().with_file_name("no_such_model.onnx");
        let result = verified(&missing, &crate::install::YUNET_SHA256);
        assert_eq!(result, Err(EXPECTED));
    }
}
