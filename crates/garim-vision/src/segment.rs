// SPDX-License-Identifier: GPL-3.0-or-later
//! The person segmenter of the background effect (ADR-0028): the frame
//! scaled to the model's input ([`segmenter_input`]) and one run of the
//! model ([`Segmenter`]), which gives the probability that each model pixel
//! is the person.
//!
//! It is shaped for one model only, one RGB input of 256 x 144 and one
//! channel of probabilities out; the model check refuses any other. The
//! probabilities live in caller buffers only and are never logged, written
//! or compared. A failed run leaves the caller's buffer untouched and
//! reports `Retry` or `Restart`; what is drawn then is decided where the
//! matte is used (ADR-0028).

use garim_core::{Frame, PixelFormat, Recovery, Stage, StageError};
use ort::memory::Allocator;
use ort::session::{HasSelectedOutputs, OutputSelector, RunOptions, Session};
use ort::value::{Outlet, Tensor, TensorElementType};

use crate::landmarks::sample;
use crate::runtime::{OnnxRuntime, load_session};

/// The model's input and output width, in model pixels.
pub const SEGMENT_WIDTH: usize = 256;
/// The model's input and output height, in model pixels.
pub const SEGMENT_HEIGHT: usize = 144;
/// The number of probabilities [`Segmenter::run`] writes, one per model
/// pixel, row by row.
pub const SEGMENT_LEN: usize = SEGMENT_WIDTH * SEGMENT_HEIGHT;
/// The number of `f32`s [`segmenter_input`] writes: R, G, B in [0, 1] per
/// model pixel, row by row (NHWC).
pub const SEGMENT_INPUT_LEN: usize = 3 * SEGMENT_LEN;

/// Which bundled segmentation model a matte came from, and so its size
/// (ADR-0028, amendment of 2026-12-14). Every size of the background
/// effect's buffers and mattes is read from here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SegmenterKind {
    /// The Selfie Segmenter's landscape file ([`Segmenter`]): 256 x 144,
    /// input in [0, 1].
    Landscape,
    /// The multiclass selfie segmenter ([`crate::MulticlassSegmenter`]):
    /// 256 x 256, input in [-1, 1].
    Multiclass,
}

impl SegmenterKind {
    /// The model's input and output width, in model pixels.
    pub const fn width(self) -> usize {
        256
    }

    /// The model's input and output height, in model pixels.
    pub const fn height(self) -> usize {
        match self {
            SegmenterKind::Landscape => SEGMENT_HEIGHT,
            SegmenterKind::Multiclass => 256,
        }
    }

    /// The number of weights a run of this kind writes, one per model
    /// pixel, row by row.
    #[expect(
        clippy::len_without_is_empty,
        reason = "a model's size, never zero; `len` matches `SEGMENT_LEN`"
    )]
    pub const fn len(self) -> usize {
        self.width() * self.height()
    }

    /// The number of `f32`s [`segmenter_input_for`] writes for this kind:
    /// R, G, B per model pixel, row by row (NHWC).
    pub const fn input_len(self) -> usize {
        3 * self.len()
    }
}

/// The larger kind's [`SegmenterKind::len`]: a buffer of weights this long
/// holds either kind's in its leading part.
pub const SEGMENT_MAX_LEN: usize = SegmenterKind::Multiclass.len();
/// The larger kind's [`SegmenterKind::input_len`]: an input box this long
/// holds either kind's input in its leading part.
pub const SEGMENT_MAX_INPUT_LEN: usize = SegmenterKind::Multiclass.input_len();

const INPUT: &str = "input_1";
const OUTPUT: &str = "segment_back";

/// Fills `input` from the BGRA `frame` for the segmenter: model pixel
/// (i, j) is the bilinear sample of the frame at x = i W / 256,
/// y = j H / 144 (the frame stretched onto the input, corners on corners,
/// as MediaPipe's selfie-segmentation graph feeds it with
/// `keep_aspect_ratio: false`), each channel rounded to 8 bits and scaled
/// to [0, 1], with the landmark crop's sampler. Allocates nothing.
///
/// False when `input` is not [`SEGMENT_INPUT_LEN`] long or a row of the
/// frame cannot be read; `input` then holds no usable picture.
pub fn segmenter_input(frame: &Frame<'_>, input: &mut [f32]) -> bool {
    input.len() == SEGMENT_INPUT_LEN && segmenter_input_for(SegmenterKind::Landscape, frame, input)
}

