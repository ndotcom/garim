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

use garim_app::pipeline::{BackgroundState, HOLD_BOUND, InferenceState, Limits, Status};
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
            // The build takes the waiting input unrun: frame 2 after it.
            harness.segmenter.wait_built(1);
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
            if n == 1 {
                // The build takes the waiting input unrun: frame 2 after it.
                harness.segmenter.wait_built(1);
            }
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
///
/// Why a step with five calls and a "running" status proves "running after
/// a failure": the status read after a step is that frame's or the frame
/// before's. A frame reads at most one failure, and no input is taken while
/// a failure is unread, so the third failure is read at least two frames
/// after the first. Hence at the step before the close the call count is at
/// least five, and both statuses that can be read there belong to frames
/// that had read the first failure; that read, asserted running, is the
/// evidence. An earlier step may set the flag from a status one frame too
/// old, which changes nothing. The flag itself can only fail if two failing
/// runs happened inside one step, that is if a failure unread did not hold
/// the next input back.
///
/// The limit: each step reads one status, which may be a frame old, so a
/// lapse from running that lasted a single frame could go unseen. Every
/// status read before the close is asserted running.
///
/// The proof does not rest on time but on the gate that holds the next
/// input back while a failure is unread and on the order of frames, so the
/// frames after the fifth are stamped 1 ms apart and a late matte thread
/// cannot be read as a hang. What stays possible: the three failing runs
/// share one budget of frames 6 to [`LAST_RETRY_FRAME`], so a
/// matte thread that lags by more than that in total still fails at the
/// final panic.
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
    // The product counts a run as not answering by capture time, from the
    // later of the switch-on frame and the run's input frame. Frames 1 ms
    // apart keep the whole span at most 695 ms, under the bound of 1 s
    // (checked at `LAST_RETRY_FRAME`), so a matte thread that is late is
    // never read as a hang.
    for n in 6..=LAST_RETRY_FRAME {
        let sent = step_at(harness, n, retry_stamp(n));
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

/// The last frame [`closed_after_three_retries`] steps while waiting for
/// the close: its stamp, 795 ms, keeps the span from the switch-on frame
/// at 695 ms, under [`HOLD_BOUND`]. It is not simply raised. The callers
/// go on at `next` × 100 ms, a jump of 29 305 ms from here that must stay
/// under both of [`PACED`]'s limits: its capture timeout of 30 s decides
/// (a last frame above 307 breaks it), its output limit of 60 s would
/// allow up to 610, and the product's bound up to 604. All are asserted
/// below.
const LAST_RETRY_FRAME: u32 = 300;

/// The capture time of [`LAST_RETRY_FRAME`].
const LAST_RETRY_FRAME_MS: u64 = retry_stamp(LAST_RETRY_FRAME);

/// The jump in capture time from [`LAST_RETRY_FRAME`] to a caller's next
/// frame, `LAST_RETRY_FRAME + 1`, stamped at 100 ms per frame number as
/// [`step`] does.
const CALLER_JUMP_MS: u64 = (LAST_RETRY_FRAME as u64 + 1) * 100 - LAST_RETRY_FRAME_MS;

// The switch-on frame is frame 1, captured at 100 ms ([`step`]); a run is
// counted as not answering once its age reaches the bound.
const _: () = assert!(((LAST_RETRY_FRAME_MS - 100) as u128) < HOLD_BOUND.as_millis());

const _: () = assert!((CALLER_JUMP_MS as u128) < PACED.capture_timeout.as_millis());
const _: () = assert!((CALLER_JUMP_MS as u128) < PACED.output_limit.as_millis());

/// The capture time of frame `n` from 6 on in [`closed_after_three_retries`]:
/// 1 ms after the one before, frame 5 being at 500 ms as [`step`] stamps it.
const fn retry_stamp(n: u32) -> u64 {
    500 + (n - 5) as u64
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
        if n == 1 {
            // The build takes the waiting input unrun: frame 2 after it.
            harness.segmenter.wait_built(1);
        }
    }
    harness.segmenter.wait_frame(3);
    let sent = step(&mut harness, 4);
    assert!(!is_neutral(&sent));
    assert!(no_matte_output(&sent, 4, BackgroundEffect::Blur));
    // Built again for a later input, then running: never a neutral frame.
    let mut n = 5;
    loop {
        // The second build begins only after a frame read the panic, and a
        // frame's status is written after the frame is sent: a build seen
        // before frame `n` is stepped puts that frame after the panic was
        // read, so a running read once it is sent is the new segmenter's.
        let rebuilt = harness.segmenter.builds() >= 2;
        assert!(n < 45, "not built again and running");
        assert!(!is_neutral(&step(&mut harness, n)), "{n}");
        n += 1;
        if rebuilt && harness.status_now().background == BackgroundState::Running {
            break;
        }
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
        assert!(
            harness.status_now().background != BackgroundState::CannotRun,
            "{n}: the stage closed while its build was still held"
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
        if n == 1 {
            // The build takes the waiting input unrun: frame 2 after it.
            harness.segmenter.wait_built(1);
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
// --- The multiclass kind (prepared on the worker, switched to mid-stream) ---

/// The whole frame, for counting camera pixels in it.
const WHOLE: PixelRect = PixelRect {
    x: 0,
    y: 0,
    width: WIDTH,
    height: HEIGHT,
};

/// Frames from `n` on (at most to frame 60) until `done` holds of the
/// status. Returns the next number.
fn until_status(harness: &mut Harness, n: u32, done: impl Fn(&Status) -> bool) -> u32 {
    let mut n = n;
    while !done(&harness.status_now()) {
        assert!(n < 60, "never got there");
        step(harness, n);
        n += 1;
    }
    n
}

/// Whether the multiclass model has drawn a matte in this loop.
fn switched(status: &Status) -> bool {
    status.timing.matte_frames[1] > 0
}

/// The mandatory "model returns nothing" case for the multiclass kind,
/// after a real switch: an all-zero matte of each model is a matte; the
/// picture everywhere outside the cover, the cover over face A, no bare
/// pixel, and the multiclass model is kept.
#[test]
fn background_follows_cover_policy_when_multiclass_model_returns_nothing() {
    let mut harness = Setup {
        segment: script(|_| SegmentStep::Probabilities(0.0)),
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        ..setup(BackgroundEffect::Picture).preparation(script(|_| PrepareStep::Ready))
    }
    .start();
    assert!(is_neutral(&harness.next()));
    let first = step_after_run(&mut harness, 1);
    assert!(picture_alone(&first, PICTURE_PIXEL), "the build frame");
    // The build takes the waiting input unrun: frame 2 after it.
    harness.segmenter.wait_built(1);
    let mut after = 0;
    for n in 2..=30 {
        let sent = if n >= 3 {
            step_with_the_matte_before(&mut harness, n)
        } else {
            step_after_run(&mut harness, n)
        };
        assert!(!is_neutral(&sent), "{n}");
        assert_eq!(bare_pixels(&sent, n, face_a()), 0, "{n}");
        let status = harness.wait_status(|status| status.sent == u64::from(n) + 1);
        // Frame 2 is composed before frame 2's own run stored its matte.
        if n >= 3 {
            assert!(face_covered(&sent), "{n}");
            assert!(filled(&sent, rect(0, 0, 24), PICTURE), "{n}");
            assert!(status.matte_available, "{n}");
        }
        if switched(&status) {
            after += 1;
            if after == 3 {
                break;
            }
        }
    }
    assert_eq!(after, 3, "never switched");
    assert_eq!(harness.choice.kind(), SegmenterKind::Multiclass);
    assert_eq!(
        harness.segmenter.segmenter_kinds(),
        [SegmenterKind::Landscape]
    );
    assert_eq!(harness.preparation.builds(), 1);
}

/// The mandatory "model errors or times out" case for the multiclass kind,
/// after a real switch: never a neutral frame, never a bare face. The
/// multiclass model's runs fail `Retry` and, counted, fall back at the
/// third; the landscape model's own three `Retry` failures then close the
/// stage, and every frame after is
/// drawn as having no matte. A multiclass run that does not answer reads
/// not answering after the hold bound; the frames meanwhile are drawn.
#[test]
fn background_draws_no_matte_output_when_multiclass_model_errors_or_times_out() {
    for background in [BackgroundEffect::Blur, BackgroundEffect::Picture] {
        let mut harness = Setup {
            segment: script(|n| {
                if n >= 15 {
                    SegmentStep::Fail(SEGMENT_RETRY)
                } else {
                    SegmentStep::Probabilities(1.0)
                }
            }),
            multiclass_segment: Some(script(|_| SegmentStep::Fail(SEGMENT_RETRY))),
            ..setup(background).preparation(script(|_| PrepareStep::Ready))
        }
        .start();
        assert!(is_neutral(&harness.next()));
        let drawn = |harness: &Harness, n: u32, sent: &Sent| {
            // A bare camera frame is neither: it has no cover over face A.
            let with_matte = status_of_last_sent(harness).matte_available;
            let drawn = no_matte_output(sent, n, background) || with_matte;
            assert!(drawn && !is_neutral(sent), "{background:?} {n}");
            assert_eq!(bare_pixels(sent, n, face_a()), 0, "{background:?} {n}");
        };
        let mut n = 1;
        while harness.status_now().background != BackgroundState::CannotRun {
            assert!(n < 60, "{background:?}: never closed");
            let sent = step(&mut harness, n);
            drawn(&harness, n, &sent);
            n += 1;
        }
        assert_eq!(harness.choice.kind(), SegmenterKind::Landscape);
        for n in n..n + 3 {
            let sent = step(&mut harness, n);
            assert!(no_matte_output(&sent, n, background), "{background:?} {n}");
        }

        let mut harness = Setup {
            segment: script(|_| SegmentStep::Probabilities(1.0)),
            multiclass_segment: Some(script(|_| SegmentStep::Hold)),
            ..setup(background).preparation(script(|_| PrepareStep::Ready))
        }
        .start();
        assert!(is_neutral(&harness.next()));
        not_answering_then_waiting(&mut harness, 1, background);
    }
}

/// The hung-run half of
/// `background_draws_no_matte_output_when_multiclass_model_errors_or_times_out`
/// in the order that failed on a slow runner: the preparation returns only
/// after frame 3 was stepped, and from frame 3 on each frame is delivered
/// only once the segmenter has taken the frame before it and composed only
/// once it has taken that frame's own run. The test proves it ran that
/// order: the first frame the multiclass model was run on (the frame its
/// held run is on, the switch frame) is frame 4 or later, and that frame's
/// own send had a usable matte, the landscape model's of the frame before.
#[test]
fn background_draws_no_matte_output_when_multiclass_model_errors_or_times_out_also_when_the_preparation_is_late()
 {
    for background in [BackgroundEffect::Blur, BackgroundEffect::Picture] {
        let mut harness = Setup {
            segment: script(|_| SegmentStep::Probabilities(1.0)),
            multiclass_segment: Some(script(|_| SegmentStep::Hold)),
            detect: script(|_| Step::Hold([Some(face_a()), None])),
            ..setup(background).preparation(script(|_| PrepareStep::Hold))
        }
        .start();
        assert!(is_neutral(&harness.next()));
        let sent = step_after_run(&mut harness, 1);
        drawn_and_covered(&harness, 1, &sent, background);
        harness.preparation.wait_held(1);
        // The build takes the waiting input unrun: frame 2 after it.
        harness.segmenter.wait_built(1);
        // Whether each frame's own send had a usable matte, by number.
        let mut with_matte = [false; 16];
        // Frame 1 builds the landscape segmenter; its runs start at 2.
        let mut n = 2;
        let switch = loop {
            assert!(n < 10, "{background:?}: never switched");
            if n == 4 {
                harness.preparation.release();
                harness.preparation.wait_calls(1);
            }
            // From frame 3 on, a frame is delivered only once the one
            // before it was taken, and composed only once its own run was
            // taken, so the matte of the frame before it is stored.
            let sent = if n >= 3 {
                step_with_the_matte_before(&mut harness, n)
            } else {
                step_after_run(&mut harness, n)
            };
            drawn_and_covered(&harness, n, &sent, background);
            with_matte[n as usize] = status_of_last_sent(&harness).matte_available;
            n += 1;
            if let Some(held) = harness.segmenter.held_frame() {
                break held;
            }
        };
        assert!(
            with_matte[switch as usize],
            "{background:?}: the switch frame {switch} was drawn without a matte"
        );
        assert!(switch >= 4, "{background:?}: switched at frame {switch}");
        // The frames after the switch are stepped by the shared tail, which
        // does not release the detector: each of its detections (at most
        // frames `n` to its last) is let go in advance.
        for _ in n..=TAIL_LAST_FRAME {
            harness.detector.release();
        }
        not_answering_then_waiting(&mut harness, n, background);
    }
}

/// `sent`, frame `n`, is drawn: not neutral, and either drawn as having no
/// matte or composed with one; and face A is covered (a bare camera frame
/// is neither).
fn drawn_and_covered(harness: &Harness, n: u32, sent: &Sent, background: BackgroundEffect) {
    let with_matte = status_of_last_sent(harness).matte_available;
    let drawn = no_matte_output(sent, n, background) || with_matte;
    assert!(drawn && !is_neutral(sent), "{background:?} {n}");
    assert_eq!(bare_pixels(sent, n, face_a()), 0, "{background:?} {n}");
}

/// The last frame [`not_answering_then_waiting`] may step: its loop stops
/// before this frame and one more frame may follow. Its bound and the
/// detections a caller with a held detector lets go in advance both rest
/// on it.
const TAIL_LAST_FRAME: u32 = 40;

/// Steps frames from `n` on, each drawn, until the hung multiclass run
/// reads not answering; then the waiting flag, within one more frame; and
/// only the landscape model was built. Ends the harness.
///
/// One more frame may be needed: the two fields follow capture time by two
/// rules. The inference thread declares `NotAnswering` when the hung run's
/// age is AT LEAST the hold bound (`past_bound` in
/// `src/pipeline/inference.rs`); the output thread sets
/// `background_waiting` when the time since the last frame with a matte is
/// MORE than it (`note_matte` in `src/pipeline/output.rs`). When the switch frame was composed
/// with the previous frame's matte (a preparation that returned late), the
/// two clocks stand at the same frame and the flag follows one frame after
/// `NotAnswering`.
fn not_answering_then_waiting(harness: &mut Harness, mut n: u32, background: BackgroundEffect) {
    while harness.status_now().background != BackgroundState::NotAnswering {
        assert!(n < TAIL_LAST_FRAME, "{background:?}: never not answering");
        let sent = step(harness, n);
        drawn_and_covered(harness, n, &sent, background);
        n += 1;
    }
    // `n` already names the next frame.
    if !harness.status_now().background_waiting {
        let sent = step(harness, n);
        drawn_and_covered(harness, n, &sent, background);
    }
    // A frame's status is written after the frame is sent: until frame
    // `n`'s is, the flag, the output thread's, can still read as the frame
    // before set it. The `NotAnswering` read below is the inference
    // thread's and needs no wait: the hung run stays hung until it is
    // released after the asserts, so that frame and the one before it both
    // read `NotAnswering`.
    harness.wait_status(|status| status.background_waiting);
    let status = harness.status_now();
    assert_eq!(
        status.background,
        BackgroundState::NotAnswering,
        "{background:?}"
    );
    assert!(status.background_waiting, "{background:?}");
    assert!(harness.segmenter.segmenter_kinds() == [SegmenterKind::Landscape]);
    harness.segmenter.release();
    harness.finish();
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

/// A preparation that fails falls back for the process, and the landscape
/// model's matte is byte for byte the one of a run that never had a
/// multiclass model.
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
        multiclass_segment: Some(script(|_| SegmentStep::Probabilities(0.0))),
        detect: script(held),
        cover: script(cover),
        limits: SHORT_WAIT,
        ..setup(BackgroundEffect::Blur).preparation(script(|_| PrepareStep::Fail))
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

/// A preparation held for three seconds is never reported as not
/// answering: the landscape model serves meanwhile, and once the
/// preparation returns the stream switches to the multiclass model.
#[test]
fn a_held_preparation_is_never_reported_hung_and_switches_when_it_returns() {
    let mut harness = setup(BackgroundEffect::Blur)
        .preparation(script(|_| PrepareStep::Hold))
        .start();
    assert!(is_neutral(&harness.next()));
    for n in 1..=30 {
        step(&mut harness, n);
        let state = harness.status_now().background;
        assert_ne!(state, BackgroundState::NotAnswering, "{n}");
        if n == 1 {
            harness.preparation.wait_held(1);
        }
    }
    harness.preparation.release();
    let n = until_status(&mut harness, 31, switched);
    for n in n..n + 3 {
        step(&mut harness, n);
        let state = harness.status_now().background;
        assert_ne!(state, BackgroundState::NotAnswering, "{n}");
    }
    assert_eq!(
        harness.segmenter.segmenter_kinds(),
        [SegmenterKind::Landscape]
    );
    assert_eq!(harness.choice.kind(), SegmenterKind::Multiclass);
    assert_eq!(harness.preparation.builds(), 1);
}

/// Through a failed preparation to the fall-back and on, no frame is the
/// neutral frame or shows a camera pixel (each matte is all zero: under
/// the blur the whole frame is blurred, under the picture the picture
/// stands everywhere outside the cover).
#[test]
fn a_fall_back_never_sends_the_neutral_frame_or_the_camera_frame() {
    for background in [BackgroundEffect::Blur, BackgroundEffect::Picture] {
        let mut harness = Setup {
            segment: script(|_| SegmentStep::Probabilities(0.0)),
            ..setup(background).preparation(script(|_| PrepareStep::Fail))
        }
        .start();
        assert!(is_neutral(&harness.next()));
        let mut n = 1;
        let mut running = 0;
        while running < 3 || harness.choice.kind() != SegmenterKind::Landscape {
            assert!(n < 40, "{background:?}: never running on the fall-back");
            let sent = step(&mut harness, n);
            assert!(!is_neutral(&sent), "{background:?} {n}");
            assert_eq!(bare_pixels(&sent, n, WHOLE), 0, "{background:?} {n}");
            if harness.status_now().background == BackgroundState::Running {
                running += 1;
            }
            n += 1;
        }
    }
}

/// Frames from `n` on until the status reads running (at most 20).
fn until_running(harness: &mut Harness, n: &mut u32) {
    let first = *n;
    while harness.status_now().background != BackgroundState::Running {
        assert!(*n < first + 20, "never running");
        step(harness, *n);
        *n += 1;
    }
}

/// After a fall-back the multiclass model is not prepared again in the
/// run: a switch-off and on builds the landscape model only.
#[test]
fn the_multiclass_kind_is_not_built_again_after_a_fall_back() {
    let mut harness = setup(BackgroundEffect::Blur)
        .preparation(script(|_| PrepareStep::Fail))
        .start();
    assert!(is_neutral(&harness.next()));
    let mut n = 1;
    until_running(&mut harness, &mut n);
    while harness.choice.kind() != SegmenterKind::Landscape {
        assert!(n < 40, "never fell back");
        step(&mut harness, n);
        n += 1;
    }
    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::None).settings);
    step(&mut harness, n);
    // A frame's status is written after the frame is sent: until frame
    // `n`'s is, it can still read the running of the frame before.
    harness.wait_status(|status| status.background == BackgroundState::Off);
    harness.segmenter.wait_alive(0);
    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::Blur).settings);
    n += 1;
    until_running(&mut harness, &mut n);
    assert_eq!(
        harness.segmenter.segmenter_kinds(),
        [SegmenterKind::Landscape, SegmenterKind::Landscape]
    );
    assert_eq!(harness.preparation.builds(), 1);
}

/// The effect switched off and on while the multiclass model is prepared:
/// the landscape model serves on both sides of it, nothing reads not
/// answering, and when the one preparation returns the stream switches.
#[test]
fn switching_off_and_on_during_a_preparation_keeps_the_landscape_model_and_switches_once() {
    let mut harness = setup(BackgroundEffect::Blur)
        .preparation(script(|_| PrepareStep::Hold))
        .start();
    assert!(is_neutral(&harness.next()));
    step(&mut harness, 1);
    harness.preparation.wait_held(1);
    step(&mut harness, 2);
    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::None).settings);
    step(&mut harness, 3);
    // A frame's status is written after the frame is sent: until frame 3's
    // is, it can still read the state of frame 2, before the switch-off.
    harness.wait_status(|status| status.background == BackgroundState::Off);
    harness
        .pipeline()
        .set_settings(setup(BackgroundEffect::Blur).settings);
    let mut n = 4;
    until_running(&mut harness, &mut n);
    harness.preparation.release();
    until_status(&mut harness, n, switched);
    assert_eq!(harness.preparation.builds(), 1);
    assert_eq!(harness.choice.kind(), SegmenterKind::Multiclass);
}

