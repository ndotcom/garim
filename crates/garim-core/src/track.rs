// SPDX-License-Identifier: GPL-3.0-or-later
//! Face tracks: where a face is in one frame, and whether it was seen there
//! or predicted.
//!
//! Landmarks are positions inside a face. They live only in per-frame
//! buffers and are never logged, so no `Debug` output here prints a
//! landmark coordinate (privacy rule: landmarks are never logged).

use std::fmt;
use std::time::Duration;

use crate::geometry::PixelRect;

/// A tracker's handle for one face across frames. It says "the same box as
/// before", never "the same person": nothing about identity is computed.
///
/// Valid only within one capture generation and one process: the tracker
/// starts ids afresh on a new [`crate::CaptureGeneration`]. An id is never
/// persisted, serialised or used as a key for settings.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TrackId(pub u32);

/// One landmark position in frame pixels. Its `Debug` prints no coordinate.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct LandmarkPoint {
    /// Column.
    pub x: i32,
    /// Row.
    pub y: i32,
}

impl fmt::Debug for LandmarkPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("LandmarkPoint").finish_non_exhaustive()
    }
}

/// The five detector landmarks, named from the subject's point of view. Its
/// `Debug` prints no coordinate.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FaceLandmarks {
    /// Centre of the subject's right eye.
    pub right_eye: LandmarkPoint,
    /// Centre of the subject's left eye.
    pub left_eye: LandmarkPoint,
    /// Tip of the nose.
    pub nose_tip: LandmarkPoint,
    /// Right corner of the mouth.
    pub mouth_right: LandmarkPoint,
    /// Left corner of the mouth.
    pub mouth_left: LandmarkPoint,
}

impl fmt::Debug for FaceLandmarks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FaceLandmarks").finish_non_exhaustive()
    }
}

/// How a track's position in this frame was obtained.
#[derive(Clone, Copy, PartialEq)]
pub enum Observation {
    /// Detected in this frame, with its landmarks.
    Detected(FaceLandmarks),
    /// Not detected in this frame; the position is predicted from earlier
    /// frames, and the face has been missing for `lost_for`.
    Predicted {
        /// Time since the face was last detected.
        lost_for: Duration,
    },
}

impl fmt::Debug for Observation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Observation::Detected(landmarks) => f.debug_tuple("Detected").field(landmarks).finish(),
            Observation::Predicted { lost_for } => f
                .debug_struct("Predicted")
                .field("lost_for", lost_for)
                .finish(),
        }
    }
}

/// One tracked face in one frame.
#[derive(Clone, Copy)]
pub struct FaceTrack {
    id: TrackId,
    rect: PixelRect,
    score: f32,
    observation: Observation,
    confirmed: bool,
}

impl FaceTrack {
    /// A track at `rect` with detector confidence `score`. Returns `None`
    /// unless `score` is finite and within `0.0..=1.0`. The track is
    /// confirmed; a tracker marks the tracks it has not confirmed with
    /// [`FaceTrack::with_confirmed`].
    pub fn new(
        id: TrackId,
        rect: PixelRect,
        score: f32,
        observation: Observation,
    ) -> Option<FaceTrack> {
        (0.0..=1.0).contains(&score).then_some(FaceTrack {
            id,
            rect,
            score,
            observation,
            confirmed: true,
        })
    }

    /// Tracker handle.
    pub fn id(&self) -> TrackId {
        self.id
    }

    /// Face box in frame pixels.
    pub fn rect(&self) -> PixelRect {
        self.rect
    }

    /// Detector confidence in `0.0..=1.0`.
    pub fn score(&self) -> f32 {
        self.score
    }

    /// Detected or predicted.
    pub fn observation(&self) -> Observation {
        self.observation
    }

    /// Whether the tracker has confirmed this track: a run of its detections
    /// spanning at least 0.3 s of capture time from the first to the latest,
    /// holding at least 3 detections, with never two processed frames in a row
    /// without one. Once set it stays set for the track's life. The cover
    /// policy remembers a face lost past the grace period only if it is
    /// confirmed (ADR-0004, its amendment on confirmed tracks). Never fails.
    pub fn confirmed(&self) -> bool {
        self.confirmed
    }

    /// This track with its confirmation set to `confirmed`. Only the tracker
    /// has a reason to pass `false`; a caller that knows nothing of runs keeps
    /// `FaceTrack::new`'s covering default. Never fails.
    #[must_use]
    pub fn with_confirmed(self, confirmed: bool) -> FaceTrack {
        FaceTrack { confirmed, ..self }
    }
}

impl fmt::Debug for FaceTrack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FaceTrack")
            .field("id", &self.id)
            .field("rect", &self.rect)
            .field("score", &self.score)
            .field("observation", &self.observation)
            .field("confirmed", &self.confirmed)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn face_track_refuses_a_score_that_is_not_finite_or_outside_zero_to_one() {
        let rect = PixelRect {
            x: 0,
            y: 0,
            width: 4,
            height: 4,
        };
        let observation = Observation::Predicted {
            lost_for: Duration::ZERO,
        };
        let make = |score| FaceTrack::new(TrackId(1), rect, score, observation);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.01, 1.01] {
            assert!(make(bad).is_none(), "accepted {bad}");
        }
        for good in [0.0, 0.5, 1.0] {
            assert_eq!(make(good).map(|t| t.score()), Some(good));
        }
    }

    #[test]
    fn face_track_new_is_confirmed_and_with_confirmed_sets_it() {
        let rect = PixelRect {
            x: 0,
            y: 0,
            width: 4,
            height: 4,
        };
        let observation = Observation::Predicted {
            lost_for: Duration::ZERO,
        };
        let track = FaceTrack::new(TrackId(1), rect, 0.5, observation).unwrap();
        assert!(track.confirmed());
        assert!(!track.with_confirmed(false).confirmed());
        assert!(track.with_confirmed(false).with_confirmed(true).confirmed());
    }
}
