// SPDX-License-Identifier: GPL-3.0-or-later
//! The two measures the mask-ready gate is built from (ADR-0004's
//! amendment, "Decided on 2026-12-05": the stand-in for the trust check
//! until the mask's outline exists): how far the landmarks' eyes, nose tip
//! and mouth corners lie from the detector's own five points, and how far
//! the head is turned against the ray from the camera to the face.
//!
//! What the five-point measure does not see (ADR-0004's amendment, until
//! ADR-0025 exists). Synthetic misplacements of the landmarks against the
//! detector's points on good frames of the in-sample study, and the share
//! of those frames the stand-in still accepts, frontal / turned:
//!
//! | Misplacement | Still accepted, frontal / turned |
//! | --- | --- |
//! | scale 0.7 to 1.5 about the face | 0.99-1.00 / 0.48-0.78 |
//! | in-plane rotation of 10 to 30 degrees | 1.00 / 0.48-0.83 |
//! | in-plane rotation of 45 degrees | 0.76 / 0.01 |
//! | vertical scale 0.5 to 1.4, horizontal 0.7 to 2 | mostly accepted |
//! | a shift of 0.4 eye distances | 0.85-0.99 / 0.19-0.88 |
//! | a shift of 0.5 eye distances upward | 0.69 / 0.70 |
//! | the detector and the landmark model agreeing on wrong points (a drawn figure) | not refused by any measure of this kind |
//!
//! Refused: scale 0.5 or less or 2 or more, a shift of one eye distance,
//! in-plane rotation of 90 degrees or more, a mirror image (the tests pin
//! these). The accepted rows are costs, stated and not asserted.
//!
//! Pure functions: no state across frames, no allocation, no lock, no
//! panic, no logging. The landmarks and the pose are read for this frame
//! only; nothing here keeps, writes or compares them.

#[cfg(test)]
mod tests;

use garim_core::{FacePose, FaceTrack, MESH_POINTS, MeshPoint, Observation};

use crate::pose::MIN_EYE_DISTANCE;

/// The mesh points whose mean is the subject's right eye (the image's left
/// for a camera that does not mirror): the corners 33 and 133 and six lid
/// points.
pub(crate) const RIGHT_EYE: [usize; 8] = [33, 133, 160, 159, 158, 144, 145, 153];
/// The subject's left eye: the corners 263 and 362 and six lid points.
pub(crate) const LEFT_EYE: [usize; 8] = [263, 362, 387, 386, 385, 373, 374, 380];
/// The nose tip.
pub(crate) const NOSE_TIP: usize = 1;
/// The corner of the mouth on the subject's right.
pub(crate) const MOUTH_RIGHT: usize = 61;
/// The corner of the mouth on the subject's left.
pub(crate) const MOUTH_LEFT: usize = 291;

/// The nearest the pose's translation may be, in cm: the solver's camera
/// has its near plane at 1 cm, so a face nearer has no ray to speak of.
const MIN_DISTANCE_CM: f32 = 1.0;
/// Below this horizontal length of the unit ray the face is straight above
/// or below the camera and "to the side" has no direction.
const MIN_ACROSS: f32 = 1e-6;
/// Below this length of the forward axis in the plane of the ray and the
/// horizontal across it, the face points nearly straight up or down in the
/// ray's frame and any yaw could be read.
const MIN_FORWARD: f32 = 1e-3;

/// The mean distance in frame pixels between the detector's five points of
/// this frame and the landmarks' matching points, divided by the smaller of
/// the two eye distances: the detector's (between its two eye points) and
/// the landmarks' (between the means of [`RIGHT_EYE`] and [`LEFT_EYE`]).
/// 0 when the two agree, 1 when they lie one eye distance apart on average.
///
/// The pairs, each named from the subject's point of view as the detector
/// and the mesh both name them: the right eye with the mean of
/// [`RIGHT_EYE`], the left eye with the mean of [`LEFT_EYE`], the nose tip
/// with mesh point 1, the right mouth corner with 61 and the left with 291.
/// Only x and y: the detector has no depth. A mean, so one point far off
/// can pass when the other four agree.
///
/// Why the smaller eye distance: a normaliser taken from the landmarks
/// alone is passed by landmarks drawn too large (they bring their own
/// larger scale), one taken from the detector alone by landmarks drawn too
/// small; the smaller of the two refuses both. The detector's box is not
/// read: the box is clipped to the frame, and a cut box would inflate the
/// value of a face at the edge. Eye distances shrink as the head turns, so
/// a turned face reads larger than the same fit seen from the front; the
/// gate's turn limit is that cost.
///
/// `None` when the track has no detection this frame (it is predicted),
/// when an input or an intermediate value is not finite (a landmark that is
/// NaN, infinite or so large that a sum overflows), or when the smaller eye
/// distance is below `MIN_EYE_DISTANCE` (12 px, the pose's own floor,
/// applied here to this function's normaliser). With the pose's floor on
/// the eye corners' distance, the floor a face must clear to be kept is
/// therefore the largest of three distances, the pose's, the detector's and
/// the landmarks', each at least 12 px; the detector's points are whole
/// pixels, so its distance can fall under 12 px while the pose's reads 12
/// to 13 px (the face is then refused, never shown). Pure: no state, no
/// allocation, never panics.
pub fn five_point_error(track: &FaceTrack, landmarks: &[MeshPoint; MESH_POINTS]) -> Option<f32> {
    let (detector, mesh) = paired_points(track, landmarks)?;
    let (d_det, d_lm) = eye_distances_of(&detector, &mesh)?;
    let normaliser = d_det.min(d_lm);
    if normaliser < MIN_EYE_DISTANCE {
        return None;
    }
    let total: f32 = detector
        .iter()
        .zip(&mesh)
        .map(|(a, b)| distance(*a, *b))
        .sum();
    Some(total / detector.len() as f32 / normaliser).filter(|error| error.is_finite())
}

