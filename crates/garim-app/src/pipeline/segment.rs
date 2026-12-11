// SPDX-License-Identifier: GPL-3.0-or-later
//! The [`Segment`] seam over `garim_vision::Segmenter`, and the factory
//! that builds it from the process's ONNX Runtime and the person
//! segmentation model, checked against its digest before any byte reaches
//! the loader (ADR-0028, ADR-0019).
//!
//! Every failure is `StageError { stage: Segment, recovery: Fatal }`: the
//! runtime, the file and the model are each permanent for what was given,
//! as for the detector and the landmarker (`yunet.rs`, `landmarks.rs`). The
//! loop turns a failed build into "no matte", never the neutral frame or
//! the raw one. A failure logs a kind chosen here, never a path or an
//! error's text.

use std::path::PathBuf;
use std::time::Instant;

use garim_core::{Recovery, Stage, StageError};
use garim_vision::{Segmenter, SegmenterLoadError};

use super::Segment;
use super::yunet::{loaded_runtime, timed, verified_model};

/// Where [`segmenter_factory`] loads the runtime and the model from, and
/// the digest the model must have.
#[derive(Clone, Debug)]
pub struct SegmenterSource {
    /// The ONNX Runtime library; must be absolute (ADR-0007), or every
    /// build fails.
    pub runtime_library: PathBuf,
    /// The person-segmentation model file. Read whole on every build; only
    /// its bytes, once they match `model_sha256`, reach the loader.
    pub model: PathBuf,
    /// The SHA-256 the model file must have
    /// ([`crate::install::SEGMENTER_SHA256`] for the bundled one), checked
    /// on every build.
    pub model_sha256: [u8; 32],
}

/// The segmenter factory. Each call loads the runtime (once per process;
/// `onnx_runtime` keeps it), reads and hashes `source.model`, and builds a
/// segmenter from the bytes it hashed. Called on the matte thread when it
/// needs a segmenter, never per frame.
///
/// # Errors
///
/// Every failure, of the runtime, of the model file (unreadable, or a
/// digest other than `source.model_sha256`) or of the model, is
/// `StageError { stage: Segment, recovery: Fatal }`, logged once per call
/// by kind, without a path.
pub fn segmenter_factory(
    source: SegmenterSource,
) -> impl FnMut() -> Result<Segmenter, StageError> + Send + 'static {
    move || {
        let origin = Instant::now();
        timed(
            || origin.elapsed(),
            || {
                let runtime = loaded_runtime(&source.runtime_library, SEGMENT_FATAL)?;
                let model = verified_model(
                    &source.model,
                    &source.model_sha256,
                    "segmenter",
                    SEGMENT_FATAL,
                )?;
                Segmenter::new(runtime, &model).map_err(|error| {
                    let (kind, failed) = segmenter_failed(&error);
                    tracing::error!(kind, "the background model could not be built");
                    failed
                })
            },
        )
        .map(|(built, build_ms)| {
            tracing::info!(build_ms, "the background model was built");
            built
        })
    }
}

/// [`segmenter_factory`] for a source that may be absent (a development
/// start without `--segmenter-model`, or no installation).
///
/// # Errors
///
/// With `Some`, as [`segmenter_factory`]. With `None`, every call fails
/// with `StageError { stage: Segment, recovery: Fatal }` and logs "no
/// background model was given".
pub fn segmenter_factory_or_none(
    source: Option<SegmenterSource>,
) -> impl FnMut() -> Result<Segmenter, StageError> + Send + 'static {
    let mut make = source.map(segmenter_factory);
    move || match make.as_mut() {
        Some(make) => make(),
        None => {
            tracing::error!("no background model was given");
            Err(SEGMENT_FATAL)
        }
    }
}

impl Segment for Segmenter {
    fn segment(&mut self, input: &[f32], probabilities: &mut [f32]) -> Result<(), StageError> {
        // The inherent method, named by path so no reader takes it for
        // recursion into this trait method.
        Segmenter::run(self, input, probabilities)
    }
}

const SEGMENT_FATAL: StageError = StageError {
    stage: Stage::Segment,
    recovery: Recovery::Fatal,
};

/// The kind a failed build logs and the error it becomes. Exhaustive,
/// without a wildcard: a new variant must be given a kind and a recovery
/// on purpose. `Session` wraps `ort`'s text, so only the kind is logged;
/// `garim-vision` calls each variant permanent for the given bytes.
fn segmenter_failed(error: &SegmenterLoadError) -> (&'static str, StageError) {
    match error {
        SegmenterLoadError::Session(_) => ("session", SEGMENT_FATAL),
        SegmenterLoadError::UnexpectedModel => ("unexpected-model", SEGMENT_FATAL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Session` holds an `ort` error, which this crate cannot build (it
    /// does not depend on `ort`); its arm is a string constant in the same
    /// exhaustive match. Spelt out rather than `SEGMENT_FATAL`, so a change
    /// to that constant fails here.
    #[test]
    fn a_model_of_another_shape_logs_its_kind_and_is_fatal_for_segment() {
        let expected = StageError {
            stage: Stage::Segment,
            recovery: Recovery::Fatal,
        };
        let (kind, failed) = segmenter_failed(&SegmenterLoadError::UnexpectedModel);
        assert_eq!((kind, failed), ("unexpected-model", expected));
        assert!(!kind.contains(['/', '\\']), "{kind}");
    }

    /// The product's factory builds through `timed`: inside
    /// `segmenter_factory`'s body a line starts with `timed(`, before the
    /// lines that load the runtime, read the model and build. Read by lines
    /// from text with either line ending, so a CRLF checkout reads alike.
    #[test]
    fn the_segmenter_factory_builds_through_timed() {
        let source = include_str!("segment.rs").replace("\r\n", "\n");
        for ending in ["\n", "\r\n"] {
            let text = source.replace('\n', ending);
            let lines: Vec<&str> = text
                .lines()
                .map(|line| line.trim_end_matches('\r'))
                .collect();
            let start = lines
                .iter()
                .position(|line| line.starts_with("pub fn segmenter_factory("))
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
            for part in ["let runtime = ", "let model", "Segmenter::new("] {
                let found = at(part).unwrap_or_else(|| panic!("{part} {ending:?}"));
                assert!(timed < found, "{part} before `timed(` {ending:?}");
            }
        }
    }
}
