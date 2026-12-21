// SPDX-License-Identifier: GPL-3.0-or-later
//! The named scenarios. Each is built for one face-lost setting and one
//! margin; the tests run each under all four settings and all three margins.
//!
//! Frames are 240x135 at 30 a second, faces 20x20 (jitter 1 px, footprint
//! 39 px). The still face sits at (110, 57). Placements keep every other
//! identity's detection out of a lost face's footprint, except where a
//! scenario declares the neighbour on purpose; the builder checks it.
//!
//! Each track is marked confirmed from where the tracker confirms it: a
//! continuous run of detections at 30 frames a second confirms ten frames
//! (0.3 s) after its first detection. A track that continues one the
//! tracker would keep under the same id is marked from its first frame.

use garim_core::{
    CoverMargin, Covering, FaceLostSetting, FrameSize, PersonSignal, PixelRect, Recovery, Stage,
    StageError,
};

use super::{FRAME_MS, Face, Script, Sequence};

/// The three face-lost settings that run through these sequences.
pub const SETTINGS: [FaceLostSetting; 3] = [
    FaceLostSetting::StrongBlur,
    FaceLostSetting::WholeFrameCover,
    FaceLostSetting::ShowAsIs,
];

/// The three margins.
pub const MARGINS: [CoverMargin; 3] = [
    CoverMargin::Snug,
    CoverMargin::Generous,
    CoverMargin::VeryGenerous,
];

/// A 20x20 face at (`x`, `y`).
pub fn face(x: i32, y: i32) -> PixelRect {
    PixelRect {
        x,
        y,
        width: 20,
        height: 20,
    }
}

/// The still face in the middle of the frame.
pub fn still() -> PixelRect {
    face(110, 57)
}

/// The time of frame `k`.
pub fn ms(k: u64) -> u64 {
    k * FRAME_MS
}

/// The four corners false detections appear in, 86 px or more from the
/// still face's box sideways.
const CORNERS: [(i32, i32); 4] = [(4, 4), (216, 4), (4, 111), (216, 111)];

fn next_setting(setting: FaceLostSetting) -> FaceLostSetting {
    let at = SETTINGS.iter().position(|s| *s == setting).unwrap_or(0);
    SETTINGS[(at + 1) % SETTINGS.len()]
}

fn next_margin(margin: CoverMargin) -> CoverMargin {
    let at = MARGINS.iter().position(|m| *m == margin).unwrap_or(0);
    MARGINS[(at + 1) % MARGINS.len()]
}

/// One face detected for 3 s.
pub fn sitting_still(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("sitting_still", s, m);
    script.confirmed_from(1, ms(10));
    for k in 0..90 {
        script.frame(ms(k), &[Face::detected(1, 1, still())]);
    }
    script.build().unwrap()
}

/// Detected for 1 s, predicted for about 400 ms while the head is turned,
/// detected again.
pub fn turning_away_within_the_grace(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("turning_away_within_the_grace", s, m);
    script.confirmed_from(1, ms(10));
    for k in 0..75 {
        let report = if (30..42).contains(&k) {
            Face::lost(1, 1, Some(still()))
        } else {
            Face::detected(1, 1, still())
        };
        script.frame(ms(k), &[report]);
    }
    script.build().unwrap()
}

/// Detected for 1 s, then lost for 1.5 s (predicted for 1 s, then dropped)
/// with the setting and the margin changed once the grace is over, then
/// detected again under a new track.
pub fn turning_away_past_the_grace(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("turning_away_past_the_grace", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(85));
    for k in 0..90 {
        if k == 50 {
            script.set(next_setting(s), next_margin(m));
        }
        let report = match k {
            0..30 => Face::detected(1, 1, still()),
            30..75 => Face::lost(1, 1, Some(still())),
            _ => Face::detected(1, 2, still()),
        };
        script.frame(ms(k), &[report]);
    }
    script.build().unwrap()
}

