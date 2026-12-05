// SPDX-License-Identifier: GPL-3.0-or-later
//
// The rules for the next frame's crop and for the smoothing of the points
// are adapted from MediaPipe,
// `mediapipe/calculators/util/landmarks_to_detection_calculator.cc`
// (`ConvertLandmarksToDetection`: the bounds of the landmarks),
// `mediapipe/calculators/util/detections_to_rects_calculator.cc` (the
// rectangle's centre, size and rotation from two keypoints),
// `mediapipe/calculators/util/rect_transformation_calculator.cc` (the long
// side squared, times 1.5) and
// `mediapipe/calculators/util/landmarks_smoothing_calculator_utils.cc`
// (`OneEuroFilterImpl::Apply`, `GetObjectScale`: every coordinate through
// its own One Euro filter, the speed scaled by one over the object's size,
// no smoothing below the smallest allowed size, a reset on an empty list),
// as `mediapipe/tasks/cc/vision/face_landmarker/face_landmarks_detector_graph.cc`
// and, for the first crop from a detection,
// `mediapipe/tasks/cc/vision/face_detector/face_detector_graph.cc` configure
// them, https://github.com/google-ai-edge/mediapipe at commit
// 3a2602c8410c45c2f2563bf1a5718752d9e89615, under this notice:
//
//   Copyright 2019 The MediaPipe Authors. (landmarks_to_detection_calculator.cc,
//     detections_to_rects_calculator.cc, rect_transformation_calculator.cc)
//   Copyright 2023 The MediaPipe Authors. (landmarks_smoothing_calculator_utils.cc,
//     face_landmarks_detector_graph.cc)
//   Copyright 2025 The MediaPipe Authors. (face_detector_graph.cc)
//
//   Licensed under the Apache License, Version 2.0 (the "License");
//   you may not use this file except in compliance with the License.
//   You may obtain a copy of the License at
//
//        http://www.apache.org/licenses/LICENSE-2.0
//
//   Unless required by applicable law or agreed to in writing, software
//   distributed under the License is distributed on an "AS IS" BASIS,
//   WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//   See the License for the specific language governing permissions and
//   limitations under the License.
//
// Changed from the original: written in Rust, in `f32`, in frame pixels.
// The smoothing and its object scale are MediaPipe's own in the same units:
// MediaPipe converts the landmarks to pixels before it smooths them (x and
// z by the frame's width, y by its height,
// `landmarks_smoothing_calculator.cc`, lines 90-95, and
// `landmarks_smoothing_calculator_utils.cc`, lines 307-321), so its object
// scale is the same mean of the bounds' sides in pixels (lines 51-67 and
// 232-241); its crop calculators take normalised coordinates with the
// frame's size and give the same rectangle. No behaviour differs there.
// The rotation is kept as a unit vector, never as an angle. What does
// differ: the bounds start from the first point (MediaPipe starts its
// maxima at the smallest positive float,
// `landmarks_to_detection_calculator.cc`, lines 36 and 38, which would
// misplace a face left of or above the frame's origin); the first crop
// comes from YuNet's box rather than BlazeFace's; up to two faces are
// smoothed, each with its own filters (MediaPipe smooths only when it
// follows one face); a capture time that does not advance restarts the face
// from its detection with raw points, where MediaPipe's filter would return
// the raw value and keep its state (`mediapipe/util/filtering/one_euro_filter.cc`
// at the same commit, `OneEuroFilter::Apply`, lines 89-94); a non-finite
// filter restarts at the raw points; nothing is logged.

//! Landmarks for a tracked face over time: where to crop the next frame
//! (from this frame's landmarks, as MediaPipe does), when to start again
//! from the detector, and the smoothing of the 478 points.
//!
//! Invariants:
//! - The state kept is what `privacy-invariants.md` names for the landmark
//!   stage, for at most [`MAX_FOLLOWED`] faces: per face, its track id (the
//!   key), the crop for the next frame, and the smoothing filter's state
//!   for its 478 points, of which the capture time of the last sample is
//!   part (the filter cannot take its next step without it). It is
//!   forgotten when the face has no landmarks in a frame, when its track
//!   is not a target of a frame, on a new capture generation, on any error
//!   and on [`LandmarkFollower::clear`]; to forget is to clear the face's
//!   header and overwrite its filter table in place. Nothing of it is
//!   logged, written, compared or matched, and this module logs nothing.
//! - Nothing here decides whether a face is covered: a result only says
//!   whether landmarks exist for it.
//! - Allocation: every buffer is made in [`LandmarkFollower::new`]; a call
//!   allocates nothing besides what the caller's run does.

