// SPDX-License-Identifier: GPL-3.0-or-later
//! The [`Segment`] seam over `garim_vision::Segmenter`; its factory comes
//! with the model's bundling (ADR-0028).

use garim_core::StageError;

use super::Segment;

impl Segment for garim_vision::Segmenter {
    fn segment(&mut self, input: &[f32], probabilities: &mut [f32]) -> Result<(), StageError> {
        // The inherent method, named by path so no reader takes it for
        // recursion into this trait method.
        garim_vision::Segmenter::run(self, input, probabilities)
    }
}