/// The face walks out of the right edge, is gone for 2 s with the person
/// signal `while_gone`, and walks back in from the left as a new track.
pub fn leaving_and_returning(
    s: FaceLostSetting,
    m: CoverMargin,
    while_gone: PersonSignal,
) -> Sequence {
    let mut script = Script::new("leaving_and_returning", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(107));
    for k in 0..37 {
        let x = 110 + 5 * (k.max(10) - 10) as i32;
        let report = if x <= 230 {
            Face::detected(1, 1, face(x, 57))
        } else {
            Face::lost(1, 1, (x < 240).then(|| face(x, 57)))
        };
        script.frame(ms(k), &[report]);
    }
    script.person(while_gone);
    for k in 37..97 {
        script.frame(ms(k), &[Face::lost(1, 1, None)]);
    }
    script.person(PersonSignal::Unknown);
    for k in 97..130 {
        let x = (-10 + 5 * (k - 97) as i32).min(100);
        script.frame(ms(k), &[Face::detected(1, 2, face(x, 57))]);
    }
    script.build().unwrap()
}

/// A stays at the left; B walks out of the right edge after 1 s and stays
/// gone.
pub fn two_people_one_leaves(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("two_people_one_leaves", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(10));
    for k in 0..100 {
        let a = Face::detected(1, 1, face(20, 57));
        let x = 110 + 5 * (k.max(20) - 20) as i32;
        let b = if x <= 230 {
            Face::detected(2, 2, face(x, 57))
        } else {
            Face::lost(2, 2, (x < 240).then(|| face(x, 57)))
        };
        script.frame(ms(k), &[a, b]);
    }
    // A minute later B is still gone: a remembered region has no time limit.
    script.frame(ms(99) + 60_000, &[Face::detected(1, 1, face(20, 57))]);
    script.build().unwrap()
}

/// Detected for 1 s; then, while the head turns away within the grace, the
/// face drifts right by 1 px a frame (15 px, less than the held reach of
/// 1.1 face sizes); then detected again where it stopped.
pub fn drifting_while_held(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("drifting_while_held", s, m);
    script.confirmed_from(1, ms(10));
    for k in 0..75 {
        let report = match k {
            0..30 => Face::detected(1, 1, still()),
            30..45 => Face::lost(1, 1, Some(face(110 + (k - 29) as i32, 57))),
            _ => Face::detected(1, 1, face(125, 57)),
        };
        script.frame(ms(k), &[report]);
    }
    script.build().unwrap()
}

/// A hand covers the face for about 800 ms: the tracker reports nothing.
/// After the hand the script reports track 2; the tracker keeps id 1 across
/// the 792 ms, so track 2 is marked confirmed from its first frame.
pub fn hand_over_face(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("hand_over_face", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(54));
    for k in 0..80 {
        let report = match k {
            0..30 => Face::detected(1, 1, still()),
            30..54 => Face::unreported(1, still()),
            _ => Face::detected(1, 2, still()),
        };
        script.frame(ms(k), &[report]);
    }
    script.build().unwrap()
}

/// The real face, and a false detection for one frame in every ten, in the
/// next corner each time, under a new track id. A false detection that
/// comes back to a corner keeps that corner's identity. From frame 10 on the
/// real face is confirmed, so each later false detection, unconfirmed and
/// made after the exemption closed, does not count.
pub fn flickering_false_detection(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("flickering_false_detection", s, m);
    script.confirmed_from(1, ms(10));
    for k in 0..90u64 {
        let real = Face::detected(1, 1, still());
        if k % 10 == 5 {
            let corner = (k / 10) as usize % CORNERS.len();
            let (x, y) = CORNERS[corner];
            let phantom = Face::detected(100 + corner as u32, 10 + (k / 10) as u32, face(x, y));
            script.frame(ms(k), &[real, phantom]);
        } else {
            script.frame(ms(k), &[real]);
        }
    }
    script.build().unwrap()
}

/// The 16x16 boxes of a crowd, on a grid that leaves the still face clear.
fn crowd_box(i: usize) -> PixelRect {
    const COLUMNS: [i32; 9] = [0, 20, 40, 60, 80, 150, 170, 190, 210];
    PixelRect {
        x: COLUMNS[i % COLUMNS.len()],
        y: 20 * (i / COLUMNS.len()) as i32,
        width: 16,
        height: 16,
    }
}

