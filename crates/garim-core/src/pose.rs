// SPDX-License-Identifier: GPL-3.0-or-later
//! The face mesh's landmarks and the head pose fitted to them.
//!
//! Landmarks and poses are per-frame values: they are never logged,
//! serialised or kept across frames, so no `Debug` output here prints a
//! number (privacy rule: landmarks are never logged).

use std::fmt;

use crate::FrameSize;

/// The near plane of the pinhole the pose is solved in and drawn with, in
/// centimetres: MediaPipe's default camera. The pose's solver and the
/// mask's drawing read this one copy (ADR-0024). A point at or closer than
/// this is not projected ([`project`]).
pub const CAMERA_NEAR_CM: f32 = 1.0;

/// The tangent of half the vertical field of view of that pinhole: tan(31.5
/// degrees) as MediaPipe computes it in `f32` (63 degrees vertical field of
/// view), a literal so that no trigonometry runs. An assumption about the
/// camera, not a measurement of it (ADR-0024).
pub const CAMERA_TAN_HALF_FOV: f32 = 0.612_800_8;

/// A camera-space point projected to frame pixels by [`project`]. `Debug`
/// prints no value.
#[derive(Clone, Copy, PartialEq)]
pub struct Projected {
    x: f32,
    y: f32,
    depth: f32,
}

impl Projected {
    /// Column, in frame pixels (pixel k's centre is at k, the landmarks'
    /// convention); may lie outside the frame.
    pub fn x(&self) -> f32 {
        self.x
    }

    /// Row, in frame pixels, down from the top; may lie outside the frame.
    pub fn y(&self) -> f32 {
        self.y
    }

    /// The distance in front of the camera along its axis (`-z`), in
    /// centimetres; always greater than [`CAMERA_NEAR_CM`].
    pub fn depth(&self) -> f32 {
        self.depth
    }
}

impl fmt::Debug for Projected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Projected").finish_non_exhaustive()
    }
}

/// Where a point of the camera frame [`FacePose`] is solved in (centimetres;
/// x right, y up, z towards the viewer, so visible points have
/// `z < -CAMERA_NEAR_CM`) lands in a frame of `size`: `x = W/2 + f X / -Z`,
/// `y = H/2 - f Y / -Z` with `f = H / (2 CAMERA_TAN_HALF_FOV)`, in `f32`
/// with basic operations only, and its depth `-Z`.
///
/// `None` when the point is at or behind the near plane, or when a
/// coordinate of the point or of the result is not finite. Never panics.
pub fn project(point_cm: [f32; 3], size: FrameSize) -> Option<Projected> {
    let [x, y, z] = point_cm;
    let depth = -z;
    // A NaN fails this comparison, so a NaN depth is refused here.
    if !(depth > CAMERA_NEAR_CM && depth.is_finite()) {
        return None;
    }
    let (width, height) = (size.width() as f32, size.height() as f32);
    let focal = height / (2.0 * CAMERA_TAN_HALF_FOV);
    let projected = Projected {
        x: width / 2.0 + focal * x / depth,
        y: height / 2.0 - focal * y / depth,
        depth,
    };
    (projected.x.is_finite() && projected.y.is_finite()).then_some(projected)
}

/// Landmarks of one face mesh: MediaPipe's 468 mesh points followed by its
/// two times five iris points.
pub const MESH_POINTS: usize = 478;

/// One landmark of a face mesh. `x` and `y` are in frame pixels in
/// MediaPipe's convention (the normalised coordinate times the frame's
/// width or height, so pixel k's centre is at k); `z` is a depth relative
/// to the face, in the same scale as `x`, negative towards the camera.
/// `Debug` prints no value.
#[derive(Clone, Copy, PartialEq)]
pub struct MeshPoint {
    /// Column, in pixels.
    pub x: f32,
    /// Row, in pixels.
    pub y: f32,
    /// Relative depth, scaled like `x`.
    pub z: f32,
}

impl fmt::Debug for MeshPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MeshPoint").finish_non_exhaustive()
    }
}

/// Largest deviation of `RᵀR` from the identity, per entry, that
/// [`FacePose::new`] accepts as a rotation.
const ORTHONORMAL_TOLERANCE: f32 = 1e-3;

/// The pose of the canonical face model (in centimetres) in the camera frame
/// the pose solver uses: right-handed, x right, y up, z towards the viewer,
/// a pinhole of 63 degrees vertical field of view with the near plane at
/// 1 cm. A point `p` of the model is at `scale * rotation * p +
/// translation_cm`. `Debug` prints no value.
#[derive(Clone, Copy, PartialEq)]
pub struct FacePose {
    rotation: [[f32; 3]; 3],
    translation_cm: [f32; 3],
    scale: f32,
}

impl FacePose {
    /// `None` unless every number is finite, `scale > 0`, and `rotation`
    /// (row-major) is a rotation within tolerance: every entry of `RᵀR - I`
    /// at most 1e-3 in magnitude and the determinant positive. A sheared or
    /// mirrored matrix cannot be built.
    pub fn new(rotation: [[f32; 3]; 3], translation_cm: [f32; 3], scale: f32) -> Option<Self> {
        let finite = rotation.iter().flatten().all(|v| v.is_finite())
            && translation_cm.iter().all(|v| v.is_finite());
        if !(finite && scale.is_finite() && scale > 0.0 && is_rotation(&rotation)) {
            return None;
        }
        Some(FacePose {
            rotation,
            translation_cm,
            scale,
        })
    }

