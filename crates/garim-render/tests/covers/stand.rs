// SPDX-License-Identifier: GPL-3.0-or-later
//! The standing picture of the health-mask style (ADR-0004, amendment of
//! 2026-12-05; `Cover`'s paragraph on which frame may stand): which frame
//! the cover keeps, when it stands on it, and when it draws the plan live.
//! Every step runs through the real `compose`, so `stood` is what the
//! sealed frame says.

use std::time::Duration;

use garim_core::test_support::{fake_plan, fixed_generation, run_cover, run_cover_reporting};
use garim_core::{
    CaptureTime, CoverRegion, CoverStyle, FREEZE_BOUND, FaceLostSetting, FrameBuffer, PixelRect,
    PolicyOutput, RegionDraw,
};
use garim_render::{Bgr, FrameCover, RenderSettings};

use crate::common::*;
use crate::hold::*;

const FACE: PixelRect = PixelRect {
    x: 10,
    y: 8,
    width: 16,
    height: 18,
};
const NEAR: PixelRect = PixelRect {
    x: 22,
    y: 4,
    width: 12,
    height: 12,
};
const COVERED: PolicyOutput = PolicyOutput::Covered;

fn camera() -> FrameBuffer {
    pattern(size(40, 30))
}

/// A held face drawn blurred and a detected face drawn masked.
fn regions() -> Vec<CoverRegion> {
    vec![held_blur(NEAR, 2), detected_as(FACE, 1, MASK)]
}

/// Both faces detected, so a `Covered` frame of them counts for the
/// freeze.
fn all_detected() -> Vec<CoverRegion> {
    vec![
        detected_as(NEAR, 2, RegionDraw::Blur),
        detected_as(FACE, 1, MASK),
    ]
}

/// A live plan without a request: the frame the cover keeps.
fn keep(cover: &mut FrameCover, camera: &FrameBuffer, at: At) -> Shot {
    let drawn = shot(cover, camera, at, COVERED, &regions(), None);
    assert_eq!((drawn.fallback, drawn.stood), (None, false));
    drawn
}

/// A plan with a request for `not_before`.
fn request(cover: &mut FrameCover, camera: &FrameBuffer, at: At, not_before: Duration) -> Shot {
    let drawn = shot(cover, camera, at, COVERED, &regions(), Some(not_before));
    assert_eq!(drawn.fallback, None);
    drawn
}

/// `got` stood on `kept`.
fn assert_stood_on(got: &Shot, kept: &Shot) {
    assert!(got.stood, "drawn, not stood");
    assert_eq!(got.policy, COVERED);
    assert!(got.pixels == kept.pixels, "stood on another frame");
}

/// `got` is the plan drawn live on `camera` at `at`.
fn assert_live(got: &Shot, camera: &FrameBuffer, at: At) {
    assert!(!got.stood, "stood, not drawn");
    let expected = live(mask_hold(), camera, at, COVERED, &regions());
    assert!(got.pixels == expected, "not the live drawing");
}

/// A cover with the switch that kept `camera()` at `kept_at`.
fn kept_cover(kept_at: At) -> (FrameCover, Shot) {
    let camera = camera();
    let mut cover = cover(camera.size(), mask_hold());
    let kept = keep(&mut cover, &camera, kept_at);
    (cover, kept)
}

fn at_duration(time: Duration) -> At {
    At {
        generation: 1,
        time,
    }
}

const TICK: Duration = Duration::from_nanos(1);

#[test]
fn stand_uses_a_kept_frame_at_or_after_not_before_else_draws_live() {
    let other = other_camera(camera().size());
    let (mut cover, kept) = kept_cover(at_ms(1000));
    let got = request(&mut cover, &other, at_ms(1100), time(1000));
    assert_stood_on(&got, &kept);

    let (mut cover, _) = kept_cover(at_ms(1000));
    let got = request(&mut cover, &other, at_ms(1100), time(1000) + TICK);
    assert_live(&got, &other, at_ms(1100));
}