/// One face; then 32 more for 1 s (33 tracks); then one of them stays. The
/// tracker's track for the one that stays starts at frame 45.
pub fn crowd_above_the_limit(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("crowd_above_the_limit", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(100, ms(55));
    for k in 0..75 {
        script.frame(ms(k), &crowd_frame(k));
    }
    script.build().unwrap()
}

/// Frame `k` of the crowd scenarios: one face; then 32 more on frames 15 to
/// 44; then one of them stays.
fn crowd_frame(k: u64) -> Vec<Face> {
    let mut faces = vec![Face::detected(1, 1, still())];
    let others = match k {
        0..15 => 0,
        15..45 => 32,
        _ => 1,
    };
    for i in 0..others {
        faces.push(Face::detected(200 + i as u32, 100 + i as u32, crowd_box(i)));
    }
    faces
}

/// As [`crowd_above_the_limit`], with the crowd reaching the policy as the
/// tracker's error, as it does in the loop (the tracker refuses more than
/// `MAX_FACES` detections and drops every track): neutral frames for the
/// crowd and for one grace period after its last frame (ADR-0004; issue
/// #112).
pub fn crowd_as_track_error(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("crowd_as_track_error", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(100, ms(55));
    for k in 0..75 {
        let faces = crowd_frame(k);
        if (15..45).contains(&k) {
            script.error(ms(k), error(Stage::Track, Recovery::Retry), &faces);
        } else {
            script.frame(ms(k), &faces);
        }
    }
    script.build().unwrap()
}

/// A face for 1 s; a device switch to 160x90 with nobody in view, then a
/// face; a capture error, nobody, then the face again.
pub fn device_change(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("device_change", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(65));
    for k in 0..30 {
        script.frame(ms(k), &[Face::detected(1, 1, still())]);
    }
    script.new_generation(FrameSize::new(160, 90).unwrap());
    for k in 30..95 {
        if k == 70 {
            script.capture_error();
        }
        if (55..70).contains(&k) || k >= 80 {
            script.frame(ms(k), &[Face::detected(1, 2, face(70, 35))]);
        } else {
            script.frame(ms(k), &[]);
        }
    }
    script.build().unwrap()
}

fn error(stage: Stage, recovery: Recovery) -> StageError {
    StageError { stage, recovery }
}

/// A face detected for 1 s, then hidden (no report) while inference fails
/// on several frames, a timeout among them, then detected again.
pub fn inference_errors(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("inference_errors", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(50));
    // A timeout reaches the policy as a detect error it may retry.
    let errors = [
        (32, error(Stage::Detect, Recovery::Retry)),
        // Not a tracker error: after one the frames stay neutral for a
        // grace period (`crowd_as_track_error`), and this scenario shows
        // that a held face survives an error.
        (33, error(Stage::Detect, Recovery::Retry)),
        (35, error(Stage::Detect, Recovery::Retry)),
        (36, error(Stage::Segment, Recovery::Restart)),
        (38, error(Stage::Pose, Recovery::Fatal)),
        (47, error(Stage::Detect, Recovery::Retry)),
    ];
    for k in 0..60 {
        let face = if (30..50).contains(&k) {
            Face::unreported(1, still())
        } else {
            Face::detected(1, 1 + u32::from(k >= 50), still())
        };
        match errors.iter().find(|(at, _)| *at == k) {
            Some((_, e)) => script.error(ms(k), *e, &[face]),
            None => script.frame(ms(k), &[face]),
        }
    }
    script.build().unwrap()
}

/// Repeated stamps, a step back of 100 ms that time then catches up with,
/// and a gap of 2 s with the face hidden.
pub fn time_stalls(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("time_stalls", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(30) + 2000 + ms(11));
    let mut times: Vec<u64> = (0..10).map(ms).collect();
    times.extend([ms(9), ms(9)]);
    times.extend((10..19).map(ms));
    times.extend([ms(18) - 100, ms(18) - 67, ms(18) - 34, ms(18) - 1, ms(18)]);
    times.extend((19..31).map(ms));
    for at in times {
        script.frame(at, &[Face::detected(1, 1, still())]);
    }
    script.frame(ms(30) + 2000, &[Face::lost(1, 1, Some(still()))]);
    for k in 1..20 {
        script.frame(ms(30) + 2000 + ms(k), &[Face::detected(1, 2, still())]);
    }
    script.build().unwrap()
}

/// A face detected throughout. A tracker error stamped 100 ms before the
/// last accepted frame, which time then catches up with: neutral frames
/// until it does, and no window. Then a tracker error at frame 30 and a
/// frame stamped between frame 29 and it: that frame is earlier than the
/// latest accepted time, and the window runs one grace period from frame 30.
pub fn track_error_stepping_back(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("track_error_stepping_back", s, m);
    script.confirmed_from(1, ms(10));
    let face = [Face::detected(1, 1, still())];
    let track_error = error(Stage::Track, Recovery::Retry);
    for k in 0..20 {
        script.frame(ms(k), &face);
    }
    script.error(ms(19) - 100, track_error, &face);
    for at in [ms(19) - 67, ms(19) - 34, ms(19)] {
        script.frame(at, &face);
    }
    for k in 20..30 {
        script.frame(ms(k), &face);
    }
    script.error(ms(30), track_error, &face);
    script.frame(ms(30) - 10, &face);
    for k in 31..60 {
        script.frame(ms(k), &face);
    }
    script.build().unwrap()
}

/// A face for 1 s; a device switch, whose first frame is a tracker error;
/// detector errors past its window; the first frame with tracks has the face
/// missed, and opens the start-up window (a frame whose inference failed is
/// no processed frame); then the face is detected again.
pub fn track_error_on_a_new_generation(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("track_error_on_a_new_generation", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(60));
    for k in 0..30 {
        script.frame(ms(k), &[Face::detected(1, 1, still())]);
    }
    script.new_generation(FrameSize::new(240, 135).unwrap());
    let missed = [Face::unreported(1, still())];
    script.error(ms(30), error(Stage::Track, Recovery::Retry), &missed);
    for k in 31..47 {
        script.error(ms(k), error(Stage::Detect, Recovery::Retry), &missed);
    }
    for k in 47..50 {
        script.frame(ms(k), &missed);
    }
    for k in 50..70 {
        script.frame(ms(k), &[Face::detected(1, 2, still())]);
    }
    script.build().unwrap()
}

/// When the neighbour arrives in the twelfth scenario.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arrival {
    /// After the lost face's grace is over: its remembered region ends.
    PastTheGrace,
    /// Within the grace, leaving again before it ends: the held face is
    /// not ended and stays covered.
    WithinTheGrace,
}

/// A stays at the left; B turns away (no report) after 1 s and stays where
/// it was; A walks over B's place, at `arrival`. B is declared ended by a
/// neighbour's detection.
pub fn a_neighbour_over_a_lost_face(
    s: FaceLostSetting,
    m: CoverMargin,
    arrival: Arrival,
) -> Sequence {
    let mut script = Script::new("a_neighbour_over_a_lost_face", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(10));
    script.excuse(2);
    for k in 0..80u64 {
        let frame = k as i32;
        let x = match arrival {
            // B is last detected on frame 29 and remembered from frame 45;
            // A reaches B's region by frame 63 under every margin.
            Arrival::PastTheGrace => 20 + 4 * (frame.clamp(50, 65) - 50),
            // Over B's held region from frame 35 to 39, back at 20 by 44.
            Arrival::WithinTheGrace => 20 + 10 * (7 - (frame.clamp(30, 44) - 37).abs()),
        };
        let a = Face::detected(1, 1, face(x, 57));
        let b = if k < 30 {
            Face::detected(2, 2, still())
        } else {
            Face::unreported(2, still())
        };
        script.frame(ms(k), &[a, b]);
    }
    script.build().unwrap()
}

/// A face in profile, which the detector misses for stretches: detected
/// (k 0..30), missed for nine frames (k 30..39, 297 ms: `Holding`),
/// detected (k 39..60), missed for 21 frames (k 60..81, 693 ms: `Holding`
/// up to 495 ms, `FaceNotFound` from the 16th miss at 528 ms), detected
/// again (k 81..100: `Covered`). The tracker predicts within its buffer.
pub fn profile(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("profile", s, m);
    script.confirmed_from(1, ms(10));
    for k in 0..100 {
        let report = if (30..39).contains(&k) || (60..81).contains(&k) {
            Face::lost(1, 1, Some(still()))
        } else {
            Face::detected(1, 1, still())
        };
        script.frame(ms(k), &[report]);
    }
    script.build().unwrap()
}

/// Low light: the detector finds the face with its jitter but misses every
/// third frame (k 2, 5, ..., 17 of k 0..18, about 600 ms), each miss one
/// frame long, never on the first. It shows that the tracker and the policy
/// hold a face across single-frame misses; no miss comes near the grace
/// period.
pub fn low_light(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("low_light", s, m);
    script.confirmed_from(1, ms(10));
    for k in 0..18 {
        let report = if k % 3 == 2 {
            Face::lost(1, 1, Some(still()))
        } else {
            Face::detected(1, 1, still())
        };
        script.frame(ms(k), &[report]);
    }
    script.build().unwrap()
}

/// A 20 px face moving 24 px a frame from x = 4 for ten frames, detected on
/// each. Consecutive boxes do not overlap, so a tracker matching by IoU
/// starts a new track on every frame; here each frame's box is a new track
/// and the previous one goes unreported. The last box ends at x = 240, and
/// the builder's 1 px jitter may move a box past the frame edge, as it may
/// anywhere in this suite.
pub fn fast_motion(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("fast_motion", s, m);
    for k in 0..10u32 {
        let x = 4 + 24 * k as i32;
        script.frame(ms(u64::from(k)), &[Face::detected(1, k + 1, face(x, 57))]);
    }
    script.build().unwrap()
}

/// A steady face, and a false detection at a corner on frame 20 only:
/// unconfirmed and made after the steady face closed the exemption, so it
/// does not count: bare, never held, then forgotten.
pub fn a_phantom_seen_once_beside_a_steady_face(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("a_phantom_seen_once_beside_a_steady_face", s, m);
    script.confirmed_from(1, ms(10));
    for k in 0..60 {
        let steady = Face::detected(1, 1, still());
        if k == 20 {
            script.frame(ms(k), &[steady, Face::detected(9, 9, face(4, 4))]);
        } else {
            script.frame(ms(k), &[steady]);
        }
    }
    script.build().unwrap()
}

/// A steady face, and a second face detected for 198 ms (frames 20 to 26),
/// too short for the tracker to confirm, so it never counts (made after
/// the steady face closed the exemption); then predicted while the tracker
/// keeps it (to frame 53, 0.9 s after its last detection) and unreported to
/// frame 60. It sits outside the steady face's footprint.
pub fn a_second_face_seen_for_0_2_s(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("a_second_face_seen_for_0_2_s", s, m);
    script.confirmed_from(1, ms(10));
    let second = face(180, 57);
    for k in 0..60 {
        let steady = Face::detected(1, 1, still());
        match k {
            20..27 => script.frame(ms(k), &[steady, Face::detected(2, 2, second)]),
            27..54 => script.frame(ms(k), &[steady, Face::lost(2, 2, Some(second))]),
            54.. => script.frame(ms(k), &[steady, Face::unreported(2, second)]),
            _ => script.frame(ms(k), &[steady]),
        }
    }
    script.build().unwrap()
}

/// A steady face, and a second face first detected on frame 20 (not
/// counting: made after the steady face closed the exemption), then missed
/// from frame 21 on, its track confirmed by the tracker from that frame:
/// its record is confirmed by the prediction and held.
pub fn a_face_confirmed_while_missed(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("a_face_confirmed_while_missed", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(21));
    let second = face(180, 57);
    for k in 0..36 {
        let steady = Face::detected(1, 1, still());
        match k {
            20 => script.frame(ms(k), &[steady, Face::detected(2, 2, second)]),
            21.. => script.frame(ms(k), &[steady, Face::lost(2, 2, Some(second))]),
            _ => script.frame(ms(k), &[steady]),
        }
    }
    script.build().unwrap()
}

/// A steady face, and a second face B, outside its footprint, first seen on
/// frame 20, after the steady face closed the exemption: detected on frames
/// 20 and 22, missed on 21 and 23 (still in view), then detected steadily;
/// the tracker confirms B's track on frame 30, 0.33 s after its first
/// detection. B does not count before that.
pub fn a_face_seen_on_and_off_until_confirmed(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    on_and_off_until_confirmed(
        Script::new("a_face_seen_on_and_off_until_confirmed", s, m),
        false,
    )
}

/// As [`a_face_seen_on_and_off_until_confirmed`], under the health-mask
/// style with both faces' masks ready.
pub fn a_face_seen_on_and_off_until_confirmed_masked() -> Sequence {
    let name = "a_face_seen_on_and_off_until_confirmed_masked";
    let mut script = Script::new(name, FaceLostSetting::StrongBlur, CoverMargin::Generous);
    script.mask_hold();
    on_and_off_until_confirmed(script, true)
}

fn on_and_off_until_confirmed(mut script: Script, ready: bool) -> Sequence {
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(30));
    let second = face(180, 57);
    let fit = |face: Face| if ready { face.ready() } else { face };
    for k in 0..45 {
        let steady = fit(Face::detected(1, 1, still()));
        match k {
            21 | 23 => script.frame(ms(k), &[steady, Face::lost(2, 2, Some(second))]),
            20.. => script.frame(ms(k), &[steady, fit(Face::detected(2, 2, second))]),
            _ => script.frame(ms(k), &[steady]),
        }
    }
    script.build().unwrap()
}