/// A preparation that panics falls back, as one that fails does, and the
/// landscape model serves; no frame is neutral meanwhile.
#[test]
fn a_panicking_preparation_falls_back_and_the_landscape_model_serves() {
    let mut harness = setup(BackgroundEffect::Blur)
        .preparation(script(|_| PrepareStep::Panic))
        .start();
    assert!(is_neutral(&harness.next()));
    let mut n = 1;
    while harness.status_now().background != BackgroundState::Running
        || harness.choice.kind() != SegmenterKind::Landscape
    {
        assert!(n < 30, "never running on the fall-back");
        assert!(!is_neutral(&step(&mut harness, n)), "{n}");
        n += 1;
    }
    assert_eq!(
        harness.segmenter.segmenter_kinds(),
        [SegmenterKind::Landscape]
    );
}

/// A segmenter of the given kind that answers 1.0 everywhere on its kind's
/// part.
struct Square(SegmenterKind);

impl garim_app::pipeline::Segment for Square {
    fn segment(
        &mut self,
        _: &[f32],
        probabilities: &mut [f32],
    ) -> Result<(), garim_core::StageError> {
        let own = probabilities.len().min(self.0.len());
        probabilities[..own].fill(1.0);
        Ok(())
    }

    fn kind(&self) -> SegmenterKind {
        self.0
    }
}