/// The frame a picture may stand on is never one drawn while covering was
/// off: with only such a frame since the cover began, a request draws the
/// plan live.
#[test]
fn a_not_covering_frame_is_never_kept_for_a_stand() {
    let camera = camera();
    let mut cover = cover(camera.size(), mask_hold());
    let drawn = shot(
        &mut cover,
        &camera,
        at_ms(1000),
        PolicyOutput::NotCovering,
        &[],
        None,
    );
    assert_eq!((drawn.fallback, drawn.stood), (None, false));
    let other = other_camera(camera.size());
    let got = request(&mut cover, &other, at_ms(1100), time(0));
    assert_live(&got, &other, at_ms(1100));
}

#[test]
fn render_refuses_a_kept_frame_older_than_60_s() {
    let other = other_camera(camera().size());
    let start = time(5000);
    let limit = start + FREEZE_BOUND;
    let (mut cover, kept) = kept_cover(at_duration(start));
    assert_stood_on(
        &request(&mut cover, &other, at_duration(limit), time(0)),
        &kept,
    );

    let (mut cover, _) = kept_cover(at_duration(start));
    let later = at_duration(limit + TICK);
    assert_live(&request(&mut cover, &other, later, time(0)), &other, later);

    // A frame captured before the kept one: its age is not known.
    let (mut cover, _) = kept_cover(at_duration(start));
    let before = at_duration(start - TICK);
    assert_live(
        &request(&mut cover, &other, before, time(0)),
        &other,
        before,
    );
}

/// A kept frame at 0; a request whose `not_before` is later is drawn and
/// sets the flag; a request the kept frame would fit is STILL drawn; a plan
/// without a request is kept; the next request stands on that new frame.
#[test]
fn once_live_was_drawn_for_a_stand_it_stays_live_until_a_non_stand_plan() {
    let camera = camera();
    let other = other_camera(camera.size());
    let (mut cover, _) = kept_cover(at_ms(0));
    assert_live(
        &request(&mut cover, &other, at_ms(10), time(5)),
        &other,
        at_ms(10),
    );
    assert_live(
        &request(&mut cover, &other, at_ms(20), time(0)),
        &other,
        at_ms(20),
    );
    let newer = keep(&mut cover, &other, at_ms(30));
    assert_stood_on(&request(&mut cover, &camera, at_ms(40), time(0)), &newer);
}

/// A plan the cover refuses inside its draw (`Covered` with no region,
/// which only `run_cover` can hand it).
fn fail_a_draw(cover: &mut FrameCover, camera: &FrameBuffer, at: At) {
    let frame = camera.frame(
        fixed_generation(at.generation),
        0,
        CaptureTime::from_duration(at.time),
    );
    let plan = fake_plan(frame.stamp(), COVERED, &[]);
    let mut out = uniform(camera.size(), [0; 4]);
    assert!(run_cover(cover, frame, &plan, out.frame_mut()).is_err());
}

/// An output of another size: refused before anything is drawn.
fn fail_on_size(cover: &mut FrameCover, camera: &FrameBuffer, at: At) {
    let frame = camera.frame(
        fixed_generation(at.generation),
        0,
        CaptureTime::from_duration(at.time),
    );
    let plan = fake_plan(frame.stamp(), COVERED, &regions());
    let mut out = uniform(size(20, 15), [0; 4]);
    assert!(run_cover(cover, frame, &plan, out.frame_mut()).is_err());
}

#[test]
fn failed_draw_of_a_live_plan_does_not_clear_the_sticky_flag() {
    let camera = camera();
    let other = other_camera(camera.size());
    let (mut cover, _) = kept_cover(at_ms(0));
    assert_live(
        &request(&mut cover, &other, at_ms(10), time(5)),
        &other,
        at_ms(10),
    );
    fail_a_draw(&mut cover, &other, at_ms(20));
    assert_live(
        &request(&mut cover, &other, at_ms(30), time(0)),
        &other,
        at_ms(30),
    );
}

