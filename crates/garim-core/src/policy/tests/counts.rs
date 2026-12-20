// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the rule that only a face that counts is covered (ADR-0004's
//! second amendment of 2026-12-20): a record counts when it is confirmed
//! (its own bit, inherited confirmation included) or exempt (made while the
//! run's exemption was open: from a start, a reset, a new generation or a
//! capture silence, up to and including the frame in which a confirmed
//! record is next detected). Each test runs on every rig `each_rig` builds,
//! so the plan of `update` and the plan of the health-mask style are both
//! held to it, unless it says otherwise. Times are stamps; nothing sleeps.
//!
//! Faces are `face_at(x)`, 40x40 at (x, 100). The confirmed face A is at
//! x 40; its held region reaches 44 px beyond its box, so x 100 lies inside
//! it and x 300 and x 500 lie well outside (more than 2.5 box widths away).

use super::hold::MaskRig;
use super::*;

/// A policy driven frame by frame, whichever plan builder it uses.
trait Drive {
    /// Plans the frame at `millis` from `inference`.
    fn run(&mut self, millis: u64, inference: Result<&[FaceTrack], StageError>) -> PolicyOutput;
    fn rig(&self) -> &Rig;
    fn rig_mut(&mut self) -> &mut Rig;

    fn go(&mut self, millis: u64, tracks: &[FaceTrack]) -> PolicyOutput {
        self.run(millis, Ok(tracks))
    }

    fn fail(&mut self, millis: u64, error: StageError) -> PolicyOutput {
        self.run(millis, Err(error))
    }

    fn silence(&mut self) {
        let rig = self.rig_mut();
        rig.policy.capture_silence(&mut rig.plan);
    }

    fn reset(&mut self) {
        let rig = self.rig_mut();
        rig.policy.reset(&mut rig.plan);
    }
}

impl Drive for Rig {
    fn run(&mut self, millis: u64, inference: Result<&[FaceTrack], StageError>) -> PolicyOutput {
        self.feed(millis, inference)
    }

    fn rig(&self) -> &Rig {
        self
    }

    fn rig_mut(&mut self) -> &mut Rig {
        self
    }
}

/// The health-mask style's rig, every listed target's mask ready, so a face
/// that counts may be masked as well as blurred.
impl Drive for MaskRig {
    fn run(&mut self, millis: u64, inference: Result<&[FaceTrack], StageError>) -> PolicyOutput {
        self.run_at(at(millis), inference, |t| Ok(all_ready(t)))
    }

    fn rig(&self) -> &Rig {
        &self.rig
    }

    fn rig_mut(&mut self) -> &mut Rig {
        &mut self.rig
    }
}

/// The landmark side's answer: every listed target is ready.
fn all_ready(targets: [Option<TrackId>; 2]) -> MaskReadiness {
    let entry = |t: Option<TrackId>| {
        t.map(|track| LandmarkTarget {
            track,
            ready: true,
            ready_to_start: true,
        })
    };
    MaskReadiness {
        targets: [entry(targets[0]), entry(targets[1])],
    }
}

/// Runs `test` on a fresh rig of each plan builder: `update`'s, and the
/// health-mask style's two phases.
fn each_rig(test: impl Fn(&mut dyn Drive)) {
    test(&mut Rig::new());
    test(&mut MaskRig::new());
}

/// The confirmed face A: track 1 at x 40.
fn a() -> FaceTrack {
    seen(1, face_at(40))
}

/// A missed, `lost_ms` after its last detection.
fn a_missed(lost_ms: u64) -> FaceTrack {
    predicted(1, face_at(40), lost_ms)
}

/// An unconfirmed track `id` detected at x.
fn new(id: u32, x: i32) -> FaceTrack {
    unconfirmed(id, face_at(x))
}

/// An unconfirmed track `id` at x missed, `lost_ms` after its last
/// detection.
fn new_missed(id: u32, x: i32, lost_ms: u64) -> FaceTrack {
    predicted_unconfirmed(id, face_at(x), lost_ms)
}

/// The track ids of the plan's regions, sorted.
fn tracks_of_regions(d: &dyn Drive) -> Vec<u32> {
    let regions = d.rig().plan.regions().iter();
    let mut ids: Vec<u32> = regions.filter_map(|r| r.track().map(|t| t.0)).collect();
    ids.sort_unstable();
    ids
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

/// Whether the run's exemption is open.
fn exempting(d: &dyn Drive) -> bool {
    d.rig().policy.run.is_some_and(|run| run.exempting)
}

const DETECT_ERROR: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Retry,
};

// The flag and the bit.

