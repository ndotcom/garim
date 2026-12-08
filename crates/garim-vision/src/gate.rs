// SPDX-License-Identifier: GPL-3.0-or-later
//! The mask-ready gate ([`mask_ready`]) and the two measures it is built
//! from (ADR-0004's amendment, "Decided on 2026-12-05": the stand-in for
//! the trust check until the mask's outline exists): how far the
//! landmarks' eyes, nose tip and mouth corners lie from the detector's own
//! five points, and how far the head is turned against the ray from the
//! camera to the face. The gate adds a size floor on the first measure's
//! own normaliser and a stricter band for putting a mask on than for
//! keeping one.
//!
//! How the gate behaves where it is weak, as measured on held-out clips
//! (whether each is an accepted cost is for the mask's own ADR to say):
//! - A head bowed far forward or thrown far back can pass with the
//!   landmarks slid off the face: the pose follows the landmarks, so
//!   neither measure sees it, and the mask can sit on the forehead.
//! - A sculpted or drawn face that both models take for a face passes, and
//!   gets a mask; so does a picture with no face that both models take for
//!   one.
//! - Where blur, darkness, motion blur or something in front of the face
//!   hides the nose and mouth, the gate cannot know that the mask covers
//!   them, and may pass.
//! - Heavy blur makes it refuse masks that would have been good: the face
//!   is blurred instead.
//! - A face cut by the frame's edge may keep a mask and not start one: its
//!   mouth corners are guessed by both models, which raises the error.
//! - A still face whose smaller eye distance lies between 16 and 17.94 px
//!   keeps a mask it has and never starts one.
//! - A real face whose detector's score stays between 0.6 and 0.84 keeps
//!   a mask it has and does not start one: it is blurred, or the picture
//!   stands. Large, near faces can score lower than small ones
//!   (`tests/detector.rs` records a 400 px face at 0.81); in the
//!   measurement of 2026-12-08 at most four of 92 starts on detections
//!   wider than 120 px scored below 0.84.
//! - A face whose pose reads beyond 38.44 degrees starts no mask and beyond
//!   45 keeps none; of the frames masked under turn bounds of 55 / 48.44
//!   between 38 and 55 degrees of read yaw, about half lose the mask.
//! - A deeply turned face whose pose reads under the keep bound passes.
//! - It does not test whether the nose and mouth lie under the mask: that
//!   trust test is `garim-render`'s `MaskShape::covers` (ADR-0025 section
//!   4), for `garim-app`'s product gate to compose with this one. It asks
//!   whether the detector's nose point and two mouth-corner points of this
//!   frame each lie in a pixel that the mask, placed by the pose fitted to
//!   the landmarks, covers fully. Neither gate checks the eyes (the
//!   maintainer, 2026-12-07); what the trust test does not see is listed on
//!   `MaskShape::covers`.
//!
//! What the five-point measure does not see (ADR-0004's amendment;
//! ADR-0025 does not restate it). Synthetic misplacements of the landmarks against the
//! detector's points on good frames of the in-sample study, and the share
//! of those frames the stand-in still accepts, frontal / turned (measured
//! with the turn bounds of 55 / 48.44):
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
//! | the two eye lists alone swapped (nose and mouth in place) | reads 0.40 on the synthetic frontal face: kept, not started |
//!
//! Refused: scale 0.5 or less or 2 or more, a shift of one eye distance,
//! in-plane rotation of 90 degrees or more, a full mirror image (the tests
//! pin these). The accepted rows are stated, not asserted.
//!
//! Pure functions: no state across frames, no allocation, no lock, no
//! panic, no logging. The landmarks and the pose are read for this frame
//! only; nothing here keeps, writes or compares them.

#[cfg(test)]
mod tests;

use garim_core::{FacePose, FaceTrack, FrameSize, MESH_POINTS, MeshPoint, Observation};

use crate::pose::MIN_EYE_DISTANCE;

/// Whether a mask placed from this frame's landmarks may stay on a face
/// (`ready`), and whether it may be put on one (`ready_to_start`, the
/// stricter: `ready_to_start` implies `ready`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Readiness {
    /// The mask may stay on this face.
    pub ready: bool,
    /// The mask may be put on this face.
    pub ready_to_start: bool,
}

