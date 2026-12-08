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
    EYE_START, FM_KEEP, FM_START, LEFT_EYE, MOUTH_LEFT, MOUTH_RIGHT, Measures, N_FLOOR, N_START,
    NOSE_TIP, RIGHT_EYE, Readiness, SCORE_MIN, SCORE_START, YAW_KEEP, YAW_START, eye_distances,
    five_point_error, mask_ready, verdict, yaw_against_ray,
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
    exceeds(0.5, map);
}

/// The landmarks moved by `map` about the face, the detection kept: the
/// error is above `bound` (a `None` fails).
fn exceeds(bound: f32, map: impl Fn([f32; 2]) -> [f32; 2]) {
    let (points, face) = face_of_sixty();
    let error = five_point_error(&face, &about_the_face(&points, map));
    assert!(matches!(error, Some(v) if v > bound), "{error:?}");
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

// The gate: `mask_ready` on plausible faces, and its private `verdict`
// on measures given directly, so that each term's keep and start sides
// can be set just inside and just outside its constant.
//
// No test through `mask_ready` can tell the pose's eye distance from the
// smaller eye distance: behind the 16 px floor on the latter, the pose's
// 12 and 13.5 px bounds never decide a plausible face, so that wiring is
// pinned only through `verdict`.

const READY: Readiness = Readiness {
    ready: true,
    ready_to_start: true,
};
const KEEP_ONLY: Readiness = Readiness {
    ready: true,
    ready_to_start: false,
};
const NOT_READY: Readiness = Readiness {
    ready: false,
    ready_to_start: false,
};

/// Measures inside every start bound.
const INSIDE: Measures = Measures {
    score: Some(0.9),
    pose_eye_distance: Some(40.0),
    smaller_eye_distance: Some(40.0),
    error: Some(0.1),
    yaw: Some(10.0),
};

/// A frontal plausible face `eye_distance` px between the eye corners at
/// the picture's centre, with its own detection.
fn centred_face(eye_distance: f32) -> ([MeshPoint; MESH_POINTS], FaceTrack) {
    let spec = FaceSpec {
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
        centre: [640.0, 360.0],
        eye_distance,
    };
    plausible_face(spec, size()).unwrap()
}

fn ready_of(points: &[MeshPoint; MESH_POINTS], face: &FaceTrack) -> Readiness {
    mask_ready(face, points, size())
}

/// `face` with another score or observation, the box kept.
fn retracked(face: &FaceTrack, score: f32, observation: Observation) -> FaceTrack {
    FaceTrack::new(TrackId(1), face.rect(), score, observation).unwrap()
}

fn moved(points: &[MeshPoint; MESH_POINTS], by: [f32; 2]) -> [MeshPoint; MESH_POINTS] {
    points.map(|p| MeshPoint {
        x: p.x + by[0],
        y: p.y + by[1],
        z: p.z,
    })
}

/// The yaw `mask_ready` reads from `points`.
fn gate_yaw(points: &[MeshPoint; MESH_POINTS]) -> Option<f32> {
    face_pose(points, size())
        .ok()
        .and_then(|pose| yaw_against_ray(&pose))
}

/// Every term but the size inside its start bound, so that the size alone
/// decides `points` on `face`: a pose, the error, the yaw against the ray
/// and the pose's eye distance.
fn only_the_size_decides(points: &[MeshPoint; MESH_POINTS], face: &FaceTrack) {
    let error = five_point_error(face, points);
    assert!(matches!(error, Some(v) if v <= FM_START), "{error:?}");
    let yaw = gate_yaw(points);
    assert!(matches!(yaw, Some(v) if v.abs() <= YAW_START), "{yaw:?}");
    let eye = crate::eye_distance_px(points);
    assert!(matches!(eye, Some(v) if v >= EYE_START), "{eye:?}");
}

/// The smaller of the two eye distances `mask_ready` reads.
fn smaller_eyes(points: &[MeshPoint; MESH_POINTS], face: &FaceTrack) -> f32 {
    let (d_det, d_lm) = eye_distances(face, points).unwrap();
    d_det.min(d_lm)
}

#[test]
fn ready_inside_every_bound() {
    let (points, face) = face_of_sixty();
    assert_eq!(ready_of(&points, &face), READY);
    let turned = FaceSpec {
        yaw: 25.0,
        pitch: -10.0,
        roll: 5.0,
        centre: [500.0, 300.0],
        eye_distance: 50.0,
    };
    let (points, face) = plausible_face(turned, size()).unwrap();
    assert_eq!(ready_of(&points, &face), READY, "turned by 25 degrees");
    assert_eq!(verdict(INSIDE), READY);
}

#[test]
fn not_ready_without_a_detection() {
    let (points, face) = face_of_sixty();
    let predicted = Observation::Predicted {
        lost_for: std::time::Duration::from_millis(33),
    };
    let face = retracked(&face, 0.9, predicted);
    assert_eq!(ready_of(&points, &face), NOT_READY);
}

#[test]
fn the_score_has_a_keep_and_a_start_bound() {
    let (points, face) = face_of_sixty();
    let at = |score| ready_of(&points, &retracked(&face, score, face.observation()));
    assert_eq!(at(SCORE_START), READY, "at the start score");
    assert_eq!(at(SCORE_START.next_down()), KEEP_ONLY, "just below it");
    assert_eq!(at(SCORE_MIN), KEEP_ONLY, "at the keep score");
    assert_eq!(at(SCORE_MIN.next_down()), NOT_READY, "just below it");
    assert_eq!(at(0.0), NOT_READY);
}

#[test]
fn start_score_is_above_keep_score() {
    const { assert!(SCORE_START > SCORE_MIN) };
}

/// A non-finite depth on a point the five-point error does not read
/// fails the pose alone. A face under 12 px between the eye corners fails
/// it too (and is also under the size floor).
#[test]
fn not_ready_when_the_pose_fails() {
    let (mut points, face) = face_of_sixty();
    points[10].z = f32::NAN;
    assert!(face_pose(&points, size()).is_err());
    let error = five_point_error(&face, &points);
    assert!(matches!(error, Some(v) if v <= FM_START), "{error:?}");
    assert_eq!(ready_of(&points, &face), NOT_READY);
    let (points, face) = centred_face(11.0);
    assert!(face_pose(&points, size()).is_err());
    assert_eq!(ready_of(&points, &face), NOT_READY, "eyes 11 px apart");
}

#[test]
fn not_ready_above_the_five_point_error() {
    let (points, face) = face_of_sixty();
    let shifted = moved(&points, [0.55 * smaller_eyes(&points, &face), 0.0]);
    let error = five_point_error(&face, &shifted);
    assert!(matches!(error, Some(v) if v > FM_KEEP), "{error:?}");
    let yaw = gate_yaw(&shifted);
    assert!(matches!(yaw, Some(v) if v.abs() <= YAW_START), "{yaw:?}");
    assert_eq!(ready_of(&shifted, &face), NOT_READY);
    let error = |e| {
        verdict(Measures {
            error: Some(e),
            ..INSIDE
        })
    };
    assert_eq!(error(FM_KEEP), KEEP_ONLY, "at the keep bound");
    assert_eq!(error(FM_KEEP.next_up()), NOT_READY, "just above");
}

#[test]
fn ready_but_not_ready_to_start_between_the_keep_and_start_bounds_of_the_error() {
    let (points, face) = face_of_sixty();
    let shifted = moved(&points, [0.38 * smaller_eyes(&points, &face), 0.0]);
    let error = five_point_error(&face, &shifted);
    assert!(
        matches!(error, Some(v) if v > FM_START && v <= FM_KEEP),
        "{error:?}"
    );
    let yaw = gate_yaw(&shifted);
    assert!(matches!(yaw, Some(v) if v.abs() <= YAW_START), "{yaw:?}");
    assert_eq!(ready_of(&shifted, &face), KEEP_ONLY);
    let error = |e| {
        verdict(Measures {
            error: Some(e),
            ..INSIDE
        })
    };
    assert_eq!(error(FM_START), READY, "at the start bound");
    assert_eq!(error(FM_START.next_up()), KEEP_ONLY, "just above");
}

/// Through the measures: a plausible face turned past the keep bound is not
/// fitted closely enough by `face_pose` to place it on either side.
/// Written in terms of the constant: it holds for any value of it.
#[test]
fn not_ready_beyond_the_yaw() {
    let yaw = |y| {
        verdict(Measures {
            yaw: Some(y),
            ..INSIDE
        })
    };
    for sign in [1.0_f32, -1.0] {
        assert_eq!(yaw(sign * YAW_KEEP), KEEP_ONLY, "at the keep bound, {sign}");
        assert_eq!(yaw(sign * YAW_KEEP.next_up()), NOT_READY, "beyond, {sign}");
        assert_eq!(yaw(sign * 90.0), NOT_READY);
    }
}

/// A plausible face turned by 70 degrees either way (60 px between the
/// eyes, at the picture's centre). Measured: it reads 62.43 and -62.70
/// against the ray, with an error of at most 0.007 and n of 63 px, so only
/// the yaw can refuse it.
#[test]
fn not_ready_for_a_plausible_face_turned_beyond_the_keep_bound() {
    for yaw in [70.0_f32, -70.0] {
        let (points, face) = turned_face(yaw);
        let read = gate_yaw(&points);
        assert!(
            matches!(read, Some(v) if v.abs() > YAW_KEEP),
            "{yaw}: {read:?}"
        );
        let error = five_point_error(&face, &points);
        assert!(
            matches!(error, Some(v) if v <= FM_START),
            "{yaw}: {error:?}"
        );
        assert!(smaller_eyes(&points, &face) >= N_START, "{yaw}");
        assert_eq!(ready_of(&points, &face), NOT_READY, "{yaw}");
    }
}

/// Turned by 47 degrees either way: it reads between the start and keep
/// bounds (measured 41.90 and -41.75), so it keeps a mask and starts none.
#[test]
fn ready_but_not_ready_to_start_for_a_plausible_face_turned_between_the_bounds() {
    for yaw in [47.0_f32, -47.0] {
        let (points, face) = turned_face(yaw);
        let read = gate_yaw(&points);
        let between = read.is_some_and(|v| v.abs() > YAW_START && v.abs() <= YAW_KEEP);
        assert!(between, "{yaw}: {read:?}");
        let error = five_point_error(&face, &points);
        assert!(
            matches!(error, Some(v) if v <= FM_START),
            "{yaw}: {error:?}"
        );
        assert!(smaller_eyes(&points, &face) >= N_START, "{yaw}");
        assert_eq!(ready_of(&points, &face), KEEP_ONLY, "{yaw}");
    }
}

/// A plausible face turned by `yaw` alone, 60 px between the eyes, at the
/// picture's centre.
fn turned_face(yaw: f32) -> ([MeshPoint; MESH_POINTS], FaceTrack) {
    let spec = FaceSpec {
        yaw,
        pitch: 0.0,
        roll: 0.0,
        centre: [640.0, 360.0],
        eye_distance: 60.0,
    };
    plausible_face(spec, size()).unwrap()
}

/// Written in terms of the constants (but for 42.0, between the values the
/// turn bounds have): it holds for any value of them.
#[test]
fn ready_but_not_ready_to_start_between_the_keep_and_start_bounds_of_the_yaw() {
    let yaw = |y| {
        verdict(Measures {
            yaw: Some(y),
            ..INSIDE
        })
    };
    for sign in [1.0_f32, -1.0] {
        assert_eq!(yaw(sign * YAW_START), READY, "at the start bound, {sign}");
        assert_eq!(yaw(sign * YAW_START.next_up()), KEEP_ONLY, "beyond, {sign}");
        assert_eq!(yaw(sign * 42.0), KEEP_ONLY);
    }
}

/// The turn bounds by their values. 38.44 and 45.0 as `f32` literals are
/// the constants exactly; 38.45 and 45.01 lie above them by more than one
/// `f32` step.
#[test]
fn the_turn_bounds_are_45_and_38_44() {
    let yaw = |y| {
        verdict(Measures {
            yaw: Some(y),
            ..INSIDE
        })
    };
    for sign in [1.0_f32, -1.0] {
        assert_eq!(yaw(sign * 38.44), READY, "38.44, {sign}");
        assert_eq!(yaw(sign * 38.45), KEEP_ONLY, "38.45, {sign}");
        assert_eq!(yaw(sign * 45.0), KEEP_ONLY, "45.0, {sign}");
        assert_eq!(yaw(sign * 45.01), NOT_READY, "45.01, {sign}");
    }
    assert_eq!(yaw(0.0), READY);
}

/// The start score by its value, ADR-0004's amendment of 2026-12-08.
#[test]
fn the_start_score_is_0_84() {
    assert_eq!(SCORE_START.to_bits(), 0.84_f32.to_bits());
}

/// Read yaws at which the mask stopped short of the nose on a recording.
#[test]
fn read_yaws_at_which_the_mask_stopped_short_of_the_nose_are_refused() {
    let yaw = |y| {
        verdict(Measures {
            yaw: Some(y),
            ..INSIDE
        })
    };
    for sign in [1.0_f32, -1.0] {
        assert_eq!(yaw(sign * 47.5), NOT_READY, "47.5, {sign}");
        assert_eq!(yaw(sign * 50.3), NOT_READY, "50.3, {sign}");
    }
}

/// Through the measures: the size floor on the smaller eye distance
/// (16 px) refuses every face whose pose sees 12 to 13.5 px between the
/// eye corners, so the pose's term is set apart here.
#[test]
fn a_face_between_the_pose_floor_and_the_start_size_is_ready_but_not_ready_to_start() {
    let eye = |e| {
        verdict(Measures {
            pose_eye_distance: Some(e),
            ..INSIDE
        })
    };
    assert_eq!(eye(11.99), NOT_READY, "under the pose's floor");
    assert_eq!(eye(12.0), KEEP_ONLY, "at the pose's floor");
    assert_eq!(eye(13.0), KEEP_ONLY);
    assert_eq!(
        eye(EYE_START.next_down()),
        KEEP_ONLY,
        "just under the start size"
    );
    assert_eq!(eye(EYE_START), READY, "at the start size");
}

#[test]
fn not_ready_under_the_size_floor() {
    let size_of = |n| {
        verdict(Measures {
            smaller_eye_distance: Some(n),
            ..INSIDE
        })
    };
    assert_eq!(size_of(15.9), NOT_READY);
    assert_eq!(size_of(N_FLOOR.next_down()), NOT_READY, "just under");
    assert_eq!(size_of(N_FLOOR), KEEP_ONLY, "at the floor");
    let (points, face) = centred_face(14.0);
    let n = smaller_eyes(&points, &face);
    assert!(n < N_FLOOR, "{n}");
    only_the_size_decides(&points, &face);
    assert_eq!(ready_of(&points, &face), NOT_READY, "n {n}");
}

#[test]
fn ready_but_not_ready_to_start_between_the_floor_and_the_start_size() {
    let size_of = |n| {
        verdict(Measures {
            smaller_eye_distance: Some(n),
            ..INSIDE
        })
    };
    for n in [16.0, 17.0, 17.93] {
        assert_eq!(size_of(n), KEEP_ONLY, "{n}");
    }
    let (points, face) = centred_face(16.0);
    let n = smaller_eyes(&points, &face);
    assert!((N_FLOOR..N_START).contains(&n), "{n}");
    only_the_size_decides(&points, &face);
    assert_eq!(ready_of(&points, &face), KEEP_ONLY, "n {n}");
}

#[test]
fn not_ready_to_start_at_the_floor_but_ready_to_keep() {
    let at_the_floor = Measures {
        smaller_eye_distance: Some(N_FLOOR),
        ..INSIDE
    };
    assert_eq!(verdict(at_the_floor), KEEP_ONLY);
}

#[test]
fn ready_to_start_from_the_start_size_and_not_just_under_it() {
    let size_of = |n| {
        verdict(Measures {
            smaller_eye_distance: Some(n),
            ..INSIDE
        })
    };
    assert_eq!(size_of(N_START), READY, "at the start size");
    assert_eq!(size_of(N_START.next_down()), KEEP_ONLY, "just under");
    assert_eq!(size_of(17.93), KEEP_ONLY);
}

#[test]
fn ready_to_start_needs_n_at_least_n_start_even_with_pose_eye_above_e_start() {
    let small_n = Measures {
        pose_eye_distance: Some(30.0),
        smaller_eye_distance: Some(17.9),
        ..INSIDE
    };
    assert_eq!(verdict(small_n), KEEP_ONLY);
}

/// The detector's eyes drawn in to 15 px while the landmarks' stay above
/// the floor: the smaller of the two decides, so the face is refused.
#[test]
fn not_ready_when_the_detectors_eye_distance_is_under_the_floor_and_the_landmarks_is_not() {
    let (points, face) = centred_face(20.0);
    assert_eq!(ready_of(&points, &face), READY, "the face as made");
    let Observation::Detected(mut five) = face.observation() else {
        panic!("plausible_face's track is detected");
    };
    let (d_det, _) = eye_distances(&face, &points).unwrap();
    let inward = ((d_det - 15.0) / 2.0).round() as i32;
    five.right_eye.x += inward;
    five.left_eye.x -= inward;
    let narrowed = retracked(&face, face.score(), Observation::Detected(five));
    let (d_det, d_lm) = eye_distances(&narrowed, &points).unwrap();
    assert!(
        d_det < N_FLOOR && d_lm >= N_FLOOR,
        "d_det {d_det}, d_lm {d_lm}"
    );
    only_the_size_decides(&points, &narrowed);
    assert_eq!(ready_of(&points, &narrowed), NOT_READY);
}

/// The mirror: the landmarks' two eye lists pulled towards each other so
/// that their distance falls under the floor while the detector's stays
/// above it. The smaller of the two decides, so the face is refused.
#[test]
fn not_ready_when_the_landmarks_eye_distance_is_under_the_floor_and_the_detectors_is_not() {
    let (mut points, face) = centred_face(20.0);
    assert_eq!(ready_of(&points, &face), READY, "the face as made");
    let (_, d_lm) = eye_distances(&face, &points).unwrap();
    let inward = (d_lm - 15.0) / 2.0;
    for i in RIGHT_EYE {
        points[i].x += inward;
    }
    for i in LEFT_EYE {
        points[i].x -= inward;
    }
    let (d_det, d_lm) = eye_distances(&face, &points).unwrap();
    assert!(
        d_lm < N_FLOOR && d_det >= N_FLOOR,
        "d_det {d_det}, d_lm {d_lm}"
    );
    only_the_size_decides(&points, &face);
    assert_eq!(ready_of(&points, &face), NOT_READY);
}

/// Each measure missing in turn, the others inside every bound.
#[test]
fn a_missing_measure_is_never_ready() {
    for missing in 0..5 {
        assert_eq!(verdict(with_measure(missing, None)), NOT_READY, "{missing}");
    }
}

#[test]
fn non_finite_measures_are_not_ready() {
    for which in 0..5 {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let m = with_measure(which, Some(bad));
            assert_eq!(verdict(m), NOT_READY, "measure {which} at {bad}");
        }
    }
}