#[test]
fn a_record_made_in_the_clearing_frame_is_exempt_and_one_made_the_frame_after_is_not() {
    each_rig(|d| {
        d.go(0, &[new(1, 40)]);
        assert!(exempting(d), "no confirmed face yet");
        // The tracker confirms track 1 at 33: the flag closes after this
        // frame's records are made.
        d.go(33, &[a(), new(5, 300)]);
        assert!(!exempting(d));
        assert!(record(d, 5).exempt, "made in the clearing frame");
        assert_eq!(tracks_of_regions(d), [1, 5]);
        d.go(66, &[a(), new(5, 300), new(6, 500)]);
        assert!(record(d, 5).exempt, "kept for its life");
        assert!(!record(d, 6).exempt, "made the frame after");
        assert_eq!(tracks_of_regions(d), [1, 5]);
    });
}

#[test]
fn a_new_generation_and_a_reset_open_the_exemption() {
    each_rig(|d| {
        d.go(0, &[a()]);
        assert!(!exempting(d));
        d.reset();
        d.go(33, &[new(5, 300)]);
        assert!(exempting(d), "after a reset");
        assert!(record(d, 5).exempt);
        assert_eq!(tracks_of_regions(d), [5]);
        d.go(66, &[a(), new(5, 300)]);
        assert!(!exempting(d));
        d.rig_mut().new_generation();
        d.go(99, &[new(6, 500)]);
        assert!(exempting(d), "on a new generation");
        assert!(record(d, 6).exempt);
        assert_eq!(tracks_of_regions(d), [6]);
    });
}

#[test]
fn covering_off_does_not_stop_the_flag_from_clearing() {
    each_rig(|d| {
        d.rig_mut().covering = Covering::Off;
        assert_eq!(d.go(0, &[a()]), PolicyOutput::NotCovering);
        assert!(!exempting(d));
        d.rig_mut().covering = Covering::On;
        d.go(33, &[a(), new(5, 300)]);
        assert!(!record(d, 5).exempt);
        assert_eq!(tracks_of_regions(d), [1]);
    });
}

/// A capture silence of 0.2 s; the first frame after it has A predicted
/// only, so no confirmed record is detected there. B, outside A's held
/// region, arrives in the next frame and C a frame later: both exempt.
#[test]
fn a_held_confirmed_record_does_not_end_the_exemption() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.silence();
        assert!(exempting(d), "a silence opens the exemption");
        d.go(200, &[a_missed(200)]);
        assert!(exempting(d), "A is held, not detected");
        let output = d.go(233, &[a_missed(233), new(5, 300)]);
        assert_eq!(
            (output, tracks_of_regions(d)),
            (PolicyOutput::Holding, vec![1, 5])
        );
        let output = d.go(266, &[a_missed(266), new(5, 300), new(6, 500)]);
        assert!(exempting(d));
        assert!(record(d, 5).exempt && record(d, 6).exempt);
        assert_eq!(
            (output, tracks_of_regions(d)),
            (PolicyOutput::Holding, vec![1, 5, 6])
        );
    });
}

/// 64 unconfirmed records fill the table while the flag is open; a frame
/// with a confirmed newcomer finds no free record (C2) and is refused: the
/// flag stays open, and a face that comes after the window is exempt.
#[test]
fn a_refused_frame_with_a_confirmed_detection_leaves_the_flag() {
    let unconfirmed_grid = |first, count| -> Vec<FaceTrack> {
        grid(first, count)
            .into_iter()
            .map(|t| t.with_confirmed(false))
            .collect()
    };
    each_rig(|d| {
        d.go(0, &unconfirmed_grid(0, 32));
        assert_eq!(d.go(400, &unconfirmed_grid(32, 32)), PolicyOutput::Holding);
        let mut refused = unconfirmed_grid(32, 31);
        refused.push(seen(100, rect(600, 440, 4, 4)));
        assert_eq!(d.go(450, &refused), PolicyOutput::Neutral);
        assert!(exempting(d), "refused: the flag stays open");
        assert_eq!(d.go(1000, &[new(7, 300)]), PolicyOutput::Covered);
        assert!(record(d, 7).exempt);
        assert_eq!(tracks_of_regions(d), [7]);
    });
}

#[test]
fn an_exempt_record_that_lapses_after_a_confirmed_face_was_seen_comes_back_not_exempt() {
    each_rig(|d| {
        d.go(0, &[new(5, 300)]);
        d.go(33, &[a(), new(5, 300)]);
        assert!(record(d, 5).exempt);
        // Track 5 unreported past its grace: its record is freed at 600.
        d.go(600, &[a()]);
        d.go(633, &[a(), new(5, 300)]);
        assert!(!record(d, 5).exempt);
        assert_eq!(tracks_of_regions(d), [1]);
    });
}

