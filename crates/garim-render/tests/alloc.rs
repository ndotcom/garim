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

use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
use garim_core::{
    CaptureTime, CoverPlan, CoverPolicy, CoverRegion, CoverStyle, FaceLandmarks, FaceLostSetting,
    FrameBuffer, FrameSize, LandmarkPoint, PixelFormat, PixelRect, PolicyOutput, TrackId,
    WholeFrameFill,
};
use garim_render::{
    Artwork, Bgr, CoverArtwork, CoverPicture, EmojiChoice, FittedPicture, FrameCover, MosaicSize,
    RenderSettings,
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
    for style in [
        CoverStyle::WholeFace,
        CoverStyle::Mosaic,
        CoverStyle::Mask,
        CoverStyle::Emoji,
    ] {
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
        ..settings(CoverStyle::WholeFace)
    };
    let mut cover = FrameCover::new(size, keeping, artwork()).unwrap();
    for (frame, plan) in &plans {
        let counted = allocations_in(|| {
            run_cover(&mut cover, *frame, plan, out.frame_mut()).unwrap();
        });
        assert_eq!(counted, 0, "{:?} at {:?}", plan.policy(), frame.time());
    }
}