/// A render error is a Neutral cause the policy never sees: after it no
/// request stands until a new live frame is kept.
#[test]
fn no_stand_on_a_kept_frame_from_before_a_render_error() {
    let camera = camera();
    let other = other_camera(camera.size());
    for fail in [fail_a_draw, fail_on_size] {
        let (mut cover, _) = kept_cover(at_ms(0));
        fail(&mut cover, &other, at_ms(10));
        assert_live(
            &request(&mut cover, &other, at_ms(20), time(0)),
            &other,
            at_ms(20),
        );
        let newer = keep(&mut cover, &other, at_ms(30));
        assert_stood_on(&request(&mut cover, &camera, at_ms(40), time(0)), &newer);
    }
}

#[test]
fn mask_hold_with_another_style_draws_that_style_and_never_stands() {
    let camera = camera();
    let other = other_camera(camera.size());
    for style in [CoverStyle::Mosaic, CoverStyle::Emoji] {
        let switched = RenderSettings {
            mask_hold: true,
            ..settings(style)
        };
        let mut cover = cover(camera.size(), switched);
        keep(&mut cover, &camera, at_ms(0));
        let got = request(&mut cover, &other, at_ms(10), time(0));
        assert!(!got.stood, "{style:?} stood");
        let plain = live(settings(style), &other, at_ms(10), COVERED, &regions());
        assert!(got.pixels == plain, "{style:?}: not its own style");
    }
}

#[test]
fn set_settings_style_change_never_stands_on_a_frame_of_the_old_style() {
    let camera = camera();
    let other = other_camera(camera.size());
    let (mut cover, _) = kept_cover(at_ms(0));
    cover.set_settings(RenderSettings {
        mask_hold: true,
        ..settings(CoverStyle::Mosaic)
    });
    cover.set_settings(mask_hold());
    assert_live(
        &request(&mut cover, &other, at_ms(10), time(0)),
        &other,
        at_ms(10),
    );

    // The switch turned off and on again in place: the same.
    let (mut cover, _) = kept_cover(at_ms(0));
    cover.set_settings(settings(CoverStyle::Mask));
    cover.set_settings(mask_hold());
    assert_live(
        &request(&mut cover, &other, at_ms(10), time(0)),
        &other,
        at_ms(10),
    );
}

/// A plan the policy never makes: a stand request on a plan that is not
/// `Covered` or `Holding`. The cover draws the plan and reports nothing
/// else than it would without the request.
#[test]
fn stand_request_on_a_freeze_or_face_not_found_plan_is_never_stood() {
    let camera = camera();
    let other = other_camera(camera.size());
    let both = RenderSettings {
        keep_covered: true,
        ..mask_hold()
    };
    for policy in every_policy().into_iter().skip(2) {
        let mut asked = cover(camera.size(), both);
        let mut plain = cover(camera.size(), both);
        shot(
            &mut asked,
            &camera,
            at_ms(0),
            COVERED,
            &all_detected(),
            None,
        );
        shot(
            &mut plain,
            &camera,
            at_ms(0),
            COVERED,
            &all_detected(),
            None,
        );
        let got = shot(&mut asked, &other, at_ms(10), policy, &[], Some(time(0)));
        let expected = shot(&mut plain, &other, at_ms(10), policy, &[], None);
        assert!(!got.stood, "{policy:?} stood");
        assert_eq!((got.policy, got.fallback), (expected.policy, None));
        assert!(got.pixels == expected.pixels, "{policy:?}");
    }
}

/// Which frame is kept, seen through the freeze (only an all-detected
/// frame) and through a later stand: never the live part of a plan with a
/// request; a `Holding` plan without one is kept.
#[test]
fn kept_only_from_covered_or_holding_plans_never_from_a_stands_live_part() {
    let camera = camera();
    let other = other_camera(camera.size());
    let both = RenderSettings {
        keep_covered: true,
        ..mask_hold()
    };
    let freeze = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    let mut cover = cover(camera.size(), both);
    let kept = shot(
        &mut cover,
        &camera,
        at_ms(0),
        COVERED,
        &all_detected(),
        None,
    );
    let asked = shot(
        &mut cover,
        &other,
        at_ms(10),
        COVERED,
        &all_detected(),
        Some(time(5)),
    );
    assert!(!asked.stood);
    let frozen = shot(&mut cover, &other, at_ms(20), freeze, &[], None);
    assert!(
        frozen.pixels == kept.pixels,
        "the request's live frame was kept"
    );

    let holding = PolicyOutput::Holding;
    let held = shot(&mut cover, &other, at_ms(30), holding, &regions(), None);
    let got = shot(
        &mut cover,
        &camera,
        at_ms(40),
        holding,
        &regions(),
        Some(time(0)),
    );
    assert!(got.stood, "the Holding frame was not kept");
    assert!(got.pixels == held.pixels);
}

