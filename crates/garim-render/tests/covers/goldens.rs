// SPDX-License-Identifier: GPL-3.0-or-later
//! Golden images: the renderer's plain fill and one per style under
//! `Covered`, 마스크 and 이모지 also
//! turned by a usable eye line, `Holding` for the mosaic and the emoji, the
//! strong blur, the whole-frame cover, the background picture alone and
//! the freeze, at 160x90 on the generated
//! pattern with the synthetic artwork of `common.rs`
//! (`tests/fixtures/SOURCES.md`). Stored as binary PAM (`P7`, RGB_ALPHA)
//! under `tests/snapshots/`, so standard image tools open them.
//!
//! No tolerance: the renderer uses integer arithmetic, and in the artwork
//! path IEEE basic operations and square root only, so its output is
//! bit-identical on every platform and any changed byte is a changed look.

use garim_core::test_support::fake_plan;
use garim_core::{
    CoverRegion, CoverStyle, FaceLandmarks, FaceLostSetting, FrameBuffer, LandmarkPoint,
    PolicyOutput, TrackId,
};

use crate::common::*;

/// The picture as PAM bytes, RGBA.
fn pam(out: &FrameBuffer) -> Vec<u8> {
    let (width, height) = (out.size().width(), out.size().height());
    let header = format!(
        "P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
    );
    let mut bytes = header.into_bytes();
    for (x, y) in positions(whole(out)) {
        let [b, g, r, a] = pixel(out, x, y);
        bytes.extend_from_slice(&[r, g, b, a]);
    }
    bytes
}

/// Two faces, one of them cut by the right edge.
const FACES: [garim_core::PixelRect; 2] = [
    garim_core::PixelRect {
        x: 20,
        y: 15,
        width: 40,
        height: 48,
    },
    garim_core::PixelRect {
        x: 120,
        y: 30,
        width: 40,
        height: 50,
    },
];

fn golden(name: &str, style: CoverStyle, policy: PolicyOutput) {
    let camera = pattern(size(160, 90));
    let out = draw_with(settings(style), &camera, policy, &FACES);
    assert_golden(name, &out);
}

fn assert_golden(name: &str, out: &FrameBuffer) {
    insta::with_settings!({ snapshot_path => "../snapshots", prepend_module_to_snapshot => false }, {
        insta::assert_binary_snapshot!(&format!("{name}.pam"), pam(out));
    });
}

/// `FACES` with tracks, and eyes at `eye_line` (left minus right) about
/// each face's centre when it is given.
fn faces(eye_line: Option<(i32, i32)>) -> Vec<CoverRegion> {
    FACES
        .iter()
        .zip(1..)
        .map(|(area, id)| {
            let (cx, cy) = (
                area.x + area.width as i32 / 2,
                area.y + area.height as i32 / 2,
            );
            let landmarks = eye_line.map(|(dx, dy)| {
                let point = |x, y| LandmarkPoint { x, y };
                let right_eye = point(cx - dx / 2, cy - dy / 2);
                let left_eye = point(right_eye.x + dx, right_eye.y + dy);
                FaceLandmarks {
                    right_eye,
                    left_eye,
                    nose_tip: point(cx, cy),
                    mouth_right: point(cx - 6, cy + 10),
                    mouth_left: point(cx + 6, cy + 10),
                }
            });
            CoverRegion::new(*area, Some(TrackId(id)), landmarks).unwrap()
        })
        .collect()
}

/// A golden of 마스크 or 이모지 on the first frame of a new cover, so the
/// placement is the regions' own.
fn artwork_golden(
    name: &str,
    style: CoverStyle,
    policy: PolicyOutput,
    eye_line: Option<(i32, i32)>,
) {
    let camera = pattern(size(160, 90));
    let plan = fake_plan(frame(&camera).stamp(), policy, &faces(eye_line));
    let mut out = uniform(camera.size(), [0xEE; 4]);
    let mut cover = cover(camera.size(), settings(style));
    garim_core::test_support::run_cover(&mut cover, frame(&camera), &plan, out.frame_mut())
        .unwrap();
    assert_golden(name, &out);
}

/// The renderer's plain `fill` over `FACES`: 마스크 with transparent artwork
/// and the hold off, a renderer-level input no product setting produces.
#[test]
fn golden_fill() {
    let camera = pattern(size(160, 90));
    let mut cover = cover_with(camera.size(), settings(CoverStyle::Mask), clear_artwork());
    let out = draw(&mut cover, &camera, PolicyOutput::Covered, &FACES);
    assert_golden("covered_fill", &out);
}