#[cfg(test)]
mod tests;

use std::fmt;

use garim_core::{
    CaptureGeneration, CaptureTime, FaceTrack, FrameStamp, MESH_POINTS, MeshPoint, Observation,
    OneEuro, Recovery, Stage, StageError, TrackId,
};

use super::LandmarkCrop;

/// The most faces that are followed: the cover policy gives at most two
/// landmark targets a frame (ADR-0024).
pub const MAX_FOLLOWED: usize = 2;

type Points = [MeshPoint; MESH_POINTS];
type Filters = [[OneEuro; 3]; MESH_POINTS];

const ZERO: MeshPoint = MeshPoint {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

/// The detection crop's and the next crop's scale of the box:
/// `face_detector_graph.cc`, lines 248-252, and
/// `face_landmarks_detector_graph.cc`, lines 151-156.
const CROP_SCALE: f32 = 1.5;
/// Points 33 and 263, the outer corners of the subject's right and left
/// eye: the next crop turns along the vector from the first to the second
/// (`face_landmarks_detector_graph.cc`, lines 140-147).
const EYE_LINE: (usize, usize) = (33, 263);
/// Below this object scale the points pass unsmoothed and the filters are
/// left as they are (`landmarks_smoothing_calculator_utils.cc`, lines
/// 232-241; the value is `min_allowed_object_scale`'s default,
/// `landmarks_smoothing_calculator.proto`, line 74).
const MIN_OBJECT_SCALE: f32 = 1e-6;

/// Where the crop of this frame's landmarks came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CropSource {
    /// The target's detection: its box times 1.5, turned by its eye line.
    /// The first frame of a face, and the frame after it was lost.
    Detection,
    /// The face's landmarks of the frame before.
    Tracked,
}

/// What a target got in this frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Followed {
    /// Landmarks, smoothed, in the target's place of `out`.
    Landmarks(CropSource),
    /// No landmarks: the model did not find the face present in its crop,
    /// or no crop could be made. There is no mask for this face in this
    /// frame, and the caller keeps it covered by other means (the
    /// detection's cover, or `Holding`); never a reason to show it.
    NotPresent,
}

/// One followed face: the key, the crop for its next frame, and the
/// capture time of its filters' last sample (the filters live in the
/// follower's table of the same slot). No `Debug`: it holds a position.
#[derive(Clone, Copy)]
struct Face {
    track: TrackId,
    time: CaptureTime,
    crop: LandmarkCrop,
}

/// Per-face landmark state across frames, for at most [`MAX_FOLLOWED`]
/// faces. Owned by the inference thread.
///
/// What the caller owes: [`LandmarkFollower::follow`] (with that frame's
/// landmark targets, `&[]` when there are none), [`LandmarkFollower::clear`],
/// or `clear` then `follow`, for every processed frame, on every path;
/// otherwise a face's state outlives a frame in which it had no landmarks.
/// `clear` is idempotent. A second `follow` in one frame is not allowed:
/// with the same stamp the face's capture time does not advance, so it
/// restarts the face from its detection. A frame that skipped captured
/// frames is normal: it only lengthens the filters' step.
///
/// Its `Debug` prints only how many faces it holds.
pub struct LandmarkFollower {
    generation: Option<CaptureGeneration>,
    /// Which face each slot serves.
    faces: [Option<Face>; MAX_FOLLOWED],
    /// Each slot's filters, made once and overwritten in place, never
    /// freed or made again.
    filters: [Box<Filters>; MAX_FOLLOWED],
    /// The run's raw points of the current target; zeroed before `follow`
    /// returns.
    raw: Box<Points>,
}

