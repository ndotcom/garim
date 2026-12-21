// SPDX-License-Identifier: GPL-3.0-or-later
//! The detector's pre-processing and decoding, and the landmark crop,
//! without the model, for this crate's tests, benchmarks and allocation
//! test; and a plausible synthetic face with its detection
//! ([`plausible_face`]) for the gate's tests here and in `garim-app`; and
//! the product's segmenter under the names the measuring tool uses
//! ([`MatteRunner`], [`matte_input`]); and the multiclass segmenter's
//! person weight ([`person_weights`]) for its benchmark. Built only with
//! the test-only `test-hooks` feature.

mod matte;
#[cfg(test)]
mod tests;

pub use matte::{MATTE_HEIGHT, MATTE_INPUT_LEN, MATTE_LEN, MATTE_WIDTH, MatteRunner, matte_input};

use garim_core::{FaceTrack, Frame, FrameSize, MESH_POINTS, MeshPoint};

use crate::LandmarkCrop;
use crate::decode::{MAX_DETECTIONS, OwnedOutputs, PRIORS, SIDE, decode_faces};
use crate::yunet::{preprocess, scale_for};
use crate::{Detection, DetectionRule};

/// The buffers `YunetDetector::detect` uses around the run, with synthetic
/// model outputs in place of the run.
pub struct Stages {
    tensor: Vec<f32>,
    last_size: Option<FrameSize>,
    outputs: OwnedOutputs,
    candidates: Vec<crate::decode::Candidate>,
    detections: Vec<Detection>,
}

impl Default for Stages {
    fn default() -> Stages {
        Stages::new()
    }
}

impl Stages {
    /// Buffers of the detector's sizes, and outputs in which no prior scores.
    pub fn new() -> Stages {
        Stages {
            tensor: vec![0.0; 3 * SIDE * SIDE],
            last_size: None,
            outputs: OwnedOutputs::new(),
            candidates: Vec::with_capacity(PRIORS),
            detections: Vec::with_capacity(MAX_DETECTIONS),
        }
    }

    /// Pre-processes `frame` as `detect` does. False for a refused size or
    /// a frame that does not fit.
    pub fn preprocess(&mut self, frame: &Frame<'_>) -> bool {
        scale_for(frame.size()).is_some_and(|scale| {
            preprocess(frame, scale, &mut self.tensor, &mut self.last_size).is_ok()
        })
    }

    /// Sets prior (`column`, `row`) of head `head` (0 to 2 for strides 8, 16
    /// and 32) to `score` with box logits `bbox` and zero landmark offsets.
    ///
    /// # Panics
    ///
    /// When the head or cell is out of range.
    pub fn set_prior(
        &mut self,
        (head, column, row): (usize, usize, usize),
        score: f32,
        bbox: [f32; 4],
    ) {
        self.outputs
            .set_prior((head, column, row), score, bbox, [0.0; 10]);
    }

    /// Decodes the synthetic outputs for a frame of `size` under the default
    /// rule, as `detect` does after the run. `None` for a refused size or a
    /// decode error.
    pub fn decode(&mut self, size: FrameSize) -> Option<&[Detection]> {
        let scale = scale_for(size)?;
        decode_faces(
            &self.outputs.view(),
            DetectionRule::default(),
            (size, scale),
            &mut self.candidates,
            &mut self.detections,
        )
        .ok()?;
        Some(&self.detections)
    }
}

/// The multiclass segmenter's reduction of six logits a pixel to one
/// person weight, as `MulticlassSegmenter::run` makes it after its run,
/// for the benchmark. False, and `person` untouched, as there: a length is
/// wrong or a logit is not finite.
pub fn person_weights(logits: &[f32], person: &mut [f32]) -> bool {
    crate::multiclass::person_weights(logits, person)
}

/// The number of `f32`s [`landmark_crop`] writes: 256 x 256 pixels, R, G, B.
pub const LANDMARK_INPUT_LEN: usize = 3 * crate::landmarks::SIDE * crate::landmarks::SIDE;

/// Samples `crop` from `frame` into `input` as `Landmarker::landmarks` does
/// before its run. False when `input` is not [`LANDMARK_INPUT_LEN`] long or
/// a row of the frame cannot be read.
pub fn landmark_crop(frame: &Frame<'_>, crop: LandmarkCrop, input: &mut [f32]) -> bool {
    crate::landmarks::crop_into(frame, crop, input).is_ok()
}