/// A confirmed face that moves quickly on frame 20: its box jumps 35 px,
/// overlapping its old one not at all, so the tracker gives it a new track
/// (unconfirmed until frame 30), while the old track is no longer
/// reported. The new box meets the old face's held region, so the policy
/// confirms the new track at once (inheritance from a held face).
pub fn a_quick_move_to_a_new_track_inside_the_held_region(
    s: FaceLostSetting,
    m: CoverMargin,
) -> Sequence {
    let mut script = Script::new("a_quick_move_to_a_new_track_inside_the_held_region", s, m);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(30));
    let moved = face(145, 57);
    for k in 0..45 {
        match k {
            ..20 => script.frame(ms(k), &[Face::detected(1, 1, still())]),
            _ => script.frame(ms(k), &[Face::detected(1, 2, moved)]),
        }
    }
    script.build().unwrap()
}

/// An id swap: face X, confirmed on track 3, for 20 frames; from frame 20
/// another face Y is detected on track 3 just beside X's old place (so the
/// policy's record of X goes on with Y's box), and X is detected on a new
/// track 9 inside its own held reach, unconfirmed until frame 30. X's
/// record is detected in that frame, not held, so track 9 takes nothing from
/// it: X does not count until the tracker confirms track 9.
pub fn an_id_swap_beside_the_old_place(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("an_id_swap_beside_the_old_place", s, m);
    script.confirmed_from(3, 0);
    script.confirmed_from(9, ms(30));
    for k in 0..45 {
        match k {
            ..20 => script.frame(ms(k), &[Face::detected(1, 3, still())]),
            _ => script.frame(
                ms(k),
                &[
                    Face::detected(2, 3, face(106, 57)),
                    Face::detected(1, 9, face(140, 57)),
                ],
            ),
        }
    }
    script.build().unwrap()
}

