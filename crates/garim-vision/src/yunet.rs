// SPDX-License-Identifier: GPL-3.0-or-later
//! The YuNet face detector: one ONNX Runtime session over the bundled
//! `face_detection_yunet_2023mar.onnx`, its input made from a BGRA frame, and
//! its outputs decoded into [`Detection`]s.
//!
//! Pre-processing follows the model's own OpenCV wrapper (`face_detect.cpp`
//! L265 and `blobFromImage`'s defaults; obs-detect's `static_resize`): the
//! picture placed top-left, zero padding, raw 0..255 values, planes in B, G,
//! R order (NCHW), no normalisation. The frame is reduced by averaging
//! whole-number `s` by `s` blocks, which is area averaging, what OpenCV
//! recommends for shrinking (`imgproc.hpp` L2449); only sizes measured with
//! drawn faces are accepted (see [`YunetDetector::accepts`]).
//!
//! Allocation: everything is allocated in [`YunetDetector::new`]. Inside the
//! run `ort` allocates four times and reallocates twice per call on the Rust
//! heap (its output bookkeeping for twelve outputs; `tests/alloc.rs` pins the
//! count) and ONNX Runtime allocates in C++; both are
//! the exception `rust.md` names (ADR-0007). Garim's code around the run
//! allocates nothing on the success path.

use garim_core::{Frame, FrameSize, Recovery, Stage, StageError};
use ort::memory::Allocator;
use ort::session::{HasSelectedOutputs, OutputSelector, RunOptions, Session, SessionOutputs};
use ort::value::{Outlet, Tensor, TensorElementType};

use crate::Detection;
use crate::decode::{
    Candidate, DetectionRule, InferenceError, MAX_DETECTIONS, ModelOutputs, PRIORS, SIDE,
    decode_faces,
};
use crate::runtime::OnnxRuntime;

/// The model's one input.
const INPUT: &str = "input";
/// The model's twelve outputs in the order [`ModelOutputs`] takes them: for
/// strides 8, 16 and 32, one row per prior (6400, 1600 and 400).
const OUTPUTS: [(&str, [usize; 3]); 12] = [
    ("cls_8", [1, 6400, 1]),
    ("cls_16", [1, 1600, 1]),
    ("cls_32", [1, 400, 1]),
    ("obj_8", [1, 6400, 1]),
    ("obj_16", [1, 1600, 1]),
    ("obj_32", [1, 400, 1]),
    ("bbox_8", [1, 6400, 4]),
    ("bbox_16", [1, 1600, 4]),
    ("bbox_32", [1, 400, 4]),
    ("kps_8", [1, 6400, 10]),
    ("kps_16", [1, 1600, 10]),
    ("kps_32", [1, 400, 10]),
];

/// Frame sizes the detector accepts, each with its whole-number scale
/// `s = max(ceil(w / 640), ceil(h / 640))`, which divides both sides. Only
/// sizes measured against YuNet with the drawn faces of this crate's tests
/// are listed (scores 0.59 to 0.94, every face above the default rule, and no
/// false box under it on the textured background); another size, such as
/// 2560x1440 or 1366x768, is added only with the same measurement.
const ACCEPTED: [(u32, u32, u32); 4] = [
    (1280, 720, 2),
    (1920, 1080, 3),
    (640, 480, 1),
    (640, 360, 1),
];

