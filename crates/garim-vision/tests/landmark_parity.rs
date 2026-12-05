// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's crop and decode with the bundled model against MediaPipe's own
//! landmarks on the same synthetic renders (`tests/fixtures/landmarks/`,
//! made by `make_fixtures.py`; see `tests/fixtures/SOURCES.md`).
//!
//! What this proves and what it does not: each fixture's given crop is
//! sampled and its landmarks compared. The network's output in frame pixels
//! changes little under a small shift of the crop, so this does not test how
//! a crop is computed, and an offset shared by the sampler and the
//! projection would cancel here. The pixel convention is pinned by
//! `crop_at_scale_two_takes_every_second_pixel_exactly` in
//! `tests/landmark_crop.rs`.

#![expect(
    clippy::unwrap_used,
    reason = "fixture parsing outside the measured values; a failed setup fails the test"
)]

#[expect(
    dead_code,
    reason = "this binary uses only the library path and the frame helper"
)]
mod common;

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use common::{frame_at, library_path};
use garim_core::{FrameBuffer, FrameSize, MESH_POINTS, MeshPoint, PixelFormat};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{LandmarkCrop, Landmarker};

/// Every fixture, each a `.png` and a `.txt` of the same name.
const FIXTURES: [&str; 13] = [
    "frontal",
    "yaw_p40",
    "yaw_m40",
    "pitch_p30",
    "pitch_m30",
    "roll_p45",
    "roll_m45",
    "mixed_a",
    "mixed_b",
    "mixed_c",
    "leaving_right_10",
    "leaving_top_20",
    "leaving_bottom_30",
];

/// Tolerances, in frame pixels: three times the figures measured on an Apple
/// M1 when the crop was designed, on the design's scratch renders: 0.168 px
/// per point in x and y, 0.022 px for a fixture's mean in x and y, 0.99 px
/// per point in z. On the committed fixtures an Apple M1 measures 0.225,
/// 0.044 and 0.86 px; the limits were kept as designed, the tighter choice.
/// A limit changes only when a CI platform fails it, and then to at most 1.5
/// times the largest figure measured on any CI platform, after the cause
/// was looked for (`tests/fixtures/SOURCES.md`); never to make a port pass.
const MAX_XY: f32 = 0.504;
const MEAN_XY: f32 = 0.066;
const MAX_Z: f32 = 2.97;
/// A presence of 0.99, as a logit.
const MIN_LOGIT: f32 = 4.6;

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/landmarks")
}

/// The fixture's picture as a BGRA frame.
fn picture(name: &str) -> FrameBuffer {
    let file = File::open(dir().join(format!("{name}.png"))).unwrap();
    let mut reader = png::Decoder::new(BufReader::new(file)).read_info().unwrap();
    let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut rgb).unwrap();
    assert_eq!(
        (info.color_type, info.bit_depth),
        (png::ColorType::Rgb, png::BitDepth::Eight)
    );
    let size = FrameSize::new(info.width, info.height).unwrap();
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut view = buffer.frame_mut();
    let bgra = view.plane_mut().0.as_chunks_mut::<4>().0;
    for (out, [r, g, b]) in bgra.iter_mut().zip(rgb.as_chunks::<3>().0) {
        *out = [*b, *g, *r, 0xFF];
    }
    buffer
}

/// The fixture's crop and MediaPipe's landmarks in frame pixels.
fn reference(name: &str, size: FrameSize) -> (LandmarkCrop, Vec<MeshPoint>) {
    let text = std::fs::read_to_string(dir().join(format!("{name}.txt"))).unwrap();
    let mut lines = text.lines().filter(|l| !l.starts_with('#'));
    let numbers = |line: &str, tag: &str| -> Vec<f32> {
        let rest = line.strip_prefix(tag).unwrap();
        rest.split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect()
    };
    let wh = numbers(lines.next().unwrap(), "size ");
    assert_eq!(wh, [size.width() as f32, size.height() as f32]);
    let c = numbers(lines.next().unwrap(), "crop ");
    let crop = LandmarkCrop::new([c[0], c[1]], [c[2], c[3]], c[4]).unwrap();
    let (w, h) = (wh[0], wh[1]);
    let points: Vec<MeshPoint> = lines
        .map(|line| {
            let v: Vec<f32> = line
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            MeshPoint {
                x: v[0] * w,
                y: v[1] * h,
                z: v[2] * w,
            }
        })
        .collect();
    assert_eq!(points.len(), MESH_POINTS);
    (crop, points)
}

/// (largest x-y distance, mean x-y distance, largest z difference).
fn agreement(found: &[MeshPoint], expected: &[MeshPoint]) -> (f32, f32, f32) {
    let mut worst = (0.0_f32, 0.0_f32, 0.0_f32);
    for (f, e) in found.iter().zip(expected) {
        let d = (f.x - e.x).hypot(f.y - e.y);
        worst = (worst.0.max(d), worst.1 + d, worst.2.max((f.z - e.z).abs()));
    }
    (worst.0, worst.1 / found.len() as f32, worst.2)
}

#[test]
fn landmarks_match_mediapipe_on_synthetic_renders() {
    let runtime = onnx_runtime(&library_path()).unwrap();
    let model = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../models/face_landmarks_detector/face_landmarks_detector.onnx"),
    )
    .unwrap();
    let mut landmarker = Landmarker::new(runtime, &model).unwrap();
    let mut out = [MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    }; MESH_POINTS];
    let mut failures = Vec::new();
    for name in FIXTURES {
        let buffer = picture(name);
        let frame = frame_at(&buffer, 0);
        let (crop, expected) = reference(name, frame.size());
        let logit = landmarker.landmarks(&frame, crop, &mut out).unwrap();
        landmarker.frame_done();
        let (max_xy, mean_xy, max_z) = agreement(&out, &expected);
        if max_xy > MAX_XY || mean_xy > MEAN_XY || max_z > MAX_Z || logit < MIN_LOGIT {
            failures.push(format!(
                "{name}: max {max_xy:.4} mean {mean_xy:.4} z {max_z:.3} logit {logit:.2}"
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
