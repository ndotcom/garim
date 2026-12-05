// SPDX-License-Identifier: GPL-3.0-or-later
//! The landmark tracking with the bundled model on the committed synthetic
//! renders (`tests/fixtures/landmarks/`, see `tests/fixtures/SOURCES.md`):
//! the next crop against MediaPipe's rule, a face moving across the frame,
//! and a face leaving it.
//!
//! The fixtures hold the frame's size, a crop and MediaPipe's 478 points,
//! no detector output, so each target's box and eyes are built here from
//! the fixture's points as a detector would give them: the box is the
//! points' bounds (clamped to the frame), the eyes the means of points 33
//! and 133 and of 362 and 263.

#![expect(
    clippy::unwrap_used,
    reason = "fixture parsing and setup outside the measured values; a failed setup fails the test"
)]

#[expect(dead_code, reason = "this binary uses only the library path")]
mod common;

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::library_path;
use garim_core::test_support::fixed_generation;
use garim_core::{
    CaptureTime, FaceLandmarks, FaceTrack, Frame, FrameBuffer, FrameSize, LandmarkPoint,
    MESH_POINTS, MeshPoint, Observation, PixelFormat, PixelRect, StageError, TrackId,
};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{
    CropSource, Followed, LandmarkCrop, LandmarkFollower, Landmarker, MAX_FOLLOWED,
};

/// The per-point parity limit of `tests/landmark_parity.rs`, in frame
/// pixels.
const MAX_XY: f32 = 0.504;

/// The fixtures of a face standing still in the frame.
const STILL: [&str; 10] = [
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
];

type Points = [MeshPoint; MESH_POINTS];

const ZERO: MeshPoint = MeshPoint {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/landmarks")
}

fn landmarker() -> Landmarker {
    let runtime = onnx_runtime(&library_path()).unwrap();
    let model = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../models/face_landmarks_detector/face_landmarks_detector.onnx"),
    )
    .unwrap();
    Landmarker::new(runtime, &model).unwrap()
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

/// The fixture's crop and MediaPipe's 478 points in frame pixels.
fn reference(name: &str) -> (LandmarkCrop, Vec<MeshPoint>) {
    let text = std::fs::read_to_string(dir().join(format!("{name}.txt"))).unwrap();
    let mut lines = text.lines().filter(|l| !l.starts_with('#'));
    let numbers = |line: &str, tag: &str| -> Vec<f32> {
        let rest = line.strip_prefix(tag).unwrap();
        rest.split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect()
    };
    let wh = numbers(lines.next().unwrap(), "size ");
    let c = numbers(lines.next().unwrap(), "crop ");
    let crop = LandmarkCrop::new([c[0], c[1]], [c[2], c[3]], c[4]).unwrap();
    let points: Vec<MeshPoint> = lines
        .map(|line| {
            let v: Vec<f32> = line
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            MeshPoint {
                x: v[0] * wh[0],
                y: v[1] * wh[1],
                z: v[2] * wh[0],
            }
        })
        .collect();
    assert_eq!(points.len(), MESH_POINTS);
    (crop, points)
}

/// `buffer` moved by (`dx`, `dy`) whole pixels, the vacated pixels filled
/// with the nearest edge pixel, as the crop's sampler replicates the border.
fn shifted(buffer: &FrameBuffer, dx: i64, dy: i64) -> FrameBuffer {
    let size = buffer.frame(fixed_generation(1), 0, at(0)).size();
    let source = buffer.frame(fixed_generation(1), 0, at(0));
    let mut moved = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut view = moved.frame_mut();
    let (w, h) = (i64::from(size.width()), i64::from(size.height()));
    for y in 0..size.height() {
        let from_row = source
            .row((i64::from(y) - dy).clamp(0, h - 1) as u32)
            .unwrap();
        let to_row = view.row_mut(y).unwrap();
        for x in 0..w {
            let from = 4 * (x - dx).clamp(0, w - 1) as usize;
            let to = 4 * x as usize;
            to_row[to..to + 4].copy_from_slice(&from_row[from..from + 4]);
        }
    }
    moved
}

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

/// Frame `n` of a sequence, 33 ms apart.
fn frame_n(buffer: &FrameBuffer, n: u64) -> Frame<'_> {
    buffer.frame(fixed_generation(1), n, at(33 * n))
}

