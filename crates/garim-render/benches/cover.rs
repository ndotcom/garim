// SPDX-License-Identifier: GPL-3.0-or-later
//! One criterion group for the render stage: `FrameCover::cover` at 1280x720
//! for each state and style that costs differently. Synthetic frames only
//! (`tests/fixtures/SOURCES.md`); the cover is called through
//! `test_support::run_cover`, without `compose`'s neutral pre-fill. The
//! group `mask_draw` times the 3D mask's draw (synthetic and dental), and
//! `gate` the mask's trust test.

#![expect(
    clippy::unwrap_used,
    reason = "benchmark setup; a failed setup ends the run"
)]

use std::hint::black_box;
use std::sync::Arc;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use garim_core::test_support::{
    fake_plan, fake_plan_standing, fixed_generation, region_drawn, run_cover, run_cover_with_matte,
    set_mask_pose,
};
use garim_core::{
    CaptureTime, CoverRegion, CoverStyle, FaceLandmarks, FaceLostSetting, FrameBuffer, FrameSize,
    LandmarkPoint, PixelFormat, PixelRect, PolicyOutput, RegionDraw, Slot, TrackId, WholeFrameFill,
};
use garim_render::{
    Artwork, Bgr, CoverArtwork, CoverPicture, EmojiChoice, FittedPicture, FrameCover, MaskShape,
    MaskTestPoints, MosaicSize, RenderSettings,
};

fn size() -> FrameSize {
    FrameSize::new(1280, 720).unwrap()
}

/// A gradient xor an integer hash, as the tests' pattern.
fn pattern(size: FrameSize) -> FrameBuffer {
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    for (i, byte) in buffer.frame_mut().plane_mut().0.iter_mut().enumerate() {
        let h = (i as u32).wrapping_mul(0x9E37_79B1);
        *byte = (i as u8) ^ (h >> 24) as u8;
    }
    buffer
}

fn region(x: i32, y: i32, width: u32, height: u32) -> CoverRegion {
    let rect = PixelRect {
        x,
        y,
        width,
        height,
    };
    CoverRegion::new(rect, None, None).unwrap()
}

/// One face of 300x360, the size of a face with its margin at 720p.
fn one_face() -> Vec<CoverRegion> {
    vec![region(490, 180, 300, 360)]
}

/// One close face of 1100x700, nearly the whole frame: the realistic
/// worst case of the artwork styles.
fn one_face_full_frame() -> Vec<CoverRegion> {
    vec![region(90, 10, 1100, 700)]
}

/// Eight faces of 150x180 in a 4x2 grid.
fn eight_faces() -> Vec<CoverRegion> {
    (0..8)
        .map(|i| region(40 + 300 * (i % 4), 100 + 300 * (i / 4), 150, 180))
        .collect()
}

/// 64 regions of 600x600, overlapping, none touching a frame edge.
fn sixty_four_overlapping() -> Vec<CoverRegion> {
    (0..64)
        .map(|i| region(10 + 10 * i, 10 + (i % 10) * 10, 600, 600))
        .collect()
}

/// 64 regions of the whole frame less a 1 px border, so none touches a
/// frame edge and every one is mosaicked: the most pixels a plan can make
/// the mosaic average (<https://github.com/ndotcom/garim/issues/51>).
fn sixty_four_full_frame(size: FrameSize) -> Vec<CoverRegion> {
    let (width, height) = (size.width() - 2, size.height() - 2);
    (0..64).map(|_| region(1, 1, width, height)).collect()
}

/// A 512x512 synthetic picture, the size of the bundled ones: a gradient
/// with a transparent quarter, as mask and every emoji.
fn artwork() -> CoverArtwork {
    let rgba = (0..512_u32 * 512)
        .flat_map(|i| {
            let (x, y) = (i % 512, i / 512);
            let alpha = if x < 128 && y < 128 { 0 } else { 0xFF };
            [(x / 2) as u8, (y / 2) as u8, 0x80, alpha]
        })
        .collect();
    let picture = Arc::new(Artwork::new(512, rgba).unwrap());
    CoverArtwork {
        mask: Arc::clone(&picture),
        emoji: std::array::from_fn(|_| Arc::clone(&picture)),
        whole_frame: None,
    }
}

