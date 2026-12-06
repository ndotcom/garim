// SPDX-License-Identifier: GPL-3.0-or-later
//! The five-point error with the product's own detector and landmark model
//! on the synthetic landmark pictures (`tests/fixtures/landmarks/`, drawings
//! of MediaPipe's canonical mesh; `tests/fixtures/SOURCES.md`): the
//! detection and the landmarks come from two independent models, as in the
//! pipeline, so the pairing and the size of the error are tested on what
//! the gate will see.
//!
//! The landmark model runs on each fixture's own crop (MediaPipe's crop
//! from the frame before, as `landmark_parity.rs`), the kind of crop the
//! follower takes once it tracks a face. Not on the follower's first crop
//! from the detection: on `leaving_bottom_30` that crop gives a presence
//! logit of -10.0 (no face; Apple M1, 2026-12-05), so the pipeline's first
//! frame of that face has no landmarks and no gate to ask.
//!
//! Needs `GARIM_ONNXRUNTIME_TEST_LIBRARY`, as `landmark_parity.rs`.

#![expect(
    clippy::unwrap_used,
    reason = "fixture loading and model set-up; a failed setup fails the test"
)]

#[expect(
    dead_code,
    reason = "this binary uses only the library path, the detector and the frame helper"
)]
mod common;

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use common::{detector_with, frame_at, library_path};
use garim_core::{
    FaceLandmarks, FaceTrack, FrameBuffer, FrameSize, MESH_POINTS, MeshPoint, Observation,
    PixelFormat, TrackId,
};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{DetectionRule, LandmarkCrop, Landmarker, five_point_error};

/// The pictures of the design (frontal, and one face leaving each of three
/// edges of the frame).
const PICTURES: [&str; 4] = [
    "frontal",
    "leaving_right_10",
    "leaving_top_20",
    "leaving_bottom_30",
];

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/landmarks")
}

/// The fixture's picture as a BGRA frame.
fn picture(name: &str) -> FrameBuffer {
    let file = File::open(dir().join(format!("{name}.png"))).unwrap();
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info().unwrap();
    let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut rgb).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgb);
    let size = FrameSize::new(info.width, info.height).unwrap();
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut view = buffer.frame_mut();
    let bgra = view.plane_mut().0.as_chunks_mut::<4>().0;
    for (out, [r, g, b]) in bgra.iter_mut().zip(rgb.as_chunks::<3>().0) {
        *out = [*b, *g, *r, 0xFF];
    }
    buffer
}

/// The fixture's crop: MediaPipe's own crop for that frame, the kind the
/// follower takes from a face's landmarks of the frame before.
fn fixture_crop(name: &str) -> LandmarkCrop {
    let text = std::fs::read_to_string(dir().join(format!("{name}.txt"))).unwrap();
    let line = text.lines().find_map(|l| l.strip_prefix("crop ")).unwrap();
    let c: Vec<f32> = line
        .split_whitespace()
        .map(|v| v.parse().unwrap())
        .collect();
    LandmarkCrop::new([c[0], c[1]], [c[2], c[3]], c[4]).unwrap()
}

/// The track of the one face the product's detector finds on `name`, and
/// the product's landmark model's points on the fixture's crop.
fn detected_face(name: &str) -> (FaceTrack, [MeshPoint; MESH_POINTS]) {
    let buffer = picture(name);
    let frame = frame_at(&buffer, 0);
    let mut detector = detector_with(DetectionRule::default());
    let detections = detector.detect(&frame).unwrap();
    assert_eq!(detections.len(), 1, "{name}: faces found");
    let d = detections[0];
    let track = FaceTrack::new(
        TrackId(1),
        d.rect(),
        d.score(),
        Observation::Detected(d.landmarks()),
    )
    .unwrap();
    let model = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../models/face_landmarks_detector/face_landmarks_detector.onnx"),
    )
    .unwrap();
    let mut landmarker = Landmarker::new(onnx_runtime(&library_path()).unwrap(), &model).unwrap();
    let mut points = [MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    }; MESH_POINTS];
    let logit = landmarker
        .landmarks(&frame, fixture_crop(name), &mut points)
        .unwrap();
    assert!(logit > 0.0, "{name}: not present ({logit})");
    (track, points)
}

/// `track` with its detection's five points changed by `swap`.
fn swapped(track: &FaceTrack, swap: fn(FaceLandmarks) -> FaceLandmarks) -> FaceTrack {
    let Observation::Detected(five) = track.observation() else {
        panic!("not detected");
    };
    FaceTrack::new(
        track.id(),
        track.rect(),
        track.score(),
        Observation::Detected(swap(five)),
    )
    .unwrap()
}

/// Measured with the product's detector and landmark model (ONNX Runtime
/// 1.31.0 from `GARIM_ONNXRUNTIME_TEST_LIBRARY`, Apple M1, 2026-12-06), in
/// units of the smaller eye distance: `frontal` 0.0830,
/// `leaving_right_10` 0.2391, `leaving_top_20` 0.0713, `leaving_bottom_30`
/// 0.3325. The last is a correct face with a mouth corner at or beyond the
/// frame's bottom edge (MediaPipe's landmarks 61 and 291 of the fixture at
/// y = 717 and 738 of 720), where both models guess the point; the
/// detector's box is not read. Each bound is that picture's value with a
/// fifth added, rounded up to 0.01. Facts about these drawings and these
/// models, not the gate's thresholds.
#[test]
fn five_point_error_is_small_for_the_detectors_own_face() {
    let bounds = [0.10, 0.29, 0.09, 0.40];
    let mut found = Vec::new();
    for (name, bound) in PICTURES.into_iter().zip(bounds) {
        let (track, landmarks) = detected_face(name);
        let error = five_point_error(&track, &landmarks);
        found.push((name, error, error.is_some_and(|e| e <= bound)));
    }
    assert!(found.iter().all(|(_, _, small)| *small), "{found:?}");
}

/// The pairing by the subject's sides, as the detector and the mesh both
/// name them: the eyes swapped, and the mouth corners swapped, each give a
/// larger error than the pairing as written. Measured (same run as above;
/// paired, eyes swapped, mouth corners swapped): `frontal` 0.0830, 0.4645,
/// 0.3700; `leaving_right_10` 0.2391, 0.5725, 0.5176; `leaving_top_20`
/// 0.0713, 0.4516, 0.3716; `leaving_bottom_30` 0.3325, 0.6506, 0.5397.
/// The margin asserted is 0.13, about two thirds of the smallest measured
/// gap (0.2072, `leaving_bottom_30`'s mouth).
#[test]
fn five_point_error_pairs_the_subjects_right_with_the_right() {
    let eyes = |f: FaceLandmarks| FaceLandmarks {
        right_eye: f.left_eye,
        left_eye: f.right_eye,
        ..f
    };
    let mouth = |f: FaceLandmarks| FaceLandmarks {
        mouth_right: f.mouth_left,
        mouth_left: f.mouth_right,
        ..f
    };
    let mut rows = Vec::new();
    for name in PICTURES {
        let (track, landmarks) = detected_face(name);
        let error = |t: &FaceTrack| five_point_error(t, &landmarks).unwrap();
        let paired = error(&track);
        let (eyes, mouth) = (
            error(&swapped(&track, eyes)),
            error(&swapped(&track, mouth)),
        );
        rows.push((name, paired, eyes, mouth));
    }
    let apart = rows
        .iter()
        .all(|(_, paired, eyes, mouth)| eyes - paired >= 0.13 && mouth - paired >= 0.13);
    assert!(apart, "(paired, eyes swapped, mouth swapped): {rows:?}");
}