/// The detector's eye distance and the landmarks' (between the means of
/// [`RIGHT_EYE`] and [`LEFT_EYE`]), in frame pixels, as
/// [`five_point_error`] reads them. `None` when the track has no detection
/// this frame or either distance is not finite.
pub(crate) fn eye_distances(
    track: &FaceTrack,
    landmarks: &[MeshPoint; MESH_POINTS],
) -> Option<(f32, f32)> {
    let (detector, mesh) = paired_points(track, landmarks)?;
    eye_distances_of(&detector, &mesh)
}

/// (d_det, d_lm) of two five-point lists in the detector's order, both
/// finite, or `None`.
fn eye_distances_of(detector: &FivePoints, mesh: &FivePoints) -> Option<(f32, f32)> {
    let d_det = distance(detector[0], detector[1]);
    let d_lm = distance(mesh[0], mesh[1]);
    (d_det.is_finite() && d_lm.is_finite()).then_some((d_det, d_lm))
}

/// Five points in frame pixels in the detector's order: right eye, left
/// eye, nose tip, right and left mouth corners.
type FivePoints = [[f32; 2]; 5];

/// The detector's five points of this frame (whole pixels, taken to `f32`
/// without an integer difference that could overflow) and the landmarks'
/// matching five, both in the detector's order: right eye, left eye, nose
/// tip, right and left mouth corners. `None` without a detection.
fn paired_points(
    track: &FaceTrack,
    landmarks: &[MeshPoint; MESH_POINTS],
) -> Option<(FivePoints, FivePoints)> {
    let Observation::Detected(d) = track.observation() else {
        return None;
    };
    let at = |p: garim_core::LandmarkPoint| [p.x as f32, p.y as f32];
    let detector = [
        d.right_eye,
        d.left_eye,
        d.nose_tip,
        d.mouth_right,
        d.mouth_left,
    ]
    .map(at);
    let mesh = [
        mean_of(landmarks, &RIGHT_EYE)?,
        mean_of(landmarks, &LEFT_EYE)?,
        mean_of(landmarks, &[NOSE_TIP])?,
        mean_of(landmarks, &[MOUTH_RIGHT])?,
        mean_of(landmarks, &[MOUTH_LEFT])?,
    ];
    Some((detector, mesh))
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The mean x and y of the landmarks `ids`. `None` for an id outside the
/// mesh, which the constant lists never hold (a test checks).
pub(crate) fn mean_of(landmarks: &[MeshPoint; MESH_POINTS], ids: &[usize]) -> Option<[f32; 2]> {
    let (mut x, mut y) = (0.0_f32, 0.0_f32);
    for &id in ids {
        let point = landmarks.get(id)?;
        x += point.x;
        y += point.y;
    }
    let n = ids.len() as f32;
    Some([x / n, y / n])
}

/// The head's turn to the side, in degrees, taken against the ray from the
/// face to the camera rather than against the camera's axis: 0 for a face
/// that looks at the camera wherever it sits in the picture, because the
/// landmark model sees the face along that ray. Positive when the nose
/// turns to the picture's right (the subject's left), as the pose fixtures'
/// yaw; in (-180, 180].
///
/// With the pose's camera frame (x right, y up, z towards the viewer) and
/// the canonical face looking along +z: the forward axis f is the rotation
/// applied to +z, the ray c points from the face to the camera (-t / |t|),
/// h is the horizontal unit vector across the ray (up x c, normalised), and
/// the yaw is atan2(f . h, f . c). Pitch and roll do not change it.
///
/// `None` when the translation is shorter than 1 cm, when the ray is
/// vertical (the face straight above or below the camera), when the
/// forward axis points nearly straight up or down in the ray's frame
/// (a raised chin would otherwise read any yaw), or when the result is not
/// finite. Pure: no state, no allocation, never panics.
pub fn yaw_against_ray(pose: &FacePose) -> Option<f32> {
    let [tx, ty, tz] = pose.translation_cm();
    let distance = tx.hypot(ty).hypot(tz);
    // Here and below, a NaN compares false and is refused.
    let far_enough = distance >= MIN_DISTANCE_CM;
    if !far_enough {
        return None;
    }
    let ray = [-tx / distance, -ty / distance, -tz / distance];
    let across = ray[0].hypot(ray[2]);
    let to_the_side = across >= MIN_ACROSS;
    if !to_the_side {
        return None;
    }
    let horizontal = [ray[2] / across, 0.0, -ray[0] / across];
    let r = pose.rotation();
    let forward = [r[0][2], r[1][2], r[2][2]];
    let side = dot(forward, horizontal);
    let toward = dot(forward, ray);
    let level_enough = side.hypot(toward) >= MIN_FORWARD;
    if !level_enough {
        return None;
    }
    Some(side.atan2(toward).to_degrees()).filter(|yaw| yaw.is_finite())
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
