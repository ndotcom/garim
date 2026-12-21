// SPDX-License-Identifier: GPL-3.0-or-later
//! After warm-up the loop allocates nothing per frame on either thread, on
//! the covered path and on the error paths. A counting allocator local to
//! this test binary (the test-only exception in `rust.md`) counts each
//! thread's allocations; the scripted detector and cover read their own
//! thread's count at every call, so the difference between two calls is
//! what the loop allocated on that thread for the frames in between.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "pipeline/support.rs"]
#[expect(dead_code, reason = "this binary uses only part of the harness")]
mod support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use garim_app::pipeline::{BackgroundState, Preview};
use garim_core::{CaptureErrorKind, CoverStyle, RegionDraw, Slot, StageError};
use garim_render::{BackgroundEffect, FrameCover, RenderSettings};
use support::*;

thread_local! {
    // `const` initialisation with no destructor: touching it never
    // allocates and works during thread teardown.
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

/// Counts every allocation and reallocation, per thread.
struct Counting;

fn count() {
    let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
}

/// This thread's allocations so far.
fn thread_allocations() -> u64 {
    ALLOCATIONS.with(Cell::get)
}

// SAFETY: every method forwards to `System` with the caller's arguments
// unchanged, so `System`'s contract is this allocator's; the counting
// touches only a const thread-local, which neither allocates nor frees.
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

/// Frames 1 to `WARM` warm up; the count is compared from frame `WARM` to
/// frame `LAST`.
const WARM: u32 = 5;
const LAST: u32 = 16;

fn assert_no_allocation_between_readings(harness: &Harness) {
    assert_no_allocation_up_to(harness, LAST);
}

/// As [`assert_no_allocation_between_readings`], the count compared from
/// frame `WARM` to frame `last`.
fn assert_no_allocation_up_to(harness: &Harness, last: u32) {
    let inference = harness.detector.reading(last) - harness.detector.reading(WARM);
    let output = harness.cover.reading(last) - harness.cover.reading(WARM);
    assert_eq!(
        (inference, output),
        (0, 0),
        "allocations (inference, output)"
    );
}

#[test]
fn the_loop_allocates_nothing_per_frame() {
    let mut harness = Setup {
        detect: script(|n| one(rect(30 + 4 * n as i32, 30, 12))),
        counter: Some(thread_allocations),
        ..Setup::default()
    }
    .start();
    harness.next();
    for n in 1..=LAST {
        harness.send(n, 100 * u64::from(n));
    }
    assert_no_allocation_between_readings(&harness);
}

/// The transport's driver is never present, so every pass also runs a
/// failing start and composes a frame that is not handed on. The macOS
/// device lookup's own allocation is `garim-vcam`'s and the fake does not
/// make it.
#[test]
fn the_loop_allocates_nothing_per_frame_while_not_feeding() {
    let (camera, _driver) = driven(false);
    let mut harness = Setup {
        detect: script(|n| one(rect(30 + 4 * n as i32, 30, 12))),
        counter: Some(thread_allocations),
        camera,
        ..Setup::default()
    }
    .start();
    harness.wait_status(|status| status.composed_frames == 1);
    for n in 1..=LAST {
        harness.deliver(n, 100 * u64::from(n));
        harness.wait_status(|status| status.composed_frames == u64::from(n) + 1);
    }
    assert_eq!(harness.status_now().sent, 0);
    assert_no_allocation_between_readings(&harness);
}

#[test]
fn the_loop_allocates_nothing_per_frame_on_the_error_paths() {
    // Every third frame fails to detect, and a capture timeout follows
    // every even frame.
    let mut harness = Setup {
        detect: script(|n| {
            if n.is_multiple_of(3) {
                Step::Fail(DETECT_RETRY)
            } else {
                one(face_a())
            }
        }),
        counter: Some(thread_allocations),
        ..Setup::default()
    }
    .start();
    harness.next();
    let timeout = StageError::capture(CaptureErrorKind::Timeout);
    for n in 1..=LAST {
        harness.send(n, 100 * u64::from(n));
        if n.is_multiple_of(2) {
            harness.fail(timeout);
            harness.next();
        }
    }
    assert_no_allocation_between_readings(&harness);
}

/// The detector holds frames 3 and `HELD` until the output thread has sent
/// the frame before each again several times; the first hold warms the
/// path up, the second falls inside the counted window. The limits make the
/// output send again every 45 ms. The loop is given the quiet wait, so no
/// capture timeout comes while it idles between frames: a timeout's pair
/// could replace, in the hand-off to the output thread, the frame the test
/// waits for. The resends counted come from the output limit, which the
/// quiet wait does not touch.
#[test]
fn the_loop_allocates_nothing_while_holding() {
    const HELD: u32 = WARM + 3;
    let mut harness = Setup {
        detect: script(|n| {
            if n == 3 || n == HELD {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        counter: Some(thread_allocations),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    for n in 1..=LAST {
        harness.deliver(n, 100 * u64::from(n));
        if n == 3 || n == HELD {
            let holds = if n == 3 { 1 } else { 2 };
            harness.detector.wait_held(holds);
            let resent = harness.status_now().timing.resent;
            harness.wait_status(|status| status.timing.resent >= resent + 5);
            harness.detector.release();
        }
        harness.next_matching(|sent| frame_number(&sent.bytes) == Some(n));
    }
    assert!(harness.status_now().timing.resent >= 10);
    assert_eq!(
        harness.status_now().capture_timeouts,
        0,
        "the quiet wait lets no capture timeout come"
    );
    assert_no_allocation_between_readings(&harness);
}

/// Under the mask hold the landmarker is built on frame 1 and the face's
/// track is confirmed on frame 4, so every counted frame runs landmarks.
#[test]
fn the_loop_allocates_nothing_per_frame_under_the_mask_hold() {
    let mut harness = Setup {
        detect: script(|n| one(rect(30 + 4 * n as i32, 30, 12))),
        counter: Some(thread_allocations),
        settings: mask_hold_settings(),
        ..Setup::default()
    }
    .start();
    harness.next();
    for n in 1..=LAST {
        harness.send(n, 100 * u64::from(n));
    }
    assert!(!harness.landmarker.crops_of(WARM).is_empty());
    assert!(!harness.landmarker.crops_of(LAST).is_empty());
    assert_no_allocation_between_readings(&harness);
}

/// The ready face is passed by the product's gate, with its pose, from its
/// first run (frame 4) to frame 9 and drawn masked; from frame 10 it is
/// answered not ready and the picture stands on frame 9's. Both lie inside
/// the counted window. Real poses: a `Mask` region without one, after the
/// hold's first mask, is left as the frame and its frame is never kept
/// (ADR-0004's amendment of 2026-12-21), so nothing would stand.
#[test]
fn the_loop_allocates_nothing_per_frame_while_a_face_is_masked_and_while_the_picture_stands() {
    const STANDS_FROM: u32 = 10;
    let mut harness = Setup {
        verdicts: script(|n| {
            if n < STANDS_FROM {
                [GateStep::Real; 2]
            } else {
                [GateStep::NotReady; 2]
            }
        }),
        counter: Some(thread_allocations),
        ..real_gate_setup(&[&READY_FACE], |_| 0)
    }
    .start();
    harness.next();
    let track = READY_FACE.generate().1;
    for n in 1..=LAST {
        let sent = harness.send(n, 100 * u64::from(n));
        let shown = n.min(STANDS_FROM - 1);
        assert_eq!(frame_number(&sent.bytes), Some(shown), "frame {n}");
        if (WARM..STANDS_FROM).contains(&n) {
            assert!(masked(&sent, n, &track), "frame {n}: not masked");
        }
    }
    let masked = [RegionDraw::Mask(Slot::First)];
    assert_eq!(harness.cover.draws(WARM), masked);
    assert!(harness.cover.stand_requested(LAST));
    assert_no_allocation_between_readings(&harness);
}

/// The ready face's first landmark run is on frame 4, so on every counted
/// frame the product's gate runs whole: `mask_ready` with its pose, and
/// the nose-and-mouth test (a second pose and `MaskShape::covers` on the
/// shipped mask, whose buffers are on the stack); the face is planned with
/// its pose and the cover draws the mask on every counted frame (its blur
/// flag false), with the dental shape the harness's cover is built with.
#[test]
fn the_loop_allocates_nothing_per_frame_through_the_real_gate() {
    let track = READY_FACE.generate().1;
    let mut harness = Setup {
        counter: Some(thread_allocations),
        ..real_gate_setup(&[&READY_FACE], |_| 0)
    }
    .start();
    harness.next();
    for n in 1..=LAST {
        let sent = harness.send(n, 100 * u64::from(n));
        if n >= WARM {
            assert!(masked(&sent, n, &track), "frame {n}");
            let status = harness.wait_status(|status| status.sent > u64::from(n));
            assert_eq!(status.sent, u64::from(n) + 1, "frame {n}");
            assert!(!status.published_mask_blurred, "frame {n}: blurred");
        }
    }
    for n in WARM..=LAST {
        let verdict = READY_FACE.product_verdict;
        assert_eq!(harness.gate.verdict(n), verdict, "frame {n}");
        let masked = [RegionDraw::Mask(Slot::First)];
        assert_eq!(harness.cover.draws(n), masked, "frame {n}");
    }
    assert_no_allocation_between_readings(&harness);
}

/// The ready face masked, then a cover error on frame 10, inside the
/// counted window: that frame goes out neutral and the cover is told to
/// forget its mask poses; the frames after it are masked again. Neither
/// the forgetting nor the masks drawn after it allocate.
#[test]
fn the_loop_allocates_nothing_when_the_cover_forgets_after_a_mask() {
    const FAILING: u32 = 10;
    let track = READY_FACE.generate().1;
    let mut harness = Setup {
        counter: Some(thread_allocations),
        cover: script(|n| {
            if n == FAILING {
                CoverStep::CopyThenFail(RENDER_RESTART)
            } else {
                CoverStep::Draw
            }
        }),
        ..real_gate_setup(&[&READY_FACE], |_| 0)
    }
    .start();
    harness.next();
    let mut before = None;
    for n in 1..=LAST {
        if n == FAILING {
            before = Some(harness.cover.forgets());
        }
        let sent = harness.send(n, 100 * u64::from(n));
        if n == FAILING {
            assert!(is_neutral(&sent), "frame {n}");
        } else if n >= WARM {
            assert!(masked(&sent, n, &track), "frame {n}");
        }
    }
    harness.wait_status(|status| status.sent > u64::from(LAST));
    assert!(harness.cover.forgets() > before.unwrap(), "no forget");
    assert_no_allocation_between_readings(&harness);
}

/// The allocations of one build by `make` for `render`, on this thread.
fn allocations_of_a_build(
    make: &mut impl FnMut(RenderSettings) -> Result<FrameCover, StageError>,
    render: RenderSettings,
) -> u64 {
    let before = thread_allocations();
    let cover = make(render).unwrap();
    let after = thread_allocations();
    drop(cover);
    after - before
}

/// The product's factory gives a cover the mask's buffers (both slots and
/// the strip) only with the hold on under the health-mask style. Counted in
/// allocation calls: the slots are sized by the shape, not the frame, so a
/// byte bound would not say it. Each of the three builds holds exactly one
/// kept frame (the hold or `keep_covered` keeps one, whatever the style),
/// so the mask's buffers are the only difference.
#[test]
fn the_cover_factory_allocates_no_mask_drawing_with_the_hold_off() {
    let artwork = garim_app::artwork::load().unwrap();
    let mut make = garim_app::artwork::cover_factory(Ok(artwork), size());
    let mask_kept = RenderSettings {
        style: CoverStyle::Mask,
        keep_covered: true,
        ..render(COLOUR)
    };
    let mask_hold = RenderSettings {
        style: CoverStyle::Mask,
        mask_hold: true,
        ..render(COLOUR)
    };
    let other_hold = RenderSettings {
        style: CoverStyle::Mosaic,
        mask_hold: true,
        ..render(COLOUR)
    };
    let hold_off = allocations_of_a_build(&mut make, mask_kept);
    let hold_on = allocations_of_a_build(&mut make, mask_hold);
    let other_style = allocations_of_a_build(&mut make, other_hold);
    assert!(
        hold_on >= other_style + 3,
        "the mask's buffers: {hold_on} against {other_style}"
    );
    assert_eq!(hold_off, other_style, "a shape with the hold off");
}

/// Both failure branches that do not close fall inside the counted window
/// (frames `WARM` to 18): frame 6's run fails with `Retry` (counted,
/// neutral); frames 7 to 16 give landmarks; frame 17, more than 30 s after
/// frame 6, fails with `Retry` again (forgiven, neutral). Frame 18 still
/// runs, so the stage was not closed by mistake. The landmarker is built
/// on frame 1, before the counted frames; the closing branch, which logs
/// once, is not run.
#[test]
fn the_loop_allocates_nothing_per_frame_on_the_landmark_error_paths() {
    const LAST_HERE: u32 = 18;
    let failing = |n: u32| n == 6 || n == 17;
    let mut harness = Setup {
        landmarks: script(move |n| {
            if failing(n) {
                LandmarkStep::Fail(POSE_RETRY)
            } else {
                LandmarkStep::Present
            }
        }),
        counter: Some(thread_allocations),
        settings: mask_hold_settings(),
        ..Setup::default()
    }
    .start();
    harness.next();
    for n in 1..=LAST_HERE {
        let millis = if n < 17 {
            100 * u64::from(n)
        } else {
            30_700 + 100 * u64::from(n - 17)
        };
        let sent = harness.send(n, millis);
        assert_eq!(is_neutral(&sent), failing(n), "frame {n}");
    }
    assert_eq!(harness.landmarker.builds(), 1);
    assert!(!harness.landmarker.crops_of(LAST_HERE).is_empty());
    assert_no_allocation_up_to(&harness, LAST_HERE);
}

/// The landmarker's build fails for good on frame 1; every counted frame
/// plans face A blurred, with no landmark answers.
#[test]
fn the_loop_allocates_nothing_per_frame_while_the_landmarker_is_unavailable() {
    let mut harness = Setup {
        detect: script(|n| one(rect(30 + 4 * n as i32, 30, 12))),
        landmarker_builds: script(|_| Some(POSE_FATAL)),
        counter: Some(thread_allocations),
        settings: mask_hold_settings(),
        ..Setup::default()
    }
    .start();
    harness.next();
    for n in 1..=LAST {
        let sent = harness.send(n, 100 * u64::from(n));
        assert_eq!(is_neutral(&sent), n == 1, "frame {n}");
    }
    assert_eq!(harness.landmarker.builds(), 1);
    assert_eq!(harness.landmarker.calls(), 0);
    assert_no_allocation_between_readings(&harness);
}

#[test]
fn the_loop_allocates_nothing_per_frame_with_the_preview_wanted() {
    let mut harness = Setup {
        detect: script(|n| one(rect(30 + 4 * n as i32, 30, 12))),
        counter: Some(thread_allocations),
        preview: Preview::On,
        ..Setup::default()
    }
    .start();
    harness.next();
    for n in 1..=LAST {
        harness.send(n, 100 * u64::from(n));
        // Taking returns a picture to the loop, so its buffers rotate.
        assert!(harness.take_preview().is_some(), "frame {n} not copied");
    }
    assert_no_allocation_between_readings(&harness);
}

/// [`Setup::default`] with the background effect `background`.
fn with_background(background: BackgroundEffect) -> Setup {
    let mut setup = Setup {
        counter: Some(thread_allocations),
        ..Setup::default()
    };
    setup.settings.render.background = background;
    setup
}

/// With the effect on and the segmenter answering, nothing is allocated
/// per frame on the inference, output or matte thread. Each frame waits
/// until the matte thread entered its run (the first input is only built),
/// so every counted frame was run.
#[test]
fn the_loop_allocates_nothing_per_frame_with_the_background_on() {
    let mut harness = with_background(BackgroundEffect::Blur).start();
    harness.next();
    for n in 1..=LAST {
        harness.deliver(n, 100 * u64::from(n));
        if n >= 2 {
            harness.segmenter.wait_frame(n);
        }
        harness.next();
        if n == 1 {
            // The build takes the waiting input unrun: frame 2 after it.
            harness.segmenter.wait_built(1);
        }
    }
    assert_no_allocation_between_readings(&harness);
    let matte = harness.segmenter.reading(LAST) - harness.segmenter.reading(WARM);
    assert_eq!(matte, 0, "allocations on the matte thread");
}

/// The segmenter fails `Retry` on frames 8 and 12, inside the counted
/// window, and answers every other frame: the stage stays open and reads
/// "running" on every counted frame (no status change, so no log line),
/// and nothing is allocated per frame on the inference, output or matte
/// thread.
///
/// A failure unread holds the next input back, and the input waiting when
/// it was written is discarded, so after a failing frame the test does not
/// wait for the next frames' runs: it waits again only once the
/// segmenter's call count shows a run after the failure (the failure was
/// read). The window ends at the first frame from `LAST` on whose run it
/// waited after the second failure was read.
#[test]
fn the_loop_allocates_nothing_per_frame_while_the_segmenter_fails_and_recovers() {
    let failing = |n: u32| n == 8 || n == 12;
    let mut harness = Setup {
        segment: script(move |n| {
            if failing(n) {
                SegmentStep::Fail(SEGMENT_RETRY)
            } else {
                SegmentStep::Probabilities(1.0)
            }
        }),
        ..with_background(BackgroundEffect::Blur)
    }
    .start();
    harness.next();
    // The calls when a failing run was entered, until a later run is.
    let mut unread: Option<u64> = None;
    let mut last = None;
    for n in 1..48 {
        harness.deliver(n, 100 * u64::from(n));
        let waits = n >= 2 && unread.is_none();
        assert!(
            !failing(n) || waits,
            "frame {n}: the failure before is unread"
        );
        if waits {
            harness.segmenter.wait_frame(n);
        }
        harness.next();
        if n == 1 {
            // The build takes the waiting input unrun: frame 2 after it.
            harness.segmenter.wait_built(1);
        }
        let calls = harness.segmenter.calls();
        if failing(n) {
            unread = Some(calls);
        } else if unread.is_some_and(|at| calls > at) {
            unread = None;
        }
        if n >= WARM {
            let status = harness.status_now();
            assert_eq!(status.background, BackgroundState::Running, "{n}");
            assert!(!status.background_waiting, "{n}");
        }
        // From `LAST` on, past frame 12: a wait means its failure was read.
        if n >= LAST && waits {
            last = Some(n);
            break;
        }
    }
    let last = last.expect("the second failure was never read");
    assert_eq!(harness.segmenter.builds(), 1);
    assert_no_allocation_up_to(&harness, last);
    let matte = harness.segmenter.reading(last) - harness.segmenter.reading(WARM);
    assert_eq!(matte, 0, "allocations on the matte thread");
}

/// The picture background with a segmenter that stops answering at frame
/// 2: frames 100 ms apart, so the counted window crosses the bound from
/// starting into not answering. The matte thread is blocked; the inference
/// and output threads allocate nothing.
#[test]
fn the_loop_allocates_nothing_per_frame_with_the_background_on_and_no_matte() {
    let mut harness = Setup {
        segment: script(|n| {
            if n >= 2 {
                SegmentStep::Hold
            } else {
                SegmentStep::Probabilities(1.0)
            }
        }),
        ..with_background(BackgroundEffect::Picture)
    }
    .start();
    harness.next();
    for n in 1..=LAST {
        harness.send(n, 100 * u64::from(n));
        if n == 1 {
            // The build takes the waiting input unrun: frame 2 after it.
            harness.segmenter.wait_built(1);
        }
        if n == 2 {
            harness.segmenter.wait_held(1);
        }
    }
    assert_eq!(
        harness.status_now().background,
        BackgroundState::NotAnswering
    );
    assert_no_allocation_between_readings(&harness);
}

/// A segmenter that cannot be built: the stage is closed, and the
/// inference and output threads allocate nothing per frame.
#[test]
fn the_loop_allocates_nothing_per_frame_while_the_segmenter_is_unavailable() {
    let mut harness = Setup {
        segmenter_builds: script(|_| SegmentBuild::Fail(SEGMENT_FATAL)),
        ..with_background(BackgroundEffect::Blur)
    }
    .start();
    harness.next();
    for n in 1..=LAST {
        harness.send(n, 100 * u64::from(n));
    }
    // The matte thread's report of the failed build is read only at a
    // frame, and nothing orders it before frame `LAST`: more frames, past
    // the counted ones, until it was read.
    let mut n = LAST;
    while harness.status_now().background != BackgroundState::CannotRun {
        n += 1;
        assert!(n <= LAST + 200, "the background never read cannot run");
        harness.send(n, 100 * u64::from(n));
    }
    assert_no_allocation_between_readings(&harness);
}

/// The switch itself allocates nothing: on the matte thread the slot's
/// first take, the drop of the landscape segmenter and the smoothing's
/// reset; on the inference and
/// output threads the ask (at the switch-on, frame `ON`) and the move to
/// multiclass. The effect is switched on after the warm-up; the
/// preparation is held until the landscape model has run. The inference
/// thread's window runs from frame `WARM` (the effect still off) to two
/// frames after the first one composed with a multiclass matte; the output
/// thread's from the frame after the switch-on (the effect's first frame
/// allocates on that thread, which is not the switch's and not measured
/// here); the matte thread's from its first run after the build. (Here
/// and not in the library's tests: those have no counting allocator, and
/// the library denies `unsafe`.) This does not pin `PreparedSlot::new`'s
/// lock-once: the worker's put, on its own thread, always locks the slot
/// before the matte thread's first take, so the take finds the mutex made
/// either way.
#[test]
fn the_slot_allocates_nothing_at_its_first_take() {
    const ON: u32 = WARM + 3;
    let mut harness = with_background(BackgroundEffect::None)
        .preparation(script(|_| PrepareStep::Hold))
        .start();
    harness.next();
    let run = |harness: &mut Harness, n: u32| {
        harness.deliver(n, 100 * u64::from(n));
        if n > ON {
            harness.segmenter.wait_frame(n);
        }
        harness.next();
        harness.wait_status(|status| status.sent == u64::from(n) + 1)
    };
    let mut n = 1;
    loop {
        if n == ON {
            let on = with_background(BackgroundEffect::Blur).settings;
            harness.pipeline().set_settings(on);
        }
        let status = run(&mut harness, n);
        if n == ON {
            harness.preparation.wait_held(1);
            // The build takes the waiting input unrun: frame ON + 1 after it.
            harness.segmenter.wait_built(1);
        } else if n == ON + 3 {
            harness.preparation.release();
        }
        if status.timing.matte_frames[1] > 0 {
            break;
        }
        n += 1;
        assert!(n < 40, "never switched");
    }
    let last = n + 2;
    for n in n + 1..=last {
        run(&mut harness, n);
    }
    let between = |probe: &Probe, from: u32| probe.reading(last) - probe.reading(from);
    assert_eq!(
        (
            between(&harness.detector, WARM),
            between(&harness.cover, ON + 1),
            between(&harness.segmenter, ON + 1)
        ),
        (0, 0, 0),
        "allocations (inference, output, matte) through the ask and the switch"
    );
}

/// After a switch to the multiclass model (a scripted preparation, ready at
/// once), nothing is allocated per frame on the inference, output or matte
/// thread. The window starts at the frame after the first one composed
/// with a multiclass matte, so the switch frame (its take, the smoothing's
/// reset) is outside it; each frame waits for its own run.
#[test]
fn a_switch_allocates_nothing_in_the_steady_state_after_it() {
    let mut harness = with_background(BackgroundEffect::Blur)
        .preparation(script(|_| PrepareStep::Ready))
        .start();
    harness.next();
    let run = |harness: &mut Harness, n: u32| {
        harness.deliver(n, 100 * u64::from(n));
        if n >= 2 {
            harness.segmenter.wait_frame(n);
        }
        harness.next();
        if n == 1 {
            // The build takes the waiting input unrun: frame 2 after it.
            harness.segmenter.wait_built(1);
        }
        harness.wait_status(|status| status.sent == u64::from(n) + 1)
    };
    let mut n = 1;
    while run(&mut harness, n).timing.matte_frames[1] == 0 {
        n += 1;
        assert!(n < 30, "never switched");
    }
    let (from, last) = (n + 1, n + 12);
    for n in from..=last {
        run(&mut harness, n);
    }
    let between = |probe: &Probe| probe.reading(last) - probe.reading(from);
    assert_eq!(
        (
            between(&harness.detector),
            between(&harness.cover),
            between(&harness.segmenter)
        ),
        (0, 0, 0),
        "allocations (inference, output, matte) from frame {from}"
    );
}
