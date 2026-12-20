// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the candidate rule (ADR-0004's amendment of 2026-12-20): the
//! first detection of an unconfirmed track beside a detected confirmed face
//! gets no region (Q); a missed record of one such detection is released
//! while a confirmed face qualifies (P); a plan marked by either is never
//! kept for the freeze. Each runs on every rig `each_rig` builds, so the
//! plan of `update` and the plan of the health-mask style are both held to
//! it. Times are stamps; nothing sleeps.

use super::hold::{Fit, MaskRig};
use super::*;

/// A policy driven frame by frame, whichever plan builder it uses.
trait Drive {
    /// Plans the frame at `millis` from `tracks`, trusting the masks of the
    /// tracks in `trusted` where masks exist.
    fn go_trusting(&mut self, millis: u64, tracks: &[FaceTrack], trusted: &[u32]) -> PolicyOutput;
    fn rig(&self) -> &Rig;
    fn rig_mut(&mut self) -> &mut Rig;

    fn go(&mut self, millis: u64, tracks: &[FaceTrack]) -> PolicyOutput {
        self.go_trusting(millis, tracks, &[])
    }
}

impl Drive for Rig {
    fn go_trusting(&mut self, millis: u64, tracks: &[FaceTrack], _: &[u32]) -> PolicyOutput {
        self.step(millis, tracks)
    }

    fn rig(&self) -> &Rig {
        self
    }

    fn rig_mut(&mut self) -> &mut Rig {
        self
    }
}

impl Drive for MaskRig {
    fn go_trusting(&mut self, millis: u64, tracks: &[FaceTrack], trusted: &[u32]) -> PolicyOutput {
        let fits: Vec<(u32, Fit)> = trusted.iter().map(|id| (*id, Fit::Yes)).collect();
        self.step(millis, tracks, &fits)
    }

    fn rig(&self) -> &Rig {
        &self.rig
    }

    fn rig_mut(&mut self) -> &mut Rig {
        &mut self.rig
    }
}

/// Runs `test` on a fresh rig of each plan builder: `update`'s, and the
/// health-mask style's two phases.
fn each_rig(test: impl Fn(&mut dyn Drive)) {
    test(&mut Rig::new());
    test(&mut MaskRig::new());
}

/// The confirmed face every test sets candidates beside.
fn confirmed() -> FaceTrack {
    seen(1, face_at(40))
}

/// The candidate: track 5, unconfirmed, at x 300.
fn candidate() -> FaceTrack {
    unconfirmed(5, face_at(300))
}

/// The candidate missed, `lost_ms` after its last detection.
fn missed(lost_ms: u64) -> FaceTrack {
    predicted_unconfirmed(5, face_at(300), lost_ms)
}

/// Another unconfirmed track, 6 at x 500.
fn other() -> FaceTrack {
    unconfirmed(6, face_at(500))
}

/// The track ids of the plan's regions, sorted.
fn tracks_of_regions(d: &dyn Drive) -> Vec<u32> {
    let regions = d.rig().plan.regions().iter();
    let mut ids: Vec<u32> = regions.filter_map(|r| r.track().map(|t| t.0)).collect();
    ids.sort_unstable();
    ids
}

fn has_region(d: &dyn Drive, id: u32) -> bool {
    tracks_of_regions(d).contains(&id)
}

fn may_freeze(d: &dyn Drive) -> bool {
    d.rig().plan.may_freeze()
}

/// The record that holds track `id`.
fn record(d: &dyn Drive, id: u32) -> Face {
    let mut faces = d.rig().policy.faces.iter().flatten();
    *faces
        .find(|f| f.track == Some(TrackId(id)))
        .unwrap_or_else(|| panic!("no record holds track {id}"))
}

fn in_table(d: &dyn Drive, id: u32) -> bool {
    d.rig().policy.seen.contains(&Some(TrackId(id)))
}

/// The confirmed face alone at 0 ms, then the candidate's first detection
/// beside it at 33 ms.
fn withheld_at_33(d: &mut dyn Drive) {
    d.go(0, &[confirmed()]);
    d.go(33, &[candidate(), confirmed()]);
}