#[test]
fn golden_mosaic() {
    golden("covered_mosaic", CoverStyle::Mosaic, PolicyOutput::Covered);
}

/// Eyes level: roll 0.
#[test]
fn golden_mask() {
    artwork_golden(
        "covered_mask",
        CoverStyle::Mask,
        PolicyOutput::Covered,
        Some((25, 0)),
    );
}

#[test]
fn golden_emoji() {
    artwork_golden(
        "covered_emoji",
        CoverStyle::Emoji,
        PolicyOutput::Covered,
        Some((25, 0)),
    );
}

/// The eye line (25, 9): about 20 degrees, the subject's left eye lower.
#[test]
fn golden_mask_turned_20_degrees() {
    artwork_golden(
        "covered_mask_roll_20",
        CoverStyle::Mask,
        PolicyOutput::Covered,
        Some((25, 9)),
    );
}

/// The eye line (20, -14): about -35 degrees, the subject's left eye higher.
#[test]
fn golden_emoji_turned_minus_35_degrees() {
    let eyes = Some((20, -14));
    artwork_golden(
        "covered_emoji_roll_minus_35",
        CoverStyle::Emoji,
        PolicyOutput::Covered,
        eyes,
    );
}

/// The user's own picture (`own_picture()`: two colours, a transparent
/// corner) in place of an emoji, the eyes turned as in `golden_emoji`'s
/// neighbour with a roll.
#[test]
fn golden_own_picture() {
    let camera = pattern(size(160, 90));
    let plan = fake_plan(
        frame(&camera).stamp(),
        PolicyOutput::Covered,
        &faces(Some((25, -9))),
    );
    let mut out = uniform(camera.size(), [0xEE; 4]);
    let artwork = artwork_with_own(Some(own_picture()));
    let mut cover = cover_with(camera.size(), own_choice(), artwork);
    garim_core::test_support::run_cover(&mut cover, frame(&camera), &plan, out.frame_mut())
        .unwrap();
    assert_golden("covered_own_picture", &out);
}

/// Held faces have no landmarks: upright.
#[test]
fn golden_holding_emoji() {
    artwork_golden(
        "holding_emoji",
        CoverStyle::Emoji,
        PolicyOutput::Holding,
        None,
    );
}

#[test]
fn golden_holding() {
    golden("holding_mosaic", CoverStyle::Mosaic, PolicyOutput::Holding);
}

#[test]
fn golden_strong_blur() {
    let policy = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    golden("strong_blur", CoverStyle::Mosaic, policy);
}

#[test]
fn golden_whole_frame_cover() {
    let fill = FaceLostSetting::WholeFrameCover;
    golden(
        "whole_frame_cover",
        CoverStyle::Mosaic,
        PolicyOutput::FaceNotFound(fill),
    );
}

/// A synthetic 240x100 picture (gradients, a diagonal and a grid) fitted to
/// 160x90: scaled by 0.9, its sides cropped, so the area average with cut
/// edge pixels is drawn. Drawn alone by the background effect 이미지 under
/// `NoPerson` with no matte and no region (ADR-0028, item 4); the file
/// keeps its name `whole_frame_image`.
#[test]
fn golden_background_picture_alone() {
    let picture = cover_picture(240, 100, |x, y| {
        let line = x % 20 == 0 || y % 20 == 0 || x == 2 * y;
        if line {
            [0x10, 0x10, 0x10, 0xFF]
        } else {
            [x as u8, (2 * y) as u8, (x + y) as u8 ^ 0x5A, 0xFF]
        }
    });
    let camera = pattern(size(160, 90));
    let artwork = artwork_with_picture(&picture, camera.size());
    let effect = garim_render::RenderSettings {
        background: garim_render::BackgroundEffect::Picture,
        ..settings(CoverStyle::Mask)
    };
    let mut cover = cover_with(camera.size(), effect, artwork);
    let out = draw(&mut cover, &camera, PolicyOutput::NoPerson, &[]);
    assert_golden("whole_frame_image", &out);
}

/// 마지막 장면에서 멈추기: 모자이크 drawn over `FACES`, both detected, then
/// the freeze drawn 1 s later on a uniform camera picture: the golden is
/// the kept frame.
#[test]
fn golden_freeze() {
    let camera = pattern(size(160, 90));
    let mut cover = cover(camera.size(), keeping(CoverStyle::Mosaic));
    let covered = fake_plan(
        frame(&camera).stamp(),
        PolicyOutput::Covered,
        &faces(Some((25, 0))),
    );
    let mut out = uniform(camera.size(), [0xEE; 4]);
    garim_core::test_support::run_cover(&mut cover, frame(&camera), &covered, out.frame_mut())
        .unwrap();
    let later = uniform(camera.size(), [0x10, 0x20, 0x30, 0xFF]);
    let input = later.frame(garim_core::test_support::fixed_generation(1), 30, at(1000));
    let freeze = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    let plan = fake_plan(input.stamp(), freeze, &[]);
    let mut frozen = uniform(camera.size(), [0xEE; 4]);
    garim_core::test_support::run_cover(&mut cover, input, &plan, frozen.frame_mut()).unwrap();
    assert_golden("freeze", &frozen);
}

