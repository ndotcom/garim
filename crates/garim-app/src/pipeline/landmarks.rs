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
use std::time::{Duration, Instant};

use garim_core::{Frame, MESH_POINTS, MeshPoint, Recovery, Stage, StageError};
use garim_vision::{LandmarkCrop, Landmarker, LandmarkerLoadError};

use super::Landmarks;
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
        let origin = Instant::now();
        timed(
            || origin.elapsed(),
            || {
                let runtime = loaded_runtime(&source.runtime_library, POSE_FATAL)?;
                let model =
                    verified_model(&source.model, &source.model_sha256, "landmarks", POSE_FATAL)?;
                Landmarker::new(runtime, &model).map_err(|error| {
                    let (kind, failed) = landmarker_failed(&error);
                    tracing::error!(kind, "the face landmarker could not be built");
                    failed
                })
            },
        )
    }
}

/// Runs `build` and, when it succeeds, logs how many milliseconds it took
/// (the runtime's load, the model's read and hash, and the build), read
/// from `clock` (a monotonic time) before and after it. The factory hands
/// it the real clock: it is not policy code, the build's own length is
/// what is measured, and nothing decides by it.
fn timed<T>(
    mut clock: impl FnMut() -> Duration,
    build: impl FnOnce() -> Result<T, StageError>,
) -> Result<T, StageError> {
    let started = clock();
    let built = build()?;
    let took = clock().saturating_sub(started);
    let build_ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
    tracing::info!(build_ms, "the face landmarker was built");
    Ok(built)
}

/// [`landmark_factory`] for a source that may be absent (a development
/// start without `--landmark-model`).
///
/// # Errors
///
/// With `Some`, as [`landmark_factory`]. With `None`, every call fails
/// with `StageError { stage: Pose, recovery: Fatal }` and logs "no face
/// landmark model was given".
pub fn landmark_factory_or_none(
    source: Option<LandmarkSource>,
) -> impl FnMut() -> Result<Landmarker, StageError> + Send + 'static {
    let mut make = source.map(landmark_factory);
    move || match make.as_mut() {
        Some(make) => make(),
        None => {
            tracing::error!("no face landmark model was given");
            Err(POSE_FATAL)
        }
    }
}

impl Landmarks for Landmarker {
    fn landmarks(
        &mut self,
        frame: &Frame<'_>,
        crop: LandmarkCrop,
        out: &mut [MeshPoint; MESH_POINTS],
    ) -> Result<f32, StageError> {
        // The inherent methods, named by path so no reader takes them for
        // recursion into these trait methods.
        Landmarker::landmarks(self, frame, crop, out)
    }

    fn frame_done(&mut self) {
        Landmarker::frame_done(self);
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

    /// A build that succeeds logs one INFO line with its milliseconds; one
    /// that fails logs no such line and returns its error. The real
    /// factory needs the runtime, which unit tests do not load, so the
    /// wrapper it builds through is driven with stand-ins.
    #[test]
    fn a_successful_build_logs_its_time_once_and_a_failed_one_does_not() {
        // A stepped clock: the stand-in build moves it on by 250 ms, so the
        // line says 250 only if the clock is read before and after it.
        let now = std::cell::Cell::new(Duration::from_secs(10));
        let clock = || now.get();
        let build = || {
            now.set(now.get() + Duration::from_millis(250));
            Ok::<u8, _>(7)
        };
        let mut result = None;
        let text = crate::test_log::captured(|| result = Some(timed(clock, build)));
        assert_eq!(result, Some(Ok(7)));
        let built: Vec<&str> = text.lines().filter(|l| l.contains("was built")).collect();
        assert_eq!(built.len(), 1, "{text}");
        assert!(built[0].contains("INFO"), "{text}");
        assert!(built[0].trim_end().ends_with(" build_ms=250"), "{text}");
        let failing = || Err(POSE_FATAL);
        let text = crate::test_log::captured(|| result = Some(timed(clock, failing)));
        assert_eq!(result, Some(Err(POSE_FATAL)));
        assert!(!text.contains("was built"), "{text}");
    }

    /// The product's factory builds through [`timed`]: inside
    /// `landmark_factory`'s body a line starts with `timed(`, before the
    /// lines that load the runtime, read the model and build. Read by lines
    /// from text with either line ending, so a CRLF checkout reads alike.
    #[test]
    fn the_landmark_factory_builds_through_timed() {
        let source = include_str!("landmarks.rs").replace("\r\n", "\n");
        for ending in ["\n", "\r\n"] {
            let text = source.replace('\n', ending);
            let lines: Vec<&str> = text
                .lines()
                .map(|line| line.trim_end_matches('\r'))
                .collect();
            let start = lines
                .iter()
                .position(|line| line.starts_with("pub fn landmark_factory("))
                .expect("the factory");
            let length = lines[start..]
                .iter()
                .position(|line| *line == "}")
                .expect("the factory's end");
            let body = &lines[start..start + length];
            let at = |part: &str| {
                body.iter()
                    .position(|line| line.trim_start().starts_with(part))
            };
            let timed = at("timed(").expect("no build through `timed(`");
            for part in ["let runtime = ", "let model", "Landmarker::new("] {
                let found = at(part).unwrap_or_else(|| panic!("{part} {ending:?}"));
                assert!(timed < found, "{part} before `timed(` {ending:?}");
            }
        }
    }
}