/// Track 5's record, freed past its grace while the tracker, which counts
/// its own loss, still predicts it within its grace: the prediction makes
/// the record again, after the flag closed (the design's cost 3).
#[test]
fn an_exempt_record_remade_from_a_prediction_after_the_flag_closed_is_not_exempt() {
    let mut rig = Rig::new();
    rig.step(0, &[new(5, 300)]);
    rig.step(33, &[a()]);
    assert!(record(&rig, 5).exempt);
    let output = rig.step(600, &[a(), new_missed(5, 300, 100)]);
    assert!(!record(&rig, 5).exempt);
    assert_eq!(
        (output, tracks_of_regions(&rig)),
        (PolicyOutput::Covered, vec![1])
    );
}

/// A, confirmed, lost past the grace and remembered; a silence of over a
/// second; the first frame after it has no tracks; B from the third frame,
/// away from A's place: exempt on every frame.
#[test]
fn the_exemption_after_a_silence_lasts_until_a_confirmed_face_is_detected() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(600, &[]);
        d.silence();
        d.go(1700, &[]);
        d.go(1733, &[]);
        for ms in (1766..=2300).step_by(33) {
            let output = d.go(ms, &[new(5, 300)]);
            assert!(exempting(d), "at {ms}");
            assert!(record(d, 5).exempt, "at {ms}");
            assert_eq!(output, PolicyOutput::Covered, "at {ms}");
            assert!(d.rig().covers(face_at(300)), "at {ms}");
        }
    });
    // Covering off: `NotCovering` from B's first detection, never the
    // neutral frame.
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(600, &[]);
        d.silence();
        d.rig_mut().covering = Covering::Off;
        d.go(1700, &[]);
        d.go(1733, &[]);
        for ms in (1766..=2300).step_by(33) {
            assert_eq!(
                d.go(ms, &[new(5, 300)]),
                PolicyOutput::NotCovering,
                "at {ms}"
            );
        }
    });
}

/// A silence of 0.4 s; A detected in the first frame after it closes the
/// flag; B 0.2 s later is not exempt.
#[test]
fn a_short_silence_with_the_confirmed_face_still_detected_ends_the_exemption() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.silence();
        d.go(400, &[a()]);
        assert!(!exempting(d));
        let output = d.go(600, &[a(), new(5, 300)]);
        assert!(!record(d, 5).exempt);
        assert_eq!(
            (output, tracks_of_regions(d)),
            (PolicyOutput::Covered, vec![1])
        );
    });
}

/// A remembered; a silence; track 3, unconfirmed, on A's place inherits A's
/// confirmation and closes the flag; C, made in that frame, is exempt; D,
/// made the frame after, is not.
#[test]
fn after_a_silence_a_face_that_inherits_its_remembered_place_ends_the_exemption() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(600, &[]);
        d.silence();
        d.go(1700, &[new(3, 40), new(7, 500)]);
        assert!(!new(3, 40).confirmed());
        assert!(!exempting(d));
        assert!(record(d, 7).exempt, "C");
        assert_eq!(tracks_of_regions(d), [3, 7]);
        d.go(1733, &[new(3, 40), new(7, 500), new(8, 300)]);
        assert!(!record(d, 8).exempt, "D");
        assert_eq!(tracks_of_regions(d), [3, 7]);
    });
}

/// A confirmed; B made at 33, not exempt; A lost past its grace; a silence;
/// B still detected after it: the reopened flag is not handed to B.
#[test]
fn a_record_made_before_a_silence_that_did_not_count_does_not_count_after_it() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(33, &[a(), new(5, 300)]);
        let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        assert_eq!(d.go(600, &[new(5, 300)]), lost);
        d.silence();
        assert_eq!(d.go(900, &[new(5, 300)]), lost);
        assert!(exempting(d));
        assert!(!record(d, 5).exempt);
        assert!(d.rig().plan.regions().is_empty());
        assert_eq!(d.go(933, &[a(), new(5, 300)]), PolicyOutput::Covered);
        assert_eq!(tracks_of_regions(d), [1]);
    });
}
// Which faces are drawn and decided.

/// Runs `test` on two fresh rigs of each plan builder.
fn each_rig_pair(test: impl Fn(&mut dyn Drive, &mut dyn Drive)) {
    test(&mut Rig::new(), &mut Rig::new());
    test(&mut MaskRig::new(), &mut MaskRig::new());
}

