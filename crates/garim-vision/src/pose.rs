// SPDX-License-Identifier: GPL-3.0-or-later
//
// Adapted from MediaPipe, `mediapipe/modules/face_geometry/libs/geometry_pipeline.cc`
// (`PerspectiveCameraFrustum`, `ScreenToMetricSpaceConverter::Convert` and
// its helpers, `IsScreenLandmarkListTooCompact`),
// `mediapipe/modules/face_geometry/libs/procrustes_solver.cc`
// (`FloatPrecisionProcrustesSolver`) and
// `mediapipe/tasks/cc/vision/face_geometry/face_geometry_from_landmarks_graph.cc`
// (the default camera: 63 degrees vertical field of view, near plane at
// 1 cm), https://github.com/google-ai-edge/mediapipe
// at commit dd1d0716a979cc3c94803df6c65c0cde3c53726e, under this notice:
//
//   Copyright 2020 The MediaPipe Authors.
//
//   Licensed under the Apache License, Version 2.0 (the "License");
//   you may not use this file except in compliance with the License.
//   You may obtain a copy of the License at
//
//        http://www.apache.org/licenses/LICENSE-2.0
//
//   Unless required by applicable law or agreed to in writing, software
//   distributed under the License is distributed on an "AS IS" BASIS,
//   WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//   See the License for the specific language governing permissions and
//   limitations under the License.
//
// Changed from the original: written in Rust, in `f32` with basic
// operations only (no trigonometry; tan(31.5 degrees) is a literal), with
// Garim's own 3x3 SVD (`pose/svd.rs`) in place of Eigen's; landmarks come
// in frame pixels and are normalised here; only the 33 weighted points
// enter the Procrustes solve (the other 435 carry weight 0 there); the
// camera is MediaPipe's default (63 degrees, near 1 cm) and the input
// source FACE_LANDMARK_PIPELINE, so the z rewrite of the face-detection
// source is left out; a face whose eye corners are closer than 12 px is
// refused before the fit; no metric landmarks are returned; every failure
// is an error for that face, including the compact face MediaPipe skips.
// Added (Garim's own code, `pose/refine.rs`): the reprojection refinement
// after the fit.

//! The head pose of one face from its 478 landmarks: MediaPipe's face
//! geometry (a weighted orthogonal Procrustes fit after a two-pass metric
//! unprojection), then three Gauss-Newton steps on the picture
//! ([`refine`]).
//!
//! Pure functions: no state across frames, no allocation, no lock, no
//! panic. The landmarks are used for this frame only and never logged.

mod canonical;
mod refine;
mod svd;
#[cfg(test)]
mod tests;

use garim_core::{FacePose, FrameSize, MESH_POINTS, MeshPoint};

use canonical::{COUNT, IDS, VERTICES, WEIGHTS};

type Mat3 = [[f32; 3]; 3];
type Vec3 = [f32; 3];
/// One value per fitted point, in the order of [`IDS`].
type Points = [Vec3; COUNT];

/// MediaPipe's default camera (`face_geometry_from_landmarks_graph.cc`):
/// the near plane at 1 cm ...
const NEAR: f32 = garim_core::CAMERA_NEAR_CM;
/// ... and a vertical field of view of 63 degrees: tan(31.5 degrees) as
/// MediaPipe computes it in `f32`, so no trigonometry runs here. Both are
/// stated once in `garim-core`, where the mask's drawing reads them too
/// (ADR-0024).
const TAN_HALF_FOV: f32 = garim_core::CAMERA_TAN_HALF_FOV;
/// MediaPipe's `kAbsoluteErrorEps` (`procrustes_solver.cc`).
const EPSILON: f32 = 1e-9;
/// MediaPipe's `kIsScreenLandmarkListTooCompactThreshold`, in normalised
/// coordinates.
const COMPACT: f32 = 1e-3;
/// The face mesh's points; the ten iris points after them are not part of
/// the geometry.
const MESH_ONLY: usize = 468;
/// The smallest distance, in frame pixels, between the two eye-corner
/// midpoints for which a pose is fitted. Measured with the real landmark
/// model on faces scaled down to 6 px: the pose's 90th-percentile drift
/// stays under 10 degrees down to 10 px; 12 is 1.2 times that.
pub(crate) const MIN_EYE_DISTANCE: f32 = 12.0;
/// The eye corners: the subject's right eye (33 outer, 133 inner), then the
/// left (362 inner, 263 outer). Not the iris centres, which move with the
/// gaze.
const EYE_CORNERS: [usize; 4] = [33, 133, 362, 263];