#[test]
fn show_as_is_face_not_found_and_no_person_frames_are_never_kept() {
    let camera = camera();
    let other = other_camera(camera.size());
    let (mut cover, kept) = kept_cover(at_ms(0));
    for (i, policy) in every_policy().into_iter().skip(2).enumerate() {
        shot(&mut cover, &other, at_ms(10 + i as u64), policy, &[], None);
    }
    let got = request(&mut cover, &other, at_ms(100), time(0));
    assert_stood_on(&got, &kept);
}

#[test]
fn kept_not_used_across_generations() {
    let other = other_camera(camera().size());
    let (mut cover, _) = kept_cover(at_ms(0));
    let next = At {
        generation: 2,
        time: time(10),
    };
    assert_live(&request(&mut cover, &other, next, time(0)), &other, next);
    // Dropped, not hidden: the old generation does not find it either.
    assert_live(
        &request(&mut cover, &other, at_ms(20), time(0)),
        &other,
        at_ms(20),
    );
}

/// Without the switch a request and the draw choices change nothing: the
/// output is byte for byte what the same regions drawn `AsStyle` give.
#[test]
fn mask_hold_switch_off_ignores_requests_and_draw_choices() {
    let camera = camera();
    for style in EVERY_STYLE {
        let mut asked = cover_with(camera.size(), settings(style), artwork());
        let mut plain = cover_with(camera.size(), settings(style), artwork());
        for (i, (cam, not_before)) in [(&camera, None), (&camera, Some(time(0)))]
            .into_iter()
            .enumerate()
        {
            let at = at_ms(10 * i as u64);
            let got = shot(&mut asked, cam, at, COVERED, &regions(), not_before);
            let expected = shot(&mut plain, cam, at, COVERED, &as_style(&regions()), None);
            assert!(!got.stood, "{style:?}");
            assert!(got.pixels == expected.pixels, "{style:?} step {i}");
        }
    }
}

#[test]
fn a_new_cover_with_the_switch_can_stand_and_set_settings_alone_keeps_nothing() {
    let camera = camera();
    let other = other_camera(camera.size());
    let (mut cover_built, kept) = kept_cover(at_ms(0));
    assert_stood_on(
        &request(&mut cover_built, &other, at_ms(10), time(0)),
        &kept,
    );

    for built in [settings(CoverStyle::Mask), keeping(CoverStyle::Mask)] {
        let mut cover = cover(camera.size(), built);
        cover.set_settings(RenderSettings {
            keep_covered: built.keep_covered,
            ..mask_hold()
        });
        keep(&mut cover, &camera, at_ms(0));
        let got = request(&mut cover, &other, at_ms(10), time(0));
        assert_live(&got, &other, at_ms(10));
    }
}

/// The camera picture is one poisoned pixel: a stood frame holds none of
/// it, only the kept pixels.
#[test]
fn stood_frame_reads_no_camera_pixel() {
    const POISON: [u8; 4] = [0x99, 0x98, 0x97, 0xFF];
    let poisoned = uniform(camera().size(), POISON);
    let (mut cover, kept) = kept_cover(at_ms(0));
    let got = request(&mut cover, &poisoned, at_ms(10), time(0));
    assert_stood_on(&got, &kept);
    assert!(got.pixels.iter().all(|px| *px != POISON));
}