/// Whether a mask placed from this frame's `landmarks` may stay on the face
/// of `track`, and whether it may be put on it, in a frame of `size`.
///
/// For a face that HAS landmarks this frame (the follower's
/// `Followed::Landmarks`): presence is the caller's contract. The follower
/// zeroes the points of a face it did not find, and zeroed points are not
/// ready.
///
/// `ready` needs all of: a detection on the track this frame with a score
/// of at least 0.6; a pose (`face_pose` succeeds, which needs 12 px
/// between the eye corners); the smaller of the detector's and the
/// landmarks' eye distances at least 16 px (the size floor); the
/// five-point error at most 0.4845; the yaw against the ray at most 45
/// degrees either way. `ready_to_start` needs `ready` and, stricter: a
/// detector's score of at least 0.84, the pose's eye distance at least
/// 13.5 px, the smaller eye distance at least 17.94 px, the error at most
/// 0.283 and the yaw at most 38.44 degrees.
///
/// A measure that cannot be had, or is not finite, fails its term: every
/// comparison is written `matches!(m, Some(v) if v.is_finite() && ...)`.
/// Never an error: a face that is not ready is drawn blurred, which is a
/// cover, not a hot-path failure. Pure: no state across frames (the same
/// arguments give the same answer whatever was asked before), no
/// allocation, no logging, never panics. Costs one `face_pose`.
pub fn mask_ready(
    track: &FaceTrack,
    landmarks: &[MeshPoint; MESH_POINTS],
    size: FrameSize,
) -> Readiness {
    let detected = matches!(track.observation(), Observation::Detected(_));
    verdict(Measures {
        score: detected.then_some(track.score()),
        pose_eye_distance: crate::eye_distance_px(landmarks),
        smaller_eye_distance: eye_distances(track, landmarks).map(|(d, l)| d.min(l)),
        error: five_point_error(track, landmarks),
        yaw: crate::face_pose(landmarks, size)
            .ok()
            .and_then(|pose| yaw_against_ray(&pose)),
    })
}

/// The five numbers [`mask_ready`] decides on, each `None` where it could
/// not be had (`score` for a predicted track, `yaw` for a failed pose).
#[derive(Clone, Copy)]
pub(crate) struct Measures {
    /// The detector's score of this frame.
    pub(crate) score: Option<f32>,
    /// [`crate::eye_distance_px`]: the pose's eye-corner distance.
    pub(crate) pose_eye_distance: Option<f32>,
    /// The smaller of [`eye_distances`]' two: the five-point error's own
    /// normaliser (n in the rules below).
    pub(crate) smaller_eye_distance: Option<f32>,
    /// [`five_point_error`].
    pub(crate) error: Option<f32>,
    /// [`yaw_against_ray`], signed.
    pub(crate) yaw: Option<f32>,
}

/// The gate's form on its measures: keep = score, pose, n >= `N_FLOOR`,
/// error <= `FM_KEEP`, |yaw| <= `YAW_KEEP`; start = keep, score >=
/// `SCORE_START` and the stricter bounds.
pub(crate) fn verdict(m: Measures) -> Readiness {
    let yaw = m.yaw.map(f32::abs);
    let ready = at_least(m.score, SCORE_MIN)
        && at_least(m.pose_eye_distance, MIN_EYE_DISTANCE)
        && at_least(m.smaller_eye_distance, N_FLOOR)
        && at_most(m.error, FM_KEEP)
        && at_most(yaw, YAW_KEEP);
    let ready_to_start = ready
        && at_least(m.score, SCORE_START)
        && at_least(m.pose_eye_distance, EYE_START)
        && at_least(m.smaller_eye_distance, N_START)
        && at_most(m.error, FM_START)
        && at_most(yaw, YAW_START);
    Readiness {
        ready,
        ready_to_start,
    }
}

fn at_least(measure: Option<f32>, bound: f32) -> bool {
    matches!(measure, Some(v) if v.is_finite() && v >= bound)
}

fn at_most(measure: Option<f32>, bound: f32) -> bool {
    matches!(measure, Some(v) if v.is_finite() && v <= bound)
}

// The bounds. `FM_KEEP`, `FM_START`, `N_START` and the step between the two
// turn bounds come from the rules of slice S5's measurement (issue #406;
// summarised in ADR-0004's amendment), named (a) to (g) below, applied to
// the product's own measures on the in-sample clips. Each other bound's doc
// says where it came from. The two turn bounds are set where the pose
// could no longer be trusted on recorded faces. The values are recorded in
// ADR-0004's amendments (the gate's values, and the start score of
// 2026-12-08), to which ADR-0025 points.

