// SPDX-License-Identifier: GPL-3.0-or-later
//! One criterion group for the render stage: `FrameCover::cover` at 1280x720
//! for each state and style that costs differently. Synthetic frames only
//! (`tests/fixtures/SOURCES.md`); the cover is called through
//! `test_support::run_cover`, without `compose`'s neutral pre-fill.

#![expect(
    clippy::unwrap_used,
    reason = "benchmark setup; a failed setup ends the run"
)]

use std::hint::black_box;
use std::sync::Arc;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use garim_core::test_support::{
    fake_plan, fake_plan_standing, fixed_generation, region_drawn, run_cover,
};
use garim_core::{
    CaptureTime, CoverRegion, CoverStyle, FaceLandmarks, FaceLostSetting, FrameBuffer, FrameSize,
    LandmarkPoint, PixelFormat, PixelRect, PolicyOutput, RegionDraw, Slot, TrackId, WholeFrameFill,
};
use garim_render::{
    Artwork, Bgr, CoverArtwork, CoverPicture, EmojiChoice, FittedPicture, FrameCover, MosaicSize,
    RenderSettings,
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

/// `regions` again, each with a track and eyes tilted by about 20 degrees
/// (the eye vector (100, 36)), so the artwork is drawn rotated and the
/// filter slots are looked up.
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
            let point = |x, y| LandmarkPoint { x, y };
            let landmarks = FaceLandmarks {
                right_eye: point(cx - 50, cy - 18),
                left_eye: point(cx + 50, cy + 18),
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
    }
}

/// 마지막 화면에서 멈추기 at 720p with 얼굴 전체: a covered frame of one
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
    let keeping = settings(CoverStyle::WholeFace, true);
    let mut cover = FrameCover::new(size(), keeping, artwork()).unwrap();
    let mut group = c.benchmark_group("cover");
    group.bench_function("720p_whole_face_1_face_kept", |b| {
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
/// (blurred until the mask drawing exists) kept on every call, and the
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
    use CoverStyle::{Mosaic, WholeFace};
    use FaceLostSetting::WholeFrameCover;
    use PolicyOutput::{Covered, FaceNotFound, NoPerson};
    let blur = FaceNotFound(FaceLostSetting::StrongBlur);
    bench_one(c, "720p_whole_face_1_face", WholeFace, Covered, &one_face());
    freeze(c);
    bench_one(
        c,
        "720p_whole_face_8_faces",
        WholeFace,
        Covered,
        &eight_faces(),
    );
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
    bench_one(c, "720p_strong_blur", WholeFace, blur, &[]);
    bench_one(c, "720p_pass_through", WholeFace, NoPerson, &[]);
    let solid = FaceNotFound(WholeFrameCover(WholeFrameFill::Solid));
    let image = FaceNotFound(WholeFrameCover(WholeFrameFill::Image));
    bench_one(c, "720p_whole_frame_solid", WholeFace, solid, &[]);
    bench_one(c, "720p_whole_frame_image", WholeFace, image, &[]);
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
    group.finish();
}

criterion_group!(benches, covers, mask_hold, mask_draw);
criterion_main!(benches);
