// SPDX-License-Identifier: GPL-3.0-or-later
//! The segmenter factory with the real ONNX Runtime: it builds and runs the
//! bundled background model, and each way the model file can be wrong, or
//! absent, is `Segment`/`Fatal`. Only the returned errors are asserted
//! here; the log lines are asserted through the program's standard error in
//! `first_actions.rs`. And the product's factory in the loop: the real
//! model feeds the background effect, and a missing model file is the
//! frame drawn as having no matte, never the neutral frame.
//!
//! Needs the ONNX Runtime library at `GARIM_ONNXRUNTIME_TEST_LIBRARY`.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "pipeline/support.rs"]
#[expect(dead_code, reason = "this binary uses only part of the harness")]
mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use garim_app::install::{MULTICLASS_SHA256, SEGMENTER_SHA256, YUNET_SHA256};
use garim_app::pipeline::{
    AnySegmenter, BackgroundState, MulticlassSource, Segment, SegmenterChoice, SegmenterSource,
    landscape_factory, multiclass_preparation, segmenter_factory_or_none,
};
use garim_core::{CoverStyle, PolicyOutput, Recovery, Stage, StageError};
use garim_render::BackgroundEffect;
use garim_vcam::fake::Sent;
use garim_vision::{
    MulticlassSegmenter, Provider, SEGMENT_INPUT_LEN, SEGMENT_LEN, SEGMENT_MAX_INPUT_LEN,
    SEGMENT_MAX_LEN, SegmenterKind,
};
use sha2::{Digest, Sha256};
use support::*;

const SEGMENT_FATAL: StageError = StageError {
    stage: Stage::Segment,
    recovery: Recovery::Fatal,
};

/// The absolute path of the ONNX Runtime library. Panics when the variable
/// is unset, so a test that needs the model never passes on nothing.
fn library_path() -> PathBuf {
    match std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY") {
        Some(path) => PathBuf::from(path),
        None => panic!(
            "GARIM_ONNXRUNTIME_TEST_LIBRARY is not set: run `python3 scripts/fetch_onnxruntime.py` \
             and set the variable to the absolute library path it prints"
        ),
    }
}