/// As `withheld_at_33`, then the candidate missed at 66 ms beside the
/// confirmed face, still detected: released.
fn released_at_66(d: &mut dyn Drive) {
    withheld_at_33(d);
    d.go(66, &[missed(33), confirmed()]);
}

// Q: the first detection.

#[test]
fn a_first_detection_beside_a_detected_confirmed_face_gets_no_region() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        assert_eq!(d.go(33, &[candidate(), confirmed()]), PolicyOutput::Covered);
        assert_eq!(tracks_of_regions(d), [1]);
    });
}

#[test]
fn a_first_detection_alone_is_covered_at_once() {
    each_rig(|d| {
        d.go(0, &[]);
        assert_eq!(d.go(33, &[candidate()]), PolicyOutput::Covered);
        assert_eq!(tracks_of_regions(d), [5]);
    });
}

#[test]
fn a_first_detection_beside_candidates_only_is_covered() {
    each_rig(|d| {
        d.go(0, &[]);
        d.go(33, &[other()]);
        d.go(66, &[candidate(), other()]);
        assert_eq!(tracks_of_regions(d), [5, 6]);
    });
}

#[test]
fn a_first_detection_beside_a_held_confirmed_face_is_covered() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        let held = predicted(1, face_at(40), 33);
        assert_eq!(d.go(33, &[candidate(), held]), PolicyOutput::Holding);
        assert_eq!(tracks_of_regions(d), [1, 5]);
    });
}

/// Face 1 at x 300 lost past the grace, then unconfirmed track 3 detected
/// on its place at 700 ms: 3 takes face 1's confirmation in that frame.
fn inheriting(d: &mut dyn Drive) -> FaceTrack {
    let heir = unconfirmed(3, face_at(40));
    d.go(0, &[seen(1, face_at(40))]);
    d.go(600, &[]);
    heir
}

#[test]
fn a_first_detection_beside_a_face_confirmed_by_inheritance_before_this_frame_is_withheld() {
    each_rig(|d| {
        let heir = inheriting(d);
        d.go(700, &[heir]);
        assert!(record(d, 3).confirmed, "inherited at 700 ms");
        d.go(733, &[heir, candidate()]);
        assert_eq!(tracks_of_regions(d), [3]);
    });
}

#[test]
fn a_first_detection_beside_a_face_that_inherits_in_this_frame_is_covered() {
    each_rig(|d| {
        let heir = inheriting(d);
        d.go(700, &[heir, candidate()]);
        assert!(record(d, 3).confirmed, "inherited at 700 ms");
        assert_eq!(tracks_of_regions(d), [3, 5]);
    });
}

#[test]
fn a_first_detection_beside_a_face_the_tracker_confirms_in_this_frame_is_withheld() {
    each_rig(|d| {
        d.go(0, &[]);
        d.go(33, &[unconfirmed(1, face_at(40))]);
        d.go(66, &[confirmed(), candidate()]);
        assert_eq!(tracks_of_regions(d), [1]);
    });
}

#[test]
fn a_first_detection_beside_a_confirmed_face_whose_region_is_outside_the_frame_is_covered() {
    each_rig(|d| {
        let outside = seen(1, rect(-200, 100, 40, 40));
        d.go(0, &[outside]);
        assert_eq!(d.go(33, &[outside, candidate()]), PolicyOutput::Covered);
        assert_eq!(tracks_of_regions(d), [5]);
    });
}

#[test]
fn a_first_record_confirmed_at_birth_is_covered() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        d.go(33, &[confirmed(), seen(5, face_at(300))]);
        assert_eq!(tracks_of_regions(d), [1, 5]);
    });
}

#[test]
fn a_record_first_made_from_a_prediction_keeps_its_region_at_its_first_detection() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        let first = predicted_unconfirmed(7, face_at(300), 33);
        assert_eq!(d.go(33, &[first, confirmed()]), PolicyOutput::Holding);
        assert_eq!(tracks_of_regions(d), [1, 7]);
        d.go(66, &[unconfirmed(7, face_at(300)), confirmed()]);
        assert_eq!(tracks_of_regions(d), [1, 7]);
    });
}