/// The detector's and the landmarks' eye distances that
/// [`crate::five_point_error`] divides by, for its tests and `gate_dump`;
/// `None` as that function's own helper says (no detection, not finite).
pub fn eye_distances(
    track: &FaceTrack,
    landmarks: &[MeshPoint; MESH_POINTS],
) -> Option<(f32, f32)> {
    crate::gate::eye_distances(track, landmarks)
}

/// The face [`plausible_face`] makes.
#[derive(Clone, Copy)]
pub struct FaceSpec {
    /// Degrees; positive turns the nose to the picture's right.
    pub yaw: f32,
    /// Degrees; positive lifts the chin.
    pub pitch: f32,
    /// Degrees; positive is counter-clockwise as displayed.
    pub roll: f32,
    /// Where the points' centroid lands, in frame pixels.
    pub centre: [f32; 2],
    /// The returned points' [`crate::eye_distance_px`], in frame pixels.
    pub eye_distance: f32,
}

/// The margin added to the mesh's bounds on each side, as a fraction of the
/// bounds' width and of their height, before the box is clipped. A choice
/// of this generator, not a measurement of the detector's box.
const BOX_MARGIN: f32 = 0.05;
/// The detection score of the generated track.
const TRACK_SCORE: f32 = 0.9;
/// The face mesh's points; the ten iris points after them are inside the
/// eyes and add nothing to the bounds.
const MESH_ONLY: usize = 468;

/// The 478 landmarks of a synthetic face under `spec`, and a detected,
/// confirmed track (id 1, score 0.9) whose box and five points fit them,
/// for the tests of this crate and of `garim-app`.
///
/// Made from MediaPipe's landmarks of the synthetic frontal face
/// (`tests/fixtures/landmarks/frontal.txt`, included at compile time) as a
/// point cloud in pixels: rotated about its centroid by R = Ry(yaw)
/// Rx(-pitch) Rz(roll) in the camera frame's signs (the cloud's y and z
/// are negated before and after, pixels running down and away), scaled so
/// that [`crate::eye_distance_px`] of the result is `spec.eye_distance`,
/// and moved so that the centroid of all 478 points is `spec.centre`. The
/// rotation is orthographic, so this is a plausible face, not a render:
/// `face_pose` recovers the spec's angles at the picture's centre within
/// the tolerances `plausible_face_round_trips_through_face_pose` states
/// (measured: yaw 3.5, pitch 3.9, roll 2.0 degrees, and 6.0 against the
/// ray, over yaw -40 to 40, pitch -20 to 20, roll -30 to 30; at a yaw of
/// 70 it reads 62.4). Off the centre a face of yaw 0 reads about as one
/// looking at the camera along its ray (measured: -3.9 and 5.3 degrees
/// against the ray at x = 150 and 1130 of 1280, where its camera-frame yaw
/// is 35.7 and -34.2).
///
/// The detection: each of the five points is the mean of the gate's own
/// index lists rounded to whole pixels, as the detector's are; the box is
/// the bounds of the 468 mesh points widened by 5 % of their width and
/// height on each side, rounded outward and clipped to a frame of `size`,
/// as the detector clips its boxes. It is not square.
///
/// `None` when a number of `spec` is not finite or `eye_distance` is not
/// above 0, or when the result has no box inside the frame.
pub fn plausible_face(
    spec: FaceSpec,
    size: FrameSize,
) -> Option<([MeshPoint; MESH_POINTS], FaceTrack)> {
    let numbers = [spec.yaw, spec.pitch, spec.roll, spec.eye_distance];
    let finite = numbers.iter().chain(&spec.centre).all(|v| v.is_finite());
    if !(finite && spec.eye_distance > 0.0) {
        return None;
    }
    let frontal = parse_landmarks(FRONTAL)?;
    let n = MESH_POINTS as f32;
    let centre = [0, 1, 2].map(|k| frontal.iter().map(|p| [p.x, p.y, p.z][k]).sum::<f32>() / n);
    let r = rotation(spec);
    let mut points = frontal.map(|p| {
        let v = [p.x - centre[0], centre[1] - p.y, centre[2] - p.z];
        let [x, y, z] = r.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2]);
        MeshPoint { x, y: -y, z: -z }
    });
    let scale = spec.eye_distance / crate::eye_distance_px(&points)?;
    for p in &mut points {
        p.x = p.x * scale + spec.centre[0];
        p.y = p.y * scale + spec.centre[1];
        p.z *= scale;
    }
    let track = detection_of(&points, size)?;
    Some((points, track))
}