/// A 1920x1080 synthetic picture, the size of the bundled background: a
/// gradient xor a hash, as `pattern`.
fn picture() -> CoverPicture {
    let bgra: Vec<u8> = (0..1920 * 1080 * 4_u32)
        .map(|i| (i as u8) ^ (i.wrapping_mul(0x9E37_79B1) >> 24) as u8)
        .collect();
    CoverPicture::new(1920, 1080, bgra.into()).unwrap()
}

/// `regions` again, each with a track and eyes tilted by about 20 degrees,
/// so the artwork is drawn rotated and the filter slots are looked up. The
/// eye vector is (100, 36) up to a region 300 wide and grows with wider
/// ones (a third of the width, same slope): eye points closer than an
/// eighth of the region's width are not used for the roll, and the
/// full-frame rows would then draw upright.
fn tilted(regions: &[CoverRegion]) -> Vec<CoverRegion> {
    regions
        .iter()
        .zip(0..)
        .map(|(region, id)| {
            let rect = region.rect();
            let (cx, cy) = (
                rect.x + rect.width as i32 / 2,
                rect.y + rect.height as i32 / 2,
            );
            let dx = (rect.width as i32 / 3).max(100);
            let dy = dx * 36 / 100;
            let (right_x, right_y) = (cx - dx / 2, cy - dy / 2);
            let point = |x, y| LandmarkPoint { x, y };
            let landmarks = FaceLandmarks {
                right_eye: point(right_x, right_y),
                left_eye: point(right_x + dx, right_y + dy),
                nose_tip: point(cx, cy),
                mouth_right: point(cx - 30, cy + 40),
                mouth_left: point(cx + 30, cy + 40),
            };
            CoverRegion::new(rect, Some(TrackId(id)), Some(landmarks)).unwrap()
        })
        .collect()
}

fn settings(style: CoverStyle, keep_covered: bool) -> RenderSettings {
    RenderSettings {
        style,
        colour: Bgr {
            blue: 0x21,
            green: 0x43,
            red: 0x65,
        },
        mosaic: MosaicSize::Medium,
        emoji: EmojiChoice::default(),
        keep_covered,
        mask_hold: false,
        background: garim_render::BackgroundEffect::None,
        picture: None,
        mask_kind: garim_render::MaskKind::Dental,
    }
}

/// 마지막 화면에서 멈추기 at 720p with 모자이크: a covered frame of one
/// detected face with the frame kept (the copy into the kept frame on
/// every call), and the freeze sending that kept frame.
fn freeze(c: &mut Criterion) {
    let camera = pattern(size());
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    let covered = fake_plan(frame.stamp(), PolicyOutput::Covered, &tilted(&one_face()));
    let frozen = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    let freeze = fake_plan(frame.stamp(), frozen, &[]);
    let keeping = settings(CoverStyle::Mosaic, true);
    let mut cover = FrameCover::new(size(), keeping, artwork()).unwrap();
    let mut group = c.benchmark_group("cover");
    group.bench_function("720p_mosaic_1_face_kept", |b| {
        b.iter(|| run_cover(&mut cover, black_box(frame), &covered, out.frame_mut()).unwrap());
    });
    // Kept here too, so a filtered run that skips the bench above still
    // freezes the kept frame rather than drawing the solid cover.
    run_cover(&mut cover, frame, &covered, out.frame_mut()).unwrap();
    group.bench_function("720p_freeze", |b| {
        b.iter(|| run_cover(&mut cover, black_box(frame), &freeze, out.frame_mut()).unwrap());
    });
}

/// `regions` drawn `draw`, each with a track.
fn drawn_as(regions: &[CoverRegion], draw: RegionDraw) -> Vec<CoverRegion> {
    let ids = (0..).map(TrackId);
    let drawn = regions.iter().zip(ids);
    drawn
        .map(|(r, id)| region_drawn(r.rect(), Some(id), r.landmarks(), draw).unwrap())
        .collect()
}

