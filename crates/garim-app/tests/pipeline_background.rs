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

use garim_app::pipeline::{BackgroundState, PREPARATION_BOUND, Status};
use garim_core::{CoverStyle, FaceLostSetting, PixelRect, PolicyOutput};
use garim_render::{BackgroundEffect, Bgr};
use garim_vcam::fake::Sent;
use garim_vision::SegmenterKind;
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
// --- The multiclass kind (the scripted segmenter of that kind) ---

/// [`setup`] with the run's choice starting at the multiclass model.
fn multiclass(background: BackgroundEffect) -> Setup {
    Setup {
        segmenter_choice: SegmenterKind::Multiclass,
        ..setup(background)
    }
}

/// The whole frame, for counting camera pixels in it.
const WHOLE: PixelRect = PixelRect {
    x: 0,
    y: 0,
    width: WIDTH,
    height: HEIGHT,
};

/// The mandatory "model returns nothing" case for the multiclass kind: an
/// all-zero square matte is a matte; the picture everywhere outside the
/// cover, the cover over face A, no bare pixel, and the kind is kept.
#[test]
fn background_follows_cover_policy_when_multiclass_model_returns_nothing() {
    let mut harness = Setup {
        segment: script(|_| SegmentStep::Probabilities(0.0)),
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        ..multiclass(BackgroundEffect::Picture)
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
            assert!(picture_alone(&sent, PICTURE_PIXEL), "{n}");
        } else if n >= 3 {
            assert!(face_covered(&sent), "{n}");
            assert!(filled(&sent, rect(0, 0, 24), PICTURE), "{n}");
            let status = harness.wait_status(|status| status.sent == u64::from(n) + 1);
            assert!(status.matte_available, "{n}");
        }
    }
    assert_eq!(
        harness.segmenter.segmenter_kinds(),
        [SegmenterKind::Multiclass]
    );
    assert_eq!(harness.choice.kind(), SegmenterKind::Multiclass);
}