/// Sets the person signal, the face-lost setting and the switch of the
/// next frames.
fn set(d: &mut dyn Drive, person: PersonSignal, face_lost: FaceLostSetting, covering: Covering) {
    let rig = d.rig_mut();
    (rig.person, rig.face_lost, rig.covering) = (person, face_lost, covering);
}

const PERSONS: [PersonSignal; 3] = [
    PersonSignal::Absent,
    PersonSignal::Present,
    PersonSignal::Unknown,
];

#[test]
fn a_face_first_seen_after_a_confirmed_face_gets_no_region_until_confirmed() {
    each_rig(|d| {
        d.go(0, &[a()]);
        for (ms, b) in [
            (33, new(5, 300)),
            (66, new_missed(5, 300, 33)),
            (99, new(5, 300)),
        ] {
            assert_eq!(d.go(ms, &[a(), b]), PolicyOutput::Covered, "at {ms}");
            assert_eq!(tracks_of_regions(d), [1], "at {ms}");
            assert!(!d.rig().covers(face_at(300)), "at {ms}");
        }
        d.go(132, &[a(), seen(5, face_at(300))]);
        assert_eq!(tracks_of_regions(d), [1, 5], "confirmed");
    });
}

/// After a confirmed face was seen and is remembered, a lone face that does
/// not count gives what the same frame with no face gives, under every
/// face-lost setting, person signal and switch.
#[test]
fn a_lone_face_that_does_not_count_gives_what_an_empty_frame_gives() {
    for face_lost in SETTINGS {
        for person in PERSONS {
            for covering in [Covering::On, Covering::Off] {
                each_rig_pair(|with, without| {
                    let setup = |d: &mut dyn Drive| {
                        d.go(0, &[a()]);
                        d.go(600, &[]);
                        set(d, person, face_lost, covering);
                    };
                    setup(with);
                    setup(without);
                    let got = with.go(700, &[new(5, 300)]);
                    let empty = without.go(700, &[]);
                    let case = format!("{face_lost:?} {person:?} {covering:?}");
                    assert_eq!(got, empty, "{case}");
                    assert_eq!(with.rig().rects(), without.rig().rects(), "{case}");
                });
            }
        }
    }
}

/// A capture silence opens the start-up wait again; its first frame holds
/// only a face that does not count (made before the silence, beside A):
/// the face-lost rows decide, never the neutral frame.
fn after_a_silence_only_a_face_that_does_not_count(d: &mut dyn Drive) {
    d.go(0, &[a()]);
    d.go(33, &[a(), new(5, 300)]);
    d.go(600, &[new(5, 300)]);
    d.silence();
}

#[test]
fn inside_the_start_up_wait_a_face_that_does_not_count_gives_the_face_lost_rows() {
    for face_lost in SETTINGS {
        each_rig(|d| {
            after_a_silence_only_a_face_that_does_not_count(d);
            d.rig_mut().face_lost = face_lost;
            let output = d.go(633, &[new(5, 300)]);
            assert_eq!(output, PolicyOutput::FaceNotFound(face_lost));
            let grace = Duration::from_millis(GRACE);
            assert!(d.rig().policy.in_start_up(at(633), grace));
        });
    }
}

#[test]
fn after_a_short_silence_a_surviving_record_that_does_not_count_gives_the_face_lost_setting_not_neutral()
 {
    each_rig(|d| {
        after_a_silence_only_a_face_that_does_not_count(d);
        d.rig_mut().covering = Covering::Off;
        assert_eq!(d.go(633, &[new(5, 300)]), PolicyOutput::NotCovering);
    });
}

/// Track 5 detected on every third frame, missed between: the tracker,
/// which ends a run at two misses in a row, never confirms it.
fn every_third_frame(k: u64) -> FaceTrack {
    match k % 3 {
        0 => new(5, 300),
        lost => new_missed(5, 300, 33 * lost),
    }
}

#[test]
fn a_track_seen_every_third_frame_after_a_confirmed_face_is_never_covered() {
    each_rig(|d| {
        d.go(0, &[a()]);
        for k in 3..153 {
            let ms = 33 * k;
            let output = d.go(ms, &[a(), every_third_frame(k)]);
            assert_eq!(output, PolicyOutput::Covered, "at {ms}");
            assert_eq!(tracks_of_regions(d), [1], "at {ms}");
        }
    });
}

#[test]
fn a_track_seen_every_third_frame_from_the_start_is_covered_as_before() {
    each_rig(|d| {
        for k in 0..150 {
            let ms = 33 * k;
            let expected = if k % 3 == 0 {
                PolicyOutput::Covered
            } else {
                PolicyOutput::Holding
            };
            assert_eq!(d.go(ms, &[every_third_frame(k)]), expected, "at {ms}");
            assert_eq!(tracks_of_regions(d), [5], "at {ms}");
            assert!(d.rig().covers(face_at(300)), "at {ms}");
        }
    });
}