impl LandmarkFollower {
    /// A follower holding no face, with every buffer it will use (about
    /// 40 KB). Called once, not per frame.
    #[must_use]
    pub fn new() -> LandmarkFollower {
        LandmarkFollower {
            generation: None,
            faces: [None; MAX_FOLLOWED],
            filters: [started_at_zero(), started_at_zero()],
            raw: Box::new([ZERO; MESH_POINTS]),
        }
    }

    /// Follows this frame's landmark `targets`, calling `run` (the landmark
    /// model: the crop of this frame to 478 points in frame pixels and the
    /// presence logit) at most once per target. Result `i` and `out[i]`
    /// belong to `targets[i]`; an index with no target is `None`.
    ///
    /// A face is present when the logit is above 0 (a probability above
    /// 0.5). A face seen before is cropped where its last landmarks were;
    /// a new face, or one whose capture time does not advance, is cropped
    /// from its detection and its points pass unsmoothed. Every kept face
    /// whose track is not among `targets` is forgotten first, and a face
    /// that is not present is forgotten (its next frame starts from its
    /// detection; there is no second run in the same frame). Wherever the
    /// result is not `Landmarks`, `out[i]` is zeroed.
    ///
    /// # Errors
    ///
    /// Always a hot-path error: the caller sends the neutral frame. The
    /// follower has already forgotten every face and zeroed all of `out`.
    /// - `stage: Pose`, `Retry`, before any run, when `targets` holds more
    ///   than two tracks, the same track twice, or a track that was not
    ///   detected in this frame (the cover policy gives none of these, so
    ///   each is a caller's bug);
    /// - the error of `run`, unchanged, when it fails on any target.
    ///
    /// A panic in `run` unwinds through this call and leaves the follower
    /// holding nothing, as an error does: every face forgotten, the raw
    /// points and `out` zeroed.
    pub fn follow<F>(
        &mut self,
        stamp: FrameStamp,
        targets: &[&FaceTrack],
        mut run: F,
        out: &mut [Points; MAX_FOLLOWED],
    ) -> Result<[Option<Followed>; MAX_FOLLOWED], StageError>
    where
        F: FnMut(LandmarkCrop, &mut Points) -> Result<f32, StageError>,
    {
        if self.generation != Some(stamp.generation()) {
            self.clear();
            self.generation = Some(stamp.generation());
        }
        let mut guard = ForgetUnlessDone {
            follower: self,
            out,
            done: false,
        };
        let outcome = guard
            .follower
            .follow_targets(stamp, targets, &mut run, guard.out);
        if let Ok(results) = &outcome {
            for (points, result) in guard.out.iter_mut().zip(results) {
                if !matches!(result, Some(Followed::Landmarks(_))) {
                    points.fill(ZERO);
                }
            }
            guard.done = true;
        }
        outcome
    }

    /// Forgets every face: for a frame that goes neutral, a restart, or
    /// any frame for which `follow` is not called; a `follow` after it in
    /// the same frame starts every target from its detection. Idempotent;
    /// never fails.
    pub fn clear(&mut self) {
        (0..MAX_FOLLOWED).for_each(|slot| self.free(slot));
    }

    /// Steps 1 to 3 of `follow`: check the targets, free the faces that are
    /// not among them, and follow each target in its slot.
    fn follow_targets<F>(
        &mut self,
        stamp: FrameStamp,
        targets: &[&FaceTrack],
        run: &mut F,
        out: &mut [Points; MAX_FOLLOWED],
    ) -> Result<[Option<Followed>; MAX_FOLLOWED], StageError>
    where
        F: FnMut(LandmarkCrop, &mut Points) -> Result<f32, StageError>,
    {
        if !targets_are_valid(targets) {
            return Err(StageError {
                stage: Stage::Pose,
                recovery: Recovery::Retry,
            });
        }
        for slot in 0..MAX_FOLLOWED {
            let kept = self.faces[slot].map(|face| face.track);
            if kept.is_some_and(|track| !targets.iter().any(|t| t.id() == track)) {
                self.free(slot);
            }
        }
        let slots = self.slots_for(targets);
        let mut results = [None; MAX_FOLLOWED];
        for (i, (target, points)) in targets.iter().zip(out.iter_mut()).enumerate() {
            results[i] = Some(self.follow_one(stamp, target, slots[i], run, points)?);
        }
        Ok(results)
    }

