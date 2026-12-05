// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the pose solver. The fixtures are MediaPipe's answers on
//! synthetic renders (`tests/fixtures/SOURCES.md`); the synthetic faces
//! here project the canonical points with the tests' own pinhole camera,
//! written apart from the solver's arithmetic so the two cannot share a
//! mistake. Angles follow the fixtures' convention: R = Ry(yaw) Rx(-pitch)
//! Rz(roll).

use garim_core::{FrameSize, MESH_POINTS, MeshPoint};
use proptest::prelude::*;

use super::canonical::{COUNT, IDS, VERTICES, WEIGHTS};
use super::refine::refine_steps;
use super::{
    EPSILON, MIN_EYE_DISTANCE, PoseError, Screen, Similarity, design_matrix, eye_distance_px,
    face_pose, is_too_compact, procrustes, solve,
};

#[path = "../../tests/pose_support/mod.rs"]
mod pose_support;

use pose_support::{CENTRED, Fixture, OFF_AXIS, parse};

type M3 = [[f64; 3]; 3];

fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

fn rot(yaw: f64, pitch: f64, roll: f64) -> M3 {
    let (y, x, z) = (yaw.to_radians(), (-pitch).to_radians(), roll.to_radians());
    let ry = [
        [y.cos(), 0.0, y.sin()],
        [0.0, 1.0, 0.0],
        [-y.sin(), 0.0, y.cos()],
    ];
    let rx = [
        [1.0, 0.0, 0.0],
        [0.0, x.cos(), -x.sin()],
        [0.0, x.sin(), x.cos()],
    ];
    let rz = [
        [z.cos(), -z.sin(), 0.0],
        [z.sin(), z.cos(), 0.0],
        [0.0, 0.0, 1.0],
    ];
    mul(&mul(&ry, &rx), &rz)
}

fn mul(a: &M3, b: &M3) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

/// (yaw, pitch, roll) in degrees of a rotation (scale removed).
fn angles(r: &M3) -> [f64; 3] {
    [
        r[0][2].atan2(r[2][2]).to_degrees(),
        r[1][2].clamp(-1.0, 1.0).asin().to_degrees(),
        r[1][0].atan2(r[1][1]).to_degrees(),
    ]
}

/// The angle of `aᵀb` in degrees, by the chordal form (stable near zero).
fn distance_deg(a: &M3, b: &M3) -> f64 {
    let norm = (0..9)
        .map(|k| (a[k / 3][k % 3] - b[k / 3][k % 3]).powi(2))
        .sum::<f64>()
        .sqrt();
    (2.0 * (norm / (2.0 * 2f64.sqrt())).min(1.0).asin()).to_degrees()
}

fn worst_axis(a: &M3, b: &M3) -> f64 {
    let (a, b) = (angles(a), angles(b));
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f64::max)
}

fn wide(r: [[f32; 3]; 3]) -> M3 {
    r.map(|row| row.map(f64::from))
}

/// The rotation part of a fixture's `[sR | t]` rows, scale removed.
fn rotation_of(rows: &[[f64; 4]; 3]) -> M3 {
    let s = (0..3).map(|i| rows[i][0] * rows[i][0]).sum::<f64>().sqrt();
    std::array::from_fn(|i| std::array::from_fn(|j| rows[i][j] / s))
}

fn similarity_rotation(s: &Similarity) -> M3 {
    wide(s.rotation)
}

/// The focal length in pixels of a 63-degree vertical field of view.
fn focal(height: f64) -> f64 {
    0.5 * height / 31.5_f64.to_radians().tan()
}

/// Where a point of the camera frame (x right, y up, looking down -z)
/// lands in the picture, in pixels (pixel k's centre at k).
fn project(p: [f64; 3], width: f64, height: f64) -> [f64; 2] {
    let f = focal(height);
    [
        width / 2.0 + f * p[0] / -p[2],
        height / 2.0 - f * p[1] / -p[2],
    ]
}

/// How the synthetic landmarks' z is made.
#[derive(Clone, Copy)]
enum Depth {
    /// Along the optical axis, relative to the face's mean depth: the depth
    /// MediaPipe's fit assumes.
    Axial,
    /// Along the line of sight to the face's centre: the depth a landmark
    /// model gives, `z_i = -f ((P_i - c) · d) / |c|` with `c` the points'
    /// mean and `d = -c / |c|`.
    Ray,
}

