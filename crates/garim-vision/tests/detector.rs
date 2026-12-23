// SPDX-License-Identifier: GPL-3.0-or-later
//! The YuNet detector against the bundled model and the ONNX Runtime library
//! CI fetches (`GARIM_ONNXRUNTIME_TEST_LIBRARY`), on drawn faces only.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

mod common;

use common::{
    Background, Style, Truth, detector_with, empty_scene, frame_at, library_path, model_bytes,
    scene, uniform,
};
use garim_core::{FrameSize, LandmarkPoint, PixelRect, Recovery, Stage, StageError};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{Detection, DetectionRule, DetectorLoadError, YunetDetector};

const HD: (u32, u32) = (1280, 720);

fn detect_error(recovery: Recovery) -> StageError {
    StageError {
        stage: Stage::Detect,
        recovery,
    }
}

fn iou(rect: PixelRect, truth: &Truth) -> f32 {
    let [tx, ty, tw, th] = truth.bx;
    let (x0, y0) = (rect.x as f32, rect.y as f32);
    let (x1, y1) = (x0 + rect.width as f32, y0 + rect.height as f32);
    let ix = (x1.min(tx + tw) - x0.max(tx)).max(0.0);
    let iy = (y1.min(ty + th) - y0.max(ty)).max(0.0);
    let inter = ix * iy;
    inter / (rect.width as f32 * rect.height as f32 + tw * th - inter)
}

/// Mean landmark distance to the drawn positions, as a fraction of the face
/// height, and whether the order is plausible.
fn landmark_check(detection: &Detection, truth: &Truth) -> (f32, bool) {
    let found = detection.landmarks();
    let points: [LandmarkPoint; 5] = [
        found.right_eye,
        found.left_eye,
        found.nose_tip,
        found.mouth_right,
        found.mouth_left,
    ];
    let error = points
        .iter()
        .zip(truth.landmarks)
        .map(|(p, [tx, ty])| ((p.x as f32 - tx).powi(2) + (p.y as f32 - ty).powi(2)).sqrt())
        .sum::<f32>()
        / 5.0
        / truth.bx[3];
    let [re, le, nose, mr, ml] = points;
    let ordered = re.x < le.x && mr.x < ml.x && re.y.max(le.y) < nose.y && nose.y < mr.y.min(ml.y);
    (error, ordered)
}

#[test]
fn detector_follows_cover_policy_when_model_returns_nothing() {
    let mut detector = detector_with(DetectionRule::default());
    for value in [128, 0] {
        let buffer = uniform(value, HD);
        assert_eq!(
            detector.detect(&frame_at(&buffer, 0)),
            Ok(&[][..]),
            "grey {value}"
        );
    }
}

/// The run-error half: a terminated run is a `Retry` detect error, never an
/// empty list, and the next frame works. The timeout half (a run that is too
/// late or never returns) is bounded by the caller, which keeps the neutral
/// frame while no fresh result exists and discards a late one.
#[test]
fn detector_sends_neutral_frame_when_model_errors_or_times_out() {
    let mut detector = detector_with(DetectionRule::default());
    let (face, _) = scene(Style::Head3d, Background::Plain, HD, 300.0);
    detector.terminate_next_run().unwrap();
    assert_eq!(
        detector.detect(&frame_at(&face, 0)),
        Err(detect_error(Recovery::Retry))
    );
    assert_eq!(detector.detect(&frame_at(&face, 33)).unwrap().len(), 1);
}

/// A failed run whose run options cannot be reset leaves a detector that
/// cannot be trusted: that call and every later one say `Restart`, also for
/// a frame that would otherwise work.
#[test]
fn detector_stays_broken_with_restart_after_failed_reset() {
    let mut detector = detector_with(DetectionRule::default());
    let (face, _) = scene(Style::Head3d, Background::Plain, HD, 300.0);
    // The reset alone, without a failed run, is never attempted.
    detector.fail_next_reset();
    assert_eq!(detector.detect(&frame_at(&face, 0)).unwrap().len(), 1);
    detector.terminate_next_run().unwrap();
    for millis in [33, 66, 99] {
        assert_eq!(
            detector.detect(&frame_at(&face, millis)),
            Err(detect_error(Recovery::Restart)),
            "at {millis} ms"
        );
    }
}

/// One event `garim_vision` sent: its level, its message, and each other
/// field's name and `Debug` value.
type Recorded = (tracing::Level, String, Vec<(String, String)>);

