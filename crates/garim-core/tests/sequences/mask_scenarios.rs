// SPDX-License-Identifier: GPL-3.0-or-later
//! The health-mask style's named scenarios (ADR-0004, amendment of
//! 2026-12-05), each under the default setting and margin unless it names
//! another. Every frame goes through the style's two phases.
//!
//! Frames are 240x135 at 30 a second, faces 20x20 on one row at x = 10, 75,
//! 140 and 205, 45 px apart, more than a lost face's 39 px footprint. Time
//! `ms(k)` is frame `k`. Most scenarios start with a face masked from frame 0
//! to frame 9, so the last live plan before a lapse at frame 10 is at
//! `ms(9)` = 297 ms: a 1 s bound then ends with frame 39 (1287 ms), and the
//! 11 s bound with the last frame at or before 11 297 ms.

use garim_core::{CoverMargin, FaceLostSetting, FrameSize, PixelRect, Recovery, Stage, StageError};

use super::scenarios::{face, ms};
use super::{Face, Landmarks, Script, Sequence};

/// The four places on the row.
const ROW: [i32; 4] = [10, 75, 140, 205];

/// The face at place `i` on the row.
pub fn place(i: usize) -> PixelRect {
    face(ROW[i], 57)
}

/// A script under the style, with the default setting and margin.
pub fn masked(name: &'static str) -> Script {
    let mut script = Script::new(name, FaceLostSetting::StrongBlur, CoverMargin::Generous);
    script.mask_hold();
    script
}

fn detect_error() -> StageError {
    StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    }
}

/// Face `who` on track `who` at place `i`, detected.
fn seen(who: u32, i: usize) -> Face {
    Face::detected(who, who, place(i))
}

/// Frames `ks` with `faces(k)`.
fn frames(script: &mut Script, ks: impl Iterator<Item = u64>, faces: impl Fn(u64) -> Vec<Face>) {
    for k in ks {
        script.frame(ms(k), &faces(k));
    }
}

/// Face 1 at place 1, confirmed from the start and ready on frames 0 to 9.
fn user_masked_until_frame_9(script: &mut Script) {
    script.confirmed_from(1, 0);
    frames(script, 0..10, |_| vec![seen(1, 1).ready()]);
}

/// Faces 1 (place 1) and 2 (place 3), confirmed and ready on frames 0 to 9.
fn two_masked_until_frame_9(script: &mut Script) {
    script.confirmed_from(1, 0);
    script.confirmed_from(2, 0);
    frames(script, 0..10, |_| {
        vec![seen(1, 1).ready(), seen(2, 3).ready()]
    });
}

/// The user, unconfirmed (exempt) until frame 10, then masked; lost from
/// frame 21; a second face, never confirmed, from frame 41, after the user
/// closed the exemption: it does not count, so alone it gets the face-lost
/// setting, "show as is" here.
pub fn an_unconfirmed_face_is_blurred_while_exempt_and_one_that_does_not_count_is_sent_as_is()
-> Sequence {
    let mut script = masked(
        "an_unconfirmed_face_is_blurred_while_exempt_and_one_that_does_not_count_is_sent_as_is",
    );
    script.set(FaceLostSetting::ShowAsIs, CoverMargin::Generous);
    script.confirmed_from(1, ms(10));
    frames(&mut script, 0..21, |_| vec![seen(1, 1).ready()]);
    frames(&mut script, 21..41, |_| vec![Face::lost(1, 1, None)]);
    frames(&mut script, 41..51, |_| {
        vec![Face::lost(1, 1, None), seen(2, 3).ready()]
    });
    script.build().unwrap()
}

pub fn no_record_detected_or_held_follows_the_face_lost_setting(
    setting: FaceLostSetting,
) -> Sequence {
    let mut script = masked("no_record_detected_or_held_follows_the_face_lost_setting");
    script.set(setting, CoverMargin::Generous);
    script.confirmed_from(1, 0);
    frames(&mut script, 0..11, |_| vec![seen(1, 1).ready()]);
    frames(&mut script, 11..41, |_| vec![Face::lost(1, 1, None)]);
    script.build().unwrap()
}