fn repository_file(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn bundled_model() -> PathBuf {
    repository_file("models/selfie_segmenter_landscape/selfie_segmenter_landscape.onnx")
}

fn source(model: PathBuf, model_sha256: [u8; 32]) -> SegmenterSource {
    SegmenterSource {
        runtime_library: library_path(),
        model,
        model_sha256,
    }
}

/// One build through the factory; the segmenter itself is dropped.
fn built(source: SegmenterSource) -> Result<(), StageError> {
    segmenter_factory_or_none(Some(source))().map(drop)
}

/// A file of the test's own name in the system's temp directory, deleted
/// on drop.
struct TempFile(PathBuf);

impl TempFile {
    fn new(test: &str, bytes: &[u8]) -> TempFile {
        let name = format!("garim-{}-{test}.onnx", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, bytes).unwrap();
        TempFile(path)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The real model on a grey input: the run succeeds and every value is a
/// probability (what it says of the grey picture is not asserted).
#[test]
fn the_bundled_model_builds_and_runs() {
    let mut make = segmenter_factory_or_none(Some(source(bundled_model(), SEGMENTER_SHA256)));
    let mut segmenter = make().unwrap();
    let input = vec![0.5f32; SEGMENT_INPUT_LEN];
    let mut out = vec![f32::NAN; SEGMENT_LEN];
    assert_eq!(Segment::segment(&mut segmenter, &input, &mut out), Ok(()));
    assert!(
        out.iter().all(|p| p.is_finite() && (0.0..=1.0).contains(p)),
        "a value out of range"
    );
}

/// The bytes are the real model, which ONNX Runtime would accept; only the
/// hash check can refuse them.
#[test]
fn a_model_with_another_digest_is_refused() {
    let mut other = SEGMENTER_SHA256;
    other[0] ^= 1;
    assert_eq!(built(source(bundled_model(), other)), Err(SEGMENT_FATAL));
}

#[test]
fn a_missing_model_file_is_fatal() {
    let test = "a_missing_model_file_is_fatal";
    let dir = std::env::temp_dir().join(format!("garim-{}-{test}", std::process::id()));
    let missing = dir.join("selfie_segmenter_landscape.onnx");
    assert_eq!(built(source(missing, SEGMENTER_SHA256)), Err(SEGMENT_FATAL));
}

#[test]
fn no_source_is_fatal_on_every_call() {
    let mut make = segmenter_factory_or_none(None);
    for _ in 0..2 {
        assert_eq!(make().map(drop), Err(SEGMENT_FATAL));
    }
}

/// The hash step passes (the expected digest is the bytes' own), so the
/// loader is what refuses them.
#[test]
fn a_file_that_is_not_a_model_but_has_the_expected_digest_is_refused_by_the_loader() {
    let bytes = b"not an onnx model".repeat(16);
    let junk = TempFile::new(
        "a_file_that_is_not_a_model_but_has_the_expected_digest_is_refused_by_the_loader",
        &bytes,
    );
    let digest = <[u8; 32]>::from(Sha256::digest(&bytes));
    assert_eq!(built(source(junk.0.clone(), digest)), Err(SEGMENT_FATAL));
}

/// YuNet's model passes its own hash and loads as a session; its input and
/// output are not the segmenter's.
#[test]
fn another_model_with_its_own_digest_is_refused() {
    let yunet = repository_file("models/yunet/face_detection_yunet_2023mar.onnx");
    assert_eq!(built(source(yunet, YUNET_SHA256)), Err(SEGMENT_FATAL));
}

/// The harness under `background`, with the whole-frame picture and 이모지,
/// as `pipeline_background.rs` sets it up, so [`face_covered`] and
/// [`no_matte_output`] read its frames.
fn setup(background: BackgroundEffect) -> Setup {
    let mut setup = Setup {
        whole_frame: Some(PICTURE_PIXEL),
        ..Setup::default()
    };
    setup.settings.render.background = background;
    setup.settings.render.style = CoverStyle::Emoji;
    setup
}

/// The steps of `pipeline_background.rs`'s
/// `background_follows_cover_policy_when_model_returns_nothing`, with the
/// real model behind the product's factory: one build; every frame planned
/// `Covered` and none neutral; frames 1 and 2 either drawn as having no
/// matte (the picture alone) or with the face's cover drawn; from frame 3
/// a matte available and the face's cover drawn; and every value the model
/// gave a probability. What the model says of the synthetic picture is not
/// asserted.
#[test]
fn the_products_factory_feeds_the_loop() {
    let out_of_range = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&out_of_range);
    let mut harness = Setup {
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        ..setup(BackgroundEffect::Picture)
    }
    .start_with_segmenter(move |probe| {
        let mut make = segmenter_factory_or_none(Some(source(bundled_model(), SEGMENTER_SHA256)));
        move || {
            make().map(|inner| ProbedSegmenter::new(inner, Arc::clone(&probe), Arc::clone(&seen)))
        }
    });
    assert!(is_neutral(&harness.next()));
    for n in 1..=6 {
        harness.deliver(n, u64::from(n) * 100);
        // The first input after the switch-on is only built.
        if n >= 2 {
            harness.segmenter.wait_frame(n);
        }
        harness.detector.release();
        let sent = harness.next_composed();
        assert!(!is_neutral(&sent), "{n}");
        assert_eq!(sent.policy, PolicyOutput::Covered, "{n}");
        let status = harness.wait_status(|status| status.sent == u64::from(n) + 1);
        // Frame 1 has no matte (its input was only built): the picture
        // alone; frame 2 may or may not find its own run's matte, and with
        // it the cover is drawn.
        if n < 3 {
            assert!(
                no_matte_output(&sent, n, BackgroundEffect::Picture) || face_covered(&sent),
                "{n}"
            );
        } else {
            assert!(face_covered(&sent), "{n}");
            assert!(status.matte_available, "{n}");
        }
        if n == 1 {
            // The build takes the waiting input unrun: frame 2 after it.
            harness.segmenter.wait_built(1);
        }
    }
    assert_eq!(harness.segmenter.builds(), 1);
    assert!(!out_of_range.load(Ordering::SeqCst), "a value out of range");
    assert_eq!(harness.status_now().background, BackgroundState::Running);
}

/// A model file that does not exist, through the product's factory: the
/// one build fails `Fatal`, the stage cannot run, every frame is drawn as
/// having no matte and none is neutral; the build is not tried again.
#[test]
fn a_missing_model_through_the_products_factory_gives_item_4_and_cannot_run() {
    let test = "a_missing_model_through_the_products_factory";
    let dir = std::env::temp_dir().join(format!("garim-{}-{test}", std::process::id()));
    for background in [BackgroundEffect::Blur, BackgroundEffect::Picture] {
        let missing = source(
            dir.join("selfie_segmenter_landscape.onnx"),
            SEGMENTER_SHA256,
        );
        let mut harness =
            setup(background).start_with_segmenter(|_| segmenter_factory_or_none(Some(missing)));
        assert!(is_neutral(&harness.next()));
        let next = no_matte_until_cannot_run(&mut harness, background);
        assert_eq!(harness.segmenter.builds(), 1, "{background:?}");
        for n in next..next + 5 {
            let sent = step(&mut harness, n);
            assert!(no_matte_output(&sent, n, background), "{background:?} {n}");
        }
        assert!(!harness.status_now().matte_available);
        assert_eq!(harness.segmenter.builds(), 1, "{background:?}");
    }
}

/// Delivers frame `n`, captured at `n` × 100 ms, and returns the frame
/// composed for it.
fn step(harness: &mut Harness, n: u32) -> Sent {
    harness.deliver(n, u64::from(n) * 100);
    harness.next_composed()
}

/// Steps frames from 1 on, each drawn as having no matte, until the status
/// reads "cannot run" (at most 200 frames: the matte thread's report is read
/// at a frame, and nothing orders it before any one frame); returns the
/// next frame number.
fn no_matte_until_cannot_run(harness: &mut Harness, background: BackgroundEffect) -> u32 {
    for n in 1..=200 {
        let sent = step(harness, n);
        assert!(no_matte_output(&sent, n, background), "{background:?} {n}");
        if harness.status_now().background == BackgroundState::CannotRun {
            return n + 1;
        }
    }
    panic!("the background never read cannot run");
}

fn multiclass_model() -> PathBuf {
    repository_file("models/selfie_multiclass/selfie_multiclass_256x256.onnx")
}

/// The loop's one segmenter type says the kind of the model it holds, so
/// the stage sizes its input and matte by it.
#[test]
fn an_any_segmenter_says_its_models_kind() {
    let runtime = garim_vision::runtime::onnx_runtime(&library_path()).unwrap();
    let landscape = std::fs::read(bundled_model()).unwrap();
    let multiclass = std::fs::read(multiclass_model()).unwrap();
    let mut segmenters = [
        AnySegmenter::Landscape(garim_vision::Segmenter::new(runtime, &landscape).unwrap()),
        AnySegmenter::Multiclass(
            MulticlassSegmenter::new(runtime, &multiclass, Provider::Cpu).unwrap(),
        ),
    ];
    let input = vec![0.0f32; SEGMENT_MAX_INPUT_LEN];
    let retry = Err(StageError {
        stage: Stage::Segment,
        recovery: Recovery::Retry,
    });
    for (segmenter, kind) in segmenters
        .iter_mut()
        .zip([SegmenterKind::Landscape, SegmenterKind::Multiclass])
    {
        assert_eq!(segmenter.kind(), kind);
        let mut out = vec![f32::NAN; SEGMENT_MAX_LEN];
        assert_eq!(segmenter.segment(&input, &mut out), Ok(()), "{kind:?}");
        assert!(
            out[..kind.len()].iter().all(|p| (0.0..=1.0).contains(p)),
            "{kind:?}"
        );
        assert!(
            out[kind.len()..].iter().all(|p| p.is_nan()),
            "{kind:?}: past its part"
        );
        let short = &input[..kind.input_len() - 1];
        assert_eq!(segmenter.segment(short, &mut out), retry, "{kind:?} input");
        let mut short = vec![f32::NAN; kind.len() - 1];
        assert_eq!(
            segmenter.segment(&input, &mut short),
            retry,
            "{kind:?} output"
        );
    }
}

/// A multiclass file that is present but not the bundled one: the run
/// starts on the landscape model, which draws; the loop's preparation of
/// the multiclass model is refused by the hash check (no retry) and the run
/// falls back for the process; no frame is neutral and the stage never
/// reads "cannot run". The hash check comes before Garim's cache directory
/// is named, so this test touches no cache.
#[test]
fn a_damaged_multiclass_file_falls_back_to_the_landscape_model_with_no_neutral_frame() {
    let damaged = TempFile::new(
        "a_damaged_multiclass_file_falls_back",
        b"not the bundled multiclass model",
    );
    let choice = Arc::new(SegmenterChoice::new(SegmenterKind::Multiclass));
    let out_of_range = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&out_of_range);
    // The preparation's runs would reach this probe; it never makes one.
    let prepared = Probe::new(None);
    let multiclass = MulticlassSource {
        model: damaged.0.clone(),
        model_sha256: MULTICLASS_SHA256,
    };
    let mut harness = Setup {
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        shared_choice: Some(Arc::clone(&choice)),
        ..setup(BackgroundEffect::Blur)
    }
    .start_with_segmenter_and_preparation(
        move |probe| {
            let mut make = landscape_factory(Some(source(bundled_model(), SEGMENTER_SHA256)));
            move || {
                make()
                    .map(|inner| ProbedSegmenter::new(inner, Arc::clone(&probe), Arc::clone(&seen)))
            }
        },
        multiclass_preparation(
            Some(&source(bundled_model(), SEGMENTER_SHA256)),
            Some(multiclass),
        )
        .map(|mut prepare| {
            let (probe, seen) = (Arc::clone(&prepared), Arc::clone(&out_of_range));
            move || {
                prepare()
                    .map(|inner| ProbedSegmenter::new(inner, Arc::clone(&probe), Arc::clone(&seen)))
            }
        }),
    );
    assert!(is_neutral(&harness.next()));
    let mut covered = 0;
    for n in 1..=60 {
        harness.deliver(n, u64::from(n) * 100);
        harness.detector.release();
        let sent = harness.next_composed();
        assert!(!is_neutral(&sent), "{n}");
        assert_eq!(sent.policy, PolicyOutput::Covered, "{n}");
        let status = harness.status_now();
        assert_ne!(status.background, BackgroundState::CannotRun, "{n}");
        if status.matte_available && face_covered(&sent) {
            covered += 1;
        }
        if covered >= 3 && choice.kind() == SegmenterKind::Landscape {
            break;
        }
    }
    assert!(covered >= 3, "the landscape model never drew");
    assert_eq!(choice.kind(), SegmenterKind::Landscape);
    assert_eq!(
        harness.segmenter.builds(),
        1,
        "one landscape build; the refused one was the preparation's"
    );
    assert!(!out_of_range.load(Ordering::SeqCst), "a value out of range");
}
