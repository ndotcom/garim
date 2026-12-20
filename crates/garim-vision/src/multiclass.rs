// SPDX-License-Identifier: GPL-3.0-or-later
//! The multiclass selfie segmenter of the background effect (ADR-0028,
//! amendment of 2026-12-14): one RGB input of 256 x 256 in [-1, 1]
//! ([`crate::segmenter_input_for`]), six logits a pixel out (background,
//! hair, body-skin, face-skin, clothes, others).
//!
//! Where, never who: the six logits are read only to compute ONE number a
//! pixel, the person weight `1 - softmax(logits)[background]`. No class
//! map, per-class value or region leaves this module; the type's only
//! output is that weight. The logits live in `ort`'s pre-allocated output
//! and the weights in the caller's buffer; neither is logged, written or
//! compared. A failed run leaves the caller's buffer untouched and reports
//! `Retry` or `Restart`, as [`crate::Segmenter`] does.

use garim_core::{Recovery, StageError};
use ort::memory::Allocator;
use ort::session::{HasSelectedOutputs, OutputSelector, RunOptions, Session};
use ort::value::Tensor;

use crate::SegmenterLoadError;
use crate::runtime::{OnnxRuntime, Provider, load_session_on};
use crate::segment::{SegmenterKind, declares, segment_error};

/// The model's classes a pixel: background, hair, body-skin, face-skin,
/// clothes, others; background first.
const CLASSES: usize = 6;

const INPUT: &str = "input_29";
const OUTPUT: &str = "Identity";
const KIND: SegmenterKind = SegmenterKind::Multiclass;

/// The multiclass selfie segmenter: one RGB input of 256 x 256 in [-1, 1],
/// six logits a pixel out, of which it gives ONE number a pixel, the person
/// weight; no class map and no per-class value leaves this type. Owned by
/// one thread; every run takes `&mut self`, as ONNX Runtime's run is not
/// safe to call concurrently.
pub struct MulticlassSegmenter {
    session: Session,
    /// The one output, the logits, pre-allocated once and overwritten by
    /// every run.
    run_options: RunOptions<HasSelectedOutputs>,
    /// The input, [1, 256, 256, 3], overwritten by every run.
    input: Tensor<f32>,
    /// Set when the run options could not be reset after a failed run;
    /// every later run fails with `Restart`.
    broken: bool,
    #[cfg(feature = "test-hooks")]
    seams: crate::segment::Seams,
}

impl MulticlassSegmenter {
    /// Loads `model`, the model file's bytes, into a session of `runtime`
    /// on `provider`, checks that it has exactly one input `input_29`
    /// (f32, `[n, 256, 256, 3]`) and one output `Identity` (f32,
    /// `[n, 256, 256, 6]`) with `n` dynamic or 1, and allocates every
    /// buffer a run uses. Called once, not per frame; the session keeps no
    /// reference to the bytes. The caller checks the bytes against the
    /// compiled hash first.
    ///
    /// # Errors
    ///
    /// [`SegmenterLoadError::Session`] when ONNX Runtime refuses the bytes
    /// or a buffer cannot be made, and, with [`Provider::CoreMl`], when the
    /// provider cannot be registered (a library without CoreML), cannot
    /// compile the model, or its cache path is not UTF-8;
    /// [`SegmenterLoadError::UnexpectedModel`] for another model's input or
    /// output. Each is permanent for those bytes and that provider, except
    /// that a CoreML cache entry the runtime cannot use fails too: the
    /// caller removes the entry and may try once more.
    pub fn new(
        runtime: &OnnxRuntime,
        model: &[u8],
        provider: Provider<'_>,
    ) -> Result<MulticlassSegmenter, SegmenterLoadError> {
        let session =
            load_session_on(runtime, model, provider).map_err(SegmenterLoadError::Session)?;
        let side = [KIND.height() as i64, KIND.width() as i64];
        let expected = declares(session.inputs(), INPUT, [side[0], side[1], 3])
            && declares(
                session.outputs(),
                OUTPUT,
                [side[0], side[1], CLASSES as i64],
            );
        if !expected {
            return Err(SegmenterLoadError::UnexpectedModel);
        }
        let (input, run_options) = buffers().map_err(SegmenterLoadError::Session)?;
        Ok(MulticlassSegmenter {
            session,
            run_options,
            input,
            broken: false,
            #[cfg(feature = "test-hooks")]
            seams: crate::segment::Seams::default(),
        })
    }