/// A, unconfirmed, from 0; the tracker confirms it at 330. B from 66,
/// detected on every third frame (hit, missed, missed), so it is never
/// confirmed, and is held at A's confirming frame: B's region on every
/// frame, before and after.
#[test]
fn the_frame_that_first_confirms_a_face_keeps_the_other_exempt_regions() {
    each_rig(|d| {
        for k in 0..45 {
            let ms = 33 * k;
            let a = if ms < 330 { new(1, 40) } else { a() };
            let mut tracks = vec![a];
            if k >= 2 {
                tracks.push(every_third_frame(k - 2));
            }
            d.go(ms, &tracks);
            if k == 10 {
                assert!(!exempting(d), "A confirmed at 330");
                let b = tracks[1].observation();
                assert!(matches!(b, Observation::Predicted { .. }), "B held");
            }
            let expected: &[u32] = if k >= 2 { &[1, 5] } else { &[1] };
            assert_eq!(tracks_of_regions(d), expected, "at {ms}");
        }
    });
}

#[test]
fn a_record_that_does_not_count_made_while_an_exempt_one_is_held_gets_no_region() {
    each_rig(|d| {
        d.go(0, &[new(5, 300)]);
        d.go(33, &[a(), new(5, 300)]);
        let output = d.go(66, &[a(), new_missed(5, 300, 33), new(6, 500)]);
        assert_eq!(output, PolicyOutput::Holding);
        assert_eq!(tracks_of_regions(d), [1, 5]);
        assert!(d.rig().covers(face_at(300)), "E's held region");
    });
}

#[test]
fn a_remembered_place_is_not_kept_covered_for_a_face_that_does_not_count() {
    each_rig(|d| {
        d.go(0, &[a()]);
        let output = d.go(600, &[new(5, 300)]);
        let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        assert_eq!(output, lost);
        assert!(d.rig().plan.regions().is_empty());
    });
}

/// A confirmed; B does not count; a detector error; then a tracker error,
/// after which every track is new and unconfirmed while the flag does not
/// reopen (the design's cost 7).
#[test]
fn an_error_with_a_record_that_does_not_count_is_neutral_and_does_not_reopen_the_exemption() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(33, &[a(), new(5, 300)]);
        assert_eq!(d.fail(66, DETECT_ERROR), PolicyOutput::Neutral);
        d.go(99, &[a(), new(5, 300)]);
        assert_eq!(tracks_of_regions(d), [1], "B after the detector error");
        assert_eq!(d.fail(132, TRACK_ERROR), PolicyOutput::Neutral);
        assert!(!exempting(d));
        // The tracker's new ids: A's under 10 on A's held place, B's under
        // 11; inside the window.
        for ms in (165..=627).step_by(33) {
            let output = d.go(ms, &[new(10, 40), new(11, 300)]);
            assert_eq!(output, PolicyOutput::Neutral, "at {ms}");
        }
        d.go(700, &[new(10, 40), new(11, 300), new(12, 500)]);
        assert_eq!(tracks_of_regions(d), [10], "after the window");
        assert!(!d.rig().covers(face_at(500)), "a track newly appearing");
    });
}

/// A confirmed face detected wholly outside the frame ends the exemption
/// (no condition on its region); a face that does not count beside it
/// leaves no region, so the frame is neutral (R10; the design's cost 6).
#[test]
fn a_confirmed_face_outside_the_frame_ends_the_exemption_and_a_face_that_does_not_count_leaves_the_frame_neutral()
 {
    each_rig(|d| {
        let outside = seen(1, rect(-200, 100, 40, 40));
        assert_eq!(d.go(0, &[outside]), PolicyOutput::Neutral);
        assert!(!exempting(d));
        assert_eq!(d.go(33, &[outside, new(5, 300)]), PolicyOutput::Neutral);
        assert!(d.rig().plan.regions().is_empty());
    });
}

#[test]
fn a_detection_under_a_reused_id_far_from_its_old_record_does_not_count() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(33, &[a(), seen(5, face_at(300))]);
        d.go(66, &[a(), new(5, 500)]);
        assert!(!d.rig().covers(face_at(500)));
        assert!(d.rig().covers(face_at(300)), "the old record's held region");
    });
}

#[test]
fn a_record_confirmed_at_birth_counts() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(33, &[a(), seen(5, face_at(300))]);
        assert_eq!(tracks_of_regions(d), [1, 5]);
    });
}

