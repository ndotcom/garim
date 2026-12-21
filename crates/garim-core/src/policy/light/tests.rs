// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the scene light's rule (`policy/light.rs`) on exact state.
//! Every time is a stamp; nothing sleeps or reads a clock.

use std::time::Duration;

use proptest::prelude::*;

use super::*;
use crate::frame::{CaptureTime, FrameBuffer, FrameSize, FrameStamp, PixelFormat};
use crate::one_euro::alpha;
use crate::test_support::fixed_generation;

/// A stamp of generation `generation` at `seconds`.
fn stamp(generation: u64, seconds: f64) -> FrameStamp {
    let size = FrameSize::new(2, 2).unwrap();
    let buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let time = CaptureTime::from_duration(Duration::from_secs_f64(seconds));
    buffer.frame(fixed_generation(generation), 0, time).stamp()
}

fn sample(slope: f32, yaw_degrees: f32) -> Option<LightSample> {
    Some(LightSample { slope, yaw_degrees })
}

/// One face facing the camera with `slope`.
fn one(slope: f32) -> [Option<LightSample>; 2] {
    [sample(slope, 0.0), None]
}

/// What one contributing slope adds: the slope scaled and clamped.
fn scaled(slope: f32) -> f32 {
    (GAIN * slope).clamp(-MASK_LIGHT_X_MAX, MASK_LIGHT_X_MAX)
}

fn value(light: &SceneLight) -> f32 {
    light.value_for(fixed_generation(1))
}

/// A light whose averaging has reached `TAU`, at `x`, last fed at
/// `seconds` of generation 1.
fn settled(x: f32, seconds: f64) -> SceneLight {
    SceneLight {
        generation: Some(fixed_generation(1)),
        last: Some(stamp(1, seconds).time()),
        x,
        weight: TAU,
    }
}

