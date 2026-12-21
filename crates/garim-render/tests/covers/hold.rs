// SPDX-License-Identifier: GPL-3.0-or-later
//! Helpers for the health-mask style's hold (`RenderSettings::mask_hold`):
//! regions with a draw choice, plans with a stand request, and a run
//! through `compose` that shows whether the cover stood.

use std::time::Duration;

use garim_core::test_support::{
    fake_plan, fake_plan_standing, fixed_generation, region_drawn, set_not_for_freeze,
};
use garim_core::{
    CaptureTime, CoverRegion, CoverStyle, FaceLandmarks, Fallback, FrameBuffer, LandmarkPoint,
    OutputLoan, PixelRect, PolicyConfig, PolicyOutput, RegionDraw, Slot, TrackId, compose,
};
use garim_render::{FrameCover, RenderSettings};

use crate::common::*;

/// 마스크 with the hold switched on.
pub fn mask_hold() -> RenderSettings {
    RenderSettings {
        mask_hold: true,
        ..settings(CoverStyle::Mask)
    }
}

/// Landmarks about the centre of `rect`, as a detected face carries.
pub fn landmarks_in(rect: PixelRect) -> FaceLandmarks {
    let (cx, cy) = (
        rect.x + rect.width as i32 / 2,
        rect.y + rect.height as i32 / 2,
    );
    let point = |x, y| LandmarkPoint { x, y };
    FaceLandmarks {
        right_eye: point(cx - 3, cy - 2),
        left_eye: point(cx + 3, cy - 2),
        nose_tip: point(cx, cy),
        mouth_right: point(cx - 2, cy + 3),
        mouth_left: point(cx + 2, cy + 3),
    }
}

/// A detected face of track `id` drawn `draw`: it carries landmarks.
pub fn detected_as(rect: PixelRect, id: u32, draw: RegionDraw) -> CoverRegion {
    region_drawn(rect, Some(TrackId(id)), Some(landmarks_in(rect)), draw).unwrap()
}

/// A held face of track `id` drawn blurred: no landmarks.
pub fn held_blur(rect: PixelRect, id: u32) -> CoverRegion {
    region_drawn(rect, Some(TrackId(id)), None, RegionDraw::Blur).unwrap()
}

pub const MASK: RegionDraw = RegionDraw::Mask(Slot::First);

/// The same regions drawn `AsStyle`, as a plan of `CoverPolicy::update`
/// carries them.
pub fn as_style(regions: &[CoverRegion]) -> Vec<CoverRegion> {
    regions
        .iter()
        .map(|r| CoverRegion::new(r.rect(), r.track(), r.landmarks()).unwrap())
        .collect()
}

pub fn time(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// The frame one step draws: its capture generation and time.
#[derive(Clone, Copy)]
pub struct At {
    pub generation: u64,
    pub time: Duration,
}

pub fn at_ms(millis: u64) -> At {
    At {
        generation: 1,
        time: time(millis),
    }
}

/// What one `compose` call made: every pixel, whether the cover stood,
/// the sealed policy and the fallback.
#[derive(Debug)]
pub struct Shot {
    pub pixels: Vec<[u8; 4]>,
    pub stood: bool,
    pub policy: PolicyOutput,
    pub fallback: Option<Fallback>,
}

/// Composes `camera` at `at` under `policy` and `regions`, with a stand
/// request for `not_before` when it is given, through the real `compose`
/// (so a report the plan does not allow shows as `CoverFailed`).
pub fn shot(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    at: At,
    policy: PolicyOutput,
    regions: &[CoverRegion],
    not_before: Option<Duration>,
) -> Shot {
    shot_of(cover, camera, at, (policy, regions, not_before), false)
}

/// As `shot`, with the plan marked as one made while the policy held a
/// record that does not count (the freeze guard of ADR-0004's second
/// amendment of 2026-12-20), so it may never be frozen.
pub fn guarded_shot(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    at: At,
    policy: PolicyOutput,
    regions: &[CoverRegion],
    not_before: Option<Duration>,
) -> Shot {
    shot_of(cover, camera, at, (policy, regions, not_before), true)
}

fn shot_of(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    at: At,
    (policy, regions, not_before): (PolicyOutput, &[CoverRegion], Option<Duration>),
    guarded: bool,
) -> Shot {
    let frame = camera.frame(
        fixed_generation(at.generation),
        0,
        CaptureTime::from_duration(at.time),
    );
    let mut plan = match not_before {
        Some(t) => fake_plan_standing(
            frame.stamp(),
            policy,
            regions,
            CaptureTime::from_duration(t),
        ),
        None => fake_plan(frame.stamp(), policy, regions),
    };
    if guarded {
        set_not_for_freeze(&mut plan);
    }
    let mut slot = uniform(camera.size(), [0; 4]);
    let output = compose(
        frame,
        &plan,
        &PolicyConfig::default(),
        cover,
        OutputLoan::new(slot.frame_mut()),
    );
    let (bytes, stride) = output.plane();
    let (width, height) = (output.size().width(), output.size().height());
    let pixels = (0..height as usize)
        .flat_map(|y| (0..width as usize).map(move |x| (x, y)))
        .map(|(x, y)| bytes[y * stride + 4 * x..][..4].try_into().unwrap())
        .collect();
    Shot {
        pixels,
        stood: output.stood(),
        policy: output.policy(),
        fallback: output.fallback(),
    }
}

/// What a new cover of `settings` draws for the plan, with no request and
/// no history: the live drawing of that plan.
pub fn live(
    settings: RenderSettings,
    camera: &FrameBuffer,
    at: At,
    policy: PolicyOutput,
    regions: &[CoverRegion],
) -> Vec<[u8; 4]> {
    let mut fresh = cover(camera.size(), settings);
    let drawn = shot(&mut fresh, camera, at, policy, regions, None);
    assert_eq!(drawn.fallback, None, "the live drawing failed");
    drawn.pixels
}

/// A camera picture other than `pattern`, so a frame drawn from it
/// differs everywhere.
pub fn other_camera(size: garim_core::FrameSize) -> FrameBuffer {
    filled(size, |x, y| {
        [(3 * x) as u8, (5 * y) as u8, (x ^ y) as u8 ^ 0x44, 0x80]
    })
}