    /// One run on an input of zeros, its output discarded: the first run of
    /// a session on some providers is far slower than the rest (ADR-0028),
    /// so it is made before the first frame's run. Allocates nothing of
    /// Garim's.
    ///
    /// # Errors
    ///
    /// As [`MulticlassSegmenter::run`]'s for a failed or terminated run.
    pub fn prepare(&mut self) -> Result<(), StageError> {
        if self.broken {
            return Err(segment_error(Recovery::Restart));
        }
        let retry = segment_error(Recovery::Retry);
        let tensor = self
            .input
            .try_extract_tensor_mut::<f32>()
            .map_err(|_| retry)?
            .1;
        tensor.fill(0.0);
        self.run_model(None)
    }

    /// Runs the model once on `input` (`SegmenterKind::Multiclass.input_len()`
    /// values, as [`crate::segmenter_input_for`] writes them) and writes the
    /// `SegmenterKind::Multiclass.len()` person weights, each in [0, 1],
    /// into `person`. Allocates nothing outside `ort`'s run (ADR-0007). A
    /// run that never returns blocks this call; the caller bounds it.
    ///
    /// # Errors
    ///
    /// Always `stage: Segment`; `person` is then left as it was:
    /// - `Retry` when `input` or `person` has another length, the run fails
    ///   or is terminated, the output is missing or of another length, or a
    ///   logit is not finite;
    /// - `Restart` once the run options could not be reset after a failed
    ///   run, and on every run after that: build a new segmenter.
    pub fn run(&mut self, input: &[f32], person: &mut [f32]) -> Result<(), StageError> {
        if self.broken {
            return Err(segment_error(Recovery::Restart));
        }
        let retry = segment_error(Recovery::Retry);
        if input.len() != KIND.input_len() || person.len() != KIND.len() {
            return Err(retry);
        }
        let tensor = self
            .input
            .try_extract_tensor_mut::<f32>()
            .map_err(|_| retry)?
            .1;
        if tensor.len() != input.len() {
            return Err(retry);
        }
        tensor.copy_from_slice(input);
        self.run_model(Some(person))
    }

    /// One run on the input tensor as it stands; the person weights go into
    /// `person` when one is given, and nothing is read otherwise.
    fn run_model(&mut self, person: Option<&mut [f32]>) -> Result<(), StageError> {
        let retry = segment_error(Recovery::Retry);
        let hook = self.around_run();
        hook.iter().for_each(|hook| hook(true));
        let run = self
            .session
            .run_with_options(ort::inputs![&self.input], &self.run_options);
        hook.iter().for_each(|hook| hook(false));
        let outputs = match run {
            Ok(outputs) => outputs,
            Err(_) => {
                // Fields, not a `&mut self` method: `run` still borrows the
                // session.
                #[cfg(feature = "test-hooks")]
                let refused = std::mem::take(&mut self.seams.fail_next_reset);
                #[cfg(not(feature = "test-hooks"))]
                let refused = false;
                if refused || self.run_options.unterminate().is_err() {
                    self.broken = true;
                    return Err(segment_error(Recovery::Restart));
                }
                return Err(retry);
            }
        };
        let Some(person) = person else {
            return Ok(());
        };
        let logits = outputs
            .get(OUTPUT)
            .and_then(|value| value.try_extract_tensor::<f32>().ok())
            .map(|(_, values)| values)
            .ok_or(retry)?;
        if person_weights(logits, person) {
            Ok(())
        } else {
            Err(retry)
        }
    }

