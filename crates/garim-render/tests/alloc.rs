// SPDX-License-Identifier: GPL-3.0-or-later
//! `FrameCover::cover` allocates nothing once the cover exists, from the
//! first frame on, in every state and with every style.
//!
//! A small counting allocator local to this test binary (the test-only
//! exception in `rust.md`) counts the allocations and reallocations made on
//! this thread while it is armed. Every input is built before counting
//! starts, so only the code under test is counted.

#![expect(
    clippy::unwrap_used,
    reason = "test setup; a failed setup fails the test"
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::sync::Arc;
use std::time::Duration;

use garim_core::test_support::{
    fake_plan, fake_plan_standing, fixed_generation, region_drawn, run_cover, run_cover_with_matte,
};
use garim_core::{
    CaptureTime, CoverPlan, CoverPolicy, CoverRegion, CoverStyle, FaceLandmarks, FaceLostSetting,
    FacePose, FrameBuffer, FrameSize, LandmarkPoint, PixelFormat, PixelRect, PolicyOutput,
    RegionDraw, Slot, TrackId, WholeFrameFill,
};
use garim_render::{
    Artwork, BackgroundEffect, Bgr, CoverArtwork, CoverPicture, EmojiChoice, FittedPicture,
    FrameCover, MaskShape, MaskTestPoints, MosaicSize, RenderSettings,
};