pub fn trusted_faces_masked_others_blurred_live() -> Sequence {
    let mut script = masked("trusted_faces_masked_others_blurred_live");
    for track in 1..=4 {
        script.confirmed_from(track, 0);
    }
    frames(&mut script, 0..31, |_| {
        vec![
            seen(1, 0).ready(),
            seen(2, 1).ready(),
            seen(3, 2),
            seen(4, 3),
        ]
    });
    script.build().unwrap()
}

pub fn stand_ends_when_the_face_is_trusted_again_and_the_next_frame_is_live() -> Sequence {
    let mut script = masked("stand_ends_when_the_face_is_trusted_again_and_the_next_frame_is_live");
    user_masked_until_frame_9(&mut script);
    frames(&mut script, 10..71, |_| vec![seen(1, 1)]);
    frames(&mut script, 71..81, |_| vec![seen(1, 1).ready()]);
    script.build().unwrap()
}

/// The frames of the 11 s scenarios: 33 ms apart to 330 ms, then 100 ms
/// apart to 11 230 ms, then the bound's last frame (11 297 ms, exactly 11 s
/// after the last live plan) and 33 ms apart after it, to `end`.
pub fn eleven_seconds(end: u64) -> Vec<u64> {
    let mut times: Vec<u64> = (330..=11_230).step_by(100).collect();
    times.push(11_297);
    times.extend((11_330..=end).step_by(33));
    times
}

pub fn single_shown_masked_face_stands_on_every_frame_for_11_s_then_live_blurred_on_the_first_frame_after_and_never_again_until_masked_live()
-> Sequence {
    let mut script = masked("single_shown_masked_face_stands_for_11_s");
    user_masked_until_frame_9(&mut script);
    for t in eleven_seconds(12_000) {
        script.frame(t, &[seen(1, 1)]);
    }
    for t in (12_033..=12_066).step_by(33) {
        script.frame(t, &[seen(1, 1).ready()]);
    }
    script.frame(12_100, &[seen(1, 1)]);
    script.build().unwrap()
}

pub fn two_shown_masked_one_lapses_stands_at_most_1_s_then_live_blurred() -> Sequence {
    let mut script = masked("two_shown_masked_one_lapses_stands_at_most_1_s_then_live_blurred");
    two_masked_until_frame_9(&mut script);
    frames(&mut script, 10..101, |_| {
        vec![seen(1, 1), seen(2, 3).ready()]
    });
    script.build().unwrap()
}

pub fn chained_lapses_never_stand_longer_than_the_bound_since_the_last_live_plan() -> Sequence {
    let mut script = masked("chained_lapses_never_stand_longer_than_the_bound");
    two_masked_until_frame_9(&mut script);
    frames(&mut script, 10..37, |_| {
        vec![seen(1, 1), seen(2, 3).ready()]
    });
    frames(&mut script, 37..51, |_| vec![seen(1, 1), seen(2, 3)]);
    script.build().unwrap()
}

pub fn relapse_inside_a_stand_does_not_restart_the_bound() -> Sequence {
    let mut script = masked("relapse_inside_a_stand_does_not_restart_the_bound");
    two_masked_until_frame_9(&mut script);
    frames(&mut script, 10..61, |k| {
        let a = if (13..16).contains(&k) {
            seen(1, 1).ready()
        } else {
            seen(1, 1)
        };
        vec![a, seen(2, 3).ready()]
    });
    script.build().unwrap()
}

pub fn newcomer_trusted_during_a_long_stand_ends_it_at_once_and_is_masked_with_the_first_blurred()
-> Sequence {
    let mut script = masked("newcomer_trusted_during_a_long_stand_ends_it_at_once");
    user_masked_until_frame_9(&mut script);
    script.confirmed_from(3, ms(100));
    frames(&mut script, 10..100, |_| vec![seen(1, 1)]);
    frames(&mut script, 100..111, |_| {
        vec![seen(1, 1), seen(3, 3).ready()]
    });
    script.build().unwrap()
}