/// 478 landmarks of the canonical model posed by `r` and `t` (cm) and
/// projected exactly. The model's 33 fitted points are where they are; each
/// other landmark repeats one of them, which leaves the fit's inputs those
/// of a rigid face.
fn synthetic_face(r: &M3, t: [f64; 3], frame: FrameSize, depth: Depth) -> [MeshPoint; MESH_POINTS] {
    let (w, h) = (f64::from(frame.width()), f64::from(frame.height()));
    let source = |i: usize| IDS.iter().position(|&id| id == i).unwrap_or(i % COUNT);
    let posed: Vec<[f64; 3]> = (0..MESH_POINTS)
        .map(|i| {
            let c = VERTICES[source(i)].map(f64::from);
            std::array::from_fn(|j| (0..3).map(|k| r[j][k] * c[k]).sum::<f64>() + t[j])
        })
        .collect();
    let c: [f64; 3] =
        std::array::from_fn(|j| posed[..468].iter().map(|p| p[j]).sum::<f64>() / 468.0);
    let norm = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
    let f = focal(h);
    std::array::from_fn(|i| {
        let p = posed[i];
        let [x, y] = project(p, w, h);
        let z = match depth {
            Depth::Axial => f * (p[2] - c[2]) / c[2],
            Depth::Ray => -f * (0..3).map(|j| (p[j] - c[j]) * -c[j] / norm).sum::<f64>() / norm,
        };
        MeshPoint {
            x: x as f32,
            y: y as f32,
            z: z as f32,
        }
    })
}

fn fixtures(text: &str) -> Vec<Fixture> {
    parse(text)
}

// ---------------------------------------------------------------- Procrustes

#[test]
fn the_constant_epsilon_checks_hold() {
    // MediaPipe's checks of the total weight (`procrustes_solver.cc:89`) and
    // of the scale's denominator, the centred weighted sources against the
    // weighted sources (`:250`), depend on the constants only.
    let total: f32 = WEIGHTS.iter().sum();
    assert!(total > EPSILON, "total weight {total}");
    let sources = super::Sources::new();
    let denominator: f32 = (0..COUNT)
        .map(|k| {
            (0..3)
                .map(|i| sources.centred[k][i] * sources.weighted[k][i])
                .sum::<f32>()
        })
        .sum();
    assert!(denominator > EPSILON, "denominator {denominator}");
}

#[test]
fn procrustes_matches_mediapipe_on_83_synthetic_fixtures() {
    let all = fixtures(CENTRED);
    assert_eq!(all.len(), 83);
    let (mut angle, mut distance, mut moved, mut scaled) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for f in &all {
        let fit = procrustes(&Screen::new(&f.landmarks, f.size)).unwrap();
        let theirs = rotation_of(&f.mediapipe);
        let ours = similarity_rotation(&fit);
        angle = angle.max(worst_axis(&ours, &theirs));
        distance = distance.max(distance_deg(&ours, &theirs));
        for i in 0..3 {
            moved = moved.max((f64::from(fit.translation[i]) - f.mediapipe[i][3]).abs());
        }
        let scale = (0..3)
            .map(|i| f.mediapipe[i][0].powi(2))
            .sum::<f64>()
            .sqrt();
        scaled = scaled.max((f64::from(fit.scale) - scale).abs());
    }
    // Measured: 1.1e-4 degrees per angle, 9.5e-5 degrees apart, 1.3e-4 cm
    // and 1.4e-6 in scale at most.
    assert!(angle <= 1e-3, "worst angle {angle} deg");
    assert!(distance <= 0.01, "rotation distance {distance} deg");
    assert!(moved <= 1e-3, "translation {moved} cm");
    assert!(scaled <= 1e-5, "scale {scaled}");
}

#[test]
fn planar_landmarks_give_an_orthonormal_rotation() {
    // z = 0 everywhere: the design matrix has rank 2.
    let targets = VERTICES.map(|[x, y, _]| [x, y, 0.0]);
    let fit = solve(&targets).unwrap();
    let r = similarity_rotation(&fit);
    for i in 0..3 {
        for j in 0..3 {
            let dot: f64 = (0..3).map(|k| r[k][i] * r[k][j]).sum();
            assert!((dot - if i == j { 1.0 } else { 0.0 }).abs() < 1e-5, "{r:?}");
        }
    }
    assert!(determinant(&r) > 0.99, "{r:?}");
}

fn determinant(m: &M3) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// Inputs whose design matrix is near zero are refused. MediaPipe's norm
/// check does not decide this alone: the scale is at most about a sixth of
/// the design matrix's norm, so the scale check refuses the same inputs.
#[test]
fn solve_rejects_a_near_zero_design_matrix() {
    assert_eq!(
        solve(&[[0.0; 3]; COUNT]).map(|_| ()),
        Err(PoseError::Degenerate)
    );
    let tiny = VERTICES.map(|p| p.map(|c| c * 1e-12));
    assert_eq!(solve(&tiny).map(|_| ()), Err(PoseError::Degenerate));
}

#[test]
fn solve_rejects_a_scale_below_epsilon() {
    let targets = VERTICES.map(|p| p.map(|c| c * 5e-10));
    let sqrt_weights = WEIGHTS.map(f32::sqrt);
    let weighted: [[f32; 3]; COUNT] =
        std::array::from_fn(|k| targets[k].map(|c| c * sqrt_weights[k]));
    let sources = super::Sources::new();
    let design = design_matrix(&weighted, &sources.centred);
    let norm = design.iter().flatten().map(|x| x * x).sum::<f32>().sqrt();
    assert!(norm > EPSILON, "only the scale check may refuse it: {norm}");
    assert_eq!(solve(&targets).map(|_| ()), Err(PoseError::Degenerate));
}