/// With the switch and the freeze's setting, one buffer serves both: the
/// freeze sends the kept frame only when every region of it was a
/// detected face, else the solid cover (a later live frame with a held
/// region replaces an all-detected one: the plan's cost 8).
#[test]
fn freeze_setting_uses_only_an_all_detected_kept_frame_else_solid() {
    let camera = camera();
    let other = other_camera(camera.size());
    let both = RenderSettings {
        keep_covered: true,
        ..mask_hold()
    };
    let mut cover = cover(camera.size(), both);
    let freeze = |cover: &mut FrameCover, millis| {
        let frame = other.frame(
            fixed_generation(1),
            0,
            CaptureTime::from_duration(time(millis)),
        );
        let plan = fake_plan(
            frame.stamp(),
            PolicyOutput::FaceNotFound(FaceLostSetting::Freeze),
            &[],
        );
        let mut out = uniform(camera.size(), [0; 4]);
        let (result, solid) = run_cover_reporting(cover, frame, &plan, out.frame_mut());
        result.unwrap();
        (out, solid)
    };
    shot(
        &mut cover,
        &camera,
        at_ms(0),
        PolicyOutput::Holding,
        &all_detected(),
        None,
    );
    let (out, solid) = freeze(&mut cover, 10);
    assert!(solid, "a Holding frame was frozen");
    assert_all(&out, whole(&out), WHOLE_FRAME_BLACK);

    let kept = shot(
        &mut cover,
        &camera,
        at_ms(20),
        COVERED,
        &all_detected(),
        None,
    );
    let (out, solid) = freeze(&mut cover, 30);
    assert!(!solid);
    let frozen: Vec<[u8; 4]> = positions(whole(&out))
        .map(|(x, y)| pixel(&out, x, y))
        .collect();
    assert!(frozen == kept.pixels);

    shot(&mut cover, &camera, at_ms(40), COVERED, &regions(), None);
    let (_, solid) = freeze(&mut cover, 50);
    assert!(
        solid,
        "an earlier all-detected frame outlived a later live one"
    );
}

/// The candidate rule's freeze guard (ADR-0004's amendment of 2026-12-20):
/// an all-detected `Covered` frame whose plan the policy marked is not
/// frozen (the freeze sends the solid cover), and a later stand request
/// may still stand on it.
#[test]
fn a_guarded_frame_is_not_frozen_and_may_still_stand() {
    let camera = camera();
    let other = other_camera(camera.size());
    let mut cover = cover(camera.size(), hold_and_freeze());
    let all = all_detected();
    let guarded = guarded_shot(&mut cover, &camera, at_ms(20), COVERED, &all, None);
    assert_eq!((guarded.fallback, guarded.stood), (None, false));
    let (_, solid) = freeze_at(&mut cover, &other, 30);
    assert!(solid, "a guarded frame was frozen");
    let got = shot(&mut cover, &other, at_ms(40), COVERED, &all, Some(time(20)));
    assert_stood_on(&got, &guarded);
}

/// Under a style without the hold a guarded frame is not kept at all: the
/// all-detected frame kept before it is still the one the freeze sends.
#[test]
fn under_another_style_a_guarded_frame_leaves_the_earlier_kept_frame_for_the_freeze() {
    let camera = camera();
    let other = other_camera(camera.size());
    let mut cover = cover(camera.size(), keeping(CoverStyle::Mosaic));
    let all = as_style(&all_detected());
    let kept = shot(&mut cover, &camera, at_ms(20), COVERED, &all, None);
    let guarded = guarded_shot(&mut cover, &other, at_ms(40), COVERED, &all, None);
    assert!(guarded.pixels != kept.pixels, "the two frames must differ");
    let (out, solid) = freeze_at(&mut cover, &other, 50);
    assert!(!solid, "the earlier kept frame was lost");
    let frozen: Vec<[u8; 4]> = positions(whole(&out))
        .map(|(x, y)| pixel(&out, x, y))
        .collect();
    assert!(frozen == kept.pixels, "froze another frame");
}

/// 마스크 with the hold and the freeze's setting: one buffer serves both.
fn hold_and_freeze() -> RenderSettings {
    RenderSettings {
        keep_covered: true,
        ..mask_hold()
    }
}

/// The freeze drawn on `camera` at `millis`, and whether the cover said it
/// drew the solid cover instead.
fn freeze_at(cover: &mut FrameCover, camera: &FrameBuffer, millis: u64) -> (FrameBuffer, bool) {
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(time(millis)),
    );
    let freeze = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    let plan = fake_plan(frame.stamp(), freeze, &[]);
    let mut out = uniform(camera.size(), [0; 4]);
    let (result, solid) = run_cover_reporting(cover, frame, &plan, out.frame_mut());
    result.unwrap();
    (out, solid)
}