/// The (min x, min y, max x, max y) of `points` moved by (`dx`, `dy`).
fn bounds(points: &[MeshPoint], dx: f32, dy: f32) -> [f32; 4] {
    points.iter().fold(
        [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
        |[x0, y0, x1, y1], p| {
            let (x, y) = (p.x + dx, p.y + dy);
            [x0.min(x), y0.min(y), x1.max(x), y1.max(y)]
        },
    )
}

/// A detected target built from the fixture's `points` moved by (`dx`,
/// `dy`): their bounds, clamped to the 1280 x 720 frame as the detector
/// clamps its box (at least 1 px), and the mean of each eye's two corners.
fn target(points: &[MeshPoint], dx: f32, dy: f32) -> FaceTrack {
    let [x0, y0, x1, y1] = bounds(points, dx, dy);
    let (x0, y0) = (x0.clamp(0.0, 1279.0).floor(), y0.clamp(0.0, 719.0).floor());
    let (x1, y1) = (x1.clamp(0.0, 1280.0).ceil(), y1.clamp(0.0, 720.0).ceil());
    let rect = PixelRect {
        x: x0 as i32,
        y: y0 as i32,
        width: (x1 - x0).max(1.0) as u32,
        height: (y1 - y0).max(1.0) as u32,
    };
    let mean = |a: usize, b: usize| LandmarkPoint {
        x: (0.5 * (points[a].x + points[b].x) + dx).round() as i32,
        y: (0.5 * (points[a].y + points[b].y) + dy).round() as i32,
    };
    let landmarks = FaceLandmarks {
        right_eye: mean(33, 133),
        left_eye: mean(362, 263),
        nose_tip: mean(1, 1),
        mouth_right: mean(61, 61),
        mouth_left: mean(291, 291),
    };
    FaceTrack::new(TrackId(1), rect, 0.9, Observation::Detected(landmarks)).unwrap()
}

/// MediaPipe's next crop from `points` (`make_fixtures.py`'s `next_crop`):
/// the bounds' centre, 1.5 times their longer side, and the angle of the
/// vector from point 33 to point 263.
fn mediapipe_rule(points: &[MeshPoint]) -> ([f32; 2], f32, f32) {
    let [x0, y0, x1, y1] = bounds(points, 0.0, 0.0);
    let (a, b) = (points[33], points[263]);
    (
        [0.5 * (x0 + x1), 0.5 * (y0 + y1)],
        1.5 * (x1 - x0).max(y1 - y0),
        (b.y - a.y).atan2(b.x - a.x),
    )
}

/// The crop's distance from MediaPipe's rule: (centre in px, the larger
/// size difference in px, rotation in radians).
fn distance(crop: LandmarkCrop, rule: ([f32; 2], f32, f32)) -> (f32, f32, f32) {
    let (centre, size, [cos, sin]) = crop.parts();
    let (rule_centre, side, angle) = rule;
    let turn = sin.atan2(cos) - angle;
    let turn = turn.sin().atan2(turn.cos());
    (
        (centre[0] - rule_centre[0]).hypot(centre[1] - rule_centre[1]),
        (size[0] - side).abs().max((size[1] - side).abs()),
        turn.abs(),
    )
}

/// The distance between points 33 and 263.
fn eye_span(points: &[MeshPoint]) -> f32 {
    (points[263].x - points[33].x).hypot(points[263].y - points[33].y)
}

/// The tolerances of the next crop: centre within the parity limit, size
/// within three times it (each bound may move by the limit, and the side
/// is 1.5 times the longer one), rotation within twice it over the eye
/// span.
fn within(found: (f32, f32, f32), points: &[MeshPoint], times: f32) -> bool {
    found.0 <= times * MAX_XY
        && found.1 <= times * 3.0 * MAX_XY
        && found.2 <= times * 2.0 * MAX_XY / eye_span(points)
}

fn blank() -> [Points; MAX_FOLLOWED] {
    [[ZERO; MESH_POINTS]; MAX_FOLLOWED]
}

/// Frame 1 runs on the fixture's own crop, so the crop the follower stores
/// for frame 2 comes from points that agree with MediaPipe's within the
/// parity limit; it is compared with MediaPipe's rule applied to the
/// fixture's points (the fixture's stored crop is MediaPipe's for its
/// fifth frame, from its fourth frame's points, and differs from this by
/// up to 0.47 px in centre).
#[test]
fn next_crop_on_a_still_render_follows_mediapipes_rule() {
    let mut landmarker = landmarker();
    let mut failures = Vec::new();
    for name in STILL {
        let buffer = picture(name);
        let (fixture_crop, expected) = reference(name);
        let track = target(&expected, 0.0, 0.0);
        let mut follower = LandmarkFollower::new();
        let mut out = blank();
        let first = frame_n(&buffer, 1);
        let outcome = follower.follow(
            first.stamp(),
            &[&track],
            |_, points| landmarker.landmarks(&first, fixture_crop, points),
            &mut out,
        );
        landmarker.frame_done();
        assert_eq!(
            outcome,
            Ok([Some(Followed::Landmarks(CropSource::Detection)), None])
        );
        let mut next = None;
        let second = frame_n(&buffer, 2);
        let _ = follower.follow(
            second.stamp(),
            &[&track],
            |crop, _| {
                next = Some(crop);
                Ok(-1.0)
            },
            &mut out,
        );
        let found = distance(next.unwrap(), mediapipe_rule(&expected));
        if !within(found, &expected, 1.0) {
            failures.push(format!("{name}: {found:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// From a box built as a detector's from the fixture's points, the crops of
/// frames 2 to 5 on the same still picture settle on MediaPipe's rule: by
/// frame 5 within three times the tolerances of the test above (MediaPipe
/// itself needs several frames to settle on a still picture). A first crop
/// from YuNet's box that started too far off for tracking to pull in would
/// fail here.
#[test]
fn tracking_from_a_detector_like_box_settles_by_the_fifth_frame() {
    let mut landmarker = landmarker();
    let mut failures = Vec::new();
    for name in ["frontal", "roll_p45", "roll_m45"] {
        let buffer = picture(name);
        let (_, expected) = reference(name);
        let track = target(&expected, 0.0, 0.0);
        let rule = mediapipe_rule(&expected);
        let mut follower = LandmarkFollower::new();
        let mut out = blank();
        let mut crops = Vec::new();
        for n in 1..=5 {
            let frame = frame_n(&buffer, n);
            let outcome = follower.follow(
                frame.stamp(),
                &[&track],
                |crop, points| {
                    crops.push(crop);
                    landmarker.landmarks(&frame, crop, points)
                },
                &mut out,
            );
            landmarker.frame_done();
            assert!(
                matches!(outcome, Ok([Some(Followed::Landmarks(_)), None])),
                "{name} frame {n}"
            );
        }
        let fifth = distance(crops[4], rule);
        if !within(fifth, &expected, 3.0) {
            let all: Vec<_> = crops.iter().map(|c| distance(*c, rule)).collect();
            failures.push(format!("{name}: {all:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// One frame of `buffer` with `track`; the outcome, the crop and the raw
/// points the model gave.
fn follow_frame(
    follower: &mut LandmarkFollower,
    landmarker: &mut Landmarker,
    frame: &Frame<'_>,
    track: &FaceTrack,
    out: &mut [Points; MAX_FOLLOWED],
) -> (
    Result<[Option<Followed>; MAX_FOLLOWED], StageError>,
    usize,
    Points,
) {
    let (mut runs, mut raw) = (0, [ZERO; MESH_POINTS]);
    let outcome = follower.follow(
        frame.stamp(),
        &[track],
        |crop, points| {
            runs += 1;
            let logit = landmarker.landmarks(frame, crop, points);
            raw = *points;
            logit
        },
        out,
    );
    landmarker.frame_done();
    (outcome, runs, raw)
}

/// Whether `raw` is `expected` moved by `shift`: the mean offset and the
/// mean distance of the points within 1 px, and the farthest point within
/// 4 px.
fn moves_with_the_picture(raw: &Points, expected: &[MeshPoint], shift: [f32; 2]) -> bool {
    let offsets = raw
        .iter()
        .zip(expected)
        .map(|(r, e)| [r.x - e.x - shift[0], r.y - e.y - shift[1]]);
    let n = MESH_POINTS as f32;
    let (mut mean, mut distance, mut farthest) = ([0.0_f32; 2], 0.0_f32, 0.0_f32);
    for [x, y] in offsets {
        mean = [mean[0] + x / n, mean[1] + y / n];
        distance += x.hypot(y) / n;
        farthest = farthest.max(x.hypot(y));
    }
    mean[0].hypot(mean[1]) <= 1.0 && distance <= 1.0 && farthest <= 4.0
}

/// The frontal drawing moved 6 px right and 4 px down a frame: after the
/// first frame every crop is tracked, one run a frame, and the model's
/// points move with the picture: their mean, and their mean distance from
/// MediaPipe's on the unmoved drawing moved by the same, stay within 1 px,
/// and the farthest point within 4 px. Single points are not held to 1 px: a tracked crop trails a moving face
/// by one frame's motion (here 7.2 px, as in MediaPipe), and the model's
/// points shift a little with the crop's place (measured on an Apple M1:
/// mean distance 0.73 to 0.83 px, the farthest point 2.6 to 3.2 px, the
/// mean's offset under 0.35 px).
#[test]
fn tracking_follows_a_translated_render() {
    let mut landmarker = landmarker();
    let buffer = picture("frontal");
    let (_, expected) = reference("frontal");
    let mut follower = LandmarkFollower::new();
    let mut out = blank();
    for n in 0..8_u64 {
        let (dx, dy) = (6 * n as i64, 4 * n as i64);
        let moved = shifted(&buffer, dx, dy);
        let frame = frame_n(&moved, n);
        let track = target(&expected, dx as f32, dy as f32);
        let (outcome, runs, raw) =
            follow_frame(&mut follower, &mut landmarker, &frame, &track, &mut out);
        let source = if n == 0 {
            CropSource::Detection
        } else {
            CropSource::Tracked
        };
        assert_eq!(
            outcome,
            Ok([Some(Followed::Landmarks(source)), None]),
            "frame {n}"
        );
        assert_eq!(runs, 1);
        if n > 0 {
            assert!(
                moves_with_the_picture(&raw, &expected, [dx as f32, dy as f32]),
                "frame {n}"
            );
        }
    }
}

/// The frontal drawing moved out of the frame by `step` px a frame along
/// (`ux`, `uy`); the target's box is clamped to the frame. Landmarks from a
/// tracked crop on every frame after the first until `fraction` of the
/// face's width (or height) is beyond the edge, the share at which the
/// committed `leaving_*` drawings are known to be present; `NotPresent` once the whole drawing has left.
/// Nothing is claimed between.
fn leaves_the_frame(direction: (i64, i64), fraction: f32) {
    let mut landmarker = landmarker();
    let buffer = picture("frontal");
    let (_, expected) = reference("frontal");
    let [x0, y0, x1, y1] = bounds(&expected, 0.0, 0.0);
    let (ux, uy) = direction;
    let mut follower = LandmarkFollower::new();
    let mut out = blank();
    for n in 0..200_u64 {
        let (dx, dy) = (20 * ux * n as i64, 20 * uy * n as i64);
        let (sx, sy) = (dx as f32, dy as f32);
        // The share of the face beyond the edge it moves towards.
        let beyond = match direction {
            (1, 0) => (x1 + sx - 1280.0) / (x1 - x0),
            (0, -1) => -(y0 + sy) / (y1 - y0),
            _ => (y1 + sy - 720.0) / (y1 - y0),
        };
        let gone = beyond >= 1.0;
        let moved = shifted(&buffer, dx, dy);
        let frame = frame_n(&moved, n);
        let track = target(&expected, sx, sy);
        let (outcome, _, _) =
            follow_frame(&mut follower, &mut landmarker, &frame, &track, &mut out);
        let result = outcome.unwrap()[0].unwrap();
        if beyond <= fraction {
            let source = if n == 0 {
                CropSource::Detection
            } else {
                CropSource::Tracked
            };
            assert_eq!(
                result,
                Followed::Landmarks(source),
                "frame {n}, {beyond} beyond"
            );
        }
        if gone {
            assert_eq!(result, Followed::NotPresent, "frame {n}");
            return;
        }
    }
    panic!("the face never left the frame");
}

#[test]
fn tracking_continues_as_a_face_leaves_the_frame() {
    leaves_the_frame((1, 0), 0.10);
    leaves_the_frame((0, -1), 0.20);
    leaves_the_frame((0, 1), 0.30);
}