/// Ry(yaw) Rx(-pitch) Rz(roll), the fixtures' convention.
fn rotation(spec: FaceSpec) -> [[f32; 3]; 3] {
    let (sy, cy) = spec.yaw.to_radians().sin_cos();
    let (sx, cx) = (-spec.pitch).to_radians().sin_cos();
    let (sz, cz) = spec.roll.to_radians().sin_cos();
    [
        [cy * cz + sy * sx * sz, -cy * sz + sy * sx * cz, sy * cx],
        [cx * sz, cx * cz, -sx],
        [-sy * cz + cy * sx * sz, sy * sz + cy * sx * cz, cy * cx],
    ]
}

/// The detected track [`plausible_face`] states.
fn detection_of(points: &[MeshPoint; MESH_POINTS], size: FrameSize) -> Option<FaceTrack> {
    use crate::gate::{LEFT_EYE, MOUTH_LEFT, MOUTH_RIGHT, NOSE_TIP, RIGHT_EYE, mean_of};
    use garim_core::{FaceLandmarks, LandmarkPoint, Observation, PixelRect, TrackId};
    let at = |ids: &[usize]| {
        mean_of(points, ids).map(|[x, y]| LandmarkPoint {
            x: x.round() as i32,
            y: y.round() as i32,
        })
    };
    let five = FaceLandmarks {
        right_eye: at(&RIGHT_EYE)?,
        left_eye: at(&LEFT_EYE)?,
        nose_tip: at(&[NOSE_TIP])?,
        mouth_right: at(&[MOUTH_RIGHT])?,
        mouth_left: at(&[MOUTH_LEFT])?,
    };
    let mesh = points.get(..MESH_ONLY)?;
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in mesh {
        (left, right) = (left.min(p.x), right.max(p.x));
        (top, bottom) = (top.min(p.y), bottom.max(p.y));
    }
    let (dx, dy) = ((right - left) * BOX_MARGIN, (bottom - top) * BOX_MARGIN);
    // Rounded outward and clamped in `i64`, as the detector does.
    let clip = |v: f32, limit: u32| (v as i64).clamp(0, i64::from(limit));
    let (x0, x1) = (
        clip((left - dx).floor(), size.width()),
        clip((right + dx).ceil(), size.width()),
    );
    let (y0, y1) = (
        clip((top - dy).floor(), size.height()),
        clip((bottom + dy).ceil(), size.height()),
    );
    let rect = PixelRect {
        x: i32::try_from(x0).ok()?,
        y: i32::try_from(y0).ok()?,
        width: u32::try_from(x1 - x0).ok()?,
        height: u32::try_from(y1 - y0).ok()?,
    };
    if rect.is_empty() {
        return None;
    }
    FaceTrack::new(TrackId(1), rect, TRACK_SCORE, Observation::Detected(five))
}

/// MediaPipe's landmarks of the synthetic frontal face
/// (`tests/fixtures/landmarks/frontal.txt`, `tests/fixtures/SOURCES.md`),
/// included so that other crates' tests get it through the feature
/// without a file path.
const FRONTAL: &str = include_str!("../tests/fixtures/landmarks/frontal.txt");

/// The 478 points of a landmark fixture's text in frame pixels: x by the
/// width, y by the height, z by the width of its `size` line. Read by
/// lines, so a checkout with CRLF endings parses the same. `None` when the
/// text does not hold a size and exactly 478 points of three finite numbers.
pub(crate) fn parse_landmarks(text: &str) -> Option<[MeshPoint; MESH_POINTS]> {
    let mut lines = text.lines().filter(|l| !l.starts_with('#'));
    let mut size = lines.next()?.strip_prefix("size ")?.split_whitespace();
    let width: f32 = size.next()?.parse().ok()?;
    let height: f32 = size.next()?.parse().ok()?;
    let mut lines = lines.filter(|l| !l.starts_with("crop "));
    let mut points = [ZERO; MESH_POINTS];
    for point in &mut points {
        let mut v = lines.next()?.split_whitespace().map(str::parse::<f32>);
        let (x, y, z) = (v.next()?.ok()?, v.next()?.ok()?, v.next()?.ok()?);
        *point = MeshPoint {
            x: x * width,
            y: y * height,
            z: z * width,
        };
    }
    let finite = points
        .iter()
        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
    (lines.next().is_none() && finite).then_some(points)
}

const ZERO: MeshPoint = MeshPoint {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};
