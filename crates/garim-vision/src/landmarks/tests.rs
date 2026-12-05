// SPDX-License-Identifier: GPL-3.0-or-later
//! The decode and the failure log, without the model.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use proptest::prelude::*;

use super::*;

fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

fn crop(centre: [f32; 2], side: f32, degrees: f32) -> LandmarkCrop {
    LandmarkCrop::new(centre, [side, side], degrees.to_radians()).unwrap()
}

fn blank_out() -> [MeshPoint; MESH_POINTS] {
    [MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    }; MESH_POINTS]
}

/// Model output with every point at the crop's centre and depth 0.
fn centred_points() -> Vec<f32> {
    [128.0, 128.0, 0.0].repeat(MESH_POINTS)
}

#[test]
fn non_finite_landmarks_or_presence_fail_the_run() {
    let crop = crop([640.0, 360.0], 300.0, 10.0);
    let mut out = blank_out();
    let good = centred_points();
    assert!(decode(&good, 3.0, crop, size(1280, 720), &mut out).is_ok());
    for (index, value) in [(0, f32::NAN), (700, f32::INFINITY), (1433, f32::NAN)] {
        let mut points = good.clone();
        points[index] = value;
        assert_eq!(
            decode(&points, 3.0, crop, size(1280, 720), &mut out),
            Err(InferenceError::NonFinite),
            "value {index}"
        );
    }
    for logit in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        assert_eq!(
            decode(&good, logit, crop, size(1280, 720), &mut out),
            Err(InferenceError::NonFinite)
        );
    }
    // A finite output too large for the frame's scale is refused as well.
    let mut huge = good.clone();
    huge[3] = f32::MAX;
    assert_eq!(
        decode(&huge, 3.0, crop, size(1280, 720), &mut out),
        Err(InferenceError::NonFinite)
    );
    assert_eq!(
        decode(&good[1..], 3.0, crop, size(1280, 720), &mut out),
        Err(InferenceError::WrongLength)
    );
}

proptest! {
    /// The decode is the inverse of the sampler's own position function: a
    /// crop pixel the sampler reads at frame position p decodes to p.
    #[test]
    fn projection_inverts_the_crop_mapping(
        centre in (-200.0_f32..1500.0, -200.0_f32..900.0),
        side in (16.0_f32..1600.0, 16.0_f32..1600.0),
        rotation in -3.2_f32..3.2,
        point in (0.0_f32..256.0, 0.0_f32..256.0),
    ) {
        let crop = LandmarkCrop::new([centre.0, centre.1], [side.0, side.1], rotation).unwrap();
        let expected = source_position(crop, point.0, point.1);
        let mut points = centred_points();
        points[3 * 77] = point.0;
        points[3 * 77 + 1] = point.1;
        let mut out = blank_out();
        decode(&points, 0.0, crop, size(1280, 720), &mut out).unwrap();
        prop_assert!((out[77].x - expected[0]).abs() <= 1e-3, "{} {}", out[77].x, expected[0]);
        prop_assert!((out[77].y - expected[1]).abs() <= 1e-3, "{} {}", out[77].y, expected[1]);
    }
}

#[test]
fn depth_scale_follows_mediapipe_for_rolled_crops_on_wide_frames() {
    let aspect = 1280.0_f32 / 720.0;
    for (degrees, factor) in [
        (0.0_f32, 1.0_f32),
        (45.0, (0.5 + 0.5 * aspect * aspect).sqrt()),
        (90.0, aspect),
    ] {
        let crop = crop([640.0, 360.0], 200.0, degrees);
        let mut points = centred_points();
        points[2] = 256.0;
        let mut out = blank_out();
        decode(&points, 0.0, crop, size(1280, 720), &mut out).unwrap();
        let expected = 200.0 * factor;
        assert!(
            (out[0].z - expected).abs() <= expected * 1e-5,
            "{degrees} degrees: {} against {expected}",
            out[0].z
        );
    }
}

/// Counts `warn` events; enough of a subscriber for one test, with no
/// dependency beyond `tracing`.
struct WarnCounter(Arc<AtomicUsize>);

impl tracing::Subscriber for WarnCounter {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if *event.metadata().level() == tracing::Level::WARN {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
fn failure_reason_is_logged_once_until_a_frame_succeeds() {
    use InferenceError::{NonFinite, RunFailed};
    let warnings = Arc::new(AtomicUsize::new(0));
    let subscriber = WarnCounter(Arc::clone(&warnings));
    let mut log = FailureLog::default();
    // Two calls a frame; `Some` is the reason a call failed with, `None` a
    // call that succeeded (which does not touch the log).
    let frames = [
        [Some(RunFailed), None],
        [None, Some(RunFailed)],
        [Some(RunFailed), None],
        [None, None],
        [Some(RunFailed), None],
        [None, Some(RunFailed)],
        [Some(NonFinite), None],
    ];
    let mut after_each = Vec::new();
    tracing::subscriber::with_default(subscriber, || {
        for calls in frames {
            for reason in calls.into_iter().flatten() {
                log.record(reason);
            }
            log.frame_done();
            after_each.push(warnings.load(Ordering::SeqCst));
        }
    });
    assert_eq!(after_each, [1, 1, 1, 1, 2, 2, 3]);
}

#[test]
fn landmark_crop_debug_prints_no_value() {
    let printed = format!("{:?}", crop([123.25, 456.5], 789.75, 12.5));
    for digit in '0'..='9' {
        assert!(!printed.contains(digit), "{printed}");
    }
}

#[test]
fn a_frame_with_no_call_clears_the_remembered_reason() {
    let warnings = Arc::new(AtomicUsize::new(0));
    let subscriber = WarnCounter(Arc::clone(&warnings));
    let mut log = FailureLog::default();
    tracing::subscriber::with_default(subscriber, || {
        log.record(InferenceError::RunFailed);
        log.frame_done();
        // A frame with no landmark call at all: nothing failed in it.
        log.frame_done();
        log.record(InferenceError::RunFailed);
    });
    assert_eq!(warnings.load(Ordering::SeqCst), 2);
}

#[test]
fn decode_at_scale_two_maps_crop_pixel_i_to_frame_2i() {
    // A 512 px crop centred at (256, 256): crop pixel i is frame pixel 2i,
    // with pixel centres at integers. The half-pixel convention would give
    // 2i + 0.5.
    let crop = crop([256.0, 256.0], 512.0, 0.0);
    let mut points = centred_points();
    points[3 * 5] = 10.0;
    points[3 * 5 + 1] = 200.0;
    let mut out = blank_out();
    decode(&points, 0.0, crop, size(1280, 720), &mut out).unwrap();
    assert_eq!((out[5].x, out[5].y), (20.0, 400.0));
}
