// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the gate's two measures. The pose fixtures are MediaPipe's
//! answers on synthetic renders (`tests/fixtures/SOURCES.md`); the
//! detections here are built by hand, so that what each test moves is
//! known exactly.
//!
//! The tests of the refused side (landmarks scaled, rotated, shifted or
//! mirrored about the face, the detection kept) also tell normalisers
//! apart: on the frontal face, the detector's eye distance alone gives
//! about 0.30 at half the scale, and the landmarks' alone, or the larger of
//! the two, about 0.30 at twice the scale; only the smaller passes 0.5 in
//! both (the design's hand computation). Measured on the frontal face of
//! 60 px (Apple M1, 2026-12-06): scaled twice 0.598, to half 0.599,
//! rotated by plus and minus 90 degrees 0.845 and 0.848, shifted by one
//! eye distance 0.998 (x) and 1.003 (y), mirrored 0.728.

use garim_core::{
    FaceLandmarks, FacePose, FaceTrack, FrameSize, LandmarkPoint, MESH_POINTS, MeshPoint,
    Observation, PixelRect, TrackId,
};
use proptest::prelude::*;

use super::{
    LEFT_EYE, MOUTH_LEFT, MOUTH_RIGHT, NOSE_TIP, RIGHT_EYE, eye_distances, five_point_error,
    yaw_against_ray,
};
use crate::face_pose;
use crate::hooks::{FaceSpec, parse_landmarks, plausible_face};

#[path = "../../tests/pose_support/mod.rs"]
#[expect(
    clippy::duplicate_mod,
    reason = "the pose tests include the same fixture parser; each test module keeps its own copy"
)]
#[expect(
    dead_code,
    reason = "the gate's tests read the applied pose and the landmarks, not MediaPipe's matrix"
)]
mod pose_support;

use pose_support::{CENTRED, Fixture, OFF_AXIS, parse};

/// The pose tests' tolerance for a recovered angle: the worst Euler axis
/// of a refined pose against the applied one on the turned off-axis rows
/// (`refinement_recovers_the_pose_of_an_off_axis_face`).
const POSE_TOLERANCE: f32 = 7.0;