    /// The allocation test's hook; `None` outside this crate's tests.
    fn around_run(&self) -> Option<fn(bool)> {
        #[cfg(feature = "test-hooks")]
        return self.seams.around_run;
        #[cfg(not(feature = "test-hooks"))]
        {
            let _ = self;
            None
        }
    }

    /// Makes the next run fail as a terminated run does, for the run-error
    /// tests. The flag is cleared by that failed run.
    ///
    /// # Errors
    ///
    /// When ONNX Runtime cannot set the flag.
    #[cfg(feature = "test-hooks")]
    pub fn terminate_next_run(&self) -> Result<(), ort::Error> {
        self.run_options.terminate()
    }

    /// Makes the next reset of the run options, after a failed run, fail as
    /// if ONNX Runtime refused it, for the broken-segmenter test.
    #[cfg(feature = "test-hooks")]
    pub fn fail_next_reset(&mut self) {
        self.seams.fail_next_reset = true;
    }

    /// Calls `hook(true)` just before every run and `hook(false)` just after
    /// it returns, so the allocation test can count the run apart from the
    /// code around it.
    #[cfg(feature = "test-hooks")]
    pub fn set_around_run(&mut self, hook: fn(bool)) {
        self.seams.around_run = Some(hook);
    }
}

/// The input tensor and the run options with the logits pre-allocated.
fn buffers() -> Result<(Tensor<f32>, RunOptions<HasSelectedOutputs>), ort::Error> {
    let (height, width) = (KIND.height(), KIND.width());
    let input = Tensor::from_array(([1_usize, height, width, 3], vec![0.0_f32; KIND.input_len()]))?;
    let selector = OutputSelector::default().preallocate(
        OUTPUT,
        Tensor::<f32>::new(&Allocator::default(), [1_usize, height, width, CLASSES])?,
    );
    Ok((input, RunOptions::new()?.with_outputs(selector)))
}

