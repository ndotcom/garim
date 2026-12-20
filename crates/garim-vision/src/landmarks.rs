// SPDX-License-Identifier: GPL-3.0-or-later
//
// Adapted from MediaPipe, `mediapipe/calculators/tensor/image_to_tensor_utils.cc`
// (`GetRotatedSubRectToRectTransformMatrix`, the default border
// `BorderMode::kReplicate`),
// `mediapipe/calculators/tensor/image_to_tensor_converter_opencv.cc`
// (`OpenCvProcessor::Convert`: the rotated rectangle's corners mapped onto
// the tensor's, a bilinear warp of the 8-bit image, then the scale to
// [0, 1]), `mediapipe/calculators/tensor/tensors_to_landmarks_calculator.cc`
// (the division by the input's size) and
// `mediapipe/calculators/util/landmark_projection_calculator.cc`
// (`ProjectXY` through the rectangle's matrix, `CalculateZScale`),
// https://github.com/google-ai-edge/mediapipe at commit
// 3a2602c8410c45c2f2563bf1a5718752d9e89615, under this notice:
//
//   Copyright 2019 The MediaPipe Authors. (tensors_to_landmarks_calculator.cc,
//     landmark_projection_calculator.cc)
//   Copyright 2020 The MediaPipe Authors. (image_to_tensor_utils.cc,
//     image_to_tensor_converter_opencv.cc)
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
// Changed from the original: re-expressed in Rust over a BGRA frame, in
// `f32`, with no OpenCV. The warp is a bilinear sampler of Garim's own that
// reproduces OpenCV's `warpPerspective` with `INTER_LINEAR` and
// `BORDER_REPLICATE` as MediaPipe calls it (pixel centres at integer
// coordinates, each sample rounded to 8 bits before the scale to [0, 1]),
// with exact interpolation weights in place of OpenCV's 1/32-pixel fixed
// point; the rectangle's frame position is computed directly rather than
// through a 4x4 matrix; the output stays in frame pixels rather than
// normalised coordinates; a non-finite output is an error.

//! One face's 478 landmarks from a crop of the frame: the crop is sampled
//! into the landmark model's 256 x 256 RGB input as MediaPipe's CPU path
//! does, the model runs once, and its points are mapped back into frame
//! pixels with MediaPipe's projection (its depth scale included).
//!
//! Invariants:
//! - Where a face's surface is, never who it is: the points are positions in
//!   this frame; nothing is compared, kept across frames, logged or sent.
//!   The model's third output (a tongue score) is never fetched.
//! - Nothing about a face is carried from one call to the next: the input
//!   tensor keeps the last crop and the output buffers the last points
//!   only until the next call overwrites them or the landmarker is dropped,
//!   and they are never logged, written or compared. What else persists is
//!   whether the landmarker is broken and the failure-log state of
//!   [`FailureLog`], neither derived from a picture.
//! - A failure is an error, never points (`Stage::Pose`): the caller sends
//!   the neutral frame. A low presence is a value, not an error.
//! - Allocation: every buffer is made in [`Landmarker::new`]; a call
//!   allocates nothing outside `ort`'s run (`tests/alloc.rs` pins the run's
//!   count; ONNX Runtime's own are the exception of ADR-0007).

pub(crate) mod follow;
#[cfg(test)]
mod tests;

use std::fmt;

use garim_core::{
    Frame, FrameSize, MESH_POINTS, MeshPoint, PixelFormat, Recovery, Stage, StageError,
};
use ort::memory::Allocator;
use ort::session::{HasSelectedOutputs, OutputSelector, RunOptions, Session, SessionOutputs};
use ort::value::{Outlet, Tensor, TensorElementType};

use crate::decode::InferenceError;
use crate::runtime::{OnnxRuntime, load_session};

/// The model's input side, in pixels.
pub(crate) const SIDE: usize = 256;
const SIDE_F: f32 = SIDE as f32;
/// Values the model gives per call: x, y, z for each point.
const VALUES: usize = 3 * MESH_POINTS;
/// The largest crop side, and the largest centre coordinate in magnitude, in
/// frame pixels: every sampled position then stays below 2^18 in magnitude,
/// exact in `f32` to 1/32 px and far from any integer overflow.
const MAX_CROP_SIDE: f32 = 65_536.0;

const INPUT: &str = "input_12";
const POINTS: &str = "Identity";
const PRESENCE: &str = "Identity_1";
/// A third score Garim does not use: deselected, never fetched.
const TONGUE: &str = "Identity_2";