/// As [`segmenter_input`], for `kind`: model pixel (i, j) is the bilinear
/// sample of the frame at x = i W / `kind.width()`, y = j H /
/// `kind.height()` (corners on corners), each channel rounded to 8 bits,
/// then scaled to [0, 1] (landscape) or to [-1, 1] as `2 v - 1`
/// (multiclass: the file's metadata gives mean and std 127.5). Writes
/// `input[..kind.input_len()]` and nothing past it, so one box of
/// [`SEGMENT_MAX_INPUT_LEN`] serves both kinds. Allocates nothing.
///
/// False when `input` is shorter than `kind.input_len()` or a row of the
/// frame cannot be read; the leading part then holds no usable picture.
pub fn segmenter_input_for(kind: SegmenterKind, frame: &Frame<'_>, input: &mut [f32]) -> bool {
    match frame.format() {
        PixelFormat::Bgra8 => {}
    }
    let Some(input) = input.get_mut(..kind.input_len()) else {
        return false;
    };
    // `v * 1 + 0` is `v` exactly, so the landscape input is unchanged.
    let (scale, offset) = match kind {
        SegmenterKind::Landscape => (1.0, 0.0),
        SegmenterKind::Multiclass => (2.0, -1.0),
    };
    let size = frame.size();
    let (width, height) = (size.width() as f32, size.height() as f32);
    let (columns, rows) = (kind.width() as f32, kind.height() as f32);
    for (j, row) in input.chunks_exact_mut(3 * kind.width()).enumerate() {
        let y = j as f32 * height / rows;
        for (i, rgb) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            match sample(frame, [i as f32 * width / columns, y]) {
                Ok(value) => *rgb = value.map(|v| v * scale + offset),
                Err(_) => return false,
            }
        }
    }
    true
}

/// Why the segmenter could not be built. Each is permanent for the given
/// bytes: retrying the same call cannot help.
#[derive(Debug, thiserror::Error)]
pub enum SegmenterLoadError {
    /// ONNX Runtime refused the bytes (empty, corrupt or truncated), or a
    /// tensor or the run options could not be made.
    #[error("the segmentation model could not be loaded")]
    Session(#[source] ort::Error),
    /// The bytes are a model, but not one with the segmentation model's
    /// input and output.
    #[error("the segmentation model does not have the expected input and output")]
    UnexpectedModel,
}

/// The segmentation model. Owned by one thread; every run takes `&mut self`,
/// as ONNX Runtime's run is not safe to call concurrently.
pub struct Segmenter {
    session: Session,
    /// The one output, pre-allocated once and overwritten by every run.
    run_options: RunOptions<HasSelectedOutputs>,
    /// The input, [1, 144, 256, 3], overwritten by every run.
    input: Tensor<f32>,
    /// Set when the run options could not be reset after a failed run;
    /// every later run fails with `Restart`.
    broken: bool,
    #[cfg(feature = "test-hooks")]
    seams: Seams,
}

/// Seams for this crate's tests, built only with `test-hooks`; the
/// multiclass segmenter has the same.
#[cfg(feature = "test-hooks")]
#[derive(Default)]
pub(crate) struct Seams {
    /// Treat the next reset of the run options as failed.
    pub(crate) fail_next_reset: bool,
    /// Called with `true` just before the run and `false` just after it.
    pub(crate) around_run: Option<fn(bool)>,
}

impl Segmenter {
    /// Loads the model from `model`, the model file's bytes, into a session
    /// of `runtime` (the process's one environment), checks that it has
    /// exactly one input `input_1` (f32, `[n, 144, 256, 3]`) and one output
    /// `segment_back` (f32, `[n, 144, 256, 1]`) with `n` dynamic or 1, and
    /// allocates every buffer a run uses. Called once, not per frame; the
    /// session runs on the calling thread and keeps no reference to the
    /// bytes. The caller checks the bytes against the compiled hash first.
    ///
    /// # Errors
    ///
    /// [`SegmenterLoadError::Session`] when ONNX Runtime refuses the bytes
    /// or a buffer cannot be made, and
    /// [`SegmenterLoadError::UnexpectedModel`] for another model's input or
    /// output. No segmenter exists then; what is drawn without one is
    /// decided where the matte is used (ADR-0028).
    pub fn new(runtime: &OnnxRuntime, model: &[u8]) -> Result<Segmenter, SegmenterLoadError> {
        let session = load_session(runtime, model).map_err(SegmenterLoadError::Session)?;
        if !check_model(&session) {
            return Err(SegmenterLoadError::UnexpectedModel);
        }
        let (input, run_options) = buffers().map_err(SegmenterLoadError::Session)?;
        Ok(Segmenter {
            session,
            run_options,
            input,
            broken: false,
            #[cfg(feature = "test-hooks")]
            seams: Seams::default(),
        })
    }