/// Why no pose was fitted to one face's landmarks. Every variant is a
/// failure for that face only: the caller covers the face by other means.
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoseError {
    /// A landmark coordinate is NaN or infinite (any of the 478, weighted or
    /// not).
    #[error("a landmark is not finite")]
    NonFiniteLandmark,
    /// The landmarks lie within MediaPipe's compactness bound (1e-3 of the
    /// frame): no face to fit.
    #[error("the landmarks are too compact")]
    TooCompact,
    /// The eye corners are closer than 12 px; one of MediaPipe's epsilon
    /// checks failed (design matrix norm, scale); the refinement failed (a
    /// point at or behind the near plane, a Cholesky pivot not positive, a
    /// rotation more than 60 degrees from the fit's); or the result is not
    /// finite.
    #[error("the pose is degenerate")]
    Degenerate,
}

/// A rotation, a scale and a translation: the fitted point `p` of the
/// canonical model is at `scale * rotation * p + translation`.
#[derive(Clone, Copy)]
struct Similarity {
    rotation: Mat3,
    scale: f32,
    translation: Vec3,
}

/// The head pose that best maps the canonical face model onto these
/// landmarks: MediaPipe's weighted orthogonal Procrustes after its two-pass
/// metric unprojection, then the reprojection refinement (three Gauss-Newton
/// steps on the picture, the scale kept).
///
/// `landmarks` are in frame pixels of a frame of `size` ([`MeshPoint`]).
/// Pure: no state, no allocation, no lock, never panics.
///
/// `Ok` is not a judgement that the landmarks are a plausible face: many
/// random point clouds, and a mirrored face at a small yaw, fit without an
/// error, and when the weighted targets are collinear the rotation is valid
/// but arbitrary about one axis, as with MediaPipe. The caller's check of
/// the placement decides whether a mask may be drawn by this pose.
///
/// Fails with [`PoseError::NonFiniteLandmark`] when any coordinate is not
/// finite, [`PoseError::Degenerate`] when the eye corners are closer than
/// 12 px or their distance is not finite ([`eye_distance_px`]) or a check of
/// the fit or the refinement fails, and [`PoseError::TooCompact`] when the
/// face is a point. An `Err` is about this one face: it gets no mask and
/// must still be covered by other means (blurred, or the picture stands;
/// ADR-0024). It is not a hot-path error that sends the neutral frame, and
/// it is never a reason to send the face uncovered.
pub fn face_pose(
    landmarks: &[MeshPoint; MESH_POINTS],
    size: FrameSize,
) -> Result<FacePose, PoseError> {
    let finite = landmarks
        .iter()
        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
    if !finite {
        return Err(PoseError::NonFiniteLandmark);
    }
    match eye_distance_px(landmarks) {
        Some(distance) if distance >= MIN_EYE_DISTANCE => {}
        _ => return Err(PoseError::Degenerate),
    }
    if is_too_compact(landmarks, size) {
        return Err(PoseError::TooCompact);
    }
    let screen = Screen::new(landmarks, size);
    let fitted = procrustes(&screen)?;
    let refined = refine::refine_on_picture(&fitted, &screen.points)?;
    FacePose::new(refined.rotation, refined.translation, refined.scale).ok_or(PoseError::Degenerate)
}

