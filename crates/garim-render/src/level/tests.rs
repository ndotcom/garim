// SPDX-License-Identifier: GPL-3.0-or-later
//! Unit tests of the scene level, on synthetic frames only.

use std::ops::Range;
use std::time::Duration;

use garim_core::test_support::fixed_generation;
use garim_core::{PixelFormat, PixelRect};
use proptest::prelude::*;

use super::*;

/// A BGRA picture owned by the test, with optional row padding.
struct Picture {
    width: u32,
    height: u32,
    stride: usize,
    bytes: Vec<u8>,
}

impl Picture {
    /// Every pixel the grey `level`; `padding` bytes of 0xFF after each row.
    fn grey_padded(width: u32, height: u32, padding: usize, level: u8) -> Picture {
        let stride = width as usize * 4 + padding;
        let mut picture = Picture {
            width,
            height,
            stride,
            bytes: vec![0xFF; stride * height as usize],
        };
        picture.paint(0..width, 0..height, [level; 3]);
        picture
    }

    fn grey(width: u32, height: u32, level: u8) -> Picture {
        Picture::grey_padded(width, height, 0, level)
    }

    /// Paints the pixels in `xs` x `ys` with `bgr`, alpha 0xFF.
    fn paint(&mut self, xs: Range<u32>, ys: Range<u32>, bgr: [u8; 3]) {
        for y in ys {
            for x in xs.clone() {
                let at = y as usize * self.stride + x as usize * 4;
                self.bytes[at..at + 4].copy_from_slice(&[bgr[0], bgr[1], bgr[2], 0xFF]);
            }
        }
    }

    fn frame_in(&self, generation: u64, time: CaptureTime) -> Frame<'_> {
        let size = FrameSize::new(self.width, self.height).unwrap();
        Frame::new(
            PixelFormat::Bgra8,
            size,
            fixed_generation(generation),
            0,
            time,
            (&self.bytes, self.stride),
        )
        .unwrap()
    }

    fn frame(&self, time: CaptureTime) -> Frame<'_> {
        self.frame_in(1, time)
    }

    fn measure(&self, regions: &[CoverRegion]) -> Option<u16> {
        measure(&self.frame(at_micros(0)), regions)
    }
}

fn at_micros(micros: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_micros(micros))
}

/// The time of frame `index` at `fps`, in whole nanoseconds.
fn frame_time(index: u64, fps: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_nanos(index * 1_000_000_000 / fps))
}

fn seconds(time: CaptureTime) -> f64 {
    time.as_duration().as_secs_f64()
}

fn region(x: i32, y: i32, width: u32, height: u32) -> CoverRegion {
    CoverRegion::new(
        PixelRect {
            x,
            y,
            width,
            height,
        },
        None,
        None,
    )
    .unwrap()
}

/// The table's entry for an sRGB byte, as a measured value.
fn linear(byte: u8) -> u16 {
    SRGB_TO_LINEAR[usize::from(byte)]
}

/// The sRGB byte whose linear value is nearest to `value`.
fn byte_nearest(value: f64) -> u8 {
    (0..=255_u8)
        .min_by(|&a, &b| {
            let da = (f64::from(linear(a)) - value).abs();
            let db = (f64::from(linear(b)) - value).abs();
            da.total_cmp(&db)
        })
        .unwrap()
}

/// A level that is already following, at `factor`, with its last
/// measurement at `last`.
fn following_at(factor: f32, last: CaptureTime) -> SceneLevel {
    SceneLevel {
        generation: Some(fixed_generation(1)),
        factor,
        last_time: Some(last),
        run: None,
        first: Some(last),
        following: true,
    }
}

/// Feeds a 16 x 16 grey frame of `byte` at frames `frames` of `fps`.
fn feed_grey(level: &mut SceneLevel, byte: u8, frames: Range<u64>, fps: u64) {
    let picture = Picture::grey(16, 16, byte);
    for index in frames {
        level.observe(&picture.frame(frame_time(index, fps)), &[]);
    }
}