#[test]
fn weighted_procrustes_recovers_a_known_similarity() {
    let r = rot(25.0, -12.0, 8.0);
    for (scale, t) in [(0.7, [3.0, -2.0, -45.0]), (1.6, [-6.5, 4.0, -80.0])] {
        let targets = VERTICES.map(|c| {
            let c = c.map(f64::from);
            std::array::from_fn(|j| {
                (scale * (0..3).map(|k| r[j][k] * c[k]).sum::<f64>() + t[j]) as f32
            })
        });
        let fit = solve(&targets).unwrap();
        assert!(distance_deg(&similarity_rotation(&fit), &r) < 1e-3);
        assert!((f64::from(fit.scale) - scale).abs() < 1e-5, "{}", fit.scale);
        for i in 0..3 {
            assert!(
                (f64::from(fit.translation[i]) - t[i]).abs() < 1e-4,
                "{:?}",
                fit.translation
            );
        }
    }
}

#[test]
fn procrustes_never_returns_a_reflection() {
    let r = rot(15.0, 5.0, -10.0);
    let mirrored = VERTICES.map(|c| {
        let c = c.map(f64::from);
        let p: [f64; 3] = std::array::from_fn(|j| (0..3).map(|k| r[j][k] * c[k]).sum::<f64>());
        [-p[0] as f32, p[1] as f32, (p[2] - 50.0) as f32]
    });
    let fit = solve(&mirrored).unwrap();
    assert!(determinant(&similarity_rotation(&fit)) > 0.99);
}

#[test]
fn too_compact_bound_uses_width_for_x_and_height_for_y() {
    let frame = size(1280, 720);
    // Two points at plus and minus `offset` from the rest: the mean stays,
    // and the largest distance from it is `offset`.
    let spread = |dx: f32, dy: f32| {
        let mut points = [MeshPoint {
            x: 640.0,
            y: 360.0,
            z: 0.0,
        }; MESH_POINTS];
        points[0] = MeshPoint {
            x: 640.0 + dx,
            y: 360.0 + dy,
            z: 0.0,
        };
        points[1] = MeshPoint {
            x: 640.0 - dx,
            y: 360.0 - dy,
            z: 0.0,
        };
        is_too_compact(&points, frame)
    };
    assert!(spread(0.0009 * 1280.0, 0.0), "0.0009 of the width in x");
    assert!(!spread(0.0, 0.0011 * 720.0), "0.0011 of the height in y");
    assert!(
        !spread(0.0, 0.0009 * 1280.0),
        "0.0009 of the width in y is 1.6e-3 of the height"
    );
}

/// A frontal synthetic face whose eye-corner midpoints are `eyes` px apart
/// in a 40000x40000 frame, so that compactness is reached before the eye
/// bound.
#[test]
fn too_compact_landmarks_are_an_error() {
    let frame = size(40_000, 40_000);
    let face = synthetic_face(&rot(0.0, 0.0, 0.0), [0.0, 0.0, -50.0], frame, Depth::Axial);
    let small = scaled_about_centre(&face, 14.0 / eye_distance_px(&face).unwrap());
    assert!(eye_distance_px(&small).unwrap() >= MIN_EYE_DISTANCE);
    assert_eq!(
        face_pose(&small, frame).map(|_| ()),
        Err(PoseError::TooCompact)
    );
}

/// `face` scaled by `k` about the mean of its eye corners.
fn scaled_about_centre(face: &[MeshPoint; MESH_POINTS], k: f32) -> [MeshPoint; MESH_POINTS] {
    let corners = [33, 133, 362, 263].map(|i| face[i]);
    let cx = corners.iter().map(|p| p.x).sum::<f32>() / 4.0;
    let cy = corners.iter().map(|p| p.y).sum::<f32>() / 4.0;
    face.map(|p| MeshPoint {
        x: cx + (p.x - cx) * k,
        y: cy + (p.y - cy) * k,
        z: p.z * k,
    })
}

#[test]
fn non_finite_landmark_is_an_error() {
    let frame = size(1280, 720);
    let face = synthetic_face(&rot(10.0, 5.0, 0.0), [0.0, 0.0, -50.0], frame, Depth::Axial);
    assert!(face_pose(&face, frame).is_ok());
    // A weighted point, a point of zero weight, and an iris point.
    for index in [4, 0, 470] {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for coordinate in 0..3 {
                let mut broken = face;
                let p = &mut broken[index];
                *[&mut p.x, &mut p.y, &mut p.z][coordinate] = bad;
                assert_eq!(
                    face_pose(&broken, frame).map(|_| ()),
                    Err(PoseError::NonFiniteLandmark),
                    "landmark {index}, coordinate {coordinate}, {bad}"
                );
            }
        }
    }
}

#[test]
fn huge_landmarks_are_an_error_not_a_non_finite_pose() {
    let frame = size(1280, 720);
    let face = synthetic_face(&rot(10.0, 5.0, 0.0), [0.0, 0.0, -50.0], frame, Depth::Axial);
    for k in [1e10_f32, 1e20, 1e30, 1e36] {
        let huge = face.map(|p| MeshPoint {
            x: p.x * k,
            y: p.y * k,
            z: p.z * k,
        });
        assert!(face_pose(&huge, frame).is_err(), "times {k}");
    }
}