    /// The slot of each target: the one its face holds, else a free one.
    /// Called after every face that is not a target was freed, so a free
    /// slot exists for every new target (at most two targets).
    fn slots_for(&self, targets: &[&FaceTrack]) -> [usize; MAX_FOLLOWED] {
        let mut taken = self.faces.map(|face| face.is_some());
        let mut slots = [0; MAX_FOLLOWED];
        for (slot, target) in slots.iter_mut().zip(targets) {
            let held = self
                .faces
                .iter()
                .position(|face| face.is_some_and(|face| face.track == target.id()));
            *slot = held.unwrap_or_else(|| {
                let free = taken.iter().position(|taken| !taken).unwrap_or(0);
                taken[free] = true;
                free
            });
        }
        slots
    }

    /// Step 3 of `follow` for one target in `slot`: crop, run, and, when
    /// present, store the next crop and smooth into `out`.
    fn follow_one<F>(
        &mut self,
        stamp: FrameStamp,
        target: &FaceTrack,
        slot: usize,
        run: &mut F,
        out: &mut Points,
    ) -> Result<Followed, StageError>
    where
        F: FnMut(LandmarkCrop, &mut Points) -> Result<f32, StageError>,
    {
        let tracked = self.tracked(slot, stamp);
        let crop = tracked.map_or_else(|| detection_crop(target), |face| Some(face.crop));
        let Some(crop) = crop else {
            self.free(slot);
            return Ok(Followed::NotPresent);
        };
        let logit = run(crop, &mut self.raw)?;
        // MediaPipe's strict `>` at a probability of 0.5
        // (`thresholding_calculator.cc`, lines 121-124); a NaN is not
        // present either.
        let present = logit > 0.0;
        if !present {
            self.free(slot);
            return Ok(Followed::NotPresent);
        }
        self.keep(
            slot,
            target.id(),
            tracked.map(|face| face.time),
            stamp.time(),
            out,
        );
        let source = match tracked {
            Some(_) => CropSource::Tracked,
            None => CropSource::Detection,
        };
        Ok(Followed::Landmarks(source))
    }

    /// The face in `slot` when its crop of the last frame is used: the
    /// tracked crop wins whenever one exists, the detection's only when
    /// there is none, as in MediaPipe: its Tasks graph runs no detector
    /// while faces are tracked (`face_landmarker_graph.cc`, lines 476-511)
    /// and its legacy FaceMesh graph lets the tracked rectangle win
    /// (`face_landmark_front_cpu.pbtxt`, lines 156-170). Only while the
    /// capture time advances: `OneEuro::apply` needs a positive step, and
    /// an earlier time is a frame the policy sends neutral anyway.
    fn tracked(&self, slot: usize, stamp: FrameStamp) -> Option<Face> {
        self.faces[slot].filter(|face| stamp.time() > face.time)
    }

    /// A present face in `slot`: stores its next crop from the raw points
    /// (or frees the slot when that crop is refused) and smooths the raw
    /// points into `out`. `last` is the time of the filters' last sample,
    /// `None` for a face starting from its detection.
    fn keep(
        &mut self,
        slot: usize,
        track: TrackId,
        last: Option<CaptureTime>,
        now: CaptureTime,
        out: &mut Points,
    ) {
        let bounds = bounds(&self.raw);
        let next = next_crop(&self.raw, bounds);
        let time = smooth(&mut self.filters[slot], &self.raw, last, now, bounds, out);
        match next {
            Some(crop) => self.faces[slot] = Some(Face { track, time, crop }),
            None => self.free(slot),
        }
    }

    /// Forgets the face in `slot`: its header cleared and its filter table
    /// overwritten, so no smoothed position of it stays in memory.
    fn free(&mut self, slot: usize) {
        self.faces[slot] = None;
        self.filters[slot].fill([OneEuro::start(0.0); 3]);
    }
}

