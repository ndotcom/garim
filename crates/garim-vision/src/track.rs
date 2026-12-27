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
//! - Every admitted detection is tracked. One that scores under the start
//!   bar (0.45) makes a tentative track, which is matched, held and counted
//!   towards confirmation as any track is but is not reported; a track is
//!   reported once a detection of it reaches the bar, with its run and its
//!   confirmation as they stand (#38). Tentative tracks are at most
//!   [`CoverPolicy::MAX_FACES`] more, and take no id and none of the
//!   reported tracks' capacity.
//! - Ids start at 1 on each capture generation, are given when a track is
//!   first reported, and are never reused within one, even across an error;
//!   each id appears at most once per frame.
//! - More detections, or more reported tracks, than
//!   [`CoverPolicy::MAX_FACES`] is an error, never a truncation, so no face
//!   is silently left untracked.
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
/// The score a detection needs to make a reported track, or to report a
/// tentative one it continues; any admitted detection continues a track.
/// Measured over 51 clips (#38): detections of things that are not faces
/// mostly scored 0.30 to 0.44, ordinary real faces 0.89 to 0.96, and a hard
/// face's first frames as low as 0.32, which a tentative track keeps
/// counting; a hand scored up to 0.79, and in the first measurement 35 of
/// 86 covers of things that were not faces remained at 0.45: the bar
/// removes most low-scoring non-faces, not all. 0.45 is the maintainer's
/// decision of 2026-12-27 from that measurement.
const START_SCORE: f32 = 0.45;
/// Tentative tracks held at most at once; one more drops the one seen
/// longest ago.
const TENTATIVES: usize = MAX_FACES;
/// Tracks held at most at once, reported and tentative.
const TRACKS: usize = MAX_FACES + TENTATIVES;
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

struct Track {
    /// `None` while the track is tentative: no detection of it has reached
    /// [`START_SCORE`]. Given once, when it is first reported.
    id: Option<TrackId>,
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
}