/// Leaving the hold for 모자이크 by `set_settings` forgets the frame kept
/// under it: the freeze then draws the solid cover, never the region-blurred
/// frame of the old style.
#[test]
fn style_change_out_of_the_hold_forgets_the_kept_frame_for_the_freeze() {
    let camera = camera();
    let mut cover = cover(camera.size(), hold_and_freeze());
    let kept = shot(
        &mut cover,
        &camera,
        at_ms(0),
        COVERED,
        &all_detected(),
        None,
    );
    assert_eq!(kept.fallback, None);
    cover.set_settings(RenderSettings {
        style: CoverStyle::Mosaic,
        mask_hold: false,
        keep_covered: true,
        ..mask_hold()
    });
    let (out, solid) = freeze_at(&mut cover, &other_camera(camera.size()), 10);
    assert!(solid, "the frame kept under the hold was frozen");
    assert_all(&out, whole(&out), WHOLE_FRAME_BLACK);
}

/// The switch turned off and on again in place: the cover was built with
/// it, but standing ended when it went off and does not start again, even
/// once a new live frame is kept.
#[test]
fn switch_turned_off_and_on_in_place_never_stands_even_after_a_new_keep() {
    let camera = camera();
    let other = other_camera(camera.size());
    let mut cover = cover(camera.size(), hold_and_freeze());
    cover.set_settings(RenderSettings {
        mask_hold: false,
        ..hold_and_freeze()
    });
    cover.set_settings(hold_and_freeze());
    keep(&mut cover, &camera, at_ms(0));
    assert_live(
        &request(&mut cover, &other, at_ms(10), time(0)),
        &other,
        at_ms(10),
    );
}

/// A new cover colour under the hold forgets the kept frame, so a stand
/// never shows a frame drawn with the old colour, until a frame of the new
/// colour is kept. This cover has no mask shape, so its `Mask` region is
/// blurred and the colour changes no pixel here: the test asserts on the
/// behaviour (the request is drawn live, nothing stood). That the masked
/// frame after the change is drawn in the new colour is
/// `mask_drawn.rs`'s `a_colour_change_shows_on_the_next_frame_and_forgets_the_kept_one`.
#[test]
fn a_colour_change_under_the_hold_never_stands_on_a_frame_of_the_old_colour() {
    let camera = camera();
    let other = other_camera(camera.size());
    let (mut cover, _) = kept_cover(at_ms(0));
    cover.set_settings(RenderSettings {
        colour: Bgr {
            blue: 1,
            green: 2,
            red: 3,
        },
        ..mask_hold()
    });
    assert_live(
        &request(&mut cover, &other, at_ms(10), time(0)),
        &other,
        at_ms(10),
    );
    let newer = keep(&mut cover, &other, at_ms(20));
    assert_stood_on(&request(&mut cover, &camera, at_ms(30), time(0)), &newer);
}

/// With the switch off a colour change keeps today's freeze: the frame
/// kept before the change is still frozen.
#[test]
fn a_colour_change_with_the_switch_off_still_freezes_the_frame_kept_before_it() {
    let camera = camera();
    let mut cover = cover(camera.size(), keeping(CoverStyle::Mosaic));
    let kept = shot(
        &mut cover,
        &camera,
        at_ms(0),
        COVERED,
        &all_detected(),
        None,
    );
    cover.set_settings(RenderSettings {
        colour: Bgr {
            blue: 1,
            green: 2,
            red: 3,
        },
        ..keeping(CoverStyle::Mosaic)
    });
    let (out, solid) = freeze_at(&mut cover, &other_camera(camera.size()), 10);
    assert!(!solid, "today's freeze forgot the frame on a colour change");
    let frozen: Vec<[u8; 4]> = positions(whole(&out))
        .map(|(x, y)| pixel(&out, x, y))
        .collect();
    assert!(frozen == kept.pixels);
}