// ---------------------------------------------------------------- refinement

#[test]
fn three_steps_are_within_a_degree_of_ten() {
    let mut worst = 0.0_f64;
    for f in fixtures(OFF_AXIS) {
        let screen = Screen::new(&f.landmarks, f.size);
        let start = procrustes(&screen).unwrap();
        let three = refine_steps(&start, &screen.points, 3).unwrap();
        let ten = refine_steps(&start, &screen.points, 10).unwrap();
        worst = worst.max(distance_deg(
            &similarity_rotation(&three),
            &similarity_rotation(&ten),
        ));
    }
    // Measured: 0.18 degrees at most.
    assert!(worst <= 1.0, "three against ten steps: {worst} deg");
}

fn centred_row(id: &str) -> Fixture {
    fixtures(CENTRED).into_iter().find(|f| f.id == id).unwrap()
}

#[test]
fn a_negated_depth_exceeds_the_guard_and_is_degenerate() {
    let f = centred_row("axis_007"); // yaw 30, on the axis
    let negated = f.landmarks.map(|p| MeshPoint { z: -p.z, ..p });
    let screen = Screen::new(&negated, f.size);
    let start = procrustes(&screen).unwrap();
    let refined = refine_steps(&start, &screen.points, 3).unwrap();
    let moved = distance_deg(&similarity_rotation(&start), &similarity_rotation(&refined));
    // Measured: 68.5 degrees.
    assert!(
        moved > 60.0,
        "a negated depth moves the refinement {moved} deg"
    );
    assert_eq!(
        face_pose(&negated, f.size).map(|_| ()),
        Err(PoseError::Degenerate)
    );
}

#[test]
fn a_face_with_depth_times_100_is_degenerate() {
    let f = centred_row("axis_007");
    assert!(face_pose(&f.landmarks, f.size).is_ok());
    let deep = f.landmarks.map(|p| MeshPoint {
        z: p.z * 100.0,
        ..p
    });
    assert_eq!(
        face_pose(&deep, f.size).map(|_| ()),
        Err(PoseError::Degenerate)
    );
}

/// The canonical mouth centre (vertices 13 and 14) and chin (152), from
/// the same `.pbtxt` as `canonical.rs` (MediaPipe, Apache-2.0; the notice
/// and the commit are at the top of `canonical.rs`): the points a mask must
/// place.
const MOUTH: [[f64; 3]; 2] = [[0.0, -3.994436, 5.219482], [0.0, -4.5424, 5.404754]];
const CHIN: [f64; 3] = [0.0, -9.403378, 4.264492];
/// The distance between the canonical eye-corner midpoints, in cm.
const IOD_CM: f64 = 6.302291;

/// The picture distance, in inter-ocular distances, between where `pose`
/// (rows of `[sR | t]`) and the applied pose put the mouth and the chin.
fn placement(pose: &[[f64; 4]; 3], f: &Fixture) -> [f64; 2] {
    let (w, h) = (f64::from(f.size.width()), f64::from(f.size.height()));
    let iod = IOD_CM * focal(h) / -f.applied[2][3];
    [mouth_centre(), CHIN].map(|c| {
        let (a, b) = (place(pose, c, w, h), place(&f.applied, c, w, h));
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() / iod
    })
}

fn mouth_centre() -> [f64; 3] {
    std::array::from_fn(|i| (MOUTH[0][i] + MOUTH[1][i]) / 2.0)
}

/// Where the canonical point `c` lands in the picture under `pose` (rows of
/// `[sR | t]`).
fn place(pose: &[[f64; 4]; 3], c: [f64; 3], w: f64, h: f64) -> [f64; 2] {
    let p = std::array::from_fn(|j| (0..3).map(|k| pose[j][k] * c[k]).sum::<f64>() + pose[j][3]);
    project(p, w, h)
}

