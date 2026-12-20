// SPDX-License-Identifier: GPL-3.0-or-later
//! The product's segmenter ([`crate::Segmenter`]) under the names the
//! measuring tool (`garim-app`'s `replay_measure` example) was written
//! against, with load failures as a `StageError` as that tool expects.

use garim_core::{Recovery, Stage, StageError};

pub use crate::segment::{
    SEGMENT_HEIGHT as MATTE_HEIGHT, SEGMENT_INPUT_LEN as MATTE_INPUT_LEN, SEGMENT_LEN as MATTE_LEN,
    SEGMENT_WIDTH as MATTE_WIDTH, segmenter_input as matte_input,
};

use crate::runtime::{OnnxRuntime, Provider};
use crate::{MulticlassSegmenter, Segmenter};

/// [`Segmenter`], or [`MulticlassSegmenter`] on the CPU provider, for the
/// measuring tool.
pub struct MatteRunner(Runner);

enum Runner {
    Landscape(Segmenter),
    Multiclass(MulticlassSegmenter),
}

const SEGMENT_FATAL: StageError = StageError {
    stage: Stage::Segment,
    recovery: Recovery::Fatal,
};

impl MatteRunner {
    /// [`Segmenter::new`].
    ///
    /// # Errors
    ///
    /// `StageError { Segment, Fatal }` for every [`Segmenter::new`] error;
    /// it does not say which.
    pub fn new(runtime: &OnnxRuntime, model: &[u8]) -> Result<MatteRunner, StageError> {
        Segmenter::new(runtime, model)
            .map(|segmenter| MatteRunner(Runner::Landscape(segmenter)))
            .map_err(|_| SEGMENT_FATAL)
    }

    /// [`MulticlassSegmenter::new`] on the CPU provider, not prepared (the
    /// tool measures runs; the first run is counted as it comes).
    ///
    /// # Errors
    ///
    /// `StageError { Segment, Fatal }` for every [`MulticlassSegmenter::new`]
    /// error; it does not say which.
    pub fn new_multiclass(runtime: &OnnxRuntime, model: &[u8]) -> Result<MatteRunner, StageError> {
        MulticlassSegmenter::new(runtime, model, Provider::Cpu)
            .map(|segmenter| MatteRunner(Runner::Multiclass(segmenter)))
            .map_err(|_| SEGMENT_FATAL)
    }

    /// [`Segmenter::run`], or [`MulticlassSegmenter::run`] (person weights),
    /// with the lengths of the runner's kind.
    ///
    /// # Errors
    ///
    /// As the run of the runner's kind.
    pub fn run(&mut self, input: &[f32], matte: &mut [f32]) -> Result<(), StageError> {
        match &mut self.0 {
            Runner::Landscape(segmenter) => segmenter.run(input, matte),
            Runner::Multiclass(segmenter) => segmenter.run(input, matte),
        }
    }
}