/// Records the events whose target begins with `garim_vision`; `ort`'s own
/// events (its `tracing` feature is on) are left out. `enabled` takes
/// everything, so the product's callsites behave as without it.
struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<Recorded>>>);

struct Fields<'a>(&'a mut String, &'a mut Vec<(String, String)>);

impl tracing::field::Visit for Fields<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            *self.0 = format!("{value:?}");
        } else {
            self.1.push((field.name().to_owned(), format!("{value:?}")));
        }
    }
}

impl tracing::Subscriber for Recorder {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("garim_vision") {
            return;
        }
        let (mut message, mut fields) = (String::new(), Vec::new());
        event.record(&mut Fields(&mut message, &mut fields));
        let level = *event.metadata().level();
        self.0.lock().unwrap().push((level, message, fields));
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// A failed run's warning carries ONNX Runtime's error code, never its
/// text, which can hold a path.
#[test]
fn a_failed_run_logs_its_code_and_no_text() {
    let mut detector = detector_with(DetectionRule::default());
    let (face, _) = scene(Style::Head3d, Background::Plain, HD, 300.0);
    let events = std::sync::Arc::default();
    let recorder = Recorder(std::sync::Arc::clone(&events));
    tracing::subscriber::with_default(recorder, || {
        detector.terminate_next_run().unwrap();
        assert_eq!(
            detector.detect(&frame_at(&face, 0)),
            Err(detect_error(Recovery::Retry))
        );
    });
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1, "{events:?}");
    let (level, message, fields) = &events[0];
    assert_eq!(*level, tracing::Level::WARN);
    assert_eq!(message, "the face detector's run failed");
    assert_eq!(fields.len(), 1, "{fields:?}");
    let (name, value) = &fields[0];
    assert_eq!(name, "code");
    assert!(value.chars().all(|c| c.is_ascii_alphanumeric()), "{value}");
}

/// The app's allow-list admits the failed run's `?code` because every
/// `ort::ErrorCode` prints a bare variant name; it promises that this is
/// looked at again when `ort` is raised. This test holds the pinned list:
/// a variant renamed, removed or given data no longer compiles here. A
/// variant added by a raise is NOT caught: the enum is `#[non_exhaustive]`
/// and its values cannot be listed from outside `ort`, so the wildcard
/// arm the compiler requires is reached by no value this test can make.
#[test]
fn every_error_code_of_the_pinned_ort_is_a_bare_name() {
    use ort::ErrorCode::{
        CompilationRequired, DeviceReset, EngineError, ExecutionProviderFailure, GenericFailure,
        InvalidArgument, InvalidGraph, InvalidProtobuf, ModelLoadCanceled, ModelLoaded, NoModel,
        NoSuchFile, NotFound, NotImplemented, Ok, RuntimeException,
    };
    let listed = [
        Ok,
        GenericFailure,
        InvalidArgument,
        NoSuchFile,
        NoModel,
        EngineError,
        RuntimeException,
        InvalidProtobuf,
        ModelLoaded,
        NotImplemented,
        InvalidGraph,
        ExecutionProviderFailure,
        ModelLoadCanceled,
        CompilationRequired,
        NotFound,
        DeviceReset,
    ];
    for code in listed {
        match code {
            Ok
            | GenericFailure
            | InvalidArgument
            | NoSuchFile
            | NoModel
            | EngineError
            | RuntimeException
            | InvalidProtobuf
            | ModelLoaded
            | NotImplemented
            | InvalidGraph
            | ExecutionProviderFailure
            | ModelLoadCanceled
            | CompilationRequired
            | NotFound
            | DeviceReset => {
                let name = format!("{code:?}");
                assert!(name.chars().all(|c| c.is_ascii_alphanumeric()), "{name}");
            }
            _ => panic!(
                "ort::ErrorCode has a variant this test does not list ({code:?}): look again at \
                 the `?code` entry of DEBUG_ALLOWED in crates/garim-app/src/main.rs"
            ),
        }
    }
}

#[test]
fn refused_size_is_a_fatal_detect_error_and_leaves_no_state() {
    let mut detector = detector_with(DetectionRule::default());
    let odd = uniform(128, (1366, 768));
    for _ in 0..2 {
        assert_eq!(
            detector.detect(&frame_at(&odd, 0)),
            Err(detect_error(Recovery::Fatal))
        );
    }
    let (face, _) = scene(Style::Cartoon, Background::Plain, HD, 300.0);
    assert_eq!(detector.detect(&frame_at(&face, 33)).unwrap().len(), 1);
}