/// [`INSIDE`] with measure `which` (in the order of [`Measures`]'s
/// fields) set to `value`.
fn with_measure(which: usize, value: Option<f32>) -> Measures {
    let mut m = INSIDE;
    let field = match which {
        0 => &mut m.score,
        1 => &mut m.pose_eye_distance,
        2 => &mut m.smaller_eye_distance,
        3 => &mut m.error,
        _ => &mut m.yaw,
    };
    *field = value;
    m
}

/// The follower zeroes the points of a face it did not find; such points
/// never pass (presence is the caller's contract, `mask_ready`'s doc).
#[test]
fn zeroed_points_are_not_ready() {
    let (_, face) = face_of_sixty();
    assert_eq!(ready_of(&[ZERO; MESH_POINTS], &face), NOT_READY);
}

/// No state: a face gives the same answer whether the call before was
/// for itself, for a refused face, for a face kept but not started, or
/// for none.
#[test]
fn mask_ready_gives_the_same_answer_whatever_came_before() {
    let (points, face) = face_of_sixty();
    let n = smaller_eyes(&points, &face);
    let kept = moved(&points, [0.38 * n, 0.0]);
    let refused = moved(&points, [0.55 * n, 0.0]);
    let first = [
        ready_of(&points, &face),
        ready_of(&kept, &face),
        ready_of(&refused, &face),
    ];
    assert_eq!(first, [READY, KEEP_ONLY, NOT_READY]);
    let orders = [[2, 0, 1], [1, 2, 0], [0, 0, 2], [2, 2, 1], [1, 1, 0]];
    let inputs = [&points, &kept, &refused];
    for order in orders {
        for i in order {
            assert_eq!(ready_of(inputs[i], &face), first[i], "{order:?}");
        }
    }
}

