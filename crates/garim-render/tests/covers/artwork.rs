// SPDX-License-Identifier: GPL-3.0-or-later
//! The artwork of 마스크 and 이모지 (ADR-0015): drawn over the fill, never
//! instead of it; placed by the region and the eye line; steadied per
//! track, afresh for a new track, a new generation and a freed slot.
//!
//! "Placed raw" is tested as "drawn exactly as a new cover draws the same
//! region on its first frame", and "filtered" as the opposite; the moves
//! between frames are 1 ms apart, where the One Euro filter lags by pixels.

use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
use garim_core::{
    CoverRegion, CoverStyle, FaceLandmarks, FrameBuffer, LandmarkPoint, PixelRect, PolicyOutput,
    TrackId,
};
use garim_render::{Bgr, CoverArtwork, EmojiChoice, FrameCover, RenderSettings};
use proptest::prelude::*;

use crate::common::*;

/// A camera picture of one value that no cover writes: no test artwork,
/// tinted or blended with the cover colour, reaches its green over blue.
const MARKER: [u8; 4] = [0x0B, 0xF7, 0x5C, 0x44];
/// Opaque green, straight RGBA, and as the output's BGRA.
const GREEN: [u8; 4] = [0, 0xFF, 0, 0xFF];
const GREEN_PIXEL: [u8; 4] = [0, 0xFF, 0, 0xFF];
/// Opaque red, straight RGBA, and as the output's BGRA.
const RED: [u8; 4] = [0xFF, 0, 0, 0xFF];
const RED_PIXEL: [u8; 4] = [0, 0, 0xFF, 0xFF];

/// Five points with the eyes at `right` and `left` (the subject's), the
/// rest between them.
fn eyes(right: (i32, i32), left: (i32, i32)) -> FaceLandmarks {
    let point = |(x, y)| LandmarkPoint { x, y };
    let middle = point((right.0 / 2 + left.0 / 2, right.1 / 2 + left.1 / 2));
    FaceLandmarks {
        right_eye: point(right),
        left_eye: point(left),
        nose_tip: middle,
        mouth_right: middle,
        mouth_left: middle,
    }
}

fn face(area: PixelRect, track: Option<u32>, landmarks: Option<FaceLandmarks>) -> CoverRegion {
    CoverRegion::new(area, track.map(TrackId), landmarks).unwrap()
}

/// What `cover` draws for `regions` under `Covered` on the frame of
/// `generation` captured at `millis`.
fn drawn(
    cover: &mut FrameCover,
    camera: &FrameBuffer,
    (generation, millis): (u64, u64),
    regions: &[CoverRegion],
) -> FrameBuffer {
    let input = camera.frame(fixed_generation(generation), millis, at(millis));
    let plan = fake_plan(input.stamp(), PolicyOutput::Covered, regions);
    let mut out = uniform(camera.size(), [0xEE; 4]);
    run_cover(cover, input, &plan, out.frame_mut()).unwrap();
    out
}

/// What a new cover draws for `regions` on its first frame.
fn fresh(settings: RenderSettings, camera: &FrameBuffer, regions: &[CoverRegion]) -> FrameBuffer {
    drawn(&mut cover(camera.size(), settings), camera, (1, 0), regions)
}

fn same_in(a: &FrameBuffer, b: &FrameBuffer, area: PixelRect) -> bool {
    positions(area).all(|(x, y)| pixel(a, x, y) == pixel(b, x, y))
}

/// Whether the pixel centre of (x, y) lies within the square `at` places,
/// grown by `slack` pixels on every side.
fn in_square(
    x: u32,
    y: u32,
    (centre, side, axis): ((f64, f64), f64, (f64, f64)),
    slack: f64,
) -> bool {
    let (dx, dy) = (f64::from(x) + 0.5 - centre.0, f64::from(y) + 0.5 - centre.1);
    let length = (axis.0 * axis.0 + axis.1 * axis.1).sqrt();
    let (ux, uy) = (axis.0 / length, axis.1 / length);
    let along = dx * ux + dy * uy;
    let across = dy * ux - dx * uy;
    along.abs() <= side / 2.0 + slack && across.abs() <= side / 2.0 + slack
}

