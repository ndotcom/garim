// SPDX-License-Identifier: GPL-3.0-or-later
//! The tracking crop and the smoothing with a scripted landmark run in place
//! of the model.

use std::cell::Cell;
use std::time::Duration;

use garim_core::test_support::fixed_generation;
use garim_core::{
    FaceLandmarks, FrameBuffer, FrameSize, LandmarkPoint, Observation, PixelFormat, PixelRect,
    Recovery, Stage,
};
use proptest::prelude::*;

use super::*;

const ZERO_POINT: MeshPoint = MeshPoint {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};
const RUN_FAILED: StageError = StageError {
    stage: Stage::Pose,
    recovery: Recovery::Retry,
};
const BAD_TARGETS: StageError = RUN_FAILED;

/// What one scripted run answers: points and a logit, or an error.
type Answer = Result<(Points, f32), StageError>;

/// The stamp of a frame of capture generation `generation`, number
/// `sequence`, captured at `millis`.
fn stamp_of(generation: u64, sequence: u64, millis: u64) -> FrameStamp {
    let size = FrameSize::new(8, 8).unwrap();
    let buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let time = CaptureTime::from_duration(Duration::from_millis(millis));
    buffer
        .frame(fixed_generation(generation), sequence, time)
        .stamp()
}

/// Generation 1, frame number = capture time in milliseconds.
fn stamp(millis: u64) -> FrameStamp {
    stamp_of(1, millis, millis)
}

fn point([x, y]: [i32; 2]) -> LandmarkPoint {
    LandmarkPoint { x, y }
}

/// A detected track `id` with box (x, y, width, height) and the subject's
/// right and left eye.
fn track_with(id: u32, rect: [i32; 4], right: [i32; 2], left: [i32; 2]) -> FaceTrack {
    let landmarks = FaceLandmarks {
        right_eye: point(right),
        left_eye: point(left),
        nose_tip: point([(right[0] + left[0]) / 2, right[1] + 40]),
        mouth_right: point([right[0], right[1] + 80]),
        mouth_left: point([left[0], left[1] + 80]),
    };
    let [x, y, width, height] = rect;
    let rect = PixelRect {
        x,
        y,
        width: width as u32,
        height: height as u32,
    };
    FaceTrack::new(TrackId(id), rect, 0.9, Observation::Detected(landmarks)).unwrap()
}

/// An upright detected face: box (500, 300, 200, 240), eyes on one row.
fn track(id: u32) -> FaceTrack {
    track_with(id, [500, 300, 200, 240], [560, 380], [640, 380])
}

/// The crop `track` gives: centre (600, 420), 300 x 360, upright.
fn track_crop() -> LandmarkCrop {
    LandmarkCrop::new([600.0, 420.0], [300.0, 360.0], 0.0).unwrap()
}

/// 478 points on a 22-wide grid spanning exactly `width` x `height` about
/// `centre`, point 33 and point 263 on the centre row at -0.3 and +0.3 of
/// the width (upright), depth 0.1 per index.
fn shape(centre: [f32; 2], width: f32, height: f32) -> Points {
    let mut points = [ZERO_POINT; MESH_POINTS];
    for (k, p) in points.iter_mut().enumerate() {
        let (u, v) = ((k % 22) as f32 / 21.0, (k / 22) as f32 / 21.0);
        *p = MeshPoint {
            x: centre[0] + width * (u - 0.5),
            y: centre[1] + height * (v - 0.5),
            z: 0.1 * k as f32,
        };
    }
    points[33] = MeshPoint {
        x: centre[0] - 0.3 * width,
        y: centre[1],
        z: 0.0,
    };
    points[263] = MeshPoint {
        x: centre[0] + 0.3 * width,
        y: centre[1],
        z: 0.0,
    };
    points
}

/// A face 200 x 200 about (600, 400).
fn face() -> Points {
    shape([600.0, 400.0], 200.0, 200.0)
}

fn present(points: Points) -> Answer {
    Ok((points, 3.0))
}

fn blank() -> [Points; MAX_FOLLOWED] {
    [[ZERO_POINT; MESH_POINTS]; MAX_FOLLOWED]
}

/// Every coordinate of every point is `value`.
fn filled(value: f32) -> [Points; MAX_FOLLOWED] {
    [[MeshPoint {
        x: value,
        y: value,
        z: value,
    }; MESH_POINTS]; MAX_FOLLOWED]
}

fn is_zero(points: &Points) -> bool {
    points.iter().all(|p| *p == ZERO_POINT)
}

type Outcome = Result<[Option<Followed>; MAX_FOLLOWED], StageError>;

/// One `follow` with a run that answers its n-th call with `answers[n]`;
/// the outcome and the crops the run was given, in order.
fn step(
    follower: &mut LandmarkFollower,
    stamp: FrameStamp,
    targets: &[&FaceTrack],
    answers: &[Answer],
    out: &mut [Points; MAX_FOLLOWED],
) -> (Outcome, Vec<LandmarkCrop>) {
    let mut crops = Vec::new();
    let outcome = follower.follow(
        stamp,
        targets,
        |crop, points| {
            let answer = answers[crops.len()];
            crops.push(crop);
            let (answer, logit) = answer?;
            *points = answer;
            Ok(logit)
        },
        out,
    );
    (outcome, crops)
}