/// The refused-side attacks of the five-point error, against the gate's
/// own keep bound: if `FM_KEEP` were ever raised above about 0.59, scaling
/// to half or twice would pass, and the stated list of what the gate
/// refuses would be false. A failure here is not fixed by changing this
/// test or the constant: it goes back to the rules of slice S5's
/// measurement (issue #406).
#[test]
fn every_refused_attack_exceeds_fm_keep() {
    let (points, face) = face_of_sixty();
    let (_, d_lm) = eye_distances(&face, &points).unwrap();
    exceeds(FM_KEEP, |[x, y]| [2.0 * x, 2.0 * y]);
    exceeds(FM_KEEP, |[x, y]| [0.5 * x, 0.5 * y]);
    exceeds(FM_KEEP, |[x, y]| [-y, x]);
    exceeds(FM_KEEP, |[x, y]| [y, -x]);
    exceeds(FM_KEEP, |[x, y]| [x + d_lm, y]);
    exceeds(FM_KEEP, |[x, y]| [x, y + d_lm]);
    exceeds(FM_KEEP, |[x, y]| [-x, y]);
}

fn any_measure() -> impl Strategy<Value = Option<f32>> {
    prop::option::of(prop_oneof![
        3 => -100.0_f32..100.0,
        1 => any::<f32>(),
    ])
}

