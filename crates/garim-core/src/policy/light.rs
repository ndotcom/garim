// SPDX-License-Identifier: GPL-3.0-or-later
//! The scene light (ADR-0025's amendment): one number per capture
//! generation, the left-to-right brightness slope of the skin of the faces
//! given landmarks, scaled and averaged slowly, which the drawing turns into
//! the direction of the mask's light.
//!
//! Invariants:
//! - The value is always finite and within ±[`MASK_LIGHT_X_MAX`]: each
//!   contribution is clamped, the update is a mean or a convex step of
//!   clamped inputs, and the value is clamped again after it.
//! - An input that is not finite, a face turned past [`YAW_MAX_DEGREES`],
//!   or a capture time that does not move forward contributes nothing and
//!   changes nothing; the value is held.
//! - A new capture generation clears the value before anything else, and a
//!   value is read only for the generation it was fed in.
//! - Time comes only from the frames' stamps. Nothing allocates, and the
//!   value is never logged: no `Debug` here prints it.

use std::f32::consts::PI;
use std::fmt;

use crate::frame::{CaptureGeneration, CaptureTime, FrameStamp};
use crate::one_euro::alpha;

/// The largest size of the scene light's value: the plan's light value
/// ([`crate::CoverInput::mask_light`]) is always finite and within
/// ±this, and the drawing clamps to it.
pub const MASK_LIGHT_X_MAX: f32 = 0.25;
/// From a face's skin slope to the light's sideways part (as measured).
const GAIN: f32 = 0.382_05;
/// A face turned further than this from the ray to it contributes nothing:
/// the slope of a face seen from the side measures its turn, not the light.
const YAW_MAX_DEGREES: f32 = 35.0;
/// The low-pass filter's cutoff once the mean has gathered `TAU` seconds.
const CUTOFF_HZ: f32 = 0.02;
/// The filter's time constant, `1 / (2π · CUTOFF_HZ)`, about 7.96 s: the
/// mean of the first contributions hands over to the filter here.
const TAU: f32 = 1.0 / (2.0 * PI * CUTOFF_HZ);
/// The most time one contributing frame counts, in seconds, so that a frame
/// after a gap of any length moves the value no more than one at 10 fps.
const STEP_MAX: f32 = 0.1;
/// The time the first contribution counts, in seconds: one frame at 30 fps.
const FIRST_STEP: f32 = 1.0 / 30.0;

/// What the landmark stage measured of one face for the scene light.
///
/// `slope` is the face's left-to-right skin brightness slope
/// (`garim_vision::skin_slope`; positive when the picture's right side of
/// the face is brighter) and `yaw_degrees` the face's turn from the ray to
/// it. Any value may come in: a sample whose numbers are not finite, or
/// whose turn is beyond 35 degrees, contributes nothing. Its `Debug` prints
/// neither number.
#[derive(Clone, Copy)]
pub struct LightSample {
    /// The skin brightness slope, per unit of the face normal's sideways part.
    pub slope: f32,
    /// The face's turn from the ray to it, in degrees.
    pub yaw_degrees: f32,
}

impl fmt::Debug for LightSample {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LightSample").finish_non_exhaustive()
    }
}

/// The scene light's state: the value, the time its average has gathered
/// and the last contributing frame's time, for one capture generation.
#[derive(Clone)]
#[cfg_attr(test, derive(PartialEq))]
pub(crate) struct SceneLight {
    generation: Option<CaptureGeneration>,
    /// The capture time of the last frame that contributed.
    last: Option<CaptureTime>,
    x: f32,
    /// Seconds gathered by the mean; at `TAU` and above the filter runs.
    weight: f32,
}

impl SceneLight {
    /// No generation and no contribution: the value is 0.
    pub(crate) const fn new() -> SceneLight {
        SceneLight {
            generation: None,
            last: None,
            x: 0.0,
            weight: 0.0,
        }
    }

    /// Takes in one processed frame's samples, by slot. A frame of another
    /// generation clears the state first. A frame with no contributing
    /// sample, or whose time is not after the last contributing frame's,
    /// changes nothing else. Otherwise the frame's mean contribution enters
    /// the time-weighted mean until `TAU` seconds are gathered, then a
    /// low-pass step; the frame counts the time since the last contributing
    /// frame, at most `STEP_MAX` (`FIRST_STEP` for the first). Never fails,
    /// allocates nothing.
    pub(crate) fn feed(&mut self, stamp: FrameStamp, samples: [Option<LightSample>; 2]) {
        if self.generation != Some(stamp.generation()) {
            *self = SceneLight {
                generation: Some(stamp.generation()),
                ..SceneLight::new()
            };
        }
        let contributions = samples.iter().flatten().filter_map(|s| contribution(*s));
        let (sum, count) = contributions.fold((0.0, 0.0), |(sum, n), x| (sum + x, n + 1.0));
        if count == 0.0 {
            return;
        }
        let time = stamp.time();
        let step = match self.last {
            None => FIRST_STEP,
            Some(last) => match time.checked_duration_since(last) {
                Some(gap) if !gap.is_zero() => gap.as_secs_f32().min(STEP_MAX),
                _ => return,
            },
        };
        self.last = Some(time);
        self.update(sum / count, step);
    }

    /// One contributing frame's step: the first sets the value exactly.
    fn update(&mut self, input: f32, step: f32) {
        if self.weight == 0.0 {
            self.x = input;
            self.weight = step;
        } else if self.weight < TAU {
            self.x = (self.x * self.weight + input * step) / (self.weight + step);
            self.weight += step;
        } else {
            self.x += alpha(CUTOFF_HZ, step) * (input - self.x);
        }
        self.x = self.x.clamp(-MASK_LIGHT_X_MAX, MASK_LIGHT_X_MAX);
    }

    /// The value for a plan of `generation`: 0 before any contribution in
    /// that generation, so a value never reaches a plan of another one.
    pub(crate) fn value_for(&self, generation: CaptureGeneration) -> f32 {
        if self.generation == Some(generation) {
            self.x
        } else {
            0.0
        }
    }
}

/// What one sample adds: its slope scaled and clamped, or nothing.
fn contribution(sample: LightSample) -> Option<f32> {
    let LightSample { slope, yaw_degrees } = sample;
    let usable = slope.is_finite() && yaw_degrees.is_finite();
    (usable && yaw_degrees.abs() <= YAW_MAX_DEGREES)
        .then(|| (GAIN * slope).clamp(-MASK_LIGHT_X_MAX, MASK_LIGHT_X_MAX))
}

impl fmt::Debug for SceneLight {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SceneLight").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