/// Why the detector could not be built. Each is permanent for the given
/// model bytes and rule: retrying the same call cannot help.
#[derive(Debug, thiserror::Error)]
pub enum DetectorLoadError {
    /// A rule value is not finite or out of range (see [`DetectionRule`]).
    #[error("the detection rule is out of range")]
    InvalidRule,
    /// ONNX Runtime refused the bytes (empty, corrupt or truncated), or a
    /// tensor or the run options could not be made.
    #[error("ONNX Runtime could not load the detector")]
    Session(#[source] ort::Error),
    /// The bytes are a model, but not one with YuNet 2023mar's input and
    /// outputs.
    #[error("the model's inputs or outputs are not YuNet 2023mar's: {detail}")]
    UnexpectedModel {
        /// What did not match.
        detail: String,
    },
}

/// The face detector. Owned by the inference thread; [`YunetDetector::detect`]
/// takes `&mut self`, as ONNX Runtime's run is not safe to call concurrently.
pub struct YunetDetector {
    session: Session,
    /// The twelve outputs, pre-allocated once and overwritten by every run.
    run_options: RunOptions<HasSelectedOutputs>,
    input: Tensor<f32>,
    /// The size of the last frame written into `input`; a new size re-zeroes
    /// the padding.
    last_size: Option<FrameSize>,
    rule: DetectionRule,
    candidates: Vec<Candidate>,
    detections: Vec<Detection>,
    /// Set when the run options could not be reset after a failed run; every
    /// later call fails with `Restart`.
    broken: bool,
    /// Why the last frame failed, if it did; a failure is logged only when
    /// its reason differs from this.
    last_failure: Option<InferenceError>,
    #[cfg(feature = "test-hooks")]
    seams: Seams,
}

/// Seams for this crate's tests, built only with `test-hooks`.
#[cfg(feature = "test-hooks")]
#[derive(Default)]
struct Seams {
    /// Treat the next reset of the run options as failed.
    fail_next_reset: bool,
    /// Called with `true` just before the run and `false` just after it.
    around_run: Option<fn(bool)>,
}

impl YunetDetector {
    /// The most faces [`YunetDetector::detect`] reports; more is an error.
    pub const MAX_DETECTIONS: usize = MAX_DETECTIONS;

    /// Loads the model from `model`, the model file's bytes, into a session
    /// of `runtime`, checks that its input and outputs are YuNet 2023mar's,
    /// and allocates every buffer `detect` uses. Called once, not per frame.
    /// The session runs on the calling thread (one intra-op thread, no
    /// spinning). It takes bytes rather than a path so that a caller that
    /// checks the file's digest loads exactly the bytes it checked
    /// (ADR-0019); the session keeps no reference to them.
    ///
    /// # Errors
    ///
    /// [`DetectorLoadError::InvalidRule`] for a rule out of range (checked
    /// first), [`DetectorLoadError::Session`] when ONNX Runtime refuses the
    /// bytes or a buffer cannot be made, and
    /// [`DetectorLoadError::UnexpectedModel`] for another model's inputs or
    /// outputs. The caller keeps the neutral frame and tells the user.
    pub fn new(
        runtime: &OnnxRuntime,
        model: &[u8],
        rule: DetectionRule,
    ) -> Result<YunetDetector, DetectorLoadError> {
        if !rule.is_valid() {
            return Err(DetectorLoadError::InvalidRule);
        }
        let session = load_session(runtime, model).map_err(DetectorLoadError::Session)?;
        check_model(&session).map_err(|detail| DetectorLoadError::UnexpectedModel { detail })?;
        let (input, run_options) = buffers().map_err(DetectorLoadError::Session)?;
        Ok(YunetDetector {
            session,
            run_options,
            input,
            last_size: None,
            rule,
            candidates: Vec::with_capacity(PRIORS),
            detections: Vec::with_capacity(MAX_DETECTIONS),
            broken: false,
            last_failure: None,
            #[cfg(feature = "test-hooks")]
            seams: Seams::default(),
        })
    }

    /// Whether [`YunetDetector::detect`] accepts frames of `size`: 1280x720,
    /// 1920x1080, 640x480 and 640x360. The capture side can check an output
    /// size with this before a generation starts.
    pub fn accepts(size: FrameSize) -> bool {
        scale_for(size).is_some()
    }