thread_local! {
    // `const` initialisation with no destructor: reading it never allocates.
    static ARMED: Cell<bool> = const { Cell::new(false) };
    // Per thread, like `ARMED`: `cargo test` runs tests on parallel
    // threads, and a shared count would add another armed test's
    // allocations to this one's.
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

/// Counts every allocation and reallocation made on an armed thread.
struct Counting;

fn count() {
    if ARMED.with(Cell::get) {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
    }
}

// SAFETY: every method forwards to `System` with the caller's arguments
// unchanged, so `System`'s contract is this allocator's; the counting
// touches only const thread-locals, which neither allocate nor free.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Allocations made by `work` on this thread.
fn allocations_in(work: impl FnOnce()) -> usize {
    let before = ALLOCATIONS.with(Cell::get);
    ARMED.with(|armed| armed.set(true));
    work();
    ARMED.with(|armed| armed.set(false));
    ALLOCATIONS.with(Cell::get) - before
}

fn settings(style: CoverStyle) -> RenderSettings {
    RenderSettings {
        style,
        colour: Bgr {
            blue: 0x21,
            green: 0x43,
            red: 0x65,
        },
        mosaic: MosaicSize::Fine,
        emoji: EmojiChoice::default(),
        keep_covered: false,
        mask_hold: false,
        background: garim_render::BackgroundEffect::None,
        picture: None,
        mask_kind: garim_render::MaskKind::Dental,
    }
}

/// A 16x16 synthetic picture, half opaque, as both mask and emoji.
fn artwork() -> CoverArtwork {
    let rgba = (0..16 * 16)
        .flat_map(|i| {
            if i % 3 == 0 {
                [0; 4]
            } else {
                [0x90, 0x80, 0x70, 0xFF]
            }
        })
        .collect();
    let picture = Arc::new(Artwork::new(16, rgba).unwrap());
    CoverArtwork {
        mask: Arc::clone(&picture),
        emoji: std::array::from_fn(|_| Arc::clone(&picture)),
        whole_frame: None,
    }
}

/// `artwork` with a synthetic 64x48 picture fitted to `size`, so the
/// image cover draws it.
fn artwork_with_picture(size: FrameSize) -> CoverArtwork {
    let bgra: Vec<u8> = (0..64 * 48_u32)
        .flat_map(|i| [i as u8, (i / 64) as u8, 0x40, 0xFF])
        .collect();
    let picture = CoverPicture::new(64, 48, bgra.into()).unwrap();
    CoverArtwork {
        whole_frame: Some(FittedPicture::fit(&picture, size).unwrap()),
        ..artwork()
    }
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

#[test]
fn the_counter_sees_an_allocation() {
    assert_eq!(allocations_in(|| drop(black_box(Box::new(7_u64)))), 1);
}

#[test]
fn cover_allocates_nothing_after_construction() {
    use FaceLostSetting::{ShowAsIs, StrongBlur, WholeFrameCover};
    let size = FrameSize::new(320, 180).unwrap();
    let camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    // 320x180 keeps the debug-build test fast; the blur's factor is 4 here,
    // so its downscale, passes and upscale all run, and no buffer depends on
    // the frame size after construction. One region inside, one cut by an
    // edge, one in a corner, two overlapping.
    let regions = [
        region(25, 25, 75, 90),
        region(275, 50, 75, 90),
        region(-12, -12, 50, 50),
        region(125, 75, 50, 50),
        region(150, 88, 50, 50),
    ];
    let policies = [
        PolicyOutput::Covered,
        PolicyOutput::Holding,
        PolicyOutput::FaceNotFound(StrongBlur),
        PolicyOutput::FaceNotFound(WholeFrameCover(WholeFrameFill::Solid)),
        PolicyOutput::FaceNotFound(WholeFrameCover(WholeFrameFill::Image)),
        PolicyOutput::FaceNotFound(ShowAsIs),
        PolicyOutput::FaceNotFound(FaceLostSetting::Freeze),
        PolicyOutput::NoPerson,
    ];
    let plans: Vec<CoverPlan> = policies
        .iter()
        .map(|policy| fake_plan(frame.stamp(), *policy, &regions))
        .collect();
    for style in [CoverStyle::Mosaic, CoverStyle::Mask, CoverStyle::Emoji] {
        // Without a whole-frame picture and with one, so the image cover's
        // copy is counted too.
        for artwork in [artwork(), artwork_with_picture(size)] {
            let mut cover = FrameCover::new(size, settings(style), artwork).unwrap();
            for plan in &plans {
                let counted = allocations_in(|| {
                    run_cover(&mut cover, frame, plan, out.frame_mut()).unwrap();
                });
                assert_eq!(counted, 0, "{style:?} {:?}", plan.policy());
            }
        }
    }
}

/// The background effect (ADR-0028), 흐림 and 이미지, with and without a
/// picture, a soft-edged matte and none, under every state, with the
/// freeze's keeping and with the hold's region blurs: nothing allocated.
#[test]
fn background_effect_allocates_nothing_per_frame() {
    use garim_render::hooks::soft_edge_matte;
    let size = FrameSize::new(320, 180).unwrap();
    let camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    let mut matte = soft_edge_matte();
    matte.commit(frame.stamp());
    let regions = [
        region_drawn(
            PixelRect {
                x: 25,
                y: 25,
                width: 75,
                height: 90,
            },
            None,
            None,
            RegionDraw::Blur,
        )
        .unwrap(),
        region(150, 88, 50, 50),
    ];
    let plans: Vec<CoverPlan> = every_policy()
        .iter()
        .map(|policy| fake_plan(frame.stamp(), *policy, &regions))
        .collect();
    let keeping = RenderSettings {
        keep_covered: true,
        ..settings(CoverStyle::Mosaic)
    };
    let hold = RenderSettings {
        mask_hold: true,
        ..settings(CoverStyle::Mask)
    };
    let effects = [BackgroundEffect::Blur, BackgroundEffect::Picture];
    for (base, effect) in [keeping, hold]
        .into_iter()
        .flat_map(|s| effects.map(|e| (s, e)))
    {
        let settings = RenderSettings {
            background: effect,
            ..base
        };
        for artwork in [artwork(), artwork_with_picture(size)] {
            let mut cover = FrameCover::new(size, settings, artwork).unwrap();
            for (plan, matte) in plans.iter().flat_map(|p| [(p, Some(&matte)), (p, None)]) {
                let counted = allocations_in(|| {
                    run_cover_with_matte(&mut cover, frame, plan, matte, out.frame_mut()).unwrap();
                });
                assert_eq!(counted, 0, "{effect:?} {:?}", plan.policy());
            }
        }
    }
}

/// The matte thread's edge filter and the clear of its scratch allocate
/// nothing once the scratch and the planes exist.
#[test]
fn coefficients_allocates_nothing() {
    use garim_render::{GuideScratch, MATTE_HEIGHT, MATTE_WIDTH, coefficients};
    let (width, height) = (MATTE_WIDTH, MATTE_HEIGHT);
    let len = width * height;
    let rgb: Vec<f32> = (0..3 * len).map(|i| (i % 255) as f32 / 255.0).collect();
    let weights: Vec<f32> = (0..len).map(|i| ((i % width) < 128) as u8 as f32).collect();
    let mut scratch = GuideScratch::new(width, height).unwrap();
    let mut planes = [vec![0.0; len], vec![0.0; len], vec![0.0; len]];
    let [slope, offset, plain] = &mut planes;
    let mut ran = false;
    let counted = allocations_in(|| {
        ran = coefficients(
            &mut scratch,
            width,
            height,
            &rgb,
            &weights,
            slope,
            offset,
            plain,
        );
        scratch.clear();
    });
    assert!(ran);
    assert_eq!(counted, 0);
}

/// Every whole-frame and per-face policy.
fn every_policy() -> [PolicyOutput; 8] {
    use FaceLostSetting::{Freeze, ShowAsIs, StrongBlur, WholeFrameCover};
    [
        PolicyOutput::Covered,
        PolicyOutput::Holding,
        PolicyOutput::FaceNotFound(StrongBlur),
        PolicyOutput::FaceNotFound(WholeFrameCover(WholeFrameFill::Solid)),
        PolicyOutput::FaceNotFound(WholeFrameCover(WholeFrameFill::Image)),
        PolicyOutput::FaceNotFound(ShowAsIs),
        PolicyOutput::FaceNotFound(Freeze),
        PolicyOutput::NoPerson,
    ]
}

/// `CoverPolicy::MAX_REGIONS` regions, each with a track and tilted eyes,
/// one more than fits cut by the frame edge.
fn tracked_regions(shift: i32) -> Vec<CoverRegion> {
    (0..CoverPolicy::MAX_REGIONS as i32)
        .map(|i| {
            let (x, y) = (5 * i + shift - 10, 2 * i);
            let rect = PixelRect {
                x,
                y,
                width: 60,
                height: 70,
            };
            let point = |x, y| LandmarkPoint { x, y };
            let landmarks = FaceLandmarks {
                right_eye: point(x + 15, y + 25),
                left_eye: point(x + 45, y + 33),
                nose_tip: point(x + 30, y + 40),
                mouth_right: point(x + 20, y + 55),
                mouth_left: point(x + 40, y + 55),
            };
            CoverRegion::new(rect, Some(TrackId(i as u32)), Some(landmarks)).unwrap()
        })
        .collect()
}

/// Both artwork styles with a full plan of tracked regions over frames
/// that move them 33 ms apart, so every filter slot is taken, filtered and
/// (on the last frame, with half the tracks gone) freed; the generation
/// changes once.
#[test]
fn artwork_allocates_nothing_with_every_slot_in_use() {
    let size = FrameSize::new(320, 180).unwrap();
    let camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let frames: Vec<_> = (0..4_u64)
        .map(|i| {
            let generation = fixed_generation(1 + i / 3);
            let frame = camera.frame(
                generation,
                i,
                CaptureTime::from_duration(Duration::from_millis(33 * i)),
            );
            let mut regions = tracked_regions(3 * i as i32);
            if i == 2 {
                regions.truncate(CoverPolicy::MAX_REGIONS / 2);
            }
            (
                frame,
                fake_plan(frame.stamp(), PolicyOutput::Covered, &regions),
            )
        })
        .collect();
    for style in [CoverStyle::Mask, CoverStyle::Emoji] {
        let mut cover = FrameCover::new(size, settings(style), artwork()).unwrap();
        for (frame, plan) in &frames {
            let counted = allocations_in(|| {
                run_cover(&mut cover, *frame, plan, out.frame_mut()).unwrap();
            });
            assert_eq!(counted, 0, "{style:?} frame {}", frame.sequence());
        }
    }
}

#[test]
fn changing_the_colour_retints_without_allocating_per_frame() {
    let size = FrameSize::new(320, 180).unwrap();
    let camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let frame = camera.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    let plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &tracked_regions(0));
    let mut cover = FrameCover::new(size, settings(CoverStyle::Mask), artwork()).unwrap();
    let other = RenderSettings {
        colour: Bgr {
            blue: 1,
            green: 2,
            red: 3,
        },
        ..settings(CoverStyle::Mask)
    };
    let counted = allocations_in(|| {
        cover.set_settings(other);
        run_cover(&mut cover, frame, &plan, out.frame_mut()).unwrap();
    });
    assert_eq!(counted, 0);
}

/// With the frame kept for the freeze: the copy into the kept frame after
/// a covered frame, the freeze from it, and the solid fill once it is too
/// old or of another generation.
#[test]
fn keeping_and_freezing_allocate_nothing() {
    let size = FrameSize::new(320, 180).unwrap();
    let camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let at = |generation: u64, secs: u64| {
        camera.frame(
            fixed_generation(generation),
            secs,
            CaptureTime::from_duration(Duration::from_secs(secs)),
        )
    };
    let freeze = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    let covered = at(1, 0);
    let steps = [
        (covered, PolicyOutput::Covered, tracked_regions(0)),
        (at(1, 1), freeze, Vec::new()),
        (at(1, 61), freeze, Vec::new()),
        (at(2, 62), freeze, Vec::new()),
    ];
    let plans: Vec<_> = steps
        .iter()
        .map(|(frame, policy, regions)| (*frame, fake_plan(frame.stamp(), *policy, regions)))
        .collect();
    let keeping = RenderSettings {
        keep_covered: true,
        ..settings(CoverStyle::Mosaic)
    };
    let mut cover = FrameCover::new(size, keeping, artwork()).unwrap();
    for (frame, plan) in &plans {
        let counted = allocations_in(|| {
            run_cover(&mut cover, *frame, plan, out.frame_mut()).unwrap();
        });
        assert_eq!(counted, 0, "{:?} at {:?}", plan.policy(), frame.time());
    }
}

/// With the health-mask style's hold switched on (and the freeze's
/// setting, so the one buffer serves both): a live frame kept, a stand on
/// it, a request refused for its `not_before` (drawn live, the flag set), a
/// request drawn live for the flag, a live frame kept again, the freeze,
/// and both region kinds (`Blur`, `Mask`) inside, at an edge, in a corner,
/// overlapping, and one region the size of the frame.
#[test]
fn mask_hold_allocates_nothing() {
    let size = FrameSize::new(320, 180).unwrap();
    let camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let rect = |x, y, width, height| PixelRect {
        x,
        y,
        width,
        height,
    };
    let drawn = |r, draw| region_drawn(r, Some(TrackId(1)), None, draw).unwrap();
    let mask = RegionDraw::Mask(Slot::First);
    let regions = [
        drawn(rect(25, 25, 75, 90), RegionDraw::Blur),
        drawn(rect(275, 50, 75, 90), RegionDraw::Blur),
        drawn(rect(-12, -12, 50, 50), RegionDraw::Blur),
        drawn(rect(0, 0, 320, 180), RegionDraw::Blur),
        drawn(rect(125, 75, 50, 50), mask),
        drawn(rect(150, 88, 50, 50), mask),
    ];
    let at = |millis: u64| {
        camera.frame(
            fixed_generation(1),
            millis,
            CaptureTime::from_duration(Duration::from_millis(millis)),
        )
    };
    let ms = |millis| CaptureTime::from_duration(Duration::from_millis(millis));
    let covered = PolicyOutput::Covered;
    let freeze = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
    let plans = [
        (at(0), fake_plan(at(0).stamp(), covered, &regions)),
        (
            at(10),
            fake_plan_standing(at(10).stamp(), covered, &regions, ms(0)),
        ),
        (
            at(20),
            fake_plan_standing(at(20).stamp(), covered, &regions, ms(15)),
        ),
        (
            at(30),
            fake_plan_standing(at(30).stamp(), covered, &regions, ms(0)),
        ),
        (
            at(40),
            fake_plan(at(40).stamp(), PolicyOutput::Holding, &regions),
        ),
        (at(50), fake_plan(at(50).stamp(), freeze, &[])),
    ];
    let hold = RenderSettings {
        keep_covered: true,
        mask_hold: true,
        ..settings(CoverStyle::Mask)
    };
    let mut cover = FrameCover::new(size, hold, artwork()).unwrap();
    for (frame, plan) in &plans {
        let counted = allocations_in(|| {
            run_cover(&mut cover, *frame, plan, out.frame_mut()).unwrap();
        });
        assert_eq!(counted, 0, "{:?} at {:?}", plan.policy(), frame.time());
    }
    // The error path: an output of another size is refused (and sets the
    // sticky flag); then a live frame is kept again and a request stands.
    let mut small = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(160, 90).unwrap()).unwrap();
    let (frame, plan) = &plans[0];
    let counted = allocations_in(|| {
        assert!(run_cover(&mut cover, *frame, plan, small.frame_mut()).is_err());
        for (frame, plan) in &plans[..2] {
            run_cover(&mut cover, *frame, plan, out.frame_mut()).unwrap();
        }
    });
    assert_eq!(counted, 0, "the size refusal");
}

