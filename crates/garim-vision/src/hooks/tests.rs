// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the plausible-face generator, the landmark fixture parser and
//! the matte's input.

use std::time::Duration;

use garim_core::test_support::fixed_generation;
use garim_core::{CaptureTime, Frame, FrameBuffer, FrameSize, MESH_POINTS, MeshPoint, PixelFormat};

use super::{
    FRONTAL, FaceSpec, MATTE_HEIGHT, MATTE_INPUT_LEN, MATTE_LEN, MATTE_WIDTH, matte_input,
    parse_landmarks, plausible_face,
};
use crate::{
    SEGMENT_MAX_INPUT_LEN, SEGMENT_MAX_LEN, SegmenterKind, eye_distance_px, face_pose,
    five_point_error, segmenter_input_for, yaw_against_ray,
};

fn size() -> FrameSize {
    FrameSize::new(1280, 720).unwrap()
}

fn spec(yaw: f32, pitch: f32, roll: f32) -> FaceSpec {
    FaceSpec {
        yaw,
        pitch,
        roll,
        centre: [640.0, 360.0],
        eye_distance: 60.0,
    }
}

/// (yaw, pitch, roll) in degrees of a rotation in the fixtures' convention,
/// R = Ry(yaw) Rx(-pitch) Rz(roll).
fn angles(r: [[f32; 3]; 3]) -> [f32; 3] {
    [
        r[0][2].atan2(r[2][2]).to_degrees(),
        r[1][2].clamp(-1.0, 1.0).asin().to_degrees(),
        r[1][0].atan2(r[1][1]).to_degrees(),
    ]
}

fn centroid(points: &[MeshPoint; MESH_POINTS]) -> [f32; 2] {
    let n = MESH_POINTS as f32;
    [
        points.iter().map(|p| p.x).sum::<f32>() / n,
        points.iter().map(|p| p.y).sum::<f32>() / n,
    ]
}

#[test]
fn the_landmark_fixture_parses_the_same_with_crlf_endings() {
    let lf = parse_landmarks(FRONTAL).unwrap();
    let crlf = parse_landmarks(&FRONTAL.replace('\n', "\r\n")).unwrap();
    assert!(lf == crlf);
    let short: String = FRONTAL.lines().take(400).collect::<Vec<_>>().join("\n");
    assert!(parse_landmarks(&short).is_none(), "too few points");
    let long = format!("{FRONTAL}0.5 0.5 0.0\n");
    assert!(parse_landmarks(&long).is_none(), "too many points");
}

/// `face_pose` of the generated points recovers the spec's signed angles,
/// over yaw -40 to 40, pitch -20 to 20 and roll -30 to 30 at the picture's
/// centre. Measured (Apple M1, 2026-12-05), signed differences at most:
/// yaw 3.48 (at -20, 0, 30), pitch 3.90 (at 0, 20, -30), roll 2.01 (at 40,
/// -20, -30) degrees, and `yaw_against_ray` 6.01 from the spec's yaw (at
/// -40, -20, 30: the points' centroid is not the model's origin, so the
/// fitted face sits a little off the axis). The bounds are those figures
/// with about a quarter added. The eye distance and the centroid are the
/// spec's by construction (to 1e-3 px), and the face's own detection reads
/// a five-point error of at most 0.0081 (at -40, 20, 0; its points are
/// whole pixels, so it is near zero, not zero), bounded at 0.01.
#[test]
fn plausible_face_round_trips_through_face_pose() {
    let mut worst = [0.0_f32; 4];
    for yaw in [-40.0, -20.0, 0.0, 20.0, 40.0] {
        for pitch in [-20.0, 0.0, 20.0] {
            for roll in [-30.0, 0.0, 30.0] {
                let want = spec(yaw, pitch, roll);
                let (points, track) = plausible_face(want, size()).unwrap();
                let eyes = eye_distance_px(&points).unwrap();
                assert!((eyes - want.eye_distance).abs() <= 1e-3, "eyes {eyes}");
                let [x, y] = centroid(&points);
                assert!((x - 640.0).abs() <= 1e-3 && (y - 360.0).abs() <= 1e-3);
                let error = five_point_error(&track, &points).unwrap();
                assert!(error <= 0.01, "{yaw} {pitch} {roll}: error {error}");
                let pose = face_pose(&points, size()).unwrap();
                let found = angles(pose.rotation());
                let ray = yaw_against_ray(&pose).unwrap();
                for (k, d) in [found[0] - yaw, found[1] - pitch, found[2] - roll, ray - yaw]
                    .into_iter()
                    .enumerate()
                {
                    worst[k] = worst[k].max(d.abs());
                }
            }
        }
    }
    let [yaw, pitch, roll, ray] = worst;
    assert!(
        yaw <= 4.5 && pitch <= 5.0 && roll <= 2.5 && ray <= 7.5,
        "worst yaw {yaw}, pitch {pitch}, roll {roll}, against the ray {ray}"
    );
}