#[test]
fn artwork_is_visible_inside_the_region() {
    let camera = uniform(size(96, 64), MARKER);
    let area = rect(30, 16, 32, 32);
    let mut cover = cover_with(
        camera.size(),
        settings(CoverStyle::Emoji),
        artwork_of(solid(GREEN)),
    );
    let out = drawn(&mut cover, &camera, (1, 0), &[face(area, None, None)]);
    assert_all(&out, area, GREEN_PIXEL);
}

#[test]
fn transparent_artwork_shows_the_fill() {
    let camera = uniform(size(96, 64), MARKER);
    let area = rect(30, 16, 32, 20);
    let tilted = Some(eyes((35, 30), (55, 22)));
    for style in [CoverStyle::Mask, CoverStyle::Emoji] {
        let clear = artwork_of(solid([0x99, 0x99, 0x99, 0]));
        let mut cover = cover_with(camera.size(), settings(style), clear);
        let out = drawn(&mut cover, &camera, (1, 0), &[face(area, Some(1), tilted)]);
        assert_all(&out, area, COLOUR_PIXEL);
    }
}

/// White artwork with a transparent (straight black) border, enlarged 8
/// times over a white fill: blending premultiplied values keeps every pixel
/// white; straight values would darken the border's ramp.
#[test]
fn a_transparent_edge_has_no_dark_fringe() {
    let camera = uniform(size(96, 80), MARKER);
    let white = Bgr {
        blue: 0xFF,
        green: 0xFF,
        red: 0xFF,
    };
    let bordered = picture(8, |x, y| {
        let inside = (1..7).contains(&x) && (1..7).contains(&y);
        if inside { [0xFF; 4] } else { [0, 0, 0, 0] }
    });
    let settings = RenderSettings {
        colour: white,
        ..settings(CoverStyle::Emoji)
    };
    let area = rect(16, 8, 64, 64);
    let mut cover = cover_with(camera.size(), settings, artwork_of(bordered));
    let out = drawn(&mut cover, &camera, (1, 0), &[face(area, None, None)]);
    assert_all(&out, area, [0xFF; 4]);
}

/// A tilted 30x40 region: its square is 40 a side and turned, so artwork
/// reaches past the region's left and right, and never past the square.
#[test]
fn artwork_stays_inside_the_rotated_square() {
    let camera = pattern(size(120, 90));
    let area = rect(45, 25, 30, 40);
    let region = face(area, None, Some(eyes((50, 40), (70, 52))));
    let geometry = ((60.0, 45.0), 40.0, (20.0, 12.0));
    let mut cover = cover_with(
        camera.size(),
        settings(CoverStyle::Emoji),
        artwork_of(solid(GREEN)),
    );
    let out = drawn(&mut cover, &camera, (1, 0), &[region]);
    let mut beside_the_region = 0;
    for (x, y) in positions(whole(&camera)) {
        let point = garim_core::PixelPoint {
            x: x as i32,
            y: y as i32,
        };
        if area.contains(point) {
            continue;
        }
        let camera_pixel = opaque(pixel(&camera, x, y));
        if !in_square(x, y, geometry, 1.0) {
            assert_eq!(pixel(&out, x, y), camera_pixel, "({x}, {y})");
        } else if pixel(&out, x, y) != camera_pixel {
            beside_the_region += 1;
        }
    }
    assert!(beside_the_region > 100, "{beside_the_region} drawn beside");
}

/// A region in the corner, turned 45 degrees: the square's corners lie
/// outside the frame and are clipped; inside, the artwork is drawn.
#[test]
fn a_region_at_the_frames_edge_is_drawn_clipped() {
    let camera = uniform(size(64, 48), MARKER);
    let area = rect(0, 0, 24, 24);
    let region = face(area, Some(1), Some(eyes((4, 2), (20, 18))));
    let mut cover = cover_with(
        camera.size(),
        settings(CoverStyle::Emoji),
        artwork_of(solid(GREEN)),
    );
    let out = drawn(&mut cover, &camera, (1, 0), &[region]);
    assert_eq!(pixel(&out, 12, 12), GREEN_PIXEL);
    assert_eq!(pixel(&out, 0, 12), GREEN_PIXEL);
    assert_eq!(pixel(&out, 12, 0), GREEN_PIXEL);
    for (x, y) in positions(area) {
        assert_ne!(pixel(&out, x, y), opaque(MARKER), "({x}, {y})");
    }
}