const ZERO: MeshPoint = MeshPoint {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

/// The five points in the detector's order: right eye, left eye, nose tip,
/// right and left mouth corners.
type Five = [[f32; 2]; 5];

const FIVE: Five = [
    [600.0, 300.0],
    [680.0, 300.0],
    [640.0, 350.0],
    [610.0, 400.0],
    [670.0, 400.0],
];

/// Landmarks whose every point of each of the gate's lists sits on the
/// matching one of `five`; every other point at the origin.
fn landmarks_at(five: Five) -> [MeshPoint; MESH_POINTS] {
    let mut points = [ZERO; MESH_POINTS];
    let at = |[x, y]: [f32; 2]| MeshPoint { x, y, z: 0.0 };
    for i in RIGHT_EYE {
        points[i] = at(five[0]);
    }
    for i in LEFT_EYE {
        points[i] = at(five[1]);
    }
    points[NOSE_TIP] = at(five[2]);
    points[MOUTH_RIGHT] = at(five[3]);
    points[MOUTH_LEFT] = at(five[4]);
    points
}

/// A detected track with the five points `five` (rounded) and a box of
/// `width` x `height`.
fn track(five: Five, width: u32, height: u32) -> FaceTrack {
    let p = |[x, y]: [f32; 2]| LandmarkPoint {
        x: x.round() as i32,
        y: y.round() as i32,
    };
    let landmarks = FaceLandmarks {
        right_eye: p(five[0]),
        left_eye: p(five[1]),
        nose_tip: p(five[2]),
        mouth_right: p(five[3]),
        mouth_left: p(five[4]),
    };
    let rect = PixelRect {
        x: 540,
        y: 230,
        width,
        height,
    };
    FaceTrack::new(TrackId(1), rect, 0.9, Observation::Detected(landmarks)).unwrap()
}

fn shifted(five: Five, by: [f32; 2]) -> Five {
    five.map(|[x, y]| [x + by[0], y + by[1]])
}

fn close(a: Option<f32>, b: f32, tolerance: f32) -> bool {
    a.is_some_and(|a| (a - b).abs() <= tolerance)
}

/// The eye distance of [`FIVE`], the detector's and the landmarks' alike.
const EYES: f32 = 80.0;

#[test]
fn five_point_error_grows_with_a_shift_of_the_landmarks() {
    let face = track(FIVE, 160, 200);
    for k in [0.0_f32, 0.05, 0.1, 0.5, 2.0] {
        for angle in [0.0_f32, 1.0, 2.5, 4.0] {
            let by = [angle.cos(), angle.sin()].map(|c| c * k * EYES);
            let error = five_point_error(&face, &landmarks_at(shifted(FIVE, by)));
            assert!(close(error, k, 1e-5), "k {k} angle {angle}: {error:?}");
        }
    }
}

/// One point moved down by `k` px: the mean grows by k / 5 and, the shift
/// being vertical, neither eye distance falls below the detector's, so the
/// value is k / 5 / d_det (a max over the points would read k / d_det).
#[test]
fn five_point_error_of_one_point_shifted_by_k_is_k_over_five() {
    let face = track(FIVE, 160, 200);
    let (d_det, _) = eye_distances(&face, &landmarks_at(FIVE)).unwrap();
    let k = 24.0;
    for moved in 0..5 {
        let mut five = FIVE;
        five[moved][1] += k;
        let error = five_point_error(&face, &landmarks_at(five));
        assert!(
            close(error, k / 5.0 / d_det, 1e-6),
            "point {moved}: {error:?}"
        );
    }
}

/// Worked by hand. The landmarks' eyes closer (60 px) than the detector's
/// (80): the eyes are 10 px off each, (10 + 10) / 5 / 60 = 0.0667 (the
/// detector's distance alone would give 0.05). The detector's closer
/// (50 px) than the landmarks' (80): 15 px off each, (15 + 15) / 5 / 50 =
/// 0.12 (the landmarks' alone, or the larger, would give 0.075).
#[test]
fn five_point_error_uses_the_smaller_eye_distance() {
    let with_eyes = |five: Five, right: f32, left: f32| {
        let mut five = five;
        five[0][0] = right;
        five[1][0] = left;
        five
    };
    let landmarks_closer = five_point_error(
        &track(FIVE, 160, 200),
        &landmarks_at(with_eyes(FIVE, 610.0, 670.0)),
    );
    assert!(
        close(landmarks_closer, 20.0 / 5.0 / 60.0, 1e-6),
        "{landmarks_closer:?}"
    );
    let detector_closer = five_point_error(
        &track(with_eyes(FIVE, 615.0, 665.0), 160, 200),
        &landmarks_at(FIVE),
    );
    assert!(
        close(detector_closer, 30.0 / 5.0 / 50.0, 1e-6),
        "{detector_closer:?}"
    );
}

#[test]
fn five_point_error_does_not_read_the_box() {
    let landmarks = landmarks_at(shifted(FIVE, [12.0, -9.0]));
    let error = |width, height| five_point_error(&track(FIVE, width, height), &landmarks);
    let base = error(160, 200);
    assert!(close(base, 15.0 / EYES, 1e-6), "{base:?}");
    assert_eq!(error(320, 200), base, "the box's width doubled");
    assert_eq!(error(160, 400), base, "the box's height doubled");
}

#[test]
fn five_point_error_is_none_when_its_own_eye_distance_is_below_twelve() {
    let narrow = |five: Five| {
        let mut five = five;
        five[0][0] = 634.5;
        five[1][0] = 645.5;
        five
    };
    let small_detector = five_point_error(&track(narrow(FIVE), 160, 200), &landmarks_at(FIVE));
    assert_eq!(small_detector, None, "the detector's eyes 11 px apart");
    let small_landmarks = five_point_error(&track(FIVE, 160, 200), &landmarks_at(narrow(FIVE)));
    assert_eq!(small_landmarks, None, "the landmarks' eyes 11 px apart");
}

/// A frontal face 12.5 px between the eye corners (the pose's measure),
/// centred on a whole pixel: its own eight-point means and rounded
/// detector points are both further apart (measured: 13.13 and 14 px), so
/// the floor of 12 px on the smaller of them does not refuse it, and a face
/// between the pose's floor and the start size can be ready.
#[test]
fn five_point_error_is_some_at_a_corner_eye_distance_of_twelve_and_a_half() {
    let spec = FaceSpec {
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
        centre: [640.0, 360.0],
        eye_distance: 12.5,
    };
    let (points, face) = plausible_face(spec, size()).unwrap();
    let (d_det, d_lm) = eye_distances(&face, &points).unwrap();
    assert!(d_det >= 13.0 && d_lm >= 12.5, "d_det {d_det}, d_lm {d_lm}");
    assert!(five_point_error(&face, &points).is_some());
}

#[test]
fn five_point_error_is_none_without_a_detection_and_for_a_non_finite_point() {
    let landmarks = landmarks_at(FIVE);
    let detected = track(FIVE, 160, 200);
    assert!(five_point_error(&detected, &landmarks).is_some());
    let predicted = FaceTrack::new(
        TrackId(1),
        detected.rect(),
        0.9,
        Observation::Predicted {
            lost_for: std::time::Duration::from_millis(33),
        },
    )
    .unwrap();
    assert_eq!(five_point_error(&predicted, &landmarks), None, "predicted");
    let every_used: Vec<usize> = RIGHT_EYE
        .into_iter()
        .chain(LEFT_EYE)
        .chain([NOSE_TIP, MOUTH_RIGHT, MOUTH_LEFT])
        .collect();
    for i in every_used {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut points = landmarks;
            points[i].y = bad;
            assert_eq!(
                five_point_error(&detected, &points),
                None,
                "point {i} at {bad}"
            );
        }
    }
}

