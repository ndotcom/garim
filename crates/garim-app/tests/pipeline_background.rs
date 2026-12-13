// SPDX-License-Identifier: GPL-3.0-or-later
//! The background effect on fakes (ADR-0028): a fault of the background
//! model is never the neutral frame and never the raw one; the frame is
//! drawn as having no matte (the whole frame blurred under 흐림, the
//! picture alone under 이미지), with the covers where the cover policy puts
//! them. A detector or compositor error is still the neutral frame.
//!
//! Under the effect the composite overwrites the frame-number pixel, so
//! these tests step one frame at a time and read each composed frame in
//! order; they never read frame numbers from the output.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "pipeline/support.rs"]
#[expect(dead_code, reason = "this binary uses only part of the harness")]
mod support;

use std::sync::mpsc;
use std::time::Duration;

use garim_app::pipeline::{BackgroundState, Status};
use garim_core::{CoverStyle, FaceLostSetting, PolicyOutput};
use garim_render::{BackgroundEffect, Bgr};
use garim_vcam::fake::Sent;
use support::*;

/// The picture background's one colour, told apart from the cover's.
const PICTURE: Bgr = Bgr {
    blue: 0x30,
    green: 0x90,
    red: 0x50,
};

/// The harness under `background`, with the whole-frame picture and 이모지
/// (the hold off, as the product sends it): the harness's opaque grey emoji
/// covers face A's whole region whatever is under it, so a covered face is
/// told apart from the blur and the picture, which a mosaic over the
/// no-matte blur or the one-colour picture would equal.
fn setup(background: BackgroundEffect) -> Setup {
    let mut setup = Setup {
        whole_frame: Some(PICTURE_PIXEL),
        ..Setup::default()
    };
    setup.settings.render.background = background;
    setup.settings.render.style = CoverStyle::Emoji;
    setup
}

/// Delivers frame `n`, captured at `n` × 100 ms, and returns the frame
/// composed for it.
fn step(harness: &mut Harness, n: u32) -> Sent {
    harness.deliver(n, u64::from(n) * 100);
    harness.next_composed()
}

/// Under [`SHORT_WAIT`]: delivers frame `n`, captured at `n` × 100 ms, and
/// returns the frame composed for it, skipping the neutral frames of the
/// loop's own capture timeouts and frames sent again. The capture's pool
/// has three slots and drops a picture delivered while all three are held
/// (by the inference thread, the hand-off and the output), so these tests
/// deliver a frame only once the one before it was sent.
fn send_paced(harness: &mut Harness, n: u32) -> Sent {
    harness.deliver(n, u64::from(n) * 100);
    for _ in 0..40 {
        let (sent, resent) = harness.next_resent();
        if !resent && !is_neutral(&sent) {
            return sent;
        }
    }
    panic!("frame {n} was never sent");
}

/// Under [`SHORT_WAIT`]: [`send_paced`], then [`settled_status`] for it.
fn status_after(harness: &mut Harness, n: u32) -> Status {
    send_paced(harness, n);
    settled_status(harness, n)
}

/// Under [`SHORT_WAIT`]: the status as frame `n`'s hand-over wrote it, read
/// after the next capture timeout's hand-over, which comes after frame `n`'s
/// detection and leaves `background` as frame `n` set it. (A capture error
/// the test publishes cannot mark the read: it starts a new capture
/// generation.)
fn settled_status(harness: &Harness, n: u32) -> Status {
    harness.detector.wait_frame(n);
    let timeouts = harness.status_now().capture_timeouts;
    harness.wait_status(|status| status.capture_timeouts > timeouts)
}

/// The status written with the last frame the output took so far (frames
/// it sent again change neither matte fact).
fn status_of_last_sent(harness: &Harness) -> Status {
    let sent = harness.observer.sent();
    harness.wait_status(|status| status.sent >= sent)
}

/// Steps frames from `first` on, each drawn as having no matte, until the
/// status reads `state` (at most 200 frames: the matte thread's report is
/// read at a frame, and nothing orders it before any one frame); returns the
/// next frame number.
fn no_matte_until(
    harness: &mut Harness,
    first: u32,
    background: BackgroundEffect,
    state: BackgroundState,
) -> u32 {
    for n in first..first + 200 {
        let sent = step(harness, n);
        assert!(no_matte_output(&sent, n, background), "{background:?} {n}");
        if harness.status_now().background == state {
            return n + 1;
        }
    }
    panic!("the background never read {state:?}");
}