/// The probing wrapper says the kind of what it wraps: a wrapped prepared
/// multiclass segmenter keeps running after the switch, not dropped at
/// the next input as one of another kind (which would leave the next
/// multiclass inputs without a segmenter), and the landscape factory is
/// called once.
#[test]
fn the_probing_wrapper_forwards_the_kind_of_what_it_wraps() {
    let flag = || std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let prepared = Probe::new(None);
    let multiclass = Setup {
        segmenter_choice: SegmenterKind::Multiclass,
        ..setup(BackgroundEffect::Blur)
    };
    let mut harness = multiclass.start_with_segmenter_and_preparation(
        |probe| {
            move || {
                let inner = Square(SegmenterKind::Landscape);
                Ok(ProbedSegmenter::new(
                    inner,
                    std::sync::Arc::clone(&probe),
                    flag(),
                ))
            }
        },
        Some(move || {
            let inner = Square(SegmenterKind::Multiclass);
            Ok(ProbedSegmenter::new(
                inner,
                std::sync::Arc::clone(&prepared),
                flag(),
            ))
        }),
    );
    assert!(is_neutral(&harness.next()));
    let mut n = 1;
    loop {
        assert!(
            n < 30,
            "the multiclass model did not keep running: {:?} {:?}",
            harness.status_now().timing,
            harness.status_now().background
        );
        step(&mut harness, n);
        let status = harness.wait_status(|status| status.sent == u64::from(n) + 1);
        if status.timing.matte_frames[1] >= 3 {
            break;
        }
        n += 1;
    }
    assert_eq!(harness.segmenter.builds(), 1);
}