#[test]
fn mask_draw_allocates_nothing_after_the_scratch_is_built() {
    // Prepare and draw, one and two masks, turned, and a frame of another
    // size refused; all through `hooks::MaskBench`, on the synthetic mask
    // and on the dental mask, each at poses that put it in the frame.
    use garim_render::hooks::MaskBench;
    let size = FrameSize::new(320, 180).unwrap();
    let cases = [
        (
            MaskBench::new(size).unwrap(),
            [0.0, 0.0, -20.0],
            [9.0, 1.0, -25.0],
        ),
        (
            MaskBench::dental(size).unwrap(),
            [0.0, 0.0, -50.0],
            [12.0, 1.0, -60.0],
        ),
    ];
    draws_allocate_nothing(cases);
}

/// The same through `hooks::MaskBench::three_panel`, at the dental case's
/// poses.
#[test]
fn three_panel_mask_draw_allocates_nothing_after_the_scratch_is_built() {
    use garim_render::hooks::MaskBench;
    let size = FrameSize::new(320, 180).unwrap();
    draws_allocate_nothing([(
        MaskBench::three_panel(size).unwrap(),
        [0.0, 0.0, -50.0],
        [12.0, 1.0, -60.0],
    )]);
}

/// Per case (a bench for 320x180, a frontal and a turned translation):
/// one and two masks drawn and a frame of another size refused, counted.
fn draws_allocate_nothing<const N: usize>(
    cases: [(garim_render::hooks::MaskBench, [f32; 3], [f32; 3]); N],
) {
    let size = FrameSize::new(320, 180).unwrap();
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut small = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(160, 90).unwrap()).unwrap();
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let yawed = [[0.6, 0.0, 0.8], [0.0, 1.0, 0.0], [-0.8, 0.0, 0.6]];
    for (k, (mut bench, ahead, aside)) in cases.into_iter().enumerate() {
        let frontal = FacePose::new(identity, ahead, 1.0).unwrap();
        let turned = FacePose::new(yawed, aside, 1.0).unwrap();
        let counted = allocations_in(|| {
            assert!(bench.draw(&[frontal], &mut out.frame_mut()).unwrap() > 0);
            assert!(
                bench
                    .draw(&[turned, frontal], &mut out.frame_mut())
                    .unwrap()
                    > 0
            );
            assert!(bench.draw(&[frontal], &mut small.frame_mut()).is_err());
        });
        assert_eq!(counted, 0, "case {k}");
    }
}

