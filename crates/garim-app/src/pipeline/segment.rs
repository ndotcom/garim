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

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use garim_core::{Recovery, Stage, StageError};
use garim_vision::{MulticlassSegmenter, Provider, Segmenter, SegmenterKind, SegmenterLoadError};

use super::Segment;
use super::yunet::{loaded_runtime, timed, verified_model};

/// Whether the background effect may use the multiclass model, for one
/// Garim run: `Multiclass`, it may (a loop starts on the landscape model
/// and switches when a preparation is ready); `Landscape`, it fell back for
/// this process. It only ever moves to `Landscape`, by `fall_back()`, which
/// an inference thread calls (an old loop's leftover one too: the value
/// moves one way, so that is harmless). `Ordering::Relaxed` is enough and
/// is used: a stale read costs at most one more ask or attempt; a store
/// may happen outside a mailbox section (a failed preparation read at a
/// fill), which the one-way value makes harmless too.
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

    fn kind(&self) -> SegmenterKind {
        SegmenterKind::Landscape
    }
}

/// The multiclass model's file and the digest it must have
/// ([`crate::install::MULTICLASS_SHA256`] for the bundled one). Offered by
/// the macOS installation only (`install::multiclass_source`).
#[derive(Clone, Debug)]
pub struct MulticlassSource {
    /// The multiclass model file. Read whole on every build; only its
    /// bytes, once they match `model_sha256`, reach the loader.
    pub model: PathBuf,
    /// The SHA-256 the file must have, checked on every build.
    pub model_sha256: [u8; 32],
}

/// The loop's one segmenter type: whichever model the run's choice built.
pub enum AnySegmenter {
    /// The landscape model, on the CPU.
    Landscape(Segmenter),
    /// The multiclass model, on CoreML (or the CPU, in tests).
    Multiclass(MulticlassSegmenter),
}

impl Segment for AnySegmenter {
    /// Runs on the held model's leading part of each box; a box shorter
    /// than that part is `Retry` and nothing is written.
    fn segment(&mut self, input: &[f32], probabilities: &mut [f32]) -> Result<(), StageError> {
        let kind = self.kind();
        let (Some(input), Some(probabilities)) = (
            input.get(..kind.input_len()),
            probabilities.get_mut(..kind.len()),
        ) else {
            return Err(SEGMENT_RETRY);
        };
        match self {
            AnySegmenter::Landscape(segmenter) => segmenter.run(input, probabilities),
            AnySegmenter::Multiclass(segmenter) => segmenter.run(input, probabilities),
        }
    }

    fn kind(&self) -> SegmenterKind {
        match self {
            AnySegmenter::Landscape(_) => SegmenterKind::Landscape,
            AnySegmenter::Multiclass(_) => SegmenterKind::Multiclass,
        }
    }
}

/// The matte thread's segmenter factory (ADR-0028, amendment of
/// 2026-12-14): the landscape model only, as [`segmenter_factory_or_none`]
/// over `segmenter`. The matte thread never builds the multiclass model: it
/// takes it from the loop's preparation ([`multiclass_preparation`]).
///
/// # Errors
///
/// As [`segmenter_factory_or_none`].
pub fn landscape_factory(
    segmenter: Option<SegmenterSource>,
) -> impl FnMut() -> Result<AnySegmenter, StageError> + Send + 'static {
    let mut landscape = segmenter_factory_or_none(segmenter);
    move || landscape().map(AnySegmenter::Landscape)
}

/// The loop's preparation of the multiclass model, run on its own thread
/// (`garim-matte-prepare`), never on the matte thread: the runtime from
/// `segmenter`'s library; the multiclass file, checked against its digest
/// (a mismatch is `Fatal` at once, never retried); then, in Garim's CoreML
/// cache directory, the other entries swept, the model's entry made, the
/// CoreML session built and prepared. A failed build or preparation drops
/// the session, removes the entry and is tried once more. `None` without a
/// multiclass source (every layout but macOS's).
///
/// # Errors
///
/// Every failure is `StageError { stage: Segment, recovery: Fatal }`,
/// logged by kind without a path; the loop then falls back to the
/// landscape model for the process.
pub fn multiclass_preparation(
    segmenter: Option<&SegmenterSource>,
    multiclass: Option<MulticlassSource>,
) -> Option<impl FnMut() -> Result<AnySegmenter, StageError> + Send + 'static> {
    let multiclass = multiclass?;
    let library = segmenter.map(|source| source.runtime_library.clone());
    Some(move || {
        multiclass_built(library.as_deref(), Some(&multiclass)).map(AnySegmenter::Multiclass)
    })
}