/// Writes, for each pixel's six logits, the person weight
/// `1 - softmax(logits)[0]`: how likely the pixel is not background. False,
/// and `person` untouched, when `logits` is not six values per weight or a
/// logit is not finite (checked over all of them first, so no second buffer
/// is needed for "untouched"). The softmax is MediaPipe's stable form: the
/// pixel's maximum is subtracted before `exp`, so the largest term is
/// exactly 1. Allocates nothing.
pub(crate) fn person_weights(logits: &[f32], person: &mut [f32]) -> bool {
    if Some(logits.len()) != person.len().checked_mul(CLASSES)
        || !logits.iter().all(|l| l.is_finite())
    {
        return false;
    }
    for (weight, six) in person.iter_mut().zip(logits.as_chunks::<CLASSES>().0) {
        let max = six.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let total: f32 = six.iter().map(|&l| (l - max).exp()).sum();
        *weight = 1.0 - (six[0] - max).exp() / total;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// A weight no call writes: proof that a refused call left the output.
    const UNTOUCHED: f32 = -7.0;

    fn weight_of(logits: [f32; CLASSES]) -> f32 {
        let mut person = [UNTOUCHED];
        assert!(person_weights(&logits, &mut person), "{logits:?}");
        person[0]
    }

    /// `1 - softmax(logits)[0]` in f64.
    fn reference(logits: [f32; CLASSES]) -> f64 {
        let exp = logits.map(|l| f64::from(l).exp());
        1.0 - exp[0] / exp.iter().sum::<f64>()
    }

    fn log_sum(values: &[f32]) -> f32 {
        values.iter().map(|&v| f64::from(v).exp()).sum::<f64>().ln() as f32
    }

    proptest! {
        #[test]
        fn person_weight_is_one_minus_the_background_probability(
            logits in prop::array::uniform6(-20.0f32..20.0),
        ) {
            let weight = weight_of(logits);
            prop_assert!((0.0..=1.0).contains(&weight), "{weight}");
            let want = reference(logits);
            prop_assert!((f64::from(weight) - want).abs() < 1e-6, "{weight} against {want}");
        }

        #[test]
        fn person_weight_falls_as_the_background_logit_rises(
            logits in prop::array::uniform6(-20.0f32..20.0),
            rise in 0.0f32..10.0,
        ) {
            let mut higher = logits;
            higher[0] += rise;
            prop_assert!(weight_of(higher) <= weight_of(logits));
        }

        /// Invariant 2's arithmetic: the weight depends on the five other
        /// classes only through the sum of their probabilities, so which
        /// class a pixel's other weight falls in changes nothing.
        #[test]
        fn classes_that_differ_with_equal_background_probability_give_the_same_weight(
            background in -10.0f32..10.0,
            rest in Just([-3.0f32, -0.5, 0.25, 1.5, 4.0]).prop_shuffle(),
        ) {
            let given = weight_of([background, rest[0], rest[1], rest[2], rest[3], rest[4]]);
            let even = log_sum(&rest) - 5.0f32.ln();
            let spread = weight_of([background, even, even, even, even, even]);
            let one = log_sum(&rest);
            let gathered = weight_of([background, one, -80.0, -80.0, -80.0, -80.0]);
            prop_assert!((given - spread).abs() < 1e-6, "{given} against {spread}");
            prop_assert!((given - gathered).abs() < 1e-6, "{given} against {gathered}");
        }
    }

    #[test]
    fn person_weight_is_half_when_background_equals_the_log_sum_of_the_rest() {
        let rest = [0.3, -1.2, 2.0, 0.5, -0.7];
        let weight = weight_of([log_sum(&rest), rest[0], rest[1], rest[2], rest[3], rest[4]]);
        assert!((weight - 0.5).abs() < 1e-6, "{weight}");
    }

    /// The largest finite logits do not overflow `exp` (the row's maximum
    /// is subtracted first), equal logits split evenly, and a negative zero
    /// is a finite logit.
    #[test]
    fn person_weight_is_finite_at_the_extremes() {
        assert_eq!(weight_of([f32::MAX, -f32::MAX, 0.0, 0.0, 0.0, 0.0]), 0.0);
        assert_eq!(weight_of([-f32::MAX, f32::MAX, 0.0, 0.0, 0.0, 0.0]), 1.0);
        let even = weight_of([0.7; CLASSES]);
        assert!((even - 5.0 / 6.0).abs() < 1e-6, "{even}");
        let zero = weight_of([-0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert!((zero - 5.0 / 6.0).abs() < 1e-6, "{zero}");
    }

    #[test]
    fn a_non_finite_logit_is_refused_and_leaves_the_output() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for at in [0, 5, 6, 11] {
                let mut logits = [0.5f32; 2 * CLASSES];
                logits[at] = bad;
                let mut person = [UNTOUCHED; 2];
                assert!(!person_weights(&logits, &mut person), "{bad} at {at}");
                assert_eq!(person, [UNTOUCHED; 2], "{bad} at {at}");
            }
        }
    }

    #[test]
    fn a_wrong_length_is_refused() {
        let logits = [0.5f32; 4 * CLASSES];
        for (logit_len, person_len) in [(17, 3), (19, 3), (18, 2), (18, 4), (0, 1)] {
            let mut person = vec![UNTOUCHED; person_len];
            assert!(
                !person_weights(&logits[..logit_len], &mut person),
                "{logit_len} logits, {person_len} weights"
            );
            assert!(person.iter().all(|&w| w == UNTOUCHED));
        }
        let mut person = [UNTOUCHED; 3];
        assert!(
            person_weights(&logits[..18], &mut person),
            "the right lengths"
        );
    }
}