    /// Runs the model once on `input` ([`SEGMENT_INPUT_LEN`] values, as
    /// [`segmenter_input`] writes them) and writes its [`SEGMENT_LEN`]
    /// probabilities into `probabilities`. Allocates nothing outside `ort`'s
    /// run (ADR-0007). A run that never returns blocks this call; the
    /// caller bounds it.
    ///
    /// # Errors
    ///
    /// Always `stage: Segment`; `probabilities` is then left as it was:
    /// - `Retry` when `input` or `probabilities` has another length, the run
    ///   fails or is terminated, the output is missing or of another
    ///   length, or a value is not finite;
    /// - `Restart` once the run options could not be reset after a failed
    ///   run, and on every run after that: build a new segmenter.
    pub fn run(&mut self, input: &[f32], probabilities: &mut [f32]) -> Result<(), StageError> {
        let retry = segment_error(Recovery::Retry);
        if self.broken {
            return Err(segment_error(Recovery::Restart));
        }
        if input.len() != SEGMENT_INPUT_LEN || probabilities.len() != SEGMENT_LEN {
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
        let values = outputs
            .get(OUTPUT)
            .and_then(|value| value.try_extract_tensor::<f32>().ok())
            .map(|(_, values)| values)
            .filter(|values| values.len() == SEGMENT_LEN && values.iter().all(|v| v.is_finite()))
            .ok_or(retry)?;
        probabilities.copy_from_slice(values);
        Ok(())
    }

    /// The allocation test's hook, called with `true` just before the run
    /// and `false` just after it; `None` outside this crate's tests.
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

pub(crate) fn segment_error(recovery: Recovery) -> StageError {
    StageError {
        stage: Stage::Segment,
        recovery,
    }
}

/// The input tensor and the run options with the output pre-allocated.
fn buffers() -> Result<(Tensor<f32>, RunOptions<HasSelectedOutputs>), ort::Error> {
    let input = Tensor::from_array((
        [1_usize, SEGMENT_HEIGHT, SEGMENT_WIDTH, 3],
        vec![0.0_f32; SEGMENT_INPUT_LEN],
    ))?;
    let selector = OutputSelector::default().preallocate(
        OUTPUT,
        Tensor::<f32>::new(
            &Allocator::default(),
            [1_usize, SEGMENT_HEIGHT, SEGMENT_WIDTH, 1],
        )?,
    );
    Ok((input, RunOptions::new()?.with_outputs(selector)))
}

/// Whether the session declares exactly the segmentation model's one input
/// and one output, with the batch dynamic (-1) or 1.
fn check_model(session: &Session) -> bool {
    let (height, width) = (SEGMENT_HEIGHT as i64, SEGMENT_WIDTH as i64);
    declares(session.inputs(), INPUT, [height, width, 3])
        && declares(session.outputs(), OUTPUT, [height, width, 1])
}

/// Whether `outlets` is exactly one f32 tensor named `name` of shape
/// `[n, dims...]` with the batch `n` dynamic (-1) or 1.
pub(crate) fn declares(outlets: &[Outlet], name: &str, dims: [i64; 3]) -> bool {
    let [outlet] = outlets else { return false };
    let dtype = outlet.dtype();
    let shape = dtype.tensor_shape().map(|s| &**s);
    outlet.name() == name
        && dtype.tensor_type() == Some(TensorElementType::Float32)
        && matches!(shape, Some([-1 | 1, rest @ ..]) if rest == dims)
}