#[test]
fn a_return_into_its_own_remembered_region_counts_at_once() {
    each_rig(|d| {
        d.go(0, &[a(), seen(2, face_at(300))]);
        d.go(600, &[a()]);
        d.go(633, &[a(), new(9, 300)]);
        assert_eq!(tracks_of_regions(d), [1, 9]);
    });
}

#[test]
fn a_record_that_does_not_count_confirmed_by_a_prediction_is_held() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(33, &[a(), new(5, 300)]);
        let confirmed_now = predicted(5, face_at(300), 33);
        assert_eq!(d.go(66, &[a(), confirmed_now]), PolicyOutput::Holding);
        assert!(d.rig().covers(face_at(300)));
    });
}

/// The user alone: confirmed, then out of view for two seconds, then back
/// on the other side under a new track: the face-lost setting until the
/// tracker confirms the new track.
#[test]
fn a_lone_face_returning_away_from_its_remembered_place_gets_the_face_lost_setting_until_confirmed()
{
    for face_lost in SETTINGS {
        each_rig(|d| {
            d.rig_mut().face_lost = face_lost;
            d.go(0, &[a()]);
            d.go(600, &[]);
            for ms in (2000..2330).step_by(33) {
                let output = d.go(ms, &[new(9, 400)]);
                assert_eq!(output, PolicyOutput::FaceNotFound(face_lost), "at {ms}");
                assert!(d.rig().plan.regions().is_empty(), "at {ms}");
            }
            assert_eq!(d.go(2330, &[seen(9, face_at(400))]), PolicyOutput::Covered);
            assert!(d.rig().covers(face_at(400)));
        });
    }
}

// The freeze mark.

#[test]
fn a_detected_face_that_does_not_count_keeps_the_frame_from_the_freeze() {
    each_rig(|d| {
        d.go(0, &[a()]);
        assert!(may_freeze(d));
        assert_eq!(d.go(33, &[a(), new(5, 300)]), PolicyOutput::Covered);
        assert_eq!(tracks_of_regions(d), [1]);
        assert!(!may_freeze(d));
    });
}

/// B is made after A's confirming detection; A detected, B missed within
/// its grace: A's region only, and the mark alone keeps the frame from the
/// freeze.
#[test]
fn a_missed_record_that_does_not_count_within_its_grace_keeps_the_frame_from_the_freeze() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(33, &[a(), new(5, 300)]);
        for ms in (66..=533).step_by(33) {
            let output = d.go(ms, &[a(), new_missed(5, 300, ms - 33)]);
            assert_eq!(output, PolicyOutput::Covered, "at {ms}");
            assert_eq!(tracks_of_regions(d), [1], "at {ms}");
            assert!(!may_freeze(d), "at {ms}");
            let faces = d.rig().policy.faces.iter().flatten();
            let fives = faces.filter(|f| f.track == Some(TrackId(5))).count();
            assert_eq!(fives, 1, "one record of track 5 at {ms}");
        }
        d.go(566, &[a(), new_missed(5, 300, 533)]);
        assert!(may_freeze(d), "freed past its grace");
    });
}

#[test]
fn a_plan_in_which_every_alive_record_counts_may_freeze() {
    each_rig(|d| {
        assert!(may_freeze(d), "never begun");
        let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        let frames = [
            (0, vec![], PolicyOutput::Neutral),
            (33, vec![new(5, 300)], PolicyOutput::Covered),
            (66, vec![new_missed(5, 300, 33)], PolicyOutput::Holding),
            (99, vec![new(5, 300), a()], PolicyOutput::Covered),
            (
                132,
                vec![new(5, 300), a(), seen(6, face_at(500))],
                PolicyOutput::Covered,
            ),
            (800, vec![], lost),
        ];
        for (ms, tracks, expected) in frames {
            assert_eq!(d.go(ms, &tracks), expected, "at {ms}");
            assert!(may_freeze(d), "at {ms}");
        }
        d.rig_mut().covering = Covering::Off;
        d.go(833, &[a()]);
        d.go(866, &[new(8, 300), a()]);
        assert_eq!(d.rig().plan.policy(), PolicyOutput::NotCovering);
        assert!(may_freeze(d), "covering off");
    });
}

// Inheritance from a held confirmed record.