/// The health-mask style with its hold switched on, at 720p: the blur of
/// one face for a far (128x128), a typical (300x360) and a close
/// (1100x700) face, and eight overlapping 600x600 regions, whose sources
/// each reach most of the frame; then a live frame of one `Mask` region
/// (blurred: this cover has no mask shape) kept on every call, and the
/// stand on that kept frame.
fn mask_hold(c: &mut Criterion) {
    let hold = RenderSettings {
        mask_hold: true,
        ..settings(CoverStyle::Mask, false)
    };
    let blur = RegionDraw::Blur;
    let eight: Vec<_> = (0..8)
        .map(|i| region(40 + 80 * i, 20 + 10 * i, 600, 600))
        .collect();
    for (name, regions) in [
        (
            "720p_blur_region_far_face",
            vec![region(576, 296, 128, 128)],
        ),
        ("720p_blur_region_1_face", one_face()),
        ("720p_blur_region_close_face", one_face_full_frame()),
        ("720p_blur_region_8_large_overlapping", eight),
    ] {
        let plan_regions = drawn_as(&regions, blur);
        bench_hold(c, name, hold, &plan_regions, None);
    }
    let masked = drawn_as(&tilted(&one_face()), RegionDraw::Mask(Slot::First));
    bench_hold(c, "720p_mask_hold_1_face_live_kept", hold, &masked, None);
    bench_hold(c, "720p_stand", hold, &masked, Some(Duration::ZERO));
}

/// `run_cover` at 720p under `Covered` with `regions`, and a stand
/// request for `not_before` when given (a live frame is kept first, so
/// every call stands).
fn bench_hold(
    c: &mut Criterion,
    name: &str,
    settings: RenderSettings,
    regions: &[CoverRegion],
    not_before: Option<Duration>,
) {
    let camera = pattern(size());
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    let live = fake_plan(frame.stamp(), PolicyOutput::Covered, regions);
    let mut cover = FrameCover::new(size(), settings, artwork()).unwrap();
    run_cover(&mut cover, frame, &live, out.frame_mut()).unwrap();
    let plan = match not_before {
        Some(t) => fake_plan_standing(
            frame.stamp(),
            PolicyOutput::Covered,
            regions,
            CaptureTime::from_duration(t),
        ),
        None => live,
    };
    c.benchmark_group("cover").bench_function(name, |b| {
        b.iter(|| run_cover(&mut cover, black_box(frame), &plan, out.frame_mut()).unwrap());
    });
}

/// `bench_in` at 720p with 보통.
fn bench_one(
    c: &mut Criterion,
    name: &str,
    style: CoverStyle,
    policy: PolicyOutput,
    regions: &[CoverRegion],
) {
    let setup = (size(), MosaicSize::Medium);
    bench_in(c, name, setup, style, policy, regions);
}

fn bench_in(
    c: &mut Criterion,
    name: &str,
    (size, mosaic): (FrameSize, MosaicSize),
    style: CoverStyle,
    policy: PolicyOutput,
    regions: &[CoverRegion],
) {
    let camera = pattern(size);
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    let plan = fake_plan(frame.stamp(), policy, regions);
    let settings = RenderSettings {
        mosaic,
        ..settings(style, false)
    };
    let image = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover(WholeFrameFill::Image));
    let whole_frame = (policy == image).then(|| FittedPicture::fit(&picture(), size).unwrap());
    let artwork = CoverArtwork {
        whole_frame,
        ..artwork()
    };
    let mut cover = FrameCover::new(size, settings, artwork).unwrap();
    c.benchmark_group("cover").bench_function(name, |b| {
        b.iter(|| run_cover(&mut cover, black_box(frame), &plan, out.frame_mut()).unwrap());
    });
}