/// The cleanup of one `follow`, run when it is dropped so that it also
/// runs while a panic in the landmark run unwinds: `raw` is always zeroed,
/// and unless the call finished (`done`), every face is forgotten and all
/// of `out` zeroed.
struct ForgetUnlessDone<'a> {
    follower: &'a mut LandmarkFollower,
    out: &'a mut [Points; MAX_FOLLOWED],
    done: bool,
}

impl Drop for ForgetUnlessDone<'_> {
    fn drop(&mut self) {
        self.follower.raw.fill(ZERO);
        if !self.done {
            self.follower.clear();
            self.out.iter_mut().for_each(|points| points.fill(ZERO));
        }
    }
}

impl Default for LandmarkFollower {
    fn default() -> LandmarkFollower {
        LandmarkFollower::new()
    }
}

impl fmt::Debug for LandmarkFollower {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let held = self.faces.iter().flatten().count();
        f.debug_struct("LandmarkFollower")
            .field("faces", &held)
            .finish_non_exhaustive()
    }
}

/// A filter table with every cell started at 0, as every free leaves it.
fn started_at_zero() -> Box<Filters> {
    Box::new([[OneEuro::start(0.0); 3]; MESH_POINTS])
}

/// At most two targets, no track twice (the cover policy's own rule,
/// `garim-core`'s `has_repeated_id`), each detected in this frame.
fn targets_are_valid(targets: &[&FaceTrack]) -> bool {
    let repeated = targets
        .iter()
        .enumerate()
        .any(|(at, a)| targets[at + 1..].iter().any(|b| b.id() == a.id()));
    targets.len() <= MAX_FOLLOWED
        && !repeated
        && targets
            .iter()
            .all(|t| matches!(t.observation(), Observation::Detected(_)))
}

/// The crop of a face's first frame: centred on its box, 1.5 times the
/// box's width and height, NOT squared, turned by the vector from the
/// subject's right eye to the left (upright when they coincide). MediaPipe's
/// Tasks graph, which Garim ports, does not square it
/// (`face_detector_graph.cc`, lines 239-252); its legacy FaceMesh graph
/// does (`face_detection_front_detection_to_roi.pbtxt`, lines 42-44).
/// The box is YuNet's, clamped to the frame: a face cut by the frame's edge
/// gets a first crop centred on its visible part, and the tracked crops
/// after it follow its landmarks. The box's centre is taken as x + width/2,
/// half a pixel from the crops' convention that pixel k's centre is at k,
/// as MediaPipe takes a detection's centre; the tracked crop removes the
/// offset from the second frame on.
fn detection_crop(target: &FaceTrack) -> Option<LandmarkCrop> {
    let Observation::Detected(landmarks) = target.observation() else {
        return None;
    };
    let rect = target.rect();
    let (x, y) = (rect.x as f32, rect.y as f32);
    let (width, height) = (rect.width as f32, rect.height as f32);
    let centre = [x + 0.5 * width, y + 0.5 * height];
    let (right, left) = (landmarks.right_eye, landmarks.left_eye);
    // In `f32`: the integer difference could overflow.
    let eyes = [
        left.x as f32 - right.x as f32,
        left.y as f32 - right.y as f32,
    ];
    let apart = eyes[0] * eyes[0] + eyes[1] * eyes[1] >= 1.0;
    let direction = if apart { eyes } else { [1.0, 0.0] };
    LandmarkCrop::from_vector(centre, [CROP_SCALE * width, CROP_SCALE * height], direction)
}

/// The axis-aligned bounds of a face's points, in frame pixels.
#[derive(Clone, Copy)]
struct Bounds {
    min: [f32; 2],
    max: [f32; 2],
}

impl Bounds {
    fn size(self) -> [f32; 2] {
        [self.max[0] - self.min[0], self.max[1] - self.min[1]]
    }
}

/// The bounds of all 478 points, started from the first point.
fn bounds(points: &Points) -> Bounds {
    let first = [points[0].x, points[0].y];
    points.iter().fold(
        Bounds {
            min: first,
            max: first,
        },
        |b, p| Bounds {
            min: [b.min[0].min(p.x), b.min[1].min(p.y)],
            max: [b.max[0].max(p.x), b.max[1].max(p.y)],
        },
    )
}