/// The rectangle of the frame that is sampled into the model's 256 x 256
/// input: centre and size in frame pixels (MediaPipe's convention: pixel k's
/// centre is at k), rotated about its centre, positive clockwise on the
/// screen (y down), as MediaPipe's `NormalizedRect`.
/// `Debug` prints no value: where a face is is never logged.
#[derive(Clone, Copy, PartialEq)]
pub struct LandmarkCrop {
    centre: [f32; 2],
    size: [f32; 2],
    cos: f32,
    sin: f32,
}

impl LandmarkCrop {
    /// The crop centred at `centre` with width and height `size`, turned by
    /// `rotation` radians. `None` unless all five numbers are finite, both
    /// sizes lie in [1, 65,536] px and both centre coordinates in
    /// [-65,536, 65,536] px.
    #[must_use]
    pub fn new(centre: [f32; 2], size: [f32; 2], rotation: f32) -> Option<LandmarkCrop> {
        let sizes_ok = size.iter().all(|s| (1.0..=MAX_CROP_SIDE).contains(s));
        let centre_ok = centre
            .iter()
            .all(|c| (-MAX_CROP_SIDE..=MAX_CROP_SIDE).contains(c));
        if !(sizes_ok && centre_ok && rotation.is_finite()) {
            return None;
        }
        let (sin, cos) = rotation.sin_cos();
        Some(LandmarkCrop {
            centre,
            size,
            cos,
            sin,
        })
    }

    /// The crop centred at `centre` with width and height `size`, turned so
    /// that its x-axis points along `direction`, which need not be of unit
    /// length: it is normalised here, so a longer vector never scales the
    /// crop. `None` when the vector's length is below 1e-6 or not finite,
    /// and on the same checks of `centre` and `size` as [`LandmarkCrop::new`].
    /// Built from a vector so the landmark tracking needs no angle.
    pub(crate) fn from_vector(
        centre: [f32; 2],
        size: [f32; 2],
        direction: [f32; 2],
    ) -> Option<LandmarkCrop> {
        let [x, y] = direction;
        // A square root of basic operations, as everywhere in the crop, so
        // the result is the same on every platform; a component large
        // enough to overflow the square gives an infinite length: refused.
        let length = (x * x + y * y).sqrt();
        if !(length.is_finite() && length >= 1e-6) {
            return None;
        }
        LandmarkCrop::new(centre, size, 0.0).map(|crop| LandmarkCrop {
            cos: x / length,
            sin: y / length,
            ..crop
        })
    }
}

impl fmt::Debug for LandmarkCrop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LandmarkCrop").finish_non_exhaustive()
    }
}

/// Why the landmarker could not be built. Each is permanent for the given
/// bytes: retrying the same call cannot help.
#[derive(Debug, thiserror::Error)]
pub enum LandmarkerLoadError {
    /// ONNX Runtime refused the bytes (empty, corrupt or truncated), or a
    /// tensor or the run options could not be made.
    #[error("the landmark model could not be loaded")]
    Session(#[source] ort::Error),
    /// The bytes are a model, but not one with the landmark model's input
    /// and outputs.
    #[error("the landmark model does not have the expected inputs and outputs")]
    UnexpectedModel,
}

/// The landmark model. Owned by the inference thread; every call takes
/// `&mut self`, as ONNX Runtime's run is not safe to call concurrently.
pub struct Landmarker {
    session: Session,
    /// The two used outputs, pre-allocated once and overwritten by every
    /// run; the third deselected.
    run_options: RunOptions<HasSelectedOutputs>,
    /// The crop, [1, 256, 256, 3] RGB in [0, 1], overwritten by every call.
    input: Tensor<f32>,
    /// Set when the run options could not be reset after a failed run;
    /// every later call fails with `Restart`.
    broken: bool,
    log: FailureLog,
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

impl Landmarker {
    /// Loads the model from `model`, the model file's bytes, into a session
    /// of `runtime` (the process's one environment), checks its input and
    /// outputs, and allocates every buffer a call uses. Called once, not per
    /// frame; the session runs on the calling thread. The product passes
    /// only bytes it has checked against the compiled hash; the session
    /// keeps no reference to them.
    ///
    /// # Errors
    ///
    /// [`LandmarkerLoadError::Session`] when ONNX Runtime refuses the bytes
    /// or a buffer cannot be made, and [`LandmarkerLoadError::UnexpectedModel`]
    /// for another model's inputs or outputs. The caller keeps the neutral
    /// frame and tells the user.
    pub fn new(runtime: &OnnxRuntime, model: &[u8]) -> Result<Landmarker, LandmarkerLoadError> {
        let session = load_session(runtime, model).map_err(LandmarkerLoadError::Session)?;
        if !check_model(&session) {
            return Err(LandmarkerLoadError::UnexpectedModel);
        }
        let (input, run_options) = buffers().map_err(LandmarkerLoadError::Session)?;
        Ok(Landmarker {
            session,
            run_options,
            input,
            broken: false,
            log: FailureLog::default(),
            #[cfg(feature = "test-hooks")]
            seams: Seams::default(),
        })
    }