fn covers(c: &mut Criterion) {
    use CoverStyle::Mosaic;
    use FaceLostSetting::WholeFrameCover;
    use PolicyOutput::{Covered, FaceNotFound, NoPerson};
    let blur = FaceNotFound(FaceLostSetting::StrongBlur);
    freeze(c);
    bench_one(c, "720p_mosaic_1_face", Mosaic, Covered, &one_face());
    bench_one(c, "720p_mosaic_8_faces", Mosaic, Covered, &eight_faces());
    let overlapping = sixty_four_overlapping();
    bench_one(
        c,
        "720p_mosaic_64_overlapping",
        Mosaic,
        Covered,
        &overlapping,
    );
    bench_one(c, "720p_strong_blur", Mosaic, blur, &[]);
    bench_one(c, "720p_pass_through", Mosaic, NoPerson, &[]);
    let solid = FaceNotFound(WholeFrameCover(WholeFrameFill::Solid));
    let image = FaceNotFound(WholeFrameCover(WholeFrameFill::Image));
    bench_one(c, "720p_whole_frame_solid", Mosaic, solid, &[]);
    bench_one(c, "720p_whole_frame_image", Mosaic, image, &[]);
    // Off the frame path: once per cover factory, not per frame.
    let picture = picture();
    c.benchmark_group("cover")
        .sample_size(10)
        .bench_function("fit_1080p_picture_to_720p", |b| {
            b.iter(|| FittedPicture::fit(black_box(&picture), size()).unwrap());
        });
    let full_hd = FrameSize::new(1920, 1080).unwrap();
    for (name, size) in [
        ("720p_mosaic_64_full_frame", size()),
        ("1080p_mosaic_64_full_frame", full_hd),
    ] {
        let regions = sixty_four_full_frame(size);
        let setup = (size, MosaicSize::Fine);
        bench_in(c, name, setup, Mosaic, PolicyOutput::Holding, &regions);
    }
    // The artwork styles: one face, eight, one close face filling the
    // frame, and the worst case of 64 full-frame regions, each drawn
    // rotated.
    let full_frame = sixty_four_full_frame(size());
    for (style, label) in [(CoverStyle::Mask, "mask"), (CoverStyle::Emoji, "emoji")] {
        for (count, regions) in [
            ("1_face", tilted(&one_face())),
            ("8_faces", tilted(&eight_faces())),
            ("1_face_full_frame", tilted(&one_face_full_frame())),
            ("64_full_frame", tilted(&full_frame)),
        ] {
            let name = format!("720p_{label}_{count}");
            bench_one(c, &name, style, Covered, &regions);
        }
    }
}

/// A pose turned by `yaw` (sine, cosine given) at `translation`.
fn mask_pose((sin, cos): (f32, f32), translation: [f32; 3]) -> garim_core::FacePose {
    let rotation = [[cos, 0.0, sin], [0.0, 1.0, 0.0], [-sin, 0.0, cos]];
    garim_core::FacePose::new(rotation, translation, 1.0).unwrap()
}

/// The 3D mask's draw (`mask_draw/`) through `hooks::MaskBench`, on the
/// synthetic mask (4,096 triangles; no drawing of a face) over the
/// pattern. At 22 cm the synthetic mask covers about the 38,000 pixels of
/// a near face at 720p; at 8.6 cm about 250,000.
fn mask_draw(c: &mut Criterion) {
    let ahead = (0.0, 1.0);
    let cases = [
        ("720p_near_face", vec![mask_pose(ahead, [0.0, 0.0, -22.0])]),
        (
            "720p_two_near_faces",
            vec![
                mask_pose(ahead, [-8.0, 0.0, -22.0]),
                mask_pose(ahead, [8.0, 0.0, -22.0]),
            ],
        ),
        ("720p_close_face", vec![mask_pose(ahead, [0.0, 0.0, -8.6])]),
        (
            "720p_turned_60",
            vec![mask_pose((0.866_025_4, 0.5), [0.0, 0.0, -22.0])],
        ),
    ];
    let mut group = c.benchmark_group("mask_draw");
    for (name, poses) in cases {
        let mut bench = garim_render::hooks::MaskBench::new(size()).unwrap();
        let mut out = pattern(size());
        group.bench_function(name, |b| {
            b.iter(|| black_box(bench.draw(&poses, &mut out.frame_mut()).unwrap()));
        });
    }
    let mut bench = garim_render::hooks::MaskBench::without_cords(size()).unwrap();
    let mut out = pattern(size());
    let near = [mask_pose(ahead, [0.0, 0.0, -22.0])];
    group.bench_function("720p_near_face_no_cords", |b| {
        b.iter(|| black_box(bench.draw(&near, &mut out.frame_mut()).unwrap()));
    });
    let close = [mask_pose(ahead, [0.0, 0.0, -8.6])];
    group.bench_function("720p_close_face_no_cords", |b| {
        b.iter(|| black_box(bench.draw(&close, &mut out.frame_mut()).unwrap()));
    });
    for (name, poses) in dental_cases() {
        let mut bench = garim_render::hooks::MaskBench::dental(size()).unwrap();
        let mut out = pattern(size());
        group.bench_function(name, |b| {
            b.iter(|| black_box(bench.draw(&poses, &mut out.frame_mut()).unwrap()));
        });
    }
    group.finish();
}

/// Distances (cm, the canonical origin's) of the dental rows: at 36.5 cm
/// the dental mask draws about 38,000 fully covered pixels at 720p (35 cm:
/// 41,422; 38 cm: 34,489), at 16 cm 244,648; measured with
/// `hooks::MaskBench::dental`. `mask_draw` tests pose the same values.
const NEAR_CM: f32 = 36.5;
const CLOSE_CM: f32 = 16.0;
/// Half the distance between the two near faces (cm).
const TWO_APART_CM: f32 = 11.0;

