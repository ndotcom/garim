// SPDX-License-Identifier: GPL-3.0-or-later
//! The reprojection refinement after MediaPipe's fit: three Gauss-Newton
//! steps that move the fitted pose until the 33 weighted canonical points,
//! projected through MediaPipe's camera, land on the landmarks in the
//! picture. The scale stays the fit's.
//!
//! Why: MediaPipe's fit adds the landmark model's depth along the camera's
//! optical axis, while that depth runs about along the line of sight to the
//! face, so a face away from the picture's centre gets a wrong rotation
//! (about 0.6 times its angle off the axis; reported upstream and closed
//! unfixed: <https://github.com/google-ai-edge/mediapipe/issues/4759>,
//! <https://github.com/google-ai-edge/mediapipe/issues/1895>). The picture's
//! x and y do not carry that error; the refinement fits them and keeps the
//! fit's depth only as its start.
//!
//! The step is the standard reprojection refinement from a starting pose,
//! undamped and applied on the left as OpenCV's `solvePnPRefineVVS` does it
//! (OpenCV 4.10.0, `modules/calib3d/src/solvepnp.cpp`); the fixed count
//! with no convergence test follows PTAM's tracker (ten fixed Gauss-Newton
//! steps, `Src/Tracker.cc`) and ORB-SLAM's `PoseOptimization`. Three steps
//! reach the ten-step result within 0.68 degrees on every measured set and
//! bound the cost per face. No code is copied from either.
//!
//! Garim's own code. `f32`, with `+ - * /` and `sqrt` only.

use super::canonical::{COUNT, VERTICES, WEIGHTS};
use super::{Mat3, NEAR, Points, PoseError, Similarity, Vec3, times};

/// Gauss-Newton steps taken.
const STEPS: usize = 3;
/// The refined rotation must lie within 60 degrees of the fit's:
/// `trace(R_fitᵀ R) >= 1 + 2 cos 60°`. A correct refinement was measured
/// to move at most 41.6 degrees at 16:9 and 47.8 at 21:9 on exact inputs
/// with the whole face in the frame, and 29.9 on real landmarks; a negated
/// or mirrored depth moves it about 68. No precedent bounds a refined
/// rotation against its start (the nearest, VINS-Mono's
/// `failureDetection`, bounds a translation jump); the bound is Garim's
/// own, from those measurements.
const MIN_TRACE: f32 = 2.0;

type Vec6 = [f32; 6];
type Mat6 = [[f32; 6]; 6];

/// `start` refined by [`STEPS`] steps against `observed`, the fitted points
/// on the near plane (their x and y; z is not used). Fails with
/// `Degenerate` when a point is at or behind the near plane before a step or
/// after it, a residual or a step is not finite, the normal matrix has a
/// pivot that is not positive, or the result is more than 60 degrees from
/// `start`. There is no fallback to `start`.
pub(super) fn refine_on_picture(
    start: &Similarity,
    observed: &Points,
) -> Result<Similarity, PoseError> {
    let refined = refine_steps(start, observed, STEPS)?;
    if within_guard(&start.rotation, &refined.rotation) {
        Ok(refined)
    } else {
        Err(PoseError::Degenerate)
    }
}

/// `steps` plain Gauss-Newton steps with no guard on the result.
pub(super) fn refine_steps(
    start: &Similarity,
    observed: &Points,
    steps: usize,
) -> Result<Similarity, PoseError> {
    let mut pose = *start;
    for step in 0..=steps {
        let (normal, gradient) = normal_equations(&pose, observed)?;
        if step == steps {
            break;
        }
        let x = cholesky6(&normal, &gradient.map(|g| -g)).ok_or(PoseError::Degenerate)?;
        if !x.iter().all(|v| v.is_finite()) {
            return Err(PoseError::Degenerate);
        }
        pose.rotation = multiply(&increment([x[0], x[1], x[2]]), &pose.rotation);
        pose.translation = [0, 1, 2].map(|i| pose.translation[i] + x[3 + i]);
    }
    Ok(pose)
}

/// `trace(fittedᵀ refined) >= 2`; NaN fails.
fn within_guard(fitted: &Mat3, refined: &Mat3) -> bool {
    let mut trace = 0.0_f32;
    for i in 0..3 {
        for j in 0..3 {
            trace += fitted[i][j] * refined[i][j];
        }
    }
    trace >= MIN_TRACE
}

/// Whether a point of the camera frame (looking down -z) lies beyond the
/// near plane; NaN fails.
fn in_front(p: Vec3) -> bool {
    -p[2] > NEAR
}