/// Keep: the detector's score a face needs for its mask to STAY (part of
/// the gate's base from the first form of the rules; not refitted by
/// them).
pub(crate) const SCORE_MIN: f32 = 0.6;
/// Start: the detector's score a face needs for a mask to START. With one
/// bound of 0.6 for keeping and starting, a mask started on detections
/// that were not faces (a toy helmet, a deeply bowed head, a dark shape
/// behind a person). 0.84 is the lowest of the measured candidates at or
/// above which none of the looked-at non-face detections could start
/// (their highest start-eligible scores: 0.816, 0.798, 0.601, 0.824).
/// Measured 2026-12-08; ADR-0004's amendment of that day.
pub(crate) const SCORE_START: f32 = 0.84;
/// Keep: the largest five-point error. Rule (a): the smallest error among
/// refused frames turned no more than 55 degrees (the turn bound of that
/// measurement), less the largest per-size
/// 95th percentile of the error's frame-to-frame change on still faces at
/// or above the size floor (pooled over each size's runs). Decided by a
/// three-quarter face in motion whose nose and mouth ran ahead of the
/// landmarks.
pub(crate) const FM_KEEP: f32 = 0.4845;
/// Start: the largest five-point error. Rule (d): `FM_KEEP` less the
/// largest peak-to-peak of the error over one still run at or above the
/// size floor. Decided by a still run of a photographed face held to the
/// camera, downscaled to 20 px between the eyes.
pub(crate) const FM_START: f32 = 0.283;
/// Keep: the largest turn against the ray that the pose READS, in degrees.
/// The reading is not the head's true turn: on six turntable recordings
/// the pose read about 4 to 10 degrees above a time-based turn at 40 to 55
/// degrees, and up to 12 on small faces, so a mask is kept to about 36 to
/// 41 degrees of true turn there;
/// on one small webcam face the pose read a deep turn as a moderate one
/// before its reading collapsed.
///
/// Why 45: on two recorded people the mask was drawn short of the nose on
/// faces the pose read mostly between 39 and 55 degrees, and with this
/// bound (and
/// `YAW_START`) no such frame was shown in replays of both through the
/// whole pipeline at three detector delays. 45 is the smallest accepted
/// yaw of the stretch where the first such frame was found (45.48),
/// rounded down; the yaw's own frame-to-frame noise is several degrees.
///
/// What it costs: on ten recordings of people turning slowly towards
/// profile, of the 785 frames masked between 38 and 55 degrees of read yaw
/// under turn bounds of 55 / 48.44, 372 stay masked, and a face that stays
/// turned past the bound is blurred. What it leaves: some frames the pose
/// reads at 39 to 44 degrees on those two people have the nose uncovered by
/// the mask and are still kept if a mask is carried into them; such a frame
/// is then drawn so and may stand; and one such frame at a read yaw of
/// 28.9, which no turn bound reaches.
pub(crate) const YAW_KEEP: f32 = 45.0;
/// Start: the largest turn against the ray that the pose reads, in
/// degrees. Rule (d)'s fallback: `YAW_KEEP` less 6.56, the largest
/// frame-to-frame change of the yaw among the slowest fifth of frame pairs
/// turned beyond 45 degrees (no still turned stretch existed), measured
/// there and not again at this bound. On the turntable recordings a mask
/// can start to about 32 to 35 degrees of true turn.
pub(crate) const YAW_START: f32 = 38.44;
/// Start: the pose's eye-corner distance, in pixels. Not measured by the
/// rules: the start size of the cover policy's design and ADR-0004
/// (rule 20), kept beside the size floor. While the floor on the smaller
/// eye distance is 16 px it cannot bind, unless the pose's eye-corner
/// distance is much smaller than both eye distances the error reads.
pub(crate) const EYE_START: f32 = 13.5;
/// Keep: the smallest of the two eye distances the error divides by, in
/// pixels (the size floor). Rule (f) gave 15, the smallest downscaled size
/// at which the start rule held. At 15 and at 16 every other bound is the
/// same and only the start size differs (19.33 at 15, 17.94 at 16). 16 was
/// chosen from a held-out measurement on clips of other people, where it
/// started masks on slightly more frontal faces, and sooner (start share
/// 0.955 against 0.947), at the cost of 0.4 % against 0.27 % of frontal
/// frames under the floor; decided by the coordinator under the
/// maintainer's delegation of 2026-12-06, to be recorded in ADR-0004's
/// rule 20. Below the floor the detector's five points are too coarse for
/// the error to tell a right mask from a wrong one.
pub(crate) const N_FLOOR: f32 = 16.0;
/// Start: the smallest of the two eye distances, in pixels. Rule (g):
/// `N_FLOOR` plus the largest peak-to-peak of that distance over whole
/// still tracks whose median lies within 4 px above the floor. Decided by
/// a still face downscaled to 20 px whose detector eye points stepped
/// between frames.
pub(crate) const N_START: f32 = 17.94;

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