pub fn newcomer_trusted_during_a_short_stand_ends_it_at_1_s() -> Sequence {
    let mut script = masked("newcomer_trusted_during_a_short_stand_ends_it_at_1_s");
    user_masked_until_frame_9(&mut script);
    script.confirmed_from(3, ms(19));
    frames(&mut script, 10..19, |_| vec![seen(1, 1)]);
    frames(&mut script, 19..51, |_| {
        vec![seen(1, 1), seen(3, 3).ready()]
    });
    script.build().unwrap()
}

pub fn one_frame_trusted_poster_ends_a_long_stand_at_once() -> Sequence {
    let mut script = masked("one_frame_trusted_poster_ends_a_long_stand_at_once");
    user_masked_until_frame_9(&mut script);
    script.confirmed_from(9, 0);
    let poster = |k: u64| {
        if k == 100 {
            seen(9, 3).ready()
        } else {
            seen(9, 3)
        }
    };
    frames(&mut script, 0..10, |k| vec![seen(1, 1).ready(), poster(k)]);
    frames(&mut script, 10..110, |k| vec![seen(1, 1), poster(k)]);
    frames(&mut script, 110..141, |k| {
        vec![seen(1, 1).ready(), poster(k)]
    });
    script.build().unwrap()
}

pub fn slot_flips_during_a_stand_count_once_and_the_next_live_plan_masks_the_holder() -> Sequence {
    let mut script = masked("slot_flips_during_a_stand_count_once");
    user_masked_until_frame_9(&mut script);
    script.confirmed_from(2, ms(10));
    script.confirmed_from(3, ms(10));
    frames(&mut script, 10..20, |_| {
        vec![seen(1, 1), seen(2, 2), seen(3, 3)]
    });
    frames(&mut script, 20..51, |_| {
        vec![seen(1, 1), seen(2, 2).ready(), seen(3, 3).ready()]
    });
    script.build().unwrap()
}

pub fn two_shown_masked_one_ends_mid_stand_the_bound_becomes_the_lone_bound() -> Sequence {
    let mut script = masked("two_shown_masked_one_ends_mid_stand_the_bound_becomes_the_lone_bound");
    two_masked_until_frame_9(&mut script);
    frames(&mut script, 10..61, |_| {
        vec![seen(1, 1), Face::lost(2, 2, None)]
    });
    script.build().unwrap()
}

pub fn never_masked_face_neither_starts_nor_ends_a_stand() -> Sequence {
    let mut script = masked("never_masked_face_neither_starts_nor_ends_a_stand");
    script.confirmed_from(1, 0);
    script.confirmed_from(3, 0);
    script.confirmed_from(4, 0);
    let faces = |k: u64, user: Face| {
        let mut faces = vec![user, seen(3, 2), seen(4, 3)];
        if [5, 6, 45, 46].contains(&k) {
            faces.push(Face::detected(9, 9, place(1)));
        }
        faces
    };
    frames(&mut script, 0..20, |k| {
        faces(k, Face::detected(1, 1, place(0)).ready())
    });
    frames(&mut script, 20..51, |k| {
        faces(k, Face::detected(1, 1, place(0)))
    });
    frames(&mut script, 51..61, |k| {
        faces(k, Face::detected(1, 1, place(0)).ready())
    });
    script.build().unwrap()
}

pub fn colleague_remembered_does_not_stop_later_stands() -> Sequence {
    let mut script = masked("colleague_remembered_does_not_stop_later_stands");
    script.confirmed_from(1, 0);
    script.confirmed_from(2, 0);
    let user = |i| Face::detected(1, 1, place(i));
    frames(&mut script, 0..10, |_| {
        vec![user(0).ready(), Face::detected(2, 2, place(2)).ready()]
    });
    frames(&mut script, 10..41, |_| {
        vec![user(0).ready(), Face::lost(2, 2, None)]
    });
    frames(&mut script, 41..121, |_| {
        vec![user(0), Face::lost(2, 2, None)]
    });
    script.build().unwrap()
}