/// The product's multiclass build, run by [`multiclass_preparation`].
fn multiclass_built(
    library: Option<&Path>,
    source: Option<&MulticlassSource>,
) -> Result<MulticlassSegmenter, StageError> {
    let (Some(library), Some(source)) = (library, source) else {
        tracing::error!("no multiclass background model was given");
        return Err(SEGMENT_FATAL);
    };
    let runtime = loaded_runtime(library, SEGMENT_FATAL)?;
    let Some(coreml) = crate::platform::coreml_dir() else {
        tracing::error!("the system names no cache directory");
        return Err(SEGMENT_FATAL);
    };
    let origin = Instant::now();
    let (built, build_ms) = timed(
        || origin.elapsed(),
        || {
            multiclass_with(source, &coreml, |model, cache| {
                let provider = Provider::CoreMl { cache };
                let mut segmenter =
                    MulticlassSegmenter::new(runtime, model, provider).map_err(|error| {
                        let (kind, failed) = segmenter_failed(&error);
                        tracing::error!(kind, "the multiclass model could not be built");
                        failed
                    })?;
                // A failed preparation returns here and drops the session
                // before the caller removes its cache entry.
                segmenter.prepare().inspect_err(|_| {
                    tracing::error!("the multiclass model could not be prepared");
                })?;
                Ok(segmenter)
            })
        },
    )?;
    tracing::info!(build_ms, "the multiclass model was built and prepared");
    Ok(built)
}

/// The multiclass build around `build`, which is handed the verified bytes
/// and the cache entry and must have dropped whatever it made before it
/// returns an error. The file is checked first (`Fatal` at once, nothing
/// made); then the entry is made and the other entries of `coreml` swept;
/// a failed `build` has its entry removed and made again for ONE more try;
/// a second failure removes the entry and is `Fatal`. Logs kinds and
/// counts, never a name or a path. The order (hash, entry, sweep) means
/// nothing is made or removed for a file of other bytes.
///
/// All of it, reading and hashing the model, the sweep (after several
/// version changes a first run removes the stale entries first) and up to
/// two builds, runs on the loop's preparation thread: nothing waits on it,
/// the landscape model serves meanwhile.
///
/// Stated limits: one preparation runs at a time per source; a library
/// without CoreML fails twice here before the fall-back; a present but
/// damaged file costs one failed preparation per run
/// (`install::segmenter_start`).
fn multiclass_with<S>(
    source: &MulticlassSource,
    coreml: &Path,
    mut build: impl FnMut(&[u8], &Path) -> Result<S, StageError>,
) -> Result<S, StageError> {
    let model = verified_model(
        &source.model,
        &source.model_sha256,
        "multiclass",
        SEGMENT_FATAL,
    )?;
    let name = crate::platform::entry_name(&source.model_sha256);
    for attempt in 1..=2_u8 {
        let entry = crate::platform::make_entry(coreml, &name).map_err(|_| {
            tracing::error!("the CoreML cache entry could not be made");
            SEGMENT_FATAL
        })?;
        if attempt == 1 {
            let swept = crate::platform::sweep_siblings(coreml, &name);
            if swept.removed > 0 || swept.left > 0 {
                tracing::info!(
                    removed = swept.removed,
                    left = swept.left,
                    "CoreML cache swept"
                );
            }
        }
        match build(&model, &entry) {
            Ok(built) => return Ok(built),
            Err(_) => {
                let removed = crate::platform::remove_entry(&entry);
                tracing::warn!(
                    attempt,
                    removed,
                    "a CoreML build failed; its cache entry was removed"
                );
            }
        }
    }
    Err(SEGMENT_FATAL)
}

