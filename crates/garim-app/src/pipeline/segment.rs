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
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use garim_core::{Recovery, Stage, StageError};
use garim_vision::{Segmenter, SegmenterKind, SegmenterLoadError};

use super::Segment;
use super::yunet::{loaded_runtime, timed, verified_model};

/// Which model the background effect's stage uses, for one Garim run.
/// Starts where its maker says: the product's source makes it at
/// `Landscape`, until the change that wires the multiclass model's provider
/// starts it at `Multiclass` when that model is installed. It only ever
/// goes from `Multiclass` to `Landscape`.
/// The inference thread alone writes it; the matte thread's factory reads
/// it. `Ordering::Relaxed` is enough and is used: every store happens
/// inside a mailbox section and the factory reads only after the matte
/// thread's `next` has taken that lock; the value moves one way, so a stale
/// read across loops costs at most one more attempt.
#[derive(Debug)]
pub struct SegmenterChoice(AtomicU8);

const LANDSCAPE: u8 = 0;
const MULTICLASS: u8 = 1;

impl SegmenterChoice {
    /// A choice that starts at `start`.
    pub fn new(start: SegmenterKind) -> Self {
        SegmenterChoice(AtomicU8::new(match start {
            SegmenterKind::Landscape => LANDSCAPE,
            SegmenterKind::Multiclass => MULTICLASS,
        }))
    }

    /// The model the stage uses now.
    pub fn kind(&self) -> SegmenterKind {
        if self.0.load(Ordering::Relaxed) == MULTICLASS {
            SegmenterKind::Multiclass
        } else {
            SegmenterKind::Landscape
        }
    }

    /// The landscape model for the rest of the run.
    pub(super) fn fall_back(&self) {
        self.0.store(LANDSCAPE, Ordering::Relaxed);
    }
}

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

/// Whether `source.model` is the file the factory would accept: the same
/// read and digest check [`segmenter_factory`] makes, and nothing more. It
/// builds no session and loads no ONNX Runtime. A file that cannot be read
/// or has another digest is `false`; `verified_model` logs its fixed line
/// for it, without a path.
pub(crate) fn segmenter_file_ok(source: &SegmenterSource) -> bool {
    verified_model(
        &source.model,
        &source.model_sha256,
        "segmenter",
        SEGMENT_FATAL,
    )
    .is_ok()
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
    /// Runs on the landscape kind's leading part of each box (the boxes
    /// are of the largest kind's length; `Segmenter::run` wants exact
    /// lengths). A box shorter than that is handed whole, and `run` refuses
    /// it as `Retry`.
    fn segment(&mut self, input: &[f32], probabilities: &mut [f32]) -> Result<(), StageError> {
        let kind = SegmenterKind::Landscape;
        let input = input.get(..kind.input_len()).unwrap_or(input);
        let length = probabilities.len().min(kind.len());
        // The inherent method, named by path so no reader takes it for
        // recursion into this trait method.
        Segmenter::run(self, input, &mut probabilities[..length])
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
    use garim_vision::SegmenterKind;

    use super::*;

    /// Whatever it starts at, a fall-back makes it landscape, and nothing
    /// after that makes it multiclass again (it has no setter for that).
    #[test]
    fn the_choice_never_returns_to_multiclass() {
        for start in [SegmenterKind::Landscape, SegmenterKind::Multiclass] {
            let choice = SegmenterChoice::new(start);
            assert_eq!(choice.kind(), start);
            choice.fall_back();
            assert_eq!(choice.kind(), SegmenterKind::Landscape, "{start:?}");
            choice.fall_back();
            assert_eq!(choice.kind(), SegmenterKind::Landscape, "{start:?}");
        }
    }

    /// The trait's kind is landscape unless a segmenter says otherwise; the
    /// product's landscape segmenter does not.
    #[test]
    fn a_segmenter_is_landscape_unless_it_says_otherwise() {
        struct Plain;
        impl Segment for Plain {
            fn segment(&mut self, _: &[f32], _: &mut [f32]) -> Result<(), StageError> {
                Ok(())
            }
        }
        assert_eq!(Plain.kind(), SegmenterKind::Landscape);
    }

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

    /// The file check reads and hashes the model and nothing else: the
    /// runtime library named is one that does not exist, so a check that
    /// loaded ONNX Runtime would fail on the bundled model, and no ONNX
    /// Runtime variable is set or needed. The time it takes on the bundled
    /// model is printed, not asserted.
    #[test]
    fn the_segmenter_file_is_ok_only_with_its_digest() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let bundled = root
            .join("models/selfie_segmenter_landscape")
            .join(crate::install::SEGMENTER_FILE);
        let source = |model: PathBuf| SegmenterSource {
            runtime_library: PathBuf::from("/no-such-dir/libonnxruntime.dylib"),
            model,
            model_sha256: crate::install::SEGMENTER_SHA256,
        };
        let started = Instant::now();
        let ok = segmenter_file_ok(&source(bundled));
        println!(
            "segmenter_file_ok on the bundled model: {:?}",
            started.elapsed()
        );
        assert!(ok, "the bundled model");
        let missing = std::env::temp_dir().join("garim-no-such-dir/model.onnx");
        assert!(!segmenter_file_ok(&source(missing)), "a missing file");
        let other = std::env::temp_dir().join(format!("garim-other-{}.onnx", std::process::id()));
        std::fs::write(&other, b"not the bundled model").unwrap();
        let refused = segmenter_file_ok(&source(other.clone()));
        std::fs::remove_file(&other).unwrap();
        assert!(!refused, "a file of other bytes");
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