pub fn user_lost_past_grace_from_a_stand_follows_the_setting() -> Sequence {
    let mut script = masked("user_lost_past_grace_from_a_stand_follows_the_setting");
    user_masked_until_frame_9(&mut script);
    frames(&mut script, 10..20, |_| vec![seen(1, 1)]);
    frames(&mut script, 20..51, |_| vec![Face::lost(1, 1, None)]);
    script.build().unwrap()
}

pub fn user_found_again_after_grace_is_confirmed_by_inheritance_and_blurred_until_trusted()
-> Sequence {
    let mut script = masked("user_found_again_after_grace_is_confirmed_by_inheritance");
    user_masked_until_frame_9(&mut script);
    frames(&mut script, 10..40, |_| vec![Face::lost(1, 1, None)]);
    frames(&mut script, 40..50, |_| {
        vec![Face::detected(1, 5, place(1))]
    });
    frames(&mut script, 50..61, |_| {
        vec![Face::detected(1, 5, place(1)).ready()]
    });
    script.build().unwrap()
}

pub fn id_switch_within_grace_stands_then_live_with_the_new_record(with_second: bool) -> Sequence {
    let mut script = masked("id_switch_within_grace_stands_then_live_with_the_new_record");
    script.confirmed_from(1, 0);
    script.confirmed_from(3, 0);
    let second = |faces: &mut Vec<Face>| {
        if with_second {
            faces.push(seen(3, 3).ready());
        }
    };
    frames(&mut script, 0..10, |_| {
        let mut faces = vec![seen(1, 1).ready()];
        second(&mut faces);
        faces
    });
    frames(&mut script, 10..41, |_| {
        let mut faces = vec![Face::detected(1, 2, place(1)).ready()];
        second(&mut faces);
        faces
    });
    script.build().unwrap()
}

pub fn id_switch_after_a_stand_older_than_1_s_masks_the_new_record_over_the_old_ones_blur()
-> Sequence {
    let mut script = masked("id_switch_after_a_stand_older_than_1_s");
    two_masked_until_frame_9(&mut script);
    script.confirmed_from(5, ms(45));
    frames(&mut script, 10..45, |_| {
        vec![seen(1, 1), seen(2, 3).ready()]
    });
    frames(&mut script, 45..61, |_| {
        vec![Face::detected(1, 5, place(1)).ready(), seen(2, 3).ready()]
    });
    script.build().unwrap()
}

pub fn steady_trusted_poster_is_shown_masked_and_makes_the_bound_1_s() -> Sequence {
    let mut script = masked("steady_trusted_poster_is_shown_masked_and_makes_the_bound_1_s");
    script.confirmed_from(1, 0);
    script.confirmed_from(9, 0);
    frames(&mut script, 0..10, |_| {
        vec![seen(1, 1).ready(), seen(9, 3).ready()]
    });
    frames(&mut script, 10..61, |_| {
        vec![seen(1, 1), seen(9, 3).ready()]
    });
    script.build().unwrap()
}

pub fn poster_alone_is_blurred_and_the_room_is_shown() -> Sequence {
    let mut script = masked("poster_alone_is_blurred_and_the_room_is_shown");
    script.confirmed_from(9, 0);
    frames(&mut script, 0..31, |_| vec![seen(9, 3)]);
    script.build().unwrap()
}

/// The user's mask lapses at frame 10; at frame 15 inference fails, or the
/// landmark model does.
pub fn neutral_cause_inside_a_stand_is_neutral_at_once_ends_it_and_no_still_follows(
    landmark_error: bool,
) -> Sequence {
    let mut script = masked("neutral_cause_inside_a_stand_is_neutral_at_once");
    user_masked_until_frame_9(&mut script);
    frames(&mut script, 10..15, |_| vec![seen(1, 1)]);
    if landmark_error {
        script.landmarks(Landmarks::Error);
        script.frame(ms(15), &[seen(1, 1)]);
        script.landmarks(Landmarks::Answer);
    } else {
        script.error(ms(15), detect_error(), &[seen(1, 1)]);
    }
    frames(&mut script, 16..31, |_| vec![seen(1, 1)]);
    script.build().unwrap()
}