impl Track {
    /// A track seen at `now` as `detection`, unconfirmed, starting a run.
    fn detected(id: Option<TrackId>, detection: &Detection, now: CaptureTime) -> Track {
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
    /// Reported and tentative tracks, in the order made: at most
    /// [`TRACKS`], so the capacity reserved in `new` is never exceeded.
    tracks: Vec<Track>,
    out: Vec<FaceTrack>,
    /// See [`FaceTracker::unreported_low`].
    unreported_low: bool,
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
            unreported_low: false,
        }
    }

    /// The reported tracks of the frame stamped `stamp`, given its
    /// `detections`.
    ///
    /// Every detection is tracked: it continues the track whose earlier box
    /// it overlaps best, at an IoU of at least 0.3, else it starts a track.
    /// A track is reported from the first frame in which a detection of it
    /// scores 0.45 or more (#38), on that frame with its run and its
    /// confirmation as they stand, and from then on for its life, also on
    /// lower-scoring detections; until then it is tentative and in no
    /// frame's slice. A reported track without a detection is reported at
    /// its last box and score as `Predicted { lost_for }`, `lost_for` counted
    /// in capture time, until `lost_for` exceeds [`LOST_TRACK_BUFFER`]; a
    /// tentative track is held as long, unreported. At most
    /// [`CoverPolicy::MAX_FACES`] reported tracks, each id once, in the
    /// order the tracks were made (ids are not ascending), and at most as
    /// many tentative ones: one more drops the tentative track seen longest
    /// ago, never a reported one and never with an error.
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
    /// dropped, tentative ones included, when there are more than
    /// [`CoverPolicy::MAX_FACES`] detections or reported tracks (held,
    /// continued, newly reported and newly made together), when the capture
    /// time is earlier than the previous frame's in the same generation (the
    /// next frame is then accepted whatever its time), or when the
    /// generation has used up its ids. Ids issued before an error are not
    /// issued again, and a refused frame issues none.
    pub fn update(
        &mut self,
        stamp: FrameStamp,
        detections: &[Detection],
    ) -> Result<&[FaceTrack], StageError> {
        self.out.clear();
        // Before every check, so a refused frame leaves it clear.
        self.unreported_low = false;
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

    /// Whether, in the last frame [`FaceTracker::update`] accepted, a
    /// detection under the start bar was not linked to a reported track (it
    /// made or continued a tentative one). False before any frame and after
    /// an error. Read it only after an `Ok` from `update` for the frame in
    /// question: the cover policy keeps such a frame, and the frames of one
    /// grace period after it, from the freeze, and ends its start-up wait on
    /// it (ADR-0004), which a read for another frame would miss.
    pub fn unreported_low(&self) -> bool {
        self.unreported_low
    }

    /// The reported tracks of the last frame [`FaceTracker::update`]
    /// accepted: the slice `update` returned. Empty before any frame and
    /// after an error. It exists beside `update`'s return so that it can be
    /// read together with [`FaceTracker::unreported_low`], which the slice's
    /// borrow of the tracker would forbid.
    pub fn tracks(&self) -> &[FaceTrack] {
        &self.out
    }

    /// Drops every track, tentative ones included, clears the bit and
    /// returns the error. `next_id` is kept, so an id issued before the
    /// error is never issued again in this generation.
    fn fail(&mut self) -> StageError {
        self.tracks.clear();
        self.out.clear();
        self.unreported_low = false;
        StageError {
            stage: Stage::Track,
            recovery: Recovery::Retry,
        }
    }

    /// Greedy association over every track, reported and tentative in one
    /// pool (as SORT matches all its trackers and gates only the output):
    /// repeatedly links the unlinked (track, detection) pair with the
    /// highest IoU at or above [`MATCH_IOU`], ties to the lower track and
    /// then detection index. Returns each track's detection and which
    /// detections were taken.
    ///
    /// Each round scans every remaining pair, so a frame costs O(n m) IoUs a
    /// round for n tracks and m detections, at most 64 x 32, and at most 32
    /// rounds: small next to inference, and it needs no buffer. A sorted
    /// list of pairs would be needed only if the capacity grew far beyond
    /// that.
    fn associate(&self, detections: &[Detection]) -> ([Option<usize>; TRACKS], [bool; MAX_FACES]) {
        let mut matches = [None; TRACKS];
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

    /// Applies one frame: linked tracks take their detection (a tentative
    /// one linked at the bar is reported), missed ones are held or dropped,
    /// unlinked detections start tracks. Checks the capacity and the ids
    /// first, so an error changes nothing but the clearing in
    /// [`FaceTracker::fail`].
    fn advance(
        &mut self,
        now: CaptureTime,
        detections: &[Detection],
        matches: &[Option<usize>; TRACKS],
        taken: &[bool; MAX_FACES],
    ) -> Result<(), StageError> {
        self.check_capacity(now, detections, matches, taken)?;
        self.unreported_low = self.leaves_a_low_unreported(detections, matches, taken);
        let mut links = matches
            .iter()
            .map(|link| link.and_then(|d| detections.get(d)));
        let next_id = &mut self.next_id;
        self.tracks
            .retain_mut(|track| match links.next().flatten() {
                Some(detection) => {
                    track.take(detection, now);
                    if track.id.is_none() && reaches_the_bar(detection) {
                        track.id = Some(TrackId(*next_id));
                        // Cannot overflow: checked in `check_capacity`.
                        *next_id += 1;
                    }
                    true
                }
                None => track.held_at(now).is_some_and(|lost_for| {
                    track.missed();
                    track.observation = Observation::Predicted { lost_for };
                    true
                }),
            });
        for (detection, _) in detections.iter().zip(taken).filter(|(_, used)| !**used) {
            self.start_track(detection, now);
        }
        Ok(())
    }

    /// Refuses the frame when the reported tracks it would leave (held or
    /// continued, promoted, newly made) exceed [`CoverPolicy::MAX_FACES`],
    /// or when their new ids do not fit. Tentative tracks count for
    /// neither.
    fn check_capacity(
        &mut self,
        now: CaptureTime,
        detections: &[Detection],
        matches: &[Option<usize>; TRACKS],
        taken: &[bool; MAX_FACES],
    ) -> Result<(), StageError> {
        let linked = |link: &Option<usize>| link.and_then(|d| detections.get(d));
        let (mut kept, mut promoted) = (0, 0);
        for (track, link) in self.tracks.iter().zip(matches) {
            match (track.id, linked(link)) {
                (Some(_), Some(_)) => kept += 1,
                (Some(_), None) if track.held_at(now).is_some() => kept += 1,
                (None, Some(detection)) if reaches_the_bar(detection) => promoted += 1,
                _ => {}
            }
        }
        let new = detections
            .iter()
            .zip(taken)
            .filter(|(detection, used)| !**used && reaches_the_bar(detection))
            .count();
        let ids = promoted + new;
        let ids_left = u32::try_from(ids)
            .ok()
            .and_then(|n| self.next_id.checked_add(n));
        if kept + ids > MAX_FACES || ids_left.is_none() {
            return Err(self.fail());
        }
        Ok(())
    }

    /// Whether a detection under the bar is left without a reported track:
    /// unlinked (it makes a tentative track), or linked to a tentative one
    /// (which it cannot report). Read before the tracks change.
    fn leaves_a_low_unreported(
        &self,
        detections: &[Detection],
        matches: &[Option<usize>; TRACKS],
        taken: &[bool; MAX_FACES],
    ) -> bool {
        let unlinked = detections
            .iter()
            .zip(taken)
            .any(|(detection, used)| !used && !reaches_the_bar(detection));
        let on_a_tentative = self.tracks.iter().zip(matches).any(|(track, link)| {
            let detection = link.and_then(|d| detections.get(d));
            track.id.is_none() && detection.is_some_and(|d| !reaches_the_bar(d))
        });
        unlinked || on_a_tentative
    }

    /// Starts a track for an unlinked detection: reported with the next id
    /// at the bar, else tentative, after making room for it.
    fn start_track(&mut self, detection: &Detection, now: CaptureTime) {
        let id = if reaches_the_bar(detection) {
            let id = TrackId(self.next_id);
            // Cannot overflow: checked in `check_capacity`.
            self.next_id += 1;
            Some(id)
        } else {
            self.make_room_for_a_tentative();
            None
        };
        self.tracks.push(Track::detected(id, detection, now));
    }

    /// With [`TENTATIVES`] tentative tracks held, drops one: by the least
    /// of (linked or made in this frame, last detected, index), so first
    /// the one seen longest ago among those this frame did not detect. A
    /// frame that detected every tentative track and still needs another
    /// would hold more than [`CoverPolicy::MAX_FACES`] detections, which
    /// `update` refuses. No tracker read (SORT, DeepSORT, ByteTrack,
    /// norfair) bounds its tentative tracks; this drops what was seen
    /// longest ago, as the lost-track buffer does by time (#38). Keeps the
    /// order of the rest and allocates nothing.
    fn make_room_for_a_tentative(&mut self) {
        let tentative = |track: &&Track| track.id.is_none();
        if self.tracks.iter().filter(tentative).count() < TENTATIVES {
            return;
        }
        let oldest = self
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, track)| track.id.is_none())
            // A track linked or made in this frame has no miss since.
            .min_by_key(|(index, track)| (track.misses == 0, track.last_detected, *index))
            .map(|(index, _)| index);
        if let Some(index) = oldest {
            self.tracks.remove(index);
        }
    }

    /// Fills the output from the reported tracks.
    fn emit(&mut self) -> Result<(), StageError> {
        let (tracks, out) = (&self.tracks, &mut self.out);
        let complete = tracks.iter().all(|track| {
            let Some(id) = track.id else {
                return true;
            };
            FaceTrack::new(id, track.rect, track.score, track.observation)
                .map(|face| out.push(face.with_confirmed(track.confirmed)))
                .is_some()
        });
        if complete { Ok(()) } else { Err(self.fail()) }
    }
}