/// A measured fact, not a promise: at a yaw of plus or minus 70 degrees the
/// generated face still fits, and `face_pose` reads 62.43 and -62.70
/// against the ray (Apple M1, 2026-12-05): the orthographic turn of a
/// frontal cloud under-turns at this angle, so a test of the gate's yaw
/// bound goes through the measures' values, not through this face.
#[test]
fn plausible_face_fits_at_yaw_70() {
    for yaw in [70.0_f32, -70.0] {
        let (points, _) = plausible_face(spec(yaw, 0.0, 0.0), size()).unwrap();
        let pose = face_pose(&points, size()).unwrap();
        let ray = yaw_against_ray(&pose).unwrap();
        assert!((ray - yaw.signum() * 62.5).abs() <= 1.5, "{yaw}: {ray}");
    }
}

#[test]
fn plausible_face_refuses_a_spec_that_is_not_finite_or_not_positive() {
    let good = spec(10.0, 5.0, -5.0);
    assert!(plausible_face(good, size()).is_some());
    for bad in [f32::NAN, f32::INFINITY] {
        assert!(plausible_face(FaceSpec { yaw: bad, ..good }, size()).is_none());
        assert!(
            plausible_face(
                FaceSpec {
                    centre: [bad, 0.0],
                    ..good
                },
                size()
            )
            .is_none()
        );
    }
    for bad in [0.0, -5.0, f32::NAN] {
        let refused = plausible_face(
            FaceSpec {
                eye_distance: bad,
                ..good
            },
            size(),
        );
        assert!(refused.is_none(), "eye distance {bad}");
    }
}

/// The box is the mesh's bounds widened by the stated margin and clipped
/// to the frame as the detector clips (outward to whole pixels), and it
/// is not square, so a measure that used the width for the height would
/// read differently.
#[test]
fn plausible_faces_box_is_clipped_and_not_square() {
    let (_, track) = plausible_face(spec(0.0, 0.0, 0.0), size()).unwrap();
    let rect = track.rect();
    assert_ne!(rect.width, rect.height);
    let near_edge = FaceSpec {
        centre: [20.0, 700.0],
        ..spec(0.0, 0.0, 0.0)
    };
    let (_, track) = plausible_face(near_edge, size()).unwrap();
    let rect = track.rect();
    assert_eq!((rect.x, rect.y + rect.height as i32), (0, 720));
}

/// A BGRA frame of `width` x `height` whose pixel (x, y) is `colour(x, y)`
/// as [R, G, B].
fn painted(width: u32, height: u32, colour: impl Fn(u32, u32) -> [u8; 3]) -> FrameBuffer {
    let size = FrameSize::new(width, height).unwrap();
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut view = buffer.frame_mut();
    for y in 0..height {
        let row = view.row_mut(y).unwrap();
        for (x, bgra) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let [r, g, b] = colour(x as u32, y);
            *bgra = [b, g, r, 0xFF];
        }
    }
    buffer
}

fn view(buffer: &FrameBuffer) -> Frame<'_> {
    buffer.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    )
}

/// The input's [R, G, B] at model pixel (`i`, `j`).
fn input_at(input: &[f32], i: usize, j: usize) -> [f32; 3] {
    let k = 3 * (j * MATTE_WIDTH + i);
    [input[k], input[k + 1], input[k + 2]]
}