fn size() -> FrameSize {
    FrameSize::new(1280, 720).unwrap()
}

/// A frontal plausible face 60 px between the eye corners at the picture's
/// centre, with its own detection.
fn face_of_sixty() -> ([MeshPoint; MESH_POINTS], FaceTrack) {
    let spec = FaceSpec {
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
        centre: [640.0, 360.0],
        eye_distance: 60.0,
    };
    plausible_face(spec, size()).unwrap()
}

/// Every point of `points` moved by `map` taken about the centroid of all
/// 478 (the centre `plausible_face` places).
fn about_the_face(
    points: &[MeshPoint; MESH_POINTS],
    map: impl Fn([f32; 2]) -> [f32; 2],
) -> [MeshPoint; MESH_POINTS] {
    let n = MESH_POINTS as f32;
    let cx = points.iter().map(|p| p.x).sum::<f32>() / n;
    let cy = points.iter().map(|p| p.y).sum::<f32>() / n;
    points.map(|p| {
        let [x, y] = map([p.x - cx, p.y - cy]);
        MeshPoint {
            x: x + cx,
            y: y + cy,
            z: p.z,
        }
    })
}

/// The landmarks moved by `map` about the face, the detection kept: the
/// error is above 0.5 (a `None` fails). 0.5 is a literal of these tests
/// above the in-sample keep bound (0.4926), not the gate's constant.
fn refused(map: impl Fn([f32; 2]) -> [f32; 2]) {
    let (points, face) = face_of_sixty();
    let error = five_point_error(&face, &about_the_face(&points, map));
    assert!(matches!(error, Some(v) if v > 0.5), "{error:?}");
}

#[test]
fn five_point_error_refuses_landmarks_scaled_twice_about_the_face() {
    refused(|[x, y]| [2.0 * x, 2.0 * y]);
}

#[test]
fn five_point_error_refuses_landmarks_scaled_to_half_about_the_face() {
    refused(|[x, y]| [0.5 * x, 0.5 * y]);
}