/// A trusted face keeps its mask in a frame in which a candidate is
/// withheld. (A trusted record is always confirmed, so this cannot tell in
/// which order `fill_masked` asks for trust and for the withholding.)
#[test]
fn a_face_with_a_trusted_mask_is_never_withheld() {
    each_rig(|d| {
        d.go_trusting(0, &[confirmed()], &[1]);
        d.go_trusting(33, &[confirmed()], &[1]);
        d.go_trusting(66, &[candidate(), confirmed()], &[1, 5]);
        assert_eq!(tracks_of_regions(d), [1]);
    });
}

#[test]
fn a_second_detection_is_never_withheld() {
    each_rig(|d| {
        withheld_at_33(d);
        d.go(66, &[candidate(), confirmed()]);
        assert_eq!(tracks_of_regions(d), [1, 5], "the next frame");
        d.go(99, &[missed(33), confirmed()]);
        d.go(132, &[candidate(), confirmed()]);
        assert_eq!(tracks_of_regions(d), [1, 5], "after a miss");
    });
}

#[test]
fn a_detection_under_a_reused_id_far_from_its_old_record_is_covered() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        d.go(33, &[confirmed(), seen(5, face_at(300))]);
        d.go(66, &[confirmed(), unconfirmed(5, face_at(500))]);
        assert!(d.rig().covers(face_at(500)));
        let regions = d.rig().plan.regions().iter();
        let fives = regions.filter(|r| r.track() == Some(TrackId(5))).count();
        assert_eq!(fives, 1, "the new detection's region");
    });
}

#[test]
fn a_track_whose_predictions_made_no_record_is_first_at_its_first_detection() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        let stale = predicted_unconfirmed(5, face_at(300), 600);
        d.go(33, &[confirmed(), stale]);
        assert_eq!(tracks_of_regions(d), [1], "forgotten: no record");
        d.go(66, &[confirmed(), candidate()]);
        assert_eq!(tracks_of_regions(d), [1]);
    });
}

// P: the missed record of one detection.

#[test]
fn a_missed_first_record_is_released_beside_a_detected_confirmed_face() {
    each_rig(|d| {
        released_at_66(d);
        assert_eq!(tracks_of_regions(d), [1]);
        assert!(record(d, 5).released);
    });
}

#[test]
fn a_missed_first_record_is_released_beside_a_confirmed_face_held_since_not_before_it() {
    each_rig(|d| {
        withheld_at_33(d);
        let held = predicted(1, face_at(40), 33);
        assert_eq!(d.go(66, &[missed(33), held]), PolicyOutput::Holding);
        assert_eq!(record(d, 1).last_detected, record(d, 5).last_detected);
        assert_eq!(tracks_of_regions(d), [1]);
    });
}

#[test]
fn a_missed_first_record_is_held_alone() {
    each_rig(|d| {
        d.go(0, &[]);
        d.go(33, &[candidate()]);
        assert_eq!(d.go(66, &[missed(33)]), PolicyOutput::Holding);
        assert_eq!(tracks_of_regions(d), [5]);
    });
}

#[test]
fn a_missed_first_record_is_held_beside_candidates_only() {
    each_rig(|d| {
        d.go(0, &[]);
        d.go(33, &[candidate(), other()]);
        d.go(66, &[missed(33), other()]);
        assert_eq!(tracks_of_regions(d), [5, 6]);
    });
}

#[test]
fn a_missed_first_record_is_held_beside_a_confirmed_face_held_since_before_it() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        d.go(33, &[candidate(), predicted(1, face_at(40), 33)]);
        assert_eq!(tracks_of_regions(d), [1, 5], "beside a held face: covered");
        d.go(66, &[missed(33), predicted(1, face_at(40), 66)]);
        assert_eq!(tracks_of_regions(d), [1, 5]);
    });
}

#[test]
fn a_released_record_is_held_again_when_the_qualifying_faces_regions_clip_out() {
    // Face 1 walks out over the left edge; at -80 its region lies wholly
    // outside the frame, and its record is detected, not held.
    each_rig(|d| {
        d.go(0, &[seen(1, face_at(0))]);
        d.go(33, &[candidate(), seen(1, face_at(0))]);
        d.go(66, &[missed(33), seen(1, face_at(-40))]);
        assert_eq!(tracks_of_regions(d), [1], "released");
        assert_eq!(
            d.go(99, &[missed(66), seen(1, face_at(-80))]),
            PolicyOutput::Holding
        );
        assert!(d.rig().covers(face_at(300)));
        assert!(!record(d, 5).released);
    });
}