    /// Samples `crop` from `frame`, runs the model once, writes its 478
    /// points into `out` in frame pixels (x, y as [`MeshPoint`] states; z by
    /// MediaPipe's depth scale) and returns the presence LOGIT: the model's
    /// raw output, not a probability (a probability of 0.5 is a logit of
    /// 0). No threshold is applied here: a low logit is returned as a value.
    /// A low logit means these points are not usable for a mask; the caller
    /// must keep the face the crop came from covered by other means (the
    /// detection's cover, or `Holding`): a low logit is never a reason to
    /// show it. Allocates nothing outside `ort`'s run.
    ///
    /// # Errors
    ///
    /// Always `stage: Pose`, and the caller sends the neutral frame; `out`
    /// then holds no usable points:
    /// - `Retry` when the run fails or is terminated, an output is missing
    ///   or of the wrong length, or an output (or a point mapped into the
    ///   frame) is not finite;
    /// - `Restart` once the run options could not be reset after a failed
    ///   run, and on every call after that: build a new landmarker.
    ///
    /// A failure is logged at `warn` once per new reason (never with a
    /// value) until [`Landmarker::frame_done`] ends a frame in which every
    /// call succeeded. A run that never returns blocks this call; the caller
    /// bounds it, keeping the neutral frame meanwhile.
    pub fn landmarks(
        &mut self,
        frame: &Frame<'_>,
        crop: LandmarkCrop,
        out: &mut [MeshPoint; MESH_POINTS],
    ) -> Result<f32, StageError> {
        if self.broken {
            return Err(pose_error(Recovery::Restart));
        }
        self.run(frame, crop, out).map_err(|reason| {
            self.log.record(reason);
            pose_error(if self.broken {
                Recovery::Restart
            } else {
                Recovery::Retry
            })
        })
    }

    /// Marks the end of a frame. Clears the remembered failure reason if
    /// every [`Landmarker::landmarks`] call since the previous `frame_done`
    /// succeeded, so the next failure is logged again. Called by the
    /// inference loop once per processed frame; if it is never called a
    /// repeated failure stays silent after its first warning.
    pub fn frame_done(&mut self) {
        self.log.frame_done();
    }

    /// The crop, the run and the decode; the reason of a failure.
    fn run(
        &mut self,
        frame: &Frame<'_>,
        crop: LandmarkCrop,
        out: &mut [MeshPoint; MESH_POINTS],
    ) -> Result<f32, InferenceError> {
        let tensor = self
            .input
            .try_extract_tensor_mut::<f32>()
            .map_err(|_| InferenceError::WrongLength)?
            .1;
        crop_into(frame, crop, tensor)?;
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
                }
                return Err(InferenceError::RunFailed);
            }
        };
        let points = output(&outputs, POINTS, VALUES)?;
        let logit = output(&outputs, PRESENCE, 1)?[0];
        decode(points, logit, crop, frame.size(), out)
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

    /// Makes the next reset of the run options, after a failed run, fail as
    /// if ONNX Runtime refused it, for the broken-landmarker test.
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

fn pose_error(recovery: Recovery) -> StageError {
    StageError {
        stage: Stage::Pose,
        recovery,
    }
}

/// Output `name` as an `f32` slice of exactly `len` values. `get` returns
/// `None` for a missing name where indexing would panic; neither allocates.
fn output<'a>(
    outputs: &'a SessionOutputs<'_>,
    name: &str,
    len: usize,
) -> Result<&'a [f32], InferenceError> {
    outputs
        .get(name)
        .and_then(|value| value.try_extract_tensor::<f32>().ok())
        .map(|(_, values)| values)
        .filter(|values| values.len() == len)
        .ok_or(InferenceError::WrongLength)
}