/// An all-zero matte is a matte: the picture everywhere outside the cover,
/// the cover over face A, no bare pixel, and the status says a matte was
/// there. Each frame's detection waits until the matte thread has entered
/// that frame's run, which comes only after the previous run's matte was
/// stored, so a matte of age at most one exists when it is composed.
#[test]
fn background_follows_cover_policy_when_model_returns_nothing() {
    let mut harness = Setup {
        segment: script(|_| SegmentStep::Probabilities(0.0)),
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        ..setup(BackgroundEffect::Picture)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    for n in 1..=6 {
        harness.deliver(n, u64::from(n) * 100);
        // The first input after the switch-on is only built.
        if n >= 2 {
            harness.segmenter.wait_frame(n);
        }
        harness.detector.release();
        let sent = harness.next_composed();
        assert!(!is_neutral(&sent), "{n}");
        assert_eq!(bare_pixels(&sent, n, face_a()), 0, "{n}");
        if n == 1 {
            // No matte yet: frame 1's input was only built. (Frame 2 may
            // or may not find its own run's matte stored when composed.)
            assert!(picture_alone(&sent, PICTURE_PIXEL), "{n}");
        } else if n >= 3 {
            assert!(face_covered(&sent), "{n}");
            assert!(filled(&sent, rect(0, 0, 24), PICTURE), "{n}");
            let status = harness.wait_status(|status| status.sent == u64::from(n) + 1);
            assert!(status.matte_available, "{n}");
        }
    }
    assert_eq!(harness.segmenter.builds(), 1);
}

/// Where `sent`'s row `y` crosses half weight, the person on the left:
/// each pixel's weight read back from its blue byte as `(out - picture) /
/// (camera - picture)` against `edge_picture(_, edge)` and the picture's
/// blue 0x30, then the crossing of 0.5 by linear interpolation between the
/// two pixels on either side of the first fall through it.
fn half_crossing(sent: &Sent, y: u32, edge: u32) -> f64 {
    let weight = |x: u32| {
        let index = 4 * (y * WIDTH + x) as usize;
        let camera = if x < edge { 230.0 } else { 140.0 };
        let picture = f64::from(PICTURE.blue);
        (f64::from(sent.bytes[index]) - picture) / (camera - picture)
    };
    let x = (1..WIDTH - 1)
        .find(|&x| weight(x) >= 0.5 && weight(x + 1) < 0.5)
        .expect("a crossing on the row");
    let (a, b) = (weight(x), weight(x + 1));
    f64::from(x) + (a - 0.5) / (a - b)
}

/// The output composites a matte one frame old with the new frame's
/// picture: the segmenter writes a step at the picture's grey edge (so the
/// matte has a slope there), frame 4's run is held so frame 4 is drawn
/// with frame 3's matte, and frame 4's edge stands 2 px right of frame
/// 3's. The composite's 0.5 crossing on a row clear of the cover moves
/// with the picture's edge, by 2 px within 0.5 px.
#[test]
fn a_one_frame_old_matte_is_composited_with_its_planes_and_the_new_frame() {
    // Frame column 40 is model column 80 (128 frame columns to 256).
    const EDGE: u32 = 40;
    const ROW: u32 = 10;
    let mut harness = Setup {
        segment: script(|n| {
            if n == 4 {
                SegmentStep::Hold
            } else {
                SegmentStep::Stepped(2 * EDGE as usize)
            }
        }),
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        ..setup(BackgroundEffect::Picture)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    let mut crossings = Vec::new();
    for (n, edge) in [(1, EDGE), (2, EDGE), (3, EDGE), (4, EDGE + 2)] {
        let millis = u64::from(n) * 100;
        harness.set_clock(millis);
        let picture = edge_picture(n, edge);
        harness
            .capture
            .as_mut()
            .unwrap()
            .deliver(&picture.picture(), at(millis));
        // The first input after the switch-on is only built; a run entered
        // means the run before it stored its matte.
        if n >= 2 {
            harness.segmenter.wait_frame(n);
        }
        harness.detector.release();
        let sent = harness.next_composed();
        if n >= 3 {
            crossings.push(half_crossing(&sent, ROW, edge));
        }
    }
    harness.segmenter.release();
    let moved = crossings[1] - crossings[0];
    eprintln!("crossings {crossings:?}, moved {moved:.3}");
    assert!((moved - 2.0).abs() <= 0.5, "{crossings:?}");
}

/// A segmenter that answers and then errors (`Retry`, each counted), and
/// one that does not answer: never a neutral frame, under both effects.
/// The errors keep the segmenter and the stage running until the third
/// closes it; from then on every frame is drawn as having no matte. A held
/// run reads not answering once the bound has passed, every frame after
/// start-up drawn as having no matte.
#[test]
fn background_draws_no_matte_output_when_model_errors_or_times_out() {
    for background in [BackgroundEffect::Blur, BackgroundEffect::Picture] {
        let mut harness = Setup {
            segment: script(|n| {
                if n >= 5 {
                    SegmentStep::Fail(SEGMENT_RETRY)
                } else {
                    SegmentStep::Probabilities(1.0)
                }
            }),
            ..setup(background)
        }
        .start();
        assert!(is_neutral(&harness.next()));
        let next = closed_after_three_retries(&mut harness, background);
        for n in next..next + 3 {
            let sent = step(&mut harness, n);
            assert!(no_matte_output(&sent, n, background), "{background:?} {n}");
        }
        assert!(!harness.status_now().matte_available);

        let mut harness = Setup {
            segment: script(|_| SegmentStep::Hold),
            ..setup(background)
        }
        .start();
        assert!(is_neutral(&harness.next()));
        for n in 1..=15 {
            let sent = step(&mut harness, n);
            assert!(no_matte_output(&sent, n, background), "{background:?} {n}");
            if n == 2 {
                harness.segmenter.wait_held(1);
            }
        }
        // Frame 2's run was taken at 200 ms; frame 15 is 1.3 s later.
        let status = harness.status_now();
        assert_eq!(status.background, BackgroundState::NotAnswering);
        assert!(status.background_waiting);
        harness.finish();
    }
}

/// Under a segmenter built at frame 1 that answers frames 2 to 4 and fails
/// `Retry` from frame 5 on: steps frames, none neutral, until the status
/// reads "cannot run"; returns the next frame number. It reads "running"
/// once the answers were read, stays so after the first failure was read
/// (the segmenter is kept), and reads "cannot run" only at the third.
///
/// A failure unread holds the next input back, so the segmenter's call
/// count tells which failures were read: runs 2 to 4 are calls 1 to 3, the
/// failing runs calls 4, 5 and 6, and a fifth call means the first failure
/// was read.
fn closed_after_three_retries(harness: &mut Harness, background: BackgroundEffect) -> u32 {
    assert!(!is_neutral(&step(harness, 1)));
    harness.segmenter.wait_alive(1);
    for n in 2..=4 {
        assert!(!is_neutral(&step(harness, n)), "{n}");
        harness.segmenter.wait_frame(n);
    }
    // Run 4 began only after runs 2 and 3 had answered, and before frame 5.
    assert!(!is_neutral(&step(harness, 5)));
    assert_eq!(harness.status_now().background, BackgroundState::Running);
    harness.segmenter.wait_frame(5);
    let mut running_after_a_failure = false;
    for n in 6..46 {
        let sent = step(harness, n);
        assert!(!is_neutral(&sent), "{background:?} {n}");
        let (state, calls) = (harness.status_now().background, harness.segmenter.calls());
        if state == BackgroundState::CannotRun {
            assert_eq!(calls, 6, "closed at the third failure");
            assert!(
                running_after_a_failure,
                "never seen running after a failure"
            );
            return n + 1;
        }
        assert_eq!(state, BackgroundState::Running, "{background:?} {n}");
        running_after_a_failure |= calls >= 5;
    }
    panic!("the background never read cannot run");
}

/// Under the plain effect the segmenter is never built nor run, and after
/// an on-and-off period it is not run again.
#[test]
fn the_segmenter_does_not_run_under_plain() {
    let mut harness = setup(BackgroundEffect::None).start();
    assert!(is_neutral(&harness.next()));
    for n in 1..=10 {
        step(&mut harness, n);
    }
    assert_eq!(
        (harness.segmenter.builds(), harness.segmenter.calls()),
        (0, 0)
    );
    let mut settings = setup(BackgroundEffect::Blur).settings;
    harness.pipeline().set_settings(settings);
    for n in 11..=14 {
        step(&mut harness, n);
    }
    settings.render.background = BackgroundEffect::None;
    harness.pipeline().set_settings(settings);
    step(&mut harness, 15);
    harness.segmenter.wait_alive(0);
    let calls = harness.segmenter.calls();
    for n in 16..=25 {
        step(&mut harness, n);
    }
    assert_eq!(harness.segmenter.calls(), calls);
    assert_eq!(harness.segmenter.alive(), 0, "dropped at the edge");
}

/// A panic in a run is a fault of the model: no frame is neutral, the
/// frames after it are drawn as having no matte until a new segmenter
/// answers, and the segmenter is built again on the same thread.
#[test]
fn a_matte_thread_panic_is_a_segmenter_fault() {
    let mut harness = Setup {
        segment: script(|n| {
            if n == 3 {
                SegmentStep::Panic
            } else {
                SegmentStep::Probabilities(1.0)
            }
        }),
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    for n in 1..=3 {
        let sent = step(&mut harness, n);
        assert!(!is_neutral(&sent), "{n}");
    }
    harness.segmenter.wait_frame(3);
    let sent = step(&mut harness, 4);
    assert!(!is_neutral(&sent));
    assert!(no_matte_output(&sent, 4, BackgroundEffect::Blur));
    // Built again for a later input, then running: never a neutral frame.
    let mut n = 5;
    while harness.segmenter.builds() < 2
        || harness.status_now().background != BackgroundState::Running
    {
        assert!(n < 45, "not built again and running");
        assert!(!is_neutral(&step(&mut harness, n)), "{n}");
        n += 1;
    }
    assert_eq!(harness.segmenter.builds(), 2);
}

/// The product's state before the model is bundled: every build fails
/// `Fatal`. The stage cannot run, and every frame is drawn as having no
/// matte; none is neutral.
#[test]
fn a_missing_segmenter_model_gives_item_4_and_the_status() {
    for background in [BackgroundEffect::Blur, BackgroundEffect::Picture] {
        let mut harness = Setup {
            segmenter_builds: script(|_| SegmentBuild::Fail(SEGMENT_FATAL)),
            ..setup(background)
        }
        .start();
        assert!(is_neutral(&harness.next()));
        let next = no_matte_until(&mut harness, 1, background, BackgroundState::CannotRun);
        for n in next..next + 5 {
            let sent = step(&mut harness, n);
            assert!(no_matte_output(&sent, n, background), "{background:?} {n}");
        }
        assert!(!harness.status_now().matte_available);
        assert_eq!(harness.segmenter.builds(), 1);
    }
}

/// A detector error under the effect is still the neutral frame.
#[test]
fn a_detector_error_with_the_background_on_sends_the_neutral_frame() {
    let mut harness = Setup {
        detect: script(|n| {
            if n == 4 {
                Step::Fail(DETECT_RETRY)
            } else {
                one(face_a())
            }
        }),
        ..setup(BackgroundEffect::Picture)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    for n in 1..=3 {
        step(&mut harness, n);
    }
    let sent = step(&mut harness, 4);
    assert!(is_neutral(&sent), "{sent:?}");
}

/// A compositor error under the effect is the neutral frame, with no
/// camera pixel.
#[test]
fn a_compositor_error_sends_the_neutral_frame() {
    let mut harness = Setup {
        cover: script(|n| {
            if n == 0 || n == 4 {
                CoverStep::CopyThenFail(RENDER_RESTART)
            } else {
                CoverStep::Draw
            }
        }),
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    for n in 1..=3 {
        step(&mut harness, n);
    }
    let sent = step(&mut harness, 4);
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(bare_pixels(&sent, 4, face_a()), 0);
    assert_eq!(sent.policy, PolicyOutput::Neutral);
}

/// A run that does not answer is declared at the bound of capture time
/// from the frame it was taken for, not before; and a stop returns while
/// it is still held, leaving the matte thread behind.
#[test]
fn a_hung_matte_run_is_declared_at_the_bound_and_a_stop_returns() {
    let mut harness = Setup {
        segment: script(|n| {
            if n == 2 {
                SegmentStep::Hold
            } else {
                SegmentStep::Probabilities(1.0)
            }
        }),
        limits: SHORT_WAIT,
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    send_paced(&mut harness, 1);
    harness.segmenter.wait_alive(1);
    assert_eq!(harness.segmenter.builds(), 1);
    send_paced(&mut harness, 2);
    harness.segmenter.wait_held(1);
    for n in 3..=10 {
        send_paced(&mut harness, n);
    }
    // Frame 11 is 900 ms after the held run's frame.
    let status = status_after(&mut harness, 11);
    assert!(
        matches!(
            status.background,
            BackgroundState::Starting | BackgroundState::Running
        ),
        "{:?}",
        status.background
    );
    let status = status_after(&mut harness, 12);
    assert_eq!(status.background, BackgroundState::NotAnswering);

    let pipeline = harness.pipeline.take().unwrap();
    let (done, stopped) = mpsc::channel();
    std::thread::spawn(move || {
        pipeline.stop();
        let _ = done.send(());
    });
    let returned = stopped.recv_timeout(Duration::from_secs(2));
    harness.segmenter.release();
    assert!(returned.is_ok(), "stop waited for the hung matte run");
}

/// A run declared not answering that then returns reopens the stage: it
/// reads starting at the frame that sees the return, running once a new
/// run answered, and a matte is offered again.
#[test]
fn a_hung_run_that_returns_reopens_the_stage() {
    // A frame number past every frame the loops below deliver.
    const MATTE_CHECK: u32 = 60;
    let mut harness = Setup {
        segment: script(|n| {
            if n == 2 {
                SegmentStep::Hold
            } else {
                SegmentStep::Probabilities(1.0)
            }
        }),
        detect: script(|n| {
            if n == MATTE_CHECK {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        cover: script(|n| {
            if n == MATTE_CHECK {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        limits: SHORT_WAIT,
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    send_paced(&mut harness, 1);
    harness.segmenter.wait_alive(1);
    send_paced(&mut harness, 2);
    harness.segmenter.wait_held(1);
    for n in 3..=10 {
        send_paced(&mut harness, n);
    }
    let state = status_after(&mut harness, 11).background;
    assert_ne!(state, BackgroundState::NotAnswering);
    let state = status_after(&mut harness, 12).background;
    assert_eq!(state, BackgroundState::NotAnswering);

    harness.segmenter.release();
    let mut n = 13;
    let mut state = status_after(&mut harness, n).background;
    while state == BackgroundState::NotAnswering {
        n += 1;
        assert!(n < 30, "the stage never reopened");
        state = status_after(&mut harness, n).background;
    }
    assert_eq!(state, BackgroundState::Starting, "the reopen frame {n}");
    while state != BackgroundState::Running {
        n += 1;
        assert!(n < 50, "never running after the reopen");
        state = status_after(&mut harness, n).background;
        assert!(
            matches!(state, BackgroundState::Starting | BackgroundState::Running),
            "{n}: {state:?}"
        );
    }
    // Frame MATTE_CHECK is detected only once its own run has begun, so the
    // run before it has stored its matte; its cover is held until every
    // frame before it was sent, so the next frame sent is its own.
    send_paced(&mut harness, MATTE_CHECK - 1);
    harness.segmenter.wait_frame(MATTE_CHECK - 1);
    harness.deliver(MATTE_CHECK, u64::from(MATTE_CHECK) * 100);
    harness.segmenter.wait_frame(MATTE_CHECK);
    harness.detector.release();
    harness.cover.wait_held(1);
    harness.skip_sent();
    harness.cover.release();
    let sent = harness.next();
    // Under the blur a matte of 1.0 keeps the camera picture around the
    // cover; with none the whole frame would be blurred.
    assert!(!is_neutral(&sent));
    assert!(face_covered(&sent));
    assert!(!whole_blur(&sent, MATTE_CHECK), "no matte was offered");
}

/// The switch-off edge drops the segmenter: after runs, right after a run
/// that failed and whose failure nobody read, and, for a run held across
/// the edge, as soon as that run returns. That the edge leaves no picture
/// in the inference thread's box or the waiting box is pinned by the unit
/// tests `the_edge_zeroes_an_own_box_that_holds_an_untaken_older_picture`
/// and `a_discarded_input_is_zeroed_in_the_section_that_discards_it`.
#[test]
fn a_switch_off_drops_the_segmenter() {
    let mut harness = Setup {
        segment: script(|n| match n {
            7 => SegmentStep::Fail(SEGMENT_RETRY),
            11 => SegmentStep::Hold,
            _ => SegmentStep::Probabilities(1.0),
        }),
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    let on = setup(BackgroundEffect::Blur).settings;
    let off = setup(BackgroundEffect::None).settings;
    assert!(is_neutral(&harness.next()));
    step(&mut harness, 1);
    harness.segmenter.wait_alive(1);
    step(&mut harness, 2);
    step(&mut harness, 3);
    harness.segmenter.wait_frame(3);
    harness.pipeline().set_settings(off);
    step(&mut harness, 4);
    harness.segmenter.wait_alive(0);

    // A `Retry` keeps the segmenter; its failure is never read.
    harness.pipeline().set_settings(on);
    step(&mut harness, 5);
    harness.segmenter.wait_alive(1);
    step(&mut harness, 6);
    harness.segmenter.wait_frame(6);
    step(&mut harness, 7);
    harness.segmenter.wait_frame(7);
    harness.pipeline().set_settings(off);
    step(&mut harness, 8);
    harness.segmenter.wait_alive(0);

    harness.pipeline().set_settings(on);
    step(&mut harness, 9);
    harness.segmenter.wait_alive(1);
    step(&mut harness, 10);
    harness.segmenter.wait_frame(10);
    step(&mut harness, 11);
    harness.segmenter.wait_held(1);
    harness.pipeline().set_settings(off);
    // Frame 12's composed frame was handed over after its edge.
    step(&mut harness, 12);
    assert_eq!(
        harness.segmenter.alive(),
        1,
        "dropped while its run is held"
    );
    harness.segmenter.release();
    harness.segmenter.wait_alive(0);
}

/// A run's `Fatal` closes the stage and drops the segmenter; after the
/// effect is switched off and on, the segmenter is built exactly once more
/// and runs.
#[test]
fn a_drop_is_consumed_before_the_next_build() {
    let mut harness = Setup {
        segment: script(|n| {
            if n == 3 {
                SegmentStep::Fail(SEGMENT_FATAL)
            } else {
                SegmentStep::Probabilities(1.0)
            }
        }),
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    step(&mut harness, 1);
    harness.segmenter.wait_alive(1);
    step(&mut harness, 2);
    step(&mut harness, 3);
    harness.segmenter.wait_frame(3);
    let next = no_matte_until(
        &mut harness,
        4,
        BackgroundEffect::Blur,
        BackgroundState::CannotRun,
    );
    harness.segmenter.wait_alive(0);
    assert_eq!(harness.segmenter.builds(), 1);

    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::None).settings);
    step(&mut harness, next);
    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::Blur).settings);
    step(&mut harness, next + 1);
    harness.segmenter.wait_alive(1);
    for n in next + 2..next + 6 {
        step(&mut harness, n);
        harness.segmenter.wait_frame(n);
    }
    step(&mut harness, next + 6);
    harness.wait_status(|status| status.background == BackgroundState::Running);
    assert_eq!(harness.segmenter.builds(), 2);
    assert_eq!(harness.segmenter.alive(), 1);
}

/// A build that panics is a build's failure: it closes the stage for good,
/// with no second build, and no frame is neutral.
#[test]
fn a_build_panic_closes_the_stage() {
    let mut harness = Setup {
        segmenter_builds: script(|_| SegmentBuild::Panic),
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    build_panic_closes_the_stage(&mut harness, 1);
}

/// A build that panics only after ten frames were composed without it is
/// read at a later frame and closes the stage the same way.
#[test]
fn a_build_panic_read_late_still_closes_the_stage() {
    let mut harness = Setup {
        segmenter_builds: script(|_| SegmentBuild::HoldThenPanic),
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    for n in 1..=10 {
        let sent = step(&mut harness, n);
        assert!(
            no_matte_output(&sent, n, BackgroundEffect::Blur),
            "{n}: {sent:?}"
        );
    }
    harness.segmenter.release();
    build_panic_closes_the_stage(&mut harness, 11);
}

/// Steps frames from `first`, each drawn with no matte, until the status
/// reads the stage closed (the matte thread's report is read only at a
/// frame), then checks that it was built once, nothing of it is alive, and
/// later frames build nothing.
fn build_panic_closes_the_stage(harness: &mut Harness, first: u32) {
    let next = no_matte_until(
        harness,
        first,
        BackgroundEffect::Blur,
        BackgroundState::CannotRun,
    );
    assert_eq!(harness.segmenter.builds(), 1);
    assert_eq!(harness.segmenter.alive(), 0);
    for n in next..next + 5 {
        let sent = step(harness, n);
        assert!(no_matte_output(&sent, n, BackgroundEffect::Blur), "{n}");
    }
    assert_eq!(harness.segmenter.builds(), 1);
}

/// What the status says about the matte is what the output shows: for each
/// frame, a matte is available exactly when the segmenter answered for the
/// frame before it in time (every run here is held while its own frame is
/// composed), the frame is drawn as having no matte exactly when none is,
/// and the one-second fact follows the capture time since the last frame
/// with a matte.
#[test]
fn the_status_matches_the_output_without_a_matte() {
    // Whether run `n` is released before frame `n + 1` comes (otherwise
    // it is held until frame `n + 1` has been composed).
    let released_in_time = |n: u32| !matches!(n, 4 | 5 | 9);
    let mut harness = Setup {
        segment: script(|_| SegmentStep::Hold),
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    let mut since = None;
    for n in 1..=12 {
        let millis = u64::from(n) * 600;
        harness.deliver(n, millis);
        // Run `n` (frame 1 is only built) begins only after the run before
        // it stored its matte; it is held while frame `n` is composed.
        let runs_now = n == 2 || (n > 2 && released_in_time(n - 1));
        if runs_now {
            harness.segmenter.wait_held(u64::from(n - 1));
        }
        harness.detector.release();
        let sent = harness.next_composed();
        let status = status_of_last_sent(&harness);
        let available = n > 2 && released_in_time(n - 1);
        assert_eq!(status.matte_available, available, "{n}");
        assert_eq!(sent.policy, PolicyOutput::Covered, "{n}");
        assert_eq!(bare_pixels(&sent, n, face_a()), 0, "{n}");
        assert!(face_covered(&sent), "{n}");
        let no_matte = no_matte_output(&sent, n, BackgroundEffect::Blur);
        assert_eq!(no_matte, !available, "{n}");
        if since.is_none() || available {
            since = Some(millis);
        }
        let waiting = since.is_some_and(|since| millis - since > 1000);
        assert_eq!(status.background_waiting, waiting, "{n}");
        if n > 2 && !released_in_time(n - 1) {
            harness.segmenter.release();
            harness.segmenter.wait_held(u64::from(n - 1));
        }
        if n >= 2 && released_in_time(n) {
            harness.segmenter.release();
        }
    }
}

/// Under the picture, a frame shown as is with no matte is the picture
/// alone, and the status says shown as is with no matte.
#[test]
fn image_without_matte_status_under_show_as_is() {
    let mut setup = Setup {
        detect: script(|_| NOTHING),
        segmenter_builds: script(|_| SegmentBuild::Fail(SEGMENT_FATAL)),
        ..setup(BackgroundEffect::Picture)
    };
    setup.settings.face_lost = FaceLostSetting::ShowAsIs;
    let mut harness = setup.start();
    assert!(is_neutral(&harness.next()));
    harness.deliver(1, 0);
    harness.next_composed();
    harness.deliver(2, 600);
    let sent = harness.next_composed();
    let shown = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
    assert_eq!(sent.policy, shown);
    assert!(picture_alone(&sent, PICTURE_PIXEL));
    let status = status_of_last_sent(&harness);
    assert_eq!(status.published, Some(shown));
    assert!(!status.matte_available);
}

/// The effect switched off and on again between two frames is never seen
/// off: a stage closed by the rule stays closed and nothing is built.
#[test]
fn switching_off_and_on_within_one_frame_keeps_the_stage() {
    let mut harness = Setup {
        segmenter_builds: script(|_| SegmentBuild::Fail(SEGMENT_FATAL)),
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    let next = no_matte_until(
        &mut harness,
        1,
        BackgroundEffect::Blur,
        BackgroundState::CannotRun,
    );
    assert_eq!(harness.segmenter.builds(), 1);
    // The inference thread waits for frame `next` meanwhile.
    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::None).settings);
    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::Blur).settings);
    for n in next..next + 5 {
        let sent = step(&mut harness, n);
        assert!(no_matte_output(&sent, n, BackgroundEffect::Blur), "{n}");
    }
    harness.wait_status(|status| status.background == BackgroundState::CannotRun);
    assert_eq!(harness.segmenter.builds(), 1);
}