/// The `mask_draw/720p_*_dental` rows: the dental mask (475 vertices,
/// 864 triangles, cords on) at the distances that give about the same
/// pixels as the synthetic rows (near face about 38,000 fully covered
/// pixels, close face about 250,000); the two near faces side by side.
fn dental_cases() -> [(&'static str, Vec<garim_core::FacePose>); 4] {
    let ahead = (0.0, 1.0);
    [
        (
            "720p_near_face_dental",
            vec![mask_pose(ahead, [0.0, 0.0, -NEAR_CM])],
        ),
        (
            "720p_two_near_faces_dental",
            vec![
                mask_pose(ahead, [-TWO_APART_CM, 0.0, -NEAR_CM]),
                mask_pose(ahead, [TWO_APART_CM, 0.0, -NEAR_CM]),
            ],
        ),
        (
            "720p_close_face_dental",
            vec![mask_pose(ahead, [0.0, 0.0, -CLOSE_CM])],
        ),
        (
            "720p_turned_60_dental",
            vec![mask_pose((0.866_025_4, 0.5), [0.0, 0.0, -NEAR_CM])],
        ),
    ]
}

/// The trust test's three points for a face placed at `translation` (cm,
/// no turn): MediaPipe's canonical nose tip and mouth corners (vertices 1,
/// 61 and 291), projected.
fn face_at(translation: [f32; 3]) -> (garim_core::FacePose, MaskTestPoints) {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let pose = garim_core::FacePose::new(identity, translation, 1.0).unwrap();
    let at = |p: [f32; 3]| {
        let placed = [0, 1, 2].map(|i| p[i] + translation[i]);
        let projected = garim_core::project(placed, size()).unwrap();
        [projected.x(), projected.y()]
    };
    let points = MaskTestPoints {
        nose_tip: at([0.0, -1.126_865, 7.475_604]),
        mouth_right: at([-2.456_206, -4.342_621, 4.283_884]),
        mouth_left: at([2.456_206, -4.342_621, 4.283_884]),
    };
    (pose, points)
}

/// `gate/mask_inside_two_faces`: the mask's trust test (`MaskShape::covers`)
/// on two faces at 720p, both passing, with the dental shape. The group is
/// named after the gate it belongs to; `garim-vision`'s bench has a group
/// of the same name; criterion keeps the two apart by the function's name.
fn gate(c: &mut Criterion) {
    let shape = MaskShape::dental().unwrap();
    let faces = [face_at([-15.0, 0.0, -60.0]), face_at([15.0, 0.0, -60.0])];
    for (pose, points) in &faces {
        assert!(shape.covers(pose, size(), points), "a face must pass");
    }
    c.benchmark_group("gate")
        .bench_function("mask_inside_two_faces", |b| {
            b.iter(|| {
                for (pose, points) in &faces {
                    black_box(shape.covers(black_box(pose), size(), black_box(points)));
                }
            });
        });
}

/// `cover/720p_dental_mask_*`: `FrameCover` with the hold and the dental
/// shape (`with_mask`), every step of a live frame (the picture copied,
/// the masks prepared and drawn far to near, the frame kept), each face a
/// `Mask` region with its pose, at the distances of the `mask_draw` dental
/// rows. The two close faces stand 7 cm either side of the axis at 16 cm.
/// `cover/720p_three_panel_mask_{1_face,2_faces,close_face}`: the same with
/// the three-panel shape.
fn mask_cover(c: &mut Criterion) {
    let ahead = (0.0, 1.0);
    let hold = RenderSettings {
        mask_hold: true,
        ..settings(CoverStyle::Mask, false)
    };
    let cases = [
        (
            "720p_dental_mask_1_face",
            vec![(region(490, 180, 300, 360), [0.0, 0.0, -NEAR_CM])],
        ),
        (
            "720p_dental_mask_2_faces",
            vec![
                (region(313, 180, 300, 360), [-TWO_APART_CM, 0.0, -NEAR_CM]),
                (region(667, 180, 300, 360), [TWO_APART_CM, 0.0, -NEAR_CM]),
            ],
        ),
        (
            "720p_dental_mask_close_face",
            vec![(region(90, 10, 1100, 700), [0.0, 0.0, -CLOSE_CM])],
        ),
        (
            "720p_dental_mask_2_close_faces",
            vec![
                (region(0, 10, 700, 700), [-7.0, 0.0, -CLOSE_CM]),
                (region(580, 10, 700, 700), [7.0, 0.0, -CLOSE_CM]),
            ],
        ),
    ];
    let camera = pattern(size());
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    // The three-panel rows: the same faces as the dental mask's first three
    // rows, with `MaskShape::three_panel()` (its own ear cords, flat maps).
    let three_panel = cases.iter().take(3).map(|(name, faces)| {
        let name = name.replace("dental", "three_panel");
        (name, MaskShape::three_panel as fn() -> _, faces.clone())
    });
    let rows: Vec<_> = cases
        .iter()
        .map(|(name, faces)| {
            (
                (*name).to_owned(),
                MaskShape::dental as fn() -> _,
                faces.clone(),
            )
        })
        .chain(three_panel)
        .collect();
    let mut group = c.benchmark_group("cover");
    for (name, shape, faces) in rows {
        let slots = [Slot::First, Slot::Second];
        let regions: Vec<CoverRegion> = faces
            .iter()
            .zip(slots)
            .map(|((r, _), slot)| {
                region_drawn(r.rect(), None, None, RegionDraw::Mask(slot)).unwrap()
            })
            .collect();
        let mut plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &regions);
        for ((_, at), slot) in faces.iter().zip(slots) {
            set_mask_pose(&mut plan, slot, mask_pose(ahead, *at));
        }
        let mut cover = FrameCover::new(size(), hold, artwork())
            .unwrap()
            .with_mask(shape())
            .unwrap();
        group.bench_function(name, |b| {
            b.iter(|| run_cover(&mut cover, black_box(frame), &plan, out.frame_mut()).unwrap());
        });
    }
    group.finish();
}

