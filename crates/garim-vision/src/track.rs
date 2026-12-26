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
//! - A track is confirmed once a run of its detections spans 0.3 s with at
//!   least 3 detections and no two processed frames in a row without one;
//!   the flag stays for the track's life and is reported on every
//!   `FaceTrack`. A frame whose detection failed never reaches the tracker,
//!   so it is no miss.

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
/// A run confirms its track once it spans at least this, first to latest
/// detection, by the frames' capture times. Frigate confirms after
/// max(fps/2, 2) frames of its detect rate (0.4 s at 5 fps), Intel
/// SceneScape after 1.0 s; SORT, OC-SORT and DeepSORT's 3 frames are 0.1 s
/// at 30 fps. 0.3 s is Garim's own value (ADR-0004, its amendment on
/// confirmed tracks).
const CONFIRM_SPAN: Duration = Duration::from_millis(300);
/// ...and holds at least this many detections: SORT `min_hits`, OC-SORT
/// `min_hits`, DeepSORT `n_init`, all 3.
const CONFIRM_DETECTIONS: u8 = 3;
/// Processed frames in a row without a detection that end a run: one
/// isolated miss is bridged (as Norfair's leaky counter does), two are not.
const MISSES_ENDING_A_RUN: u8 = 2;
/// MEASURING PATCH V6 (issue #38, never merged): an unmatched detection
/// under this score makes a tentative track, kept with today's whole state
/// and run logic but not reported and without an id, until a detection at
/// or above it matches the track (promotion). Reported tracks are matched
/// first; tentatives get only the detections left over.
const START_SCORE: f32 = 0.45;
/// At most this many tentative tracks; past it the oldest is dropped.
const TENTATIVES: usize = MAX_FACES;
/// Reported plus tentative tracks.
const TRACKS: usize = MAX_FACES + TENTATIVES;

struct Track {
    id: TrackId,
    rect: PixelRect,
    score: f32,
    last_detected: CaptureTime,
    /// How this frame saw the track.
    observation: Observation,
    /// Capture time of the first detection of the current run.
    run_start: CaptureTime,
    /// Detections in the current run, saturating.
    run_detections: u8,
    /// Processed frames since the last detection, saturating.
    misses: u8,
    /// Set once a run met [`CONFIRM_SPAN`] and [`CONFIRM_DETECTIONS`];
    /// never cleared.
    confirmed: bool,
    /// False while the track is tentative (its `id` is then a placeholder,
    /// 0); set once, at promotion, when the track takes its id.
    reported: bool,
}

impl Track {
    /// A track seen at `now` as `detection`, unconfirmed, starting a run.
    fn detected(id: TrackId, detection: &Detection, now: CaptureTime, reported: bool) -> Track {
        Track {
            id,
            rect: detection.rect(),
            score: detection.score(),
            last_detected: now,
            observation: Observation::Detected(detection.landmarks()),
            run_start: now,
            run_detections: 1,
            misses: 0,
            confirmed: false,
            reported,
        }
    }

    /// Takes this frame's `detection`: extends the run, or starts a new one
    /// after [`MISSES_ENDING_A_RUN`] misses, and confirms the track once the
    /// run qualifies. A stamp equal to the run's start adds a detection but
    /// no span.
    fn take(&mut self, detection: &Detection, now: CaptureTime) {
        if self.misses >= MISSES_ENDING_A_RUN {
            self.run_start = now;
            self.run_detections = 1;
        } else {
            self.run_detections = self.run_detections.saturating_add(1);
        }
        self.misses = 0;
        self.rect = detection.rect();
        self.score = detection.score();
        self.last_detected = now;
        self.observation = Observation::Detected(detection.landmarks());
        let spanned = now
            .checked_duration_since(self.run_start)
            .is_some_and(|span| span >= CONFIRM_SPAN);
        if self.run_detections >= CONFIRM_DETECTIONS && spanned {
            self.confirmed = true;
        }
    }