/// `step` for a frame whose outcome must be `Ok`; the crops.
#[track_caller]
fn step_ok(
    follower: &mut LandmarkFollower,
    stamp: FrameStamp,
    targets: &[&FaceTrack],
    answers: &[Answer],
    out: &mut [Points; MAX_FOLLOWED],
) -> Vec<LandmarkCrop> {
    let (outcome, crops) = step(follower, stamp, targets, answers, out);
    assert!(outcome.is_ok(), "{outcome:?}");
    crops
}

/// A filter table as `new` and every free leave it: every cell started at 0.
fn started_at_zero(filters: &Filters) -> bool {
    filters
        .iter()
        .flatten()
        .all(|cell| *cell == OneEuro::start(0.0))
}

/// Whether the follower holds nothing about any face.
fn holds_nothing(follower: &LandmarkFollower) -> bool {
    follower.faces.iter().all(Option::is_none)
        && follower.filters.iter().all(|f| started_at_zero(f))
}

const DETECTED: Option<Followed> = Some(Followed::Landmarks(CropSource::Detection));
const TRACKED: Option<Followed> = Some(Followed::Landmarks(CropSource::Tracked));
const NOT_PRESENT: Option<Followed> = Some(Followed::NotPresent);

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

/// Centre, size and direction of `crop` within 1e-4 of the given.
fn crop_is(crop: LandmarkCrop, centre: [f32; 2], size: [f32; 2], direction: [f32; 2]) -> bool {
    close(crop.centre[0], centre[0])
        && close(crop.centre[1], centre[1])
        && close(crop.size[0], size[0])
        && close(crop.size[1], size[1])
        && close(crop.cos, direction[0])
        && close(crop.sin, direction[1])
}