#[test]
fn five_point_error_refuses_landmarks_rotated_by_ninety_degrees_in_plane() {
    refused(|[x, y]| [-y, x]);
    refused(|[x, y]| [y, -x]);
}

/// One d_lm: the landmarks' own eye distance.
#[test]
fn five_point_error_refuses_landmarks_shifted_by_one_eye_distance() {
    let (points, face) = face_of_sixty();
    let (_, d_lm) = eye_distances(&face, &points).unwrap();
    refused(|[x, y]| [x + d_lm, y]);
    refused(|[x, y]| [x, y + d_lm]);
}

#[test]
fn five_point_error_refuses_landmarks_mirrored_left_to_right() {
    refused(|[x, y]| [-x, y]);
}

/// The yaw term of an off-axis fixture's name: `offaxis_h+35_v+0_yaw-30_pitch+0`
/// gives -30. The rows are built as `facing_rotation(t) @ rot(yaw, pitch, 0)`
/// (`tests/fixtures/pose/make_fixture.py`), so this is the face's yaw against
/// the ray to the camera, read without the formula under test.
fn named_yaw(id: &str) -> f32 {
    let term = id.split('_').find_map(|t| t.strip_prefix("yaw")).unwrap();
    term.parse().unwrap()
}

/// The yaw of `rows`' rotation in the camera frame, ignoring the ray.
fn camera_frame_yaw(rows: [[f32; 3]; 3]) -> f32 {
    rows[0][2].atan2(rows[2][2]).to_degrees()
}

fn applied_pose(f: &Fixture) -> FacePose {
    let r = f
        .applied
        .map(|row| [row[0], row[1], row[2]].map(|v| v as f32));
    let t = f.applied.map(|row| row[3] as f32);
    FacePose::new(r, t, 1.0).unwrap()
}

fn fitted_yaw(f: &Fixture) -> Option<f32> {
    face_pose(&f.landmarks, f.size)
        .ok()
        .and_then(|pose| yaw_against_ray(&pose))
}

fn row<'a>(all: &'a [Fixture], id: &str) -> &'a Fixture {
    all.iter().find(|f| f.id == id).unwrap()
}

/// Measured with MediaPipe's landmarks through `face_pose` (Apple M1,
/// 2026-12-05): -38.11 on `axis_000` (rendered at -40) and 36.56 on
/// `axis_008` (+40).
#[test]
fn yaw_against_ray_of_a_centred_face_is_its_yaw() {
    let all = parse(CENTRED);
    for (id, yaw) in [("axis_000", -40.0), ("axis_008", 40.0)] {
        let f = row(&all, id);
        let applied = applied_pose(f);
        assert!(
            (camera_frame_yaw(applied.rotation()) - yaw).abs() < 1e-3,
            "{id} is not the row rendered at {yaw}"
        );
        let found = fitted_yaw(f);
        assert!(close(found, yaw, POSE_TOLERANCE), "{id}: {found:?}");
    }
}

/// Every off-axis row's applied pose gives the yaw of its name to float
/// rounding. Where the face sits off the axis the camera-frame yaw differs
/// from it by about the ray's angle (`offaxis_h+35_v+0_yaw-30_pitch+0`:
/// -65 in the camera frame), so a yaw taken in the camera frame fails here.
#[test]
fn yaw_against_ray_matches_the_fixtures_applied_pose() {
    let all = parse(OFF_AXIS);
    assert_eq!(all.len(), 59);
    let mut apart = 0;
    for f in &all {
        let pose = applied_pose(f);
        let expected = named_yaw(&f.id);
        let found = yaw_against_ray(&pose);
        assert!(close(found, expected, 1e-3), "{}: {found:?}", f.id);
        if (camera_frame_yaw(pose.rotation()) - expected).abs() > 15.0 {
            apart += 1;
        }
    }
    assert!(apart >= 40, "only {apart} rows separate the two forms");
}