/// Two confirmed faces for 1 s; a tracker error on frame 30, which drops
/// every track; then face 1 is no longer found and face 2 is tracked anew
/// under track 3. Face 1 stays remembered beside face 2.
pub fn a_confirmed_face_across_a_tracker_error(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("a_confirmed_face_across_a_tracker_error", s, m);
    let (one, two) = (face(20, 57), face(160, 57));
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(10));
    script.confirmed_from(3, ms(41));
    let both = [Face::detected(1, 1, one), Face::detected(2, 2, two)];
    for k in 0..30 {
        script.frame(ms(k), &both);
    }
    script.error(ms(30), error(Stage::Track, Recovery::Retry), &both);
    for k in 31..90 {
        script.frame(
            ms(k),
            &[Face::unreported(1, one), Face::detected(2, 3, two)],
        );
    }
    script.build().unwrap()
}

// Covering switched off (ADR-0004, amendment of 2026-12-13). Not in `all`:
// a run that begins with covering off is never covered within the grace.

/// Covering off from the first frame: nobody for 1 s, then one face for 2 s.
pub fn covering_off_from_the_start(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("covering_off_from_the_start", s, m);
    script.covering(Covering::Off);
    script.confirmed_from(1, ms(40));
    for k in 0..90 {
        let faces = if k < 30 {
            vec![]
        } else {
            vec![Face::detected(1, 1, still())]
        };
        script.frame(ms(k), &faces);
    }
    script.build().unwrap()
}

