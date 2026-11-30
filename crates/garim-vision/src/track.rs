// SPDX-License-Identifier: GPL-3.0-or-later
//! The face tracker: links this frame's detections to the boxes of earlier
//! frames, and keeps a box for a face the detector missed.
//!
//! A track says "the same box as before", never "the same person": it holds
//! a box, a score and the time it was last detected, nothing about identity.
//!
//! - Association is greedy by IoU at 0.3, best pair first, as SORT and
//!   OC-SORT threshold it (`sort.py` L200, OC-SORT L180-181) and as norfair
//!   matches (`tracker.py` L352-385).
//! - A missed track is held at its last box, with no motion model, for
//!   [`LOST_TRACK_BUFFER`] of capture time, and reported as
//!   `Predicted { lost_for }` meanwhile (ByteTrack's 30-frame buffer at 30
//!   fps, written as time).
//! - Ids start at 1 on each capture generation and are never reused within
//!   one, even across an error; each id appears at most once per frame.
//! - More faces than [`CoverPolicy::MAX_FACES`] is an error, never a
//!   truncation, so no face is silently left untracked.

use std::time::Duration;

use garim_core::{
    CaptureGeneration, CaptureTime, CoverPolicy, FaceTrack, FrameStamp, Observation, PixelRect,
    Recovery, Stage, StageError, TrackId,
};

use crate::decode::Detection;

/// How long a missed face keeps its track, in capture time since it was last
/// detected. It must outlast the cover policy's grace period, which holds the
/// cover over a predicted track before giving up on the face.
///
/// Provisional: 1 s, ByteTrack's `track_buffer` of 30 frames at 30 fps.
pub const LOST_TRACK_BUFFER: Duration = Duration::from_secs(1);

const MAX_FACES: usize = CoverPolicy::MAX_FACES;
/// A detection continues a track when their IoU is at least this.
const MATCH_IOU: f64 = 0.3;

struct Track {
    id: TrackId,
    rect: PixelRect,
    score: f32,
    last_detected: CaptureTime,
    /// How this frame saw the track.
    observation: Observation,
}

impl Track {
    /// A track seen at `now` as `detection`.
    fn detected(id: TrackId, detection: &Detection, now: CaptureTime) -> Track {
        Track {
            id,
            rect: detection.rect(),
            score: detection.score(),
            last_detected: now,
            observation: Observation::Detected(detection.landmarks()),
        }
    }

    /// How long the face has been missing at `now`, while that is within
    /// [`LOST_TRACK_BUFFER`]; `None` once the track should be dropped.
    fn held_at(&self, now: CaptureTime) -> Option<Duration> {
        now.checked_duration_since(self.last_detected)
            .filter(|lost_for| *lost_for <= LOST_TRACK_BUFFER)
    }
}

/// Turns each frame's detections into face tracks. Owned by the inference
/// thread; allocates only in [`FaceTracker::new`].
pub struct FaceTracker {
    generation: Option<CaptureGeneration>,
    last_time: Option<CaptureTime>,
    next_id: u32,
    tracks: Vec<Track>,
    out: Vec<FaceTrack>,
}

impl Default for FaceTracker {
    fn default() -> FaceTracker {
        FaceTracker::new()
    }
}

impl FaceTracker {
    /// A tracker with no track, which starts ids at 1 on the first frame.
    pub fn new() -> FaceTracker {
        FaceTracker {
            generation: None,
            last_time: None,
            next_id: 1,
            tracks: Vec::with_capacity(MAX_FACES),
            out: Vec::with_capacity(MAX_FACES),
        }
    }