proptest! {
    #[test]
    fn ready_to_start_implies_ready(
        score in any_measure(),
        pose_eye_distance in any_measure(),
        smaller_eye_distance in any_measure(),
        error in any_measure(),
        yaw in any_measure(),
    ) {
        let r = verdict(Measures { score, pose_eye_distance, smaller_eye_distance, error, yaw });
        prop_assert!(!r.ready_to_start || r.ready);
    }

    /// A higher score never makes the verdict worse. `inside` puts the
    /// other measures inside every start bound, so the score decides.
    #[test]
    fn a_higher_score_is_never_worse(
        scores in (0.0_f32..1.0, 0.0_f32..1.0),
        inside in any::<bool>(),
        pose_eye_distance in any_measure(),
        smaller_eye_distance in any_measure(),
        error in any_measure(),
        yaw in any_measure(),
    ) {
        let (a, b) = (scores.0.min(scores.1), scores.0.max(scores.1));
        let rest = if inside {
            INSIDE
        } else {
            Measures { score: None, pose_eye_distance, smaller_eye_distance, error, yaw }
        };
        let low = verdict(Measures { score: Some(a), ..rest });
        let high = verdict(Measures { score: Some(b), ..rest });
        prop_assert!(!low.ready || high.ready, "{a} {b}");
        prop_assert!(!low.ready_to_start || high.ready_to_start, "{a} {b}");
    }
}