fn rows_of(pose: &garim_core::FacePose) -> [[f64; 4]; 3] {
    let (r, t, s) = (pose.rotation(), pose.translation_cm(), pose.scale());
    std::array::from_fn(|i| {
        [
            f64::from(s * r[i][0]),
            f64::from(s * r[i][1]),
            f64::from(s * r[i][2]),
            f64::from(t[i]),
        ]
    })
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

/// The picture distance, in inter-ocular distances, between where `pose`
/// (rows of `[sR | t]`) puts the canonical mouth and chin and the
/// fixture's landmarks for them (the midpoint of 13 and 14; 152).
fn placement_against_landmarks(pose: &[[f64; 4]; 3], f: &Fixture) -> [f64; 2] {
    let (w, h) = (f64::from(f.size.width()), f64::from(f.size.height()));
    let iod = IOD_CM * focal(h) / -f.applied[2][3];
    let landmark = |i: usize| [f64::from(f.landmarks[i].x), f64::from(f.landmarks[i].y)];
    let (upper, lower) = (landmark(13), landmark(14));
    let targets = [
        [(upper[0] + lower[0]) / 2.0, (upper[1] + lower[1]) / 2.0],
        landmark(152),
    ];
    let points = [mouth_centre(), CHIN];
    std::array::from_fn(|k| {
        let a = place(pose, points[k], w, h);
        ((a[0] - targets[k][0]).powi(2) + (a[1] - targets[k][1]).powi(2)).sqrt() / iod
    })
}

/// Medians of (refined, unrefined) placements, mouth and chin, over `rows`.
fn placement_medians(
    rows: &[Fixture],
    measure: fn(&[[f64; 4]; 3], &Fixture) -> [f64; 2],
) -> [[f64; 2]; 2] {
    let (mut refined, mut unrefined) = ([vec![], vec![]], [vec![], vec![]]);
    for f in rows {
        let pose = face_pose(&f.landmarks, f.size).unwrap();
        let (a, b) = (measure(&rows_of(&pose), f), measure(&f.mediapipe, f));
        for i in 0..2 {
            refined[i].push(a[i]);
            unrefined[i].push(b[i]);
        }
    }
    [0, 1].map(|i| [median(refined[i].clone()), median(unrefined[i].clone())])
}

/// Near the centre the refinement follows the landmarks: measured against
/// them over all 83 rows, mouth 0.0523 against 0.0490 and chin 0.0698
/// against 0.0946 of the inter-ocular distance. (Against the applied pose
/// the refined chin is about 0.01 worse there, 0.0717 against 0.0611: it
/// shares the landmarks' own bias.)
#[test]
fn refinement_keeps_mouth_and_chin_placement_on_centred_faces() {
    let rows = fixtures(CENTRED);
    assert_eq!(rows.len(), 83);
    let medians = placement_medians(&rows, placement_against_landmarks);
    for (what, [refined, unrefined]) in ["mouth", "chin"].into_iter().zip(medians) {
        assert!(
            refined <= unrefined + 0.01,
            "{what}: refined median {refined} against unrefined {unrefined}"
        );
    }
}

/// Off the axis the refinement moves the mask onto the face, against the
/// applied pose. Measured on the fixture's 59 rows: mouth 0.028 against
/// 0.176 and chin 0.066 against 0.161 of the inter-ocular distance
/// (medians, refined against unrefined).
#[test]
fn refinement_places_mouth_and_chin_on_off_axis_faces() {
    let [mouth, chin] = placement_medians(&fixtures(OFF_AXIS), placement);
    let message = format!("mouth {mouth:?}, chin {chin:?} (refined, unrefined)");
    assert!(mouth[0] <= 0.05 && chin[0] <= 0.10, "{message}");
    assert!(mouth[1] >= 0.15 && chin[1] >= 0.15, "{message}");
}

/// The refinement's result on six fixture rows, pinned on 2026-12-05 by
/// `tests/fixtures/pose/refine_reference.py`: an independent float32
/// implementation of the same refinement (MediaPipe's 33 points and
/// weights, undamped, three steps), started from MediaPipe's matrix in the
/// fixture. This port starts from its own Procrustes pose, which is within
/// 1.1e-4 degrees of MediaPipe's; the two refined results were measured
/// within 4.1e-5 degrees and 6.5e-5 cm on every fixture row. Rotation
/// row-major, translation in cm.
const PINNED: [(&str, M3, [f64; 3]); 6] = [
    (
        "axis_006",
        [
            [0.9409620761871338, 0.020443852990865707, 0.3378940522670746],
            [
                -0.014862710610032082,
                0.9997071623802185,
                -0.019096925854682922,
            ],
            [
                -0.33818548917770386,
                0.01294752024114132,
                0.9409903883934021,
            ],
        ],
        [
            -0.027028247714042664,
            0.038208968937397,
            -40.721885681152344,
        ],
    ),
    (
        "offcentre_075",
        [
            [0.9391610622406006, -0.0410439595580101, -0.3410159647464752],
            [
                0.00655412720516324,
                0.9947952032089233,
                -0.10168161988258362,
            ],
            [0.3434145748615265, 0.09326019138097763, 0.9345421195030212],
        ],
        [-9.801395416259766, 2.01045560836792, -52.43013381958008],
    ),
    (
        "offaxis_h+30_v+10_yaw+0_pitch+0",
        [
            [
                0.8565942049026489,
                -0.09757351875305176,
                -0.5066811442375183,
            ],
            [
                0.012089569121599197,
                0.9854833483695984,
                -0.1693396270275116,
            ],
            [0.5158491134643555, 0.13892963528633118, 0.8453388214111328],
        ],
        [29.6845703125, 9.149004936218262, -51.22358322143555],
    ),
    (
        "offaxis_h-35_v-18_yaw+0_pitch+0",
        [
            [0.795112669467926, -0.08145561814308167, 0.6009665727615356],
            [-0.03783918172121048, 0.9823451638221741, 0.1832110434770584],
            [-0.6052801609039307, -0.1684134304523468, 0.7779932022094727],
        ],
        [-36.64053726196289, -16.78200340270996, -52.0677604675293],
    ),
    (
        "offaxis_h+35_v+0_yaw+30_pitch+0",
        [
            [
                0.990563690662384,
                -0.005646258592605591,
                -0.13693681359291077,
            ],
            [
                0.003063569311052561,
                0.9998133778572083,
                -0.019063375890254974,
            ],
            [
                0.13701896369457245,
                0.018463777378201485,
                0.9903964996337891,
            ],
        ],
        [36.54187774658203, 0.08027322590351105, -51.772422790527344],
    ),
    (
        "offaxis_h-20_v+0_yaw+0_pitch-15",
        [
            [0.933726966381073, 0.10380642861127853, 0.34260496497154236],
            [
                -0.020049436017870903,
                0.9706966280937195,
                -0.2394711673259735,
            ],
            [
                -0.35742413997650146,
                0.21673151850700378,
                0.9084465503692627,
            ],
        ],
        [
            -18.83134651184082,
            -0.23952406644821167,
            -51.582489013671875,
        ],
    ),
];

#[test]
fn refinement_matches_the_float32_reference_on_the_fixtures() {
    let rows: Vec<Fixture> = fixtures(CENTRED)
        .into_iter()
        .chain(fixtures(OFF_AXIS))
        .collect();
    for (id, rotation, translation) in PINNED {
        let f = rows.iter().find(|f| f.id == id).unwrap();
        let screen = Screen::new(&f.landmarks, f.size);
        let refined = refine_steps(&procrustes(&screen).unwrap(), &screen.points, 3).unwrap();
        let turned = distance_deg(&similarity_rotation(&refined), &rotation);
        let moved = (0..3)
            .map(|i| (f64::from(refined.translation[i]) - translation[i]).abs())
            .fold(0.0, f64::max);
        // Measured: 4.1e-5 degrees and 6.5e-5 cm at most over every row.
        assert!(
            turned <= 1e-3 && moved <= 1e-3,
            "{id}: {turned} deg, {moved} cm"
        );
    }
}

/// The rows the off-axis fixture adds after its grid: the hardest turned
/// rows of the full 180-row turned grid (rays up to 35 degrees off the
/// axis). The first had the largest refined error; on the other four, all
/// on or near the camera's axis where MediaPipe's fit has little off-axis
/// error to remove, the refined pose is further from the truth than
/// MediaPipe's own.
const HARDEST: &str = "offaxis_h-35_v-10_yaw-30_pitch+0";
const REFINED_WORSE: [&str; 4] = [
    "offaxis_h+0_v+0_yaw+30_pitch+0",
    "offaxis_h+0_v+0_yaw-30_pitch+0",
    "offaxis_h+0_v+0_yaw+0_pitch+15",
    "offaxis_h+0_v+10_yaw+0_pitch+15",
];

/// The refined pose's worst Euler axis against the applied pose, on the
/// off-axis fixture. Measured: on the 30 rows turned to look at the
/// camera, refined at most 6.26 degrees and unrefined at least 10.44; on
/// the 24 turned rows of the vertical ray 0, refined at most 6.19, medians
/// 2.57 against 15.33. The five hardest rows of the full grid are in the
/// fixture too, with a bound of their own: refined at most 9.5 (measured
/// 8.74 on `HARDEST`); and the refinement's stated limit is asserted, not
/// hidden: the refined pose is worse than the unrefined on exactly the four
/// `REFINED_WORSE` rows (1.58 against 0.82, 2.07 against 1.49, 5.23 against
/// 2.86, 4.37 against 3.47 degrees), so a change that adds a fifth fails.
#[test]
fn refinement_recovers_the_pose_of_an_off_axis_face() {
    let (mut facing, mut turned_refined, mut turned_unrefined) = (0, vec![], vec![]);
    let mut worse = vec![];
    for f in fixtures(OFF_AXIS) {
        let pose = face_pose(&f.landmarks, f.size).unwrap();
        let truth = rotation_of(&f.applied);
        let refined = worst_axis(&wide(pose.rotation()), &truth);
        let unrefined = worst_axis(&rotation_of(&f.mediapipe), &truth);
        let row = format!("{}: refined {refined}, unrefined {unrefined}", f.id);
        if refined > unrefined {
            worse.push(row.clone());
        }
        if f.id == HARDEST || REFINED_WORSE.contains(&f.id.as_str()) {
            assert!(refined <= 9.5, "{row}");
        } else if f.id.ends_with("_yaw+0_pitch+0") {
            facing += 1;
            assert!(refined <= 7.0 && unrefined >= 10.0, "{row}");
        } else {
            assert!(refined <= 7.0, "{row}");
            turned_refined.push(refined);
            turned_unrefined.push(unrefined);
        }
    }
    assert_eq!((facing, turned_refined.len()), (30, 24));
    let named = worse.len() == REFINED_WORSE.len()
        && REFINED_WORSE
            .iter()
            .all(|id| worse.iter().any(|w| w.starts_with(&format!("{id}:"))));
    assert!(named, "rows where the refined pose is worse: {worse:#?}");
    let (a, b) = (median(turned_refined), median(turned_unrefined));
    assert!(
        a < b,
        "turned rows: refined median {a} against unrefined {b}"
    );
}

/// Off the axis, in a 63-degree frame: a pose and a position whose 33
/// fitted points all lie inside the picture, with depth along the ray.
fn exact_ray_face(
    angles: [f64; 3],
    at: [f64; 3],
    frame: FrameSize,
) -> Option<(M3, [MeshPoint; MESH_POINTS])> {
    let (w, h) = (f64::from(frame.width()), f64::from(frame.height()));
    let f = focal(h);
    let distance = at[2];
    let t = [
        (at[0] - 0.5) * w / f * distance,
        (0.5 - at[1]) * h / f * distance,
        -distance,
    ];
    let r = rot(angles[0], angles[1], angles[2]);
    let face = synthetic_face(&r, t, frame, Depth::Ray);
    let inside = IDS.iter().all(|&i| {
        let p = face[i];
        p.x >= 0.0 && p.x < w as f32 && p.y >= 0.0 && p.y < h as f32
    });
    inside.then_some((r, face))
}

fn frames() -> impl Strategy<Value = FrameSize> {
    prop_oneof![
        Just(size(1280, 720)),
        Just(size(640, 480)),
        Just(size(1920, 1080))
    ]
}

proptest! {
    #[test]
    fn refinement_returns_the_truth_on_exact_inputs(
        angles in proptest::array::uniform3(-40.0_f64..40.0),
        at in (0.1_f64..0.9, 0.1_f64..0.9, 35.0_f64..120.0),
        frame in frames(),
    ) {
        let found = exact_ray_face(angles, [at.0, at.1, at.2], frame);
        prop_assume!(found.is_some());
        let (truth, face) = found.unwrap();
        // A face turned far from the line of sight can be narrower than the
        // 12 px bound, which refuses it before any fit.
        prop_assume!(eye_distance_px(&face).is_some_and(|d| d >= MIN_EYE_DISTANCE));
        let pose = face_pose(&face, frame).unwrap();
        // Measured with this port: at most 0.0030 degrees over 3,000 cases;
        // the bound is the design's, set from a float32 run of the same
        // algorithm (at most 0.0103 over 6,000 poses).
        let error = distance_deg(&wide(pose.rotation()), &truth);
        prop_assert!(error <= 0.05, "{} deg", error);
    }

    #[test]
    fn known_pose_round_trips_within_tolerance(
        angles in proptest::array::uniform3(-40.0_f64..40.0),
        t in (-8.0_f64..8.0, -5.0_f64..5.0, 30.0_f64..90.0),
        frame in frames(),
    ) {
        let truth = rot(angles[0], angles[1], angles[2]);
        let t = [t.0, t.1, -t.2];
        let face = synthetic_face(&truth, t, frame, Depth::Axial);
        let pose = face_pose(&face, frame).unwrap();
        // Measured with this port over 3,000 cases of these ranges: at most
        // 6.6e-5 degrees and 1.2e-4 cm (f32 throughout; an f64 run of the
        // algorithm gave 2.4e-6 degrees). The bounds are about eight times
        // that.
        let error = distance_deg(&wide(pose.rotation()), &truth);
        prop_assert!(error <= 5e-4, "{} deg", error);
        let moved = pose.translation_cm().into_iter().zip(t).map(|(a, b)| (f64::from(a) - b).abs());
        prop_assert!(moved.fold(0.0, f64::max) <= 1e-3, "{:?}", pose.translation_cm());
        prop_assert!((pose.scale() - 1.0).abs() <= 1e-4, "{}", pose.scale());
    }

    #[test]
    fn face_pose_is_finite_or_an_error_for_finite_input(
        angles in proptest::array::uniform3(-60.0_f64..60.0),
        t in (-15.0_f64..15.0, -10.0_f64..10.0, 20.0_f64..200.0),
        noise in proptest::collection::vec(-3.0_f32..3.0, MESH_POINTS * 3),
        k in prop_oneof![
            8 => Just(1.0_f32),
            1 => Just(0.0_f32),
            1 => Just(1e-40_f32),
            1 => Just(1e25_f32),
            1 => Just(3e38_f32),
        ],
    ) {
        let frame = size(1280, 720);
        let face = synthetic_face(&rot(angles[0], angles[1], angles[2]), [t.0, t.1, -t.2], frame, Depth::Ray);
        let input: [MeshPoint; MESH_POINTS] = std::array::from_fn(|i| MeshPoint {
            x: (face[i].x + noise[3 * i]) * k,
            y: (face[i].y + noise[3 * i + 1]) * k,
            z: (face[i].z + noise[3 * i + 2]) * k,
        });
        prop_assume!(input.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()));
        if let Ok(pose) = face_pose(&input, frame) {
            let r = pose.rotation();
            prop_assert!(r.iter().flatten().chain(&pose.translation_cm()).all(|v| v.is_finite()));
            prop_assert!(pose.scale() > 0.0 && pose.scale().is_finite());
        }
    }
}

