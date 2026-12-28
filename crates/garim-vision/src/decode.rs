// SPDX-License-Identifier: GPL-3.0-or-later
//! YuNet's twelve outputs decoded into face boxes, the detection rule, and
//! non-maximum suppression. Pure: slices in, caller-owned buffers out, so
//! nothing here allocates once the buffers have their capacity.
//!
//! The formulas are those of OpenCV's own YuNet wrapper
//! (`modules/objdetect/src/face_detect.cpp` L161-226) and obs-detect's port
//! (`src/yunet/YuNet.cpp` L52-104). A failure is an error, never a shorter
//! list: a non-finite value anywhere in the outputs, an output of the wrong
//! length, and more faces than [`MAX_DETECTIONS`] each fail the frame.

use garim_core::{FaceLandmarks, FrameSize, LandmarkPoint, PixelRect};

/// Side of YuNet 2023mar's fixed square input.
pub(crate) const SIDE: usize = 640;
/// Strides of YuNet's three heads, finest first. The head at stride `s` has
/// one prior per cell of a `640 / s` by `640 / s` grid.
pub(crate) const STRIDES: [usize; 3] = [8, 16, 32];
/// Priors over all three heads: 6400 + 1600 + 400.
pub(crate) const PRIORS: usize = 8400;
/// The most faces one frame may report. YuNet's training repository keeps
/// at most 750 after NMS (`keep_top_k`); more is a detect error, never a
/// truncation, because a truncated list would leave a face uncovered.
pub(crate) const MAX_DETECTIONS: usize = 750;
/// Boxes overlapping a kept box by more than this IoU are suppressed. 0.3 is
/// the value of OpenCV's wrapper, the OpenCV Zoo demo, Frigate and
/// MediaPipe's face detector.
const NMS_IOU: f64 = 0.3;
/// Box edges in input pixels are kept within this range, so an overflowing
/// `exp` (a huge size logit) gives a finite box that still covers the whole
/// frame, and IoU never meets infinity minus infinity.
const EDGE_LIMIT: f64 = 1.0e9;

/// Why decoding failed. Every variant fails the frame with a detect error.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum InferenceError {
    /// An output, or the input tensor, does not have the expected length.
    WrongLength,
    /// An output holds NaN or an infinity.
    NonFinite,
    /// More than [`MAX_DETECTIONS`] boxes survived NMS.
    TooManyFaces,
    /// The frame does not fit the input at the given scale.
    FrameLayout,
    /// ONNX Runtime's run returned an error (or was terminated).
    RunFailed,
}

/// The rule a decoded box must pass to be reported.
///
/// Provisional (maintainer, 2026-11-30, decision 7; issue #38): faces smaller
/// than about 48 px at 720p are not reliably covered.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DetectionRule {
    /// Lowest score reported, in `(0, 1]`. The score is
    /// `sqrt(cls * obj)`, as OpenCV computes it. A detection at this score
    /// is admitted to the tracker, which continues a track on it; a track is
    /// reported only from a detection at the tracker's start bar, 0.45
    /// (`track.rs`, #38).
    pub min_score: f32,
    /// Lowest box height reported, as a fraction of the frame height, in
    /// `[0, 1)`. Checked on the box before clamping, so a face leaving
    /// through an edge is not dropped for being cut.
    pub min_height_of_frame: f32,
}

impl Default for DetectionRule {
    /// Score at least 0.3 (what the tracker admits; its start bar is 0.45,
    /// `track.rs`) and box height at least 32/720 of the frame height
    /// (provisional, issue #38).
    fn default() -> DetectionRule {
        DetectionRule {
            min_score: 0.3,
            min_height_of_frame: 32.0 / 720.0,
        }
    }
}

impl DetectionRule {
    /// Both values finite and in range. A NaN threshold would make every
    /// comparison false, a permanent "nobody here", and a zero score would
    /// report every prior.
    pub(crate) fn is_valid(self) -> bool {
        self.min_score.is_finite()
            && self.min_score > 0.0
            && self.min_score <= 1.0
            && (0.0..1.0).contains(&self.min_height_of_frame)
    }
}

/// One face found in one frame: a box, a score and five landmarks, in frame
/// pixels. Nothing about identity. `Debug` prints the box and the score but
/// no landmark coordinate.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Detection {
    rect: PixelRect,
    score: f32,
    landmarks: FaceLandmarks,
}