proptest! {
    // 64 cases: each builds 478 points and fits a pose, so the default 256
    // took about 1.8 s in a debug build; 64 keep it under 1 s
    // (`testing.md`).
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn mask_ready_is_not_ready_for_non_finite_points_and_does_not_panic(
        coordinates in prop::collection::vec(any::<f32>(), MESH_POINTS * 3),
        detected in prop::array::uniform10(any::<i32>()),
        corner in (any::<i32>(), any::<i32>()),
        sides in (any::<u32>(), any::<u32>()),
        score in 0.0_f32..=1.0,
        bad_point in 0..MESH_POINTS,
        bad_axis in 0_usize..3,
        bad in prop_oneof![Just(f32::NAN), Just(f32::INFINITY), Just(f32::NEG_INFINITY)],
    ) {
        let mut landmarks = [ZERO; MESH_POINTS];
        for (p, xyz) in landmarks.iter_mut().zip(coordinates.as_chunks::<3>().0) {
            *p = MeshPoint { x: xyz[0], y: xyz[1], z: xyz[2] };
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
        let face = FaceTrack::new(TrackId(1), rect, score, Observation::Detected(five)).unwrap();
        let as_given = ready_of(&landmarks, &face);
        prop_assert!(!as_given.ready_to_start || as_given.ready);
        let target = &mut landmarks[bad_point];
        *[&mut target.x, &mut target.y, &mut target.z][bad_axis] = bad;
        prop_assert_eq!(ready_of(&landmarks, &face), NOT_READY);
    }
}