/// The health-mask style with its hold switched on: regions drawn by their
/// draw choice, each blurred for its own size (a `Mask` region too, until
/// the mask drawing exists). No tolerance, as above: the region blur is
/// integer arithmetic.
fn hold_golden(name: &str, regions: &[CoverRegion]) {
    let camera = pattern(size(160, 90));
    let plan = fake_plan(frame(&camera).stamp(), PolicyOutput::Covered, regions);
    let mut out = uniform(camera.size(), [0xEE; 4]);
    let mut cover = cover(camera.size(), crate::hold::mask_hold());
    garim_core::test_support::run_cover(&mut cover, frame(&camera), &plan, out.frame_mut())
        .unwrap();
    assert_golden(name, &out);
}

/// `FACES` blurred: one held, one masked (blurred) and cut by the edge.
#[test]
fn golden_blur_regions() {
    let regions = [
        crate::hold::held_blur(FACES[0], 1),
        crate::hold::detected_as(FACES[1], 2, crate::hold::MASK),
    ];
    hold_golden("blur_regions", &regions);
}

#[test]
fn golden_blur_region_corner() {
    hold_golden(
        "blur_region_corner",
        &[crate::hold::held_blur(rect(0, 0, 50, 50), 1)],
    );
}

#[test]
fn golden_blur_then_mask_overlap() {
    let regions = [
        crate::hold::held_blur(rect(40, 20, 60, 50), 1),
        crate::hold::detected_as(rect(70, 30, 60, 50), 2, crate::hold::MASK),
    ];
    hold_golden("blur_then_mask_overlap", &regions);
}

/// 배경 (ADR-0028) over the soft-edged synthetic matte
/// (`hooks::soft_edge_matte`), `FACES` covered by 모자이크 over the
/// composite: 흐림 the person over the camera's strong blur, 이미지 over a
/// synthetic picture.
fn background_golden(name: &str, effect: garim_render::BackgroundEffect) {
    let matte = garim_render::hooks::soft_edge_matte();
    background_golden_with(name, effect, matte);
}

/// [`background_golden`] over `matte`.
fn background_golden_with(
    name: &str,
    effect: garim_render::BackgroundEffect,
    mut matte: garim_core::Matte,
) {
    let picture = cover_picture(240, 100, |x, y| {
        [x as u8, (2 * y) as u8, (x + y) as u8 ^ 0x5A, 0xFF]
    });
    let camera = pattern(size(160, 90));
    let artwork = artwork_with_picture(&picture, camera.size());
    let settings = garim_render::RenderSettings {
        background: effect,
        ..settings(CoverStyle::Mosaic)
    };
    let mut cover = cover_with(camera.size(), settings, artwork);
    let input = frame(&camera);
    matte.commit(input.stamp());
    let regions: Vec<CoverRegion> = FACES.iter().copied().map(region).collect();
    let plan = fake_plan(input.stamp(), PolicyOutput::Covered, &regions);
    let mut out = uniform(camera.size(), [0xEE; 4]);
    garim_core::test_support::run_cover_with_matte(
        &mut cover,
        input,
        &plan,
        Some(&matte),
        out.frame_mut(),
    )
    .unwrap();
    assert_golden(name, &out);
}

#[test]
fn golden_background_blur() {
    background_golden(
        "background_blur_soft_edge_160x90",
        garim_render::BackgroundEffect::Blur,
    );
}

/// The multiclass model's square matte (ADR-0028, amendment of
/// 2026-12-14), the same ellipse scaled to 256 x 256 rows
/// (`hooks::soft_edge_matte_square`), under 흐림. Exact, no tolerance, as
/// the other goldens: the drawing is integer arithmetic.
#[test]
fn composite_draws_a_square_matte() {
    background_golden_with(
        "background_blur_soft_edge_square_160x90",
        garim_render::BackgroundEffect::Blur,
        garim_render::hooks::soft_edge_matte_square(),
    );
}

#[test]
fn golden_background_image() {
    background_golden(
        "background_image_soft_edge_160x90",
        garim_render::BackgroundEffect::Picture,
    );
}