#[test]
fn a_candidate_held_alone_is_released_when_a_confirmed_face_is_detected_later_in_its_hold() {
    each_rig(|d| {
        d.go(0, &[]);
        d.go(33, &[candidate()]);
        assert_eq!(d.go(66, &[missed(33)]), PolicyOutput::Holding);
        assert_eq!(d.go(99, &[missed(66), confirmed()]), PolicyOutput::Covered);
        assert_eq!(tracks_of_regions(d), [1]);
    });
}

#[test]
fn a_released_record_is_not_made_again_by_its_tracks_predictions() {
    each_rig(|d| {
        withheld_at_33(d);
        for ms in (66..=533).step_by(33) {
            d.go(ms, &[missed(ms - 33), confirmed()]);
            assert_eq!(tracks_of_regions(d), [1], "at {ms} ms");
            let faces = d.rig().policy.faces.iter().flatten();
            let fives = faces.filter(|f| f.track == Some(TrackId(5))).count();
            assert_eq!(fives, 1, "one record of track 5 at {ms} ms");
        }
    });
}

#[test]
fn a_released_record_does_not_make_the_frame_holding() {
    each_rig(|d| {
        withheld_at_33(d);
        assert_eq!(d.go(66, &[missed(33), confirmed()]), PolicyOutput::Covered);
    });
}

#[test]
fn a_released_record_freed_and_predicted_again_within_the_grace_is_held_as_today() {
    // Freed at 600 ms (its one detection at 33 ms); the tracker, which
    // counts its own loss, predicts it lost for 100 ms only: a record made
    // from a prediction, held for the rest of that grace.
    each_rig(|d| {
        released_at_66(d);
        let again = predicted_unconfirmed(5, face_at(300), 100);
        assert_eq!(d.go(600, &[again, confirmed()]), PolicyOutput::Holding);
        assert!(!record(d, 5).first_of_track);
        assert!(d.rig().covers(face_at(300)));
    });
}

#[test]
fn a_released_record_confirmed_by_a_prediction_is_held_again() {
    each_rig(|d| {
        released_at_66(d);
        let confirmed_now = predicted(5, face_at(300), 66);
        assert_eq!(
            d.go(99, &[confirmed_now, confirmed()]),
            PolicyOutput::Holding
        );
        assert!(d.rig().covers(face_at(300)));
    });
}

// Q and P together.

#[test]
fn detected_missed_detected_missed_beside_a_confirmed_face() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        let mut seen_at = Vec::new();
        for (ms, five) in [
            (33, candidate()),
            (66, missed(33)),
            (99, candidate()),
            (132, missed(33)),
        ] {
            let output = d.go(ms, &[five, confirmed()]);
            seen_at.push((output, tracks_of_regions(d)));
        }
        let (covered, holding) = (PolicyOutput::Covered, PolicyOutput::Holding);
        assert_eq!(
            seen_at,
            [
                (covered, vec![1]),
                (covered, vec![1]),
                (covered, vec![1, 5]),
                (holding, vec![1, 5]),
            ]
        );
    });
}

#[test]
fn a_candidate_detected_again_after_its_released_record_was_freed_is_covered() {
    each_rig(|d| {
        withheld_at_33(d);
        for k in 1..=18 {
            let ms = 33 + 33 * k;
            d.go(ms, &[missed(ms - 33), confirmed()]);
        }
        d.go(660, &[candidate(), confirmed()]);
        assert_eq!(tracks_of_regions(d), [1, 5]);
    });
}

#[test]
fn a_new_track_id_after_the_tracker_dropped_the_old_one_is_withheld_once_again() {
    each_rig(|d| {
        withheld_at_33(d);
        for ms in (66..=1300).step_by(33) {
            d.go(ms, &[confirmed()]);
        }
        d.go(1333, &[unconfirmed(6, face_at(300)), confirmed()]);
        assert_eq!(tracks_of_regions(d), [1]);
    });
}