// ---------------------------------------------------------------- eye distance

/// A frontal synthetic face at 1280x720 scaled so that its eye-corner
/// midpoints are `eyes` px apart.
fn face_with_eyes(eyes: f32) -> [MeshPoint; MESH_POINTS] {
    let frame = size(1280, 720);
    let face = synthetic_face(&rot(5.0, 0.0, 0.0), [0.0, 0.0, -50.0], frame, Depth::Ray);
    scaled_about_centre(&face, eyes / eye_distance_px(&face).unwrap())
}

/// Puts the eye corners at `left` and `right` (the two midpoints) plus and
/// minus a half width of 2.5 px (about a 12 px face's), on one row.
fn with_corners(
    face: &[MeshPoint; MESH_POINTS],
    left: [f32; 2],
    right: [f32; 2],
) -> [MeshPoint; MESH_POINTS] {
    let mut out = *face;
    let at = |c: [f32; 2], dx: f32, z: f32| MeshPoint {
        x: c[0] + dx,
        y: c[1],
        z,
    };
    out[33] = at(left, -2.5, face[33].z);
    out[133] = at(left, 2.5, face[133].z);
    out[362] = at(right, -2.5, face[362].z);
    out[263] = at(right, 2.5, face[263].z);
    out
}

#[test]
fn a_face_smaller_than_the_minimum_is_degenerate_and_one_just_above_is_fitted() {
    let frame = size(1280, 720);
    assert_eq!(
        face_pose(&face_with_eyes(11.9), frame).map(|_| ()),
        Err(PoseError::Degenerate)
    );
    assert!(face_pose(&face_with_eyes(12.1), frame).is_ok());
}