/// Whether `detection` scores at or above [`START_SCORE`].
fn reaches_the_bar(detection: &Detection) -> bool {
    detection.score() >= START_SCORE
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

    /// A detection at or above the start bar.
    fn face(x: i32, y: i32) -> Detection {
        face_scored(x, y, 0.9)
    }

    fn face_scored(x: i32, y: i32, score: f32) -> Detection {
        let rect = PixelRect {
            x,
            y,
            width: 100,
            height: 100,
        };
        Detection::new(rect, score, landmarks(x)).unwrap()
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
            assert!(!tracker.unreported_low());
            assert_eq!(ids(tracker.tracks()), [1]);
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
        // A tentative beside the face is dropped too, and the bit is clear.
        let mut tracker = FaceTracker::new();
        tracker
            .update(at(0), &[face(10, 10), face_scored(500, 500, 0.35)])
            .unwrap();
        assert!(tracker.unreported_low());
        assert_eq!(tracker.update(at(33), &too_many).err(), Some(track_error()));
        assert!(!tracker.unreported_low() && tracker.tracks().is_empty());
        assert!(tentatives(&tracker).is_empty());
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

    /// `count` detections of `score` on a row of 100 px boxes 200 px apart,
    /// starting at (`x`, `y`).
    fn row(count: usize, x: i32, y: i32, score: f32) -> Vec<Detection> {
        (0..count)
            .map(|i| face_scored(x + 200 * i as i32, y, score))
            .collect()
    }

    #[test]
    fn a_detection_under_the_start_bar_is_tracked_but_not_reported() {
        let mut tracker = FaceTracker::new();
        assert!(
            tracker
                .update(at(0), &[face_scored(10, 10, 0.44)])
                .unwrap()
                .is_empty()
        );
        assert_eq!(tracker.tracks.len(), 1);
    }

    #[test]
    fn a_detection_at_the_start_bar_is_reported_at_once() {
        let mut tracker = FaceTracker::new();
        let tracks = tracker.update(at(0), &[face_scored(10, 10, 0.45)]).unwrap();
        assert_eq!(ids(tracks), [1]);
        let mut tracker = FaceTracker::new();
        let tracks = tracker.update(at(0), &[face_scored(10, 10, 0.44)]).unwrap();
        assert!(tracks.is_empty(), "{tracks:?}");
    }

    #[test]
    fn a_tentative_track_is_reported_and_confirmed_when_it_reaches_the_bar_after_a_low_run() {
        let mut tracker = FaceTracker::new();
        for millis in [0, 150] {
            let tracks = tracker
                .update(at(millis), &[face_scored(10, 10, 0.44)])
                .unwrap();
            assert!(tracks.is_empty(), "at {millis}: {tracks:?}");
        }
        let tracks = tracker
            .update(at(300), &[face_scored(10, 10, 0.46)])
            .unwrap();
        assert_eq!(ids(tracks), [1]);
        assert!(tracks[0].confirmed());
        assert_eq!(
            tracks[0].observation(),
            Observation::Detected(landmarks(10))
        );
    }

    #[test]
    fn a_tentative_track_promoted_early_is_reported_unconfirmed() {
        let mut tracker = FaceTracker::new();
        let tracks = tracker.update(at(0), &[face_scored(10, 10, 0.44)]).unwrap();
        assert!(tracks.is_empty(), "{tracks:?}");
        let tracks = tracker
            .update(at(33), &[face_scored(10, 10, 0.46)])
            .unwrap();
        assert_eq!(ids(tracks), [1]);
        assert!(!tracks[0].confirmed());
    }

    #[test]
    fn a_tentative_confirmed_low_then_missed_twice_is_reported_confirmed_at_promotion() {
        let mut tracker = FaceTracker::new();
        for millis in [0, 110, 220, 330] {
            let tracks = tracker
                .update(at(millis), &[face_scored(10, 10, 0.35)])
                .unwrap();
            assert!(tracks.is_empty(), "at {millis}");
        }
        for millis in [363, 396] {
            assert!(tracker.update(at(millis), &[]).unwrap().is_empty());
        }
        let tracks = tracker
            .update(at(429), &[face_scored(10, 10, 0.46)])
            .unwrap();
        assert_eq!(ids(tracks), [1]);
        assert!(tracks[0].confirmed());
    }

    #[test]
    fn a_reported_track_continues_on_a_low_detection() {
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &[face(10, 10)]).unwrap();
        let tracks = tracker
            .update(at(33), &[face_scored(12, 10, 0.31)])
            .unwrap();
        assert_eq!(ids(tracks), [1]);
        assert_eq!(tracks[0].score(), 0.31);
        assert_eq!(
            tracks[0].observation(),
            Observation::Detected(landmarks(12))
        );
    }

    #[test]
    fn a_reported_track_is_rematched_within_the_buffer_by_a_low_detection() {
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &[face(10, 10)]).unwrap();
        tracker.update(at(33), &[]).unwrap();
        tracker.update(at(500), &[]).unwrap();
        let tracks = tracker
            .update(at(900), &[face_scored(12, 10, 0.31)])
            .unwrap();
        assert_eq!(ids(tracks), [1]);
        assert_eq!(
            tracks[0].observation(),
            Observation::Detected(landmarks(12))
        );
    }

    #[test]
    fn tentatives_take_no_id() {
        let mut tracker = FaceTracker::new();
        for millis in [0, 33] {
            tracker
                .update(at(millis), &[face_scored(10, 10, 0.44)])
                .unwrap();
        }
        let tracks = tracker
            .update(at(66), &[face_scored(10, 10, 0.44), face(500, 10)])
            .unwrap();
        assert_eq!(ids(tracks), [1]);
        assert_eq!(tracks[0].rect().x, 500);
        let tracks = tracker
            .update(at(99), &[face_scored(10, 10, 0.46), face(500, 10)])
            .unwrap();
        let mut by_id: Vec<_> = tracks.iter().map(|t| (t.id().0, t.rect().x)).collect();
        by_id.sort_unstable();
        assert_eq!(by_id, [(1, 500), (2, 10)]);
    }

    #[test]
    fn ids_are_issued_to_promotions_in_track_order_then_to_new_tracks() {
        // Tracks in the order made: tentative at 10, reported at 1000 (id 1),
        // tentative at 500.
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &[face_scored(10, 10, 0.44)]).unwrap();
        let tracks = tracker
            .update(
                at(33),
                &[
                    face_scored(10, 10, 0.44),
                    face(1000, 10),
                    face_scored(500, 10, 0.44),
                ],
            )
            .unwrap();
        assert_eq!(ids(tracks), [1]);
        // In detection order: a new face, the second tentative, the first.
        let tracks = tracker
            .update(
                at(66),
                &[
                    face(2000, 10),
                    face_scored(500, 10, 0.5),
                    face_scored(10, 10, 0.5),
                    face(1000, 10),
                ],
            )
            .unwrap();
        let mut by_id: Vec<_> = tracks.iter().map(|t| (t.id().0, t.rect().x)).collect();
        by_id.sort_unstable();
        assert_eq!(by_id, [(1, 1000), (2, 10), (3, 500), (4, 2000)]);
    }

    #[test]
    fn tentatives_are_dropped_by_an_error_and_by_a_new_generation() {
        // A tentative confirmed by its low run would be reported confirmed
        // at its first detection at the bar; dropped, the box starts afresh.
        let too_many = row(MAX_FACES + 1, 1000, 1000, 0.9);
        let mut tracker = FaceTracker::new();
        for millis in [0, 110, 220, 330] {
            tracker
                .update(at(millis), &[face_scored(10, 10, 0.35)])
                .unwrap();
        }
        assert_eq!(
            tracker.update(at(363), &too_many).err(),
            Some(track_error())
        );
        let tracks = tracker.update(at(396), &[face(10, 10)]).unwrap();
        assert_eq!(ids(tracks), [1]);
        assert!(!tracks[0].confirmed());

        let mut tracker = FaceTracker::new();
        for millis in [0, 110, 220, 330] {
            tracker
                .update(at(millis), &[face_scored(10, 10, 0.35)])
                .unwrap();
        }
        let tracks = tracker.update(stamp_in(2, 363), &[face(10, 10)]).unwrap();
        assert_eq!(ids(tracks), [1]);
        assert!(!tracks[0].confirmed());
    }

    #[test]
    fn a_promotion_past_the_capacity_is_a_track_error() {
        let reported = row(MAX_FACES, 0, 0, 0.9);
        let mut tracker = FaceTracker::new();
        tracker
            .update(at(0), &[face_scored(0, 5000, 0.44)])
            .unwrap();
        assert_eq!(tracker.update(at(33), &reported).unwrap().len(), MAX_FACES);
        // 31 reported tracks detected, one held, and the tentative promoted.
        let mut promoting = reported[..MAX_FACES - 1].to_vec();
        promoting.push(face_scored(0, 5000, 0.9));
        assert_eq!(
            tracker.update(at(66), &promoting).err(),
            Some(track_error())
        );
        // Ids 1 to 32 were issued; the refused frame spent none.
        assert_eq!(ids(tracker.update(at(99), &[face(0, 9000)]).unwrap()), [33]);
    }

    #[test]
    fn tracks_beyond_index_31_are_matched() {
        let tentatives = row(20, 0, 0, 0.44);
        let reported = |shift: i32| row(20, shift, 3000, 0.9);
        let mut tracker = FaceTracker::new();
        assert!(tracker.update(at(0), &tentatives).unwrap().is_empty());
        let first: Vec<_> = tracker
            .update(at(33), &reported(0))
            .unwrap()
            .iter()
            .map(|t| (t.id(), t.rect().x))
            .collect();
        assert_eq!(first.len(), 20);
        // A new tentative at index 40, then its run to the bar.
        let newcomer = |score| face_scored(0, 6000, score);
        for (millis, score, shift) in [(66, 0.44, 3), (216, 0.44, 6), (366, 0.46, 9)] {
            let mut detections = reported(shift);
            detections.push(newcomer(score));
            let tracks = tracker.update(at(millis), &detections).unwrap();
            for (id, x) in &first {
                let track = tracks.iter().find(|t| t.id() == *id);
                let seen = track.map(|t| (t.rect().x, t.observation()));
                assert!(
                    matches!(seen, Some((got, Observation::Detected(_))) if got == x + shift),
                    "at {millis}: {id:?} {seen:?}"
                );
            }
            let promoted = tracks.iter().find(|t| t.rect().y == 6000);
            if score < 0.45 {
                assert!(promoted.is_none(), "at {millis}");
            } else {
                assert!(promoted.is_some_and(FaceTrack::confirmed), "{promoted:?}");
            }
        }
    }

    #[test]
    fn full_reported_tracks_with_low_detections_is_no_error() {
        let reported = row(MAX_FACES, 0, 0, 0.9);
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &reported).unwrap();
        let mut detections = reported[..MAX_FACES / 2].to_vec();
        detections.extend(row(MAX_FACES / 2, 0, 5000, 0.35));
        let tracks = tracker.update(at(33), &detections).unwrap();
        assert_eq!(tracks.len(), MAX_FACES);
        assert!(tracks.iter().all(|t| t.rect().y == 0), "{tracks:?}");
    }

    /// `unreported_low` and `tracks` after a frame of `detections` at
    /// `millis`, which must be accepted.
    fn bit_after(tracker: &mut FaceTracker, millis: u64, detections: &[Detection]) -> bool {
        let count = tracker.update(at(millis), detections).unwrap().len();
        assert_eq!(tracker.tracks().len(), count);
        tracker.unreported_low()
    }

    #[test]
    fn unreported_low_is_set_exactly_for_a_low_detection_without_a_reported_track() {
        let low = |x| face_scored(x, 10, 0.44);
        let mut tracker = FaceTracker::new();
        assert!(!tracker.unreported_low(), "before any frame");
        assert!(bit_after(&mut tracker, 0, &[low(10)]), "a new tentative");
        assert!(
            bit_after(&mut tracker, 33, &[low(12)]),
            "linked to a tentative"
        );
        assert!(!bit_after(&mut tracker, 66, &[]), "none");
        assert!(!bit_after(&mut tracker, 99, &[face(10, 10)]), "high only");
        assert!(
            !bit_after(&mut tracker, 132, &[low(12)]),
            "linked to a reported track"
        );
        assert!(bit_after(&mut tracker, 165, &[low(12), low(900)]));
        assert!(!bit_after(&mut tracker, 198, &[face(12, 10)]), "next frame");
        assert!(bit_after(&mut tracker, 231, &[low(900)]));
        assert!(tracker.update(at(100), &[low(900)]).is_err());
        assert!(!tracker.unreported_low(), "after an error");
        assert!(tracker.tracks().is_empty(), "after an error");
    }

    /// The tracker's tentatives as (box x, box y).
    fn tentatives(tracker: &FaceTracker) -> Vec<(i32, i32)> {
        let tentative = tracker.tracks.iter().filter(|t| t.id.is_none());
        tentative.map(|t| (t.rect.x, t.rect.y)).collect()
    }

    #[test]
    fn the_tentative_bound_drops_the_one_seen_longest_ago_and_never_errors() {
        let reported = row(2, 0, 0, 0.9);
        let mut tracker = FaceTracker::new();
        // One new tentative a frame, each seen only when made: tentative i
        // was last detected at 10 i ms.
        for i in 0..TENTATIVES {
            let mut detections = reported.clone();
            detections.push(face_scored(200 * i as i32, 3000, 0.35));
            tracker.update(at(10 * i as u64), &detections).unwrap();
        }
        // The bound is `MAX_FACES`, written out so that a changed constant
        // fails here.
        assert_eq!(tentatives(&tracker).len(), 32);
        // Tentative 0, the first made, is seen again: tentative 1 is now the
        // one seen longest ago, so index order and time order differ.
        let mut detections = reported.clone();
        detections.push(face_scored(0, 3000, 0.35));
        tracker.update(at(320), &detections).unwrap();
        let mut detections = reported.clone();
        detections.push(face_scored(0, 6000, 0.35));
        let tracks = tracker.update(at(330), &detections).unwrap();
        assert_eq!(ids(tracks), [1, 2]);
        assert!(tracks.iter().all(|t| lost_for(t).is_none()), "{tracks:?}");
        let left = tentatives(&tracker);
        assert_eq!(left.len(), 32);
        assert!(!left.contains(&(200, 3000)), "the one seen longest ago");
        assert!(left.contains(&(0, 3000)), "seen again, kept");
        assert!(left.contains(&(400, 3000)) && left.contains(&(0, 6000)));
    }

    #[test]
    fn a_repeated_stamp_does_not_drop_a_tentative_linked_in_this_frame() {
        let lows = row(TENTATIVES, 0, 0, 0.44);
        let mut tracker = FaceTracker::new();
        tracker.update(at(0), &lows).unwrap();
        // The same stamp: every tentative but the sixth linked, one new.
        let mut detections: Vec<_> = lows
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != 5)
            .map(|(_, d)| *d)
            .collect();
        detections.push(face_scored(0, 6000, 0.44));
        assert!(tracker.update(at(0), &detections).unwrap().is_empty());
        let left = tentatives(&tracker);
        assert_eq!(left.len(), TENTATIVES);
        assert!(!left.contains(&(1000, 0)), "the unlinked one goes");
        assert!(left.contains(&(0, 0)) && left.contains(&(0, 6000)));
    }

    #[test]
    fn one_pool_a_tentative_with_the_larger_iou_takes_the_detection() {
        // Over the detection at x 10: IoU 0.82 with the tentative at x 0,
        // 0.54 with the reported track at x 40.
        for (score, promoted) in [(0.44, false), (0.9, true)] {
            let mut tracker = FaceTracker::new();
            let made = tracker
                .update(at(0), &[face_scored(0, 0, 0.44), face(40, 0)])
                .unwrap();
            assert_eq!(ids(made), [1]);
            let tracks = tracker
                .update(at(33), &[face_scored(10, 0, score)])
                .unwrap();
            let mut seen: Vec<_> = tracks
                .iter()
                .map(|t| (t.id().0, t.rect().x, lost_for(t).is_some()))
                .collect();
            seen.sort_unstable();
            let mut wanted = vec![(1, 40, true)];
            if promoted {
                wanted.push((2, 10, false));
            }
            assert_eq!(seen, wanted, "{score}");
            assert_eq!(tracker.unreported_low(), !promoted, "{score}");
        }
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

    /// One frame of scored detections: whether a new generation starts,
    /// the time step in ms, and the detections.
    type ScoredStep = (bool, i64, Vec<Detection>);

    /// As [`any_distinct_frames`], each face with a score from 0.3 (the
    /// decoder's bar) to 1, so both sides of the start bar occur. Distinct
    /// cells give distinct boxes, so a track's box names its detection.
    fn any_scored_frames() -> impl Strategy<Value = Vec<ScoredStep>> {
        let faces = prop::collection::btree_map((0..6_i32, 0..4_i32), 0.3_f32..1.0, 0..20)
            .prop_map(|cells| {
                let face = |(&(c, r), &score)| face_scored(150 * c + r, 150 * r, score);
                cells.iter().map(face).collect::<Vec<_>>()
            });
        prop::collection::vec((prop::bool::weighted(0.05), -50_i64..700, faces), 1..40)
    }

    /// Up to 32 scored detections a frame on one row, 20 px steps with up
    /// to 9 px of jitter, so 100 px boxes overlap: pairs compete in the
    /// association, and boxes repeat within a frame.
    fn any_overlapping_frames() -> impl Strategy<Value = Vec<ScoredStep>> {
        let face = (0..20_i32, 0..10_i32, 0.3_f32..1.0)
            .prop_map(|(step, jitter, score)| face_scored(20 * step + jitter, 0, score));
        let faces = prop::collection::vec(face, 0..=MAX_FACES);
        prop::collection::vec((prop::bool::weighted(0.05), -50_i64..700, faces), 1..40)
    }

    /// What one frame of [`replay`] showed.
    struct Shown<'t> {
        new_generation: bool,
        detections: &'t [Detection],
        /// `None` when `update` refused the frame.
        reported: Option<&'t [FaceTrack]>,
        unreported_low: bool,
        /// Every track held, reported or tentative.
        held: usize,
    }

    impl Shown<'_> {
        /// Whether `detection`'s box is a reported track detected this frame.
        fn reports(&self, detection: &Detection) -> bool {
            self.reported.unwrap_or_default().iter().any(|t| {
                matches!(t.observation(), Observation::Detected(_)) && t.rect() == detection.rect()
            })
        }

        /// Whether a detection of this frame scores under the bar.
        fn has_a_low_detection(&self) -> bool {
            self.detections.iter().any(|d| d.score() < START_SCORE)
        }
    }

    /// Feeds `frames` to a new tracker and hands `check` each frame.
    fn replay(
        frames: Vec<ScoredStep>,
        mut check: impl FnMut(&Shown<'_>) -> Result<(), TestCaseError>,
    ) -> Result<(), TestCaseError> {
        let mut tracker = FaceTracker::new();
        let (mut generation, mut millis) = (1, 1000_i64);
        for (new_generation, step, detections) in frames {
            generation += u64::from(new_generation);
            millis = (millis + step).max(0);
            let accepted = tracker
                .update(stamp_in(generation, millis as u64), &detections)
                .is_ok();
            check(&Shown {
                new_generation,
                detections: &detections,
                reported: accepted.then(|| tracker.tracks()),
                unreported_low: tracker.unreported_low(),
                held: tracker.tracks.len(),
            })?;
        }
        Ok(())
    }

    /// An id is first reported on a detection at or above the bar: made by
    /// one, or promoted by one.
    fn never_reported_while_low(frames: Vec<ScoredStep>) -> Result<(), TestCaseError> {
        let mut issued = HashSet::new();
        replay(frames, |shown| {
            if shown.new_generation {
                issued.clear();
            }
            for track in shown.reported.unwrap_or_default() {
                if issued.insert(track.id()) {
                    prop_assert!(matches!(track.observation(), Observation::Detected(_)));
                    prop_assert!(track.score() >= START_SCORE, "{:?}", track);
                }
            }
            Ok(())
        })
    }

    /// At most [`TRACKS`] tracks held and [`CoverPolicy::MAX_FACES`]
    /// reported; each reported id once a frame and never issued twice in a
    /// generation.
    fn within_bounds_and_ids_never_reused(frames: Vec<ScoredStep>) -> Result<(), TestCaseError> {
        let (mut issued, mut previous) = (HashSet::new(), HashSet::new());
        replay(frames, |shown| {
            if shown.new_generation {
                issued.clear();
                previous.clear();
            }
            let reported = shown.reported.unwrap_or_default();
            // Twice `MAX_FACES`, written out so that a changed constant fails
            // here.
            prop_assert!(shown.held <= 64 && reported.len() <= MAX_FACES);
            let current: HashSet<TrackId> = reported.iter().map(FaceTrack::id).collect();
            prop_assert_eq!(current.len(), reported.len());
            for id in current.difference(&previous) {
                prop_assert!(issued.insert(*id), "{:?} reused", id);
            }
            previous = current;
            Ok(())
        })
    }

    proptest! {
        #[test]
        fn a_tentative_track_is_never_reported_while_low(frames in any_scored_frames()) {
            never_reported_while_low(frames)?;
        }

        #[test]
        fn every_detection_at_or_above_the_bar_is_reported_in_its_frame(frames in any_scored_frames()) {
            replay(frames, |shown| {
                if shown.reported.is_some() {
                    for detection in shown.detections.iter().filter(|d| d.score() >= START_SCORE) {
                        prop_assert!(shown.reports(detection), "{:?}", detection);
                    }
                }
                Ok(())
            })?;
        }

        #[test]
        fn unreported_low_is_set_iff_a_low_detection_has_no_reported_track(frames in any_scored_frames()) {
            replay(frames, |shown| {
                let wanted = shown.reported.is_some()
                    && shown
                        .detections
                        .iter()
                        .any(|d| d.score() < START_SCORE && !shown.reports(d));
                prop_assert_eq!(shown.unreported_low, wanted);
                Ok(())
            })?;
        }

        #[test]
        fn the_tracker_stays_within_its_bounds_and_never_reuses_an_id(frames in any_scored_frames()) {
            within_bounds_and_ids_never_reused(frames)?;
        }

        #[test]
        fn with_overlapping_boxes_a_tentative_track_is_never_reported_while_low(
            frames in any_overlapping_frames()
        ) {
            never_reported_while_low(frames)?;
        }

        #[test]
        fn with_overlapping_boxes_the_tracker_stays_within_its_bounds_and_never_reuses_an_id(
            frames in any_overlapping_frames()
        ) {
            within_bounds_and_ids_never_reused(frames)?;
        }

        #[test]
        fn with_overlapping_boxes_unreported_low_needs_a_low_detection(
            frames in any_overlapping_frames()
        ) {
            replay(frames, |shown| {
                if shown.unreported_low {
                    prop_assert!(shown.reported.is_some() && shown.has_a_low_detection());
                }
                Ok(())
            })?;
        }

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