/// A fall-back holds across a loop restart: a second loop started with the
/// same run's choice (as each loop of one `Source` is) prepares nothing
/// and builds the landscape model only.
#[test]
fn a_fall_back_holds_across_a_loop_restart() {
    let choice = std::sync::Arc::new(garim_app::pipeline::SegmenterChoice::new(
        SegmenterKind::Multiclass,
    ));
    let mut first = Setup {
        shared_choice: Some(std::sync::Arc::clone(&choice)),
        ..setup(BackgroundEffect::Blur).preparation(script(|_| PrepareStep::Fail))
    }
    .start();
    assert!(is_neutral(&first.next()));
    let mut n = 1;
    while first.status_now().background != BackgroundState::Running
        || choice.kind() != SegmenterKind::Landscape
    {
        assert!(n < 30, "never running on the fall-back");
        step(&mut first, n);
        n += 1;
    }
    first.finish();
    let mut second = Setup {
        shared_choice: Some(std::sync::Arc::clone(&choice)),
        ..setup(BackgroundEffect::Blur).preparation(script(|_| PrepareStep::Ready))
    }
    .start();
    assert!(is_neutral(&second.next()));
    let mut n = 1;
    until_running(&mut second, &mut n);
    for n in n..n + 5 {
        step(&mut second, n);
    }
    assert_eq!(
        second.segmenter.segmenter_kinds(),
        [SegmenterKind::Landscape]
    );
    assert_eq!(second.preparation.builds(), 0);
}