/// The input tensor and the run options with the two used outputs
/// pre-allocated and the third deselected.
fn buffers() -> Result<(Tensor<f32>, RunOptions<HasSelectedOutputs>), ort::Error> {
    let input = Tensor::from_array(([1_usize, SIDE, SIDE, 3], vec![0.0_f32; 3 * SIDE * SIDE]))?;
    let selector = OutputSelector::default()
        .without(TONGUE)
        .preallocate(
            POINTS,
            Tensor::<f32>::new(&Allocator::default(), [1_usize, 1, 1, VALUES])?,
        )
        .preallocate(
            PRESENCE,
            Tensor::<f32>::new(&Allocator::default(), [1_usize, 1, 1, 1])?,
        );
    Ok((input, RunOptions::new()?.with_outputs(selector)))
}

/// Whether the session declares exactly the landmark model's input and
/// outputs: `input_12` f32 `[n, 256, 256, 3]`, `Identity` f32
/// `[n, 1, 1, 1434]`, `Identity_1` f32 `[n, 1, 1, 1]` and `Identity_2` (not
/// checked further), with the batch `n` dynamic (-1) or 1.
fn check_model(session: &Session) -> bool {
    let side = SIDE as i64;
    let declares = |outlets: &[Outlet], name: &str, rest: &[i64]| {
        outlets.iter().any(|o| {
            let dtype = o.dtype();
            let shape = dtype.tensor_shape().map(|s| &**s);
            o.name() == name
                && dtype.tensor_type() == Some(TensorElementType::Float32)
                && matches!(shape, Some([-1 | 1, dims @ ..]) if dims == rest)
        })
    };
    let (inputs, outputs) = (session.inputs(), session.outputs());
    inputs.len() == 1
        && declares(inputs, INPUT, &[side, side, 3])
        && outputs.len() == 3
        && declares(outputs, POINTS, &[1, 1, VALUES as i64])
        && declares(outputs, PRESENCE, &[1, 1, 1])
        && outputs.iter().any(|o| o.name() == TONGUE)
}

/// The frame position the sampler reads for crop pixel (`i`, `j`): MediaPipe
/// maps the rectangle's corners onto the tensor's corners, so pixel i of 256
/// sits at (i - 128) / 256 of the rectangle's side from its centre, with no
/// half-pixel term (`image_to_tensor_converter_opencv.cc`, lines 135-153).
fn source_position(crop: LandmarkCrop, i: f32, j: f32) -> [f32; 2] {
    let u = (i - 0.5 * SIDE_F) * crop.size[0] / SIDE_F;
    let v = (j - 0.5 * SIDE_F) * crop.size[1] / SIDE_F;
    [
        crop.centre[0] + crop.cos * u - crop.sin * v,
        crop.centre[1] + crop.sin * u + crop.cos * v,
    ]
}

/// Samples `crop` from `frame` into `input`, 256 x 256 pixels of R, G, B in
/// [0, 1] (NHWC). Each row's start is recomputed and the position advanced
/// by two additions per pixel along it (the drift over 256 steps stays near
/// 0.016 px at x = 1280).
pub(crate) fn crop_into(
    frame: &Frame<'_>,
    crop: LandmarkCrop,
    input: &mut [f32],
) -> Result<(), InferenceError> {
    match frame.format() {
        PixelFormat::Bgra8 => {}
    }
    if input.len() != 3 * SIDE * SIDE {
        return Err(InferenceError::WrongLength);
    }
    let step = [
        crop.cos * crop.size[0] / SIDE_F,
        crop.sin * crop.size[0] / SIDE_F,
    ];
    for (j, row) in input
        .as_chunks_mut::<{ 3 * SIDE }>()
        .0
        .iter_mut()
        .enumerate()
    {
        let mut at = source_position(crop, 0.0, j as f32);
        for rgb in row.as_chunks_mut::<3>().0 {
            *rgb = sample(frame, at)?;
            at = [at[0] + step[0], at[1] + step[1]];
        }
    }
    Ok(())
}