    /// Records one processed frame without a detection of this track.
    fn missed(&mut self) {
        self.misses = self.misses.saturating_add(1);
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
            tracks: Vec::with_capacity(TRACKS),
            out: Vec::with_capacity(MAX_FACES),
        }
    }

    /// MEASURING (issue #38): tentative tracks alive after the last update.
    pub fn tentatives(&self) -> usize {
        self.tracks.iter().filter(|t| !t.reported).count()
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
    /// detect error just lengthens `lost_for`. Each track carries its
    /// confirmation (`FaceTrack::confirmed`), computed only from the frames
    /// passed in here.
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
    fn associate(&self, detections: &[Detection]) -> ([Option<usize>; TRACKS], [bool; MAX_FACES]) {
        let mut matches = [None; TRACKS];
        let mut taken = [false; MAX_FACES];
        // Reported tracks first; tentatives get the detections left over.
        for reported in [true, false] {
            self.link(detections, reported, &mut matches, &mut taken);
        }
        (matches, taken)
    }

    /// One pass of [`FaceTracker::associate`] over the tracks whose
    /// `reported` flag is `reported`.
    fn link(
        &self,
        detections: &[Detection],
        reported: bool,
        matches: &mut [Option<usize>; TRACKS],
        taken: &mut [bool; MAX_FACES],
    ) {
        loop {
            let mut best: Option<(usize, usize, f64)> = None;
            for (t, (track, linked)) in self.tracks.iter().zip(matches.iter()).enumerate() {
                if linked.is_some() || track.reported != reported {
                    continue;
                }
                for (d, (detection, used)) in detections.iter().zip(taken.iter()).enumerate() {
                    let overlap = iou(track.rect, detection.rect());
                    let better = best.is_none_or(|(_, _, b)| overlap > b);
                    if !used && overlap >= MATCH_IOU && better {
                        best = Some((t, d, overlap));
                    }
                }
            }
            let Some((t, d, _)) = best else {
                return;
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
        matches: &[Option<usize>; TRACKS],
        taken: &[bool; MAX_FACES],
    ) -> Result<(), StageError> {
        // Which detections make their track reported: at or above the bar.
        let mut promote = [false; MAX_FACES];
        for (promotes, detection) in promote.iter_mut().zip(detections) {
            *promotes = detection.score() >= START_SCORE;
        }
        let promoted = |d: usize| promote.get(d).copied().unwrap_or(false);
        // Reported tracks after this frame; tentatives never fail a frame.
        let kept = self
            .tracks
            .iter()
            .zip(matches)
            .filter(|(track, link)| match link {
                Some(d) => track.reported || promoted(*d),
                None => track.reported && track.held_at(now).is_some(),
            })
            .count();
        let new_reported = (0..detections.len())
            .filter(|d| !taken.get(*d).copied().unwrap_or(true) && promoted(*d))
            .count();
        // Ids are taken only by reported tracks: new ones and promotions.
        let promotions = self
            .tracks
            .iter()
            .zip(matches)
            .filter(|(track, link)| !track.reported && link.is_some_and(promoted))
            .count();
        let ids_left = u32::try_from(new_reported + promotions)
            .ok()
            .and_then(|n| self.next_id.checked_add(n));
        if kept + new_reported > MAX_FACES || ids_left.is_none() {
            return Err(self.fail());
        }
        let mut links = matches
            .iter()
            .map(|link| link.and_then(|d| detections.get(d).map(|det| (d, det))));
        self.tracks
            .retain_mut(|track| match links.next().flatten() {
                Some((d, detection)) => {
                    track.take(detection, now);
                    if !track.reported && promoted(d) {
                        track.reported = true;
                        track.id = TrackId(self.next_id);
                        // Cannot overflow: checked against the ids above.
                        self.next_id += 1;
                    }
                    true
                }
                None => track.held_at(now).is_some_and(|lost_for| {
                    track.missed();
                    track.observation = Observation::Predicted { lost_for };
                    true
                }),
            });
        for (d, (detection, _)) in detections
            .iter()
            .zip(taken)
            .enumerate()
            .filter(|(_, (_, used))| !**used)
        {
            let reported = promoted(d);
            let id = if reported {
                // Cannot overflow: checked against the ids above.
                self.next_id += 1;
                TrackId(self.next_id - 1)
            } else {
                // At the bound the tentative made earliest goes first, so
                // the vector stays within its TRACKS capacity.
                if self.tracks.iter().filter(|t| !t.reported).count() >= TENTATIVES
                    && let Some(oldest) = self.tracks.iter().position(|t| !t.reported)
                {
                    self.tracks.remove(oldest);
                }
                TrackId(0)
            };
            self.tracks
                .push(Track::detected(id, detection, now, reported));
        }
        Ok(())
    }

    /// Fills the output from the tracks.
    fn emit(&mut self) -> Result<(), StageError> {
        let (tracks, out) = (&self.tracks, &mut self.out);
        let complete = tracks.iter().filter(|t| t.reported).all(|track| {
            FaceTrack::new(track.id, track.rect, track.score, track.observation)
                .map(|face| out.push(face.with_confirmed(track.confirmed)))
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

    /// A frame in which the one face at a fixed place is detected.
    const D: bool = true;
    /// A processed frame in which it is missed.
    const M: bool = false;

    /// Feeds `frames` (capture ms, detected) for one face at a fixed place
    /// and returns the confirmation reported for its track on each frame.
    fn flags(tracker: &mut FaceTracker, frames: &[(u64, bool)]) -> Vec<bool> {
        let detection = [face(10, 10)];
        frames
            .iter()
            .map(|&(millis, detected)| {
                let faces: &[Detection] = if detected { &detection } else { &[] };
                let tracks = tracker.update(at(millis), faces).unwrap();
                assert_eq!(tracks.len(), 1, "at {millis}");
                tracks[0].confirmed()
            })
            .collect()
    }

    #[test]
    fn a_run_of_three_detections_over_0_3_s_confirms() {
        let mut tracker = FaceTracker::new();
        let got = flags(&mut tracker, &[(0, D), (100, D), (200, D), (300, D)]);
        assert_eq!(got, [false, false, false, true]);
    }

    #[test]
    fn two_detections_never_confirm_at_any_rate() {
        for fps in [3_u64, 5, 6, 10, 30] {
            let period = 1000 / fps;
            for gap in [1, 2] {
                // Two detections `gap` frames apart, then misses until the
                // tracker drops the track.
                let mut tracker = FaceTracker::new();
                let mut frame = 0;
                loop {
                    let detected = frame == 0 || frame == gap;
                    let faces = if detected { vec![face(10, 10)] } else { vec![] };
                    let tracks = tracker.update(at(frame * period), &faces).unwrap();
                    if tracks.is_empty() {
                        break;
                    }
                    assert!(
                        !tracks[0].confirmed(),
                        "{fps} fps, gap {gap}, frame {frame}"
                    );
                    frame += 1;
                }
            }
        }
    }

    #[test]
    fn three_detections_inside_0_3_s_do_not_confirm_yet() {
        let mut tracker = FaceTracker::new();
        let frames: Vec<_> = (0..=10).map(|i| (33 * i, D)).collect();
        let got = flags(&mut tracker, &frames);
        // 0, 33, ..., 297 unconfirmed; 330 confirmed.
        assert_eq!(got[..10], [false; 10]);
        assert!(got[10]);
        // Exactly 300 ms is enough.
        let mut tracker = FaceTracker::new();
        let got = flags(&mut tracker, &[(0, D), (100, D), (200, D), (300, D)]);
        assert_eq!(got, [false, false, false, true]);
    }

    #[test]
    fn one_missed_frame_does_not_end_the_run() {
        let mut tracker = FaceTracker::new();
        let got = flags(&mut tracker, &[(0, D), (100, D), (200, M), (300, D)]);
        assert_eq!(got, [false, false, false, true]);
    }

    /// 0, 100, two misses, a detection at 400 that starts a new run.
    const TWO_MISSES_THEN_A_DETECTION: [(u64, bool); 5] =
        [(0, D), (100, D), (200, M), (300, M), (400, D)];

    #[test]
    fn two_missed_frames_in_a_row_end_the_run() {
        // A run that did not restart would have 3 detections over 400 ms.
        let mut tracker = FaceTracker::new();
        let got = flags(&mut tracker, &TWO_MISSES_THEN_A_DETECTION);
        assert_eq!(got, [false; 5]);
    }

    #[test]
    fn a_restarted_run_counts_its_detections_afresh() {
        let mut tracker = FaceTracker::new();
        flags(&mut tracker, &TWO_MISSES_THEN_A_DETECTION);
        let got = flags(&mut tracker, &[(500, D), (600, D), (700, D)]);
        assert_eq!(got, [false, false, true]);
    }

    /// At 3 fps: a run of two ended by two misses, then detections with
    /// single misses between them, the last at 2000 ms.
    const RESTARTED_AT_3_FPS: [(u64, bool); 7] = [
        (0, D),
        (333, D),
        (667, M),
        (1000, M),
        (1333, D),
        (1667, M),
        (2000, D),
    ];

    #[test]
    fn a_restarted_run_needs_three_detections_of_its_own_at_3_fps() {
        let mut tracker = FaceTracker::new();
        let got = flags(&mut tracker, &RESTARTED_AT_3_FPS);
        assert_eq!(got, [false; 7]);
    }

    #[test]
    fn a_restarted_run_needs_three_detections_of_its_own_at_3_fps_and_confirms_with_them() {
        let mut tracker = FaceTracker::new();
        flags(&mut tracker, &RESTARTED_AT_3_FPS);
        let got = flags(&mut tracker, &[(2333, M), (2667, D)]);
        assert_eq!(got, [false, true]);
    }

    #[test]
    fn three_detections_with_single_misses_confirm_at_3_fps() {
        let mut tracker = FaceTracker::new();
        let got = flags(
            &mut tracker,
            &[(0, D), (333, M), (667, D), (1000, M), (1333, D)],
        );
        assert_eq!(got, [false, false, false, false, true]);
    }

    #[test]
    fn confirmation_latches() {
        let mut tracker = FaceTracker::new();
        flags(&mut tracker, &[(0, D), (100, D), (200, D), (300, D)]);
        let got = flags(&mut tracker, &[(400, M), (500, M), (600, M), (700, D)]);
        assert_eq!(got, [true; 4]);
    }

    #[test]
    fn detect_errors_between_detections_do_not_count_as_misses() {
        // No update at 66 and 100 (detect errors). A tracker that inferred
        // misses from the time gap would restart the run at 133 and not be
        // confirmed at 333.
        let mut tracker = FaceTracker::new();
        let frames = [0, 33, 133, 166, 200, 233, 266, 300, 333].map(|millis| (millis, D));
        let got = flags(&mut tracker, &frames);
        assert_eq!(got.last(), Some(&true));
    }

    #[test]
    fn with_jittered_stamps_confirmation_comes_at_the_fourth_or_fifth_detection() {
        // A small linear congruential generator (Numerical Recipes'
        // constants), so the test needs no dependency and is the same on
        // every run.
        let mut seen = HashSet::new();
        for seed in 0..20_u32 {
            let mut state = seed;
            let mut jitter = || {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                // Up to ±20 ms, 20% of the 100 ms interval at 10 fps.
                i64::from(state >> 16) % 41 - 20
            };
            let frames: Vec<_> = (0..8_i64)
                .map(|i| ((100 + 100 * i + jitter()) as u64, D))
                .collect();
            let mut tracker = FaceTracker::new();
            let got = flags(&mut tracker, &frames);
            let first = got.iter().position(|c| *c).map(|i| i + 1);
            assert!(
                matches!(first, Some(4 | 5)),
                "seed {seed}: {frames:?} -> {first:?}"
            );
            seen.insert(first);
        }
        // Both outcomes occur, so neither bound is vacuous.
        assert_eq!(seen.len(), 2, "{seen:?}");
    }

    #[test]
    fn tracks_after_an_error_or_a_new_generation_start_unconfirmed() {
        let confirming = [(0, D), (100, D), (200, D), (300, D)];
        let too_many: Vec<_> = (0..=MAX_FACES).map(|i| face(200 * i as i32, 0)).collect();
        let mut tracker = FaceTracker::new();
        assert_eq!(flags(&mut tracker, &confirming).last(), Some(&true));
        assert!(tracker.update(at(400), &too_many).is_err());
        let tracks = tracker.update(at(433), &[face(10, 10)]).unwrap();
        assert!(tracks.iter().all(|t| !t.confirmed()), "{tracks:?}");

        let mut tracker = FaceTracker::new();
        assert_eq!(flags(&mut tracker, &confirming).last(), Some(&true));
        let tracks = tracker
            .update(stamp_in(2, 400), &[face(10, 10), face(500, 10)])
            .unwrap();
        assert_eq!(tracks.len(), 2);
        assert!(tracks.iter().all(|t| !t.confirmed()), "{tracks:?}");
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