    /// The rotation, row-major.
    pub fn rotation(&self) -> [[f32; 3]; 3] {
        self.rotation
    }

    /// The translation, in centimetres.
    pub fn translation_cm(&self) -> [f32; 3] {
        self.translation_cm
    }

    /// The scale from the canonical model to this face; always positive.
    pub fn scale(&self) -> f32 {
        self.scale
    }
}

impl fmt::Debug for FacePose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FacePose").finish_non_exhaustive()
    }
}

/// Orthonormal within [`ORTHONORMAL_TOLERANCE`] and of positive
/// determinant. Written so that NaN fails every test.
fn is_rotation(r: &[[f32; 3]; 3]) -> bool {
    for i in 0..3 {
        for j in 0..3 {
            let dot = r[0][i] * r[0][j] + r[1][i] * r[1][j] + r[2][i] * r[2][j];
            let identity = if i == j { 1.0 } else { 0.0 };
            // A NaN compares false, so it fails here.
            let close = (dot - identity).abs() <= ORTHONORMAL_TOLERANCE;
            if !close {
                return false;
            }
        }
    }
    let det = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
        - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
        + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
    det > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    #[test]
    fn face_pose_new_rejects_non_finite_and_non_positive_scale() {
        let t = [1.0, -2.0, -50.0];
        assert!(FacePose::new(IDENTITY, t, 1.0).is_some());
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, -0.0] {
            assert!(FacePose::new(IDENTITY, t, bad).is_none(), "scale {bad}");
        }
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(FacePose::new(IDENTITY, [bad, 0.0, -50.0], 1.0).is_none());
            for (i, j) in [(0, 0), (1, 2), (2, 1)] {
                let mut r = IDENTITY;
                r[i][j] = bad;
                assert!(
                    FacePose::new(r, t, 1.0).is_none(),
                    "rotation[{i}][{j}] {bad}"
                );
            }
        }
        let mirrored = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        assert!(FacePose::new(mirrored, t, 1.0).is_none(), "a reflection");
        let sheared = [[1.0, 0.01, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        assert!(FacePose::new(sheared, t, 1.0).is_none(), "a shear");
        let nearly = [[1.0, 4e-4, 0.0], [-4e-4, 1.0, 0.0], [0.0, 0.0, 1.0]];
        assert!(FacePose::new(nearly, t, 1.0).is_some(), "within tolerance");
        let pose = FacePose::new(nearly, t, 0.5);
        assert_eq!(
            pose.map(|p| (p.rotation(), p.translation_cm(), p.scale())),
            Some((nearly, t, 0.5))
        );
    }

    #[test]
    fn mesh_point_and_face_pose_debug_print_no_value() {
        let point = MeshPoint {
            x: 123.25,
            y: 456.5,
            z: -7.75,
        };
        let pose = FacePose::new(IDENTITY, [3.125, 9.5, -61.25], 1.375);
        let printed = format!("{point:?} {pose:?}");
        for digit in '0'..='9' {
            assert!(!printed.contains(digit), "{printed}");
        }
    }

    fn frame_720p() -> FrameSize {
        FrameSize::new(1280, 720).unwrap()
    }

    #[test]
    fn project_matches_the_pose_solvers_reference() {
        // Computed by hand in f64 with garim-vision's reference formula
        // (`pose/tests.rs`, `project`): f = 720 / (2 * 0.6128008).
        let cases = [
            ([0.0, 0.0, -50.0], [640.0, 360.0, 50.0]),
            ([10.0, 5.0, -50.0], [757.493_3, 301.253_3, 50.0]),
            ([-3.0, -4.0, -20.0], [551.88, 477.493_3, 20.0]),
            ([1.0, 2.0, -1.5], [1_031.644_4, -423.288_8, 1.5]),
        ];
        for (point, [x, y, depth]) in cases {
            let p = project(point, frame_720p()).unwrap();
            assert!((p.x() - x).abs() < 1e-3, "{point:?}: x {}", p.x());
            assert!((p.y() - y).abs() < 1e-3, "{point:?}: y {}", p.y());
            assert_eq!(p.depth(), depth, "{point:?}");
        }
    }

    #[test]
    fn project_is_none_at_or_behind_the_near_plane_and_for_non_finite() {
        let size = frame_720p();
        assert!(project([0.0, 0.0, -1.000_001], size).is_some());
        for z in [-CAMERA_NEAR_CM, -0.5, 0.0, 3.0] {
            assert!(project([0.0, 0.0, z], size).is_none(), "z {z}");
        }
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(project([bad, 0.0, -50.0], size).is_none());
            assert!(project([0.0, bad, -50.0], size).is_none());
            assert!(project([0.0, 0.0, bad], size).is_none());
        }
        // Finite in, not finite out.
        assert!(project([f32::MAX, 0.0, -2.0], size).is_none());
    }

    #[test]
    fn projected_debug_prints_no_value() {
        let p = Projected {
            x: 123.25,
            y: 456.5,
            depth: 7.75,
        };
        let printed = format!("{p:?}");
        for digit in '0'..='9' {
            assert!(!printed.contains(digit), "{printed}");
        }
    }
}