/// The weighted normal matrix `Σ w JᵀJ` and gradient `Σ w Jᵀr` of the
/// near-plane residuals at `pose`, with the analytic 2x6 Jacobian of each
/// point for a left rotation increment and the translation. Fails when a
/// point is not in front of the near plane or a residual is not finite.
fn normal_equations(pose: &Similarity, observed: &Points) -> Result<(Mat6, Vec6), PoseError> {
    let mut normal = [[0.0_f32; 6]; 6];
    let mut gradient = [0.0_f32; 6];
    for k in 0..COUNT {
        let a = times(&pose.rotation, VERTICES[k]).map(|c| c * pose.scale);
        let p = [0, 1, 2].map(|i| a[i] + pose.translation[i]);
        if !in_front(p) {
            return Err(PoseError::Degenerate);
        }
        let iz = 1.0 / p[2];
        let ru = -NEAR * p[0] * iz - observed[k][0];
        let rv = -NEAR * p[1] * iz - observed[k][1];
        if !(ru.is_finite() && rv.is_finite()) {
            return Err(PoseError::Degenerate);
        }
        let gu = [-NEAR * iz, 0.0, NEAR * p[0] * iz * iz];
        let gv = [0.0, -NEAR * iz, NEAR * p[1] * iz * iz];
        let ju = jacobian_row(a, gu);
        let jv = jacobian_row(a, gv);
        let w = WEIGHTS[k];
        for i in 0..6 {
            for j in 0..6 {
                normal[i][j] += w * (ju[i] * ju[j] + jv[i] * jv[j]);
            }
            gradient[i] += w * (ju[i] * ru + jv[i] * rv);
        }
    }
    Ok((normal, gradient))
}

/// The derivative of one projected coordinate with respect to (rotation
/// increment, translation), given that coordinate's gradient `g` with
/// respect to the posed point and the point's rotated part `a`:
/// `(a × g, g)`.
fn jacobian_row(a: Vec3, g: Vec3) -> Vec6 {
    [
        a[1] * g[2] - a[2] * g[1],
        a[2] * g[0] - a[0] * g[2],
        a[0] * g[1] - a[1] * g[0],
        g[0],
        g[1],
        g[2],
    ]
}

/// The rotation of the unit quaternion `(1, d / 2)` normalised.
fn increment(d: Vec3) -> Mat3 {
    let h = d.map(|c| c * 0.5);
    let n = (1.0 + h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt();
    let (w, x, y, z) = (1.0 / n, h[0] / n, h[1] / n, h[2] / n);
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

fn multiply(a: &Mat3, b: &Mat3) -> Mat3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j]))
}

/// Solves `n x = rhs` by a Cholesky factorisation of the symmetric 6x6
/// `n`. `None` when a pivot is not positive or not finite (a singular,
/// indefinite or non-finite matrix).
fn cholesky6(n: &Mat6, rhs: &Vec6) -> Option<Vec6> {
    let mut l = [[0.0_f32; 6]; 6];
    for j in 0..6 {
        let mut d = n[j][j];
        for x in &l[j][..j] {
            d -= x * x;
        }
        if !(d > 0.0 && d.is_finite()) {
            return None;
        }
        l[j][j] = d.sqrt();
        for i in j + 1..6 {
            let mut v = n[i][j];
            for k in 0..j {
                v -= l[i][k] * l[j][k];
            }
            l[i][j] = v / l[j][j];
        }
    }
    let mut y = [0.0_f32; 6];
    for i in 0..6 {
        let mut v = rhs[i];
        for k in 0..i {
            v -= l[i][k] * y[k];
        }
        y[i] = v / l[i][i];
    }
    let mut x = [0.0_f32; 6];
    for i in (0..6).rev() {
        let mut v = y[i];
        for k in i + 1..6 {
            v -= l[k][i] * x[k];
        }
        x[i] = v / l[i][i];
    }
    Some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_check_refuses_a_point_at_or_behind_the_near_plane() {
        assert!(in_front([0.0, 0.0, -1.0001]), "just beyond the plane");
        assert!(in_front([30.0, -20.0, -50.0]));
        assert!(!in_front([0.0, 0.0, -1.0]), "on the plane");
        assert!(
            !in_front([0.0, 0.0, -0.999]),
            "between the camera and the plane"
        );
        assert!(!in_front([0.0, 0.0, 0.0]), "at the camera");
        assert!(!in_front([0.0, 0.0, 40.0]), "behind the camera");
        assert!(!in_front([0.0, 0.0, f32::NAN]));
    }

    #[test]
    fn cholesky6_rejects_singular_indefinite_and_non_finite_matrices() {
        let mut identity = [[0.0_f32; 6]; 6];
        for (i, row) in identity.iter_mut().enumerate() {
            row[i] = 4.0;
        }
        let rhs = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        assert_eq!(cholesky6(&identity, &rhs), Some(rhs.map(|v| v / 4.0)));
        let mut singular = identity;
        singular[3] = [0.0; 6];
        for row in &mut singular {
            row[3] = 0.0;
        }
        assert_eq!(cholesky6(&singular, &rhs), None, "a zero row");
        let mut last = identity;
        last[5][5] = 0.0;
        assert_eq!(cholesky6(&last, &rhs), None, "a zero last pivot");
        let mut indefinite = identity;
        indefinite[0][1] = 5.0;
        indefinite[1][0] = 5.0;
        assert_eq!(cholesky6(&indefinite, &rhs), None, "a negative eigenvalue");
        let mut negative = identity;
        negative[5][5] = -1.0;
        assert_eq!(cholesky6(&negative, &rhs), None, "a negative pivot");
        for bad in [f32::NAN, f32::INFINITY] {
            let mut m = identity;
            m[2][2] = bad;
            assert_eq!(cholesky6(&m, &rhs), None, "{bad} on the diagonal");
        }
    }
}