/// The bilinear sample of the BGRA `frame` at `at`, as [R, G, B] in [0, 1]:
/// each channel rounded to the nearest of 0..255 first, because MediaPipe
/// warps the 8-bit picture and converts afterwards
/// (`image_to_tensor_converter_opencv.cc`, lines 155-173). Positions outside
/// the frame read the nearest edge pixel (MediaPipe's default border,
/// `image_to_tensor_utils.cc`, lines 242-251). The two rows are looked up
/// once per sample through `Frame::row`, so stride padding is never
/// touched.
pub(crate) fn sample<'a>(frame: &Frame<'a>, at: [f32; 2]) -> Result<[f32; 3], InferenceError> {
    let size = frame.size();
    let (x0, fx, x1) = neighbours(at[0], size.width());
    let (y0, fy, y1) = neighbours(at[1], size.height());
    let top = frame.row(y0).ok_or(InferenceError::FrameLayout)?;
    let bottom = frame.row(y1).ok_or(InferenceError::FrameLayout)?;
    let pixel = |row: &'a [u8], x: u32| {
        let start = 4 * x as usize;
        row.get(start..start + 3).ok_or(InferenceError::FrameLayout)
    };
    let (a, b) = (pixel(top, x0)?, pixel(top, x1)?);
    let (c, d) = (pixel(bottom, x0)?, pixel(bottom, x1)?);
    let mut rgb = [0.0; 3];
    // BGRA in, RGB out.
    for (value, channel) in rgb.iter_mut().zip([2, 1, 0]) {
        let at = |p: &[u8]| f32::from(p[channel]);
        let top = at(a) + fx * (at(b) - at(a));
        let bottom = at(c) + fx * (at(d) - at(c));
        let mixed = top + fy * (bottom - top);
        // Round half up; `mixed` lies in [0, 255], so the cast truncates
        // a non-negative number, which is a floor.
        *value = ((mixed + 0.5) as u8 as f32) * (1.0 / 255.0);
    }
    Ok(rgb)
}

/// The two pixel indices around coordinate `x` on an axis of `n` pixels and
/// the fraction between them. `x` is clamped to [-1, n] first; the floor is
/// a truncation corrected by a comparison, so x in (-1, 0) gives index -1
/// with a fraction in [0, 1); both indices are then clamped into the axis,
/// which replicates the edge pixel.
fn neighbours(x: f32, n: u32) -> (u32, f32, u32) {
    let x = x.clamp(-1.0, n as f32);
    let truncated = x as i64;
    let floor = if truncated as f32 > x {
        truncated - 1
    } else {
        truncated
    };
    let last = i64::from(n) - 1;
    let index = |k: i64| k.clamp(0, last) as u32;
    (index(floor), x - floor as f32, index(floor + 1))
}

/// Maps the model's points (crop pixels) into frame pixels with MediaPipe's
/// projection (`landmark_projection_calculator.cc`, lines 103-127) and its
/// depth scale, the length in frame pixels of the crop's unit x-axis, which
/// depends on the rotation on a frame that is not square (lines 53-66 and
/// 118-126). Returns the logit.
///
/// A non-finite logit or point is an error: the input is always finite, so
/// it can only come from a broken model or runtime. The points are checked
/// after the mapping, which also refuses a finite output too large for the
/// frame's scale; `out` then holds no usable points.
fn decode(
    points: &[f32],
    logit: f32,
    crop: LandmarkCrop,
    size: FrameSize,
    out: &mut [MeshPoint; MESH_POINTS],
) -> Result<f32, InferenceError> {
    if points.len() != VALUES {
        return Err(InferenceError::WrongLength);
    }
    let [a, b] = crop.size;
    let (c, d) = (crop.cos, crop.sin);
    let [e, f] = crop.centre;
    let aspect = size.width() as f32 / size.height() as f32;
    let z_scale = a * (c * c + (d * aspect) * (d * aspect)).sqrt();
    for (point, xyz) in out.iter_mut().zip(points.as_chunks::<3>().0) {
        let xn = xyz[0] / SIDE_F - 0.5;
        let yn = xyz[1] / SIDE_F - 0.5;
        *point = MeshPoint {
            x: a * c * xn - b * d * yn + e,
            y: a * d * xn + b * c * yn + f,
            z: xyz[2] / SIDE_F * z_scale,
        };
    }
    let finite = |p: &MeshPoint| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if !logit.is_finite() || !out.iter().all(finite) {
        return Err(InferenceError::NonFinite);
    }
    Ok(logit)
}

/// Logs a failure once per new reason. A reason is remembered until a frame
/// in which every call succeeded, so two faces, one failing, do not log on
/// every frame; a different reason is logged and replaces it. Holds no
/// value derived from a picture.
#[derive(Default)]
struct FailureLog {
    /// The last reason logged.
    last: Option<InferenceError>,
    /// Whether a call failed since the last `frame_done`.
    failed_in_frame: bool,
}

impl FailureLog {
    fn record(&mut self, reason: InferenceError) {
        self.failed_in_frame = true;
        if self.last.replace(reason) != Some(reason) {
            tracing::warn!(?reason, "the landmark model failed a call");
        }
    }

    /// Ends a frame: forgets the remembered reason unless a call failed in
    /// it. A frame with no call at all counts as one in which nothing
    /// failed, so it clears the reason too.
    fn frame_done(&mut self) {
        if !self.failed_in_frame {
            self.last = None;
        }
        self.failed_in_frame = false;
    }
}
