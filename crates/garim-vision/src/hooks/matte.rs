// SPDX-License-Identifier: GPL-3.0-or-later
//! The product's segmenter ([`crate::Segmenter`]) under the names the
//! measuring tool (`garim-app`'s `replay_measure` example) was written
//! against, with load failures as a `StageError` as that tool expects.

use garim_core::{Recovery, Stage, StageError};

pub use crate::segment::{
    SEGMENT_HEIGHT as MATTE_HEIGHT, SEGMENT_INPUT_LEN as MATTE_INPUT_LEN, SEGMENT_LEN as MATTE_LEN,
    SEGMENT_WIDTH as MATTE_WIDTH, segmenter_input as matte_input,
};

use crate::Segmenter;
use crate::runtime::OnnxRuntime;

/// [`Segmenter`] for the measuring tool.
pub struct MatteRunner(Segmenter);

impl MatteRunner {
    /// [`Segmenter::new`].
    ///
    /// # Errors
    ///
    /// `StageError { Segment, Fatal }` for every [`Segmenter::new`] error;
    /// it does not say which.
    pub fn new(runtime: &OnnxRuntime, model: &[u8]) -> Result<MatteRunner, StageError> {
        Segmenter::new(runtime, model)
            .map(MatteRunner)
            .map_err(|_| StageError {
                stage: Stage::Segment,
                recovery: Recovery::Fatal,
            })
    }

    /// [`Segmenter::run`].
    ///
    /// # Errors
    ///
    /// As [`Segmenter::run`].
    pub fn run(&mut self, input: &[f32], matte: &mut [f32]) -> Result<(), StageError> {
        self.0.run(input, matte)
    }
}