/// What drops the hold in [`state_dropped_on_capture_silence_generation_reset_and_style_change`].
#[derive(Clone, Copy, Debug)]
pub enum Dropping {
    Silence,
    NewGeneration,
    CaptureError,
    StyleChange,
}

/// The user's mask lapses at frame 10; after frame 12, `drop`.
pub fn state_dropped_on_capture_silence_generation_reset_and_style_change(
    drop: Dropping,
) -> Sequence {
    let mut script = masked("state_dropped_on_capture_silence_generation_reset_and_style_change");
    user_masked_until_frame_9(&mut script);
    frames(&mut script, 10..13, |_| vec![seen(1, 1)]);
    let track = match drop {
        Dropping::Silence => {
            script.silence();
            1
        }
        Dropping::NewGeneration => {
            script.new_generation(FrameSize::new(240, 135).unwrap());
            11
        }
        Dropping::CaptureError => {
            script.capture_error();
            12
        }
        Dropping::StyleChange => {
            script.style_off();
            frames(&mut script, 13..16, |_| vec![seen(1, 1)]);
            script.mask_hold();
            1
        }
    };
    if track != 1 {
        script.confirmed_from(track, ms(13));
    }
    let start = if matches!(drop, Dropping::StyleChange) {
        16
    } else {
        13
    };
    frames(&mut script, start..31, |_| {
        vec![Face::detected(1, track, place(1))]
    });
    script.build().unwrap()
}

pub fn landmark_model_returns_nothing_face_is_untrusted_blurred_or_standing() -> Sequence {
    let mut script = masked("landmark_model_returns_nothing_face_is_untrusted_blurred_or_standing");
    user_masked_until_frame_9(&mut script);
    script.confirmed_from(3, 0);
    script.landmarks(Landmarks::Nothing);
    frames(&mut script, 10..20, |_| vec![seen(1, 1).ready()]);
    frames(&mut script, 20..61, |_| {
        vec![seen(1, 1).ready(), seen(3, 3).ready()]
    });
    script.build().unwrap()
}

/// The user's mask fits until frame 9; then every 100 ms its check gives
/// `ready` on every other frame, never `ready_to_start`, for 12 s.
pub fn a_masked_face_hovering_below_ready_to_start_stands_once_then_blurs_and_is_not_masked_again_stands_to_its_bound_then_blurs()
-> Sequence {
    let mut script = masked("a_masked_face_hovering_below_ready_to_start_stands_to_its_bound");
    user_masked_until_frame_9(&mut script);
    for (j, t) in eleven_seconds(12_330).into_iter().enumerate() {
        let face = if j % 2 == 1 {
            seen(1, 1).ready_not_to_start()
        } else {
            seen(1, 1)
        };
        script.frame(t, &[face]);
    }
    script.build().unwrap()
}

/// Faces 1 and 2 masked until frame 9; on frame 10 the landmark stage
/// returns nothing; then face 1's mask is `ready` but never `ready_to_start`
/// until frame 61, while face 2's fits on both facts.
pub fn a_face_the_landmark_stage_returned_nothing_for_is_masked_again_only_when_ready_to_start()
-> Sequence {
    let mut script = masked("a_face_the_landmark_stage_returned_nothing_for");
    two_masked_until_frame_9(&mut script);
    script.landmarks(Landmarks::Nothing);
    script.frame(ms(10), &[seen(1, 1).ready(), seen(2, 3).ready()]);
    script.landmarks(Landmarks::Answer);
    frames(&mut script, 11..61, |_| {
        vec![seen(1, 1).ready_not_to_start(), seen(2, 3).ready()]
    });
    frames(&mut script, 61..71, |_| {
        vec![seen(1, 1).ready(), seen(2, 3).ready()]
    });
    script.build().unwrap()
}