/// The distance in frame pixels between the midpoint of the subject's right
/// eye corners (landmarks 33 and 133) and that of the left (362 and 263),
/// the face's size for [`face_pose`]'s 12 px bound. The corners, not the
/// iris centres, because the irises move with the gaze. The landmarks are
/// already in frame pixels on both axes, so nothing is scaled.
///
/// `None` when the x or y of any of the four corners, or the result, is not
/// finite, so that no caller can read a failure as a large face.
pub fn eye_distance_px(landmarks: &[MeshPoint; MESH_POINTS]) -> Option<f32> {
    let [a, b, c, d] = EYE_CORNERS.map(|i| landmarks[i]);
    if ![a, b, c, d]
        .iter()
        .all(|p| p.x.is_finite() && p.y.is_finite())
    {
        return None;
    }
    let dx = (c.x + d.x) / 2.0 - (a.x + b.x) / 2.0;
    let dy = (c.y + d.y) / 2.0 - (a.y + b.y) / 2.0;
    Some((dx * dx + dy * dy).sqrt()).filter(|distance| distance.is_finite())
}

/// MediaPipe's compactness check (`geometry_pipeline.cc:370-389`) on the 468
/// mesh points: a running mean of x / width and y / height, then whether
/// every point lies within [`COMPACT`] of it.
fn is_too_compact(landmarks: &[MeshPoint; MESH_POINTS], size: FrameSize) -> bool {
    let (width, height) = (size.width() as f32, size.height() as f32);
    let (mut mean_x, mut mean_y) = (0.0_f32, 0.0_f32);
    for (i, p) in landmarks[..MESH_ONLY].iter().enumerate() {
        mean_x += (p.x / width - mean_x) / (i + 1) as f32;
        mean_y += (p.y / height - mean_y) / (i + 1) as f32;
    }
    let mut max_squared = 0.0_f32;
    for p in &landmarks[..MESH_ONLY] {
        let (dx, dy) = (p.x / width - mean_x, p.y / height - mean_y);
        max_squared = max_squared.max(dx * dx + dy * dy);
    }
    max_squared.sqrt() <= COMPACT
}

/// The fitted points on the near plane (`ProjectXY`: y flipped, x and y
/// scaled into the frustum, z scaled by the plane's width) and the mean z of
/// all 468 mesh points so projected.
struct Screen {
    points: Points,
    depth_offset: f32,
}

impl Screen {
    fn new(landmarks: &[MeshPoint; MESH_POINTS], size: FrameSize) -> Self {
        let (width, height) = (size.width() as f32, size.height() as f32);
        let near_height = 2.0 * NEAR * TAN_HALF_FOV;
        let near_width = (width * near_height) / height;
        let (left, bottom) = (-0.5 * near_width, -0.5 * near_height);
        let project = |p: &MeshPoint| {
            [
                (p.x / width) * near_width + left,
                (1.0 - p.y / height) * near_height + bottom,
                (p.z / width) * near_width,
            ]
        };
        let mut depth_sum = 0.0_f32;
        for p in &landmarks[..MESH_ONLY] {
            depth_sum += project(p)[2];
        }
        Screen {
            points: IDS.map(|i| project(&landmarks[i])),
            depth_offset: depth_sum / MESH_ONLY as f32,
        }
    }
}

/// MediaPipe's `Convert`: a first scale from the projected points with their
/// handedness flipped, a second from the points unprojected with it, and the
/// pose from the points unprojected with both.
fn procrustes(screen: &Screen) -> Result<Similarity, PoseError> {
    let first = column_norm(&solve(&screen.points.map(|[x, y, z]| [x, y, -z]))?);
    checked_scale(first)?;
    let second = column_norm(&solve(&unprojected(screen, first))?);
    let total = checked_scale(first * second)?;
    solve(&unprojected(screen, total))
}

/// `MoveAndRescaleZ`, `UnprojectXY` and `ChangeHandedness`.
fn unprojected(screen: &Screen, scale: f32) -> Points {
    screen.points.map(|[x, y, z]| {
        let depth = (z - screen.depth_offset + NEAR) / scale;
        [x * depth / NEAR, y * depth / NEAR, -depth]
    })
}