    /// The faces in `frame`, in frame pixels, under the rule given to
    /// [`YunetDetector::new`]. An empty list means the model ran on this
    /// frame, every output was finite, and no face passed the rule; a
    /// failure is always an error, never a shorter list. The detector stays
    /// usable after an error with `Retry`.
    ///
    /// # Errors
    ///
    /// Always `stage: Detect`, and the caller sends the neutral frame:
    /// - `Fatal` for a frame size [`YunetDetector::accepts`] refuses, on every
    ///   call, before any work and without changing any state;
    /// - `Retry` when the run fails or is terminated, an output is missing,
    ///   has the wrong length or holds a non-finite value, or more than
    ///   [`YunetDetector::MAX_DETECTIONS`] faces are found;
    /// - `Restart` once the run options could not be reset after a failed
    ///   run, and on every call after that: build a new detector.
    ///
    /// A run that never returns blocks this call, and nothing here can end
    /// it: ONNX Runtime's terminate flag is only checked between kernels.
    /// The caller bounds it, keeping the neutral frame meanwhile.
    pub fn detect(&mut self, frame: &Frame<'_>) -> Result<&[Detection], StageError> {
        if self.broken {
            return Err(detect_error(Recovery::Restart));
        }
        let Some(scale) = scale_for(frame.size()) else {
            return Err(detect_error(Recovery::Fatal));
        };
        self.candidates.clear();
        self.detections.clear();
        let tensor = self
            .input
            .try_extract_tensor_mut::<f32>()
            .map_err(|_| detect_error(Recovery::Retry))?
            .1;
        preprocess(frame, scale, tensor, &mut self.last_size)
            .map_err(|r| fail_frame(&mut self.last_failure, r))?;
        #[cfg(feature = "test-hooks")]
        if let Some(hook) = self.seams.around_run {
            hook(true);
        }
        let run = self
            .session
            .run_with_options(ort::inputs![&self.input], &self.run_options);
        #[cfg(feature = "test-hooks")]
        if let Some(hook) = self.seams.around_run {
            hook(false);
        }
        let outputs = match run {
            Ok(outputs) => outputs,
            Err(error) => {
                // Fields, not a `&mut self` method: `run` still borrows the
                // session.
                #[cfg(feature = "test-hooks")]
                let refused = std::mem::take(&mut self.seams.fail_next_reset);
                #[cfg(not(feature = "test-hooks"))]
                let refused = false;
                let state = (&mut self.broken, &mut self.last_failure);
                return Err(failed_run(&error, refused, &self.run_options, state));
            }
        };
        let last = &mut self.last_failure;
        let model = model_outputs(&outputs).map_err(|r| fail_frame(last, r))?;
        decode_faces(
            &model,
            self.rule,
            (frame.size(), scale),
            &mut self.candidates,
            &mut self.detections,
        )
        .map_err(|r| fail_frame(last, r))?;
        *last = None;
        Ok(&self.detections)
    }

    /// Makes the next reset of the run options, after a failed run, fail as
    /// if ONNX Runtime refused it, for the broken-detector test.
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