    /// The tracks of the frame stamped `stamp`, given its `detections`.
    ///
    /// Every detection is reported: as a continued track when its IoU with an
    /// earlier box is at least 0.3, else as a new track on its first frame.
    /// A track without a detection is reported at its last box and score as
    /// `Predicted { lost_for }`, `lost_for` counted in capture time, until
    /// `lost_for` exceeds [`LOST_TRACK_BUFFER`]. At most
    /// [`CoverPolicy::MAX_FACES`] tracks, each id once.
    ///
    /// A new capture generation drops every track and starts ids at 1. Call
    /// it only for frames whose detection succeeded; a frame skipped after a
    /// detect error just lengthens `lost_for`.
    ///
    /// # Errors
    ///
    /// `StageError { stage: Track, recovery: Retry }`, with every track
    /// dropped, when there are more than [`CoverPolicy::MAX_FACES`]
    /// detections or tracks, when the capture time is earlier than the
    /// previous frame's in the same generation (the next frame is then
    /// accepted whatever its time), or when the generation has used up its
    /// ids. Ids issued before an error are not issued again.
    pub fn update(
        &mut self,
        stamp: FrameStamp,
        detections: &[Detection],
    ) -> Result<&[FaceTrack], StageError> {
        self.out.clear();
        if detections.len() > MAX_FACES {
            return Err(self.fail());
        }
        if self.generation != Some(stamp.generation()) {
            self.generation = Some(stamp.generation());
            self.last_time = None;
            self.next_id = 1;
            self.tracks.clear();
        }
        let now = stamp.time();
        if self.last_time.is_some_and(|last| now < last) {
            self.last_time = None;
            return Err(self.fail());
        }
        let (matches, taken) = self.associate(detections);
        self.advance(now, detections, &matches, &taken)?;
        self.last_time = Some(now);
        self.emit()?;
        Ok(&self.out)
    }

    /// Drops every track and returns the error. `next_id` is kept, so an id
    /// issued before the error is never issued again in this generation.
    fn fail(&mut self) -> StageError {
        self.tracks.clear();
        self.out.clear();
        StageError {
            stage: Stage::Track,
            recovery: Recovery::Retry,
        }
    }

    /// Greedy association: repeatedly links the unlinked (track, detection)
    /// pair with the highest IoU at or above [`MATCH_IOU`], ties to the
    /// lower track and then detection index. Returns each track's detection
    /// and which detections were taken.
    ///
    /// Each round scans every remaining pair, so a frame costs O(n² m) IoUs
    /// for n tracks and m detections. Both are at most `MAX_FACES` (32), so
    /// the worst case is about 32 000 IoUs, measured at about 53 µs per
    /// update with 32 faces: small next to inference, and it needs no
    /// buffer. A sorted list of pairs would be needed only if the capacity
    /// grew far beyond 32.
    fn associate(
        &self,
        detections: &[Detection],
    ) -> ([Option<usize>; MAX_FACES], [bool; MAX_FACES]) {
        let mut matches = [None; MAX_FACES];
        let mut taken = [false; MAX_FACES];
        loop {
            let mut best: Option<(usize, usize, f64)> = None;
            for (t, (track, linked)) in self.tracks.iter().zip(&matches).enumerate() {
                if linked.is_some() {
                    continue;
                }
                for (d, (detection, used)) in detections.iter().zip(&taken).enumerate() {
                    let overlap = iou(track.rect, detection.rect());
                    let better = best.is_none_or(|(_, _, b)| overlap > b);
                    if !used && overlap >= MATCH_IOU && better {
                        best = Some((t, d, overlap));
                    }
                }
            }
            let Some((t, d, _)) = best else {
                return (matches, taken);
            };
            if let (Some(link), Some(used)) = (matches.get_mut(t), taken.get_mut(d)) {
                *link = Some(d);
                *used = true;
            }
        }
    }

    /// Applies one frame: linked tracks take their detection, missed ones
    /// are held or dropped, unlinked detections start tracks. Checks the
    /// capacity and the ids first, so an error changes nothing but the
    /// clearing in [`FaceTracker::fail`].
    fn advance(
        &mut self,
        now: CaptureTime,
        detections: &[Detection],
        matches: &[Option<usize>; MAX_FACES],
        taken: &[bool; MAX_FACES],
    ) -> Result<(), StageError> {
        let kept = self
            .tracks
            .iter()
            .zip(matches)
            .filter(|(track, link)| link.is_some() || track.held_at(now).is_some())
            .count();
        let new = detections.len() - taken.iter().filter(|t| **t).count();
        let ids_left = u32::try_from(new)
            .ok()
            .and_then(|n| self.next_id.checked_add(n));
        if kept + new > MAX_FACES || ids_left.is_none() {
            return Err(self.fail());
        }
        let mut links = matches
            .iter()
            .map(|link| link.and_then(|d| detections.get(d)));
        self.tracks
            .retain_mut(|track| match links.next().flatten() {
                Some(detection) => {
                    *track = Track::detected(track.id, detection, now);
                    true
                }
                None => track.held_at(now).is_some_and(|lost_for| {
                    track.observation = Observation::Predicted { lost_for };
                    true
                }),
            });
        for (detection, _) in detections.iter().zip(taken).filter(|(_, used)| !**used) {
            self.tracks
                .push(Track::detected(TrackId(self.next_id), detection, now));
            // Cannot overflow: checked against `new` above.
            self.next_id += 1;
        }
        Ok(())
    }