/// A light cleared for generation `generation`: nothing contributed yet.
fn cleared(generation: u64) -> SceneLight {
    SceneLight {
        generation: Some(fixed_generation(generation)),
        ..SceneLight::new()
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-6
}

#[test]
fn the_first_contribution_sets_the_value_to_its_input() {
    let mut light = SceneLight::new();
    assert_eq!(value(&light), 0.0);
    light.feed(stamp(1, 5.0), one(0.3));
    assert_eq!(value(&light).to_bits(), scaled(0.3).to_bits());
}

#[test]
fn two_faces_in_the_first_frame_give_their_mean() {
    let mut light = SceneLight::new();
    light.feed(stamp(1, 5.0), [sample(0.3, 0.0), sample(-0.1, 10.0)]);
    let mean = (scaled(0.3) + scaled(-0.1)) / 2.0;
    assert!(close(value(&light), mean), "{}", value(&light));
}

#[test]
fn the_value_is_the_time_weighted_mean_until_tau() {
    let mut light = SceneLight::new();
    light.feed(stamp(1, 1.0), one(0.4));
    light.feed(stamp(1, 1.1), one(-0.2));
    light.feed(stamp(1, 1.2), one(0.1));
    let first = 1.0 / 30.0;
    let sum = scaled(0.4) * first + scaled(-0.2) * 0.1 + scaled(0.1) * 0.1;
    let expected = sum / (first + 0.2);
    assert!(close(value(&light), expected), "{}", value(&light));
}

#[test]
fn the_hand_over_to_the_low_pass_has_no_jump() {
    // The last step of the mean (weight just under tau) and the first of
    // the low-pass filter (weight at tau) move the value alike.
    let step = |weight: f32| {
        let mut light = settled(0.0, 1.0);
        light.weight = weight;
        light.feed(stamp(1, 1.1), one(0.5));
        value(&light)
    };
    let before = step(TAU * (1.0 - 1e-6));
    let after = step(TAU);
    assert!(after > 0.0);
    assert!((before - after).abs() <= after * 1e-4, "{before} {after}");
}

#[test]
fn a_low_pass_step_moves_by_alpha_times_the_distance_to_the_frames_mean() {
    let mut light = settled(0.1, 1.0);
    light.feed(stamp(1, 1.05), [sample(0.5, 0.0), sample(-0.3, 20.0)]);
    let mean = (scaled(0.5) + scaled(-0.3)) / 2.0;
    let expected = 0.1 + alpha(CUTOFF_HZ, 0.05) * (mean - 0.1);
    assert!(close(value(&light), expected), "{}", value(&light));
}

#[test]
fn a_gap_of_an_hour_counts_a_tenth_of_a_second() {
    let mut after_an_hour = settled(0.0, 1.0);
    after_an_hour.feed(stamp(1, 3601.0), one(0.5));
    let expected = alpha(CUTOFF_HZ, STEP_MAX) * scaled(0.5);
    assert!(
        close(value(&after_an_hour), expected),
        "{}",
        value(&after_an_hour)
    );
}

#[test]
fn a_frame_without_a_contributor_changes_nothing_and_the_next_contribution_counts_the_whole_gap_up_to_the_cap()
 {
    let (a, b) = (0.4, -0.2);
    let mut light = SceneLight::new();
    light.feed(stamp(1, 1.0), one(a));
    let before = light.clone();
    for nobody in [[None, None], [sample(0.9, 40.0), sample(f32::NAN, 0.0)]] {
        light.feed(stamp(1, 1.05), nobody);
        assert_eq!(light, before);
    }
    light.feed(stamp(1, 1.1), one(b));
    let first = 1.0 / 30.0;
    let whole = (scaled(a) * first + scaled(b) * 0.1) / (first + 0.1);
    let from_the_empty_frame = (scaled(a) * first + scaled(b) * 0.05) / (first + 0.05);
    assert!(close(value(&light), whole), "{}", value(&light));
    assert!(!close(value(&light), from_the_empty_frame));
}

#[test]
fn exactly_35_degrees_contributes_and_just_over_does_not() {
    for yaw in [YAW_MAX_DEGREES, -YAW_MAX_DEGREES] {
        let mut light = SceneLight::new();
        light.feed(stamp(1, 1.0), [sample(0.3, yaw), None]);
        assert_eq!(value(&light), scaled(0.3), "{yaw}");
    }
    let over = f32::from_bits(YAW_MAX_DEGREES.to_bits() + 1);
    for yaw in [over, -over] {
        let mut light = SceneLight::new();
        light.feed(stamp(1, 1.0), [sample(0.3, yaw), None]);
        assert_eq!(light, cleared(1), "{yaw}");
    }
}

#[test]
fn a_non_finite_slope_or_yaw_never_enters_the_value() {
    let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
    let mut light = SceneLight::new();
    light.feed(stamp(1, 1.0), one(0.3));
    let before = light.clone();
    for (i, x) in bad.into_iter().enumerate() {
        let t = 1.1 + 0.1 * i as f64;
        light.feed(stamp(1, t), [sample(x, 0.0), sample(0.3, x)]);
        assert_eq!(light, before, "{x}");
    }
    // Beside a good sample, a bad one is left out of the frame's mean.
    let mut beside = SceneLight::new();
    beside.feed(stamp(1, 1.0), [sample(f32::NAN, 0.0), sample(-0.4, 0.0)]);
    assert_eq!(value(&beside), scaled(-0.4));
}

#[test]
fn time_going_back_changes_nothing() {
    let mut light = SceneLight::new();
    light.feed(stamp(1, 1.0), one(0.3));
    let before = light.clone();
    light.feed(stamp(1, 0.5), one(-0.3));
    assert_eq!(light, before);
    light.feed(stamp(1, 1.0), one(-0.3));
    assert_eq!(light, before);
}

#[test]
fn a_new_generation_clears_the_value() {
    let mut light = SceneLight::new();
    light.feed(stamp(1, 1.0), one(0.3));
    light.feed(stamp(2, 0.5), [None, None]);
    assert_eq!(light, cleared(2));
    assert_eq!(light.value_for(fixed_generation(1)), 0.0);
    // The new generation's first contribution sets the value exactly.
    light.feed(stamp(2, 0.6), one(-0.2));
    assert_eq!(light.value_for(fixed_generation(2)), scaled(-0.2));
}

#[test]
fn a_value_is_read_only_for_its_own_generation() {
    let mut light = SceneLight::new();
    light.feed(stamp(1, 1.0), one(0.3));
    assert_eq!(light.value_for(fixed_generation(1)), scaled(0.3));
    assert_eq!(light.value_for(fixed_generation(2)), 0.0);
}

#[test]
fn the_debug_text_holds_no_value() {
    let mut light = SceneLight::new();
    light.feed(stamp(1, 1.0), one(0.5));
    let x = value(&light);
    let printed = format!("{light:?} {light:#?} {:?}", sample(0.5, 12.5));
    for number in [
        format!("{x}"),
        format!("{x:?}"),
        "0.5".into(),
        "12.5".into(),
    ] {
        assert!(!printed.contains(&number), "{number} in {printed}");
    }
}

proptest! {
    #[test]
    fn the_value_stays_within_the_clamp(
        frames in prop::collection::vec(
            (0u64..400_000, prop::num::f32::ANY, prop::num::f32::ANY, any::<bool>()),
            1..40,
        )
    ) {
        let mut light = SceneLight::new();
        let mut micros = 0u64;
        for (step, slope, yaw, two) in frames {
            micros += step;
            let second = if two { sample(-slope, yaw / 2.0) } else { None };
            light.feed(stamp(1, micros as f64 / 1e6), [sample(slope, yaw), second]);
            let x = value(&light);
            prop_assert!(x.is_finite() && x.abs() <= MASK_LIGHT_X_MAX, "{x}");
        }
    }
}