/// MediaPipe's crop for the next frame from this frame's RAW points: a
/// square of 1.5 times the bounds' longer side, centred on the bounds,
/// turned by the vector from point 33 to point 263
/// (`face_landmarks_detector_graph.cc`, lines 140-156 and 339-371). `None`
/// when `LandmarkCrop` refuses it (degenerate or enormous points).
fn next_crop(points: &Points, bounds: Bounds) -> Option<LandmarkCrop> {
    let [width, height] = bounds.size();
    let side = CROP_SCALE * width.max(height);
    let centre = [
        0.5 * bounds.min[0] + 0.5 * bounds.max[0],
        0.5 * bounds.min[1] + 0.5 * bounds.max[1],
    ];
    let (from, to) = (points[EYE_LINE.0], points[EYE_LINE.1]);
    LandmarkCrop::from_vector(centre, [side, side], [to.x - from.x, to.y - from.y])
}

/// Smooths `raw` into `out` with `filters`, MediaPipe's One Euro smoothing
/// of face landmarks (min cutoff 0.05, beta 80, derivative cutoff 1, in
/// `OneEuro`), every coordinate apart, the speed scaled by one over the
/// raw points' object scale (the mean of the bounds' sides). Returns the
/// capture time to keep as the filters' last sample.
///
/// - `last` is `None` (a face starting from its detection): the filters
///   start at `raw` and `out = raw`.
/// - An object scale below 1e-6: `out = raw` and the filters and `last`
///   stay as they were, as MediaPipe passes such points through.
/// - A non-finite filter afterwards: the filters restart at `raw` and
///   `out = raw`.
///
/// `last` is earlier than `now` whenever it is `Some`, so the step is
/// positive, as `OneEuro::apply` requires.
///
/// Each of up to two faces has its own filters; MediaPipe smooths only
/// when it is configured for one face (`face_landmarker_graph.cc`, lines
/// 462-474), and FaceMeshFaceGeometry (`js/face.js` at a051c07) keeps
/// one filter per face. The filters restart only when a face starts again from
/// its detection, which is MediaPipe's reset on an empty landmark list
/// (`landmarks_smoothing_calculator_utils.cc`, lines 215-218), or on a
/// non-finite value.
fn smooth(
    filters: &mut Filters,
    raw: &Points,
    last: Option<CaptureTime>,
    now: CaptureTime,
    bounds: Bounds,
    out: &mut Points,
) -> CaptureTime {
    let Some(last) = last else {
        restart(filters, raw, out);
        return now;
    };
    let [width, height] = bounds.size();
    let object_scale = 0.5 * (width + height);
    if object_scale < MIN_OBJECT_SCALE {
        *out = *raw;
        return last;
    }
    let step = now
        .checked_duration_since(last)
        .map_or(0.0, |step| step.as_secs_f32());
    let scale = 1.0 / object_scale;
    let mut finite = true;
    for ((cell, p), smoothed) in filters.iter_mut().zip(raw).zip(out.iter_mut()) {
        for (filter, value) in cell.iter_mut().zip([p.x, p.y, p.z]) {
            *filter = filter.apply(value, scale, step);
            finite &= filter.is_finite();
        }
        let [x, y, z] = cell.map(OneEuro::value);
        *smoothed = MeshPoint { x, y, z };
    }
    if !finite {
        restart(filters, raw, out);
    }
    now
}

/// Starts every filter at its raw value; `out = raw`.
fn restart(filters: &mut Filters, raw: &Points, out: &mut Points) {
    for (cell, p) in filters.iter_mut().zip(raw) {
        *cell = [p.x, p.y, p.z].map(OneEuro::start);
    }
    *out = *raw;
}

/// What a crop is made of, for this crate's integration tests: the centre
/// and the size in frame pixels and the unit vector of its x-axis.
#[cfg(feature = "test-hooks")]
impl LandmarkCrop {
    /// The centre, the size and the direction of the crop's x-axis
    /// (cosine, sine of its rotation). Built only with `test-hooks`.
    #[must_use]
    pub fn parts(self) -> ([f32; 2], [f32; 2], [f32; 2]) {
        (self.centre, self.size, [self.cos, self.sin])
    }
}