/// `MaskShape::covers`, the mask's trust test, on the dental shape: a pass
/// (MediaPipe's canonical nose tip and mouth corners, projected), a point
/// outside, a non-finite point, a pose behind the camera and a frame too
/// wide. Fails if any of them allocates.
#[test]
fn mask_shape_covers_allocates_nothing() {
    covers_allocates_nothing(&MaskShape::dental().unwrap());
}

/// The same on the three-panel shape.
#[test]
fn three_panel_mask_shape_covers_allocates_nothing() {
    covers_allocates_nothing(&MaskShape::three_panel().unwrap());
}

fn covers_allocates_nothing(shape: &MaskShape) {
    let hd = FrameSize::new(1280, 720).unwrap();
    let wide = FrameSize::new((1 << 22) + 1, 720).unwrap();
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let pose = FacePose::new(identity, [0.0, 0.0, -50.0], 1.0).unwrap();
    let behind = FacePose::new(identity, [0.0, 0.0, 10.0], 1.0).unwrap();
    let at = |p: [f32; 3]| {
        let placed = [p[0], p[1], p[2] - 50.0];
        let q = garim_core::project(placed, hd).unwrap();
        [q.x(), q.y()]
    };
    let points = |nose_tip| MaskTestPoints {
        nose_tip,
        mouth_right: at([-2.456_206, -4.342_621, 4.283_884]),
        mouth_left: at([2.456_206, -4.342_621, 4.283_884]),
    };
    let nose = at([0.0, -1.126_865, 7.475_604]);
    assert!(
        shape.covers(&pose, hd, &points(nose)),
        "the control must pass"
    );
    let cases = [
        (&pose, hd, points(nose)),
        (&pose, hd, points([10.0, 10.0])),
        (&pose, hd, points([f32::NAN, 350.0])),
        (&behind, hd, points(nose)),
        (&pose, wide, points(nose)),
    ];
    for (k, (pose, size, points)) in cases.iter().enumerate() {
        let counted = allocations_in(|| {
            black_box(shape.covers(pose, *size, points));
        });
        assert_eq!(counted, 0, "case {k}");
    }
}