/// A follower that has followed `track(1)` with `face()` at 0 ms.
fn following_one() -> LandmarkFollower {
    let mut follower = LandmarkFollower::new();
    let (outcome, _) = step(
        &mut follower,
        stamp(0),
        &[&track(1)],
        &[present(face())],
        &mut blank(),
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    follower
}

#[test]
fn landmark_tracking_follows_cover_policy_when_model_returns_nothing() {
    let mut follower = following_one();
    let mut out = filled(7.0);
    let (outcome, crops) = step(
        &mut follower,
        stamp(33),
        &[&track(1)],
        &[Ok((face(), -14.0))],
        &mut out,
    );
    assert_eq!(outcome, Ok([NOT_PRESENT, None]));
    assert_eq!(crops.len(), 1);
    assert!(holds_nothing(&follower));
    assert!(out.iter().all(is_zero));

    let (outcome, crops) = step(
        &mut follower,
        stamp(66),
        &[&track(1)],
        &[present(face())],
        &mut out,
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert!(crops == [track_crop()]);
}

#[test]
fn landmark_tracking_sends_neutral_frame_when_model_errors_or_times_out() {
    for error in [
        RUN_FAILED,
        StageError {
            stage: Stage::Pose,
            recovery: Recovery::Restart,
        },
    ] {
        let mut follower = following_one();
        let mut out = filled(7.0);
        let (outcome, _) = step(
            &mut follower,
            stamp(33),
            &[&track(1)],
            &[Err(error)],
            &mut out,
        );
        assert_eq!(outcome, Err(error));
        assert!(out.iter().all(is_zero));
        assert!(is_zero(&follower.raw));
        // No `clear()`: the follower has forgotten the face by itself.
        assert!(holds_nothing(&follower));
    }
}

#[test]
fn first_frame_of_a_target_is_cropped_from_its_detection_one_and_a_half_times_unsquared() {
    let mut follower = LandmarkFollower::new();
    let (outcome, crops) = step(
        &mut follower,
        stamp(0),
        &[&track(1)],
        &[present(face())],
        &mut blank(),
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert_eq!(crops.len(), 1);
    assert!(crop_is(
        crops[0],
        [600.0, 420.0],
        [300.0, 360.0],
        [1.0, 0.0]
    ));
}

#[test]
fn detection_crop_turns_with_the_eye_line_from_the_subjects_right_eye() {
    let h = std::f32::consts::FRAC_1_SQRT_2;
    for (right, left, direction) in [
        ([560, 380], [640, 460], [h, h]),
        ([640, 460], [560, 380], [-h, -h]),
        ([600, 380], [600, 300], [0.0, -1.0]),
    ] {
        let mut follower = LandmarkFollower::new();
        let target = track_with(1, [500, 300, 200, 240], right, left);
        let (_, crops) = step(
            &mut follower,
            stamp(0),
            &[&target],
            &[present(face())],
            &mut blank(),
        );
        assert!(crop_is(crops[0], [600.0, 420.0], [300.0, 360.0], direction));
    }
}

#[test]
fn coincident_detection_eyes_give_an_upright_crop() {
    let mut follower = LandmarkFollower::new();
    let target = track_with(1, [500, 300, 200, 240], [600, 380], [600, 380]);
    let (outcome, crops) = step(
        &mut follower,
        stamp(0),
        &[&target],
        &[present(face())],
        &mut blank(),
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert!(crop_is(
        crops[0],
        [600.0, 420.0],
        [300.0, 360.0],
        [1.0, 0.0]
    ));
}

/// The crop the run is given in the frame after `points` were found.
fn next_crop_after(points: Points) -> Option<LandmarkCrop> {
    let mut follower = LandmarkFollower::new();
    let target = track(1);
    step_ok(
        &mut follower,
        stamp(0),
        &[&target],
        &[present(points)],
        &mut blank(),
    );
    let (_, crops) = step(
        &mut follower,
        stamp(33),
        &[&target],
        &[present(points)],
        &mut blank(),
    );
    crops.first().copied()
}

#[test]
fn next_crop_is_the_raw_landmarks_bounds_square_long_times_one_and_a_half() {
    let crop = next_crop_after(shape([610.0, 400.0], 180.0, 220.0)).unwrap();
    assert!(crop_is(crop, [610.0, 400.0], [330.0, 330.0], [1.0, 0.0]));
    let crop = next_crop_after(shape([610.0, 400.0], 240.0, 100.0)).unwrap();
    assert!(crop_is(crop, [610.0, 400.0], [360.0, 360.0], [1.0, 0.0]));
}

#[test]
fn next_crop_turns_from_landmark_33_to_263() {
    let mut points = shape([610.0, 400.0], 180.0, 220.0);
    points[33].x = 560.0;
    points[33].y = 400.0;
    points[263].x = 640.0;
    points[263].y = 460.0;
    let crop = next_crop_after(points).unwrap();
    assert!(crop_is(crop, [610.0, 400.0], [330.0, 330.0], [0.8, 0.6]));
}

#[test]
fn next_crop_is_taken_from_raw_not_smoothed_points() {
    let mut follower = following_one();
    let moved = shape([660.0, 400.0], 300.0, 300.0);
    let mut out = blank();
    step_ok(
        &mut follower,
        stamp(33),
        &[&track(1)],
        &[present(moved)],
        &mut out,
    );
    // The smoothed points lag the raw ones, so the two give different crops.
    assert!(out[0][0].x != moved[0].x);
    let (_, crops) = step(
        &mut follower,
        stamp(66),
        &[&track(1)],
        &[present(moved)],
        &mut out,
    );
    assert!(crop_is(
        crops[0],
        [660.0, 400.0],
        [450.0, 450.0],
        [1.0, 0.0]
    ));
}

#[test]
fn landmark_bounds_include_points_left_of_and_above_the_origin() {
    let crop = next_crop_after(shape([-100.0, -100.0], 100.0, 80.0)).unwrap();
    assert!(crop_is(crop, [-100.0, -100.0], [150.0, 150.0], [1.0, 0.0]));
}

#[test]
fn a_next_crop_that_is_refused_keeps_no_state_but_returns_landmarks() {
    // Every point at one place: a crop of side 0, which `LandmarkCrop` refuses.
    let points = [MeshPoint {
        x: 600.0,
        y: 400.0,
        z: 1.0,
    }; MESH_POINTS];
    let mut follower = LandmarkFollower::new();
    let mut out = blank();
    let (outcome, _) = step(
        &mut follower,
        stamp(0),
        &[&track(1)],
        &[present(points)],
        &mut out,
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert!(out[0] == points);
    assert!(holds_nothing(&follower));
    let (outcome, crops) = step(
        &mut follower,
        stamp(33),
        &[&track(1)],
        &[present(face())],
        &mut out,
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert!(crops == [track_crop()]);
}

#[test]
fn crop_from_a_vector_is_normalised_and_refuses_a_zero_vector() {
    let (centre, size) = ([600.0, 400.0], [300.0, 300.0]);
    let of = |direction| LandmarkCrop::from_vector(centre, size, direction);
    assert!(of([3.0, 0.0]) == of([1.0, 0.0]));
    assert!(of([0.0, -3.0]) == of([0.0, -1.0]));
    let long = of([1.8, 2.4]).unwrap();
    assert!(crop_is(long, centre, size, [0.6, 0.8]));
    for direction in [
        [0.0, 0.0],
        [1e-7, 0.0],
        [f32::NAN, 1.0],
        [f32::INFINITY, 0.0],
        [f32::MAX, f32::MAX],
    ] {
        assert!(of(direction).is_none(), "{direction:?}");
    }
    assert!(LandmarkCrop::from_vector(centre, [0.5, 300.0], [1.0, 0.0]).is_none());
    assert!(LandmarkCrop::from_vector([1e6, 0.0], size, [1.0, 0.0]).is_none());
    assert!(LandmarkCrop::from_vector([f32::NAN, 0.0], size, [1.0, 0.0]).is_none());
}

/// A face cut by the frame's right edge (1280 px): the detector's box is
/// clamped to the frame, so the first crop is centred on the visible part,
/// not on the face, and the crops after it follow the landmarks.
#[test]
fn a_face_first_seen_at_the_frame_edge_is_cropped_from_its_clamped_box() {
    let target = track_with(1, [1180, 300, 100, 240], [1220, 380], [1300, 380]);
    let mut follower = LandmarkFollower::new();
    let (_, crops) = step(
        &mut follower,
        stamp(0),
        &[&target],
        &[present(face())],
        &mut blank(),
    );
    assert!(crop_is(
        crops[0],
        [1230.0, 420.0],
        [150.0, 360.0],
        [1.0, 0.0]
    ));
}

#[test]
fn a_refused_detection_crop_gives_not_present_without_a_run() {
    // A box of width 0: a crop of width 0, which `LandmarkCrop` refuses.
    let target = track_with(1, [500, 300, 0, 240], [560, 380], [640, 380]);
    let mut follower = LandmarkFollower::new();
    let mut out = filled(7.0);
    let (outcome, crops) = step(
        &mut follower,
        stamp(0),
        &[&target],
        &[present(face())],
        &mut out,
    );
    assert_eq!(outcome, Ok([NOT_PRESENT, None]));
    assert!(crops.is_empty());
    assert!(holds_nothing(&follower));
    assert!(out.iter().all(is_zero));
}

#[test]
fn presence_logit_zero_is_not_present() {
    let mut follower = LandmarkFollower::new();
    let (outcome, _) = step(
        &mut follower,
        stamp(0),
        &[&track(1)],
        &[Ok((face(), 0.0))],
        &mut blank(),
    );
    assert_eq!(outcome, Ok([NOT_PRESENT, None]));
    let (outcome, _) = step(
        &mut follower,
        stamp(33),
        &[&track(1)],
        &[Ok((face(), f32::MIN_POSITIVE))],
        &mut blank(),
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
}

#[test]
fn after_a_lost_face_the_next_frame_runs_once_on_the_detection_crop() {
    let mut follower = following_one();
    let tracked = next_crop_after(face()).unwrap();
    let lost = Ok((face(), -1.0));
    let (outcome, crops) = step(
        &mut follower,
        stamp(33),
        &[&track(1)],
        &[lost, present(face())],
        &mut blank(),
    );
    assert_eq!(outcome, Ok([NOT_PRESENT, None]));
    assert!(crops == [tracked]);
    let (outcome, crops) = step(
        &mut follower,
        stamp(66),
        &[&track(1)],
        &[present(face()), present(face())],
        &mut blank(),
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert!(crops == [track_crop()]);
}

#[test]
fn first_landmarks_of_a_face_pass_unsmoothed() {
    let mut follower = LandmarkFollower::new();
    let mut out = blank();
    step_ok(
        &mut follower,
        stamp(0),
        &[&track(1)],
        &[present(face())],
        &mut out,
    );
    assert!(out[0] == face());
}

/// The corner point 0 of three faces about (600, 400) of side 200, 260 and
/// 340, at 0, 50 and 100 ms: its x goes 500, 470, 430. MediaPipe's One Euro
/// filter with min cutoff 0.05, beta 80 and derivative cutoff 1, its value
/// scaled by one over the RAW points' object scale (the mean of their
/// bounds' sides: 260, then 340), worked in double precision:
///
/// - `alpha(1 Hz, 0.05 s) = 1 / (1 + 1 / (2π · 0.05)) = 0.239057`.
/// - 50 ms: raw speed `-30 / 260 / 0.05 = -2.307692`; speed `0.239057 ·
///   -2.307692 = -0.551671`; cutoff `0.05 + 80 · 0.551671 = 44.18364`;
///   `alpha = 0.932799`; value `500 + 0.932799 · -30 = 472.01603`.
/// - 100 ms: raw speed `-40 / 340 / 0.05 = -2.352941`; speed `-0.982277`;
///   cutoff `78.63218`; `alpha = 0.961094`; value `431.63467`.
///
/// The scale taken from the smoothed points instead (side 200, then about
/// 256) gives 471.5756 at 50 ms, outside the tolerance.
#[test]
fn smoothing_follows_mediapipes_one_euro_on_a_scripted_move() {
    let mut follower = LandmarkFollower::new();
    let mut out = blank();
    let mut corner_x = Vec::new();
    for (millis, side) in [(0, 200.0), (50, 260.0), (100, 340.0)] {
        let (outcome, _) = step(
            &mut follower,
            stamp(millis),
            &[&track(1)],
            &[present(shape([600.0, 400.0], side, side))],
            &mut out,
        );
        assert!(outcome.is_ok());
        corner_x.push(out[0][0].x);
    }
    assert_eq!(corner_x[0], 500.0);
    assert!((corner_x[1] - 472.01603).abs() < 1e-3, "{}", corner_x[1]);
    assert!((corner_x[2] - 431.63467).abs() < 1e-3, "{}", corner_x[2]);
}

#[test]
fn smoothing_step_is_the_capture_time_between_frames() {
    // The same two pictures; frames numbered 1 and 2, or 1 and 7, 50 ms
    // apart; or 1 and 2, 100 ms apart.
    let corner_after = |second: FrameStamp| {
        let mut follower = LandmarkFollower::new();
        let mut out = blank();
        let first = present(shape([600.0, 400.0], 200.0, 200.0));
        step_ok(
            &mut follower,
            stamp_of(1, 1, 0),
            &[&track(1)],
            &[first],
            &mut out,
        );
        let second_face = present(shape([600.0, 400.0], 260.0, 260.0));
        step_ok(
            &mut follower,
            second,
            &[&track(1)],
            &[second_face],
            &mut out,
        );
        out[0][0].x
    };
    let numbered_2 = corner_after(stamp_of(1, 2, 50));
    let numbered_7 = corner_after(stamp_of(1, 7, 50));
    let later = corner_after(stamp_of(1, 2, 100));
    assert_eq!(numbered_2, numbered_7);
    assert!((numbered_2 - 472.01603).abs() < 1e-3, "{numbered_2}");
    // 100 ms: raw speed -1.153846, speed -0.445234, alpha 0.957286.
    assert!((later - 471.28143).abs() < 1e-3, "{later}");
}

#[test]
fn two_faces_are_smoothed_by_their_own_filters() {
    let right = |k: f32| shape([400.0 + 20.0 * k, 400.0], 200.0, 200.0);
    let left = |k: f32| shape([900.0 - 20.0 * k, 400.0], 200.0, 200.0);
    let (a, b) = (track(1), track(2));
    let mut both = LandmarkFollower::new();
    let (mut alone_a, mut alone_b) = (LandmarkFollower::new(), LandmarkFollower::new());
    let (mut out, mut out_a, mut out_b) = (blank(), blank(), blank());
    for k in 0..4 {
        let at = stamp(33 * k);
        let kf = k as f32;
        // The order of the targets changes from frame to frame.
        let outcome = if k % 2 == 0 {
            step(
                &mut both,
                at,
                &[&a, &b],
                &[present(right(kf)), present(left(kf))],
                &mut out,
            )
            .0
        } else {
            let swapped = step(
                &mut both,
                at,
                &[&b, &a],
                &[present(left(kf)), present(right(kf))],
                &mut out,
            );
            out.swap(0, 1);
            swapped.0
        };
        assert!(outcome.is_ok());
        step_ok(&mut alone_a, at, &[&a], &[present(right(kf))], &mut out_a);
        step_ok(&mut alone_b, at, &[&b], &[present(left(kf))], &mut out_b);
        assert!(out[0] == out_a[0], "frame {k}, face a");
        assert!(out[1] == out_b[0], "frame {k}, face b");
    }
}

#[test]
fn an_object_scale_below_1e_minus_6_passes_raw_and_leaves_the_filters_untouched() {
    // Pinned on the private `smooth`: through `follow` the filters cannot be
    // seen untouched, because points with an object scale below 1e-6 give a
    // next crop under 1 px, which `LandmarkCrop` refuses, so the same call
    // frees the slot and overwrites its filters.
    let mut filters: Box<Filters> = Box::new([[OneEuro::start(5.0); 3]; MESH_POINTS]);
    let before = filters.clone();
    let raw = [MeshPoint {
        x: 600.0,
        y: 400.0,
        z: 2.0,
    }; MESH_POINTS];
    let degenerate = bounds(&raw);
    let mut out = [ZERO_POINT; MESH_POINTS];
    let last = CaptureTime::from_duration(Duration::from_millis(10));
    let now = CaptureTime::from_duration(Duration::from_millis(43));
    let kept = smooth(&mut filters, &raw, Some(last), now, degenerate, &mut out);
    assert!(out == raw);
    assert!(*filters == *before);
    assert_eq!(kept, last);

    // Through `follow`: a tracked face whose points collapse gets them raw.
    let mut follower = following_one();
    let mut out = blank();
    let (outcome, _) = step(
        &mut follower,
        stamp(33),
        &[&track(1)],
        &[present(raw)],
        &mut out,
    );
    assert_eq!(outcome, Ok([TRACKED, None]));
    assert!(out[0] == raw);
}

#[test]
fn a_frame_earlier_than_the_last_restarts_the_face_without_calling_the_filter() {
    let mut follower = LandmarkFollower::new();
    let mut out = blank();
    step_ok(
        &mut follower,
        stamp(100),
        &[&track(1)],
        &[present(face())],
        &mut out,
    );
    let moved = shape([630.0, 400.0], 210.0, 200.0);
    let (outcome, crops) = step(
        &mut follower,
        stamp(50),
        &[&track(1)],
        &[present(moved)],
        &mut out,
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert!(crops == [track_crop()]);
    assert!(out[0] == moved);
    // The face restarted at 50 ms, so 80 ms is later and tracked.
    let (outcome, _) = step(
        &mut follower,
        stamp(80),
        &[&track(1)],
        &[present(moved)],
        &mut out,
    );
    assert_eq!(outcome, Ok([TRACKED, None]));
}

#[test]
fn a_frame_at_the_same_time_passes_raw_points() {
    let mut follower = following_one();
    let moved = shape([630.0, 400.0], 210.0, 200.0);
    let mut out = blank();
    let (outcome, _) = step(
        &mut follower,
        stamp_of(1, 1, 0),
        &[&track(1)],
        &[present(moved)],
        &mut out,
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert!(out[0] == moved);
}

#[test]
fn a_non_finite_smoothed_value_restarts_the_face_with_raw_points() {
    // The depth of point 0 jumps from -MAX to +MAX: its speed overflows to
    // infinity, while x and y (and so the crop) stay ordinary.
    let mut first = face();
    first[0].z = -f32::MAX;
    let mut second = shape([620.0, 400.0], 200.0, 200.0);
    second[0].z = f32::MAX;
    let mut follower = LandmarkFollower::new();
    let mut out = blank();
    step_ok(
        &mut follower,
        stamp(0),
        &[&track(1)],
        &[present(first)],
        &mut out,
    );
    let (outcome, _) = step(
        &mut follower,
        stamp(33),
        &[&track(1)],
        &[present(second)],
        &mut out,
    );
    assert_eq!(outcome, Ok([TRACKED, None]));
    // Every point raw, not only the one that overflowed.
    assert!(out[0] == second);
    let slot = follower.faces.iter().position(Option::is_some).unwrap();
    let restarted = follower.filters[slot]
        .iter()
        .zip(&second)
        .all(|(cell, p)| *cell == [p.x, p.y, p.z].map(OneEuro::start));
    assert!(restarted);
}

#[test]
fn a_new_capture_generation_forgets_every_face() {
    let mut follower = following_one();
    let moved = shape([630.0, 400.0], 210.0, 200.0);
    let mut out = blank();
    let (outcome, crops) = step(
        &mut follower,
        stamp_of(2, 1, 33),
        &[&track(1)],
        &[present(moved)],
        &mut out,
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert!(crops == [track_crop()]);
    assert!(out[0] == moved);
}

/// `clear` then `follow` in one frame is one of the caller's allowed
/// sequences: it must leave no trace of the face's earlier frame. `face()`
/// at N gives a next crop (300 x 300 about (600, 400)) that differs from
/// the detection crop, so a surviving slot would show in the crop handed
/// to `run` and in smoothed points.
#[test]
fn clear_then_follow_in_one_frame_equals_a_follower_that_never_saw_the_face() {
    let moved = shape([630.0, 400.0], 210.0, 200.0);

    let mut a = following_one();
    a.clear();
    let mut out_a = blank();
    let (outcome_a, crops_a) = step(
        &mut a,
        stamp(33),
        &[&track(1)],
        &[present(moved)],
        &mut out_a,
    );

    let mut b = LandmarkFollower::new();
    let mut out_b = blank();
    let (outcome_b, crops_b) = step(
        &mut b,
        stamp(33),
        &[&track(1)],
        &[present(moved)],
        &mut out_b,
    );

    // All three are compared before the one assertion, so a failure names
    // each that differs: (crops handed to `run`, results, `out`).
    let same = (
        crops_a == crops_b && crops_b == [track_crop()],
        outcome_a == outcome_b && outcome_b == Ok([DETECTED, None]),
        out_a == out_b && out_b[0] == moved,
    );
    assert_eq!(same, (true, true, true));
}

#[test]
fn a_face_that_is_not_a_target_in_a_frame_is_freed() {
    let mut follower = following_one();
    let other = track_with(2, [100, 100, 200, 240], [160, 180], [240, 180]);
    let mut out = blank();
    step_ok(
        &mut follower,
        stamp(33),
        &[&other],
        &[present(shape([200.0, 200.0], 200.0, 200.0))],
        &mut out,
    );
    let moved = shape([630.0, 400.0], 210.0, 200.0);
    let (outcome, crops) = step(
        &mut follower,
        stamp(66),
        &[&track(1)],
        &[present(moved)],
        &mut out,
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert!(crops == [track_crop()]);
    assert!(out[0] == moved);
}

#[test]
fn follow_with_no_targets_frees_every_face() {
    let mut follower = LandmarkFollower::new();
    let other = track_with(2, [100, 100, 200, 240], [160, 180], [240, 180]);
    let answers = [
        present(face()),
        present(shape([200.0, 200.0], 200.0, 200.0)),
    ];
    step_ok(
        &mut follower,
        stamp(0),
        &[&track(1), &other],
        &answers,
        &mut blank(),
    );
    assert!(follower.faces.iter().all(Option::is_some));
    let (outcome, crops) = step(&mut follower, stamp(33), &[], &[], &mut blank());
    assert_eq!(outcome, Ok([None, None]));
    assert!(crops.is_empty());
    assert!(holds_nothing(&follower));
}

#[test]
fn a_freed_face_leaves_no_filter_value() {
    let mut follower = following_one();
    let slot = follower.faces.iter().position(Option::is_some).unwrap();
    assert!(!started_at_zero(&follower.filters[slot]));
    step_ok(&mut follower, stamp(33), &[], &[], &mut blank());
    assert!(follower.faces[slot].is_none());
    assert!(started_at_zero(&follower.filters[slot]));
}

#[test]
fn raw_is_zeroed_when_follow_returns() {
    let mut follower = LandmarkFollower::new();
    step_ok(
        &mut follower,
        stamp(0),
        &[&track(1)],
        &[present(face())],
        &mut blank(),
    );
    assert!(is_zero(&follower.raw));
    step_ok(
        &mut follower,
        stamp(33),
        &[&track(1)],
        &[Ok((face(), -2.0))],
        &mut blank(),
    );
    assert!(is_zero(&follower.raw));
    // A run that wrote its points and then failed.
    let outcome = follower.follow(
        stamp(66),
        &[&track(1)],
        |_, points| {
            *points = face();
            Err(RUN_FAILED)
        },
        &mut blank(),
    );
    assert_eq!(outcome, Err(RUN_FAILED));
    assert!(is_zero(&follower.raw));
}

#[test]
fn a_new_track_id_starts_from_its_detection() {
    let mut follower = following_one();
    let moved = shape([630.0, 400.0], 210.0, 200.0);
    let mut out = blank();
    let (outcome, crops) = step(
        &mut follower,
        stamp(33),
        &[&track(2)],
        &[present(moved)],
        &mut out,
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert!(crops == [track_crop()]);
    assert!(out[0] == moved);
}

/// Frame N tracks `track(1)`; frame N + 1 passes `bad`, which must fail
/// before any run; frame N + 2, with no `clear()`, finds `track(1)` new.
fn bad_targets_fail_and_forget(bad: &[&FaceTrack]) {
    let mut follower = following_one();
    let mut out = filled(7.0);
    let (outcome, crops) = step(
        &mut follower,
        stamp(33),
        bad,
        &[present(face()); 3],
        &mut out,
    );
    assert_eq!(outcome, Err(BAD_TARGETS));
    assert!(crops.is_empty());
    assert!(out.iter().all(is_zero));
    let moved = shape([630.0, 400.0], 210.0, 200.0);
    let (outcome, crops) = step(
        &mut follower,
        stamp(66),
        &[&track(1)],
        &[present(moved)],
        &mut out,
    );
    assert_eq!(outcome, Ok([DETECTED, None]));
    assert!(crops == [track_crop()]);
    assert!(out[0] == moved);
}

#[test]
fn more_than_two_targets_is_an_error_before_any_run() {
    bad_targets_fail_and_forget(&[&track(1), &track(2), &track(3)]);
}

#[test]
fn the_same_track_twice_is_an_error_before_any_run() {
    bad_targets_fail_and_forget(&[&track(1), &track(1)]);
}

#[test]
fn a_predicted_target_is_an_error_before_any_run() {
    let rect = track(1).rect();
    let lost_for = Duration::from_millis(33);
    let predicted =
        FaceTrack::new(TrackId(1), rect, 0.9, Observation::Predicted { lost_for }).unwrap();
    bad_targets_fail_and_forget(&[&predicted]);
}

/// Two faces tracked in frame N; in frame N + 1 the run fails on target
/// `failing`; in frame N + 2, with no `clear()`, both start anew.
fn an_error_on_one_target_forgets_both(failing: usize) {
    let other = track_with(2, [100, 100, 200, 240], [160, 180], [240, 180]);
    let (a, b) = (face(), shape([200.0, 200.0], 200.0, 200.0));
    let mut follower = LandmarkFollower::new();
    let mut out = blank();
    step_ok(
        &mut follower,
        stamp(0),
        &[&track(1), &other],
        &[present(a), present(b)],
        &mut out,
    );
    let mut answers = [present(a), present(b)];
    answers[failing] = Err(RUN_FAILED);
    let (outcome, crops) = step(
        &mut follower,
        stamp(33),
        &[&track(1), &other],
        &answers,
        &mut out,
    );
    assert_eq!(outcome, Err(RUN_FAILED));
    assert_eq!(crops.len(), failing + 1);
    assert!(holds_nothing(&follower));
    let (a2, b2) = (
        shape([630.0, 400.0], 210.0, 200.0),
        shape([230.0, 200.0], 210.0, 200.0),
    );
    let (outcome, _) = step(
        &mut follower,
        stamp(66),
        &[&track(1), &other],
        &[present(a2), present(b2)],
        &mut out,
    );
    assert_eq!(outcome, Ok([DETECTED, DETECTED]));
    assert!(out[0] == a2 && out[1] == b2);
}

/// Two faces tracked in frame N; in frame N + 1 the run panics on the
/// second target after writing its points; in frame N + 2, with no
/// `clear()`, both start anew and nothing of frame N + 1 is left in `raw`.
#[test]
fn a_panicking_run_forgets_every_face() {
    let other = track_with(2, [100, 100, 200, 240], [160, 180], [240, 180]);
    let (a, b) = (face(), shape([200.0, 200.0], 200.0, 200.0));
    let mut follower = LandmarkFollower::new();
    let mut out = blank();
    step_ok(
        &mut follower,
        stamp(0),
        &[&track(1), &other],
        &[present(a), present(b)],
        &mut out,
    );
    let mut calls = 0;
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        follower.follow(
            stamp(33),
            &[&track(1), &other],
            |_, points| {
                calls += 1;
                *points = b;
                if calls == 2 {
                    panic!("the run panics");
                }
                Ok(3.0)
            },
            &mut out,
        )
    }));
    assert!(unwound.is_err());
    assert!(is_zero(&follower.raw));
    assert!(holds_nothing(&follower));
    assert!(out.iter().all(is_zero));
    let (a2, b2) = (
        shape([630.0, 400.0], 210.0, 200.0),
        shape([230.0, 200.0], 210.0, 200.0),
    );
    let (outcome, _) = step(
        &mut follower,
        stamp(66),
        &[&track(1), &other],
        &[present(a2), present(b2)],
        &mut out,
    );
    assert_eq!(outcome, Ok([DETECTED, DETECTED]));
    assert!(out[0] == a2 && out[1] == b2);
}

#[test]
fn an_error_on_the_second_target_forgets_the_first() {
    an_error_on_one_target_forgets_both(1);
}

#[test]
fn an_error_on_the_first_target_forgets_the_second() {
    an_error_on_one_target_forgets_both(0);
}

#[test]
fn out_is_zeroed_for_not_present_unused_and_err() {
    let mut follower = LandmarkFollower::new();
    let mut out = filled(7.0);
    step_ok(
        &mut follower,
        stamp(0),
        &[&track(1)],
        &[Ok((face(), -1.0))],
        &mut out,
    );
    assert!(out.iter().all(is_zero));

    let mut out = filled(7.0);
    step_ok(
        &mut follower,
        stamp(33),
        &[&track(1)],
        &[present(face())],
        &mut out,
    );
    assert!(out[0] == face() && is_zero(&out[1]));

    let mut out = filled(7.0);
    let (outcome, _) = step(
        &mut follower,
        stamp(66),
        &[&track(1)],
        &[Err(RUN_FAILED)],
        &mut out,
    );
    assert_eq!(outcome, Err(RUN_FAILED));
    assert!(out.iter().all(is_zero));

    let mut out = filled(7.0);
    step_ok(&mut follower, stamp(99), &[], &[], &mut out);
    assert!(out.iter().all(is_zero));
}

/// One scripted frame: which of four ids are targets, and what each run
/// answers (0: not present, 1: present, 2: an error).
fn frame_strategy() -> impl Strategy<Value = (Vec<u32>, Vec<u8>)> {
    (
        proptest::sample::subsequence(vec![1_u32, 2, 3, 4], 0..=2),
        proptest::collection::vec(0_u8..3, 2),
    )
}

proptest! {
    #[test]
    fn state_holds_at_most_two_faces_all_among_the_last_targets(
        frames in proptest::collection::vec(frame_strategy(), 1..12),
    ) {
        let tracks: Vec<FaceTrack> = (0..5).map(track).collect();
        let mut follower = LandmarkFollower::new();
        for (n, (ids, kinds)) in frames.iter().enumerate() {
            let targets: Vec<&FaceTrack> = ids.iter().map(|&id| &tracks[id as usize]).collect();
            let answers: Vec<Answer> = kinds
                .iter()
                .map(|kind| match kind {
                    0 => Ok((face(), -1.0)),
                    1 => present(shape([600.0 + n as f32, 400.0], 200.0, 200.0)),
                    _ => Err(RUN_FAILED),
                })
                .collect();
            let (outcome, _) =
                step(&mut follower, stamp(33 * n as u64), &targets, &answers, &mut blank());
            let held: Vec<TrackId> = follower.faces.iter().flatten().map(|f| f.track).collect();
            prop_assert!(held.len() <= MAX_FOLLOWED);
            if outcome.is_err() {
                prop_assert!(held.is_empty());
            }
            for id in &held {
                prop_assert!(ids.iter().any(|&t| TrackId(t) == *id));
            }
            for (face, filters) in follower.faces.iter().zip(&follower.filters) {
                if face.is_none() {
                    prop_assert!(started_at_zero(filters));
                }
            }
        }
    }
}

#[test]
fn follower_debug_prints_no_value() {
    let follower = following_one();
    assert_eq!(format!("{follower:?}"), "LandmarkFollower { faces: 1, .. }");
    assert_eq!(
        format!("{:?}", LandmarkFollower::new()),
        "LandmarkFollower { faces: 0, .. }"
    );
}

thread_local! {
    static EVENTS: Cell<usize> = const { Cell::new(0) };
}

/// Counts every event and span of every level on this thread.
struct CountAll;

impl tracing::Subscriber for CountAll {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        EVENTS.with(|n| n.set(n.get() + 1));
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {
        EVENTS.with(|n| n.set(n.get() + 1));
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
fn tracking_logs_nothing() {
    let counted = |body: &dyn Fn()| {
        EVENTS.with(|n| n.set(0));
        tracing::subscriber::with_default(CountAll, body);
        EVENTS.with(Cell::get)
    };
    // The control: the subscriber sees an event.
    assert_eq!(counted(&|| tracing::trace!("control")), 1);
    let every_path = || {
        let mut follower = LandmarkFollower::new();
        let mut out = blank();
        let other = track(2);
        let frames: [(&[&FaceTrack], &[Answer]); 6] = [
            (&[&other], &[present(face())]),
            (&[&other], &[present(face())]),
            (&[&other], &[Ok((face(), -1.0))]),
            (&[&other, &other], &[]),
            (&[&other], &[Err(RUN_FAILED)]),
            (&[], &[]),
        ];
        for (n, (targets, answers)) in frames.iter().enumerate() {
            // Outcomes differ by frame; only the logging is checked here.
            let _ = step(
                &mut follower,
                stamp(33 * n as u64),
                targets,
                answers,
                &mut out,
            );
        }
        follower.clear();
        let _ = format!("{follower:?}");
    };
    assert_eq!(counted(&every_path), 0);
}