/// A confirmed at x 40; the next frame A is missed and a new id B is
/// detected at x 100, inside A's held region (its box does not overlap A's,
/// so the tracker would start a new track there).
#[test]
fn a_new_id_inside_a_held_confirmed_region_counts_at_once() {
    each_rig(|d| {
        d.go(0, &[a()]);
        let output = d.go(33, &[a_missed(33), new(5, 100)]);
        assert_eq!(
            (output, tracks_of_regions(d)),
            (PolicyOutput::Holding, vec![1, 5])
        );
        assert!(d.rig().covers(face_at(100)));
        assert!(record(d, 5).confirmed);
        d.go(66, &[new(5, 100)]);
        assert!(d.rig().covers(face_at(100)), "A unreported, B detected");
        d.go(99, &[a(), new(5, 100)]);
        assert!(d.rig().covers(face_at(40)) && d.rig().covers(face_at(100)));
        assert!(may_freeze(d));
    });
}

/// B clear of A's held region (x 300, over 2.5 box widths away): A's held
/// region only, on every frame until the tracker confirms B.
#[test]
fn a_new_id_outside_a_held_confirmed_region_does_not_count() {
    each_rig(|d| {
        d.go(0, &[a()]);
        for ms in (33..=264).step_by(33) {
            let output = d.go(ms, &[a_missed(ms), new(5, 300)]);
            assert_eq!(output, PolicyOutput::Holding, "at {ms}");
            assert_eq!(tracks_of_regions(d), [1], "at {ms}");
            assert!(!may_freeze(d), "at {ms}");
        }
        d.go(297, &[a_missed(297), seen(5, face_at(300))]);
        assert_eq!(tracks_of_regions(d), [1, 5], "confirmed");
    });
}

/// A, confirmed, detected throughout; a second confirmed face at x 450,
/// detected, then missed while a new id 7 is detected on its place: 7 takes
/// confirmation from the held face though A is detected in that frame.
#[test]
fn a_new_id_inside_a_held_confirmed_region_counts_beside_another_detected_confirmed_face() {
    each_rig(|d| {
        d.go(0, &[a(), seen(2, face_at(450))]);
        d.go(33, &[a(), seen(2, face_at(450))]);
        let output = d.go(66, &[a(), predicted(2, face_at(450), 33), new(7, 450)]);
        assert_eq!(output, PolicyOutput::Holding);
        assert!(record(d, 7).confirmed);
        assert_eq!(tracks_of_regions(d), [1, 2, 7]);
    });
}

#[test]
fn a_new_id_beside_a_detected_confirmed_face_does_not_inherit() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(33, &[a(), new(5, 100)]);
        assert_eq!(tracks_of_regions(d), [1]);
        assert!(!may_freeze(d));
    });
}

/// E made inside the exemption, unconfirmed; a confirmed C detected
/// elsewhere closes it; E missed, a new id B inside E's held region gets
/// nothing from E. The control without C: B is exempt and covered.
#[test]
fn an_unconfirmed_held_record_gives_no_inheritance() {
    for with_c in [true, false] {
        each_rig(|d| {
            d.go(0, &[new(5, 300)]);
            let c = seen(1, face_at(40));
            let mut tracks = vec![new(5, 300)];
            tracks.extend(with_c.then_some(c));
            d.go(33, &tracks);
            let mut tracks = vec![new_missed(5, 300, 33), new(6, 360)];
            tracks.extend(with_c.then_some(c));
            d.go(66, &tracks);
            assert_eq!(d.rig().covers(face_at(360)), !with_c, "with C: {with_c}");
        });
    }
}

/// B made beside A while A is detected; B's box lies inside A's held region
/// from its first frame; A missed the frame after: B's existing record
/// takes nothing from A's held region.
#[test]
fn an_existing_unconfirmed_record_does_not_inherit_from_a_held_region() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(33, &[a(), new(5, 100)]);
        assert_eq!(d.go(66, &[new(5, 100)]), PolicyOutput::Holding);
        assert_eq!(tracks_of_regions(d), [1]);
        assert!(!record(d, 5).confirmed);
    });
}

/// The record B of the test above lives on, inside A's held region, while A
/// is missed; on the frame A turns remembered B is missed too: that one
/// frame is the face-lost setting's. The next frame B's detection ends A's
/// remembered record and inherits its confirmation (the design's N1).
#[test]
fn a_brief_miss_while_inheriting_gives_one_frame_of_the_face_lost_setting() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(33, &[a(), new(5, 100)]);
        for ms in (66..=533).step_by(33) {
            assert_eq!(d.go(ms, &[new(5, 100)]), PolicyOutput::Holding, "at {ms}");
            assert_eq!(tracks_of_regions(d), [1], "at {ms}");
        }
        let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        assert_eq!(d.go(566, &[new_missed(5, 100, 33)]), lost);
        assert_eq!(d.go(599, &[new(5, 100)]), PolicyOutput::Covered);
        assert!(d.rig().covers(face_at(100)));
    });
}