/// Left column green, right column red, the middle transparent, enlarged
/// 10 times: the right half never picks up green (a sample past the right
/// edge would read the next row's first pixel), and the bottom-right pixel
/// is the corner's own red (nothing read past the last row).
#[test]
fn bilinear_never_reads_past_the_pictures_edge() {
    let camera = uniform(size(80, 60), MARKER);
    let columns = picture(4, |x, _| match x {
        0 => GREEN,
        3 => RED,
        _ => [0, 0, 0, 0],
    });
    let area = rect(20, 10, 40, 40);
    let mut cover = cover_with(
        camera.size(),
        settings(CoverStyle::Emoji),
        artwork_of(columns),
    );
    let out = drawn(&mut cover, &camera, (1, 0), &[face(area, None, None)]);
    for (x, y) in positions(rect(40, 10, 20, 40)) {
        assert!(pixel(&out, x, y)[1] <= COLOUR_PIXEL[1], "({x}, {y})");
    }
    assert_eq!(pixel(&out, 59, 49), RED_PIXEL);
    assert_eq!(pixel(&out, 20, 49), GREEN_PIXEL);
}

/// Each choice draws its own picture: six solid colours, one per index.
#[test]
fn the_chosen_emoji_is_drawn() {
    use EmojiChoice::{Cat, Dog, Grinning, Joy, Panda, Sunglasses};
    let camera = uniform(size(64, 48), MARKER);
    let shade = |i: u8| [0x10 + 0x20 * i, 0x80, 0xF0 - 0x20 * i, 0xFF];
    let artwork = CoverArtwork {
        mask: solid(RED),
        emoji: std::array::from_fn(|i| solid(shade(i as u8))),
        whole_frame: None,
    };
    let area = rect(16, 8, 32, 32);
    for (i, choice) in [Grinning, Joy, Sunglasses, Cat, Dog, Panda]
        .into_iter()
        .enumerate()
    {
        let settings = RenderSettings {
            emoji: choice,
            ..settings(CoverStyle::Emoji)
        };
        let mut cover = cover_with(camera.size(), settings, artwork.clone());
        let out = drawn(&mut cover, &camera, (1, 0), &[face(area, None, None)]);
        let [r, g, b, a] = shade(i as u8);
        assert_all(&out, area, [b, g, r, a]);
    }
}

/// Grey 64 is half the cover colour; a new colour re-tints the mask.
#[test]
fn changing_the_colour_retints_the_mask() {
    let camera = uniform(size(64, 48), MARKER);
    let area = rect(16, 8, 32, 32);
    let regions = [face(area, None, None)];
    let mut cover = cover_with(
        camera.size(),
        settings(CoverStyle::Mask),
        artwork_of(solid([64, 64, 64, 0xFF])),
    );
    let first = drawn(&mut cover, &camera, (1, 0), &regions);
    assert_all(&first, area, [0x11, 0x22, 0x33, 0xFF]);
    cover.set_settings(RenderSettings {
        colour: Bgr {
            blue: 0x80,
            green: 0x40,
            red: 0xFE,
        },
        ..settings(CoverStyle::Mask)
    });
    let second = drawn(&mut cover, &camera, (1, 33), &regions);
    assert_all(&second, area, [0x40, 0x20, 0x7F, 0xFF]);
}

/// Where a face starts and where it is 1 ms later.
fn moves() -> (PixelRect, PixelRect) {
    (rect(20, 20, 30, 30), rect(24, 22, 30, 30))
}