    /// Makes the next run fail as a terminated run does, for the run-error
    /// test. The flag is cleared by that failed run.
    ///
    /// # Errors
    ///
    /// When ONNX Runtime cannot set the flag.
    #[cfg(feature = "test-hooks")]
    pub fn terminate_next_run(&self) -> Result<(), ort::Error> {
        self.run_options.terminate()
    }
}

fn detect_error(recovery: Recovery) -> StageError {
    StageError {
        stage: Stage::Detect,
        recovery,
    }
}

/// Records `reason` as the latest failure and says whether it differs from
/// the one before, so a fault that lasts logs once instead of at the frame
/// rate. A frame that succeeds clears `last`.
fn is_new_failure(last: &mut Option<InferenceError>, reason: InferenceError) -> bool {
    last.replace(reason) != Some(reason)
}

/// Logs why a frame failed (a reason, never a value) when the reason is new,
/// and returns `Retry`.
fn fail_frame(last: &mut Option<InferenceError>, reason: InferenceError) -> StageError {
    if is_new_failure(last, reason) {
        tracing::warn!(?reason, "the face detector failed a frame");
    }
    detect_error(Recovery::Retry)
}

/// The error for a run that failed. `Retry` when the terminate flag could be
/// cleared; otherwise the flag may still be set and fail every later run, so
/// the detector is `broken` from this call on and the answer is `Restart`.
fn failed_run(
    error: &ort::Error,
    reset_refused: bool,
    run_options: &RunOptions<HasSelectedOutputs>,
    (broken, last_failure): (&mut bool, &mut Option<InferenceError>),
) -> StageError {
    if is_new_failure(last_failure, InferenceError::RunFailed) {
        tracing::warn!(%error, "the face detector's run failed");
    }
    if reset_refused || run_options.unterminate().is_err() {
        *broken = true;
        return detect_error(Recovery::Restart);
    }
    detect_error(Recovery::Retry)
}

/// The twelve outputs of a run as `f32` slices. `get` returns `None` for a
/// missing name where indexing would panic; neither allocates.
fn model_outputs<'a>(outputs: &'a SessionOutputs<'_>) -> Result<ModelOutputs<'a>, InferenceError> {
    let mut slices: [&[f32]; 12] = [&[]; 12];
    for (slice, (name, _)) in slices.iter_mut().zip(OUTPUTS) {
        *slice = outputs
            .get(name)
            .and_then(|value| value.try_extract_tensor::<f32>().ok())
            .ok_or(InferenceError::WrongLength)?
            .1;
    }
    let [c8, c16, c32, o8, o16, o32, b8, b16, b32, k8, k16, k32] = slices;
    Ok(ModelOutputs {
        cls: [c8, c16, c32],
        obj: [o8, o16, o32],
        bbox: [b8, b16, b32],
        kps: [k8, k16, k32],
    })
}

/// The whole-number scale for an accepted size.
pub(crate) fn scale_for(size: FrameSize) -> Option<u32> {
    ACCEPTED
        .iter()
        .find(|(w, h, _)| (*w, *h) == (size.width(), size.height()))
        .map(|(_, _, s)| *s)
}

/// A session over the model bytes `model` that runs on the calling thread:
/// one intra-op thread, no spinning. `commit_from_memory` rather than
/// `commit_from_memory_directly`: the session must not borrow `model`.
fn load_session(runtime: &OnnxRuntime, model: &[u8]) -> Result<Session, ort::Error> {
    Session::builder(runtime.environment())?
        .with_intra_threads(1)?
        .with_intra_op_spinning(false)?
        .commit_from_memory(model)
}

/// The input tensor and the run options with the twelve outputs
/// pre-allocated.
fn buffers() -> Result<(Tensor<f32>, RunOptions<HasSelectedOutputs>), ort::Error> {
    let input = Tensor::from_array(([1_usize, 3, SIDE, SIDE], vec![0.0_f32; 3 * SIDE * SIDE]))?;
    let mut selector = OutputSelector::default();
    for (name, shape) in OUTPUTS {
        selector = selector.preallocate(name, Tensor::<f32>::new(&Allocator::default(), shape)?);
    }
    Ok((input, RunOptions::new()?.with_outputs(selector)))
}

/// One input or output as the session declares it: name, whether its
/// elements are `f32`, and its shape (`None` for a non-tensor).
type Declared<'a> = (&'a str, bool, Option<&'a [i64]>);

/// Checks the session's declared input and outputs against YuNet 2023mar's.
fn check_model(session: &Session) -> Result<(), String> {
    fn declare(outlet: &Outlet) -> Declared<'_> {
        let dtype = outlet.dtype();
        let is_f32 = dtype.tensor_type() == Some(TensorElementType::Float32);
        (outlet.name(), is_f32, dtype.tensor_shape().map(|s| &**s))
    }
    let inputs: Vec<_> = session.inputs().iter().map(declare).collect();
    let outputs: Vec<_> = session.outputs().iter().map(declare).collect();
    check_io(&inputs, &outputs)
}

/// Exactly one `f32` input named `input` of shape `[1, 3, 640, 640]`, and
/// exactly the twelve `f32` outputs of [`OUTPUTS`], in any order, with their
/// shapes. Returns what differs.
fn check_io(inputs: &[Declared<'_>], outputs: &[Declared<'_>]) -> Result<(), String> {
    let side = SIDE as i64;
    let input_shape = [1, 3, side, side];
    let is_input = |(name, is_f32, shape): &Declared<'_>| {
        *name == INPUT && *is_f32 && *shape == Some(&input_shape[..])
    };
    if !matches!(inputs, [only] if is_input(only)) {
        return Err(format!(
            "expected one f32 input `{INPUT}` of shape {input_shape:?}"
        ));
    }
    if outputs.len() != OUTPUTS.len() {
        return Err(format!(
            "expected {} outputs, found {}",
            OUTPUTS.len(),
            outputs.len()
        ));
    }
    for (name, shape) in OUTPUTS {
        let matches = |(found, is_f32, dims): &&Declared<'_>| {
            *found == name
                && *is_f32
                && dims.is_some_and(|d| d.iter().copied().eq(shape.map(|n| n as i64)))
        };
        if !outputs.iter().any(|o| matches(&o)) {
            return Err(format!("no f32 output `{name}` of shape {shape:?}"));
        }
    }
    Ok(())
}