#[test]
fn yunet_finds_the_drawn_face() {
    let mut detector = detector_with(DetectionRule::default());
    for style in [Style::Cartoon, Style::Head3d] {
        for background in [Background::Plain, Background::Textured] {
            for face_height in [300.0, 600.0] {
                let (buffer, truth) = scene(style, background, HD, face_height);
                let found = detector.detect(&frame_at(&buffer, 0)).unwrap();
                let label = format!("{style:?} {background:?} {face_height}");
                assert_eq!(found.len(), 1, "{label}: {found:?}");
                let face = &found[0];
                // About twice the spread measured on these faces when the
                // detector was designed (score >= 0.904, IoU 0.75 to 0.90,
                // landmarks within 0.066 of the face height), for other
                // platforms' kernels; YuNet's box starts at the brows.
                assert!(face.score() >= 0.8, "{label}: {face:?}");
                assert!(iou(face.rect(), &truth) >= 0.6, "{label}: {face:?}");
                let (error, ordered) = landmark_check(face, &truth);
                assert!(
                    error <= 0.12 && ordered,
                    "{label}: error {error}, ordered {ordered}"
                );
            }
        }
    }
}

/// A regression test, not a promise: no box was found under the default rule
/// on this background at 720p and 1080p when the detector was designed.
#[test]
fn noise_background_gives_no_reported_box() {
    let mut detector = detector_with(DetectionRule::default());
    for size in [HD, (1920, 1080)] {
        let buffer = empty_scene(Background::Textured, size);
        assert_eq!(
            detector.detect(&frame_at(&buffer, 0)),
            Ok(&[][..]),
            "{size:?}"
        );
    }
}

/// Records where detection stops: with no size floor, cartoon faces from 20
/// to 400 px in a 640x480 frame (the input at scale 1) are found. Measured
/// when the detector was designed: 20 px scored 0.87 and 400 px 0.81.
#[test]
fn face_height_sweep_records_where_detection_stops() {
    let rule = DetectionRule {
        min_score: 0.3,
        min_height_of_frame: 0.0,
    };
    let mut detector = detector_with(rule);
    for face_height in [20.0, 30.0, 40.0, 80.0, 150.0, 300.0, 400.0] {
        let (buffer, truth) = scene(Style::Cartoon, Background::Plain, (640, 480), face_height);
        let found = detector.detect(&frame_at(&buffer, 0)).unwrap();
        assert!(
            found.iter().any(|d| iou(d.rect(), &truth) >= 0.3),
            "{face_height} px: {found:?}"
        );
    }
}

fn load(model: &[u8]) -> Result<YunetDetector, DetectorLoadError> {
    let runtime = onnx_runtime(&library_path()).unwrap();
    YunetDetector::new(runtime, model, DetectionRule::default())
}

#[test]
fn corrupt_model_file_is_refused_at_load() {
    let bytes = b"this is text, not an ONNX model\n";
    assert!(matches!(load(bytes), Err(DetectorLoadError::Session(_))));
}

#[test]
fn truncated_model_is_refused_at_load() {
    let bytes = model_bytes();
    let truncated = &bytes[..bytes.len() / 2];
    assert!(matches!(
        load(truncated),
        Err(DetectorLoadError::Session(_))
    ));
}

#[test]
fn empty_model_bytes_are_refused_at_load() {
    assert!(matches!(load(&[]), Err(DetectorLoadError::Session(_))));
}

#[test]
fn a_rule_out_of_range_is_refused_at_load() {
    let runtime = onnx_runtime(&library_path()).unwrap();
    let rule = DetectionRule {
        min_score: f32::NAN,
        min_height_of_frame: 0.0,
    };
    let result = YunetDetector::new(runtime, &model_bytes(), rule);
    assert!(matches!(result, Err(DetectorLoadError::InvalidRule)));
}

#[test]
fn the_bundled_model_loads_and_sizes_are_checked_before_use() {
    // `accepts` agrees with what `detect` refuses.
    let size = |w, h| FrameSize::new(w, h).unwrap();
    assert!(YunetDetector::accepts(size(1280, 720)));
    assert!(!YunetDetector::accepts(size(1366, 768)));
    assert!(load(&model_bytes()).is_ok());
}