/// Covering on for 1 s, off for 1 s, on again. The face turns away five
/// frames before the switch back and is found again five frames after, so
/// the first frame after the switch must hold it from what the records
/// took in while covering was off.
pub fn covering_on_off_on(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("covering_on_off_on", s, m);
    script.confirmed_from(1, ms(10));
    for k in 0..90 {
        match k {
            30 => script.covering(Covering::Off),
            60 => script.covering(Covering::On),
            _ => {}
        }
        let report = if (55..65).contains(&k) {
            Face::lost(1, 1, Some(still()))
        } else {
            Face::detected(1, 1, still())
        };
        script.frame(ms(k), &[report]);
    }
    script.build().unwrap()
}

/// Covering off with nobody in the picture; a face appears while covering
/// is off and is still there when covering is switched on again.
pub fn a_face_appears_while_covering_is_off(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("a_face_appears_while_covering_is_off", s, m);
    script.covering(Covering::Off);
    script.confirmed_from(1, ms(50));
    for k in 0..90 {
        if k == 60 {
            script.covering(Covering::On);
        }
        let faces = if k < 40 {
            vec![]
        } else {
            vec![Face::detected(1, 1, still())]
        };
        script.frame(ms(k), &faces);
    }
    script.build().unwrap()
}

/// Covering off with a face; a capture error ends the run, which starts
/// again with nobody and then the face.
pub fn covering_off_with_a_capture_error(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("covering_off_with_a_capture_error", s, m);
    script.covering(Covering::Off);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(70));
    for k in 0..30 {
        script.frame(ms(k), &[Face::detected(1, 1, still())]);
    }
    script.capture_error();
    for k in 30..90 {
        let faces = if k < 60 {
            vec![]
        } else {
            vec![Face::detected(1, 2, still())]
        };
        script.frame(ms(k), &faces);
    }
    script.build().unwrap()
}