#[test]
fn the_user_who_sits_down_beside_a_confirmed_picture_is_withheld_for_a_frame_and_released_if_missed()
 {
    // A confirmed face on a picture on the wall; the user sits down at
    // 33 ms, is missed at 66 ms and detected again from 99 ms on.
    each_rig(|d| {
        let picture = seen(1, face_at(40));
        let user = candidate;
        d.go(0, &[picture]);
        d.go(33, &[user(), picture]);
        assert!(!d.rig().covers(face_at(300)), "withheld");
        d.go(66, &[missed(33), picture]);
        assert!(!d.rig().covers(face_at(300)), "released");
        for ms in [99, 132, 165] {
            d.go(ms, &[user(), picture]);
            assert!(d.rig().covers(face_at(300)), "at {ms} ms");
        }
    });
}

#[test]
fn a_confirmed_faces_new_track_beside_another_detected_confirmed_face_is_withheld_for_a_frame() {
    // Face 2 at x 450 comes back under new track 7 while its own record is
    // held: track 7's region is withheld, the held region still covers it.
    each_rig(|d| {
        d.go(0, &[confirmed(), seen(2, face_at(450))]);
        let new_track = unconfirmed(7, face_at(450));
        d.go(33, &[confirmed(), new_track]);
        assert!(!has_region(d, 7), "withheld");
        assert!(d.rig().covers(face_at(450)), "under face 2's held region");
        d.go(66, &[confirmed(), new_track]);
        assert!(has_region(d, 7));
    });
}

#[test]
fn a_return_into_its_own_remembered_region_is_not_withheld() {
    each_rig(|d| {
        d.go(0, &[confirmed(), seen(2, face_at(300))]);
        d.go(600, &[confirmed()]);
        d.go(633, &[confirmed(), unconfirmed(9, face_at(300))]);
        assert!(has_region(d, 9));
    });
}

// The table and the windows.

#[test]
fn an_unreported_id_leaves_the_table() {
    each_rig(|d| {
        withheld_at_33(d);
        assert!(in_table(d, 5));
        d.go(66, &[confirmed()]);
        assert!(!in_table(d, 5));
        assert!(in_table(d, 1));
    });
}

#[test]
fn a_new_generation_clears_the_table() {
    each_rig(|d| {
        withheld_at_33(d);
        d.rig_mut().new_generation();
        d.go(66, &[confirmed(), missed(33)]);
        assert!(!in_table(d, 5));
        assert!(in_table(d, 1));
    });
}

#[test]
fn a_capture_silence_keeps_the_table() {
    each_rig(|d| {
        withheld_at_33(d);
        let rig = d.rig_mut();
        rig.policy.capture_silence(&mut rig.plan);
        assert!(in_table(d, 5) && in_table(d, 1));
    });
}

#[test]
fn with_no_free_slot_a_record_is_not_first() {
    each_rig(|d| {
        withheld_at_33(d);
        assert!(record(d, 5).first_of_track);
        let policy = &mut d.rig_mut().policy;
        policy.seen = std::array::from_fn(|at| Some(TrackId(100 + u32::try_from(at).unwrap())));
        policy.mark_seen(&[candidate()]);
        assert!(!in_table(d, 5));
        assert!(!record(d, 5).first_of_track);
    });
}

#[test]
fn a_record_made_on_the_first_frame_after_a_reset_is_not_first() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        let rig = d.rig_mut();
        rig.policy.reset(&mut rig.plan);
        d.go(33, &[candidate(), confirmed()]);
        assert_eq!(tracks_of_regions(d), [1, 5]);
        d.go(66, &[missed(33), confirmed()]);
        assert_eq!(tracks_of_regions(d), [1, 5], "held");
    });
}

#[test]
fn a_record_made_on_the_first_frame_of_a_new_generation_is_not_first() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        d.rig_mut().new_generation();
        d.go(33, &[candidate(), confirmed()]);
        assert_eq!(tracks_of_regions(d), [1, 5]);
        d.go(66, &[missed(33), confirmed()]);
        assert_eq!(tracks_of_regions(d), [1, 5], "held");
    });
}