#[test]
fn eye_distance_at_exactly_the_bound_is_fitted() {
    let frame = size(1280, 720);
    let face = face_with_eyes(12.0);
    let [cx, cy] = eye_centre(&face);
    let face = with_corners(&face, [cx - 6.0, cy], [cx + 6.0, cy]);
    assert_eq!(eye_distance_px(&face), Some(MIN_EYE_DISTANCE));
    assert!(face_pose(&face, frame).is_ok());
}

/// The mean of the four eye corners, rounded to whole pixels so that
/// corners placed from it add up exactly.
fn eye_centre(face: &[MeshPoint; MESH_POINTS]) -> [f32; 2] {
    let corners = [33, 133, 362, 263].map(|i| face[i]);
    let mean = |c: fn(&MeshPoint) -> f32| (corners.iter().map(c).sum::<f32>() / 4.0).round();
    [mean(|p| p.x), mean(|p| p.y)]
}

#[test]
fn eye_distance_uses_the_corners_not_the_irises() {
    let frame = size(1280, 720);
    // The iris centres (468 and 473) moved to `irises` px apart.
    let with_irises = |eyes: f32, irises: f32| {
        let mut face = face_with_eyes(eyes);
        let [cx, cy] = eye_centre(&face);
        face[468] = MeshPoint {
            x: cx - irises / 2.0,
            y: cy,
            z: face[468].z,
        };
        face[473] = MeshPoint {
            x: cx + irises / 2.0,
            y: cy,
            z: face[473].z,
        };
        face
    };
    assert_eq!(
        face_pose(&with_irises(11.0, 14.0), frame).map(|_| ()),
        Err(PoseError::Degenerate)
    );
    assert!(face_pose(&with_irises(14.0, 11.0), frame).is_ok());
}