/// Covering off with a face; a device switch to a smaller camera, nobody,
/// then the face again under a new track.
pub fn covering_off_with_a_device_switch(s: FaceLostSetting, m: CoverMargin) -> Sequence {
    let mut script = Script::new("covering_off_with_a_device_switch", s, m);
    script.covering(Covering::Off);
    script.confirmed_from(1, ms(10));
    script.confirmed_from(2, ms(70));
    for k in 0..30 {
        script.frame(ms(k), &[Face::detected(1, 1, still())]);
    }
    script.new_generation(FrameSize::new(160, 90).unwrap());
    for k in 30..90 {
        let faces = if k < 60 {
            vec![]
        } else {
            vec![Face::detected(1, 2, face(70, 35))]
        };
        script.frame(ms(k), &faces);
    }
    script.build().unwrap()
}

/// Every scenario under `s` and `m`, both variants included.
pub fn all(s: FaceLostSetting, m: CoverMargin) -> Vec<Sequence> {
    vec![
        sitting_still(s, m),
        turning_away_within_the_grace(s, m),
        turning_away_past_the_grace(s, m),
        drifting_while_held(s, m),
        leaving_and_returning(s, m, PersonSignal::Unknown),
        leaving_and_returning(s, m, PersonSignal::Absent),
        two_people_one_leaves(s, m),
        hand_over_face(s, m),
        flickering_false_detection(s, m),
        crowd_above_the_limit(s, m),
        crowd_as_track_error(s, m),
        device_change(s, m),
        inference_errors(s, m),
        time_stalls(s, m),
        track_error_stepping_back(s, m),
        track_error_on_a_new_generation(s, m),
        a_neighbour_over_a_lost_face(s, m, Arrival::PastTheGrace),
        a_neighbour_over_a_lost_face(s, m, Arrival::WithinTheGrace),
        profile(s, m),
        low_light(s, m),
        fast_motion(s, m),
        a_phantom_seen_once_beside_a_steady_face(s, m),
        a_second_face_seen_for_0_2_s(s, m),
        a_confirmed_face_across_a_tracker_error(s, m),
    ]
}