#[test]
fn a_track_detected_in_the_neutral_window_is_never_withheld() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        assert_eq!(d.go(33, &crowd()), PolicyOutput::Neutral);
        assert_eq!(d.go(66, &[confirmed(), candidate()]), PolicyOutput::Neutral);
        assert!(!record(d, 5).first_of_track);
        d.go(600, &[confirmed(), candidate()]);
        assert_eq!(tracks_of_regions(d), [1, 5]);
    });
}

#[test]
fn a_track_predicted_into_a_record_in_the_window_is_covered_at_its_next_detection() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        d.go(33, &crowd());
        d.go(66, &[confirmed(), missed(10)]);
        d.go(550, &[confirmed(), candidate()]);
        assert_eq!(tracks_of_regions(d), [1, 5]);
    });
}

#[test]
fn a_track_not_detected_in_the_window_is_first_after_it() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        d.go(33, &crowd());
        d.go(66, &[confirmed()]);
        d.go(600, &[confirmed(), candidate()]);
        assert_eq!(tracks_of_regions(d), [1]);
    });
}

#[test]
fn a_record_made_in_the_neutral_window_is_never_released() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        d.go(33, &crowd());
        d.go(66, &[confirmed(), candidate()]);
        assert_eq!(
            d.go(550, &[confirmed(), missed(484)]),
            PolicyOutput::Holding
        );
        assert!(d.rig().covers(face_at(300)));
    });
}

#[test]
fn nothing_is_marked_on_a_refused_frame() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        let mut refused = crowd();
        refused.push(candidate());
        assert_eq!(d.go(33, &refused), PolicyOutput::Neutral);
        let table: Vec<_> = d.rig().policy.seen.iter().flatten().copied().collect();
        assert_eq!(table, [TrackId(1)]);
    });
    // C2: a newcomer that finds every record taken.
    let (mut rig, staying) = rig_with_a_full_table();
    let mut with_newcomer = staying;
    with_newcomer.push(unconfirmed(200, rect(600, 440, 4, 4)));
    let before = rig.policy.seen;
    assert_eq!(rig.step(800, &with_newcomer), PolicyOutput::Neutral);
    assert_eq!(rig.policy.seen, before);
    let mut faces = rig.policy.faces.iter().flatten();
    assert!(faces.all(|f| f.track != Some(TrackId(200))));
}

// The freeze guard.

#[test]
fn a_plan_in_which_a_region_was_withheld_may_not_freeze() {
    each_rig(|d| {
        d.go(0, &[confirmed()]);
        assert!(may_freeze(d));
        d.go(33, &[candidate(), confirmed()]);
        assert!(!may_freeze(d));
    });
}

#[test]
fn a_plan_with_a_released_record_may_not_freeze_until_the_record_is_freed() {
    each_rig(|d| {
        withheld_at_33(d);
        for ms in (66..=533).step_by(33) {
            d.go(ms, &[missed(ms - 33), confirmed()]);
            assert!(!may_freeze(d), "at {ms} ms");
        }
        d.go(566, &[missed(533), confirmed()]);
        assert!(may_freeze(d), "freed");
    });
}

#[test]
fn every_other_plan_may_freeze() {
    each_rig(|d| {
        assert!(may_freeze(d), "never begun");
        let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        let frames = [
            (0, vec![], PolicyOutput::Neutral),
            (33, vec![candidate()], PolicyOutput::Covered),
            (66, vec![missed(33)], PolicyOutput::Holding),
            (99, vec![candidate(), confirmed()], PolicyOutput::Covered),
            (800, vec![], lost),
        ];
        for (ms, tracks, expected) in frames {
            assert_eq!(d.go(ms, &tracks), expected, "at {ms} ms");
            assert!(may_freeze(d), "at {ms} ms");
        }
        d.rig_mut().covering = Covering::Off;
        d.go(833, &[confirmed()]);
        d.go(866, &[unconfirmed(8, face_at(300)), confirmed()]);
        assert_eq!(d.rig().plan.policy(), PolicyOutput::NotCovering);
        assert!(may_freeze(d), "covering off");
    });
}