/// The landmarks are frame pixels on both axes: in a 1280x720 frame, eyes
/// 13 px apart in a row and 10 px apart in a column measure 13 and 10 (a
/// scaling by width or height would give 7.3 or 17.8).
#[test]
fn eye_distance_is_in_frame_pixels_on_both_axes() {
    let base = face_with_eyes(20.0);
    let level = with_corners(&base, [600.0, 300.0], [613.0, 300.0]);
    assert!((eye_distance_px(&level).unwrap() - 13.0).abs() < 1e-3);
    let mut vertical = base;
    for (i, y) in [(33, 300.0), (133, 300.0), (362, 310.0), (263, 310.0)] {
        vertical[i] = MeshPoint {
            x: 600.0,
            y,
            z: 0.0,
        };
    }
    assert!((eye_distance_px(&vertical).unwrap() - 10.0).abs() < 1e-3);
}

#[test]
fn eye_distance_px_is_none_for_a_nan_an_infinite_and_a_huge_corner() {
    let base = face_with_eyes(20.0);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for corner in [33, 133, 362, 263] {
            let mut face = base;
            face[corner].x = bad;
            assert_eq!(eye_distance_px(&face), None, "{corner} x {bad}");
            let mut face = base;
            face[corner].y = bad;
            assert_eq!(eye_distance_px(&face), None, "{corner} y {bad}");
        }
    }
    let huge = with_corners(&base, [-3e38, 0.0], [3e38, 0.0]);
    assert_eq!(eye_distance_px(&huge), None);
}

#[test]
fn face_pose_and_eye_distance_px_agree_at_the_bound() {
    let frame = size(1280, 720);
    for step in 0..=40 {
        let face = face_with_eyes(11.5 + step as f32 * 0.025);
        let ready = eye_distance_px(&face).is_some_and(|d| d >= MIN_EYE_DISTANCE);
        assert_eq!(face_pose(&face, frame).is_ok(), ready, "step {step}");
    }
}