#[test]
fn a_region_without_a_track_is_placed_raw() {
    let camera = pattern(size(96, 72));
    let (start, moved) = moves();
    let mut untracked = cover(camera.size(), settings(CoverStyle::Emoji));
    drawn(&mut untracked, &camera, (1, 0), &[face(start, None, None)]);
    let out = drawn(&mut untracked, &camera, (1, 1), &[face(moved, None, None)]);
    let expected = fresh(
        settings(CoverStyle::Emoji),
        &camera,
        &[face(moved, None, None)],
    );
    assert!(same_in(&out, &expected, whole(&camera)));
}

/// What a new cover of `style` draws on the second frame: track 1 at
/// `start` (generation 1, 0 ms), then `then` (its generation, 1 ms).
fn after_a_move(
    style: RenderSettings,
    camera: &FrameBuffer,
    generation: u64,
    then: CoverRegion,
) -> FrameBuffer {
    let mut fresh_cover = cover(camera.size(), style);
    drawn(
        &mut fresh_cover,
        camera,
        (1, 0),
        &[face(moves().0, Some(1), None)],
    );
    drawn(&mut fresh_cover, camera, (generation, 1), &[then])
}

#[test]
fn a_new_track_starts_with_a_fresh_filter() {
    let camera = pattern(size(96, 72));
    let style = settings(CoverStyle::Emoji);
    let newcomer = face(moves().1, Some(2), None);
    let expected = fresh(style, &camera, &[newcomer]);
    let out = after_a_move(style, &camera, 1, newcomer);
    assert!(same_in(&out, &expected, whole(&camera)));
    // The same move kept by track 1 is filtered, so the check above can fail.
    let kept = after_a_move(style, &camera, 1, face(moves().1, Some(1), None));
    assert!(!same_in(&kept, &expected, whole(&camera)));
}

#[test]
fn new_generation_starts_fresh_filters() {
    let camera = pattern(size(96, 72));
    let style = settings(CoverStyle::Mask);
    let moved = face(moves().1, Some(1), None);
    let expected = fresh(style, &camera, &[moved]);
    let out = after_a_move(style, &camera, 2, moved);
    assert!(same_in(&out, &expected, whole(&camera)));
    let same_generation = after_a_move(style, &camera, 1, moved);
    assert!(!same_in(&same_generation, &expected, whole(&camera)));
}

/// `count` upright 16x16 regions in rows of 13, 24 px apart, tracks
/// `0..count`, moved `shift` px right.
fn grid(count: u32, shift: i32) -> Vec<CoverRegion> {
    (0..count)
        .map(|i| {
            let (column, row) = ((i % 13) as i32, (i / 13) as i32);
            face(
                rect(4 + 24 * column + shift, 4 + 24 * row, 16, 16),
                Some(i),
                None,
            )
        })
        .collect()
}

/// Whether, in `out`, `region` is drawn as a new cover draws it alone.
fn drawn_raw(out: &FrameBuffer, camera: &FrameBuffer, region: CoverRegion) -> bool {
    let alone = fresh(settings(CoverStyle::Emoji), camera, &[region]);
    same_in(out, &alone, region.rect())
}

#[test]
fn more_tracks_than_slots_are_placed_raw() {
    let camera = pattern(size(320, 132));
    let mut cover = cover(camera.size(), settings(CoverStyle::Emoji));
    drawn(&mut cover, &camera, (1, 0), &grid(65, 0));
    let moved = grid(65, 4);
    let out = drawn(&mut cover, &camera, (1, 1), &moved);
    assert!(drawn_raw(&out, &camera, moved[64]), "the 65th track");
    assert!(!drawn_raw(&out, &camera, moved[0]), "the first track");
}

/// Track 63 leaves; track 64 then takes its slot, so its second frame is
/// filtered.
#[test]
fn a_track_that_leaves_frees_its_slot() {
    let camera = pattern(size(320, 132));
    let mut cover = cover(camera.size(), settings(CoverStyle::Emoji));
    drawn(&mut cover, &camera, (1, 0), &grid(64, 0));
    drawn(&mut cover, &camera, (1, 1), &grid(63, 0));
    let newcomer = |shift| face(rect(120 + shift, 110, 16, 16), Some(64), None);
    let with = |shift| [grid(63, 0), vec![newcomer(shift)]].concat();
    drawn(&mut cover, &camera, (1, 2), &with(0));
    let out = drawn(&mut cover, &camera, (1, 3), &with(4));
    assert!(!drawn_raw(&out, &camera, newcomer(4)));
}