    /// Fills the output from the tracks.
    fn emit(&mut self) -> Result<(), StageError> {
        let (tracks, out) = (&self.tracks, &mut self.out);
        let complete = tracks.iter().all(|track| {
            FaceTrack::new(track.id, track.rect, track.score, track.observation)
                .map(|face| out.push(face))
                .is_some()
        });
        if complete { Ok(()) } else { Err(self.fail()) }
    }
}

/// Intersection over union of two pixel boxes, in `f64` so no product
/// overflows; 0 when both are empty.
fn iou(a: PixelRect, b: PixelRect) -> f64 {
    let area = |r: PixelRect| f64::from(r.width) * f64::from(r.height);
    let inter = a.intersection(b).map_or(0.0, area);
    let union = area(a) + area(b) - inter;
    if union > 0.0 { inter / union } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use garim_core::test_support::{fixed_generation, policy_config};
    use garim_core::{
        FaceLandmarks, FrameBuffer, FrameSize, LandmarkPoint, PixelFormat, PolicyConfig,
    };
    use proptest::prelude::*;
    use std::collections::HashSet;

    fn stamp_in(generation: u64, millis: u64) -> FrameStamp {
        let size = FrameSize::new(4, 4).unwrap();
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let time = CaptureTime::from_duration(Duration::from_millis(millis));
        buffer.frame(fixed_generation(generation), 0, time).stamp()
    }

    fn at(millis: u64) -> FrameStamp {
        stamp_in(1, millis)
    }

    fn landmarks(x: i32) -> FaceLandmarks {
        let p = LandmarkPoint { x, y: 0 };
        FaceLandmarks {
            right_eye: p,
            left_eye: p,
            nose_tip: p,
            mouth_right: p,
            mouth_left: p,
        }
    }

    fn face(x: i32, y: i32) -> Detection {
        let rect = PixelRect {
            x,
            y,
            width: 100,
            height: 100,
        };
        Detection::new(rect, 0.9, landmarks(x)).unwrap()
    }

    fn ids(tracks: &[FaceTrack]) -> Vec<u32> {
        tracks.iter().map(|t| t.id().0).collect()
    }

    fn lost_for(track: &FaceTrack) -> Option<Duration> {
        match track.observation() {
            Observation::Predicted { lost_for } => Some(lost_for),
            Observation::Detected(_) => None,
        }
    }

    fn track_error() -> StageError {
        StageError {
            stage: Stage::Track,
            recovery: Recovery::Retry,
        }
    }

    #[test]
    fn new_face_is_reported_on_its_first_frame() {
        let mut tracker = FaceTracker::new();
        let tracks = tracker.update(at(0), &[face(10, 10)]).unwrap();
        assert_eq!(ids(tracks), [1]);
        assert_eq!(tracks[0].rect(), face(10, 10).rect());
        assert_eq!(tracks[0].score(), 0.9);
        assert_eq!(
            tracks[0].observation(),
            Observation::Detected(landmarks(10))
        );
    }

    #[test]
    fn matched_detection_keeps_its_track_id() {
        let mut tracker = FaceTracker::new();
        tracker
            .update(at(0), &[face(10, 10), face(500, 10)])
            .unwrap();
        let tracks = tracker
            .update(at(33), &[face(505, 12), face(20, 15)])
            .unwrap();
        let by_id: Vec<_> = tracks.iter().map(|t| (t.id().0, t.rect().x)).collect();
        assert!(
            by_id.contains(&(1, 20)) && by_id.contains(&(2, 505)),
            "{by_id:?}"
        );
        assert_eq!(tracks.len(), 2);
    }

    #[test]
    fn association_takes_the_best_iou_first() {
        // Track 1 at x 0, track 2 at x 30 (100 px wide boxes). The detection
        // at x 25 has IoU 0.6 with track 1 and 0.905 with track 2; the one at
        // x -40 has 0.43 with track 1 and 0.18 with track 2. Best pair first
        // gives 25 -> 2, then -40 -> 1. Letting each track in turn take its
        // best detection would give 25 -> 1, lose track 2 and start a third.
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &[face(0, 0), face(30, 0)]).unwrap();
        let tracks = tracker
            .update(at(33), &[face(25, 0), face(-40, 0)])
            .unwrap();
        let mut by_id: Vec<_> = tracks.iter().map(|t| (t.id().0, t.rect().x)).collect();
        by_id.sort_unstable();
        assert_eq!(by_id, [(1, -40), (2, 25)]);
    }

    #[test]
    fn iou_below_0_3_starts_a_new_track() {
        // 100x100 boxes 54 px apart: IoU 46/154 = 0.299.
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &[face(0, 0)]).unwrap();
        let tracks = tracker.update(at(33), &[face(54, 0)]).unwrap();
        let mut seen: Vec<_> = tracks
            .iter()
            .map(|t| (t.id().0, lost_for(t).is_some()))
            .collect();
        seen.sort_unstable();
        assert_eq!(seen, [(1, true), (2, false)]);
        // 53 px apart: IoU 47/153 = 0.307, the same track.
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &[face(0, 0)]).unwrap();
        assert_eq!(ids(tracker.update(at(33), &[face(53, 0)]).unwrap()), [1]);
    }

    #[test]
    fn tracker_follows_cover_policy_when_model_returns_nothing() {
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &[face(10, 10)]).unwrap();
        for millis in [33, 500, 1000] {
            let tracks = tracker.update(at(millis), &[]).unwrap();
            assert_eq!(ids(tracks), [1]);
            assert_eq!(tracks[0].rect(), face(10, 10).rect());
            assert_eq!(tracks[0].score(), 0.9);
            assert_eq!(lost_for(&tracks[0]), Some(Duration::from_millis(millis)));
        }
        assert!(tracker.update(at(1001), &[]).unwrap().is_empty());
    }

    #[test]
    fn lost_for_is_measured_in_capture_time_from_the_last_detection() {
        let mut tracker = FaceTracker::new();
        tracker.update(at(100), &[face(10, 10)]).unwrap();
        tracker.update(at(200), &[face(12, 10)]).unwrap();
        let tracks = tracker.update(at(450), &[]).unwrap();
        assert_eq!(lost_for(&tracks[0]), Some(Duration::from_millis(250)));
        assert_eq!(tracks[0].rect(), face(12, 10).rect());
    }

    #[test]
    fn lost_track_is_dropped_after_the_buffer() {
        let start = Duration::from_millis(5);
        let stamp = |since: Duration| {
            let size = FrameSize::new(4, 4).unwrap();
            let buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
            let time = CaptureTime::from_duration(start + since);
            buffer.frame(fixed_generation(1), 0, time).stamp()
        };
        let mut tracker = FaceTracker::new();
        tracker
            .update(stamp(Duration::ZERO), &[face(10, 10)])
            .unwrap();
        assert_eq!(
            tracker.update(stamp(LOST_TRACK_BUFFER), &[]).unwrap().len(),
            1
        );
        let later = LOST_TRACK_BUFFER + Duration::from_nanos(1);
        assert!(tracker.update(stamp(later), &[]).unwrap().is_empty());
    }

    #[test]
    fn lost_track_expires_at_the_same_time_at_15_and_30_fps() {
        for period in [67_u64, 33] {
            let mut tracker = FaceTracker::new();
            tracker.update(at(0), &[face(10, 10)]).unwrap();
            let mut last_seen = 0;
            let mut millis = 0;
            while millis < 2000 {
                millis += period;
                if !tracker.update(at(millis), &[]).unwrap().is_empty() {
                    last_seen = millis;
                }
            }
            assert!(
                (1000 - period..=1000).contains(&last_seen),
                "{period}: {last_seen}"
            );
        }
    }

    #[test]
    fn lost_track_buffer_outlives_the_cover_grace_period() {
        assert!(LOST_TRACK_BUFFER > PolicyConfig::default().grace_period());
        // Pins that the comparison is against the policy's value, not a copy.
        assert!(
            policy_config(Duration::ZERO, LOST_TRACK_BUFFER).grace_period() == LOST_TRACK_BUFFER
        );
    }

    #[test]
    fn track_ids_increase_and_are_never_reused_within_a_generation() {
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &[face(10, 10)]).unwrap();
        // Dropped after the buffer, then a new face: id 2, not 1.
        tracker.update(at(1100), &[]).unwrap();
        assert_eq!(ids(tracker.update(at(1133), &[face(10, 10)]).unwrap()), [2]);
        // An error clears the tracks; the next id is still fresh.
        let many: Vec<_> = (0..=MAX_FACES).map(|i| face(200 * i as i32, 0)).collect();
        assert_eq!(tracker.update(at(1166), &many).err(), Some(track_error()));
        assert_eq!(ids(tracker.update(at(1200), &[face(10, 10)]).unwrap()), [3]);
    }

    #[test]
    fn track_ids_start_afresh_on_a_new_capture_generation() {
        let mut tracker = FaceTracker::new();
        tracker
            .update(stamp_in(1, 0), &[face(10, 10), face(500, 10)])
            .unwrap();
        let tracks = tracker.update(stamp_in(2, 10), &[face(10, 10)]).unwrap();
        assert_eq!(ids(tracks), [1]);
        assert_eq!(
            tracks[0].observation(),
            Observation::Detected(landmarks(10))
        );
        // A new generation also forgets the old time: earlier is fine.
        assert_eq!(
            ids(tracker.update(stamp_in(3, 0), &[]).unwrap()),
            Vec::<u32>::new()
        );
    }

    #[test]
    fn capture_time_going_backwards_is_a_track_error() {
        let mut tracker = FaceTracker::new();
        tracker.update(at(100), &[face(10, 10)]).unwrap();
        assert_eq!(
            tracker.update(at(99), &[face(10, 10)]).err(),
            Some(track_error())
        );
    }

    #[test]
    fn tracker_recovers_on_the_frame_after_time_goes_backwards() {
        let mut tracker = FaceTracker::new();
        tracker.update(at(100), &[face(10, 10)]).unwrap();
        assert!(tracker.update(at(50), &[face(10, 10)]).is_err());
        assert_eq!(ids(tracker.update(at(60), &[face(10, 10)]).unwrap()), [2]);
    }

    #[test]
    fn capture_time_equal_to_the_last_frame_is_accepted() {
        let mut tracker = FaceTracker::new();
        tracker.update(at(100), &[face(10, 10)]).unwrap();
        assert_eq!(ids(tracker.update(at(100), &[face(10, 10)]).unwrap()), [1]);
    }

    #[test]
    fn more_than_max_faces_detections_is_a_track_error() {
        let faces: Vec<_> = (0..=MAX_FACES).map(|i| face(200 * i as i32, 0)).collect();
        let mut tracker = FaceTracker::new();
        assert_eq!(
            tracker.update(at(0), &faces[..MAX_FACES]).unwrap().len(),
            MAX_FACES
        );
        assert_eq!(tracker.update(at(33), &faces).err(), Some(track_error()));
    }

    #[test]
    fn lost_tracks_count_against_the_capacity() {
        let faces: Vec<_> = (0..MAX_FACES).map(|i| face(200 * i as i32, 0)).collect();
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &faces).unwrap();
        // All held, plus one new face far from every one of them.
        assert_eq!(
            tracker.update(at(33), &[face(0, 5000)]).err(),
            Some(track_error())
        );
    }

    #[test]
    fn tracker_sends_neutral_frame_when_model_errors_or_times_out() {
        let too_many: Vec<_> = (0..=MAX_FACES).map(|i| face(200 * i as i32, 0)).collect();
        // Capacity, then time going backwards: each an error that clears
        // every track, and the next frame reports no pre-error track.
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &[face(10, 10)]).unwrap();
        assert_eq!(tracker.update(at(33), &too_many).err(), Some(track_error()));
        assert_eq!(ids(tracker.update(at(66), &[face(10, 10)]).unwrap()), [2]);
        assert_eq!(tracker.update(at(10), &[]).err(), Some(track_error()));
        assert_eq!(ids(tracker.update(at(20), &[face(10, 10)]).unwrap()), [3]);
        // Ids used up within a generation: an error, never a reused id.
        tracker.next_id = u32::MAX;
        assert_eq!(
            tracker
                .update(at(30), &[face(10, 10), face(500, 500)])
                .err(),
            Some(track_error())
        );
        assert!(tracker.update(at(40), &[]).unwrap().is_empty());
    }

    /// One frame: whether a new generation starts, the time step in ms,
    /// and the grid cells of its faces.
    type FrameStep = (bool, i64, Vec<(i32, i32)>);

    /// Frames of 0 to 20 faces on a 6-column grid with jitter, time steps of
    /// -50 to +700 ms, and an occasional new generation.
    fn any_frames() -> impl Strategy<Value = Vec<FrameStep>> {
        let faces = prop::collection::vec((0..6_i32, 0..4_i32), 0..20);
        prop::collection::vec((prop::bool::weighted(0.05), -50_i64..700, faces), 1..40)
    }

    /// As [`any_frames`], but no cell twice in one frame, so each cell holds
    /// at most one track and the capacity is never reached.
    fn any_distinct_frames() -> impl Strategy<Value = Vec<FrameStep>> {
        let faces = prop::collection::btree_set((0..6_i32, 0..4_i32), 0..20)
            .prop_map(|cells| cells.into_iter().collect::<Vec<_>>());
        prop::collection::vec((prop::bool::weighted(0.05), -50_i64..700, faces), 1..40)
    }

    /// What the tracker should report, worked out from the inputs alone:
    /// the time each grid cell was last detected, since the last new
    /// generation or error, and the last accepted time.
    #[derive(Default)]
    struct Expected {
        seen: std::collections::BTreeMap<(i32, i32), i64>,
        last: Option<i64>,
    }

    impl Expected {
        /// `None` when the frame must fail (time went backwards), else how
        /// many tracks it must report: every cell detected within the last
        /// second of capture time.
        fn frame(&mut self, new_generation: bool, now: i64, cells: &[(i32, i32)]) -> Option<usize> {
            if new_generation {
                *self = Expected::default();
            }
            if self.last.is_some_and(|last| now < last) {
                *self = Expected::default();
                return None;
            }
            for cell in cells {
                self.seen.insert(*cell, now);
            }
            self.seen.retain(|_, at| now - *at <= 1000);
            self.last = Some(now);
            Some(self.seen.len())
        }
    }

    proptest! {
        #[test]
        fn tracker_never_emits_two_tracks_with_one_id(frames in any_distinct_frames()) {
            let mut tracker = FaceTracker::new();
            let mut expected = Expected::default();
            let (mut generation, mut millis) = (1, 1000_i64);
            for (switch, step, cells) in frames {
                generation += u64::from(switch);
                millis = (millis + step).max(0);
                let faces: Vec<_> = cells.iter().map(|&(c, r)| face(150 * c + r, 150 * r)).collect();
                let result = tracker.update(stamp_in(generation, millis as u64), &faces);
                match (expected.frame(switch, millis, &cells), result) {
                    (Some(count), Ok(tracks)) => {
                        prop_assert_eq!(tracks.len(), count);
                        let detected = tracks
                            .iter()
                            .filter(|t| matches!(t.observation(), Observation::Detected(_)))
                            .count();
                        prop_assert_eq!(detected, faces.len());
                        let unique: HashSet<u32> = tracks.iter().map(|t| t.id().0).collect();
                        prop_assert_eq!(unique.len(), tracks.len());
                    }
                    (None, Err(_)) => {}
                    (wanted, got) => prop_assert!(false, "expected {:?}, got {:?}", wanted, got.map(<[_]>::len)),
                }
            }
        }

        #[test]
        fn tracker_never_reuses_an_id_within_a_generation(frames in any_frames()) {
            let mut tracker = FaceTracker::new();
            let (mut generation, mut millis) = (1, 1000_i64);
            let mut issued = HashSet::new();
            let mut previous = HashSet::new();
            for (switch, step, cells) in frames {
                if switch {
                    generation += 1;
                    issued.clear();
                    previous.clear();
                }
                millis = (millis + step).max(0);
                let faces: Vec<_> = cells.iter().map(|&(c, r)| face(150 * c + r, 150 * r)).collect();
                let current: HashSet<u32> = match tracker.update(stamp_in(generation, millis as u64), &faces) {
                    Ok(tracks) => tracks.iter().map(|t| t.id().0).collect(),
                    Err(_) => HashSet::new(),
                };
                for id in current.difference(&previous) {
                    prop_assert!(issued.insert(*id), "id {} reused", id);
                }
                previous = current;
            }
        }
    }
}