/// Asserts that every model pixel (`i`, `j`) of `input` holds
/// `expected(i, j)` (0..255) divided by 255.
fn assert_input(input: &[f32], expected: impl Fn(usize, usize) -> [f32; 3]) {
    for j in 0..MATTE_HEIGHT {
        for i in 0..MATTE_WIDTH {
            let want = expected(i, j).map(|c| c / 255.0);
            let got = input_at(input, i, j);
            let close = got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6);
            assert!(close, "({i}, {j}): {got:?} against {want:?}");
        }
    }
}

#[test]
fn matte_input_is_rgb_in_unit_range_at_corner_mapped_positions() {
    // At 1280 x 720 every position x = 5 i, y = 5 j falls on a pixel.
    let colour = |x: u32, y: u32| [(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8];
    let buffer = painted(1280, 720, colour);
    let mut input = vec![-1.0; MATTE_INPUT_LEN];
    assert!(matte_input(&view(&buffer), &mut input));
    assert_input(&input, |i, j| {
        colour(5 * i as u32, 5 * j as u32).map(f32::from)
    });
}

#[test]
fn matte_input_at_half_size_samples_between_pixels() {
    // At 640 x 360 the position is x = 2.5 i: an odd i lies halfway between
    // a column of 0 and one of 200, so the bilinear sample reads 100 where
    // a nearest-neighbour sample would read 0 or 200.
    let stripes = |x: u32, y: u32| [(x % 2) as u8 * 200, (y % 2) as u8 * 200, 50];
    let buffer = painted(640, 360, stripes);
    let mut input = vec![-1.0; MATTE_INPUT_LEN];
    assert!(matte_input(&view(&buffer), &mut input));
    let along = |k: usize| {
        if k % 2 == 1 {
            100.0
        } else {
            ((5 * k / 2) % 2) as f32 * 200.0
        }
    };
    assert_input(&input, |i, j| [along(i), along(j), 50.0]);
}

#[test]
fn matte_input_refuses_a_buffer_of_another_length() {
    let buffer = painted(64, 36, |_, _| [1, 2, 3]);
    for len in [0, MATTE_INPUT_LEN - 1, MATTE_INPUT_LEN + 1, MATTE_LEN] {
        let mut input = vec![0.0; len];
        assert!(!matte_input(&view(&buffer), &mut input), "length {len}");
    }
}

/// FNV-1a over the bits of `values`: a fingerprint that changes when any
/// value changes in any bit.
fn fingerprint(values: &[f32]) -> u64 {
    values.iter().fold(0xcbf2_9ce4_8422_2325, |hash, v| {
        v.to_bits().to_le_bytes().iter().fold(hash, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
    })
}

/// A frame whose sample positions fall between pixels on both axes, so the
/// landscape input's fingerprint covers the bilinear sample and the rounding.
fn off_grid() -> FrameBuffer {
    painted(1000, 700, |x, y| {
        [
            (x * 7 % 256) as u8,
            (y * 5 % 256) as u8,
            ((x + 3 * y) % 256) as u8,
        ]
    })
}

/// The landscape input's fingerprint on [`off_grid`] (1000 x 700, pixel
/// (x, y) = R `7 x mod 256`, G `5 y mod 256`, B `(x + 3 y) mod 256`), taken
/// from `segmenter_input` (here `matte_input`) as it is at commit 152650a,
/// before the multiclass kind: this test's first assertion, added to that
/// commit's tree with the constant set to 0, failed and printed the value
/// as its `left`. To take it again: the same on that commit.
const LANDSCAPE_FINGERPRINT: u64 = 1_790_374_650_153_906_962;

#[test]
fn the_landscape_input_is_unchanged() {
    let buffer = off_grid();
    let mut input = vec![-1.0; MATTE_INPUT_LEN];
    assert!(matte_input(&view(&buffer), &mut input));
    assert_eq!(fingerprint(&input), LANDSCAPE_FINGERPRINT, "matte_input");
    let mut larger = vec![-1.0; SEGMENT_MAX_INPUT_LEN];
    assert!(segmenter_input_for(
        SegmenterKind::Landscape,
        &view(&buffer),
        &mut larger
    ));
    assert_eq!(
        fingerprint(&larger[..MATTE_INPUT_LEN]),
        LANDSCAPE_FINGERPRINT,
        "segmenter_input_for"
    );
}

#[test]
fn the_kinds_have_the_models_sizes() {
    use SegmenterKind::{Landscape, Multiclass};
    let sizes = [Landscape, Multiclass].map(|k| (k.width(), k.height(), k.len(), k.input_len()));
    assert_eq!(
        sizes,
        [
            (MATTE_WIDTH, MATTE_HEIGHT, MATTE_LEN, MATTE_INPUT_LEN),
            (256, 256, 65_536, 196_608)
        ]
    );
    assert_eq!(
        (SEGMENT_MAX_LEN, SEGMENT_MAX_INPUT_LEN),
        (Multiclass.len(), Multiclass.input_len())
    );
}

#[test]
fn multiclass_input_is_minus_one_to_one_and_stretched() {
    // At 1280 x 1024 every position x = 5 i, y = 4 j falls on a pixel; the
    // corner mapping is the landscape input's, with 256 rows.
    let colour = |x: u32, y: u32| [(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8];
    let buffer = painted(1280, 1024, colour);
    let kind = SegmenterKind::Multiclass;
    let mut input = vec![-7.0; kind.input_len()];
    assert!(segmenter_input_for(kind, &view(&buffer), &mut input));
    for j in 0..kind.height() {
        for i in 0..kind.width() {
            let k = 3 * (j * kind.width() + i);
            let want =
                colour(5 * i as u32, 4 * j as u32).map(|c| 2.0 * (f32::from(c) / 255.0) - 1.0);
            let got = [input[k], input[k + 1], input[k + 2]];
            let close = got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6);
            assert!(close, "({i}, {j}): {got:?} against {want:?}");
        }
    }
    let black = painted(64, 64, |_, _| [0, 0, 0]);
    assert!(segmenter_input_for(kind, &view(&black), &mut input));
    assert!(input.iter().all(|&v| v == -1.0), "black is -1");
    let white = painted(64, 64, |_, _| [255, 255, 255]);
    assert!(segmenter_input_for(kind, &view(&white), &mut input));
    assert!(input.iter().all(|&v| v == 1.0), "white is 1");
}

#[test]
fn multiclass_input_of_a_one_pixel_frame_is_that_pixel() {
    let buffer = painted(1, 1, |_, _| [10, 128, 250]);
    let kind = SegmenterKind::Multiclass;
    let mut input = vec![-7.0; kind.input_len()];
    assert!(segmenter_input_for(kind, &view(&buffer), &mut input));
    let want = [10.0f32, 128.0, 250.0].map(|c| 2.0 * (c / 255.0) - 1.0);
    for (k, rgb) in input.as_chunks::<3>().0.iter().enumerate() {
        let close = rgb.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6);
        assert!(close, "pixel {k}: {rgb:?} against {want:?}");
    }
}

#[test]
fn an_input_box_longer_than_the_kind_is_left_alone_past_its_length() {
    const UNTOUCHED: f32 = -7.0;
    let buffer = off_grid();
    for kind in [SegmenterKind::Landscape, SegmenterKind::Multiclass] {
        let mut input = vec![UNTOUCHED; SEGMENT_MAX_INPUT_LEN + 5];
        assert!(
            segmenter_input_for(kind, &view(&buffer), &mut input),
            "{kind:?}"
        );
        let (written, past) = input.split_at(kind.input_len());
        assert!(written.iter().all(|&v| v != UNTOUCHED), "{kind:?} written");
        assert!(past.iter().all(|&v| v == UNTOUCHED), "{kind:?} past");
        let mut short = vec![UNTOUCHED; kind.input_len() - 1];
        assert!(
            !segmenter_input_for(kind, &view(&buffer), &mut short),
            "{kind:?} short"
        );
    }
}