/// Exactly 0 on the applied poses of the centred rows turned by pitch or
/// roll alone (`axis_009` to `axis_024`, plus and minus 10 to 40 degrees),
/// and about 0 through `face_pose` on MediaPipe's landmarks of the landmark
/// fixtures `pitch_p30`, `pitch_m30` and `roll_p45`. Measured: 1.21,
/// -0.21 and 1.81 (the frontal fixture itself reads 0.54).
#[test]
fn yaw_against_ray_ignores_pitch_and_roll() {
    let all = parse(CENTRED);
    for n in 9..=24 {
        let id = format!("axis_{n:03}");
        let found = yaw_against_ray(&applied_pose(row(&all, &id)));
        assert!(close(found, 0.0, 1e-3), "{id}: {found:?}");
    }
    let fixtures = [
        (
            "pitch_p30",
            include_str!("../../tests/fixtures/landmarks/pitch_p30.txt"),
        ),
        (
            "pitch_m30",
            include_str!("../../tests/fixtures/landmarks/pitch_m30.txt"),
        ),
        (
            "roll_p45",
            include_str!("../../tests/fixtures/landmarks/roll_p45.txt"),
        ),
    ];
    let size = garim_core::FrameSize::new(1280, 720).unwrap();
    for (name, text) in fixtures {
        let landmarks = parse_landmarks(text).unwrap();
        let found = face_pose(&landmarks, size)
            .ok()
            .and_then(|pose| yaw_against_ray(&pose));
        assert!(close(found, 0.0, POSE_TOLERANCE), "{name}: {found:?}");
    }
}

/// The off-axis rows turned to look at the camera (`_yaw+0_pitch+0` on
/// the vertical ray 0), on the picture's left and right, through
/// `face_pose` on MediaPipe's landmarks. Measured: at most 1.59 degrees
/// from 0, where the fitted pose's camera-frame yaw is 19.7 to 36.7 from 0.
#[test]
fn yaw_against_ray_of_a_face_looking_at_the_camera_off_centre_is_near_zero() {
    let all = parse(OFF_AXIS);
    for h in ["+20", "-20", "+30", "-30", "+35", "-35"] {
        let id = format!("offaxis_h{h}_v+0_yaw+0_pitch+0");
        let f = row(&all, &id);
        let pose = face_pose(&f.landmarks, f.size).unwrap();
        assert!(camera_frame_yaw(pose.rotation()).abs() > 15.0, "{id}");
        let found = yaw_against_ray(&pose);
        assert!(close(found, 0.0, POSE_TOLERANCE), "{id}: {found:?}");
    }
}

/// The rows of the vertical ray 0 turned by a yaw of plus or minus 30, on
/// both sides of the picture, through `face_pose`. Measured: at most 3.56
/// degrees from the name's yaw (26.44 to 29.14 in magnitude for 30).
#[test]
fn yaw_against_ray_keeps_its_sign_left_and_right() {
    let all = parse(OFF_AXIS);
    for h in ["+20", "-20", "+30", "-30", "+35", "-35"] {
        for yaw in ["+30", "-30"] {
            let id = format!("offaxis_h{h}_v+0_yaw{yaw}_pitch+0");
            let found = fitted_yaw(row(&all, &id));
            let expected = named_yaw(&id);
            let same_sign = found.is_some_and(|v| v.signum() == expected.signum());
            assert!(same_sign, "{id}: {found:?}");
            assert!(close(found, expected, POSE_TOLERANCE), "{id}: {found:?}");
        }
    }
}

const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