/// The background effect's synthetic mattes (ADR-0028): soft-edged, flat
/// 128 (every pixel blended), empty and full.
fn mattes() -> [(&'static str, garim_core::Matte); 4] {
    use garim_render::hooks::{flat_matte, soft_edge_matte};
    [
        ("soft_edge", soft_edge_matte()),
        ("half", flat_matte(128)),
        ("empty", flat_matte(0)),
        ("full", flat_matte(255)),
    ]
}

/// `composite/720p_{blur,picture}_{matte}`: `FrameCover::cover` under
/// `NoPerson` with 흐림 or 이미지 (a fitted 1920x1080 picture) and a
/// matte run on the frame: the composite written straight into the output.
fn composite(c: &mut Criterion) {
    use garim_render::BackgroundEffect;
    let camera = pattern(size());
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    let plan = fake_plan(frame.stamp(), PolicyOutput::NoPerson, &[]);
    let mut group = c.benchmark_group("composite");
    for (label, effect) in [
        ("blur", BackgroundEffect::Blur),
        ("picture", BackgroundEffect::Picture),
    ] {
        for (shape, mut matte) in mattes() {
            matte.commit(frame.stamp());
            let settings = RenderSettings {
                background: effect,
                ..settings(CoverStyle::Mosaic, false)
            };
            let mut cover = FrameCover::new(size(), settings, artwork_with_background()).unwrap();
            group.bench_function(format!("720p_{label}_{shape}"), |b| {
                b.iter(|| {
                    run_cover_with_matte(
                        &mut cover,
                        black_box(frame),
                        &plan,
                        Some(&matte),
                        out.frame_mut(),
                    )
                    .unwrap()
                });
            });
        }
    }
    group.finish();
}

/// The synthetic artwork with the 1920x1080 picture fitted to 720p.
fn artwork_with_background() -> CoverArtwork {
    CoverArtwork {
        whole_frame: Some(FittedPicture::fit(&picture(), size()).unwrap()),
        ..artwork()
    }
}

/// `cover/720p_dental_mask_{1_face,close_face}_bg_{blur,picture}`: the
/// `720p_dental_mask_*` rows with the background effect and the soft-edged
/// matte run on the frame: the composite, the picture copied from it, the
/// mask drawn over it and the frame kept.
fn background_cover(c: &mut Criterion) {
    use garim_render::BackgroundEffect;
    let hold = RenderSettings {
        mask_hold: true,
        ..settings(CoverStyle::Mask, false)
    };
    let near = (region(490, 180, 300, 360), [0.0, 0.0, -NEAR_CM]);
    let close = (region(90, 10, 1100, 700), [0.0, 0.0, -CLOSE_CM]);
    let cases = [
        (
            "720p_dental_mask_1_face_bg_blur",
            near,
            BackgroundEffect::Blur,
        ),
        (
            "720p_dental_mask_1_face_bg_picture",
            near,
            BackgroundEffect::Picture,
        ),
        (
            "720p_dental_mask_close_face_bg_blur",
            close,
            BackgroundEffect::Blur,
        ),
    ];
    let camera = pattern(size());
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    let mut matte = garim_render::hooks::soft_edge_matte();
    matte.commit(frame.stamp());
    let mut group = c.benchmark_group("cover");
    for (name, (face, at), effect) in cases {
        let regions =
            [region_drawn(face.rect(), None, None, RegionDraw::Mask(Slot::First)).unwrap()];
        let mut plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &regions);
        set_mask_pose(&mut plan, Slot::First, mask_pose((0.0, 1.0), at));
        let settings = RenderSettings {
            background: effect,
            ..hold
        };
        let mut cover = FrameCover::new(size(), settings, artwork_with_background())
            .unwrap()
            .with_mask(MaskShape::dental())
            .unwrap();
        group.bench_function(name, |b| {
            b.iter(|| {
                run_cover_with_matte(
                    &mut cover,
                    black_box(frame),
                    &plan,
                    Some(&matte),
                    out.frame_mut(),
                )
                .unwrap()
            });
        });
    }
    group.finish();
}