/// A plan of `frame` with `Mask` regions by slot and their poses.
fn masked_plan(
    frame: garim_core::Frame<'_>,
    faces: &[(PixelRect, Slot, FacePose)],
    extra: &[CoverRegion],
) -> CoverPlan {
    let mut regions: Vec<CoverRegion> = faces
        .iter()
        .map(|(rect, slot, _)| region_drawn(*rect, None, None, RegionDraw::Mask(*slot)).unwrap())
        .collect();
    regions.extend_from_slice(extra);
    let mut plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &regions);
    for (_, slot, pose) in faces {
        garim_core::test_support::set_mask_pose(&mut plan, *slot, *pose);
    }
    plan
}

/// The health mask through `FrameCover::cover` with the hold: one and two
/// masked faces on the dental shape, a new capture generation (which
/// zeroes the slots), `forget_mask_poses` with the slots dirty, and the
/// redraw after a mask that covers no pixel fully (`hooks::sliver_shape`).
/// `with_mask` allocates its buffers once, when the cover is built.
#[test]
fn frame_cover_with_two_masks_allocates_nothing_per_frame() {
    frame_cover_allocates_nothing_per_frame(MaskShape::dental);
}

/// The same with the three-panel shape.
#[test]
fn frame_cover_with_two_three_panel_masks_allocates_nothing_per_frame() {
    frame_cover_allocates_nothing_per_frame(MaskShape::three_panel);
}