/// Writes `frame` into the input `tensor`, reduced by `scale`. Each input
/// pixel is the mean of one `scale` by `scale` block of the frame, summed in
/// integers; the picture sits top-left and the rest is 0. The whole tensor is
/// zeroed only when the frame size differs from `last_size`; the picture
/// region is rewritten on every call.
pub(crate) fn preprocess(
    frame: &Frame<'_>,
    scale: u32,
    tensor: &mut [f32],
    last_size: &mut Option<FrameSize>,
) -> Result<(), InferenceError> {
    let size = frame.size();
    let s = scale as usize;
    let (columns, rows) = (
        size.width() as usize / s.max(1),
        size.height() as usize / s.max(1),
    );
    if s == 0 || columns > SIDE || rows > SIDE || tensor.len() != 3 * SIDE * SIDE {
        return Err(InferenceError::FrameLayout);
    }
    if *last_size != Some(size) {
        tensor.fill(0.0);
        *last_size = Some(size);
    }
    let (blue, rest) = tensor.split_at_mut(SIDE * SIDE);
    let (green, red) = rest.split_at_mut(SIDE * SIDE);
    // Block sums per input column, in integers: at most 36 x 255 at scale 6.
    let mut sums = [[0_u32; 3]; SIDE];
    let area = (s * s) as f32;
    for y in 0..rows {
        let sums = &mut sums[..columns];
        sum_block_row(frame, y, s, sums)?;
        let start = y * SIDE;
        let planes = blue[start..start + columns]
            .iter_mut()
            .zip(&mut green[start..start + columns])
            .zip(&mut red[start..start + columns]);
        for (((b, g), r), sum) in planes.zip(sums.iter()) {
            *b = sum[0] as f32 / area;
            *g = sum[1] as f32 / area;
            *r = sum[2] as f32 / area;
        }
    }
    Ok(())
}

/// The B, G, R sums of every `s` by `s` block in block row `y` of `frame`,
/// one per entry of `sums`.
fn sum_block_row(
    frame: &Frame<'_>,
    y: usize,
    s: usize,
    sums: &mut [[u32; 3]],
) -> Result<(), InferenceError> {
    sums.fill([0; 3]);
    for source_row in y * s..(y + 1) * s {
        let row = u32::try_from(source_row)
            .ok()
            .and_then(|r| frame.row(r))
            .ok_or(InferenceError::FrameLayout)?;
        add_blocks(row, s, sums);
    }
    Ok(())
}