/// The self-check's look at the multiclass model: its digest, then one
/// build on the CPU provider (a shape check; no run, no cache directory,
/// so nothing is written).
///
/// # Errors
///
/// `StageError { stage: Segment, recovery: Fatal }` for the runtime, an
/// unreadable file, another digest, or a model of another shape; each
/// logged by kind without a path.
pub(crate) fn multiclass_shape_check(
    library: &Path,
    source: &MulticlassSource,
) -> Result<(), StageError> {
    let runtime = loaded_runtime(library, SEGMENT_FATAL)?;
    let model = verified_model(
        &source.model,
        &source.model_sha256,
        "multiclass",
        SEGMENT_FATAL,
    )?;
    MulticlassSegmenter::new(runtime, &model, Provider::Cpu)
        .map(drop)
        .map_err(|error| {
            let (kind, failed) = segmenter_failed(&error);
            tracing::error!(kind, "the multiclass model could not be built");
            failed
        })
}

const SEGMENT_RETRY: StageError = StageError {
    stage: Stage::Segment,
    recovery: Recovery::Retry,
};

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
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use garim_vision::SegmenterKind;
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::instance::tests::Scratch;
    use crate::platform::entry_name;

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

    /// A model file of the test's own under `scratch`, with its digest.
    fn model_in(scratch: &Scratch) -> MulticlassSource {
        std::fs::create_dir_all(scratch.dir()).unwrap();
        let model = scratch.dir().join("model.onnx");
        std::fs::write(&model, MODEL_BYTES).unwrap();
        MulticlassSource {
            model,
            model_sha256: Sha256::digest(MODEL_BYTES).into(),
        }
    }

    const MODEL_BYTES: &[u8] = b"multiclass bytes";

    /// `<scratch>/cache/coreml`: the cache directory's place, not made.
    fn coreml_in(scratch: &Scratch) -> PathBuf {
        scratch.dir().join("cache").join("coreml")
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Stands for a session a failed build made: on drop it records whether
    /// the broken entry was still there, so a test sees that the session
    /// went before the entry did.
    struct Session {
        broken: PathBuf,
        seen: Arc<Mutex<Vec<bool>>>,
    }

    impl Drop for Session {
        fn drop(&mut self) {
            self.seen.lock().unwrap().push(self.broken.exists());
        }
    }

    /// The self-check's build of the multiclass model is on the CPU
    /// provider and names no cache directory, so it writes no CoreML
    /// cache. Read by lines from text with either line ending.
    #[test]
    fn the_shape_check_runs_on_the_cpu_and_writes_no_cache() {
        let source = include_str!("segment.rs").replace("\r\n", "\n");
        for ending in ["\n", "\r\n"] {
            let text = source.replace('\n', ending);
            let lines: Vec<&str> = text
                .lines()
                .map(|line| line.trim_end_matches('\r'))
                .collect();
            let start = lines
                .iter()
                .position(|line| line.starts_with("pub(crate) fn multiclass_shape_check("))
                .expect("the shape check");
            let length = lines[start..]
                .iter()
                .position(|line| *line == "}")
                .expect("its end");
            let body = lines[start..start + length].join("\n");
            assert!(body.contains("Provider::Cpu"), "{ending:?}");
            for named in ["CoreMl", "coreml", "multiclass_with"] {
                assert!(!body.contains(named), "{named} {ending:?}");
            }
        }
    }

    #[test]
    fn a_broken_cache_entry_is_removed_and_the_build_retried_once() {
        let scratch = Scratch::new("multiclass-retry");
        let source = model_in(&scratch);
        let dropped = Arc::new(Mutex::new(Vec::new()));
        let mut calls = 0;
        let built = multiclass_with(&source, &coreml_in(&scratch), |bytes, entry| {
            calls += 1;
            assert_eq!(bytes, MODEL_BYTES);
            assert!(names(entry).is_empty(), "build {calls} found a used entry");
            if calls == 1 {
                let broken = entry.join("broken");
                std::fs::write(&broken, b"x").unwrap();
                let _session = Session {
                    broken,
                    seen: Arc::clone(&dropped),
                };
                return Err(SEGMENT_FATAL);
            }
            Ok(entry.to_path_buf())
        });
        let entry = built.unwrap();
        assert_eq!(calls, 2);
        assert_eq!(*dropped.lock().unwrap(), [true], "the session went first");
        assert!(entry.is_dir());
        assert_eq!(
            entry.file_name().unwrap().to_str(),
            Some(entry_name(&source.model_sha256).as_str())
        );
    }

    /// The bundled multiclass file passes its digest, is handed whole to ONE
    /// build in the entry named for it, and the stale entries are gone.
    #[test]
    fn the_bundled_model_is_built_once_in_its_own_entry() {
        let scratch = Scratch::new("multiclass-bundled");
        let source = MulticlassSource {
            model: Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../models/selfie_multiclass")
                .join(crate::install::MULTICLASS_FILE),
            model_sha256: crate::install::MULTICLASS_SHA256,
        };
        let coreml = coreml_in(&scratch);
        std::fs::create_dir_all(coreml.join("stale-entry")).unwrap();
        let mut calls = 0;
        let built = multiclass_with(&source, &coreml, |bytes, entry| {
            calls += 1;
            assert_eq!(bytes.len(), 16_504_515);
            Ok(entry.to_path_buf())
        });
        let entry = built.unwrap();
        assert_eq!(calls, 1);
        let name = entry.file_name().unwrap().to_str().unwrap();
        assert!(
            name.starts_with("ba51082d36689b9e2a27ee4685161f03-mlprogram-cpuandgpu-ort"),
            "{name}"
        );
        assert_eq!(names(&coreml), [name]);
        assert!(names(&entry).is_empty());
    }

    #[test]
    fn a_second_failure_is_fatal() {
        let scratch = Scratch::new("multiclass-twice");
        let source = model_in(&scratch);
        let coreml = coreml_in(&scratch);
        let mut calls = 0;
        let built = multiclass_with(&source, &coreml, |_, entry| {
            calls += 1;
            std::fs::write(entry.join("broken"), b"x").unwrap();
            Err::<(), _>(StageError {
                stage: Stage::Segment,
                recovery: Recovery::Retry,
            })
        });
        assert_eq!(built, Err(SEGMENT_FATAL));
        assert_eq!(calls, 2, "one retry, no third try");
        assert!(names(&coreml).is_empty(), "the failed entry is removed");
    }

    /// A file of other bytes is refused before any directory is made or any
    /// build is tried, and is never tried again in that call.
    #[test]
    fn a_damaged_multiclass_file_is_fatal_at_once() {
        let scratch = Scratch::new("multiclass-damaged");
        let mut source = model_in(&scratch);
        source.model_sha256[0] ^= 1;
        let coreml = coreml_in(&scratch);
        let mut calls = 0;
        let built = multiclass_with(&source, &coreml, |_, _| {
            calls += 1;
            Ok(())
        });
        assert_eq!(built, Err(SEGMENT_FATAL));
        assert_eq!(calls, 0);
        assert!(!coreml.exists());
    }

    #[test]
    fn the_sweep_runs_before_the_build() {
        let scratch = Scratch::new("multiclass-sweep");
        let source = model_in(&scratch);
        let coreml = coreml_in(&scratch);
        std::fs::create_dir_all(coreml.join("stale")).unwrap();
        std::fs::write(coreml.join("stale-file"), b"x").unwrap();
        let built = multiclass_with(&source, &coreml, |_, _| Ok(names(&coreml)));
        assert_eq!(built, Ok(vec![entry_name(&source.model_sha256)]));
    }

    #[test]
    fn an_entry_that_cannot_be_made_is_fatal_without_a_build() {
        let scratch = Scratch::new("multiclass-no-entry");
        let source = model_in(&scratch);
        // `cache` is a file, so `cache/coreml` cannot be made.
        std::fs::write(scratch.dir().join("cache"), b"x").unwrap();
        let mut calls = 0;
        let built = multiclass_with(&source, &coreml_in(&scratch), |_, _| {
            calls += 1;
            Ok(())
        });
        assert_eq!(built, Err(SEGMENT_FATAL));
        assert_eq!(calls, 0);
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