/// Whether `factor` lies within the dead band of `target`.
fn within_band(factor: f32, target: f32) -> bool {
    (target - factor).abs() * 32.0 <= factor
}

// --- the table ---

#[test]
fn the_table_is_the_srgb_transfer_function() {
    for (byte, &entry) in SRGB_TO_LINEAR.iter().enumerate() {
        let s = byte as f64 / 255.0;
        let linear = if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        };
        let expected = (linear * 4095.0 + 0.5).floor();
        assert_eq!(f64::from(entry), expected, "entry {byte}");
    }
    // The near-tie the design names: 328.5002 rounds up.
    assert_eq!(SRGB_TO_LINEAR[80], 329);
}

#[test]
fn the_table_is_monotone() {
    assert!(SRGB_TO_LINEAR.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!((SRGB_TO_LINEAR[0], SRGB_TO_LINEAR[255]), (0, MAX_LEVEL));
}

// --- the measurement ---

#[test]
fn measure_returns_the_statistic_otherwise() {
    // A uniform grey frame: every sample is the table's entry.
    assert_eq!(Picture::grey(40, 40, 128).measure(&[]), Some(884));
    // BGRA order and the Rec. 709 weights: pure red, green, blue.
    for (bgr, expected) in [([0, 0, 255], 871), ([0, 255, 0], 2929), ([255, 0, 0], 296)] {
        let mut picture = Picture::grey(40, 40, 0);
        picture.paint(0..40, 0..40, bgr);
        assert_eq!(picture.measure(&[]), Some(expected), "{bgr:?}");
    }
    // 100 samples (10 x 10). Ten bright samples, a tenth, leave p90 at the
    // grey; an eleventh moves it to the bright value.
    let mut picture = Picture::grey(40, 40, 128);
    picture.paint(36..40, 0..40, [255; 3]);
    assert_eq!(picture.measure(&[]), Some(884));
    picture.paint(32..33, 0..1, [255; 3]);
    assert_eq!(picture.measure(&[]), Some(MAX_LEVEL));
}

#[test]
fn measure_returns_none_for_each_hold_reason() {
    // One row of 100 samples; the region (19 + 29 * 9 = 280) excludes the
    // samples at x < 280: 70 of them, leaving exactly 0.30.
    let picture = Picture::grey(400, 4, 128);
    // x = 280 is the excluded area's right edge and on the grid: this case
    // pins the production code's half-open column test.
    assert_eq!(picture.measure(&[region(19, 0, 216, 24)]), Some(884));
    // Up to x < 284: 71 excluded, 29 left, under 0.30.
    assert_eq!(picture.measure(&[region(23, 0, 216, 24)]), None);

    // 64 regions are measured; 65 hold rather than leave one out.
    let corner = region(0, 0, 1, 1);
    let picture = Picture::grey(400, 400, 128);
    assert_eq!(picture.measure(&[corner; 64]), Some(884));
    assert_eq!(picture.measure(&[corner; 65]), None);

    // A black frame holds; the darkest grey that is not black does not.
    assert_eq!(Picture::grey(40, 40, 0).measure(&[]), None);
    assert_eq!(Picture::grey(40, 40, 1).measure(&[]), Some(1));

    // Under 4 x 4 holds; 4 x 4 is measured.
    assert_eq!(Picture::grey(3, 40, 128).measure(&[]), None);
    assert_eq!(Picture::grey(40, 3, 128).measure(&[]), None);
    assert_eq!(Picture::grey(4, 4, 128).measure(&[]), Some(884));
}

#[test]
fn excluded_span_matches_the_rationals() {
    let size = FrameSize::new(1280, 960).unwrap();
    // Sides multiples of 24: every edge is exact. Centre (600, 384);
    // x = 600 -+ 17/24 * 240; y from 384 - 3/4 * 288 to 384 + 13/12 * 288.
    assert_eq!(
        excluded(&region(480, 240, 240, 288), size),
        Some(Span {
            left: 430,
            right: 770,
            top: 168,
            bottom: 696,
        })
    );
    // Odd sides round outward. Centre (112.5, 112.5): 94.79 .. 130.21 and
    // 93.75 .. 139.58.
    assert_eq!(
        excluded(&region(100, 100, 25, 25), size),
        Some(Span {
            left: 94,
            right: 131,
            top: 93,
            bottom: 140,
        })
    );
    // Clipped to the frame on every side.
    assert_eq!(
        excluded(&region(-20, -20, 1400, 1000), size),
        Some(Span {
            left: 0,
            right: 1280,
            top: 0,
            bottom: 960,
        })
    );
    // Wholly outside the frame: nothing excluded.
    assert_eq!(excluded(&region(2000, 0, 24, 24), size), None);
    assert_eq!(excluded(&region(0, -400, 24, 24), size), None);
}

/// The box rule, rounded outward: the area around a detector box kept out
/// of the statistic, before any cover margin is added.
/// x in [cx - 0.85 w, cx + 0.85 w], y in [cy - 0.9 h, cy + 1.3 h].
fn box_rule(face: PixelRect) -> (i64, i64, i64, i64) {
    let (w, h) = (i64::from(face.width), i64::from(face.height));
    let (c2x, c2y) = (2 * i64::from(face.x) + w, 2 * i64::from(face.y) + h);
    // In twentieths: cx = 10 c2x / 20, 0.85 w = 17 w / 20, and so on.
    (
        (10 * c2x - 17 * w).div_euclid(20),
        -(-(10 * c2x + 17 * w)).div_euclid(20),
        (10 * c2y - 18 * h).div_euclid(20),
        -(-(10 * c2y + 26 * h)).div_euclid(20),
    )
}

#[test]
fn a_snug_region_excludes_the_box_rule() {
    let size = FrameSize::new(1280, 960).unwrap();
    let five = std::num::NonZeroU32::new(5).unwrap();
    // A 200 x 240 box: Snug's growth (6/5, the policy's own rounding) is
    // exact, and the excluded area is exactly the box rule.
    let face = PixelRect {
        x: 400,
        y: 300,
        width: 200,
        height: 240,
    };
    let span = excluded(
        &CoverRegion::new(face.scaled_about_centre(6, five), None, None).unwrap(),
        size,
    )
    .unwrap();
    let (left, right, top, bottom) = box_rule(face);
    assert_eq!((left, right, top, bottom), (330, 670, 204, 732));
    assert_eq!(
        span,
        Span {
            left: 330,
            right: 670,
            top: 204,
            bottom: 732,
        }
    );
    // A 101 x 105 box: a superset by at most 2 px a side.
    let face = PixelRect {
        x: 301,
        y: 203,
        width: 101,
        height: 105,
    };
    let span = excluded(
        &CoverRegion::new(face.scaled_about_centre(6, five), None, None).unwrap(),
        size,
    )
    .unwrap();
    let (left, right, top, bottom) = box_rule(face);
    let spans = [
        (left - i64::from(span.left), "left"),
        (i64::from(span.right) - right, "right"),
        (top - i64::from(span.top), "top"),
        (i64::from(span.bottom) - bottom, "bottom"),
    ];
    for (outward, side) in spans {
        assert!((0..=2).contains(&outward), "{side}: {outward} px");
    }
}

#[test]
fn level_reads_the_whole_frame_when_there_is_no_region() {
    // Eleven bright samples of 100, in the first row and column and in the
    // far corner: every part of the frame is read.
    let mut picture = Picture::grey(40, 40, 128);
    picture.paint(0..40, 0..1, [255; 3]);
    picture.paint(36..37, 36..37, [255; 3]);
    assert_eq!(picture.measure(&[]), Some(MAX_LEVEL));
    let mut picture = Picture::grey(40, 40, 128);
    picture.paint(0..1, 0..40, [255; 3]);
    picture.paint(36..37, 36..37, [255; 3]);
    assert_eq!(picture.measure(&[]), Some(MAX_LEVEL));
}

/// A 160 x 160 grey frame with a region whose excluded area is
/// x 30..98, y 28..116 (374 of 1600 samples).
const SCENE_REGION: (i32, i32, u32, u32) = (40, 40, 48, 48);

fn scene_region() -> CoverRegion {
    let (x, y, w, h) = SCENE_REGION;
    region(x, y, w, h)
}

#[test]
fn level_ignores_what_is_inside_a_cover_region() {
    let size = FrameSize::new(160, 160).unwrap();
    assert_eq!(
        excluded(&scene_region(), size),
        Some(Span {
            left: 30,
            right: 98,
            top: 28,
            bottom: 116,
        })
    );
    let plain = Picture::grey(160, 160, 128);
    let mut bright_inside = Picture::grey(160, 160, 128);
    bright_inside.paint(30..98, 28..116, [255; 3]);
    // Bright enough to move the statistic when nothing is excluded...
    assert_eq!(bright_inside.measure(&[]), Some(MAX_LEVEL));
    // ...and invisible to it inside the region's area.
    assert_eq!(bright_inside.measure(&[scene_region()]), Some(884));
    assert_eq!(plain.measure(&[scene_region()]), Some(884));
    // One grid column right of the area is read again.
    let mut bright_beside = Picture::grey(160, 160, 128);
    bright_beside.paint(30..98, 28..116, [255; 3]);
    bright_beside.paint(98..160, 0..160, [255; 3]);
    assert_eq!(bright_beside.measure(&[scene_region()]), Some(MAX_LEVEL));
}

#[test]
fn span_contains_is_half_open() {
    let span = Span {
        left: 30,
        right: 98,
        top: 28,
        bottom: 116,
    };
    assert!(span.contains(30, 28));
    assert!(span.contains(97, 115));
    for (x, y) in [(98, 28), (30, 116), (29, 28), (30, 27)] {
        assert!(!span.contains(x, y), "({x}, {y})");
    }
}

#[test]
fn row_ranges_are_those_of_the_spans_containing_the_row() {
    let span = |left, right, top, bottom| {
        Some(Span {
            left,
            right,
            top,
            bottom,
        })
    };
    let spans = [
        span(30, 98, 28, 116),
        None,
        span(0, 10, 100, 200),
        span(50, 60, 0, 29),
    ];
    let mut ranges = [(0, 0); CoverPolicy::MAX_REGIONS];
    let mut at = |y| {
        let count = row_ranges(&spans, y, &mut ranges);
        ranges[..count].to_vec()
    };
    assert_eq!(at(0), [(50, 60)]);
    assert_eq!(at(28), [(30, 98), (50, 60)]);
    assert_eq!(at(115), [(30, 98), (0, 10)]);
    assert_eq!(at(116), [(0, 10)]);
    assert_eq!(at(200), []);
    assert_eq!(at(5000), []);
    // As many entries as spans containing the row, never more.
    let all = [span(0, 4, 0, 4); CoverPolicy::MAX_REGIONS];
    assert_eq!(row_ranges(&all, 3, &mut ranges), CoverPolicy::MAX_REGIONS);
    assert_eq!(row_ranges(&all[..3], 3, &mut ranges), 3);
}

#[test]
fn row_padding_is_never_read() {
    let plain = Picture::grey(40, 40, 128);
    let padded = Picture::grey_padded(40, 40, 16 * 4, 128);
    assert_eq!(padded.measure(&[]), plain.measure(&[]));
    assert_eq!(padded.measure(&[]), Some(884));
}

// --- the factor ---

#[test]
fn observe_follows_the_light_outside_the_regions_only() {
    // A dark grey scene (target at the floor) with a bright area of 242
    // samples (over a tenth of the 1226 measured) on grid columns and rows.
    let settled = |picture: &Picture| {
        let mut level = SceneLevel::new();
        for index in 0..150 {
            level.observe(&picture.frame(frame_time(index, 30)), &[scene_region()]);
        }
        level.factor()
    };
    let mut inside = Picture::grey(160, 160, 60);
    inside.paint(32..76, 28..116, [160; 3]);
    let mut outside = Picture::grey(160, 160, 60);
    outside.paint(100..160, 0..40, [160; 3]);

    let dark = target_for(linear(60));
    let bright = target_for(linear(160));
    assert!(bright - dark > 0.2, "the fixture tells the two apart");
    assert!(within_band(settled(&inside), dark), "{}", settled(&inside));
    assert!(
        within_band(settled(&outside), bright),
        "{}",
        settled(&outside)
    );
}

/// Feeds 30 fps grey frames of `byte_at(index)` and returns the index of
/// the first frame after which the factor is no longer exactly 1.
fn first_moved_frame(byte_at: impl Fn(u64) -> u8) -> u64 {
    let mut level = SceneLevel::new();
    for index in 0..120 {
        let picture = Picture::grey(16, 16, byte_at(index));
        level.observe(&picture.frame(frame_time(index, 30)), &[]);
        if level.factor() != 1.0 {
            return index;
        }
    }
    panic!("the level never followed");
}

/// Frames in 0.5 s at 30 fps.
const SETTLE_FRAMES: u64 = 15;

#[test]
fn the_factor_is_one_until_the_statistic_has_settled() {
    // A real camera's exposure steps after a change of light, as measured
    // (ADR-0025 will record it): a step every 0.1 s for 1.5 s, 1.3 stops in
    // all, then still from frame 45.
    let start = f64::from(linear(100));
    let moved = first_moved_frame(|index| {
        let step = (index / 3).min(15) as f64;
        byte_nearest(start * 2_f64.powf(1.3 * step / 15.0))
    });
    // The run starts on the last step (each step is over 1/32) and lasts
    // 0.5 s before the factor moves.
    assert_eq!(moved, 45 + SETTLE_FRAMES);
}

#[test]
fn a_smooth_exposure_ramp_does_not_settle_early() {
    // 0.029 stop per frame for 1.5 s at 30 fps, then still from frame 45.
    let start = f64::from(linear(100));
    let ramp_end = 45;
    let moved = first_moved_frame(|index| {
        byte_nearest(start * 2_f64.powf(0.029 * index.min(ramp_end) as f64))
    });
    // A run may start on the ramp's second-to-last frame, no earlier: the
    // factor is exactly 1 until (ramp end + 0.5 s - one frame), and for at
    // least 0.4 s (12 frames) after the ramp's end.
    assert!(
        moved >= ramp_end + SETTLE_FRAMES - 1,
        "moved at frame {moved}"
    );
    assert!(moved - ramp_end >= 12, "moved at frame {moved}");
    assert!(
        moved <= ramp_end + SETTLE_FRAMES + 2,
        "moved at frame {moved}"
    );
}

#[test]
fn a_statistic_that_never_settles_is_followed_after_the_limit() {
    // Alternating 522 and 639 (22 % apart): no run lasts two frames.
    let pictures = [Picture::grey(16, 16, 100), Picture::grey(16, 16, 110)];
    let mut level = SceneLevel::new();
    for index in 0..120 {
        let time = frame_time(index, 30);
        level.observe(&pictures[(index % 2) as usize].frame(time), &[]);
        if seconds(time) < 3.0 {
            assert_eq!(level.factor(), 1.0, "frame {index}");
        } else {
            assert!(level.factor() < 1.0, "frame {index}: {}", level.factor());
            return;
        }
    }
    panic!("the limit was never reached");
}

#[test]
fn the_factor_follows_half_of_the_scene() {
    // F / F_ANCHOR = 1541 / 4095 / 0.5878 = 0.640.
    let value = linear(165);
    let ratio = f32::from(value) / 4095.0 / F_ANCHOR;
    assert!((ratio - 0.64).abs() < 0.001, "{ratio}");
    let (expected, other) = if HALF { (0.8, 0.64) } else { (0.64, 0.8) };
    let mut level = SceneLevel::new();
    feed_grey(&mut level, 165, 0..150, 30);
    assert!(within_band(level.factor(), expected), "{}", level.factor());
    assert!(!within_band(level.factor(), other), "{}", level.factor());
}

#[test]
fn halving_the_scene_moves_the_factor_by_the_followed_share_between_the_clamps() {
    let share = if HALF { 0.5 } else { 1.0 };
    // k = 1 stop (2011 -> 1008) and k = 0.5 stop (2011 -> 1420).
    for (bright, dark) in [(186_u8, 136_u8), (186, 159)] {
        let settled = |byte: u8| {
            let mut level = SceneLevel::new();
            feed_grey(&mut level, byte, 0..150, 30);
            level.factor()
        };
        let scene = f64::from(linear(dark)) / f64::from(linear(bright));
        let expected = scene.powf(share);
        let factor_ratio = f64::from(settled(dark)) / f64::from(settled(bright));
        for byte in [bright, dark] {
            let target = target_for(linear(byte));
            assert!(
                target > FLOOR && target < 1.0,
                "byte {byte} is between the clamps"
            );
        }
        assert!(
            (factor_ratio - expected).abs() < 0.04,
            "{bright}->{dark}: {factor_ratio} vs {expected}"
        );
        assert!(
            (factor_ratio - scene).abs() > 0.08,
            "the test tells the share from identity"
        );
    }
}

#[test]
fn a_change_inside_the_dead_band_moves_nothing() {
    // Target 0.800 for byte 165; 0.78 is within 1/32 of it.
    let picture = Picture::grey(16, 16, 165);
    let mut level = following_at(0.78, frame_time(0, 30));
    level.observe(&picture.frame(frame_time(1, 30)), &[]);
    assert_eq!(level.factor(), 0.78);
    assert_eq!(level.last_time, Some(frame_time(1, 30)));
}

#[test]
fn a_change_outside_the_dead_band_moves() {
    let picture = Picture::grey(16, 16, 165);
    let mut level = following_at(0.70, frame_time(0, 30));
    level.observe(&picture.frame(frame_time(1, 30)), &[]);
    assert!(
        level.factor() > 0.70 && level.factor() < 0.8,
        "{}",
        level.factor()
    );
}

/// Steps a following level from 1 toward the target of byte 136 at `fps`
/// and checks every update moves at most a x the gap; returns
/// (time, factor) after each.
fn step_down(fps: u64, frames: u64) -> Vec<(f64, f32)> {
    let target = target_for(linear(136));
    let picture = Picture::grey(16, 16, 136);
    let mut level = following_at(1.0, frame_time(0, fps));
    let mut trace = Vec::new();
    for index in 1..=frames {
        let before = level.factor();
        level.observe(&picture.frame(frame_time(index, fps)), &[]);
        let dt = (1.0 / fps as f32).min(0.1);
        let most = dt / (TAU + dt) * (before - target);
        assert!(
            before - level.factor() <= most + 1e-6,
            "frame {index} jumped"
        );
        trace.push((seconds(frame_time(index, fps)), level.factor()));
    }
    trace
}

#[test]
fn a_step_is_taken_gradually() {
    let target = target_for(linear(136));
    for fps in [30, 15] {
        let trace = step_down(fps, 3 * fps);
        let (_, at_first) = trace[0];
        assert!(at_first < 1.0, "{fps} fps: the first update moves");
        for &(time, factor) in &trace {
            if time >= 1.5 {
                assert!(
                    within_band(factor, target),
                    "{fps} fps at {time} s: {factor}"
                );
            }
        }
    }
}

#[test]
fn a_level_at_five_fps_follows_a_step_slowly_and_without_a_jump() {
    let target = target_for(linear(136));
    // step_down checks no update moves more than 0.1 / (TAU + 0.1) of the
    // gap.
    let trace = step_down(5, 20);
    let factor_at = |at: f64| trace.iter().find(|(time, _)| *time >= at).unwrap().1;
    assert!(
        (factor_at(1.5) - target).abs() > 0.05 * target,
        "slower than at 30 fps"
    );
    assert!(
        (factor_at(3.5) - target).abs() <= 0.05 * target,
        "{}",
        factor_at(3.5)
    );
}

#[test]
fn a_long_gap_does_not_make_the_factor_jump() {
    let target = target_for(linear(136));
    let picture = Picture::grey(16, 16, 136);
    let mut level = following_at(1.0, at_micros(1_000_000));
    level.observe(&picture.frame(at_micros(21_000_000)), &[]);
    let most = 0.1 / (TAU + 0.1) * (1.0 - target);
    let moved = 1.0 - level.factor();
    assert!(
        moved > 0.0 && moved <= most + 1e-6,
        "moved {moved}, at most {most}"
    );
}

#[test]
fn a_backward_or_zero_time_step_changes_nothing_and_keeps_the_last_time() {
    let dark = Picture::grey(16, 16, 136);
    let last = at_micros(1_000_000);
    for time in [last, at_micros(999_999), at_micros(0)] {
        let mut level = following_at(1.0, last);
        let before = level;
        level.observe(&dark.frame(time), &[]);
        assert_eq!(level, before, "at {time:?}");
    }
    // While settling too: the run is not touched.
    let mut level = SceneLevel::new();
    feed_grey(&mut level, 136, 0..3, 30);
    let before = level;
    level.observe(&Picture::grey(16, 16, 200).frame(frame_time(2, 30)), &[]);
    assert_eq!(level, before);
}

#[test]
fn a_new_capture_generation_resets_the_level() {
    let dark = Picture::grey(16, 16, 136);
    let mut level = SceneLevel::new();
    feed_grey(&mut level, 136, 0..150, 30);
    assert!(level.factor() < 1.0);
    let time = frame_time(150, 30);
    level.observe(&dark.frame_in(2, time), &[]);
    let mut fresh = SceneLevel::new();
    fresh.observe(&dark.frame_in(2, time), &[]);
    assert_eq!(level, fresh);
    assert_eq!(level.factor(), 1.0);
}

#[test]
fn a_new_generation_with_an_earlier_time_resets_and_measures() {
    let dark = Picture::grey(16, 16, 136);
    let mut level = SceneLevel::new();
    feed_grey(&mut level, 136, 0..150, 30);
    assert!(level.factor() < 1.0);
    // Another generation's clock may restart: a time before the last
    // measurement must not be refused as a backward step.
    let earlier = frame_time(10, 30);
    assert!(Some(earlier) < level.last_time);
    level.observe(&dark.frame_in(2, earlier), &[]);
    let mut fresh = SceneLevel::new();
    fresh.observe(&dark.frame_in(2, earlier), &[]);
    assert_eq!(level, fresh);
    assert_eq!(level.last_time, Some(earlier));
}

#[test]
fn reset_returns_to_the_base() {
    let mut level = SceneLevel::new();
    feed_grey(&mut level, 136, 0..150, 30);
    assert!(level.following && level.factor() < 1.0);
    level.reset();
    assert_eq!(level, SceneLevel::new());
    assert_eq!(level.factor(), 1.0);
}

#[test]
fn holds_neither_extend_nor_break_a_run() {
    let grey = Picture::grey(16, 16, 136);
    let black = Picture::grey(16, 16, 0);
    // Three measurements, held frames to 0.6 s, then a fourth: four
    // measurements are not five, so the holds did not count.
    let mut level = SceneLevel::new();
    feed_grey(&mut level, 136, 0..3, 30);
    for index in 3..18 {
        level.observe(&black.frame(frame_time(index, 30)), &[]);
    }
    assert_eq!(level.run.map(|run| run.count), Some(3));
    level.observe(&grey.frame(frame_time(18, 30)), &[]);
    assert!(!level.following);
    // A fifth, still from the run's start at 0 s: the holds did not
    // restart it, so it has lasted 0.63 s with five measurements.
    level.observe(&grey.frame(frame_time(19, 30)), &[]);
    assert!(level.following);
    assert_eq!(level.run.map(|run| run.start_time), Some(frame_time(0, 30)));
}

#[test]
fn settle_compares_in_u32() {
    let mut level = SceneLevel::new();
    assert!(!level.settle(4000, at_micros(0)));
    assert!(!level.settle(10, at_micros(1)));
    assert_eq!(
        level.run,
        Some(Run {
            start_value: 10,
            start_time: at_micros(1),
            count: 1,
        })
    );
    // The count saturates.
    level.run = Some(Run {
        start_value: 10,
        start_time: at_micros(1),
        count: u16::MAX,
    });
    level.settle(10, at_micros(2));
    assert_eq!(level.run.map(|run| run.count), Some(u16::MAX));
}

#[test]
fn the_first_following_update_with_no_last_time_does_not_move() {
    let mut level = SceneLevel {
        last_time: None,
        ..following_at(1.0, at_micros(0))
    };
    let time = at_micros(500_000);
    level.observe(&Picture::grey(16, 16, 136).frame(time), &[]);
    assert_eq!(level.factor(), 1.0);
    assert_eq!(level.last_time, Some(time));
}

#[test]
fn a_non_finite_factor_returns_to_the_base() {
    let mut level = following_at(f32::NAN, at_micros(0));
    level.observe(&Picture::grey(16, 16, 136).frame(at_micros(33_333)), &[]);
    assert_eq!(level.factor(), 1.0);
    assert!(!level.following);
}

proptest! {
    #[test]
    fn the_factor_never_leaves_floor_to_one(
        steps in proptest::collection::vec((any::<u8>(), 0_u64..500_000), 1..200),
    ) {
        let pictures: Vec<Picture> = (0..=255).map(|byte| Picture::grey(4, 4, byte)).collect();
        let mut level = SceneLevel::new();
        let mut time = 0;
        for (byte, step) in steps {
            time += step;
            level.observe(&pictures[usize::from(byte)].frame(at_micros(time)), &[]);
            prop_assert!(level.factor() >= FLOOR && level.factor() <= 1.0, "{}", level.factor());
        }
    }

    #[test]
    fn no_frame_region_or_time_makes_observe_panic_or_leave_the_range(
        (width, height, stride, bytes) in (1_u32..24, 1_u32..24, 0_usize..9).prop_flat_map(
            |(width, height, padding)| {
                let stride = width as usize * 4 + padding;
                let len = stride * height as usize;
                (Just(width), Just(height), Just(stride), proptest::collection::vec(any::<u8>(), len))
            }
        ),
        regions in proptest::collection::vec((-40_i32..40, -40_i32..40, 1_u32..60, 1_u32..60), 0..71),
        steps in proptest::collection::vec((-1_000_000_i64..4_000_000, 0_usize..71, 1_u64..3), 1..12),
    ) {
        let size = FrameSize::new(width, height).unwrap();
        let regions: Vec<CoverRegion> =
            regions.iter().map(|&(x, y, w, h)| region(x, y, w, h)).collect();
        let mut level = SceneLevel::new();
        let mut time = 4_000_000_i64;
        for (step, count, generation) in steps {
            time = (time + step).max(0);
            let frame = Frame::new(
                PixelFormat::Bgra8,
                size,
                fixed_generation(generation),
                0,
                at_micros(time as u64),
                (&bytes, stride),
            )
            .unwrap();
            level.observe(&frame, &regions[..count.min(regions.len())]);
            let factor = level.factor();
            prop_assert!(factor.is_finite() && (FLOOR..=1.0).contains(&factor), "{factor}");
        }
    }
}