#[test]
fn yaw_against_ray_is_none_for_a_degenerate_translation() {
    let pose = |r, t| FacePose::new(r, t, 1.0).unwrap();
    assert!(yaw_against_ray(&pose(IDENTITY, [0.0, 0.0, -50.0])).is_some());
    assert_eq!(yaw_against_ray(&pose(IDENTITY, [0.0, 0.0, 0.0])), None);
    assert_eq!(
        yaw_against_ray(&pose(IDENTITY, [0.3, 0.3, -0.5])),
        None,
        "nearer than 1 cm"
    );
    assert_eq!(
        yaw_against_ray(&pose(IDENTITY, [0.0, -50.0, 0.0])),
        None,
        "straight below the camera"
    );
    // The chin lifted by 90 degrees: the nose points straight up, along
    // neither the ray nor the horizontal across it.
    let chin_up = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]];
    assert_eq!(
        yaw_against_ray(&pose(chin_up, [0.0, 0.0, -50.0])),
        None,
        "the forward axis vertical"
    );
}

#[test]
fn the_gates_index_lists_are_inside_the_mesh() {
    let all = RIGHT_EYE
        .into_iter()
        .chain(LEFT_EYE)
        .chain([NOSE_TIP, MOUTH_RIGHT, MOUTH_LEFT]);
    for i in all {
        assert!(i < MESH_POINTS, "{i}");
    }
}

/// Any finite `f32`, with the largest magnitudes often, so that sums that
/// overflow are reached.
fn finite() -> impl Strategy<Value = f32> {
    prop_oneof![
        3 => prop::num::f32::NORMAL | prop::num::f32::SUBNORMAL | prop::num::f32::ZERO,
        1 => prop_oneof![Just(f32::MAX), Just(-f32::MAX)],
    ]
}

fn rotation(yaw: f64, pitch: f64, roll: f64) -> [[f32; 3]; 3] {
    let (sy, cy, sp, cp, sr, cr) = (
        yaw.sin(),
        yaw.cos(),
        pitch.sin(),
        pitch.cos(),
        roll.sin(),
        roll.cos(),
    );
    // Ry(yaw) Rx(pitch) Rz(roll), multiplied out.
    [
        [cy * cr + sy * sp * sr, -cy * sr + sy * sp * cr, sy * cp],
        [cp * sr, cp * cr, -sp],
        [-sy * cr + cy * sp * sr, sy * sr + cy * sp * cr, cy * cp],
    ]
    .map(|row| row.map(|v| v as f32))
}

proptest! {
    #[test]
    fn the_gates_measures_are_finite_or_none_on_finite_input(
        coordinates in prop::collection::vec(finite(), MESH_POINTS * 2),
        detected in prop::array::uniform10(prop_oneof![
            3 => any::<i32>(),
            1 => prop_oneof![Just(i32::MIN), Just(i32::MAX), Just(0)],
        ]),
        corner in (any::<i32>(), any::<i32>()),
        sides in (any::<u32>(), any::<u32>()),
        angles in (-4.0_f64..4.0, -4.0_f64..4.0, -4.0_f64..4.0),
        translation in prop::array::uniform3(finite()),
    ) {
        let mut landmarks = [ZERO; MESH_POINTS];
        for (p, xy) in landmarks.iter_mut().zip(coordinates.as_chunks::<2>().0) {
            *p = MeshPoint { x: xy[0], y: xy[1], z: 0.0 };
        }
        let point = |k: usize| LandmarkPoint { x: detected[2 * k], y: detected[2 * k + 1] };
        let five = FaceLandmarks {
            right_eye: point(0),
            left_eye: point(1),
            nose_tip: point(2),
            mouth_right: point(3),
            mouth_left: point(4),
        };
        let rect = PixelRect { x: corner.0, y: corner.1, width: sides.0, height: sides.1 };
        let face = FaceTrack::new(TrackId(1), rect, 0.5, Observation::Detected(five)).unwrap();
        let error = five_point_error(&face, &landmarks);
        prop_assert!(error.is_none_or(f32::is_finite));
        let eyes = eye_distances(&face, &landmarks);
        prop_assert!(eyes.is_none_or(|(a, b)| a.is_finite() && b.is_finite()));
        let pose = FacePose::new(rotation(angles.0, angles.1, angles.2), translation, 1.0).unwrap();
        let yaw = yaw_against_ray(&pose);
        prop_assert!(yaw.is_none_or(|v| v.is_finite() && v.abs() <= 180.0));
    }
}