#[test]
fn model_returns_nothing_right_after_an_inheritance_from_a_held_face_holds_both() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(33, &[a_missed(33), new(5, 100)]);
        assert_eq!(d.go(66, &[]), PolicyOutput::Holding);
        assert!(d.rig().covers(face_at(40)) && d.rig().covers(face_at(100)));
        // Past the grace both are remembered, beside a confirmed face.
        assert_eq!(d.go(600, &[seen(9, face_at(500))]), PolicyOutput::Covered);
        assert!(d.rig().covers(face_at(40)) && d.rig().covers(face_at(100)));
    });
}

/// A detector error on the frame B first appears: neutral; the next frame,
/// A still held, B inherits. A tracker error instead: the records step
/// runs inside the neutral window, so B, under a new id in A's held region,
/// inherits there and is covered after the window.
#[test]
fn an_error_on_the_frame_of_an_inheritance_is_neutral_and_the_next_frame_inherits() {
    each_rig(|d| {
        d.go(0, &[a()]);
        assert_eq!(d.fail(33, DETECT_ERROR), PolicyOutput::Neutral);
        let output = d.go(66, &[a_missed(66), new(5, 100)]);
        assert_eq!(
            (output, tracks_of_regions(d)),
            (PolicyOutput::Holding, vec![1, 5])
        );
    });
    each_rig(|d| {
        d.go(0, &[a()]);
        assert_eq!(d.fail(33, TRACK_ERROR), PolicyOutput::Neutral);
        assert_eq!(d.go(66, &[new(5, 100)]), PolicyOutput::Neutral);
        assert!(record(d, 5).confirmed);
        assert_eq!(d.go(600, &[new(5, 100)]), PolicyOutput::Covered);
        assert!(d.rig().covers(face_at(100)));
    });
}

/// A hand (or a false detection) inside A's held region while A is missed
/// is confirmed at once and, once lost, remembered with no time limit,
/// beside a confirmed face (the design's cost 13).
#[test]
fn a_thing_that_inherits_from_a_held_face_is_remembered_after_it_is_lost() {
    each_rig(|d| {
        d.go(0, &[a(), seen(3, face_at(450))]);
        let inside = [new(2, 60), seen(3, face_at(450))];
        assert_eq!(d.go(100, &inside), PolicyOutput::Holding);
        assert_eq!(d.go(700, &[seen(3, face_at(450))]), PolicyOutput::Covered);
        assert!(has_remembered_region_of(d.rig(), face_at(60)));
        assert!(has_remembered_region_of(d.rig(), face_at(40)));
    });
}

/// A record that took confirmation from a remembered place keeps it in its
/// own bit: its track stays unconfirmed, and a new id inside its held
/// region takes the confirmation from the record.
#[test]
fn a_record_that_inherited_from_a_remembered_place_passes_it_on_while_held() {
    each_rig(|d| {
        d.go(0, &[a()]);
        d.go(600, &[]);
        d.go(633, &[new(3, 40)]);
        assert!(record(d, 3).confirmed && !new(3, 40).confirmed());
        d.go(666, &[new_missed(3, 40, 33), new(4, 100)]);
        assert!(d.rig().covers(face_at(100)));
        assert!(record(d, 4).confirmed);
    });
}

// A property: a face that surely does not count never has a region.

/// One frame's report of an unconfirmed track beside A: its id, its x (far
/// from A, so it never meets A's regions), and whether it is detected or
/// missed for so many ms.
fn beside_a() -> impl Strategy<Value = Vec<(u32, i32, Option<u64>)>> {
    let lost = prop_oneof![Just(None), (0..1200_u64).prop_map(Some)];
    prop::collection::vec((5..9_u32, 200..560_i32, lost), 1..40)
}

proptest! {
    #[test]
    fn a_face_that_surely_does_not_count_never_has_a_region(frames in beside_a()) {
        each_rig(|d| {
            // A, confirmed and detected on every frame, closes the
            // exemption on frame 0 and is never held, so nothing beside it
            // inherits; the unconfirmed tracks, made after that, far from
            // A, never count.
            d.go(0, &[a()]);
            for (k, (id, x, lost)) in frames.iter().enumerate() {
                let ms = 33 * (u64::try_from(k).unwrap() + 1);
                let b = match lost {
                    None => new(*id, *x),
                    Some(lost) => new_missed(*id, *x, *lost),
                };
                assert_eq!(d.go(ms, &[a(), b]), PolicyOutput::Covered, "at {ms}");
                assert_eq!(tracks_of_regions(d), [1], "at {ms}");
                let regions = d.rig().plan.regions().len();
                assert_eq!(regions, 1, "at {ms}");
            }
        });
    }
}