/// After a fall-back by three unanswered multiclass runs (each held past
/// the hold bound, then released; each after a switch of its own), the
/// landscape model's matte (weights 1.0) is drawn with the landscape sizes
/// and bounds: the frame checked is byte for byte the one of a run that
/// started with that model. No late multiclass matte is composited (the
/// fall-back cleared the store).
#[test]
fn the_first_landscape_matte_after_three_unanswered_runs_equals_a_fresh_start() {
    // Under 64: the probe records frames in a 64-bit set.
    const CHECK: u32 = 63;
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
        multiclass_segment: Some(script(|_| SegmentStep::Hold)),
        detect: script(held),
        cover: script(cover),
        ..setup(BackgroundEffect::Blur).preparation(script(|_| PrepareStep::Ready))
    }
    .start();
    assert!(is_neutral(&fell_back.next()));
    // Frames 200 ms apart: each held run is unanswered within six.
    let mut n = 1;
    for hang in 1..=3 {
        while fell_back.status_now().background != BackgroundState::NotAnswering {
            assert!(n < 58, "hang {hang} never declared");
            step_at(&mut fell_back, n, u64::from(n) * 200);
            n += 1;
        }
        fell_back.segmenter.release();
        if hang < 3 {
            while fell_back.status_now().background == BackgroundState::NotAnswering {
                assert!(n < 58, "hang {hang} never reopened");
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
    // A frame's status is written after the frame is sent, so the read can
    // be the frame before's: a value from before the first answer would
    // read `Starting` and fail the assertion wrongly, and this waits that
    // out. A stale `Running` passes at once, which is equal here: nothing
    // in this scenario leaves `Running`.
    harness.wait_status(|status| status.background == BackgroundState::Running);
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

// --- The switch: landscape first, the multiclass model when prepared ---

/// Frame `n`, captured at `n` × 100 ms, delivered and composed: that frame
/// as sent.
fn step_after_run(harness: &mut Harness, n: u32) -> Sent {
    harness.deliver(n, u64::from(n) * 100);
    harness.detector.release();
    harness.next_composed()
}

/// [`step_after_run`] for a frame that must be composed with the matte of
/// the frame before it; for `n` from 3 on (frame 1's input is only built,
/// never run, so a wait for its run would not return). Two waits, in this
/// order:
///
/// 1. Before frame `n` is delivered, the matte thread has taken frame
///    `n - 1`: the mailbox holds one waiting input and the newest replaces
///    it, so a frame `n - 1` still waiting would be replaced by frame `n`
///    and never run.
/// 2. Before frame `n`'s detection is let go, the matte thread has entered
///    frame `n`'s own run. That thread runs one input at a time and stores
///    a run's matte before it takes the next input, so frame `n - 1`'s
///    matte is stored by then (and frame `n`'s own may be as well: either
///    is usable). Frame `n - 2`'s alone, 200 ms old, is refused by
///    `Matte::usable_for`.
fn step_with_the_matte_before(harness: &mut Harness, n: u32) -> Sent {
    harness.segmenter.wait_frame(n - 1);
    harness.deliver(n, u64::from(n) * 100);
    harness.segmenter.wait_frame(n);
    harness.detector.release();
    harness.next_composed()
}

/// With a multiclass model whose preparation is held, the effect's first
/// mattes come as in a run without one (the landscape model's, at once);
/// one preparation was asked, on the worker's thread.
#[test]
fn the_first_matte_comes_as_without_a_multiclass_model_and_one_preparation_is_asked() {
    let held = |_| Step::Hold([Some(face_a()), None]);
    let mut with = Setup {
        detect: script(held),
        segment: script(|_| SegmentStep::Pattern),
        ..setup(BackgroundEffect::Picture).preparation(script(|_| PrepareStep::Hold))
    }
    .start();
    let mut without = Setup {
        detect: script(held),
        segment: script(|_| SegmentStep::Pattern),
        ..setup(BackgroundEffect::Picture)
    }
    .start();
    assert!(is_neutral(&with.next()) && is_neutral(&without.next()));
    for n in 1..=6 {
        let (a, b) = if n >= 3 {
            (
                step_with_the_matte_before(&mut with, n),
                step_with_the_matte_before(&mut without, n),
            )
        } else {
            (
                step_after_run(&mut with, n),
                step_after_run(&mut without, n),
            )
        };
        // Frame 2 is composed with or without frame 2's own matte, as its
        // run races the composition in either harness.
        if n != 2 {
            assert_eq!(a.bytes, b.bytes, "{n}");
        }
        if n == 1 {
            // The build takes the waiting input unrun: frame 2 after it.
            with.segmenter.wait_built(1);
            without.segmenter.wait_built(1);
        }
    }
    with.preparation.wait_held(1);
    assert_eq!(with.preparation.builds(), 1, "one preparation asked");
    let off = with
        .preparation
        .off_worker
        .load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(off, 0);
    with.preparation.release();
    with.finish();
}

/// A preparation that returns mid-stream: the stream switches with no
/// effect frame without a matte (the age rule serves the landscape matte
/// until the multiclass one comes), and both sizes' counters move. The
/// composed switch frame is the multiclass run's own matte, unblended with
/// the landscape state before it: outside the frame-number pixel it equals
/// the switch frame of a run whose first matte was a multiclass one, and
/// differs from the landscape frame just before it.
#[test]
fn a_switch_mid_stream_leaves_no_effect_frame_without_a_matte() {
    let (before, at_switch) = switch_frames(Some(5));
    let before = before.expect("a landscape frame before the switch");
    let (_, fresh) = switch_frames(None);
    assert_eq!(at_switch.bytes[4..], fresh.bytes[4..], "unblended");
    assert_ne!(
        at_switch.bytes[4..],
        before.bytes[4..],
        "the landscape frame"
    );
}

/// A run under the picture with patterned mattes and a preparation held
/// until frame `release` (`None`: ready at once): every frame from 3 on
/// has a matte and a covered face; returns the frame before the first one
/// composed with a multiclass matte (when that is from frame 3 on) and
/// that frame, checking that both sizes' counters moved when held.
fn switch_frames(release: Option<u32>) -> (Option<Sent>, Sent) {
    let step = if release.is_some() {
        PrepareStep::Hold
    } else {
        PrepareStep::Ready
    };
    let mut harness = Setup {
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        segment: script(|_| SegmentStep::Pattern),
        ..setup(BackgroundEffect::Picture).preparation(script(move |_| step))
    }
    .start();
    assert!(is_neutral(&harness.next()));
    let first = step_after_run(&mut harness, 1);
    assert!(picture_alone(&first, PICTURE_PIXEL), "the build frame");
    if release.is_some() {
        harness.preparation.wait_held(1);
    }
    // The build takes the waiting input unrun: frame 2 after it.
    harness.segmenter.wait_built(1);
    let mut previous = None;
    for n in 2..=30 {
        // Frame 1's input was only built; from frame 2 on each is run.
        let sent = if n >= 3 {
            step_with_the_matte_before(&mut harness, n)
        } else {
            step_after_run(&mut harness, n)
        };
        if release == Some(n) {
            harness.preparation.release();
        }
        let status = harness.wait_status(|status| status.sent == u64::from(n) + 1);
        // Frame 2 is composed before frame 2's own run stored its matte, as
        // in a run without a multiclass model.
        if n >= 3 {
            assert!(face_covered(&sent), "{n}");
            assert!(
                status.matte_available,
                "{n}: an effect frame without a matte"
            );
        }
        if status.timing.matte_frames[1] > 0 {
            if release.is_some() {
                let timing = status.timing;
                assert!(timing.matte_frames[0] > 0, "{timing:?}");
            }
            assert_eq!(harness.preparation.builds(), 1);
            return (previous, sent);
        }
        previous = (n >= 3).then_some(sent);
    }
    panic!("never switched");
}

/// What [`switch_frames`] relies on, with no race between the threads: the
/// first frame run on the multiclass model is composed while that run is
/// still held, with the landscape matte of the frame before it, under the
/// age rule: a covered face, a matte, the landscape counter moved and no
/// multiclass frame counted.
///
/// The preparation is released after frame 2 was posted as a landscape
/// frame (an input's kind is fixed when the inference thread posts it): one
/// ready at once would be taken by run 2 (frame 1's input is only built),
/// and that run, held, would leave no landscape matte at all. Frame 3 is
/// delivered only once frame 2 was taken ([`step_with_the_matte_before`]),
/// so frame 2 runs, as the landscape frame it was posted as. Which later
/// run first takes the released preparation depends on when the inference
/// thread sees it, so the frame asserted is the first whose run is held.
#[test]
fn the_switch_frame_is_composed_with_the_landscape_matte_while_the_first_multiclass_run_is_held() {
    let mut harness = Setup {
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        segment: script(|_| SegmentStep::Pattern),
        multiclass_segment: Some(script(|_| SegmentStep::Hold)),
        ..setup(BackgroundEffect::Picture).preparation(script(|_| PrepareStep::Hold))
    }
    .start();
    assert!(is_neutral(&harness.next()));
    step_after_run(&mut harness, 1);
    harness.preparation.wait_held(1);
    // The build takes the waiting input unrun: frame 2 after it.
    harness.segmenter.wait_built(1);
    // Frame 2 was posted as a landscape frame when this returns.
    step_after_run(&mut harness, 2);
    harness.preparation.release();
    harness.preparation.wait_calls(1);
    let mut landscape = harness
        .wait_status(|status| status.sent == 3)
        .timing
        .matte_frames[0];
    for n in 3..30 {
        let sent = step_with_the_matte_before(&mut harness, n);
        let status = harness.wait_status(|status| status.sent == u64::from(n) + 1);
        if harness.segmenter.held_frame() == Some(n) {
            assert!(face_covered(&sent), "{n}");
            assert!(status.matte_available, "{n}");
            assert!(status.timing.matte_frames[0] > landscape, "{n}");
            assert_eq!(status.timing.matte_frames[1], 0, "{n}");
            harness.segmenter.release();
            harness.finish();
            return;
        }
        landscape = status.timing.matte_frames[0];
    }
    panic!("never switched");
}

/// Every multiclass segmenter the loop ran came from the worker's
/// preparation: the matte thread's factory built only landscape ones.
#[test]
fn every_multiclass_build_comes_from_the_worker() {
    let mut harness = Setup {
        segment: script(|_| SegmentStep::Pattern),
        ..setup(BackgroundEffect::Blur).preparation(script(|_| PrepareStep::Ready))
    }
    .start();
    assert!(is_neutral(&harness.next()));
    for n in 1..=12 {
        step(&mut harness, n);
    }
    harness.wait_status(|status| status.timing.matte_frames[1] > 0);
    assert!(
        harness
            .segmenter
            .segmenter_kinds()
            .iter()
            .all(|kind| *kind == SegmenterKind::Landscape)
    );
    assert!(harness.preparation.builds() >= 1);
    let off = harness
        .preparation
        .off_worker
        .load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(off, 0, "a multiclass build off the worker's thread");
}

/// Switches the effect off (`false`) or on to the blur (`true`).
fn effect(harness: &Harness, on: bool) {
    let background = if on {
        BackgroundEffect::Blur
    } else {
        BackgroundEffect::None
    };
    harness.pipeline().set_settings(setup(background).settings);
}

/// [`setup`] with the blur and a preparation scripted by `steps`.
fn preparing(steps: fn(u32) -> PrepareStep) -> Setup {
    setup(BackgroundEffect::Blur).preparation(script(steps))
}

/// The run's choice at the multiclass model and the source's mark, as two
/// loops of one source share them.
fn one_source() -> (
    std::sync::Arc<garim_app::pipeline::SegmenterChoice>,
    std::sync::Arc<garim_app::pipeline::Preparing>,
) {
    (
        std::sync::Arc::new(garim_app::pipeline::SegmenterChoice::new(
            SegmenterKind::Multiclass,
        )),
        std::sync::Arc::new(garim_app::pipeline::Preparing::new()),
    )
}

/// A loop of the source `(choice, mark)` with its preparation scripted.
fn of_the_source(
    (choice, mark): &(
        std::sync::Arc<garim_app::pipeline::SegmenterChoice>,
        std::sync::Arc<garim_app::pipeline::Preparing>,
    ),
    steps: fn(u32) -> PrepareStep,
) -> Harness {
    let mut harness = Setup {
        shared_choice: Some(std::sync::Arc::clone(choice)),
        preparing: Some(std::sync::Arc::clone(mark)),
        ..preparing(steps)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    harness
}

/// A preparation that returns mid-stream: from the first frame to three
/// after the switch none is neutral and none shows a pixel of face A.
#[test]
fn a_face_stays_covered_through_the_switch() {
    for background in [BackgroundEffect::Blur, BackgroundEffect::Picture] {
        let mut harness = Setup {
            segment: script(|_| SegmentStep::Pattern),
            ..setup(background).preparation(script(|_| PrepareStep::Hold))
        }
        .start();
        assert!(is_neutral(&harness.next()));
        let mut at = None;
        for n in 1..40 {
            let sent = step(&mut harness, n);
            assert!(!is_neutral(&sent), "{background:?} {n}");
            assert_eq!(bare_pixels(&sent, n, face_a()), 0, "{background:?} {n}");
            if n == 1 {
                harness.preparation.wait_held(1);
            } else if n == 5 {
                harness.preparation.release();
            }
            if at.is_none() && switched(&harness.status_now()) {
                at = Some(n);
            }
            if at.is_some_and(|at| n >= at + 3) {
                break;
            }
        }
        assert!(at.is_some(), "{background:?}: never switched");
    }
}

/// The effect switched off and on while a preparation is held, the
/// preparation returning before the on or after it: either way the stream
/// ends on the multiclass model, with at most two preparations once the
/// off's drop has been taken. The order in which the preparation returns
/// while that drop still waits, and the next on comes before it is taken,
/// is pinned in `src/pipeline/matte.rs`
/// (`a_switch_offs_late_drop_keeps_a_preparation_made_for_the_effect_on_again`).
#[test]
fn a_quick_off_and_on_during_a_preparation_ends_on_multiclass() {
    for release_before_on in [false, true] {
        let mut harness = preparing(|k| {
            if k == 0 {
                PrepareStep::Hold
            } else {
                PrepareStep::Ready
            }
        })
        .start();
        assert!(is_neutral(&harness.next()));
        step(&mut harness, 1);
        harness.preparation.wait_held(1);
        step(&mut harness, 2);
        // A segmenter built before the off, so that "nothing alive" below
        // can only mean the off's drop was taken.
        harness.segmenter.wait_built(1);
        effect(&harness, false);
        step(&mut harness, 3);
        // The off's drop is taken before the next switch-on, so this test
        // runs the order in which the drop finds the effect off. Taken
        // later, it would keep what was prepared for that switch-on, since
        // the effect is then wanted and the multiclass model allowed.
        harness.segmenter.wait_alive(0);
        if release_before_on {
            harness.preparation.release();
        }
        effect(&harness, true);
        if !release_before_on {
            harness.preparation.release();
        }
        until_status(&mut harness, 4, switched);
        assert!(harness.preparation.builds() <= 2, "{release_before_on}");
        assert_eq!(harness.choice.kind(), SegmenterKind::Multiclass);
    }
}

/// A preparation that returns while the effect is off is dropped; the
/// next switch-on asks again and the stream switches on the second.
#[test]
fn off_then_the_preparation_ends_then_on_prepares_again() {
    let mut harness = preparing(|k| {
        if k == 0 {
            PrepareStep::Hold
        } else {
            PrepareStep::Ready
        }
    })
    .start();
    assert!(is_neutral(&harness.next()));
    step(&mut harness, 1);
    harness.preparation.wait_held(1);
    step(&mut harness, 2);
    // A segmenter built before the off, so that the first "nothing alive"
    // below can only mean the off's drop was taken.
    harness.segmenter.wait_built(1);
    effect(&harness, false);
    step(&mut harness, 3);
    // The off edge's drop of the landscape segmenter; then the prepared
    // one returned and, refused, dropped.
    harness.segmenter.wait_alive(0);
    harness.preparation.release();
    harness.preparation.wait_calls(1);
    harness.segmenter.wait_alive(0);
    effect(&harness, true);
    until_status(&mut harness, 4, switched);
    assert_eq!(harness.preparation.builds(), 2);
}

/// After a switch, an off and on: the landscape model serves again, a
/// second preparation is asked, and the stream switches again.
#[test]
fn off_and_on_after_a_switch_switches_again() {
    let mut harness = preparing(|_| PrepareStep::Ready).start();
    assert!(is_neutral(&harness.next()));
    let n = until_status(&mut harness, 1, switched);
    effect(&harness, false);
    step(&mut harness, n);
    harness.segmenter.wait_alive(0);
    effect(&harness, true);
    let before = harness.status_now().timing.matte_frames[1];
    until_status(&mut harness, n + 1, |status| {
        status.timing.matte_frames[1] > before
    });
    assert_eq!(harness.preparation.builds(), 2);
}

/// Two loops of one source share its choice and its mark: a second loop
/// started after the first switched and stopped switches as well, with a
/// preparation of its own. (That the first loop's slot is closed when its
/// matte thread ends is `matte.rs`'s
/// `the_thread_ending_closes_the_slot_also_by_a_panic`.)
#[test]
fn a_new_loop_of_the_same_source_switches_again_and_the_old_slot_is_closed() {
    let source = one_source();
    let mut first = of_the_source(&source, |_| PrepareStep::Ready);
    until_status(&mut first, 1, switched);
    first.finish();
    let mut second = of_the_source(&source, |_| PrepareStep::Ready);
    until_status(&mut second, 1, switched);
    assert_eq!(first.preparation.builds(), 1);
    assert_eq!(second.preparation.builds(), 1);
}

/// A loop stopped while its preparation is held keeps the source's mark
/// until it returns: a new loop of the source prepares nothing meanwhile,
/// the landscape model serving and nothing read as not answering; once
/// the old preparation returns (refused by its closed slot), the new loop
/// prepares and switches.
#[test]
fn an_old_loop_released_late_does_not_disturb_the_new_one() {
    let source = one_source();
    let mut first = of_the_source(&source, |_| PrepareStep::Hold);
    step(&mut first, 1);
    first.preparation.wait_held(1);
    first.finish();
    let mut second = of_the_source(&source, |_| PrepareStep::Ready);
    for n in 1..=10 {
        assert!(!is_neutral(&step(&mut second, n)), "{n}");
        let status = second.status_now();
        assert_ne!(status.background, BackgroundState::NotAnswering, "{n}");
        assert!(!switched(&status), "{n}");
    }
    assert_eq!(second.preparation.builds(), 0, "the mark is the old loop's");
    first.preparation.release();
    first.preparation.wait_calls(1);
    until_status(&mut second, 11, switched);
    assert_eq!(second.preparation.builds(), 1);
}

/// A loop stopped right after its first frame was delivered (the ask
/// racing the stop), or once that frame was sent (the ask made): the next
/// loop of the source switches.
#[test]
fn a_stop_racing_an_ask_leaves_the_next_loop_able_to_switch() {
    for after_the_send in [false, true] {
        let source = one_source();
        let mut first = of_the_source(&source, |_| PrepareStep::Ready);
        first.deliver(1, 100);
        if after_the_send {
            first.next_composed();
        }
        first.finish();
        let mut second = of_the_source(&source, |_| PrepareStep::Ready);
        until_status(&mut second, 1, switched);
        assert_eq!(
            source.0.kind(),
            SegmenterKind::Multiclass,
            "{after_the_send}"
        );
    }
}

/// A preparation that never returns: the landscape model serves, nothing
/// reads not answering, and a later loop of the source prepares nothing
/// while the mark is held.
#[test]
fn a_preparation_that_never_returns_keeps_landscape_and_later_loops_do_not_ask() {
    let source = one_source();
    let mut first = of_the_source(&source, |_| PrepareStep::Hold);
    for n in 1..=30 {
        assert!(!is_neutral(&step(&mut first, n)), "{n}");
        let state = first.status_now().background;
        assert_ne!(state, BackgroundState::NotAnswering, "{n}");
        if n == 1 {
            first.preparation.wait_held(1);
        }
    }
    // A frame's status is written after the frame is sent, so the read can
    // be frame 29's: a value from before the first answer would read
    // `Starting` and fail the assertion wrongly, and this waits that out. A
    // stale `Running` passes at once, which is equal here: nothing in this
    // scenario leaves `Running`.
    first.wait_status(|status| status.background == BackgroundState::Running);
    let status = first.status_now();
    assert_eq!(status.background, BackgroundState::Running);
    assert!(!switched(&status));
    first.finish();
    let mut later = of_the_source(&source, |_| PrepareStep::Ready);
    for n in 1..=10 {
        step(&mut later, n);
    }
    assert_eq!(later.preparation.builds(), 0);
    first.preparation.release();
}

/// A preparation that fails after its loop stopped (here: held, then a
/// panic once released) is the leftover thread's own: only a running
/// loop's inference thread stores a fall-back, so it does not keep a
/// later loop of the same source from asking (ADR-0028): that loop
/// prepares once, switches, and goes on drawing covered frames.
#[test]
fn a_preparation_that_fails_after_its_loop_stopped_does_not_keep_a_later_loop_from_asking() {
    let source = one_source();
    let mut first = of_the_source(&source, |_| PrepareStep::HoldThenPanic);
    for n in 1..=3 {
        assert!(!is_neutral(&step(&mut first, n)), "{n}");
        if n == 1 {
            first.preparation.wait_held(1);
        }
    }
    first.finish();
    first.preparation.release();
    // The leftover thread reached its panic.
    first.preparation.wait_panics(1);
    let mut later = of_the_source(&source, |_| PrepareStep::Ready);
    let n = until_status(&mut later, 1, switched);
    assert_eq!(later.preparation.builds(), 1, "at the switch");
    for n in n..n + 3 {
        let sent = step(&mut later, n);
        assert!(!is_neutral(&sent), "{n}");
        assert_eq!(bare_pixels(&sent, n, face_a()), 0, "{n}");
    }
    assert_eq!(
        later.preparation.builds(),
        1,
        "three frames after the switch: not asked again"
    );
}

/// A test that fails while its preparation is held still ends: the
/// harness's drop stops the loop without waiting for the preparation and
/// releases the hold, so the unwinding test does not hang on a hold that
/// has no time limit.
#[test]
#[should_panic(expected = "unwinds with a held preparation")]
fn a_failing_test_with_a_held_preparation_still_ends() {
    let mut harness = preparing(|_| PrepareStep::Hold).start();
    assert!(is_neutral(&harness.next()));
    step(&mut harness, 1);
    harness.preparation.wait_held(1);
    panic!("unwinds with a held preparation");
}

/// A stop while the preparation is held returns without waiting for it
/// (a wait would never end: the hold is released only after the stop).
#[test]
fn a_stop_during_a_held_preparation_does_not_wait_for_it() {
    let mut harness = preparing(|_| PrepareStep::Hold).start();
    assert!(is_neutral(&harness.next()));
    step(&mut harness, 1);
    harness.preparation.wait_held(1);
    harness.finish();
    // The stop returned while the preparation is still held: it has not
    // returned a segmenter.
    assert_eq!(harness.preparation.calls(), 0, "still held after the stop");
    harness.preparation.release();
    harness.preparation.wait_calls(1);
}

/// The inference thread's end clears "wanted": a preparation that returns
/// after the loop stopped, while its matte thread still hangs in a run (its
/// slot still open), is refused and dropped, not kept for a loop that is
/// gone.
#[test]
fn a_preparation_returning_after_the_stop_is_dropped_while_the_slot_is_open() {
    // A short capture timeout: the stop waits for the hung matte thread
    // only twice that, well within the preparation's hold. A long output
    // limit: the output thread writes the inference state `Unavailable`
    // only after a wait for a pair that timed out (`after_wait` at the
    // limit, or a frame held past `hold_bound`, which is at least the
    // limit), and its first such wait ends no sooner than `refresh` (9/20
    // of the limit, here 270 s) after its start; a stop request wakes the
    // wait and the loop then ends without writing. So nothing overwrites
    // the `Stopped` this test waits for.
    let mut harness = Setup {
        segment: script(|_| SegmentStep::Hold),
        limits: Limits {
            capture_timeout: WATCHDOG.capture_timeout,
            output_limit: Duration::from_secs(600),
        },
        ..preparing(|_| PrepareStep::Hold)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    step(&mut harness, 1);
    harness.preparation.wait_held(1);
    // The build takes the waiting input unrun: frame 2 after it.
    harness.segmenter.wait_built(1);
    harness.deliver(2, 200);
    harness.segmenter.wait_held(1);
    // Stops the loop without releasing the hung run: the slot stays open.
    // The inference thread's end clears "wanted" and only then reports
    // `Stopped`, and the stop's own wait (twice the capture timeout) does
    // not wait for it: a loaded machine could still have it running when
    // `stop` returns, and the released preparation would then be kept.
    // So the test waits for `Stopped` before it stops.
    harness.pipeline().request_stop();
    harness.wait_status(|status| status.inference == InferenceState::Stopped);
    harness.pipeline.take().unwrap().stop();
    harness.preparation.release();
    harness.preparation.wait_calls(1);
    // The landscape segmenter alone is alive: the prepared one was dropped.
    harness.segmenter.wait_alive(1);
}

/// The third mandatory case for the multiclass kind: a face model error
/// sends the neutral frame at once, once while a preparation is held (and
/// the preparation goes on: not asked again, and the stream switches
/// after it), and once after the switch.
#[test]
fn a_face_model_error_with_the_multiclass_model_sends_the_neutral_frame() {
    let mut harness = Setup {
        detect: script(|n| {
            if n == 4 || n == 40 {
                Step::Fail(DETECT_RETRY)
            } else {
                one(face_a())
            }
        }),
        ..preparing(|_| PrepareStep::Hold)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    for n in 1..=3 {
        assert!(!is_neutral(&step(&mut harness, n)), "{n}");
        if n == 1 {
            harness.preparation.wait_held(1);
        }
    }
    assert!(is_neutral(&step(&mut harness, 4)), "during the preparation");
    harness.preparation.release();
    let n = until_status(&mut harness, 5, switched);
    assert!(n < 40, "switched too late for the second error");
    for n in n..40 {
        assert!(!is_neutral(&step(&mut harness, n)), "{n}");
    }
    assert!(is_neutral(&step(&mut harness, 40)), "after the switch");
    assert_eq!(harness.preparation.builds(), 1);
}

/// The mandatory "model returns nothing" case while the multiclass model
/// is being prepared: the landscape model's all-zero matte is a matte; the
/// picture everywhere outside the cover, the cover over face A, no bare
/// pixel, no switch.
#[test]
fn the_model_returns_nothing_during_a_preparation_follows_the_cover_policy() {
    let mut harness = Setup {
        segment: script(|_| SegmentStep::Probabilities(0.0)),
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        ..setup(BackgroundEffect::Picture).preparation(script(|_| PrepareStep::Hold))
    }
    .start();
    assert!(is_neutral(&harness.next()));
    let first = step_after_run(&mut harness, 1);
    assert!(picture_alone(&first, PICTURE_PIXEL), "the build frame");
    harness.preparation.wait_held(1);
    // The build takes the waiting input unrun: frame 2 after it.
    harness.segmenter.wait_built(1);
    for n in 2..=8 {
        let sent = if n >= 3 {
            step_with_the_matte_before(&mut harness, n)
        } else {
            step_after_run(&mut harness, n)
        };
        assert!(!is_neutral(&sent), "{n}");
        assert_eq!(bare_pixels(&sent, n, face_a()), 0, "{n}");
        let status = harness.wait_status(|status| status.sent == u64::from(n) + 1);
        // Frame 2 is composed before frame 2's own run stored its matte.
        if n >= 3 {
            assert!(face_covered(&sent), "{n}");
            assert!(filled(&sent, rect(0, 0, 24), PICTURE), "{n}");
            assert!(status.matte_available, "{n}");
        }
        assert!(!switched(&status), "{n}");
    }
    assert_eq!(harness.choice.kind(), SegmenterKind::Multiclass);
    harness.preparation.release();
}

// --- An older matte, inside `Matte::usable_for`'s rule ---

/// The capture time of frame 2 + `d` in [`older_matte_loop`], frame 2's
/// run being the last that answered: 33 ms a frame to the fifth after it,
/// the sixth at 200 ms and the seventh at 231 ms after it, then 33 ms a
/// frame again.
fn older_stamp(d: u32) -> u64 {
    const T: u64 = 200;
    let after = match d {
        0..=5 => 33 * u64::from(d),
        6 => 200,
        _ => 231 + 33 * u64::from(d - 7),
    };
    T + after
}

/// Under the picture and 이모지, a loop whose segmenter answers only for
/// frame 2 (1.0 everywhere: the person is the whole frame) and does
/// `later` from frame 3 on. Frames 1 and 2 are sent; frame 3's detection
/// waits until the matte thread entered frame 3's run, so frame 2's matte
/// is stored when frame 3 is composed.
fn older_matte_loop(later: SegmentStep) -> Harness {
    let mut harness = Setup {
        segment: script(move |n| match n {
            2 => SegmentStep::Probabilities(1.0),
            _ => later,
        }),
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        ..setup(BackgroundEffect::Picture)
    }
    .start();
    assert!(is_neutral(&harness.next()));
    older_frame(&mut harness, 1, 100);
    // The build takes the waiting input unrun: frame 2 after it.
    harness.segmenter.wait_built(1);
    harness.deliver(2, older_stamp(0));
    harness.segmenter.wait_frame(2);
    harness.detector.release();
    harness.next_composed();
    harness.deliver(3, older_stamp(1));
    harness.segmenter.wait_frame(3);
    harness.detector.release();
    let sent = harness.next_composed();
    assert!(composed_with_a_matte(&harness, 3, &sent), "frame 3");
    harness
}

/// Delivers frame `n` at `millis`, lets its detection go and returns the
/// frame composed for it.
fn older_frame(harness: &mut Harness, n: u32, millis: u64) -> Sent {
    harness.deliver(n, millis);
    harness.detector.release();
    harness.next_composed()
}

/// Frame `n` was composed with a matte of the person over the whole frame:
/// not neutral, not the picture alone, face A covered, no bare pixel in
/// it, and the status says a matte was available.
fn composed_with_a_matte(harness: &Harness, n: u32, sent: &Sent) -> bool {
    !is_neutral(sent)
        && !picture_alone(sent, PICTURE_PIXEL)
        && face_covered(sent)
        && bare_pixels(sent, n, face_a()) == 0
        && status_of_last_sent(harness).matte_available
}

/// Frame `n` was drawn as having no matte under the picture: the picture
/// alone, no bare pixel, and the status says no matte was available.
fn the_picture_alone(harness: &Harness, n: u32, sent: &Sent) -> bool {
    no_matte_output(sent, n, BackgroundEffect::Picture)
        && bare_pixels(sent, n, face_a()) == 0
        && !status_of_last_sent(harness).matte_available
}

/// A run held while five frames come, 33 ms apart: each is composed with
/// the matte of the frame before the held one, not drawn as having none.
#[test]
fn a_matte_inside_the_rule_keeps_the_person_through_a_slow_run() {
    let mut harness = older_matte_loop(SegmentStep::Hold);
    harness.segmenter.wait_held(1);
    for d in 2..=5 {
        let n = 2 + d;
        let sent = older_frame(&mut harness, n, older_stamp(d));
        assert!(composed_with_a_matte(&harness, n, &sent), "{n}");
    }
    harness.finish();
}

/// Past the rule, the sixth frame at 200 ms and the seventh at 231 ms
/// after the last matte, the picture alone is sent, with no bare pixel.
#[test]
fn past_the_rule_the_picture_alone_is_sent() {
    let mut harness = older_matte_loop(SegmentStep::Hold);
    harness.segmenter.wait_held(1);
    for d in 2..=7 {
        let n = 2 + d;
        let sent = older_frame(&mut harness, n, older_stamp(d));
        if d >= 6 {
            assert!(the_picture_alone(&harness, n, &sent), "{n}");
        }
    }
    harness.finish();
}

/// The mandatory "model returns nothing" case for an older matte: a model
/// that answers once and then holds its run. The frames after are covered
/// with that matte inside the rule and are the picture alone past it, never
/// neutral and never with a bare pixel, for half a second.
#[test]
fn a_model_that_answers_once_and_then_holds_leaves_the_picture_alone_past_the_rule() {
    let mut harness = older_matte_loop(SegmentStep::Hold);
    harness.segmenter.wait_held(1);
    for d in 2..=15 {
        let n = 2 + d;
        let sent = older_frame(&mut harness, n, older_stamp(d));
        if d <= 5 {
            assert!(composed_with_a_matte(&harness, n, &sent), "{n}");
        } else {
            assert!(the_picture_alone(&harness, n, &sent), "{n}");
        }
    }
    harness.finish();
}

/// Runs that fail (`Retry`) after frame 2's answered: frames 3 to 7 (at
/// most 165 ms after frame 2) are composed with frame 2's matte; frame 8,
/// 200 ms after it, is the picture alone. None is neutral, none bare.
///
/// Why this does not depend on when the matte thread's failures are read:
/// the third counted failure closes the stage by the rule, and that close
/// discards the waiting input and has the matte thread drop its segmenter
/// (`in_section` in `src/pipeline/inference.rs`), but it does not clear the
/// store. The store is cleared only at a new capture generation, at the
/// multiclass model's fall-back (no preparation here), at the switch-off
/// and at the stop, none of which happens here; and only a run that
/// answers puts a matte in it, which no run from frame 3 on does. So
/// frame 2's matte is in the store for every frame here, close or no
/// close, and the output takes it exactly as far as `Matte::usable_for`
/// allows.
#[test]
fn a_failed_run_leaves_the_last_matte_only_within_the_rule() {
    let mut harness = older_matte_loop(SegmentStep::Fail(SEGMENT_RETRY));
    for d in 2..=6 {
        let n = 2 + d;
        let sent = older_frame(&mut harness, n, older_stamp(d));
        if d <= 5 {
            assert!(composed_with_a_matte(&harness, n, &sent), "{n}");
        } else {
            assert!(the_picture_alone(&harness, n, &sent), "{n}");
        }
    }
    harness.finish();
}