fn frame_cover_allocates_nothing_per_frame(shape: fn() -> Option<MaskShape>) {
    use garim_core::Cover;
    use garim_render::hooks::{sliver_shape, too_much_work_shape};
    let size = FrameSize::new(320, 180).unwrap();
    let camera = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let time = CaptureTime::from_duration(Duration::ZERO);
    let (first, second) = (
        camera.frame(fixed_generation(1), 0, time),
        camera.frame(fixed_generation(2), 1, time),
    );
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let at = |x: f32, scale: f32, z: f32| FacePose::new(identity, [x, 0.0, z], scale).unwrap();
    let (left, right) = (
        PixelRect {
            x: 60,
            y: 30,
            width: 110,
            height: 120,
        },
        PixelRect {
            x: 150,
            y: 40,
            width: 100,
            height: 110,
        },
    );
    let one = [(left, Slot::First, at(-4.0, 1.0, -40.0))];
    let two = [one[0], (right, Slot::Second, at(4.0, 1.0, -44.0))];
    let blur = [region_drawn(
        PixelRect {
            x: 250,
            y: 10,
            width: 60,
            height: 60,
        },
        None,
        None,
        RegionDraw::Blur,
    )
    .unwrap()];
    let plans = [
        (first, masked_plan(first, &one, &[])),
        (first, masked_plan(first, &two, &blur)),
        (second, masked_plan(second, &two, &blur)),
    ];
    let hold = RenderSettings {
        mask_hold: true,
        ..settings(CoverStyle::Mask)
    };
    let mut cover = FrameCover::new(size, hold, artwork()).unwrap();
    let built = allocations_in(|| {
        cover = black_box(
            FrameCover::new(size, hold, artwork())
                .unwrap()
                .with_mask(shape())
                .unwrap(),
        );
    });
    assert!(
        built > 0,
        "with_mask allocates its buffers when the cover is built"
    );
    for (k, (frame, plan)) in plans.iter().enumerate() {
        let counted = allocations_in(|| {
            run_cover(&mut cover, *frame, plan, out.frame_mut()).unwrap();
            cover.forget_mask_poses();
            cover.forget_mask_poses();
        });
        assert_eq!(counted, 0, "plan {k}");
    }
    let mut slivers = FrameCover::new(size, hold, artwork())
        .unwrap()
        .with_mask(sliver_shape())
        .unwrap();
    let empty_and_wide = [
        (left, Slot::First, at(0.0, 1.0, -20.0)),
        (right, Slot::Second, at(1.0, 400.0, -20.0)),
    ];
    let redraw = masked_plan(first, &empty_and_wide, &blur);
    let counted = allocations_in(|| {
        run_cover(&mut slivers, first, &redraw, out.frame_mut()).unwrap();
        slivers.forget_mask_poses();
    });
    assert_eq!(counted, 0, "the redraw");
    // Refused masks, each drawn as its region's blur: outside the frame
    // and behind the camera on the dental shape, and the work cap on
    // `hooks::too_much_work_shape`.
    let outside = masked_plan(first, &[(left, Slot::First, at(500.0, 1.0, -40.0))], &[]);
    let behind = masked_plan(first, &[(left, Slot::First, at(0.0, 1.0, 10.0))], &[]);
    let mut too_much = FrameCover::new(size, hold, artwork())
        .unwrap()
        .with_mask(too_much_work_shape())
        .unwrap();
    let capped = masked_plan(first, &[(left, Slot::First, at(0.0, 1.0, -20.0))], &[]);
    let counted = allocations_in(|| {
        run_cover(&mut cover, first, &outside, out.frame_mut()).unwrap();
        run_cover(&mut cover, first, &behind, out.frame_mut()).unwrap();
        cover.forget_mask_poses();
        run_cover(&mut too_much, first, &capped, out.frame_mut()).unwrap();
        too_much.forget_mask_poses();
    });
    assert_eq!(counted, 0, "the refused masks");
}
