// SPDX-License-Identifier: GPL-3.0-or-later
//! The detector's pre-processing and decoding, and the landmark crop,
//! without the model, for this crate's tests, benchmarks and allocation
//! test. Built only with the test-only
//! `test-hooks` feature.

use garim_core::{Frame, FrameSize};

use crate::LandmarkCrop;
use crate::decode::{MAX_DETECTIONS, OwnedOutputs, PRIORS, SIDE, decode_faces};
use crate::yunet::{preprocess, scale_for};
use crate::{Detection, DetectionRule};

/// The buffers `YunetDetector::detect` uses around the run, with synthetic
/// model outputs in place of the run.
pub struct Stages {
    tensor: Vec<f32>,
    last_size: Option<FrameSize>,
    outputs: OwnedOutputs,
    candidates: Vec<crate::decode::Candidate>,
    detections: Vec<Detection>,
}

impl Default for Stages {
    fn default() -> Stages {
        Stages::new()
    }
}

impl Stages {
    /// Buffers of the detector's sizes, and outputs in which no prior scores.
    pub fn new() -> Stages {
        Stages {
            tensor: vec![0.0; 3 * SIDE * SIDE],
            last_size: None,
            outputs: OwnedOutputs::new(),
            candidates: Vec::with_capacity(PRIORS),
            detections: Vec::with_capacity(MAX_DETECTIONS),
        }
    }

    /// Pre-processes `frame` as `detect` does. False for a refused size or
    /// a frame that does not fit.
    pub fn preprocess(&mut self, frame: &Frame<'_>) -> bool {
        scale_for(frame.size()).is_some_and(|scale| {
            preprocess(frame, scale, &mut self.tensor, &mut self.last_size).is_ok()
        })
    }

    /// Sets prior (`column`, `row`) of head `head` (0 to 2 for strides 8, 16
    /// and 32) to `score` with box logits `bbox` and zero landmark offsets.
    ///
    /// # Panics
    ///
    /// When the head or cell is out of range.
    pub fn set_prior(
        &mut self,
        (head, column, row): (usize, usize, usize),
        score: f32,
        bbox: [f32; 4],
    ) {
        self.outputs
            .set_prior((head, column, row), score, bbox, [0.0; 10]);
    }

    /// Decodes the synthetic outputs for a frame of `size` under the default
    /// rule, as `detect` does after the run. `None` for a refused size or a
    /// decode error.
    pub fn decode(&mut self, size: FrameSize) -> Option<&[Detection]> {
        let scale = scale_for(size)?;
        decode_faces(
            &self.outputs.view(),
            DetectionRule::default(),
            (size, scale),
            &mut self.candidates,
            &mut self.detections,
        )
        .ok()?;
        Some(&self.detections)
    }
}

/// The number of `f32`s [`landmark_crop`] writes: 256 x 256 pixels, R, G, B.
pub const LANDMARK_INPUT_LEN: usize = 3 * crate::landmarks::SIDE * crate::landmarks::SIDE;

/// Samples `crop` from `frame` into `input` as `Landmarker::landmarks` does
/// before its run. False when `input` is not [`LANDMARK_INPUT_LEN`] long or
/// a row of the frame cannot be read.
pub fn landmark_crop(frame: &Frame<'_>, crop: LandmarkCrop, input: &mut [f32]) -> bool {
    crate::landmarks::crop_into(frame, crop, input).is_ok()
}