/// The norm of the first column of `scale * rotation`: MediaPipe's
/// `EstimateScale`.
fn column_norm(fit: &Similarity) -> f32 {
    let c = fit.rotation.map(|row| fit.scale * row[0]);
    (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt()
}

/// A scale to divide by: finite and above MediaPipe's epsilon.
fn checked_scale(scale: f32) -> Result<f32, PoseError> {
    if scale > EPSILON && scale.is_finite() {
        Ok(scale)
    } else {
        Err(PoseError::Degenerate)
    }
}

/// The canonical points weighted by the square roots of their weights:
/// what the Procrustes solve needs of the constants.
struct Sources {
    sqrt_weights: [f32; COUNT],
    total_weight: f32,
    weighted: Points,
    centred: Points,
}

impl Sources {
    fn new() -> Self {
        let sqrt_weights = WEIGHTS.map(f32::sqrt);
        let mut total_weight = 0.0_f32;
        let mut moment = [0.0_f32; 3];
        let weighted: Points = std::array::from_fn(|k| VERTICES[k].map(|c| c * sqrt_weights[k]));
        for k in 0..COUNT {
            total_weight += sqrt_weights[k] * sqrt_weights[k];
            for i in 0..3 {
                moment[i] += weighted[k][i] * sqrt_weights[k];
            }
        }
        let centre = moment.map(|m| m / total_weight);
        let centred = std::array::from_fn(|k| {
            [0, 1, 2].map(|i| weighted[k][i] - centre[i] * sqrt_weights[k])
        });
        Sources {
            sqrt_weights,
            total_weight,
            weighted,
            centred,
        }
    }
}

/// MediaPipe's weighted orthogonal Procrustes
/// (`InternalSolveWeightedOrthogonalProblem`): the similarity that best maps
/// the canonical points onto `targets` under the weights. Fails with
/// `Degenerate` when the design matrix's norm or the scale is not above
/// [`EPSILON`] (MediaPipe's checks at `:208` and `:252`; its checks of the
/// total weight and of the scale's denominator depend on the constants only
/// and are a unit test).
fn solve(targets: &Points) -> Result<Similarity, PoseError> {
    let sources = Sources::new();
    let weighted_targets: Points =
        std::array::from_fn(|k| targets[k].map(|c| c * sources.sqrt_weights[k]));
    let design = design_matrix(&weighted_targets, &sources.centred);
    let norm = design.iter().flatten().map(|x| x * x).sum::<f32>().sqrt();
    // Here and below, a NaN compares false and is refused.
    let large_enough = norm > EPSILON;
    if !large_enough {
        return Err(PoseError::Degenerate);
    }
    let rotation = svd::nearest_rotation(design);
    let (mut numerator, mut denominator) = (0.0_f32, 0.0_f32);
    for k in 0..COUNT {
        numerator += dot(times(&rotation, sources.centred[k]), weighted_targets[k]);
        denominator += dot(sources.centred[k], sources.weighted[k]);
    }
    let scale = numerator / denominator;
    let large_enough = scale > EPSILON;
    if !large_enough {
        return Err(PoseError::Degenerate);
    }
    let mut sum = [0.0_f32; 3];
    for k in 0..COUNT {
        let moved = times(&rotation, sources.weighted[k]);
        for i in 0..3 {
            sum[i] += (weighted_targets[k][i] - scale * moved[i]) * sources.sqrt_weights[k];
        }
    }
    let translation = sum.map(|s| s / sources.total_weight);
    Ok(Similarity {
        rotation,
        scale,
        translation,
    })
}

/// `weighted_targets * centred_weighted_sourcesᵀ`: MediaPipe's transposed
/// left-hand side of (51) in Akca (2003).
fn design_matrix(weighted_targets: &Points, centred_sources: &Points) -> Mat3 {
    let mut design = [[0.0_f32; 3]; 3];
    for k in 0..COUNT {
        for i in 0..3 {
            for j in 0..3 {
                design[i][j] += weighted_targets[k][i] * centred_sources[k][j];
            }
        }
    }
    design
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `m * x`.
fn times(m: &Mat3, x: Vec3) -> Vec3 {
    m.map(|row| dot(row, x))
}