/// ADR-0015: the fill follows the region on every frame, unsmoothed, while
/// the artwork lags behind a jump; no camera pixel of the new region shows.
#[test]
fn fill_contains_box_on_the_frame_of_a_large_jump() {
    let camera = uniform(size(120, 90), MARKER);
    let landmarks = |x, y| Some(eyes((x + 5, y + 8), (x + 15, y + 8)));
    let before = face(rect(5, 5, 20, 20), Some(1), landmarks(5, 5));
    let after = face(rect(80, 60, 20, 20), Some(1), landmarks(80, 60));
    for (artwork, opaque_art) in [
        (artwork_of(solid(GREEN)), true),
        (artwork_of(solid([0; 4])), false),
    ] {
        let mut cover = cover_with(camera.size(), settings(CoverStyle::Emoji), artwork);
        drawn(&mut cover, &camera, (1, 0), &[before]);
        let out = drawn(&mut cover, &camera, (1, 1), &[after]);
        for (x, y) in positions(after.rect()) {
            let got = pixel(&out, x, y);
            assert_ne!(got, opaque(MARKER), "({x}, {y})");
            assert_eq!(got[3], 0xFF);
            if !opaque_art {
                assert_eq!(got, COLOUR_PIXEL, "({x}, {y})");
            }
        }
    }
}

fn point() -> impl Strategy<Value = LandmarkPoint> {
    let coordinate = prop_oneof![Just(i32::MIN), Just(i32::MAX), -100_i32..200];
    (coordinate.clone(), coordinate).prop_map(|(x, y)| LandmarkPoint { x, y })
}

fn five_points() -> impl Strategy<Value = FaceLandmarks> {
    (point(), point(), point(), point(), point(), any::<bool>()).prop_map(
        |(right_eye, left_eye, nose_tip, mouth_right, mouth_left, coincident)| FaceLandmarks {
            right_eye,
            left_eye: if coincident { right_eye } else { left_eye },
            nose_tip,
            mouth_right,
            mouth_left,
        },
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// ADR-0015's property: for any five points, the region is filled. With
    /// transparent artwork every region pixel is the fill colour exactly;
    /// with opaque artwork none is the camera picture. A frame 1 ms before,
    /// at another place, runs the filter too.
    #[test]
    fn the_fill_contains_the_region_for_any_five_points(
        landmarks in five_points(),
        earlier in five_points(),
        x in -10_i32..60, y in -10_i32..40, width in 1_u32..70, height in 1_u32..50,
        style in prop_oneof![Just(CoverStyle::Mask), Just(CoverStyle::Emoji)],
    ) {
        let camera = uniform(size(48, 32), MARKER);
        let wanted = rect(x, y, width, height);
        let Some(inside) = wanted.clamped_to(camera.size()) else {
            return Ok(());
        };
        let first = face(rect(5, 5, 10, 10), Some(1), Some(earlier));
        let second = face(wanted, Some(1), Some(landmarks));
        for (artwork, opaque_art) in [(artwork(), true), (artwork_of(solid([0; 4])), false)] {
            let mut cover = cover_with(camera.size(), settings(style), artwork);
            drawn(&mut cover, &camera, (1, 0), &[first]);
            let out = drawn(&mut cover, &camera, (1, 1), &[second]);
            for (px, py) in positions(inside) {
                let got = pixel(&out, px, py);
                prop_assert_ne!(got, opaque(MARKER), "pixel ({}, {})", px, py);
                prop_assert_eq!(got[3], 0xFF);
                if !opaque_art {
                    prop_assert_eq!(got, COLOUR_PIXEL, "pixel ({}, {})", px, py);
                }
            }
        }
    }
}
