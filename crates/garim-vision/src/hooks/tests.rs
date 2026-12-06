// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the plausible-face generator and the landmark fixture parser.

use garim_core::{FrameSize, MESH_POINTS, MeshPoint};

use super::{FRONTAL, FaceSpec, parse_landmarks, plausible_face};
use crate::{eye_distance_px, face_pose, five_point_error, yaw_against_ray};

fn size() -> FrameSize {
    FrameSize::new(1280, 720).unwrap()
}

fn spec(yaw: f32, pitch: f32, roll: f32) -> FaceSpec {
    FaceSpec {
        yaw,
        pitch,
        roll,
        centre: [640.0, 360.0],
        eye_distance: 60.0,
    }
}

/// (yaw, pitch, roll) in degrees of a rotation in the fixtures' convention,
/// R = Ry(yaw) Rx(-pitch) Rz(roll).
fn angles(r: [[f32; 3]; 3]) -> [f32; 3] {
    [
        r[0][2].atan2(r[2][2]).to_degrees(),
        r[1][2].clamp(-1.0, 1.0).asin().to_degrees(),
        r[1][0].atan2(r[1][1]).to_degrees(),
    ]
}

fn centroid(points: &[MeshPoint; MESH_POINTS]) -> [f32; 2] {
    let n = MESH_POINTS as f32;
    [
        points.iter().map(|p| p.x).sum::<f32>() / n,
        points.iter().map(|p| p.y).sum::<f32>() / n,
    ]
}

#[test]
fn the_landmark_fixture_parses_the_same_with_crlf_endings() {
    let lf = parse_landmarks(FRONTAL).unwrap();
    let crlf = parse_landmarks(&FRONTAL.replace('\n', "\r\n")).unwrap();
    assert!(lf == crlf);
    let short: String = FRONTAL.lines().take(400).collect::<Vec<_>>().join("\n");
    assert!(parse_landmarks(&short).is_none(), "too few points");
    let long = format!("{FRONTAL}0.5 0.5 0.0\n");
    assert!(parse_landmarks(&long).is_none(), "too many points");
}

/// `face_pose` of the generated points recovers the spec's signed angles,
/// over yaw -40 to 40, pitch -20 to 20 and roll -30 to 30 at the picture's
/// centre. Measured (Apple M1, 2026-12-05), signed differences at most:
/// yaw 3.48 (at -20, 0, 30), pitch 3.90 (at 0, 20, -30), roll 2.01 (at 40,
/// -20, -30) degrees, and `yaw_against_ray` 6.01 from the spec's yaw (at
/// -40, -20, 30: the points' centroid is not the model's origin, so the
/// fitted face sits a little off the axis). The bounds are those figures
/// with about a quarter added. The eye distance and the centroid are the
/// spec's by construction (to 1e-3 px), and the face's own detection reads
/// a five-point error of at most 0.0081 (at -40, 20, 0; its points are
/// whole pixels, so it is near zero, not zero), bounded at 0.01.
#[test]
fn plausible_face_round_trips_through_face_pose() {
    let mut worst = [0.0_f32; 4];
    for yaw in [-40.0, -20.0, 0.0, 20.0, 40.0] {
        for pitch in [-20.0, 0.0, 20.0] {
            for roll in [-30.0, 0.0, 30.0] {
                let want = spec(yaw, pitch, roll);
                let (points, track) = plausible_face(want, size()).unwrap();
                let eyes = eye_distance_px(&points).unwrap();
                assert!((eyes - want.eye_distance).abs() <= 1e-3, "eyes {eyes}");
                let [x, y] = centroid(&points);
                assert!((x - 640.0).abs() <= 1e-3 && (y - 360.0).abs() <= 1e-3);
                let error = five_point_error(&track, &points).unwrap();
                assert!(error <= 0.01, "{yaw} {pitch} {roll}: error {error}");
                let pose = face_pose(&points, size()).unwrap();
                let found = angles(pose.rotation());
                let ray = yaw_against_ray(&pose).unwrap();
                for (k, d) in [found[0] - yaw, found[1] - pitch, found[2] - roll, ray - yaw]
                    .into_iter()
                    .enumerate()
                {
                    worst[k] = worst[k].max(d.abs());
                }
            }
        }
    }
    let [yaw, pitch, roll, ray] = worst;
    assert!(
        yaw <= 4.5 && pitch <= 5.0 && roll <= 2.5 && ray <= 7.5,
        "worst yaw {yaw}, pitch {pitch}, roll {roll}, against the ray {ray}"
    );
}

/// A measured fact, not a promise: at a yaw of plus or minus 70 degrees the
/// generated face still fits, and `face_pose` reads 62.43 and -62.70
/// against the ray (Apple M1, 2026-12-05): the orthographic turn of a
/// frontal cloud under-turns at this angle, so a test of the gate's yaw
/// bound goes through the measures' values, not through this face.
#[test]
fn plausible_face_fits_at_yaw_70() {
    for yaw in [70.0_f32, -70.0] {
        let (points, _) = plausible_face(spec(yaw, 0.0, 0.0), size()).unwrap();
        let pose = face_pose(&points, size()).unwrap();
        let ray = yaw_against_ray(&pose).unwrap();
        assert!((ray - yaw.signum() * 62.5).abs() <= 1.5, "{yaw}: {ray}");
    }
}

#[test]
fn plausible_face_refuses_a_spec_that_is_not_finite_or_not_positive() {
    let good = spec(10.0, 5.0, -5.0);
    assert!(plausible_face(good, size()).is_some());
    for bad in [f32::NAN, f32::INFINITY] {
        assert!(plausible_face(FaceSpec { yaw: bad, ..good }, size()).is_none());
        assert!(
            plausible_face(
                FaceSpec {
                    centre: [bad, 0.0],
                    ..good
                },
                size()
            )
            .is_none()
        );
    }
    for bad in [0.0, -5.0, f32::NAN] {
        let refused = plausible_face(
            FaceSpec {
                eye_distance: bad,
                ..good
            },
            size(),
        );
        assert!(refused.is_none(), "eye distance {bad}");
    }
}

/// The box is the mesh's bounds widened by the stated margin and clipped
/// to the frame as the detector clips (outward to whole pixels), and it
/// is not square, so a measure that used the width for the height would
/// read differently.
#[test]
fn plausible_faces_box_is_clipped_and_not_square() {
    let (_, track) = plausible_face(spec(0.0, 0.0, 0.0), size()).unwrap();
    let rect = track.rect();
    assert_ne!(rect.width, rect.height);
    let near_edge = FaceSpec {
        centre: [20.0, 700.0],
        ..spec(0.0, 0.0, 0.0)
    };
    let (_, track) = plausible_face(near_edge, size()).unwrap();
    let rect = track.rect();
    assert_eq!((rect.x, rect.y + rect.height as i32), (0, 720));
}