/// The mandatory "model errors or times out" case for the multiclass kind:
/// never a neutral frame. Runs that fail `Retry` from frame 5 on make the
/// multiclass model fall back at the third, the landscape model's own
/// three then close the stage; every frame after is drawn as having no
/// matte. A run that does not answer reads not answering after the hold
/// bound, every frame after start-up drawn as having no matte.
#[test]
fn background_draws_no_matte_output_when_multiclass_model_errors_or_times_out() {
    for background in [BackgroundEffect::Blur, BackgroundEffect::Picture] {
        let mut harness = Setup {
            segment: script(|n| {
                if n >= 5 {
                    SegmentStep::Fail(SEGMENT_RETRY)
                } else {
                    SegmentStep::Probabilities(1.0)
                }
            }),
            ..multiclass(background)
        }
        .start();
        assert!(is_neutral(&harness.next()));
        let mut n = 1;
        while harness.status_now().background != BackgroundState::CannotRun {
            assert!(n < 60, "{background:?}: never closed");
            let sent = step(&mut harness, n);
            // A bare camera frame is neither: it has no cover over face A.
            let with_matte = status_of_last_sent(&harness).matte_available;
            let drawn = no_matte_output(&sent, n, background) || with_matte;
            assert!(drawn && !is_neutral(&sent), "{background:?} {n}");
            assert_eq!(bare_pixels(&sent, n, face_a()), 0, "{background:?} {n}");
            n += 1;
        }
        for n in n..n + 3 {
            let sent = step(&mut harness, n);
            assert!(no_matte_output(&sent, n, background), "{background:?} {n}");
        }
        assert_eq!(
            harness.segmenter.segmenter_kinds(),
            [SegmenterKind::Multiclass, SegmenterKind::Landscape],
            "{background:?}"
        );

        let mut harness = Setup {
            segment: script(|_| SegmentStep::Hold),
            ..multiclass(background)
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
        let status = harness.status_now();
        assert_eq!(status.background, BackgroundState::NotAnswering);
        assert!(status.background_waiting);
        harness.finish();
    }
}

/// While the multiclass model is being prepared, up to just before its
/// bound, every frame is compared BYTE FOR BYTE with the same frame of a
/// run with no segmenter at all (the product's factory given no model),
/// and they are equal: ADR-0028's output without a matte, neither the
/// neutral frame nor the camera's. The stage reads starting on every frame
/// meanwhile and the choice stays multiclass: a preparation is not held to
/// the one-second bound.
#[test]
fn frames_during_preparation_equal_the_no_matte_output() {
    for background in [BackgroundEffect::Blur, BackgroundEffect::Picture] {
        let mut preparing = Setup {
            segmenter_builds: script(|_| SegmentBuild::Hold),
            ..multiclass(background)
        }
        .start();
        let mut without = setup(background)
            .start_with_segmenter(|_| garim_app::pipeline::segmenter_factory_or_none(None));
        assert!(is_neutral(&preparing.next()) && is_neutral(&without.next()));
        let bound = 100 + preparation_millis();
        // Frame 1 at 100 ms is the switch-on and the preparation's input;
        // the others half a second apart, the last just before the bound.
        let times = [100].into_iter().chain((600..bound).step_by(500));
        for (n, millis) in (1..).zip(times.chain([bound - 1])) {
            let sent = step_at(&mut preparing, n, millis);
            let other = step_at(&mut without, n, millis);
            assert_eq!(sent.bytes, other.bytes, "{background:?} {n} at {millis} ms");
            assert!(no_matte_output(&sent, n, background), "{background:?} {n}");
            // A status read may lag by a frame, never lead; frame 1's
            // hand-over may not be written yet when it is sent.
            let state = preparing
                .wait_status(|status| status.background != BackgroundState::Off)
                .background;
            assert_eq!(state, BackgroundState::Starting, "{background:?} {n}");
            if n == 1 {
                preparing.segmenter.wait_held(1);
            }
        }
        assert_eq!(
            preparing.choice.kind(),
            SegmenterKind::Multiclass,
            "{background:?}"
        );
        preparing.finish();
    }
}

/// Under [`SHORT_WAIT`]: frames from 1 until the status reads running,
/// then frame `check`, composed with the matte of its own run or the one
/// before it (each made of weights 1.0): that frame as sent.
fn first_matte_frame(harness: &mut Harness, check: u32) -> Sent {
    let mut n = 1;
    while status_after(harness, n).background != BackgroundState::Running {
        n += 1;
        assert!(n < check - 1, "never running");
    }
    send_paced(harness, check - 1);
    harness.segmenter.wait_frame(check - 1);
    harness.deliver(check, u64::from(check) * 100);
    harness.segmenter.wait_frame(check);
    harness.detector.release();
    harness.cover.wait_held(1);
    harness.skip_sent();
    harness.cover.release();
    harness.next()
}

/// A preparation that fails falls back, and the landscape model's first
/// matte is byte for byte the one of a run that started with it.
#[test]
fn a_failed_preparation_falls_back_and_the_first_matte_equals_a_fresh_landscape_start() {
    const CHECK: u32 = 40;
    let held = |n| {
        if n == CHECK {
            Step::Hold([Some(face_a()), None])
        } else {
            one(face_a())
        }
    };
    let cover = |n| {
        if n == CHECK {
            CoverStep::Hold
        } else {
            CoverStep::Draw
        }
    };
    let fell_back = Setup {
        segmenter_builds: script(|k| {
            if k == 0 {
                SegmentBuild::Fail(SEGMENT_FATAL)
            } else {
                SegmentBuild::Ok
            }
        }),
        multiclass_segment: Some(script(|_| SegmentStep::Probabilities(0.0))),
        detect: script(held),
        cover: script(cover),
        limits: SHORT_WAIT,
        ..multiclass(BackgroundEffect::Blur)
    };
    let fresh = Setup {
        detect: script(held),
        cover: script(cover),
        limits: SHORT_WAIT,
        ..setup(BackgroundEffect::Blur)
    };
    let mut fell_back = fell_back.start();
    let after = first_matte_frame(&mut fell_back, CHECK);
    assert_eq!(fell_back.choice.kind(), SegmenterKind::Landscape);
    let mut fresh = fresh.start();
    let started = first_matte_frame(&mut fresh, CHECK);
    assert!(!whole_blur(&after, CHECK), "a matte of 1.0 was offered");
    assert_eq!(after.bytes, started.bytes);
}

/// Delivers frame `n` captured at `millis` and returns the frame composed
/// for it, as [`step`] does at its own times.
fn step_at(harness: &mut Harness, n: u32, millis: u64) -> Sent {
    harness.deliver(n, millis);
    harness.next_composed()
}

/// The preparation bound in milliseconds.
fn preparation_millis() -> u64 {
    u64::try_from(PREPARATION_BOUND.as_millis()).unwrap()
}

/// Frames from `n` on, half a second apart from `from` (each gap under the
/// hold bound, so none moves the anchor) and before `to`, none read as not
/// answering: a status read may lag by a frame, never lead. Half-second
/// frames keep a held build's real wait short. Returns the next number.
fn never_not_answering(harness: &mut Harness, n: u32, from: u64, to: u64) -> u32 {
    let mut n = n;
    for millis in (from..to).step_by(500) {
        let sent = step_at(harness, n, millis);
        assert!(no_matte_output(&sent, n, BackgroundEffect::Blur), "{n}");
        let state = harness.status_now().background;
        assert_ne!(state, BackgroundState::NotAnswering, "{n} at {millis} ms");
        n += 1;
    }
    n
}

/// Frames from `n` on, from `millis` on, 100 ms apart, until the status
/// reads running (at most 20). Returns the next number and time.
fn until_running_at(harness: &mut Harness, n: u32, millis: u64) -> (u32, u64) {
    let (mut n, mut millis) = (n, millis);
    let first = n;
    while harness.status_now().background != BackgroundState::Running {
        assert!(n < first + 20, "never running");
        assert!(!is_neutral(&step_at(harness, n, millis)), "{n}");
        (n, millis) = (n + 1, millis + 100);
    }
    (n, millis)
}

/// A preparation held past its bound reads not answering, and only then
/// (the step was taken at frame 1, 100 ms, the switch-on); the choice has
/// fallen back. When it returns its late session is not used: the
/// landscape input that follows drops it and builds the landscape model.
#[test]
fn a_preparation_held_past_its_bound_is_not_answering_then_reopens_with_the_landscape_model_and_drops_the_late_session()
 {
    let mut harness = Setup {
        segmenter_builds: script(|k| {
            if k == 0 {
                SegmentBuild::Hold
            } else {
                SegmentBuild::Ok
            }
        }),
        ..multiclass(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    step_at(&mut harness, 1, 100);
    harness.segmenter.wait_held(1);
    let bound = 100 + preparation_millis();
    let n = never_not_answering(&mut harness, 2, 600, bound);
    assert_eq!(harness.choice.kind(), SegmenterKind::Multiclass, "before");
    step_at(&mut harness, n, bound);
    assert_eq!(
        harness.choice.kind(),
        SegmenterKind::Landscape,
        "at the bound"
    );
    harness.wait_status(|status| status.background == BackgroundState::NotAnswering);
    harness.segmenter.release();
    until_running_at(&mut harness, n + 1, bound + 100);
    assert_eq!(
        harness.segmenter.segmenter_kinds(),
        [SegmenterKind::Multiclass, SegmenterKind::Landscape]
    );
    harness.segmenter.wait_alive(1);
}

/// A preparation that answers within its bound, held past the hold bound,
/// is never reported as not answering, and the multiclass model then runs.
/// It is released three seconds in; the frames after it, 100 ms apart, all
/// come before the preparation bound, and the test waits for the build to
/// have returned before it delivers them, so no frame races the report.
#[test]
fn a_preparation_held_under_its_bound_is_never_reported_hung() {
    let mut harness = Setup {
        segmenter_builds: script(|_| SegmentBuild::Hold),
        ..multiclass(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    step_at(&mut harness, 1, 100);
    harness.segmenter.wait_held(1);
    let released = 3100;
    let bound = 100 + preparation_millis();
    let n = never_not_answering(&mut harness, 2, 600, released);
    harness.segmenter.release();
    harness.segmenter.wait_alive(1);
    let (mut n, mut millis) = (n, released);
    while harness.status_now().background != BackgroundState::Running {
        assert!(millis < bound, "not running before the bound");
        step_at(&mut harness, n, millis);
        let state = harness.status_now().background;
        assert_ne!(state, BackgroundState::NotAnswering, "{n} at {millis} ms");
        (n, millis) = (n + 1, millis + 100);
    }
    assert_eq!(
        harness.segmenter.segmenter_kinds(),
        [SegmenterKind::Multiclass]
    );
    assert_eq!(harness.choice.kind(), SegmenterKind::Multiclass);
}

/// From a failed preparation to the landscape model's first matte, no
/// frame is the neutral frame or shows a camera pixel (each matte is all
/// zero: under the blur the whole frame is blurred, under the picture the
/// picture stands everywhere outside the cover).
#[test]
fn a_fall_back_never_sends_the_neutral_frame_or_the_camera_frame() {
    for background in [BackgroundEffect::Blur, BackgroundEffect::Picture] {
        let mut harness = Setup {
            segment: script(|_| SegmentStep::Probabilities(0.0)),
            segmenter_builds: script(|k| {
                if k == 0 {
                    SegmentBuild::Fail(SEGMENT_FATAL)
                } else {
                    SegmentBuild::Ok
                }
            }),
            ..multiclass(background)
        }
        .start();
        assert!(is_neutral(&harness.next()));
        let mut n = 1;
        let mut running = 0;
        while running < 3 {
            assert!(n < 40, "{background:?}: never running");
            let sent = step(&mut harness, n);
            assert!(!is_neutral(&sent), "{background:?} {n}");
            assert_eq!(bare_pixels(&sent, n, WHOLE), 0, "{background:?} {n}");
            if harness.status_now().background == BackgroundState::Running {
                running += 1;
            }
            n += 1;
        }
        assert_eq!(harness.choice.kind(), SegmenterKind::Landscape);
    }
}

/// After a fall-back the multiclass model is not built again in the run:
/// a switch-off and on builds the landscape model.
#[test]
fn the_multiclass_kind_is_not_built_again_after_a_fall_back() {
    let mut harness = Setup {
        segmenter_builds: script(|k| {
            if k == 0 {
                SegmentBuild::Fail(SEGMENT_FATAL)
            } else {
                SegmentBuild::Ok
            }
        }),
        ..multiclass(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    let mut n = 1;
    let until_running = |harness: &mut Harness, n: &mut u32| {
        let first = *n;
        while harness.status_now().background != BackgroundState::Running {
            assert!(*n < first + 20, "never running");
            step(harness, *n);
            *n += 1;
        }
    };
    until_running(&mut harness, &mut n);
    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::None).settings);
    step(&mut harness, n);
    harness.segmenter.wait_alive(0);
    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::Blur).settings);
    n += 1;
    until_running(&mut harness, &mut n);
    assert_eq!(
        harness.segmenter.segmenter_kinds(),
        [
            SegmenterKind::Multiclass,
            SegmenterKind::Landscape,
            SegmenterKind::Landscape
        ]
    );
}

/// The effect switched off and on while the multiclass model is prepared:
/// the stage reads starting until the preparation bound after the
/// switch-on, then not answering, and the choice falls back at that bound.
/// When the preparation returns, its session is dropped (the edge's drop)
/// and the landscape model is built.
#[test]
fn switching_off_and_on_during_a_preparation_keeps_starting_until_the_preparation_bound() {
    let mut harness = Setup {
        segmenter_builds: script(|k| {
            if k == 0 {
                SegmentBuild::Hold
            } else {
                SegmentBuild::Ok
            }
        }),
        ..multiclass(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    step_at(&mut harness, 1, 100);
    harness.segmenter.wait_held(1);
    step_at(&mut harness, 2, 200);
    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::None).settings);
    step_at(&mut harness, 3, 300);
    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::Blur).settings);
    // Frame 4, at 400 ms, is the switch-on.
    let bound = 400 + preparation_millis();
    let n = never_not_answering(&mut harness, 4, 400, bound);
    assert_eq!(harness.choice.kind(), SegmenterKind::Multiclass, "before");
    step_at(&mut harness, n, bound);
    assert_eq!(
        harness.choice.kind(),
        SegmenterKind::Landscape,
        "at the bound"
    );
    harness.wait_status(|status| status.background == BackgroundState::NotAnswering);
    harness.segmenter.release();
    until_running_at(&mut harness, n + 1, bound + 100);
    assert_eq!(
        harness.segmenter.segmenter_kinds(),
        [SegmenterKind::Multiclass, SegmenterKind::Landscape]
    );
}

/// A preparation whose build panics falls back, as a build's error does,
/// and the landscape model serves; no frame is neutral meanwhile.
#[test]
fn a_panicking_preparation_falls_back_and_the_landscape_model_serves() {
    let mut harness = Setup {
        segmenter_builds: script(|k| {
            if k == 0 {
                SegmentBuild::Panic
            } else {
                SegmentBuild::Ok
            }
        }),
        ..multiclass(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    let mut n = 1;
    while harness.status_now().background != BackgroundState::Running {
        assert!(n < 30, "never running");
        assert!(!is_neutral(&step(&mut harness, n)), "{n}");
        n += 1;
    }
    assert_eq!(
        harness.segmenter.segmenter_kinds(),
        [SegmenterKind::Multiclass, SegmenterKind::Landscape]
    );
    assert_eq!(harness.choice.kind(), SegmenterKind::Landscape);
}

/// A segmenter of the multiclass kind that reports every run to the probe
/// and answers 1.0 everywhere on its kind's part.
struct Square;

impl garim_app::pipeline::Segment for Square {
    fn segment(
        &mut self,
        _: &[f32],
        probabilities: &mut [f32],
    ) -> Result<(), garim_core::StageError> {
        let own = probabilities.len().min(SegmenterKind::Multiclass.len());
        probabilities[..own].fill(1.0);
        Ok(())
    }

    fn kind(&self) -> SegmenterKind {
        SegmenterKind::Multiclass
    }
}

/// The probing wrapper says the kind of what it wraps: a wrapped
/// multiclass segmenter is built once and runs, not dropped and built again
/// at every input as one of another kind.
#[test]
fn the_probing_wrapper_forwards_the_kind_of_what_it_wraps() {
    let mut harness = multiclass(BackgroundEffect::Blur).start_with_segmenter(|probe| {
        move || {
            let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let probed = ProbedSegmenter::new(Square, std::sync::Arc::clone(&probe), flag);
            Ok::<_, garim_core::StageError>(probed)
        }
    });
    assert!(is_neutral(&harness.next()));
    let mut n = 1;
    while harness.status_now().background != BackgroundState::Running {
        assert!(n < 20, "never running");
        step(&mut harness, n);
        n += 1;
    }
    assert_eq!(harness.segmenter.builds(), 1);
}

/// A fall-back holds across a loop restart: a second loop started with the
/// same run's choice (as each loop of one `Source` is) builds the landscape
/// model only.
#[test]
fn a_fall_back_holds_across_a_loop_restart() {
    let choice = std::sync::Arc::new(garim_app::pipeline::SegmenterChoice::new(
        SegmenterKind::Multiclass,
    ));
    let fatal_first = script(|k| {
        if k == 0 {
            SegmentBuild::Fail(SEGMENT_FATAL)
        } else {
            SegmentBuild::Ok
        }
    });
    let mut first = Setup {
        shared_choice: Some(std::sync::Arc::clone(&choice)),
        segmenter_builds: fatal_first,
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&first.next()));
    let mut n = 1;
    while first.status_now().background != BackgroundState::Running {
        assert!(n < 30, "never running");
        step(&mut first, n);
        n += 1;
    }
    first.finish();
    assert_eq!(choice.kind(), SegmenterKind::Landscape, "premise");
    let mut second = Setup {
        shared_choice: Some(std::sync::Arc::clone(&choice)),
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&second.next()));
    let mut n = 1;
    while second.status_now().background != BackgroundState::Running {
        assert!(n < 30, "never running");
        step(&mut second, n);
        n += 1;
    }
    assert_eq!(
        second.segmenter.segmenter_kinds(),
        [SegmenterKind::Landscape]
    );
}

/// After a fall-back by three unanswered multiclass runs (each held past
/// the hold bound, then released), the landscape model's matte (weights
/// 1.0) is drawn with the landscape sizes and bounds: the frame checked is
/// byte for byte the one of a run that started with that model. On the way
/// the stage is neither hung nor closed once the third run is released,
/// and no late multiclass matte is composited (the fall-back cleared the
/// store). `fall_back`'s `drop_all` is defence in depth that this test
/// cannot tell from its absence: the kind-mismatch drop and the smoothing's
/// decay by capture time give the same frame without it.
#[test]
fn the_first_landscape_matte_after_three_unanswered_runs_equals_a_fresh_start() {
    const CHECK: u32 = 60;
    let held = |n| {
        if n == CHECK {
            Step::Hold([Some(face_a()), None])
        } else {
            one(face_a())
        }
    };
    let cover = |n| {
        if n == CHECK {
            CoverStep::Hold
        } else {
            CoverStep::Draw
        }
    };
    let mut fell_back = Setup {
        segment: script(|_| SegmentStep::Probabilities(1.0)),
        multiclass_segment: Some(script(|n| {
            if n >= 2 {
                SegmentStep::Hold
            } else {
                SegmentStep::Probabilities(0.0)
            }
        })),
        detect: script(held),
        cover: script(cover),
        ..multiclass(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&fell_back.next()));
    // Frames 200 ms apart: each held run is unanswered within six.
    let mut n = 1;
    for hang in 1..=3 {
        while fell_back.status_now().background != BackgroundState::NotAnswering {
            assert!(n < 40, "hang {hang} never declared");
            step_at(&mut fell_back, n, u64::from(n) * 200);
            n += 1;
        }
        fell_back.segmenter.release();
        if hang < 3 {
            while fell_back.status_now().background == BackgroundState::NotAnswering {
                assert!(n < 40, "hang {hang} never reopened");
                step_at(&mut fell_back, n, u64::from(n) * 200);
                n += 1;
            }
        }
    }
    assert_eq!(fell_back.choice.kind(), SegmenterKind::Landscape);
    let after = check_frame(&mut fell_back, n, CHECK);
    let mut fresh = Setup {
        segment: script(|_| SegmentStep::Probabilities(1.0)),
        detect: script(held),
        cover: script(cover),
        ..setup(BackgroundEffect::Blur)
    }
    .start();
    assert!(is_neutral(&fresh.next()));
    let started = check_frame(&mut fresh, 1, CHECK);
    assert_eq!(after.bytes, started.bytes);
}

/// Frames `n` to `check - 1`, 200 ms apart, the status then reading
/// running; then frame `check`, composed once its own run has begun (so
/// the run before stored its matte): that frame as sent.
fn check_frame(harness: &mut Harness, n: u32, check: u32) -> Sent {
    for n in n..check {
        step_at(harness, n, u64::from(n) * 200);
    }
    let state = harness.status_now().background;
    assert_eq!(state, BackgroundState::Running, "before the check");
    harness.segmenter.wait_frame(check - 1);
    harness.deliver(check, u64::from(check) * 200);
    harness.segmenter.wait_frame(check);
    harness.detector.release();
    harness.cover.wait_held(1);
    harness.skip_sent();
    harness.cover.release();
    harness.next()
}