impl Detection {
    /// A detection at `rect` with `score`. Returns `None` unless `score` is
    /// finite and within `0.0..=1.0` and `rect` holds at least one pixel.
    pub fn new(rect: PixelRect, score: f32, landmarks: FaceLandmarks) -> Option<Detection> {
        ((0.0..=1.0).contains(&score) && !rect.is_empty()).then_some(Detection {
            rect,
            score,
            landmarks,
        })
    }

    /// Face box in frame pixels, clamped to the frame.
    pub fn rect(&self) -> PixelRect {
        self.rect
    }

    /// Detector confidence in `0.0..=1.0`.
    pub fn score(&self) -> f32 {
        self.score
    }

    /// The five landmarks in frame pixels, in the subject's order (right eye
    /// first). Not clamped: a landmark may lie outside the frame.
    pub fn landmarks(&self) -> FaceLandmarks {
        self.landmarks
    }
}

/// YuNet's outputs, each head finest first: `cls` and `obj` hold one value
/// per prior, `bbox` four and `kps` ten.
pub(crate) struct ModelOutputs<'a> {
    pub(crate) cls: [&'a [f32]; 3],
    pub(crate) obj: [&'a [f32]; 3],
    pub(crate) bbox: [&'a [f32]; 3],
    pub(crate) kps: [&'a [f32]; 3],
}

/// A prior that passed the rule: its box edges `[x0, y0, x1, y1]` in input
/// pixels (unclamped but for [`EDGE_LIMIT`]), its score, and its landmarks
/// already in frame pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Candidate {
    edges: [f64; 4],
    score: f32,
    landmarks: FaceLandmarks,
}

/// Decodes `outputs` for a frame of `frame` size reduced by the whole-number
/// `scale`, applies the rule and NMS, and leaves the faces in `detections`.
/// `candidates` should hold [`PRIORS`] and `detections` [`MAX_DETECTIONS`]
/// entries of capacity, so neither grows.
pub(crate) fn decode_faces(
    outputs: &ModelOutputs<'_>,
    rule: DetectionRule,
    (frame, scale): (FrameSize, u32),
    candidates: &mut Vec<Candidate>,
    detections: &mut Vec<Detection>,
) -> Result<(), InferenceError> {
    detections.clear();
    decode(outputs, rule, (frame, scale), candidates)?;
    let kept = suppress(candidates)?;
    map_to_frame(
        candidates.get(..kept).unwrap_or_default(),
        (frame, scale),
        detections,
    )
}

/// Every prior that passes `rule`, into `candidates`. Every value of every
/// output is checked first, so a NaN at a prior below the threshold fails
/// the frame too (OpenCV would silently keep or skip it).
fn decode(
    outputs: &ModelOutputs<'_>,
    rule: DetectionRule,
    (frame, scale): (FrameSize, u32),
    candidates: &mut Vec<Candidate>,
) -> Result<(), InferenceError> {
    candidates.clear();
    check_outputs(outputs)?;
    let floor = f64::from(rule.min_height_of_frame) * f64::from(frame.height());
    for (head, stride) in STRIDES.into_iter().enumerate() {
        let cols = SIDE / stride;
        let priors = outputs.cls[head]
            .iter()
            .zip(outputs.obj[head])
            .zip(outputs.bbox[head].as_chunks::<4>().0)
            .zip(outputs.kps[head].as_chunks::<10>().0);
        for (prior, (((cls, obj), bbox), kps)) in priors.enumerate() {
            let score = (cls.clamp(0.0, 1.0) * obj.clamp(0.0, 1.0)).sqrt();
            if score < rule.min_score {
                continue;
            }
            let cell = (prior % cols, prior / cols, stride);
            let (candidate, height) = candidate_at(cell, scale, (bbox, kps), score);
            // The rule's height is the unclamped box height in frame pixels.
            if height * f64::from(scale) >= floor {
                candidates.push(candidate);
            }
        }
    }
    Ok(())
}

/// Each output has one row per prior of its head, and every value is
/// finite.
fn check_outputs(outputs: &ModelOutputs<'_>) -> Result<(), InferenceError> {
    for (head, stride) in STRIDES.into_iter().enumerate() {
        let priors = (SIDE / stride) * (SIDE / stride);
        let expected = [
            (outputs.cls[head], priors),
            (outputs.obj[head], priors),
            (outputs.bbox[head], 4 * priors),
            (outputs.kps[head], 10 * priors),
        ];
        if expected.iter().any(|(values, len)| values.len() != *len) {
            return Err(InferenceError::WrongLength);
        }
        if !expected
            .iter()
            .all(|(values, _)| values.iter().all(|v| v.is_finite()))
        {
            return Err(InferenceError::NonFinite);
        }
    }
    Ok(())
}

/// The candidate of the prior in cell (`column`, `row`) of the head at
/// `stride`, and its unclamped height in input pixels. Arithmetic is in
/// `f64`, where every centre stays finite; only a size can overflow, to
/// infinity, which [`EDGE_LIMIT`] turns into a frame-wide box.
fn candidate_at(
    (column, row, stride): (usize, usize, usize),
    scale: u32,
    (bbox, kps): (&[f32; 4], &[f32; 10]),
    score: f32,
) -> (Candidate, f64) {
    let (c, r, s) = (column as f64, row as f64, stride as f64);
    let [dx, dy, dw, dh] = bbox.map(f64::from);
    let (cx, cy) = ((c + dx) * s, (r + dy) * s);
    let (width, height) = (dw.exp() * s, dh.exp() * s);
    let edges = [
        cx - width / 2.0,
        cy - height / 2.0,
        cx + width / 2.0,
        cy + height / 2.0,
    ]
    .map(|e| e.clamp(-EDGE_LIMIT, EDGE_LIMIT));
    let frame = f64::from(scale);
    // Rounded, and saturated by `as`, to frame pixels; not clamped.
    let point = |n: usize| LandmarkPoint {
        x: ((f64::from(kps[2 * n]) + c) * s * frame).round() as i32,
        y: ((f64::from(kps[2 * n + 1]) + r) * s * frame).round() as i32,
    };
    let landmarks = FaceLandmarks {
        right_eye: point(0),
        left_eye: point(1),
        nose_tip: point(2),
        mouth_right: point(3),
        mouth_left: point(4),
    };
    let candidate = Candidate {
        edges,
        score,
        landmarks,
    };
    (candidate, height)
}

/// Greedy NMS: sorts by score, highest first, moves every kept candidate to
/// the front, and returns how many were kept. A candidate is kept when its
/// IoU with every kept one is at most [`NMS_IOU`]. More than
/// [`MAX_DETECTIONS`] kept is an error.
fn suppress(candidates: &mut [Candidate]) -> Result<usize, InferenceError> {
    // `sort_unstable_by` sorts in place; the stable sort allocates.
    candidates.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept = 0;
    for i in 0..candidates.len() {
        let edges = candidates[i].edges;
        if candidates[..kept]
            .iter()
            .all(|k| iou(k.edges, edges) <= NMS_IOU)
        {
            if kept == MAX_DETECTIONS {
                return Err(InferenceError::TooManyFaces);
            }
            candidates.swap(kept, i);
            kept += 1;
        }
    }
    Ok(kept)
}

/// The kept candidates as detections in frame pixels; a box with no pixel
/// inside the frame is dropped. Edges round outward (`floor` of the near
/// edge, `ceil` of the far one) and are clamped to the frame in `i64` before
/// any subtraction, so a box never under-covers and never overflows.
fn map_to_frame(
    kept: &[Candidate],
    (frame, scale): (FrameSize, u32),
    detections: &mut Vec<Detection>,
) -> Result<(), InferenceError> {
    let s = f64::from(scale);
    let span = |near: f64, far: f64, limit: u32| {
        let limit = i64::from(limit);
        let start = ((near * s).floor() as i64).clamp(0, limit);
        let end = ((far * s).ceil() as i64).clamp(0, limit);
        Some((i32::try_from(start).ok()?, u32::try_from(end - start).ok()?))
    };
    for candidate in kept {
        let [x0, y0, x1, y1] = candidate.edges;
        let (Some((x, width)), Some((y, height))) =
            (span(x0, x1, frame.width()), span(y0, y1, frame.height()))
        else {
            continue;
        };
        let rect = PixelRect {
            x,
            y,
            width,
            height,
        };
        if rect.is_empty() {
            continue;
        }
        let detection = Detection::new(rect, candidate.score, candidate.landmarks)
            .ok_or(InferenceError::NonFinite)?;
        detections.push(detection);
    }
    Ok(())
}

/// Intersection over union of two boxes given as `[x0, y0, x1, y1]`; 0 when
/// the union is empty.
fn iou(a: [f64; 4], b: [f64; 4]) -> f64 {
    let area = |e: [f64; 4]| (e[2] - e[0]).max(0.0) * (e[3] - e[1]).max(0.0);
    let overlap = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    let inter = area(overlap);
    let union = area(a) + area(b) - inter;
    if union > 0.0 { inter / union } else { 0.0 }
}

/// Owned outputs for tests and benchmarks: every prior scores 0 until set.
#[cfg(any(test, feature = "test-hooks"))]
pub(crate) struct OwnedOutputs {
    cls: [Vec<f32>; 3],
    obj: [Vec<f32>; 3],
    bbox: [Vec<f32>; 3],
    kps: [Vec<f32>; 3],
}

#[cfg(any(test, feature = "test-hooks"))]
impl OwnedOutputs {
    pub(crate) fn new() -> OwnedOutputs {
        let priors = |k: usize| STRIDES.map(|s| vec![0.0; (SIDE / s) * (SIDE / s) * k]);
        OwnedOutputs {
            cls: priors(1),
            obj: priors(1),
            bbox: priors(4),
            kps: priors(10),
        }
    }

    pub(crate) fn view(&self) -> ModelOutputs<'_> {
        fn view(v: &[Vec<f32>; 3]) -> [&[f32]; 3] {
            [&v[0], &v[1], &v[2]]
        }
        ModelOutputs {
            cls: view(&self.cls),
            obj: view(&self.obj),
            bbox: view(&self.bbox),
            kps: view(&self.kps),
        }
    }

    /// Sets the prior at (`column`, `row`) of `head` to `score` (as
    /// `cls = obj = score`) with box logits `bbox` and landmark offsets
    /// `kps`.
    pub(crate) fn set_prior(
        &mut self,
        (head, column, row): (usize, usize, usize),
        score: f32,
        bbox: [f32; 4],
        kps: [f32; 10],
    ) {
        let prior = row * (SIDE / STRIDES[head]) + column;
        self.cls[head][prior] = score;
        self.obj[head][prior] = score;
        self.bbox[head][prior * 4..prior * 4 + 4].copy_from_slice(&bbox);
        self.kps[head][prior * 10..prior * 10 + 10].copy_from_slice(&kps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn size(width: u32, height: u32) -> FrameSize {
        FrameSize::new(width, height).unwrap()
    }

    const HD: (u32, u32, u32) = (1280, 720, 2);

    /// No size floor, so tests about the formulas are not about the floor.
    fn any_height() -> DetectionRule {
        DetectionRule {
            min_score: 0.3,
            min_height_of_frame: 0.0,
        }
    }

    fn run_with(
        outputs: &OwnedOutputs,
        rule: DetectionRule,
        (width, height, scale): (u32, u32, u32),
    ) -> Result<Vec<Detection>, InferenceError> {
        let mut candidates = Vec::with_capacity(PRIORS);
        let mut detections = Vec::with_capacity(MAX_DETECTIONS);
        decode_faces(
            &outputs.view(),
            rule,
            (size(width, height), scale),
            &mut candidates,
            &mut detections,
        )?;
        Ok(detections)
    }

    fn run(outputs: &OwnedOutputs) -> Vec<Detection> {
        run_with(outputs, any_height(), HD).unwrap()
    }

    fn rect(x: i32, y: i32, width: u32, height: u32) -> PixelRect {
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    /// A face at (`column`, `row`) of `head`, score 0.9, centred in its cell
    /// with a box `exp(0) * stride` wide and high.
    fn face(outputs: &mut OwnedOutputs, head: usize, column: usize, row: usize) {
        outputs.set_prior((head, column, row), 0.9, [0.5, 0.5, 0.0, 0.0], [0.0; 10]);
    }

    #[test]
    fn decoded_box_follows_the_stride_formulas() {
        // Stride s, cell (c, r), logits (0.5, 0.5, 0, 0): centre ((c + 0.5) s,
        // (r + 0.5) s), size s by s, so the input box is [c s, r s, (c+1) s,
        // (r+1) s] and the frame box at scale 2 is twice that.
        for (head, stride) in STRIDES.into_iter().enumerate() {
            let mut outputs = OwnedOutputs::new();
            face(&mut outputs, head, 3, 2);
            let found = run(&outputs);
            let s = i32::try_from(stride).unwrap();
            let side = u32::try_from(2 * stride).unwrap();
            assert_eq!(found.len(), 1, "stride {stride}");
            assert_eq!(found[0].rect(), rect(6 * s, 4 * s, side, side));
            assert!((found[0].score() - 0.9).abs() < 1e-6);
        }
        // Size logits: width exp(dw) * s, height exp(dh) * s.
        let mut outputs = OwnedOutputs::new();
        let (dw, dh) = (1.0_f32, -0.5_f32);
        outputs.set_prior((1, 10, 10), 0.9, [0.5, 0.5, dw, dh], [0.0; 10]);
        let found = run(&outputs)[0].rect();
        let (width, height) = (
            f64::from(dw).exp() * 16.0 * 2.0,
            f64::from(dh).exp() * 16.0 * 2.0,
        );
        assert!((f64::from(found.width) - width).abs() <= 2.0, "{found:?}");
        assert!((f64::from(found.height) - height).abs() <= 2.0, "{found:?}");
    }

    #[test]
    fn landmarks_come_in_the_subjects_order() {
        // Landmark n is ((kps[2n] + c) s, (kps[2n+1] + r) s) in input pixels,
        // in YuNet's order: right eye, left eye, nose tip, right and left
        // mouth corners.
        let mut outputs = OwnedOutputs::new();
        let kps = [0.0, 0.0, 1.0, 0.0, 0.5, 0.5, 0.0, 1.0, 1.0, 1.0];
        outputs.set_prior((0, 10, 20), 0.9, [0.5, 0.5, 2.0, 2.0], kps);
        let landmarks = run(&outputs)[0].landmarks();
        let point = |x, y| LandmarkPoint { x, y };
        // Stride 8, scale 2: frame = (offset + cell) * 16.
        assert_eq!(landmarks.right_eye, point(160, 320));
        assert_eq!(landmarks.left_eye, point(176, 320));
        assert_eq!(landmarks.nose_tip, point(168, 328));
        assert_eq!(landmarks.mouth_right, point(160, 336));
        assert_eq!(landmarks.mouth_left, point(176, 336));
    }

    #[test]
    fn a_face_scoring_just_above_the_threshold_with_no_track_is_reported() {
        let mut outputs = OwnedOutputs::new();
        outputs.set_prior((1, 5, 5), 0.3001, [0.5, 0.5, 1.0, 1.0], [0.0; 10]);
        outputs.set_prior((1, 20, 5), 0.2999, [0.5, 0.5, 1.0, 1.0], [0.0; 10]);
        let found = run(&outputs);
        assert_eq!(found.len(), 1);
        assert!(found[0].score() >= 0.3);
    }

    /// One face whose input box is `height` pixels high, decoded for a frame
    /// of `frame_height` at `scale`, under the default rule.
    fn reported_at(height: f32, (width, frame_height, scale): (u32, u32, u32)) -> bool {
        let mut outputs = OwnedOutputs::new();
        // Stride 32: height = exp(dh) * 32.
        let dh = (height / 32.0).ln();
        outputs.set_prior((2, 5, 5), 0.9, [0.5, 0.5, 0.0, dh], [0.0; 10]);
        let rule = DetectionRule::default();
        !run_with(&outputs, rule, (width, frame_height, scale))
            .unwrap()
            .is_empty()
    }

    #[test]
    fn a_box_shorter_than_the_size_floor_is_not_reported() {
        // 720p, scale 2: the floor is 32 frame pixels, 16 input pixels.
        assert!(!reported_at(15.9, HD));
        assert!(reported_at(16.1, HD));
    }

    #[test]
    fn size_floor_scales_with_frame_height() {
        // The floor is 32/720 of the frame height: 48 px at 1080p (16 input
        // px at scale 3), 21.3 px at 480p and 16 px at 360p (scale 1).
        assert!(!reported_at(15.9, (1920, 1080, 3)));
        assert!(reported_at(16.1, (1920, 1080, 3)));
        assert!(!reported_at(21.2, (640, 480, 1)));
        assert!(reported_at(21.4, (640, 480, 1)));
        assert!(!reported_at(15.9, (640, 360, 1)));
        assert!(reported_at(16.1, (640, 360, 1)));
    }

    #[test]
    fn size_floor_uses_the_unclamped_height() {
        // A 20 px high box centred on the bottom edge of a 720p frame's
        // picture (input row 360): only 10 input px are inside, but the full
        // 20 pass the 16 px floor, so it is reported, clamped.
        let mut outputs = OwnedOutputs::new();
        let dh = (20.0_f32 / 8.0).ln();
        outputs.set_prior((0, 10, 44), 0.9, [0.5, 1.0, 0.0, dh], [0.0; 10]);
        let found = run_with(&outputs, DetectionRule::default(), HD).unwrap();
        assert_eq!(found.len(), 1);
        let r = found[0].rect();
        assert_eq!(i64::from(r.y) + i64::from(r.height), 720);
        assert!(r.height <= 21, "{r:?}");
    }

    #[test]
    fn a_box_larger_than_the_frame_is_clamped_not_dropped() {
        for logit in [5.0_f32, 80.0, f32::MAX] {
            let mut outputs = OwnedOutputs::new();
            outputs.set_prior((2, 10, 5), 0.9, [0.5, 0.5, logit, logit], [0.0; 10]);
            let found = run(&outputs);
            assert_eq!(found.len(), 1, "logit {logit}");
            assert_eq!(found[0].rect(), rect(0, 0, 1280, 720), "logit {logit}");
        }
    }

    #[test]
    fn a_box_wholly_outside_the_frame_is_dropped() {
        // Input rows below 360 are padding at 720p.
        let mut outputs = OwnedOutputs::new();
        face(&mut outputs, 0, 10, 60);
        assert!(run(&outputs).is_empty());
    }

    #[test]
    fn every_prior_above_threshold_fits_the_buffer() {
        let mut outputs = OwnedOutputs::new();
        for (head, stride) in STRIDES.into_iter().enumerate() {
            let cols = SIDE / stride;
            for prior in 0..cols * cols {
                outputs.set_prior((head, prior % cols, prior / cols), 1.0, [0.5; 4], [0.0; 10]);
            }
        }
        let mut candidates = Vec::with_capacity(PRIORS);
        decode(
            &outputs.view(),
            any_height(),
            (size(1280, 720), 2),
            &mut candidates,
        )
        .unwrap();
        assert_eq!((candidates.len(), candidates.capacity()), (PRIORS, PRIORS));
    }

    #[test]
    fn nms_keeps_two_disjoint_faces() {
        let mut outputs = OwnedOutputs::new();
        face(&mut outputs, 1, 5, 5);
        face(&mut outputs, 1, 20, 5);
        // A weaker box over the first face (IoU about 0.39) is suppressed.
        outputs.set_prior((0, 11, 11), 0.5, [0.5, 0.5, 0.7, 0.7], [0.0; 10]);
        let found = run(&outputs);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].rect(), rect(160, 160, 32, 32));
        assert_eq!(found[1].rect(), rect(640, 160, 32, 32));
    }

    #[test]
    fn nms_keeps_two_faces_overlapping_by_iou_0_25() {
        // An 8x8 box (stride 8, cell (10, 10): input [80, 88)) wholly inside
        // a 16x16 box (stride 16, cell (5, 5): input [80, 96)). Zero size
        // logits give exactly `stride` pixels, so IoU = 64 / 256 = 0.25
        // exactly: two people close together, both covered.
        let mut outputs = OwnedOutputs::new();
        outputs.set_prior((1, 5, 5), 0.9, [0.5, 0.5, 0.0, 0.0], [0.0; 10]);
        outputs.set_prior((0, 10, 10), 0.8, [0.5, 0.5, 0.0, 0.0], [0.0; 10]);
        let found = run(&outputs);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0].rect(), rect(160, 160, 32, 32));
        assert_eq!(found[1].rect(), rect(160, 160, 16, 16));
    }

    #[test]
    fn nms_drops_the_weaker_of_two_boxes_overlapping_by_iou_one_third() {
        // Two 16x16 boxes (stride 16) 8 px apart: [80, 96) from cell (5, 5)
        // at dx 0.5, [88, 104) from cell (6, 5) at dx 0.0, same rows. IoU =
        // 8 * 16 / (512 - 128) = 1/3 exactly, between the 0.3 threshold and
        // 0.5. (0.35 itself cannot be made exact from boxes of 8, 16 or 32
        // px: the union would have to be a multiple of 27.)
        let mut outputs = OwnedOutputs::new();
        outputs.set_prior((1, 5, 5), 0.9, [0.5, 0.5, 0.0, 0.0], [0.0; 10]);
        outputs.set_prior((1, 6, 5), 0.8, [0.0, 0.5, 0.0, 0.0], [0.0; 10]);
        let found = run(&outputs);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rect(), rect(160, 160, 32, 32));
        assert!((found[0].score() - 0.9).abs() < 1e-6);
    }

    /// `count` disjoint 8x8 boxes on the stride-8 grid.
    fn disjoint_faces(count: usize) -> OwnedOutputs {
        let mut outputs = OwnedOutputs::new();
        for i in 0..count {
            face(&mut outputs, 0, i % 80, i / 80);
        }
        outputs
    }

    #[test]
    fn more_than_750_detections_is_a_detect_error() {
        assert_eq!(run(&disjoint_faces(750)).len(), 750);
        assert_eq!(
            run_with(&disjoint_faces(751), any_height(), HD),
            Err(InferenceError::TooManyFaces)
        );
    }

    #[test]
    fn decode_reports_non_finite_outputs_as_a_detect_error() {
        // In each output kind, at a kept prior and at a prior far below the
        // threshold: a check on kept priors only would miss the second.
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for kind in 0..4 {
                for prior in [0, 7] {
                    let mut outputs = OwnedOutputs::new();
                    face(&mut outputs, 0, 0, 0);
                    let target = match kind {
                        0 => &mut outputs.cls[0][prior],
                        1 => &mut outputs.obj[0][prior],
                        2 => &mut outputs.bbox[0][prior * 4 + 2],
                        _ => &mut outputs.kps[0][prior * 10 + 3],
                    };
                    *target = bad;
                    assert_eq!(
                        run_with(&outputs, any_height(), HD),
                        Err(InferenceError::NonFinite),
                        "{bad} in kind {kind} at prior {prior}"
                    );
                }
            }
        }
    }

    #[test]
    fn an_output_of_the_wrong_length_is_a_detect_error() {
        let mut outputs = OwnedOutputs::new();
        outputs.kps[2].pop();
        assert_eq!(
            run_with(&outputs, any_height(), HD),
            Err(InferenceError::WrongLength)
        );
    }

    #[test]
    fn mapped_box_matches_the_input_box_at_each_accepted_scale() {
        // Input box edges (x 80.25 .. 95.75, y 32.25 .. 47.75): the frame
        // box is floor(left * s) .. ceil(right * s).
        let mut outputs = OwnedOutputs::new();
        outputs.set_prior(
            (1, 5, 2),
            0.9,
            [0.5, 0.5, (15.5_f32 / 16.0).ln(), (15.5_f32 / 16.0).ln()],
            [0.0; 10],
        );
        for scale in [1_u32, 2, 3, 6] {
            let found =
                run_with(&outputs, any_height(), (640 * scale, 360 * scale, scale)).unwrap();
            let s = f64::from(scale);
            let (x0, x1) = ((80.25 * s).floor(), (95.75 * s).ceil());
            let (y0, y1) = ((32.25 * s).floor(), (47.75 * s).ceil());
            let expected = rect(x0 as i32, y0 as i32, (x1 - x0) as u32, (y1 - y0) as u32);
            assert_eq!(found[0].rect(), expected, "scale {scale}");
        }
    }

    #[test]
    fn a_rule_out_of_range_is_refused() {
        let rule = |min_score, min_height_of_frame| DetectionRule {
            min_score,
            min_height_of_frame,
        };
        assert!(DetectionRule::default().is_valid());
        assert!(rule(1.0, 0.0).is_valid());
        for (score, height) in [
            (f32::NAN, 0.1),
            (0.0, 0.1),
            (-0.1, 0.1),
            (1.01, 0.1),
            (f32::INFINITY, 0.1),
            (0.3, f32::NAN),
            (0.3, -0.01),
            (0.3, 1.0),
            (0.3, f32::INFINITY),
        ] {
            assert!(!rule(score, height).is_valid(), "{score} {height}");
        }
    }

    #[test]
    fn detection_refuses_a_bad_score_or_an_empty_box() {
        let points = LandmarkPoint { x: 0, y: 0 };
        let landmarks = FaceLandmarks {
            right_eye: points,
            left_eye: points,
            nose_tip: points,
            mouth_right: points,
            mouth_left: points,
        };
        let good = rect(0, 0, 4, 4);
        for bad in [f32::NAN, -0.1, 1.1, f32::INFINITY] {
            assert!(Detection::new(good, bad, landmarks).is_none());
        }
        assert!(Detection::new(rect(0, 0, 0, 4), 0.5, landmarks).is_none());
        assert!(Detection::new(good, 0.5, landmarks).is_some());
    }

    /// One face anywhere on the stride-16 grid, logits from tiny to
    /// overflowing.
    fn any_face() -> impl Strategy<Value = (usize, usize, [f32; 4])> {
        let logit = || prop_oneof![-3.0_f32..3.0, 79.0_f32..81.0];
        let bbox = (-2.0_f32..2.0, -2.0_f32..2.0, logit(), logit())
            .prop_map(|(dx, dy, dw, dh)| [dx, dy, dw, dh]);
        (0..40_usize, 0..40_usize, bbox)
    }

    /// Up to eight such faces.
    fn any_faces() -> impl Strategy<Value = Vec<(usize, usize, [f32; 4])>> {
        prop::collection::vec(any_face(), 1..8)
    }

    /// Whether the face's model box, worked out here from YuNet's formulas
    /// rather than by the decoder, has any area inside the frame.
    fn visible(
        &(column, row, bbox): &(usize, usize, [f32; 4]),
        (w, h, s): (u32, u32, u32),
    ) -> bool {
        let [dx, dy, dw, dh] = bbox.map(f64::from);
        let scale = 16.0 * f64::from(s);
        let (cx, cy) = ((column as f64 + dx) * scale, (row as f64 + dy) * scale);
        let (half_w, half_h) = (dw.exp() * scale / 2.0, dh.exp() * scale / 2.0);
        cx + half_w > 0.0
            && cx - half_w < f64::from(w)
            && cy + half_h > 0.0
            && cy - half_h < f64::from(h)
    }

    fn any_scale() -> impl Strategy<Value = (u32, u32, u32)> {
        prop_oneof![
            Just((1280_u32, 720_u32, 2_u32)),
            Just((1920, 1080, 3)),
            Just((640, 480, 1)),
            Just((640, 360, 1)),
        ]
    }

    fn outputs_with(faces: &[(usize, usize, [f32; 4])]) -> OwnedOutputs {
        let mut outputs = OwnedOutputs::new();
        for (i, (column, row, bbox)) in faces.iter().enumerate() {
            let score = 0.5 + 0.05 * i as f32;
            outputs.set_prior((1, *column, *row), score, *bbox, [0.0; 10]);
        }
        outputs
    }

    fn candidates_of(outputs: &OwnedOutputs, geometry: (u32, u32, u32)) -> Vec<Candidate> {
        let mut candidates = Vec::new();
        let (w, h, s) = geometry;
        decode(
            &outputs.view(),
            any_height(),
            (size(w, h), s),
            &mut candidates,
        )
        .unwrap();
        candidates
    }

    fn iou_of(a: &Candidate, b: &Candidate) -> f64 {
        iou(a.edges, b.edges)
    }

    proptest! {
        #[test]
        fn decoded_boxes_lie_within_the_frame_after_clamping(
            face in any_face(), geometry in any_scale(),
        ) {
            // One face, so NMS cannot remove it: it is reported exactly when
            // some of it is inside the frame.
            let found = run_with(&outputs_with(&[face]), any_height(), geometry).unwrap();
            prop_assert_eq!(found.len(), usize::from(visible(&face, geometry)));
            let (w, h, _) = geometry;
            for d in found {
                let r = d.rect();
                prop_assert!(!r.is_empty() && r.x >= 0 && r.y >= 0);
                prop_assert!(i64::from(r.x) + i64::from(r.width) <= i64::from(w));
                prop_assert!(i64::from(r.y) + i64::from(r.height) <= i64::from(h));
            }
        }

        #[test]
        fn decoded_box_contains_the_model_box_within_the_frame(
            column in 0..40_usize, row in 0..40_usize,
            bbox in [-2.0_f32..2.0, -2.0_f32..2.0, -3.0_f32..3.0, -3.0_f32..3.0],
            geometry in any_scale(),
        ) {
            let outputs = outputs_with(&[(column, row, bbox)]);
            let candidates = candidates_of(&outputs, geometry);
            let found = run_with(&outputs, any_height(), geometry).unwrap();
            let (w, h, s) = geometry;
            let s = f64::from(s);
            let [x0, y0, x1, y1] = candidates[0].edges.map(|e| e * s);
            let visible = [x0.max(0.0), y0.max(0.0), x1.min(f64::from(w)), y1.min(f64::from(h))];
            match found.first() {
                Some(d) => {
                    let r = d.rect();
                    prop_assert!(f64::from(r.x) <= visible[0] && f64::from(r.y) <= visible[1]);
                    prop_assert!(f64::from(r.x) + f64::from(r.width) >= visible[2]);
                    prop_assert!(f64::from(r.y) + f64::from(r.height) >= visible[3]);
                }
                // Dropped only when no pixel of the box is inside the frame.
                None => prop_assert!(visible[2] <= visible[0] || visible[3] <= visible[1]),
            }
        }

        #[test]
        fn nms_output_has_no_pair_above_the_threshold(faces in any_faces()) {
            let mut candidates = candidates_of(&outputs_with(&faces), HD);
            let kept = suppress(&mut candidates).unwrap();
            for (i, a) in candidates[..kept].iter().enumerate() {
                for b in &candidates[i + 1..kept] {
                    prop_assert!(iou_of(a, b) <= NMS_IOU);
                }
            }
        }

        #[test]
        fn nms_never_drops_a_candidate_without_a_kept_box_overlapping_it(faces in any_faces()) {
            let mut candidates = candidates_of(&outputs_with(&faces), HD);
            let kept = suppress(&mut candidates).unwrap();
            let (kept_boxes, dropped) = candidates.split_at(kept);
            for d in dropped {
                prop_assert!(kept_boxes.iter().any(|k| k.score >= d.score && iou_of(k, d) > NMS_IOU));
            }
        }
    }
}
