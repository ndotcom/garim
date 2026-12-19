// SPDX-License-Identifier: GPL-3.0-or-later
//
// Adapted from MediaPipe, `mediapipe/util/filtering/one_euro_filter.cc`
// (`OneEuroFilter::Apply`, `OneEuroFilter::GetAlpha`) and
// `mediapipe/util/filtering/low_pass_filter.cc` (`LowPassFilter::Apply`),
// https://github.com/google-ai-edge/mediapipe at commit
// 17592c968e13bdb52cf0eb274f1d7d6b9fe263a1, under this notice:
//
//   Copyright 2025 The MediaPipe Authors. (one_euro_filter.cc)
//   Copyright 2020 The MediaPipe Authors. (low_pass_filter.cc)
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
// Changed from the original: written in Rust, in `f32` with basic
// operations only (no `exp`, no fused multiply-add) so the result is the
// same on every platform; the time step is passed in, in seconds, already
// checked to be positive by the caller; no logging; the derivative is
// always taken from the last raw value (MediaPipe's default,
// `use_filtered_derivative = false`).

//! The One Euro filter (Casiez, Roussel and Vogel, CHI 2012) as MediaPipe
//! writes it, for one scalar: a low-pass filter whose cutoff rises with the
//! value's speed, so a still value is smoothed hard and a moving one lags
//! little (ADR-0015, "Steadiness"). Shared by the artwork placement of
//! `garim-render` and the landmark smoothing of `garim-vision`, which both
//! use MediaPipe's face-landmark parameters below.

use std::f32::consts::PI;

/// The cutoff at rest, in Hz: MediaPipe's face landmark smoothing
/// (`face_landmarks_detector_graph.cc`, `min_cutoff: 0.05`).
const MIN_CUTOFF: f32 = 0.05;
/// How fast the cutoff rises with speed: MediaPipe's `beta: 80`.
const BETA: f32 = 80.0;
/// The cutoff of the speed's own low-pass filter, in Hz: MediaPipe's
/// `derivate_cutoff: 1.0`.
const DERIVATE_CUTOFF: f32 = 1.0;

/// One filtered scalar. Made from its first sample, so it is never empty.
/// A plain `Copy` value of three numbers: it allocates nothing and is cheap
/// to keep in a fixed table. No `Debug`: it holds smoothed positions derived
/// from landmarks, which are never logged.
#[derive(Clone, Copy, PartialEq)]
pub struct OneEuro {
    /// The last filtered value.
    value: f32,
    /// The last raw value, from which the speed is taken.
    raw: f32,
    /// The last filtered speed, already scaled.
    speed: f32,
}

impl OneEuro {
    /// A filter whose first sample is `value`, which it returns unchanged.
    /// Never fails; a non-finite `value` gives a filter that is not
    /// [`OneEuro::is_finite`].
    #[must_use]
    pub fn start(value: f32) -> OneEuro {
        OneEuro {
            value,
            raw: value,
            speed: 0.0,
        }
    }

    /// The last filtered value. Never fails.
    #[must_use]
    pub fn value(self) -> f32 {
        self.value
    }

    /// The filter after the sample `value`, taken `step` seconds after the
    /// last one (`step > 0`, which the caller checks), with the speed
    /// multiplied by `scale` (one over the object's size, so a near and a
    /// far face are smoothed alike). May hold a non-finite value when the
    /// inputs are extreme; the caller checks.
    ///
    /// A `step` that is zero, negative or not finite is outside the contract
    /// and gives a meaningless (possibly non-finite) filter; MediaPipe
    /// instead returns the raw value for such a timestamp, so a caller that
    /// cannot rule one out handles it before calling.
    #[must_use]
    pub fn apply(self, value: f32, scale: f32, step: f32) -> OneEuro {
        let frequency = 1.0 / step;
        let raw_speed = (value - self.raw) * scale * frequency;
        let speed = low_pass(self.speed, raw_speed, alpha(DERIVATE_CUTOFF, step));
        let cutoff = MIN_CUTOFF + BETA * speed.abs();
        OneEuro {
            value: low_pass(self.value, value, alpha(cutoff, step)),
            raw: value,
            speed,
        }
    }

    /// Whether every number the filter holds is finite. Never fails.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.value.is_finite() && self.raw.is_finite() && self.speed.is_finite()
    }
}

/// `LowPassFilter::Apply` once initialised: `alpha` of the new value and
/// the rest of the stored one.
fn low_pass(stored: f32, value: f32, alpha: f32) -> f32 {
    alpha * value + (1.0 - alpha) * stored
}

/// `OneEuroFilter::GetAlpha`: the smoothing factor of a first-order
/// low-pass filter with `cutoff` Hz at a sample period of `step` seconds.
pub(crate) fn alpha(cutoff: f32, step: f32) -> f32 {
    let tau = 1.0 / (2.0 * PI * cutoff);
    1.0 / (1.0 + tau / step)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The filter run over `values` at a fixed `step`, scale 1/100.
    fn run(values: &[f32], step: f32) -> Vec<f32> {
        let mut filter = OneEuro::start(values[0]);
        let mut out = vec![filter.value()];
        for value in &values[1..] {
            filter = filter.apply(*value, 0.01, step);
            out.push(filter.value());
        }
        out
    }

    /// Expected values from MediaPipe's formulas, by hand, at 30 Hz
    /// (`te = 1/30`) and scale 1/100:
    ///
    /// - `alpha(1 Hz) = 1 / (1 + (1/2π) / te) = 1 / (1 + 30/2π)`
    ///   `= 0.173171`.
    /// - A steady move of 10 px a frame: the raw speed is
    ///   `10 · 0.01 · 30 = 3`. Second sample: speed `0.173171 · 3 =
    ///   0.519512`, cutoff `0.05 + 80 · 0.519512 = 41.6110`, `alpha =
    ///   1 / (1 + 30/(2π · 41.6110)) = 0.897066`, value `0.897066 · 10 =
    ///   8.97066`. Third: speed `0.519512 + 0.173171 · (3 − 0.519512) =
    ///   0.949060`, cutoff `75.9748`, `alpha = 1 / (1 + 30/(2π · 75.9748))
    ///   = 0.940871`, value `8.97066 + 0.940871 · (20 − 8.97066) =
    ///   19.3478`.
    /// - Jitter of ±1 px around 0: the same formulas, carried on to frame 60
    ///   (in double precision, outside this test), keep the output within
    ///   ±0.43 from frame 10 on, under half the input's swing.
    #[test]
    fn the_filter_follows_a_steady_move_and_damps_jitter() {
        let te = 1.0 / 30.0;
        let steady = run(&[0.0, 10.0, 20.0], te);
        assert_eq!(steady[0], 0.0);
        assert!((steady[1] - 8.97066).abs() < 1e-4, "{}", steady[1]);
        assert!((steady[2] - 19.3478).abs() < 1e-4, "{}", steady[2]);

        let jitter: Vec<f32> = (0..60)
            .map(|i| if i % 2 == 0 { 1.0 } else { -1.0 })
            .collect();
        let damped = run(&jitter, te);
        for value in &damped[10..] {
            assert!(value.abs() < 0.5, "{value}");
        }
    }

    #[test]
    fn the_first_sample_is_returned_unchanged() {
        assert_eq!(OneEuro::start(42.5).value(), 42.5);
    }
}