/// Adds each `s`-pixel run of the BGRA `row` to its block's B, G, R sums;
/// alpha is dropped.
fn add_blocks(row: &[u8], s: usize, sums: &mut [[u32; 3]]) {
    for (block, sum) in row.chunks_exact(4 * s).zip(sums.iter_mut()) {
        for pixel in block.as_chunks::<4>().0 {
            sum[0] += u32::from(pixel[0]);
            sum[1] += u32::from(pixel[1]);
            sum[2] += u32::from(pixel[2]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use garim_core::test_support::fixed_generation;
    use garim_core::{CaptureTime, FrameBuffer, PixelFormat};
    use std::time::Duration;

    const PLANE: usize = SIDE * SIDE;

    fn size(width: u32, height: u32) -> FrameSize {
        FrameSize::new(width, height).unwrap()
    }

    /// A BGRA frame whose pixel (x, y) is `pixel(x, y)`, with stride padding
    /// filled with 0xEE so a read past the row shows.
    fn frame_of(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> FrameBuffer {
        let stride = 4 * width as usize + 8;
        let mut buffer =
            FrameBuffer::with_strides(PixelFormat::Bgra8, size(width, height), stride).unwrap();
        let mut view = buffer.frame_mut();
        let (bytes, _) = view.plane_mut();
        bytes.fill(0xEE);
        for y in 0..height {
            for x in 0..width {
                let at = y as usize * stride + 4 * x as usize;
                let [b, g, r] = pixel(x, y);
                bytes[at..at + 4].copy_from_slice(&[b, g, r, 0xFF]);
            }
        }
        buffer
    }

    fn view(buffer: &FrameBuffer) -> Frame<'_> {
        buffer.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(Duration::ZERO),
        )
    }

    fn run(buffer: &FrameBuffer, scale: u32, tensor: &mut [f32], last: &mut Option<FrameSize>) {
        preprocess(&view(buffer), scale, tensor, last).unwrap();
    }

    fn fresh_tensor() -> Vec<f32> {
        vec![f32::NAN; 3 * PLANE]
    }

    #[test]
    fn preprocess_puts_blue_in_plane_0_green_in_1_red_in_2() {
        let buffer = frame_of(64, 36, |_, _| [10, 20, 30]);
        let mut tensor = fresh_tensor();
        run(&buffer, 1, &mut tensor, &mut None);
        for (plane, value) in [10.0, 20.0, 30.0].into_iter().enumerate() {
            for y in 0..36 {
                for x in 0..64 {
                    assert_eq!(
                        tensor[plane * PLANE + y * SIDE + x],
                        value,
                        "plane {plane} ({x}, {y})"
                    );
                }
            }
        }
    }

    #[test]
    fn preprocess_keeps_rows_and_columns_in_place() {
        // B encodes the column, G the row: an x/y swap or an NHWC write
        // puts a wrong value in some cell.
        let buffer = frame_of(200, 150, |x, y| [x as u8, y as u8, 7]);
        let mut tensor = fresh_tensor();
        run(&buffer, 1, &mut tensor, &mut None);
        for y in 0..150 {
            for x in 0..200 {
                let cell = y * SIDE + x;
                assert_eq!(tensor[cell], x as f32);
                assert_eq!(tensor[PLANE + cell], y as f32);
                assert_eq!(tensor[2 * PLANE + cell], 7.0);
            }
        }
    }

    #[test]
    fn block_average_maps_every_source_pixel_once() {
        // Each input cell must be the mean of exactly its own s x s block:
        // the frame's value (3x + 5y + 1) mod 251 makes every block's mean
        // distinct from its neighbours'.
        let value = |x: u32, y: u32| ((3 * x + 5 * y + 1) % 251) as u8;
        for scale in [1_u32, 2, 3] {
            let (w, h) = (60 * scale, 30 * scale);
            let buffer = frame_of(w, h, |x, y| [value(x, y), 0, 0]);
            let mut tensor = fresh_tensor();
            run(&buffer, scale, &mut tensor, &mut None);
            for y in 0..30 {
                for x in 0..60 {
                    let mut sum = 0_u32;
                    for dy in 0..scale {
                        for dx in 0..scale {
                            sum += u32::from(value(x * scale + dx, y * scale + dy));
                        }
                    }
                    let mean = sum as f32 / (scale * scale) as f32;
                    assert_eq!(
                        tensor[y as usize * SIDE + x as usize],
                        mean,
                        "scale {scale} ({x}, {y})"
                    );
                }
            }
        }
    }

    /// Whether every tensor cell outside the `w` by `h` region is 0.
    fn padding_is_zero(tensor: &[f32], w: usize, h: usize) -> bool {
        (0..3 * PLANE).all(|i| {
            let (x, y) = (i % SIDE, (i % PLANE) / SIDE);
            x < w && y < h || tensor[i] == 0.0
        })
    }

    #[test]
    fn preprocess_letterboxes_top_left_with_zero_padding() {
        let mut tensor = fresh_tensor();
        let mut last = None;
        for (w, h) in [(1280_u32, 720_u32), (1920, 1080), (640, 480)] {
            let buffer = frame_of(w, h, |_, _| [200, 200, 200]);
            let scale = scale_for(size(w, h)).unwrap();
            run(&buffer, scale, &mut tensor, &mut last);
            let (rw, rh) = ((w / scale) as usize, (h / scale) as usize);
            assert!(padding_is_zero(&tensor, rw, rh), "{w}x{h}");
            assert_eq!(tensor[(rh - 1) * SIDE + rw - 1], 200.0, "{w}x{h}");
        }
        // 640x480 then 640x360: rows 360..480 held picture and must be
        // zeroed again.
        let buffer = frame_of(640, 360, |_, _| [200, 200, 200]);
        run(&buffer, 1, &mut tensor, &mut last);
        assert!(padding_is_zero(&tensor, 640, 360));
    }

    #[test]
    fn preprocess_refuses_a_frame_that_does_not_fit_the_input() {
        let buffer = frame_of(642, 10, |_, _| [0, 0, 0]);
        let mut tensor = fresh_tensor();
        let frame = view(&buffer);
        assert_eq!(
            preprocess(&frame, 1, &mut tensor, &mut None),
            Err(InferenceError::FrameLayout)
        );
        assert_eq!(
            preprocess(&frame, 1, &mut tensor[1..], &mut None),
            Err(InferenceError::FrameLayout)
        );
    }

    #[test]
    fn accepts_only_the_measured_sizes() {
        for (w, h) in [(1280, 720), (1920, 1080), (640, 480), (640, 360)] {
            assert!(YunetDetector::accepts(size(w, h)), "{w}x{h}");
        }
        // Whole-number scales nobody measured, fractional scales, and others.
        for (w, h) in [
            (2560, 1440),
            (3840, 2160),
            (320, 240),
            (1366, 768),
            (1600, 900),
            (1280, 960),
            (720, 1280),
            (1281, 720),
        ] {
            assert!(!YunetDetector::accepts(size(w, h)), "{w}x{h}");
        }
        // Each listed scale is the whole-number rule's, and the picture fits.
        for (w, h, s) in ACCEPTED {
            assert_eq!(s, w.div_ceil(640).max(h.div_ceil(640)));
            assert!(w % s == 0 && h % s == 0 && w / s <= 640 && h / s <= 640);
        }
    }

    fn declared<'a>(name: &'a str, shape: &'a [i64]) -> Declared<'a> {
        (name, true, Some(shape))
    }

    #[test]
    fn a_failure_is_logged_once_until_its_reason_changes() {
        use InferenceError::{NonFinite, RunFailed};
        let mut last = None;
        let logged = [NonFinite, NonFinite, RunFailed, RunFailed, NonFinite]
            .map(|reason| is_new_failure(&mut last, reason));
        assert_eq!(logged, [true, false, true, false, true]);
        // `detect` clears the record on a frame that succeeds.
        last = None;
        assert!(is_new_failure(&mut last, NonFinite));
    }

    #[test]
    fn model_with_other_outputs_is_refused_at_load() {
        let input_shape = [1_i64, 3, 640, 640];
        let shapes: Vec<[i64; 3]> = OUTPUTS.iter().map(|(_, s)| s.map(|d| d as i64)).collect();
        let good_outputs: Vec<Declared<'_>> = OUTPUTS
            .iter()
            .zip(&shapes)
            .map(|((n, _), s)| declared(n, s))
            .collect();
        let good_input = [declared(INPUT, &input_shape)];
        assert_eq!(check_io(&good_input, &good_outputs), Ok(()));
        let mut reversed = good_outputs.clone();
        reversed.reverse();
        assert_eq!(check_io(&good_input, &reversed), Ok(()));

        let without_kps_32: Vec<_> = good_outputs
            .iter()
            .copied()
            .filter(|o| o.0 != "kps_32")
            .collect();
        let wrong_n = [1_i64, 6401, 1];
        let mut wrong_rows = good_outputs.clone();
        wrong_rows[0] = declared("cls_8", &wrong_n);
        let mut extra = good_outputs.clone();
        extra.push(declared("extra", &wrong_n));
        let mut integer = good_outputs.clone();
        integer[5].1 = false;
        let mut not_tensor = good_outputs.clone();
        not_tensor[2].2 = None;
        for outputs in [without_kps_32, wrong_rows, extra, integer, not_tensor] {
            assert!(check_io(&good_input, &outputs).is_err());
        }

        let five_d = [1_i64, 1, 3, 640, 640];
        let dynamic = [1_i64, 3, -1, -1];
        for input in [
            vec![declared(INPUT, &five_d)],
            vec![declared(INPUT, &dynamic)],
            vec![declared("image", &input_shape)],
            vec![(INPUT, false, Some(&input_shape[..]))],
            vec![],
            vec![
                declared(INPUT, &input_shape),
                declared("second", &input_shape),
            ],
        ] {
            assert!(check_io(&input, &good_outputs).is_err(), "{input:?}");
        }
    }
}