/// `composite/1080p_blur_soft_edge`: the `720p_blur_soft_edge` row at
/// 1920x1080 (no budget row; recorded as a figure).
fn composite_1080p(c: &mut Criterion) {
    use garim_render::BackgroundEffect;
    let size = FrameSize::new(1920, 1080).unwrap();
    let camera = pattern(size);
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    let plan = fake_plan(frame.stamp(), PolicyOutput::NoPerson, &[]);
    let mut matte = garim_render::hooks::soft_edge_matte();
    matte.commit(frame.stamp());
    let settings = RenderSettings {
        background: BackgroundEffect::Blur,
        ..settings(CoverStyle::Mosaic, false)
    };
    let artwork = CoverArtwork {
        whole_frame: Some(FittedPicture::fit(&picture(), size).unwrap()),
        ..artwork()
    };
    let mut cover = FrameCover::new(size, settings, artwork).unwrap();
    let mut group = c.benchmark_group("composite");
    group.bench_function("1080p_blur_soft_edge", |b| {
        b.iter(|| {
            run_cover_with_matte(
                &mut cover,
                black_box(frame),
                &plan,
                Some(&matte),
                out.frame_mut(),
            )
            .unwrap()
        });
    });
    group.finish();
}

/// `guided/coefficients_256x144`: the matte thread's edge filter on a
/// 256x144 input with a stepped weight, then the clear of its scratch, as
/// one step of the matte thread does.
fn guided(c: &mut Criterion) {
    use garim_render::{GuideScratch, MATTE_HEIGHT, MATTE_WIDTH, coefficients};
    let (width, height) = (MATTE_WIDTH, MATTE_HEIGHT);
    let len = width * height;
    let rgb: Vec<f32> = (0..3 * len as u32)
        .map(|i| f32::from((i as u8) ^ (i.wrapping_mul(0x9E37_79B1) >> 24) as u8) / 255.0)
        .collect();
    let weights: Vec<f32> = (0..len)
        .map(|i| f32::from(u8::from(i % width < 128)))
        .collect();
    let mut scratch = GuideScratch::new(width, height).unwrap();
    let mut planes = [vec![0.0; len], vec![0.0; len], vec![0.0; len]];
    let [slope, offset, plain] = &mut planes;
    let mut group = c.benchmark_group("guided");
    group.bench_function("coefficients_256x144", |b| {
        b.iter(|| {
            let ran = coefficients(
                &mut scratch,
                width,
                height,
                black_box(&rgb),
                black_box(&weights),
                slope,
                offset,
                plain,
            );
            scratch.clear();
            ran
        });
    });
    group.finish();
}

criterion_group!(
    benches,
    covers,
    mask_hold,
    mask_draw,
    mask_cover,
    gate,
    composite,
    composite_1080p,
    guided,
    background_cover
);
criterion_main!(benches);
